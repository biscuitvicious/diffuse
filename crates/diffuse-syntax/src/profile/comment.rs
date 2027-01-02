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

/// Maximum byte length of a tracked Perl heredoc delimiter identifier.
const MAX_HEREDOC_DELIM_LEN: usize = 32;

/// Multi-line lexical state tracked across lines for Perl files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PerlMultilineState {
    #[default]
    None,
    /// Inside a POD block (`=head1`, `=pod`, ... until `=cut`).
    Pod,
    /// Inside a multi-line `qw<delim>...` word-list literal.
    Qw {
        open_delim: u8,
        close_delim: u8,
        depth: usize,
    },
    /// Inside a heredoc body (`<<'END'`, `<<"END"`, `` <<`END` ``, `<<END`, `<<~...`).
    Heredoc {
        delim: [u8; MAX_HEREDOC_DELIM_LEN],
        len: u8,
        indented: bool,
    },
}

/// Multi-line lexical state tracked across lines for HTML/XML/template markup files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MarkupMultilineState {
    #[default]
    None,
    /// Inside a `<!-- ... -->` comment block.
    Comment,
    /// Inside a `<![CDATA[...]]>` section.
    Cdata,
    /// Inside a multi-line opening `<tag ...` (or `<!DOCTYPE ...` / `<?...`).
    Tag,
    /// Inside a Jinja2/Nunjucks/Twig `{# ... #}` comment block.
    JinjaComment,
    /// Inside a Handlebars `{{!-- ... --}}` block comment.
    HbsBlockComment,
    /// Inside a Handlebars `{{! ... }}` comment.
    HbsComment,
    /// Inside a Go template `{{/* ... */}}` (or `{{- /* ... */ -}}`) comment.
    GoTplComment,
}

impl MarkupMultilineState {
    /// Whether this state represents a multi-line markup or template comment.
    #[inline]
    pub const fn is_comment(self) -> bool {
        matches!(
            self,
            Self::Comment
                | Self::JinjaComment
                | Self::HbsBlockComment
                | Self::HbsComment
                | Self::GoTplComment
        )
    }
}

/// Maximum nesting depth of the multi-line JSX/TSX lexical frame stack.
const MAX_JSX_STACK: usize = 12;

/// One frame in the multi-line JSX/TSX lexical state stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsxFrame {
    /// Inside JSX element children (`depth >= 1` nested open elements).
    Children(u8),
    /// Inside a multi-line JSX opening tag (`brace_depth == 0` = attributes;
    /// `brace_depth > 0` = inside a multi-line `{...}` prop expression).
    Tag(u8),
    /// Inside a `{...}` JS/TS expression within JSX children (`brace_depth >= 1`).
    Expr(u8),
}

/// Compact `Copy` stack tracking multi-line JSX/TSX opening tags, child text,
/// and embedded `{...}` expressions across lines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JsxMultilineState {
    frames: [Option<JsxFrame>; MAX_JSX_STACK],
    len: u8,
}

impl JsxMultilineState {
    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline]
    pub fn top(&self) -> Option<JsxFrame> {
        if self.len == 0 {
            None
        } else {
            self.frames[(self.len - 1) as usize]
        }
    }

    #[inline]
    pub fn top_mut(&mut self) -> Option<&mut JsxFrame> {
        if self.len == 0 {
            None
        } else {
            self.frames[(self.len - 1) as usize].as_mut()
        }
    }

    #[inline]
    pub fn push(&mut self, frame: JsxFrame) {
        if (self.len as usize) < MAX_JSX_STACK {
            self.frames[self.len as usize] = Some(frame);
            self.len += 1;
        }
    }

    #[inline]
    pub fn pop(&mut self) -> Option<JsxFrame> {
        if self.len == 0 {
            None
        } else {
            self.len -= 1;
            self.frames[self.len as usize].take()
        }
    }

    #[inline]
    pub fn push_child(&mut self) {
        if let Some(JsxFrame::Children(depth)) = self.top_mut() {
            *depth = depth.saturating_add(1);
        } else {
            self.push(JsxFrame::Children(1));
        }
    }

    #[inline]
    pub fn pop_child(&mut self) {
        if let Some(JsxFrame::Children(depth)) = self.top_mut() {
            if *depth <= 1 {
                self.pop();
            } else {
                *depth -= 1;
            }
        }
    }

    #[inline]
    pub fn in_children(&self) -> bool {
        matches!(self.top(), Some(JsxFrame::Children(_)))
    }

    #[inline]
    pub fn in_tag_attrs(&self) -> bool {
        matches!(self.top(), Some(JsxFrame::Tag(0)))
    }
}

/// Multi-line `"""..."""` block-string state tracked across lines for GraphQL.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GraphqlBlockStringState {
    #[default]
    None,
    /// Inside a value block string (preceded by code on its opening line, e.g. `notes: """`).
    Value,
    /// Inside a standalone SDL description block string (rendered as CommonMark Markdown).
    Doc,
}

/// Multi-line lexical state tracked across lines for PHP code (`php_code`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PhpMultilineState {
    #[default]
    None,
    /// Inside a heredoc/nowdoc body (`<<<INFO`, `<<<"INFO"`, `<<<'TXT'`).
    Heredoc {
        delim: [u8; MAX_HEREDOC_DELIM_LEN],
        len: u8,
    },
}

/// Incoming or outgoing nesting depth, doc-comment kind for `/* ... */`
/// block comments, Perl multi-line construct state, HTML/XML markup state,
/// JSX/TSX multi-line frame state, GraphQL `"""..."""` block-string state,
/// PHP heredoc/nowdoc state, and triple-quoted text-block state (`"""..."""`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BlockCommentState {
    pub depth: usize,
    pub is_doc: bool,
    pub perl: PerlMultilineState,
    pub markup: MarkupMultilineState,
    pub jsx: JsxMultilineState,
    pub graphql: GraphqlBlockStringState,
    pub php: PhpMultilineState,
    pub triple_quote: bool,
}

impl BlockCommentState {
    /// Non-doc block comment at `depth`.
    #[inline]
    pub const fn plain(depth: usize) -> Self {
        Self {
            depth,
            is_doc: false,
            perl: PerlMultilineState::None,
            markup: MarkupMultilineState::None,
            jsx: JsxMultilineState {
                frames: [None; MAX_JSX_STACK],
                len: 0,
            },
            graphql: GraphqlBlockStringState::None,
            php: PhpMultilineState::None,
            triple_quote: false,
        }
    }

    /// Doc block comment (`/** ... */`) at `depth`.
    #[inline]
    pub const fn doc(depth: usize) -> Self {
        Self {
            depth,
            is_doc: depth > 0,
            perl: PerlMultilineState::None,
            markup: MarkupMultilineState::None,
            jsx: JsxMultilineState {
                frames: [None; MAX_JSX_STACK],
                len: 0,
            },
            graphql: GraphqlBlockStringState::None,
            php: PhpMultilineState::None,
            triple_quote: false,
        }
    }

    /// Perl POD documentation block state.
    #[inline]
    pub const fn perl_pod() -> Self {
        Self {
            depth: 0,
            is_doc: false,
            perl: PerlMultilineState::Pod,
            markup: MarkupMultilineState::None,
            jsx: JsxMultilineState {
                frames: [None; MAX_JSX_STACK],
                len: 0,
            },
            graphql: GraphqlBlockStringState::None,
            php: PhpMultilineState::None,
            triple_quote: false,
        }
    }

    /// Perl multi-line `qw<delim>...` word-list state.
    #[inline]
    pub const fn perl_qw(open_delim: u8, close_delim: u8, depth: usize) -> Self {
        Self {
            depth: 0,
            is_doc: false,
            perl: PerlMultilineState::Qw {
                open_delim,
                close_delim,
                depth,
            },
            markup: MarkupMultilineState::None,
            jsx: JsxMultilineState {
                frames: [None; MAX_JSX_STACK],
                len: 0,
            },
            graphql: GraphqlBlockStringState::None,
            php: PhpMultilineState::None,
            triple_quote: false,
        }
    }

    /// Perl heredoc body state for `delim` (returns `None` if empty or longer
    /// than `MAX_HEREDOC_DELIM_LEN`).
    pub fn perl_heredoc(delim: &str, indented: bool) -> Option<Self> {
        let bytes = delim.as_bytes();
        if bytes.is_empty() || bytes.len() > MAX_HEREDOC_DELIM_LEN {
            return None;
        }
        let mut buf = [0u8; MAX_HEREDOC_DELIM_LEN];
        buf[..bytes.len()].copy_from_slice(bytes);
        Some(Self {
            depth: 0,
            is_doc: false,
            perl: PerlMultilineState::Heredoc {
                delim: buf,
                len: bytes.len() as u8,
                indented,
            },
            markup: MarkupMultilineState::None,
            jsx: JsxMultilineState {
                frames: [None; MAX_JSX_STACK],
                len: 0,
            },
            graphql: GraphqlBlockStringState::None,
            php: PhpMultilineState::None,
            triple_quote: false,
        })
    }

    /// HTML/XML `<!-- ... -->` comment state.
    #[inline]
    pub const fn markup_comment() -> Self {
        Self {
            depth: 0,
            is_doc: false,
            perl: PerlMultilineState::None,
            markup: MarkupMultilineState::Comment,
            jsx: JsxMultilineState {
                frames: [None; MAX_JSX_STACK],
                len: 0,
            },
            graphql: GraphqlBlockStringState::None,
            php: PhpMultilineState::None,
            triple_quote: false,
        }
    }

    /// HTML/XML `<![CDATA[...]]>` section state.
    #[inline]
    pub const fn markup_cdata() -> Self {
        Self {
            depth: 0,
            is_doc: false,
            perl: PerlMultilineState::None,
            markup: MarkupMultilineState::Cdata,
            jsx: JsxMultilineState {
                frames: [None; MAX_JSX_STACK],
                len: 0,
            },
            graphql: GraphqlBlockStringState::None,
            php: PhpMultilineState::None,
            triple_quote: false,
        }
    }

    /// HTML/XML multi-line opening tag state.
    #[inline]
    pub const fn markup_tag() -> Self {
        Self::with_markup(MarkupMultilineState::Tag)
    }

    /// Construct a default state carrying the given markup sub-state.
    #[inline]
    pub const fn with_markup(markup: MarkupMultilineState) -> Self {
        Self {
            depth: 0,
            is_doc: false,
            perl: PerlMultilineState::None,
            markup,
            jsx: JsxMultilineState {
                frames: [None; MAX_JSX_STACK],
                len: 0,
            },
            graphql: GraphqlBlockStringState::None,
            php: PhpMultilineState::None,
            triple_quote: false,
        }
    }
}

/// Returns `(close_delim, is_paired)` for supported Perl quote-like delimiters.
#[inline]
pub(crate) fn perl_closing_delim(open: u8) -> Option<(u8, bool)> {
    match open {
        b'(' => Some((b')', true)),
        b'[' => Some((b']', true)),
        b'{' => Some((b'}', true)),
        b'<' => Some((b'>', true)),
        b'/' | b'!' | b'#' | b'|' | b'~' | b'%' | b',' => Some((open, false)),
        _ => None,
    }
}

/// Returns `true` when `bytes[start_off..]` sits at a Perl quote-operator
/// boundary (not a sigil variable, method call `->op`, or inside an identifier).
#[inline]
pub(crate) fn is_perl_quote_op_boundary(bytes: &[u8], start_off: usize) -> bool {
    if start_off == 0 {
        return true;
    }
    let prev = bytes[start_off - 1];
    if prev.is_ascii_alphanumeric() || matches!(prev, b'_' | b'$' | b'@' | b'%' | b'&') {
        return false;
    }
    if prev == b'>' && start_off >= 2 && bytes[start_off - 2] == b'-' {
        return false;
    }
    true
}

/// Returns `true` when `line` begins a Perl POD block at column 0 (`=head1`,
/// `=pod`, etc., excluding `=cut`).
#[inline]
pub(crate) fn is_perl_pod_opener(line: &str) -> bool {
    let bytes = line.as_bytes();
    if bytes.len() < 2 || bytes[0] != b'=' || !bytes[1].is_ascii_alphabetic() {
        return false;
    }
    !is_perl_pod_cut(line)
}

/// Returns `true` when `line` closes a Perl POD block at column 0 (`=cut`).
#[inline]
pub(crate) fn is_perl_pod_cut(line: &str) -> bool {
    let bytes = line.as_bytes();
    bytes.starts_with(b"=cut") && bytes.get(4).is_none_or(u8::is_ascii_whitespace)
}

/// Scans a Perl `qw<delim>...` continuation from byte 0 of `text`, returning
/// `(Some(close_byte_idx), 0)` if closed on this line or `(None, depth_out)` if
/// still open past end-of-line.
pub(crate) fn scan_perl_qw_continuation_end(
    text: &str,
    open_delim: u8,
    close_delim: u8,
    mut depth: usize,
) -> (Option<usize>, usize) {
    let bytes = text.as_bytes();
    let paired = open_delim != close_delim;
    let mut i = 0usize;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' || b == b'\r' {
            break;
        }
        if escaped {
            escaped = false;
            i += 1;
            continue;
        }
        if b == b'\\' {
            escaped = true;
            i += 1;
            continue;
        }
        if paired && b == open_delim {
            depth += 1;
        } else if b == close_delim {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return (Some(i), 0);
            }
        }
        i += 1;
    }
    (None, depth)
}

/// Scans a delimited Perl regex pattern or replacement segment starting right
/// after the opening delimiter (`i` points to the first inner byte). Returns
/// `Some(close_byte_idx)` on the same line, or `None` if unterminated/empty
/// (when `!allow_empty`).
fn scan_perl_delimited_part(
    bytes: &[u8],
    i: usize,
    open_delim: u8,
    close_delim: u8,
    paired: bool,
    track_char_class: bool,
    allow_empty: bool,
) -> Option<usize> {
    let n = bytes.len();
    let mut j = i;
    let mut depth = 1usize;
    let mut in_class = false;
    let mut escaped = false;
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
        if b == b'\\' {
            escaped = true;
            j += 1;
            continue;
        }
        if track_char_class && !paired {
            if b == b'[' {
                in_class = true;
                j += 1;
                continue;
            }
            if b == b']' {
                in_class = false;
                j += 1;
                continue;
            }
        }
        if !in_class {
            if paired && b == open_delim {
                depth += 1;
            } else if b == close_delim {
                depth -= 1;
                if depth == 0 {
                    if !allow_empty && j == i {
                        return None;
                    }
                    return Some(j);
                }
            }
        }
        j += 1;
    }
    None
}

/// Scans a Perl quote-like operator token (`qw<delim>...`, `qr<delim>...`,
/// `m<delim>...`, `s<delim>...<delim>...`) starting at `start_off`.
///
/// For `qw`, returns the end of the line (before `\n`/`\r`) when unclosed so
/// multi-line `qw(...)` lists stay highlighted cleanly. For `qr`/`m`/`s`,
/// returns `None` if unterminated on the same line.
pub(crate) fn scan_perl_quote_op_bytes(bytes: &[u8], start_off: usize) -> Option<usize> {
    if !is_perl_quote_op_boundary(bytes, start_off) {
        return None;
    }
    let n = bytes.len();
    let b0 = *bytes.get(start_off)?;
    let (op_len, kind) = if b0 == b'q' {
        match bytes.get(start_off + 1) {
            Some(b'w') => (2, b'w'),
            Some(b'r') => (2, b'r'),
            _ => return None,
        }
    } else if b0 == b'm' {
        (1, b'm')
    } else if b0 == b's' {
        (1, b's')
    } else {
        return None;
    };

    let open_idx = start_off + op_len;
    let open = *bytes.get(open_idx)?;
    let (close, paired) = perl_closing_delim(open)?;
    let body_start = open_idx + 1;

    match kind {
        b'w' => {
            let mut j = body_start;
            let mut depth = 1usize;
            let mut escaped = false;
            while j < n {
                let b = bytes[j];
                if b == b'\n' || b == b'\r' {
                    return Some(j);
                }
                if escaped {
                    escaped = false;
                    j += 1;
                    continue;
                }
                if b == b'\\' {
                    escaped = true;
                    j += 1;
                    continue;
                }
                if paired && b == open {
                    depth += 1;
                } else if b == close {
                    depth -= 1;
                    if depth == 0 {
                        return Some(j + 1);
                    }
                }
                j += 1;
            }
            Some(n)
        }
        b'r' | b'm' => {
            let close_idx =
                scan_perl_delimited_part(bytes, body_start, open, close, paired, true, false)?;
            let mut end = close_idx + 1;
            while end < n && bytes[end].is_ascii_alphabetic() {
                end += 1;
            }
            Some(end)
        }
        b's' => {
            let pat_close =
                scan_perl_delimited_part(bytes, body_start, open, close, paired, true, false)?;
            let rep_close = if paired {
                let mut rep_open_idx = pat_close + 1;
                while rep_open_idx < n && matches!(bytes[rep_open_idx], b' ' | b'\t') {
                    rep_open_idx += 1;
                }
                if rep_open_idx >= n || bytes[rep_open_idx] != open {
                    return None;
                }
                scan_perl_delimited_part(bytes, rep_open_idx + 1, open, close, true, false, true)?
            } else {
                scan_perl_delimited_part(bytes, pat_close + 1, open, close, false, false, true)?
            };
            let mut end = rep_close + 1;
            while end < n && bytes[end].is_ascii_alphabetic() {
                end += 1;
            }
            Some(end)
        }
        _ => None,
    }
}

/// Returns `true` when `line` matches a Perl heredoc closing terminator.
#[inline]
pub(crate) fn match_perl_heredoc_terminator(line: &str, delim: &[u8], indented: bool) -> bool {
    let trimmed = line.strip_suffix('\r').unwrap_or(line);
    let candidate = if indented {
        trimmed.trim_start_matches([' ', '\t'])
    } else {
        trimmed
    };
    candidate.as_bytes() == delim
}

fn match_perl_heredoc_opener(bytes: &[u8], i: usize) -> Option<(usize, BlockCommentState)> {
    let n = bytes.len();
    if i + 2 >= n || bytes[i] != b'<' || bytes[i + 1] != b'<' {
        return None;
    }
    let mut j = i + 2;
    let indented = if bytes.get(j) == Some(&b'~') {
        j += 1;
        true
    } else {
        false
    };
    let ws_start = j;
    while j < n && matches!(bytes[j], b' ' | b'\t') {
        j += 1;
    }
    let had_ws = j > ws_start;
    let q = *bytes.get(j)?;
    if matches!(q, b'\'' | b'"' | b'`') {
        let start = j + 1;
        let mut k = start;
        while k < n && bytes[k] != q {
            k += 1;
        }
        if k >= n || k == start {
            return None;
        }
        let delim = std::str::from_utf8(&bytes[start..k]).ok()?;
        let state = BlockCommentState::perl_heredoc(delim, indented)?;
        return Some((k + 1, state));
    }
    if had_ws {
        return None;
    }
    if i > 0 {
        let prev = bytes[i - 1];
        if prev.is_ascii_alphanumeric() || matches!(prev, b'_' | b')' | b']') {
            return None;
        }
    }
    if !(q.is_ascii_alphabetic() || q == b'_') {
        return None;
    }
    let start = j;
    while j < n && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
        j += 1;
    }
    let delim = std::str::from_utf8(&bytes[start..j]).ok()?;
    let state = BlockCommentState::perl_heredoc(delim, indented)?;
    Some((j, state))
}

fn scan_perl_line_state(line: &str, state_in: BlockCommentState) -> LineCommentState {
    match state_in.perl {
        PerlMultilineState::Pod => {
            if is_perl_pod_cut(line) {
                LineCommentState {
                    state_in,
                    state_out: BlockCommentState::default(),
                    is_comment_only: true,
                    saw_unmatched_close: false,
                }
            } else {
                LineCommentState {
                    state_in,
                    state_out: state_in,
                    is_comment_only: !line.trim().is_empty(),
                    saw_unmatched_close: false,
                }
            }
        }
        PerlMultilineState::Heredoc {
            delim,
            len,
            indented,
        } => {
            let state_out = if match_perl_heredoc_terminator(line, &delim[..len as usize], indented)
            {
                BlockCommentState::default()
            } else {
                state_in
            };
            LineCommentState {
                state_in,
                state_out,
                is_comment_only: false,
                saw_unmatched_close: false,
            }
        }
        PerlMultilineState::Qw {
            open_delim,
            close_delim,
            depth,
        } => {
            let (closed_at, new_depth) =
                scan_perl_qw_continuation_end(line, open_delim, close_delim, depth);
            match closed_at {
                None => LineCommentState {
                    state_in,
                    state_out: BlockCommentState::perl_qw(open_delim, close_delim, new_depth),
                    is_comment_only: false,
                    saw_unmatched_close: false,
                },
                Some(cp) => scan_perl_code_slice(line, cp + 1, state_in, true),
            }
        }
        PerlMultilineState::None => {
            if is_perl_pod_cut(line) {
                return LineCommentState {
                    state_in,
                    state_out: BlockCommentState::default(),
                    is_comment_only: true,
                    saw_unmatched_close: true,
                };
            }
            if is_perl_pod_opener(line) {
                return LineCommentState {
                    state_in,
                    state_out: BlockCommentState::perl_pod(),
                    is_comment_only: true,
                    saw_unmatched_close: false,
                };
            }
            scan_perl_code_slice(line, 0, state_in, false)
        }
    }
}

fn scan_perl_code_slice(
    line: &str,
    start_idx: usize,
    state_in: BlockCommentState,
    mut has_code: bool,
) -> LineCommentState {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut saw_comment = false;
    let mut pending_heredoc: Option<BlockCommentState> = None;
    let mut in_str = false;
    let mut str_char = b'"';
    let mut escaped = false;
    let mut i = start_idx;

    while i < len {
        let b = bytes[i];
        if in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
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
        if b == b'#' {
            saw_comment = true;
            break;
        }
        has_code = true;
        if b == b'<'
            && bytes.get(i + 1) == Some(&b'<')
            && let Some((end, hd_state)) = match_perl_heredoc_opener(bytes, i)
        {
            if pending_heredoc.is_none() {
                pending_heredoc = Some(hd_state);
            }
            i = end;
            continue;
        }
        if b == b'q'
            && bytes.get(i + 1) == Some(&b'w')
            && is_perl_quote_op_boundary(bytes, i)
            && let Some(&open) = bytes.get(i + 2)
            && let Some((close, _)) = perl_closing_delim(open)
        {
            let rest = &line[i + 3..];
            let (closed_at, rem_depth) = scan_perl_qw_continuation_end(rest, open, close, 1);
            match closed_at {
                Some(rel_cp) => {
                    i = i + 3 + rel_cp + 1;
                    continue;
                }
                None => {
                    return LineCommentState {
                        state_in,
                        state_out: BlockCommentState::perl_qw(open, close, rem_depth),
                        is_comment_only: false,
                        saw_unmatched_close: false,
                    };
                }
            }
        }
        if matches!(b, b'q' | b'm' | b's')
            && let Some(end) = scan_perl_quote_op_bytes(bytes, i)
        {
            i = end;
            continue;
        }
        if matches!(b, b'"' | b'\'' | b'`') {
            in_str = true;
            str_char = b;
            i += 1;
            continue;
        }
        i += 1;
    }

    LineCommentState {
        state_in,
        state_out: pending_heredoc.unwrap_or_default(),
        is_comment_only: saw_comment && !has_code && !line.trim().is_empty(),
        saw_unmatched_close: false,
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

/// Return the byte offset immediately after a Go template comment close
/// (`*/` + optional horizontal whitespace + optional `-` + `}}`), if present.
fn find_gotmpl_comment_close(bytes: &[u8], mut i: usize) -> Option<usize> {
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

/// Skip a single-line template tag body starting after the opener, respecting
/// quoted strings, returning the byte offset right after the closing delimiter.
fn skip_template_tag_end(bytes: &[u8], mut i: usize, close: &[u8]) -> Option<usize> {
    let n = bytes.len();
    let mut in_q: Option<u8> = None;
    while i < n {
        let b = bytes[i];
        if let Some(q) = in_q {
            if b == b'\\' && q != b'`' {
                i = (i + 2).min(n);
                continue;
            }
            if b == q {
                in_q = None;
            }
            i += 1;
            continue;
        }
        if matches!(b, b'"' | b'\'' | b'`') {
            in_q = Some(b);
            i += 1;
            continue;
        }
        if bytes[i..].starts_with(close) {
            return Some(i + close.len());
        }
        i += 1;
    }
    None
}

fn scan_markup_line_state(
    line: &str,
    state_in: BlockCommentState,
    profile_name: &str,
) -> LineCommentState {
    let allow_braces = matches!(
        profile_name,
        "svelte" | "astro" | "jinja" | "hbs" | "gotmpl"
    );
    let is_php = profile_name == "php";
    let is_jinja = profile_name == "jinja";
    let is_hbs = profile_name == "hbs";
    let is_gotmpl = profile_name == "gotmpl";
    let bytes = line.as_bytes();
    let n = bytes.len();
    let mut state = state_in.markup;
    let mut saw_comment = state.is_comment();
    let mut has_content =
        state == MarkupMultilineState::Cdata || state == MarkupMultilineState::Tag;
    let mut saw_unmatched_comment_end = false;
    let mut saw_unmatched_cdata_end = false;
    let mut in_quote: Option<u8> = None;
    let mut brace_depth = 0usize;
    let mut i = 0usize;

    while i < n {
        match state {
            MarkupMultilineState::Comment => {
                if bytes[i..].starts_with(b"-->") {
                    state = MarkupMultilineState::None;
                    i += 3;
                } else {
                    i += 1;
                }
            }
            MarkupMultilineState::JinjaComment => {
                if bytes[i..].starts_with(b"#}") {
                    state = MarkupMultilineState::None;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            MarkupMultilineState::HbsBlockComment => {
                if bytes[i..].starts_with(b"--}}") {
                    state = MarkupMultilineState::None;
                    i += 4;
                } else {
                    i += 1;
                }
            }
            MarkupMultilineState::HbsComment => {
                if bytes[i..].starts_with(b"}}") {
                    state = MarkupMultilineState::None;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            MarkupMultilineState::GoTplComment => {
                if let Some(end) = find_gotmpl_comment_close(bytes, i) {
                    state = MarkupMultilineState::None;
                    i = end;
                } else {
                    break;
                }
            }
            MarkupMultilineState::Cdata => {
                if bytes[i..].starts_with(b"]]>") {
                    state = MarkupMultilineState::None;
                    i += 3;
                } else {
                    i += 1;
                }
            }
            MarkupMultilineState::Tag => {
                let b = bytes[i];
                if let Some(q) = in_quote {
                    if brace_depth > 0 && b == b'\\' {
                        i = (i + 2).min(n);
                        continue;
                    }
                    if b == q {
                        in_quote = None;
                    }
                    i += 1;
                } else if b == b'"' || b == b'\'' || (brace_depth > 0 && b == b'`') {
                    in_quote = Some(b);
                    i += 1;
                } else if allow_braces && b == b'{' {
                    brace_depth += 1;
                    i += 1;
                } else if allow_braces && b == b'}' {
                    brace_depth = brace_depth.saturating_sub(1);
                    i += 1;
                } else if b == b'>' && brace_depth == 0 {
                    state = MarkupMultilineState::None;
                    i += 1;
                } else {
                    i += 1;
                }
            }
            MarkupMultilineState::None => {
                if bytes[i].is_ascii_whitespace() {
                    i += 1;
                } else if bytes[i..].starts_with(b"<!--") {
                    saw_comment = true;
                    state = MarkupMultilineState::Comment;
                    i += 4;
                } else if bytes[i..].starts_with(b"-->") {
                    saw_comment = true;
                    saw_unmatched_comment_end = true;
                    i += 3;
                } else if bytes[i..].starts_with(b"<![CDATA[") {
                    has_content = true;
                    state = MarkupMultilineState::Cdata;
                    i += 9;
                } else if bytes[i..].starts_with(b"]]>") {
                    has_content = true;
                    saw_unmatched_cdata_end = true;
                    i += 3;
                } else if is_jinja && bytes[i..].starts_with(b"{#") {
                    saw_comment = true;
                    state = MarkupMultilineState::JinjaComment;
                    i += 2;
                } else if is_jinja && bytes[i..].starts_with(b"{%") {
                    has_content = true;
                    i = skip_template_tag_end(bytes, i + 2, b"%}").unwrap_or(n);
                } else if is_jinja && bytes[i..].starts_with(b"{{") {
                    has_content = true;
                    i = skip_template_tag_end(bytes, i + 2, b"}}").unwrap_or(n);
                } else if is_hbs && bytes[i..].starts_with(b"{{!--") {
                    saw_comment = true;
                    state = MarkupMultilineState::HbsBlockComment;
                    i += 5;
                } else if is_hbs && bytes[i..].starts_with(b"{{!") {
                    saw_comment = true;
                    state = MarkupMultilineState::HbsComment;
                    i += 3;
                } else if is_hbs && bytes[i..].starts_with(b"{{{") {
                    has_content = true;
                    i = skip_template_tag_end(bytes, i + 3, b"}}}").unwrap_or(n);
                } else if is_hbs && bytes[i..].starts_with(b"{{") {
                    has_content = true;
                    i = skip_template_tag_end(bytes, i + 2, b"}}").unwrap_or(n);
                } else if is_gotmpl && bytes[i..].starts_with(b"{{") {
                    let mut j = i + 2;
                    if j < n && bytes[j] == b'-' {
                        j += 1;
                    }
                    while j < n && matches!(bytes[j], b' ' | b'\t') {
                        j += 1;
                    }
                    if bytes[j..].starts_with(b"/*") {
                        saw_comment = true;
                        state = MarkupMultilineState::GoTplComment;
                        i = j + 2;
                    } else {
                        has_content = true;
                        i = skip_template_tag_end(bytes, i + 2, b"}}").unwrap_or(n);
                    }
                } else if is_php
                    && bytes[i] == b'<'
                    && let Some(tag_len) = crate::classifier::php::match_php_open_tag(&bytes[i..])
                {
                    has_content = true;
                    i += tag_len;
                    let mut in_php_q: Option<u8> = None;
                    let mut closed = false;
                    while i < n {
                        let b = bytes[i];
                        if let Some(q) = in_php_q {
                            if b == b'\\' {
                                i = (i + 2).min(n);
                                continue;
                            }
                            if b == q {
                                in_php_q = None;
                            }
                            i += 1;
                        } else if b == b'\'' || b == b'"' {
                            in_php_q = Some(b);
                            i += 1;
                        } else if bytes[i..].starts_with(b"?>") {
                            i += 2;
                            closed = true;
                            break;
                        } else {
                            i += 1;
                        }
                    }
                    if !closed {
                        break;
                    }
                } else if bytes[i] == b'<'
                    && bytes
                        .get(i + 1)
                        .is_some_and(|b| b.is_ascii_alphabetic() || matches!(b, b'/' | b'!' | b'?'))
                {
                    has_content = true;
                    state = MarkupMultilineState::Tag;
                    in_quote = None;
                    i += 1;
                } else {
                    has_content = true;
                    i += 1;
                }
            }
        }
    }

    let state_out = BlockCommentState::with_markup(state);
    let is_comment_only = saw_comment && !has_content && !line.trim().is_empty();
    let _ = saw_unmatched_cdata_end;
    LineCommentState {
        state_in,
        state_out,
        is_comment_only,
        saw_unmatched_close: saw_unmatched_comment_end,
    }
}

/// Advance GraphQL multi-line `"""..."""` block-string state across one line.
fn scan_graphql_line_state(line: &str, state_in: BlockCommentState) -> LineCommentState {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut state = state_in.graphql;
    let mut saw_doc_or_comment = state == GraphqlBlockStringState::Doc;
    let mut has_code = false;

    while i < len {
        let b = bytes[i];
        if state != GraphqlBlockStringState::None {
            if state == GraphqlBlockStringState::Value {
                has_code = true;
            }
            if b == b'\\' && i + 3 < len && &bytes[i + 1..i + 4] == b"\"\"\"" {
                i += 4;
                continue;
            }
            if i + 2 < len && &bytes[i..i + 3] == b"\"\"\"" {
                state = GraphqlBlockStringState::None;
                i += 3;
                continue;
            }
            i += 1;
            continue;
        }
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'#' {
            saw_doc_or_comment = true;
            break;
        }
        if b == b'"' && i + 2 < len && &bytes[i..i + 3] == b"\"\"\"" {
            if !has_code {
                state = GraphqlBlockStringState::Doc;
                saw_doc_or_comment = true;
            } else {
                state = GraphqlBlockStringState::Value;
                has_code = true;
            }
            i += 3;
            continue;
        }
        has_code = true;
        if b == b'"' {
            i += 1;
            while i < len {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(len);
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        i += 1;
    }

    let is_comment_only = saw_doc_or_comment && !has_code && !line.trim().is_empty();
    LineCommentState {
        state_in,
        state_out: BlockCommentState {
            graphql: state,
            ..BlockCommentState::default()
        },
        is_comment_only,
        saw_unmatched_close: false,
    }
}

/// Match a PHP 7.3+ heredoc/nowdoc closing terminator line: optional leading
/// spaces/tabs, exact `delim`, and a non-identifier boundary. Returns
/// `Some((ws_end, delim_end))`.
pub(crate) fn match_php_heredoc_terminator(line: &str, delim: &[u8]) -> Option<(usize, usize)> {
    let bytes = line.as_bytes();
    let ws_end = bytes
        .iter()
        .take_while(|b| matches!(b, b' ' | b'\t'))
        .count();
    let rest = &bytes[ws_end..];
    if !rest.starts_with(delim) {
        return None;
    }
    let delim_end = ws_end + delim.len();
    let valid_boundary = bytes
        .get(delim_end)
        .is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_');
    valid_boundary.then_some((ws_end, delim_end))
}

fn match_php_heredoc_opener(
    bytes: &[u8],
    start: usize,
) -> Option<([u8; MAX_HEREDOC_DELIM_LEN], u8)> {
    if !bytes[start..].starts_with(b"<<<") {
        return None;
    }
    let n = bytes.len();
    let mut j = start + 3;
    while j < n && matches!(bytes[j], b' ' | b'\t') {
        j += 1;
    }
    let quote = (j < n && matches!(bytes[j], b'\'' | b'"')).then(|| {
        let q = bytes[j];
        j += 1;
        q
    });
    let id_start = j;
    if id_start >= n || !(bytes[id_start].is_ascii_alphabetic() || bytes[id_start] == b'_') {
        return None;
    }
    j += 1;
    while j < n && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
        j += 1;
    }
    let ident = &bytes[id_start..j];
    if ident.is_empty() || ident.len() > MAX_HEREDOC_DELIM_LEN {
        return None;
    }
    if let Some(q) = quote {
        if bytes.get(j) != Some(&q) {
            return None;
        }
        j += 1;
    }
    while j < n && matches!(bytes[j], b' ' | b'\t') {
        j += 1;
    }
    if j != n {
        return None;
    }
    let mut buf = [0u8; MAX_HEREDOC_DELIM_LEN];
    buf[..ident.len()].copy_from_slice(ident);
    Some((buf, ident.len() as u8))
}

/// Scans one line's lexical comment state starting at `state_in`.
pub(crate) fn scan_line_comment_state(
    profile: &LangProfile,
    line: &str,
    state_in: BlockCommentState,
) -> LineCommentState {
    if profile.name == "perl" {
        return scan_perl_line_state(line, state_in);
    }
    if profile.name == "php_code"
        && let PhpMultilineState::Heredoc { delim, len } = state_in.php
    {
        let state_out = if match_php_heredoc_terminator(line, &delim[..len as usize]).is_some() {
            BlockCommentState::default()
        } else {
            state_in
        };
        return LineCommentState {
            state_in,
            state_out,
            is_comment_only: false,
            saw_unmatched_close: false,
        };
    }
    if profile.name == "graphql" {
        return scan_graphql_line_state(line, state_in);
    }
    if profile.is_markup() {
        return scan_markup_line_state(line, state_in, profile.name);
    }
    if profile.name == "jsx" {
        return crate::classifier::jsx::scan_jsx_line_state(line, state_in);
    }
    let bytes = line.as_bytes();
    let len = bytes.len();
    let nested = matches!(profile.name, "rust" | "kotlin");
    let mut depth = state_in.depth;
    let mut is_doc = if depth > 0 { state_in.is_doc } else { false };
    let mut saw_comment = state_in.depth > 0;
    let mut has_code = false;
    let mut saw_unmatched_close = false;
    let mut in_str = false;
    let mut str_char = b'"';
    let mut escaped = false;
    let mut raw_hashes: Option<usize> = None;
    let mut triple_quote = state_in.triple_quote;
    let mut php_out = PhpMultilineState::None;
    let supports_triple_quote = matches!(profile.name, "java" | "kotlin");
    let triple_quote_escapes = profile.name != "kotlin";
    let mut i = 0;

    while i < len {
        let b = bytes[i];

        if triple_quote {
            has_code = true;
            if triple_quote_escapes && b == b'\\' {
                i = (i + 2).min(len);
                continue;
            }
            if bytes[i..].starts_with(b"\"\"\"") {
                triple_quote = false;
                i += 3;
                continue;
            }
            i += 1;
            continue;
        }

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
            if profile.name == "sql" {
                if b == str_char {
                    if i + 1 < len && bytes[i + 1] == str_char {
                        i += 2;
                    } else {
                        in_str = false;
                        i += 1;
                    }
                } else {
                    i += 1;
                }
                continue;
            }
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

        if (profile.line_comment && b == b'/' && i + 1 < len && bytes[i + 1] == b'/')
            || (profile.name == "sql" && b == b'-' && i + 1 < len && bytes[i + 1] == b'-')
        {
            saw_comment = true;
            break;
        }

        if profile.hash_comment
            && b == b'#'
            && !(profile.name == "php_code" && bytes.get(i + 1) == Some(&b'['))
        {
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

        if profile.name == "php_code"
            && bytes[i..].starts_with(b"<<<")
            && let Some((delim, dlen)) = match_php_heredoc_opener(bytes, i)
        {
            php_out = PhpMultilineState::Heredoc { delim, len: dlen };
            break;
        }

        if profile.raw_hash_strings
            && let Some((quote_idx, hashes)) = match_raw_hash_string_start(bytes, i)
        {
            raw_hashes = Some(hashes);
            i = quote_idx + 1;
            continue;
        }

        if supports_triple_quote && bytes[i..].starts_with(b"\"\"\"") {
            triple_quote = true;
            i += 3;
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
        state_out: BlockCommentState {
            depth,
            is_doc,
            perl: PerlMultilineState::None,
            markup: MarkupMultilineState::None,
            jsx: JsxMultilineState::default(),
            graphql: GraphqlBlockStringState::None,
            php: php_out,
            triple_quote,
        },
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
            in_block_comment: state.state_in.depth > 0
                || state.state_in.perl == PerlMultilineState::Pod
                || state.state_in.markup.is_comment()
                || state.state_in.graphql == GraphqlBlockStringState::Doc,
            is_comment_only: state.is_comment_only,
        });
        state_in = state.state_out;
    }
    out
}

/// Advances `state_in` across a single source line for languages with
/// `/* ... */` block comments or Perl multi-line lexical state. Returns
/// `BlockCommentState::default()` immediately otherwise.
pub(crate) fn advance_block_comment_state(
    profile: &LangProfile,
    line: &str,
    state_in: BlockCommentState,
) -> BlockCommentState {
    if !profile.has_multiline_lex_state() {
        return BlockCommentState::default();
    }
    scan_line_comment_state(profile, line, state_in).state_out
}

/// Computes incoming multi-line lexical state for every line of a complete file
/// snapshot, starting at `BlockCommentState::default()`. Returns an empty `Vec`
/// when the language carries no multi-line lexical state.
pub(crate) fn compute_block_comment_states<S: AsRef<str>>(
    profile: &LangProfile,
    lines: &[S],
) -> Vec<BlockCommentState> {
    if !profile.has_multiline_lex_state() {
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
/// file snapshot. When an unmatched closing `*/` (or Perl `=cut`) appears
/// outside strings and line comments, retries with incremented initial plain
/// block-comment depth (or `PerlMultilineState::Pod`) so preceding lines are
/// marked as comments without risking false-positive doc tags.
fn scan_hunk_side_states<S: AsRef<str>>(
    profile: &LangProfile,
    lines: &[S],
) -> Vec<LineCommentState> {
    if profile.name == "perl" || profile.is_markup() {
        let scan = |init: BlockCommentState| {
            let mut out = Vec::with_capacity(lines.len());
            let mut cur_state = init;
            let mut saw_unmatched_close = false;
            for line in lines {
                let state = scan_line_comment_state(profile, line.as_ref(), cur_state);
                saw_unmatched_close |= state.saw_unmatched_close;
                out.push(state);
                cur_state = state.state_out;
            }
            (out, saw_unmatched_close)
        };
        let (first, saw_close) = scan(BlockCommentState::default());
        if saw_close {
            let retry_state = if profile.name == "perl" {
                BlockCommentState::perl_pod()
            } else {
                BlockCommentState::markup_comment()
            };
            return scan(retry_state).0;
        }
        return first;
    }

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
            in_block_comment: state.state_in.depth > 0
                || state.state_in.perl == PerlMultilineState::Pod
                || state.state_in.markup.is_comment()
                || state.state_in.graphql == GraphqlBlockStringState::Doc,
            is_comment_only: state.is_comment_only,
        })
        .collect()
}

/// Computes incoming multi-line lexical states for one side of a diff hunk
/// without a full file snapshot, back-marking lines before unmatched closing
/// `*/` or Perl `=cut`. Returns an empty `Vec` when
/// `!profile.has_multiline_lex_state()`.
pub(crate) fn compute_hunk_block_comment_states<S: AsRef<str>>(
    profile: &LangProfile,
    lines: &[S],
) -> Vec<BlockCommentState> {
    if !profile.has_multiline_lex_state() {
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
    let nested = matches!(profile.name, "rust" | "kotlin");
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

        if profile.hash_comment
            && b == b'#'
            && !(profile.name == "php_code" && bytes.get(i + 1) == Some(&b'['))
        {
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
