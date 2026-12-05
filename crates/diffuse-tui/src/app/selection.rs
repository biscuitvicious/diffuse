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

    /// `v`/`V`: start the anchor at the cursor, or confirm the range into a
    /// selection. Mirror of the reference `v` handler.
    pub fn start_or_confirm_selection(&mut self) {
        match self.anchor {
            None => {
                self.anchor = Some(self.row_idx);
                self.sel_pivot = Some(self.row_idx);
                self.confirmed_sel = None;
            }
            Some(_) => {
                self.confirmed_sel = self.compute_selection();
                self.anchor = None;
            }
        }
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
mod tests;
