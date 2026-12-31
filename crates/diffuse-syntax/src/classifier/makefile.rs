//! Stateful per-line token classifier for GNU Make / Makefile syntax.
//!
//! Distinguishes recipe lines, variable assignments, rule targets (including
//! special built-in targets like `.PHONY`), `$(VAR)` / `${VAR}` / automatic
//! variable references, escaped `$$`, and built-in Make function invocations.

use crate::{
    color::TokenColor,
    language::makefile::{is_builtin_function, is_special_target},
    profile::LangProfile,
};

#[derive(Clone, Copy)]
enum MakefileLineKind {
    Recipe { expect_prefix: bool },
    Assignment { lhs_end: usize },
    Rule { colon_pos: usize, is_special: bool },
    Other,
}

#[derive(Clone, Copy)]
enum DollarState {
    None,
    SkipSecondDollar,
    AutoVar,
    ExpectOpen { close: u8 },
    ExpectHead { close: u8 },
    InFuncName { end: usize },
    InVarName { close: u8 },
}

/// Zero-allocation line-scoped state machine for Makefile token classification.
pub(super) struct MakefileState {
    line_kind: MakefileLineKind,
    dollar_state: DollarState,
}

impl MakefileState {
    /// Inspect `text` in a single linear pass to classify the line's top-level
    /// syntactic role before streaming individual tokens.
    pub(super) fn new(text: &str) -> Self {
        Self {
            line_kind: classify_line_kind(text),
            dollar_state: DollarState::None,
        }
    }

    /// Classify the token at `text[start..end]`, returning `Some(color)` when
    /// Makefile-specific rules apply or `None` to fall through to generic
    /// token classification.
    pub(super) fn classify_token(
        &mut self,
        text: &str,
        start: usize,
        end: usize,
        is_ws: bool,
        profile: &LangProfile,
    ) -> Option<TokenColor> {
        let tok = &text[start..end];
        if let Some(color) = self.classify_dollar_token(text, start, end, tok, is_ws) {
            return Some(color);
        }

        if tok == "$" {
            match text.as_bytes().get(end) {
                Some(b'$') => {
                    self.dollar_state = DollarState::SkipSecondDollar;
                    return Some(TokenColor::Punctuation);
                }
                Some(b'(') => {
                    self.dollar_state = DollarState::ExpectOpen { close: b')' };
                    return Some(TokenColor::Punctuation);
                }
                Some(b'{') => {
                    self.dollar_state = DollarState::ExpectOpen { close: b'}' };
                    return Some(TokenColor::Punctuation);
                }
                Some(b'@' | b'<' | b'^' | b'*' | b'?' | b'+' | b'|') => {
                    self.dollar_state = DollarState::AutoVar;
                    return Some(TokenColor::Type);
                }
                _ => return None,
            }
        }

        match &mut self.line_kind {
            MakefileLineKind::Recipe { expect_prefix } => {
                if *expect_prefix && !is_ws {
                    if tok == "@" {
                        return Some(TokenColor::Attribute);
                    }
                    if matches!(tok, "-" | "+") {
                        return Some(TokenColor::Operator);
                    }
                    *expect_prefix = false;
                }
                None
            }
            MakefileLineKind::Assignment { lhs_end } if start < *lhs_end => {
                if is_ws {
                    Some(TokenColor::Default)
                } else if profile.is_keyword(tok) {
                    Some(TokenColor::Keyword)
                } else if is_ident_token(tok) {
                    Some(TokenColor::Type)
                } else {
                    None
                }
            }
            MakefileLineKind::Rule {
                colon_pos,
                is_special,
            } if start < *colon_pos => {
                if is_ws {
                    Some(TokenColor::Default)
                } else if *is_special {
                    Some(TokenColor::Attribute)
                } else if is_ident_token(tok) {
                    Some(TokenColor::Function)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn classify_dollar_token(
        &mut self,
        text: &str,
        start: usize,
        end: usize,
        tok: &str,
        is_ws: bool,
    ) -> Option<TokenColor> {
        match self.dollar_state {
            DollarState::None => None,
            DollarState::SkipSecondDollar => {
                self.dollar_state = DollarState::None;
                Some(TokenColor::Punctuation)
            }
            DollarState::AutoVar => {
                self.dollar_state = DollarState::None;
                Some(TokenColor::Type)
            }
            DollarState::ExpectOpen { close } => {
                self.dollar_state = DollarState::ExpectHead { close };
                Some(TokenColor::Punctuation)
            }
            DollarState::InFuncName { end: fn_end } => {
                if end >= fn_end {
                    self.dollar_state = DollarState::None;
                }
                Some(TokenColor::Function)
            }
            DollarState::ExpectHead { close } => {
                if tok == "$" {
                    self.dollar_state = DollarState::None;
                    return None;
                }
                if tok.len() == 1 && tok.as_bytes()[0] == close {
                    self.dollar_state = DollarState::None;
                    return Some(TokenColor::Punctuation);
                }
                if is_ws {
                    return Some(TokenColor::Default);
                }
                let bytes = text.as_bytes();
                let mut cand_end = start;
                while cand_end < bytes.len()
                    && !matches!(
                        bytes[cand_end],
                        b' ' | b'\t' | b')' | b'}' | b',' | b':' | b'$'
                    )
                {
                    cand_end += 1;
                }
                let followed_by_hws =
                    cand_end < bytes.len() && (bytes[cand_end] == b' ' || bytes[cand_end] == b'\t');
                if followed_by_hws && is_builtin_function(&text[start..cand_end]) {
                    self.dollar_state = if end < cand_end {
                        DollarState::InFuncName { end: cand_end }
                    } else {
                        DollarState::None
                    };
                    return Some(TokenColor::Function);
                }
                self.dollar_state = DollarState::InVarName { close };
                Some(TokenColor::Type)
            }
            DollarState::InVarName { close } => {
                if tok.len() == 1 && tok.as_bytes()[0] == close {
                    self.dollar_state = DollarState::None;
                    return Some(TokenColor::Punctuation);
                }
                if is_ws || matches!(tok, ":" | "," | "$") {
                    self.dollar_state = DollarState::None;
                    return None;
                }
                Some(TokenColor::Type)
            }
        }
    }
}

#[inline]
fn is_ident_token(tok: &str) -> bool {
    tok.chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_')
}

fn is_non_assignment_directive(word: &str) -> bool {
    matches!(
        word,
        "ifeq"
            | "ifneq"
            | "ifdef"
            | "ifndef"
            | "else"
            | "endif"
            | "include"
            | "-include"
            | "sinclude"
            | "define"
            | "endef"
            | "undefine"
            | "unexport"
            | "vpath"
    )
}

fn is_assignment_modifier(word: &str) -> bool {
    matches!(word, "export" | "override" | "private")
}

fn classify_line_kind(text: &str) -> MakefileLineKind {
    if text.starts_with('\t') {
        return MakefileLineKind::Recipe {
            expect_prefix: true,
        };
    }

    let trimmed = text.trim_start_matches([' ', '\t']);
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return MakefileLineKind::Other;
    }

    let bytes = text.as_bytes();
    let mut scan_start = text.len() - trimmed.len();
    let mut first_word = true;
    loop {
        let word_start = scan_start;
        while scan_start < bytes.len() && !matches!(bytes[scan_start], b' ' | b'\t') {
            scan_start += 1;
        }
        let word = &text[word_start..scan_start];
        if first_word && is_non_assignment_directive(word) {
            return MakefileLineKind::Other;
        }
        if is_assignment_modifier(word) {
            first_word = false;
            while scan_start < bytes.len() && matches!(bytes[scan_start], b' ' | b'\t') {
                scan_start += 1;
            }
            if scan_start >= bytes.len() {
                return MakefileLineKind::Other;
            }
            continue;
        }
        break;
    }

    let mut i = text.len() - trimmed.len();
    let mut var_depth = 0usize;
    let mut quote: Option<u8> = None;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'#' {
            break;
        }
        if b == b'$' && i + 1 < bytes.len() {
            match bytes[i + 1] {
                b'$' => {
                    i += 2;
                    continue;
                }
                b'(' | b'{' => {
                    var_depth += 1;
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }
        if var_depth > 0 {
            if b == b')' || b == b'}' {
                var_depth -= 1;
            }
            i += 1;
            continue;
        }
        if b == b'\'' || b == b'"' {
            quote = Some(b);
            i += 1;
            continue;
        }
        if b == b'=' {
            return MakefileLineKind::Assignment { lhs_end: i };
        }
        if matches!(b, b'?' | b'+' | b'!') && i + 1 < bytes.len() && bytes[i + 1] == b'=' {
            return MakefileLineKind::Assignment { lhs_end: i };
        }
        if b == b':' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'=' {
                return MakefileLineKind::Assignment { lhs_end: i };
            }
            if i + 2 < bytes.len() && bytes[i + 1] == b':' && bytes[i + 2] == b'=' {
                return MakefileLineKind::Assignment { lhs_end: i };
            }
            let target = text[..i].trim();
            return MakefileLineKind::Rule {
                colon_pos: i,
                is_special: is_special_target(target),
            };
        }
        i += 1;
    }

    MakefileLineKind::Other
}
