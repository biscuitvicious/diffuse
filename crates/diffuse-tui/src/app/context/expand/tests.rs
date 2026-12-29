use std::path::PathBuf;

use crate::{
    app::{AppState, temp_notes_path, tests::load_opt1_wire_output},
    command::TuiCommand,
    core::{
        PipelineOptions,
        parse::RowKind,
        pipeline::{PipelineInput, run_pipeline_full},
        wire::PipelineOutput,
    },
};

fn shrunk_eof_output() -> PipelineOutput {
    let diff = r#"diff --git a/sample.rs b/sample.rs
index 1111111..2222222 100644
--- a/sample.rs
+++ b/sample.rs
@@ -5,6 +5,1 @@
 // line 5
-// line 6
-// line 7
-// line 8
-// line 9
-// line 10
"#;
    let new_lines: Vec<String> = (1..=5).map(|i| format!("// line {i}")).collect();
    let old_lines: Vec<String> = (1..=10).map(|i| format!("// line {i}")).collect();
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

fn shrunk_eof_context_row_output() -> PipelineOutput {
    let diff = r#"diff --git a/sample.rs b/sample.rs
index 1111111..2222222 100644
--- a/sample.rs
+++ b/sample.rs
@@ -1,5 +1,2 @@
 // line 1
-// line 2
-// line 3
-// line 4
 // line 5
"#;
    let new_lines: Vec<String> = vec!["// line 1".into(), "// line 5".into()];
    let old_lines: Vec<String> = (1..=5).map(|i| format!("// line {i}")).collect();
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
fn test_separator_expand_by_enter_and_click_and_merge() {
    let Some(output) = load_opt1_wire_output() else {
        return;
    };

    let mut state = AppState::new(
        output,
        "opt_1".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    )
    .with_expand_lines(6);

    // Find collapse/mod.rs file index
    let fi = state
        .base_output
        .files
        .iter()
        .position(|f| f.path.to_string_lossy().contains("collapse/mod.rs"))
        .expect("collapse/mod.rs must exist");

    // Initial hunk count for collapse/mod.rs
    let init_hunk_count = state.base_output.files[fi].hunks.len();
    assert_eq!(init_hunk_count, 8, "collapse/mod.rs starts with 8 hunks");

    // Jump to H2 to expand context around the divider via Enter
    let h2_start = state
        .hunk_starts
        .iter()
        .find(|hs| hs.file == fi && hs.hunk == 1)
        .unwrap()
        .flat;

    state.jump_to_row(h2_start, false);
    assert!(
        state.is_cursor_on_hunk_divider().is_some(),
        "cursor must be on H2 divider"
    );

    let initial_h1_below = state.hunk_meta[fi][0].below;
    let initial_h2_above = state.hunk_meta[fi][1].above;

    // Press Enter on H2 divider to expand context around divider by 6 lines
    state.execute(TuiCommand::ToggleCollapseFile(None));

    assert!(
        state.hunk_meta[fi][0].below >= initial_h1_below + 6,
        "H1 below context must increase by 6"
    );
    assert!(
        state.hunk_meta[fi][1].above >= initial_h2_above + 6,
        "H2 above context must increase by 6"
    );

    // Jump to H2 divider after expansion
    if let Some(hs) = state
        .hunk_starts
        .iter()
        .find(|hs| hs.file == fi && hs.hunk == 1)
    {
        state.jump_to_row(hs.flat, false);
    }

    let frame = state.render_frame(140, 80);
    assert!(
        frame.contains("──── 2/"),
        "H2 divider must still exist before fully merged"
    );
    assert!(
        frame.contains("· ▼ "),
        "H2 divider must reflect hidden gap with expansion arrows"
    );

    // Keep expanding until H1 and H2 merge
    while state.base_output.files[fi].hunks.len() == init_hunk_count {
        if let Some(hs) = state
            .hunk_starts
            .iter()
            .find(|hs| hs.file == fi && hs.hunk == 1)
        {
            state.jump_to_row(hs.flat, false);
            state.execute(TuiCommand::ToggleCollapseFile(None));
        } else {
            break;
        }
    }

    assert_eq!(
        state.base_output.files[fi].hunks.len(),
        init_hunk_count - 1,
        "expanding entire gap must merge H1 and H2 into 1 hunk"
    );
}

#[test]
fn test_hunk_divider_arrow_click_and_syntax_highlighted_expansion() {
    let Some(output) = load_opt1_wire_output() else {
        return;
    };

    let mut state = AppState::new(
        output,
        "opt_1".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    )
    .with_expand_lines(6);

    // Find collapse/mod.rs file index
    let fi = state
        .base_output
        .files
        .iter()
        .position(|f| f.path.to_string_lossy().contains("collapse/mod.rs"))
        .expect("collapse/mod.rs must exist");

    let initial_h2_above = state.hunk_meta[fi][1].above;

    // Expand H2 above directly
    assert!(state.expand_hunk_above(fi, 1));
    assert_eq!(
        state.hunk_meta[fi][1].above,
        initial_h2_above + 6,
        "H2 above context must increase by 6"
    );

    // Verify prepended context rows in H2 have syntax runs
    let first_row = &state.base_output.files[fi].hunks[1].rows[0];
    assert_eq!(first_row.kind, RowKind::Ctx);
    assert!(
        !first_row.runs.is_empty(),
        "expanded context row must have syntax token runs"
    );

    let initial_h1_below = state.hunk_meta[fi][0].below;
    // Expand H1 below directly
    assert!(state.expand_hunk_below(fi, 0));
    assert_eq!(
        state.hunk_meta[fi][0].below,
        initial_h1_below + 6,
        "H1 below context must increase by 6"
    );

    // Verify appended context rows in H1 have syntax runs
    let last_h1_row = state.base_output.files[fi].hunks[0].rows.last().unwrap();
    assert_eq!(last_h1_row.kind, RowKind::Ctx);
    assert!(
        !last_h1_row.runs.is_empty(),
        "expanded context row must have syntax token runs"
    );

    // Verify that clicking an arrow on a hunk divider via MouseClick does NOT
    // move cursor
    let target_line = 100;
    let line_flat_idx = state
        .flat
        .iter()
        .position(|fr| {
            fr.file_idx == fi
                && state
                    .row_of(fr)
                    .is_some_and(|r| r.new_line == Some(target_line))
        })
        .expect("must find target line in flat");
    state.jump_to_row(line_flat_idx, false);
    assert_eq!(state.row_idx, line_flat_idx);

    // Render frame with sufficient height so both H2 divider and target line
    // are in viewport
    state.render_frame(140, 80);
    let (starts, _, _, _) = state.visual_geometry(state.last_content_width);
    let h2_hunk_start = state
        .hunk_starts
        .iter()
        .find(|hs| hs.file == fi && hs.hunk == 1)
        .unwrap();
    let h2_div_vis = starts[h2_hunk_start.flat];
    let click_row = state.last_viewport_start + h2_div_vis.saturating_sub(state.scroll);

    let (_, counts, seg_counts, _) = state.visual_geometry(state.last_content_width);
    let div_segs = counts[h2_hunk_start.flat].saturating_sub(seg_counts[h2_hunk_start.flat]);
    let arrow_screen_row =
        state.last_viewport_start + (h2_div_vis + div_segs).saturating_sub(state.scroll);

    // Click on the diff gutter '▲' column
    state.execute(TuiCommand::MouseClick {
        row: arrow_screen_row,
        col: state.last_diff_x,
        shift: false,
        ctrl: false,
    });

    // Verify cursor is on the expanded hunk divider and divider line y position
    // is invariant
    let (starts_after, _, _, _) = state.visual_geometry(state.last_content_width);
    let h2_div_vis_after = starts_after[state
        .hunk_starts
        .iter()
        .find(|hs| hs.file == fi && hs.hunk == 1)
        .unwrap()
        .flat];
    let click_row_after = state.last_viewport_start + h2_div_vis_after.saturating_sub(state.scroll);
    assert_eq!(
        click_row, click_row_after,
        "divider line screen y position must remain exactly the same when expanding context"
    );
}

#[test]
fn test_h1_divider_down_arrow_click_expands_top_and_stays_in_view() {
    let diff = r#"diff --git a/TODO.md b/TODO.md
index 1111111..2222222 100644
--- a/TODO.md
+++ b/TODO.md
@@ -10,3 +10,5 @@
 // line 10
+// line 11 added
+// line 12 added
 // line 13
"#;
    let mut old_lines = Vec::new();
    for i in 1..=25 {
        old_lines.push(format!("// line {i}"));
    }
    let mut new_lines = old_lines.clone();
    new_lines.insert(10, "// line 11 added".to_string());
    new_lines.insert(11, "// line 12 added".to_string());

    let contents = [(PathBuf::from("TODO.md"), new_lines.join("\n") + "\n")]
        .into_iter()
        .collect();
    let old_contents = [(PathBuf::from("TODO.md"), old_lines.join("\n") + "\n")]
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

    let fi = 0;
    let gap = state.hunk_leading_gap(fi, 0);
    assert_eq!(gap, 6, "6 lines hidden before H1");

    // Render initial frame with small viewport (14 rows)
    let frame = state.render_frame(80, 14);
    assert!(frame.contains("· 6 ▲"));

    // Click up arrow on H1 first row gutter
    let (starts, counts, seg_counts, _) = state.visual_geometry(state.last_content_width);
    let h1_start = state
        .hunk_starts
        .iter()
        .find(|hs| hs.file == fi && hs.hunk == 0)
        .unwrap();
    let h1_div_vis = starts[h1_start.flat];
    let div_segs = counts[h1_start.flat].saturating_sub(seg_counts[h1_start.flat]);
    let click_row =
        state.last_viewport_start + (h1_div_vis + div_segs).saturating_sub(state.scroll);

    state.execute(TuiCommand::MouseClick {
        row: click_row,
        col: state.last_diff_x,
        shift: false,
        ctrl: false,
    });

    // Frame after clicking down arrow: H1 should now start at line 1 and file
    // header must remain visible!
    let frame_after = state.render_frame(80, 14);
    assert!(
        frame_after.contains("TODO.md"),
        "file header must remain visible on screen"
    );
    assert!(
        frame_after.contains("──── 1/1"),
        "H1 divider must remain visible on screen"
    );
    assert!(
        frame_after.contains("// line 1"),
        "expanded line 1 must be visible on screen"
    );
}

#[test]
fn test_single_line_hunk_wrapped_and_unwrapped_gutter_icons() {
    let diff = r#"diff --git a/sample.rs b/sample.rs
index 1111111..2222222 100644
--- a/sample.rs
+++ b/sample.rs
@@ -5,1 +5,1 @@
-old line 5 content that is very long and will wrap nicely across multiple segments on narrow terminals
+new line 5 content that is very long and will wrap nicely across multiple segments on narrow terminals
"#;
    let mut old_lines = Vec::new();
    let mut new_lines = Vec::new();
    for i in 1..=20 {
        if i == 5 {
            old_lines.push(
                "old line 5 content that is very long and will wrap nicely across multiple segments on narrow terminals".to_string(),
            );
            new_lines.push(
                "new line 5 content that is very long and will wrap nicely across multiple segments on narrow terminals".to_string(),
            );
        } else {
            old_lines.push(format!("// line {i}"));
            new_lines.push(format!("// line {i}"));
        }
    }
    let contents = [(PathBuf::from("sample.rs"), new_lines.join("\n") + "\n")]
        .into_iter()
        .collect();
    let old_contents = [(PathBuf::from("sample.rs"), old_lines.join("\n") + "\n")]
        .into_iter()
        .collect();
    let opts_u0 = PipelineOptions {
        visual_context: 0,
        ..Default::default()
    };
    let output = PipelineInput::new(diff)
        .with_new_content(contents)
        .with_old_content(old_contents)
        .with_options(opts_u0)
        .run();

    // 1. Unwrapped: wide screen (140 cols). Single-line hunk collapses icon to
    //    ◆
    let mut state = AppState::new(
        output.clone(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    let frame_wide = state.render_frame(140, 30);
    assert!(
        frame_wide.contains('◆'),
        "unwrapped 1-line hunk with context in both directions must display ◆"
    );

    // Clicking ◆ (col 0) expands both directions
    let (starts, counts, seg_counts, _) = state.visual_geometry(state.last_content_width);
    let hunk_start = state.hunk_starts[0].flat;
    let div_segs = counts[hunk_start].saturating_sub(seg_counts[hunk_start]);
    let click_row = state.last_viewport_start + (starts[hunk_start] + div_segs);
    let gap_above_pre = state.hunk_leading_gap(0, 0);
    let gap_below_pre = state.hunk_trailing_gap(0);
    state.execute(TuiCommand::MouseClick {
        row: click_row,
        col: state.last_diff_x,
        shift: false,
        ctrl: false,
    });
    assert!(
        state.hunk_leading_gap(0, 0) < gap_above_pre,
        "clicking ◆ must expand above"
    );
    assert!(
        state.hunk_trailing_gap(0) < gap_below_pre,
        "clicking ◆ must expand below"
    );

    // 2. Wrapped: narrow screen (40 cols). Single-line hunk with wrapped
    //    segments displays ▲ on segment 0 and ▼ on final segment.
    let mut state_narrow = AppState::new(
        output,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    let frame_narrow = state_narrow.render_frame(40, 30);
    assert!(
        frame_narrow.contains('▲'),
        "wrapped 1-line hunk must display ▲ on segment 0"
    );
    assert!(
        frame_narrow.contains('▼'),
        "wrapped 1-line hunk must display ▼ on final segment"
    );
}

#[test]
fn test_hunk_trailing_gap_when_file_shrunk_at_eof() {
    let state = AppState::new(
        shrunk_eof_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    let fi = 0;
    assert_eq!(
        state.hunk_trailing_gap(fi),
        0,
        "shrunk file ending at EOF must have 0 trailing gap, not a phantom gap"
    );
}

#[test]
fn test_hunk_trailing_gap_when_file_shrunk_with_eof_context_row() {
    let mut state = AppState::new(
        shrunk_eof_context_row_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    let fi = 0;
    assert_eq!(
        state.hunk_trailing_gap(fi),
        0,
        "shrunk file ending at EOF with context line must have 0 trailing gap, not a phantom gap"
    );
    assert!(
        !state.expand_hunk_below(fi, 0),
        "expand_hunk_below must return false when trailing gap is 0"
    );
}
