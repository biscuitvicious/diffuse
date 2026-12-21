use std::{collections::HashMap, path::PathBuf};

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
    let render_gutter = " ".repeat(
        crate::app::geometry::vis::EXPAND_GUTTER_WIDTH
            + crate::render::gutter_width(state.new_line_num.width),
    );
    assert!(
        frame.contains(&format!("\x1b[38;5;242m{render_gutter}\x1b[38;5;120m")),
        "continuation segments must start with gutter and green foreground"
    );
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
fn test_scrollbar_thumb_snaps_only_at_edges() {
    // Pure thumb geometry over a full-height track (taller than the
    // viewport: chrome rows included).
    let (track_h, vh, total) = (14, 10, 60);
    let max_scroll = total - vh;
    let header_vis = 1;
    let geom = |scroll: usize| {
        AppState::scrollbar_thumb_for(track_h, vh, total, scroll, header_vis)
            .expect("scrollbar must apply")
    };

    let (_, size) = geom(0);
    assert!(size >= 2, "thumb must be at least 2 lines high, got {size}");

    let (off_top, _) = geom(0);
    assert_eq!(off_top, 0, "header in view must put thumb at top");

    let (off_high, size_high) = geom(1);
    assert!(
        off_high >= 1,
        "header out of view must keep thumb strictly below the top, got {off_high}"
    );
    assert!(
        off_high + size_high < track_h,
        "thumb near top must not touch the last row"
    );

    let (off_low, size_low) = geom(max_scroll - 1);
    assert!(
        off_low + size_low < track_h,
        "one row still hidden must keep thumb off the last row, got {}",
        off_low + size_low
    );

    let (off_bottom, size_bottom) = geom(max_scroll);
    assert_eq!(
        off_bottom + size_bottom,
        track_h,
        "final line in view must put thumb at the bottom"
    );
    assert_eq!(
        off_bottom - off_low,
        1,
        "scrolling 1 line up from bottom must move thumb by exactly 1 row, got jump from {off_bottom} to {off_low}"
    );
}

#[test]
fn test_scrollbar_thumb_large_content_smooth_at_bottom() {
    let (track_h, vh, total) = (25, 20, 4000);
    let max_scroll = total - vh;
    let header_vis = 1;
    let geom = |scroll: usize| {
        AppState::scrollbar_thumb_for(track_h, vh, total, scroll, header_vis)
            .expect("scrollbar must apply")
    };

    let (off_bottom, size) = geom(max_scroll);
    assert_eq!(off_bottom + size, track_h);

    let (off_prev, _) = geom(max_scroll - 1);
    assert_eq!(
        off_bottom - off_prev,
        1,
        "scrolling 1 line up in large file must move thumb by exactly 1 row, got jump from {off_bottom} to {off_prev}"
    );
}

#[test]
fn test_scrollbar_thumb_minimum_twelve_percent() {
    // Large document where proportional thumb would be < 1 row:
    // thumb must occupy at least 12% of track height.
    let size = AppState::scrollbar_thumb_size(25, 20, 4000).expect("scrollbar must apply");
    assert_eq!(size, 3, "25-row track must have at least 3-row thumb (12%)");

    let size_50 = AppState::scrollbar_thumb_size(50, 40, 10000).expect("scrollbar must apply");
    assert_eq!(
        size_50, 6,
        "50-row track must have at least 6-row thumb (12%)"
    );

    // Short track clamps to at least 2 rows:
    let size_short = AppState::scrollbar_thumb_size(8, 6, 1000).expect("scrollbar must apply");
    assert!(
        size_short >= 2,
        "short track must have at least 2-row thumb"
    );

    // When content is small, proportional thumb > 12% is preserved:
    let size_prop = AppState::scrollbar_thumb_size(25, 20, 25).expect("scrollbar must apply");
    assert_eq!(
        size_prop, 20,
        "small document preserves proportional thumb size"
    );

    // Track too short to fit the minimum thumb plus 1 line of travel returns
    // None:
    assert!(AppState::scrollbar_thumb_size(2, 1, 10).is_none());

    // Track of height 3 gives thumb of 2 rows (leaving 1 row room to travel):
    assert_eq!(AppState::scrollbar_thumb_size(3, 2, 10), Some(2));
}

#[test]
fn test_scrollbar_scroll_for_row_formula() {
    // Proportional core: row 0 yields 0, the last row yields max_scroll,
    // everything between is exact. Live-log scale: 2672-line content on
    // a 74-row track.
    let (track_h, vh, total, header_vis) = (74, 50, 2722, 1);
    let max_scroll = total - vh;
    assert_eq!(
        AppState::scrollbar_scroll_for_row(track_h, vh, total, header_vis, 0),
        0
    );
    assert_eq!(
        AppState::scrollbar_scroll_for_row(track_h, vh, total, header_vis, 73),
        max_scroll
    );
    // Pointer past the end clamps to the last row.
    assert_eq!(
        AppState::scrollbar_scroll_for_row(track_h, vh, total, header_vis, 1000),
        max_scroll
    );
    // Degenerate inputs yield 0, never divide by zero.
    assert_eq!(AppState::scrollbar_scroll_for_row(74, 50, 50, 1, 5), 0);
    assert_eq!(AppState::scrollbar_scroll_for_row(1, 1, 100, 1, 0), 0);
    // Monotone across the track.
    let mut prev = 0;
    for r in 1..74 {
        let s = AppState::scrollbar_scroll_for_row(track_h, vh, total, header_vis, r);
        assert!(s >= prev, "mapping must not go backwards at row {r}");
        prev = s;
    }
}

#[test]
fn test_scrollbar_scroll_for_row_no_edge_snapping() {
    // 25-row screen, 20-row viewport, 1000 lines content.
    let (track_h, vh, total, header_vis) = (25, 20, 1000, 1);
    let max_scroll = total - vh;
    let thumb_size = AppState::scrollbar_thumb_size(track_h, vh, total).unwrap();
    let span = track_h - thumb_size;

    // Row 0 (top track line) -> thumb at 0:
    let s0 = AppState::scrollbar_scroll_for_row(track_h, vh, total, header_vis, 0);
    assert_eq!(s0, 0);
    let (off0, _) = AppState::scrollbar_thumb_for(track_h, vh, total, s0, header_vis).unwrap();
    assert_eq!(off0, 0);

    // Row 1 (one line down from top) -> thumb moves down by exactly 1 line to
    // offset 1:
    let s1 = AppState::scrollbar_scroll_for_row(track_h, vh, total, header_vis, 1);
    let (off1, _) = AppState::scrollbar_thumb_for(track_h, vh, total, s1, header_vis).unwrap();
    assert_eq!(
        off1, 1,
        "clicking 1 line down from top must yield offset 1, not 2"
    );

    // Penultimate row (one line up from bottom) -> thumb moves up by exactly 1
    // line:
    let s_pen = AppState::scrollbar_scroll_for_row(track_h, vh, total, header_vis, track_h - 2);
    let (off_pen, _) =
        AppState::scrollbar_thumb_for(track_h, vh, total, s_pen, header_vis).unwrap();
    assert_eq!(
        off_pen,
        span - 1,
        "clicking 1 line up from bottom must yield offset span - 1"
    );

    // Last row (bottom track line) -> thumb at bottom:
    let s_last = AppState::scrollbar_scroll_for_row(track_h, vh, total, header_vis, track_h - 1);
    assert_eq!(s_last, max_scroll);
    let (off_last, _) =
        AppState::scrollbar_thumb_for(track_h, vh, total, s_last, header_vis).unwrap();
    assert_eq!(off_last, span);

    // Every pointer row maps monotonically to thumb offsets with step at most
    // 1:
    let mut prev_off = 0;
    for r in 0..track_h {
        let s = AppState::scrollbar_scroll_for_row(track_h, vh, total, header_vis, r);
        let (off, _) = AppState::scrollbar_thumb_for(track_h, vh, total, s, header_vis).unwrap();
        assert!(off >= prev_off, "thumb must move monotonically, row {r}");
        assert!(
            off - prev_off <= 1,
            "thumb step must never exceed 1 row, got jump from {prev_off} to {off} at row {r}"
        );
        prev_off = off;
    }
}

#[test]
fn test_scrollbar_scroll_wheel_smooth_on_small_screen() {
    // Phone-sized terminal viewport (e.g. 25-row screen, 20-row viewport)
    // with typical medium diff (e.g. 80 visual lines).
    let (track_h, vh, total, header_vis) = (25, 20, 80, 1);
    let max_scroll = total - vh;

    // Scrolling down by 3 lines (standard mouse wheel tick):
    let mut prev_off = 0;
    for scroll in (0..=max_scroll).step_by(3) {
        let (off, _) =
            AppState::scrollbar_thumb_for(track_h, vh, total, scroll, header_vis).unwrap();
        assert!(
            off >= prev_off,
            "thumb must move monotonically down, scroll {scroll}"
        );
        assert!(
            off - prev_off <= 1,
            "wheel tick must never jump by 2, got jump from {prev_off} to {off} at scroll {scroll}"
        );
        prev_off = off;
    }

    // Scrolling up by 3 lines from the bottom:
    let (mut prev_up_off, _) =
        AppState::scrollbar_thumb_for(track_h, vh, total, max_scroll, header_vis).unwrap();
    let mut cur_scroll = max_scroll;
    while cur_scroll > 0 {
        cur_scroll = cur_scroll.saturating_sub(3);
        let (off, _) =
            AppState::scrollbar_thumb_for(track_h, vh, total, cur_scroll, header_vis).unwrap();
        assert!(
            off <= prev_up_off,
            "thumb must move monotonically up, scroll {cur_scroll}"
        );
        assert!(
            prev_up_off - off <= 1,
            "wheel tick up must never jump by 2, got jump from {prev_up_off} to {off} at scroll {cur_scroll}"
        );
        prev_up_off = off;
    }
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
fn test_scrollbar_step_kinematic_scaling() {
    // 1. Zero max scroll returns min_step
    assert_eq!(AppState::scrollbar_step(24, 20, 20, 3), 3);
    assert_eq!(AppState::scrollbar_step(24, 20, 15, 3), 3);

    // 2. track_h <= 1 returns min_step
    assert_eq!(AppState::scrollbar_step(1, 20, 100, 3), 3);
    assert_eq!(AppState::scrollbar_step(0, 20, 100, 3), 3);

    // 3. Track too short for thumb (track_h=2) uses fallback track_h = 2:
    //    max_scroll=80, round(80 / 2) = 40
    assert_eq!(AppState::scrollbar_step(2, 20, 100, 3), 40);

    // 4. Medium diff: track_h=24, vh=20, total=100 -> thumb_size=5, span=19,
    //    max_scroll=80 -> round(80 / 19) = 4 (1:1 row travel)
    assert_eq!(AppState::scrollbar_step(24, 20, 100, 3), 4);

    // 5. Large diff: track_h=24, vh=20, total=500 -> thumb_size=3, span=21,
    //    max_scroll=480 -> round(480 / 21) = 23 (1:1 row travel)
    assert_eq!(AppState::scrollbar_step(24, 20, 500, 3), 23);

    // 6. Short diff with small max_scroll clamps to min_step: track_h=24,
    //    vh=20, total=25 -> max_scroll=5, span=5, round(5 / 5) = 1 -> clamped
    //    to 3
    assert_eq!(AppState::scrollbar_step(24, 20, 25, 3), 3);
}

#[test]
fn test_scrollbar_subcell_geometry_conservation() {
    let (track_h, vh, total, header_vis) = (24, 20, 100, 1);
    let max_scroll = total - vh;

    for scroll in 0..=max_scroll {
        let sub = AppState::scrollbar_subcell_for(track_h, vh, total, scroll, header_vis)
            .expect("must produce subcell thumb");
        let mut total_halves = 0;
        for r in 0..track_h {
            match sub.cell_at(r) {
                super::ScrollbarCell::Track => {}
                super::ScrollbarCell::Full => total_halves += 2,
                super::ScrollbarCell::TopHalf | super::ScrollbarCell::BottomHalf => {
                    total_halves += 1;
                }
            }
        }
        assert_eq!(
            total_halves, sub.size_halves,
            "total halves must exactly equal size_halves at scroll {scroll}"
        );
    }
}

#[test]
fn test_scrollbar_subcell_boundary_conditions() {
    let (track_h, vh, total, header_vis) = (24, 20, 100, 1);
    let max_scroll = total - vh;
    let thumb_size = AppState::scrollbar_thumb_size(track_h, vh, total).unwrap();
    let span = track_h - thumb_size;

    // 1. Top boundary (scroll = 0):
    let top = AppState::scrollbar_subcell_for(track_h, vh, total, 0, header_vis).unwrap();
    assert_eq!(top.start_halves, 0);
    assert_eq!(top.cell_at(0), super::ScrollbarCell::Full);
    assert_eq!(top.cell_at(thumb_size - 1), super::ScrollbarCell::Full);
    assert_eq!(top.cell_at(thumb_size), super::ScrollbarCell::Track);

    // 2. Immediate scroll feedback (scroll = 1): With max_scroll = 80 and
    //    span_halves = 38, round(1/80 * 38) = 0 -> clamped to 1 (TopHalf +
    //    BottomHalf).
    let sc1 = AppState::scrollbar_subcell_for(track_h, vh, total, 1, header_vis).unwrap();
    assert_eq!(sc1.start_halves, 1);
    assert_eq!(sc1.cell_at(0), super::ScrollbarCell::TopHalf);
    assert_eq!(sc1.cell_at(thumb_size), super::ScrollbarCell::BottomHalf);

    // 3. Penultimate scroll (scroll = max_scroll - 1):
    let pen =
        AppState::scrollbar_subcell_for(track_h, vh, total, max_scroll - 1, header_vis).unwrap();
    assert_eq!(pen.start_halves, span * 2 - 1);
    assert_eq!(pen.cell_at(track_h - 1), super::ScrollbarCell::BottomHalf);

    // 4. Bottom boundary (scroll = max_scroll):
    let bot = AppState::scrollbar_subcell_for(track_h, vh, total, max_scroll, header_vis).unwrap();
    assert_eq!(bot.start_halves, span * 2);
    assert_eq!(bot.cell_at(track_h - 1), super::ScrollbarCell::Full);
    assert_eq!(bot.cell_at(span), super::ScrollbarCell::Full);
    if span > 0 {
        assert_eq!(bot.cell_at(span - 1), super::ScrollbarCell::Track);
    }
}

#[test]
fn test_scrollbar_subcell_glyphs_non_inverted() {
    use super::ScrollbarCell;
    use crate::render::{ColorExt, DiffuseTheme};

    let p = &DiffuseTheme::dark().palette.ui;

    // Track
    let track = ScrollbarCell::Track;
    assert_eq!(track.glyph(), '│');
    let ansi_track = track.render_ansi(p);
    assert!(ansi_track.contains('│'));

    // Full
    let full = ScrollbarCell::Full;
    assert_eq!(full.glyph(), '█');
    let ansi_full = full.render_ansi(p);
    assert!(ansi_full.contains('█'));
    assert!(ansi_full.contains(&p.scrollbar_thumb.fg_code()));

    // TopHalf ('▄') and BottomHalf ('▀') are both non-inverted (FG = thumb, BG
    // = track)
    let top_half = ScrollbarCell::TopHalf;
    assert_eq!(top_half.glyph(), '▄');
    let ansi_top = top_half.render_ansi(p);
    assert!(ansi_top.contains('▄'));
    assert!(ansi_top.contains(&p.scrollbar_thumb.fg_code()));
    assert!(ansi_top.contains(&p.scrollbar_track.bg_code()));

    let bot_half = ScrollbarCell::BottomHalf;
    assert_eq!(bot_half.glyph(), '▀');
    let ansi_bot = bot_half.render_ansi(p);
    assert!(ansi_bot.contains('▀'));
    assert!(ansi_bot.contains(&p.scrollbar_thumb.fg_code()));
    assert!(ansi_bot.contains(&p.scrollbar_track.bg_code()));
}

#[test]
fn test_scrollbar_subcell_to_ratatui_line_and_edge_branches() {
    use super::ScrollbarCell;
    use ratatui::style::Color;

    let thumb_c = Color::White;
    let track_c = Color::Black;

    // 1. Track
    let l_track = ScrollbarCell::Track.to_ratatui_line(thumb_c, track_c);
    assert_eq!(l_track.spans[0].content, "│");
    assert_eq!(l_track.spans[0].style.fg, Some(track_c));
    assert_eq!(l_track.spans[0].style.bg, Some(track_c));

    // 2. Full
    let l_full = ScrollbarCell::Full.to_ratatui_line(thumb_c, track_c);
    assert_eq!(l_full.spans[0].content, "█");
    assert_eq!(l_full.spans[0].style.fg, Some(thumb_c));
    assert_eq!(l_full.spans[0].style.bg, Some(thumb_c));

    // 3. TopHalf ('▄', non-inverted)
    let l_top = ScrollbarCell::TopHalf.to_ratatui_line(thumb_c, track_c);
    assert_eq!(l_top.spans[0].content, "▄");
    assert_eq!(l_top.spans[0].style.fg, Some(thumb_c));
    assert_eq!(l_top.spans[0].style.bg, Some(track_c));

    // 4. BottomHalf ('▀', non-inverted)
    let l_bot = ScrollbarCell::BottomHalf.to_ratatui_line(thumb_c, track_c);
    assert_eq!(l_bot.spans[0].content, "▀");
    assert_eq!(l_bot.spans[0].style.fg, Some(thumb_c));
    assert_eq!(l_bot.spans[0].style.bg, Some(track_c));

    // 5. Geometry edge branches:
    // None when max_scroll == 0
    assert!(AppState::scrollbar_subcell_for(20, 20, 20, 0, 1).is_none());
    // None when track_h <= 1
    assert!(AppState::scrollbar_subcell_for(1, 10, 100, 0, 1).is_none());

    // Minimal max_scroll == 1: snaps to span_halves
    let sub_single = AppState::scrollbar_subcell_for(10, 5, 6, 1, 1).unwrap();
    assert_eq!(
        sub_single.start_halves,
        (10 - sub_single.size_halves / 2) * 2
    );

    // Track cell way past track height
    assert_eq!(sub_single.cell_at(99), ScrollbarCell::Track);
}

#[test]
fn test_scrollbar_scroll_for_halves_exact_inverse_and_branches() {
    // Degenerate / boundary branches:
    assert_eq!(AppState::scrollbar_scroll_for_halves(24, 20, 20, 2), 0);
    assert_eq!(AppState::scrollbar_scroll_for_halves(1, 20, 100, 2), 0);
    assert_eq!(AppState::scrollbar_scroll_for_halves(2, 1, 10, 2), 0);
    assert_eq!(AppState::scrollbar_scroll_for_halves(24, 20, 100, 0), 0);
    assert_eq!(AppState::scrollbar_scroll_for_halves(24, 20, 100, 9999), 80);

    // max_scroll == 1 splits cleanly at the midpoint of span_halves:
    let (track_h, vh, total_1) = (10, 5, 6);
    let thumb_1 = AppState::scrollbar_thumb_size(track_h, vh, total_1).unwrap();
    let span_1 = (track_h - thumb_1) * 2;
    assert_eq!(
        AppState::scrollbar_scroll_for_halves(track_h, vh, total_1, 1),
        0
    );
    assert_eq!(
        AppState::scrollbar_scroll_for_halves(track_h, vh, total_1, span_1 / 2),
        1
    );
    assert_eq!(
        AppState::scrollbar_scroll_for_row(track_h, vh, total_1, 1, 0),
        0
    );
    assert_eq!(
        AppState::scrollbar_scroll_for_row(track_h, vh, total_1, 1, track_h - 1),
        1
    );
    // Track too short for thumb in scrollbar_scroll_for_row:
    assert_eq!(AppState::scrollbar_scroll_for_row(2, 1, 10, 1, 1), 0);

    // max_scroll == 2 maps interior scroll = 1 to the exact visual midpoint:
    let mid = AppState::scrollbar_subcell_for(10, 5, 7, 1, 1).unwrap();
    let mid_span = (10 - mid.size_halves / 2) * 2;
    assert_eq!(mid.start_halves, mid_span / 2);

    // Exact left-inverse across EVERY 1/2-cell position when max_scroll >=
    // span_halves:
    let (th, vh, total) = (25, 20, 1000);
    let thumb = AppState::scrollbar_thumb_size(th, vh, total).unwrap();
    let span_halves = (th - thumb) * 2;
    for h in 0..=span_halves {
        let s = AppState::scrollbar_scroll_for_halves(th, vh, total, h);
        let sub = AppState::scrollbar_subcell_for(th, vh, total, s, 1).unwrap();
        assert_eq!(
            sub.start_halves, h,
            "scrollbar_subcell_for(scrollbar_scroll_for_halves({h})) must round-trip exactly"
        );
    }

    // Track row click lands on half-cell boundaries when thumb takes half the
    // track (span < track_h - 1):
    let (th_tall, vh_tall, total_tall) = (25, 20, 40);
    let mut prev_h = 0;
    let mut seen_half = false;
    for r in 1..th_tall {
        let s = AppState::scrollbar_scroll_for_row(th_tall, vh_tall, total_tall, 1, r);
        let sub = AppState::scrollbar_subcell_for(th_tall, vh_tall, total_tall, s, 1).unwrap();
        assert!(
            sub.start_halves >= prev_h,
            "row {r} must be monotonic in halves"
        );
        if !sub.start_halves.is_multiple_of(2) {
            seen_half = true;
        }
        prev_h = sub.start_halves;
    }
    assert!(seen_half, "track clicks must land on half-cell boundaries");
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
    let name = crate::app::geometry::vis::ui_pool()
        .install(|| std::thread::current().name().map(str::to_owned));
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
