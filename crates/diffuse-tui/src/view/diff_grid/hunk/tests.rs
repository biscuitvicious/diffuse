use super::*;
use crate::{
    core::wire::OutputHunk,
    render::{Badge, DiffuseTheme, width::display_width},
};

fn dummy_hunk() -> OutputHunk {
    OutputHunk {
        old_start: 1,
        old_count: 5,
        new_start: 1,
        new_count: 5,
        rows: vec![],
    }
}

#[test]
fn test_hunk_divider_is_orange() {
    use ratatui::style::Color;

    let h = dummy_hunk();
    let regular = hunk_divider_line(
        Badge {
            idx: 0,
            total: Some(1),
        },
        &h,
        8,
        false,
        80,
        &DiffuseTheme::dark(),
    );
    assert_eq!(
        regular.spans[0].style.fg,
        Some(Color::Rgb(196, 102, 255)),
        "regular hunk divider must use dark purple foreground"
    );

    let current = hunk_divider_line(
        Badge {
            idx: 0,
            total: Some(1),
        },
        &h,
        8,
        true,
        80,
        &DiffuseTheme::dark(),
    );
    assert_eq!(
        current.spans[0].style.fg,
        Some(Color::Rgb(205, 132, 255)),
        "current hunk divider must have brighter purple foreground"
    );
    assert_eq!(
        current.spans[0].style.bg, None,
        "current hunk divider keeps rest bg (bg only highlights when selected/hovered directly)"
    );

    let theme = DiffuseTheme::dark();
    let selected = hunk_divider_segment_line(
        Badge {
            idx: 0,
            total: Some(1),
        },
        &h,
        8,
        false,
        true,
        0,
        80,
        &theme,
    );
    assert_eq!(
        selected.spans[0].style.fg,
        Some(Color::Rgb(213, 156, 255)),
        "selected hunk divider must have brightest purple foreground"
    );
    assert_eq!(
        selected.spans[0].style.bg,
        Some(Color::Indexed(238)),
        "selected hunk divider must have hunk_divider_bg_selected 238"
    );
}

#[test]
fn test_hunk_divider_horizontal_rule_runs_to_end_of_line() {
    let h = dummy_hunk();
    let rendered = hunk_divider_line(
        Badge {
            idx: 0,
            total: Some(1),
        },
        &h,
        0,
        false,
        80,
        &DiffuseTheme::dark(),
    );
    let plain = rendered.to_string();
    assert_eq!(
        plain.chars().count(),
        80,
        "rendered hunk divider must fill width"
    );
    assert!(
        plain.ends_with("─────"),
        "hunk divider horizontal rule must run to the end of the line, got: {plain:?}"
    );
    assert!(
        !plain.ends_with(' '),
        "hunk divider must not have trailing space padding"
    );

    // Segment beyond text width fills with horizontal rule dashes
    let beyond = hunk_divider_segment_line(
        Badge {
            idx: 0,
            total: Some(1),
        },
        &h,
        0,
        false,
        false,
        200,
        20,
        &DiffuseTheme::dark(),
    );
    let plain_beyond = beyond.to_string();
    assert_eq!(plain_beyond, "─".repeat(20));

    // Ratatui Line renderer: text shorter than width fills with rule
    let h_line = hunk_divider_line(
        Badge {
            idx: 0,
            total: Some(1),
        },
        &h,
        0,
        false,
        80,
        &DiffuseTheme::dark(),
    );
    assert_eq!(h_line.to_string().chars().count(), 80);
    assert!(h_line.to_string().ends_with("─────"));

    // Ratatui Line renderer: text wider than width slices without trailing fill
    let h_line_narrow = hunk_divider_line(
        Badge {
            idx: 0,
            total: Some(1),
        },
        &h,
        0,
        true,
        10,
        &DiffuseTheme::dark(),
    );
    assert_eq!(h_line_narrow.to_string().chars().count(), 10);

    // Bottom gap segment beyond text width fills with horizontal rule dashes
    let bottom_beyond =
        bottom_gap_divider_segment_line(10, true, false, 200, 20, &DiffuseTheme::dark());
    let plain_bottom_beyond = bottom_beyond.to_string();
    assert_eq!(plain_bottom_beyond, "─".repeat(20));

    // Bottom gap Ratatui Line renderer
    let b_line = bottom_gap_divider_line(10, false, false, 80, &DiffuseTheme::dark());
    assert_eq!(b_line.to_string().chars().count(), 80);
    assert!(b_line.to_string().ends_with("─────"));

    let b_line_narrow = bottom_gap_divider_line(10, true, false, 10, &DiffuseTheme::dark());
    assert_eq!(b_line_narrow.to_string().chars().count(), 10);

    let theme = DiffuseTheme::dark();
    let selected_bottom = bottom_gap_divider_segment_line(10, true, true, 0, 80, &theme);
    let divider = theme.palette[crate::render::Cursor::Row].hunk_divider;
    let (sel_bg, sel_fg) = (divider.bg, divider.fg);
    assert_eq!(
        selected_bottom.spans[0].style.bg,
        Some(crate::view::to_color(sel_bg)),
        "selected bottom gap divider must contain selected background color"
    );
    assert_eq!(
        selected_bottom.spans[0].style.fg,
        Some(crate::view::to_color(sel_fg)),
        "selected bottom gap divider must contain selected foreground color"
    );

    let selected_line = bottom_gap_divider_line(10, true, true, 80, &theme);
    assert_eq!(selected_line.to_string().chars().count(), 80);
}

#[test]
fn test_hunk_divider_modified_lines_excludes_context() {
    use crate::core::{parse::RowKind, wire::OutputRow};
    let mk = |kind: RowKind| OutputRow {
        kind,
        mov_side: None,
        new_line: None,
        old_line: None,
        runs: Vec::new(),
        wholesale: false,
        group: None,
    };
    let mut h = OutputHunk {
        old_start: 85,
        old_count: 3,
        new_start: 86,
        new_count: 4,
        rows: vec![],
    };
    // Zero gap (e.g. contiguous diff)
    let contiguous = hunk_divider_line(
        Badge {
            idx: 1,
            total: Some(2),
        },
        &h,
        0,
        false,
        80,
        &DiffuseTheme::dark(),
    );
    assert!(contiguous.to_string().contains("2/2 ────"));
    assert!(!contiguous.to_string().contains("0 lines"));
    assert!(!contiguous.to_string().contains("hidden"));

    // With content: 2 ctx, 1 del, 4 adds, 1 mod → 6 modified lines (2 context
    // lines excluded)
    h.rows = vec![
        mk(RowKind::Ctx),
        mk(RowKind::Ctx),
        mk(RowKind::Del),
        mk(RowKind::Add),
        mk(RowKind::Add),
        mk(RowKind::Add),
        mk(RowKind::Add),
        mk(RowKind::Mod),
    ];
    let theme = DiffuseTheme::dark();
    let with_rows = hunk_divider_line(
        Badge {
            idx: 1,
            total: Some(2),
        },
        &h,
        0,
        false,
        80,
        &theme,
    );
    assert!(with_rows.to_string().contains("2/2 −1 +4 ~1 ────"));
    assert!(!with_rows.to_string().contains("lines:"));

    let find_span_color =
        |line: &ratatui::text::Line, text: &str| -> Option<ratatui::style::Color> {
            line.spans
                .iter()
                .find(|s| s.content == text)
                .and_then(|s| s.style.fg)
        };
    let ui = &theme.palette.ui;
    assert_eq!(
        find_span_color(&with_rows, "−1"),
        Some(crate::view::to_color(ui.count_dels))
    );
    assert_eq!(
        find_span_color(&with_rows, "+4"),
        Some(crate::view::to_color(ui.count_adds))
    );
    assert_eq!(
        find_span_color(&with_rows, "~1"),
        Some(crate::view::to_color(ui.count_mods))
    );

    // Normal 8 lines hidden gap
    let expanded = hunk_divider_line(
        Badge {
            idx: 1,
            total: Some(2),
        },
        &h,
        8,
        false,
        80,
        &theme,
    );
    assert!(expanded.to_string().contains("2/2 −1 +4 ~1 · ▼ 8 ▲ ────"));
    assert!(!expanded.to_string().contains("lines:"));

    // Zero-change hunk (e.g. synthetic note hunk) -> count badge is omitted
    let zero_hunk = OutputHunk {
        old_start: 10,
        old_count: 5,
        new_start: 10,
        new_count: 5,
        rows: vec![mk(RowKind::Ctx)],
    };
    let zero_div = hunk_divider_line(
        Badge {
            idx: 0,
            total: Some(1),
        },
        &zero_hunk,
        0,
        false,
        80,
        &theme,
    );
    assert!(zero_div.to_string().contains("1/1 ────"));
    assert!(!zero_div.to_string().contains("0 lines"));

    // Zero-change hunk with hidden gap -> shows gap + ▲ without count badge
    let zero_gap_div = hunk_divider_line(
        Badge {
            idx: 0,
            total: Some(1),
        },
        &zero_hunk,
        30,
        false,
        80,
        &theme,
    );
    assert!(zero_gap_div.to_string().contains("1/1 · 30 ▲ ────"));
    assert!(!zero_gap_div.to_string().contains("0 lines"));

    // With movs (both source and target count towards modified lines)
    h.rows.push(mk(RowKind::Mov));
    let with_movs = hunk_divider_line(
        Badge {
            idx: 1,
            total: Some(2),
        },
        &h,
        0,
        false,
        80,
        &theme,
    );
    assert!(with_movs.to_string().contains("2/2 −1 +4 ~1 ≈1 ────"));
    assert!(!with_movs.to_string().contains("lines:"));
    assert_eq!(
        find_span_color(&with_movs, "≈1"),
        Some(crate::view::to_color(ui.count_movs))
    );

    // Single line hidden on interior hunk
    let single = hunk_divider_line(
        Badge {
            idx: 1,
            total: Some(2),
        },
        &h,
        1,
        false,
        80,
        &DiffuseTheme::dark(),
    );
    assert!(single.to_string().contains("· ▼ 1 ▲ ────"));

    // Top gap divider (50 lines hidden at top of file: ▲ only, no ▼)
    let top_gap = hunk_divider_line(
        Badge {
            idx: 0,
            total: Some(1),
        },
        &h,
        50,
        false,
        80,
        &DiffuseTheme::dark(),
    );
    assert!(top_gap.to_string().contains("· 50 ▲ ────"));
    assert!(!top_gap.to_string().contains('▼'));

    // Bottom gap divider — 4-dash prefix, ▼ + count, and 4-dash postfix
    let bottom = bottom_gap_divider_text(80);
    assert_eq!(bottom, "──── ▼ 80 ────");
    assert!(!bottom.contains('▲'));
    assert_eq!(bottom_gap_divider_arrow_cols(80).down, Some(5));
    assert_eq!(bottom_gap_divider_arrow_cols(80).up, None);
    assert_eq!(
        bottom_gap_divider_arrow_cols(0),
        DividerArrowCols::default()
    );
}

#[test]
fn test_hunk_divider_uses_four_dash_prefix_and_postfix() {
    let h = dummy_hunk();

    // Hunk divider text must start with exactly "──── " and end with " ────".
    let txt = hunk_divider_text(
        Badge {
            idx: 0,
            total: Some(1),
        },
        &h,
        0,
    );
    assert!(
        txt.starts_with("──── "),
        "hunk divider must start with '──── ' (4 dashes), got: {txt:?}"
    );
    assert!(
        txt.ends_with(" ────"),
        "hunk divider must end with ' ────' (4 dashes), got: {txt:?}"
    );

    // Bottom gap divider text must also start with "──── " and end with "
    // ────".
    let btxt = bottom_gap_divider_text(5);
    assert!(
        btxt.starts_with("──── "),
        "bottom gap divider must start with '──── ' (4 dashes), got: {btxt:?}"
    );
    assert!(
        btxt.ends_with(" ────"),
        "bottom gap divider must end with ' ────' (4 dashes), got: {btxt:?}"
    );
}

#[test]
fn test_hunk_divider_wraps_across_segments_when_wide() {
    use crate::core::{parse::RowKind, wire::OutputRow};
    let mk = |kind: RowKind| OutputRow {
        kind,
        mov_side: None,
        new_line: None,
        old_line: None,
        runs: Vec::new(),
        wholesale: false,
        group: None,
    };
    let h = OutputHunk {
        old_start: 1,
        old_count: 5,
        new_start: 1,
        new_count: 8,
        rows: (0..50).map(|_| mk(RowKind::Add)).collect(),
    };
    let txt = hunk_divider_text(
        Badge {
            idx: 1,
            total: Some(2),
        },
        &h,
        400,
    );
    let txt_w = display_width(txt);
    assert!(
        txt_w > 20,
        "test setup: hunk divider text must be wider than 20, got {txt_w}"
    );

    // Segment 0 contains the first 20 visual columns
    let seg0 = hunk_divider_segment_line(
        Badge {
            idx: 1,
            total: Some(2),
        },
        &h,
        400,
        false,
        false,
        0,
        20,
        &DiffuseTheme::dark(),
    );
    assert!(seg0.to_string().contains("──── 2/2 +50 ·"));

    // Segment 1 contains the wrapped continuation
    let seg1 = hunk_divider_segment_line(
        Badge {
            idx: 1,
            total: Some(2),
        },
        &h,
        400,
        false,
        false,
        20,
        20,
        &DiffuseTheme::dark(),
    );
    assert!(seg1.width() > 0);
}

#[test]
fn test_divider_seg_count_drops_bar_only_trailing_segment() {
    // 16 columns of text: at width 14–15 the leftover is only trailing
    // dashes, so no segment just for the bar.
    assert_eq!(divider_seg_count("──── H1 · x ────", 14), 1);
    assert_eq!(divider_seg_count("──── H1 · x ────", 15), 1);
    // Exact fit stays one segment.
    let txt = "──── H1 · x ────";
    assert_eq!(divider_seg_count(txt, display_width(txt)), 1);
}

#[test]
fn test_divider_seg_count_keeps_salient_trailing_segment() {
    // Leftover holds text content: the wrap stays.
    let txt = "──── 1/1 · 3 more lines ────";
    let w = display_width(txt) - 6;
    assert_eq!(divider_seg_count(txt, w), 2);
    // Narrow widths still wrap mid-content.
    assert_eq!(divider_seg_count(txt, 10), 3);
}

#[test]
fn test_divider_seg_count_never_below_one() {
    assert_eq!(divider_seg_count("────", 1), 1);
    assert_eq!(divider_seg_count("", 80), 1);
}
