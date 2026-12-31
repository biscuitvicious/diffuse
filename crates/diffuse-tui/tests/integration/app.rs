use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use diffuse_tui::{
    AppState, TuiCommand,
    core::{
        PipelineOptions,
        pipeline::{PipelineInput, run_pipeline_full},
        wire::PipelineOutput,
    },
    view::diff_grid::FILE_HEADER_INDICATOR_COL,
};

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

fn sample_output() -> PipelineOutput {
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
    let prefix: String = (1..1025).map(|i| format!("line {i}\n")).collect();
    let new_content = [(
        PathBuf::from("filesystem.rs"),
        format!(
            "{prefix}    let x = 1;\n    // new comment — em dash updated\n    let y = 2;\n}}\n"
        ),
    )]
    .into_iter()
    .collect();
    let old_content = [(
        PathBuf::from("filesystem.rs"),
        format!("{prefix}    let x = 1;\n    // old comment — em dash\n}}\n"),
    )]
    .into_iter()
    .collect();
    run_pipeline_full(
        diff,
        Some(new_content),
        Some(old_content),
        PipelineOptions::default(),
    )
}

fn two_hunk_gap_output() -> PipelineOutput {
    let diff = r#"diff --git a/sample.rs b/sample.rs
index 1111111..2222222 100644
--- a/sample.rs
+++ b/sample.rs
@@ -1,8 +1,9 @@
 // line 1
 // line 2
 // line 3
 // line 4
+// inserted one
 // line 5
 // line 6
 // line 7
 // line 8
@@ -20,8 +21,9 @@
 // line 20
 // line 21
 // line 22
 // line 23
+// inserted two
 // line 24
 // line 25
 // line 26
 // line 27
"#;
    let new_lines: Vec<String> = (1..=30)
        .map(|i| {
            if i == 5 {
                "// inserted one".to_string()
            } else if i == 25 {
                "// inserted two".to_string()
            } else {
                format!("// line {i}")
            }
        })
        .collect();
    let old_lines: Vec<String> = (1..=28).map(|i| format!("// line {i}")).collect();
    let contents = [(PathBuf::from("sample.rs"), new_lines.join("\n") + "\n")]
        .into_iter()
        .collect();
    let old_contents = [(PathBuf::from("sample.rs"), old_lines.join("\n") + "\n")]
        .into_iter()
        .collect();
    PipelineInput::new(diff)
        .with_new_content(contents)
        .with_old_content(old_contents)
        .run()
}

fn multi_file_output() -> PipelineOutput {
    let diff = r#"diff --git a/file1.rs b/file1.rs
index 1111111..2222222 100644
--- a/file1.rs
+++ b/file1.rs
@@ -1,3 +1,3 @@
 fn a() {}
-fn b() {}
+fn b_mod() {}
 fn c() {}
diff --git a/file2.rs b/file2.rs
index 3333333..4444444 100644
--- a/file2.rs
+++ b/file2.rs
@@ -1,3 +1,3 @@
 fn x() {}
-fn y() {}
+fn y_mod() {}
 fn z() {}
"#;
    let new_content = [
        (
            PathBuf::from("file1.rs"),
            "fn a() {}\nfn b_mod() {}\nfn c() {}\n".to_string(),
        ),
        (
            PathBuf::from("file2.rs"),
            "fn x() {}\nfn y_mod() {}\nfn z() {}\n".to_string(),
        ),
    ]
    .into_iter()
    .collect();
    let old_content = [
        (
            PathBuf::from("file1.rs"),
            "fn a() {}\nfn b() {}\nfn c() {}\n".to_string(),
        ),
        (
            PathBuf::from("file2.rs"),
            "fn x() {}\nfn y() {}\nfn z() {}\n".to_string(),
        ),
    ]
    .into_iter()
    .collect();
    run_pipeline_full(
        diff,
        Some(new_content),
        Some(old_content),
        PipelineOptions::default(),
    )
}

// 1. Rendering — header, status, viewport, scrollbar agnostic to syntax
#[test]
fn test_render_frame_header_and_viewport() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    );
    let frame = state.render_frame(120, 30);
    assert!(
        frame.contains("filesystem.rs"),
        "header must show file path"
    );
    assert!(frame.contains("test_repo") || frame.contains("filesystem.rs"));
    assert!(!frame.is_empty());
    // viewport respects width — lines are bounded (ANSI codes inflate length)
    for line in frame.lines().take(10) {
        assert!(line.len() < 800, "frame line must be bounded");
    }
}

// 2. File collapse — toggle via API and via header triangle click
#[test]
fn test_file_collapse_toggle_and_click() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    );
    state.render_frame(120, 30);
    assert!(!state.collapsed_files.contains(&0));
    let full_len = state.flat.len();

    state.toggle_file_collapse(0);
    assert!(state.collapsed_files.contains(&0));
    assert_eq!(state.flat.len(), 1);

    state.toggle_file_collapse(0);
    assert!(!state.collapsed_files.contains(&0));
    assert_eq!(state.flat.len(), full_len);

    // via click on triangle
    state.render_frame(120, 30);
    let header_vis = state.visual_geometry(state.last_content_width).0[0];
    let click_row = state.last_viewport_start + header_vis.saturating_sub(state.scroll);
    state.execute(TuiCommand::MouseClick {
        row: click_row,
        col: state.last_diff_x + FILE_HEADER_INDICATOR_COL,
        shift: false,
        ctrl: false,
    });
    assert!(state.collapsed_files.contains(&0));
}

// 3. Navigation — move, page, jump between hunks and files
#[test]
fn test_navigation_moves_and_hunk_jumps() {
    let mut state = AppState::new(
        multi_file_output(),
        "test_repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    );
    state.render_frame(80, 20);
    let start = state.row_idx;
    state.move_down();
    assert_ne!(state.row_idx, start);
    state.move_up();
    assert_eq!(state.row_idx, start);

    state.next_hunk();
    let after_next = state.row_idx;
    state.prev_hunk();
    assert!(state.row_idx <= after_next);

    let file_before = state.current_file_idx();
    state.next_file();
    assert_ne!(state.current_file_idx(), file_before);
    state.prev_file();
    assert_eq!(state.current_file_idx(), file_before);

    state.goto_file_idx(1);
    assert_eq!(state.current_file_idx(), 1);
    state.page_down();
    state.page_up();
    state.move_top();
    assert_eq!(state.row_idx, 0);
    state.move_bottom();
    assert!(state.row_idx > 0);
}

// 4. Selection — anchor, band, toggle-clear, shift-select (black-box via
//    render)
#[test]
fn test_selection_anchor_band_and_confirm() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    );
    // walk to first coordinate row then anchor
    for _ in 0..3 {
        state.move_down();
    }
    state.toggle_selection();
    state.move_down();
    state.move_down();
    let sel = state
        .compute_selection()
        .expect("anchor over coordinate rows must yield selection");
    assert!(
        sel.start.new_line_num.map(|n| n.get()) < sel.end.new_line_num.map(|n| n.get())
            || sel.start.old_line_num.map(|n| n.get()) < sel.end.old_line_num.map(|n| n.get()),
        "range must span two rows"
    );

    let frame = state.render_frame(100, 30);
    assert!(
        frame.contains("\x1b[48;5;235m"),
        "active anchor must band rows"
    );

    // Second `v` clears the selection.
    state.toggle_selection();
    assert!(state.anchor.is_none());
    assert!(state.confirmed_sel.is_none());

    // Shift-select creates a confirmed selection that bands rows.
    state.shift_select(false, 2);
    assert!(state.anchor.is_none());
    assert!(state.confirmed_sel.is_some());

    let frame2 = state.render_frame(100, 30);
    assert!(
        frame2.contains("\x1b[48;5;235m"),
        "confirmed selection bands"
    );

    state.execute(TuiCommand::ClearSelection);
    assert!(state.confirmed_sel.is_none());
}

// 5. Notes — draft, commit, callout, delete, persistence
#[test]
fn test_notes_commit_and_delete_via_public_api() {
    let notes_file = tempfile::NamedTempFile::new().unwrap();
    let path = notes_file.path().to_path_buf();
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        path.clone(),
        diffuse_tui::render::DiffuseTheme::dark(),
    );

    let file = state.current_file().unwrap().path.clone();
    state.note_draft = Some("review this".into());
    state.commit_note_draft().expect("note commit must succeed");
    assert!(state.note_draft.is_none());
    assert_eq!(state.notes.notes_for_file("", &file).count(), 1);
    let frame = state.render_frame(100, 30);
    assert!(frame.contains("💬"), "committed note must show callout");

    // Targeted deletion requires focusing the note line
    state.move_down();
    state.delete_note();
    assert_eq!(state.notes.notes_for_file("", &file).count(), 0);
}

#[test]
fn test_rev_key_scopes_state_to_commit() {
    let notes_file = tempfile::NamedTempFile::new().unwrap();
    let path = notes_file.path().to_path_buf();
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        path.clone(),
        diffuse_tui::render::DiffuseTheme::dark(),
    )
    .with_rev_key(Some("abc1234".into()));

    let file = state.current_file().unwrap().path.clone();
    state.note_draft = Some("commit-scoped note".into());
    state.commit_note_draft().expect("note commit must succeed");

    // Visible under the scoped rev_key, invisible under bare/empty or
    // any other commit; the display name stays human-readable.
    assert_eq!(state.notes.notes_for_file("abc1234", &file).count(), 1);
    assert_eq!(state.notes.notes_for_file("", &file).count(), 0);
    assert_eq!(state.notes.notes_for_file("def5678", &file).count(), 0);
    assert_eq!(state.repo, "test_repo");
}

// 6. Finder — open, query, confirm, cancel
#[test]
fn test_finder_open_query_and_confirm() {
    let mut state = AppState::new(
        multi_file_output(),
        "test_repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    );
    assert!(state.file_finder.is_none());
    state.open_file_finder();
    assert!(state.file_finder.is_some());

    state.execute(TuiCommand::UpdateFileFinderQuery("a.rs".into()));
    assert!(state.file_finder.as_ref().unwrap().query.contains("a.rs"));

    // confirm should jump to matched file
    state.confirm_file_finder();
    assert!(state.file_finder.is_none());

    state.open_file_finder();
    state.cancel_file_finder();
    assert!(state.file_finder.is_none());
}

// 7. Raw diff — toggle via execute, cursor anchoring
#[test]
fn test_raw_diff_toggle_and_cursor_preserved() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    );
    for _ in 0..4 {
        state.move_down();
    }
    let coord_before = state.flat_row_coord(&state.flat[state.row_idx]);
    assert!(coord_before.is_some());
    state.execute(TuiCommand::ToggleRawDiff);
    assert!(state.raw_diff);
    assert!(state.flat.iter().any(|fr| fr.is_hunk_divider()));
    let frame = state.render_frame(120, 40);
    assert!(frame.contains("@@ -"));
    state.execute(TuiCommand::ToggleRawDiff);
    assert!(!state.raw_diff);
    let coord_after = state.flat_row_coord(&state.flat[state.row_idx]);
    assert_eq!(coord_before, coord_after);
}

// 8. Context expansion via public API — below/above, gap shrinks
#[test]
fn test_context_expand_below_and_above_shrinks_gap() {
    let mut state = AppState::new(
        two_hunk_gap_output(),
        "test_repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    )
    .with_expand_lines(6);
    let fi = 0;
    assert_eq!(state.base_output.files[fi].hunks.len(), 2);
    let gap_before = state.hunk_leading_gap(fi, 1);
    assert!(gap_before > 0);

    assert!(state.expand_hunk_below(fi, 0));
    let gap_after_below = state.hunk_leading_gap(fi, 1);
    assert!(gap_after_below < gap_before);

    assert!(state.expand_hunk_above(fi, 1));
    let gap_after_above = state.hunk_leading_gap(fi, 1);
    assert!(gap_after_above <= gap_after_below);
}

// 9. Hunk divider click — expand via hit-testing, divider stays pinned
#[test]
fn test_hunk_divider_click_expands_and_stays_pinned() {
    let mut state = AppState::new(
        two_hunk_gap_output(),
        "test_repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    )
    .with_expand_lines(6);
    state.render_frame(140, 80);
    let fi = 0;
    let gap_before = state.hunk_leading_gap(fi, 1);
    assert!(gap_before > 0);

    let (starts, _, _, _) = state.visual_geometry(state.last_content_width);
    let div_flat = state
        .hunk_starts
        .iter()
        .find(|hs| hs.file == fi && hs.hunk == 1)
        .unwrap()
        .flat;
    let div_vis = starts[div_flat];
    let (_, counts, seg_counts, _) = state.visual_geometry(state.last_content_width);
    let div_segs = counts[div_flat].saturating_sub(seg_counts[div_flat]);
    let click_row = state.last_viewport_start + (div_vis + div_segs).saturating_sub(state.scroll);

    let gap_before_click = gap_before;
    state.execute(TuiCommand::MouseClick {
        row: click_row,
        col: state.last_diff_x,
        shift: false,
        ctrl: false,
    });
    let gap_after = state.hunk_leading_gap(fi, 1);
    assert!(gap_after < gap_before_click, "click must expand gap");
    // divider should still exist unless gap fully consumed and hunks merged
    let still_divider = state
        .hunk_starts
        .iter()
        .any(|hs| hs.file == fi && hs.hunk == 1);
    // if gap was exactly consumed, merge is expected; otherwise divider remains
    if gap_after > 0 {
        assert!(
            still_divider,
            "divider should remain when gap not fully consumed"
        );
    }
}

// 10. Expand all merges and reset restores
#[test]
fn test_expand_all_merges_and_reset_restores() {
    let mut state = AppState::new(
        two_hunk_gap_output(),
        "test_repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    )
    .with_expand_lines(12);
    let fi = 0;
    assert_eq!(state.base_output.files[fi].hunks.len(), 2);
    state.expand_all_hidden();
    assert_eq!(
        state.base_output.files[fi].hunks.len(),
        1,
        "expand_all must merge gap"
    );
    // find a row in merged hunk and reset
    let row_in_file = state
        .flat
        .iter()
        .position(|fr| fr.file_idx == fi && !fr.is_file_header())
        .unwrap();
    state.jump_to_row(row_in_file, false);
    state.reset_current_hunk();
    assert_eq!(
        state.base_output.files[fi].hunks.len(),
        2,
        "reset must split back"
    );
    let frame = state.render_frame(140, 80);
    assert!(frame.contains("──── 1/2") || frame.contains("──── 2/2"));
}

// 11. Streaming append — live file ingestion
#[test]
fn test_streaming_append_new_file() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    );
    let before_files = state.base_output.files.len();
    let diff = r#"diff --git a/new_stream.rs b/new_stream.rs
new file mode 100644
--- /dev/null
+++ b/new_stream.rs
@@ -0,0 +1 @@
+new content
"#;
    let new_content = [(PathBuf::from("new_stream.rs"), "new content\n".to_string())]
        .into_iter()
        .collect();
    let out = run_pipeline_full(diff, Some(new_content), None, PipelineOptions::default());
    let new_file = out
        .files
        .into_iter()
        .find(|f| f.path == Path::new("new_stream.rs"))
        .unwrap();
    state.append_file(new_file);
    assert_eq!(state.base_output.files.len(), before_files + 1);
    assert!(
        state
            .flat
            .iter()
            .any(|fr| { state.base_output.files[fr.file_idx].path == Path::new("new_stream.rs") })
    );
}

// 12. Help modal — toggles and overlays
#[test]
fn test_help_modal_toggle_and_frame_contains_bindings() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    );
    let plain = state.render_frame(100, 30);
    assert!(!plain.contains("KEY BINDINGS"));
    state.execute(TuiCommand::ToggleHelp);
    let with_help = state.render_frame(100, 30);
    assert!(with_help.contains("KEY BINDINGS"));
    state.execute(TuiCommand::ToggleHelp);
    let plain2 = state.render_frame(100, 30);
    assert!(!plain2.contains("KEY BINDINGS"));
}

// 13. Visual initial screen layout and rendering
#[test]
fn test_initial_screen_rendered_visual_frame() {
    use ratatui::{Terminal, backend::TestBackend};

    let mut state = AppState::new(
        sample_output(),
        "diffuse".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    );
    let width = 80;
    let height = 18;
    let backend = TestBackend::new(width as u16, height as u16);
    let mut terminal = Terminal::new(backend).unwrap();

    terminal
        .draw(|f| {
            state.render_ratatui_frame(f);
        })
        .unwrap();

    let buffer = terminal.backend().buffer();
    let mut screen_lines = Vec::new();
    for y in 0..height {
        let mut line = String::new();
        for x in 0..width {
            line.push_str(buffer[(x as u16, y as u16)].symbol());
        }
        screen_lines.push(line);
    }

    // Row 0: Top Header Bar (repo + reviewed file count + global mod counts)
    assert!(screen_lines[0].starts_with(" diffuse 1 file +1 ~1"));
    assert!(screen_lines[0].contains("+1"));
    assert!(screen_lines[0].contains("~1"));
    assert!(!screen_lines[0].contains("filesystem.rs"));

    // Row 1: secondary status bar carries the active mode badge.
    assert_eq!(screen_lines[1].trim(), "unified diff");
    assert!(!screen_lines[1].contains("hunk"));

    // Row 2: File Header Banner in Diff Viewport
    assert!(screen_lines[2].contains("▼ 1/1 M filesystem.rs"));
    assert!(screen_lines[2].contains("+1 ~1"));

    // Row 3: Hunk divider with context
    assert!(screen_lines[3].contains("1/1 +1 ~1"));
    assert!(!screen_lines[3].contains("2 lines"));
    assert!(screen_lines[3].contains("· 1021 ▲"));

    // Row 4..: Context and diff lines with gutter expand icon (col 0) + box
    // col (col 1) + line number (cols 2..6)
    assert!(screen_lines[4].contains("▲ 1022"));

    // Row 7..: Diff lines with line numbers and change markers
    assert!(screen_lines[7].contains("1025"));
    assert!(screen_lines[7].contains("let x = 1;"));
    assert!(screen_lines[8].contains("1026"));
    assert!(screen_lines[8].contains("~"));
    assert!(screen_lines[8].contains("comment — em dash updated"));
    assert!(screen_lines[9].contains("1027"));
    assert!(screen_lines[9].contains("+"));
    assert!(screen_lines[9].contains("let y = 2;"));

    // Bottom Row: Keybindings Ribbon
    let ribbon_row = &screen_lines[height - 1];
    assert!(!ribbon_row.contains("[↑/↓]move"));
    assert!(ribbon_row.contains("[j/k]hunk"));
    assert!(ribbon_row.contains("[Enter]toggle"));
    assert!(ribbon_row.contains("[m]note"));
}

#[test]
fn test_initial_screen_multi_file_head_diff() {
    use ratatui::{Terminal, backend::TestBackend};

    let diff = r#"diff --git a/crates/diffuse-core/src/moves/mod.rs b/crates/diffuse-core/src/moves/mod.rs
--- a/crates/diffuse-core/src/moves/mod.rs
+++ b/crates/diffuse-core/src/moves/mod.rs
@@ -140,4 +140,6 @@ pub fn mark_moves(f: &mut DiffFile) {
             if matches!(r, Row::Del { .. }) {
                 run.push((hi, ri));
             } else {
-                // flush the run
+                if !run.is_empty() {
+                    let moved_in_run: Vec<RowPos> = run;
+                }
diff --git a/crates/diffuse-core/src/moves/tests.rs b/crates/diffuse-core/src/moves/tests.rs
--- a/crates/diffuse-core/src/moves/tests.rs
+++ b/crates/diffuse-core/src/moves/tests.rs
@@ -1,0 +1,2 @@
+#[test]
+fn test_new() {}
"#;
    let out = run_pipeline_full(diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        out,
        "diffuse".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    );

    let width = 100;
    let height = 20;
    let backend = TestBackend::new(width as u16, height as u16);
    let mut terminal = Terminal::new(backend).unwrap();

    terminal
        .draw(|f| {
            state.render_ratatui_frame(f);
        })
        .unwrap();

    let buffer = terminal.backend().buffer();
    let mut screen_lines = Vec::new();
    for y in 0..height {
        let mut line = String::new();
        for x in 0..width {
            line.push_str(buffer[(x as u16, y as u16)].symbol());
        }
        screen_lines.push(line);
    }

    // Row 0: Header bar (repo + global counts, no file, no prefix)
    assert!(screen_lines[0].contains("diffuse"));
    assert!(!screen_lines[0].contains("crates/diffuse-core/src/moves/"));
    assert!(!screen_lines[0].contains("mod.rs"));

    // Row 1: secondary carries the common directory prefix.
    assert!(screen_lines[1].contains("crates/diffuse-core/src/moves/"));

    // Row 2: File header banner
    assert!(screen_lines[2].contains("▼ 1/2 M mod.rs"));

    // Bottom Navigation Ribbon
    assert!(!screen_lines[height - 1].contains("[↑/↓]move"));
    assert!(screen_lines[height - 1].contains("[j/k]hunk"));
    assert!(screen_lines[height - 1].contains("[n/p]file"));
}

// Long note callouts (including wide emoji) must be clamped to the viewport
// width like every other grid line.
#[test]
fn test_long_note_with_emoji_stays_within_viewport_width() {
    use diffuse_tui::view::visible_width;
    let notes_file = tempfile::NamedTempFile::new().unwrap();
    let path = notes_file.path().to_path_buf();
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        path,
        diffuse_tui::render::DiffuseTheme::dark(),
    );
    state.note_draft = Some(
        "renders the identical golden (the extension's golden walk's rust leg \u{2014} \u{2705} passed); A/B on the real repo with a fairly long trailing tail to push past the edge".into(),
    );
    state.commit_note_draft().expect("note commit must succeed");
    let frame = state.render_frame(100, 30);
    assert!(frame.contains("\u{2705}"));
    for (i, line) in frame.lines().enumerate() {
        let vw = visible_width(line);
        assert!(vw <= 100, "frame line {i} width {vw} exceeds 100");
    }
}

// Deep scroll must seek the viewport by binary search and render the
// correct window: rows far past the top appear with intact content.
#[test]
fn test_deep_scroll_renders_correct_window() {
    use diffuse_tui::view::visible_width;
    let mut body = String::new();
    for i in 1..=400 {
        body.push_str(&format!("+line {i:04}\n"));
    }
    let diff = format!(
        "diff --git a/big.rs b/big.rs\n--- a/big.rs\n+++ b/big.rs\n@@ -0,0 +1,400 @@\n{body}"
    );
    let out = run_pipeline_full(&diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        out,
        "test_repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    );

    // Scroll deep and render: the window must show deep content, every
    // line within the frame width. The cursor travels with the scroll, as
    // in real scrolling, so scroll-follow keeps the window in place.
    state.row_idx = 300;
    state.scroll = 300;
    let frame = state.render_frame(100, 30);
    let plain = diffuse_tui::render::ansi::strip_ansi(&frame);
    assert!(
        plain.contains("line 0300"),
        "deep window must show deep content"
    );
    assert!(
        !plain.contains("line 0001"),
        "deep window must not show top content"
    );
    for (i, line) in frame.lines().enumerate() {
        let vw = visible_width(line);
        assert!(vw <= 100, "frame line {i} width {vw} exceeds 100");
    }

    // Scroll back to top: top content returns.
    state.row_idx = 0;
    state.scroll = 0;
    let frame = state.render_frame(100, 30);
    let plain = diffuse_tui::render::ansi::strip_ansi(&frame);
    assert!(plain.contains("line 0001"));
}

// Large-hunk scroll test: verifies repeated scrolled frames stay interactive
// and performant across 7,000 modified rows.
#[test]
fn test_perf_big_hunk_scrolled_frames() {
    let mut body = String::new();
    for i in 1..=7000 {
        body.push_str(&format!(
            "+content line {i:05} with some trailing text to widen rows\n"
        ));
    }
    body.push_str("+✅ passed — emoji line\n");
    let diff = format!(
        "diff --git a/big.rs b/big.rs\n--- a/big.rs\n+++ b/big.rs\n@@ -0,0 +1,7001 @@\n{body}"
    );
    let out = run_pipeline_full(&diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        out,
        "test_repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    );

    for scroll in [0, 1000, 3000, 6000] {
        state.scroll = scroll;
        let start = Instant::now();
        let frame = state.render_frame(200, 50);
        let elapsed = start.elapsed();
        assert!(
            elapsed < Duration::from_secs(2),
            "scrolled frame at {scroll} took {elapsed:?}"
        );
        assert!(!frame.is_empty());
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
    // The file set comes from the diff itself: new side keyed by `path`,
    // old side by the rename source when present.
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

fn load_scrollbar_grab_drag() -> Option<PipelineOutput> {
    load_golden_corpus("diffuse/scrollbar-grab-drag")
}

#[test]
fn test_reproduce_expand_file5_scrollbar_grab_drag() {
    let Some(out) = load_scrollbar_grab_drag() else {
        return;
    };
    let mut state = AppState::new(
        out,
        "test_repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    );

    // Initial state: all files expanded, max_line_num is in 2000s, width 4
    assert_eq!(state.base_output.files.len(), 7);
    assert_eq!(state.new_line_num.width, 4);

    // Collapse File 5 (File 6/7 · app/tests.rs)
    state.toggle_file_collapse(5);
    assert_eq!(
        state.new_line_num.width, 3,
        "with file 4 collapsed, max line is < 1000"
    );

    let width: u16 = 120;
    let height: u16 = 40;

    // Position cursor on File 5's header
    let file5_flat = state.first_row_of_file(5);
    state.row_idx = file5_flat;
    state.vis_line = 0;

    // Render buffer with file 5 collapsed
    let buf_collapsed = state.render_to_buffer(width, height);

    let find_header_y = |buf: &ratatui::buffer::Buffer| -> Option<u16> {
        for y in 0..buf.area().height {
            let mut line = String::new();
            for x in 0..buf.area().width {
                line.push_str(buf.cell((x, y)).map(|c| c.symbol()).unwrap_or(" "));
            }
            if line.contains("File 6/7") || line.contains("app/tests.rs") {
                return Some(y);
            }
        }
        None
    };

    let y_before = find_header_y(&buf_collapsed).expect("file 5 header should be visible");

    // Now expand File 5
    state.toggle_file_collapse(5);
    assert_eq!(
        state.new_line_num.width, 4,
        "expanding file 5 restores width 4"
    );

    let buf_expanded = state.render_to_buffer(width, height);
    let y_after = find_header_y(&buf_expanded).expect("file 5 header should still be visible");

    assert_eq!(
        y_after, y_before,
        "File header visual Y must be preserved across expand (expected {y_before}, got {y_after})"
    );

    // Collapsing File 5 again adapts width back to 3 and must also preserve
    // visual Y
    state.toggle_file_collapse(5);
    assert_eq!(
        state.new_line_num.width, 3,
        "re-collapsing file 4 restores width 3"
    );
    let buf_recollapsed = state.render_to_buffer(width, height);
    let y_recollapsed =
        find_header_y(&buf_recollapsed).expect("file 5 header should still be visible");
    assert_eq!(
        y_recollapsed, y_before,
        "File header visual Y must be preserved across re-collapse (expected {y_before}, got {y_recollapsed})"
    );
}

#[test]
fn test_tui_gutter_expansion_arrows_from_golden() {
    let Some(out) = load_scrollbar_grab_drag() else {
        return;
    };
    let mut state = AppState::new(
        out,
        "test_repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    );

    let (w, h) = (120, 50);
    let buf = state.render_to_buffer(w, h);

    // 1. Verify buffer rendering: hunk headers with a hidden gap show triangle
    //    expansion indicators (`· N ▲` or `· ▼ N ▲`), never `◆` or `more
    //    lines`.
    let mut hunk_header_count = 0;
    for y in 0..buf.area().height {
        let mut line = String::new();
        for x in 0..buf.area().width {
            line.push_str(buf.cell((x, y)).map(|c| c.symbol()).unwrap_or(" "));
        }
        if line.contains("──── ") && line.contains(" · ") {
            hunk_header_count += 1;
            assert!(
                !line.contains('◆')
                    && !line.contains('⬆')
                    && !line.contains('⬇')
                    && !line.contains('⬍'),
                "hunk header line {y} must use ▲/▼ triangles: {line:?}"
            );
            assert!(
                line.contains('▲'),
                "hunk header line {y} with hidden gap must show ▲: {line:?}"
            );
            assert!(
                !line.contains("more line"),
                "hunk header line {y} must omit `more lines` text: {line:?}"
            );
        }
    }
    assert!(hunk_header_count > 0, "must find at least one hunk header");

    // 2. Identify a hunk with a leading gap (e.g. hunk 0 of file 0 or another
    //    hunk)
    let (fi, hi) = state
        .hunk_starts
        .iter()
        .find_map(|hs| {
            if state.hunk_leading_gap(hs.file, hs.hunk) > 0 {
                Some((hs.file, hs.hunk))
            } else {
                None
            }
        })
        .expect("must find a hunk with leading gap");

    let initial_gap = state.hunk_leading_gap(fi, hi);
    assert!(initial_gap > 0);

    let (starts, counts, seg_counts, _) = state.visual_geometry(state.last_content_width);
    let hs = state
        .hunk_starts
        .iter()
        .find(|hs| hs.file == fi && hs.hunk == hi)
        .unwrap();
    let div_flat = hs.flat;
    let div_segs = counts[div_flat].saturating_sub(seg_counts[div_flat]);
    let first_row_screen =
        state.last_viewport_start + (starts[div_flat] + div_segs).saturating_sub(state.scroll);

    let dx = state.last_diff_x;

    // Verify cell (dx, first_row_screen) has the '▲' expand icon in the buffer
    let icon_cell = buf
        .cell((dx as u16, first_row_screen as u16))
        .map(|c| c.symbol())
        .unwrap_or(" ");
    assert_eq!(
        icon_cell, "▲",
        "first diff row gutter col 0 must render ▲ icon"
    );

    // Verify cell (dx, first_row_screen + 1) has no stem icon (single char
    // arrow)
    let stem_cell = buf
        .cell((dx as u16, (first_row_screen + 1) as u16))
        .map(|c| c.symbol())
        .unwrap_or(" ");
    assert_eq!(
        stem_cell, " ",
        "diff row under top arrow must render space in gutter"
    );

    // Verify bottom arrow for the hunk
    let end_flat = state
        .flat
        .iter()
        .enumerate()
        .rposition(|(_, r)| r.file_idx == fi && r.hunk_idx() == Some(hi) && r.is_diff_row())
        .expect("must find end of hunk");
    let last_vis = starts[end_flat] + counts[end_flat] - 1;
    let last_row_screen = state.last_viewport_start + last_vis.saturating_sub(state.scroll);
    assert!(last_row_screen < h as usize);

    let down_icon_cell = buf
        .cell((dx as u16, last_row_screen as u16))
        .map(|c| c.symbol())
        .unwrap_or(" ");
    assert_eq!(
        down_icon_cell, "▼",
        "last diff row gutter col 0 must render ▼ icon"
    );

    let down_stem_cell = buf
        .cell((dx as u16, (last_row_screen - 1) as u16))
        .map(|c| c.symbol())
        .unwrap_or(" ");
    assert_eq!(
        down_stem_cell, " ",
        "diff row above bottom arrow must render space in gutter"
    );

    // Park cursor on row 0 to test click swallowing
    state.row_idx = 0;
    state.vis_line = 0;

    // 3. Click at col 0 on the top arrow row: expands by 8 lines (default
    //    expand lines) and swallows click
    state.execute(TuiCommand::MouseClick {
        row: first_row_screen,
        col: dx,
        shift: false,
        ctrl: false,
    });
    let gap_after_col0 = state.hunk_leading_gap(fi, hi);
    assert_eq!(
        gap_after_col0,
        initial_gap.saturating_sub(8),
        "clicking col 0 must expand 8 lines into the gap"
    );
    assert_eq!(
        state.row_idx, 0,
        "clicking col 0 must swallow click without moving cursor"
    );

    // 4. Click at col 1 (stretch 1 column to the right) on the top arrow row:
    //    also expands and swallows click
    state.execute(TuiCommand::MouseClick {
        row: first_row_screen,
        col: dx + 1,
        shift: false,
        ctrl: false,
    });
    let gap_after_col1 = state.hunk_leading_gap(fi, hi);
    assert_eq!(
        gap_after_col1,
        gap_after_col0.saturating_sub(8),
        "clicking col 1 must expand 8 lines into the gap"
    );
    assert_eq!(
        state.row_idx, 0,
        "clicking col 1 must swallow click without moving cursor"
    );

    // 5. Click at col 0 on row under top arrow (first_row_screen + 1): has no
    //    arrow, does NOT expand, moves cursor
    state.execute(TuiCommand::MouseClick {
        row: first_row_screen + 1,
        col: dx,
        shift: false,
        ctrl: false,
    });
    let gap_after_row1 = state.hunk_leading_gap(fi, hi);
    assert_eq!(
        gap_after_row1, gap_after_col1,
        "clicking col 0 on row without arrow must not expand gap"
    );
    assert_ne!(
        state.row_idx, 0,
        "clicking row without arrow must move cursor to clicked row"
    );

    // Park cursor back on row 0 to test col 2 click
    state.row_idx = 0;
    state.vis_line = 0;

    // 6. Click at col 2 (outside hit area): does NOT expand, moves cursor
    state.execute(TuiCommand::MouseClick {
        row: first_row_screen,
        col: dx + 2,
        shift: false,
        ctrl: false,
    });
    let gap_after_col2 = state.hunk_leading_gap(fi, hi);
    assert_eq!(
        gap_after_col2, gap_after_col1,
        "clicking col 2 must not expand gap"
    );
    assert_ne!(
        state.row_idx, 0,
        "clicking col 2 outside hit area must move cursor to clicked row"
    );

    // Re-render and verify newly expanded lines render with proper gutter
    let buf_updated = state.render_to_buffer(w, h);
    let mut updated_line = String::new();
    for x in 0..buf_updated.area().width {
        updated_line.push_str(
            buf_updated
                .cell((x, first_row_screen as u16))
                .map(|c| c.symbol())
                .unwrap_or(" "),
        );
    }
    assert!(
        !updated_line.trim().is_empty(),
        "expanded buffer row must contain content"
    );
}

#[test]
fn test_tui_collapsible_old_line_gutter_from_golden() {
    let Some(out) = load_scrollbar_grab_drag() else {
        return;
    };
    let mut state = AppState::new(
        out,
        "test_repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    );

    // Initial state: old and new line tracking populated, auto mode (None)
    assert_eq!(state.new_line_num.width, 4);
    assert_eq!(state.old_line_num.width, 4);
    assert_eq!(state.show_old_line_gutter, None);

    // Verify context rows in File 1 render BOTH old and new line numbers
    let buf_check = state.render_to_buffer(200, 60);
    let mut found_ctx_221 = false;
    for y in 0..buf_check.area().height {
        let mut line = String::new();
        for x in 0..buf_check.area().width {
            line.push_str(buf_check.cell((x, y)).map(|c| c.symbol()).unwrap_or(" "));
        }
        if line.contains("pub last_content_width") {
            assert!(
                line.contains("85   85"),
                "ctx row must show both old and new line numbers: {line:?}"
            );
            found_ctx_221 = true;
            break;
        }
    }
    assert!(found_ctx_221, "must find line 85 in rendered buffer");

    // Exact boundary check: expanded gutter width is 1 (expand) + 1 (box) + 4
    // (old) + 1 (space) + 4 (new) + 2 (marker) = 13. Remaining diff content
    // columns must be >= 100 to activate. 112 - 13 = 99 < 100 -> inactive
    assert!(!state.is_old_line_gutter_active(112));
    assert_eq!(state.gutter_width_for(112), 8);
    // 113 - 13 = 100 >= 100 -> active
    assert!(state.is_old_line_gutter_active(113));
    assert_eq!(state.gutter_width_for(113), 13);

    // At terminal width 160 (diff content width >= 113 even with file pane
    // visible): dual old+new gutter active.
    let (w_wide, h) = (160, 50);
    let buf_wide = state.render_to_buffer(w_wide, h);
    assert!(state.is_old_line_gutter_active(state.last_content_width));
    let dx_wide = state.last_diff_x as u16;

    let get_prefix = |buf: &ratatui::buffer::Buffer, y: u16, x0: u16, cols: u16| -> String {
        (x0..x0 + cols)
            .map(|x| buf.cell((x, y)).map(|c| c.symbol()).unwrap_or(" "))
            .collect()
    };

    // Find a diff row that has both old and new line numbers (e.g. Ctx row in
    // hunk 0). Dual gutter layout:
    // [expand: 1][box: 1][old: 4][space: 1][new: 4][marker: 2] -> 13 cols
    let dual_prefix = (0..buf_wide.area().height)
        .map(|y| get_prefix(&buf_wide, y, dx_wide, 13))
        .find(|pfx| pfx.contains("84") || pfx.contains("85") || pfx.contains("86"))
        .expect("must find a diff row with line numbers");

    // Verify dual line number gutter structure: old line number at cols 2..6,
    // space at col 6, new line number at 7..11
    assert_eq!(
        dual_prefix.chars().nth(6),
        Some(' '),
        "col 6 must be separator space: {dual_prefix:?}"
    );

    // Toggle old line gutter off via command
    state.execute(TuiCommand::ToggleOldLineGutter);
    assert_eq!(state.show_old_line_gutter, Some(false));
    assert!(!state.is_old_line_gutter_active(119));
    assert_eq!(state.gutter_width_for(119), 8);

    // Render with old gutter toggled off
    let buf_collapsed = state.render_to_buffer(w_wide, h);

    // In collapsed gutter, gutter width is 8: [expand: 1][box: 1][new:
    // 4][marker: 2] The marker is at cols 6..8
    let single_prefix = (0..buf_collapsed.area().height)
        .map(|y| get_prefix(&buf_collapsed, y, dx_wide, 8))
        .find(|pfx| pfx.contains("84") || pfx.contains("85") || pfx.contains("86"))
        .expect("must find diff row in collapsed buffer");
    let single_chars: Vec<char> = single_prefix.chars().collect();
    let marker_str: String = single_chars[6..8].iter().collect();
    assert_eq!(
        marker_str, "  ",
        "marker in collapsed 8-col gutter at cols 6..8: {single_prefix:?}"
    );

    // Toggle back on
    state.execute(TuiCommand::ToggleOldLineGutter);
    assert_eq!(state.show_old_line_gutter, Some(true));
    assert!(state.is_old_line_gutter_active(119));

    // Reset back to auto mode for narrow testing
    state.show_old_line_gutter = None;

    // Automatic collapse when terminal is narrower: width 100 -> content width
    // <= 100 -> diff content < 100 cols
    let (w_narrow, h_narrow) = (100, 40);
    assert!(!state.is_old_line_gutter_active(99));
    assert!(!state.is_old_line_gutter_active(100));
    assert_eq!(state.gutter_width_for(99), 8);

    let buf_narrow = state.render_to_buffer(w_narrow, h_narrow);

    let dx_narrow = state.last_diff_x as u16;
    let narrow_prefix = (0..buf_narrow.area().height)
        .map(|y| get_prefix(&buf_narrow, y, dx_narrow, 8))
        .find(|pfx| pfx.contains("84") || pfx.contains("85") || pfx.contains("86"))
        .expect("must find diff row in narrow buffer");
    let narrow_chars: Vec<char> = narrow_prefix.chars().collect();
    let narrow_marker: String = narrow_chars[6..8].iter().collect();
    assert_eq!(
        narrow_marker, "  ",
        "narrow buffer automatically uses collapsed 8-col gutter"
    );

    // Phone viewport: width 48, default inactive
    let (w_phone, h_phone) = (48, 24);
    assert!(!state.is_old_line_gutter_active(48));
    assert_eq!(state.gutter_width_for(48), 8);

    // User types '#' on phone -> explicitly forces old-line gutter on
    state.execute(TuiCommand::ToggleOldLineGutter);
    assert_eq!(state.show_old_line_gutter, Some(true));
    assert!(state.is_old_line_gutter_active(48));
    assert_eq!(state.gutter_width_for(48), 13);

    let buf_phone = state.render_to_buffer(w_phone, h_phone);
    let phone_prefix = (0..buf_phone.area().height)
        .map(|y| get_prefix(&buf_phone, y, state.last_diff_x as u16, 13))
        .find(|pfx| pfx.contains("84") || pfx.contains("85") || pfx.contains("86"))
        .expect("must find diff row in phone buffer with dual gutter");
    assert_eq!(
        phone_prefix.chars().nth(6),
        Some(' '),
        "phone dual gutter has separator at col 6"
    );

    // User types '#' again on phone -> toggles back off
    state.execute(TuiCommand::ToggleOldLineGutter);
    assert_eq!(state.show_old_line_gutter, Some(false));
    assert!(!state.is_old_line_gutter_active(48));
    assert_eq!(state.gutter_width_for(48), 8);
}

#[test]
fn test_side_by_side_toggle_and_viewport_rendering() {
    let output = sample_output();
    let mut state = AppState::new(
        output,
        "test_repo".into(),
        temp_notes_path(),
        diffuse_render::DiffuseTheme::dark(),
    );

    let (w, h) = (80, 24);
    let buf_unified = state.render_to_buffer(w, h);

    // Toggle side-by-side using TuiCommand::ToggleSideBySide
    state.execute(TuiCommand::ToggleSideBySide);
    assert!(state.side_by_side);

    let buf_split = state.render_to_buffer(w, h);

    // Assert that the center column divider '│' appears in diff rows in the
    // split buffer
    let (left_w, _right_w) = diffuse_render::split_pane_widths(w.saturating_sub(1) as usize);
    let divider_col = left_w as u16;

    let has_divider = (0..buf_split.area().height).any(|y| {
        let sym = buf_split[(divider_col, y)].symbol();
        sym == "│"
    });
    assert!(
        has_divider,
        "split dual-pane diff must render center divider '│' at column {divider_col}"
    );

    // Toggle back to unified
    state.execute(TuiCommand::ToggleSideBySide);
    assert!(!state.side_by_side);

    let buf_back = state.render_to_buffer(w, h);
    for y in 0..h {
        for x in 0..w {
            assert_eq!(
                buf_unified[(x, y)].symbol(),
                buf_back[(x, y)].symbol(),
                "cell ({x}, {y}) mismatch after toggling back to unified"
            );
        }
    }
}

#[test]
fn test_side_by_side_diff_layout_and_toggle() {
    let Some(out) = load_scrollbar_grab_drag() else {
        return;
    };
    let mut state = AppState::new(
        out,
        "scrollbar-grab-drag".into(),
        temp_notes_path(),
        diffuse_render::DiffuseTheme::dark(),
    );

    let (w, h) = (120, 36);
    let buf_unified = state.render_to_buffer(w, h);

    // Toggle side-by-side using TuiCommand::ToggleSideBySide
    state.execute(TuiCommand::ToggleSideBySide);
    assert!(state.side_by_side);

    let buf_split = state.render_to_buffer(w, h);

    // Main area width excludes scrollbar column (at x = w - 1)
    let content_w = (w - 1) as usize;
    let (left_w, right_w) = diffuse_render::split_pane_widths(content_w);
    assert_eq!(left_w + 1 + right_w, content_w);
    let divider_col = left_w as u16;

    // Check that center column divider '│' appears in diff rows in the split
    // buffer
    let divider_rows: Vec<u16> = (0..buf_split.area().height)
        .filter(|&y| buf_split[(divider_col, y)].symbol() == "│")
        .collect();
    assert!(
        !divider_rows.is_empty(),
        "split dual-pane diff must render center divider '│' at column {divider_col}"
    );

    // Toggle back to unified
    state.execute(TuiCommand::ToggleSideBySide);
    assert!(!state.side_by_side);

    let buf_back = state.render_to_buffer(w, h);
    for y in 0..h {
        for x in 0..w {
            assert_eq!(
                buf_unified[(x, y)].symbol(),
                buf_back[(x, y)].symbol(),
                "cell ({x}, {y}) mismatch after toggling back to unified"
            );
        }
    }
}

#[test]
fn test_side_by_side_peer_group_gutter_icons() {
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -5,3 +5,6 @@\n \n-use std::fmt::{self, Write};\n+use std::{\n+    borrow::Cow,\n+    fmt::{self, Write},\n+};\n \n";
    let output = run_pipeline_full(diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        output,
        "test".into(),
        temp_notes_path(),
        diffuse_render::DiffuseTheme::dark(),
    );
    state.side_by_side = true;
    let (w, h) = (120, 24);
    let buf = state.render_to_buffer(w, h);
    let mut screen = String::new();
    for y in 0..h {
        for x in 0..w {
            screen.push_str(buf[(x, y)].symbol());
        }
        screen.push('\n');
    }
    // Peer group heavy box frame spans all slots on both active and blank
    // panes to the left of line numbers: top mod row draws ┌ ...~- on the left
    // and ┌ ...~+ on the right; continuation adds draw │ ... + / └ ... + on
    // the right and matching │ / └ on the blank left.
    assert!(
        screen.contains("┌6~-use std::fmt::{self, Write};") && screen.contains("┌ 6~+use std::{"),
        "top grouped mod row must draw ┌6~- on left and ┌ 6~+ on right:\n{screen}"
    );
    assert!(
        screen.contains(" │   ") && screen.contains("│ 7 +    borrow::Cow,"),
        "middle grouped add row must draw │ 7 + on right and │ on blank left:\n{screen}"
    );
    assert!(
        screen.contains(" └   ") && screen.contains("└ 9 +};"),
        "bottom grouped add row must draw └ 9 + on right and └ on blank left:\n{screen}"
    );
}

#[test]
fn test_tui_expanded_mod_inside_peer_group_merges_box_with_tee() {
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -5,3 +5,6 @@\n \n-use std::fmt::{self, Write};\n+use std::{\n+    borrow::Cow,\n+    fmt::{self, Write},\n+};\n \n";
    let output = run_pipeline_full(diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        output,
        "test".into(),
        temp_notes_path(),
        diffuse_render::DiffuseTheme::dark(),
    );
    state.side_by_side = false;

    // Expand the grouped Mod row (line 6) in unified mode
    let mod_flat_idx = state
        .flat
        .iter()
        .position(|fr| {
            state
                .row_of(fr)
                .is_some_and(|r| r.kind == diffuse_core::parse::RowKind::Mod)
        })
        .expect("must find grouped Mod row");
    state.row_idx = mod_flat_idx;
    state.toggle_expand_all_mods();

    let (w, h) = (100, 24);
    let buf = state.render_to_buffer(w, h);
    let mut screen = String::new();
    for y in 0..h {
        for x in 0..w {
            screen.push_str(buf[(x, y)].symbol());
        }
        screen.push('\n');
    }

    assert!(
        screen.contains("┌ 6~-use std::fmt::{self, Write};"),
        "expanded Del side at top of peer group must draw ┌ on left and ~- on right:\n{screen}"
    );
    assert!(
        screen.contains("│ 6~+use std::{"),
        "expanded Add side inside peer group must draw │ on left and ~+ on right:\n{screen}"
    );
    assert!(
        screen.contains("│ 7 +    borrow::Cow,"),
        "middle grouped Add row must draw │ on left and + on right:\n{screen}"
    );
    assert!(
        screen.contains("└ 9 +};"),
        "bottom grouped Add row must draw └ on left and + on right:\n{screen}"
    );

    // Narrow viewport wrapping: ┌ ...~- continues with │, short expanded Add
    // stays │ ...~+, and pure Add rows stay │ ... + / └ ... +
    let narrow_buf = state.render_to_buffer(28, 24);
    let mut narrow = String::new();
    for y in 0..24 {
        for x in 0..28 {
            narrow.push_str(narrow_buf[(x, y)].symbol());
        }
        narrow.push('\n');
    }
    assert!(
        narrow.contains("┌ 6~-use std::fmt::{self, W")
            && narrow.contains(" │    rite};")
            && narrow.contains("│ 6~+use std::{")
            && narrow.contains("│ 7 +    borrow::Cow,")
            && narrow.contains("└ 9 +};"),
        "narrow wrapped expanded mod inside peer group must maintain heavy ┌/│/└ frame:\n{narrow}"
    );
}

#[test]
fn test_tui_expanded_mods_merge_dels_up_and_adds_down_in_scrollbar_geometry() {
    let Some(out) = load_scrollbar_grab_drag() else {
        return;
    };
    let mut state = AppState::new(
        out,
        "test".into(),
        temp_notes_path(),
        diffuse_render::DiffuseTheme::dark(),
    );
    state.side_by_side = false;
    state.toggle_expand_all_mods();

    // Locate app/geometry.rs line 231 (top of the 5x2 peer group)
    let fi = state
        .base_output
        .files
        .iter()
        .position(|f| f.path.ends_with("app/geometry.rs"))
        .expect("app/geometry.rs must exist");
    let target_idx = state
        .flat
        .iter()
        .position(|fr| {
            fr.file_idx == fi && state.row_of(fr).is_some_and(|r| r.old_line == Some(231))
        })
        .expect("must find line 231");
    state.row_idx = (target_idx + 10).min(state.flat.len().saturating_sub(1));
    state.vis_line = 0;

    // Reflowed expanded mods inside peer group merge all 5 deletions above both
    // additions, framed cleanly by heavy ┌ / │ / └ on the left of line numbers
    let buf = state.render_to_buffer(140, 40);
    let dx = state.last_diff_x as u16;
    let mut lines = Vec::new();
    for y in 0..40 {
        let mut s = String::new();
        for x in dx..140 {
            s.push_str(buf[(x, y)].symbol());
        }
        lines.push(s);
    }
    let idx_231 = lines
        .iter()
        .position(|l| l.starts_with(" ┌ 231") && l.contains(" -"))
        .unwrap_or_else(|| panic!("must render ┌ 231 ... -:\n{}", lines.join("\n")));
    let screen = lines[idx_231..idx_231 + 7].join("\n");
    assert!(
        lines[idx_231].starts_with(" ┌ 231")
            && lines[idx_231].contains(" -")
            && lines[idx_231 + 1].starts_with(" │ 232")
            && lines[idx_231 + 1].contains("~-")
            && lines[idx_231 + 2].starts_with(" │ 233")
            && lines[idx_231 + 2].contains(" -")
            && lines[idx_231 + 3].starts_with(" │ 234")
            && lines[idx_231 + 3].contains("~-")
            && lines[idx_231 + 4].starts_with(" │ 235")
            && lines[idx_231 + 4].contains(" -")
            && lines[idx_231 + 5].starts_with(" │")
            && lines[idx_231 + 5].contains("243~+")
            && lines[idx_231 + 6].starts_with(" └")
            && lines[idx_231 + 6].contains("244~+"),
        "expected reflowed dels (231..235) followed by adds (243..244) with heavy group frame on left:\n{screen}"
    );
}

#[test]
fn test_side_by_side_grouped_deletion_gutter_icon() {
    let diff = "diff --git a/test.rs b/test.rs\n--- a/test.rs\n+++ b/test.rs\n@@ -53,3 +67,3 @@\n-    /// movs, notes). At most five segments exist, stored inline. Empty when\n-    /// [`FileCounts::is_empty`].\n-    pub fn segments(&self) -> SmallVec<[CountSegment; 5]> {\n+    /// movs, notes, in_progress, resolved). At most seven segments exist,\n+    /// stored inline. Empty when [`FileCounts::is_empty`].\n+    pub fn segments(&self) -> SmallVec<[CountSegment; 7]> {\n";
    let output = run_pipeline_full(diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        output,
        "test".into(),
        temp_notes_path(),
        diffuse_render::DiffuseTheme::dark(),
    );
    state.side_by_side = true;
    let (w, h) = (120, 24);
    let buf = state.render_to_buffer(w, h);
    let mut screen = String::new();
    for y in 0..h {
        for x in 0..w {
            screen.push_str(buf[(x, y)].symbol());
        }
        screen.push('\n');
    }
    // Peer group mod rows draw heavy box frame on the left of line numbers and
    // ~- on left / ~+ on right (line 53/67 starts with ┌53~-/┌67~+, wrapped
    // bottom line 54/68 draws │54~-/│68~+ on seg 0 and closes with └ on its
    // final wrapped segment on both panes).
    assert!(
        screen.contains("┌53~-")
            && screen.contains("┌67~+")
            && screen.contains("│54~-")
            && screen.contains("│68~+")
            && screen.contains("└    "),
        "screen must contain peer group heavy box-framed split mod icons '┌53~-'/'┌67~+', '│54~-'/'│68~+', and wrapped closing '└    ':\n{screen}"
    );
    assert!(
        !screen.contains("┌~") && !screen.contains("│~") && !screen.contains("└~"),
        "split mode must not draw '~' in the box-frame column on grouped mod rows:\n{screen}"
    );
    // The reflowed words render on both sides (struck "five" left,
    // filled "in_progress, resolved" right; "seven" itself straddles the
    // pane divider so only its fragments are contiguous).
    assert!(
        screen.contains("five") && screen.contains("in_progress"),
        "screen must show the reflowed runs:\n{screen}"
    );
}

#[test]
fn test_compound_mod_group_side_by_side_moved_src_struck() {
    let Some(out) = load_scrollbar_grab_drag() else {
        return;
    };
    let mut state = AppState::new(
        out,
        "test".into(),
        temp_notes_path(),
        diffuse_render::DiffuseTheme::dark(),
    );
    state.side_by_side = true;

    // Find row 294 in flat rows (file 3 app/dispatch.rs)
    let mut target_idx = None;
    for (idx, item) in state.flat.iter().enumerate() {
        if let Some(r) = state.row_of(item)
            && r.old_line == Some(294)
        {
            target_idx = Some(idx);
            break;
        }
    }
    let target_idx = target_idx.expect("must find old line 294 in flat list");
    state.row_idx = target_idx;
    state.vis_line = 0;

    let (w, h) = (200, 40);
    let buf = state.render_to_buffer(w, h);

    // Locate the line containing wrapped_glyph_hit
    let mut found_struck = false;
    for y in 0..h {
        let mut line_str = String::new();
        for x in 0..w {
            line_str.push_str(buf[(x, y)].symbol());
        }
        if line_str.contains("wrapped_glyph_hit") {
            // Verify old line 294 has |pat: &str| on the left pane and it is
            // struck out
            assert!(
                line_str.contains("|pat: &str| "),
                "left pane must include moved source text:\n{line_str}"
            );
            let pat_pos = line_str.find("|pat: &str| ").unwrap();
            for x in (pat_pos as u16)..(pat_pos as u16 + 12) {
                let cell = &buf[(x, y)];
                if cell
                    .modifier
                    .contains(ratatui::style::Modifier::CROSSED_OUT)
                {
                    found_struck = true;
                    break;
                }
            }
            break;
        }
    }
    assert!(
        found_struck,
        "old line 294 moved-src span must have CROSSED_OUT strikethrough in split mode"
    );
}

#[test]
fn test_scrollbar_grab_drag_peer_del_row_moved_src_struck() {
    let Some(out) = load_scrollbar_grab_drag() else {
        return;
    };
    let mut state = AppState::new(
        out,
        "test".into(),
        temp_notes_path(),
        diffuse_render::DiffuseTheme::dark(),
    );

    // Find old line 233 in flat rows (app/geometry.rs). The line
    // `                .round()` is deleted inside the 5×2 scrollbar thumb
    // reflow and its `.round()` call travels into the preceding `let
    // prop_thumb` line, so the deletion row carries both a plain Del prefix and
    // a moved-out MovedSrc run.
    let mut target_idx = None;
    for (idx, item) in state.flat.iter().enumerate() {
        if let Some(r) = state.row_of(item)
            && r.old_line == Some(233)
            && r.old_text().contains(".round()")
        {
            target_idx = Some(idx);
            break;
        }
    }
    let target_idx = target_idx.expect("must find old line 233 in flat list");
    state.row_idx = target_idx;
    state.vis_line = 0;

    let (w, h) = (200, 40);
    let buf = state.render_to_buffer(w, h);
    let dx = state.last_diff_x as u16;

    // Locate the deleted line containing the moved-out `.round()` token.
    let mut found_line = false;
    let mut found_struck = false;
    let mut found_non_struck_head = false;
    for y in 0..h {
        let mut line_str = String::new();
        for x in dx..w {
            line_str.push_str(buf[(x, y)].symbol());
        }
        if line_str.contains("                .round()") {
            found_line = true;
            let moved_byte = line_str.find(".round()").unwrap();
            let moved_col = dx + line_str[..moved_byte].chars().count() as u16;
            let head_col = moved_col - 4;

            // Plain Del indentation before `.round()` must not have CROSSED_OUT
            let head_cell = &buf[(head_col, y)];
            if !head_cell
                .modifier
                .contains(ratatui::style::Modifier::CROSSED_OUT)
            {
                found_non_struck_head = true;
            }

            // Moved-out token (`.round()`) must have CROSSED_OUT
            let moved_cell = &buf[(moved_col, y)];
            if moved_cell
                .modifier
                .contains(ratatui::style::Modifier::CROSSED_OUT)
            {
                found_struck = true;
            }
            break;
        }
    }
    assert!(found_line, "must find old line 233 rendered in buffer");
    assert!(
        found_non_struck_head,
        "plain deletion indentation before .round() must not be struck out on the del row"
    );
    assert!(
        found_struck,
        "moved-out source token .round() must be struck out (CROSSED_OUT) on the del row"
    );
}

#[test]
fn test_scrollbar_grab_drag_unified_mod_row_renders_moved_src_struck() {
    let Some(out) = load_scrollbar_grab_drag() else {
        return;
    };
    let mut state = AppState::new(
        out,
        "test".into(),
        temp_notes_path(),
        diffuse_render::DiffuseTheme::dark(),
    );

    // Row 292/360 in `app/geometry.rs` is a paired `Mod` row inside the 3×2
    // doc-comment wrap group whose `. The thumb` relocated to row 290/359 (a
    // different slot). In unified mode, moved-out text must render struck
    // through on the source `Mod` row rather than vanishing.
    let target_idx = state
        .flat
        .iter()
        .position(|item| {
            state
                .row_of(item)
                .is_some_and(|r| r.old_line == Some(292) && r.new_line == Some(360))
        })
        .expect("must find 292/360 in flat list");
    state.row_idx = target_idx;
    state.vis_line = 0;

    let (w, h) = (200, 40);
    let buf = state.render_to_buffer(w, h);

    let mut found_line = false;
    let mut found_moved_src = false;
    let mut moved_src_struck = false;
    for y in 0..h {
        let line_str: String = (0..w).map(|x| buf[(x, y)].symbol()).collect();
        if line_str.contains("follows smoothly through [`Self::scrollbar_thumb_for`]") {
            found_line = true;
            if let Some(pos) = line_str.find(". The thumb") {
                found_moved_src = true;
                // Check the `t` of `thumb` inside `. The thumb`.
                let thumb_x = (pos + ". The ".len()) as u16;
                moved_src_struck = buf[(thumb_x, y)]
                    .modifier
                    .contains(ratatui::style::Modifier::CROSSED_OUT);
            }
            break;
        }
    }

    assert!(found_line, "must find 292/360 rendered in unified buffer");
    assert!(
        found_moved_src,
        "unified Mod row 292/360 must render moved-out `. The thumb` instead of eliding it"
    );
    assert!(
        moved_src_struck,
        "moved-out `. The thumb` on unified Mod row 292/360 must carry CROSSED_OUT"
    );
}

#[test]
fn test_scrollbar_grab_drag_blank_line_is_ctx() {
    let Some(out) = load_scrollbar_grab_drag() else {
        return;
    };
    let mut state = AppState::new(
        out,
        "test".into(),
        temp_notes_path(),
        diffuse_render::DiffuseTheme::dark(),
    );

    // Find dispatch.rs file index
    let (fi, _) = state
        .base_output
        .files
        .iter()
        .enumerate()
        .find(|(_, f)| f.path.to_string_lossy().contains("dispatch.rs"))
        .expect("dispatch.rs must be present");

    let mut matching_rows = Vec::new();
    for item in &state.flat {
        if item.file_idx == fi
            && let Some(r) = state.row_of(item)
            && (r.old_line == Some(262) || r.new_line == Some(257))
        {
            matching_rows.push(r);
        }
    }

    assert_eq!(
        matching_rows.len(),
        1,
        "blank line between changes must not be split into separate Add and Del rows: {matching_rows:?}"
    );
    assert_eq!(matching_rows[0].kind, diffuse_core::parse::RowKind::Ctx);
    assert_eq!(matching_rows[0].old_line, Some(262));
    assert_eq!(matching_rows[0].new_line, Some(257));

    let row_flat_idx = state
        .flat
        .iter()
        .position(|it| {
            it.file_idx == fi && state.row_of(it).is_some_and(|r| r.old_line == Some(262))
        })
        .expect("must find line 262 in flat");
    state.row_idx = row_flat_idx;
    state.vis_line = 0;
    let (w, h) = (200, 40);
    let buf = state.render_to_buffer(w, h);
    for y in 0..h {
        let mut line_str = String::new();
        for x in 0..w {
            line_str.push_str(buf[(x, y)].symbol());
        }
        if line_str.contains("257") || line_str.contains("262") {
            assert!(
                !line_str.contains("257~+"),
                "must not render as 257~+: {line_str}"
            );
            assert!(
                !line_str.contains("262 -"),
                "must not render as 262 -: {line_str}"
            );
        }
    }
}

#[test]
fn test_scrollbar_grab_drag_closure_param_moved_with_trailing_space() {
    let Some(out) = load_scrollbar_grab_drag() else {
        return;
    };
    let mut state = AppState::new(
        out,
        "test".into(),
        temp_notes_path(),
        diffuse_render::DiffuseTheme::dark(),
    );

    let (fi, file) = state
        .base_output
        .files
        .iter()
        .enumerate()
        .find(|(_, f)| f.path.to_string_lossy().contains("dispatch.rs"))
        .expect("dispatch.rs must be present");

    // Check WireRow / OutputRow level:
    // Row 288 (Add/Mod) must receive "|pat: &str| " as MovedTgt
    let row_288 = file
        .hunks
        .iter()
        .flat_map(|h| &h.rows)
        .find(|r| r.new_line == Some(288))
        .expect("must find row 288 in dispatch.rs");

    let moved_tgt_text: String = row_288
        .runs
        .iter()
        .filter(|r| r.kind == diffuse_core::merge::RunKind::MovedTgt)
        .map(|r| r.text.as_str())
        .collect();
    assert_eq!(
        moved_tgt_text, "|pat: &str| ",
        "Row 288 must contain '|pat: &str| ' with trailing space as MovedTgt"
    );

    // Row 289 (Mod paired with old 294) must have MovedSrc "|pat: &str| " and
    // NO Del whitespace
    let row_289 = file
        .hunks
        .iter()
        .flat_map(|h| &h.rows)
        .find(|r| r.new_line == Some(289))
        .expect("must find row 289 in dispatch.rs");

    assert!(
        row_289
            .runs
            .iter()
            .any(|r| r.kind == diffuse_core::merge::RunKind::MovedSrc && r.text == "|pat: &str| "),
        "Row 289 must contain '|pat: &str| ' with trailing space as MovedSrc, got: {:?}",
        row_289.runs
    );

    let has_struck_whitespace = row_289
        .runs
        .iter()
        .any(|r| r.kind == diffuse_core::merge::RunKind::Del && r.text.trim().is_empty());
    assert!(
        !has_struck_whitespace,
        "Row 289 must not have any struck whitespace Del runs"
    );

    // Now render in TUI buffer to ensure visual display does not strike out
    // space
    let target_idx = state.flat.iter().position(|it| {
        it.file_idx == fi && state.row_of(it).is_some_and(|r| r.new_line == Some(289))
    });
    let target_idx = target_idx.expect("must find line 289 in flat list");
    state.row_idx = target_idx;
    state.vis_line = 0;

    let (w, h) = (200, 80);
    let buf = state.render_to_buffer(w, h);

    // Inspect rendered lines around 288 and 289
    let mut found_288 = false;
    let mut found_289 = false;
    for y in 0..h {
        let mut line_str = String::new();
        for x in 0..w {
            line_str.push_str(buf[(x, y)].symbol());
        }
        if line_str.contains("let hit = |pat: &str| {") {
            found_288 = true;
        }
        if line_str.contains("wrapped_glyph_hit") {
            found_289 = true;
            // The moved-out `|pat: &str| ` span (including its trailing space)
            // renders struck through immediately before `wrapped_glyph_hit`,
            // while leading indentation before it stays unstruck.
            let moved_byte = line_str
                .find("|pat: &str| wrapped_glyph_hit")
                .expect("row 289 must render moved-out `|pat: &str| ` before wrapped_glyph_hit");
            let moved_col = line_str[..moved_byte].chars().count();
            let wgh_col = moved_col + "|pat: &str| ".chars().count();
            for x in 0..moved_col {
                let cell = &buf[(x as u16, y)];
                assert!(
                    !cell
                        .modifier
                        .contains(ratatui::style::Modifier::CROSSED_OUT),
                    "Indentation before moved-out `|pat: &str| ` on row 289 must not be struck out, found at col {x}: {cell:?}"
                );
            }
            for x in moved_col..wgh_col {
                let cell = &buf[(x as u16, y)];
                assert!(
                    cell.modifier
                        .contains(ratatui::style::Modifier::CROSSED_OUT),
                    "Moved-out `|pat: &str| ` on row 289 must be struck out at col {x}: {cell:?}"
                );
            }
        }
    }
    assert!(found_288, "must find line 288 in rendered buffer");
    assert!(found_289, "must find line 289 in rendered buffer");
}

#[test]
fn test_scrollbar_grab_drag_geometry_lines_241_242_are_pure_add() {
    let Some(out) = load_scrollbar_grab_drag() else {
        return;
    };
    let file = out
        .files
        .iter()
        .find(|f| f.path.to_string_lossy().contains("geometry.rs"))
        .expect("geometry.rs must be present");

    let row_241 = file
        .hunks
        .iter()
        .flat_map(|h| &h.rows)
        .find(|r| r.new_line == Some(241))
        .expect("must find row 241 in geometry.rs");
    assert_eq!(
        row_241.kind,
        diffuse_tui::core::parse::RowKind::Add,
        "Row 241 (min_thumb) must be a pure Add row, got: {:?}",
        row_241.kind
    );
    assert!(
        !row_241
            .runs
            .iter()
            .any(|r| r.kind == diffuse_tui::core::merge::RunKind::MovedTgt),
        "Row 241 must not contain MovedTgt runs, got: {:?}",
        row_241.runs
    );

    let row_242 = file
        .hunks
        .iter()
        .flat_map(|h| &h.rows)
        .find(|r| r.new_line == Some(242))
        .expect("must find row 242 in geometry.rs");
    assert_eq!(
        row_242.kind,
        diffuse_tui::core::parse::RowKind::Add,
        "Row 242 (.clamp) must be a pure Add row, got: {:?}",
        row_242.kind
    );
    assert!(
        !row_242
            .runs
            .iter()
            .any(|r| r.kind == diffuse_tui::core::merge::RunKind::MovedTgt),
        "Row 242 must not contain MovedTgt runs, got: {:?}",
        row_242.runs
    );
}

#[test]
fn test_side_by_side_suppresses_expanded_mods_and_returns_on_unified() {
    let diff = "diff --git a/test.rs b/test.rs\n--- a/test.rs\n+++ b/test.rs\n@@ -1,3 +1,3 @@\n fn main() {\n-    let a = 1;\n+    let a = 10;\n }\n";
    let output = run_pipeline_full(diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        output,
        "test".into(),
        temp_notes_path(),
        diffuse_render::DiffuseTheme::dark(),
    )
    .with_expand_mods(Some(true))
    .with_side_by_side(true);

    assert!(state.side_by_side);
    assert_eq!(state.expand_mods, Some(true));
    assert_eq!(state.expanded_mods.len(), 1);

    // 1. In side-by-side mode, flat rows must NOT have ExpandedMod rows
    assert!(
        !state.flat.iter().any(|r| r.is_expanded_mod()),
        "side-by-side mode must not have expanded mod rows in flat list"
    );

    // 2. Render buffer in side-by-side mode: mod row must only appear ONCE, no
    //    duplicate
    let (w, h) = (165, 24);
    let buf_sbs = state.render_to_buffer(w, h);
    let mut screen_sbs = String::new();
    for y in 0..h {
        let mut line = String::new();
        for x in 0..w {
            line.push_str(buf_sbs[(x, y)].symbol());
        }
        screen_sbs.push_str(&line);
        screen_sbs.push('\n');
    }
    // Gutter box glyphs ┌ and └ must NOT appear in side-by-side
    assert!(!screen_sbs.contains("┌-"));
    assert!(!screen_sbs.contains("└+"));

    // Check that "let a =" appears in exactly one line of content
    let mod_occurrences = screen_sbs.lines().filter(|l| l.contains("let a =")).count();
    assert_eq!(
        mod_occurrences, 1,
        "mod row must be rendered exactly once in side-by-side mode, but appeared {mod_occurrences} times:\n{screen_sbs}"
    );

    // 3. Key shortcut 'e' (ToggleExpandAllMods) must be disabled in
    //    side-by-side
    state.execute(TuiCommand::ToggleExpandAllMods);
    assert!(
        !state.flat.iter().any(|r| r.is_expanded_mod()),
        "ToggleExpandAllMods must be disabled in side-by-side mode"
    );

    // 4. Enter on mod row (ToggleCollapseFile(None)) must be disabled in
    //    side-by-side
    state.execute(TuiCommand::ToggleCollapseFile(None));
    assert!(
        !state.flat.iter().any(|r| r.is_expanded_mod()),
        "ToggleCollapseFile on mod row must be disabled in side-by-side mode"
    );

    // 5. Switching back to unified mode (ToggleSideBySide via '\') restores
    //    expanded mods!
    state.execute(TuiCommand::ToggleSideBySide);
    assert!(!state.side_by_side);
    assert!(
        state.flat.iter().any(|r| r.is_expanded_mod()),
        "switching back to unified mode must restore expanded mod rows"
    );

    let buf_unified = state.render_to_buffer(w, h);
    let mut screen_unified = String::new();
    for y in 0..h {
        let mut line = String::new();
        for x in 0..w {
            line.push_str(buf_unified[(x, y)].symbol());
        }
        screen_unified.push_str(&line);
        screen_unified.push('\n');
    }
    assert!(screen_unified.contains("~-    let a = 1;"));
    assert!(screen_unified.contains("~+    let a = 10;"));

    // 6. Switching to side-by-side again turns off expanded mods again!
    state.execute(TuiCommand::ToggleSideBySide);
    assert!(state.side_by_side);
    assert!(
        !state.flat.iter().any(|r| r.is_expanded_mod()),
        "switching back to side-by-side mode must suppress expanded mod rows again"
    );
}

#[test]
fn test_branch_badge_single_commit_range_vs_merge_commit() {
    use diffuse_core::{GitCompare, ReviewSpec};
    use diffuse_git::testing::{commit_files, commit_index_with_parents, init_repo};

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let repo = init_repo(dir).expect("init_repo");

    let c1 = commit_files(&repo, "c1", &[("file.rs", "fn a() {}\n")]).expect("c1");
    let c2 = commit_files(&repo, "c2", &[("file.rs", "fn a() { 1 }\n")]).expect("c2");
    let c3 = commit_files(&repo, "c3", &[("file.rs", "fn a() { 2 }\n")]).expect("c3");
    let merge_commit =
        commit_index_with_parents(&repo, "merge", &[c1, c2]).expect("create merge commit");

    let s1 = &c1.to_string()[..7];
    let s2 = &c2.to_string()[..7];
    let s3 = &c3.to_string()[..7];
    let s_merge = &merge_commit.to_string()[..7];

    let w = 80;
    let h = 20;

    let make_state = |rev_spec: String| {
        let compare = GitCompare::resolve(&repo, &[rev_spec], false);
        let spec = ReviewSpec::git(dir, compare, vec![], None);
        AppState::from_spec(
            sample_output(),
            spec,
            diffuse_tui::render::DiffuseTheme::dark(),
        )
    };

    // 1. Single commit range (c1..c2): represents 1 commit, displays c2^!
    {
        let mut state = make_state(format!("{c1}..{c2}"));
        let buf = state.render_to_buffer(w, h);
        let row_0: String = (0..w).map(|x| buf[(x, 0)].symbol()).collect();
        assert!(
            row_0.contains(&format!("{s2}^!")),
            "Header must display single-commit range with caret-bang: {row_0}"
        );
        assert!(!row_0.contains(&format!("{s1}..{s2}")));
    }

    // 2. Multi-commit range (c1..c3): represents 2 commits, displays c1..c3
    {
        let mut state = make_state(format!("{c1}..{c3}"));
        let buf = state.render_to_buffer(w, h);
        let row_0: String = (0..w).map(|x| buf[(x, 0)].symbol()).collect();
        assert!(
            row_0.contains(&format!("{s1}..{s3}")),
            "Header must display multi-commit range: {row_0}"
        );
        assert!(!row_0.contains(&format!("{s3}^!")));
    }

    // 3. Merge commit range (c1..merge): merge commit has > 1 parent so end^!
    //    is not the same range based on git semantics; stays start..end
    {
        let mut state = make_state(format!("{c1}..{merge_commit}"));
        let buf = state.render_to_buffer(w, h);
        let row_0: String = (0..w).map(|x| buf[(x, 0)].symbol()).collect();
        assert!(
            row_0.contains(&format!("{s1}..{s_merge}")),
            "Header must retain start..end for merge commit with multiple parents: {row_0}"
        );
        assert!(!row_0.contains(&format!("{s_merge}^!")));
    }

    // 4. Explicit caret-bang on merge commit: displays merge^!
    {
        let mut state = make_state(format!("{merge_commit}^!"));
        let buf = state.render_to_buffer(w, h);
        let row_0: String = (0..w).map(|x| buf[(x, 0)].symbol()).collect();
        assert!(
            row_0.contains(&format!("{s_merge}^!")),
            "Header must display explicit caret-bang on merge commit: {row_0}"
        );
    }

    // 5. Symbolic branch name with caret-bang (e.g. scrollbar-grab-drag^!)
    {
        repo.raw()
            .reference(
                "refs/heads/scrollbar-grab-drag",
                c2,
                gix::refs::transaction::PreviousValue::Any,
                "create branch scrollbar-grab-drag",
            )
            .expect("create branch");

        let mut state = make_state("scrollbar-grab-drag^!".to_string());
        let buf = state.render_to_buffer(w, h);
        let row_0: String = (0..w).map(|x| buf[(x, 0)].symbol()).collect();
        assert!(
            row_0.contains("scrollbar-grab-drag^!"),
            "Header must display symbolic branch name with caret-bang: {row_0}"
        );
    }

    // 6. HEAD with caret-bang (HEAD^!)
    {
        let mut state = make_state("HEAD^!".to_string());
        let buf = state.render_to_buffer(w, h);
        let row_0: String = (0..w).map(|x| buf[(x, 0)].symbol()).collect();
        assert!(
            row_0.contains("HEAD^!"),
            "Header must display HEAD with caret-bang: {row_0}"
        );
    }
}

#[test]
fn test_raw_diff_always_unified_not_split() {
    let output = sample_output();
    let mut state = AppState::new(
        output,
        "test_repo".into(),
        temp_notes_path(),
        diffuse_render::DiffuseTheme::dark(),
    )
    .with_side_by_side(true);

    let (w, h) = (160, 24);
    assert!(state.side_by_side);
    assert!(state.is_side_by_side());

    // 1. In side-by-side visual mode, center divider '│' appears in diff rows
    let buf_sbs = state.render_to_buffer(w, h);
    let (left_w, _right_w) = diffuse_render::split_pane_widths(w.saturating_sub(1) as usize);
    let divider_col = left_w as u16;
    let has_sbs_divider =
        (0..buf_sbs.area().height).any(|y| buf_sbs[(divider_col, y)].symbol() == "│");
    assert!(
        has_sbs_divider,
        "visual side-by-side mode must render center divider"
    );

    // 2. Toggle raw diff [R] -> raw diff mode must ALWAYS be unified (not
    //    split)
    state.execute(TuiCommand::ToggleRawDiff);
    assert!(state.raw_diff);
    assert!(state.side_by_side); // preference preserved
    assert!(
        !state.is_side_by_side(),
        "is_side_by_side must be false in raw diff mode"
    );

    let buf_raw = state.render_to_buffer(w, h);
    // Center divider must NOT appear in raw diff mode
    let has_raw_divider = (3..buf_raw.area().height.saturating_sub(2))
        .any(|y| buf_raw[(divider_col, y)].symbol() == "│");
    assert!(
        !has_raw_divider,
        "raw diff mode must NOT be split into side-by-side panes"
    );

    // Must render standard unified @@ hunk header
    let mut raw_text = String::new();
    for y in 0..buf_raw.area().height {
        for x in 0..w {
            raw_text.push_str(buf_raw[(x, y)].symbol());
        }
    }
    assert!(
        raw_text.contains("@@"),
        "raw diff mode must render unified @@ header"
    );

    // 3. Toggling side-by-side while in raw mode is a no-op (raw mode stays
    //    unified)
    state.execute(TuiCommand::ToggleSideBySide);
    assert!(state.raw_diff);
    assert!(!state.is_side_by_side());

    // 4. Exiting raw diff via [R] restores side-by-side mode
    state.execute(TuiCommand::ToggleRawDiff);
    assert!(!state.raw_diff);
    assert!(
        state.is_side_by_side(),
        "side-by-side mode must be restored on exiting raw diff"
    );

    let buf_restored = state.render_to_buffer(w, h);
    let has_restored_divider =
        (0..buf_restored.area().height).any(|y| buf_restored[(divider_col, y)].symbol() == "│");
    assert!(
        has_restored_divider,
        "center divider must reappear when exiting raw diff"
    );
}

#[test]
fn test_raw_diff_file_and_hunk_headers_colored() {
    let output = sample_output();
    let mut state = AppState::new(
        output,
        "test_repo".into(),
        temp_notes_path(),
        diffuse_render::DiffuseTheme::dark(),
    );

    let (w, h) = (120, 24);
    // Move cursor away from row 0 so file header is in resting state
    state.row_idx = 1;
    // Enter raw diff mode
    state.execute(TuiCommand::ToggleRawDiff);
    assert!(state.raw_diff);

    let buf = state.render_to_buffer(w, h);

    // Locate line with "--- a/" and line with "+++ b/"
    let mut minus_y = None;
    let mut plus_y = None;
    let mut hunk_y = None;

    for y in 0..buf.area().height {
        let mut row_text = String::new();
        for x in 0..w {
            row_text.push_str(buf[(x, y)].symbol());
        }
        if row_text.contains("--- a/") {
            minus_y = Some(y);
        }
        if row_text.contains("+++ b/") {
            plus_y = Some(y);
        }
        if row_text.contains("@@ -") {
            hunk_y = Some(y);
        }
    }

    let my = minus_y.expect("must find --- a/ line in raw mode buffer");
    let py = plus_y.expect("must find +++ b/ line in raw mode buffer");
    let hy = hunk_y.expect("must find @@ hunk header line in raw mode buffer");

    assert_eq!(py, my + 1, "+++ line must immediately follow --- line");

    // Check color of current file headers: brightened current file header
    // yellow
    let dx = state.last_diff_x as u16;
    let minus_cell = &buf[(dx, my)];
    assert_eq!(
        minus_cell.fg,
        ratatui::style::Color::Rgb(255, 225, 74),
        "minus line must be colored in current file header yellow"
    );
    let plus_cell = &buf[(dx, py)];
    assert_eq!(
        plus_cell.fg,
        ratatui::style::Color::Rgb(255, 225, 74),
        "plus line must be colored in current file header yellow"
    );

    // Check color of hunk header: hunk header purple in dark mode
    let at_x = (0..w)
        .find(|&x| buf[(x, hy)].symbol() == "@")
        .expect("must find @ in hunk header row");
    let hunk_cell = &buf[(at_x, hy)];
    assert_eq!(
        hunk_cell.fg,
        ratatui::style::Color::Rgb(196, 102, 255),
        "hunk header @@ must be colored in hunk header purple"
    );
}

#[test]
fn test_tui_expanded_mod_row_continuation_box_glyphs() {
    let long_line_old = "old_val_prefix_".repeat(8);
    let long_line_new = "new_val_prefix_".repeat(8);
    let diff = format!(
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,1 +1,1 @@\n-{long_line_old}\n+{long_line_new}\n"
    );
    let output = run_pipeline_full(&diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        output,
        "test".into(),
        temp_notes_path(),
        diffuse_render::DiffuseTheme::dark(),
    )
    .with_expand_mods(Some(true));

    assert!(!state.expanded_mods.is_empty());

    // Render at width 60 so that ~120 chars wraps into multiple visual lines
    let (w, h) = (60, 24);
    let buf = state.render_to_buffer(w, h);
    let mut screen_lines = Vec::new();
    for y in 0..h {
        let mut line = String::new();
        for x in 0..w {
            line.push_str(buf[(x, y)].symbol());
        }
        screen_lines.push(line);
    }

    let mod_lines: Vec<&String> = screen_lines[4..10].iter().collect();

    assert_eq!(
        mod_lines.len(),
        6,
        "expected 6 visual segments (3 del + 3 add): {mod_lines:#?}"
    );

    // Ungrouped expanded mods carry no box borders on either primary or
    // continuation segments (slice the gutter so the rightmost scrollbar `│`
    // does not collide with the box-bar check).
    let gutter = |s: &str| -> String { s.chars().take(10).collect() };
    assert!(
        gutter(mod_lines[0]).contains("~-"),
        "del line 0 must have '~-'"
    );
    assert!(
        !gutter(mod_lines[0]).contains('┌'),
        "del line 0 must not have ┌"
    );
    assert!(
        !gutter(mod_lines[1]).contains('│'),
        "del cont 1 must not have │"
    );
    assert!(
        !gutter(mod_lines[2]).contains('│'),
        "del cont 2 must not have │"
    );
    assert!(
        gutter(mod_lines[3]).contains("~+"),
        "add line 0 must have '~+'"
    );
    assert!(
        !gutter(mod_lines[3]).contains('└'),
        "add line 0 must not have └"
    );
    assert!(
        !gutter(mod_lines[4]).contains('│'),
        "add cont 1 must not have │"
    );
    assert!(
        !gutter(mod_lines[5]).contains('└'),
        "add cont 2 must not have └"
    );
}

#[test]
fn test_theme_scrollbar_palette_agents_md_moved_tgt_renders_as_context() {
    let Some(out) = load_golden_corpus("diffuse/theme-scrollbar-palette") else {
        return;
    };
    let theme = diffuse_render::DiffuseTheme::dark();
    let mut state = AppState::new(out, "test".into(), temp_notes_path(), theme);

    let (fi, file) = state
        .base_output
        .files
        .iter()
        .enumerate()
        .find(|(_, f)| f.path == Path::new("AGENTS.md"))
        .expect("AGENTS.md must be present");

    let row_21 = file
        .hunks
        .iter()
        .flat_map(|h| &h.rows)
        .find(|r| r.new_line == Some(21))
        .expect("must find new line 21 in AGENTS.md");
    let moved_tgt_text: String = row_21
        .runs
        .iter()
        .filter(|r| r.kind == diffuse_core::merge::RunKind::MovedTgt)
        .map(|r| r.text.as_str())
        .collect();
    assert!(
        moved_tgt_text.contains("the pi review extension"),
        "row 21 must mark relocated 'the pi review extension' as MovedTgt, got runs: {:?}",
        row_21.runs
    );

    let row_19 = file
        .hunks
        .iter()
        .flat_map(|h| &h.rows)
        .find(|r| r.old_line == Some(19))
        .expect("must find old line 19 in AGENTS.md");
    let moved_src_text: String = row_19
        .runs
        .iter()
        .filter(|r| r.kind == diffuse_core::merge::RunKind::MovedSrc)
        .map(|r| r.text.as_str())
        .collect();
    assert!(
        moved_src_text.contains("the pi review extension"),
        "old line 19 must mark relocated 'the pi review extension' as MovedSrc, got runs: {:?}",
        row_19.runs
    );

    // Render row 21 in the TUI buffer and verify "the pi review extension"
    // carries the same neutral/context background as "The workspace also
    // holds", not the add-fill highlight background.
    let target_idx = state
        .flat
        .iter()
        .position(|it| {
            it.file_idx == fi && state.row_of(it).is_some_and(|r| r.new_line == Some(21))
        })
        .expect("must find line 21 in flat list");
    state.row_idx = target_idx.saturating_sub(2);
    state.vis_line = 0;

    let (w, h) = (160, 40);
    let buf = state.render_to_buffer(w, h);
    let mut checked = false;
    for y in 0..h {
        let mut line_str = String::new();
        for x in 0..w {
            line_str.push_str(buf[(x, y)].symbol());
        }
        if let Some(ctx_pos) = line_str.find("The workspace also holds")
            && let Some(mov_pos) = line_str.find("the pi review extension")
        {
            checked = true;
            let ctx_bg = buf[(ctx_pos as u16, y)].bg;
            for x in mov_pos..mov_pos + "the pi review extension".len() {
                assert_eq!(
                    buf[(x as u16, y)].bg,
                    ctx_bg,
                    "MovedTgt cell at col {x} must render with context bg {ctx_bg:?}, not add-fill bg {:?}: {line_str}",
                    buf[(x as u16, y)].bg
                );
            }
        }
    }
    assert!(checked, "must find rendered line 21 in TUI buffer");
}

#[test]
fn test_split_mod_rows_use_del_add_gutter_number_styling() {
    use diffuse_render::{
        ansi::Color as YColor,
        theme::{Cursor, DiffKind, DiffuseTheme},
    };
    use ratatui::style::{Color as RColor, Modifier};

    let Some(out) = load_golden_corpus("diffuse/scrollbar-grab-drag") else {
        return;
    };

    let to_ratatui = |c: YColor| match c {
        YColor::Fixed(idx) => RColor::Indexed(idx),
        YColor::Rgb(r, g, b) => RColor::Rgb(r, g, b),
        _ => RColor::Reset,
    };

    let theme = DiffuseTheme::dark();
    let del_gutter = theme.palette[Cursor::Rest][DiffKind::Del].gutter;
    let add_gutter = theme.palette[Cursor::Rest][DiffKind::Add].gutter;
    let mod_icon = theme.palette[Cursor::Rest][DiffKind::Mod].gutter.icon;

    let mut state = AppState::new(out, "test".into(), temp_notes_path(), theme);
    state.side_by_side = true;

    // Locate a grouped Mod row and an ungrouped Mod row in the corpus.
    let grouped_idx = state
        .flat
        .iter()
        .position(|it| {
            state.row_of(it).is_some_and(|r| {
                r.kind == diffuse_core::parse::RowKind::Mod
                    && r.group.is_some_and(|g| g.is_multiline())
            })
        })
        .expect("scrollbar-grab-drag must contain a multiline grouped Mod row");
    let ungrouped_idx = state
        .flat
        .iter()
        .position(|it| {
            state.row_of(it).is_some_and(|r| {
                r.kind == diffuse_core::parse::RowKind::Mod
                    && r.group.is_none_or(|g| !g.is_multiline())
            })
        })
        .expect("scrollbar-grab-drag must contain an ungrouped Mod row");

    let (w, h) = (180u16, 36u16);

    for (label, target_idx) in [("grouped", grouped_idx), ("ungrouped", ungrouped_idx)] {
        let row = state.row_of(&state.flat[target_idx]).unwrap().clone();
        let old_str = row.old_line.expect("mod row has old_line").to_string();
        let new_str = row.new_line.expect("mod row has new_line").to_string();

        state.row_idx = target_idx;
        state.vis_line = 0;
        let buf = state.render_to_buffer(w, h);

        let mut verified = false;
        let (left_w, _) = diffuse_render::split_pane_widths(state.last_content_width);
        let div_col = left_w as u16;
        for y in 0..h {
            if buf[(div_col, y)].symbol() != "│" {
                continue;
            }
            let left_str: String = (0..div_col).map(|x| buf[(x, y)].symbol()).collect();
            let right_str: String = ((div_col + 1)..w).map(|x| buf[(x, y)].symbol()).collect();
            let line_str = format!("{left_str}│{right_str}");
            let left_pat = format!("{old_str}~-");
            let right_pat = format!("{new_str}~+");
            if let (Some(lb), Some(rb)) = (left_str.find(&left_pat), right_str.find(&right_pat)) {
                let left_num_col = left_str[..lb].chars().count() as u16;
                let left_frame_col = 1u16;
                let left_tilde_col = left_num_col + old_str.len() as u16;
                let left_icon_col = left_tilde_col + 1;
                let right_num_col = div_col + 1 + right_str[..rb].chars().count() as u16;
                let right_frame_col = div_col + 1;
                let right_tilde_col = right_num_col + new_str.len() as u16;
                let right_icon_col = right_tilde_col + 1;

                // Left pane Mod line number & '-' icon use Del gutter styling,
                // '~' uses Mod icon styling.
                let l_cell = &buf[(left_num_col, y)];
                assert_eq!(
                    l_cell.fg,
                    to_ratatui(del_gutter.num.color),
                    "{label} split Mod left line number must use del.num color: {line_str}"
                );
                assert_eq!(
                    l_cell.modifier.contains(Modifier::ITALIC),
                    del_gutter.num.italic,
                    "{label} split Mod left line number must match del.num italic: {line_str}"
                );
                if label == "grouped" {
                    assert_eq!(
                        buf[(left_frame_col, y)].fg,
                        to_ratatui(mod_icon.color),
                        "{label} split Mod left group frame must keep mod.icon color: {line_str}"
                    );
                }
                assert_eq!(
                    buf[(left_tilde_col, y)].fg,
                    to_ratatui(mod_icon.color),
                    "{label} split Mod left '~' icon must use mod.icon color: {line_str}"
                );
                assert_eq!(
                    buf[(left_icon_col, y)].fg,
                    to_ratatui(del_gutter.icon.color),
                    "{label} split Mod left '-' icon must use del.icon color: {line_str}"
                );

                // Right pane Mod line number & '+' icon use Add gutter styling,
                // '~' uses Mod icon styling.
                let r_cell = &buf[(right_num_col, y)];
                assert_eq!(
                    r_cell.fg,
                    to_ratatui(add_gutter.num.color),
                    "{label} split Mod right line number must use add.num color: {line_str}"
                );
                assert_eq!(
                    r_cell.modifier.contains(Modifier::ITALIC),
                    add_gutter.num.italic,
                    "{label} split Mod right line number must match add.num italic: {line_str}"
                );
                if label == "grouped" {
                    assert_eq!(
                        buf[(right_frame_col, y)].fg,
                        to_ratatui(mod_icon.color),
                        "{label} split Mod right group frame must keep mod.icon color: {line_str}"
                    );
                }
                assert_eq!(
                    buf[(right_tilde_col, y)].fg,
                    to_ratatui(mod_icon.color),
                    "{label} split Mod right '~' icon must use mod.icon color: {line_str}"
                );
                assert_eq!(
                    buf[(right_icon_col, y)].fg,
                    to_ratatui(add_gutter.icon.color),
                    "{label} split Mod right '+' icon must use add.icon color: {line_str}"
                );

                verified = true;
                break;
            }
        }
        assert!(verified, "must find {label} split Mod row in TUI buffer");
    }
}

#[test]
fn test_movsrc_and_movtgt_gutter_number_styling() {
    use diffuse_core::wire::MovSide;
    use diffuse_render::{
        ansi::Color as YColor,
        theme::{Cursor, DiffKind, DiffuseTheme},
    };
    use ratatui::style::{Color as RColor, Modifier};

    let Some(out) = load_golden_corpus("diffuse/scrollbar-grab-drag") else {
        return;
    };

    let to_ratatui = |c: YColor| match c {
        YColor::Fixed(idx) => RColor::Indexed(idx),
        YColor::Rgb(r, g, b) => RColor::Rgb(r, g, b),
        _ => RColor::Reset,
    };

    let theme = DiffuseTheme::dark();
    let movsrc_num = theme.palette[Cursor::Rest][DiffKind::MovSrc].gutter.num;
    let movsrc_fg = theme.palette[Cursor::Rest][DiffKind::MovSrc].surface.fg;
    let movsrc_cursor_bg = theme.palette[Cursor::Row][DiffKind::MovSrc].surface.bg;
    let movtgt_num = theme.palette[Cursor::Rest][DiffKind::Add].gutter.num;

    let mut state = AppState::new(out, "test".into(), temp_notes_path(), theme);

    let movsrc_idx = state
        .flat
        .iter()
        .position(|it| {
            state.row_of(it).is_some_and(|r| {
                r.kind == diffuse_core::parse::RowKind::Mov && r.mov_side == Some(MovSide::Src)
            })
        })
        .expect("scrollbar-grab-drag must contain a MovSrc row");
    let movtgt_idx = state
        .flat
        .iter()
        .position(|it| {
            state.row_of(it).is_some_and(|r| {
                r.kind == diffuse_core::parse::RowKind::Mov && r.mov_side == Some(MovSide::Tgt)
            })
        })
        .expect("scrollbar-grab-drag must contain a MovTgt row");

    let src_line = state
        .row_of(&state.flat[movsrc_idx])
        .unwrap()
        .old_line
        .expect("MovSrc row has old_line")
        .to_string();
    let tgt_line = state
        .row_of(&state.flat[movtgt_idx])
        .unwrap()
        .new_line
        .expect("MovTgt row has new_line")
        .to_string();

    for split in [false, true] {
        state.side_by_side = split;
        let (w, h) = (180u16, 36u16);

        // MovSrc: purple fg + italic
        state.row_idx = movsrc_idx;
        state.vis_line = 0;
        let buf = state.render_to_buffer(w, h);
        let mut found_src = false;
        for y in 0..h {
            let line_str: String = (0..w).map(|x| buf[(x, y)].symbol()).collect();
            let search = if split {
                line_str.split('│').next().unwrap_or("")
            } else {
                line_str.as_str()
            };
            if search.contains('≈')
                && let Some(pos) = search.find(&src_line)
            {
                let col = search[..pos].chars().count() as u16;
                let cell = &buf[(col, y)];
                assert_eq!(
                    cell.fg,
                    to_ratatui(movsrc_num.color),
                    "split={split} MovSrc gutter number must use purple movsrc.num color: {line_str}"
                );
                assert!(
                    cell.modifier.contains(Modifier::ITALIC),
                    "split={split} MovSrc gutter number must be italic: {line_str}"
                );
                // Every body cell of a MovSrc row (including re-indented moves)
                // renders in uniform purple fg on deep purple bg with no syntax
                // coloring and no strikethrough.
                if let Some(body_byte) = search.find("self.scroll_to_visual") {
                    let body_col = search[..body_byte].chars().count() as u16;
                    for offset in 0..("self.scroll_to_visual".len() as u16) {
                        let bcell = &buf[(body_col + offset, y)];
                        assert_eq!(
                            bcell.fg,
                            to_ratatui(movsrc_fg),
                            "split={split} MovSrc body col {} must use uniform purple movsrc fg: {line_str}",
                            body_col + offset
                        );
                        assert_eq!(
                            bcell.bg,
                            to_ratatui(movsrc_cursor_bg),
                            "split={split} MovSrc body col {} must use deep purple movsrc bg: {line_str}",
                            body_col + offset
                        );
                        assert!(
                            !bcell.modifier.contains(Modifier::CROSSED_OUT),
                            "split={split} MovSrc body must not carry strikethrough: {line_str}"
                        );
                    }
                }
                found_src = true;
                break;
            }
        }
        assert!(found_src, "must find MovSrc row (split={split})");

        // MovTgt: add gutter number color, non-italic
        state.row_idx = movtgt_idx;
        state.vis_line = 0;
        let buf = state.render_to_buffer(w, h);
        let mut found_tgt = false;
        for y in 0..h {
            let line_str: String = (0..w).map(|x| buf[(x, y)].symbol()).collect();
            let (search, col_offset) = if split {
                let Some(div_byte) = line_str.find('│') else {
                    continue;
                };
                let left = &line_str[..div_byte];
                let right = &line_str[div_byte + '│'.len_utf8()..];
                (right, left.chars().count() as u16 + 1)
            } else {
                (line_str.as_str(), 0)
            };
            if search.contains('≈')
                && let Some(pos) = search.find(&tgt_line)
            {
                let col = col_offset + search[..pos].chars().count() as u16;
                let cell = &buf[(col, y)];
                assert_eq!(
                    cell.fg,
                    to_ratatui(movtgt_num.color),
                    "split={split} MovTgt gutter number must match add num color: {line_str}"
                );
                assert!(
                    !cell.modifier.contains(Modifier::ITALIC),
                    "split={split} MovTgt gutter number must be non-italic: {line_str}"
                );
                found_tgt = true;
                break;
            }
        }
        assert!(found_tgt, "must find MovTgt row (split={split})");
    }
}

#[test]
fn test_indent_only_ctx_rows_anchor_in_hunk_and_highlight_indent_on_ctx_bg() {
    use diffuse_render::{
        ansi::Color as YColor,
        theme::{Cursor, DiffKind, DiffuseTheme},
    };
    use ratatui::style::Color as RColor;

    let Some(out) = load_golden_corpus("diffuse/scrollbar-grab-drag") else {
        return;
    };

    let to_ratatui = |c: YColor| match c {
        YColor::Fixed(idx) => RColor::Indexed(idx),
        YColor::Rgb(r, g, b) => RColor::Rgb(r, g, b),
        _ => RColor::Reset,
    };

    let theme = DiffuseTheme::dark();
    let ctx_bg = theme.palette[Cursor::Rest][DiffKind::Ctx].surface.bg;
    let fill_bg = theme.palette[Cursor::Rest][DiffKind::Mod]
        .surface
        .fill
        .unwrap();

    let mut state = AppState::new(out, "test".into(), temp_notes_path(), theme);

    // Find the re-indented `let hit_indicator =` row in dispatch.rs
    // (indent-only Ctx).
    let target_idx = state
        .flat
        .iter()
        .position(|it| {
            state.row_of(it).is_some_and(|r| {
                r.kind == diffuse_core::parse::RowKind::Ctx
                    && r.has_edit_runs()
                    && r.new_text().contains("let hit_indicator =")
            })
        })
        .expect("scrollbar-grab-drag must emit `let hit_indicator =` as indent-only Ctx");

    // Verify reset_hunk_slices keeps indent-only Ctx anchored as a change row.
    let fi = state.flat[target_idx].file_idx;
    let hi = state.flat[target_idx].hunk_idx().unwrap();
    let hunk = &state.active_output().files[fi].hunks[hi];
    let sliced = diffuse_core::wire::OutputHunk::reset_slices(hunk, 4);
    assert!(
        sliced
            .iter()
            .flat_map(|h| &h.rows)
            .any(|r| r.new_text().contains("let hit_indicator =")),
        "reset_hunk_slices must keep indent-only Ctx rows anchored"
    );

    // Render in unified mode (scroll target into view, then place cursor below
    // it so target renders unselected in Rest state).
    state.side_by_side = false;
    state.row_idx = (target_idx + 2).min(state.flat.len().saturating_sub(1));
    state.vis_line = 0;
    let (w, h) = (160u16, 36u16);
    let buf = state.render_to_buffer(w, h);
    let mut found = false;
    for y in 0..h {
        let line_str: String = (0..w).map(|x| buf[(x, y)].symbol()).collect();
        if let Some(code_byte) = line_str.find("let hit_indicator =") {
            let code_col = line_str[..code_byte].chars().count() as u16;
            assert_eq!(
                buf[(code_col, y)].bg,
                to_ratatui(ctx_bg),
                "indent-only Ctx code must render on ctx bg: {line_str}"
            );
            assert!(
                (0..code_col).any(|x| buf[(x, y)].bg == to_ratatui(fill_bg)),
                "indent-only Ctx must highlight added leading spaces with add fill bg: {line_str}"
            );
            found = true;
            break;
        }
    }
    assert!(found, "must find rendered `let hit_indicator =` row");
}

#[test]
fn test_hunk_and_bottom_gap_divider_expansion_arrows_and_clicks() {
    let Some(out) = load_scrollbar_grab_drag() else {
        return;
    };
    let mut state = AppState::new(
        out,
        "test".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    );
    let (w, h) = (120u16, 40u16);

    // Find a file with at least 2 hunks where hunk 0 has a leading gap, hunk 1
    // has a leading gap, and the file has a trailing gap.
    let (fi, total_hunks) = state
        .base_output
        .files
        .iter()
        .enumerate()
        .find_map(|(fi, f)| {
            (f.hunks.len() >= 2
                && state.hunk_leading_gap(fi, 0) > 0
                && state.hunk_leading_gap(fi, 1) > 0
                && state.hunk_trailing_gap(fi) > 0)
                .then_some((fi, f.hunks.len()))
        })
        .expect("scrollbar-grab-drag must contain a multi-hunk file with top, interior, and bottom gaps");

    let find_line_row = |buf: &ratatui::buffer::Buffer, needle: &str| -> Option<(u16, String)> {
        for y in 0..h {
            let line: String = (0..w).map(|x| buf[(x, y)].symbol()).collect();
            if line.contains(needle) {
                return Some((y, line));
            }
        }
        None
    };

    // 1. Hunk 0 divider (top of file): shows `· {gap} ▲` without `▼` or `more
    //    lines`.
    let gap0_before = state.hunk_leading_gap(fi, 0);
    let hs0_flat = state
        .hunk_starts
        .iter()
        .find(|hs| hs.file == fi && hs.hunk == 0)
        .unwrap()
        .flat;
    state.row_idx = hs0_flat;
    state.vis_line = 0;
    let buf = state.render_to_buffer(w, h);
    let badge0 = format!("──── 1/{total_hunks}");
    let (y0, line0) = find_line_row(&buf, &badge0).expect("hunk 0 divider must render");
    assert!(
        line0.contains(&format!("· {gap0_before} ▲")),
        "hunk 0 divider must show `· {gap0_before} ▲`: {line0:?}"
    );
    assert!(
        !line0.contains('▼') && !line0.contains("more line"),
        "hunk 0 divider must not show ▼ or `more lines`: {line0:?}"
    );

    // Clicking `col - 1` (left edge of 3-char hit area centered on ▲) expands
    // hunk 0 upward (adds context below the divider) and swallows the click.
    let up0_col = line0[..line0.find('▲').unwrap()].chars().count();
    let rows0_before = state.base_output.files[fi].hunks[0].rows.len();
    state.row_idx = hs0_flat + 1;
    state.execute(TuiCommand::MouseClick {
        row: y0 as usize,
        col: up0_col - 1,
        shift: false,
        ctrl: false,
    });
    assert!(
        state.base_output.files[fi].hunks[0].rows.len() > rows0_before,
        "clicking 3-char hit area left of ▲ on hunk 0 divider must expand hunk 0 upward"
    );
    assert!(
        state.hunk_leading_gap(fi, 0) < gap0_before,
        "hunk 0 leading gap must shrink after clicking ▲"
    );

    // 2. Interior hunk 1 divider: shows `· ▼ {gap} ▲`.
    let gap1_before = state.hunk_leading_gap(fi, 1);
    let hs1_flat = state
        .hunk_starts
        .iter()
        .find(|hs| hs.file == fi && hs.hunk == 1)
        .unwrap()
        .flat;
    state.row_idx = hs1_flat;
    state.vis_line = 0;
    let buf = state.render_to_buffer(w, h);
    let badge1 = format!("──── 2/{total_hunks}");
    let (y1, line1) = find_line_row(&buf, &badge1).expect("hunk 1 divider must render");
    assert!(
        line1.contains(&format!("· ▼ {gap1_before} ▲")),
        "interior hunk divider must show `· ▼ {gap1_before} ▲`: {line1:?}"
    );

    // Clicking `col + 1` (right edge of 3-char hit area centered on ▼) expands
    // hunk 0 downward (adds context above the divider) without expanding hunk
    // 1.
    let down1_col = line1[..line1.find('▼').unwrap()].chars().count();
    let h0_rows_before = state.base_output.files[fi].hunks[0].rows.len();
    let h1_rows_before = state.base_output.files[fi].hunks[1].rows.len();
    state.execute(TuiCommand::MouseClick {
        row: y1 as usize,
        col: down1_col + 1,
        shift: false,
        ctrl: false,
    });
    assert!(
        state.base_output.files[fi].hunks[0].rows.len() > h0_rows_before,
        "clicking ▼ on hunk 1 divider must expand previous hunk 0 downward"
    );
    assert_eq!(
        state.base_output.files[fi].hunks[1].rows.len(),
        h1_rows_before,
        "clicking ▼ on hunk 1 divider must not expand hunk 1 upward"
    );

    // Re-render and click ▲ on hunk 1 divider: expands hunk 1 upward only.
    let buf = state.render_to_buffer(w, h);
    let (y1_after, line1_after) =
        find_line_row(&buf, &badge1).expect("hunk 1 divider must still render");
    let up1_col = line1_after[..line1_after.find('▲').unwrap()]
        .chars()
        .count();
    let h0_rows_mid = state.base_output.files[fi].hunks[0].rows.len();
    state.execute(TuiCommand::MouseClick {
        row: y1_after as usize,
        col: up1_col,
        shift: false,
        ctrl: false,
    });
    assert!(
        state.base_output.files[fi].hunks[1].rows.len() > h1_rows_before,
        "clicking ▲ on hunk 1 divider must expand hunk 1 upward"
    );
    assert_eq!(
        state.base_output.files[fi].hunks[0].rows.len(),
        h0_rows_mid,
        "clicking ▲ on hunk 1 divider must not expand hunk 0 downward"
    );

    // 3. Bottom gap divider: shows `──── ▼ {gap} ────` and clicking ▼ expands
    //    the last hunk downward.
    let bot_gap_before = state.hunk_trailing_gap(fi);
    let bot_flat = state
        .flat
        .iter()
        .position(|r| r.file_idx == fi && r.is_bottom_gap_divider())
        .expect("file must have a bottom gap divider");
    state.row_idx = bot_flat;
    state.vis_line = 0;
    let buf = state.render_to_buffer(w, h);
    let bot_needle = format!("──── ▼ {bot_gap_before} ────");
    let (yb, lineb) =
        find_line_row(&buf, &bot_needle).expect("bottom gap divider must show `──── ▼ {gap} ────`");
    let down_bot_col = lineb[..lineb.find('▼').unwrap()].chars().count();
    let last_hi = state.base_output.files[fi].hunks.len() - 1;
    let last_rows_before = state.base_output.files[fi].hunks[last_hi].rows.len();
    state.execute(TuiCommand::MouseClick {
        row: yb as usize,
        col: down_bot_col,
        shift: false,
        ctrl: false,
    });
    assert!(
        state.base_output.files[fi].hunks[last_hi].rows.len() > last_rows_before,
        "clicking ▼ on bottom gap divider must expand last hunk downward"
    );
    assert!(
        state.hunk_trailing_gap(fi) < bot_gap_before,
        "trailing gap must shrink after clicking ▼ on bottom gap divider"
    );
}

#[test]
fn test_scrollbar_subcell_half_block_across_all_interactions() {
    let Some(out) = load_scrollbar_grab_drag() else {
        return;
    };
    let theme = diffuse_render::DiffuseTheme::dark();
    let thumb_color = diffuse_tui::view::to_color(theme.palette.ui.scrollbar_thumb);
    let track_color = diffuse_tui::view::to_color(theme.palette.ui.scrollbar_track);
    let mut state = AppState::new(out, "test".into(), temp_notes_path(), theme);

    let (w, h) = (100u16, 30u16);
    let bar_x = w - 1;
    let buf0 = state.render_to_buffer(w, h);
    let cw = state.last_content_width;
    let vh = state.viewport_height;
    let total = state.visual_geometry(cw).3;
    let max_scroll = total.saturating_sub(vh);
    assert!(
        max_scroll > (h as usize) * 2,
        "need enough lines for half-cell coverage, got max_scroll={max_scroll}"
    );
    assert_eq!(buf0[(bar_x, 0)].symbol(), "█");

    // 1. Viewport scrolling uses ONLY universal non-inverted Unicode 1.1 glyphs
    //    (`█`, `▄`, `▀`, `│`) with `fg = thumb, bg = track` on both half edges.
    let mut seen_top_half = false;
    let mut seen_bottom_half = false;
    let mut half_row_scrolls = Vec::new();
    for s in 1..=max_scroll {
        state.scroll_to_visual(s);
        let buf = state.render_to_buffer(w, h);
        let sym0 = buf[(bar_x, 0)].symbol();
        if sym0 == "│" {
            break;
        }
        for y in 0..h {
            let cell = &buf[(bar_x, y)];
            let sym = cell.symbol();
            assert!(
                matches!(sym, "█" | "▄" | "▀" | "│"),
                "scrollbar cell ({bar_x}, {y}) at scroll {s} must only use universal non-inverted glyphs, got {sym:?}"
            );
            if matches!(sym, "▄" | "▀") {
                assert_eq!(
                    cell.fg, thumb_color,
                    "half-block glyph {sym:?} must paint thumb on fg"
                );
                assert_eq!(
                    cell.bg, track_color,
                    "half-block glyph {sym:?} must never invert thumb onto bg"
                );
            }
            if sym == "▄" {
                seen_top_half = true;
                if y == 0 {
                    half_row_scrolls.push(s);
                }
            }
            if sym == "▀" {
                seen_bottom_half = true;
            }
        }
    }
    assert!(seen_top_half, "viewport scroll must render '▄' on top edge");
    assert!(
        seen_bottom_half,
        "viewport scroll must render '▀' on bottom edge"
    );

    // 2. Touch/wheel scroll over the scrollbar track moves at 1:1 physical row
    //    speed while preserving half-cell phase. Pick a scroll at the midpoint
    //    of the `0.5`-row band (`start_halves == 1` unclamped) so advancing by
    //    1 row lands cleanly at `1.5` rows (`▄` on row 1).
    let half_scroll = half_row_scrolls[half_row_scrolls.len() / 2];
    state.scroll_to_visual(half_scroll);
    let _ = state.render_to_buffer(w, h);
    state.execute(TuiCommand::MouseScrollUp {
        n: 3,
        row: 10,
        col: cw,
    });
    let buf_wheel = state.render_to_buffer(w, h);
    assert_eq!(
        buf_wheel[(bar_x, 1)].symbol(),
        "▄",
        "touch/wheel step on scrollbar must move 1:1 by 1 row while preserving half-cell phase"
    );

    // 3. Clicking in the scrollbar track lands on symmetric half-cell
    //    boundaries.
    let mut track_click_half = false;
    for r in 1..(h as usize - 1) {
        state.scroll_to_visual(0);
        let _ = state.render_to_buffer(w, h);
        state.execute(TuiCommand::MouseClick {
            row: r,
            col: cw,
            shift: false,
            ctrl: false,
        });
        state.execute(TuiCommand::EndMouseDrag);
        let buf_click = state.render_to_buffer(w, h);
        if (0..h).any(|y| matches!(buf_click[(bar_x, y)].symbol(), "▄" | "▀")) {
            track_click_half = true;
            break;
        }
    }
    assert!(
        track_click_half,
        "clicking on scrollbar track must land on half-cell boundaries"
    );

    // 4. Grabbing the thumb while at a half-cell position does not snap,
    //    preserves half-cell phase across drag, and reaches both extremes.
    state.scroll_to_visual(half_scroll);
    let buf_half = state.render_to_buffer(w, h);
    assert_eq!(buf_half[(bar_x, 0)].symbol(), "▄");

    state.execute(TuiCommand::MouseClick {
        row: 0,
        col: cw,
        shift: false,
        ctrl: false,
    });
    assert!(state.is_dragging_scrollbar);
    assert_eq!(
        state.scroll, half_scroll,
        "clicking TopHalf cell must grab thumb without snapping"
    );

    state.execute(TuiCommand::MouseDrag {
        row: 1,
        col: cw,
        shift: false,
    });
    let buf_drag1 = state.render_to_buffer(w, h);
    assert_eq!(
        buf_drag1[(bar_x, 1)].symbol(),
        "▄",
        "dragging half-aligned thumb down 1 row must preserve half-cell phase"
    );

    state.execute(TuiCommand::MouseDrag {
        row: 0,
        col: cw,
        shift: false,
    });
    assert_eq!(state.scroll, 0, "dragging to row 0 must reach scroll 0");

    state.execute(TuiCommand::MouseDrag {
        row: (h - 1) as usize,
        col: cw,
        shift: false,
    });
    assert_eq!(
        state.scroll, max_scroll,
        "dragging to bottom row must reach max_scroll"
    );
    state.execute(TuiCommand::EndMouseDrag);
}

#[test]
fn test_expanded_mod_del_row_renders_common_runs_in_del_fg() {
    use diffuse_core::ModSide;
    use diffuse_render::{
        ansi::Color as YColor,
        theme::{Cursor, DiffKind, DiffuseTheme},
    };
    use ratatui::style::{Color as RColor, Modifier};

    let Some(out) = load_golden_corpus("diffuse/expanded-diff-badge") else {
        return;
    };

    let to_ratatui = |c: YColor| match c {
        YColor::Fixed(idx) => RColor::Indexed(idx),
        YColor::Rgb(r, g, b) => RColor::Rgb(r, g, b),
        _ => RColor::Reset,
    };

    let theme = DiffuseTheme::dark();
    let del_surface = &theme.palette[Cursor::Rest][DiffKind::Del].surface;
    let add_surface = &theme.palette[Cursor::Rest][DiffKind::Add].surface;
    let mod_surface = &theme.palette[Cursor::Rest][DiffKind::Mod].surface;
    let add_text_fg = theme.palette[Cursor::Rest][DiffKind::Add].syntax.text;

    let del_fg = to_ratatui(del_surface.fg);
    let del_fill_fg = to_ratatui(del_surface.fill_fg_or_fg());
    let del_tint = to_ratatui(del_surface.bg);
    let del_fill = to_ratatui(del_surface.fill.unwrap());
    let add_tint = to_ratatui(add_surface.bg);
    let add_fill = to_ratatui(mod_surface.fill.unwrap());
    let add_fg = to_ratatui(add_text_fg);
    assert_ne!(
        del_fg, del_fill_fg,
        "dark del unfilled fg must differ from struck del fill fg"
    );

    // 1. Unified mode + expanded diff: status.rs line 19 (`pub
    //    expanded_mods_count: usize,` -> `pub expanded_diff: bool,`) must
    //    render unchanged `pub expanded_` in uniform del_fg on del_tint (not
    //    white/syntax ctx), while struck `mods_count` / `usize` keep del_fill +
    //    strikethrough; corresponding add row renders `expanded_` in add syntax
    //    on add_tint and `diff` on add_fill.
    let mut state = AppState::new(out.clone(), "test".into(), temp_notes_path(), theme)
        .with_side_by_side(false);
    state.execute(TuiCommand::ToggleExpandAllMods);
    assert_eq!(state.expand_mods, Some(true));

    let del_flat_idx = state
        .flat
        .iter()
        .position(|it| {
            it.mod_side() == Some(ModSide::Del)
                && state.row_of(it).is_some_and(|r| {
                    r.old_line == Some(19)
                        && r.old_text().contains("pub expanded_mods_count: usize,")
                })
        })
        .expect("expanded-diff-badge must contain expanded ModSide::Del for status.rs line 19");

    // Place cursor below the hunk so both the del and add rows render at Rest.
    state.row_idx = (del_flat_idx + 4).min(state.flat.len().saturating_sub(1));
    let (w, h) = (120u16, 36u16);
    let buf = state.render_to_buffer(w, h);

    let mut found_del = false;
    let mut found_add = false;
    for y in 0..h {
        let line: String = (0..w).map(|x| buf[(x, y)].symbol()).collect();
        if let Some(pos) = line.find("pub expanded_mods_count: usize,") {
            let start = line[..pos].chars().count() as u16;
            // `pub expanded_` is unchanged Ctx on a ModSide::Del row -> uniform
            // del_fg on del_tint, no strike (including keyword `pub`).
            for offset in 0..13u16 {
                let c = &buf[(start + offset, y)];
                assert_eq!(
                    c.fg, del_fg,
                    "pub expanded_ on ModSide::Del must render in del_fg (not syntax/white): {line}"
                );
                assert_eq!(c.bg, del_tint, "pub expanded_ bg on ModSide::Del: {line}");
                assert!(
                    !c.modifier.contains(Modifier::CROSSED_OUT),
                    "pub expanded_ must not be struck through: {line}"
                );
            }
            // `mods_count` is struck with del_fill + del_fill_fg
            for offset in 13..23u16 {
                let c = &buf[(start + offset, y)];
                assert_eq!(c.fg, del_fill_fg, "mods_count fg: {line}");
                assert_eq!(c.bg, del_fill, "mods_count bg: {line}");
                assert!(
                    c.modifier.contains(Modifier::CROSSED_OUT),
                    "mods_count struck: {line}"
                );
            }
            // `usize` is struck with del_fill + del_fill_fg
            for offset in 25..30u16 {
                let c = &buf[(start + offset, y)];
                assert_eq!(c.fg, del_fill_fg, "usize fg: {line}");
                assert_eq!(c.bg, del_fill, "usize bg: {line}");
                assert!(
                    c.modifier.contains(Modifier::CROSSED_OUT),
                    "usize struck: {line}"
                );
            }
            found_del = true;
        } else if let Some(pos) = line.find("pub expanded_diff: bool,") {
            let start = line[..pos].chars().count() as u16;
            // `expanded_` on ModSide::Add renders in add syntax fg on add_tint
            for offset in 4..13u16 {
                let c = &buf[(start + offset, y)];
                assert_eq!(c.fg, add_fg, "expanded_ on ModSide::Add fg: {line}");
                assert_eq!(c.bg, add_tint, "expanded_ on ModSide::Add bg: {line}");
            }
            // `diff` on ModSide::Add renders on add_fill
            for offset in 13..17u16 {
                let c = &buf[(start + offset, y)];
                assert_eq!(c.bg, add_fill, "diff on ModSide::Add fill bg: {line}");
            }
            found_add = true;
        }
    }
    assert!(
        found_del,
        "must find rendered expanded ModSide::Del row for status.rs line 19"
    );
    assert!(
        found_add,
        "must find rendered expanded ModSide::Add row for status.rs line 19"
    );

    // 2. Side-by-side split mode: left pane of the same Mod row must also
    //    render `pub expanded_` in uniform del_fg on del_tint.
    let mut split_state =
        AppState::new(out, "test".into(), temp_notes_path(), theme).with_side_by_side(true);
    let split_idx = split_state
        .flat
        .iter()
        .position(|it| {
            split_state.row_of(it).is_some_and(|r| {
                r.old_line == Some(19) && r.old_text().contains("pub expanded_mods_count: usize,")
            })
        })
        .expect("split view must contain status.rs Mod row 19");
    split_state.row_idx = (split_idx + 4).min(split_state.flat.len().saturating_sub(1));
    let (sw, sh) = (200u16, 36u16);
    let sbuf = split_state.render_to_buffer(sw, sh);

    let mut found_split_left = false;
    for y in 0..sh {
        let line: String = (0..sw).map(|x| sbuf[(x, y)].symbol()).collect();
        if let Some(pos) = line.find("pub expanded_mods_count: usize,") {
            let start = line[..pos].chars().count() as u16;
            for offset in 0..13u16 {
                let c = &sbuf[(start + offset, y)];
                assert_eq!(
                    c.fg, del_fg,
                    "split left pane `pub expanded_` on Mod row must render in del_fg: {line}"
                );
                assert_eq!(c.bg, del_tint, "split left pane `pub expanded_` bg: {line}");
                assert!(!c.modifier.contains(Modifier::CROSSED_OUT));
            }
            found_split_left = true;
            break;
        }
    }
    assert!(
        found_split_left,
        "must find split-view status.rs Mod row 19"
    );
}

#[test]
fn test_side_by_side_right_pane_expand_arrows_and_click_golden() {
    let Some(out) = load_golden_corpus("diffuse/expanded-diff-badge") else {
        return;
    };
    let theme = diffuse_render::DiffuseTheme::dark();
    let mut state =
        AppState::new(out, "test".into(), temp_notes_path(), theme).with_side_by_side(true);
    let (w, h) = (160u16, 40u16);
    let buf = state.render_to_buffer(w, h);

    let (left_w, right_w) = diffuse_render::split_pane_widths(state.last_content_width);
    assert!(right_w > 0);
    let div_col = left_w as u16;
    let right_icon_col = (left_w + 1) as u16;

    // Locate hunk 0 of file 0 (has hidden context both above and below).
    let (starts, counts, seg_counts, _) = state.visual_geometry(state.last_content_width);
    let hs = state
        .hunk_starts
        .iter()
        .find(|hs| hs.file == 0 && hs.hunk == 0)
        .expect("file 0 hunk 0 start");
    let div_flat = hs.flat;
    let div_segs = counts[div_flat].saturating_sub(seg_counts[div_flat]);
    let first_y = (state.last_viewport_start
        + (starts[div_flat] + div_segs).saturating_sub(state.scroll)) as u16;

    let end_flat = state
        .flat
        .iter()
        .enumerate()
        .rposition(|(_, r)| r.file_idx == 0 && r.hunk_idx() == Some(0) && r.is_diff_row())
        .expect("file 0 hunk 0 end");
    let last_y = (state.last_viewport_start
        + (starts[end_flat] + counts[end_flat] - 1).saturating_sub(state.scroll))
        as u16;
    assert!(last_y < h && last_y > first_y + 1);

    // 1. Center divider sits at `div_col`; right expand column sits immediately
    //    to its right at `right_icon_col`, mirroring col 0 on every row.
    //    In-hunk arrows use `Cursor::Hunk` ctx gutter.icon (`Fixed(243)` dark),
    //    brighter than the dim out-of-hunk line numbers (`238`).
    let hunk_icon_fg = ratatui::style::Color::Indexed(243);
    let rest_icon_fg = ratatui::style::Color::Indexed(241);
    assert_eq!(buf[(div_col, first_y)].symbol(), "│");
    assert_eq!(buf[(0, first_y)].symbol(), "▲");
    assert_eq!(
        buf[(0, first_y)].fg,
        hunk_icon_fg,
        "in-hunk left ▲ must use Cursor::Hunk ctx gutter.icon color"
    );
    assert_eq!(
        buf[(right_icon_col, first_y)].symbol(),
        "▲",
        "first hunk row must mirror ▲ in right pane col immediately after divider"
    );
    assert_eq!(
        buf[(right_icon_col, first_y)].fg,
        hunk_icon_fg,
        "in-hunk right ▲ must use Cursor::Hunk ctx gutter.icon color"
    );

    assert_eq!(buf[(div_col, first_y + 1)].symbol(), "│");
    assert_eq!(buf[(0, first_y + 1)].symbol(), " ");
    assert_eq!(
        buf[(right_icon_col, first_y + 1)].symbol(),
        " ",
        "interior hunk row must reserve space in right pane expand column"
    );

    assert_eq!(buf[(div_col, last_y)].symbol(), "│");
    assert_eq!(buf[(0, last_y)].symbol(), "▼");
    assert_eq!(
        buf[(right_icon_col, last_y)].symbol(),
        "▼",
        "last hunk row must mirror ▼ in right pane col immediately after divider"
    );

    // File 1 hunk 0 (visible below file 0 while cursor is in file 0 hunk 0)
    // is outside the active hunk extent, so its arrows use the quieter
    // `Cursor::Rest` ctx gutter.icon (`Fixed(241)` dark).
    let hs1 = state
        .hunk_starts
        .iter()
        .find(|hs| hs.file == 1 && hs.hunk == 0)
        .expect("file 1 hunk 0 start");
    let div1_segs = counts[hs1.flat].saturating_sub(seg_counts[hs1.flat]);
    let file1_y = (state.last_viewport_start
        + (starts[hs1.flat] + div1_segs).saturating_sub(state.scroll)) as u16;
    assert!(file1_y < h, "file 1 hunk 0 must be visible at height {h}");
    assert_eq!(buf[(0, file1_y)].symbol(), "▲");
    assert_eq!(
        buf[(0, file1_y)].fg,
        rest_icon_fg,
        "out-of-hunk left ▲ must use Cursor::Rest ctx gutter.icon color"
    );
    assert_eq!(buf[(right_icon_col, file1_y)].symbol(), "▲");
    assert_eq!(
        buf[(right_icon_col, file1_y)].fg,
        rest_icon_fg,
        "out-of-hunk right ▲ must use Cursor::Rest ctx gutter.icon color"
    );

    // 2. Clicking the right pane's ▲ arrow (col `right_icon_col`) expands above
    //    and swallows the click without moving the cursor.
    let rows_before_up = state.base_output.files[0].hunks[0].rows.len();
    state.row_idx = end_flat;
    let cursor_before = state.row_idx;
    state.execute(TuiCommand::MouseClick {
        col: right_icon_col as usize,
        row: first_y as usize,
        shift: false,
        ctrl: false,
    });
    assert!(
        state.base_output.files[0].hunks[0].rows.len() > rows_before_up,
        "clicking right-pane ▲ arrow must expand context above"
    );
    assert_eq!(
        state.row_idx, cursor_before,
        "clicking right-pane ▲ arrow must swallow click and preserve cursor"
    );

    // 3. Re-render and click the second cell of the right-pane ▼ hit area
    //    (`right_icon_col + 1`): expands below and swallows the click.
    let _ = state.render_to_buffer(w, h);
    let (starts2, counts2, _, _) = state.visual_geometry(state.last_content_width);
    let end_flat2 = state
        .flat
        .iter()
        .enumerate()
        .rposition(|(_, r)| r.file_idx == 0 && r.hunk_idx() == Some(0) && r.is_diff_row())
        .expect("file 0 hunk 0 end after up-expand");
    let last_y2 = (state.last_viewport_start
        + (starts2[end_flat2] + counts2[end_flat2] - 1).saturating_sub(state.scroll))
        as u16;
    let rows_before_down = state.base_output.files[0].hunks[0].rows.len();
    let cursor_before_down = end_flat2 - 2;
    state.row_idx = cursor_before_down;
    state.execute(TuiCommand::MouseClick {
        col: (right_icon_col + 1) as usize,
        row: last_y2 as usize,
        shift: false,
        ctrl: false,
    });
    let added_below = state.base_output.files[0].hunks[0].rows.len() - rows_before_down;
    assert!(
        added_below > 0,
        "clicking right-pane ▼ hit area (+1 col) must expand context below"
    );
    // `expand_hunk_below` pins the viewport around the bottom divider so the ▼
    // button stays under the pointer, shifting `row_idx` by `added_below` while
    // keeping it off the clicked bottom row.
    assert_eq!(
        state.row_idx,
        cursor_before_down + added_below,
        "clicking right-pane ▼ hit area must swallow click and keep cursor offset from bottom"
    );

    // 4. Clicking outside the hit area (`right_icon_col + 2`) selects the row
    //    instead of expanding.
    let _ = state.render_to_buffer(w, h);
    let (starts3, counts3, _, _) = state.visual_geometry(state.last_content_width);
    let end_flat3 = state
        .flat
        .iter()
        .enumerate()
        .rposition(|(_, r)| r.file_idx == 0 && r.hunk_idx() == Some(0) && r.is_diff_row())
        .expect("file 0 hunk 0 end after down-expand");
    let last_y3 = (state.last_viewport_start
        + (starts3[end_flat3] + counts3[end_flat3] - 1).saturating_sub(state.scroll))
        as u16;
    let rows_before_outside = state.base_output.files[0].hunks[0].rows.len();
    state.execute(TuiCommand::MouseClick {
        col: (right_icon_col + 2) as usize,
        row: last_y3 as usize,
        shift: false,
        ctrl: false,
    });
    assert_eq!(
        state.base_output.files[0].hunks[0].rows.len(),
        rows_before_outside,
        "clicking outside right-pane hit area must not expand"
    );
    assert_eq!(
        state.row_idx, end_flat3,
        "clicking outside right-pane hit area must move cursor to clicked row"
    );
}

#[test]
fn test_mouse_hover_highlights_row_hunk_gutter_and_headers_golden() {
    use diffuse_core::parse::RowKind;
    use diffuse_render::{
        ansi::Color as YColor,
        theme::{Cursor, DiffKind, DiffuseTheme},
    };
    use diffuse_tui::event::handle_event;
    use diffuse_tui::event::{Event, KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
    use ratatui::style::Color as RColor;

    let Some(out) = load_golden_corpus("diffuse/expanded-diff-badge") else {
        return;
    };

    let to_ratatui = |c: YColor| match c {
        YColor::Fixed(idx) => RColor::Indexed(idx),
        YColor::Rgb(r, g, b) => RColor::Rgb(r, g, b),
        _ => RColor::Reset,
    };

    let theme = DiffuseTheme::dark();
    let ctx_cursor_bg = to_ratatui(theme.palette[Cursor::Row][DiffKind::Ctx].surface.bg);
    let ctx_rest_bg = to_ratatui(theme.palette[Cursor::Rest][DiffKind::Ctx].surface.bg);
    let ctx_hunk_num = to_ratatui(theme.palette[Cursor::Hunk][DiffKind::Ctx].gutter.num.color);
    let ctx_rest_num = to_ratatui(theme.palette[Cursor::Rest][DiffKind::Ctx].gutter.num.color);
    let file_hdr_cur_fg = to_ratatui(theme.palette[Cursor::File].file_header.fg);
    let file_hdr_rest_fg = to_ratatui(theme.palette[Cursor::Rest].file_header.fg);
    let file_hdr_rest_bg = to_ratatui(theme.palette[Cursor::Rest].file_header.bg);
    let file_hdr_row_bg = to_ratatui(theme.palette[Cursor::Row].file_header.bg);
    let hunk_div_cur_fg = to_ratatui(theme.palette[Cursor::File].hunk_divider.fg);
    let hunk_div_rest_fg = to_ratatui(theme.palette[Cursor::Rest].hunk_divider.fg);
    let hunk_div_rest_bg = to_ratatui(theme.palette.ui.bg_base);
    let hunk_div_row_bg = to_ratatui(theme.palette[Cursor::Row].hunk_divider.bg);

    let (w, h) = (120u16, 60u16);
    let mut state =
        AppState::new(out, "test".into(), temp_notes_path(), theme).with_side_by_side(false);
    let _ = state.render_to_buffer(w, h);

    // Keep keyboard cursor on a diff row in file 0, hunk 0.
    let cursor_row_idx = state
        .flat
        .iter()
        .position(|it| it.file_idx == 0 && it.hunk_idx() == Some(0) && it.is_diff_row())
        .expect("file 0 hunk 0 diff row");
    state.row_idx = cursor_row_idx;
    state.vis_line = 0;
    let _ = state.render_to_buffer(w, h);

    // Find a visible Ctx diff row in a *different* file (file_idx > 0) along
    // with its file header, hunk divider, and a sibling Ctx row in that same
    // hunk so we can verify row highlight, hunk gutter, hunk header, and file
    // header simultaneously.
    let (starts, counts, seg_counts, _) = state.visual_geometry(state.last_content_width);
    let max_vis = state.scroll + state.viewport_height;
    let hover_flat = state
        .flat
        .iter()
        .enumerate()
        .position(|(i, it)| {
            it.file_idx > 0
                && it.is_diff_row()
                && state.row_of(it).is_some_and(|r| r.kind == RowKind::Ctx)
                && starts[i] + counts[i] <= max_vis
        })
        .expect("visible Ctx diff row in file > 0");
    let hover_fi = state.flat[hover_flat].file_idx;
    let hover_hi = state.flat[hover_flat].hunk_idx().expect("hover hunk idx");

    let hover_file_hdr_flat = state
        .file_header_row_idx(hover_fi)
        .expect("hover file header");
    let hover_hunk_start_flat = state
        .hunk_starts
        .iter()
        .find(|hs| hs.file == hover_fi && hs.hunk == hover_hi)
        .expect("hover hunk start")
        .flat;
    let hover_div_segs = counts[hover_flat].saturating_sub(seg_counts[hover_flat]);
    let hover_row_y = (state.last_viewport_start
        + (starts[hover_flat] + hover_div_segs).saturating_sub(state.scroll))
        as u16;
    let hover_file_hdr_y = (state.last_viewport_start
        + starts[hover_file_hdr_flat].saturating_sub(state.scroll))
        as u16;
    let hover_hunk_div_y = (state.last_viewport_start
        + starts[hover_hunk_start_flat].saturating_sub(state.scroll))
        as u16;
    let file0_hdr_y = (state.last_viewport_start + starts[0].saturating_sub(state.scroll)) as u16;

    // Baseline: before mouse move, file > 0 header, hunk divider, and Ctx row
    // render in resting styles.
    let before = state.render_to_buffer(w, h);
    let dx = state.last_diff_x as u16;
    assert_eq!(before[(dx + 20, hover_row_y)].bg, ctx_rest_bg);
    assert_eq!(before[(dx + 1, hover_file_hdr_y)].fg, file_hdr_rest_fg);
    assert_eq!(before[(dx + 1, hover_file_hdr_y)].bg, file_hdr_rest_bg);
    assert_eq!(before[(dx + 1, hover_hunk_div_y)].fg, hunk_div_rest_fg);
    assert_eq!(before[(dx + 1, hover_hunk_div_y)].bg, hunk_div_rest_bg);

    // Move mouse pointer onto `hover_row_y`.
    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: dx + 20,
            row: hover_row_y,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert_eq!(
        state.row_idx, cursor_row_idx,
        "hover must not move the keyboard cursor row_idx"
    );

    let after = state.render_to_buffer(w, h);
    // Keyboard cursor's file header fg remains brightened (additive hover),
    // with no bg highlight because the cursor is on a diff row, not the header.
    assert_eq!(
        after[(dx + 1, file0_hdr_y)].fg,
        file_hdr_cur_fg,
        "keyboard cursor file header fg must stay brightened while hovering another file"
    );
    assert_eq!(
        after[(dx + 1, file0_hdr_y)].bg,
        file_hdr_rest_bg,
        "file header bg must stay at rest when cursor is on a diff row"
    );
    // Hovered row lights up with hover row bg.
    assert_eq!(
        after[(dx + 20, hover_row_y)].bg,
        ctx_cursor_bg,
        "hovered Ctx row must light up with hover row background"
    );
    // Hovered file header fg brightens while bg stays at rest.
    assert_eq!(
        after[(dx + 1, hover_file_hdr_y)].fg,
        file_hdr_cur_fg,
        "hovered row's file header fg must brighten"
    );
    assert_eq!(
        after[(dx + 1, hover_file_hdr_y)].bg,
        file_hdr_rest_bg,
        "hovered row's file header bg must stay at rest"
    );
    // Hovered hunk header fg brightens while bg stays at rest.
    assert_eq!(
        after[(dx + 1, hover_hunk_div_y)].fg,
        hunk_div_cur_fg,
        "hovered row's hunk header fg must brighten"
    );
    assert_eq!(
        after[(dx + 1, hover_hunk_div_y)].bg,
        hunk_div_rest_bg,
        "hovered row's hunk header bg must stay at rest"
    );
    // Hovered hunk gutter (context line number digit) lights up.
    let digit_col = (dx..dx + 10)
        .find(|&x| {
            after[(x, hover_row_y)]
                .symbol()
                .chars()
                .all(|c| c.is_ascii_digit())
                && !after[(x, hover_row_y)].symbol().is_empty()
        })
        .expect("line number digit in gutter");
    assert_eq!(
        after[(digit_col, hover_row_y)].fg,
        ctx_hunk_num,
        "hovered hunk gutter must light up with hover hunk color"
    );

    // Hovering directly over the file header / hunk divider DOES light up its
    // bg.
    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: dx + 10,
            row: hover_file_hdr_y,
            modifiers: KeyModifiers::NONE,
        }),
    );
    let on_fhdr = state.render_to_buffer(w, h);
    assert_eq!(on_fhdr[(dx + 1, hover_file_hdr_y)].bg, file_hdr_row_bg);
    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: dx + 10,
            row: hover_hunk_div_y,
            modifiers: KeyModifiers::NONE,
        }),
    );
    let on_hdiv = state.render_to_buffer(w, h);
    assert_eq!(on_hdiv[(dx + 1, hover_hunk_div_y)].bg, hunk_div_row_bg);

    // Moving the pointer off the diff viewport (header bar at row 0) clears
    // hover and restores resting styles.
    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: dx + 20,
            row: 0,
            modifiers: KeyModifiers::NONE,
        }),
    );
    let cleared = state.render_to_buffer(w, h);
    assert_eq!(cleared[(dx + 20, hover_row_y)].bg, ctx_rest_bg);
    assert_eq!(cleared[(dx + 1, hover_file_hdr_y)].fg, file_hdr_rest_fg);
    assert_eq!(cleared[(dx + 1, hover_file_hdr_y)].bg, file_hdr_rest_bg);
    assert_eq!(cleared[(dx + 1, hover_hunk_div_y)].fg, hunk_div_rest_fg);
    assert_eq!(cleared[(dx + 1, hover_hunk_div_y)].bg, hunk_div_rest_bg);
    assert_eq!(cleared[(digit_col, hover_row_y)].fg, ctx_rest_num);

    // Hover again, then press a keyboard key -> hover persists cleanly.
    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: dx + 20,
            row: hover_row_y,
            modifiers: KeyModifiers::NONE,
        }),
    );
    let rehovered = state.render_to_buffer(w, h);
    assert_eq!(rehovered[(dx + 20, hover_row_y)].bg, ctx_cursor_bg);

    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)),
    );
    let after_key = state.render_to_buffer(w, h);
    assert_eq!(after_key[(dx + 20, hover_row_y)].bg, ctx_cursor_bg);
    assert_eq!(after_key[(dx + 1, hover_file_hdr_y)].fg, file_hdr_cur_fg);

    // Custom theme with distinct `[hover.*]` colors: hovering paints the
    // hovered row, hunk gutter, hunk header, and file header with the hover
    // category while the keyboard cursor keeps its cursor category (and cursor
    // wins when both point at the same row), in both unified and split modes.
    let parsed = diffuse_render::parse_theme_str(
        r##"
        name = "hover-distinct"
        inherits = "dark"
        [hover.file.file_header]
        bg = "#112233"
        [hover.file.hunk_divider]
        bg = "#223344"
        [hover.hunk.ctx]
        num = "#33ccff"
        [hover.row.ctx]
        bg = "#445566"
        "##,
    )
    .expect("custom hover theme parses");
    let leaked_palette: &'static diffuse_render::ThemePalette = Box::leak(Box::new(parsed.palette));
    let custom_theme = DiffuseTheme {
        name: "hover-distinct",
        mode: parsed.mode,
        palette: leaked_palette,
    };

    for side_by_side in [false, true] {
        let Some(out2) = load_golden_corpus("diffuse/expanded-diff-badge") else {
            return;
        };
        let (tw, th) = if side_by_side {
            (160u16, 60u16)
        } else {
            (120u16, 60u16)
        };
        let mut s = AppState::new(out2, "test".into(), temp_notes_path(), custom_theme)
            .with_side_by_side(side_by_side);
        let _ = s.render_to_buffer(tw, th);
        let c_idx = s
            .flat
            .iter()
            .position(|it| it.file_idx == 0 && it.hunk_idx() == Some(0) && it.is_diff_row())
            .expect("file 0 hunk 0 diff row");
        s.row_idx = c_idx;
        s.vis_line = 0;
        let _ = s.render_to_buffer(tw, th);

        let (st, cnt, sc, _) = s.visual_geometry(s.last_content_width);
        let mv = s.scroll + s.viewport_height;
        let h_flat = s
            .flat
            .iter()
            .enumerate()
            .position(|(i, it)| {
                it.file_idx > 0
                    && it.is_diff_row()
                    && s.row_of(it).is_some_and(|r| r.kind == RowKind::Ctx)
                    && st[i] + cnt[i] <= mv
            })
            .expect("visible Ctx diff row in file > 0");
        let h_fi = s.flat[h_flat].file_idx;
        let h_hi = s.flat[h_flat].hunk_idx().expect("hover hunk idx");
        let h_fhdr_flat = s.file_header_row_idx(h_fi).expect("hover file header");
        let h_hdiv_flat = s
            .hunk_starts
            .iter()
            .find(|hs| hs.file == h_fi && hs.hunk == h_hi)
            .expect("hover hunk start")
            .flat;
        let h_div_segs = cnt[h_flat].saturating_sub(sc[h_flat]);
        let h_row_y =
            (s.last_viewport_start + (st[h_flat] + h_div_segs).saturating_sub(s.scroll)) as u16;
        let h_fhdr_y = (s.last_viewport_start + st[h_fhdr_flat].saturating_sub(s.scroll)) as u16;
        let h_hdiv_y = (s.last_viewport_start + st[h_hdiv_flat].saturating_sub(s.scroll)) as u16;
        let f0_hdr_y = (s.last_viewport_start + st[0].saturating_sub(s.scroll)) as u16;

        let dx2 = s.last_diff_x as u16;
        handle_event(
            &mut s,
            Event::Mouse(MouseEvent {
                kind: MouseEventKind::Moved,
                column: dx2 + 20,
                row: h_row_y,
                modifiers: KeyModifiers::NONE,
            }),
        );
        let buf = s.render_to_buffer(tw, th);
        assert_eq!(
            buf[(dx2 + 1, f0_hdr_y)].fg,
            file_hdr_cur_fg,
            "cursor file header keeps cursor fg (sbs={side_by_side})"
        );
        assert_eq!(
            buf[(dx2 + 1, f0_hdr_y)].bg,
            file_hdr_rest_bg,
            "cursor file header keeps rest bg when cursor is on a diff row (sbs={side_by_side})"
        );
        assert_eq!(
            buf[(dx2 + 10, h_fhdr_y)].bg,
            RColor::Rgb(0x11, 0x22, 0x33),
            "hovered file header uses hover.file.file_header.bg (sbs={side_by_side})"
        );
        assert_eq!(
            buf[(dx2 + 10, h_hdiv_y)].bg,
            RColor::Rgb(0x22, 0x33, 0x44),
            "hovered hunk divider uses hover.file.hunk_divider.bg (sbs={side_by_side})"
        );
        assert_eq!(
            buf[(dx2 + 20, h_row_y)].bg,
            RColor::Rgb(0x44, 0x55, 0x66),
            "hovered Ctx row uses hover.row.ctx.bg (sbs={side_by_side})"
        );
        let dcol = (dx2..dx2 + 10)
            .find(|&x| {
                let sym = buf[(x, h_row_y)].symbol();
                !sym.is_empty() && sym.chars().all(|c| c.is_ascii_digit())
            })
            .expect("digit col");
        assert_eq!(
            buf[(dcol, h_row_y)].fg,
            RColor::Rgb(0x33, 0xcc, 0xff),
            "hovered hunk gutter uses hover.hunk.ctx.num (sbs={side_by_side})"
        );
    }
}

#[test]
fn test_file_header_focus_does_not_highlight_hunk_and_active_header_fgs_brighten_golden() {
    use diffuse_render::{
        ansi::Color as YColor,
        theme::{Cursor, DiffuseTheme},
    };
    use diffuse_tui::event::handle_event;
    use diffuse_tui::event::{Event, KeyModifiers, MouseEvent, MouseEventKind};
    use ratatui::style::Color as RColor;

    let Some(out) = load_golden_corpus("diffuse/expanded-diff-badge") else {
        return;
    };

    let to_ratatui = |c: YColor| match c {
        YColor::Fixed(idx) => RColor::Indexed(idx),
        YColor::Rgb(r, g, b) => RColor::Rgb(r, g, b),
        _ => RColor::Reset,
    };

    let theme = DiffuseTheme::dark();
    let hunk_div_rest_fg = to_ratatui(theme.palette[Cursor::Rest].hunk_divider.fg);
    let hunk_div_cur_fg = to_ratatui(theme.palette[Cursor::File].hunk_divider.fg);
    let hunk_div_rest_bg = to_ratatui(theme.palette.ui.bg_base);
    let file_hdr_rest_fg = to_ratatui(theme.palette[Cursor::Rest].file_header.fg);
    let file_hdr_cur_fg = to_ratatui(theme.palette[Cursor::File].file_header.fg);

    // Active hunk & file header fgs must be strictly distinct (brighter) from
    // rest fgs.
    assert_ne!(
        hunk_div_cur_fg, hunk_div_rest_fg,
        "active hunk header fg must brighten over rest hunk header fg"
    );
    assert_ne!(
        file_hdr_cur_fg, file_hdr_rest_fg,
        "active file header fg must brighten over rest file header fg"
    );

    let (w, h) = (120u16, 60u16);
    let mut state =
        AppState::new(out, "test".into(), temp_notes_path(), theme).with_side_by_side(false);
    let _ = state.render_to_buffer(w, h);
    let (starts, _, _, _) = state.visual_geometry(state.last_content_width);

    // 1. Place keyboard cursor literally on file 0's FileHeader: hunk 0's
    //    divider must NOT highlight.
    let f0_hdr_flat = state.file_header_row_idx(0).expect("file 0 header");
    let f0_h0_flat = state
        .hunk_starts
        .iter()
        .find(|hs| hs.file == 0 && hs.hunk == 0)
        .expect("file 0 hunk 0")
        .flat;
    state.row_idx = f0_hdr_flat;
    state.vis_line = 0;
    let buf_cur = state.render_to_buffer(w, h);
    let dx = state.last_diff_x as u16;
    let f0_h0_y =
        (state.last_viewport_start + starts[f0_h0_flat].saturating_sub(state.scroll)) as u16;
    assert_eq!(
        buf_cur[(dx + 1, f0_h0_y)].bg,
        hunk_div_rest_bg,
        "hunk 0 divider bg must stay at rest when keyboard cursor is on file header"
    );
    assert_eq!(
        buf_cur[(dx + 1, f0_h0_y)].fg,
        hunk_div_rest_fg,
        "hunk 0 divider fg must stay at rest when keyboard cursor is on file header"
    );

    // 2. Hover literally over file 1's FileHeader: file 1's hunk 0 divider must
    //    NOT highlight.
    let f1_hdr_flat = state.file_header_row_idx(1).expect("file 1 header");
    let f1_h0_flat = state
        .hunk_starts
        .iter()
        .find(|hs| hs.file == 1 && hs.hunk == 0)
        .expect("file 1 hunk 0")
        .flat;
    let f1_hdr_y =
        (state.last_viewport_start + starts[f1_hdr_flat].saturating_sub(state.scroll)) as u16;
    let f1_h0_y =
        (state.last_viewport_start + starts[f1_h0_flat].saturating_sub(state.scroll)) as u16;
    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: dx + 10,
            row: f1_hdr_y,
            modifiers: KeyModifiers::NONE,
        }),
    );
    let buf_hov = state.render_to_buffer(w, h);
    assert_eq!(
        buf_hov[(dx + 1, f1_h0_y)].bg,
        hunk_div_rest_bg,
        "file 1 hunk 0 divider bg must stay at rest when hovering file 1 header"
    );
    assert_eq!(
        buf_hov[(dx + 1, f1_h0_y)].fg,
        hunk_div_rest_fg,
        "file 1 hunk 0 divider fg must stay at rest when hovering file 1 header"
    );
}

#[test]
fn test_hunk_edit_mode_gates_mutations_and_shows_orange_badge_golden() {
    use diffuse_render::{ansi::Color as YColor, theme::DiffuseTheme};
    use diffuse_tui::event::handle_event;
    use diffuse_tui::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    use ratatui::style::{Color as RColor, Modifier};

    let Some(out) = load_golden_corpus("diffuse/expanded-diff-badge") else {
        return;
    };

    let to_ratatui = |c: YColor| match c {
        YColor::Fixed(idx) => RColor::Indexed(idx),
        YColor::Rgb(r, g, b) => RColor::Rgb(r, g, b),
        _ => RColor::Reset,
    };

    let theme = DiffuseTheme::dark();
    let orange = to_ratatui(theme.palette.ui.count_mods);
    let (w, h) = (120u16, 36u16);
    let mut state =
        AppState::new(out, "test".into(), temp_notes_path(), theme).with_side_by_side(false);

    let line_text = |buf: &ratatui::buffer::Buffer, y: u16| -> String {
        (0..w).map(|x| buf[(x, y)].symbol()).collect()
    };

    // 1. Default mode: no "hunk edit" badge, no hunk-edit commands on ribbon,
    //    and s / u / U / x (on diff row) / X are all gated (no-ops).
    let buf0 = state.render_to_buffer(w, h);
    assert!(
        !line_text(&buf0, 1).contains("hunk edit"),
        "hunk edit badge must be hidden by default"
    );
    let rib0 = line_text(&buf0, h - 1);
    assert!(
        !rib0.contains("[s]tage") && !rib0.contains("[x]discard"),
        "default bottom ribbon must hide hunk editing commands: {rib0}"
    );

    for (code, mods) in [
        (KeyCode::Char('s'), KeyModifiers::NONE),
        (KeyCode::Char('u'), KeyModifiers::NONE),
        (KeyCode::Char('U'), KeyModifiers::SHIFT),
        (KeyCode::Char('x'), KeyModifiers::NONE),
        (KeyCode::Char('X'), KeyModifiers::SHIFT),
    ] {
        handle_event(&mut state, Event::Key(KeyEvent::new(code, mods)));
        assert!(
            state.status_message.is_none(),
            "key {code:?} must be ignored outside hunk edit mode, got {:?}",
            state.status_message
        );
    }

    // 2. Press `H` to enter hunk edit mode: orange badge appears on 2nd status
    //    bar, ribbon reveals hunk-edit keys, navigation remains transparent,
    //    and s/u/U/x/X all dispatch.
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Char('H'), KeyModifiers::SHIFT)),
    );
    let buf_on = state.render_to_buffer(w, h);
    let status_on = line_text(&buf_on, 1);
    let badge_pos = status_on
        .find("hunk edit")
        .expect("2nd status bar must show 'hunk edit' badge when active");
    let badge_col = status_on[..badge_pos].chars().count() as u16;
    assert_eq!(
        buf_on[(badge_col, 1)].fg,
        orange,
        "hunk edit badge must render in orange"
    );
    assert!(
        buf_on[(badge_col, 1)].modifier.contains(Modifier::BOLD),
        "hunk edit badge must be bold"
    );
    let rib_on = line_text(&buf_on, h - 1);
    assert!(
        rib_on.contains("[s]tage") && rib_on.contains("[u]nstage") && rib_on.contains("[x]discard"),
        "hunk edit ribbon must show hunk edit commands: {rib_on}"
    );

    // Transparency: normal navigation still works without leaving mode.
    let row_before = state.row_idx;
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)),
    );
    assert_ne!(state.row_idx, row_before, "navigation remains transparent");

    for (code, mods, expected_substr) in [
        (KeyCode::Char('s'), KeyModifiers::NONE, "stage"),
        (KeyCode::Char('u'), KeyModifiers::NONE, "unstage"),
        (KeyCode::Char('U'), KeyModifiers::SHIFT, "unstage"),
        (KeyCode::Char('x'), KeyModifiers::NONE, "discard"),
        (KeyCode::Char('X'), KeyModifiers::SHIFT, "discard"),
    ] {
        state.status_message = None;
        handle_event(&mut state, Event::Key(KeyEvent::new(code, mods)));
        let msg = state
            .status_message
            .as_ref()
            .map(|m| m.text.as_str())
            .unwrap_or("");
        assert!(
            msg.contains(expected_substr),
            "key {code:?} must dispatch {expected_substr} inside hunk edit mode, got {msg:?}"
        );
    }

    // 3. Press `H` again -> exits hunk edit mode, badge disappears, keys gate.
    state.status_message = None;
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Char('H'), KeyModifiers::SHIFT)),
    );
    let buf_off = state.render_to_buffer(w, h);
    assert!(!line_text(&buf_off, 1).contains("hunk edit"));
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE)),
    );
    assert!(state.status_message.is_none());

    // 4. Re-enter with `H`, then exit cleanly with `Esc`.
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Char('H'), KeyModifiers::NONE)),
    );
    assert!(line_text(&state.render_to_buffer(w, h), 1).contains("hunk edit"));
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
    );
    assert!(!line_text(&state.render_to_buffer(w, h), 1).contains("hunk edit"));
}

#[test]
fn test_split_mode_duplicates_file_and_hunk_headers_when_both_panes_fit_golden() {
    use diffuse_tui::event::handle_event;
    use diffuse_tui::event::{Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

    let Some(out) = load_golden_corpus("diffuse/ansi-optimizer") else {
        return;
    };
    let mut state = AppState::new(
        out,
        "ansi-optimizer".into(),
        temp_notes_path(),
        diffuse_render::DiffuseTheme::dark(),
    );
    state.side_by_side = true;

    let (w, h) = (200u16, 40u16);
    let buf = state.render_to_buffer(w, h);
    let dx = state.last_diff_x;
    let cw = state.last_content_width;
    let (left_w, right_w) = diffuse_render::split_pane_widths(cw);
    let right_start = left_w + 1;

    let row_str = |b: &ratatui::buffer::Buffer, y: u16| -> String {
        (dx as u16..(dx + cw) as u16)
            .map(|x| b[(x, y)].symbol())
            .collect()
    };

    // Find the first file header row and first hunk header row.
    let file_y = (0..h)
        .find(|&y| row_str(&buf, y).starts_with("━━━━ ▼ 1/"))
        .expect("file header row");
    let hunk_y = (0..h)
        .find(|&y| row_str(&buf, y).starts_with("──── 1/"))
        .expect("hunk header row");

    let file_line = row_str(&buf, file_y);
    let hunk_line = row_str(&buf, hunk_y);

    // Both panes must show identical aligned headers separated by `│` at
    // dx + left_w.
    assert_eq!(
        buf[((dx + left_w) as u16, file_y)].symbol(),
        "│",
        "duplicated file header must keep middle divider at col {}: {file_line:?}",
        dx + left_w
    );
    assert_eq!(
        buf[((dx + left_w) as u16, hunk_y)].symbol(),
        "│",
        "duplicated hunk header must keep middle divider at col {}: {hunk_line:?}",
        dx + left_w
    );
    let file_left: String = (dx as u16..(dx + left_w) as u16)
        .map(|x| buf[(x, file_y)].symbol())
        .collect();
    let file_right: String = ((dx + right_start) as u16..(dx + right_start + right_w) as u16)
        .map(|x| buf[(x, file_y)].symbol())
        .collect();
    assert_eq!(
        file_left.trim_end_matches('━'),
        file_right.trim_end_matches('━'),
        "right pane file header must duplicate left pane with identical alignment"
    );

    let hunk_left: String = (dx as u16..(dx + left_w) as u16)
        .map(|x| buf[(x, hunk_y)].symbol())
        .collect();
    let hunk_right: String = ((dx + right_start) as u16..(dx + right_start + right_w) as u16)
        .map(|x| buf[(x, hunk_y)].symbol())
        .collect();
    assert_eq!(
        hunk_left.trim_end_matches('─'),
        hunk_right.trim_end_matches('─'),
        "right pane hunk header must duplicate left pane with identical alignment"
    );

    // Scroll down into the file so sticky file + sticky hunk headers appear and
    // verify they also duplicate in split mode.
    state.scroll = 15;
    let buf_sticky = state.render_to_buffer(w, h);
    let sticky_file_y = (0..h)
        .find(|&y| row_str(&buf_sticky, y).starts_with("━━━━ ▼ 1/"))
        .expect("sticky file header");
    let sticky_hunk_y = (0..h)
        .find(|&y| row_str(&buf_sticky, y).starts_with("──── 1/"))
        .expect("sticky hunk header");
    assert_eq!(
        buf_sticky[((dx + left_w) as u16, sticky_file_y)].symbol(),
        "│"
    );
    assert_eq!(
        buf_sticky[((dx + left_w) as u16, sticky_hunk_y)].symbol(),
        "│"
    );

    // Clicking the duplicated collapse caret in the right pane toggles
    // collapse (even when the file browser shifts the diff viewport right).
    state.scroll = 0;
    let _ = state.render_to_buffer(w, h);
    let caret_col =
        (dx + right_start + diffuse_tui::view::diff_grid::FILE_HEADER_INDICATOR_COL) as u16;
    assert!(!state.collapsed_files.contains(&0));
    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: caret_col,
            row: file_y,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert!(
        state.collapsed_files.contains(&0),
        "clicking duplicated right-pane collapse caret must collapse the file"
    );
    // Uncollapse for narrow-width overflow test.
    state.collapsed_files.remove(&0);

    // At narrow split width (e.g. 90 cols -> left_w = 44), the long file header
    // does not fit in left_w so it must fall back to a single full-width bar,
    // while the shorter hunk header still fits in both panes and duplicates.
    let (nw, nh) = (90u16, 30u16);
    let buf_narrow = state.render_to_buffer(nw, nh);
    let ncw = state.last_content_width;
    let (nleft_w, _) = diffuse_render::split_pane_widths(ncw);
    let nrow_str = |y: u16| -> String {
        (0..ncw as u16)
            .map(|x| buf_narrow[(x, y)].symbol())
            .collect()
    };
    let nfile_y = (0..nh)
        .find(|&y| nrow_str(y).starts_with("━━━━ ▼ 1/"))
        .expect("narrow file header");
    let nhunk_y = (0..nh)
        .find(|&y| nrow_str(y).starts_with("──── 1/"))
        .expect("narrow hunk header");
    assert_ne!(
        buf_narrow[(nleft_w as u16, nfile_y)].symbol(),
        "│",
        "overflowing file header must not duplicate across split panes"
    );
    assert_eq!(
        buf_narrow[(nleft_w as u16, nhunk_y)].symbol(),
        "│",
        "fitting hunk header must still duplicate at narrow split width"
    );
}

#[test]
fn test_gutter_box_left_of_numbers_and_mov_sign_icons() {
    let Some(out) = load_golden_corpus("diffuse/row-groups-contrast") else {
        return;
    };
    let theme = diffuse_render::DiffuseTheme::dark();
    let mut state = AppState::new(out, "test".into(), temp_notes_path(), theme);

    let movsrc_icon_fg = diffuse_tui::view::to_color(
        theme.palette[diffuse_render::theme::Cursor::Rest][diffuse_render::theme::DiffKind::MovSrc]
            .gutter
            .icon
            .color,
    );
    let movtgt_icon_fg = diffuse_tui::view::to_color(
        theme.palette[diffuse_render::theme::Cursor::Rest][diffuse_render::theme::DiffKind::MovTgt]
            .gutter
            .icon
            .color,
    );
    let del_icon_fg = diffuse_tui::view::to_color(
        theme.palette[diffuse_render::theme::Cursor::Rest][diffuse_render::theme::DiffKind::Del]
            .gutter
            .icon
            .color,
    );
    let add_icon_fg = diffuse_tui::view::to_color(
        theme.palette[diffuse_render::theme::Cursor::Rest][diffuse_render::theme::DiffKind::Add]
            .gutter
            .icon
            .color,
    );
    let mod_icon_fg = diffuse_tui::view::to_color(
        theme.palette[diffuse_render::theme::Cursor::Rest][diffuse_render::theme::DiffKind::Mod]
            .gutter
            .icon
            .color,
    );

    let find_first_idx = |pred: &dyn Fn(&diffuse_tui::core::wire::OutputRow) -> bool| -> usize {
        state
            .flat
            .iter()
            .position(|item| state.row_of(item).is_some_and(pred))
            .expect("corpus must contain matching row")
    };

    let mov_src_idx = find_first_idx(&|r| {
        r.kind == diffuse_tui::core::parse::RowKind::Mov
            && r.mov_side == Some(diffuse_tui::core::wire::MovSide::Src)
    });
    let mov_tgt_idx = find_first_idx(&|r| {
        r.kind == diffuse_tui::core::parse::RowKind::Mov
            && r.mov_side == Some(diffuse_tui::core::wire::MovSide::Tgt)
    });
    let grouped_idx = find_first_idx(&|r| {
        r.group
            .is_some_and(diffuse_tui::core::parse::PeerGroup::is_multiline)
    });

    // 1. Unified mode: verify peer-group box glyph sits at diff col 1
    // (immediately after expand col 0 and flush left of line numbers).
    state.side_by_side = false;
    state.row_idx = grouped_idx;
    state.vis_line = 0;
    let (w, h) = (140u16, 30u16);
    let buf = state.render_to_buffer(w, h);
    let dx = state.last_diff_x as u16;
    let mut saw_left_box = false;
    for y in 0..h {
        let sym = buf[(dx + 1, y)].symbol();
        if matches!(sym, "┌" | "│" | "└") && buf[(dx + 1, y)].fg == mod_icon_fg {
            // Confirm digits follow to the right of col 1, and box glyph does
            // NOT appear to the right of digits.
            let line: String = (dx..(dx + 16)).map(|x| buf[(x, y)].symbol()).collect();
            if line.chars().skip(2).any(|c| c.is_ascii_digit()) {
                saw_left_box = true;
                break;
            }
        }
    }
    assert!(
        saw_left_box,
        "peer-group box glyph must render at diff col 1 (between expand col 0 and line numbers)"
    );

    // 2. Unified mode: verify MovSrc renders `≈-` with MovSrc/Del icon colors.
    state.row_idx = mov_src_idx;
    state.vis_line = 0;
    let buf_src = state.render_to_buffer(w, h);
    let dx_src = state.last_diff_x as u16;
    let mut saw_mov_src = false;
    for y in 0..h {
        for x in (dx_src + 2)..(dx_src + 14) {
            if buf_src[(x, y)].symbol() == "≈" && buf_src[(x + 1, y)].symbol() == "-" {
                assert_eq!(buf_src[(x, y)].fg, movsrc_icon_fg, "MovSrc ≈ color");
                assert_eq!(buf_src[(x + 1, y)].fg, del_icon_fg, "MovSrc - color");
                saw_mov_src = true;
                break;
            }
        }
        if saw_mov_src {
            break;
        }
    }
    assert!(
        saw_mov_src,
        "unified MovSrc row must render `≈-` with MovSrc and Del icon colors"
    );

    // 3. Unified mode: verify MovTgt renders `≈+` with MovTgt/Add icon colors
    // and line number in Add gutter number color.
    state.row_idx = mov_tgt_idx;
    state.vis_line = 0;
    let buf_tgt = state.render_to_buffer(w, h);
    let dx_tgt = state.last_diff_x as u16;
    let mut saw_mov_tgt = false;
    for y in 0..h {
        for x in (dx_tgt + 2)..(dx_tgt + 14) {
            if buf_tgt[(x, y)].symbol() == "≈" && buf_tgt[(x + 1, y)].symbol() == "+" {
                assert_eq!(
                    buf_tgt[(x - 1, y)].fg,
                    add_icon_fg,
                    "MovTgt line number color"
                );
                assert_eq!(buf_tgt[(x, y)].fg, movtgt_icon_fg, "MovTgt ≈ color");
                assert_eq!(buf_tgt[(x + 1, y)].fg, add_icon_fg, "MovTgt + color");
                saw_mov_tgt = true;
                break;
            }
        }
        if saw_mov_tgt {
            break;
        }
    }
    assert!(
        saw_mov_tgt,
        "unified MovTgt row must render `≈+` with MovTgt and Add icon colors"
    );

    // 4. Split mode: verify MovSrc renders `≈-` on left pane and MovTgt renders
    // `≈+` on right pane with the same icon colors.
    state.side_by_side = true;
    state.row_idx = mov_src_idx;
    state.vis_line = 0;
    let (sw, sh) = (180u16, 30u16);
    let buf_split_src = state.render_to_buffer(sw, sh);
    let cw = state.last_content_width;
    let (left_w, _) = diffuse_render::split_pane_widths(cw);
    let mut saw_split_src = false;
    for y in 0..sh {
        for x in 2..(left_w.min(16) as u16) {
            if buf_split_src[(x, y)].symbol() == "≈" && buf_split_src[(x + 1, y)].symbol() == "-"
            {
                assert_eq!(buf_split_src[(x, y)].fg, movsrc_icon_fg);
                assert_eq!(buf_split_src[(x + 1, y)].fg, del_icon_fg);
                saw_split_src = true;
                break;
            }
        }
        if saw_split_src {
            break;
        }
    }
    assert!(
        saw_split_src,
        "split MovSrc row must render `≈-` in left pane with MovSrc and Del icon colors"
    );

    state.row_idx = mov_tgt_idx;
    state.vis_line = 0;
    let buf_split_tgt = state.render_to_buffer(sw, sh);
    let right_start = (left_w + 1) as u16;
    let mut saw_split_tgt = false;
    for y in 0..sh {
        for x in (right_start + 1)..(right_start + 14) {
            if buf_split_tgt[(x, y)].symbol() == "≈" && buf_split_tgt[(x + 1, y)].symbol() == "+"
            {
                assert_eq!(buf_split_tgt[(x, y)].fg, movtgt_icon_fg);
                assert_eq!(buf_split_tgt[(x + 1, y)].fg, add_icon_fg);
                saw_split_tgt = true;
                break;
            }
        }
        if saw_split_tgt {
            break;
        }
    }
    assert!(
        saw_split_tgt,
        "split MovTgt row must render `≈+` in right pane with MovTgt and Add icon colors"
    );
}

#[test]
fn test_file_browser_pane_tree_navigation_scrolling_and_toggles() {
    use diffuse_tui::event::{
        Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use diffuse_tui::handle_event;

    let Some(out) = load_golden_corpus("diffuse/row-groups-contrast") else {
        return;
    };
    assert!(
        out.files.len() >= 10,
        "row-groups-contrast must have enough files to exercise tree + independent scrolling"
    );
    let theme = diffuse_render::DiffuseTheme::dark();
    let mut state = AppState::new(out, "test".into(), temp_notes_path(), theme);

    // 0. Files in the UI are ordered to match the files-first file browser
    //    tree, so file indices in the tree are strictly sequential 0..N and
    //    `n`/`p` walks strictly downward/upward without jumping.
    let tree_file_indices: Vec<usize> =
        diffuse_tui::file_browser::build_file_tree(&state.base_output.files)
            .into_iter()
            .filter_map(|r| match r.kind {
                diffuse_tui::file_browser::FileTreeRowKind::File { file_idx, .. } => Some(file_idx),
                diffuse_tui::file_browser::FileTreeRowKind::Dir { .. } => None,
            })
            .collect();
    let expected_seq: Vec<usize> = (0..state.base_output.files.len()).collect();
    assert_eq!(
        tree_file_indices, expected_seq,
        "UI file order must match files-first file browser order strictly sequentially"
    );
    let mut visited = vec![state.current_file_idx()];
    for _ in 1..state.base_output.files.len() {
        state.next_file();
        visited.push(state.current_file_idx());
    }
    assert_eq!(
        visited, expected_seq,
        "`n` navigation must step sequentially down the file browser tree"
    );
    state.goto_file_idx(0);

    // 1. Unified mode at narrow width (100 cols): remaining diff width after a
    //    >= 21-col file browser is < 100, so the pane stays auto-hidden.
    state.side_by_side = false;
    let buf_narrow = state.render_to_buffer(100, 30);
    let row2_narrow: String = (0..100u16).map(|x| buf_narrow[(x, 2)].symbol()).collect();
    assert!(
        row2_narrow.starts_with("━━━━ ▼ 1/"),
        "narrow unified viewport must auto-hide file browser so file header starts at col 0: {row2_narrow:?}"
    );

    // 2. Unified mode at wide width (150 cols): remaining diff width >= 100, so
    //    the file browser auto-appears on the left with a vertical `│` divider
    //    separating it from the diff grid.
    let buf_wide = state.render_to_buffer(150, 30);
    let row2_wide: String = (0..150u16).map(|x| buf_wide[(x, 2)].symbol()).collect();
    let header_col = row2_wide
        .find("━━━━ ▼ 1/")
        .map(|byte_idx| row2_wide[..byte_idx].chars().count())
        .expect("diff file header must render to the right of the file browser");
    assert!(
        (21..=49).contains(&header_col),
        "file browser total width must fit auto-budgeted width + chrome, got header_col={header_col}: {row2_wide:?}"
    );
    assert_eq!(
        buf_wide[((header_col - 1) as u16, 2)].symbol(),
        "│",
        "vertical divider `│` must separate file browser from diff grid"
    );

    // Confirm flattened directories and leaf basenames render in the left pane.
    let pane_text: String = (2..29u16)
        .map(|y| {
            (0..(header_col - 1) as u16)
                .map(|x| buf_wide[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        pane_text.contains('/') && pane_text.contains(".rs"),
        "file browser must show directories and leaf filenames:\n{pane_text}"
    );

    // 3. Split mode threshold: at 180 cols, remaining width after pane is < 161
    //    (< 80 per split pane), so file browser auto-hides; at 210 cols each
    //    split pane gets >= 80 cols so file browser auto-shows.
    state.side_by_side = true;
    let buf_split_180 = state.render_to_buffer(180, 30);
    let r2_s180: String = (0..180u16)
        .map(|x| buf_split_180[(x, 2)].symbol())
        .collect();
    assert!(
        r2_s180.starts_with("━━━━ ▼ 1/"),
        "split 180 cols must auto-hide file browser when split panes would drop below 80 cols: {r2_s180:?}"
    );
    let buf_split_210 = state.render_to_buffer(210, 30);
    let r2_s210: String = (0..210u16)
        .map(|x| buf_split_210[(x, 2)].symbol())
        .collect();
    let split_header_col = r2_s210
        .find("━━━━ ▼ 1/")
        .map(|byte_idx| r2_s210[..byte_idx].chars().count())
        .expect("split 210 cols must render diff file header to the right of file browser");
    assert!(
        split_header_col >= 21,
        "split 210 cols must auto-show file browser: {r2_s210:?}"
    );

    // 4. Click a different file row in the file browser -> jumps to that file
    //    and highlights it.
    state.side_by_side = false;
    let buf_click = state.render_to_buffer(150, 30);
    let tree = diffuse_tui::file_browser::build_file_tree(&state.base_output.files);
    let (target_tree_idx, target_fi) = tree
        .iter()
        .enumerate()
        .find_map(|(i, row)| match row.kind {
            diffuse_tui::file_browser::FileTreeRowKind::File { file_idx, .. }
                if file_idx != state.current_file_idx() && i < 20 =>
            {
                Some((i, file_idx))
            }
            _ => None,
        })
        .expect("must have another visible file row to click");
    let _ = buf_click;
    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 4,
            row: (2 + target_tree_idx) as u16,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert_eq!(
        state.current_file_idx(),
        target_fi,
        "clicking a file row in the browser must jump to that file"
    );

    // 5. Independent scrolling: at short height (12 rows -> 9 viewport rows)
    //    the tree overflows and gets its own scrollbar. Mouse wheel AND
    //    scrollbar click/drag over the file browser scroll the browser without
    //    changing diff `state.scroll`.
    let _ = state.render_to_buffer(150, 12);
    assert!(
        state.last_file_browser_has_scrollbar,
        "overflowing file tree must display its own scrollbar"
    );
    let diff_scroll_before = state.scroll;
    let fb_scroll_before = state.file_browser_scroll;
    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 4,
            row: 5,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert_eq!(
        state.scroll, diff_scroll_before,
        "scrolling inside the file browser must not scroll the diff viewport"
    );
    assert!(
        state.file_browser_scroll > fb_scroll_before,
        "mouse wheel down over file browser must advance file_browser_scroll"
    );

    // Click and drag the file browser scrollbar to the bottom.
    let fb_bar_col = state.last_file_browser_width as u16;
    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: fb_bar_col,
            row: 10,
            modifiers: KeyModifiers::NONE,
        }),
    );
    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: fb_bar_col,
            row: 10,
            modifiers: KeyModifiers::NONE,
        }),
    );
    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: fb_bar_col,
            row: 10,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert_eq!(
        state.scroll, diff_scroll_before,
        "dragging file browser scrollbar must not move diff scroll"
    );
    assert!(
        state.file_browser_scroll > fb_scroll_before,
        "dragging file browser scrollbar to bottom must scroll the tree"
    );

    // 1-col hit-area margin to the left (bar - 1) and right (bar + 1) of the
    // file browser scrollbar track also grabs the scrollbar without selecting a
    // file row or moving diff scroll.
    let fi_before_margin_click = state.current_file_idx();
    for margin_col in [fb_bar_col - 1, fb_bar_col + 1] {
        state.file_browser_scroll = 0;
        handle_event(
            &mut state,
            Event::Mouse(MouseEvent {
                kind: MouseEventKind::Moved,
                column: margin_col,
                row: 5,
                modifiers: KeyModifiers::NONE,
            }),
        );
        assert_eq!(
            state.file_browser_hover, None,
            "hovering scrollbar hit margin col {margin_col} must not highlight a file row"
        );
        assert!(
            state.file_browser_hovered,
            "hovering scrollbar hit margin col {margin_col} remains inside the file browser pane"
        );
        handle_event(
            &mut state,
            Event::Mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: margin_col,
                row: 10,
                modifiers: KeyModifiers::NONE,
            }),
        );
        handle_event(
            &mut state,
            Event::Mouse(MouseEvent {
                kind: MouseEventKind::Up(MouseButton::Left),
                column: margin_col,
                row: 10,
                modifiers: KeyModifiers::NONE,
            }),
        );
        assert!(
            state.file_browser_scroll > 0,
            "clicking file browser scrollbar hit margin col {margin_col} must seek scrollbar"
        );
        assert_eq!(
            state.current_file_idx(),
            fi_before_margin_click,
            "clicking file browser scrollbar hit margin col {margin_col} must not jump files"
        );
        assert_eq!(
            state.scroll, diff_scroll_before,
            "clicking file browser scrollbar hit margin col {margin_col} must not move diff scroll"
        );
    }

    // 5b. Hovering a file row in the browser sets file_browser_hover without
    //     affecting diff hover or selected file, and note badge 💬 renders on
    //     noted files.
    state.base_output.files[target_fi].counts.notes = 1;
    state.file_browser_scroll = 0;
    let buf_noted = state.render_to_buffer(150, 30);
    let noted_row: String = (0..state.last_file_browser_width as u16)
        .map(|x| buf_noted[(x, (2 + target_tree_idx) as u16)].symbol())
        .collect();
    assert!(
        noted_row.contains('💬'),
        "file with review notes must show 💬 indicator in file browser: {noted_row:?}"
    );
    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: 4,
            row: (2 + target_tree_idx) as u16,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert_eq!(state.file_browser_hover, Some(target_tree_idx));
    assert_eq!(state.hover, None);

    // 5c. Hovering over a directory row highlights the directory row itself,
    //     and clicking the directory jumps to its topmost (first DFS) file.
    let (dir_tree_idx, expected_top_file_idx, expected_top_fi) = tree
        .iter()
        .enumerate()
        .find_map(|(i, row)| {
            let diffuse_tui::file_browser::FileTreeRowKind::Dir { .. } = row.kind else {
                return None;
            };
            let dir_depth = row.depth;
            let (first_file_row, first_fi) = tree
                .iter()
                .enumerate()
                .skip(i + 1)
                .take_while(|(_, r)| r.depth > dir_depth)
                .find_map(|(j, r)| match r.kind {
                    diffuse_tui::file_browser::FileTreeRowKind::File { file_idx, .. } => {
                        Some((j, file_idx))
                    }
                    diffuse_tui::file_browser::FileTreeRowKind::Dir { .. } => None,
                })?;
            (first_fi != state.current_file_idx() && first_file_row < 25).then_some((
                i,
                first_file_row,
                first_fi,
            ))
        })
        .expect("must have a visible directory whose topmost descendant file is not selected");
    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: 4,
            row: (2 + dir_tree_idx) as u16,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert_eq!(
        state.file_browser_hover,
        Some(dir_tree_idx),
        "hovering a directory must highlight the directory row itself"
    );
    let buf_dir_hover = state.render_to_buffer(150, 30);
    let hover_bg = {
        let c = theme.palette.hover(diffuse_render::Cursor::Row)[diffuse_render::DiffKind::Ctx]
            .surface
            .bg;
        match c {
            diffuse_render::Color::Fixed(n) => ratatui::style::Color::Indexed(n),
            diffuse_render::Color::Rgb(r, g, b) => ratatui::style::Color::Rgb(r, g, b),
            _ => ratatui::style::Color::Reset,
        }
    };
    let base_bg = match theme.palette.ui.bg_base {
        diffuse_render::Color::Fixed(n) => ratatui::style::Color::Indexed(n),
        diffuse_render::Color::Rgb(r, g, b) => ratatui::style::Color::Rgb(r, g, b),
        _ => ratatui::style::Color::Reset,
    };
    assert_eq!(
        buf_dir_hover[(2, (2 + dir_tree_idx) as u16)].bg,
        hover_bg,
        "hovered directory row must render with hover bg"
    );
    assert_eq!(
        buf_dir_hover[(2, (2 + expected_top_file_idx) as u16)].bg,
        base_bg,
        "unhovered descendant file row must remain at base bg when directory is hovered"
    );
    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 4,
            row: (2 + dir_tree_idx) as u16,
            modifiers: KeyModifiers::NONE,
        }),
    );
    assert_eq!(
        state.current_file_idx(),
        expected_top_fi,
        "clicking a directory row must jump to its topmost descendant file"
    );

    // 5d. While hovering over the file browser pane, Up/Down (and k/j) jump
    //     between files like n/p; moving the pointer back over the diff pane
    //     restores line-by-line movement.
    state.goto_file_idx(0);
    let _ = state.render_to_buffer(150, 30);
    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: 4,
            row: 3,
            modifiers: KeyModifiers::NONE,
        }),
    );
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)),
    );
    assert_eq!(
        state.current_file_idx(),
        1,
        "Down while hovering the file browser pane must jump to the next file"
    );
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)),
    );
    assert_eq!(
        state.current_file_idx(),
        2,
        "second Down while hovering the file browser pane must jump to the next file"
    );
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)),
    );
    assert_eq!(
        state.current_file_idx(),
        1,
        "Up while hovering the file browser pane must jump to the previous file"
    );
    // Hovering empty padding below the last tree row inside the file pane also
    // keeps file-jump navigation active.
    let empty_fb_row = (2 + tree.len()).min(28) as u16;
    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: 4,
            row: empty_fb_row,
            modifiers: KeyModifiers::NONE,
        }),
    );
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)),
    );
    assert_eq!(
        state.current_file_idx(),
        0,
        "Up while hovering empty area of the file browser pane must jump to the previous file"
    );

    // Moving the pointer into the diff viewport restores normal line movement.
    let diff_col = (state.last_diff_x + 4) as u16;
    handle_event(
        &mut state,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: diff_col,
            row: 3,
            modifiers: KeyModifiers::NONE,
        }),
    );
    let row_before_down = state.row_idx;
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)),
    );
    assert_eq!(
        state.current_file_idx(),
        0,
        "Down while hovering the diff viewport must stay within file 0"
    );
    assert!(
        state.row_idx > row_before_down,
        "Down while hovering the diff viewport must advance row_idx line by line"
    );

    // 6. Keyboard shortcut `f` hides the auto-shown pane; `F4` brings it back.
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE)),
    );
    let buf_hidden = state.render_to_buffer(150, 30);
    let r2_hidden: String = (0..150u16).map(|x| buf_hidden[(x, 2)].symbol()).collect();
    assert!(
        !r2_hidden.chars().take(38).any(|c| c == '│'),
        "`f` toggle must hide the file browser even on wide terminals: {r2_hidden:?}"
    );

    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::F(4), KeyModifiers::NONE)),
    );
    let buf_forced = state.render_to_buffer(100, 30);
    let r2_forced: String = (0..100u16).map(|x| buf_forced[(x, 2)].symbol()).collect();
    assert!(
        r2_forced.chars().take(36).any(|c| c == '│'),
        "`F4` toggle must force the file browser visible even on narrow 100-col terminals: {r2_forced:?}"
    );
}

#[test]
fn test_streaming_append_slots_files_in_files_first_tree_order() {
    let Some(out) = load_golden_corpus("diffuse/theme-scrollbar-palette") else {
        return;
    };
    let batch_state = AppState::new(
        out.clone(),
        "test".into(),
        temp_notes_path(),
        diffuse_render::DiffuseTheme::dark(),
    );
    let batch_paths: Vec<PathBuf> = batch_state
        .base_output
        .files
        .iter()
        .map(|f| f.path.clone())
        .collect();

    // Confirm raw pipeline order (git diff order) actually differs from UI
    // files-first tree order on this corpus (so this test is non-vacuous).
    let pipeline_paths: Vec<PathBuf> = out.files.iter().map(|f| f.path.clone()).collect();
    assert_ne!(
        pipeline_paths, batch_paths,
        "theme-scrollbar-palette must have files whose git diff order differs from files-first tree order"
    );

    // Stream files in reverse pipeline order (worst-case slotting before
    // already-ingested files) and confirm UI ends up in exact files-first tree
    // order while keeping the active file anchored when earlier files slot in.
    let mut empty = out.clone();
    empty.files.clear();
    let mut stream_state = AppState::new(
        empty,
        "test".into(),
        temp_notes_path(),
        diffuse_render::DiffuseTheme::dark(),
    );
    let mut rev_files = out.files.clone();
    rev_files.reverse();
    let first_path = rev_files[0].path.clone();
    stream_state.append_file(rev_files[0].clone());
    assert_eq!(stream_state.current_file().unwrap().path, first_path);

    // Collapse the first streamed file and verify its collapsed state stays
    // attached to the same path as earlier files slot in before it.
    let first_fi = stream_state.current_file_idx();
    stream_state.collapsed_files.insert(first_fi);

    for f in rev_files.into_iter().skip(1) {
        stream_state.append_file(f);
    }

    let streamed_paths: Vec<PathBuf> = stream_state
        .base_output
        .files
        .iter()
        .map(|f| f.path.clone())
        .collect();
    assert_eq!(
        streamed_paths, batch_paths,
        "streaming append_file must slot files into the exact same files-first tree order as batch load"
    );
    assert_eq!(
        stream_state.current_file().unwrap().path,
        first_path,
        "slotting earlier files ahead during streaming must preserve cursor on the active file"
    );
    let new_first_fi = stream_state
        .base_output
        .files
        .iter()
        .position(|f| f.path == first_path)
        .unwrap();
    assert!(
        stream_state.collapsed_files.contains(&new_first_fi),
        "collapsed_files indices must shift cleanly when earlier files slot in"
    );
}

#[test]
fn test_secondary_status_bar_hides_common_prefix_when_file_browser_visible() {
    use diffuse_tui::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    use diffuse_tui::handle_event;

    let Some(out) = load_golden_corpus("diffuse/scrollbar-grab-drag") else {
        return;
    };
    let mut state = AppState::new(
        out,
        "test".into(),
        temp_notes_path(),
        diffuse_render::DiffuseTheme::dark(),
    );
    let prefix = "crates/diffuse-tui/src/";

    // 1. Wide terminal: file browser is auto-shown -> shared prefix is omitted
    //    from the 2nd status bar (row 1), while diff headers still strip it.
    let buf_wide = state.render_to_buffer(150, 30);
    assert!(
        state.last_file_browser_width > 0,
        "file browser must be visible at 150 cols"
    );
    let status_wide: String = (0..149u16).map(|x| buf_wide[(x, 1)].symbol()).collect();
    assert!(
        !status_wide.contains(prefix),
        "2nd status bar must omit shared prefix when file browser is active: {status_wide:?}"
    );
    assert_eq!(
        status_wide.trim(),
        "unified diff",
        "2nd status bar must show active mode badge without shared prefix when file browser is active: {status_wide:?}"
    );
    let header_wide: String = (state.last_diff_x as u16..149u16)
        .map(|x| buf_wide[(x, 2)].symbol())
        .collect();
    assert!(
        header_wide.contains("app.rs") && !header_wide.contains(prefix),
        "diff file header must keep stripping the shared prefix: {header_wide:?}"
    );

    // 2. Active badges (e.g. hunk edit) still render on the 2nd status bar
    //    without prepending the shared prefix while the file browser is active.
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Char('H'), KeyModifiers::NONE)),
    );
    let buf_wide_badge = state.render_to_buffer(150, 30);
    let status_wide_badge: String = (0..149u16)
        .map(|x| buf_wide_badge[(x, 1)].symbol())
        .collect();
    assert!(
        status_wide_badge.contains("hunk edit") && !status_wide_badge.contains(prefix),
        "2nd status bar must show badges without shared prefix when file browser is active: {status_wide_badge:?}"
    );

    // 3. Toggling the file browser off (`f`) restores the shared prefix on the
    //    2nd status bar alongside active badges.
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE)),
    );
    let buf_hidden = state.render_to_buffer(150, 30);
    assert_eq!(state.last_file_browser_width, 0);
    let status_hidden: String = (0..149u16).map(|x| buf_hidden[(x, 1)].symbol()).collect();
    assert!(
        status_hidden.contains(prefix) && status_hidden.contains("hunk edit"),
        "2nd status bar must show shared prefix and badges when file browser is hidden: {status_hidden:?}"
    );

    // 4. Narrow terminal in auto mode: file browser auto-hides -> prefix shown;
    //    forcing file browser open (`F4`) hides the prefix again.
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Char('H'), KeyModifiers::NONE)),
    );
    state.show_file_browser = None;
    let buf_narrow = state.render_to_buffer(100, 30);
    assert_eq!(state.last_file_browser_width, 0);
    let status_narrow: String = (0..99u16).map(|x| buf_narrow[(x, 1)].symbol()).collect();
    assert!(
        status_narrow.contains(prefix),
        "2nd status bar must show shared prefix when file browser is auto-hidden: {status_narrow:?}"
    );

    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::F(4), KeyModifiers::NONE)),
    );
    let buf_narrow_forced = state.render_to_buffer(100, 30);
    assert!(state.last_file_browser_width > 0);
    let status_narrow_forced: String = (0..99u16)
        .map(|x| buf_narrow_forced[(x, 1)].symbol())
        .collect();
    assert!(
        !status_narrow_forced.contains(prefix) && status_narrow_forced.trim() == "unified diff",
        "2nd status bar must omit shared prefix and show mode badge when file browser is forced visible: {status_narrow_forced:?}"
    );
}

#[test]
fn test_file_browser_widens_for_long_filenames_and_clamps_to_auto_budget() {
    let Some(out) = load_golden_corpus("diffuse/theme-light-toggle") else {
        return;
    };
    let mut state = AppState::new(
        out,
        "test".into(),
        temp_notes_path(),
        diffuse_render::DiffuseTheme::dark(),
    );

    // Jump to the last file (`plan/Light Theme & Automatic Terminal Mode
    // Detection.md`) so it is scrolled into view in the file browser.
    let last_fi = state.base_output.files.len() - 1;
    state.goto_file_idx(last_fi);
    let long_name = "Light Theme & Automatic Terminal Mode Detection.md";

    // 1. Unified 200x30: pane widens past 36 cols to show the full 50-char
    //    filename + counts without truncation while keeping >= 100 diff cols.
    state.side_by_side = false;
    let buf_u200 = state.render_to_buffer(200, 30);
    assert!(
        state.last_file_browser_width > 50,
        "file browser must widen past 50 cols to fit long filename, got {}",
        state.last_file_browser_width
    );
    assert!(
        200 - state.last_diff_x > 100,
        "unified diff grid must retain >= 100 cols"
    );
    let pane_u200: String = (2..29u16)
        .map(|y| {
            (0..state.last_file_browser_width as u16)
                .map(|x| buf_u200[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        pane_u200.contains(long_name),
        "long filename must render untruncated in 200-col unified view:\n{pane_u200}"
    );

    // 2. Split 200x30: auto-budget clamps the file browser instead of hiding
    //    it, preserving >= 80 cols per split pane.
    state.side_by_side = true;
    let _buf_s200 = state.render_to_buffer(200, 30);
    assert!(
        state.last_file_browser_width >= 20,
        "split 200-col view must keep file browser visible via auto-budget clamping, got {}",
        state.last_file_browser_width
    );
    let (lw200, rw200) = diffuse_render::split_pane_widths(state.last_content_width);
    assert!(
        lw200 >= 80 && rw200 >= 80,
        "split 200-col view must retain >= 80 cols per pane, got ({lw200}, {rw200})"
    );

    // 3. Split 240x30: enough room for the full 50-char filename + counts while
    //    keeping >= 80 cols per split pane.
    let buf_s240 = state.render_to_buffer(240, 30);
    assert!(
        state.last_file_browser_width > 50,
        "split 240-col view must widen past 50 cols to fit long filename, got {}",
        state.last_file_browser_width
    );
    let (lw240, rw240) = diffuse_render::split_pane_widths(state.last_content_width);
    assert!(
        lw240 >= 80 && rw240 >= 80,
        "split 240-col view must retain >= 80 cols per pane, got ({lw240}, {rw240})"
    );
    let pane_s240: String = (2..29u16)
        .map(|y| {
            (0..state.last_file_browser_width as u16)
                .map(|x| buf_s240[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        pane_s240.contains(long_name),
        "long filename must render untruncated in 240-col split view:\n{pane_s240}"
    );
}

#[test]
fn test_control_chars_in_diff_and_status_message_never_panic_buffer_diff() {
    use diffuse_core::{merge::RunKind, wire::OutputRun};
    use ratatui::buffer::Buffer;

    let Some(mut out) = load_golden_corpus("diffuse/scrollbar-grab-drag") else {
        return;
    };
    // Inject raw control characters (CR, LF, ESC, BEL, DEL, C1) into a visible
    // diff row on the first file, simulating CRLF/binary/escape artifacts.
    if let Some(row) = out.files[0].hunks[0].rows.first_mut() {
        row.runs.push(OutputRun {
            kind: RunKind::Ctx,
            text: "\r\x1b[31m\x07\x7f\u{0085}ok".into(),
            color: Default::default(),
            sgr: None,
        });
    }

    let mut state = AppState::new(
        out,
        "test".into(),
        temp_notes_path(),
        diffuse_render::DiffuseTheme::dark(),
    );
    // Multiline error message (e.g. from concurrent git lock failure).
    state.set_status_message("fatal: index.lock exists\r\nretry later".to_string(), false);

    for (sbs, w, h) in [(false, 150u16, 30u16), (true, 220u16, 30u16)] {
        state.side_by_side = sbs;
        let buf = state.render_to_buffer(w, h);
        // Exercises ratatui's Buffer::diff -> Cell::cell_width debug_assert!
        // that panics if any cell holds an unfiltered ASCII control byte.
        let empty = Buffer::empty(*buf.area());
        let _ = empty.diff(&buf);

        for cell in &buf.content {
            assert!(
                !cell.symbol().contains(char::is_control),
                "buffer cell must never contain a control character: {:?}",
                cell.symbol()
            );
        }

        // Status bar flattens multiline error into readable space-separated
        // text.
        let status_row: String = (0..w - 1).map(|x| buf[(x, 1)].symbol()).collect();
        assert!(
            status_row.contains("fatal: index.lock exists retry later"),
            "status bar must flatten newlines to spaces: {status_row:?}"
        );
    }
}

#[test]
fn test_auto_split_requires_file_pane_and_single_file_shows_file_pane() {
    let Some(out) = load_golden_corpus("diffuse/scrollbar-grab-drag") else {
        return;
    };

    // 1. Multi-file diff: monotonic progression across 100 -> 122 -> 183 -> 184
    //    cols.
    let mut state = AppState::new(
        out.clone(),
        "test".into(),
        temp_notes_path(),
        diffuse_render::DiffuseTheme::dark(),
    )
    .with_explicit_side_by_side(None);

    state.adapt_side_by_side_to_width(100);
    let _ = state.render_to_buffer(100, 30);
    assert!(!state.side_by_side, "100 cols must stay unified");
    assert_eq!(
        state.last_file_browser_width, 0,
        "100 cols must hide file pane"
    );

    state.adapt_side_by_side_to_width(122);
    let _ = state.render_to_buffer(122, 30);
    assert!(!state.side_by_side, "122 cols must stay unified");
    assert!(
        state.last_file_browser_width >= 30,
        "122 cols must show a comfortably wide file pane (>= 30 cols) with >= 80 diff cols, got {}",
        state.last_file_browser_width
    );
    assert!(
        state.last_content_width >= 80,
        "122 cols unified diff grid must retain >= 80 cols, got {}",
        state.last_content_width
    );

    state.adapt_side_by_side_to_width(183);
    let _ = state.render_to_buffer(183, 30);
    assert!(
        !state.side_by_side,
        "183 cols must stay unified rather than hiding the file pane"
    );
    assert!(
        state.last_file_browser_width >= 20,
        "183 cols must keep file pane visible in unified mode"
    );

    state.adapt_side_by_side_to_width(184);
    let _ = state.render_to_buffer(184, 30);
    assert!(state.side_by_side, "184 cols must auto-enable split mode");
    assert!(
        state.last_file_browser_width >= 20,
        "184 cols must show file pane alongside split panes"
    );
    let (lw, rw) = diffuse_render::split_pane_widths(state.last_content_width);
    assert!(
        lw >= 80 && rw >= 80,
        "184 cols split mode must give >= 80 cols per pane, got ({lw}, {rw})"
    );

    // 2. Single-file diff: always shows file pane when width fits and uses the
    //    exact same 184-col auto-split threshold.
    let mut single_out = out;
    single_out.files.truncate(1);
    let mut single = AppState::new(
        single_out,
        "test".into(),
        temp_notes_path(),
        diffuse_render::DiffuseTheme::dark(),
    )
    .with_explicit_side_by_side(None);

    single.adapt_side_by_side_to_width(100);
    let _ = single.render_to_buffer(100, 30);
    assert!(!single.side_by_side);
    assert_eq!(single.last_file_browser_width, 0);

    single.adapt_side_by_side_to_width(122);
    let _ = single.render_to_buffer(122, 30);
    assert!(!single.side_by_side);
    assert!(
        single.last_file_browser_width >= 20,
        "single-file diff must show file pane at 122 cols"
    );

    single.adapt_side_by_side_to_width(183);
    let _ = single.render_to_buffer(183, 30);
    assert!(
        !single.side_by_side,
        "single-file diff must use the same 184-col split threshold"
    );
    assert!(single.last_file_browser_width >= 20);

    single.adapt_side_by_side_to_width(184);
    let _ = single.render_to_buffer(184, 30);
    assert!(single.side_by_side);
    assert!(single.last_file_browser_width >= 20);
}

#[test]
fn test_cargo_lock_renders_toml_syntax_highlighting_and_context_expansion() {
    use diffuse_core::{PipelineOptions, pipeline::run_pipeline_full};
    use diffuse_render::{DiffuseTheme, ansi::Color as YColor};
    use ratatui::style::Color as RColor;

    let Some(out) = load_golden_corpus("diffuse/theme-light-toggle") else {
        return;
    };
    let to_ratatui = |c: YColor| match c {
        YColor::Fixed(idx) => RColor::Indexed(idx),
        YColor::Rgb(r, g, b) => RColor::Rgb(r, g, b),
        _ => RColor::Reset,
    };

    let theme = DiffuseTheme::dark();
    let syn = &theme.palette[diffuse_render::Cursor::Rest][diffuse_render::DiffKind::Ctx].syntax;
    let str_fg = to_ratatui(syn.string);
    let punct_fg = to_ratatui(syn.operator);

    // Run fresh pipeline over Cargo.lock's diff from the golden fixture so this
    // tests live syntax classification rather than frozen pre-classified wire
    // runs.
    let cargo_lock_diff = "\
diff --git a/Cargo.lock b/Cargo.lock
--- a/Cargo.lock
+++ b/Cargo.lock
@@ -1,4 +1,5 @@
 [[package]]
 name = \"diffuse-render\"
 version = \"0.1.0\"
+edition = 2024
 dependencies = [
";
    let fresh = run_pipeline_full(cargo_lock_diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(fresh, "test".into(), temp_notes_path(), theme);
    let buf = state.render_to_buffer(120, 20);

    // Find the `name = "diffuse-render"` row and verify `=` is operator-colored
    // and `"diffuse-render"` is string-colored (TOML profile).
    let (eq_x, str_x, row_y) = (0..20u16)
        .find_map(|y| {
            let line: String = (0..120u16).map(|x| buf[(x, y)].symbol()).collect();
            let eq = line.find("= \"diffuse-render\"")?;
            let q = eq + 2;
            Some((
                line[..eq].chars().count() as u16,
                line[..q].chars().count() as u16,
                y,
            ))
        })
        .expect("must render Cargo.lock name row");
    assert_eq!(
        buf[(eq_x, row_y)].fg,
        punct_fg,
        "`=` in Cargo.lock must highlight with TOML operator color"
    );
    assert_eq!(
        buf[(str_x, row_y)].fg,
        str_fg,
        "string literal in Cargo.lock must highlight with TOML string color"
    );

    // Also confirm context expansion on Cargo.lock (which calls
    // `AppState::get_line_runs`) classifies expanded lines with TOML colors.
    let mut loaded = AppState::new(out, "test".into(), temp_notes_path(), theme);
    let cargo_fi = loaded
        .base_output
        .files
        .iter()
        .position(|f| f.path == Path::new("Cargo.lock"))
        .expect("theme-light-toggle must contain Cargo.lock");
    loaded.base_output.files[cargo_fi].content_runs.clear();
    assert!(loaded.expand_hunk_above(cargo_fi, 0));
    let first_expanded = &loaded.base_output.files[cargo_fi].hunks[0].rows[0];
    assert!(
        first_expanded
            .runs
            .iter()
            .any(|r| r.color != diffuse_syntax::TokenColor::default()),
        "expanded context lines in Cargo.lock must receive TOML token colors: {:?}",
        first_expanded.runs
    );
}

/// Specification integration test: `j`/`k` navigate hunks (replacing line
/// motion), `↑`/`↓` retain line-by-line motion, and `J`/`K` are completely
/// unbound across both key handling and rendered UI hints (ribbon + help
/// modal).
#[test]
fn test_jk_hunk_navigation_arrows_line_move_and_shift_jk_removed_golden() {
    use diffuse_tui::event::handle_event;
    use diffuse_tui::event::{Event, KeyCode, KeyEvent, KeyModifiers};

    let Some(out) = load_golden_corpus("diffuse/expanded-diff-badge") else {
        return;
    };
    let mut state = AppState::new(
        out,
        "diffuse".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    );
    assert!(
        state.hunk_starts.len() >= 3,
        "fixture must contain multiple hunks"
    );

    let (w, h) = (140u16, 36u16);
    let buf = state.render_to_buffer(w, h);
    let ribbon: String = (0..w).map(|x| buf[(x, h - 1)].symbol()).collect();
    assert!(
        !ribbon.contains("[↑/↓]move") && ribbon.contains("[j/k]hunk"),
        "normal ribbon must advertise [j/k]hunk and not [↑/↓]move: {ribbon:?}"
    );
    assert!(
        !ribbon.contains("[j/k]move") && !ribbon.contains("[J/K]hunk"),
        "normal ribbon must not mention legacy [j/k]move or [J/K]hunk: {ribbon:?}"
    );

    // `Down` / `Up` perform single-line cursor movement.
    let start_row = state.row_idx;
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)),
    );
    assert_eq!(state.row_idx, start_row + 1, "Down must advance one row");
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)),
    );
    assert_eq!(state.row_idx, start_row, "Up must step back one row");

    // `j` jumps directly to the next hunk start; `k` returns to the previous
    // hunk start.
    let hunk0 = state.hunk_starts[0].flat;
    let hunk1 = state.hunk_starts[1].flat;
    let hunk2 = state.hunk_starts[2].flat;
    assert_eq!(state.row_idx, start_row);
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE)),
    );
    assert_eq!(state.row_idx, hunk1, "`j` must jump to hunk 1");
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE)),
    );
    assert_eq!(state.row_idx, hunk2, "second `j` must jump to hunk 2");
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE)),
    );
    assert_eq!(state.row_idx, hunk1, "`k` must jump back to hunk 1");
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE)),
    );
    assert_eq!(state.row_idx, hunk0, "second `k` must jump back to hunk 0");

    // Legacy `J` and `K` (both with SHIFT and NONE modifiers) must be no-ops.
    for (ch, mods) in [
        ('J', KeyModifiers::SHIFT),
        ('J', KeyModifiers::NONE),
        ('K', KeyModifiers::SHIFT),
        ('K', KeyModifiers::NONE),
    ] {
        let before = state.row_idx;
        handle_event(
            &mut state,
            Event::Key(KeyEvent::new(KeyCode::Char(ch), mods)),
        );
        assert_eq!(
            state.row_idx, before,
            "legacy `{ch}` ({mods:?}) must be completely unbound"
        );
    }

    // Hunk-edit mode ribbon also reflects `[↑/↓]move` and `[j/k]hunk`.
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Char('H'), KeyModifiers::SHIFT)),
    );
    let buf_edit = state.render_to_buffer(w, h);
    let ribbon_edit: String = (0..w).map(|x| buf_edit[(x, h - 1)].symbol()).collect();
    assert!(
        !ribbon_edit.contains("[↑/↓]move") && ribbon_edit.contains("[j/k]hunk"),
        "hunk-edit ribbon must advertise [j/k]hunk and not [↑/↓]move: {ribbon_edit:?}"
    );
    assert!(
        !ribbon_edit.contains("[j/k]move") && !ribbon_edit.contains("[J/K]hunk"),
        "hunk-edit ribbon must not mention legacy [j/k]move or [J/K]hunk: {ribbon_edit:?}"
    );

    // Help modal renders updated bindings with zero legacy `J`/`K` entries.
    handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE)),
    );
    let buf_help = state.render_to_buffer(w, h);
    let help_text: String = (0..h)
        .map(|y| {
            (0..w)
                .map(|x| buf_help[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        help_text.contains("↓ / ↑") && help_text.contains("j · } / k · {"),
        "help modal must document ↓ / ↑ for lines and j · }} / k · {{ for hunks"
    );
    assert!(
        !help_text.contains("j · ↓") && !help_text.contains("J · }"),
        "help modal must not contain legacy j/k line or J/K hunk bindings"
    );
}

/// Primary golden-driven integration test for relocating Help to `h`/`F1`
/// (dropping `h`/`l` horizontal scroll) and vim/less find-all search (`/` / `?`
/// prompt in the 2nd status bar, Readline editing, >=3-char live smart-case
/// highlighting & live-jump, Enter-forced short match, n/p overlay with
/// collapsed-file auto-expand, re-opening pre-filled query, split-view
/// highlighting, and Esc cancel/restore).
#[test]
fn test_find_all_search_prompt_overlay_highlighting_and_help_relocation_golden() {
    use diffuse_tui::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    use diffuse_tui::{event::handle_event, view::to_color};

    let Some(out) = load_golden_corpus("diffuse/expanded-diff-badge") else {
        return;
    };
    let theme = diffuse_tui::render::DiffuseTheme::dark();
    let match_bg = to_color(theme.palette.ui.search_match_bg);
    let active_bg = to_color(theme.palette.ui.search_active_bg);
    let mut state = AppState::new(out, "diffuse".into(), temp_notes_path(), theme);
    let (w, h) = (140u16, 36u16);

    let render_lines = |st: &mut AppState| -> (ratatui::buffer::Buffer, Vec<String>) {
        let buf = st.render_to_buffer(w, h);
        let lines = (0..h)
            .map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect::<String>())
            .collect();
        (buf, lines)
    };
    let count_bg = |buf: &ratatui::buffer::Buffer, target: ratatui::style::Color| -> usize {
        let mut n = 0;
        for y in 2..(h - 1) {
            for x in 0..w {
                if buf[(x, y)].bg == target {
                    n += 1;
                }
            }
        }
        n
    };
    let press = |st: &mut AppState, code: KeyCode, mods: KeyModifiers| {
        handle_event(st, Event::Key(KeyEvent::new(code, mods)));
    };
    let type_str = |st: &mut AppState, text: &str| {
        for ch in text.chars() {
            let mods = if ch.is_ascii_uppercase() {
                KeyModifiers::SHIFT
            } else {
                KeyModifiers::NONE
            };
            press(st, KeyCode::Char(ch), mods);
        }
    };

    // 1. Help relocated to `h` and `F1`; `l` no longer scrolls horizontally
    //    while `Right` / `Left` still do.
    let (_, lines0) = render_lines(&mut state);
    assert!(
        lines0[(h - 1) as usize].contains("[h]help")
            && lines0[(h - 1) as usize].contains("[/]find"),
        "normal ribbon must advertise [h]help and [/]find: {:?}",
        lines0[(h - 1) as usize]
    );
    press(&mut state, KeyCode::Char('l'), KeyModifiers::NONE);
    assert_eq!(state.col_offset, 0, "`l` must no longer scroll right");
    press(&mut state, KeyCode::Right, KeyModifiers::NONE);
    assert!(state.col_offset > 0, "`Right` must still scroll right");
    press(&mut state, KeyCode::Left, KeyModifiers::NONE);
    assert_eq!(state.col_offset, 0, "`Left` must still scroll left");

    press(&mut state, KeyCode::F(1), KeyModifiers::NONE);
    assert!(state.show_help, "`F1` must open help");
    press(&mut state, KeyCode::F(1), KeyModifiers::NONE);
    assert!(!state.show_help, "`F1` must close help");
    press(&mut state, KeyCode::Char('h'), KeyModifiers::NONE);
    assert!(state.show_help, "`h` must open help");
    press(&mut state, KeyCode::Char('h'), KeyModifiers::NONE);
    assert!(!state.show_help, "`h` must close help");

    // 2. `/` enters the modal search prompt on the 2nd status bar. Typing < 3
    //    chars does not highlight; reaching >= 3 chars live-searches
    //    (smart-case), highlights active + other matches, and live-jumps.
    let origin_row = state.row_idx;
    let origin_scroll = state.scroll;
    press(&mut state, KeyCode::Char('/'), KeyModifiers::NONE);
    assert!(state.is_in_modal(), "search prompt must be modal");
    type_str(&mut state, "ex");
    let (buf_2, lines_2) = render_lines(&mut state);
    assert!(
        lines_2[1].contains("/ex"),
        "2nd status bar must render `/ex` prompt: {:?}",
        lines_2[1]
    );
    assert_eq!(
        count_bg(&buf_2, active_bg) + count_bg(&buf_2, match_bg),
        0,
        "queries under 3 chars must not highlight before Enter"
    );

    // 3rd char triggers live search for "exp" (case-insensitive because all
    // lowercase) and live-jumps to the first match.
    type_str(&mut state, "p");
    let (buf_3, lines_3) = render_lines(&mut state);
    assert!(
        lines_3[1].contains("/exp") && lines_3[1].contains("1/"),
        "2nd status bar must display `/exp` with match counter: {:?}",
        lines_3[1]
    );
    assert!(
        count_bg(&buf_3, active_bg) >= 3,
        "active match must be highlighted with search_active_bg"
    );

    // Smart-case: appending an uppercase char switches to case-sensitive.
    type_str(&mut state, "AND_NONE_XYZ");
    let (_, lines_none) = render_lines(&mut state);
    assert!(
        lines_none[1].contains("no matches"),
        "unmatched query must report 'no matches': {:?}",
        lines_none[1]
    );

    // Readline editing inside the prompt: Ctrl+u clears, re-type, Left +
    // Ctrl+k kills to end, Ctrl+w deletes last word.
    press(&mut state, KeyCode::Char('u'), KeyModifiers::CONTROL);
    type_str(&mut state, "pub fn extra");
    press(&mut state, KeyCode::Char('w'), KeyModifiers::CONTROL);
    let (_, lines_cw) = render_lines(&mut state);
    assert!(
        lines_cw[1].contains("/pub fn"),
        "Ctrl+w must delete the last word in the prompt: {:?}",
        lines_cw[1]
    );
    press(&mut state, KeyCode::Left, KeyModifiers::NONE);
    press(&mut state, KeyCode::Left, KeyModifiers::NONE);
    press(&mut state, KeyCode::Left, KeyModifiers::NONE);
    press(&mut state, KeyCode::Char('k'), KeyModifiers::CONTROL);
    let (_, lines_ck) = render_lines(&mut state);
    assert!(
        lines_ck[1].contains("/pub"),
        "Left + Ctrl+k must kill to end of prompt: {:?}",
        lines_ck[1]
    );

    // Esc from prompt cancels search, clears highlights, and restores origin.
    press(&mut state, KeyCode::Esc, KeyModifiers::NONE);
    assert!(!state.is_in_modal(), "Esc must leave search prompt");
    assert_eq!(
        state.row_idx, origin_row,
        "Esc from prompt restores row_idx"
    );
    assert_eq!(
        state.scroll, origin_scroll,
        "Esc from prompt restores scroll"
    );
    let (buf_cleared, _) = render_lines(&mut state);
    assert_eq!(
        count_bg(&buf_cleared, active_bg) + count_bg(&buf_cleared, match_bg),
        0,
        "Esc must remove all search highlights"
    );

    // 3. Pressing Enter on a short (2-char) query forces search and enters the
    //    find overlay (`n`/`p`, `/`, `?`, `Esc`).
    press(&mut state, KeyCode::Char('/'), KeyModifiers::NONE);
    type_str(&mut state, "fn");
    press(&mut state, KeyCode::Enter, KeyModifiers::NONE);
    assert!(
        !state.is_in_modal(),
        "find overlay must not block normal navigation"
    );
    let (buf_ov, lines_ov) = render_lines(&mut state);
    assert!(
        lines_ov[1].contains("/fn") && lines_ov[1].contains('/'),
        "overlay 2nd status bar must show query and counter: {:?}",
        lines_ov[1]
    );
    assert!(
        lines_ov[(h - 1) as usize].contains("[n/p]match"),
        "overlay bottom ribbon must show search controls: {:?}",
        lines_ov[(h - 1) as usize]
    );
    assert!(
        count_bg(&buf_ov, active_bg) >= 2,
        "Enter on 2-char query must highlight active match"
    );

    // `n` advances match index; `p` steps back.
    let first_match_row = state.row_idx;
    press(&mut state, KeyCode::Char('n'), KeyModifiers::NONE);
    let (_, lines_n2) = render_lines(&mut state);
    assert!(
        lines_n2[1].contains("2/"),
        "`n` in find overlay must advance to match 2: {:?}",
        lines_n2[1]
    );
    press(&mut state, KeyCode::Char('p'), KeyModifiers::NONE);
    assert_eq!(
        state.row_idx, first_match_row,
        "`p` in find overlay must return to match 1"
    );

    // 4. Auto-expand collapsed file when search jumps into a collapsed file.
    let target_fi = (1..state.base_output.files.len())
        .find(|&fi| {
            state.base_output.files[fi]
                .hunks
                .iter()
                .flat_map(|hk| hk.rows.iter())
                .any(|r| r.text().to_ascii_lowercase().contains("fn"))
        })
        .expect("fixture must have a second file containing 'fn'");
    state.toggle_file_collapse(target_fi);
    assert!(state.collapsed_files.contains(&target_fi));
    let mut landed = false;
    for _ in 0..200 {
        press(&mut state, KeyCode::Char('n'), KeyModifiers::NONE);
        if state.current_file_idx() == target_fi {
            landed = true;
            break;
        }
    }
    assert!(
        landed,
        "search `n` must reach matches inside collapsed files"
    );
    assert!(
        !state.collapsed_files.contains(&target_fi),
        "jumping to a match inside a collapsed file must auto-expand it"
    );

    // 5. Pressing `?` while in the find overlay re-opens the prompt pre-filled
    //    with the current query (`?fn`) in backward direction.
    press(&mut state, KeyCode::Char('?'), KeyModifiers::SHIFT);
    assert!(state.is_in_modal(), "`?` in overlay must re-open prompt");
    let (_, lines_back_prompt) = render_lines(&mut state);
    assert!(
        lines_back_prompt[1].contains("?fn"),
        "`?` from overlay must pre-fill current query with `?` prefix: {:?}",
        lines_back_prompt[1]
    );
    press(&mut state, KeyCode::Enter, KeyModifiers::NONE);

    // `Esc` from overlay clears highlights and restores `n`/`p` to file jumps.
    press(&mut state, KeyCode::Esc, KeyModifiers::NONE);
    let (buf_exit, lines_exit) = render_lines(&mut state);
    assert!(
        lines_exit[(h - 1) as usize].contains("[n/p]file"),
        "Esc must restore normal bottom ribbon: {:?}",
        lines_exit[(h - 1) as usize]
    );
    assert_eq!(
        count_bg(&buf_exit, active_bg) + count_bg(&buf_exit, match_bg),
        0,
        "Esc from overlay must clear all highlights"
    );

    // 6. Split (side-by-side) view highlights matches cleanly too.
    state.side_by_side = true;
    state.explicit_side_by_side = Some(true);
    let _ = state.render_to_buffer(200, 36);
    press(&mut state, KeyCode::Char('/'), KeyModifiers::NONE);
    type_str(&mut state, "fn");
    press(&mut state, KeyCode::Enter, KeyModifiers::NONE);
    let buf_split = state.render_to_buffer(200, 36);
    let split_active: usize = (2..35u16)
        .flat_map(|y| (0..200u16).map(move |x| (x, y)))
        .filter(|&(x, y)| buf_split[(x, y)].bg == active_bg)
        .count();
    assert!(
        split_active >= 2,
        "split view must highlight active search matches"
    );
}

/// Specification test: in unified inline mode, search runs separately against
/// the pre-image and post-image (never against the raw concatenation of del +
/// add runs), splitting highlights across opposing-side runs (e.g.
/// `[+fo][-bar]o` matching `"foo"` highlights `"fo"` + `"o"` and leaves
/// `"bar"` unhighlighted, while `"fobar"` produces zero matches).
#[test]
fn test_unified_search_splits_highlights_across_opposing_runs_and_rejects_cross_slot() {
    use diffuse_core::{
        counts::FileCounts,
        merge::RunKind,
        parse::RowKind,
        wire::{OutputFile, OutputHunk, OutputRow, OutputRun, PipelineOutput},
    };
    use diffuse_tui::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    use diffuse_tui::{event::handle_event, view::to_color};

    let row_post_split = OutputRow {
        kind: RowKind::Mod,
        old_line: Some(1),
        new_line: Some(1),
        runs: vec![
            OutputRun {
                kind: RunKind::Add,
                text: "fo".into(),
                color: Default::default(),
                sgr: None,
            },
            OutputRun {
                kind: RunKind::Del,
                text: "bar".into(),
                color: Default::default(),
                sgr: None,
            },
            OutputRun {
                kind: RunKind::Ctx,
                text: "o".into(),
                color: Default::default(),
                sgr: None,
            },
        ],
        mov_side: None,
        wholesale: false,
        group: None,
    };
    let row_pre_split = OutputRow {
        kind: RowKind::Mod,
        old_line: Some(2),
        new_line: Some(2),
        runs: vec![
            OutputRun {
                kind: RunKind::Del,
                text: "fo".into(),
                color: Default::default(),
                sgr: None,
            },
            OutputRun {
                kind: RunKind::Add,
                text: "qux".into(),
                color: Default::default(),
                sgr: None,
            },
            OutputRun {
                kind: RunKind::Ctx,
                text: "o".into(),
                color: Default::default(),
                sgr: None,
            },
        ],
        mov_side: None,
        wholesale: false,
        group: None,
    };
    let file = OutputFile {
        path: PathBuf::from("split_match.rs"),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: diffuse_core::FileStatus::Modified,
        new_line_count: 2,
        old_line_count: 2,
        new_content: vec!["foo".into(), "quxo".into()],
        old_content: vec!["baro".into(), "foo".into()],
        hunks: vec![OutputHunk {
            old_start: 1,
            old_count: 2,
            new_start: 1,
            new_count: 2,
            rows: vec![row_post_split, row_pre_split],
        }],
        raw_hunks: vec![],
        counts: FileCounts {
            mods: 2,
            ..FileCounts::default()
        },
        fences: vec![],
        notes: vec![],
        content_runs: vec![],
        is_binary: false,
        old_bytes: None,
        new_bytes: None,
        raw_source: None,
        load_state: diffuse_core::wire::FileLoadState::Loaded,
    };
    let out = PipelineOutput {
        files: vec![file],
        branch: "main".into(),
        untracked_skipped: vec![],
    };

    let theme = diffuse_tui::render::DiffuseTheme::dark();
    let active_bg = to_color(theme.palette.ui.search_active_bg);
    let match_bg = to_color(theme.palette.ui.search_match_bg);
    let mut state = AppState::new(out, "repo".into(), temp_notes_path(), theme);
    state.side_by_side = false;
    state.explicit_side_by_side = Some(false);

    let (w, h) = (80u16, 16u16);
    let press = |st: &mut AppState, code: KeyCode, mods: KeyModifiers| {
        handle_event(st, Event::Key(KeyEvent::new(code, mods)));
    };
    let type_str = |st: &mut AppState, text: &str| {
        for ch in text.chars() {
            press(st, KeyCode::Char(ch), KeyModifiers::NONE);
        }
    };

    // 1. Cross-slot concatenation "fobar" exists in neither pre- nor post-image
    //    and must yield zero matches.
    press(&mut state, KeyCode::Char('/'), KeyModifiers::NONE);
    type_str(&mut state, "fobar");
    press(&mut state, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(
        state.search.as_ref().unwrap().matches.len(),
        0,
        "cross-slot text 'fobar' must not match"
    );
    press(&mut state, KeyCode::Esc, KeyModifiers::NONE);

    // 2. Searching "foo" must find BOTH the post-image split match on row 1
    //    (`[+fo][-bar]o`) AND the pre-image split match on row 2
    //    (`[-fo][+qux]o`).
    press(&mut state, KeyCode::Char('/'), KeyModifiers::NONE);
    type_str(&mut state, "foo");
    press(&mut state, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(
        state.search.as_ref().unwrap().matches.len(),
        2,
        "must find both post-image and pre-image split matches for 'foo'"
    );

    let buf = state.render_to_buffer(w, h);
    let find_row_with = |needle: &str| -> (u16, u16) {
        (0..h)
            .find_map(|y| {
                let line: String = (0..w).map(|x| buf[(x, y)].symbol()).collect();
                let pos = line.find(needle)?;
                Some((line[..pos].chars().count() as u16, y))
            })
            .unwrap_or_else(|| panic!("expected rendered line containing {needle:?}"))
    };

    // Row 1 (`fobaro` rendered): active match highlights "fo" and final "o",
    // leaving opposing-side "bar" unhighlighted.
    let (x1, y1) = find_row_with("fobaro");
    assert_eq!(buf[(x1, y1)].bg, active_bg, "'f' in [+fo] must be active");
    assert_eq!(
        buf[(x1 + 1, y1)].bg,
        active_bg,
        "'o' in [+fo] must be active"
    );
    for dx in 2..5u16 {
        assert_ne!(
            buf[(x1 + dx, y1)].bg,
            active_bg,
            "opposing [-bar] char at +{dx} must NOT have active highlight"
        );
        assert_ne!(
            buf[(x1 + dx, y1)].bg,
            match_bg,
            "opposing [-bar] char at +{dx} must NOT have match highlight"
        );
    }
    assert_eq!(
        buf[(x1 + 5, y1)].bg,
        active_bg,
        "trailing Ctx 'o' must be active"
    );

    // Row 2 (`foquxo` rendered): inactive pre-image match highlights "fo" and
    // final "o", leaving opposing-side "qux" unhighlighted.
    let (x2, y2) = find_row_with("foquxo");
    assert_eq!(buf[(x2, y2)].bg, match_bg, "'f' in [-fo] must be match");
    assert_eq!(buf[(x2 + 1, y2)].bg, match_bg, "'o' in [-fo] must be match");
    for dx in 2..5u16 {
        assert_ne!(
            buf[(x2 + dx, y2)].bg,
            match_bg,
            "opposing [+qux] char at +{dx} must NOT have match highlight"
        );
    }
    assert_eq!(
        buf[(x2 + 5, y2)].bg,
        match_bg,
        "trailing Ctx 'o' on row 2 must be match"
    );
}

/// Golden-driven specification test for Shift-Up/Down selection rounds and
/// `v` clearing any active selection (whether started via Shift-Up/Down or
/// via `v`).
#[test]
fn test_shift_up_down_selection_and_v_toggle_clear_golden() {
    use diffuse_tui::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    use diffuse_tui::{event::handle_event, view::to_color};

    let Some(out) = load_golden_corpus("diffuse/expanded-diff-badge") else {
        return;
    };
    let theme = diffuse_tui::render::DiffuseTheme::dark();
    let band_bg = to_color(theme.palette[diffuse_render::Cursor::Row].band.bg);
    let mut state = AppState::new(out, "diffuse".into(), temp_notes_path(), theme);
    let (w, h) = (120u16, 30u16);

    let press = |st: &mut AppState, code: KeyCode, mods: KeyModifiers| {
        handle_event(st, Event::Key(KeyEvent::new(code, mods)));
    };
    let count_band_cells = |st: &mut AppState| -> usize {
        let buf = st.render_to_buffer(w, h);
        let mut n = 0;
        for y in 2..(h - 1) {
            for x in 0..w {
                if buf[(x, y)].bg == band_bg {
                    n += 1;
                }
            }
        }
        n
    };

    // Move onto a coordinate diff row inside file 0.
    let _ = state.render_to_buffer(w, h);
    press(&mut state, KeyCode::Down, KeyModifiers::NONE);
    press(&mut state, KeyCode::Down, KeyModifiers::NONE);
    let start_row = state.row_idx;
    assert!(
        state.compute_selection().is_none(),
        "no selection before Shift+Down"
    );

    // 1. Shift+Down starts selection at start_row and extends row-by-row,
    //    locking into confirmed_sel immediately (so releasing Shift ends the
    //    selection round without needing terminal KeyEventKind::Release).
    press(&mut state, KeyCode::Down, KeyModifiers::SHIFT);
    assert_eq!(state.row_idx, start_row + 1);
    assert!(
        state.anchor.is_none(),
        "Shift+Down must end cleanly on Shift release (stored in confirmed_sel)"
    );
    let sel1 = state
        .compute_selection()
        .expect("Shift+Down must establish a selection");
    press(&mut state, KeyCode::Down, KeyModifiers::SHIFT);
    assert_eq!(state.row_idx, start_row + 2);
    let sel2 = state
        .compute_selection()
        .expect("second Shift+Down must extend selection");
    assert_ne!(sel1.end, sel2.end, "selection end must advance");
    assert!(
        count_band_cells(&mut state) > 0,
        "Shift-selected rows must paint with band_bg"
    );

    // 2. Shift+Up shrinks back toward pivot and flips across pivot upward.
    press(&mut state, KeyCode::Up, KeyModifiers::SHIFT);
    assert_eq!(state.row_idx, start_row + 1);
    assert_eq!(
        state.compute_selection().unwrap(),
        sel1,
        "Shift+Up must shrink selection back to sel1"
    );
    press(&mut state, KeyCode::Up, KeyModifiers::SHIFT);
    press(&mut state, KeyCode::Up, KeyModifiers::SHIFT);
    assert_eq!(state.row_idx, start_row - 1);
    let sel_up = state
        .compute_selection()
        .expect("Shift+Up past pivot must select upward");
    assert_eq!(
        sel_up.end, sel1.start,
        "upward flip must keep original pivot as selection end"
    );

    // 3. Releasing Shift and pressing plain Down immediately clears the
    //    Shift-selection while moving the cursor; a subsequent Shift+Down
    //    starts a fresh selection at the new cursor position.
    let before_plain = state.compute_selection().unwrap();
    press(&mut state, KeyCode::Down, KeyModifiers::NONE);
    assert!(
        state.compute_selection().is_none() && state.confirmed_sel.is_none(),
        "plain Down after Shift-selection must immediately clear the selection"
    );
    assert_eq!(
        count_band_cells(&mut state),
        0,
        "plain Down must remove selection band highlight immediately"
    );
    press(&mut state, KeyCode::Down, KeyModifiers::NONE);
    press(&mut state, KeyCode::Down, KeyModifiers::NONE);
    let new_pivot_row = state.row_idx;
    press(&mut state, KeyCode::Down, KeyModifiers::SHIFT);
    assert_eq!(state.row_idx, new_pivot_row + 1);
    let sel_fresh = state.compute_selection().unwrap();
    assert_ne!(
        sel_fresh.start, before_plain.start,
        "Shift+Down after plain movement must start a fresh selection at the new cursor"
    );

    // 3b. Selection-consuming actions (`m` note draft) still target the
    //     Shift-selection; dismissing the draft (`Esc`) keeps the range until
    //     another non-selection key (e.g. `w` word-diff toggle) clears it.
    press(&mut state, KeyCode::Char('m'), KeyModifiers::NONE);
    assert!(
        state.note_draft.is_some(),
        "`m` must open note draft on active Shift-selection"
    );
    assert_eq!(
        state.compute_selection(),
        Some(sel_fresh),
        "`m` must preserve Shift-selection as note target"
    );
    press(&mut state, KeyCode::Esc, KeyModifiers::NONE);
    assert!(state.note_draft.is_none());
    press(&mut state, KeyCode::Char('w'), KeyModifiers::NONE);
    assert!(
        state.compute_selection().is_none() && state.confirmed_sel.is_none(),
        "non-selection key input (`w`) must clear active Shift-selection"
    );
    // Restore word diff and re-establish a Shift-selection for step 4.
    press(&mut state, KeyCode::Char('w'), KeyModifiers::NONE);
    press(&mut state, KeyCode::Down, KeyModifiers::SHIFT);
    assert!(state.compute_selection().is_some());

    // 4. Pressing `v` while a Shift-selection is active clears the selection.
    press(&mut state, KeyCode::Char('v'), KeyModifiers::NONE);
    assert!(
        state.anchor.is_none() && state.confirmed_sel.is_none(),
        "`v` while selecting must clear Shift-selection"
    );
    assert_eq!(
        count_band_cells(&mut state),
        0,
        "clearing selection with `v` must remove band highlight"
    );

    // 5. Pressing `v` starts a visual anchor selection; moving Down extends it;
    //    pressing `v` again clears the selection (instead of locking it).
    press(&mut state, KeyCode::Char('v'), KeyModifiers::NONE);
    assert!(
        state.anchor.is_some(),
        "`v` with no selection starts anchor"
    );
    press(&mut state, KeyCode::Down, KeyModifiers::NONE);
    assert!(
        state.compute_selection().is_some(),
        "moving Down with `v` anchor active selects range"
    );
    press(&mut state, KeyCode::Char('v'), KeyModifiers::NONE);
    assert!(
        state.anchor.is_none() && state.confirmed_sel.is_none(),
        "second `v` while selecting must clear the selection"
    );

    // 6. Clamping at file boundaries: Shift+Down at the last row of file 0 must
    //    not bleed into file 1.
    let file0_last = state.last_row_of_file(0);
    state.row_idx = file0_last;
    state.vis_line = 0;
    press(&mut state, KeyCode::Down, KeyModifiers::SHIFT);
    assert_eq!(
        state.current_file_idx(),
        0,
        "Shift+Down at end of file 0 must stay inside file 0"
    );
}

/// Golden-driven specification test: find-all must discover matches inside
/// collapsed, memory-released (`!is_file_loaded`) files via background raw-diff
/// scanning, avoid eagerly expanding/rendering unloaded files during live
/// prompt typing, and lazily load + jump to the exact highlighted row on
/// `Enter` or `n`/`p`.
#[test]
fn test_search_finds_and_loads_unloaded_collapsed_files_golden() {
    use diffuse_tui::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    use diffuse_tui::{event::handle_event, view::to_color};

    let Some(out) = load_golden_corpus("diffuse/expanded-diff-badge") else {
        return;
    };
    let theme = diffuse_tui::render::DiffuseTheme::dark();
    let active_bg = to_color(theme.palette.ui.search_active_bg);
    let mut state = AppState::new(out, "diffuse".into(), temp_notes_path(), theme);
    let (w, h) = (120u16, 30u16);

    // Pick the last file that has diff rows and find a token (>= 6 ASCII
    // identifier chars) that occurs in that file's diff rows.
    let target_fi = (1..state.base_output.files.len())
        .rev()
        .find(|&fi| !state.base_output.files[fi].hunks.is_empty())
        .expect("expanded-diff-badge must have >= 2 files with hunks");
    let file0_text: String = state.base_output.files[0]
        .hunks
        .iter()
        .flat_map(|hk| hk.rows.iter())
        .map(|r| r.text())
        .collect::<Vec<_>>()
        .join("\n")
        .to_ascii_lowercase();
    let needle = state.base_output.files[target_fi]
        .hunks
        .iter()
        .flat_map(|hk| hk.rows.iter())
        .find_map(|r| {
            r.text()
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .find(|tok| tok.len() >= 6 && !file0_text.contains(&tok.to_ascii_lowercase()))
                .map(ToString::to_string)
        })
        .expect("target file must contain a token not present in file 0");

    // Collapse target_fi via toggle_file_collapse so its rendered memory is
    // actually released (`!is_file_loaded`), matching real TUI collapse.
    state.toggle_file_collapse(target_fi);
    assert!(state.collapsed_files.contains(&target_fi));
    assert!(
        !state.is_file_loaded(target_fi),
        "collapsed file must have released rendered memory"
    );

    let press = |st: &mut AppState, code: KeyCode, mods: KeyModifiers| {
        handle_event(st, Event::Key(KeyEvent::new(code, mods)));
    };

    // Type `/` + needle.
    press(&mut state, KeyCode::Char('/'), KeyModifiers::NONE);
    for ch in needle.chars() {
        press(&mut state, KeyCode::Char(ch), KeyModifiers::NONE);
    }

    let match_count = state.search.as_ref().map_or(0, |s| {
        s.matches.iter().filter(|m| m.file_idx == target_fi).count()
    });
    assert!(
        match_count > 0,
        "find-all must discover matches for `{needle}` inside unloaded collapsed file {target_fi}"
    );
    assert!(
        !state.is_file_loaded(target_fi),
        "live prompt typing must not eagerly render unloaded file {target_fi}"
    );

    // Confirm with Enter: must expand, load on demand, jump to matched row, and
    // highlight active match cells on screen.
    press(&mut state, KeyCode::Enter, KeyModifiers::NONE);
    assert!(
        !state.collapsed_files.contains(&target_fi),
        "confirming match in collapsed file must expand it"
    );
    assert!(
        state.is_file_loaded(target_fi),
        "confirming match in unloaded file must load it"
    );
    assert_eq!(
        state.current_file_idx(),
        target_fi,
        "cursor must jump into the expanded target file"
    );
    let cur_row = state.current_flat_row().and_then(|fr| state.row_of(fr));
    assert!(
        cur_row.is_some_and(|r| r
            .text()
            .to_ascii_lowercase()
            .contains(&needle.to_ascii_lowercase())),
        "cursor must land on a diff row containing `{needle}`"
    );
    let buf = state.render_to_buffer(w, h);
    let mut active_cells = 0usize;
    for y in 2..(h - 1) {
        for x in 0..w {
            if buf[(x, y)].bg == active_bg {
                active_cells += 1;
            }
        }
    }
    assert!(
        active_cells >= needle.len(),
        "loaded target match must render with active search highlight ({active_cells} cells)"
    );

    // Re-collapse target_fi while search overlay is active, then press `n` to
    // step back into it: must re-expand, re-load, and re-highlight cleanly.
    state.toggle_file_collapse(target_fi);
    assert!(state.collapsed_files.contains(&target_fi));
    assert!(!state.is_file_loaded(target_fi));
    press(&mut state, KeyCode::Char('n'), KeyModifiers::NONE);
    assert!(!state.collapsed_files.contains(&target_fi));
    assert!(state.is_file_loaded(target_fi));
    assert_eq!(state.current_file_idx(), target_fi);

    // Also verify the async background-scan + deferred-load path
    // (`enable_async_on_demand`) against the same golden corpus.
    let mut async_state = AppState::new(
        load_golden_corpus("diffuse/expanded-diff-badge").unwrap(),
        "diffuse".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    );
    async_state.enable_async_on_demand();
    async_state.toggle_file_collapse(target_fi);
    assert!(!async_state.is_file_loaded(target_fi));

    press(&mut async_state, KeyCode::Char('/'), KeyModifiers::NONE);
    for ch in needle.chars() {
        press(&mut async_state, KeyCode::Char(ch), KeyModifiers::NONE);
    }
    assert!(
        async_state.has_pending_search_work() && !async_state.is_search_scanning(),
        "typing in async prompt must debounce evaluation instead of spawning on every keystroke"
    );
    // Fire typing debounce deterministically, then wait for background scan.
    let _ = async_state
        .poll_search_at(std::time::Instant::now() + diffuse_tui::app::SEARCH_INPUT_DEBOUNCE);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while async_state.is_search_scanning() {
        async_state.poll_search_scan();
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    async_state.poll_search_scan();
    assert!(
        async_state.search.as_ref().is_some_and(
            |s| !s.show_scanning() && s.matches.iter().any(|m| m.file_idx == target_fi)
        ),
        "async background scan must find matches inside unloaded golden file without leaving scanning… set"
    );
    assert!(
        !async_state.is_file_loaded(target_fi),
        "async prompt live scan must not eagerly render unloaded file"
    );

    press(&mut async_state, KeyCode::Enter, KeyModifiers::NONE);
    let load_deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while !async_state.is_file_loaded(target_fi) {
        async_state.poll_on_demand();
        assert!(std::time::Instant::now() < load_deadline);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(async_state.current_file_idx(), target_fi);
    let buf2 = async_state.render_to_buffer(w, h);
    let mut active_cells2 = 0usize;
    for y in 2..(h - 1) {
        for x in 0..w {
            if buf2[(x, y)].bg == active_bg {
                active_cells2 += 1;
            }
        }
    }
    assert!(
        active_cells2 >= needle.len(),
        "async deferred jump must paint active search highlight once file finishes loading"
    );
}

#[test]
fn test_empty_diff_suppresses_view_mode_badges_on_wide_terminal() {
    use diffuse_tui::command::TuiCommand;

    let empty = PipelineOutput {
        files: Vec::new(),
        branch: "main".into(),
        untracked_skipped: Vec::new(),
    };
    let mut state = AppState::new(
        empty,
        "repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    );

    let row1 = |s: &mut AppState| -> String {
        let buf = s.render_to_buffer(200, 24);
        (0..buf.area.width)
            .map(|x| buf[(x, 1)].symbol())
            .collect::<String>()
    };
    let assert_suppressed = |label: &str, row: &str| {
        assert!(
            row.contains("No diff to display."),
            "{label}: expected 'No diff to display.' on row 1, got: {row:?}"
        );
        for badge in [
            "side by side diff",
            "unified diff",
            "raw diff",
            "left projection",
            "right projection",
            "expanded",
        ] {
            assert!(
                !row.contains(badge),
                "{label}: expected '{badge}' to be suppressed on empty diff, got: {row:?}"
            );
        }
    };

    // Initial wide-terminal state before toggling.
    assert_suppressed("initial", &row1(&mut state));

    // Toggle through all view modes and expanded diff.
    for (label, cmd) in [
        ("toggle side by side", TuiCommand::ToggleSideBySide),
        ("toggle expand all mods", TuiCommand::ToggleExpandAllMods),
        ("toggle project left", TuiCommand::ToggleProjectionLeft),
        ("toggle project right", TuiCommand::ToggleProjectionRight),
        ("toggle raw diff", TuiCommand::ToggleRawDiff),
    ] {
        state.execute(cmd);
        assert_suppressed(label, &row1(&mut state));
    }
}

#[test]
fn test_click_move_gutter_symbol_jumps_to_opposing_line_golden() {
    use diffuse_tui::{
        command::TuiCommand,
        core::{parse::RowKind, wire::MovSide},
    };

    let Some(out) = load_golden_corpus("diffuse/scrollbar-grab-drag") else {
        return;
    };

    let find_approx = |buf: &ratatui::buffer::Buffer, y: u16, x_start: u16| -> Option<u16> {
        (x_start..buf.area.width).find(|&x| buf[(x, y)].symbol() == "≈")
    };
    let screen_y_of = |s: &mut AppState, flat_idx: usize, w: u16, h: u16| -> (u16, u16) {
        s.jump_to_row_centered(flat_idx);
        let buf = s.render_to_buffer(w, h);
        let (starts, counts, _, _) = s.visual_geometry(s.last_content_width);
        let y_lo = s.last_viewport_start + starts[flat_idx].saturating_sub(s.scroll);
        let y_hi = (s.last_viewport_start
            + (starts[flat_idx] + counts[flat_idx]).saturating_sub(s.scroll))
        .min(s.last_viewport_start + s.viewport_height);
        let y = (y_lo..y_hi)
            .find(|&row| find_approx(&buf, row as u16, s.last_diff_x as u16).is_some())
            .unwrap_or(y_lo);
        (s.last_diff_x as u16, y as u16)
    };

    let mut state = AppState::new(
        out.clone(),
        "diffuse".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    );
    state.is_streaming = false;

    let src_idx = (0..state.flat.len())
        .find(|&i| {
            state.flat[i].is_diff_row()
                && state
                    .row_of(&state.flat[i])
                    .is_some_and(|r| r.kind == RowKind::Mov && r.mov_side == Some(MovSide::Src))
                && state.opposing_move_row_idx(i).is_some()
        })
        .expect("scrollbar-grab-drag must contain a MovSrc row with an opposing MovTgt");
    let tgt_idx = state
        .opposing_move_row_idx(src_idx)
        .expect("opposing MovTgt");

    // 1. Unified mode (120x30) and with file browser visible (160x30).
    for (w, h, force_fb, label) in [(120u16, 30u16, false, "unified"), (160, 30, true, "fb")] {
        if state.is_side_by_side() {
            state.toggle_side_by_side();
        }
        state.show_file_browser = Some(force_fb);

        let (diff_x, src_y) = screen_y_of(&mut state, src_idx, w, h);
        let buf = state.render_to_buffer(w, h);
        let approx_x = find_approx(&buf, src_y, diff_x)
            .unwrap_or_else(|| panic!("[{label}] must find `≈` on MovSrc row y={src_y}"));

        // Move cursor away first, then click `≈` -> jumps to tgt_idx.
        state.row_idx = 0;
        state.execute(TuiCommand::MouseClick {
            row: src_y as usize,
            col: approx_x as usize,
            shift: false,
            ctrl: false,
        });
        assert_eq!(
            state.row_idx, tgt_idx,
            "[{label}] clicking `≈` on MovSrc must jump to MovTgt"
        );

        // Clicking the `+` half (`x + 1`) on MovTgt jumps back to src_idx.
        let (diff_x_t, tgt_y) = screen_y_of(&mut state, tgt_idx, w, h);
        let buf_t = state.render_to_buffer(w, h);
        let approx_x_t = find_approx(&buf_t, tgt_y, diff_x_t)
            .unwrap_or_else(|| panic!("[{label}] must find `≈` on MovTgt row y={tgt_y}"));
        state.row_idx = 0;
        state.execute(TuiCommand::MouseClick {
            row: tgt_y as usize,
            col: (approx_x_t + 1) as usize,
            shift: false,
            ctrl: false,
        });
        assert_eq!(
            state.row_idx, src_idx,
            "[{label}] clicking `+` half of `≈+` on MovTgt must jump back to MovSrc"
        );

        // Adjacent columns (line number `x - 1` and code `x + 2`) must select
        // `src_idx` instead of jumping.
        for (col_off, desc) in [(-1isize, "line number"), (2isize, "code")] {
            let (dx, sy) = screen_y_of(&mut state, src_idx, w, h);
            let b = state.render_to_buffer(w, h);
            let ax = find_approx(&b, sy, dx).unwrap();
            let click_x = (ax as isize + col_off) as usize;
            state.row_idx = 0;
            state.execute(TuiCommand::MouseClick {
                row: sy as usize,
                col: click_x,
                shift: false,
                ctrl: false,
            });
            assert_eq!(
                state.row_idx, src_idx,
                "[{label}] clicking {desc} adjacent to `≈` must select row, not jump"
            );
        }

        // Shift-click on `≈` must NOT jump.
        let (dx, sy) = screen_y_of(&mut state, src_idx, w, h);
        let b = state.render_to_buffer(w, h);
        let ax = find_approx(&b, sy, dx).unwrap();
        state.row_idx = 0;
        state.execute(TuiCommand::MouseClick {
            row: sy as usize,
            col: ax as usize,
            shift: true,
            ctrl: false,
        });
        assert_ne!(
            state.row_idx, tgt_idx,
            "[{label}] shift-click on `≈` must not jump"
        );
    }

    // 2. Side-by-side mode (200x30).
    let (w, h) = (200u16, 30u16);
    state.show_file_browser = Some(false);
    if !state.is_side_by_side() {
        state.toggle_side_by_side();
    }

    let (dx, src_y) = screen_y_of(&mut state, src_idx, w, h);
    let buf = state.render_to_buffer(w, h);
    let approx_x = find_approx(&buf, src_y, dx).expect("[split] must find `≈` on MovSrc left pane");
    state.row_idx = 0;
    state.execute(TuiCommand::MouseClick {
        row: src_y as usize,
        col: approx_x as usize,
        shift: false,
        ctrl: false,
    });
    assert_eq!(
        state.row_idx, tgt_idx,
        "[split] clicking `≈` on MovSrc left pane must jump to MovTgt"
    );

    // Clicking the blank opposing (right) pane gutter column on MovSrc must NOT jump.
    let (dx, src_y) = screen_y_of(&mut state, src_idx, w, h);
    let (left_w, _) = diffuse_render::split_pane_widths(state.last_content_width);
    let right_pref_w = 1 + diffuse_render::gutter_width(state.new_line_num.width);
    let blank_gutter_col = dx as usize + left_w + 1 + right_pref_w - 2;
    state.row_idx = 0;
    state.execute(TuiCommand::MouseClick {
        row: src_y as usize,
        col: blank_gutter_col,
        shift: false,
        ctrl: false,
    });
    assert_eq!(
        state.row_idx, src_idx,
        "[split] clicking blank right-pane gutter on MovSrc must select row, not jump"
    );

    // Clicking `≈` on MovTgt right pane jumps back to MovSrc.
    let (dx_t, tgt_y) = screen_y_of(&mut state, tgt_idx, w, h);
    let buf_t = state.render_to_buffer(w, h);
    let approx_x_t =
        find_approx(&buf_t, tgt_y, dx_t).expect("[split] must find `≈` on MovTgt right pane");
    state.row_idx = 0;
    state.execute(TuiCommand::MouseClick {
        row: tgt_y as usize,
        col: approx_x_t as usize,
        shift: false,
        ctrl: false,
    });
    assert_eq!(
        state.row_idx, src_idx,
        "[split] clicking `≈` on MovTgt right pane must jump back to MovSrc"
    );
}

#[test]
fn test_mod_row_gutter_tilde_glyphs_in_expanded_and_split_modes_golden() {
    use diffuse_render::theme::{Cursor, DiffKind, DiffuseTheme};
    use diffuse_tui::{command::TuiCommand, core::parse::RowKind};

    let Some(out) = load_golden_corpus("diffuse/expanded-diff-badge") else {
        return;
    };
    let theme = DiffuseTheme::dark();
    let mod_icon_fg =
        diffuse_tui::view::to_color(theme.palette[Cursor::Rest][DiffKind::Mod].gutter.icon.color);
    let del_icon_fg =
        diffuse_tui::view::to_color(theme.palette[Cursor::Rest][DiffKind::Del].gutter.icon.color);
    let add_icon_fg =
        diffuse_tui::view::to_color(theme.palette[Cursor::Rest][DiffKind::Add].gutter.icon.color);

    let mut state = AppState::new(out, "diffuse".into(), temp_notes_path(), theme);
    state.is_streaming = false;
    state.show_file_browser = Some(false);
    if state.is_side_by_side() {
        state.toggle_side_by_side();
    }

    let mod_idx = (0..state.flat.len())
        .find(|&i| {
            state.flat[i].is_diff_row()
                && state
                    .row_of(&state.flat[i])
                    .is_some_and(|r| r.kind == RowKind::Mod)
        })
        .expect("expanded-diff-badge must contain a Mod row");
    let pure_del_idx = (0..state.flat.len())
        .find(|&i| {
            state.flat[i].is_diff_row()
                && state
                    .row_of(&state.flat[i])
                    .is_some_and(|r| r.kind == RowKind::Del)
        })
        .expect("expanded-diff-badge must contain a pure Del row");

    let row_y = |s: &mut AppState, idx: usize, w: u16, h: u16| -> (ratatui::buffer::Buffer, u16) {
        s.jump_to_row_centered(idx);
        let buf = s.render_to_buffer(w, h);
        let (starts, counts, _, _) = s.visual_geometry(s.last_content_width);
        let y_lo = s.last_viewport_start + starts[idx].saturating_sub(s.scroll);
        let y_hi = (s.last_viewport_start + (starts[idx] + counts[idx]).saturating_sub(s.scroll))
            .min(s.last_viewport_start + s.viewport_height);
        (buf, (y_lo..y_hi).find(|_| true).unwrap() as u16)
    };
    let find_pair = |buf: &ratatui::buffer::Buffer, y_lo: u16, y_hi: u16, a: &str, b: &str| {
        for y in y_lo..y_hi {
            for x in 0..buf.area.width.saturating_sub(1) {
                if buf[(x, y)].symbol() == a && buf[(x + 1, y)].symbol() == b {
                    return Some((x, y));
                }
            }
        }
        None
    };

    // 1. Collapsed unified: Mod keeps ` ~`.
    let (buf_c, _) = row_y(&mut state, mod_idx, 120, 30);
    let (starts_c, counts_c, _, _) = state.visual_geometry(state.last_content_width);
    let yc_lo = (state.last_viewport_start + starts_c[mod_idx].saturating_sub(state.scroll)) as u16;
    let yc_hi = (state.last_viewport_start
        + (starts_c[mod_idx] + counts_c[mod_idx]).saturating_sub(state.scroll))
    .min(state.last_viewport_start + state.viewport_height) as u16;
    assert!(
        find_pair(&buf_c, yc_lo, yc_hi, " ", "~").is_some(),
        "collapsed Mod row must keep ' ~'"
    );

    // 2. Expanded unified: Mod renders `~-` and `~+` with orange `~`.
    state.execute(TuiCommand::ToggleExpandAllMods);
    let (buf_e, _) = row_y(&mut state, mod_idx, 120, 30);
    let (starts_e, counts_e, _, _) = state.visual_geometry(state.last_content_width);
    let ye_lo = (state.last_viewport_start + starts_e[mod_idx].saturating_sub(state.scroll)) as u16;
    let ye_hi = (state.last_viewport_start
        + (starts_e[mod_idx] + counts_e[mod_idx]).saturating_sub(state.scroll))
    .min(state.last_viewport_start + state.viewport_height) as u16;
    let (xd, yd) =
        find_pair(&buf_e, ye_lo, ye_hi, "~", "-").expect("expanded Mod del must render `~-`");
    assert_eq!(buf_e[(xd, yd)].fg, mod_icon_fg, "expanded `~` fg");
    assert_eq!(buf_e[(xd + 1, yd)].fg, del_icon_fg, "expanded `-` fg");
    let (xa, ya) = (0..state.flat.len())
        .filter(|&i| i > mod_idx && i < mod_idx + 10)
        .find_map(|i| {
            let (b, _) = row_y(&mut state, i, 120, 30);
            let (ss, cs, _, _) = state.visual_geometry(state.last_content_width);
            let lo = (state.last_viewport_start + ss[i].saturating_sub(state.scroll)) as u16;
            let hi = (state.last_viewport_start + (ss[i] + cs[i]).saturating_sub(state.scroll))
                .min(state.last_viewport_start + state.viewport_height) as u16;
            find_pair(&b, lo, hi, "~", "+").map(|(x, y)| (b[(x, y)].fg, b[(x + 1, y)].fg))
        })
        .expect("expanded Mod add must render `~+`");
    assert_eq!(xa, mod_icon_fg, "expanded add `~` fg");
    assert_eq!(ya, add_icon_fg, "expanded add `+` fg");

    // Pure Del still renders ` -` (no `~`).
    let (buf_d, _) = row_y(&mut state, pure_del_idx, 120, 30);
    let (starts_d, counts_d, _, _) = state.visual_geometry(state.last_content_width);
    let yd_lo =
        (state.last_viewport_start + starts_d[pure_del_idx].saturating_sub(state.scroll)) as u16;
    let yd_hi = (state.last_viewport_start
        + (starts_d[pure_del_idx] + counts_d[pure_del_idx]).saturating_sub(state.scroll))
    .min(state.last_viewport_start + state.viewport_height) as u16;
    assert!(
        find_pair(&buf_d, yd_lo, yd_hi, "~", "-").is_none(),
        "pure Del must not render `~-`"
    );

    // 3. Side-by-side: Mod renders `~-` on left and `~+` on right.
    state.toggle_side_by_side();
    let (buf_s, _) = row_y(&mut state, mod_idx, 200, 30);
    let (starts_s, counts_s, _, _) = state.visual_geometry(state.last_content_width);
    let ys_lo = (state.last_viewport_start + starts_s[mod_idx].saturating_sub(state.scroll)) as u16;
    let ys_hi = (state.last_viewport_start
        + (starts_s[mod_idx] + counts_s[mod_idx]).saturating_sub(state.scroll))
    .min(state.last_viewport_start + state.viewport_height) as u16;
    let (sld, sly) =
        find_pair(&buf_s, ys_lo, ys_hi, "~", "-").expect("split Mod left must render `~-`");
    assert_eq!(buf_s[(sld, sly)].fg, mod_icon_fg, "split left `~` fg");
    assert_eq!(buf_s[(sld + 1, sly)].fg, del_icon_fg, "split left `-` fg");
    let (srd, sry) =
        find_pair(&buf_s, ys_lo, ys_hi, "~", "+").expect("split Mod right must render `~+`");
    assert_eq!(buf_s[(srd, sry)].fg, mod_icon_fg, "split right `~` fg");
    assert_eq!(buf_s[(srd + 1, sry)].fg, add_icon_fg, "split right `+` fg");
}

#[test]
fn test_expanded_unified_badge_and_projection_suppression_golden() {
    use diffuse_tui::{
        command::TuiCommand,
        core::{DEFAULT_CONTEXT_LINES, parse::RowKind},
        event::KeyCode,
        palette::{COMMAND_CATALOG, CommandPaletteState},
        render::{GutterSide, render_pipeline_output_projected, strip_ansi},
        types::ViewMode,
    };

    let Some(out) = load_golden_corpus("diffuse/expanded-diff-badge") else {
        return;
    };

    let status_row = |s: &mut AppState| -> String {
        let buf = s.render_to_buffer(140, 30);
        (0..buf.area.width)
            .map(|x| buf[(x, 1)].symbol())
            .collect::<String>()
    };
    let palette_labels = |s: &AppState| -> Vec<&'static str> {
        let palette = CommandPaletteState::new(s);
        palette
            .sections()
            .into_iter()
            .flat_map(|(_, items)| items.iter().map(|it| COMMAND_CATALOG[it.entry_idx].label))
            .collect()
    };

    let mut state = AppState::new(
        out.clone(),
        "repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    )
    .with_side_by_side(false);

    // 1. Default unified mode: "unified diff", not expanded.
    let row = status_row(&mut state);
    assert!(
        row.contains("unified diff"),
        "expected unified diff: {row:?}"
    );
    assert!(!row.contains("expanded"), "must not show expanded: {row:?}");

    // 2. Toggle expand all mods: single combined badge "expanded unified diff".
    state.execute(TuiCommand::ToggleExpandAllMods);
    assert!(state.flat.iter().any(|r| r.is_expanded_mod()));
    let row = status_row(&mut state);
    assert!(
        row.contains("expanded unified diff"),
        "expected 'expanded unified diff', got: {row:?}"
    );
    assert!(
        !row.contains("unified diff · expanded"),
        "must not emit split badges, got: {row:?}"
    );

    // 3. Left projection suppresses expansion while preserving expand_mods state.
    state.execute(TuiCommand::ToggleProjectionLeft);
    assert_eq!(state.view_mode(), ViewMode::ProjectLeft);
    assert_eq!(state.expand_mods, Some(true));
    assert!(!state.expanded_mods.is_empty());
    assert!(
        !state.flat.iter().any(|r| r.is_expanded_mod()),
        "left projection must not emit expanded mod rows"
    );
    let row = status_row(&mut state);
    assert!(
        row.contains("left projection"),
        "expected 'left projection', got: {row:?}"
    );
    assert!(
        !row.contains("expanded"),
        "left projection must not show 'expanded', got: {row:?}"
    );

    // Key 'e', ToggleExpandAllMods, and per-row Enter toggle on a Mod row are
    // suppressed in projection mode, and both palette entries are hidden.
    let mod_flat_idx = state
        .flat
        .iter()
        .position(|fr| fr.is_diff_row() && state.row_of(fr).is_some_and(|r| r.kind == RowKind::Mod))
        .expect("expanded-diff-badge left projection must contain a Mod row");
    state.row_idx = mod_flat_idx;
    let labels_left = palette_labels(&state);
    assert!(!labels_left.contains(&"Toggle expand all mods"));
    assert!(!labels_left.contains(&"Toggle mod line expand"));

    state.send_key(KeyCode::Char('e'));
    state.execute(TuiCommand::ToggleExpandAllMods);
    state.execute(TuiCommand::ToggleCollapseFile(None));
    assert_eq!(state.expand_mods, Some(true));
    assert!(!state.flat.iter().any(|r| r.is_expanded_mod()));

    // 4. Right projection also suppresses expansion and hides "expanded".
    state.execute(TuiCommand::ToggleProjectionRight);
    assert_eq!(state.view_mode(), ViewMode::ProjectRight);
    assert!(!state.flat.iter().any(|r| r.is_expanded_mod()));
    let row = status_row(&mut state);
    assert!(
        row.contains("right projection"),
        "expected 'right projection', got: {row:?}"
    );
    assert!(
        !row.contains("expanded"),
        "right projection must not show 'expanded', got: {row:?}"
    );

    // 5. Returning to unified restores expanded mod rows and combined badge.
    state.execute(TuiCommand::ToggleProjectionRight);
    assert_eq!(state.view_mode(), ViewMode::Unified);
    assert!(state.flat.iter().any(|r| r.is_expanded_mod()));
    let row = status_row(&mut state);
    assert!(
        row.contains("expanded unified diff"),
        "expected 'expanded unified diff' after exiting projection, got: {row:?}"
    );

    // 6. Pager projected renders ignore expand_mods = Some(true).
    let theme = diffuse_tui::render::DiffuseTheme::dark();
    for (label, projected, side) in [
        (
            "left",
            out.project_left(DEFAULT_CONTEXT_LINES),
            GutterSide::Left,
        ),
        (
            "right",
            out.project_right(DEFAULT_CONTEXT_LINES),
            GutterSide::Right,
        ),
    ] {
        let with_none =
            render_pipeline_output_projected(&projected, &theme, true, 120, None, None, side);
        let with_true =
            render_pipeline_output_projected(&projected, &theme, true, 120, Some(true), None, side);
        assert_eq!(
            with_true, with_none,
            "projected {label} pager render must ignore expand_mods = Some(true)"
        );
        let plain = strip_ansi(&with_true);
        assert!(
            !plain.contains("~-") && !plain.contains("~+"),
            "projected {label} pager render must not emit expanded mod glyphs"
        );
    }
}

#[test]
fn test_file_finder_uppercase_f_alias_golden() {
    use diffuse_tui::{
        event::{KeyCode, KeyModifiers},
        palette::COMMAND_CATALOG,
    };

    let Some(out) = load_golden_corpus("diffuse/expanded-diff-badge") else {
        return;
    };

    let mut state = AppState::new(
        out,
        "repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    );

    let buffer_text = |s: &mut AppState| -> String {
        let buf = s.render_to_buffer(120, 36);
        (0..buf.area.height)
            .map(|y| {
                (0..buf.area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    // 1. Shift+F opens the fuzzy file finder modal.
    state.send_key_with_modifiers(KeyCode::Char('F'), KeyModifiers::SHIFT);
    assert!(
        state.file_finder.is_some(),
        "Shift+F must open the fuzzy file finder"
    );
    let _ = buffer_text(&mut state);
    state.send_key(KeyCode::Esc);
    assert!(state.file_finder.is_none());

    // 2. Plain 'F' (KeyModifiers::NONE) also opens the fuzzy file finder.
    state.send_key(KeyCode::Char('F'));
    assert!(
        state.file_finder.is_some(),
        "plain 'F' must open the fuzzy file finder"
    );
    state.send_key(KeyCode::Esc);
    assert!(state.file_finder.is_none());

    // 3. '@' continues to open the fuzzy file finder.
    state.send_key(KeyCode::Char('@'));
    assert!(
        state.file_finder.is_some(),
        "'@' must continue to open the fuzzy file finder"
    );
    state.send_key(KeyCode::Esc);
    assert!(state.file_finder.is_none());

    // 4. Command catalog metadata and rendered help modal advertise "@ · F".
    let entry = COMMAND_CATALOG
        .iter()
        .find(|e| e.label == "Find file in diff")
        .expect("Find file in diff catalog entry must exist");
    assert_eq!(entry.shortcut, "@ · F");
    assert_eq!(entry.help, Some(("@ · F", "find file in diff")));

    state.send_key(KeyCode::Char('h'));
    let help = buffer_text(&mut state);
    assert!(
        help.contains("@ · F"),
        "help modal must display '@ · F' alias:\n{help}"
    );
}

#[test]
fn test_file_finder_modal_larger_geometry_on_semi_small_display_golden() {
    use diffuse_tui::command::TuiCommand;

    let Some(out) = load_golden_corpus("diffuse/expanded-diff-badge") else {
        return;
    };

    let mut state = AppState::new(
        out,
        "repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    );
    state.execute(TuiCommand::OpenFileFinder);

    // 80×24: 72×22 centered at (4, 1) -> outer corners (4,1), (75,1), (4,22), (75,22)
    let buf_80 = state.render_to_buffer(80, 24);
    assert_eq!(buf_80[(4, 1)].symbol(), "╭", "80x24 top-left corner");
    assert_eq!(buf_80[(75, 1)].symbol(), "╮", "80x24 top-right corner");
    assert_eq!(buf_80[(4, 22)].symbol(), "╰", "80x24 bottom-left corner");
    assert_eq!(buf_80[(75, 22)].symbol(), "╯", "80x24 bottom-right corner");

    // 100×30: 75×22 centered at (12, 4) -> outer corners (12,4), (86,4), (12,25), (86,25)
    let buf_100 = state.render_to_buffer(100, 30);
    assert_eq!(buf_100[(12, 4)].symbol(), "╭", "100x30 top-left corner");
    assert_eq!(buf_100[(86, 4)].symbol(), "╮", "100x30 top-right corner");
    assert_eq!(buf_100[(12, 25)].symbol(), "╰", "100x30 bottom-left corner");
    assert_eq!(
        buf_100[(86, 25)].symbol(),
        "╯",
        "100x30 bottom-right corner"
    );
}

#[test]
fn test_modal_blocks_hover_and_closes_on_outside_click_golden() {
    use diffuse_tui::{
        app::SearchDirection,
        command::TuiCommand,
        event::{Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind, handle_event},
        view::{finder_modal_area, help_modal_area},
    };
    use ratatui::layout::Rect;

    let Some(out) = load_golden_corpus("diffuse/expanded-diff-badge") else {
        return;
    };

    let mouse_ev = |kind: MouseEventKind, col: u16, row: u16| {
        Event::Mouse(MouseEvent {
            kind,
            column: col,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };

    let mut state = AppState::new(
        out,
        "repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    )
    .with_side_by_side(false);

    let area = Rect::new(0, 0, 100, 30);
    let _ = state.render_to_buffer(area.width, area.height);
    let vp_top = state.last_viewport_start as u16;
    let diff_col = (state.last_diff_x + 10) as u16;
    let diff_row = vp_top + 2;

    // 1. Hovering a diff row normally sets hover and paints hover background.
    handle_event(
        &mut state,
        mouse_ev(MouseEventKind::Moved, diff_col, diff_row),
    );
    assert!(
        state.hover.is_some(),
        "hover should activate in normal mode"
    );
    let hover_buf = state.render_to_buffer(area.width, area.height);
    let normal_row_bg = hover_buf[(diff_col, diff_row)].bg;
    let base_bg = diffuse_tui::view::to_color(state.theme.palette.ui.bg_base);
    assert_ne!(
        normal_row_bg, base_bg,
        "hovered row should have a non-base background"
    );

    // 2. Stray mouse-up with no active drag leaves state unchanged.
    handle_event(
        &mut state,
        mouse_ev(MouseEventKind::Up(MouseButton::Left), diff_col, diff_row),
    );
    handle_event(
        &mut state,
        mouse_ev(MouseEventKind::Up(MouseButton::Right), diff_col, diff_row),
    );
    assert!(state.confirmed_sel.is_none());

    let saved_row = state.row_idx;
    let saved_scroll = state.scroll;
    let saved_sel = state.confirmed_sel;

    struct ModalSpec {
        name: &'static str,
        open_cmd: TuiCommand,
        close_btn: MouseButton,
        modal_rect: Rect,
        inside: (u16, u16),
        outside: (u16, u16),
    }

    let modal_specs = vec![
        ModalSpec {
            name: "file_finder",
            open_cmd: TuiCommand::OpenFileFinder,
            close_btn: MouseButton::Left,
            modal_rect: finder_modal_area(area),
            inside: (50, 18),
            outside: (2, 20),
        },
        ModalSpec {
            name: "help",
            open_cmd: TuiCommand::ToggleHelp,
            close_btn: MouseButton::Right,
            modal_rect: help_modal_area(area),
            inside: (50, 15),
            outside: (2, 20),
        },
        ModalSpec {
            name: "command_palette",
            open_cmd: TuiCommand::OpenCommandPalette,
            close_btn: MouseButton::Middle,
            modal_rect: diffuse_tui::view::standard_modal_area(area),
            inside: (50, 6),
            outside: (2, 20),
        },
        ModalSpec {
            name: "note_draft",
            open_cmd: TuiCommand::StartNoteDraft,
            close_btn: MouseButton::Left,
            modal_rect: Rect::new(2, 11, 88, 7),
            inside: (10, 14),
            outside: (95, 25),
        },
        ModalSpec {
            name: "search_prompt",
            open_cmd: TuiCommand::StartSearch(SearchDirection::Forward),
            close_btn: MouseButton::Left,
            modal_rect: Rect::new(0, 1, area.width, 1),
            inside: (5, 1),
            outside: (50, 20),
        },
    ];

    for ModalSpec {
        name,
        open_cmd,
        close_btn,
        modal_rect,
        inside,
        outside,
    } in modal_specs
    {
        // Seed hover right before opening.
        handle_event(
            &mut state,
            mouse_ev(MouseEventKind::Moved, diff_col, diff_row),
        );
        assert!(state.hover.is_some(), "{name}: hover seeded before open");

        state.execute(open_cmd);
        assert!(state.is_in_modal(), "{name}: modal must be open");
        assert!(
            state.hover.is_none(),
            "{name}: opening modal must clear hover"
        );
        let _ = state.render_to_buffer(area.width, area.height);

        // Hover over diff grid outside modal is blocked.
        handle_event(
            &mut state,
            mouse_ev(MouseEventKind::Moved, outside.0, outside.1),
        );
        assert!(state.hover.is_none(), "{name}: hover must stay cleared");

        // Scroll (for non-help modals) and drag over diff grid do not leak.
        handle_event(
            &mut state,
            mouse_ev(
                MouseEventKind::Drag(MouseButton::Left),
                outside.0,
                outside.1,
            ),
        );
        if name != "help" {
            handle_event(
                &mut state,
                mouse_ev(MouseEventKind::ScrollDown, outside.0, outside.1),
            );
            handle_event(
                &mut state,
                mouse_ev(MouseEventKind::ScrollUp, outside.0, outside.1),
            );
        }
        assert_eq!(state.row_idx, saved_row, "{name}: row_idx must not change");
        assert_eq!(state.scroll, saved_scroll, "{name}: scroll must not change");
        assert_eq!(
            state.confirmed_sel, saved_sel,
            "{name}: selection must not change"
        );

        // Clicking inside modal keeps it open and does not affect diff grid.
        assert!(
            modal_rect.contains(ratatui::layout::Position::new(inside.0, inside.1)),
            "{name}: test inside point must lie within modal rect"
        );
        if name != "command_palette" {
            handle_event(
                &mut state,
                mouse_ev(MouseEventKind::Down(MouseButton::Left), inside.0, inside.1),
            );
            assert!(
                state.is_in_modal(),
                "{name}: click inside modal must keep it open"
            );
            assert_eq!(state.row_idx, saved_row, "{name}: row_idx unchanged");
        }

        // Clicking outside with the assigned button closes the modal without
        // passing the click through to the diff grid below.
        assert!(
            !modal_rect.contains(ratatui::layout::Position::new(outside.0, outside.1)),
            "{name}: test outside point must lie outside modal rect"
        );
        handle_event(
            &mut state,
            mouse_ev(MouseEventKind::Down(close_btn), outside.0, outside.1),
        );
        assert!(
            !state.is_in_modal(),
            "{name}: outside click with {close_btn:?} must close modal"
        );
        assert_eq!(
            state.row_idx, saved_row,
            "{name}: outside click must not move cursor underneath"
        );
        assert_eq!(
            state.confirmed_sel, saved_sel,
            "{name}: outside click must not select underneath"
        );
    }
}

#[test]
fn test_file_finder_mouse_hover_and_click_jumps_to_file_golden() {
    use diffuse_tui::{
        command::TuiCommand,
        event::{Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind, handle_event},
    };

    let Some(out) = load_golden_corpus("diffuse/expanded-diff-badge") else {
        return;
    };

    let mouse_ev = |kind: MouseEventKind, col: u16, row: u16| {
        Event::Mouse(MouseEvent {
            kind,
            column: col,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };

    let mut state = AppState::new(
        out,
        "repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    )
    .with_side_by_side(false);
    assert_eq!(state.current_file_idx(), 0);

    state.execute(TuiCommand::OpenFileFinder);
    let _ = state.render_to_buffer(100, 30);

    let (hm, target_file_idx, target_name) = {
        let finder = state.file_finder.as_ref().expect("finder opened");
        assert!(
            finder.hit_map.visible_items.len() >= 2,
            "expanded-diff-badge must list at least 2 files"
        );
        assert_eq!(finder.selected_idx, 0);
        let second_match_idx = finder.hit_map.visible_items[1];
        let target_fi = finder.matches[second_match_idx].file_idx;
        let name = state.active_output().files[target_fi]
            .path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_string();
        (finder.hit_map.clone(), target_fi, name)
    };

    let row0_y = hm.list_y;
    let row1_y = hm.list_y + 1;
    let hover_col = hm.modal_x + 4;

    // 1. Hovering the 2nd visible row selects and highlights it and updates preview.
    handle_event(
        &mut state,
        mouse_ev(MouseEventKind::Moved, hover_col, row1_y),
    );
    assert_eq!(
        state.file_finder.as_ref().unwrap().selected_idx,
        hm.visible_items[1],
        "hovering row 1 must move finder selection"
    );
    let buf = state.render_to_buffer(100, 30);
    let sel_bg = diffuse_tui::view::to_color(state.theme.palette.ui.modal_selected_bg);
    assert_eq!(
        buf[(hover_col, row1_y)].bg,
        sel_bg,
        "hovered file row must render with modal_selected_bg"
    );
    assert_eq!(
        buf[(hm.modal_x + 1, row1_y)].symbol(),
        "▶",
        "hovered file row must display selection marker"
    );
    assert_ne!(
        buf[(hover_col, row0_y)].bg,
        sel_bg,
        "previously selected row must lose modal_selected_bg"
    );
    let preview_text: String = (hm.list_y + hm.visible_items.len() as u16..hm.modal_y + hm.modal_h)
        .flat_map(|y| (hm.modal_x..hm.modal_x + hm.modal_w).map(move |x| (x, y)))
        .map(|(x, y)| buf[(x, y)].symbol())
        .collect();
    assert!(
        !preview_text.is_empty(),
        "preview area must render for hovered file {target_name}"
    );

    // 2. Left-clicking the 2nd visible row closes finder and jumps to that file.
    handle_event(
        &mut state,
        mouse_ev(MouseEventKind::Down(MouseButton::Left), hover_col, row1_y),
    );
    assert!(
        state.file_finder.is_none(),
        "clicking a file row must close the finder"
    );
    assert_eq!(
        state.current_file_idx(),
        target_file_idx,
        "clicking a file row must jump to {target_name}"
    );

    // 3. Clicking non-item regions inside modal (query line, preview pane) keeps it open.
    state.execute(TuiCommand::OpenFileFinder);
    let _ = state.render_to_buffer(100, 30);
    let hm2 = state.file_finder.as_ref().unwrap().hit_map.clone();
    handle_event(
        &mut state,
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            hm2.modal_x + 4,
            hm2.list_y - 2,
        ),
    );
    assert!(
        state.file_finder.is_some(),
        "clicking query line must keep finder open"
    );
    handle_event(
        &mut state,
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            hm2.modal_x + 4,
            hm2.modal_y + hm2.modal_h - 3,
        ),
    );
    assert!(
        state.file_finder.is_some(),
        "clicking preview pane must keep finder open"
    );
}

#[test]
fn test_file_finder_mouse_wheel_scrolls_file_list_golden() {
    use diffuse_tui::{
        command::TuiCommand,
        event::{Event, KeyModifiers, MouseEvent, MouseEventKind, handle_event},
    };

    let Some(out) = load_golden_corpus("diffuse/ansi-optimizer") else {
        return;
    };

    let mouse_ev = |kind: MouseEventKind, col: u16, row: u16| {
        Event::Mouse(MouseEvent {
            kind,
            column: col,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };

    let mut state = AppState::new(
        out,
        "repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    )
    .with_side_by_side(false);

    state.execute(TuiCommand::OpenFileFinder);
    let _ = state.render_to_buffer(100, 30);
    let saved_bg_scroll = state.scroll;
    let hm = {
        let f = state.file_finder.as_ref().expect("finder opened");
        assert!(
            f.matches.len() > f.hit_map.visible_items.len(),
            "ansi-optimizer must overflow finder file list at 100x30"
        );
        assert_eq!(f.scroll_offset, 0);
        assert_eq!(f.hit_map.visible_items[0], 0);
        f.hit_map.clone()
    };

    let col = hm.modal_x + 4;
    let row1 = hm.list_y + 1;

    // 1. Scroll down over row 1 advances scroll_offset and selects the newly
    //    exposed item directly under the pointer.
    handle_event(&mut state, mouse_ev(MouseEventKind::ScrollDown, col, row1));
    assert_eq!(state.file_finder.as_ref().unwrap().scroll_offset, 1);
    assert_eq!(state.file_finder.as_ref().unwrap().selected_idx, 2);
    let _ = state.render_to_buffer(100, 30);
    assert_eq!(state.file_finder.as_ref().unwrap().scroll_offset, 1);
    assert_eq!(
        state.file_finder.as_ref().unwrap().hit_map.visible_items[0],
        1
    );

    // 2. Scroll up over row 1 moves scroll_offset back to 0 and selects item 1.
    handle_event(&mut state, mouse_ev(MouseEventKind::ScrollUp, col, row1));
    assert_eq!(state.file_finder.as_ref().unwrap().scroll_offset, 0);
    assert_eq!(state.file_finder.as_ref().unwrap().selected_idx, 1);
    let _ = state.render_to_buffer(100, 30);
    assert_eq!(
        state.file_finder.as_ref().unwrap().hit_map.visible_items[0],
        0
    );

    // 3. Scrolling over the bottom preview pane also scrolls the file list
    //    without leaking to the diff grid beneath.
    handle_event(
        &mut state,
        mouse_ev(MouseEventKind::ScrollDown, col, hm.modal_y + hm.modal_h - 3),
    );
    assert_eq!(state.file_finder.as_ref().unwrap().scroll_offset, 1);
    assert_eq!(state.scroll, saved_bg_scroll);

    // 4. Scrolling outside the modal leaves both finder and diff grid unchanged.
    handle_event(&mut state, mouse_ev(MouseEventKind::ScrollUp, 2, 20));
    assert_eq!(state.file_finder.as_ref().unwrap().scroll_offset, 1);
    assert_eq!(state.scroll, saved_bg_scroll);

    // 4. Scrolling outside the modal leaves both finder and diff grid unchanged.
    handle_event(&mut state, mouse_ev(MouseEventKind::ScrollUp, 2, 20));
    assert_eq!(state.file_finder.as_ref().unwrap().scroll_offset, 1);
    assert_eq!(state.scroll, saved_bg_scroll);
}

#[test]
fn test_file_finder_page_and_home_end_navigation_golden() {
    use diffuse_tui::{
        command::TuiCommand,
        event::{KeyCode, KeyModifiers},
    };

    let Some(out) = load_golden_corpus("diffuse/ansi-optimizer") else {
        return;
    };

    let mut state = AppState::new(
        out,
        "repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    )
    .with_side_by_side(false);

    state.execute(TuiCommand::OpenFileFinder);
    let _ = state.render_to_buffer(100, 30);
    {
        let f = state.file_finder.as_ref().expect("finder opened");
        assert_eq!(f.matches.len(), 10);
        assert_eq!(f.hit_map.max_visible, 4);
        assert_eq!(f.selected_idx, 0);
    }

    // PageDown steps by max_visible (4).
    state.send_key(KeyCode::PageDown);
    assert_eq!(state.file_finder.as_ref().unwrap().selected_idx, 4);
    let buf = state.render_to_buffer(100, 30);
    let hm = state.file_finder.as_ref().unwrap().hit_map.clone();
    let row_of_4 = hm
        .visible_items
        .iter()
        .position(|&idx| idx == 4)
        .expect("item 4 must be visible after PageDown");
    assert_eq!(
        buf[(hm.modal_x + 1, hm.list_y + row_of_4 as u16)].symbol(),
        "▶"
    );

    // Ctrl+d steps by max_visible (4) and clamps at the last item (9).
    state.send_key_with_modifiers(KeyCode::Char('d'), KeyModifiers::CONTROL);
    assert_eq!(state.file_finder.as_ref().unwrap().selected_idx, 8);
    state.send_key_with_modifiers(KeyCode::Char('d'), KeyModifiers::CONTROL);
    assert_eq!(state.file_finder.as_ref().unwrap().selected_idx, 9);

    // PageUp / Ctrl+u step back by max_visible (4) and clamp at 0.
    state.send_key(KeyCode::PageUp);
    assert_eq!(state.file_finder.as_ref().unwrap().selected_idx, 5);
    state.send_key_with_modifiers(KeyCode::Char('u'), KeyModifiers::CONTROL);
    assert_eq!(state.file_finder.as_ref().unwrap().selected_idx, 1);
    state.send_key_with_modifiers(KeyCode::Char('u'), KeyModifiers::CONTROL);
    assert_eq!(state.file_finder.as_ref().unwrap().selected_idx, 0);

    // End jumps to the last item (9) and scrolls to the bottom (6).
    state.send_key(KeyCode::End);
    assert_eq!(state.file_finder.as_ref().unwrap().selected_idx, 9);
    let buf_end = state.render_to_buffer(100, 30);
    let f_end = state.file_finder.as_ref().unwrap();
    assert_eq!(f_end.scroll_offset, 6);
    assert_eq!(
        buf_end[(
            f_end.hit_map.modal_x + 1,
            f_end.hit_map.list_y + (f_end.hit_map.max_visible - 1) as u16
        )]
            .symbol(),
        "▶"
    );

    // Home jumps to the first item (0) and scrolls to the top (0).
    state.send_key(KeyCode::Home);
    assert_eq!(state.file_finder.as_ref().unwrap().selected_idx, 0);
    let buf_home = state.render_to_buffer(100, 30);
    let f_home = state.file_finder.as_ref().unwrap();
    assert_eq!(f_home.scroll_offset, 0);
    assert_eq!(
        buf_home[(f_home.hit_map.modal_x + 1, f_home.hit_map.list_y)].symbol(),
        "▶"
    );
}

#[test]
fn test_file_pane_and_finder_expand_collapsed_file_golden() {
    use diffuse_tui::{
        command::TuiCommand,
        event::{
            Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
            handle_event,
        },
        file_browser::{FileTreeRowKind, build_file_tree},
    };

    let Some(out) = load_scrollbar_grab_drag() else {
        return;
    };

    let mouse_ev = |kind: MouseEventKind, col: u16, row: u16| {
        Event::Mouse(MouseEvent {
            kind,
            column: col,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };
    let key_ev = |code: KeyCode| Event::Key(KeyEvent::new(code, KeyModifiers::NONE));

    let mut state = AppState::new(
        out,
        "repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    )
    .with_side_by_side(false);
    state.show_file_browser = Some(true);

    // Pick a non-binary file after index 0 that produces diff rows when expanded.
    let target_fi = (1..state.base_output.files.len())
        .find(|&fi| {
            let f = &state.base_output.files[fi];
            !f.is_binary && f.hunks.iter().any(|h| !h.rows.is_empty())
        })
        .expect("golden must contain a non-binary file with diff rows after index 0");
    let tree = build_file_tree(&state.base_output.files);
    let target_tree_idx = tree
        .iter()
        .position(
            |r| matches!(r.kind, FileTreeRowKind::File { file_idx, .. } if file_idx == target_fi),
        )
        .expect("target file must appear in file browser tree");

    // 1. Clicking a collapsed file in the file browser expands it and jumps to its header.
    state.toggle_file_collapse(target_fi);
    assert!(state.collapsed_files.contains(&target_fi));
    state.goto_file_idx(0);
    let _ = state.render_to_buffer(120, 40);
    assert!(state.last_file_browser_width > 0);
    let header_offset = state.last_viewport_start;
    let vh = state.viewport_height.max(1);
    if target_tree_idx >= state.file_browser_scroll + vh {
        state.file_browser_scroll = target_tree_idx;
        let _ = state.render_to_buffer(120, 40);
    }
    let rel_row = target_tree_idx - state.file_browser_scroll;
    handle_event(
        &mut state,
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            1,
            (header_offset + rel_row) as u16,
        ),
    );
    assert_eq!(state.current_file_idx(), target_fi);
    assert!(
        state.current_flat_row().is_some_and(|r| r.is_file_header()),
        "clicking collapsed file in file browser must land on its header"
    );
    assert!(
        !state.collapsed_files.contains(&target_fi),
        "clicking collapsed file in file browser must expand it"
    );
    assert!(
        state
            .flat
            .iter()
            .any(|r| r.file_idx == target_fi && !r.is_file_header()),
        "expanded file diff rows must appear in flat list after file browser click"
    );

    // 2. Clicking an already-expanded file in the file browser leaves it expanded.
    handle_event(
        &mut state,
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            1,
            (header_offset + rel_row) as u16,
        ),
    );
    assert_eq!(state.current_file_idx(), target_fi);
    assert!(!state.collapsed_files.contains(&target_fi));

    // 3. Pressing Enter on a collapsed file in the file finder expands it and jumps.
    state.toggle_file_collapse(target_fi);
    assert!(state.collapsed_files.contains(&target_fi));
    state.goto_file_idx(0);
    state.execute(TuiCommand::OpenFileFinder);
    {
        let finder = state.file_finder.as_mut().expect("finder opened");
        let pos = finder
            .matches
            .iter()
            .position(|m| m.file_idx == target_fi)
            .expect("target file must be in finder matches");
        finder.selected_idx = pos;
    }
    handle_event(&mut state, key_ev(KeyCode::Enter));
    assert!(state.file_finder.is_none());
    assert_eq!(state.current_file_idx(), target_fi);
    assert!(
        !state.collapsed_files.contains(&target_fi),
        "pressing Enter on a collapsed file in file finder must expand it"
    );

    // 4. Clicking a collapsed file in the file finder expands it and jumps.
    state.toggle_file_collapse(target_fi);
    assert!(state.collapsed_files.contains(&target_fi));
    state.goto_file_idx(0);
    state.execute(TuiCommand::OpenFileFinder);
    let _ = state.render_to_buffer(120, 40);
    {
        let finder = state.file_finder.as_mut().expect("finder opened");
        let pos = finder
            .matches
            .iter()
            .position(|m| m.file_idx == target_fi)
            .expect("target file must be in finder matches");
        let max_vis = finder.hit_map.max_visible.max(1);
        finder.scroll_offset = pos.saturating_sub(max_vis - 1);
        finder.selected_idx = pos;
    }
    let _ = state.render_to_buffer(120, 40);
    let (click_col, click_row) = {
        let finder = state.file_finder.as_ref().expect("finder open");
        let vis_pos = finder
            .hit_map
            .visible_items
            .iter()
            .position(|&idx| finder.matches[idx].file_idx == target_fi)
            .expect("target file must be visible in finder");
        (
            finder.hit_map.modal_x + 4,
            finder.hit_map.list_y + vis_pos as u16,
        )
    };
    handle_event(
        &mut state,
        mouse_ev(
            MouseEventKind::Down(MouseButton::Left),
            click_col,
            click_row,
        ),
    );
    assert!(state.file_finder.is_none());
    assert_eq!(state.current_file_idx(), target_fi);
    assert!(
        !state.collapsed_files.contains(&target_fi),
        "clicking a collapsed file in file finder must expand it"
    );
}

#[test]
fn test_file_pane_unloaded_collapsed_file_grace_period_golden() {
    use std::sync::Arc;

    use diffuse_tui::{
        core::wire::{FileLoadState, RawFileSource},
        event::{
            Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
            handle_event,
        },
        file_browser::{FileTreeRowKind, build_file_tree},
    };

    let Some(out) = load_scrollbar_grab_drag() else {
        return;
    };

    let mouse_ev = |kind: MouseEventKind, col: u16, row: u16| {
        Event::Mouse(MouseEvent {
            kind,
            column: col,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };
    let key_ev = |code: KeyCode| Event::Key(KeyEvent::new(code, KeyModifiers::NONE));

    let mut state = AppState::new(
        out,
        "repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    )
    .with_side_by_side(false);
    state.show_file_browser = Some(true);
    state.enable_async_on_demand();

    let target_fi = (1..state.base_output.files.len())
        .find(|&fi| {
            let f = &state.base_output.files[fi];
            !f.is_binary && f.hunks.iter().any(|h| !h.rows.is_empty())
        })
        .expect("golden must contain a non-binary file with diff rows after index 0");
    let rendered_target = state.base_output.files[target_fi].clone();
    let target_path = rendered_target.path.clone();
    let target_raw = RawFileSource::Raw {
        path: target_path.clone(),
        diff: Arc::new(String::new()),
        new_content: None,
        old_content: None,
    };

    let make_unloaded = |state: &mut AppState| {
        if !state.collapsed_files.contains(&target_fi) {
            state.toggle_file_collapse(target_fi);
        }
        let f = &mut state.base_output.files[target_fi];
        f.load_state = FileLoadState::Unloaded;
        f.raw_source = Some(target_raw.clone());
        f.hunks.clear();
    };

    let tree = build_file_tree(&state.base_output.files);
    let target_tree_idx = tree
        .iter()
        .position(
            |r| matches!(r.kind, FileTreeRowKind::File { file_idx, .. } if file_idx == target_fi),
        )
        .expect("target file must appear in file browser tree");

    let click_target = |state: &mut AppState| {
        state.goto_file_idx(0);
        let _ = state.render_to_buffer(120, 40);
        let header_offset = state.last_viewport_start;
        let vh = state.viewport_height.max(1);
        if target_tree_idx >= state.file_browser_scroll + vh {
            state.file_browser_scroll = target_tree_idx;
            let _ = state.render_to_buffer(120, 40);
        }
        let rel_row = target_tree_idx - state.file_browser_scroll;
        handle_event(
            state,
            mouse_ev(
                MouseEventKind::Down(MouseButton::Left),
                1,
                (header_offset + rel_row) as u16,
            ),
        );
    };

    // 1. Fast path (< SETTLE_GRACE_DELAY): stays on file 0 & collapsed until load arrives.
    make_unloaded(&mut state);
    click_target(&mut state);
    assert_eq!(
        state.current_file_idx(),
        0,
        "clicking an unloaded collapsed file must wait for the settle grace period before jumping"
    );
    assert!(
        state.collapsed_files.contains(&target_fi),
        "target file must stay collapsed until its load finishes or grace expires"
    );
    state.finish_on_demand_expand(target_fi, rendered_target.clone());
    assert_eq!(state.current_file_idx(), target_fi);
    assert!(
        state.current_flat_row().is_some_and(|r| r.is_file_header()),
        "fast-loaded file must jump atomically to its header"
    );
    assert!(!state.collapsed_files.contains(&target_fi));
    assert!(
        state
            .flat
            .iter()
            .any(|r| r.file_idx == target_fi && !r.is_file_header()),
        "fast-loaded file must already display its diff rows when jumping"
    );

    // 2. Slow path (>= SETTLE_GRACE_DELAY): grace expiry jumps & expands, then arms auto_scroll_on_load.
    make_unloaded(&mut state);
    click_target(&mut state);
    assert_eq!(state.current_file_idx(), 0);
    assert!(state.has_pending_file_jump());
    assert!(
        !state.poll_pending_file_jump_at(std::time::Instant::now()),
        "grace window must not expire immediately"
    );
    assert!(
        state.poll_pending_file_jump_at(
            std::time::Instant::now() + diffuse_tui::app::SETTLE_GRACE_DELAY
        ),
        "grace window expiry must complete the deferred jump"
    );
    assert!(!state.has_pending_file_jump());
    assert_eq!(state.current_file_idx(), target_fi);
    assert!(!state.collapsed_files.contains(&target_fi));
    state.finish_on_demand_expand(target_fi, rendered_target.clone());
    assert!(
        state
            .flat
            .iter()
            .any(|r| r.file_idx == target_fi && !r.is_file_header()),
        "diff rows must appear when the slow-path load completes"
    );

    // 3. Cancel path: pressing Down before load arrives cancels the pending jump.
    make_unloaded(&mut state);
    click_target(&mut state);
    assert_eq!(state.current_file_idx(), 0);
    assert!(state.has_pending_file_jump());
    handle_event(&mut state, key_ev(KeyCode::Down));
    assert!(!state.has_pending_file_jump());
    let row_after_down = state.row_idx;
    state.finish_on_demand_expand(target_fi, rendered_target);
    assert_eq!(
        state.row_idx, row_after_down,
        "arriving load after cancellation must not yank the cursor"
    );
    assert!(
        state.collapsed_files.contains(&target_fi),
        "cancelled pending jump must leave the file collapsed"
    );
}

#[test]
fn test_file_header_shows_colored_status_marker_before_filename_golden() {
    use ratatui::style::Modifier;

    let Some(out) = load_golden_corpus("synthetic/untracked-files") else {
        return;
    };
    let mut state = AppState::new(
        out,
        "repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    )
    .with_side_by_side(false);
    state.show_file_browser = Some(false);

    let buf = state.render_to_buffer(120, 36);
    let mod_fg = diffuse_tui::view::to_color(state.theme.palette.ui.count_mods);
    let add_fg = diffuse_tui::view::to_color(state.theme.palette.ui.count_adds);

    let find_header_row = |needle: &str| {
        (0..buf.area().height).find_map(|y| {
            let line: String = (0..buf.area().width)
                .map(|x| buf[(x, y)].symbol())
                .collect();
            line.contains(needle).then_some((y, line))
        })
    };

    // File 1/2: Modified file displays bold `M ` in count_mods right before filename.
    let (y1, line1) = find_header_row("1/2 ").expect("must render 1/2 file header");
    let expected1 = "1/2 M ";
    assert!(
        line1.contains(expected1),
        "modified file header must show `M ` before filename: {line1:?}"
    );
    let m_col = line1[..line1.find(expected1).unwrap() + 4].chars().count() as u16;
    assert_eq!(buf[(m_col, y1)].symbol(), "M");
    assert_eq!(buf[(m_col, y1)].fg, mod_fg);
    assert!(buf[(m_col, y1)].modifier.contains(Modifier::BOLD));

    // File 2/2: Untracked file displays bold `? ` in count_adds right before filename.
    let (y2, line2) = find_header_row("2/2 ").expect("must render 2/2 file header");
    let expected2 = "2/2 ? ";
    assert!(
        line2.contains(expected2),
        "untracked file header must show `? ` before filename: {line2:?}"
    );
    let q_col = line2[..line2.find(expected2).unwrap() + 4].chars().count() as u16;
    assert_eq!(buf[(q_col, y2)].symbol(), "?");
    assert_eq!(buf[(q_col, y2)].fg, add_fg);
    assert!(buf[(q_col, y2)].modifier.contains(Modifier::BOLD));
}

#[test]
fn test_sgr_pixels_scrollbar_subcell_drag_golden() {
    use diffuse_tui::event::{
        Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind, PixelY, handle_event,
    };

    let Some(out) = load_scrollbar_grab_drag() else {
        return;
    };
    let mut state = AppState::new(
        out,
        "repo".into(),
        temp_notes_path(),
        diffuse_tui::render::DiffuseTheme::dark(),
    )
    .with_side_by_side(false);
    state.show_file_browser = Some(true);

    let (w, h) = (120u16, 30u16);
    let cell_h = 20u16;
    let pixel_h = h * cell_h;
    let _ = state.render_to_buffer(w, h);
    let (_, _, _, total_vis) = state.visual_geometry(state.last_content_width);
    let max_scroll = total_vis.saturating_sub(state.viewport_height);
    assert!(max_scroll > 50, "golden must have substantial scroll range");

    let bar_col = (state.last_diff_x + state.last_content_width) as u16;
    let py = |y_px: u16| PixelY {
        y_px,
        pixel_height: pixel_h,
    };
    let mouse_px = |kind: MouseEventKind, col: u16, y_px: u16| {
        let row = (y_px / cell_h).min(h - 1);
        Event::MousePixel(
            MouseEvent {
                kind,
                column: col,
                row,
                modifiers: KeyModifiers::NONE,
            },
            py(y_px),
        )
    };

    // 1. Grab the thumb at row 0 and drag purely within cell row 0 (0px -> 10px -> 18px).
    //    Scroll must advance strictly monotonically without snapping to 1 cell.
    handle_event(
        &mut state,
        mouse_px(MouseEventKind::Down(MouseButton::Left), bar_col, 2),
    );
    assert!(state.is_dragging_scrollbar);
    assert_eq!(state.scroll, 0, "grabbing thumb must not snap");

    handle_event(
        &mut state,
        mouse_px(MouseEventKind::Drag(MouseButton::Left), bar_col, 10),
    );
    let scroll_10px = state.scroll;
    assert!(
        scroll_10px > 0,
        "sub-cell pixel drag (+8px within row 0) must advance scroll"
    );

    handle_event(
        &mut state,
        mouse_px(MouseEventKind::Drag(MouseButton::Left), bar_col, 18),
    );
    let scroll_18px = state.scroll;
    assert!(
        scroll_18px > scroll_10px,
        "continuing pixel drag within row 0 must keep advancing smoothly ({scroll_10px} -> {scroll_18px})"
    );

    // 2. Dragging to the bottom pixel reaches exact max_scroll; top pixel returns to 0.
    handle_event(
        &mut state,
        mouse_px(
            MouseEventKind::Drag(MouseButton::Left),
            bar_col,
            pixel_h - 1,
        ),
    );
    assert_eq!(state.scroll, max_scroll);
    handle_event(
        &mut state,
        mouse_px(MouseEventKind::Drag(MouseButton::Left), bar_col, 0),
    );
    assert_eq!(state.scroll, 0);
    handle_event(
        &mut state,
        mouse_px(MouseEventKind::Up(MouseButton::Left), bar_col, 0),
    );
    assert!(!state.is_dragging_scrollbar);

    // 3. Track seek in pixel mode seeks smoothly near clicked Y and clears on mouse-up.
    handle_event(
        &mut state,
        mouse_px(
            MouseEventKind::Down(MouseButton::Left),
            bar_col,
            pixel_h / 2,
        ),
    );
    assert!(
        state.scroll > 0 && state.scroll < max_scroll,
        "pixel track click at midpoint must land strictly inside scroll range"
    );
    assert!(state.scrollbar_scroll_exact.is_some());
    handle_event(
        &mut state,
        mouse_px(MouseEventKind::Up(MouseButton::Left), bar_col, pixel_h / 2),
    );

    // 4. File-browser scrollbar supports pixel drag when it has overflow.
    if state.last_file_browser_has_scrollbar {
        let fb_bar = state.last_file_browser_width as u16;
        let header_y = (state.last_viewport_start as u16) * cell_h;
        handle_event(
            &mut state,
            mouse_px(
                MouseEventKind::Down(MouseButton::Left),
                fb_bar,
                header_y + 2,
            ),
        );
        assert!(state.is_dragging_file_browser_scrollbar);
        handle_event(
            &mut state,
            mouse_px(MouseEventKind::Drag(MouseButton::Left), fb_bar, pixel_h - 1),
        );
        assert!(state.file_browser_scroll > 0);
        handle_event(
            &mut state,
            mouse_px(MouseEventKind::Up(MouseButton::Left), fb_bar, pixel_h - 1),
        );
        assert!(!state.is_dragging_file_browser_scrollbar);
    }
}
