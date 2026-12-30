//! Character-, word-, and line-granularity subline selection over diff rows,
//! with unified-mode side steering (auto-inference, `Ctrl`-click, `Tab` flip)
//! and pure clipboard-text extraction.

use std::time::{Duration, Instant};

use diffuse_core::{
    ModSide,
    merge::RunKind,
    parse::RowKind,
    wire::{MovSide, OutputRow},
};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    app::{AppState, geometry::vis::EXPAND_GUTTER_WIDTH},
    render::{dual_gutter_width, split_pane_widths, width::grapheme_width},
    types::{ProjectionMode, SelectionGranularity, SelectionSide, SublineSelection},
};

/// Maximum elapsed time between successive clicks at the same cell to count as
/// a double- or triple-click.
pub(crate) const MULTI_CLICK_TIMEOUT: Duration = Duration::from_millis(400);

/// Pending single-click code-area anchor awaiting drag movement before
/// promoting into an active [`SublineSelection`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PendingSublineAnchor {
    pub(crate) file_idx: usize,
    pub(crate) flat_idx: usize,
    pub(crate) vis_col: usize,
    pub(crate) grapheme_range: (usize, usize),
    pub(crate) side: SelectionSide,
    pub(crate) split_pane: Option<SelectionSide>,
}

/// Recent left-click timestamp, position, and click streak (`1..=3`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LastClick {
    pub(crate) at: Instant,
    pub(crate) row: usize,
    pub(crate) col: usize,
    pub(crate) count: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DiffCellArea {
    Gutter,
    Code {
        vis_col: usize,
        inferred_side: SelectionSide,
        split_pane: Option<SelectionSide>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DiffCellHit {
    file_idx: usize,
    flat_idx: usize,
    seg_vis_line: usize,
    area: DiffCellArea,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WordClass {
    Ident,
    Space,
    Punct,
}

#[inline]
fn classify_grapheme(g: &str) -> WordClass {
    if g.chars().all(char::is_whitespace) {
        WordClass::Space
    } else if g.chars().all(|c| c.is_alphanumeric() || c == '_') {
        WordClass::Ident
    } else {
        WordClass::Punct
    }
}

#[inline]
fn run_included_for_pane(
    mov_side: Option<MovSide>,
    mod_side: Option<ModSide>,
    tok_kind: RunKind,
) -> bool {
    match (mov_side, mod_side) {
        (Some(MovSide::Src), _) | (_, Some(ModSide::Del)) => !tok_kind.is_add_like(),
        (Some(MovSide::Tgt), _) | (_, Some(ModSide::Add)) => !tok_kind.is_del_like(),
        _ => true,
    }
}

#[inline]
fn run_included_for_side(kind: RunKind, side: SelectionSide) -> bool {
    match side {
        SelectionSide::Old => !kind.is_add_like(),
        SelectionSide::New => !kind.is_del_like(),
    }
}

#[inline]
fn row_included_for_side(r: &OutputRow, mod_side: Option<ModSide>, side: SelectionSide) -> bool {
    match side {
        SelectionSide::Old => {
            !matches!(r.kind, RowKind::Add)
                && r.mov_side != Some(MovSide::Tgt)
                && mod_side != Some(ModSide::Add)
        }
        SelectionSide::New => {
            !matches!(r.kind, RowKind::Del)
                && r.mov_side != Some(MovSide::Src)
                && mod_side != Some(ModSide::Del)
        }
    }
}

#[inline]
fn grapheme_advance(g: &str, col: usize) -> usize {
    if g == "\t" {
        4 - (col % 4)
    } else {
        grapheme_width(g)
    }
}

/// One rendered run segment in logical display order for a diff row.
struct RowRun<'a> {
    kind: RunKind,
    text: &'a str,
}

/// Walk the rendered runs of `r` with `mod_side` filtering.
fn collect_rendered_runs<'a>(
    r: &'a OutputRow,
    mod_side: Option<ModSide>,
    raw_diff: bool,
    word_diff: bool,
    fallback_text: &'a str,
) -> Vec<RowRun<'a>> {
    if raw_diff {
        let kind = match r.kind {
            RowKind::Del => RunKind::Del,
            RowKind::Add => RunKind::Add,
            _ => RunKind::Ctx,
        };
        return vec![RowRun {
            kind,
            text: fallback_text,
        }];
    }
    if !word_diff && r.kind == RowKind::Mod && mod_side.is_none() {
        return vec![RowRun {
            kind: RunKind::Ctx,
            text: fallback_text,
        }];
    }
    if r.runs.is_empty() {
        let kind = match r.kind {
            RowKind::Del => RunKind::Del,
            RowKind::Add => RunKind::Add,
            RowKind::Mov if r.mov_side == Some(MovSide::Src) => RunKind::MovedSrc,
            RowKind::Mov if r.mov_side == Some(MovSide::Tgt) => RunKind::MovedTgt,
            _ => RunKind::Ctx,
        };
        return vec![RowRun {
            kind,
            text: fallback_text,
        }];
    }
    r.runs
        .iter()
        .filter(|run| run_included_for_pane(r.mov_side, mod_side, run.kind))
        .map(|run| RowRun {
            kind: run.kind,
            text: run.text.as_str(),
        })
        .collect()
}

/// Return the fallback logical text string for `r` under `mod_side`.
fn row_fallback_text(r: &OutputRow, mod_side: Option<ModSide>) -> String {
    match mod_side {
        Some(ModSide::Del) => r.old_text(),
        Some(ModSide::Add) => r.new_text(),
        None => r.text(),
    }
}

/// Merge adjacent or overlapping half-open intervals.
fn merge_ranges(ranges: &mut Vec<(usize, usize)>) {
    if ranges.len() <= 1 {
        return;
    }
    ranges.sort_unstable();
    let mut write = 0usize;
    for read in 1..ranges.len() {
        if ranges[read].0 <= ranges[write].1 {
            ranges[write].1 = ranges[write].1.max(ranges[read].1);
        } else {
            write += 1;
            ranges[write] = ranges[read];
        }
    }
    ranges.truncate(write + 1);
}

impl AppState {
    /// Drain any text queued for clipboard copy by the live TUI event loop.
    pub fn take_pending_clipboard(&mut self) -> Option<String> {
        self.pending_clipboard.take()
    }

    /// Whether a subline mouse drag is currently active (button held down).
    #[inline]
    #[must_use]
    pub fn is_subline_dragging(&self) -> bool {
        self.subline_sel.is_some_and(|s| s.dragging)
    }

    /// Whether any selection (subline, anchor, or confirmed line selection)
    /// is currently active.
    #[inline]
    #[must_use]
    pub fn has_any_selection(&self) -> bool {
        self.subline_sel.is_some() || self.anchor.is_some() || self.confirmed_sel.is_some()
    }

    /// Compute the unified-mode prefix gutter width and text column width
    /// matching `viewport.rs` exactly.
    pub(crate) fn effective_unified_metrics(&self, content_width: usize) -> (usize, usize) {
        let eff_proj = self.effective_projection_mode();
        let is_old_active = self.is_old_line_gutter_active(content_width);
        let old_line_w = if eff_proj == ProjectionMode::Right || !is_old_active {
            0
        } else {
            self.old_line_num.width
        };
        let new_line_w = if eff_proj == ProjectionMode::Left {
            0
        } else {
            self.new_line_num.width
        };
        let pref_w = EXPAND_GUTTER_WIDTH + dual_gutter_width(old_line_w, new_line_w);
        let diff_gutter_w = self.gutter_width_for(content_width);
        let diff_text_cols = content_width.saturating_sub(diff_gutter_w).max(1);
        (pref_w, diff_text_cols)
    }

    /// Resolve the `mod_side` filter for rendering/inspecting `flat[flat_idx]`
    /// under an optional split pane (`Old` = left pane, `New` = right pane).
    fn effective_mod_side(
        &self,
        flat_idx: usize,
        pane_side: Option<SelectionSide>,
    ) -> Option<ModSide> {
        if self.is_side_by_side() {
            match pane_side {
                Some(SelectionSide::Old) => Some(ModSide::Del),
                Some(SelectionSide::New) => Some(ModSide::Add),
                None => None,
            }
        } else {
            self.flat.get(flat_idx).and_then(|item| item.mod_side())
        }
    }

    /// Infer the default selection side at `(flat_idx, vis_col)` for a plain
    /// left-click in non-split mode.
    fn infer_side_at(&self, flat_idx: usize, vis_col: usize) -> SelectionSide {
        let Some(item) = self.flat.get(flat_idx) else {
            return SelectionSide::New;
        };
        let Some(r) = self.row_of(item) else {
            return SelectionSide::New;
        };
        let mod_side = item.mod_side();
        if mod_side == Some(ModSide::Del)
            || matches!(r.kind, RowKind::Del)
            || r.mov_side == Some(MovSide::Src)
        {
            return SelectionSide::Old;
        }
        if mod_side == Some(ModSide::Add)
            || matches!(r.kind, RowKind::Add)
            || r.mov_side == Some(MovSide::Tgt)
        {
            return SelectionSide::New;
        }
        if !self.is_side_by_side() && !self.raw_diff {
            match self.effective_projection_mode() {
                ProjectionMode::Left => return SelectionSide::Old,
                ProjectionMode::Right => return SelectionSide::New,
                ProjectionMode::Unified => {}
            }
        }
        if r.kind == RowKind::Mod && self.word_diff && !self.raw_diff {
            let fallback = row_fallback_text(r, mod_side);
            let runs = collect_rendered_runs(r, mod_side, self.raw_diff, self.word_diff, &fallback);
            let mut col = 0usize;
            for run in runs {
                let start = col;
                for g in run.text.graphemes(true) {
                    col += grapheme_advance(g, col);
                }
                if vis_col >= start && vis_col < col {
                    return if run.kind.is_del_like() {
                        SelectionSide::Old
                    } else {
                        SelectionSide::New
                    };
                }
            }
        }
        SelectionSide::New
    }

    /// Hit-test a viewport coordinate `(row, col)` to a diff row and area
    /// (`Gutter` or `Code` with logical display column).
    fn hit_test_diff_cell(&mut self, row: usize, col: usize) -> Option<DiffCellHit> {
        let header_offset = self.last_viewport_start;
        let vh = self.viewport_height;
        let diff_x = self.last_diff_x;
        let cw = self.last_content_width;
        if self.flat.is_empty()
            || cw == 0
            || row < header_offset
            || row >= header_offset + vh
            || col < diff_x
            || col >= diff_x + cw
        {
            return None;
        }
        let local_col = col - diff_x;
        let row_in_viewport = row - header_offset;
        let geo = self.cached_geometry(cw);
        let target_vis = self.viewport_row_to_visual_from_layout(
            &geo.starts,
            &geo.seg_counts,
            geo.content_width,
            row_in_viewport,
        );
        if target_vis >= geo.total_vis_lines {
            return None;
        }
        let i = geo
            .starts
            .partition_point(|&s| s <= target_vis)
            .saturating_sub(1);
        let (&start, &count) = (geo.starts.get(i)?, geo.counts.get(i)?);
        if target_vis < start || target_vis >= start + count {
            return None;
        }
        let item = self.flat.get(i)?;
        if !item.is_diff_row() {
            return None;
        }
        let hunk_div = if !self.raw_diff {
            self.hunk_starts
                .iter()
                .find(|h| h.flat == i)
                .map(|hs| (hs.file, hs.hunk))
        } else {
            None
        };
        let div_lines = hunk_div.map_or(0, |(fi, hi)| self.hunk_div_seg_count(fi, hi, cw));
        let seg_count = geo.seg_counts.get(i).copied().unwrap_or(1);
        let rel_vis = target_vis - start;
        if rel_vis < div_lines || rel_vis >= div_lines + seg_count {
            return None;
        }
        let s_idx = rel_vis - div_lines;
        let file_idx = item.file_idx;
        let nav_max = geo
            .nav_counts
            .get(i)
            .copied()
            .unwrap_or(1)
            .saturating_sub(1);
        let seg_vis_line = rel_vis.min(nav_max);
        let col_offset_eff = if self.raw_diff { 0 } else { self.col_offset };

        if self.is_side_by_side() {
            let (left_w, right_w) = split_pane_widths(cw);
            let (left_pref_w, right_pref_w) = self.split_gutter_widths();
            if local_col < left_w {
                if local_col < left_pref_w {
                    return Some(DiffCellHit {
                        file_idx,
                        flat_idx: i,
                        seg_vis_line,
                        area: DiffCellArea::Gutter,
                    });
                }
                let text_cols = left_w.saturating_sub(left_pref_w).max(1);
                let vis_col = s_idx * text_cols + col_offset_eff + (local_col - left_pref_w);
                return Some(DiffCellHit {
                    file_idx,
                    flat_idx: i,
                    seg_vis_line,
                    area: DiffCellArea::Code {
                        vis_col,
                        inferred_side: SelectionSide::Old,
                        split_pane: Some(SelectionSide::Old),
                    },
                });
            }
            if local_col == left_w {
                return Some(DiffCellHit {
                    file_idx,
                    flat_idx: i,
                    seg_vis_line,
                    area: DiffCellArea::Gutter,
                });
            }
            let right_local = local_col - (left_w + 1);
            if right_w == 0 || right_local < right_pref_w {
                return Some(DiffCellHit {
                    file_idx,
                    flat_idx: i,
                    seg_vis_line,
                    area: DiffCellArea::Gutter,
                });
            }
            let text_cols = right_w.saturating_sub(right_pref_w).max(1);
            let vis_col = s_idx * text_cols + col_offset_eff + (right_local - right_pref_w);
            Some(DiffCellHit {
                file_idx,
                flat_idx: i,
                seg_vis_line,
                area: DiffCellArea::Code {
                    vis_col,
                    inferred_side: SelectionSide::New,
                    split_pane: Some(SelectionSide::New),
                },
            })
        } else {
            let (pref_w, diff_text_cols) = self.effective_unified_metrics(cw);
            if local_col < pref_w {
                Some(DiffCellHit {
                    file_idx,
                    flat_idx: i,
                    seg_vis_line,
                    area: DiffCellArea::Gutter,
                })
            } else {
                let vis_col = s_idx * diff_text_cols + col_offset_eff + (local_col - pref_w);
                let inferred_side = self.infer_side_at(i, vis_col);
                Some(DiffCellHit {
                    file_idx,
                    flat_idx: i,
                    seg_vis_line,
                    area: DiffCellArea::Code {
                        vis_col,
                        inferred_side,
                        split_pane: None,
                    },
                })
            }
        }
    }

    /// Map a pointer `(row, col)` during an active subline drag to
    /// `(flat_idx, vis_col)`, clamping cleanly to `file_idx`'s row range and
    /// code column edges so dragging across gutters or past line ends stays
    /// smooth.
    fn drag_target_at(
        &mut self,
        row: usize,
        col: usize,
        split_pane: Option<SelectionSide>,
        file_idx: usize,
    ) -> Option<(usize, usize)> {
        let header_offset = self.last_viewport_start;
        let vh = self.viewport_height;
        let diff_x = self.last_diff_x;
        let cw = self.last_content_width;
        if self.flat.is_empty() || cw == 0 || vh == 0 {
            return None;
        }
        let clamped_row = row.clamp(header_offset, header_offset + vh.saturating_sub(1));
        let row_in_viewport = clamped_row - header_offset;
        let geo = self.cached_geometry(cw);
        let target_vis = self.viewport_row_to_visual_from_layout(
            &geo.starts,
            &geo.seg_counts,
            geo.content_width,
            row_in_viewport,
        );
        let clamped_vis = target_vis.min(geo.total_vis_lines.saturating_sub(1));
        let mut i = geo
            .starts
            .partition_point(|&s| s <= clamped_vis)
            .saturating_sub(1);
        let fs = self.first_row_of_file(file_idx);
        let fe = self.last_row_of_file(file_idx);
        i = i.clamp(fs, fe);
        let start = geo.starts.get(i).copied().unwrap_or(0);
        let seg_count = geo.seg_counts.get(i).copied().unwrap_or(1);
        let hunk_div = if !self.raw_diff {
            self.hunk_starts
                .iter()
                .find(|h| h.flat == i)
                .map(|hs| (hs.file, hs.hunk))
        } else {
            None
        };
        let div_lines = hunk_div.map_or(0, |(fi, hi)| self.hunk_div_seg_count(fi, hi, cw));
        let rel_vis = clamped_vis.saturating_sub(start);
        let s_idx = rel_vis
            .saturating_sub(div_lines)
            .min(seg_count.saturating_sub(1));
        let col_offset_eff = if self.raw_diff { 0 } else { self.col_offset };

        let vis_col = if self.is_side_by_side() {
            let (left_w, right_w) = split_pane_widths(cw);
            let (left_pref_w, right_pref_w) = self.split_gutter_widths();
            match split_pane.unwrap_or(SelectionSide::New) {
                SelectionSide::Old => {
                    let code_start = diff_x + left_pref_w;
                    let code_end = diff_x + left_w;
                    let text_cols = left_w.saturating_sub(left_pref_w).max(1);
                    if col < code_start {
                        s_idx * text_cols + col_offset_eff
                    } else if col >= code_end {
                        usize::MAX
                    } else {
                        s_idx * text_cols + col_offset_eff + (col - code_start)
                    }
                }
                SelectionSide::New => {
                    let pane_start = diff_x + left_w + 1;
                    let code_start = pane_start + right_pref_w;
                    let code_end = pane_start + right_w;
                    let text_cols = right_w.saturating_sub(right_pref_w).max(1);
                    if col < code_start {
                        s_idx * text_cols + col_offset_eff
                    } else if col >= code_end {
                        usize::MAX
                    } else {
                        s_idx * text_cols + col_offset_eff + (col - code_start)
                    }
                }
            }
        } else {
            let (pref_w, diff_text_cols) = self.effective_unified_metrics(cw);
            let code_start = diff_x + pref_w;
            let code_end = diff_x + cw;
            if col < code_start {
                s_idx * diff_text_cols + col_offset_eff
            } else if col >= code_end {
                usize::MAX
            } else {
                s_idx * diff_text_cols + col_offset_eff + (col - code_start)
            }
        };

        Some((i, vis_col))
    }

    /// Half-open display-column range of the grapheme covering `vis_col` on
    /// `flat_idx`.
    fn grapheme_bounds_at(
        &self,
        flat_idx: usize,
        vis_col: usize,
        pane_side: Option<SelectionSide>,
    ) -> (usize, usize) {
        if vis_col == usize::MAX {
            return (usize::MAX, usize::MAX);
        }
        let Some(item) = self.flat.get(flat_idx) else {
            return (vis_col, vis_col.saturating_add(1));
        };
        let Some(r) = self.row_of(item) else {
            return (vis_col, vis_col.saturating_add(1));
        };
        let mod_side = self.effective_mod_side(flat_idx, pane_side);
        let fallback = row_fallback_text(r, mod_side);
        let runs = collect_rendered_runs(r, mod_side, self.raw_diff, self.word_diff, &fallback);
        let mut col = 0usize;
        for run in runs {
            for g in run.text.graphemes(true) {
                let gw = grapheme_advance(g, col);
                let end = col + gw;
                if vis_col >= col && vis_col < end {
                    return (col, end);
                }
                col = end;
            }
        }
        (vis_col, vis_col.saturating_add(1))
    }

    /// Half-open display-column range of the contiguous word class
    /// (identifier, whitespace, or punctuation) around `vis_col` across runs
    /// included in `side`.
    fn word_bounds_at(
        &self,
        flat_idx: usize,
        vis_col: usize,
        side: SelectionSide,
        pane_side: Option<SelectionSide>,
    ) -> (usize, usize) {
        if vis_col == usize::MAX {
            return (usize::MAX, usize::MAX);
        }
        let Some(item) = self.flat.get(flat_idx) else {
            return (vis_col, vis_col.saturating_add(1));
        };
        let Some(r) = self.row_of(item) else {
            return (vis_col, vis_col.saturating_add(1));
        };
        let mod_side = self.effective_mod_side(flat_idx, pane_side);
        if !row_included_for_side(r, mod_side, side) {
            return self.grapheme_bounds_at(flat_idx, vis_col, pane_side);
        }
        let fallback = row_fallback_text(r, mod_side);
        let runs = collect_rendered_runs(r, mod_side, self.raw_diff, self.word_diff, &fallback);

        let mut tokens: Vec<(usize, usize, WordClass)> = Vec::new();
        let mut col = 0usize;
        for run in runs {
            let included = run_included_for_side(run.kind, side);
            for g in run.text.graphemes(true) {
                let gw = grapheme_advance(g, col);
                let end = col + gw;
                if included && gw > 0 {
                    tokens.push((col, end, classify_grapheme(g)));
                }
                col = end;
            }
        }
        let Some(hit_idx) = tokens
            .iter()
            .position(|&(s, e, _)| vis_col >= s && vis_col < e)
        else {
            return (vis_col, vis_col.saturating_add(1));
        };
        let cls = tokens[hit_idx].2;
        let mut start = tokens[hit_idx].0;
        let mut end = tokens[hit_idx].1;
        for &(s, _, c) in tokens[..hit_idx].iter().rev() {
            if c == cls {
                start = s;
            } else {
                break;
            }
        }
        for &(_, e, c) in &tokens[hit_idx + 1..] {
            if c == cls {
                end = e;
            } else {
                break;
            }
        }
        (start, end)
    }

    /// Merged display-column `[start, end)` highlight intervals on `flat_idx`
    /// for the active subline selection, skipping runs belonging to the
    /// opposing diff side.
    pub(crate) fn subline_highlights_for_row(
        &self,
        flat_idx: usize,
        pane_side: Option<SelectionSide>,
    ) -> Vec<(usize, usize)> {
        let Some(sel) = self.subline_sel else {
            return Vec::new();
        };
        if self.is_side_by_side() && pane_side != Some(sel.side) {
            return Vec::new();
        }
        let Some((sel_s, sel_e)) = sel.col_range_for_row(flat_idx) else {
            return Vec::new();
        };
        let Some(item) = self.flat.get(flat_idx) else {
            return Vec::new();
        };
        if !item.is_diff_row() || item.file_idx != sel.file_idx {
            return Vec::new();
        }
        let Some(r) = self.row_of(item) else {
            return Vec::new();
        };
        let mod_side = self.effective_mod_side(flat_idx, pane_side);
        if !row_included_for_side(r, mod_side, sel.side) {
            return Vec::new();
        }

        let fallback = row_fallback_text(r, mod_side);
        let runs = collect_rendered_runs(r, mod_side, self.raw_diff, self.word_diff, &fallback);
        let mut out = Vec::new();
        let mut col = 0usize;
        for run in runs {
            let start = col;
            for g in run.text.graphemes(true) {
                col += grapheme_advance(g, col);
            }
            let end = col;
            if !run_included_for_side(run.kind, sel.side) {
                continue;
            }
            let cs = start.max(sel_s);
            let ce = end.min(sel_e);
            if cs < ce {
                out.push((cs, ce));
            }
        }
        merge_ranges(&mut out);
        out
    }

    /// Extract the selected text (preserving original characters including
    /// `\t`) from `sel`, joining included lines with `'\n'`.
    #[must_use]
    pub fn extract_subline_text(&self, sel: SublineSelection) -> String {
        let (lo, hi) = sel.normalized_row_range();
        let pane_side = self.is_side_by_side().then_some(sel.side);
        let mut lines: Vec<String> = Vec::new();
        for idx in lo..=hi {
            let Some(item) = self.flat.get(idx) else {
                continue;
            };
            if !item.is_diff_row() || item.file_idx != sel.file_idx {
                continue;
            }
            let Some((sel_s, sel_e)) = sel.col_range_for_row(idx) else {
                continue;
            };
            let Some(r) = self.row_of(item) else {
                continue;
            };
            let mod_side = self.effective_mod_side(idx, pane_side);
            if !row_included_for_side(r, mod_side, sel.side) {
                continue;
            }
            let fallback = row_fallback_text(r, mod_side);
            let runs = collect_rendered_runs(r, mod_side, self.raw_diff, self.word_diff, &fallback);
            let mut line = String::new();
            let mut col = 0usize;
            for run in runs {
                let included = run_included_for_side(run.kind, sel.side);
                for g in run.text.graphemes(true) {
                    let gw = grapheme_advance(g, col);
                    let end = col + gw;
                    if included && end > sel_s && col < sel_e {
                        line.push_str(g);
                    }
                    col = end;
                }
            }
            lines.push(line);
        }
        lines.join("\n")
    }

    /// Extract full lines for an active line-level selection (`anchor` or
    /// `confirmed_sel`). Selects `Old` when every selected diff row is
    /// old-side-only; otherwise selects `New`.
    #[must_use]
    pub fn extract_line_selection_text(&self) -> Option<(String, SelectionSide)> {
        let band = self.selection_band();
        let cur_fi = self.current_file_idx();
        let fs = self.first_row_of_file(cur_fi);
        let fe = self.last_row_of_file(cur_fi);
        let mut rows: Vec<(usize, &OutputRow, Option<ModSide>)> = Vec::new();
        for idx in fs..=fe {
            if !band.contains(self, idx) {
                continue;
            }
            let Some(item) = self.flat.get(idx) else {
                continue;
            };
            if !item.is_diff_row() {
                continue;
            }
            if let Some(r) = self.row_of(item) {
                rows.push((idx, r, item.mod_side()));
            }
        }
        if rows.is_empty() {
            return None;
        }
        let all_old_only = rows
            .iter()
            .all(|(_, r, mod_side)| !row_included_for_side(r, *mod_side, SelectionSide::New));
        let side = if all_old_only {
            SelectionSide::Old
        } else {
            SelectionSide::New
        };
        let mut lines = Vec::new();
        for (_, r, mod_side) in rows {
            if !row_included_for_side(r, mod_side, side) {
                continue;
            }
            lines.push(match side {
                SelectionSide::Old => r.old_text(),
                SelectionSide::New => r.new_text(),
            });
        }
        (!lines.is_empty()).then_some((lines.join("\n"), side))
    }

    /// Copy the active selection (subline or line-level fallback) into
    /// `pending_clipboard` and surface a confirmation status message.
    pub fn copy_selection_to_clipboard(&mut self) -> bool {
        let (text, side) = if let Some(sel) = self.subline_sel {
            (self.extract_subline_text(sel), sel.side)
        } else if let Some(pair) = self.extract_line_selection_text() {
            pair
        } else {
            return false;
        };
        if text.is_empty() {
            return false;
        }
        let line_count = text.lines().count();
        let msg = if line_count <= 1 && !text.contains('\n') {
            let n = text.chars().count();
            format!(
                "copied {n} char{} ({})",
                if n == 1 { "" } else { "s" },
                side.label()
            )
        } else {
            format!(
                "copied {line_count} line{} ({})",
                if line_count == 1 { "" } else { "s" },
                side.label()
            )
        };
        self.pending_clipboard = Some(text);
        self.set_status_message(msg, true);
        true
    }

    /// Handle a non-shift left click inside the diff viewport. Returns `true`
    /// when consumed by the code area (pending subline anchor or
    /// double/triple-click selection), or `false` to fall back to existing
    /// gutter/non-diff line selection.
    pub(crate) fn on_diff_code_click_at(
        &mut self,
        row: usize,
        col: usize,
        shift: bool,
        ctrl: bool,
        now: Instant,
    ) -> bool {
        if shift {
            return false;
        }
        let Some(hit) = self.hit_test_diff_cell(row, col) else {
            return false;
        };
        let DiffCellArea::Code {
            vis_col,
            inferred_side,
            split_pane,
        } = hit.area
        else {
            return false;
        };

        let count = match self.last_click {
            Some(prev)
                if prev.row == row
                    && prev.col == col
                    && now.saturating_duration_since(prev.at) <= MULTI_CLICK_TIMEOUT =>
            {
                (prev.count % 3) + 1
            }
            _ => 1,
        };
        self.last_click = Some(LastClick {
            at: now,
            row,
            col,
            count,
        });

        let side = if split_pane.is_some() {
            inferred_side
        } else if ctrl {
            SelectionSide::Old
        } else {
            inferred_side
        };

        self.clear_selection();
        self.row_idx = hit.flat_idx;
        self.vis_line = hit.seg_vis_line;
        self.sel_pivot = Some(hit.flat_idx);

        match count {
            2 => {
                let range = self.word_bounds_at(hit.flat_idx, vis_col, side, split_pane);
                self.anchor = Some(hit.flat_idx);
                self.subline_pivot = Some(PendingSublineAnchor {
                    file_idx: hit.file_idx,
                    flat_idx: hit.flat_idx,
                    vis_col,
                    grapheme_range: range,
                    side,
                    split_pane,
                });
                self.subline_sel = Some(SublineSelection {
                    file_idx: hit.file_idx,
                    anchor_flat: hit.flat_idx,
                    anchor_range: range,
                    head_flat: hit.flat_idx,
                    head_range: range,
                    side,
                    granularity: SelectionGranularity::Word,
                    dragging: true,
                });
            }
            3 => {
                self.anchor = Some(hit.flat_idx);
                self.subline_pivot = Some(PendingSublineAnchor {
                    file_idx: hit.file_idx,
                    flat_idx: hit.flat_idx,
                    vis_col,
                    grapheme_range: (0, usize::MAX),
                    side,
                    split_pane,
                });
                self.subline_sel = Some(SublineSelection {
                    file_idx: hit.file_idx,
                    anchor_flat: hit.flat_idx,
                    anchor_range: (0, usize::MAX),
                    head_flat: hit.flat_idx,
                    head_range: (0, usize::MAX),
                    side,
                    granularity: SelectionGranularity::Line,
                    dragging: true,
                });
            }
            _ => {
                let grapheme_range = self.grapheme_bounds_at(hit.flat_idx, vis_col, split_pane);
                let pending = PendingSublineAnchor {
                    file_idx: hit.file_idx,
                    flat_idx: hit.flat_idx,
                    vis_col,
                    grapheme_range,
                    side,
                    split_pane,
                };
                self.pending_subline_anchor = Some(pending);
                self.subline_pivot = Some(pending);
            }
        }
        true
    }

    /// Extend an active or pending subline drag to `(row, col)`. Returns
    /// `true` when handled as a subline drag, or `false` to fall back to
    /// gutter/whole-line drag.
    pub(crate) fn on_subline_drag(&mut self, row: usize, col: usize) -> bool {
        let split_pane = if let Some(sel) = self.subline_sel {
            self.is_side_by_side().then_some(sel.side)
        } else {
            self.pending_subline_anchor.and_then(|p| p.split_pane)
        };

        if let Some(pending) = self.pending_subline_anchor.take() {
            let Some((head_flat, head_col)) =
                self.drag_target_at(row, col, pending.split_pane, pending.file_idx)
            else {
                self.pending_subline_anchor = Some(pending);
                return false;
            };
            let head_range = self.grapheme_bounds_at(head_flat, head_col, pending.split_pane);
            self.anchor = Some(pending.flat_idx);
            self.confirmed_sel = None;
            self.shift_selecting = false;
            self.row_idx = head_flat;
            self.vis_line = 0;
            self.subline_sel = Some(SublineSelection {
                file_idx: pending.file_idx,
                anchor_flat: pending.flat_idx,
                anchor_range: pending.grapheme_range,
                head_flat,
                head_range,
                side: pending.side,
                granularity: SelectionGranularity::Char,
                dragging: true,
            });
            return true;
        }

        let Some(mut sel) = self.subline_sel.filter(|s| s.dragging) else {
            return false;
        };
        let Some((head_flat, head_col)) = self.drag_target_at(row, col, split_pane, sel.file_idx)
        else {
            return true;
        };
        sel.head_flat = head_flat;
        sel.head_range = match sel.granularity {
            SelectionGranularity::Char => self.grapheme_bounds_at(head_flat, head_col, split_pane),
            SelectionGranularity::Word => {
                self.word_bounds_at(head_flat, head_col, sel.side, split_pane)
            }
            SelectionGranularity::Line => (0, usize::MAX),
        };
        self.subline_sel = Some(sel);
        self.row_idx = head_flat;
        self.vis_line = 0;
        true
    }

    /// Finish an active subline drag on mouse-up: confirm line-level
    /// `confirmed_sel` for notes/staging coexistence and auto-copy to
    /// clipboard while keeping the visual highlight visible. Returns `true` if
    /// a subline drag was finalized.
    pub(crate) fn finish_subline_drag(&mut self) -> bool {
        self.pending_subline_anchor = None;
        let Some(mut sel) = self.subline_sel.filter(|s| s.dragging) else {
            return false;
        };
        sel.dragging = false;
        self.subline_sel = Some(sel);
        self.confirmed_sel = self.compute_selection();
        self.anchor = None;
        let _ = self.copy_selection_to_clipboard();
        true
    }

    /// Flip the active subline selection between `Old` and `New`. When already
    /// released (post-drag), immediately re-copies the flipped side.
    pub(crate) fn flip_subline_selection_side(&mut self) {
        let Some(mut sel) = self.subline_sel else {
            return;
        };
        sel.side = sel.side.flip();
        self.subline_sel = Some(sel);
        if !sel.dragging {
            let _ = self.copy_selection_to_clipboard();
        }
    }

    /// Extend an active subline selection — or start one from the last
    /// single-click `subline_pivot` — to `(row, col)`. Clicking above or left
    /// of the anchor flips the region automatically via
    /// [`SublineSelection::col_range_for_row`]. Returns `false` when no
    /// matching subline selection/pivot exists in the clicked file so callers
    /// can fall back to whole-line extension.
    pub(crate) fn extend_selection_to(&mut self, row: usize, col: usize, dragging: bool) -> bool {
        if let Some(mut sel) = self.subline_sel {
            if let Some(target) = self.hover_target_at(row, col)
                && self.flat.get(target.flat_idx).map(|f| f.file_idx) != Some(sel.file_idx)
            {
                return false;
            }
            let split_pane = self.is_side_by_side().then_some(sel.side);
            let Some((head_flat, head_col)) =
                self.drag_target_at(row, col, split_pane, sel.file_idx)
            else {
                return false;
            };
            sel.head_flat = head_flat;
            sel.head_range = match sel.granularity {
                SelectionGranularity::Char => {
                    self.grapheme_bounds_at(head_flat, head_col, split_pane)
                }
                SelectionGranularity::Word => {
                    self.word_bounds_at(head_flat, head_col, sel.side, split_pane)
                }
                SelectionGranularity::Line => (0, usize::MAX),
            };
            sel.dragging = dragging;
            self.subline_sel = Some(sel);
            self.row_idx = head_flat;
            self.vis_line = 0;
            if dragging {
                self.anchor = Some(sel.anchor_flat);
                self.confirmed_sel = None;
                self.shift_selecting = false;
            } else {
                self.anchor = Some(sel.anchor_flat);
                self.confirmed_sel = self.compute_selection();
                self.anchor = None;
                self.shift_selecting = false;
                let _ = self.copy_selection_to_clipboard();
            }
            return true;
        }

        let Some(pivot) = self.subline_pivot else {
            return false;
        };
        if let Some(target) = self.hover_target_at(row, col) {
            if self.flat.get(target.flat_idx).map(|f| f.file_idx) != Some(pivot.file_idx) {
                return false;
            }
        } else {
            return false;
        }
        let Some((head_flat, head_col)) =
            self.drag_target_at(row, col, pivot.split_pane, pivot.file_idx)
        else {
            return false;
        };
        let head_range = self.grapheme_bounds_at(head_flat, head_col, pivot.split_pane);
        self.pending_subline_anchor = None;
        let sel = SublineSelection {
            file_idx: pivot.file_idx,
            anchor_flat: pivot.flat_idx,
            anchor_range: pivot.grapheme_range,
            head_flat,
            head_range,
            side: pivot.side,
            granularity: SelectionGranularity::Char,
            dragging,
        };
        self.subline_sel = Some(sel);
        self.row_idx = head_flat;
        self.vis_line = 0;
        if dragging {
            self.anchor = Some(sel.anchor_flat);
            self.confirmed_sel = None;
            self.shift_selecting = false;
        } else {
            self.anchor = Some(sel.anchor_flat);
            self.confirmed_sel = self.compute_selection();
            self.anchor = None;
            self.shift_selecting = false;
            let _ = self.copy_selection_to_clipboard();
        }
        true
    }

    /// Continue a right-drag or `Shift+Drag` extension on an active subline
    /// selection or `subline_pivot`. Returns `false` so whole-line dragging
    /// can fall back cleanly.
    pub(crate) fn on_extend_drag(&mut self, row: usize, col: usize) -> bool {
        if self.subline_sel.is_some() || self.subline_pivot.is_some() {
            self.extend_selection_to(row, col, true)
        } else {
            false
        }
    }

    /// Cancel an active subline drag without copying to the clipboard.
    pub(crate) fn cancel_subline_drag(&mut self) {
        self.clear_selection();
    }
}

#[cfg(test)]
mod tests;
