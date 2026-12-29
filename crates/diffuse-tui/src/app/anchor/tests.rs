use std::path::PathBuf;

use crate::{
    app::{AppState, temp_notes_path, tests::two_hunk_gap_output},
    command::TuiCommand,
    core::pipeline::PipelineInput,
};

#[test]
fn test_hunk_divider_up_arrow_pinned_even_with_cursor_above() {
    // Regression: cursor sits on a row ABOVE the divider (typical after
    // scrolling/navigating); the render-time cursor clamp must not drag
    // scroll back and slide the divider down after an up-arrow expansion.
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
    let mut state = AppState::new(
        output,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    )
    .with_expand_lines(6);

    let fi = 0;

    // Park the cursor on an EARLY row of H1 (far above the H2 divider).
    // Small viewport so max_scroll > 0 and the render-time cursor clamp
    // has room to fight the divider pivot.
    let early_row = state
        .flat
        .iter()
        .position(|fr| {
            fr.file_idx == fi
                && !fr.is_file_header()
                && !fr.is_hunk_divider()
                && state.row_of(fr).is_some_and(|r| r.new_line == Some(1))
        })
        .expect("first content row must exist");
    state.jump_to_row(early_row, false);

    state.render_frame(300, 20);
    let div_flat = state
        .hunk_starts
        .iter()
        .find(|hs| hs.file == fi && hs.hunk == 1)
        .unwrap()
        .flat;
    let (starts, _, _, _) = state.visual_geometry(state.last_content_width);
    let div_screen_before = starts[div_flat].saturating_sub(state.scroll);
    assert!(
        div_screen_before < state.viewport_height,
        "divider must be on screen for this scenario"
    );
    let cursor_before = state.row_idx;
    let cursor_screen_before = starts[cursor_before].saturating_sub(state.scroll);
    let gap_before = state.hunk_leading_gap(fi, 1);
    let (_, counts, seg_counts, _) = state.visual_geometry(state.last_content_width);
    let div_segs = counts[div_flat].saturating_sub(seg_counts[div_flat]);
    let arrow_screen_row = state.last_viewport_start + div_screen_before + div_segs;
    state.execute(TuiCommand::MouseClick {
        row: arrow_screen_row,
        col: state.last_diff_x,
        shift: false,
        ctrl: false,
    });

    // Render like the real event loop does — this is where the clamp fired
    state.render_frame(300, 20);

    assert_eq!(
        state.hunk_leading_gap(fi, 1),
        gap_before.saturating_sub(6),
        "up arrow must have expanded 6 lines into the gap"
    );

    // Re-locate the divider: flat indices shifted with the inserted rows
    let div_flat_after = state
        .hunk_starts
        .iter()
        .find(|hs| hs.file == fi && hs.hunk == 1)
        .unwrap()
        .flat;
    let (starts_after, _, _, _) = state.visual_geometry(state.last_content_width);
    let div_screen_after = starts_after[div_flat_after].saturating_sub(state.scroll);
    assert_eq!(
        div_screen_after, div_screen_before,
        "divider must stay pinned even when the cursor is above it"
    );
    let cursor_screen_after = starts_after[state.row_idx].saturating_sub(state.scroll);
    assert_eq!(
        cursor_screen_after, cursor_screen_before,
        "cursor must retain its visual screen position when clicking an expansion arrow"
    );
}

#[test]
fn test_two_up_arrow_clicks_merge_with_wrapped_rows_and_lock_below_row() {
    // Static conversion of the exploratory worktree probe: two sequential
    // \u{25b2}\u{25b2} presses on a narrow screen with LONG context rows (they
    // wrap into several visual segments). The second press consumes the
    // remaining gap and merges; the row directly below the removed divider
    // must stay locked at its own pre-click screen position.
    let diff = r#"diff --git a/wide.rs b/wide.rs
index 1111111..2222222 100644
--- a/wide.rs
+++ b/wide.rs
@@ -1,8 +1,9 @@
 // line 1 -- padding padding padding padding padding padding padding padding
 // line 2 -- padding padding padding padding padding padding padding padding
 // line 3 -- padding padding padding padding padding padding padding padding
 // line 4 -- padding padding padding padding padding padding padding padding
+// inserted marker -- padding padding padding padding padding padding padding
 // line 5 -- padding padding padding padding padding padding padding padding
 // line 6 -- padding padding padding padding padding padding padding padding
 // line 7 -- padding padding padding padding padding padding padding padding
 // line 8 -- padding padding padding padding padding padding padding padding
@@ -19,9 +20,9 @@
 // line 19 -- padding padding padding padding padding padding padding padding
 // line 20 -- padding padding padding padding padding padding padding padding
 // line 21 -- padding padding padding padding padding padding padding padding
 // line 22 -- padding padding padding padding padding padding padding padding
-// line 23 old -- padding padding padding padding padding padding padding pad
+// line 23 new -- padding padding padding padding padding padding padding pad
 // line 24 -- padding padding padding padding padding padding padding padding
 // line 25 -- padding padding padding padding padding padding padding padding
 // line 26 -- padding padding padding padding padding padding padding padding
 // line 27 -- padding padding padding padding padding padding padding padding
"#;
    let pad = " -- padding padding padding padding padding padding padding padding";
    let mut old_lines = Vec::new();
    for i in 1..=40 {
        if i == 23 {
            old_lines.push(format!("// line 23 old{pad}"));
        } else {
            old_lines.push(format!("// line {i}{pad}"));
        }
    }
    let mut new_lines = Vec::new();
    for i in 1..=40 {
        if i == 5 {
            new_lines.push(format!("// inserted marker{pad}"));
        }
        if i == 24 {
            new_lines.push(format!("// line 23 new{pad}"));
        } else {
            new_lines.push(format!("// line {i}{pad}"));
        }
    }
    let contents = [(PathBuf::from("wide.rs"), new_lines.join("\n") + "\n")]
        .into_iter()
        .collect();
    let old_contents = [(PathBuf::from("wide.rs"), old_lines.join("\n") + "\n")]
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
    )
    .with_expand_lines(6);

    let fi = 0;
    assert_eq!(state.base_output.files[fi].hunks.len(), 2);
    // Anchor = first content row of H2 (the line directly below divider)
    let anchor_new_line = state.base_output.files[fi].hunks[1].rows[0]
        .new_line
        .expect("H2 must have rows");

    state.render_frame(50, 30);
    let cw = state.last_content_width;
    // Rows are long enough that they wrap into several visual segments.
    assert!(cw < 80, "scenario requires a narrow viewport");

    for click in 1..=2 {
        let gap = state.hunk_leading_gap(fi, 1);
        assert!(gap > 0, "click #{click}: gap must still be positive");
        let div_flat = state
            .hunk_starts
            .iter()
            .find(|hs| hs.file == fi && hs.hunk == 1)
            .unwrap()
            .flat;
        let (starts, counts, seg_counts, _) = state.visual_geometry(cw);
        let div_vis = starts[div_flat];
        // Park scroll so the divider sits mid-viewport with enough room below
        // to expand without clamping at max_scroll.
        state.scroll = div_vis.saturating_sub(8);
        let (starts, _counts2, _seg_counts2, _) = state.visual_geometry(cw);
        let dsy = starts[div_flat].saturating_sub(state.scroll);
        let div_segs = counts[div_flat].saturating_sub(seg_counts[div_flat]);
        let anchor_screen_pre = state
            .flat_pos_of_coord(fi, Some(anchor_new_line), None)
            .map(|p| starts[p] + div_segs - state.scroll)
            .expect("anchor must exist");

        let last_h0_flat = div_flat - 1;
        let last_h0_vis = starts[last_h0_flat] + seg_counts[last_h0_flat] - 1;
        let last_h0_sy = last_h0_vis.saturating_sub(state.scroll);
        state.execute(TuiCommand::MouseClick {
            row: state.last_viewport_start + last_h0_sy,
            col: 0,
            shift: false,
            ctrl: false,
        });

        let merged = state.base_output.files[fi].hunks.len() == 1;
        let (starts2, _c2, _s2, _) = state.visual_geometry(cw);
        let anchor_screen_post = state
            .flat_pos_of_coord(fi, Some(anchor_new_line), None)
            .map(|p| starts2[p].saturating_sub(state.scroll));

        if !merged {
            // Divider survived: it must stay pinned at its screen y.
            let div_vis2 = state
                .hunk_starts
                .iter()
                .find(|hs| hs.file == fi && hs.hunk == 1)
                .map(|hs| starts2[hs.flat])
                .unwrap();
            assert_eq!(
                div_vis2.saturating_sub(state.scroll),
                dsy,
                "click #{click}: divider must stay pinned"
            );
        } else {
            // Merge: the below-row must keep its own screen position.
            assert_eq!(
                anchor_screen_post,
                Some(anchor_screen_pre),
                "merged: row below the removed divider must stay locked"
            );
        }
    }
    assert_eq!(
        state.base_output.files[fi].hunks.len(),
        1,
        "two presses on a 10-line gap must fully consume and merge it"
    );
}

#[test]
fn test_hunk_bar_click_pivots_and_retains_cursor_visual_position() {
    let mut state = AppState::new(
        two_hunk_gap_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    )
    .with_expand_lines(4);
    state.render_frame(120, 16);
    state.scroll = 2;

    let fi = 0;
    let (starts, _, _, _) = state.visual_geometry(state.last_content_width);
    let div_flat = state
        .hunk_starts
        .iter()
        .find(|hs| hs.file == fi && hs.hunk == 1)
        .unwrap()
        .flat;
    let div_vis = starts[div_flat];
    let div_screen_y = div_vis.saturating_sub(state.scroll);
    let (_, counts, seg_counts, _) = state.visual_geometry(state.last_content_width);
    let div_segs = counts[div_flat].saturating_sub(seg_counts[div_flat]);
    let click_row = state.last_viewport_start + div_screen_y + div_segs;
    let col = 0;

    // 1. Cursor is BEFORE the hunk bar (e.g. line 3 in hunk 0)
    let line_3_flat = state
        .flat
        .iter()
        .position(|fr| fr.file_idx == fi && state.row_of(fr).is_some_and(|r| r.new_line == Some(3)))
        .unwrap();
    state.row_idx = line_3_flat;
    state.vis_line = 0;
    let cursor_screen_before = state.cursor_visual_line().saturating_sub(state.scroll);

    state.execute(TuiCommand::MouseClick {
        row: click_row,
        col,
        shift: false,
        ctrl: false,
    });

    let (starts_after, _, _, _) = state.visual_geometry(state.last_content_width);
    let div_flat_after = state
        .hunk_starts
        .iter()
        .find(|hs| hs.file == fi && hs.hunk == 1)
        .unwrap()
        .flat;
    let div_screen_after = starts_after[div_flat_after].saturating_sub(state.scroll);
    assert_eq!(
        div_screen_after, div_screen_y,
        "hunk bar must retain its visual screen position"
    );

    let cursor_screen_after = state.cursor_visual_line().saturating_sub(state.scroll);
    assert_eq!(
        cursor_screen_after, cursor_screen_before,
        "cursor must retain its visual screen position when before bar"
    );

    // 2. Cursor is AFTER the hunk bar (e.g. line 52 in hunk 1)
    let line_52_flat = state
        .flat
        .iter()
        .position(|fr| {
            fr.file_idx == fi && state.row_of(fr).is_some_and(|r| r.new_line == Some(52))
        })
        .unwrap();
    state.row_idx = line_52_flat;
    state.vis_line = 0;
    let cursor_screen_before2 = state.cursor_visual_line().saturating_sub(state.scroll);

    state.execute(TuiCommand::MouseClick {
        row: click_row,
        col,
        shift: false,
        ctrl: false,
    });

    let (starts_after2, _, _, _) = state.visual_geometry(state.last_content_width);
    let div_flat_after2 = state
        .hunk_starts
        .iter()
        .find(|hs| hs.file == fi && hs.hunk == 1)
        .unwrap()
        .flat;
    let div_screen_after2 = starts_after2[div_flat_after2].saturating_sub(state.scroll);
    assert_eq!(
        div_screen_after2, div_screen_y,
        "hunk bar must retain its visual screen position"
    );

    let cursor_screen_after2 = state.cursor_visual_line().saturating_sub(state.scroll);
    assert_eq!(
        cursor_screen_after2, cursor_screen_before2,
        "cursor must retain its visual screen position when after bar"
    );

    // 3. Cursor is ON the hunk bar
    state.row_idx = div_flat_after2;
    state.vis_line = 0;
    let cursor_screen_before3 = state.cursor_visual_line().saturating_sub(state.scroll);

    state.execute(TuiCommand::MouseClick {
        row: click_row,
        col,
        shift: false,
        ctrl: false,
    });

    let cursor_screen_after3 = state.cursor_visual_line().saturating_sub(state.scroll);
    assert_eq!(
        cursor_screen_after3, cursor_screen_before3,
        "cursor must retain its visual screen position when on bar"
    );
    let current_div_flat = state
        .hunk_starts
        .iter()
        .find(|hs| hs.file == fi && hs.hunk == 1)
        .unwrap()
        .flat;
    assert_eq!(
        state.row_idx, current_div_flat,
        "cursor must remain on the hunk bar"
    );
}

#[test]
fn test_hunk_bar_click_retains_cursor_visual_position_outside_screen_above_and_below() {
    let fi = 0;

    // 1. Cursor is ABOVE the screen (scrolled off top)
    {
        let mut state = AppState::new(
            two_hunk_gap_output(),
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        )
        .with_expand_lines(4);
        state.render_frame(120, 16);
        state.scroll = 6;

        let (starts, _, _, _) = state.visual_geometry(state.last_content_width);
        let div_flat = state
            .hunk_starts
            .iter()
            .find(|hs| hs.file == fi && hs.hunk == 1)
            .unwrap()
            .flat;
        let div_vis = starts[div_flat];
        let div_screen_y = (div_vis as isize) - (state.scroll as isize);
        let (_, counts, seg_counts, _) = state.visual_geometry(state.last_content_width);
        let div_segs = counts[div_flat].saturating_sub(seg_counts[div_flat]);
        let click_row =
            (state.last_viewport_start as isize + div_screen_y + div_segs as isize) as usize;
        let col = 0;

        // Park cursor on line 1 (starts[1] == 1). With scroll == 6, rel_y = 1 -
        // 6 = -5.
        state.row_idx = 1;
        state.vis_line = 0;
        let cursor_rel_before = (state.cursor_visual_line() as isize) - (state.scroll as isize);
        assert_eq!(
            cursor_rel_before, -5,
            "cursor should be 5 lines above screen"
        );

        state.execute(TuiCommand::MouseClick {
            row: click_row,
            col,
            shift: false,
            ctrl: false,
        });

        let (starts_after, _, _, _) = state.visual_geometry(state.last_content_width);
        let div_flat_after = state
            .hunk_starts
            .iter()
            .find(|hs| hs.file == fi && hs.hunk == 1)
            .unwrap()
            .flat;
        let div_screen_after = (starts_after[div_flat_after] as isize) - (state.scroll as isize);
        assert_eq!(
            div_screen_after, div_screen_y,
            "hunk bar must retain its screen position"
        );

        let cursor_rel_after = (state.cursor_visual_line() as isize) - (state.scroll as isize);
        assert_eq!(
            cursor_rel_after, cursor_rel_before,
            "cursor must retain its visual position when above screen"
        );
    }

    // 2. Cursor is BELOW the screen (scrolled past bottom)
    {
        let mut state = AppState::new(
            two_hunk_gap_output(),
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        )
        .with_expand_lines(4);
        state.render_frame(120, 16);
        state.scroll = 2;

        let (starts, _, _, _) = state.visual_geometry(state.last_content_width);
        let div_flat = state
            .hunk_starts
            .iter()
            .find(|hs| hs.file == fi && hs.hunk == 1)
            .unwrap()
            .flat;
        let div_vis = starts[div_flat];
        let div_screen_y = (div_vis as isize) - (state.scroll as isize);
        let (_, counts, seg_counts, _) = state.visual_geometry(state.last_content_width);
        let div_segs = counts[div_flat].saturating_sub(seg_counts[div_flat]);
        let click_row =
            (state.last_viewport_start as isize + div_screen_y + div_segs as isize) as usize;
        let col = 0;

        // Park cursor on last row in hunk 1. starts[last] is > 16. With scroll
        // == 2, rel_y > 16 (below screen).
        let last_hunk_row = state
            .flat
            .iter()
            .position(|fr| {
                fr.file_idx == fi && state.row_of(fr).is_some_and(|r| r.new_line == Some(57))
            })
            .unwrap();
        state.row_idx = last_hunk_row;
        state.vis_line = 0;
        let cursor_rel_before = (state.cursor_visual_line() as isize) - (state.scroll as isize);
        assert!(
            cursor_rel_before >= 16,
            "cursor should be below screen (>= vh=16)"
        );

        state.execute(TuiCommand::MouseClick {
            row: click_row,
            col,
            shift: false,
            ctrl: false,
        });

        let (starts_after, _, _, _) = state.visual_geometry(state.last_content_width);
        let div_flat_after = state
            .hunk_starts
            .iter()
            .find(|hs| hs.file == fi && hs.hunk == 1)
            .unwrap()
            .flat;
        let div_screen_after = (starts_after[div_flat_after] as isize) - (state.scroll as isize);
        assert_eq!(
            div_screen_after, div_screen_y,
            "hunk bar must retain its screen position"
        );

        let cursor_rel_after = (state.cursor_visual_line() as isize) - (state.scroll as isize);
        assert_eq!(
            cursor_rel_after, cursor_rel_before,
            "cursor must retain its visual position when below screen"
        );
    }
}

#[test]
fn test_collapsing_hunk_retains_cursor_visual_position_on_screen_and_outside_screen() {
    let fi = 0;

    // 1. Cursor ON SCREEN when collapsing
    {
        let mut state = AppState::new(
            two_hunk_gap_output(),
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        )
        .with_expand_lines(8);
        state.render_frame(120, 20);
        state.expand_hunk_below(fi, 0);

        state.scroll = 4;
        state.row_idx = 10;
        state.vis_line = 0;
        let cursor_rel_before = (state.cursor_visual_line() as isize) - (state.scroll as isize);

        state.execute(TuiCommand::ResetCurrentHunkContext);

        let cursor_rel_after = (state.cursor_visual_line() as isize) - (state.scroll as isize);
        assert_eq!(
            cursor_rel_after, cursor_rel_before,
            "collapsing hunk must retain cursor visual position on screen"
        );
    }

    // 2. Cursor ABOVE SCREEN when collapsing
    {
        let mut state = AppState::new(
            two_hunk_gap_output(),
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        )
        .with_expand_lines(8);
        state.render_frame(120, 10);
        state.expand_hunk_below(fi, 0);

        state.scroll = 10;
        state.row_idx = 2; // visual line ~2, scroll=10 -> rel_y ~ -8
        state.vis_line = 0;
        let cursor_rel_before = (state.cursor_visual_line() as isize) - (state.scroll as isize);
        assert!(cursor_rel_before < 0, "cursor must be above screen");

        state.execute(TuiCommand::ResetCurrentHunkContext);

        let cursor_rel_after = (state.cursor_visual_line() as isize) - (state.scroll as isize);
        assert_eq!(
            cursor_rel_after, cursor_rel_before,
            "collapsing hunk must retain cursor visual position above screen"
        );
    }

    // 3. Cursor BELOW SCREEN when collapsing
    {
        let mut state = AppState::new(
            two_hunk_gap_output(),
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        )
        .with_expand_lines(8);
        state.render_frame(120, 16);
        state.expand_hunk_below(fi, 0);

        state.scroll = 2;
        let last_hunk_row = state
            .flat
            .iter()
            .position(|fr| {
                fr.file_idx == fi && state.row_of(fr).is_some_and(|r| r.new_line == Some(57))
            })
            .unwrap();
        state.row_idx = last_hunk_row;
        state.vis_line = 0;
        let cursor_rel_before = (state.cursor_visual_line() as isize) - (state.scroll as isize);
        assert!(cursor_rel_before >= 16, "cursor must be below screen");

        state.execute(TuiCommand::ResetCurrentHunkContext);

        let cursor_rel_after = (state.cursor_visual_line() as isize) - (state.scroll as isize);
        assert_eq!(
            cursor_rel_after, cursor_rel_before,
            "collapsing hunk must retain cursor visual position below screen"
        );
    }
}

#[test]
fn test_expand_below_cursor_above_divider() {
    let fi = 0;

    // Verify cursor_visual_line exactly matches compute_geometry layout.
    let base_state = AppState::new(
        two_hunk_gap_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    for test_row in 0..base_state.flat.len() {
        let mut s = AppState::new(
            two_hunk_gap_output(),
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        s.render_frame(120, 25);
        s.row_idx = test_row;
        s.vis_line = 0;
        let cv = s.cursor_visual_line();
        let (starts, _, _, _) = s.visual_geometry(s.last_content_width);
        let expected = starts[test_row] + s.vis_line;
        assert_eq!(
            cv, expected,
            "cursor_visual_line mismatch at row {test_row}: cv={cv}, expected={expected}"
        );
    }

    for test_row in 0..base_state.flat.len() {
        // Test A: expand_hunk_below API retains visual cursor position
        {
            let mut state = AppState::new(
                two_hunk_gap_output(),
                "test_repo".into(),
                temp_notes_path(),
                crate::render::DiffuseTheme::dark(),
            )
            .with_expand_lines(4);
            state.render_frame(120, 16);
            state.scroll = 2;
            state.row_idx = test_row;
            state.vis_line = 0;
            let cursor_vis_before = state.cursor_visual_line();
            let cursor_rel_before = (cursor_vis_before as isize) - (state.scroll as isize);

            state.expand_hunk_below(fi, 0);
            state.render_frame(120, 16);

            let cursor_vis_after = state.cursor_visual_line();
            let cursor_rel_after = (cursor_vis_after as isize) - (state.scroll as isize);
            assert_eq!(
                cursor_rel_after, cursor_rel_before,
                "expand_hunk_below: cursor visual position must be retained for row {test_row}"
            );
        }

        // Test B: click ⇓ (expand context below hunk 0) retains visual cursor
        // position
        {
            let mut state = AppState::new(
                two_hunk_gap_output(),
                "test_repo".into(),
                temp_notes_path(),
                crate::render::DiffuseTheme::dark(),
            )
            .with_expand_lines(4);
            state.render_frame(120, 16);
            state.scroll = 2;
            state.row_idx = test_row;
            state.vis_line = 0;
            let cursor_vis_before = state.cursor_visual_line();
            let cursor_rel_before = (cursor_vis_before as isize) - (state.scroll as isize);

            let (starts, _, _, _) = state.visual_geometry(state.last_content_width);
            let div_flat = state
                .hunk_starts
                .iter()
                .find(|hs| hs.file == fi && hs.hunk == 1)
                .unwrap()
                .flat;
            let last_hunk0_flat = div_flat - 1;
            let row_vis = starts[last_hunk0_flat];
            let row_screen_y = (row_vis as isize) - (state.scroll as isize);
            let click_row = (state.last_viewport_start as isize + row_screen_y) as usize;

            state.execute(TuiCommand::MouseClick {
                row: click_row,
                col: state.last_diff_x,
                shift: false,
                ctrl: false,
            });
            state.render_frame(120, 16);

            let cursor_vis_after = state.cursor_visual_line();
            let cursor_rel_after = (cursor_vis_after as isize) - (state.scroll as isize);
            assert_eq!(
                cursor_rel_after, cursor_rel_before,
                "click ⇓: cursor visual position must be retained for row {test_row}"
            );
        }

        // Test C: click ⇑ on hunk 1 first row retains visual cursor position
        {
            let mut state = AppState::new(
                two_hunk_gap_output(),
                "test_repo".into(),
                temp_notes_path(),
                crate::render::DiffuseTheme::dark(),
            )
            .with_expand_lines(4);
            state.render_frame(120, 16);
            state.scroll = 2;
            state.row_idx = test_row;
            state.vis_line = 0;
            let cursor_vis_before = state.cursor_visual_line();
            let cursor_rel_before = (cursor_vis_before as isize) - (state.scroll as isize);

            let (starts, counts, seg_counts, _) = state.visual_geometry(state.last_content_width);
            let div_flat = state
                .hunk_starts
                .iter()
                .find(|hs| hs.file == fi && hs.hunk == 1)
                .unwrap()
                .flat;
            let div_vis = starts[div_flat];
            let div_segs = counts[div_flat].saturating_sub(seg_counts[div_flat]);
            let click_row = (state.last_viewport_start as isize
                + (div_vis as isize - state.scroll as isize)
                + div_segs as isize) as usize;

            state.execute(TuiCommand::MouseClick {
                row: click_row,
                col: state.last_diff_x,
                shift: false,
                ctrl: false,
            });
            state.render_frame(120, 16);

            let cursor_vis_after = state.cursor_visual_line();
            let cursor_rel_after = (cursor_vis_after as isize) - (state.scroll as isize);
            assert_eq!(
                cursor_rel_after, cursor_rel_before,
                "click ⇑: cursor visual position must be retained for row {test_row}"
            );
        }
    }
}
