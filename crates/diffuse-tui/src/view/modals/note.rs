//! Review note editor modal widget dialog.

use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    widgets::{Block, BorderType, Borders, Clear},
};

use super::geometry::centered_rect;
use crate::render::DiffuseTheme;

/// Render the Note Draft modal overlay with multi-line support and exact range
/// coordinates. Returns the rendered outer modal rectangle for hit-testing.
pub fn render_note_modal_widget(
    f: &mut Frame,
    loc: &str,
    draft: &str,
    editor: Option<&mut crate::editor::Editor>,
    theme: &DiffuseTheme,
    area: Rect,
) -> Rect {
    let p = &theme.palette.ui;
    let margin_w = if area.width <= 60 { 2 } else { 4 };
    let modal_w = area.width.saturating_sub(margin_w).min(88);

    let min_h = 7.min(area.height);
    let max_h = area.height.saturating_sub(2).max(min_h);

    let inner_w = modal_w.saturating_sub(2).max(1) as usize;

    let mut fallback_editor;
    let ed = match editor {
        Some(e) => {
            e.set_width(inner_w);
            e
        }
        None => {
            fallback_editor = crate::editor::Editor::new(draft);
            fallback_editor.set_width(inner_w);
            let r = fallback_editor.lines().len().saturating_sub(1);
            let c = fallback_editor.lines()[r].chars().count();
            fallback_editor.set_cursor(r, c);
            &mut fallback_editor
        }
    };

    let total_visual_rows: usize = ed
        .lines()
        .iter()
        .map(|l| crate::editor::Editor::line_seg_count(l, inner_w))
        .sum();
    let modal_h = (total_visual_rows as u16 + 6).clamp(min_h, max_h);
    let modal_area = centered_rect(modal_w, modal_h, area);

    f.render_widget(Clear, modal_area);

    let title = if modal_w < 50 {
        format!(" NOTE on {loc} · Ctrl+S · Esc ")
    } else {
        format!(" NOTE on {loc} · Ctrl+S Save · Enter ↵ · Esc Cancel ")
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(title)
        .title_style(
            Style::default()
                .fg(crate::view::to_color(p.warning))
                .add_modifier(Modifier::BOLD),
        )
        .border_style(Style::default().fg(crate::view::to_color(p.modal_border)))
        .style(
            Style::default()
                .bg(crate::view::to_color(p.bg_modal))
                .fg(crate::view::to_color(p.modal_text)),
        );

    let inner = block.inner(modal_area);
    f.render_widget(block, modal_area);

    ed.render(f, inner);
    modal_area
}

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend};

    use super::*;
    use crate::render::DiffuseTheme;

    #[test]
    fn test_ratatui_note_modal_visual_layout() {
        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).unwrap();

        terminal
            .draw(|f| {
                render_note_modal_widget(
                    f,
                    "src/lib.rs:12-18",
                    "Fix potential off-by-one error\nEnsure bounds are checked",
                    None,
                    &DiffuseTheme::dark(),
                    f.area(),
                );
            })
            .unwrap();

        let buffer = terminal.backend().buffer();
        let mut lines = Vec::new();
        for y in 0..24 {
            let mut line = String::new();
            for x in 0..80 {
                line.push_str(buffer[(x, y)].symbol());
            }
            lines.push(line.trim_end().to_string());
        }
        let full_text = lines.join("\n");

        // Verify title components
        assert!(full_text.contains("NOTE on src/lib.rs:12-18"));
        assert!(full_text.contains("Ctrl+S Save"));
        assert!(full_text.contains("Enter ↵"));
        assert!(full_text.contains("Esc Cancel"));

        // Verify multiline content and terminal cursor
        assert!(full_text.contains("Fix potential off-by-one error"));
        assert!(full_text.contains("Ensure bounds are checked"));
        assert!(terminal.get_cursor_position().is_ok());

        // Verify rounded borders rendered
        assert!(full_text.contains('╭') || full_text.contains('┌'));
        assert!(full_text.contains('╰') || full_text.contains('└'));
    }

    #[test]
    fn test_ratatui_note_modal_empty_draft_visual() {
        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).unwrap();

        terminal
            .draw(|f| {
                render_note_modal_widget(
                    f,
                    "Cargo.toml:5",
                    "",
                    None,
                    &DiffuseTheme::dark(),
                    f.area(),
                );
            })
            .unwrap();

        let buffer = terminal.backend().buffer();
        let mut full_text = String::new();
        for y in 0..24 {
            for x in 0..80 {
                full_text.push_str(buffer[(x, y)].symbol());
            }
            full_text.push('\n');
        }

        assert!(full_text.contains("NOTE on Cargo.toml:5"));
        assert!(
            terminal.get_cursor_position().is_ok(),
            "Must position terminal hardware cursor for empty draft"
        );
    }

    #[test]
    fn test_ratatui_note_modal_constrained_terminal() {
        let backend = TestBackend::new(40, 10);
        let mut terminal = Terminal::new(backend).unwrap();

        terminal
            .draw(|f| {
                render_note_modal_widget(
                    f,
                    "main.rs:1",
                    "short note",
                    None,
                    &DiffuseTheme::dark(),
                    f.area(),
                );
            })
            .unwrap();

        let buffer = terminal.backend().buffer();
        let mut full_text = String::new();
        for y in 0..10 {
            for x in 0..40 {
                full_text.push_str(buffer[(x, y)].symbol());
            }
            full_text.push('\n');
        }

        assert!(full_text.contains("NOTE on main.rs:1"));
        assert!(full_text.contains("short note"));
    }

    #[test]
    fn test_ratatui_note_modal_long_line_word_wrapping() {
        let backend = TestBackend::new(60, 20);
        let mut terminal = Terminal::new(backend).unwrap();

        let long_line = "This is a very long note text that exceeds the width of the modal and should wrap across multiple visual rows cleanly.";
        terminal
            .draw(|f| {
                render_note_modal_widget(
                    f,
                    "long.rs:10",
                    long_line,
                    None,
                    &DiffuseTheme::dark(),
                    f.area(),
                );
            })
            .unwrap();

        let buffer = terminal.backend().buffer();
        let mut lines = Vec::new();
        for y in 0..20 {
            let mut line = String::new();
            for x in 0..60 {
                line.push_str(buffer[(x, y)].symbol());
            }
            lines.push(line.trim_end().to_string());
        }
        let full_text = lines.join("\n");
        assert!(full_text.contains("NOTE on long.rs:10"));
        assert!(full_text.contains("This is a very long note text"));
        assert!(full_text.contains("eanly."));
    }

    #[test]
    fn test_ratatui_note_modal_equal_margins_on_small_screens() {
        let backend = TestBackend::new(50, 20);
        let mut terminal = Terminal::new(backend).unwrap();

        terminal
            .draw(|f| {
                render_note_modal_widget(
                    f,
                    "Cargo.lock:81",
                    "hello",
                    None,
                    &DiffuseTheme::dark(),
                    f.area(),
                );
            })
            .unwrap();

        let buffer = terminal.backend().buffer();
        // Check top border row (where the rounded corners ╭ and ╮ live)
        // Y coordinate of centered modal in 20-height area:
        // Modal height is approx 7..10, centered vertically
        let mut found_border_y = None;
        for y in 0..20 {
            if buffer[(1, y)].symbol() == "╭" {
                found_border_y = Some(y);
                break;
            }
        }

        let y = found_border_y.expect("must find top border ╭ at col 1");
        assert_eq!(
            buffer[(0, y)].symbol(),
            " ",
            "Col 0 must be 1 char left margin"
        );
        assert_eq!(buffer[(1, y)].symbol(), "╭", "Col 1 must be left border ╭");
        assert_eq!(
            buffer[(48, y)].symbol(),
            "╮",
            "Col 48 must be right border ╮"
        );
        assert_eq!(
            buffer[(49, y)].symbol(),
            " ",
            "Col 49 must be 1 char right margin (symmetric!)"
        );
    }
}
