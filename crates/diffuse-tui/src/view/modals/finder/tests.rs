use std::path::PathBuf;

use ratatui::{Terminal, backend::TestBackend, layout::Rect};

use super::*;
use crate::{
    core::{
        counts::FileCounts,
        merge::RunKind,
        parse::RowKind,
        wire::{OutputFile, OutputHunk, OutputRow, OutputRun, PipelineOutput},
    },
    finder::FileFinderState,
    render::DiffuseTheme,
    view::modals::geometry::finder_modal_area,
};

fn dummy_row(kind: RowKind, line: u32, text: &str) -> OutputRow {
    let run_kind = match kind {
        RowKind::Del => RunKind::Del,
        RowKind::Add => RunKind::Add,
        _ => RunKind::Ctx,
    };
    OutputRow {
        kind,
        mov_side: None,
        new_line: Some(line),
        old_line: Some(line),
        runs: vec![OutputRun::new(run_kind, text.to_string())],
        wholesale: false,
        group: None,
    }
}

fn sample_finder_output() -> PipelineOutput {
    let file1 = OutputFile {
        path: PathBuf::from("TODO.md"),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: diffuse_core::FileStatus::Modified,
        new_line_count: 2,
        old_line_count: 0,
        new_content: vec![],
        old_content: vec![],
        hunks: vec![OutputHunk {
            old_start: 1,
            old_count: 0,
            new_start: 1,
            new_count: 2,
            rows: vec![
                dummy_row(RowKind::Add, 1, "+ First todo item"),
                dummy_row(RowKind::Add, 2, "+ Second todo item"),
            ],
        }],
        raw_hunks: vec![],
        counts: FileCounts {
            adds: 2,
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
    };
    let file2 = OutputFile {
        path: PathBuf::from("crates/diffuse-tui/src/app/render.rs"),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: diffuse_core::FileStatus::Modified,
        new_line_count: 127,
        old_line_count: 295,
        new_content: vec![],
        old_content: vec![],
        hunks: vec![OutputHunk {
            old_start: 10,
            old_count: 1,
            new_start: 10,
            new_count: 1,
            rows: vec![
                dummy_row(RowKind::Del, 10, "- old render line"),
                dummy_row(RowKind::Add, 10, "+ new render line"),
            ],
        }],
        raw_hunks: vec![],
        counts: FileCounts {
            adds: 127,
            dels: 295,
            mods: 2,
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

    PipelineOutput {
        files: vec![file1, file2],
        branch: "main".to_string(),
        untracked_skipped: vec![],
    }
}

#[test]
fn test_ratatui_finder_modal_widget() {
    let output = PipelineOutput {
        files: vec![],
        branch: "main".to_string(),
        untracked_skipped: vec![],
    };
    let mut finder = FileFinderState::new(&output.files, 0, 0);
    finder.query = "main".to_string();

    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();

    terminal
        .draw(|f| {
            render_finder_modal_widget(f, &output, &finder, &DiffuseTheme::dark(), f.area());
        })
        .unwrap();

    let buffer = terminal.backend().buffer();
    let mut text = String::new();
    for y in 0..24 {
        for x in 0..80 {
            text.push_str(buffer[(x, y)].symbol());
        }
        text.push('\n');
    }
    assert!(text.contains("FIND FILE"));
    assert!(text.contains("@ main█"));
    assert!(text.contains("No matching files in diff"));
}

#[test]
fn test_ratatui_finder_modal_visual_layout() {
    let output = sample_finder_output();
    let finder = FileFinderState::new(&output.files, 0, 0);

    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();

    terminal
        .draw(|f| {
            render_finder_modal_widget(f, &output, &finder, &DiffuseTheme::dark(), f.area());
        })
        .unwrap();

    let buffer = terminal.backend().buffer();
    let mut lines = Vec::new();
    for y in 0..24 {
        let mut line = String::new();
        for x in 0..80 {
            line.push_str(buffer[(x, y)].symbol());
        }
        lines.push(line.trim_end().to_string());
    }
    let full_text = lines.join("\n");

    // Top Finder Box
    assert!(full_text.contains("FIND FILE (1/2)"));
    assert!(full_text.contains("@ █"));
    assert!(full_text.contains("▶ TODO.md"));
    assert!(full_text.contains("+2"));
    assert!(!full_text.contains("+2 -0 ~0"));
    assert!(
        full_text.contains("crates/diffuse-tui/src/app/render.rs")
            || full_text.contains("…/diffuse-tui/src/app/render.rs")
    );
    assert!(full_text.contains("−295 +127 ~2"));

    // Bottom Preview Box
    assert!(full_text.contains("PREVIEW"));
    assert!(full_text.contains("+ First todo item"));
    assert!(full_text.contains("+ Second todo item"));

    let modal_area = finder_modal_area(Rect::new(0, 0, 80, 24));
    let add_tint_bg = crate::view::to_color(
        DiffuseTheme::dark().palette[crate::render::Cursor::Rest][crate::render::DiffKind::Add]
            .surface
            .bg,
    );
    let mut found_preview_row = false;
    for y in 0..24 {
        let mut line = String::new();
        for x in 0..80 {
            line.push_str(buffer[(x, y)].symbol());
        }
        if line.contains("First todo item") {
            found_preview_row = true;
            for x in (modal_area.x + 1)..(modal_area.x + modal_area.width - 1) {
                assert_eq!(
                    buffer[(x, y)].bg,
                    add_tint_bg,
                    "cell at ({x}, {y}) must have add_tint_bg across full width of preview modal"
                );
            }
            assert_ne!(buffer[(0, y)].bg, add_tint_bg);
            assert_ne!(buffer[(79, y)].bg, add_tint_bg);
        }
    }
    assert!(
        found_preview_row,
        "preview row containing 'First todo item' must exist"
    );
}

#[test]
fn test_finder_modal_navigation_updates_preview_visual_layout() {
    let output = sample_finder_output();
    let mut finder = FileFinderState::new(&output.files, 0, 0);
    // Move down to select the second file
    finder.move_down();
    assert_eq!(finder.selected_idx, 1);

    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();

    terminal
        .draw(|f| {
            render_finder_modal_widget(f, &output, &finder, &DiffuseTheme::dark(), f.area());
        })
        .unwrap();

    let buffer = terminal.backend().buffer();
    let mut lines = Vec::new();
    for y in 0..24 {
        let mut line = String::new();
        for x in 0..80 {
            line.push_str(buffer[(x, y)].symbol());
        }
        lines.push(line.trim_end().to_string());
    }
    let full_text = lines.join("\n");

    // Top Finder Box reflects selection on second file
    assert!(full_text.contains("FIND FILE (2/2)"));
    assert!(full_text.contains("TODO.md"));

    // Bottom Preview Box reflects preview of the second file
    assert!(full_text.contains("PREVIEW"));
    assert!(full_text.contains("- old render line"));
    assert!(full_text.contains("+ new render line"));

    let modal_area = finder_modal_area(Rect::new(0, 0, 80, 24));
    let del_tint_bg = crate::view::to_color(
        DiffuseTheme::dark().palette[crate::render::Cursor::Rest][crate::render::DiffKind::Del]
            .surface
            .bg,
    );
    let add_tint_bg = crate::view::to_color(
        DiffuseTheme::dark().palette[crate::render::Cursor::Rest][crate::render::DiffKind::Add]
            .surface
            .bg,
    );
    let mut found_del = false;
    let mut found_add = false;
    for y in 0..24 {
        let mut line = String::new();
        for x in 0..80 {
            line.push_str(buffer[(x, y)].symbol());
        }
        if line.contains("old render line") {
            found_del = true;
            for x in (modal_area.x + 1)..(modal_area.x + modal_area.width - 1) {
                assert_eq!(
                    buffer[(x, y)].bg,
                    del_tint_bg,
                    "del preview row at ({x}, {y}) must have del_tint_bg to full width"
                );
            }
            assert_ne!(buffer[(0, y)].bg, del_tint_bg);
            assert_ne!(buffer[(79, y)].bg, del_tint_bg);
        }
        if line.contains("new render line") {
            found_add = true;
            for x in (modal_area.x + 1)..(modal_area.x + modal_area.width - 1) {
                assert_eq!(
                    buffer[(x, y)].bg,
                    add_tint_bg,
                    "add preview row at ({x}, {y}) must have add_tint_bg to full width"
                );
            }
            assert_ne!(buffer[(0, y)].bg, add_tint_bg);
            assert_ne!(buffer[(79, y)].bg, add_tint_bg);
        }
    }
    assert!(found_del, "must find deleted preview row");
    assert!(found_add, "must find added preview row");
}

#[test]
fn test_finder_modal_visual_layout() {
    let output = sample_finder_output();
    let finder = FileFinderState::new(&output.files, 0, 0);

    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|f| {
            render_finder_modal_widget(f, &output, &finder, &DiffuseTheme::dark(), f.area());
        })
        .unwrap();

    let buffer = terminal.backend().buffer();
    let mut joined = String::new();
    for y in 0..24 {
        for x in 0..80 {
            joined.push_str(buffer[(x, y)].symbol());
        }
        joined.push('\n');
    }
    assert!(joined.contains("FIND FILE (1/2)"));
    assert!(joined.contains('@'));
    assert!(joined.contains("TODO.md"));
    assert!(joined.contains("+2"));
    assert!(!joined.contains("+2 -0 ~0"));
    assert!(joined.contains("First todo item"));
    assert!(joined.contains("Second todo item"));
}

#[test]
fn test_finder_modal_preview_renders_standard_hunk_dividers() {
    let file = OutputFile {
        path: PathBuf::from("src/main.rs"),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: diffuse_core::FileStatus::Modified,
        new_line_count: 50,
        old_line_count: 50,
        new_content: vec![],
        old_content: vec![],
        hunks: vec![
            OutputHunk {
                old_start: 5,
                old_count: 1,
                new_start: 5,
                new_count: 2,
                rows: vec![dummy_row(RowKind::Add, 5, "first hunk add")],
            },
            OutputHunk {
                old_start: 30,
                old_count: 2,
                new_start: 31,
                new_count: 1,
                rows: vec![
                    dummy_row(RowKind::Del, 30, "second hunk del"),
                    dummy_row(RowKind::Add, 31, "second hunk add"),
                ],
            },
        ],
        raw_hunks: vec![],
        counts: FileCounts {
            adds: 2,
            dels: 1,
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

    let output = PipelineOutput {
        files: vec![file],
        branch: "main".to_string(),
        untracked_skipped: vec![],
    };
    let finder = FileFinderState::new(&output.files, 0, 0);

    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|f| {
            render_finder_modal_widget(f, &output, &finder, &DiffuseTheme::dark(), f.area());
        })
        .unwrap();

    let buffer = terminal.backend().buffer();
    let mut full_text = String::new();
    for y in 0..24 {
        for x in 0..80 {
            full_text.push_str(buffer[(x, y)].symbol());
        }
        full_text.push('\n');
    }

    // Must contain both hunk divider badges
    assert!(
        full_text.contains("1/2"),
        "preview must show 1/2 divider: {full_text}"
    );
    assert!(
        full_text.contains("2/2"),
        "preview must show 2/2 divider: {full_text}"
    );
    assert!(full_text.contains("first hunk add"));
    assert!(full_text.contains("second hunk del"));
    assert!(full_text.contains("second hunk add"));

    // Must NOT contain expansion icons
    assert!(
        !full_text.contains('◆'),
        "divider must not contain expansion icons"
    );
    assert!(
        !full_text.contains('▲'),
        "divider must not contain expansion icons"
    );
    assert!(
        !full_text.contains('▼'),
        "divider must not contain expansion icons"
    );
}

#[test]
fn test_finder_modal_narrow_screen_no_wrapping() {
    let file = OutputFile {
        path: PathBuf::from("crates/diffuse-tui/src/view/diff_grid.rs"),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: diffuse_core::FileStatus::Modified,
        new_line_count: 10,
        old_line_count: 10,
        new_content: vec![],
        old_content: vec![],
        hunks: vec![OutputHunk {
            old_start: 10,
            old_count: 1,
            new_start: 10,
            new_count: 1,
            rows: vec![
                dummy_row(
                    RowKind::Add,
                    10,
                    "+ very long addition line exceeding narrow screen width",
                ),
                dummy_row(
                    RowKind::Del,
                    11,
                    "- another long deletion line exceeding width",
                ),
            ],
        }],
        raw_hunks: vec![],
        counts: FileCounts {
            adds: 116,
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
    };

    let output = PipelineOutput {
        files: vec![file],
        branch: "main".to_string(),
        untracked_skipped: vec![],
    };
    let finder = FileFinderState::new(&output.files, 0, 0);

    // Ratatui backend on a 44x24 terminal
    let backend = TestBackend::new(44, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|f| {
            render_finder_modal_widget(f, &output, &finder, &DiffuseTheme::dark(), f.area());
        })
        .unwrap();

    let buffer = terminal.backend().buffer();
    let mut text = String::new();
    for y in 0..24 {
        for x in 0..44 {
            text.push_str(buffer[(x, y)].symbol());
        }
        text.push('\n');
    }
    assert!(text.contains("FIND FILE"));
    assert!(text.contains("diff_grid.rs") || text.contains("…"));
}

#[test]
fn test_finder_modal_lines_exact_width_wide_and_narrow() {
    let file_specs = [
        ("crates/diffuse-tui/src/app/tests.rs", 73, 0, 0),
        ("crates/diffuse-tui/src/event.rs", 3, 7, 3),
        ("crates/diffuse-tui/src/view/diff_grid.rs", 116, 0, 0),
        ("crates/diffuse-tui/src/view/mod.rs", 3, 0, 2),
        ("crates/diffuse-tui/src/view/modals.rs", 1010, 17, 35),
        ("plan/Ratatui Migration.md", 0, 0, 2),
    ];

    let files: Vec<OutputFile> = file_specs
        .iter()
        .map(|(path, adds, dels, mods)| OutputFile {
            path: PathBuf::from(path),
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
                old_count: 0,
                new_start: 1,
                new_count: 1,
                rows: vec![dummy_row(RowKind::Add, 1, "+ line content")],
            }],
            raw_hunks: vec![],
            counts: FileCounts {
                adds: *adds,
                dels: *dels,
                mods: *mods,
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
        })
        .collect();

    let output = PipelineOutput {
        files,
        branch: "main".to_string(),
        untracked_skipped: vec![],
    };

    // Test across widths: mobile (44), narrow (60), standard (80), laptop
    // (120), ultrawide (322)
    for &w in &[44, 60, 80, 120, 322] {
        for sel in 0..file_specs.len() {
            let mut finder = FileFinderState::new(&output.files, 0, 0);
            finder.selected_idx = sel;

            let backend = TestBackend::new(w, 24);
            let mut terminal = Terminal::new(backend).unwrap();
            terminal
                .draw(|f| {
                    render_finder_modal_widget(
                        f,
                        &output,
                        &finder,
                        &DiffuseTheme::dark(),
                        f.area(),
                    );
                })
                .unwrap();

            let buffer = terminal.backend().buffer();
            let mut text = String::new();
            for y in 0..24 {
                for x in 0..w {
                    text.push_str(buffer[(x, y)].symbol());
                }
                text.push('\n');
            }
            assert!(
                text.contains("FIND FILE"),
                "w={w}, sel={sel}: modal must render its title"
            );
            assert!(
                text.contains("line content"),
                "w={w}, sel={sel}: preview must render the selected file's row"
            );
        }
    }
}

#[test]
fn test_finder_modal_proportional_height_scaling() {
    let output = PipelineOutput {
        files: (0..30)
            .map(|i| OutputFile {
                path: PathBuf::from(format!("file_{i}.rs")),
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
                counts: Default::default(),
                fences: vec![],
                notes: vec![],
                content_runs: vec![],
                is_binary: false,
                old_bytes: None,
                new_bytes: None,
                raw_source: None,
                load_state: diffuse_core::wire::FileLoadState::Loaded,
            })
            .collect(),
        branch: "main".to_string(),
        untracked_skipped: vec![],
    };
    let finder = FileFinderState::new(&output.files, 0, 0);
    let backend = TestBackend::new(100, 60);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|f| {
            render_finder_modal_widget(f, &output, &finder, &DiffuseTheme::dark(), f.area());
        })
        .unwrap();
    let buffer = terminal.backend().buffer();
    let mut text = String::new();
    for y in 0..60 {
        for x in 0..100 {
            text.push_str(buffer[(x, y)].symbol());
        }
        text.push('\n');
    }
    assert!(text.contains("file_0.rs"));
    assert!(text.contains("file_8.rs"));
    assert!(!text.contains("file_9.rs"));

    // Constrained terminal (height 14): exactly 3 visible files (file_0.rs
    // through file_2.rs)
    let backend_constrained = TestBackend::new(80, 14);
    let mut term_constrained = Terminal::new(backend_constrained).unwrap();
    term_constrained
        .draw(|f| {
            render_finder_modal_widget(f, &output, &finder, &DiffuseTheme::dark(), f.area());
        })
        .unwrap();
    let buf_constrained = term_constrained.backend().buffer();
    let mut text_constrained = String::new();
    for y in 0..14 {
        for x in 0..80 {
            text_constrained.push_str(buf_constrained[(x, y)].symbol());
        }
        text_constrained.push('\n');
    }
    assert!(text_constrained.contains("file_0.rs"));
    assert!(text_constrained.contains("file_2.rs"));
    assert!(!text_constrained.contains("file_3.rs"));
}

#[test]
fn test_finder_modal_counts_format_omits_zero_and_matches_canonical_order() {
    fn make_test_file(path: &str, counts: FileCounts) -> OutputFile {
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
            counts,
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

    let files = vec![
        make_test_file(
            "src/full.rs",
            FileCounts {
                dels: 5,
                adds: 10,
                mods: 2,
                movs: 3,
                ..Default::default()
            },
        ),
        make_test_file(
            "src/adds_only.rs",
            FileCounts {
                dels: 0,
                adds: 4,
                mods: 0,
                movs: 0,
                ..Default::default()
            },
        ),
        make_test_file(
            "src/dels_mods.rs",
            FileCounts {
                dels: 2,
                adds: 0,
                mods: 1,
                movs: 0,
                ..Default::default()
            },
        ),
        make_test_file("src/clean.rs", FileCounts::default()),
    ];

    let output = PipelineOutput {
        branch: "main".to_string(),
        untracked_skipped: vec![],
        files,
    };

    let mut finder = FileFinderState::new(&output.files, 0, 0);
    finder.selected_idx = 0; // src/full.rs selected

    let theme = DiffuseTheme::dark();

    // Ratatui widget test
    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|f| {
            render_finder_modal_widget(f, &output, &finder, &theme, f.area());
        })
        .unwrap();

    let buffer = terminal.backend().buffer();
    let mut rendered_lines = Vec::new();
    for y in 0..24 {
        let mut line = String::new();
        for x in 0..80 {
            line.push_str(buffer[(x, y)].symbol());
        }
        rendered_lines.push(line);
    }
    let full_rendered = rendered_lines.join("\n");
    assert!(full_rendered.contains("−5 +10 ~2 ≈3"));
    assert!(full_rendered.contains("+4"));
    assert!(full_rendered.contains("−2 ~1"));
    assert!(!full_rendered.contains("+4 -0 ~0"));
    assert!(!full_rendered.contains("+0 -2 ~1"));

    // Verify cell color attributes:
    // Selected row (src/full.rs) counts must use modal_selected_fg &
    // modal_selected_bg
    let modal_sel_fg = crate::view::to_color(theme.palette.ui.modal_selected_fg);
    let modal_sel_bg = crate::view::to_color(theme.palette.ui.modal_selected_bg);
    let modal_dim_fg = crate::view::to_color(theme.palette.ui.modal_dim);
    let modal_bg = crate::view::to_color(theme.palette.ui.bg_modal);

    // Find the row containing "−5 +10 ~2 ≈3"
    let mut found_full_row = false;
    let mut found_adds_row = false;
    for y in 0..24 {
        let line = &rendered_lines[y];
        if line.contains("−5 +10 ~2 ≈3") {
            found_full_row = true;
            let byte_idx = line.find('−').unwrap();
            let col = line[..byte_idx].chars().count();
            assert_eq!(buffer[(col as u16, y as u16)].fg, modal_sel_fg);
            assert_eq!(buffer[(col as u16, y as u16)].bg, modal_sel_bg);
        }
        if line.contains("+4") {
            found_adds_row = true;
            let byte_idx = line.find("+4").unwrap();
            let col = line[..byte_idx].chars().count();
            assert_eq!(buffer[(col as u16, y as u16)].fg, modal_dim_fg);
            assert_eq!(buffer[(col as u16, y as u16)].bg, modal_bg);
        }
    }
    assert!(found_full_row, "must find selected row with counts");
    assert!(found_adds_row, "must find unselected row with counts");
}

#[test]
fn test_finder_mouse_hover_preserves_scroll_offset_and_click_jumps() {
    use crate::{
        app::{AppState, temp_notes_path},
        command::TuiCommand,
        event::{
            Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind, dispatch_event_batch,
        },
    };

    let mut diff = String::new();
    for i in 0..10 {
        diff.push_str(&format!(
            "diff --git a/file_{i}.rs b/file_{i}.rs\nnew file mode 100644\n--- /dev/null\n+++ b/file_{i}.rs\n@@ -0,0 +1 @@\n+let v = {i};\n"
        ));
    }
    let out = diffuse_core::pipeline::run_pipeline_full(
        &diff,
        None,
        None,
        diffuse_core::pipeline::PipelineOptions::default(),
    );
    let mut state = AppState::new(out, "repo".into(), temp_notes_path(), DiffuseTheme::dark());
    state.execute(TuiCommand::OpenFileFinder);
    let _ = state.render_to_buffer(100, 30);

    // Move selection past max_visible so scroll_offset > 0.
    let visible_count = state
        .file_finder
        .as_ref()
        .unwrap()
        .hit_map
        .visible_items
        .len();
    for _ in 0..=visible_count + 2 {
        state.file_finder.as_mut().unwrap().move_down();
    }
    let _ = state.render_to_buffer(100, 30);
    let (hm, saved_scroll) = {
        let f = state.file_finder.as_ref().unwrap();
        assert!(f.scroll_offset > 0, "expected scroll_offset > 0");
        (f.hit_map.clone(), f.scroll_offset)
    };

    let mouse = |kind: MouseEventKind, col: u16, row: u16| {
        Event::Mouse(MouseEvent {
            kind,
            column: col,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };

    // Hovering top visible row changes selection without shifting scroll_offset.
    let top_item = hm.visible_items[0];
    assert!(dispatch_event_batch(
        &mut state,
        vec![mouse(MouseEventKind::Moved, hm.modal_x + 2, hm.list_y)]
    ));
    assert_eq!(state.file_finder.as_ref().unwrap().selected_idx, top_item);
    let _ = state.render_to_buffer(100, 30);
    assert_eq!(
        state.file_finder.as_ref().unwrap().scroll_offset,
        saved_scroll,
        "hovering top visible row must preserve scroll_offset"
    );

    // Hovering the same row again skips repaint.
    assert!(!dispatch_event_batch(
        &mut state,
        vec![mouse(MouseEventKind::Moved, hm.modal_x + 5, hm.list_y)]
    ));

    // Borders and outside rows resolve to None and skip repaint.
    assert_eq!(hm.item_at(hm.list_y as usize, hm.modal_x as usize), None);
    assert_eq!(
        hm.item_at(hm.list_y as usize, (hm.modal_x + hm.modal_w - 1) as usize),
        None
    );
    assert!(!dispatch_event_batch(
        &mut state,
        vec![
            mouse(MouseEventKind::Moved, hm.modal_x, hm.list_y),
            mouse(
                MouseEventKind::Moved,
                hm.modal_x + hm.modal_w - 1,
                hm.list_y
            ),
            mouse(MouseEventKind::Moved, 0, 0),
        ]
    ));

    // Right/middle-click on a file row inside modal is ignored.
    assert!(!dispatch_event_batch(
        &mut state,
        vec![
            mouse(
                MouseEventKind::Down(MouseButton::Right),
                hm.modal_x + 2,
                hm.list_y
            ),
            mouse(
                MouseEventKind::Down(MouseButton::Middle),
                hm.modal_x + 2,
                hm.list_y
            ),
        ]
    ));
    assert!(state.file_finder.is_some());

    // Left-click jumps to the clicked visible row and returns true.
    let target_match = hm.visible_items[1];
    let target_fi = state.file_finder.as_ref().unwrap().matches[target_match].file_idx;
    assert!(dispatch_event_batch(
        &mut state,
        vec![mouse(
            MouseEventKind::Down(MouseButton::Left),
            hm.modal_x + 2,
            hm.list_y + 1
        )]
    ));
    assert!(state.file_finder.is_none());
    assert_eq!(state.current_file_idx(), target_fi);
}

#[test]
fn test_finder_mouse_wheel_scroll_branches() {
    use crate::{
        app::{AppState, temp_notes_path},
        command::TuiCommand,
        event::{Event, KeyModifiers, MouseEvent, MouseEventKind, dispatch_event_batch},
    };

    let mut diff = String::new();
    for i in 0..10 {
        diff.push_str(&format!(
            "diff --git a/file_{i}.rs b/file_{i}.rs\nnew file mode 100644\n--- /dev/null\n+++ b/file_{i}.rs\n@@ -0,0 +1 @@\n+let v = {i};\n"
        ));
    }
    let out = diffuse_core::pipeline::run_pipeline_full(
        &diff,
        None,
        None,
        diffuse_core::pipeline::PipelineOptions::default(),
    );
    let mut state = AppState::new(out, "repo".into(), temp_notes_path(), DiffuseTheme::dark());
    state.execute(TuiCommand::OpenFileFinder);
    let _ = state.render_to_buffer(100, 30);

    let hm = state.file_finder.as_ref().unwrap().hit_map.clone();
    let max_visible = hm.max_visible;
    let max_scroll = 10 - max_visible;
    let mouse = |kind: MouseEventKind, col: u16, row: u16| {
        Event::Mouse(MouseEvent {
            kind,
            column: col,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };

    // ScrollUp at top (scroll_offset == 0) is a no-op.
    assert!(!dispatch_event_batch(
        &mut state,
        vec![mouse(MouseEventKind::ScrollUp, hm.modal_x + 2, hm.list_y)]
    ));

    // ScrollDown on the query line inside finder_area scrolls down and clamps
    // selected_idx into the visible range.
    assert!(dispatch_event_batch(
        &mut state,
        vec![mouse(
            MouseEventKind::ScrollDown,
            hm.modal_x + 2,
            hm.modal_y + 1
        )]
    ));
    {
        let f = state.file_finder.as_ref().unwrap();
        assert_eq!(f.scroll_offset, 1);
        assert!(f.selected_idx >= 1);
    }

    // Advance to max_scroll; one more ScrollDown at bottom returns false.
    for _ in 1..max_scroll {
        assert!(dispatch_event_batch(
            &mut state,
            vec![mouse(MouseEventKind::ScrollDown, hm.modal_x + 2, hm.list_y)]
        ));
    }
    assert_eq!(
        state.file_finder.as_ref().unwrap().scroll_offset,
        max_scroll
    );
    assert!(!dispatch_event_batch(
        &mut state,
        vec![mouse(MouseEventKind::ScrollDown, hm.modal_x + 2, hm.list_y)]
    ));

    // Scroll over the preview pane scrolls the file list as well.
    let preview_row = hm.modal_y + hm.modal_h - 3;
    assert!(dispatch_event_batch(
        &mut state,
        vec![mouse(MouseEventKind::ScrollUp, hm.modal_x + 2, preview_row)]
    ));
    assert_eq!(
        state.file_finder.as_ref().unwrap().scroll_offset,
        max_scroll - 1
    );
    assert!(dispatch_event_batch(
        &mut state,
        vec![mouse(
            MouseEventKind::ScrollDown,
            hm.modal_x + 2,
            preview_row
        )]
    ));
    assert_eq!(
        state.file_finder.as_ref().unwrap().scroll_offset,
        max_scroll
    );

    // Scroll outside modal returns false.
    assert!(!dispatch_event_batch(
        &mut state,
        vec![mouse(MouseEventKind::ScrollDown, 0, 0)]
    ));

    // When filtered matches fit within max_visible, scrolling returns false.
    let files = state.active_output().files.clone();
    {
        let f = state.file_finder.as_mut().unwrap();
        f.query = "file_1".into();
        f.update_matches(&files);
    }
    assert!(!dispatch_event_batch(
        &mut state,
        vec![
            mouse(MouseEventKind::ScrollDown, hm.modal_x + 2, hm.list_y),
            mouse(MouseEventKind::ScrollUp, hm.modal_x + 2, hm.list_y),
        ]
    ));

    // Empty match list also returns false.
    {
        let f = state.file_finder.as_mut().unwrap();
        f.query = "zzzz_no_match".into();
        f.update_matches(&files);
    }
    assert!(!dispatch_event_batch(
        &mut state,
        vec![mouse(MouseEventKind::ScrollDown, hm.modal_x + 2, hm.list_y)]
    ));
}
