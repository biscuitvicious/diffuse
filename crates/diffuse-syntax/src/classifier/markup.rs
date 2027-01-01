//! Per-line syntax classifier for HTML and XML (including SVG, Atom, Sitemap).
//!
//! Handles `<!-- ... -->` comments, `<![CDATA[...]]>` sections,
//! `<!DOCTYPE ...>`, `<?target ...?>` processing instructions, opening/closing/
//! self-closing tags (including multi-line tags), hyphenated/namespaced/boolean
//! attributes, quoted attribute values, and HTML/XML entities (`&mdash;`,
//! `&#x2014;`, `&#169;`).

use crate::{color::TokenColor, profile::MarkupMultilineState};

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
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) -> usize {
    let bytes = text.as_bytes();
    let n = bytes.len();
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
            return i + 2;
        }
        if b == b'>' {
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            return i + 1;
        }
        if b == b'=' {
            emit(&text[i..i + 1], TokenColor::Operator, f);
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
            if i < n {
                i += 1;
            }
            emit(&text[start..i], TokenColor::String, f);
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' || b == b':' {
            let start = i;
            i += 1;
            while i < n && is_name_byte(bytes[i]) {
                i += 1;
            }
            let color = if is_doctype {
                TokenColor::Type
            } else {
                TokenColor::Attribute
            };
            emit(&text[start..i], color, f);
            continue;
        }
        // Advance one UTF-8 character safely.
        let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
        emit(&text[i..i + ch_len], TokenColor::Punctuation, f);
        i += ch_len;
    }
    n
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
            i = emit_tag_body(text, 0, false, f);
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
            i = emit_tag_body(text, i, false, f);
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
            i = emit_tag_body(text, i, is_doctype, f);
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
            i = emit_tag_body(text, i, false, f);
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
            emit(&text[name_start..i], TokenColor::Keyword, f);
            i = emit_tag_body(text, i, false, f);
            plain_start = i;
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
