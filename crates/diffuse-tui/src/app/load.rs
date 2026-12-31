use std::{path::PathBuf, sync::mpsc, thread, time::Instant};

use super::{AppState, SettleGate, SettleTick};
use crate::{core::wire::OutputFile, types::FlatRow};

/// Deferred jump to an unloaded collapsed file requested from the file browser
/// or file finder, held for up to [`super::SETTLE_GRACE_DELAY`] so fast loads
/// paint expanded content atomically without flashing a collapsed header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PendingFileJumpWait {
    pub(crate) from_file_browser: bool,
    pub(crate) gate: SettleGate,
}

/// Deferred jump target and settle gate for an unloaded collapsed file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingFileJump {
    pub(crate) path: PathBuf,
    pub(crate) wait: PendingFileJumpWait,
}

impl AppState {
    pub fn current_file_idx(&self) -> usize {
        self.flat.get(self.row_idx).map(|r| r.file_idx).unwrap_or(0)
    }

    pub fn current_file(&self) -> Option<&OutputFile> {
        self.active_output().files.get(self.current_file_idx())
    }

    pub fn current_flat_row(&self) -> Option<&FlatRow> {
        self.flat.get(self.row_idx)
    }

    pub fn enable_async_on_demand(&mut self) {
        let (tx, rx) = mpsc::channel();
        self.on_demand_tx = Some(tx);
        self.on_demand_rx = Some(rx);
    }

    pub fn is_file_loaded(&self, fi: usize) -> bool {
        self.active_output()
            .files
            .get(fi)
            .is_some_and(|f| f.is_loaded())
    }

    pub fn render_file_on_demand_sync(&self, fi: usize) -> Option<OutputFile> {
        let f = self.active_output().files.get(fi)?;
        let source = f.raw_source.as_ref()?;
        let opts = diffuse_core::PipelineOptions::default()
            .with_notes(
                Some(self.notes.clone()),
                self.spec.rev_key().map(ToString::to_string),
            )
            .with_repo_key(self.spec.repo_key().map(ToString::to_string))
            .with_expand_lines(self.expand_lines);
        let (repo_root_opt, compare_opt) = match self.spec.git_subject() {
            Some((root, compare)) => (Some(root), Some(compare)),
            None => (None, None),
        };
        diffuse_core::pipeline::render_file_from_source(
            source,
            repo_root_opt,
            compare_opt,
            diffuse_core::ENGINE_CONTEXT,
            &opts,
        )
    }

    /// Apply a freshly loaded [`OutputFile`] deterministically for both
    /// synchronous and asynchronous on-demand expansion paths.
    fn apply_loaded_file(&mut self, requested_fi: usize, rendered: OutputFile) {
        let path = rendered.path.clone();
        let prev_active_fi = self.active_file_idx_for_path(&path);
        self.loading_files.remove(&requested_fi);
        if let Some(prev_fi) = prev_active_fi {
            self.loading_files.remove(&prev_fi);
        }
        let (_base_fi, _active_change) = self.upsert_base_file_with_change(rendered);
        let live_fi_opt = self.active_file_idx_for_path(&path);
        if let Some(live_fi) = live_fi_opt {
            self.loading_files.remove(&live_fi);
            if self.expand_mods == Some(true) {
                self.populate_all_expanded_mods();
            }
            if live_fi < self.hunk_meta.len() {
                self.hunk_meta[live_fi] =
                    Self::build_file_hunk_meta(&self.active_output().files[live_fi]);
            }
            let pending_jump = self
                .pending_file_jump
                .as_ref()
                .is_some_and(|pj| pj.path == path)
                .then(|| self.pending_file_jump.take())
                .flatten();
            if let Some(pj) = pending_jump {
                self.collapsed_files.remove(&live_fi);
                self.rebuild_flat_preserving_cursor(live_fi);
                self.recalculate_line_num_width();
                if pj.wait.from_file_browser {
                    self.file_browser_last_synced_file = Some(live_fi);
                }
                self.goto_file_idx(live_fi);
                self.auto_scroll_on_load = None;
            } else if !self.collapsed_files.contains(&live_fi) {
                self.rebuild_flat_preserving_cursor(live_fi);
                self.recalculate_line_num_width();
                if let Some((target_fi, expected_row, expected_scroll)) = self.auto_scroll_on_load
                    && (target_fi == live_fi || target_fi == requested_fi)
                    && self.row_idx == expected_row
                    && self.scroll == expected_scroll
                {
                    self.adjust_scroll_for_expanded_file(live_fi);
                }
                self.auto_scroll_on_load = None;
            } else {
                self.auto_scroll_on_load = None;
            }
            self.on_file_loaded_for_search(live_fi);
        } else {
            // File dropped by the active projection after loading.
            if let Some(removed_fi) = prev_active_fi {
                self.shift_file_indices_after_remove(removed_fi);
            }
            if self
                .pending_file_jump
                .as_ref()
                .is_some_and(|pj| pj.path == path)
            {
                self.pending_file_jump = None;
            }
            self.auto_scroll_on_load = None;
            self.hunk_meta = Self::build_hunk_meta(self.active_output());
            let (flat, hunk_starts) = self.build_current_flat();
            self.flat = flat;
            self.hunk_starts = hunk_starts;
            self.row_idx = self.row_idx.min(self.flat.len().saturating_sub(1));
            self.recalculate_line_num_width();
            self.bump_content();
            self.refresh_search_matches();
        }
    }

    pub fn ensure_file_loaded_sync(&mut self, fi: usize) {
        if !self.is_file_loaded(fi)
            && let Some(rendered) = self.render_file_on_demand_sync(fi)
        {
            self.apply_loaded_file(fi, rendered);
        }
    }

    pub fn request_file_load(&mut self, fi: usize) {
        if self.is_file_loaded(fi) || self.loading_files.contains(&fi) {
            return;
        }
        if let Some(tx) = self.on_demand_tx.clone() {
            let Some(f) = self.active_output().files.get(fi) else {
                return;
            };
            let Some(source) = f.raw_source.clone() else {
                return;
            };

            self.loading_files.insert(fi);
            self.loading_gate
                .get_or_insert_with(|| SettleGate::start(Instant::now()));

            let (repo_root, compare) = match self.spec.git_subject() {
                Some((root, compare)) => (Some(root.to_path_buf()), Some(compare.clone())),
                None => (None, None),
            };
            let notes = self.notes.clone();
            let repo_key = self.spec.repo_key().map(ToString::to_string);
            let rev_key = self.spec.rev_key().map(ToString::to_string);
            let expand_lines = self.expand_lines;

            thread::spawn(move || {
                let opts = diffuse_core::PipelineOptions::default()
                    .with_notes(Some(notes), rev_key)
                    .with_repo_key(repo_key)
                    .with_expand_lines(expand_lines);
                if let Some(rendered) = diffuse_core::pipeline::render_file_from_source(
                    &source,
                    repo_root.as_deref(),
                    compare.as_ref(),
                    diffuse_core::ENGINE_CONTEXT,
                    &opts,
                ) {
                    let _ = tx.send((fi, rendered));
                }
            });
        } else {
            self.ensure_file_loaded_sync(fi);
        }
    }

    pub fn finish_on_demand_expand(&mut self, fi: usize, rendered: OutputFile) {
        self.record_stream_activity();
        self.apply_loaded_file(fi, rendered);
        if self.loading_files.is_empty() {
            self.loading_gate = None;
            self.is_streaming = false;
        }
    }

    /// Surface the `streaming...` indicator for on-demand collapsed file loads
    /// only after [`super::SETTLE_GRACE_DELAY`] has elapsed, avoiding 1-frame
    /// flashes on fast single-file expansions.
    pub fn poll_loading_indicator(&mut self) -> bool {
        self.poll_loading_indicator_at(Instant::now())
    }

    /// Deterministic timestamped variant of [`Self::poll_loading_indicator`].
    pub fn poll_loading_indicator_at(&mut self, now: Instant) -> bool {
        let Some(ref mut gate) = self.loading_gate else {
            return false;
        };
        if self.loading_files.is_empty() || self.is_streaming {
            return false;
        }
        if gate.poll(now, false) == SettleTick::GraceExpired {
            self.is_streaming = true;
            self.record_stream_activity_at(now);
            return true;
        }
        false
    }

    /// Whether a deferred file-jump grace window is currently active.
    #[must_use]
    pub fn has_pending_file_jump(&self) -> bool {
        self.pending_file_jump.is_some()
    }

    /// Complete a deferred jump to an unloaded collapsed file once its
    /// [`super::SETTLE_GRACE_DELAY`] window expires.
    pub fn poll_pending_file_jump(&mut self) -> bool {
        self.poll_pending_file_jump_at(Instant::now())
    }

    /// Deterministic timestamped variant of [`Self::poll_pending_file_jump`].
    pub fn poll_pending_file_jump_at(&mut self, now: Instant) -> bool {
        let Some(ref mut pj) = self.pending_file_jump else {
            return false;
        };
        if pj.wait.gate.poll(now, false) != SettleTick::GraceExpired {
            return false;
        }
        let Some(pj) = self.pending_file_jump.take() else {
            return false;
        };
        let Some(fi) = self.active_file_idx_for_path(&pj.path) else {
            return false;
        };
        if self.collapsed_files.contains(&fi) {
            self.toggle_file_collapse(fi);
        }
        if pj.wait.from_file_browser {
            self.file_browser_last_synced_file = Some(fi);
        }
        self.goto_file_idx(fi);
        if !self.is_file_loaded(fi) {
            self.auto_scroll_on_load = Some((fi, self.row_idx, self.scroll));
        }
        true
    }

    pub fn poll_on_demand(&mut self) -> bool {
        let mut items = Vec::new();
        if let Some(ref rx) = self.on_demand_rx {
            while let Ok(item) = rx.try_recv() {
                items.push(item);
            }
        }
        let loaded_any = !items.is_empty();
        for (fi, rendered) in items {
            self.finish_on_demand_expand(fi, rendered);
        }
        loaded_any
    }
}
