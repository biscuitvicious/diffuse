//! Single diff row line formatting and original source row rendering.

use crate::{
    ansi::SGR_RESET,
    core::{
        GroupGlyph, ModSide,
        merge::RunKind,
        parse::RowKind,
        wire::{OutputRow, OutputRun},
    },
    row::{
        continuation_prefix_plain_with_group_glyph_and_width,
        continuation_prefix_spans_with_group_glyph_and_width, display_text, expand_tabs,
        gutter_width, prefix_of_with_mod_side_and_width, render_side_by_side_row_segment,
        side_by_side_row_seg_count, split_pane_layout, styled_prefix_spans_with_width,
        styled_split_left_continuation_prefix_spans_with_group_glyph,
        styled_split_left_prefix_spans_with_group_glyph,
        styled_split_right_continuation_prefix_spans_with_group_glyph,
        styled_split_right_prefix_spans_with_group_glyph, write_row_segment_with_width,
    },
    span::StyledSpan,
    theme::DiffuseTheme,
    width::{display_width, is_printable_ascii},
};

/// Compute the visual width of a row's display text without allocating a joined
/// `String` on the printable-ASCII fast path.
#[inline]
fn display_text_visual_width(
    text: &str,
    is_peer_row: bool,
    kind: RowKind,
    mod_side: Option<ModSide>,
    runs: &[OutputRun],
) -> usize {
    if mod_side.is_some() {
        if is_printable_ascii(text) {
            return text.len();
        }
        let exp = expand_tabs(text, 4);
        return display_width(&exp);
    }
    let use_merged = (kind == RowKind::Mod
        || kind == RowKind::Mov
        || (kind == RowKind::Add && is_peer_row)
        || (kind == RowKind::Ctx && runs.iter().any(|r| r.kind != RunKind::Ctx)))
        && !runs.is_empty();
    if use_merged {
        let mut total = 0usize;
        let mut all_ascii = true;
        for r in runs {
            if is_printable_ascii(&r.text) {
                total += r.text.len();
            } else {
                all_ascii = false;
                break;
            }
        }
        if all_ascii {
            return total;
        }
    } else if is_printable_ascii(text) {
        return text.len();
    }
    let disp = display_text(text, is_peer_row, kind, runs, 0, true);
    let exp = expand_tabs(&disp, 4);
    display_width(&exp)
}

#[inline]
fn push_spaces(out: &mut String, mut count: usize) {
    const SPACES: &str = "                                                                ";
    while count > 0 {
        let chunk = count.min(SPACES.len());
        out.push_str(&SPACES[..chunk]);
        count -= chunk;
    }
}

fn make_prefix(
    r: &OutputRow,
    mod_side: Option<ModSide>,
    group_glyph: Option<GroupGlyph>,
    styled_prefixes: bool,
    theme: &DiffuseTheme,
    line_num_width: usize,
) -> Vec<StyledSpan> {
    if styled_prefixes {
        styled_prefix_spans_with_width(
            r.kind,
            r.mov_side,
            mod_side,
            group_glyph,
            r.group,
            r.new_line,
            r.old_line,
            &r.runs,
            false,
            None,
            theme,
            line_num_width,
        )
    } else {
        let plain = prefix_of_with_mod_side_and_width(
            r.kind,
            r.mov_side,
            mod_side,
            group_glyph,
            r.group,
            r.new_line,
            r.old_line,
            &r.runs,
            line_num_width,
        );
        vec![StyledSpan::plain(format!("{plain} "))]
    }
}

fn make_cont_prefix(
    group_glyph: Option<GroupGlyph>,
    styled_prefixes: bool,
    theme: &DiffuseTheme,
    line_num_width: usize,
) -> Vec<StyledSpan> {
    if styled_prefixes {
        continuation_prefix_spans_with_group_glyph_and_width(
            group_glyph,
            theme,
            None,
            line_num_width,
        )
    } else {
        vec![StyledSpan::plain(
            continuation_prefix_plain_with_group_glyph_and_width(group_glyph, line_num_width),
        )]
    }
}

/// Render one diff row (gutter prefix, run coloring, wrapping, padding)
/// exactly as `render_file_diff` does, appending complete lines to `out`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_row_line(
    out: &mut String,
    r: &OutputRow,
    theme: &DiffuseTheme,
    width: usize,
    styled_prefixes: bool,
    mod_side: Option<ModSide>,
    group_glyph: Option<GroupGlyph>,
    line_num_width: usize,
    dedup_bg: bool,
) {
    let text = match mod_side {
        Some(ModSide::Del) => r.old_text(),
        Some(ModSide::Add) => r.new_text(),
        None => r.text(),
    };

    if width == 0 {
        let pfx = make_prefix(
            r,
            mod_side,
            group_glyph,
            styled_prefixes,
            theme,
            line_num_width,
        );
        let _ = write_row_segment_with_width(
            out,
            &text,
            r.is_peer(),
            r.kind,
            r.mov_side,
            mod_side,
            &r.runs,
            0,
            usize::MAX,
            &pfx,
            false,
            false,
            false,
            0,
            true,
            true,
            theme,
            dedup_bg,
        );
        out.push_str(SGR_RESET);
        out.push('\n');
        return;
    }

    let gutter_w = gutter_width(line_num_width);
    let text_cols = width.saturating_sub(gutter_w).max(1);
    let len = display_text_visual_width(&text, r.is_peer(), r.kind, mod_side, &r.runs);
    let seg_count = if len == 0 { 1 } else { len.div_ceil(text_cols) };

    if seg_count == 1 {
        let pfx = make_prefix(
            r,
            mod_side,
            group_glyph,
            styled_prefixes,
            theme,
            line_num_width,
        );
        let vis_w = write_row_segment_with_width(
            out,
            &text,
            r.is_peer(),
            r.kind,
            r.mov_side,
            mod_side,
            &r.runs,
            0,
            usize::MAX,
            &pfx,
            false,
            false,
            false,
            0,
            true,
            true,
            theme,
            dedup_bg,
        )
        .unwrap_or(0);
        if vis_w < width {
            push_spaces(out, width - vis_w);
        }
        out.push_str(SGR_RESET);
        out.push('\n');
        return;
    }

    let first_glyph = GroupGlyph::for_wrapped_segment(group_glyph, 0, seg_count);
    let mid_glyph = GroupGlyph::for_wrapped_segment(group_glyph, 1, seg_count.max(3));
    let last_glyph = GroupGlyph::for_wrapped_segment(group_glyph, seg_count - 1, seg_count);

    let pfx = make_prefix(
        r,
        mod_side,
        first_glyph,
        styled_prefixes,
        theme,
        line_num_width,
    );
    let cont_mid_pfx = make_cont_prefix(mid_glyph, styled_prefixes, theme, line_num_width);
    let cont_bottom_pfx = if last_glyph == mid_glyph {
        cont_mid_pfx.clone()
    } else {
        make_cont_prefix(last_glyph, styled_prefixes, theme, line_num_width)
    };

    for s_idx in 0..seg_count {
        let (seg_pfx, is_cont) = if s_idx == 0 {
            (&pfx, false)
        } else if s_idx + 1 == seg_count {
            (&cont_bottom_pfx, true)
        } else {
            (&cont_mid_pfx, true)
        };
        let seg_start = s_idx * text_cols;
        let seg_end = seg_start + text_cols;
        let vis_w = write_row_segment_with_width(
            out,
            &text,
            r.is_peer(),
            r.kind,
            r.mov_side,
            mod_side,
            &r.runs,
            seg_start,
            seg_end,
            seg_pfx,
            is_cont,
            false,
            false,
            0,
            true,
            true,
            theme,
            dedup_bg,
        )
        .unwrap_or(0);
        if vis_w < width {
            push_spaces(out, width - vis_w);
        }
        out.push_str(SGR_RESET);
        out.push('\n');
    }
}

/// Render one diff row in side-by-side (split dual-pane) layout, appending
/// complete lines to `out`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_side_by_side_row_line(
    out: &mut String,
    r: &OutputRow,
    group_glyph: Option<GroupGlyph>,
    theme: &DiffuseTheme,
    width: usize,
    styled_prefixes: bool,
    old_line_num_width: usize,
    new_line_num_width: usize,
) {
    let layout = split_pane_layout(width, old_line_num_width, new_line_num_width);
    if layout.left_w == 0 && layout.right_w == 0 {
        return;
    }

    let seg_count = side_by_side_row_seg_count(r, layout.left_cols, layout.right_cols, 0);

    let strip_if_plain = |spans: &mut Vec<StyledSpan>| {
        if !styled_prefixes {
            for s in spans {
                *s = StyledSpan::plain(std::mem::take(&mut s.text));
            }
        }
    };

    for s_idx in 0..seg_count {
        let seg_glyph = GroupGlyph::for_wrapped_segment(group_glyph, s_idx, seg_count);
        let mut lp = if s_idx == 0 {
            styled_split_left_prefix_spans_with_group_glyph(
                r.kind,
                r.mov_side,
                r.group,
                seg_glyph,
                r.old_line,
                false,
                None,
                theme,
                old_line_num_width,
            )
        } else {
            styled_split_left_continuation_prefix_spans_with_group_glyph(
                seg_glyph,
                theme,
                None,
                old_line_num_width,
            )
        };
        let mut rp = if s_idx == 0 {
            styled_split_right_prefix_spans_with_group_glyph(
                r.kind,
                r.mov_side,
                r.group,
                seg_glyph,
                r.new_line,
                false,
                None,
                theme,
                new_line_num_width,
            )
        } else {
            styled_split_right_continuation_prefix_spans_with_group_glyph(
                seg_glyph,
                theme,
                None,
                new_line_num_width,
            )
        };
        strip_if_plain(&mut lp);
        strip_if_plain(&mut rp);

        let line = render_side_by_side_row_segment(
            r,
            s_idx,
            layout.left_w,
            layout.right_w,
            &lp,
            &rp,
            false,
            false,
            0,
            true,
            true,
            theme,
        );
        out.push_str(&line);
        out.push_str(SGR_RESET);
        out.push('\n');
    }
}

/// Render original source rows with the standard diff row coloring for
/// their kind and language-derived token runs — the presentation used for
/// note `original_source_rows` snapshots.
pub fn render_source_rows(
    rows: &[OutputRow],
    theme: &DiffuseTheme,
    width: usize,
    styled_prefixes: bool,
) -> Vec<String> {
    let mut out = String::with_capacity(rows.len() * 128);
    for (i, r) in rows.iter().enumerate() {
        let group_glyph = GroupGlyph::for_slice_row(rows, i);
        render_row_line(
            &mut out,
            r,
            theme,
            width,
            styled_prefixes,
            None,
            group_glyph,
            crate::row::DEFAULT_PAGER_LINE_NUM_WIDTH,
            false,
        );
    }
    out.trim_end_matches('\n')
        .split('\n')
        .map(str::to_string)
        .collect()
}
