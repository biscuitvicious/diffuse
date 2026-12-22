//! Command palette modal popup rendering (`:` / `Ctrl+p`).

use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, Paragraph},
};

use super::{geometry::standard_modal_area, path::highlight_path_matches_spans};
use crate::{
    palette::{COMMAND_CATALOG, CommandPaletteState, PaletteHitMap, PaletteItem},
    render::{DiffuseTheme, width::display_width},
};

enum PaletteDisplayRow<'a> {
    SectionHeader(&'static str),
    Item {
        item: &'a PaletteItem,
        item_idx: usize,
        selected: bool,
    },
}

/// Render the Command Palette as a centered Ratatui popup with a single-line
/// query bar and scrollable `ROW` / `HUNK` / `FILE` / `GLOBAL` sections.
///
/// Returns the updated `(scroll_offset, hit_map)` so mouse hover and click
/// hit-testing match the exact rendered rows without scrolling on hover.
pub fn render_command_palette_modal_widget(
    f: &mut Frame,
    palette: &CommandPaletteState,
    theme: &DiffuseTheme,
    area: Rect,
) -> (usize, PaletteHitMap) {
    let modal_area = standard_modal_area(area);
    f.render_widget(Clear, modal_area);

    let p = &theme.palette.ui;
    let total = palette.total_items();
    let title = if modal_area.width < 58 {
        format!(
            " COMMANDS ({}/{}) · ↑/↓ · ↵ · Esc ",
            if total == 0 {
                0
            } else {
                palette.selected_idx + 1
            },
            total
        )
    } else {
        format!(
            " COMMANDS ({}/{}) · ↑/↓ nav · Enter run · Esc close ",
            if total == 0 {
                0
            } else {
                palette.selected_idx + 1
            },
            total
        )
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(title)
        .title_style(
            Style::default()
                .fg(crate::view::to_color(p.modal_title))
                .add_modifier(Modifier::BOLD),
        )
        .border_style(Style::default().fg(crate::view::to_color(p.modal_border)))
        .style(
            Style::default()
                .bg(crate::view::to_color(p.bg_modal))
                .fg(crate::view::to_color(p.modal_text)),
        );

    let inner_w = modal_area.width.saturating_sub(2) as usize;
    let query = palette.query();
    let cursor_col = palette.editor.cursor().1;
    let before: String = query.chars().take(cursor_col).collect();
    let after_chars: Vec<char> = query.chars().skip(cursor_col).collect();
    let cursor_char = after_chars.first().copied();
    let after: String = after_chars.into_iter().skip(1).collect();

    let mut prompt_spans = vec![
        Span::styled(
            ": ",
            Style::default()
                .fg(crate::view::to_color(p.status_bar_accent))
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            before,
            Style::default()
                .fg(crate::view::to_color(p.modal_title))
                .add_modifier(Modifier::BOLD),
        ),
    ];
    if let Some(ch) = cursor_char {
        prompt_spans.push(Span::styled(
            ch.to_string(),
            Style::default()
                .fg(crate::view::to_color(p.bg_modal))
                .bg(crate::view::to_color(p.accent))
                .add_modifier(Modifier::BOLD),
        ));
        if !after.is_empty() {
            prompt_spans.push(Span::styled(
                after,
                Style::default()
                    .fg(crate::view::to_color(p.modal_title))
                    .add_modifier(Modifier::BOLD),
            ));
        }
    } else {
        prompt_spans.push(Span::styled(
            "█",
            Style::default().fg(crate::view::to_color(p.accent)),
        ));
    }

    let mut lines = vec![
        Line::from(prompt_spans),
        Line::from(Span::styled(
            "─".repeat(inner_w),
            Style::default().fg(crate::view::to_color(p.modal_border)),
        )),
    ];

    let max_visible = (modal_area.height.saturating_sub(4) as usize).max(1);
    let mut scroll_offset = palette.scroll_offset;
    let mut visible_items = Vec::new();
    if total == 0 {
        scroll_offset = 0;
        lines.push(Line::from(Span::styled(
            "  No matching commands",
            Style::default().fg(crate::view::to_color(p.modal_dim)),
        )));
    } else {
        let mut rows = Vec::with_capacity(total + 4);
        let mut selected_row = 0usize;
        let mut item_idx = 0usize;
        for (label, items) in palette.sections() {
            if items.is_empty() {
                continue;
            }
            rows.push(PaletteDisplayRow::SectionHeader(label));
            for item in items {
                let selected = item_idx == palette.selected_idx;
                if selected {
                    selected_row = rows.len();
                }
                rows.push(PaletteDisplayRow::Item {
                    item,
                    item_idx,
                    selected,
                });
                item_idx += 1;
            }
        }

        // Preserve existing scroll_offset when the selected row is already
        // visible (prevents jumping when hovering any visible row).
        let max_scroll = rows.len().saturating_sub(max_visible);
        let mut start = scroll_offset.min(max_scroll);
        if selected_row < start {
            start = selected_row;
            if start > 0
                && matches!(
                    rows.get(start - 1),
                    Some(PaletteDisplayRow::SectionHeader(_))
                )
            {
                start -= 1;
            }
        } else if selected_row >= start + max_visible {
            start = selected_row + 1 - max_visible;
        }
        scroll_offset = start;
        let end = (start + max_visible).min(rows.len());

        for row in &rows[start..end] {
            match row {
                PaletteDisplayRow::SectionHeader(label) => {
                    visible_items.push(None);
                    let header = format!(" {label}");
                    lines.push(Line::from(Span::styled(
                        header,
                        Style::default()
                            .fg(crate::view::to_color(p.modal_dim))
                            .add_modifier(Modifier::BOLD),
                    )));
                }
                PaletteDisplayRow::Item {
                    item,
                    item_idx,
                    selected,
                } => {
                    visible_items.push(Some(*item_idx));
                    let entry = &COMMAND_CATALOG[item.entry_idx];
                    let prefix = if *selected { "▶ " } else { "  " };
                    let bg_color = if *selected {
                        crate::view::to_color(p.modal_selected_bg)
                    } else {
                        crate::view::to_color(p.bg_modal)
                    };
                    let mut spans = vec![Span::styled(
                        prefix,
                        if *selected {
                            Style::default()
                                .fg(crate::view::to_color(p.count_adds))
                                .bg(bg_color)
                                .add_modifier(Modifier::BOLD)
                        } else {
                            Style::default()
                                .fg(crate::view::to_color(p.modal_dim))
                                .bg(bg_color)
                        },
                    )];
                    let mut label_spans = highlight_path_matches_spans(
                        entry.label,
                        &item.match_indices,
                        *selected,
                        p,
                    );
                    for span in &mut label_spans {
                        span.style = span.style.bg(bg_color);
                    }
                    let prefix_w = display_width(prefix);
                    let label_w: usize =
                        label_spans.iter().map(|s| display_width(&s.content)).sum();
                    let shortcut_w = display_width(entry.shortcut);
                    let pad_w = inner_w.saturating_sub(prefix_w + label_w + shortcut_w + 1);
                    spans.extend(label_spans);
                    spans.push(Span::styled(
                        " ".repeat(pad_w),
                        Style::default().bg(bg_color),
                    ));
                    spans.push(Span::styled(
                        format!("{} ", entry.shortcut),
                        if *selected {
                            Style::default()
                                .fg(crate::view::to_color(p.modal_selected_fg))
                                .bg(bg_color)
                                .add_modifier(Modifier::BOLD)
                        } else {
                            Style::default()
                                .fg(crate::view::to_color(p.accent))
                                .bg(bg_color)
                        },
                    ));
                    let mut line = Line::from(spans);
                    if *selected {
                        line = line.style(Style::default().bg(bg_color));
                    }
                    lines.push(line);
                }
            }
        }
    }

    let widget = Paragraph::new(lines).block(block);
    f.render_widget(widget, modal_area);

    let hit_map = PaletteHitMap {
        modal_x: modal_area.x,
        modal_y: modal_area.y,
        modal_w: modal_area.width,
        modal_h: modal_area.height,
        // Top border (1) + query line (1) + separator line (1).
        list_y: modal_area.y.saturating_add(3),
        visible_items,
    };
    (scroll_offset, hit_map)
}
