//! One-directional context expansion (above or below hunks).

use std::mem;

use crate::{
    app::{AppState, anchor::DividerFallback},
    core::{
        parse::RowKind,
        wire::{OutputFile, OutputRow},
    },
    types::ProjectionMode,
};

/// Build a single context `OutputRow` for the given line coordinates under
/// `mode`. In `Left`/`Right` projection modes only the surviving side's line
/// number and source content are read.
pub(super) fn build_context_row(
    f: &OutputFile,
    mode: ProjectionMode,
    old_line: Option<u32>,
    new_line: Option<u32>,
) -> OutputRow {
    let text = match mode {
        ProjectionMode::Left => old_line
            .and_then(|n| f.old_content.get((n.saturating_sub(1)) as usize))
            .cloned()
            .unwrap_or_default(),
        ProjectionMode::Right => new_line
            .and_then(|n| f.new_content.get((n.saturating_sub(1)) as usize))
            .cloned()
            .unwrap_or_default(),
        ProjectionMode::Unified => new_line
            .and_then(|n| f.new_content.get((n.saturating_sub(1)) as usize))
            .cloned()
            .or_else(|| {
                old_line
                    .and_then(|n| f.old_content.get((n.saturating_sub(1)) as usize))
                    .cloned()
            })
            .unwrap_or_default(),
    };
    let line_for_runs = match mode {
        ProjectionMode::Left => old_line.unwrap_or(1),
        ProjectionMode::Right | ProjectionMode::Unified => new_line.or(old_line).unwrap_or(1),
    };
    let runs = AppState::get_line_runs(f, line_for_runs, &text);
    OutputRow {
        kind: RowKind::Ctx,
        mov_side: None,
        new_line: (mode != ProjectionMode::Left).then_some(new_line).flatten(),
        old_line: (mode != ProjectionMode::Right)
            .then_some(old_line)
            .flatten(),
        runs,
        wholesale: false,
        group: None,
    }
}

/// Inclusive gap size between two hunk boundaries for the active projection.
pub(super) fn range_len(start: u32, end: u32) -> usize {
    if end >= start {
        (end - start + 1) as usize
    } else {
        0
    }
}

pub(super) struct GapBounds {
    pub(super) old_start: u32,
    pub(super) old_end: u32,
    pub(super) new_start: u32,
    pub(super) new_end: u32,
}

impl GapBounds {
    pub(super) fn between(
        h1: &crate::core::wire::OutputHunk,
        h2: &crate::core::wire::OutputHunk,
    ) -> Self {
        Self {
            old_start: h1.old_start.saturating_add(h1.old_count.saturating_sub(1)) + 1,
            old_end: h2.old_start.saturating_sub(1),
            new_start: h1.new_start.saturating_add(h1.new_count.saturating_sub(1)) + 1,
            new_end: h2.new_start.saturating_sub(1),
        }
    }

    pub(super) fn count(&self, mode: ProjectionMode) -> usize {
        match mode {
            ProjectionMode::Left => range_len(self.old_start, self.old_end),
            ProjectionMode::Right => range_len(self.new_start, self.new_end),
            ProjectionMode::Unified => {
                let old_gap = range_len(self.old_start, self.old_end);
                if old_gap > 0 {
                    old_gap
                } else {
                    range_len(self.new_start, self.new_end)
                }
            }
        }
    }
}

/// Row offset of the start of `hunks[hi]` inside `f.rows`.
fn hunk_row_offset(f: &OutputFile, hi: usize) -> usize {
    f.hunks[..hi].iter().map(|h| h.rows.len()).sum()
}

/// Splice newly inserted context rows into `f.rows` when flat rows are
/// materialized; when `f.rows` is empty (e.g. wire/JSONL input loaded with
/// `FlatRowsMode::Never`), leave it empty so readers continue to use `f.hunks`.
fn splice_into_file_rows(f: &mut OutputFile, insert_at: usize, new_rows: &[OutputRow]) {
    if f.rows.is_empty() {
        return;
    }
    debug_assert_eq!(
        f.rows.len(),
        f.hunks.iter().map(|h| h.rows.len()).sum::<usize>()
    );
    f.rows
        .splice(insert_at..insert_at, new_rows.iter().cloned());
}

/// Merge `hunks[next_hi]` into `hunks[prev_hi]` with `bridge_rows` between
/// them, updating hunk line-span counts and splicing only the new bridge rows
/// into `f.rows`.
fn merge_hunks(
    f: &mut OutputFile,
    prev_hi: usize,
    next_hi: usize,
    bridge_rows: Vec<OutputRow>,
    mode: ProjectionMode,
) {
    let insert_at = hunk_row_offset(f, prev_hi) + f.hunks[prev_hi].rows.len();
    splice_into_file_rows(f, insert_at, &bridge_rows);
    let h2 = f.hunks.remove(next_hi);
    f.hunks[prev_hi].rows.extend(bridge_rows);
    f.hunks[prev_hi].rows.extend(h2.rows);
    if mode != ProjectionMode::Right {
        f.hunks[prev_hi].old_count =
            (h2.old_start + h2.old_count).saturating_sub(f.hunks[prev_hi].old_start);
    }
    if mode != ProjectionMode::Left {
        f.hunks[prev_hi].new_count =
            (h2.new_start + h2.new_count).saturating_sub(f.hunks[prev_hi].new_start);
    }
}

impl AppState {
    /// Expand context lines above hunk `hi` in `file[fi]` by
    /// `self.expand_lines`.
    pub fn expand_hunk_above(&mut self, fi: usize, hi: usize) -> bool {
        let anchors = self.capture_divider_anchor(fi, hi);
        let expanded = self.expand_hunk_above_mutate(fi, hi);
        if expanded {
            self.restore_divider_pivot(anchors, fi, hi, DividerFallback::AboveRow);
        }
        expanded
    }

    /// Mutate-only core of [`Self::expand_hunk_above`]: no viewport capture or
    /// restore.
    fn expand_hunk_above_mutate(&mut self, fi: usize, hi: usize) -> bool {
        self.cancel_gap_expand();
        let mode = self.effective_projection_mode();
        let step = self.expand_lines.max(1);
        let Some(f) = self.active_output_mut().files.get_mut(fi) else {
            return false;
        };
        if hi >= f.hunks.len() {
            return false;
        }

        if hi == 0 {
            let h0 = &f.hunks[0];
            let min_start = match mode {
                ProjectionMode::Left => h0.old_start,
                ProjectionMode::Right => h0.new_start,
                ProjectionMode::Unified => h0.new_start.min(h0.old_start),
            };
            if min_start <= 1 {
                return false;
            }
            let down_count = ((min_start - 1) as usize).min(step);
            let old_start_line = (h0.old_start.saturating_sub(down_count as u32)).max(1);
            let new_start_line = (h0.new_start.saturating_sub(down_count as u32)).max(1);

            let down_rows: Vec<OutputRow> = (0..down_count)
                .map(|k| {
                    let old_num =
                        (mode != ProjectionMode::Right).then_some(old_start_line + k as u32);
                    let new_num =
                        (mode != ProjectionMode::Left).then_some(new_start_line + k as u32);
                    build_context_row(f, mode, old_num, new_num)
                })
                .collect();

            let mut new_h0_rows = down_rows;
            splice_into_file_rows(f, 0, &new_h0_rows);
            new_h0_rows.extend(mem::take(&mut f.hunks[0].rows));
            f.hunks[0].rows = new_h0_rows;
            if mode != ProjectionMode::Right {
                f.hunks[0].old_start -= down_count as u32;
                f.hunks[0].old_count += down_count as u32;
            }
            if mode != ProjectionMode::Left {
                f.hunks[0].new_start -= down_count as u32;
                f.hunks[0].new_count += down_count as u32;
            }
            if fi < self.hunk_meta.len() && !self.hunk_meta[fi].is_empty() {
                self.hunk_meta[fi][0].above += down_count;
            }
            return true;
        }

        let prev_hi = hi - 1;
        let next_hi = hi;
        let gap = GapBounds::between(&f.hunks[prev_hi], &f.hunks[next_hi]);
        let gap_count = gap.count(mode);
        if gap_count == 0 {
            return false;
        }
        let down_count = gap_count.min(step);
        let remaining_gap = gap_count - down_count;

        let down_rows: Vec<OutputRow> = (0..down_count)
            .map(|k| {
                let old_num = (mode != ProjectionMode::Right)
                    .then(|| (gap.old_end - down_count as u32 + 1) + k as u32);
                let new_num = (mode != ProjectionMode::Left)
                    .then(|| (gap.new_end - down_count as u32 + 1) + k as u32);
                build_context_row(f, mode, old_num, new_num)
            })
            .collect();

        if remaining_gap == 0 {
            merge_hunks(f, prev_hi, next_hi, down_rows, mode);
            if fi < self.hunk_meta.len() && next_hi < self.hunk_meta[fi].len() {
                let h2_meta = self.hunk_meta[fi].remove(next_hi);
                if prev_hi < self.hunk_meta[fi].len() {
                    self.hunk_meta[fi][prev_hi].below = h2_meta.below;
                }
            }
        } else {
            let insert_at = hunk_row_offset(f, next_hi);
            splice_into_file_rows(f, insert_at, &down_rows);
            let mut new_h2_rows = down_rows;
            new_h2_rows.extend(mem::take(&mut f.hunks[next_hi].rows));
            f.hunks[next_hi].rows = new_h2_rows;
            if mode != ProjectionMode::Right {
                f.hunks[next_hi].old_start -= down_count as u32;
                f.hunks[next_hi].old_count += down_count as u32;
            }
            if mode != ProjectionMode::Left {
                f.hunks[next_hi].new_start -= down_count as u32;
                f.hunks[next_hi].new_count += down_count as u32;
            }
            if fi < self.hunk_meta.len() && next_hi < self.hunk_meta[fi].len() {
                self.hunk_meta[fi][next_hi].above += down_count;
            }
        }
        self.recalculate_line_num_width();
        true
    }

    /// Expand context lines below hunk `hi` in `file[fi]` by
    /// `self.expand_lines`.
    pub fn expand_hunk_below(&mut self, fi: usize, hi: usize) -> bool {
        let anchors = self.capture_divider_anchor(fi, hi + 1);
        let expanded = self.expand_hunk_below_mutate(fi, hi);
        if expanded {
            self.restore_divider_pivot(anchors, fi, hi + 1, DividerFallback::BelowRow);
        }
        expanded
    }

    /// Mutate-only core of [`Self::expand_hunk_below`]: no viewport capture or
    /// restore.
    fn expand_hunk_below_mutate(&mut self, fi: usize, hi: usize) -> bool {
        self.cancel_gap_expand();
        let mode = self.effective_projection_mode();
        let step = self.expand_lines.max(1);
        let Some(f) = self.active_output_mut().files.get_mut(fi) else {
            return false;
        };
        if hi >= f.hunks.len() {
            return false;
        }

        if hi + 1 == f.hunks.len() {
            let h1 = &f.hunks[hi];
            let missing_bounds = match mode {
                ProjectionMode::Left => f.old_line_count == 0,
                ProjectionMode::Right => f.new_line_count == 0,
                ProjectionMode::Unified => f.new_line_count == 0 || f.old_line_count == 0,
            };
            if missing_bounds {
                return false;
            }
            let last_new = h1
                .rows
                .iter()
                .rev()
                .find_map(|r| r.new_line)
                .unwrap_or_else(|| {
                    if h1.new_count > 0 {
                        h1.new_start.saturating_add(h1.new_count).saturating_sub(1)
                    } else {
                        h1.new_start
                    }
                });
            let last_old = h1
                .rows
                .iter()
                .rev()
                .find_map(|r| r.old_line)
                .unwrap_or_else(|| {
                    if h1.old_count > 0 {
                        h1.old_start.saturating_add(h1.old_count).saturating_sub(1)
                    } else {
                        h1.old_start
                    }
                });
            let new_gap = (f.new_line_count as u32).saturating_sub(last_new) as usize;
            let old_gap = (f.old_line_count as u32).saturating_sub(last_old) as usize;
            let gap_count = match mode {
                ProjectionMode::Left => old_gap,
                ProjectionMode::Right => new_gap,
                ProjectionMode::Unified => new_gap.min(old_gap),
            };
            if gap_count == 0 {
                return false;
            }
            let up_count = gap_count.min(step);
            let up_rows: Vec<OutputRow> = (0..up_count)
                .map(|k| {
                    let old_num =
                        (mode != ProjectionMode::Right).then_some(last_old + 1 + k as u32);
                    let new_num = (mode != ProjectionMode::Left).then_some(last_new + 1 + k as u32);
                    build_context_row(f, mode, old_num, new_num)
                })
                .collect();

            if !f.rows.is_empty() {
                f.rows.extend(up_rows.iter().cloned());
            }
            f.hunks[hi].rows.extend(up_rows);
            if mode != ProjectionMode::Right {
                f.hunks[hi].old_count += up_count as u32;
            }
            if mode != ProjectionMode::Left {
                f.hunks[hi].new_count += up_count as u32;
            }
            if fi < self.hunk_meta.len() && hi < self.hunk_meta[fi].len() {
                self.hunk_meta[fi][hi].below += up_count;
            }
        } else {
            let prev_hi = hi;
            let next_hi = hi + 1;
            let gap = GapBounds::between(&f.hunks[prev_hi], &f.hunks[next_hi]);
            let gap_count = gap.count(mode);
            if gap_count == 0 {
                return false;
            }
            let up_count = gap_count.min(step);
            let remaining_gap = gap_count - up_count;

            let up_rows: Vec<OutputRow> = (0..up_count)
                .map(|k| {
                    let old_num =
                        (mode != ProjectionMode::Right).then_some(gap.old_start + k as u32);
                    let new_num =
                        (mode != ProjectionMode::Left).then_some(gap.new_start + k as u32);
                    build_context_row(f, mode, old_num, new_num)
                })
                .collect();

            if remaining_gap == 0 {
                merge_hunks(f, prev_hi, next_hi, up_rows, mode);
                if fi < self.hunk_meta.len() && next_hi < self.hunk_meta[fi].len() {
                    let h2_meta = self.hunk_meta[fi].remove(next_hi);
                    if prev_hi < self.hunk_meta[fi].len() {
                        self.hunk_meta[fi][prev_hi].below = h2_meta.below;
                    }
                }
            } else {
                let insert_at = hunk_row_offset(f, prev_hi) + f.hunks[prev_hi].rows.len();
                splice_into_file_rows(f, insert_at, &up_rows);
                f.hunks[prev_hi].rows.extend(up_rows);
                if mode != ProjectionMode::Right {
                    f.hunks[prev_hi].old_count += up_count as u32;
                }
                if mode != ProjectionMode::Left {
                    f.hunks[prev_hi].new_count += up_count as u32;
                }
                if fi < self.hunk_meta.len() && prev_hi < self.hunk_meta[fi].len() {
                    self.hunk_meta[fi][prev_hi].below += up_count;
                }
            }
        }

        self.recalculate_line_num_width();
        true
    }
}
