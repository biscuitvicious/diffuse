use std::{collections::HashMap, path::PathBuf};

use crate::{
    app::{AppState, temp_notes_path, tests::sample_output},
    command::TuiCommand,
    core::{
        PipelineOptions,
        pipeline::{PipelineInput, run_pipeline_full},
        wire::PipelineOutput,
    },
    render::DiffuseTheme,
};

fn trailing_gap_output() -> PipelineOutput {
    let diff = r#"diff --git a/sample.rs b/sample.rs
index 1111111..2222222 100644
--- a/sample.rs
+++ b/sample.rs
@@ -1,5 +1,6 @@
 // line 1
 // line 2
+// inserted
 // line 3
 // line 4
 // line 5
"#;
    // The inserted line shifts new-side numbering by one: new line (i)
    // carries old line (i-1)'s text below the insertion, keeping the tape's
    // declared matching consistent (padding positions agree on both sides).
    let new_lines: Vec<String> = (1..=15)
        .map(|i| {
            if i == 3 {
                "// inserted".to_string()
            } else if i < 3 {
                format!("// line {i}")
            } else {
                format!("// line {}", i - 1)
            }
        })
        .collect();
    let old_lines: Vec<String> = (1..=14).map(|i| format!("// line {i}")).collect();
    let contents = [(PathBuf::from("sample.rs"), new_lines.join("\n") + "\n")]
        .into_iter()
        .collect();
    let old_contents = [(PathBuf::from("sample.rs"), old_lines.join("\n") + "\n")]
        .into_iter()
        .collect();
    run_pipeline_full(
        diff,
        Some(contents),
        Some(old_contents),
        PipelineOptions::default(),
    )
}

#[test]
fn test_scrollbar_column_click_on_divider_row_seeks() {
    // The scrollbar owns its column: a click there seeks even when it
    // lands on a divider row, and must not expand the gap.
    let diff = r#"diff --git a/sample.rs b/sample.rs
index 1111111..2222222 100644
--- a/sample.rs
+++ b/a.rs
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
    let mut state = AppState::new(
        output,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    state.render_frame(80, 16);
    let cw = state.last_content_width;
    let ho = state.last_viewport_start;
    let vh = state.viewport_height;
    let (starts, _, _, total) = state.visual_geometry(cw);
    let max_scroll = total.saturating_sub(vh);
    assert!(
        max_scroll >= 2,
        "need scroll room for a seek, got {max_scroll}"
    );
    let div_flat = state
        .hunk_starts
        .iter()
        .find(|hs| hs.file == 0 && hs.hunk == 1)
        .unwrap()
        .flat;
    let div_screen = starts[div_flat].saturating_sub(state.scroll);
    let track_h = 16;
    let (_, _, thumb_off, thumb_size, _) = state.render_diff_viewport_lines(80, vh, track_h);
    assert!(
        div_screen < vh,
        "divider must be in the viewport for this scenario"
    );
    assert!(
        ho + div_screen >= thumb_off + thumb_size,
        "divider must sit on a track row (below the top thumb), got screen {div_screen}"
    );
    let gap_before = state.hunk_leading_gap(0, 1);
    assert!(gap_before > 0, "need a hidden gap to prove no-expand");

    state.execute(TuiCommand::MouseClick {
        row: ho + div_screen,
        col: cw,
        shift: false,
        ctrl: false,
    });

    assert!(
        state.is_dragging_scrollbar,
        "scrollbar column must start a drag even on divider rows"
    );
    assert_ne!(
        state.scroll, 0,
        "scrollbar column click on a divider row must seek"
    );
    assert_eq!(
        state.hunk_leading_gap(0, 1),
        gap_before,
        "scrollbar column click must not expand the gap"
    );
}

#[test]
fn test_scrollbar_click_seeks_from_pointer_row() {
    // Click and drag share one exact mapping: every bar-column click
    // seeks to the pointer row's scroll, thumb or track alike.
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
    state.render_frame(80, 30);
    let vh = state.viewport_height;
    let track_h = state.screen_height;
    state.scroll_to_visual(20);
    state.render_frame(80, 30);
    let scrolled = state.scroll;
    assert!(
        scrolled > 0,
        "must be scrolled into the interior, got {scrolled}"
    );
    let cw = state.last_content_width;
    let (counts, _, _, total) = state.visual_geometry(cw);
    let header_vis = counts.first().copied().unwrap_or(1);
    let max_scroll = total.saturating_sub(vh);

    // Clicking the track seeks exactly according to the formula: the mapping
    // uses the pointer row on the full-height scrollbar track.
    let sub = AppState::scrollbar_subcell_for(track_h, vh, total, scrolled, header_vis)
        .expect("scrollbar must apply");
    let track_row = (1..track_h - 1)
        .find(|&r| sub.cell_at(r) == crate::app::geometry::ScrollbarCell::Track)
        .expect("need an empty interior track row");
    let want = AppState::scrollbar_scroll_for_row(track_h, vh, total, header_vis, track_row);
    state.execute(TuiCommand::MouseClick {
        row: track_row,
        col: cw,
        shift: false,
        ctrl: false,
    });
    assert!(
        state.is_dragging_scrollbar,
        "bar-column click must start a drag"
    );
    assert_eq!(
        state.scroll, want,
        "bar-column click on empty track must seek to the pointer row"
    );

    // Return to mid-file where row 0 is empty track and verify clicking row 0
    // seeks to the top.
    state.scroll_to_visual(scrolled);
    state.execute(TuiCommand::MouseClick {
        row: 0,
        col: cw,
        shift: false,
        ctrl: false,
    });
    assert_eq!(state.scroll, 0, "top row click must seek to the top");

    state.execute(TuiCommand::MouseClick {
        row: track_h - 1,
        col: cw,
        shift: false,
        ctrl: false,
    });
    assert_eq!(
        state.scroll, max_scroll,
        "last row click must seek to max scroll"
    );
}

#[test]
fn test_scrollbar_click_on_thumb_does_not_snap() {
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
    state.render_frame(80, 30);
    let vh = state.viewport_height;
    let track_h = state.screen_height;
    state.scroll_to_visual(20);
    state.render_frame(80, 30);
    let scrolled = state.scroll;
    assert_eq!(scrolled, 20);
    let cw = state.last_content_width;
    let (counts, _, _, total) = state.visual_geometry(cw);
    let header_vis = counts.first().copied().unwrap_or(1);
    let sub = AppState::scrollbar_subcell_for(track_h, vh, total, scrolled, header_vis)
        .expect("scrollbar must apply");
    assert!(sub.size_halves >= 6, "need thumb size of at least 3 rows");

    // Click on the lowest rendered thumb cell
    let last_thumb_row = (0..track_h)
        .rev()
        .find(|&r| sub.cell_at(r) != crate::app::geometry::ScrollbarCell::Track)
        .expect("thumb must cover at least one row");
    let expected_grab = (last_thumb_row * 2) as isize - sub.start_halves as isize;
    state.execute(TuiCommand::MouseClick {
        row: last_thumb_row,
        col: cw,
        shift: false,
        ctrl: false,
    });

    assert!(
        state.is_dragging_scrollbar,
        "click must start scrollbar drag"
    );
    assert_eq!(
        state.scrollbar_drag_grab,
        Some(expected_grab),
        "grab offset must record signed half-row distance from thumb start"
    );
    assert_eq!(
        state.scroll, 20,
        "clicking on the thumb must not adjust scroll position (no snap)"
    );

    // Dragging down by 1 row moves thumb by 2 halves while preserving sub-cell
    // phase
    state.execute(TuiCommand::MouseDrag {
        row: last_thumb_row + 1,
        col: cw,
        shift: false,
    });
    let want_scroll =
        AppState::scrollbar_scroll_for_halves(track_h, vh, total, sub.start_halves + 2);
    assert_eq!(
        state.scroll, want_scroll,
        "dragging must move relative to half-row grab offset"
    );

    // Releasing clears drag and grab state
    state.execute(TuiCommand::EndMouseDrag);
    assert!(!state.is_dragging_scrollbar);
    assert_eq!(state.scrollbar_drag_grab, None);

    // Clicking outside the thumb on the track (at top row 0) MUST snap
    // immediately
    assert_eq!(sub.cell_at(0), crate::app::geometry::ScrollbarCell::Track);
    state.execute(TuiCommand::MouseClick {
        row: 0,
        col: cw,
        shift: false,
        ctrl: false,
    });
    assert!(state.is_dragging_scrollbar);
    assert_eq!(state.scroll, 0, "clicking on empty track must snap");
}

#[test]
fn test_scrollbar_drag_follows_formula_monotonically() {
    // Dragging maps pointer rows to scrolls exactly, monotonically, with
    // exact extremes — no flats, no jumps.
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
    state.render_frame(80, 24);
    let vh = state.viewport_height;
    let track_h = state.screen_height;
    state.scroll_to_visual(20);
    state.render_frame(80, 24);
    assert!(state.scroll > 0, "must be scrolled into the interior");
    let cw = state.last_content_width;
    let (counts, _, _, total) = state.visual_geometry(cw);
    let header_vis = counts.first().copied().unwrap_or(1);
    let max_scroll = total.saturating_sub(vh);
    assert!(max_scroll >= track_h, "need room for a strict sweep");

    let sub = AppState::scrollbar_subcell_for(track_h, vh, total, state.scroll, header_vis)
        .expect("scrollbar must apply");
    let top_thumb_row = (0..track_h)
        .find(|&r| sub.cell_at(r) != crate::app::geometry::ScrollbarCell::Track)
        .expect("thumb must cover at least one row");
    let expected_grab = (top_thumb_row * 2) as isize - sub.start_halves as isize;
    state.execute(TuiCommand::MouseClick {
        row: top_thumb_row,
        col: cw,
        shift: false,
        ctrl: false,
    });
    assert!(state.is_dragging_scrollbar);
    assert_eq!(state.scrollbar_drag_grab, Some(expected_grab));

    let mut prev = usize::MAX;
    let mut first = true;
    for r in 0..track_h {
        state.execute(TuiCommand::MouseDrag {
            row: r,
            col: cw,
            shift: false,
        });
        let want = if r == 0 {
            0
        } else if r >= track_h - 1 {
            max_scroll
        } else {
            let target_halves = ((r * 2) as isize - expected_grab).max(0) as usize;
            AppState::scrollbar_scroll_for_halves(track_h, vh, total, target_halves)
        };
        assert_eq!(
            state.scroll, want,
            "drag to row {r} must follow the half-cell formula"
        );
        if first {
            assert_eq!(want, 0, "row 0 must yield scroll 0");
            first = false;
        } else {
            assert!(
                state.scroll >= prev,
                "dragging down must never move up, row {r}"
            );
        }
        prev = state.scroll;
    }
    assert_eq!(prev, max_scroll, "last row must yield max scroll");
}

#[test]
fn test_scrollbar_drag_extremes_from_any_grab() {
    // Pointer rows 0 and H-1 always mean scroll 0 and max scroll,
    // regardless of where the thumb was grabbed.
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
    state.render_frame(80, 24);
    let vh = state.viewport_height;
    let track_h = state.screen_height;
    state.scroll_to_visual(20);
    state.render_frame(80, 24);
    let scrolled = state.scroll;
    assert!(scrolled > 1, "must start mid-content, got {scrolled}");
    let cw = state.last_content_width;
    let (counts, _, _, total) = state.visual_geometry(cw);
    let header_vis = counts.first().copied().unwrap_or(1);
    let max_scroll = total.saturating_sub(vh);
    let sub = AppState::scrollbar_subcell_for(track_h, vh, total, scrolled, header_vis)
        .expect("scrollbar must apply");
    assert!(sub.size_halves >= 4, "need a valid thumb for this scenario");
    let top_row = (0..track_h)
        .find(|&r| sub.cell_at(r) != crate::app::geometry::ScrollbarCell::Track)
        .expect("thumb top row");
    let bot_row = (0..track_h)
        .rev()
        .find(|&r| sub.cell_at(r) != crate::app::geometry::ScrollbarCell::Track)
        .expect("thumb bottom row");

    // Grab the thumb's top or bottom edge, then drag to both extremes.
    for grab_row in [top_row, bot_row] {
        state.scroll_to_visual(scrolled);
        state.execute(TuiCommand::MouseClick {
            row: grab_row,
            col: cw,
            shift: false,
            ctrl: false,
        });
        state.execute(TuiCommand::MouseDrag {
            row: 0,
            col: cw,
            shift: false,
        });
        assert_eq!(state.scroll, 0, "row 0 must yield scroll 0 from any grab");

        state.execute(TuiCommand::MouseDrag {
            row: track_h - 1,
            col: cw,
            shift: false,
        });
        assert_eq!(
            state.scroll, max_scroll,
            "last row must yield max scroll from any grab"
        );
        state.execute(TuiCommand::EndMouseDrag);
    }
}

#[test]
fn test_scrollbar_touch_scroll_inverts_and_scales_speed() {
    let mut diff =
        String::from("diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,1 +1,100 @@\n-old\n");
    for i in 1..=100 {
        diff.push_str(&format!("+line {i}\n"));
    }
    let out = run_pipeline_full(&diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        out,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.render_frame(50, 20);
    let cw = state.last_content_width;
    let track_h = state.screen_height;
    let vh = state.viewport_height;
    let total_vis = state.cached_geometry(cw).total_vis_lines;
    let expected_step = AppState::scrollbar_step(track_h, vh, total_vis, 3);

    assert_eq!(state.scroll, 0);

    // In scrollbar column (col >= cw), MouseScrollUp (finger moving down on
    // mobile touch) scrolls DOWN by the scaled track step:
    state.execute(TuiCommand::MouseScrollUp {
        n: 3,
        row: 10,
        col: cw,
    });
    assert_eq!(state.scroll, expected_step);

    // In penultimate column (col == cw - 1), MouseScrollDown also operates the
    // scrollbar during drag gestures:
    state.execute(TuiCommand::MouseScrollDown {
        n: 3,
        row: 10,
        col: cw.saturating_sub(1),
    });
    assert_eq!(state.scroll, 0);

    // In content area further in (col < cw - 1), normal viewport scrolling
    // applies:
    state.execute(TuiCommand::MouseScrollDown {
        n: 3,
        row: 10,
        col: cw.saturating_sub(2),
    });
    assert_eq!(state.scroll, 3);

    // Tapping / clicking in the penultimate column (col == cw - 1) must NOT
    // activate scrollbar dragging:
    state.execute(TuiCommand::MouseClick {
        row: 10,
        col: cw.saturating_sub(1),
        shift: false,
        ctrl: false,
    });
    assert!(
        !state.is_dragging_scrollbar,
        "clicking penultimate column must not be treated as scrollbar"
    );

    // Tapping / clicking in the scrollbar column (col >= cw) DOES activate
    // scrollbar:
    state.execute(TuiCommand::MouseClick {
        row: 10,
        col: cw,
        shift: false,
        ctrl: false,
    });
    assert!(
        state.is_dragging_scrollbar,
        "clicking scrollbar column must activate scrollbar"
    );
}

#[test]
fn test_scrollbar_touch_scroll_zero_cumulative_drift() {
    // Choose a diff where `max_scroll / span` has a large fractional part so
    // integer step rounding would accumulate several rows of drift over a full
    // track sweep.
    let mut diff =
        String::from("diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,1 +1,112 @@\n-old\n");
    for i in 1..=112 {
        diff.push_str(&format!("+line {i}\n"));
    }
    let out = run_pipeline_full(&diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        out,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.render_frame(50, 24);
    let cw = state.last_content_width;
    let track_h = state.screen_height;
    let vh = state.viewport_height;
    let total_vis = state.cached_geometry(cw).total_vis_lines;
    let max_scroll = total_vis.saturating_sub(vh);
    let thumb = AppState::scrollbar_thumb_size(track_h, vh, total_vis).expect("thumb");
    let span = track_h - thumb;
    assert_ne!(
        max_scroll % span,
        0,
        "test requires non-integer max_scroll/span, got {max_scroll}/{span}"
    );

    // Sweeping down `span` touch-scroll events must land on exact `max_scroll`
    // with the exact fractional position within floating-point epsilon of the
    // true proportional position (zero cumulative drift).
    for k in 1..=span {
        state.execute(TuiCommand::MouseScrollUp {
            n: 3,
            row: 10,
            col: cw,
        });
        let exact = (k as f64 / span as f64) * max_scroll as f64;
        let tracked = state
            .scrollbar_scroll_exact
            .expect("touch scroll must track exact position");
        assert!(
            (tracked - exact).abs() < 1e-9,
            "step {k}/{span} exact position drifted: got {tracked}, expected {exact}"
        );
        assert!(
            (state.scroll as f64 - exact).abs() <= 0.5 + 1e-9,
            "step {k}/{span} scroll {} drifted beyond 0.5 lines of {exact:.2}",
            state.scroll
        );
    }
    assert_eq!(
        state.scroll, max_scroll,
        "full downward sweep must hit max_scroll"
    );

    // Sweeping back up `span` events must return to exact 0.
    for k in (0..span).rev() {
        state.execute(TuiCommand::MouseScrollDown {
            n: 3,
            row: 10,
            col: cw,
        });
        let exact = (k as f64 / span as f64) * max_scroll as f64;
        let tracked = state
            .scrollbar_scroll_exact
            .expect("touch scroll must track exact position");
        assert!(
            (tracked - exact).abs() < 1e-9,
            "return step {k}/{span} exact position drifted: got {tracked}, expected {exact}"
        );
        assert!(
            (state.scroll as f64 - exact).abs() <= 0.5 + 1e-9,
            "return step {k}/{span} scroll {} drifted beyond 0.5 lines of {exact:.2}",
            state.scroll
        );
    }
    assert_eq!(state.scroll, 0, "full upward sweep must return to 0");

    // An intervening non-scrollbar scroll reseeds cleanly from `self.scroll`.
    state.execute(TuiCommand::MouseScrollUp {
        n: 3,
        row: 10,
        col: cw,
    });
    state.scroll_to_visual(10);
    state.execute(TuiCommand::MouseScrollUp {
        n: 3,
        row: 10,
        col: cw,
    });
    let expected_after_reseed = (10.0 + max_scroll as f64 / span as f64).round() as usize;
    assert_eq!(state.scroll, expected_after_reseed);
}

#[test]
fn test_gutter_expand_icon_hit_area_and_swallow() {
    let diff = r#"diff --git a/sample.rs b/sample.rs
index 1111111..2222222 100644
--- a/sample.rs
+++ b/sample.rs
@@ -1,3 +1,3 @@
 1
 2
 3
@@ -20,3 +20,3 @@
 20
 21
 22
"#;
    let old_lines: Vec<String> = (1..=30).map(|i| i.to_string()).collect();
    let contents: HashMap<PathBuf, String> =
        [(PathBuf::from("sample.rs"), old_lines.join("\n") + "\n")]
            .into_iter()
            .collect();
    let output = PipelineInput::new(diff)
        .with_new_content(contents.clone())
        .with_old_content(contents)
        .run();
    let mut state = AppState::new(
        output,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    )
    .with_expand_lines(6);
    state.render_frame(120, 30);
    let fi = 0;
    let gap = state.hunk_leading_gap(fi, 1);
    assert_eq!(gap, 14);

    let (starts, counts, seg_counts, _) = state.visual_geometry(state.last_content_width);
    let h2_hunk_start = state.hunk_starts[1].flat;
    let h2_div_vis = starts[h2_hunk_start];
    let div_segs = counts[h2_hunk_start].saturating_sub(seg_counts[h2_hunk_start]);
    let click_row =
        state.last_viewport_start + (h2_div_vis + div_segs).saturating_sub(state.scroll);

    // Park cursor on row 0
    state.row_idx = 0;
    state.vis_line = 0;

    // 1. Click at col 0 (on the ▲ icon): expands and swallows click (cursor
    //    stays on row 0)
    state.execute(TuiCommand::MouseClick {
        row: click_row,
        col: state.last_diff_x,
        shift: false,
        ctrl: false,
    });
    let gap_after_col0 = state.hunk_leading_gap(fi, 1);
    assert!(
        gap_after_col0 < gap,
        "col 0 click on expand arrow must trigger expansion"
    );
    assert_eq!(
        state.row_idx, 0,
        "expand icon click must be swallowed and not move cursor"
    );

    // 2. Click at col 1 (1 column right of the icon): expands and swallows
    //    click
    state.execute(TuiCommand::MouseClick {
        row: click_row,
        col: state.last_diff_x + 1,
        shift: false,
        ctrl: false,
    });
    let gap_after_col1 = state.hunk_leading_gap(fi, 1);
    assert!(
        gap_after_col1 < gap_after_col0,
        "col 1 click within hit area must trigger expansion"
    );
    assert_eq!(
        state.row_idx, 0,
        "expand icon hit area click must be swallowed and not move cursor"
    );

    // 3. Click at col 2 (outside the 2-col hit area): does NOT expand, moves
    //    cursor
    state.execute(TuiCommand::MouseClick {
        row: click_row,
        col: state.last_diff_x + 2,
        shift: false,
        ctrl: false,
    });
    assert_eq!(
        state.hunk_leading_gap(fi, 1),
        gap_after_col1,
        "col 2 click outside hit area must not expand"
    );
    assert_ne!(
        state.row_idx, 0,
        "click outside hit area must move cursor to clicked row"
    );
}

#[test]
fn test_file_header_indicator_hit_rectangle_three_chars_wide() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.render_frame(80, 20);
    let click_row = state.last_viewport_start;
    let c = crate::view::diff_grid::FILE_HEADER_INDICATOR_COL;

    // Col c - 2 (outside the 3-char hit rect) must NOT toggle collapse
    state.execute(TuiCommand::MouseClick {
        row: click_row,
        col: c - 2,
        shift: false,
        ctrl: false,
    });
    assert!(
        !state.collapsed_files.contains(&0),
        "col c-2 must not trigger file collapse"
    );

    // Col c + 2 (outside the 3-char hit rect) must NOT toggle collapse
    state.execute(TuiCommand::MouseClick {
        row: click_row,
        col: c + 2,
        shift: false,
        ctrl: false,
    });
    assert!(
        !state.collapsed_files.contains(&0),
        "col c+2 must not trigger file collapse"
    );

    // Col c - 1 (leading space) MUST toggle collapse
    state.execute(TuiCommand::MouseClick {
        row: click_row,
        col: c - 1,
        shift: false,
        ctrl: false,
    });
    assert!(
        state.collapsed_files.contains(&0),
        "col c-1 (leading space) must trigger file collapse"
    );

    // Col c + 1 (trailing space) MUST toggle collapse back
    state.execute(TuiCommand::MouseClick {
        row: click_row,
        col: c + 1,
        shift: false,
        ctrl: false,
    });
    assert!(
        !state.collapsed_files.contains(&0),
        "col c+1 (trailing space) must toggle file collapse back"
    );
}

#[test]
fn test_mouse_click_hunk_header_selects_hunk_divider() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.render_frame(120, 40);

    let (starts, _, _, _) = state.visual_geometry(state.last_content_width);
    let target_flat = state
        .hunk_starts
        .iter()
        .find(|hs| hs.file == 0 && hs.hunk == 0)
        .expect("must find hunk 0")
        .flat;
    let h0_div_vis = starts[target_flat];
    let click_row = state.last_viewport_start + h0_div_vis.saturating_sub(state.scroll);

    // Initial cursor is on row 0 (file header)
    state.row_idx = 0;
    state.vis_line = 0;

    // Click on column 0 of the hunk divider line (outside of any expand arrow)
    state.execute(TuiCommand::MouseClick {
        row: click_row,
        col: state.last_diff_x,
        shift: false,
        ctrl: false,
    });

    assert_eq!(
        state.row_idx, target_flat,
        "cursor must move to hunk start row"
    );
    assert_eq!(state.vis_line, 0, "vis_line must be on hunk divider");
    assert!(
        matches!(
            state.visual_target_at(state.row_idx, state.vis_line),
            Some(crate::app::notes::VisualTarget::HunkDivider {
                file_idx: 0,
                hunk_idx: 0
            })
        ),
        "visual target must be HunkDivider"
    );
}

#[test]
fn test_mouse_click_note_line_selects_note() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.row_idx = 1;
    state.vis_line = 0;
    state.note_draft = Some("Review this line".into());
    state.commit_note_draft().expect("note commit must succeed");

    state.render_frame(120, 40);
    let (starts, _, seg_counts, _) = state.visual_geometry(state.last_content_width);
    let cw = state.last_content_width;
    let div_lines = state.hunk_div_seg_count(0, 0, cw);
    let row_segs = seg_counts[1];

    let note_vis = starts[1] + div_lines + row_segs;
    let click_row = state.last_viewport_start + note_vis.saturating_sub(state.scroll);

    state.row_idx = 0;
    state.vis_line = 0;

    state.execute(TuiCommand::MouseClick {
        row: click_row,
        col: state.last_diff_x + 10,
        shift: false,
        ctrl: false,
    });

    assert_eq!(state.row_idx, 1, "cursor must move to row with the note");
    assert_eq!(
        state.vis_line,
        div_lines + row_segs,
        "vis_line must be at note callout line"
    );
    match state.visual_target_at(state.row_idx, state.vis_line) {
        Some(crate::app::notes::VisualTarget::Note { note, line_idx, .. }) => {
            assert_eq!(note.text, "Review this line");
            assert_eq!(line_idx, 0);
        }
        other => panic!("expected VisualTarget::Note, got {:?}", other),
    }
}

#[test]
fn test_mouse_click_multiline_note_selects_specific_line() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.row_idx = 1;
    state.vis_line = 0;
    state.note_draft = Some("Line 1\n\nLine 2".into());
    state.commit_note_draft().expect("note commit must succeed");

    state.render_frame(120, 40);
    let (starts, _, seg_counts, _) = state.visual_geometry(state.last_content_width);
    let cw = state.last_content_width;
    let div_lines = state.hunk_div_seg_count(0, 0, cw);
    let row_segs = seg_counts[1];

    let layout = state.note_callout_layout_for_row(1, cw);
    assert!(layout[0].1 >= 2, "note must have at least 2 visual lines");

    // Click on the second line of the note callout: div_lines + row_segs + 1
    let note_vis_l1 = starts[1] + div_lines + row_segs + 1;
    let click_row = state.last_viewport_start + note_vis_l1.saturating_sub(state.scroll);

    state.row_idx = 0;
    state.vis_line = 0;

    state.execute(TuiCommand::MouseClick {
        row: click_row,
        col: state.last_diff_x + 10,
        shift: false,
        ctrl: false,
    });

    assert_eq!(state.row_idx, 1);
    assert_eq!(state.vis_line, div_lines + row_segs + 1);
    match state.visual_target_at(state.row_idx, state.vis_line) {
        Some(crate::app::notes::VisualTarget::Note { note, line_idx, .. }) => {
            assert_eq!(note.text, "Line 1\n\nLine 2");
            assert_eq!(line_idx, 1);
        }
        other => panic!("expected VisualTarget::Note line 1, got {:?}", other),
    }
}

#[test]
fn test_mouse_click_diff_row_with_hunk_divider_selects_code_row() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.render_frame(120, 40);

    let (starts, _, _, _) = state.visual_geometry(state.last_content_width);
    let cw = state.last_content_width;
    let div_lines = state.hunk_div_seg_count(0, 0, cw);
    assert_eq!(div_lines, 1);

    // Click on the code row (after the hunk divider: starts[1] + div_lines)
    let code_vis = starts[1] + div_lines;
    let click_row = state.last_viewport_start + code_vis.saturating_sub(state.scroll);

    state.row_idx = 0;
    state.vis_line = 0;

    state.execute(TuiCommand::MouseClick {
        row: click_row,
        col: state.last_diff_x + 10,
        shift: false,
        ctrl: false,
    });

    assert_eq!(state.row_idx, 1);
    assert_eq!(state.vis_line, div_lines);
    assert!(
        matches!(
            state.visual_target_at(state.row_idx, state.vis_line),
            Some(crate::app::notes::VisualTarget::DiffRow { seg_idx: 0, .. })
        ),
        "visual target must be DiffRow, not HunkDivider"
    );
}

#[test]
fn test_mouse_click_end_of_hunks_divider_selects() {
    let mut state = AppState::new(
        trailing_gap_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.render_frame(120, 40);

    let fi = 0;
    let gap = state.hunk_trailing_gap(fi);
    assert!(gap > 0, "must have trailing gap");

    let last_row = state.last_row_of_file(fi);
    let (starts, _, _, _) = state.visual_geometry(state.last_content_width);
    let bottom_vis = starts[last_row];
    let click_row = state.last_viewport_start + bottom_vis.saturating_sub(state.scroll);

    // Initial cursor is at top
    state.row_idx = 0;
    state.vis_line = 0;

    // Click on col 0 of the end of hunks divider
    state.execute(TuiCommand::MouseClick {
        row: click_row,
        col: state.last_diff_x,
        shift: false,
        ctrl: false,
    });

    assert_eq!(
        state.row_idx, last_row,
        "cursor row must be last row of file"
    );
    assert_eq!(
        state.vis_line, 0,
        "vis_line must target the end of hunks divider"
    );
    assert!(
        matches!(
            state.visual_target_at(state.row_idx, state.vis_line),
            Some(crate::app::notes::VisualTarget::BottomGapDivider { file_idx: 0 })
        ),
        "visual target must be BottomGapDivider"
    );
}

#[test]
fn test_clicking_sticky_header_toggles_collapse() {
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
    state.last_viewport_start = 2;
    state.scroll_to_visual(8);

    assert!(
        !state.collapsed_files.contains(&0),
        "initially not collapsed"
    );

    // Click the collapse indicator on row 0 of the viewport (which shows sticky
    // a.rs header).
    let col = crate::view::diff_grid::FILE_HEADER_INDICATOR_COL;
    state.execute(TuiCommand::MouseClick {
        row: 2, // header offset (2) + viewport row (0) = 2
        col,
        shift: false,
        ctrl: false,
    });

    assert!(
        state.collapsed_files.contains(&0),
        "clicking sticky header indicator must toggle collapse"
    );
}

#[test]
fn test_clicking_sticky_hunk_header_selects_hunk() {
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
    state.last_viewport_start = 2;
    state.scroll_to_visual(8);
    state.row_idx = 8;

    // Viewport row 1 is the sticky hunk header.
    // Screen row is header offset (2) + viewport row (1) = 3.
    state.execute(TuiCommand::MouseClick {
        row: 3,
        col: 10,
        shift: false,
        ctrl: false,
    });

    let hunk_row = state.hunk_starts[0].flat;
    assert_eq!(
        state.row_idx, hunk_row,
        "clicking sticky hunk header must place cursor on hunk divider flat row"
    );
}

#[test]
fn test_hover_sticky_headers_raw_mode_and_bottom_gap_divider() {
    use ratatui::style::Color as RColor;

    let parsed = diffuse_render::parse_theme_str(
        r##"
        name = "hover-edge"
        inherits = "dark"
        [hover.file.file_header]
        bg = "#102030"
        [hover.row.file_header]
        bg = "#123456"
        [hover.row.hunk_divider]
        bg = "#654321"
        [hover.row.ctx]
        bg = "#334455"
        "##,
    )
    .expect("theme parses");
    let palette: &'static diffuse_render::ThemePalette = Box::leak(Box::new(parsed.palette));
    let theme = DiffuseTheme {
        name: "hover-edge",
        mode: parsed.mode,
        palette,
    };

    // Build a diff with enough lines to scroll into sticky file + hunk headers.
    let mut diff =
        String::from("diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,20 +1,20 @@\n");
    for i in 1..=20 {
        if i == 10 {
            diff.push_str("-old line 10\n+new line 10\n");
        } else {
            diff.push_str(&format!(" ctx line {i}\n"));
        }
    }
    let out = crate::core::pipeline::run_pipeline_full(
        &diff,
        None,
        None,
        crate::core::PipelineOptions::default(),
    );
    let mut state =
        AppState::new(out, "repo".into(), temp_notes_path(), theme).with_side_by_side(false);
    // Scroll down so both sticky file header (vp row 0) and sticky hunk
    // divider (vp row 1) are pinned, while keyboard cursor sits further down.
    let _ = state.render_to_buffer(80, 14);
    state.row_idx = state.flat.len() - 1;
    state.vis_line = 0;
    let _ = state.render_to_buffer(80, 14);
    let vp_top = state.last_viewport_start;
    assert!(state.sticky_header_info(state.last_content_width).is_some());

    // Hover directly over the sticky file header (vp row 0) -> lifts to
    // `hover.row.file_header.bg`.
    assert!(state.on_mouse_move(vp_top, 10));
    let buf_sticky_file = state.render_to_buffer(80, 14);
    assert_eq!(
        buf_sticky_file[(10, vp_top as u16)].bg,
        RColor::Rgb(0x12, 0x34, 0x56),
        "hovering sticky file header must use hover.row.file_header.bg"
    );

    // Hover directly over the sticky hunk divider (vp row 1) -> lifts to
    // `hover.row.hunk_divider.bg`.
    assert!(state.on_mouse_move(vp_top + 1, 10));
    let buf_sticky_hunk = state.render_to_buffer(80, 14);
    assert_eq!(
        buf_sticky_hunk[(10, (vp_top + 1) as u16)].bg,
        RColor::Rgb(0x65, 0x43, 0x21),
        "hovering sticky hunk divider must use hover.row.hunk_divider.bg"
    );

    // Raw diff mode: hover over raw hunk header (`@@ ... @@`) and a raw diff
    // row use `hover.row.ctx.bg` while keyboard cursor stays elsewhere.
    state.execute(TuiCommand::ToggleRawDiff);
    state.row_idx = state.flat.len() - 1;
    state.vis_line = 0;
    state.scroll = 0;
    let _ = state.render_to_buffer(80, 14);
    let raw_hunk_flat = state
        .flat
        .iter()
        .position(|r| r.is_hunk_divider())
        .expect("raw hunk divider");
    let raw_diff_flat = raw_hunk_flat + 1;
    let (starts, _, _, _) = state.visual_geometry(state.last_content_width);
    let raw_hunk_y = state.last_viewport_start + starts[raw_hunk_flat];
    let raw_diff_y = state.last_viewport_start + starts[raw_diff_flat];

    assert!(state.on_mouse_move(raw_hunk_y, 5));
    let buf_raw_hunk = state.render_to_buffer(80, 14);
    assert_eq!(
        buf_raw_hunk[(5, raw_hunk_y as u16)].bg,
        RColor::Rgb(0x33, 0x44, 0x55),
        "hovering raw hunk divider must use hover.row.ctx.bg"
    );

    assert!(state.on_mouse_move(raw_diff_y, 10));
    let buf_raw_diff = state.render_to_buffer(80, 14);
    assert_eq!(
        buf_raw_diff[(10, raw_diff_y as u16)].bg,
        RColor::Rgb(0x33, 0x44, 0x55),
        "hovering raw diff row must use hover.row.ctx.bg"
    );
}

#[test]
fn test_click_move_gutter_edge_branches() {
    use crate::core::{
        merge::RunKind,
        parse::{FileStatus, RowKind},
        wire::{MovSide, OutputFile, OutputHunk, OutputRow, OutputRun},
    };
    use diffuse_syntax::color::TokenColor;

    let long_text = format!("let moved_payload = \"{}\";", "x".repeat(120));
    let make_mov = |side: MovSide, ol: Option<u32>, nl: Option<u32>| OutputRow {
        kind: RowKind::Mov,
        mov_side: Some(side),
        old_line: ol,
        new_line: nl,
        runs: vec![OutputRun {
            kind: if side == MovSide::Src {
                RunKind::MovedSrc
            } else {
                RunKind::MovedTgt
            },
            color: TokenColor::Default,
            sgr: None,
            text: long_text.clone().into(),
        }],
        wholesale: false,
        group: None,
    };
    let output = PipelineOutput {
        files: vec![OutputFile {
            path: PathBuf::from("src/moved.rs"),
            status: FileStatus::Modified,
            old_line_count: 50,
            new_line_count: 50,
            hunks: vec![
                OutputHunk {
                    old_start: 10,
                    old_count: 1,
                    new_start: 10,
                    new_count: 0,
                    rows: vec![make_mov(MovSide::Src, Some(10), None)],
                },
                OutputHunk {
                    old_start: 40,
                    old_count: 0,
                    new_start: 40,
                    new_count: 1,
                    rows: vec![make_mov(MovSide::Tgt, None, Some(40))],
                },
            ],
            ..OutputFile::default()
        }],
        branch: "main".into(),
        untracked_skipped: Vec::new(),
    };
    let mut state = AppState::new(
        output,
        "repo".into(),
        temp_notes_path(),
        DiffuseTheme::dark(),
    );
    state.is_streaming = false;
    if state.is_side_by_side() {
        state.toggle_side_by_side();
    }
    let _ = state.render_to_buffer(80, 20);

    let src_idx = (0..state.flat.len())
        .find(|&i| {
            state.flat[i].is_diff_row()
                && state
                    .row_of(&state.flat[i])
                    .is_some_and(|r| r.mov_side == Some(MovSide::Src))
        })
        .expect("src mov row");
    let tgt_idx = state.opposing_move_row_idx(src_idx).expect("tgt mov row");

    let (starts, counts, seg_counts, _) = state.visual_geometry(state.last_content_width);
    assert!(
        seg_counts[src_idx] >= 2,
        "long moved row must wrap to at least 2 segments"
    );
    let buf = state.render_to_buffer(80, 20);
    let y_lo = state.last_viewport_start + starts[src_idx];
    let y_hi = y_lo + counts[src_idx];
    let (src_seg0_y, approx_x) = (y_lo..y_hi)
        .find_map(|y| {
            (0..buf.area.width)
                .find(|&x| buf[(x, y as u16)].symbol() == "≈")
                .map(|x| (y, x as usize))
        })
        .expect("must find ≈ on seg 0");
    let src_seg1_y = src_seg0_y + 1;

    // 1. Clicking mov_col on wrapped segment 1 must NOT jump.
    state.row_idx = 0;
    state.execute(TuiCommand::MouseClick {
        row: src_seg1_y,
        col: approx_x,
        shift: false,
        ctrl: false,
    });
    assert_eq!(
        state.row_idx, src_idx,
        "clicking mov gutter column on segment 1 must select row, not jump"
    );

    // 2. Ctrl-click on ≈ must NOT jump.
    state.row_idx = 0;
    state.execute(TuiCommand::MouseClick {
        row: src_seg0_y,
        col: approx_x,
        shift: false,
        ctrl: true,
    });
    assert_ne!(state.row_idx, tgt_idx, "ctrl-click on `≈` must not jump");

    // 3. Projection mode (Left): MovTgt is absent so clicking `≈` falls through.
    state.execute(TuiCommand::ToggleProjectionLeft);
    let _ = state.render_to_buffer(80, 20);
    let p_src = (0..state.flat.len())
        .find(|&i| {
            state.flat[i].is_diff_row()
                && state
                    .row_of(&state.flat[i])
                    .is_some_and(|r| r.mov_side == Some(MovSide::Src))
        })
        .expect("projected src mov row");
    assert_eq!(state.opposing_move_row_idx(p_src), None);
    let (p_starts, p_counts, _, _) = state.visual_geometry(state.last_content_width);
    let p_lo = state.last_viewport_start + p_starts[p_src];
    let p_hi = p_lo + p_counts[p_src];
    let p_buf = state.render_to_buffer(80, 20);
    let (p_y, p_approx_x) = (p_lo..p_hi)
        .find_map(|y| {
            (0..p_buf.area.width)
                .find(|&x| p_buf[(x, y as u16)].symbol() == "≈")
                .map(|x| (y, x as usize))
        })
        .expect("must find ≈ in left projection");
    state.row_idx = 0;
    state.execute(TuiCommand::MouseClick {
        row: p_y,
        col: p_approx_x,
        shift: false,
        ctrl: false,
    });
    assert_eq!(
        state.row_idx, p_src,
        "clicking `≈` with no opposing row in projection mode must select row"
    );

    // 4. Raw diff mode: mov gutter click does not jump.
    state.execute(TuiCommand::ToggleProjectionLeft);
    state.execute(TuiCommand::ToggleRawDiff);
    let _ = state.render_to_buffer(80, 20);
    let r_src = (0..state.flat.len())
        .find(|&i| {
            state.flat[i].is_diff_row()
                && state
                    .row_of(&state.flat[i])
                    .is_some_and(|r| r.mov_side == Some(MovSide::Src))
        })
        .expect("raw src mov row");
    let (r_starts, r_counts, _, _) = state.visual_geometry(state.last_content_width);
    let r_y = state.last_viewport_start + r_starts[r_src] + r_counts[r_src] - 1;
    state.row_idx = 0;
    state.execute(TuiCommand::MouseClick {
        row: r_y,
        col: approx_x,
        shift: false,
        ctrl: false,
    });
    assert_eq!(
        state.row_idx, r_src,
        "clicking old mov col in raw diff mode must select row, not jump"
    );
}
