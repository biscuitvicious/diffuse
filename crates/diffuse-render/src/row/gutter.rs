//! Line number padding and coordinate gutter prefix rendering.

use std::{
    fmt::{self, Write},
    str,
};

use super::segment::is_common_only_row;
use crate::{
    ansi::Color,
    core::{
        parse::{PeerGroup, RowKind},
        wire::{GroupGlyph, ModSide, MovSide, OutputRun},
    },
    span::StyledSpan,
    theme::{Cursor, DiffKind, DiffuseTheme, FG_RESET, FocusCategory, StyledColor},
};

/// Maximum line number width in columns.
pub const MAX_LINE_NUM_WIDTH: usize = 16;

/// Default line number width for the one-shot pager.
pub const DEFAULT_PAGER_LINE_NUM_WIDTH: usize = 5;

/// Buffer length needed for formatted line numbers: up to 15 digits plus 3
/// bytes for '…'.
pub const MAX_LINE_NUM_BUF_LEN: usize = 32;

/// UTF-8 ellipsis character (`…`, U+2026, 3 bytes, 1 visual column).
pub const ELLIPSIS: &str = "…";

/// Visual width of the gutter prefix for old and new line number widths.
///
/// When `old_line_width == 0`, old line numbers are collapsed and only the
/// `new_line_width + 2` columns are occupied.
/// When `old_line_width > 0`, the gutter allocates `old_line_width + 1 +
/// new_line_width + 2` columns (including the 1-column space separator between
/// old and new line numbers).
#[inline]
pub const fn dual_gutter_width(old_line_width: usize, new_line_width: usize) -> usize {
    if old_line_width > 0 {
        old_line_width + 1 + new_line_width + 2
    } else {
        new_line_width + 2
    }
}

/// Visual width of the gutter prefix for a single line number width
/// (`line_num_width + 2`).
#[inline]
pub const fn gutter_width(line_num_width: usize) -> usize {
    dual_gutter_width(0, line_num_width)
}

/// Resolve the box-drawing glyph for a grouped row, preferring an explicit
/// `group_glyph` (`┌`/`│`/`└`) and falling back to a slot-derived frame glyph
/// (`Top` for slot 0, `Bottom` for the closing slot, `Mid` otherwise) when only
/// `group` metadata is available (e.g. single-row finder/note previews).
#[inline]
const fn group_group_glyph(
    group: Option<PeerGroup>,
    group_glyph: Option<GroupGlyph>,
) -> Option<GroupGlyph> {
    if let Some(glyph) = group_glyph {
        Some(glyph)
    } else if let Some(g) = group {
        Some(GroupGlyph::for_slot(g.is_first(), g.is_last()))
    } else {
        None
    }
}

/// Resolve the box-drawing glyph string for a grouped row.
#[inline]
const fn group_box_str(
    group: Option<PeerGroup>,
    group_glyph: Option<GroupGlyph>,
) -> Option<&'static str> {
    match group_group_glyph(group, group_glyph) {
        Some(glyph) => Some(glyph.as_str()),
        None => None,
    }
}

/// Resolve the box-drawing glyph string for rows that carry a frame either via
/// an explicit `group_glyph` or via multiline peer-group metadata.
#[inline]
const fn multiline_box_str(
    group: Option<PeerGroup>,
    group_glyph: Option<GroupGlyph>,
) -> Option<&'static str> {
    if let Some(glyph) = group_glyph {
        Some(glyph.as_str())
    } else if let Some(g) = group {
        if g.is_multiline() {
            Some(GroupGlyph::for_slot(g.is_first(), g.is_last()).as_str())
        } else {
            None
        }
    } else {
        None
    }
}

/// The two gutter glyph columns of a moved row: the group box-drawing frame
/// (or a blank when ungrouped), followed by the move glyph (`≈`).
#[inline]
pub const fn mov_glyph(group: Option<PeerGroup>) -> &'static str {
    mov_glyph_with_group(group, None)
}

/// Box-aware variant of [`mov_glyph`].
#[inline]
pub const fn mov_glyph_with_group(
    group: Option<PeerGroup>,
    group_glyph: Option<GroupGlyph>,
) -> &'static str {
    match group_group_glyph(group, group_glyph) {
        Some(GroupGlyph::Top) => "┌≈",
        Some(GroupGlyph::Mid) => "│≈",
        Some(GroupGlyph::Bottom) => "└≈",
        None => " ≈",
    }
}

/// Span twin of [`mov_glyph_with_group`]: the peer-group box frame span (a
/// blank when the row is ungrouped) followed by the move glyph span.
fn mov_glyph_spans(
    group: Option<PeerGroup>,
    group_glyph: Option<GroupGlyph>,
    mov_side: Option<MovSide>,
    theme: &DiffuseTheme,
    bg: Option<Color>,
) -> Vec<StyledSpan> {
    let marker = if let Some(frame) = group_box_str(group, group_glyph) {
        theme.palette[Cursor::Rest][DiffKind::Mod]
            .gutter
            .icon
            .span(frame, bg)
    } else {
        StyledSpan::styled(" ", None, bg)
    };
    let diff_kind = match mov_side {
        Some(MovSide::Tgt) => DiffKind::MovTgt,
        Some(MovSide::Src) | None => DiffKind::MovSrc,
    };
    let glyph = theme.palette[Cursor::Rest][diff_kind]
        .gutter
        .icon
        .span("≈", bg);
    vec![marker, glyph]
}

/// Minimum character width required for each pane individually to enable
/// side-by-side mode by default.
pub const MIN_SIDE_BY_SIDE_PANE_CHARS: usize = 80;

/// Partition `content_width` into `(left_width, right_width)` reserving 1
/// column for the center vertical divider between split dual panes.
#[inline]
pub const fn split_pane_widths(content_width: usize) -> (usize, usize) {
    let avail = content_width.saturating_sub(1);
    let left = avail / 2;
    let right = avail - left;
    (left, right)
}

/// Returns `Some((left_w, right_w))` when a header of visual width
/// `header_width` (measured through its trailing space) fits in both split
/// panes of `content_width`: its final space sits at most flush against the
/// middle divider on the left pane and at most flush against the right edge of
/// the content view on the right pane.
#[inline]
#[must_use]
pub const fn split_header_pane_widths(
    content_width: usize,
    header_width: usize,
) -> Option<(usize, usize)> {
    let (left_w, right_w) = split_pane_widths(content_width);
    if left_w > 0 && right_w > 0 && header_width <= left_w && header_width <= right_w {
        Some((left_w, right_w))
    } else {
        None
    }
}

/// Canonical center vertical divider cell (`│`) between split panes, riding on
/// `bg`.
#[inline]
#[must_use]
pub fn split_divider_span(theme: &DiffuseTheme, bg: Option<Color>) -> StyledSpan {
    let divider_color = theme.palette[Cursor::Rest][DiffKind::Ctx]
        .syntax
        .table_border;
    StyledSpan::styled("│", Some(divider_color), bg)
}

/// Returns true if `content_width` is wide enough that both the left and right
/// panes individually receive at least [`MIN_SIDE_BY_SIDE_PANE_CHARS`] columns.
#[inline]
pub const fn is_wide_enough_for_side_by_side(content_width: usize) -> bool {
    let (left, right) = split_pane_widths(content_width);
    left >= MIN_SIDE_BY_SIDE_PANE_CHARS && right >= MIN_SIDE_BY_SIDE_PANE_CHARS
}

/// Visual widths of the line number prefix gutters for split dual-pane diffs
/// as `(left_gutter_width, right_gutter_width)`.
#[inline]
pub const fn split_gutter_widths(old_line_width: usize, new_line_width: usize) -> (usize, usize) {
    (gutter_width(old_line_width), gutter_width(new_line_width))
}

/// Layout metrics and column budgets for side-by-side (split dual-pane) diffs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SplitPaneLayout {
    /// Overall width of the left (pre-image) pane in columns.
    pub left_w: usize,
    /// Overall width of the right (post-image) pane in columns.
    pub right_w: usize,
    /// Line number gutter width of the left pane in columns.
    pub left_gw: usize,
    /// Line number gutter width of the right pane in columns.
    pub right_gw: usize,
    /// Available text column budget for the left pane (`max(1)`).
    pub left_cols: usize,
    /// Available text column budget for the right pane (`max(1)`).
    pub right_cols: usize,
}

/// Compute the full layout metrics and text column budgets for split dual-pane
/// diffs from total content width and pane line number widths.
#[inline]
pub const fn split_pane_layout(
    content_width: usize,
    old_line_width: usize,
    new_line_width: usize,
) -> SplitPaneLayout {
    let (left_w, right_w) = split_pane_widths(content_width);
    let (left_gw, right_gw) = split_gutter_widths(old_line_width, new_line_width);
    let left_avail = left_w.saturating_sub(left_gw);
    let right_avail = right_w.saturating_sub(right_gw);
    let left_cols = if left_avail > 0 { left_avail } else { 1 };
    let right_cols = if right_avail > 0 { right_avail } else { 1 };
    SplitPaneLayout {
        left_w,
        right_w,
        left_gw,
        right_gw,
        left_cols,
        right_cols,
    }
}

/// Returns whether the left pane displays content for this row.
#[inline]
pub const fn is_left_active(kind: RowKind, mov_side: Option<MovSide>) -> bool {
    match kind {
        RowKind::Ctx | RowKind::Mod | RowKind::Del => true,
        RowKind::Mov => match mov_side {
            Some(MovSide::Src) => true,
            Some(MovSide::Tgt) => false,
            None => true,
        },
        _ => false,
    }
}

/// Returns whether the right pane displays content for this row.
#[inline]
pub const fn is_right_active(kind: RowKind, mov_side: Option<MovSide>) -> bool {
    match kind {
        RowKind::Ctx | RowKind::Mod | RowKind::Add => true,
        RowKind::Mov => match mov_side {
            Some(MovSide::Tgt) => true,
            Some(MovSide::Src) => false,
            None => true,
        },
        _ => false,
    }
}

/// Returns the 2-character gutter glyph string for the left (pre-image) pane of
/// a split row.
#[inline]
pub const fn split_left_glyph(
    kind: RowKind,
    mov_side: Option<MovSide>,
    group: Option<PeerGroup>,
) -> &'static str {
    split_left_glyph_with_group(kind, mov_side, group, None)
}

/// Box-aware variant of [`split_left_glyph`].
#[inline]
pub const fn split_left_glyph_with_group(
    kind: RowKind,
    mov_side: Option<MovSide>,
    group: Option<PeerGroup>,
    group_glyph: Option<GroupGlyph>,
) -> &'static str {
    let grouped = match (group_glyph, group) {
        (Some(_), _) => true,
        (None, Some(g)) => g.is_multiline() || matches!(kind, RowKind::Ctx | RowKind::Mov),
        (None, None) => false,
    };
    if grouped {
        let frame = group_group_glyph(group, group_glyph);
        return match (frame, kind) {
            (Some(GroupGlyph::Top), RowKind::Mod | RowKind::Del) => "┌-",
            (Some(GroupGlyph::Mid), RowKind::Mod | RowKind::Del) => "│-",
            (Some(GroupGlyph::Bottom), RowKind::Mod | RowKind::Del) => "└-",
            (_, RowKind::Mov) if matches!(mov_side, Some(MovSide::Src)) => {
                mov_glyph_with_group(group, group_glyph)
            }
            (Some(GroupGlyph::Top), _) => "┌ ",
            (Some(GroupGlyph::Mid), _) => "│ ",
            (Some(GroupGlyph::Bottom), _) => "└ ",
            (None, _) => "  ",
        };
    }
    match kind {
        RowKind::Mod | RowKind::Del => " -",
        RowKind::Mov if matches!(mov_side, Some(MovSide::Src)) => " ≈",
        _ => "  ",
    }
}

/// Returns the 2-character gutter glyph string for the right (post-image) pane
/// of a split row.
#[inline]
pub const fn split_right_glyph(
    kind: RowKind,
    mov_side: Option<MovSide>,
    group: Option<PeerGroup>,
) -> &'static str {
    split_right_glyph_with_group(kind, mov_side, group, None)
}

/// Box-aware variant of [`split_right_glyph`].
#[inline]
pub const fn split_right_glyph_with_group(
    kind: RowKind,
    mov_side: Option<MovSide>,
    group: Option<PeerGroup>,
    group_glyph: Option<GroupGlyph>,
) -> &'static str {
    let grouped = match (group_glyph, group) {
        (Some(_), _) => true,
        (None, Some(g)) => g.is_multiline() || matches!(kind, RowKind::Ctx | RowKind::Mov),
        (None, None) => false,
    };
    if grouped {
        let frame = group_group_glyph(group, group_glyph);
        return match (frame, kind) {
            (Some(GroupGlyph::Top), RowKind::Mod | RowKind::Add) => "┌+",
            (Some(GroupGlyph::Mid), RowKind::Mod | RowKind::Add) => "│+",
            (Some(GroupGlyph::Bottom), RowKind::Mod | RowKind::Add) => "└+",
            (_, RowKind::Mov) if matches!(mov_side, Some(MovSide::Tgt)) => {
                mov_glyph_with_group(group, group_glyph)
            }
            (Some(GroupGlyph::Top), _) => "┌ ",
            (Some(GroupGlyph::Mid), _) => "│ ",
            (Some(GroupGlyph::Bottom), _) => "└ ",
            (None, _) => "  ",
        };
    }
    match kind {
        RowKind::Mod | RowKind::Add => " +",
        RowKind::Mov if matches!(mov_side, Some(MovSide::Tgt)) => " ≈",
        _ => "  ",
    }
}

/// Static space padding matching line number widths `0..=MAX_LINE_NUM_WIDTH` (0
/// to 16 spaces).
pub const LINE_NUM_SPACES: [&str; MAX_LINE_NUM_WIDTH + 1] = [
    "",
    " ",
    "  ",
    "   ",
    "    ",
    "     ",
    "      ",
    "       ",
    "        ",
    "         ",
    "          ",
    "           ",
    "            ",
    "             ",
    "              ",
    "               ",
    "                ",
];

/// Static space padding matching full gutter widths (`line_num_width + 2`, 2 to
/// 18 spaces).
pub const GUTTER_SPACES: [&str; MAX_LINE_NUM_WIDTH + 1] = [
    "  ",
    "   ",
    "    ",
    "     ",
    "      ",
    "       ",
    "        ",
    "         ",
    "          ",
    "           ",
    "            ",
    "             ",
    "              ",
    "               ",
    "                ",
    "                 ",
    "                  ",
];

/// Static space string covering up to 40 columns for zero-allocation gutter
/// padding and continuation prefixes.
pub const STATIC_SPACES: &str = "                                        ";

/// Returns a static space slice of the requested `width` (up to 40 columns),
/// clamped to 40 if `width` exceeds the static buffer length.
#[inline]
pub fn static_spaces(width: usize) -> &'static str {
    let w = width.min(STATIC_SPACES.len());
    &STATIC_SPACES[..w]
}

#[inline]
fn blank_spaces(width: usize) -> &'static str {
    static_spaces(width)
}

/// Static continuation box prefixes matching `line_num_width` spaces followed
/// by `"│ "`.
pub const GROUP_BOX_PREFIXES: [&str; MAX_LINE_NUM_WIDTH + 1] = [
    "│ ",
    " │ ",
    "  │ ",
    "   │ ",
    "    │ ",
    "     │ ",
    "      │ ",
    "       │ ",
    "        │ ",
    "         │ ",
    "          │ ",
    "           │ ",
    "            │ ",
    "             │ ",
    "              │ ",
    "               │ ",
    "                │ ",
];

/// Static continuation box bottom prefixes matching `line_num_width` spaces
/// followed by `"└ "`.
pub const GROUP_BOX_BOTTOM_PREFIXES: [&str; MAX_LINE_NUM_WIDTH + 1] = [
    "└ ",
    " └ ",
    "  └ ",
    "   └ ",
    "    └ ",
    "     └ ",
    "      └ ",
    "       └ ",
    "        └ ",
    "         └ ",
    "          └ ",
    "           └ ",
    "            └ ",
    "             └ ",
    "              └ ",
    "               └ ",
    "                └ ",
];

/// Format variable-width line numbers into a stack buffer without heap
/// allocation.
///
/// - `0`: returns `""` (hides line numbers).
/// - `1..=16`:
///   - If `num` fits in `width` columns, it is rendered right-aligned with
///     leading spaces.
///   - Otherwise, repeatedly strips the least significant magnitude (`/ 10`)
///     until the remainder fits in `width - 1` columns, rendering the remainder
///     followed by a trailing ellipsis (`…`).
///   - If `num` is `None`, renders `width` spaces.
pub fn format_line_num(
    num: Option<u32>,
    width: usize,
    buf: &mut [u8; MAX_LINE_NUM_BUF_LEN],
) -> &str {
    if width == 0 {
        return "";
    }
    let w = width.min(MAX_LINE_NUM_WIDTH);
    let Some(n) = num else {
        return LINE_NUM_SPACES[w];
    };

    let digits = if n == 0 { 1 } else { (n.ilog10() + 1) as usize };
    if digits <= w {
        buf[..w - digits].fill(b' ');
        let mut val = n;
        for idx in (w - digits..w).rev() {
            buf[idx] = b'0' + (val % 10) as u8;
            val /= 10;
        }
        unsafe { str::from_utf8_unchecked(&buf[..w]) }
    } else {
        let target = w - 1;
        let limit = 10_u64.pow(target as u32);
        let mut rem = n as u64;
        while rem >= limit {
            rem /= 10;
        }
        let mut val = rem;
        for idx in (0..target).rev() {
            buf[idx] = b'0' + (val % 10) as u8;
            val /= 10;
        }
        buf[target..target + ELLIPSIS.len()].copy_from_slice(ELLIPSIS.as_bytes());
        let total_bytes = target + ELLIPSIS.len();
        unsafe { str::from_utf8_unchecked(&buf[..total_bytes]) }
    }
}

/// Generate plain prefix gutter with default pager line number width.
pub fn prefix_of(
    kind: RowKind,
    mov_side: Option<MovSide>,
    group: Option<PeerGroup>,
    new_line: Option<u32>,
    old_line: Option<u32>,
    runs: &[OutputRun],
) -> String {
    prefix_of_with_mod_side_and_width(
        kind,
        mov_side,
        None,
        None,
        group,
        new_line,
        old_line,
        runs,
        DEFAULT_PAGER_LINE_NUM_WIDTH,
    )
}

/// Generate plain prefix gutter with optional expanded mod side and default
/// pager width.
#[allow(clippy::too_many_arguments)]
pub fn prefix_of_with_mod_side(
    kind: RowKind,
    mov_side: Option<MovSide>,
    mod_side: Option<ModSide>,
    group_glyph: Option<GroupGlyph>,
    group: Option<PeerGroup>,
    new_line: Option<u32>,
    old_line: Option<u32>,
    runs: &[OutputRun],
) -> String {
    prefix_of_with_mod_side_and_width(
        kind,
        mov_side,
        mod_side,
        group_glyph,
        group,
        new_line,
        old_line,
        runs,
        DEFAULT_PAGER_LINE_NUM_WIDTH,
    )
}

/// Generate plain prefix gutter with optional expanded mod side and specified
/// line number width.
#[allow(clippy::too_many_arguments)]
pub fn prefix_of_with_mod_side_and_width(
    kind: RowKind,
    mov_side: Option<MovSide>,
    mod_side: Option<ModSide>,
    group_glyph: Option<GroupGlyph>,
    group: Option<PeerGroup>,
    new_line: Option<u32>,
    old_line: Option<u32>,
    runs: &[OutputRun],
    line_num_width: usize,
) -> String {
    prefix_of_with_mod_side_and_widths(
        kind,
        mov_side,
        mod_side,
        group_glyph,
        group,
        new_line,
        old_line,
        runs,
        0,
        line_num_width,
    )
}

/// Generate plain prefix gutter with optional expanded mod side and specified
/// old and new line number widths.
#[allow(clippy::too_many_arguments)]
pub fn prefix_of_with_mod_side_and_widths(
    kind: RowKind,
    mov_side: Option<MovSide>,
    mod_side: Option<ModSide>,
    group_glyph: Option<GroupGlyph>,
    group: Option<PeerGroup>,
    new_line: Option<u32>,
    old_line: Option<u32>,
    runs: &[OutputRun],
    old_line_width: usize,
    new_line_width: usize,
) -> String {
    if old_line_width == 0 {
        let mut buf = [b' '; MAX_LINE_NUM_BUF_LEN];
        if new_line_width == 0 {
            if is_common_only_row(kind, runs) {
                return "  ".to_string();
            }
            if let Some(side) = mod_side {
                let glyph_str = group_glyph.map_or(" ", GroupGlyph::as_str);
                return match side {
                    ModSide::Del => format!("{glyph_str}-"),
                    ModSide::Add => format!("{glyph_str}+"),
                };
            }
            if kind == RowKind::Mov {
                return mov_glyph_with_group(group, group_glyph).to_string();
            }
            if kind == RowKind::Ctx
                && let Some(frame) = group_box_str(group, group_glyph)
            {
                return format!("{frame} ");
            }
            if let Some(frame) = multiline_box_str(group, group_glyph) {
                return match kind {
                    RowKind::Add => format!("{frame}+"),
                    RowKind::Del => format!("{frame}-"),
                    RowKind::Mod => format!("{frame}~"),
                    _ => "  ".to_string(),
                };
            }
            return match kind {
                RowKind::Add => " +".to_string(),
                RowKind::Del => " -".to_string(),
                RowKind::Mod => " ~".to_string(),
                _ => "  ".to_string(),
            };
        }
        if is_common_only_row(kind, runs) {
            return format!("{}  ", format_line_num(new_line, new_line_width, &mut buf));
        }
        if let Some(side) = mod_side {
            let glyph_str = group_glyph.map_or(" ", GroupGlyph::as_str);
            return match side {
                ModSide::Del => format!(
                    "{}{glyph_str}-",
                    format_line_num(old_line, new_line_width, &mut buf)
                ),
                ModSide::Add => format!(
                    "{}{glyph_str}+",
                    format_line_num(new_line, new_line_width, &mut buf)
                ),
            };
        }
        if kind == RowKind::Mov {
            return format!(
                "{}{}",
                format_line_num(new_line.or(old_line), new_line_width, &mut buf),
                mov_glyph_with_group(group, group_glyph)
            );
        }
        if kind == RowKind::Ctx
            && let Some(frame) = group_box_str(group, group_glyph)
        {
            return format!(
                "{}{frame} ",
                format_line_num(new_line.or(old_line), new_line_width, &mut buf)
            );
        }
        if let Some(frame) = multiline_box_str(group, group_glyph) {
            return match kind {
                RowKind::Add => format!(
                    "{}{frame}+",
                    format_line_num(new_line, new_line_width, &mut buf)
                ),
                RowKind::Del => format!(
                    "{}{frame}-",
                    format_line_num(old_line, new_line_width, &mut buf)
                ),
                RowKind::Mod => format!(
                    "{}{frame}~",
                    format_line_num(new_line, new_line_width, &mut buf)
                ),
                _ => format!(
                    "{}  ",
                    format_line_num(new_line.or(old_line), new_line_width, &mut buf)
                ),
            };
        }
        return match kind {
            RowKind::Add => {
                format!("{} +", format_line_num(new_line, new_line_width, &mut buf))
            }
            RowKind::Del => {
                format!("{} -", format_line_num(old_line, new_line_width, &mut buf))
            }
            RowKind::Mod => {
                format!("{} ~", format_line_num(new_line, new_line_width, &mut buf))
            }
            _ => format!(
                "{}  ",
                format_line_num(new_line.or(old_line), new_line_width, &mut buf)
            ),
        };
    }

    let mut old_buf = [b' '; MAX_LINE_NUM_BUF_LEN];
    let mut new_buf = [b' '; MAX_LINE_NUM_BUF_LEN];
    let old_pad = format_line_num(old_line, old_line_width, &mut old_buf);
    let new_pad = format_line_num(new_line, new_line_width, &mut new_buf);
    let blank_old = blank_spaces(old_line_width);
    let blank_new = blank_spaces(new_line_width);

    if is_common_only_row(kind, runs) {
        return format!("{old_pad} {new_pad}  ");
    }
    if let Some(side) = mod_side {
        let glyph_str = group_glyph.map_or(" ", GroupGlyph::as_str);
        return match side {
            ModSide::Del => format!("{old_pad} {blank_new}{glyph_str}-"),
            ModSide::Add => format!("{blank_old} {new_pad}{glyph_str}+"),
        };
    }
    if kind == RowKind::Mov {
        return if mov_side == Some(MovSide::Src) {
            format!(
                "{old_pad} {blank_new}{}",
                mov_glyph_with_group(group, group_glyph)
            )
        } else {
            format!(
                "{blank_old} {new_pad}{}",
                mov_glyph_with_group(group, group_glyph)
            )
        };
    }
    if kind == RowKind::Ctx
        && let Some(frame) = group_box_str(group, group_glyph)
    {
        return format!("{old_pad} {new_pad}{frame} ");
    }
    if let Some(frame) = multiline_box_str(group, group_glyph) {
        return match kind {
            RowKind::Add => format!("{blank_old} {new_pad}{frame}+"),
            RowKind::Del => format!("{old_pad} {blank_new}{frame}-"),
            RowKind::Mod => format!("{old_pad} {new_pad}{frame}~"),
            _ => format!("{old_pad} {new_pad}  "),
        };
    }
    match kind {
        RowKind::Add => format!("{blank_old} {new_pad} +"),
        RowKind::Del => format!("{old_pad} {blank_new} -"),
        RowKind::Mod => format!("{old_pad} {new_pad} ~"),
        _ => format!("{old_pad} {new_pad}  "),
    }
}

/// Plain text gutter prefix for the left (old / pre-image) pane of a split row.
#[inline]
pub fn split_left_prefix_of(
    kind: RowKind,
    mov_side: Option<MovSide>,
    group: Option<PeerGroup>,
    old_line: Option<u32>,
    old_line_width: usize,
) -> String {
    if !is_left_active(kind, mov_side) {
        return static_spaces(gutter_width(old_line_width)).to_string();
    }
    let mut buf = [b' '; MAX_LINE_NUM_BUF_LEN];
    let pad = format_line_num(old_line, old_line_width, &mut buf);
    let glyph = split_left_glyph(kind, mov_side, group);
    format!("{pad}{glyph}")
}

/// Plain text gutter prefix for the right (new / post-image) pane of a split
/// row.
#[inline]
pub fn split_right_prefix_of(
    kind: RowKind,
    mov_side: Option<MovSide>,
    group: Option<PeerGroup>,
    new_line: Option<u32>,
    new_line_width: usize,
) -> String {
    if !is_right_active(kind, mov_side) {
        return static_spaces(gutter_width(new_line_width)).to_string();
    }
    let mut buf = [b' '; MAX_LINE_NUM_BUF_LEN];
    let pad = format_line_num(new_line, new_line_width, &mut buf);
    let glyph = split_right_glyph(kind, mov_side, group);
    format!("{pad}{glyph}")
}

/// Generate the span-native coordinate gutter for an arbitrary line number
/// width: line number plus kind glyph as ordered [`StyledSpan`]s riding on
/// `bg`. When `line_num_width == 0`, line numbers are omitted entirely and only
/// the 2-column kind glyphs / box borders are returned.
#[allow(clippy::too_many_arguments)]
pub fn styled_prefix_spans_with_width(
    kind: RowKind,
    mov_side: Option<MovSide>,
    mod_side: Option<ModSide>,
    group_glyph: Option<GroupGlyph>,
    group: Option<PeerGroup>,
    new_line: Option<u32>,
    old_line: Option<u32>,
    runs: &[OutputRun],
    in_hunk: bool,
    bg: Option<Color>,
    theme: &DiffuseTheme,
    line_num_width: usize,
) -> Vec<StyledSpan> {
    styled_prefix_spans_with_widths(
        kind,
        mov_side,
        mod_side,
        group_glyph,
        group,
        new_line,
        old_line,
        runs,
        in_hunk,
        bg,
        theme,
        0,
        line_num_width,
    )
}

/// Generate the span-native coordinate gutter for specified old and new line
/// number widths: line numbers plus kind glyph as ordered [`StyledSpan`]s
/// riding on `bg`. When `old_line_width == 0`, old line numbers are omitted
/// entirely and only the new line number and kind glyphs are returned.
#[allow(clippy::too_many_arguments)]
pub fn styled_prefix_spans_with_widths(
    kind: RowKind,
    mov_side: Option<MovSide>,
    mod_side: Option<ModSide>,
    group_glyph: Option<GroupGlyph>,
    group: Option<PeerGroup>,
    new_line: Option<u32>,
    old_line: Option<u32>,
    runs: &[OutputRun],
    in_hunk: bool,
    bg: Option<Color>,
    theme: &DiffuseTheme,
    old_line_width: usize,
    new_line_width: usize,
) -> Vec<StyledSpan> {
    styled_prefix_spans_with_widths_for_focus(
        kind,
        mov_side,
        mod_side,
        group_glyph,
        group,
        new_line,
        old_line,
        runs,
        in_hunk.then_some(FocusCategory::Cursor),
        bg,
        theme,
        old_line_width,
        new_line_width,
    )
}

/// Same as [`styled_prefix_spans_with_widths`], resolving hunk gutter colors
/// from `hunk_focus` (`Some(Cursor)` / `Some(Hover)` at [`Cursor::Hunk`], or
/// `None` at [`Cursor::Rest`]).
#[allow(clippy::too_many_arguments)]
pub fn styled_prefix_spans_with_widths_for_focus(
    kind: RowKind,
    mov_side: Option<MovSide>,
    mod_side: Option<ModSide>,
    group_glyph: Option<GroupGlyph>,
    group: Option<PeerGroup>,
    new_line: Option<u32>,
    old_line: Option<u32>,
    runs: &[OutputRun],
    hunk_focus: Option<FocusCategory>,
    bg: Option<Color>,
    theme: &DiffuseTheme,
    old_line_width: usize,
    new_line_width: usize,
) -> Vec<StyledSpan> {
    let palette = theme.palette;
    let (ctx_cat, ctx_cursor) = match hunk_focus {
        Some(cat) => (cat, Cursor::Hunk),
        None => (FocusCategory::Cursor, Cursor::Rest),
    };
    let ctx_num = palette.tier_for(ctx_cat, ctx_cursor)[DiffKind::Ctx]
        .gutter
        .num;
    let movsrc_num = palette[Cursor::Rest][DiffKind::MovSrc].gutter.num;
    let movtgt_num = palette.tier_for(ctx_cat, ctx_cursor)[DiffKind::MovTgt]
        .gutter
        .num;
    let add = &palette[Cursor::Rest][DiffKind::Add].gutter;
    let del = &palette[Cursor::Rest][DiffKind::Del].gutter;
    let r#mod = &palette[Cursor::Rest][DiffKind::Mod].gutter;

    if old_line_width == 0 {
        let mut buf = [b' '; MAX_LINE_NUM_BUF_LEN];
        if is_common_only_row(kind, runs) {
            if new_line_width == 0 {
                return vec![ctx_num.span("  ", bg)];
            }
            let pad = format_line_num(new_line, new_line_width, &mut buf);
            return vec![ctx_num.span(format!("{pad}  "), bg)];
        }
        if let Some(side) = mod_side {
            return match (side, group_glyph) {
                (ModSide::Del, Some(g)) => {
                    if new_line_width == 0 {
                        vec![r#mod.icon.span(g.as_str(), bg), del.icon.span("-", bg)]
                    } else {
                        let pad = format_line_num(old_line, new_line_width, &mut buf);
                        vec![
                            del.num.span(pad, bg),
                            r#mod.icon.span(g.as_str(), bg),
                            del.icon.span("-", bg),
                        ]
                    }
                }
                (ModSide::Del, None) => {
                    if new_line_width == 0 {
                        vec![
                            StyledSpan::styled(" ", Some(del.num.color), bg),
                            del.icon.span("-", bg),
                        ]
                    } else {
                        let pad = format_line_num(old_line, new_line_width, &mut buf);
                        vec![
                            del.num.span(pad, bg),
                            StyledSpan::styled(" ", Some(del.num.color), bg),
                            del.icon.span("-", bg),
                        ]
                    }
                }
                (ModSide::Add, Some(g)) => {
                    if new_line_width == 0 {
                        vec![r#mod.icon.span(g.as_str(), bg), add.icon.span("+", bg)]
                    } else {
                        let pad = format_line_num(new_line, new_line_width, &mut buf);
                        vec![
                            add.num.span(pad, bg),
                            r#mod.icon.span(g.as_str(), bg),
                            add.icon.span("+", bg),
                        ]
                    }
                }
                (ModSide::Add, None) => {
                    if new_line_width == 0 {
                        vec![StyledSpan::styled(" ", None, bg), add.icon.span("+", bg)]
                    } else {
                        let pad = format_line_num(new_line, new_line_width, &mut buf);
                        vec![add.num.span(format!("{pad} "), bg), add.icon.span("+", bg)]
                    }
                }
            };
        }
        if kind == RowKind::Mov {
            let mut spans = if new_line_width == 0 {
                Vec::new()
            } else {
                let pad = format_line_num(new_line.or(old_line), new_line_width, &mut buf);
                if mov_side == Some(MovSide::Src) {
                    vec![movsrc_num.span(pad, bg)]
                } else {
                    vec![movtgt_num.span(pad, bg)]
                }
            };
            spans.extend(mov_glyph_spans(group, group_glyph, mov_side, theme, bg));
            return spans;
        }
        if kind == RowKind::Ctx
            && let Some(frame) = group_box_str(group, group_glyph)
        {
            let mut spans = if new_line_width == 0 {
                Vec::new()
            } else {
                let pad = format_line_num(new_line.or(old_line), new_line_width, &mut buf);
                vec![ctx_num.span(pad, bg)]
            };
            spans.push(r#mod.icon.span(frame, bg));
            spans.push(ctx_num.span(" ", bg));
            return spans;
        }
        if let Some(frame) = multiline_box_str(group, group_glyph) {
            return match kind {
                RowKind::Mod => {
                    if new_line_width == 0 {
                        vec![r#mod.icon.span(format!("{frame}~"), bg)]
                    } else {
                        let pad = format_line_num(new_line, new_line_width, &mut buf);
                        vec![
                            r#mod.num.span(pad, bg),
                            r#mod.icon.span(format!("{frame}~"), bg),
                        ]
                    }
                }
                RowKind::Add => {
                    if new_line_width == 0 {
                        vec![r#mod.icon.span(frame, bg), add.icon.span("+", bg)]
                    } else {
                        let pad = format_line_num(new_line, new_line_width, &mut buf);
                        vec![
                            add.num.span(pad, bg),
                            r#mod.icon.span(frame, bg),
                            add.icon.span("+", bg),
                        ]
                    }
                }
                RowKind::Del => {
                    if new_line_width == 0 {
                        vec![r#mod.icon.span(frame, bg), del.icon.span("-", bg)]
                    } else {
                        let pad = format_line_num(old_line, new_line_width, &mut buf);
                        vec![
                            del.num.span(pad, bg),
                            r#mod.icon.span(frame, bg),
                            del.icon.span("-", bg),
                        ]
                    }
                }
                _ => {
                    if new_line_width == 0 {
                        vec![ctx_num.span("  ", bg)]
                    } else {
                        let pad = format_line_num(new_line.or(old_line), new_line_width, &mut buf);
                        vec![ctx_num.span(format!("{pad}  "), bg)]
                    }
                }
            };
        }
        return match kind {
            RowKind::Del => {
                if new_line_width == 0 {
                    vec![
                        StyledSpan::styled(" ", Some(del.num.color), bg),
                        del.icon.span("-", bg),
                    ]
                } else {
                    let pad = format_line_num(old_line, new_line_width, &mut buf);
                    vec![
                        del.num.span(pad, bg),
                        StyledSpan::styled(" ", Some(del.num.color), bg),
                        del.icon.span("-", bg),
                    ]
                }
            }
            RowKind::Add => {
                if new_line_width == 0 {
                    vec![StyledSpan::styled(" ", None, bg), add.icon.span("+", bg)]
                } else {
                    let pad = format_line_num(new_line, new_line_width, &mut buf);
                    vec![add.num.span(format!("{pad} "), bg), add.icon.span("+", bg)]
                }
            }
            RowKind::Mod => {
                if new_line_width == 0 {
                    vec![StyledSpan::styled(" ", None, bg), r#mod.icon.span("~", bg)]
                } else {
                    let pad = format_line_num(new_line, new_line_width, &mut buf);
                    vec![
                        r#mod.num.span(format!("{pad} "), bg),
                        r#mod.icon.span("~", bg),
                    ]
                }
            }
            _ => {
                if new_line_width == 0 {
                    vec![ctx_num.span("  ", bg)]
                } else {
                    let pad = format_line_num(new_line.or(old_line), new_line_width, &mut buf);
                    vec![ctx_num.span(format!("{pad}  "), bg)]
                }
            }
        };
    }

    let mut old_buf = [b' '; MAX_LINE_NUM_BUF_LEN];
    let mut new_buf = [b' '; MAX_LINE_NUM_BUF_LEN];
    let old_pad = format_line_num(old_line, old_line_width, &mut old_buf);
    let new_pad = format_line_num(new_line, new_line_width, &mut new_buf);

    if is_common_only_row(kind, runs) {
        return vec![ctx_num.span(format!("{old_pad} {new_pad}  "), bg)];
    }

    let pad_before_new = static_spaces(old_line_width + 1);
    let pad_after_old = static_spaces(1 + new_line_width);
    let pad_del_after_old = static_spaces(new_line_width + 2);

    if let Some(side) = mod_side {
        return match (side, group_glyph) {
            (ModSide::Del, Some(g)) => vec![
                del.num.span(old_pad, bg),
                StyledSpan::styled(pad_after_old, Some(del.num.color), bg),
                r#mod.icon.span(g.as_str(), bg),
                del.icon.span("-", bg),
            ],
            (ModSide::Del, None) => vec![
                del.num.span(old_pad, bg),
                StyledSpan::styled(pad_del_after_old, Some(del.num.color), bg),
                del.icon.span("-", bg),
            ],
            (ModSide::Add, Some(g)) => vec![
                StyledSpan::styled(pad_before_new, Some(add.num.color), bg),
                add.num.span(new_pad, bg),
                r#mod.icon.span(g.as_str(), bg),
                add.icon.span("+", bg),
            ],
            (ModSide::Add, None) => vec![
                StyledSpan::styled(pad_before_new, Some(add.num.color), bg),
                add.num.span(format!("{new_pad} "), bg),
                add.icon.span("+", bg),
            ],
        };
    }

    if kind == RowKind::Mov {
        let mut spans = if mov_side == Some(MovSide::Src) {
            vec![
                movsrc_num.span(old_pad, bg),
                StyledSpan::styled(pad_after_old, Some(movsrc_num.color), bg),
            ]
        } else {
            vec![
                StyledSpan::styled(pad_before_new, Some(movtgt_num.color), bg),
                movtgt_num.span(new_pad, bg),
            ]
        };
        spans.extend(mov_glyph_spans(group, group_glyph, mov_side, theme, bg));
        return spans;
    }

    if kind == RowKind::Ctx
        && let Some(frame) = group_box_str(group, group_glyph)
    {
        return vec![
            ctx_num.span(format!("{old_pad} {new_pad}"), bg),
            r#mod.icon.span(frame, bg),
            ctx_num.span(" ", bg),
        ];
    }

    if let Some(frame) = multiline_box_str(group, group_glyph) {
        return match kind {
            RowKind::Mod => vec![
                r#mod.num.span(old_pad, bg),
                StyledSpan::styled(" ", Some(r#mod.num.color), bg),
                r#mod.num.span(new_pad, bg),
                r#mod.icon.span(format!("{frame}~"), bg),
            ],
            RowKind::Add => vec![
                StyledSpan::styled(pad_before_new, Some(add.num.color), bg),
                add.num.span(new_pad, bg),
                r#mod.icon.span(frame, bg),
                add.icon.span("+", bg),
            ],
            RowKind::Del => vec![
                del.num.span(old_pad, bg),
                StyledSpan::styled(pad_after_old, Some(del.num.color), bg),
                r#mod.icon.span(frame, bg),
                del.icon.span("-", bg),
            ],
            _ => vec![ctx_num.span(format!("{old_pad} {new_pad}  "), bg)],
        };
    }
    match kind {
        RowKind::Del => vec![
            del.num.span(old_pad, bg),
            StyledSpan::styled(pad_del_after_old, Some(del.num.color), bg),
            del.icon.span("-", bg),
        ],
        RowKind::Add => vec![
            StyledSpan::styled(pad_before_new, Some(add.num.color), bg),
            add.num.span(format!("{new_pad} "), bg),
            add.icon.span("+", bg),
        ],
        RowKind::Mod => vec![
            r#mod.num.span(old_pad, bg),
            StyledSpan::styled(" ", Some(r#mod.num.color), bg),
            r#mod.num.span(format!("{new_pad} "), bg),
            r#mod.icon.span("~", bg),
        ],
        _ => vec![ctx_num.span(format!("{old_pad} {new_pad}  "), bg)],
    }
}

/// Generate the span-native coordinate gutter: the same
/// gutter (line number plus kind glyph) as ordered [`StyledSpan`]s riding on
/// `bg`, branching identically over groups, kinds, and move sides so the
/// ANSI and Ratatui paths cannot drift apart.
#[allow(clippy::too_many_arguments)]
pub fn styled_prefix_spans(
    kind: RowKind,
    mov_side: Option<MovSide>,
    mod_side: Option<ModSide>,
    group_glyph: Option<GroupGlyph>,
    group: Option<PeerGroup>,
    new_line: Option<u32>,
    old_line: Option<u32>,
    runs: &[OutputRun],
    in_hunk: bool,
    bg: Option<Color>,
    theme: &DiffuseTheme,
) -> Vec<StyledSpan> {
    styled_prefix_spans_with_width(
        kind,
        mov_side,
        mod_side,
        group_glyph,
        group,
        new_line,
        old_line,
        runs,
        in_hunk,
        bg,
        theme,
        DEFAULT_PAGER_LINE_NUM_WIDTH,
    )
}

/// Helper for inactive (blank) split-pane gutter prefixes: draws the enclosing
/// peer-group box frame (`┌ `/`│ `/`└ `) when `box_frame` is present so both
/// split panes have identical vertical frame extent.
fn split_blank_gutter_spans(
    line_width: usize,
    box_frame: Option<&'static str>,
    theme: &DiffuseTheme,
    bg: Option<Color>,
) -> Vec<StyledSpan> {
    if let Some(frame) = box_frame {
        let r#mod = &theme.palette[Cursor::Rest][DiffKind::Mod].gutter;
        if line_width == 0 {
            vec![
                r#mod.icon.span(frame, bg),
                StyledSpan::styled(" ", None, bg),
            ]
        } else {
            vec![
                StyledSpan::styled(static_spaces(line_width), None, bg),
                r#mod.icon.span(frame, bg),
                StyledSpan::styled(" ", None, bg),
            ]
        }
    } else {
        vec![StyledSpan::styled(
            static_spaces(gutter_width(line_width)),
            None,
            bg,
        )]
    }
}

/// Generate styled gutter prefix spans for the left (old / pre-image) pane of a
/// split row.
#[allow(clippy::too_many_arguments)]
pub fn styled_split_left_prefix_spans(
    kind: RowKind,
    mov_side: Option<MovSide>,
    group: Option<PeerGroup>,
    old_line: Option<u32>,
    in_hunk: bool,
    bg: Option<Color>,
    theme: &DiffuseTheme,
    old_line_width: usize,
) -> Vec<StyledSpan> {
    styled_split_left_prefix_spans_with_group_glyph(
        kind,
        mov_side,
        group,
        None,
        old_line,
        in_hunk,
        bg,
        theme,
        old_line_width,
    )
}

/// Box-aware variant of [`styled_split_left_prefix_spans`].
#[allow(clippy::too_many_arguments)]
pub fn styled_split_left_prefix_spans_with_group_glyph(
    kind: RowKind,
    mov_side: Option<MovSide>,
    group: Option<PeerGroup>,
    group_glyph: Option<GroupGlyph>,
    old_line: Option<u32>,
    in_hunk: bool,
    bg: Option<Color>,
    theme: &DiffuseTheme,
    old_line_width: usize,
) -> Vec<StyledSpan> {
    styled_split_left_prefix_spans_with_group_glyph_for_focus(
        kind,
        mov_side,
        group,
        group_glyph,
        old_line,
        in_hunk.then_some(FocusCategory::Cursor),
        bg,
        theme,
        old_line_width,
    )
}

/// Same as [`styled_split_left_prefix_spans_with_group_glyph`], resolving hunk
/// gutter colors from `hunk_focus`.
#[allow(clippy::too_many_arguments)]
pub fn styled_split_left_prefix_spans_with_group_glyph_for_focus(
    kind: RowKind,
    mov_side: Option<MovSide>,
    group: Option<PeerGroup>,
    group_glyph: Option<GroupGlyph>,
    old_line: Option<u32>,
    hunk_focus: Option<FocusCategory>,
    bg: Option<Color>,
    theme: &DiffuseTheme,
    old_line_width: usize,
) -> Vec<StyledSpan> {
    let multiline_frame = if group_glyph.is_some() || group.is_some_and(PeerGroup::is_multiline) {
        group_box_str(group, group_glyph)
    } else {
        None
    };
    if !is_left_active(kind, mov_side) {
        return split_blank_gutter_spans(old_line_width, multiline_frame, theme, bg);
    }
    let palette = theme.palette;
    let (ctx_cat, ctx_cursor) = match hunk_focus {
        Some(cat) => (cat, Cursor::Hunk),
        None => (FocusCategory::Cursor, Cursor::Rest),
    };
    let ctx_num = palette.tier_for(ctx_cat, ctx_cursor)[DiffKind::Ctx]
        .gutter
        .num;
    let del = &palette[Cursor::Rest][DiffKind::Del].gutter;
    let r#mod = &palette[Cursor::Rest][DiffKind::Mod].gutter;

    let mut buf = [b' '; MAX_LINE_NUM_BUF_LEN];
    let pad = format_line_num(old_line, old_line_width, &mut buf);

    if kind == RowKind::Mov && mov_side == Some(MovSide::Src) {
        let movsrc_num = palette[Cursor::Rest][DiffKind::MovSrc].gutter.num;
        let mut spans = vec![movsrc_num.span(pad, bg)];
        spans.extend(mov_glyph_spans(group, group_glyph, mov_side, theme, bg));
        return spans;
    }
    if kind == RowKind::Ctx
        && let Some(frame) = group_box_str(group, group_glyph)
    {
        return vec![
            ctx_num.span(pad, bg),
            r#mod.icon.span(frame, bg),
            ctx_num.span(" ", bg),
        ];
    }
    if let Some(frame) = multiline_frame {
        return match kind {
            RowKind::Mod | RowKind::Del => vec![
                del.num.span(pad, bg),
                r#mod.icon.span(frame, bg),
                del.icon.span("-", bg),
            ],
            _ => vec![ctx_num.span(format!("{pad}  "), bg)],
        };
    }
    match kind {
        RowKind::Ctx => vec![ctx_num.span(format!("{pad}  "), bg)],
        RowKind::Mod | RowKind::Del => vec![
            del.num.span(pad, bg),
            StyledSpan::styled(" ", Some(del.num.color), bg),
            del.icon.span("-", bg),
        ],
        _ => vec![ctx_num.span(format!("{pad}  "), bg)],
    }
}

/// Generate styled gutter prefix spans for the right (new / post-image) pane of
/// a split row.
#[allow(clippy::too_many_arguments)]
pub fn styled_split_right_prefix_spans(
    kind: RowKind,
    mov_side: Option<MovSide>,
    group: Option<PeerGroup>,
    new_line: Option<u32>,
    in_hunk: bool,
    bg: Option<Color>,
    theme: &DiffuseTheme,
    new_line_width: usize,
) -> Vec<StyledSpan> {
    styled_split_right_prefix_spans_with_group_glyph(
        kind,
        mov_side,
        group,
        None,
        new_line,
        in_hunk,
        bg,
        theme,
        new_line_width,
    )
}

/// Box-aware variant of [`styled_split_right_prefix_spans`].
#[allow(clippy::too_many_arguments)]
pub fn styled_split_right_prefix_spans_with_group_glyph(
    kind: RowKind,
    mov_side: Option<MovSide>,
    group: Option<PeerGroup>,
    group_glyph: Option<GroupGlyph>,
    new_line: Option<u32>,
    in_hunk: bool,
    bg: Option<Color>,
    theme: &DiffuseTheme,
    new_line_width: usize,
) -> Vec<StyledSpan> {
    styled_split_right_prefix_spans_with_group_glyph_for_focus(
        kind,
        mov_side,
        group,
        group_glyph,
        new_line,
        in_hunk.then_some(FocusCategory::Cursor),
        bg,
        theme,
        new_line_width,
    )
}

/// Same as [`styled_split_right_prefix_spans_with_group_glyph`], resolving hunk
/// gutter colors from `hunk_focus`.
#[allow(clippy::too_many_arguments)]
pub fn styled_split_right_prefix_spans_with_group_glyph_for_focus(
    kind: RowKind,
    mov_side: Option<MovSide>,
    group: Option<PeerGroup>,
    group_glyph: Option<GroupGlyph>,
    new_line: Option<u32>,
    hunk_focus: Option<FocusCategory>,
    bg: Option<Color>,
    theme: &DiffuseTheme,
    new_line_width: usize,
) -> Vec<StyledSpan> {
    let multiline_frame = if group_glyph.is_some() || group.is_some_and(PeerGroup::is_multiline) {
        group_box_str(group, group_glyph)
    } else {
        None
    };
    if !is_right_active(kind, mov_side) {
        return split_blank_gutter_spans(new_line_width, multiline_frame, theme, bg);
    }
    let palette = theme.palette;
    let (ctx_cat, ctx_cursor) = match hunk_focus {
        Some(cat) => (cat, Cursor::Hunk),
        None => (FocusCategory::Cursor, Cursor::Rest),
    };
    let ctx_num = palette.tier_for(ctx_cat, ctx_cursor)[DiffKind::Ctx]
        .gutter
        .num;
    let add = &palette[Cursor::Rest][DiffKind::Add].gutter;
    let r#mod = &palette[Cursor::Rest][DiffKind::Mod].gutter;

    let mut buf = [b' '; MAX_LINE_NUM_BUF_LEN];
    let pad = format_line_num(new_line, new_line_width, &mut buf);

    if kind == RowKind::Mov && mov_side == Some(MovSide::Tgt) {
        let movtgt_num = palette.tier_for(ctx_cat, ctx_cursor)[DiffKind::MovTgt]
            .gutter
            .num;
        let mut spans = vec![movtgt_num.span(pad, bg)];
        spans.extend(mov_glyph_spans(group, group_glyph, mov_side, theme, bg));
        return spans;
    }
    if kind == RowKind::Ctx
        && let Some(frame) = group_box_str(group, group_glyph)
    {
        return vec![
            ctx_num.span(pad, bg),
            r#mod.icon.span(frame, bg),
            ctx_num.span(" ", bg),
        ];
    }
    if let Some(frame) = multiline_frame {
        return match kind {
            RowKind::Mod | RowKind::Add => vec![
                add.num.span(pad, bg),
                r#mod.icon.span(frame, bg),
                add.icon.span("+", bg),
            ],
            _ => vec![ctx_num.span(format!("{pad}  "), bg)],
        };
    }
    match kind {
        RowKind::Ctx => vec![ctx_num.span(format!("{pad}  "), bg)],
        RowKind::Mod | RowKind::Add => {
            vec![add.num.span(format!("{pad} "), bg), add.icon.span("+", bg)]
        }
        _ => vec![ctx_num.span(format!("{pad}  "), bg)],
    }
}

/// Generate the span-native twin of the wrapped-row continuation prefix
/// using default pager line number width.
pub fn continuation_prefix_spans(bg: Option<Color>) -> Vec<StyledSpan> {
    continuation_prefix_spans_with_width(bg, DEFAULT_PAGER_LINE_NUM_WIDTH)
}

/// Continuation prefix spans for an arbitrary line number width.
pub fn continuation_prefix_spans_with_width(
    bg: Option<Color>,
    line_num_width: usize,
) -> Vec<StyledSpan> {
    let pad = if line_num_width <= MAX_LINE_NUM_WIDTH {
        GUTTER_SPACES[line_num_width]
    } else {
        return vec![StyledSpan::styled(
            " ".repeat(gutter_width(line_num_width)),
            Some(Color::Fixed(242)),
            bg,
        )];
    };
    vec![StyledSpan::styled(pad, Some(Color::Fixed(242)), bg)]
}

#[inline]
const fn continuation_glyph_str(glyph: GroupGlyph) -> &'static str {
    match glyph {
        GroupGlyph::Bottom => "└",
        GroupGlyph::Top | GroupGlyph::Mid => "│",
    }
}

/// Continuation prefix spans taking `GroupGlyph` and `line_num_width` into
/// account.
pub fn continuation_prefix_spans_with_group_glyph_and_width(
    group_glyph: Option<GroupGlyph>,
    theme: &DiffuseTheme,
    bg: Option<Color>,
    line_num_width: usize,
) -> Vec<StyledSpan> {
    continuation_prefix_spans_with_group_glyph_and_widths(group_glyph, theme, bg, 0, line_num_width)
}

/// Continuation prefix spans taking `GroupGlyph` and specified old and new
/// line number widths into account.
pub fn continuation_prefix_spans_with_group_glyph_and_widths(
    group_glyph: Option<GroupGlyph>,
    theme: &DiffuseTheme,
    bg: Option<Color>,
    old_line_width: usize,
    new_line_width: usize,
) -> Vec<StyledSpan> {
    if old_line_width == 0 {
        if let Some(glyph) = group_glyph {
            let glyph_str = continuation_glyph_str(glyph);
            let r#mod = &theme.palette[Cursor::Rest][DiffKind::Mod].gutter;
            if new_line_width == 0 {
                return vec![
                    r#mod.icon.span(glyph_str, bg),
                    StyledSpan::styled(" ", Some(Color::Fixed(242)), bg),
                ];
            }
            return vec![
                StyledSpan::styled(static_spaces(new_line_width), Some(Color::Fixed(242)), bg),
                r#mod.icon.span(glyph_str, bg),
                StyledSpan::styled(" ", Some(Color::Fixed(242)), bg),
            ];
        }
        return continuation_prefix_spans_with_width(bg, new_line_width);
    }

    if let Some(glyph) = group_glyph {
        let glyph_str = continuation_glyph_str(glyph);
        let r#mod = &theme.palette[Cursor::Rest][DiffKind::Mod].gutter;
        let pad_len = old_line_width + 1 + new_line_width;
        vec![
            StyledSpan::styled(static_spaces(pad_len), Some(Color::Fixed(242)), bg),
            r#mod.icon.span(glyph_str, bg),
            StyledSpan::styled(" ", Some(Color::Fixed(242)), bg),
        ]
    } else {
        let total_w = dual_gutter_width(old_line_width, new_line_width);
        vec![StyledSpan::styled(
            static_spaces(total_w),
            Some(Color::Fixed(242)),
            bg,
        )]
    }
}

pub fn continuation_prefix_spans_with_group_glyph(
    group_glyph: Option<GroupGlyph>,
    theme: &DiffuseTheme,
    bg: Option<Color>,
) -> Vec<StyledSpan> {
    continuation_prefix_spans_with_group_glyph_and_width(
        group_glyph,
        theme,
        bg,
        DEFAULT_PAGER_LINE_NUM_WIDTH,
    )
}

/// Continuation prefix plain text taking `GroupGlyph` and `line_num_width`
/// into account.
pub fn continuation_prefix_plain_with_group_glyph_and_width(
    group_glyph: Option<GroupGlyph>,
    line_num_width: usize,
) -> &'static str {
    let idx = line_num_width.min(MAX_LINE_NUM_WIDTH);
    match group_glyph {
        Some(GroupGlyph::Bottom) => GROUP_BOX_BOTTOM_PREFIXES[idx],
        Some(GroupGlyph::Top | GroupGlyph::Mid) => GROUP_BOX_PREFIXES[idx],
        None => GUTTER_SPACES[idx],
    }
}

/// Continuation prefix plain text taking `GroupGlyph` and specified old and
/// new line number widths into account.
pub fn continuation_prefix_plain_with_group_glyph_and_widths(
    group_glyph: Option<GroupGlyph>,
    old_line_width: usize,
    new_line_width: usize,
) -> String {
    if old_line_width == 0 {
        return continuation_prefix_plain_with_group_glyph_and_width(group_glyph, new_line_width)
            .to_string();
    }
    if let Some(glyph) = group_glyph {
        let pad_len = old_line_width + 1 + new_line_width;
        let glyph_str = continuation_glyph_str(glyph);
        format!("{}{glyph_str} ", static_spaces(pad_len))
    } else {
        static_spaces(dual_gutter_width(old_line_width, new_line_width)).to_string()
    }
}

/// Continuation prefix plain text taking `GroupGlyph` into account.
pub fn continuation_prefix_plain_with_group_glyph(group_glyph: Option<GroupGlyph>) -> &'static str {
    continuation_prefix_plain_with_group_glyph_and_width(group_glyph, DEFAULT_PAGER_LINE_NUM_WIDTH)
}

/// Continuation prefix spans for the left pane of a split row.
#[inline]
pub fn styled_split_left_continuation_prefix_spans(
    bg: Option<Color>,
    old_line_width: usize,
) -> Vec<StyledSpan> {
    vec![StyledSpan::styled(
        static_spaces(gutter_width(old_line_width)),
        Some(Color::Fixed(242)),
        bg,
    )]
}

/// Box-aware continuation prefix spans for the left pane of a split row.
#[inline]
pub fn styled_split_left_continuation_prefix_spans_with_group_glyph(
    group_glyph: Option<GroupGlyph>,
    theme: &DiffuseTheme,
    bg: Option<Color>,
    old_line_width: usize,
) -> Vec<StyledSpan> {
    if let Some(g) = group_glyph {
        let r#mod = &theme.palette[Cursor::Rest][DiffKind::Mod].gutter;
        let glyph_str = continuation_glyph_str(g);
        if old_line_width == 0 {
            vec![
                r#mod.icon.span(glyph_str, bg),
                StyledSpan::styled(" ", Some(Color::Fixed(242)), bg),
            ]
        } else {
            vec![
                StyledSpan::styled(static_spaces(old_line_width), Some(Color::Fixed(242)), bg),
                r#mod.icon.span(glyph_str, bg),
                StyledSpan::styled(" ", Some(Color::Fixed(242)), bg),
            ]
        }
    } else {
        styled_split_left_continuation_prefix_spans(bg, old_line_width)
    }
}

/// Continuation prefix spans for the right pane of a split row.
#[inline]
pub fn styled_split_right_continuation_prefix_spans(
    bg: Option<Color>,
    new_line_width: usize,
) -> Vec<StyledSpan> {
    vec![StyledSpan::styled(
        static_spaces(gutter_width(new_line_width)),
        Some(Color::Fixed(242)),
        bg,
    )]
}

/// Box-aware continuation prefix spans for the right pane of a split row.
#[inline]
pub fn styled_split_right_continuation_prefix_spans_with_group_glyph(
    group_glyph: Option<GroupGlyph>,
    theme: &DiffuseTheme,
    bg: Option<Color>,
    new_line_width: usize,
) -> Vec<StyledSpan> {
    styled_split_left_continuation_prefix_spans_with_group_glyph(
        group_glyph,
        theme,
        bg,
        new_line_width,
    )
}

/// Plain text continuation prefix for the left pane of a split row.
#[inline]
pub fn split_left_continuation_prefix_plain(old_line_width: usize) -> &'static str {
    static_spaces(gutter_width(old_line_width))
}

/// Plain text continuation prefix for the right pane of a split row.
#[inline]
pub fn split_right_continuation_prefix_plain(new_line_width: usize) -> &'static str {
    static_spaces(gutter_width(new_line_width))
}

/// Write gutter prefix spans with the exact ANSI gutter spelling: fused
/// SGR attributes spliced into each foreground escape (as
/// [`StyledColor::fg_code`] fuses them), a mid-prefix italic-off after
/// the pad span on deletion-kind prefixes, and a single trailing
/// `FG_RESET` plus italic-off close. Both off-sequences are provable
/// no-ops post-optimization (italic is never on in prefix position), but
/// keeping them preserves pre-optimization byte-identity with
/// prefix builder. Backgrounds are never emitted: the row lead
/// background covers the prefix, as on the ANSI path.
pub fn write_gutter_prefix<W: Write>(
    out: &mut W,
    spans: &[StyledSpan],
    mid_italic_off: bool,
    trailing_italic_off: bool,
) -> fmt::Result {
    let mut emitted_fg = false;
    for (i, span) in spans.iter().enumerate() {
        // Styled prefixes always carry a foreground; plain ones (the
        // unstyled CLI path) emit bare text with no closes, exactly as
        // the ANSI path passes the plain string through untouched.
        let span_fg = span.fg.filter(|color| *color != Color::Primary);
        if let Some(fg) = span_fg {
            let styled = StyledColor {
                color: fg,
                bold: span.bold,
                italic: span.italic,
                dim: span.dim,
                underline: span.underline,
            };
            styled.write_fg(out)?;
            emitted_fg = true;
        }
        out.write_str(&span.text)?;
        if mid_italic_off && i == 0 && span_fg.is_some() {
            out.write_str("\x1b[23m")?;
        }
    }
    if emitted_fg {
        out.write_str(FG_RESET)?;
    }
    if trailing_italic_off && emitted_fg {
        out.write_str("\x1b[23m")?;
    }
    Ok(())
}
