use crate::{
    app::{ActiveFileChange, AppState},
    core::wire::OutputFile,
};

impl AppState {
    pub fn append_file(&mut self, file: OutputFile) {
        self.record_stream_activity();
        let snapshot = self.capture_cursor_snapshot();
        let was_empty = self.active_output().files.is_empty();
        let (_base_idx, active_change) = self.upsert_base_file_with_change(file);
        self.apply_active_file_change(active_change);
        if self.expand_mods == Some(true) {
            self.populate_all_expanded_mods();
        }
        self.rebuild_flat_preserving_snapshot(&snapshot);
        self.recalculate_line_num_width();
        if was_empty
            && let Some(pos) = self
                .flat
                .iter()
                .position(|r| Self::flat_coord(self.active_output(), self.raw_diff, r).is_some())
        {
            self.row_idx = pos;
            self.vis_line = 0;
        }
        if let ActiveFileChange::Inserted(fi) | ActiveFileChange::Replaced(fi) = active_change {
            self.on_streamed_file_arrived_for_search(fi);
        }
    }

    /// Stage one streamed file into `base_output` (and any cached projections)
    /// while updating file-index-keyed tracking sets. The caller must invoke
    /// [`Self::finish_staged_reload`] (or
    /// [`Self::rebuild_flat_preserving_snapshot`]) once immediately after the
    /// batch so `flat`, `hunk_starts`, and `hunk_meta` remain strictly
    /// consistent with [`Self::active_output`].
    pub fn stage_streamed_file(&mut self, file: OutputFile) {
        self.stage_reloaded_file(file);
    }
}
