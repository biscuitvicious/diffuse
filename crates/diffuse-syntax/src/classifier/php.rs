//! Per-line syntax classifier for PHP code (`php_code`).
//!
//! Handles `<?php`/`<?=`/`?>` tags, `//` and `#` line comments (preserving
//! PHP 8 `#[...]` attribute heads as `Attribute` while tokenizing arguments
//! normally), `/* ... */` inline block comments, single- and double-quoted strings with backslash escapes,
//! heredoc/nowdoc openers (`<<<'ID'` / `<<<ID`), `$this` (`Keyword`) and
//! variables (`$` as `Punctuation`, `name` as `Default`), numeric literals (`0x`, `0b`, `0o`, `_`,
//! floats, exponents), PHP 8 operators (`?->`, `??=`, `<=>`, `===`, `!==`,
//! `...`, `->`, `::`, `=>`, `??`), builtin and PascalCase types, magic
//! constants (`__DIR__`, etc.), and function declarations/calls.

use crate::{
    color::TokenColor,
    profile::{LangProfile, comment::is_doc_block_opener},
};

use super::token::{ClassifiedToken, for_each_comment_with_backticks};

#[inline]
fn emit<'a>(text: &'a str, color: TokenColor, f: &mut dyn FnMut(ClassifiedToken<'a>)) {
    if !text.is_empty() {
        f(ClassifiedToken {
            color,
            sgr: None,
            text,
        });
    }
}

#[inline]
fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

#[inline]
fn is_ident_cont(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Match `<?php` (ASCII case-insensitive, followed by EOF or whitespace) or `<?=`
/// at byte offset `0` of `bytes`, returning its tag length.
#[inline]
pub(crate) fn match_php_open_tag(bytes: &[u8]) -> Option<usize> {
    if bytes.starts_with(b"<?=") {
        return Some(3);
    }
    if bytes.len() >= 5
        && bytes[..5].eq_ignore_ascii_case(b"<?php")
        && bytes.get(5).is_none_or(u8::is_ascii_whitespace)
    {
        return Some(5);
    }
    None
}

fn scan_quoted(bytes: &[u8], start: usize, quote: u8) -> usize {
    let n = bytes.len();
    let mut j = start + 1;
    while j < n {
        if bytes[j] == b'\\' {
            j = (j + 2).min(n);
            continue;
        }
        if bytes[j] == quote {
            return j + 1;
        }
        j += 1;
    }
    n
}

#[derive(Clone, Copy)]
struct PhpAttrState {
    bracket_depth: usize,
    paren_depth: usize,
    in_head: bool,
}

fn scan_number(bytes: &[u8], start: usize) -> usize {
    let n = bytes.len();
    if bytes[start] == b'0' && start + 1 < n {
        match bytes[start + 1] {
            b'x' | b'X' => {
                let mut j = start + 2;
                while j < n && (bytes[j].is_ascii_hexdigit() || bytes[j] == b'_') {
                    j += 1;
                }
                return if j > start + 2 { j } else { start + 1 };
            }
            b'b' | b'B' => {
                let mut j = start + 2;
                while j < n && matches!(bytes[j], b'0' | b'1' | b'_') {
                    j += 1;
                }
                return if j > start + 2 { j } else { start + 1 };
            }
            b'o' | b'O' => {
                let mut j = start + 2;
                while j < n && (matches!(bytes[j], b'0'..=b'7' | b'_')) {
                    j += 1;
                }
                return if j > start + 2 { j } else { start + 1 };
            }
            _ => {}
        }
    }
    let mut j = start;
    while j < n && (bytes[j].is_ascii_digit() || bytes[j] == b'_') {
        j += 1;
    }
    if j + 1 < n && bytes[j] == b'.' && bytes[j + 1].is_ascii_digit() {
        j += 2;
        while j < n && (bytes[j].is_ascii_digit() || bytes[j] == b'_') {
            j += 1;
        }
    }
    if j < n && matches!(bytes[j], b'e' | b'E') {
        let mut k = j + 1;
        if k < n && matches!(bytes[k], b'+' | b'-') {
            k += 1;
        }
        let d_start = k;
        while k < n && (bytes[k].is_ascii_digit() || bytes[k] == b'_') {
            k += 1;
        }
        if k > d_start {
            j = k;
        }
    }
    j
}

/// Classify a single line (or inline `<?php ... ?>` body / post-block-comment remainder) of PHP.
pub(super) fn for_each_php_token<'a>(
    text: &'a str,
    profile: &LangProfile,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut expect_fn_name = false;
    let mut attr: Option<PhpAttrState> = None;

    while i < n {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            let start = i;
            while i < n && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            emit(&text[start..i], TokenColor::Default, f);
            continue;
        }

        // PHP open/close tags (`<?php`, `<?=`, `?>`).
        if b == b'<'
            && let Some(tag_len) = match_php_open_tag(&bytes[i..])
        {
            emit(&text[i..i + tag_len], TokenColor::Punctuation, f);
            i += tag_len;
            expect_fn_name = false;
            continue;
        }
        if bytes[i..].starts_with(b"?>") {
            emit(&text[i..i + 2], TokenColor::Punctuation, f);
            i += 2;
            expect_fn_name = false;
            continue;
        }

        // PHP 8 attribute opener `#[` (head highlighted as Attribute; arguments tokenized normally).
        if attr.is_none() && bytes[i..].starts_with(b"#[") {
            emit(&text[i..i + 2], TokenColor::Punctuation, f);
            attr = Some(PhpAttrState {
                bracket_depth: 1,
                paren_depth: 0,
                in_head: true,
            });
            i += 2;
            expect_fn_name = false;
            continue;
        }

        // Line comments (`// ...` and `# ...`).
        if bytes[i..].starts_with(b"//") || b == b'#' {
            emit(&text[i..], TokenColor::Comment, f);
            break;
        }

        // Inline block comment `/* ... */` (closed or unclosed to EOL);
        // `/** ... */` doc blocks highlight PHPDoc `@tag` directives and types.
        if bytes[i..].starts_with(b"/*") {
            let mut j = i + 2;
            while j + 1 < n && !(bytes[j] == b'*' && bytes[j + 1] == b'/') {
                j += 1;
            }
            let end = if j + 1 < n { j + 2 } else { n };
            if is_doc_block_opener(bytes, i) {
                for_each_comment_with_backticks(&text[i..end], profile, false, true, f);
            } else {
                emit(&text[i..end], TokenColor::Comment, f);
            }
            i = end;
            continue;
        }

        // Heredoc / nowdoc opener (`<<<'ID'`, `<<<"ID"`, `<<<ID`).
        if bytes[i..].starts_with(b"<<<") {
            let mut j = i + 3;
            while j < n && matches!(bytes[j], b' ' | b'\t') {
                j += 1;
            }
            let quote = (j < n && matches!(bytes[j], b'\'' | b'"')).then(|| {
                let q = bytes[j];
                j += 1;
                q
            });
            let id_start = j;
            while j < n && is_ident_cont(bytes[j]) {
                j += 1;
            }
            if j > id_start {
                if let Some(q) = quote
                    && j < n
                    && bytes[j] == q
                {
                    j += 1;
                }
                emit(&text[i..j], TokenColor::String, f);
                i = j;
                expect_fn_name = false;
                continue;
            }
        }

        // Single- or double-quoted string.
        if b == b'\'' || b == b'"' {
            let end = scan_quoted(bytes, i, b);
            emit(&text[i..end], TokenColor::String, f);
            i = end;
            expect_fn_name = false;
            continue;
        }

        // Variable (`$this` as Keyword; other `$name` splits `$` as Punctuation and `name` as Default).
        if b == b'$' && i + 1 < n && is_ident_start(bytes[i + 1]) {
            let start = i;
            i += 2;
            while i < n && is_ident_cont(bytes[i]) {
                i += 1;
            }
            let var = &text[start..i];
            if var == "$this" {
                emit(var, TokenColor::Keyword, f);
            } else {
                emit(&text[start..start + 1], TokenColor::Punctuation, f);
                emit(&text[start + 1..i], TokenColor::Default, f);
            }
            expect_fn_name = false;
            continue;
        }

        // Numbers.
        if b.is_ascii_digit() {
            let end = scan_number(bytes, i);
            emit(&text[i..end], TokenColor::Number, f);
            i = end;
            expect_fn_name = false;
            continue;
        }

        // Multi-character operators (longest match first).
        if i + 3 <= n {
            let tri = &text[i..i + 3];
            if matches!(tri, "===" | "!==" | "<=>" | "??=" | "?->" | "...") {
                emit(tri, TokenColor::Operator, f);
                i += 3;
                expect_fn_name = false;
                continue;
            }
        }
        if i + 2 <= n {
            let bi = &text[i..i + 2];
            if matches!(
                bi,
                "==" | "!="
                    | "<="
                    | ">="
                    | "&&"
                    | "||"
                    | "??"
                    | "->"
                    | "::"
                    | "=>"
                    | "++"
                    | "--"
                    | "**"
                    | "+="
                    | "-="
                    | "*="
                    | "/="
                    | ".="
                    | "%="
                    | "&="
                    | "|="
                    | "^="
            ) {
                emit(bi, TokenColor::Operator, f);
                i += 2;
                expect_fn_name = false;
                continue;
            }
        }

        // Identifiers, magic constants, keywords, types, and functions.
        if is_ident_start(b) {
            let start = i;
            i += 1;
            while i < n && is_ident_cont(bytes[i]) {
                i += 1;
            }
            let word = &text[start..i];
            let after_ws = text[i..].trim_start_matches([' ', '\t']);
            let prev_expect_fn = expect_fn_name;
            expect_fn_name = false;

            let in_attr_head =
                attr.is_some_and(|st| st.in_head && st.paren_depth == 0 && st.bracket_depth == 1);
            let color = if in_attr_head {
                TokenColor::Attribute
            } else if prev_expect_fn {
                TokenColor::Function
            } else if profile.is_literal(word) {
                TokenColor::Literal
            } else if word.len() <= 24 {
                let mut buf = [0u8; 24];
                for (dst, &src) in buf[..word.len()].iter_mut().zip(word.as_bytes()) {
                    *dst = src.to_ascii_lowercase();
                }
                let lower = std::str::from_utf8(&buf[..word.len()]).unwrap_or(word);
                if matches!(lower, "true" | "false" | "null") {
                    TokenColor::Literal
                } else if profile.is_builtin_type(lower) {
                    TokenColor::Type
                } else if profile.is_keyword(lower) || profile.is_operator_keyword(lower) {
                    expect_fn_name = lower == "function";
                    TokenColor::Keyword
                } else if word.as_bytes()[0].is_ascii_uppercase() {
                    TokenColor::Type
                } else if after_ws.starts_with('(') {
                    TokenColor::Function
                } else {
                    TokenColor::Default
                }
            } else if word.as_bytes()[0].is_ascii_uppercase() {
                TokenColor::Type
            } else if after_ws.starts_with('(') {
                TokenColor::Function
            } else {
                TokenColor::Default
            };
            emit(word, color, f);
            continue;
        }

        // Single-character operators and punctuation.
        if matches!(
            b,
            b'+' | b'-'
                | b'*'
                | b'/'
                | b'%'
                | b'='
                | b'<'
                | b'>'
                | b'!'
                | b'&'
                | b'|'
                | b'^'
                | b'~'
                | b'?'
                | b'.'
        ) {
            emit(&text[i..i + 1], TokenColor::Operator, f);
            i += 1;
            expect_fn_name = false;
            continue;
        }
        if matches!(
            b,
            b'(' | b')' | b'[' | b']' | b'{' | b'}' | b';' | b',' | b':' | b'\\'
        ) {
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            if let Some(ref mut st) = attr {
                match b {
                    b'(' => {
                        st.paren_depth += 1;
                        st.in_head = false;
                    }
                    b')' => {
                        st.paren_depth = st.paren_depth.saturating_sub(1);
                    }
                    b'[' => {
                        st.bracket_depth += 1;
                    }
                    b']' => {
                        st.bracket_depth = st.bracket_depth.saturating_sub(1);
                        if st.bracket_depth == 0 {
                            attr = None;
                        }
                    }
                    b',' if st.paren_depth == 0 && st.bracket_depth == 1 => {
                        st.in_head = true;
                    }
                    _ => {}
                }
            }
            i += 1;
            expect_fn_name = false;
            continue;
        }

        let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
        emit(&text[i..i + ch_len], TokenColor::Default, f);
        expect_fn_name = false;
        i += ch_len;
    }
}
