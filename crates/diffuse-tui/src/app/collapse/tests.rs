use std::{
    collections::HashMap,
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use crate::{
    app::{AppState, temp_notes_path},
    command::TuiCommand,
    core::{PipelineOptions, pipeline::run_pipeline_full},
};

#[test]
fn test_clicking_file_header_triangle_toggles_collapse() {
    let diff = r#"diff --git a/filesystem.rs b/filesystem.rs
index 1111111..2222222 100644
--- a/filesystem.rs
+++ b/filesystem.rs
@@ -1025,4 +1025,4 @@ fn test() {
     let x = 1;
-    // old comment — em dash
+    // new comment — em dash updated
     let y = 2;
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
    let mut state = AppState::new(
        run_pipeline_full(
            diff,
            Some(new_content),
            Some(old_content),
            PipelineOptions::default(),
        ),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.render_frame(120, 30);

    assert!(!state.collapsed_files.contains(&0), "starts expanded");
    let initial_len = state.flat.len();

    // Click exactly on the ▼ triangle (char col 12) on the header row
    let header_vis = state
        .visual_geometry(state.last_content_width)
        .0
        .first()
        .copied()
        .unwrap_or(0);
    let click_row = state.last_viewport_start + header_vis.saturating_sub(state.scroll);

    state.execute(TuiCommand::MouseClick {
        row: click_row,
        col: state.last_diff_x + crate::view::diff_grid::FILE_HEADER_INDICATOR_COL,
        shift: false,
        ctrl: false,
    });
    assert!(
        state.collapsed_files.contains(&0),
        "clicking the triangle must collapse the file"
    );
    assert_eq!(state.flat.len(), 1, "collapsed to header only");

    // Expand again via the (now ▸) triangle
    state.execute(TuiCommand::MouseClick {
        row: click_row,
        col: state.last_diff_x + crate::view::diff_grid::FILE_HEADER_INDICATOR_COL,
        shift: false,
        ctrl: false,
    });
    assert!(
        !state.collapsed_files.contains(&0),
        "clicking again must expand the file"
    );
    assert_eq!(state.flat.len(), initial_len);

    // A click elsewhere on the header must NOT toggle — it selects.
    state.execute(TuiCommand::MouseClick {
        row: click_row,
        col: state.last_diff_x + crate::view::diff_grid::FILE_HEADER_INDICATOR_COL + 10,
        shift: false,
        ctrl: false,
    });
    assert!(
        !state.collapsed_files.contains(&0),
        "non-triangle header clicks must not collapse"
    );
}

#[test]
fn test_default_collapse_pure_renames_and_mode_changes() {
    let diff = r#"diff --git a/pure_renamed_old.rs b/pure_renamed_new.rs
similarity index 100%
rename from pure_renamed_old.rs
rename to pure_renamed_new.rs
diff --git a/renamed_with_changes_old.rs b/renamed_with_changes_new.rs
similarity index 90%
rename from renamed_with_changes_old.rs
rename to renamed_with_changes_new.rs
--- a/renamed_with_changes_old.rs
+++ b/renamed_with_changes_new.rs
@@ -1,1 +1,1 @@
-old
+new
diff --git a/script.sh b/script.sh
old mode 100644
new mode 100755
"#;
    let new_content = [
        (
            PathBuf::from("pure_renamed_new.rs"),
            "fn same() {}\n".to_string(),
        ),
        (
            PathBuf::from("renamed_with_changes_new.rs"),
            "new\n".to_string(),
        ),
        (PathBuf::from("script.sh"), "#!/bin/sh\n".to_string()),
    ]
    .into_iter()
    .collect();
    let old_content = [
        (
            PathBuf::from("pure_renamed_old.rs"),
            "fn same() {}\n".to_string(),
        ),
        (
            PathBuf::from("renamed_with_changes_old.rs"),
            "old\n".to_string(),
        ),
        (PathBuf::from("script.sh"), "#!/bin/sh\n".to_string()),
    ]
    .into_iter()
    .collect();

    let output = run_pipeline_full(
        diff,
        Some(new_content),
        Some(old_content),
        PipelineOptions::default(),
    );

    let state = AppState::new(
        output,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    // File 0: Pure rename -> collapsed by default
    assert!(
        state.collapsed_files.contains(&0),
        "pure rename must be collapsed by default"
    );

    // File 1: Rename with changes -> NOT collapsed by default
    assert!(
        !state.collapsed_files.contains(&1),
        "rename with content changes must NOT be collapsed by default"
    );

    // File 2: Pure mode change -> collapsed by default
    assert!(
        state.collapsed_files.contains(&2),
        "pure mode change must be collapsed by default"
    );
}

#[test]
fn test_deleted_files_collapsed_by_default_and_renders_deletes_on_expansion() {
    let diff = r#"diff --git a/deleted.rs b/deleted.rs
deleted file mode 100644
--- a/deleted.rs
+++ /dev/null
@@ -1,3 +0,0 @@
-line 1
-line 2
-line 3
"#;
    let old_content = [(
        PathBuf::from("deleted.rs"),
        "line 1\nline 2\nline 3\n".to_string(),
    )]
    .into_iter()
    .collect();

    let output = run_pipeline_full(diff, None, Some(old_content), PipelineOptions::default());

    let mut state = AppState::new(
        output,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    // Deleted file starts collapsed by default
    assert!(
        state.collapsed_files.contains(&0),
        "deleted file must be collapsed by default"
    );
    assert_eq!(state.flat.len(), 1, "only header row in flat view");

    // Expand deleted file
    state.toggle_file_collapse(0);
    assert!(
        !state.collapsed_files.contains(&0),
        "deleted file must be expanded"
    );
    assert!(state.flat.len() > 1, "expanded deleted file must have rows");

    let f = &state.base_output.files[0];
    assert_eq!(f.counts.dels, 3);
    assert_eq!(f.counts.adds, 0);
    assert_eq!(f.hunks.len(), 1);
    for row in &f.hunks[0].rows {
        assert_eq!(row.kind, crate::core::parse::RowKind::Del);
    }
}

#[test]
fn test_collapsing_file_releases_memory_and_expanding_reloads() {
    let diff = r#"diff --git a/file.rs b/file.rs
--- a/file.rs
+++ b/file.rs
@@ -1,1 +1,1 @@
-old line
+new line
"#;
    let new_content = [(PathBuf::from("file.rs"), "new line\n".to_string())]
        .into_iter()
        .collect();
    let old_content = [(PathBuf::from("file.rs"), "old line\n".to_string())]
        .into_iter()
        .collect();

    let output = run_pipeline_full(
        diff,
        Some(new_content),
        Some(old_content),
        PipelineOptions::default(),
    );

    let mut state = AppState::new(
        output,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    assert!(!state.collapsed_files.contains(&0));
    assert!(state.base_output.files[0].is_loaded());
    let initial_flat_len = state.flat.len();
    assert!(initial_flat_len > 1);

    // Collapse the file: must release heavy memory
    state.toggle_file_collapse(0);
    assert!(state.collapsed_files.contains(&0));
    assert_eq!(
        state.flat.len(),
        1,
        "collapsed file has only header row in flat"
    );
    assert!(
        !state.base_output.files[0].is_loaded(),
        "collapsed file must have its rendered memory released"
    );
    assert!(state.base_output.files[0].hunks.is_empty());
    assert!(state.base_output.files[0].raw_hunks.is_empty());

    // Expanding it again: renders on demand and reloads
    state.toggle_file_collapse(0);
    assert!(!state.collapsed_files.contains(&0));
    assert!(
        state.base_output.files[0].is_loaded(),
        "expanding must reload the file"
    );
    assert_eq!(state.flat.len(), initial_flat_len);
    assert!(!state.base_output.files[0].hunks.is_empty());
}

#[test]
fn test_async_on_demand_expansion_sets_streaming_indicator() {
    let diff = r#"diff --git a/lazy.rs b/lazy.rs
--- a/lazy.rs
+++ b/lazy.rs
@@ -1,1 +1,1 @@
-old
+new
"#;
    let new_content = [(PathBuf::from("lazy.rs"), "new\n".to_string())]
        .into_iter()
        .collect();
    let old_content = [(PathBuf::from("lazy.rs"), "old\n".to_string())]
        .into_iter()
        .collect();

    let output = run_pipeline_full(
        diff,
        Some(new_content),
        Some(old_content),
        PipelineOptions::default(),
    );

    let mut state = AppState::new(
        output,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.enable_async_on_demand();

    // Collapse to release memory
    state.toggle_file_collapse(0);
    assert!(!state.base_output.files[0].is_loaded());

    // Expand with async on-demand enabled: starts loading in background, but
    // suppresses `is_streaming` during the initial `SETTLE_GRACE_DELAY` window
    // so fast single-file expansions do not flash `streaming...`.
    state.toggle_file_collapse(0);
    assert!(state.loading_files.contains(&0));
    assert!(
        !state.is_streaming,
        "streaming indicator must stay quiet during the initial grace window"
    );
    assert!(
        state.poll_loading_indicator_at(Instant::now() + crate::app::SETTLE_GRACE_DELAY),
        "streaming indicator must activate once loading exceeds SETTLE_GRACE_DELAY"
    );
    assert!(
        state.is_streaming,
        "streaming indicator must be active after grace window elapses"
    );

    // Wait up to 500ms for the background worker to finish
    let start = Instant::now();
    while !state.poll_on_demand() {
        if start.elapsed() > Duration::from_millis(500) {
            panic!("timed out waiting for async on-demand load");
        }
        thread::sleep(Duration::from_millis(5));
    }

    assert!(!state.loading_files.contains(&0));
    assert!(
        !state.is_streaming,
        "streaming indicator clears when loading finishes"
    );
    assert!(state.base_output.files[0].is_loaded());
    assert!(!state.base_output.files[0].hunks.is_empty());
}

fn create_multi_file_state(
    file_count: usize,
    rows_per_file: usize,
) -> (
    AppState,
    mpsc::Sender<(usize, crate::core::wire::OutputFile)>,
) {
    let mut diff = String::new();
    let mut new_map = HashMap::new();
    let mut old_map = HashMap::new();

    for i in 0..file_count {
        let name = format!("file_{i:02}.rs");
        diff.push_str(&format!(
            "diff --git a/{name} b/{name}\n--- a/{name}\n+++ b/{name}\n@@ -1,{rows_per_file} +1,{rows_per_file} @@\n"
        ));
        let mut old_text = String::new();
        let mut new_text = String::new();
        for r in 0..rows_per_file {
            diff.push_str(&format!(
                "-old line {r} in {name}\n+new line {r} in {name}\n"
            ));
            old_text.push_str(&format!("old line {r} in {name}\n"));
            new_text.push_str(&format!("new line {r} in {name}\n"));
        }
        old_map.insert(PathBuf::from(&name), old_text);
        new_map.insert(PathBuf::from(name), new_text);
    }

    let output = run_pipeline_full(
        &diff,
        Some(new_map),
        Some(old_map),
        PipelineOptions::default(),
    );

    let mut state = AppState::new(
        output,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    for i in 0..file_count {
        state.collapsed_files.insert(i);
        state.base_output.files[i].release_rendered_memory();
    }
    state.rebuild_flat_preserving_cursor(0);

    let (tx, rx) = mpsc::channel();
    state.on_demand_tx = Some(tx.clone());
    state.on_demand_rx = Some(rx);

    (state, tx)
}

#[test]
fn test_expand_last_file_at_bottom_scrolls_down_after_load() {
    // 25 files, each with 10 diff lines.
    // All 25 files start collapsed and unloaded.
    let (mut state, _) = create_multi_file_state(25, 10);
    state.viewport_height = 20;
    state.last_content_width = 80;

    // Viewport height = 20.
    // Flat has 25 rows (one header per collapsed file).
    // Scroll to 5 so that the last file (file 24) is at the very bottom row of
    // the viewport (row 19).
    state.scroll = 5;
    state.row_idx = 24;

    let header_vis = 24;
    let screen_row_before = header_vis - state.scroll;
    assert_eq!(screen_row_before, 19, "file 24 is at the very bottom line");
    assert!(!state.is_file_loaded(24));

    // Expand the last file. In async mode, it begins loading in the background.
    state.toggle_file_collapse(24);
    assert!(!state.collapsed_files.contains(&24));
    assert!(state.loading_files.contains(&24));

    // BEFORE load completes:
    // Total visual lines is still 25, max_scroll is 5, scroll cannot move.
    assert_eq!(
        state.scroll, 5,
        "scroll must NOT have moved before the file loaded"
    );

    // Wait for the background worker to finish loading.
    let start = Instant::now();
    while !state.poll_on_demand() {
        if start.elapsed() > Duration::from_millis(1000) {
            panic!("timed out waiting for async on-demand load");
        }
        thread::sleep(Duration::from_millis(5));
    }

    // AFTER load completes:
    // The file is loaded with 10 diff lines.
    // 20% of viewport height (20) is 4 lines.
    // Previously screen_row was 19 (1 line from bottom).
    // Now we must scroll down by 3 lines so file 24 occupies rows 16..=19 (4
    // lines = 20% from below).
    assert!(state.is_file_loaded(24));
    assert_eq!(
        state.scroll, 8,
        "must scroll down by 3 lines after loading completes to fill 20% from below"
    );
    let screen_row_after = header_vis - state.scroll;
    assert_eq!(screen_row_after, 16);
}

#[test]
fn test_expand_middle_file_at_bottom_scrolls_down_after_load() {
    let (mut state, _) = create_multi_file_state(25, 10);
    state.viewport_height = 20;
    state.last_content_width = 80;

    // Place middle file (file 12) at row 18 (bottom 2 lines of the 20-row
    // viewport) header_vis = 12, so scroll = 0 would put it at 12.
    // Let's set scroll = 0 and use file 18 at row 18:
    // header_vis of file 18 is 18.
    // screen_row = 18 - 0 = 18.
    state.scroll = 0;
    state.row_idx = 18;

    let header_vis = 18;
    let screen_row_before = header_vis - state.scroll;
    assert_eq!(
        screen_row_before, 18,
        "file 18 is at row 18 (2 lines from bottom)"
    );

    state.toggle_file_collapse(18);

    let start = Instant::now();
    while !state.poll_on_demand() {
        if start.elapsed() > Duration::from_millis(1000) {
            panic!("timed out waiting for async on-demand load");
        }
        thread::sleep(Duration::from_millis(5));
    }

    assert!(state.is_file_loaded(18));
    // 20% of 20 = 4 lines. Lines below was 2 (rows 18 and 19).
    // It must scroll down by 2 lines to make file 18 header sit at row 16.
    assert_eq!(
        state.scroll, 2,
        "must scroll down by 2 lines to fill 20% from below"
    );
    let screen_row_after = header_vis - state.scroll;
    assert_eq!(screen_row_after, 16);
}

#[test]
fn test_expand_first_file_not_at_bottom_does_not_scroll() {
    let (mut state, _) = create_multi_file_state(5, 10);
    state.viewport_height = 20;
    state.last_content_width = 80;
    state.scroll = 0;
    state.row_idx = 0;

    // File 0 is at row 0 (top of viewport).
    state.toggle_file_collapse(0);

    let start = Instant::now();
    while !state.poll_on_demand() {
        if start.elapsed() > Duration::from_millis(1000) {
            panic!("timed out waiting for async on-demand load");
        }
        thread::sleep(Duration::from_millis(5));
    }

    assert!(state.is_file_loaded(0));
    assert_eq!(
        state.scroll, 0,
        "first file at top of viewport must not scroll down"
    );
}

#[test]
fn test_expand_file_with_fewer_lines_fills_up_to_file_content() {
    // File with only 1 diff line (+1 header + 1 hunk divider = 3 visual lines
    // total)
    let (mut state, _) = create_multi_file_state(25, 1);
    state.viewport_height = 20;
    state.last_content_width = 80;

    // Put file 24 at row 19 (the last row)
    state.scroll = 5;
    state.row_idx = 24;

    state.toggle_file_collapse(24);

    let start = Instant::now();
    while !state.poll_on_demand() {
        if start.elapsed() > Duration::from_millis(1000) {
            panic!("timed out waiting for async on-demand load");
        }
        thread::sleep(Duration::from_millis(5));
    }

    assert!(state.is_file_loaded(24));
    // Target fill is 4 (20% of 20), but file 24 only has 3 visual lines total!
    // So it fills UP TO 3 lines (desired_visible = 3).
    // lines_below was 1, so it scrolls down by 2 (scroll 5 -> 7).
    assert_eq!(
        state.scroll, 7,
        "must scroll down by 2 lines since file only has 3 visual lines total"
    );
    let screen_row_after = 24 - state.scroll;
    assert_eq!(screen_row_after, 17);
}

#[test]
fn test_expand_file_cursor_clamped_if_scrolled_off_top() {
    let (mut state, _) = create_multi_file_state(25, 10);
    state.viewport_height = 20;
    state.last_content_width = 80;

    // Cursor is on file 5 (row 5). Scroll is 5.
    // File 24 is at row 24 (screen row 19).
    state.scroll = 5;
    state.row_idx = 5; // Header of file 5 is at visual line 5, currently at the top of the viewport (screen row 0).

    state.toggle_file_collapse(24);

    let start = Instant::now();
    while !state.poll_on_demand() {
        if start.elapsed() > Duration::from_millis(1000) {
            panic!("timed out waiting for async on-demand load");
        }
        thread::sleep(Duration::from_millis(5));
    }

    assert!(state.is_file_loaded(24));
    // Scroll moved from 5 to 8.
    // File 5 (visual line 5) would now be off-screen above the viewport (5 <
    // 8). The cursor must have been updated to file 24's header so it
    // remains visible!
    assert_eq!(state.scroll, 8);
    assert_eq!(state.row_idx, 24);
}

#[test]
fn test_adjust_scroll_for_expanded_file_noop_cases() {
    let (mut state, _) = create_multi_file_state(5, 10);
    state.viewport_height = 20;
    state.last_content_width = 80;

    // 1. vh == 0
    state.viewport_height = 0;
    state.adjust_scroll_for_expanded_file(0);
    assert_eq!(state.scroll, 0);

    // Reset vh
    state.viewport_height = 20;

    // 2. collapsed file
    state.adjust_scroll_for_expanded_file(0);
    assert_eq!(state.scroll, 0);

    // 3. Header above viewport
    state.collapsed_files.remove(&0);
    state.ensure_file_loaded_sync(0);
    state.scroll = 10;
    state.adjust_scroll_for_expanded_file(0);
    assert_eq!(state.scroll, 10);

    // 4. Header below viewport
    state.scroll = 0;
    // File 4 is at visual line 20+ if file 0 is expanded.
    state.collapsed_files.remove(&4);
    state.ensure_file_loaded_sync(4);
    let (starts, _, _, _) = state.visual_geometry(80);
    let header_vis_4 = starts[state.first_row_of_file(4)];
    if header_vis_4 >= 20 {
        state.adjust_scroll_for_expanded_file(4);
        assert_eq!(state.scroll, 0);
    }
}

#[test]
fn test_expand_file_cursor_move_while_streaming_cancels_auto_scroll() {
    let (mut state, _) = create_multi_file_state(25, 10);
    state.viewport_height = 20;
    state.last_content_width = 80;

    // Put file 24 at row 19 (the very bottom line of the 20-row viewport)
    state.scroll = 5;
    state.row_idx = 24;

    state.toggle_file_collapse(24);
    assert!(state.loading_files.contains(&24));

    // While still streaming, user moves cursor up
    state.execute(TuiCommand::MoveUp(1));
    assert_eq!(state.row_idx, 23);

    // Wait for the background worker to finish loading
    let start = Instant::now();
    while !state.poll_on_demand() {
        if start.elapsed() > Duration::from_millis(1000) {
            panic!("timed out waiting for async on-demand load");
        }
        thread::sleep(Duration::from_millis(5));
    }

    assert!(state.is_file_loaded(24));
    // Since the user moved cursor while streaming, we do NOT jump downwards!
    assert_eq!(
        state.scroll, 5,
        "moving cursor while streaming must cancel auto-scroll"
    );
}

#[test]
fn test_expand_file_ui_change_while_streaming_cancels_auto_scroll() {
    let (mut state, _) = create_multi_file_state(25, 10);
    state.viewport_height = 20;
    state.last_content_width = 80;

    // Put file 24 at row 19
    state.scroll = 5;
    state.row_idx = 24;

    state.toggle_file_collapse(24);
    assert!(state.loading_files.contains(&24));

    // While still streaming, user performs a UI change (e.g. toggles raw diff)
    state.execute(TuiCommand::ToggleRawDiff);

    // Wait for background worker to finish
    let start = Instant::now();
    while !state.poll_on_demand() {
        if start.elapsed() > Duration::from_millis(1000) {
            panic!("timed out waiting for async on-demand load");
        }
        thread::sleep(Duration::from_millis(5));
    }

    assert!(state.is_file_loaded(24));
    // Must not jump downwards to scroll file 24 into view
    assert_eq!(
        state.scroll, 30,
        "UI state change while streaming must cancel auto-scroll"
    );
}

#[test]
fn test_enter_on_wrapped_file_header_preserves_visual_line() {
    let diff = r#"diff --git a/a_very_long_path_to_some_deeply_nested_file_in_the_repository.rs b/a_very_long_path_to_some_deeply_nested_file_in_the_repository.rs
index 1111111..2222222 100644
--- a/a_very_long_path_to_some_deeply_nested_file_in_the_repository.rs
+++ b/a_very_long_path_to_some_deeply_nested_file_in_the_repository.rs
@@ -1,3 +1,3 @@
 fn main() {
-    let x = 1;
+    let x = 2;
 }
"#;
    let new_content = [(
        PathBuf::from("a_very_long_path_to_some_deeply_nested_file_in_the_repository.rs"),
        "fn main() {\n    let x = 2;\n}\n".to_string(),
    )]
    .into_iter()
    .collect();
    let old_content = [(
        PathBuf::from("a_very_long_path_to_some_deeply_nested_file_in_the_repository.rs"),
        "fn main() {\n    let x = 1;\n}\n".to_string(),
    )]
    .into_iter()
    .collect();
    let mut state = AppState::new(
        run_pipeline_full(
            diff,
            Some(new_content),
            Some(old_content),
            PipelineOptions::default(),
        ),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    // Render at width 40 so the long header wraps across at least 2 lines.
    state.render_frame(40, 20);

    let cw = state.effective_content_width();
    assert!(
        state.row_seg_count(0, cw) >= 2,
        "file header must wrap across at least 2 lines"
    );

    // Position cursor on the file header row, second visual line
    state.row_idx = 0;
    state.vis_line = 1;

    // Press Enter to collapse the file
    state.execute(TuiCommand::ToggleCollapseFile(None));
    assert!(state.collapsed_files.contains(&0), "file must be collapsed");
    assert_eq!(
        state.row_idx, 0,
        "cursor must remain on the file header row"
    );
    assert_eq!(
        state.vis_line, 1,
        "cursor must remain on the second row of the file header after collapsing"
    );

    // Press Enter to expand the file
    state.execute(TuiCommand::ToggleCollapseFile(None));
    assert!(!state.collapsed_files.contains(&0), "file must be expanded");
    assert_eq!(
        state.row_idx, 0,
        "cursor must remain on the file header row"
    );
    assert_eq!(
        state.vis_line, 1,
        "cursor must remain on the second row of the file header after expanding"
    );
}

#[test]
fn test_toggle_mod_row_expand_and_collapse_with_enter() {
    let diff = r#"diff --git a/test.rs b/test.rs
index 1111111..2222222 100644
--- a/test.rs
+++ b/test.rs
@@ -1,3 +1,3 @@
 fn main() {
-    let x = 1;
+    let x = 2;
 }
"#;
    let mut state = AppState::new(
        run_pipeline_full(diff, None, None, PipelineOptions::default()),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    // Find the mod row index
    let mod_idx = state
        .flat
        .iter()
        .position(|fr| {
            state
                .row_of(fr)
                .is_some_and(|r| r.kind == crate::core::parse::RowKind::Mod)
        })
        .expect("must find mod row");

    state.row_idx = mod_idx;
    assert!(!state.flat[state.row_idx].is_expanded_mod());
    assert!(state.is_cursor_on_mod_row());

    // Press Enter to expand the mod row
    state.execute(TuiCommand::ToggleCollapseFile(None));

    // Cursor must land on the Del row (first row of the expanded pair)
    assert!(state.flat[state.row_idx].is_expanded_mod());
    assert_eq!(
        state.flat[state.row_idx].mod_side(),
        Some(diffuse_core::ModSide::Del)
    );
    assert_eq!(state.row_idx, mod_idx);

    // Next row in flat list must be the Add row
    let add_row = state.flat[mod_idx + 1];
    assert!(add_row.is_expanded_mod());
    assert_eq!(add_row.mod_side(), Some(diffuse_core::ModSide::Add));

    // Press Enter to collapse from the Del row
    state.execute(TuiCommand::ToggleCollapseFile(None));
    assert!(!state.flat[state.row_idx].is_expanded_mod());
    assert_eq!(state.row_idx, mod_idx);

    // Expand again, move down to Add row, and collapse from Add row
    state.execute(TuiCommand::ToggleCollapseFile(None));
    assert_eq!(
        state.flat[state.row_idx].mod_side(),
        Some(diffuse_core::ModSide::Del)
    );
    state.execute(TuiCommand::MoveDown(1));
    assert_eq!(
        state.flat[state.row_idx].mod_side(),
        Some(diffuse_core::ModSide::Add)
    );
    assert_eq!(state.row_idx, mod_idx + 1);

    state.execute(TuiCommand::ToggleCollapseFile(None));
    assert!(!state.flat[state.row_idx].is_expanded_mod());
    assert_eq!(state.row_idx, mod_idx);
}

#[test]
fn test_toggle_expand_all_mods_global_cycle() {
    let diff = r#"diff --git a/test.rs b/test.rs
index 1111111..2222222 100644
--- a/test.rs
+++ b/test.rs
@@ -1,5 +1,5 @@
 fn main() {
-    let a = 1;
+    let a = 10;
     let mid = 2;
-    let b = 3;
+    let b = 30;
 }
"#;
    let mut state = AppState::new(
        run_pipeline_full(diff, None, None, PipelineOptions::default()),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    assert_eq!(state.total_mod_rows(), 2);
    assert_eq!(state.expanded_mods.len(), 0);

    // Position cursor on the first mod row
    let first_mod = state
        .flat
        .iter()
        .position(|fr| {
            state
                .row_of(fr)
                .is_some_and(|r| r.kind == crate::core::parse::RowKind::Mod)
        })
        .expect("must find mod row");
    state.row_idx = first_mod;

    // Press 'e' -> Expand all mod rows
    state.execute(TuiCommand::ToggleExpandAllMods);
    assert_eq!(state.expanded_mods.len(), 2);
    // Cursor on a mod row lands on Del row
    assert_eq!(
        state.flat[state.row_idx].mod_side(),
        Some(diffuse_core::ModSide::Del)
    );

    // Press 'e' -> Collapse all mod rows
    state.execute(TuiCommand::ToggleExpandAllMods);
    assert_eq!(state.expanded_mods.len(), 0);
    assert_eq!(state.row_idx, first_mod);

    // Expand only one mod row with Enter
    state.execute(TuiCommand::ToggleCollapseFile(None));
    assert_eq!(state.expanded_mods.len(), 1);

    // Partial state: pressing 'e' expands all mod rows
    state.execute(TuiCommand::ToggleExpandAllMods);
    assert_eq!(state.expanded_mods.len(), 2);

    // Pressing 'e' again collapses all mod rows
    state.execute(TuiCommand::ToggleExpandAllMods);
    assert_eq!(state.expanded_mods.len(), 0);
    assert_eq!(state.expand_mods, Some(false));
}

#[test]
fn test_toggle_expand_all_mods_with_zero_mods_updates_flag_and_status_bar() {
    // Add-only diff: zero modification rows (`total_mod_rows() == 0`).
    let diff = "\
diff --git a/added.rs b/added.rs
new file mode 100644
--- /dev/null
+++ b/added.rs
@@ -0,0 +1,2 @@
+fn one() {}
+fn two() {}
";
    let mut state = AppState::new(
        run_pipeline_full(diff, None, None, PipelineOptions::default()),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    )
    .with_side_by_side(false);

    assert_eq!(state.total_mod_rows(), 0);
    assert_eq!(state.expand_mods, Some(false));

    let status_row = |s: &mut AppState| -> String {
        let buf = s.render_to_buffer(100, 12);
        (0..100).map(|x| buf[(x, 1)].symbol()).collect()
    };

    assert!(!status_row(&mut state).contains("expanded"));

    // Pressing 'e' with zero mods must still enable global expand_mods and
    // light up the status bar badge.
    state.execute(TuiCommand::ToggleExpandAllMods);
    assert_eq!(state.expand_mods, Some(true));
    assert!(
        status_row(&mut state).contains("expanded unified diff"),
        "status bar must display 'expanded unified diff' when toggled on with zero mods: {}",
        status_row(&mut state)
    );
    assert!(
        !status_row(&mut state).contains("unified diff · expanded"),
        "status bar must not display legacy split badges: {}",
        status_row(&mut state)
    );

    // Pressing 'e' again toggles it back off and clears the badge.
    state.execute(TuiCommand::ToggleExpandAllMods);
    assert_eq!(state.expand_mods, Some(false));
    assert!(!status_row(&mut state).contains("expanded"));
}

#[test]
fn test_with_expand_mods_and_raw_diff_toggle_preserves_option_bool() {
    let diff = r#"diff --git a/test.rs b/test.rs
--- a/test.rs
+++ b/test.rs
@@ -1,5 +1,5 @@
 fn main() {
-    let a = 1;
+    let a = 10;
     let mid = 2;
-    let b = 3;
+    let b = 30;
 }
"#;
    let mut state = AppState::new(
        run_pipeline_full(diff, None, None, PipelineOptions::default()),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    )
    .with_expand_mods(Some(true));

    assert_eq!(state.expand_mods, Some(true));
    assert_eq!(state.expanded_mods.len(), 2);

    // Flat rows should contain expanded mod rows
    let del_rows: Vec<_> = state
        .flat
        .iter()
        .filter(|fr| fr.mod_side() == Some(diffuse_core::ModSide::Del))
        .collect();
    let add_rows: Vec<_> = state
        .flat
        .iter()
        .filter(|fr| fr.mod_side() == Some(diffuse_core::ModSide::Add))
        .collect();
    assert_eq!(del_rows.len(), 2);
    assert_eq!(add_rows.len(), 2);

    // Toggle raw diff [R] -> switches to raw unified diff mode
    state.toggle_raw_diff();
    assert!(state.raw_diff);
    // Crucial requirement: switching to raw diff does NOT reset expand_mods to
    // None, but keeps Some(true)
    assert_eq!(state.expand_mods, Some(true));

    // Toggle back from raw diff [R] -> restores visual mode
    state.toggle_raw_diff();
    assert!(!state.raw_diff);
    assert_eq!(state.expand_mods, Some(true));
    assert_eq!(state.expanded_mods.len(), 2);

    // Toggle expand all mods [e] -> collapses all
    state.toggle_expand_all_mods();
    assert_eq!(state.expand_mods, Some(false));
    assert_eq!(state.expanded_mods.len(), 0);

    // Toggle raw diff again from collapsed state
    state.toggle_raw_diff();
    assert!(state.raw_diff);
    assert_eq!(state.expand_mods, Some(false));

    // Toggle back from raw diff
    state.toggle_raw_diff();
    assert!(!state.raw_diff);
    assert_eq!(state.expand_mods, Some(false));
    assert_eq!(state.expanded_mods.len(), 0);
}

#[test]
fn test_append_file_auto_expands_when_expand_mods_some_true() {
    let diff1 = r#"diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,3 +1,3 @@
 fn main() {
-    let a = 1;
+    let a = 10;
 }
"#;
    let diff2 = r#"diff --git a/b.rs b/b.rs
--- a/b.rs
+++ b/b.rs
@@ -1,3 +1,3 @@
 fn main() {
-    let b = 2;
+    let b = 20;
 }
"#;
    let out1 = run_pipeline_full(diff1, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        out1,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    )
    .with_expand_mods(Some(true));

    assert_eq!(state.expanded_mods.len(), 1);

    // Stream/append second file
    let out2 = run_pipeline_full(diff2, None, None, PipelineOptions::default());
    let file2 = out2.files.into_iter().next().unwrap();
    state.append_file(file2);

    // File 2's mod row should have been auto-expanded into expanded_mods
    assert_eq!(state.expanded_mods.len(), 2);
}

#[test]
fn test_side_by_side_toggle_preserves_expanded_mods_state() {
    let diff = "diff --git a/test.rs b/test.rs\n--- a/test.rs\n+++ b/test.rs\n@@ -1,3 +1,3 @@\n fn main() {\n-    let a = 1;\n+    let a = 10;\n }\n";
    let output = run_pipeline_full(diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        output,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    )
    .with_expand_mods(Some(true));

    assert_eq!(state.expanded_mods.len(), 1);
    assert!(state.flat.iter().any(|r| r.is_expanded_mod()));

    let mod_row = state
        .flat
        .iter()
        .find_map(|fr| {
            state
                .row_of(fr)
                .filter(|r| r.kind == crate::core::parse::RowKind::Mod)
        })
        .unwrap()
        .clone();

    // 1. Toggle to split mode
    state.toggle_side_by_side();
    assert!(state.side_by_side);
    assert_eq!(state.expanded_mods.len(), 1);
    assert!(!state.flat.iter().any(|r| r.is_expanded_mod()));
    assert!(!state.is_mod_expanded(0, &mod_row));

    // 2. Shortcuts in split mode are no-ops
    state.toggle_expand_all_mods();
    assert_eq!(state.expanded_mods.len(), 1);
    assert!(!state.flat.iter().any(|r| r.is_expanded_mod()));

    state.toggle_current_mod_row();
    assert_eq!(state.expanded_mods.len(), 1);
    assert!(!state.flat.iter().any(|r| r.is_expanded_mod()));

    // 3. Toggle back to unified mode
    state.toggle_side_by_side();
    assert!(!state.side_by_side);
    assert_eq!(state.expanded_mods.len(), 1);
    assert!(state.flat.iter().any(|r| r.is_expanded_mod()));
    assert!(state.is_mod_expanded(0, &mod_row));
}

#[test]
fn test_side_by_side_and_expand_mods_initialization_order() {
    let diff = "diff --git a/test.rs b/test.rs\n--- a/test.rs\n+++ b/test.rs\n@@ -1,3 +1,3 @@\n fn main() {\n-    let a = 1;\n+    let a = 10;\n }\n";

    // Order 1: with_expand_mods then with_side_by_side
    let out1 = run_pipeline_full(diff, None, None, PipelineOptions::default());
    let state1 = AppState::new(
        out1,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    )
    .with_expand_mods(Some(true))
    .with_side_by_side(true);

    assert!(state1.side_by_side);
    assert_eq!(state1.expanded_mods.len(), 1);
    assert!(!state1.flat.iter().any(|r| r.is_expanded_mod()));

    // Order 2: with_side_by_side then with_expand_mods
    let out2 = run_pipeline_full(diff, None, None, PipelineOptions::default());
    let state2 = AppState::new(
        out2,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    )
    .with_side_by_side(true)
    .with_expand_mods(Some(true));

    assert!(state2.side_by_side);
    assert_eq!(state2.expanded_mods.len(), 1);
    assert!(!state2.flat.iter().any(|r| r.is_expanded_mod()));
}

#[test]
fn test_adapt_side_by_side_to_width() {
    let diff = "diff --git a/test.rs b/test.rs\n--- a/test.rs\n+++ b/test.rs\n@@ -1,3 +1,3 @@\n fn main() {\n-    let a = 1;\n+    let a = 10;\n }\n";
    let out = run_pipeline_full(diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        out,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    )
    .with_explicit_side_by_side(None);

    assert!(!state.side_by_side);
    assert_eq!(state.explicit_side_by_side, None);

    // Auto adapts to wide (200 cols >= 184) -> side_by_side true
    state.adapt_side_by_side_to_width(200);
    assert!(state.side_by_side);
    assert_eq!(state.explicit_side_by_side, None);

    // Redundant adapt with same wide width is a no-op
    state.adapt_side_by_side_to_width(200);
    assert!(state.side_by_side);

    // Auto adapts to narrow (183 cols < 184: cannot fit file pane + two 80-col
    // split panes) -> side_by_side false
    state.adapt_side_by_side_to_width(183);
    assert!(!state.side_by_side);
    assert_eq!(state.explicit_side_by_side, None);

    // Auto adapts to boundary wide (184 cols) -> side_by_side true
    state.adapt_side_by_side_to_width(184);
    assert!(state.side_by_side);

    // Auto adapts back to narrow (100 cols) -> side_by_side false
    state.adapt_side_by_side_to_width(100);
    assert!(!state.side_by_side);
    assert_eq!(state.explicit_side_by_side, None);

    // Redundant adapt with same narrow width is a no-op
    state.adapt_side_by_side_to_width(100);
    assert!(!state.side_by_side);

    // Toggle via in-TUI shortcut: locks explicit preference!
    state.toggle_side_by_side();
    assert!(state.side_by_side);
    assert_eq!(state.explicit_side_by_side, Some(true));

    // When explicit, adapt_side_by_side_to_width does NOT override
    state.adapt_side_by_side_to_width(100);
    assert!(state.side_by_side);
    assert_eq!(state.explicit_side_by_side, Some(true));

    state.toggle_side_by_side();
    assert!(!state.side_by_side);
    assert_eq!(state.explicit_side_by_side, Some(false));

    state.adapt_side_by_side_to_width(200);
    assert!(!state.side_by_side);
    assert_eq!(state.explicit_side_by_side, Some(false));

    // with_explicit_side_by_side(Some(true))
    let explicit_split = state.with_explicit_side_by_side(Some(true));
    assert!(explicit_split.side_by_side);
    assert_eq!(explicit_split.explicit_side_by_side, Some(true));
}

#[test]
fn test_raw_diff_suppresses_side_by_side_and_restores() {
    let diff = r#"diff --git a/test.rs b/test.rs
--- a/test.rs
+++ b/test.rs
@@ -1,3 +1,3 @@
 fn main() {
-    let a = 1;
+    let a = 10;
 }
"#;
    let mut state = AppState::new(
        run_pipeline_full(diff, None, None, PipelineOptions::default()),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    )
    .with_side_by_side(true);

    assert!(state.side_by_side);
    assert!(state.is_side_by_side());

    // Toggle raw diff [R] -> suppresses side_by_side layout
    state.toggle_raw_diff();
    assert!(state.raw_diff);
    assert!(state.side_by_side);
    assert!(!state.is_side_by_side());

    // Toggle side_by_side while in raw diff is a no-op
    state.toggle_side_by_side();
    assert!(state.raw_diff);
    assert!(!state.is_side_by_side());

    // Toggle raw diff back -> side_by_side layout is restored
    state.toggle_raw_diff();
    assert!(!state.raw_diff);
    assert!(state.side_by_side);
    assert!(state.is_side_by_side());
}

#[test]
fn test_projection_suppresses_mod_expansion_query_populate_and_collapsed_search() {
    let diff = "\
diff --git a/added.rs b/added.rs
new file mode 100644
--- /dev/null
+++ b/added.rs
@@ -0,0 +1 @@
+let added_only = 1;
diff --git a/mod.rs b/mod.rs
--- a/mod.rs
+++ b/mod.rs
@@ -1,3 +1,3 @@
 fn main() {
-    let needle = old_value;
+    let needle = new_value;
 }
";
    let mut state = AppState::new(
        run_pipeline_full(diff, None, None, PipelineOptions::default()),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    )
    .with_side_by_side(false);

    let mod_row = state.base_output.files[1].hunks[0]
        .rows
        .iter()
        .find(|r| r.kind == crate::core::parse::RowKind::Mod)
        .expect("mod.rs must contain a Mod row")
        .clone();

    state.expand_all_mods();
    assert!(state.is_mod_expanded(1, &mod_row));

    // Side-by-side and raw diff suppress is_mod_expanded.
    state.side_by_side = true;
    assert!(!state.is_mod_expanded(1, &mod_row));
    state.side_by_side = false;
    state.raw_diff = true;
    assert!(!state.is_mod_expanded(1, &mod_row));
    state.raw_diff = false;

    // ProjectLeft drops added.rs so mod.rs shifts to index 0 in active_output.
    state.set_projection_mode(crate::types::ProjectionMode::Left);
    assert_eq!(state.active_output().files.len(), 1);
    assert!(!state.is_mod_expanded(1, &mod_row));

    // populate_all_expanded_mods while in ProjectLeft must index base_output
    // (fi = 1), not active_output (fi = 0).
    state.expanded_mods.clear();
    state.populate_all_expanded_mods();
    assert_eq!(state.expanded_mods.len(), 1);
    assert!(
        state
            .expanded_mods
            .contains(&crate::types::ModRowKey::new(1, &mod_row)),
        "expected ModRowKey keyed to base_output fi=1, got {:?}",
        state.expanded_mods
    );

    // Collapsed-file search in ProjectLeft must use unexpanded flat rows.
    state.collapsed_files.insert(0);
    state.start_search(crate::app::SearchDirection::Forward);
    state.handle_search_prompt_paste("needle");
    state.confirm_search_prompt();
    assert_eq!(
        state.search.as_ref().unwrap().matches.len(),
        1,
        "expected 1 unexpanded match: {:?}",
        state.search.as_ref().unwrap().matches
    );
    state.on_file_loaded_for_search(0);
    assert_eq!(
        state.search.as_ref().unwrap().matches.len(),
        1,
        "expected 1 unexpanded file match: {:?}",
        state.search.as_ref().unwrap().matches
    );
    state.cancel_search();
    state.collapsed_files.clear();

    // ProjectRight also suppresses is_mod_expanded.
    state.set_projection_mode(crate::types::ProjectionMode::Right);
    assert!(!state.is_mod_expanded(1, &mod_row));

    // Returning to Unified restores expansion of file 1's Mod row.
    state.set_projection_mode(crate::types::ProjectionMode::Unified);
    assert!(state.is_mod_expanded(1, &mod_row));
    assert!(state.flat.iter().any(|r| r.is_expanded_mod()));
}
