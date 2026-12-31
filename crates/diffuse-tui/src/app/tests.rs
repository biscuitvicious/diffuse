use std::{
    fs,
    path::{Path, PathBuf},
};

use super::*;
use crate::{
    command::TuiCommand,
    core::{
        PipelineOptions,
        notes::{load_notes, notes_for_file},
        parse::RowKind,
        pipeline::run_pipeline_full,
        wire::PipelineOutput,
    },
};

pub(super) fn sample_output() -> PipelineOutput {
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
    let prefix: String = (1..1025).map(|i| format!("line {i}\n")).collect();
    let new_content = [(
        PathBuf::from("filesystem.rs"),
        format!(
            "{prefix}    let x = 1;\n    // new comment — em dash updated\n    let y = 2;\n}}\n"
        ),
    )]
    .into_iter()
    .collect();
    let old_content = [(
        PathBuf::from("filesystem.rs"),
        format!("{prefix}    let x = 1;\n    // old comment — em dash\n}}\n"),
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

pub(super) fn load_opt1_wire_output() -> Option<PipelineOutput> {
    let base_dir = Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/golden/opt-1-cache-regex-window-slice"
    ));
    let wire_path = base_dir.join("expect/wire.jsonl");
    let jsonl_str = fs::read_to_string(wire_path).ok()?;
    let mut files = crate::core::wire::jsonl::decode_jsonl_str(&jsonl_str).unwrap();
    let fixture_new = base_dir.join("fixture/new");
    for f in &mut files {
        let p = fixture_new.join(&f.path);
        if let Ok(content) = fs::read_to_string(&p) {
            f.new_content = content.lines().map(String::from).collect();
        }
    }
    Some(PipelineOutput {
        files,
        branch: String::new(),
        untracked_skipped: vec![],
    })
}

pub(super) fn two_hunk_gap_output() -> PipelineOutput {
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
@@ -50,8 +51,9 @@
 // line 50
 // line 51
 // line 52
 // line 53
+// inserted two
 // line 54
 // line 55
 // line 56
 // line 57
"#;
    let new_lines: Vec<String> = (1..=70)
        .map(|i| {
            if i == 5 {
                "// inserted one".to_string()
            } else if i == 55 {
                "// inserted two".to_string()
            } else {
                format!("// line {i}")
            }
        })
        .collect();
    let old_lines: Vec<String> = (1..=68).map(|i| format!("// line {i}")).collect();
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

/// Primary display number of a selection bound (new side preferred).
fn coord_num(c: diffuse_core::notes::DiffCoord) -> u32 {
    c.new_line_num
        .or(c.old_line_num)
        .map(|n| n.get())
        .unwrap_or(0)
}

#[test]
fn test_clicking_file_header_triangle_toggles_collapse() {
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
fn test_note_commit_persists_and_deletes() {
    let notes_file = tempfile::NamedTempFile::new().unwrap();
    let notes_path = notes_file.path().to_path_buf();
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        notes_path.clone(),
        crate::render::DiffuseTheme::dark(),
    );

    let file = state.current_file().unwrap().path.clone();
    state.note_draft = Some("check this **carefully**".into());
    state.commit_note_draft().expect("note commit must succeed");
    assert!(state.note_draft.is_none());

    let notes: Vec<_> = notes_for_file(&state.notes, "", &file).collect();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].text, "check this **carefully**");
    assert!(
        notes[0].start() > 0,
        "note must anchor to a real row coordinate"
    );

    let on_disk = load_notes(
        &notes_path,
        diffuse_core::notes::NotesStorageFormat::RepoKey,
        Some("test_repo"),
    );
    assert_eq!(
        notes_for_file(&on_disk, "", &file).count(),
        1,
        "commit must persist through the notes DB file"
    );

    let frame = state.render_frame(100, 30);
    assert!(
        frame.contains("💬"),
        "a committed note must render a callout: {:.200}",
        frame
    );

    state.move_down();
    state.delete_note();
    assert!(
        notes_for_file(&state.notes, "", &file).next().is_none(),
        "delete must remove the note from the DB"
    );
    let on_disk2 = load_notes(
        &notes_path,
        diffuse_core::notes::NotesStorageFormat::RepoKey,
        Some("test_repo"),
    );
    assert!(
        notes_for_file(&on_disk2, "", &file).next().is_none(),
        "delete must persist the removal"
    );
}

#[test]
fn test_selection_anchor_span_snaps_to_coord_rows() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    // flat[0] is the file header (no coordinate); AppState starts on the
    // first coordinate row (1020). The engine pads the hunk with empty
    // above-context rows (1022-1024), then the real rows: ctx
    // " let x = 1;" (1025), the mod pair (1026), the add (1027). Walk to
    // the first real row, anchor, extend over the mod.
    for _ in 0..3 {
        state.move_down();
    }
    state.toggle_selection();
    state.move_down();
    state.move_down();

    let sel = state
        .compute_selection()
        .expect("anchor over coordinate rows must yield a selection");
    assert_eq!(sel.file_idx, 0);
    assert!(
        coord_num(sel.start) < coord_num(sel.end),
        "range must span two rows"
    );
    assert_eq!(coord_num(sel.start), 1025);
    assert_eq!(coord_num(sel.end), 1027);
    assert!(
        sel.start.new_line_num.is_some() && sel.end.new_line_num.is_some(),
        "a range led by a new-side row carries new-side numbers on both bounds"
    );
}

#[test]
fn test_selection_v_toggle_clears_and_shift_band_renders() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    for _ in 0..3 {
        state.move_down();
    }
    state.toggle_selection();
    state.move_down();
    state.move_down();

    let frame = state.render_frame(100, 30);
    assert!(
        frame.contains("\x1b[48;5;235m"),
        "an active anchor must band the rows between anchor and cursor"
    );

    state.toggle_selection();
    assert!(state.anchor.is_none(), "second v clears the anchor");
    assert!(state.confirmed_sel.is_none(), "second v clears selection");

    state.shift_select(false, 2);
    assert!(state.anchor.is_none(), "shift-select locks confirmed_sel");
    let sel = state
        .confirmed_sel
        .expect("shift-select must record a selection");
    assert_eq!(coord_num(sel.start), 1025);
    assert_eq!(coord_num(sel.end), 1027);

    let frame2 = state.render_frame(100, 30);
    assert!(
        frame2.contains("\x1b[48;5;235m"),
        "a confirmed selection must keep banding its coordinate range"
    );
}

#[test]
fn test_selection_requires_coord_rows() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    // Anchor on the file header (no coordinate) and confirm in place: the
    // range collapses onto the header which carries no line number, so
    // the reference computes no selection.
    state.row_idx = 0;
    state.vis_line = 0;
    state.toggle_selection();
    assert!(
        state.compute_selection().is_none(),
        "header has no coordinate"
    );
    state.toggle_selection();
    assert!(state.anchor.is_none());
    assert!(state.confirmed_sel.is_none(), "header has no coordinate");

    // Anchoring on the header then walking onto a coordinate row snaps
    // the low end down to the first coordinate row of the file.
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.row_idx = 0;
    state.vis_line = 0;
    state.toggle_selection();
    state.move_down();
    let sel = state
        .compute_selection()
        .expect("anchor over the header must snap to a coordinate row");
    assert_eq!(
        coord_num(sel.start),
        1022,
        "snap to the first padded ctx row"
    );
    assert_eq!(coord_num(sel.end), 1022);
}

#[test]
fn test_event_paste_into_note_modal() {
    let diff = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,1 +1,1 @@\n-old\n+new\n";
    let out = run_pipeline_full(diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        out,
        "diffuse".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    state.execute(TuiCommand::StartNoteDraft);
    assert_eq!(state.note_draft, Some(String::new()));

    crate::event::handle_event(
        &mut state,
        crate::event::Event::Paste(
            "This is a pasted multiline note\nwith multiple lines of text.".to_string(),
        ),
    );

    assert_eq!(
        state.note_draft.as_deref(),
        Some("This is a pasted multiline note\nwith multiple lines of text.")
    );
}

#[test]
fn test_event_paste_into_file_finder() {
    let diff = "diff --git a/src/main.rs b/src/main.rs\n--- a/src/main.rs\n+++ b/src/main.rs\n@@ -1,1 +1,1 @@\n-old\n+new\n";
    let out = run_pipeline_full(diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        out,
        "diffuse".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    state.execute(TuiCommand::OpenFileFinder);
    assert!(state.file_finder.is_some());

    crate::event::handle_event(&mut state, crate::event::Event::Paste("main".to_string()));

    assert_eq!(state.file_finder.as_ref().unwrap().query, "main");
}

#[test]
fn test_mov_target_and_source_render_in_tui() {
    let Some(output) = load_opt1_wire_output() else {
        return;
    };

    let mut state = AppState::new(
        output,
        "opt_1".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    // Find collapse/mod.rs file index
    let fi = state
        .base_output
        .files
        .iter()
        .position(|f| f.path.to_string_lossy().contains("collapse/mod.rs"))
        .expect("collapse/mod.rs must exist");

    // Jump to collapse/mod.rs
    let file_start = state.flat.iter().position(|fr| fr.file_idx == fi).unwrap();
    state.jump_to_row(file_start, false);

    // Find position of row with old_line or new_line around 96
    let tgt_pos = state
        .flat
        .iter()
        .position(|fr| state.row_of(fr).is_some_and(|r| r.new_line == Some(96)));
    assert!(tgt_pos.is_some(), "target move row 96 must exist in flat");
    state.jump_to_row(tgt_pos.unwrap(), false);
    let frame = state.render_frame(120, 40);
    let raw_frame = crate::render::strip_ansi(&frame);
    // A move row renders `≈+` (target) or `≈-` (source) immediately after the
    // line numbers.
    let mov_line = |frame: &str, num: &str| -> String {
        frame
            .lines()
            .find(|line| line.contains(num) && line.contains('≈'))
            .map(str::to_owned)
            .unwrap_or_else(|| panic!("no move row {num} in frame:\n{frame}"))
    };
    assert!(mov_line(&raw_frame, "96").contains("≈+"));

    let src_pos = state.flat.iter().position(|fr| {
        state.row_of(fr).is_some_and(|r| {
            r.kind == RowKind::Mov
                && r.mov_side == Some(crate::core::wire::MovSide::Src)
                && r.old_line == Some(127)
        })
    });
    assert!(src_pos.is_some(), "source move row 127 must exist in flat");

    state.jump_to_row(src_pos.unwrap(), false);
    let frame_src = state.render_frame(120, 40);
    let raw_frame_src = crate::render::strip_ansi(&frame_src);
    assert!(mov_line(&raw_frame_src, "127").contains("≈-"));
    assert!(
        raw_frame_src
            .lines()
            .any(|line| line.contains("135") && line.contains('-') && !line.contains('≈')),
        "trailing blank line 135 must be regular deletion '-', not a move row"
    );

    // Also verify collapsed gutter at narrow width (< 100 diff content cols)
    let frame_narrow = state.render_frame(80, 40);
    let raw_frame_narrow = crate::render::strip_ansi(&frame_narrow);
    assert!(mov_line(&raw_frame_narrow, "127").contains("≈-"));
    assert!(
        raw_frame_narrow
            .lines()
            .any(|line| line.contains("135") && line.contains('-') && !line.contains('≈')),
        "narrow frame must render line 135 as a regular deletion, not a move row"
    );
}

#[test]
fn test_adaptive_width_on_file_expand_reload_and_append() {
    let diff_small = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,3 +1,3 @@\n line 1\n-line 2\n+line 2b\n line 3\n";
    let output_small = crate::core::pipeline::run_pipeline_full(
        diff_small,
        None,
        None,
        crate::core::PipelineOptions::default(),
    );
    let mut state = AppState::new(
        output_small,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    assert_eq!(state.new_line_num.max_num, 3);
    assert_eq!(state.new_line_num.width, 1);

    // Append file with line numbers in the thousands
    let diff_huge = "diff --git a/huge.rs b/huge.rs\n--- a/huge.rs\n+++ b/huge.rs\n@@ -1000,3 +1000,3 @@\n line 1000\n-line 1001\n+line 1001b\n line 1002\n";
    let output_huge = crate::core::pipeline::run_pipeline_full(
        diff_huge,
        None,
        None,
        crate::core::PipelineOptions::default(),
    );
    state.append_file(output_huge.files[0].clone());

    // Immediately adapted from the appended file's final hunk header
    assert_eq!(state.new_line_num.max_num, 1002);
    assert_eq!(state.new_line_num.width, 4);

    // Collapsing file 1 should adapt width back down to 1
    state.toggle_file_collapse(1);
    assert_eq!(state.new_line_num.max_num, 3);
    assert_eq!(state.new_line_num.width, 1);

    // Uncollapsing file 1 adapts width back up to 4
    state.toggle_file_collapse(1);
    assert_eq!(state.new_line_num.max_num, 1002);
    assert_eq!(state.new_line_num.width, 4);

    // Reloading diff back to a small file adapts back down
    let diff_reload = "diff --git a/c.rs b/c.rs\n--- a/c.rs\n+++ b/c.rs\n@@ -1,2 +1,2 @@\n-line 1\n+line 1b\n line 2\n";
    let output_reload = crate::core::pipeline::run_pipeline_full(
        diff_reload,
        None,
        None,
        crate::core::PipelineOptions::default(),
    );
    state.reload(output_reload);
    assert_eq!(state.new_line_num.max_num, 2);
    assert_eq!(state.new_line_num.width, 1);
}

#[test]
fn stage_reloaded_file_and_projection_preserve_invariants() {
    let diff = "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,5 +1,5 @@
 fn main() {
-    let a = 1;
+    let a = 10;
     let mid = 2;
-    let b = 3;
+    let b = 30;
 }
diff --git a/c.rs b/c.rs
--- a/c.rs
+++ b/c.rs
@@ -1,3 +1,3 @@
 fn c() {
-    let x = 1;
+    let x = 2;
 }
";
    let out = crate::core::pipeline::run_pipeline_full(
        diff,
        None,
        None,
        crate::core::PipelineOptions::default(),
    );
    let mut state = AppState::new(
        out.clone(),
        "repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.reset_for_streaming_reload();
    let snap = state.capture_cursor_snapshot();
    for f in out.files.clone() {
        state.stage_streamed_file(f);
    }
    state.finish_staged_reload(&snap);
    assert_eq!(state.base_output.files.len(), 2);

    // Mid-list insert ("b.rs" between "a.rs" and "c.rs") must NOT overwrite
    // "c.rs".
    let mid_diff = "\
diff --git a/b.rs b/b.rs
new file mode 100644
--- /dev/null
+++ b/b.rs
@@ -0,0 +1,2 @@
+fn b() {}
+fn b2() {}
";
    let mid_out = crate::core::pipeline::run_pipeline_full(
        mid_diff,
        None,
        None,
        crate::core::PipelineOptions::default(),
    );
    let snap = state.capture_cursor_snapshot();
    for f in mid_out.files {
        state.stage_streamed_file(f);
    }
    state.finish_staged_reload(&snap);
    let paths: Vec<&std::path::Path> = state
        .base_output
        .files
        .iter()
        .map(|f| f.path.as_path())
        .collect();
    assert_eq!(
        paths,
        vec![
            std::path::Path::new("a.rs"),
            std::path::Path::new("b.rs"),
            std::path::Path::new("c.rs"),
        ]
    );

    // Manually collapse "c.rs", toggle Left projection (which drops added
    // "b.rs"), and verify "c.rs" stays collapsed and all flat rows resolve.
    state.toggle_file_collapse(2);
    assert!(state.collapsed_files.contains(&2));
    state.toggle_projection_left();
    let left_paths: Vec<&std::path::Path> = state
        .active_output()
        .files
        .iter()
        .map(|f| f.path.as_path())
        .collect();
    assert_eq!(
        left_paths,
        vec![std::path::Path::new("a.rs"), std::path::Path::new("c.rs")]
    );
    assert!(
        state.collapsed_files.contains(&1),
        "manual collapse on c.rs must follow its index across projection toggle"
    );
    for fr in &state.flat {
        let _ = state.row_of(fr);
    }

    // In-place reload shrinks "a.rs" atomically via finish_staged_reload.
    let short = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ a/a.rs\n@@ -1,3 +1,3 @@\n fn main() {\n-    let a = 1;\n+    let a = 10;\n }\n";
    let out2 = crate::core::pipeline::run_pipeline_full(
        short,
        None,
        None,
        crate::core::PipelineOptions::default(),
    );
    let snap = state.capture_cursor_snapshot();
    for f in out2.files {
        state.stage_reloaded_file(f);
    }
    state.finish_staged_reload(&snap);
    for fr in &state.flat {
        let _ = state.row_of(fr);
    }
    let _ = state.capture_cursor_snapshot();
}
