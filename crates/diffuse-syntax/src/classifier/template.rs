//! Inline syntax classifier for HTML template languages:
//! - Jinja2 / Django / Nunjucks / Twig (`{% ... %}`, `{{ ... }}`, `{# ... #}`)
//! - Handlebars / Mustache (`{{{ ... }}}`, `{{ ... }}`, `{{!-- ... --}}`, `{{! ... }}`)
//! - Go `html/template` (`{{ ... }}`, `{{- ... -}}`, `{{/* ... */}}`)
//!
//! All functions preserve exact input bytes (`sum(tok.text.len()) == span.len()`).

use crate::{color::TokenColor, profile::MarkupMultilineState};

use super::token::ClassifiedToken;

/// Template dialect active inside a markup host profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TemplateFlavor {
    Jinja,
    Hbs,
    GoTpl,
}

const JINJA_KEYWORDS: &[&str] = &[
    "and",
    "as",
    "async",
    "autoescape",
    "block",
    "call",
    "elif",
    "else",
    "endautoescape",
    "endblock",
    "endcall",
    "endfilter",
    "endfor",
    "endif",
    "endmacro",
    "endraw",
    "endset",
    "endtrans",
    "endwith",
    "extends",
    "filter",
    "for",
    "from",
    "if",
    "import",
    "in",
    "include",
    "is",
    "macro",
    "not",
    "or",
    "raw",
    "recursive",
    "scoped",
    "set",
    "trans",
    "with",
];

const JINJA_LITERALS: &[&str] = &["False", "None", "True", "false", "none", "null", "true"];

const HBS_BLOCK_KEYWORDS: &[&str] = &["each", "else", "if", "unless", "with"];

const GOTMPL_KEYWORDS: &[&str] = &[
    "block", "break", "continue", "define", "else", "end", "if", "range", "template", "with",
];

const GOTMPL_LITERALS: &[&str] = &["false", "nil", "true"];

const GOTMPL_BUILTINS: &[&str] = &[
    "and", "call", "eq", "ge", "gt", "html", "index", "js", "le", "len", "lt", "ne", "not", "or",
    "print", "printf", "println", "slice", "urlquery",
];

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

fn scan_quoted(bytes: &[u8], start: usize, quote: u8) -> usize {
    let n = bytes.len();
    let mut j = start + 1;
    while j < n {
        if quote != b'`' && bytes[j] == b'\\' {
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
        while k < n && (bytes[k].is_ascii_digit() || bytes[k] == b'_') {
            k += 1;
        }
        if k > d_start {
            j = k;
        }
    }
    j
}

/// Find the byte offset immediately after the closing delimiter of an incoming
/// multi-line template comment state on `text`.
pub(super) fn find_multiline_template_comment_end(
    text: &str,
    state: MarkupMultilineState,
) -> Option<usize> {
    match state {
        MarkupMultilineState::JinjaComment => text.find("#}").map(|rel| rel + 2),
        MarkupMultilineState::HbsBlockComment => text.find("--}}").map(|rel| rel + 4),
        MarkupMultilineState::HbsComment => text.find("}}").map(|rel| rel + 2),
        MarkupMultilineState::GoTplComment => find_gotmpl_comment_end(text.as_bytes(), 0),
        _ => None,
    }
}

fn find_gotmpl_comment_end(bytes: &[u8], mut i: usize) -> Option<usize> {
    let n = bytes.len();
    while i + 1 < n {
        if bytes[i] == b'*' && bytes[i + 1] == b'/' {
            let mut j = i + 2;
            while j < n && matches!(bytes[j], b' ' | b'\t') {
                j += 1;
            }
            if j < n && bytes[j] == b'-' {
                j += 1;
            }
            if bytes[j..].starts_with(b"}}") {
                return Some(j + 2);
            }
            i += 2;
            continue;
        }
        i += 1;
    }
    None
}

fn find_delim_close(bytes: &[u8], mut i: usize, close: &[u8]) -> Option<usize> {
    let n = bytes.len();
    while i < n {
        let b = bytes[i];
        if matches!(b, b'"' | b'\'' | b'`') {
            i = scan_quoted(bytes, i, b);
            continue;
        }
        if bytes[i..].starts_with(close) {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Find the byte offset immediately after a template span starting at `start`,
/// respecting quotes inside the template tag (used when scanning HTML attribute
/// values so embedded quotes do not prematurely close the attribute).
pub(super) fn find_template_span_end(
    text: &str,
    start: usize,
    flavor: TemplateFlavor,
) -> Option<usize> {
    let bytes = text.as_bytes();
    let rest = &bytes[start..];
    match flavor {
        TemplateFlavor::Jinja => {
            if rest.starts_with(b"{#") {
                return text[start + 2..]
                    .find("#}")
                    .map(|rel| start + 2 + rel + 2)
                    .or(Some(bytes.len()));
            }
            if rest.starts_with(b"{%") {
                return find_delim_close(bytes, start + 2, b"%}")
                    .map(|pos| pos + 2)
                    .or(Some(bytes.len()));
            }
            if rest.starts_with(b"{{") {
                return find_delim_close(bytes, start + 2, b"}}")
                    .map(|pos| pos + 2)
                    .or(Some(bytes.len()));
            }
            None
        }
        TemplateFlavor::Hbs => {
            if rest.starts_with(b"{{!--") {
                return text[start + 5..]
                    .find("--}}")
                    .map(|rel| start + 5 + rel + 4)
                    .or(Some(bytes.len()));
            }
            if rest.starts_with(b"{{!") {
                return text[start + 3..]
                    .find("}}")
                    .map(|rel| start + 3 + rel + 2)
                    .or(Some(bytes.len()));
            }
            if rest.starts_with(b"{{{") {
                return find_delim_close(bytes, start + 3, b"}}}")
                    .map(|pos| pos + 3)
                    .or(Some(bytes.len()));
            }
            if rest.starts_with(b"{{") {
                return find_delim_close(bytes, start + 2, b"}}")
                    .map(|pos| pos + 2)
                    .or(Some(bytes.len()));
            }
            None
        }
        TemplateFlavor::GoTpl => {
            if !rest.starts_with(b"{{") {
                return None;
            }
            let mut j = start + 2;
            if j < bytes.len() && bytes[j] == b'-' {
                j += 1;
            }
            while j < bytes.len() && matches!(bytes[j], b' ' | b'\t') {
                j += 1;
            }
            if bytes[j..].starts_with(b"/*") {
                return find_gotmpl_comment_end(bytes, j + 2).or(Some(bytes.len()));
            }
            find_delim_close(bytes, start + 2, b"}}")
                .map(|pos| pos + 2)
                .or(Some(bytes.len()))
        }
    }
}

/// If a template tag or comment begins at `text[start..]`, emit its semantic
/// tokens and return the byte offset immediately after the span.
pub(super) fn try_emit_template_span<'a>(
    text: &'a str,
    start: usize,
    flavor: TemplateFlavor,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) -> Option<usize> {
    let bytes = text.as_bytes();
    let rest = &bytes[start..];

    match flavor {
        TemplateFlavor::Jinja => {
            if rest.starts_with(b"{#") {
                let end = text[start + 2..]
                    .find("#}")
                    .map_or(bytes.len(), |rel| start + 2 + rel + 2);
                emit(&text[start..end], TokenColor::Comment, f);
                return Some(end);
            }
            if rest.starts_with(b"{%") || rest.starts_with(b"{{") {
                let is_stmt = rest[1] == b'%';
                let close = if is_stmt { b"%}" } else { b"}}" };
                let mut open_len = 2usize;
                if start + 2 < bytes.len() && matches!(bytes[start + 2], b'-' | b'+') {
                    open_len = 3;
                }
                emit(&text[start..start + open_len], TokenColor::Punctuation, f);
                let body_start = start + open_len;
                if let Some(close_pos) = find_delim_close(bytes, body_start, close) {
                    let mut body_end = close_pos;
                    if body_end > body_start && matches!(bytes[body_end - 1], b'-' | b'+') {
                        body_end -= 1;
                    }
                    emit_jinja_body(&text[body_start..body_end], f);
                    emit(&text[body_end..close_pos + 2], TokenColor::Punctuation, f);
                    return Some(close_pos + 2);
                }
                emit_jinja_body(&text[body_start..], f);
                return Some(bytes.len());
            }
            None
        }
        TemplateFlavor::Hbs => {
            if rest.starts_with(b"{{!--") {
                let end = text[start + 5..]
                    .find("--}}")
                    .map_or(bytes.len(), |rel| start + 5 + rel + 4);
                emit(&text[start..end], TokenColor::Comment, f);
                return Some(end);
            }
            if rest.starts_with(b"{{!") {
                let end = text[start + 3..]
                    .find("}}")
                    .map_or(bytes.len(), |rel| start + 3 + rel + 2);
                emit(&text[start..end], TokenColor::Comment, f);
                return Some(end);
            }
            let (base_open, close) = if rest.starts_with(b"{{{") {
                (3usize, b"}}}" as &[u8])
            } else if rest.starts_with(b"{{") {
                (2usize, b"}}" as &[u8])
            } else {
                return None;
            };
            let mut open_len = base_open;
            if start + open_len < bytes.len() && bytes[start + open_len] == b'~' {
                open_len += 1;
            }
            emit(&text[start..start + open_len], TokenColor::Punctuation, f);
            let body_start = start + open_len;
            if let Some(close_pos) = find_delim_close(bytes, body_start, close) {
                let mut body_end = close_pos;
                if body_end > body_start && bytes[body_end - 1] == b'~' {
                    body_end -= 1;
                }
                emit_hbs_body(&text[body_start..body_end], f);
                emit(
                    &text[body_end..close_pos + close.len()],
                    TokenColor::Punctuation,
                    f,
                );
                return Some(close_pos + close.len());
            }
            emit_hbs_body(&text[body_start..], f);
            Some(bytes.len())
        }
        TemplateFlavor::GoTpl => {
            if !rest.starts_with(b"{{") {
                return None;
            }
            let mut j = start + 2;
            if j < bytes.len() && bytes[j] == b'-' {
                j += 1;
            }
            let open_end = j;
            while j < bytes.len() && matches!(bytes[j], b' ' | b'\t') {
                j += 1;
            }
            if bytes[j..].starts_with(b"/*") {
                let end = find_gotmpl_comment_end(bytes, j + 2).unwrap_or(bytes.len());
                emit(&text[start..end], TokenColor::Comment, f);
                return Some(end);
            }
            emit(&text[start..open_end], TokenColor::Punctuation, f);
            let body_start = open_end;
            if let Some(close_pos) = find_delim_close(bytes, body_start, b"}}") {
                let mut body_end = close_pos;
                if body_end > body_start && bytes[body_end - 1] == b'-' {
                    body_end -= 1;
                }
                emit_gotmpl_body(&text[body_start..body_end], f);
                emit(&text[body_end..close_pos + 2], TokenColor::Punctuation, f);
                return Some(close_pos + 2);
            }
            emit_gotmpl_body(&text[body_start..], f);
            Some(bytes.len())
        }
    }
}

fn emit_jinja_body<'a>(text: &'a str, f: &mut dyn FnMut(ClassifiedToken<'a>)) {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut after_pipe = false;
    let mut expect_macro_name = false;

    while i < n {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            let s = i;
            while i < n && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            emit(&text[s..i], TokenColor::Default, f);
            continue;
        }
        if b == b'\'' || b == b'"' {
            let end = scan_quoted(bytes, i, b);
            emit(&text[i..end], TokenColor::String, f);
            i = end;
            after_pipe = false;
            expect_macro_name = false;
            continue;
        }
        if b.is_ascii_digit() {
            let end = scan_number(bytes, i);
            emit(&text[i..end], TokenColor::Number, f);
            i = end;
            after_pipe = false;
            expect_macro_name = false;
            continue;
        }
        if i + 2 <= n
            && matches!(
                &text[i..i + 2],
                "==" | "!=" | "<=" | ">=" | "//" | "**" | ".."
            )
        {
            emit(&text[i..i + 2], TokenColor::Operator, f);
            i += 2;
            after_pipe = false;
            expect_macro_name = false;
            continue;
        }
        if is_ident_start(b) {
            let s = i;
            i += 1;
            while i < n && is_ident_cont(bytes[i]) {
                i += 1;
            }
            let word = &text[s..i];
            let after_ws = text[i..].trim_start_matches([' ', '\t']);
            let color = if after_pipe || expect_macro_name {
                TokenColor::Function
            } else if JINJA_LITERALS.binary_search(&word).is_ok() {
                TokenColor::Literal
            } else if JINJA_KEYWORDS.binary_search(&word).is_ok() {
                TokenColor::Keyword
            } else if after_ws.starts_with('(') {
                TokenColor::Function
            } else {
                TokenColor::Default
            };
            emit(word, color, f);
            after_pipe = false;
            expect_macro_name = word == "macro";
            continue;
        }
        if matches!(
            b,
            b'+' | b'-' | b'*' | b'/' | b'%' | b'=' | b'<' | b'>' | b'~' | b'|'
        ) {
            emit(&text[i..i + 1], TokenColor::Operator, f);
            after_pipe = b == b'|';
            expect_macro_name = false;
            i += 1;
            continue;
        }
        if matches!(
            b,
            b'(' | b')' | b'[' | b']' | b'{' | b'}' | b',' | b':' | b'.' | b';'
        ) {
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            after_pipe = false;
            expect_macro_name = false;
            i += 1;
            continue;
        }
        let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
        emit(&text[i..i + ch_len], TokenColor::Default, f);
        after_pipe = false;
        expect_macro_name = false;
        i += ch_len;
    }
}

fn emit_hbs_body<'a>(text: &'a str, f: &mut dyn FnMut(ClassifiedToken<'a>)) {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut at_head = true;
    let mut after_partial = false;
    let mut after_open_paren = false;
    let mut in_block_params = false;

    while i < n {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            let s = i;
            while i < n && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            emit(&text[s..i], TokenColor::Default, f);
            continue;
        }
        if at_head && matches!(b, b'#' | b'/' | b'^' | b'>') {
            if matches!(b, b'#' | b'/') {
                let mut e = i + 1;
                while e < n && is_ident_cont(bytes[e]) {
                    e += 1;
                }
                let name = &text[i + 1..e];
                if e > i + 1 && HBS_BLOCK_KEYWORDS.binary_search(&name).is_ok() {
                    emit(&text[i..e], TokenColor::Keyword, f);
                    i = e;
                    at_head = false;
                    continue;
                }
                if e > i + 1 {
                    emit(&text[i..i + 1], TokenColor::Punctuation, f);
                    emit(name, TokenColor::Function, f);
                    i = e;
                    at_head = false;
                    continue;
                }
            }
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            after_partial = b == b'>';
            at_head = false;
            i += 1;
            continue;
        }
        if b == b'\'' || b == b'"' {
            let end = scan_quoted(bytes, i, b);
            emit(&text[i..end], TokenColor::String, f);
            i = end;
            at_head = false;
            after_partial = false;
            after_open_paren = false;
            continue;
        }
        if b == b'@' && i + 1 < n && is_ident_start(bytes[i + 1]) {
            let s = i;
            i += 2;
            while i < n && is_ident_cont(bytes[i]) {
                i += 1;
            }
            emit(&text[s..i], TokenColor::Attribute, f);
            at_head = false;
            after_partial = false;
            after_open_paren = false;
            continue;
        }
        if b.is_ascii_digit() || (b == b'-' && i + 1 < n && bytes[i + 1].is_ascii_digit()) {
            let start = i;
            if b == b'-' {
                i += 1;
            }
            let end = scan_number(bytes, i);
            emit(&text[start..end], TokenColor::Number, f);
            i = end;
            at_head = false;
            after_partial = false;
            after_open_paren = false;
            continue;
        }
        if b == b'=' {
            emit(&text[i..i + 1], TokenColor::Operator, f);
            i += 1;
            at_head = false;
            after_partial = false;
            after_open_paren = false;
            continue;
        }
        if b == b'|' {
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            in_block_params = !in_block_params;
            i += 1;
            continue;
        }
        if is_ident_start(b) {
            let s = i;
            i += 1;
            while i < n && (is_ident_cont(bytes[i]) || bytes[i] == b'-') {
                i += 1;
            }
            let word = &text[s..i];
            let after_ws = text[i..].trim_start_matches([' ', '\t']);
            let color = if after_partial || after_open_paren {
                TokenColor::Function
            } else if !in_block_params && after_ws.starts_with('=') {
                TokenColor::Attribute
            } else if matches!(word, "true" | "false" | "null" | "undefined") {
                TokenColor::Literal
            } else if matches!(word, "else" | "as" | "this") {
                TokenColor::Keyword
            } else {
                TokenColor::Default
            };
            emit(word, color, f);
            at_head = false;
            after_partial = false;
            after_open_paren = false;
            continue;
        }
        if matches!(b, b'(' | b')' | b'.' | b'/' | b'[' | b']') {
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            after_open_paren = b == b'(';
            at_head = false;
            i += 1;
            continue;
        }
        let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
        emit(&text[i..i + ch_len], TokenColor::Default, f);
        at_head = false;
        after_partial = false;
        after_open_paren = false;
        i += ch_len;
    }
}

fn emit_gotmpl_body<'a>(text: &'a str, f: &mut dyn FnMut(ClassifiedToken<'a>)) {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut after_pipe = false;
    let mut after_open_paren = false;

    while i < n {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            let s = i;
            while i < n && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            emit(&text[s..i], TokenColor::Default, f);
            continue;
        }
        if matches!(b, b'"' | b'`' | b'\'') {
            let end = scan_quoted(bytes, i, b);
            emit(&text[i..end], TokenColor::String, f);
            i = end;
            after_pipe = false;
            after_open_paren = false;
            continue;
        }
        if b == b'$' && i + 1 < n && is_ident_start(bytes[i + 1]) {
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            let s = i + 1;
            i += 2;
            while i < n && is_ident_cont(bytes[i]) {
                i += 1;
            }
            emit(&text[s..i], TokenColor::Default, f);
            after_pipe = false;
            after_open_paren = false;
            continue;
        }
        if b == b'.' && i + 1 < n && is_ident_start(bytes[i + 1]) {
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            let s = i + 1;
            i += 2;
            while i < n && is_ident_cont(bytes[i]) {
                i += 1;
            }
            emit(&text[s..i], TokenColor::Default, f);
            after_pipe = false;
            after_open_paren = false;
            continue;
        }
        if b.is_ascii_digit() || (b == b'-' && i + 1 < n && bytes[i + 1].is_ascii_digit()) {
            let start = i;
            if b == b'-' {
                i += 1;
            }
            let end = scan_number(bytes, i);
            emit(&text[start..end], TokenColor::Number, f);
            i = end;
            after_pipe = false;
            after_open_paren = false;
            continue;
        }
        if bytes[i..].starts_with(b":=") {
            emit(&text[i..i + 2], TokenColor::Operator, f);
            i += 2;
            after_pipe = false;
            after_open_paren = false;
            continue;
        }
        if matches!(b, b'=' | b'|') {
            emit(&text[i..i + 1], TokenColor::Operator, f);
            after_pipe = b == b'|';
            after_open_paren = false;
            i += 1;
            continue;
        }
        if is_ident_start(b) {
            let s = i;
            i += 1;
            while i < n && is_ident_cont(bytes[i]) {
                i += 1;
            }
            let word = &text[s..i];
            let color = if GOTMPL_LITERALS.binary_search(&word).is_ok() {
                TokenColor::Literal
            } else if GOTMPL_KEYWORDS.binary_search(&word).is_ok() {
                TokenColor::Keyword
            } else if after_pipe || after_open_paren || GOTMPL_BUILTINS.binary_search(&word).is_ok()
            {
                TokenColor::Function
            } else {
                TokenColor::Default
            };
            emit(word, color, f);
            after_pipe = false;
            after_open_paren = false;
            continue;
        }
        if matches!(b, b'(' | b')' | b',' | b'.' | b'$') {
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            after_open_paren = b == b'(';
            after_pipe = false;
            i += 1;
            continue;
        }
        let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
        emit(&text[i..i + ch_len], TokenColor::Default, f);
        after_pipe = false;
        after_open_paren = false;
        i += ch_len;
    }
}
