use super::*;
use crate::{
    ansi::ColorExt,
    core::{
        merge::RunKind,
        parse::{GroupId, PeerGroup, RowKind, Spans},
        wire::{GroupGlyph, ModSide, MovSide, OutputRun},
    },
    span::StyledSpan,
    theme::{Cursor, DiffKind, DiffuseTheme},
};
use diffuse_syntax::color::TokenColor;

/// Compound peer group fixture: grouped rows render the reflow `~` markers.
fn peer_group() -> PeerGroup {
    PeerGroup {
        id: GroupId(7),
        slot: 0,
        slots: 3,
        n: 2,
        m: 3,
    }
}

/// Emit gutter prefix spans with the exact CLI spelling, mirroring what
/// `write_row_segment` does for first-segment prefixes.
#[allow(clippy::too_many_arguments)]
fn emitted_prefix(
    kind: RowKind,
    mov_side: Option<MovSide>,
    group: Option<PeerGroup>,
    new_line: Option<u32>,
    old_line: Option<u32>,
    runs: &[OutputRun],
    in_hunk: bool,
    theme: &DiffuseTheme,
) -> String {
    let spans = styled_prefix_spans(
        kind, mov_side, None, None, group, new_line, old_line, runs, in_hunk, None, theme,
    );
    let mut out = String::new();
    let is_mov_src = mov_side == Some(MovSide::Src);
    let mid_italic_off = kind == RowKind::Del || is_mov_src;
    write_gutter_prefix(&mut out, &spans, mid_italic_off, true).unwrap();
    out
}

#[test]
fn test_prefix_gutters() {
    let r_add = prefix_of(RowKind::Add, None, None, Some(42), None, &[]);
    assert_eq!(r_add, "    42 +");

    let r_del = prefix_of(RowKind::Del, None, None, None, Some(10), &[]);
    assert_eq!(r_del, "    10 -");

    // Non-group 1-to-1 mod row styles with right-aligned ~ ("    55 ~")
    let r_mod = prefix_of(RowKind::Mod, None, None, Some(55), Some(54), &[]);
    assert_eq!(r_mod, "    55 ~");

    // Moved source/target rows carry ≈- and ≈+ to the right of line numbers.
    let r_mov_src = prefix_of(RowKind::Mov, Some(MovSide::Src), None, None, Some(10), &[]);
    assert_eq!(r_mov_src, "    10≈-");
    let r_mov_tgt = prefix_of(RowKind::Mov, Some(MovSide::Tgt), None, Some(42), None, &[]);
    assert_eq!(r_mov_tgt, "    42≈+");
}

#[test]
fn test_prefix_group_gutters() {
    // Grouped peer mod row draws heavy box frame in col 0 (left of numbers) and
    // ~ on the right ("┌  141 ~")
    let r_peer_mod = prefix_of(
        RowKind::Mod,
        None,
        Some(peer_group()),
        Some(141),
        Some(140),
        &[],
    );
    assert_eq!(r_peer_mod, "┌  141 ~");

    // Grouped peer add row draws box frame on left, + on right ("┌  140 +")
    let r_peer_add = prefix_of(RowKind::Add, None, Some(peer_group()), Some(140), None, &[]);
    assert_eq!(r_peer_add, "┌  140 +");

    // Grouped peer del row draws box frame on left, - on right ("┌  140 -")
    let r_peer_del = prefix_of(RowKind::Del, None, Some(peer_group()), None, Some(140), &[]);
    assert_eq!(r_peer_del, "┌  140 -");

    // Explicit GroupGlyph overrides slot fallback (Mid/Bottom)
    let r_peer_mid = prefix_of_with_mod_side(
        RowKind::Add,
        None,
        None,
        Some(GroupGlyph::Mid),
        Some(peer_group()),
        Some(142),
        None,
        &[],
    );
    assert_eq!(r_peer_mid, "│  142 +");
    let r_peer_bot = prefix_of_with_mod_side(
        RowKind::Add,
        None,
        None,
        Some(GroupGlyph::Bottom),
        Some(peer_group()),
        Some(143),
        None,
        &[],
    );
    assert_eq!(r_peer_bot, "└  143 +");

    // Grouped moved rows draw box frame on left and ≈-/≈+ on right
    let r_peer_mov_src = prefix_of(
        RowKind::Mov,
        Some(MovSide::Src),
        Some(peer_group()),
        None,
        Some(140),
        &[],
    );
    assert_eq!(r_peer_mov_src, "┌  140≈-");
    let r_peer_mov_tgt = prefix_of(
        RowKind::Mov,
        Some(MovSide::Tgt),
        Some(peer_group()),
        Some(141),
        None,
        &[],
    );
    assert_eq!(r_peer_mov_tgt, "┌  141≈+");
}

#[test]
fn test_styled_prefix_group_and_non_group() {
    yansi::enable();
    let theme = DiffuseTheme::dark();

    // Non-group mod row has right-aligned ~ ("    55 ~")
    let s_mod = emitted_prefix(
        RowKind::Mod,
        None,
        None,
        Some(55),
        Some(54),
        &[],
        true,
        &theme,
    );
    assert_eq!(crate::ansi::strip_ansi(&s_mod), "    55 ~");
    assert!(
        s_mod.contains(
            &theme.palette[Cursor::Rest][DiffKind::Mod]
                .gutter
                .icon
                .color
                .fg_code()
        )
    );

    // Grouped peer mod row has box frame on left + ~ on right ("┌  141 ~")
    let s_peer_mod = emitted_prefix(
        RowKind::Mod,
        None,
        Some(peer_group()),
        Some(141),
        Some(140),
        &[],
        true,
        &theme,
    );
    assert_eq!(crate::ansi::strip_ansi(&s_peer_mod), "┌  141 ~");
    assert!(
        s_peer_mod.contains(
            &theme.palette[Cursor::Rest][DiffKind::Mod]
                .gutter
                .icon
                .color
                .fg_code()
        )
    );

    // Grouped peer add row has box frame on left + on right ("┌  140 +")
    let s_peer_add = emitted_prefix(
        RowKind::Add,
        None,
        Some(peer_group()),
        Some(140),
        None,
        &[],
        true,
        &theme,
    );
    assert_eq!(crate::ansi::strip_ansi(&s_peer_add), "┌  140 +");
    assert!(
        s_peer_add.contains(
            &theme.palette[Cursor::Rest][DiffKind::Mod]
                .gutter
                .icon
                .color
                .fg_code()
        )
    );
    assert!(
        s_peer_add.contains(
            &theme.palette[Cursor::Rest][DiffKind::Add]
                .gutter
                .icon
                .color
                .fg_code()
        )
    );
    // Peer add numbers use standard add number color (green) after box glyph
    assert!(
        s_peer_add.contains(
            &theme.palette[Cursor::Rest][DiffKind::Add]
                .gutter
                .num
                .color
                .fg_code()
        ),
        "peer add number must match standard add number color: {s_peer_add:?}"
    );

    // Grouped peer del row has box frame on left - on right ("┌  140 -")
    let s_peer_del = emitted_prefix(
        RowKind::Del,
        None,
        Some(peer_group()),
        None,
        Some(140),
        &[],
        true,
        &theme,
    );
    assert_eq!(crate::ansi::strip_ansi(&s_peer_del), "┌  140 -");
    assert!(
        s_peer_del.contains(
            &theme.palette[Cursor::Rest][DiffKind::Mod]
                .gutter
                .icon
                .color
                .fg_code()
        )
    );
    assert!(
        s_peer_del.contains(
            &theme.palette[Cursor::Rest][DiffKind::Del]
                .gutter
                .icon
                .color
                .fg_code()
        )
    );
    // Peer del numbers use standard del number color (red) in italic style
    assert!(
        s_peer_del.contains(
            &theme.palette[Cursor::Rest][DiffKind::Del]
                .gutter
                .num
                .color
                .italic_fg_code()
        ),
        "peer del number must use standard del number color in italic style: {s_peer_del:?}"
    );
    assert!(
        s_peer_del.contains("\x1b[23m"),
        "peer del must turn off italic after line number: {s_peer_del:?}"
    );
}

#[test]
fn test_addition_row_with_all_common_runs_preserves_plus_gutter() {
    let runs = vec![OutputRun {
        kind: RunKind::Ctx,
        color: TokenColor::Default,
        sgr: None,
        text: "    syntax::{".into(),
    }];
    let r_add = prefix_of(RowKind::Add, None, None, Some(53), None, &runs);
    assert_eq!(
        r_add, "    53 +",
        "Leading add row must keep '+' in gutter even if runs are common"
    );
}

#[test]
fn test_render_addition_row_with_subword_styling() {
    let theme = DiffuseTheme::dark();
    let runs = vec![
        OutputRun {
            kind: RunKind::Ctx,
            color: TokenColor::Keyword,
            sgr: None,
            text: "pub fn ".into(),
        },
        OutputRun {
            kind: RunKind::Add,
            color: TokenColor::Function,
            sgr: None,
            text: "render".into(),
        },
    ];
    let prefix = "  12 + ";
    let rendered = render_row_segment(
        "pub fn render",
        false,
        RowKind::Add,
        None,
        &runs,
        0,
        13,
        &[StyledSpan::plain(prefix)],
        false,
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    assert!(rendered.contains("pub fn "));
    assert!(rendered.contains("render"));
    assert!(rendered.contains(prefix));
}

#[test]
fn test_grapheme_clusters_never_split() {
    let theme = DiffuseTheme::dark();
    // "e" + combining acute accent = ONE grapheme cluster; "x" the second.
    let text = "e\u{301}x";
    let runs = vec![OutputRun {
        kind: RunKind::Ctx,
        color: TokenColor::Default,
        sgr: None,
        text: text.into(),
    }];
    let prefix = "   1  ";
    // seg [0,1) in grapheme units must keep the whole cluster, not split it.
    let seg = render_row_segment(
        text,
        false,
        RowKind::Ctx,
        None,
        &runs,
        0,
        1,
        &[StyledSpan::plain(prefix)],
        false,
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    assert!(
        seg.contains("e\u{301}"),
        "a grapheme cluster must survive slicing: {seg:?}"
    );
    assert!(!seg.contains('x'));

    // col_offset=1 skips one grapheme (the whole cluster), landing on "x".
    let off = render_row_segment(
        text,
        false,
        RowKind::Ctx,
        None,
        &runs,
        0,
        1,
        &[StyledSpan::plain(prefix)],
        false,
        false,
        false,
        1,
        true,
        true,
        &theme,
    );
    assert!(
        off.contains('x'),
        "offset must land on the second grapheme: {off:?}"
    );
    assert!(!off.contains("e\u{301}"));
}

#[test]
fn test_syntax_on_toggle_disables_token_colors() {
    yansi::enable();
    let theme = DiffuseTheme::dark();
    let runs = vec![OutputRun {
        kind: RunKind::Ctx,
        color: TokenColor::Keyword,
        sgr: Some(1),
        text: "fn".into(),
    }];
    let prefix = "   1  ";
    let on = render_row_segment(
        "fn",
        false,
        RowKind::Ctx,
        None,
        &runs,
        0,
        2,
        &[StyledSpan::plain(prefix)],
        false,
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    assert!(
        on.contains("\x1b[38;5;"),
        "syntax on must color the token: {on:?}"
    );
    let off = render_row_segment(
        "fn",
        false,
        RowKind::Ctx,
        None,
        &runs,
        0,
        2,
        &[StyledSpan::plain(prefix)],
        false,
        false,
        false,
        0,
        true,
        false,
        &theme,
    );
    assert!(
        !off.contains("\x1b[38;5;"),
        "syntax off must leave the token plain: {off:?}"
    );
}

#[test]
fn test_col_offset_applies_to_token_runs() {
    let theme = DiffuseTheme::dark();
    let runs = vec![
        OutputRun {
            kind: RunKind::Ctx,
            color: TokenColor::Keyword,
            sgr: None,
            text: "pub fn ".into(),
        },
        OutputRun {
            kind: RunKind::Add,
            color: TokenColor::Function,
            sgr: None,
            text: "render".into(),
        },
    ];
    let prefix = "  12 + ";
    let rendered = render_row_segment(
        "pub fn render",
        false,
        RowKind::Add,
        None,
        &runs,
        0,
        13,
        &[StyledSpan::plain(prefix)],
        false,
        false,
        false,
        4, // col_offset skips "pub "
        true,
        true,
        &theme,
    );
    assert!(
        !rendered.contains("pub"),
        "horizontal scroll must skip the first 4 chars, got: {rendered}"
    );
    assert!(rendered.contains("fn "));
    assert!(rendered.contains("render"));
}

#[test]
fn test_is_pure_deletion_mod_multibyte_unicode() {
    let text = "abc—def";
    let spans = Spans {
        del: vec![],
        add: vec![(0, 4)],
    };
    // Should not panic on multibyte character boundary
    let res = is_pure_deletion_mod(&spans, text);
    assert!(!res);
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

    // When highlight_trailing is false (intermediate wrapped segment), do not
    // highlight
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
fn test_render_moved_row_with_indentation_subwords() {
    yansi::enable();
    let theme = DiffuseTheme::dark();
    let runs = vec![
        OutputRun {
            kind: RunKind::Ctx,
            color: TokenColor::Default,
            sgr: None,
            text: "    ".into(),
        },
        OutputRun {
            kind: RunKind::Add,
            color: TokenColor::Default,
            sgr: None,
            text: "    ".into(),
        },
        OutputRun {
            kind: RunKind::Ctx,
            color: TokenColor::Function,
            sgr: None,
            text: "foo()".into(),
        },
    ];
    let prefix = "  10 ≈ ";
    let rendered = render_row_segment(
        "        foo()",
        true,
        RowKind::Add,
        None,
        &runs,
        0,
        usize::MAX,
        &[StyledSpan::plain(prefix)],
        false,
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    // Gutter prefix
    assert!(rendered.contains("  10 ≈ "));
    // Subline addition fill on the 4 added indentation spaces
    assert!(
        rendered.contains("\x1b[48;2;30;96;50m"),
        "added indentation spaces on moved row must receive green subline fill"
    );
}

#[test]
fn test_render_mod_row_with_indentation_subwords() {
    yansi::enable();
    let theme = DiffuseTheme::dark();
    let runs = vec![
        OutputRun {
            kind: RunKind::Ctx,
            color: TokenColor::Default,
            sgr: None,
            text: "    ".into(),
        },
        OutputRun {
            kind: RunKind::Add,
            color: TokenColor::Default,
            sgr: None,
            text: "    ".into(),
        },
        OutputRun {
            kind: RunKind::Ctx,
            color: TokenColor::Function,
            sgr: None,
            text: "bar()".into(),
        },
    ];
    let prefix = "  20 ~ ";
    let rendered = render_row_segment(
        "        bar()",
        false,
        RowKind::Mod,
        None,
        &runs,
        0,
        usize::MAX,
        &[StyledSpan::plain(prefix)],
        false,
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    assert!(rendered.contains("  20 ~ "));
    assert!(
        rendered.contains("\x1b[48;2;30;96;50m"),
        "added indentation spaces on mod row must receive green subline fill"
    );
}

#[test]
fn test_render_moved_source_del_row() {
    let theme = DiffuseTheme::dark();
    let s_del = theme.row_style(RowKind::Del);
    let runs = vec![OutputRun {
        kind: RunKind::Del,
        color: TokenColor::Default,
        sgr: None,
        text: "    foo()".into(),
    }];
    let prefix = "  15 ≈ ";
    let rendered = render_row_segment(
        "    foo()",
        false,
        RowKind::Del,
        None,
        &runs,
        0,
        usize::MAX,
        &[StyledSpan::plain(prefix)],
        false,
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    assert!(rendered.contains("  15 ≈ "));
    assert!(
        rendered.contains(&s_del.fg.fg_code()),
        "deleted source of move must have deletion foreground color"
    );
}

#[test]
fn test_mov_src_renders_like_del_row_in_movsrc_purple_without_strikethrough() {
    yansi::enable();
    let theme = DiffuseTheme::dark();
    let s_del = theme.row_style(RowKind::Del);
    let s_movsrc = theme.row_style_for_diff(DiffKind::MovSrc);
    let runs = vec![OutputRun {
        kind: RunKind::Del,
        color: TokenColor::Default,
        sgr: None,
        text: "    foo()".into(),
    }];
    let prefix = "  15 ≈ ";
    let rendered = render_row_segment(
        "    foo()",
        false,
        RowKind::Mov,
        Some(MovSide::Src),
        &runs,
        0,
        usize::MAX,
        &[StyledSpan::plain(prefix)],
        false,
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    assert!(rendered.contains("  15 ≈ "));
    assert!(
        rendered.contains(&s_movsrc.fg.fg_code()),
        "mov src must use movsrc purple foreground color: {rendered:?}"
    );
    assert!(
        rendered.contains(&s_movsrc.tint_bg()),
        "mov src must use dark purple movsrc tint background: {rendered:?}"
    );
    assert_ne!(
        s_movsrc.tint_bg, s_del.tint_bg,
        "movsrc tint background must be distinct from del red tint"
    );
    assert!(
        !rendered.contains("\x1b[9m"),
        "plain mov src must NOT have strikethrough styling"
    );
}

#[test]
fn test_moved_src_inline_spans_use_movsrc_purple_fill_and_fg() {
    let theme = DiffuseTheme::dark();
    let s_movsrc = theme.row_style_for_diff(DiffKind::MovSrc);
    let s_del = theme.row_style(RowKind::Del);
    let runs = vec![
        OutputRun {
            kind: RunKind::Ctx,
            color: TokenColor::Default,
            sgr: None,
            text: "fn f(".into(),
        },
        OutputRun {
            kind: RunKind::MovedSrc,
            color: TokenColor::Default,
            sgr: None,
            text: "track_h: usize,".into(),
        },
        OutputRun {
            kind: RunKind::Del,
            color: TokenColor::Default,
            sgr: None,
            text: " max_scroll: usize,".into(),
        },
    ];
    let seg = row_segment_spans(
        "fn f(track_h: usize, max_scroll: usize,",
        true,
        RowKind::Mod,
        None,
        None,
        &runs,
        0,
        usize::MAX,
        vec![StyledSpan::plain("  10~ ")],
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    let mov_span = seg
        .spans
        .iter()
        .find(|s| s.text == "track_h: usize,")
        .expect("MovedSrc span must be rendered");
    assert_eq!(mov_span.bg, s_movsrc.fill_bg);
    assert_eq!(mov_span.fg, Some(s_movsrc.fill_fg));
    assert!(mov_span.strikethrough);
    assert_ne!(mov_span.bg, s_del.fill_bg);

    let del_span = seg
        .spans
        .iter()
        .find(|s| s.text == " max_scroll: usize,")
        .expect("Del span must be rendered");
    assert_eq!(del_span.bg, s_del.fill_bg);
    assert_eq!(del_span.fg, Some(s_del.fill_fg));
    assert!(del_span.strikethrough);
}

#[test]
fn test_mov_src_with_del_and_ctx_runs_renders_strikethrough_del() {
    let theme = DiffuseTheme::dark();
    let runs = vec![
        OutputRun {
            kind: RunKind::Del,
            color: TokenColor::Default,
            sgr: None,
            text: "    ".into(),
        },
        OutputRun {
            kind: RunKind::Ctx,
            color: TokenColor::Function,
            sgr: None,
            text: "foo()".into(),
        },
    ];
    let prefix = "  15 ≈ ";
    let rendered = render_row_segment(
        "    foo()",
        false,
        RowKind::Mov,
        Some(MovSide::Src),
        &runs,
        0,
        usize::MAX,
        &[StyledSpan::plain(prefix)],
        false,
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    assert!(rendered.contains("  15 ≈ "));
    assert!(
        rendered.contains("\x1b[9m"),
        "mov src with Del run must have strikethrough styling on deleted run"
    );
    assert!(
        rendered.contains("\x1b[29m"),
        "mov src must turn off strikethrough after deleted run"
    );
}

#[test]
fn test_mov_tgt_filters_out_del_runs_no_strikethrough() {
    let theme = DiffuseTheme::dark();
    let runs = vec![
        OutputRun {
            kind: RunKind::Del,
            color: TokenColor::Default,
            sgr: None,
            text: "    ".into(),
        },
        OutputRun {
            kind: RunKind::Ctx,
            color: TokenColor::Function,
            sgr: None,
            text: "foo()".into(),
        },
    ];
    let prefix = "  20 ≈ ";
    let rendered = render_row_segment(
        "foo()",
        false,
        RowKind::Mov,
        Some(MovSide::Tgt),
        &runs,
        0,
        usize::MAX,
        &[StyledSpan::plain(prefix)],
        false,
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    assert!(rendered.contains("  20 ≈ "));
    assert!(
        !rendered.contains("\x1b[9m"),
        "mov tgt must NOT have strikethrough styling (del run should be filtered out)"
    );
    assert!(
        !rendered.contains("    foo()"),
        "mov tgt must not contain deleted spaces"
    );
    assert!(
        rendered.contains("foo()"),
        "mov tgt must contain target text"
    );
}

#[test]
fn test_mov_src_filters_out_add_runs() {
    let theme = DiffuseTheme::dark();
    let runs = vec![
        OutputRun {
            kind: RunKind::Add,
            color: TokenColor::Default,
            sgr: None,
            text: "    ".into(),
        },
        OutputRun {
            kind: RunKind::Ctx,
            color: TokenColor::Function,
            sgr: None,
            text: "foo()".into(),
        },
    ];
    let prefix = "  15 ≈ ";
    let rendered = render_row_segment(
        "foo()",
        false,
        RowKind::Mov,
        Some(MovSide::Src),
        &runs,
        0,
        usize::MAX,
        &[StyledSpan::plain(prefix)],
        false,
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    assert!(rendered.contains("  15 ≈ "));
    assert!(
        !rendered.contains("    foo()"),
        "mov src must NOT contain added text"
    );
    assert!(
        rendered.contains("foo()"),
        "mov src must contain source text"
    );
}

#[test]
fn test_mod_row_del_span_uses_del_fill_background() {
    yansi::enable();
    let theme = DiffuseTheme::dark();
    let s_del = theme.row_style(RowKind::Del);
    let runs = vec![
        OutputRun {
            kind: RunKind::Ctx,
            color: TokenColor::Default,
            sgr: None,
            text: "foo ".into(),
        },
        OutputRun {
            kind: RunKind::Del,
            color: TokenColor::Default,
            sgr: None,
            text: "bar".into(),
        },
    ];
    let rendered = render_row_segment(
        "foo bar",
        false,
        RowKind::Mod,
        None,
        &runs,
        0,
        usize::MAX,
        &[StyledSpan::plain("  15~- ")],
        false,
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    let fill = s_del.fill_bg();
    assert!(
        !fill.is_empty(),
        "del row style must carry a fill background"
    );
    assert!(
        rendered.contains(&format!("{fill}\x1b[9m")),
        "struck del span on mod row must sit on the del fill background"
    );
}

#[test]
fn test_write_row_segment_direct_buffer() {
    let theme = DiffuseTheme::dark();
    let runs = vec![OutputRun {
        kind: RunKind::Ctx,
        color: TokenColor::Keyword,
        sgr: None,
        text: "let x = 1;".into(),
    }];
    let mut buf = String::new();
    write_row_segment(
        &mut buf,
        "let x = 1;",
        false,
        RowKind::Add,
        None,
        None,
        &runs,
        0,
        usize::MAX,
        &[StyledSpan::plain("+ ")],
        false,
        false,
        false,
        0,
        true,
        true,
        &theme,
    )
    .unwrap();
    assert_eq!(
        buf,
        render_row_segment(
            "let x = 1;",
            false,
            RowKind::Add,
            None,
            &runs,
            0,
            usize::MAX,
            &[StyledSpan::plain("+ ")],
            false,
            false,
            false,
            0,
            true,
            true,
            &theme,
        )
    );
}

#[test]
fn test_expand_tabs_and_runs() {
    assert_eq!(expand_tabs("hello world", 4), "hello world");
    assert_eq!(expand_tabs("\thello", 4), "    hello");
    assert_eq!(expand_tabs("a\tb", 4), "a   b");
    assert_eq!(expand_tabs("abcd\te", 4), "abcd    e");
    assert_eq!(expand_tabs("\t\t", 4), "        ");

    let runs = vec![
        OutputRun {
            kind: RunKind::Ctx,
            color: TokenColor::Default,
            sgr: None,
            text: "\t".into(),
        },
        OutputRun {
            kind: RunKind::Add,
            color: TokenColor::Default,
            sgr: None,
            text: "x\ty".into(),
        },
    ];
    let exp = expand_runs_tabs(&runs, 4);
    assert_eq!(exp[0].text, "    ");
    assert_eq!(exp[1].text, "x   y");
}

#[test]
fn test_sliced_row_segment_expands_tabs_without_overflow() {
    let theme = DiffuseTheme::dark();
    let runs = vec![OutputRun {
        kind: RunKind::Ctx,
        color: TokenColor::Default,
        sgr: None,
        text: "\t\tlet x = 1;".into(),
    }];
    // Segment [0, 8) covers the 8 expanded tab spaces
    let seg1 = render_row_segment(
        "\t\tlet x = 1;",
        false,
        RowKind::Ctx,
        None,
        &runs,
        0,
        8,
        &[StyledSpan::plain("      ")],
        false,
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    assert!(!seg1.contains('\t'));
    assert!(seg1.contains("        "));

    // Full row preserves original tabs (golden contract invariant)
    let full = render_row_segment(
        "\t\tlet x = 1;",
        false,
        RowKind::Ctx,
        None,
        &runs,
        0,
        usize::MAX,
        &[StyledSpan::plain("      ")],
        false,
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    assert!(full.contains('\t'));
}

#[test]
fn test_wide_emoji_never_exceeds_segment_window() {
    use crate::core::parse::RowKind as RK;
    let theme = DiffuseTheme::dark();
    let prefix = "   1  ";
    // "ab✅cd": 5 graphemes, 6 visual columns. Window [0,4) must hold
    // "ab✅" (4 columns), never the 5-column "ab✅c".
    let del = render_row_segment(
        "ab✅cd",
        false,
        RK::Del,
        None,
        &[],
        0,
        4,
        &[StyledSpan::plain(prefix)],
        false,
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    assert!(
        !del.contains('c'),
        "del segment must not overflow its visual window: {del:?}"
    );

    let runs = vec![OutputRun {
        kind: RunKind::Ctx,
        color: TokenColor::Default,
        sgr: None,
        text: "ab✅cd".into(),
    }];
    let run_seg = render_row_segment(
        "ab✅cd",
        false,
        RK::Ctx,
        None,
        &runs,
        0,
        4,
        &[StyledSpan::plain(prefix)],
        false,
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    assert!(
        !run_seg.contains('c'),
        "run segment must not overflow its visual window: {run_seg:?}"
    );

    let empty = render_row_segment(
        "ab✅cd",
        false,
        RK::Ctx,
        None,
        &[],
        0,
        4,
        &[StyledSpan::plain(prefix)],
        false,
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    assert!(
        !empty.contains('c'),
        "runless segment must not overflow its visual window: {empty:?}"
    );

    // The remainder window still shows the tail content that fits.
    let tail = render_row_segment(
        "ab✅cd",
        false,
        RK::Del,
        None,
        &[],
        4,
        6,
        &[StyledSpan::plain(prefix)],
        false,
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    assert!(
        tail.contains('c') && tail.contains('d'),
        "tail window must keep fitting content: {tail:?}"
    );
}

#[test]
fn test_render_row_segment_markdown_strikethrough_inherits_row_color_with_dim_strike() {
    let theme = DiffuseTheme::dark();
    let runs = vec![
        OutputRun {
            kind: RunKind::Add,
            color: TokenColor::Delimiter,
            sgr: None,
            text: "~~".into(),
        },
        OutputRun {
            kind: RunKind::Add,
            color: TokenColor::Strike,
            sgr: Some(9),
            text: "deprecated".into(),
        },
        OutputRun {
            kind: RunKind::Add,
            color: TokenColor::Delimiter,
            sgr: None,
            text: "~~".into(),
        },
    ];
    let rendered = render_row_segment(
        "~~deprecated~~",
        false,
        RowKind::Add,
        None,
        &runs,
        0,
        20,
        &[StyledSpan::plain("  42 + ")],
        false,
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    assert!(
        rendered.contains("\x1b[2;9mdeprecated\x1b[29m\x1b[22m"),
        "rendered row must contain dim+strike wrapped deprecated: {rendered:?}"
    );
    assert!(
        !rendered.contains("\x1b[38;5;168m"),
        "must not contain pink foreground: {rendered:?}"
    );
}

#[test]
fn test_render_moved_src_run_struck_on_mod_row() {
    let theme = DiffuseTheme::dark();
    let runs = vec![
        OutputRun {
            kind: RunKind::Ctx,
            color: TokenColor::Default,
            sgr: None,
            text: "    assert_eq!(".into(),
        },
        OutputRun {
            kind: RunKind::MovedSrc,
            color: TokenColor::Default,
            sgr: None,
            text: "super::resolve_theme".into(),
        },
        OutputRun {
            kind: RunKind::Del,
            color: TokenColor::Default,
            sgr: None,
            text: ", ".into(),
        },
    ];
    let rendered = render_row_segment(
        "    assert_eq!(",
        false,
        RowKind::Mod,
        None,
        &runs,
        0,
        usize::MAX,
        &[StyledSpan::plain(" 135~ ")],
        false,
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    assert!(
        rendered.contains("super::resolve_theme"),
        "moved-out cross-slot source text must render on Mod row: {rendered:?}"
    );
    assert!(
        rendered.contains("assert_eq!"),
        "common head must render: {rendered:?}"
    );
    // Both moved-out and genuinely deleted text render struck through.
    assert!(
        rendered.contains("\x1b[9m") && rendered.contains("super::resolve_theme\x1b[39m\x1b[29m"),
        "moved-out source text must carry strike styling: {rendered:?}"
    );
}

#[test]
fn test_peer_del_row_strikes_moved_src_only() {
    let theme = DiffuseTheme::dark();
    let text = "let scrollbar_seek = is_on_scrollbar;";
    let runs = vec![
        OutputRun {
            kind: RunKind::Del,
            color: TokenColor::Default,
            sgr: None,
            text: "let scrollbar_seek = ".into(),
        },
        OutputRun {
            kind: RunKind::MovedSrc,
            color: TokenColor::Default,
            sgr: None,
            text: "is_on_scrollbar".into(),
        },
        OutputRun {
            kind: RunKind::Del,
            color: TokenColor::Default,
            sgr: None,
            text: ";".into(),
        },
    ];

    let line = row_segment_spans(
        text,
        true,
        RowKind::Del,
        None,
        None,
        &runs,
        0,
        usize::MAX,
        vec![StyledSpan::plain(" 227~- ")],
        false,
        false,
        0,
        true,
        true,
        &theme,
    );

    assert_eq!(line.spans.len(), 4);
    assert_eq!(line.spans[1].text, "let scrollbar_seek = ");
    assert!(!line.spans[1].strikethrough);
    assert_eq!(line.spans[2].text, "is_on_scrollbar");
    assert!(line.spans[2].strikethrough);
    assert_eq!(line.spans[3].text, ";");
    assert!(!line.spans[3].strikethrough);

    let rendered = render_row_segment(
        text,
        true,
        RowKind::Del,
        None,
        &runs,
        0,
        usize::MAX,
        &[StyledSpan::plain(" 227~- ")],
        false,
        false,
        false,
        0,
        true,
        true,
        &theme,
    );

    assert_eq!(
        crate::ansi::strip_ansi(&rendered),
        " 227~- let scrollbar_seek = is_on_scrollbar;"
    );
    assert!(
        rendered.contains("\x1b[9m"),
        "moved-out source text must have strikethrough escape: {rendered:?}"
    );
    let strike_start = rendered.find("\x1b[9m").unwrap();
    let strike_end = rendered.find("\x1b[29m").unwrap();
    let struck_sub = &rendered[strike_start..strike_end];
    assert!(
        struck_sub.contains("is_on_scrollbar"),
        "strikethrough must span is_on_scrollbar: {struck_sub:?}"
    );
    assert!(
        !struck_sub.contains("let scrollbar_seek = "),
        "deletion head must not be struck out: {struck_sub:?}"
    );
}

#[test]
fn test_peer_del_row_with_moved_src_keeps_del_fg_without_syntax_and_when_sliced() {
    let theme = DiffuseTheme::dark();
    let s_del = theme.row_style(RowKind::Del);
    let s_movsrc = theme.row_style_for_diff(DiffKind::MovSrc);
    let text = "let x = moved_tok;";
    let runs = vec![
        OutputRun {
            kind: RunKind::Del,
            color: TokenColor::Keyword,
            sgr: None,
            text: "let x = ".into(),
        },
        OutputRun {
            kind: RunKind::MovedSrc,
            color: TokenColor::Default,
            sgr: None,
            text: "moved_tok".into(),
        },
        OutputRun {
            kind: RunKind::Del,
            color: TokenColor::Default,
            sgr: None,
            text: ";".into(),
        },
    ];

    for (seg_start, seg_end, syntax_on) in [
        (0, usize::MAX, false),
        (0, usize::MAX, true),
        (4, 18, false),
    ] {
        let line = row_segment_spans(
            text,
            true,
            RowKind::Del,
            None,
            None,
            &runs,
            seg_start,
            seg_end,
            vec![StyledSpan::plain(" 10 - ")],
            false,
            false,
            0,
            true,
            syntax_on,
            &theme,
        );
        let del_span = line
            .spans
            .iter()
            .find(|s| s.text.contains("x = "))
            .expect("Del run must be rendered");
        assert_eq!(
            del_span.fg,
            Some(s_del.fg),
            "Del run on peer Del row must keep del_fg (seg={seg_start}..{seg_end}, syntax={syntax_on})"
        );
        assert_eq!(del_span.bg, Some(s_del.tint_bg));
        assert!(!del_span.strikethrough);

        let mov_span = line
            .spans
            .iter()
            .find(|s| s.text == "moved_tok")
            .expect("MovedSrc run must be rendered");
        assert_eq!(mov_span.fg, Some(s_movsrc.fill_fg));
        assert_eq!(mov_span.bg, s_movsrc.fill_bg);
        assert!(mov_span.strikethrough);
    }
}

#[test]
fn test_render_mov_tgt_inherits_ctx_row_bg_and_is_overridable() {
    let theme = DiffuseTheme::dark();
    let ctx_rest_bg = theme.palette[Cursor::Rest][DiffKind::Ctx].surface.bg;
    let ctx_cursor_bg = theme.palette[Cursor::Row][DiffKind::Ctx].surface.bg;
    let runs = vec![OutputRun {
        kind: RunKind::MovedTgt,
        color: TokenColor::Function,
        sgr: None,
        text: "resolve_theme".into(),
    }];
    let rendered_mov = render_row_segment(
        "resolve_theme",
        false,
        RowKind::Mov,
        Some(MovSide::Tgt),
        &runs,
        0,
        usize::MAX,
        &[StyledSpan::plain(" 135 ≈ ")],
        false,
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    // MovTgt row background defaults to ctx tint background via cascade.
    assert!(
        rendered_mov.contains(&ctx_rest_bg.bg_code()),
        "MovTgt must render with ctx tint background by default: {rendered_mov:?}"
    );
    // RunKind::MovedTgt tokens remain context-colored, not novelty-colored.
    let ctx_color = theme.palette[Cursor::Rest][DiffKind::Ctx]
        .syntax
        .token_color(TokenColor::Function)
        .unwrap();
    assert!(
        rendered_mov.contains(&ctx_color.fg_code()),
        "MovedTgt tokens must keep context token color: {rendered_mov:?}"
    );

    // Selected MovTgt row background defaults to ctx_cursor_bg via cascade.
    let rendered_sel = render_row_segment(
        "resolve_theme",
        false,
        RowKind::Mov,
        Some(MovSide::Tgt),
        &runs,
        0,
        usize::MAX,
        &[StyledSpan::plain(" 135 ≈ ")],
        false,
        true,
        false,
        0,
        true,
        true,
        &theme,
    );
    assert!(
        rendered_sel.contains(&ctx_cursor_bg.bg_code()),
        "Selected MovTgt must render with ctx cursor background by default: {rendered_sel:?}"
    );

    // Explicit `[rest.movtgt]` override in a user theme takes precedence over
    // ctx.
    let parsed =
        crate::theme::parse_theme_str("inherits = \"dark\"\n[rest.movtgt]\nbg = \"#112233\"\n")
            .unwrap();
    let custom_palette: &'static crate::theme::ThemePalette = Box::leak(Box::new(parsed.palette));
    let custom_theme = DiffuseTheme {
        name: "custom",
        mode: parsed.mode,
        palette: custom_palette,
    };
    let custom_seg = row_segment_spans(
        "resolve_theme",
        false,
        RowKind::Mov,
        Some(MovSide::Tgt),
        None,
        &runs,
        0,
        usize::MAX,
        vec![StyledSpan::plain(" 135 ≈ ")],
        false,
        false,
        0,
        true,
        true,
        &custom_theme,
    );
    assert_eq!(
        custom_seg.line_bg,
        Some(crate::ansi::Color::Rgb(0x11, 0x22, 0x33))
    );
}

#[test]
fn test_edited_mov_src_and_mov_tgt_keep_inline_del_red_and_add_green() {
    let theme = DiffuseTheme::dark();
    let s_del = theme.row_style(RowKind::Del);
    let s_mod = theme.row_style(RowKind::Mod);
    let s_movsrc = theme.row_style_for_diff(DiffKind::MovSrc);
    let ctx_bg = theme.palette[Cursor::Rest][DiffKind::Ctx].surface.bg;

    let src_runs = vec![
        OutputRun {
            kind: RunKind::Del,
            color: TokenColor::Default,
            sgr: None,
            text: "old_".into(),
        },
        OutputRun {
            kind: RunKind::Ctx,
            color: TokenColor::Function,
            sgr: None,
            text: "foo()".into(),
        },
    ];
    let src_seg = row_segment_spans(
        "old_foo()",
        false,
        RowKind::Mov,
        Some(MovSide::Src),
        None,
        &src_runs,
        0,
        usize::MAX,
        vec![StyledSpan::plain("  15 ≈ ")],
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    assert_eq!(src_seg.line_bg, Some(s_movsrc.tint_bg));
    // Del runs on MovSrc keep regular del fill/fill_fg + strikethrough.
    let del_span = src_seg.spans.iter().find(|s| s.text == "old_").unwrap();
    assert_eq!(del_span.bg, s_del.fill_bg);
    assert_eq!(del_span.fg, Some(s_del.fill_fg));
    assert!(del_span.strikethrough);
    // Non-Del runs on MovSrc render in uniform purple movsrc fg on deep purple
    // bg with no syntax coloring.
    let ctx_span = src_seg.spans.iter().find(|s| s.text == "foo()").unwrap();
    assert_eq!(ctx_span.fg, Some(s_movsrc.fg));
    assert_eq!(ctx_span.bg, Some(s_movsrc.tint_bg));
    assert!(!ctx_span.strikethrough);

    let tgt_runs = vec![
        OutputRun {
            kind: RunKind::Add,
            color: TokenColor::Default,
            sgr: None,
            text: "new_".into(),
        },
        OutputRun {
            kind: RunKind::Ctx,
            color: TokenColor::Function,
            sgr: None,
            text: "foo()".into(),
        },
    ];
    let tgt_seg = row_segment_spans(
        "new_foo()",
        false,
        RowKind::Mov,
        Some(MovSide::Tgt),
        None,
        &tgt_runs,
        0,
        usize::MAX,
        vec![StyledSpan::plain("  42 ≈ ")],
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    assert_eq!(tgt_seg.line_bg, Some(ctx_bg));
    let add_span = tgt_seg.spans.iter().find(|s| s.text == "new_").unwrap();
    assert_eq!(add_span.bg, s_mod.fill_bg);
    let tgt_ctx = tgt_seg.spans.iter().find(|s| s.text == "foo()").unwrap();
    assert_eq!(tgt_ctx.bg, Some(ctx_bg));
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
fn test_display_text_includes_moved_source_runs() {
    // Geometry must measure what renders: moved-out cross-slot source text
    // renders struck through on its source row, so display_text includes it.
    let runs = vec![
        OutputRun {
            kind: RunKind::Ctx,
            color: TokenColor::Default,
            sgr: None,
            text: "    assert_eq!(".into(),
        },
        OutputRun {
            kind: RunKind::MovedSrc,
            color: TokenColor::Default,
            sgr: None,
            text: "super::resolve_theme".into(),
        },
        OutputRun {
            kind: RunKind::Del,
            color: TokenColor::Default,
            sgr: None,
            text: " ".into(),
        },
    ];
    let disp = display_text("    assert_eq!(", false, RowKind::Mod, &runs, 0, true);
    assert_eq!(disp, "    assert_eq!(super::resolve_theme ");
}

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
fn test_styled_prefix_spans_match_ansi_prefix_text() {
    let theme = DiffuseTheme::dark();
    let bg = Some(theme.palette[Cursor::Row][DiffKind::Ctx].surface.bg);
    let cases = [
        (RowKind::Ctx, None, None, Some(7), Some(7)),
        (RowKind::Add, None, None, Some(42), None),
        (RowKind::Del, None, None, None, Some(10)),
        (RowKind::Mod, None, None, Some(55), Some(54)),
        (RowKind::Mod, None, Some(peer_group()), Some(141), Some(140)),
        (RowKind::Add, None, Some(peer_group()), Some(140), None),
        (RowKind::Del, None, Some(peer_group()), None, Some(140)),
        (RowKind::Mov, Some(MovSide::Src), None, None, Some(9)),
        (RowKind::Mov, Some(MovSide::Tgt), None, Some(11), None),
    ];
    for (kind, mov_side, group, new_line, old_line) in cases {
        let ansi = emitted_prefix(kind, mov_side, group, new_line, old_line, &[], true, &theme);
        let spans = styled_prefix_spans(
            kind,
            mov_side,
            None,
            None,
            group,
            new_line,
            old_line,
            &[],
            true,
            bg,
            &theme,
        );
        assert_eq!(
            span_text(&spans),
            crate::ansi::strip_ansi(&ansi),
            "prefix spans must carry the ANSI prefix text for {kind:?}"
        );
        assert!(
            spans.iter().all(|span| span.bg == bg),
            "every prefix span must ride on the line background for {kind:?}"
        );
    }
}

#[test]
fn test_styled_prefix_spans_carry_gutter_colors() {
    let theme = DiffuseTheme::dark();
    let gutter = &theme.palette[Cursor::Rest][DiffKind::Mod].gutter;
    let spans = styled_prefix_spans(
        RowKind::Mod,
        None,
        None,
        None,
        None,
        Some(55),
        Some(54),
        &[],
        true,
        None,
        &theme,
    );
    let num = spans
        .iter()
        .find(|span| span.text.contains("55"))
        .expect("number span");
    assert_eq!(num.fg, Some(gutter.num.color));
    let icon = spans
        .iter()
        .find(|span| span.text == "~")
        .expect("icon span");
    assert_eq!(icon.fg, Some(gutter.icon.color));
}

#[test]
fn test_mov_row_prefix_line_number_colors() {
    for theme in [DiffuseTheme::dark(), DiffuseTheme::light()] {
        let movsrc_gutter = &theme.palette[Cursor::Rest][DiffKind::MovSrc].gutter;
        let movtgt_rest_gutter = &theme.palette[Cursor::Rest][DiffKind::MovTgt].gutter;
        let movtgt_hunk_gutter = &theme.palette[Cursor::Hunk][DiffKind::MovTgt].gutter;
        let del_gutter = &theme.palette[Cursor::Rest][DiffKind::Del].gutter;
        let add_gutter = &theme.palette[Cursor::Rest][DiffKind::Add].gutter;
        let ctx_rest_num = theme.palette[Cursor::Rest][DiffKind::Ctx].gutter.num;
        let ctx_hunk_num = theme.palette[Cursor::Hunk][DiffKind::Ctx].gutter.num;
        let r#mod_gutter = &theme.palette[Cursor::Rest][DiffKind::Mod].gutter;

        // Theme invariant: movsrc num uses purple fg + italic; movtgt num uses
        // the add gutter number color (non-italic) across rest and hunk tiers
        assert_eq!(
            movsrc_gutter.num.color,
            theme.palette[Cursor::Rest][DiffKind::MovSrc].surface.fg
        );
        assert!(movsrc_gutter.num.italic);
        assert_eq!(movtgt_rest_gutter.num, add_gutter.num);
        assert!(!movtgt_rest_gutter.num.italic);
        assert_eq!(movtgt_hunk_gutter.num, add_gutter.num);
        let _ = (ctx_rest_num, ctx_hunk_num);

        // 1. Unified single-width MovSrc: purple fg + italic, ≈ in movsrc.icon,
        //    - in del.icon
        let src_spans = styled_prefix_spans(
            RowKind::Mov,
            Some(MovSide::Src),
            None,
            None,
            None,
            None,
            Some(42),
            &[],
            true,
            None,
            &theme,
        );
        assert_eq!(src_spans[0].fg, Some(movsrc_gutter.num.color));
        assert!(src_spans[0].italic);
        assert_eq!(src_spans[1].text, "≈");
        assert_eq!(src_spans[1].fg, Some(movsrc_gutter.icon.color));
        assert_eq!(src_spans[2].text, "-");
        assert_eq!(src_spans[2].fg, Some(del_gutter.icon.color));
        assert_eq!(span_text(&src_spans), "    42≈-");

        // 2. Unified single-width MovTgt: line number uses add.num color, ≈ in
        //    movtgt.icon, + in add.icon
        let tgt_hunk = styled_prefix_spans(
            RowKind::Mov,
            Some(MovSide::Tgt),
            None,
            None,
            None,
            Some(99),
            None,
            &[],
            true,
            None,
            &theme,
        );
        assert_eq!(tgt_hunk[0].fg, Some(add_gutter.num.color));
        assert!(!tgt_hunk[0].italic);
        assert_eq!(tgt_hunk[1].text, "≈");
        assert_eq!(tgt_hunk[1].fg, Some(movtgt_rest_gutter.icon.color));
        assert_eq!(tgt_hunk[2].text, "+");
        assert_eq!(tgt_hunk[2].fg, Some(add_gutter.icon.color));
        assert_eq!(span_text(&tgt_hunk), "    99≈+");

        let tgt_rest = styled_prefix_spans(
            RowKind::Mov,
            Some(MovSide::Tgt),
            None,
            None,
            None,
            Some(99),
            None,
            &[],
            false,
            None,
            &theme,
        );
        assert_eq!(tgt_rest[0].fg, Some(add_gutter.num.color));
        assert!(!tgt_rest[0].italic);

        // 3. Unified dual-width MovSrc / MovTgt
        let dual_src = styled_prefix_spans_with_widths(
            RowKind::Mov,
            Some(MovSide::Src),
            None,
            None,
            None,
            None,
            Some(42),
            &[],
            true,
            None,
            &theme,
            3,
            4,
        );
        assert_eq!(dual_src[0].fg, Some(movsrc_gutter.num.color));
        assert!(dual_src[0].italic);
        assert_eq!(dual_src[1].fg, Some(movsrc_gutter.num.color));
        assert!(!dual_src[1].italic);
        assert_eq!(dual_src[2].text, "≈");
        assert_eq!(dual_src[2].fg, Some(movsrc_gutter.icon.color));
        assert_eq!(dual_src[3].text, "-");
        assert_eq!(dual_src[3].fg, Some(del_gutter.icon.color));
        assert_eq!(span_text(&dual_src), "  42     ≈-");

        let dual_tgt_hunk = styled_prefix_spans_with_widths(
            RowKind::Mov,
            Some(MovSide::Tgt),
            None,
            None,
            None,
            Some(99),
            None,
            &[],
            true,
            None,
            &theme,
            3,
            4,
        );
        assert_eq!(dual_tgt_hunk[0].fg, Some(add_gutter.num.color));
        assert_eq!(dual_tgt_hunk[1].fg, Some(add_gutter.num.color));
        assert!(!dual_tgt_hunk[1].italic);
        assert_eq!(dual_tgt_hunk[2].text, "≈");
        assert_eq!(dual_tgt_hunk[2].fg, Some(movtgt_rest_gutter.icon.color));
        assert_eq!(dual_tgt_hunk[3].text, "+");
        assert_eq!(dual_tgt_hunk[3].fg, Some(add_gutter.icon.color));
        assert_eq!(span_text(&dual_tgt_hunk), "       99≈+");

        let dual_tgt_rest = styled_prefix_spans_with_widths(
            RowKind::Mov,
            Some(MovSide::Tgt),
            None,
            None,
            None,
            Some(99),
            None,
            &[],
            false,
            None,
            &theme,
            3,
            4,
        );
        assert_eq!(dual_tgt_rest[0].fg, Some(add_gutter.num.color));
        assert_eq!(dual_tgt_rest[1].fg, Some(add_gutter.num.color));

        // 4. Split-mode MovSrc (left) and MovTgt (right, rest & hunk)
        let split_src = styled_split_left_prefix_spans(
            RowKind::Mov,
            Some(MovSide::Src),
            None,
            Some(42),
            true,
            None,
            &theme,
            3,
        );
        assert_eq!(split_src[0].fg, Some(movsrc_gutter.num.color));
        assert!(split_src[0].italic);
        assert_eq!(split_src[1].text, "≈");
        assert_eq!(split_src[1].fg, Some(movsrc_gutter.icon.color));
        assert_eq!(split_src[2].text, "-");
        assert_eq!(split_src[2].fg, Some(del_gutter.icon.color));
        assert_eq!(span_text(&split_src), "  42≈-");

        let split_tgt_hunk = styled_split_right_prefix_spans(
            RowKind::Mov,
            Some(MovSide::Tgt),
            None,
            Some(99),
            true,
            None,
            &theme,
            4,
        );
        assert_eq!(split_tgt_hunk[0].fg, Some(add_gutter.num.color));
        assert!(!split_tgt_hunk[0].italic);
        assert_eq!(split_tgt_hunk[1].text, "≈");
        assert_eq!(split_tgt_hunk[1].fg, Some(movtgt_rest_gutter.icon.color));
        assert_eq!(split_tgt_hunk[2].text, "+");
        assert_eq!(split_tgt_hunk[2].fg, Some(add_gutter.icon.color));
        assert_eq!(span_text(&split_tgt_hunk), "   99≈+");

        let split_tgt_rest = styled_split_right_prefix_spans(
            RowKind::Mov,
            Some(MovSide::Tgt),
            None,
            Some(99),
            false,
            None,
            &theme,
            4,
        );
        assert_eq!(split_tgt_rest[0].fg, Some(add_gutter.num.color));
        assert!(!split_tgt_rest[0].italic);

        // 5. A grouped move row marks its formation in the leftmost box column
        //    and keeps ≈+ on the right.
        let grouped_spans = styled_prefix_spans(
            RowKind::Mov,
            Some(MovSide::Tgt),
            None,
            None,
            Some(peer_group()),
            Some(99),
            None,
            &[],
            true,
            None,
            &theme,
        );
        assert_eq!(grouped_spans[0].text, "┌");
        assert_eq!(grouped_spans[0].fg, Some(r#mod_gutter.icon.color));
        assert_eq!(grouped_spans[1].fg, Some(add_gutter.num.color));
        assert_eq!(grouped_spans[2].text, "≈");
        assert_eq!(grouped_spans[2].fg, Some(movtgt_rest_gutter.icon.color));
        assert_eq!(grouped_spans[3].text, "+");
        assert_eq!(grouped_spans[3].fg, Some(add_gutter.icon.color));
        assert_eq!(span_text(&grouped_spans), "┌   99≈+");
    }
}

#[test]
fn test_grouped_ctx_row_renders_group_marker() {
    let theme = DiffuseTheme::dark();
    let ungrouped = styled_prefix_spans(
        RowKind::Ctx,
        None,
        None,
        None,
        None,
        Some(12),
        Some(12),
        &[],
        true,
        None,
        &theme,
    );
    assert_eq!(span_text(&ungrouped), "    12  ");

    let grouped = styled_prefix_spans(
        RowKind::Ctx,
        None,
        None,
        None,
        Some(peer_group()),
        Some(12),
        Some(12),
        &[],
        true,
        None,
        &theme,
    );
    assert_eq!(
        span_text(&grouped),
        "┌   12  ",
        "a context anchor marks its formation"
    );
    assert_eq!(crate::width::display_width(span_text(&grouped)), 8);
}

#[test]
fn test_grouped_ctx_split_gutters_mark_both_panes() {
    let theme = DiffuseTheme::dark();

    let left = styled_split_left_prefix_spans(
        RowKind::Ctx,
        None,
        Some(peer_group()),
        Some(42),
        true,
        None,
        &theme,
        3,
    );
    assert_eq!(span_text(&left), "┌ 42  ");

    let right = styled_split_right_prefix_spans(
        RowKind::Ctx,
        None,
        Some(peer_group()),
        Some(105),
        true,
        None,
        &theme,
        4,
    );
    assert_eq!(span_text(&right), "┌ 105  ");
}

#[test]
fn test_continuation_prefix_spans_match_ansi_continuation() {
    let theme = DiffuseTheme::dark();
    let bg = Some(theme.palette[Cursor::Rest][DiffKind::Mod].surface.bg);
    let spans = continuation_prefix_spans(bg);
    assert_eq!(span_text(&spans), "        ");
    assert!(spans.iter().all(|span| span.bg == bg));
}

#[test]
fn test_row_segment_spans_match_ansi_text_across_matrix() {
    let theme = DiffuseTheme::dark();
    let runs = vec![
        span_run(RunKind::Ctx, TokenColor::Keyword, None, "pub fn "),
        span_run(RunKind::Del, TokenColor::Default, None, "old_"),
        span_run(RunKind::Add, TokenColor::Function, Some(1), "new"),
    ];
    let text = "pub fn old_new";
    for kind in [RowKind::Ctx, RowKind::Add, RowKind::Del, RowKind::Mod] {
        for (selected, band) in [(false, false), (true, false), (false, true)] {
            for syntax_on in [false, true] {
                for (seg_start, seg_end) in [(0, usize::MAX), (0, 6), (4, 10)] {
                    let prefix = styled_prefix_spans(
                        kind,
                        None,
                        None,
                        None,
                        None,
                        Some(3),
                        Some(2),
                        &runs,
                        true,
                        None,
                        &theme,
                    );
                    let ansi = render_row_segment(
                        text, false, kind, None, &runs, seg_start, seg_end, &prefix, false,
                        selected, band, 0, true, syntax_on, &theme,
                    );
                    let line = row_segment_spans(
                        text, false, kind, None, None, &runs, seg_start, seg_end, prefix, selected,
                        band, 0, true, syntax_on, &theme,
                    );
                    assert_eq!(
                        span_text(&line.spans),
                        crate::ansi::strip_ansi(&ansi),
                        "span text must match ANSI text for {kind:?} sel={selected} band={band} syn={syntax_on} seg={seg_start}..{seg_end}"
                    );
                }
            }
        }
    }
}

#[test]
fn test_row_segment_spans_carry_del_strike_and_fill() {
    let theme = DiffuseTheme::dark();
    let s_del = theme.row_style(RowKind::Del);
    let s_mod = theme.row_style(RowKind::Mod);
    let runs = vec![
        span_run(RunKind::Ctx, TokenColor::Default, None, "foo "),
        span_run(RunKind::Del, TokenColor::Default, None, "bar"),
    ];
    let prefix = styled_prefix_spans(
        RowKind::Mod,
        None,
        None,
        None,
        None,
        Some(15),
        Some(14),
        &runs,
        true,
        None,
        &theme,
    );
    let line = row_segment_spans(
        "foo bar",
        false,
        RowKind::Mod,
        None,
        None,
        &runs,
        0,
        usize::MAX,
        prefix,
        false,
        false,
        0,
        true,
        true,
        &theme,
    );
    let struck = line
        .spans
        .iter()
        .find(|span| span.text == "bar")
        .expect("del span");
    assert!(struck.strikethrough, "del run span must be struck");
    assert_eq!(
        struck.bg, s_del.fill_bg,
        "del run span must sit on the del fill"
    );
    assert_eq!(
        struck.fg,
        Some(s_del.fill_fg),
        "del run span must use the del fill foreground"
    );
    assert_eq!(
        line.line_bg,
        Some(s_mod.tint_bg),
        "unselected mod line background must be the mod tint"
    );
}

#[test]
fn test_row_segment_spans_carry_word_fill_and_cursor() {
    let theme = DiffuseTheme::dark();
    let s_mod = theme.row_style(RowKind::Mod);
    let s_add = theme.row_style(RowKind::Add);
    let runs = vec![
        span_run(RunKind::Ctx, TokenColor::Keyword, None, "let "),
        span_run(RunKind::Add, TokenColor::Function, None, "x"),
    ];
    let prefix = styled_prefix_spans(
        RowKind::Add,
        None,
        None,
        None,
        None,
        Some(8),
        None,
        &runs,
        true,
        None,
        &theme,
    );
    let line = row_segment_spans(
        "let x",
        false,
        RowKind::Add,
        None,
        None,
        &runs,
        0,
        usize::MAX,
        prefix,
        true,
        false,
        0,
        true,
        true,
        &theme,
    );
    assert_eq!(
        line.line_bg,
        Some(s_add.cursor_bg),
        "selected add line background must be the add cursor background"
    );
    let added = line
        .spans
        .iter()
        .find(|span| span.text == "x")
        .expect("add span");
    assert_eq!(
        added.bg, s_mod.fill_cursor_bg,
        "selected add run must sit on the fill-cursor background"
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

#[test]
fn test_peer_add_row_use_merged_display_text() {
    let runs = vec![
        OutputRun {
            kind: RunKind::Del,
            color: TokenColor::Default,
            sgr: None,
            text: "old_part".into(),
        },
        OutputRun {
            kind: RunKind::Add,
            color: TokenColor::Default,
            sgr: None,
            text: "new_part".into(),
        },
    ];
    // With is_peer_row = true, display_text merges the del and add runs.
    let disp_peer = display_text("new_part", true, RowKind::Add, &runs, 0, true);
    assert_eq!(disp_peer, "old_partnew_part");

    // With is_peer_row = false, display_text does not merge; returns text.
    let disp_plain = display_text("new_part", false, RowKind::Add, &runs, 0, true);
    assert_eq!(disp_plain, "new_part");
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

    // 1. Del half: ┌ (mod orange) on left, old_line, space, - (del icon color)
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
    assert_eq!(del_prefix[2].text, " ");
    assert_eq!(del_prefix[3].fg, Some(del_gutter.icon.color));
    assert_eq!(del_prefix[3].text, "-");

    // 2. Add half: └ (mod orange) on left, new_line + space, + (add icon color)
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
    assert_eq!(add_prefix[2].fg, Some(add_gutter.icon.color));
    assert_eq!(add_prefix[2].text, "+");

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
    assert_eq!(span_text(&unboxed_del), "    10 -");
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
    assert_eq!(span_text(&unboxed_add), "    20 +");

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
fn test_continuation_prefix_with_group_glyph() {
    let theme = DiffuseTheme::dark();
    // Unframed rows (group_glyph = None) emit plain blank continuation
    let spans_none = continuation_prefix_spans_with_group_glyph(None, &theme, None);
    assert_eq!(spans_none.len(), 1);
    assert_eq!(spans_none[0].text, "        ");
    assert_eq!(continuation_prefix_plain_with_group_glyph(None), "        ");

    let spans_top = continuation_prefix_spans_with_group_glyph(Some(GroupGlyph::Top), &theme, None);
    assert_eq!(spans_top.len(), 2);
    assert_eq!(spans_top[0].text, "│");
    assert_eq!(
        spans_top[0].fg,
        Some(theme.palette[Cursor::Rest][DiffKind::Mod].gutter.icon.color)
    );
    assert_eq!(spans_top[1].text, "       ");

    let spans_mid = continuation_prefix_spans_with_group_glyph(Some(GroupGlyph::Mid), &theme, None);
    assert_eq!(spans_mid.len(), 2);
    assert_eq!(spans_mid[0].text, "│");

    let spans_bottom =
        continuation_prefix_spans_with_group_glyph(Some(GroupGlyph::Bottom), &theme, None);
    assert_eq!(spans_bottom.len(), 2);
    assert_eq!(spans_bottom[0].text, "└");
    assert_eq!(
        spans_bottom[0].fg,
        Some(theme.palette[Cursor::Rest][DiffKind::Mod].gutter.icon.color)
    );
    assert_eq!(spans_bottom[1].text, "       ");

    assert_eq!(
        continuation_prefix_plain_with_group_glyph(Some(GroupGlyph::Top)),
        "│       "
    );
    assert_eq!(
        continuation_prefix_plain_with_group_glyph(Some(GroupGlyph::Mid)),
        "│       "
    );
    assert_eq!(
        continuation_prefix_plain_with_group_glyph(Some(GroupGlyph::Bottom)),
        "└       "
    );
}

#[test]
fn test_styled_prefix_spans_with_group_glyph() {
    let theme = DiffuseTheme::dark();
    let mod_gutter = &theme.palette[Cursor::Rest][DiffKind::Mod].gutter;

    // Top Del
    let top_del = styled_prefix_spans(
        RowKind::Mod,
        None,
        Some(ModSide::Del),
        Some(GroupGlyph::Top),
        None,
        Some(20),
        Some(10),
        &[],
        true,
        None,
        &theme,
    );
    assert_eq!(top_del[0].text, "┌");
    assert_eq!(top_del[0].fg, Some(mod_gutter.icon.color));
    assert_eq!(top_del[3].text, "-");

    // Mid Del
    let mid_del = styled_prefix_spans(
        RowKind::Mod,
        None,
        Some(ModSide::Del),
        Some(GroupGlyph::Mid),
        None,
        Some(21),
        Some(11),
        &[],
        true,
        None,
        &theme,
    );
    assert_eq!(mid_del[0].text, "│");
    assert_eq!(mid_del[0].fg, Some(mod_gutter.icon.color));
    assert_eq!(mid_del[3].text, "-");

    // Mid Add
    let mid_add = styled_prefix_spans(
        RowKind::Mod,
        None,
        Some(ModSide::Add),
        Some(GroupGlyph::Mid),
        None,
        Some(20),
        Some(10),
        &[],
        true,
        None,
        &theme,
    );
    assert_eq!(mid_add[0].text, "│");
    assert_eq!(mid_add[0].fg, Some(mod_gutter.icon.color));
    assert_eq!(mid_add[2].text, "+");

    // Bottom Add
    let bottom_add = styled_prefix_spans(
        RowKind::Mod,
        None,
        Some(ModSide::Add),
        Some(GroupGlyph::Bottom),
        None,
        Some(21),
        Some(11),
        &[],
        true,
        None,
        &theme,
    );
    assert_eq!(bottom_add[0].text, "└");
    assert_eq!(bottom_add[0].fg, Some(mod_gutter.icon.color));
    assert_eq!(bottom_add[2].text, "+");
}

#[test]
fn test_styled_prefix_spans_with_custom_line_num_width() {
    let theme = DiffuseTheme::dark();

    // width = 0: line numbers hidden, 3-character gutter ([box][mov][sign])
    let spans_w0 = styled_prefix_spans_with_width(
        RowKind::Add,
        None,
        None,
        None,
        None,
        Some(42),
        None,
        &[],
        true,
        None,
        &theme,
        0,
    );
    let total_w0: usize = spans_w0.iter().map(|s| s.text.len()).sum();
    assert_eq!(total_w0, 3);
    let full_w0: String = spans_w0.iter().map(|s| s.text.as_str()).collect();
    assert_eq!(full_w0, "  +");

    // width = 0 grouped MovSrc/MovTgt
    let mov_src_w0 = styled_prefix_spans_with_width(
        RowKind::Mov,
        Some(MovSide::Src),
        None,
        Some(GroupGlyph::Top),
        None,
        None,
        Some(42),
        &[],
        true,
        None,
        &theme,
        0,
    );
    assert_eq!(span_text(&mov_src_w0), "┌≈-");
    let mov_tgt_w0 = styled_prefix_spans_with_width(
        RowKind::Mov,
        Some(MovSide::Tgt),
        None,
        None,
        None,
        Some(42),
        None,
        &[],
        true,
        None,
        &theme,
        0,
    );
    assert_eq!(span_text(&mov_tgt_w0), " ≈+");

    // width = 1: single digit
    let spans_w1 = styled_prefix_spans_with_width(
        RowKind::Add,
        None,
        None,
        None,
        None,
        Some(7),
        None,
        &[],
        true,
        None,
        &theme,
        1,
    );
    let full_w1: String = spans_w1.iter().map(|s| s.text.as_str()).collect();
    assert_eq!(full_w1, " 7 +");

    // width = 2: 2 digits
    let spans_w2 = styled_prefix_spans_with_width(
        RowKind::Del,
        None,
        None,
        None,
        None,
        None,
        Some(3),
        &[],
        true,
        None,
        &theme,
        2,
    );
    let full_w2: String = spans_w2.iter().map(|s| s.text.as_str()).collect();
    assert_eq!(full_w2, "  3 -");

    // width = 0 continuation line
    let cont_w0 = continuation_prefix_spans_with_group_glyph_and_width(
        Some(GroupGlyph::Top),
        &theme,
        None,
        0,
    );
    let full_cont_w0: String = cont_w0.iter().map(|s| s.text.as_str()).collect();
    assert_eq!(full_cont_w0, "│  ");

    // width = 2 continuation line
    let cont_w2 = continuation_prefix_spans_with_group_glyph_and_width(
        Some(GroupGlyph::Top),
        &theme,
        None,
        2,
    );
    let full_cont_w2: String = cont_w2.iter().map(|s| s.text.as_str()).collect();
    assert_eq!(full_cont_w2, "│    ");
}

#[test]
fn test_format_line_num_fit_and_truncation_with_ellipsis() {
    use super::gutter::{MAX_LINE_NUM_BUF_LEN, MAX_LINE_NUM_WIDTH, format_line_num};

    let mut buf = [b' '; MAX_LINE_NUM_BUF_LEN];

    // width = 0: always empty
    assert_eq!(format_line_num(None, 0, &mut buf), "");
    assert_eq!(format_line_num(Some(42), 0, &mut buf), "");

    // None produces spaces
    assert_eq!(format_line_num(None, 1, &mut buf), " ");
    assert_eq!(format_line_num(None, 3, &mut buf), "   ");
    assert_eq!(format_line_num(None, 5, &mut buf), "     ");

    // width = 1
    assert_eq!(format_line_num(Some(0), 1, &mut buf), "0");
    assert_eq!(format_line_num(Some(5), 1, &mut buf), "5");
    // 12 does not fit in 1: stripped until fits in 0 digits -> just ellipsis
    assert_eq!(format_line_num(Some(12), 1, &mut buf), "…");

    // width = 2
    assert_eq!(format_line_num(Some(0), 2, &mut buf), " 0");
    assert_eq!(format_line_num(Some(7), 2, &mut buf), " 7");
    assert_eq!(format_line_num(Some(42), 2, &mut buf), "42");
    // 100 does not fit in 2: 100 / 10 = 10 / 10 = 1 (fits in 2 - 1 = 1) -> "1…"
    assert_eq!(format_line_num(Some(100), 2, &mut buf), "1…");
    assert_eq!(format_line_num(Some(999), 2, &mut buf), "9…");

    // width = 3
    assert_eq!(format_line_num(Some(0), 3, &mut buf), "  0");
    assert_eq!(format_line_num(Some(42), 3, &mut buf), " 42");
    assert_eq!(format_line_num(Some(123), 3, &mut buf), "123");
    // 12345: repeatedly / 10 -> 1234 -> 123 -> 12 (fits in 3 - 1 = 2) -> "12…"
    assert_eq!(format_line_num(Some(12345), 3, &mut buf), "12…");
    assert_eq!(format_line_num(Some(9999), 3, &mut buf), "99…");

    // width = 4
    assert_eq!(format_line_num(Some(0), 4, &mut buf), "   0");
    assert_eq!(format_line_num(Some(1000), 4, &mut buf), "1000");
    assert_eq!(format_line_num(Some(10000), 4, &mut buf), "100…");
    assert_eq!(format_line_num(Some(123456), 4, &mut buf), "123…");

    // width = 5
    assert_eq!(format_line_num(Some(12345), 5, &mut buf), "12345");
    assert_eq!(format_line_num(Some(123456), 5, &mut buf), "1234…");

    // Constant verification & gutter_width
    assert_eq!(MAX_LINE_NUM_WIDTH, 16);
    assert_eq!(super::gutter::gutter_width(0), 3);
    assert_eq!(super::gutter::gutter_width(5), 8);
    assert_eq!(super::gutter::gutter_width(16), 19);
    assert_eq!(super::gutter::GUTTER_SPACES[0], "   ");
    assert_eq!(super::gutter::GUTTER_SPACES[5], "        ");
    assert_eq!(super::gutter::LINE_NUM_SPACES[0], "");
    assert_eq!(super::gutter::LINE_NUM_SPACES[5], "     ");
    assert_eq!(super::gutter::GROUP_BOX_PREFIXES[0], "│  ");
    assert_eq!(super::gutter::GROUP_BOX_PREFIXES[5], "│       ");
    assert_eq!(super::gutter::GROUP_BOX_BOTTOM_PREFIXES[0], "└  ");
    assert_eq!(super::gutter::GROUP_BOX_BOTTOM_PREFIXES[5], "└       ");
}

#[test]
fn test_dual_gutter_width_and_prefix_formatting() {
    // 1. dual_gutter_width calculations
    assert_eq!(dual_gutter_width(0, 0), 3);
    assert_eq!(dual_gutter_width(0, 3), 6);
    assert_eq!(dual_gutter_width(0, 4), 7);
    assert_eq!(dual_gutter_width(3, 4), 11); // 1 + 3 + 1 + 4 + 2
    assert_eq!(dual_gutter_width(4, 4), 12); // 1 + 4 + 1 + 4 + 2
    assert_eq!(dual_gutter_width(5, 5), 14); // 1 + 5 + 1 + 5 + 2

    let theme = DiffuseTheme::dark();

    // 2. prefix_of_with_mod_side_and_widths with old_w = 3, new_w = 4 (width
    //    11)
    let runs = [];
    let p_ctx = prefix_of_with_mod_side_and_widths(
        RowKind::Ctx,
        None,
        None,
        None,
        None,
        Some(10),
        Some(8),
        &runs,
        3,
        4,
    );
    assert_eq!(p_ctx, "   8   10  ");
    assert_eq!(p_ctx.len(), 11);

    let p_add = prefix_of_with_mod_side_and_widths(
        RowKind::Add,
        None,
        None,
        None,
        None,
        Some(10),
        None,
        &runs,
        3,
        4,
    );
    assert_eq!(p_add, "       10 +");
    assert_eq!(p_add.len(), 11);

    let p_del = prefix_of_with_mod_side_and_widths(
        RowKind::Del,
        None,
        None,
        None,
        None,
        None,
        Some(8),
        &runs,
        3,
        4,
    );
    assert_eq!(p_del, "   8      -");
    assert_eq!(p_del.len(), 11);

    let p_mod = prefix_of_with_mod_side_and_widths(
        RowKind::Mod,
        None,
        None,
        None,
        None,
        Some(10),
        Some(8),
        &runs,
        3,
        4,
    );
    assert_eq!(p_mod, "   8   10 ~");
    assert_eq!(p_mod.len(), 11);

    let p_mov_src = prefix_of_with_mod_side_and_widths(
        RowKind::Mov,
        Some(MovSide::Src),
        None,
        None,
        None,
        None,
        Some(8),
        &runs,
        3,
        4,
    );
    assert_eq!(p_mov_src, "   8     ≈-");
    assert_eq!(crate::width::display_width(&p_mov_src), 11);

    let p_mov_tgt = prefix_of_with_mod_side_and_widths(
        RowKind::Mov,
        Some(MovSide::Tgt),
        None,
        None,
        None,
        Some(10),
        None,
        &runs,
        3,
        4,
    );
    assert_eq!(p_mov_tgt, "       10≈+");

    let p_ctx = prefix_of_with_mod_side_and_widths(
        RowKind::Ctx,
        None,
        None,
        None,
        None,
        Some(10),
        Some(8),
        &runs,
        3,
        4,
    );
    assert_eq!(p_ctx, "   8   10  ");
    assert_eq!(crate::width::display_width(&p_ctx), 11);

    let p_ctx_grouped = prefix_of_with_mod_side_and_widths(
        RowKind::Ctx,
        None,
        None,
        None,
        Some(peer_group()),
        Some(10),
        Some(8),
        &runs,
        3,
        4,
    );
    assert_eq!(
        p_ctx_grouped, "┌  8   10  ",
        "the anchor marks its formation"
    );
    assert_eq!(crate::width::display_width(&p_ctx_grouped), 11);
    assert_eq!(crate::width::display_width(&p_mov_tgt), 11);

    let p_mod_del = prefix_of_with_mod_side_and_widths(
        RowKind::Mod,
        None,
        Some(ModSide::Del),
        Some(GroupGlyph::Top),
        None,
        None,
        Some(8),
        &runs,
        3,
        4,
    );
    assert_eq!(p_mod_del, "┌  8      -");
    assert_eq!(crate::width::display_width(&p_mod_del), 11);

    let p_mod_add = prefix_of_with_mod_side_and_widths(
        RowKind::Mod,
        None,
        Some(ModSide::Add),
        Some(GroupGlyph::Bottom),
        None,
        Some(10),
        None,
        &runs,
        3,
        4,
    );
    assert_eq!(p_mod_add, "└      10 +");
    assert_eq!(crate::width::display_width(&p_mod_add), 11);

    let p_mod_del_unboxed = prefix_of_with_mod_side_and_widths(
        RowKind::Mod,
        None,
        Some(ModSide::Del),
        None,
        None,
        None,
        Some(8),
        &runs,
        3,
        4,
    );
    assert_eq!(p_mod_del_unboxed, "   8      -");
    let p_mod_add_unboxed = prefix_of_with_mod_side_and_widths(
        RowKind::Mod,
        None,
        Some(ModSide::Add),
        None,
        None,
        Some(10),
        None,
        &runs,
        3,
        4,
    );
    assert_eq!(p_mod_add_unboxed, "       10 +");

    // 3. styled_prefix_spans_with_widths width validation
    let span_len = |spans: &[StyledSpan]| {
        spans
            .iter()
            .map(|s| crate::width::display_width(&s.text))
            .sum::<usize>()
    };

    let s_ctx = styled_prefix_spans_with_widths(
        RowKind::Ctx,
        None,
        None,
        None,
        None,
        Some(10),
        Some(8),
        &runs,
        false,
        None,
        &theme,
        3,
        4,
    );
    assert_eq!(span_len(&s_ctx), 11);

    let s_add = styled_prefix_spans_with_widths(
        RowKind::Add,
        None,
        None,
        None,
        None,
        Some(10),
        None,
        &runs,
        false,
        None,
        &theme,
        3,
        4,
    );
    assert_eq!(span_len(&s_add), 11);

    let s_del = styled_prefix_spans_with_widths(
        RowKind::Del,
        None,
        None,
        None,
        None,
        None,
        Some(8),
        &runs,
        false,
        None,
        &theme,
        3,
        4,
    );
    assert_eq!(span_len(&s_del), 11);

    let s_mod = styled_prefix_spans_with_widths(
        RowKind::Mod,
        None,
        None,
        None,
        None,
        Some(10),
        Some(8),
        &runs,
        false,
        None,
        &theme,
        3,
        4,
    );
    assert_eq!(span_len(&s_mod), 11);

    let s_mov_src = styled_prefix_spans_with_widths(
        RowKind::Mov,
        Some(MovSide::Src),
        None,
        None,
        None,
        None,
        Some(8),
        &runs,
        false,
        None,
        &theme,
        3,
        4,
    );
    assert_eq!(span_len(&s_mov_src), 11);

    let s_mov_tgt = styled_prefix_spans_with_widths(
        RowKind::Mov,
        Some(MovSide::Tgt),
        None,
        None,
        None,
        Some(10),
        None,
        &runs,
        false,
        None,
        &theme,
        3,
        4,
    );
    assert_eq!(span_len(&s_mov_tgt), 11);

    let s_mod_del = styled_prefix_spans_with_widths(
        RowKind::Mod,
        None,
        Some(ModSide::Del),
        Some(GroupGlyph::Top),
        None,
        None,
        Some(8),
        &runs,
        false,
        None,
        &theme,
        3,
        4,
    );
    assert_eq!(s_mod_del[0].text, "┌");
    assert_eq!(s_mod_del[1].text, "  8");
    assert_eq!(s_mod_del[2].text, "      "); // 1 space + 4 blank_new + 1 mov col
    assert_eq!(s_mod_del[3].text, "-");

    // 4. continuation_prefix_spans_with_group_glyph_and_widths
    let cont_normal =
        continuation_prefix_spans_with_group_glyph_and_widths(None, &theme, None, 3, 4);
    assert_eq!(span_len(&cont_normal), 11);

    let cont_box = continuation_prefix_spans_with_group_glyph_and_widths(
        Some(GroupGlyph::Top),
        &theme,
        None,
        3,
        4,
    );
    assert_eq!(cont_box[0].text, "│");
    assert_eq!(cont_box[1].text, "          "); // 11 - 1 = 10 spaces

    let cont_plain_box =
        continuation_prefix_plain_with_group_glyph_and_widths(Some(GroupGlyph::Top), 3, 4);
    assert_eq!(cont_plain_box, "│          ");

    let cont_box_bottom = continuation_prefix_spans_with_group_glyph_and_widths(
        Some(GroupGlyph::Bottom),
        &theme,
        None,
        3,
        4,
    );
    assert_eq!(cont_box_bottom[0].text, "└");
    assert_eq!(cont_box_bottom[1].text, "          ");

    let cont_plain_box_bottom =
        continuation_prefix_plain_with_group_glyph_and_widths(Some(GroupGlyph::Bottom), 3, 4);
    assert_eq!(cont_plain_box_bottom, "└          ");
}

#[test]
fn test_side_by_side_gutter_formatting_and_partitioning() {
    // 1. split_pane_widths
    assert_eq!(split_pane_widths(80), (39, 40));
    assert_eq!(split_pane_widths(120), (59, 60));
    assert_eq!(split_pane_widths(101), (50, 50));
    assert_eq!(split_pane_widths(0), (0, 0));
    assert_eq!(split_pane_widths(1), (0, 0));
    assert_eq!(split_pane_widths(2), (0, 1));
    assert_eq!(split_pane_widths(3), (1, 1));

    // 2. split_gutter_widths and split_pane_layout
    assert_eq!(split_gutter_widths(3, 4), (6, 7));
    assert_eq!(split_gutter_widths(0, 0), (3, 3));

    let layout = split_pane_layout(80, 3, 4);
    assert_eq!(
        layout,
        SplitPaneLayout {
            left_w: 39,
            right_w: 40,
            left_gw: 6,
            right_gw: 7,
            left_cols: 33,
            right_cols: 33,
        }
    );
    let narrow_layout = split_pane_layout(1, 0, 0);
    assert_eq!(narrow_layout.left_cols, 1);
    assert_eq!(narrow_layout.right_cols, 1);

    // 2b. is_left_active and is_right_active
    assert!(is_left_active(RowKind::Ctx, None));
    assert!(is_left_active(RowKind::Mod, None));
    assert!(is_left_active(RowKind::Del, None));
    assert!(!is_left_active(RowKind::Add, None));
    assert!(is_left_active(RowKind::Mov, Some(MovSide::Src)));
    assert!(!is_left_active(RowKind::Mov, Some(MovSide::Tgt)));

    assert!(is_right_active(RowKind::Ctx, None));
    assert!(is_right_active(RowKind::Mod, None));
    assert!(!is_right_active(RowKind::Del, None));
    assert!(is_right_active(RowKind::Add, None));
    assert!(!is_right_active(RowKind::Mov, Some(MovSide::Src)));
    assert!(is_right_active(RowKind::Mov, Some(MovSide::Tgt)));

    // 2c. split_left_glyph and split_right_glyph
    assert_eq!(split_left_glyph(RowKind::Ctx, None), "  ");
    assert_eq!(split_left_glyph(RowKind::Mod, None), " -");
    assert_eq!(split_left_glyph(RowKind::Del, None), " -");
    assert_eq!(split_left_glyph(RowKind::Mov, Some(MovSide::Src)), "≈-");
    assert_eq!(split_left_glyph(RowKind::Mov, Some(MovSide::Tgt)), "  ");

    assert_eq!(split_right_glyph(RowKind::Ctx, None), "  ");
    assert_eq!(split_right_glyph(RowKind::Mod, None), " +");
    assert_eq!(split_right_glyph(RowKind::Add, None), " +");
    assert_eq!(split_right_glyph(RowKind::Mov, Some(MovSide::Tgt)), "≈+");
    assert_eq!(split_right_glyph(RowKind::Mov, Some(MovSide::Src)), "  ");

    // 3. Plain prefixes: left (old) side with width 3 (gutter width 6)
    assert_eq!(
        split_left_prefix_of(RowKind::Ctx, None, None, Some(42), 3),
        "  42  "
    );
    assert_eq!(
        split_left_prefix_of(RowKind::Mod, None, None, Some(42), 3),
        "  42 -"
    );
    assert_eq!(
        split_left_prefix_of(RowKind::Del, None, None, Some(42), 3),
        "  42 -"
    );
    assert_eq!(
        split_left_prefix_of(RowKind::Add, None, None, None, 3),
        "      "
    );
    assert_eq!(
        split_left_prefix_of(RowKind::Mov, Some(MovSide::Src), None, Some(42), 3),
        "  42≈-"
    );
    assert_eq!(
        split_left_prefix_of(RowKind::Mov, Some(MovSide::Tgt), None, None, 3),
        "      "
    );

    assert_eq!(
        split_left_prefix_of(RowKind::Ctx, None, Some(peer_group()), Some(42), 3),
        "┌ 42  "
    );

    // 4. Plain prefixes: right (new) side with width 4 (gutter width 7)
    assert_eq!(
        split_right_prefix_of(RowKind::Ctx, None, None, Some(105), 4),
        "  105  "
    );
    assert_eq!(
        split_right_prefix_of(RowKind::Mod, None, None, Some(105), 4),
        "  105 +"
    );
    assert_eq!(
        split_right_prefix_of(RowKind::Add, None, None, Some(105), 4),
        "  105 +"
    );
    assert_eq!(
        split_right_prefix_of(RowKind::Del, None, None, None, 4),
        "       "
    );
    assert_eq!(
        split_right_prefix_of(RowKind::Mov, Some(MovSide::Tgt), None, Some(105), 4),
        "  105≈+"
    );
    assert_eq!(
        split_right_prefix_of(RowKind::Ctx, None, Some(peer_group()), Some(105), 4),
        "┌ 105  "
    );
    assert_eq!(
        split_right_prefix_of(RowKind::Mov, Some(MovSide::Src), None, None, 4),
        "       "
    );

    // Peer group plain prefixes (including inactive pane frame)
    assert_eq!(
        split_left_prefix_of(RowKind::Mod, None, Some(peer_group()), Some(42), 3),
        "┌ 42 -"
    );
    assert_eq!(
        split_left_prefix_of(RowKind::Del, None, Some(peer_group()), Some(42), 3),
        "┌ 42 -"
    );
    assert_eq!(
        split_left_prefix_of(RowKind::Add, None, Some(peer_group()), None, 3),
        "┌     "
    );
    assert_eq!(
        split_left_prefix_of(
            RowKind::Mov,
            Some(MovSide::Src),
            Some(peer_group()),
            Some(42),
            3
        ),
        "┌ 42≈-"
    );
    assert_eq!(
        split_right_prefix_of(RowKind::Mod, None, Some(peer_group()), Some(105), 4),
        "┌ 105 +"
    );
    assert_eq!(
        split_right_prefix_of(RowKind::Add, None, Some(peer_group()), Some(105), 4),
        "┌ 105 +"
    );
    assert_eq!(
        split_right_prefix_of(RowKind::Del, None, Some(peer_group()), None, 4),
        "┌      "
    );
    assert_eq!(
        split_right_prefix_of(
            RowKind::Mov,
            Some(MovSide::Tgt),
            Some(peer_group()),
            Some(105),
            4
        ),
        "┌ 105≈+"
    );

    // 5. Styled prefix spans: width parity
    let theme = DiffuseTheme::dark();
    let span_len = |spans: &[StyledSpan]| {
        spans
            .iter()
            .map(|s| crate::width::display_width(&s.text))
            .sum::<usize>()
    };

    let del_gutter = &theme.palette[Cursor::Rest][DiffKind::Del].gutter;
    let add_gutter = &theme.palette[Cursor::Rest][DiffKind::Add].gutter;
    let mod_gutter = &theme.palette[Cursor::Rest][DiffKind::Mod].gutter;

    let s_l_ctx =
        styled_split_left_prefix_spans(RowKind::Ctx, None, None, Some(42), false, None, &theme, 3);
    assert_eq!(span_len(&s_l_ctx), 6);
    let s_l_mod =
        styled_split_left_prefix_spans(RowKind::Mod, None, None, Some(42), false, None, &theme, 3);
    assert_eq!(span_len(&s_l_mod), 6);
    assert_eq!(span_text(&s_l_mod), "  42 -");
    assert_eq!(s_l_mod[0].fg, Some(del_gutter.num.color));
    assert_eq!(s_l_mod[0].italic, del_gutter.num.italic);
    assert_eq!(s_l_mod[1].text, " ");
    assert!(!s_l_mod[1].italic);
    assert_eq!(s_l_mod[2].text, "-");
    assert_eq!(s_l_mod[2].fg, Some(del_gutter.icon.color));
    let s_l_del =
        styled_split_left_prefix_spans(RowKind::Del, None, None, Some(42), false, None, &theme, 3);
    assert_eq!(span_len(&s_l_del), 6);
    let s_l_add =
        styled_split_left_prefix_spans(RowKind::Add, None, None, None, false, None, &theme, 3);
    assert_eq!(span_len(&s_l_add), 6);
    assert_eq!(s_l_add[0].text, "      ");

    let s_r_ctx = styled_split_right_prefix_spans(
        RowKind::Ctx,
        None,
        None,
        Some(105),
        false,
        None,
        &theme,
        4,
    );
    assert_eq!(span_len(&s_r_ctx), 7);
    let s_r_mod = styled_split_right_prefix_spans(
        RowKind::Mod,
        None,
        None,
        Some(105),
        false,
        None,
        &theme,
        4,
    );
    assert_eq!(span_len(&s_r_mod), 7);
    assert_eq!(span_text(&s_r_mod), "  105 +");
    assert_eq!(s_r_mod[0].fg, Some(add_gutter.num.color));
    assert_eq!(s_r_mod[0].italic, add_gutter.num.italic);
    assert_eq!(s_r_mod[1].text, "+");
    assert_eq!(s_r_mod[1].fg, Some(add_gutter.icon.color));
    let s_r_add = styled_split_right_prefix_spans(
        RowKind::Add,
        None,
        None,
        Some(105),
        false,
        None,
        &theme,
        4,
    );
    assert_eq!(span_len(&s_r_add), 7);
    let s_r_del =
        styled_split_right_prefix_spans(RowKind::Del, None, None, None, false, None, &theme, 4);
    assert_eq!(span_len(&s_r_del), 7);
    assert_eq!(s_r_del[0].text, "       ");

    // Peer group styled prefix spans
    let s_l_peer = styled_split_left_prefix_spans(
        RowKind::Mod,
        None,
        Some(peer_group()),
        Some(42),
        false,
        None,
        &theme,
        3,
    );
    assert_eq!(span_len(&s_l_peer), 6);
    assert_eq!(s_l_peer[0].text, "┌");
    assert_eq!(s_l_peer[0].fg, Some(mod_gutter.icon.color));
    assert_eq!(s_l_peer[1].fg, Some(del_gutter.num.color));
    assert_eq!(s_l_peer[1].italic, del_gutter.num.italic);
    assert_eq!(s_l_peer[2].text, " ");
    assert_eq!(s_l_peer[3].text, "-");
    assert_eq!(s_l_peer[3].fg, Some(del_gutter.icon.color));

    let s_l_peer_del = styled_split_left_prefix_spans(
        RowKind::Del,
        None,
        Some(peer_group()),
        Some(42),
        false,
        None,
        &theme,
        3,
    );
    assert_eq!(span_len(&s_l_peer_del), 6);
    assert_eq!(s_l_peer_del[0].text, "┌");
    assert_eq!(s_l_peer_del[3].text, "-");

    // Blank left pane on grouped Add draws matching heavy box frame on the left
    let s_l_peer_blank = styled_split_left_prefix_spans_with_group_glyph(
        RowKind::Add,
        None,
        Some(peer_group()),
        Some(GroupGlyph::Bottom),
        None,
        false,
        None,
        &theme,
        3,
    );
    assert_eq!(span_len(&s_l_peer_blank), 6);
    assert_eq!(span_text(&s_l_peer_blank), "└     ");

    let s_r_peer_mod = styled_split_right_prefix_spans(
        RowKind::Mod,
        None,
        Some(peer_group()),
        Some(105),
        false,
        None,
        &theme,
        4,
    );
    assert_eq!(span_len(&s_r_peer_mod), 7);
    assert_eq!(s_r_peer_mod[0].text, "┌");
    assert_eq!(s_r_peer_mod[0].fg, Some(mod_gutter.icon.color));
    assert_eq!(s_r_peer_mod[1].fg, Some(add_gutter.num.color));
    assert_eq!(s_r_peer_mod[1].italic, add_gutter.num.italic);
    assert_eq!(s_r_peer_mod[2].text, "+");
    assert_eq!(s_r_peer_mod[2].fg, Some(add_gutter.icon.color));

    let s_r_peer_add = styled_split_right_prefix_spans(
        RowKind::Add,
        None,
        Some(peer_group()),
        Some(105),
        false,
        None,
        &theme,
        4,
    );
    assert_eq!(span_len(&s_r_peer_add), 7);
    assert_eq!(s_r_peer_add[0].text, "┌");
    assert_eq!(s_r_peer_add[2].text, "+");

    // Minimum split pane width threshold
    assert_eq!(MIN_SIDE_BY_SIDE_PANE_CHARS, 80);
    assert!(!is_wide_enough_for_side_by_side(80));
    assert!(!is_wide_enough_for_side_by_side(120));
    assert!(!is_wide_enough_for_side_by_side(160));
    assert!(is_wide_enough_for_side_by_side(161));
    assert!(is_wide_enough_for_side_by_side(200));

    // 6. Continuation prefixes
    let s_l_cont = styled_split_left_continuation_prefix_spans(None, 3);
    assert_eq!(span_len(&s_l_cont), 6);
    let s_r_cont = styled_split_right_continuation_prefix_spans(None, 4);
    assert_eq!(span_len(&s_r_cont), 7);

    assert_eq!(split_left_continuation_prefix_plain(3), "      ");
    assert_eq!(split_right_continuation_prefix_plain(4), "       ");
}

#[test]
fn test_side_by_side_row_segment_spans_and_ansi_serialization() {
    let theme = DiffuseTheme::dark();
    let (left_w, right_w) = split_pane_widths(80); // (39, 40)
    assert_eq!((left_w, right_w), (39, 40));

    // 1. Context Row
    let ctx_row = crate::core::wire::OutputRow {
        kind: RowKind::Ctx,
        mov_side: None,
        new_line: Some(10),
        old_line: Some(10),
        runs: vec![OutputRun {
            text: crate::core::wire::CompactString::const_new("fn calculate() -> i32 { 42 }"),
            kind: RunKind::Ctx,
            color: TokenColor::Default,
            sgr: None,
        }],
        wholesale: false,
        group: None,
    };
    let l_pref =
        styled_split_left_prefix_spans(RowKind::Ctx, None, None, Some(10), false, None, &theme, 3);
    let r_pref =
        styled_split_right_prefix_spans(RowKind::Ctx, None, None, Some(10), false, None, &theme, 3);
    let line = side_by_side_row_segment_spans(
        &ctx_row, 0, left_w, right_w, l_pref, r_pref, false, false, 0, false, true, &theme,
    );
    assert_eq!(crate::span::spans_width(&line.spans), 80);
    // Left pane has width 39, divider has width 1 ("│"), right pane has width
    // 40
    let div_idx = line
        .spans
        .iter()
        .position(|s| s.text == "│")
        .expect("missing divider");
    let left_width: usize = line.spans[..div_idx]
        .iter()
        .map(|s| crate::width::display_width(&s.text))
        .sum();
    let right_width: usize = line.spans[div_idx + 1..]
        .iter()
        .map(|s| crate::width::display_width(&s.text))
        .sum();
    assert_eq!(left_width, 39);
    assert_eq!(right_width, 40);

    // 2. Mod Row
    let mod_row = crate::core::wire::OutputRow {
        kind: RowKind::Mod,
        mov_side: None,
        old_line: Some(42),
        new_line: Some(42),
        runs: vec![
            OutputRun {
                text: crate::core::wire::CompactString::const_new("let val = "),
                kind: RunKind::Ctx,
                color: TokenColor::Default,
                sgr: None,
            },
            OutputRun {
                text: crate::core::wire::CompactString::const_new("old_calc();"),
                kind: RunKind::Del,
                color: TokenColor::Default,
                sgr: None,
            },
            OutputRun {
                text: crate::core::wire::CompactString::const_new("new_calc();"),
                kind: RunKind::Add,
                color: TokenColor::Default,
                sgr: None,
            },
        ],
        wholesale: false,
        group: None,
    };
    let l_pref =
        styled_split_left_prefix_spans(RowKind::Mod, None, None, Some(42), false, None, &theme, 3);
    let r_pref =
        styled_split_right_prefix_spans(RowKind::Mod, None, None, Some(42), false, None, &theme, 3);
    let line = side_by_side_row_segment_spans(
        &mod_row, 0, left_w, right_w, l_pref, r_pref, false, false, 0, false, true, &theme,
    );
    assert_eq!(crate::span::spans_width(&line.spans), 80);
    let div_idx = line
        .spans
        .iter()
        .position(|s| s.text == "│")
        .expect("missing divider");
    let left_spans = &line.spans[..div_idx];
    let right_spans = &line.spans[div_idx + 1..];
    // Left pane has old_calc() with strikethrough, no new_calc()
    assert!(
        left_spans
            .iter()
            .any(|s| s.text.contains("old_calc") && s.strikethrough)
    );
    assert!(!left_spans.iter().any(|s| s.text.contains("new_calc")));
    // Right pane has new_calc() with fill bg and no strikethrough, no
    // old_calc()
    assert!(
        right_spans
            .iter()
            .any(|s| s.text.contains("new_calc") && !s.strikethrough)
    );
    assert!(!right_spans.iter().any(|s| s.text.contains("old_calc")));

    // 3. Del Row: left active, right blank
    let del_row = crate::core::wire::OutputRow {
        kind: RowKind::Del,
        mov_side: None,
        old_line: Some(5),
        new_line: None,
        runs: vec![OutputRun {
            text: crate::core::wire::CompactString::const_new("del_fn();"),
            kind: RunKind::Del,
            color: TokenColor::Default,
            sgr: None,
        }],
        wholesale: false,
        group: None,
    };
    let l_pref =
        styled_split_left_prefix_spans(RowKind::Del, None, None, Some(5), false, None, &theme, 3);
    let r_pref =
        styled_split_right_prefix_spans(RowKind::Del, None, None, None, false, None, &theme, 3);
    let line = side_by_side_row_segment_spans(
        &del_row, 0, left_w, right_w, l_pref, r_pref, false, false, 0, false, true, &theme,
    );
    assert_eq!(crate::span::spans_width(&line.spans), 80);
    let div_idx = line
        .spans
        .iter()
        .position(|s| s.text == "│")
        .expect("missing divider");
    assert!(
        line.spans[..div_idx]
            .iter()
            .any(|s| s.text.contains("del_fn"))
    );
    let right_text: String = line.spans[div_idx + 1..]
        .iter()
        .map(|s| s.text.as_str())
        .collect();
    assert_eq!(right_text.trim(), "");
    let ctx_bg = theme.palette[Cursor::Rest][DiffKind::Ctx].surface.bg;
    assert_eq!(
        line.spans[div_idx].bg,
        Some(ctx_bg),
        "unselected center divider must use ctx canvas bg"
    );
    assert!(
        line.spans[div_idx + 1..]
            .iter()
            .all(|s| s.bg == Some(ctx_bg)),
        "blank right pane on Del row must paint ctx canvas bg"
    );
    assert_eq!(line.line_bg, Some(ctx_bg));

    // 4. Add Row: left blank, right active
    let add_row = crate::core::wire::OutputRow {
        kind: RowKind::Add,
        mov_side: None,
        old_line: None,
        new_line: Some(6),
        runs: vec![OutputRun {
            text: crate::core::wire::CompactString::const_new("add_fn();"),
            kind: RunKind::Add,
            color: TokenColor::Default,
            sgr: None,
        }],
        wholesale: false,
        group: None,
    };
    let l_pref =
        styled_split_left_prefix_spans(RowKind::Add, None, None, None, false, None, &theme, 3);
    let r_pref =
        styled_split_right_prefix_spans(RowKind::Add, None, None, Some(6), false, None, &theme, 3);
    let line = side_by_side_row_segment_spans(
        &add_row, 0, left_w, right_w, l_pref, r_pref, false, false, 0, false, true, &theme,
    );
    assert_eq!(crate::span::spans_width(&line.spans), 80);
    let div_idx = line
        .spans
        .iter()
        .position(|s| s.text == "│")
        .expect("missing divider");
    let left_text: String = line.spans[..div_idx]
        .iter()
        .map(|s| s.text.as_str())
        .collect();
    assert_eq!(left_text.trim(), "");
    assert!(
        line.spans[..div_idx].iter().all(|s| s.bg == Some(ctx_bg)),
        "blank left pane on Add row must paint ctx canvas bg"
    );
    assert!(
        line.spans[div_idx + 1..]
            .iter()
            .any(|s| s.text.contains("add_fn"))
    );

    // 5. ANSI serialization
    let ansi = render_side_by_side_row_segment(
        &mod_row,
        0,
        left_w,
        right_w,
        &styled_split_left_prefix_spans(RowKind::Mod, None, None, Some(42), false, None, &theme, 3),
        &styled_split_right_prefix_spans(
            RowKind::Mod,
            None,
            None,
            Some(42),
            false,
            None,
            &theme,
            3,
        ),
        false,
        false,
        0,
        false,
        true,
        &theme,
    );
    assert!(ansi.contains('│'));
    assert!(ansi.contains("old_calc"));
    assert!(ansi.contains("new_calc"));

    // 6. Relocation Rows: MovSrc and MovTgt
    let mov_src_row = crate::core::wire::OutputRow {
        kind: RowKind::Mov,
        mov_side: Some(MovSide::Src),
        old_line: Some(15),
        new_line: None,
        runs: vec![OutputRun {
            text: crate::core::wire::CompactString::const_new("moved_src();"),
            kind: RunKind::MovedSrc,
            color: TokenColor::Default,
            sgr: None,
        }],
        wholesale: false,
        group: None,
    };
    let l_pref = styled_split_left_prefix_spans(
        RowKind::Mov,
        Some(MovSide::Src),
        None,
        Some(15),
        false,
        None,
        &theme,
        3,
    );
    let r_pref = styled_split_right_prefix_spans(
        RowKind::Mov,
        Some(MovSide::Src),
        None,
        None,
        false,
        None,
        &theme,
        3,
    );
    let line = side_by_side_row_segment_spans(
        &mov_src_row,
        0,
        left_w,
        right_w,
        l_pref,
        r_pref,
        false,
        false,
        0,
        false,
        true,
        &theme,
    );
    assert_eq!(crate::span::spans_width(&line.spans), 80);
    let div_idx = line
        .spans
        .iter()
        .position(|s| s.text == "│")
        .expect("missing divider");
    assert!(
        line.spans[..div_idx]
            .iter()
            .any(|s| s.text.contains("moved_src"))
    );
    let r_text: String = line.spans[div_idx + 1..]
        .iter()
        .map(|s| s.text.as_str())
        .collect();
    assert_eq!(r_text.trim(), "");

    let mov_tgt_row = crate::core::wire::OutputRow {
        kind: RowKind::Mov,
        mov_side: Some(MovSide::Tgt),
        old_line: None,
        new_line: Some(25),
        runs: vec![OutputRun {
            text: crate::core::wire::CompactString::const_new("moved_tgt();"),
            kind: RunKind::MovedTgt,
            color: TokenColor::Default,
            sgr: None,
        }],
        wholesale: false,
        group: None,
    };
    let l_pref = styled_split_left_prefix_spans(
        RowKind::Mov,
        Some(MovSide::Tgt),
        None,
        None,
        false,
        None,
        &theme,
        3,
    );
    let r_pref = styled_split_right_prefix_spans(
        RowKind::Mov,
        Some(MovSide::Tgt),
        None,
        Some(25),
        false,
        None,
        &theme,
        3,
    );
    let line = side_by_side_row_segment_spans(
        &mov_tgt_row,
        0,
        left_w,
        right_w,
        l_pref,
        r_pref,
        false,
        false,
        0,
        false,
        true,
        &theme,
    );
    assert_eq!(crate::span::spans_width(&line.spans), 80);
    let div_idx = line
        .spans
        .iter()
        .position(|s| s.text == "│")
        .expect("missing divider");
    let l_text: String = line.spans[..div_idx]
        .iter()
        .map(|s| s.text.as_str())
        .collect();
    assert_eq!(l_text.trim(), "");
    assert!(
        line.spans[div_idx + 1..]
            .iter()
            .any(|s| s.text.contains("moved_tgt"))
    );

    // 7. Multi-segment continuation wrapping (s_idx > 0)
    let long_mod_row = crate::core::wire::OutputRow {
        kind: RowKind::Mod,
        mov_side: None,
        old_line: Some(1),
        new_line: Some(1),
        runs: vec![
            OutputRun {
                text: crate::core::wire::CompactString::const_new("short;"),
                kind: RunKind::Del,
                color: TokenColor::Default,
                sgr: None,
            },
            OutputRun {
                text: crate::core::wire::CompactString::const_new(
                    "this is a very long new text line that definitely wraps across multiple segments in forty columns",
                ),
                kind: RunKind::Add,
                color: TokenColor::Default,
                sgr: None,
            },
        ],
        wholesale: false,
        group: None,
    };
    let l_cont = styled_split_left_continuation_prefix_spans(None, 3);
    let r_cont = styled_split_right_continuation_prefix_spans(None, 3);
    let line_s1 = side_by_side_row_segment_spans(
        &long_mod_row,
        1,
        left_w,
        right_w,
        l_cont,
        r_cont,
        false,
        false,
        0,
        false,
        true,
        &theme,
    );
    assert_eq!(crate::span::spans_width(&line_s1.spans), 80);
    let div_idx = line_s1
        .spans
        .iter()
        .position(|s| s.text == "│")
        .expect("missing divider");
    // Left pane s_idx = 1 has continuation prefix and blank spaces, but
    // maintains del_tint_bg
    let l_text: String = line_s1.spans[..div_idx]
        .iter()
        .map(|s| s.text.as_str())
        .collect();
    assert_eq!(l_text.trim(), "");
    assert_eq!(crate::span::spans_width(&line_s1.spans[..div_idx]), 39);
    // Right pane s_idx = 1 has continuation of the wrapped addition line
    let r_text: String = line_s1.spans[div_idx + 1..]
        .iter()
        .map(|s| s.text.as_str())
        .collect();
    assert!(!r_text.trim().is_empty());
    assert_eq!(crate::span::spans_width(&line_s1.spans[div_idx + 1..]), 40);

    // 8. Edge widths: 0x0, left-only, right-only
    let empty_line = side_by_side_row_segment_spans(
        &ctx_row,
        0,
        0,
        0,
        vec![],
        vec![],
        false,
        false,
        0,
        false,
        true,
        &theme,
    );
    assert_eq!(empty_line.spans.len(), 0);

    let left_only = side_by_side_row_segment_spans(
        &ctx_row,
        0,
        30,
        0,
        styled_split_left_prefix_spans(RowKind::Ctx, None, None, Some(10), false, None, &theme, 3),
        vec![],
        false,
        false,
        0,
        false,
        true,
        &theme,
    );
    assert_eq!(crate::span::spans_width(&left_only.spans), 30);
    assert!(!left_only.spans.iter().any(|s| s.text == "│"));

    let right_only = side_by_side_row_segment_spans(
        &ctx_row,
        0,
        0,
        30,
        vec![],
        styled_split_right_prefix_spans(RowKind::Ctx, None, None, Some(10), false, None, &theme, 3),
        false,
        false,
        0,
        false,
        true,
        &theme,
    );
    assert_eq!(crate::span::spans_width(&right_only.spans), 30);
    assert!(!right_only.spans.iter().any(|s| s.text == "│"));

    // 9. Selected cursor and band states
    let sel_line = side_by_side_row_segment_spans(
        &mod_row,
        0,
        left_w,
        right_w,
        styled_split_left_prefix_spans(RowKind::Mod, None, None, Some(42), false, None, &theme, 3),
        styled_split_right_prefix_spans(RowKind::Mod, None, None, Some(42), false, None, &theme, 3),
        true,
        false,
        0,
        false,
        true,
        &theme,
    );
    let div_idx = sel_line
        .spans
        .iter()
        .position(|s| s.text == "│")
        .expect("missing divider");
    let band_bg = theme.palette[Cursor::Row].band.bg;
    assert_eq!(sel_line.spans[div_idx].bg, Some(band_bg));
}

#[test]
fn test_slice_by_visual_width_ascii_and_unicode_fast_paths() {
    use std::borrow::Cow;

    // Printable ASCII, tab-free fast path borrows directly without allocating
    // (including start >= len and max_cols = usize::MAX).
    assert!(matches!(
        slice_by_visual_width("abcdef", 0, 3),
        Cow::Borrowed("abc")
    ));
    assert!(matches!(
        slice_by_visual_width("abcdef", 2, 3),
        Cow::Borrowed("cde")
    ));
    assert!(matches!(
        slice_by_visual_width("abcdef", 10, 3),
        Cow::Borrowed("")
    ));
    assert!(matches!(
        slice_by_visual_width("abcdef", 0, usize::MAX),
        Cow::Borrowed("abcdef")
    ));
    assert!(matches!(
        slice_by_visual_width("abcdef", 2, usize::MAX),
        Cow::Borrowed("cdef")
    ));

    // Control characters, tabs, and wide Unicode fall back to tab-expanded /
    // grapheme slicing, including graphemes and tabs straddling wrap
    // boundaries.
    // Control characters count as zero columns, so taking 2 visual columns
    // from "a\x07bc" includes both 'a' and 'b'.
    assert_eq!(slice_by_visual_width("a\x07bc", 0, 2), "a\x07b");
    assert_eq!(slice_by_visual_width("\tabc", 2, 4), "  ab");
    assert_eq!(slice_by_visual_width("a\tb", 2, 3), "  b");
    assert_eq!(slice_by_visual_width("a✅b", 1, 2), "✅");
    // Wide grapheme at columns 1..3 straddling end (cols 0..2) or start (cols
    // 2..4)
    assert_eq!(slice_by_visual_width("a✅b", 0, 2), "a");
    assert_eq!(slice_by_visual_width("a✅b", 2, 2), "b");
    assert_eq!(slice_by_visual_width("漢a字", 0, 3), "漢a");
    assert_eq!(slice_by_visual_width("漢a字", 1, 2), "a");
    assert_eq!(slice_by_visual_width("漢a字", 1, 3), "a字");
    assert_eq!(slice_by_visual_width("漢a字", 3, 2), "字");
}

#[test]
fn test_chunked_ascii_width_and_slicing_match_naive_graphemes_exhaustively() {
    use unicode_segmentation::UnicodeSegmentation;

    use crate::{
        row::text::{expand_tabs, grapheme_sum_width},
        width::grapheme_width,
    };

    let naive_slice = |text: &str, start_col: usize, max_cols: usize| -> String {
        let exp = expand_tabs(text, 4);
        let mut current_col = 0;
        let mut out = String::new();
        let mut accumulated = 0;
        let end_col = start_col.saturating_add(max_cols);
        for g in exp.graphemes(true) {
            let gw = grapheme_width(g);
            if current_col >= start_col && accumulated + gw <= max_cols {
                out.push_str(g);
                accumulated += gw;
            }
            current_col += gw;
            if current_col >= end_col {
                break;
            }
        }
        out
    };

    let corpus = [
        "",
        "plain printable ascii 1234567890",
        "cafe\u{0301} and re\u{0301}sume\u{0301}!",
        "a\u{0308}b\u{0301}c",
        "line1\r\nline2\rline3\n",
        "\x1b[38;5;208mhello ─ world → end\x1b[0m",
        "bell\x07after\x7fdel\x00nul",
        "prefix ── middle ── suffix",
        "emoji 👨‍👩‍👧‍👦 flag 🇺🇸 check ✅ end",
        "cjk 漢字abc日本語def",
        "prepend \u{0600}123 after",
        "\tindented\twith → arrow\tand ✅",
        "a\tb\u{0301}c\x1b[1md",
    ];

    for &s in &corpus {
        let naive_w: usize = s.graphemes(true).map(grapheme_width).sum();
        assert_eq!(grapheme_sum_width(s), naive_w, "width mismatch for {s:?}");

        for start in 0..=(naive_w + 2) {
            for max_cols in [0, 1, 2, 3, 5, 8, 20, usize::MAX] {
                assert_eq!(
                    slice_by_visual_width(s, start, max_cols).as_ref(),
                    naive_slice(s, start, max_cols),
                    "slice mismatch for {s:?} start={start} max={max_cols}"
                );
            }
        }
    }
}

#[test]
fn test_write_row_segment_with_width_matches_strip_ansi_width() {
    use crate::{ansi::strip_ansi, width::display_width};

    let theme = DiffuseTheme::dark();
    let cases: &[(&str, Vec<OutputRun>)] = &[
        (
            "let x = 42;",
            vec![
                OutputRun {
                    kind: RunKind::Ctx,
                    color: TokenColor::Keyword,
                    sgr: None,
                    text: "let".into(),
                },
                OutputRun::new(RunKind::Ctx, " x = "),
                OutputRun {
                    kind: RunKind::Add,
                    color: TokenColor::Number,
                    sgr: None,
                    text: "42".into(),
                },
                OutputRun::new(RunKind::Ctx, ";"),
            ],
        ),
        (
            "\tlet s = \"✅中\";",
            vec![OutputRun::new(RunKind::Ctx, "\tlet s = \"✅中\";")],
        ),
        (
            "\u{644}\u{627}",
            vec![
                OutputRun::new(RunKind::Ctx, "\u{644}"),
                OutputRun::new(RunKind::Ctx, "\u{627}"),
            ],
        ),
    ];

    for (text, runs) in cases {
        let pfx = styled_prefix_spans(
            RowKind::Mod,
            None,
            None,
            None,
            None,
            Some(1),
            Some(1),
            runs,
            false,
            None,
            &theme,
        );
        let mut out = String::new();
        let vis_w = super::segment::write_row_segment_with_width(
            &mut out,
            text,
            false,
            RowKind::Mod,
            None,
            None,
            runs,
            0,
            usize::MAX,
            &pfx,
            false,
            false,
            false,
            0,
            true,
            true,
            &theme,
            false,
        )
        .unwrap();
        let expected = display_width(expand_tabs(&strip_ansi(&out), 4));
        assert_eq!(vis_w, expected, "width mismatch for {text:?}");

        let mut dedup_out = String::new();
        let dedup_w = super::segment::write_row_segment_with_width(
            &mut dedup_out,
            text,
            false,
            RowKind::Mod,
            None,
            None,
            runs,
            0,
            usize::MAX,
            &pfx,
            false,
            false,
            false,
            0,
            true,
            true,
            &theme,
            true,
        )
        .unwrap();
        assert_eq!(dedup_w, expected, "dedup width mismatch for {text:?}");
        assert_eq!(
            crate::ansi::optimize_ansi_line(&dedup_out).as_ref(),
            crate::ansi::optimize_ansi_line(&out).as_ref(),
            "dedup_bg must match post-optimize_ansi output for {text:?}"
        );
    }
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

#[test]
fn test_single_row_peer_group_fallback_renders_opening_middle_and_closing_corners() {
    let mk = |slot, slots| {
        Some(PeerGroup {
            id: GroupId(9),
            slot,
            slots,
            n: 1,
            m: 3,
        })
    };
    let top = prefix_of(RowKind::Mod, None, mk(0, 3), Some(10), Some(10), &[]);
    let mid = prefix_of(RowKind::Add, None, mk(1, 3), Some(11), None, &[]);
    let end = prefix_of(RowKind::Add, None, mk(2, 3), Some(12), None, &[]);
    assert!(
        top.contains('┌'),
        "slot 0 of 3 must draw top corner: {top:?}"
    );
    assert!(
        mid.contains('│') && !mid.contains('┌') && !mid.contains('└'),
        "slot 1 of 3 must draw middle rail: {mid:?}"
    );
    assert!(
        end.contains('└'),
        "closing slot 2 of 3 must draw bottom corner without explicit GroupGlyph: {end:?}"
    );
}
