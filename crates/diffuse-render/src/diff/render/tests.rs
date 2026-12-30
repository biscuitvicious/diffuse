use std::path::PathBuf;

use super::*;
use crate::{
    DiffuseTheme,
    ansi::{ColorExt, strip_ansi},
    core::{
        PipelineOptions,
        merge::RunKind,
        parse::RowKind,
        wire::{OutputFile, OutputHunk, OutputNote, OutputRow, OutputRun, PipelineOutput},
    },
};

#[test]
fn test_output_ends_with_terminal_reset() {
    let diff = "diff --git a/a.txt b/a.txt\nindex 1111111..2222222 100644\n--- a/a.txt\n+++ b/a.txt\n@@ -1,2 +1,2 @@\n-old line one\n+new line one\n";
    let new_content = [(PathBuf::from("a.txt"), "new line one\n".to_string())]
        .into_iter()
        .collect();
    let old_content = [(PathBuf::from("a.txt"), "old line one\n".to_string())]
        .into_iter()
        .collect();
    let out = crate::core::pipeline::run_pipeline_full(
        diff,
        Some(new_content),
        Some(old_content),
        PipelineOptions::default(),
    );
    let rendered = render_pipeline_output(&out, &DiffuseTheme::dark(), true);
    assert!(
        rendered.ends_with("\x1b[0m"),
        "terminal must be left in a clean SGR state"
    );
}

#[test]
fn test_render_raw_pipeline_output() {
    yansi::enable();
    let diff = "diff --git a/a.txt b/a.txt\nindex 1111111..2222222 100644\n--- a/a.txt\n+++ b/a.txt\n@@ -1,2 +1,2 @@\n-old line one\n+new line one\n";
    let new_content = [(PathBuf::from("a.txt"), "new line one\n".to_string())]
        .into_iter()
        .collect();
    let old_content = [(PathBuf::from("a.txt"), "old line one\n".to_string())]
        .into_iter()
        .collect();
    let out = crate::core::pipeline::run_pipeline_full(
        diff,
        Some(new_content),
        Some(old_content),
        PipelineOptions::default(),
    );
    let rendered = render_raw_pipeline_output(&out, &DiffuseTheme::dark());
    assert!(rendered.ends_with("\x1b[0m"));
    assert!(rendered.contains("a.txt"));
    // Must contain @@ hunk header
    assert!(rendered.contains("@@ -1,2 +1,2 @@"));
    // Must contain colorized number gutter
    assert!(rendered.contains("\x1b[38;5;120m") || rendered.contains("\x1b[38;5;203m"));
    // Must contain colorized change symbols + / - : gutter symbol renders
    // on a colorized line (byte adjacency is not asserted — the optimizer
    // legitimately drops redundant repeats, carrying the color forward).
    let stripped = strip_ansi(&rendered);
    assert!(
        stripped
            .lines()
            .any(|l| l.contains(" 1 +") || l.contains(" 1 -")),
        "raw output must gutter-mark the change, got: {stripped:.300}"
    );
    // No mod ~ symbols in diff rows
    let diff_body: Vec<_> = rendered.lines().skip(1).collect();
    for line in &diff_body {
        assert!(!line.contains("\x1b[38;5;214m~"));
    }

    // Also test with empty raw_hunks fallback
    let mut file_fallback = out.files[0].clone();
    file_fallback.raw_hunks.clear();
    file_fallback.counts.mods = 1;
    file_fallback.counts.movs = 1;
    let single_raw = render_raw_file_diff(&file_fallback, None, &DiffuseTheme::dark());
    // Traditional raw headers carry no counts: the header is just the
    // `---`/`+++` pair in whole-line side colors.
    let single_stripped = strip_ansi(&single_raw);
    assert!(single_stripped.starts_with("--- a/a.txt\n+++ b/a.txt\n"));
    assert!(single_raw.contains("@@ -1,2 +1,2 @@"));
}

#[test]
fn test_render_renamed_file_diff() {
    let file = OutputFile {
        path: PathBuf::from("src/new.rs"),
        old_path: Some(PathBuf::from("src/old.rs")),
        old_mode: None,
        new_mode: None,
        status: diffuse_core::FileStatus::Renamed,
        new_line_count: 0,
        old_line_count: 0,
        new_content: vec![],
        old_content: vec![],
        hunks: vec![],
        raw_hunks: vec![],
        counts: diffuse_core::counts::FileCounts::default(),
        fences: vec![],
        notes: vec![],
        content_runs: vec![],
        is_binary: false,
        old_bytes: Some(0),
        new_bytes: Some(0),
        raw_source: None,
        load_state: diffuse_core::wire::FileLoadState::Loaded,
    };
    let visual = render_file_diff(&file, None, &DiffuseTheme::dark(), true);
    assert!(
        crate::ansi::strip_ansi(&visual).contains("src/{old.rs => new.rs} (renamed, 0B)"),
        "zero counts omitted, status parens follow the path: {visual:?}"
    );

    let raw = render_raw_file_diff(&file, None, &DiffuseTheme::dark());
    assert_eq!(
        crate::ansi::strip_ansi(&raw),
        "--- a/src/old.rs\n+++ b/src/new.rs\n",
        "raw renames read the old path on the minus side: {raw:?}"
    );
}

#[test]
fn test_zero_notes_not_rendered() {
    let diff = "diff --git a/a.txt b/a.txt\nindex 1111111..2222222 100644\n--- a/a.txt\n+++ b/a.txt\n@@ -1,2 +1,2 @@\n-old line one\n+new line one\n";
    let new_content = [(PathBuf::from("a.txt"), "new line one\n".to_string())]
        .into_iter()
        .collect();
    let old_content = [(PathBuf::from("a.txt"), "old line one\n".to_string())]
        .into_iter()
        .collect();
    let out = crate::core::pipeline::run_pipeline_full(
        diff,
        Some(new_content),
        Some(old_content),
        PipelineOptions::default(),
    );
    // Styled render: zero notes must be invisible.
    let rendered = render_file_diff(&out.files[0], None, &DiffuseTheme::dark(), true);
    assert!(
        !rendered.contains("0 note"),
        "styled render must not show '0 notes' when there are no notes"
    );
    // Raw render: same requirement.
    let raw = render_raw_file_diff(&out.files[0], None, &DiffuseTheme::dark());
    assert!(
        !raw.contains("0 note"),
        "raw render must not show '0 notes' when there are no notes"
    );
}

#[test]
fn test_nonzero_notes_still_rendered() {
    let file = OutputFile {
        path: PathBuf::from("src/lib.rs"),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: diffuse_core::FileStatus::Modified,
        new_line_count: 1,
        old_line_count: 1,
        new_content: vec![],
        old_content: vec![],
        hunks: vec![],
        raw_hunks: vec![],
        counts: diffuse_core::counts::FileCounts::default(),
        fences: vec![],
        notes: vec![OutputNote {
            id: "n1".to_string(),
            file: PathBuf::from("src/lib.rs"),
            location: diffuse_core::notes::NoteLocation::line(
                diffuse_core::notes::DiffCoord::new_side(1),
            ),
            text: "a note".to_string(),
            created_at: 0,
            runs: vec![],
            content_hash: None,
            status: diffuse_core::notes::NoteStatus::Open,
            original_source_rows: Vec::new(),
        }],
        content_runs: vec![],
        is_binary: false,
        old_bytes: None,
        new_bytes: None,
        raw_source: None,
        load_state: diffuse_core::wire::FileLoadState::Loaded,
    };
    let rendered = render_file_diff(&file, None, &DiffuseTheme::dark(), true);
    assert!(
        rendered.contains("1 note"),
        "styled render must show '1 note' when there is 1 note"
    );
    let raw = render_raw_file_diff(&file, None, &DiffuseTheme::dark());
    // Raw mode is plain unified diff: no note counts, no callouts.
    assert!(
        !strip_ansi(&raw).contains("a note"),
        "raw render must not render note callouts: {raw:?}"
    );
}

#[test]
fn test_render_file_diff_resets_background_at_end_of_lines() {
    yansi::enable();
    let diff = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,2 +1,2 @@\n-old line\n+new line\n";
    let new_content = [(PathBuf::from("a.txt"), "new line\n".to_string())]
        .into_iter()
        .collect();
    let old_content = [(PathBuf::from("a.txt"), "old line\n".to_string())]
        .into_iter()
        .collect();
    let out = crate::core::pipeline::run_pipeline_full(
        diff,
        Some(new_content),
        Some(old_content),
        PipelineOptions::default(),
    );
    let rendered = render_file_diff(&out.files[0], None, &DiffuseTheme::dark(), true);
    let rows: Vec<_> = rendered.lines().skip(1).collect();
    assert!(!rows.is_empty(), "must have rendered diff rows");
    for line in rows {
        assert!(
            line.ends_with("\x1b[0m") || line.ends_with("\x1b[49m"),
            "each diff line must reset background/SGR at end of line to prevent margin color bleeding, but got: {line:?}"
        );
    }
}

#[test]
fn test_render_file_diff_light_theme() {
    yansi::enable();
    let diff = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,2 +1,2 @@\n-old line\n+new line\n";
    let new_content = [(PathBuf::from("a.txt"), "new line\n".to_string())]
        .into_iter()
        .collect();
    let old_content = [(PathBuf::from("a.txt"), "old line\n".to_string())]
        .into_iter()
        .collect();
    let out = crate::core::pipeline::run_pipeline_full(
        diff,
        Some(new_content),
        Some(old_content),
        PipelineOptions::default(),
    );
    let rendered_dark = render_file_diff(&out.files[0], None, &DiffuseTheme::dark(), true);
    let rendered_light = render_file_diff(&out.files[0], None, &DiffuseTheme::light(), true);

    assert_ne!(rendered_dark, rendered_light);
    assert!(rendered_light.contains("48;2;"));
    assert!(rendered_light.contains("240;243;248"));
}

#[test]
fn test_render_file_diff_renders_inline_note_callouts() {
    // The anchored add row: the line note's hash derives from it.
    let anchored_add_row = OutputRow {
        kind: RowKind::Add,
        mov_side: None,
        new_line: Some(2),
        old_line: None,
        runs: vec![OutputRun::new(RunKind::Add, "line 2".to_string())],
        wholesale: false,
        group: None,
    };
    let line_note_hash =
        diffuse_core::notes::LineHash::of_rows(std::slice::from_ref(&anchored_add_row));
    let file = OutputFile {
        path: PathBuf::from("src/lib.rs"),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: diffuse_core::FileStatus::Modified,
        new_line_count: 2,
        old_line_count: 1,
        new_content: vec!["line 1".to_string(), "line 2".to_string()],
        old_content: vec!["line 1".to_string()],
        hunks: vec![OutputHunk {
            old_start: 1,
            old_count: 1,
            new_start: 1,
            new_count: 2,
            rows: vec![
                OutputRow {
                    kind: RowKind::Ctx,
                    mov_side: None,
                    new_line: Some(1),
                    old_line: Some(1),
                    runs: vec![OutputRun::new(RunKind::Ctx, "line 1".to_string())],
                    wholesale: false,
                    group: None,
                },
                OutputRow {
                    kind: RowKind::Add,
                    mov_side: None,
                    new_line: Some(2),
                    old_line: None,
                    runs: vec![OutputRun::new(RunKind::Add, "line 2".to_string())],
                    wholesale: false,
                    group: None,
                },
            ],
        }],
        raw_hunks: vec![],
        counts: diffuse_core::counts::FileCounts::default(),
        fences: vec![],
        notes: vec![
            OutputNote {
                id: "banner-note".to_string(),
                file: PathBuf::from("src/lib.rs"),
                location: diffuse_core::notes::NoteLocation::line(
                    diffuse_core::notes::DiffCoord::new_side(999),
                ),
                text: "Unanchored banner note".to_string(),
                created_at: 0,
                runs: vec![],
                content_hash: None,
                status: diffuse_core::notes::NoteStatus::Open,
                original_source_rows: Vec::new(),
            },
            OutputNote {
                id: "line-note".to_string(),
                file: PathBuf::from("src/lib.rs"),
                location: diffuse_core::notes::NoteLocation::line(
                    diffuse_core::notes::DiffCoord::new_side(2),
                ),
                text: "Anchored line note".to_string(),
                created_at: 0,
                runs: vec![],
                // Complete structural hash over the anchored add row.
                content_hash: line_note_hash,
                status: diffuse_core::notes::NoteStatus::InProgress,
                original_source_rows: Vec::new(),
            },
        ],
        content_runs: vec![],
        is_binary: false,
        old_bytes: None,
        new_bytes: None,
        raw_source: None,
        load_state: diffuse_core::wire::FileLoadState::Loaded,
    };

    let rendered = render_file_diff(&file, None, &DiffuseTheme::dark(), true);
    let plain = strip_ansi(&rendered);

    // Banner note must appear right after the header bar, before the first code
    // line
    assert!(plain.contains("▌███ 💬 Unanchored banner note"));
    let banner_pos = plain.find("▌███ 💬 Unanchored banner note").unwrap();
    let code_line_1_pos = plain.find("line 1").unwrap();
    assert!(
        banner_pos < code_line_1_pos,
        "banner note must precede code rows"
    );

    // Line note must appear after line 2
    assert!(plain.contains("▌███ 🔄 Anchored line note"));
    let code_line_2_pos = plain.find("line 2").unwrap();
    let line_note_pos = plain.find("▌███ 🔄 Anchored line note").unwrap();
    assert!(
        code_line_2_pos < line_note_pos,
        "line note must follow target code row"
    );

    // Raw mode is plain unified diff: no banner or inline callouts.
    let raw = render_raw_file_diff(&file, None, &DiffuseTheme::dark());
    let raw_plain = strip_ansi(&raw);
    assert!(!raw_plain.contains("Unanchored banner note"));
    assert!(!raw_plain.contains("Anchored line note"));
}

#[test]
fn test_render_file_diff_wraps_notes_at_specified_width() {
    let file = OutputFile {
        path: PathBuf::from("src/lib.rs"),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: diffuse_core::FileStatus::Modified,
        new_line_count: 1,
        old_line_count: 1,
        new_content: vec!["hello world".to_string()],
        old_content: vec!["hello world".to_string()],
        hunks: vec![],
        raw_hunks: vec![],
        counts: diffuse_core::counts::FileCounts::default(),
        fences: vec![],
        notes: vec![OutputNote {
            id: "wrap-note".to_string(),
            file: PathBuf::from("src/lib.rs"),
            location: diffuse_core::notes::NoteLocation::line(
                diffuse_core::notes::DiffCoord::new_side(1),
            ),
            text: "This is a long review note with enough content that it will definitely wrap differently at narrow versus wide widths.".to_string(),
            created_at: 0,
            runs: vec![],
            content_hash: None,
            status: diffuse_core::notes::NoteStatus::Open,
            original_source_rows: Vec::new(),
        }],
        content_runs: vec![],
        is_binary: false,
        old_bytes: None,
        new_bytes: None,
        raw_source: None,
        load_state: diffuse_core::wire::FileLoadState::Loaded,
    };

    let narrow = render_file_diff_with_width(&file, None, &DiffuseTheme::dark(), true, 40);
    let wide = render_file_diff_with_width(&file, None, &DiffuseTheme::dark(), true, 160);

    let narrow_lines: Vec<&str> = narrow.lines().filter(|l| l.contains('▌')).collect();
    let wide_lines: Vec<&str> = wide.lines().filter(|l| l.contains('▌')).collect();

    assert!(narrow_lines.len() > wide_lines.len());
    assert_eq!(wide_lines.len(), 1);

    for line in narrow_lines {
        let plain = strip_ansi(line);
        assert!(crate::width::display_width(&plain) <= 40);
    }

    let pipeline_out = PipelineOutput {
        files: vec![file.clone()],
        branch: "main".to_string(),
        untracked_skipped: vec![],
    };

    let p_narrow =
        render_pipeline_output_with_width(&pipeline_out, &DiffuseTheme::dark(), true, 40);
    let p_wide = render_pipeline_output_with_width(&pipeline_out, &DiffuseTheme::dark(), true, 160);
    let p_narrow_lines: Vec<&str> = p_narrow.lines().filter(|l| l.contains('▌')).collect();
    let p_wide_lines: Vec<&str> = p_wide.lines().filter(|l| l.contains('▌')).collect();
    assert!(p_narrow_lines.len() > p_wide_lines.len());

    // Raw mode renders no notes, so there is nothing to wrap: the width
    // argument is accepted for API symmetry but ignored.
    let raw_narrow = render_raw_file_diff_with_width(&file, None, &DiffuseTheme::dark(), 40);
    let raw_wide = render_raw_file_diff_with_width(&file, None, &DiffuseTheme::dark(), 160);
    assert_eq!(raw_narrow, raw_wide);
    assert!(!strip_ansi(&raw_narrow).contains('▌'));
}

#[test]
fn test_render_file_diff_outputs_hunk_divider_between_hunks() {
    yansi::enable();
    let diff = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n ctx1\n-old1\n+new1\n ctx2\n@@ -20,3 +20,3 @@\n ctx3\n-old2\n+new2\n ctx4\n";
    let new_content = Some(
        [(
            PathBuf::from("a.txt"),
            "ctx1\nnew1\nctx2\nctx3\nnew2\nctx4\n".to_string(),
        )]
        .into_iter()
        .collect(),
    );
    let old_content = Some(
        [(
            PathBuf::from("a.txt"),
            "ctx1\nold1\nctx2\nctx3\nold2\nctx4\n".to_string(),
        )]
        .into_iter()
        .collect(),
    );
    let out = crate::core::pipeline::run_pipeline_full(
        diff,
        new_content,
        old_content,
        crate::core::pipeline::PipelineOptions::default(),
    );
    assert_eq!(out.files.len(), 1);
    assert_eq!(out.files[0].hunks.len(), 2);

    let rendered = render_file_diff(&out.files[0], None, &DiffuseTheme::dark(), true);
    let plain = strip_ansi(&rendered);

    // File header must separate filename from badges. Neither replacement is
    // a modification: `old1` and `new1` share only the digit `1`, which is not
    // a salient match, so both hunks keep their deletion and addition.
    assert!(plain.contains("a.txt −2 +2"));

    // Each hunk has a hunk divider
    assert!(plain.contains("──── 1/2"));
    assert!(plain.contains("──── 2/2"));

    // -p hunk headers do not contain the hidden gap / expansion arrows (the
    // file banner above them carries the collapse caret).
    assert!(!plain.contains("more lines"));
    assert!(
        !rendered
            .lines()
            .filter(|line| line.contains("──── 1/2") || line.contains("──── 2/2"))
            .any(|line| line.contains('▼')),
        "hunk headers must not carry expansion arrows"
    );

    // The divider paints the theme canvas instead of inheriting the terminal
    // background: a light terminal running the dark theme would otherwise
    // show a white band across every hunk header.
    let dark_divider = rendered
        .lines()
        .find(|line| line.contains("──── 1/2"))
        .expect("hunk divider line");
    assert!(
        dark_divider.starts_with("\x1b[48;5;233m"),
        "the dark divider must set the theme canvas background: {dark_divider:?}"
    );

    let light = render_file_diff(&out.files[0], None, &DiffuseTheme::light(), true);
    let light_divider = light
        .lines()
        .find(|line| line.contains("──── 1/2"))
        .expect("hunk divider line");
    assert!(
        light_divider.starts_with("\x1b[48;2;250;250;250m"),
        "the light divider must set the theme canvas background: {light_divider:?}"
    );
}

#[test]
fn test_render_file_diff_extends_background_to_terminal_width() {
    yansi::enable();
    let diff = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n ctx1\n-old1\n+new1\n ctx2\n";
    let new_content = Some(
        [(PathBuf::from("a.txt"), "ctx1\nnew1\nctx2\n".to_string())]
            .into_iter()
            .collect(),
    );
    let old_content = Some(
        [(PathBuf::from("a.txt"), "ctx1\nold1\nctx2\n".to_string())]
            .into_iter()
            .collect(),
    );
    let out = crate::core::pipeline::run_pipeline_full(
        diff,
        new_content,
        old_content,
        crate::core::pipeline::PipelineOptions::default(),
    );
    assert_eq!(out.files.len(), 1);

    let width = 80;
    let rendered =
        render_file_diff_with_width(&out.files[0], None, &DiffuseTheme::dark(), true, width);

    let lines: Vec<&str> = rendered.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        let plain = strip_ansi(line);
        let vis_w = crate::width::display_width(&plain);
        assert_eq!(
            vis_w, width,
            "line {i} visual width {vis_w} does not match expected terminal width {width}: {line:?}"
        );
        assert!(
            line.ends_with("\x1b[0m"),
            "line {i} must reset ANSI styling at end of terminal width: {line:?}"
        );
    }

    // Verify background tints are active on trailing spaces before reset
    let theme = DiffuseTheme::dark();
    let del_bg = theme.row_style(crate::core::parse::RowKind::Del).tint_bg();
    let add_bg = theme.row_style(crate::core::parse::RowKind::Add).tint_bg();
    let header_bg = theme.palette[crate::theme::Cursor::Rest]
        .file_header
        .bg
        .bg_code();

    // Line 0: Header bar
    assert!(lines[0].starts_with(&header_bg));
    // The banner runs out its ruler to the terminal width.
    assert!(lines[0].ends_with("━\x1b[0m"));

    // Lines 3 and 4: the replacement stays a deletion and an addition sharing
    // one line number, because `old1` and `new1` have no salient match.
    assert!(lines[3].contains(&del_bg));
    assert!(lines[3].ends_with(&format!("{del_bg}  \x1b[0m")) || lines[3].ends_with("  \x1b[0m"));
    assert!(strip_ansi(lines[3]).contains("old1"));

    assert!(lines[4].contains(&add_bg));
    assert!(strip_ansi(lines[4]).contains("new1"));

    // Line 5: Context row (ctx2)
    assert!(strip_ansi(lines[5]).contains("ctx2"));

    // Direct check on write_file_header_bar_with_width
    let mut header_buf = String::new();
    crate::diff::header::write_file_header_bar_with_width(
        &mut header_buf,
        &out.files[0],
        None,
        &theme,
        Some(120),
    )
    .unwrap();
    let header_plain = strip_ansi(&header_buf);
    assert_eq!(
        crate::width::display_width(header_plain.trim_end_matches('\n')),
        120
    );
    // The banner extends across the requested width with its ruler fill.
    assert!(header_buf.ends_with("━\x1b[0m\n"));
}

#[test]
fn test_render_file_diff_multiline_wrapping_extends_last_line_to_width() {
    yansi::enable();
    let long_line = "x".repeat(130);
    let diff = format!(
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,1 +1,1 @@\n-{long_line}\n+{long_line}\n"
    );
    let new_content = Some(
        [(PathBuf::from("a.txt"), format!("{long_line}\n"))]
            .into_iter()
            .collect(),
    );
    let old_content = Some(
        [(PathBuf::from("a.txt"), format!("{long_line}\n"))]
            .into_iter()
            .collect(),
    );
    let out = crate::core::pipeline::run_pipeline_full(
        &diff,
        new_content,
        old_content,
        crate::core::pipeline::PipelineOptions::default(),
    );
    assert_eq!(out.files.len(), 1);

    let width = 80;
    let rendered =
        render_file_diff_with_width(&out.files[0], None, &DiffuseTheme::dark(), true, width);

    for (i, line) in rendered.lines().enumerate() {
        let plain = strip_ansi(line);
        let vis_w = crate::width::display_width(&plain);
        assert_eq!(
            vis_w % width,
            0,
            "line {i} visual width {vis_w} must be a multiple of terminal width {width} so the last line is fully painted: {line:?}"
        );
        assert!(
            line.ends_with("\x1b[0m"),
            "line {i} must reset ANSI styling at the end of the line: {line:?}"
        );
    }
}

#[test]
fn test_render_file_diff_continuation_lines_indented_gutter_width() {
    yansi::enable();
    // NOTE: the pair must be a genuine modification — a fully identical pair
    // normalizes to Ctx and has no `~` gutter. Only the tail word differs, so
    // the asserted slices (shared prefix on both sides) hold however the Mod
    // row renders.
    let long_line_old = format!("{} {}", "abcdefghij".repeat(9), "bcdefghij");
    let long_line_new = format!("{} {}", "abcdefghij".repeat(9), "BCDEFGHIJ");
    let diff = format!(
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,1 +1,1 @@\n-{long_line_old}\n+{long_line_new}\n"
    );
    let new_content = Some(
        [(PathBuf::from("a.txt"), format!("{long_line_new}\n"))]
            .into_iter()
            .collect(),
    );
    let old_content = Some(
        [(PathBuf::from("a.txt"), format!("{long_line_old}\n"))]
            .into_iter()
            .collect(),
    );
    let out = crate::core::pipeline::run_pipeline_full(
        &diff,
        new_content,
        old_content,
        crate::core::pipeline::PipelineOptions::default(),
    );

    let width = 80;
    let rendered =
        render_file_diff_with_width(&out.files[0], None, &DiffuseTheme::dark(), true, width);

    let lines: Vec<&str> = rendered.lines().collect();
    let diff_lines: Vec<&str> = lines
        .into_iter()
        .filter(|l| !l.contains("a.txt") && !l.contains("──── 1/1"))
        .collect();

    assert_eq!(
        diff_lines.len(),
        2,
        "expected 2 segments for 1 wrapped mod row: {diff_lines:#?}"
    );
    for line in &diff_lines {
        let plain = strip_ansi(line);
        assert_eq!(
            crate::width::display_width(&plain),
            width,
            "each segment must be exactly terminal width"
        );
    }

    let plain0 = strip_ansi(diff_lines[0]);
    assert_eq!(
        &plain0[0..8],
        "     1 ~",
        "segment 0 starts with line number gutter"
    );
    assert_eq!(
        &plain0[8..18],
        "abcdefghij",
        "segment 0 content starts at col 8"
    );

    let plain1 = strip_ansi(diff_lines[1]);
    assert_eq!(
        &plain1[0..8],
        "        ",
        "continuation segment must start with 8 spaces"
    );
    assert_eq!(
        &plain1[8..18],
        "cdefghijab",
        "continuation content starts at col 8 with offset 72"
    );
    assert!(
        diff_lines[1].starts_with("\x1b[48;"),
        "continuation line must preserve row background tint"
    );
}

#[test]
fn test_render_file_diff_expanded_mod_continuation_lines_extend_box_glyph() {
    let long_line_old = "old_value_".repeat(10); // 100 characters
    let long_line_new = "new_value_".repeat(10); // 100 characters
    let diff = format!(
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,1 +1,1 @@\n-{long_line_old}\n+{long_line_new}\n"
    );
    let new_content = Some(
        [(PathBuf::from("a.txt"), format!("{long_line_new}\n"))]
            .into_iter()
            .collect(),
    );
    let old_content = Some(
        [(PathBuf::from("a.txt"), format!("{long_line_old}\n"))]
            .into_iter()
            .collect(),
    );
    let out = crate::core::pipeline::run_pipeline_full(
        &diff,
        new_content,
        old_content,
        crate::core::pipeline::PipelineOptions::default(),
    );

    let width = 80;
    let theme = DiffuseTheme::dark();
    let rendered =
        render_file_diff_with_options(&out.files[0], None, &theme, true, width, Some(true), None);

    let lines: Vec<&str> = rendered.lines().collect();
    let diff_lines: Vec<&str> = lines
        .into_iter()
        .filter(|l| !l.contains("a.txt") && !l.contains("──── 1/1"))
        .collect();

    assert_eq!(
        diff_lines.len(),
        4,
        "expected 4 segments for expanded wrapped mod row: {diff_lines:#?}"
    );

    // Ungrouped expanded mods carry no box borders: '~-' / '~+' prefixes
    // and blank continuation gutters.
    let plain_del0 = strip_ansi(diff_lines[0]);
    let prefix_del0: String = plain_del0.chars().take(8).collect();
    assert_eq!(prefix_del0, "     1~-");

    let plain_del1 = strip_ansi(diff_lines[1]);
    let prefix_del1: String = plain_del1.chars().take(8).collect();
    assert_eq!(prefix_del1, "        ");

    let plain_add0 = strip_ansi(diff_lines[2]);
    let prefix_add0: String = plain_add0.chars().take(8).collect();
    assert_eq!(prefix_add0, "     1~+");

    let plain_add1 = strip_ansi(diff_lines[3]);
    let prefix_add1: String = plain_add1.chars().take(8).collect();
    assert_eq!(prefix_add1, "        ");
}

#[test]
fn test_render_file_diff_expanded_mod_multi_segment_continuation_box_glyphs() {
    // Both old and new lines are ~180 chars, wrapping into 3 segments each at
    // width 80
    let long_line_old = "old_val_prefix_".repeat(12);
    let long_line_new = "new_val_prefix_".repeat(12);
    let diff = format!(
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,1 +1,1 @@\n-{long_line_old}\n+{long_line_new}\n"
    );
    let new_content = Some(
        [(PathBuf::from("a.txt"), format!("{long_line_new}\n"))]
            .into_iter()
            .collect(),
    );
    let old_content = Some(
        [(PathBuf::from("a.txt"), format!("{long_line_old}\n"))]
            .into_iter()
            .collect(),
    );
    let out = crate::core::pipeline::run_pipeline_full(
        &diff,
        new_content,
        old_content,
        crate::core::pipeline::PipelineOptions::default(),
    );

    let width = 80;
    let theme = DiffuseTheme::dark();
    let rendered =
        render_file_diff_with_options(&out.files[0], None, &theme, true, width, Some(true), None);

    let lines: Vec<&str> = rendered.lines().collect();
    let diff_lines: Vec<&str> = lines
        .into_iter()
        .filter(|l| !l.contains("a.txt") && !l.contains("──── 1/1"))
        .collect();

    // 3 del segments + 3 add segments = 6 total diff lines
    assert_eq!(
        diff_lines.len(),
        6,
        "expected 6 segments for 3-segment del + 3-segment add: {diff_lines:#?}"
    );

    // Ungrouped expanded mods carry no box borders on either styled or plain
    // legs
    let pfx = |s: &str| -> String { strip_ansi(s).chars().take(8).collect() };
    assert_eq!(pfx(diff_lines[0]), "     1~-");
    assert_eq!(pfx(diff_lines[1]), "        ");
    assert_eq!(pfx(diff_lines[2]), "        ");
    assert_eq!(pfx(diff_lines[3]), "     1~+");
    assert_eq!(pfx(diff_lines[4]), "        ");
    assert_eq!(pfx(diff_lines[5]), "        ");

    // Unstyled (plain text) leg verification
    let rendered_plain =
        render_file_diff_with_options(&out.files[0], None, &theme, false, width, Some(true), None);
    let plain_lines: Vec<&str> = rendered_plain
        .lines()
        .filter(|l| !l.contains("a.txt") && !l.contains("──── 1/1"))
        .collect();
    let plain_pfx = |s: &str| -> String { strip_ansi(s).chars().take(8).collect() };
    assert_eq!(plain_pfx(plain_lines[0]), "     1~-");
    assert_eq!(plain_pfx(plain_lines[1]), "        ");
    assert_eq!(plain_pfx(plain_lines[2]), "        ");
    assert_eq!(plain_pfx(plain_lines[3]), "     1~+");
    assert_eq!(plain_pfx(plain_lines[4]), "        ");
    assert_eq!(plain_pfx(plain_lines[5]), "        ");
}

#[test]
fn test_render_file_diff_adjacent_expanded_mods_merged_into_unified_cluster() {
    let diff = r#"diff --git a/a.txt b/a.txt
--- a/a.txt
+++ b/a.txt
@@ -1,3 +1,3 @@
-let val_one = 1;
-let val_two = 2;
-let val_three = 3;
+let val_one = 10;
+let val_two = 20;
+let val_three = 30;
"#;
    let new_content = Some(
        [(
            PathBuf::from("a.txt"),
            "let val_one = 10;\nlet val_two = 20;\nlet val_three = 30;\n".to_string(),
        )]
        .into_iter()
        .collect(),
    );
    let old_content = Some(
        [(
            PathBuf::from("a.txt"),
            "let val_one = 1;\nlet val_two = 2;\nlet val_three = 3;\n".to_string(),
        )]
        .into_iter()
        .collect(),
    );
    let out = crate::core::pipeline::run_pipeline_full(
        diff,
        new_content,
        old_content,
        crate::core::pipeline::PipelineOptions::default(),
    );

    let width = 80;
    let theme = DiffuseTheme::dark();
    let rendered =
        render_file_diff_with_options(&out.files[0], None, &theme, true, width, Some(true), None);

    let lines: Vec<&str> = rendered.lines().collect();
    let diff_lines: Vec<&str> = lines
        .into_iter()
        .filter(|l| !l.contains("a.txt") && !l.contains("──── 1/1"))
        .collect();

    // Reflowed ungrouped expanded mods emit 3 deletions followed by 3 additions
    // with no box borders
    assert_eq!(
        diff_lines.len(),
        6,
        "expected 6 lines for 3 reflowed adjacent mod rows: {diff_lines:#?}"
    );

    let p0: String = strip_ansi(diff_lines[0]).chars().take(8).collect();
    let p1: String = strip_ansi(diff_lines[1]).chars().take(8).collect();
    let p2: String = strip_ansi(diff_lines[2]).chars().take(8).collect();
    let p3: String = strip_ansi(diff_lines[3]).chars().take(8).collect();
    let p4: String = strip_ansi(diff_lines[4]).chars().take(8).collect();
    let p5: String = strip_ansi(diff_lines[5]).chars().take(8).collect();
    assert_eq!(p0, "     1~-");
    assert_eq!(p1, "     2~-");
    assert_eq!(p2, "     3~-");
    assert_eq!(p3, "     1~+");
    assert_eq!(p4, "     2~+");
    assert_eq!(p5, "     3~+");

    // Verify reflowed text correspondence
    assert!(diff_lines[0].contains("val_one") && diff_lines[0].contains("1"));
    assert!(diff_lines[1].contains("val_two") && diff_lines[1].contains("2"));
    assert!(diff_lines[2].contains("val_three") && diff_lines[2].contains("3"));
    assert!(diff_lines[3].contains("val_one") && diff_lines[3].contains("10"));
    assert!(diff_lines[4].contains("val_two") && diff_lines[4].contains("20"));
    assert!(diff_lines[5].contains("val_three") && diff_lines[5].contains("30"));
}

#[test]
fn test_raw_pipeline_output_opens_with_traditional_header() {
    let diff = "diff --git a/a.txt b/a.txt\nindex 1111111..2222222 100644\n--- a/a.txt\n+++ b/a.txt\n@@ -1,2 +1,2 @@\n-old line one\n+new line one\n";
    let new_content = [(PathBuf::from("a.txt"), "new line one\n".to_string())]
        .into_iter()
        .collect();
    let old_content = [(PathBuf::from("a.txt"), "old line one\n".to_string())]
        .into_iter()
        .collect();
    let out = crate::core::pipeline::run_pipeline_full(
        diff,
        Some(new_content),
        Some(old_content),
        PipelineOptions::default(),
    );
    let rendered = render_raw_pipeline_output(&out, &DiffuseTheme::dark());
    let stripped = strip_ansi(&rendered);
    let mut lines = stripped.lines();
    assert_eq!(lines.next(), Some("--- a/a.txt"));
    assert_eq!(lines.next(), Some("+++ b/a.txt"));
    assert!(
        !stripped.contains('\u{2550}'),
        "raw output must not carry the banner ruler"
    );
    let hunk_fg = DiffuseTheme::dark().palette[crate::theme::Cursor::Rest]
        .hunk_divider
        .fg
        .fg_code();
    assert!(
        rendered.contains(&format!("{hunk_fg}@@ -1,2 +1,2 @@")),
        "hunk header must be painted in hunk header purple: {rendered:?}"
    );
}

#[test]
fn test_render_side_by_side_diff_output() {
    let diff = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n ctx line\n-old line\n+new line\n ctx line 2\n";
    let new_content = [(
        PathBuf::from("a.txt"),
        "ctx line\nnew line\nctx line 2\n".to_string(),
    )]
    .into_iter()
    .collect();
    let old_content = [(
        PathBuf::from("a.txt"),
        "ctx line\nold line\nctx line 2\n".to_string(),
    )]
    .into_iter()
    .collect();
    let out = crate::core::pipeline::run_pipeline_full(
        diff,
        Some(new_content),
        Some(old_content),
        PipelineOptions::default(),
    );
    let theme = DiffuseTheme::dark();
    let rendered =
        render_file_diff_with_all_options(&out.files[0], None, &theme, true, 80, None, None, true);
    let stripped = strip_ansi(&rendered);
    assert!(
        stripped.contains('│'),
        "side-by-side pager output must contain center divider"
    );
    assert!(stripped.contains("old line"));
    assert!(stripped.contains("new line"));

    let pipe_rendered =
        render_pipeline_output_with_all_options(&out, &theme, true, 80, None, None, true);
    let pipe_stripped = strip_ansi(&pipe_rendered);
    assert!(pipe_stripped.contains('│'));
}

#[test]
fn test_peer_group_box_frame_unified_wrapped_expanded_and_split() {
    use crate::core::{
        merge::RunKind,
        parse::{GroupId, PeerGroup, RowKind},
        wire::{OutputFile, OutputHunk, OutputRow, OutputRun},
    };
    use diffuse_syntax::color::TokenColor;

    let g = |slot| {
        Some(PeerGroup {
            id: GroupId(1),
            slot,
            slots: 3,
            n: 1,
            m: 3,
        })
    };
    let rows = vec![
        OutputRow {
            kind: RowKind::Mod,
            mov_side: None,
            old_line: Some(10),
            new_line: Some(20),
            runs: vec![
                OutputRun {
                    kind: RunKind::Ctx,
                    color: TokenColor::Default,
                    sgr: None,
                    text: "fn f(".into(),
                },
                OutputRun {
                    kind: RunKind::Del,
                    color: TokenColor::Default,
                    sgr: None,
                    text: "a: usize)".into(),
                },
            ],
            wholesale: false,
            group: g(0),
        },
        OutputRow {
            kind: RowKind::Add,
            mov_side: None,
            old_line: None,
            new_line: Some(21),
            runs: vec![OutputRun {
                kind: RunKind::Add,
                color: TokenColor::Default,
                sgr: None,
                text: "    a: usize,".into(),
            }],
            wholesale: false,
            group: g(1),
        },
        OutputRow {
            kind: RowKind::Add,
            mov_side: None,
            old_line: None,
            new_line: Some(22),
            runs: vec![OutputRun {
                kind: RunKind::Add,
                color: TokenColor::Default,
                sgr: None,
                text: ") -> very_long_closing_signature_text_that_wraps".into(),
            }],
            wholesale: false,
            group: g(2),
        },
    ];
    let file = OutputFile {
        path: "src/lib.rs".into(),
        status: diffuse_core::FileStatus::Modified,
        old_bytes: Some(100),
        new_bytes: Some(120),
        hunks: vec![OutputHunk {
            old_start: 10,
            old_count: 1,
            new_start: 20,
            new_count: 3,
            rows: rows.clone(),
        }],
        ..OutputFile::default()
    };
    let theme = DiffuseTheme::dark();

    // 1. Unified collapsed (wide): ┌... ~ / │... + / └... +
    let unified =
        render_file_diff_with_all_options(&file, None, &theme, true, 120, None, None, false);
    let u_lines: Vec<String> = strip_ansi(&unified)
        .lines()
        .skip(2)
        .map(str::to_string)
        .collect();
    assert!(
        u_lines[0].starts_with("┌   20 ~"),
        "slot 0: {:?}",
        u_lines[0]
    );
    assert!(
        u_lines[1].starts_with("│   21 +"),
        "slot 1: {:?}",
        u_lines[1]
    );
    assert!(
        u_lines[2].starts_with("└   22 +"),
        "slot 2: {:?}",
        u_lines[2]
    );

    // 2. Unified wrapped (narrow width=32): bottom row opens with │... + and
    //    closes on final wrapped seg with └
    let wrapped =
        render_file_diff_with_all_options(&file, None, &theme, true, 32, None, None, false);
    let w_lines: Vec<String> = strip_ansi(&wrapped)
        .lines()
        .skip(2)
        .map(str::to_string)
        .collect();
    assert!(
        w_lines[0].starts_with("┌   20 ~"),
        "wrap 0: {:?}",
        w_lines[0]
    );
    assert!(
        w_lines[1].starts_with("│   21 +"),
        "wrap 1: {:?}",
        w_lines[1]
    );
    assert!(
        w_lines[2].starts_with("│   22 +"),
        "wrapped bottom seg 0 must use │... +, got: {:?}",
        w_lines[2]
    );
    assert!(
        w_lines.last().unwrap().starts_with("└       "),
        "wrapped bottom final seg must close with └, got: {:?}",
        w_lines.last().unwrap()
    );

    // 3. Unified expanded mod inside group: ┌...~- / │...~+ / │... + / └... +
    let expanded =
        render_file_diff_with_all_options(&file, None, &theme, true, 120, Some(true), None, false);
    let e_lines: Vec<String> = strip_ansi(&expanded)
        .lines()
        .skip(2)
        .map(str::to_string)
        .collect();
    assert!(
        e_lines[0].starts_with("┌   10~-"),
        "exp del: {:?}",
        e_lines[0]
    );
    assert!(
        e_lines[1].starts_with("│   20~+"),
        "exp add: {:?}",
        e_lines[1]
    );
    assert!(
        e_lines[2].starts_with("│   21 +"),
        "exp slot1: {:?}",
        e_lines[2]
    );
    assert!(
        e_lines[3].starts_with("└   22 +"),
        "exp slot2: {:?}",
        e_lines[3]
    );

    // 4. Split (side-by-side): same heavy box extent on BOTH left (blank on
    //    slots 1..2) and right panes
    let split = render_file_diff_with_all_options(&file, None, &theme, true, 140, None, None, true);
    let s_lines: Vec<String> = strip_ansi(&split)
        .lines()
        .skip(2)
        .map(str::to_string)
        .collect();
    assert!(
        s_lines[0].starts_with("┌   10~-"),
        "sbs0 left: {:?}",
        s_lines[0]
    );
    assert!(
        s_lines[0].contains("│┌   20~+"),
        "sbs0 right: {:?}",
        s_lines[0]
    );
    assert!(
        s_lines[1].starts_with("│       "),
        "sbs1 left blank: {:?}",
        s_lines[1]
    );
    assert!(
        s_lines[1].contains("││   21 +"),
        "sbs1 right: {:?}",
        s_lines[1]
    );
    assert!(
        s_lines[2].starts_with("└       "),
        "sbs2 left blank: {:?}",
        s_lines[2]
    );
    assert!(
        s_lines[2].contains("│└   22 +"),
        "sbs2 right: {:?}",
        s_lines[2]
    );
}

#[test]
fn test_render_pipeline_output_projected_left_right_and_empty() {
    let diff = "\
diff --git a/mod.rs b/mod.rs
--- a/mod.rs
+++ b/mod.rs
@@ -1,2 +1,2 @@
-old_val
+new_val
 keep
diff --git a/added.rs b/added.rs
new file mode 100644
--- /dev/null
+++ b/added.rs
@@ -0,0 +1,1 @@
+only_new
";
    let out =
        crate::core::pipeline::run_pipeline_full(diff, None, None, PipelineOptions::default());
    let theme = DiffuseTheme::dark();

    let left_out = out.project_left(crate::core::DEFAULT_CONTEXT_LINES);
    let left_rendered = strip_ansi(&render_pipeline_output_projected(
        &left_out,
        &theme,
        true,
        80,
        None,
        None,
        GutterSide::Left,
    ));
    assert!(left_rendered.contains("1/1"));
    assert!(left_rendered.contains("old_val"));
    assert!(!left_rendered.contains("new_val"));
    assert!(!left_rendered.contains("added.rs"));

    let right_out = out.project_right(crate::core::DEFAULT_CONTEXT_LINES);
    let right_rendered = strip_ansi(&render_pipeline_output_projected(
        &right_out,
        &theme,
        true,
        80,
        None,
        None,
        GutterSide::Right,
    ));
    assert!(right_rendered.contains("1/2"));
    assert!(right_rendered.contains("2/2"));
    assert!(right_rendered.contains("new_val"));
    assert!(!right_rendered.contains("old_val"));
    assert!(right_rendered.contains("added.rs"));

    let empty = PipelineOutput {
        files: Vec::new(),
        branch: String::new(),
        untracked_skipped: Vec::new(),
    };
    let empty_rendered =
        render_pipeline_output_projected(&empty, &theme, true, 80, None, None, GutterSide::Left);
    assert_eq!(empty_rendered, "\x1b[0m");
}

#[test]
fn test_parallel_multi_file_pager_rendering_matches_sequential() {
    let diff = "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,2 +1,2 @@
-let a = 1;
+let a = 2;
 keep
diff --git a/b.rs b/b.rs
--- a/b.rs
+++ b/b.rs
@@ -1,2 +1,2 @@
-let b = 1;
+let b = 2;
 keep
diff --git a/c.rs b/c.rs
--- a/c.rs
+++ b/c.rs
@@ -1,2 +1,2 @@
-let c = 1;
+let c = 2;
 keep
diff --git a/d.rs b/d.rs
--- a/d.rs
+++ b/d.rs
@@ -1,2 +1,2 @@
-let d = 1;
+let d = 2;
 keep
";
    let out =
        crate::core::pipeline::run_pipeline_full(diff, None, None, PipelineOptions::default());
    assert!(out.files.len() >= 4);
    let theme = DiffuseTheme::dark();
    let total = out.files.len();

    let mut seq_unified = String::new();
    let mut seq_sbs = String::new();
    let mut seq_raw = String::new();
    for (fi, f) in out.files.iter().enumerate() {
        let badge = Some(Badge {
            idx: fi,
            total: Some(total),
        });
        seq_unified.push_str(&render_file_diff_with_all_options(
            f, badge, &theme, true, 80, None, None, false,
        ));
        seq_sbs.push_str(&render_file_diff_with_all_options(
            f, badge, &theme, true, 161, None, None, true,
        ));
        seq_raw.push_str(&render_raw_file_diff_with_width(f, badge, &theme, 80));
    }
    seq_unified.push_str("\x1b[0m");
    seq_sbs.push_str("\x1b[0m");
    seq_raw.push_str("\x1b[0m");

    assert_eq!(
        render_pipeline_output_with_all_options(&out, &theme, true, 80, None, None, false),
        seq_unified
    );
    assert_eq!(
        render_pipeline_output_with_all_options(&out, &theme, true, 161, None, None, true),
        seq_sbs
    );
    assert_eq!(render_raw_pipeline_output(&out, &theme), seq_raw);
    assert_eq!(
        render_pipeline_output_projected(&out, &theme, true, 80, None, None, GutterSide::Left),
        {
            let mut seq_left = String::new();
            for (fi, f) in out.files.iter().enumerate() {
                seq_left.push_str(&render_file_diff_projected(
                    f,
                    Some(Badge {
                        idx: fi,
                        total: Some(total),
                    }),
                    &theme,
                    true,
                    80,
                    None,
                    None,
                    GutterSide::Left,
                ));
            }
            seq_left.push_str("\x1b[0m");
            seq_left
        }
    );

    // Invoking from inside a Rayon worker takes the sequential guard branch
    // and must produce identical output without nested cross-pool dispatch.
    crate::ui_pool().install(|| {
        assert_eq!(
            render_pipeline_output_with_all_options(&out, &theme, true, 80, None, None, false),
            seq_unified
        );
        assert_eq!(
            render_pipeline_output_with_all_options(&out, &theme, true, 161, None, None, true),
            seq_sbs
        );
        assert_eq!(render_raw_pipeline_output(&out, &theme), seq_raw);
    });
}

#[test]
fn test_projected_render_suppresses_expand_mods() {
    let diff = "\
diff --git a/foo.rs b/foo.rs
--- a/foo.rs
+++ b/foo.rs
@@ -1,3 +1,3 @@
 fn main() {
-    let x = old_value;
+    let x = new_value;
 }
";
    let out =
        crate::core::pipeline::run_pipeline_full(diff, None, None, PipelineOptions::default());
    let theme = DiffuseTheme::dark();

    for (label, proj, side) in [
        (
            "left",
            out.project_left(crate::core::DEFAULT_CONTEXT_LINES),
            GutterSide::Left,
        ),
        (
            "right",
            out.project_right(crate::core::DEFAULT_CONTEXT_LINES),
            GutterSide::Right,
        ),
    ] {
        let pipe_none = render_pipeline_output_projected(&proj, &theme, true, 80, None, None, side);
        let pipe_false =
            render_pipeline_output_projected(&proj, &theme, true, 80, Some(false), None, side);
        let pipe_true =
            render_pipeline_output_projected(&proj, &theme, true, 80, Some(true), None, side);
        assert_eq!(pipe_true, pipe_none, "{label} pipeline None vs Some(true)");
        assert_eq!(
            pipe_true, pipe_false,
            "{label} pipeline Some(false) vs Some(true)"
        );

        let file = &proj.files[0];
        let file_none = render_file_diff_projected(file, None, &theme, true, 80, None, None, side);
        let file_true =
            render_file_diff_projected(file, None, &theme, true, 80, Some(true), None, side);
        assert_eq!(file_true, file_none, "{label} file None vs Some(true)");

        let plain = strip_ansi(&file_true);
        assert!(
            !plain.contains("~-") && !plain.contains("~+"),
            "{label} projected output must not emit expanded mod glyphs:\n{plain}"
        );
    }
}
