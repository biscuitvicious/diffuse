//! Visual line height caching, geometry projection, and cursor coordinate
//! calculation.

use std::{
    collections::HashMap,
    panic::Location,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Instant,
    vec::Vec,
};

use rayon::prelude::*;

use crate::{
    app::AppState,
    core::{counts::FileCounts, wire::OutputFile},
    render::{
        Badge, RunProjection, is_left_active, is_right_active, row_display_visual_width,
        runs_visual_width, width::display_width,
    },
    types::{FlatRow, FlatRowKind, LineNumTracking},
    view::diff_grid::{
        bottom_gap_divider_text, divider_salient_width, file_header_text_with_prefix,
        hunk_divider_text,
    },
};

/// Minimum flat row count before populating [`IntrinsicWidths`] in parallel
/// via Rayon; smaller diffs measure sequentially to avoid wakeup overhead.
const PARALLEL_WIDTH_THRESHOLD: usize = 512;

/// Dedicated Rayon pool for interactive UI work (visual geometry). Backend
/// streaming and reload workers use the global Rayon pool, so UI work runs on
/// its own threads and never waits behind backend jobs.
pub(crate) fn ui_pool() -> &'static rayon::ThreadPool {
    static POOL: OnceLock<rayon::ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| {
        // UI threads get raised priority where allowed (Windows and macOS;
        // on Linux that needs root) and use at most half the cores, capped,
        // so the main loop and backend still have CPU time.
        let threads = std::thread::available_parallelism()
            .map(|p| p.get().div_ceil(2).clamp(1, 4))
            .unwrap_or(2);
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|i| format!("diffuse-ui-{i}"))
            .start_handler(|_| diffuse_core::priority::raise_current_thread_priority())
            .build()
            .expect("build interactive UI thread pool")
    })
}

/// Sentinel stored in [`IntrinsicWidthsData::Split::pane_w`] left-width slot
/// for non-diff rows (file headers, gap dividers), whose full-width value
/// lives in the right-width slot.
const SPLIT_NON_DIFF_SENTINEL: u32 = u32::MAX;

#[derive(Clone, Copy, PartialEq, Eq)]
struct IntrinsicWidthsKey {
    raw_diff: bool,
    word_diff: bool,
    side_by_side: bool,
    projection_mode: crate::types::ProjectionMode,
    col_offset: usize,
    is_initial_streaming: bool,
    flat_len: usize,
    hunk_starts_len: usize,
}

enum IntrinsicWidthsData {
    Unified {
        row_w: Vec<u32>,
        /// For `raw_diff == true`, `(flat_idx, line1_width, line2_width)` in
        /// ascending `flat_idx` order for every `FileHeader` row.
        raw_header_w: Vec<(usize, u32, u32)>,
    },
    Split {
        pane_w: Vec<(u32, u32)>,
    },
}

/// Width-independent per-row and hunk-divider visual widths, reusable across
/// terminal resizes, scrollbar toggles, line-number width changes, and note
/// mutations. Invalidated only by [`AppState::bump_content`].
pub(crate) struct IntrinsicWidths {
    key: IntrinsicWidthsKey,
    common_prefix: Option<PathBuf>,
    total_counts: FileCounts,
    data: IntrinsicWidthsData,
    /// Salient visual width for each `hunk_starts[k]` divider (empty in raw
    /// diff mode).
    hunk_div_w: Vec<u32>,
}

/// Cached visual layout: prefix sums of per-row visual heights plus the
/// note callouts folded into them. Any mutation of diff content, flat
/// layout, or notes must clear it via [`AppState::bump_content`] or
/// [`AppState::bump_notes`]; frame rendering then seeks the viewport by
/// binary search instead of remeasuring the whole content.
#[derive(Clone, Default)]
pub(crate) struct CachedGeometry {
    pub(crate) content_width: usize,
    pub(crate) old_line_num_width: usize,
    pub(crate) new_line_num_width: usize,
    pub(crate) show_old_line_gutter: Option<bool>,
    pub(crate) raw_diff: bool,
    pub(crate) col_offset: usize,
    pub(crate) word_diff: bool,
    pub(crate) side_by_side: bool,
    pub(crate) projection_mode: crate::types::ProjectionMode,
    pub(crate) starts: Vec<usize>,
    pub(crate) counts: Vec<usize>,
    pub(crate) seg_counts: Vec<usize>,
    pub(crate) nav_counts: Vec<usize>,
    pub(crate) total_vis_lines: usize,
    pub(crate) callouts: HashMap<usize, Vec<ratatui::text::Line<'static>>>,
    pub(crate) common_prefix: Option<PathBuf>,
    pub(crate) total_counts: FileCounts,
}

/// Visual width of the context expansion arrow gutter column in the TUI.
pub const EXPAND_GUTTER_WIDTH: usize = 1;

/// Minimum remaining content columns required for the old-line number gutter
/// to automatically activate.
pub const MIN_CONTENT_COLS_FOR_OLD_GUTTER: usize = 100;

impl AppState {
    /// Bump after any mutation of diff content (files, hunks, rows, flat
    /// layout): invalidates cached visual geometry and intrinsic widths.
    #[track_caller]
    pub(crate) fn bump_content(&mut self) {
        self.geo_cache.iter_mut().for_each(|slot| *slot = None);
        self.intrinsic_widths = None;
        self.file_browser_tree = None;
        self.hover = None;
        self.file_browser_hover = None;
        self.subline_sel = None;
        self.pending_subline_anchor = None;
        self.subline_pivot = None;
        tracing::debug!(
            caller = %Location::caller(),
            "geometry cache invalidated (content)"
        );
    }

    /// Bump after any mutation of the review-notes database: note callouts
    /// feed row heights, invalidating cached visual geometry.
    #[track_caller]
    pub(crate) fn bump_notes(&mut self) {
        self.geo_cache.iter_mut().for_each(|slot| *slot = None);
        self.hover = None;
        self.file_browser_hover = None;
        self.subline_sel = None;
        self.pending_subline_anchor = None;
        self.subline_pivot = None;
        tracing::debug!(
            caller = %Location::caller(),
            "geometry cache invalidated (notes)"
        );
    }

    /// Returns the effective content width considering terminal width,
    /// scrollbar reservations, and last rendered content width.
    pub(crate) fn effective_content_width(&self) -> usize {
        if self.last_content_width > 0 {
            self.last_content_width
        } else if self.terminal_width > 0 {
            if self.raw_diff {
                self.terminal_width
            } else {
                self.terminal_width.saturating_sub(1)
            }
        } else {
            80
        }
    }

    /// Returns true if the old line number gutter is active for the given
    /// `content_width`.
    ///
    /// When `show_old_line_gutter` is `None` (auto), activates only when old
    /// lines exist (`old_line_num.width > 0`) and diff content still has at
    /// least 100 columns remaining after expanding the old-line gutter.
    /// When `Some(true)`, forces the old-line gutter visible as long as
    /// content width fits the expanded gutter.
    /// When `Some(false)`, forces the old-line gutter hidden.
    #[inline]
    pub fn is_old_line_gutter_active(&self, content_width: usize) -> bool {
        if self.old_line_num.width == 0 {
            return false;
        }
        let expanded_gutter_w = EXPAND_GUTTER_WIDTH
            + diffuse_render::dual_gutter_width(self.old_line_num.width, self.new_line_num.width);
        // In Left projection the old line number is the sole line-number
        // column, so always display it whenever it fits.
        if self.effective_projection_mode() == crate::types::ProjectionMode::Left {
            return content_width > expanded_gutter_w;
        }
        match self.show_old_line_gutter {
            Some(true) => content_width > expanded_gutter_w,
            Some(false) => false,
            None => {
                content_width.saturating_sub(expanded_gutter_w) >= MIN_CONTENT_COLS_FOR_OLD_GUTTER
            }
        }
    }

    /// Visual width of the line number prefix gutter for a specific content
    /// width.
    #[inline]
    pub fn gutter_width_for(&self, content_width: usize) -> usize {
        let old_w = if self.is_old_line_gutter_active(content_width) {
            self.old_line_num.width
        } else {
            0
        };
        diffuse_render::dual_gutter_width(old_w, self.new_line_num.width) + EXPAND_GUTTER_WIDTH
    }

    /// Visual width of the line number prefix gutter for current effective
    /// content width.
    #[inline]
    pub fn gutter_width(&self) -> usize {
        self.gutter_width_for(self.effective_content_width())
    }

    /// Visual widths of the left and right pane gutters in side-by-side mode,
    /// each reserving [`EXPAND_GUTTER_WIDTH`] for the context-expansion arrow
    /// column followed by its line-number gutter.
    #[inline]
    pub(crate) fn split_gutter_widths(&self) -> (usize, usize) {
        (
            EXPAND_GUTTER_WIDTH + diffuse_render::gutter_width(self.old_line_num.width),
            EXPAND_GUTTER_WIDTH + diffuse_render::gutter_width(self.new_line_num.width),
        )
    }

    /// Returns true if `width` (the full terminal width in columns) is wide
    /// enough to auto-enable side-by-side split mode alongside the left-hand
    /// file browser pane (see
    /// [`crate::file_browser::AUTO_SPLIT_MIN_TERM_COLS`]).
    pub fn is_wide_enough_for_side_by_side(&self, width: usize) -> bool {
        width >= crate::file_browser::AUTO_SPLIT_MIN_TERM_COLS
    }

    /// Returns true if side-by-side (split) layout is currently active.
    ///
    /// Raw diff mode always displays in unified mode (not split), so this
    /// returns false when `raw_diff` is active even if `side_by_side` is
    /// set to true.
    #[inline]
    pub fn is_side_by_side(&self) -> bool {
        self.side_by_side && !self.raw_diff
    }

    /// Assert that `content_width` can accommodate the line number prefix
    /// gutter plus at least one column of code text; fails fast with an
    /// informative error otherwise.
    #[inline]
    pub fn assert_content_width_fits_gutter(&self, content_width: usize) {
        if self.is_side_by_side() {
            let (left_w, right_w) = diffuse_render::split_pane_widths(content_width);
            let (left_gutter_w, right_gutter_w) = self.split_gutter_widths();
            if left_w <= left_gutter_w || right_w <= right_gutter_w {
                panic!(
                    "terminal content width ({content_width}) is too narrow for side-by-side layout: panes require {left_gutter_w} and {right_gutter_w} columns for gutters"
                );
            }
            return;
        }
        let gutter_w = self.gutter_width_for(content_width);
        if content_width <= gutter_w {
            panic!(
                "terminal content width ({content_width}) is too narrow: line number gutter requires {gutter_w} columns (max line number is {}, width is {})",
                self.new_line_num.max_num, self.new_line_num.width
            );
        }
    }

    fn compute_line_num_widths(&self) -> (u32, u32, usize, usize) {
        let mut old_max: u32 = 0;
        let mut new_max: u32 = 0;
        for (fi, file) in self.active_output().files.iter().enumerate() {
            if self.collapsed_files.contains(&fi) {
                continue;
            }
            let (file_old_max, file_new_max) = Self::file_max_line_nums(file, self.raw_diff);
            if file_old_max > old_max {
                old_max = file_old_max;
            }
            if file_new_max > new_max {
                new_max = file_new_max;
            }
        }
        let eff_proj = self.effective_projection_mode();
        if eff_proj == crate::types::ProjectionMode::Left {
            new_max = 0;
        } else if eff_proj == crate::types::ProjectionMode::Right {
            old_max = 0;
        }
        let new_old_width = if eff_proj == crate::types::ProjectionMode::Right {
            0
        } else {
            LineNumTracking::compute_width(old_max, self.explicit_line_num_width)
        };
        let new_new_width = if eff_proj == crate::types::ProjectionMode::Left {
            0
        } else {
            LineNumTracking::compute_width(new_max, self.explicit_line_num_width)
        };
        (old_max, new_max, new_old_width, new_new_width)
    }

    /// Updates `old_line_num` and `new_line_num` widths and maxima across all
    /// uncollapsed files in O(files) without recomputing visual geometry.
    pub(crate) fn update_line_num_width_fields(&mut self) {
        let (old_max, new_max, new_old_width, new_new_width) = self.compute_line_num_widths();
        self.old_line_num.max_num = old_max;
        self.new_line_num.max_num = new_max;
        self.old_line_num.width = new_old_width;
        self.new_line_num.width = new_new_width;
    }

    /// Recalculates the maximum old and new line numbers across all
    /// loaded/uncollapsed files in the grid by inspecting the tail of each
    /// file (O(files)), re-anchoring scroll if either gutter width changed.
    pub fn recalculate_line_num_width(&mut self) {
        let (old_max, new_max, new_old_width, new_new_width) = self.compute_line_num_widths();
        self.old_line_num.max_num = old_max;
        self.new_line_num.max_num = new_max;

        if new_old_width != self.old_line_num.width || new_new_width != self.new_line_num.width {
            let cw = self.effective_content_width();
            let cursor_screen_y = (!self.flat.is_empty()).then(|| {
                let old_geo = self.cached_geometry(cw);
                let old_min_vis = old_geo.starts.get(self.row_idx).copied().unwrap_or(0);
                let old_nav = old_geo.nav_counts.get(self.row_idx).copied().unwrap_or(1);
                let old_cursor_vis = old_min_vis + self.vis_line.min(old_nav.saturating_sub(1));
                (old_cursor_vis as isize) - (self.scroll as isize)
            });
            self.old_line_num.width = new_old_width;
            self.new_line_num.width = new_new_width;
            self.bump_content();
            if let Some(screen_y) = cursor_screen_y {
                let new_geo = self.cached_geometry(cw);
                let new_min_vis = new_geo.starts.get(self.row_idx).copied().unwrap_or(0);
                let new_nav = new_geo.nav_counts.get(self.row_idx).copied().unwrap_or(1);
                let new_cursor_vis = new_min_vis + self.vis_line.min(new_nav.saturating_sub(1));
                let new_scroll = ((new_cursor_vis as isize) - screen_y).max(0) as usize;
                let max_rows = self.viewport_height.max(1);
                let max_scroll = new_geo.total_vis_lines.saturating_sub(max_rows);
                self.scroll = new_scroll.min(max_scroll);
            }
        }
    }

    /// Inspect the tail hunk header of a single file to determine its highest
    /// old and new line numbers directly without scanning any rows.
    pub fn file_max_line_nums(file: &OutputFile, raw_diff: bool) -> (u32, u32) {
        let hunks = if raw_diff && !file.raw_hunks.is_empty() {
            &file.raw_hunks
        } else {
            &file.hunks
        };
        if let Some(last_hunk) = hunks.last() {
            let old_max = if last_hunk.old_count > 0 {
                last_hunk.old_start + last_hunk.old_count - 1
            } else {
                0
            };
            let new_max = if last_hunk.new_count > 0 {
                last_hunk.new_start + last_hunk.new_count - 1
            } else {
                0
            };
            (old_max, new_max)
        } else {
            let old_count = file.old_line_count as u32;
            let new_count = file.new_line_count as u32;
            (old_count, new_count)
        }
    }

    /// Inspect the tail hunk header of a single file to determine its highest
    /// line number directly without scanning any rows.
    pub fn file_max_line_num(file: &OutputFile, raw_diff: bool) -> u32 {
        let (old_max, new_max) = Self::file_max_line_nums(file, raw_diff);
        old_max.max(new_max)
    }

    /// Visual wrapped line segment count for row `idx` at `content_width`.
    #[inline]
    pub fn row_seg_count(&self, idx: usize, content_width: usize) -> usize {
        let common_prefix = self.active_output().common_directory_prefix();
        self.row_seg_count_with_gutter(
            idx,
            content_width,
            self.gutter_width_for(content_width),
            common_prefix.as_deref(),
        )
    }

    /// Visual segment count for non-diff rows (file headers, hunk dividers,
    /// bottom gap dividers) that span the full viewport width regardless of
    /// layout mode.
    fn non_diff_seg_count(
        &self,
        item: &FlatRow,
        content_width: usize,
        common_prefix: Option<&Path>,
    ) -> Option<usize> {
        match item.kind {
            FlatRowKind::FileHeader => {
                let file_obj = self.active_output().files.get(item.file_idx)?;
                if self.raw_diff {
                    let (l1, l2) = crate::render::raw_file_header_lines(file_obj);
                    let text_cols = content_width.max(1);
                    let s1 = display_width(&l1).div_ceil(text_cols).max(1);
                    let s2 = display_width(&l2).div_ceil(text_cols).max(1);
                    Some(s1 + s2)
                } else {
                    let is_collapsed = self.collapsed_files.contains(&item.file_idx);
                    let txt = crate::view::diff_grid::file_header_text_with_prefix(
                        file_obj,
                        self.file_badge(item.file_idx),
                        is_collapsed,
                        common_prefix,
                    );
                    let len = display_width(txt);
                    let text_cols = content_width.max(1);
                    Some(if len == 0 { 1 } else { len.div_ceil(text_cols) })
                }
            }
            FlatRowKind::HunkDivider { hunk_idx } => {
                let file = self.active_output().files.get(item.file_idx)?;
                let hunks = if !file.raw_hunks.is_empty() {
                    &file.raw_hunks
                } else {
                    &file.hunks
                };
                let h = &hunks[hunk_idx];
                let sep_text = format!(
                    "@@ -{},{} +{},{} @@",
                    h.old_start, h.old_count, h.new_start, h.new_count
                );
                let len = display_width(sep_text);
                let text_cols = content_width.max(1);
                Some(if len == 0 { 1 } else { len.div_ceil(text_cols) })
            }
            FlatRowKind::BottomGapDivider { .. } => {
                Some(self.bottom_gap_seg_count(item.file_idx, content_width))
            }
            _ => None,
        }
    }

    /// Visual wrapped line segment count for row `idx` given a pre-computed
    /// line number gutter width.
    pub(crate) fn row_seg_count_with_gutter(
        &self,
        idx: usize,
        content_width: usize,
        gutter_w: usize,
        common_prefix: Option<&Path>,
    ) -> usize {
        let Some(item) = self.flat.get(idx) else {
            return 1;
        };
        if let Some(segs) = self.non_diff_seg_count(item, content_width, common_prefix) {
            return segs;
        }
        let Some(r) = self.row_of(item) else {
            return 1;
        };
        let mod_side = match item.kind {
            FlatRowKind::ExpandedMod { side, .. } => Some(side),
            _ => None,
        };
        let text_cols = content_width.saturating_sub(gutter_w).max(1);
        let len =
            row_display_visual_width(r, mod_side, self.raw_diff, self.col_offset, self.word_diff);
        if len == 0 { 1 } else { len.div_ceil(text_cols) }
    }

    /// Visual wrapped line segment count for row `idx` in side-by-side
    /// (dual-pane) layout given the respective content column budgets.
    pub(crate) fn row_seg_count_side_by_side(
        &self,
        idx: usize,
        content_width: usize,
        left_cols: usize,
        right_cols: usize,
        common_prefix: Option<&Path>,
    ) -> usize {
        let Some(item) = self.flat.get(idx) else {
            return 1;
        };
        if let Some(segs) = self.non_diff_seg_count(item, content_width, common_prefix) {
            return segs;
        }
        let Some(r) = self.row_of(item) else {
            return 1;
        };
        diffuse_render::side_by_side_row_seg_count(r, left_cols, right_cols, self.col_offset)
    }

    /// Computes full visual layout mapping: starts, counts, `seg_counts`, and
    /// total visual lines. Always freshly computed; frame rendering should
    /// prefer [`AppState::cached_geometry`].
    pub fn visual_geometry(
        &self,
        content_width: usize,
    ) -> (Vec<usize>, Vec<usize>, Vec<usize>, usize) {
        let callouts = self.note_callouts(content_width);
        let (starts, counts, seg_counts, _nav_counts, total_vis_lines) =
            self.compute_geometry(content_width, &callouts);
        (starts, counts, seg_counts, total_vis_lines)
    }

    /// Number of navigable visual sub-lines for row `row_idx`: includes all
    /// wrapped code segments plus all note callout lines attached to this row.
    pub fn row_nav_vis_count(&mut self, row_idx: usize, content_width: usize) -> usize {
        let geo = self.cached_geometry(content_width);
        geo.nav_counts.get(row_idx).copied().unwrap_or(1)
    }

    /// Build width-independent visual widths for the active display mode.
    fn build_intrinsic_widths(&self, key: IntrinsicWidthsKey) -> IntrinsicWidths {
        let output = self.active_output();
        let collapsed = &self.collapsed_files;
        let flat = &self.flat;
        let hunk_starts = &self.hunk_starts;
        let common_prefix = output.common_directory_prefix();
        let total_counts = output.total_counts();
        let cp = common_prefix.as_deref();
        let badge_total = (!key.is_initial_streaming).then_some(output.files.len());
        // Measure widths on the dedicated UI pool so geometry parallelizes
        // even while backend streaming or reload workers saturate the global
        // Rayon pool.
        let use_par = flat.len() >= PARALLEL_WIDTH_THRESHOLD;

        let measure_non_diff = |item: &FlatRow| -> Option<u32> {
            match item.kind {
                FlatRowKind::FileHeader => {
                    let file_obj = output.files.get(item.file_idx)?;
                    if key.raw_diff {
                        Some(0)
                    } else {
                        let is_collapsed = collapsed.contains(&item.file_idx);
                        let txt = file_header_text_with_prefix(
                            file_obj,
                            Badge {
                                idx: item.file_idx,
                                total: badge_total,
                            },
                            is_collapsed,
                            cp,
                        );
                        Some(display_width(&txt) as u32)
                    }
                }
                FlatRowKind::HunkDivider { hunk_idx } => {
                    let file = output.files.get(item.file_idx)?;
                    let hunks = if !file.raw_hunks.is_empty() {
                        &file.raw_hunks
                    } else {
                        &file.hunks
                    };
                    let h = &hunks[hunk_idx];
                    let sep_text = format!(
                        "@@ -{},{} +{},{} @@",
                        h.old_start, h.old_count, h.new_start, h.new_count
                    );
                    Some(display_width(&sep_text) as u32)
                }
                FlatRowKind::BottomGapDivider { .. } => {
                    let gap = output
                        .files
                        .get(item.file_idx)
                        .map_or(0, crate::app::flat::file_trailing_gap);
                    if gap == 0 {
                        Some(0)
                    } else {
                        Some(divider_salient_width(&bottom_gap_divider_text(gap)) as u32)
                    }
                }
                _ => None,
            }
        };

        let data = if key.side_by_side {
            let measure_split = |item: &FlatRow| -> (u32, u32) {
                if let Some(w) = measure_non_diff(item) {
                    return (SPLIT_NON_DIFF_SENTINEL, w);
                }
                let Some(r) = Self::row_from_output(output, key.raw_diff, item) else {
                    return (0, 0);
                };
                let lw = if is_left_active(r.kind, r.mov_side) {
                    runs_visual_width(&r.runs, RunProjection::Old, 4, key.col_offset, true) as u32
                } else {
                    0
                };
                let rw = if is_right_active(r.kind, r.mov_side) {
                    runs_visual_width(&r.runs, RunProjection::New, 4, key.col_offset, true) as u32
                } else {
                    0
                };
                (lw, rw)
            };
            let pane_w = if use_par {
                ui_pool().install(|| flat.par_iter().map(measure_split).collect())
            } else {
                self.flat.iter().map(measure_split).collect()
            };
            IntrinsicWidthsData::Split { pane_w }
        } else {
            let measure_unified = |item: &FlatRow| -> u32 {
                if let Some(w) = measure_non_diff(item) {
                    return w;
                }
                let Some(r) = Self::row_from_output(output, key.raw_diff, item) else {
                    return 0;
                };
                let mod_side = match item.kind {
                    FlatRowKind::ExpandedMod { side, .. } => Some(side),
                    _ => None,
                };
                row_display_visual_width(r, mod_side, key.raw_diff, key.col_offset, key.word_diff)
                    as u32
            };
            let row_w = if use_par {
                ui_pool().install(|| flat.par_iter().map(measure_unified).collect())
            } else {
                self.flat.iter().map(measure_unified).collect()
            };
            let raw_header_w = if key.raw_diff {
                self.flat
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, item)| {
                        if !item.is_file_header() {
                            return None;
                        }
                        let file_obj = output.files.get(item.file_idx)?;
                        let (l1, l2) = crate::render::raw_file_header_lines(file_obj);
                        Some((idx, display_width(&l1) as u32, display_width(&l2) as u32))
                    })
                    .collect()
            } else {
                Vec::new()
            };
            IntrinsicWidthsData::Unified {
                row_w,
                raw_header_w,
            }
        };

        let hunk_div_w = if key.raw_diff {
            Vec::new()
        } else {
            let measure_hunk = |hs: &crate::types::HunkStart| -> u32 {
                let Some(f) = output.files.get(hs.file) else {
                    return 0;
                };
                let Some(hunk) = f.hunks.get(hs.hunk) else {
                    return 0;
                };
                let hidden_gap = crate::render::hunk_leading_gap(f, hs.hunk);
                let txt = hunk_divider_text(
                    Badge {
                        idx: hs.hunk,
                        total: Some(f.hunks.len()),
                    },
                    hunk,
                    hidden_gap,
                );
                divider_salient_width(&txt) as u32
            };
            if hunk_starts.len() >= 64 {
                ui_pool().install(|| hunk_starts.par_iter().map(measure_hunk).collect())
            } else {
                self.hunk_starts.iter().map(measure_hunk).collect()
            }
        };

        IntrinsicWidths {
            key,
            common_prefix,
            total_counts,
            data,
            hunk_div_w,
        }
    }

    /// Derive full visual geometry from cached width-independent widths via
    /// integer ceiling division and a single prefix sum.
    fn layout_from_intrinsic(
        &self,
        iw: &IntrinsicWidths,
        content_width: usize,
        callouts: &HashMap<usize, Vec<ratatui::text::Line<'static>>>,
    ) -> (Vec<usize>, Vec<usize>, Vec<usize>, Vec<usize>, usize) {
        self.assert_content_width_fits_gutter(content_width);

        let n = self.flat.len();
        let mut starts = Vec::with_capacity(n);
        let mut counts = Vec::with_capacity(n);
        let mut seg_counts = Vec::with_capacity(n);
        let mut nav_counts = Vec::with_capacity(n);
        let mut total_vis_lines = 0usize;

        let full_cols = content_width.max(1);
        let gutter_w = self.gutter_width_for(content_width);
        let text_cols = content_width.saturating_sub(gutter_w).max(1);
        let (left_w, right_w) = diffuse_render::split_pane_widths(content_width);
        let (left_gutter_w, right_gutter_w) = self.split_gutter_widths();
        let left_cols = left_w.saturating_sub(left_gutter_w).max(1);
        let right_cols = right_w.saturating_sub(right_gutter_w).max(1);

        let mut hunk_cursor = if iw.key.raw_diff {
            self.hunk_starts.len()
        } else {
            0
        };
        let mut rh_cursor = 0usize;
        let has_callouts = !callouts.is_empty();

        for (idx, item) in self.flat.iter().enumerate() {
            starts.push(total_vis_lines);
            let mut div_lines = 0usize;
            if !iw.key.raw_diff {
                while hunk_cursor < self.hunk_starts.len()
                    && self.hunk_starts[hunk_cursor].flat < idx
                {
                    hunk_cursor += 1;
                }
                while hunk_cursor < self.hunk_starts.len()
                    && self.hunk_starts[hunk_cursor].flat == idx
                {
                    let dw = iw.hunk_div_w[hunk_cursor] as usize;
                    div_lines = if dw == 0 { 1 } else { dw.div_ceil(full_cols) };
                    hunk_cursor += 1;
                }
            }

            let row_segs = match &iw.data {
                IntrinsicWidthsData::Unified {
                    row_w,
                    raw_header_w,
                } => match item.kind {
                    FlatRowKind::FileHeader if iw.key.raw_diff => {
                        while rh_cursor < raw_header_w.len() && raw_header_w[rh_cursor].0 < idx {
                            rh_cursor += 1;
                        }
                        if rh_cursor < raw_header_w.len() && raw_header_w[rh_cursor].0 == idx {
                            let (_, w1, w2) = raw_header_w[rh_cursor];
                            rh_cursor += 1;
                            (w1 as usize).div_ceil(full_cols).max(1)
                                + (w2 as usize).div_ceil(full_cols).max(1)
                        } else {
                            1
                        }
                    }
                    FlatRowKind::BottomGapDivider { .. } => {
                        let w = row_w[idx] as usize;
                        if w == 0 { 0 } else { w.div_ceil(full_cols) }
                    }
                    FlatRowKind::FileHeader | FlatRowKind::HunkDivider { .. } => {
                        let w = row_w[idx] as usize;
                        if w == 0 { 1 } else { w.div_ceil(full_cols) }
                    }
                    _ => {
                        let w = row_w[idx] as usize;
                        if w == 0 { 1 } else { w.div_ceil(text_cols) }
                    }
                },
                IntrinsicWidthsData::Split { pane_w } => {
                    let (lw, rw) = pane_w[idx];
                    if lw == SPLIT_NON_DIFF_SENTINEL {
                        let w = rw as usize;
                        match item.kind {
                            FlatRowKind::BottomGapDivider { .. } => {
                                if w == 0 {
                                    0
                                } else {
                                    w.div_ceil(full_cols)
                                }
                            }
                            _ => {
                                if w == 0 {
                                    1
                                } else {
                                    w.div_ceil(full_cols)
                                }
                            }
                        }
                    } else {
                        let ls = if lw == 0 {
                            1
                        } else {
                            (lw as usize).div_ceil(left_cols)
                        };
                        let rs = if rw == 0 {
                            1
                        } else {
                            (rw as usize).div_ceil(right_cols)
                        };
                        ls.max(rs)
                    }
                }
            };

            let note_lines = if has_callouts {
                callouts.get(&idx).map_or(0, Vec::len)
            } else {
                0
            };
            let item_total = div_lines + row_segs + note_lines;
            counts.push(item_total);
            seg_counts.push(row_segs.max(1));
            nav_counts.push(item_total.max(1));
            total_vis_lines += item_total;
        }

        (starts, counts, seg_counts, nav_counts, total_vis_lines)
    }

    /// Cached visual layout for frame rendering: recomputed only when the
    /// viewport width, diff-affecting view flags, content, or notes changed
    /// since the last call; otherwise a zero-copy `Arc` handle to the stored
    /// layout.
    pub(crate) fn cached_geometry(&mut self, content_width: usize) -> Arc<CachedGeometry> {
        if let Some(hit) = self.geo_cache.iter().find_map(|slot| {
            slot.as_ref().filter(|g| {
                g.content_width == content_width
                    && g.old_line_num_width == self.old_line_num.width
                    && g.new_line_num_width == self.new_line_num.width
                    && g.show_old_line_gutter == self.show_old_line_gutter
                    && g.raw_diff == self.raw_diff
                    && g.col_offset == self.col_offset
                    && g.word_diff == self.word_diff
                    && g.side_by_side == self.is_side_by_side()
                    && g.projection_mode == self.projection_mode
                    && g.starts.len() == self.flat.len()
            })
        }) {
            tracing::trace!(content_width, rows = self.flat.len(), "geometry cache hit");
            return Arc::clone(hit);
        }
        let started = Instant::now();
        let iw_key = IntrinsicWidthsKey {
            raw_diff: self.raw_diff,
            word_diff: self.word_diff,
            side_by_side: self.is_side_by_side(),
            projection_mode: self.projection_mode,
            col_offset: self.col_offset,
            is_initial_streaming: self.is_initial_streaming(),
            flat_len: self.flat.len(),
            hunk_starts_len: self.hunk_starts.len(),
        };
        if self
            .intrinsic_widths
            .as_ref()
            .is_none_or(|iw| iw.key != iw_key)
        {
            self.intrinsic_widths = Some(self.build_intrinsic_widths(iw_key));
        }
        let iw = self
            .intrinsic_widths
            .as_ref()
            .expect("intrinsic_widths populated above");
        let callouts = self.note_callouts(content_width);
        let common_prefix = iw.common_prefix.clone();
        let total_counts = iw.total_counts;
        let (starts, counts, seg_counts, nav_counts, total_vis_lines) =
            self.layout_from_intrinsic(iw, content_width, &callouts);
        tracing::debug!(
            content_width,
            rows = self.flat.len(),
            note_rows = callouts.len(),
            total_vis_lines,
            elapsed_ms = started.elapsed().as_millis(),
            "geometry cache miss: recomputed layout"
        );
        let geo = Arc::new(CachedGeometry {
            content_width,
            old_line_num_width: self.old_line_num.width,
            new_line_num_width: self.new_line_num.width,
            show_old_line_gutter: self.show_old_line_gutter,
            raw_diff: self.raw_diff,
            col_offset: self.col_offset,
            word_diff: self.word_diff,
            side_by_side: self.is_side_by_side(),
            projection_mode: self.projection_mode,
            starts,
            counts,
            seg_counts,
            nav_counts,
            total_vis_lines,
            callouts,
            common_prefix,
            total_counts,
        });
        // Two slots: keep the scrollbar pre-pass and viewport widths
        // resident so they never evict each other.
        self.geo_cache = [Some(Arc::clone(&geo)), self.geo_cache[0].clone()];
        geo
    }

    /// Shared layout computation over pre-resolved note callouts.
    pub(crate) fn compute_geometry(
        &self,
        content_width: usize,
        callouts: &HashMap<usize, Vec<ratatui::text::Line<'static>>>,
    ) -> (Vec<usize>, Vec<usize>, Vec<usize>, Vec<usize>, usize) {
        let common_prefix = self.active_output().common_directory_prefix();
        self.compute_geometry_with_prefix(content_width, callouts, common_prefix.as_deref())
    }

    fn compute_geometry_with_prefix(
        &self,
        content_width: usize,
        callouts: &HashMap<usize, Vec<ratatui::text::Line<'static>>>,
        common_prefix: Option<&Path>,
    ) -> (Vec<usize>, Vec<usize>, Vec<usize>, Vec<usize>, usize) {
        self.assert_content_width_fits_gutter(content_width);

        let mut starts = Vec::with_capacity(self.flat.len());
        let mut counts = Vec::with_capacity(self.flat.len());
        let mut seg_counts = Vec::with_capacity(self.flat.len());
        let mut nav_counts = Vec::with_capacity(self.flat.len());
        let mut total_vis_lines = 0;
        let gutter_w = self.gutter_width_for(content_width);

        let (left_w, right_w) = diffuse_render::split_pane_widths(content_width);
        let (left_gutter_w, right_gutter_w) = self.split_gutter_widths();
        let left_cols = left_w.saturating_sub(left_gutter_w).max(1);
        let right_cols = right_w.saturating_sub(right_gutter_w).max(1);

        let mut hunk_cursor = if self.raw_diff {
            self.hunk_starts.len()
        } else {
            0
        };

        for (idx, _item) in self.flat.iter().enumerate() {
            starts.push(total_vis_lines);
            let div_lines = if !self.raw_diff {
                while hunk_cursor < self.hunk_starts.len()
                    && self.hunk_starts[hunk_cursor].flat < idx
                {
                    hunk_cursor += 1;
                }
                let mut matched = None;
                while hunk_cursor < self.hunk_starts.len()
                    && self.hunk_starts[hunk_cursor].flat == idx
                {
                    let hs = &self.hunk_starts[hunk_cursor];
                    matched = Some((hs.file, hs.hunk));
                    hunk_cursor += 1;
                }
                if let Some((div_fi, div_hi)) = matched {
                    self.hunk_div_seg_count(div_fi, div_hi, content_width)
                } else {
                    0
                }
            } else {
                0
            };
            let row_segs = if self.is_side_by_side() {
                self.row_seg_count_side_by_side(
                    idx,
                    content_width,
                    left_cols,
                    right_cols,
                    common_prefix,
                )
            } else {
                self.row_seg_count_with_gutter(idx, content_width, gutter_w, common_prefix)
            };
            let note_lines = callouts.get(&idx).map_or(0, Vec::len);
            let item_total = div_lines + row_segs + note_lines;
            counts.push(item_total);
            seg_counts.push(row_segs.max(1));
            nav_counts.push(item_total.max(1));
            total_vis_lines += item_total;
        }

        (starts, counts, seg_counts, nav_counts, total_vis_lines)
    }

    /// Compute the exact visual line position of the cursor in the current
    /// layout.
    pub fn cursor_visual_line(&self) -> usize {
        let cw = self.effective_content_width();
        let callouts = self.note_callouts(cw);
        let (starts, _, _, nav_counts, _) = self.compute_geometry(cw, &callouts);
        let min_vis = starts.get(self.row_idx).copied().unwrap_or(0);
        let cur_row_nav = nav_counts.get(self.row_idx).copied().unwrap_or(1);
        min_vis + self.vis_line.min(cur_row_nav.saturating_sub(1))
    }

    /// Cached counterpart to [`Self::cursor_visual_line`], reusing
    /// [`Self::cached_geometry`] to avoid rescanning all rows on hot paths.
    pub(crate) fn cached_cursor_visual_line(&mut self) -> usize {
        let cw = self.effective_content_width();
        let geo = self.cached_geometry(cw);
        let min_vis = geo.starts.get(self.row_idx).copied().unwrap_or(0);
        let cur_row_nav = geo.nav_counts.get(self.row_idx).copied().unwrap_or(1);
        min_vis + self.vis_line.min(cur_row_nav.saturating_sub(1))
    }
}

#[cfg(test)]
mod tests;
