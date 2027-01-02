//! Per-line syntax classifier for GraphQL (`.graphql`, `.gql`).
//!
//! Handles `#` line comments, single-line `"..."` strings with backslash
//! escapes, standalone SDL description `"""..."""` blocks rendered as
//! CommonMark Markdown (with GraphQL inline code spans via
//! `BlockCommentState::graphql`), value `"""..."""` block strings (handling
//! `\"""` escapes as `String`), SDL and operation keywords with context-sensitive field/argument suppression
//! before `:`, builtin scalars and PascalCase type names, `SCREAMING_SNAKE_CASE`
//! enum values and directive locations, `@directive` attributes, `$variable`
//! references, operation names and parameterized fields, signed/scientific
//! numeric literals, and GraphQL operators/punctuation.

use crate::{
    color::TokenColor,
    profile::{GraphqlBlockStringState, LangProfile},
};

use super::{markdown::for_each_markdown_token_dyn_with_header, token::ClassifiedToken};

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

#[inline]
fn is_screaming_enum(word: &str) -> bool {
    let bytes = word.as_bytes();
    bytes.len() >= 2
        && bytes[0].is_ascii_uppercase()
        && bytes
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || *b == b'_')
        && bytes.iter().any(|b| b.is_ascii_uppercase())
}

/// Find the byte offset immediately after the closing `"""` inside a block
/// string starting at `start`, skipping escaped `\"""` sequences.
fn scan_block_string_end(bytes: &[u8], start: usize) -> Option<usize> {
    let n = bytes.len();
    let mut j = start;
    while j < n {
        if bytes[j] == b'\\' && j + 3 < n && &bytes[j + 1..j + 4] == b"\"\"\"" {
            j += 4;
            continue;
        }
        if j + 2 < n && &bytes[j..j + 3] == b"\"\"\"" {
            return Some(j + 3);
        }
        j += 1;
    }
    None
}

fn scan_string(bytes: &[u8], start: usize) -> usize {
    let n = bytes.len();
    let mut j = start + 1;
    while j < n {
        if bytes[j] == b'\\' {
            j = (j + 2).min(n);
            continue;
        }
        if bytes[j] == b'"' {
            return j + 1;
        }
        j += 1;
    }
    n
}

fn scan_number(bytes: &[u8], start: usize) -> usize {
    let n = bytes.len();
    let mut j = start;
    if j < n && bytes[j] == b'-' {
        j += 1;
    }
    while j < n && bytes[j].is_ascii_digit() {
        j += 1;
    }
    if j + 1 < n && bytes[j] == b'.' && bytes[j + 1].is_ascii_digit() {
        j += 2;
        while j < n && bytes[j].is_ascii_digit() {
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExpectIdent {
    None,
    OpName,
    TypeName,
}

/// Render the inner text of a standalone GraphQL `"""..."""` description
/// block as CommonMark Markdown, remapping plain text to `Comment` and
/// recursively classifying inline code spans as GraphQL.
fn emit_graphql_doc_markdown<'a>(
    body: &'a str,
    profile: &LangProfile,
    is_header: bool,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) {
    if body.is_empty() {
        return;
    }
    for_each_markdown_token_dyn_with_header(body, is_header, &mut |mut t| {
        if t.color.is_default() {
            t.color = TokenColor::Comment;
        } else if t.color == TokenColor::Code {
            let parent_sgr = t.sgr;
            for_each_graphql_token(
                t.text,
                profile,
                false,
                GraphqlBlockStringState::None,
                &mut |mut it| {
                    if it.sgr.is_none() {
                        it.sgr = parent_sgr;
                    }
                    f(it);
                },
            );
            return;
        }
        f(t);
    });
}

/// Classify a single line of GraphQL, honoring incoming `"""..."""` block-string
/// state (`Doc` renders CommonMark Markdown; `Value` stays `TokenColor::String`).
pub(super) fn for_each_graphql_token<'a>(
    text: &'a str,
    profile: &LangProfile,
    is_header: bool,
    block_state: GraphqlBlockStringState,
    f: &mut dyn FnMut(ClassifiedToken<'a>),
) {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut expect = ExpectIdent::None;
    let mut saw_code_before = false;

    match block_state {
        GraphqlBlockStringState::Doc => {
            if let Some(end) = scan_block_string_end(bytes, 0) {
                emit_graphql_doc_markdown(&text[..end - 3], profile, is_header, f);
                emit(&text[end - 3..end], TokenColor::Comment, f);
                i = end;
                saw_code_before = true;
            } else {
                emit_graphql_doc_markdown(text, profile, is_header, f);
                return;
            }
        }
        GraphqlBlockStringState::Value => {
            if let Some(end) = scan_block_string_end(bytes, 0) {
                emit(&text[..end], TokenColor::String, f);
                i = end;
                saw_code_before = true;
            } else {
                emit(text, TokenColor::String, f);
                return;
            }
        }
        GraphqlBlockStringState::None => {}
    }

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

        // Line comment `# ...`
        if b == b'#' {
            emit(&text[i..], TokenColor::Comment, f);
            break;
        }

        // Triple-quoted block string `"""..."""`:
        // standalone opening on a line renders CommonMark Markdown;
        // value block string preceded by code stays `TokenColor::String`.
        if b == b'"' && i + 2 < n && &bytes[i..i + 3] == b"\"\"\"" {
            if !saw_code_before {
                emit(&text[i..i + 3], TokenColor::Comment, f);
                if let Some(end) = scan_block_string_end(bytes, i + 3) {
                    emit_graphql_doc_markdown(&text[i + 3..end - 3], profile, is_header, f);
                    emit(&text[end - 3..end], TokenColor::Comment, f);
                    i = end;
                } else {
                    emit_graphql_doc_markdown(&text[i + 3..], profile, is_header, f);
                    break;
                }
            } else if let Some(end) = scan_block_string_end(bytes, i + 3) {
                emit(&text[i..end], TokenColor::String, f);
                i = end;
            } else {
                emit(&text[i..], TokenColor::String, f);
                break;
            }
            saw_code_before = true;
            expect = ExpectIdent::None;
            continue;
        }

        saw_code_before = true;

        // Single-line double-quoted string `"..."`.
        if b == b'"' {
            let end = scan_string(bytes, i);
            emit(&text[i..end], TokenColor::String, f);
            i = end;
            expect = ExpectIdent::None;
            continue;
        }

        // Variable `$name`.
        if b == b'$' && i + 1 < n && is_ident_start(bytes[i + 1]) {
            let start = i;
            i += 2;
            while i < n && is_ident_cont(bytes[i]) {
                i += 1;
            }
            emit(&text[start..i], TokenColor::Type, f);
            expect = ExpectIdent::None;
            continue;
        }

        // Directive `@name`.
        if b == b'@' && i + 1 < n && is_ident_start(bytes[i + 1]) {
            let start = i;
            i += 2;
            while i < n && is_ident_cont(bytes[i]) {
                i += 1;
            }
            emit(&text[start..i], TokenColor::Attribute, f);
            expect = ExpectIdent::None;
            continue;
        }

        // Signed/unsigned numeric literal (e.g. `25`, `-32.3801`, `1.25e-3`).
        if b.is_ascii_digit() || (b == b'-' && i + 1 < n && bytes[i + 1].is_ascii_digit()) {
            let end = scan_number(bytes, i);
            emit(&text[i..end], TokenColor::Number, f);
            i = end;
            expect = ExpectIdent::None;
            continue;
        }

        // Spread operator `...`.
        if b == b'.' && i + 2 < n && &bytes[i..i + 3] == b"..." {
            emit("...", TokenColor::Operator, f);
            i += 3;
            expect = ExpectIdent::None;
            continue;
        }

        // Single-character operators.
        if matches!(b, b'!' | b'&' | b'=' | b'|') {
            emit(&text[i..i + 1], TokenColor::Operator, f);
            i += 1;
            expect = ExpectIdent::None;
            continue;
        }

        // Structural punctuation.
        if matches!(b, b'(' | b')' | b'[' | b']' | b'{' | b'}' | b':' | b',') {
            emit(&text[i..i + 1], TokenColor::Punctuation, f);
            i += 1;
            expect = ExpectIdent::None;
            continue;
        }

        // Identifiers, keywords, types, literals, and parameterized fields.
        if is_ident_start(b) {
            let start = i;
            i += 1;
            while i < n && is_ident_cont(bytes[i]) {
                i += 1;
            }
            let word = &text[start..i];
            let after_ws = text[i..].trim_start_matches([' ', '\t']);
            let before_colon = after_ws.starts_with(':');
            let prev_expect = expect;
            expect = ExpectIdent::None;

            let color = if prev_expect == ExpectIdent::OpName {
                TokenColor::Function
            } else if prev_expect == ExpectIdent::TypeName {
                TokenColor::Type
            } else if before_colon {
                if matches!(word, "query" | "mutation" | "subscription") {
                    TokenColor::Keyword
                } else {
                    TokenColor::Default
                }
            } else if profile.is_literal(word) {
                TokenColor::Literal
            } else if profile.is_builtin_type(word) {
                TokenColor::Type
            } else if profile.is_keyword(word) {
                expect = match word {
                    "query" | "mutation" | "subscription" => ExpectIdent::OpName,
                    "scalar" | "type" | "interface" | "union" | "enum" | "input" | "fragment" => {
                        ExpectIdent::TypeName
                    }
                    _ => ExpectIdent::None,
                };
                TokenColor::Keyword
            } else if is_screaming_enum(word) {
                TokenColor::Literal
            } else if word.as_bytes()[0].is_ascii_uppercase() {
                TokenColor::Type
            } else if after_ws.starts_with('(') {
                TokenColor::Function
            } else {
                TokenColor::Default
            };

            emit(word, color, f);
            continue;
        }

        let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
        emit(&text[i..i + ch_len], TokenColor::Default, f);
        expect = ExpectIdent::None;
        i += ch_len;
    }
}
