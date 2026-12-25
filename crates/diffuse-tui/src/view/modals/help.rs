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
