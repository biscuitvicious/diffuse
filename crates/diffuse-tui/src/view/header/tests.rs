use std::path::{Path, PathBuf};

use ratatui::style::{Color, Modifier};

use super::*;
use crate::{
    core::{
        counts::FileCounts,
        notes::NoteStatus,
        wire::{OutputFile, OutputNote},
    },
    render::DiffuseTheme,
};

#[test]
fn test_ratatui_header_and_status_lines() {
    let file = OutputFile {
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

    let header_line = header_bar_line(
        "diffuse",
        &DiffuseTheme::dark(),
        None,
        None,
        None,
        false,
        None,
        usize::MAX,
    );
    assert!(header_line.to_string().contains("diffuse"));
    assert!(
        !header_line.to_string().contains("src/"),
        "top header must not show the directory prefix (it lives in the secondary bar)"
    );
    assert!(
        !header_line.to_string().contains("main.rs"),
        "top header must not show the current file"
    );

    // Rename file test
    let rename_file = OutputFile {
        path: PathBuf::from("crates/diffuse-core/src/algo.rs"),
        old_path: Some(PathBuf::from("crates/diffuse-core/src/algo/mod.rs")),
        old_mode: None,
        new_mode: None,
        status: diffuse_core::FileStatus::Renamed,
        new_line_count: 10,
        old_line_count: 10,
        new_content: vec![],
        old_content: vec![],
        hunks: vec![],
        raw_hunks: vec![],
        counts: FileCounts::default(),
        fences: vec![],
        notes: vec![],
        content_runs: vec![],
        is_binary: false,
        old_bytes: None,
        new_bytes: None,
        raw_source: None,
        load_state: diffuse_core::wire::FileLoadState::Loaded,
    };

    let rename_header = header_bar_line(
        "diffuse",
        &DiffuseTheme::dark(),
        None,
        None,
        None,
        false,
        None,
        usize::MAX,
    );
    assert!(rename_header.to_string().contains("diffuse"));
    assert!(
        !rename_header.to_string().contains("crates/"),
        "top header must not show the directory prefix"
    );
    assert!(
        !rename_header.to_string().contains("algo.rs"),
        "top header must not show the current file"
    );

    let ctx = StatusBarContext {
        cur_fi: 0,
        total_files: 2,
        cur_hunk: 0,
        total_hunks: 1,
        hunk_edit: false,
        view_mode: crate::types::ViewMode::Unified,
        expanded_diff: false,
        col_offset: 4,
        num_buffer: "12",
        common_prefix: Some(Path::new("src/")),
        width: 80,
        is_streaming: true,
        is_expanding_gaps: false,
        streaming_dot: "●",
        status_message: None,
        search_overlay: None,
        subline_drag_side: None,
        file: Some(&file),
        hunk_counts: None,
        theme: crate::render::DiffuseTheme::dark(),
    };
    let status_line = status_bar_line(ctx);
    assert!(!status_line.to_string().contains("hunk 1/1"));
    assert!(!status_line.to_string().contains("file 1/2"));
    assert!(status_line.to_string().contains("streaming..."));
    assert!(status_line.to_string().contains("col 4+"));
    assert!(status_line.to_string().contains("go 12"));
    assert!(status_line.to_string().contains("src/"));
    assert!(!status_line.to_string().contains("prefix:"));
    assert!(
        !status_line.to_string().contains("main.rs"),
        "secondary status bar must omit current file path"
    );
    assert!(
        !status_line.to_string().contains("−2 +5 ~1"),
        "secondary status bar must omit file change counts"
    );

    // Directory prefix leads; streaming trails last: prefix, col, go,
    // streaming.
    let text = status_line.to_string();
    let pfx = text.find("src/").expect("must show directory prefix");
    let col = text.find("col 4+").expect("must show col offset");
    let go = text.find("go 12").expect("must show go buffer");
    let stream = text.find("streaming...").expect("must show streaming");
    assert!(
        pfx < col && col < go && go < stream,
        "order must be prefix, col, go, streaming: {text}"
    );
    assert!(
        !text.contains("hunk"),
        "status line must omit hunk data: {text}"
    );
    // Renamed files do not show path in the secondary status bar.
    let rename_ctx = StatusBarContext {
        common_prefix: Some(Path::new("crates/")),
        file: Some(&rename_file),
        ..ctx
    };
    let rename_text = status_bar_line(rename_ctx).to_string();
    assert!(
        rename_text.contains("crates/"),
        "secondary status bar must show the directory prefix: {rename_text}"
    );
    assert!(
        !rename_text.contains("algo.rs"),
        "secondary status bar must not contain file path: {rename_text}"
    );

    let hunk_span = status_line
        .spans
        .iter()
        .find(|s| s.content.contains("streaming..."))
        .expect("must have streaming span");
    assert!(
        hunk_span.style.add_modifier.contains(Modifier::BOLD),
        "streaming span must be bold"
    );

    let rib = bottom_ribbon_line(80, &DiffuseTheme::dark().palette.ui);
    assert!(rib.to_string().starts_with(" [h]help [q]uit [:]cmd"));
    assert!(!rib.to_string().contains("[↑/↓]move"));
    assert!(rib.to_string().contains("[j/k]hunk"));
    assert!(rib.to_string().contains("[/]find"));
}

#[test]
fn test_header_bar_zero_notes_suppressed() {
    let file = OutputFile {
        path: PathBuf::from("src/main.rs"),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: diffuse_core::FileStatus::Modified,
        new_line_count: 0,
        old_line_count: 0,
        new_content: vec![],
        old_content: vec![],
        hunks: vec![],
        raw_hunks: vec![],
        counts: FileCounts::default(),
        fences: vec![],
        notes: vec![],
        content_runs: vec![],
        is_binary: false,
        old_bytes: None,
        new_bytes: None,
        raw_source: None,
        load_state: diffuse_core::wire::FileLoadState::Loaded,
    };
    // Ratatui status bar: must not contain "💬" when there are no notes.
    let line = status_bar_line(StatusBarContext {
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
    });
    assert!(
        !line.to_string().contains("💬"),
        "TUI status line must not show note icon when there are no notes"
    );
    // Top header with empty global counts: no note icon either.
    let header_line = header_bar_line(
        "repo",
        &DiffuseTheme::dark(),
        None,
        None,
        None,
        false,
        None,
        usize::MAX,
    );
    assert!(
        !header_line.to_string().contains("💬"),
        "header must not show note icon when global counts are empty"
    );
}

#[test]
fn test_header_bar_nonzero_notes_shown() {
    let file = OutputFile {
        path: PathBuf::from("src/main.rs"),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: diffuse_core::FileStatus::Modified,
        new_line_count: 0,
        old_line_count: 0,
        new_content: vec![],
        old_content: vec![],
        hunks: vec![],
        raw_hunks: vec![],
        counts: FileCounts {
            adds: 0,
            dels: 0,
            mods: 0,
            movs: 0,
            notes: 2,
            ..Default::default()
        },
        fences: vec![],
        notes: vec![
            OutputNote {
                id: "n1".to_string(),
                file: PathBuf::from("src/main.rs"),
                location: crate::core::notes::NoteLocation::line(
                    crate::core::notes::DiffCoord::new_side(1),
                ),
                text: "note one".to_string(),
                created_at: 0,
                runs: vec![],
                content_hash: None,
                status: NoteStatus::Open,
                original_source_rows: Vec::new(),
            },
            OutputNote {
                id: "n2".to_string(),
                file: PathBuf::from("src/main.rs"),
                location: crate::core::notes::NoteLocation::line(
                    crate::core::notes::DiffCoord::new_side(2),
                ),
                text: "note two".to_string(),
                created_at: 0,
                runs: vec![],
                content_hash: None,
                status: NoteStatus::Open,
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
    // Transient-only status bar: notes no longer surface here.
    let ctx = StatusBarContext {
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
        hunk_counts: Some(file.counts),
        theme: crate::render::DiffuseTheme::dark(),
    };
    // Ratatui status bar: carries the active view-mode badge.
    let line = status_bar_line(ctx);
    assert_eq!(
        line.to_string().trim(),
        "unified diff",
        "TUI status line must show the unified diff badge"
    );
    // Global counts surface notes in the top header too.
    let global = FileCounts {
        adds: 0,
        dels: 0,
        mods: 0,
        movs: 0,
        notes: 2,
        ..Default::default()
    };
    let header_line = header_bar_line(
        "repo",
        &DiffuseTheme::dark(),
        Some(global),
        None,
        None,
        false,
        None,
        usize::MAX,
    );
    assert!(
        header_line.to_string().contains("💬2"),
        "header must show global '💬2'"
    );
}

#[test]
fn test_header_bar_global_mod_counts_ratatui() {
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
        hunks: vec![],
        raw_hunks: vec![],
        counts: FileCounts {
            adds: 15,
            dels: 7,
            mods: 6,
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

    let global_counts = FileCounts {
        adds: 15,
        dels: 7,
        mods: 6,
        movs: 0,
        notes: 0,
        ..Default::default()
    };

    let header_line = header_bar_line(
        "diffuse",
        &DiffuseTheme::dark(),
        Some(global_counts),
        None,
        None,
        false,
        None,
        usize::MAX,
    );
    let text = header_line.to_string();
    assert_eq!(
        text, " diffuse −7 +15 ~6",
        "header text must format: diffuse <global mod counts> with no dot separator"
    );

    // Verify highlighting colors of global mod counts
    let del_span = header_line
        .spans
        .iter()
        .find(|s| s.content == "−7")
        .expect("must have −7 span");
    assert_eq!(del_span.style.fg, Some(Color::Indexed(203)));
    assert!(del_span.style.add_modifier.contains(Modifier::BOLD));

    let add_span = header_line
        .spans
        .iter()
        .find(|s| s.content == " +15")
        .expect("must have +15 span");
    assert_eq!(add_span.style.fg, Some(Color::Indexed(120)));
    assert!(add_span.style.add_modifier.contains(Modifier::BOLD));

    let mod_span = header_line
        .spans
        .iter()
        .find(|s| s.content == " ~6")
        .expect("must have ~6 span");
    assert_eq!(mod_span.style.fg, Some(Color::Indexed(214)));
    assert!(mod_span.style.add_modifier.contains(Modifier::BOLD));

    // With moved lines
    let global_with_movs = FileCounts {
        adds: 15,
        dels: 7,
        mods: 6,
        movs: 2,
        notes: 0,
        ..Default::default()
    };
    let mov_header_line = header_bar_line(
        "diffuse",
        &DiffuseTheme::dark(),
        Some(global_with_movs),
        None,
        None,
        false,
        None,
        usize::MAX,
    );
    let mov_text = mov_header_line.to_string();
    assert_eq!(
        mov_text, " diffuse −7 +15 ~6 ≈2",
        "header text must format: diffuse −7 +15 ~6 ≈2 with no dot separator"
    );

    let mov_span = mov_header_line
        .spans
        .iter()
        .find(|s| s.content == " ≈2")
        .expect("must have ≈2 span");
    assert_eq!(mov_span.style.fg, Some(Color::Indexed(147)));
    assert!(mov_span.style.add_modifier.contains(Modifier::BOLD));

    // Hunk counts no longer render in the transient-only status bar.
    let mut file_with_movs = file.clone();
    file_with_movs.counts.movs = 3;
    let status_ctx = StatusBarContext {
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
        width: 120,
        is_streaming: false,
        is_expanding_gaps: false,
        streaming_dot: "●",
        status_message: None,
        search_overlay: None,
        subline_drag_side: None,
        file: Some(&file_with_movs),
        hunk_counts: Some(file_with_movs.counts),
        theme: crate::render::DiffuseTheme::dark(),
    };
    let local_mov_text = status_bar_line(status_ctx).to_string();
    assert_eq!(
        local_mov_text.trim(),
        "unified diff",
        "status line must show unified diff badge when no transient segments, got: {local_mov_text}"
    );
}

#[test]
fn test_header_bar_global_mod_counts_with_common_prefix_and_none_file() {
    let global_counts = FileCounts {
        adds: 20,
        dels: 5,
        mods: 3,
        movs: 0,
        notes: 0,
        ..Default::default()
    };

    // No file in the top header: repo and global counts only; the prefix
    // lives in the secondary bar.
    let none_line = header_bar_line(
        "diffuse",
        &DiffuseTheme::dark(),
        Some(global_counts),
        None,
        None,
        false,
        None,
        usize::MAX,
    );
    assert_eq!(none_line.to_string(), " diffuse −5 +20 ~3");

    // Common prefix + file
    let file = OutputFile {
        path: PathBuf::from("crates/diffuse-tui/src/main.rs"),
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

    let pfx_line = header_bar_line(
        "diffuse",
        &DiffuseTheme::dark(),
        Some(global_counts),
        None,
        None,
        false,
        None,
        usize::MAX,
    );
    assert_eq!(
        pfx_line.to_string(),
        " diffuse −5 +20 ~3",
        "header must omit the directory prefix"
    );

    // The prefix trails in the secondary bar.
    let pfx_status = status_bar_line(StatusBarContext {
        cur_fi: 0,
        total_files: 1,
        cur_hunk: 0,
        total_hunks: 1,
        hunk_edit: false,
        view_mode: crate::types::ViewMode::Unified,
        expanded_diff: false,
        col_offset: 0,
        num_buffer: "",
        common_prefix: Some(Path::new("crates/diffuse-tui/src/")),
        width: 120,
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
    assert_eq!(
        pfx_status.trim(),
        "crates/diffuse-tui/src/ · unified diff",
        "secondary must carry the directory prefix and mode badge, got: {pfx_status}"
    );
}
