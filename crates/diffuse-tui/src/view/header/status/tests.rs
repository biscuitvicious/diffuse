use std::path::{Path, PathBuf};

use super::*;
use crate::core::{
    counts::FileCounts,
    notes::NoteStatus,
    wire::{OutputFile, OutputNote},
};

fn status_test_file(path: &str) -> OutputFile {
    OutputFile {
        path: PathBuf::from(path),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: diffuse_core::FileStatus::Modified,
        new_line_count: 10,
        old_line_count: 10,
        new_content: vec![],
        old_content: vec![],
        hunks: vec![],
        raw_hunks: vec![],
        counts: FileCounts {
            adds: 3,
            dels: 0,
            mods: 0,
            movs: 0,
            notes: 0,
            ..Default::default()
        },
        fences: vec![],
        notes: vec![],
        content_runs: vec![],
        is_binary: false,
        old_bytes: None,
        new_bytes: None,
        raw_source: None,
        load_state: diffuse_core::wire::FileLoadState::Loaded,
    }
}

fn status_ctx<'a>(file: Option<&'a OutputFile>, width: usize) -> StatusBarContext<'a> {
    StatusBarContext {
        cur_fi: 1,
        total_files: 25,
        cur_hunk: 0,
        total_hunks: 1,
        hunk_edit: false,
        view_mode: crate::types::ViewMode::Unified,
        expanded_diff: false,
        col_offset: 0,
        num_buffer: "",
        common_prefix: None,
        width,
        is_streaming: false,
        is_expanding_gaps: false,
        streaming_dot: "●",
        status_message: None,
        search_overlay: None,
        subline_drag_side: None,
        file,
        hunk_counts: None,
        theme: crate::render::DiffuseTheme::dark(),
    }
}

#[test]
fn test_render_status_bar_styling() {
    let ctx = StatusBarContext {
        cur_fi: 0,
        total_files: 11,
        cur_hunk: 0,
        total_hunks: 3,
        hunk_edit: false,
        view_mode: crate::types::ViewMode::Unified,
        expanded_diff: false,
        col_offset: 0,
        num_buffer: "",
        common_prefix: Some(Path::new("crates/diffuse-core/src/")),
        width: 100,
        is_streaming: false,
        is_expanding_gaps: false,
        streaming_dot: "●",
        status_message: None,
        search_overlay: None,
        subline_drag_side: None,
        file: None,
        hunk_counts: None,
        theme: crate::render::DiffuseTheme::dark(),
    };
    let line = status_bar_line(ctx);
    assert_eq!(
        line.to_string().trim(),
        "crates/diffuse-core/src/ · unified diff",
        "TUI status line must carry the directory prefix and mode badge"
    );
    let text = line.to_string();
    assert!(
        !text.contains("hunk 1/3"),
        "status bar must not show hunk badge"
    );
    assert!(
        !text.contains("file 1/11"),
        "status bar must omit file count badge"
    );
    assert!(
        !text.contains("prefix:"),
        "status bar must not contain prefix:"
    );

    // Root changes also do not display "prefix:" in status bar
    let root_ctx = StatusBarContext {
        cur_fi: 0,
        total_files: 5,
        cur_hunk: 0,
        total_hunks: 1,
        hunk_edit: false,
        view_mode: crate::types::ViewMode::Unified,
        expanded_diff: false,
        col_offset: 0,
        num_buffer: "",
        common_prefix: None,
        width: 80,
        is_streaming: false,
        is_expanding_gaps: false,
        streaming_dot: "●",
        status_message: None,
        search_overlay: None,
        subline_drag_side: None,
        file: None,
        hunk_counts: None,
        theme: crate::render::DiffuseTheme::dark(),
    };
    let rendered_root = status_bar_line(root_ctx).to_string();
    assert_eq!(
        rendered_root.trim(),
        "unified diff",
        "status bar must show unified diff badge when no transient segments, got: {rendered_root}"
    );
    assert!(
        !rendered_root.contains("prefix:"),
        "status bar must not show prefix: when files are in root"
    );
}

#[test]
fn test_status_bar_no_branch_indicator() {
    let ctx = StatusBarContext {
        cur_fi: 0,
        total_files: 3,
        cur_hunk: 0,
        total_hunks: 1,
        hunk_edit: false,
        view_mode: crate::types::ViewMode::Unified,
        expanded_diff: false,
        col_offset: 0,
        num_buffer: "",
        common_prefix: None,
        width: 80,
        is_streaming: false,
        is_expanding_gaps: false,
        streaming_dot: "●",
        status_message: None,
        search_overlay: None,
        subline_drag_side: None,
        file: None,
        hunk_counts: None,
        theme: crate::render::DiffuseTheme::dark(),
    };

    // Branch indicator (glyph and name) should not appear in the status bar
    let text = status_bar_line(ctx).to_string();
    assert!(
        !text.contains("\u{2387}"),
        "status bar must NOT show branch glyph"
    );
    assert!(
        !text.contains("work"),
        "status bar must NOT show branch name"
    );
}

#[test]
fn test_status_bar_streaming_dot_blinking() {
    let ctx_dot_on = StatusBarContext {
        cur_fi: 0,
        total_files: 1,
        cur_hunk: 0,
        total_hunks: 1,
        hunk_edit: false,
        view_mode: crate::types::ViewMode::Unified,
        expanded_diff: false,
        col_offset: 0,
        num_buffer: "",
        common_prefix: None,
        width: 80,
        is_streaming: true,
        is_expanding_gaps: false,
        streaming_dot: "●",
        status_message: None,
        search_overlay: None,
        subline_drag_side: None,
        file: None,
        hunk_counts: None,
        theme: crate::render::DiffuseTheme::dark(),
    };
    let line_on = status_bar_line(ctx_dot_on);
    assert!(line_on.to_string().contains("● streaming..."));

    let ctx_dot_off = StatusBarContext {
        cur_fi: 0,
        total_files: 1,
        cur_hunk: 0,
        total_hunks: 1,
        hunk_edit: false,
        view_mode: crate::types::ViewMode::Unified,
        expanded_diff: false,
        col_offset: 0,
        num_buffer: "",
        common_prefix: None,
        width: 80,
        is_streaming: true,
        is_expanding_gaps: false,
        streaming_dot: " ",
        status_message: None,
        search_overlay: None,
        subline_drag_side: None,
        file: None,
        hunk_counts: None,
        theme: crate::render::DiffuseTheme::dark(),
    };
    let line_off = status_bar_line(ctx_dot_off);
    assert!(line_off.to_string().contains("  streaming..."));
}

#[test]
fn test_status_bar_omits_modified_status_and_shows_others() {
    let mut file = OutputFile {
        path: PathBuf::from("src/main.rs"),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: diffuse_core::FileStatus::Modified,
        new_line_count: 10,
        old_line_count: 10,
        new_content: vec![],
        old_content: vec![],
        hunks: vec![],
        raw_hunks: vec![],
        counts: FileCounts {
            adds: 5,
            dels: 2,
            mods: 1,
            movs: 0,
            notes: 0,
            ..Default::default()
        },
        fences: vec![],
        notes: vec![],
        content_runs: vec![],
        is_binary: false,
        old_bytes: None,
        new_bytes: None,
        raw_source: None,
        load_state: diffuse_core::wire::FileLoadState::Loaded,
    };

    // Ratatui line renderer with modified status
    let line_mod = status_bar_line(StatusBarContext {
        cur_fi: 0,
        total_files: 1,
        cur_hunk: 0,
        total_hunks: 1,
        hunk_edit: false,
        view_mode: crate::types::ViewMode::Unified,
        expanded_diff: false,
        col_offset: 0,
        num_buffer: "",
        common_prefix: None,
        width: 80,
        is_streaming: false,
        is_expanding_gaps: false,
        streaming_dot: "●",
        status_message: None,
        search_overlay: None,
        subline_drag_side: None,
        file: Some(&file),
        hunk_counts: None,
        theme: crate::render::DiffuseTheme::dark(),
    })
    .to_string();
    assert!(
        !line_mod.contains("(modified)"),
        "TUI status line must omit '(modified)', got: {line_mod}"
    );

    // Now test with added status
    file.status = diffuse_core::FileStatus::Added;
    let line_add = status_bar_line(StatusBarContext {
        cur_fi: 0,
        total_files: 1,
        cur_hunk: 0,
        total_hunks: 1,
        hunk_edit: false,
        view_mode: crate::types::ViewMode::Unified,
        expanded_diff: false,
        col_offset: 0,
        num_buffer: "",
        common_prefix: None,
        width: 80,
        is_streaming: false,
        is_expanding_gaps: false,
        streaming_dot: "●",
        status_message: None,
        search_overlay: None,
        subline_drag_side: None,
        file: Some(&file),
        hunk_counts: None,
        theme: crate::render::DiffuseTheme::dark(),
    })
    .to_string();
    assert!(
        !line_add.contains("(added)"),
        "TUI status line must omit '(added)', got: {line_add}"
    );

    // Test with deleted status
    file.status = diffuse_core::FileStatus::Deleted;
    let line_del = status_bar_line(StatusBarContext {
        cur_fi: 0,
        total_files: 1,
        cur_hunk: 0,
        total_hunks: 1,
        hunk_edit: false,
        view_mode: crate::types::ViewMode::Unified,
        expanded_diff: false,
        col_offset: 0,
        num_buffer: "",
        common_prefix: None,
        width: 80,
        is_streaming: false,
        is_expanding_gaps: false,
        streaming_dot: "●",
        status_message: None,
        search_overlay: None,
        subline_drag_side: None,
        file: Some(&file),
        hunk_counts: None,
        theme: crate::render::DiffuseTheme::dark(),
    })
    .to_string();
    assert!(
        !line_del.contains("(deleted)"),
        "TUI status line must omit '(deleted)', got: {line_del}"
    );
}

#[test]
fn test_status_bar_shows_file_and_hunk_stats() {
    use crate::core::{
        parse::RowKind,
        wire::{MovSide, OutputHunk, OutputRow},
    };
    let mk = |kind: RowKind| OutputRow {
        kind,
        mov_side: None,
        new_line: None,
        old_line: None,
        runs: vec![],
        wholesale: false,
        group: None,
    };
    let _ = MovSide::Tgt;
    let file = OutputFile {
        path: PathBuf::from("AGENTS.md"),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: diffuse_core::FileStatus::Modified,
        new_line_count: 10,
        old_line_count: 10,
        new_content: vec![],
        old_content: vec![],
        hunks: vec![OutputHunk {
            old_start: 1,
            old_count: 2,
            new_start: 1,
            new_count: 1,
            rows: vec![mk(RowKind::Del), mk(RowKind::Del), mk(RowKind::Add)],
        }],
        raw_hunks: vec![],
        counts: FileCounts {
            adds: 15,
            dels: 7,
            mods: 6,
            movs: 0,
            notes: 1,
            ..Default::default()
        },
        fences: vec![],
        notes: vec![OutputNote {
            id: "n1".to_string(),
            file: PathBuf::from("AGENTS.md"),
            location: crate::core::notes::NoteLocation::line(
                crate::core::notes::DiffCoord::new_side(1),
            ),
            text: "hunk note".to_string(),
            created_at: 0,
            runs: vec![],
            content_hash: None,
            status: NoteStatus::Open,
            original_source_rows: Vec::new(),
        }],
        content_runs: vec![],
        is_binary: false,
        old_bytes: None,
        new_bytes: None,
        raw_source: None,
        load_state: diffuse_core::wire::FileLoadState::Loaded,
    };
    let hunk_counts = file.hunks[0].counts();
    let ctx = StatusBarContext {
        cur_fi: 0,
        total_files: 41,
        cur_hunk: 0,
        total_hunks: 3,
        hunk_edit: false,
        view_mode: crate::types::ViewMode::Unified,
        expanded_diff: false,
        col_offset: 0,
        num_buffer: "",
        common_prefix: None,
        width: 120,
        is_streaming: false,
        is_expanding_gaps: false,
        streaming_dot: "●",
        status_message: None,
        search_overlay: None,
        subline_drag_side: None,
        file: Some(&file),
        hunk_counts: Some(hunk_counts),
        theme: crate::render::DiffuseTheme::dark(),
    };

    // Status bar omits hunk/file/counts data and shows the active mode badge.
    let line = status_bar_line(ctx);
    assert_eq!(
        line.to_string().trim(),
        "unified diff",
        "TUI status line must show unified diff badge when no transient segments"
    );
}

#[test]
fn test_status_bar_full_badges() {
    let file = status_test_file("crates/diffuse-core/src/lib.rs");
    let mut ctx = status_ctx(Some(&file), 80);
    ctx.view_mode = crate::types::ViewMode::RawDiff;
    let line = status_bar_line(ctx);
    assert!(line.to_string().contains("raw diff"));
}

#[test]
fn test_status_bar_abbreviates_badges_on_overflow() {
    let file = status_test_file("crates/diffuse-core/src/lib.rs");
    let mut ctx = status_ctx(Some(&file), 80);
    ctx.view_mode = crate::types::ViewMode::RawDiff;
    ctx.col_offset = 12;
    ctx.num_buffer = "42";
    let text = status_bar_line(ctx).to_string();
    assert!(
        text.contains("raw diff") && text.contains("col 12+") && text.contains("go 42"),
        "multiple transients must be joined: {text:?}"
    );
}

#[test]
fn test_status_bar_line_abbreviates() {
    let file = status_test_file("crates/diffuse-core/src/lib.rs");
    let mut ctx = status_ctx(Some(&file), 80);
    ctx.view_mode = crate::types::ViewMode::RawDiff;
    ctx.col_offset = 12;
    ctx.num_buffer = "42";
    let line = status_bar_line(ctx);
    let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
    assert!(
        text.contains("raw diff") && text.contains("col 12+") && text.contains("go 42"),
        "line must join multiple transients: {text:?}"
    );
}

#[test]
fn test_status_bar_background_styled() {
    let file = status_test_file("src/main.rs");
    let mut ctx = status_ctx(Some(&file), 80);
    ctx.view_mode = crate::types::ViewMode::RawDiff;

    // Dark theme
    ctx.theme = crate::render::DiffuseTheme::dark();
    let dark_line = status_bar_line(ctx);
    assert_eq!(
        dark_line.style.bg,
        Some(crate::view::to_color(
            crate::render::DiffuseTheme::dark().palette.ui.status_bar_bg
        ))
    );

    // Light theme
    ctx.theme = crate::render::DiffuseTheme::light();
    let light_line = status_bar_line(ctx);
    assert_eq!(
        light_line.style.bg,
        Some(crate::view::to_color(
            crate::render::DiffuseTheme::light()
                .palette
                .ui
                .status_bar_bg
        ))
    );
}
