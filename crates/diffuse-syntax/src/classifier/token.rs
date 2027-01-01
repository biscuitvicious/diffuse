//! Semantic Token Classification & Line Token Scanner.
//!
//! Maps language source text to typed semantic tokens (`Keyword`, `Operator`,
//! `String`, `Comment`, etc.) using registered language profile tables.

use std::sync::OnceLock;

use regex::Regex;

use super::{
    makefile::MakefileState,
    markdown::{for_each_markdown_token_dyn_with_header, for_each_markdown_token_with_header},
    table::is_line_alignment_row,
};
use crate::{
    color::TokenColor,
    fence::FenceRegion,
    profile::{
        BlockCommentState, LangProfile, PerlMultilineState, SingleQuoteKind,
        comment::{
            is_doc_block_opener, is_perl_pod_cut, is_perl_pod_opener, perl_closing_delim,
            scan_perl_qw_continuation_end,
        },
    },
    registry::{for_each_syntax_token_span, lang_profile},
};

/// A classified token: the semantic color name + its text (+ an optional
/// SGR attribute — the markdown emphasis: bold/italic/underline/strike).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassifiedToken<'a> {
    pub color: TokenColor,
    pub sgr: Option<u32>,
    pub text: &'a str,
}

/// Zero-allocation scanner visiting semantic tokens in a run of text.
pub fn for_each_classified_token<'a>(
    text: &'a str,
    profile: Option<&LangProfile>,
    f: impl FnMut(ClassifiedToken<'a>),
) {
    for_each_classified_token_with_header(text, profile, false, f);
}

#[derive(Clone, Copy)]
enum HeaderHint<'a> {
    Known(bool),
    Lazy(Option<&'a str>),
}

impl HeaderHint<'_> {
    #[inline]
    fn resolve(&mut self) -> bool {
        match *self {
            Self::Known(v) => v,
            Self::Lazy(next_line) => {
                let v = next_line.is_some_and(is_line_alignment_row);
                *self = Self::Known(v);
                v
            }
        }
    }
}

pub fn for_each_classified_token_with_header<'a>(
    text: &'a str,
    profile: Option<&LangProfile>,
    is_header: bool,
    mut f: impl FnMut(ClassifiedToken<'a>),
) {
    for_each_classified_token_dyn(
        text,
        profile,
        HeaderHint::Known(is_header),
        BlockCommentState::default(),
        &mut f,
    );
}

#[inline]
fn is_operator_symbol(text: &str, start: usize, end: usize) -> bool {
    if end - start != 1 {
        return false;
    }
    let bytes = text.as_bytes();
    match bytes[start] {
        b'+' | b'-' | b'*' | b'/' | b'%' | b'=' | b'<' | b'>' | b'&' | b'|' | b'^' | b'!'
        | b'~' | b'?' => true,
        // Range / spread / variadic (`..`, `...`, `..=`); single `.` is punctuation.
        b'.' => {
            (start > 0 && bytes[start - 1] == b'.') || (end < bytes.len() && bytes[end] == b'.')
        }
        // Short declaration / walrus (`:=`) and GNU Make immediate assignment
        // (`::=`); single `:` and `::` are punctuation.
        b':' => {
            (end < bytes.len() && bytes[end] == b'=')
                || (end + 1 < bytes.len() && bytes[end] == b':' && bytes[end + 1] == b'=')
        }
        _ => false,
    }
}

#[derive(Clone, Copy)]
enum AttrState {
    /// Rust outer (`#[...]`) or inner (`#![...]`) attribute.
    Rust {
        started: bool,
        bracket_depth: usize,
        paren_depth: usize,
        in_head: bool,
    },
    /// C++ / C23 `[[...]]` attribute specifier sequence.
    DoubleBracket {
        opening: bool,
        paren_depth: usize,
        closing_brackets: usize,
    },
    /// GNU `__attribute__((...))` attribute specifier.
    Gnu { paren_depth: usize },
    /// Python / TypeScript / Java `@decorator` dotted identifier head.
    At { expect_ident: bool },
}

#[inline]
fn is_ident_token(tok: &str) -> bool {
    tok.chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_')
}

#[inline]
fn is_rust_raw_string_token(tok: &str) -> bool {
    let rest = tok
        .strip_prefix("br")
        .or_else(|| tok.strip_prefix("cr"))
        .or_else(|| tok.strip_prefix('r'));
    rest.is_some_and(|r| r.trim_start_matches('#').starts_with('"'))
}

#[inline]
fn is_python_prefixed_string_token(tok: &str) -> bool {
    let bytes = tok.as_bytes();
    if bytes.len() >= 3
        && matches!(
            (bytes[0].to_ascii_lowercase(), bytes[1].to_ascii_lowercase()),
            (b'r', b'b') | (b'b', b'r') | (b'r', b'f') | (b'f', b'r')
        )
        && matches!(bytes[2], b'"' | b'\'')
    {
        return true;
    }
    bytes.len() >= 2
        && matches!(bytes[0].to_ascii_lowercase(), b'r' | b'u' | b'b' | b'f')
        && matches!(bytes[1], b'"' | b'\'')
}

fn is_python_type_alias_keyword(
    text: &str,
    start: usize,
    end: usize,
    profile: &LangProfile,
) -> bool {
    if !is_leading_hws(text, start) {
        return false;
    }
    let after = &text[end..];
    let trimmed = skip_hws(after);
    if trimmed.len() == after.len() {
        return false;
    }
    let bytes = trimmed.as_bytes();
    if !(bytes[0].is_ascii_alphabetic() || bytes[0] == b'_') {
        return false;
    }
    let ident_len = bytes
        .iter()
        .take_while(|b| b.is_ascii_alphanumeric() || **b == b'_')
        .count();
    !profile.is_keyword(&trimmed[..ident_len])
}

#[inline]
fn skip_hws(text: &str) -> &str {
    text.trim_start_matches([' ', '\t'])
}

#[inline]
fn is_leading_hws(text: &str, start: usize) -> bool {
    text[..start].bytes().all(|b| b == b' ' || b == b'\t')
}

fn next_pp_directive(text: &str, after_hash: usize, profile: &LangProfile) -> bool {
    let bytes = text.as_bytes();
    let mut i = after_hash;
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    let word_start = i;
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
        i += 1;
    }
    i > word_start && profile.is_preprocessor_directive(&text[word_start..i])
}

/// Advance an active attribute state machine for `tok`, returning `Some(color)`
/// when the token is consumed as part of the attribute syntax or `None` to fall
/// through to normal token classification.
fn classify_attr_token(
    state: &mut Option<AttrState>,
    tok: &str,
    is_ws: bool,
) -> Option<TokenColor> {
    let cur = state.as_mut()?;
    match cur {
        AttrState::Rust {
            started,
            bracket_depth,
            paren_depth,
            in_head,
        } => {
            if is_ws {
                return Some(TokenColor::Default);
            }
            if !*started {
                if tok == "!" {
                    return Some(TokenColor::Punctuation);
                }
                if tok == "[" {
                    *started = true;
                    *bracket_depth = 1;
                    return Some(TokenColor::Punctuation);
                }
                *state = None;
                return None;
            }
            match tok {
                "[" => {
                    *bracket_depth += 1;
                    Some(TokenColor::Punctuation)
                }
                "]" => {
                    *bracket_depth -= 1;
                    if *bracket_depth == 0 {
                        *state = None;
                    }
                    Some(TokenColor::Punctuation)
                }
                "(" => {
                    *paren_depth += 1;
                    *in_head = false;
                    Some(TokenColor::Punctuation)
                }
                ")" => {
                    *paren_depth = paren_depth.saturating_sub(1);
                    Some(TokenColor::Punctuation)
                }
                "=" => {
                    *in_head = false;
                    Some(TokenColor::Operator)
                }
                _ if *bracket_depth == 1
                    && *paren_depth == 0
                    && *in_head
                    && is_ident_token(tok) =>
                {
                    Some(TokenColor::Attribute)
                }
                _ => None,
            }
        }
        AttrState::DoubleBracket {
            opening,
            paren_depth,
            closing_brackets,
        } => {
            if is_ws {
                return Some(TokenColor::Default);
            }
            if *opening {
                if tok == "[" {
                    *opening = false;
                    return Some(TokenColor::Punctuation);
                }
                *state = None;
                return None;
            }
            match tok {
                "(" => {
                    *paren_depth += 1;
                    *closing_brackets = 0;
                    Some(TokenColor::Punctuation)
                }
                ")" => {
                    *paren_depth = paren_depth.saturating_sub(1);
                    *closing_brackets = 0;
                    Some(TokenColor::Punctuation)
                }
                "]" if *paren_depth == 0 => {
                    *closing_brackets += 1;
                    if *closing_brackets >= 2 {
                        *state = None;
                    }
                    Some(TokenColor::Punctuation)
                }
                _ if *paren_depth == 0 && is_ident_token(tok) => {
                    *closing_brackets = 0;
                    Some(TokenColor::Attribute)
                }
                _ => {
                    if *paren_depth == 0 {
                        *closing_brackets = 0;
                    }
                    None
                }
            }
        }
        AttrState::Gnu { paren_depth } => {
            if is_ws {
                return Some(TokenColor::Default);
            }
            match tok {
                "(" => {
                    *paren_depth += 1;
                    Some(TokenColor::Punctuation)
                }
                ")" => {
                    *paren_depth = paren_depth.saturating_sub(1);
                    if *paren_depth == 0 {
                        *state = None;
                    }
                    Some(TokenColor::Punctuation)
                }
                _ if *paren_depth == 2 && is_ident_token(tok) => Some(TokenColor::Attribute),
                _ => None,
            }
        }
        AttrState::At { expect_ident } => {
            if *expect_ident && is_ident_token(tok) {
                *expect_ident = false;
                Some(TokenColor::Attribute)
            } else if !*expect_ident && tok == "." {
                *expect_ident = true;
                Some(TokenColor::Punctuation)
            } else {
                *state = None;
                None
            }
        }
    }
}

/// Scans a line that begins inside an open `/* ... */` block comment at
/// `depth_in`, returning the byte offset immediately after the matching `*/`
/// (or `text.len()` if the comment remains open past end-of-line).
fn scan_block_comment_continuation_end(text: &str, depth_in: usize, nested: bool) -> usize {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut depth = depth_in;
    let mut i = 0usize;
    while i < len && depth > 0 {
        if nested && bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            depth += 1;
            i += 2;
        } else if bytes[i] == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
            depth -= 1;
            i += 2;
        } else {
            i += 1;
        }
    }
    i
}

fn emit_perl_pod_line<'a>(text: &'a str, f: &mut dyn FnMut(ClassifiedToken<'a>)) {
    if is_perl_pod_opener(text) || is_perl_pod_cut(text) {
        let dir_end = text
            .bytes()
            .position(|b| b.is_ascii_whitespace())
            .unwrap_or(text.len());
        f(ClassifiedToken {
            color: TokenColor::Attribute,
            sgr: None,
            text: &text[..dir_end],
        });
        if dir_end < text.len() {
            f(ClassifiedToken {
                color: TokenColor::Comment,
                sgr: None,
                text: &text[dir_end..],
            });
        }
        return;
    }
    let color = if text.trim().is_empty() {
        TokenColor::Default
    } else {
        TokenColor::Comment
    };
    f(ClassifiedToken {
        color,
        sgr: None,
        text,
    });
}

fn emit_perl_qw_inner<'a>(inner: &'a str, f: &mut dyn FnMut(ClassifiedToken<'a>)) {
    if inner.is_empty() {
        return;
    }
    let trimmed_start = inner.trim_start_matches(char::is_whitespace);
    let lead_len = inner.len() - trimmed_start.len();
    if lead_len > 0 {
        f(ClassifiedToken {
            color: TokenColor::Default,
            sgr: None,
            text: &inner[..lead_len],
        });
    }
    let trimmed = trimmed_start.trim_end_matches(char::is_whitespace);
    let trail_start = lead_len + trimmed.len();
    if !trimmed.is_empty() {
        f(ClassifiedToken {
            color: TokenColor::String,
            sgr: None,
            text: trimmed,
        });
    }
    if trail_start < inner.len() {
        f(ClassifiedToken {
            color: TokenColor::Default,
            sgr: None,
            text: &inner[trail_start..],
        });
    }
}

#[inline]
fn is_perl_qw_token(tok: &str) -> bool {
    let bytes = tok.as_bytes();
    bytes.len() >= 3
        && bytes[0] == b'q'
        && bytes[1] == b'w'
        && perl_closing_delim(bytes[2]).is_some()
}

#[inline]
fn is_perl_regex_or_subst_token(tok: &str) -> bool {
    let bytes = tok.as_bytes();
    if let Some(&d) = bytes.get(2)
        && bytes[0] == b'q'
        && bytes[1] == b'r'
        && perl_closing_delim(d).is_some()
    {
        return true;
    }
    if let Some(&d) = bytes.get(1)
        && matches!(bytes[0], b'm' | b's')
        && perl_closing_delim(d).is_some()
    {
        return true;
    }
    false
}

fn for_each_classified_token_dyn<'a>(
    text: &'a str,
    profile: Option<&LangProfile>,
    mut header_hint: HeaderHint<'_>,
    block_comment_state: BlockCommentState,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) {
    let Some(profile) = profile else {
        f(ClassifiedToken {
            color: TokenColor::Default,
            sgr: None,
            text,
        });
        return;
    };
    if text.is_empty() {
        f(ClassifiedToken {
            color: TokenColor::Default,
            sgr: None,
            text,
        });
        return;
    }
    let text = if profile.name == "perl" {
        match block_comment_state.perl {
            PerlMultilineState::Pod => {
                emit_perl_pod_line(text, f);
                return;
            }
            PerlMultilineState::Heredoc { .. } => {
                f(ClassifiedToken {
                    color: TokenColor::String,
                    sgr: None,
                    text,
                });
                return;
            }
            PerlMultilineState::Qw {
                open_delim,
                close_delim,
                depth,
            } => {
                let (closed_at, _) =
                    scan_perl_qw_continuation_end(text, open_delim, close_delim, depth);
                let inner_end = closed_at.unwrap_or(text.len());
                emit_perl_qw_inner(&text[..inner_end], f);
                let Some(cp) = closed_at else {
                    return;
                };
                f(ClassifiedToken {
                    color: TokenColor::Punctuation,
                    sgr: None,
                    text: &text[cp..cp + 1],
                });
                if cp + 1 >= text.len() {
                    return;
                }
                &text[cp + 1..]
            }
            PerlMultilineState::None => {
                if is_perl_pod_opener(text) || is_perl_pod_cut(text) {
                    emit_perl_pod_line(text, f);
                    return;
                }
                text
            }
        }
    } else if block_comment_state.depth > 0 && profile.block_comment {
        let nested = profile.name == "rust";
        let comment_end =
            scan_block_comment_continuation_end(text, block_comment_state.depth, nested);
        let comment_slice = &text[..comment_end];
        let body = comment_slice.trim_start_matches([' ', '\t']);
        let ws_len = comment_slice.len() - body.len();
        if ws_len > 0 {
            f(ClassifiedToken {
                color: TokenColor::Default,
                sgr: None,
                text: &comment_slice[..ws_len],
            });
        }
        if !body.is_empty() {
            let is_header = header_hint.resolve();
            for_each_comment_with_backticks(
                body,
                profile,
                is_header,
                block_comment_state.is_doc,
                f,
            );
        }
        if comment_end >= text.len() {
            return;
        }
        &text[comment_end..]
    } else {
        text
    };
    let has_go_attr = profile.attribute_prefixes.contains(&"//go:");
    let has_rust_attr = profile.attribute_prefixes.contains(&"#[");
    let has_double_bracket_attr = profile.attribute_prefixes.contains(&"[[");
    let has_gnu_attr = profile.attribute_prefixes.contains(&"__attribute__");
    let has_at_attr = profile.attribute_prefixes.contains(&"@");

    let mut last = 0usize;
    let mut expect_pp_directive = false;
    let mut attr_state: Option<AttrState> = None;
    let mut make_state = profile.makefile.then(|| MakefileState::new(text));
    for_each_syntax_token_span(text, profile, |start, end| {
        if start > last {
            f(ClassifiedToken {
                color: TokenColor::Default,
                sgr: None,
                text: &text[last..start],
            });
        }
        let tok = &text[start..end];
        let next = text[end..].chars().next();
        let is_comment = (profile.hash_comment && tok.starts_with('#'))
            || (profile.line_comment && tok.starts_with("//"))
            || (profile.block_comment && tok.starts_with("/*"));
        if is_comment {
            expect_pp_directive = false;
            if has_go_attr && tok.starts_with("//go:") {
                let split = tok
                    .bytes()
                    .position(|b| b.is_ascii_whitespace())
                    .unwrap_or(tok.len());
                f(ClassifiedToken {
                    color: TokenColor::Attribute,
                    sgr: None,
                    text: &tok[..split],
                });
                if split < tok.len() {
                    f(ClassifiedToken {
                        color: TokenColor::Comment,
                        sgr: None,
                        text: &tok[split..],
                    });
                }
                last = end;
                return;
            }
            let is_header = header_hint.resolve();
            let is_doc_block = profile.block_comment
                && tok.starts_with("/*")
                && is_doc_block_opener(tok.as_bytes(), 0);
            for_each_comment_with_backticks(tok, profile, is_header, is_doc_block, f);
            last = end;
            return;
        }

        if profile.name == "perl" && is_perl_qw_token(tok) {
            f(ClassifiedToken {
                color: TokenColor::Keyword,
                sgr: None,
                text: &tok[..2],
            });
            f(ClassifiedToken {
                color: TokenColor::Punctuation,
                sgr: None,
                text: &tok[2..3],
            });
            let open = tok.as_bytes()[2];
            let (close, _) = perl_closing_delim(open).expect("validated qw delimiter");
            let rest = &tok[3..];
            let (closed_at, _) = scan_perl_qw_continuation_end(rest, open, close, 1);
            let inner_end = closed_at.unwrap_or(rest.len());
            emit_perl_qw_inner(&rest[..inner_end], f);
            if let Some(cp) = closed_at {
                f(ClassifiedToken {
                    color: TokenColor::Punctuation,
                    sgr: None,
                    text: &rest[cp..cp + 1],
                });
            }
            last = end;
            return;
        }

        let is_ws = tok.chars().all(char::is_whitespace);
        let color = if let Some(c) = make_state
            .as_mut()
            .and_then(|st| st.classify_token(text, start, end, is_ws, profile))
            .or_else(|| classify_attr_token(&mut attr_state, tok, is_ws))
        {
            c
        } else if tok == "#"
            && !profile.preprocessor_directives.is_empty()
            && is_leading_hws(text, start)
            && next_pp_directive(text, end, profile)
        {
            expect_pp_directive = true;
            TokenColor::Keyword
        } else if has_rust_attr
            && tok == "#"
            && (text[end..].starts_with('[') || text[end..].starts_with("!["))
        {
            attr_state = Some(AttrState::Rust {
                started: false,
                bracket_depth: 0,
                paren_depth: 0,
                in_head: true,
            });
            TokenColor::Punctuation
        } else if has_double_bracket_attr
            && tok == "["
            && let Some(after) = text[end..].strip_prefix('[')
            && skip_hws(after)
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        {
            attr_state = Some(AttrState::DoubleBracket {
                opening: true,
                paren_depth: 0,
                closing_brackets: 0,
            });
            TokenColor::Punctuation
        } else if has_gnu_attr && tok == "__attribute__" {
            if skip_hws(&text[end..]).starts_with("((") {
                attr_state = Some(AttrState::Gnu { paren_depth: 0 });
            }
            TokenColor::Attribute
        } else if has_at_attr
            && tok == "@"
            && is_leading_hws(text, start)
            && next.is_some_and(|c| c.is_alphabetic() || c == '_')
        {
            attr_state = Some(AttrState::At { expect_ident: true });
            TokenColor::Attribute
        } else if is_ws {
            TokenColor::Default
        } else if expect_pp_directive {
            expect_pp_directive = false;
            TokenColor::Keyword
        } else if tok.starts_with('\'') {
            match profile.single_quote {
                SingleQuoteKind::Char(rules) => {
                    if tok.len() >= 2
                        && tok.ends_with('\'')
                        && rules.validate_inner(&tok[1..tok.len() - 1])
                    {
                        TokenColor::CharLiteral
                    } else {
                        TokenColor::Punctuation
                    }
                }
                SingleQuoteKind::String => {
                    if tok.len() >= 2 && tok.ends_with('\'') {
                        TokenColor::String
                    } else {
                        TokenColor::Punctuation
                    }
                }
                SingleQuoteKind::None => TokenColor::Punctuation,
            }
        } else if tok.starts_with('"')
            || tok.starts_with('`')
            || tok.starts_with("r\"")
            || (profile.raw_hash_strings && is_rust_raw_string_token(tok))
            || (profile.python_prefixed_strings && is_python_prefixed_string_token(tok))
        {
            TokenColor::String
        } else if (profile.slash_regex && tok.starts_with('/') && tok.len() >= 3)
            || (profile.name == "perl" && is_perl_regex_or_subst_token(tok))
        {
            TokenColor::Regex
        } else if tok.starts_with("0x")
            || tok.starts_with("0X")
            || tok.chars().next().is_some_and(|c| c.is_ascii_digit())
        {
            TokenColor::Number
        } else if is_ident_token(tok) {
            if profile.name == "perl"
                && start > 0
                && matches!(text.as_bytes()[start - 1], b'$' | b'@' | b'%')
            {
                TokenColor::Default
            } else if profile.is_builtin_type(tok) {
                TokenColor::Type
            } else if profile.is_keyword(tok)
                || profile.is_operator_keyword(tok)
                || (profile.python_prefixed_strings
                    && tok == "type"
                    && is_python_type_alias_keyword(text, start, end, profile))
            {
                TokenColor::Keyword
            } else if profile.is_literal(tok) {
                TokenColor::Literal
            } else if profile.types_by_case && tok.chars().next().is_some_and(|c| c.is_uppercase())
            {
                TokenColor::Type
            } else if next == Some('(') {
                TokenColor::Function
            } else {
                TokenColor::Default
            }
        } else if is_operator_symbol(text, start, end) {
            TokenColor::Operator
        } else {
            TokenColor::Punctuation
        };
        f(ClassifiedToken {
            color,
            sgr: None,
            text: tok,
        });
        last = end;
    });
    if last < text.len() {
        f(ClassifiedToken {
            color: TokenColor::Default,
            sgr: None,
            text: &text[last..],
        });
    }
}

/// Classify a run of text into semantic tokens (plain `text` when there is
/// no profile).
pub fn classify_tokens<'a>(
    text: &'a str,
    profile: Option<&LangProfile>,
) -> Vec<ClassifiedToken<'a>> {
    let mut out = Vec::new();
    for_each_classified_token(text, profile, |t| out.push(t));

    if cfg!(debug_assertions) {
        let total_len: usize = out.iter().map(|t| t.text.len()).sum();
        debug_assert_eq!(
            total_len,
            text.len(),
            "Classified tokens must partition input text exactly"
        );
    }

    out
}

fn for_each_comment_with_backticks<'a>(
    tok: &'a str,
    profile: &LangProfile,
    is_header: bool,
    is_doc_block: bool,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) {
    // Doc comments (`///`, `//!`) are MARKDOWN — rustdoc processes them, so
    // `**bold**`, `*italic*`, `~~strike~~`, `[link](url)`, and `` `code` ``
    // all render. Plain comments (`//`, `/*`, `#`) are NOT markdown; the
    // convention (rust-analyzer, GitHub) is a uniform comment color. The
    // exceptions are inline `` `code` `` spans in any comment and `@tag`
    // directives (e.g. `@param`, `@returns`, `{@link}`) inside `/** ... */`
    // doc blocks.
    let is_line_doc = !is_doc_block && (tok.starts_with("///") || tok.starts_with("//!"));
    // Doc: any markdown trigger opens the splitter. Plain: backticks (and `@` in doc blocks).
    let has_markdown = is_line_doc
        && (tok.contains('`')
            || tok.contains("**")
            || tok.contains("~~")
            || tok.contains('[')
            || tok.contains('|'));
    let has_backtick = tok.contains('`');
    let has_doc_tag = is_doc_block && tok.contains('@');
    if !has_markdown && !has_backtick && !has_doc_tag {
        f(ClassifiedToken {
            color: TokenColor::Comment,
            sgr: None,
            text: tok,
        });
        return;
    }

    let inner_prof = profile;
    let prefix_len = if is_line_doc || (is_doc_block && tok.starts_with("/**")) {
        3
    } else if tok.starts_with("//") || tok.starts_with("/*") {
        2
    } else if tok.starts_with('#') {
        1
    } else {
        0
    };

    if prefix_len > 0 {
        f(ClassifiedToken {
            color: TokenColor::Comment,
            sgr: None,
            text: &tok[..prefix_len],
        });
    }

    let body = &tok[prefix_len..];
    if is_line_doc {
        // Doc comments: full markdown (emphasis, links, code) — the text
        // gaps between markdown spans are comment-colored.
        for_each_markdown_token_dyn_with_header(body, is_header, &mut |mut t| {
            if t.color.is_default() {
                t.color = TokenColor::Comment;
            } else if t.color == TokenColor::Code {
                let parent_sgr = t.sgr;
                for_each_classified_token_dyn(
                    t.text,
                    Some(inner_prof),
                    HeaderHint::Known(false),
                    BlockCommentState::default(),
                    &mut |mut it| {
                        if it.sgr.is_none() {
                            it.sgr = parent_sgr;
                        }
                        f(it);
                    },
                );
                return;
            }
            f(t);
        });
    } else {
        // Plain comments: backtick-only (plus `@tag` in `/** ... */` doc blocks).
        for_each_backtick_token_dyn(body, inner_prof, is_doc_block, f);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DocTagKind {
    Plain,
    TypeOnly,
    TypeOrSymbol { allow_after_type: bool },
    TypeAndParam,
}

fn doc_tag_kind(tag: &str) -> DocTagKind {
    match tag {
        "@returns" | "@return" | "@type" | "@throws" | "@exception" | "@yields" | "@yield"
        | "@satisfies" | "@this" | "@enum" | "@default" | "@lends" => DocTagKind::TypeOnly,
        "@extends" | "@augments" | "@implements" => DocTagKind::TypeOrSymbol {
            allow_after_type: false,
        },
        "@typedef" | "@callback" | "@template" => DocTagKind::TypeOrSymbol {
            allow_after_type: true,
        },
        "@param" | "@arg" | "@argument" | "@property" | "@prop" | "@tparam" => {
            DocTagKind::TypeAndParam
        }
        _ => DocTagKind::Plain,
    }
}

#[inline]
fn skip_hws_bytes(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    i
}

#[inline]
fn is_doc_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || matches!(b, b'_' | b'$')
}

#[inline]
fn is_doc_ident_cont(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$')
}

#[inline]
fn is_doc_token_end(bytes: &[u8], end: usize) -> bool {
    end == bytes.len()
        || matches!(bytes[end], b' ' | b'\t')
        || (bytes[end] == b'*' && end + 1 < bytes.len() && bytes[end + 1] == b'/')
}

/// Scans a balanced `open`..`close` delimiter span starting at `start`,
/// skipping `'...'` and `"..."` string literals with backslash escapes.
/// Returns the byte index immediately after the matching `close`.
fn find_balanced_delim(bytes: &[u8], start: usize, open: u8, close: u8) -> Option<usize> {
    if bytes.get(start) != Some(&open) {
        return None;
    }
    let len = bytes.len();
    let mut depth = 1usize;
    let mut in_quote: Option<u8> = None;
    let mut escaped = false;
    let mut i = start + 1;
    while i < len {
        let b = bytes[i];
        if let Some(q) = in_quote {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == q {
                in_quote = None;
            }
        } else if b == b'\'' || b == b'"' {
            in_quote = Some(b);
        } else if b == open {
            depth += 1;
        } else if b == close {
            depth -= 1;
            if depth == 0 {
                return Some(i + 1);
            }
        }
        i += 1;
    }
    None
}

/// Scans a dotted identifier path `[A-Za-z_$][A-Za-z0-9_$]*(\.[A-Za-z_$][A-Za-z0-9_$]*)*`.
fn scan_doc_ident_path(bytes: &[u8], start: usize) -> Option<usize> {
    let len = bytes.len();
    if start >= len || !is_doc_ident_start(bytes[start]) {
        return None;
    }
    let mut i = start + 1;
    while i < len {
        while i < len && is_doc_ident_cont(bytes[i]) {
            i += 1;
        }
        if i + 1 < len && bytes[i] == b'.' && is_doc_ident_start(bytes[i + 1]) {
            i += 2;
        } else {
            break;
        }
    }
    Some(i)
}

/// Emits a dotted doc identifier path with identifier segments as `Default`
/// (preventing keyword-named params like `from`/`type` from coloring as
/// keywords) and `.` separators as `Punctuation`.
fn emit_doc_ident_path<'a>(text: &'a str, f: &mut dyn FnMut(ClassifiedToken<'a>)) {
    let bytes = text.as_bytes();
    let mut last = 0usize;
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'.' {
            if i > last {
                f(ClassifiedToken {
                    color: TokenColor::Default,
                    sgr: None,
                    text: &text[last..i],
                });
            }
            f(ClassifiedToken {
                color: TokenColor::Punctuation,
                sgr: None,
                text: ".",
            });
            last = i + 1;
        }
    }
    if last < text.len() {
        f(ClassifiedToken {
            color: TokenColor::Default,
            sgr: None,
            text: &text[last..],
        });
    }
}

enum DocParamSpec {
    Optional {
        start: usize,
        name_start: usize,
        name_end: usize,
        eq_pos: Option<usize>,
        end: usize,
    },
    Bare {
        has_rest: bool,
        name_start: usize,
        end: usize,
    },
}

impl DocParamSpec {
    fn end(&self) -> usize {
        match *self {
            Self::Optional { end, .. } | Self::Bare { end, .. } => end,
        }
    }
}

fn parse_doc_param_spec(bytes: &[u8], start: usize) -> Option<DocParamSpec> {
    if bytes.get(start) == Some(&b'[') {
        let end = find_balanced_delim(bytes, start, b'[', b']')?;
        let close_pos = end - 1;
        let name_start = skip_hws_bytes(bytes, start + 1);
        let name_end = scan_doc_ident_path(bytes, name_start)?;
        let after_name = skip_hws_bytes(bytes, name_end);
        let eq_pos = if after_name == close_pos {
            None
        } else if bytes.get(after_name) == Some(&b'=') {
            Some(after_name)
        } else {
            return None;
        };
        return Some(DocParamSpec::Optional {
            start,
            name_start,
            name_end,
            eq_pos,
            end,
        });
    }

    let has_rest = bytes.get(start..start + 3) == Some(b"...");
    let name_start = if has_rest { start + 3 } else { start };
    let end = scan_doc_ident_path(bytes, name_start)?;
    if !is_doc_token_end(bytes, end) {
        return None;
    }
    Some(DocParamSpec::Bare {
        has_rest,
        name_start,
        end,
    })
}

fn emit_doc_param_spec<'a>(
    text: &'a str,
    spec: DocParamSpec,
    profile: &LangProfile,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) {
    match spec {
        DocParamSpec::Optional {
            start,
            name_start,
            name_end,
            eq_pos,
            end,
        } => {
            let close_pos = end - 1;
            f(ClassifiedToken {
                color: TokenColor::Punctuation,
                sgr: None,
                text: "[",
            });
            if name_start > start + 1 {
                f(ClassifiedToken {
                    color: TokenColor::Default,
                    sgr: None,
                    text: &text[start + 1..name_start],
                });
            }
            emit_doc_ident_path(&text[name_start..name_end], f);
            if let Some(eq) = eq_pos {
                if eq > name_end {
                    f(ClassifiedToken {
                        color: TokenColor::Default,
                        sgr: None,
                        text: &text[name_end..eq],
                    });
                }
                f(ClassifiedToken {
                    color: TokenColor::Operator,
                    sgr: None,
                    text: "=",
                });
                let default_expr = &text[eq + 1..close_pos];
                if !default_expr.is_empty() {
                    for_each_classified_token_dyn(
                        default_expr,
                        Some(profile),
                        HeaderHint::Known(false),
                        BlockCommentState::default(),
                        f,
                    );
                }
            } else if close_pos > name_end {
                f(ClassifiedToken {
                    color: TokenColor::Default,
                    sgr: None,
                    text: &text[name_end..close_pos],
                });
            }
            f(ClassifiedToken {
                color: TokenColor::Punctuation,
                sgr: None,
                text: "]",
            });
        }
        DocParamSpec::Bare {
            has_rest,
            name_start,
            end,
        } => {
            if has_rest {
                f(ClassifiedToken {
                    color: TokenColor::Operator,
                    sgr: None,
                    text: "...",
                });
            }
            emit_doc_ident_path(&text[name_start..end], f);
        }
    }
}

/// Highlights JSDoc / JavaDoc / Doxygen `@tag` directives (`@[A-Za-z][A-Za-z0-9_]*`),
/// optional `{Type}` expressions, parameter names (including `[name=default]`),
/// and type-symbol targets inside `/** ... */` doc-block prose. Leaves emails
/// (`user@example.com`), `<btn>@x,y`, scoped package names (`@scope/pkg`), and
/// trailing prose descriptions as plain `Comment`.
fn for_each_doc_tag_token_dyn<'a>(
    text: &'a str,
    start_at_boundary: bool,
    profile: &LangProfile,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut last = 0usize;
    let mut i = 0usize;

    while i < len {
        if bytes[i] == b'@' {
            let left_ok = if i == 0 {
                start_at_boundary
            } else {
                matches!(bytes[i - 1], b' ' | b'\t' | b'{')
            };
            if left_ok && i + 1 < len && bytes[i + 1].is_ascii_alphabetic() {
                let mut end = i + 2;
                while end < len && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                    end += 1;
                }
                let right_ok = end == len
                    || matches!(bytes[end], b' ' | b'\t' | b'}')
                    || (bytes[end] == b'*' && end + 1 < len && bytes[end + 1] == b'/');
                if right_ok {
                    if i > last {
                        f(ClassifiedToken {
                            color: TokenColor::Comment,
                            sgr: None,
                            text: &text[last..i],
                        });
                    }
                    let tag = &text[i..end];
                    f(ClassifiedToken {
                        color: TokenColor::Attribute,
                        sgr: None,
                        text: tag,
                    });
                    let mut cursor = end;
                    let kind = doc_tag_kind(tag);
                    if kind != DocTagKind::Plain {
                        let mut has_type = false;
                        let ws_end = skip_hws_bytes(bytes, cursor);
                        if ws_end > cursor
                            && bytes.get(ws_end) == Some(&b'{')
                            && let Some(type_end) = find_balanced_delim(bytes, ws_end, b'{', b'}')
                        {
                            f(ClassifiedToken {
                                color: TokenColor::Comment,
                                sgr: None,
                                text: &text[cursor..ws_end],
                            });
                            for_each_classified_token_dyn(
                                &text[ws_end..type_end],
                                Some(profile),
                                HeaderHint::Known(false),
                                BlockCommentState::default(),
                                f,
                            );
                            cursor = type_end;
                            has_type = true;
                        }
                        match kind {
                            DocTagKind::TypeAndParam => {
                                let p_start = skip_hws_bytes(bytes, cursor);
                                if p_start > cursor
                                    && let Some(spec) = parse_doc_param_spec(bytes, p_start)
                                {
                                    let p_end = spec.end();
                                    f(ClassifiedToken {
                                        color: TokenColor::Comment,
                                        sgr: None,
                                        text: &text[cursor..p_start],
                                    });
                                    emit_doc_param_spec(text, spec, profile, f);
                                    cursor = p_end;
                                }
                            }
                            DocTagKind::TypeOrSymbol { allow_after_type }
                                if allow_after_type || !has_type =>
                            {
                                let s_start = skip_hws_bytes(bytes, cursor);
                                if s_start > cursor
                                    && let Some(s_end) = scan_doc_ident_path(bytes, s_start)
                                    && is_doc_token_end(bytes, s_end)
                                {
                                    f(ClassifiedToken {
                                        color: TokenColor::Comment,
                                        sgr: None,
                                        text: &text[cursor..s_start],
                                    });
                                    for_each_classified_token_dyn(
                                        &text[s_start..s_end],
                                        Some(profile),
                                        HeaderHint::Known(false),
                                        BlockCommentState::default(),
                                        f,
                                    );
                                    cursor = s_end;
                                }
                            }
                            _ => {}
                        }
                    }
                    last = cursor;
                    i = cursor;
                    continue;
                }
            }
        }
        i += 1;
    }

    if last < len {
        f(ClassifiedToken {
            color: TokenColor::Comment,
            sgr: None,
            text: &text[last..],
        });
    }
}

fn for_each_backtick_token_dyn<'a>(
    body: &'a str,
    profile: &LangProfile,
    is_doc_block: bool,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) {
    static BACKTICK: OnceLock<Regex> = OnceLock::new();
    let re = BACKTICK.get_or_init(|| Regex::new(r"`[^`\n]+`").expect("the comment backtick"));
    let emit_prose =
        |slice: &'a str, start_at_boundary: bool, f: &mut dyn FnMut(ClassifiedToken<'a>)| {
            if is_doc_block && slice.contains('@') {
                for_each_doc_tag_token_dyn(slice, start_at_boundary, profile, f);
            } else {
                f(ClassifiedToken {
                    color: TokenColor::Comment,
                    sgr: None,
                    text: slice,
                });
            }
        };
    let mut last = 0usize;
    for m in re.find_iter(body) {
        if m.start() > last {
            emit_prose(&body[last..m.start()], last == 0, f);
        }
        f(ClassifiedToken {
            color: TokenColor::Delimiter,
            sgr: None,
            text: "`",
        });
        let inner = &m.as_str()[1..m.as_str().len() - 1];
        for_each_classified_token_dyn(
            inner,
            Some(profile),
            HeaderHint::Known(false),
            BlockCommentState::default(),
            f,
        );
        f(ClassifiedToken {
            color: TokenColor::Delimiter,
            sgr: None,
            text: "`",
        });
        last = m.end();
    }
    if last < body.len() {
        emit_prose(&body[last..], last == 0, f);
    }
}

pub fn for_each_line_classified_token<'a>(
    text: &'a str,
    file_profile: Option<&LangProfile>,
    region: Option<&FenceRegion>,
    f: impl FnMut(ClassifiedToken<'a>),
) {
    for_each_line_classified_token_with_next(text, None, file_profile, region, f);
}

pub fn for_each_line_classified_token_with_next<'a>(
    text: &'a str,
    next_line: Option<&str>,
    file_profile: Option<&LangProfile>,
    region: Option<&FenceRegion>,
    f: impl FnMut(ClassifiedToken<'a>),
) {
    for_each_line_classified_token_with_context(
        text,
        next_line,
        file_profile,
        region,
        BlockCommentState::default(),
        f,
    );
}

pub fn for_each_line_classified_token_with_context<'a>(
    text: &'a str,
    next_line: Option<&str>,
    file_profile: Option<&LangProfile>,
    region: Option<&FenceRegion>,
    block_comment_state: BlockCommentState,
    mut f: impl FnMut(ClassifiedToken<'a>),
) {
    let hint = HeaderHint::Lazy(next_line);
    match region {
        Some(r) => {
            let profile = r.lang.as_deref().and_then(lang_profile);
            match (
                profile.as_ref(),
                file_profile.and_then(|p| p.fence_strip.as_ref()),
            ) {
                (Some(p), Some(strip)) => {
                    if let Some(m) = strip.find(text)
                        && m.start() == 0
                        && m.end() > 0
                    {
                        f(ClassifiedToken {
                            color: TokenColor::Comment,
                            sgr: None,
                            text: &text[..m.end()],
                        });
                        for_each_classified_token_dyn(
                            &text[m.end()..],
                            Some(p),
                            hint,
                            block_comment_state,
                            &mut f,
                        );
                        return;
                    }
                    for_each_classified_token_dyn(text, Some(p), hint, block_comment_state, &mut f);
                }
                _ => {
                    for_each_classified_token_dyn(text, profile, hint, block_comment_state, &mut f)
                }
            }
        }
        None => {
            if file_profile.is_some_and(|p| p.markdown) {
                let is_header = next_line.is_some_and(is_line_alignment_row);
                for_each_markdown_token_with_header(text, is_header, f);
            } else {
                for_each_classified_token_dyn(
                    text,
                    file_profile,
                    hint,
                    block_comment_state,
                    &mut f,
                );
            }
        }
    }
}

pub fn classify_line<'a>(
    text: &'a str,
    file_profile: Option<&LangProfile>,
    region: Option<&FenceRegion>,
) -> Vec<ClassifiedToken<'a>> {
    classify_line_with_next(text, None, file_profile, region)
}

pub fn classify_line_with_state<'a>(
    text: &'a str,
    file_profile: Option<&LangProfile>,
    region: Option<&FenceRegion>,
    block_comment_state: BlockCommentState,
) -> Vec<ClassifiedToken<'a>> {
    let mut out = Vec::new();
    for_each_line_classified_token_with_context(
        text,
        None,
        file_profile,
        region,
        block_comment_state,
        |t| out.push(t),
    );
    out
}

pub fn classify_line_with_next<'a>(
    text: &'a str,
    next_line: Option<&str>,
    file_profile: Option<&LangProfile>,
    region: Option<&FenceRegion>,
) -> Vec<ClassifiedToken<'a>> {
    let mut out = Vec::new();
    for_each_line_classified_token_with_next(text, next_line, file_profile, region, |t| {
        out.push(t)
    });
    out
}

#[cfg(test)]
mod tests;
