use std::{sync::mpsc, thread, time::Instant};

use super::{AppState, SettleGate, SettleTick};
use crate::{core::wire::OutputFile, types::FlatRow};

impl AppState {
    pub fn current_file_idx(&self) -> usize {
        self.flat.get(self.row_idx).map(|r| r.file_idx).unwrap_or(0)
    }

    pub fn current_file(&self) -> Option<&OutputFile> {
        self.output.files.get(self.current_file_idx())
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
        self.output.files.get(fi).is_some_and(|f| f.is_loaded())
    }

    pub fn render_file_on_demand_sync(&self, fi: usize) -> Option<OutputFile> {
        let f = self.output.files.get(fi)?;
        let source = f.raw_source.as_ref()?;
        let opts = diffuse_core::PipelineOptions::default()
            .with_notes(
                Some(self.notes.clone()),
                self.spec.repo_key().map(ToString::to_string),
                self.spec.rev_key().map(ToString::to_string),
            )
            .with_expand_lines(self.expand_lines);
        let (repo_root_opt, git_revs) = match self.spec.git_subject() {
            Some((root, compare)) => (Some(root), compare.raw_args()),
            None => (None, Vec::new()),
        };
        diffuse_core::pipeline::render_file_from_source(
            source,
            repo_root_opt,
            &git_revs,
            diffuse_core::ENGINE_CONTEXT,
            &opts,
        )
    }

    pub fn ensure_file_loaded_sync(&mut self, fi: usize) {
        if !self.is_file_loaded(fi)
            && let Some(rendered) = self.render_file_on_demand_sync(fi)
        {
            self.output.files[fi] = rendered;
            if self.expand_mods == Some(true) {
                self.populate_all_expanded_mods();
            }
            if fi < self.hunk_meta.len() {
                self.hunk_meta[fi] = Self::build_file_hunk_meta(&self.output.files[fi]);
            }
            if !self.collapsed_files.contains(&fi) {
                self.rebuild_flat_preserving_cursor(fi);
                self.recalculate_line_num_width();
                if let Some((target_fi, expected_row, expected_scroll)) = self.auto_scroll_on_load
                    && target_fi == fi
                    && self.row_idx == expected_row
                    && self.scroll == expected_scroll
                {
                    self.adjust_scroll_for_expanded_file(fi);
                }
            }
            self.auto_scroll_on_load = None;
            self.on_file_loaded_for_search(fi);
        }
    }

    pub fn request_file_load(&mut self, fi: usize) {
        if self.is_file_loaded(fi) || self.loading_files.contains(&fi) {
            return;
        }
        if let Some(tx) = self.on_demand_tx.clone() {
            let Some(f) = self.output.files.get(fi) else {
                return;
            };
            let Some(source) = f.raw_source.clone() else {
                return;
            };

            self.loading_files.insert(fi);
            self.loading_gate
                .get_or_insert_with(|| SettleGate::start(Instant::now()));

            let (repo_root, git_revs) = match self.spec.git_subject() {
                Some((root, compare)) => (Some(root.to_path_buf()), compare.raw_args()),
                None => (None, Vec::new()),
            };
            let notes = self.notes.clone();
            let repo_key = self.spec.repo_key().map(ToString::to_string);
            let rev_key = self.spec.rev_key().map(ToString::to_string);
            let expand_lines = self.expand_lines;

            thread::spawn(move || {
                let opts = diffuse_core::PipelineOptions::default()
                    .with_notes(Some(notes), repo_key, rev_key)
                    .with_expand_lines(expand_lines);
                if let Some(rendered) = diffuse_core::pipeline::render_file_from_source(
                    &source,
                    repo_root.as_deref(),
                    &git_revs,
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
        let live_fi = self
            .output
            .files
            .iter()
            .position(|f| f.path == rendered.path)
            .unwrap_or(fi);
        self.loading_files.remove(&fi);
        self.loading_files.remove(&live_fi);
        self.record_stream_activity();
        if live_fi < self.output.files.len() {
            self.output.files[live_fi] = rendered;
            self.sync_file_notes(live_fi);
            if self.expand_mods == Some(true) {
                self.populate_all_expanded_mods();
            }
            if live_fi < self.hunk_meta.len() {
                self.hunk_meta[live_fi] = Self::build_file_hunk_meta(&self.output.files[live_fi]);
            }
            if !self.collapsed_files.contains(&live_fi) {
                self.rebuild_flat_preserving_cursor(live_fi);
                self.recalculate_line_num_width();
                if let Some((target_fi, expected_row, expected_scroll)) = self.auto_scroll_on_load
                    && (target_fi == live_fi || target_fi == fi)
                    && self.row_idx == expected_row
                    && self.scroll == expected_scroll
                {
                    self.adjust_scroll_for_expanded_file(live_fi);
                }
            }
        }
        self.auto_scroll_on_load = None;
        if self.loading_files.is_empty() {
            self.loading_gate = None;
            self.is_streaming = false;
        }
        if live_fi < self.output.files.len() {
            self.on_file_loaded_for_search(live_fi);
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
