//! TUI Domain Types — selection, navigation coordinates, and flat visual row
//! models.

use std::path::{Path, PathBuf};

use diffuse_core::{GroupGlyph, ModSide, notes::DiffCoord, parse::path_display, wire::OutputRow};

/// Which projection of the diff runs is rendered in the (unified) diff grid.
///
/// `Unified` renders every run (`Ctx`, `Del`, `Add`, `MovedSrc`, `MovedTgt`),
/// matching the merged word-diff display. `Left` keeps only context and
/// deletion-like runs (`Ctx | DelLike`), mirroring the left pane of a split
/// view. `Right` keeps only context and addition-like runs (`Ctx | AddLike`),
/// mirroring the right pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ProjectionMode {
    #[default]
    Unified,
    Left,
    Right,
}

/// Effective top-level display mode rendered in the diff viewport.
///
/// Maps `(raw_diff, side_by_side, projection_mode)` to exactly one
/// mutually exclusive visual state so badges and mode-dependent toggles can
/// never disagree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewMode {
    RawDiff,
    SideBySide,
    Unified,
    ProjectLeft,
    ProjectRight,
}

impl ViewMode {
    /// Resolve the active [`ViewMode`] from the component flags.
    #[inline]
    #[must_use]
    pub const fn from_flags(
        raw_diff: bool,
        side_by_side: bool,
        projection: ProjectionMode,
    ) -> Self {
        if raw_diff {
            Self::RawDiff
        } else if side_by_side {
            Self::SideBySide
        } else {
            match projection {
                ProjectionMode::Unified => Self::Unified,
                ProjectionMode::Left => Self::ProjectLeft,
                ProjectionMode::Right => Self::ProjectRight,
            }
        }
    }

    /// Canonical status-bar badge label for this display mode.
    #[inline]
    #[must_use]
    pub const fn badge(self) -> &'static str {
        match self {
            Self::RawDiff => "raw diff",
            Self::SideBySide => "side by side diff",
            Self::Unified => "unified diff",
            Self::ProjectLeft => "left projection",
            Self::ProjectRight => "right projection",
        }
    }

    /// Whether modification rows can be expanded into separate `~-` / `~+`
    /// rows in this view mode. Only [`ViewMode::Unified`] merges both sides
    /// onto one row; raw diff, side-by-side, and single-sided projections
    /// either have no mod rows or already separate/isolate the sides.
    #[inline]
    #[must_use]
    pub const fn allows_mod_expansion(self) -> bool {
        matches!(self, Self::Unified)
    }

    /// Canonical status-bar badge label incorporating global expanded-mod
    /// state when applicable.
    #[inline]
    #[must_use]
    pub const fn badge_with_expanded(self, expanded_diff: bool) -> &'static str {
        if matches!(self, Self::Unified) && expanded_diff {
            "expanded unified diff"
        } else {
            self.badge()
        }
    }
}

/// Context expansion indicator icon displayed in the TUI expand gutter column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HunkExpandIcon {
    /// Upwards filled triangle ("▲"): more context available above this hunk.
    Up,
    /// Downwards filled triangle ("▼"): more context available below this hunk.
    Down,
    /// Filled diamond ("◆"): single-line hunk with context available in both
    /// directions.
    Both,
}

impl HunkExpandIcon {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Up => "▲",
            Self::Down => "▼",
            Self::Both => "◆",
        }
    }

    /// Whether this expansion indicator expands context above the hunk.
    #[inline]
    #[must_use]
    pub const fn expands_above(self) -> bool {
        matches!(self, Self::Up | Self::Both)
    }

    /// Whether this expansion indicator expands context below the hunk.
    #[inline]
    #[must_use]
    pub const fn expands_below(self) -> bool {
        matches!(self, Self::Down | Self::Both)
    }
}

/// Tracks the maximum observed line number and its visual column width.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineNumTracking {
    pub max_num: u32,
    pub width: usize,
}

impl LineNumTracking {
    #[inline]
    pub const fn new(max_num: u32, width: usize) -> Self {
        Self { max_num, width }
    }

    /// Computes the visual column width required for a given maximum line
    /// number and optional explicit override.
    #[inline]
    pub fn compute_width(max_num: u32, explicit: Option<usize>) -> usize {
        if let Some(w) = explicit {
            w.min(diffuse_render::MAX_LINE_NUM_WIDTH)
        } else if max_num > 0 {
            (max_num.ilog10() as usize) + 1
        } else {
            0
        }
    }
}

/// Which diff side a subline selection captures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SelectionSide {
    Old,
    New,
}

impl SelectionSide {
    /// Return the opposing diff side.
    #[inline]
    #[must_use]
    pub const fn flip(self) -> Self {
        match self {
            Self::Old => Self::New,
            Self::New => Self::Old,
        }
    }

    /// Human-readable label shown in the status bar and copy notifications.
    #[inline]
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Old => "old",
            Self::New => "new",
        }
    }
}

/// Logical coordinate inside a diff row's tab-expanded display text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SublinePos {
    pub flat_idx: usize,
    pub vis_col: usize,
}

/// Selection snapping granularity established by click count.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SelectionGranularity {
    Char,
    Word,
    Line,
}

/// Character-, word-, or line-granularity subline selection over one file.
///
/// Column bounds (`anchor_range` / `head_range`) are half-open `[start, end)`
/// display-column ranges inside each row's tab-expanded logical text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SublineSelection {
    pub file_idx: usize,
    pub anchor_flat: usize,
    pub anchor_range: (usize, usize),
    pub head_flat: usize,
    pub head_range: (usize, usize),
    pub side: SelectionSide,
    pub granularity: SelectionGranularity,
    pub dragging: bool,
}

impl SublineSelection {
    /// Normalized inclusive flat-row range `(lo, hi)`.
    #[inline]
    #[must_use]
    pub const fn normalized_row_range(&self) -> (usize, usize) {
        if self.anchor_flat <= self.head_flat {
            (self.anchor_flat, self.head_flat)
        } else {
            (self.head_flat, self.anchor_flat)
        }
    }

    /// Half-open `[start, end)` display-column range selected on `flat_idx`,
    /// or `None` when `flat_idx` lies outside the selection.
    #[inline]
    #[must_use]
    pub fn col_range_for_row(&self, flat_idx: usize) -> Option<(usize, usize)> {
        let (lo, hi) = self.normalized_row_range();
        if flat_idx < lo || flat_idx > hi {
            return None;
        }
        if self.anchor_flat == self.head_flat {
            Some((
                self.anchor_range.0.min(self.head_range.0),
                self.anchor_range.1.max(self.head_range.1),
            ))
        } else if self.anchor_flat < self.head_flat {
            if flat_idx == self.anchor_flat {
                Some((self.anchor_range.0, usize::MAX))
            } else if flat_idx == self.head_flat {
                Some((0, self.head_range.1))
            } else {
                Some((0, usize::MAX))
            }
        } else if flat_idx == self.head_flat {
            Some((self.head_range.0, usize::MAX))
        } else if flat_idx == self.anchor_flat {
            Some((0, self.anchor_range.1))
        } else {
            Some((0, usize::MAX))
        }
    }
}

/// A contiguous line selection within a file, bounded by diff-row
/// coordinates in display order. Each bound carries both the old and new
/// line numbers when the selected rows provide them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub file_idx: usize,
    pub start: DiffCoord,
    pub end: DiffCoord,
}

/// Unique identifier for a modified row within a file, stable across
/// context expansions and collapses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ModRowKey {
    pub file_idx: usize,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
}

impl ModRowKey {
    #[inline]
    pub fn new(file_idx: usize, row: &OutputRow) -> Self {
        Self {
            file_idx,
            old_line: row.old_line,
            new_line: row.new_line,
        }
    }
}

impl Selection {
    /// Whether a row lies within this selection span.
    ///
    /// Delegates to [`DiffCoord::row_in_span`].
    #[inline]
    #[must_use]
    pub fn contains_row(&self, row: &OutputRow) -> bool {
        DiffCoord::row_in_span(row, self.start, self.end)
    }

    /// `file:old 12-new 15`-style location label for the selection span
    /// (plain numbers on the new side, `old` prefix only for pre-image
    /// coordinates).
    #[must_use]
    pub fn loc_label(&self, file_path: &Path) -> String {
        let display = path_display(file_path);
        if self.start == self.end {
            format!("{display}:{}", self.start.label())
        } else {
            format!("{display}:{}-{}", self.start.label(), self.end.label())
        }
    }
}

/// Snapshot of cursor position, coordinate anchor, and vertical screen offset
/// used to retain exact viewport position across full or granular diff reloads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CursorSnapshot {
    pub file_path: PathBuf,
    pub file_idx: usize,
    pub is_file_header: bool,
    pub is_hunk_divider: bool,
    pub hunk_idx: Option<usize>,
    pub target_new: Option<u32>,
    pub target_old: Option<u32>,
    pub screen_y: usize,
}

/// The first flat row of a hunk's content region (the jump target for hunk
/// navigation, mirroring the reference `hunkStarts`).
#[derive(Clone, Copy, Debug)]
pub struct HunkStart {
    pub flat: usize,
    pub file: usize,
    pub hunk: usize,
}

/// A hunk's allocated context envelope (above/below counts),
/// used for the divider `ctx N▲ M▼` counters.
#[derive(Clone, Copy, Debug)]
pub struct HunkMeta {
    pub above: usize,
    pub below: usize,
}

/// The functional role and payload of a flattened visual row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlatRowKind {
    /// File header banner at the top of a file's diff section.
    FileHeader,
    /// Raw hunk header divider (`@@ -lo,count +lo,count @@`) in raw diff mode.
    HunkDivider { hunk_idx: usize },
    /// Diff modification or context line within a hunk, with optional
    /// peer-group border glyph.
    DiffRow {
        hunk_idx: usize,
        row_idx: usize,
        group_glyph: Option<GroupGlyph>,
    },
    /// An expanded modification line half (either Del pre-image or Add
    /// post-image) with its optional peer-group border glyph.
    ExpandedMod {
        hunk_idx: usize,
        row_idx: usize,
        side: ModSide,
        group_glyph: Option<GroupGlyph>,
    },
    /// Trailing gap divider (`──── ▼ N ────`) at the end of a file.
    BottomGapDivider { hunk_idx: usize },
}

/// A flattened visual row within the reviewer viewport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlatRow {
    pub file_idx: usize,
    pub kind: FlatRowKind,
}

impl FlatRow {
    #[inline]
    pub fn file_header(file_idx: usize) -> Self {
        Self {
            file_idx,
            kind: FlatRowKind::FileHeader,
        }
    }

    #[inline]
    pub fn hunk_divider(file_idx: usize, hunk_idx: usize) -> Self {
        Self {
            file_idx,
            kind: FlatRowKind::HunkDivider { hunk_idx },
        }
    }

    #[inline]
    pub fn diff_row(file_idx: usize, hunk_idx: usize, row_idx: usize) -> Self {
        Self::diff_row_with_group_glyph(file_idx, hunk_idx, row_idx, None)
    }

    #[inline]
    pub fn diff_row_with_group_glyph(
        file_idx: usize,
        hunk_idx: usize,
        row_idx: usize,
        group_glyph: Option<GroupGlyph>,
    ) -> Self {
        Self {
            file_idx,
            kind: FlatRowKind::DiffRow {
                hunk_idx,
                row_idx,
                group_glyph,
            },
        }
    }

    #[inline]
    pub fn expanded_mod(
        file_idx: usize,
        hunk_idx: usize,
        row_idx: usize,
        side: ModSide,
        group_glyph: Option<GroupGlyph>,
    ) -> Self {
        Self {
            file_idx,
            kind: FlatRowKind::ExpandedMod {
                hunk_idx,
                row_idx,
                side,
                group_glyph,
            },
        }
    }

    #[inline]
    pub fn bottom_gap(file_idx: usize, hunk_idx: usize) -> Self {
        Self {
            file_idx,
            kind: FlatRowKind::BottomGapDivider { hunk_idx },
        }
    }

    #[inline]
    pub fn hunk_idx(&self) -> Option<usize> {
        match self.kind {
            FlatRowKind::FileHeader => None,
            FlatRowKind::HunkDivider { hunk_idx }
            | FlatRowKind::DiffRow { hunk_idx, .. }
            | FlatRowKind::ExpandedMod { hunk_idx, .. }
            | FlatRowKind::BottomGapDivider { hunk_idx } => Some(hunk_idx),
        }
    }

    #[inline]
    pub fn diff_row_idx(&self) -> Option<usize> {
        match self.kind {
            FlatRowKind::DiffRow { row_idx, .. } | FlatRowKind::ExpandedMod { row_idx, .. } => {
                Some(row_idx)
            }
            _ => None,
        }
    }

    #[inline]
    pub fn mod_side(&self) -> Option<ModSide> {
        match self.kind {
            FlatRowKind::ExpandedMod { side, .. } => Some(side),
            _ => None,
        }
    }

    #[inline]
    pub fn group_glyph(&self) -> Option<GroupGlyph> {
        match self.kind {
            FlatRowKind::ExpandedMod { group_glyph, .. }
            | FlatRowKind::DiffRow { group_glyph, .. } => group_glyph,
            _ => None,
        }
    }

    #[inline]
    pub fn is_file_header(&self) -> bool {
        matches!(self.kind, FlatRowKind::FileHeader)
    }

    #[inline]
    pub fn is_hunk_divider(&self) -> bool {
        matches!(self.kind, FlatRowKind::HunkDivider { .. })
    }

    #[inline]
    pub fn is_bottom_gap_divider(&self) -> bool {
        matches!(self.kind, FlatRowKind::BottomGapDivider { .. })
    }

    #[inline]
    pub fn is_diff_row(&self) -> bool {
        matches!(
            self.kind,
            FlatRowKind::DiffRow { .. } | FlatRowKind::ExpandedMod { .. }
        )
    }

    #[inline]
    pub fn is_expanded_mod(&self) -> bool {
        matches!(self.kind, FlatRowKind::ExpandedMod { .. })
    }
}

/// Sticky hunk divider layout metadata for viewport rendering and hit-testing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StickyHunkInfo {
    pub file_idx: usize,
    pub hunk_idx: usize,
    pub flat_row: usize,
    pub hunk_vis: usize,
    pub hunk_len: usize,
    pub sticky_lines_count: usize,
    pub sticky_start_seg: usize,
}

/// Sticky file header layout metadata for viewport rendering and hit-testing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StickyHeaderInfo {
    pub file_idx: usize,
    pub banner_row: usize,
    pub banner_vis: usize,
    pub banner_len: usize,
    pub sticky_lines_count: usize,
    pub sticky_start_seg: usize,
    pub hunk: Option<StickyHunkInfo>,
}

impl StickyHeaderInfo {
    #[inline]
    pub fn total_sticky_lines(&self) -> usize {
        self.sticky_lines_count + self.hunk.map_or(0, |h| h.sticky_lines_count)
    }

    /// Number of sticky header lines that obscure content above `row_idx`.
    /// When on the file banner itself, 0 lines are sticky; when on the hunk
    /// divider, only the banner lines are sticky.
    #[inline]
    pub fn effective_sticky_lines_for_row(&self, row_idx: usize) -> usize {
        if row_idx == self.banner_row {
            0
        } else if self.hunk.is_some_and(|h| row_idx == h.flat_row) {
            self.sticky_lines_count
        } else {
            self.total_sticky_lines()
        }
    }
}

/// Visual viewport target currently under the mouse pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HoverTarget {
    /// Flat row index in [`crate::app::AppState::flat`].
    pub flat_idx: usize,
    /// Visual segment offset within `flat_idx` (`0..counts[flat_idx]`),
    /// matching [`crate::app::AppState::vis_line`].
    pub vis_line: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_expanded_mod_flat_row_methods() {
        let del = FlatRow::expanded_mod(1, 2, 3, ModSide::Del, Some(GroupGlyph::Top));
        assert!(del.is_diff_row());
        assert!(del.is_expanded_mod());
        assert!(!del.is_file_header());
        assert!(!del.is_hunk_divider());
        assert!(!del.is_bottom_gap_divider());
        assert_eq!(del.hunk_idx(), Some(2));
        assert_eq!(del.diff_row_idx(), Some(3));
        assert_eq!(del.mod_side(), Some(ModSide::Del));
        assert_eq!(del.group_glyph(), Some(GroupGlyph::Top));

        let add = FlatRow::expanded_mod(1, 2, 3, ModSide::Add, Some(GroupGlyph::Bottom));
        assert!(add.is_diff_row());
        assert!(add.is_expanded_mod());
        assert_eq!(add.mod_side(), Some(ModSide::Add));
        assert_eq!(add.group_glyph(), Some(GroupGlyph::Bottom));

        let diff = FlatRow::diff_row(1, 2, 3);
        assert!(diff.is_diff_row());
        assert!(!diff.is_expanded_mod());
        assert_eq!(diff.mod_side(), None);
        assert_eq!(diff.group_glyph(), None);
    }

    #[test]
    fn test_hunk_expand_icon_methods() {
        assert_eq!(HunkExpandIcon::Up.as_str(), "▲");
        assert_eq!(HunkExpandIcon::Down.as_str(), "▼");
        assert_eq!(HunkExpandIcon::Both.as_str(), "◆");
        assert_eq!(
            diffuse_render::display_width(HunkExpandIcon::Up.as_str()),
            1
        );
        assert_eq!(
            diffuse_render::display_width(HunkExpandIcon::Down.as_str()),
            1
        );
        assert_eq!(
            diffuse_render::display_width(HunkExpandIcon::Both.as_str()),
            1
        );

        assert!(HunkExpandIcon::Up.expands_above());
        assert!(!HunkExpandIcon::Up.expands_below());

        assert!(!HunkExpandIcon::Down.expands_above());
        assert!(HunkExpandIcon::Down.expands_below());

        assert!(HunkExpandIcon::Both.expands_above());
        assert!(HunkExpandIcon::Both.expands_below());
    }

    #[test]
    fn test_line_num_tracking_compute_width() {
        assert_eq!(LineNumTracking::compute_width(0, None), 0);
        assert_eq!(LineNumTracking::compute_width(1, None), 1);
        assert_eq!(LineNumTracking::compute_width(9, None), 1);
        assert_eq!(LineNumTracking::compute_width(10, None), 2);
        assert_eq!(LineNumTracking::compute_width(99, None), 2);
        assert_eq!(LineNumTracking::compute_width(100, None), 3);
        assert_eq!(LineNumTracking::compute_width(999, None), 3);
        assert_eq!(LineNumTracking::compute_width(1000, None), 4);
        assert_eq!(LineNumTracking::compute_width(99999, None), 5);

        // Explicit width override
        assert_eq!(LineNumTracking::compute_width(100, Some(5)), 5);
        assert_eq!(LineNumTracking::compute_width(100, Some(0)), 0);
        // Explicit width clamped to MAX_LINE_NUM_WIDTH
        assert_eq!(
            LineNumTracking::compute_width(100, Some(20)),
            diffuse_render::MAX_LINE_NUM_WIDTH
        );
    }
}
