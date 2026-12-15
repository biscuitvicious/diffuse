//! Fuzzy path matching, truncation, and highlighted span formatting.

use std::{borrow::Cow, mem, path::Path};

use ratatui::{
    style::{Modifier, Style},
    text::Span,
};

use crate::{core::parse::path_display, render::UiPalette};

pub(crate) fn format_path_matches_spans(
    path: &Path,
    indices: &[usize],
    max_w: usize,
    selected: bool,
    palette: &UiPalette,
) -> Vec<Span<'static>> {
    let display = path_display(path);
    let (clean, adjusted_indices): (Cow<'_, str>, Cow<'_, [usize]>) = if display.contains('\t') {
        let mut out = String::with_capacity(display.len());
        let mut byte_map = Vec::with_capacity(display.len() + 1);
        for ch in display.chars() {
            let mapped = out.len();
            let src_len = ch.len_utf8();
            byte_map.resize(byte_map.len() + src_len, mapped);
            if ch == '\t' {
                out.push('⇥');
            } else {
                out.push(ch);
            }
        }
        byte_map.push(out.len());
        let mapped_indices: Vec<usize> = indices
            .iter()
            .filter_map(|&idx| byte_map.get(idx).copied())
            .collect();
        (Cow::Owned(out), Cow::Owned(mapped_indices))
    } else {
        (display, Cow::Borrowed(indices))
    };
    let char_count = clean.chars().count();
    if char_count <= max_w {
        highlight_path_matches_spans(&clean, &adjusted_indices, selected, palette)
    } else if max_w <= 2 {
        let truncated: String = clean.chars().take(max_w).collect();
        highlight_path_matches_spans(&truncated, &adjusted_indices, selected, palette)
    } else {
        let keep_chars = max_w - 1;
        let skip_chars = char_count - keep_chars;
        let mut actual_skip = skip_chars;
        if let Some(slash_offset) = clean
            .chars()
            .skip(skip_chars)
            .take(8)
            .position(|c| c == '/')
        {
            let candidate_skip = skip_chars + slash_offset;
            if char_count - candidate_skip < max_w {
                actual_skip = candidate_skip;
            }
        }

        let skip_byte_offset = clean
            .char_indices()
            .nth(actual_skip)
            .map_or(clean.len(), |(b, _)| b);
        let tail = &clean[skip_byte_offset..];
        let shifted_indices: Vec<usize> = adjusted_indices
            .iter()
            .copied()
            .filter(|&idx| idx >= skip_byte_offset)
            .map(|idx| idx - skip_byte_offset)
            .collect();
        let default_style = if selected {
            Style::default()
                .fg(crate::view::to_color(palette.modal_title))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(crate::view::to_color(palette.modal_text))
        };
        let mut spans = vec![Span::styled("…", default_style)];
        spans.extend(highlight_path_matches_spans(
            tail,
            &shifted_indices,
            selected,
            palette,
        ));
        spans
    }
}

pub(crate) fn highlight_path_matches_spans(
    path: &str,
    indices: &[usize],
    selected: bool,
    palette: &UiPalette,
) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let default_style = if selected {
        Style::default()
            .fg(crate::view::to_color(palette.modal_title))
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(crate::view::to_color(palette.modal_text))
    };
    let match_style = Style::default()
        .fg(crate::view::to_color(palette.accent))
        .add_modifier(Modifier::BOLD);

    let mut cur_text = String::new();
    let mut cur_matched = None;

    for (i, ch) in path.char_indices() {
        let is_m = indices.contains(&i);
        if Some(is_m) != cur_matched && !cur_text.is_empty() {
            let style = if cur_matched.unwrap_or(false) {
                match_style
            } else {
                default_style
            };
            spans.push(Span::styled(mem::take(&mut cur_text), style));
        }
        cur_matched = Some(is_m);
        cur_text.push(ch);
    }
    if !cur_text.is_empty() {
        let style = if cur_matched.unwrap_or(false) {
            match_style
        } else {
            default_style
        };
        spans.push(Span::styled(cur_text, style));
    }
    spans
}

#[cfg(test)]
mod tests {
    use ratatui::style::Style;

    use super::*;
    use crate::{finder::score_match, render::DiffuseTheme};

    fn highlighted_text(spans: &[Span<'_>], accent: Style) -> String {
        spans
            .iter()
            .filter(|s| s.style.fg == accent.fg)
            .map(|s| s.content.as_ref())
            .collect()
    }

    #[test]
    fn test_format_path_matches_spans_truncation_with_nfd_unicode_and_tabs() {
        let palette = DiffuseTheme::dark().palette.ui;
        let accent_style = Style::default().fg(crate::view::to_color(palette.accent));

        // macOS APFS NFD decomposed directory name (`e` + U+0301 = 3 bytes,
        // 2 chars) followed by a target basename; when truncated with `…`,
        // byte-offset match indices must shift by the skipped *byte* offset,
        // not the skipped *char* count.
        let nfd_path = Path::new("very/long/caf\u{0065}\u{0301}/sub/target.rs");
        let (_, indices) = score_match(nfd_path, "target").expect("match target");
        let spans = format_path_matches_spans(nfd_path, &indices, 16, false, &palette);
        let rendered: String = spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            rendered.starts_with('…'),
            "expected truncation: {rendered:?}"
        );
        assert!(
            rendered.ends_with("target.rs"),
            "expected basename preserved: {rendered:?}"
        );
        assert_eq!(
            highlighted_text(&spans, accent_style),
            "target",
            "NFD multi-byte prefix must not misalign match highlighting: {spans:?}"
        );

        // Literal tab in a path expands from 1 byte (`\t`) to 3 bytes (`⇥`),
        // so match indices after the tab must remain aligned both untruncated
        // and truncated.
        let tab_path = Path::new("dir\tname/sub/target.rs");
        let (_, tab_indices) = score_match(tab_path, "target").expect("match target");
        let spans_full = format_path_matches_spans(tab_path, &tab_indices, 40, false, &palette);
        assert_eq!(
            highlighted_text(&spans_full, accent_style),
            "target",
            "tab replacement must not shift match highlight bytes: {spans_full:?}"
        );
        let spans_trunc = format_path_matches_spans(tab_path, &tab_indices, 14, false, &palette);
        assert_eq!(
            highlighted_text(&spans_trunc, accent_style),
            "target",
            "truncated tab path must keep match highlight aligned: {spans_trunc:?}"
        );
    }
}
