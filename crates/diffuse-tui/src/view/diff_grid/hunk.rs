pub use diffuse_render::{
    DividerArrowCols, hunk_divider_arrow_cols, hunk_divider_content_spans, hunk_divider_spans,
    hunk_divider_text,
};
use ratatui::text::Line;

use crate::{
    core::wire::OutputHunk,
    render::{
        Badge, Cursor, DiffuseTheme, FocusCategory, slice_by_visual_width,
        span::{StyledSpan, slice_spans, spans_width},
        split_divider_span, split_header_pane_widths,
        width::display_width,
    },
    view::span::line_from_spans,
};

/// Width-independent visual end column of the last salient (non-dash,
/// non-whitespace) character in a hunk or bottom-gap divider.
///
/// For any `content_width >= 1`,
/// `divider_salient_width(txt).div_ceil(cw).max(1)`
/// equals [`divider_seg_count`] for dividers whose last salient glyph is
/// single-column (digits, letters, punctuation).
#[must_use]
pub fn divider_salient_width(txt: &str) -> usize {
    let trimmed = txt.trim_end_matches(|c: char| c == '─' || c.is_whitespace());
    display_width(trimmed)
}

/// Visual segment count for a divider text: ceiling division, except a
/// trailing segment holding only bar dashes (no salient content) never
/// wraps alone — as long as the labels fit, the bar is dropped.
#[must_use]
pub fn divider_seg_count(txt: &str, content_width: usize) -> usize {
    let text_cols = content_width.max(1);
    let len = display_width(txt);
    if len == 0 {
        return 1;
    }
    let mut count = len.div_ceil(text_cols);
    while count > 1 {
        let piece = slice_by_visual_width(txt, (count - 1) * text_cols, text_cols);
        if piece.chars().all(|c| c == '─' || c.is_whitespace()) {
            count -= 1;
        } else {
            break;
        }
    }
    count.max(1)
}

/// Build the raw text of a bottom gap divider with format
/// `──── ▼ {hidden_gap} ────`.
pub fn bottom_gap_divider_text(hidden_gap: usize) -> String {
    format!("──── ▼ {hidden_gap} ────")
}

/// Visual column position of the `▼` context-expansion triangle inside a
/// bottom gap divider.
#[must_use]
pub fn bottom_gap_divider_arrow_cols(hidden_gap: usize) -> DividerArrowCols {
    if hidden_gap == 0 {
        return DividerArrowCols::default();
    }
    let txt = bottom_gap_divider_text(hidden_gap);
    DividerArrowCols::from_divider_text(&txt)
}

/// Style one divider span: bold foreground, inheriting the canvas when
/// the asset leaves the background primary.
fn divider_span(text: String, divider: &crate::render::SurfaceColors) -> StyledSpan {
    let mut span = StyledSpan::styled(text, Some(divider.fg), None).with_bold(true);
    if divider.bg != crate::render::Color::Primary {
        span.bg = Some(divider.bg);
    }
    span
}

/// Visual width of a hunk divider through its trailing space (excluding
/// trailing `─` bar padding).
#[must_use]
pub fn hunk_divider_content_width(badge: Badge, hunk: &OutputHunk, hidden_gap: usize) -> usize {
    let txt = hunk_divider_text(badge, hunk, hidden_gap);
    display_width(txt.trim_end_matches('─'))
}

/// Visual width of a bottom-gap divider through its trailing space (excluding
/// trailing `─` bar padding).
#[must_use]
pub fn bottom_gap_divider_content_width(hidden_gap: usize) -> usize {
    display_width(format!("──── ▼ {hidden_gap} "))
}

/// Render a specific visual segment of a hunk header divider as a styled
/// Ratatui [`Line`]: divider text sliced at `seg_start`, padded with the
/// ruler to `content_width`. The direct grid path: no ANSI round-trip.
#[allow(clippy::too_many_arguments)]
pub fn hunk_divider_segment_line(
    badge: Badge,
    hunk: &OutputHunk,
    hidden_gap: usize,
    is_current: bool,
    is_selected: bool,
    seg_start: usize,
    content_width: usize,
    theme: &DiffuseTheme,
) -> Line<'static> {
    let tier = Cursor::from_banner_state(is_selected, is_current);
    hunk_divider_segment_line_for_focus(
        badge,
        hunk,
        hidden_gap,
        FocusCategory::Cursor,
        tier,
        seg_start,
        content_width,
        false,
        theme,
    )
}

/// Same as [`hunk_divider_segment_line`], styling the divider surface from an
/// explicit `(FocusCategory, Cursor)` tier. When `side_by_side` is true and
/// the divider content (through its trailing space) fits in both split panes,
/// duplicates the aligned divider into the right pane separated by `│`.
#[allow(clippy::too_many_arguments)]
pub fn hunk_divider_segment_line_for_focus(
    badge: Badge,
    hunk: &OutputHunk,
    hidden_gap: usize,
    category: FocusCategory,
    tier: Cursor,
    seg_start: usize,
    content_width: usize,
    side_by_side: bool,
    theme: &DiffuseTheme,
) -> Line<'static> {
    let divider = &theme.palette.tier_for(category, tier).hunk_divider;
    let bg = if divider.bg != crate::render::Color::Primary {
        Some(divider.bg)
    } else {
        None
    };

    if side_by_side && seg_start == 0 {
        let content_spans =
            hunk_divider_content_spans(badge, hunk, hidden_gap, divider, &theme.palette.ui, bg);
        let content_w = spans_width(&content_spans);
        if let Some((left_w, right_w)) = split_header_pane_widths(content_width, content_w) {
            let mut out = Vec::with_capacity(content_spans.len() * 2 + 3);
            out.extend(content_spans.iter().cloned());
            if left_w > content_w {
                out.push(divider_span("─".repeat(left_w - content_w), divider));
            }
            out.push(split_divider_span(theme, bg));
            out.extend(content_spans);
            if right_w > content_w {
                out.push(divider_span("─".repeat(right_w - content_w), divider));
            }
            return line_from_spans(out);
        }
    }

    let spans = hunk_divider_spans(badge, hunk, hidden_gap, divider, &theme.palette.ui, bg);
    let total_w = spans_width(&spans);
    if seg_start >= total_w {
        return line_from_spans(vec![divider_span("─".repeat(content_width), divider)]);
    }
    let mut sliced = slice_spans(&spans, seg_start, content_width);
    let piece_w = spans_width(&sliced);
    if piece_w < content_width {
        sliced.push(divider_span("─".repeat(content_width - piece_w), divider));
    }
    line_from_spans(sliced)
}

/// Render a hunk header divider as a styled Ratatui [`Line`] with theme
/// support.
pub fn hunk_divider_line(
    badge: Badge,
    hunk: &OutputHunk,
    hidden_gap: usize,
    is_current: bool,
    content_width: usize,
    theme: &DiffuseTheme,
) -> Line<'static> {
    hunk_divider_segment_line(
        badge,
        hunk,
        hidden_gap,
        is_current,
        false,
        0,
        content_width,
        theme,
    )
}

/// Render a specific visual segment of a bottom gap divider as a styled
/// Ratatui [`Line`]: gap text sliced at `seg_start`, padded with the ruler
/// to `content_width`. The direct grid path: no ANSI round-trip.
pub fn bottom_gap_divider_segment_line(
    hidden_gap: usize,
    is_current: bool,
    is_selected: bool,
    seg_start: usize,
    content_width: usize,
    theme: &DiffuseTheme,
) -> Line<'static> {
    let tier = Cursor::from_banner_state(is_selected, is_current);
    bottom_gap_divider_segment_line_for_focus(
        hidden_gap,
        FocusCategory::Cursor,
        tier,
        seg_start,
        content_width,
        false,
        theme,
    )
}

/// Same as [`bottom_gap_divider_segment_line`], styling the divider surface
/// from an explicit `(FocusCategory, Cursor)` tier. When `side_by_side` is
/// true and the divider content fits in both split panes, duplicates the
/// aligned divider into the right pane separated by `│`.
#[allow(clippy::too_many_arguments)]
pub fn bottom_gap_divider_segment_line_for_focus(
    hidden_gap: usize,
    category: FocusCategory,
    tier: Cursor,
    seg_start: usize,
    content_width: usize,
    side_by_side: bool,
    theme: &DiffuseTheme,
) -> Line<'static> {
    let divider = theme.palette.tier_for(category, tier).hunk_divider;
    let bg = if divider.bg != crate::render::Color::Primary {
        Some(divider.bg)
    } else {
        None
    };

    if side_by_side && seg_start == 0 {
        let content = format!("──── ▼ {hidden_gap} ");
        let content_w = display_width(&content);
        if let Some((left_w, right_w)) = split_header_pane_widths(content_width, content_w) {
            let mut left = content.clone();
            if left_w > content_w {
                left.push_str(&"─".repeat(left_w - content_w));
            }
            let mut right = content;
            if right_w > content_w {
                right.push_str(&"─".repeat(right_w - content_w));
            }
            return line_from_spans(vec![
                divider_span(left, &divider),
                split_divider_span(theme, bg),
                divider_span(right, &divider),
            ]);
        }
    }

    let txt = bottom_gap_divider_text(hidden_gap);
    let total_w = display_width(&txt);
    if seg_start >= total_w {
        return line_from_spans(vec![divider_span("─".repeat(content_width), &divider)]);
    }
    let mut piece = slice_by_visual_width(&txt, seg_start, content_width).into_owned();
    let piece_w = display_width(&piece);
    if piece_w < content_width {
        piece.push_str(&"─".repeat(content_width - piece_w));
    }
    line_from_spans(vec![divider_span(piece, &divider)])
}

/// Render a bottom gap divider as a styled Ratatui [`Line`] with theme support.
pub fn bottom_gap_divider_line(
    hidden_gap: usize,
    is_current: bool,
    is_selected: bool,
    content_width: usize,
    theme: &DiffuseTheme,
) -> Line<'static> {
    bottom_gap_divider_segment_line(hidden_gap, is_current, is_selected, 0, content_width, theme)
}

#[cfg(test)]
mod tests;
