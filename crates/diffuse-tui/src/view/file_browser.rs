//! Ratatui rendering for the collapsible left-hand file browser pane, its
//! independent scrollbar, and its vertical pane divider.

use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};

use crate::{
    app::geometry::ScrollbarSubcellThumb,
    core::{parse::FileStatus, wire::OutputFile},
    file_browser::{
        FileTreeRow, FileTreeRowKind, compact_change_counts_plain, file_note_badge,
        file_status_marker,
    },
    render::{Cursor, DiffKind, DiffuseTheme, slice_by_visual_width, width::display_width},
    view::to_color,
};

/// Truncate `text` to at most `max_cols` visual columns, appending `…` when
/// truncated.
fn truncate_with_ellipsis(text: &str, max_cols: usize) -> String {
    if max_cols == 0 {
        return String::new();
    }
    if display_width(text) <= max_cols {
        return text.to_string();
    }
    if max_cols == 1 {
        return "…".to_string();
    }
    let prefix = slice_by_visual_width(text, 0, max_cols - 1);
    format!("{prefix}…")
}

/// Resolve the status marker foreground color for a file row.
fn file_status_color(status: FileStatus, theme: &DiffuseTheme) -> ratatui::style::Color {
    let ui = &theme.palette.ui;
    let c = match status {
        FileStatus::Added | FileStatus::Untracked => ui.count_adds,
        FileStatus::Deleted => ui.count_dels,
        FileStatus::Modified => ui.count_mods,
        FileStatus::Renamed => ui.count_movs,
        FileStatus::ModeChanged => ui.warning,
        FileStatus::Unmodified => ui.status_bar_dim,
    };
    to_color(c)
}

/// Render visible rows of the file browser tree for a viewport of height
/// `height` and content width `content_w`.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn file_browser_lines(
    rows: &[FileTreeRow],
    files: &[OutputFile],
    scroll: usize,
    height: usize,
    content_w: usize,
    current_file_idx: usize,
    hover_tree_idx: Option<usize>,
    theme: &DiffuseTheme,
) -> Vec<Line<'static>> {
    let ui = &theme.palette.ui;
    let base_bg = to_color(ui.bg_base);
    let sel_bg = to_color(theme.palette[Cursor::Row][DiffKind::Ctx].surface.bg);
    let hover_bg = to_color(theme.palette.hover(Cursor::Row)[DiffKind::Ctx].surface.bg);
    let dir_fg = to_color(ui.header_prefix);
    let file_fg = to_color(ui.modal_text);
    let sel_fg = to_color(ui.text);

    let mut lines = Vec::with_capacity(height);
    for vis_row in 0..height {
        let tree_idx = scroll + vis_row;
        let Some(row) = rows.get(tree_idx) else {
            lines.push(Line::from(Span::styled(
                " ".repeat(content_w),
                Style::default().bg(base_bg),
            )));
            continue;
        };

        let indent_w = (1 + row.depth * 2).min(content_w);
        let indent = " ".repeat(indent_w);

        match &row.kind {
            FileTreeRowKind::Dir { name } => {
                let is_hovered = hover_tree_idx == Some(tree_idx);
                let row_bg = if is_hovered { hover_bg } else { base_bg };
                let raw = format!("{name}/");
                let avail = content_w.saturating_sub(indent_w + 1);
                let shown = truncate_with_ellipsis(&raw, avail);
                let used = indent_w + display_width(&shown);
                let trail = " ".repeat(content_w.saturating_sub(used));
                lines.push(Line::from(vec![
                    Span::styled(indent, Style::default().bg(row_bg)),
                    Span::styled(shown, Style::default().fg(dir_fg).bg(row_bg)),
                    Span::styled(trail, Style::default().bg(row_bg)),
                ]));
            }
            FileTreeRowKind::File { file_idx, name } => {
                let is_selected = *file_idx == current_file_idx;
                let is_hovered = hover_tree_idx == Some(tree_idx);
                let row_bg = if is_selected {
                    sel_bg
                } else if is_hovered {
                    hover_bg
                } else {
                    base_bg
                };

                let file = files.get(*file_idx);
                let status = file.map_or(FileStatus::Modified, |f| f.status);
                let marker = file_status_marker(status);
                let marker_fg = file_status_color(status, theme);

                let mut spans: Vec<Span<'static>> = Vec::with_capacity(8);
                spans.push(Span::styled(indent, Style::default().bg(row_bg)));
                let mut prefix_used = indent_w;

                if prefix_used + 2 <= content_w {
                    spans.push(Span::styled(
                        marker,
                        Style::default()
                            .fg(marker_fg)
                            .bg(row_bg)
                            .add_modifier(Modifier::BOLD),
                    ));
                    spans.push(Span::styled(" ", Style::default().bg(row_bg)));
                    prefix_used += 2;
                }

                // Leave 1 trailing right-pad space when room allows.
                let right_pad = usize::from(content_w > prefix_used + 1);
                let body_budget = content_w.saturating_sub(prefix_used + right_pad);
                let name_w = display_width(name);

                let note_badge = file.and_then(file_note_badge);
                let note_w = note_badge.as_deref().map_or(0, display_width);
                let counts_plain = file.map(compact_change_counts_plain).unwrap_or_default();
                let counts_w = display_width(&counts_plain);

                // Show compact counts right-aligned only when the full
                // filename + gap + optional note badge + counts fit cleanly.
                let full_suffix_w = (if note_w > 0 { 1 + note_w } else { 0 })
                    + (if counts_w > 0 { 1 + counts_w } else { 0 });
                let show_counts = counts_w > 0 && name_w + full_suffix_w <= body_budget;
                let show_note = note_w > 0
                    && (show_counts
                        || (name_w + 1 + note_w <= body_budget)
                        || body_budget >= note_w + 6);

                let suffix_w = (if show_note { 1 + note_w } else { 0 })
                    + (if show_counts { 1 + counts_w } else { 0 });
                let name_budget = body_budget.saturating_sub(suffix_w);
                let shown_name = truncate_with_ellipsis(name, name_budget);
                let shown_name_w = display_width(&shown_name);

                let name_style = if is_selected {
                    Style::default()
                        .fg(sel_fg)
                        .bg(row_bg)
                        .add_modifier(Modifier::BOLD)
                } else if is_hovered {
                    Style::default().fg(sel_fg).bg(row_bg)
                } else {
                    Style::default().fg(file_fg).bg(row_bg)
                };
                spans.push(Span::styled(shown_name, name_style));

                let gap_w = body_budget.saturating_sub(shown_name_w + suffix_w);
                if gap_w > 0 {
                    spans.push(Span::styled(" ".repeat(gap_w), Style::default().bg(row_bg)));
                }

                if show_note && let Some(badge) = note_badge {
                    spans.push(Span::styled(" ", Style::default().bg(row_bg)));
                    spans.push(Span::styled(
                        badge,
                        Style::default().fg(to_color(ui.count_notes)).bg(row_bg),
                    ));
                }

                if show_counts && let Some(f) = file {
                    spans.push(Span::styled(" ", Style::default().bg(row_bg)));
                    let mut first = true;
                    for (val, sym, col) in [
                        (f.counts.dels, "−", ui.count_dels),
                        (f.counts.adds, "+", ui.count_adds),
                        (f.counts.mods, "~", ui.count_mods),
                    ] {
                        if val == 0 {
                            continue;
                        }
                        if !first {
                            spans.push(Span::styled(" ", Style::default().bg(row_bg)));
                        }
                        first = false;
                        spans.push(Span::styled(
                            format!("{sym}{val}"),
                            Style::default().fg(to_color(col)).bg(row_bg),
                        ));
                    }
                }

                if right_pad > 0 {
                    spans.push(Span::styled(" ", Style::default().bg(row_bg)));
                }

                lines.push(Line::from(spans));
            }
        }
    }
    lines
}

/// Render a vertical scrollbar column using the canonical subcell eighth-block
/// widget, shared by both the main diff viewport and the file browser pane.
#[must_use]
pub(crate) fn scrollbar_column_lines(
    track_h: usize,
    subcell: Option<ScrollbarSubcellThumb>,
    thumb_offset: usize,
    thumb_size: usize,
    theme: &DiffuseTheme,
) -> Vec<Line<'static>> {
    let thumb_color = to_color(theme.palette.ui.scrollbar_thumb);
    let track_color = to_color(theme.palette.ui.scrollbar_track);
    (0..track_h)
        .map(|r| {
            if let Some(sub) = subcell {
                sub.cell_at(r).to_ratatui_line(thumb_color, track_color)
            } else if r >= thumb_offset && r < thumb_offset + thumb_size {
                Line::from(Span::styled(
                    "█",
                    Style::default().fg(thumb_color).bg(thumb_color),
                ))
            } else {
                Line::from(Span::styled(
                    "│",
                    Style::default().fg(track_color).bg(track_color),
                ))
            }
        })
        .collect()
}

/// Render the 1-column vertical divider (`│`) separating the file browser from
/// the diff grid.
#[must_use]
pub fn file_browser_divider_lines(height: usize, theme: &DiffuseTheme) -> Vec<Line<'static>> {
    let divider_fg = to_color(
        theme.palette[Cursor::Rest][DiffKind::Ctx]
            .syntax
            .table_border,
    );
    let bg = to_color(theme.palette.ui.bg_base);
    let style = Style::default().fg(divider_fg).bg(bg);
    (0..height)
        .map(|_| Line::from(Span::styled("│", style)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{core::counts::FileCounts, file_browser::build_file_tree};

    fn make_file(path: &str, status: FileStatus, counts: FileCounts) -> OutputFile {
        OutputFile {
            path: path.to_string(),
            status,
            counts,
            ..OutputFile::default()
        }
    }

    #[test]
    fn test_truncate_with_ellipsis_edge_cases() {
        assert_eq!(truncate_with_ellipsis("abcdef", 0), "");
        assert_eq!(truncate_with_ellipsis("abcdef", 1), "…");
        assert_eq!(truncate_with_ellipsis("abc", 3), "abc");
        assert_eq!(truncate_with_ellipsis("abcdef", 4), "abc…");
    }

    #[test]
    fn test_file_browser_lines_statuses_counts_notes_and_truncation() {
        let theme = DiffuseTheme::dark();
        let files = vec![
            make_file(
                "dir/added.rs",
                FileStatus::Added,
                FileCounts {
                    adds: 5,
                    notes: 1,
                    ..FileCounts::default()
                },
            ),
            make_file(
                "dir/deleted.rs",
                FileStatus::Deleted,
                FileCounts {
                    dels: 3,
                    ..FileCounts::default()
                },
            ),
            make_file(
                "dir/renamed.rs",
                FileStatus::Renamed,
                FileCounts {
                    mods: 2,
                    ..FileCounts::default()
                },
            ),
            make_file(
                "dir/untracked.rs",
                FileStatus::Untracked,
                FileCounts::default(),
            ),
            make_file(
                "dir/mode.rs",
                FileStatus::ModeChanged,
                FileCounts::default(),
            ),
            make_file(
                "dir/very_long_filename_that_drops_counts.rs",
                FileStatus::Unmodified,
                FileCounts {
                    adds: 10,
                    dels: 4,
                    notes: 2,
                    ..FileCounts::default()
                },
            ),
        ];
        let rows = build_file_tree(&files);

        // Wide enough for counts and badges on normal names, but narrow enough
        // to drop counts while retaining the note badge on the long filename.
        let lines = file_browser_lines(&rows, &files, 0, rows.len() + 2, 28, 0, Some(2), &theme);
        assert_eq!(lines.len(), rows.len() + 2);
        let rendered: Vec<String> = lines
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect();
        assert!(rendered[0].contains("dir/"));
        assert!(rendered[1].contains("A added.rs"));
        assert!(rendered[1].contains("💬"));
        assert!(rendered[1].contains("+5"));
        assert!(rendered[2].contains("D deleted.rs"));
        assert!(rendered[2].contains("−3"));
        assert!(rendered[6].contains("💬2"));
        assert!(!rendered[6].contains("+10"));
        assert!(rendered[6].contains('…'));
        // Trailing padding rows are blank of exact content width.
        assert_eq!(rendered[rows.len()], " ".repeat(28));

        // Ultra-narrow width exercises prefix-skipping and truncation without
        // panic.
        let tiny = file_browser_lines(&rows, &files, 0, 3, 2, 0, None, &theme);
        assert_eq!(tiny.len(), 3);
    }

    #[test]
    fn test_scrollbar_column_lines_fallback_and_divider() {
        let theme = DiffuseTheme::dark();
        let fallback = scrollbar_column_lines(4, None, 1, 2, &theme);
        let glyphs: Vec<&str> = fallback
            .iter()
            .map(|l| l.spans[0].content.as_ref())
            .collect();
        assert_eq!(glyphs, vec!["│", "█", "█", "│"]);

        let divider = file_browser_divider_lines(3, &theme);
        assert_eq!(divider.len(), 3);
        assert!(divider.iter().all(|l| l.spans[0].content.as_ref() == "│"));
    }
}
