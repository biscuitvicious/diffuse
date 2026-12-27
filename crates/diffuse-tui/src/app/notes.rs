//! Notes — draft commit/delete and callout generation.

pub mod callout;
pub mod draft;
pub mod mutations;
pub mod sync;
pub mod target;

pub(crate) use callout::NoteRowFocus;
#[allow(unused_imports)]
pub use sync::NotesChangeSummary;
pub use target::VisualTarget;

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::{
        app::{AppState, temp_notes_path},
        core::{
            PipelineOptions,
            notes::{load_notes, notes_for_file},
            pipeline::run_pipeline_full,
            wire::PipelineOutput,
        },
    };

    /// The output row at a new-side line number in the given file.
    pub(super) fn row_at_new(
        state: &AppState,
        file_idx: usize,
        n: u32,
    ) -> &crate::core::wire::OutputRow {
        let f = &state.base_output.files[file_idx];
        f.iter_rows()
            .find(|r| r.new_line == Some(n))
            .unwrap_or_else(|| panic!("no output row at new line {n}"))
    }

    pub(super) fn sample_output() -> PipelineOutput {
        let diff = r#"diff --git a/filesystem.rs b/filesystem.rs
index 1111111..2222222 100644
--- a/filesystem.rs
+++ b/filesystem.rs
@@ -1025,3 +1025,4 @@ fn test() {
      let x = 1;
-    // old comment — em dash
+    // new comment — em dash updated
+    let y = 2;
 }
"#;
        let prefix: String = (1..1025).map(|i| format!("line {i}\n")).collect();
        let new_content = [(
            PathBuf::from("filesystem.rs"),
            format!(
                "{prefix}    let x = 1;\n    // new comment — em dash updated\n    let y = 2;\n}}\n"
            ),
        )]
        .into_iter()
        .collect();
        let old_content = [(
            PathBuf::from("filesystem.rs"),
            format!("{prefix}    let x = 1;\n    // old comment — em dash\n}}\n"),
        )]
        .into_iter()
        .collect();
        run_pipeline_full(
            diff,
            Some(new_content),
            Some(old_content),
            PipelineOptions::default(),
        )
    }

    pub(super) fn multi_file_output() -> PipelineOutput {
        let diff = r#"diff --git a/first.rs b/first.rs
index 1111111..2222222 100644
--- a/first.rs
+++ b/first.rs
@@ -1,3 +1,3 @@
 fn first() {
-    let x = 1;
+    let x = 2;
 }
diff --git a/second.rs b/second.rs
index 3333333..4444444 100644
--- a/second.rs
+++ b/second.rs
@@ -1,3 +1,3 @@
 fn second() {
-    let a = 10;
+    let a = 20;
 }
"#;
        let new_content = [
            (
                PathBuf::from("first.rs"),
                "fn first() {\n    let x = 2;\n}\n".to_string(),
            ),
            (
                PathBuf::from("second.rs"),
                "fn second() {\n    let a = 20;\n}\n".to_string(),
            ),
        ]
        .into_iter()
        .collect();
        let old_content = [
            (
                PathBuf::from("first.rs"),
                "fn first() {\n    let x = 1;\n}\n".to_string(),
            ),
            (
                PathBuf::from("second.rs"),
                "fn second() {\n    let a = 10;\n}\n".to_string(),
            ),
        ]
        .into_iter()
        .collect();
        run_pipeline_full(
            diff,
            Some(new_content),
            Some(old_content),
            PipelineOptions::default(),
        )
    }

    #[test]
    fn test_note_commit_persists_and_deletes() {
        let notes_file = tempfile::NamedTempFile::new().unwrap();
        let notes_path = notes_file.path().to_path_buf();
        let mut state = AppState::new(
            sample_output(),
            "test_repo".into(),
            notes_path.clone(),
            crate::render::DiffuseTheme::dark(),
        );

        let file = state.current_file().unwrap().path.clone();
        state.note_draft = Some("check this **carefully**".into());
        state.commit_note_draft().expect("note commit must succeed");
        assert!(state.note_draft.is_none());

        let notes: Vec<_> = notes_for_file(&state.notes, "test_repo", "", &file).collect();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].text, "check this **carefully**");
        assert!(
            notes[0].start() > 0,
            "note must anchor to a real row coordinate"
        );

        let on_disk = load_notes(&notes_path);
        assert_eq!(
            notes_for_file(&on_disk, "test_repo", "", &file).count(),
            1,
            "commit must persist through the notes DB file"
        );

        let frame = state.render_frame(100, 30);
        assert!(
            frame.contains("💬"),
            "a committed note must render a callout: {:.200}",
            frame
        );

        state.move_down();
        state.delete_note();
        assert!(
            notes_for_file(&state.notes, "test_repo", "", &file)
                .next()
                .is_none(),
            "delete must remove the note from the DB"
        );
        let on_disk2 = load_notes(&notes_path);
        assert!(
            notes_for_file(&on_disk2, "test_repo", "", &file)
                .next()
                .is_none(),
            "delete must persist the removal"
        );
    }

    #[test]
    fn test_undo_note_add_edit_delete_and_cycle_excluded() {
        let notes_path = temp_notes_path();
        let mut state = AppState::new(
            sample_output(),
            "test_repo".into(),
            notes_path.clone(),
            crate::render::DiffuseTheme::dark(),
        );

        // 1. Add note -> status mentions Ctrl+z -> Undo removes it from state &
        //    disk.
        state.row_idx = 1;
        state.note_draft = Some("initial note".into());
        state.commit_note_draft().expect("add note must succeed");
        assert!(
            state
                .status_message
                .as_ref()
                .unwrap()
                .text
                .contains("Ctrl+z to undo"),
            "expected undo hint after add note, got {:?}",
            state.status_message
        );
        assert_eq!(
            notes_for_file(&state.notes, "test_repo", "", "filesystem.rs").count(),
            1
        );
        state.execute(crate::command::TuiCommand::Undo);
        assert_eq!(
            notes_for_file(&state.notes, "test_repo", "", "filesystem.rs").count(),
            0
        );
        let on_disk = diffuse_core::notes::load_notes(&notes_path);
        assert_eq!(
            notes_for_file(&on_disk, "test_repo", "", "filesystem.rs").count(),
            0
        );

        // Re-add note for edit/delete tests.
        state.note_draft = Some("original text".into());
        state.commit_note_draft().expect("add note must succeed");
        let note_id = notes_for_file(&state.notes, "test_repo", "", "filesystem.rs")
            .next()
            .unwrap()
            .id
            .clone();

        // 2. Edit note -> Undo restores original text.
        state.editing_note_id = Some(note_id.clone());
        state.note_draft = Some("edited text".into());
        state.commit_note_draft().expect("edit note must succeed");
        assert!(
            state
                .status_message
                .as_ref()
                .unwrap()
                .text
                .contains("Ctrl+z to undo")
        );
        assert_eq!(
            notes_for_file(&state.notes, "test_repo", "", "filesystem.rs")
                .next()
                .unwrap()
                .text,
            "edited text"
        );
        state.execute(crate::command::TuiCommand::Undo);
        assert_eq!(
            notes_for_file(&state.notes, "test_repo", "", "filesystem.rs")
                .next()
                .unwrap()
                .text,
            "original text"
        );

        // 3. Cycling note status does NOT overwrite or record last_undo.
        state.editing_note_id = Some(note_id.clone());
        state.note_draft = Some("kept edit".into());
        state.commit_note_draft().expect("edit note must succeed");
        assert!(state.last_undo.is_some());
        assert!(state.cycle_note_status());
        // Undoing still reverts the edit, not the status cycle.
        state.execute(crate::command::TuiCommand::Undo);
        assert_eq!(
            notes_for_file(&state.notes, "test_repo", "", "filesystem.rs")
                .next()
                .unwrap()
                .text,
            "original text"
        );

        // 4. Delete single note -> Undo restores it.
        state.row_idx = 1;
        let cw = 80;
        let nav_count = state.row_nav_vis_count(1, cw);
        let note_vis = (0..nav_count)
            .find(|&vl| {
                matches!(
                    state.visual_target_at(1, vl),
                    Some(crate::app::VisualTarget::Note { .. })
                )
            })
            .expect("note visual line must exist");
        state.vis_line = note_vis;
        state.delete_note();
        assert_eq!(
            notes_for_file(&state.notes, "test_repo", "", "filesystem.rs").count(),
            0
        );
        assert!(
            state
                .status_message
                .as_ref()
                .unwrap()
                .text
                .contains("Ctrl+z to undo")
        );
        // Move away before undoing to verify cursor jumps back onto the
        // restored note.
        state.row_idx = state.flat.len().saturating_sub(1);
        state.vis_line = 0;
        state.execute(crate::command::TuiCommand::Undo);
        let restored = notes_for_file(&state.notes, "test_repo", "", "filesystem.rs")
            .next()
            .expect("deleted note must be restored");
        assert_eq!(restored.text, "original text");
        assert_eq!(restored.id, note_id);
        assert!(matches!(
            state.visual_target_at(state.row_idx, state.vis_line),
            Some(crate::app::VisualTarget::Note { note, .. }) if note.id == note_id
        ));

        // 5. Delete range of notes -> Undo restores all removed notes.
        state.row_idx = 2;
        state.vis_line = 0;
        state.note_draft = Some("second note".into());
        state.commit_note_draft().expect("second note commit");
        assert_eq!(
            notes_for_file(&state.notes, "test_repo", "", "filesystem.rs").count(),
            2
        );
        state.row_idx = 1;
        state.toggle_selection();
        state.row_idx = 2;
        state.delete_note();
        assert_eq!(
            notes_for_file(&state.notes, "test_repo", "", "filesystem.rs").count(),
            0
        );
        state.execute(crate::command::TuiCommand::Undo);
        assert_eq!(
            notes_for_file(&state.notes, "test_repo", "", "filesystem.rs").count(),
            2
        );
    }
}
