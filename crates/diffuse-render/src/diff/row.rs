//! Single diff row line formatting and original source row rendering.

use std::borrow::Cow;

use crate::{
    ansi::SGR_RESET,
    core::{
        GroupGlyph, ModSide,
        merge::RunKind,
        parse::RowKind,
        wire::{MovSide, OutputRow},
    },
    row::{
        continuation_prefix_plain_with_group_glyph_and_width,
        continuation_prefix_spans_with_group_glyph_and_width, display_text, expand_tabs,
        gutter_width, is_plain_old_side, prefix_of_with_mod_side_and_width,
        render_side_by_side_row_segment, run_included_for_segment, side_by_side_row_seg_count,
        split_pane_layout, styled_prefix_spans_with_width,
        styled_split_left_continuation_prefix_spans_with_group_glyph,
        styled_split_left_prefix_spans_with_group_glyph,
        styled_split_right_continuation_prefix_spans_with_group_glyph,
        styled_split_right_prefix_spans_with_group_glyph, write_row_segment_with_width,
    },
    span::StyledSpan,
    theme::DiffuseTheme,
    width::{display_width, is_printable_ascii},
};

/// Project row text for `mod_side` without allocating when 0 or 1 runs match.
#[inline]
fn row_text_cow(r: &OutputRow, mod_side: Option<ModSide>) -> Cow<'_, str> {
    let old_side = match mod_side {
        Some(ModSide::Del) => true,
        Some(ModSide::Add) => false,
        None => {
            r.kind == RowKind::Del || (r.kind == RowKind::Mov && r.mov_side == Some(MovSide::Src))
        }
    };
    let mut first: Option<&str> = None;
    let mut multi = false;
    for run in &r.runs {
        let keep = if old_side {
            !run.kind.is_add_like()
        } else {
            !run.kind.is_del_like()
        };
        if !keep || run.text.is_empty() {
            continue;
        }
        if first.is_none() {
            first = Some(run.text.as_str());
        } else {
            multi = true;
            break;
        }
    }
    if !multi {
        return Cow::Borrowed(first.unwrap_or(""));
    }
    if old_side {
        Cow::Owned(r.old_text())
    } else {
        Cow::Owned(r.new_text())
    }
}

/// Compute the visual width of a row's display text directly over
/// `&[OutputRun]` without allocating a joined `String` on the printable-ASCII
/// fast path.
#[inline]
fn runs_display_visual_width(r: &OutputRow, mod_side: Option<ModSide>) -> usize {
    let runs = &r.runs;
    let use_merged = mod_side.is_none()
        && (r.kind == RowKind::Mod
            || r.kind == RowKind::Mov
            || (r.kind == RowKind::Add && r.is_peer())
            || (r.kind == RowKind::Ctx && runs.iter().any(|tok| tok.kind != RunKind::Ctx)))
        && !runs.is_empty();

    if use_merged {
        let mut total = 0usize;
        let mut all_ascii = true;
        for tok in runs {
            if is_printable_ascii(&tok.text) {
                total += tok.text.len();
            } else {
                all_ascii = false;
                break;
            }
        }
        if all_ascii {
            return total;
        }
    } else {
        let old_side = match mod_side {
            Some(ModSide::Del) => true,
            Some(ModSide::Add) => false,
            None => {
                r.kind == RowKind::Del
                    || (r.kind == RowKind::Mov && r.mov_side == Some(MovSide::Src))
            }
        };
        let mut total = 0usize;
        let mut all_ascii = true;
        for tok in runs {
            let keep = if old_side {
                !tok.kind.is_add_like()
            } else {
                !tok.kind.is_del_like()
            };
            if !keep {
                continue;
            }
            if is_printable_ascii(&tok.text) {
                total += tok.text.len();
            } else {
                all_ascii = false;
                break;
            }
        }
        if all_ascii {
            return total;
        }
    }

    let text = row_text_cow(r, mod_side);
    if mod_side.is_some() {
        let exp = expand_tabs(&text, 4);
        return display_width(&exp);
    }
    let disp = display_text(&text, r.is_peer(), r.kind, runs, 0, true);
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

/// Selects which coordinate side a single-gutter row prefix displays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GutterSide {
    /// Unified default: prefer `new_line`, falling back to `old_line` on
    /// deletions and pure-deletion hunks.
    #[default]
    Auto,
    /// Left projection: display `old_line` on every row (including `Mod` and
    /// `Ctx`).
    Left,
    /// Right projection: display `new_line` on every row.
    Right,
}

fn make_prefix(
    r: &OutputRow,
    mod_side: Option<ModSide>,
    group_glyph: Option<GroupGlyph>,
    styled_prefixes: bool,
    theme: &DiffuseTheme,
    line_num_width: usize,
    gutter_side: GutterSide,
) -> Vec<StyledSpan> {
    let (new_line, old_line) = match gutter_side {
        GutterSide::Auto => (r.new_line, r.old_line),
        GutterSide::Left => (r.old_line, r.old_line),
        GutterSide::Right => (r.new_line, None),
    };
    if styled_prefixes {
        styled_prefix_spans_with_width(
            r.kind,
            r.mov_side,
            mod_side,
            group_glyph,
            r.group,
            new_line,
            old_line,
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
            new_line,
            old_line,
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
    gutter_side: GutterSide,
) {
    let needs_text = is_plain_old_side(r.kind, r.mov_side, mod_side, &r.runs)
        || r.runs.is_empty()
        || !r
            .runs
            .iter()
            .any(|tok| run_included_for_segment(r.mov_side, mod_side, tok.kind));
    let text = if needs_text {
        row_text_cow(r, mod_side)
    } else {
        Cow::Borrowed("")
    };

    if width == 0 {
        let pfx = make_prefix(
            r,
            mod_side,
            group_glyph,
            styled_prefixes,
            theme,
            line_num_width,
            gutter_side,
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
    let len = runs_display_visual_width(r, mod_side);
    let seg_count = if len == 0 { 1 } else { len.div_ceil(text_cols) };

    if seg_count == 1 {
        let pfx = make_prefix(
            r,
            mod_side,
            group_glyph,
            styled_prefixes,
            theme,
            line_num_width,
            gutter_side,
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
        gutter_side,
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
            GutterSide::Auto,
        );
    }
    out.trim_end_matches('\n')
        .split('\n')
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::wire::OutputRun;

    fn make_row(kind: RowKind, mov_side: Option<MovSide>, runs: Vec<OutputRun>) -> OutputRow {
        OutputRow {
            kind,
            mov_side,
            new_line: Some(1),
            old_line: Some(1),
            runs,
            wholesale: false,
            group: None,
        }
    }

    #[test]
    fn test_row_text_cow_borrows_empty_and_single_run() {
        let empty = make_row(RowKind::Ctx, None, vec![]);
        assert!(matches!(row_text_cow(&empty, None), Cow::Borrowed("")));

        let single_del = make_row(
            RowKind::Del,
            None,
            vec![OutputRun::new(RunKind::Del, "removed")],
        );
        assert!(matches!(
            row_text_cow(&single_del, None),
            Cow::Borrowed("removed")
        ));

        let multi_mod = make_row(
            RowKind::Mod,
            None,
            vec![
                OutputRun::new(RunKind::Ctx, "let "),
                OutputRun::new(RunKind::Del, "old"),
                OutputRun::new(RunKind::Add, "new"),
            ],
        );
        assert!(matches!(
            row_text_cow(&multi_mod, Some(ModSide::Del)),
            Cow::Owned(ref s) if s == "let old"
        ));
        assert!(matches!(
            row_text_cow(&multi_mod, Some(ModSide::Add)),
            Cow::Owned(ref s) if s == "let new"
        ));
    }

    #[test]
    fn test_runs_display_visual_width_ascii_tabs_and_wide_unicode() {
        let ascii_mod = make_row(
            RowKind::Mod,
            None,
            vec![
                OutputRun::new(RunKind::Ctx, "a"),
                OutputRun::new(RunKind::Del, "bb"),
                OutputRun::new(RunKind::Add, "ccc"),
            ],
        );
        assert_eq!(runs_display_visual_width(&ascii_mod, None), 6);
        assert_eq!(runs_display_visual_width(&ascii_mod, Some(ModSide::Del)), 3);
        assert_eq!(runs_display_visual_width(&ascii_mod, Some(ModSide::Add)), 4);

        let tabbed = make_row(
            RowKind::Ctx,
            None,
            vec![OutputRun::new(RunKind::Ctx, "\tx")],
        );
        assert_eq!(runs_display_visual_width(&tabbed, None), 5);

        let wide_mod = make_row(
            RowKind::Mod,
            None,
            vec![
                OutputRun::new(RunKind::Del, "漢"),
                OutputRun::new(RunKind::Add, "✅"),
            ],
        );
        assert_eq!(runs_display_visual_width(&wide_mod, None), 4);
        assert_eq!(runs_display_visual_width(&wide_mod, Some(ModSide::Del)), 2);
        assert_eq!(runs_display_visual_width(&wide_mod, Some(ModSide::Add)), 2);
    }

    #[test]
    fn test_render_source_rows_mirrors_grid_rendering() {
        use crate::{DiffuseTheme, ansi::strip_ansi};

        yansi::enable();
        let theme = DiffuseTheme::dark();
        let rows = vec![
            OutputRow {
                kind: RowKind::Ctx,
                mov_side: None,
                old_line: Some(10),
                new_line: Some(10),
                runs: vec![OutputRun::new(RunKind::Ctx, "unchanged line".to_string())],
                wholesale: false,
                group: None,
            },
            OutputRow {
                kind: RowKind::Add,
                mov_side: None,
                old_line: None,
                new_line: Some(11),
                runs: vec![OutputRun::new(RunKind::Add, "added line".to_string())],
                wholesale: false,
                group: None,
            },
        ];

        // Styled prefixes: gutter line numbers and row tints match the diff
        // grid.
        let styled = render_source_rows(&rows, &theme, 0, true);
        assert_eq!(styled.len(), 2, "one rendered line per row");
        let plain_ctx = strip_ansi(&styled[0]);
        assert!(
            plain_ctx.starts_with("    10  "),
            "ctx gutter: {plain_ctx:?}"
        );
        assert!(plain_ctx.contains("unchanged line"));
        let plain_add = strip_ansi(&styled[1]);
        assert!(
            plain_add.starts_with("    11 +"),
            "add row renders its number and sign: {plain_add:?}"
        );
        assert!(plain_add.contains("added line"));
        assert!(styled[1].starts_with("\x1b["), "styled prefixes carry ANSI");

        // Plain prefixes: bare sign gutters.
        let plain = render_source_rows(&rows, &theme, 0, false);
        let plain0 = strip_ansi(&plain[0]);
        assert!(
            plain0.starts_with("    10 "),
            "plain ctx gutter: {plain0:?}"
        );
    }
}
