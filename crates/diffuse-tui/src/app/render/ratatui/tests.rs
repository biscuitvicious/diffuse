use ratatui::{Terminal, backend::TestBackend};

use crate::{
    app::{AppState, temp_notes_path, tests::sample_output},
    command::TuiCommand,
    core::{PipelineOptions, pipeline::run_pipeline_full, wire::PipelineOutput},
};

#[test]
fn test_help_modal_toggles_and_renders() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    let plain = state.render_frame(100, 30);
    assert!(
        !plain.contains("KEY BINDINGS"),
        "help modal must be hidden by default"
    );

    state.show_help = true;
    let with_help = state.render_frame(100, 30);
    assert!(
        with_help.contains("KEY BINDINGS"),
        "help modal must render when enabled"
    );
    assert!(with_help.contains("page down"));
}

#[test]
fn test_scrollbar_column_spans_full_height() {
    // The bar column must run the whole terminal height, including the
    // header and ribbon rows — not just the viewport.
    let mut diff =
        String::from("diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,1 +1,60 @@\n-old\n");
    for i in 1..=60 {
        diff.push_str(&format!("+line {i}\n"));
    }
    let out = run_pipeline_full(&diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        out,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    let backend = TestBackend::new(80, 20);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|f| {
            state.render_ratatui_frame(f);
        })
        .unwrap();

    let buffer = terminal.backend().buffer();
    let mut thumb_rows = 0;
    for y in 0..20 {
        let sym = buffer[(79, y)].symbol();
        assert!(
            sym == "█" || sym == "│",
            "every screen row must carry the bar column, row {y} has {sym:?}"
        );
        if sym == "█" {
            thumb_rows += 1;
        }
    }
    assert!(
        thumb_rows >= 2,
        "thumb must be at least 2 rows high, got {thumb_rows}"
    );
}

#[test]
fn test_render_ratatui_frame_layout() {
    use ratatui::{Terminal, backend::TestBackend};

    let diff = r#"diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 fn hello() {
-    println!("old");
+    println!("new");
 }
"#;
    let out = run_pipeline_full(diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        out,
        "diffuse".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.set_status_message("Saved note".to_string(), true);

    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();

    terminal
        .draw(|f| {
            state.render_ratatui_frame(f);
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    // First line holds repo name and global counts; the file moved down.
    let mut line0 = String::new();
    for x in 0..80 {
        line0.push_str(buffer[(x, 0)].symbol());
    }
    assert!(line0.contains("diffuse"));
    assert!(!line0.contains("src/lib.rs"));

    // No separate message row: the message renders at the front of the
    // secondary bar at row 1, and the diff starts at row 2.
    let mut line1 = String::new();
    for x in 0..80 {
        line1.push_str(buffer[(x, 1)].symbol());
    }
    assert!(line1.contains("Saved note"));
    assert!(!line1.contains("hunk 1/1"));
    assert!(!line1.contains("file 1/1"));

    let mut line2 = String::new();
    for x in 0..80 {
        line2.push_str(buffer[(x, 2)].symbol());
    }
    assert!(!line2.contains("Saved note"));
    assert!(!line2.contains("hunk 1/1"));
    assert!(!line2.contains("file 1/1"));
    assert!(line2.contains("src/lib.rs") || line2.contains("fn hello()"));

    // Viewport area must contain diff grid lines (e.g. file header or hunk
    // content)
    let mut grid_text = String::new();
    for y in 2..21 {
        for x in 0..80 {
            grid_text.push_str(buffer[(x, y)].symbol());
        }
        grid_text.push('\n');
    }
    assert!(grid_text.contains("fn hello()") || grid_text.contains("src/lib.rs"));
}

#[test]
fn test_render_ratatui_frame_modals_overlay() {
    use ratatui::{Terminal, backend::TestBackend};

    let diff = r#"diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 fn hello() {
-    println!("old");
+    println!("new");
 }
"#;
    let out = run_pipeline_full(diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        out,
        "diffuse".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    // 1. Help Modal Active
    state.show_help = true;
    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();

    terminal
        .draw(|f| {
            state.render_ratatui_frame(f);
        })
        .unwrap();

    let buffer = terminal.backend().buffer();
    let mut text = String::new();
    for y in 0..24 {
        for x in 0..80 {
            text.push_str(buffer[(x, y)].symbol());
        }
        text.push('\n');
    }
    assert!(text.contains("KEY BINDINGS"));
    assert!(text.contains("h / F1 / Esc close"));

    // 2. File Finder Modal Active
    state.show_help = false;
    state.open_file_finder();
    terminal
        .draw(|f| {
            state.render_ratatui_frame(f);
        })
        .unwrap();

    let buffer = terminal.backend().buffer();
    let mut text = String::new();
    for y in 0..24 {
        for x in 0..80 {
            text.push_str(buffer[(x, y)].symbol());
        }
        text.push('\n');
    }
    assert!(text.contains("FIND FILE"));
    assert!(text.contains("src/lib.rs"));
}

#[test]
fn test_render_ratatui_frame_scrolling_clean_spans() {
    use ratatui::{Terminal, backend::TestBackend};

    let diff = r#"diff --git a/Cargo.lock b/Cargo.lock
--- a/Cargo.lock
+++ b/Cargo.lock
@@ -1,5 +1,5 @@
 [[package]]
-name = "old_dep"
+name = "new_dep"
 version = "0.1.0"
-checksum = "1111"
+checksum = "2222"
"#;
    let out = run_pipeline_full(diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        out,
        "diffuse".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();

    // Scroll down and up
    for _ in 0..5 {
        state.move_down();
        terminal
            .draw(|f| {
                state.render_ratatui_frame(f);
            })
            .unwrap();

        let buffer = terminal.backend().buffer();
        let mut full_text = String::new();
        for y in 0..24 {
            for x in 0..80 {
                full_text.push_str(buffer[(x, y)].symbol());
            }
            full_text.push('\n');
        }

        // Must NOT contain raw ANSI escapes or leaked SGR numbers
        assert!(!full_text.contains("\x1b["), "Must not leak raw ESC");
        assert!(!full_text.contains("48;5;"), "Must not leak bg SGR codes");
        assert!(!full_text.contains("38;5;"), "Must not leak fg SGR codes");
        assert!(
            !full_text.contains("29m"),
            "Must not leak strikethrough reset SGR"
        );
    }
}

#[test]
fn test_render_ratatui_frame_note_modal_overlay_with_range_selection() {
    use ratatui::{Terminal, backend::TestBackend};

    let diff = r#"diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
-fn old_one() {}
-fn old_two() {}
-fn old_three() {}
+fn new_one() {}
+fn new_two() {}
+fn new_three() {}
"#;
    let out = run_pipeline_full(diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        out,
        "diffuse".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    // Select range
    state.toggle_selection();
    state.move_down();
    state.move_down();
    state.note_draft = Some("multiline\nnote draft".into());

    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();

    terminal
        .draw(|f| {
            state.render_ratatui_frame(f);
        })
        .unwrap();

    let buffer = terminal.backend().buffer();
    let mut text = String::new();
    for y in 0..24 {
        for x in 0..80 {
            text.push_str(buffer[(x, y)].symbol());
        }
        text.push('\n');
    }

    assert!(
        text.contains("NOTE on src/lib.rs:1-3"),
        "Must show range 1-3 in modal title: {text}"
    );
    assert!(text.contains("multiline"), "Must show multiline content");
    assert!(text.contains("note draft"), "Must show second line");
}

#[test]
fn test_render_ratatui_frame_mouse_hit_testing() {
    use ratatui::{Terminal, backend::TestBackend};

    let diff = r#"diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 fn one() {}
-fn two_old() {}
+fn two_new() {}
 fn three() {}
"#;
    let out = run_pipeline_full(diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        out,
        "diffuse".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();

    terminal
        .draw(|f| {
            state.render_ratatui_frame(f);
        })
        .unwrap();

    assert_eq!(
        state.last_viewport_start, 2,
        "Viewport starts after header + reserved secondary"
    );
    assert!(state.viewport_height > 0);

    // Click on row 3 (which is viewport row 1, selecting row_idx 1)
    state.execute(TuiCommand::MouseClick {
        row: 3,
        col: 10,
        shift: false,
        ctrl: false,
    });
    assert_eq!(state.row_idx, 1);
}

#[test]
fn test_note_modal_margins_with_scrollbar() {
    // Generate enough lines to trigger a scrollbar
    let mut diff =
        String::from("diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,1 +1,50 @@\n-old\n");
    for i in 1..=50 {
        diff.push_str(&format!("+new line {i}\n"));
    }

    let out = run_pipeline_full(&diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        out,
        "diffuse".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    state.execute(TuiCommand::StartNoteDraft);
    assert!(state.note_draft.is_some());

    let backend = TestBackend::new(50, 20);
    let mut terminal = Terminal::new(backend).unwrap();

    terminal
        .draw(|f| {
            state.render_ratatui_frame(f);
        })
        .unwrap();

    let buffer = terminal.backend().buffer();
    // Locate the top border of the note modal
    let mut found_border_y = None;
    for y in 0..20 {
        if buffer[(1, y)].symbol() == "╭" {
            found_border_y = Some(y);
            break;
        }
    }

    let y = found_border_y.expect("must find top border ╭ at col 1");
    assert_eq!(
        buffer[(0, y)].symbol(),
        " ",
        "Col 0 must be left margin space"
    );
    assert_eq!(buffer[(1, y)].symbol(), "╭", "Col 1 must be left border ╭");
    assert_eq!(
        buffer[(47, y)].symbol(),
        "╮",
        "Col 47 must be right border ╮"
    );
    assert_eq!(
        buffer[(48, y)].symbol(),
        " ",
        "Col 48 must be right margin space before scrollbar"
    );
    assert!(
        buffer[(49, y)].symbol() == "█" || buffer[(49, y)].symbol() == "│",
        "Col 49 must carry the scrollbar column behind the modal margin"
    );
}

#[test]
fn test_no_diffs_renders_header_footer_and_secondary_message_frame() {
    let empty_output = PipelineOutput {
        files: Vec::new(),
        branch: "main".into(),
        untracked_skipped: Vec::new(),
    };
    let mut state = AppState::new(
        empty_output,
        "my_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    let frame = state.render_frame(120, 20);

    // Header bar with repo name
    assert!(frame.contains("my_repo"), "frame must include repo name");

    // Secondary status bar carries the persistent empty-state notice when
    // there are no files (plus any transient segments), with a reserved
    // slot so hide/show never shifts content.
    assert!(!frame.contains("file 0/0"), "frame must omit file badge");
    assert!(
        !frame.contains("hunk 0/0"),
        "frame must omit hunk badge when secondary is hidden"
    );
    // Header still carries repo + branch glyph.
    let header_row = frame.lines().next().unwrap_or_default().to_string();
    assert!(
        header_row.contains('\u{2387}'),
        "header must show branch glyph"
    );
    assert!(header_row.contains("main"), "header must show branch name");

    // Empty-state notice lives in the secondary bar (persistent, no
    // timeout); the main area stays blank.
    let rows: Vec<String> = frame.lines().map(|l| l.to_string()).collect();
    assert!(
        rows.get(1)
            .is_some_and(|r| r.contains("No diff to display.")),
        "secondary bar (row 1) must carry the empty-state notice"
    );
    let main_rows = &rows[state.last_viewport_start
        ..(state.last_viewport_start + state.viewport_height).min(rows.len())];
    assert!(
        main_rows.iter().all(|r| !r.contains("No diff to display.")),
        "main area must stay blank once the notice moves to the secondary bar"
    );

    // Bottom ribbon footer
    assert!(
        !frame.contains("[↑/↓]move"),
        "footer must not include [↑/↓]move"
    );
    assert!(frame.contains("[j/k]hunk"), "footer must include [j/k]hunk");
    assert!(frame.contains("[q]uit"), "footer must include [q]uit");
    assert!(frame.contains("[h]help"), "footer must include [h]help");
}

#[test]
fn test_no_diffs_renders_header_footer_and_secondary_message_ratatui() {
    let empty_output = PipelineOutput {
        files: Vec::new(),
        branch: "feature-branch".into(),
        untracked_skipped: Vec::new(),
    };
    let mut state = AppState::new(
        empty_output,
        "demo_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    let backend = TestBackend::new(120, 20);
    let mut terminal = Terminal::new(backend).unwrap();

    terminal
        .draw(|f| {
            state.render_ratatui_frame(f);
        })
        .unwrap();

    let buffer = terminal.backend().buffer();
    let row_strings: Vec<String> = (0..20)
        .map(|y| {
            let mut line = String::new();
            for x in 0..120 {
                line.push_str(buffer[(x, y)].symbol());
            }
            line
        })
        .collect();

    // Row 0: Header bar (still carries repo + branch glyph).
    assert!(
        row_strings[0].contains("demo_repo"),
        "Row 0 must be header bar: {}",
        row_strings[0]
    );
    assert!(
        row_strings[0].contains('\u{2387}'),
        "Row 0 header must show branch glyph: {}",
        row_strings[0]
    );
    assert!(
        row_strings[0].contains("feature-branch"),
        "Row 0 header must show branch name: {}",
        row_strings[0]
    );

    // Secondary bar carries the persistent empty-state notice when there
    // are no files, so no row may carry hunk/file badges.
    for (i, row) in row_strings.iter().enumerate() {
        assert!(
            !row.contains("hunk 0/0") && !row.contains("file 0/0"),
            "Row {i} must not carry hunk/file badge when secondary hidden: {row}"
        );
    }

    // Row 1: secondary bar carries the persistent empty-state notice
    // (no timeout).
    assert!(
        row_strings[1].contains("No diff to display."),
        "Row 1 secondary bar must carry the empty-state notice: {:?}",
        row_strings[1]
    );

    // Row 2: main area stays blank once the notice moves to the bar.
    assert!(
        !row_strings[2].contains("No diff to display."),
        "Row 2 main area must stay blank: {}",
        row_strings[2]
    );

    // Row 19 (bottom): Ribbon with shortcuts
    assert!(
        row_strings[19].contains("[j/k]hunk")
            && row_strings[19].contains("[q]uit")
            && row_strings[19].contains("[h]help"),
        "Row 19 must be bottom ribbon: {}",
        row_strings[19]
    );
}

#[test]
fn test_app_commit_range_in_render_ratatui() {
    use ratatui::{Terminal, backend::TestBackend};

    let backend = TestBackend::new(80, 20);
    let mut terminal = Terminal::new(backend).unwrap();

    let output = PipelineOutput {
        files: vec![],
        branch: "work".into(),
        untracked_skipped: vec![],
    };

    let mut state = AppState::new(
        output,
        "demo_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    )
    .with_commit_range(Some("3f05a71..7e0caab".into()));

    let frame = terminal
        .draw(|f| {
            state.render_ratatui_frame(f);
        })
        .unwrap();

    let buffer = frame.buffer;

    // Commit range should appear in the header bar (row 0), not the status bar
    let mut row_0 = String::new();
    for x in 0..80 {
        row_0.push_str(buffer[(x, 0)].symbol());
    }
    assert!(
        row_0.contains("3f05a71..7e0caab"),
        "Header bar must show commit range: {}",
        row_0
    );
    assert!(
        row_0.contains("\u{2387}"),
        "Header bar must show branch glyph with commit range: {}",
        row_0
    );
    assert!(
        !row_0.contains("work"),
        "Header bar must NOT show branch name when commit range is set: {}",
        row_0
    );
}

#[test]
fn test_app_single_commit_range_caret_bang_in_render_ratatui() {
    use ratatui::{Terminal, backend::TestBackend};

    let backend = TestBackend::new(80, 20);
    let mut terminal = Terminal::new(backend).unwrap();

    let output = PipelineOutput {
        files: vec![],
        branch: "work".into(),
        untracked_skipped: vec![],
    };

    let mut state = AppState::new(
        output,
        "demo_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    )
    .with_commit_range(Some("7e0caab^!".into()));

    let frame = terminal
        .draw(|f| {
            state.render_ratatui_frame(f);
        })
        .unwrap();

    let buffer = frame.buffer;

    let mut row_0 = String::new();
    for x in 0..80 {
        row_0.push_str(buffer[(x, 0)].symbol());
    }
    assert!(
        row_0.contains("7e0caab^!"),
        "Header bar must show single-commit range with caret-bang: {}",
        row_0
    );
    assert!(
        row_0.contains("\u{2387}"),
        "Header bar must show branch glyph with commit range: {}",
        row_0
    );
    assert!(
        !row_0.contains("work"),
        "Header bar must NOT show branch name when commit range is set: {}",
        row_0
    );
}

#[test]
fn test_app_header_bar_shows_staged_badge() {
    let output = PipelineOutput {
        files: vec![],
        branch: "work".into(),
        untracked_skipped: vec![],
    };
    let spec = diffuse_core::ReviewSpec::git(
        "/tmp/my_repo",
        diffuse_core::GitCompare::Staged,
        vec![],
        Some(diffuse_core::NotesScope::new(
            temp_notes_path(),
            "my_repo",
            None,
        )),
    );
    let mut state = AppState::from_spec(output, spec, crate::render::DiffuseTheme::dark());
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
    let frame = terminal
        .draw(|f| {
            state.render_ratatui_frame(f);
        })
        .unwrap();
    let buffer = frame.buffer;
    let mut row_0 = String::new();
    for x in 0..80 {
        row_0.push_str(buffer[(x, 0)].symbol());
    }
    assert!(
        row_0.contains("work (staged)"),
        "Header bar must show 'work (staged)' when target is staged: {row_0}"
    );
}

#[test]
fn test_ratatui_status_bar_uses_scrollbar_narrowed_width() {
    use ratatui::{Terminal, backend::TestBackend};

    // Long path plus enough hunks to force the scrollbar column on: the
    // status bar must target the narrowed app column, so the truncated
    // tail keeps its final character instead of clipping mid-name.
    let mut hunks = String::new();
    for h in 0..12 {
        hunks.push_str(&format!(
            "@@ -{},1 +{},1 @@\n-old line {}\n+new line {}\n",
            h * 10 + 1,
            h * 10 + 1,
            h,
            h
        ));
    }
    let diff = format!(
        "diff --git a/crates/diffuse-core/src/lib.rs b/crates/diffuse-core/src/lib.rs\n--- a/crates/diffuse-core/src/lib.rs\n+++ b/crates/diffuse-core/src/lib.rs\n{hunks}"
    );
    let out = run_pipeline_full(&diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        out,
        "diffuse".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    // Transient-only secondary bar: force it visible with the `go` buffer
    // (raw_diff would disable the scrollbar column).
    state.num_buffer = "42".to_string();

    let backend = TestBackend::new(48, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|f| {
            state.render_ratatui_frame(f);
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    let main_width = state.last_content_width;
    // The reserved secondary slot lives at row 1; find the transient row
    // dynamically.
    let mut found = None;
    for y in 0..24 {
        let mut row = String::new();
        for x in 0..48 {
            row.push_str(buffer[(x, y)].symbol());
        }
        if row.contains("go 42") {
            found = Some((y, row));
            break;
        }
    }
    let (y, row) = found.expect("status bar must show transient go segment");
    assert!(
        !row.contains("hunk 1/12") && !row.contains("hunk"),
        "transient-only status bar must not contain hunk badge: {row:?} (row {y})"
    );
    let chars: Vec<char> = row.chars().collect();
    assert!(
        chars.len() > main_width,
        "status row must reach the scrollbar column (main_width {main_width}): {row:?}"
    );
    assert!(
        chars[main_width] == '█' || chars[main_width] == '│',
        "status bar must be narrowed to preserve scrollbar column: {row:?}"
    );
}

#[test]
fn test_secondary_status_hide_show_does_not_shift_content() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    // Hidden: no transient segments.
    state.num_buffer.clear();
    let frame_hidden = state.render_frame(100, 30);
    let start_hidden = state.last_viewport_start;
    let vh_hidden = state.viewport_height;
    let lines_hidden: Vec<String> = frame_hidden.lines().map(|l| l.to_string()).collect();

    // Shown: `go` buffer forces one status segment without touching diff.
    state.num_buffer = "42".to_string();
    let frame_shown = state.render_frame(100, 30);
    let start_shown = state.last_viewport_start;
    let vh_shown = state.viewport_height;
    let lines_shown: Vec<String> = frame_shown.lines().map(|l| l.to_string()).collect();

    assert_eq!(
        start_hidden, start_shown,
        "viewport top must not move when secondary appears"
    );
    assert_eq!(
        vh_hidden, vh_shown,
        "viewport height must not change when secondary appears"
    );
    assert_eq!(
        lines_hidden.len(),
        lines_shown.len(),
        "frame line count must stay stable (reserved slot)"
    );
    let diff_hidden =
        &lines_hidden[start_hidden..(start_hidden + vh_hidden).min(lines_hidden.len())];
    let diff_shown = &lines_shown[start_shown..(start_shown + vh_shown).min(lines_shown.len())];
    assert_eq!(
        diff_hidden, diff_shown,
        "diff rows must not shift up/down when secondary appears"
    );
    assert!(
        lines_shown.iter().any(|l| l.contains("go 42")),
        "shown frame must contain the status segment"
    );
}

#[test]
fn test_secondary_status_bar_keeps_background_when_empty() {
    use crate::render::ColorExt;

    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.num_buffer.clear();
    let bg_code = crate::render::DiffuseTheme::dark()
        .palette
        .ui
        .status_bar_bg
        .bg_code();

    // ANSI path: empty slot keeps the status background.
    let hidden = state.render_frame(100, 30);
    let hidden_lines: Vec<&str> = hidden.lines().collect();
    assert!(
        hidden_lines[1].contains(&bg_code),
        "empty secondary must keep status bg: {:?}",
        hidden_lines[1]
    );
    assert_eq!(
        crate::render::strip_ansi(hidden_lines[1]).trim(),
        "unified diff",
        "idle secondary shows active mode badge"
    );
    state.num_buffer = "42".to_string();
    let shown = state.render_frame(100, 30);
    let shown_lines: Vec<&str> = shown.lines().collect();
    assert!(
        shown_lines[1].contains(&bg_code),
        "shown secondary must use the same bg"
    );

    // Ratatui path: cell backgrounds match in both states.
    state.num_buffer.clear();
    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|f| {
            state.render_ratatui_frame(f);
        })
        .unwrap();
    let expected =
        crate::view::to_color(crate::render::DiffuseTheme::dark().palette.ui.status_bar_bg);
    for x in 0..80 {
        assert_eq!(
            terminal.backend().buffer()[(x, 1)].bg,
            expected,
            "empty secondary cell {x} must keep status bg"
        );
    }
    state.num_buffer = "42".to_string();
    terminal
        .draw(|f| {
            state.render_ratatui_frame(f);
        })
        .unwrap();
    for x in 0..80 {
        assert_eq!(
            terminal.backend().buffer()[(x, 1)].bg,
            expected,
            "shown secondary cell {x} must use the same bg"
        );
    }
}

#[test]
fn mode_badges_render_when_idle_with_file_browser_visible() {
    let diff = "\
diff --git a/src/a.rs b/src/a.rs
--- a/src/a.rs
+++ b/src/a.rs
@@ -1,3 +1,3 @@
 fn a() {
-    let x = 1;
+    let x = 2;
 }
diff --git a/src/b.rs b/src/b.rs
--- a/src/b.rs
+++ b/src/b.rs
@@ -1,3 +1,3 @@
 fn b() {
-    let y = 1;
+    let y = 2;
 }
";
    let out = crate::core::pipeline::run_pipeline_full(
        diff,
        None,
        None,
        crate::core::PipelineOptions::default(),
    );
    let mut state = AppState::new(
        out,
        "repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.is_streaming = false;
    state.show_file_browser = Some(true);

    let row1 = |buf: &ratatui::buffer::Buffer| -> String {
        (0..buf.area.width)
            .map(|x| buf[(x, 1)].symbol())
            .collect::<String>()
    };

    let buf_unified = state.render_to_buffer(200, 30);
    assert!(
        row1(&buf_unified).contains("unified diff"),
        "expected 'unified diff' badge on row 1, got: {:?}",
        row1(&buf_unified)
    );

    state.toggle_side_by_side();
    let buf_split = state.render_to_buffer(200, 30);
    assert!(
        row1(&buf_split).contains("side by side diff"),
        "expected 'side by side diff' badge on row 1, got: {:?}",
        row1(&buf_split)
    );
}
