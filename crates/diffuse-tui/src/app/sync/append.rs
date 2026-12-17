use crate::{
    app::AppState,
    core::wire::OutputFile,
    types::{FlatRow, HunkStart},
};

impl AppState {
    pub fn append_file(&mut self, file: OutputFile) {
        self.record_stream_activity();
        let insert_pos = self
            .output
            .files
            .binary_search_by(|f| crate::file_browser::cmp_tree_path(&f.path, &file.path))
            .unwrap_or_else(|pos| pos);

        if insert_pos < self.output.files.len() {
            let snapshot = self.capture_cursor_snapshot();
            self.shift_file_indices_after_insert(insert_pos);
            if Self::should_default_collapse(&file) {
                self.collapsed_files.insert(insert_pos);
            }
            if self.expand_mods == Some(true) {
                self.insert_expanded_mods_for_file(insert_pos, &file);
            }
            self.output.files.insert(insert_pos, file);
            self.sync_file_notes(insert_pos);
            self.rebuild_flat_preserving_snapshot(&snapshot);
            self.recalculate_line_num_width();
            self.on_streamed_file_arrived_for_search(insert_pos);
            return;
        }

        let fi = self.output.files.len();
        if Self::should_default_collapse(&file) {
            self.collapsed_files.insert(fi);
        }

        let is_collapsed = self.collapsed_files.contains(&fi);
        let meta = Self::build_file_hunk_meta(&file);
        self.hunk_meta.push(meta);

        if self.expand_mods == Some(true) {
            self.insert_expanded_mods_for_file(fi, &file);
        }

        let file_header_idx = self.flat.len();
        self.flat.push(FlatRow::file_header(fi));

        if !is_collapsed {
            if self.raw_diff {
                let hunks = if !file.raw_hunks.is_empty() {
                    &file.raw_hunks
                } else {
                    &file.hunks
                };
                for (hi, h) in hunks.iter().enumerate() {
                    self.flat.push(FlatRow::hunk_divider(fi, hi));
                    self.hunk_starts.push(HunkStart {
                        flat: self.flat.len() - 1,
                        file: fi,
                        hunk: hi,
                    });
                    for ri in 0..h.rows.len() {
                        self.flat.push(FlatRow::diff_row(fi, hi, ri));
                    }
                }
            } else if !file.rows.is_empty() {
                crate::app::flat::push_file_content_rows(
                    &mut self.flat,
                    fi,
                    &file,
                    &self.expanded_mods,
                );
                self.hunk_starts
                    .extend(Self::build_file_hunk_starts_for_file(
                        &self.flat,
                        fi,
                        &file,
                        file_header_idx,
                    ));
            } else {
                for (hi, h) in file.hunks.iter().enumerate() {
                    let hunk_start_flat = self.flat.len();
                    self.hunk_starts.push(HunkStart {
                        flat: hunk_start_flat,
                        file: fi,
                        hunk: hi,
                    });
                    crate::app::flat::push_hunk_rows(
                        &mut self.flat,
                        fi,
                        hi,
                        &h.rows,
                        0,
                        &self.expanded_mods,
                    );
                }
            }
            if !self.raw_diff && crate::app::flat::file_trailing_gap(&file) > 0 {
                let last_hi = file.hunks.len().saturating_sub(1);
                self.flat.push(FlatRow::bottom_gap(fi, last_hi));
            }
        }

        self.output.files.push(file);
        self.sync_file_notes(fi);
        self.recalculate_line_num_width();

        if self.flat.len() == 1
            && self.flat[0].is_file_header()
            && self.row_idx == 0
            && self.output.files.len() == 1
            && let Some(pos) = self
                .flat
                .iter()
                .position(|r| Self::flat_coord(&self.output, self.raw_diff, r).is_some())
        {
            self.row_idx = pos;
        }
        self.vis_line = 0;
        self.bump_content();
        self.on_streamed_file_arrived_for_search(fi);
    }

    /// Streaming variant of [`Self::append_file`]: inserts the file into
    /// `output.files` and updates tracking sets, hunk meta and notes, but
    /// defers flat-row construction and geometry rebuilds. The caller must
    /// invoke [`Self::rebuild_flat_preserving_snapshot`] (and
    /// [`Self::recalculate_line_num_width`]) once after staging a batch.
    /// This avoids the O(N^2) cost of rebuilding the flat list per file.
    pub fn stage_streamed_file(&mut self, file: OutputFile) {
        self.record_stream_activity();
        let _ts = std::time::Instant::now();
        let insert_pos = self
            .output
            .files
            .binary_search_by(|f| crate::file_browser::cmp_tree_path(&f.path, &file.path))
            .unwrap_or_else(|pos| pos);

        if insert_pos < self.output.files.len() {
            self.shift_file_indices_after_insert(insert_pos);
            if Self::should_default_collapse(&file) {
                self.collapsed_files.insert(insert_pos);
            }
            if self.expand_mods == Some(true) {
                self.insert_expanded_mods_for_file(insert_pos, &file);
            }
            let meta = Self::build_file_hunk_meta(&file);
            self.hunk_meta.insert(insert_pos, meta);
            self.output.files.insert(insert_pos, file);
            self.sync_file_notes(insert_pos);
            return;
        }

        let fi = self.output.files.len();
        if Self::should_default_collapse(&file) {
            self.collapsed_files.insert(fi);
        }

        if self.expand_mods == Some(true) {
            self.insert_expanded_mods_for_file(fi, &file);
        }

        let meta = Self::build_file_hunk_meta(&file);
        self.hunk_meta.push(meta);

        self.output.files.push(file);
        self.sync_file_notes(fi);
        self.on_streamed_file_arrived_for_search(fi);
    }
}
