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
                search.active = search.matches.len().checked_sub(1);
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
        self.pending_file_jump = None;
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
        self.pending_file_jump = None;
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
            self.refresh_search_matches();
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
            self.refresh_search_matches();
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
        self.refresh_search_matches();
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
        self.pending_file_jump = None;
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

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use crate::{
        app::{AppState, temp_notes_path},
        core::{
            PipelineOptions,
            wire::{OutputFile, PipelineOutput},
        },
    };

    #[test]
    fn test_reset_for_streaming_reload() {
        let diff = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,2 @@\n-fn one() {}\n+fn one_mod() {}\n";
        let new_content = [(PathBuf::from("a.rs"), "fn one_mod() {}\n".to_string())]
            .into_iter()
            .collect();
        let out = crate::core::pipeline::run_pipeline_full(
            diff,
            Some(new_content),
            None,
            PipelineOptions::default(),
        );
        let mut state = AppState::new(
            out,
            "test".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        assert_eq!(state.base_output.files.len(), 1);
        assert!(!state.flat.is_empty());
        assert!(!state.hunk_starts.is_empty());

        state.reset_for_streaming_reload();

        assert!(state.base_output.files.is_empty());
        assert!(state.flat.is_empty());
        assert!(state.hunk_starts.is_empty());
        assert!(state.hunk_meta.is_empty());
        assert!(state.collapsed_files.is_empty());
        assert_eq!(state.row_idx, 0);
        assert_eq!(state.vis_line, 0);
        assert_eq!(state.scroll, 0);
        assert_eq!(state.col_offset, 0);
        assert!(state.is_streaming);
        assert!(state.last_stream_activity.is_some());
    }

    #[test]
    fn test_reload_files_preserves_cursor_and_screen_position() {
        let diff = "diff --git a/file1.rs b/file1.rs\n--- a/file1.rs\n+++ b/file1.rs\n@@ -1,1 +1,1 @@\n-fn one() {}\n+fn one_mod() {}\ndiff --git a/file2.rs b/file2.rs\n--- a/file2.rs\n+++ b/file2.rs\n@@ -1,1 +1,1 @@\n-fn two() {}\n+fn two_mod() {}\n";
        let new_content = [
            (PathBuf::from("file1.rs"), "fn one_mod() {}\n".to_string()),
            (PathBuf::from("file2.rs"), "fn two_mod() {}\n".to_string()),
        ]
        .into_iter()
        .collect();

        let out = crate::core::pipeline::run_pipeline_full(
            diff,
            Some(new_content),
            None,
            PipelineOptions::default(),
        );
        let mut state = AppState::new(
            out,
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        state.viewport_height = 3;
        state.terminal_width = 80;
        state.last_content_width = 80;

        // Navigate to file2.rs and set cursor and scroll
        state.next_file();
        assert_eq!(state.current_file().unwrap().path, Path::new("file2.rs"));
        state.scroll = 2; // Simulate being scrolled down 2 lines

        let snapshot = state.capture_cursor_snapshot();
        assert_eq!(snapshot.file_path, Path::new("file2.rs"));

        // Simulate reloading file1.rs only
        let updated_file1_diff = "diff --git a/file1.rs b/file1.rs\n--- a/file1.rs\n+++ b/file1.rs\n@@ -1,1 +1,1 @@\n-fn one() {}\n+fn one_v2() {}\n";
        let updated_file1_content = [(PathBuf::from("file1.rs"), "fn one_v2() {}\n".to_string())]
            .into_iter()
            .collect();
        let updated_out = crate::core::pipeline::run_pipeline_full(
            updated_file1_diff,
            Some(updated_file1_content),
            None,
            PipelineOptions::default(),
        );

        state.reload_files(updated_out.files, &[PathBuf::from("file1.rs")]);

        // Cursor must still be on file2.rs at the same screen Y position!
        assert_eq!(state.current_file().unwrap().path, Path::new("file2.rs"));
        let current_screen_y = state.cursor_visual_line().saturating_sub(state.scroll);
        assert_eq!(
            current_screen_y, snapshot.screen_y,
            "screen Y position must be preserved after reload"
        );
    }

    #[test]
    fn test_replace_or_insert_file_preserves_cursor() {
        let diff = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,2 @@\n-fn one() {}\n+fn one_mod() {}\n";
        let new_content = [(PathBuf::from("a.rs"), "fn one_mod() {}\n".to_string())]
            .into_iter()
            .collect();
        let out = crate::core::pipeline::run_pipeline_full(
            diff,
            Some(new_content),
            None,
            PipelineOptions::default(),
        );
        let mut state = AppState::new(
            out,
            "test".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        state.row_idx = 1;
        let snapshot = state.capture_cursor_snapshot();

        // Replace file in-place
        let same_file = state.base_output.files[0].clone();
        state.replace_or_insert_file(same_file, &snapshot);
        assert_eq!(state.row_idx, 1);
        assert_eq!(state.base_output.files.len(), 1);
    }

    #[test]
    fn test_reload_insert_remove_retain_and_on_demand_preserve_tree_order_and_indices() {
        use std::collections::HashSet;

        let make_file = |path: &str, status: crate::core::parse::FileStatus| OutputFile {
            path: PathBuf::from(path),
            status,
            ..OutputFile::default()
        };

        // Start with a file inside a directory, then slot a root file ahead via
        // replace_or_insert_file and verify files-first ordering + index
        // shifting.
        let initial = PipelineOutput {
            files: vec![
                make_file("dir/sub/z.rs", crate::core::parse::FileStatus::Modified),
                make_file("dir/a.rs", crate::core::parse::FileStatus::Modified),
            ],
            branch: "main".into(),
            untracked_skipped: Vec::new(),
        };
        let mut state = AppState::new(
            initial,
            "test".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        // Initial from_spec sorts files-first: dir/a.rs before dir/sub/z.rs.
        let paths = |s: &AppState| -> Vec<String> {
            s.base_output
                .files
                .iter()
                .map(|f| f.path.to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(paths(&state), vec!["dir/a.rs", "dir/sub/z.rs"]);

        state.collapsed_files.insert(1); // dir/sub/z.rs
        state.loading_files.insert(1);
        state.auto_scroll_on_load = Some((1, 0, 0));
        state.file_browser_last_synced_file = Some(1);

        let snap = state.capture_cursor_snapshot();
        state.replace_or_insert_file(
            make_file("README.md", crate::core::parse::FileStatus::Modified),
            &snap,
        );
        assert_eq!(paths(&state), vec!["README.md", "dir/a.rs", "dir/sub/z.rs"]);
        assert!(state.collapsed_files.contains(&2));
        assert!(state.loading_files.contains(&2));
        assert_eq!(state.auto_scroll_on_load, Some((2, 0, 0)));
        assert_eq!(state.file_browser_last_synced_file, Some(2));

        // Async on-demand expand arriving with the old pre-insert index `1`
        // still resolves by path to live index `2`.
        state.finish_on_demand_expand(
            1,
            make_file("dir/sub/z.rs", crate::core::parse::FileStatus::Modified),
        );
        assert!(!state.loading_files.contains(&2));
        assert_eq!(state.base_output.files[2].path, Path::new("dir/sub/z.rs"));

        // reload_files inserts a root file and removes dir/a.rs, shifting
        // indices.
        state.collapsed_files.insert(2);
        state.file_browser_last_synced_file = Some(2);
        state.reload_files(
            vec![make_file(
                "AGENTS.md",
                crate::core::parse::FileStatus::Untracked,
            )],
            &[PathBuf::from("AGENTS.md"), PathBuf::from("dir/a.rs")],
        );
        assert_eq!(
            paths(&state),
            vec!["AGENTS.md", "README.md", "dir/sub/z.rs"]
        );
        assert!(
            state.collapsed_files.contains(&0),
            "newly inserted untracked file collapses by default"
        );
        assert!(
            state.collapsed_files.contains(&2),
            "dir/sub/z.rs collapsed state remains attached after insert+remove"
        );

        // retain_files_preserving_snapshot drops AGENTS.md and shifts remaining
        // indices.
        let snap2 = state.capture_cursor_snapshot();
        let seen: HashSet<PathBuf> = ["README.md", "dir/sub/z.rs"]
            .into_iter()
            .map(PathBuf::from)
            .collect();
        state.retain_files_preserving_snapshot(&seen, &snap2);
        assert_eq!(paths(&state), vec!["README.md", "dir/sub/z.rs"]);
        assert!(state.collapsed_files.contains(&1));

        // Full reload sorts incoming pipeline output in files-first tree order
        // and preserves collapsed state by path.
        state.reload(PipelineOutput {
            files: vec![
                make_file("dir/sub/z.rs", crate::core::parse::FileStatus::Modified),
                make_file("README.md", crate::core::parse::FileStatus::Modified),
            ],
            branch: "main".into(),
            untracked_skipped: Vec::new(),
        });
        assert_eq!(paths(&state), vec!["README.md", "dir/sub/z.rs"]);
        assert!(state.collapsed_files.contains(&1));
    }

    #[test]
    fn test_remove_file_with_last_active_search_match_clears_active_without_overflow() {
        use crate::app::{SearchDirection, SearchMatch, SearchOrigin, SearchState};

        let make_file = |path: &str| OutputFile {
            path: PathBuf::from(path),
            status: "modified".into(),
            ..OutputFile::default()
        };
        let make_match = |file_idx: usize| SearchMatch {
            file_idx,
            hunk_idx: 0,
            row_in_hunk: 0,
            side: crate::app::SearchSide::Unified,
            pieces: vec![(0, 1)],
            old_line: None,
            new_line: Some(1),
            is_unloaded: false,
        };

        // Single file with the only active match -> removing it clears active without panic.
        let mut state = AppState::new(
            PipelineOutput {
                files: vec![make_file("only.rs")],
                branch: "main".into(),
                untracked_skipped: Vec::new(),
            },
            "test".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        let origin = SearchOrigin {
            row_idx: 0,
            vis_line: 0,
            scroll: 0,
        };
        let mut search = SearchState::new_prompt(SearchDirection::Forward, "a", origin);
        search.matches = vec![make_match(0)];
        search.active = Some(0);
        state.search = Some(search);

        state.shift_file_indices_after_remove(0);
        let s = state.search.as_ref().unwrap();
        assert!(s.matches.is_empty());
        assert_eq!(s.active, None);

        // Two files with one match each -> removing the second clamps active to 0.
        let mut search = SearchState::new_prompt(SearchDirection::Forward, "a", origin);
        search.matches = vec![make_match(0), make_match(1)];
        search.active = Some(1);
        state.search = Some(search);

        state.shift_file_indices_after_remove(1);
        let s = state.search.as_ref().unwrap();
        assert_eq!(s.matches.len(), 1);
        assert_eq!(s.active, Some(0));
    }
}
