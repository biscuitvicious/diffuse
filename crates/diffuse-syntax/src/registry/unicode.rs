//! Character-class scanning helpers for Unicode text fallback.

use crate::profile::{CharLiteralProfile, LangProfile, SingleQuoteKind};

use super::word::is_word_char;

/// `#[^\n]*` / `//[^\n]*` — to end of line (the char before the next `\n`).
pub(super) fn scan_to_eol(chars: &[(usize, char)], i: usize) -> usize {
    let n = chars.len();
    let mut j = i + 1;
    while j < n && chars[j].1 != '\n' {
        j += 1;
    }
    j
}

/// `/* ... */` — tracks nested `/*` when `nested` is true (Rust), and runs to
/// end-of-line when unclosed on the current line.
pub(super) fn scan_block(chars: &[(usize, char)], i: usize, nested: bool) -> usize {
    let n = chars.len();
    let mut depth = 1usize;
    let mut j = i + 2;
    while j < n {
        if nested && chars[j].1 == '/' && j + 1 < n && chars[j + 1].1 == '*' {
            depth += 1;
            j += 2;
        } else if chars[j].1 == '*' && j + 1 < n && chars[j + 1].1 == '/' {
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

/// `/pattern/flags` — slash-delimited regex literal respecting `[...]`
/// character classes and `\` escapes. Returns `None` if empty or unterminated.
pub(super) fn scan_slash_regex(chars: &[(usize, char)], i: usize) -> Option<usize> {
    let n = chars.len();
    if i + 1 >= n || matches!(chars[i + 1].1, '/' | '*' | '\n' | '\r') {
        return None;
    }
    let mut in_class = false;
    let mut escaped = false;
    let mut j = i + 1;
    while j < n {
        let c = chars[j].1;
        if c == '\n' || c == '\r' {
            return None;
        }
        if escaped {
            escaped = false;
            j += 1;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '[' => in_class = true,
            ']' => in_class = false,
            '/' if !in_class => {
                if j == i + 1 {
                    return None;
                }
                j += 1;
                while j < n && chars[j].1.is_ascii_alphabetic() {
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

/// `r#*"..."#*` / `br#*"..."#*` / `cr#*"..."#*` — Rust raw string literal.
/// Opening `#` count must match closing `#` count; backslashes are literal.
/// Returns `None` if malformed or unterminated.
pub(super) fn scan_rust_raw(chars: &[(usize, char)], i: usize, prefix_len: usize) -> Option<usize> {
    let n = chars.len();
    let mut j = i + prefix_len;
    let mut hashes = 0usize;
    while j < n && chars[j].1 == '#' {
        hashes += 1;
        j += 1;
    }
    if j >= n || chars[j].1 != '"' {
        return None;
    }
    j += 1;
    while j < n {
        if chars[j].1 == '"' {
            let after_quote = j + 1;
            if after_quote + hashes <= n && (0..hashes).all(|k| chars[after_quote + k].1 == '#') {
                return Some(after_quote + hashes);
            }
        }
        j += 1;
    }
    None
}

/// `"(?:[^"\\n]|\\.)*"` / `'...'` / `` `...` `` — to the closing quote,
/// no raw newline. No close → None (→ caller falls back to `RE_OTHER` for the
/// opening quote char).
pub(super) fn scan_quoted(chars: &[(usize, char)], i: usize, quote: char) -> Option<usize> {
    let n = chars.len();
    let mut j = i + 1;
    while j < n {
        let c = chars[j].1;
        if c == '\\' {
            j += 2;
        } else if c == quote {
            return Some(j + 1);
        } else if c == '\n' {
            return None;
        } else {
            j += 1;
        }
    }
    None
}

pub(super) fn scan_dstr(chars: &[(usize, char)], i: usize) -> usize {
    scan_quoted(chars, i, '"').unwrap_or(i + 1)
}

/// Kotlin double-quoted string with `${...}` interpolation support.
pub(super) fn scan_kotlin_dstr(chars: &[(usize, char)], i: usize) -> usize {
    let n = chars.len();
    let mut j = i + 1;
    while j < n {
        let c = chars[j].1;
        if c == '\\' {
            j += 2;
        } else if c == '$'
            && j + 1 < n
            && chars[j + 1].1 == '{'
            && let Some(close) = find_js_template_expr_end(chars, j + 1)
        {
            j = close + 1;
        } else if c == '"' {
            return j + 1;
        } else if c == '\n' {
            return j;
        } else {
            j += 1;
        }
    }
    n
}

/// Single-line triple-quoted Python string (`"""..."""` or `'''...'''`).
/// Returns `None` if unterminated before end of line.
pub(super) fn scan_triple_quoted(chars: &[(usize, char)], i: usize, quote: char) -> Option<usize> {
    let n = chars.len();
    let mut j = i + 3;
    while j + 2 < n {
        let c = chars[j].1;
        if c == '\\' {
            j += 2;
        } else if c == quote && chars[j + 1].1 == quote && chars[j + 2].1 == quote {
            return Some(j + 3);
        } else if c == '\n' {
            return None;
        } else {
            j += 1;
        }
    }
    None
}

/// Python prefixed string (`f"..."`, `b'...'`, `rf"..."`, etc.), supporting
/// single-line triple quotes. Returns `None` if not a valid prefixed string.
pub(super) fn scan_python_prefixed_str(chars: &[(usize, char)], i: usize) -> Option<usize> {
    let n = chars.len();
    let c0 = chars[i].1.to_ascii_lowercase();
    let q_idx = if i + 2 < n
        && matches!(
            (c0, chars[i + 1].1.to_ascii_lowercase()),
            ('r', 'b') | ('b', 'r') | ('r', 'f') | ('f', 'r')
        )
        && matches!(chars[i + 2].1, '"' | '\'')
    {
        i + 2
    } else if i + 1 < n
        && matches!(c0, 'r' | 'u' | 'b' | 'f')
        && matches!(chars[i + 1].1, '"' | '\'')
    {
        i + 1
    } else {
        return None;
    };
    let quote = chars[q_idx].1;
    if q_idx + 2 < n && chars[q_idx + 1].1 == quote && chars[q_idx + 2].1 == quote {
        scan_triple_quoted(chars, q_idx, quote)
    } else {
        scan_quoted(chars, q_idx, quote)
    }
}

pub(super) fn scan_sstr(chars: &[(usize, char)], i: usize) -> usize {
    scan_quoted(chars, i, '\'').unwrap_or(i + 1)
}

pub(super) fn scan_char_literal(
    text: &str,
    chars: &[(usize, char)],
    i: usize,
    rules: &CharLiteralProfile,
) -> Option<usize> {
    let n = chars.len();
    let mut j = i + 1;
    while j < n {
        let c = chars[j].1;
        if c == '\\' {
            j += 2;
        } else if c == '\'' {
            let start_byte = chars[i + 1].0;
            let end_byte = chars[j].0;
            let inner = &text[start_byte..end_byte];
            if rules.validate_inner(inner) {
                return Some(j + 1);
            }
            return None;
        } else if c == '\n' || c == '\r' {
            return None;
        } else {
            j += 1;
        }
    }
    None
}

pub(super) fn scan_single_quote(
    text: &str,
    chars: &[(usize, char)],
    i: usize,
    profile: &LangProfile,
) -> usize {
    match profile.single_quote {
        SingleQuoteKind::String => scan_sstr(chars, i),
        SingleQuoteKind::Char(rules) => scan_char_literal(text, chars, i, &rules).unwrap_or(i + 1),
        SingleQuoteKind::None => i + 1,
    }
}

pub(super) fn scan_bt(chars: &[(usize, char)], i: usize) -> usize {
    scan_quoted(chars, i, '`').unwrap_or(i + 1)
}

fn find_js_template_expr_end(chars: &[(usize, char)], open_brace: usize) -> Option<usize> {
    let n = chars.len();
    let mut j = open_brace + 1;
    let mut depth = 1usize;
    while j < n {
        let c = chars[j].1;
        match c {
            '\n' => return None,
            '{' => {
                depth += 1;
                j += 1;
            }
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(j);
                }
                j += 1;
            }
            '"' | '\'' => {
                j = scan_quoted(chars, j, c)?;
            }
            '`' => {
                j = scan_js_template(chars, j)?;
            }
            '/' if j + 1 < n && chars[j + 1].1 == '*' => {
                let end = scan_block(chars, j, false);
                if chars[j..end].iter().any(|&(_, ch)| ch == '\n') {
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

pub(super) fn scan_js_template(chars: &[(usize, char)], i: usize) -> Option<usize> {
    let n = chars.len();
    let mut j = i + 1;
    while j < n {
        let c = chars[j].1;
        if c == '\\' {
            j += 2;
        } else if c == '`' {
            return Some(j + 1);
        } else if c == '\n' {
            return None;
        } else if c == '$' && j + 1 < n && chars[j + 1].1 == '{' {
            let close = find_js_template_expr_end(chars, j + 1)?;
            j = close + 1;
        } else {
            j += 1;
        }
    }
    None
}

/// `[0-9a-fA-F_]+` then `\b`: trailing word boundary. None if no hex digit
/// or the trailing char is an ascii_word char (the `+` needs ≥1 hex digit, and
/// the `\b` needs an ascii non-word after — a trailing ascii_word char fails
/// the whole hex).
pub(super) fn scan_hex(chars: &[(usize, char)], i: usize) -> Option<usize> {
    let n = chars.len();
    let mut j = i;
    while j < n {
        let c = chars[j].1;
        if c.is_ascii_hexdigit() || c == '_' {
            j += 1;
        } else {
            break;
        }
    }
    if j == i {
        return None; // `+` needs ≥1 hex digit
    }
    // trailing \b: next char non-word (or EOF).
    if j < n && is_word_char(chars[j].1) {
        return None;
    }
    Some(j)
}

/// `\b\d[\d_]*(?:\.[\d_]+)?(?:[eE][+-]?\d+)?\b`. Scan the full greedy num
/// (digits, optional decimal, optional exponent), then verify the trailing
/// `\b`. If it fails, the regex backtracks: drop the exponent, then the
/// decimal, down to the bare digit run — the first drop whose end sits
/// before an ascii non-word char wins. If even the bare digit run fails the
/// trailing `\b` (a word char immediately follows, e.g. `5x`), the whole
/// num fails → the single digit is `.` (`RE_OTHER`).
/// Scan a Java or Kotlin numeric literal (`0x`/`0X`, `0b`/`0B`, decimals,
/// floats, exponents, `_` separators, and `l`/`L`/`f`/`F`/`d`/`D` suffixes;
/// `u`/`U`/`uL`/`UL` unsigned suffixes when `allow_unsigned` is set) on Unicode lines.
pub(super) fn scan_java_number(chars: &[(usize, char)], i: usize, allow_unsigned: bool) -> usize {
    let n = chars.len();
    if chars[i].1 == '0' && i + 1 < n {
        match chars[i + 1].1 {
            'x' | 'X' => {
                let mut j = i + 2;
                while j < n && (chars[j].1.is_ascii_hexdigit() || chars[j].1 == '_') {
                    j += 1;
                }
                if j > i + 2 {
                    if j < n && allow_unsigned && matches!(chars[j].1, 'u' | 'U') {
                        j += 1;
                    }
                    if j < n && matches!(chars[j].1, 'l' | 'L') {
                        j += 1;
                    }
                    if j >= n || !is_word_char(chars[j].1) {
                        return j;
                    }
                    return i + 1;
                }
            }
            'b' | 'B' => {
                let mut j = i + 2;
                while j < n && matches!(chars[j].1, '0' | '1' | '_') {
                    j += 1;
                }
                if j > i + 2 {
                    if j < n && allow_unsigned && matches!(chars[j].1, 'u' | 'U') {
                        j += 1;
                    }
                    if j < n && matches!(chars[j].1, 'l' | 'L') {
                        j += 1;
                    }
                    if j >= n || !is_word_char(chars[j].1) {
                        return j;
                    }
                    return i + 1;
                }
            }
            _ => {}
        }
    }
    let mut end = i;
    while end < n && (chars[end].1.is_ascii_digit() || chars[end].1 == '_') {
        end += 1;
    }
    let mut is_float = false;
    if end < n && chars[end].1 == '.' {
        let mut j = end + 1;
        while j < n && (chars[j].1.is_ascii_digit() || chars[j].1 == '_') {
            j += 1;
        }
        if j > end + 1 {
            end = j;
            is_float = true;
        }
    }
    if end < n && matches!(chars[end].1, 'e' | 'E') {
        let mut j = end + 1;
        if j < n && matches!(chars[j].1, '+' | '-') {
            j += 1;
        }
        let d_start = j;
        while j < n && (chars[j].1.is_ascii_digit() || chars[j].1 == '_') {
            j += 1;
        }
        if j > d_start {
            end = j;
            is_float = true;
        }
    }
    if end < n {
        let s = chars[end].1;
        if matches!(s, 'f' | 'F') || (!allow_unsigned && matches!(s, 'd' | 'D')) {
            end += 1;
        } else if !is_float {
            if allow_unsigned && matches!(s, 'u' | 'U') {
                end += 1;
                if end < n && matches!(chars[end].1, 'l' | 'L') {
                    end += 1;
                }
            } else if matches!(s, 'l' | 'L') {
                end += 1;
            }
        }
    }
    if end >= n || !is_word_char(chars[end].1) {
        end
    } else {
        i + 1
    }
}

pub(super) fn scan_num_or_other(chars: &[(usize, char)], i: usize) -> usize {
    let n = chars.len();
    // bare digit run `\d[\d_]*`
    let mut digits_end = i;
    while digits_end < n {
        let c = chars[digits_end].1;
        if c.is_ascii_digit() || c == '_' {
            digits_end += 1;
        } else {
            break;
        }
    }
    // optional decimal `\.[\d_]+`
    let mut after_dec = digits_end;
    if digits_end < n && chars[digits_end].1 == '.' {
        let mut j = digits_end + 1;
        while j < n && (chars[j].1.is_ascii_digit() || chars[j].1 == '_') {
            j += 1;
        }
        if j > digits_end + 1 {
            after_dec = j;
        }
    }
    // optional exponent `[eE][+-]?\d+`
    let mut after_exp = after_dec;
    if after_dec < n && (chars[after_dec].1 == 'e' || chars[after_dec].1 == 'E') {
        let mut j = after_dec + 1;
        if j < n && (chars[j].1 == '+' || chars[j].1 == '-') {
            j += 1;
        }
        let start_digits = j;
        while j < n && (chars[j].1.is_ascii_digit() || chars[j].1 == '_') {
            j += 1;
        }
        if j > start_digits {
            after_exp = j;
        }
    }
    // Backtrack ladder (longest first): full, without exp, without decimal.
    for &end in &[after_exp, after_dec, digits_end] {
        let tail_ok = end >= n || !is_word_char(chars[end].1);
        if tail_ok {
            return end;
        }
    }
    i + 1 // bare digit run followed by a word char → num fails → RE_OTHER `.`
}

/// Unicode identifier scan: `[\p{Alphabetic}_][\p{Alphabetic}\p{Numeric}_]*`
pub(super) fn scan_ident(chars: &[(usize, char)], i: usize) -> usize {
    let n = chars.len();
    let mut j = i + 1;
    while j < n && is_word_char(chars[j].1) {
        j += 1;
    }
    j
}

/// `\s+` (Unicode whitespace, like the regex crate's `\s`).
pub(super) fn scan_ws(chars: &[(usize, char)], i: usize) -> usize {
    let n = chars.len();
    let mut j = i + 1;
    while j < n && chars[j].1.is_whitespace() {
        j += 1;
    }
    j
}
