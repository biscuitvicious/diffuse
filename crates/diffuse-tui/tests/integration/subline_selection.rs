//! Integration tests for subline selection, unified-mode side steering
//! (auto-inference, `Ctrl`-click, `Tab` flip), and clipboard copy queueing,
//! driven end-to-end against real golden fixtures via `handle_event` and
//! Ratatui buffer rendering.

use std::path::PathBuf;

use diffuse_tui::{
    AppState, SelectionSide,
    core::{PipelineOptions, parse::RowKind, pipeline::run_pipeline_full, wire::PipelineOutput},
    event::{
        Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
        MouseEventKind, handle_event,
    },
    render::DiffuseTheme,
    view::{span::DARK_SELECTION_BG, to_color},
};
use ratatui::{Terminal, backend::TestBackend, buffer::Buffer};

fn temp_notes_path() -> PathBuf {
    #[cfg(windows)]
    {
        PathBuf::from(r"\\.\NUL\diffuse-test-notes.json")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("/dev/null/diffuse-test-notes.json")
    }
}

fn load_golden_corpus(corpus: &str) -> Option<PipelineOutput> {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/golden")
        .join(corpus);
    let patch_path = base.join("fixture").join("diff.patch");
    if !patch_path.is_file() {
        return None;
    }
    let patch = std::fs::read_to_string(&patch_path).ok()?;
    let parsed = diffuse_tui::core::parse::parse_diff(&patch).ok()?;
    let mut new_content = std::collections::HashMap::new();
    let mut old_content = std::collections::HashMap::new();
    for f in &parsed {
        let new_disk = base.join("fixture").join("new").join(&f.path);
        if let Ok(s) = std::fs::read_to_string(&new_disk) {
            new_content.insert(f.path.clone(), s);
        }
        let old_key = f.old_path.as_ref().unwrap_or(&f.path);
        let old_disk = base.join("fixture").join("old").join(old_key);
        if let Ok(s) = std::fs::read_to_string(&old_disk) {
            old_content.insert(old_key.clone(), s);
        }
    }
    Some(run_pipeline_full(
        &patch,
        Some(new_content),
        Some(old_content),
        PipelineOptions::default(),
    ))
}

fn render_buf(state: &mut AppState, width: u16, height: u16) -> Buffer {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|f| {
            state.render_ratatui_frame(f);
        })
        .unwrap();
    terminal.backend().buffer().clone()
}

fn row_text(buf: &Buffer, y: u16) -> String {
    (0..buf.area.width)
        .map(|x| buf[(x, y)].symbol())
        .collect::<String>()
}

fn mouse_down(state: &mut AppState, row: u16, col: u16, modifiers: KeyModifiers) {
    handle_event(
        state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: col,
            row,
            modifiers,
        }),
    );
}

fn mouse_drag(state: &mut AppState, row: u16, col: u16, modifiers: KeyModifiers) {
    handle_event(
        state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: col,
            row,
            modifiers,
        }),
    );
}

fn mouse_up(state: &mut AppState, row: u16, col: u16) {
    handle_event(
        state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: col,
            row,
            modifiers: KeyModifiers::NONE,
        }),
    );
}

fn key_event(state: &mut AppState, code: KeyCode, modifiers: KeyModifiers, kind: KeyEventKind) {
    handle_event(
        state,
        Event::Key(KeyEvent {
            code,
            modifiers,
            kind,
            state: diffuse_tui::event::KeyEventState::NONE,
        }),
    );
}

/// Find a visible unified `Mod` row that contains `Ctx`, `Del`, and `Add` runs
/// and fits on one visual line at `width=140`.
fn find_mod_row_with_ctx_del_add(
    state: &AppState,
    width: usize,
) -> Option<(usize, u16, usize, usize, usize)> {
    let gutter_w = state.gutter_width_for(width);
    let text_cols = width.saturating_sub(gutter_w);
    for (idx, item) in state.flat.iter().enumerate() {
        if !item.is_diff_row() || item.mod_side().is_some() {
            continue;
        }
        let Some(r) = state.row_of(item) else {
            continue;
        };
        if r.kind != RowKind::Mod {
            continue;
        }
        let has_ctx = r.runs.iter().any(|run| {
            run.kind == diffuse_core::merge::RunKind::Ctx && !run.text.trim().is_empty()
        });
        let has_del = r
            .runs
            .iter()
            .any(|run| run.kind.is_del_like() && !run.text.trim().is_empty());
        let has_add = r
            .runs
            .iter()
            .any(|run| run.kind.is_add_like() && !run.text.trim().is_empty());
        if !(has_ctx && has_del && has_add) {
            continue;
        }
        // Locate first non-whitespace Ctx, Del, and Add display columns.
        let mut col = 0usize;
        let mut ctx_col = None;
        let mut del_col = None;
        let mut add_col = None;
        let mut total_w = 0usize;
        for run in &r.runs {
            let start = col;
            for ch in run.text.chars() {
                if ch == '\t' {
                    col += 4 - (col % 4);
                } else {
                    col += diffuse_render::width::display_width(ch.to_string());
                }
            }
            if let Some(off) = run.text.find(|c: char| !c.is_whitespace()) {
                let prefix_w = diffuse_render::width::display_width(&run.text[..off]);
                let c = start + prefix_w;
                if run.kind == diffuse_core::merge::RunKind::Ctx && ctx_col.is_none() {
                    ctx_col = Some(c);
                } else if run.kind.is_del_like() && del_col.is_none() {
                    del_col = Some(c);
                } else if run.kind.is_add_like() && add_col.is_none() {
                    add_col = Some(c);
                }
            }
            total_w = col;
        }
        if total_w + 4 < text_cols
            && let (Some(cc), Some(dc), Some(ac)) = (ctx_col, del_col, add_col)
        {
            return Some((idx, 0, cc, dc, ac));
        }
    }
    None
}

fn screen_row_of(state: &mut AppState, flat_idx: usize, width: u16, height: u16) -> u16 {
    state.row_idx = flat_idx;
    state.vis_line = 0;
    let _ = render_buf(state, width, height);
    let header_offset = state.last_viewport_start;
    let cw = state.last_content_width;
    let (starts, _, _, _) = state.visual_geometry(cw);
    let row_vis = starts[flat_idx];
    let hunk_div = state
        .hunk_starts
        .iter()
        .find(|h| h.flat == flat_idx)
        .map(|hs| (hs.file, hs.hunk));
    let div_lines = hunk_div.map_or(0, |(fi, hi)| state.hunk_div_seg_count(fi, hi, cw));
    let target_vis = row_vis + div_lines;
    (header_offset + (target_vis - state.scroll)) as u16
}

#[test]
fn test_subline_selection_unified_drag_tab_flip_ctrl_and_escape_golden() {
    let Some(out) = load_golden_corpus("diffuse/expanded-diff-badge") else {
        return;
    };
    let mut state = AppState::new(
        out,
        "diffuse".into(),
        temp_notes_path(),
        DiffuseTheme::dark(),
    );
    let (w, h) = (140u16, 40u16);
    let _ = render_buf(&mut state, w, h);

    let (mod_idx, _, ctx_col, del_col, add_col) =
        find_mod_row_with_ctx_del_add(&state, state.last_content_width).expect(
            "expanded-diff-badge must contain a unified Mod row with Ctx, Del, and Add runs",
        );
    let screen_y = screen_row_of(&mut state, mod_idx, w, h);
    let cw = state.last_content_width;
    let pref_w = state.gutter_width_for(cw);
    let diff_x = state.last_diff_x;
    let sel_bg = to_color(DARK_SELECTION_BG);

    let expected_new = state.row_of(&state.flat[mod_idx]).unwrap().new_text();
    let expected_old = state.row_of(&state.flat[mod_idx]).unwrap().old_text();

    let start_x = (diff_x + pref_w) as u16;
    let end_x = (diff_x + cw - 1) as u16;

    // 1. Plain drag starting on col 0 (Ctx/leading) across full Mod row defaults to New.
    mouse_down(&mut state, screen_y, start_x, KeyModifiers::NONE);
    mouse_drag(&mut state, screen_y, end_x, KeyModifiers::NONE);
    assert_eq!(state.subline_sel.unwrap().side, SelectionSide::New);
    assert!(state.is_subline_dragging());

    let buf_new = render_buf(&mut state, w, h);
    assert_eq!(
        buf_new[(diff_x as u16 + pref_w as u16 + ctx_col as u16, screen_y)].bg,
        sel_bg,
        "Ctx cell must be highlighted during New drag"
    );
    assert_eq!(
        buf_new[(diff_x as u16 + pref_w as u16 + add_col as u16, screen_y)].bg,
        sel_bg,
        "Add cell must be highlighted during New drag"
    );
    assert_ne!(
        buf_new[(diff_x as u16 + pref_w as u16 + del_col as u16, screen_y)].bg,
        sel_bg,
        "Del cell must NOT be highlighted during New drag"
    );
    assert!(
        row_text(&buf_new, 1).contains("selecting (new) · Tab flip · Esc cancel"),
        "status bar must advertise live drag side and Tab/Esc hints"
    );

    // 2. Mid-drag Tab flips live to Old (Repeat must be ignored).
    key_event(
        &mut state,
        KeyCode::Tab,
        KeyModifiers::NONE,
        KeyEventKind::Press,
    );
    assert_eq!(state.subline_sel.unwrap().side, SelectionSide::Old);
    key_event(
        &mut state,
        KeyCode::Tab,
        KeyModifiers::NONE,
        KeyEventKind::Repeat,
    );
    assert_eq!(
        state.subline_sel.unwrap().side,
        SelectionSide::Old,
        "repeated Tab events must not strobe selection side"
    );
    let buf_old = render_buf(&mut state, w, h);
    assert_eq!(
        buf_old[(diff_x as u16 + pref_w as u16 + del_col as u16, screen_y)].bg,
        sel_bg,
        "Del cell must be highlighted after mid-drag Tab flip to Old"
    );
    assert_ne!(
        buf_old[(diff_x as u16 + pref_w as u16 + add_col as u16, screen_y)].bg,
        sel_bg,
        "Add cell must NOT be highlighted after mid-drag Tab flip to Old"
    );

    // 3. Releasing copies Old-side text, keeps highlight, and sets confirmed_sel.
    mouse_up(&mut state, screen_y, end_x);
    assert!(!state.is_subline_dragging());
    assert!(
        state.subline_sel.is_some(),
        "highlight persists after mouse-up"
    );
    assert!(
        state.confirmed_sel.is_some(),
        "confirmed_sel stays populated for notes/staging coexistence"
    );
    assert_eq!(
        state.take_pending_clipboard().as_deref(),
        Some(expected_old.as_str())
    );

    // 4. Post-drag Tab flips to New and immediately re-copies.
    key_event(
        &mut state,
        KeyCode::Tab,
        KeyModifiers::NONE,
        KeyEventKind::Press,
    );
    assert_eq!(state.subline_sel.unwrap().side, SelectionSide::New);
    assert_eq!(
        state.take_pending_clipboard().as_deref(),
        Some(expected_new.as_str())
    );

    // 5. `y` re-copies when selection active; toggles syntax when no selection.
    key_event(
        &mut state,
        KeyCode::Char('y'),
        KeyModifiers::NONE,
        KeyEventKind::Press,
    );
    assert_eq!(
        state.take_pending_clipboard().as_deref(),
        Some(expected_new.as_str())
    );
    assert!(state.syntax_on);

    // 6. Post-drag Esc clears selection without quitting.
    key_event(
        &mut state,
        KeyCode::Esc,
        KeyModifiers::NONE,
        KeyEventKind::Press,
    );
    assert!(state.subline_sel.is_none());
    assert!(state.confirmed_sel.is_none());
    assert!(!state.should_quit);

    key_event(
        &mut state,
        KeyCode::Char('y'),
        KeyModifiers::NONE,
        KeyEventKind::Press,
    );
    assert!(
        !state.syntax_on,
        "y toggles syntax when no selection is active"
    );
    assert!(state.take_pending_clipboard().is_none());

    // 7. Ctrl-click + drag starting on Ctx forces Old side immediately.
    mouse_down(&mut state, screen_y, start_x, KeyModifiers::CONTROL);
    mouse_drag(&mut state, screen_y, end_x, KeyModifiers::CONTROL);
    assert_eq!(state.subline_sel.unwrap().side, SelectionSide::Old);

    // 8. Mid-drag Esc cancels without copying to clipboard.
    key_event(
        &mut state,
        KeyCode::Esc,
        KeyModifiers::NONE,
        KeyEventKind::Press,
    );
    assert!(state.subline_sel.is_none());
    assert!(state.take_pending_clipboard().is_none());
    assert!(!state.should_quit);

    // 9. Plain drag starting directly on a struck Del run auto-infers Old.
    let del_x = (diff_x + pref_w + del_col) as u16;
    mouse_down(&mut state, screen_y, del_x, KeyModifiers::NONE);
    mouse_drag(&mut state, screen_y, end_x, KeyModifiers::NONE);
    assert_eq!(state.subline_sel.unwrap().side, SelectionSide::Old);
    mouse_up(&mut state, screen_y, end_x);
    let _ = state.take_pending_clipboard();

    // 10. Gutter drag stays whole-line selection (does not set subline_sel).
    let (_, counts, _, _) = state.visual_geometry(cw);
    let gutter_x = (diff_x + 2) as u16;
    let max_vp_y = (state.last_viewport_start + state.viewport_height - 1) as u16;
    let adj_y = if screen_y + counts[mod_idx] as u16 <= max_vp_y {
        screen_y + counts[mod_idx] as u16
    } else {
        screen_y - 1
    };
    mouse_down(&mut state, screen_y, gutter_x, KeyModifiers::NONE);
    mouse_drag(&mut state, adj_y, gutter_x, KeyModifiers::NONE);
    assert_ne!(
        state.row_idx, mod_idx,
        "gutter drag must cross to a different diff row"
    );
    assert!(
        state.subline_sel.is_none(),
        "gutter drag must not create subline_sel"
    );
    assert!(state.anchor.is_some(), "gutter drag uses whole-line anchor");
    mouse_up(&mut state, adj_y, gutter_x);
    assert!(state.confirmed_sel.is_some());
}

#[test]
fn test_right_click_and_shift_click_extend_and_flip_subline_selection_golden() {
    let Some(out) = load_golden_corpus("diffuse/expanded-diff-badge") else {
        return;
    };
    let mut state = AppState::new(
        out,
        "diffuse".into(),
        temp_notes_path(),
        DiffuseTheme::dark(),
    );
    let (w, h) = (140u16, 40u16);
    let _ = render_buf(&mut state, w, h);

    let (mod_idx, _, ctx_col, _del_col, add_col) =
        find_mod_row_with_ctx_del_add(&state, state.last_content_width).expect(
            "expanded-diff-badge must contain a unified Mod row with Ctx, Del, and Add runs",
        );
    let screen_y = screen_row_of(&mut state, mod_idx, w, h);
    let cw = state.last_content_width;
    let pref_w = state.gutter_width_for(cw);
    let diff_x = state.last_diff_x;
    let sel_bg = to_color(DARK_SELECTION_BG);

    let expected_new = state.row_of(&state.flat[mod_idx]).unwrap().new_text();
    let expected_old = state.row_of(&state.flat[mod_idx]).unwrap().old_text();
    let start_x = (diff_x + pref_w + ctx_col) as u16;
    let mid_x = (diff_x + pref_w + add_col) as u16;
    let end_x = (diff_x + cw - 1) as u16;

    // 1. Single-click (Down + Up) keeps subline_pivot; right-click extends and copies.
    mouse_down(&mut state, screen_y, start_x, KeyModifiers::NONE);
    mouse_up(&mut state, screen_y, start_x);
    assert!(state.subline_sel.is_none());

    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Right),
            column: end_x,
            row: screen_y,
            modifiers: KeyModifiers::NONE,
        }),
    );
    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Right),
            column: end_x,
            row: screen_y,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert!(state.subline_sel.is_some());
    assert_eq!(state.subline_sel.unwrap().side, SelectionSide::New);
    let copied_fwd = state.take_pending_clipboard().expect("right-click copies");
    assert!(!copied_fwd.is_empty());
    assert!(expected_new.contains(&copied_fwd));

    let buf_ext = render_buf(&mut state, w, h);
    assert_eq!(
        buf_ext[(mid_x, screen_y)].bg,
        sel_bg,
        "right-click extended region must highlight Add cell"
    );

    // 2. Right-click left of anchor flips selection to cover [col 0 .. anchor].
    let col0_x = (diff_x + pref_w) as u16;
    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Right),
            column: col0_x,
            row: screen_y,
            modifiers: KeyModifiers::NONE,
        }),
    );
    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Right),
            column: col0_x,
            row: screen_y,
            modifiers: KeyModifiers::NONE,
        }),
    );
    let sel_flipped = state.subline_sel.unwrap();
    assert_eq!(sel_flipped.head_range.0, 0);
    assert!(state.take_pending_clipboard().is_some());

    // 3. Shift+Click extends forward to end of line and re-copies.
    mouse_down(&mut state, screen_y, end_x, KeyModifiers::SHIFT);
    let copied_shift = state.take_pending_clipboard().expect("shift-click copies");
    assert_eq!(copied_shift, copied_fwd);

    // 4. Right-drag updates endpoint live and releases cleanly.
    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Right),
            column: mid_x,
            row: screen_y,
            modifiers: KeyModifiers::NONE,
        }),
    );
    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Right),
            column: end_x,
            row: screen_y,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert!(state.is_subline_dragging());
    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Right),
            column: end_x,
            row: screen_y,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert!(!state.is_subline_dragging());
    assert!(state.take_pending_clipboard().is_some());

    // 5. Ctrl+Click -> Up -> Right-click preserves Old side.
    mouse_down(&mut state, screen_y, col0_x, KeyModifiers::CONTROL);
    mouse_up(&mut state, screen_y, col0_x);
    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Right),
            column: end_x,
            row: screen_y,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert_eq!(state.subline_sel.unwrap().side, SelectionSide::Old);
    assert_eq!(
        state.take_pending_clipboard().as_deref(),
        Some(expected_old.as_str())
    );
}
