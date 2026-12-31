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

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::{Path, PathBuf},
    };

    use crate::{
        app::{AppState, temp_notes_path},
        core::{
            PipelineOptions,
            streaming::stream_diff_pipeline,
            wire::{OutputFile, PipelineOutput},
        },
    };

    #[test]
    fn test_incremental_file_append_and_streaming_navigation() {
        let diff = "diff --git a/file1.rs b/file1.rs\n--- a/file1.rs\n+++ b/file1.rs\n@@ -1,1 +1,1 @@\n-fn one() {}\n+fn one_mod() {}\ndiff --git a/file2.rs b/file2.rs\n--- a/file2.rs\n+++ b/file2.rs\n@@ -1,1 +1,1 @@\n-fn two() {}\n+fn two_mod() {}\n";
        let new_content = [
            (PathBuf::from("file1.rs"), "fn one_mod() {}\n".to_string()),
            (PathBuf::from("file2.rs"), "fn two_mod() {}\n".to_string()),
        ]
        .into_iter()
        .collect();

        let consumer = stream_diff_pipeline(
            diff,
            Some(new_content),
            None,
            PipelineOptions::default(),
            Some(2),
        );

        let initial_output = PipelineOutput {
            files: Vec::new(),
            branch: "main".into(),
            untracked_skipped: Vec::new(),
        };

        let mut state = AppState::new(
            initial_output,
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        state.is_streaming = true;
        assert_eq!(state.base_output.files.len(), 0);

        let files: Vec<OutputFile> = consumer.collect();
        assert_eq!(files.len(), 2);

        // Ingest file 0
        state.append_file(files[0].clone());
        assert_eq!(state.base_output.files.len(), 1);
        assert_eq!(state.current_file_idx(), 0);
        assert_eq!(state.base_output.files[0].path, Path::new("file1.rs"));

        // Ingest file 1
        state.append_file(files[1].clone());
        assert_eq!(state.base_output.files.len(), 2);
        assert_eq!(state.base_output.files[1].path, Path::new("file2.rs"));

        // Navigate to next file
        state.next_file();
        assert_eq!(state.current_file_idx(), 1);
        assert_eq!(state.current_file().unwrap().path, Path::new("file2.rs"));

        // Navigate to prev file
        state.prev_file();
        assert_eq!(state.current_file_idx(), 0);
        assert_eq!(state.current_file().unwrap().path, Path::new("file1.rs"));
    }

    #[test]
    fn test_streaming_append_file_multi_hunk_with_gap() {
        let wire_path = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/golden/diffuse/pi-extension-rust-backend/expect/wire.jsonl"
        ));
        let Ok(jsonl_str) = fs::read_to_string(wire_path) else {
            return;
        };
        let files = crate::core::wire::jsonl::decode_jsonl_str(&jsonl_str).unwrap();
        let output = PipelineOutput {
            files,
            branch: String::new(),
            untracked_skipped: vec![],
        };

        // Simulate streaming: start with empty AppState and append files one by
        // one
        let mut empty_output = output.clone();
        empty_output.files.clear();
        let mut state = AppState::new(
            empty_output,
            "diffuse".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );

        for file in output.files {
            state.append_file(file);
        }

        // Find PLAN.md file index
        let fi = state
            .base_output
            .files
            .iter()
            .position(|f| f.path.to_string_lossy().contains("PLAN.md"))
            .expect("PLAN.md must exist");

        // Jump to PLAN.md
        let plan_file_row = state
            .flat
            .iter()
            .position(|fr| fr.file_idx == fi && fr.is_file_header())
            .expect("file header row for PLAN.md");
        state.jump_to_row(plan_file_row, false);

        let plan_hunks: Vec<_> = state
            .hunk_starts
            .iter()
            .filter(|hs| hs.file == fi)
            .collect();
        assert_eq!(
            plan_hunks.len(),
            state.base_output.files[fi].hunks.len(),
            "streaming append_file must register hunk starts for all hunks in PLAN.md"
        );

        let frame = state.render_frame(140, 40);
        assert!(
            frame.contains("──── 1/"),
            "streaming render must contain H1 divider"
        );
        assert!(
            frame.contains("──── 2/"),
            "streaming render must contain H2 divider"
        );
    }
}
