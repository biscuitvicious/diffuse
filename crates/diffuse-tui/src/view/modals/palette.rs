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

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend};

    use super::*;

    #[test]
    fn test_command_palette_renders_row_hunk_file_and_global_sections_with_shortcuts() {
        let diff =
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,2 @@\n-old\n+new\n";
        let out = diffuse_core::pipeline::run_pipeline_full(
            diff,
            None,
            None,
            diffuse_core::pipeline::PipelineOptions::default(),
        );
        let mut state = crate::app::AppState::new(
            out,
            "repo".into(),
            crate::app::temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        // Move cursor onto a diff row (not the file header) to verify ROW,
        // HUNK, and FILE contextual sections all remain available.
        state.execute(crate::command::TuiCommand::MoveDown(1));
        assert!(
            state
                .current_flat_row()
                .is_some_and(|r| !r.is_file_header()),
            "cursor should be on a diff row"
        );
        state.execute(crate::command::TuiCommand::OpenCommandPalette);
        let palette = state.command_palette.as_ref().expect("palette opened");
        assert!(
            !palette.row.is_empty()
                && !palette.hunk.is_empty()
                && !palette.file.is_empty()
                && !palette.global.is_empty(),
            "palette must populate ROW, HUNK, FILE, and GLOBAL sections on a diff row"
        );

        let backend = TestBackend::new(100, 36);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| {
                render_command_palette_modal_widget(f, palette, &state.theme, f.area());
            })
            .unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        for header in ["ROW", "HUNK", "FILE", "GLOBAL"] {
            assert!(screen.contains(header), "shows {header} header");
        }
        assert!(
            screen.contains("Collapse hunk context"),
            "shows owning hunk action"
        );
        assert!(
            screen.contains("Collapse / expand file"),
            "shows owning file action even on a diff row"
        );
        assert!(
            screen.contains("Next hunk") && screen.contains("j · }"),
            "shows global command label and shortcut"
        );
    }

    #[test]
    fn test_command_palette_mouse_hover_highlights_and_click_executes() {
        use crossterm::event::{Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

        let diff =
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,2 @@\n-old\n+new\n";
        let out = diffuse_core::pipeline::run_pipeline_full(
            diff,
            None,
            None,
            diffuse_core::pipeline::PipelineOptions::default(),
        );
        let mut state = crate::app::AppState::new(
            out,
            "repo".into(),
            crate::app::temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        state.execute(crate::command::TuiCommand::OpenCommandPalette);
        let initial_word_diff = state.word_diff;

        // Filter to multiple commands so hovering proves selection moves off 0.
        {
            let mut palette = state.command_palette.take().unwrap();
            palette.editor.insert_str("toggle");
            palette.update_matches(&state);
            assert!(palette.total_items() >= 2);
            state.command_palette = Some(palette);
        }
        let backend = TestBackend::new(100, 36);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| {
                let palette = state.command_palette.as_mut().unwrap();
                let (scroll_offset, hit_map) =
                    render_command_palette_modal_widget(f, palette, &state.theme, f.area());
                palette.scroll_offset = scroll_offset;
                palette.hit_map = hit_map;
            })
            .unwrap();

        // Locate the second actionable row inside the hit map (row 0 is a
        // section header).
        let (item_row, item_col, expected_idx, expected_cmd) = {
            let palette = state.command_palette.as_ref().unwrap();
            let hm = &palette.hit_map;
            let rel = hm
                .visible_items
                .iter()
                .position(|entry| entry.is_some_and(|idx| idx == 1))
                .expect("second rendered item row");
            // Verify section header row is None.
            assert_eq!(
                hm.item_at(hm.list_y as usize, (hm.modal_x + 2) as usize),
                None
            );
            let mut probe = palette.clone();
            probe.selected_idx = 1;
            let cmd = probe.selected_command(&state).expect("second command");
            (hm.list_y + rel as u16, hm.modal_x + 3, 1usize, cmd)
        };

        // Hover over the second item via dispatch_event_batch (the real
        // event-loop path): selection moves to it, dirty flag is true, and row
        // highlights.
        assert_eq!(state.command_palette.as_ref().unwrap().selected_idx, 0);
        let moved_dirty = crate::event::dispatch_event_batch(
            &mut state,
            vec![Event::Mouse(MouseEvent {
                kind: MouseEventKind::Moved,
                column: item_col,
                row: item_row,
                modifiers: KeyModifiers::NONE,
            })],
        );
        assert!(
            moved_dirty,
            "hovering a different command must trigger a repaint"
        );
        assert_eq!(
            state.command_palette.as_ref().unwrap().selected_idx,
            expected_idx
        );
        let same_dirty = crate::event::dispatch_event_batch(
            &mut state,
            vec![Event::Mouse(MouseEvent {
                kind: MouseEventKind::Moved,
                column: item_col,
                row: item_row,
                modifiers: KeyModifiers::NONE,
            })],
        );
        assert!(
            !same_dirty,
            "hovering the already-selected command must not trigger a redundant repaint"
        );
        terminal
            .draw(|f| {
                let palette = state.command_palette.as_ref().unwrap();
                render_command_palette_modal_widget(f, palette, &state.theme, f.area());
            })
            .unwrap();
        let hovered_bg = crate::view::to_color(state.theme.palette.ui.modal_selected_bg);
        assert_eq!(
            terminal.backend().buffer()[(item_col, item_row)].bg,
            hovered_bg,
            "hovered command row must render with selected background"
        );

        // Click executes the hovered command and closes the palette.
        let before_syntax = state.syntax_on;
        crate::event::handle_event(
            &mut state,
            Event::Mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: item_col,
                row: item_row,
                modifiers: KeyModifiers::NONE,
            }),
        );
        assert!(state.command_palette.is_none(), "click must close palette");
        assert!(
            expected_cmd == crate::command::TuiCommand::ToggleSyntax
                && state.syntax_on == !before_syntax
                || state.word_diff != initial_word_diff,
            "clicking hovered row must execute its command (got {expected_cmd:?})"
        );
        let after_word_diff = state.word_diff;
        let after_syntax = state.syntax_on;

        // Clicking outside the modal closes it without executing anything.
        state.execute(crate::command::TuiCommand::OpenCommandPalette);
        terminal
            .draw(|f| {
                let palette = state.command_palette.as_mut().unwrap();
                let (scroll_offset, hit_map) =
                    render_command_palette_modal_widget(f, palette, &state.theme, f.area());
                palette.scroll_offset = scroll_offset;
                palette.hit_map = hit_map;
            })
            .unwrap();
        crate::event::handle_event(
            &mut state,
            Event::Mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: 0,
                row: 0,
                modifiers: KeyModifiers::NONE,
            }),
        );
        assert!(
            state.command_palette.is_none(),
            "outside click closes palette"
        );
        assert_eq!(state.word_diff, after_word_diff);
        assert_eq!(state.syntax_on, after_syntax);
    }
}
