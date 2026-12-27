//! Raw unified-diff row formatting with gutter numbers and trailing whitespace
//! highlighting.

use std::{fmt, fmt::Write};

use super::{gutter::write_gutter_prefix, segment::RowSegmentLine};
use crate::{
    ansi::{Color, ColorExt},
    core::parse::RowKind,
    span::StyledSpan,
    theme::{Cursor, DiffKind, DiffuseTheme, FocusCategory},
};

/// Background escape for an optional line color: [`None`] and
/// [`Color::Primary`] inherit (no escape), matching the ANSI path where a
/// primary background resolves to an empty code.
fn bg_code(bg: Option<Color>) -> String {
    match bg.filter(|color| *color != Color::Primary) {
        Some(color) => color.bg_code(),
        None => String::new(),
    }
}

/// Write a row in the raw unified-diff representation with theme support
/// directly to a buffer. Style decisions come from [`raw_row_spans`];
/// emission keeps the exact skeleton (lead background, gutter prefix,
/// foreground, bespoke trailing fill, reset framing) so output stays
/// byte-identical.
#[allow(clippy::too_many_arguments)]
pub fn write_raw_row<W: Write>(
    out: &mut W,
    kind: RowKind,
    prefix: &[StyledSpan],
    text: &str,
    selected: bool,
    band: bool,
    highlight_trailing: bool,
    theme: &DiffuseTheme,
) -> fmt::Result {
    let row = raw_row_spans(
        kind,
        prefix.to_vec(),
        text,
        selected,
        band,
        highlight_trailing,
        theme,
    );
    let line_bg_code = bg_code(row.line_bg);
    let body = &row.spans[prefix.len().min(row.spans.len())..];
    let fg_code = match body
        .first()
        .and_then(|span| span.fg)
        .filter(|color| *color != Color::Primary)
    {
        Some(color) => color.fg_code(),
        None => String::new(),
    };
    // Raw gutter prefixes carry no styled background of their own; the
    // line background rides ahead of them, as on the ANSI path.
    out.write_str(&line_bg_code)?;
    // Raw prefixes are first-segment spellings: deletion rows keep the
    // mid-prefix italic-off, always closed with the trailing italic-off.
    write_gutter_prefix(out, prefix, kind == RowKind::Del, true)?;
    out.write_str(&fg_code)?;
    if let Some(main) = body.first() {
        out.write_str(&main.text)?;
    }
    // A split-off trailing fill repaints its sub-background; deletion
    // rows strike it and close without a foreground reset, exactly as
    // the ANSI path does.
    if let Some(trailing) = body.get(1) {
        out.write_str(&bg_code(trailing.bg))?;
        if trailing.strikethrough && trailing.sgrs.is_none() {
            out.write_str(crate::ansi::STRIKE_ON)?;
        }
        if let Some(color) = trailing.fg.filter(|color| *color != Color::Primary) {
            color.write_fg(out)?;
        }
        out.write_str(&trailing.text)?;
        if trailing.strikethrough && trailing.sgrs.is_none() {
            out.write_str(crate::ansi::STRIKE_OFF)?;
        }
        if line_bg_code.is_empty() {
            out.write_str("\x1b[49m")?;
        } else {
            out.write_str(&line_bg_code)?;
        }
        out.write_str(&fg_code)?;
    }
    if selected || band {
        out.write_str(&line_bg_code)?;
    } else {
        out.write_str("\x1b[49m")?;
    }
    out.write_str("\x1b[39m\x1b[22m")
}

/// Write a raw-mode hunk header (`@@ -...,... +...,... @@`) directly to a
/// buffer in the hunk header purple foreground.
pub fn write_raw_hunk_header<W: Write>(
    out: &mut W,
    text: &str,
    theme: &DiffuseTheme,
) -> fmt::Result {
    let row = raw_hunk_header_spans(text, false, false, theme);
    let line_bg_code = bg_code(row.line_bg);
    let fg_code = match row
        .spans
        .first()
        .and_then(|s| s.fg)
        .filter(|c| *c != Color::Primary)
    {
        Some(color) => color.fg_code(),
        None => String::new(),
    };
    out.write_str(&line_bg_code)?;
    out.write_str(&fg_code)?;
    out.write_str(text)?;
    out.write_str("\x1b[49m\x1b[39m\x1b[22m")
}

/// Render a row in the raw unified-diff representation with theme support:
/// the 6-character line-number gutter plus the line text in flat
/// green/red/muted text color on a default black background (or cursor/band
/// background when selected).
pub fn render_raw_row(
    kind: RowKind,
    prefix: &[StyledSpan],
    text: &str,
    selected: bool,
    band: bool,
    highlight_trailing: bool,
    theme: &DiffuseTheme,
) -> String {
    let mut out = String::with_capacity(text.len() + 64);
    let _ = write_raw_row(
        &mut out,
        kind,
        prefix,
        text,
        selected,
        band,
        highlight_trailing,
        theme,
    );
    out
}

/// Build the span-native twin of [`render_raw_row`]: identical text,
/// foregrounds, and trailing-whitespace fills as ordered [`StyledSpan`]s.
/// Branching mirrors [`write_raw_row`] (including the byte-based trailing
/// split and the struck trailing fill on deletion rows); the ANSI function
/// stays the canonical batch serializer.
pub fn raw_row_spans(
    kind: RowKind,
    prefix: Vec<StyledSpan>,
    text: &str,
    selected: bool,
    band: bool,
    highlight_trailing: bool,
    theme: &DiffuseTheme,
) -> RowSegmentLine {
    raw_row_spans_for_focus(
        kind,
        prefix,
        text,
        selected.then_some(FocusCategory::Cursor),
        band,
        highlight_trailing,
        theme,
    )
}

/// Same as [`raw_row_spans`], resolving row highlight from `row_focus`
/// (`Some(Cursor)` / `Some(Hover)` or `None`).
pub fn raw_row_spans_for_focus(
    kind: RowKind,
    prefix: Vec<StyledSpan>,
    text: &str,
    row_focus: Option<FocusCategory>,
    band: bool,
    highlight_trailing: bool,
    theme: &DiffuseTheme,
) -> RowSegmentLine {
    let palette = theme.palette;
    let (fg_color, sub_bg_color, sub_fg_color) = match kind {
        RowKind::Add => (
            palette[Cursor::Rest][DiffKind::Add].gutter.icon.color,
            palette[Cursor::Rest][DiffKind::Add]
                .surface
                .fill
                .unwrap_or(Color::Primary),
            palette[Cursor::Rest][DiffKind::Add].gutter.num.color,
        ),
        RowKind::Del => (
            palette[Cursor::Rest][DiffKind::Del].gutter.icon.color,
            palette[Cursor::Row][DiffKind::Del].surface.bg,
            palette[Cursor::Rest][DiffKind::Del].gutter.num.color,
        ),
        _ => (
            palette[Cursor::Hunk][DiffKind::Ctx].gutter.num.color,
            palette[Cursor::Row][DiffKind::Ctx].surface.bg,
            palette[Cursor::Rest][DiffKind::Ctx].gutter.num.color,
        ),
    };

    let line_bg = match row_focus {
        Some(cat) => Some(palette.tier_for(cat, Cursor::Row)[DiffKind::Ctx].surface.bg),
        None if band => Some(palette[Cursor::Row].band.bg),
        None => Some(palette[Cursor::Rest][DiffKind::Ctx].surface.bg),
    };

    let mut spans: Vec<StyledSpan> = prefix;
    for span in &mut spans {
        span.bg = line_bg;
    }

    let trailing_len = if highlight_trailing {
        text.len() - text.trim_end_matches(|c: char| c.is_whitespace()).len()
    } else {
        0
    };

    if trailing_len > 0 {
        let (body, trailing) = text.split_at(text.len() - trailing_len);
        spans.push(StyledSpan::styled(body, Some(fg_color), line_bg));
        spans.push(StyledSpan {
            text: trailing.to_string(),
            fg: Some(sub_fg_color),
            bg: Some(sub_bg_color),
            bold: false,
            dim: false,
            italic: false,
            underline: false,
            strikethrough: kind == RowKind::Del,
            sgrs: None,
        });
    } else {
        spans.push(StyledSpan::styled(text, Some(fg_color), line_bg));
    }

    RowSegmentLine { spans, line_bg }
}

/// Build the structured spans for a raw-mode hunk header (`@@ -...,... +...,...
/// @@`), styled in the hunk header purple foreground (`hunk_divider.fg`).
#[must_use]
pub fn raw_hunk_header_spans(
    text: &str,
    selected: bool,
    band: bool,
    theme: &DiffuseTheme,
) -> RowSegmentLine {
    raw_hunk_header_spans_for_focus(text, selected.then_some(FocusCategory::Cursor), band, theme)
}

/// Same as [`raw_hunk_header_spans`], resolving row highlight from `row_focus`.
#[must_use]
pub fn raw_hunk_header_spans_for_focus(
    text: &str,
    row_focus: Option<FocusCategory>,
    band: bool,
    theme: &DiffuseTheme,
) -> RowSegmentLine {
    let palette = theme.palette;
    let (cat, tier) = match row_focus {
        Some(cat) => (cat, Cursor::Row),
        None => (FocusCategory::Cursor, Cursor::Rest),
    };
    let fg_color = palette.tier_for(cat, tier).hunk_divider.fg;
    let line_bg = match row_focus {
        Some(cat) => Some(palette.tier_for(cat, Cursor::Row)[DiffKind::Ctx].surface.bg),
        None if band => Some(palette[Cursor::Row].band.bg),
        None => Some(palette[Cursor::Rest][DiffKind::Ctx].surface.bg),
    };

    RowSegmentLine {
        spans: vec![StyledSpan::styled(
            text.to_string(),
            Some(fg_color),
            line_bg,
        )],
        line_bg,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        core::parse::RowKind,
        row::gutter::styled_prefix_spans,
        span::StyledSpan,
        theme::{Cursor, DiffKind, DiffuseTheme},
    };

    fn span_text(spans: &[StyledSpan]) -> String {
        spans.iter().map(|span| span.text.as_str()).collect()
    }

    #[test]
    fn test_render_raw_row_colors() {
        yansi::enable();
        let theme = DiffuseTheme::dark();
        let add = render_raw_row(
            RowKind::Add,
            &[StyledSpan::plain("  42 + ")],
            "added_line",
            false,
            false,
            true,
            &theme,
        );
        assert!(add.contains("  42 + "));
        assert!(add.contains("\x1b[38;5;120madded_line"));

        let del = render_raw_row(
            RowKind::Del,
            &[StyledSpan::plain("  41 - ")],
            "deleted_line",
            false,
            false,
            true,
            &theme,
        );
        assert!(del.contains("  41 - "));
        assert!(del.contains("\x1b[38;5;203mdeleted_line"));

        let ctx = render_raw_row(
            RowKind::Ctx,
            &[StyledSpan::plain("  40   ")],
            "context_line",
            false,
            false,
            true,
            &theme,
        );
        assert!(ctx.contains("  40   "));
        assert!(ctx.contains("context_line"));
    }

    #[test]
    fn test_render_raw_row_trailing_whitespace() {
        yansi::enable();
        let theme = DiffuseTheme::dark();
        let add_trailing = render_raw_row(
            RowKind::Add,
            &[StyledSpan::plain("  42 + ")],
            "let x = 1;   ",
            false,
            false,
            true,
            &theme,
        );
        assert!(add_trailing.contains("  42 + "));
        assert!(add_trailing.contains("\x1b[38;5;120mlet x = 1;"));
        // add_fill_bg is Rgb(26,84,44) and add_gutter_num is Fixed(120)
        assert!(
            add_trailing.contains("\x1b[48;2;30;96;50m\x1b[38;5;120m   "),
            "added trailing spaces must have fill bg + gutter-num fg: {add_trailing:?}"
        );
        assert!(
            !add_trailing.contains("\x1b[9m"),
            "added trailing spaces must not be crossed out"
        );

        // When highlight_trailing is false (intermediate wrapped segment), do
        // not highlight
        let add_wrapped_intermediate = render_raw_row(
            RowKind::Add,
            &[StyledSpan::plain("  42 + ")],
            "let x = 1;   ",
            false,
            false,
            false,
            &theme,
        );
        assert!(
            !add_wrapped_intermediate.contains("\x1b[48;2;30;96;50m"),
            "intermediate wrapped segments must not highlight spaces at wrap boundary"
        );

        let del_trailing = render_raw_row(
            RowKind::Del,
            &[StyledSpan::plain("  41 - ")],
            "foo();  ",
            false,
            false,
            true,
            &theme,
        );
        assert!(del_trailing.contains("  41 - "));
        assert!(del_trailing.contains("\x1b[38;5;203mfoo();"));
        // del_cursor_bg is Rgb(77,31,33), del_gutter_num is Fixed(203)
        assert!(
            del_trailing.contains("\x1b[48;2;77;31;33m\x1b[9m\x1b[38;5;203m  \x1b[29m"),
            "deleted trailing spaces must have subline highlight: {del_trailing:?}"
        );
    }

    #[test]
    fn test_raw_row_spans_match_ansi_text_and_trailing_fill() {
        let theme = DiffuseTheme::dark();
        let prefix = styled_prefix_spans(
            RowKind::Add,
            None,
            None,
            None,
            None,
            Some(8),
            None,
            &[],
            true,
            None,
            &theme,
        );
        let ansi = render_raw_row(
            RowKind::Add,
            &prefix,
            "let x = 1;  ",
            false,
            false,
            true,
            &theme,
        );
        let line = raw_row_spans(
            RowKind::Add,
            prefix,
            "let x = 1;  ",
            false,
            false,
            true,
            &theme,
        );
        assert_eq!(
            span_text(&line.spans),
            crate::ansi::strip_ansi(&ansi),
            "raw span text must match ANSI raw text"
        );
        let trailing = line.spans.last().expect("trailing span");
        assert_eq!(
            trailing.text, "  ",
            "trailing whitespace must be its own span"
        );
        assert_eq!(
            trailing.bg,
            theme.palette[Cursor::Rest][DiffKind::Add].surface.fill,
            "trailing whitespace must sit on the add fill"
        );
    }
}
