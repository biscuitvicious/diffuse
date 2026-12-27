//! Key bindings help dialog popup and full-screen overlay rendering.

use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, Paragraph},
};

use super::geometry::help_modal_area;
use crate::{palette::help_entries, render::DiffuseTheme};

/// Wrap a text string into multiple lines at word boundaries up to `max_width`.
pub fn wrap_words(text: &str, max_width: usize) -> Vec<String> {
    if max_width == 0 {
        return vec![text.to_string()];
    }
    let mut lines = Vec::new();
    let mut cur_line = String::new();

    for word in text.split_whitespace() {
        if cur_line.is_empty() {
            if word.len() <= max_width {
                cur_line.push_str(word);
            } else {
                let mut w = word;
                while w.len() > max_width {
                    lines.push(w[..max_width].to_string());
                    w = &w[max_width..];
                }
                cur_line.push_str(w);
            }
        } else if cur_line.len() + 1 + word.len() <= max_width {
            cur_line.push(' ');
            cur_line.push_str(word);
        } else {
            lines.push(cur_line);
            cur_line = String::new();
            if word.len() <= max_width {
                cur_line.push_str(word);
            } else {
                let mut w = word;
                while w.len() > max_width {
                    lines.push(w[..max_width].to_string());
                    w = &w[max_width..];
                }
                cur_line.push_str(w);
            }
        }
    }

    if !cur_line.is_empty() {
        lines.push(cur_line);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// Render the Help Modal as a centered Ratatui widget popup with rounded
/// borders at scroll offset `0`.
pub fn render_help_modal_widget(f: &mut Frame, theme: &DiffuseTheme, area: Rect) {
    let _ = render_help_modal_widget_scrolled(f, theme, area, 0);
}

/// Render the Help Modal with vertical scrolling and a border range indicator
/// when entries exceed the viewport height.
///
/// Returns `(clamped_scroll, max_scroll, inner_height)`.
pub fn render_help_modal_widget_scrolled(
    f: &mut Frame,
    theme: &DiffuseTheme,
    area: Rect,
    scroll: usize,
) -> (usize, usize, usize) {
    let entries = help_entries();

    let modal_area = help_modal_area(area);
    f.render_widget(Clear, modal_area);

    let p = &theme.palette.ui;
    let inner_w = modal_area.width.saturating_sub(2) as usize;
    let inner_h = modal_area.height.saturating_sub(2) as usize;
    let key_w = if inner_w < 44 {
        16
    } else if inner_w < 54 {
        22
    } else {
        32
    };

    let mut lines = Vec::new();
    for (key, desc) in &entries {
        let desc_w = inner_w.saturating_sub(key_w + 2);
        let wrapped_keys = wrap_words(key, key_w);
        let wrapped_descs = wrap_words(desc, desc_w);
        let num_rows = wrapped_keys.len().max(wrapped_descs.len());

        for i in 0..num_rows {
            let k = wrapped_keys.get(i).map(|s| s.as_str()).unwrap_or("");
            let d = wrapped_descs.get(i).map(|s| s.as_str()).unwrap_or("");
            lines.push(Line::from(vec![
                Span::styled(
                    format!(" {:<key_w$} ", k),
                    Style::default()
                        .fg(crate::view::to_color(p.accent))
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    d.to_string(),
                    Style::default().fg(crate::view::to_color(p.modal_text)),
                ),
            ]));
        }
    }

    let total_lines = lines.len();
    let max_scroll = total_lines.saturating_sub(inner_h);
    let clamped_scroll = scroll.min(max_scroll);

    let title = if max_scroll > 0 {
        let first = clamped_scroll + 1;
        let last = (clamped_scroll + inner_h).min(total_lines);
        if modal_area.width < 38 {
            format!(" KEYS {first}-{last}/{total_lines} ")
        } else if modal_area.width < 50 {
            format!(" KEY BINDINGS {first}-{last}/{total_lines} · h / F1 / Esc ")
        } else {
            format!(" KEY BINDINGS ({first}-{last}/{total_lines}) · h / F1 / Esc close ")
        }
    } else if modal_area.width < 38 {
        " KEYS · h/Esc ".to_string()
    } else {
        " KEY BINDINGS · h / F1 / Esc close ".to_string()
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

    let p_widget = Paragraph::new(lines)
        .block(block)
        .scroll((clamped_scroll.min(u16::MAX as usize) as u16, 0));
    f.render_widget(p_widget, modal_area);

    (clamped_scroll, max_scroll, inner_h)
}

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend, layout::Rect};

    use super::*;
    use crate::{render::DiffuseTheme, view::modals::geometry::help_modal_area};

    #[test]
    fn test_ratatui_help_modal_widget() {
        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).unwrap();

        terminal
            .draw(|f| {
                render_help_modal_widget(f, &DiffuseTheme::dark(), f.area());
            })
            .unwrap();

        let buffer = terminal.backend().buffer();
        let mut text = String::new();
        for y in 0..24 {
            for x in 0..80 {
                text.push_str(buffer[(x, y)].symbol());
            }
            text.push('\n');
        }
        assert!(text.contains("KEY BINDINGS"));
        assert!(text.contains("next / prev hunk"));
        assert!(text.contains("h / F1 / Esc close"));

        // Verify centering and vertical stretch on a short 80x24 screen
        // (leaves 2-row header above and 1-row help ribbon below: 50x21 at
        // x=15, y=2)
        let modal_area = help_modal_area(Rect::new(0, 0, 80, 24));
        assert_eq!(modal_area, Rect::new(15, 2, 50, 21));

        // Outside cells must not be part of the modal
        assert_eq!(buffer[(0, 0)].symbol(), " ");
        assert_eq!(buffer[(79, 23)].symbol(), " ");

        // Border corners
        assert_eq!(buffer[(15, 2)].symbol(), "╭");
        assert_eq!(buffer[(64, 2)].symbol(), "╮");
        assert_eq!(buffer[(15, 22)].symbol(), "╰");
        assert_eq!(buffer[(64, 22)].symbol(), "╯");
    }

    #[test]
    fn test_ratatui_help_modal_large_screen_centering() {
        let backend = TestBackend::new(200, 60);
        let mut terminal = Terminal::new(backend).unwrap();

        terminal
            .draw(|f| {
                render_help_modal_widget(f, &DiffuseTheme::dark(), f.area());
            })
            .unwrap();

        let buffer = terminal.backend().buffer();
        let modal_area = help_modal_area(Rect::new(0, 0, 200, 60));
        // 50% width = 100, 60% height = 36, centered at x=50, y=12
        assert_eq!(modal_area, Rect::new(50, 12, 100, 36));

        // Outside cells must remain empty
        assert_eq!(buffer[(0, 0)].symbol(), " ");
        assert_eq!(buffer[(49, 12)].symbol(), " ");
        assert_eq!(buffer[(150, 12)].symbol(), " ");
        assert_eq!(buffer[(199, 59)].symbol(), " ");

        // Border corners at (50, 12) and (149, 47)
        assert_eq!(buffer[(50, 12)].symbol(), "╭");
        assert_eq!(buffer[(149, 12)].symbol(), "╮");
        assert_eq!(buffer[(50, 47)].symbol(), "╰");
        assert_eq!(buffer[(149, 47)].symbol(), "╯");
    }

    #[test]
    fn test_ratatui_help_modal_visual_layout() {
        let backend = TestBackend::new(60, 80);
        let mut terminal = Terminal::new(backend).unwrap();

        terminal
            .draw(|f| {
                render_help_modal_widget(f, &DiffuseTheme::dark(), f.area());
            })
            .unwrap();

        let buffer = terminal.backend().buffer();
        let mut lines = Vec::new();
        for y in 0..80 {
            let mut line = String::new();
            for x in 0..60 {
                line.push_str(buffer[(x, y)].symbol());
            }
            lines.push(line.trim_end().to_string());
        }
        let full_text = lines.join("\n");
        assert!(full_text.contains("KEY BINDINGS"));
        assert!(full_text.contains("↓ / ↑"));
        assert!(full_text.contains("next / prev line"));
        assert!(full_text.contains("j · } / k · {"));
        assert!(full_text.contains("next / prev hunk"));
        assert!(!full_text.contains("J · }"));
        assert!(full_text.contains("Space · PgDn ·"));
        assert!(full_text.contains("page down"));
        assert!(full_text.contains("Ctrl+d · Ctrl+f"));
        assert!(full_text.contains("PgUp · Ctrl+u ·"));
        assert!(full_text.contains("page up"));
        assert!(full_text.contains("Ctrl+b"));
        assert!(full_text.contains("G · End / g · Home"));
        assert!(full_text.contains("bottom / top"));
        assert!(full_text.contains("n · ] · Tab"));
        assert!(full_text.contains("S-Tab"));
        assert!(full_text.contains("next / prev file"));
        assert!(full_text.contains("M · %"));
        assert!(full_text.contains("jump to opposing moved"));
        assert!(full_text.contains("Enter"));
        assert!(full_text.contains("toggle file collapse"));
        assert!(full_text.contains("s / u"));
        assert!(full_text.contains("stage / unstage hunk"));
        assert!(full_text.contains("o · O"));
        assert!(full_text.contains("open in editor"));
        assert!(full_text.contains("→ / ←"));
        assert!(full_text.contains("right / left scroll"));
        assert!(full_text.contains("/ · ?"));
        assert!(full_text.contains("search forward /"));
        assert!(full_text.contains("backward"));
        assert!(full_text.contains("a · +"));
        assert!(full_text.contains("expand all context"));
        assert!(full_text.contains("c / C"));
        assert!(full_text.contains("collapse hunk / all"));
        assert!(full_text.contains("context"));
        assert!(full_text.contains("m"));
        assert!(full_text.contains("new note"));
        assert!(full_text.contains("d"));
        assert!(full_text.contains("delete note"));

        // Scroll to the bottom to verify the final entries remain reachable.
        terminal
            .draw(|f| {
                let _ = render_help_modal_widget_scrolled(
                    f,
                    &DiffuseTheme::dark(),
                    f.area(),
                    usize::MAX,
                );
            })
            .unwrap();
        let scrolled_buf = terminal.backend().buffer();
        let mut scrolled_lines = Vec::new();
        for y in 0..80 {
            let mut line = String::new();
            for x in 0..60 {
                line.push_str(scrolled_buf[(x, y)].symbol());
            }
            scrolled_lines.push(line.trim_end().to_string());
        }
        let scrolled_text = scrolled_lines.join("\n");
        assert!(scrolled_text.contains("h · F1"));
        assert!(scrolled_text.contains("toggle help"));
        assert!(scrolled_text.contains("q · Ctrl+c"));
        assert!(scrolled_text.contains("quit"));
        assert!(scrolled_text.contains("h / F1 / Esc close"));
    }

    #[test]
    fn test_help_modal_narrow_screen_no_wrapping() {
        // Ratatui backend on a 44x32 terminal
        let backend = TestBackend::new(44, 32);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| {
                render_help_modal_widget(f, &DiffuseTheme::dark(), f.area());
            })
            .unwrap();

        let buffer = terminal.backend().buffer();
        let mut text = String::new();
        for y in 0..32 {
            for x in 0..44 {
                text.push_str(buffer[(x, y)].symbol());
            }
            text.push('\n');
        }
        assert!(text.contains("KEY BINDINGS"));
        assert!(text.contains("h / F1 / Esc"));
    }

    #[test]
    fn test_wrap_words() {
        assert_eq!(wrap_words("", 10), vec![""]);
        assert_eq!(
            wrap_words("quick brown fox jumps", 11),
            vec!["quick brown", "fox jumps"]
        );
        assert_eq!(
            wrap_words("new note (ctrl+enter save, esc cancel)", 20),
            vec!["new note (ctrl+enter", "save, esc cancel)"]
        );
        assert_eq!(
            wrap_words("superlongwordexceedingmax", 8),
            vec!["superlon", "gwordexc", "eedingma", "x"]
        );
    }

    #[test]
    fn test_help_modal_contains_side_by_side_and_command_palette() {
        let entries = crate::palette::help_entries();
        let entry = entries.iter().find(|(_, d)| d.contains("side-by-side"));
        assert!(
            entry.is_some(),
            "help entries must contain side-by-side toggle binding"
        );
        let (keys, _) = entry.unwrap();
        assert!(keys.contains('\\') || keys.contains('|'));

        let palette_entry = entries
            .iter()
            .find(|(_, d)| d.contains("command palette"))
            .expect("help entries must contain command palette binding");
        assert!(palette_entry.0.contains(':') && palette_entry.0.contains("Ctrl+p"));
    }
}
