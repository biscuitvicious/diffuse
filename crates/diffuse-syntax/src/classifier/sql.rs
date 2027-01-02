//! Per-line syntax classifier for SQL (`.sql`, PostgreSQL, SQLite, MySQL, T-SQL).
//!
//! Handles `--` line comments, `/* ... */` block comments (single-line and
//! multi-line via `BlockCommentState`), case-insensitive DDL/DML keywords,
//! builtin types, literals, function calls, single-quoted strings with `''`
//! escaping (plus `E'...'` / `B'...'` / `X'...'` prefixes and `$$...$$`),
//! double-quoted and backtick identifiers, numeric literals, bind parameters
//! (`$1`, `:name`), and SQL operators.

use crate::{color::TokenColor, profile::LangProfile};

use super::token::ClassifiedToken;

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
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$')
}

/// Scan a SQL quoted token where `quote` escapes itself by doubling (`''`, `""`).
fn scan_doubled_quote(bytes: &[u8], start: usize, quote: u8) -> usize {
    let n = bytes.len();
    let mut j = start + 1;
    while j < n {
        if bytes[j] == quote {
            if j + 1 < n && bytes[j + 1] == quote {
                j += 2;
            } else {
                return j + 1;
            }
        } else {
            j += 1;
        }
    }
    n
}

fn scan_number(bytes: &[u8], start: usize) -> usize {
    let n = bytes.len();
    if bytes[start] == b'0' && start + 1 < n && matches!(bytes[start + 1], b'x' | b'X') {
        let mut j = start + 2;
        while j < n && (bytes[j].is_ascii_hexdigit() || bytes[j] == b'_') {
            j += 1;
        }
        return if j > start + 2 { j } else { start + 1 };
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
        while k < n && bytes[k].is_ascii_digit() {
            k += 1;
        }
        if k > d_start {
            j = k;
        }
    }
    j
}

fn classify_word(
    word: &str,
    text: &str,
    end: usize,
    profile: &LangProfile,
    suppress_fn: bool,
) -> (TokenColor, bool) {
    let bytes = word.as_bytes();
    if bytes.len() <= 32 {
        let mut buf = [0u8; 32];
        for (dst, &src) in buf[..bytes.len()].iter_mut().zip(bytes) {
            *dst = src.to_ascii_lowercase();
        }
        if let Ok(lower) = std::str::from_utf8(&buf[..bytes.len()]) {
            if profile.is_literal(lower) {
                return (TokenColor::Literal, false);
            }
            if profile.is_builtin_type(lower) {
                return (TokenColor::Type, false);
            }
            if profile.is_keyword(lower) || profile.is_operator_keyword(lower) {
                let next_suppress = matches!(
                    lower,
                    "table" | "references" | "into" | "using" | "as" | "on"
                ) || (suppress_fn && matches!(lower, "if" | "not" | "exists"));
                return (TokenColor::Keyword, next_suppress);
            }
        }
    }
    let rest = text[end..].trim_start_matches([' ', '\t']);
    let color = if !suppress_fn && rest.starts_with('(') {
        TokenColor::Function
    } else {
        TokenColor::Default
    };
    let next_suppress = suppress_fn && rest.starts_with('.');
    (color, next_suppress)
}

/// Classify a single line (or post-block-comment remainder) of SQL.
pub(super) fn for_each_sql_token<'a>(
    text: &'a str,
    profile: &LangProfile,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut suppress_fn = false;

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

        // Line comment `-- ...`
        if b == b'-' && i + 1 < n && bytes[i + 1] == b'-' {
            emit(&text[i..], TokenColor::Comment, f);
            break;
        }

        // Block comment `/* ... */` (closed on line or unclosed to EOL)
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
            let mut j = i + 2;
            while j + 1 < n && !(bytes[j] == b'*' && bytes[j + 1] == b'/') {
                j += 1;
            }
            let end = if j + 1 < n { j + 2 } else { n };
            emit(&text[i..end], TokenColor::Comment, f);
            i = end;
            continue;
        }

        // Single-quoted string with `''` escaping.
        if b == b'\'' {
            let end = scan_doubled_quote(bytes, i, b'\'');
            emit(&text[i..end], TokenColor::String, f);
            i = end;
            suppress_fn = false;
            continue;
        }

        // Prefixed SQL strings: `E'...'`, `B'...'`, `X'...'`, `N'...'`.
        if matches!(b.to_ascii_uppercase(), b'E' | b'B' | b'X' | b'N')
            && i + 1 < n
            && bytes[i + 1] == b'\''
        {
            let end = scan_doubled_quote(bytes, i + 1, b'\'');
            emit(&text[i..end], TokenColor::String, f);
            i = end;
            suppress_fn = false;
            continue;
        }

        // Dollar-quoted string `$$...$$`, or unclosed multi-line `$$` delimiter.
        if b == b'$' && i + 1 < n && bytes[i + 1] == b'$' {
            if let Some(rel) = text[i + 2..].find("$$") {
                let end = i + 2 + rel + 2;
                emit(&text[i..end], TokenColor::String, f);
                i = end;
            } else {
                emit(&text[i..i + 2], TokenColor::Punctuation, f);
                i += 2;
            }
            suppress_fn = false;
            continue;
        }

        // Double-quoted identifier (`"col"`, `"a""b"`) or MySQL backtick identifier.
        if b == b'"' || b == b'`' {
            let end = scan_doubled_quote(bytes, i, b);
            emit(&text[i..end], TokenColor::Default, f);
            i = end;
            suppress_fn = false;
            continue;
        }

        // Positional bind parameter (`$1`, `$23`).
        if b == b'$' && i + 1 < n && bytes[i + 1].is_ascii_digit() {
            let start = i;
            i += 1;
            while i < n && bytes[i].is_ascii_digit() {
                i += 1;
            }
            emit(&text[start..i], TokenColor::Type, f);
            suppress_fn = false;
            continue;
        }

        // Numbers.
        if b.is_ascii_digit() {
            let end = scan_number(bytes, i);
            emit(&text[i..end], TokenColor::Number, f);
            i = end;
            suppress_fn = false;
            continue;
        }

        // Multi-character operators (longest match first).
        if i + 3 <= n {
            let tri = &text[i..i + 3];
            if matches!(tri, "->>" | "!~*") {
                emit(tri, TokenColor::Operator, f);
                i += 3;
                suppress_fn = false;
                continue;
            }
        }
        if i + 2 <= n {
            let bi = &text[i..i + 2];
            if matches!(
                bi,
                "<>" | "!="
                    | "<="
                    | ">="
                    | "||"
                    | "::"
                    | ":="
                    | "->"
                    | "@>"
                    | "<@"
                    | "!~"
                    | "~*"
                    | "&&"
            ) {
                emit(bi, TokenColor::Operator, f);
                i += 2;
                suppress_fn = false;
                continue;
            }
        }

        // Named bind parameter `:name` (skip when preceded by `:` so `::type` is not split).
        if b == b':'
            && (i == 0 || bytes[i - 1] != b':')
            && i + 1 < n
            && is_ident_start(bytes[i + 1])
        {
            let start = i;
            i += 2;
            while i < n && is_ident_cont(bytes[i]) {
                i += 1;
            }
            emit(&text[start..i], TokenColor::Type, f);
            suppress_fn = false;
            continue;
        }

        // Identifiers, keywords, types, literals, and function calls.
        if is_ident_start(b) {
            let start = i;
            i += 1;
            while i < n && is_ident_cont(bytes[i]) {
                i += 1;
            }
            let word = &text[start..i];
            let (color, next_suppress) = classify_word(word, text, i, profile, suppress_fn);
            suppress_fn = next_suppress;
            emit(word, color, f);
            continue;
        }

        // Single-character operators and punctuation.
        if matches!(
            b,
            b'=' | b'<'
                | b'>'
                | b'+'
                | b'-'
                | b'*'
                | b'/'
                | b'%'
                | b'~'
                | b'&'
                | b'|'
                | b'^'
                | b'!'
        ) {
            emit(&text[i..i + 1], TokenColor::Operator, f);
            i += 1;
            suppress_fn = false;
            continue;
        }
        if matches!(b, b'(' | b')' | b'[' | b']' | b',' | b';' | b'.' | b':') {
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            if b != b'.' {
                suppress_fn = false;
            }
            i += 1;
            continue;
        }

        let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
        emit(&text[i..i + ch_len], TokenColor::Default, f);
        suppress_fn = false;
        i += ch_len;
    }
}
