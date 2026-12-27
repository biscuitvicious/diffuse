//! Hunk divider, gap divider, and trailing context line calculations.

use crate::app::AppState;

/// Compact O(1) predicate for the current hunk's line-number envelope,
/// replacing full-changeset `Vec<bool>` scans during viewport rendering.
#[derive(Clone, Copy, Debug)]
pub(crate) struct HunkCtxExtent {
    file_idx: usize,
    old_lo: u32,
    old_hi: u32,
    new_lo: u32,
    new_hi: u32,
}

impl HunkCtxExtent {
    #[inline]
    pub(crate) fn contains(self, state: &AppState, idx: usize) -> bool {
        let Some(item) = state.flat.get(idx) else {
            return false;
        };
        if item.file_idx != self.file_idx || !item.is_diff_row() {
            return false;
        }
        let Some(r) = state.row_of(item) else {
            return false;
        };
        if let Some(nl) = r.new_line
            && nl >= self.new_lo
            && nl < self.new_hi
        {
            return true;
        }
        r.old_line
            .is_some_and(|ol| ol >= self.old_lo && ol < self.old_hi)
    }
}

impl AppState {
    /// Returns the number of visual lines taken by a hunk divider at
    /// `content_width`.
    pub fn hunk_div_seg_count(&self, fi: usize, hi: usize, content_width: usize) -> usize {
        let Some(f) = self.active_output().files.get(fi) else {
            return 1;
        };
        let Some(hunk) = f.hunks.get(hi) else {
            return 1;
        };
        let hidden_gap = self.hunk_leading_gap(fi, hi);
        let txt = crate::view::diff_grid::hunk_divider_text(
            crate::render::Badge {
                idx: hi,
                total: Some(f.hunks.len()),
            },
            hunk,
            hidden_gap,
        );
        crate::view::diff_grid::divider_seg_count(&txt, content_width)
    }

    /// Returns the number of visual lines taken by a trailing gap divider at
    /// `content_width`.
    pub fn bottom_gap_seg_count(&self, fi: usize, content_width: usize) -> usize {
        let gap = self.hunk_trailing_gap(fi);
        if gap == 0 {
            return 0;
        }
        let txt = crate::view::diff_grid::bottom_gap_divider_text(gap);
        crate::view::diff_grid::divider_seg_count(&txt, content_width)
    }

    /// Computes the visual line offset of the bottom gap divider of `file[fi]`
    /// from pre-calculated layout arrays.
    pub(crate) fn bottom_divider_vis_line_from_layout(
        &self,
        fi: usize,
        starts: &[usize],
    ) -> Option<usize> {
        if self.raw_diff || self.hunk_trailing_gap(fi) == 0 {
            return None;
        }
        let bot_row = self
            .flat
            .iter()
            .position(|r| r.file_idx == fi && r.is_bottom_gap_divider())?;
        starts.get(bot_row).copied()
    }

    /// Visual line offset where the bottom (trailing gap) divider of `file[fi]`
    /// starts, or `None` if the file has no trailing gap or raw diff mode is
    /// active.
    pub fn bottom_divider_vis_line(&self, fi: usize, content_width: usize) -> Option<usize> {
        let callouts = self.note_callouts(content_width);
        let (starts, _, _, _, _) = self.compute_geometry(content_width, &callouts);
        self.bottom_divider_vis_line_from_layout(fi, &starts)
    }

    /// Visual line offset where hunk divider `hi` of `file[fi]` starts.
    /// If `hi >= hunks.len()`, targets the bottom gap divider of `file[fi]`.
    pub fn hunk_divider_vis_line(
        &self,
        fi: usize,
        hi: usize,
        content_width: usize,
    ) -> Option<usize> {
        let is_bottom = self
            .active_output()
            .files
            .get(fi)
            .is_some_and(|f| hi >= f.hunks.len());
        if is_bottom {
            return self.bottom_divider_vis_line(fi, content_width);
        }
        let hs = self
            .hunk_starts
            .iter()
            .find(|hs| hs.file == fi && hs.hunk == hi)?;
        let (starts, _, _, _) = self.visual_geometry(content_width);
        starts.get(hs.flat).copied()
    }

    /// Compact O(1) line-number envelope of the current hunk for gutter
    /// highlighting.
    pub(crate) fn current_hunk_ctx_extent(&self) -> Option<HunkCtxExtent> {
        let hi = self.current_hunk()?;
        let fi = self.current_file_idx();
        self.hunk_ctx_extent_for(fi, hi)
    }

    /// Compact O(1) line-number envelope of `(fi, hi)` for gutter
    /// highlighting.
    pub(crate) fn hunk_ctx_extent_for(&self, fi: usize, hi: usize) -> Option<HunkCtxExtent> {
        let f = self.active_output().files.get(fi)?;
        let h = f.hunks.get(hi)?;
        Some(HunkCtxExtent {
            file_idx: fi,
            old_lo: h.old_start,
            old_hi: h.old_start + h.old_count,
            new_lo: h.new_start,
            new_hi: h.new_start + h.new_count,
        })
    }

    /// Marks all rows belonging to the current hunk envelope for gutter
    /// highlight.
    #[cfg(test)]
    pub(crate) fn hunk_ctx_extent_rows(&self) -> Vec<bool> {
        let mut set = vec![false; self.flat.len()];
        let Some(hi) = self.current_hunk() else {
            return set;
        };
        let fi = self.current_file_idx();
        let f = self
            .active_output()
            .files
            .get(fi)
            .expect("current file index out of bounds in output.files");
        let h = f
            .hunks
            .get(hi)
            .expect("current hunk index out of bounds in f.hunks");
        let old_lo = h.old_start;
        let old_hi = h.old_start + h.old_count;
        let new_lo = h.new_start;
        let new_hi = h.new_start + h.new_count;

        for (i, item) in self.flat.iter().enumerate() {
            if item.file_idx != fi || !item.is_diff_row() {
                continue;
            }
            let Some(r) = self.row_of(item) else {
                continue;
            };
            if let Some(nl) = r.new_line
                && nl >= new_lo
                && nl < new_hi
            {
                set[i] = true;
                continue;
            }
            if let Some(ol) = r.old_line
                && ol >= old_lo
                && ol < old_hi
            {
                set[i] = true;
            }
        }
        set
    }

    /// Return the number of hidden lines preceding hunk `hi` in file `fi`.
    pub fn hunk_leading_gap(&self, fi: usize, hi: usize) -> usize {
        let Some(f) = self.active_output().files.get(fi) else {
            return 0;
        };
        crate::render::hunk_leading_gap(f, hi)
    }

    /// Return the number of hidden trailing lines after the last hunk in file
    /// `fi`.
    pub fn hunk_trailing_gap(&self, fi: usize) -> usize {
        self.active_output()
            .files
            .get(fi)
            .map_or(0, crate::app::flat::file_trailing_gap)
    }

    /// Determine the context expansion indicator icon for visual segment
    /// `s_idx` of row `flat_idx` with segment counts `seg_counts`.
    #[must_use]
    pub fn hunk_expand_icon_for_segment(
        &self,
        flat_idx: usize,
        s_idx: usize,
        seg_counts: &[usize],
    ) -> Option<crate::types::HunkExpandIcon> {
        let item = self.flat.get(flat_idx)?;
        if !item.is_diff_row() {
            return None;
        }
        let fi = item.file_idx;
        let hi = item.hunk_idx()?;

        // Fast-path for interior rows: if flat_idx has >= 1 diff row before it
        // and >= 1 diff row after it within the same hunk, it can never match
        // visual line 0 or total_vis - 1, and returns None in O(1).
        let is_same_hunk_diff = |idx: usize| {
            self.flat
                .get(idx)
                .is_some_and(|r| r.file_idx == fi && r.hunk_idx() == Some(hi) && r.is_diff_row())
        };
        if flat_idx >= 1 && is_same_hunk_diff(flat_idx - 1) && is_same_hunk_diff(flat_idx + 1) {
            return None;
        }

        let mut start = flat_idx;
        while start > 0
            && self.flat[start - 1].file_idx == fi
            && self.flat[start - 1].hunk_idx() == Some(hi)
            && self.flat[start - 1].is_diff_row()
        {
            start -= 1;
        }

        let mut end = flat_idx;
        while end + 1 < self.flat.len()
            && self.flat[end + 1].file_idx == fi
            && self.flat[end + 1].hunk_idx() == Some(hi)
            && self.flat[end + 1].is_diff_row()
        {
            end += 1;
        }

        let row_segs = |r: usize| -> usize {
            if seg_counts.len() == self.flat.len() {
                seg_counts[r]
            } else if seg_counts.len() == 1 {
                seg_counts[0]
            } else {
                1
            }
        };

        let mut total_vis = 0;
        let mut hunk_vis = 0;
        for r in start..=end {
            let n = row_segs(r);
            if r < flat_idx {
                hunk_vis += n;
            } else if r == flat_idx {
                hunk_vis += s_idx;
            }
            total_vis += n;
        }

        let has_above = self.hunk_leading_gap(fi, hi) > 0;
        let f = self.active_output().files.get(fi)?;
        let has_below = if hi + 1 < f.hunks.len() {
            self.hunk_leading_gap(fi, hi + 1) > 0
        } else {
            self.hunk_trailing_gap(fi) > 0
        };

        if total_vis == 1 {
            return if has_above && has_below {
                Some(crate::types::HunkExpandIcon::Both)
            } else if has_above {
                Some(crate::types::HunkExpandIcon::Up)
            } else if has_below {
                Some(crate::types::HunkExpandIcon::Down)
            } else {
                None
            };
        }

        if hunk_vis == 0 {
            return if has_above {
                Some(crate::types::HunkExpandIcon::Up)
            } else {
                None
            };
        }

        if hunk_vis + 1 == total_vis {
            return if has_below {
                Some(crate::types::HunkExpandIcon::Down)
            } else {
                None
            };
        }

        None
    }
}

#[cfg(test)]
mod tests;
