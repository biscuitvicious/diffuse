//! Review notes database synchronization, delta detection, and file note
//! updates.

use std::collections::HashMap;

use crate::{
    app::AppState,
    core::{
        notes::{NotesDB, ReviewNote, note_runs, query_notes_for_file},
        wire::OutputNote,
    },
};

/// Summary of changes detected between two revisions of the review notes DB.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NotesChangeSummary {
    pub added: usize,
    pub deleted: usize,
    pub edited: usize,
    pub active_delta: isize,
    pub resolved_delta: isize,
    pub in_progress_delta: isize,
}

impl NotesChangeSummary {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.added == 0
            && self.deleted == 0
            && self.edited == 0
            && self.active_delta == 0
            && self.resolved_delta == 0
            && self.in_progress_delta == 0
    }

    #[must_use]
    pub fn format_message(&self) -> String {
        let mut parts = Vec::new();
        if self.active_delta != 0 && self.resolved_delta != 0 {
            let active_sign = if self.active_delta > 0 { "+" } else { "" };
            let resolved_sign = if self.resolved_delta > 0 { "+" } else { "" };
            parts.push(format!("{active_sign}{} active", self.active_delta));
            parts.push(format!("{resolved_sign}{} resolved", self.resolved_delta));
        } else if self.resolved_delta != 0 {
            let resolved_sign = if self.resolved_delta > 0 { "+" } else { "" };
            parts.push(format!("{resolved_sign}{} resolved", self.resolved_delta));
        } else if self.added > 0 || self.deleted > 0 {
            if self.added > 0 {
                parts.push(format!(
                    "+{} note{}",
                    self.added,
                    if self.added == 1 { "" } else { "s" }
                ));
            }
            if self.deleted > 0 {
                parts.push(format!(
                    "-{} note{}",
                    self.deleted,
                    if self.deleted == 1 { "" } else { "s" }
                ));
            }
        } else if self.active_delta != 0 {
            let active_sign = if self.active_delta > 0 { "+" } else { "" };
            parts.push(format!("{active_sign}{} active", self.active_delta));
        } else if self.in_progress_delta != 0 {
            let ip_sign = if self.in_progress_delta > 0 { "+" } else { "" };
            parts.push(format!("{ip_sign}{} in progress", self.in_progress_delta));
        }

        if self.edited > 0 {
            parts.push(format!(
                "{} note{} edited",
                self.edited,
                if self.edited == 1 { "" } else { "s" }
            ));
        }

        if parts.is_empty() {
            "↻ notes updated".to_string()
        } else {
            format!("↻ notes updated ({})", parts.join(", "))
        }
    }
}

impl AppState {
    pub(crate) fn sync_notes_on_file(
        f: &mut crate::core::wire::OutputFile,
        notes_db: &NotesDB,
        repo_key: Option<&str>,
        rev_key: Option<&str>,
    ) {
        let notes: Vec<OutputNote> = query_notes_for_file(notes_db, repo_key, rev_key, &f.path)
            .into_iter()
            .map(|n| OutputNote {
                id: n.id.clone(),
                file: n.file.clone(),
                location: n.location,
                text: n.text.clone(),
                created_at: n.created_at,
                runs: note_runs(&n.text),
                content_hash: n.content_hash,
                status: n.status,
                original_source_rows: n.original_source_rows.clone(),
            })
            .collect();
        let mut open_notes = 0;
        let mut in_progress_notes = 0;
        let mut resolved_notes = 0;
        for n in &notes {
            match n.status {
                diffuse_core::notes::NoteStatus::Open => open_notes += 1,
                diffuse_core::notes::NoteStatus::InProgress => in_progress_notes += 1,
                diffuse_core::notes::NoteStatus::Resolved => resolved_notes += 1,
            }
        }
        f.counts.notes = open_notes;
        f.counts.in_progress_notes = in_progress_notes;
        f.counts.resolved_notes = resolved_notes;
        f.notes = notes;
    }

    /// Synchronize review notes and counts on the file at `file_idx` in
    /// `self.base_output.files` and any cached projection containing the same
    /// path.
    pub(crate) fn sync_file_notes(&mut self, file_idx: usize) {
        let repo_key = self.spec.repo_key();
        let rev_key = self.spec.rev_key();
        let Some(f) = self.base_output.files.get_mut(file_idx) else {
            return;
        };
        Self::sync_notes_on_file(f, &self.notes, repo_key, rev_key);
        self.propagate_notes_to_caches(file_idx);
    }

    /// Synchronize review notes and counts across all files in
    /// `self.base_output.files` and any cached projections.
    pub(crate) fn sync_all_notes(&mut self) {
        for fi in 0..self.base_output.files.len() {
            self.sync_file_notes(fi);
        }
    }

    /// Compare two versions of the notes database for `repo_key` and compute
    /// an aggregated delta summary.
    pub fn diff_notes_db(
        old: &NotesDB,
        new: &NotesDB,
        repo_key: Option<&str>,
    ) -> NotesChangeSummary {
        fn collect_notes<'a>(
            db: &'a NotesDB,
            repo_key: Option<&str>,
        ) -> HashMap<&'a str, &'a ReviewNote> {
            let Some(key) = repo_key else {
                return HashMap::new();
            };
            db.get(key)
                .into_iter()
                .flat_map(|rev_map| rev_map.values())
                .flat_map(|file_map| file_map.values().flatten())
                .map(|note| (note.id.as_str(), note))
                .collect()
        }

        let old_notes = collect_notes(old, repo_key);
        let new_notes = collect_notes(new, repo_key);
        let mut summary = NotesChangeSummary::default();

        for (id, old_note) in &old_notes {
            if let Some(new_note) = new_notes.get(id) {
                if old_note.status != new_note.status {
                    if old_note.status.counts_as_open() && new_note.status.is_resolved() {
                        summary.active_delta -= 1;
                        summary.resolved_delta += 1;
                    } else if old_note.status.is_resolved() && new_note.status.counts_as_open() {
                        summary.active_delta += 1;
                        summary.resolved_delta -= 1;
                    } else if old_note.status.is_open() && new_note.status.is_in_progress() {
                        summary.in_progress_delta += 1;
                    } else if old_note.status.is_in_progress() && new_note.status.is_open() {
                        summary.in_progress_delta -= 1;
                    }
                }
                if old_note.text != new_note.text {
                    summary.edited += 1;
                }
            } else {
                summary.deleted += 1;
                if old_note.status.counts_as_open() {
                    summary.active_delta -= 1;
                } else if old_note.status.is_resolved() {
                    summary.resolved_delta -= 1;
                }
            }
        }

        for (id, new_note) in &new_notes {
            if !old_notes.contains_key(id) {
                summary.added += 1;
                if new_note.status.counts_as_open() {
                    summary.active_delta += 1;
                } else if new_note.status.is_resolved() {
                    summary.resolved_delta += 1;
                }
            }
        }

        summary
    }

    /// Reload the review notes database from disk, detect modifications,
    /// re-synchronize note callouts and counts across all files, and preserve
    /// the current cursor and viewport screen-Y position.
    pub fn reload_notes_from_disk(&mut self) -> Option<String> {
        let notes_path = self.spec.notes_db_path()?;
        let new_notes = crate::core::notes::load_notes(notes_path);
        if new_notes == self.notes {
            return None;
        }

        let summary = Self::diff_notes_db(&self.notes, &new_notes, self.spec.repo_key());

        let old_vis = self.cached_cursor_visual_line();
        let screen_y = old_vis.saturating_sub(self.scroll);

        self.notes = new_notes;
        self.sync_all_notes();
        self.bump_notes();

        let cw = self.effective_content_width();
        let max_nav = self.row_nav_vis_count(self.row_idx, cw);
        if self.vis_line >= max_nav {
            self.vis_line = max_nav.saturating_sub(1);
        }

        let new_vis = self.cached_cursor_visual_line();
        let total_vis_lines = self.cached_geometry(cw).total_vis_lines;
        let max_rows = self.viewport_height.max(1);
        let max_scroll = total_vis_lines.saturating_sub(max_rows);
        self.scroll = new_vis.saturating_sub(screen_y).min(max_scroll);

        if !summary.is_empty() {
            let msg = summary.format_message();
            self.set_background_status_message(msg.clone());
            Some(msg)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, path::Path};

    use super::super::tests::sample_output;
    use crate::{
        app::AppState,
        core::notes::{NoteStatus, ReviewNote, add_note},
    };

    #[test]
    fn test_notes_dynamic_sync_updates_counts_and_preserves_banner_notes() {
        let notes_file = tempfile::NamedTempFile::new().unwrap();
        let notes_path = notes_file.path().to_path_buf();
        let mut state = AppState::new(
            sample_output(),
            "test_repo".into(),
            notes_path,
            crate::render::DiffuseTheme::dark(),
        );
        let file = state.current_file().unwrap().path.clone();
        let banner_idx = state.first_row_of_file(state.current_file_idx());

        // Initially zero notes
        assert_eq!(state.base_output.files[0].counts.notes, 0);
        assert_eq!(state.base_output.total_counts().notes, 0);

        // Commit note via draft -> file counts and total counts dynamically
        // update to 1
        state.note_draft = Some("first dynamic note".into());
        state.commit_note_draft().expect("note commit must succeed");
        assert_eq!(state.base_output.files[0].counts.notes, 1);
        assert_eq!(state.base_output.total_counts().notes, 1);
        assert_eq!(state.base_output.files[0].notes.len(), 1);

        // Add an unanchored note (mismatched hash) directly to notes DB and
        // sync
        add_note(
            &mut state.notes,
            "test_repo",
            "",
            ReviewNote {
                id: "banner-note".into(),
                file: file.clone(),
                location: crate::core::notes::NoteLocation::line(
                    crate::core::notes::DiffCoord::new_side(99999),
                ),
                text: "unanchored note".into(),
                created_at: 104,
                content_hash: None,
                ..Default::default()
            },
        );
        state.sync_all_notes();

        // Both notes count towards the file total and global total
        assert_eq!(state.base_output.files[0].counts.notes, 2);
        assert_eq!(state.base_output.total_counts().notes, 2);
        assert_eq!(state.base_output.files[0].notes.len(), 2);

        // The unanchored note displays attached to the file banner
        let callouts = state.note_callouts(100);
        assert!(
            callouts.contains_key(&banner_idx),
            "unanchored note must display attached to the file banner"
        );
        assert_eq!(callouts.get(&banner_idx).unwrap().len(), 1);

        // Delete the first note -> counts dynamically decrease to 1
        state.move_down();
        state.delete_note();
        assert_eq!(state.base_output.files[0].counts.notes, 1);
        assert_eq!(state.base_output.total_counts().notes, 1);
    }

    #[test]
    fn test_diff_notes_db_resolved_and_unresolved() {
        let mut old_db = HashMap::new();
        let note1 = ReviewNote {
            id: "note-1".into(),
            file: "src/lib.rs".into(),
            location: crate::core::notes::NoteLocation::line(
                crate::core::notes::DiffCoord::new_side(10),
            ),
            text: "Please fix this".into(),
            status: NoteStatus::Open,
            ..Default::default()
        };
        add_note(&mut old_db, "repo", "", note1.clone());

        let mut new_db = old_db.clone();
        let n = new_db
            .get_mut("repo")
            .unwrap()
            .get_mut("")
            .unwrap()
            .get_mut(Path::new("src/lib.rs"))
            .unwrap()
            .get_mut(0)
            .unwrap();
        n.status = NoteStatus::Resolved;

        let summary = AppState::diff_notes_db(&old_db, &new_db, Some("repo"));
        assert_eq!(summary.active_delta, -1);
        assert_eq!(summary.resolved_delta, 1);
        assert_eq!(
            summary.format_message(),
            "↻ notes updated (-1 active, +1 resolved)"
        );

        // And back: un-resolving note
        let rev_summary = AppState::diff_notes_db(&new_db, &old_db, Some("repo"));
        assert_eq!(rev_summary.active_delta, 1);
        assert_eq!(rev_summary.resolved_delta, -1);
        assert_eq!(
            rev_summary.format_message(),
            "↻ notes updated (+1 active, -1 resolved)"
        );
    }

    #[test]
    fn test_diff_notes_db_add_delete_edit() {
        let mut db1 = HashMap::new();
        let note1 = ReviewNote {
            id: "note-1".into(),
            file: "src/lib.rs".into(),
            location: crate::core::notes::NoteLocation::line(
                crate::core::notes::DiffCoord::new_side(10),
            ),
            text: "Original text".into(),
            status: NoteStatus::Open,
            ..Default::default()
        };
        add_note(&mut db1, "repo", "", note1);

        // Addition
        let mut db2 = db1.clone();
        let note2 = ReviewNote {
            id: "note-2".into(),
            file: "src/lib.rs".into(),
            location: crate::core::notes::NoteLocation::line(
                crate::core::notes::DiffCoord::new_side(20),
            ),
            text: "New note".into(),
            status: NoteStatus::Open,
            ..Default::default()
        };
        add_note(&mut db2, "repo", "", note2);

        let summary_add = AppState::diff_notes_db(&db1, &db2, Some("repo"));
        assert_eq!(summary_add.added, 1);
        assert_eq!(summary_add.format_message(), "↻ notes updated (+1 note)");

        // Deletion
        let summary_del = AppState::diff_notes_db(&db2, &db1, Some("repo"));
        assert_eq!(summary_del.deleted, 1);
        assert_eq!(summary_del.format_message(), "↻ notes updated (-1 note)");

        // Edit
        let mut db3 = db1.clone();
        db3.get_mut("repo")
            .unwrap()
            .get_mut("")
            .unwrap()
            .get_mut(Path::new("src/lib.rs"))
            .unwrap()
            .get_mut(0)
            .unwrap()
            .text = "Updated text".into();
        let summary_edit = AppState::diff_notes_db(&db1, &db3, Some("repo"));
        assert_eq!(summary_edit.edited, 1);
        assert_eq!(
            summary_edit.format_message(),
            "↻ notes updated (1 note edited)"
        );
    }

    #[test]
    fn test_reload_notes_from_disk_updates_counts_and_hides_resolved() {
        use diffuse_core::notes::save_notes;

        let tmp = tempfile::NamedTempFile::new().unwrap();
        let notes_path = tmp.path().to_path_buf();

        let mut db = HashMap::new();
        let note = ReviewNote {
            id: "n1".into(),
            file: "filesystem.rs".into(),
            location: crate::core::notes::NoteLocation::line(
                crate::core::notes::DiffCoord::new_side(1025),
            ),
            text: "Review feedback".into(),
            status: NoteStatus::Open,
            ..Default::default()
        };
        add_note(&mut db, "test_repo", "", note);
        save_notes(&notes_path, &db).unwrap();

        let mut state = AppState::new(
            sample_output(),
            "test_repo".into(),
            notes_path.clone(),
            crate::render::DiffuseTheme::dark(),
        );
        state.notes = db.clone();
        state.sync_all_notes();

        assert_eq!(state.base_output.files[0].counts.notes, 1);
        assert_eq!(state.base_output.files[0].counts.resolved_notes, 0);
        assert_eq!(state.base_output.total_counts().notes, 1);

        // Callout visible when not resolved
        let callouts = state.note_callouts(80);
        assert!(!callouts.is_empty());

        // No change on disk -> reload returns None
        assert_eq!(state.reload_notes_from_disk(), None);

        // Now resolve note on disk
        let mut resolved_db = db.clone();
        resolved_db
            .get_mut("test_repo")
            .unwrap()
            .get_mut("")
            .unwrap()
            .get_mut(Path::new("filesystem.rs"))
            .unwrap()
            .get_mut(0)
            .unwrap()
            .status = NoteStatus::Resolved;
        save_notes(&notes_path, &resolved_db).unwrap();

        // Reload from disk
        let msg = state.reload_notes_from_disk();
        assert_eq!(
            msg,
            Some("↻ notes updated (-1 active, +1 resolved)".to_string())
        );

        // Verify file counts updated correctly (-1 active, +1 resolved)
        assert_eq!(state.base_output.files[0].counts.notes, 0);
        assert_eq!(state.base_output.files[0].counts.resolved_notes, 1);

        // When show_resolved_notes is false (default), resolved note is
        // hidden/removed
        assert!(!state.show_resolved_notes);
        let callouts_after = state.note_callouts(80);
        assert!(
            callouts_after.is_empty(),
            "resolved note must be hidden when show_resolved_notes is false"
        );

        // When show_resolved_notes is true, resolved note appears
        state.show_resolved_notes = true;
        let callouts_resolved = state.note_callouts(80);
        assert!(
            !callouts_resolved.is_empty(),
            "resolved note must appear when show_resolved_notes is true"
        );
    }

    #[test]
    fn test_reload_notes_from_disk_cursor_on_resolved_note_is_clamped_safely() {
        use diffuse_core::notes::save_notes;

        let tmp = tempfile::NamedTempFile::new().unwrap();
        let notes_path = tmp.path().to_path_buf();

        let mut db = HashMap::new();
        let note = ReviewNote {
            id: "n1".into(),
            file: "filesystem.rs".into(),
            location: crate::core::notes::NoteLocation::line(
                crate::core::notes::DiffCoord::new_side(1025),
            ),
            text: "Line 1\nLine 2".into(),
            status: NoteStatus::Open,
            ..Default::default()
        };
        add_note(&mut db, "test_repo", "", note);
        save_notes(&notes_path, &db).unwrap();

        let mut state = AppState::new(
            sample_output(),
            "test_repo".into(),
            notes_path.clone(),
            crate::render::DiffuseTheme::dark(),
        );
        state.notes = db.clone();
        state.sync_all_notes();

        let target_row = state.note_target_row(
            0,
            &state.notes["test_repo"][""][Path::new("filesystem.rs")][0],
        );
        state.row_idx = target_row;
        state.vis_line = 1;

        // Resolve note on disk
        let mut resolved_db = db.clone();
        resolved_db
            .get_mut("test_repo")
            .unwrap()
            .get_mut("")
            .unwrap()
            .get_mut(Path::new("filesystem.rs"))
            .unwrap()
            .get_mut(0)
            .unwrap()
            .status = NoteStatus::Resolved;
        save_notes(&notes_path, &resolved_db).unwrap();

        // Reload from disk (show_resolved_notes is false)
        let _ = state.reload_notes_from_disk();

        // vis_line must be clamped back to 0 (parent row), without
        // out-of-bounds index
        assert_eq!(state.vis_line, 0);
    }

    #[test]
    fn test_diff_notes_db_in_progress_and_plural_formatting() {
        let mut db1 = HashMap::new();
        let note1 = ReviewNote {
            id: "note-1".into(),
            file: "src/lib.rs".into(),
            location: crate::core::notes::NoteLocation::line(
                crate::core::notes::DiffCoord::new_side(10),
            ),
            text: "Note 1".into(),
            status: NoteStatus::Open,
            ..Default::default()
        };
        let note2 = ReviewNote {
            id: "note-2".into(),
            file: "src/lib.rs".into(),
            location: crate::core::notes::NoteLocation::line(
                crate::core::notes::DiffCoord::new_side(20),
            ),
            text: "Note 2".into(),
            status: NoteStatus::Open,
            ..Default::default()
        };
        add_note(&mut db1, "repo", "", note1);
        add_note(&mut db1, "repo", "", note2);

        // Transition note1 from Open -> InProgress
        let mut db2 = db1.clone();
        db2.get_mut("repo")
            .unwrap()
            .get_mut("")
            .unwrap()
            .get_mut(Path::new("src/lib.rs"))
            .unwrap()
            .get_mut(0)
            .unwrap()
            .status = NoteStatus::InProgress;

        let summary = AppState::diff_notes_db(&db1, &db2, Some("repo"));
        assert_eq!(summary.in_progress_delta, 1);
        assert_eq!(summary.format_message(), "↻ notes updated (+1 in progress)");

        // Plural additions and deletions
        let empty_db = HashMap::new();
        let add_two = AppState::diff_notes_db(&empty_db, &db1, Some("repo"));
        assert_eq!(add_two.added, 2);
        assert_eq!(add_two.format_message(), "↻ notes updated (+2 notes)");

        let del_two = AppState::diff_notes_db(&db1, &empty_db, Some("repo"));
        assert_eq!(del_two.deleted, 2);
        assert_eq!(del_two.format_message(), "↻ notes updated (-2 notes)");
    }
}
