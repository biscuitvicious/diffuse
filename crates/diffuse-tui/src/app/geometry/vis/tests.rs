use std::{collections::HashMap, path::PathBuf};

use super::*;
use crate::{
    app::{AppState, temp_notes_path},
    core::{
        PipelineOptions,
        merge::RunKind,
        parse::RowKind,
        pipeline::run_pipeline_full,
        wire::{OutputRun, PipelineOutput},
    },
    view::{truncate_pad, visible_width},
};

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
    run_pipeline_full(
        diff,
        Some(new_content),
        Some(old_content),
        PipelineOptions::default(),
    )
}

fn sample_output_two_hunks() -> PipelineOutput {
    let diff = "diff --git a/foo.rs b/foo.rs\n--- a/foo.rs\n+++ b/foo.rs\n@@ -1,3 +1,4 @@\n fn a() {\n+    let x = 1;\n     return 1;\n }\n@@ -30,3 +31,4 @@ fn b() {\n fn b() {\n+    let y = 2;\n     return 2;\n }\n";
    let mut old_lines = vec![
        "fn a() {".to_string(),
        "    return 1;".to_string(),
        "}".to_string(),
    ];
    for i in 4..=29 {
        old_lines.push(format!("    // filler {i}"));
    }
    old_lines.push("fn b() {".to_string());
    old_lines.push("    return 2;".to_string());
    old_lines.push("}".to_string());
    let mut new_lines = vec![
        "fn a() {".to_string(),
        "    let x = 1;".to_string(),
        "    return 1;".to_string(),
        "}".to_string(),
    ];
    for i in 5..=30 {
        new_lines.push(format!("    // filler {i}"));
    }
    new_lines.push("fn b() {".to_string());
    new_lines.push("    let y = 2;".to_string());
    new_lines.push("    return 2;".to_string());
    new_lines.push("}".to_string());
    let new_content = [(PathBuf::from("foo.rs"), new_lines.join("\n") + "\n")]
        .into_iter()
        .collect();
    let old_content = [(PathBuf::from("foo.rs"), old_lines.join("\n") + "\n")]
        .into_iter()
        .collect();
    run_pipeline_full(
        diff,
        Some(new_content),
        Some(old_content),
        PipelineOptions::default(),
    )
}

#[test]
fn test_word_wrap_and_visual_subline_navigation() {
    let mut out = sample_output();
    // Add a very long line to file 0 (row 1 in diff, not the hunk divider row)
    out.files[0].hunks[0].rows[1].runs = vec![OutputRun::new(RunKind::Ctx, "A".repeat(150))];
    let mut state = AppState::new(
        out,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.row_idx = 2;
    // content_width = 80 - 1 (sb) = 79. text_cols = 79 - 6 = 73.
    // 150 chars -> 3 segments (73 + 73 + 4).
    let seg_count = state.row_seg_count(state.row_idx, 79);
    assert_eq!(seg_count, 3, "150 chars should produce 3 visual segments");

    state.last_content_width = 79;
    state.vis_line = 0;

    // move_down advances vis_line within row
    state.move_down();
    assert_eq!(state.vis_line, 1);
    state.move_down();
    assert_eq!(state.vis_line, 2);

    // next move_down moves to next row and resets vis_line
    let start_row = state.row_idx;
    state.move_down();
    assert_eq!(state.row_idx, start_row + 1);
    assert_eq!(state.vis_line, 0);

    // move_up moves back to previous row and lands on its last visual segment
    state.move_up();
    assert_eq!(state.row_idx, start_row);
    assert_eq!(state.vis_line, 2);
}

#[test]
fn test_emoji_and_wide_char_visual_width() {
    assert_eq!(visible_width("🦀"), 2);
    assert_eq!(visible_width("\x1b[38;5;120m🦀\x1b[0m"), 2);
    assert_eq!(visible_width("hello 🦀 world"), 14);

    let padded = truncate_pad("🦀", 4);
    assert_eq!(visible_width(&padded), 4);
}

#[test]
fn test_raw_diff_word_wrap_and_marker() {
    let diff = r#"diff --git a/long.rs b/long.rs
index 1111111..2222222 100644
--- a/long.rs
+++ b/long.rs
@@ -1,1 +1,1 @@
-short
+very long line with extensive description that spans well beyond typical width boundaries and needs multiple visual wraps to fit comfortably
"#;
    let new_content: HashMap<PathBuf, String> = [(
            PathBuf::from("long.rs"),
            "very long line with extensive description that spans well beyond typical width boundaries and needs multiple visual wraps to fit comfortably\n".to_string(),
        )]
        .into_iter()
        .collect();

    let out = run_pipeline_full(diff, Some(new_content), None, PipelineOptions::default());
    let mut state = AppState::new(
        out,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.toggle_raw_diff();
    assert!(state.raw_diff);

    // Find addition row
    let add_row = state
        .flat
        .iter()
        .position(|r| state.row_of(r).is_some_and(|row| row.kind == RowKind::Add))
        .unwrap();
    state.row_idx = add_row;

    // Content width 50 (scrollbar at 49, text cols = 48)
    let seg_count = state.row_seg_count(state.row_idx, 49);
    assert!(
        seg_count >= 3,
        "long line should produce 3+ visual segments in raw mode"
    );

    let frame = state.render_frame(50, 20);
    let raw_line = frame
        .lines()
        .find(|l| crate::render::ansi::strip_ansi(l).contains("+very long line"))
        .expect("segment 0 must start with gutter line number and + marker followed by green text");
    assert!(
        raw_line.contains("\x1b[38;5;120m"),
        "marker and text must render green: {raw_line:?}"
    );
    let render_gutter =
        " ".repeat(EXPAND_GUTTER_WIDTH + crate::render::gutter_width(state.new_line_num.width));
    assert!(
        frame.contains(&format!("\x1b[38;5;242m{render_gutter}\x1b[38;5;120m")),
        "continuation segments must start with gutter and green foreground"
    );
}

#[test]
fn test_render_frame_lines_do_not_overflow_width() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    for width in [40, 60, 80, 100, 120] {
        for height in [15, 24, 30, 40] {
            let frame = state.render_frame(width, height);
            for line in frame.lines() {
                let vis = visible_width(line);
                assert!(
                    vis <= width,
                    "line visible width {vis} exceeds terminal width {width}: {line:?}"
                );
            }
        }
    }
}

#[test]
fn test_current_line_highlight_covers_gutter() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    // Context row selected (row 1, vis_line 1 following the hunk divider at
    // vis_line 0)
    state.row_idx = 1;
    state.vis_line = 1;
    let frame_ctx = state.render_frame(80, 24);
    assert!(
        frame_ctx.contains("\x1b[48;5;237m\x1b[38;5;"),
        "selected context row must start with cursor background before the gutter numbers"
    );

    // Unselected addition row starts with addition background before the gutter
    // expand column / numbers
    assert!(
        frame_ctx.contains("\x1b[48;2;28;50;30m\x1b[38;5;"),
        "addition row must start with green tint before gutter numbers"
    );
}

#[test]
fn test_file_header_wrapping_seg_count() {
    let mut out = sample_output();
    out.files[0].path =
        PathBuf::from("crates/diffuse-core/src/very/long/nested/path/to/my_file.rs");
    let state = AppState::new(
        out,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    let header_idx = 0;
    assert!(state.flat[header_idx].is_file_header());

    // At 120 width, fits in 1 visual line
    let seg120 = state.row_seg_count(header_idx, 120);
    assert_eq!(seg120, 1);

    // At 30 width, wraps into multiple visual lines
    let seg30 = state.row_seg_count(header_idx, 30);
    assert!(
        seg30 >= 3,
        "long file header at width 30 must wrap into multiple segments, got {seg30}"
    );

    let (_starts, counts, seg_counts, total_vis) = state.visual_geometry(30);
    assert_eq!(seg_counts[0], seg30);
    assert_eq!(counts[0], seg30);
    assert!(total_vis >= seg30);
}

#[test]
fn test_wrapped_line_never_overflows_scrollbar_gutter() {
    let diff = r#"diff --git a/render.txt b/render.txt
--- a/render.txt
+++ b/render.txt
@@ -4316,1 +3320,1 @@
-{48;5;22}{38;5;151}4316 {38;5;120}+{39}{23}{48;5;22}		{48;5;22}{48;5;22}{38;5;150}// the tokens stay in one coordinate space. Wholesale mods yield the{39}{48;5;22}{48;5;22}{0}
+{48;5;22}{38;5;151}3320 {38;5;120}+{39}{23}{48;5;22}		{48;5;22}{48;5;22}{38;5;150}// the tokens stay in one coordinate space. Wholesale mods yield the{39}{48;5;22}{48;5;22}{0}
"#;
    let old_line = "{48;5;22}{38;5;151}4316 {38;5;120}+{39}{23}{48;5;22}\t\t{48;5;22}{48;5;22}{38;5;150}// the tokens stay in one coordinate space. Wholesale mods yield the{39}{48;5;22}{48;5;22}{0}\n";
    let new_line = "{48;5;22}{38;5;151}3320 {38;5;120}+{39}{23}{48;5;22}\t\t{48;5;22}{48;5;22}{38;5;150}// the tokens stay in one coordinate space. Wholesale mods yield the{39}{48;5;22}{48;5;22}{0}\n";

    let old_content = [(PathBuf::from("render.txt"), old_line.to_string())]
        .into_iter()
        .collect();
    let new_content = [(PathBuf::from("render.txt"), new_line.to_string())]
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
        "repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    let (grid_lines, has_sb, _thumb_off, _thumb_size, cw) =
        state.render_diff_viewport_lines(50, 10, 10);
    assert!(has_sb);
    assert_eq!(cw, 49);

    for (i, line) in grid_lines.iter().enumerate() {
        assert!(
            !line.to_string().contains('\t'),
            "grid line {i} must never contain raw tab characters"
        );
    }

    let frame = state.render_frame(50, 15);
    for (i, row) in frame.lines().enumerate() {
        println!("row {i}: vw={}, content={:?}", visible_width(row), row);
        assert!(
            !row.contains('\t'),
            "frame row {i} must never contain raw tab characters"
        );
        assert!(
            visible_width(row) <= 50,
            "frame row {i} must never exceed terminal width 50"
        );
    }
}

#[test]
fn test_line_num_tracking_and_collapsible_gutter_boundaries() {
    use crate::types::LineNumTracking;

    let track = LineNumTracking::new(42, 2);
    assert_eq!(track.max_num, 42);
    assert_eq!(track.width, 2);
    assert_eq!(LineNumTracking::default(), LineNumTracking::new(0, 0));

    let mut state = AppState::new(
        sample_output_two_hunks(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    // Initial state: None (auto)
    state.old_line_num = LineNumTracking::new(50, 2);
    state.new_line_num = LineNumTracking::new(50, 2);
    assert_eq!(state.show_old_line_gutter, None);

    // expanded_gutter_w = 1 + 1 + 2 + 1 + 2 + 2 = 9
    // Auto threshold 100 diff content cols requires content_width - 9 >= 100 ->
    // content_width >= 109
    assert!(!state.is_old_line_gutter_active(108));
    assert_eq!(state.gutter_width_for(108), 6); // 1 + 1 + 2 + 2
    assert!(state.is_old_line_gutter_active(109));
    assert_eq!(state.gutter_width_for(109), 9);

    // On narrow screen / phone (e.g. 48 cols), auto is inactive
    assert!(!state.is_old_line_gutter_active(48));
    assert_eq!(state.gutter_width_for(48), 6);

    // Forced on: Some(true) forces active even on narrow screen / phone (48
    // cols)
    state.show_old_line_gutter = Some(true);
    assert!(state.is_old_line_gutter_active(48));
    assert_eq!(state.gutter_width_for(48), 9);

    // Forced off: Some(false) forces inactive even on wide screen (200 cols)
    state.show_old_line_gutter = Some(false);
    assert!(!state.is_old_line_gutter_active(200));
    assert_eq!(state.gutter_width_for(200), 6);

    // If old_line_num.width is 0, never active even if forced on
    state.show_old_line_gutter = Some(true);
    state.old_line_num = LineNumTracking::new(0, 0);
    assert!(!state.is_old_line_gutter_active(200));
    assert_eq!(state.gutter_width_for(200), 6);
}

#[test]
fn test_side_by_side_geometry_and_wrapping() {
    let output = sample_output();
    let mut state = AppState::new(
        output,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    assert!(!state.side_by_side);

    let cw = 80;
    let unified_geo = state.cached_geometry(cw);

    // Switch to side-by-side mode
    state.side_by_side = true;
    state.bump_content();

    let split_geo = state.cached_geometry(cw);
    assert!(split_geo.side_by_side);

    // Prefix sum monotone continuity: starts[i+1] == starts[i] + counts[i]
    for i in 0..split_geo.starts.len().saturating_sub(1) {
        assert_eq!(
            split_geo.starts[i + 1],
            split_geo.starts[i] + split_geo.counts[i],
            "monotone continuity failed at row {i}"
        );
    }
    if let Some(&last_start) = split_geo.starts.last()
        && let Some(&last_count) = split_geo.counts.last()
    {
        assert_eq!(split_geo.total_vis_lines, last_start + last_count);
    }

    // Geometry cache invalidates when toggling side_by_side
    state.side_by_side = false;
    let geo_back = state.cached_geometry(cw);
    assert!(!geo_back.side_by_side);
    assert_eq!(geo_back.total_vis_lines, unified_geo.total_vis_lines);

    // Consecutive hits share the exact same Arc allocation (zero deep-clone)
    let geo_hit = state.cached_geometry(cw);
    assert!(std::sync::Arc::ptr_eq(&geo_back, &geo_hit));
}

#[test]
fn test_intrinsic_widths_cache_matches_visual_geometry_across_modes_and_resizes() {
    let diff = r#"diff --git a/crates/foo/a.rs b/crates/foo/a.rs
--- a/crates/foo/a.rs
+++ b/crates/foo/a.rs
@@ -1,4 +1,4 @@
 fn alpha() {
-    let old_value = "hello\tworld — café 日本語";
+    let new_value_much_longer_than_before = "hello\tworld — café 日本語 1234567890";
     return;
 }
diff --git a/crates/foo/b.rs b/crates/foo/b.rs
--- a/crates/foo/b.rs
+++ b/crates/foo/b.rs
@@ -1,2 +1,2 @@
-let short = 1;
+let short = 2;
"#;
    let out = run_pipeline_full(diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        out,
        "repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    let assert_matches = |state: &mut AppState, widths: &[usize], label: &str| {
        for &cw in widths {
            let expected = state.visual_geometry(cw);
            let cached = state.cached_geometry(cw);
            assert_eq!(
                (
                    cached.starts.clone(),
                    cached.counts.clone(),
                    cached.seg_counts.clone(),
                    cached.total_vis_lines,
                ),
                expected,
                "{label} mismatch at cw={cw}"
            );
        }
    };

    // Unified + consecutive resizes + note invalidation preserving intrinsic
    // widths
    assert_matches(
        &mut state,
        &[40, 60, 80, 120, 160],
        "unified word_diff=true",
    );
    state.bump_notes();
    assert!(
        state.intrinsic_widths.is_some(),
        "bump_notes must preserve width-independent intrinsic_widths"
    );
    assert_matches(&mut state, &[50, 100], "unified after bump_notes");

    // Word-diff off + horizontal col_offset
    state.word_diff = false;
    state.col_offset = 4;
    assert_matches(&mut state, &[40, 80, 120], "unified word_diff=false off=4");

    // Side-by-side + consecutive resizes
    state.word_diff = true;
    state.col_offset = 0;
    state.side_by_side = true;
    assert_matches(&mut state, &[60, 100, 160, 220], "split");

    // Raw diff mode + consecutive resizes
    state.side_by_side = false;
    state.raw_diff = true;
    let (flat, hunks) = state.build_current_flat();
    state.flat = flat;
    state.hunk_starts = hunks;
    state.bump_content();
    assert_matches(&mut state, &[30, 60, 120], "raw_diff");
}

#[test]
fn ui_pool_uses_dedicated_threads() {
    let name = ui_pool().install(|| std::thread::current().name().map(str::to_owned));
    assert!(
        name.as_deref()
            .is_some_and(|n| n.starts_with("diffuse-ui-")),
        "UI pool must run on named UI threads: {name:?}"
    );
}

#[test]
fn geometry_parallel_path_ignores_saturated_global_pool() {
    use std::{
        sync::{Arc, Condvar, Mutex, mpsc},
        time::Duration,
    };

    let mut diff = String::new();
    for i in 0..600 {
        diff.push_str(&format!(
            "diff --git a/f{i}.rs b/f{i}.rs\n--- a/f{i}.rs\n+++ b/f{i}.rs\n@@ -1,1 +1,1 @@\n-let a = {i};\n+let b = {i};\n"
        ));
    }
    let out = run_pipeline_full(&diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        out,
        "repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    assert!(state.flat.len() >= 512);

    // Block every worker in the global (backend) Rayon pool.
    let workers = rayon::current_num_threads().max(1);
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let (entered_tx, entered_rx) = mpsc::channel();
    for _ in 0..workers {
        let gate = Arc::clone(&gate);
        let entered = entered_tx.clone();
        rayon::spawn(move || {
            let _ = entered.send(());
            let (lock, cv) = &*gate;
            let mut released = lock.lock().unwrap();
            while !*released {
                released = cv.wait(released).unwrap();
            }
        });
    }
    for _ in 0..workers {
        entered_rx.recv().unwrap();
    }

    let (done_tx, done_rx) = mpsc::channel();
    let handle = std::thread::spawn(move || {
        let geo = state.cached_geometry(80);
        let _ = done_tx.send(geo.starts.len());
    });
    let result = done_rx.recv_timeout(Duration::from_millis(500));
    {
        let (lock, cv) = &*gate;
        *lock.lock().unwrap() = true;
        cv.notify_all();
    }
    let _ = handle.join();
    assert!(
        result.is_ok(),
        "geometry must not wait on the saturated backend Rayon pool"
    );
}
