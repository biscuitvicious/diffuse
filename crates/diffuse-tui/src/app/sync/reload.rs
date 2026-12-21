use std::{collections::HashSet, path::PathBuf};

use crate::{
    app::{ActiveFileChange, AppState},
    core::wire::{OutputFile, PipelineOutput},
    types::CursorSnapshot,
};

impl AppState {
    /// Whether `file` should start collapsed by default in the TUI (binary,
    /// untracked, deleted, or metadata-only renames/mode changes).
    #[must_use]
    pub(crate) fn should_default_collapse(file: &OutputFile) -> bool {
        let has_content_changes =
            file.counts.adds > 0 || file.counts.dels > 0 || file.counts.mods > 0;
        file.is_binary
            || file.status == "untracked"
            || file.status == "deleted"
            || ((file.status == "renamed" || file.status == "mode changed") && !has_content_changes)
    }

    /// Shift file-index-keyed UI tracking sets upward after inserting a new
    /// file at `insert_pos` in `active_output().files`. Callers must rebuild
    /// `flat`, `hunk_starts`, and `hunk_meta` immediately after the batch.
    pub(crate) fn shift_file_indices_after_insert(&mut self, insert_pos: usize) {
        self.collapsed_files = self
            .collapsed_files
            .drain()
            .map(|fi| if fi >= insert_pos { fi + 1 } else { fi })
            .collect();
        self.expanded_mods = self
            .expanded_mods
            .drain()
            .map(|mut key| {
                if key.file_idx >= insert_pos {
                    key.file_idx += 1;
                }
                key
            })
            .collect();
        self.loading_files = self
            .loading_files
            .drain()
            .map(|fi| if fi >= insert_pos { fi + 1 } else { fi })
            .collect();
        if let Some((ref mut target_fi, _, _)) = self.auto_scroll_on_load
            && *target_fi >= insert_pos
        {
            *target_fi += 1;
        }
        if let Some(ref mut synced_fi) = self.file_browser_last_synced_file
            && *synced_fi >= insert_pos
        {
            *synced_fi += 1;
        }
        if let Some(ref mut search) = self.search {
            for m in &mut search.matches {
                if m.file_idx >= insert_pos {
                    m.file_idx += 1;
                }
            }
            if let Some(ref mut pj) = search.pending_jump
                && pj.file_idx >= insert_pos
            {
                pj.file_idx += 1;
            }
        }
    }

    /// Shift file-index-keyed UI tracking sets downward after removing the
    /// file at `removed_pos` from `active_output().files`. Callers must rebuild
    /// `flat`, `hunk_starts`, and `hunk_meta` immediately after the batch.
    pub(crate) fn shift_file_indices_after_remove(&mut self, removed_pos: usize) {
        self.collapsed_files = self
            .collapsed_files
            .drain()
            .filter_map(|fi| {
                if fi == removed_pos {
                    None
                } else if fi > removed_pos {
                    Some(fi - 1)
                } else {
                    Some(fi)
                }
            })
            .collect();
        self.expanded_mods = self
            .expanded_mods
            .drain()
            .filter_map(|mut key| {
                if key.file_idx == removed_pos {
                    None
                } else {
                    if key.file_idx > removed_pos {
                        key.file_idx -= 1;
                    }
                    Some(key)
                }
            })
            .collect();
        self.loading_files = self
            .loading_files
            .drain()
            .filter_map(|fi| {
                if fi == removed_pos {
                    None
                } else if fi > removed_pos {
                    Some(fi - 1)
                } else {
                    Some(fi)
                }
            })
            .collect();
        self.auto_scroll_on_load = self.auto_scroll_on_load.and_then(|(fi, r, s)| {
            if fi == removed_pos {
                None
            } else if fi > removed_pos {
                Some((fi - 1, r, s))
            } else {
                Some((fi, r, s))
            }
        });
        self.file_browser_last_synced_file = self.file_browser_last_synced_file.and_then(|fi| {
            if fi == removed_pos {
                None
            } else if fi > removed_pos {
                Some(fi - 1)
            } else {
                Some(fi)
            }
        });
        if let Some(ref mut search) = self.search {
            search.matches.retain_mut(|m| {
                if m.file_idx == removed_pos {
                    false
                } else {
                    if m.file_idx > removed_pos {
                        m.file_idx -= 1;
                    }
                    true
                }
            });
            search.pending_jump = search.pending_jump.take().and_then(|mut pj| {
                if pj.file_idx == removed_pos {
                    None
                } else {
                    if pj.file_idx > removed_pos {
                        pj.file_idx -= 1;
                    }
                    Some(pj)
                }
            });
            if let Some(active) = search.active
                && active >= search.matches.len()
            {
                search.active = (!search.matches.is_empty()).then_some(search.matches.len() - 1);
            }
        }
    }

    /// Update file-index-keyed UI tracking sets to reflect a single change in
    /// `active_output().files`.
    pub(crate) fn apply_active_file_change(&mut self, change: ActiveFileChange) {
        match change {
            ActiveFileChange::Unchanged | ActiveFileChange::Replaced(_) => {}
            ActiveFileChange::Inserted(insert_pos) => {
                self.shift_file_indices_after_insert(insert_pos);
                let should_collapse = self
                    .active_output()
                    .files
                    .get(insert_pos)
                    .is_some_and(Self::should_default_collapse);
                if should_collapse {
                    self.collapsed_files.insert(insert_pos);
                }
            }
            ActiveFileChange::Removed(removed_pos) => {
                self.shift_file_indices_after_remove(removed_pos);
            }
        }
    }

    /// Rebuild `flat`, `hunk_starts`, `hunk_meta`, line-number width, and
    /// `collapsed_files` (preserving manual collapses by path) after switching
    /// between `base_output` and a projection cache.
    pub(crate) fn rebuild_for_active_output_switch(
        &mut self,
        prev_collapsed_paths: &HashSet<PathBuf>,
        prev_visible_paths: &HashSet<PathBuf>,
        snapshot: &CursorSnapshot,
    ) {
        self.ensure_active_projection();
        self.collapsed_files = self
            .active_output()
            .files
            .iter()
            .enumerate()
            .filter_map(|(fi, f)| {
                (prev_collapsed_paths.contains(&f.path)
                    || (!prev_visible_paths.contains(&f.path) && Self::should_default_collapse(f)))
                .then_some(fi)
            })
            .collect();
        if self.expand_mods == Some(true) {
            self.populate_all_expanded_mods();
        } else {
            self.expanded_mods.clear();
        }
        self.loading_files.clear();
        self.loading_gate = None;
        self.cancel_gap_expand();
        self.auto_scroll_on_load = None;
        self.file_browser_last_synced_file = None;
        // Update gutter widths before rebuilding so
        // `rebuild_flat_preserving_snapshot` computes geometry once with the
        // final widths and leaves the cache warm for the next frame.
        self.update_line_num_width_fields();
        self.rebuild_flat_preserving_snapshot(snapshot);
    }

    /// Clear flat layout, hunk metadata, and scroll position when the active
    /// output becomes empty.
    fn clear_layout_state(&mut self) {
        self.cancel_gap_expand();
        self.flat.clear();
        self.hunk_starts.clear();
        self.hunk_meta.clear();
        self.row_idx = 0;
        self.vis_line = 0;
        self.scroll = 0;
        self.bump_content();
    }

    pub fn reload(&mut self, mut output: PipelineOutput) {
        let snapshot = self.capture_cursor_snapshot();
        let old_collapsed_paths = self.collapsed_paths();
        let old_paths: HashSet<PathBuf> = self
            .active_output()
            .files
            .iter()
            .map(|f| f.path.clone())
            .collect();

        output
            .files
            .sort_by(|a, b| crate::file_browser::cmp_tree_path(&a.path, &b.path));

        self.loading_files.clear();
        self.loading_gate = None;
        self.cancel_gap_expand();
        self.auto_scroll_on_load = None;
        self.file_browser_last_synced_file = None;
        self.expanded_mods.clear();

        self.base_output = output;
        self.left_output = None;
        self.right_output = None;
        self.ensure_active_projection();

        self.collapsed_files = self
            .active_output()
            .files
            .iter()
            .enumerate()
            .filter_map(|(fi, f)| {
                (old_collapsed_paths.contains(&f.path)
                    || (!old_paths.contains(&f.path) && Self::should_default_collapse(f)))
                .then_some(fi)
            })
            .collect();

        let init_w = crate::types::LineNumTracking::compute_width(0, self.explicit_line_num_width);
        self.old_line_num = crate::types::LineNumTracking::new(0, init_w);
        self.new_line_num = crate::types::LineNumTracking::new(0, init_w);
        if self.active_output().files.is_empty() {
            self.clear_layout_state();
            return;
        }

        if self.expand_mods == Some(true) {
            self.populate_all_expanded_mods();
        }
        self.rebuild_flat_preserving_snapshot(&snapshot);
        self.recalculate_line_num_width();
        self.refresh_search_matches();
    }

    /// Update or remove specific files in `self.base_output.files` (and any
    /// cached projections) without reloading unaffected files.
    pub fn reload_files(&mut self, mut updated_files: Vec<OutputFile>, checked_paths: &[PathBuf]) {
        let snapshot = self.capture_cursor_snapshot();

        for path in checked_paths {
            let change = if let Some(pos) = updated_files.iter().position(|f| &f.path == path) {
                let new_file = updated_files.swap_remove(pos);
                self.upsert_base_file_with_change(new_file).1
            } else {
                self.remove_base_file(path)
            };
            self.apply_active_file_change(change);
        }

        if self.active_output().files.is_empty() {
            self.clear_layout_state();
            return;
        }

        if self.expand_mods == Some(true) {
            self.populate_all_expanded_mods();
        }
        self.rebuild_flat_preserving_snapshot(&snapshot);
        self.recalculate_line_num_width();
        self.refresh_search_matches();
    }

    /// Replace an existing file in `self.base_output.files` or insert a new
    /// file in files-first tree order, updating cached projections and
    /// rebuilding flat rows while maintaining the cursor at `snapshot`.
    pub fn replace_or_insert_file(&mut self, file: OutputFile, snapshot: &CursorSnapshot) {
        self.record_stream_activity();
        let (_base_idx, change) = self.upsert_base_file_with_change(file);
        self.apply_active_file_change(change);
        if self.expand_mods == Some(true) {
            self.populate_all_expanded_mods();
        }
        self.rebuild_flat_preserving_snapshot(snapshot);
        self.recalculate_line_num_width();
        self.refresh_search_matches();
    }

    /// Stage one reloaded file into `base_output` (and any cached projections)
    /// while updating file-index-keyed tracking sets. Call
    /// [`Self::finish_staged_reload`] once immediately after the batch so
    /// `flat`, `hunk_starts`, and `hunk_meta` remain strictly consistent with
    /// [`Self::active_output`].
    pub fn stage_reloaded_file(&mut self, file: OutputFile) {
        self.record_stream_activity();
        let (_base_idx, change) = self.upsert_base_file_with_change(file);
        self.apply_active_file_change(change);
    }

    /// Rebuild flat rows and derived state once after staging a reload batch.
    pub fn finish_staged_reload(&mut self, snapshot: &CursorSnapshot) {
        self.finish_staged_reload_with(snapshot, true);
    }

    pub fn finish_staged_reload_with(&mut self, snapshot: &CursorSnapshot, restore_cursor: bool) {
        if self.expand_mods == Some(true) {
            self.populate_all_expanded_mods();
        }
        self.rebuild_flat_preserving_snapshot_with(snapshot, restore_cursor);
        self.recalculate_line_num_width();
        self.refresh_search_matches();
    }

    /// Retain only files whose paths are present in `seen` across `base_output`
    /// and any cached projections, keeping index-keyed tracking sets
    /// synchronized and restoring the cursor at `snapshot`.
    pub fn retain_files_preserving_snapshot(
        &mut self,
        seen: &HashSet<PathBuf>,
        snapshot: &CursorSnapshot,
    ) {
        let removed_paths: Vec<PathBuf> = self
            .base_output
            .files
            .iter()
            .filter(|f| !seen.contains(&f.path))
            .map(|f| f.path.clone())
            .collect();
        for path in removed_paths {
            let change = self.remove_base_file(&path);
            self.apply_active_file_change(change);
        }
        if self.active_output().files.is_empty() {
            self.clear_layout_state();
        } else {
            self.rebuild_flat_preserving_snapshot(snapshot);
            self.recalculate_line_num_width();
        }
    }

    /// Drop all current diff output and state back to a clean starting baseline
    /// to prepare for streaming reload.
    pub fn reset_for_streaming_reload(&mut self) {
        self.base_output.files.clear();
        self.base_output.branch.clear();
        self.base_output.untracked_skipped.clear();
        self.left_output = None;
        self.right_output = None;
        self.ensure_active_projection();
        self.flat.clear();
        self.hunk_starts.clear();
        self.hunk_meta.clear();
        self.collapsed_files.clear();
        self.loading_files.clear();
        self.loading_gate = None;
        self.row_idx = 0;
        self.vis_line = 0;
        self.scroll = 0;
        self.col_offset = 0;
        let init_w = self.explicit_line_num_width.unwrap_or(0);
        self.old_line_num = crate::types::LineNumTracking::new(0, init_w);
        self.new_line_num = crate::types::LineNumTracking::new(0, init_w);
        self.clear_selection();
        self.cancel_search_scan();
        if let Some(ref mut search) = self.search {
            search.reset_matches();
        }
        self.scroll_pin = None;
        self.auto_scroll_on_load = None;
        self.is_streaming = true;
        self.record_stream_activity();
        self.bump_content();
    }
}
