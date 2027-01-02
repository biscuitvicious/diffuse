//! Multi-line JSX / TSX markup classifier layered over the JS/TS token classifier.
//!
//! Tracks a compact [`JsxMultilineState`] stack across lines so multi-line
//! opening tags, nested `{...}` prop expressions, JSX child prose, HTML
//! entities, and multi-line JSX comments (`{/* ... */}`) highlight consistently
//! while disambiguating JSX elements (including generic `<DataTable<Station>`)
//! from TypeScript generics and relational comparisons.

use crate::{
    color::TokenColor,
    profile::{
        BlockCommentState, JsxFrame, JsxMultilineState, LangProfile, MarkupMultilineState,
        PerlMultilineState,
        comment::{LineCommentState, is_doc_block_opener},
    },
    registry::scanner::{find_js_template_expr_end_bytes, scan_js_template_bytes},
};

use super::token::{ClassifiedToken, HeaderHint, for_each_code_token};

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
    b.is_ascii_alphabetic() || matches!(b, b'_' | b'$')
}

#[inline]
fn is_ident_cont(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$')
}

#[inline]
fn is_jsx_attr_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':' | b'$')
}

#[inline]
fn allows_jsx_or_regex_after_ident(word: &str) -> bool {
    matches!(
        word,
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
fn allows_jsx_after_punct(bytes: &[u8], i: usize) -> bool {
    match bytes[i] {
        b'(' | b'[' | b'{' | b',' | b';' | b':' | b'?' | b'=' | b'&' | b'|' | b'!' | b'^'
        | b'+' | b'-' | b'*' | b'%' => true,
        b'>' => i > 0 && bytes[i - 1] == b'=',
        _ => false,
    }
}

#[inline]
fn allows_regex_after_punct(bytes: &[u8], i: usize) -> bool {
    let b = bytes[i];
    match b {
        b'(' | b'[' | b'{' | b',' | b';' | b':' | b'?' | b'=' | b'&' | b'|' | b'^' | b'<'
        | b'>' | b'*' | b'/' | b'%' => true,
        b'!' => !(i == 1 && bytes[0] == b'#'),
        b'+' | b'-' => !(i > 0 && bytes[i - 1] == b),
        _ => false,
    }
}

fn skip_quoted(bytes: &[u8], i: usize, quote: u8) -> usize {
    let n = bytes.len();
    let mut j = i + 1;
    while j < n {
        let b = bytes[j];
        if b == b'\\' {
            j = (j + 2).min(n);
        } else if b == quote {
            return j + 1;
        } else {
            j += 1;
        }
    }
    n
}

fn try_scan_regex(bytes: &[u8], i: usize) -> Option<usize> {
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

fn scan_jsx_tag_name(bytes: &[u8], start: usize) -> Option<usize> {
    let n = bytes.len();
    if start >= n || !is_ident_start(bytes[start]) {
        return None;
    }
    let mut j = start + 1;
    while j < n && (is_ident_cont(bytes[j]) || bytes[j] == b'-' || bytes[j] == b':') {
        j += 1;
    }
    while j < n && bytes[j] == b'.' {
        if j + 1 >= n || !is_ident_start(bytes[j + 1]) {
            return None;
        }
        j += 2;
        while j < n && is_ident_cont(bytes[j]) {
            j += 1;
        }
    }
    Some(j)
}

/// Scan balanced `<...>` TypeScript type arguments directly after a JSX tag
/// name (e.g. `<DataTable<Station>` or `<Map<string, User[]>>`), returning the
/// byte offset right after the closing `>`.
fn scan_jsx_type_args(bytes: &[u8], start: usize) -> Option<usize> {
    let n = bytes.len();
    if start >= n || bytes[start] != b'<' || start + 1 >= n {
        return None;
    }
    let mut angle = 1usize;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut j = start + 1;
    while j < n {
        let b = bytes[j];
        match b {
            b'\n' | b'\r' => return None,
            b'"' | b'\'' => {
                j = skip_quoted(bytes, j, b);
                continue;
            }
            b';' if brace == 0 && paren == 0 && bracket == 0 => return None,
            b'(' => paren += 1,
            b')' => paren = paren.checked_sub(1)?,
            b'[' => bracket += 1,
            b']' => bracket = bracket.checked_sub(1)?,
            b'{' => brace += 1,
            b'}' => brace = brace.checked_sub(1)?,
            b'<' if paren == 0 && bracket == 0 && brace == 0 => angle += 1,
            b'>' if paren == 0 && bracket == 0 && brace == 0 => {
                // Skip `=>` inside function type parameters.
                if j > start && bytes[j - 1] == b'=' {
                    j += 1;
                    continue;
                }
                angle -= 1;
                if angle == 0 {
                    return Some(j + 1);
                }
            }
            b'&' if brace == 0 && paren == 0 && bytes.get(j + 1) == Some(&b'&') => return None,
            b'|' if brace == 0 && paren == 0 && bytes.get(j + 1) == Some(&b'|') => return None,
            b'=' if brace == 0 && paren == 0 && bytes.get(j + 1) == Some(&b'=') => return None,
            b'!' if brace == 0 && paren == 0 && bytes.get(j + 1) == Some(&b'=') => return None,
            _ => {}
        }
        j += 1;
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum JsxTagKind {
    Open,
    SelfClose,
    Close,
    OpenUnclosed,
}

struct ParsedJsxTag {
    kind: JsxTagKind,
    end: usize,
    type_args_end: Option<usize>,
    /// Unclosed `{` brace depth at EOL when `kind == OpenUnclosed` (e.g. `<div style={{`).
    unclosed_brace_depth: u8,
}

/// Validate whether `bytes[start..]` starts a JSX tag (fragment, closing tag,
/// self-closing tag, opening tag, generic opening tag, or multi-line opening
/// tag head), rejecting TypeScript arrow generics and relational expressions.
fn parse_jsx_tag(text: &str, start: usize, in_children: bool) -> Option<ParsedJsxTag> {
    let bytes = text.as_bytes();
    let n = bytes.len();
    if start >= n || bytes[start] != b'<' || start + 1 >= n {
        return None;
    }
    let mut j = start + 1;

    // Fragment opener `<>`.
    if bytes[j] == b'>' {
        return Some(ParsedJsxTag {
            kind: JsxTagKind::Open,
            end: j + 1,
            type_args_end: None,
            unclosed_brace_depth: 0,
        });
    }

    // Closing tag `</Tag>` or fragment closer `</>`.
    if bytes[j] == b'/' {
        j += 1;
        if j < n && bytes[j] == b'>' {
            return Some(ParsedJsxTag {
                kind: JsxTagKind::Close,
                end: j + 1,
                type_args_end: None,
                unclosed_brace_depth: 0,
            });
        }
        let name_end = scan_jsx_tag_name(bytes, j)?;
        j = name_end;
        while j < n && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if j < n && bytes[j] == b'>' {
            return Some(ParsedJsxTag {
                kind: JsxTagKind::Close,
                end: j + 1,
                type_args_end: None,
                unclosed_brace_depth: 0,
            });
        }
        return None;
    }

    let name_start = j;
    let name_end = scan_jsx_tag_name(bytes, name_start)?;
    let tag_name = &text[name_start..name_end];
    j = name_end;

    let mut type_args_end = None;
    if j < n
        && bytes[j] == b'<'
        && let Some(ta_end) = scan_jsx_type_args(bytes, j)
    {
        type_args_end = Some(ta_end);
        j = ta_end;
    }

    let mut attr_count = 0usize;

    loop {
        let had_ws = j < n && bytes[j].is_ascii_whitespace();
        while j < n && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if j >= n {
            // Accept multi-line opening tag head (e.g. `<button`, `<Button className="primary"`,
            // or `<DataTable<Station>`).
            return Some(ParsedJsxTag {
                kind: JsxTagKind::OpenUnclosed,
                end: n,
                type_args_end,
                unclosed_brace_depth: 0,
            });
        }
        if bytes[j] == b'>' {
            let end = j + 1;
            // Disambiguate TSX single-parameter arrow generic `<T>(x: T) => x`
            // (and `<T extends ...>` is rejected below).
            if !in_children
                && attr_count == 0
                && type_args_end.is_none()
                && !tag_name.contains('.')
                && tag_name.as_bytes()[0].is_ascii_uppercase()
                && bytes.get(end) == Some(&b'(')
                && !has_closing_tag(&text[end..], tag_name)
            {
                return None;
            }
            return Some(ParsedJsxTag {
                kind: JsxTagKind::Open,
                end,
                type_args_end,
                unclosed_brace_depth: 0,
            });
        }
        if bytes[j] == b'/' && j + 1 < n && bytes[j + 1] == b'>' {
            return Some(ParsedJsxTag {
                kind: JsxTagKind::SelfClose,
                end: j + 2,
                type_args_end,
                unclosed_brace_depth: 0,
            });
        }
        if !had_ws && attr_count == 0 {
            return None;
        }
        if bytes[j] == b'{' {
            if let Some(close) = find_js_template_expr_end_bytes(bytes, j) {
                j = close + 1;
                attr_count += 1;
                continue;
            }
            let depth = count_unclosed_braces(&bytes[j..]);
            return Some(ParsedJsxTag {
                kind: JsxTagKind::OpenUnclosed,
                end: n,
                type_args_end,
                unclosed_brace_depth: depth,
            });
        }
        if !is_ident_start(bytes[j]) {
            return None;
        }
        let attr_start = j;
        j += 1;
        while j < n && is_jsx_attr_char(bytes[j]) {
            j += 1;
        }
        let attr_name = &text[attr_start..j];
        let mut ws_after = j;
        while ws_after < n && bytes[ws_after].is_ascii_whitespace() {
            ws_after += 1;
        }
        if ws_after < n && bytes[ws_after] == b'=' {
            j = ws_after + 1;
            while j < n && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= n {
                return None;
            }
            if bytes[j] == b'"' || bytes[j] == b'\'' {
                j = skip_quoted(bytes, j, bytes[j]);
            } else if bytes[j] == b'{' {
                if let Some(close) = find_js_template_expr_end_bytes(bytes, j) {
                    j = close + 1;
                } else {
                    let depth = count_unclosed_braces(&bytes[j..]);
                    return Some(ParsedJsxTag {
                        kind: JsxTagKind::OpenUnclosed,
                        end: n,
                        type_args_end,
                        unclosed_brace_depth: depth,
                    });
                }
            } else {
                return None;
            }
        } else if attr_name == "extends" {
            // Reject TSX generic constraint `<T extends Foo>`.
            return None;
        } else {
            j = ws_after;
        }
        attr_count += 1;
    }
}

fn count_unclosed_braces(bytes: &[u8]) -> u8 {
    let mut depth = 0u8;
    let mut i = 0usize;
    let n = bytes.len();
    while i < n {
        match bytes[i] {
            b'"' | b'\'' => {
                i = skip_quoted(bytes, i, bytes[i]);
                continue;
            }
            b'`' => {
                i = scan_js_template_bytes(bytes, i).unwrap_or(i + 1);
                continue;
            }
            b'/' if i + 1 < n && bytes[i + 1] == b'/' => break,
            b'/' if i + 1 < n && bytes[i + 1] == b'*' => {
                let mut j = i + 2;
                while j + 1 < n && !(bytes[j] == b'*' && bytes[j + 1] == b'/') {
                    j += 1;
                }
                i = if j + 1 < n { j + 2 } else { n };
                continue;
            }
            b'{' => depth = depth.saturating_add(1),
            b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        i += 1;
    }
    depth.max(1)
}

fn has_closing_tag(text: &str, tag_name: &str) -> bool {
    let bytes = text.as_bytes();
    let tbytes = tag_name.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    while i + 2 + tbytes.len() < n {
        if bytes[i] == b'<' && bytes[i + 1] == b'/' && &bytes[i + 2..i + 2 + tbytes.len()] == tbytes
        {
            let mut j = i + 2 + tbytes.len();
            while j < n && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < n && bytes[j] == b'>' {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn scan_html_entity(bytes: &[u8], start: usize) -> Option<usize> {
    let n = bytes.len();
    if start + 2 >= n || bytes[start] != b'&' {
        return None;
    }
    let mut j = start + 1;
    if bytes[j] == b'#' {
        j += 1;
        if j < n && matches!(bytes[j], b'x' | b'X') {
            j += 1;
            let digits = j;
            while j < n && bytes[j].is_ascii_hexdigit() {
                j += 1;
            }
            if j == digits {
                return None;
            }
        } else {
            let digits = j;
            while j < n && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j == digits {
                return None;
            }
        }
    } else {
        while j < n && bytes[j].is_ascii_alphanumeric() {
            j += 1;
        }
        if j == start + 1 {
            return None;
        }
    }
    (j < n && bytes[j] == b';').then_some(j + 1)
}

struct EmitCtx<'a, 'b, 'c> {
    profile: &'b LangProfile,
    header_hint: HeaderHint<'b>,
    f: &'c mut dyn FnMut(ClassifiedToken<'a>),
}

/// Emit the attributes (or closing `>` / `/>`) inside a JSX opening tag body
/// starting at `i` up to `end`, updating `state` when an opening `{` prop runs
/// past EOL.
fn emit_jsx_tag_attrs<'a>(
    text: &'a str,
    mut i: usize,
    end: usize,
    ctx: &mut Option<EmitCtx<'a, '_, '_>>,
) -> Option<usize> {
    let bytes = text.as_bytes();
    while i < end {
        let ws_start = i;
        while i < end && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i > ws_start
            && let Some(c) = ctx.as_mut()
        {
            emit(&text[ws_start..i], TokenColor::Default, c.f);
        }
        if i >= end {
            break;
        }
        if bytes[i] == b'>' {
            if let Some(c) = ctx.as_mut() {
                emit(&text[i..i + 1], TokenColor::Punctuation, c.f);
            }
            return Some(i + 1);
        }
        if bytes[i] == b'/' && i + 1 < end && bytes[i + 1] == b'>' {
            if let Some(c) = ctx.as_mut() {
                emit(&text[i..i + 2], TokenColor::Punctuation, c.f);
            }
            return Some(i + 2);
        }
        if bytes[i] == b'{' {
            if let Some(close) = find_js_template_expr_end_bytes(bytes, i)
                && close < end
            {
                if let Some(c) = ctx.as_mut() {
                    emit(&text[i..i + 1], TokenColor::Punctuation, c.f);
                    for_each_jsx_token_with_state(
                        &text[i + 1..close],
                        c.profile,
                        c.header_hint,
                        JsxMultilineState::default(),
                        c.f,
                    );
                    emit(&text[close..close + 1], TokenColor::Punctuation, c.f);
                }
                i = close + 1;
                continue;
            }
            // Unclosed `{...` prop runs past EOL.
            if let Some(c) = ctx.as_mut() {
                emit(&text[i..i + 1], TokenColor::Punctuation, c.f);
            }
            return None;
        }
        if is_ident_start(bytes[i]) {
            let attr_start = i;
            i += 1;
            while i < end && is_jsx_attr_char(bytes[i]) {
                i += 1;
            }
            if let Some(c) = ctx.as_mut() {
                emit(&text[attr_start..i], TokenColor::Attribute, c.f);
            }
            let ws2 = i;
            while i < end && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i > ws2
                && let Some(c) = ctx.as_mut()
            {
                emit(&text[ws2..i], TokenColor::Default, c.f);
            }
            if i < end && bytes[i] == b'=' {
                if let Some(c) = ctx.as_mut() {
                    emit(&text[i..i + 1], TokenColor::Operator, c.f);
                }
                i += 1;
                let ws3 = i;
                while i < end && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i > ws3
                    && let Some(c) = ctx.as_mut()
                {
                    emit(&text[ws3..i], TokenColor::Default, c.f);
                }
                if i < end && (bytes[i] == b'"' || bytes[i] == b'\'') {
                    let s_end = skip_quoted(bytes, i, bytes[i]).min(end);
                    if let Some(c) = ctx.as_mut() {
                        emit(&text[i..s_end], TokenColor::String, c.f);
                    }
                    i = s_end;
                } else if i < end && bytes[i] == b'{' {
                    if let Some(close) = find_js_template_expr_end_bytes(bytes, i)
                        && close < end
                    {
                        if let Some(c) = ctx.as_mut() {
                            emit(&text[i..i + 1], TokenColor::Punctuation, c.f);
                            for_each_jsx_token_with_state(
                                &text[i + 1..close],
                                c.profile,
                                c.header_hint,
                                JsxMultilineState::default(),
                                c.f,
                            );
                            emit(&text[close..close + 1], TokenColor::Punctuation, c.f);
                        }
                        i = close + 1;
                    } else {
                        if let Some(c) = ctx.as_mut() {
                            emit(&text[i..i + 1], TokenColor::Punctuation, c.f);
                        }
                        return None;
                    }
                }
            }
            continue;
        }
        let ch_len = text[i..end].chars().next().map_or(1, char::len_utf8);
        if let Some(c) = ctx.as_mut() {
            emit(&text[i..i + ch_len], TokenColor::Default, c.f);
        }
        i += ch_len;
    }
    Some(end)
}

fn emit_jsx_tag<'a>(
    text: &'a str,
    start: usize,
    tag: &ParsedJsxTag,
    ctx: &mut Option<EmitCtx<'a, '_, '_>>,
) {
    let bytes = text.as_bytes();
    let end = tag.end;
    let mut i = start;

    if tag.kind == JsxTagKind::Close {
        if &bytes[i..end] == b"</>" {
            if let Some(c) = ctx.as_mut() {
                emit(&text[i..end], TokenColor::Punctuation, c.f);
            }
            return;
        }
        if let Some(c) = ctx.as_mut() {
            emit(&text[i..i + 2], TokenColor::Punctuation, c.f);
        }
        i += 2;
        if let Some(name_end) = scan_jsx_tag_name(bytes, i) {
            if let Some(c) = ctx.as_mut() {
                emit(&text[i..name_end], TokenColor::Keyword, c.f);
            }
            i = name_end;
        }
        let close_gt = end - 1;
        if close_gt > i
            && let Some(c) = ctx.as_mut()
        {
            emit(&text[i..close_gt], TokenColor::Default, c.f);
        }
        if let Some(c) = ctx.as_mut() {
            emit(&text[close_gt..end], TokenColor::Punctuation, c.f);
        }
        return;
    }

    if &bytes[i..end] == b"<>" {
        if let Some(c) = ctx.as_mut() {
            emit(&text[i..end], TokenColor::Punctuation, c.f);
        }
        return;
    }

    if let Some(c) = ctx.as_mut() {
        emit(&text[i..i + 1], TokenColor::Punctuation, c.f);
    }
    i += 1;
    if let Some(name_end) = scan_jsx_tag_name(bytes, i) {
        if let Some(c) = ctx.as_mut() {
            emit(&text[i..name_end], TokenColor::Keyword, c.f);
        }
        i = name_end;
    }

    if let Some(ta_end) = tag.type_args_end {
        if let Some(c) = ctx.as_mut() {
            emit(&text[i..i + 1], TokenColor::Punctuation, c.f);
            for_each_code_token(&text[i + 1..ta_end - 1], c.profile, c.header_hint, c.f);
            emit(&text[ta_end - 1..ta_end], TokenColor::Punctuation, c.f);
        }
        i = ta_end;
    }

    // For `OpenUnclosed` with an unclosed `{`, emit the tag prefix up to that `{`,
    // and let the caller's JS mode handle the remainder of the line.
    if tag.kind == JsxTagKind::OpenUnclosed && tag.unclosed_brace_depth > 0 {
        let _ = emit_jsx_tag_attrs(text, i, end, ctx);
        return;
    }

    let _ = emit_jsx_tag_attrs(text, i, end, ctx);
}

fn find_unclosed_brace_offset_in_tag(text: &str, start: usize, tag: &ParsedJsxTag) -> usize {
    let bytes = text.as_bytes();
    let mut i = start + 1;
    if let Some(name_end) = scan_jsx_tag_name(bytes, i) {
        i = name_end;
    }
    if let Some(ta_end) = tag.type_args_end {
        i = ta_end;
    }
    let end = tag.end;
    while i < end {
        while i < end && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= end {
            break;
        }
        if bytes[i] == b'{' {
            if let Some(close) = find_js_template_expr_end_bytes(bytes, i)
                && close < end
            {
                i = close + 1;
                continue;
            }
            return i;
        }
        if is_ident_start(bytes[i]) {
            i += 1;
            while i < end && is_jsx_attr_char(bytes[i]) {
                i += 1;
            }
            while i < end && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < end && bytes[i] == b'=' {
                i += 1;
                while i < end && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i < end && (bytes[i] == b'"' || bytes[i] == b'\'') {
                    i = skip_quoted(bytes, i, bytes[i]).min(end);
                } else if i < end && bytes[i] == b'{' {
                    if let Some(close) = find_js_template_expr_end_bytes(bytes, i)
                        && close < end
                    {
                        i = close + 1;
                    } else {
                        return i;
                    }
                }
            }
            continue;
        }
        i += 1;
    }
    end
}

fn scan_jsx_line_impl<'a>(
    text: &'a str,
    mut jsx: JsxMultilineState,
    mut block_depth: usize,
    mut is_doc: bool,
    mut ctx: Option<EmitCtx<'a, '_, '_>>,
) -> (JsxMultilineState, usize, bool, bool, bool, bool) {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut code_start = 0usize;
    let mut prev_allows_jsx = true;
    let mut allow_regex = true;
    let mut saw_comment = block_depth > 0;
    let mut has_code = false;
    let mut saw_unmatched_close = false;

    while i < n {
        // When tracking state across lines inside an active block comment:
        if block_depth > 0 {
            if bytes[i] == b'*' && i + 1 < n && bytes[i + 1] == b'/' {
                block_depth = 0;
                is_doc = false;
                i += 2;
                code_start = i;
                continue;
            }
            i += 1;
            continue;
        }

        match jsx.top() {
            Some(JsxFrame::Children(_)) => {
                let b = bytes[i];
                if b == b'{' {
                    if i > code_start
                        && let Some(c) = ctx.as_mut()
                    {
                        emit(&text[code_start..i], TokenColor::Default, c.f);
                    }
                    if let Some(close) = find_js_template_expr_end_bytes(bytes, i) {
                        has_code = true;
                        if let Some(c) = ctx.as_mut() {
                            emit(&text[i..i + 1], TokenColor::Punctuation, c.f);
                            for_each_jsx_token_with_state(
                                &text[i + 1..close],
                                c.profile,
                                c.header_hint,
                                JsxMultilineState::default(),
                                c.f,
                            );
                            emit(&text[close..close + 1], TokenColor::Punctuation, c.f);
                        }
                        i = close + 1;
                        code_start = i;
                        continue;
                    }
                    // Unclosed `{` opens a multi-line expression in JSX children (e.g. `{items.map(...` or `{/* ...`).
                    if let Some(c) = ctx.as_mut() {
                        emit(&text[i..i + 1], TokenColor::Punctuation, c.f);
                    }
                    jsx.push(JsxFrame::Expr(1));
                    prev_allows_jsx = true;
                    allow_regex = true;
                    i += 1;
                    code_start = i;
                    continue;
                }
                if b == b'<'
                    && let Some(tag) = parse_jsx_tag(text, i, true)
                {
                    has_code = true;
                    if i > code_start
                        && let Some(c) = ctx.as_mut()
                    {
                        emit(&text[code_start..i], TokenColor::Default, c.f);
                    }
                    if tag.kind == JsxTagKind::OpenUnclosed && tag.unclosed_brace_depth > 0 {
                        let open_idx = find_unclosed_brace_offset_in_tag(text, i, &tag);
                        emit_jsx_tag(text, i, &tag, &mut ctx);
                        jsx.push(JsxFrame::Tag(1));
                        prev_allows_jsx = true;
                        allow_regex = true;
                        i = open_idx + 1;
                        code_start = i;
                        continue;
                    }
                    emit_jsx_tag(text, i, &tag, &mut ctx);
                    match tag.kind {
                        JsxTagKind::Open => jsx.push_child(),
                        JsxTagKind::OpenUnclosed => jsx.push(JsxFrame::Tag(0)),
                        JsxTagKind::Close => {
                            jsx.pop_child();
                            if !jsx.in_children() {
                                prev_allows_jsx = false;
                                allow_regex = false;
                            }
                        }
                        JsxTagKind::SelfClose => {}
                    }
                    i = tag.end;
                    code_start = i;
                    continue;
                }
                if b == b'&'
                    && let Some(ent_end) = scan_html_entity(bytes, i)
                {
                    has_code = true;
                    if i > code_start
                        && let Some(c) = ctx.as_mut()
                    {
                        emit(&text[code_start..i], TokenColor::Default, c.f);
                    }
                    if let Some(c) = ctx.as_mut() {
                        emit(&text[i..ent_end], TokenColor::Literal, c.f);
                    }
                    i = ent_end;
                    code_start = i;
                    continue;
                }
                if !b.is_ascii_whitespace() {
                    has_code = true;
                }
                let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
                i += ch_len;
            }

            Some(JsxFrame::Tag(0)) => {
                let b = bytes[i];
                if b.is_ascii_whitespace() {
                    let ws_start = i;
                    while i < n && bytes[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    if let Some(c) = ctx.as_mut() {
                        emit(&text[ws_start..i], TokenColor::Default, c.f);
                    }
                    code_start = i;
                    continue;
                }
                if b == b'/' && i + 1 < n && bytes[i + 1] == b'/' {
                    saw_comment = true;
                    if let Some(c) = ctx.as_mut() {
                        emit(&text[i..], TokenColor::Comment, c.f);
                    }
                    code_start = n;
                    break;
                }
                if b == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
                    saw_comment = true;
                    let mut j = i + 2;
                    while j + 1 < n && !(bytes[j] == b'*' && bytes[j + 1] == b'/') {
                        j += 1;
                    }
                    if j + 1 < n {
                        if let Some(c) = ctx.as_mut() {
                            emit(&text[i..j + 2], TokenColor::Comment, c.f);
                        }
                        i = j + 2;
                        code_start = i;
                        continue;
                    }
                    block_depth = 1;
                    is_doc = is_doc_block_opener(bytes, i);
                    if let Some(c) = ctx.as_mut() {
                        emit(&text[i..], TokenColor::Comment, c.f);
                    }
                    code_start = n;
                    break;
                }
                if b == b'/' && i + 1 < n && bytes[i + 1] == b'>' {
                    has_code = true;
                    if let Some(c) = ctx.as_mut() {
                        emit(&text[i..i + 2], TokenColor::Punctuation, c.f);
                    }
                    jsx.pop();
                    prev_allows_jsx = false;
                    allow_regex = false;
                    i += 2;
                    code_start = i;
                    continue;
                }
                if b == b'>' {
                    has_code = true;
                    if let Some(c) = ctx.as_mut() {
                        emit(&text[i..i + 1], TokenColor::Punctuation, c.f);
                    }
                    jsx.pop();
                    jsx.push_child();
                    i += 1;
                    code_start = i;
                    continue;
                }
                if b == b'{' {
                    has_code = true;
                    if let Some(close) = find_js_template_expr_end_bytes(bytes, i) {
                        if let Some(c) = ctx.as_mut() {
                            emit(&text[i..i + 1], TokenColor::Punctuation, c.f);
                            for_each_jsx_token_with_state(
                                &text[i + 1..close],
                                c.profile,
                                c.header_hint,
                                JsxMultilineState::default(),
                                c.f,
                            );
                            emit(&text[close..close + 1], TokenColor::Punctuation, c.f);
                        }
                        i = close + 1;
                        code_start = i;
                        continue;
                    }
                    if let Some(c) = ctx.as_mut() {
                        emit(&text[i..i + 1], TokenColor::Punctuation, c.f);
                    }
                    if let Some(frame) = jsx.top_mut() {
                        *frame = JsxFrame::Tag(1);
                    }
                    prev_allows_jsx = true;
                    allow_regex = true;
                    i += 1;
                    code_start = i;
                    continue;
                }
                if is_ident_start(b) {
                    has_code = true;
                    let attr_start = i;
                    i += 1;
                    while i < n && is_jsx_attr_char(bytes[i]) {
                        i += 1;
                    }
                    if let Some(c) = ctx.as_mut() {
                        emit(&text[attr_start..i], TokenColor::Attribute, c.f);
                    }
                    let ws2 = i;
                    while i < n && bytes[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    if i > ws2
                        && let Some(c) = ctx.as_mut()
                    {
                        emit(&text[ws2..i], TokenColor::Default, c.f);
                    }
                    if i < n && bytes[i] == b'=' {
                        if let Some(c) = ctx.as_mut() {
                            emit(&text[i..i + 1], TokenColor::Operator, c.f);
                        }
                        i += 1;
                        let ws3 = i;
                        while i < n && bytes[i].is_ascii_whitespace() {
                            i += 1;
                        }
                        if i > ws3
                            && let Some(c) = ctx.as_mut()
                        {
                            emit(&text[ws3..i], TokenColor::Default, c.f);
                        }
                        if i < n && (bytes[i] == b'"' || bytes[i] == b'\'') {
                            let s_end = skip_quoted(bytes, i, bytes[i]);
                            if let Some(c) = ctx.as_mut() {
                                emit(&text[i..s_end], TokenColor::String, c.f);
                            }
                            i = s_end;
                        } else if i < n && bytes[i] == b'{' {
                            if let Some(close) = find_js_template_expr_end_bytes(bytes, i) {
                                if let Some(c) = ctx.as_mut() {
                                    emit(&text[i..i + 1], TokenColor::Punctuation, c.f);
                                    for_each_jsx_token_with_state(
                                        &text[i + 1..close],
                                        c.profile,
                                        c.header_hint,
                                        JsxMultilineState::default(),
                                        c.f,
                                    );
                                    emit(&text[close..close + 1], TokenColor::Punctuation, c.f);
                                }
                                i = close + 1;
                            } else {
                                if let Some(c) = ctx.as_mut() {
                                    emit(&text[i..i + 1], TokenColor::Punctuation, c.f);
                                }
                                if let Some(frame) = jsx.top_mut() {
                                    *frame = JsxFrame::Tag(1);
                                }
                                prev_allows_jsx = true;
                                allow_regex = true;
                                i += 1;
                            }
                        }
                    }
                    code_start = i;
                    continue;
                }
                has_code = true;
                let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
                if let Some(c) = ctx.as_mut() {
                    emit(&text[i..i + ch_len], TokenColor::Default, c.f);
                }
                i += ch_len;
                code_start = i;
            }

            // JS/TS expression mode (`None`, `Expr(d)`, or `Tag(d)` with `d > 0`).
            _ => {
                let b = bytes[i];
                if b == b'/' && i + 1 < n && bytes[i + 1] == b'/' {
                    saw_comment = true;
                    break;
                }
                if b == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
                    saw_comment = true;
                    let mut j = i + 2;
                    while j + 1 < n && !(bytes[j] == b'*' && bytes[j + 1] == b'/') {
                        j += 1;
                    }
                    if j + 1 < n {
                        i = j + 2;
                        continue;
                    }
                    block_depth = 1;
                    is_doc = is_doc_block_opener(bytes, i);
                    break;
                }
                if b == b'*' && i + 1 < n && bytes[i + 1] == b'/' {
                    saw_comment = true;
                    saw_unmatched_close = true;
                    i += 2;
                    continue;
                }
                if allow_regex
                    && b == b'/'
                    && let Some(end) = try_scan_regex(bytes, i)
                {
                    has_code = true;
                    i = end;
                    prev_allows_jsx = false;
                    allow_regex = false;
                    continue;
                }
                if b == b'"' || b == b'\'' {
                    has_code = true;
                    i = skip_quoted(bytes, i, b);
                    prev_allows_jsx = false;
                    allow_regex = false;
                    continue;
                }
                if b == b'`' {
                    has_code = true;
                    i = scan_js_template_bytes(bytes, i).unwrap_or(i + 1);
                    prev_allows_jsx = false;
                    allow_regex = false;
                    continue;
                }
                if b == b'{' {
                    has_code = true;
                    match jsx.top_mut() {
                        Some(JsxFrame::Expr(d)) | Some(JsxFrame::Tag(d)) => {
                            *d = d.saturating_add(1);
                        }
                        _ => {}
                    }
                    prev_allows_jsx = true;
                    allow_regex = true;
                    i += 1;
                    continue;
                }
                if b == b'}' {
                    has_code = true;
                    match jsx.top() {
                        Some(JsxFrame::Expr(1)) => {
                            if i > code_start
                                && let Some(c) = ctx.as_mut()
                            {
                                for_each_code_token(
                                    &text[code_start..i],
                                    c.profile,
                                    c.header_hint,
                                    c.f,
                                );
                            }
                            if let Some(c) = ctx.as_mut() {
                                emit(&text[i..i + 1], TokenColor::Punctuation, c.f);
                            }
                            jsx.pop();
                            i += 1;
                            code_start = i;
                            continue;
                        }
                        Some(JsxFrame::Tag(1)) => {
                            if i > code_start
                                && let Some(c) = ctx.as_mut()
                            {
                                for_each_code_token(
                                    &text[code_start..i],
                                    c.profile,
                                    c.header_hint,
                                    c.f,
                                );
                            }
                            if let Some(c) = ctx.as_mut() {
                                emit(&text[i..i + 1], TokenColor::Punctuation, c.f);
                            }
                            if let Some(frame) = jsx.top_mut() {
                                *frame = JsxFrame::Tag(0);
                            }
                            i += 1;
                            code_start = i;
                            continue;
                        }
                        Some(JsxFrame::Expr(d)) | Some(JsxFrame::Tag(d)) if d > 1 => {
                            if let Some(JsxFrame::Expr(dd)) | Some(JsxFrame::Tag(dd)) =
                                jsx.top_mut()
                            {
                                *dd -= 1;
                            }
                        }
                        _ => {}
                    }
                    prev_allows_jsx = false;
                    allow_regex = false;
                    i += 1;
                    continue;
                }
                if b == b'<'
                    && prev_allows_jsx
                    && let Some(tag) = parse_jsx_tag(text, i, false)
                {
                    has_code = true;
                    if i > code_start
                        && let Some(c) = ctx.as_mut()
                    {
                        for_each_code_token(&text[code_start..i], c.profile, c.header_hint, c.f);
                    }
                    if tag.kind == JsxTagKind::OpenUnclosed && tag.unclosed_brace_depth > 0 {
                        let open_idx = find_unclosed_brace_offset_in_tag(text, i, &tag);
                        emit_jsx_tag(text, i, &tag, &mut ctx);
                        jsx.push(JsxFrame::Tag(1));
                        prev_allows_jsx = true;
                        allow_regex = true;
                        i = open_idx + 1;
                        code_start = i;
                        continue;
                    }
                    emit_jsx_tag(text, i, &tag, &mut ctx);
                    match tag.kind {
                        JsxTagKind::Open => jsx.push_child(),
                        JsxTagKind::OpenUnclosed => jsx.push(JsxFrame::Tag(0)),
                        JsxTagKind::SelfClose | JsxTagKind::Close => {
                            prev_allows_jsx = false;
                            allow_regex = false;
                        }
                    }
                    i = tag.end;
                    code_start = i;
                    continue;
                }
                if b.is_ascii_whitespace() {
                    i += 1;
                    continue;
                }
                has_code = true;
                if b.is_ascii_digit() {
                    while i < n
                        && (bytes[i].is_ascii_alphanumeric()
                            || bytes[i] == b'_'
                            || bytes[i] == b'.')
                    {
                        i += 1;
                    }
                    prev_allows_jsx = false;
                    allow_regex = false;
                    continue;
                }
                if is_ident_start(b) {
                    let ws = i;
                    i += 1;
                    while i < n && is_ident_cont(bytes[i]) {
                        i += 1;
                    }
                    let allow = allows_jsx_or_regex_after_ident(&text[ws..i]);
                    prev_allows_jsx = allow;
                    allow_regex = allow;
                    continue;
                }
                prev_allows_jsx = allows_jsx_after_punct(bytes, i);
                allow_regex = allows_regex_after_punct(bytes, i);
                let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
                i += ch_len;
            }
        }
    }

    if code_start < n
        && let Some(c) = ctx.as_mut()
    {
        if jsx.in_children() {
            emit(&text[code_start..], TokenColor::Default, c.f);
        } else {
            for_each_code_token(&text[code_start..], c.profile, c.header_hint, c.f);
        }
    }

    (
        jsx,
        block_depth,
        is_doc,
        saw_comment,
        has_code,
        saw_unmatched_close,
    )
}

/// Advance JSX/TSX multi-line lexical state (tags, children, expressions, and
/// `/* ... */` block comments) across one source line.
pub(crate) fn scan_jsx_line_state(line: &str, state_in: BlockCommentState) -> LineCommentState {
    let (jsx_out, depth_out, is_doc_out, saw_comment, has_code, saw_unmatched_close) =
        scan_jsx_line_impl(line, state_in.jsx, state_in.depth, state_in.is_doc, None);
    let state_out = BlockCommentState {
        depth: depth_out,
        is_doc: if depth_out > 0 { is_doc_out } else { false },
        perl: PerlMultilineState::None,
        markup: MarkupMultilineState::None,
        jsx: jsx_out,
        graphql: crate::profile::GraphqlBlockStringState::None,
        php: crate::profile::PhpMultilineState::None,
        triple_quote: false,
    };
    let is_comment_only = saw_comment && !has_code && !line.trim().is_empty();
    LineCommentState {
        state_in,
        state_out,
        is_comment_only,
        saw_unmatched_close,
    }
}

/// Classify a single line (or embedded `{...}` slice) of JSX/TSX starting in
/// `jsx_in`.
pub(super) fn for_each_jsx_token_with_state<'a>(
    text: &'a str,
    profile: &LangProfile,
    header_hint: HeaderHint<'_>,
    jsx_in: JsxMultilineState,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) {
    let ctx = Some(EmitCtx {
        profile,
        header_hint,
        f,
    });
    let _ = scan_jsx_line_impl(text, jsx_in, 0, false, ctx);
}
