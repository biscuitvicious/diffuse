//! Single-slot in-session undo for git and note edit operations.

use std::path::{Path, PathBuf};

use diffuse_git::mutation::{
    IndexEntrySnapshot, WorktreeFileSnapshot, restore_index_entry, restore_worktree_file,
};

use crate::{
    app::{AppState, VisualTarget},
    core::notes::{
        DiffCoord, NoteLocation, ReviewNote, add_note, remove_note_by_id, save_notes,
        update_note_text,
    },
    types::FlatRowKind,
};

/// Hint appended to status messages after an undoable edit operation.
pub const UNDO_HINT: &str = "press Ctrl+z to undo";

/// Extract `(new_line, old_line)` coordinates from a [`NoteLocation`].
pub(crate) fn location_line_anchor(location: &NoteLocation) -> (Option<u32>, Option<u32>) {
    match location {
        NoteLocation::File => (None, None),
        NoteLocation::Line { coord } | NoteLocation::Range { start: coord, .. } => (
            coord.new_line_num.map(|n| n.get()),
            coord.old_line_num.map(|n| n.get()),
        ),
    }
}

/// Snapshot of the latest undoable edit operation.
#[derive(Clone, Debug)]
pub enum UndoEntry {
    GitIndex {
        label: &'static str,
        snapshot: IndexEntrySnapshot,
        new_line: Option<u32>,
        old_line: Option<u32>,
    },
    GitWorktree {
        label: &'static str,
        snapshot: WorktreeFileSnapshot,
        new_line: Option<u32>,
        old_line: Option<u32>,
    },
    NoteAdd {
        repo_key: String,
        rev_key: String,
        file: PathBuf,
        note_id: String,
        new_line: Option<u32>,
        old_line: Option<u32>,
    },
    NoteEdit {
        repo_key: String,
        rev_key: String,
        file: PathBuf,
        note_id: String,
        old_text: String,
    },
    NoteDelete {
        repo_key: String,
        rev_key: String,
        file: PathBuf,
        notes: Vec<ReviewNote>,
    },
}

impl AppState {
    /// Capture the line coordinate anchor for the hunk currently under the
    /// cursor so undoing a hunk action can jump back to it.
    pub fn current_hunk_anchor(&self) -> (Option<u32>, Option<u32>) {
        if let Some(row) = self.current_flat_row()
            && let Some(r) = self.row_of(row)
            && let Some(coord) = DiffCoord::from_row(r)
        {
            return (
                coord.new_line_num.map(|n| n.get()),
                coord.old_line_num.map(|n| n.get()),
            );
        }
        if let Some(file) = self.current_file()
            && let Some(hi) = self.current_hunk()
            && let Some(hunk) = file.hunks.get(hi)
        {
            return (Some(hunk.new_start), Some(hunk.old_start));
        }
        (None, None)
    }

    /// Record `entry` as the latest undoable edit operation, replacing any
    /// previous entry.
    pub fn record_undo(&mut self, entry: UndoEntry) {
        self.last_undo = Some(entry);
    }

    /// Undo the latest recorded edit operation, if any.
    pub fn undo_last(&mut self) -> bool {
        let Some(entry) = self.last_undo.take() else {
            self.set_status_message("nothing to undo".to_string(), false);
            return false;
        };

        match entry {
            UndoEntry::GitIndex {
                label,
                snapshot,
                new_line,
                old_line,
            } => {
                let Some((repo_root, _)) = self.spec.git_subject() else {
                    self.set_status_message("cannot undo: not in a git repository".into(), false);
                    return false;
                };
                let repo = match diffuse_git::Repository::open(repo_root) {
                    Ok(r) => r,
                    Err(e) => {
                        self.last_undo = Some(UndoEntry::GitIndex {
                            label,
                            snapshot,
                            new_line,
                            old_line,
                        });
                        self.set_status_message(format!("failed to open git repo: {e}"), false);
                        return false;
                    }
                };
                if let Err(e) = restore_index_entry(&repo, &snapshot) {
                    self.last_undo = Some(UndoEntry::GitIndex {
                        label,
                        snapshot,
                        new_line,
                        old_line,
                    });
                    self.set_status_message(format!("undo failed: {e}"), false);
                    return false;
                }
                self.set_status_message(format!("undid {label}"), true);
                let _ = crate::actions::reload_diff(self);
                self.jump_to_undo_location(&snapshot.path, new_line, old_line, None);
                true
            }
            UndoEntry::GitWorktree {
                label,
                snapshot,
                new_line,
                old_line,
            } => {
                let Some((repo_root, _)) = self.spec.git_subject() else {
                    self.set_status_message("cannot undo: not in a git repository".into(), false);
                    return false;
                };
                let repo = match diffuse_git::Repository::open(repo_root) {
                    Ok(r) => r,
                    Err(e) => {
                        self.last_undo = Some(UndoEntry::GitWorktree {
                            label,
                            snapshot,
                            new_line,
                            old_line,
                        });
                        self.set_status_message(format!("failed to open git repo: {e}"), false);
                        return false;
                    }
                };
                if let Err(e) = restore_worktree_file(&repo, &snapshot) {
                    self.last_undo = Some(UndoEntry::GitWorktree {
                        label,
                        snapshot,
                        new_line,
                        old_line,
                    });
                    self.set_status_message(format!("undo failed: {e}"), false);
                    return false;
                }
                self.set_status_message(format!("undid {label}"), true);
                let _ = crate::actions::reload_diff(self);
                self.jump_to_undo_location(&snapshot.path, new_line, old_line, None);
                true
            }
            UndoEntry::NoteAdd {
                repo_key,
                rev_key,
                file,
                note_id,
                new_line,
                old_line,
            } => {
                let Some(notes_scope) = self.spec.notes.clone() else {
                    self.set_status_message("cannot undo: notes disabled".into(), false);
                    return false;
                };
                remove_note_by_id(&mut self.notes, &repo_key, &rev_key, &file, &note_id);
                let _ = save_notes(&notes_scope.db_path, &self.notes);
                self.finish_note_undo(&file);
                self.jump_to_undo_location(&file, new_line, old_line, None);
                self.set_status_message("undid add note".to_string(), true);
                true
            }
            UndoEntry::NoteEdit {
                repo_key,
                rev_key,
                file,
                note_id,
                old_text,
            } => {
                let Some(notes_scope) = self.spec.notes.clone() else {
                    self.set_status_message("cannot undo: notes disabled".into(), false);
                    return false;
                };
                let fallback =
                    crate::core::notes::find_note_in_repo(&self.notes, &repo_key, &note_id)
                        .map(|(_, _, n)| location_line_anchor(&n.location))
                        .unwrap_or((None, None));
                update_note_text(
                    &mut self.notes,
                    &repo_key,
                    &rev_key,
                    &file,
                    &note_id,
                    old_text,
                );
                let _ = save_notes(&notes_scope.db_path, &self.notes);
                self.finish_note_undo(&file);
                self.jump_to_undo_location(&file, fallback.0, fallback.1, Some(&note_id));
                self.set_status_message("undid edit note".to_string(), true);
                true
            }
            UndoEntry::NoteDelete {
                repo_key,
                rev_key,
                file,
                notes,
            } => {
                let Some(notes_scope) = self.spec.notes.clone() else {
                    self.set_status_message("cannot undo: notes disabled".into(), false);
                    return false;
                };
                let count = notes.len();
                let focus = notes
                    .first()
                    .map(|n| (n.id.clone(), location_line_anchor(&n.location)));
                for note in notes {
                    add_note(&mut self.notes, &repo_key, &rev_key, note);
                }
                let _ = save_notes(&notes_scope.db_path, &self.notes);
                self.finish_note_undo(&file);
                if let Some((note_id, (new_line, old_line))) = focus {
                    self.jump_to_undo_location(&file, new_line, old_line, Some(&note_id));
                }
                let msg = if count == 1 {
                    "undid delete note".to_string()
                } else {
                    format!("undid delete {count} notes")
                };
                self.set_status_message(msg, true);
                true
            }
        }
    }

    fn finish_note_undo(&mut self, file: &Path) {
        if let Some(fi) = self.base_output.files.iter().position(|f| f.path == file) {
            self.sync_file_notes(fi);
        }
        self.bump_notes();
        self.pending_notes_reload = Some(vec![file.to_path_buf()]);
        let cw = self.effective_content_width();
        let max_nav = self.row_nav_vis_count(self.row_idx, cw);
        if self.vis_line >= max_nav {
            self.vis_line = max_nav.saturating_sub(1);
        }
    }

    fn jump_to_undo_location(
        &mut self,
        file: &Path,
        new_line: Option<u32>,
        old_line: Option<u32>,
        note_id: Option<&str>,
    ) {
        let Some(file_idx) = self
            .active_output()
            .files
            .iter()
            .position(|f| f.path == file)
        else {
            return;
        };

        let cw = self.effective_content_width();
        if let Some(target_id) = note_id {
            for flat_idx in 0..self.flat.len() {
                if self.flat[flat_idx].file_idx != file_idx {
                    continue;
                }
                let nav_count = self.row_nav_vis_count(flat_idx, cw);
                for vl in 0..nav_count {
                    if matches!(
                        self.visual_target_at(flat_idx, vl),
                        Some(VisualTarget::Note { note, .. }) if note.id == target_id
                    ) {
                        self.jump_to_row_centered(flat_idx);
                        self.vis_line = vl;
                        return;
                    }
                }
            }
        }

        if new_line.is_some() || old_line.is_some() {
            let mut best: Option<(u32, usize)> = None;
            for (flat_idx, fr) in self.flat.iter().enumerate() {
                if fr.file_idx != file_idx || !matches!(fr.kind, FlatRowKind::DiffRow { .. }) {
                    continue;
                }
                let Some(row) = self.row_of(fr) else {
                    continue;
                };
                let Some(coord) = DiffCoord::from_row(row) else {
                    continue;
                };
                let r_new = coord.new_line_num.map(|n| n.get());
                let r_old = coord.old_line_num.map(|n| n.get());
                if (new_line.is_some() && r_new == new_line)
                    || (old_line.is_some() && r_old == old_line)
                {
                    self.jump_to_row_centered(flat_idx);
                    return;
                }
                let dist = match (new_line, r_new) {
                    (Some(t), Some(r)) => t.abs_diff(r),
                    _ => match (old_line, r_old) {
                        (Some(t), Some(r)) => t.abs_diff(r),
                        _ => u32::MAX,
                    },
                };
                if best.is_none_or(|(bd, _)| dist < bd) {
                    best = Some((dist, flat_idx));
                }
            }
            if let Some((_, flat_idx)) = best {
                self.jump_to_row_centered(flat_idx);
                return;
            }
        }

        if let Some(flat_idx) = self
            .flat
            .iter()
            .position(|fr| fr.file_idx == file_idx && matches!(fr.kind, FlatRowKind::FileHeader))
            .or_else(|| self.flat.iter().position(|fr| fr.file_idx == file_idx))
        {
            self.jump_to_row_centered(flat_idx);
        }
    }
}
