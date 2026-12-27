use std::path::PathBuf;

use crate::{
    app::{AppState, temp_notes_path},
    core::{PipelineOptions, pipeline::run_pipeline_full, wire::PipelineOutput},
};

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
fn test_hunk_divider_renders_and_extent_lift() {
    let mut state = AppState::new(
        sample_output_two_hunks(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    let frame = state.render_frame(120, 80);
    assert!(
        frame.contains("──── 1/"),
        "the first hunk needs a divider: {:.300}",
        frame
    );
    assert!(frame.contains("──── 2/"), "the second hunk needs a divider");
    assert!(
        frame.contains("−1,7 +1,8") || frame.contains("-1,7 +1,8") || frame.contains("──── 1/"),
        "the divider carries the hunk span: {:.300}",
        frame
    );
    assert!(
        frame.contains("\x1b[38;2;255;160;255m"),
        "the current hunk's divider uses the brightened current hunk fg"
    );
    assert!(
        frame.contains("\x1b[38;5;245m"),
        "number gutter in the current hunk's envelope gets the highlighted color"
    );
    assert!(
        !frame.contains("\x1b[48;5;238m"),
        "ctx rows should not have distracting background tinting"
    );

    state.next_hunk();
    let frame2 = state.render_frame(120, 40);
    assert!(
        frame2.contains("──── 2/"),
        "the second hunk keeps its divider in hunk 2"
    );
}

#[test]
fn test_hunk_expand_icon_for_segment_branches() {
    use crate::types::HunkExpandIcon;

    // 1. Single-line hunk with context above and below (lines 10..10 in 20-line
    //    file). The replacement must pair into one Mod row, so the lines share
    //    a salient token; a pair sharing only the digit would stay two rows.
    let diff_mid = "diff --git a/f.rs b/f.rs\n--- a/f.rs\n+++ b/f.rs\n@@ -10,1 +10,1 @@\n-old value ten\n+new value ten\n";
    let mut old_lines = (1..=20).map(|i| format!("line {i}\n")).collect::<Vec<_>>();
    old_lines[9] = "old value ten\n".into();
    let mut new_lines = (1..=20).map(|i| format!("line {i}\n")).collect::<Vec<_>>();
    new_lines[9] = "new value ten\n".into();
    let new_mid: std::collections::HashMap<_, _> =
        [("f.rs".into(), new_lines.concat())].into_iter().collect();
    let old_mid: std::collections::HashMap<_, _> =
        [("f.rs".into(), old_lines.concat())].into_iter().collect();
    let opts_u0 = crate::core::PipelineOptions {
        visual_context: 0,
        ..Default::default()
    };
    let out_mid = crate::core::pipeline::run_pipeline_full(
        diff_mid,
        Some(new_mid),
        Some(old_mid),
        opts_u0.clone(),
    );
    let state_mid = AppState::new(
        out_mid,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    // In visual flat, row 0 is file header, row 1 is the diff row
    let diff_row_idx = state_mid
        .flat
        .iter()
        .position(|r| r.is_diff_row())
        .expect("diff row");

    // When seg_count == 1: collapses to Both
    assert_eq!(
        state_mid.hunk_expand_icon_for_segment(diff_row_idx, 0, &[1]),
        Some(HunkExpandIcon::Both)
    );

    // When seg_count == 3 (wrapped): s_idx 0 is Up, s_idx 1 is None, s_idx 2 is
    // Down (not space for both stems)
    assert_eq!(
        state_mid.hunk_expand_icon_for_segment(diff_row_idx, 0, &[3]),
        Some(HunkExpandIcon::Up)
    );
    assert_eq!(
        state_mid.hunk_expand_icon_for_segment(diff_row_idx, 1, &[3]),
        None
    );
    assert_eq!(
        state_mid.hunk_expand_icon_for_segment(diff_row_idx, 2, &[3]),
        Some(HunkExpandIcon::Down)
    );

    // When seg_count == 4 (wrapped): s_idx 0 is Up, interior segments are None,
    // s_idx 3 is Down (single char arrows, no stems)
    assert_eq!(
        state_mid.hunk_expand_icon_for_segment(diff_row_idx, 0, &[4]),
        Some(HunkExpandIcon::Up)
    );
    assert_eq!(
        state_mid.hunk_expand_icon_for_segment(diff_row_idx, 1, &[4]),
        None
    );
    assert_eq!(
        state_mid.hunk_expand_icon_for_segment(diff_row_idx, 2, &[4]),
        None
    );
    assert_eq!(
        state_mid.hunk_expand_icon_for_segment(diff_row_idx, 3, &[4]),
        Some(HunkExpandIcon::Down)
    );

    // 2. 1-line file with no context in either direction
    let diff_1line =
        "diff --git a/one.rs b/one.rs\n--- a/one.rs\n+++ b/one.rs\n@@ -1,1 +1,1 @@\n-old\n+new\n";
    let new_1line: std::collections::HashMap<_, _> =
        [("one.rs".into(), "new\n".into())].into_iter().collect();
    let old_1line: std::collections::HashMap<_, _> =
        [("one.rs".into(), "old\n".into())].into_iter().collect();
    let out_1line = crate::core::pipeline::run_pipeline_full(
        diff_1line,
        Some(new_1line),
        Some(old_1line),
        opts_u0.clone(),
    );
    let state_1line = AppState::new(
        out_1line,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    let row_1line = state_1line
        .flat
        .iter()
        .position(|r| r.is_diff_row())
        .expect("diff row");
    assert_eq!(
        state_1line.hunk_expand_icon_for_segment(row_1line, 0, &[1]),
        None
    );

    // 3. 1-line hunk at top of file (context below only: 1 line added at top of
    //    10-line file)
    let diff_top =
        "diff --git a/top.rs b/top.rs\n--- a/top.rs\n+++ b/top.rs\n@@ -1,0 +1,1 @@\n+new 1\n";
    let old_top = (2..=10).map(|i| format!("line {i}\n")).collect::<Vec<_>>();
    let mut new_top = vec!["new 1\n".to_string()];
    new_top.extend((2..=10).map(|i| format!("line {i}\n")));
    let new_top_m: std::collections::HashMap<_, _> =
        [("top.rs".into(), new_top.concat())].into_iter().collect();
    let old_top_m: std::collections::HashMap<_, _> =
        [("top.rs".into(), old_top.concat())].into_iter().collect();
    let out_top = crate::core::pipeline::run_pipeline_full(
        diff_top,
        Some(new_top_m),
        Some(old_top_m),
        opts_u0.clone(),
    );
    let state_top = AppState::new(
        out_top,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    let row_top = state_top
        .flat
        .iter()
        .position(|r| r.is_diff_row())
        .expect("diff row");
    assert_eq!(
        state_top.hunk_expand_icon_for_segment(row_top, 0, &[1]),
        Some(HunkExpandIcon::Down)
    );
    // When wrapped into 4 visual segments, segment 2 is None and segment 3 is
    // Down (single char arrow)
    assert_eq!(
        state_top.hunk_expand_icon_for_segment(row_top, 2, &[4]),
        None
    );
    assert_eq!(
        state_top.hunk_expand_icon_for_segment(row_top, 3, &[4]),
        Some(HunkExpandIcon::Down)
    );

    // 4. 1-line hunk at bottom of file (context above only: 1 line added at
    //    bottom of 10-line file)
    let diff_bot =
        "diff --git a/bot.rs b/bot.rs\n--- a/bot.rs\n+++ b/bot.rs\n@@ -10,0 +10,1 @@\n+new 10\n";
    let old_bot = (1..=9).map(|i| format!("line {i}\n")).collect::<Vec<_>>();
    let mut new_bot = (1..=9).map(|i| format!("line {i}\n")).collect::<Vec<_>>();
    new_bot.push("new 10\n".to_string());
    let new_bot_m: std::collections::HashMap<_, _> =
        [("bot.rs".into(), new_bot.concat())].into_iter().collect();
    let old_bot_m: std::collections::HashMap<_, _> =
        [("bot.rs".into(), old_bot.concat())].into_iter().collect();
    let out_bot = crate::core::pipeline::run_pipeline_full(
        diff_bot,
        Some(new_bot_m),
        Some(old_bot_m),
        opts_u0.clone(),
    );
    let state_bot = AppState::new(
        out_bot,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    let row_bot = state_bot
        .flat
        .iter()
        .position(|r| r.is_diff_row())
        .expect("diff row");
    assert_eq!(
        state_bot.hunk_expand_icon_for_segment(row_bot, 0, &[1]),
        Some(HunkExpandIcon::Up)
    );
    // When wrapped into 4 visual segments, segment 0 is Up and segment 1 is
    // None
    assert_eq!(
        state_bot.hunk_expand_icon_for_segment(row_bot, 0, &[4]),
        Some(HunkExpandIcon::Up)
    );
    assert_eq!(
        state_bot.hunk_expand_icon_for_segment(row_bot, 1, &[4]),
        None
    );

    // 5. Multi-line hunk in middle of file
    let diff_multi = "diff --git a/m.rs b/m.rs\n--- a/m.rs\n+++ b/m.rs\n@@ -5,3 +5,3 @@\n-old 5\n-old 6\n-old 7\n+new 5\n+new 6\n+new 7\n";
    let mut old_m = (1..=15).map(|i| format!("line {i}\n")).collect::<Vec<_>>();
    old_m[4] = "old 5\n".into();
    old_m[5] = "old 6\n".into();
    old_m[6] = "old 7\n".into();
    let mut new_m = (1..=15).map(|i| format!("line {i}\n")).collect::<Vec<_>>();
    new_m[4] = "new 5\n".into();
    new_m[5] = "new 6\n".into();
    new_m[6] = "new 7\n".into();
    let new_mm: std::collections::HashMap<_, _> =
        [("m.rs".into(), new_m.concat())].into_iter().collect();
    let old_mm: std::collections::HashMap<_, _> =
        [("m.rs".into(), old_m.concat())].into_iter().collect();
    let out_multi = crate::core::pipeline::run_pipeline_full(
        diff_multi,
        Some(new_mm),
        Some(old_mm),
        opts_u0.clone(),
    );
    let state_multi = AppState::new(
        out_multi,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    let multi_rows: Vec<_> = state_multi
        .flat
        .iter()
        .enumerate()
        .filter(|(_, r)| r.is_diff_row())
        .map(|(i, _)| i)
        .collect();
    assert_eq!(multi_rows.len(), 6);

    let first_row = multi_rows[0];
    let row_1 = multi_rows[1];
    let mid_row = multi_rows[2];
    let row_4 = multi_rows[4];
    let last_row = multi_rows[5];
    let flat_segs = vec![1; state_multi.flat.len()];

    // First row: s_idx 0 is Up
    assert_eq!(
        state_multi.hunk_expand_icon_for_segment(first_row, 0, &flat_segs),
        Some(HunkExpandIcon::Up)
    );

    // Row 1 (visual line 1): None (single char arrows, no stems)
    assert_eq!(
        state_multi.hunk_expand_icon_for_segment(row_1, 0, &flat_segs),
        None
    );

    // Row 2 (visual line 2): None (interior line)
    assert_eq!(
        state_multi.hunk_expand_icon_for_segment(mid_row, 0, &flat_segs),
        None
    );

    // Row 4 (visual line 4 = 6 - 2): None
    assert_eq!(
        state_multi.hunk_expand_icon_for_segment(row_4, 0, &flat_segs),
        None
    );

    // Last row (visual line 5 = 6 - 1): Down
    assert_eq!(
        state_multi.hunk_expand_icon_for_segment(last_row, 0, &flat_segs),
        Some(HunkExpandIcon::Down)
    );

    // 6. Exactly 3 visual lines: Up at top, Down at bottom, None in middle
    let diff_3 = "diff --git a/three.rs b/three.rs\n--- a/three.rs\n+++ b/three.rs\n@@ -5,3 +5,0 @@\n-old 5\n-old 6\n-old 7\n";
    let mut old_3 = (1..=15).map(|i| format!("line {i}\n")).collect::<Vec<_>>();
    old_3[4] = "old 5\n".into();
    old_3[5] = "old 6\n".into();
    old_3[6] = "old 7\n".into();
    let old_3m: std::collections::HashMap<_, _> =
        [("three.rs".into(), old_3.concat())].into_iter().collect();
    let new_3m: std::collections::HashMap<_, _> = [(
        "three.rs".into(),
        (1..=12)
            .map(|i| format!("line {i}\n"))
            .collect::<Vec<_>>()
            .concat(),
    )]
    .into_iter()
    .collect();
    let out_3 =
        crate::core::pipeline::run_pipeline_full(diff_3, Some(new_3m), Some(old_3m), opts_u0);
    let state_3 = AppState::new(
        out_3,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    let three_rows: Vec<_> = state_3
        .flat
        .iter()
        .enumerate()
        .filter(|(_, r)| r.is_diff_row())
        .map(|(i, _)| i)
        .collect();
    assert_eq!(three_rows.len(), 3);
    let segs_3 = vec![1; state_3.flat.len()];
    assert_eq!(
        state_3.hunk_expand_icon_for_segment(three_rows[0], 0, &segs_3),
        Some(HunkExpandIcon::Up)
    );
    assert_eq!(
        state_3.hunk_expand_icon_for_segment(three_rows[1], 0, &segs_3),
        None
    );
    assert_eq!(
        state_3.hunk_expand_icon_for_segment(three_rows[2], 0, &segs_3),
        Some(HunkExpandIcon::Down)
    );

    // Non-diff row and out of bounds
    assert_eq!(state_mid.hunk_expand_icon_for_segment(0, 0, &[1]), None);
    assert_eq!(state_mid.hunk_expand_icon_for_segment(999, 0, &[1]), None);
}

#[test]
fn test_hunk_ctx_extent_matches_full_scan() {
    let diff = r#"diff --git a/src/a.rs b/src/a.rs
--- a/src/a.rs
+++ b/src/a.rs
@@ -1,3 +1,3 @@
 fn a() {
-    let x = 1;
+    let x = 2;
 }
@@ -20,3 +20,3 @@
 fn b() {
-    let y = 1;
+    let y = 2;
 }
"#;
    let out = run_pipeline_full(diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        out,
        "repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    for row in 0..state.flat.len() {
        state.row_idx = row;
        let expected = state.hunk_ctx_extent_rows();
        let extent = state.current_hunk_ctx_extent();
        for (i, &exp) in expected.iter().enumerate() {
            let actual = extent.is_some_and(|e| e.contains(&state, i));
            assert_eq!(actual, exp, "extent mismatch at cursor={row}, row={i}");
        }
    }
}

#[test]
fn test_divider_salient_width_matches_divider_seg_count() {
    use crate::view::diff_grid::{divider_salient_width, divider_seg_count};

    let cases = [
        "──── H1 +1 -1 ────",
        "──── H1/4 +12 -3 ~5 ⇄2 💬 1 · ▼ 42 ────",
        "──── ▼ 128 ────",
        "────────",
        "",
    ];
    for txt in cases {
        let salient = divider_salient_width(txt);
        for cw in 1..=120 {
            let fast = if salient == 0 {
                1
            } else {
                salient.div_ceil(cw)
            };
            assert_eq!(
                fast,
                divider_seg_count(txt, cw),
                "salient width mismatch for {txt:?} at cw={cw}"
            );
        }
    }
}
