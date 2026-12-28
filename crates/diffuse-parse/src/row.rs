//! Unified diff row definitions, classifications, coordinates, and span models.

use std::{borrow::Cow, fmt};

use diffuse_algo::require;
use serde::{Deserialize, Serialize};

/// The semantic classification of a token run in a diff row.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum RunKind {
    Ctx,
    Del,
    Add,
    /// Reflow-moved source text: characters that left this line for peer
    /// rows in the same reflow group. Old-side content, like [`RunKind::Del`],
    /// but explicitly *not* deleted — it survives verbatim elsewhere in the
    /// hunk. Renders struck through in the `movsrc` highlight style (distinct
    /// from genuinely deleted text in the `del` style). See `is_del_like`.
    MovedSrc,
    /// Reflow-moved target text: characters a peer-grouped row shares with
    /// its group — moved in, explicitly not novel. Emitted forward for
    /// peer-grouped additions (the mirror of [`RunKind::MovedSrc`]); also
    /// the image of `MovedSrc` under reversal, which keeps wire reversal
    /// an exact involution. Renders exactly as context. See `is_add_like`.
    MovedTgt,
}

impl RunKind {
    #[inline]
    pub fn sign_char(self) -> char {
        match self {
            RunKind::Ctx => ' ',
            RunKind::Del => '-',
            RunKind::Add => '+',
            RunKind::MovedSrc => '<',
            RunKind::MovedTgt => '>',
        }
    }

    #[inline]
    pub const fn sign_str(self) -> &'static str {
        match self {
            RunKind::Ctx => " ",
            RunKind::Del => "-",
            RunKind::Add => "+",
            RunKind::MovedSrc => "<",
            RunKind::MovedTgt => ">",
        }
    }

    #[inline]
    pub fn from_sign_char(c: char) -> Option<Self> {
        match c {
            ' ' | '_' => Some(RunKind::Ctx),
            '-' => Some(RunKind::Del),
            '+' => Some(RunKind::Add),
            '<' => Some(RunKind::MovedSrc),
            '>' => Some(RunKind::MovedTgt),
            _ => None,
        }
    }

    /// True for old-side change marking: struck-deleted or struck-moved.
    /// Span derivation, wholesale coverage, and forward-projection filters
    /// must treat both identically (moved text still left this line); only
    /// renderers distinguish them.
    #[inline]
    pub fn is_del_like(self) -> bool {
        matches!(self, RunKind::Del | RunKind::MovedSrc)
    }

    /// True for new-side-only content: filled-novel or moved-in. Reverse
    /// (old-side) projections must exclude both.
    #[inline]
    pub fn is_add_like(self) -> bool {
        matches!(self, RunKind::Add | RunKind::MovedTgt)
    }

    pub const fn reverse(self) -> Self {
        match self {
            RunKind::Ctx => RunKind::Ctx,
            RunKind::Del => RunKind::Add,
            RunKind::Add => RunKind::Del,
            RunKind::MovedSrc => RunKind::MovedTgt,
            RunKind::MovedTgt => RunKind::MovedSrc,
        }
    }
}

/// A diff row kind.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Hash)]
#[serde(rename_all = "lowercase")]
pub enum RowKind {
    Add,
    Del,
    Ctx,
    File,
    Mod,
    Mov,
    #[serde(skip_serializing)]
    Sep,
}

impl RowKind {
    pub const fn reverse(self) -> RowKind {
        match self {
            RowKind::Add => RowKind::Del,
            RowKind::Del => RowKind::Add,
            RowKind::Mod => RowKind::Mod,
            RowKind::Mov => RowKind::Mov,
            RowKind::Ctx | RowKind::Sep => RowKind::Ctx,
            RowKind::File => RowKind::File,
        }
    }
}

/// Unique identifier for an irreducible (N -> M) peer reflow group within a
/// hunk.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct GroupId(pub u32);

impl fmt::Display for GroupId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::ops::Deref for GroupId {
    type Target = u32;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// The peer reflow group a diff row belongs to.
///
/// A row carries `Some(group)` when slot alignment placed it in an (N -> M)
/// peer group justified by relocated text (balanced `MovedSrc`/`MovedTgt`
/// runs, which need no `Mod` anchor); otherwise it carries `None` and renders
/// as a standalone row. Every row kind that can fill a slot carries it: the
/// whole-row move halves `MovSrc`/`MovTgt` (a formation can be witnessed by
/// relocations whose only evidence is those two rows) and a `Ctx` that fills a
/// slot (the anchor holds the changes on both of its sides in one group).
#[inline]
const fn is_zero(n: &usize) -> bool {
    *n == 0
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Hash)]
pub struct PeerGroup {
    /// Unique identifier of the irreducible (N -> M) group within a hunk.
    pub id: GroupId,
    /// Slot index of this row within the group alignment (`0..slots`).
    pub slot: usize,
    /// Total slot (row) count in this group (`0` when deserialized from a
    /// legacy persisted snapshot that omitted `"slots"`).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub slots: usize,
    /// Old-side row count (N).
    pub n: usize,
    /// New-side row count (M).
    pub m: usize,
}

impl PeerGroup {
    #[inline]
    pub const fn is_multiline(self) -> bool {
        self.n > 1 || self.m > 1
    }

    #[inline]
    pub const fn is_first(self) -> bool {
        self.slot == 0
    }

    #[inline]
    pub const fn is_last(self) -> bool {
        self.slots > 0 && self.slot + 1 == self.slots
    }

    #[inline]
    pub fn reverse(self) -> Self {
        Self {
            id: self.id,
            slot: self.slot,
            slots: self.slots,
            n: self.m,
            m: self.n,
        }
    }
}

/// A line deletion: (`line_num`, text, moved).
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct DelLine {
    pub num: u32,
    pub text: String,
}

impl DelLine {
    #[inline]
    pub fn new(num: u32, text: impl Into<String>) -> Self {
        require!(num > 0, "line number must be non-zero (1-based)");
        Self {
            num,
            text: text.into(),
        }
    }
}

/// A line addition: (`line_num`, text).
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct AddLine {
    pub num: u32,
    pub text: String,
}

impl AddLine {
    #[inline]
    pub fn new(num: u32, text: impl Into<String>) -> Self {
        require!(num > 0, "line number must be non-zero (1-based)");
        Self {
            num,
            text: text.into(),
        }
    }
}

/// A context line: (`old_pos`, `new_pos`, text).
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct CtxLine {
    pub old_pos: u32,
    pub new_pos: u32,
    pub text: String,
}

impl CtxLine {
    #[inline]
    pub fn new(old_pos: u32, new_pos: u32, text: impl Into<String>) -> Self {
        require!(
            old_pos > 0,
            "old_pos line number must be non-zero (1-based)"
        );
        require!(
            new_pos > 0,
            "new_pos line number must be non-zero (1-based)"
        );
        Self {
            old_pos,
            new_pos,
            text: text.into(),
        }
    }
}

/// Change spans between old and new lines.
#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct Spans {
    pub del: Vec<(usize, usize)>,
    pub add: Vec<(usize, usize)>,
}

impl Spans {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.del.is_empty() && self.add.is_empty()
    }

    #[inline]
    pub fn del_char_len(&self) -> usize {
        self.del.iter().map(|(s, e)| e.saturating_sub(*s)).sum()
    }

    #[inline]
    pub fn add_char_len(&self) -> usize {
        self.add.iter().map(|(s, e)| e.saturating_sub(*s)).sum()
    }

    pub fn reverse(mut self) -> Self {
        std::mem::swap(&mut self.del, &mut self.add);
        self
    }
}

/// A diff row.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Row {
    /// A shared line: identical old and new text with no token change.
    ///
    /// A context row that fills a slot in a peer formation carries that group
    /// and anchors it, holding the changes on both sides of the line together.
    /// The anchor never counts as relocated evidence on its own.
    Ctx {
        line: CtxLine,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<PeerGroup>,
    },
    Del {
        line: DelLine,
        #[serde(default, skip_serializing_if = "Spans::is_empty")]
        spans: Spans,
        #[serde(skip)]
        cached_runs: Vec<(RunKind, String)>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<PeerGroup>,
    },
    Add {
        line: AddLine,
        #[serde(default, skip_serializing_if = "Spans::is_empty")]
        spans: Spans,
        #[serde(skip)]
        cached_runs: Vec<(RunKind, String)>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<PeerGroup>,
    },
    Mod {
        old_line: DelLine,
        new_line: AddLine,
        #[serde(default, skip_serializing_if = "Spans::is_empty")]
        spans: Spans,
        #[serde(skip)]
        cached_runs: Vec<(RunKind, String)>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<PeerGroup>,
    },
    MovSrc {
        line: DelLine,
        #[serde(default, skip_serializing_if = "Spans::is_empty")]
        spans: Spans,
        #[serde(skip)]
        cached_runs: Vec<(RunKind, String)>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<PeerGroup>,
    },
    MovTgt {
        line: AddLine,
        #[serde(default, skip_serializing_if = "Spans::is_empty")]
        spans: Spans,
        #[serde(skip)]
        cached_runs: Vec<(RunKind, String)>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<PeerGroup>,
    },
    #[serde(skip_serializing)]
    Sep(String),
}

impl Row {
    #[inline]
    pub fn mod_row(old_line: DelLine, new_line: AddLine) -> Self {
        Self::Mod {
            old_line,
            new_line,
            spans: Spans::default(),
            cached_runs: Vec::new(),
            group: None,
        }
    }

    /// A context row outside any peer formation. A context row that anchors a
    /// formation is built with [`Row::with_group`].
    #[inline]
    pub fn ctx(line: CtxLine) -> Self {
        Self::Ctx { line, group: None }
    }

    #[inline]
    pub fn mod_with_spans(old_line: DelLine, new_line: AddLine, spans: Spans) -> Self {
        Self::Mod {
            old_line,
            new_line,
            spans,
            cached_runs: Vec::new(),
            group: None,
        }
    }

    #[inline]
    pub fn mod_with_alignment(
        old_line: DelLine,
        new_line: AddLine,
        spans: Spans,
        cached_runs: Vec<(RunKind, String)>,
    ) -> Self {
        Self::Mod {
            old_line,
            new_line,
            spans,
            cached_runs,
            group: None,
        }
    }

    #[inline]
    pub fn del(line: DelLine) -> Self {
        Self::Del {
            line,
            spans: Spans::default(),
            cached_runs: Vec::new(),
            group: None,
        }
    }

    #[inline]
    pub fn add(line: AddLine) -> Self {
        Self::Add {
            line,
            spans: Spans::default(),
            cached_runs: Vec::new(),
            group: None,
        }
    }

    #[inline]
    pub fn mov_src(line: DelLine) -> Self {
        Self::MovSrc {
            line,
            spans: Spans::default(),
            cached_runs: Vec::new(),
            group: None,
        }
    }

    #[inline]
    pub fn mov_tgt(line: AddLine) -> Self {
        Self::MovTgt {
            line,
            spans: Spans::default(),
            cached_runs: Vec::new(),
            group: None,
        }
    }

    #[inline]
    pub fn kind(&self) -> RowKind {
        match self {
            Row::Ctx { .. } | Row::Sep(_) => RowKind::Ctx,
            Row::Del { .. } => RowKind::Del,
            Row::Add { .. } => RowKind::Add,
            Row::Mod { .. } => RowKind::Mod,
            Row::MovSrc { .. } | Row::MovTgt { .. } => RowKind::Mov,
        }
    }

    #[inline]
    pub fn text(&self) -> &str {
        match self {
            Row::Ctx { line: ctx_line, .. } => &ctx_line.text,
            Row::Del { line, .. } => &line.text,
            Row::Add { line, .. } => &line.text,
            Row::Mod { new_line, .. } => &new_line.text,
            Row::MovSrc { line, .. } => &line.text,
            Row::MovTgt { line, .. } => &line.text,
            Row::Sep(s) => s.as_str(),
        }
    }

    #[inline]
    pub fn old_text(&self) -> Option<&str> {
        match self {
            Row::Ctx { line: ctx_line, .. } => Some(&ctx_line.text),
            Row::Del { line, .. } => Some(&line.text),
            Row::Mod { old_line, .. } => Some(&old_line.text),
            Row::MovSrc { line, .. } => Some(&line.text),
            Row::Add { .. } | Row::MovTgt { .. } | Row::Sep(_) => None,
        }
    }

    #[inline]
    pub fn new_text(&self) -> Option<&str> {
        match self {
            Row::Ctx { line: ctx_line, .. } => Some(&ctx_line.text),
            Row::Add { line, .. } => Some(&line.text),
            Row::Mod { new_line, .. } => Some(&new_line.text),
            Row::MovTgt { line, .. } => Some(&line.text),
            Row::Del { .. } | Row::MovSrc { .. } | Row::Sep(_) => None,
        }
    }

    #[inline]
    pub fn old_line(&self) -> Option<u32> {
        match self {
            Row::Ctx { line: ctx_line, .. } => Some(ctx_line.old_pos),
            Row::Del { line, .. } => Some(line.num),
            Row::Mod { old_line, .. } => Some(old_line.num),
            Row::MovSrc { line, .. } => Some(line.num),
            Row::Add { .. } | Row::MovTgt { .. } | Row::Sep(_) => None,
        }
    }

    #[inline]
    pub fn new_line(&self) -> Option<u32> {
        match self {
            Row::Ctx { line: ctx_line, .. } => Some(ctx_line.new_pos),
            Row::Add { line, .. } => Some(line.num),
            Row::Mod { new_line, .. } => Some(new_line.num),
            Row::MovTgt { line, .. } => Some(line.num),
            Row::Del { .. } | Row::MovSrc { .. } | Row::Sep(_) => None,
        }
    }

    #[inline]
    pub fn old_line_num(&self) -> Option<u32> {
        self.old_line()
    }

    #[inline]
    pub fn new_line_num(&self) -> Option<u32> {
        self.new_line()
    }

    #[inline]
    pub fn spans(&self) -> Option<&Spans> {
        match self {
            Row::Mod { spans, .. } => Some(spans),
            Row::MovTgt { spans, .. } if !spans.is_empty() => Some(spans),
            Row::MovSrc { spans, .. } if !spans.is_empty() => Some(spans),
            Row::Add { spans, .. } if !spans.is_empty() => Some(spans),
            Row::Del { spans, .. } if !spans.is_empty() => Some(spans),
            _ => None,
        }
    }

    #[inline]
    pub fn is_moved(&self) -> bool {
        matches!(self, Row::MovSrc { .. } | Row::MovTgt { .. })
    }

    /// Profiled-tape merged runs handed from assemble (`cached_runs`).
    #[inline]
    pub fn cached_runs(&self) -> &[(RunKind, String)] {
        match self {
            Row::Mod { cached_runs, .. } => cached_runs,
            Row::MovTgt { cached_runs, .. } => cached_runs,
            Row::MovSrc { cached_runs, .. } => cached_runs,
            Row::Add { cached_runs, .. } => cached_runs,
            Row::Del { cached_runs, .. } => cached_runs,
            _ => &[],
        }
    }

    /// Peer group membership if slot alignment placed this row in an (N -> M)
    /// peer reflow group. Every row kind that can occupy a slot carries it,
    /// including moved rows and context anchors: a formation can be justified
    /// by whole-row moves whose only evidence sits in the move rows themselves,
    /// and held together by a context row that witnesses nothing by itself.
    #[inline]
    pub fn group(&self) -> Option<PeerGroup> {
        match self {
            Row::Ctx { group, .. } => *group,
            Row::Mod { group, .. } => *group,
            Row::Del { group, .. } => *group,
            Row::Add { group, .. } => *group,
            Row::MovSrc { group, .. } => *group,
            Row::MovTgt { group, .. } => *group,
            _ => None,
        }
    }

    #[inline]
    pub fn set_group(&mut self, new_group: Option<PeerGroup>) {
        match self {
            Row::Ctx { group, .. } => *group = new_group,
            Row::Mod { group, .. } => *group = new_group,
            Row::Del { group, .. } => *group = new_group,
            Row::Add { group, .. } => *group = new_group,
            Row::MovSrc { group, .. } => *group = new_group,
            Row::MovTgt { group, .. } => *group = new_group,
            _ => {}
        }
    }

    /// Attach peer-group membership to a freshly constructed row.
    ///
    /// Every reclassification that keeps a row in its formation slot (a `Mod`
    /// converting to `Ctx`, a `Ctx` splitting into its two sides, a move pair
    /// collapsing into one row) builds the new row with the group it replaces,
    /// so a rewrite cannot silently drop the row out of the formation it
    /// anchors.
    #[inline]
    pub fn with_group(mut self, group: Option<PeerGroup>) -> Self {
        self.set_group(group);
        self
    }

    pub fn reverse(self) -> Self {
        match self {
            Row::Ctx {
                line: ctx_line,
                group,
            } => Row::Ctx {
                line: CtxLine {
                    old_pos: ctx_line.new_pos,
                    new_pos: ctx_line.old_pos,
                    text: ctx_line.text,
                },
                group: group.map(PeerGroup::reverse),
            },
            Row::Del {
                line,
                spans,
                cached_runs,
                group,
            } => Row::Add {
                line: AddLine::new(line.num, line.text),
                spans: spans.reverse(),
                cached_runs: cached_runs
                    .into_iter()
                    .map(|(k, t)| (k.reverse(), t))
                    .collect(),
                group: group.map(PeerGroup::reverse),
            },
            Row::Add {
                line,
                spans,
                cached_runs,
                group,
            } => Row::Del {
                line: DelLine::new(line.num, line.text),
                spans: spans.reverse(),
                cached_runs: cached_runs
                    .into_iter()
                    .map(|(k, t)| (k.reverse(), t))
                    .collect(),
                group: group.map(PeerGroup::reverse),
            },
            Row::Mod {
                old_line,
                new_line,
                spans,
                cached_runs,
                group,
            } => Row::Mod {
                old_line: DelLine::new(new_line.num, new_line.text),
                new_line: AddLine::new(old_line.num, old_line.text),
                spans: spans.reverse(),
                cached_runs: cached_runs
                    .into_iter()
                    .map(|(k, t)| (k.reverse(), t))
                    .collect(),
                group: group.map(PeerGroup::reverse),
            },
            Row::MovSrc {
                line,
                spans,
                cached_runs,
                group,
            } => Row::MovTgt {
                line: AddLine::new(line.num, line.text),
                spans: spans.reverse(),
                cached_runs: cached_runs
                    .into_iter()
                    .map(|(k, t)| (k.reverse(), t))
                    .collect(),
                group: group.map(PeerGroup::reverse),
            },
            Row::MovTgt {
                line,
                spans,
                cached_runs,
                group,
            } => Row::MovSrc {
                line: DelLine::new(line.num, line.text),
                spans: spans.reverse(),
                cached_runs: cached_runs
                    .into_iter()
                    .map(|(k, t)| (k.reverse(), t))
                    .collect(),
                group: group.map(PeerGroup::reverse),
            },
            Row::Sep(s) => Row::Sep(s),
        }
    }
}

/// Format a diff row in canonical structural display form:
/// `{group}{old:>4} {new:>4} {icon}│{runs}`
///
/// Adjacent runs of the same [`RunKind`] are merged without syntax/styling.
/// When a row consists solely of a single merged run whose kind is listed in
/// `unwrapped_kinds` (e.g. plain `Del`, `Add`, `MovSrc`, `MovTgt`, `Ctx`,
/// `File`, `Sep`), that run is written bare; otherwise non-`Ctx` runs are
/// bracketed (`[-…]`, `[+…]`, `[<…]`, `[>…]`).
pub fn fmt_diff_row<'a, I>(
    f: &mut fmt::Formatter<'_>,
    old_line: Option<u32>,
    new_line: Option<u32>,
    group: char,
    icon: char,
    unwrapped_kinds: &[RunKind],
    runs: I,
) -> fmt::Result
where
    I: IntoIterator<Item = (RunKind, &'a str)>,
{
    write!(f, "{group}")?;
    match old_line {
        Some(n) => write!(f, "{n:>4} ")?,
        None => f.write_str("     ")?,
    }
    match new_line {
        Some(n) => write!(f, "{n:>4} ")?,
        None => f.write_str("     ")?,
    }
    write!(f, "{icon}│")?;

    let mut merged: Vec<(RunKind, Cow<'a, str>)> = Vec::new();
    for (kind, text) in runs {
        if text.is_empty() {
            continue;
        }
        if let Some((last_kind, last_text)) = merged.last_mut()
            && *last_kind == kind
        {
            last_text.to_mut().push_str(text);
        } else {
            merged.push((kind, Cow::Borrowed(text)));
        }
    }

    if let [(kind, text)] = merged.as_slice()
        && unwrapped_kinds.contains(kind)
    {
        return write_escaped(f, text);
    }

    for (kind, text) in &merged {
        let open = match kind {
            RunKind::Ctx => None,
            RunKind::Del => Some("[-"),
            RunKind::Add => Some("[+"),
            RunKind::MovedSrc => Some("[<"),
            RunKind::MovedTgt => Some("[>"),
        };
        if let Some(open) = open {
            f.write_str(open)?;
        }
        write_escaped(f, text)?;
        if open.is_some() {
            f.write_str("]")?;
        }
    }
    Ok(())
}

/// Write `text` with literal backslashes (`\\`) and every ASCII control
/// character in backslash-escape form (`\0 \a \b \t \n \v \f \r`, otherwise
/// `\xNN`), so escapes are unambiguous and a displayed row always occupies
/// exactly one line. Other printable ASCII and non-ASCII text pass through
/// unchanged.
fn write_escaped(f: &mut fmt::Formatter<'_>, text: &str) -> fmt::Result {
    let mut start = 0;
    for (i, c) in text.char_indices() {
        if c != '\\' && !c.is_ascii_control() {
            continue;
        }
        f.write_str(&text[start..i])?;
        match c {
            '\\' => f.write_str("\\\\")?,
            '\0' => f.write_str("\\0")?,
            '\x07' => f.write_str("\\a")?,
            '\x08' => f.write_str("\\b")?,
            '\t' => f.write_str("\\t")?,
            '\n' => f.write_str("\\n")?,
            '\x0b' => f.write_str("\\v")?,
            '\x0c' => f.write_str("\\f")?,
            '\r' => f.write_str("\\r")?,
            other => write!(f, "\\x{:02x}", other as u32)?,
        }
        start = i + c.len_utf8();
    }
    f.write_str(&text[start..])
}

/// Single-character peer-group gutter rail for `Display`: `┌` on the opening
/// slot, `└` on the closing slot, `│` on intermediate (or single-slot) rows,
/// and `' '` when ungrouped.
#[inline]
pub const fn peer_group_char(group: Option<PeerGroup>) -> char {
    match group {
        Some(g) if g.is_first() && !g.is_last() => '┌',
        Some(g) if g.is_last() && !g.is_first() => '└',
        Some(_) => '│',
        None => ' ',
    }
}

impl fmt::Display for Row {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let group_char = |g: &Option<PeerGroup>| peer_group_char(*g);
        match self {
            Row::Ctx { line, group } => fmt_diff_row(
                f,
                Some(line.old_pos),
                Some(line.new_pos),
                group_char(group),
                ' ',
                &[RunKind::Ctx],
                [(RunKind::Ctx, line.text.as_str())],
            ),
            Row::Del {
                line,
                cached_runs,
                group,
                ..
            } => {
                if cached_runs.is_empty() {
                    fmt_diff_row(
                        f,
                        Some(line.num),
                        None,
                        group_char(group),
                        '-',
                        &[RunKind::Del],
                        [(RunKind::Del, line.text.as_str())],
                    )
                } else {
                    fmt_diff_row(
                        f,
                        Some(line.num),
                        None,
                        group_char(group),
                        '-',
                        &[RunKind::Del],
                        cached_runs.iter().map(|(k, t)| (*k, t.as_str())),
                    )
                }
            }
            Row::Add {
                line,
                cached_runs,
                group,
                ..
            } => {
                if cached_runs.is_empty() {
                    fmt_diff_row(
                        f,
                        None,
                        Some(line.num),
                        group_char(group),
                        '+',
                        &[RunKind::Add],
                        [(RunKind::Add, line.text.as_str())],
                    )
                } else {
                    fmt_diff_row(
                        f,
                        None,
                        Some(line.num),
                        group_char(group),
                        '+',
                        &[RunKind::Add],
                        cached_runs.iter().map(|(k, t)| (*k, t.as_str())),
                    )
                }
            }
            Row::Mod {
                old_line,
                new_line,
                cached_runs,
                group,
                ..
            } => {
                if !cached_runs.is_empty() {
                    fmt_diff_row(
                        f,
                        Some(old_line.num),
                        Some(new_line.num),
                        group_char(group),
                        '~',
                        &[RunKind::Ctx],
                        cached_runs.iter().map(|(k, t)| (*k, t.as_str())),
                    )
                } else if old_line.text == new_line.text {
                    fmt_diff_row(
                        f,
                        Some(old_line.num),
                        Some(new_line.num),
                        group_char(group),
                        '~',
                        &[RunKind::Ctx],
                        [(RunKind::Ctx, new_line.text.as_str())],
                    )
                } else {
                    fmt_diff_row(
                        f,
                        Some(old_line.num),
                        Some(new_line.num),
                        group_char(group),
                        '~',
                        &[RunKind::Ctx],
                        [
                            (RunKind::Del, old_line.text.as_str()),
                            (RunKind::Add, new_line.text.as_str()),
                        ],
                    )
                }
            }
            Row::MovSrc {
                line,
                cached_runs,
                group,
                ..
            } => {
                if cached_runs.is_empty() {
                    fmt_diff_row(
                        f,
                        Some(line.num),
                        None,
                        group_char(group),
                        '<',
                        &[RunKind::Del, RunKind::MovedSrc, RunKind::Ctx],
                        [(RunKind::Del, line.text.as_str())],
                    )
                } else {
                    fmt_diff_row(
                        f,
                        Some(line.num),
                        None,
                        group_char(group),
                        '<',
                        &[RunKind::Del, RunKind::MovedSrc, RunKind::Ctx],
                        cached_runs.iter().map(|(k, t)| (*k, t.as_str())),
                    )
                }
            }
            Row::MovTgt {
                line,
                cached_runs,
                group,
                ..
            } => {
                if cached_runs.is_empty() {
                    fmt_diff_row(
                        f,
                        None,
                        Some(line.num),
                        group_char(group),
                        '>',
                        &[RunKind::Add, RunKind::MovedTgt, RunKind::Ctx],
                        [(RunKind::Add, line.text.as_str())],
                    )
                } else {
                    fmt_diff_row(
                        f,
                        None,
                        Some(line.num),
                        group_char(group),
                        '>',
                        &[RunKind::Add, RunKind::MovedTgt, RunKind::Ctx],
                        cached_runs.iter().map(|(k, t)| (*k, t.as_str())),
                    )
                }
            }
            Row::Sep(s) => fmt_diff_row(
                f,
                None,
                None,
                'S',
                ' ',
                &[RunKind::Ctx],
                [(RunKind::Ctx, s.as_str())],
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peer_group_wire_shape_has_no_role_tag() {
        let group = PeerGroup {
            id: GroupId(1),
            slot: 2,
            slots: 6,
            n: 5,
            m: 6,
        };
        let json = serde_json::to_string(&group).unwrap();
        assert_eq!(json, r#"{"id":1,"slot":2,"slots":6,"n":5,"m":6}"#);

        // Legacy persisted snapshots (e.g. saved `notes.json`) may omit
        // `"slots"`; deserialization defaults `slots` to 0, omits `"slots":0`
        // on re-encode, and keeps legacy `┌`/`│` display without falsely
        // claiming `is_last()`.
        let legacy_json = r#"{"id":1,"slot":2,"n":5,"m":6}"#;
        let legacy: PeerGroup = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(legacy.slots, 0);
        assert!(!legacy.is_first());
        assert!(!legacy.is_last());
        assert_eq!(peer_group_char(Some(legacy)), '│');
        assert_eq!(serde_json::to_string(&legacy).unwrap(), legacy_json);
    }

    #[test]
    #[should_panic(expected = "line number must be non-zero (1-based)")]
    fn test_del_line_zero_precondition() {
        let _ = DelLine::new(0, "deleted text");
    }

    #[test]
    #[should_panic(expected = "line number must be non-zero (1-based)")]
    fn test_add_line_zero_precondition() {
        let _ = AddLine::new(0, "added text");
    }

    #[test]
    #[should_panic(expected = "old_pos line number must be non-zero (1-based)")]
    fn test_ctx_line_zero_old_pos_precondition() {
        let _ = CtxLine::new(0, 1, "context text");
    }

    #[test]
    #[should_panic(expected = "new_pos line number must be non-zero (1-based)")]
    fn test_ctx_line_zero_new_pos_precondition() {
        let _ = CtxLine::new(1, 0, "context text");
    }

    #[test]
    fn test_row_display_formatting() {
        let top = PeerGroup {
            id: GroupId(1),
            slot: 0,
            slots: 3,
            n: 1,
            m: 3,
        };
        let cont = PeerGroup {
            id: GroupId(1),
            slot: 1,
            slots: 3,
            n: 1,
            m: 3,
        };
        let end = PeerGroup {
            id: GroupId(1),
            slot: 2,
            slots: 3,
            n: 1,
            m: 3,
        };
        let single = PeerGroup {
            id: GroupId(2),
            slot: 0,
            slots: 1,
            n: 1,
            m: 1,
        };
        let grp_top = Some(top);
        let grp_cont = Some(cont);
        let grp_end = Some(end);

        assert_eq!(peer_group_char(None), ' ');
        assert_eq!(peer_group_char(grp_top), '┌');
        assert_eq!(peer_group_char(grp_cont), '│');
        assert_eq!(peer_group_char(grp_end), '└');
        assert_eq!(peer_group_char(Some(single)), '│');
        assert!(top.is_first() && !top.is_last());
        assert!(!cont.is_first() && !cont.is_last());
        assert!(!end.is_first() && end.is_last());
        assert!(single.is_first() && single.is_last());

        // Ctx (plain, blank, grouped middle and closing)
        let ctx = Row::ctx(CtxLine::new(999, 1000, "    fn main() {"));
        assert_eq!(ctx.to_string(), "  999 1000  │    fn main() {");
        let blank_ctx = Row::ctx(CtxLine::new(10, 10, ""));
        assert_eq!(blank_ctx.to_string(), "   10   10  │");
        let grouped_ctx = Row::ctx(CtxLine::new(12, 14, "}")).with_group(grp_cont);
        assert_eq!(grouped_ctx.to_string(), "│  12   14  │}");
        let grouped_end = Row::ctx(CtxLine::new(13, 15, "}")).with_group(grp_end);
        assert_eq!(grouped_end.to_string(), "└  13   15  │}");

        // Del (plain unwrapped, merged same-kind unwrapped, mixed with
        // MovedSrc, all MovedSrc)
        let del = Row::del(DelLine::new(42, "    old();"));
        assert_eq!(del.to_string(), "   42      -│    old();");
        let del_merged = Row::Del {
            line: DelLine::new(42, "ab"),
            spans: Spans::default(),
            cached_runs: vec![
                (RunKind::Del, "a".to_string()),
                (RunKind::Del, String::new()),
                (RunKind::Del, "b".to_string()),
            ],
            group: None,
        };
        assert_eq!(del_merged.to_string(), "   42      -│ab");
        let del_moved = Row::Del {
            line: DelLine::new(42, "let x = foo;"),
            spans: Spans::default(),
            cached_runs: vec![
                (RunKind::Del, "let x = ".to_string()),
                (RunKind::MovedSrc, "foo".to_string()),
                (RunKind::Del, ";".to_string()),
            ],
            group: grp_top,
        };
        assert_eq!(del_moved.to_string(), "┌  42      -│[-let x = ][<foo][-;]");
        let del_all_moved = Row::Del {
            line: DelLine::new(42, "foo"),
            spans: Spans::default(),
            cached_runs: vec![(RunKind::MovedSrc, "foo".to_string())],
            group: grp_cont,
        };
        assert_eq!(del_all_moved.to_string(), "│  42      -│[<foo]");

        // Add (plain unwrapped, mixed with MovedTgt, all MovedTgt)
        let add = Row::add(AddLine::new(7, "    new();"));
        assert_eq!(add.to_string(), "         7 +│    new();");
        let add_moved = Row::Add {
            line: AddLine::new(8, "    fmt,}"),
            spans: Spans::default(),
            cached_runs: vec![
                (RunKind::Add, "    ".to_string()),
                (RunKind::MovedTgt, "fmt".to_string()),
                (RunKind::MovedTgt, ",".to_string()),
                (RunKind::Add, "}".to_string()),
            ],
            group: grp_cont,
        };
        assert_eq!(add_moved.to_string(), "│        8 +│[+    ][>fmt,][+}]");
        let add_all_moved = Row::Add {
            line: AddLine::new(9, "};"),
            spans: Spans::default(),
            cached_runs: vec![(RunKind::MovedTgt, "};".to_string())],
            group: grp_cont,
        };
        assert_eq!(add_all_moved.to_string(), "│        9 +│[>};]");

        // Mod (merged runs, uncached fallback, identical uncached, 5-digit
        // lines)
        let mod_row = Row::Mod {
            old_line: DelLine::new(999, "    if a {"),
            new_line: AddLine::new(1000, "    if b {"),
            spans: Spans::default(),
            cached_runs: vec![
                (RunKind::Ctx, "    ".to_string()),
                (RunKind::Ctx, "if ".to_string()),
                (RunKind::Del, "a".to_string()),
                (RunKind::Add, "b".to_string()),
                (RunKind::Ctx, " {".to_string()),
            ],
            group: grp_top,
        };
        assert_eq!(mod_row.to_string(), "┌ 999 1000 ~│    if [-a][+b] {");

        let mod_uncached = Row::mod_row(DelLine::new(1, "old"), AddLine::new(2, "new"));
        assert_eq!(mod_uncached.to_string(), "    1    2 ~│[-old][+new]");

        let mod_identical_uncached =
            Row::mod_row(DelLine::new(10000, "same"), AddLine::new(10001, "same"));
        assert_eq!(mod_identical_uncached.to_string(), " 10000 10001 ~│same");

        // MovSrc / MovTgt (plain unwrapped and edited)
        let mov_src = Row::MovSrc {
            line: DelLine::new(46, "foo();"),
            spans: Spans::default(),
            cached_runs: Vec::new(),
            group: None,
        };
        assert_eq!(mov_src.to_string(), "   46      <│foo();");
        let mov_src_edited = Row::MovSrc {
            line: DelLine::new(46, "    foo();"),
            spans: Spans::default(),
            cached_runs: vec![
                (RunKind::Del, "    ".to_string()),
                (RunKind::Ctx, "foo();".to_string()),
            ],
            group: grp_top,
        };
        assert_eq!(mov_src_edited.to_string(), "┌  46      <│[-    ]foo();");

        let mov_tgt = Row::MovTgt {
            line: AddLine::new(52, "foo();"),
            spans: Spans::default(),
            cached_runs: Vec::new(),
            group: None,
        };
        assert_eq!(mov_tgt.to_string(), "        52 >│foo();");
        let mov_tgt_edited = Row::MovTgt {
            line: AddLine::new(52, "    foo();"),
            spans: Spans::default(),
            cached_runs: vec![
                (RunKind::Add, "    ".to_string()),
                (RunKind::Ctx, "foo();".to_string()),
            ],
            group: None,
        };
        assert_eq!(mov_tgt_edited.to_string(), "        52 >│[+    ]foo();");

        // Sep
        let sep = Row::Sep("@@ -1,2 +1,3 @@".to_string());
        assert_eq!(sep.to_string(), "S           │@@ -1,2 +1,3 @@");
    }

    #[test]
    fn test_row_display_escapes_ascii_control_chars() {
        // Every ASCII control character and literal backslash is written in
        // backslash-escape form, in bare text and inside bracketed runs alike;
        // other printable ASCII and non-ASCII text pass through untouched.
        let ctx = Row::ctx(CtxLine::new(1, 1, "\0\x07\x08\t\n\x0b\x0c\r\x1b\x7f|\\|→"));
        assert_eq!(
            ctx.to_string(),
            "    1    1  │\\0\\a\\b\\t\\n\\v\\f\\r\\x1b\\x7f|\\\\|→"
        );

        let modified = Row::Mod {
            old_line: DelLine::new(2, "\told"),
            new_line: AddLine::new(2, "\tnew\r"),
            spans: Spans::default(),
            cached_runs: vec![
                (RunKind::Ctx, "\t".to_string()),
                (RunKind::Del, "old".to_string()),
                (RunKind::Add, "new\r".to_string()),
            ],
            group: None,
        };
        assert_eq!(modified.to_string(), "    2    2 ~│\\t[-old][+new\\r]");

        // Uncached Mod fallback and Sep escape too.
        let uncached = Row::mod_row(DelLine::new(3, "a\tb"), AddLine::new(3, "a\nb"));
        assert_eq!(uncached.to_string(), "    3    3 ~│[-a\\tb][+a\\nb]");
        let sep = Row::Sep("\x0c".to_string());
        assert_eq!(sep.to_string(), "S           │\\f");
    }
}
