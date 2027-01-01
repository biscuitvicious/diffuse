//! Context reset, slicing, and divider hit testing.

use std::{
    mem,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Instant,
};

use crate::{
    app::{
        AppState, SettleGate, SettleTick,
        context::expand::{GapBounds, build_context_row},
    },
    core::{
        DEFAULT_CONTEXT_LINES,
        parse::RowKind,
        pipeline::context_line_runs_with_state,
        wire::{OutputFile, OutputHunk, OutputRow, OutputRun},
    },
    types::{FlatRowKind, HunkMeta, ProjectionMode},
};

/// Number of context lines highlighted between lightweight `Progress`
/// heartbeats inside a single large file so the status-bar dot continues
/// blinking.
const GAP_PROGRESS_LINE_STRIDE: usize = 1_024;
/// Number of context lines highlighted between cancellation flag checks.
const GAP_CANCEL_CHECK_STRIDE: usize = 256;

struct GapLineSpec {
    old_num: Option<u32>,
    new_num: Option<u32>,
    text: String,
    precomputed_runs: Option<Vec<OutputRun>>,
    block_comment_state: diffuse_syntax::profile::BlockCommentState,
}

struct FileGapJob {
    path: PathBuf,
    mode: ProjectionMode,
    ext: String,
    gaps: Vec<Vec<GapLineSpec>>,
}

pub(crate) struct FileGapResult {
    path: PathBuf,
    mode: ProjectionMode,
    gaps: Vec<Vec<OutputRow>>,
}

pub(crate) enum GapExpandMsg {
    Progress,
    FileDone(FileGapResult),
}

/// Active background `ExpandAllHidden` job gated by [`SettleGate`] so fast
/// expansions settle in one atomic paint without flashing the status indicator.
pub(crate) struct GapExpandState {
    mode: ProjectionMode,
    cancel: Arc<AtomicBool>,
    rx: mpsc::Receiver<GapExpandMsg>,
    gate: SettleGate,
    remaining: usize,
    buffered: Vec<FileGapResult>,
}

#[cfg(test)]
impl GapExpandState {
    pub(crate) fn test_new(
        mode: ProjectionMode,
        cancel: Arc<AtomicBool>,
        rx: mpsc::Receiver<GapExpandMsg>,
        started_at: Instant,
        remaining: usize,
    ) -> Self {
        Self {
            mode,
            cancel,
            rx,
            gate: SettleGate::start(started_at),
            remaining,
            buffered: Vec::new(),
        }
    }
}

/// Precomputed merged hunk bounds and gap coordinates for one file.
struct FileGapBounds {
    merged_old_start: u32,
    merged_old_count: u32,
    merged_new_start: u32,
    merged_new_count: u32,
    last_old: u32,
    last_new: u32,
    lead_count: usize,
    inter_gaps: Vec<(u32, u32, usize)>,
    trail_count: usize,
}

fn compute_file_gap_bounds(f: &OutputFile, mode: ProjectionMode) -> Option<FileGapBounds> {
    if !f.is_loaded() || f.hunks.is_empty() {
        return None;
    }
    let h0 = &f.hunks[0];
    let min_start = match mode {
        ProjectionMode::Left => h0.old_start,
        ProjectionMode::Right => h0.new_start,
        ProjectionMode::Unified => h0.new_start.min(h0.old_start),
    };
    let lead_count = min_start.saturating_sub(1) as usize;
    let (last_old, last_new, trail_count) = trailing_gap(f, mode);
    if f.hunks.len() == 1 && lead_count == 0 && trail_count == 0 {
        return None;
    }

    let h_last = f.hunks.last().expect("non-empty hunks");
    let merged_old_start = if mode != ProjectionMode::Right {
        h0.old_start.saturating_sub(lead_count as u32).max(1)
    } else {
        h0.old_start
    };
    let merged_new_start = if mode != ProjectionMode::Left {
        h0.new_start.saturating_sub(lead_count as u32).max(1)
    } else {
        h0.new_start
    };
    let merged_old_count = if mode != ProjectionMode::Right {
        h_last
            .old_start
            .saturating_add(h_last.old_count)
            .saturating_sub(merged_old_start)
            .saturating_add(trail_count as u32)
    } else {
        h_last.old_count
    };
    let merged_new_count = if mode != ProjectionMode::Left {
        h_last
            .new_start
            .saturating_add(h_last.new_count)
            .saturating_sub(merged_new_start)
            .saturating_add(trail_count as u32)
    } else {
        h_last.new_count
    };
    let inter_gaps: Vec<(u32, u32, usize)> = f
        .hunks
        .windows(2)
        .map(|w| {
            let gap = GapBounds::between(&w[0], &w[1]);
            (gap.old_start, gap.new_start, gap.count(mode))
        })
        .collect();

    Some(FileGapBounds {
        merged_old_start,
        merged_old_count,
        merged_new_start,
        merged_new_count,
        last_old,
        last_new,
        lead_count,
        inter_gaps,
        trail_count,
    })
}

fn gap_line_spec(
    f: &OutputFile,
    mode: ProjectionMode,
    old_line: Option<u32>,
    new_line: Option<u32>,
    block_states: &[diffuse_syntax::profile::BlockCommentState],
) -> GapLineSpec {
    let text = match mode {
        ProjectionMode::Left => old_line
            .and_then(|n| f.old_content.get(n.saturating_sub(1) as usize))
            .cloned()
            .unwrap_or_default(),
        ProjectionMode::Right => new_line
            .and_then(|n| f.new_content.get(n.saturating_sub(1) as usize))
            .cloned()
            .unwrap_or_default(),
        ProjectionMode::Unified => new_line
            .and_then(|n| f.new_content.get(n.saturating_sub(1) as usize))
            .cloned()
            .or_else(|| {
                old_line
                    .and_then(|n| f.old_content.get(n.saturating_sub(1) as usize))
                    .cloned()
            })
            .unwrap_or_default(),
    };
    let line_for_runs = match mode {
        ProjectionMode::Left => old_line.unwrap_or(1),
        ProjectionMode::Right | ProjectionMode::Unified => new_line.or(old_line).unwrap_or(1),
    };
    let precomputed_runs = f
        .content_runs
        .get(line_for_runs.saturating_sub(1) as usize)
        .filter(|runs| !runs.is_empty())
        .cloned();
    let block_comment_state = block_states
        .get(line_for_runs.saturating_sub(1) as usize)
        .copied()
        .unwrap_or_default();
    GapLineSpec {
        old_num: (mode != ProjectionMode::Right)
            .then_some(old_line)
            .flatten(),
        new_num: (mode != ProjectionMode::Left).then_some(new_line).flatten(),
        text,
        precomputed_runs,
        block_comment_state,
    }
}

fn build_file_gap_job(
    f: &OutputFile,
    src: &OutputFile,
    mode: ProjectionMode,
) -> Option<FileGapJob> {
    let bounds = compute_file_gap_bounds(f, mode)?;
    let ext = diffuse_syntax::registry::lang_ext_for_path(&f.path)
        .unwrap_or("")
        .to_string();
    let block_states = diffuse_syntax::registry::lang_profile(&ext)
        .filter(|p| p.has_multiline_lex_state())
        .map(|p| match mode {
            ProjectionMode::Left => p.compute_block_comment_states(&src.old_content),
            ProjectionMode::Right | ProjectionMode::Unified => {
                p.compute_block_comment_states(&src.new_content)
            }
        })
        .unwrap_or_default();
    let mut gaps = Vec::with_capacity(bounds.inter_gaps.len() + 2);

    let mut lead = Vec::with_capacity(bounds.lead_count);
    for k in 0..bounds.lead_count {
        let old_num = (mode != ProjectionMode::Right).then_some(bounds.merged_old_start + k as u32);
        let new_num = (mode != ProjectionMode::Left).then_some(bounds.merged_new_start + k as u32);
        lead.push(gap_line_spec(src, mode, old_num, new_num, &block_states));
    }
    gaps.push(lead);

    for &(old_start, new_start, gap_count) in &bounds.inter_gaps {
        let mut inter = Vec::with_capacity(gap_count);
        for k in 0..gap_count {
            let old_num = (mode != ProjectionMode::Right).then_some(old_start + k as u32);
            let new_num = (mode != ProjectionMode::Left).then_some(new_start + k as u32);
            inter.push(gap_line_spec(src, mode, old_num, new_num, &block_states));
        }
        gaps.push(inter);
    }

    let mut trail = Vec::with_capacity(bounds.trail_count);
    for k in 0..bounds.trail_count {
        let old_num = (mode != ProjectionMode::Right).then_some(bounds.last_old + 1 + k as u32);
        let new_num = (mode != ProjectionMode::Left).then_some(bounds.last_new + 1 + k as u32);
        trail.push(gap_line_spec(src, mode, old_num, new_num, &block_states));
    }
    gaps.push(trail);

    Some(FileGapJob {
        path: f.path.clone(),
        mode,
        ext,
        gaps,
    })
}

fn merge_file_with_gap_rows(
    f: &mut OutputFile,
    bounds: &FileGapBounds,
    mut gap_rows: Vec<Vec<OutputRow>>,
) -> bool {
    if gap_rows.len() != f.hunks.len() + 1 {
        return false;
    }
    let existing_rows: usize = f.hunks.iter().map(|h| h.rows.len()).sum();
    let new_rows: usize = gap_rows.iter().map(Vec::len).sum();
    let mut merged_rows = Vec::with_capacity(existing_rows + new_rows);

    let mut gap_iter = gap_rows.drain(..);
    if let Some(lead) = gap_iter.next() {
        merged_rows.extend(lead);
    }
    let old_hunks = mem::take(&mut f.hunks);
    for h in old_hunks {
        merged_rows.extend(h.rows);
        if let Some(gap) = gap_iter.next() {
            merged_rows.extend(gap);
        }
    }

    f.hunks = vec![OutputHunk {
        old_start: bounds.merged_old_start,
        old_count: bounds.merged_old_count,
        new_start: bounds.merged_new_start,
        new_count: bounds.merged_new_count,
        rows: merged_rows,
    }];
    true
}

fn run_gap_expand_worker(
    jobs: Vec<FileGapJob>,
    cancel: Arc<AtomicBool>,
    tx: mpsc::Sender<GapExpandMsg>,
) {
    let mut lines_since_progress = 0usize;
    let mut lines_since_cancel_check = 0usize;
    for job in jobs {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let mut rendered_gaps = Vec::with_capacity(job.gaps.len());
        for gap in job.gaps {
            let mut rows = Vec::with_capacity(gap.len());
            for line in gap {
                lines_since_cancel_check += 1;
                if lines_since_cancel_check >= GAP_CANCEL_CHECK_STRIDE {
                    lines_since_cancel_check = 0;
                    if cancel.load(Ordering::Relaxed) {
                        return;
                    }
                }
                let runs = match line.precomputed_runs {
                    Some(runs) => runs,
                    None => {
                        let line_num = line.new_num.or(line.old_num).unwrap_or(1);
                        context_line_runs_with_state(
                            &line.text,
                            Some(line_num),
                            &job.ext,
                            line.block_comment_state,
                        )
                    }
                };
                rows.push(OutputRow {
                    kind: RowKind::Ctx,
                    mov_side: None,
                    new_line: line.new_num,
                    old_line: line.old_num,
                    runs,
                    wholesale: false,
                    group: None,
                });
                lines_since_progress += 1;
                if lines_since_progress >= GAP_PROGRESS_LINE_STRIDE {
                    lines_since_progress = 0;
                    if tx.send(GapExpandMsg::Progress).is_err() {
                        return;
                    }
                }
            }
            rendered_gaps.push(rows);
        }
        if tx
            .send(GapExpandMsg::FileDone(FileGapResult {
                path: job.path,
                mode: job.mode,
                gaps: rendered_gaps,
            }))
            .is_err()
        {
            return;
        }
    }
}

/// Trailing gap size after the final hunk in `f` for `mode`, paired with the
/// starting old/new line numbers of the trailing region.
fn trailing_gap(f: &OutputFile, mode: ProjectionMode) -> (u32, u32, usize) {
    let Some(last) = f.hunks.last() else {
        return (0, 0, 0);
    };
    let missing_bounds = match mode {
        ProjectionMode::Left => f.old_line_count == 0,
        ProjectionMode::Right => f.new_line_count == 0,
        ProjectionMode::Unified => f.new_line_count == 0 || f.old_line_count == 0,
    };
    if missing_bounds {
        return (0, 0, 0);
    }
    let last_new = last
        .rows
        .iter()
        .rev()
        .find_map(|r| r.new_line)
        .unwrap_or_else(|| {
            if last.new_count > 0 {
                last.new_start
                    .saturating_add(last.new_count)
                    .saturating_sub(1)
            } else {
                last.new_start
            }
        });
    let last_old = last
        .rows
        .iter()
        .rev()
        .find_map(|r| r.old_line)
        .unwrap_or_else(|| {
            if last.old_count > 0 {
                last.old_start
                    .saturating_add(last.old_count)
                    .saturating_sub(1)
            } else {
                last.old_start
            }
        });
    let new_gap = (f.new_line_count as u32).saturating_sub(last_new) as usize;
    let old_gap = (f.old_line_count as u32).saturating_sub(last_old) as usize;
    let count = match mode {
        ProjectionMode::Left => old_gap,
        ProjectionMode::Right => new_gap,
        ProjectionMode::Unified => new_gap.min(old_gap),
    };
    (last_old, last_new, count)
}

/// Expand every hidden leading, inter-hunk, and trailing context gap in `f` in
/// a single linear pass, merging all hunks into one without intermediate clones
/// of existing rows. Returns `false` if `f` already has no hidden context.
fn expand_file_all_hidden(
    f: &mut OutputFile,
    source: Option<&OutputFile>,
    mode: ProjectionMode,
) -> bool {
    let Some(bounds) = compute_file_gap_bounds(f, mode) else {
        return false;
    };
    let mut gap_rows = Vec::with_capacity(bounds.inter_gaps.len() + 2);
    let src = source.unwrap_or(f);

    // 1. Leading context gap above hunk 0.
    let mut lead = Vec::with_capacity(bounds.lead_count);
    for k in 0..bounds.lead_count {
        let old_num = (mode != ProjectionMode::Right).then_some(bounds.merged_old_start + k as u32);
        let new_num = (mode != ProjectionMode::Left).then_some(bounds.merged_new_start + k as u32);
        lead.push(build_context_row(src, mode, old_num, new_num));
    }
    gap_rows.push(lead);

    // 2. Inter-hunk gaps.
    for &(old_start, new_start, gap_count) in &bounds.inter_gaps {
        let mut inter = Vec::with_capacity(gap_count);
        for k in 0..gap_count {
            let old_num = (mode != ProjectionMode::Right).then_some(old_start + k as u32);
            let new_num = (mode != ProjectionMode::Left).then_some(new_start + k as u32);
            inter.push(build_context_row(src, mode, old_num, new_num));
        }
        gap_rows.push(inter);
    }

    // 3. Trailing context gap below the final hunk.
    let mut trail = Vec::with_capacity(bounds.trail_count);
    for k in 0..bounds.trail_count {
        let old_num = (mode != ProjectionMode::Right).then_some(bounds.last_old + 1 + k as u32);
        let new_num = (mode != ProjectionMode::Left).then_some(bounds.last_new + 1 + k as u32);
        trail.push(build_context_row(src, mode, old_num, new_num));
    }
    gap_rows.push(trail);

    merge_file_with_gap_rows(f, &bounds, gap_rows)
}

impl AppState {
    fn cursor_screen_y(&mut self) -> isize {
        let cursor_vis = self.cached_cursor_visual_line();
        (cursor_vis as isize) - (self.scroll as isize)
    }

    fn rebuild_after_context_change(&mut self, cursor_screen_y: isize, recompute_line_nums: bool) {
        let (flat, hunk_starts) = self.build_current_flat();
        self.flat = flat;
        self.bump_content();
        self.hunk_starts = hunk_starts;
        if recompute_line_nums {
            self.recalculate_line_num_width();
        }
        self.retain_cursor_visual_position(cursor_screen_y);
    }

    /// Whether a background `ExpandAllHidden` job is still running.
    #[inline]
    pub fn has_pending_gap_expand(&self) -> bool {
        self.gap_expand.is_some()
    }

    /// Whether the `expanding hunk gaps...` status indicator should be shown
    /// (true only after [`super::SETTLE_GRACE_DELAY`] has elapsed).
    #[inline]
    pub fn is_expanding_gaps_visible(&self) -> bool {
        self.gap_expand
            .as_ref()
            .is_some_and(|st| st.gate.is_surfaced())
    }

    /// Cancel any in-flight background `ExpandAllHidden` worker.
    pub(crate) fn cancel_gap_expand(&mut self) {
        if let Some(st) = self.gap_expand.take() {
            st.cancel.store(true, Ordering::Relaxed);
        }
    }

    fn apply_gap_expand_results(&mut self, results: Vec<FileGapResult>) -> bool {
        if results.is_empty() {
            return false;
        }
        let cursor_screen_y = self.cursor_screen_y();
        let active_mode = self.effective_projection_mode();
        let mut any_changed = false;
        for res in results {
            if res.mode != active_mode {
                continue;
            }
            let Some(fi) = self
                .active_output()
                .files
                .iter()
                .position(|f| f.path == res.path)
            else {
                continue;
            };
            let changed = {
                let f = &mut self.active_output_mut().files[fi];
                match compute_file_gap_bounds(f, active_mode) {
                    Some(bounds) => merge_file_with_gap_rows(f, &bounds, res.gaps),
                    None => false,
                }
            };
            if changed {
                any_changed = true;
                if fi < self.hunk_meta.len() {
                    let (above, below) =
                        Self::count_output_hunk_ctx(&self.active_output().files[fi].hunks[0]);
                    self.hunk_meta[fi] = vec![HunkMeta {
                        above: above as usize,
                        below: below as usize,
                    }];
                }
            }
        }
        if any_changed {
            self.rebuild_after_context_change(cursor_screen_y, true);
        }
        any_changed
    }

    fn spawn_expand_all_hidden(&mut self, now: Instant) {
        self.cancel_gap_expand();
        let mode = self.effective_projection_mode();
        let jobs: Vec<FileGapJob> = self
            .active_output()
            .files
            .iter()
            .filter_map(|f| {
                let src = if mode == ProjectionMode::Unified {
                    f
                } else {
                    self.base_output
                        .files
                        .iter()
                        .find(|bf| bf.path == f.path)
                        .unwrap_or(f)
                };
                build_file_gap_job(f, src, mode)
            })
            .collect();
        if jobs.is_empty() {
            return;
        }
        let remaining = jobs.len();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        self.gap_expand = Some(GapExpandState {
            mode,
            cancel,
            rx,
            gate: SettleGate::start(now),
            remaining,
            buffered: Vec::new(),
        });
        std::thread::spawn(move || run_gap_expand_worker(jobs, worker_cancel, tx));
    }

    /// Poll any in-flight background `ExpandAllHidden` worker, surfacing
    /// `expanding hunk gaps...` only after [`super::SETTLE_GRACE_DELAY`] and
    /// flushing completed files on [`super::CALM_RENDER_CADENCE`].
    pub fn poll_gap_expand(&mut self) -> bool {
        self.poll_gap_expand_at(Instant::now())
    }

    /// Deterministic timestamped variant of [`Self::poll_gap_expand`].
    pub fn poll_gap_expand_at(&mut self, now: Instant) -> bool {
        let active_mode = self.effective_projection_mode();
        let (saw_activity, finished, tick, mode_mismatch) = {
            let Some(st) = self.gap_expand.as_mut() else {
                return false;
            };
            let mode_mismatch = st.mode != active_mode;
            let mut saw_activity = false;
            let mut finished = false;
            loop {
                match st.rx.try_recv() {
                    Ok(GapExpandMsg::Progress) => {
                        saw_activity = true;
                    }
                    Ok(GapExpandMsg::FileDone(res)) => {
                        saw_activity = true;
                        st.remaining = st.remaining.saturating_sub(1);
                        st.buffered.push(res);
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        finished = true;
                        break;
                    }
                }
            }
            if st.remaining == 0 {
                finished = true;
            }
            let tick = if finished || mode_mismatch {
                SettleTick::Wait
            } else {
                st.gate.poll(now, !st.buffered.is_empty())
            };
            (saw_activity, finished, tick, mode_mismatch)
        };

        if mode_mismatch {
            self.cancel_gap_expand();
            return true;
        }
        if saw_activity {
            self.record_stream_activity_at(now);
        }
        if finished {
            let results = self
                .gap_expand
                .take()
                .map(|st| st.buffered)
                .unwrap_or_default();
            let _ = self.apply_gap_expand_results(results);
            return true;
        }
        match tick {
            SettleTick::GraceExpired => {
                let results = self
                    .gap_expand
                    .as_mut()
                    .map(|st| mem::take(&mut st.buffered))
                    .unwrap_or_default();
                let _ = self.apply_gap_expand_results(results);
                true
            }
            SettleTick::CadenceDue => {
                let results = self
                    .gap_expand
                    .as_mut()
                    .map(|st| mem::take(&mut st.buffered))
                    .unwrap_or_default();
                self.apply_gap_expand_results(results)
            }
            SettleTick::Wait => false,
        }
    }

    /// Expand ALL hidden lines across all hunks in the repository.
    ///
    /// In interactive TUI sessions (`on_demand_tx` installed), runs on a
    /// background thread with a [`super::SETTLE_GRACE_DELAY`] debounced
    /// `expanding hunk gaps...` indicator so large diffs never freeze the UI.
    /// In headless/test sessions, executes synchronously in one linear pass per
    /// file and a single layout/geometry rebuild.
    pub fn expand_all_hidden(&mut self) {
        if self.on_demand_tx.is_some() {
            self.spawn_expand_all_hidden(Instant::now());
            return;
        }
        self.cancel_gap_expand();
        let cursor_screen_y = self.cursor_screen_y();
        let mode = self.effective_projection_mode();
        let mut any_changed = false;
        let file_count = self.active_output().files.len();
        for fi in 0..file_count {
            let changed = {
                match self.active_file_mut_and_source(fi) {
                    Some((f, source)) => expand_file_all_hidden(f, source, mode),
                    None => false,
                }
            };
            if changed {
                any_changed = true;
                if fi < self.hunk_meta.len() {
                    let (above, below) =
                        Self::count_output_hunk_ctx(&self.active_output().files[fi].hunks[0]);
                    self.hunk_meta[fi] = vec![HunkMeta {
                        above: above as usize,
                        below: below as usize,
                    }];
                }
            }
        }
        if any_changed {
            self.rebuild_after_context_change(cursor_screen_y, true);
        }
    }

    /// Expand hidden context lines both below and above the current hunk.
    /// Expands downward first so the hunk index remains valid if the hunk
    /// merges with the following hunk.
    pub fn expand_current_hunk(&mut self) -> bool {
        let Some((fi, hi)) = self.current_hunk_pos() else {
            return false;
        };
        let below = self.expand_hunk_below(fi, hi);
        let above = self.expand_hunk_above(fi, hi);
        below || above
    }

    /// Expand hidden context lines above the current hunk.
    pub fn expand_current_hunk_above(&mut self) -> bool {
        let Some((fi, hi)) = self.current_hunk_pos() else {
            return false;
        };
        self.expand_hunk_above(fi, hi)
    }

    /// Expand hidden context lines below the current hunk.
    pub fn expand_current_hunk_below(&mut self) -> bool {
        let Some((fi, hi)) = self.current_hunk_pos() else {
            return false;
        };
        self.expand_hunk_below(fi, hi)
    }

    /// Collapse leading expanded context lines above the current hunk back to
    /// `DEFAULT_CONTEXT_LINES`.
    pub fn collapse_current_hunk_above(&mut self) -> bool {
        let Some((fi, hi)) = self.current_hunk_pos() else {
            return false;
        };
        self.collapse_hunk_above(fi, hi)
    }

    /// Collapse trailing expanded context lines below the current hunk back to
    /// `DEFAULT_CONTEXT_LINES`.
    pub fn collapse_current_hunk_below(&mut self) -> bool {
        let Some((fi, hi)) = self.current_hunk_pos() else {
            return false;
        };
        self.collapse_hunk_below(fi, hi)
    }

    /// Trim leading pure context lines exceeding `DEFAULT_CONTEXT_LINES` from
    /// hunk `hi` in file `fi`.
    pub fn collapse_hunk_above(&mut self, fi: usize, hi: usize) -> bool {
        self.cancel_gap_expand();
        let cursor_screen_y = self.cursor_screen_y();
        let Some(f) = self.active_output_mut().files.get_mut(fi) else {
            return false;
        };
        let Some(h) = f.hunks.get_mut(hi) else {
            return false;
        };
        let (above, _) = Self::count_output_hunk_ctx(h);
        if (above as usize) <= DEFAULT_CONTEXT_LINES {
            return false;
        }
        let drop_count = above as usize - DEFAULT_CONTEXT_LINES;
        let mut dropped_old = 0u32;
        let mut dropped_new = 0u32;
        for r in h.rows.drain(0..drop_count) {
            if r.old_line.is_some() {
                dropped_old += 1;
            }
            if r.new_line.is_some() {
                dropped_new += 1;
            }
        }
        h.old_start = h.old_start.saturating_add(dropped_old);
        h.old_count = h.old_count.saturating_sub(dropped_old);
        h.new_start = h.new_start.saturating_add(dropped_new);
        h.new_count = h.new_count.saturating_sub(dropped_new);
        let (new_above, new_below) = Self::count_output_hunk_ctx(h);
        if fi < self.hunk_meta.len() && hi < self.hunk_meta[fi].len() {
            self.hunk_meta[fi][hi] = HunkMeta {
                above: new_above as usize,
                below: new_below as usize,
            };
        }
        self.rebuild_after_context_change(cursor_screen_y, false);
        true
    }

    /// Trim trailing pure context lines exceeding `DEFAULT_CONTEXT_LINES` from
    /// hunk `hi` in file `fi`.
    pub fn collapse_hunk_below(&mut self, fi: usize, hi: usize) -> bool {
        self.cancel_gap_expand();
        let cursor_screen_y = self.cursor_screen_y();
        let Some(f) = self.active_output_mut().files.get_mut(fi) else {
            return false;
        };
        let Some(h) = f.hunks.get_mut(hi) else {
            return false;
        };
        let (_, below) = Self::count_output_hunk_ctx(h);
        if (below as usize) <= DEFAULT_CONTEXT_LINES {
            return false;
        }
        let drop_count = below as usize - DEFAULT_CONTEXT_LINES;
        let new_len = h.rows.len() - drop_count;
        let mut dropped_old = 0u32;
        let mut dropped_new = 0u32;
        for r in h.rows.drain(new_len..) {
            if r.old_line.is_some() {
                dropped_old += 1;
            }
            if r.new_line.is_some() {
                dropped_new += 1;
            }
        }
        h.old_count = h.old_count.saturating_sub(dropped_old);
        h.new_count = h.new_count.saturating_sub(dropped_new);
        let (new_above, new_below) = Self::count_output_hunk_ctx(h);
        if fi < self.hunk_meta.len() && hi < self.hunk_meta[fi].len() {
            self.hunk_meta[fi][hi] = HunkMeta {
                above: new_above as usize,
                below: new_below as usize,
            };
        }
        self.rebuild_after_context_change(cursor_screen_y, false);
        true
    }

    /// File and hunk index owning the current flat row (hunk divider, bottom
    /// gap divider, diff row, or expanded mod row).
    #[must_use]
    pub fn current_hunk_pos(&self) -> Option<(usize, usize)> {
        let fr = self.current_flat_row()?;
        match fr.kind {
            FlatRowKind::HunkDivider { hunk_idx }
            | FlatRowKind::BottomGapDivider { hunk_idx }
            | FlatRowKind::DiffRow { hunk_idx, .. }
            | FlatRowKind::ExpandedMod { hunk_idx, .. } => Some((fr.file_idx, hunk_idx)),
            FlatRowKind::FileHeader => None,
        }
    }

    /// Whether hidden context lines exist above the hunk owning the cursor row.
    #[must_use]
    pub fn has_hidden_above_current_hunk(&self) -> bool {
        let Some((fi, hi)) = self.current_hunk_pos() else {
            return false;
        };
        let Some(f) = self.active_output().files.get(fi) else {
            return false;
        };
        let Some(h) = f.hunks.get(hi) else {
            return false;
        };
        let mode = self.effective_projection_mode();
        if hi == 0 {
            let min_start = match mode {
                crate::types::ProjectionMode::Left => h.old_start,
                crate::types::ProjectionMode::Right => h.new_start,
                crate::types::ProjectionMode::Unified => h.new_start.min(h.old_start),
            };
            min_start > 1
        } else {
            super::expand::GapBounds::between(&f.hunks[hi - 1], h).count(mode) > 0
        }
    }

    /// Whether hidden context lines exist below the hunk owning the cursor row.
    #[must_use]
    pub fn has_hidden_below_current_hunk(&self) -> bool {
        let Some((fi, hi)) = self.current_hunk_pos() else {
            return false;
        };
        let Some(f) = self.active_output().files.get(fi) else {
            return false;
        };
        let Some(h) = f.hunks.get(hi) else {
            return false;
        };
        let mode = self.effective_projection_mode();
        if hi + 1 == f.hunks.len() {
            let missing_bounds = match mode {
                crate::types::ProjectionMode::Left => f.old_line_count == 0,
                crate::types::ProjectionMode::Right => f.new_line_count == 0,
                crate::types::ProjectionMode::Unified => {
                    f.new_line_count == 0 || f.old_line_count == 0
                }
            };
            if missing_bounds {
                return false;
            }
            let last_new = h
                .rows
                .iter()
                .rev()
                .find_map(|r| r.new_line)
                .unwrap_or_else(|| {
                    if h.new_count > 0 {
                        h.new_start.saturating_add(h.new_count).saturating_sub(1)
                    } else {
                        h.new_start
                    }
                });
            let last_old = h
                .rows
                .iter()
                .rev()
                .find_map(|r| r.old_line)
                .unwrap_or_else(|| {
                    if h.old_count > 0 {
                        h.old_start.saturating_add(h.old_count).saturating_sub(1)
                    } else {
                        h.old_start
                    }
                });
            let new_gap = (f.new_line_count as u32).saturating_sub(last_new);
            let old_gap = (f.old_line_count as u32).saturating_sub(last_old);
            match mode {
                crate::types::ProjectionMode::Left => old_gap > 0,
                crate::types::ProjectionMode::Right => new_gap > 0,
                crate::types::ProjectionMode::Unified => new_gap.min(old_gap) > 0,
            }
        } else {
            super::expand::GapBounds::between(h, &f.hunks[hi + 1]).count(mode) > 0
        }
    }

    /// Whether leading context lines above the current hunk exceed
    /// `DEFAULT_CONTEXT_LINES`.
    #[must_use]
    pub fn has_expanded_above_current_hunk(&self) -> bool {
        let Some((fi, hi)) = self.current_hunk_pos() else {
            return false;
        };
        let Some(h) = self
            .active_output()
            .files
            .get(fi)
            .and_then(|f| f.hunks.get(hi))
        else {
            return false;
        };
        (Self::count_output_hunk_ctx(h).0 as usize) > DEFAULT_CONTEXT_LINES
    }

    /// Whether trailing context lines below the current hunk exceed
    /// `DEFAULT_CONTEXT_LINES`.
    #[must_use]
    pub fn has_expanded_below_current_hunk(&self) -> bool {
        let Some((fi, hi)) = self.current_hunk_pos() else {
            return false;
        };
        let Some(h) = self
            .active_output()
            .files
            .get(fi)
            .and_then(|f| f.hunks.get(hi))
        else {
            return false;
        };
        (Self::count_output_hunk_ctx(h).1 as usize) > DEFAULT_CONTEXT_LINES
    }

    /// Reset the current hunk's context lines back to the default width (4),
    /// splitting it back into separate hunks with dividers if any interior
    /// context run exceeds 2 * DEFAULT_CONTEXT_LINES.
    pub fn reset_current_hunk(&mut self) -> bool {
        let fi = self.current_file_idx();
        let Some(hi) = self.current_hunk() else {
            return false;
        };
        self.reset_hunk_at(fi, hi)
    }

    /// Reset hunk `hi` in file `fi`.
    pub fn reset_hunk_at(&mut self, fi: usize, hi: usize) -> bool {
        self.cancel_gap_expand();
        let cursor_screen_y = self.cursor_screen_y();
        let Some(f) = self.active_output_mut().files.get_mut(fi) else {
            return false;
        };
        if hi >= f.hunks.len() {
            return false;
        }

        let old_hunk = f.hunks.remove(hi);
        let new_hunks = OutputHunk::reset_slices(&old_hunk, DEFAULT_CONTEXT_LINES);
        let count = new_hunks.len();
        f.hunks.splice(hi..hi, new_hunks);

        let new_meta: Vec<HunkMeta> = f
            .hunks
            .iter()
            .map(|h| {
                let (above, below) = Self::count_output_hunk_ctx(h);
                HunkMeta {
                    above: above as usize,
                    below: below as usize,
                }
            })
            .collect();

        // Rebuild hunk_meta for file
        if fi < self.hunk_meta.len() {
            self.hunk_meta[fi] = new_meta;
        }

        self.rebuild_after_context_change(cursor_screen_y, false);
        count > 0
    }

    /// Reset all hunks in all files back to the default context width with a
    /// single rebuild per file and a single layout/geometry rebuild.
    pub fn reset_all_context(&mut self) {
        self.cancel_gap_expand();
        let cursor_screen_y = self.cursor_screen_y();
        let file_count = self.active_output().files.len();
        let mut any_changed = false;
        for fi in 0..file_count {
            let new_meta = {
                let f = &mut self.active_output_mut().files[fi];
                if f.hunks.is_empty() {
                    None
                } else {
                    let old_hunks = mem::take(&mut f.hunks);
                    let mut reset_hunks = Vec::with_capacity(old_hunks.len());
                    for h in old_hunks {
                        reset_hunks.extend(OutputHunk::reset_slices(&h, DEFAULT_CONTEXT_LINES));
                    }
                    let meta: Vec<HunkMeta> = reset_hunks
                        .iter()
                        .map(|h| {
                            let (above, below) = Self::count_output_hunk_ctx(h);
                            HunkMeta {
                                above: above as usize,
                                below: below as usize,
                            }
                        })
                        .collect();
                    f.hunks = reset_hunks;
                    Some(meta)
                }
            };
            if let Some(meta) = new_meta {
                any_changed = true;
                if fi < self.hunk_meta.len() {
                    self.hunk_meta[fi] = meta;
                }
            }
        }
        if any_changed {
            self.rebuild_after_context_change(cursor_screen_y, true);
        }
    }

    pub(crate) fn count_output_hunk_ctx(h: &OutputHunk) -> (u32, u32) {
        let mut above = 0u32;
        for r in &h.rows {
            if r.kind == RowKind::Ctx && !r.has_edit_runs() {
                above += 1;
            } else {
                break;
            }
        }
        let mut below = 0u32;
        for r in h.rows.iter().rev() {
            if r.kind == RowKind::Ctx && !r.has_edit_runs() {
                below += 1;
            } else {
                break;
            }
        }
        (above, below)
    }

    /// Check if the cursor is positioned on a hunk divider.
    pub fn is_cursor_on_hunk_divider(&self) -> Option<(usize, usize)> {
        if self.raw_diff {
            if let Some(item) = self.flat.get(self.row_idx)
                && let FlatRowKind::HunkDivider { hunk_idx } = item.kind
            {
                return Some((item.file_idx, hunk_idx));
            }
            return None;
        }
        for hs in &self.hunk_starts {
            if hs.flat == self.row_idx {
                let cw = if self.last_content_width > 0 {
                    self.last_content_width
                } else {
                    80
                };
                let div_segs = self.hunk_div_seg_count(hs.file, hs.hunk, cw);
                if self.vis_line < div_segs {
                    return Some((hs.file, hs.hunk));
                }
            }
        }
        None
    }

    /// Check if the cursor is positioned on a bottom gap divider.
    pub fn is_cursor_on_bottom_divider(&self) -> Option<usize> {
        if self.raw_diff {
            return None;
        }
        self.flat
            .get(self.row_idx)
            .filter(|item| item.is_bottom_gap_divider())
            .map(|item| item.file_idx)
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, path::PathBuf};

    use crate::{
        app::{AppState, temp_notes_path, tests::two_hunk_gap_output},
        command::TuiCommand,
        core::{PipelineOptions, pipeline::run_pipeline_full},
    };

    #[test]
    fn test_expand_all_and_reset_context_re_inserts_hunk_dividers() {
        let diff = r#"diff --git a/cache.rs b/cache.rs
index 111..222 100644
--- a/cache.rs
+++ b/cache.rs
@@ -1,3 +1,3 @@
 fn h1() {
-    let x = 1;
+    let x = 10;
 }
@@ -30,3 +30,3 @@
 fn h2() {
-    let y = 2;
+    let y = 20;
 }
@@ -60,3 +60,3 @@
 fn h3() {
-    let z = 3;
+    let z = 30;
 }
"#;
        let mut new_lines = Vec::new();
        for i in 1..=80 {
            if i == 2 {
                new_lines.push("    let x = 10;".to_string());
            } else if i == 31 {
                new_lines.push("    let y = 20;".to_string());
            } else if i == 61 {
                new_lines.push("    let z = 30;".to_string());
            } else {
                new_lines.push(format!("// context line {i}"));
            }
        }
        let new_content: HashMap<PathBuf, String> =
            [(PathBuf::from("cache.rs"), new_lines.join("\n"))]
                .into_iter()
                .collect();
        let output = run_pipeline_full(diff, Some(new_content), None, PipelineOptions::default());

        let mut state = AppState::new(
            output,
            "mirage".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        )
        .with_expand_lines(6);

        let fi = state
            .base_output
            .files
            .iter()
            .position(|f| f.path.to_string_lossy().contains("cache.rs"))
            .expect("cache.rs must exist");

        let init_hunks = state.base_output.files[fi].hunks.len();
        assert_eq!(init_hunks, 3, "cache.rs starts with 3 hunks");

        // 1. Expand all hidden context lines via 'a' shortcut
        state.execute(TuiCommand::ExpandAllHidden);
        assert_eq!(
            state.base_output.files[fi].hunks.len(),
            1,
            "expanding all context merges cache.rs into 1 contiguous hunk"
        );

        // 2. Reset context back to -U via 'c' shortcut
        //    (ResetCurrentHunkContext)
        let cache_file_row = state
            .flat
            .iter()
            .position(|fr| fr.file_idx == fi && !fr.is_file_header())
            .expect("row in cache.rs");
        state.jump_to_row(cache_file_row, false);
        state.execute(TuiCommand::ResetCurrentHunkContext);

        assert_eq!(
            state.base_output.files[fi].hunks.len(),
            3,
            "resetting context splits hunk back wherever interior ctx > 2 * -U, restoring 3 hunks"
        );

        // Verify dividers are re-rendered
        let frame = state.render_frame(140, 200);
        assert!(frame.contains("──── 1/3"));
        assert!(frame.contains("──── 2/3"));
        assert!(frame.contains("──── 3/3"));
    }

    #[test]
    fn test_expand_all_hidden_and_reset_all_context_one_shot_invariants() {
        let diff = r#"diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -10,3 +10,3 @@
 // ctx 10
-let a = 1;
+let a = 2;
 // ctx 12
@@ -40,3 +40,3 @@
 // ctx 40
-let b = 3;
+let b = 4;
 // ctx 42
"#;
        let old_lines: Vec<String> = (1..=60).map(|i| format!("// old {i}")).collect();
        let new_lines: Vec<String> = (1..=60).map(|i| format!("// new {i}")).collect();
        let make_state = |mode: crate::types::ProjectionMode| {
            let old_map: HashMap<PathBuf, String> = [(PathBuf::from("a.rs"), old_lines.join("\n"))]
                .into_iter()
                .collect();
            let new_map: HashMap<PathBuf, String> = [(PathBuf::from("a.rs"), new_lines.join("\n"))]
                .into_iter()
                .collect();
            let out = run_pipeline_full(
                diff,
                Some(new_map),
                Some(old_map),
                PipelineOptions::default(),
            );
            AppState::new(
                out,
                "repo".into(),
                temp_notes_path(),
                crate::render::DiffuseTheme::dark(),
            )
            .with_expand_lines(5)
            .with_projection_mode(mode)
        };

        for mode in [
            crate::types::ProjectionMode::Unified,
            crate::types::ProjectionMode::Left,
            crate::types::ProjectionMode::Right,
        ] {
            let mut state = make_state(mode);
            state.expand_all_hidden();
            let f = &state.active_output().files[0];
            assert_eq!(f.hunks.len(), 1, "mode {mode:?} merges all hunks into 1");
            assert_eq!(
                f.hunks[0].rows.len(),
                60,
                "all 60 lines expanded in {mode:?}"
            );
            if mode != crate::types::ProjectionMode::Right {
                assert_eq!((f.hunks[0].old_start, f.hunks[0].old_count), (1, 60));
            }
            if mode != crate::types::ProjectionMode::Left {
                assert_eq!((f.hunks[0].new_start, f.hunks[0].new_count), (1, 60));
            }
            // Calling again when already expanded is a clean no-op.
            state.expand_all_hidden();
            assert_eq!(state.active_output().files[0].hunks[0].rows.len(), 60);

            state.reset_all_context();
            let f = &state.active_output().files[0];
            assert_eq!(f.hunks.len(), 2, "reset restores 2 hunks in {mode:?}");
        }

        // Verify single-step expand paths (partial above, partial below, and
        // merge across the inter-hunk gap).
        let mut state = make_state(crate::types::ProjectionMode::Unified);
        assert!(state.expand_hunk_above(0, 1));
        assert!(state.expand_hunk_below(0, 0));
        while state.active_output().files[0].hunks.len() > 1 {
            assert!(state.expand_hunk_above(0, 1));
        }
        assert_eq!(state.active_output().files[0].hunks[0].rows.len(), 33);
    }

    #[test]
    fn test_expand_all_hidden_async_debounce_and_cancel() {
        use std::time::{Duration, Instant};

        let diff = r#"diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -10,3 +10,3 @@
 // ctx 10
-let a = 1;
+let a = 2;
 // ctx 12
"#;
        let old_lines: Vec<String> = (1..=30).map(|i| format!("// old {i}")).collect();
        let new_lines: Vec<String> = (1..=30).map(|i| format!("// new {i}")).collect();
        let old_map: HashMap<PathBuf, String> = [(PathBuf::from("a.rs"), old_lines.join("\n"))]
            .into_iter()
            .collect();
        let new_map: HashMap<PathBuf, String> = [(PathBuf::from("a.rs"), new_lines.join("\n"))]
            .into_iter()
            .collect();
        let out = run_pipeline_full(
            diff,
            Some(new_map),
            Some(old_map),
            PipelineOptions::default(),
        );
        let mut state = AppState::new(
            out,
            "repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        state.enable_async_on_demand();

        // Drive a controlled channel so debounce timing and dot blinking are
        // exact.
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let t0 = Instant::now();
        state.gap_expand = Some(crate::app::context::reset::GapExpandState::test_new(
            crate::types::ProjectionMode::Unified,
            cancel.clone(),
            rx,
            t0,
            1,
        ));

        // Before 120ms: indicator stays hidden.
        assert!(!state.poll_gap_expand_at(t0 + Duration::from_millis(60)));
        assert!(!state.is_expanding_gaps_visible());

        // At 120ms: indicator surfaces and blinks on backend progress.
        assert!(state.poll_gap_expand_at(t0 + crate::app::SETTLE_GRACE_DELAY));
        assert!(state.is_expanding_gaps_visible());
        let _ = tx.send(crate::app::context::reset::GapExpandMsg::Progress);
        assert!(!state.poll_gap_expand_at(t0 + crate::app::SETTLE_GRACE_DELAY));
        assert_eq!(
            state.last_stream_activity,
            Some(t0 + crate::app::SETTLE_GRACE_DELAY)
        );

        // Canceling sets the flag and clears state immediately.
        state.cancel_gap_expand();
        assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
        assert!(!state.has_pending_gap_expand());
        assert!(!state.is_expanding_gaps_visible());

        // End-to-end async execution finishes cleanly and merges all 30 lines.
        state.expand_all_hidden();
        assert!(state.has_pending_gap_expand());
        let deadline = Instant::now() + Duration::from_secs(2);
        while state.has_pending_gap_expand() && Instant::now() < deadline {
            let _ = state.poll_gap_expand();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!state.has_pending_gap_expand());
        assert_eq!(state.active_output().files[0].hunks.len(), 1);
        assert_eq!(state.active_output().files[0].hunks[0].rows.len(), 30);
    }

    #[test]
    fn test_is_cursor_on_bottom_divider_and_enter_key() {
        let mut state = AppState::new(
            two_hunk_gap_output(),
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        )
        .with_expand_lines(4);
        let fi = 0;
        let gap_before = state.hunk_trailing_gap(fi);
        assert!(gap_before > 0);

        // On file header (row 0), cursor is not on bottom divider
        state.row_idx = 0;
        state.vis_line = 0;
        assert_eq!(state.is_cursor_on_bottom_divider(), None);

        // On a content row, cursor is not on bottom divider
        state.row_idx = 1;
        state.vis_line = 0;
        assert_eq!(state.is_cursor_on_bottom_divider(), None);

        // Content row before bottom divider: not on bottom divider
        let last_diff = state.last_row_of_file(fi) - 1;
        state.row_idx = last_diff;
        state.vis_line = 0;
        assert_eq!(state.is_cursor_on_bottom_divider(), None);

        // Bottom divider row itself
        let last_row = state.last_row_of_file(fi);
        state.row_idx = last_row;
        state.vis_line = 0;
        assert_eq!(state.is_cursor_on_bottom_divider(), Some(fi));

        // Raw diff mode returns None
        state.raw_diff = true;
        assert_eq!(state.is_cursor_on_bottom_divider(), None);
        state.raw_diff = false;
        assert_eq!(state.is_cursor_on_bottom_divider(), Some(fi));

        // Pressing Enter (ToggleCollapseFile(None)) expands the bottom gap
        state.execute(TuiCommand::ToggleCollapseFile(None));
        let gap_after = state.hunk_trailing_gap(fi);
        assert_eq!(gap_after, gap_before.saturating_sub(4));
    }
}
