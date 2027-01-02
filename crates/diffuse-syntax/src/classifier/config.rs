//! Per-line syntax classifiers for YAML, TOML, and JSON / JSONC.
//!
//! Distinguishes mapping/object keys (`TokenColor::Attribute`), TOML section
//! headers and YAML anchors/aliases/tags (`TokenColor::Type`), strings,
//! numbers, booleans/null/dates (`TokenColor::Literal`), comments, and
//! structural punctuation while preserving exact input bytes.

use crate::color::TokenColor;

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

/// Dispatch a single line for `"yaml"`, `"toml"`, or `"json"`.
pub(super) fn for_each_config_token<'a>(
    text: &'a str,
    profile_name: &str,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) {
    match profile_name {
        "yaml" => for_each_yaml_token(text, f),
        "toml" => for_each_toml_token(text, f),
        "json" => for_each_json_token(text, f),
        _ => emit(text, TokenColor::Default, f),
    }
}

/// Scan a quoted string starting at `start`, returning `(end_offset, has_close)`.
/// Backslash escapes are honored for `"` (and `'` when `escape_single` is true).
fn scan_quoted(bytes: &[u8], start: usize, escape_single: bool) -> (usize, bool) {
    let q = bytes[start];
    let n = bytes.len();
    let escape = q == b'"' || escape_single;
    let mut i = start + 1;
    while i < n {
        let b = bytes[i];
        if escape && b == b'\\' {
            i = (i + 2).min(n);
        } else if q == b'\'' && !escape_single && b == b'\'' && bytes.get(i + 1) == Some(&b'\'') {
            i += 2;
        } else if b == q {
            return (i + 1, true);
        } else {
            i += 1;
        }
    }
    (n, false)
}

#[inline]
fn skip_ws(bytes: &[u8], mut i: usize, end: usize) -> usize {
    while i < end && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

fn is_number_token(s: &str) -> bool {
    let bytes = s.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    let mut i = 0usize;
    if matches!(first, b'-' | b'+') {
        i += 1;
        if i >= bytes.len() {
            return false;
        }
    }
    // Hex / octal / binary integer prefixes (e.g., `0xff`, `0o755`, `0b1010`).
    if bytes[i] == b'0' && i + 1 < bytes.len() {
        match bytes[i + 1] {
            b'x' | b'X' => {
                let rest = &bytes[i + 2..];
                return !rest.is_empty()
                    && rest.iter().all(|b| b.is_ascii_hexdigit() || *b == b'_');
            }
            b'o' | b'O' => {
                let rest = &bytes[i + 2..];
                return !rest.is_empty() && rest.iter().all(|b| matches!(*b, b'0'..=b'7' | b'_'));
            }
            b'b' | b'B' => {
                let rest = &bytes[i + 2..];
                return !rest.is_empty() && rest.iter().all(|b| matches!(*b, b'0' | b'1' | b'_'));
            }
            _ => {}
        }
    }
    if !bytes[i].is_ascii_digit() {
        return false;
    }
    let mut saw_dot = false;
    let mut saw_exp = false;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_digit() || b == b'_' {
            i += 1;
        } else if b == b'.' && !saw_dot && !saw_exp {
            saw_dot = true;
            i += 1;
            if i >= bytes.len() || !bytes[i].is_ascii_digit() {
                return false;
            }
        } else if matches!(b, b'e' | b'E') && !saw_exp {
            saw_exp = true;
            i += 1;
            if i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
                i += 1;
            }
            if i >= bytes.len() || !bytes[i].is_ascii_digit() {
                return false;
            }
        } else {
            return false;
        }
    }
    true
}

fn is_toml_datetime(s: &str) -> bool {
    let b = s.as_bytes();
    // YYYY-MM-DD (optionally followed by T/t/space time).
    if b.len() >= 10
        && b[0..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'-'
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[7] == b'-'
        && b[8..10].iter().all(u8::is_ascii_digit)
    {
        return true;
    }
    // HH:MM:SS local time.
    b.len() >= 8
        && b[0..2].iter().all(u8::is_ascii_digit)
        && b[2] == b':'
        && b[3..5].iter().all(u8::is_ascii_digit)
        && b[5] == b':'
        && b[6..8].iter().all(u8::is_ascii_digit)
}

// ---------------------------------------------------------------------------
// YAML
// ---------------------------------------------------------------------------

/// Find a top-level YAML mapping key colon starting at `i` (where `bytes[i]` is
/// non-whitespace). Returns `(key_end, colon_idx)` if valid (`:` followed by
/// EOL or ASCII whitespace, not preceded by `#`).
fn find_yaml_unquoted_key(bytes: &[u8], i: usize, end: usize) -> Option<(usize, usize)> {
    let mut j = i;
    while j < end {
        let b = bytes[j];
        if b == b':' {
            let after = bytes.get(j + 1);
            let is_sep = j + 1 >= end || after.is_some_and(u8::is_ascii_whitespace);
            if is_sep && j > i {
                let mut key_end = j;
                while key_end > i && bytes[key_end - 1].is_ascii_whitespace() {
                    key_end -= 1;
                }
                return (key_end > i).then_some((key_end, j));
            }
            // URL scheme (`https://`) or non-separator colon — keep scanning.
            j += 1;
            continue;
        }
        if b == b'#' && (j == i || bytes[j - 1].is_ascii_whitespace()) {
            return None;
        }
        if matches!(b, b'{' | b'}' | b'[' | b']' | b',') {
            return None;
        }
        j += 1;
    }
    None
}

fn emit_yaml_value<'a>(
    text: &'a str,
    mut i: usize,
    end: usize,
    in_flow: bool,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) {
    let bytes = text.as_bytes();
    while i < end {
        let ws_end = skip_ws(bytes, i, end);
        if ws_end > i {
            emit(&text[i..ws_end], TokenColor::Default, f);
            i = ws_end;
            continue;
        }
        let b = bytes[i];
        if b == b'#' && (i == 0 || bytes[i - 1].is_ascii_whitespace()) {
            emit(&text[i..end], TokenColor::Comment, f);
            return;
        }
        if b == b'"' || b == b'\'' {
            let (q_end, has_close) = scan_quoted(bytes, i, b == b'"');
            let clamped = q_end.min(end);
            let color = if in_flow
                && has_close
                && clamped < end
                && bytes.get(skip_ws(bytes, clamped, end)) == Some(&b':')
            {
                TokenColor::Attribute
            } else {
                TokenColor::String
            };
            emit(&text[i..clamped], color, f);
            i = clamped;
            continue;
        }
        if matches!(b, b'{' | b'}' | b'[' | b']' | b',' | b':') {
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            i += 1;
            if b == b'{' {
                emit_yaml_value(text, i, end, true, f);
                return;
            }
            if b == b'}' && in_flow {
                emit_yaml_value(text, i, end, false, f);
                return;
            }
            continue;
        }
        if matches!(b, b'&' | b'*')
            && bytes
                .get(i + 1)
                .is_some_and(|nb| !nb.is_ascii_whitespace() && !matches!(*nb, b',' | b']' | b'}'))
        {
            let start = i;
            i += 1;
            while i < end
                && !bytes[i].is_ascii_whitespace()
                && !matches!(bytes[i], b',' | b'[' | b']' | b'{' | b'}')
            {
                i += 1;
            }
            emit(&text[start..i], TokenColor::Type, f);
            continue;
        }
        if b == b'!' && i + 1 < end {
            let start = i;
            i += 1;
            while i < end
                && !bytes[i].is_ascii_whitespace()
                && !matches!(bytes[i], b',' | b'[' | b']' | b'{' | b'}')
            {
                i += 1;
            }
            emit(&text[start..i], TokenColor::Type, f);
            continue;
        }
        if matches!(b, b'|' | b'>') && !in_flow {
            let start = i;
            let mut j = i + 1;
            while j < end && matches!(bytes[j], b'-' | b'+' | b'0'..=b'9') {
                j += 1;
            }
            let after_ws = skip_ws(bytes, j, end);
            if after_ws == end || bytes.get(after_ws) == Some(&b'#') {
                emit(&text[start..j], TokenColor::Operator, f);
                i = j;
                continue;
            }
        }
        // Unquoted scalar token or flow mapping key.
        let start = i;
        while i < end
            && !bytes[i].is_ascii_whitespace()
            && !matches!(bytes[i], b',' | b'{' | b'}' | b'[' | b']')
        {
            if bytes[i] == b':' {
                let is_sep = i + 1 >= end || bytes[i + 1].is_ascii_whitespace();
                if is_sep {
                    break;
                }
            }
            if bytes[i] == b'#' && i > start && bytes[i - 1].is_ascii_whitespace() {
                break;
            }
            i += 1;
        }
        if i == start {
            let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
            emit(&text[i..i + ch_len], TokenColor::Default, f);
            i += ch_len;
            continue;
        }
        let word = &text[start..i];
        let after_ws = skip_ws(bytes, i, end);
        let is_flow_key = in_flow && bytes.get(after_ws) == Some(&b':');
        let color = if is_flow_key {
            TokenColor::Attribute
        } else if matches!(
            word,
            "true" | "false" | "null" | "~" | "True" | "False" | "TRUE" | "FALSE" | "NULL"
        ) {
            TokenColor::Literal
        } else if is_number_token(word) {
            TokenColor::Number
        } else {
            TokenColor::Default
        };
        emit(word, color, f);
    }
}

fn for_each_yaml_token<'a>(text: &'a str, f: &mut dyn FnMut(ClassifiedToken<'a>)) {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = skip_ws(bytes, 0, n);
    emit(&text[..i], TokenColor::Default, f);
    if i >= n {
        return;
    }

    if bytes[i] == b'#' {
        emit(&text[i..n], TokenColor::Comment, f);
        return;
    }

    // Document start/end markers (`---` / `...`).
    if (bytes[i..].starts_with(b"---") || bytes[i..].starts_with(b"..."))
        && bytes.get(i + 3).is_none_or(u8::is_ascii_whitespace)
    {
        emit(&text[i..i + 3], TokenColor::Punctuation, f);
        emit_yaml_value(text, i + 3, n, false, f);
        return;
    }

    // Sequence item markers (`- ` or bare `-`).
    while i < n && bytes[i] == b'-' && (i + 1 >= n || bytes[i + 1].is_ascii_whitespace()) {
        emit(&text[i..i + 1], TokenColor::Punctuation, f);
        let next = skip_ws(bytes, i + 1, n);
        emit(&text[i + 1..next], TokenColor::Default, f);
        i = next;
    }
    if i >= n {
        return;
    }
    if bytes[i] == b'#' {
        emit(&text[i..n], TokenColor::Comment, f);
        return;
    }

    // Quoted mapping key (`"key": val` or `'key': val`).
    if matches!(bytes[i], b'"' | b'\'') {
        let (q_end, has_close) = scan_quoted(bytes, i, bytes[i] == b'"');
        if has_close {
            let after_ws = skip_ws(bytes, q_end, n);
            if bytes.get(after_ws) == Some(&b':')
                && bytes.get(after_ws + 1).is_none_or(u8::is_ascii_whitespace)
            {
                emit(&text[i..q_end], TokenColor::Attribute, f);
                emit(&text[q_end..after_ws], TokenColor::Default, f);
                emit(&text[after_ws..after_ws + 1], TokenColor::Punctuation, f);
                emit_yaml_value(text, after_ws + 1, n, false, f);
                return;
            }
        }
        emit_yaml_value(text, i, n, false, f);
        return;
    }

    // Unquoted mapping key (`key: val`).
    if let Some((key_end, colon_idx)) = find_yaml_unquoted_key(bytes, i, n) {
        emit(&text[i..key_end], TokenColor::Attribute, f);
        emit(&text[key_end..colon_idx], TokenColor::Default, f);
        emit(&text[colon_idx..colon_idx + 1], TokenColor::Punctuation, f);
        emit_yaml_value(text, colon_idx + 1, n, false, f);
        return;
    }

    emit_yaml_value(text, i, n, false, f);
}

// ---------------------------------------------------------------------------
// TOML
// ---------------------------------------------------------------------------

fn emit_toml_header<'a>(text: &'a str, i: usize, f: &mut dyn FnMut(ClassifiedToken<'a>)) {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let open_len = if bytes[i..].starts_with(b"[[") { 2 } else { 1 };
    emit(&text[i..i + open_len], TokenColor::Punctuation, f);
    let mut j = i + open_len;
    while j < n {
        let ws = skip_ws(bytes, j, n);
        if ws > j {
            emit(&text[j..ws], TokenColor::Default, f);
            j = ws;
            continue;
        }
        let b = bytes[j];
        if (open_len == 2 && bytes[j..].starts_with(b"]]")) || (open_len == 1 && b == b']') {
            emit(&text[j..j + open_len], TokenColor::Punctuation, f);
            j += open_len;
            emit_toml_value(text, j, n, f);
            return;
        }
        if b == b'.' {
            emit(&text[j..j + 1], TokenColor::Punctuation, f);
            j += 1;
            continue;
        }
        if matches!(b, b'"' | b'\'') {
            let (q_end, _) = scan_quoted(bytes, j, b == b'"');
            emit(&text[j..q_end], TokenColor::Type, f);
            j = q_end;
            continue;
        }
        if b == b'#' {
            emit(&text[j..n], TokenColor::Comment, f);
            return;
        }
        let start = j;
        while j < n && !bytes[j].is_ascii_whitespace() && !matches!(bytes[j], b'.' | b']' | b'#') {
            j += 1;
        }
        if j == start {
            let ch_len = text[j..].chars().next().map_or(1, char::len_utf8);
            emit(&text[j..j + ch_len], TokenColor::Punctuation, f);
            j += ch_len;
        } else {
            emit(&text[start..j], TokenColor::Type, f);
        }
    }
}

/// Check if `text[i..end]` starts a TOML key (`bare`, `a.b`, `"a.b"`, `'a'`)
/// followed by optional whitespace and `=`. Returns the byte offset of `=` if so.
fn find_toml_key_eq(bytes: &[u8], mut i: usize, end: usize) -> Option<usize> {
    let mut saw_part = false;
    while i < end {
        i = skip_ws(bytes, i, end);
        if i >= end {
            return None;
        }
        let b = bytes[i];
        if b == b'=' {
            return saw_part.then_some(i);
        }
        if b == b'.' {
            if !saw_part {
                return None;
            }
            i += 1;
            saw_part = false;
            continue;
        }
        if matches!(b, b'"' | b'\'') {
            let (q_end, has_close) = scan_quoted(bytes, i, b == b'"');
            if !has_close || q_end > end {
                return None;
            }
            i = q_end;
            saw_part = true;
            continue;
        }
        if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-') {
            while i < end && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-')) {
                i += 1;
            }
            saw_part = true;
            continue;
        }
        return None;
    }
    None
}

fn emit_toml_key_span<'a>(
    text: &'a str,
    mut i: usize,
    eq_idx: usize,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) {
    let bytes = text.as_bytes();
    while i < eq_idx {
        let ws = skip_ws(bytes, i, eq_idx);
        if ws > i {
            emit(&text[i..ws], TokenColor::Default, f);
            i = ws;
            continue;
        }
        let b = bytes[i];
        if b == b'.' {
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            i += 1;
            continue;
        }
        if matches!(b, b'"' | b'\'') {
            let (q_end, _) = scan_quoted(bytes, i, b == b'"');
            let clamped = q_end.min(eq_idx);
            emit(&text[i..clamped], TokenColor::Attribute, f);
            i = clamped;
            continue;
        }
        let start = i;
        while i < eq_idx && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-')) {
            i += 1;
        }
        if i == start {
            let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
            emit(&text[i..i + ch_len], TokenColor::Attribute, f);
            i += ch_len;
        } else {
            emit(&text[start..i], TokenColor::Attribute, f);
        }
    }
}

fn emit_toml_value<'a>(
    text: &'a str,
    mut i: usize,
    end: usize,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) {
    let bytes = text.as_bytes();
    let mut table_depth = 0usize;
    let mut expect_inline_key = false;

    while i < end {
        let ws = skip_ws(bytes, i, end);
        if ws > i {
            emit(&text[i..ws], TokenColor::Default, f);
            i = ws;
            continue;
        }
        let b = bytes[i];
        if b == b'#' {
            emit(&text[i..end], TokenColor::Comment, f);
            return;
        }
        if expect_inline_key
            && table_depth > 0
            && let Some(eq_idx) = find_toml_key_eq(bytes, i, end)
        {
            emit_toml_key_span(text, i, eq_idx, f);
            emit(&text[eq_idx..eq_idx + 1], TokenColor::Operator, f);
            i = eq_idx + 1;
            expect_inline_key = false;
            continue;
        }
        if bytes[i..].starts_with(b"\"\"\"") || bytes[i..].starts_with(b"'''") {
            let delim = &bytes[i..i + 3];
            let start = i;
            i += 3;
            while i + 3 <= end {
                if delim == b"\"\"\"" && bytes[i] == b'\\' {
                    i = (i + 2).min(end);
                } else if &bytes[i..i + 3] == delim {
                    i += 3;
                    break;
                } else {
                    i += 1;
                }
            }
            if i > end
                || (i + 3 > end
                    && !text[start + 3..end].contains(if delim == b"\"\"\"" {
                        "\"\"\""
                    } else {
                        "'''"
                    }))
            {
                i = end;
            }
            emit(&text[start..i], TokenColor::String, f);
            continue;
        }
        if matches!(b, b'"' | b'\'') {
            let (q_end, _) = scan_quoted(bytes, i, b == b'"');
            let clamped = q_end.min(end);
            emit(&text[i..clamped], TokenColor::String, f);
            i = clamped;
            continue;
        }
        if b == b'{' {
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            table_depth += 1;
            expect_inline_key = true;
            i += 1;
            continue;
        }
        if b == b'}' {
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            table_depth = table_depth.saturating_sub(1);
            expect_inline_key = false;
            i += 1;
            continue;
        }
        if b == b',' {
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            if table_depth > 0 {
                expect_inline_key = true;
            }
            i += 1;
            continue;
        }
        if matches!(b, b'[' | b']') {
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            if b == b'[' {
                expect_inline_key = false;
            }
            i += 1;
            continue;
        }
        if b == b'=' {
            emit(&text[i..i + 1], TokenColor::Operator, f);
            i += 1;
            continue;
        }
        let start = i;
        while i < end
            && !bytes[i].is_ascii_whitespace()
            && !matches!(bytes[i], b',' | b'[' | b']' | b'{' | b'}' | b'#' | b'=')
        {
            i += 1;
        }
        if i == start {
            let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
            emit(&text[i..i + ch_len], TokenColor::Default, f);
            i += ch_len;
            continue;
        }
        let word = &text[start..i];
        let color = if matches!(
            word,
            "true" | "false" | "inf" | "+inf" | "-inf" | "nan" | "+nan" | "-nan"
        ) || is_toml_datetime(word)
        {
            TokenColor::Literal
        } else if is_number_token(word) {
            TokenColor::Number
        } else {
            TokenColor::Default
        };
        emit(word, color, f);
    }
}

fn for_each_toml_token<'a>(text: &'a str, f: &mut dyn FnMut(ClassifiedToken<'a>)) {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let i = skip_ws(bytes, 0, n);
    emit(&text[..i], TokenColor::Default, f);
    if i >= n {
        return;
    }
    if bytes[i] == b'#' {
        emit(&text[i..n], TokenColor::Comment, f);
        return;
    }
    if bytes[i] == b'[' {
        // Distinguish `[section]` / `[[table]]` headers from array continuation lines.
        let is_header = bytes[i..].starts_with(b"[[")
            || text[i + 1..].find(']').is_some_and(|rel| {
                let after = &text[i + 1 + rel + 1..];
                let t = after.trim_start();
                t.is_empty() || t.starts_with('#')
            }) && !text[i..].contains(',');
        if is_header {
            emit_toml_header(text, i, f);
            return;
        }
    }
    if let Some(eq_idx) = find_toml_key_eq(bytes, i, n) {
        emit_toml_key_span(text, i, eq_idx, f);
        emit(&text[eq_idx..eq_idx + 1], TokenColor::Operator, f);
        emit_toml_value(text, eq_idx + 1, n, f);
        return;
    }
    emit_toml_value(text, i, n, f);
}

// ---------------------------------------------------------------------------
// JSON / JSONC
// ---------------------------------------------------------------------------

fn for_each_json_token<'a>(text: &'a str, f: &mut dyn FnMut(ClassifiedToken<'a>)) {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;

    while i < n {
        let ws = skip_ws(bytes, i, n);
        if ws > i {
            emit(&text[i..ws], TokenColor::Default, f);
            i = ws;
            continue;
        }
        let b = bytes[i];
        if bytes[i..].starts_with(b"//") {
            emit(&text[i..n], TokenColor::Comment, f);
            return;
        }
        if bytes[i..].starts_with(b"/*") {
            let end = text[i + 2..].find("*/").map_or(n, |rel| i + 2 + rel + 2);
            emit(&text[i..end], TokenColor::Comment, f);
            i = end;
            continue;
        }
        if b == b'"' {
            let (q_end, has_close) = scan_quoted(bytes, i, true);
            let after_ws = skip_ws(bytes, q_end, n);
            let color = if has_close && bytes.get(after_ws) == Some(&b':') {
                TokenColor::Attribute
            } else {
                TokenColor::String
            };
            emit(&text[i..q_end], color, f);
            i = q_end;
            continue;
        }
        if matches!(b, b'{' | b'}' | b'[' | b']' | b':' | b',') {
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            i += 1;
            continue;
        }
        if b.is_ascii_alphabetic() {
            let start = i;
            while i < n && bytes[i].is_ascii_alphabetic() {
                i += 1;
            }
            let word = &text[start..i];
            let color = if matches!(word, "true" | "false" | "null") {
                TokenColor::Literal
            } else {
                TokenColor::Default
            };
            emit(word, color, f);
            continue;
        }
        if b.is_ascii_digit() || b == b'-' {
            let start = i;
            i += 1;
            while i < n
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'.' | b'+' | b'-'))
            {
                i += 1;
            }
            let word = &text[start..i];
            let color = if is_number_token(word) {
                TokenColor::Number
            } else {
                TokenColor::Default
            };
            emit(word, color, f);
            continue;
        }
        let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
        emit(&text[i..i + ch_len], TokenColor::Default, f);
        i += ch_len;
    }
}
