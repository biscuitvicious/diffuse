//! Per-line syntax classifier for HTML and XML (including SVG, Atom, Sitemap).
//!
//! Handles `<!-- ... -->` comments, `<![CDATA[...]]>` sections,
//! `<!DOCTYPE ...>`, `<?target ...?>` processing instructions, opening/closing/
//! self-closing tags (including multi-line tags), hyphenated/namespaced/boolean
//! attributes, quoted attribute values, and HTML/XML entities (`&mdash;`,
//! `&#x2014;`, `&#169;`).

use crate::{
    color::TokenColor,
    fence::{embedded_markup_lang, find_closing_markup_tag},
    profile::MarkupMultilineState,
    registry::lang_profile,
};

use super::{
    css::{for_each_css_inline_declarations, for_each_css_token},
    token::{ClassifiedToken, for_each_classified_token},
};

/// Sorted allowlist of standard HTML/SVG DOM event handler attributes whose
/// quoted values contain inline JavaScript.
const HTML_EVENT_HANDLERS: &[&str] = &[
    "onabort",
    "onblur",
    "onchange",
    "onclick",
    "oncontextmenu",
    "ondblclick",
    "onerror",
    "onfocus",
    "oninput",
    "oninvalid",
    "onkeydown",
    "onkeypress",
    "onkeyup",
    "onload",
    "onmousedown",
    "onmouseenter",
    "onmouseleave",
    "onmousemove",
    "onmouseout",
    "onmouseover",
    "onmouseup",
    "onreset",
    "onresize",
    "onscroll",
    "onselect",
    "onsubmit",
    "ontoggle",
    "onwheel",
];

fn is_html_event_handler_attr(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.len() < 6 || bytes.len() > 24 {
        return false;
    }
    let mut buf = [0u8; 24];
    for (dst, &src) in buf[..bytes.len()].iter_mut().zip(bytes) {
        *dst = src.to_ascii_lowercase();
    }
    let Ok(lower) = std::str::from_utf8(&buf[..bytes.len()]) else {
        return false;
    };
    HTML_EVENT_HANDLERS.binary_search(&lower).is_ok()
}

struct TagBodyEnd {
    next: usize,
    closed: bool,
    self_closed: bool,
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

fn emit_embedded_code<'a>(
    text: &'a str,
    lang: Option<&'static str>,
    mut f: &mut dyn FnMut(ClassifiedToken<'a>),
) {
    match lang {
        Some("css") => for_each_css_token(text, f),
        Some(name) => for_each_classified_token(text, lang_profile(name), &mut f),
        None => emit(text, TokenColor::Default, f),
    }
}

#[inline]
fn is_name_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'.')
}

/// Emit attributes and closing delimiters inside an open tag (`<tag ...>`,
/// `<?xml ...?>`, `<!DOCTYPE ...>`), returning the byte offset right after the
/// closing delimiter (or `text.len()` if the tag continues onto the next line).
fn emit_tag_body<'a>(
    text: &'a str,
    mut i: usize,
    is_doctype: bool,
    mut f: &mut dyn FnMut(ClassifiedToken<'a>),
) -> TagBodyEnd {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut last_attr: Option<&'a str> = None;
    let mut after_eq = false;

    while i < n {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            let ws_start = i;
            while i < n && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            emit(&text[ws_start..i], TokenColor::Default, f);
            continue;
        }
        if bytes[i..].starts_with(b"/>") || bytes[i..].starts_with(b"?>") {
            emit(&text[i..i + 2], TokenColor::Punctuation, f);
            return TagBodyEnd {
                next: i + 2,
                closed: true,
                self_closed: true,
            };
        }
        if b == b'>' {
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            return TagBodyEnd {
                next: i + 1,
                closed: true,
                self_closed: false,
            };
        }
        if b == b'=' {
            emit(&text[i..i + 1], TokenColor::Operator, f);
            after_eq = last_attr.is_some();
            i += 1;
            continue;
        }
        if b == b'"' || b == b'\'' {
            let q = b;
            let start = i;
            i += 1;
            while i < n && bytes[i] != q {
                i += 1;
            }
            let has_close = i < n;
            let inner = &text[start + 1..i];
            if has_close {
                i += 1;
            }
            if !is_doctype
                && after_eq
                && has_close
                && !inner.is_empty()
                && let Some(attr) = last_attr
            {
                if attr.eq_ignore_ascii_case("style") {
                    emit(&text[start..start + 1], TokenColor::String, f);
                    for_each_css_inline_declarations(inner, f);
                    emit(&text[i - 1..i], TokenColor::String, f);
                    last_attr = None;
                    after_eq = false;
                    continue;
                }
                if is_html_event_handler_attr(attr) {
                    emit(&text[start..start + 1], TokenColor::String, f);
                    for_each_classified_token(inner, lang_profile("js"), &mut f);
                    emit(&text[i - 1..i], TokenColor::String, f);
                    last_attr = None;
                    after_eq = false;
                    continue;
                }
            }
            emit(&text[start..i], TokenColor::String, f);
            last_attr = None;
            after_eq = false;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' || b == b':' {
            let start = i;
            i += 1;
            while i < n && is_name_byte(bytes[i]) {
                i += 1;
            }
            let name = &text[start..i];
            let color = if is_doctype {
                last_attr = None;
                after_eq = false;
                TokenColor::Type
            } else {
                last_attr = Some(name);
                after_eq = false;
                TokenColor::Attribute
            };
            emit(name, color, f);
            continue;
        }
        // Advance one UTF-8 character safely.
        let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
        emit(&text[i..i + ch_len], TokenColor::Punctuation, f);
        last_attr = None;
        after_eq = false;
        i += ch_len;
    }
    TagBodyEnd {
        next: n,
        closed: false,
        self_closed: false,
    }
}

fn match_entity_len(bytes: &[u8]) -> Option<usize> {
    if bytes.first() != Some(&b'&') {
        return None;
    }
    let max = bytes.len().min(32);
    if bytes.get(1) == Some(&b'#') {
        let (start, is_hex) = if matches!(bytes.get(2), Some(b'x' | b'X')) {
            (3, true)
        } else {
            (2, false)
        };
        let mut i = start;
        while i < max {
            let b = bytes[i];
            if b == b';' {
                return (i > start).then_some(i + 1);
            }
            let valid = if is_hex {
                b.is_ascii_hexdigit()
            } else {
                b.is_ascii_digit()
            };
            if !valid {
                return None;
            }
            i += 1;
        }
        return None;
    }
    let mut i = 1;
    while i < max {
        let b = bytes[i];
        if b == b';' {
            return (i > 1).then_some(i + 1);
        }
        if !b.is_ascii_alphanumeric() {
            return None;
        }
        i += 1;
    }
    None
}

/// Stream semantic tokens for a single HTML or XML line given incoming
/// multi-line markup state.
pub(super) fn for_each_markup_token<'a>(
    text: &'a str,
    state: MarkupMultilineState,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;

    match state {
        MarkupMultilineState::Comment => {
            if let Some(rel) = text.find("-->") {
                let end = rel + 3;
                emit(&text[..end], TokenColor::Comment, f);
                i = end;
            } else {
                emit(text, TokenColor::Comment, f);
                return;
            }
        }
        MarkupMultilineState::Cdata => {
            if let Some(rel) = text.find("]]>") {
                emit(&text[..rel], TokenColor::String, f);
                emit(&text[rel..rel + 3], TokenColor::Punctuation, f);
                i = rel + 3;
            } else {
                emit(text, TokenColor::String, f);
                return;
            }
        }
        MarkupMultilineState::Tag => {
            i = emit_tag_body(text, 0, false, f).next;
        }
        MarkupMultilineState::None => {}
    }

    let mut plain_start = i;
    while i < n {
        if bytes[i..].starts_with(b"<!--") {
            emit(&text[plain_start..i], TokenColor::Default, f);
            let end = text[i + 4..].find("-->").map_or(n, |rel| i + 4 + rel + 3);
            emit(&text[i..end], TokenColor::Comment, f);
            i = end;
            plain_start = i;
            continue;
        }
        if bytes[i..].starts_with(b"<![CDATA[") {
            emit(&text[plain_start..i], TokenColor::Default, f);
            emit(&text[i..i + 3], TokenColor::Punctuation, f);
            emit(&text[i + 3..i + 8], TokenColor::Keyword, f);
            emit(&text[i + 8..i + 9], TokenColor::Punctuation, f);
            let body_start = i + 9;
            if let Some(rel) = text[body_start..].find("]]>") {
                let body_end = body_start + rel;
                emit(&text[body_start..body_end], TokenColor::String, f);
                emit(&text[body_end..body_end + 3], TokenColor::Punctuation, f);
                i = body_end + 3;
            } else {
                emit(&text[body_start..], TokenColor::String, f);
                return;
            }
            plain_start = i;
            continue;
        }
        if bytes[i..].starts_with(b"<?") {
            emit(&text[plain_start..i], TokenColor::Default, f);
            emit(&text[i..i + 2], TokenColor::Punctuation, f);
            i += 2;
            let name_start = i;
            while i < n && is_name_byte(bytes[i]) {
                i += 1;
            }
            emit(&text[name_start..i], TokenColor::Keyword, f);
            i = emit_tag_body(text, i, false, f).next;
            plain_start = i;
            continue;
        }
        if bytes[i..].starts_with(b"<!") {
            emit(&text[plain_start..i], TokenColor::Default, f);
            emit(&text[i..i + 2], TokenColor::Punctuation, f);
            i += 2;
            let name_start = i;
            while i < n && is_name_byte(bytes[i]) {
                i += 1;
            }
            let name = &text[name_start..i];
            emit(name, TokenColor::Keyword, f);
            let is_doctype = name.eq_ignore_ascii_case("DOCTYPE");
            i = emit_tag_body(text, i, is_doctype, f).next;
            plain_start = i;
            continue;
        }
        if bytes[i..].starts_with(b"</")
            && bytes.get(i + 2).is_some_and(|b| b.is_ascii_alphabetic())
        {
            emit(&text[plain_start..i], TokenColor::Default, f);
            emit(&text[i..i + 2], TokenColor::Punctuation, f);
            i += 2;
            let name_start = i;
            while i < n && is_name_byte(bytes[i]) {
                i += 1;
            }
            emit(&text[name_start..i], TokenColor::Keyword, f);
            i = emit_tag_body(text, i, false, f).next;
            plain_start = i;
            continue;
        }
        if bytes[i] == b'<'
            && bytes
                .get(i + 1)
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        {
            emit(&text[plain_start..i], TokenColor::Default, f);
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            i += 1;
            let name_start = i;
            while i < n && is_name_byte(bytes[i]) {
                i += 1;
            }
            let tag_name = &text[name_start..i];
            emit(tag_name, TokenColor::Keyword, f);
            let attrs_start = i;
            let end = emit_tag_body(text, i, false, f);
            i = end.next;
            plain_start = i;
            if end.closed
                && !end.self_closed
                && let Some(lang_opt) =
                    embedded_markup_lang(tag_name, &text[attrs_start..end.next - 1])
            {
                if let Some((rel, _)) = find_closing_markup_tag(&text[i..], tag_name) {
                    emit_embedded_code(&text[i..i + rel], lang_opt, f);
                    i += rel;
                    plain_start = i;
                } else if !text[i..].trim().is_empty() {
                    emit_embedded_code(&text[i..], lang_opt, f);
                    return;
                }
            }
            continue;
        }
        if bytes[i] == b'&'
            && let Some(ent_len) = match_entity_len(&bytes[i..])
        {
            emit(&text[plain_start..i], TokenColor::Default, f);
            emit(&text[i..i + ent_len], TokenColor::Literal, f);
            i += ent_len;
            plain_start = i;
            continue;
        }
        i += text[i..].chars().next().map_or(1, char::len_utf8);
    }

    emit(&text[plain_start..], TokenColor::Default, f);
}
