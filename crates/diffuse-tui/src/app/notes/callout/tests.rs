use super::super::tests::{multi_file_output, row_at_new, sample_output};
use crate::{
    app::{AppState, temp_notes_path},
    core::notes::{LineHash, NoteStatus, ReviewNote, add_note},
};

#[test]
fn test_note_callouts_render_across_all_files_and_banners() {
    let notes_file = tempfile::NamedTempFile::new().unwrap();
    let notes_path = notes_file.path().to_path_buf();
    let mut state = AppState::new(
        multi_file_output(),
        "test_repo".into(),
        notes_path,
        crate::render::DiffuseTheme::dark(),
    );

    // Initial cursor is on file 0 (first.rs)
    assert_eq!(state.current_file_idx(), 0);

    let banner_1 = state.first_row_of_file(1);

    // Add unanchored note to second.rs (file 1)
    add_note(
        &mut state.notes,
        "test_repo",
        "",
        ReviewNote {
            id: "note-file-1".into(),
            file: "second.rs".into(),
            location: crate::core::notes::NoteLocation::line(
                crate::core::notes::DiffCoord::new_side(999),
            ),
            text: "second file banner note".into(),
            created_at: 200,
            content_hash: None,
            ..Default::default()
        },
    );
    state.sync_all_notes();

    // Callouts must include banner_1 even when cursor is on file 0!
    let callouts = state.note_callouts(100);
    assert!(
        callouts.contains_key(&banner_1),
        "note on second.rs must be attached to second.rs file banner (index {banner_1}), even when cursor is on file 0"
    );
    assert_eq!(callouts.get(&banner_1).unwrap().len(), 1);
    assert!(
        callouts.get(&banner_1).unwrap()[0]
            .to_string()
            .contains("second file banner note")
    );

    // Rendering a frame that includes second.rs file banner must show the
    // callout
    let frame = state.render_frame(100, 30);
    assert!(
        frame.contains("second file banner note"),
        "frame must render banner note on second.rs: {:.300}",
        frame
    );
}

#[test]
fn test_note_callouts_on_collapsed_file_render_on_banner() {
    let notes_file = tempfile::NamedTempFile::new().unwrap();
    let notes_path = notes_file.path().to_path_buf();
    let mut state = AppState::new(
        multi_file_output(),
        "test_repo".into(),
        notes_path,
        crate::render::DiffuseTheme::dark(),
    );

    let anchor_row = row_at_new(&state, 1, 2).clone();
    let coord = crate::core::notes::DiffCoord::from_row(&anchor_row).unwrap();
    add_note(
        &mut state.notes,
        "test_repo",
        "",
        ReviewNote {
            id: "inline-note-file-1".into(),
            file: "second.rs".into(),
            location: crate::core::notes::NoteLocation::Line { coord },
            text: "inline note on second.rs".into(),
            created_at: 201,
            content_hash: LineHash::of_rows(std::slice::from_ref(&anchor_row)),
            original_source_rows: vec![anchor_row],
            ..Default::default()
        },
    );
    state.sync_all_notes();

    let banner_1 = state.first_row_of_file(1);
    let callouts_expanded = state.note_callouts(100);
    assert!(
        !callouts_expanded.contains_key(&banner_1),
        "when expanded and cleanly anchored, note should not be on the banner"
    );

    // Collapse file 1 -> note anchors to file 1's banner because hunk rows are
    // absent from flat
    state.toggle_file_collapse(1);
    let banner_1_collapsed = state.first_row_of_file(1);
    let callouts_collapsed = state.note_callouts(100);
    assert!(
        callouts_collapsed.contains_key(&banner_1_collapsed),
        "when collapsed, cleanly anchored note must display attached to the file banner"
    );

    let frame = state.render_frame(100, 30);
    assert!(
        frame.contains("inline note on second.rs"),
        "frame must render the note on the collapsed banner: {:.300}",
        frame
    );
}

#[test]
fn test_note_callouts_full_markdown_multiline_and_wrap() {
    let notes_file = tempfile::NamedTempFile::new().unwrap();
    let notes_path = notes_file.path().to_path_buf();
    let mut state = AppState::new(
        multi_file_output(),
        "test_repo".into(),
        notes_path,
        crate::render::DiffuseTheme::dark(),
    );

    let note_text = "Test *Markdown* **formatting:**\n\n`this is a code span` with a comment.\n\n* List item one\n* List item two with a very long line that should certainly wrap when the terminal width is constrained\n\n```bash\nif [ -f hello.txt ]; then\n  cat hello.txt\nfi\n```";

    let banner_idx = state.first_row_of_file(0);
    add_note(
        &mut state.notes,
        "test_repo",
        "",
        ReviewNote {
            id: "md-note".into(),
            file: "first.rs".into(),
            location: crate::core::notes::NoteLocation::line(
                crate::core::notes::DiffCoord::new_side(9999),
            ),
            text: note_text.into(),
            created_at: 300,
            content_hash: None,
            ..Default::default()
        },
    );
    state.sync_all_notes();

    // Callouts at content_width = 50:
    // text_cols = 50 - 8 = 42 columns.
    let callouts = state.note_callouts(50);
    let note_lines = callouts
        .get(&banner_idx)
        .expect("must have callout on file banner");

    // Must have multiple lines
    assert!(
        note_lines.len() > 10,
        "note must expand into multiple visual lines: found {}",
        note_lines.len()
    );

    // First line must start with the 💬 icon, markers rendered away.
    let clean_first = note_lines[0].to_string();
    assert_eq!(
        clean_first, "▌███ 💬 Test Markdown formatting:",
        "first line must have correct prefix and content: {}",
        clean_first
    );

    // Bullets draw as • instead of source dashes.
    assert!(
        note_lines
            .iter()
            .any(|l| l.to_string() == "▌███ │  • List item one"),
        "must render bullet list items: {:?}",
        note_lines.iter().map(|l| l.to_string()).collect::<Vec<_>>()
    );

    // Continuation lines must start with the gutter line (│)
    for (i, line) in note_lines
        .iter()
        .enumerate()
        .skip(1)
        .take(note_lines.len() - 2)
    {
        let clean = line.to_string();
        assert!(
            clean.starts_with("▌███ │  "),
            "continuation line {i} must be indented with gutter line: {line:?}"
        );
    }

    // Last line must start with the final corner (╰, no dash).
    if let Some(last) = note_lines.last() {
        let clean = last.to_string();
        assert!(
            clean.starts_with("▌███ ╰  "),
            "last line must start with final corner: {last:?}"
        );
    }

    // Check code fence syntax styling
    let bash_line = note_lines
        .iter()
        .find(|l| l.to_string().contains("cat hello.txt"))
        .expect("must find bash fence line");
    assert!(
        bash_line.to_string().contains("cat"),
        "bash fence line must contain cat: {}",
        bash_line
    );

    // Ensure render_frame works cleanly without visual overflow or panic
    let frame = state.render_frame(50, 40);
    assert!(
        crate::render::strip_ansi(&frame).contains("Test"),
        "rendered frame must contain note content"
    );
    assert!(
        crate::render::strip_ansi(&frame).contains("cat hello.txt"),
        "rendered frame must contain code fence content"
    );
}

#[test]
fn test_note_callout_gutter_band_and_terminal_line() {
    let notes_file = tempfile::NamedTempFile::new().unwrap();
    let notes_path = notes_file.path().to_path_buf();
    let mut state = AppState::new(
        multi_file_output(),
        "test_repo".into(),
        notes_path,
        crate::render::DiffuseTheme::dark(),
    );
    let banner_idx = state.first_row_of_file(0);

    add_note(
        &mut state.notes,
        "test_repo",
        "",
        ReviewNote {
            id: "gutter-note".into(),
            file: "first.rs".into(),
            location: crate::core::notes::NoteLocation::line(
                crate::core::notes::DiffCoord::new_side(9999),
            ),
            text: "This is\na 4-line\nnote:\n`let a = 17;`".into(),
            created_at: 301,
            content_hash: None,
            ..Default::default()
        },
    );
    state.sync_all_notes();

    let callouts = state.note_callouts(80);
    let note_lines = callouts
        .get(&banner_idx)
        .expect("must have callout on file banner");
    // Soft-wrapped source lines join into one reflowed paragraph (no blank
    // source lines): "This is a 4-line note: let a = 17;" fits text_cols =
    // 80 - 8 = 72 on a single visual line, code span without backticks.
    assert_eq!(note_lines.len(), 1);

    let amber = crate::view::to_color(crate::render::Color::Rgb(250, 75, 40));
    let yellow = crate::view::to_color(crate::render::Color::Rgb(220, 220, 20));
    let note_bg = crate::view::to_color(crate::render::Color::Fixed(234));
    let white = crate::view::to_color(crate::render::Color::Fixed(255));
    // Legacy note-tint background guard (Rgb(76, 64, 20)); the cursor-tiered
    // schema dropped the unconsumed tint slot.
    let muted = crate::view::to_color(crate::render::Color::Rgb(76, 64, 20));
    for line in note_lines {
        assert!(
            line.spans.iter().all(|s| s.style.bg == Some(note_bg)),
            "note background must cover the whole line: {line:?}"
        );
        assert_eq!(
            line.spans[0].content.as_ref(),
            "▌",
            "note stripe must lead the line: {line:?}"
        );
        assert_eq!(
            line.spans[0].style.fg,
            Some(amber),
            "note stripe must be amber: {line:?}"
        );
        assert!(
            line.spans
                .iter()
                .any(|s| s.content.as_ref() == "███" && s.style.fg == Some(yellow)),
            "note gutter must use filled yellow blocks: {line:?}"
        );
        assert!(
            line.spans.iter().all(|s| s.style.bg != Some(muted)),
            "note content must not use the muted note background: {line:?}"
        );
    }
    assert!(
        note_lines[0]
            .spans
            .iter()
            .any(|s| s.content.contains("💬") && s.style.fg == Some(white)),
        "speech bubble must be pure white: {:?}",
        note_lines[0]
    );

    let plain: Vec<_> = note_lines.iter().map(|line| line.to_string()).collect();
    assert_eq!(
        plain[0].trim_end(),
        "▌███ 💬 This is a 4-line note: let a = 17;"
    );
    assert_eq!(crate::render::display_width(&plain[0]), 80);
}

#[test]
fn test_note_callout_empty_text_renders_one_line() {
    let notes_file = tempfile::NamedTempFile::new().unwrap();
    let notes_path = notes_file.path().to_path_buf();
    let mut state = AppState::new(
        multi_file_output(),
        "test_repo".into(),
        notes_path,
        crate::render::DiffuseTheme::dark(),
    );
    let banner_idx = state.first_row_of_file(0);

    add_note(
        &mut state.notes,
        "test_repo",
        "",
        ReviewNote {
            id: "empty-note".into(),
            file: "first.rs".into(),
            location: crate::core::notes::NoteLocation::line(
                crate::core::notes::DiffCoord::new_side(9999),
            ),
            text: String::new(),
            created_at: 302,
            content_hash: None,
            ..Default::default()
        },
    );
    state.sync_all_notes();

    let callouts = state.note_callouts(80);
    let note_lines = callouts
        .get(&banner_idx)
        .expect("must have callout on file banner");
    assert_eq!(note_lines.len(), 1);
}

#[test]
fn test_note_callout_long_line_wrapping() {
    let notes_file = tempfile::NamedTempFile::new().unwrap();
    let notes_path = notes_file.path().to_path_buf();
    let mut state = AppState::new(
        multi_file_output(),
        "test_repo".into(),
        notes_path,
        crate::render::DiffuseTheme::dark(),
    );
    let banner_idx = state.first_row_of_file(0);

    // A very long single line that will exceed the gutter + text_cols at
    // content_width = 50
    let long_line = "a".repeat(120);
    let note_text = format!("Short line\n{long_line}\nAnother line");

    add_note(
        &mut state.notes,
        "test_repo",
        "",
        ReviewNote {
            id: "wrap-test".into(),
            file: "first.rs".into(),
            location: crate::core::notes::NoteLocation::line(
                crate::core::notes::DiffCoord::new_side(9999),
            ),
            text: note_text,
            created_at: 400,
            content_hash: None,
            ..Default::default()
        },
    );
    state.sync_all_notes();

    let content_width = 50;
    let callouts = state.note_callouts(content_width);
    let note_lines = callouts
        .get(&banner_idx)
        .expect("must have callout on file banner");

    // Verify every rendered line fits within the content_width (including
    // gutter)
    for line in note_lines {
        let visual_width = line.width();
        assert!(
            visual_width <= content_width,
            "line exceeds content_width: {} > {}: {:?}",
            visual_width,
            content_width,
            line
        );
    }

    // The long line should be split into at least two visual segments
    assert!(
        note_lines.len() >= 4,
        "expected wrapping to produce multiple lines, got {}",
        note_lines.len()
    );
}

#[test]
fn test_table_note_width_at_narrow_content_width() {
    let notes_file = tempfile::NamedTempFile::new().unwrap();
    let notes_path = notes_file.path().to_path_buf();
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        notes_path,
        crate::render::DiffuseTheme::dark(),
    );
    let banner_idx = state.first_row_of_file(0);
    let table = "| State & Style | Alignment & Code | Metrics | Long Tokens & Wrapping |\n| :--- | :---: | ---: | :--- |\n| ✅ **Ready** | `cargo test` | 100.0% | Normal text with multiple wrapped words |\n| 🔄 *Active* | [diffuse](https://diffuse.rs) | +42 ms | Supercalifragilisticexpialidocious |\n| ⬜ Pending | ~~deprecated~~ | $1,234.56 | `diffuse::render::terminal::wrap_cell` |\n| 🦀 **Mixed** 🚀 | *italic* & **bold** | -99 | **Bold across multiple lines when squashed** |\n| ⚠️ Warning | | 0.00 | Unicode: 👩‍💻 and 🇩🇪 |";
    add_note(
        &mut state.notes,
        "test_repo",
        "",
        ReviewNote {
            id: "table-note".into(),
            file: "filesystem.rs".into(),
            location: crate::core::notes::NoteLocation::line(
                crate::core::notes::DiffCoord::new_side(1025),
            ),
            text: table.to_string(),
            created_at: 0,
            content_hash: None,
            ..Default::default()
        },
    );
    state.sync_all_notes();

    let content_width = 49;
    let callouts = state.note_callouts(content_width);
    let note_lines = callouts
        .get(&banner_idx)
        .expect("must have callout on file banner");

    for (i, line) in note_lines.iter().enumerate() {
        let visual_width = line.width();
        assert!(
            visual_width <= content_width,
            "line {i} exceeds content_width: {visual_width} > {content_width}: {line:?}"
        );
    }
}

#[test]
fn test_note_block_lines_focus_highlights_stripe_and_cursor() {
    use crate::render::{Cursor, DiffKind};
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.note_draft = Some("- First line\n- Second line\n- Third line".into());
    state.commit_note_draft().expect("note commit must succeed");
    let target = state
        .note_callouts(80)
        .keys()
        .next()
        .copied()
        .expect("note must attach to a row");
    let theme = crate::render::DiffuseTheme::dark();
    let cyan = crate::view::to_color(crate::render::Color::Fixed(81));
    let note_bg = crate::view::to_color(crate::render::Color::Fixed(234));
    let cursor_bg = crate::view::to_color(theme.palette[Cursor::Row][DiffKind::Ctx].surface.bg);

    // Cursor on the middle line: every line takes the active cyan stripe,
    // only the cursor line takes the cursor background.
    let focused = state.note_block_lines(
        target,
        80,
        Some(crate::app::notes::NoteRowFocus {
            note_idx: 0,
            line_idx: 1,
        }),
    );
    assert_eq!(focused.len(), 3);
    for (i, line) in focused.iter().enumerate() {
        assert_eq!(
            line.spans[0].style.fg,
            Some(cyan),
            "line {i} stripe must switch to active cyan"
        );
        let bg = if i == 1 { cursor_bg } else { note_bg };
        assert!(
            line.spans.iter().all(|s| s.style.bg == Some(bg)),
            "line {i} background must follow the cursor line"
        );
    }
    assert!(
        focused[1].to_string().contains('│'),
        "must preserve connector │"
    );
    assert!(
        focused[2].to_string().contains('╰'),
        "must preserve final corner ╰"
    );

    // Unknown note index: no focus applied, the status stripe is kept.
    let quiet = state.note_block_lines(
        target,
        80,
        Some(crate::app::notes::NoteRowFocus {
            note_idx: 7,
            line_idx: 0,
        }),
    );
    let open = crate::view::to_color(crate::render::Color::Rgb(250, 75, 40));
    assert!(
        quiet.iter().all(|l| l.spans[0].style.fg == Some(open)),
        "unfocused block must keep the status stripe"
    );
}

#[test]
fn test_note_block_lines_focus_preserves_status_glyphs() {
    use crate::render::{Cursor, DiffKind};
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.show_resolved_notes = true;
    for (id, status, text) in [
        (
            "prog-note",
            NoteStatus::InProgress,
            "- Line one\n- Line two\n- Line three",
        ),
        ("res-note", NoteStatus::Resolved, "- Res one\n- Res two"),
    ] {
        add_note(
            &mut state.notes,
            "test_repo",
            "",
            ReviewNote {
                id: id.into(),
                file: "filesystem.rs".into(),
                location: crate::core::notes::NoteLocation::line(
                    crate::core::notes::DiffCoord::new_side(9999),
                ),
                text: text.into(),
                status,
                created_at: 400,
                content_hash: None,
                ..Default::default()
            },
        );
    }
    state.sync_all_notes();
    let target = state.first_row_of_file(0);
    let theme = crate::render::DiffuseTheme::dark();
    let cyan = crate::view::to_color(crate::render::Color::Fixed(81));
    let cursor_bg = crate::view::to_color(theme.palette[Cursor::Row][DiffKind::Ctx].surface.bg);

    // Focus the in-progress note: cyan stripe plus cursor background on
    // the cursor line, status glyph preserved.
    let focused = state.note_block_lines(
        target,
        80,
        Some(crate::app::notes::NoteRowFocus {
            note_idx: 0,
            line_idx: 0,
        }),
    );
    // Both unanchored notes share the banner row: 3 in-progress lines
    // plus 2 resolved lines.
    assert_eq!(focused.len(), 5);
    assert_eq!(focused[0].spans[0].style.fg, Some(cyan));
    assert!(
        focused[0]
            .spans
            .iter()
            .all(|s| s.style.bg == Some(cursor_bg)),
        "current line receives the cursor background"
    );
    assert!(
        focused[0].to_string().contains("🔄"),
        "must preserve InProgress 🔄 glyph"
    );
    assert!(
        focused[1].to_string().contains('│'),
        "must preserve connector │"
    );
    assert!(
        focused[2].to_string().contains('╰'),
        "must preserve connector ╰"
    );

    // Focus the resolved note instead: its ✅ glyph survives the focus.
    let focused_res = state.note_block_lines(
        target,
        80,
        Some(crate::app::notes::NoteRowFocus {
            note_idx: 1,
            line_idx: 0,
        }),
    );
    assert!(focused_res.len() >= 3);
    let res_line = focused_res
        .iter()
        .find(|l| l.to_string().contains("✅"))
        .expect("resolved note line must render");
    assert_eq!(res_line.spans[0].style.fg, Some(cyan));
}

#[test]
fn test_multiline_note_stripe_entirely_cyan_when_cursor_on_any_line() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.note_draft = Some("- First line\n- Second line\n- Third line".into());
    state.commit_note_draft().expect("note commit must succeed");

    // Row 1 has: vis_line 0 = hunk div, vis_line 1 = code seg,
    // vis_line 2 = note line 0, 3 = note line 1, 4 = note line 2
    state.row_idx = 1;
    state.vis_line = 3; // hover cursor on the middle line of the note

    let frame = state.render_frame(80, 20);
    let cyan_count = frame.matches("\x1b[38;5;81m").count();
    assert_eq!(
        cyan_count, 3,
        "all 3 lines of the focused note must have cyan stripe, got {cyan_count}"
    );

    // The current line of the note must have the cursor background 237
    // highlight
    assert!(
        frame.contains("\x1b[48;5;237m"),
        "current line of note must receive cursor background 237"
    );
}

#[test]
fn test_sticky_banner_note_scrolls_line_by_line_beneath_sticky_header() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    let banner_idx = state.first_row_of_file(state.current_file_idx());
    let file = state.base_output.files[state.current_file_idx()]
        .path
        .clone();

    // Add a multi-line note on the banner (unanchored)
    let note = ReviewNote {
        id: "banner-multi".into(),
        file: file.clone(),
        location: crate::core::notes::NoteLocation::line(
            crate::core::notes::DiffCoord::new_side(9999),
        ),
        text: "Ambiguity guard test: line content matches but chunk is not unique across the file. The uniqueness check prevents false re-anchoring and safely places the note onto the file header banner.".into(),
        created_at: 100,
        ..Default::default()
    };
    add_note(&mut state.notes, "test_repo", "", note);
    state.bump_notes();

    let callouts = state.note_callouts(80);
    assert!(callouts.contains_key(&banner_idx));
    let note_lines = callouts.get(&banner_idx).unwrap();
    assert!(
        note_lines.len() >= 3,
        "must render into multiple callout lines: got {}",
        note_lines.len()
    );

    // At scroll = 0, screen row 0 is the file banner.
    // Screen row 1 is line 0 of the note ("Ambiguity guard test").
    // Screen row 2 is line 1 of the note ("uniqueness check").
    state.scroll = 0;
    let (lines_0, _, _, _, _) = state.render_diff_viewport_lines(80, 10, 10);
    assert!(
        lines_0[0].to_string().contains("━━━━"),
        "row 0 must be file banner"
    );
    assert!(
        lines_0[1].to_string().contains("Ambiguity guard test"),
        "row 1 must be note line 0, got: {:?}",
        lines_0[1]
    );
    assert!(
        lines_0[2].to_string().contains("uniqueness check"),
        "row 2 must be note line 1, got: {:?}",
        lines_0[2]
    );

    // Now scroll down by 1 line (scroll = 1):
    // Sticky banner activates on row 0.
    // Note line 0 scrolls under the sticky banner.
    // Screen row 1 must smoothly show note line 1 ("uniqueness check")!
    state.scroll = 1;
    let (lines_1, _, _, _, _) = state.render_diff_viewport_lines(80, 10, 10);
    assert!(
        lines_1[0].to_string().contains("━━━━"),
        "row 0 must be sticky banner"
    );
    assert!(
        lines_1[1].to_string().contains("uniqueness check"),
        "row 1 must smoothly show note line 1 beneath the sticky header, got: {:?}",
        lines_1[1]
    );

    // Scroll down by 2 lines (scroll = 2):
    // Screen row 1 must smoothly show note line 2 ("places the note")!
    state.scroll = 2;
    let (lines_2, _, _, _, _) = state.render_diff_viewport_lines(80, 10, 10);
    assert!(
        lines_2[0].to_string().contains("━━━━"),
        "row 0 must be sticky banner"
    );
    assert!(
        lines_2[1].to_string().contains("places the note"),
        "row 1 must smoothly show note line 2 beneath the sticky header, got: {:?}",
        lines_2[1]
    );
}
