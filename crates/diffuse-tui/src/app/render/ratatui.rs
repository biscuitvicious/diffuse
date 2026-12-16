//! Terminal UI layout rendering via Ratatui widgets and frame buffers.

use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::Style,
};

use crate::{
    app::AppState,
    view::{
        SearchOverlayStatus, bottom_ribbon_line_for,
        file_browser::{file_browser_divider_lines, file_browser_lines, scrollbar_column_lines},
        header::{search_prompt_bar_line, status_bar_line},
        modals::{render_finder_modal_widget, render_help_modal_widget, render_note_modal_widget},
        span::{render_line_to_buffer, render_lines_to_buffer},
        to_color,
    },
};

impl AppState {
    /// Render visual frame to a Ratatui [`Frame`] with structured layout
    /// components.
    pub fn render_ratatui_frame(&mut self, f: &mut Frame) {
        let area = f.area();
        let width = area.width as usize;
        let cur_fi = self.current_file_idx();

        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1), // Header bar
                Constraint::Length(1), // Secondary status bar (reserved)
                Constraint::Min(1),    // Main diff area
                Constraint::Length(1), // Bottom ribbon
            ])
            .split(area);
        let diff_vh = chunks[2].height as usize;

        // Scrollbar pre-pass inputs that need no borrows held.
        let est_avail = if self.raw_diff {
            width
        } else {
            width.saturating_sub(1)
        };
        let pre_fb = self.file_browser_layout_for(est_avail, diff_vh, width);
        let est_cw = est_avail.saturating_sub(pre_fb.total_w);
        let pre_geo = self.cached_geometry(est_cw);
        let est_total = pre_geo.total_vis_lines;

        self.poll_status_expiry(std::time::Instant::now());

        // Owned up front so no borrow is held across the mutable viewport
        // call below.
        let status_msg_owned: Option<(String, bool)> = self
            .visible_status_message()
            .map(|(m, ok)| (m.to_string(), ok));
        let common_prefix = pre_geo.common_prefix.as_deref();
        let total_counts = pre_geo.total_counts;

        let file = self.output.files.get(cur_fi);
        // Reserve the secondary slot even when empty so showing/hiding
        // never shifts diff rows. Emptiness is width-independent (see
        // `status_layout::segments_for`), so flags suffice for layout.
        // The empty state ("No diff to display.") lives in the bar itself
        // with no timeout, so zero files always shows the bar.
        let expanded_diff = !self.is_side_by_side() && self.expand_mods == Some(true);
        let show_status_base = status_msg_owned.is_some()
            || self.is_streaming
            || self.hunk_edit
            || self.search.is_some()
            || self.raw_diff
            || expanded_diff
            || self.col_offset > 0
            || !self.num_buffer.is_empty()
            || self.output.files.is_empty();

        // Scrollbar pre-pass: the horizontal split needs to know up front
        // whether the bar column exists. Heights come from the vertical
        // chunks above, so this estimates with the scrollbar-width content.
        // Layout is Header/Status/Diff/Ribbon, so the diff is chunk 2.
        let show_bar = file.is_some()
            && !self.raw_diff
            && width > 1
            && est_total > diff_vh
            && diff_vh > 2
            && area.height > 0;

        // Root column layout: the app column (all rows) plus, when needed,
        // a 1-wide full-height scrollbar column.
        let (main_area, bar_area) = if show_bar {
            let bar_w = 1u16.min(area.width);
            let main_w = area.width.saturating_sub(bar_w);
            (
                Rect {
                    width: main_w,
                    ..area
                },
                Some(Rect {
                    x: area.x + main_w,
                    width: bar_w,
                    ..area
                }),
            )
        } else {
            (area, None)
        };
        let main_width = main_area.width as usize;
        let track_h = area.height as usize;

        // Same row heights as `chunks`, narrowed to `main_area.width`.
        let main_chunks = [
            Rect {
                width: main_area.width,
                ..chunks[0]
            },
            Rect {
                width: main_area.width,
                ..chunks[1]
            },
            Rect {
                width: main_area.width,
                ..chunks[2]
            },
            Rect {
                width: main_area.width,
                ..chunks[3]
            },
        ];

        let mut chunk_idx = 0;

        // 1. Header Bar
        let header_line = crate::view::header_bar_line(
            &self.repo,
            &self.theme,
            Some(total_counts),
            Some(&self.output.branch),
            self.commit_range.as_deref(),
            self.spec.is_staged(),
            self.header_file_count(),
            main_width,
        );
        let header_bg = to_color(self.theme.palette.ui.header_bar_bg);
        render_line_to_buffer(
            &header_line,
            main_chunks[chunk_idx],
            Style::default().bg(header_bg),
            f.buffer_mut(),
        );
        chunk_idx += 1;

        // 2. Secondary status bar (reserved with status bg when empty).
        let status_area = main_chunks[chunk_idx];
        chunk_idx += 1;

        // 3. Main diff area.
        let diff_area = main_chunks[chunk_idx];
        chunk_idx += 1;

        let ribbon_area = main_chunks[chunk_idx];

        if self.output.files.get(cur_fi).is_none() {
            let bg = to_color(self.theme.palette.ui.bg_base);
            // Main area stays blank: the empty-state notice lives in the
            // secondary bar (persistent, no timeout).
            render_lines_to_buffer(&[], diff_area, Style::default().bg(bg), f.buffer_mut());

            let show_status = show_status_base
                || common_prefix.is_some_and(|p| !crate::core::parse::path_is_empty(p));
            if let Some(ref search) = self.search
                && search.mode == crate::app::SearchMode::Prompt
            {
                let prompt_line = search_prompt_bar_line(
                    main_width,
                    search.direction,
                    search.query(),
                    search.cursor_col(),
                    search.active_display_index(),
                    search.matches.len(),
                    search.evaluated,
                    search.scanning,
                    &self.theme,
                );
                let status_bg = to_color(self.theme.palette.ui.status_bar_bg);
                render_line_to_buffer(
                    &prompt_line,
                    status_area,
                    Style::default().bg(status_bg),
                    f.buffer_mut(),
                );
            } else if show_status {
                let cur_hunk = self.current_hunk().unwrap_or(0);
                let none_file = None;
                let hunk_counts = None;
                let msg_ref = status_msg_owned.as_ref().map(|(m, ok)| (m.as_str(), *ok));
                let search_overlay = self.search.as_ref().and_then(|s| {
                    (s.mode == crate::app::SearchMode::Overlay).then(|| SearchOverlayStatus {
                        direction: s.direction,
                        query: s.query(),
                        active_match: s.active_display_index(),
                        total_matches: s.matches.len(),
                        scanning: s.scanning,
                    })
                });
                let status_line = status_bar_line(crate::view::StatusBarContext {
                    cur_fi,
                    total_files: self.output.files.len(),
                    cur_hunk,
                    total_hunks: 0,
                    raw_diff: self.raw_diff,
                    hunk_edit: self.hunk_edit,
                    side_by_side: self.is_side_by_side(),
                    expanded_diff,
                    col_offset: self.col_offset,
                    num_buffer: &self.num_buffer,
                    common_prefix,
                    width: main_width,
                    is_streaming: self.is_streaming,
                    streaming_dot: self.streaming_dot(),
                    status_message: msg_ref,
                    search_overlay,
                    file: none_file,
                    hunk_counts,
                    theme: self.theme,
                });
                let status_bg = to_color(self.theme.palette.ui.status_bar_bg);
                render_line_to_buffer(
                    &status_line,
                    status_area,
                    Style::default().bg(status_bg),
                    f.buffer_mut(),
                );
            } else {
                let status_bg = to_color(self.theme.palette.ui.status_bar_bg);
                render_lines_to_buffer(
                    &[],
                    status_area,
                    Style::default().bg(status_bg),
                    f.buffer_mut(),
                );
            }

            let rib_line = bottom_ribbon_line_for(
                main_width,
                &self.theme.palette.ui,
                self.active_ribbon_mode(),
            );
            render_line_to_buffer(
                &rib_line,
                ribbon_area,
                Style::default().bg(bg),
                f.buffer_mut(),
            );

            self.last_viewport_start = diff_area.y as usize;
            self.viewport_height = diff_area.height as usize;
            self.last_content_width = main_width;
            self.last_diff_x = 0;
            self.last_file_browser_width = 0;
            self.last_file_browser_has_scrollbar = false;
            self.screen_height = track_h;

            if self.show_help {
                render_help_modal_widget(f, &self.theme, area);
            }
            if let Some(ref finder) = self.file_finder {
                render_finder_modal_widget(f, &self.output, finder, &self.theme, area);
            }
            return;
        }

        let file_path = self
            .output
            .files
            .get(cur_fi)
            .map(|fl| fl.path.clone())
            .unwrap_or_default();

        // 3b. Optional left-hand file browser pane inside `diff_area`.
        let fb_layout = self.file_browser_layout_for(main_width, diff_vh, width);
        let grid_area = if fb_layout.visible {
            let fb_total = fb_layout.total_w as u16;
            Rect {
                x: diff_area.x + fb_total,
                width: diff_area.width.saturating_sub(fb_total),
                ..diff_area
            }
        } else {
            diff_area
        };

        // 4. Diff Grid Viewport (no scrollbar chars here anymore; the bar
        // owns its own full-height column). Pass `grid_area.width` plus the
        // reserved diff-scrollbar column when `show_bar` is active so
        // `render_diff_viewport_lines` deducts it once and lands on exact
        // `grid_area.width`.
        let grid_pass_width = grid_area.width as usize + usize::from(show_bar);
        let (grid_lines, has_scrollbar, thumb_offset, thumb_size, content_width) =
            self.render_diff_viewport_lines(grid_pass_width, diff_area.height as usize, track_h);

        if cfg!(debug_assertions) {
            for gline in grid_lines.iter() {
                debug_assert!(
                    gline.width() <= content_width,
                    "grid line visual width ({}) exceeds content_width ({})",
                    gline.width(),
                    content_width
                );
            }
        }
        let diff_bg = to_color(self.theme.palette.ui.bg_base);
        let diff_fg = to_color(self.theme.palette.ui.text);
        render_lines_to_buffer(
            &grid_lines,
            grid_area,
            Style::default().fg(diff_fg).bg(diff_bg),
            f.buffer_mut(),
        );

        // 4b. Render file browser tree, independent scrollbar, and divider.
        if fb_layout.visible {
            self.sync_file_browser_scroll(diff_vh);
            let tree = self.file_browser_tree();
            let fb_lines = file_browser_lines(
                &tree,
                &self.output.files,
                self.file_browser_scroll,
                diff_vh,
                fb_layout.content_w,
                cur_fi,
                self.file_browser_hover,
                &self.theme,
            );
            let fb_content_area = Rect {
                x: diff_area.x,
                width: fb_layout.content_w as u16,
                ..diff_area
            };
            render_lines_to_buffer(
                &fb_lines,
                fb_content_area,
                Style::default().fg(diff_fg).bg(diff_bg),
                f.buffer_mut(),
            );

            if fb_layout.has_scrollbar {
                let fb_subcell = Self::scrollbar_subcell_for_exact(
                    diff_vh,
                    diff_vh,
                    tree.len(),
                    self.effective_file_browser_scroll(),
                );
                let (fb_off, fb_sz) = Self::scrollbar_thumb_for(
                    diff_vh,
                    diff_vh,
                    tree.len(),
                    self.file_browser_scroll,
                    1,
                )
                .unwrap_or((0, 0));
                let fb_bar_lines =
                    scrollbar_column_lines(diff_vh, fb_subcell, fb_off, fb_sz, &self.theme);
                let fb_bar_area = Rect {
                    x: diff_area.x + fb_layout.content_w as u16,
                    width: 1,
                    ..diff_area
                };
                let track_bg = to_color(self.theme.palette.ui.scrollbar_track);
                render_lines_to_buffer(
                    &fb_bar_lines,
                    fb_bar_area,
                    Style::default().bg(track_bg),
                    f.buffer_mut(),
                );
            }

            let div_lines = file_browser_divider_lines(diff_vh, &self.theme);
            let fb_div_area = Rect {
                x: diff_area.x + (fb_layout.total_w - 1) as u16,
                width: 1,
                ..diff_area
            };
            render_lines_to_buffer(
                &div_lines,
                fb_div_area,
                Style::default().bg(diff_bg),
                f.buffer_mut(),
            );
        }

        // 5. Full-height scrollbar column.
        if let Some(bar) = bar_area
            && has_scrollbar
        {
            let bar_geo = self.cached_geometry(content_width);
            let subcell = Self::scrollbar_subcell_for_exact(
                track_h,
                diff_area.height as usize,
                bar_geo.total_vis_lines,
                self.effective_scrollbar_scroll(),
            );
            let bar_lines =
                scrollbar_column_lines(track_h, subcell, thumb_offset, thumb_size, &self.theme);
            let track_bg = to_color(self.theme.palette.ui.scrollbar_track);
            render_lines_to_buffer(
                &bar_lines,
                bar,
                Style::default().bg(track_bg),
                f.buffer_mut(),
            );
        }
        // When the file browser pane is visible, it already displays the
        // shared directory path as its tree root, so omit it from the
        // secondary status bar.
        let status_common_prefix = (!fb_layout.visible).then_some(common_prefix).flatten();
        let show_status = show_status_base
            || status_common_prefix.is_some_and(|p| !crate::core::parse::path_is_empty(p));
        if let Some(ref search) = self.search
            && search.mode == crate::app::SearchMode::Prompt
        {
            let prompt_line = search_prompt_bar_line(
                main_width,
                search.direction,
                search.query(),
                search.cursor_col(),
                search.active_display_index(),
                search.matches.len(),
                search.evaluated,
                search.scanning,
                &self.theme,
            );
            let status_bg = to_color(self.theme.palette.ui.status_bar_bg);
            render_line_to_buffer(
                &prompt_line,
                status_area,
                Style::default().bg(status_bg),
                f.buffer_mut(),
            );
        } else if show_status {
            let cur_hunk = self.current_hunk().unwrap_or(0);
            let file_ref = self.output.files.get(cur_fi);
            let hunk_counts = file_ref.and_then(|fl| fl.hunks.get(cur_hunk).map(|h| h.counts()));
            let msg_ref = status_msg_owned.as_ref().map(|(m, ok)| (m.as_str(), *ok));
            let search_overlay = self.search.as_ref().and_then(|s| {
                (s.mode == crate::app::SearchMode::Overlay).then(|| SearchOverlayStatus {
                    direction: s.direction,
                    query: s.query(),
                    active_match: s.active_display_index(),
                    total_matches: s.matches.len(),
                    scanning: s.scanning,
                })
            });
            let status_line = status_bar_line(crate::view::StatusBarContext {
                cur_fi,
                total_files: self.output.files.len(),
                cur_hunk,
                total_hunks: file_ref.map_or(0, |fl| fl.hunks.len().max(1)),
                raw_diff: self.raw_diff,
                hunk_edit: self.hunk_edit,
                side_by_side: self.is_side_by_side(),
                expanded_diff,
                col_offset: self.col_offset,
                num_buffer: &self.num_buffer,
                common_prefix: status_common_prefix,
                width: main_width,
                is_streaming: self.is_streaming,
                streaming_dot: self.streaming_dot(),
                status_message: msg_ref,
                search_overlay,
                file: file_ref,
                hunk_counts,
                theme: self.theme,
            });
            let status_bg = to_color(self.theme.palette.ui.status_bar_bg);
            render_line_to_buffer(
                &status_line,
                status_area,
                Style::default().bg(status_bg),
                f.buffer_mut(),
            );
        } else {
            let status_bg = to_color(self.theme.palette.ui.status_bar_bg);
            render_lines_to_buffer(
                &[],
                status_area,
                Style::default().bg(status_bg),
                f.buffer_mut(),
            );
        }

        // 6. Bottom Ribbon
        let rib_line = bottom_ribbon_line_for(
            main_width,
            &self.theme.palette.ui,
            self.active_ribbon_mode(),
        );
        let rib_bg = to_color(self.theme.palette.ui.bg_base);
        render_line_to_buffer(
            &rib_line,
            ribbon_area,
            Style::default().bg(rib_bg),
            f.buffer_mut(),
        );

        // Update viewport metrics for diff area & file browser
        self.last_viewport_start = diff_area.y as usize;
        self.viewport_height = diff_area.height as usize;
        self.last_content_width = content_width;
        self.last_diff_x = (grid_area.x.saturating_sub(area.x)) as usize;
        self.last_file_browser_width = if fb_layout.visible {
            fb_layout.content_w
        } else {
            0
        };
        self.last_file_browser_has_scrollbar = fb_layout.visible && fb_layout.has_scrollbar;
        self.screen_height = track_h;

        // 6. Help Modal Overlay
        if self.show_help {
            render_help_modal_widget(f, &self.theme, area);
        }

        // 7. File Finder Modal Overlay
        if let Some(ref finder) = self.file_finder {
            render_finder_modal_widget(f, &self.output, finder, &self.theme, area);
        }

        // 8. Note Draft Modal Overlay
        if self.note_draft.is_some() || self.note_editor.is_some() {
            let loc = if let Some(sel) = self.compute_selection() {
                sel.loc_label(&file_path)
            } else if let Some(fr) = self.current_flat_row() {
                if let crate::types::FlatRowKind::FileHeader = fr.kind {
                    crate::core::parse::path_display(&file_path).into_owned()
                } else {
                    let coord = self
                        .row_of(fr)
                        .and_then(crate::core::notes::DiffCoord::from_row)
                        .map_or_else(String::new, crate::core::notes::DiffCoord::label);
                    format!("{}:{coord}", crate::core::parse::path_display(&file_path))
                }
            } else {
                crate::core::parse::path_display(&file_path).into_owned()
            };
            let note_area = if !self.raw_diff && has_scrollbar {
                main_area
            } else {
                area
            };
            let draft = self.note_draft.as_deref().unwrap_or("");
            render_note_modal_widget(
                f,
                &loc,
                draft,
                self.note_editor.as_mut(),
                &self.theme,
                note_area,
            );
        }
    }
}
