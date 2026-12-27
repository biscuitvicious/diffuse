use super::super::tests::sample_output;
use crate::{
    app::{AppState, temp_notes_path},
    core::notes::{NoteStatus, ReviewNote, add_note, notes_for_file},
};

#[test]
fn test_targeted_note_deletion_multiple_notes_on_same_row() {
    let notes_file = tempfile::NamedTempFile::new().unwrap();
    let notes_path = notes_file.path().to_path_buf();
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        notes_path,
        crate::render::DiffuseTheme::dark(),
    );
    let file = state.current_file().unwrap().path.clone();

    // Commit two notes on the first code row
    state.note_draft = Some("First note".into());
    state.commit_note_draft().expect("note commit must succeed");
    state.note_draft = Some("Second note".into());
    state.commit_note_draft().expect("note commit must succeed");

    let note_row = 1;
    state.row_idx = note_row;
    let layout = state.note_callout_layout_for_row(note_row, 80);
    assert_eq!(layout.len(), 2, "both notes must be laid out");

    // The second note starts after the first note's visual lines
    // row 1 has: vis_line 0 = hunk divider, vis_line 1 = code segment
    let note2_vis_line = 1 + 1 + layout[0].1;
    state.vis_line = note2_vis_line;

    let target = state.visual_target_at(state.row_idx, state.vis_line);
    let note2_id = match target {
        Some(crate::app::notes::VisualTarget::Note { note, .. }) => {
            assert_eq!(note.text, "Second note");
            note.id.clone()
        }
        other => panic!(
            "expected VisualTarget::Note for second note, got {:?}",
            other
        ),
    };

    // Delete targeted note
    state.delete_note();

    let remaining: Vec<_> = notes_for_file(&state.notes, "test_repo", "", &file).collect();
    assert_eq!(remaining.len(), 1);
    assert_ne!(remaining[0].id, note2_id);
    assert_eq!(remaining[0].text, "First note");
}

#[test]
fn test_delete_note_disabled_on_diff_row_without_selection() {
    let notes_file = tempfile::NamedTempFile::new().unwrap();
    let notes_path = notes_file.path().to_path_buf();
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        notes_path,
        crate::render::DiffuseTheme::dark(),
    );
    let file = state.current_file().unwrap().path.clone();

    state.note_draft = Some("Keep me safe".into());
    state.commit_note_draft().expect("note commit must succeed");

    // Cursor is on row 1, vis_line 1 (code row, not the note)
    state.row_idx = 1;
    state.vis_line = 1;
    state.delete_note();

    assert_eq!(
        state.status_message.as_ref().map(|s| s.text.as_str()),
        Some("no note here")
    );
    let notes: Vec<_> = notes_for_file(&state.notes, "test_repo", "", &file).collect();
    assert_eq!(notes.len(), 1, "note must not be deleted from code line");
}

#[test]
fn test_note_status_cycling_open_progress_resolved() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.row_idx = 1;
    state.note_draft = Some("Cycle me".into());
    state.commit_note_draft().expect("note commit must succeed");

    let file_notes: Vec<_> =
        notes_for_file(&state.notes, "test_repo", "", "filesystem.rs").collect();
    assert_eq!(file_notes.len(), 1);
    assert_eq!(file_notes[0].status, NoteStatus::Open);
    assert_eq!(state.base_output.files[0].counts.notes, 1);
    assert_eq!(state.base_output.files[0].counts.in_progress_notes, 0);
    assert_eq!(state.base_output.files[0].counts.resolved_notes, 0);

    // Position cursor on the note
    state.vis_line = 2;

    // Cycle 1: Open -> InProgress
    let cycled = state.cycle_note_status();
    assert!(cycled);
    let n = notes_for_file(&state.notes, "test_repo", "", "filesystem.rs")
        .next()
        .unwrap();
    assert_eq!(n.status, NoteStatus::InProgress);
    assert_eq!(state.base_output.files[0].counts.notes, 0);
    assert_eq!(state.base_output.files[0].counts.in_progress_notes, 1);
    assert_eq!(state.base_output.files[0].counts.resolved_notes, 0);
    assert!(
        state
            .status_message
            .as_ref()
            .unwrap()
            .text
            .contains("in progress")
    );

    // Callouts reflect InProgress glyph
    let callouts = state.note_callouts(80);
    let note_rendered = &callouts.values().next().unwrap()[0];
    assert!(note_rendered.to_string().contains('🔄'));

    // Cycle 2: InProgress -> Resolved
    let cycled2 = state.cycle_note_status();
    assert!(cycled2);
    let n = notes_for_file(&state.notes, "test_repo", "", "filesystem.rs")
        .next()
        .unwrap();
    assert_eq!(n.status, NoteStatus::Resolved);
    assert_eq!(state.base_output.files[0].counts.notes, 0);
    assert_eq!(state.base_output.files[0].counts.in_progress_notes, 0);
    assert_eq!(state.base_output.files[0].counts.resolved_notes, 1);
    assert!(
        state
            .status_message
            .as_ref()
            .unwrap()
            .text
            .contains("resolved")
    );

    // Callouts hide resolved note by default
    let callouts_hidden = state.note_callouts(80);
    assert!(
        callouts_hidden.is_empty(),
        "resolved note must be hidden by default"
    );

    // Cycle 3: Resolved -> Open
    // Even when hidden in callouts, cycling while on coordinate still works
    let cycled3 = state.cycle_note_status();
    assert!(cycled3);
    let n = notes_for_file(&state.notes, "test_repo", "", "filesystem.rs")
        .next()
        .unwrap();
    assert_eq!(n.status, NoteStatus::Open);
    assert_eq!(state.base_output.files[0].counts.notes, 1);
    assert_eq!(state.base_output.files[0].counts.in_progress_notes, 0);
    assert_eq!(state.base_output.files[0].counts.resolved_notes, 0);
    assert!(state.status_message.as_ref().unwrap().text.contains("open"));

    let callouts_reopened = state.note_callouts(80);
    assert_eq!(callouts_reopened.len(), 1);
    assert!(
        callouts_reopened.values().next().unwrap()[0]
            .to_string()
            .contains('💬')
    );
}

#[test]
fn test_toggle_show_resolved_notes() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.row_idx = 1;
    state.note_draft = Some("Resolved note test".into());
    state.commit_note_draft().expect("note commit must succeed");

    // Mark resolved
    state.vis_line = 2;
    state.cycle_note_status(); // InProgress
    state.cycle_note_status(); // Resolved

    assert!(!state.show_resolved_notes);
    assert!(state.note_callouts(80).is_empty());

    // Toggle on
    state.toggle_show_resolved_notes();
    assert!(state.show_resolved_notes);
    let callouts = state.note_callouts(80);
    assert_eq!(callouts.len(), 1);
    assert!(
        callouts.values().next().unwrap()[0]
            .to_string()
            .contains('✅')
    );

    // Toggle off
    state.toggle_show_resolved_notes();
    assert!(!state.show_resolved_notes);
    assert!(state.note_callouts(80).is_empty());
}

#[test]
fn test_toggle_show_note_source() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    // Create an unanchored note on the banner (with original_source_rows)
    let banner_idx = state.first_row_of_file(state.current_file_idx());
    let file = state.base_output.files[state.current_file_idx()]
        .path
        .clone();
    let unanchored_note = ReviewNote {
        id: "unanchored-src-1".into(),
        file: file.clone(),
        location: crate::core::notes::NoteLocation::line(crate::core::notes::DiffCoord::new_side(
            9999,
        )),
        text: "Feedback on unanchored snippet".into(),
        created_at: 100,
        original_source_rows: vec![diffuse_core::wire::OutputRow {
            kind: diffuse_core::parse::RowKind::Add,
            mov_side: None,
            new_line: Some(9999),
            old_line: None,
            runs: vec![diffuse_core::wire::OutputRun::new(
                diffuse_core::merge::RunKind::Add,
                "let test_var = 123;".to_string(),
            )],
            wholesale: false,
            group: None,
        }],
        ..Default::default()
    };
    add_note(&mut state.notes, "test_repo", "", unanchored_note);
    state.bump_notes();

    let src = "let test_var = 123;";

    assert!(!state.show_note_source);
    let callouts_no_src = state.note_callouts(80);
    let lines_no_src = &callouts_no_src[&banner_idx];
    assert!(
        !lines_no_src
            .iter()
            .any(|l| l.to_string().contains(src.trim()))
    );
    assert!(
        lines_no_src
            .iter()
            .any(|l| l.to_string().contains("Feedback on unanchored snippet"))
    );

    // Toggle on
    state.toggle_show_note_source();
    assert!(state.show_note_source);
    let callouts_src = state.note_callouts(80);
    let lines_src = &callouts_src[&banner_idx];
    assert!(lines_src.iter().any(|l| l.to_string().contains(src.trim())));
    assert!(
        lines_src
            .iter()
            .any(|l| l.to_string().contains("Feedback on unanchored snippet"))
    );

    // Toggle off
    state.toggle_show_note_source();
    assert!(!state.show_note_source);
    let callouts_off = state.note_callouts(80);
    let lines_off = &callouts_off[&banner_idx];
    assert!(!lines_off.iter().any(|l| l.to_string().contains(src.trim())));
    assert!(
        lines_off
            .iter()
            .any(|l| l.to_string().contains("Feedback on unanchored snippet"))
    );
}

#[test]
fn test_show_source_only_on_unanchored_notes() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    let content_row = state
        .flat
        .iter()
        .position(|r| {
            state
                .row_of(r)
                .is_some_and(|row| !row.new_text().trim().is_empty())
        })
        .unwrap();
    state.row_idx = content_row;
    state.note_draft = Some("Anchored note".into());
    state.commit_note_draft().expect("note commit must succeed");

    // Also create an unanchored note on the banner (with original_source_rows)
    let banner_idx = state.first_row_of_file(state.current_file_idx());
    let file = state.base_output.files[state.current_file_idx()]
        .path
        .clone();
    let unanchored_note = ReviewNote {
        id: "unanchored-note-1".into(),
        file: file.clone(),
        location: crate::core::notes::NoteLocation::line(crate::core::notes::DiffCoord::new_side(
            9999,
        )),
        text: "Unanchored note on banner".into(),
        created_at: 200,
        original_source_rows: vec![diffuse_core::wire::OutputRow {
            kind: diffuse_core::parse::RowKind::Add,
            mov_side: None,
            new_line: Some(9999),
            old_line: None,
            runs: vec![diffuse_core::wire::OutputRun::new(
                diffuse_core::merge::RunKind::Add,
                "unanchored_original_code()".to_string(),
            )],
            wholesale: false,
            group: None,
        }],
        ..Default::default()
    };
    add_note(&mut state.notes, "test_repo", "", unanchored_note);
    state.bump_notes();

    // Toggle show_note_source on
    state.toggle_show_note_source();
    assert!(state.show_note_source);
    let callouts_on = state.note_callouts(80);

    // Anchored note at content_row must NOT display original source rows!
    let anchored_callout = &callouts_on[&content_row];
    let anchored_src = {
        let n = notes_for_file(&state.notes, "test_repo", "", &file)
            .find(|n| n.text == "Anchored note")
            .unwrap();
        n.original_source_rows[0].text()
    };
    assert!(
        !anchored_callout
            .iter()
            .any(|l| l.to_string().contains(anchored_src.trim())),
        "anchored notes must NEVER display source lines in the TUI even when show_note_source is on"
    );

    // Unanchored note at banner_idx MUST display original source rows *above*
    // the note callout!
    let banner_callout_on = &callouts_on[&banner_idx];
    let src_idx = banner_callout_on
        .iter()
        .position(|l| l.to_string().contains("unanchored_original_code()"))
        .expect("unanchored original code must be present");
    let note_idx = banner_callout_on
        .iter()
        .position(|l| l.to_string().contains("Unanchored note on banner"))
        .expect("note text must be present");
    assert!(
        src_idx < note_idx,
        "original source line (idx {src_idx}) must appear above the note callout (idx {note_idx})"
    );

    // Layout helper for row must also reflect this distinction
    let anchored_layout = state.note_callout_layout_for_row(content_row, 80);
    assert_eq!(anchored_layout.len(), 1);
    assert_eq!(
        anchored_layout[0].1, 1,
        "anchored note callout line count must not include source rows"
    );

    let banner_layout = state.note_callout_layout_for_row(banner_idx, 80);
    assert!(
        banner_layout
            .iter()
            .any(|(n, lines)| n.id == "unanchored-note-1" && *lines > 1),
        "unanchored note callout line count must include source rows when show_note_source is true"
    );
}

#[test]
fn test_event_keybindings_x_z_and_shift_s() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.row_idx = 1;
    state.note_draft = Some("Keybinding test".into());
    state.commit_note_draft().expect("note commit must succeed");

    // Position on note
    state.vis_line = 2;

    // Press 'x': cycle note status
    crate::event::handle_key_event(
        &mut state,
        KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE),
    );
    let n = notes_for_file(&state.notes, "test_repo", "", "filesystem.rs")
        .next()
        .unwrap();
    assert_eq!(n.status, NoteStatus::InProgress);

    // Press 'z': toggle show resolved notes
    assert!(!state.show_resolved_notes);
    crate::event::handle_key_event(
        &mut state,
        KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE),
    );
    assert!(state.show_resolved_notes);

    // Press 'S' (Shift+S): toggle show source lines
    assert!(!state.show_note_source);
    crate::event::handle_key_event(
        &mut state,
        KeyEvent::new(KeyCode::Char('S'), KeyModifiers::SHIFT),
    );
    assert!(state.show_note_source);
}
