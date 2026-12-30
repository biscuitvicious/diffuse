use diffuse_syntax::color::TokenColor;

use super::*;
use crate::{
    ansi::ColorExt,
    core::{
        merge::RunKind,
        parse::{GroupId, PeerGroup, RowKind},
        wire::{GroupGlyph, ModSide, MovSide, OutputRun},
    },
    span::StyledSpan,
    theme::{Cursor, DiffKind, DiffuseTheme},
};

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
    assert_eq!(mid_add[2].text, "~");
    assert_eq!(mid_add[2].fg, Some(mod_gutter.icon.color));
    assert_eq!(mid_add[3].text, "+");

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
    assert_eq!(bottom_add[2].text, "~");
    assert_eq!(bottom_add[2].fg, Some(mod_gutter.icon.color));
    assert_eq!(bottom_add[3].text, "+");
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
    assert_eq!(gutter_width(0), 3);
    assert_eq!(gutter_width(5), 8);
    assert_eq!(gutter_width(16), 19);
    assert_eq!(GUTTER_SPACES[0], "   ");
    assert_eq!(GUTTER_SPACES[5], "        ");
    assert_eq!(LINE_NUM_SPACES[0], "");
    assert_eq!(LINE_NUM_SPACES[5], "     ");
    assert_eq!(GROUP_BOX_PREFIXES[0], "│  ");
    assert_eq!(GROUP_BOX_PREFIXES[5], "│       ");
    assert_eq!(GROUP_BOX_BOTTOM_PREFIXES[0], "└  ");
    assert_eq!(GROUP_BOX_BOTTOM_PREFIXES[5], "└       ");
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
    assert_eq!(p_mod_del, "┌  8     ~-");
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
    assert_eq!(p_mod_add, "└      10~+");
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
    assert_eq!(p_mod_del_unboxed, "   8     ~-");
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
    assert_eq!(p_mod_add_unboxed, "       10~+");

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
    assert_eq!(s_mod_del[2].text, "     "); // 1 space + 4 blank_new
    assert_eq!(s_mod_del[3].text, "~");
    assert_eq!(s_mod_del[4].text, "-");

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
    assert_eq!(split_left_glyph(RowKind::Mod, None), "~-");
    assert_eq!(split_left_glyph(RowKind::Del, None), " -");
    assert_eq!(split_left_glyph(RowKind::Mov, Some(MovSide::Src)), "≈-");
    assert_eq!(split_left_glyph(RowKind::Mov, Some(MovSide::Tgt)), "  ");

    assert_eq!(split_right_glyph(RowKind::Ctx, None), "  ");
    assert_eq!(split_right_glyph(RowKind::Mod, None), "~+");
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
        "  42~-"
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
        "  105~+"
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
        "┌ 42~-"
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
        "┌ 105~+"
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
    assert_eq!(span_text(&s_l_mod), "  42~-");
    assert_eq!(s_l_mod[0].fg, Some(del_gutter.num.color));
    assert_eq!(s_l_mod[0].italic, del_gutter.num.italic);
    assert_eq!(s_l_mod[1].text, "~");
    assert_eq!(s_l_mod[1].fg, Some(mod_gutter.icon.color));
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
    assert_eq!(span_text(&s_r_mod), "  105~+");
    assert_eq!(s_r_mod[0].fg, Some(add_gutter.num.color));
    assert_eq!(s_r_mod[0].italic, add_gutter.num.italic);
    assert_eq!(s_r_mod[1].text, "~");
    assert_eq!(s_r_mod[1].fg, Some(mod_gutter.icon.color));
    assert_eq!(s_r_mod[2].text, "+");
    assert_eq!(s_r_mod[2].fg, Some(add_gutter.icon.color));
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
    assert_eq!(s_l_peer[2].text, "~");
    assert_eq!(s_l_peer[2].fg, Some(mod_gutter.icon.color));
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
    assert_eq!(s_r_peer_mod[2].text, "~");
    assert_eq!(s_r_peer_mod[2].fg, Some(mod_gutter.icon.color));
    assert_eq!(s_r_peer_mod[3].text, "+");
    assert_eq!(s_r_peer_mod[3].fg, Some(add_gutter.icon.color));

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

#[test]
fn test_expanded_mod_gutter_glyphs_plain_and_styled_all_widths() {
    let theme = DiffuseTheme::dark();
    let del_gutter = &theme.palette[Cursor::Rest][DiffKind::Del].gutter;
    let add_gutter = &theme.palette[Cursor::Rest][DiffKind::Add].gutter;
    let mod_gutter = &theme.palette[Cursor::Rest][DiffKind::Mod].gutter;

    // Plain single-width (old_line_width == 0)
    assert_eq!(
        prefix_of_with_mod_side_and_widths(
            RowKind::Mod,
            None,
            Some(ModSide::Del),
            None,
            None,
            Some(20),
            Some(10),
            &[],
            0,
            3,
        ),
        "  10~-"
    );
    assert_eq!(
        prefix_of_with_mod_side_and_widths(
            RowKind::Mod,
            None,
            Some(ModSide::Add),
            None,
            None,
            Some(20),
            Some(10),
            &[],
            0,
            3,
        ),
        "  20~+"
    );

    // Plain dual-width (old_line_width > 0)
    assert_eq!(
        prefix_of_with_mod_side_and_widths(
            RowKind::Mod,
            None,
            Some(ModSide::Del),
            None,
            None,
            Some(20),
            Some(10),
            &[],
            3,
            3,
        ),
        "  10    ~-"
    );
    assert_eq!(
        prefix_of_with_mod_side_and_widths(
            RowKind::Mod,
            None,
            Some(ModSide::Add),
            None,
            None,
            Some(20),
            Some(10),
            &[],
            3,
            3,
        ),
        "      20~+"
    );
    // Collapsed Mod keeps ` ~`; pure Del/Add keep ` -`/` +`.
    assert_eq!(
        prefix_of_with_mod_side_and_widths(
            RowKind::Mod,
            None,
            None,
            None,
            None,
            Some(20),
            Some(10),
            &[],
            0,
            3,
        ),
        "  20 ~"
    );
    assert_eq!(
        prefix_of_with_mod_side_and_widths(
            RowKind::Del,
            None,
            None,
            None,
            None,
            None,
            Some(10),
            &[],
            0,
            3,
        ),
        "  10 -"
    );
    assert_eq!(
        prefix_of_with_mod_side_and_widths(
            RowKind::Add,
            None,
            None,
            None,
            None,
            Some(20),
            None,
            &[],
            0,
            3,
        ),
        "  20 +"
    );

    // Zero line-number width (unified & split, grouped & ungrouped)
    let u0_del = styled_prefix_spans_with_widths(
        RowKind::Mod,
        None,
        Some(ModSide::Del),
        None,
        None,
        Some(20),
        Some(10),
        &[],
        false,
        None,
        &theme,
        0,
        0,
    );
    assert_eq!(span_text(&u0_del), " ~-");
    assert_eq!(u0_del[1].fg, Some(mod_gutter.icon.color));
    assert_eq!(u0_del[2].fg, Some(del_gutter.icon.color));

    let u0_add = styled_prefix_spans_with_widths(
        RowKind::Mod,
        None,
        Some(ModSide::Add),
        Some(GroupGlyph::Bottom),
        None,
        Some(20),
        Some(10),
        &[],
        false,
        None,
        &theme,
        0,
        0,
    );
    assert_eq!(span_text(&u0_add), "└~+");
    assert_eq!(u0_add[1].fg, Some(mod_gutter.icon.color));
    assert_eq!(u0_add[2].fg, Some(add_gutter.icon.color));

    let s0_del =
        styled_split_left_prefix_spans(RowKind::Mod, None, None, Some(10), false, None, &theme, 0);
    assert_eq!(span_text(&s0_del), " ~-");
    let s0_add =
        styled_split_right_prefix_spans(RowKind::Mod, None, None, Some(20), false, None, &theme, 0);
    assert_eq!(span_text(&s0_add), " ~+");

    // Dual-width styled (grouped & ungrouped)
    let d_del = styled_prefix_spans_with_widths(
        RowKind::Mod,
        None,
        Some(ModSide::Del),
        Some(GroupGlyph::Top),
        None,
        Some(20),
        Some(10),
        &[],
        false,
        None,
        &theme,
        3,
        3,
    );
    assert_eq!(span_text(&d_del), "┌ 10    ~-");
    let d_add = styled_prefix_spans_with_widths(
        RowKind::Mod,
        None,
        Some(ModSide::Add),
        None,
        None,
        Some(20),
        Some(10),
        &[],
        false,
        None,
        &theme,
        3,
        3,
    );
    assert_eq!(span_text(&d_add), "      20~+");
}
