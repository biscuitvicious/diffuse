use std::path::PathBuf;

use crate::{
    app::{AppState, temp_notes_path, tests::sample_output},
    core::{
        PipelineOptions,
        pipeline::{PipelineInput, run_pipeline_full},
    },
};

#[test]
fn test_seek_then_render_never_yanks_scroll() {
    // Seek stability across a render pass at a narrow width where the
    // divider wraps: scroll_to_visual must place the cursor exactly where
    // the render's cursor-follow expects it, or the render yanks scroll
    // on the next frame. Targets landing inside a divider's own segments
    // are excluded: showing a whole divider (scroll snapped to its start)
    // is the render's standing behavior for divider rows.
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
@@ -17,9 +18,9 @@
 // line 17
 // line 18
 // line 19
 // line 20
-// line 21 old
+// line 21 new
 // line 22
 // line 23
 // line 24
 // line 25
"#;
    let mut old_lines = Vec::new();
    for i in 1..=40 {
        if i == 21 {
            old_lines.push("// line 21 old".to_string());
        } else {
            old_lines.push(format!("// line {i}"));
        }
    }
    let mut new_lines = Vec::new();
    for i in 1..=40 {
        if i == 5 {
            new_lines.push("// inserted one".to_string());
        }
        if i == 22 {
            new_lines.push("// line 21 new".to_string());
        } else {
            new_lines.push(format!("// line {i}"));
        }
    }
    let contents = [(PathBuf::from("sample.rs"), new_lines.join("\n") + "\n")]
        .into_iter()
        .collect();
    let old_contents = [(PathBuf::from("sample.rs"), old_lines.join("\n") + "\n")]
        .into_iter()
        .collect();
    let output = PipelineInput::new(diff)
        .with_new_content(contents)
        .with_old_content(old_contents)
        .run();
    // Narrow: the divider (~24 chars with the gap tail) wraps to 2 segs.
    let (w, h) = (18, 16);
    let mut state = AppState::new(
        output.clone(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.render_frame(w, h);
    let vh = state.viewport_height;
    let (_, _, _, total) = state.visual_geometry(state.last_content_width);
    let max_scroll = total.saturating_sub(vh);
    assert!(max_scroll > 5, "need scroll room, got {max_scroll}");
    let div_segs = state.hunk_div_seg_count(0, 1, state.last_content_width);
    assert!(
        div_segs >= 2,
        "divider must wrap for this scenario, got {div_segs}"
    );

    for t in [0, 5, max_scroll / 2, max_scroll] {
        // Fresh state per target: cursor placement must not leak across
        // probes. Skip targets inside a divider's own segments (whole-
        // divider display is standing behavior there).
        let mut probe = AppState::new(
            state.base_output.clone(),
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        probe.render_frame(w, h);
        let (starts, _, _, _) = probe.visual_geometry(probe.last_content_width);
        let on_div_seg = probe.hunk_starts.iter().any(|hs| {
            let s = starts[hs.flat];
            let n = probe.hunk_div_seg_count(hs.file, hs.hunk, probe.last_content_width);
            t > s && t < s + n
        });
        if on_div_seg {
            continue;
        }
        probe.scroll_to_visual(t);
        probe.render_frame(w, h);
        assert_eq!(
            probe.scroll,
            t.min(max_scroll),
            "render must not yank scroll after seeking to {t}"
        );
    }
    // At least the undisputed targets must have been exercised.
    assert!(max_scroll >= 2);
}

#[test]
fn test_scrollbar_drawn_column_matches_hit_column() {
    // The bar glyph must sit exactly in the column the click hit-test
    // uses (`last_content_width`), across the whole viewport.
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
    let frame = state.render_frame(80, 30);
    let cw = state.last_content_width;
    let ho = state.last_viewport_start;
    let vh = state.viewport_height;
    let mut checked = 0;
    for line in frame.lines().skip(ho).take(vh) {
        let plain = crate::render::strip_ansi(line);
        let chars: Vec<char> = plain.chars().collect();
        assert!(
            chars.len() > cw,
            "viewport line must reach the scrollbar column"
        );
        assert!(
            chars[cw] == '█' || chars[cw] == '│',
            "scrollbar cell must hold the bar glyph, got {:?}",
            chars[cw]
        );
        checked += 1;
    }
    assert_eq!(checked, vh, "must check every viewport row");
}

#[test]
fn test_viewport_line_origin_describes_file_and_row() {
    use crate::types::FlatRow;
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    // Banner row of the only file.
    let desc = state.viewport_line_origin(Some(0));
    assert!(
        desc.contains("filesystem.rs") && desc.contains('0'),
        "must name the file and flat row, got: {desc}"
    );

    // Content row deeper in the file.
    let desc = state.viewport_line_origin(Some(3));
    assert!(
        desc.contains("filesystem.rs") && desc.contains('3'),
        "must name the file and flat row, got: {desc}"
    );

    // Out-of-range row.
    let oob = state.flat.len() + 10;
    let desc = state.viewport_line_origin(Some(oob));
    assert!(
        desc.contains("out of range"),
        "must flag out-of-range rows, got: {desc}"
    );

    // Padding filler lines carry no source.
    assert_eq!(state.viewport_line_origin(None), "viewport padding");
    // Flat row pointing at a missing file.
    state.flat.push(FlatRow::diff_row(999, 0, 0));
    let ghost = state.flat.len() - 1;
    let desc = state.viewport_line_origin(Some(ghost));
    assert!(
        desc.contains("999"),
        "must flag the unknown file index, got: {desc}"
    );
}

#[test]
fn test_sticky_file_banner_sticks_to_top_when_scrolling_down() {
    let mut lines_a = String::new();
    let mut diff_a = String::new();
    for i in 1..=30 {
        lines_a.push_str(&format!("line {i}\n"));
        diff_a.push_str(&format!("+line {i}\n"));
    }
    let diff = format!(
        "diff --git a/a.rs b/a.rs\nindex 000..111 100644\n--- a/a.rs\n+++ b/a.rs\n@@ -0,0 +1,30 @@\n{diff_a}"
    );
    let new_content = [(PathBuf::from("a.rs"), lines_a)].into_iter().collect();

    let mut state = AppState::new(
        run_pipeline_full(&diff, Some(new_content), None, PipelineOptions::default()),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.viewport_height = 10;
    state.last_content_width = 80;

    // At scroll = 0, row 0 is a.rs header.
    let (lines_0, _, _, _, _) = state.render_diff_viewport_lines(80, 10, 10);
    assert!(
        lines_0[0].to_string().contains("a.rs"),
        "row 0 must show a.rs banner at scroll 0"
    );

    // Scroll down inside a.rs (scroll = 5).
    state.scroll_to_visual(5);
    let (lines_5, _, _, _, _) = state.render_diff_viewport_lines(80, 10, 10);
    assert!(
        lines_5[0].to_string().contains("a.rs"),
        "row 0 must stick to a.rs banner when scrolled down into content"
    );
    assert!(
        lines_5[1].to_string().contains(" 1/1 "),
        "screen row 1 must show sticky hunk divider beneath file banner, got: {:?}",
        lines_5[1]
    );
    assert!(
        lines_5[2].to_string().contains("line 6"),
        "screen row 2 must show visual line 7 (line 6) beneath the sticky headers, got: {:?}",
        lines_5[2]
    );
}

#[test]
fn test_sticky_file_banner_pushed_upwards_by_next_banner() {
    let mut lines_a = String::new();
    let mut lines_b = String::new();
    let mut diff_a = String::new();
    let mut diff_b = String::new();
    for i in 1..=10 {
        lines_a.push_str(&format!("a line {i}\n"));
        lines_b.push_str(&format!("b line {i}\n"));
        diff_a.push_str(&format!("+a line {i}\n"));
        diff_b.push_str(&format!("+b line {i}\n"));
    }
    let diff = format!(
        "diff --git a/a.rs b/a.rs\nindex 000..111 100644\n--- a/a.rs\n+++ b/a.rs\n@@ -0,0 +1,10 @@\n{diff_a}diff --git a/b.rs b/b.rs\nindex 222..333 100644\n--- a/b.rs\n+++ b/b.rs\n@@ -0,0 +1,10 @@\n{diff_b}"
    );
    let new_content = [
        (PathBuf::from("a.rs"), lines_a),
        (PathBuf::from("b.rs"), lines_b),
    ]
    .into_iter()
    .collect();

    let mut state = AppState::new(
        run_pipeline_full(&diff, Some(new_content), None, PipelineOptions::default()),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.viewport_height = 10;
    state.last_content_width = 80;

    let b_banner_row = state.first_row_of_file(1);
    let (starts, _, _, _) = state.visual_geometry(80);
    let b_vis = starts[b_banner_row];

    // When scroll = b_vis - 1:
    // b.rs banner is at screen row 1, pushing File A's hunk divider off.
    // a.rs sticky banner is at screen row 0. They meet!
    state.scroll_to_visual(b_vis.saturating_sub(1));
    let (lines_meet, _, _, _, _) = state.render_diff_viewport_lines(80, 10, 10);
    assert!(
        lines_meet[0].to_string().contains("a.rs"),
        "screen row 0 must show a.rs banner"
    );
    assert!(
        lines_meet[1].to_string().contains("b.rs"),
        "screen row 1 must show b.rs banner meeting it"
    );

    // When scroll = b_vis:
    // b.rs banner reaches screen row 0, pushing a.rs banner completely
    // off-screen!
    state.scroll_to_visual(b_vis);
    let (lines_pushed, _, _, _, _) = state.render_diff_viewport_lines(80, 10, 10);
    assert!(
        lines_pushed[0].to_string().contains("b.rs"),
        "b.rs banner must now be at screen row 0"
    );

    // On further scrolling into b.rs:
    // b.rs banner and hunk divider stick to the top!
    state.scroll_to_visual(b_vis + 1);
    let (lines_b_sticky, _, _, _, _) = state.render_diff_viewport_lines(80, 10, 10);
    assert!(
        lines_b_sticky[0].to_string().contains("b.rs"),
        "b.rs banner must now stick to row 0"
    );
    assert!(
        lines_b_sticky[1].to_string().contains(" 1/1 "),
        "screen row 1 must show sticky hunk divider beneath b.rs banner, got: {:?}",
        lines_b_sticky[1]
    );
    assert!(
        lines_b_sticky[2].to_string().contains("b line 2"),
        "b.rs content must scroll beneath it"
    );
}

#[test]
fn test_sticky_hunk_header_sticks_below_file_header() {
    let mut lines_a = String::new();
    let mut diff_a = String::new();
    for i in 1..=30 {
        lines_a.push_str(&format!("line {i}\n"));
        diff_a.push_str(&format!("+line {i}\n"));
    }
    let diff = format!(
        "diff --git a/a.rs b/a.rs\nindex 000..111 100644\n--- a/a.rs\n+++ b/a.rs\n@@ -0,0 +1,30 @@\n{diff_a}"
    );
    let new_content = [(PathBuf::from("a.rs"), lines_a)].into_iter().collect();

    let mut state = AppState::new(
        run_pipeline_full(&diff, Some(new_content), None, PipelineOptions::default()),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.viewport_height = 10;
    state.last_content_width = 80;

    // At scroll = 0: row 0 is a.rs header, row 1 is H1 divider.
    let (lines_0, _, _, _, _) = state.render_diff_viewport_lines(80, 10, 10);
    assert!(lines_0[0].to_string().contains("a.rs"));
    assert!(lines_0[1].to_string().contains(" 1/1 "));

    // Scroll down inside a.rs (scroll = 5).
    state.scroll_to_visual(5);
    let (lines_5, _, _, _, _) = state.render_diff_viewport_lines(80, 10, 10);
    assert!(
        lines_5[0].to_string().contains("a.rs"),
        "row 0 must stick to a.rs banner"
    );
    assert!(
        lines_5[1].to_string().contains(" 1/1 "),
        "row 1 must stick to hunk divider Hunk 1/1 immediately below file banner, got: {:?}",
        lines_5[1]
    );
    assert!(
        lines_5[2].to_string().contains("line 6"),
        "screen row 2 must show content beneath the sticky hunk divider, got: {:?}",
        lines_5[2]
    );

    // viewport_row_to_visual mapping
    assert_eq!(
        state.viewport_row_to_visual(0),
        0,
        "screen row 0 maps to file banner"
    );
    assert_eq!(
        state.viewport_row_to_visual(1),
        1,
        "screen row 1 maps to hunk divider"
    );
    assert_eq!(
        state.viewport_row_to_visual(2),
        7,
        "screen row 2 maps to line 6 (visual line 7)"
    );
}

#[test]
fn test_sticky_hunk_header_pushed_by_next_hunk() {
    let mut diff_1 = String::new();
    let mut diff_2 = String::new();
    for i in 1..=15 {
        diff_1.push_str(&format!("+h1 line {i}\n"));
        diff_2.push_str(&format!("+h2 line {i}\n"));
    }
    let diff = format!(
        "diff --git a/a.rs b/a.rs\nindex 000..111 100644\n--- a/a.rs\n+++ b/a.rs\n@@ -0,0 +1,15 @@\n{diff_1}@@ -30,0 +30,15 @@\n{diff_2}"
    );
    let mut state = AppState::new(
        run_pipeline_full(&diff, None, None, PipelineOptions::default()),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.viewport_height = 10;
    state.last_content_width = 80;

    let (starts, _, _, _) = state.visual_geometry(80);
    let h2_row = state.hunk_starts[1].flat;
    let h2_vis = starts[h2_row];

    // Scroll right before H2 pushes H1 off.
    // Screen row 0: a.rs (sticky)
    // Screen row 1: H1 (sticky)
    // Screen row 2: H2 meeting it!
    state.scroll_to_visual(h2_vis.saturating_sub(2));
    state.row_idx = h2_row; // Cursor on H2 so keep_cursor_visible doesn't clamp scroll up
    let (lines_meet, _, _, _, _) = state.render_diff_viewport_lines(80, 10, 10);
    assert!(lines_meet[0].to_string().contains("a.rs"));
    assert!(
        lines_meet[1].to_string().contains(" 1/2 "),
        "1/2 still sticky at row 1"
    );
    assert!(
        lines_meet[2].to_string().contains(" 2/2 "),
        "2/2 meeting at row 2"
    );

    // Scroll 1 line further: H2 reaches row 1, pushing H1 completely off!
    state.scroll_to_visual(h2_vis.saturating_sub(1));
    state.row_idx = h2_row;
    let (lines_pushed, _, _, _, _) = state.render_diff_viewport_lines(80, 10, 10);
    assert!(lines_pushed[0].to_string().contains("a.rs"));
    assert!(
        lines_pushed[1].to_string().contains(" 2/2 "),
        "2/2 now sticky at row 1"
    );
    assert!(lines_pushed[6].to_string().contains("h2 line 1"));
}

#[test]
fn test_sticky_hunk_header_pushed_by_next_file() {
    let mut diff_a = String::new();
    let mut diff_b = String::new();
    for i in 1..=15 {
        diff_a.push_str(&format!("+a line {i}\n"));
        diff_b.push_str(&format!("+b line {i}\n"));
    }
    let diff = format!(
        "diff --git a/a.rs b/a.rs\nindex 000..111 100644\n--- a/a.rs\n+++ b/a.rs\n@@ -0,0 +1,15 @@\n{diff_a}diff --git a/b.rs b/b.rs\nindex 222..333 100644\n--- a/b.rs\n+++ b/b.rs\n@@ -0,0 +1,15 @@\n{diff_b}"
    );
    let mut state = AppState::new(
        run_pipeline_full(&diff, None, None, PipelineOptions::default()),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.viewport_height = 10;
    state.last_content_width = 80;

    let b_banner_row = state.first_row_of_file(1);
    let (starts, _, _, _) = state.visual_geometry(80);
    let b_vis = starts[b_banner_row];

    // Scroll so b.rs header is at row 2 (below sticky a.rs at row 0 and sticky
    // H1 at row 1)
    state.scroll_to_visual(b_vis.saturating_sub(2));
    state.row_idx = b_banner_row;
    let (lines_meet, _, _, _, _) = state.render_diff_viewport_lines(80, 10, 10);
    assert!(lines_meet[0].to_string().contains("a.rs"));
    assert!(lines_meet[1].to_string().contains(" 1/1 "));
    assert!(lines_meet[2].to_string().contains("b.rs"));

    // Scroll 1 line further: b.rs reaches row 1, pushing H1 off!
    state.scroll_to_visual(b_vis.saturating_sub(1));
    state.row_idx = b_banner_row;
    let (lines_hunk_pushed, _, _, _, _) = state.render_diff_viewport_lines(80, 10, 10);
    assert!(lines_hunk_pushed[0].to_string().contains("a.rs"));
    assert!(lines_hunk_pushed[1].to_string().contains("b.rs"));

    // Scroll 1 line further: b.rs reaches row 0, pushing a.rs off!
    state.scroll_to_visual(b_vis);
    state.row_idx = b_banner_row;
    let (lines_file_pushed, _, _, _, _) = state.render_diff_viewport_lines(80, 10, 10);
    assert!(lines_file_pushed[0].to_string().contains("b.rs"));
    assert!(lines_file_pushed[1].to_string().contains(" 1/1 ")); // b.rs's Hunk 1/1!
}

#[test]
#[should_panic(
    expected = "terminal content width (4) is too narrow: line number gutter requires 8 columns"
)]
fn test_content_width_less_than_or_equal_to_gutter_width_fails_with_informative_error() {
    let diff = r#"diff --git a/test.rs b/test.rs
--- a/test.rs
+++ b/test.rs
@@ -1000,1 +1000,1 @@
-old
+new
"#;
    let output = crate::core::pipeline::run_pipeline_full(
        diff,
        None,
        None,
        crate::core::PipelineOptions::default(),
    );
    let mut state = AppState::new(
        output,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    // Max line number 1000 -> line_num_width = 4 -> gutter_width = 8.
    assert_eq!(state.gutter_width(), 8);

    // Call render_diff_viewport_lines with width 5 (which is <= gutter_width 8)
    let _ = state.render_diff_viewport_lines(5, 10, 10);
}
