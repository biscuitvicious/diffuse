use crate::{app::AppState, command::TuiCommand, event::PixelY};

impl AppState {
    /// Execute a coalesced command `repeat` times, forwarding optional
    /// SGR-Pixels vertical precision for single-step mouse commands.
    pub(crate) fn execute_repeated_with_pixel_y(
        &mut self,
        cmd: TuiCommand,
        repeat: usize,
        pixel_y: Option<PixelY>,
    ) {
        if repeat == 0 {
            return;
        }
        if repeat == 1 {
            self.execute_with_pixel_y(cmd, pixel_y);
            return;
        }
        if !matches!(cmd, TuiCommand::EndMouseDrag) {
            self.scroll_pin = None;
            self.auto_scroll_on_load = None;
        }
        match cmd {
            TuiCommand::MoveUp(n) => self.execute(TuiCommand::MoveUp(n.saturating_mul(repeat))),
            TuiCommand::MoveDown(n) => self.execute(TuiCommand::MoveDown(n.saturating_mul(repeat))),
            TuiCommand::SelectUp(n) => self.execute(TuiCommand::SelectUp(n.saturating_mul(repeat))),
            TuiCommand::SelectDown(n) => {
                self.execute(TuiCommand::SelectDown(n.saturating_mul(repeat)));
            }
            TuiCommand::ScrollLeft(n) => {
                self.execute(TuiCommand::ScrollLeft(n.saturating_mul(repeat)));
            }
            TuiCommand::ScrollRight(n) => {
                self.execute(TuiCommand::ScrollRight(n.saturating_mul(repeat)));
            }
            TuiCommand::PageUp => self.page_up_n(repeat),
            TuiCommand::PageDown => self.page_down_n(repeat),
            TuiCommand::HalfPageUp => {
                let delta = (self.viewport_height / 2).max(1).saturating_mul(repeat);
                self.scroll_to_visual(self.scroll.saturating_sub(delta));
            }
            TuiCommand::HalfPageDown => {
                let delta = (self.viewport_height / 2).max(1).saturating_mul(repeat);
                self.scroll_to_visual(self.scroll.saturating_add(delta));
            }
            TuiCommand::MouseScrollUp { n, row, col } => {
                self.on_mouse_scroll_n(true, n, repeat, row, col);
            }
            TuiCommand::MouseScrollDown { n, row, col } => {
                self.on_mouse_scroll_n(false, n, repeat, row, col);
            }
            other => {
                for _ in 0..repeat {
                    self.execute(other.clone());
                }
            }
        }
    }

    /// Execute a high-level user command to mutate application state.
    pub fn execute(&mut self, cmd: TuiCommand) {
        self.execute_with_pixel_y(cmd, None);
    }

    /// Execute a high-level user command with optional SGR-Pixels vertical
    /// precision for scrollbar click and drag commands.
    pub(crate) fn execute_with_pixel_y(&mut self, cmd: TuiCommand, pixel_y: Option<PixelY>) {
        // New user input invalidates a viewport pin and any pending auto-scroll
        // on streaming load — except the trailing mouse-up of the very
        // click that created it (the terminal backend delivers Down and Up, and
        // both trigger a render).
        if !matches!(cmd, TuiCommand::EndMouseDrag) {
            self.scroll_pin = None;
            self.auto_scroll_on_load = None;
        }
        // Any manual cursor navigation cancels a pending deferred search jump
        // so an arriving async file load will not yank the cursor back.
        if matches!(
            cmd,
            TuiCommand::MoveUp(_)
                | TuiCommand::MoveDown(_)
                | TuiCommand::SelectUp(_)
                | TuiCommand::SelectDown(_)
                | TuiCommand::PageUp
                | TuiCommand::PageDown
                | TuiCommand::HalfPageUp
                | TuiCommand::HalfPageDown
                | TuiCommand::MoveToTop
                | TuiCommand::MoveToBottom
                | TuiCommand::JumpHunkPrev
                | TuiCommand::JumpHunkNext
                | TuiCommand::JumpFilePrev
                | TuiCommand::JumpFileNext
                | TuiCommand::JumpToLine(_)
                | TuiCommand::JumpOpposingSide
                | TuiCommand::MouseClick { .. }
        ) {
            self.clear_pending_search_jump();
            self.pending_file_jump = None;
        }
        if matches!(
            cmd,
            TuiCommand::Dismiss
                | TuiCommand::ToggleCollapseFile(_)
                | TuiCommand::ToggleProjectionLeft
                | TuiCommand::ToggleProjectionRight
                | TuiCommand::SetProjectionMode(_)
        ) {
            self.pending_file_jump = None;
        }
        // Shift-Up/Down creates a transient selection round: any command other
        // than continuing the Shift selection, acting on the selected range,
        // passive scrolling, or explicit dismissal/toggle clears it at once.
        if self.shift_selecting
            && !matches!(
                cmd,
                TuiCommand::SelectUp(_)
                    | TuiCommand::SelectDown(_)
                    | TuiCommand::Dismiss
                    | TuiCommand::ToggleSelection
                    | TuiCommand::ClearSelection
                    | TuiCommand::FlipSelectionSide
                    | TuiCommand::CopySelection
                    | TuiCommand::StartNoteDraft
                    | TuiCommand::CommitNoteDraft
                    | TuiCommand::CancelNoteDraft
                    | TuiCommand::DeleteNote
                    | TuiCommand::CycleNoteStatus
                    | TuiCommand::OpenEditor
                    | TuiCommand::MouseClick { shift: true, .. }
                    | TuiCommand::MouseDrag { shift: true, .. }
                    | TuiCommand::MouseExtendSelection { .. }
                    | TuiCommand::MouseExtendDrag { .. }
                    | TuiCommand::MouseScrollUp { .. }
                    | TuiCommand::MouseScrollDown { .. }
                    | TuiCommand::EndMouseDrag
                    | TuiCommand::Quit
            )
        {
            self.clear_selection();
        }
        match cmd {
            TuiCommand::Quit => self.should_quit = true,
            TuiCommand::Dismiss => {
                if !self.num_buffer.is_empty() {
                    self.num_buffer.clear();
                } else if self.file_finder.is_some() {
                    self.cancel_file_finder();
                } else if self.note_draft.is_some() || self.note_editor.is_some() {
                    self.note_draft = None;
                    self.note_editor = None;
                    self.editing_note_id = None;
                } else if self.show_help {
                    self.show_help = false;
                    self.help_scroll = 0;
                } else if self.has_any_selection() {
                    self.clear_selection();
                } else if self.search.is_some() {
                    self.cancel_search();
                } else if self.hunk_edit {
                    self.hunk_edit = false;
                }
            }
            TuiCommand::MoveUp(n) => {
                if self.is_file_browser_hovered() {
                    for _ in 0..n {
                        self.prev_file();
                    }
                } else {
                    for _ in 0..n {
                        self.move_up_wrap();
                    }
                }
            }
            TuiCommand::MouseScrollUp { n, row, col } => {
                self.on_mouse_scroll(true, n, row, col);
            }
            TuiCommand::MoveDown(n) => {
                if self.is_file_browser_hovered() {
                    for _ in 0..n {
                        self.next_file();
                    }
                } else {
                    for _ in 0..n {
                        self.move_down_wrap();
                    }
                }
            }
            TuiCommand::SelectUp(n) => self.shift_select(false, n),
            TuiCommand::SelectDown(n) => self.shift_select(true, n),
            TuiCommand::MouseScrollDown { n, row, col } => {
                self.on_mouse_scroll(false, n, row, col);
            }
            TuiCommand::PageUp => self.page_up(),
            TuiCommand::PageDown => self.page_down(),
            TuiCommand::HalfPageUp => {
                let delta = (self.viewport_height / 2).max(1);
                self.scroll_to_visual(self.scroll.saturating_sub(delta));
            }
            TuiCommand::HalfPageDown => {
                let delta = (self.viewport_height / 2).max(1);
                self.scroll_to_visual(self.scroll + delta);
            }
            TuiCommand::MoveToTop => self.move_top(),
            TuiCommand::MoveToBottom => self.move_bottom(),
            TuiCommand::ScrollLeft(n) => self.col_offset = self.col_offset.saturating_sub(n),
            TuiCommand::ScrollRight(n) => self.col_offset += n,
            TuiCommand::JumpHunkPrev => self.prev_hunk(),
            TuiCommand::JumpHunkNext => self.next_hunk(),
            TuiCommand::JumpFilePrev => self.prev_file(),
            TuiCommand::JumpFileNext => self.next_file(),
            TuiCommand::JumpToLine(line) => self.goto_line(line),
            TuiCommand::JumpOpposingSide => {
                self.goto_opposing_move();
            }
            TuiCommand::ToggleSyntax => self.syntax_on = !self.syntax_on,
            TuiCommand::ToggleWordDiff => {
                self.word_diff = !self.word_diff;
                self.refresh_search_matches();
            }
            TuiCommand::ToggleRawDiff => {
                self.toggle_raw_diff();
                self.refresh_search_matches();
            }
            TuiCommand::ToggleOldLineGutter => {
                let cw = self.effective_content_width();
                let active = self.is_old_line_gutter_active(cw);
                self.show_old_line_gutter = Some(!active);
                self.bump_content();
            }
            TuiCommand::ToggleFileBrowser => self.toggle_file_browser(),
            TuiCommand::ToggleSideBySide => {
                self.toggle_side_by_side();
                self.refresh_search_matches();
            }
            TuiCommand::ToggleProjectionLeft => {
                self.toggle_projection_left();
                self.refresh_search_matches();
            }
            TuiCommand::ToggleProjectionRight => {
                self.toggle_projection_right();
                self.refresh_search_matches();
            }
            TuiCommand::SetProjectionMode(mode) => {
                self.set_projection_mode(mode);
                self.refresh_search_matches();
            }
            TuiCommand::ToggleHelp => {
                self.show_help = !self.show_help;
                self.help_scroll = 0;
                if self.show_help {
                    self.clear_hover();
                }
            }
            TuiCommand::ToggleTheme => {
                // Resolve the opposite-mode pair from the theme's asset
                // metadata (data-driven; user themes pair by declaration).
                let next = self
                    .theme
                    .paired()
                    .unwrap_or(crate::render::DiffuseTheme::dark());
                self.set_theme(next);
            }
            TuiCommand::ToggleStaged => match crate::actions::toggle_staged_action(self) {
                Ok(()) => self.status_message = None,
                Err(e) => self.set_status_message(e, false),
            },
            TuiCommand::ToggleHunkEdit => self.hunk_edit = !self.hunk_edit,
            TuiCommand::ForceReload => {
                self.pending_force_reload = true;
            }
            TuiCommand::ExpandAllHidden => {
                self.expand_all_hidden();
                self.refresh_search_matches();
            }
            TuiCommand::ExpandCurrentHunkContext => {
                self.expand_current_hunk();
                self.refresh_search_matches();
            }
            TuiCommand::ExpandCurrentHunkAbove => {
                self.expand_current_hunk_above();
                self.refresh_search_matches();
            }
            TuiCommand::ExpandCurrentHunkBelow => {
                self.expand_current_hunk_below();
                self.refresh_search_matches();
            }
            TuiCommand::CollapseCurrentHunkAbove => {
                self.collapse_current_hunk_above();
                self.refresh_search_matches();
            }
            TuiCommand::CollapseCurrentHunkBelow => {
                self.collapse_current_hunk_below();
                self.refresh_search_matches();
            }
            TuiCommand::ResetCurrentHunkContext => {
                self.reset_current_hunk();
                self.refresh_search_matches();
            }
            TuiCommand::ResetAllContext => {
                self.reset_all_context();
                self.refresh_search_matches();
            }
            TuiCommand::StartSearch(direction) => self.start_search(direction),
            TuiCommand::SearchNext => self.search_next(),
            TuiCommand::SearchPrev => self.search_prev(),
            TuiCommand::SearchCancel => self.cancel_search(),
            TuiCommand::ToggleCollapseFile(None) => {
                if self
                    .flat
                    .get(self.row_idx)
                    .is_some_and(|fr| fr.is_file_header())
                {
                    self.toggle_current_file_collapse();
                } else if let Some((fi, hi)) = self.is_cursor_on_hunk_divider() {
                    if hi == 0 {
                        let _ = self.expand_hunk_above(fi, 0);
                    } else {
                        let _ = self.expand_hunk_below(fi, hi - 1);
                        let _ = self.expand_hunk_above(fi, hi);
                    }
                } else if let Some(fi) = self.is_cursor_on_bottom_divider() {
                    let last_hi = self.active_output().files[fi].hunks.len().saturating_sub(1);
                    let _ = self.expand_hunk_below(fi, last_hi);
                } else if self.is_cursor_on_mod_row() {
                    self.toggle_current_mod_row();
                } else {
                    self.goto_opposing_move();
                }
            }
            TuiCommand::ToggleCollapseFile(Some(fi)) => self.toggle_file_collapse(fi),
            TuiCommand::ToggleExpandAllMods => self.toggle_expand_all_mods(),
            TuiCommand::OpenFileFinder => self.open_file_finder(),
            TuiCommand::CloseFileFinder => self.cancel_file_finder(),
            TuiCommand::ConfirmFileFinder => self.confirm_file_finder(),
            TuiCommand::UpdateFileFinderQuery(q) => {
                if let Some(mut finder) = self.file_finder.take() {
                    finder.query = q;
                    finder.update_matches(&self.active_output().files);
                    self.file_finder = Some(finder);
                }
            }
            TuiCommand::OpenCommandPalette => {
                self.clear_hover();
                self.command_palette = Some(crate::palette::CommandPaletteState::new(self));
            }
            TuiCommand::CloseCommandPalette => {
                self.command_palette = None;
            }
            TuiCommand::ConfirmCommandPalette => {
                let cmd = self
                    .command_palette
                    .take()
                    .and_then(|p| p.selected_command(self));
                if let Some(cmd) = cmd {
                    self.execute(cmd);
                }
            }
            TuiCommand::UnstageFile => {
                let snap = crate::actions::snapshot_current_index(self).ok();
                match crate::actions::unstage_action(self, true) {
                    Ok(()) => {
                        if let Some(snapshot) = snap {
                            self.record_undo(crate::app::UndoEntry::GitIndex {
                                label: "unstage file",
                                snapshot,
                                new_line: None,
                                old_line: None,
                            });
                        }
                        self.set_status_message(
                            format!("unstaged file, {}", crate::app::UNDO_HINT),
                            true,
                        );
                        let _ = crate::actions::reload_diff(self);
                    }
                    Err(e) => self.set_status_message(e, false),
                }
            }
            TuiCommand::DiscardFile => {
                let snap = crate::actions::snapshot_current_worktree(self).ok();
                match crate::actions::discard_action(self, true) {
                    Ok(_) => {
                        if let Some(snapshot) = snap {
                            self.record_undo(crate::app::UndoEntry::GitWorktree {
                                label: "discard file",
                                snapshot,
                                new_line: None,
                                old_line: None,
                            });
                        }
                        self.set_status_message(
                            format!("discarded file, {}", crate::app::UNDO_HINT),
                            true,
                        );
                        let _ = crate::actions::reload_diff(self);
                    }
                    Err(e) => self.set_status_message(e, false),
                }
            }
            TuiCommand::Undo => {
                self.undo_last();
            }
            TuiCommand::ToggleSelection => {
                self.toggle_selection();
            }
            TuiCommand::ClearSelection => {
                self.clear_selection();
            }
            TuiCommand::OpenEditor => {
                if let Some(file) = self.current_file()
                    && let Some(row) = self.current_flat_row()
                    && let Some(c) = self.flat_row_coord(row)
                {
                    let range = self.compute_selection().and_then(|sel| {
                        // Editor ranges use new-side line numbers (the
                        // post-image).
                        let s = sel.start.new_line_num.or(sel.start.old_line_num)?;
                        let e = sel.end.new_line_num.or(sel.end.old_line_num)?;
                        // Only pass a range if the selection is on the new
                        // side.
                        sel.start.new_line_num?;
                        Some((s.get(), e.get()))
                    });
                    self.pending_editor = Some(crate::editor::EditorRequest {
                        file: file.path.clone(),
                        line: c,
                        range,
                    });
                }
            }
            TuiCommand::Stage => {
                let snap = crate::actions::snapshot_current_index(self).ok();
                let (new_line, old_line) = self.current_hunk_anchor();
                match crate::actions::stage_action(self, false) {
                    Ok(()) => {
                        if let Some(snapshot) = snap {
                            self.record_undo(crate::app::UndoEntry::GitIndex {
                                label: "stage hunk",
                                snapshot,
                                new_line,
                                old_line,
                            });
                        }
                        self.set_status_message(
                            format!("staged hunk, {}", crate::app::UNDO_HINT),
                            true,
                        );
                        let _ = crate::actions::reload_diff(self);
                    }
                    Err(e) => self.set_status_message(e, false),
                }
            }
            TuiCommand::Unstage => {
                let snap = crate::actions::snapshot_current_index(self).ok();
                let (new_line, old_line) = self.current_hunk_anchor();
                match crate::actions::unstage_action(self, false) {
                    Ok(()) => {
                        if let Some(snapshot) = snap {
                            self.record_undo(crate::app::UndoEntry::GitIndex {
                                label: "unstage hunk",
                                snapshot,
                                new_line,
                                old_line,
                            });
                        }
                        self.set_status_message(
                            format!("unstaged hunk, {}", crate::app::UNDO_HINT),
                            true,
                        );
                        let _ = crate::actions::reload_diff(self);
                    }
                    Err(e) => self.set_status_message(e, false),
                }
            }
            TuiCommand::Discard => {
                let snap = crate::actions::snapshot_current_worktree(self).ok();
                let (new_line, old_line) = self.current_hunk_anchor();
                match crate::actions::discard_action(self, false) {
                    Ok(_) => {
                        if let Some(snapshot) = snap {
                            self.record_undo(crate::app::UndoEntry::GitWorktree {
                                label: "discard hunk",
                                snapshot,
                                new_line,
                                old_line,
                            });
                        }
                        self.set_status_message(
                            format!("discarded hunk, {}", crate::app::UNDO_HINT),
                            true,
                        );
                        let _ = crate::actions::reload_diff(self);
                    }
                    Err(e) => self.set_status_message(e, false),
                }
            }
            TuiCommand::StartNoteDraft => self.start_note_draft(),
            TuiCommand::CommitNoteDraft => match self.commit_note_draft() {
                Ok(_) => {}
                Err(e) => self.set_status_message(e.to_string(), false),
            },
            TuiCommand::CancelNoteDraft => {
                self.note_draft = None;
                self.note_editor = None;
                self.editing_note_id = None;
            }
            TuiCommand::DeleteNote => self.delete_note(),
            TuiCommand::CycleNoteStatus => {
                let _ = self.cycle_note_status();
            }
            TuiCommand::ToggleShowResolvedNotes => self.toggle_show_resolved_notes(),
            TuiCommand::ToggleShowNoteSource => self.toggle_show_note_source(),
            TuiCommand::FlipSelectionSide => self.flip_subline_selection_side(),
            TuiCommand::CopySelection => {
                let _ = self.copy_selection_to_clipboard();
            }
            TuiCommand::MouseClick {
                row,
                col,
                shift,
                ctrl,
            } => {
                let header_offset = self.last_viewport_start;
                let vh = self.viewport_height;
                let diff_x = self.last_diff_x;
                let cw = self.last_content_width;
                let diff_bar_x = diff_x + cw;
                // The diff scrollbar owns a full-height column at the right
                // edge: any click at or past `diff_x + cw` seeks (or grabs the
                // thumb), including alongside the header and ribbon rows.
                let track_h = self.screen_height;
                let is_on_scrollbar = col >= diff_bar_x && row < track_h;
                let in_viewport = row >= header_offset && row < header_offset + vh;
                let in_file_browser = diff_x > 0 && col < diff_x && in_viewport;
                tracing::debug!(
                    row,
                    col,
                    shift,
                    diff_x,
                    cw,
                    track_h,
                    is_on_scrollbar,
                    in_file_browser,
                    in_viewport,
                    "MouseClick"
                );
                // Divider arrows stay clickable across the row's content
                // columns via the divider hit-test below.
                if is_on_scrollbar {
                    self.is_dragging_file_browser_scrollbar = false;
                    self.file_browser_scrollbar_drag_grab = None;
                    self.file_browser_scrollbar_drag_grab_exact = None;
                    self.clear_hover();
                    self.on_scrollbar_click(row, col, pixel_y);
                } else if in_file_browser {
                    self.is_dragging_scrollbar = false;
                    self.scrollbar_drag_grab = None;
                    self.scrollbar_drag_grab_exact = None;
                    let rel_row = row - header_offset;
                    if self.is_on_file_browser_scrollbar(col) {
                        self.clear_hover();
                        let rel_y_halves = self.file_browser_pixel_y_halves(pixel_y);
                        self.on_file_browser_scrollbar_click(rel_row, rel_y_halves);
                    } else if col < self.last_file_browser_width {
                        self.is_dragging_file_browser_scrollbar = false;
                        self.file_browser_scrollbar_drag_grab = None;
                        self.file_browser_scrollbar_drag_grab_exact = None;
                        self.on_file_browser_click(rel_row);
                        self.on_mouse_move(row, col);
                    }
                } else {
                    self.is_dragging_scrollbar = false;
                    self.scrollbar_drag_grab = None;
                    self.scrollbar_drag_grab_exact = None;
                    self.is_dragging_file_browser_scrollbar = false;
                    self.file_browser_scrollbar_drag_grab = None;
                    self.file_browser_scrollbar_drag_grab_exact = None;
                    if in_viewport && col >= diff_x {
                        let local_col = col - diff_x;
                        let row_in_viewport = row - header_offset;
                        let geo = self.cached_geometry(self.last_content_width);
                        let target_vis = self.viewport_row_to_visual_from_layout(
                            &geo.starts,
                            &geo.seg_counts,
                            geo.content_width,
                            row_in_viewport,
                        );
                        let starts = &geo.starts;
                        let counts = &geo.counts;
                        let nav_counts = &geo.nav_counts;
                        let seg_counts = &geo.seg_counts;

                        let cand = starts
                            .partition_point(|&s| s <= target_vis)
                            .saturating_sub(1);
                        for (i, &s) in starts.iter().enumerate().skip(cand).take(1) {
                            if target_vis >= s && target_vis < s + counts[i] {
                                let hunk_div = if !self.raw_diff {
                                    self.hunk_starts
                                        .iter()
                                        .find(|h| h.flat == i)
                                        .map(|hs| (hs.file, hs.hunk))
                                } else {
                                    None
                                };
                                let div_lines = hunk_div
                                    .map_or(0, |(fi, hi)| self.hunk_div_seg_count(fi, hi, cw));

                                // Clicking the context-expansion triangles (▼ /
                                // ▲) on a hunk divider (3-char hit area
                                // centered on each triangle) expands context in
                                // that direction and swallows the click.
                                if let Some((fi, hi)) = hunk_div
                                    && target_vis < s + div_lines
                                {
                                    let hidden_gap = self.hunk_leading_gap(fi, hi);
                                    if hidden_gap > 0
                                        && let Some(f) = self.active_output().files.get(fi)
                                        && let Some(h) = f.hunks.get(hi)
                                    {
                                        let seg_off = target_vis - s;
                                        let eff_col = seg_off * cw + local_col;
                                        let badge = crate::render::Badge {
                                            idx: hi,
                                            total: Some(f.hunks.len()),
                                        };
                                        let cols = crate::view::diff_grid::hunk_divider_arrow_cols(
                                            badge, h, hidden_gap,
                                        );
                                        let right_col = (self.is_side_by_side() && seg_off == 0)
                                            .then(|| {
                                                let content_w =
                                                    crate::view::diff_grid::hunk_divider_content_width(
                                                        badge, h, hidden_gap,
                                                    );
                                                diffuse_render::split_header_pane_widths(
                                                    cw, content_w,
                                                )
                                                .and_then(|(left_w, _)| {
                                                    local_col.checked_sub(left_w + 1)
                                                })
                                            })
                                            .flatten();
                                        let hit_arrow = |target: Option<usize>| {
                                            crate::view::diff_grid::DividerArrowCols::hit(
                                                target, eff_col,
                                            ) || right_col.is_some_and(|rc| {
                                                crate::view::diff_grid::DividerArrowCols::hit(
                                                    target, rc,
                                                )
                                            })
                                        };
                                        if hi > 0 && hit_arrow(cols.down) {
                                            self.expand_hunk_below(fi, hi - 1);
                                            break;
                                        }
                                        if hit_arrow(cols.up) {
                                            self.expand_hunk_above(fi, hi);
                                            break;
                                        }
                                    }
                                }

                                // Clicking the ▼ triangle on a bottom gap
                                // divider (3-char hit area centered on ▼)
                                // expands the last hunk downward and swallows
                                // the click.
                                if !self.raw_diff
                                    && let Some(item) = self.flat.get(i)
                                    && let crate::types::FlatRowKind::BottomGapDivider { hunk_idx } =
                                        item.kind
                                {
                                    let fi = item.file_idx;
                                    let gap = self.hunk_trailing_gap(fi);
                                    if gap > 0 {
                                        let seg_off = target_vis - s;
                                        let eff_col = seg_off * cw + local_col;
                                        let cols =
                                            crate::view::diff_grid::bottom_gap_divider_arrow_cols(
                                                gap,
                                            );
                                        let right_col = (self.is_side_by_side() && seg_off == 0)
                                            .then(|| {
                                                let content_w =
                                                    crate::view::diff_grid::bottom_gap_divider_content_width(
                                                        gap,
                                                    );
                                                diffuse_render::split_header_pane_widths(
                                                    cw, content_w,
                                                )
                                                .and_then(|(left_w, _)| {
                                                    local_col.checked_sub(left_w + 1)
                                                })
                                            })
                                            .flatten();
                                        if crate::view::diff_grid::DividerArrowCols::hit(
                                            cols.down, eff_col,
                                        ) || right_col.is_some_and(|rc| {
                                            crate::view::diff_grid::DividerArrowCols::hit(
                                                cols.down, rc,
                                            )
                                        }) {
                                            self.expand_hunk_below(fi, hunk_idx);
                                            break;
                                        }
                                    }
                                }

                                // Clicking the context expansion arrow in the
                                // gutter (columns 0..=1, or the mirrored right-
                                // pane gutter immediately after the center
                                // divider in split mode) expands context and
                                // swallows the click.
                                if target_vis >= s + div_lines {
                                    let r_vis = target_vis - s - div_lines;
                                    let item_info = self
                                        .flat
                                        .get(i)
                                        .filter(|item| item.is_diff_row())
                                        .and_then(|item| {
                                            item.hunk_idx().map(|hi| (item.file_idx, hi))
                                        });
                                    let hit_expand_gutter = local_col <= 1
                                        || (self.is_side_by_side() && {
                                            let (left_w, right_w) =
                                                diffuse_render::split_pane_widths(cw);
                                            let right_start = left_w + 1;
                                            right_w > 0
                                                && local_col >= right_start
                                                && local_col <= right_start + 1
                                        });
                                    if let Some((fi, hi)) = item_info
                                        && r_vis < seg_counts[i]
                                        && hit_expand_gutter
                                    {
                                        let s_idx = r_vis;
                                        if let Some(icon) =
                                            self.hunk_expand_icon_for_segment(i, s_idx, seg_counts)
                                        {
                                            if icon.expands_below() {
                                                self.expand_hunk_below(fi, hi);
                                            }
                                            if icon.expands_above() {
                                                self.expand_hunk_above(fi, hi);
                                            }
                                            break;
                                        }
                                    }
                                }

                                // Clicking the moved-line `≈-` / `≈+` gutter
                                // badge on segment 0 jumps to the opposing
                                // moved line and swallows the click.
                                if !shift
                                    && !ctrl
                                    && target_vis == s + div_lines
                                    && let Some(mov_col) = self.mov_glyph_col(i, cw)
                                    && (local_col == mov_col || local_col == mov_col + 1)
                                    && let Some(target_idx) = self.opposing_move_row_idx(i)
                                {
                                    self.clear_selection();
                                    self.jump_to_row_centered(target_idx);
                                    self.sel_pivot = Some(self.row_idx);
                                    break;
                                }

                                // Clicking the collapse/expand triangle on a
                                // file header toggles the file immediately;
                                // double-clicking anywhere else on the header
                                // banner toggles it while a single click only
                                // selects the row.
                                if let Some(item) = self.flat.get(i)
                                    && item.is_file_header()
                                    && target_vis < s + seg_counts[i]
                                {
                                    let is_binary = self
                                        .active_output()
                                        .files
                                        .get(item.file_idx)
                                        .is_some_and(|f| f.is_binary);
                                    if !is_binary {
                                        let seg_off = target_vis - s;
                                        let eff_col = seg_off * cw + local_col;
                                        let c = crate::view::diff_grid::FILE_HEADER_INDICATOR_COL;
                                        let in_caret =
                                            |x: usize| x >= c.saturating_sub(1) && x <= c + 1;
                                        let right_col = (self.is_side_by_side() && seg_off == 0)
                                            .then(|| {
                                                let f = self.active_output().files.get(item.file_idx)?;
                                                let is_collapsed = self
                                                    .collapsed_files
                                                    .contains(&item.file_idx);
                                                if is_collapsed {
                                                    return None;
                                                }
                                                let txt =
                                                    crate::view::diff_grid::file_header_text_with_prefix(
                                                        f,
                                                        self.file_badge(item.file_idx),
                                                        is_collapsed,
                                                        geo.common_prefix.as_deref(),
                                                    );
                                                let header_w =
                                                    diffuse_render::width::display_width(&txt);
                                                let (left_w, _) =
                                                    diffuse_render::split_header_pane_widths(
                                                        cw, header_w,
                                                    )?;
                                                local_col.checked_sub(left_w + 1)
                                            })
                                            .flatten();
                                        let hit_indicator =
                                            in_caret(eff_col) || right_col.is_some_and(in_caret);
                                        if hit_indicator {
                                            let fi = item.file_idx;
                                            self.clicks.clear();
                                            self.execute(TuiCommand::ToggleCollapseFile(Some(fi)));
                                            break;
                                        }
                                        if !shift {
                                            if self.row_idx != i {
                                                self.clicks.clear();
                                            }
                                            if self.clicks.record_double(
                                                row,
                                                col,
                                                std::time::Instant::now(),
                                            ) {
                                                let fi = item.file_idx;
                                                self.execute(TuiCommand::ToggleCollapseFile(Some(
                                                    fi,
                                                )));
                                                break;
                                            }
                                        }
                                    }
                                }

                                if shift && self.extend_selection_to(row, col, false) {
                                    break;
                                }
                                if self.on_diff_code_click_at(
                                    row,
                                    col,
                                    shift,
                                    ctrl,
                                    std::time::Instant::now(),
                                ) {
                                    break;
                                }

                                let prev_row = self.row_idx;
                                self.row_idx = i;
                                self.vis_line =
                                    (target_vis - s).min(nav_counts[i].saturating_sub(1));

                                if shift {
                                    let pivot = self.sel_pivot.unwrap_or(prev_row);
                                    self.anchor = Some(pivot);
                                    self.confirmed_sel = self.compute_selection();
                                    self.anchor = None;
                                    self.shift_selecting = false;
                                } else {
                                    self.clear_selection();
                                    self.sel_pivot = Some(i);
                                }
                                break;
                            }
                        }
                        self.on_mouse_move(row, col);
                    } else {
                        self.clear_hover();
                    }
                }
            }
            TuiCommand::MouseExtendSelection { row, col } => {
                self.clear_hover();
                self.is_dragging_scrollbar = false;
                self.scrollbar_drag_grab = None;
                self.scrollbar_drag_grab_exact = None;
                self.is_dragging_file_browser_scrollbar = false;
                self.file_browser_scrollbar_drag_grab = None;
                self.file_browser_scrollbar_drag_grab_exact = None;
                let header_offset = self.last_viewport_start;
                let vh = self.viewport_height;
                let diff_x = self.last_diff_x;
                let cw = self.last_content_width;
                if row >= header_offset
                    && row < header_offset + vh
                    && col >= diff_x
                    && col < diff_x + cw
                    && !self.extend_selection_to(row, col, false)
                    && (self.sel_pivot.is_some()
                        || self.confirmed_sel.is_some()
                        || self.anchor.is_some())
                {
                    let prev_row = self.row_idx;
                    let row_in_viewport = row - header_offset;
                    let geo = self.cached_geometry(cw);
                    let target_vis = self.viewport_row_to_visual_from_layout(
                        &geo.starts,
                        &geo.seg_counts,
                        geo.content_width,
                        row_in_viewport,
                    );
                    let i = geo
                        .starts
                        .partition_point(|&s| s <= target_vis)
                        .saturating_sub(1);
                    if let (Some(&s), Some(&c)) = (geo.starts.get(i), geo.counts.get(i))
                        && target_vis >= s
                        && target_vis < s + c
                    {
                        self.row_idx = i;
                        self.vis_line = (target_vis - s).min(geo.nav_counts[i].saturating_sub(1));
                        let pivot = self.sel_pivot.unwrap_or(prev_row);
                        self.anchor = Some(pivot);
                        self.confirmed_sel = self.compute_selection();
                        self.anchor = None;
                        self.shift_selecting = false;
                        let _ = self.copy_selection_to_clipboard();
                    }
                }
            }
            TuiCommand::MouseExtendDrag { row, col } => {
                self.clear_hover();
                let header_offset = self.last_viewport_start;
                let vh = self.viewport_height;
                let diff_x = self.last_diff_x;
                let cw = self.last_content_width;
                if !self.on_extend_drag(row, col)
                    && row >= header_offset
                    && row < header_offset + vh
                    && col >= diff_x
                    && col < diff_x + cw
                    && (self.sel_pivot.is_some()
                        || self.confirmed_sel.is_some()
                        || self.anchor.is_some())
                {
                    let prev_row = self.row_idx;
                    if self.anchor.is_none() {
                        let pivot = self.sel_pivot.unwrap_or(prev_row);
                        self.anchor = Some(pivot);
                        self.sel_pivot = Some(pivot);
                        self.confirmed_sel = None;
                        self.shift_selecting = false;
                    }
                    let row_in_viewport = row.saturating_sub(header_offset);
                    let geo = self.cached_geometry(cw);
                    let target_vis = self.viewport_row_to_visual_from_layout(
                        &geo.starts,
                        &geo.seg_counts,
                        geo.content_width,
                        row_in_viewport,
                    );
                    let i = geo
                        .starts
                        .partition_point(|&s| s <= target_vis)
                        .saturating_sub(1);
                    if let (Some(&s), Some(&c)) = (geo.starts.get(i), geo.counts.get(i))
                        && target_vis >= s
                        && target_vis < s + c
                    {
                        self.row_idx = i;
                        self.vis_line = 0;
                    }
                }
            }
            TuiCommand::MouseDrag { row, col, shift } => {
                self.clear_hover();
                let header_offset = self.last_viewport_start;
                let vh = self.viewport_height;
                let diff_x = self.last_diff_x;
                tracing::debug!(
                    row,
                    col,
                    shift,
                    is_dragging_scrollbar = self.is_dragging_scrollbar,
                    is_dragging_file_browser_scrollbar = self.is_dragging_file_browser_scrollbar,
                    "MouseDrag"
                );
                if self.is_dragging_file_browser_scrollbar {
                    let rel_y_halves = self.file_browser_pixel_y_halves(pixel_y);
                    self.on_file_browser_scrollbar_drag(
                        row.saturating_sub(header_offset),
                        rel_y_halves,
                    );
                } else if self.is_dragging_scrollbar {
                    self.on_scrollbar_drag(row, pixel_y);
                } else if shift && self.on_extend_drag(row, col) {
                    // Extended active subline selection via Shift+Drag.
                } else if !shift && self.on_subline_drag(row, col) {
                    // Handled as character/word/line subline drag.
                } else if row >= header_offset
                    && row < header_offset + vh
                    && col >= diff_x
                    && col < diff_x + self.last_content_width
                {
                    let prev_row = self.row_idx;
                    if self.anchor.is_none() {
                        let pivot = if shift {
                            self.sel_pivot.unwrap_or(prev_row)
                        } else {
                            prev_row
                        };
                        self.anchor = Some(pivot);
                        self.sel_pivot = Some(pivot);
                        self.confirmed_sel = None;
                        self.shift_selecting = false;
                    }
                    let row_in_viewport = row.saturating_sub(header_offset);
                    let geo = self.cached_geometry(self.last_content_width);
                    let target_vis = self.viewport_row_to_visual_from_layout(
                        &geo.starts,
                        &geo.seg_counts,
                        geo.content_width,
                        row_in_viewport,
                    );
                    let i = geo
                        .starts
                        .partition_point(|&s| s <= target_vis)
                        .saturating_sub(1);
                    if let (Some(&s), Some(&c)) = (geo.starts.get(i), geo.counts.get(i))
                        && target_vis >= s
                        && target_vis < s + c
                    {
                        self.row_idx = i;
                        self.vis_line = 0;
                    }
                }
            }
            TuiCommand::EndMouseDrag => self.on_mouse_drag_end(),
        }
    }

    /// Capture cursor and collapse state, apply `mutate`, and rebuild derived
    /// layout state for the resulting active output.
    fn with_output_switch(&mut self, mutate: impl FnOnce(&mut Self)) {
        let snapshot = self.capture_cursor_snapshot();
        let prev_collapsed = self.collapsed_paths();
        let prev_visible: std::collections::HashSet<std::path::PathBuf> = self
            .active_output()
            .files
            .iter()
            .map(|f| f.path.clone())
            .collect();
        mutate(self);
        self.rebuild_for_active_output_switch(&prev_collapsed, &prev_visible, &snapshot);
    }

    /// Toggle between split (side-by-side) and unified diff display modes.
    ///
    /// Preserves the active cursor coordinate and screen Y position. In split
    /// mode, modification row expansion is disabled (each modification is
    /// displayed on a single row with pre- and post-image panes side-by-side).
    /// When switching back to unified mode, any expanded modification rows
    /// previously active are restored.
    pub fn toggle_side_by_side(&mut self) {
        if self.raw_diff {
            return;
        }
        self.with_output_switch(|this| {
            this.side_by_side = !this.side_by_side;
            this.explicit_side_by_side = Some(this.side_by_side);
            if this.side_by_side {
                this.projection_mode = crate::types::ProjectionMode::Unified;
            }
        });
    }

    pub fn toggle_projection_left(&mut self) {
        if self.effective_projection_mode() == crate::types::ProjectionMode::Left {
            self.exit_projection_mode();
        } else {
            self.set_projection_mode(crate::types::ProjectionMode::Left);
        }
    }

    pub fn toggle_projection_right(&mut self) {
        if self.effective_projection_mode() == crate::types::ProjectionMode::Right {
            self.exit_projection_mode();
        } else {
            self.set_projection_mode(crate::types::ProjectionMode::Right);
        }
    }

    /// Exit a `Left`/`Right` projection back to the session's default layout:
    /// the user's explicit side-by-side choice when set, otherwise the
    /// width-based auto-split default.
    fn exit_projection_mode(&mut self) {
        self.with_output_switch(|this| {
            this.projection_mode = crate::types::ProjectionMode::Unified;
            this.raw_diff = false;
            this.side_by_side = this
                .explicit_side_by_side
                .unwrap_or_else(|| this.is_wide_enough_for_side_by_side(this.terminal_width));
        });
    }

    pub fn set_projection_mode(&mut self, mode: crate::types::ProjectionMode) {
        self.with_output_switch(|this| {
            // Temporarily leave side-by-side and raw modes while projecting,
            // but preserve `explicit_side_by_side` so toggling out returns to
            // the session's default (auto or explicitly selected) layout.
            this.side_by_side = false;
            this.raw_diff = false;
            this.projection_mode = mode;
        });
    }

    /// Adapt side-by-side mode to the given terminal `width` if mode is not
    /// explicitly specified and no projection or raw view is active.
    pub fn adapt_side_by_side_to_width(&mut self, width: usize) {
        if self.explicit_side_by_side.is_none()
            && self.projection_mode == crate::types::ProjectionMode::Unified
            && !self.raw_diff
        {
            let should_split = self.is_wide_enough_for_side_by_side(width);
            if self.side_by_side != should_split {
                self.with_output_switch(|this| {
                    this.side_by_side = should_split;
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        app::{AppState, temp_notes_path, tests::sample_output},
        command::TuiCommand,
    };

    #[test]
    fn test_app_toggle_theme_command() {
        let mut state = AppState::new(
            sample_output(),
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        assert_eq!(state.theme, crate::render::DiffuseTheme::dark());

        state.execute(TuiCommand::ToggleTheme);
        assert_eq!(state.theme, crate::render::DiffuseTheme::light());

        state.execute(TuiCommand::ToggleTheme);
        assert_eq!(state.theme, crate::render::DiffuseTheme::dark());
    }
}
