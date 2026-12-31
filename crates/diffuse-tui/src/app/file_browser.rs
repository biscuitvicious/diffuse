//! File browser pane state, tree caching, independent scrolling, and scrollbar
//! interaction on [`AppState`].

use std::sync::Arc;

use super::{AppState, geometry::ScrollbarCell};
use crate::{
    event::PixelY,
    file_browser::{
        FileBrowserLayout, FileTreeRow, FileTreeRowKind, build_file_tree,
        compute_file_browser_layout, resolve_tree_file_row,
    },
};

impl AppState {
    /// Whether the mouse pointer is currently hovering inside a visible file
    /// browser pane.
    #[must_use]
    pub(crate) fn is_file_browser_hovered(&self) -> bool {
        self.file_browser_hovered && self.last_diff_x > 0
    }

    /// Whether terminal column `col` falls within the file browser scrollbar's
    /// 3-column hit area (the track column plus 1 column to its left and
    /// right).
    #[must_use]
    pub(crate) fn is_on_file_browser_scrollbar(&self, col: usize) -> bool {
        if !self.last_file_browser_has_scrollbar {
            return false;
        }
        let bar_col = self.last_file_browser_width;
        col >= bar_col.saturating_sub(1) && col <= bar_col + 1
    }

    /// Return the cached flattened file tree for `self.active_output().files`,
    /// building it on first access after a content mutation.
    pub(crate) fn file_browser_tree(&mut self) -> Arc<Vec<FileTreeRow>> {
        if let Some(ref tree) = self.file_browser_tree {
            return Arc::clone(tree);
        }
        let tree = Arc::new(build_file_tree(&self.active_output().files));
        self.file_browser_tree = Some(Arc::clone(&tree));
        tree
    }

    /// Compute the file browser column layout for the available horizontal
    /// width `avail_width` (after any right-edge diff scrollbar), viewport
    /// height `vh`, and full terminal width `term_width`.
    pub(crate) fn file_browser_layout_for(
        &mut self,
        avail_width: usize,
        vh: usize,
        term_width: usize,
    ) -> FileBrowserLayout {
        let tree = self.file_browser_tree();
        // Ensure the diff grid always retains strictly more than its collapsed
        // gutter width so `assert_content_width_fits_gutter` never panics even
        // when the user forces the file browser open on a tight terminal.
        let min_diff_w = self.gutter_width() + 1;
        compute_file_browser_layout(
            &tree,
            &self.active_output().files,
            self.show_file_browser,
            self.is_side_by_side(),
            avail_width,
            term_width,
            vh,
            min_diff_w,
        )
    }

    /// Toggle the file browser pane, overriding automatic width-based
    /// visibility.
    pub fn toggle_file_browser(&mut self) {
        let active = match self.show_file_browser {
            Some(forced) => forced,
            None => {
                if self.last_file_browser_width > 0 {
                    true
                } else if self.last_diff_x == 0 && self.last_content_width > 0 {
                    false
                } else {
                    let tw = self.terminal_width.max(80);
                    let vh = self.viewport_height.max(10);
                    self.file_browser_layout_for(tw.saturating_sub(1), vh, tw)
                        .visible
                }
            }
        };
        self.show_file_browser = Some(!active);
        self.clear_hover();
        self.bump_content();
    }

    /// Clamp `file_browser_scroll` into valid bounds for `vh` and, when the
    /// active diff file changed since the last sync, scroll the file browser
    /// just enough to keep the newly selected file visible.
    pub(crate) fn sync_file_browser_scroll(&mut self, vh: usize) {
        let tree = self.file_browser_tree();
        let total = tree.len();
        let max_scroll = total.saturating_sub(vh);
        if self.file_browser_scroll > max_scroll {
            self.file_browser_scroll = max_scroll;
            self.file_browser_scroll_exact = None;
        }
        let cur_fi = self.current_file_idx();
        if self.file_browser_last_synced_file != Some(cur_fi) {
            self.file_browser_last_synced_file = Some(cur_fi);
            if let Some(pos) = tree.iter().position(
                |r| matches!(r.kind, FileTreeRowKind::File { file_idx, .. } if file_idx == cur_fi),
            ) {
                if pos < self.file_browser_scroll {
                    self.file_browser_scroll = pos;
                    self.file_browser_scroll_exact = None;
                } else if vh > 0 && pos >= self.file_browser_scroll + vh {
                    self.file_browser_scroll = (pos + 1).saturating_sub(vh).min(max_scroll);
                    self.file_browser_scroll_exact = None;
                }
            }
        }
    }

    /// Current fractional scroll position for the file browser scrollbar.
    #[must_use]
    pub(crate) fn effective_file_browser_scroll(&self) -> f64 {
        self.file_browser_scroll_exact
            .unwrap_or(self.file_browser_scroll as f64)
    }

    /// Set the file browser scroll offset, clamping to `[0, total - vh]`.
    pub(crate) fn scroll_file_browser_to(&mut self, target: usize) {
        let total = self.file_browser_tree().len();
        let max_scroll = total.saturating_sub(self.viewport_height);
        self.file_browser_scroll = target.min(max_scroll);
        self.file_browser_scroll_exact = None;
    }

    /// Handle mouse-wheel scrolling inside the file browser pane or on its
    /// scrollbar without moving the main diff viewport.
    pub(crate) fn on_file_browser_scroll_n(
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
        let vh = self.viewport_height;
        let total = self.file_browser_tree().len();
        let on_bar = self.is_on_file_browser_scrollbar(col);
        if on_bar && total > vh && vh > 2 {
            let max_scroll = total.saturating_sub(vh) as f64;
            let exact_step = Self::scrollbar_step_exact(vh, vh, total, Self::MIN_MOUSE_WHEEL_LINES)
                * repeat as f64;
            let base = self.effective_file_browser_scroll();
            let next = if up {
                (base + exact_step).min(max_scroll)
            } else {
                (base - exact_step).max(0.0)
            };
            self.scroll_file_browser_to(next.round() as usize);
            self.file_browser_scroll_exact = Some(next);
        } else {
            let delta = n.saturating_mul(repeat);
            if up {
                self.scroll_file_browser_to(self.file_browser_scroll.saturating_sub(delta));
            } else {
                self.scroll_file_browser_to(self.file_browser_scroll.saturating_add(delta));
            }
        }
        if !self.is_dragging_file_browser_scrollbar {
            self.on_mouse_move(row, col);
        }
    }

    /// Convert an optional viewport [`PixelY`] into half-row coordinates
    /// relative to the file browser pane (`0.0..=(viewport_height * 2)`).
    #[must_use]
    pub(crate) fn file_browser_pixel_y_halves(&self, pixel_y: Option<PixelY>) -> Option<f64> {
        pixel_y.map(|py| {
            (py.to_halves(self.screen_height) - (self.last_viewport_start * 2) as f64)
                .clamp(0.0, (self.viewport_height * 2) as f64)
        })
    }

    /// Handle left-click on the file browser's scrollbar track/thumb.
    pub(crate) fn on_file_browser_scrollbar_click(
        &mut self,
        rel_row: usize,
        rel_y_halves: Option<f64>,
    ) {
        let vh = self.viewport_height;
        let total = self.file_browser_tree().len();
        self.is_dragging_file_browser_scrollbar = true;
        let eff = self.effective_file_browser_scroll();
        if let Some(sub) = Self::scrollbar_subcell_for_exact(vh, vh, total, eff) {
            let max_scroll = total.saturating_sub(vh);
            let thumb_size = sub.size_halves / 2;
            let span_halves = vh.saturating_sub(thumb_size) * 2;
            if sub.cell_at(rel_row) != ScrollbarCell::Track {
                let grab_halves = (rel_row * 2) as isize - sub.start_halves as isize;
                self.file_browser_scrollbar_drag_grab = Some(grab_halves);
                self.file_browser_scrollbar_drag_grab_exact = rel_y_halves.map(|y_halves| {
                    let exact_start =
                        Self::scrollbar_exact_start_halves(vh, thumb_size, max_scroll, eff);
                    y_halves - exact_start
                });
            } else if let Some(y_halves) = rel_y_halves {
                let target_halves =
                    (y_halves - (sub.size_halves as f64 / 2.0)).clamp(0.0, span_halves as f64);
                let exact_scroll = Self::scrollbar_exact_scroll_for_halves(
                    vh,
                    thumb_size,
                    max_scroll,
                    target_halves,
                );
                self.scroll_file_browser_to(exact_scroll.round() as usize);
                self.file_browser_scroll_exact = Some(exact_scroll);
                self.file_browser_scrollbar_drag_grab =
                    Self::scrollbar_subcell_for_exact(vh, vh, total, exact_scroll)
                        .map(|new_sub| (rel_row * 2) as isize - new_sub.start_halves as isize);
                self.file_browser_scrollbar_drag_grab_exact = Some(y_halves - target_halves);
            } else {
                let target = Self::scrollbar_scroll_for_row(vh, vh, total, 1, rel_row);
                self.scroll_file_browser_to(target);
                self.file_browser_scrollbar_drag_grab = Self::scrollbar_subcell_for_exact(
                    vh,
                    vh,
                    total,
                    self.file_browser_scroll as f64,
                )
                .map(|new_sub| (rel_row * 2) as isize - new_sub.start_halves as isize);
                self.file_browser_scrollbar_drag_grab_exact = None;
            }
        } else {
            let target = Self::scrollbar_scroll_for_row(vh, vh, total, 1, rel_row);
            self.scroll_file_browser_to(target);
            self.file_browser_scrollbar_drag_grab = None;
            self.file_browser_scrollbar_drag_grab_exact = None;
        }
    }

    /// Handle vertical drag while holding the file browser's scrollbar thumb.
    pub(crate) fn on_file_browser_scrollbar_drag(
        &mut self,
        rel_row: usize,
        rel_y_halves: Option<f64>,
    ) {
        let vh = self.viewport_height;
        let total = self.file_browser_tree().len();
        if let (Some(y_halves), Some(grab_exact)) =
            (rel_y_halves, self.file_browser_scrollbar_drag_grab_exact)
            && let Some(thumb_size) = Self::scrollbar_thumb_size(vh, vh, total)
        {
            let max_scroll = total.saturating_sub(vh);
            let exact_scroll = Self::scrollbar_exact_scroll_for_halves(
                vh,
                thumb_size,
                max_scroll,
                y_halves - grab_exact,
            );
            self.scroll_file_browser_to(exact_scroll.round() as usize);
            self.file_browser_scroll_exact = Some(exact_scroll);
            return;
        }
        let target = if let Some(grab_halves) = self.file_browser_scrollbar_drag_grab {
            if rel_row == 0 {
                0
            } else if rel_row >= vh.saturating_sub(1) {
                total.saturating_sub(vh)
            } else {
                let target_halves = ((rel_row * 2) as isize - grab_halves).max(0) as usize;
                Self::scrollbar_scroll_for_halves(vh, vh, total, target_halves)
            }
        } else {
            Self::scrollbar_scroll_for_row(vh, vh, total, 1, rel_row)
        };
        self.scroll_file_browser_to(target);
    }

    /// Handle left-click on a content row in the file browser pane: jumps to
    /// the clicked file (or topmost descendant file when clicking a directory),
    /// expanding it automatically if it is collapsed.
    pub(crate) fn on_file_browser_click(&mut self, rel_row: usize) {
        let tree_idx = self.file_browser_scroll + rel_row;
        let tree = self.file_browser_tree();
        if let Some(target_idx) = resolve_tree_file_row(&tree, tree_idx)
            && let Some(FileTreeRow {
                kind: FileTreeRowKind::File { file_idx, .. },
                ..
            }) = tree.get(target_idx)
        {
            let fi = *file_idx;
            self.goto_file_and_expand(fi, true);
        }
    }
}
