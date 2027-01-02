//! Hand-rolled token-span scanner (performance-critical path).

use crate::profile::{
    CharLiteralProfile, LangProfile, SingleQuoteKind, comment::scan_perl_quote_op_bytes,
};

use super::unicode::{
    scan_block, scan_bt, scan_dstr, scan_hex, scan_ident, scan_java_number, scan_js_template,
    scan_kotlin_dstr, scan_num_or_other, scan_python_prefixed_str, scan_quoted, scan_rust_raw,
    scan_single_quote, scan_slash_regex, scan_to_eol, scan_triple_quoted, scan_ws,
};

#[inline]
fn allows_regex_after_ident(tok: &str) -> bool {
    matches!(
        tok,
        "return"
            | "throw"
            | "case"
            | "in"
            | "of"
            | "instanceof"
            | "typeof"
            | "void"
            | "delete"
            | "yield"
            | "await"
            | "new"
            | "else"
            | "do"
            | "export"
            | "default"
    )
}

#[inline]
fn allows_regex_after_punct(bytes: &[u8], start_off: usize) -> bool {
    let b = bytes[start_off];
    match b {
        b'(' | b'[' | b'{' | b',' | b';' | b':' | b'?' | b'=' | b'&' | b'|' | b'^' | b'<'
        | b'>' | b'*' | b'/' | b'%' => true,
        // Avoid shebang `#!/usr/bin/env`.
        b'!' => !(start_off == 1 && bytes[0] == b'#'),
        // Avoid postfix `x++ / 2` and `x-- / 2`.
        b'+' | b'-' => !(start_off > 0 && bytes[start_off - 1] == b),
        // Allow Perl `=~ /.../` and `!~ /.../` while rejecting JS `~/foo/bar`.
        b'~' => start_off > 0 && matches!(bytes[start_off - 1], b'=' | b'!'),
        _ => false,
    }
}

/// The token spans of the syntax regex's `find_iter` — a hand-rolled
/// char-class scanner that produces the SAME byte-offset spans as
/// `token_re_for(profile).find_iter(text)`, in the same alternation order
/// (first match wins). The regex crate takes the SLOW NFA path on this
/// alternation (the `\b` word boundaries + non-greedy block comments +
/// ~12 alternatives defeat the DFA) — ~47µs/call, the whole classify cost.
/// This scanner is ~ns/char: a ~50× cut. The color logic in
/// `classify_tokens` runs unchanged on these spans (behavior-identical,
/// golden-gated).
/// Run the hand-rolled scanner producing token spans for syntax coloring.
pub fn for_each_syntax_token_span(
    text: &str,
    profile: &LangProfile,
    mut f: impl FnMut(usize, usize),
) {
    let nested = matches!(profile.name, "rust" | "kotlin");
    let is_web = matches!(profile.name, "web" | "jsx");
    let mut allow_regex = true;
    if text.is_ascii() {
        let bytes = text.as_bytes();
        let n = bytes.len();
        let mut i = 0;
        while i < n {
            let start_off = i;
            let b = bytes[i];
            let mut next_allow_regex = allow_regex;
            let next = if (profile.hash_comment && b == b'#')
                || (profile.line_comment && b == b'/' && i + 1 < n && bytes[i + 1] == b'/')
            {
                scan_to_eol_bytes(bytes, i)
            } else if profile.block_comment && b == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
                scan_block_bytes(bytes, i, nested)
            } else if profile.slash_regex
                && allow_regex
                && b == b'/'
                && !(start_off > 0 && matches!(bytes[start_off - 1], b'<' | b'/'))
                && let Some(end) = scan_slash_regex_bytes(bytes, i)
            {
                next_allow_regex = false;
                end
            } else if profile.raw_hash_strings && b == b'r' {
                let end =
                    scan_rust_raw_bytes(bytes, i, 1).unwrap_or_else(|| scan_ident_bytes(bytes, i));
                next_allow_regex = allows_regex_after_ident(&text[start_off..end]);
                end
            } else if profile.raw_hash_strings
                && (b == b'b' || b == b'c')
                && i + 1 < n
                && bytes[i + 1] == b'r'
            {
                let end =
                    scan_rust_raw_bytes(bytes, i, 2).unwrap_or_else(|| scan_ident_bytes(bytes, i));
                next_allow_regex = allows_regex_after_ident(&text[start_off..end]);
                end
            } else if profile.python_prefixed_strings
                && matches!(b.to_ascii_lowercase(), b'r' | b'u' | b'b' | b'f')
            {
                let end = scan_python_prefixed_str_bytes(bytes, i)
                    .unwrap_or_else(|| scan_ident_bytes(bytes, i));
                next_allow_regex = allows_regex_after_ident(&text[start_off..end]);
                end
            } else if !profile.raw_hash_strings && b == b'r' && i + 1 < n && bytes[i + 1] == b'"' {
                let end = scan_quoted_bytes(bytes, i + 1, b'"')
                    .unwrap_or_else(|| scan_ident_bytes(bytes, i));
                next_allow_regex = allows_regex_after_ident(&text[start_off..end]);
                end
            } else if b == b'"' {
                next_allow_regex = false;
                if (profile.python_prefixed_strings || matches!(profile.name, "java" | "kotlin"))
                    && i + 2 < n
                    && bytes[i + 1] == b'"'
                    && bytes[i + 2] == b'"'
                {
                    let res = if profile.name == "kotlin" {
                        scan_raw_triple_quoted_bytes(bytes, i, b'"')
                    } else {
                        scan_triple_quoted_bytes(bytes, i, b'"')
                    };
                    res.unwrap_or_else(|| {
                        if matches!(profile.name, "java" | "kotlin") {
                            scan_to_eol_bytes(bytes, i)
                        } else {
                            scan_dstr_bytes(bytes, i)
                        }
                    })
                } else if profile.name == "kotlin" {
                    scan_kotlin_dstr_bytes(bytes, i)
                } else {
                    scan_dstr_bytes(bytes, i)
                }
            } else if b == b'\'' {
                next_allow_regex = false;
                if profile.python_prefixed_strings
                    && i + 2 < n
                    && bytes[i + 1] == b'\''
                    && bytes[i + 2] == b'\''
                {
                    scan_triple_quoted_bytes(bytes, i, b'\'')
                        .unwrap_or_else(|| scan_single_quote_bytes(bytes, i, profile))
                } else {
                    scan_single_quote_bytes(bytes, i, profile)
                }
            } else if b == b'`' {
                next_allow_regex = false;
                if is_web {
                    scan_js_template_bytes(bytes, i).unwrap_or(i + 1)
                } else {
                    scan_bt_bytes(bytes, i)
                }
            } else if matches!(profile.name, "java" | "kotlin") && b.is_ascii_digit() {
                next_allow_regex = false;
                scan_java_number_bytes(bytes, i, profile.name == "kotlin")
            } else if b == b'0' && i + 1 < n && bytes[i + 1] == b'x' {
                next_allow_regex = false;
                scan_hex_bytes(bytes, i + 2).unwrap_or_else(|| scan_num_or_other_bytes(bytes, i))
            } else if b.is_ascii_digit() {
                next_allow_regex = false;
                scan_num_or_other_bytes(bytes, i)
            } else if profile.name == "perl"
                && matches!(b, b'q' | b'm' | b's')
                && let Some(end) = scan_perl_quote_op_bytes(bytes, i)
            {
                next_allow_regex = false;
                end
            } else if b.is_ascii_alphabetic() || b == b'_' {
                let end = scan_ident_bytes(bytes, i);
                next_allow_regex = allows_regex_after_ident(&text[start_off..end]);
                end
            } else if b.is_ascii_whitespace() {
                scan_ws_bytes(bytes, i)
            } else {
                next_allow_regex = allows_regex_after_punct(bytes, start_off);
                i + 1
            };
            f(start_off, next);
            allow_regex = next_allow_regex;
            i = next;
        }
    } else {
        let raw_bytes = text.as_bytes();
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let n = chars.len();
        let end_off = |i: usize| if i < n { chars[i].0 } else { text.len() };
        let mut i = 0;
        while i < n {
            let start_off = chars[i].0;
            let c = chars[i].1;
            let mut next_allow_regex = allow_regex;
            let next = if (profile.hash_comment && c == '#')
                || (profile.line_comment && c == '/' && i + 1 < n && chars[i + 1].1 == '/')
            {
                scan_to_eol(&chars, i)
            } else if profile.block_comment && c == '/' && i + 1 < n && chars[i + 1].1 == '*' {
                scan_block(&chars, i, nested)
            } else if profile.slash_regex
                && allow_regex
                && c == '/'
                && !(start_off > 0 && matches!(raw_bytes[start_off - 1], b'<' | b'/'))
                && let Some(end) = scan_slash_regex(&chars, i)
            {
                next_allow_regex = false;
                end
            } else if profile.raw_hash_strings && c == 'r' {
                let end = scan_rust_raw(&chars, i, 1).unwrap_or_else(|| scan_ident(&chars, i));
                next_allow_regex = allows_regex_after_ident(&text[start_off..end_off(end)]);
                end
            } else if profile.raw_hash_strings
                && (c == 'b' || c == 'c')
                && i + 1 < n
                && chars[i + 1].1 == 'r'
            {
                let end = scan_rust_raw(&chars, i, 2).unwrap_or_else(|| scan_ident(&chars, i));
                next_allow_regex = allows_regex_after_ident(&text[start_off..end_off(end)]);
                end
            } else if profile.python_prefixed_strings
                && matches!(c.to_ascii_lowercase(), 'r' | 'u' | 'b' | 'f')
            {
                let end =
                    scan_python_prefixed_str(&chars, i).unwrap_or_else(|| scan_ident(&chars, i));
                next_allow_regex = allows_regex_after_ident(&text[start_off..end_off(end)]);
                end
            } else if !profile.raw_hash_strings && c == 'r' && i + 1 < n && chars[i + 1].1 == '"' {
                let end = scan_quoted(&chars, i + 1, '"').unwrap_or_else(|| scan_ident(&chars, i));
                next_allow_regex = allows_regex_after_ident(&text[start_off..end_off(end)]);
                end
            } else if c == '"' {
                next_allow_regex = false;
                if (profile.python_prefixed_strings || matches!(profile.name, "java" | "kotlin"))
                    && i + 2 < n
                    && chars[i + 1].1 == '"'
                    && chars[i + 2].1 == '"'
                {
                    let res = if profile.name == "kotlin" {
                        scan_raw_triple_quoted(&chars, i, '"')
                    } else {
                        scan_triple_quoted(&chars, i, '"')
                    };
                    res.unwrap_or_else(|| {
                        if matches!(profile.name, "java" | "kotlin") {
                            scan_to_eol(&chars, i)
                        } else {
                            scan_dstr(&chars, i)
                        }
                    })
                } else if profile.name == "kotlin" {
                    scan_kotlin_dstr(&chars, i)
                } else {
                    scan_dstr(&chars, i)
                }
            } else if c == '\'' {
                next_allow_regex = false;
                if profile.python_prefixed_strings
                    && i + 2 < n
                    && chars[i + 1].1 == '\''
                    && chars[i + 2].1 == '\''
                {
                    scan_triple_quoted(&chars, i, '\'')
                        .unwrap_or_else(|| scan_single_quote(text, &chars, i, profile))
                } else {
                    scan_single_quote(text, &chars, i, profile)
                }
            } else if c == '`' {
                next_allow_regex = false;
                if is_web {
                    scan_js_template(&chars, i).unwrap_or(i + 1)
                } else {
                    scan_bt(&chars, i)
                }
            } else if matches!(profile.name, "java" | "kotlin") && c.is_ascii_digit() {
                next_allow_regex = false;
                scan_java_number(&chars, i, profile.name == "kotlin")
            } else if c == '0' && i + 1 < n && chars[i + 1].1 == 'x' {
                next_allow_regex = false;
                scan_hex(&chars, i + 2).unwrap_or_else(|| scan_num_or_other(&chars, i))
            } else if c.is_ascii_digit() {
                next_allow_regex = false;
                scan_num_or_other(&chars, i)
            } else if profile.name == "perl"
                && matches!(c, 'q' | 'm' | 's')
                && let Some(end_byte) = scan_perl_quote_op_bytes(raw_bytes, start_off)
            {
                next_allow_regex = false;
                let mut j = i + 1;
                while j < n && chars[j].0 < end_byte {
                    j += 1;
                }
                j
            } else if c.is_alphabetic() || c == '_' {
                let end = scan_ident(&chars, i);
                next_allow_regex = allows_regex_after_ident(&text[start_off..end_off(end)]);
                end
            } else if c.is_whitespace() {
                scan_ws(&chars, i)
            } else {
                next_allow_regex = if c.is_ascii() {
                    allows_regex_after_punct(raw_bytes, start_off)
                } else {
                    false
                };
                i + 1
            };
            f(start_off, end_off(next));
            allow_regex = next_allow_regex;
            i = next;
        }
    }
}

#[allow(dead_code)]
pub fn syntax_token_spans(text: &str, profile: &LangProfile) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for_each_syntax_token_span(text, profile, |s, e| out.push((s, e)));
    out
}

#[inline(always)]
fn scan_to_eol_bytes(bytes: &[u8], i: usize) -> usize {
    let n = bytes.len();
    let mut j = i + 1;
    while j < n && bytes[j] != b'\n' {
        j += 1;
    }
    j
}

#[inline(always)]
fn scan_block_bytes(bytes: &[u8], i: usize, nested: bool) -> usize {
    let n = bytes.len();
    let mut depth = 1usize;
    let mut j = i + 2;
    while j < n {
        if nested && bytes[j] == b'/' && j + 1 < n && bytes[j + 1] == b'*' {
            depth += 1;
            j += 2;
        } else if bytes[j] == b'*' && j + 1 < n && bytes[j + 1] == b'/' {
            depth -= 1;
            j += 2;
            if depth == 0 {
                return j;
            }
        } else {
            j += 1;
        }
    }
    n
}

#[inline(always)]
fn scan_slash_regex_bytes(bytes: &[u8], i: usize) -> Option<usize> {
    let n = bytes.len();
    if i + 1 >= n || matches!(bytes[i + 1], b'/' | b'*' | b'\n' | b'\r') {
        return None;
    }
    let mut in_class = false;
    let mut escaped = false;
    let mut j = i + 1;
    while j < n {
        let b = bytes[j];
        if b == b'\n' || b == b'\r' {
            return None;
        }
        if escaped {
            escaped = false;
            j += 1;
            continue;
        }
        match b {
            b'\\' => escaped = true,
            b'[' => in_class = true,
            b']' => in_class = false,
            b'/' if !in_class => {
                if j == i + 1 {
                    return None;
                }
                j += 1;
                while j < n && bytes[j].is_ascii_alphabetic() {
                    j += 1;
                }
                return Some(j);
            }
            _ => {}
        }
        j += 1;
    }
    None
}

#[inline(always)]
fn scan_rust_raw_bytes(bytes: &[u8], i: usize, prefix_len: usize) -> Option<usize> {
    let n = bytes.len();
    let mut j = i + prefix_len;
    let mut hashes = 0usize;
    while j < n && bytes[j] == b'#' {
        hashes += 1;
        j += 1;
    }
    if j >= n || bytes[j] != b'"' {
        return None;
    }
    j += 1;
    while j < n {
        if bytes[j] == b'"' {
            let after_quote = j + 1;
            if after_quote + hashes <= n
                && bytes[after_quote..after_quote + hashes]
                    .iter()
                    .all(|&b| b == b'#')
            {
                return Some(after_quote + hashes);
            }
        }
        j += 1;
    }
    None
}

#[inline(always)]
fn scan_quoted_bytes(bytes: &[u8], i: usize, quote: u8) -> Option<usize> {
    let n = bytes.len();
    let mut j = i + 1;
    while j < n {
        let b = bytes[j];
        if b == b'\\' {
            j += 2;
        } else if b == quote {
            return Some(j + 1);
        } else if b == b'\n' {
            return None;
        } else {
            j += 1;
        }
    }
    None
}

#[inline(always)]
fn scan_triple_quoted_bytes(bytes: &[u8], i: usize, quote: u8) -> Option<usize> {
    let n = bytes.len();
    let mut j = i + 3;
    while j + 2 < n {
        let b = bytes[j];
        if b == b'\\' {
            j += 2;
        } else if b == quote && bytes[j + 1] == quote && bytes[j + 2] == quote {
            return Some(j + 3);
        } else if b == b'\n' {
            return None;
        } else {
            j += 1;
        }
    }
    None
}

#[inline(always)]
fn scan_raw_triple_quoted_bytes(bytes: &[u8], i: usize, quote: u8) -> Option<usize> {
    let n = bytes.len();
    let mut j = i + 3;
    while j + 2 < n {
        let b = bytes[j];
        if b == quote && bytes[j + 1] == quote && bytes[j + 2] == quote {
            return Some(j + 3);
        } else if b == b'\n' {
            return None;
        } else {
            j += 1;
        }
    }
    None
}

#[inline(always)]
fn scan_kotlin_dstr_bytes(bytes: &[u8], i: usize) -> usize {
    let n = bytes.len();
    let mut j = i + 1;
    while j < n {
        let b = bytes[j];
        if b == b'\\' {
            j += 2;
        } else if b == b'$'
            && j + 1 < n
            && bytes[j + 1] == b'{'
            && let Some(close) = find_js_template_expr_end_bytes(bytes, j + 1)
        {
            j = close + 1;
        } else if b == b'"' {
            return j + 1;
        } else if b == b'\n' {
            return j;
        } else {
            j += 1;
        }
    }
    n
}

fn scan_raw_triple_quoted(chars: &[(usize, char)], i: usize, quote: char) -> Option<usize> {
    let n = chars.len();
    let mut j = i + 3;
    while j + 2 < n {
        let c = chars[j].1;
        if c == quote && chars[j + 1].1 == quote && chars[j + 2].1 == quote {
            return Some(j + 3);
        } else if c == '\n' {
            return None;
        } else {
            j += 1;
        }
    }
    None
}

#[inline(always)]
fn scan_python_prefixed_str_bytes(bytes: &[u8], i: usize) -> Option<usize> {
    let n = bytes.len();
    let b0 = bytes[i].to_ascii_lowercase();
    let q_idx = if i + 2 < n
        && matches!(
            (b0, bytes[i + 1].to_ascii_lowercase()),
            (b'r', b'b') | (b'b', b'r') | (b'r', b'f') | (b'f', b'r')
        )
        && matches!(bytes[i + 2], b'"' | b'\'')
    {
        i + 2
    } else if i + 1 < n
        && matches!(b0, b'r' | b'u' | b'b' | b'f')
        && matches!(bytes[i + 1], b'"' | b'\'')
    {
        i + 1
    } else {
        return None;
    };
    let quote = bytes[q_idx];
    if q_idx + 2 < n && bytes[q_idx + 1] == quote && bytes[q_idx + 2] == quote {
        scan_triple_quoted_bytes(bytes, q_idx, quote)
    } else {
        scan_quoted_bytes(bytes, q_idx, quote)
    }
}

#[inline(always)]
fn scan_dstr_bytes(bytes: &[u8], i: usize) -> usize {
    scan_quoted_bytes(bytes, i, b'"').unwrap_or(i + 1)
}

#[inline(always)]
fn scan_sstr_bytes(bytes: &[u8], i: usize) -> usize {
    scan_quoted_bytes(bytes, i, b'\'').unwrap_or(i + 1)
}

#[inline(always)]
fn scan_char_literal_bytes(bytes: &[u8], i: usize, rules: &CharLiteralProfile) -> Option<usize> {
    let n = bytes.len();
    let mut j = i + 1;
    while j < n {
        let b = bytes[j];
        if b == b'\\' {
            j += 2;
        } else if b == b'\'' {
            let inner_bytes = &bytes[i + 1..j];
            if let Ok(inner) = std::str::from_utf8(inner_bytes)
                && rules.validate_inner(inner)
            {
                return Some(j + 1);
            }
            return None;
        } else if b == b'\n' || b == b'\r' {
            return None;
        } else {
            j += 1;
        }
    }
    None
}

#[inline(always)]
fn scan_single_quote_bytes(bytes: &[u8], i: usize, profile: &LangProfile) -> usize {
    match profile.single_quote {
        SingleQuoteKind::String => scan_sstr_bytes(bytes, i),
        SingleQuoteKind::Char(rules) => scan_char_literal_bytes(bytes, i, &rules).unwrap_or(i + 1),
        SingleQuoteKind::None => i + 1,
    }
}

#[inline(always)]
fn scan_bt_bytes(bytes: &[u8], i: usize) -> usize {
    scan_quoted_bytes(bytes, i, b'`').unwrap_or(i + 1)
}

/// Find the byte index of the closing `}` matching an opening `{` at
/// `open_brace` inside a JS/TS `${...}` template interpolation (respecting
/// nested `{...}`, `'...'`, `"..."`, `/* ... */`, and nested `` `...` ``).
pub(crate) fn find_js_template_expr_end_bytes(bytes: &[u8], open_brace: usize) -> Option<usize> {
    let n = bytes.len();
    let mut j = open_brace + 1;
    let mut depth = 1usize;
    while j < n {
        let b = bytes[j];
        match b {
            b'\n' => return None,
            b'{' => {
                depth += 1;
                j += 1;
            }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(j);
                }
                j += 1;
            }
            b'"' | b'\'' => {
                j = scan_quoted_bytes(bytes, j, b)?;
            }
            b'`' => {
                j = scan_js_template_bytes(bytes, j)?;
            }
            b'/' if j + 1 < n && bytes[j + 1] == b'*' => {
                let end = scan_block_bytes(bytes, j, false);
                if bytes[j..end].contains(&b'\n') {
                    return None;
                }
                j = end;
            }
            _ => {
                j += 1;
            }
        }
    }
    None
}

/// Scan a JS/TS backtick template literal starting at `i` (where
/// `bytes[i] == b'`'`), tracking escapes and balanced `${...}` interpolations
/// including nested template literals.
pub(crate) fn scan_js_template_bytes(bytes: &[u8], i: usize) -> Option<usize> {
    let n = bytes.len();
    let mut j = i + 1;
    while j < n {
        let b = bytes[j];
        if b == b'\\' {
            j += 2;
        } else if b == b'`' {
            return Some(j + 1);
        } else if b == b'\n' {
            return None;
        } else if b == b'$' && j + 1 < n && bytes[j + 1] == b'{' {
            let close = find_js_template_expr_end_bytes(bytes, j + 1)?;
            j = close + 1;
        } else {
            j += 1;
        }
    }
    None
}

/// Scan a Java or Kotlin numeric literal (`0x`/`0X`, `0b`/`0B`, decimals,
/// floats, exponents, `_` separators, and `l`/`L`/`f`/`F`/`d`/`D` suffixes;
/// `u`/`U`/`uL`/`UL` unsigned suffixes when `allow_unsigned` is set).
#[inline(always)]
fn scan_java_number_bytes(bytes: &[u8], i: usize, allow_unsigned: bool) -> usize {
    let n = bytes.len();
    if bytes[i] == b'0' && i + 1 < n {
        match bytes[i + 1] {
            b'x' | b'X' => {
                let mut j = i + 2;
                while j < n && (bytes[j].is_ascii_hexdigit() || bytes[j] == b'_') {
                    j += 1;
                }
                if j > i + 2 {
                    if j < n && allow_unsigned && matches!(bytes[j], b'u' | b'U') {
                        j += 1;
                    }
                    if j < n && matches!(bytes[j], b'l' | b'L') {
                        j += 1;
                    }
                    if j >= n || !(bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                        return j;
                    }
                    return i + 1;
                }
            }
            b'b' | b'B' => {
                let mut j = i + 2;
                while j < n && matches!(bytes[j], b'0' | b'1' | b'_') {
                    j += 1;
                }
                if j > i + 2 {
                    if j < n && allow_unsigned && matches!(bytes[j], b'u' | b'U') {
                        j += 1;
                    }
                    if j < n && matches!(bytes[j], b'l' | b'L') {
                        j += 1;
                    }
                    if j >= n || !(bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                        return j;
                    }
                    return i + 1;
                }
            }
            _ => {}
        }
    }
    let mut digits_end = i;
    while digits_end < n && (bytes[digits_end].is_ascii_digit() || bytes[digits_end] == b'_') {
        digits_end += 1;
    }
    let mut end = digits_end;
    let mut is_float = false;
    if end < n && bytes[end] == b'.' {
        let mut j = end + 1;
        while j < n && (bytes[j].is_ascii_digit() || bytes[j] == b'_') {
            j += 1;
        }
        if j > end + 1 {
            end = j;
            is_float = true;
        }
    }
    if end < n && matches!(bytes[end], b'e' | b'E') {
        let mut j = end + 1;
        if j < n && matches!(bytes[j], b'+' | b'-') {
            j += 1;
        }
        let d_start = j;
        while j < n && (bytes[j].is_ascii_digit() || bytes[j] == b'_') {
            j += 1;
        }
        if j > d_start {
            end = j;
            is_float = true;
        }
    }
    if end < n {
        let s = bytes[end];
        if matches!(s, b'f' | b'F') || (!allow_unsigned && matches!(s, b'd' | b'D')) {
            end += 1;
        } else if !is_float {
            if allow_unsigned && matches!(s, b'u' | b'U') {
                end += 1;
                if end < n && matches!(bytes[end], b'l' | b'L') {
                    end += 1;
                }
            } else if matches!(s, b'l' | b'L') {
                end += 1;
            }
        }
    }
    if end >= n || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
        end
    } else {
        i + 1
    }
}

#[inline(always)]
fn scan_hex_bytes(bytes: &[u8], i: usize) -> Option<usize> {
    let n = bytes.len();
    let mut j = i;
    while j < n {
        let b = bytes[j];
        if b.is_ascii_hexdigit() || b == b'_' {
            j += 1;
        } else {
            break;
        }
    }
    if j == i {
        return None;
    }
    if j < n && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
        return None;
    }
    Some(j)
}

#[inline(always)]
fn scan_num_or_other_bytes(bytes: &[u8], i: usize) -> usize {
    let n = bytes.len();
    let mut digits_end = i;
    while digits_end < n {
        let b = bytes[digits_end];
        if b.is_ascii_digit() || b == b'_' {
            digits_end += 1;
        } else {
            break;
        }
    }
    let mut after_dec = digits_end;
    if digits_end < n && bytes[digits_end] == b'.' {
        let mut j = digits_end + 1;
        while j < n && (bytes[j].is_ascii_digit() || bytes[j] == b'_') {
            j += 1;
        }
        if j > digits_end + 1 {
            after_dec = j;
        }
    }
    let mut after_exp = after_dec;
    if after_dec < n && (bytes[after_dec] == b'e' || bytes[after_dec] == b'E') {
        let mut j = after_dec + 1;
        if j < n && (bytes[j] == b'+' || bytes[j] == b'-') {
            j += 1;
        }
        let start_digits = j;
        while j < n && (bytes[j].is_ascii_digit() || bytes[j] == b'_') {
            j += 1;
        }
        if j > start_digits {
            after_exp = j;
        }
    }
    for &end in &[after_exp, after_dec, digits_end] {
        let tail_ok = end >= n || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_');
        if tail_ok {
            return end;
        }
    }
    i + 1
}

#[inline(always)]
fn scan_ident_bytes(bytes: &[u8], i: usize) -> usize {
    let n = bytes.len();
    let mut j = i + 1;
    while j < n && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
        j += 1;
    }
    j
}

#[inline(always)]
fn scan_ws_bytes(bytes: &[u8], i: usize) -> usize {
    let n = bytes.len();
    let mut j = i + 1;
    while j < n && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    j
}
