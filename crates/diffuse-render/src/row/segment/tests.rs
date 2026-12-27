use diffuse_syntax::color::TokenColor;

use super::*;
use crate::{
    ansi::ColorExt,
    core::{
        merge::RunKind,
        parse::{RowKind, Spans},
        wire::{MovSide, OutputRun},
    },
    row::{
        gutter::{
            split_pane_widths, styled_prefix_spans, styled_split_left_continuation_prefix_spans,
            styled_split_left_prefix_spans, styled_split_right_continuation_prefix_spans,
            styled_split_right_prefix_spans,
        },
        text::expand_tabs,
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
        let vis_w = write_row_segment_with_width(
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
        let dedup_w = write_row_segment_with_width(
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
