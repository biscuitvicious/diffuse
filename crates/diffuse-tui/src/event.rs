//! TUI Event Handling & Input Processing.

mod types;

pub use types::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers, MouseButton, MouseEvent,
    MouseEventKind, PixelY,
};

use super::{
    app::AppState,
    command::{CoalescePolicy, TuiCommand},
};

/// A pending normal-mode command accumulated from consecutive coalescable
/// events in a single drained input batch.
struct CoalescedCommand {
    cmd: TuiCommand,
    repeat: usize,
    pixel_y: Option<PixelY>,
}

impl CoalescedCommand {
    fn new(cmd: TuiCommand, pixel_y: Option<PixelY>) -> Self {
        Self {
            cmd,
            repeat: 1,
            pixel_y,
        }
    }
}

/// Scroll zone targeted by a mouse wheel event so consecutive wheel events
/// only coalesce when they remain inside the same pane/scrollbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScrollZone {
    DiffViewport,
    DiffScrollbar,
    FileBrowserContent,
    FileBrowserScrollbar,
}

fn scroll_zone_at(state: &AppState, row: usize, col: usize) -> ScrollZone {
    let diff_x = state.last_diff_x;
    let header_offset = state.last_viewport_start;
    let vh = state.viewport_height;
    if diff_x > 0 && col < diff_x && row >= header_offset && row < header_offset + vh {
        if state.is_on_file_browser_scrollbar(col) {
            return ScrollZone::FileBrowserScrollbar;
        }
        return ScrollZone::FileBrowserContent;
    }
    let cw = state.last_content_width;
    let track_h = state.screen_height;
    if !state.raw_diff && vh > 2 && col >= diff_x + cw.saturating_sub(1) && row < track_h {
        ScrollZone::DiffScrollbar
    } else {
        ScrollZone::DiffViewport
    }
}

/// Effective coalescing policy for `cmd` given the current cursor context.
fn effective_coalesce_policy(state: &AppState, cmd: &TuiCommand) -> CoalescePolicy {
    // Pressing Enter on a hunk or bottom divider expands hidden context lines
    // rather than toggling collapse, so two consecutive presses must both run.
    if matches!(cmd, TuiCommand::ToggleCollapseFile(None))
        && (state.is_cursor_on_hunk_divider().is_some()
            || state.is_cursor_on_bottom_divider().is_some())
    {
        return CoalescePolicy::Never;
    }
    cmd.coalesce_policy()
}

/// Result of attempting to merge `next` into `pending`.
enum MergeOutcome {
    /// `next` was absorbed into `pending` (or cancelled it to `None`).
    Merged,
    /// `next` could not merge with `pending`; caller must flush `pending` and
    /// handle `next` fresh.
    Incompatible(TuiCommand),
}

fn try_merge_coalesced(
    pending: &mut Option<CoalescedCommand>,
    next: TuiCommand,
    next_pixel_y: Option<PixelY>,
    policy: CoalescePolicy,
    state: &AppState,
) -> MergeOutcome {
    let Some(cur) = pending.as_mut() else {
        *pending = Some(CoalescedCommand::new(next, next_pixel_y));
        return MergeOutcome::Merged;
    };

    match policy {
        CoalescePolicy::Never => MergeOutcome::Incompatible(next),
        CoalescePolicy::ReplaceLast => {
            if std::mem::discriminant(&cur.cmd) == std::mem::discriminant(&next) {
                cur.cmd = next;
                cur.repeat = 1;
                cur.pixel_y = next_pixel_y;
                MergeOutcome::Merged
            } else {
                MergeOutcome::Incompatible(next)
            }
        }
        CoalescePolicy::Toggle => {
            if cur.cmd == next {
                *pending = None;
                MergeOutcome::Merged
            } else {
                MergeOutcome::Incompatible(next)
            }
        }
        CoalescePolicy::Additive => match (&mut cur.cmd, next) {
            (TuiCommand::MoveDown(a), TuiCommand::MoveDown(b)) => {
                *a = a.saturating_add(b);
                MergeOutcome::Merged
            }
            (TuiCommand::MoveUp(a), TuiCommand::MoveUp(b)) => {
                *a = a.saturating_add(b);
                MergeOutcome::Merged
            }
            (TuiCommand::SelectDown(a), TuiCommand::SelectDown(b)) => {
                *a = a.saturating_add(b);
                MergeOutcome::Merged
            }
            (TuiCommand::SelectUp(a), TuiCommand::SelectUp(b)) => {
                *a = a.saturating_add(b);
                MergeOutcome::Merged
            }
            (TuiCommand::MoveDown(a), TuiCommand::MoveUp(b)) => {
                let total_a = a.saturating_mul(cur.repeat);
                cur.repeat = 1;
                if total_a > b {
                    *a = total_a - b;
                } else if b > total_a {
                    cur.cmd = TuiCommand::MoveUp(b - total_a);
                } else {
                    *pending = None;
                }
                MergeOutcome::Merged
            }
            (TuiCommand::MoveUp(a), TuiCommand::MoveDown(b)) => {
                let total_a = a.saturating_mul(cur.repeat);
                cur.repeat = 1;
                if total_a > b {
                    *a = total_a - b;
                } else if b > total_a {
                    cur.cmd = TuiCommand::MoveDown(b - total_a);
                } else {
                    *pending = None;
                }
                MergeOutcome::Merged
            }
            (TuiCommand::ScrollLeft(a), TuiCommand::ScrollLeft(b)) => {
                *a = a.saturating_add(b);
                MergeOutcome::Merged
            }
            (TuiCommand::ScrollRight(a), TuiCommand::ScrollRight(b)) => {
                *a = a.saturating_add(b);
                MergeOutcome::Merged
            }
            (TuiCommand::ScrollLeft(a), TuiCommand::ScrollRight(b)) => {
                let total_a = a.saturating_mul(cur.repeat);
                cur.repeat = 1;
                if total_a > b {
                    *a = total_a - b;
                } else if b > total_a {
                    cur.cmd = TuiCommand::ScrollRight(b - total_a);
                } else {
                    *pending = None;
                }
                MergeOutcome::Merged
            }
            (TuiCommand::ScrollRight(a), TuiCommand::ScrollLeft(b)) => {
                let total_a = a.saturating_mul(cur.repeat);
                cur.repeat = 1;
                if total_a > b {
                    *a = total_a - b;
                } else if b > total_a {
                    cur.cmd = TuiCommand::ScrollLeft(b - total_a);
                } else {
                    *pending = None;
                }
                MergeOutcome::Merged
            }
            (
                TuiCommand::MouseScrollUp {
                    n: n1,
                    row: r1,
                    col: c1,
                },
                TuiCommand::MouseScrollUp {
                    n: n2,
                    row: r2,
                    col: c2,
                },
            ) if *n1 == n2 && scroll_zone_at(state, *r1, *c1) == scroll_zone_at(state, r2, c2) => {
                *r1 = r2;
                *c1 = c2;
                cur.repeat = cur.repeat.saturating_add(1);
                MergeOutcome::Merged
            }
            (
                TuiCommand::MouseScrollDown {
                    n: n1,
                    row: r1,
                    col: c1,
                },
                TuiCommand::MouseScrollDown {
                    n: n2,
                    row: r2,
                    col: c2,
                },
            ) if *n1 == n2 && scroll_zone_at(state, *r1, *c1) == scroll_zone_at(state, r2, c2) => {
                *r1 = r2;
                *c1 = c2;
                cur.repeat = cur.repeat.saturating_add(1);
                MergeOutcome::Merged
            }
            (TuiCommand::PageUp, TuiCommand::PageUp)
            | (TuiCommand::PageDown, TuiCommand::PageDown)
            | (TuiCommand::HalfPageUp, TuiCommand::HalfPageUp)
            | (TuiCommand::HalfPageDown, TuiCommand::HalfPageDown)
            | (TuiCommand::JumpHunkPrev, TuiCommand::JumpHunkPrev)
            | (TuiCommand::JumpHunkNext, TuiCommand::JumpHunkNext)
            | (TuiCommand::JumpFilePrev, TuiCommand::JumpFilePrev)
            | (TuiCommand::JumpFileNext, TuiCommand::JumpFileNext)
            | (TuiCommand::SearchNext, TuiCommand::SearchNext)
            | (TuiCommand::SearchPrev, TuiCommand::SearchPrev) => {
                cur.repeat = cur.repeat.saturating_add(1);
                MergeOutcome::Merged
            }
            (_, other) => MergeOutcome::Incompatible(other),
        },
    }
}

/// Dispatch a drained batch of terminal events, coalescing consecutive
/// coalescable normal-mode commands according to
/// [`TuiCommand::coalesce_policy`] while passing every modal, stateful, or
/// non-coalescable event through verbatim in exact arrival order.
///
/// Returns `true` if at least one actionable event was processed, or `false` if
/// the entire batch consisted solely of ignored no-op events (such as unbound
/// `MouseEventKind::Moved` hover traffic), allowing the caller to skip a
/// redundant repaint.
pub(crate) fn dispatch_event_batch(state: &mut AppState, events: Vec<Event>) -> bool {
    let mut pending: Option<CoalescedCommand> = None;
    let mut handled_any = false;

    for ev in events {
        let mouse_parts = ev.mouse_parts();
        if state.is_in_modal()
            && let Some((mouse, _)) = mouse_parts
        {
            if let Some(p) = pending.take() {
                state.execute_repeated_with_pixel_y(p.cmd, p.repeat, p.pixel_y);
            }
            if handle_modal_mouse_event(state, mouse) {
                handled_any = true;
            }
            continue;
        }
        if let Some((
            MouseEvent {
                kind: MouseEventKind::Moved,
                column,
                row,
                ..
            },
            _,
        )) = mouse_parts
        {
            let col = (column as i16).max(0) as usize;
            let row = (row as i16).max(0) as usize;
            if let Some(p) = pending.take() {
                state.execute_repeated_with_pixel_y(p.cmd, p.repeat, p.pixel_y);
            }
            if state.on_mouse_move(row, col) {
                handled_any = true;
            }
            continue;
        }
        if let Some((
            MouseEvent {
                kind: MouseEventKind::Up(_),
                ..
            },
            _,
        )) = mouse_parts
        {
            if let Some(p) = pending.take() {
                state.execute_repeated_with_pixel_y(p.cmd, p.repeat, p.pixel_y);
            }
            if state.has_active_mouse_drag() {
                state.execute(TuiCommand::EndMouseDrag);
                handled_any = true;
            } else {
                state.pending_subline_anchor = None;
            }
            continue;
        }
        if let Some((mouse, _)) = mouse_parts
            && resolve_mouse_command(state, mouse).is_none()
        {
            continue;
        }
        handled_any = true;

        if matches!(ev, Event::Resize(_, _)) {
            state.clear_hover();
        }

        if state.is_in_modal() {
            if let Some(p) = pending.take() {
                state.execute_repeated_with_pixel_y(p.cmd, p.repeat, p.pixel_y);
            }
            handle_event(state, ev);
            continue;
        }

        let Some(cmd) = resolve_normal_event(state, &ev) else {
            if let Some(p) = pending.take() {
                state.execute_repeated_with_pixel_y(p.cmd, p.repeat, p.pixel_y);
            }
            handle_event(state, ev);
            continue;
        };

        let next_pixel_y = mouse_parts.and_then(|(_, py)| py);
        let policy = effective_coalesce_policy(state, &cmd);
        match try_merge_coalesced(&mut pending, cmd, next_pixel_y, policy, state) {
            MergeOutcome::Merged => {}
            MergeOutcome::Incompatible(next_cmd) => {
                if let Some(p) = pending.take() {
                    state.execute_repeated_with_pixel_y(p.cmd, p.repeat, p.pixel_y);
                }
                if state.is_in_modal() {
                    handle_event(state, ev);
                } else {
                    let next_policy = effective_coalesce_policy(state, &next_cmd);
                    if next_policy == CoalescePolicy::Never {
                        state.execute_with_pixel_y(next_cmd, next_pixel_y);
                    } else {
                        pending = Some(CoalescedCommand::new(next_cmd, next_pixel_y));
                    }
                }
            }
        }
    }

    if let Some(p) = pending {
        state.execute_repeated_with_pixel_y(p.cmd, p.repeat, p.pixel_y);
    }
    handled_any
}

fn resolve_normal_event(state: &AppState, event: &Event) -> Option<TuiCommand> {
    if state.is_in_modal() {
        return None;
    }
    match event {
        Event::Key(key) => resolve_normal_key_command(state, *key),
        Event::Mouse(mouse) | Event::MousePixel(mouse, _) => resolve_mouse_command(state, *mouse),
        _ => None,
    }
}

/// Append `event` to a drained input batch, coalescing consecutive idempotent
/// absolute-position events (`MouseEventKind::Drag` for the same button,
/// `MouseEventKind::Moved`, and `Event::Resize`) so rapid bursts jump straight
/// to the latest coordinate without replaying stale intermediate positions.
///
/// Relative events (scroll ticks, keypresses, clicks, releases) are never
/// dropped.
pub(crate) fn push_coalesced_event(batch: &mut Vec<Event>, event: Event) {
    let replaces_prev = match (
        batch.last().and_then(Event::mouse_parts),
        event.mouse_parts(),
    ) {
        (
            Some((
                MouseEvent {
                    kind: MouseEventKind::Drag(prev_btn),
                    ..
                },
                _,
            )),
            Some((
                MouseEvent {
                    kind: MouseEventKind::Drag(cur_btn),
                    ..
                },
                _,
            )),
        ) => prev_btn == cur_btn,
        (
            Some((
                MouseEvent {
                    kind: MouseEventKind::Moved,
                    ..
                },
                _,
            )),
            Some((
                MouseEvent {
                    kind: MouseEventKind::Moved,
                    ..
                },
                _,
            )),
        ) => true,
        _ => matches!(
            (batch.last(), &event),
            (Some(Event::Resize(_, _)), Event::Resize(_, _))
        ),
    };
    if replaces_prev {
        if let Some(last) = batch.last_mut() {
            *last = event;
        }
    } else {
        batch.push(event);
    }
}

/// Handle incoming terminal events.
pub fn handle_event(state: &mut AppState, event: Event) {
    match event {
        Event::Key(key) => handle_key_event(state, key),
        Event::Mouse(mouse) => handle_mouse_event(state, mouse, None),
        Event::MousePixel(mouse, pixel_y) => handle_mouse_event(state, mouse, Some(pixel_y)),
        Event::Paste(text) => handle_paste_event(state, &text),
        Event::Resize(width, height) => {
            state.clear_hover();
            state.screen_height = height as usize;
            state.terminal_width = width as usize;
            state.adapt_side_by_side_to_width(width as usize);
        }
        _ => {}
    }
}

fn handle_paste_event(state: &mut AppState, text: &str) {
    if state.is_search_prompt_active() {
        state.handle_search_prompt_paste(text);
        return;
    }
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    if state.note_editor.is_none()
        && let Some(ref draft) = state.note_draft
    {
        let mut ed = crate::editor::Editor::new(draft)
            .with_highlighter(crate::editor::markdown_highlighter(state.theme));
        let r = ed.lines().len().saturating_sub(1);
        let c = ed.lines()[r].chars().count();
        ed.set_cursor(r, c);
        state.note_editor = Some(ed);
    }
    if let Some(ref mut editor) = state.note_editor {
        editor.insert_str(&normalized);
        state.note_draft = Some(editor.text());
    } else if let Some(mut finder) = state.file_finder.take() {
        finder.query.push_str(&normalized);
        finder.update_matches(&state.active_output().files);
        state.file_finder = Some(finder);
    } else if let Some(mut palette) = state.command_palette.take() {
        let sanitized: String = normalized
            .chars()
            .filter(|&c| c != '\r' && c != '\n')
            .collect();
        if !sanitized.is_empty() {
            palette.editor.insert_str(&sanitized);
            palette.update_matches(state);
        }
        state.command_palette = Some(palette);
    }
}

#[tracing::instrument(level = "trace", skip(state), fields(code = ?key.code, modifiers = ?key.modifiers))]
pub(crate) fn handle_key_event(state: &mut AppState, key: KeyEvent) {
    // Help Modal Mode: scrolls vertically, `q`/`Ctrl+c` quits the app,
    // `Esc`/`F1`/`h`/`Enter` closes help, and all other keys are swallowed.
    if state.show_help {
        let page = state.help_inner_h.max(1);
        let half_page = (page / 2).max(1);
        match (key.modifiers, key.code) {
            (KeyModifiers::NONE, KeyCode::Char('q'))
            | (KeyModifiers::CONTROL, KeyCode::Char('c')) => {
                state.execute(TuiCommand::Quit);
            }
            (_, KeyCode::Esc)
            | (_, KeyCode::F(1))
            | (KeyModifiers::NONE, KeyCode::Char('h'))
            | (KeyModifiers::NONE, KeyCode::Enter) => {
                state.show_help = false;
                state.help_scroll = 0;
            }
            (_, KeyCode::Down) | (KeyModifiers::NONE, KeyCode::Char('j')) => {
                state.help_scroll = state
                    .help_scroll
                    .saturating_add(1)
                    .min(state.help_max_scroll);
            }
            (_, KeyCode::Up) | (KeyModifiers::NONE, KeyCode::Char('k')) => {
                state.help_scroll = state.help_scroll.saturating_sub(1);
            }
            (KeyModifiers::NONE, KeyCode::Char(' '))
            | (_, KeyCode::PageDown)
            | (KeyModifiers::CONTROL, KeyCode::Char('f')) => {
                state.help_scroll = state
                    .help_scroll
                    .saturating_add(page)
                    .min(state.help_max_scroll);
            }
            (_, KeyCode::PageUp) | (KeyModifiers::CONTROL, KeyCode::Char('b')) => {
                state.help_scroll = state.help_scroll.saturating_sub(page);
            }
            (KeyModifiers::CONTROL, KeyCode::Char('d')) => {
                state.help_scroll = state
                    .help_scroll
                    .saturating_add(half_page)
                    .min(state.help_max_scroll);
            }
            (KeyModifiers::CONTROL, KeyCode::Char('u')) => {
                state.help_scroll = state.help_scroll.saturating_sub(half_page);
            }
            (_, KeyCode::Home) | (KeyModifiers::NONE, KeyCode::Char('g')) => {
                state.help_scroll = 0;
            }
            (_, KeyCode::End) | (KeyModifiers::SHIFT, KeyCode::Char('G')) => {
                state.help_scroll = state.help_max_scroll;
            }
            _ => {}
        }
        return;
    }

    // Modal Search Prompt Mode (2nd status bar; owns all keystrokes)
    if state.is_search_prompt_active() {
        state.handle_search_prompt_key(key);
        return;
    }

    // File Finder Dialog Mode
    if state.file_finder.is_some() {
        match (key.modifiers, key.code) {
            (_, KeyCode::Esc) => {
                state.execute(TuiCommand::CloseFileFinder);
            }
            (_, KeyCode::Enter) => {
                state.execute(TuiCommand::ConfirmFileFinder);
            }
            (_, KeyCode::Up)
            | (KeyModifiers::CONTROL, KeyCode::Char('p'))
            | (KeyModifiers::SHIFT, KeyCode::BackTab)
            | (KeyModifiers::NONE, KeyCode::BackTab) => {
                if let Some(finder) = &mut state.file_finder {
                    finder.move_up();
                }
            }
            (_, KeyCode::Down)
            | (KeyModifiers::CONTROL, KeyCode::Char('n'))
            | (KeyModifiers::NONE, KeyCode::Tab) => {
                if let Some(finder) = &mut state.file_finder {
                    finder.move_down();
                }
            }
            (_, KeyCode::PageUp) | (KeyModifiers::CONTROL, KeyCode::Char('u')) => {
                if let Some(finder) = &mut state.file_finder {
                    let step = if finder.hit_map.max_visible > 0 {
                        finder.hit_map.max_visible
                    } else {
                        4
                    };
                    finder.page_up(step);
                }
            }
            (_, KeyCode::PageDown) | (KeyModifiers::CONTROL, KeyCode::Char('d')) => {
                if let Some(finder) = &mut state.file_finder {
                    let step = if finder.hit_map.max_visible > 0 {
                        finder.hit_map.max_visible
                    } else {
                        4
                    };
                    finder.page_down(step);
                }
            }
            (_, KeyCode::Home) => {
                if let Some(finder) = &mut state.file_finder {
                    finder.move_home();
                }
            }
            (_, KeyCode::End) => {
                if let Some(finder) = &mut state.file_finder {
                    finder.move_end();
                }
            }
            (_, KeyCode::Backspace) => {
                let files = state.active_output().files.clone();
                if let Some(finder) = &mut state.file_finder {
                    finder.query.pop();
                    finder.update_matches(&files);
                }
            }
            (KeyModifiers::NONE, KeyCode::Char(c)) | (KeyModifiers::SHIFT, KeyCode::Char(c)) => {
                let files = state.active_output().files.clone();
                if let Some(finder) = &mut state.file_finder {
                    finder.query.push(c);
                    finder.update_matches(&files);
                }
            }
            _ => {}
        }
        return;
    }

    // Command Palette Dialog Mode
    if state.command_palette.is_some() {
        match (key.modifiers, key.code) {
            (_, KeyCode::Esc) => {
                state.execute(TuiCommand::CloseCommandPalette);
            }
            (_, KeyCode::Enter) => {
                state.execute(TuiCommand::ConfirmCommandPalette);
            }
            (_, KeyCode::Up)
            | (KeyModifiers::CONTROL, KeyCode::Char('p'))
            | (KeyModifiers::SHIFT, KeyCode::BackTab)
            | (KeyModifiers::NONE, KeyCode::BackTab) => {
                if let Some(palette) = &mut state.command_palette {
                    palette.move_up();
                }
            }
            (_, KeyCode::Down)
            | (KeyModifiers::CONTROL, KeyCode::Char('n'))
            | (KeyModifiers::NONE, KeyCode::Tab) => {
                if let Some(palette) = &mut state.command_palette {
                    palette.move_down();
                }
            }
            (_, KeyCode::PageUp) => {
                if let Some(palette) = &mut state.command_palette {
                    palette.page_up(8);
                }
            }
            (_, KeyCode::PageDown) => {
                if let Some(palette) = &mut state.command_palette {
                    palette.page_down(8);
                }
            }
            _ => {
                let Some(mut palette) = state.command_palette.take() else {
                    return;
                };
                if palette.editor.handle_single_line_key(key)
                    == crate::editor::EditorAction::Modified
                {
                    palette.update_matches(state);
                }
                state.command_palette = Some(palette);
            }
        }
        return;
    }

    // Note Draft Editing Mode
    if state.note_editor.is_none()
        && let Some(ref draft) = state.note_draft
    {
        let mut ed = crate::editor::Editor::new(draft)
            .with_highlighter(crate::editor::markdown_highlighter(state.theme));
        let r = ed.lines().len().saturating_sub(1);
        let c = ed.lines()[r].chars().count();
        ed.set_cursor(r, c);
        state.note_editor = Some(ed);
    }

    if let Some(ref mut editor) = state.note_editor {
        match editor.handle_key(key) {
            crate::editor::EditorAction::Submit => {
                state.execute(TuiCommand::CommitNoteDraft);
            }
            crate::editor::EditorAction::Cancel => {
                state.execute(TuiCommand::CancelNoteDraft);
            }
            crate::editor::EditorAction::Modified
            | crate::editor::EditorAction::CursorMoved
            | crate::editor::EditorAction::None => {
                state.note_draft = Some(editor.text());
            }
        }
        return;
    }

    // Active Subline Mouse Drag Mode: `Tab` flips Old <-> New live before
    // release, `Esc` cancels without copying, and all other keys are swallowed.
    if state.is_subline_dragging() {
        match (key.modifiers, key.code) {
            (KeyModifiers::NONE, KeyCode::Tab) => {
                if key.kind != KeyEventKind::Repeat {
                    state.execute(TuiCommand::FlipSelectionSide);
                }
            }
            (_, KeyCode::Esc) => state.cancel_subline_drag(),
            _ => {}
        }
        return;
    }

    // Normal Reviewer Navigation & Commands
    if let Some(cmd) = resolve_normal_key_command(state, key) {
        state.execute(cmd);
        return;
    }

    match (key.modifiers, key.code) {
        (KeyModifiers::NONE, KeyCode::Char(c @ '0'..='9')) => {
            if state.shift_selecting {
                state.clear_selection();
            }
            if c == '0' && state.num_buffer.is_empty() {
                state.col_offset = 0;
            } else {
                state.num_buffer.push(c);
            }
        }
        (KeyModifiers::NONE, KeyCode::Backspace) => {
            if !state.num_buffer.is_empty() {
                state.num_buffer.pop();
                if state.num_buffer.is_empty() {
                    state.execute(TuiCommand::Dismiss);
                }
            } else {
                state.execute(TuiCommand::Dismiss);
            }
        }
        (KeyModifiers::NONE, KeyCode::Home) | (KeyModifiers::NONE, KeyCode::Char('g')) => {
            let line = state.num_buffer.parse::<u32>().ok();
            state.num_buffer.clear();
            if let Some(l) = line {
                state.execute(TuiCommand::JumpToLine(l));
            }
        }
        (KeyModifiers::NONE, KeyCode::End) | (KeyModifiers::SHIFT, KeyCode::Char('G')) => {
            let line = state.num_buffer.parse::<u32>().ok();
            state.num_buffer.clear();
            if let Some(l) = line {
                state.execute(TuiCommand::JumpToLine(l));
            }
        }
        (KeyModifiers::NONE, KeyCode::Char('^')) => {
            if state.shift_selecting {
                state.clear_selection();
            }
            state.col_offset = 0;
        }
        (KeyModifiers::NONE, KeyCode::Char('U')) | (KeyModifiers::SHIFT, KeyCode::Char('U'))
            if state.hunk_edit =>
        {
            state.execute(TuiCommand::UnstageFile);
        }
        (KeyModifiers::NONE, KeyCode::Char('x')) => {
            if !state.cycle_note_status() && state.hunk_edit {
                state.execute(TuiCommand::Discard);
            }
        }
        (KeyModifiers::NONE, KeyCode::Char('X')) | (KeyModifiers::SHIFT, KeyCode::Char('X'))
            if state.hunk_edit =>
        {
            state.execute(TuiCommand::DiscardFile);
        }
        _ => {}
    }
}

/// Resolve a normal-mode key event into its declarative [`TuiCommand`],
/// returning `None` for stateful digit-buffer / direct git-action keys.
fn resolve_normal_key_command(state: &AppState, key: KeyEvent) -> Option<TuiCommand> {
    if state.is_search_overlay_active() {
        match (key.modifiers, key.code) {
            (KeyModifiers::NONE, KeyCode::Char('n')) => return Some(TuiCommand::SearchNext),
            (KeyModifiers::NONE, KeyCode::Char('p'))
            | (KeyModifiers::SHIFT, KeyCode::Char('N'))
            | (KeyModifiers::NONE, KeyCode::Char('N')) => return Some(TuiCommand::SearchPrev),
            (KeyModifiers::NONE, KeyCode::Char('/'))
            | (KeyModifiers::SHIFT, KeyCode::Char('/')) => {
                return Some(TuiCommand::StartSearch(
                    crate::app::SearchDirection::Forward,
                ));
            }
            (KeyModifiers::NONE, KeyCode::Char('?'))
            | (KeyModifiers::SHIFT, KeyCode::Char('?')) => {
                return Some(TuiCommand::StartSearch(
                    crate::app::SearchDirection::Backward,
                ));
            }
            _ => {}
        }
    }

    match (key.modifiers, key.code) {
        (KeyModifiers::NONE, KeyCode::Char('q')) | (KeyModifiers::CONTROL, KeyCode::Char('c')) => {
            Some(TuiCommand::Quit)
        }
        (KeyModifiers::NONE, KeyCode::Esc) => Some(TuiCommand::Dismiss),
        (KeyModifiers::NONE, KeyCode::Enter) => Some(TuiCommand::ToggleCollapseFile(None)),
        (KeyModifiers::NONE, KeyCode::Down) => Some(TuiCommand::MoveDown(1)),
        (KeyModifiers::NONE, KeyCode::Up) => Some(TuiCommand::MoveUp(1)),
        (KeyModifiers::SHIFT, KeyCode::Down) => Some(TuiCommand::SelectDown(1)),
        (KeyModifiers::SHIFT, KeyCode::Up) => Some(TuiCommand::SelectUp(1)),
        (KeyModifiers::NONE, KeyCode::Char('j')) | (KeyModifiers::NONE, KeyCode::Char('}')) => {
            Some(TuiCommand::JumpHunkNext)
        }
        (KeyModifiers::NONE, KeyCode::Char('k')) | (KeyModifiers::NONE, KeyCode::Char('{')) => {
            Some(TuiCommand::JumpHunkPrev)
        }
        (KeyModifiers::NONE, KeyCode::PageDown)
        | (KeyModifiers::CONTROL, KeyCode::Char('d'))
        | (KeyModifiers::CONTROL, KeyCode::Char('f'))
        | (KeyModifiers::NONE, KeyCode::Char(' ')) => Some(TuiCommand::PageDown),
        (KeyModifiers::NONE, KeyCode::PageUp)
        | (KeyModifiers::CONTROL, KeyCode::Char('u'))
        | (KeyModifiers::CONTROL, KeyCode::Char('b')) => Some(TuiCommand::PageUp),
        (KeyModifiers::NONE, KeyCode::Home) | (KeyModifiers::NONE, KeyCode::Char('g'))
            if state.num_buffer.is_empty() =>
        {
            Some(TuiCommand::MoveToTop)
        }
        (KeyModifiers::NONE, KeyCode::End) | (KeyModifiers::SHIFT, KeyCode::Char('G'))
            if state.num_buffer.is_empty() =>
        {
            Some(TuiCommand::MoveToBottom)
        }
        (KeyModifiers::NONE, KeyCode::Char('n')) | (KeyModifiers::NONE, KeyCode::Char(']')) => {
            Some(TuiCommand::JumpFileNext)
        }
        (KeyModifiers::NONE, KeyCode::Tab) => {
            if state.subline_sel.is_some() {
                (key.kind != KeyEventKind::Repeat).then_some(TuiCommand::FlipSelectionSide)
            } else {
                Some(TuiCommand::JumpFileNext)
            }
        }
        (KeyModifiers::NONE, KeyCode::Char('p'))
        | (KeyModifiers::NONE, KeyCode::Char('['))
        | (KeyModifiers::SHIFT, KeyCode::BackTab)
        | (KeyModifiers::NONE, KeyCode::BackTab) => Some(TuiCommand::JumpFilePrev),
        (KeyModifiers::NONE, KeyCode::Left) => Some(TuiCommand::ScrollLeft(4)),
        (KeyModifiers::NONE, KeyCode::Right) => Some(TuiCommand::ScrollRight(4)),
        (KeyModifiers::NONE, KeyCode::Char('$')) => Some(TuiCommand::ScrollRight(16)),
        (KeyModifiers::NONE, KeyCode::Char('w')) => Some(TuiCommand::ToggleWordDiff),
        (KeyModifiers::NONE, KeyCode::Char('e')) if state.allows_mod_expansion() => {
            Some(TuiCommand::ToggleExpandAllMods)
        }
        (KeyModifiers::NONE, KeyCode::Char('a'))
        | (KeyModifiers::SHIFT, KeyCode::Char('A'))
        | (KeyModifiers::NONE, KeyCode::Char('+'))
        | (KeyModifiers::SHIFT, KeyCode::Char('E')) => Some(TuiCommand::ExpandAllHidden),
        (KeyModifiers::NONE, KeyCode::Char('c')) => Some(TuiCommand::ResetCurrentHunkContext),
        (KeyModifiers::SHIFT, KeyCode::Char('C')) | (KeyModifiers::SHIFT, KeyCode::Char('Z')) => {
            Some(TuiCommand::ResetAllContext)
        }
        (KeyModifiers::NONE, KeyCode::Char('z')) => Some(TuiCommand::ToggleShowResolvedNotes),
        (KeyModifiers::NONE, KeyCode::Char('y')) => {
            if state.has_any_selection() {
                Some(TuiCommand::CopySelection)
            } else {
                Some(TuiCommand::ToggleSyntax)
            }
        }
        (KeyModifiers::NONE, KeyCode::Char('R')) | (KeyModifiers::SHIFT, KeyCode::Char('R')) => {
            Some(TuiCommand::ToggleRawDiff)
        }
        (_, KeyCode::Char('#')) => Some(TuiCommand::ToggleOldLineGutter),
        (KeyModifiers::NONE, KeyCode::Char('f')) | (_, KeyCode::F(4)) => {
            Some(TuiCommand::ToggleFileBrowser)
        }
        (_, KeyCode::Char('\\'))
        | (_, KeyCode::Char('|'))
        | (KeyModifiers::NONE, KeyCode::Char('b'))
        | (KeyModifiers::SHIFT, KeyCode::Char('B'))
        | (_, KeyCode::F(3)) => Some(TuiCommand::ToggleSideBySide),
        (KeyModifiers::NONE, KeyCode::Char('r')) => Some(TuiCommand::ForceReload),
        (KeyModifiers::CONTROL, KeyCode::Char('l')) => Some(TuiCommand::ToggleProjectionLeft),
        (KeyModifiers::CONTROL, KeyCode::Char('r')) => Some(TuiCommand::ToggleProjectionRight),
        (KeyModifiers::NONE, KeyCode::Char('h')) | (_, KeyCode::F(1)) => {
            Some(TuiCommand::ToggleHelp)
        }
        (KeyModifiers::NONE, KeyCode::Char('/')) | (KeyModifiers::SHIFT, KeyCode::Char('/')) => {
            Some(TuiCommand::StartSearch(
                crate::app::SearchDirection::Forward,
            ))
        }
        (KeyModifiers::NONE, KeyCode::Char('?')) | (KeyModifiers::SHIFT, KeyCode::Char('?')) => {
            Some(TuiCommand::StartSearch(
                crate::app::SearchDirection::Backward,
            ))
        }
        (KeyModifiers::NONE, KeyCode::Char('@'))
        | (KeyModifiers::SHIFT, KeyCode::Char('@'))
        | (KeyModifiers::NONE, KeyCode::Char('F'))
        | (KeyModifiers::SHIFT, KeyCode::Char('F')) => Some(TuiCommand::OpenFileFinder),
        (KeyModifiers::NONE, KeyCode::Char(':'))
        | (KeyModifiers::SHIFT, KeyCode::Char(':'))
        | (KeyModifiers::CONTROL, KeyCode::Char('p')) => Some(TuiCommand::OpenCommandPalette),
        (KeyModifiers::NONE, KeyCode::Char('m')) => Some(TuiCommand::StartNoteDraft),
        (KeyModifiers::SHIFT, KeyCode::Char('M')) | (KeyModifiers::NONE, KeyCode::Char('%')) => {
            Some(TuiCommand::JumpOpposingSide)
        }
        (KeyModifiers::NONE, KeyCode::Char('v'))
        | (KeyModifiers::NONE, KeyCode::Char('V'))
        | (KeyModifiers::SHIFT, KeyCode::Char('V')) => Some(TuiCommand::ToggleSelection),
        (KeyModifiers::NONE, KeyCode::Char('d')) | (KeyModifiers::NONE, KeyCode::Char('D')) => {
            Some(TuiCommand::DeleteNote)
        }
        (KeyModifiers::NONE, KeyCode::Char('o')) | (KeyModifiers::SHIFT, KeyCode::Char('O')) => {
            Some(TuiCommand::OpenEditor)
        }
        (KeyModifiers::NONE, KeyCode::Char('H')) | (KeyModifiers::SHIFT, KeyCode::Char('H')) => {
            Some(TuiCommand::ToggleHunkEdit)
        }
        (KeyModifiers::NONE, KeyCode::Char('s')) if state.hunk_edit => Some(TuiCommand::Stage),
        (KeyModifiers::NONE, KeyCode::Char('t')) => Some(TuiCommand::ToggleStaged),
        (KeyModifiers::SHIFT, KeyCode::Char('T'))
        | (KeyModifiers::CONTROL, KeyCode::Char('t'))
        | (KeyModifiers::NONE, KeyCode::F(2)) => Some(TuiCommand::ToggleTheme),
        (KeyModifiers::SHIFT, KeyCode::Char('S')) => Some(TuiCommand::ToggleShowNoteSource),
        (KeyModifiers::NONE, KeyCode::Char('u')) if state.hunk_edit => Some(TuiCommand::Unstage),
        (KeyModifiers::CONTROL, KeyCode::Char('z')) => Some(TuiCommand::Undo),
        _ => None,
    }
}

fn resolve_mouse_command(state: &AppState, mouse: MouseEvent) -> Option<TuiCommand> {
    // Workaround for upstream termina 0.3.3 bug in `src/parse.rs:838-839`
    // (`parse_csi_sgr_mouse`): `termina` performs unchecked `cx - 1` / `cy - 1`
    // on 1-based SGR mouse coordinates, which wraps `0u16 - 1` to `u16::MAX`
    // (`65535`) in release builds (and in dev builds via
    // `[profile.dev.package.termina] overflow-checks = false` in `Cargo.toml`)
    // when a terminal/multiplexer (e.g. Ghostty + Zellij) emits `0` during
    // out-of-pane drags. Reinterpreting as `i16` clamps wrapped negative
    // coordinates back to `0` immediately before command dispatch or
    // rendering, preventing top-to-bottom drag teleports and dev panics.
    // TODO(termina): Remove this clamp and the `Cargo.toml` profile override
    // once upstream switches to `.saturating_sub(1)` (tracked in `TODO.md`).
    let col = (mouse.column as i16).max(0) as usize;
    let row = (mouse.row as i16).max(0) as usize;
    let shift = mouse.modifiers.contains(KeyModifiers::SHIFT);
    let ctrl = mouse.modifiers.contains(KeyModifiers::CONTROL);

    tracing::debug!(kind = ?mouse.kind, row, col, shift, ctrl, "tui raw mouse event");

    match mouse.kind {
        MouseEventKind::ScrollDown => Some(TuiCommand::MouseScrollDown {
            n: state.mouse_wheel_lines(),
            row,
            col,
        }),
        MouseEventKind::ScrollUp => Some(TuiCommand::MouseScrollUp {
            n: state.mouse_wheel_lines(),
            row,
            col,
        }),
        MouseEventKind::Down(MouseButton::Left) => Some(TuiCommand::MouseClick {
            row,
            col,
            shift,
            ctrl,
        }),
        MouseEventKind::Down(MouseButton::Right) => {
            Some(TuiCommand::MouseExtendSelection { row, col })
        }
        MouseEventKind::Drag(MouseButton::Left) => Some(TuiCommand::MouseDrag { row, col, shift }),
        MouseEventKind::Drag(MouseButton::Right) => Some(TuiCommand::MouseExtendDrag { row, col }),
        MouseEventKind::Up(MouseButton::Left | MouseButton::Right) => {
            Some(TuiCommand::EndMouseDrag)
        }
        _ => None,
    }
}

/// Handle mouse events while any modal is open, blocking pass-through to the
/// diff grid beneath and closing the active modal on any click outside its
/// bounds. Returns `true` when visible state changed.
fn handle_modal_mouse_event(state: &mut AppState, mouse: MouseEvent) -> bool {
    let col = (mouse.column as i16).max(0) as usize;
    let row = (mouse.row as i16).max(0) as usize;

    if state.show_help {
        return match mouse.kind {
            MouseEventKind::ScrollDown => {
                let prev = state.help_scroll;
                state.help_scroll = state
                    .help_scroll
                    .saturating_add(state.mouse_wheel_lines())
                    .min(state.help_max_scroll);
                state.help_scroll != prev
            }
            MouseEventKind::ScrollUp => {
                let prev = state.help_scroll;
                state.help_scroll = state.help_scroll.saturating_sub(state.mouse_wheel_lines());
                state.help_scroll != prev
            }
            MouseEventKind::Down(_) if !state.modal_area_contains(row, col) => {
                state.show_help = false;
                state.help_scroll = 0;
                state.last_modal_area = None;
                true
            }
            _ => false,
        };
    }

    if state.is_search_prompt_active() {
        return if matches!(mouse.kind, MouseEventKind::Down(_))
            && !state.modal_area_contains(row, col)
        {
            state.cancel_search();
            state.last_modal_area = None;
            true
        } else {
            false
        };
    }

    if let Some(ref mut finder) = state.file_finder {
        return match mouse.kind {
            MouseEventKind::ScrollDown => finder.scroll_list(true, row, col),
            MouseEventKind::ScrollUp => finder.scroll_list(false, row, col),
            MouseEventKind::Moved => {
                if let Some(idx) = finder.hit_map.item_at(row, col)
                    && finder.selected_idx != idx
                {
                    finder.selected_idx = idx;
                    true
                } else {
                    false
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some(idx) = finder.hit_map.item_at(row, col) {
                    finder.selected_idx = idx;
                    state.execute(TuiCommand::ConfirmFileFinder);
                    state.last_modal_area = None;
                    true
                } else if !state.modal_area_contains(row, col) {
                    state.execute(TuiCommand::CloseFileFinder);
                    state.last_modal_area = None;
                    true
                } else {
                    false
                }
            }
            MouseEventKind::Down(_) if !state.modal_area_contains(row, col) => {
                state.execute(TuiCommand::CloseFileFinder);
                state.last_modal_area = None;
                true
            }
            _ => false,
        };
    }

    if let Some(ref mut palette) = state.command_palette {
        return match mouse.kind {
            MouseEventKind::Moved => {
                if let Some(idx) = palette.hit_map.item_at(row, col)
                    && palette.selected_idx != idx
                {
                    palette.selected_idx = idx;
                    true
                } else {
                    false
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some(idx) = palette.hit_map.item_at(row, col) {
                    palette.selected_idx = idx;
                    state.execute(TuiCommand::ConfirmCommandPalette);
                    state.last_modal_area = None;
                    true
                } else if !state.modal_area_contains(row, col) {
                    state.execute(TuiCommand::CloseCommandPalette);
                    state.last_modal_area = None;
                    true
                } else {
                    false
                }
            }
            MouseEventKind::Down(_) if !state.modal_area_contains(row, col) => {
                state.execute(TuiCommand::CloseCommandPalette);
                state.last_modal_area = None;
                true
            }
            _ => false,
        };
    }

    if state.note_editor.is_some() || state.note_draft.is_some() {
        return if matches!(mouse.kind, MouseEventKind::Down(_))
            && !state.modal_area_contains(row, col)
        {
            state.execute(TuiCommand::CancelNoteDraft);
            state.last_modal_area = None;
            true
        } else {
            false
        };
    }

    false
}

fn handle_mouse_event(state: &mut AppState, mouse: MouseEvent, pixel_y: Option<PixelY>) {
    let col = (mouse.column as i16).max(0) as usize;
    let row = (mouse.row as i16).max(0) as usize;

    if state.is_in_modal() {
        let _ = handle_modal_mouse_event(state, mouse);
        return;
    }

    if mouse.kind == MouseEventKind::Moved {
        state.on_mouse_move(row, col);
        return;
    }
    if matches!(mouse.kind, MouseEventKind::Up(_)) && !state.has_active_mouse_drag() {
        state.pending_subline_anchor = None;
        return;
    }
    if let Some(cmd) = resolve_mouse_command(state, mouse) {
        state.execute_with_pixel_y(cmd, pixel_y);
    }
}

#[cfg(test)]
mod tests;
