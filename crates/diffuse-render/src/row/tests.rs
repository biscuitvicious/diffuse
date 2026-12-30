use diffuse_syntax::color::TokenColor;

use super::*;
use crate::{
    ansi::ColorExt,
    core::{
        merge::RunKind,
        parse::RowKind,
        wire::{GroupGlyph, ModSide, OutputRun},
    },
    span::StyledSpan,
    theme::{Cursor, DiffKind, DiffuseTheme},
};

fn span_run(kind: RunKind, color: TokenColor, sgr: Option<u32>, text: &str) -> OutputRun {
    OutputRun {
        kind,
        color,
        sgr,
        text: text.to_string().into(),
    }
}

fn span_text(spans: &[crate::span::StyledSpan]) -> String {
    spans.iter().map(|span| span.text.as_str()).collect()
}

#[test]
fn test_indent_only_ctx_row_highlights_indent_runs_in_unified_and_split() {
    let theme = DiffuseTheme::dark();
    let ctx_bg = theme.palette[Cursor::Rest][DiffKind::Ctx].surface.bg;
    let s_del = theme.row_style(RowKind::Del);
    let s_mod = theme.row_style(RowKind::Mod);

    let runs = vec![
        OutputRun {
            kind: RunKind::Del,
            color: TokenColor::Default,
            sgr: None,
            text: "    ".into(),
        },
        OutputRun {
            kind: RunKind::Add,
            color: TokenColor::Default,
            sgr: None,
            text: "        ".into(),
        },
        OutputRun {
            kind: RunKind::Ctx,
            color: TokenColor::Function,
            sgr: None,
            text: "work()".into(),
        },
    ];

    // 1. display_text includes merged Del+Add+Ctx runs for indent-only Ctx
    assert_eq!(
        display_text("        work()", false, RowKind::Ctx, &runs, 0, true),
        "            work()"
    );

    // 2. Unified row_segment_spans: Ctx line_bg, Del fill + strike on deleted
    //    indent, Add word_bg on added indent, Ctx bg on code.
    let seg = row_segment_spans(
        "        work()",
        false,
        RowKind::Ctx,
        None,
        None,
        &runs,
        0,
        usize::MAX,
        vec![StyledSpan::plain("   10  ")],
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    assert_eq!(seg.line_bg, Some(ctx_bg));
    let del_span = seg.spans.iter().find(|s| s.text == "    ").unwrap();
    assert_eq!(del_span.bg, s_del.fill_bg);
    assert_eq!(del_span.fg, Some(s_del.fill_fg));
    assert!(del_span.strikethrough);
    let add_span = seg.spans.iter().find(|s| s.text == "        ").unwrap();
    assert_eq!(add_span.bg, s_mod.fill_bg);
    assert!(!add_span.strikethrough);
    let code_span = seg.spans.iter().find(|s| s.text == "work()").unwrap();
    assert_eq!(code_span.bg, Some(ctx_bg));

    // 3. Split side_by_side_row_segment_spans: left pane gets Del+Ctx on Ctx bg
    //    (no Add spaces), right pane gets Add+Ctx on Ctx bg (no Del spaces).
    let row = crate::core::wire::OutputRow {
        kind: RowKind::Ctx,
        mov_side: None,
        old_line: Some(10),
        new_line: Some(10),
        runs,
        wholesale: false,
        group: None,
    };
    let l_pref =
        styled_split_left_prefix_spans(RowKind::Ctx, None, None, Some(10), false, None, &theme, 3);
    let r_pref =
        styled_split_right_prefix_spans(RowKind::Ctx, None, None, Some(10), false, None, &theme, 3);
    let sbs = side_by_side_row_segment_spans(
        &row, 0, 39, 40, l_pref, r_pref, false, false, 0, true, true, &theme,
    );
    assert_eq!(sbs.line_bg, Some(ctx_bg));
    let div_idx = sbs.spans.iter().position(|s| s.text == "│").unwrap();
    let left_spans = &sbs.spans[..div_idx];
    let right_spans = &sbs.spans[div_idx + 1..];
    assert!(
        left_spans
            .iter()
            .any(|s| s.text == "    " && s.bg == s_del.fill_bg && s.strikethrough),
        "left pane must highlight deleted indent on Ctx bg: {left_spans:?}"
    );
    assert!(
        !left_spans.iter().any(|s| s.bg == s_mod.fill_bg),
        "left pane must not render Add indent fill: {left_spans:?}"
    );
    assert!(
        right_spans
            .iter()
            .any(|s| s.text == "        " && s.bg == s_mod.fill_bg && !s.strikethrough),
        "right pane must highlight added indent on Ctx bg: {right_spans:?}"
    );
    assert!(
        !right_spans.iter().any(|s| s.strikethrough),
        "right pane must not render Del indent strike: {right_spans:?}"
    );
}

#[test]
fn test_expanded_mod_prefix_spans_and_row_segment_spans() {
    yansi::enable();
    use diffuse_core::ModSide;
    let theme = DiffuseTheme::dark();
    let mod_gutter = &theme.palette[Cursor::Rest][DiffKind::Mod].gutter;
    let del_gutter = &theme.palette[Cursor::Rest][DiffKind::Del].gutter;
    let add_gutter = &theme.palette[Cursor::Rest][DiffKind::Add].gutter;
    let s_del = theme.row_style(RowKind::Del);
    let s_add = theme.row_style(RowKind::Add);
    let s_mod = theme.row_style(RowKind::Mod);

    let runs = vec![
        span_run(RunKind::Ctx, TokenColor::Keyword, None, "let "),
        span_run(RunKind::Del, TokenColor::Default, None, "old"),
        span_run(RunKind::Add, TokenColor::Default, None, "new"),
        span_run(RunKind::Ctx, TokenColor::Default, None, " = 1;"),
    ];

    // 1. Del half: ┌ (mod orange) on left, old_line, ~ (mod orange), - (del icon color)
    let del_prefix = styled_prefix_spans(
        RowKind::Mod,
        None,
        Some(ModSide::Del),
        Some(GroupGlyph::Top),
        None,
        Some(20),
        Some(10),
        &runs,
        true,
        None,
        &theme,
    );
    assert_eq!(del_prefix[0].fg, Some(mod_gutter.icon.color));
    assert_eq!(del_prefix[0].text, "┌");
    assert_eq!(del_prefix[1].fg, Some(del_gutter.num.color));
    assert!(del_prefix[1].text.contains("10"));
    assert_eq!(del_prefix[2].fg, Some(mod_gutter.icon.color));
    assert_eq!(del_prefix[2].text, "~");
    assert_eq!(del_prefix[3].fg, Some(del_gutter.icon.color));
    assert_eq!(del_prefix[3].text, "-");

    // 2. Add half: └ (mod orange) on left, new_line, ~ (mod orange), + (add icon color)
    let add_prefix = styled_prefix_spans(
        RowKind::Mod,
        None,
        Some(ModSide::Add),
        Some(GroupGlyph::Bottom),
        None,
        Some(20),
        Some(10),
        &runs,
        true,
        None,
        &theme,
    );
    assert_eq!(add_prefix[0].fg, Some(mod_gutter.icon.color));
    assert_eq!(add_prefix[0].text, "└");
    assert_eq!(add_prefix[1].fg, Some(add_gutter.num.color));
    assert!(add_prefix[1].text.contains("20"));
    assert_eq!(add_prefix[2].fg, Some(mod_gutter.icon.color));
    assert_eq!(add_prefix[2].text, "~");
    assert_eq!(add_prefix[3].fg, Some(add_gutter.icon.color));
    assert_eq!(add_prefix[3].text, "+");

    // 2b. Unframed expanded mod (group_glyph = None, used by reflowed ungrouped
    // rows)
    let unboxed_del = styled_prefix_spans(
        RowKind::Mod,
        None,
        Some(ModSide::Del),
        None,
        None,
        Some(20),
        Some(10),
        &runs,
        true,
        None,
        &theme,
    );
    assert_eq!(span_text(&unboxed_del), "    10~-");
    let unboxed_add = styled_prefix_spans(
        RowKind::Mod,
        None,
        Some(ModSide::Add),
        None,
        None,
        Some(20),
        Some(10),
        &runs,
        true,
        None,
        &theme,
    );
    assert_eq!(span_text(&unboxed_add), "    20~+");

    // 3. Del row segment: filters out "new", styles "old" with del_bg &
    //    strikethrough, and renders unchanged Ctx runs ("let ", " = 1;") in
    //    uniform del_fg on del tint_bg without syntax coloring.
    let del_line = row_segment_spans(
        "let old = 1;",
        false,
        RowKind::Mod,
        None,
        Some(ModSide::Del),
        &runs,
        0,
        usize::MAX,
        del_prefix.clone(),
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    assert_eq!(del_line.line_bg, Some(s_del.tint_bg));
    let has_new_in_del = del_line.spans.iter().any(|s| s.text.contains("new"));
    assert!(!has_new_in_del, "del half must not contain add spans");
    let let_del_span = del_line
        .spans
        .iter()
        .find(|s| s.text == "let ")
        .expect("let span on del half");
    assert_eq!(let_del_span.fg, Some(s_del.fg));
    assert_eq!(let_del_span.bg, Some(s_del.tint_bg));
    assert!(!let_del_span.strikethrough);
    let old_span = del_line
        .spans
        .iter()
        .find(|s| s.text == "old")
        .expect("old span");
    assert!(old_span.strikethrough);
    assert_eq!(old_span.bg, s_del.fill_bg);
    assert_eq!(old_span.fg, Some(s_del.fill_fg));

    // 3b. ANSI full-row fast path matches row_segment_spans for ModSide::Del.
    let del_ansi = super::segment::render_row_segment_with_mod_side(
        "let old = 1;",
        false,
        RowKind::Mod,
        None,
        Some(ModSide::Del),
        &runs,
        0,
        usize::MAX,
        &del_prefix,
        false,
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    let del_surface = &theme.palette[Cursor::Rest][DiffKind::Del].surface;
    let expected_del_fg = format!("{}let ", del_surface.fg.fg_code());
    let expected_del_fill_fg = format!("{}old", del_surface.fill_fg.unwrap().fg_code());
    assert!(
        del_ansi.contains(&expected_del_fg),
        "ANSI fast path must render ModSide::Del Ctx tokens in uniform del_fg: {del_ansi:?}"
    );
    assert!(
        del_ansi.contains(&expected_del_fill_fg),
        "ANSI fast path must render struck ModSide::Del spans in del_fill_fg: {del_ansi:?}"
    );
    assert!(
        !del_ansi.contains("\x1b[38;5;147mlet "),
        "ANSI fast path must not apply keyword syntax color on ModSide::Del: {del_ansi:?}"
    );

    // 4. Add row segment: filters out "old", styles "new" with word_bg and
    //    resolves Ctx runs on the Add syntax channel (e.g. TokenColor::Url).
    let add_line = row_segment_spans(
        "let new = 1;",
        false,
        RowKind::Mod,
        None,
        Some(ModSide::Add),
        &runs,
        0,
        usize::MAX,
        add_prefix,
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    assert_eq!(add_line.line_bg, Some(s_add.tint_bg));
    let has_old_in_add = add_line.spans.iter().any(|s| s.text.contains("old"));
    assert!(!has_old_in_add, "add half must not contain del spans");
    let new_span = add_line
        .spans
        .iter()
        .find(|s| s.text == "new")
        .expect("new span");
    assert!(!new_span.strikethrough);
    assert_eq!(new_span.bg, s_mod.fill_bg);

    // 4b. TokenColor::Url on ModSide::Add resolves through RowKind::Add syntax
    //     channel (add_url, distinct from ctx_url) on both span and ANSI paths.
    let url_runs = vec![
        span_run(RunKind::Ctx, TokenColor::Url, None, "https://a.test"),
        span_run(RunKind::Del, TokenColor::Default, None, "/old"),
        span_run(RunKind::Add, TokenColor::Default, None, "/new"),
    ];
    let url_add_line = row_segment_spans(
        "https://a.test/new",
        false,
        RowKind::Mod,
        None,
        Some(ModSide::Add),
        &url_runs,
        0,
        usize::MAX,
        vec![],
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    let url_span = url_add_line
        .spans
        .iter()
        .find(|s| s.text == "https://a.test")
        .expect("url span");
    assert_eq!(
        url_span.fg,
        theme.token_color(TokenColor::Url, RowKind::Add),
        "ModSide::Add Ctx runs must use Add syntax channel"
    );
    let url_add_ansi = super::segment::render_row_segment_with_mod_side(
        "https://a.test/new",
        false,
        RowKind::Mod,
        None,
        Some(ModSide::Add),
        &url_runs,
        0,
        usize::MAX,
        &[],
        false,
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    assert!(
        url_add_ansi.contains("\x1b[38;5;250mhttps://a.test"),
        "ANSI fast path must use Add syntax channel for ModSide::Add Ctx runs: {url_add_ansi:?}"
    );
}

#[test]
fn test_mod_side_del_prefix_suppresses_italic_on_box_and_icon() {
    let theme = DiffuseTheme::dark();
    let runs = vec![
        span_run(RunKind::Del, TokenColor::Default, None, "old"),
        span_run(RunKind::Add, TokenColor::Default, None, "new"),
    ];
    let del_prefix = styled_prefix_spans(
        RowKind::Mod,
        None,
        Some(ModSide::Del),
        Some(GroupGlyph::Top),
        None,
        Some(20),
        Some(10),
        &runs,
        false,
        None,
        &theme,
    );
    let mut out = String::new();
    write_row_segment(
        &mut out,
        "let old = 1;",
        false,
        RowKind::Mod,
        None,
        Some(ModSide::Del),
        &runs,
        0,
        usize::MAX,
        &del_prefix,
        false,
        false,
        false,
        0,
        true,
        true,
        &theme,
    )
    .unwrap();

    // Line number 10 is styled with italic (fused SGR starting with 3;)
    assert!(
        out.contains("\x1b[3;") || out.contains("\x1b[3m"),
        "line number should have italic: {out:?}"
    );
    // Box glyph ┌ comes before italic line number 10, and italic is turned off
    // with \x1b[23m between line number 10 and the `-` icon.
    let box_pos = out.find("┌").expect("box glyph ┌");
    let num_pos = out.find("10").expect("line number 10");
    let italic_off_pos = out.find("\x1b[23m").expect("italic off code");
    let sign_pos = out[num_pos..].find('-').expect("del sign -") + num_pos;
    assert!(
        box_pos < num_pos && num_pos < italic_off_pos && italic_off_pos < sign_pos,
        "box glyph must precede italic number 10, and italic must be turned off before '-': {out:?}"
    );
}

#[test]
fn test_row_display_visual_width_and_side_by_side_parity() {
    use crate::{
        core::{
            parse::{PeerGroup, RowKind},
            wire::{ModSide, MovSide, OutputRow},
        },
        width::display_width,
    };

    let mk = |kind: RunKind, text: &str| OutputRun {
        kind,
        color: TokenColor::Default,
        sgr: None,
        text: text.into(),
    };

    let sample_rows = vec![
        // Empty runs
        OutputRow {
            kind: RowKind::Ctx,
            mov_side: None,
            old_line: Some(1),
            new_line: Some(1),
            runs: vec![],
            wholesale: false,
            group: None,
        },
        // Pure printable ASCII multi-run Mod
        OutputRow {
            kind: RowKind::Mod,
            mov_side: None,
            old_line: Some(2),
            new_line: Some(2),
            runs: vec![
                mk(RunKind::Ctx, "let "),
                mk(RunKind::Del, "old_name"),
                mk(RunKind::Add, "new_name_longer"),
                mk(RunKind::Ctx, " = 42;"),
            ],
            wholesale: false,
            group: None,
        },
        // Tabs spanning run boundaries (tests mod-4 tab stops across runs)
        OutputRow {
            kind: RowKind::Mod,
            mov_side: None,
            old_line: Some(3),
            new_line: Some(3),
            runs: vec![
                mk(RunKind::Ctx, "a"),
                mk(RunKind::Del, "\tb"),
                mk(RunKind::Add, "c\td"),
                mk(RunKind::Ctx, "\t\te"),
            ],
            wholesale: false,
            group: None,
        },
        // Combining mark straddling a run boundary (e + \u{0301})
        OutputRow {
            kind: RowKind::Mod,
            mov_side: None,
            old_line: Some(4),
            new_line: Some(4),
            runs: vec![
                mk(RunKind::Ctx, "cafe"),
                mk(RunKind::Add, "\u{0301} 日本語 👨‍👩‍👧‍👦"),
            ],
            wholesale: false,
            group: None,
        },
        // Single-run Unicode + control bytes (ANSI / bell / CRLF)
        OutputRow {
            kind: RowKind::Add,
            mov_side: None,
            old_line: None,
            new_line: Some(5),
            runs: vec![mk(RunKind::Add, "─── \x1b[31mhi\x07\r\n")],
            wholesale: false,
            group: None,
        },
        // Peer-group Add row with MovedTgt + Ctx
        OutputRow {
            kind: RowKind::Add,
            mov_side: None,
            old_line: None,
            new_line: Some(6),
            runs: vec![mk(RunKind::MovedTgt, "moved"), mk(RunKind::Add, "\tadded")],
            wholesale: false,
            group: Some(PeerGroup {
                id: crate::core::parse::GroupId(1),
                slot: 0,
                slots: 2,
                n: 1,
                m: 2,
            }),
        },
        // MovSrc row
        OutputRow {
            kind: RowKind::Mov,
            mov_side: Some(MovSide::Src),
            old_line: Some(7),
            new_line: None,
            runs: vec![
                mk(RunKind::MovedSrc, "fn "),
                mk(RunKind::Del, "gone"),
                mk(RunKind::Ctx, "()"),
            ],
            wholesale: false,
            group: None,
        },
        // Indent-only Ctx row with edit runs
        OutputRow {
            kind: RowKind::Ctx,
            mov_side: None,
            old_line: Some(8),
            new_line: Some(8),
            runs: vec![
                mk(RunKind::Del, "\t"),
                mk(RunKind::Add, "    "),
                mk(RunKind::Ctx, "body();"),
            ],
            wholesale: false,
            group: None,
        },
    ];

    for row in &sample_rows {
        for raw_diff in [false, true] {
            for word_diff in [false, true] {
                for col_offset in [0, 1, 3, 8, 50] {
                    for mod_side in [None, Some(ModSide::Del), Some(ModSide::Add)] {
                        if raw_diff && mod_side.is_some() {
                            continue;
                        }
                        let text = match mod_side {
                            Some(ModSide::Del) => row.old_text(),
                            Some(ModSide::Add) => row.new_text(),
                            None => row.text(),
                        };
                        let expected = if raw_diff {
                            display_width(expand_tabs(&text, 4))
                        } else {
                            let runs = if mod_side.is_some() {
                                &[][..]
                            } else {
                                &row.runs[..]
                            };
                            let disp = display_text(
                                &text,
                                row.is_peer(),
                                row.kind,
                                runs,
                                col_offset,
                                word_diff,
                            );
                            display_width(expand_tabs(&disp, 4))
                        };
                        let actual = row_display_visual_width(
                            row, mod_side, raw_diff, col_offset, word_diff,
                        );
                        assert_eq!(
                            actual, expected,
                            "unified width mismatch for kind={:?} raw={raw_diff} word={word_diff} off={col_offset} side={mod_side:?} runs={:?}",
                            row.kind, row.runs
                        );
                    }

                    // Side-by-side parity against pane_text_seg_count
                    for (left_cols, right_cols) in [(10, 10), (17, 23), (80, 80)] {
                        let exp_l = if is_left_active(row.kind, row.mov_side) {
                            pane_text_seg_count(&row.old_text(), left_cols, col_offset)
                        } else {
                            0
                        };
                        let exp_r = if is_right_active(row.kind, row.mov_side) {
                            pane_text_seg_count(&row.new_text(), right_cols, col_offset)
                        } else {
                            0
                        };
                        let expected_sbs = exp_l.max(exp_r).max(1);
                        let actual_sbs =
                            side_by_side_row_seg_count(row, left_cols, right_cols, col_offset);
                        assert_eq!(
                            actual_sbs, expected_sbs,
                            "sbs seg_count mismatch for kind={:?} off={col_offset} cols=({left_cols},{right_cols}) runs={:?}",
                            row.kind, row.runs
                        );
                    }
                }
            }
        }
    }
}
