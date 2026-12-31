use std::path::PathBuf;

use super::*;
use crate::core::{PipelineOptions, pipeline::run_pipeline_full, wire::PipelineOutput};

fn unique_notes_path() -> PathBuf {
    crate::app::temp_notes_path()
}

fn state_with_draft() -> AppState {
    let mut s = AppState::new(
        PipelineOutput {
            files: Vec::new(),
            branch: String::new(),
            untracked_skipped: Vec::new(),
        },
        "test".into(),
        unique_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    s.note_draft = Some("hello".into());
    s
}

fn state_with_rows() -> AppState {
    let diff = r#"diff --git a/filesystem.rs b/filesystem.rs
index 1111111..2222222 100644
--- a/filesystem.rs
+++ b/filesystem.rs
@@ -1025,3 +1025,4 @@ fn test() {
     let x = 1;
-    // old comment — em dash
+    // new comment — em dash updated
+    let y = 2;
 }
"#;
    let new_content = [(
        PathBuf::from("filesystem.rs"),
        "fn test() {\n    let x = 1;\n    // new comment — em dash updated\n    let y = 2;\n}\n"
            .to_string(),
    )]
    .into_iter()
    .collect();
    let old_content = [(
        PathBuf::from("filesystem.rs"),
        "fn test() {\n    let x = 1;\n    // old comment — em dash\n}\n".to_string(),
    )]
    .into_iter()
    .collect();
    AppState::new(
        run_pipeline_full(
            diff,
            Some(new_content),
            Some(old_content),
            PipelineOptions::default(),
        ),
        "test_repo".into(),
        unique_notes_path(),
        crate::render::DiffuseTheme::dark(),
    )
}

/// Primary display number of a selection bound (new side preferred).
fn coord_num(c: diffuse_core::notes::DiffCoord) -> u32 {
    c.new_line_num
        .or(c.old_line_num)
        .map(|n| n.get())
        .unwrap_or(0)
}

#[test]
fn test_note_draft_enter_inserts_newline() {
    let mut s = state_with_draft();
    s.note_draft = Some("line 1".into());
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
    );
    assert_eq!(
        s.note_draft.as_deref(),
        Some("line 1\n"),
        "Enter must insert a newline in multiline draft"
    );
}

#[test]
fn test_note_draft_shift_and_alt_enter_insert_newline() {
    let mut s = state_with_draft();
    s.note_draft = Some("line 1".into());
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT)),
    );
    assert_eq!(
        s.note_draft.as_deref(),
        Some("line 1\n"),
        "Shift+Enter must insert a newline in multiline draft"
    );

    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT)),
    );
    assert_eq!(
        s.note_draft.as_deref(),
        Some("line 1\n\n"),
        "Alt+Enter must insert a newline in multiline draft"
    );
}

#[test]
fn test_note_draft_ctrl_j_and_o_insert_newline_and_ctrl_n_navigates() {
    let mut s = state_with_draft();
    s.note_draft = Some("hello".into());

    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL)),
    );
    assert_eq!(s.note_draft.as_deref(), Some("hello\n"));

    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL)),
    );
    assert_eq!(s.note_draft.as_deref(), Some("hello\n\n"));

    // Ctrl-n is standard Readline move_down, not newline insertion
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::CONTROL)),
    );
    assert_eq!(s.note_draft.as_deref(), Some("hello\n\n"));
}

#[test]
fn test_note_draft_carriage_return_key_inserts_newline() {
    let mut s = state_with_draft();
    s.note_draft = Some("line 1".into());
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('\r'), KeyModifiers::NONE)),
    );
    assert_eq!(
        s.note_draft.as_deref(),
        Some("line 1\n"),
        "Char('\\r') must insert a newline in multiline draft"
    );
}

#[test]
fn test_note_draft_paste_normalizes_crlf_and_cr() {
    let mut s = state_with_draft();
    s.note_draft = Some(String::new());
    handle_event(
        &mut s,
        Event::Paste("line 1\r\nline 2\rline 3\nline 4".into()),
    );
    assert_eq!(
        s.note_draft.as_deref(),
        Some("line 1\nline 2\nline 3\nline 4"),
        "Pasted CRLF and CR must be normalized to LF"
    );
}

#[test]
fn test_help_modal_key_handling_dismiss_and_swallow() {
    let mut s = state_with_draft();
    s.show_help = true;

    // Pressing '@' while help is open must NOT open file finder
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('@'), KeyModifiers::NONE)),
    );
    assert!(s.show_help, "Help modal should stay open");
    assert!(s.file_finder.is_none(), "File finder must not open");

    // Pressing 'q' while help is open quits the app (consistent with normal
    // mode).
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE)),
    );
    assert!(s.should_quit, "App must quit on 'q' even inside help modal");
    s.should_quit = false;

    // Re-open help and test 'h', F1, Enter, and 'Esc' dismissal (resetting
    // scroll).
    s.show_help = true;
    s.help_scroll = 5;
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE)),
    );
    assert!(!s.show_help, "Help modal should close on 'h'");
    assert_eq!(s.help_scroll, 0, "Closing help must reset scroll");

    s.show_help = true;
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::F(1), KeyModifiers::NONE)),
    );
    assert!(!s.show_help, "Help modal should close on F1");

    s.show_help = true;
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
    );
    assert!(!s.show_help, "Help modal should close on 'Esc'");
}

#[test]
fn test_help_modal_scrolling_keys_space_and_wheel() {
    use crate::event::{MouseButton, MouseEvent, MouseEventKind};
    use ratatui::{Terminal, backend::TestBackend};

    let mut s = state_with_draft();
    s.show_help = true;

    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    let render_help = |state: &mut crate::app::AppState, term: &mut Terminal<TestBackend>| {
        term.draw(|f| {
            let (scroll, max_scroll, inner_h) =
                crate::view::modals::render_help_modal_widget_scrolled(
                    f,
                    &state.theme,
                    f.area(),
                    state.help_scroll,
                );
            state.help_scroll = scroll;
            state.help_max_scroll = max_scroll;
            state.help_inner_h = inner_h;
        })
        .unwrap();
        let buf = term.backend().buffer();
        let mut out = String::new();
        for y in 0..24 {
            for x in 0..80 {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    };

    let top_screen = render_help(&mut s, &mut terminal);
    assert!(s.help_max_scroll > 0, "help must overflow on 80x24");
    assert!(top_screen.contains("1-"), "title must show scroll range");
    assert!(top_screen.contains("next / prev line"));
    assert!(!top_screen.contains("q · Ctrl+c"));

    // Down / j scrolls by 1.
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)),
    );
    assert_eq!(s.help_scroll, 1);
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE)),
    );
    assert_eq!(s.help_scroll, 2);

    // Space pages down instead of closing help.
    let before_space = s.help_scroll;
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE)),
    );
    assert!(s.show_help, "Space must page down, not close help");
    assert_eq!(
        s.help_scroll,
        (before_space + s.help_inner_h).min(s.help_max_scroll)
    );

    // PageUp / Ctrl+u / Ctrl+d / k / Up / g / G clamp properly.
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT)),
    );
    assert_eq!(s.help_scroll, s.help_max_scroll);
    let bottom_screen = render_help(&mut s, &mut terminal);
    assert!(
        bottom_screen.contains("q · Ctrl+c"),
        "bottom scroll must reveal quit entry"
    );

    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE)),
    );
    assert_eq!(s.help_scroll, 0);

    // Mouse wheel scrolls help; inside clicks are swallowed and outside clicks
    // close the modal.
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 40,
            row: 12,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert!(s.help_scroll > 0);
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::ScrollUp,
            column: 40,
            row: 12,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert_eq!(s.help_scroll, 0);
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 40,
            row: 12,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert!(s.show_help);
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert!(!s.show_help);
}

#[test]
fn test_projection_and_reload_keybindings() {
    let s = state_with_draft();
    assert_eq!(
        resolve_normal_key_command(&s, KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL)),
        Some(TuiCommand::ToggleProjectionLeft)
    );
    assert_eq!(
        resolve_normal_key_command(&s, KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL)),
        Some(TuiCommand::ToggleProjectionRight)
    );
    assert_eq!(
        resolve_normal_key_command(&s, KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE)),
        Some(TuiCommand::ForceReload)
    );
}

#[test]
fn test_note_draft_ctrl_enter_commits() {
    let mut s = state_with_draft();
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL)),
    );
    assert!(s.note_draft.is_none());
}

#[test]
fn test_note_draft_ctrl_s_commits_and_ctrl_d_deletes_forward() {
    let mut s = state_with_draft();
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL)),
    );
    assert!(s.note_draft.is_none());

    let mut s2 = state_with_draft();
    handle_event(
        &mut s2,
        Event::Key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL)),
    );
    handle_event(
        &mut s2,
        Event::Key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL)),
    );
    assert!(
        s2.note_draft.is_some(),
        "Ctrl-d must delete forward, not commit"
    );
    assert_eq!(s2.note_draft.as_deref(), Some("ello"));
}

#[test]
fn test_note_draft_esc_cancels() {
    let mut s = state_with_draft();
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
    );
    assert!(s.note_draft.is_none());
}

#[test]
fn test_note_draft_readline_kill_yank_undo() {
    let mut s = state_with_draft();
    s.note_draft = Some("hello world".into());

    // Move to start: Ctrl-a
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL)),
    );
    // Kill to end of line: Ctrl-k
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL)),
    );
    assert_eq!(s.note_draft.as_deref(), Some(""));

    // Yank: Ctrl-y
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::CONTROL)),
    );
    assert_eq!(s.note_draft.as_deref(), Some("hello world"));

    // Undo: Ctrl-_
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('_'), KeyModifiers::CONTROL)),
    );
    assert_eq!(s.note_draft.as_deref(), Some(""));
}

#[test]
fn test_note_draft_readline_word_deletion() {
    let mut s = state_with_draft();
    s.note_draft = Some("foo bar baz".into());

    // Cursor is at end of text ("baz")
    // Kill word backward: Ctrl-w
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL)),
    );
    assert_eq!(s.note_draft.as_deref(), Some("foo bar "));

    // Kill word backward again: Alt-Backspace
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::ALT)),
    );
    assert_eq!(s.note_draft.as_deref(), Some("foo "));

    // Move home: Ctrl-a
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL)),
    );
    // Kill word forward: Alt-d
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::ALT)),
    );
    assert_eq!(s.note_draft.as_deref(), Some(" "));
}

#[test]
fn test_esc_cancels_anchor_before_quit() {
    let mut s = state_with_rows();
    s.move_down();
    s.toggle_selection();
    assert!(s.anchor.is_some());

    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
    );
    assert!(s.anchor.is_none(), "Esc must cancel the active anchor");
    assert!(!s.should_quit, "Esc must not quit while anchoring");

    // Hitting Esc with no active overlays/selection must NOT quit the app
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
    );
    assert!(!s.should_quit, "Esc must never quit the application");
}

#[test]
fn test_v_starts_and_clears_selection() {
    let mut s = state_with_rows();
    // Walk past the file header + the engine's padded above-context rows
    // (1022-1024) onto the real content (1025+).
    for _ in 0..3 {
        s.move_down();
    }

    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE)),
    );
    assert!(s.anchor.is_some(), "first v starts the anchor");

    s.move_down();
    s.move_down();
    let sel = s.compute_selection().expect("live selection recorded");
    assert_eq!(coord_num(sel.start), 1025);
    assert_eq!(coord_num(sel.end), 1027);

    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT)),
    );
    assert!(s.anchor.is_none(), "second v/V clears the anchor");
    assert!(
        s.confirmed_sel.is_none(),
        "second v/V clears the selection without confirming"
    );
}

#[test]
fn test_r_toggles_raw_diff() {
    let mut s = state_with_rows();
    assert!(!s.raw_diff);
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('R'), KeyModifiers::SHIFT)),
    );
    assert!(s.raw_diff, "Shift+R enters raw diff view");
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('R'), KeyModifiers::NONE)),
    );
    assert!(!s.raw_diff, "R returns to the visual view");
}

#[test]
fn test_note_commit_on_range_selection() {
    let mut s = state_with_rows();
    for _ in 0..3 {
        s.move_down();
    }
    s.toggle_selection(); // anchor at 1025
    s.move_down();
    s.move_down(); // active range 1025..1027

    s.note_draft = Some("Range note test".into());
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL)),
    );

    let notes: Vec<_> = s.notes.notes_for_file("", "filesystem.rs").collect();
    assert_eq!(notes.len(), 1, "note must be saved");
    assert_eq!(notes[0].start(), 1025);
    assert_eq!(notes[0].end(), 1027);
    assert_eq!(notes[0].text, "Range note test");
}

#[test]
fn test_note_delete_on_range_selection() {
    let mut s = state_with_rows();
    for _ in 0..3 {
        s.move_down();
    }
    s.shift_select(true, 2); // shift-select 1025..1027

    s.note_draft = Some("To be deleted".into());
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL)),
    );

    // Delete with Shift-Up range selection (1027..1025)
    s.shift_select(false, 2);

    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE)),
    );

    let notes: Vec<_> = s.notes.notes_for_file("", "filesystem.rs").collect();
    assert_eq!(notes.len(), 0, "note must be deleted by range selection");
}

#[test]
fn test_numeric_goto_buffer() {
    let mut s = state_with_rows();
    // Type '1', '0', '2', '6', 'g'
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE)),
    );
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('0'), KeyModifiers::NONE)),
    );
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE)),
    );
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('6'), KeyModifiers::NONE)),
    );
    assert_eq!(s.num_buffer, "1026");

    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE)),
    );
    assert_eq!(s.num_buffer, "");
    let cur_row = s.current_flat_row().expect("cur row");
    assert_eq!(s.flat_row_coord(cur_row), Some(1026));

    // '0' with empty buffer resets col_offset to 0 without buffering
    s.col_offset = 12;
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('0'), KeyModifiers::NONE)),
    );
    assert_eq!(s.col_offset, 0);
    assert_eq!(s.num_buffer, "");

    // Backspace removes trailing digits from num_buffer
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('4'), KeyModifiers::NONE)),
    );
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE)),
    );
    assert_eq!(s.num_buffer, "42");
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)),
    );
    assert_eq!(s.num_buffer, "4");

    // Backspace on last digit empties buffer and triggers Dismiss
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)),
    );
    assert_eq!(s.num_buffer, "");

    // Esc clears the buffer
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('9'), KeyModifiers::NONE)),
    );
    assert_eq!(s.num_buffer, "9");
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
    );
    assert_eq!(s.num_buffer, "");

    // Backspace with empty buffer acts as Dismiss (e.g. cancels active
    // selection)
    s.toggle_selection();
    assert!(s.anchor.is_some());
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)),
    );
    assert!(
        s.anchor.is_none(),
        "Backspace on empty buffer must dismiss selection"
    );
}

#[test]
fn test_tab_and_backtab_file_navigation() {
    let mut s = state_with_rows();
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)),
    );
    // Only one file in test repo, so it stays on file 0
    assert_eq!(s.current_file_idx(), 0);

    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT)),
    );
    assert_eq!(s.current_file_idx(), 0);
}

#[test]
fn test_caret_and_dollar_col_scroll() {
    let mut s = state_with_rows();
    s.col_offset = 20;
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('^'), KeyModifiers::NONE)),
    );
    assert_eq!(s.col_offset, 0, "^ must reset col_offset to 0");

    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('$'), KeyModifiers::NONE)),
    );
    assert!(s.col_offset > 0, "$ must advance col_offset");
}

#[test]
fn test_file_finder_live_jump_and_cancel() {
    let diff = r#"diff --git a/apple.rs b/apple.rs
index 1111111..2222222 100644
--- a/apple.rs
+++ b/apple.rs
@@ -1,1 +1,2 @@
 fn apple() {}
+fn apple_extra() {}
diff --git a/banana.rs b/banana.rs
index 3333333..4444444 100644
--- a/banana.rs
+++ b/banana.rs
@@ -1,1 +1,2 @@
 fn banana() {}
+fn banana_extra() {}
"#;
    let new_content = [
        (
            PathBuf::from("apple.rs"),
            "fn apple() {}\nfn apple_extra() {}\n".to_string(),
        ),
        (
            PathBuf::from("banana.rs"),
            "fn banana() {}\nfn banana_extra() {}\n".to_string(),
        ),
    ]
    .into_iter()
    .collect();

    let mut s = AppState::new(
        run_pipeline_full(diff, Some(new_content), None, PipelineOptions::default()),
        "test_repo".into(),
        unique_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    assert_eq!(s.current_file_idx(), 0, "starts on file 0 (apple.rs)");
    let initial_row = s.row_idx;

    // Open file finder with '@'
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('@'), KeyModifiers::NONE)),
    );
    assert!(s.file_finder.is_some(), "file finder must be open");

    // Type 'b', 'a', 'n' -> matches banana.rs
    for c in ['b', 'a', 'n'] {
        handle_event(
            &mut s,
            Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)),
        );
    }

    let finder = s.file_finder.as_ref().unwrap();
    assert_eq!(finder.query, "ban");
    assert_eq!(finder.matches.len(), 1);
    assert_eq!(finder.matches[0].path, PathBuf::from("banana.rs"));
    assert_eq!(
        s.current_file_idx(),
        0,
        "does not auto-jump to banana.rs before confirmation"
    );
    assert_eq!(
        s.row_idx, initial_row,
        "stays on initial row while searching"
    );

    // Esc cancels and closes finder
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
    );
    assert!(s.file_finder.is_none(), "file finder is closed");
    assert_eq!(s.current_file_idx(), 0, "restored to file 0 (apple.rs)");
    assert_eq!(s.row_idx, initial_row, "restored to initial row");

    // Open again, search, and press Enter to confirm
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('@'), KeyModifiers::NONE)),
    );
    for c in ['b', 'a', 'n'] {
        handle_event(
            &mut s,
            Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)),
        );
    }
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
    );
    assert!(s.file_finder.is_none(), "file finder confirmed and closed");
    assert_eq!(
        s.current_file_idx(),
        1,
        "stays on banana.rs after confirmation"
    );
    assert!(
        s.flat[s.row_idx].is_file_header(),
        "stays on the file banner row after confirmation"
    );
}

#[test]
fn test_enter_key_toggles_file_collapse() {
    let mut s = state_with_rows();
    s.jump_to_row(0, false);
    assert!(!s.collapsed_files.contains(&0), "starts expanded");
    let initial_len = s.flat.len();
    assert!(initial_len > 1);

    // Press Enter to collapse current file
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
    );
    assert!(s.collapsed_files.contains(&0), "now collapsed");
    assert_eq!(s.flat.len(), 1, "collapsed file has 1 row (header)");
    assert_eq!(s.row_idx, 0, "cursor on header row");

    // Press Enter again to expand
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
    );
    assert!(!s.collapsed_files.contains(&0), "expanded again");
    assert_eq!(
        s.flat.len(),
        initial_len,
        "restored original flat row count"
    );
}

#[test]
fn test_mouse_scrollbar_drag() {
    use crate::event::{MouseButton, MouseEvent, MouseEventKind};
    let mut s = state_with_rows();
    // Render once to populate viewport geometry
    s.render_frame(80, 10);
    assert!(s.viewport_height > 0);

    // Click on scrollbar column (col 79, row 5)
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 79,
            row: 5,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert!(s.is_dragging_scrollbar, "dragging flag should be active");

    // Drag down to row 8
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: 79,
            row: 8,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert!(s.is_dragging_scrollbar);

    // Release mouse
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: 79,
            row: 8,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert!(!s.is_dragging_scrollbar, "dragging flag should be cleared");
}

#[test]
fn test_mouse_wrapped_negative_coords_clamp_to_zero() {
    use crate::event::{MouseButton, MouseEvent, MouseEventKind};
    let mut diff =
        String::from("diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,1 +1,60 @@\n-old\n");
    for i in 1..=60 {
        diff.push_str(&format!("+line {i}\n"));
    }
    let out = crate::core::pipeline::run_pipeline_full(
        &diff,
        None,
        None,
        crate::core::PipelineOptions::default(),
    );
    let mut s = AppState::new(
        out,
        "test_repo".into(),
        crate::app::temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    s.render_frame(80, 20);
    s.scroll_to_visual(20);
    s.render_frame(80, 20);
    let cw = s.last_content_width as u16;

    // Start dragging scrollbar at row 5, then receive a wrapped `u16::MAX` row
    // (termina 0.3.3's `0u16.wrapping_sub(1)` when dragging above pane top).
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: cw,
            row: 5,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert!(s.is_dragging_scrollbar);

    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: cw,
            row: u16::MAX,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert_eq!(
        s.scroll, 0,
        "wrapped u16::MAX row from above-pane drag must clamp to top (0), not teleport to bottom"
    );

    // Release and click with wrapped `column = u16::MAX` (left of pane): must
    // clamp to column 0 and NOT activate scrollbar dragging.
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: cw,
            row: 0,
            modifiers: KeyModifiers::NONE,
        }),
    );
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: u16::MAX,
            row: 5,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert!(
        !s.is_dragging_scrollbar,
        "wrapped u16::MAX column must clamp to 0, not hit the right-edge scrollbar"
    );
}

#[test]
fn test_push_coalesced_event_collapses_drag_moved_resize_and_preserves_order() {
    use crate::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};

    let drag = |button, row| {
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Drag(button),
            column: 79,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };
    let moved = |row| {
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: 10,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };
    let scroll_up = Event::Mouse(MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: 79,
        row: 5,
        modifiers: KeyModifiers::NONE,
    });
    let key_j = Event::Key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE));

    let mut batch = Vec::new();
    // Consecutive same-button Drag events collapse to the final position.
    push_coalesced_event(&mut batch, drag(MouseButton::Left, 1));
    push_coalesced_event(&mut batch, drag(MouseButton::Left, 5));
    push_coalesced_event(&mut batch, drag(MouseButton::Left, 12));
    assert_eq!(batch, vec![drag(MouseButton::Left, 12)]);

    // Different drag button does NOT coalesce.
    push_coalesced_event(&mut batch, drag(MouseButton::Right, 14));
    assert_eq!(batch.len(), 2);

    // Consecutive Moved events collapse.
    push_coalesced_event(&mut batch, moved(1));
    push_coalesced_event(&mut batch, moved(9));
    assert_eq!(batch.len(), 3);
    assert_eq!(batch[2], moved(9));

    // Consecutive Resize events collapse to the latest dimensions.
    push_coalesced_event(&mut batch, Event::Resize(80, 24));
    push_coalesced_event(&mut batch, Event::Resize(120, 40));
    assert_eq!(batch.len(), 4);
    assert_eq!(batch[3], Event::Resize(120, 40));

    // Relative scroll ticks and keypresses are NEVER coalesced/dropped.
    push_coalesced_event(&mut batch, scroll_up.clone());
    push_coalesced_event(&mut batch, scroll_up);
    push_coalesced_event(&mut batch, key_j.clone());
    push_coalesced_event(&mut batch, key_j);
    assert_eq!(batch.len(), 8);

    // Drag after a non-drag event starts a fresh entry rather than merging
    // back.
    push_coalesced_event(&mut batch, drag(MouseButton::Left, 20));
    assert_eq!(batch.len(), 9);
    assert_eq!(batch[8], drag(MouseButton::Left, 20));
}

#[test]
fn test_dispatch_event_batch_global_coalescing_policies() {
    use crate::command::CoalescePolicy;
    use crate::event::{KeyCode, KeyEvent, MouseEvent, MouseEventKind};

    // Policy classification spot-checks across all 4 algebraic classes:
    assert_eq!(
        TuiCommand::MoveDown(1).coalesce_policy(),
        CoalescePolicy::Additive
    );
    assert_eq!(
        TuiCommand::PageDown.coalesce_policy(),
        CoalescePolicy::Additive
    );
    assert_eq!(
        TuiCommand::MouseDrag {
            row: 0,
            col: 0,
            shift: false
        }
        .coalesce_policy(),
        CoalescePolicy::ReplaceLast
    );
    assert_eq!(
        TuiCommand::ToggleCollapseFile(None).coalesce_policy(),
        CoalescePolicy::Toggle
    );
    assert_eq!(
        TuiCommand::OpenFileFinder.coalesce_policy(),
        CoalescePolicy::Never
    );
    assert_eq!(
        TuiCommand::ToggleHelp.coalesce_policy(),
        CoalescePolicy::Never
    );

    let mut diff =
        String::from("diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,1 +1,80 @@\n-old\n");
    for i in 1..=80 {
        diff.push_str(&format!("+line {i}\n"));
    }
    let out = crate::core::pipeline::run_pipeline_full(
        &diff,
        None,
        None,
        crate::core::PipelineOptions::default(),
    );
    let mut s = AppState::new(
        out.clone(),
        "test_repo".into(),
        crate::app::temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    s.render_frame(80, 20);
    let cw = s.last_content_width;

    let key = |code| Event::Key(KeyEvent::new(code, KeyModifiers::NONE));

    // 1. Additive `Down` + opposite `Up` net cancellation: 8 downs + 3 ups == 5
    //    downs.
    let start_row = s.row_idx;
    let mut seq = vec![key(KeyCode::Down); 8];
    seq.extend(vec![key(KeyCode::Up); 3]);
    dispatch_event_batch(&mut s, seq);
    assert_eq!(s.row_idx, start_row + 5);

    // Full cancellation (2 ups + 2 downs) leaves position unchanged.
    dispatch_event_batch(
        &mut s,
        vec![
            key(KeyCode::Up),
            key(KeyCode::Up),
            key(KeyCode::Down),
            key(KeyCode::Down),
        ],
    );
    assert_eq!(s.row_idx, start_row + 5);

    // 2. Additive horizontal scroll `Right`/`Left` with net cancellation.
    dispatch_event_batch(
        &mut s,
        vec![
            key(KeyCode::Right),
            key(KeyCode::Right),
            key(KeyCode::Right),
            key(KeyCode::Left),
        ],
    );
    assert_eq!(s.col_offset, 8);
    dispatch_event_batch(&mut s, vec![key(KeyCode::Left), key(KeyCode::Left)]);
    assert_eq!(s.col_offset, 0);

    // 3. Additive PageDown / PageUp batching matches sequential presses
    //    exactly.
    let mut seq_ref = AppState::new(
        out,
        "test_repo".into(),
        crate::app::temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    seq_ref.render_frame(80, 20);
    s.move_top();
    for _ in 0..4 {
        seq_ref.page_down();
    }
    dispatch_event_batch(&mut s, vec![key(KeyCode::PageDown); 4]);
    assert_eq!((s.scroll, s.row_idx), (seq_ref.scroll, seq_ref.row_idx));

    for _ in 0..3 {
        seq_ref.page_up();
    }
    dispatch_event_batch(&mut s, vec![key(KeyCode::PageUp); 3]);
    assert_eq!((s.scroll, s.row_idx), (seq_ref.scroll, seq_ref.row_idx));

    // 4. Additive viewport mouse scroll accumulates cleanly in 1 scroll update.
    s.move_top();
    s.render_frame(80, 20);
    let scroll_down_vp = Event::Mouse(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 10,
        row: 5,
        modifiers: KeyModifiers::NONE,
    });
    dispatch_event_batch(&mut s, vec![scroll_down_vp; 5]);
    assert_eq!(
        s.scroll, 15,
        "5 viewport scroll ticks must advance 15 lines"
    );

    // 5. Scrollbar touch-scroll accumulates exact fractional steps without
    //    drift.
    s.scroll_to_visual(0);
    let track_h = s.screen_height;
    let vh = s.viewport_height;
    let total = s.cached_geometry(cw).total_vis_lines;
    let exact_step = AppState::scrollbar_step_exact(track_h, vh, total, 3);
    let scroll_up_bar = Event::Mouse(MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: cw as u16,
        row: 5,
        modifiers: KeyModifiers::NONE,
    });
    dispatch_event_batch(&mut s, vec![scroll_up_bar; 4]);
    assert_eq!(
        s.scroll,
        (exact_step * 4.0).round() as usize,
        "4 coalesced scrollbar scroll ticks must advance 4x exact_step"
    );

    // 6. Involutive toggle cancellation on file header (`Enter`): 4 Enters
    //    cancel out (file remains expanded); 3 Enters collapse once.
    s.move_top();
    assert!(!s.collapsed_files.contains(&0));
    dispatch_event_batch(&mut s, vec![key(KeyCode::Enter); 4]);
    assert!(
        !s.collapsed_files.contains(&0),
        "even number of Enters on file header must cancel"
    );
    dispatch_event_batch(&mut s, vec![key(KeyCode::Enter); 3]);
    assert!(
        s.collapsed_files.contains(&0),
        "odd number of Enters on file header must toggle once"
    );
    // Expand back for modal test
    dispatch_event_batch(&mut s, vec![key(KeyCode::Enter)]);
    assert!(!s.collapsed_files.contains(&0));

    // 7. Modal bypass: opening file finder (`@`) then typing repeated `'a'`
    //    must NEVER coalesce modal keystrokes.
    dispatch_event_batch(
        &mut s,
        vec![
            key(KeyCode::Char('@')),
            key(KeyCode::Char('a')),
            key(KeyCode::Char('a')),
        ],
    );
    assert!(s.is_in_modal());
    assert_eq!(
        s.file_finder.as_ref().map(|f| f.query.as_str()),
        Some("aa"),
        "modal typing must never coalesce repeated keys"
    );

    // 8. Pure MouseEventKind::Moved batches while a modal is open return
    //    `false` so the event loop skips redundant repaints.
    let moved_ev = Event::Mouse(MouseEvent {
        kind: MouseEventKind::Moved,
        column: 20,
        row: 10,
        modifiers: KeyModifiers::NONE,
    });
    assert!(
        !dispatch_event_batch(&mut s, vec![moved_ev.clone(), moved_ev]),
        "modal hover-only MouseEventKind::Moved batches must report handled=false"
    );
}

#[test]
fn test_mouse_hover_batch_repaint_gating_and_scroll_tracking() {
    use crate::event::{KeyCode, KeyEvent, MouseEvent, MouseEventKind};

    let mut diff = String::from(
        "diff --git a/big.rs b/big.rs\n--- a/big.rs\n+++ b/big.rs\n@@ -1,20 +1,20 @@\n",
    );
    for i in 1..=20 {
        if i == 10 {
            diff.push_str("-old line 10\n+new line 10\n");
        } else {
            diff.push_str(&format!(" ctx line {i}\n"));
        }
    }
    let mut s = AppState::new(
        run_pipeline_full(&diff, None, None, PipelineOptions::default()),
        "test_repo".into(),
        unique_notes_path(),
        crate::render::DiffuseTheme::dark(),
    )
    .with_side_by_side(false);
    s.render_frame(80, 12);
    let vp_top = s.last_viewport_start as u16;

    let moved = |col: u16, row: u16| {
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: col,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };

    // Moving onto a diff row sets hover and returns `true`.
    assert!(dispatch_event_batch(&mut s, vec![moved(10, vp_top + 2)]));
    let first_hover = s.hover.expect("hover target set on diff row");

    // Moving horizontally across the same row keeps the same target and skips
    // repaint (`false`).
    assert!(!dispatch_event_batch(
        &mut s,
        vec![moved(20, vp_top + 2), moved(35, vp_top + 2)]
    ));
    assert_eq!(s.hover, Some(first_hover));

    // Moving vertically onto another row updates hover and returns `true`.
    assert!(dispatch_event_batch(&mut s, vec![moved(20, vp_top + 4)]));
    let second_hover = s.hover.expect("hover target moved to row +4");
    assert_ne!(second_hover, first_hover);

    // Mouse-wheel scroll updates hover to the newly exposed line under the
    // stationary pointer.
    let scroll_down = Event::Mouse(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 20,
        row: vp_top + 4,
        modifiers: KeyModifiers::NONE,
    });
    assert!(dispatch_event_batch(&mut s, vec![scroll_down]));
    assert_ne!(
        s.hover,
        Some(second_hover),
        "scroll must update hover to the new line under the pointer"
    );

    // Moving onto the scrollbar column or header clears hover (`true`), and
    // staying outside reports `false`.
    let bar_col = s.last_content_width as u16;
    assert!(dispatch_event_batch(
        &mut s,
        vec![moved(bar_col, vp_top + 2)]
    ));
    assert!(s.hover.is_none(), "hover must clear over scrollbar");
    assert!(!dispatch_event_batch(&mut s, vec![moved(10, 0)]));

    // Moving back in, then pressing a key keeps hover active; resize clears it.
    assert!(dispatch_event_batch(&mut s, vec![moved(10, vp_top + 2)]));
    let hovered = s.hover;
    assert!(hovered.is_some());
    assert!(dispatch_event_batch(
        &mut s,
        vec![Event::Key(KeyEvent::new(
            KeyCode::Char('j'),
            KeyModifiers::NONE
        ))]
    ));
    assert_eq!(s.hover, hovered, "keyboard input must preserve hover");
    assert!(dispatch_event_batch(&mut s, vec![Event::Resize(80, 12)]));
    assert!(s.hover.is_none(), "terminal resize must clear hover");
}

#[test]
fn test_mouse_drag_selection_and_click_reset_and_esc_dismiss() {
    let mut s = state_with_rows();
    s.render_frame(80, 24);
    let header_offset = s.last_viewport_start;

    // 1. Mouse Down on row 3 (relative to header)
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 10,
            row: (header_offset + 3) as u16,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert!(s.anchor.is_none(), "single click must not anchor");
    assert!(s.confirmed_sel.is_none());

    // 2. Drag to row 5
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: 10,
            row: (header_offset + 5) as u16,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert!(
        s.anchor.is_some(),
        "dragging starts anchor at origin row and moves cursor"
    );

    // 3. Mouse Up (release button): should exit active dragging and confirm
    //    selection band
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: 10,
            row: (header_offset + 5) as u16,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert!(
        s.anchor.is_none(),
        "mouse up must exit active selection anchor mode"
    );
    assert!(
        s.confirmed_sel.is_some(),
        "mouse up must preserve the selection as a confirmed selection band"
    );

    // 4. Pressing Escape must dismiss confirmed selection and NOT quit the app
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
    );
    assert!(
        s.confirmed_sel.is_none(),
        "Esc must clear confirmed selection"
    );
    assert!(
        !s.should_quit,
        "Esc must not quit when dismissing selection"
    );

    // 5. Drag again to create a selection
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 10,
            row: (header_offset + 3) as u16,
            modifiers: KeyModifiers::NONE,
        }),
    );
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: 10,
            row: (header_offset + 5) as u16,
            modifiers: KeyModifiers::NONE,
        }),
    );
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: 10,
            row: (header_offset + 5) as u16,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert!(s.confirmed_sel.is_some());

    // 6. Clicking anywhere on screen must clear the selection
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 10,
            row: (header_offset + 2) as u16,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert!(
        s.confirmed_sel.is_none(),
        "clicking anywhere must reset and remove selection"
    );
    assert!(s.anchor.is_none());
}

#[test]
fn test_shift_click_and_shift_drag_selection_modification() {
    let mut s = state_with_rows();
    s.render_frame(80, 24);
    let header_offset = s.last_viewport_start;

    // 1. Initial drag select rows 4 to 5 (lines 1024 to 1025)
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 10,
            row: (header_offset + 4) as u16,
            modifiers: KeyModifiers::NONE,
        }),
    );
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: 10,
            row: (header_offset + 5) as u16,
            modifiers: KeyModifiers::NONE,
        }),
    );
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: 10,
            row: (header_offset + 5) as u16,
            modifiers: KeyModifiers::NONE,
        }),
    );
    let initial_sel = s.confirmed_sel.expect("confirmed selection exists");
    assert_eq!(coord_num(initial_sel.start), 1024);
    assert_eq!(coord_num(initial_sel.end), 1025);
    assert!(s.anchor.is_none(), "not in active drag mode");

    // 2. Shift-Click on row 7 (line 1027): modifies confirmed_sel in place
    //    without entering active drag
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 10,
            row: (header_offset + 7) as u16,
            modifiers: KeyModifiers::SHIFT,
        }),
    );
    assert!(
        s.anchor.is_none(),
        "Shift-click must not enter active selection mode"
    );
    let updated_sel = s.confirmed_sel.expect("confirmed selection modified");
    assert_eq!(coord_num(updated_sel.start), 1024);
    assert_eq!(
        coord_num(updated_sel.end),
        1027,
        "Shift-click extended selection end to row 7 (1027)"
    );

    // 3. Shift-Drag: re-enters active selection mode while dragging
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 10,
            row: (header_offset + 7) as u16,
            modifiers: KeyModifiers::SHIFT,
        }),
    );
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: 10,
            row: (header_offset + 7) as u16,
            modifiers: KeyModifiers::SHIFT,
        }),
    );
    assert!(
        s.anchor.is_some(),
        "Shift-drag re-enters active selection mode"
    );

    // 4. Release mouse: confirms extended selection and exits active mode
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: 10,
            row: (header_offset + 7) as u16,
            modifiers: KeyModifiers::SHIFT,
        }),
    );
    assert!(s.anchor.is_none(), "mouse up clears active anchor");
    let drag_sel = s
        .confirmed_sel
        .expect("confirmed selection updated by drag");
    assert_eq!(coord_num(drag_sel.start), 1024);
    assert_eq!(coord_num(drag_sel.end), 1027);
}

#[test]
fn test_t_toggles_staged() {
    let mut s = state_with_rows();
    // 1. When commit range is set, 't' fails and reports status message
    s.commit_range = Some("HEAD~1..HEAD".into());
    assert!(s.status_message.is_none());

    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE)),
    );
    assert!(
        s.status_message.is_some(),
        "Pressing 't' on commit range must set error status message"
    );
}

#[test]
fn test_shift_t_toggles_theme() {
    let mut s = state_with_rows();
    assert_eq!(s.theme, crate::render::DiffuseTheme::dark());

    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('T'), KeyModifiers::SHIFT)),
    );
    assert_eq!(s.theme, crate::render::DiffuseTheme::light());

    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('T'), KeyModifiers::SHIFT)),
    );
    assert_eq!(s.theme, crate::render::DiffuseTheme::dark());
}

#[test]
fn test_mouse_wheel_scroll_moves_viewport() {
    let mut lines = String::new();
    let mut diff_lines = String::new();
    for i in 1..=50 {
        lines.push_str(&format!("line {i}\n"));
        diff_lines.push_str(&format!("+line {i}\n"));
    }
    let diff = format!(
        "diff --git a/a.rs b/a.rs\nindex 000..111 100644\n--- a/a.rs\n+++ b/a.rs\n@@ -0,0 +1,50 @@\n{diff_lines}"
    );
    let new_content = [(PathBuf::from("a.rs"), lines)].into_iter().collect();
    let mut s = AppState::new(
        run_pipeline_full(&diff, Some(new_content), None, PipelineOptions::default()),
        "test".into(),
        unique_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    s.viewport_height = 10;
    s.last_content_width = 80;
    s.render_diff_viewport_lines(80, 10, 10);
    assert_eq!(s.scroll, 0);

    // ScrollDown should scroll viewport down by 3 lines
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 10,
            row: 5,
            modifiers: KeyModifiers::NONE,
        }),
    );
    s.render_diff_viewport_lines(80, 10, 10);
    assert_eq!(s.scroll, 3);

    // ScrollUp should scroll viewport back up by 3 lines
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::ScrollUp,
            column: 10,
            row: 5,
            modifiers: KeyModifiers::NONE,
        }),
    );
    s.render_diff_viewport_lines(80, 10, 10);
    assert_eq!(s.scroll, 0);
}

#[test]
fn test_force_reload_keybinding() {
    let mut s = state_with_rows();
    assert!(!s.pending_force_reload);

    // Press 'r'
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE)),
    );
    assert!(s.pending_force_reload);
    s.pending_force_reload = false;
}

#[test]
fn test_toggle_side_by_side_keybinding() {
    let mut s = state_with_rows();
    assert!(!s.side_by_side);

    // Press '\'
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('\\'), KeyModifiers::NONE)),
    );
    assert!(s.side_by_side);
    assert_eq!(s.explicit_side_by_side, Some(true));

    // Press '|'
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('|'), KeyModifiers::SHIFT)),
    );
    assert!(!s.side_by_side);
    assert_eq!(s.explicit_side_by_side, Some(false));

    // Press 'b'
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::NONE)),
    );
    assert!(s.side_by_side);
    assert_eq!(s.explicit_side_by_side, Some(true));

    // Press 'B'
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('B'), KeyModifiers::SHIFT)),
    );
    assert!(!s.side_by_side);
    assert_eq!(s.explicit_side_by_side, Some(false));

    // Press F3
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::F(3), KeyModifiers::NONE)),
    );
    assert!(s.side_by_side);
    assert_eq!(s.explicit_side_by_side, Some(true));
}

#[test]
fn test_event_resize_updates_geometry_and_adapts_side_by_side() {
    let mut s = state_with_rows().with_explicit_side_by_side(None);
    assert!(!s.side_by_side);

    // Resize event to wide (190x30 >= 184)
    handle_event(&mut s, Event::Resize(190, 30));
    assert_eq!(s.terminal_width, 190);
    assert_eq!(s.screen_height, 30);
    assert!(s.side_by_side);

    // Resize event to medium (180x30 < 184 -> unified + file pane)
    handle_event(&mut s, Event::Resize(180, 30));
    assert_eq!(s.terminal_width, 180);
    assert_eq!(s.screen_height, 30);
    assert!(!s.side_by_side);

    // Resize event to narrow (100x20)
    handle_event(&mut s, Event::Resize(100, 20));
    assert_eq!(s.terminal_width, 100);
    assert_eq!(s.screen_height, 20);
    assert!(!s.side_by_side);
}

#[test]
fn test_mouse_wheel_scroll_scales_with_viewport_height_and_preserves_scrollbar() {
    // Build a diff tall enough (>200 lines) to scroll freely on a 90-row
    // monitor.
    let mut diff =
        String::from("diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ a/a.rs\n@@ -1,220 +1,220 @@\n");
    for i in 0..220 {
        diff.push_str(&format!(" line_{i}\n"));
    }
    let out = diffuse_core::pipeline::run_pipeline_full(
        &diff,
        None,
        None,
        diffuse_core::PipelineOptions::default(),
    );
    let mut s = AppState::new(
        out,
        "repo".into(),
        std::path::PathBuf::from("/tmp/n"),
        crate::render::DiffuseTheme::dark(),
    );
    s.last_content_width = 120;

    let wheel_down_viewport = Event::Mouse(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 20,
        row: 10,
        modifiers: KeyModifiers::NONE,
    });

    // Mobile-height viewport (~30 rows): stays at 3 lines per wheel tick.
    s.screen_height = 33;
    s.viewport_height = 30;
    s.scroll = 0;
    handle_event(&mut s, wheel_down_viewport.clone());
    assert_eq!(s.scroll, 3, "small mobile viewport keeps 3-line wheel step");

    // Tall desktop monitor (~90 rows): scales proportionally (~9 lines/tick).
    s.screen_height = 93;
    s.viewport_height = 90;
    s.scroll = 0;
    handle_event(&mut s, wheel_down_viewport);
    assert_eq!(
        s.scroll, 9,
        "tall 90-row viewport scales scroll wheel step proportionally to height"
    );

    // Scrollbar-column swipe/drag still uses the 1:1 kinematic slope regardless
    // of viewport wheel scaling.
    s.scroll = 0;
    s.scrollbar_scroll_exact = None;
    let total_vis = s.cached_geometry(s.last_content_width).total_vis_lines;
    let expected_bar_step =
        AppState::scrollbar_step_exact(s.screen_height, s.viewport_height, total_vis, 3).round()
            as usize;
    handle_event(
        &mut s,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::ScrollUp,
            column: 120,
            row: 10,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert_eq!(
        s.scroll, expected_bar_step,
        "scrollbar-zone touch/scroll must keep exact 1:1 kinematic step"
    );
}

#[test]
fn test_hunk_edit_mode_preserves_note_cycle_and_layered_esc() {
    use crate::event::{KeyCode, KeyEvent};

    let mut s = state_with_rows();
    for _ in 0..3 {
        s.move_down();
    }
    s.render_frame(80, 24);

    // Add a review note on the current code row.
    s.note_draft = Some("review note".into());
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL)),
    );
    assert!(!s.hunk_edit);

    // Outside hunk edit mode, `x` still cycles note status without discarding.
    let status_before = s
        .notes
        .notes_for_file("", "filesystem.rs")
        .next()
        .expect("saved note")
        .status;
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE)),
    );
    let status_after = s
        .notes
        .notes_for_file("", "filesystem.rs")
        .next()
        .expect("saved note")
        .status;
    assert_ne!(
        status_after, status_before,
        "x must still cycle note status outside hunk edit mode"
    );
    assert!(
        s.status_message
            .as_ref()
            .is_some_and(|m| m.is_ok && m.text.contains("note marked")),
        "expected note-status feedback, not discard error: {:?}",
        s.status_message
    );

    // Enter hunk edit mode, open help modal, then press Esc: first Esc closes
    // help while keeping hunk edit active; second Esc exits hunk edit mode.
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('H'), KeyModifiers::SHIFT)),
    );
    assert!(s.hunk_edit);
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE)),
    );
    assert!(s.show_help);
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
    );
    assert!(!s.show_help);
    assert!(
        s.hunk_edit,
        "Esc closing a modal must not turn off hunk edit mode"
    );
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
    );
    assert!(
        !s.hunk_edit,
        "Esc with no modal/selection active exits hunk edit mode"
    );
}

#[test]
fn test_shift_up_down_batch_coalescing() {
    let mut s = state_with_rows();
    for _ in 0..3 {
        s.move_down();
    }
    let start_row = s.row_idx;

    // Two consecutive Shift-Down events coalesce into SelectDown(2).
    let down_batch = vec![
        Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT)),
        Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT)),
    ];
    let dirty = crate::event::dispatch_event_batch(&mut s, down_batch);
    assert!(dirty);
    assert_eq!(s.row_idx, start_row + 2);
    let sel = s.confirmed_sel.expect("coalesced Shift-Down must select");
    assert_eq!(coord_num(sel.start), 1025);
    assert_eq!(coord_num(sel.end), 1027);

    // Two consecutive Shift-Up events coalesce into SelectUp(2) back to pivot.
    let up_batch = vec![
        Event::Key(KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT)),
        Event::Key(KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT)),
    ];
    let dirty = crate::event::dispatch_event_batch(&mut s, up_batch);
    assert!(dirty);
    assert_eq!(s.row_idx, start_row);
    let sel = s
        .confirmed_sel
        .expect("coalesced Shift-Up must shrink back to pivot");
    assert_eq!(coord_num(sel.start), 1025);
    assert_eq!(coord_num(sel.end), 1025);

    // Direct normal-mode keys (`0..=9` and `^`) also clear a Shift-selection.
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE)),
    );
    assert!(
        s.confirmed_sel.is_none() && !s.shift_selecting,
        "typing a digit must clear active Shift-selection"
    );
    s.num_buffer.clear();

    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT)),
    );
    assert!(s.confirmed_sel.is_some() && s.shift_selecting);
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('^'), KeyModifiers::NONE)),
    );
    assert!(
        s.confirmed_sel.is_none() && !s.shift_selecting,
        "`^` must clear active Shift-selection"
    );
}

#[test]
fn test_command_palette_triggers_filters_hides_inapplicable_and_executes() {
    let diff = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,2 @@\n-old\n+new\n";
    let out = diffuse_core::pipeline::run_pipeline_full(
        diff,
        None,
        None,
        diffuse_core::pipeline::PipelineOptions::default(),
    );
    let mut s = crate::app::AppState::new(
        out,
        "repo".into(),
        crate::app::temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    let initial_word_diff = s.word_diff;

    // Opens with `:` and closes with Esc.
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE)),
    );
    assert!(s.command_palette.is_some());
    assert!(s.is_in_modal());
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
    );
    assert!(s.command_palette.is_none());

    // Opens with `Ctrl+p`, hides inapplicable commands on non-moved / non-git
    // rows, and filters using the shared fuzzy matcher.
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL)),
    );
    {
        let p = s.command_palette.as_ref().expect("palette opened");
        let labels: Vec<&str> = p
            .sections()
            .into_iter()
            .flat_map(|(_, items)| items.iter())
            .map(|i| crate::palette::COMMAND_CATALOG[i.entry_idx].label)
            .collect();
        assert!(!labels.contains(&"Jump to opposing moved line"));
        assert!(!labels.contains(&"Cycle note status"));
        assert!(!labels.contains(&"Stage hunk"));
        assert!(!labels.contains(&"Unstage file"));
        assert!(!labels.contains(&"Command palette"));
        assert!(
            p.file
                .iter()
                .any(|i| crate::palette::COMMAND_CATALOG[i.entry_idx].label
                    == "Collapse / expand file"),
            "FILE section must offer collapsing the owning file from any row"
        );
    }

    // Paste fuzzy query `twd` -> matches "Toggle word diff" only in Global.
    handle_event(&mut s, Event::Paste("twd\n".into()));
    {
        let p = s.command_palette.as_ref().expect("palette stays open");
        assert_eq!(p.query(), "twd");
        assert!(p.row.is_empty() && p.hunk.is_empty() && p.file.is_empty());
        assert_eq!(
            p.selected_command(&s),
            Some(TuiCommand::ToggleWordDiff),
            "fuzzy subsequence must match Toggle word diff"
        );
    }

    // Enter executes the selected command and closes the palette.
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
    );
    assert!(s.command_palette.is_none());
    assert_eq!(s.word_diff, !initial_word_diff);
}

#[test]
fn test_command_palette_navigation_and_query_editing() {
    let diff = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,2 @@\n-old\n+new\n";
    let out = diffuse_core::pipeline::run_pipeline_full(
        diff,
        None,
        None,
        diffuse_core::pipeline::PipelineOptions::default(),
    );
    let mut s = crate::app::AppState::new(
        out,
        "repo".into(),
        crate::app::temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE)),
    );
    let total = s.command_palette.as_ref().unwrap().total_items();
    assert!(total > 2);

    // Up from index 0 wraps to last item; Down wraps back to 0.
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)),
    );
    assert_eq!(s.command_palette.as_ref().unwrap().selected_idx, total - 1);
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)),
    );
    assert_eq!(s.command_palette.as_ref().unwrap().selected_idx, 0);

    // PageDown / PageUp move within bounds.
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE)),
    );
    assert_eq!(
        s.command_palette.as_ref().unwrap().selected_idx,
        8.min(total - 1)
    );
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE)),
    );
    assert_eq!(s.command_palette.as_ref().unwrap().selected_idx, 0);

    // Typing and Backspace update query and matches.
    for c in "xyz".chars() {
        handle_event(
            &mut s,
            Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)),
        );
    }
    assert_eq!(s.command_palette.as_ref().unwrap().total_items(), 0);
    for _ in 0..3 {
        handle_event(
            &mut s,
            Event::Key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)),
        );
    }
    assert_eq!(s.command_palette.as_ref().unwrap().total_items(), total);
}

#[test]
fn test_command_palette_expand_and_collapse_hunk_context_directions() {
    use std::{collections::HashMap, path::PathBuf};

    let mut content = String::new();
    for i in 1..=40 {
        content.push_str(&format!("line {i}\n"));
    }
    let old_content = content.clone();
    let new_content = content.replace("line 20\n", "line TWENTY\n");
    let diff = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -17,7 +17,7 @@\n line 17\n line 18\n line 19\n-line 20\n+line TWENTY\n line 21\n line 22\n line 23\n";
    let mut old_map = HashMap::new();
    old_map.insert(PathBuf::from("a.txt"), old_content);
    let mut new_map = HashMap::new();
    new_map.insert(PathBuf::from("a.txt"), new_content);

    let out = diffuse_core::pipeline::run_pipeline_full(
        diff,
        Some(new_map),
        Some(old_map),
        diffuse_core::pipeline::PipelineOptions::default(),
    );
    let mut s = crate::app::AppState::new(
        out,
        "repo".into(),
        crate::app::temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    // Move onto a diff row inside the hunk (hidden lines exist both above and
    // below).
    s.execute(TuiCommand::MoveDown(1));
    assert!(s.has_hidden_above_current_hunk());
    assert!(s.has_hidden_below_current_hunk());
    assert!(!s.has_expanded_above_current_hunk());
    assert!(!s.has_expanded_below_current_hunk());

    // Initially expand commands appear, collapse up/down are hidden.
    let palette_labels = |state: &crate::app::AppState| -> Vec<&'static str> {
        let p = crate::palette::CommandPaletteState::new(state);
        p.hunk
            .iter()
            .map(|i| crate::palette::COMMAND_CATALOG[i.entry_idx].label)
            .collect()
    };
    let initial = palette_labels(&s);
    assert!(initial.contains(&"Expand hunk context"));
    assert!(initial.contains(&"Expand hunk context up"));
    assert!(initial.contains(&"Expand hunk context down"));
    assert!(initial.contains(&"Collapse hunk context"));
    assert!(!initial.contains(&"Collapse hunk context up"));
    assert!(!initial.contains(&"Collapse hunk context down"));

    // Expand up -> collapse up becomes available, collapse down stays hidden.
    let start_before = s.active_output().files[0].hunks[0].new_start;
    s.execute(TuiCommand::ExpandCurrentHunkAbove);
    assert!(s.has_expanded_above_current_hunk());
    assert!(!s.has_expanded_below_current_hunk());
    assert!(s.active_output().files[0].hunks[0].new_start < start_before);
    let after_up = palette_labels(&s);
    assert!(after_up.contains(&"Collapse hunk context up"));
    assert!(!after_up.contains(&"Collapse hunk context down"));

    // Collapse up restores exact original start and hides collapse up again.
    s.execute(TuiCommand::CollapseCurrentHunkAbove);
    assert!(!s.has_expanded_above_current_hunk());
    assert_eq!(s.active_output().files[0].hunks[0].new_start, start_before);

    // Expand both directions, then collapse down only.
    s.execute(TuiCommand::ExpandCurrentHunkContext);
    assert!(s.has_expanded_above_current_hunk());
    assert!(s.has_expanded_below_current_hunk());
    s.execute(TuiCommand::CollapseCurrentHunkBelow);
    assert!(s.has_expanded_above_current_hunk());
    assert!(!s.has_expanded_below_current_hunk());
}

#[test]
fn test_ctrl_z_undoes_and_palette_reflects_availability() {
    let palette_labels = |s: &crate::app::AppState| -> Vec<&'static str> {
        let p = crate::palette::CommandPaletteState::new(s);
        p.row
            .iter()
            .chain(&p.hunk)
            .chain(&p.file)
            .chain(&p.global)
            .map(|e| crate::palette::COMMAND_CATALOG[e.entry_idx].label)
            .collect()
    };
    let diff = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,2 @@\n-old\n+new\n";
    let out = diffuse_core::pipeline::run_pipeline_full(
        diff,
        None,
        None,
        diffuse_core::pipeline::PipelineOptions::default(),
    );
    let mut s = crate::app::AppState::new(
        out,
        "repo".into(),
        crate::app::temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    assert!(!s.hunk_edit);
    assert!(!palette_labels(&s).contains(&"Undo last edit"));

    // Add a note (works without hunk_edit mode).
    s.row_idx = 1;
    s.note_draft = Some("undo me".into());
    s.commit_note_draft().expect("commit note");
    assert!(palette_labels(&s).contains(&"Undo last edit"));

    // Ctrl+z triggers undo even with hunk_edit == false.
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::CONTROL)),
    );
    assert!(s.last_undo.is_none());
    assert!(!palette_labels(&s).contains(&"Undo last edit"));
    assert_eq!(s.notes.notes_for_file("", "a.rs").count(), 0);
}

#[test]
fn test_noop_mouse_up_and_unbound_mouse_skip_repaint() {
    let mut s = state_with_rows();
    s.terminal_width = 100;
    s.screen_height = 30;

    let mouse = |kind: MouseEventKind, col: u16, row: u16| {
        Event::Mouse(MouseEvent {
            kind,
            column: col,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };

    // Stray MouseUp events with no active drag return false and clear
    // pending_subline_anchor.
    s.pending_subline_anchor = Some(crate::app::subline::PendingSublineAnchor {
        file_idx: 0,
        flat_idx: 1,
        vis_col: 0,
        grapheme_range: (0, 1),
        side: crate::types::SelectionSide::New,
        split_pane: None,
    });
    assert!(!dispatch_event_batch(
        &mut s,
        vec![
            mouse(MouseEventKind::Up(MouseButton::Left), 10, 5),
            mouse(MouseEventKind::Up(MouseButton::Right), 10, 5),
            mouse(MouseEventKind::Up(MouseButton::Middle), 10, 5),
        ]
    ));
    assert!(s.pending_subline_anchor.is_none());

    // MouseUp while dragging scrollbar returns true and clears the drag flag.
    s.is_dragging_scrollbar = true;
    assert!(dispatch_event_batch(
        &mut s,
        vec![mouse(MouseEventKind::Up(MouseButton::Left), 10, 5)]
    ));
    assert!(!s.is_dragging_scrollbar);

    // Unbound middle-button events in normal mode return false.
    assert!(!dispatch_event_batch(
        &mut s,
        vec![
            mouse(MouseEventKind::Down(MouseButton::Middle), 10, 5),
            mouse(MouseEventKind::Drag(MouseButton::Middle), 10, 5),
        ]
    ));

    // Pre-render fallback in modal_area_contains (last_modal_area == None).
    s.show_help = true;
    s.last_modal_area = None;
    s.help_max_scroll = 2;
    s.help_scroll = 0;
    // ScrollUp at top is a no-op (false); ScrollDown moves scroll (true);
    // ScrollDown at bottom is a no-op (false).
    assert!(!dispatch_event_batch(
        &mut s,
        vec![mouse(MouseEventKind::ScrollUp, 50, 15)]
    ));
    assert!(dispatch_event_batch(
        &mut s,
        vec![mouse(MouseEventKind::ScrollDown, 50, 15)]
    ));
    assert!(s.help_scroll > 0);
    s.help_scroll = s.help_max_scroll;
    assert!(!dispatch_event_batch(
        &mut s,
        vec![mouse(MouseEventKind::ScrollDown, 50, 15)]
    ));

    // Inside click keeps help open; outside click closes help even before first render.
    assert!(!dispatch_event_batch(
        &mut s,
        vec![mouse(MouseEventKind::Down(MouseButton::Left), 50, 15)]
    ));
    assert!(s.show_help);
    assert!(dispatch_event_batch(
        &mut s,
        vec![mouse(MouseEventKind::Down(MouseButton::Left), 2, 2)]
    ));
    assert!(!s.show_help);

    // Direct hover mutation while modal is open is cleared on on_mouse_move
    // and suppressed during render.
    s.hover = Some(crate::types::HoverTarget {
        flat_idx: 1,
        vis_line: 0,
    });
    s.show_help = true;
    let _ = s.render_to_buffer(100, 30);
    assert!(s.on_mouse_move(5, 10));
    assert!(s.hover.is_none());
}

#[test]
fn test_file_finder_page_home_end_empty_and_prerender_step() {
    let mut diff = String::new();
    for i in 0..10 {
        diff.push_str(&format!(
            "diff --git a/file_{i}.rs b/file_{i}.rs\nnew file mode 100644\n--- /dev/null\n+++ b/file_{i}.rs\n@@ -0,0 +1 @@\n+let v = {i};\n"
        ));
    }
    let out = diffuse_core::pipeline::run_pipeline_full(
        &diff,
        None,
        None,
        diffuse_core::pipeline::PipelineOptions::default(),
    );
    let mut s = AppState::new(
        out,
        "repo".into(),
        unique_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    s.open_file_finder();
    assert_eq!(s.file_finder.as_ref().unwrap().hit_map.max_visible, 0);

    // Pre-render fallback uses step 4 for PageDown / Ctrl+d / PageUp / Ctrl+u.
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE)),
    );
    assert_eq!(s.file_finder.as_ref().unwrap().selected_idx, 4);
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL)),
    );
    assert_eq!(s.file_finder.as_ref().unwrap().selected_idx, 8);
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE)),
    );
    assert_eq!(s.file_finder.as_ref().unwrap().selected_idx, 4);
    handle_event(
        &mut s,
        Event::Key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL)),
    );
    assert_eq!(s.file_finder.as_ref().unwrap().selected_idx, 0);

    // Empty match list: all jump keys are safe no-ops.
    let files = s.active_output().files.clone();
    {
        let f = s.file_finder.as_mut().unwrap();
        f.query = "zzzz_no_match".into();
        f.update_matches(&files);
        assert!(f.matches.is_empty());
    }
    for (code, mods) in [
        (KeyCode::PageDown, KeyModifiers::NONE),
        (KeyCode::PageUp, KeyModifiers::NONE),
        (KeyCode::Char('d'), KeyModifiers::CONTROL),
        (KeyCode::Char('u'), KeyModifiers::CONTROL),
        (KeyCode::Home, KeyModifiers::NONE),
        (KeyCode::End, KeyModifiers::NONE),
    ] {
        handle_event(&mut s, Event::Key(KeyEvent::new(code, mods)));
        assert_eq!(s.file_finder.as_ref().unwrap().selected_idx, 0);
    }
}

#[test]
fn test_side_by_side_collapsed_file_header_deduplicated_and_no_phantom_right_caret() {
    let mut s = state_with_rows().with_side_by_side(true);
    let width = 160u16;
    let height = 20u16;
    let mouse = |kind: MouseEventKind, col: u16, row: u16| {
        Event::Mouse(MouseEvent {
            kind,
            column: col,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };
    let row_text = |st: &mut AppState, row: u16| -> String {
        let buf = st.render_to_buffer(width, height);
        (0..width)
            .map(|x| buf[(x, row)].symbol())
            .collect::<String>()
    };

    // Expanded state: header appears in both panes separated by '│'.
    let expanded_row = row_text(&mut s, 2);
    assert!(
        expanded_row.contains('│'),
        "expected split divider in expanded header: {expanded_row:?}"
    );
    let filename = s.active_output().files[0]
        .path
        .to_string_lossy()
        .into_owned();
    assert_eq!(expanded_row.matches(&filename).count(), 2);

    // Compute the exact right-pane caret column for the expanded file header.
    let cw = s.effective_content_width();
    let f = &s.active_output().files[0];
    let txt = crate::view::diff_grid::file_header_text_with_prefix(f, s.file_badge(0), false, None);
    let header_w = diffuse_render::width::display_width(&txt);
    let (left_w, _) = diffuse_render::split_header_pane_widths(cw, header_w)
        .expect("expanded header must fit in split panes at width 160");
    let right_caret_col =
        (s.last_diff_x + left_w + 1 + crate::view::diff_grid::FILE_HEADER_INDICATOR_COL) as u16;
    let left_caret_col = (s.last_diff_x + crate::view::diff_grid::FILE_HEADER_INDICATOR_COL) as u16;

    // Clicking the right-pane caret collapses the file.
    assert!(dispatch_event_batch(
        &mut s,
        vec![mouse(
            MouseEventKind::Down(MouseButton::Left),
            right_caret_col,
            2
        )]
    ));
    assert!(s.collapsed_files.contains(&0));

    // Collapsed state: header is deduplicated (no '│', single filename).
    let collapsed_row = row_text(&mut s, 2);
    assert!(
        !collapsed_row.contains('│'),
        "collapsed file header must not duplicate across panes: {collapsed_row:?}"
    );
    assert_eq!(collapsed_row.matches(&filename).count(), 1);

    // Clicking the former right-pane caret column must NOT toggle expand.
    let _ = dispatch_event_batch(
        &mut s,
        vec![mouse(
            MouseEventKind::Down(MouseButton::Left),
            right_caret_col,
            2,
        )],
    );
    assert!(
        s.collapsed_files.contains(&0),
        "former right-pane caret must not be a phantom hit target when collapsed"
    );

    // Clicking the left-pane caret expands the file again.
    assert!(dispatch_event_batch(
        &mut s,
        vec![mouse(
            MouseEventKind::Down(MouseButton::Left),
            left_caret_col,
            2
        )]
    ));
    assert!(!s.collapsed_files.contains(&0));
}

#[test]
fn test_file_header_double_click_toggles_collapse_while_caret_is_single_click() {
    let mut s = state_with_rows();
    let width = 160u16;
    let height = 20u16;
    let mouse = |kind: MouseEventKind, col: u16, row: u16| {
        Event::Mouse(MouseEvent {
            kind,
            column: col,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };
    let shift_mouse = |kind: MouseEventKind, col: u16, row: u16| {
        Event::Mouse(MouseEvent {
            kind,
            column: col,
            row,
            modifiers: KeyModifiers::SHIFT,
        })
    };
    let _ = s.render_to_buffer(width, height);
    let header_row = 2u16;
    let non_caret_col = (s.last_diff_x + 15) as u16;
    let caret_col = (s.last_diff_x + crate::view::diff_grid::FILE_HEADER_INDICATOR_COL) as u16;

    // 1. Single click on non-caret header selects the row without collapsing.
    s.row_idx = 1;
    assert!(dispatch_event_batch(
        &mut s,
        vec![mouse(
            MouseEventKind::Down(MouseButton::Left),
            non_caret_col,
            header_row
        )]
    ));
    assert_eq!(s.row_idx, 0);
    assert!(!s.collapsed_files.contains(&0));

    // 2. Second click within MULTI_CLICK_TIMEOUT collapses the file.
    assert!(dispatch_event_batch(
        &mut s,
        vec![mouse(
            MouseEventKind::Down(MouseButton::Left),
            non_caret_col,
            header_row
        )]
    ));
    assert!(s.collapsed_files.contains(&0));

    // 3. Third click starts a fresh streak (stays collapsed); fourth click expands.
    assert!(dispatch_event_batch(
        &mut s,
        vec![mouse(
            MouseEventKind::Down(MouseButton::Left),
            non_caret_col,
            header_row
        )]
    ));
    assert!(s.collapsed_files.contains(&0));
    assert!(dispatch_event_batch(
        &mut s,
        vec![mouse(
            MouseEventKind::Down(MouseButton::Left),
            non_caret_col,
            header_row
        )]
    ));
    assert!(!s.collapsed_files.contains(&0));

    // 4. Slow clicks past MULTI_CLICK_TIMEOUT do not toggle.
    assert!(dispatch_event_batch(
        &mut s,
        vec![mouse(
            MouseEventKind::Down(MouseButton::Left),
            non_caret_col,
            header_row
        )]
    ));
    s.clicks.last.as_mut().unwrap().at -=
        crate::app::MULTI_CLICK_TIMEOUT + std::time::Duration::from_millis(50);
    assert!(dispatch_event_batch(
        &mut s,
        vec![mouse(
            MouseEventKind::Down(MouseButton::Left),
            non_caret_col,
            header_row
        )]
    ));
    assert!(!s.collapsed_files.contains(&0));

    // 5. Caret remains single-click (collapses then expands immediately).
    assert!(dispatch_event_batch(
        &mut s,
        vec![mouse(
            MouseEventKind::Down(MouseButton::Left),
            caret_col,
            header_row
        )]
    ));
    assert!(s.collapsed_files.contains(&0));
    assert!(dispatch_event_batch(
        &mut s,
        vec![mouse(
            MouseEventKind::Down(MouseButton::Left),
            caret_col,
            header_row
        )]
    ));
    assert!(!s.collapsed_files.contains(&0));

    // 6. Side-by-side expanded right-pane non-caret header double-click collapses.
    let mut sbs = state_with_rows().with_side_by_side(true);
    let _ = sbs.render_to_buffer(width, height);
    let cw = sbs.effective_content_width();
    let f = &sbs.active_output().files[0];
    let txt =
        crate::view::diff_grid::file_header_text_with_prefix(f, sbs.file_badge(0), false, None);
    let header_w = diffuse_render::width::display_width(&txt);
    let (left_w, _) = diffuse_render::split_header_pane_widths(cw, header_w).unwrap();
    let right_non_caret = (sbs.last_diff_x + left_w + 1 + 15) as u16;
    assert!(dispatch_event_batch(
        &mut sbs,
        vec![mouse(
            MouseEventKind::Down(MouseButton::Left),
            right_non_caret,
            header_row
        )]
    ));
    assert!(!sbs.collapsed_files.contains(&0));
    assert!(dispatch_event_batch(
        &mut sbs,
        vec![mouse(
            MouseEventKind::Down(MouseButton::Left),
            right_non_caret,
            header_row
        )]
    ));
    assert!(sbs.collapsed_files.contains(&0));

    // 7a. Shift-clicking header twice does not toggle collapse.
    let mut sh = state_with_rows();
    let _ = sh.render_to_buffer(width, height);
    for _ in 0..2 {
        assert!(dispatch_event_batch(
            &mut sh,
            vec![shift_mouse(
                MouseEventKind::Down(MouseButton::Left),
                non_caret_col,
                header_row
            )]
        ));
    }
    assert!(!sh.collapsed_files.contains(&0));

    // 7b. Double-clicking a file-level note callout attached below the header does not toggle.
    let mut noted = state_with_rows();
    let note_file = noted.active_output().files[0].path.clone();
    noted.notes.add(
        "",
        diffuse_core::notes::ReviewNote {
            id: "file-note-1".into(),
            file: note_file,
            location: diffuse_core::notes::NoteLocation::File,
            text: "file level note".into(),
            created_at: 1,
            content_hash: None,
            status: diffuse_core::notes::NoteStatus::Open,
            original_source_rows: Vec::new(),
        },
    );
    noted.sync_all_notes();
    let _ = noted.render_to_buffer(width, height);
    let note_row = header_row + 1;
    for _ in 0..2 {
        let _ = dispatch_event_batch(
            &mut noted,
            vec![mouse(
                MouseEventKind::Down(MouseButton::Left),
                non_caret_col,
                note_row,
            )],
        );
    }
    assert!(!noted.collapsed_files.contains(&0));

    // 7c. Double-clicking a binary file header does not expand/toggle it.
    let mut bin = state_with_rows();
    bin.base_output.files[0].is_binary = true;
    bin.collapsed_files.insert(0);
    let _ = bin.render_to_buffer(width, height);
    for _ in 0..2 {
        let _ = dispatch_event_batch(
            &mut bin,
            vec![mouse(
                MouseEventKind::Down(MouseButton::Left),
                non_caret_col,
                header_row,
            )],
        );
    }
    assert!(bin.collapsed_files.contains(&0));
}

#[test]
fn test_push_coalesced_event_keeps_latest_mouse_pixel_drag() {
    let mut batch = Vec::new();
    let drag_px = |y_px: u16| {
        Event::MousePixel(
            MouseEvent {
                kind: MouseEventKind::Drag(MouseButton::Left),
                column: 79,
                row: 0,
                modifiers: KeyModifiers::NONE,
            },
            PixelY {
                y_px,
                pixel_height: 480,
            },
        )
    };
    push_coalesced_event(&mut batch, drag_px(4));
    push_coalesced_event(&mut batch, drag_px(12));
    assert_eq!(batch.len(), 1);
    assert_eq!(
        batch[0].mouse_parts().and_then(|(_, py)| py),
        Some(PixelY {
            y_px: 12,
            pixel_height: 480,
        })
    );
}
