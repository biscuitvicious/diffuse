//! Projection cache and active-output coordination for `AppState`.
//!
//! `base_output` is the sole mutated source of truth for file additions,
//! replacements, removals, notes, and memory releases. Derived `left_output`
//! and `right_output` caches are synchronized by path and never overwrite
//! `base_output`.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use super::AppState;
use crate::{
    core::wire::{OutputFile, PipelineOutput},
    types::{ProjectionMode, ViewMode},
};

/// Outcome of a `base_output` file mutation projected onto `active_output()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ActiveFileChange {
    Unchanged,
    Replaced(usize),
    Inserted(usize),
    Removed(usize),
}

impl AppState {
    /// Effective display mode currently rendered in the diff viewport.
    #[inline]
    #[must_use]
    pub fn view_mode(&self) -> ViewMode {
        ViewMode::from_flags(self.raw_diff, self.side_by_side, self.projection_mode)
    }

    /// Whether modification row expansion is permitted in the active view mode.
    #[inline]
    #[must_use]
    pub fn allows_mod_expansion(&self) -> bool {
        self.view_mode().allows_mod_expansion()
    }

    /// Effective projection mode currently active on screen (`Unified` whenever
    /// raw diff or side-by-side layout overrides projection).
    #[inline]
    #[must_use]
    pub fn effective_projection_mode(&self) -> ProjectionMode {
        match self.view_mode() {
            ViewMode::ProjectLeft => ProjectionMode::Left,
            ViewMode::ProjectRight => ProjectionMode::Right,
            ViewMode::RawDiff | ViewMode::SideBySide | ViewMode::Unified => ProjectionMode::Unified,
        }
    }

    /// Returns whether `active_output()` currently points at `base_output`.
    #[inline]
    pub(crate) fn active_is_base(&self) -> bool {
        self.effective_projection_mode() == ProjectionMode::Unified
    }

    /// Collect the paths of all currently collapsed files in `active_output()`.
    pub(crate) fn collapsed_paths(&self) -> HashSet<PathBuf> {
        self.collapsed_files
            .iter()
            .filter_map(|&fi| self.active_output().files.get(fi).map(|f| f.path.clone()))
            .collect()
    }

    /// Reconstruct `collapsed_files` for the current `active_output()` while
    /// preserving any manually collapsed paths from `prev_collapsed`.
    pub(crate) fn restore_collapsed_paths(&mut self, prev_collapsed: &HashSet<PathBuf>) {
        self.collapsed_files = self
            .active_output()
            .files
            .iter()
            .enumerate()
            .filter_map(|(fi, f)| prev_collapsed.contains(&f.path).then_some(fi))
            .collect();
    }

    /// Ensure the cached projection for the currently active view mode is
    /// populated so [`Self::active_output`] never falls back to a mismatched
    /// output.
    pub(crate) fn ensure_active_projection(&mut self) {
        match self.effective_projection_mode() {
            ProjectionMode::Unified => {}
            ProjectionMode::Left => {
                if self.left_output.is_none() {
                    self.left_output =
                        Some(self.base_output.project_left_slim(self.visual_context));
                }
            }
            ProjectionMode::Right => {
                if self.right_output.is_none() {
                    self.right_output =
                        Some(self.base_output.project_right_slim(self.visual_context));
                }
            }
        }
    }

    /// Re-project a single file (identified by `path`) into any currently
    /// cached projection outputs (`left_output` / `right_output`) after that
    /// file changed in `base_output`. Returns the resulting change to the
    /// currently active projection cache (if any).
    pub(crate) fn reproject_file_in_caches(&mut self, path: &Path) -> ActiveFileChange {
        let base_file = self.base_output.files.iter().find(|f| f.path == path);
        let ctx = self.visual_context;
        let sync_cache = |cache: &mut Option<PipelineOutput>, left: bool| -> ActiveFileChange {
            let Some(out) = cache.as_mut() else {
                return ActiveFileChange::Unchanged;
            };
            let projected = base_file.and_then(|f| {
                if left {
                    f.project_left_slim(ctx)
                } else {
                    f.project_right_slim(ctx)
                }
            });
            match (out.files.iter().position(|f| f.path == path), projected) {
                (Some(pos), Some(file)) => {
                    out.files[pos] = file;
                    ActiveFileChange::Replaced(pos)
                }
                (Some(pos), None) => {
                    out.files.remove(pos);
                    ActiveFileChange::Removed(pos)
                }
                (None, Some(file)) => {
                    let insert_pos = out
                        .files
                        .binary_search_by(|f| crate::file_browser::cmp_tree_path(&f.path, path))
                        .unwrap_or_else(|p| p);
                    out.files.insert(insert_pos, file);
                    ActiveFileChange::Inserted(insert_pos)
                }
                (None, None) => ActiveFileChange::Unchanged,
            }
        };
        let left_change = sync_cache(&mut self.left_output, true);
        let right_change = sync_cache(&mut self.right_output, false);
        match self.effective_projection_mode() {
            ProjectionMode::Unified => ActiveFileChange::Unchanged,
            ProjectionMode::Left => left_change,
            ProjectionMode::Right => right_change,
        }
    }

    /// Release rendered memory for `path` across `base_output` and any cached
    /// projections containing that path.
    pub(crate) fn release_file_memory_in_caches(&mut self, path: &Path) {
        if let Some(f) = self.base_output.files.iter_mut().find(|f| f.path == path) {
            f.release_rendered_memory();
        }
        for cache in [&mut self.left_output, &mut self.right_output] {
            if let Some(out) = cache.as_mut()
                && let Some(f) = out.files.iter_mut().find(|f| f.path == path)
            {
                f.release_rendered_memory();
            }
        }
    }

    /// Propagate note list and counts from `base_output.files[base_idx]` to any
    /// cached projection entry with the same path.
    pub(crate) fn propagate_notes_to_caches(&mut self, base_idx: usize) {
        let Some(f) = self.base_output.files.get(base_idx) else {
            return;
        };
        let path = &f.path;
        for cache in [&mut self.left_output, &mut self.right_output] {
            if let Some(out) = cache.as_mut()
                && let Some(cf) = out.files.iter_mut().find(|x| &x.path == path)
            {
                cf.counts.notes = f.counts.notes;
                cf.counts.in_progress_notes = f.counts.in_progress_notes;
                cf.counts.resolved_notes = f.counts.resolved_notes;
                cf.notes = f.notes.clone();
            }
        }
    }

    /// The single canonical pipeline output for rendering, navigation, flat
    /// layout, geometry, search, and notes display.
    ///
    /// Side-by-side, raw diff, and `Unified` mode return `base_output`.
    /// `Left` / `Right` return their cached projection, panicking immediately
    /// if the invariant that `ensure_active_projection()` was called was
    /// violated.
    #[must_use]
    pub fn active_output(&self) -> &PipelineOutput {
        match self.effective_projection_mode() {
            ProjectionMode::Unified => &self.base_output,
            ProjectionMode::Left => self
                .left_output
                .as_ref()
                .expect("Left projection cache must be populated while Left mode is active"),
            ProjectionMode::Right => self
                .right_output
                .as_ref()
                .expect("Right projection cache must be populated while Right mode is active"),
        }
    }

    /// Mutable access to the active pipeline output (for context expansion and
    /// reset in the currently displayed projection).
    pub(crate) fn active_output_mut(&mut self) -> &mut PipelineOutput {
        match self.effective_projection_mode() {
            ProjectionMode::Unified => &mut self.base_output,
            ProjectionMode::Left => self
                .left_output
                .as_mut()
                .expect("Left projection cache must be populated while Left mode is active"),
            ProjectionMode::Right => self
                .right_output
                .as_mut()
                .expect("Right projection cache must be populated while Right mode is active"),
        }
    }

    /// Split borrows for the active file at `fi` (mutable) and its matching
    /// master entry in `base_output` (immutable, holding `old_content`,
    /// `new_content`, and `content_runs` omitted from slim projections).
    pub(crate) fn active_file_mut_and_source(
        &mut self,
        fi: usize,
    ) -> Option<(&mut OutputFile, Option<&OutputFile>)> {
        match self.effective_projection_mode() {
            ProjectionMode::Unified => Some((self.base_output.files.get_mut(fi)?, None)),
            ProjectionMode::Left => {
                let f = self
                    .left_output
                    .as_mut()
                    .expect("Left projection cache must be populated while Left mode is active")
                    .files
                    .get_mut(fi)?;
                let src = self.base_output.files.iter().find(|bf| bf.path == f.path);
                Some((f, src))
            }
            ProjectionMode::Right => {
                let f = self
                    .right_output
                    .as_mut()
                    .expect("Right projection cache must be populated while Right mode is active")
                    .files
                    .get_mut(fi)?;
                let src = self.base_output.files.iter().find(|bf| bf.path == f.path);
                Some((f, src))
            }
        }
    }

    /// Returns the index in `self.active_output().files` corresponding to
    /// `path`.
    #[must_use]
    pub(crate) fn active_file_idx_for_path(&self, path: &Path) -> Option<usize> {
        self.active_output()
            .files
            .iter()
            .position(|f| f.path == path)
    }

    /// Synchronize review notes onto `file`, upsert it into
    /// `self.base_output.files` in tree order, and re-project into any cached
    /// projections **once**. Returns `(base_idx, active_change)`.
    pub(crate) fn upsert_base_file_with_change(
        &mut self,
        mut file: OutputFile,
    ) -> (usize, ActiveFileChange) {
        let path = file.path.clone();
        Self::sync_notes_on_file(
            &mut file,
            &self.notes,
            self.spec.repo_key(),
            self.spec.rev_key(),
        );
        let (base_idx, base_change) = match self
            .base_output
            .files
            .binary_search_by(|f| crate::file_browser::cmp_tree_path(&f.path, &path))
        {
            Ok(pos) => {
                self.base_output.files[pos] = file;
                (pos, ActiveFileChange::Replaced(pos))
            }
            Err(pos) => {
                self.base_output.files.insert(pos, file);
                (pos, ActiveFileChange::Inserted(pos))
            }
        };
        let cache_change = self.reproject_file_in_caches(&path);
        let active_change = if self.active_is_base() {
            base_change
        } else {
            cache_change
        };
        (base_idx, active_change)
    }

    /// Remove the file matching `path` from `self.base_output` and any cached
    /// projections. Returns the change reflected in `active_output()`.
    pub(crate) fn remove_base_file(&mut self, path: &Path) -> ActiveFileChange {
        let Some(pos) = self.base_output.files.iter().position(|f| f.path == path) else {
            return ActiveFileChange::Unchanged;
        };
        self.base_output.files.remove(pos);
        let cache_change = self.reproject_file_in_caches(path);
        if self.active_is_base() {
            ActiveFileChange::Removed(pos)
        } else {
            cache_change
        }
    }

    /// Synchronize metadata (`branch`, `untracked_skipped`) onto `base_output`
    /// and any cached projections.
    pub(crate) fn set_stream_metadata(&mut self, branch: String, untracked_skipped: Vec<PathBuf>) {
        for cache in [&mut self.left_output, &mut self.right_output] {
            if let Some(out) = cache.as_mut() {
                out.branch = branch.clone();
                out.untracked_skipped = untracked_skipped.clone();
            }
        }
        self.base_output.branch = branch;
        self.base_output.untracked_skipped = untracked_skipped;
    }
}

#[cfg(test)]
mod tests {
    use crate::app::{AppState, temp_notes_path};

    #[test]
    fn projection_toggle_from_side_by_side_switches_cleanly() {
        let diff = "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ a/a.rs
@@ -1,3 +1,3 @@
 fn main() {
-    let x = 1;
+    let x = 2;
 }
";
        let out = crate::core::pipeline::run_pipeline_full(
            diff,
            None,
            None,
            crate::core::PipelineOptions::default(),
        );
        let mut state = AppState::new(
            out,
            "repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        assert_eq!(state.view_mode(), crate::types::ViewMode::Unified);
        assert_eq!(state.view_mode().badge(), "unified diff");

        // Ctrl+r -> | -> Ctrl+r must immediately land in ProjectRight (never
        // stuck in side-by-side).
        state.toggle_projection_right();
        assert_eq!(state.view_mode(), crate::types::ViewMode::ProjectRight);
        assert_eq!(state.view_mode().badge(), "right projection");
        assert_eq!(state.old_line_num.width, 0, "old gutter hidden in right");
        assert!(state.new_line_num.width > 0, "new gutter visible in right");
        assert_eq!(
            state.active_output().files[0].hunks[0].rows[1].old_line,
            Some(2),
            "old_line metadata preserved on projected rows"
        );

        state.toggle_side_by_side();
        assert_eq!(state.view_mode(), crate::types::ViewMode::SideBySide);
        assert_eq!(state.view_mode().badge(), "side by side diff");
        assert_eq!(
            state.projection_mode,
            crate::types::ProjectionMode::Unified,
            "entering side-by-side clears stale projection_mode"
        );

        state.toggle_projection_right();
        assert_eq!(state.view_mode(), crate::types::ViewMode::ProjectRight);

        state.toggle_projection_left();
        assert_eq!(state.view_mode(), crate::types::ViewMode::ProjectLeft);
        assert_eq!(state.view_mode().badge(), "left projection");
        assert!(state.old_line_num.width > 0, "old gutter visible in left");
        assert_eq!(state.new_line_num.width, 0, "new gutter hidden in left");
        assert_eq!(
            state.active_output().files[0].hunks[0].rows[1].new_line,
            Some(2),
            "new_line metadata preserved on projected rows"
        );

        // Exiting projection restores the prior explicit side-by-side mode.
        state.toggle_projection_left();
        assert_eq!(state.view_mode(), crate::types::ViewMode::SideBySide);

        // On a wide auto-split terminal (`explicit_side_by_side == None`),
        // entering and exiting projection returns to side-by-side; a resize
        // while projected does not kick out of projection.
        state.explicit_side_by_side = None;
        state.terminal_width = 220;
        state.adapt_side_by_side_to_width(220);
        assert_eq!(state.view_mode(), crate::types::ViewMode::SideBySide);
        state.toggle_projection_right();
        assert_eq!(state.view_mode(), crate::types::ViewMode::ProjectRight);
        state.adapt_side_by_side_to_width(220);
        assert_eq!(state.view_mode(), crate::types::ViewMode::ProjectRight);
        state.toggle_projection_right();
        assert_eq!(state.view_mode(), crate::types::ViewMode::SideBySide);

        // On a narrow auto terminal, exiting projection returns to unified.
        state.terminal_width = 100;
        state.adapt_side_by_side_to_width(100);
        assert_eq!(state.view_mode(), crate::types::ViewMode::Unified);
        state.toggle_projection_left();
        assert_eq!(state.view_mode(), crate::types::ViewMode::ProjectLeft);
        state.toggle_projection_left();
        assert_eq!(state.view_mode(), crate::types::ViewMode::Unified);

        // Initializing directly into a projection mode hides the irrelevant
        // gutter and clears side-by-side/raw overrides immediately.
        let projected_left = AppState::new(
            crate::core::pipeline::run_pipeline_full(
                diff,
                None,
                None,
                crate::core::PipelineOptions::default(),
            ),
            "repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        )
        .with_explicit_side_by_side(Some(true))
        .with_projection_mode(crate::types::ProjectionMode::Left);
        assert_eq!(
            projected_left.view_mode(),
            crate::types::ViewMode::ProjectLeft
        );
        assert!(projected_left.old_line_num.width > 0);
        assert_eq!(projected_left.new_line_num.width, 0);
    }

    #[test]
    fn note_callout_stays_anchored_in_projection_modes() {
        use diffuse_core::notes::{DiffCoord, LineHash, NoteLocation, NoteStatus, ReviewNote};
        let diff = "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ a/a.rs
@@ -1,3 +1,3 @@
 fn main() {
-    let x = 1;
+    let x = 2;
 }
";
        let out = crate::core::pipeline::run_pipeline_full(
            diff,
            None,
            None,
            crate::core::PipelineOptions::default(),
        );
        let mod_row = out.files[0]
            .iter_rows()
            .find(|r| r.kind == crate::core::parse::RowKind::Mod)
            .expect("mod row")
            .clone();
        let mut state = AppState::new(
            out,
            "repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        let note = ReviewNote {
            id: "n1".into(),
            file: std::path::PathBuf::from("a.rs"),
            location: NoteLocation::Line {
                coord: DiffCoord::from_row(&mod_row).unwrap(),
            },
            text: "check this".into(),
            created_at: 0,
            content_hash: LineHash::of_rows(std::slice::from_ref(&mod_row)),
            status: NoteStatus::Open,
            original_source_rows: vec![mod_row],
        };

        for mode in [
            crate::types::ProjectionMode::Unified,
            crate::types::ProjectionMode::Left,
            crate::types::ProjectionMode::Right,
        ] {
            state.set_projection_mode(mode);
            let target = state.note_target_row(0, &note);
            let banner = state.first_row_of_file(0);
            assert_ne!(
                target, banner,
                "note should stay anchored to mod row in {mode:?}"
            );
        }
    }

    #[test]
    fn unloaded_file_dropped_by_projection_on_load_cleans_up_deterministically() {
        use diffuse_core::wire::FileLoadState;
        let diff = "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ a/a.rs
@@ -1,3 +1,3 @@
 fn a() {
-    let x = 1;
+    let x = 2;
 }
diff --git a/b.rs b/b.rs
--- a/b.rs
+++ b/b.rs
@@ -1,3 +1,3 @@
 fn b() {
-    let y = 1;
+    let y = 2;
 }
diff --git a/c.rs b/c.rs
--- a/c.rs
+++ b/c.rs
@@ -1,3 +1,3 @@
 fn c() {
-    let z = 1;
+    let z = 2;
 }
";
        let out = crate::core::pipeline::run_pipeline_full(
            diff,
            None,
            None,
            crate::core::PipelineOptions::default(),
        );
        let mut state = AppState::new(
            out,
            "repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        // Mark a.rs unloaded with a raw_source that only contains an addition
        // (no dels/mods), and collapse c.rs.
        let add_only_diff = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ a/a.rs\n@@ -1,1 +1,2 @@\n fn a() {}\n+fn added() {}\n";
        let add_only_file = crate::core::pipeline::run_pipeline_full(
            add_only_diff,
            None,
            None,
            crate::core::PipelineOptions::default(),
        )
        .files
        .remove(0);

        state.toggle_file_collapse(0); // collapses a.rs and releases memory
        assert_eq!(
            state.base_output.files[0].load_state,
            FileLoadState::Unloaded
        );
        state.base_output.files[0].raw_source = Some(diffuse_core::wire::RawFileSource::Raw {
            path: "a.rs".into(),
            diff: std::sync::Arc::new(add_only_diff.to_string()),
            new_content: None,
            old_content: None,
        });
        state.toggle_file_collapse(2); // c.rs collapsed at index 2
        state.toggle_projection_left();
        assert_eq!(state.active_output().files.len(), 3);
        assert!(state.collapsed_files.contains(&2));

        // Expanding/loading a.rs yields add-only content -> dropped from Left.
        // c.rs must shift cleanly from index 2 to index 1.
        state.finish_on_demand_expand(0, add_only_file.clone());
        assert_eq!(state.active_output().files.len(), 2);
        assert!(state.collapsed_files.contains(&1));
        assert!(!state.collapsed_files.contains(&2));
        for fr in &state.flat {
            let _ = state.row_of(fr);
        }

        // Verify sync path performs the exact same deterministic cleanup.
        let mut state_sync = AppState::new(
            crate::core::pipeline::run_pipeline_full(
                diff,
                None,
                None,
                crate::core::PipelineOptions::default(),
            ),
            "repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        state_sync.toggle_file_collapse(0);
        state_sync.base_output.files[0].raw_source = Some(diffuse_core::wire::RawFileSource::Raw {
            path: "a.rs".into(),
            diff: std::sync::Arc::new(add_only_diff.to_string()),
            new_content: None,
            old_content: None,
        });
        state_sync.toggle_file_collapse(2);
        state_sync.toggle_projection_left();
        assert_eq!(state_sync.active_output().files.len(), 3);
        state_sync.ensure_file_loaded_sync(0);
        assert_eq!(state_sync.active_output().files.len(), 2);
        assert!(state_sync.collapsed_files.contains(&1));
        assert!(!state_sync.collapsed_files.contains(&2));
        for fr in &state_sync.flat {
            let _ = state_sync.row_of(fr);
        }
    }
}
