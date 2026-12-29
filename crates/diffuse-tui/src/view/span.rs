//! Ratatui projection of renderer-agnostic styled spans.
//!
//! Converts [`StyledSpan`](crate::render::span::StyledSpan) slices into
//! Ratatui [`Line`]s, slicing and padding by visual columns so grid rows
//! fill their viewport exactly without an ANSI round-trip.

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
};
use unicode_segmentation::UnicodeSegmentation;
use yansi::Color;

use crate::render::{
    DiffuseTheme,
    span::{StyledSpan, pad_spans},
    width::{display_width, grapheme_width},
};

const PRINTABLE_ASCII: &str = " !\"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`abcdefghijklmnopqrstuvwxyz{|}~";

#[inline]
fn ascii_symbol(b: u8) -> &'static str {
    let idx = (b - 0x20) as usize;
    &PRINTABLE_ASCII[idx..idx + 1]
}

#[inline]
fn is_printable_ascii(s: &str) -> bool {
    s.as_bytes().iter().all(|&b| (0x20..=0x7E).contains(&b))
}

#[inline]
fn apply_style_fields(
    cell: &mut ratatui::buffer::Cell,
    fg: Option<ratatui::style::Color>,
    bg: Option<ratatui::style::Color>,
    add_mod: Modifier,
    sub_mod: Modifier,
) {
    if let Some(c) = fg {
        cell.fg = c;
    }
    if let Some(c) = bg {
        cell.bg = c;
    }
    cell.modifier.insert(add_mod);
    cell.modifier.remove(sub_mod);
}

/// Directly rasterize styled Ratatui [`Line`]s into `buf` over `area` using an
/// ASCII fast path that avoids per-cell `unicode_segmentation` and
/// `unicode_width` lookups on printable ASCII spans, while remaining
/// cell-for-cell identical to `Paragraph::new(lines).style(base_style)`.
pub fn render_lines_to_buffer(lines: &[Line<'_>], area: Rect, base_style: Style, buf: &mut Buffer) {
    let area = area.intersection(buf.area);
    if area.width == 0 || area.height == 0 {
        return;
    }

    let buf_w = buf.area.width as usize;
    let buf_x0 = buf.area.x as usize;
    let buf_y0 = buf.area.y as usize;
    let x0 = area.x as usize - buf_x0;
    let width = area.width as usize;
    let max_rows = (area.height as usize).min(lines.len());

    let base_fg = base_style.fg;
    let base_bg = base_style.bg;
    let base_add = base_style.add_modifier;
    let base_sub = base_style.sub_modifier;

    for (dy, line) in lines.iter().take(max_rows).enumerate() {
        let y = (area.y as usize + dy) - buf_y0;
        let row_start = y * buf_w + x0;
        let row_cells = &mut buf.content[row_start..row_start + width];
        let line_style = base_style.patch(line.style);
        let mut x = 0usize;

        for span in &line.spans {
            if x >= width {
                break;
            }
            let style = line_style.patch(span.style);
            let s = span.content.as_ref();
            if is_printable_ascii(s) {
                let take = s.len().min(width - x);
                let fg = style.fg;
                let bg = style.bg;
                let add_mod = style.add_modifier;
                let sub_mod = style.sub_modifier;
                for &b in &s.as_bytes()[..take] {
                    let cell = &mut row_cells[x];
                    cell.set_symbol(ascii_symbol(b));
                    apply_style_fields(cell, fg, bg, add_mod, sub_mod);
                    x += 1;
                }
            } else {
                for g in s.graphemes(true) {
                    if x >= width {
                        break;
                    }
                    if g.contains(char::is_control) {
                        continue;
                    }
                    let gw = grapheme_width(g);
                    if gw == 0 {
                        continue;
                    }
                    if x + gw > width {
                        break;
                    }
                    row_cells[x].set_symbol(g).set_style(style);
                    for pad in 1..gw {
                        let cell = &mut row_cells[x + pad];
                        cell.reset();
                        apply_style_fields(cell, base_fg, base_bg, base_add, base_sub);
                    }
                    x += gw;
                }
            }
        }

        let fg = line_style.fg;
        let bg = line_style.bg;
        let add_mod = line_style.add_modifier;
        let sub_mod = line_style.sub_modifier;
        while x < width {
            let cell = &mut row_cells[x];
            cell.reset();
            apply_style_fields(cell, fg, bg, add_mod, sub_mod);
            x += 1;
        }
    }

    for dy in max_rows..area.height as usize {
        let y = (area.y as usize + dy) - buf_y0;
        let row_start = y * buf_w + x0;
        for cell in &mut buf.content[row_start..row_start + width] {
            cell.reset();
            apply_style_fields(cell, base_fg, base_bg, base_add, base_sub);
        }
    }
}

/// Directly rasterize a single Ratatui [`Line`] into `buf` over `area`.
#[inline]
pub fn render_line_to_buffer(line: &Line<'_>, area: Rect, base_style: Style, buf: &mut Buffer) {
    render_lines_to_buffer(std::slice::from_ref(line), area, base_style, buf);
}

/// Project a [`StyledSpan`] onto a Ratatui [`Style`]. Unset and
/// [`Color::Primary`] colors stay unset so the span inherits the paragraph
/// base, matching the ANSI path where primary resolves to an empty code.
#[must_use]
pub fn span_style(span: &StyledSpan) -> Style {
    let mut style = Style::default();
    if let Some(fg) = span.fg.filter(|color| *color != Color::Primary) {
        style = style.fg(crate::view::to_color(fg));
    }
    if let Some(bg) = span.bg.filter(|color| *color != Color::Primary) {
        style = style.bg(crate::view::to_color(bg));
    }
    if span.bold {
        style = style.add_modifier(Modifier::BOLD);
    }
    if span.dim {
        style = style.add_modifier(Modifier::DIM);
    }
    if span.italic {
        style = style.add_modifier(Modifier::ITALIC);
    }
    if span.underline {
        style = style.add_modifier(Modifier::UNDERLINED);
    }
    if span.strikethrough {
        style = style.add_modifier(Modifier::CROSSED_OUT);
    }
    style
}

/// Build a Ratatui [`Line`] from styled spans, dropping empty pieces so
/// adjacent styling never produces zero-width spans.
#[must_use]
pub fn line_from_spans(spans: Vec<StyledSpan>) -> Line<'static> {
    Line::from(
        spans
            .into_iter()
            .filter(|span| !span.text.is_empty())
            .map(|span| {
                let style = span_style(&span);
                Span::styled(span.text, style)
            })
            .collect::<Vec<_>>(),
    )
}

/// Build a Ratatui [`Line`] from styled spans truncated or padded with
/// spaces on `pad_bg` to exactly `width` visual columns.
#[must_use]
pub fn fit_line(spans: Vec<StyledSpan>, width: usize, pad_bg: Option<Color>) -> Line<'static> {
    line_from_spans(pad_spans(spans, width, pad_bg))
}

/// Subline selection background tint for dark themes.
pub const DARK_SELECTION_BG: Color = Color::Rgb(38, 79, 120);
/// Subline selection background tint for light themes.
pub const LIGHT_SELECTION_BG: Color = Color::Rgb(173, 214, 255);

/// Active subline selection background tint matching `theme.mode`.
#[inline]
#[must_use]
pub const fn selection_highlight_bg(theme: &DiffuseTheme) -> Color {
    match theme.mode {
        crate::render::Mode::Dark => DARK_SELECTION_BG,
        crate::render::Mode::Light => LIGHT_SELECTION_BG,
    }
}

/// Overlay subline selection background highlights onto a rendered row's
/// [`StyledSpan`] list.
///
/// Each `(vis_start, vis_end)` entry in `highlights` is a half-open display-
/// column range in the row's tab-expanded logical text. Ranges are clipped to
/// `[win_start, win_start + body_col_width)` and shifted by `body_col_start`.
/// Preserves syntax/diff foregrounds while applying
/// [`selection_highlight_bg`]. Returns `spans` untouched with zero allocation
/// when no highlight overlaps this segment.
#[must_use]
pub fn overlay_selection_highlights(
    spans: Vec<StyledSpan>,
    body_col_start: usize,
    body_col_width: usize,
    win_start: usize,
    highlights: &[(usize, usize)],
    theme: &DiffuseTheme,
) -> Vec<StyledSpan> {
    if highlights.is_empty() || body_col_width == 0 {
        return spans;
    }
    let win_end = win_start.saturating_add(body_col_width);
    let mut clipped: Vec<(usize, usize)> = Vec::new();
    for &(vs, ve) in highlights {
        let cs = vs.max(win_start);
        let ce = ve.min(win_end);
        if cs < ce {
            clipped.push((
                body_col_start + (cs - win_start),
                body_col_start + (ce - win_start),
            ));
        }
    }
    if clipped.is_empty() {
        return spans;
    }

    let sel_bg = selection_highlight_bg(theme);
    let mut out = Vec::with_capacity(spans.len() + clipped.len() * 2);
    let mut col = 0usize;
    for span in spans {
        let span_w = display_width(&span.text);
        let span_start = col;
        let span_end = col + span_w;
        col = span_end;

        let overlaps = clipped
            .iter()
            .any(|&(cs, ce)| cs < span_end && ce > span_start);
        if !overlaps || span_w == 0 {
            out.push(span);
            continue;
        }

        let mut cur_col = span_start;
        let mut cur_sel = false;
        let mut chunk = String::new();
        let mut first = true;

        for g in span.text.graphemes(true) {
            let gw = grapheme_width(g);
            let is_sel = clipped
                .iter()
                .any(|&(cs, ce)| cur_col >= cs && cur_col < ce);

            if !first && is_sel != cur_sel {
                let mut piece = span.clone();
                piece.text = std::mem::take(&mut chunk);
                if cur_sel {
                    piece.bg = Some(sel_bg);
                    piece.dim = false;
                }
                out.push(piece);
            }
            first = false;
            cur_sel = is_sel;
            chunk.push_str(g);
            cur_col += gw;
        }
        if !chunk.is_empty() {
            let mut piece = span;
            piece.text = chunk;
            if cur_sel {
                piece.bg = Some(sel_bg);
                piece.dim = false;
            }
            out.push(piece);
        }
    }
    out
}

/// Overlay search match highlights onto a rendered row's [`StyledSpan`] list.
///
/// Each `(vis_start, vis_end, is_active)` entry in `highlights` is a display-
/// column range in the row's full tab-expanded logical text. Ranges are clipped
/// to the visible window `[win_start, win_start + body_col_width)` and mapped
/// onto absolute rendered columns starting at `body_col_start` (skipping the
/// gutter prefix). Returns `spans` untouched with zero allocation when no
/// highlight overlaps this segment.
#[must_use]
pub fn overlay_search_highlights(
    spans: Vec<StyledSpan>,
    body_col_start: usize,
    body_col_width: usize,
    win_start: usize,
    highlights: &[(usize, usize, bool)],
    theme: &DiffuseTheme,
) -> Vec<StyledSpan> {
    if highlights.is_empty() || body_col_width == 0 {
        return spans;
    }
    let win_end = win_start.saturating_add(body_col_width);
    let mut clipped: Vec<(usize, usize, bool)> = Vec::new();
    for &(vs, ve, is_active) in highlights {
        let cs = vs.max(win_start);
        let ce = ve.min(win_end);
        if cs < ce {
            clipped.push((
                body_col_start + (cs - win_start),
                body_col_start + (ce - win_start),
                is_active,
            ));
        }
    }
    if clipped.is_empty() {
        return spans;
    }

    let p = &theme.palette.ui;
    let apply_hl = |mut s: StyledSpan, is_active: bool| -> StyledSpan {
        if is_active {
            s.fg = Some(p.search_active_fg);
            s.bg = Some(p.search_active_bg);
            s.bold = true;
        } else {
            s.fg = Some(p.search_match_fg);
            s.bg = Some(p.search_match_bg);
        }
        s.dim = false;
        s
    };

    let mut out = Vec::with_capacity(spans.len() + clipped.len() * 2);
    let mut col = 0usize;
    for span in spans {
        let span_w = display_width(&span.text);
        let span_start = col;
        let span_end = col + span_w;
        col = span_end;

        let overlaps = clipped
            .iter()
            .any(|&(cs, ce, _)| cs < span_end && ce > span_start);
        if !overlaps || span_w == 0 {
            out.push(span);
            continue;
        }

        // Split this span along grapheme boundaries according to the active
        // highlight state (`None` = unchanged, `Some(false)` = match,
        // `Some(true)` = active match).
        let mut cur_col = span_start;
        let mut cur_state: Option<bool> = None;
        let mut chunk = String::new();
        let mut first = true;

        for g in span.text.graphemes(true) {
            let gw = grapheme_width(g);
            let mut hl_state: Option<bool> = None;
            for &(cs, ce, is_active) in &clipped {
                if cur_col >= cs && cur_col < ce {
                    hl_state = Some(hl_state.unwrap_or(false) || is_active);
                    if is_active {
                        break;
                    }
                }
            }

            if !first && hl_state != cur_state {
                let mut piece = span.clone();
                piece.text = std::mem::take(&mut chunk);
                out.push(match cur_state {
                    Some(is_active) => apply_hl(piece, is_active),
                    None => piece,
                });
            }
            first = false;
            cur_state = hl_state;
            chunk.push_str(g);
            cur_col += gw;
        }
        if !chunk.is_empty() {
            let mut piece = span;
            piece.text = chunk;
            out.push(match cur_state {
                Some(is_active) => apply_hl(piece, is_active),
                None => piece,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::span::modifiers_for_sgr;

    #[test]
    fn test_span_style_maps_all_modifier_flags() {
        let span = StyledSpan::plain("hi")
            .with_bold(true)
            .with_dim(true)
            .with_italic(true)
            .with_underline(true)
            .with_strikethrough(true);
        let style = span_style(&span);
        for modifier in [
            Modifier::BOLD,
            Modifier::DIM,
            Modifier::ITALIC,
            Modifier::UNDERLINED,
            Modifier::CROSSED_OUT,
        ] {
            assert!(
                style.add_modifier.contains(modifier),
                "missing {modifier:?}"
            );
        }
        assert_eq!(style.fg, None);
        assert_eq!(style.bg, None);
    }

    #[test]
    fn test_span_style_maps_palette_colors() {
        let span = StyledSpan::styled("hi", Some(Color::Fixed(120)), Some(Color::Rgb(1, 2, 3)));
        let style = span_style(&span);
        assert_eq!(style.fg, Some(crate::view::to_color(Color::Fixed(120))));
        assert_eq!(style.bg, Some(crate::view::to_color(Color::Rgb(1, 2, 3))));
    }

    #[test]
    fn test_span_style_treats_primary_as_inherit() {
        // `Color::Primary` means "no escape emitted" on the ANSI path, so it
        // must project to an unset Ratatui color (inheriting the paragraph
        // base) rather than an explicit reset.
        let span = StyledSpan::styled("hi", Some(Color::Primary), None);
        let style = span_style(&span);
        assert_eq!(style.fg, None);
        assert_eq!(style.bg, None);
    }

    #[test]
    fn test_sgr_ids_project_to_ratatui_modifiers() {
        let span = StyledSpan::plain("hi").with_sgr(9);
        let style = span_style(&span);
        assert!(style.add_modifier.contains(Modifier::CROSSED_OUT));
        assert!(style.add_modifier.contains(Modifier::DIM));
        assert!(!style.add_modifier.contains(Modifier::BOLD));
        assert!(modifiers_for_sgr(14).bold && modifiers_for_sgr(14).underline);
    }

    #[test]
    fn test_line_from_spans_preserves_text_and_styles() {
        let spans = vec![
            StyledSpan::styled("ab", Some(Color::Fixed(1)), None),
            StyledSpan::plain("cd"),
        ];
        let line = line_from_spans(spans);
        assert_eq!(line.spans.len(), 2);
        assert_eq!(line.spans[0].content, "ab");
        assert_eq!(
            line.spans[0].style.fg,
            Some(crate::view::to_color(Color::Fixed(1)))
        );
        assert_eq!(line.spans[1].content, "cd");
        assert_eq!(line.spans[1].style.fg, None);
        // Empty pieces never become empty spans.
        let line = line_from_spans(vec![StyledSpan::plain(String::new())]);
        assert!(line.spans.is_empty());
    }

    #[test]
    fn test_fit_line_truncates_and_pads_to_width() {
        // Truncation keeps the leading columns with styles intact.
        let spans = vec![StyledSpan::styled("abcdef", Some(Color::Fixed(2)), None)];
        let line = fit_line(spans, 4, None);
        assert_eq!(line.width(), 4);
        assert_eq!(line.to_string(), "abcd");
        assert_eq!(
            line.spans[0].style.fg,
            Some(crate::view::to_color(Color::Fixed(2)))
        );
        // Padding fills with the given background.
        let spans = vec![StyledSpan::plain("ab")];
        let line = fit_line(spans, 5, Some(Color::Fixed(233)));
        assert_eq!(line.width(), 5);
        assert_eq!(line.to_string(), "ab   ");
        // Wide graphemes count two columns.
        let line = fit_line(vec![StyledSpan::plain("💬")], 4, None);
        assert_eq!(line.width(), 4);
        assert_eq!(line.to_string(), "💬  ");
    }

    #[test]
    fn test_render_lines_to_buffer_matches_paragraph_cell_for_cell() {
        use ratatui::{
            style::Color as RColor,
            widgets::{Paragraph, Widget},
        };

        let base = Style::default()
            .fg(RColor::Indexed(252))
            .bg(RColor::Indexed(234));
        let lines = vec![
            // Pure printable ASCII with mixed styles + modifiers
            Line::from(vec![
                Span::styled(
                    "fn main() ",
                    Style::default()
                        .fg(RColor::Indexed(81))
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    "{ let x = 42; }",
                    Style::default()
                        .bg(RColor::Indexed(236))
                        .add_modifier(Modifier::ITALIC),
                ),
            ]),
            // Mixed Unicode: CJK wide chars, emoji, combining mark, box drawing
            Line::from(vec![
                Span::styled("│ ", Style::default().fg(RColor::Indexed(240))),
                Span::styled(
                    "café 日本語 💬 ok",
                    Style::default().fg(RColor::Indexed(114)),
                ),
            ]),
            // Wide grapheme straddling the right edge (width 12: 11 ASCII +
            // 2-col CJK)
            Line::from(vec![Span::raw("12345678901日")]),
            // Empty line
            Line::default(),
            // Overflowing ASCII span
            Line::from(vec![Span::raw("abcdefghijklmnopqrstuvwxyz")]),
            // Control characters (C0, CRLF, DEL, C1) must be filtered out
            // identically to Paragraph / Span::styled_graphemes so ratatui's
            // Buffer::diff -> Cell::cell_width never panics.
            Line::from(vec![Span::raw(
                "a\rb\nc\td\x00e\x07f\x1b[31mg\x7fh\r\ni\u{0085}j",
            )]),
        ];

        for (w, h) in [(12u16, 7u16), (24, 6), (40, 6), (0, 5), (10, 0)] {
            let full = Rect::new(0, 0, w.max(1), h.max(1));
            let area = Rect::new(0, 0, w, h);

            let mut buf_para = Buffer::empty(full);
            Paragraph::new(lines.clone())
                .style(base)
                .render(area, &mut buf_para);

            let mut buf_direct = Buffer::empty(full);
            render_lines_to_buffer(&lines, area, base, &mut buf_direct);

            // Must not panic in ratatui's Buffer::diff -> Cell::cell_width.
            let empty = Buffer::empty(full);
            let _ = empty.diff(&buf_direct);

            for y in 0..full.height {
                for x in 0..full.width {
                    assert_eq!(
                        buf_direct[(x, y)],
                        buf_para[(x, y)],
                        "cell mismatch at ({x},{y}) for area {w}x{h}"
                    );
                }
            }
        }
    }

    #[test]
    fn test_overlay_selection_highlights_clips_and_splits_graphemes() {
        let dark = DiffuseTheme::dark();
        let light = DiffuseTheme::light();
        assert_eq!(selection_highlight_bg(&dark), DARK_SELECTION_BG);
        assert_eq!(selection_highlight_bg(&light), LIGHT_SELECTION_BG);

        // Empty highlights or zero window width return spans untouched.
        let base = vec![
            StyledSpan::styled("  ", None, None),
            StyledSpan::styled("ab日cd", Some(Color::Rgb(10, 20, 30)), None).with_dim(true),
        ];
        assert_eq!(
            overlay_selection_highlights(base.clone(), 2, 6, 0, &[], &dark),
            base
        );
        assert_eq!(
            overlay_selection_highlights(base.clone(), 2, 0, 0, &[(0, 4)], &dark),
            base
        );
        // Non-overlapping window returns untouched.
        assert_eq!(
            overlay_selection_highlights(base.clone(), 2, 3, 10, &[(0, 4)], &dark),
            base
        );

        // Highlight [1, 4) in logical text covers 'b' (col 1) and '日' (cols 2..4),
        // shifted by body_col_start=2.
        let out = overlay_selection_highlights(base, 2, 6, 0, &[(1, 4)], &dark);
        let texts: Vec<_> = out.iter().map(|s| (s.text.as_str(), s.bg)).collect();
        assert_eq!(
            texts,
            vec![
                ("  ", None),
                ("a", None),
                ("b日", Some(DARK_SELECTION_BG)),
                ("cd", None),
            ]
        );
        assert_eq!(out[2].fg, Some(Color::Rgb(10, 20, 30)));
        assert!(!out[2].dim, "selected span clears dim for readability");
    }
}
