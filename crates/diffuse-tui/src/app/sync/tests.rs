use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::{
    app::{AppState, temp_notes_path},
    core::{
        PipelineOptions,
        streaming::stream_diff_pipeline,
        wire::{OutputFile, PipelineOutput},
    },
};
#[test]
fn test_incremental_file_append_and_streaming_navigation() {
    let diff = "diff --git a/file1.rs b/file1.rs\n--- a/file1.rs\n+++ b/file1.rs\n@@ -1,1 +1,1 @@\n-fn one() {}\n+fn one_mod() {}\ndiff --git a/file2.rs b/file2.rs\n--- a/file2.rs\n+++ b/file2.rs\n@@ -1,1 +1,1 @@\n-fn two() {}\n+fn two_mod() {}\n";
    let new_content = [
        (PathBuf::from("file1.rs"), "fn one_mod() {}\n".to_string()),
        (PathBuf::from("file2.rs"), "fn two_mod() {}\n".to_string()),
    ]
    .into_iter()
    .collect();

    let consumer = stream_diff_pipeline(
        diff,
        Some(new_content),
        None,
        PipelineOptions::default(),
        Some(2),
    );

    let initial_output = PipelineOutput {
        files: Vec::new(),
        branch: "main".into(),
        untracked_skipped: Vec::new(),
    };

    let mut state = AppState::new(
        initial_output,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.is_streaming = true;
    assert_eq!(state.base_output.files.len(), 0);

    let files: Vec<OutputFile> = consumer.collect();
    assert_eq!(files.len(), 2);

    // Ingest file 0
    state.append_file(files[0].clone());
    assert_eq!(state.base_output.files.len(), 1);
    assert_eq!(state.current_file_idx(), 0);
    assert_eq!(state.base_output.files[0].path, Path::new("file1.rs"));

    // Ingest file 1
    state.append_file(files[1].clone());
    assert_eq!(state.base_output.files.len(), 2);
    assert_eq!(state.base_output.files[1].path, Path::new("file2.rs"));

    // Navigate to next file
    state.next_file();
    assert_eq!(state.current_file_idx(), 1);
    assert_eq!(state.current_file().unwrap().path, Path::new("file2.rs"));

    // Navigate to prev file
    state.prev_file();
    assert_eq!(state.current_file_idx(), 0);
    assert_eq!(state.current_file().unwrap().path, Path::new("file1.rs"));
}

#[test]
fn test_streaming_append_file_multi_hunk_with_gap() {
    let wire_path = Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/golden/diffuse-2026-08/expect/wire.jsonl"
    ));
    let Ok(jsonl_str) = fs::read_to_string(wire_path) else {
        return;
    };
    let files = crate::core::wire::jsonl::decode_jsonl_str(&jsonl_str).unwrap();
    let output = PipelineOutput {
        files,
        branch: String::new(),
        untracked_skipped: vec![],
    };

    // Simulate streaming: start with empty AppState and append files one by one
    let mut empty_output = output.clone();
    empty_output.files.clear();
    let mut state = AppState::new(
        empty_output,
        "diffuse".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    for file in output.files {
        state.append_file(file);
    }

    // Find PLAN.md file index
    let fi = state
        .base_output
        .files
        .iter()
        .position(|f| f.path.to_string_lossy().contains("PLAN.md"))
        .expect("PLAN.md must exist");

    // Jump to PLAN.md
    let plan_file_row = state
        .flat
        .iter()
        .position(|fr| fr.file_idx == fi && fr.is_file_header())
        .expect("file header row for PLAN.md");
    state.jump_to_row(plan_file_row, false);

    let plan_hunks: Vec<_> = state
        .hunk_starts
        .iter()
        .filter(|hs| hs.file == fi)
        .collect();
    assert_eq!(
        plan_hunks.len(),
        state.base_output.files[fi].hunks.len(),
        "streaming append_file must register hunk starts for all hunks in PLAN.md"
    );

    let frame = state.render_frame(140, 40);
    assert!(
        frame.contains("──── 1/"),
        "streaming render must contain H1 divider"
    );
    assert!(
        frame.contains("──── 2/"),
        "streaming render must contain H2 divider"
    );
}

#[test]
fn test_reset_for_streaming_reload() {
    let diff = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,2 @@\n-fn one() {}\n+fn one_mod() {}\n";
    let new_content = [(PathBuf::from("a.rs"), "fn one_mod() {}\n".to_string())]
        .into_iter()
        .collect();
    let out = crate::core::pipeline::run_pipeline_full(
        diff,
        Some(new_content),
        None,
        PipelineOptions::default(),
    );
    let mut state = AppState::new(
        out,
        "test".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    assert_eq!(state.base_output.files.len(), 1);
    assert!(!state.flat.is_empty());
    assert!(!state.hunk_starts.is_empty());

    state.reset_for_streaming_reload();

    assert!(state.base_output.files.is_empty());
    assert!(state.flat.is_empty());
    assert!(state.hunk_starts.is_empty());
    assert!(state.hunk_meta.is_empty());
    assert!(state.collapsed_files.is_empty());
    assert_eq!(state.row_idx, 0);
    assert_eq!(state.vis_line, 0);
    assert_eq!(state.scroll, 0);
    assert_eq!(state.col_offset, 0);
    assert!(state.is_streaming);
    assert!(state.last_stream_activity.is_some());
}

#[test]
fn test_reload_files_preserves_cursor_and_screen_position() {
    let diff = "diff --git a/file1.rs b/file1.rs\n--- a/file1.rs\n+++ b/file1.rs\n@@ -1,1 +1,1 @@\n-fn one() {}\n+fn one_mod() {}\ndiff --git a/file2.rs b/file2.rs\n--- a/file2.rs\n+++ b/file2.rs\n@@ -1,1 +1,1 @@\n-fn two() {}\n+fn two_mod() {}\n";
    let new_content = [
        (PathBuf::from("file1.rs"), "fn one_mod() {}\n".to_string()),
        (PathBuf::from("file2.rs"), "fn two_mod() {}\n".to_string()),
    ]
    .into_iter()
    .collect();

    let out = crate::core::pipeline::run_pipeline_full(
        diff,
        Some(new_content),
        None,
        PipelineOptions::default(),
    );
    let mut state = AppState::new(
        out,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.viewport_height = 3;
    state.terminal_width = 80;
    state.last_content_width = 80;

    // Navigate to file2.rs and set cursor and scroll
    state.next_file();
    assert_eq!(state.current_file().unwrap().path, Path::new("file2.rs"));
    state.scroll = 2; // Simulate being scrolled down 2 lines

    let snapshot = state.capture_cursor_snapshot();
    assert_eq!(snapshot.file_path, Path::new("file2.rs"));

    // Simulate reloading file1.rs only
    let updated_file1_diff = "diff --git a/file1.rs b/file1.rs\n--- a/file1.rs\n+++ b/file1.rs\n@@ -1,1 +1,1 @@\n-fn one() {}\n+fn one_v2() {}\n";
    let updated_file1_content = [(PathBuf::from("file1.rs"), "fn one_v2() {}\n".to_string())]
        .into_iter()
        .collect();
    let updated_out = crate::core::pipeline::run_pipeline_full(
        updated_file1_diff,
        Some(updated_file1_content),
        None,
        PipelineOptions::default(),
    );

    state.reload_files(updated_out.files, &[PathBuf::from("file1.rs")]);

    // Cursor must still be on file2.rs at the same screen Y position!
    assert_eq!(state.current_file().unwrap().path, Path::new("file2.rs"));
    let current_screen_y = state.cursor_visual_line().saturating_sub(state.scroll);
    assert_eq!(
        current_screen_y, snapshot.screen_y,
        "screen Y position must be preserved after reload"
    );
}

#[test]
fn test_replace_or_insert_file_preserves_cursor() {
    let diff = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,2 @@\n-fn one() {}\n+fn one_mod() {}\n";
    let new_content = [(PathBuf::from("a.rs"), "fn one_mod() {}\n".to_string())]
        .into_iter()
        .collect();
    let out = crate::core::pipeline::run_pipeline_full(
        diff,
        Some(new_content),
        None,
        PipelineOptions::default(),
    );
    let mut state = AppState::new(
        out,
        "test".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.row_idx = 1;
    let snapshot = state.capture_cursor_snapshot();

    // Replace file in-place
    let same_file = state.base_output.files[0].clone();
    state.replace_or_insert_file(same_file, &snapshot);
    assert_eq!(state.row_idx, 1);
    assert_eq!(state.base_output.files.len(), 1);
}

#[test]
fn test_reload_insert_remove_retain_and_on_demand_preserve_tree_order_and_indices() {
    use std::collections::HashSet;

    let make_file = |path: &str, status: crate::core::parse::FileStatus| OutputFile {
        path: PathBuf::from(path),
        status,
        ..OutputFile::default()
    };

    // Start with a file inside a directory, then slot a root file ahead via
    // replace_or_insert_file and verify files-first ordering + index shifting.
    let initial = PipelineOutput {
        files: vec![
            make_file("dir/sub/z.rs", crate::core::parse::FileStatus::Modified),
            make_file("dir/a.rs", crate::core::parse::FileStatus::Modified),
        ],
        branch: "main".into(),
        untracked_skipped: Vec::new(),
    };
    let mut state = AppState::new(
        initial,
        "test".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    // Initial from_spec sorts files-first: dir/a.rs before dir/sub/z.rs.
    let paths = |s: &AppState| -> Vec<String> {
        s.base_output
            .files
            .iter()
            .map(|f| f.path.to_string_lossy().into_owned())
            .collect()
    };
    assert_eq!(paths(&state), vec!["dir/a.rs", "dir/sub/z.rs"]);

    state.collapsed_files.insert(1); // dir/sub/z.rs
    state.loading_files.insert(1);
    state.auto_scroll_on_load = Some((1, 0, 0));
    state.file_browser_last_synced_file = Some(1);

    let snap = state.capture_cursor_snapshot();
    state.replace_or_insert_file(
        make_file("README.md", crate::core::parse::FileStatus::Modified),
        &snap,
    );
    assert_eq!(paths(&state), vec!["README.md", "dir/a.rs", "dir/sub/z.rs"]);
    assert!(state.collapsed_files.contains(&2));
    assert!(state.loading_files.contains(&2));
    assert_eq!(state.auto_scroll_on_load, Some((2, 0, 0)));
    assert_eq!(state.file_browser_last_synced_file, Some(2));

    // Async on-demand expand arriving with the old pre-insert index `1` still
    // resolves by path to live index `2`.
    state.finish_on_demand_expand(
        1,
        make_file("dir/sub/z.rs", crate::core::parse::FileStatus::Modified),
    );
    assert!(!state.loading_files.contains(&2));
    assert_eq!(state.base_output.files[2].path, Path::new("dir/sub/z.rs"));

    // reload_files inserts a root file and removes dir/a.rs, shifting indices.
    state.collapsed_files.insert(2);
    state.file_browser_last_synced_file = Some(2);
    state.reload_files(
        vec![make_file(
            "AGENTS.md",
            crate::core::parse::FileStatus::Untracked,
        )],
        &[PathBuf::from("AGENTS.md"), PathBuf::from("dir/a.rs")],
    );
    assert_eq!(
        paths(&state),
        vec!["AGENTS.md", "README.md", "dir/sub/z.rs"]
    );
    assert!(
        state.collapsed_files.contains(&0),
        "newly inserted untracked file collapses by default"
    );
    assert!(
        state.collapsed_files.contains(&2),
        "dir/sub/z.rs collapsed state remains attached after insert+remove"
    );

    // retain_files_preserving_snapshot drops AGENTS.md and shifts remaining
    // indices.
    let snap2 = state.capture_cursor_snapshot();
    let seen: HashSet<PathBuf> = ["README.md", "dir/sub/z.rs"]
        .into_iter()
        .map(PathBuf::from)
        .collect();
    state.retain_files_preserving_snapshot(&seen, &snap2);
    assert_eq!(paths(&state), vec!["README.md", "dir/sub/z.rs"]);
    assert!(state.collapsed_files.contains(&1));

    // Full reload sorts incoming pipeline output in files-first tree order and
    // preserves collapsed state by path.
    state.reload(PipelineOutput {
        files: vec![
            make_file("dir/sub/z.rs", crate::core::parse::FileStatus::Modified),
            make_file("README.md", crate::core::parse::FileStatus::Modified),
        ],
        branch: "main".into(),
        untracked_skipped: Vec::new(),
    });
    assert_eq!(paths(&state), vec!["README.md", "dir/sub/z.rs"]);
    assert!(state.collapsed_files.contains(&1));
}
