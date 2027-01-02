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
    php::{for_each_php_token, match_php_open_tag},
    template::{
        TemplateFlavor, find_multiline_template_comment_end, find_template_span_end,
        try_emit_template_span,
    },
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
        Some(name @ ("css" | "scss" | "less")) => for_each_css_token(text, name, f),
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
#[derive(Clone, Copy, PartialEq, Eq)]
enum MarkupFlavor {
    Standard,
    Vue,
    Svelte,
    Astro,
    Php,
    Jinja,
    Hbs,
    GoTpl,
}

impl MarkupFlavor {
    fn from_profile(name: &str) -> Self {
        match name {
            "vue" => Self::Vue,
            "svelte" => Self::Svelte,
            "astro" => Self::Astro,
            "php" => Self::Php,
            "jinja" => Self::Jinja,
            "hbs" => Self::Hbs,
            "gotmpl" => Self::GoTpl,
            _ => Self::Standard,
        }
    }

    fn template_flavor(self) -> Option<TemplateFlavor> {
        match self {
            Self::Jinja => Some(TemplateFlavor::Jinja),
            Self::Hbs => Some(TemplateFlavor::Hbs),
            Self::GoTpl => Some(TemplateFlavor::GoTpl),
            _ => None,
        }
    }
}

/// Find the byte offset of closing `?>` starting at `start`, skipping PHP
/// quoted strings and `/* ... */` block comments (line comments `//`/`#` end at `?>`).
fn find_php_close_offset(text: &str, mut i: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let n = bytes.len();
    while i < n {
        let b = bytes[i];
        if bytes[i..].starts_with(b"?>") {
            return Some(i);
        }
        if bytes[i..].starts_with(b"//") || (b == b'#' && bytes.get(i + 1) != Some(&b'[')) {
            return text[i..].find("?>").map(|rel| i + rel);
        }
        if bytes[i..].starts_with(b"/*") {
            if let Some(rel) = text[i + 2..].find("*/") {
                i += 2 + rel + 2;
                continue;
            }
            return None;
        }
        if b == b'\'' || b == b'"' {
            let q = b;
            i += 1;
            while i < n {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(n);
                    continue;
                }
                if bytes[i] == q {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        i += 1;
    }
    None
}

/// Emit an inline `<?php ... ?>` or `<?= ... ?>` span starting at `start`,
/// returning the byte offset immediately after `?>` (or `text.len()`).
fn emit_inline_php_span<'a>(
    text: &'a str,
    start: usize,
    tag_len: usize,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) -> usize {
    emit(&text[start..start + tag_len], TokenColor::Punctuation, f);
    let body_start = start + tag_len;
    let Some(php_prof) = lang_profile("php_code") else {
        emit(&text[body_start..], TokenColor::Default, f);
        return text.len();
    };
    if let Some(close_pos) = find_php_close_offset(text, body_start) {
        if close_pos > body_start {
            for_each_php_token(&text[body_start..close_pos], php_prof, f);
        }
        emit(&text[close_pos..close_pos + 2], TokenColor::Punctuation, f);
        close_pos + 2
    } else {
        if body_start < text.len() {
            for_each_php_token(&text[body_start..], php_prof, f);
        }
        text.len()
    }
}

fn is_vue_js_directive(name: &str) -> bool {
    if name.starts_with('@') || name.starts_with(':') {
        return name.len() > 1;
    }
    name.starts_with("v-on:")
        || name.starts_with("v-bind:")
        || name.starts_with("v-model:")
        || matches!(
            name,
            "v-if" | "v-else-if" | "v-show" | "v-for" | "v-model" | "v-text" | "v-html"
        )
}

const SVELTE_BLOCK_KEYWORDS: &[&str] = &[
    "await", "catch", "const", "debug", "each", "else", "html", "if", "key", "render", "snippet",
    "then",
];

/// Find the byte index of the matching `}` for an opening `{` at `open_idx`,
/// tracking nested braces and quoted strings (`"`, `'`, `` ` ``).
fn find_balanced_brace(text: &str, open_idx: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = open_idx + 1;
    let mut depth = 1usize;
    let mut in_quote: Option<u8> = None;

    while i < n {
        let b = bytes[i];
        if let Some(q) = in_quote {
            if b == b'\\' {
                i = (i + 2).min(n);
                continue;
            }
            if b == q {
                in_quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' | b'`' => {
                in_quote = Some(b);
                i += 1;
            }
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
                i += 1;
            }
            _ => {
                i += 1;
            }
        }
    }
    None
}

fn emit_svelte_brace_inner<'a>(inner: &'a str, mut f: &mut dyn FnMut(ClassifiedToken<'a>)) {
    let bytes = inner.as_bytes();
    if let Some(&sigil) = bytes.first()
        && matches!(sigil, b'#' | b':' | b'/' | b'@')
    {
        let mut end = 1usize;
        while end < bytes.len() && bytes[end].is_ascii_alphabetic() {
            end += 1;
        }
        let kw = &inner[1..end];
        if SVELTE_BLOCK_KEYWORDS.binary_search(&kw).is_ok() {
            emit(&inner[..end], TokenColor::Keyword, f);
            let mut rest = &inner[end..];
            if sigil == b':' && kw == "else" {
                let ws_len = rest.bytes().take_while(u8::is_ascii_whitespace).count();
                let after_ws = &rest[ws_len..];
                if after_ws.starts_with("if")
                    && after_ws
                        .as_bytes()
                        .get(2)
                        .is_none_or(|b| !b.is_ascii_alphanumeric())
                {
                    emit(&rest[..ws_len], TokenColor::Default, f);
                    emit(&after_ws[..2], TokenColor::Keyword, f);
                    rest = &after_ws[2..];
                }
            }
            if !rest.is_empty() {
                for_each_classified_token(rest, lang_profile("ts"), &mut f);
            }
            return;
        }
    }
    for_each_classified_token(inner, lang_profile("ts"), &mut f);
}

/// closing delimiter (or `text.len()` if the tag continues onto the next line).
fn emit_tag_body<'a>(
    text: &'a str,
    mut i: usize,
    is_doctype: bool,
    flavor: MarkupFlavor,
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
        if flavor == MarkupFlavor::Php
            && b == b'<'
            && let Some(tag_len) = match_php_open_tag(&bytes[i..])
        {
            last_attr = None;
            after_eq = false;
            i = emit_inline_php_span(text, i, tag_len, f);
            continue;
        }
        if let Some(tf) = flavor.template_flavor()
            && b == b'{'
            && let Some(next) = try_emit_template_span(text, i, tf, f)
        {
            last_attr = None;
            after_eq = false;
            i = next;
            continue;
        }
        if matches!(flavor, MarkupFlavor::Svelte | MarkupFlavor::Astro)
            && b == b'{'
            && let Some(close) = find_balanced_brace(text, i)
        {
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            let inner = &text[i + 1..close];
            if !inner.is_empty() {
                for_each_classified_token(inner, lang_profile("ts"), &mut f);
            }
            emit(&text[close..close + 1], TokenColor::Punctuation, f);
            last_attr = None;
            after_eq = false;
            i = close + 1;
            continue;
        }
        if b == b'"' || b == b'\'' {
            let q = b;
            let start = i;
            i += 1;
            let mut has_php = false;
            let mut has_template = false;
            let tpl_flavor = flavor.template_flavor();
            while i < n && bytes[i] != q {
                if flavor == MarkupFlavor::Php
                    && bytes[i] == b'<'
                    && let Some(tag_len) = match_php_open_tag(&bytes[i..])
                {
                    has_php = true;
                    if let Some(close_pos) = find_php_close_offset(text, i + tag_len) {
                        i = close_pos + 2;
                        continue;
                    }
                    i = n;
                    break;
                }
                if let Some(tf) = tpl_flavor
                    && bytes[i] == b'{'
                    && let Some(end) = find_template_span_end(text, i, tf)
                {
                    has_template = true;
                    i = end;
                    continue;
                }
                i += 1;
            }
            let has_close = i < n;
            let inner = &text[start + 1..i];
            if has_close {
                i += 1;
            }
            if has_template && let Some(tf) = tpl_flavor {
                emit(&text[start..start + 1], TokenColor::String, f);
                let mut pos = 0usize;
                let inner_bytes = inner.as_bytes();
                while pos < inner_bytes.len() {
                    if inner_bytes[pos] == b'{'
                        && let Some(next) = try_emit_template_span(inner, pos, tf, f)
                    {
                        pos = next;
                        continue;
                    }
                    if inner_bytes[pos] != b'{' {
                        let start_plain = pos;
                        while pos < inner_bytes.len() && inner_bytes[pos] != b'{' {
                            pos += inner[pos..].chars().next().map_or(1, char::len_utf8);
                        }
                        emit(&inner[start_plain..pos], TokenColor::String, f);
                    } else {
                        let ch_len = inner[pos..].chars().next().map_or(1, char::len_utf8);
                        emit(&inner[pos..pos + ch_len], TokenColor::String, f);
                        pos += ch_len;
                    }
                }
                if has_close {
                    emit(&text[i - 1..i], TokenColor::String, f);
                }
                last_attr = None;
                after_eq = false;
                continue;
            }
            if has_php {
                emit(&text[start..start + 1], TokenColor::String, f);
                let mut pos = 0usize;
                let inner_bytes = inner.as_bytes();
                let mut seg_start = 0usize;
                while pos < inner_bytes.len() {
                    if inner_bytes[pos] == b'<'
                        && let Some(tag_len) = match_php_open_tag(&inner_bytes[pos..])
                    {
                        emit(&inner[seg_start..pos], TokenColor::String, f);
                        pos = emit_inline_php_span(inner, pos, tag_len, f);
                        seg_start = pos;
                        continue;
                    }
                    pos += 1;
                }
                emit(&inner[seg_start..], TokenColor::String, f);
                if has_close {
                    emit(&text[i - 1..i], TokenColor::String, f);
                }
                last_attr = None;
                after_eq = false;
                continue;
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
                if is_html_event_handler_attr(attr)
                    || (flavor == MarkupFlavor::Vue && is_vue_js_directive(attr))
                {
                    let lang = if flavor == MarkupFlavor::Vue {
                        "ts"
                    } else {
                        "js"
                    };
                    emit(&text[start..start + 1], TokenColor::String, f);
                    for_each_classified_token(inner, lang_profile(lang), &mut f);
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
        if b.is_ascii_alphabetic()
            || b == b'_'
            || b == b':'
            || (flavor == MarkupFlavor::Vue
                && matches!(b, b'@' | b'#')
                && bytes
                    .get(i + 1)
                    .is_some_and(|nb| nb.is_ascii_alphabetic() || *nb == b'_'))
        {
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

/// Stream semantic tokens for a single HTML, XML, or SFC line given incoming
/// multi-line markup state.
pub(super) fn for_each_markup_token<'a>(
    text: &'a str,
    profile_name: &str,
    state: MarkupMultilineState,
    mut f: &mut dyn FnMut(ClassifiedToken<'a>),
) {
    let flavor = MarkupFlavor::from_profile(profile_name);
    if flavor == MarkupFlavor::Php && state == MarkupMultilineState::None && text.starts_with("#!")
    {
        emit(text, TokenColor::Comment, f);
        return;
    }
    if flavor == MarkupFlavor::Astro && state == MarkupMultilineState::None && text.trim() == "---"
    {
        let trimmed_start = text.len() - text.trim_start().len();
        let trimmed_end = trimmed_start + 3;
        emit(&text[..trimmed_start], TokenColor::Default, f);
        emit(
            &text[trimmed_start..trimmed_end],
            TokenColor::FenceBorder,
            f,
        );
        emit(&text[trimmed_end..], TokenColor::Default, f);
        return;
    }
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
        MarkupMultilineState::JinjaComment
        | MarkupMultilineState::HbsBlockComment
        | MarkupMultilineState::HbsComment
        | MarkupMultilineState::GoTplComment => {
            if let Some(end) = find_multiline_template_comment_end(text, state) {
                emit(&text[..end], TokenColor::Comment, f);
                i = end;
            } else {
                emit(text, TokenColor::Comment, f);
                return;
            }
        }
        MarkupMultilineState::Tag => {
            i = emit_tag_body(text, 0, false, flavor, f).next;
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
        if flavor == MarkupFlavor::Php
            && bytes[i] == b'<'
            && let Some(tag_len) = match_php_open_tag(&bytes[i..])
        {
            emit(&text[plain_start..i], TokenColor::Default, f);
            i = emit_inline_php_span(text, i, tag_len, f);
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
            i = emit_tag_body(text, i, false, flavor, f).next;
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
            i = emit_tag_body(text, i, is_doctype, flavor, f).next;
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
            i = emit_tag_body(text, i, false, flavor, f).next;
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
            let end = emit_tag_body(text, i, false, flavor, f);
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
        if let Some(tf) = flavor.template_flavor()
            && bytes[i] == b'{'
            && find_template_span_end(text, i, tf).is_some()
        {
            emit(&text[plain_start..i], TokenColor::Default, f);
            plain_start = i;
            if let Some(next) = try_emit_template_span(text, i, tf, f) {
                i = next;
                plain_start = i;
                continue;
            }
        }
        if flavor == MarkupFlavor::Vue
            && bytes[i..].starts_with(b"{{")
            && let Some(rel) = text[i + 2..].find("}}")
        {
            emit(&text[plain_start..i], TokenColor::Default, f);
            emit(&text[i..i + 2], TokenColor::Punctuation, f);
            let inner = &text[i + 2..i + 2 + rel];
            if !inner.is_empty() {
                for_each_classified_token(inner, lang_profile("ts"), &mut f);
            }
            let end = i + 2 + rel + 2;
            emit(&text[i + 2 + rel..end], TokenColor::Punctuation, f);
            i = end;
            plain_start = i;
            continue;
        }
        if matches!(flavor, MarkupFlavor::Svelte | MarkupFlavor::Astro)
            && bytes[i] == b'{'
            && let Some(close) = find_balanced_brace(text, i)
        {
            emit(&text[plain_start..i], TokenColor::Default, f);
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            let inner = &text[i + 1..close];
            if !inner.is_empty() {
                if flavor == MarkupFlavor::Svelte {
                    emit_svelte_brace_inner(inner, f);
                } else {
                    for_each_classified_token(inner, lang_profile("ts"), &mut f);
                }
            }
            emit(&text[close..close + 1], TokenColor::Punctuation, f);
            i = close + 1;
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
