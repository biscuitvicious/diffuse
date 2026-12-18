use std::{collections::HashSet, path::PathBuf};

use crate::{
    app::AppState,
    core::{
        parse::RowKind,
        wire::{OutputFile, PipelineOutput},
    },
    types::{CursorSnapshot, ModRowKey},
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

    /// Populate `self.expanded_mods` for every `Mod` row of `file` at index
    /// `fi`.
    pub(crate) fn insert_expanded_mods_for_file(&mut self, fi: usize, file: &OutputFile) {
        if !file.rows.is_empty() {
            for r in &file.rows {
                if r.kind == RowKind::Mod {
                    self.expanded_mods.insert(ModRowKey::new(fi, r));
                }
            }
        } else {
            for h in &file.hunks {
                for r in &h.rows {
                    if r.kind == RowKind::Mod {
                        self.expanded_mods.insert(ModRowKey::new(fi, r));
                    }
                }
            }
        }
    }

    /// Shift file-index-keyed UI tracking sets upward after inserting a new
    /// file at `insert_pos`.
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
        // Deferred layouts (flat rows and hunk starts) are not rebuilt until
        // later, so their file indices must follow the insert as well.
        for fr in &mut self.flat {
            if fr.file_idx >= insert_pos {
                fr.file_idx += 1;
            }
        }
        for hs in &mut self.hunk_starts {
            if hs.file >= insert_pos {
                hs.file += 1;
            }
        }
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
    /// file at `removed_pos`.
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

    pub fn reload(&mut self, mut output: PipelineOutput) {
        let snapshot = self.capture_cursor_snapshot();
        let old_collapsed_paths: HashSet<PathBuf> = self
            .collapsed_files
            .iter()
            .filter_map(|&fi| self.output.files.get(fi).map(|f| f.path.clone()))
            .collect();
        let old_paths: HashSet<PathBuf> =
            self.output.files.iter().map(|f| f.path.clone()).collect();

        output
            .files
            .sort_by(|a, b| crate::file_browser::cmp_tree_path(&a.path, &b.path));

        self.collapsed_files.clear();
        for (fi, f) in output.files.iter().enumerate() {
            if old_collapsed_paths.contains(&f.path)
                || (!old_paths.contains(&f.path) && Self::should_default_collapse(f))
            {
                self.collapsed_files.insert(fi);
            }
        }
        self.expanded_mods.clear();
        self.loading_files.clear();
        self.loading_gate = None;
        self.auto_scroll_on_load = None;
        self.file_browser_last_synced_file = None;

        self.base_output = output.clone();
        self.left_output = None;
        self.right_output = None;
        // Preserve the active projection mode across reloads: re-project
        // from the freshly loaded master output instead of dropping to
        // unified.
        self.sync_output_alias();
        let init_w = crate::types::LineNumTracking::compute_width(0, self.explicit_line_num_width);
        self.old_line_num = crate::types::LineNumTracking::new(0, init_w);
        self.new_line_num = crate::types::LineNumTracking::new(0, init_w);
        if self.output.files.is_empty() {
            self.flat.clear();
            self.hunk_starts.clear();
            self.hunk_meta.clear();
            self.bump_content();
            return;
        }

        if self.expand_mods == Some(true) {
            self.populate_all_expanded_mods();
        }
        self.rebuild_flat_preserving_snapshot(&snapshot);
        self.recalculate_line_num_width();
        self.refresh_search_matches();
    }

    /// Update or remove specific files in `self.output.files` without reloading
    /// unaffected files across the entire repository.
    pub fn reload_files(&mut self, mut updated_files: Vec<OutputFile>, checked_paths: &[PathBuf]) {
        let snapshot = self.capture_cursor_snapshot();

        for path in checked_paths {
            if let Some(pos) = updated_files.iter().position(|f| &f.path == path) {
                let new_file = updated_files.swap_remove(pos);
                if let Some(fi) = self.output.files.iter().position(|f| &f.path == path) {
                    self.output.files[fi] = new_file;
                } else {
                    let insert_pos = self
                        .output
                        .files
                        .binary_search_by(|f| crate::file_browser::cmp_tree_path(&f.path, path))
                        .unwrap_or_else(|pos| pos);
                    self.shift_file_indices_after_insert(insert_pos);
                    if Self::should_default_collapse(&new_file) {
                        self.collapsed_files.insert(insert_pos);
                    }
                    self.output.files.insert(insert_pos, new_file);
                }
            } else if let Some(fi) = self.output.files.iter().position(|f| &f.path == path) {
                self.output.files.remove(fi);
                self.shift_file_indices_after_remove(fi);
            }
        }

        if self.output.files.is_empty() {
            self.flat.clear();
            self.hunk_starts.clear();
            self.hunk_meta.clear();
            self.bump_content();
            return;
        }

        if self.expand_mods == Some(true) {
            self.populate_all_expanded_mods();
        }
        self.rebuild_flat_preserving_snapshot(&snapshot);
        self.recalculate_line_num_width();
        self.refresh_search_matches();
    }

    /// Replace an existing file in `self.output.files` or insert a new file in
    /// files-first tree order, rebuilding flat rows while maintaining the
    /// cursor at `snapshot`.
    pub fn replace_or_insert_file(&mut self, file: OutputFile, snapshot: &CursorSnapshot) {
        self.record_stream_activity();
        let path = file.path.clone();
        if let Some(pos) = self.output.files.iter().position(|f| f.path == path) {
            self.output.files[pos] = file;
        } else {
            let insert_pos = self
                .output
                .files
                .binary_search_by(|f| crate::file_browser::cmp_tree_path(&f.path, &path))
                .unwrap_or_else(|pos| pos);
            self.shift_file_indices_after_insert(insert_pos);
            if Self::should_default_collapse(&file) {
                self.collapsed_files.insert(insert_pos);
            }
            self.output.files.insert(insert_pos, file);
        }
        if self.expand_mods == Some(true) {
            self.populate_all_expanded_mods();
        }
        self.rebuild_flat_preserving_snapshot(snapshot);
        self.recalculate_line_num_width();
        self.refresh_search_matches();
    }

    /// Streaming variant of [`Self::replace_or_insert_file`] for reload: update
    /// or insert `file` in `output.files` without rebuilding flat rows. Call
    /// [`Self::finish_staged_reload`] once after staging a batch so the flat
    /// layout is rebuilt only once instead of once per file.
    pub fn stage_reloaded_file(&mut self, file: OutputFile) {
        self.record_stream_activity();
        let path = file.path.clone();
        if let Some(pos) = self.output.files.iter().position(|f| f.path == path) {
            let meta = Self::build_file_hunk_meta(&file);
            self.output.files[pos] = file;
            if pos < self.hunk_meta.len() {
                self.hunk_meta[pos] = meta;
            }
            return;
        }
        let insert_pos = self
            .output
            .files
            .binary_search_by(|f| crate::file_browser::cmp_tree_path(&f.path, &path))
            .unwrap_or_else(|pos| pos);
        self.shift_file_indices_after_insert(insert_pos);
        if Self::should_default_collapse(&file) {
            self.collapsed_files.insert(insert_pos);
        }
        let meta = Self::build_file_hunk_meta(&file);
        self.hunk_meta.insert(insert_pos, meta);
        self.output.files.insert(insert_pos, file);
        self.sync_file_notes(insert_pos);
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

    /// Retain only files whose paths are present in `seen`, keeping index-keyed
    /// tracking sets synchronized and restoring the cursor at `snapshot`.
    pub fn retain_files_preserving_snapshot(
        &mut self,
        seen: &HashSet<PathBuf>,
        snapshot: &CursorSnapshot,
    ) {
        let mut idx = self.output.files.len();
        while idx > 0 {
            idx -= 1;
            if !seen.contains(&self.output.files[idx].path) {
                self.output.files.remove(idx);
                self.shift_file_indices_after_remove(idx);
            }
        }
        if self.output.files.is_empty() {
            let empty_out = PipelineOutput {
                files: Vec::new(),
                branch: self.output.branch.clone(),
                untracked_skipped: self.output.untracked_skipped.clone(),
            };
            self.reload(empty_out);
        } else {
            self.rebuild_flat_preserving_snapshot(snapshot);
        }
    }

    /// Drop all current diff output and state back to a clean starting baseline
    /// to prepare for streaming reload.
    pub fn reset_for_streaming_reload(&mut self) {
        self.base_output.files.clear();
        self.base_output.branch.clear();
        self.base_output.untracked_skipped.clear();
        self.output.files.clear();
        self.output.branch.clear();
        self.output.untracked_skipped.clear();
        self.left_output = None;
        self.right_output = None;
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
