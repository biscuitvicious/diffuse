use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use super::*;
use crate::{
    app::{AppState, temp_notes_path},
    core::{PipelineOptions, pipeline::run_pipeline_full, wire::PipelineOutput},
    types::ProjectionMode,
};

fn output_from(diff: &str, old_file: &str, new_file: &str) -> PipelineOutput {
    let old_map = [(PathBuf::from("a.rs"), old_file.to_string())]
        .into_iter()
        .collect();
    let new_map = [(PathBuf::from("a.rs"), new_file.to_string())]
        .into_iter()
        .collect();
    run_pipeline_full(
        diff,
        Some(new_map),
        Some(old_map),
        PipelineOptions::default(),
    )
}

fn mod_state() -> AppState {
    let diff = concat!(
        "diff --git a/a.rs b/a.rs\n",
        "index 1111111..2222222 100644\n",
        "--- a/a.rs\n",
        "+++ b/a.rs\n",
        "@@ -1,4 +1,4 @@\n",
        " fn demo() {\n",
        "-\tlet alpha_old = 1; // 日本\n",
        "+\tlet alpha_new = 2; // 日本\n",
        " \tlet keep = true;\n",
        " }\n",
    );
    let old = "fn demo() {\n\tlet alpha_old = 1; // 日本\n\tlet keep = true;\n}\n";
    let new = "fn demo() {\n\tlet alpha_new = 2; // 日本\n\tlet keep = true;\n}\n";
    let mut s = AppState::new(
        output_from(diff, old, new),
        "test".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    s.render_frame(120, 30);
    s
}

#[test]
fn test_subline_selection_col_range_single_forward_and_backward() {
    let single = SublineSelection {
        file_idx: 0,
        anchor_flat: 2,
        anchor_range: (5, 6),
        head_flat: 2,
        head_range: (2, 3),
        side: SelectionSide::New,
        granularity: SelectionGranularity::Char,
        dragging: false,
    };
    assert_eq!(single.col_range_for_row(1), None);
    assert_eq!(single.col_range_for_row(2), Some((2, 6)));
    assert_eq!(single.col_range_for_row(3), None);

    let fwd = SublineSelection {
        anchor_flat: 1,
        anchor_range: (4, 5),
        head_flat: 3,
        head_range: (9, 10),
        ..single
    };
    assert_eq!(fwd.col_range_for_row(1), Some((4, usize::MAX)));
    assert_eq!(fwd.col_range_for_row(2), Some((0, usize::MAX)));
    assert_eq!(fwd.col_range_for_row(3), Some((0, 10)));

    let bwd = SublineSelection {
        anchor_flat: 3,
        anchor_range: (9, 10),
        head_flat: 1,
        head_range: (4, 5),
        ..single
    };
    assert_eq!(bwd.col_range_for_row(1), Some((4, usize::MAX)));
    assert_eq!(bwd.col_range_for_row(2), Some((0, usize::MAX)));
    assert_eq!(bwd.col_range_for_row(3), Some((0, 10)));
}

#[test]
fn test_extract_subline_text_preserves_tabs_wide_chars_and_filters_sides() {
    let s = mod_state();
    let mod_idx = s
        .flat
        .iter()
        .position(|item| {
            item.is_diff_row() && s.row_of(item).is_some_and(|r| r.kind == RowKind::Mod)
        })
        .expect("mod row");

    let new_sel = SublineSelection {
        file_idx: 0,
        anchor_flat: mod_idx,
        anchor_range: (0, usize::MAX),
        head_flat: mod_idx,
        head_range: (0, usize::MAX),
        side: SelectionSide::New,
        granularity: SelectionGranularity::Line,
        dragging: false,
    };
    assert_eq!(
        s.extract_subline_text(new_sel),
        "\tlet alpha_new = 2; // 日本"
    );

    let old_sel = SublineSelection {
        side: SelectionSide::Old,
        ..new_sel
    };
    assert_eq!(
        s.extract_subline_text(old_sel),
        "\tlet alpha_old = 1; // 日本"
    );
}

#[test]
fn test_double_click_word_and_triple_click_line_selection() {
    let mut s = mod_state();
    let mod_idx = s
        .flat
        .iter()
        .position(|item| {
            item.is_diff_row() && s.row_of(item).is_some_and(|r| r.kind == RowKind::Mod)
        })
        .expect("mod row");
    let cw = s.last_content_width;
    let pref_w = s.gutter_width_for(cw);
    let geo = s.cached_geometry(cw);
    let y = s.last_viewport_start + (geo.starts[mod_idx] - s.scroll);

    // Tab occupies display cols 0..4, "let" occupies 4..7.
    let click_x = s.last_diff_x + pref_w + 5;
    let t0 = Instant::now();
    assert!(s.on_diff_code_click_at(y, click_x, false, false, t0));
    assert!(s.pending_subline_anchor.is_some());
    assert!(s.on_diff_code_click_at(y, click_x, false, false, t0 + Duration::from_millis(120)));
    assert_eq!(
        s.subline_sel.unwrap().granularity,
        SelectionGranularity::Word
    );
    assert!(s.finish_subline_drag());
    assert_eq!(s.take_pending_clipboard().as_deref(), Some("let"));

    // Triple-click within timeout selects the entire line.
    assert!(s.on_diff_code_click_at(y, click_x, false, false, t0 + Duration::from_millis(240)));
    assert_eq!(
        s.subline_sel.unwrap().granularity,
        SelectionGranularity::Line
    );
    assert!(s.finish_subline_drag());
    assert_eq!(
        s.take_pending_clipboard().as_deref(),
        Some("\tlet alpha_new = 2; // 日本")
    );
}

#[test]
fn test_side_by_side_pane_isolation_and_projections() {
    let mut s = mod_state();
    s.side_by_side = true;
    s.explicit_side_by_side = Some(true);
    s.render_frame(140, 30);

    let mod_idx = s
        .flat
        .iter()
        .position(|item| {
            item.is_diff_row() && s.row_of(item).is_some_and(|r| r.kind == RowKind::Mod)
        })
        .expect("mod row");
    let cw = s.last_content_width;
    let (left_w, _right_w) = split_pane_widths(cw);
    let (left_pref_w, right_pref_w) = s.split_gutter_widths();
    let geo = s.cached_geometry(cw);
    let y = s.last_viewport_start + (geo.starts[mod_idx] - s.scroll);

    // Click in left pane at col 4 ('l', right after 4-col tab) selects Old and highlights only left pane.
    let lx = s.last_diff_x + left_pref_w + 4;
    let t0 = Instant::now();
    assert!(s.on_diff_code_click_at(y, lx, false, false, t0));
    assert!(s.on_subline_drag(y, s.last_diff_x + left_w - 1));
    assert_eq!(s.subline_sel.unwrap().side, SelectionSide::Old);
    assert!(
        !s.subline_highlights_for_row(mod_idx, Some(SelectionSide::Old))
            .is_empty()
    );
    assert!(
        s.subline_highlights_for_row(mod_idx, Some(SelectionSide::New))
            .is_empty()
    );
    assert!(s.finish_subline_drag());
    assert_eq!(
        s.take_pending_clipboard().as_deref(),
        Some("let alpha_old = 1; // 日本")
    );

    // Click in right pane at col 4 ('l', right after 4-col tab) selects New and highlights only right pane.
    let rx = s.last_diff_x + left_w + 1 + right_pref_w + 4;
    assert!(s.on_diff_code_click_at(y, rx, false, false, t0 + Duration::from_secs(1)));
    assert!(s.on_subline_drag(y, s.last_diff_x + cw - 1));
    assert_eq!(s.subline_sel.unwrap().side, SelectionSide::New);
    assert!(
        s.subline_highlights_for_row(mod_idx, Some(SelectionSide::Old))
            .is_empty()
    );
    assert!(
        !s.subline_highlights_for_row(mod_idx, Some(SelectionSide::New))
            .is_empty()
    );
    assert!(s.finish_subline_drag());
    assert_eq!(
        s.take_pending_clipboard().as_deref(),
        Some("let alpha_new = 2; // 日本")
    );

    // Left/Right projection modes infer their respective side automatically.
    s.side_by_side = false;
    s.explicit_side_by_side = Some(false);
    s.set_projection_mode(ProjectionMode::Left);
    s.render_frame(120, 30);
    let mod_left = s
        .flat
        .iter()
        .position(|item| {
            item.is_diff_row() && s.row_of(item).is_some_and(|r| r.kind == RowKind::Mod)
        })
        .expect("mod row in left projection");
    assert_eq!(s.infer_side_at(mod_left, 0), SelectionSide::Old);

    s.set_projection_mode(ProjectionMode::Right);
    s.render_frame(120, 30);
    let mod_right = s
        .flat
        .iter()
        .position(|item| {
            item.is_diff_row() && s.row_of(item).is_some_and(|r| r.kind == RowKind::Mod)
        })
        .expect("mod row in right projection");
    assert_eq!(s.infer_side_at(mod_right, 0), SelectionSide::New);
}

#[test]
fn test_raw_diff_and_line_selection_copy_fallback() {
    let mut s = mod_state();
    s.raw_diff = true;
    s.render_frame(120, 30);
    let first_diff = s
        .flat
        .iter()
        .position(|item| item.is_diff_row())
        .expect("diff row");
    s.row_idx = first_diff;
    s.toggle_selection();
    assert!(s.copy_selection_to_clipboard());
    assert_eq!(s.take_pending_clipboard().as_deref(), Some("fn demo() {"));
    s.clear_selection();
    assert!(!s.copy_selection_to_clipboard());
}

#[test]
fn test_multi_row_extraction_skips_opposite_side_rows() {
    let diff = concat!(
        "diff --git a/a.rs b/a.rs\n",
        "index 1111111..2222222 100644\n",
        "--- a/a.rs\n",
        "+++ b/a.rs\n",
        "@@ -1,4 +1,4 @@\n",
        " fn demo() {\n",
        "-let only_old = 1;\n",
        "+let only_new = 2;\n",
        " let keep = 3;\n",
        " }\n",
    );
    let old = "fn demo() {\nlet only_old = 1;\nlet keep = 3;\n}\n";
    let new = "fn demo() {\nlet only_new = 2;\nlet keep = 3;\n}\n";
    let mut s = AppState::new(
        output_from(diff, old, new),
        "test".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    s.render_frame(120, 30);
    let first_diff = s
        .flat
        .iter()
        .position(|item| item.is_diff_row())
        .expect("first diff row");
    let last_diff = s
        .flat
        .iter()
        .rposition(|item| item.is_diff_row())
        .expect("last diff row");
    let sel_new = SublineSelection {
        file_idx: 0,
        anchor_flat: first_diff,
        anchor_range: (0, usize::MAX),
        head_flat: last_diff,
        head_range: (0, usize::MAX),
        side: SelectionSide::New,
        granularity: SelectionGranularity::Line,
        dragging: false,
    };
    assert_eq!(
        s.extract_subline_text(sel_new),
        "fn demo() {\nlet only_new = 2;\nlet keep = 3;\n}"
    );
    let sel_old = SublineSelection {
        side: SelectionSide::Old,
        ..sel_new
    };
    assert_eq!(
        s.extract_subline_text(sel_old),
        "fn demo() {\nlet only_old = 1;\nlet keep = 3;\n}"
    );
}

#[test]
fn test_expanded_mod_side_inference_and_word_classes() {
    let mut s = mod_state();
    s.execute(crate::command::TuiCommand::ToggleExpandAllMods);
    s.render_frame(120, 30);
    let del_idx = s
        .flat
        .iter()
        .position(|item| item.mod_side() == Some(diffuse_core::ModSide::Del))
        .expect("expanded mod del row");
    let add_idx = s
        .flat
        .iter()
        .position(|item| item.mod_side() == Some(diffuse_core::ModSide::Add))
        .expect("expanded mod add row");
    assert_eq!(s.infer_side_at(del_idx, 0), SelectionSide::Old);
    assert_eq!(s.infer_side_at(add_idx, 0), SelectionSide::New);

    // Word classes on "\tlet alpha_new = 2; // 日本":
    // tab is cols 0..4 (Space), "let" is cols 4..7 (Ident), "=" is col 18 (Punct).
    assert_eq!(
        s.word_bounds_at(add_idx, 1, SelectionSide::New, None),
        (0, 4)
    );
    assert_eq!(
        s.word_bounds_at(add_idx, 5, SelectionSide::New, None),
        (4, 7)
    );
    let eq_col = "\tlet alpha_new = 2;".find('=').unwrap() + 3; // tab expands to 4 (+3)
    assert_eq!(
        s.word_bounds_at(add_idx, eq_col, SelectionSide::New, None),
        (eq_col, eq_col + 1)
    );
}

#[test]
fn test_drag_edge_clamping_backward_drag_and_word_diff_off() {
    let mut s = mod_state();
    s.word_diff = false;
    s.render_frame(120, 30);
    let mod_idx = s
        .flat
        .iter()
        .position(|item| {
            item.is_diff_row() && s.row_of(item).is_some_and(|r| r.kind == RowKind::Mod)
        })
        .expect("mod row");
    let cw = s.last_content_width;
    let pref_w = s.gutter_width_for(cw);
    let geo = s.cached_geometry(cw);
    let y = s.last_viewport_start + (geo.starts[mod_idx] - s.scroll);

    // Start near right side of line and drag backward into the gutter (col 0).
    let start_x = s.last_diff_x + pref_w + 10;
    let t0 = Instant::now();
    assert!(s.on_diff_code_click_at(y, start_x, false, false, t0));
    assert!(s.on_subline_drag(y, 0));
    assert!(s.finish_subline_drag());
    let copied = s.take_pending_clipboard().expect("clipboard text");
    assert!(
        copied.starts_with("\tlet al"),
        "backward drag clamped to gutter should start at column 0: {copied:?}"
    );
}

#[test]
fn test_extend_selection_word_line_gutter_and_cross_file_edges() {
    let mut s = mod_state();
    let mod_idx = s
        .flat
        .iter()
        .position(|item| {
            item.is_diff_row() && s.row_of(item).is_some_and(|r| r.kind == RowKind::Mod)
        })
        .expect("mod row");
    let cw = s.last_content_width;
    let pref_w = s.gutter_width_for(cw);
    let geo = s.cached_geometry(cw);
    let y = s.last_viewport_start + (geo.starts[mod_idx] - s.scroll);

    // No active selection or pivot -> extend is a safe no-op.
    assert!(!s.extend_selection_to(y, s.last_diff_x + pref_w + 5, false));
    assert!(!s.on_extend_drag(y, s.last_diff_x + pref_w + 5));

    // Double-click word "let" (cols 4..7), then right-click extend to "alpha_new" (col 9).
    let t0 = Instant::now();
    let word_x = s.last_diff_x + pref_w + 5;
    assert!(s.on_diff_code_click_at(y, word_x, false, false, t0));
    assert!(s.on_diff_code_click_at(y, word_x, false, false, t0 + Duration::from_millis(100)));
    assert!(s.finish_subline_drag());
    assert_eq!(s.take_pending_clipboard().as_deref(), Some("let"));

    let alpha_x = s.last_diff_x + pref_w + 9; // inside "alpha_new"
    assert!(s.extend_selection_to(y, alpha_x, false));
    assert_eq!(s.take_pending_clipboard().as_deref(), Some("let alpha_new"));

    // Triple-click line then extend down one row snaps head to full next line.
    assert!(s.on_diff_code_click_at(y, word_x, false, false, t0 + Duration::from_millis(200)));
    assert!(s.finish_subline_drag());
    let _ = s.take_pending_clipboard();
    assert!(s.extend_selection_to(y + 1, s.last_diff_x + pref_w + 2, false));
    assert_eq!(
        s.take_pending_clipboard().as_deref(),
        Some("\tlet alpha_new = 2; // 日本\n\tlet keep = true;")
    );

    // Gutter click -> right-click falls back to whole-line extension and copies.
    s.clear_selection();
    s.execute(crate::command::TuiCommand::MouseClick {
        row: y,
        col: s.last_diff_x + 2,
        shift: false,
        ctrl: false,
    });
    assert!(s.subline_pivot.is_none());
    s.execute(crate::command::TuiCommand::MouseExtendSelection {
        row: y + 1,
        col: s.last_diff_x + 2,
    });
    assert!(s.subline_sel.is_none());
    assert!(s.confirmed_sel.is_some());
    assert_eq!(
        s.take_pending_clipboard().as_deref(),
        Some("\tlet alpha_new = 2; // 日本\n\tlet keep = true;")
    );

    // Side-by-side right-click extends within the active left pane.
    s.clear_selection();
    s.side_by_side = true;
    s.explicit_side_by_side = Some(true);
    s.render_frame(140, 30);
    let cw = s.last_content_width;
    let (left_w, _) = split_pane_widths(cw);
    let (left_pref_w, _) = s.split_gutter_widths();
    let geo = s.cached_geometry(cw);
    let y = s.last_viewport_start + (geo.starts[mod_idx] - s.scroll);
    let lx = s.last_diff_x + left_pref_w + 4;
    assert!(s.on_diff_code_click_at(y, lx, false, false, t0 + Duration::from_secs(2)));
    assert!(s.finish_subline_drag() || s.pending_subline_anchor.is_none());
    assert!(s.extend_selection_to(y, s.last_diff_x + left_w - 1, false));
    assert_eq!(s.subline_sel.unwrap().side, SelectionSide::Old);
    assert_eq!(
        s.take_pending_clipboard().as_deref(),
        Some("let alpha_old = 1; // 日本")
    );
}
