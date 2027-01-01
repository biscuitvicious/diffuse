//! Syntactic line and multi-line block-comment scanning.
//!
//! Replaces the stateless `starts_with('*')` heuristic with exact lexical
//! tracking of `/* ... */` blocks (nested in Rust, non-nesting in other
//! block-comment languages), line comments (`//`), hash comments (`#`), and
//! string/char/raw-string literals.

use super::{LangProfile, SingleQuoteKind};

/// Maximum nesting depth probed when back-marking lines before unmatched `*/`
/// in hunk-only mode (Rust supports nested block comments; C/C++/Go/TS/JS cap
/// at `1`).
const MAX_RUST_BACKMARK_DEPTH: usize = 4;

/// Syntactic comment status for one source line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineCommentInfo {
    /// Whether this line starts inside an open `/* ... */` block comment.
    pub in_block_comment: bool,
    /// Whether this non-blank line consists exclusively of comment content.
    pub is_comment_only: bool,
}

/// Incoming or outgoing nesting depth and doc-comment kind for `/* ... */`
/// block comments.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BlockCommentState {
    pub depth: usize,
    pub is_doc: bool,
}

impl BlockCommentState {
    /// Non-doc block comment at `depth`.
    #[inline]
    pub const fn plain(depth: usize) -> Self {
        Self {
            depth,
            is_doc: false,
        }
    }

    /// Doc block comment (`/** ... */`) at `depth`.
    #[inline]
    pub const fn doc(depth: usize) -> Self {
        Self {
            depth,
            is_doc: depth > 0,
        }
    }
}

/// Returns `true` when `bytes[i..]` opens a JSDoc / JavaDoc / Doxygen `/**`
/// block comment (excluding `/***` banners and empty `/**/`).
#[inline]
pub(crate) fn is_doc_block_opener(bytes: &[u8], i: usize) -> bool {
    bytes.get(i..i + 3) == Some(b"/**") && !matches!(bytes.get(i + 3), Some(b'*' | b'/'))
}

/// Detailed result of scanning one line under an incoming block-comment state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LineCommentState {
    pub(crate) state_in: BlockCommentState,
    pub(crate) state_out: BlockCommentState,
    pub(crate) is_comment_only: bool,
    pub(crate) saw_unmatched_close: bool,
}

/// Scans one line's lexical comment state starting at `state_in`.
pub(crate) fn scan_line_comment_state(
    profile: &LangProfile,
    line: &str,
    state_in: BlockCommentState,
) -> LineCommentState {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let nested = profile.name == "rust";
    let mut depth = state_in.depth;
    let mut is_doc = if depth > 0 { state_in.is_doc } else { false };
    let mut saw_comment = state_in.depth > 0;
    let mut has_code = false;
    let mut saw_unmatched_close = false;
    let mut in_str = false;
    let mut str_char = b'"';
    let mut escaped = false;
    let mut raw_hashes: Option<usize> = None;
    let mut i = 0;

    while i < len {
        let b = bytes[i];

        if depth > 0 {
            if nested && profile.block_comment && b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                depth += 1;
                i += 2;
                continue;
            }
            if profile.block_comment && b == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                depth -= 1;
                if depth == 0 {
                    is_doc = false;
                }
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }

        if let Some(hashes) = raw_hashes {
            if b == b'"' && has_trailing_hashes(bytes, i + 1, hashes) {
                raw_hashes = None;
                i += 1 + hashes;
            } else {
                i += 1;
            }
            continue;
        }

        if in_str {
            if escaped {
                escaped = false;
                i += 1;
                continue;
            }
            let allow_escape = !(str_char == b'`' && profile.name == "go");
            if allow_escape && b == b'\\' {
                escaped = true;
            } else if b == str_char {
                in_str = false;
            }
            i += 1;
            continue;
        }

        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }

        if profile.line_comment && b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            saw_comment = true;
            break;
        }

        if profile.hash_comment && b == b'#' {
            saw_comment = true;
            break;
        }

        if profile.block_comment && b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            saw_comment = true;
            depth = 1;
            is_doc = is_doc_block_opener(bytes, i);
            i += 2;
            continue;
        }

        if profile.block_comment && b == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
            saw_comment = true;
            saw_unmatched_close = true;
            i += 2;
            continue;
        }

        has_code = true;

        if profile.raw_hash_strings
            && let Some((quote_idx, hashes)) = match_raw_hash_string_start(bytes, i)
        {
            raw_hashes = Some(hashes);
            i = quote_idx + 1;
            continue;
        }

        if b == b'"' || b == b'`' {
            in_str = true;
            str_char = b;
            i += 1;
            continue;
        }

        if b == b'\'' {
            match profile.single_quote {
                SingleQuoteKind::String => {
                    in_str = true;
                    str_char = b'\'';
                }
                SingleQuoteKind::Char(_) => {
                    let is_char_lit = (i + 2 < len && bytes[i + 2] == b'\'')
                        || (i + 3 < len && bytes[i + 1] == b'\\' && bytes[i + 3] == b'\'');
                    if is_char_lit {
                        in_str = true;
                        str_char = b'\'';
                    }
                }
                SingleQuoteKind::None => {}
            }
            i += 1;
            continue;
        }

        i += 1;
    }

    let is_comment_only = saw_comment && !has_code && !line.trim().is_empty();
    LineCommentState {
        state_in,
        state_out: BlockCommentState { depth, is_doc },
        is_comment_only,
        saw_unmatched_close,
    }
}

/// Computes syntactic block-comment and comment-only status for every line of a
/// complete file snapshot, starting at depth `0`.
pub(crate) fn compute_line_comment_info(
    profile: &LangProfile,
    lines: &[&str],
) -> Vec<LineCommentInfo> {
    let mut out = Vec::with_capacity(lines.len());
    let mut state_in = BlockCommentState::default();
    for &line in lines {
        let state = scan_line_comment_state(profile, line, state_in);
        out.push(LineCommentInfo {
            in_block_comment: state.state_in.depth > 0,
            is_comment_only: state.is_comment_only,
        });
        state_in = state.state_out;
    }
    out
}

/// Advances `state_in` across a single source line for languages with
/// `/* ... */` block comments. Returns `BlockCommentState::default()`
/// immediately when the language does not support block comments.
pub(crate) fn advance_block_comment_state(
    profile: &LangProfile,
    line: &str,
    state_in: BlockCommentState,
) -> BlockCommentState {
    if !profile.block_comment {
        return BlockCommentState::default();
    }
    scan_line_comment_state(profile, line, state_in).state_out
}

/// Computes incoming block-comment state for every line of a complete file
/// snapshot, starting at `BlockCommentState::default()`. Returns an empty `Vec`
/// when the language does not support block comments.
pub(crate) fn compute_block_comment_states<S: AsRef<str>>(
    profile: &LangProfile,
    lines: &[S],
) -> Vec<BlockCommentState> {
    if !profile.block_comment {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(lines.len());
    let mut state_in = BlockCommentState::default();
    for line in lines {
        out.push(state_in);
        state_in = scan_line_comment_state(profile, line.as_ref(), state_in).state_out;
    }
    out
}

/// Computes per-line comment states for one side of a diff hunk without a full
/// file snapshot. When an unmatched closing `*/` appears outside strings and
/// line comments, retries with incremented initial plain block-comment depth so
/// all lines from hunk start until the matching `*/` are marked as comments
/// regardless of leading `*`, without risking false-positive doc tags.
fn scan_hunk_side_states<S: AsRef<str>>(
    profile: &LangProfile,
    lines: &[S],
) -> Vec<LineCommentState> {
    let max_depth = if !profile.block_comment {
        0
    } else if profile.name == "rust" {
        MAX_RUST_BACKMARK_DEPTH
    } else {
        1
    };

    let mut init_depth = 0usize;
    loop {
        let mut out = Vec::with_capacity(lines.len());
        let mut cur_state = BlockCommentState::plain(init_depth);
        let mut saw_unmatched_close = false;
        for line in lines {
            let state = scan_line_comment_state(profile, line.as_ref(), cur_state);
            saw_unmatched_close |= state.saw_unmatched_close;
            out.push(state);
            cur_state = state.state_out;
        }
        if !saw_unmatched_close || init_depth >= max_depth {
            return out;
        }
        init_depth += 1;
    }
}

/// Computes syntactic comment status for one side of a diff hunk without a full
/// file snapshot. When an unmatched closing `*/` appears outside strings and
/// line comments, retries with incremented initial block-comment depth so all
/// lines from hunk start until the matching `*/` are marked as comments
/// regardless of leading `*`.
pub(crate) fn compute_hunk_side_comment_info(
    profile: &LangProfile,
    lines: &[&str],
) -> Vec<LineCommentInfo> {
    scan_hunk_side_states(profile, lines)
        .into_iter()
        .map(|state| LineCommentInfo {
            in_block_comment: state.state_in.depth > 0,
            is_comment_only: state.is_comment_only,
        })
        .collect()
}

/// Computes incoming block-comment states for one side of a diff hunk without a
/// full file snapshot, back-marking lines before unmatched closing `*/`.
/// Returns an empty `Vec` when the language does not support block comments.
pub(crate) fn compute_hunk_block_comment_states<S: AsRef<str>>(
    profile: &LangProfile,
    lines: &[S],
) -> Vec<BlockCommentState> {
    if !profile.block_comment {
        return Vec::new();
    }
    scan_hunk_side_states(profile, lines)
        .into_iter()
        .map(|state| state.state_in)
        .collect()
}

/// Strips trailing line comments (`//`, `#`) and trailing block comments
/// (`/* ... */` or unclosed `/* ...`) after the last code token, ignoring
/// comment markers inside string, char, and raw-string literals.
pub(crate) fn strip_trailing_comments<'a>(profile: &LangProfile, line: &'a str) -> &'a str {
    if !profile.line_comment && !profile.hash_comment && !profile.block_comment {
        return line;
    }
    let bytes = line.as_bytes();
    let len = bytes.len();
    let nested = profile.name == "rust";
    let mut in_str = false;
    let mut str_char = b'"';
    let mut escaped = false;
    let mut raw_hashes: Option<usize> = None;
    let mut last_code_end = 0usize;
    let mut i = 0;

    while i < len {
        let b = bytes[i];

        if let Some(hashes) = raw_hashes {
            if b == b'"' && has_trailing_hashes(bytes, i + 1, hashes) {
                raw_hashes = None;
                i += 1 + hashes;
                last_code_end = i;
            } else {
                i += 1;
                last_code_end = i;
            }
            continue;
        }

        if in_str {
            if escaped {
                escaped = false;
                i += 1;
                last_code_end = i;
                continue;
            }
            let allow_escape = !(str_char == b'`' && profile.name == "go");
            if allow_escape && b == b'\\' {
                escaped = true;
            } else if b == str_char {
                in_str = false;
            }
            i += 1;
            last_code_end = i;
            continue;
        }

        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }

        if profile.line_comment && b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            return &line[..last_code_end];
        }

        if profile.hash_comment && b == b'#' {
            return &line[..last_code_end];
        }

        if profile.block_comment && b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            let mut depth = 1usize;
            i += 2;
            while i < len && depth > 0 {
                if nested && bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if depth > 0 {
                return &line[..last_code_end];
            }
            continue;
        }

        if profile.raw_hash_strings
            && let Some((quote_idx, hashes)) = match_raw_hash_string_start(bytes, i)
        {
            raw_hashes = Some(hashes);
            i = quote_idx + 1;
            last_code_end = i;
            continue;
        }

        if b == b'"' || b == b'`' {
            in_str = true;
            str_char = b;
            i += 1;
            last_code_end = i;
            continue;
        }

        if b == b'\'' {
            match profile.single_quote {
                SingleQuoteKind::String => {
                    in_str = true;
                    str_char = b'\'';
                }
                SingleQuoteKind::Char(_) => {
                    let is_char_lit = (i + 2 < len && bytes[i + 2] == b'\'')
                        || (i + 3 < len && bytes[i + 1] == b'\\' && bytes[i + 3] == b'\'');
                    if is_char_lit {
                        in_str = true;
                        str_char = b'\'';
                    }
                }
                SingleQuoteKind::None => {}
            }
            i += 1;
            last_code_end = i;
            continue;
        }

        i += 1;
        last_code_end = i;
    }

    &line[..last_code_end]
}

fn match_raw_hash_string_start(bytes: &[u8], i: usize) -> Option<(usize, usize)> {
    if i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_') {
        return None;
    }
    let len = bytes.len();
    let mut pos = i;
    if pos < len && matches!(bytes[pos], b'b' | b'c') {
        pos += 1;
    }
    if pos >= len || bytes[pos] != b'r' {
        return None;
    }
    pos += 1;
    let hash_start = pos;
    while pos < len && bytes[pos] == b'#' {
        pos += 1;
    }
    if pos < len && bytes[pos] == b'"' {
        Some((pos, pos - hash_start))
    } else {
        None
    }
}

fn has_trailing_hashes(bytes: &[u8], start: usize, count: usize) -> bool {
    start + count <= bytes.len() && bytes[start..start + count].iter().all(|&b| b == b'#')
}
