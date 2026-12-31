use crate::{
    app::{AppState, geometry::ScrollbarCell},
    event::PixelY,
    types::HoverTarget,
};

impl AppState {
    /// Minimum visual lines scrolled per mouse-wheel tick (mobile / compact
    /// viewports).
    pub const MIN_MOUSE_WHEEL_LINES: usize = 3;
    /// Maximum visual lines scrolled per mouse-wheel tick (ultra-tall
    /// monitors).
    pub const MAX_MOUSE_WHEEL_LINES: usize = 12;

    /// Visual lines scrolled per viewport mouse-wheel tick, scaled to roughly
    /// 10% of the visible viewport height so small mobile screens stay gentle
    /// (`3` lines) while tall desktop monitors scroll briskly (`~9` lines at 90
    /// rows, capped at `12`).
    #[must_use]
    pub(crate) fn mouse_wheel_lines_for_viewport(viewport_height: usize) -> usize {
        (viewport_height / 10).clamp(Self::MIN_MOUSE_WHEEL_LINES, Self::MAX_MOUSE_WHEEL_LINES)
    }

    /// Viewport-scaled mouse-wheel step for the current viewport height.
    #[must_use]
    pub(crate) fn mouse_wheel_lines(&self) -> usize {
        Self::mouse_wheel_lines_for_viewport(self.viewport_height)
    }

    pub(crate) fn on_mouse_scroll(&mut self, up: bool, n: usize, row: usize, col: usize) {
        self.on_mouse_scroll_n(up, n, 1, row, col);
    }

    pub(crate) fn on_mouse_scroll_n(
        &mut self,
        up: bool,
        n: usize,
        repeat: usize,
        row: usize,
        col: usize,
    ) {
        if repeat == 0 {
            return;
        }
        let diff_x = self.last_diff_x;
        let header_offset = self.last_viewport_start;
        let vh = self.viewport_height;
        if diff_x > 0 && col < diff_x && row >= header_offset && row < header_offset + vh {
            self.on_file_browser_scroll_n(up, n, repeat, row, col);
            return;
        }
        let cw = self.last_content_width;
        let track_h = self.screen_height;
        tracing::debug!(
            up,
            row,
            col,
            n,
            repeat,
            is_dragging_scrollbar = self.is_dragging_scrollbar,
            "on_mouse_scroll"
        );
        let total_vis = self.cached_geometry(cw).total_vis_lines;
        let has_scrollbar = !self.raw_diff && total_vis > vh && vh > 2;
        if has_scrollbar && col >= diff_x + cw.saturating_sub(1) && row < track_h {
            let max_scroll = total_vis.saturating_sub(vh) as f64;
            let exact_step =
                Self::scrollbar_step_exact(track_h, vh, total_vis, Self::MIN_MOUSE_WHEEL_LINES)
                    * repeat as f64;
            let base = self.effective_scrollbar_scroll();
            let next = if up {
                (base + exact_step).min(max_scroll)
            } else {
                (base - exact_step).max(0.0)
            };
            self.scroll_to_visual(next.round() as usize);
            self.scrollbar_scroll_exact = Some(next);
        } else {
            let delta = n.saturating_mul(repeat);
            if up {
                self.scroll_to_visual(self.scroll.saturating_sub(delta));
            } else {
                self.scroll_to_visual(self.scroll.saturating_add(delta));
            }
        }
        if self.hover.is_some() && !self.is_dragging_scrollbar {
            self.on_mouse_move(row, col);
        }
    }

    /// Resolve a terminal `(row, col)` to the diff viewport [`HoverTarget`]
    /// directly under the pointer, or `None` when the pointer is outside the
    /// diff grid (header, status bar, bottom ribbon, scrollbar, or padding
    /// below the last line).
    #[must_use]
    pub fn hover_target_at(&mut self, row: usize, col: usize) -> Option<HoverTarget> {
        let header_offset = self.last_viewport_start;
        let vh = self.viewport_height;
        let diff_x = self.last_diff_x;
        let cw = self.last_content_width;
        if self.flat.is_empty()
            || cw == 0
            || row < header_offset
            || row >= header_offset + vh
            || col < diff_x
            || col >= diff_x + cw
        {
            return None;
        }
        let row_in_viewport = row - header_offset;
        let geo = self.cached_geometry(cw);
        let target_vis = self.viewport_row_to_visual_from_layout(
            &geo.starts,
            &geo.seg_counts,
            geo.content_width,
            row_in_viewport,
        );
        if target_vis >= geo.total_vis_lines {
            return None;
        }
        let i = geo
            .starts
            .partition_point(|&s| s <= target_vis)
            .saturating_sub(1);
        let (&start, &count) = (geo.starts.get(i)?, geo.counts.get(i)?);
        if target_vis >= start && target_vis < start + count {
            Some(HoverTarget {
                flat_idx: i,
                vis_line: target_vis - start,
            })
        } else {
            None
        }
    }

    /// Update the transient mouse hover target for pointer position `(row,
    /// col)`. Returns `true` iff the resolved hover target changed (so the
    /// event loop can skip redundant repaints when sweeping horizontally
    /// across the same row).
    pub fn on_mouse_move(&mut self, row: usize, col: usize) -> bool {
        if self.is_in_modal()
            || self.is_dragging_scrollbar
            || self.is_dragging_file_browser_scrollbar
            || self.anchor.is_some()
        {
            return self.clear_hover();
        }
        let header_offset = self.last_viewport_start;
        let vh = self.viewport_height;
        let in_fb = self.last_diff_x > 0
            && col < self.last_diff_x
            && row >= header_offset
            && row < header_offset + vh;
        self.file_browser_hovered = in_fb;
        let next_fb = if in_fb
            && col < self.last_file_browser_width
            && !self.is_on_file_browser_scrollbar(col)
        {
            let tree_idx = self.file_browser_scroll + (row - header_offset);
            let tree = self.file_browser_tree();
            (tree_idx < tree.len()).then_some(tree_idx)
        } else {
            None
        };
        let next_diff = if in_fb {
            None
        } else {
            self.hover_target_at(row, col)
        };
        let changed = self.hover != next_diff || self.file_browser_hover != next_fb;
        if changed {
            self.hover = next_diff;
            self.file_browser_hover = next_fb;
        }
        changed
    }

    /// Clear any active mouse hover highlight. Returns `true` if one was
    /// previously active.
    pub fn clear_hover(&mut self) -> bool {
        let a = self.hover.take().is_some();
        let b = self.file_browser_hover.take().is_some();
        self.file_browser_hovered = false;
        a || b
    }

    pub(crate) fn on_scrollbar_click(&mut self, row: usize, col: usize, pixel_y: Option<PixelY>) {
        let cw = self.last_content_width;
        let track_h = self.screen_height;
        let vh = self.viewport_height;
        self.is_dragging_scrollbar = true;
        let geo = self.cached_geometry(cw);
        let total_vis = geo.total_vis_lines;
        let header_vis = geo.counts.first().copied().unwrap_or(1);
        let effective_scroll = self.effective_scrollbar_scroll();
        if let Some(sub) =
            Self::scrollbar_subcell_for_exact(track_h, vh, total_vis, effective_scroll)
        {
            let max_scroll = total_vis.saturating_sub(vh);
            let thumb_size = sub.size_halves / 2;
            let span_halves = track_h.saturating_sub(thumb_size) * 2;
            if sub.cell_at(row) != ScrollbarCell::Track {
                // Clicked directly on the rendered thumb (including half-cell
                // edge cells): preserve current scroll position and record the
                // signed sub-cell grab offset.
                let grab_halves = (row * 2) as isize - sub.start_halves as isize;
                self.scrollbar_drag_grab = Some(grab_halves);
                self.scrollbar_drag_grab_exact = pixel_y.map(|py| {
                    let y_halves = py.to_halves(track_h);
                    let exact_start = Self::scrollbar_exact_start_halves(
                        track_h,
                        thumb_size,
                        max_scroll,
                        effective_scroll,
                    );
                    y_halves - exact_start
                });
                tracing::debug!(
                    row,
                    col,
                    start_halves = sub.start_halves,
                    size_halves = sub.size_halves,
                    grab_halves,
                    grab_exact = ?self.scrollbar_drag_grab_exact,
                    "scrollbar thumb grab (no snap)"
                );
            } else if let Some(py) = pixel_y {
                // Track seek in SGR-Pixels mode: center thumb continuously on
                // the clicked pixel Y and anchor subsequent drag there.
                let y_halves = py.to_halves(track_h);
                let target_halves =
                    (y_halves - (sub.size_halves as f64 / 2.0)).clamp(0.0, span_halves as f64);
                let exact_scroll = Self::scrollbar_exact_scroll_for_halves(
                    track_h,
                    thumb_size,
                    max_scroll,
                    target_halves,
                );
                tracing::debug!(row, col, exact_scroll, "scrollbar pixel track seek");
                self.scroll_to_visual(exact_scroll.round() as usize);
                self.scrollbar_scroll_exact = Some(exact_scroll);
                self.scrollbar_drag_grab =
                    Self::scrollbar_subcell_for_exact(track_h, vh, total_vis, exact_scroll)
                        .map(|new_sub| (row * 2) as isize - new_sub.start_halves as isize);
                self.scrollbar_drag_grab_exact = Some(y_halves - target_halves);
            } else {
                // Clicked on the track outside the thumb: seek immediately on
                // the half-cell scale and anchor drag relative to the new thumb
                // position.
                let target_vis =
                    Self::scrollbar_scroll_for_row(track_h, vh, total_vis, header_vis, row);
                tracing::debug!(row, col, target_vis, "scrollbar track seek");
                self.scroll_to_visual(target_vis);
                self.scrollbar_drag_grab =
                    Self::scrollbar_subcell_for_exact(track_h, vh, total_vis, self.scroll as f64)
                        .map(|new_sub| (row * 2) as isize - new_sub.start_halves as isize);
                self.scrollbar_drag_grab_exact = None;
            }
        } else {
            let target_vis =
                Self::scrollbar_scroll_for_row(track_h, vh, total_vis, header_vis, row);
            tracing::debug!(row, col, target_vis, "scrollbar mousedown");
            self.scroll_to_visual(target_vis);
            self.scrollbar_drag_grab = None;
            self.scrollbar_drag_grab_exact = None;
        }
    }

    pub(crate) fn on_scrollbar_drag(&mut self, row: usize, pixel_y: Option<PixelY>) {
        let cw = self.last_content_width;
        let track_h = self.screen_height;
        let vh = self.viewport_height;
        let geo = self.cached_geometry(cw);
        let total_vis = geo.total_vis_lines;
        let header_vis = geo.counts.first().copied().unwrap_or(1);
        if let (Some(py), Some(grab_exact)) = (pixel_y, self.scrollbar_drag_grab_exact)
            && let Some(thumb_size) = Self::scrollbar_thumb_size(track_h, vh, total_vis)
        {
            let max_scroll = total_vis.saturating_sub(vh);
            let y_halves = py.to_halves(track_h);
            let exact_scroll = Self::scrollbar_exact_scroll_for_halves(
                track_h,
                thumb_size,
                max_scroll,
                y_halves - grab_exact,
            );
            tracing::debug!(
                row,
                y_halves,
                exact_scroll,
                grab_exact,
                prev_scroll = self.scroll,
                "scrollbar pixel drag"
            );
            self.scroll_to_visual(exact_scroll.round() as usize);
            self.scrollbar_scroll_exact = Some(exact_scroll);
            return;
        }
        let target_vis = if let Some(grab_halves) = self.scrollbar_drag_grab {
            if row == 0 {
                0
            } else if row >= track_h.saturating_sub(1) {
                total_vis.saturating_sub(vh)
            } else {
                let target_halves = ((row * 2) as isize - grab_halves).max(0) as usize;
                Self::scrollbar_scroll_for_halves(track_h, vh, total_vis, target_halves)
            }
        } else {
            Self::scrollbar_scroll_for_row(track_h, vh, total_vis, header_vis, row)
        };
        tracing::debug!(
            row,
            target_vis,
            grab = self.scrollbar_drag_grab,
            prev_scroll = self.scroll,
            "scrollbar drag"
        );
        self.scroll_to_visual(target_vis);
    }

    /// Return the content-relative column of the `≈` glyph in the moved-line
    /// gutter badge (`≈-` / `≈+`) for `flat[flat_idx]`, or `None` when the row
    /// is not a moved diff row, raw diff mode is active, or the badge does not
    /// fit in the pane.
    #[must_use]
    pub(crate) fn mov_glyph_col(&self, flat_idx: usize, cw: usize) -> Option<usize> {
        if self.raw_diff {
            return None;
        }
        let item = self.flat.get(flat_idx)?;
        if !item.is_diff_row() {
            return None;
        }
        let row = self.row_of(item)?;
        if row.kind != diffuse_core::parse::RowKind::Mov {
            return None;
        }
        let mov_side = row.mov_side?;
        if self.is_side_by_side() {
            let (left_w, right_w) = diffuse_render::split_pane_widths(cw);
            match mov_side {
                diffuse_core::wire::MovSide::Src => {
                    let left_pref_w = crate::app::geometry::vis::EXPAND_GUTTER_WIDTH
                        + diffuse_render::gutter_width(self.old_line_num.width);
                    left_pref_w.checked_sub(2).filter(|_| left_pref_w <= left_w)
                }
                diffuse_core::wire::MovSide::Tgt => {
                    let right_pref_w = crate::app::geometry::vis::EXPAND_GUTTER_WIDTH
                        + diffuse_render::gutter_width(self.new_line_num.width);
                    right_pref_w
                        .checked_sub(2)
                        .filter(|_| right_w > 0 && right_pref_w <= right_w)
                        .map(|c| left_w + 1 + c)
                }
            }
        } else {
            let (pref_w, _) = self.effective_unified_metrics(cw);
            pref_w.checked_sub(2)
        }
    }

    /// Returns `true` when any drag or selection-tracking gesture is active
    /// and requires a matching `MouseEventKind::Up` to finish.
    #[inline]
    pub(crate) fn has_active_mouse_drag(&self) -> bool {
        self.is_dragging_scrollbar
            || self.is_dragging_file_browser_scrollbar
            || self.is_subline_dragging()
            || self.anchor.is_some()
    }

    /// Returns `true` if `(row, col)` falls inside the topmost open modal's
    /// outer bounds (using the last rendered rect when available, or deriving
    /// it from terminal dimensions before the first render).
    pub(crate) fn modal_area_contains(&self, row: usize, col: usize) -> bool {
        if let Some(ref finder) = self.file_finder
            && finder.hit_map.modal_w > 0
        {
            return finder.hit_map.contains(row, col);
        }
        if let Some(ref palette) = self.command_palette
            && palette.hit_map.modal_w > 0
        {
            return palette.hit_map.contains(row, col);
        }
        let rect = self.last_modal_area.unwrap_or_else(|| {
            let area = ratatui::layout::Rect::new(
                0,
                0,
                self.terminal_width.min(u16::MAX as usize) as u16,
                self.screen_height.min(u16::MAX as usize) as u16,
            );
            if self.show_help {
                crate::view::help_modal_area(area)
            } else if self.is_search_prompt_active() {
                ratatui::layout::Rect::new(0, 1, area.width, 1)
            } else if self.file_finder.is_some() {
                crate::view::finder_modal_area(area)
            } else {
                crate::view::standard_modal_area(area)
            }
        });
        let x0 = rect.x as usize;
        let x1 = rect.x.saturating_add(rect.width) as usize;
        let y0 = rect.y as usize;
        let y1 = rect.y.saturating_add(rect.height) as usize;
        col >= x0 && col < x1 && row >= y0 && row < y1
    }

    pub(crate) fn on_mouse_drag_end(&mut self) {
        tracing::debug!(
            is_dragging_scrollbar = self.is_dragging_scrollbar,
            "EndMouseDrag"
        );
        self.is_dragging_scrollbar = false;
        self.scrollbar_drag_grab = None;
        self.scrollbar_drag_grab_exact = None;
        self.is_dragging_file_browser_scrollbar = false;
        self.file_browser_scrollbar_drag_grab = None;
        self.file_browser_scrollbar_drag_grab_exact = None;
        if self.finish_subline_drag() {
            return;
        }
        if let Some(anchor) = self.anchor {
            if anchor != self.row_idx {
                self.confirmed_sel = self.compute_selection();
            }
            self.anchor = None;
        }
    }
}

#[cfg(test)]
mod tests;
