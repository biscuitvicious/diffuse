//! Per-line syntax classifier for CSS, SCSS, and Less stylesheets.
//!
//! Distinguishes at-rules (`@layer`, `@import`, `@media`, `@supports`,
//! `@keyframes`, plus SCSS/Less preprocessor directives), selectors (elements,
//! `.class`, `#id`, `:pseudo`, `::pseudo`, `[attr="val"]`, `&` parent selector,
//! combinators), property and variable declarations (`--custom`, `$var`,
//! `@var`), hex colors (`#f6f4ee` as `Literal`, never a comment), numbers with
//! units, CSS functions (`var()`, `oklch()`, `clamp()`), interpolation
//! (`#{...}`, `@{...}`), strings, `//` line comments (SCSS/Less), and
//! `!important`/`!default`/`!global`/`!optional`. Multi-line `/* ... */`
//! continuation lines are already handled by the caller's block-comment
//! preamble.

use crate::color::TokenColor;

use super::token::ClassifiedToken;

#[derive(Clone, Copy, PartialEq, Eq)]
enum CssFlavor {
    Css,
    Scss,
    Less,
}

impl CssFlavor {
    #[inline]
    fn from_profile(name: &str) -> Self {
        match name {
            "scss" => Self::Scss,
            "less" => Self::Less,
            _ => Self::Css,
        }
    }
}

#[inline]
fn is_line_comment_start(bytes: &[u8], i: usize, flavor: CssFlavor) -> bool {
    flavor != CssFlavor::Css && bytes[i..].starts_with(b"//") && (i == 0 || bytes[i - 1] != b':')
}

/// Scans an interpolation expression (`#{...}` in SCSS or `@{...}` in Less),
/// returning the updated byte offset after the closing `}` (or `end_limit`).
fn emit_interpolation<'a>(
    text: &'a str,
    i: usize,
    end_limit: usize,
    flavor: CssFlavor,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) -> usize {
    emit(&text[i..i + 2], TokenColor::Punctuation, f);
    let inner_start = i + 2;
    let bytes = text.as_bytes();
    let mut j = inner_start;
    let mut depth = 1usize;
    while j < end_limit && depth > 0 {
        if bytes[j] == b'{' {
            depth += 1;
        } else if bytes[j] == b'}' {
            depth -= 1;
            if depth == 0 {
                break;
            }
        }
        j += 1;
    }
    if j > inner_start {
        if flavor == CssFlavor::Less && text[inner_start..j].bytes().all(is_ident_byte) {
            emit(&text[inner_start..j], TokenColor::Type, f);
        } else {
            emit_values(text, inner_start, j, flavor, f);
        }
    }
    if j < end_limit && bytes[j] == b'}' {
        emit(&text[j..j + 1], TokenColor::Punctuation, f);
        j + 1
    } else {
        j
    }
}

#[inline]
fn is_interpolation_start(bytes: &[u8], i: usize, flavor: CssFlavor) -> bool {
    (flavor == CssFlavor::Scss && bytes[i..].starts_with(b"#{"))
        || (flavor == CssFlavor::Less && bytes[i..].starts_with(b"@{"))
}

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
    b.is_ascii_alphabetic() || b == b'_' || b == b'-'
}

#[inline]
fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn scan_comment<'a>(text: &'a str, i: usize, f: &mut dyn FnMut(ClassifiedToken<'a>)) -> usize {
    let n = text.len();
    let end = text[i + 2..].find("*/").map_or(n, |rel| i + 2 + rel + 2);
    emit(&text[i..end], TokenColor::Comment, f);
    end
}

fn scan_string<'a>(text: &'a str, i: usize, f: &mut dyn FnMut(ClassifiedToken<'a>)) -> usize {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let q = bytes[i];
    let mut j = i + 1;
    while j < n {
        if bytes[j] == b'\\' {
            j += 2;
        } else if bytes[j] == q {
            j += 1;
            break;
        } else {
            j += 1;
        }
    }
    let end = j.min(n);
    emit(&text[i..end], TokenColor::String, f);
    end
}

fn scan_number<'a>(text: &'a str, i: usize, f: &mut dyn FnMut(ClassifiedToken<'a>)) -> usize {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut j = i;
    if matches!(bytes[j], b'-' | b'+') {
        j += 1;
    }
    while j < n && bytes[j].is_ascii_digit() {
        j += 1;
    }
    if bytes.get(j) == Some(&b'.') && bytes.get(j + 1).is_some_and(u8::is_ascii_digit) {
        j += 1;
        while j < n && bytes[j].is_ascii_digit() {
            j += 1;
        }
    }
    // CSS dimension unit (`rem`, `px`, `ms`, `vw`, `fr`, `deg`, etc.) or `%`.
    if bytes.get(j) == Some(&b'%') {
        j += 1;
    } else {
        while j < n && bytes[j].is_ascii_alphabetic() {
            j += 1;
        }
    }
    emit(&text[i..j], TokenColor::Number, f);
    j
}

#[inline]
fn is_number_start(bytes: &[u8], i: usize) -> bool {
    let b = bytes[i];
    if b.is_ascii_digit() {
        return true;
    }
    if b == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
        return true;
    }
    if matches!(b, b'-' | b'+') {
        return bytes.get(i + 1).is_some_and(u8::is_ascii_digit)
            || (bytes.get(i + 1) == Some(&b'.')
                && bytes.get(i + 2).is_some_and(u8::is_ascii_digit));
    }
    false
}

/// Returns the byte offset of the top-level property or variable `:` if `text`
/// is a CSS/SCSS/Less declaration line (e.g., `  background-color: var(--x);`,
/// `--tok: #fff;`, `$primary: #fff;`, or Less `@primary: #fff;`).
fn find_declaration_colon(text: &str, flavor: CssFlavor) -> Option<usize> {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.ends_with('{') {
        return None;
    }
    if trimmed.starts_with('@') && flavor != CssFlavor::Less {
        return None;
    }
    if trimmed.ends_with(',') && !trimmed.contains(':') {
        return None;
    }
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    while i < n && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i >= n {
        return None;
    }
    let var_prefix = (flavor == CssFlavor::Scss && bytes[i] == b'$')
        || (flavor == CssFlavor::Less && bytes[i] == b'@');
    if var_prefix {
        i += 1;
        if i >= n || !is_ident_start(bytes[i]) {
            return None;
        }
    } else if !is_ident_start(bytes[i]) {
        return None;
    }
    let name_start = i;
    while i < n && is_ident_byte(bytes[i]) {
        i += 1;
    }
    if i == name_start {
        return None;
    }
    while i < n && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    // Single `:` (not `::` pseudo-element).
    if bytes.get(i) == Some(&b':') && bytes.get(i + 1) != Some(&b':') {
        let after = text[i + 1..].trim();
        if after.is_empty()
            || (trimmed.ends_with(',') && after.starts_with(|c: char| c.is_ascii_alphabetic()))
                && !after.contains(' ')
        {
            return None;
        }
        return Some(i);
    }
    None
}

fn emit_values<'a>(
    text: &'a str,
    mut i: usize,
    end_limit: usize,
    flavor: CssFlavor,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) {
    let bytes = text.as_bytes();
    while i < end_limit {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            let start = i;
            while i < end_limit && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            emit(&text[start..i], TokenColor::Default, f);
            continue;
        }
        if is_line_comment_start(bytes, i, flavor) {
            emit(&text[i..end_limit], TokenColor::Comment, f);
            return;
        }
        if bytes[i..].starts_with(b"/*") {
            i = scan_comment(text, i, f).min(end_limit);
            continue;
        }
        if b == b'"' || b == b'\'' {
            i = scan_string(text, i, f).min(end_limit);
            continue;
        }
        if is_interpolation_start(bytes, i, flavor) {
            i = emit_interpolation(text, i, end_limit, flavor, f);
            continue;
        }
        if b == b'!' {
            let flag = if bytes[i..].starts_with(b"!important") {
                Some(10)
            } else if flavor == CssFlavor::Scss && bytes[i..].starts_with(b"!default") {
                Some(8)
            } else if flavor == CssFlavor::Scss && bytes[i..].starts_with(b"!global") {
                Some(7)
            } else if flavor == CssFlavor::Scss && bytes[i..].starts_with(b"!optional") {
                Some(9)
            } else {
                None
            };
            if let Some(len) = flag {
                let end = (i + len).min(end_limit);
                if bytes.get(end).is_none_or(|nb| !is_ident_byte(*nb)) {
                    emit(&text[i..end], TokenColor::Keyword, f);
                    i = end;
                    continue;
                }
            }
        }
        if ((flavor == CssFlavor::Scss && b == b'$') || (flavor == CssFlavor::Less && b == b'@'))
            && bytes.get(i + 1).is_some_and(|nb| is_ident_start(*nb))
        {
            let start = i;
            i += 1;
            while i < end_limit && is_ident_byte(bytes[i]) {
                i += 1;
            }
            emit(&text[start..i], TokenColor::Type, f);
            continue;
        }
        if b == b'#' {
            let start = i;
            i += 1;
            while i < end_limit && bytes[i].is_ascii_hexdigit() {
                i += 1;
            }
            let hex_len = i - start - 1;
            let color = if matches!(hex_len, 3 | 4 | 6 | 8) {
                TokenColor::Literal
            } else {
                TokenColor::Punctuation
            };
            emit(&text[start..i], color, f);
            continue;
        }
        if is_number_start(bytes, i) {
            i = scan_number(text, i, f).min(end_limit);
            continue;
        }
        if bytes[i..].starts_with(b"--") {
            let start = i;
            i += 2;
            while i < end_limit && is_ident_byte(bytes[i]) {
                i += 1;
            }
            emit(&text[start..i], TokenColor::Type, f);
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' || b == b'-' {
            let start = i;
            i += 1;
            while i < end_limit && is_ident_byte(bytes[i]) {
                i += 1;
            }
            let word = &text[start..i];
            let color = if bytes.get(i) == Some(&b'(') {
                TokenColor::Function
            } else if flavor != CssFlavor::Css && matches!(word, "true" | "false" | "null") {
                TokenColor::Literal
            } else {
                TokenColor::Default
            };
            emit(word, color, f);
            continue;
        }
        if matches!(b, b'+' | b'-' | b'*' | b'/' | b'=')
            || (flavor != CssFlavor::Css && matches!(b, b'<' | b'>' | b'!'))
        {
            emit(&text[i..i + 1], TokenColor::Operator, f);
            i += 1;
            continue;
        }
        let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
        emit(&text[i..i + ch_len], TokenColor::Punctuation, f);
        i += ch_len;
    }
}

fn emit_attr_selector<'a>(
    text: &'a str,
    mut i: usize,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) -> usize {
    let bytes = text.as_bytes();
    let n = bytes.len();
    emit(&text[i..i + 1], TokenColor::Punctuation, f);
    i += 1;
    let mut saw_name = false;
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
        if b == b']' {
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            return i + 1;
        }
        if b == b'"' || b == b'\'' {
            i = scan_string(text, i, f);
            continue;
        }
        if matches!(b, b'^' | b'$' | b'*' | b'|' | b'~') && bytes.get(i + 1) == Some(&b'=') {
            emit(&text[i..i + 2], TokenColor::Operator, f);
            i += 2;
            continue;
        }
        if b == b'=' {
            emit(&text[i..i + 1], TokenColor::Operator, f);
            i += 1;
            continue;
        }
        if is_ident_start(b) {
            let start = i;
            i += 1;
            while i < n && is_ident_byte(bytes[i]) {
                i += 1;
            }
            let color = if !saw_name {
                saw_name = true;
                TokenColor::Attribute
            } else {
                TokenColor::Default
            };
            emit(&text[start..i], color, f);
            continue;
        }
        let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
        emit(&text[i..i + ch_len], TokenColor::Punctuation, f);
        i += ch_len;
    }
    n
}

fn emit_selector<'a>(
    text: &'a str,
    mut i: usize,
    stop_paren: bool,
    flavor: CssFlavor,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) -> usize {
    let bytes = text.as_bytes();
    let n = bytes.len();
    while i < n {
        let b = bytes[i];
        if stop_paren && b == b')' {
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            return i + 1;
        }
        if b.is_ascii_whitespace() {
            let start = i;
            while i < n && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            emit(&text[start..i], TokenColor::Default, f);
            continue;
        }
        if is_line_comment_start(bytes, i, flavor) {
            emit(&text[i..n], TokenColor::Comment, f);
            return n;
        }
        if bytes[i..].starts_with(b"/*") {
            i = scan_comment(text, i, f);
            continue;
        }
        if is_interpolation_start(bytes, i, flavor) {
            i = emit_interpolation(text, i, n, flavor, f);
            continue;
        }
        if b == b'"' || b == b'\'' {
            i = scan_string(text, i, f);
            continue;
        }
        if b == b'[' {
            i = emit_attr_selector(text, i, f);
            continue;
        }
        if flavor != CssFlavor::Css && b == b'&' {
            emit(&text[i..i + 1], TokenColor::Keyword, f);
            i += 1;
            continue;
        }
        if b == b'.' || b == b'#' {
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            i += 1;
            while i < n {
                if is_ident_byte(bytes[i]) {
                    let start = i;
                    while i < n && is_ident_byte(bytes[i]) {
                        i += 1;
                    }
                    emit(&text[start..i], TokenColor::Type, f);
                } else if is_interpolation_start(bytes, i, flavor) {
                    i = emit_interpolation(text, i, n, flavor, f);
                } else {
                    break;
                }
            }
            continue;
        }
        if b == b':' {
            let colons = if bytes.get(i + 1) == Some(&b':') {
                2
            } else {
                1
            };
            emit(&text[i..i + colons], TokenColor::Punctuation, f);
            i += colons;
            let start = i;
            while i < n && is_ident_byte(bytes[i]) {
                i += 1;
            }
            emit(&text[start..i], TokenColor::Attribute, f);
            if bytes.get(i) == Some(&b'(') {
                emit(&text[i..i + 1], TokenColor::Punctuation, f);
                i = emit_selector(text, i + 1, true, flavor, f);
            }
            continue;
        }
        if is_number_start(bytes, i) {
            i = scan_number(text, i, f);
            continue;
        }
        if matches!(b, b'>' | b'+' | b'~' | b'*') {
            emit(&text[i..i + 1], TokenColor::Operator, f);
            i += 1;
            continue;
        }
        if is_ident_start(b) {
            let start = i;
            i += 1;
            while i < n && is_ident_byte(bytes[i]) {
                i += 1;
            }
            emit(&text[start..i], TokenColor::Keyword, f);
            continue;
        }
        let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
        emit(&text[i..i + ch_len], TokenColor::Punctuation, f);
        i += ch_len;
    }
    n
}

fn emit_at_rule<'a>(text: &'a str, flavor: CssFlavor, f: &mut dyn FnMut(ClassifiedToken<'a>)) {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut after_keyframes = false;
    let mut after_fn_name = false;
    let mut is_feature_query = false;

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
        if is_line_comment_start(bytes, i, flavor) {
            emit(&text[i..n], TokenColor::Comment, f);
            return;
        }
        if bytes[i..].starts_with(b"/*") {
            i = scan_comment(text, i, f);
            continue;
        }
        if b == b'"' || b == b'\'' {
            i = scan_string(text, i, f);
            continue;
        }
        if b == b'@' {
            let start = i;
            i += 1;
            while i < n && is_ident_byte(bytes[i]) {
                i += 1;
            }
            let rule = &text[start..i];
            if flavor == CssFlavor::Less && start > 0 && !text[..start].trim().is_empty() {
                emit(rule, TokenColor::Type, f);
            } else {
                after_keyframes = rule == "@keyframes";
                after_fn_name =
                    flavor != CssFlavor::Css && matches!(rule, "@mixin" | "@include" | "@function");
                is_feature_query = matches!(rule, "@media" | "@supports" | "@container");
                emit(rule, TokenColor::Keyword, f);
            }
            continue;
        }
        if flavor == CssFlavor::Scss
            && b == b'$'
            && bytes.get(i + 1).is_some_and(|nb| is_ident_start(*nb))
        {
            let start = i;
            i += 1;
            while i < n && is_ident_byte(bytes[i]) {
                i += 1;
            }
            emit(&text[start..i], TokenColor::Type, f);
            continue;
        }
        if b == b'(' {
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            i += 1;
            if flavor != CssFlavor::Css && !is_feature_query {
                let open = i;
                let mut depth = 1usize;
                let mut in_quote: Option<u8> = None;
                while i < n && depth > 0 {
                    let cb = bytes[i];
                    if let Some(q) = in_quote {
                        if cb == b'\\' {
                            i = (i + 2).min(n);
                            continue;
                        }
                        if cb == q {
                            in_quote = None;
                        }
                        i += 1;
                        continue;
                    }
                    if cb == b'"' || cb == b'\'' {
                        in_quote = Some(cb);
                        i += 1;
                    } else if cb == b'(' {
                        depth += 1;
                        i += 1;
                    } else if cb == b')' {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                        i += 1;
                    } else {
                        i += 1;
                    }
                }
                emit_values(text, open, i, flavor, f);
                if i < n && bytes[i] == b')' {
                    emit(&text[i..i + 1], TokenColor::Punctuation, f);
                    i += 1;
                }
                continue;
            }
            // Inside a feature query `(feature: value)` or SCSS/Less param list.
            let mut saw_feature = false;
            while i < n {
                let cb = bytes[i];
                if cb == b')' {
                    emit(&text[i..i + 1], TokenColor::Punctuation, f);
                    i += 1;
                    break;
                }
                if cb == b',' {
                    emit(&text[i..i + 1], TokenColor::Punctuation, f);
                    saw_feature = false;
                    i += 1;
                    continue;
                }
                if cb == b'"' || cb == b'\'' {
                    i = scan_string(text, i, f);
                    continue;
                }
                if cb.is_ascii_whitespace() {
                    let start = i;
                    while i < n && bytes[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    emit(&text[start..i], TokenColor::Default, f);
                    continue;
                }
                if ((flavor == CssFlavor::Scss && cb == b'$')
                    || (flavor == CssFlavor::Less && cb == b'@'))
                    && bytes.get(i + 1).is_some_and(|nb| is_ident_start(*nb))
                {
                    let start = i;
                    i += 1;
                    while i < n && is_ident_byte(bytes[i]) {
                        i += 1;
                    }
                    emit(&text[start..i], TokenColor::Type, f);
                    continue;
                }
                if cb == b':' {
                    emit(&text[i..i + 1], TokenColor::Punctuation, f);
                    i += 1;
                    // Value until `,` or matching `)`.
                    let mut depth = 1usize;
                    let val_start = i;
                    while i < n && depth > 0 {
                        if bytes[i] == b'(' {
                            depth += 1;
                        } else if bytes[i] == b')' {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        } else if bytes[i] == b',' && depth == 1 {
                            break;
                        }
                        i += 1;
                    }
                    emit_values(text, val_start, i, flavor, f);
                    continue;
                }
                if flavor != CssFlavor::Css && is_number_start(bytes, i) {
                    i = scan_number(text, i, f);
                    continue;
                }
                if is_ident_start(cb) {
                    let start = i;
                    i += 1;
                    while i < n && is_ident_byte(bytes[i]) {
                        i += 1;
                    }
                    let color = if !saw_feature {
                        saw_feature = true;
                        TokenColor::Attribute
                    } else {
                        TokenColor::Default
                    };
                    emit(&text[start..i], color, f);
                    continue;
                }
                let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
                emit(&text[i..i + ch_len], TokenColor::Punctuation, f);
                i += ch_len;
            }
            continue;
        }
        if flavor != CssFlavor::Css && is_number_start(bytes, i) {
            i = scan_number(text, i, f);
            continue;
        }
        if flavor != CssFlavor::Css && b == b'#' {
            let start = i;
            i += 1;
            while i < n && bytes[i].is_ascii_hexdigit() {
                i += 1;
            }
            let hex_len = i - start - 1;
            let color = if matches!(hex_len, 3 | 4 | 6 | 8) {
                TokenColor::Literal
            } else {
                TokenColor::Punctuation
            };
            emit(&text[start..i], color, f);
            continue;
        }
        if flavor != CssFlavor::Css
            && matches!(b, b'+' | b'-' | b'*' | b'/' | b'=' | b'<' | b'>' | b'!')
        {
            emit(&text[i..i + 1], TokenColor::Operator, f);
            i += 1;
            continue;
        }
        if is_ident_start(b) {
            let start = i;
            i += 1;
            while i < n && is_ident_byte(bytes[i]) {
                i += 1;
            }
            let word = &text[start..i];
            let color = if after_fn_name && bytes.get(i) == Some(&b'.') {
                TokenColor::Default
            } else if bytes.get(i) == Some(&b'(') || after_fn_name {
                after_fn_name = false;
                TokenColor::Function
            } else if after_keyframes {
                after_keyframes = false;
                TokenColor::Type
            } else if flavor != CssFlavor::Css && matches!(word, "true" | "false" | "null") {
                TokenColor::Literal
            } else if matches!(
                word,
                "and" | "not" | "only" | "or" | "screen" | "print" | "all"
            ) || (flavor != CssFlavor::Css
                && matches!(
                    word,
                    "as" | "with" | "show" | "hide" | "from" | "through" | "to" | "in" | "if"
                ))
            {
                TokenColor::Keyword
            } else {
                TokenColor::Default
            };
            emit(word, color, f);
            continue;
        }
        let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
        emit(&text[i..i + ch_len], TokenColor::Punctuation, f);
        i += ch_len;
    }
}

/// Stream semantic tokens for `;`-separated inline CSS declarations (such as
/// an HTML `style="..."` attribute body or the inside of a single-line rule).
pub(super) fn for_each_css_inline_declarations<'a>(
    text: &'a str,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) {
    for_each_css_inline_declarations_with_flavor(text, CssFlavor::Css, f);
}

fn for_each_css_inline_declarations_with_flavor<'a>(
    text: &'a str,
    flavor: CssFlavor,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut seg_start = 0usize;
    let mut i = 0usize;
    let mut paren_depth = 0usize;

    while i < n {
        let b = bytes[i];
        if bytes[i..].starts_with(b"/*") {
            let end = text[i + 2..].find("*/").map_or(n, |rel| i + 2 + rel + 2);
            i = end;
            continue;
        }
        if b == b'"' || b == b'\'' {
            let q = b;
            i += 1;
            while i < n {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(n);
                } else if bytes[i] == q {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        if b == b'(' {
            paren_depth += 1;
            i += 1;
            continue;
        }
        if b == b')' {
            paren_depth = paren_depth.saturating_sub(1);
            i += 1;
            continue;
        }
        if b == b';' && paren_depth == 0 {
            emit_inline_declaration(&text[seg_start..i], flavor, f);
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            i += 1;
            seg_start = i;
            continue;
        }
        i += 1;
    }

    if seg_start < n {
        emit_inline_declaration(&text[seg_start..n], flavor, f);
    }
}

fn emit_inline_declaration<'a>(
    text: &'a str,
    flavor: CssFlavor,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;

    while i < n {
        if bytes[i].is_ascii_whitespace() {
            let start = i;
            while i < n && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            emit(&text[start..i], TokenColor::Default, f);
        } else if is_line_comment_start(bytes, i, flavor) {
            emit(&text[i..n], TokenColor::Comment, f);
            return;
        } else if bytes[i..].starts_with(b"/*") {
            i = scan_comment(text, i, f);
        } else {
            break;
        }
    }
    if i >= n {
        return;
    }

    let var_prefix = (flavor == CssFlavor::Scss && bytes[i] == b'$')
        || (flavor == CssFlavor::Less && bytes[i] == b'@');
    if var_prefix || is_ident_start(bytes[i]) {
        let name_start = i;
        if var_prefix {
            i += 1;
        }
        while i < n && is_ident_byte(bytes[i]) {
            i += 1;
        }
        let name_end = i;
        while i < n && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if bytes.get(i) == Some(&b':') && bytes.get(i + 1) != Some(&b':') {
            let prop_name = &text[name_start..name_end];
            let prop_color = if var_prefix || prop_name.starts_with("--") {
                TokenColor::Type
            } else {
                TokenColor::Attribute
            };
            emit(prop_name, prop_color, f);
            emit(&text[name_end..i], TokenColor::Default, f);
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            emit_values(text, i + 1, n, flavor, f);
            return;
        }
        emit_values(text, name_start, n, flavor, f);
        return;
    }

    emit_values(text, i, n, flavor, f);
}

/// If `text` contains a single-line flat rule (`<selector> { <decls> }`),
/// return `(open_brace, close_brace)`. Returns `None` if braces are nested or
/// unclosed on the line.
fn find_single_line_rule_braces(text: &str, flavor: CssFlavor) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut open = None;

    while i < n {
        let b = bytes[i];
        if is_line_comment_start(bytes, i, flavor) {
            return None;
        }
        if bytes[i..].starts_with(b"/*") {
            i = text[i + 2..].find("*/").map_or(n, |rel| i + 2 + rel + 2);
            continue;
        }
        if is_interpolation_start(bytes, i, flavor) {
            i += 2;
            let mut depth = 1usize;
            while i < n && depth > 0 {
                if bytes[i] == b'{' {
                    depth += 1;
                } else if bytes[i] == b'}' {
                    depth -= 1;
                }
                i += 1;
            }
            continue;
        }
        if b == b'"' || b == b'\'' {
            let q = b;
            i += 1;
            while i < n {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(n);
                } else if bytes[i] == q {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        if b == b'{' {
            if open.is_some() {
                return None;
            }
            open = Some(i);
        } else if b == b'}'
            && let Some(open_idx) = open
        {
            return Some((open_idx, i));
        }
        i += 1;
    }
    None
}

/// Stream semantic tokens for a single CSS, SCSS, or Less line (with
/// multi-line `/* ... */` continuation already stripped by the caller).
pub(super) fn for_each_css_token<'a>(
    text: &'a str,
    profile_name: &str,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) {
    let flavor = CssFlavor::from_profile(profile_name);
    for_each_css_token_with_flavor(text, flavor, f);
}

fn for_each_css_token_with_flavor<'a>(
    text: &'a str,
    flavor: CssFlavor,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) {
    let trimmed = text.trim_start();
    if trimmed.is_empty() {
        emit(text, TokenColor::Default, f);
        return;
    }
    let lead = text.len() - trimmed.len();
    if is_line_comment_start(text.as_bytes(), lead, flavor) {
        emit(&text[..lead], TokenColor::Default, f);
        emit(&text[lead..], TokenColor::Comment, f);
        return;
    }
    if trimmed.starts_with("/*") {
        emit(&text[..lead], TokenColor::Default, f);
        let after = scan_comment(text, lead, f);
        if after < text.len() {
            for_each_css_token_with_flavor(&text[after..], flavor, f);
        }
        return;
    }
    if let Some(colon) = find_declaration_colon(text, flavor) {
        let bytes = text.as_bytes();
        let mut i = 0usize;
        while i < colon && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        emit(&text[..i], TokenColor::Default, f);
        let is_var = (flavor == CssFlavor::Scss && bytes[i] == b'$')
            || (flavor == CssFlavor::Less && bytes[i] == b'@');
        let mut name_end = i + usize::from(is_var);
        while name_end < colon && is_ident_byte(bytes[name_end]) {
            name_end += 1;
        }
        let prop_name = &text[i..name_end];
        let prop_color = if is_var || prop_name.starts_with("--") {
            TokenColor::Type
        } else {
            TokenColor::Attribute
        };
        emit(prop_name, prop_color, f);
        emit(&text[name_end..colon], TokenColor::Default, f);
        emit(&text[colon..colon + 1], TokenColor::Punctuation, f);
        emit_values(text, colon + 1, text.len(), flavor, f);
        return;
    }
    if trimmed.starts_with('@') && !is_interpolation_start(text.as_bytes(), lead, flavor) {
        emit_at_rule(text, flavor, f);
        return;
    }
    if let Some((open, close)) = find_single_line_rule_braces(text, flavor) {
        emit_selector(&text[..open], 0, false, flavor, f);
        emit(&text[open..open + 1], TokenColor::Punctuation, f);
        for_each_css_inline_declarations_with_flavor(&text[open + 1..close], flavor, f);
        emit(&text[close..close + 1], TokenColor::Punctuation, f);
        if close + 1 < text.len() {
            for_each_css_token_with_flavor(&text[close + 1..], flavor, f);
        }
        return;
    }
    emit_selector(text, 0, false, flavor, f);
}
