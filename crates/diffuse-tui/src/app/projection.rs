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
