use std::path::Path;

use crate::{
    app::SearchDirection,
    core::{counts::FileCounts, wire::OutputFile},
    render::width::display_width,
};
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};

/// Search overlay state surfaced on the secondary status bar after confirming
/// a search with `Enter`.
#[derive(Debug, Clone, Copy)]
pub struct SearchOverlayStatus<'a> {
    pub direction: SearchDirection,
    pub query: &'a str,
    /// 1-based index of the active match, when at least one match exists.
    pub active_match: Option<usize>,
    pub total_matches: usize,
    /// `true` while a background worker is still scanning unloaded collapsed
    /// files for additional matches.
    pub scanning: bool,
}

/// Parameters for rendering the secondary status bar.
#[derive(Debug, Clone, Copy)]
pub struct StatusBarContext<'a> {
    pub cur_fi: usize,
    pub total_files: usize,
    pub cur_hunk: usize,
    pub total_hunks: usize,
    pub hunk_edit: bool,
    pub view_mode: crate::types::ViewMode,
    pub expanded_diff: bool,
    pub col_offset: usize,
    pub num_buffer: &'a str,
    pub common_prefix: Option<&'a Path>,
    pub width: usize,
    pub is_streaming: bool,
    pub is_expanding_gaps: bool,
    pub streaming_dot: &'a str,
    /// Ephemeral action feedback shown first when present.
    pub status_message: Option<(&'a str, bool)>,
    /// Active find-all search overlay summary, when in `SearchMode::Overlay`.
    pub search_overlay: Option<SearchOverlayStatus<'a>>,
    /// Active subline drag selection side, when dragging in the diff code area.
    pub subline_drag_side: Option<crate::types::SelectionSide>,
    /// Current file (optional; file path and stats render in sticky file
    /// banners).
    pub file: Option<&'a OutputFile>,
    /// Change counts of the current hunk, shown after the hunk badge.
    pub hunk_counts: Option<FileCounts>,
    /// Active theme for status bar styling.
    pub theme: crate::render::DiffuseTheme,
}

/// Render the modal search prompt on the secondary status bar (`/` or `?`,
/// editable query with a visible block cursor at `cursor_col`, plus trailing
/// match counter or hint).
#[allow(clippy::too_many_arguments)]
pub fn search_prompt_bar_line(
    width: usize,
    direction: SearchDirection,
    query: &str,
    cursor_col: usize,
    active_match: Option<usize>,
    total_matches: usize,
    evaluated: bool,
    scanning: bool,
    theme: &crate::render::DiffuseTheme,
) -> Line<'static> {
    let p = &theme.palette.ui;
    let bg = crate::view::to_color(p.status_bar_bg);
    if width == 0 {
        return Line::default();
    }

    let prefix_str = format!(" {}", direction.prefix_char());
    let prefix_w = display_width(&prefix_str);

    let (counter_text, counter_color, counter_bold) = if evaluated {
        if total_matches > 0 {
            let idx = active_match.unwrap_or(1);
            let suffix = if scanning { "…" } else { "" };
            (
                format!("  {idx}/{total_matches}{suffix}"),
                p.header_staged,
                true,
            )
        } else if scanning {
            ("  scanning…".to_string(), p.status_bar_dim, false)
        } else {
            ("  no matches".to_string(), p.count_dels, true)
        }
    } else if !query.is_empty() {
        ("  (Enter to search)".to_string(), p.status_bar_dim, false)
    } else {
        (String::new(), p.status_bar_dim, false)
    };
    let counter_w = display_width(&counter_text);

    // Reserve space for the prefix, at least 1 cell for the cursor, and (when
    // room permits) the trailing match counter.
    let show_counter = !counter_text.is_empty() && width > prefix_w + counter_w + 4;
    let query_budget = if show_counter {
        width.saturating_sub(prefix_w + counter_w)
    } else {
        width.saturating_sub(prefix_w)
    };

    let chars: Vec<char> = query.chars().collect();
    let clamped_cursor = cursor_col.min(chars.len());
    let char_widths: Vec<usize> = chars
        .iter()
        .map(|&ch| {
            let mut b = [0u8; 4];
            display_width(ch.encode_utf8(&mut b))
        })
        .collect();

    // Compute horizontal scroll window so the cursor cell is always visible.
    let mut start_idx = 0usize;
    let cursor_cell_w = if clamped_cursor < char_widths.len() {
        char_widths[clamped_cursor].max(1)
    } else {
        1
    };
    while start_idx < clamped_cursor {
        let used: usize = char_widths[start_idx..clamped_cursor].iter().sum();
        if used + cursor_cell_w <= query_budget {
            break;
        }
        start_idx += 1;
    }

    let mut before = String::new();
    let mut at_cursor = String::new();
    let mut after = String::new();
    let mut used_cols = 0usize;

    for (idx, &ch) in chars.iter().enumerate().skip(start_idx) {
        let cw = char_widths[idx];
        if idx < clamped_cursor {
            if used_cols + cw > query_budget {
                break;
            }
            before.push(ch);
            used_cols += cw;
        } else if idx == clamped_cursor {
            if used_cols + cw.max(1) <= query_budget {
                at_cursor.push(ch);
                used_cols += cw.max(1);
            }
        } else {
            if used_cols + cw > query_budget {
                break;
            }
            after.push(ch);
            used_cols += cw;
        }
    }
    if clamped_cursor == chars.len() && used_cols < query_budget {
        at_cursor.push(' ');
    }

    let mut spans = Vec::new();
    spans.push(Span::styled(
        prefix_str,
        Style::default()
            .fg(crate::view::to_color(p.warning))
            .add_modifier(Modifier::BOLD),
    ));
    if !before.is_empty() {
        spans.push(Span::styled(
            before,
            Style::default().fg(crate::view::to_color(p.status_bar_fg)),
        ));
    }
    if !at_cursor.is_empty() {
        spans.push(Span::styled(
            at_cursor,
            Style::default()
                .fg(crate::view::to_color(p.search_active_fg))
                .bg(crate::view::to_color(p.search_active_bg))
                .add_modifier(Modifier::BOLD),
        ));
    }
    if !after.is_empty() {
        spans.push(Span::styled(
            after,
            Style::default().fg(crate::view::to_color(p.status_bar_fg)),
        ));
    }
    if show_counter {
        let mut style = Style::default().fg(crate::view::to_color(counter_color));
        if counter_bold {
            style = style.add_modifier(Modifier::BOLD);
        }
        spans.push(Span::styled(counter_text, style));
    }

    padded_line(spans, width).style(Style::default().bg(bg))
}

/// Render the secondary status bar as a styled Ratatui [`Line`], consuming
/// the same shared [`status_layout`](crate::view::status_layout) segments as
/// the ANSI path.
pub fn status_bar_line(ctx: StatusBarContext<'_>) -> Line<'static> {
    use crate::view::status_layout::{StatusSegment, status_layout};

    let seg_span = |seg: &StatusSegment| -> Span<'static> {
        let mut style = Style::default().fg(crate::view::to_color(seg.color));
        if seg.bold {
            style = style.add_modifier(Modifier::BOLD);
        }
        Span::styled(seg.text.to_string(), style)
    };

    let layout = status_layout(&ctx);
    if layout.segments.is_empty() {
        return Line::default();
    }
    let spans: Vec<Span<'static>> = layout.segments.iter().map(seg_span).collect();
    let bg = crate::view::to_color(ctx.theme.palette.ui.status_bar_bg);
    padded_line(spans, ctx.width).style(Style::default().bg(bg))
}

/// Pad spans with trailing spaces to `width` and wrap into a [`Line`].
pub fn padded_line(mut spans: Vec<Span<'static>>, width: usize) -> Line<'static> {
    let used_w: usize = spans.iter().map(|s| display_width(&s.content)).sum();
    if used_w < width {
        spans.push(Span::raw(" ".repeat(width - used_w)));
    }
    Line::from(spans)
}

#[cfg(test)]
mod tests;
