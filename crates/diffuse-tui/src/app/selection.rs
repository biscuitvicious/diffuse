//! Selection — anchor, confirmed selection and band computation.

use crate::types::Selection;

use super::AppState;

impl AppState {
    /// Line-coordinate selection over the current file, mirroring the
    /// reference `computeSelection`: anchor..cursor snapped to coordinate
    /// rows and clamped to the file. With no active anchor, the confirmed
    /// selection is returned when it lives in the current file.
    ///
    /// The span bounds are diff-row coordinates in display order, carrying
    /// both line numbers whenever the selected rows provide them.
    pub fn compute_selection(&self) -> Option<Selection> {
        let Some(anchor) = self.anchor else {
            return self
                .confirmed_sel
                .filter(|s| s.file_idx == self.current_file_idx());
        };
        let c_file = self.current_file_idx();
        let mut lo = anchor.min(self.row_idx);
        let mut hi = anchor.max(self.row_idx);
        if self.flat.get(anchor).map(|r| r.file_idx) != Some(c_file) {
            lo = self.first_row_of_file(c_file);
        }
        let fs = self.first_row_of_file(c_file);
        let fe = self.last_row_of_file(c_file);
        lo = lo.min(fe).max(fs);
        hi = hi.min(fe).max(fs);
        if hi < lo {
            hi = lo;
        }
        lo = self.next_coord_row(lo);
        hi = self.prev_coord_row(hi);
        if lo > hi {
            return None;
        }
        let first = self.flat.get(lo)?;
        let last = self.flat.get(hi)?;
        let r_first = self.row_of(first)?;
        let r_last = self.row_of(last)?;
        let start = diffuse_core::notes::DiffCoord::from_row(r_first)?;
        let end = diffuse_core::notes::DiffCoord::from_row(r_last)?;
        Some(Selection {
            file_idx: c_file,
            start,
            end,
        })
    }

    /// Clear any active visual anchor or confirmed selection.
    pub fn clear_selection(&mut self) {
        self.anchor = None;
        self.confirmed_sel = None;
        self.subline_sel = None;
        self.pending_subline_anchor = None;
        self.subline_pivot = None;
        self.sel_pivot = None;
        self.shift_selecting = false;
    }

    /// `v`/`V`: start a visual anchor selection at the cursor when idle, or
    /// clear any active selection (`anchor` or `confirmed_sel`) when already
    /// selecting.
    pub fn toggle_selection(&mut self) {
        if self.anchor.is_some() || self.confirmed_sel.is_some() {
            self.clear_selection();
        } else {
            self.anchor = Some(self.row_idx);
            self.sel_pivot = Some(self.row_idx);
            self.confirmed_sel = None;
            self.shift_selecting = false;
        }
    }

    /// `Shift+Up`/`Shift+Down`: start or extend a line selection within the
    /// current file, locking into `confirmed_sel` immediately so releasing
    /// Shift ends the selection round without relying on terminal key-release
    /// events.
    pub fn shift_select(&mut self, down: bool, steps: usize) {
        if self.flat.is_empty() || steps == 0 {
            return;
        }
        let cur_fi = self.current_file_idx();
        let file_first = self.first_row_of_file(cur_fi);
        let file_last = self.last_row_of_file(cur_fi);

        let step_in_file = |row_idx: &mut usize, vis_line: &mut usize| {
            for _ in 0..steps {
                if down {
                    if *row_idx < file_last {
                        *row_idx += 1;
                        *vis_line = 0;
                    }
                } else if *row_idx > file_first {
                    *row_idx -= 1;
                    *vis_line = 0;
                }
            }
        };

        if self.anchor.is_some() {
            step_in_file(&mut self.row_idx, &mut self.vis_line);
            return;
        }

        let pivot = if self.shift_selecting
            && self.confirmed_sel.is_some_and(|sel| sel.file_idx == cur_fi)
        {
            self.sel_pivot.unwrap_or(self.row_idx)
        } else {
            let p = self.row_idx;
            self.sel_pivot = Some(p);
            self.shift_selecting = true;
            p
        };

        step_in_file(&mut self.row_idx, &mut self.vis_line);
        self.anchor = Some(pivot);
        self.confirmed_sel = self.compute_selection();
        self.anchor = None;
    }
}

/// Compact O(1) predicate for the active visual selection band, replacing
/// full-changeset `Vec<bool>` materialization during viewport rendering.
#[derive(Clone, Copy, Debug)]
pub(crate) enum SelectionBand {
    Empty,
    AnchorRange { lo: usize, hi: usize },
    Confirmed(Selection),
}

impl SelectionBand {
    #[inline]
    pub(crate) fn contains(self, state: &AppState, idx: usize) -> bool {
        match self {
            Self::Empty => false,
            Self::AnchorRange { lo, hi } => {
                idx >= lo
                    && idx <= hi
                    && state
                        .flat
                        .get(idx)
                        .is_some_and(|r| !r.is_bottom_gap_divider())
            }
            Self::Confirmed(sel) => state
                .flat
                .get(idx)
                .filter(|item| item.file_idx == sel.file_idx)
                .and_then(|item| state.row_of(item))
                .is_some_and(|r| sel.contains_row(r)),
        }
    }
}

impl AppState {
    /// Compute the O(1) visual selection band predicate for the current frame.
    pub(crate) fn selection_band(&self) -> SelectionBand {
        if let Some(anchor) = self.anchor {
            let c_file = self.current_file_idx();
            let lo = anchor.min(self.row_idx);
            let hi = anchor.max(self.row_idx);
            let lo = if self.flat.get(anchor).map(|r| r.file_idx) != Some(c_file) {
                self.first_row_of_file(c_file)
            } else {
                lo
            };
            let fs = self.first_row_of_file(c_file);
            let fe = self.last_row_of_file(c_file);
            let start = fs.max(lo);
            let end = fe.min(hi);
            if start <= end && start < self.flat.len() {
                SelectionBand::AnchorRange {
                    lo: start,
                    hi: end.min(self.flat.len() - 1),
                }
            } else {
                SelectionBand::Empty
            }
        } else if let Some(conf) = self.confirmed_sel
            && conf.file_idx == self.current_file_idx()
        {
            SelectionBand::Confirmed(conf)
        } else {
            SelectionBand::Empty
        }
    }

    /// Set of flat rows inside the visual selection band (anchor active or a
    /// confirmed selection), mirroring `component_render`'s band computation.
    #[cfg(test)]
    pub(crate) fn band_rows(&self) -> Vec<bool> {
        let mut set = vec![false; self.flat.len()];
        if let Some(anchor) = self.anchor {
            let c_file = self.current_file_idx();
            let lo = anchor.min(self.row_idx);
            let hi = anchor.max(self.row_idx);
            let lo = if self.flat.get(anchor).map(|r| r.file_idx) != Some(c_file) {
                self.first_row_of_file(c_file)
            } else {
                lo
            };
            let fs = self.first_row_of_file(c_file);
            let fe = self.last_row_of_file(c_file);
            for i in fs.max(lo)..=fe.min(hi) {
                if i < set.len() && !self.flat[i].is_bottom_gap_divider() {
                    set[i] = true;
                }
            }
        } else if let Some(conf) = &self.confirmed_sel
            && conf.file_idx == self.current_file_idx()
        {
            for (i, item) in self.flat.iter().enumerate() {
                if item.file_idx != conf.file_idx {
                    continue;
                }
                if let Some(r) = self.row_of(item)
                    && conf.contains_row(r)
                {
                    set[i] = true;
                }
            }
        }
        set
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use crate::{
        app::{AppState, temp_notes_path},
        core::{PipelineOptions, pipeline::run_pipeline_full, wire::PipelineOutput},
    };

    fn sample_output() -> PipelineOutput {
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
        let new_content = [(
        PathBuf::from("filesystem.rs"),
        "fn test() {\n    let x = 1;\n    // new comment — em dash updated\n    let y = 2;\n}\n"
            .to_string(),
    )]
    .into_iter()
    .collect();
        let old_content = [(
            PathBuf::from("filesystem.rs"),
            "fn test() {\n    let x = 1;\n    // old comment — em dash\n}\n".to_string(),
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

    /// Primary display number of a selection bound (new side preferred).
    fn coord_num(c: diffuse_core::notes::DiffCoord) -> u32 {
        c.new_line_num
            .or(c.old_line_num)
            .map(|n| n.get())
            .unwrap_or(0)
    }

    #[test]
    fn test_selection_anchor_span_snaps_to_coord_rows() {
        let mut state = AppState::new(
            sample_output(),
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        // flat[0] is the file header (no coordinate); AppState starts on the
        // first coordinate row (1020). The engine pads the hunk with empty
        // above-context rows (1022-1024), then the real rows: ctx
        // " let x = 1;" (1025), the mod pair (1026), the add (1027). Walk to
        // the first real row, anchor, extend over the mod.
        for _ in 0..3 {
            state.move_down();
        }
        state.toggle_selection();
        state.move_down();
        state.move_down();

        let sel = state
            .compute_selection()
            .expect("anchor over coordinate rows must yield a selection");
        assert_eq!(sel.file_idx, 0);
        assert!(
            coord_num(sel.start) < coord_num(sel.end),
            "range must span two rows"
        );
        assert_eq!(coord_num(sel.start), 1025);
        assert_eq!(coord_num(sel.end), 1027);
        assert!(
            sel.start.new_line_num.is_some() && sel.end.new_line_num.is_some(),
            "a range led by a new-side row carries new-side numbers on both bounds"
        );
    }

    #[test]
    fn test_selection_v_toggle_clears_and_shift_band_renders() {
        let mut state = AppState::new(
            sample_output(),
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        for _ in 0..3 {
            state.move_down();
        }
        state.toggle_selection();
        state.move_down();
        state.move_down();

        let frame = state.render_frame(100, 30);
        assert!(
            frame.contains("\x1b[48;5;235m"),
            "an active anchor must band the rows between anchor and cursor"
        );

        state.toggle_selection();
        assert!(state.anchor.is_none(), "second v clears the anchor");
        assert!(
            state.confirmed_sel.is_none(),
            "second v clears the selection rather than confirming"
        );

        state.shift_select(false, 2);
        assert!(state.anchor.is_none(), "shift-select locks confirmed_sel");
        let sel = state
            .confirmed_sel
            .expect("shift-select must record a selection");
        assert_eq!(coord_num(sel.start), 1025);
        assert_eq!(coord_num(sel.end), 1027);

        let frame2 = state.render_frame(100, 30);
        assert!(
            frame2.contains("\x1b[48;5;235m"),
            "a confirmed selection must keep banding its coordinate range"
        );
    }

    #[test]
    fn test_selection_requires_coord_rows() {
        let mut state = AppState::new(
            sample_output(),
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        // Anchor on the file header (no coordinate) and confirm in place: the
        // range collapses onto the header which carries no line number, so
        // the reference computes no selection.
        state.row_idx = 0;
        state.vis_line = 0;
        state.toggle_selection();
        assert!(
            state.compute_selection().is_none(),
            "header has no coordinate"
        );
        state.toggle_selection();
        assert!(state.anchor.is_none());
        assert!(state.confirmed_sel.is_none(), "header has no coordinate");

        // Anchoring on the header then walking onto a coordinate row snaps
        // the low end down to the first coordinate row of the file.
        let mut state = AppState::new(
            sample_output(),
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        state.row_idx = 0;
        state.vis_line = 0;
        state.toggle_selection();
        state.move_down();
        let sel = state
            .compute_selection()
            .expect("anchor over the header must snap to a coordinate row");
        assert_eq!(
            coord_num(sel.start),
            1022,
            "snap to the first padded ctx row"
        );
        assert_eq!(coord_num(sel.end), 1022);
    }

    #[test]
    fn test_selection_non_coord_gap_returns_none_when_snapping_inverts() {
        let mut state = AppState::new(
            sample_output(),
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        // Insert non-coordinate divider rows between two coordinate rows.
        state
            .flat
            .insert(2, crate::types::FlatRow::hunk_divider(0, 0));
        state
            .flat
            .insert(3, crate::types::FlatRow::hunk_divider(0, 0));

        state.anchor = Some(2);
        state.row_idx = 3;

        assert!(
            state.compute_selection().is_none(),
            "selection spanning exclusively non-coordinate rows must return None when snapping crosses"
        );
    }

    #[test]
    fn test_selection_loc_label_formatting() {
        use crate::types::Selection;
        use diffuse_core::notes::DiffCoord;

        let sel_mod = Selection {
            file_idx: 0,
            start: DiffCoord::both(1615, 1617),
            end: DiffCoord::both(1616, 1618),
        };
        assert_eq!(
            sel_mod.loc_label(Path::new("src/wire.rs")),
            "src/wire.rs:1617-1618"
        );

        let sel_mixed = Selection {
            file_idx: 0,
            start: DiffCoord::both(8, 12),
            end: DiffCoord::old_side(10),
        };
        assert_eq!(
            sel_mixed.loc_label(Path::new("src/types.rs")),
            "src/types.rs:12-old 10"
        );

        let sel_single = Selection {
            file_idx: 0,
            start: DiffCoord::both(8, 12),
            end: DiffCoord::both(8, 12),
        };
        assert_eq!(
            sel_single.loc_label(Path::new("src/types.rs")),
            "src/types.rs:12"
        );

        let sel_old_only = Selection {
            file_idx: 0,
            start: DiffCoord::old_side(5),
            end: DiffCoord::old_side(10),
        };
        assert_eq!(
            sel_old_only.loc_label(Path::new("src/lib.rs")),
            "src/lib.rs:old 5-old 10"
        );
    }

    #[test]
    fn test_selection_band_matches_band_rows_across_all_modes() {
        let mut state = AppState::new(
            sample_output(),
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        // 1. Empty selection
        let band = state.selection_band();
        let expected = state.band_rows();
        for (i, &exp) in expected.iter().enumerate() {
            assert_eq!(band.contains(&state, i), exp, "empty band mismatch at {i}");
        }

        // 2. Active anchor spanning rows including file header and diff rows
        state.anchor = Some(0);
        state.row_idx = state.flat.len().saturating_sub(1);
        let band = state.selection_band();
        let expected = state.band_rows();
        for (i, &exp) in expected.iter().enumerate() {
            assert_eq!(band.contains(&state, i), exp, "anchor band mismatch at {i}");
        }

        // 3. Confirmed selection (via Shift-Down)
        state.clear_selection();
        state.row_idx = 0;
        state.shift_select(true, state.flat.len());
        assert!(state.anchor.is_none());
        assert!(state.confirmed_sel.is_some());
        let band = state.selection_band();
        let expected = state.band_rows();
        for (i, &exp) in expected.iter().enumerate() {
            assert_eq!(
                band.contains(&state, i),
                exp,
                "confirmed band mismatch at {i}"
            );
        }
    }

    #[test]
    fn test_shift_select_edge_cases_empty_zero_clamp_and_anchor_extension() {
        // Empty flat and steps == 0 are safe no-ops.
        let mut state = AppState::new(
            sample_output(),
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        let start_row = state.row_idx;
        state.shift_select(true, 0);
        assert_eq!(state.row_idx, start_row);
        assert!(state.confirmed_sel.is_none());

        state.flat.clear();
        state.shift_select(true, 2);
        assert!(state.confirmed_sel.is_none());

        // Shift-Up clamps at file_first (row 0).
        let mut state = AppState::new(
            sample_output(),
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        state.row_idx = 1;
        state.shift_select(false, 5);
        assert_eq!(state.row_idx, 0, "Shift-Up must clamp at file_first");
        assert!(state.confirmed_sel.is_some());

        // Shift-Down/Up while a `v` anchor is active extends the anchor without
        // clearing it.
        let mut state = AppState::new(
            sample_output(),
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        for _ in 0..3 {
            state.move_down();
        }
        let anchor_row = state.row_idx;
        state.toggle_selection();
        state.shift_select(true, 2);
        assert_eq!(state.anchor, Some(anchor_row));
        assert_eq!(state.row_idx, anchor_row + 2);
        assert!(state.confirmed_sel.is_none());
        state.shift_select(false, 1);
        assert_eq!(state.anchor, Some(anchor_row));
        assert_eq!(state.row_idx, anchor_row + 1);
    }
}
