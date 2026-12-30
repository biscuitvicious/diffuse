//! Diff grid viewport visual line synthesis, sticky header computation, and
//! scrollbar layout.

use std::time::Instant;

use ratatui::text::Line;

use super::buffer::escape_ansi_for_diagnostic;
use crate::{
    app::{AppState, SearchSide, notes::NoteRowFocus},
    render::{
        Cursor, FocusCategory, continuation_prefix_spans_with_group_glyph_and_widths,
        raw_hunk_header_spans_for_focus, raw_row_spans_for_focus, row_segment_spans_for_focus,
        side_by_side_row_segment_spans_for_focus, slice_by_visual_width, span::StyledSpan,
        split_pane_widths, styled_prefix_spans_with_widths_for_focus,
        styled_split_left_continuation_prefix_spans_with_group_glyph,
        styled_split_left_prefix_spans_with_group_glyph_for_focus,
        styled_split_right_continuation_prefix_spans_with_group_glyph,
        styled_split_right_prefix_spans_with_group_glyph_for_focus, width::display_width,
    },
    types::{FlatRowKind, HoverTarget, StickyHeaderInfo, StickyHunkInfo},
    view::{
        diff_grid::{
            bottom_gap_divider_segment_line_for_focus, file_header_segment_line_for_focus,
            hunk_divider_segment_line_for_focus, raw_file_header_segment_line_for_focus,
        },
        span::{fit_line, overlay_search_highlights, overlay_selection_highlights},
    },
};

impl AppState {
    /// Origin of a rendered viewport grid line for width-invariant
    /// diagnostics: the owning file path and flat row, or a marker for
    /// padding and out-of-range rows.
    pub(crate) fn viewport_line_origin(&self, flat_idx: Option<usize>) -> String {
        let Some(i) = flat_idx else {
            return "viewport padding".to_string();
        };
        let Some(item) = self.flat.get(i) else {
            return format!("flat row {i} (out of range)");
        };
        let Some(file) = self.active_output().files.get(item.file_idx) else {
            return format!("flat row {i} (unknown file {})", item.file_idx);
        };
        format!("{} flat row {i}", file.path.display())
    }

    /// Calculate sticky file and hunk header metadata for the current scroll
    /// position and content width.
    pub(crate) fn sticky_header_info_from_layout(
        &self,
        starts: &[usize],
        seg_counts: &[usize],
        content_width: usize,
    ) -> Option<StickyHeaderInfo> {
        if self.raw_diff || self.flat.is_empty() || self.active_output().files.is_empty() {
            return None;
        }
        let top_after = starts.partition_point(|&s| s <= self.scroll);
        if top_after == 0 {
            return None;
        }
        let top_flat = (top_after - 1).min(self.flat.len() - 1);
        let max_fi = self.flat[top_flat].file_idx;
        debug_assert!(
            max_fi < self.active_output().files.len(),
            "FlatRow file_idx {max_fi} out of bounds (output has {} files)",
            self.active_output().files.len()
        );
        let (active_fi, banner_row) = (0..=max_fi).rev().find_map(|fi| {
            let r = self.file_header_row_idx(fi)?;
            starts
                .get(r)
                .is_some_and(|&s| s <= self.scroll)
                .then_some((fi, r))
        })?;

        let banner_vis = *starts.get(banner_row)?;
        let banner_len = *seg_counts.get(banner_row).unwrap_or(&1);

        if self.scroll <= banner_vis {
            return None;
        }

        let next_banner_vis = (active_fi + 1..self.active_output().files.len()).find_map(|fi| {
            let r = self.file_header_row_idx(fi)?;
            starts.get(r).copied()
        });

        let next_screen_row =
            next_banner_vis.map_or(usize::MAX, |next_vis| next_vis.saturating_sub(self.scroll));
        let sticky_lines_count = banner_len.min(next_screen_row);
        if sticky_lines_count == 0 {
            return None;
        }
        let sticky_start_seg = banner_len.saturating_sub(sticky_lines_count);

        let hunk = if self.collapsed_files.contains(&active_fi)
            || self.active_output().files[active_fi].hunks.is_empty()
        {
            None
        } else {
            let hunk_lo = self.hunk_starts.partition_point(|hs| hs.file < active_fi);
            let hunk_hi =
                hunk_lo + self.hunk_starts[hunk_lo..].partition_point(|hs| hs.file == active_fi);
            let file_hunks = &self.hunk_starts[hunk_lo..hunk_hi];
            let active_idx = file_hunks.partition_point(|hs| {
                starts
                    .get(hs.flat)
                    .is_some_and(|&hv| hv <= self.scroll + sticky_lines_count)
            });
            let active_hunk_opt = active_idx.checked_sub(1).map(|i| &file_hunks[i]);

            if let Some(cur_hs) = active_hunk_opt {
                let hunk_vis = *starts.get(cur_hs.flat)?;
                let hunk_len = self.hunk_div_seg_count(active_fi, cur_hs.hunk, content_width);
                let next_boundary_vis = file_hunks[active_idx..]
                    .iter()
                    .find(|hs| hs.hunk == cur_hs.hunk + 1)
                    .and_then(|next_hs| starts.get(next_hs.flat).copied())
                    .or(next_banner_vis);
                let next_boundary_screen_row =
                    next_boundary_vis.map_or(usize::MAX, |nbv| nbv.saturating_sub(self.scroll));
                let hunk_avail_rows = next_boundary_screen_row.saturating_sub(sticky_lines_count);
                let sticky_hunk_lines_count = hunk_len.min(hunk_avail_rows);
                if sticky_hunk_lines_count > 0 {
                    let sticky_start_seg = hunk_len.saturating_sub(sticky_hunk_lines_count);
                    Some(StickyHunkInfo {
                        file_idx: active_fi,
                        hunk_idx: cur_hs.hunk,
                        flat_row: cur_hs.flat,
                        hunk_vis,
                        hunk_len,
                        sticky_lines_count: sticky_hunk_lines_count,
                        sticky_start_seg,
                    })
                } else {
                    None
                }
            } else {
                None
            }
        };

        Some(StickyHeaderInfo {
            file_idx: active_fi,
            banner_row,
            banner_vis,
            banner_len,
            sticky_lines_count,
            sticky_start_seg,
            hunk,
        })
    }

    pub fn sticky_header_info(&self, cw: usize) -> Option<StickyHeaderInfo> {
        let (starts, _, seg_counts, _) = self.visual_geometry(cw);
        self.sticky_header_info_from_layout(&starts, &seg_counts, cw)
    }

    /// Translate a viewport-relative screen row (0..vh) to its corresponding
    /// visual line offset using precomputed layout slices, taking pinned sticky
    /// file and hunk headers into account.
    pub(crate) fn viewport_row_to_visual_from_layout(
        &self,
        starts: &[usize],
        seg_counts: &[usize],
        content_width: usize,
        row_in_viewport: usize,
    ) -> usize {
        if let Some(s) = self.sticky_header_info_from_layout(starts, seg_counts, content_width) {
            if row_in_viewport < s.sticky_lines_count {
                s.banner_vis + s.sticky_start_seg + row_in_viewport
            } else if let Some(h) = s.hunk
                && row_in_viewport < s.sticky_lines_count + h.sticky_lines_count
            {
                let hunk_row = row_in_viewport - s.sticky_lines_count;
                h.hunk_vis + h.sticky_start_seg + hunk_row
            } else {
                self.scroll + row_in_viewport
            }
        } else {
            self.scroll + row_in_viewport
        }
    }

    /// Translate a viewport-relative screen row (0..vh) to its corresponding
    /// visual line offset, taking into account pinned sticky file and hunk
    /// headers.
    pub fn viewport_row_to_visual(&self, row_in_viewport: usize) -> usize {
        let (starts, _, seg_counts, _) = self.visual_geometry(self.last_content_width);
        self.viewport_row_to_visual_from_layout(
            &starts,
            &seg_counts,
            self.last_content_width,
            row_in_viewport,
        )
    }

    /// Render the diff rows for the current viewport slice as Ratatui
    /// lines: no ANSI round-trip.
    #[allow(clippy::type_complexity)]
    pub fn render_diff_viewport_lines(
        &mut self,
        width: usize,
        vh: usize,
        track_h: usize,
    ) -> (Vec<Line<'static>>, bool, usize, usize, usize) {
        let frame_start = Instant::now();
        let max_rows = vh.max(4);
        let mut lines: Vec<Line<'static>> = Vec::new();
        // Flat-row origin of each pushed grid line for width-invariant
        // diagnostics (None for viewport padding).
        let mut line_src: Vec<Option<usize>> = Vec::new();

        let band = self.selection_band();
        let cur_fi = self.current_file_idx();
        let cursor_on_file_header = self
            .flat
            .get(self.row_idx)
            .is_some_and(|r| r.is_file_header());
        let cur_hunk = if cursor_on_file_header {
            None
        } else {
            self.current_hunk()
        };
        let hunk_extent = if cursor_on_file_header {
            None
        } else {
            self.current_hunk_ctx_extent()
        };

        let hover = (!self.is_in_modal())
            .then_some(self.hover)
            .flatten()
            .filter(|h| h.flat_idx < self.flat.len());
        let hover_fi = hover.map(|h| self.flat[h.flat_idx].file_idx);
        let hover_on_file_header = hover.is_some_and(|h| self.flat[h.flat_idx].is_file_header());
        let hover_hunk = if hover_on_file_header {
            None
        } else {
            hover.and_then(|h| self.hunk_at_row(h.flat_idx))
        };
        let hover_hunk_extent = hover_fi
            .zip(hover_hunk)
            .and_then(|(fi, hi)| self.hunk_ctx_extent_for(fi, hi));

        // Compute visual geometry with content_width, reusing the cached
        // layout when inputs are unchanged instead of remeasuring the
        // whole content every frame.
        let est_content_width = if self.raw_diff {
            width
        } else {
            width.saturating_sub(1)
        };
        self.assert_content_width_fits_gutter(est_content_width);
        let mut geo = self.cached_geometry(est_content_width);

        let has_scrollbar = !self.raw_diff && geo.total_vis_lines > vh && vh > 2;
        let content_width = if has_scrollbar {
            width.saturating_sub(1)
        } else {
            width
        };
        self.assert_content_width_fits_gutter(content_width);
        self.terminal_width = width;
        self.last_content_width = content_width;

        if !has_scrollbar && content_width != est_content_width {
            geo = self.cached_geometry(content_width);
        }
        let starts = &geo.starts;
        let counts = &geo.counts;
        let seg_counts = &geo.seg_counts;
        let nav_counts = &geo.nav_counts;
        let total_vis_lines = geo.total_vis_lines;
        let callouts = &geo.callouts;
        let common_prefix = geo.common_prefix.as_deref();

        let cur_row_nav = nav_counts.get(self.row_idx).copied().unwrap_or(1);
        if self.vis_line >= cur_row_nav {
            self.vis_line = cur_row_nav.saturating_sub(1);
        }
        let min_vis = starts.get(self.row_idx).copied().unwrap_or(0);
        let cursor_vis = min_vis + self.vis_line;

        let mut pin_applied = false;
        if let Some((pinned, pin_row)) = self.scroll_pin.take()
            && self.row_idx == pin_row
        {
            self.scroll = pinned;
            pin_applied = true;
        }
        if !pin_applied {
            let sticky = self.sticky_header_info_from_layout(starts, seg_counts, content_width);
            let sticky_count = sticky.map_or(0, |s| s.effective_sticky_lines_for_row(self.row_idx));
            let top_vis = if self.vis_line == 0 {
                min_vis
            } else {
                cursor_vis
            };
            if top_vis < self.scroll + sticky_count {
                self.scroll = top_vis.saturating_sub(sticky_count);
            }
            if cursor_vis >= self.scroll + max_rows {
                self.scroll = cursor_vis.saturating_sub(max_rows.saturating_sub(1));
            }
        }
        let max_scroll = total_vis_lines.saturating_sub(max_rows);
        self.scroll = self.scroll.min(max_scroll);

        let sticky = self.sticky_header_info_from_layout(starts, seg_counts, content_width);
        let sticky_count = sticky.map_or(0, |s| s.total_sticky_lines());
        let content_start_vis = self.scroll + sticky_count;
        let content_end_vis = self.scroll + max_rows;
        if let Some(s) = sticky {
            let file_obj = &self.active_output().files[s.file_idx];
            let is_collapsed = self.collapsed_files.contains(&s.file_idx);
            let is_current = s.file_idx == cur_fi;
            let is_hover_file = hover_fi == Some(s.file_idx);
            let in_band = band.contains(self, s.banner_row);
            let text_cols = content_width.max(1);
            for s_idx in s.sticky_start_seg..s.banner_len {
                let is_selected = s.banner_row == self.row_idx && self.vis_line == s_idx;
                let is_hovered = hover
                    == Some(HoverTarget {
                        flat_idx: s.banner_row,
                        vis_line: s_idx,
                    });
                let (cat, tier) = Cursor::resolve_banner_focus(
                    is_selected,
                    is_hovered,
                    is_current || in_band,
                    is_hover_file,
                );
                let seg_start = s_idx * text_cols;
                line_src.push(Some(s.banner_row));
                lines.push(file_header_segment_line_for_focus(
                    file_obj,
                    self.file_badge(s.file_idx),
                    is_collapsed,
                    cat,
                    tier,
                    seg_start,
                    text_cols,
                    self.is_side_by_side(),
                    &self.theme,
                    common_prefix,
                ));
            }
            if let Some(h) = s.hunk {
                let hunk_obj = &self.active_output().files[h.file_idx].hunks[h.hunk_idx];
                let hidden_gap = self.hunk_leading_gap(h.file_idx, h.hunk_idx);
                let is_cur = h.file_idx == cur_fi && cur_hunk == Some(h.hunk_idx);
                let is_hover_cur = hover_fi == Some(h.file_idx) && hover_hunk == Some(h.hunk_idx);
                for s_idx in h.sticky_start_seg..h.hunk_len {
                    let is_selected = h.flat_row == self.row_idx && self.vis_line == s_idx;
                    let is_hovered = hover
                        == Some(HoverTarget {
                            flat_idx: h.flat_row,
                            vis_line: s_idx,
                        });
                    let (cat, tier) =
                        Cursor::resolve_banner_focus(is_selected, is_hovered, is_cur, is_hover_cur);
                    let seg_start = s_idx * text_cols;
                    line_src.push(Some(h.flat_row));
                    lines.push(hunk_divider_segment_line_for_focus(
                        crate::render::Badge {
                            idx: h.hunk_idx,
                            total: Some(self.active_output().files[h.file_idx].hunks.len()),
                        },
                        hunk_obj,
                        hidden_gap,
                        cat,
                        tier,
                        seg_start,
                        content_width,
                        self.is_side_by_side(),
                        &self.theme,
                    ));
                }
            }
        }

        // Viewport iteration, seeking the first visible row by binary
        // search over visual prefix sums instead of scanning from the top
        // every frame. Rows tile visual space exactly
        // (`starts[i+1] == starts[i] + counts[i]`), so the row containing
        // `scroll` is the last one starting at or before it.
        let first_idx = if self.flat.is_empty() {
            0
        } else {
            starts
                .partition_point(|&s| s <= content_start_vis)
                .saturating_sub(1)
        };
        let mut vis_i = starts.get(first_idx).copied().unwrap_or(0);
        let gutter_icon_rest = self.theme.palette[Cursor::Rest][diffuse_render::DiffKind::Ctx]
            .gutter
            .icon
            .color;
        let gutter_icon_hunk = self.theme.palette[Cursor::Hunk][diffuse_render::DiffKind::Ctx]
            .gutter
            .icon
            .color;
        let gutter_icon_hover_hunk = self.theme.palette.hover(Cursor::Hunk)
            [diffuse_render::DiffKind::Ctx]
            .gutter
            .icon
            .color;
        let eff_proj = self.effective_projection_mode();
        let is_old_active = self.is_old_line_gutter_active(content_width);
        let old_line_w = if eff_proj == crate::types::ProjectionMode::Right || !is_old_active {
            0
        } else {
            self.old_line_num.width
        };
        let new_line_w = if eff_proj == crate::types::ProjectionMode::Left {
            0
        } else {
            self.new_line_num.width
        };
        let diff_gutter_w = self.gutter_width_for(content_width);
        let diff_text_cols = content_width.saturating_sub(diff_gutter_w).max(1);
        let (sbs_left_w, sbs_right_w) = split_pane_widths(content_width);
        let sbs_old_w = self.old_line_num.width;
        let sbs_new_w = self.new_line_num.width;
        let mut hunk_cursor = if self.raw_diff {
            self.hunk_starts.len()
        } else {
            self.hunk_starts.partition_point(|h| h.flat < first_idx)
        };
        for (idx, item) in self.flat.iter().enumerate().skip(first_idx) {
            let count = counts[idx];
            if vis_i + count <= content_start_vis {
                vis_i += count;
                continue;
            }
            if vis_i >= content_end_vis {
                break;
            }
            let in_band = band.contains(self, idx);
            let row_in_band = in_band && self.subline_sel.is_none();
            let hunk_focus = if in_band {
                None
            } else if hunk_extent.is_some_and(|e| e.contains(self, idx)) {
                Some(FocusCategory::Cursor)
            } else if hover_hunk_extent.is_some_and(|e| e.contains(self, idx)) {
                Some(FocusCategory::Hover)
            } else {
                None
            };

            let is_sticky_hunk = sticky
                .and_then(|s| s.hunk)
                .is_some_and(|sh| sh.flat_row == idx);
            let div_match = if !self.raw_diff {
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
                matched
            } else {
                None
            };
            let div_segs = if let Some((div_fi, div_hi)) = div_match {
                let h = &self.active_output().files[div_fi].hunks[div_hi];
                let hidden_gap = self.hunk_leading_gap(div_fi, div_hi);
                let is_cur = div_fi == cur_fi && cur_hunk == Some(div_hi);
                let is_hover_cur = hover_fi == Some(div_fi) && hover_hunk == Some(div_hi);
                let d_segs = self.hunk_div_seg_count(div_fi, div_hi, content_width);
                let text_cols = content_width.max(1);
                for s_idx in 0..d_segs {
                    if !is_sticky_hunk && vis_i >= content_start_vis && vis_i < content_end_vis {
                        let is_selected = idx == self.row_idx && self.vis_line == s_idx;
                        let is_hovered = hover
                            == Some(HoverTarget {
                                flat_idx: idx,
                                vis_line: s_idx,
                            });
                        let (cat, tier) = Cursor::resolve_banner_focus(
                            is_selected,
                            is_hovered,
                            is_cur,
                            is_hover_cur,
                        );
                        let seg_start = s_idx * text_cols;
                        line_src.push(Some(idx));
                        lines.push(hunk_divider_segment_line_for_focus(
                            crate::render::Badge {
                                idx: div_hi,
                                total: Some(self.active_output().files[div_fi].hunks.len()),
                            },
                            h,
                            hidden_gap,
                            cat,
                            tier,
                            seg_start,
                            content_width,
                            self.is_side_by_side(),
                            &self.theme,
                        ));
                    }
                    vis_i += 1;
                }
                d_segs
            } else {
                0
            };

            match item.kind {
                FlatRowKind::FileHeader => {
                    let file_obj = &self.active_output().files[item.file_idx];
                    let is_collapsed = self.collapsed_files.contains(&item.file_idx);
                    let seg_count = seg_counts[idx];
                    let is_sticky = sticky.is_some_and(|s| s.banner_row == idx);
                    let is_current = item.file_idx == cur_fi;
                    let is_hover_file = hover_fi == Some(item.file_idx);
                    for s_idx in 0..seg_count {
                        if !is_sticky && vis_i >= content_start_vis && vis_i < content_end_vis {
                            let is_selected = idx == self.row_idx && self.vis_line == s_idx;
                            let is_hovered = hover
                                == Some(HoverTarget {
                                    flat_idx: idx,
                                    vis_line: s_idx,
                                });
                            let (cat, tier) = Cursor::resolve_banner_focus(
                                is_selected,
                                is_hovered,
                                is_current || in_band,
                                is_hover_file,
                            );
                            let text_cols = content_width.max(1);
                            let seg_start = s_idx * text_cols;
                            line_src.push(Some(idx));
                            if self.raw_diff {
                                lines.push(raw_file_header_segment_line_for_focus(
                                    file_obj,
                                    s_idx,
                                    content_width,
                                    &self.theme,
                                    cat,
                                    tier,
                                ));
                            } else {
                                lines.push(file_header_segment_line_for_focus(
                                    file_obj,
                                    self.file_badge(item.file_idx),
                                    is_collapsed,
                                    cat,
                                    tier,
                                    seg_start,
                                    text_cols,
                                    self.is_side_by_side(),
                                    &self.theme,
                                    common_prefix,
                                ));
                            }
                        }
                        vis_i += 1;
                    }
                }
                FlatRowKind::HunkDivider { hunk_idx } => {
                    let seg_count = seg_counts[idx];
                    let hunks = if !self.active_output().files[item.file_idx]
                        .raw_hunks
                        .is_empty()
                    {
                        &self.active_output().files[item.file_idx].raw_hunks
                    } else {
                        &self.active_output().files[item.file_idx].hunks
                    };
                    let h = &hunks[hunk_idx];
                    let sep_text = format!(
                        "@@ -{},{} +{},{} @@",
                        h.old_start, h.old_count, h.new_start, h.new_count
                    );
                    for s_idx in 0..seg_count {
                        if vis_i >= content_start_vis && vis_i < content_end_vis {
                            let is_selected = idx == self.row_idx && self.vis_line == s_idx;
                            let is_hovered = hover
                                == Some(HoverTarget {
                                    flat_idx: idx,
                                    vis_line: s_idx,
                                });
                            let row_focus = if is_selected {
                                Some(FocusCategory::Cursor)
                            } else if is_hovered {
                                Some(FocusCategory::Hover)
                            } else {
                                None
                            };
                            let text_cols = content_width.max(1);
                            let piece =
                                slice_by_visual_width(&sep_text, s_idx * text_cols, text_cols);
                            line_src.push(Some(idx));
                            let raw = raw_hunk_header_spans_for_focus(
                                &piece,
                                row_focus,
                                in_band && row_focus.is_none(),
                                &self.theme,
                            );
                            lines.push(fit_line(raw.spans, content_width, raw.line_bg));
                        }
                        vis_i += 1;
                    }
                }
                FlatRowKind::BottomGapDivider { .. } => {
                    let gap = self.hunk_trailing_gap(item.file_idx);
                    let bot_segs = seg_counts[idx];
                    let is_cur = item.file_idx == cur_fi && idx == self.row_idx;
                    let text_cols = content_width.max(1);
                    for s_idx in 0..bot_segs {
                        if vis_i >= content_start_vis && vis_i < content_end_vis {
                            let is_selected = idx == self.row_idx && self.vis_line == s_idx;
                            let is_hovered = hover
                                == Some(HoverTarget {
                                    flat_idx: idx,
                                    vis_line: s_idx,
                                });
                            let (cat, tier) = Cursor::resolve_banner_focus(
                                is_selected,
                                is_hovered,
                                is_cur,
                                is_hovered,
                            );
                            let seg_start = s_idx * text_cols;
                            line_src.push(Some(idx));
                            lines.push(bottom_gap_divider_segment_line_for_focus(
                                gap,
                                cat,
                                tier,
                                seg_start,
                                content_width,
                                self.is_side_by_side(),
                                &self.theme,
                            ));
                        }
                        vis_i += 1;
                    }
                }
                FlatRowKind::DiffRow {
                    hunk_idx,
                    row_idx: row_in_hunk,
                    ..
                }
                | FlatRowKind::ExpandedMod {
                    hunk_idx,
                    row_idx: row_in_hunk,
                    ..
                } => {
                    let Some(r) = self.row_of(item) else {
                        continue;
                    };
                    let seg_count = seg_counts[idx];
                    let gutter_icon_color = match hunk_focus {
                        Some(FocusCategory::Cursor) => gutter_icon_hunk,
                        Some(FocusCategory::Hover) => gutter_icon_hover_hunk,
                        None => gutter_icon_rest,
                    };

                    let make_expand_span = |expand_icon: Option<crate::types::HunkExpandIcon>,
                                            prefix: &[StyledSpan]|
                     -> StyledSpan {
                        match expand_icon {
                            Some(icon) => StyledSpan::styled(
                                icon.as_str().to_string(),
                                Some(gutter_icon_color),
                                None,
                            )
                            .with_bold(true),
                            None => StyledSpan::styled(
                                " ".to_string(),
                                prefix.first().and_then(|s| s.fg),
                                None,
                            ),
                        }
                    };

                    if self.is_side_by_side() {
                        let group_glyph = item.group_glyph();
                        let left_hl = self.search_highlights_for_row(
                            item.file_idx,
                            hunk_idx,
                            row_in_hunk,
                            SearchSide::Old,
                        );
                        let right_hl = self.search_highlights_for_row(
                            item.file_idx,
                            hunk_idx,
                            row_in_hunk,
                            SearchSide::New,
                        );
                        let left_sel = self.subline_highlights_for_row(
                            idx,
                            Some(crate::types::SelectionSide::Old),
                        );
                        let right_sel = self.subline_highlights_for_row(
                            idx,
                            Some(crate::types::SelectionSide::New),
                        );
                        for s_idx in 0..seg_count {
                            if vis_i >= content_start_vis && vis_i < content_end_vis {
                                let is_selected =
                                    idx == self.row_idx && self.vis_line == div_segs + s_idx;
                                let is_hovered = hover
                                    == Some(HoverTarget {
                                        flat_idx: idx,
                                        vis_line: div_segs + s_idx,
                                    });
                                let row_focus = if is_selected {
                                    Some(FocusCategory::Cursor)
                                } else if is_hovered {
                                    Some(FocusCategory::Hover)
                                } else {
                                    None
                                };
                                let seg_glyph = diffuse_core::GroupGlyph::for_wrapped_segment(
                                    group_glyph,
                                    s_idx,
                                    seg_count,
                                );
                                let mut l_pref = if s_idx == 0 {
                                    styled_split_left_prefix_spans_with_group_glyph_for_focus(
                                        r.kind,
                                        r.mov_side,
                                        r.group,
                                        seg_glyph,
                                        r.old_line,
                                        hunk_focus,
                                        None,
                                        &self.theme,
                                        sbs_old_w,
                                    )
                                } else {
                                    styled_split_left_continuation_prefix_spans_with_group_glyph(
                                        seg_glyph,
                                        &self.theme,
                                        None,
                                        sbs_old_w,
                                    )
                                };
                                let expand_icon =
                                    self.hunk_expand_icon_for_segment(idx, s_idx, seg_counts);
                                let l_icon = make_expand_span(expand_icon, &l_pref);
                                l_pref.insert(0, l_icon);
                                let left_pref_w: usize =
                                    l_pref.iter().map(|s| display_width(&s.text)).sum();
                                let mut r_pref = if s_idx == 0 {
                                    styled_split_right_prefix_spans_with_group_glyph_for_focus(
                                        r.kind,
                                        r.mov_side,
                                        r.group,
                                        seg_glyph,
                                        r.new_line,
                                        hunk_focus,
                                        None,
                                        &self.theme,
                                        sbs_new_w,
                                    )
                                } else {
                                    styled_split_right_continuation_prefix_spans_with_group_glyph(
                                        seg_glyph,
                                        &self.theme,
                                        None,
                                        sbs_new_w,
                                    )
                                };
                                let r_icon = make_expand_span(expand_icon, &r_pref);
                                r_pref.insert(0, r_icon);
                                let right_pref_w: usize =
                                    r_pref.iter().map(|s| display_width(&s.text)).sum();

                                let row = side_by_side_row_segment_spans_for_focus(
                                    r,
                                    s_idx,
                                    sbs_left_w,
                                    sbs_right_w,
                                    l_pref,
                                    r_pref,
                                    row_focus,
                                    row_in_band && row_focus.is_none(),
                                    self.col_offset,
                                    self.word_diff,
                                    self.syntax_on,
                                    &self.theme,
                                );
                                let mut spans = row.spans;
                                if !left_hl.is_empty() && sbs_left_w > left_pref_w {
                                    let left_text_cols = sbs_left_w - left_pref_w;
                                    spans = overlay_search_highlights(
                                        spans,
                                        left_pref_w,
                                        left_text_cols,
                                        s_idx * left_text_cols + self.col_offset,
                                        &left_hl,
                                        &self.theme,
                                    );
                                }
                                if !right_hl.is_empty() && sbs_right_w > right_pref_w {
                                    let right_text_cols = sbs_right_w - right_pref_w;
                                    spans = overlay_search_highlights(
                                        spans,
                                        sbs_left_w + 1 + right_pref_w,
                                        right_text_cols,
                                        s_idx * right_text_cols + self.col_offset,
                                        &right_hl,
                                        &self.theme,
                                    );
                                }
                                if !left_sel.is_empty() && sbs_left_w > left_pref_w {
                                    let left_text_cols = sbs_left_w - left_pref_w;
                                    spans = overlay_selection_highlights(
                                        spans,
                                        left_pref_w,
                                        left_text_cols,
                                        s_idx * left_text_cols + self.col_offset,
                                        &left_sel,
                                        &self.theme,
                                    );
                                }
                                if !right_sel.is_empty() && sbs_right_w > right_pref_w {
                                    let right_text_cols = sbs_right_w - right_pref_w;
                                    spans = overlay_selection_highlights(
                                        spans,
                                        sbs_left_w + 1 + right_pref_w,
                                        right_text_cols,
                                        s_idx * right_text_cols + self.col_offset,
                                        &right_sel,
                                        &self.theme,
                                    );
                                }
                                line_src.push(Some(idx));
                                lines.push(fit_line(spans, content_width, row.line_bg));
                            }
                            vis_i += 1;
                        }
                    } else {
                        let mod_side = item.mod_side();
                        let group_glyph = item.group_glyph();
                        let search_side = match mod_side {
                            Some(diffuse_core::ModSide::Del) => SearchSide::Old,
                            Some(diffuse_core::ModSide::Add) => SearchSide::New,
                            None => SearchSide::Unified,
                        };
                        let row_hl = self.search_highlights_for_row(
                            item.file_idx,
                            hunk_idx,
                            row_in_hunk,
                            search_side,
                        );
                        let row_sel = self.subline_highlights_for_row(idx, None);
                        let row_text = match mod_side {
                            Some(diffuse_core::ModSide::Del) => r.old_text(),
                            Some(diffuse_core::ModSide::Add) => r.new_text(),
                            None => r.text(),
                        };

                        for s_idx in 0..seg_count {
                            if vis_i >= content_start_vis && vis_i < content_end_vis {
                                let is_selected =
                                    idx == self.row_idx && self.vis_line == div_segs + s_idx;
                                let is_hovered = hover
                                    == Some(HoverTarget {
                                        flat_idx: idx,
                                        vis_line: div_segs + s_idx,
                                    });
                                let row_focus = if is_selected {
                                    Some(FocusCategory::Cursor)
                                } else if is_hovered {
                                    Some(FocusCategory::Hover)
                                } else {
                                    None
                                };
                                let seg_group_glyph = diffuse_core::GroupGlyph::for_wrapped_segment(
                                    group_glyph,
                                    s_idx,
                                    seg_count,
                                );
                                let mut prefix = if s_idx == 0 {
                                    styled_prefix_spans_with_widths_for_focus(
                                        r.kind,
                                        r.mov_side,
                                        mod_side,
                                        seg_group_glyph,
                                        r.group,
                                        (eff_proj != crate::types::ProjectionMode::Left)
                                            .then_some(r.new_line)
                                            .flatten(),
                                        (eff_proj != crate::types::ProjectionMode::Right)
                                            .then_some(r.old_line)
                                            .flatten(),
                                        &r.runs,
                                        hunk_focus,
                                        None,
                                        &self.theme,
                                        old_line_w,
                                        new_line_w,
                                    )
                                } else {
                                    continuation_prefix_spans_with_group_glyph_and_widths(
                                        seg_group_glyph,
                                        &self.theme,
                                        None,
                                        old_line_w,
                                        new_line_w,
                                    )
                                };
                                let expand_icon =
                                    self.hunk_expand_icon_for_segment(idx, s_idx, seg_counts);
                                let icon_span = make_expand_span(expand_icon, &prefix);
                                prefix.insert(0, icon_span);
                                let pref_w: usize =
                                    prefix.iter().map(|s| display_width(&s.text)).sum();
                                let rendered_row = if self.raw_diff {
                                    let piece = slice_by_visual_width(
                                        &row_text,
                                        s_idx * diff_text_cols,
                                        diff_text_cols,
                                    );
                                    let is_last_seg = s_idx + 1 == seg_count;
                                    let raw = raw_row_spans_for_focus(
                                        r.kind,
                                        prefix,
                                        &piece,
                                        row_focus,
                                        row_in_band && row_focus.is_none(),
                                        is_last_seg,
                                        &self.theme,
                                    );
                                    let spans = overlay_search_highlights(
                                        raw.spans,
                                        pref_w,
                                        diff_text_cols,
                                        s_idx * diff_text_cols,
                                        &row_hl,
                                        &self.theme,
                                    );
                                    let spans = overlay_selection_highlights(
                                        spans,
                                        pref_w,
                                        diff_text_cols,
                                        s_idx * diff_text_cols,
                                        &row_sel,
                                        &self.theme,
                                    );
                                    fit_line(spans, content_width, raw.line_bg)
                                } else {
                                    let seg_start = s_idx * diff_text_cols;
                                    let seg_end = seg_start + diff_text_cols;
                                    let row = row_segment_spans_for_focus(
                                        &row_text,
                                        r.is_peer(),
                                        r.kind,
                                        r.mov_side,
                                        mod_side,
                                        &r.runs,
                                        seg_start,
                                        seg_end,
                                        prefix,
                                        row_focus,
                                        row_in_band && row_focus.is_none(),
                                        self.col_offset,
                                        self.word_diff,
                                        self.syntax_on,
                                        &self.theme,
                                    );
                                    let spans = overlay_search_highlights(
                                        row.spans,
                                        pref_w,
                                        diff_text_cols,
                                        seg_start + self.col_offset,
                                        &row_hl,
                                        &self.theme,
                                    );
                                    let spans = overlay_selection_highlights(
                                        spans,
                                        pref_w,
                                        diff_text_cols,
                                        seg_start + self.col_offset,
                                        &row_sel,
                                        &self.theme,
                                    );
                                    fit_line(spans, content_width, row.line_bg)
                                };
                                line_src.push(Some(idx));
                                lines.push(rendered_row);
                            }
                            vis_i += 1;
                        }
                    }
                }
            }

            if callouts.contains_key(&idx) {
                // Focused (or hovered) rows re-render their note block with the
                // focused note highlighted; other rows use the cached lines.
                let note_start = div_segs + seg_counts[idx];
                let note_focus_for = |target_vis_line: usize| -> Option<NoteRowFocus> {
                    if target_vis_line < note_start {
                        return None;
                    }
                    match self.visual_target_at(idx, target_vis_line) {
                        Some(super::super::notes::VisualTarget::Note {
                            note_idx,
                            line_idx,
                            ..
                        }) => Some(NoteRowFocus { note_idx, line_idx }),
                        _ => None,
                    }
                };
                let cursor_note_focus = if idx == self.row_idx {
                    note_focus_for(self.vis_line)
                } else {
                    None
                };
                let (focus, focus_cat) = if cursor_note_focus.is_some() {
                    (cursor_note_focus, FocusCategory::Cursor)
                } else if let Some(h) = hover.filter(|h| h.flat_idx == idx) {
                    (note_focus_for(h.vis_line), FocusCategory::Hover)
                } else {
                    (None, FocusCategory::Cursor)
                };
                let block = if focus.is_some() {
                    self.note_block_lines_for_focus(idx, content_width, focus, focus_cat)
                } else {
                    callouts.get(&idx).cloned().unwrap_or_default()
                };
                for nline in block {
                    if vis_i >= content_start_vis && vis_i < content_end_vis {
                        line_src.push(Some(idx));
                        lines.push(nline);
                    }
                    vis_i += 1;
                }
            }
        }

        while lines.len() < vh {
            line_src.push(None);
            lines.push(Line::default());
        }

        if cfg!(debug_assertions) {
            for (idx, line) in lines.iter().enumerate() {
                let vw: usize = line
                    .spans
                    .iter()
                    .map(|s| diffuse_render::display_width(s.content.as_ref()))
                    .sum();
                debug_assert!(
                    vw <= content_width,
                    "render_diff_viewport_lines produced grid line {idx} ({}) with visual width ({vw}) > content_width ({content_width}):\n\n{}",
                    self.viewport_line_origin(line_src.get(idx).copied().flatten()),
                    escape_ansi_for_diagnostic(&line.to_string()),
                );
            }
        }

        let (thumb_offset, thumb_size) = if has_scrollbar {
            let header_vis = counts.first().copied().unwrap_or(1);
            Self::scrollbar_thumb_for(track_h, vh, total_vis_lines, self.scroll, header_vis)
                .unwrap_or((0, 0))
        } else {
            (0, 0)
        };

        tracing::trace!(
            scroll = self.scroll,
            rows = lines.len(),
            elapsed_ms = frame_start.elapsed().as_millis(),
            "viewport frame rendered"
        );

        (
            lines,
            has_scrollbar,
            thumb_offset,
            thumb_size,
            content_width,
        )
    }
}

#[cfg(test)]
mod tests;
