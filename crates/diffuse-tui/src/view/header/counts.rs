pub use crate::render::counts::{CountCell, count_cells, count_color};
use crate::{core::counts::FileCounts, render::UiPalette};
use ratatui::{
    style::{Modifier, Style},
    text::Span,
};
use smallvec::SmallVec;

/// Format mod counts as a plain text string (`−dels`, `+adds`, `~mods`,
/// `≈movs`, `💬 notes`), omitting zero counts. Returns an empty string when
/// all counts are zero.
pub fn format_counts_plain(counts: &FileCounts) -> String {
    counts
        .segments()
        .iter()
        .map(|seg| format!("{}{}", seg.marker, seg.value))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Format mod counts as styled Ratatui [`Span`]s (`−dels`, `+adds`, `~mods`,
/// `≈movs`, `💬 notes`), omitting zero counts. At most five spans are ever
/// produced, stored inline without heap allocation. Returns an empty vec
/// when all counts are zero.
pub fn format_counts_spans(counts: &FileCounts, ui: &UiPalette) -> SmallVec<Span<'static>, 5> {
    let mut spans: SmallVec<Span<'static>, 5> = SmallVec::new();
    for (i, cell) in count_cells(counts, ui).iter().enumerate() {
        let prefix = if i == 0 { "" } else { " " };
        spans.push(Span::styled(
            format!("{prefix}{}{}", cell.marker, cell.value),
            Style::default()
                .fg(crate::view::to_color(cell.color))
                .add_modifier(Modifier::BOLD),
        ));
    }
    spans
}

#[cfg(test)]
mod tests {
    use ratatui::style::Color;

    use super::*;

    #[test]
    fn test_format_counts_plain_and_spans_identical_underlying_struct() {
        let p = &crate::render::DiffuseTheme::dark().palette.ui;

        // Test with all change types populated
        let counts = FileCounts {
            adds: 15,
            dels: 7,
            mods: 6,
            movs: 2,
            notes: 0,
            ..Default::default()
        };

        assert_eq!(format_counts_plain(&counts), "−7 +15 ~6 ≈2");

        let spans = format_counts_spans(&counts, p);
        assert_eq!(spans.len(), 4);
        assert_eq!(spans[0].content, "−7");
        assert_eq!(spans[0].style.fg, Some(Color::Indexed(203)));
        assert_eq!(spans[1].content, " +15");
        assert_eq!(spans[1].style.fg, Some(Color::Indexed(120)));
        assert_eq!(spans[2].content, " ~6");
        assert_eq!(spans[2].style.fg, Some(Color::Indexed(214)));
        assert_eq!(spans[3].content, " ≈2");
        assert_eq!(spans[3].style.fg, Some(Color::Indexed(147)));

        // Test with only dels (zeros for adds, mods, movs)
        let del_only = FileCounts {
            adds: 0,
            dels: 4,
            mods: 0,
            movs: 0,
            notes: 0,
            ..Default::default()
        };
        assert_eq!(format_counts_plain(&del_only), "−4");
        let del_spans = format_counts_spans(&del_only, p);
        assert_eq!(del_spans.len(), 1);
        assert_eq!(del_spans[0].content, "−4");
    }

    #[test]
    fn test_format_counts_omit_zero_dels() {
        let p = &crate::render::DiffuseTheme::dark().palette.ui;

        // No del lines: the −0 segment must be omitted like any other zero.
        let adds_only = FileCounts {
            adds: 3,
            dels: 0,
            mods: 1,
            movs: 0,
            notes: 0,
            ..Default::default()
        };
        assert_eq!(format_counts_plain(&adds_only), "+3 ~1");
        let spans = format_counts_spans(&adds_only, p);
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].content, "+3");
        assert_eq!(spans[0].style.fg, Some(Color::Indexed(120)));
        assert_eq!(spans[1].content, " ~1");
        assert_eq!(spans[1].style.fg, Some(Color::Indexed(214)));

        // Notes-only counts render bare.
        let notes_only = FileCounts {
            adds: 0,
            dels: 0,
            mods: 0,
            movs: 0,
            notes: 2,
            ..Default::default()
        };
        assert_eq!(format_counts_plain(&notes_only), "💬2");
    }
}
