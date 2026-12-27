//! Target resolution and anchoring of review notes to rows and visual line
//! indices.

use crate::{
    app::AppState,
    core::notes::{NoteLocation, ReviewNote, note_anchors_in_rows},
    types::FlatRowKind,
};

/// Target entity addressed by cursor coordinate `(row_idx, vis_line)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VisualTarget<'a> {
    FileHeader,
    HunkDivider {
        file_idx: usize,
        hunk_idx: usize,
    },
    DiffRow {
        seg_idx: usize,
        total_segs: usize,
    },
    Note {
        note: &'a ReviewNote,
        note_idx: usize,
        line_idx: usize,
        total_note_lines: usize,
    },
    BottomGapDivider {
        file_idx: usize,
    },
}

impl AppState {
    /// Determine which flat row a note anchors to.
    ///
    /// Anchoring is coordinate-exact: the note must anchor against the file's
    /// output rows (exact both-side coordinate match plus complete hash), and
    /// the flat row whose coordinates exactly match the note's end coordinate
    /// receives the callout. Otherwise, the note falls back to the file
    /// header banner row.
    pub fn note_target_row(&self, file_idx: usize, note: &ReviewNote) -> usize {
        let banner_idx = self.first_row_of_file(file_idx);
        let Some(f) = self.active_output().files.get(file_idx) else {
            return banner_idx;
        };
        // The end coordinate of the location: where the callout attaches.
        let end_coord = match &note.location {
            NoteLocation::File => return banner_idx,
            NoteLocation::Line { coord } => *coord,
            NoteLocation::Range { end, .. } => *end,
        };
        // Verify note anchoring against the unified master file (`base_output`)
        // so content-hash checks remain valid even when `active_output()` is a
        // Left/Right projection whose `Mod` rows carry only one side's runs.
        let anchor_file = self
            .base_output
            .files
            .iter()
            .find(|bf| bf.path == f.path)
            .unwrap_or(f);
        let file_rows: Vec<_> = anchor_file.iter_rows().collect();
        if !note_anchors_in_rows(note, file_rows.iter().copied()) {
            return banner_idx;
        }
        let end_idx = self.last_row_of_file(file_idx);
        if banner_idx <= end_idx && end_idx < self.flat.len() {
            for (i, item) in self.flat[banner_idx..=end_idx].iter().enumerate() {
                let flat_i = banner_idx + i;
                if item.file_idx != file_idx {
                    continue;
                }
                let Some(r) = self.row_of(item) else {
                    continue;
                };
                if r.old_line == end_coord.old_line_num.map(|n| n.get())
                    && r.new_line == end_coord.new_line_num.map(|n| n.get())
                {
                    return flat_i;
                }
            }
        }
        banner_idx
    }

    /// Map a coordinate `(row_idx, vis_line)` to its semantic visual target.
    pub fn visual_target_at(&self, row_idx: usize, vis_line: usize) -> Option<VisualTarget<'_>> {
        let item = self.flat.get(row_idx)?;
        let cw = if self.last_content_width > 0 {
            self.last_content_width
        } else {
            80
        };
        let div_segs = if !self.raw_diff
            && let Some(hs) = self.hunk_starts.iter().find(|h| h.flat == row_idx)
        {
            self.hunk_div_seg_count(hs.file, hs.hunk, cw)
        } else {
            0
        };

        if vis_line < div_segs
            && let Some(hs) = self.hunk_starts.iter().find(|h| h.flat == row_idx)
        {
            return Some(VisualTarget::HunkDivider {
                file_idx: hs.file,
                hunk_idx: hs.hunk,
            });
        }

        match item.kind {
            FlatRowKind::FileHeader => {
                let segs = self.row_seg_count(row_idx, cw);
                if vis_line < div_segs + segs {
                    return Some(VisualTarget::FileHeader);
                }
            }
            FlatRowKind::HunkDivider { hunk_idx } => {
                return Some(VisualTarget::HunkDivider {
                    file_idx: item.file_idx,
                    hunk_idx,
                });
            }
            FlatRowKind::BottomGapDivider { .. } => {
                let segs = self.row_seg_count(row_idx, cw);
                if vis_line < div_segs + segs {
                    return Some(VisualTarget::BottomGapDivider {
                        file_idx: item.file_idx,
                    });
                }
            }
            FlatRowKind::DiffRow { .. } | FlatRowKind::ExpandedMod { .. } => {
                let segs = self.row_seg_count(row_idx, cw);
                if vis_line < div_segs + segs {
                    return Some(VisualTarget::DiffRow {
                        seg_idx: vis_line.saturating_sub(div_segs),
                        total_segs: segs,
                    });
                }
            }
        }

        let segs = self.row_seg_count(row_idx, cw);
        let note_start = div_segs + segs;
        if vis_line >= note_start {
            let mut note_rel = vis_line - note_start;
            let note_layout = self.note_callout_layout_for_row(row_idx, cw);
            for (n_idx, (note, note_total_lines)) in note_layout.into_iter().enumerate() {
                if note_rel < note_total_lines {
                    return Some(VisualTarget::Note {
                        note,
                        note_idx: n_idx,
                        line_idx: note_rel,
                        total_note_lines: note_total_lines,
                    });
                }
                note_rel -= note_total_lines;
            }
        }

        None
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashMap,
        path::{Path, PathBuf},
    };

    use super::super::tests::{row_at_new, sample_output};
    use crate::{
        app::{AppState, temp_notes_path},
        core::{
            PipelineOptions,
            notes::{LineHash, ReviewNote, add_note},
            pipeline::run_pipeline_full,
        },
    };

    #[test]
    fn test_note_callout_anchoring_and_banner_placement() {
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

        // 1. Note whose complete row hash matches the row at its exact
        //    coordinates anchors cleanly -> inline callout produced
        let anchor_row = row_at_new(&state, 0, 1025);
        let coord = crate::core::notes::DiffCoord::from_row(anchor_row).unwrap();
        let valid_note = ReviewNote {
            id: "valid".into(),
            file: file.clone(),
            location: crate::core::notes::NoteLocation::Line { coord },
            text: "valid note".into(),
            created_at: 100,
            content_hash: LineHash::of_rows(std::slice::from_ref(anchor_row)),
            original_source_rows: vec![anchor_row.clone()],
            ..Default::default()
        };
        add_note(&mut state.notes, "test_repo", "", valid_note);
        let callouts = state.note_callouts(80);
        assert_eq!(
            callouts.len(),
            1,
            "cleanly anchored note must produce a callout"
        );
        assert!(
            !callouts.contains_key(&banner_idx),
            "cleanly anchored note must anchor inline, not on file banner"
        );

        // 2. Note with mismatching content_hash -> displayed on file banner
        state.notes.clear();
        let mismatch_note = ReviewNote {
            id: "mismatch".into(),
            file: file.clone(),
            location: crate::core::notes::NoteLocation::line(
                crate::core::notes::DiffCoord::new_side(1025),
            ),
            text: "mismatch note".into(),
            created_at: 101,
            content_hash: Some(LineHash::from_hex("deadbeef").unwrap()),
            ..Default::default()
        };
        add_note(&mut state.notes, "test_repo", "", mismatch_note);
        let callouts_mismatch = state.note_callouts(80);
        assert_eq!(
            callouts_mismatch.len(),
            1,
            "mismatched content_hash note must produce a banner callout"
        );
        assert!(
            callouts_mismatch.contains_key(&banner_idx),
            "mismatched content_hash note must display attached to the file banner"
        );

        // 3. Note on nonexistent line number -> displayed on file banner
        state.notes.clear();
        let nonexistent_line_note = ReviewNote {
            id: "nonexistent".into(),
            file: file.clone(),
            location: crate::core::notes::NoteLocation::line(
                crate::core::notes::DiffCoord::new_side(99999),
            ),
            text: "orphan note".into(),
            created_at: 102,
            content_hash: Some(LineHash::from_hex("87654321").unwrap()),
            ..Default::default()
        };
        add_note(&mut state.notes, "test_repo", "", nonexistent_line_note);
        let callouts_orphan = state.note_callouts(80);
        assert_eq!(
            callouts_orphan.len(),
            1,
            "orphan note must produce a banner callout"
        );
        assert!(
            callouts_orphan.contains_key(&banner_idx),
            "orphan note must display attached to the file banner"
        );

        // 4. Note without content_hash -> displayed on file banner
        state.notes.clear();
        let unhashed_note = ReviewNote {
            id: "unhashed".into(),
            file: file.clone(),
            location: crate::core::notes::NoteLocation::line(
                crate::core::notes::DiffCoord::new_side(1025),
            ),
            text: "unhashed note".into(),
            created_at: 103,
            content_hash: None,
            ..Default::default()
        };
        add_note(&mut state.notes, "test_repo", "", unhashed_note);
        let callouts_unhashed = state.note_callouts(80);
        assert_eq!(
            callouts_unhashed.len(),
            1,
            "unhashed note must produce a banner callout"
        );
        assert!(
            callouts_unhashed.contains_key(&banner_idx),
            "unhashed note must display attached to the file banner"
        );
    }

    #[test]
    fn test_multiline_note_anchors_to_last_line() {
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

        // Multi-line range 1025..=1027: complete hash over all captured rows
        let rows = vec![
            row_at_new(&state, 0, 1025).clone(),
            row_at_new(&state, 0, 1026).clone(),
            row_at_new(&state, 0, 1027).clone(),
        ];
        let valid_multiline = ReviewNote {
            id: "multi-valid".into(),
            file: file.clone(),
            location: crate::core::notes::NoteLocation::Range {
                start: crate::core::notes::DiffCoord::from_row(&rows[0]).unwrap(),
                end: crate::core::notes::DiffCoord::from_row(rows.last().unwrap()).unwrap(),
            },
            text: "multiline note".into(),
            created_at: 100,
            content_hash: LineHash::of_rows(&rows),
            original_source_rows: rows,
            ..Default::default()
        };
        add_note(&mut state.notes, "test_repo", "", valid_multiline);
        let callouts = state.note_callouts(80);
        assert_eq!(
            callouts.len(),
            1,
            "cleanly anchored multiline note must produce a callout"
        );
        assert!(
            !callouts.contains_key(&banner_idx),
            "multiline note anchored to last line must anchor inline, not on file banner"
        );

        // A hash over only the first row does not match the 3-row window
        state.notes.clear();
        let first_row = row_at_new(&state, 0, 1025).clone();
        let mismatch_multiline = ReviewNote {
            id: "multi-mismatch".into(),
            file,
            location: crate::core::notes::NoteLocation::Range {
                start: crate::core::notes::DiffCoord::from_row(&first_row).unwrap(),
                end: crate::core::notes::DiffCoord::from_row(row_at_new(&state, 0, 1027)).unwrap(),
            },
            text: "first line hash note".into(),
            created_at: 101,
            content_hash: LineHash::of_rows(std::slice::from_ref(&first_row)),
            ..Default::default()
        };
        add_note(&mut state.notes, "test_repo", "", mismatch_multiline);
        let callouts_mismatch = state.note_callouts(80);
        assert!(
            callouts_mismatch.contains_key(&banner_idx),
            "note with single-line hash must fail compound anchor across 3 lines and be placed on file banner"
        );
    }

    #[test]
    fn test_cross_hunk_selection_bridges_and_merges_hunks() {
        let diff = "\
diff --git a/test.rs b/test.rs
--- a/test.rs
+++ b/test.rs
@@ -10,3 +10,3 @@
 line 10
-line 11 old
+line 11 new
 line 12
@@ -30,3 +30,3 @@
 line 30
-line 31 old
+line 31 new
 line 32
";
        let file_lines: Vec<String> = (1..=50)
            .map(|i| {
                if i == 11 {
                    "line 11 new".to_string()
                } else if i == 31 {
                    "line 31 new".to_string()
                } else {
                    format!("line {i}")
                }
            })
            .collect();
        let content = file_lines.join("\n") + "\n";
        let mut new_map = HashMap::new();
        new_map.insert(PathBuf::from("test.rs"), content.clone());

        // Without notes, pipeline produces 2 hunks: @@ -10,3 @@ and @@ -30,3 @@
        let base_out = run_pipeline_full(
            diff,
            Some(new_map.clone()),
            None,
            PipelineOptions::default(),
        );
        assert_eq!(
            base_out.files[0].hunks.len(),
            2,
            "must initially have 2 hunks"
        );

        // Add note spanning lines 11 to 31 (spans both hunks and the gap
        // between them!). Provisional capture: plain context rows over the
        // span, exactly as a fresh note records its selection before
        // relocation.
        let provisional_rows: Vec<crate::core::wire::OutputRow> = (11u32..=31)
            .map(|n| crate::core::wire::OutputRow {
                kind: crate::core::parse::RowKind::Ctx,
                mov_side: None,
                old_line: Some(n),
                new_line: Some(n),
                runs: vec![crate::core::wire::OutputRun::new(
                    crate::core::merge::RunKind::Ctx,
                    file_lines[(n - 1) as usize].clone(),
                )],
                wholesale: false,
                group: None,
            })
            .collect();
        let note = ReviewNote {
            id: "cross-hunk".into(),
            file: "test.rs".into(),
            location: crate::core::notes::NoteLocation::Range {
                start: crate::core::notes::DiffCoord::from_row(&provisional_rows[0]).unwrap(),
                end: crate::core::notes::DiffCoord::from_row(provisional_rows.last().unwrap())
                    .unwrap(),
            },
            text: "Spans across hunk 1 and hunk 2".into(),
            original_source_rows: provisional_rows,
            content_hash: None,
            ..Default::default()
        };

        let mut db = HashMap::new();
        add_note(&mut db, "test_repo", "", note);

        let opts = PipelineOptions::default()
            .with_notes(Some(db.clone()), Some("test_repo".to_string()), None)
            .with_visual_context(4);

        let out = run_pipeline_full(diff, Some(new_map), None, opts);
        // The synthetic context bridges the gap, causing merge_adjacent_hunks
        // to merge them into 1!
        assert_eq!(
            out.files[0].hunks.len(),
            1,
            "bridged hunks must merge into a single hunk"
        );

        // Relocation: re-anchor the note to the actual output rows (the same
        // flow `diffuse notes create` applies after pipeline synthesis).
        let f = &out.files[0];
        let window: Vec<crate::core::wire::OutputRow> = f
            .iter_rows()
            .filter(|r| matches!(r.new_line, Some(n) if (11..=31).contains(&n)))
            .cloned()
            .collect();
        assert_eq!(window.len(), 21, "the merged hunk must cover the full span");
        let relocated = ReviewNote {
            location: crate::core::notes::NoteLocation::Range {
                start: crate::core::notes::DiffCoord::from_row(&window[0]).unwrap(),
                end: crate::core::notes::DiffCoord::from_row(window.last().unwrap()).unwrap(),
            },
            original_source_rows: window.clone(),
            content_hash: LineHash::of_rows(&window),
            ..db["test_repo"][""][Path::new("test.rs")][0].clone()
        };
        let mut db = HashMap::new();
        add_note(&mut db, "test_repo", "", relocated);

        let mut state = AppState::new(
            out,
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        state.notes = db;

        // The note must anchor inline to line 31, not on the file banner!
        let banner_idx = state.first_row_of_file(0);
        let callouts = state.note_callouts(80);
        assert!(
            !callouts.contains_key(&banner_idx),
            "must not be on file banner"
        );

        let target_row =
            state.note_target_row(0, &state.notes["test_repo"][""][Path::new("test.rs")][0]);
        assert_ne!(
            target_row, banner_idx,
            "target row must be inside the merged hunk"
        );
        assert!(
            callouts.contains_key(&target_row),
            "callout must be placed at target row"
        );
    }
}
