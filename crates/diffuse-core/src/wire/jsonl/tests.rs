use std::{
    path::{Path, PathBuf},
    str,
};

use super::*;
use crate::{
    counts::FileCounts,
    merge::RunKind,
    parse::{FileStatus, GroupId, PeerGroup, RowKind},
    wire::{OutputFile, OutputHunk, OutputRow, OutputRun, PipelineOutput, TokenColor},
};

fn sample_output_file() -> OutputFile {
    OutputFile {
        path: PathBuf::from("src/sample.rs"),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: FileStatus::Modified,
        new_line_count: 3,
        old_line_count: 3,
        new_content: vec![],
        old_content: vec![],
        hunks: vec![OutputHunk {
            old_start: 1,
            old_count: 3,
            new_start: 1,
            new_count: 3,
            rows: vec![
                OutputRow {
                    kind: RowKind::Ctx,
                    mov_side: None,
                    new_line: Some(1),
                    old_line: Some(1),
                    runs: vec![OutputRun {
                        kind: RunKind::Ctx,
                        color: TokenColor::Default,
                        sgr: None,
                        text: "fn main() {".into(),
                    }],
                    wholesale: false,
                    group: None,
                },
                OutputRow {
                    kind: RowKind::Mod,
                    mov_side: None,
                    new_line: Some(2),
                    old_line: Some(2),
                    runs: vec![
                        OutputRun {
                            kind: RunKind::Del,
                            color: TokenColor::Default,
                            sgr: None,
                            text: "    println!(\"world\");".into(),
                        },
                        OutputRun {
                            kind: RunKind::Add,
                            color: TokenColor::Default,
                            sgr: None,
                            text: "    println!(\"hello\");".into(),
                        },
                    ],
                    wholesale: false,
                    group: None,
                },
                OutputRow {
                    kind: RowKind::Ctx,
                    mov_side: None,
                    new_line: Some(3),
                    old_line: Some(3),
                    runs: vec![OutputRun {
                        kind: RunKind::Ctx,
                        color: TokenColor::Default,
                        sgr: None,
                        text: "}".into(),
                    }],
                    wholesale: false,
                    group: None,
                },
            ],
        }],
        raw_hunks: vec![],
        counts: FileCounts {
            adds: 0,
            dels: 0,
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
        load_state: crate::wire::FileLoadState::Loaded,
    }
}

#[test]
fn test_jsonl_roundtrip_single_file() {
    let original = sample_output_file();
    let mut buffer = Vec::new();
    emit_file_jsonl(&original, &mut buffer).expect("emit jsonl");

    let text = str::from_utf8(&buffer).expect("valid utf8");
    let lines: Vec<&str> = text.lines().collect();

    // 1 FileHeader + 1 HunkHeader + 3 Lines + 1 FileFooter = 6 lines
    assert_eq!(lines.len(), 6);
    // Wire file_header must not contain deprecated "bytes" field
    assert!(!lines[0].contains("\"bytes\""));

    let decoded = decode_jsonl_str(text).expect("decode jsonl");
    assert_eq!(decoded.len(), 1);
    let decoded_file = &decoded[0];

    assert_eq!(decoded_file.path, original.path);
    assert_eq!(decoded_file.old_path, original.old_path);
    assert_eq!(decoded_file.status, original.status);
    assert_eq!(decoded_file.new_line_count, original.new_line_count);
    assert_eq!(decoded_file.old_line_count, original.old_line_count);
    assert_eq!(decoded_file.hunks.len(), original.hunks.len());
    assert_eq!(decoded_file.hunks[0].rows, original.hunks[0].rows);
    assert_eq!(decoded_file.counts, original.counts);
}

#[test]
fn test_jsonl_roundtrip_empty_hunks() {
    let mut file = sample_output_file();
    file.hunks.clear();
    let mut buffer = Vec::new();
    emit_file_jsonl(&file, &mut buffer).expect("emit jsonl");

    let text = str::from_utf8(&buffer).expect("valid utf8");
    let lines: Vec<&str> = text.lines().collect();
    // 1 FileHeader + 1 FileFooter = 2 lines
    assert_eq!(lines.len(), 2);

    let decoded = decode_jsonl_str(text).expect("decode jsonl");
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].path, file.path);
    assert!(decoded[0].hunks.is_empty());
}

#[test]
fn test_jsonl_roundtrip_renamed_file() {
    let mut file = sample_output_file();
    file.path = PathBuf::from("src/new.rs");
    file.old_path = Some(PathBuf::from("src/old.rs"));
    file.status = FileStatus::Renamed;
    let mut buffer = Vec::new();
    emit_file_jsonl(&file, &mut buffer).expect("emit jsonl");

    let text = str::from_utf8(&buffer).expect("valid utf8");
    let decoded = decode_jsonl_str(text).expect("decode jsonl");
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].path, Path::new("src/new.rs"));
    assert_eq!(
        decoded[0].old_path.as_deref(),
        Some(Path::new("src/old.rs"))
    );
    assert_eq!(decoded[0].status, "renamed");
}

#[test]
fn test_format_rename_path_and_styling() {
    use crate::wire::{
        RenamePart, diff_rename_path, format_rename_path, format_rename_path_markdown,
        format_rename_path_styled,
    };

    assert_eq!(
        format_rename_path(
            "crates/diffuse-core/src/algo/mod.rs",
            "crates/diffuse-core/src/algo.rs"
        ),
        "crates/diffuse-core/src/{algo/mod.rs => algo.rs}"
    );
    assert_eq!(
        format_rename_path("src/old.rs", "src/new.rs"),
        "src/{old.rs => new.rs}"
    );
    assert_eq!(format_rename_path("same.rs", "same.rs"), "same.rs");

    // Pure insertion and deletion (git-style spaces around `=>`).
    assert_eq!(
        format_rename_path("plan/x.md", "plan/done/x.md"),
        "plan/{ => done}/x.md"
    );
    assert_eq!(
        format_rename_path("plan/done/x.md", "plan/x.md"),
        "plan/{done => }/x.md"
    );
    assert_eq!(format_rename_path("x.rs", "a/x.rs"), "{ => a}/x.rs");
    assert_eq!(format_rename_path("a/x.rs", "x.rs"), "{a => }/x.rs");

    // Shared suffix and multiple disjoint changes.
    assert_eq!(format_rename_path("a/x.rs", "b/x.rs"), "{a => b}/x.rs");
    assert_eq!(
        format_rename_path("a/b/c/d/e.rs", "a/X/c/Y/e.rs"),
        "a/{b => X}/c/{d => Y}/e.rs"
    );
    assert_eq!(
        format_rename_path("src/apply.rs", "crates/diffuse-core/src/apply/mod.rs"),
        "{ => crates/diffuse-core}/src/{apply.rs => apply/mod.rs}"
    );

    // No shared components falls back to `old -> new`.
    assert_eq!(format_rename_path("old.rs", "new.rs"), "old.rs -> new.rs");
    assert_eq!(format_rename_path("a/x.rs", "b/y.rs"), "a/x.rs -> b/y.rs");
    assert_eq!(diff_rename_path("a/x.rs", "b/y.rs"), None);
    assert_eq!(diff_rename_path("same.rs", "same.rs"), None);

    // Leading root slash does not double up.
    assert_eq!(format_rename_path("/a", "/b"), "/{a => b}");
    assert_eq!(format_rename_path("/a/c.rs", "/b/c.rs"), "/{a => b}/c.rs");

    // Structured parts include adjacent separators in Common segments.
    assert_eq!(
        diff_rename_path("a/b/c/d/e.rs", "a/X/c/Y/e.rs"),
        Some(vec![
            RenamePart::Common("a/".to_string()),
            RenamePart::Changed {
                old: "b".to_string(),
                new: "X".to_string(),
            },
            RenamePart::Common("/c/".to_string()),
            RenamePart::Changed {
                old: "d".to_string(),
                new: "Y".to_string(),
            },
            RenamePart::Common("/e.rs".to_string()),
        ])
    );

    let styled = format_rename_path_styled(
        "crates/diffuse-core/src/algo/mod.rs",
        "crates/diffuse-core/src/algo.rs",
        "\x1b[39m",
    );
    assert_eq!(
        styled,
        "crates/diffuse-core/src/{\x1b[3;9malgo/mod.rs\x1b[23;29m => \x1b[1malgo.rs\x1b[22m}"
    );

    // Common segments and delimiters stay plain; `<old>` is italic with
    // strikethrough and `<new>` is bold.
    let multi_styled = format_rename_path_styled("a/b/c/d/e.rs", "a/X/c/Y/e.rs", "\x1b[39m");
    assert_eq!(
        multi_styled,
        "a/{\x1b[3;9mb\x1b[23;29m => \x1b[1mX\x1b[22m}/c/{\x1b[3;9md\x1b[23;29m => \x1b[1mY\x1b[22m}/e.rs"
    );
    assert_eq!(
        format_rename_path_styled("plan/x.md", "plan/done/x.md", "\x1b[39m"),
        "plan/{ => \x1b[1mdone\x1b[22m}/x.md"
    );
    assert_eq!(
        format_rename_path_styled("plan/done/x.md", "plan/x.md", "\x1b[39m"),
        "plan/{\x1b[3;9mdone\x1b[23;29m => }/x.md"
    );

    let md = format_rename_path_markdown(
        "crates/diffuse-core/src/algo/mod.rs",
        "crates/diffuse-core/src/algo.rs",
    );
    assert_eq!(
        md,
        "<u>crates/diffuse-core/src/</u>{algo/mod.rs => algo.rs}"
    );

    let multi_md = format_rename_path_markdown("plan/x.md", "plan/done/x.md");
    assert_eq!(multi_md, "<u>plan/</u>{ => done}<u>/x.md</u>");

    // Root file rename has no common directory prefix and no
    // strikeout/underline
    let root_styled = format_rename_path_styled("old.rs", "new.rs", "\x1b[39m");
    assert_eq!(root_styled, "old.rs -> new.rs");
    assert!(!root_styled.contains("\x1b[9m"));
    assert!(!root_styled.contains("\x1b[4m"));

    let root_md = format_rename_path_markdown("old.rs", "new.rs");
    assert_eq!(root_md, "old.rs -> new.rs");
    assert!(!root_md.contains("~~"));
    assert!(!root_md.contains("<u>"));
}

#[test]
fn test_common_directory_prefix_and_display() {
    let file1 = OutputFile {
        path: PathBuf::from("crates/diffuse-core/src/algo.rs"),
        old_path: Some(PathBuf::from("crates/diffuse-core/src/algo/mod.rs")),
        old_mode: None,
        new_mode: None,
        status: FileStatus::Renamed,
        new_line_count: 0,
        old_line_count: 0,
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
        load_state: crate::wire::FileLoadState::Loaded,
    };
    let file2 = OutputFile {
        path: PathBuf::from("crates/diffuse-core/src/apply.rs"),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: FileStatus::Modified,
        new_line_count: 0,
        old_line_count: 0,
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
        load_state: crate::wire::FileLoadState::Loaded,
    };

    let output = PipelineOutput {
        files: vec![file1.clone(), file2.clone()],
        branch: String::new(),
        untracked_skipped: vec![],
    };

    let prefix = output.common_directory_prefix();
    assert_eq!(
        prefix.as_deref(),
        Some(Path::new("crates/diffuse-core/src"))
    );
    assert_eq!(
        prefix.as_deref().map(crate::wire::format_directory_prefix),
        Some("crates/diffuse-core/src/".to_string())
    );

    assert_eq!(
        file1.display_path_with_prefix(prefix.as_deref()),
        "algo/mod.rs -> algo.rs"
    );
    assert_eq!(
        file2.display_path_with_prefix(prefix.as_deref()),
        "apply.rs"
    );

    // If change edits files in the root, common prefix is None and paths are
    // not abbreviated
    let root_file = OutputFile {
        path: PathBuf::from("Cargo.toml"),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: FileStatus::Modified,
        new_line_count: 0,
        old_line_count: 0,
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
        load_state: crate::wire::FileLoadState::Loaded,
    };
    let root_output = PipelineOutput {
        files: vec![file1.clone(), root_file.clone()],
        branch: String::new(),
        untracked_skipped: vec![],
    };
    assert_eq!(root_output.common_directory_prefix(), None);
    assert_eq!(
        file1.display_path_with_prefix(root_output.common_directory_prefix().as_deref()),
        "crates/diffuse-core/src/{algo/mod.rs => algo.rs}"
    );
    assert_eq!(
        root_file.display_path_with_prefix(root_output.common_directory_prefix().as_deref()),
        "Cargo.toml"
    );

    // Single file has no common prefix across files
    let single_output = PipelineOutput {
        files: vec![file1.clone()],
        branch: String::new(),
        untracked_skipped: vec![],
    };
    assert_eq!(single_output.common_directory_prefix(), None);
    assert_eq!(
        file1.display_path(),
        "crates/diffuse-core/src/{algo/mod.rs => algo.rs}"
    );

    // Edge cases: partial directory name overlap, file-vs-dir name clash,
    // leading slash, and rename spanning distinct roots.
    let make_file = |path: &str, old_path: Option<&str>| OutputFile {
        path: PathBuf::from(path),
        old_path: old_path.map(PathBuf::from),
        ..file1.clone()
    };
    let partial_dir = PipelineOutput {
        files: vec![make_file("a/bc/x.rs", None), make_file("a/bd/y.rs", None)],
        branch: String::new(),
        untracked_skipped: vec![],
    };
    assert_eq!(
        partial_dir.common_directory_prefix(),
        Some(PathBuf::from("a"))
    );

    let file_vs_dir = PipelineOutput {
        files: vec![make_file("a/b/c.rs", None), make_file("a/b", None)],
        branch: String::new(),
        untracked_skipped: vec![],
    };
    assert_eq!(
        file_vs_dir.common_directory_prefix(),
        Some(PathBuf::from("a"))
    );

    let leading_slash = PipelineOutput {
        files: vec![make_file("/a/b.rs", None), make_file("/c/d.rs", None)],
        branch: String::new(),
        untracked_skipped: vec![],
    };
    assert_eq!(
        leading_slash.common_directory_prefix(),
        Some(PathBuf::from("/"))
    );
    assert_eq!(crate::wire::format_directory_prefix(Path::new("/")), "/");

    let disjoint_rename = PipelineOutput {
        files: vec![
            make_file("src/a.rs", Some("old/a.rs")),
            make_file("src/b.rs", None),
        ],
        branch: String::new(),
        untracked_skipped: vec![],
    };
    assert_eq!(disjoint_rename.common_directory_prefix(), None);
}

#[test]
fn test_display_status_mode_change_and_renames() {
    let mut file = OutputFile {
        path: PathBuf::from("script.sh"),
        old_path: None,
        old_mode: Some("100644".to_string()),
        new_mode: Some("100755".to_string()),
        status: FileStatus::ModeChanged,
        new_line_count: 5,
        old_line_count: 5,
        new_content: vec![],
        old_content: vec![],
        hunks: vec![],
        raw_hunks: vec![],
        counts: Default::default(),
        fences: vec![],
        notes: vec![],
        content_runs: vec![],
        is_binary: false,
        old_bytes: Some(1024),
        new_bytes: Some(1024),
        raw_source: None,
        load_state: crate::wire::FileLoadState::Loaded,
    };
    assert_eq!(file.display_status(), "mode 100644 ➞ 100755, 1kB");

    // Renamed + mode change
    file.old_path = Some(PathBuf::from("old_script.sh"));
    file.status = FileStatus::Renamed;
    assert_eq!(file.display_status(), "renamed, mode 100644 ➞ 100755, 1kB");

    // Renamed only
    file.old_mode = None;
    file.new_mode = None;
    assert_eq!(file.display_status(), "renamed, 1kB");

    // Standard modified file
    file.old_path = None;
    file.status = FileStatus::Modified;
    assert_eq!(file.display_status(), "1kB");

    // Size changes between old and new: post-image base + delta
    file.old_bytes = Some(1024);
    file.new_bytes = Some(2048);
    assert_eq!(file.display_status(), "2kB +1kB");

    // Negative delta (shrinkage)
    file.old_bytes = Some(2048);
    file.new_bytes = Some(1024);
    assert_eq!(file.display_status(), "1kB −1kB");

    // Small delta on large file
    file.old_bytes = Some(15110);
    file.new_bytes = Some(15115);
    assert_eq!(file.display_status(), "15kB +5B");

    // Added file with sign
    file.status = FileStatus::Added;
    file.old_bytes = None;
    file.new_bytes = Some(1024);
    assert_eq!(file.display_status(), "added, +1kB");

    // Untracked file with sign
    file.status = FileStatus::Untracked;
    assert_eq!(file.display_status(), "untracked, +1kB");

    // Deleted file with sign
    file.status = FileStatus::Deleted;
    file.old_bytes = Some(1024);
    file.new_bytes = None;
    assert_eq!(file.display_status(), "deleted, −1kB");

    // When both old_bytes and new_bytes are None, size is omitted completely
    file.old_bytes = None;
    file.new_bytes = None;

    file.status = FileStatus::Added;
    assert_eq!(file.display_size(), "");
    assert_eq!(file.display_status(), "added");

    file.status = FileStatus::Deleted;
    assert_eq!(file.display_size(), "");
    assert_eq!(file.display_status(), "deleted");

    file.status = FileStatus::Untracked;
    assert_eq!(file.display_size(), "");
    assert_eq!(file.display_status(), "untracked");

    file.status = FileStatus::Modified;
    assert_eq!(file.display_size(), "");
    assert_eq!(file.display_status(), "modified");

    file.is_binary = true;
    assert_eq!(file.display_size(), "");
    assert_eq!(file.display_status(), "binary");
}

#[test]
fn test_display_status_unmodified() {
    let mut file = OutputFile {
        status: FileStatus::Unmodified,
        ..Default::default()
    };
    assert_eq!(file.display_status(), "unmodified");

    file.new_bytes = Some(1024);
    file.old_bytes = Some(1024);
    assert_eq!(file.display_status(), "1kB");

    let stub = OutputFile::collapsed_stub(
        &crate::parse::DiffFile {
            path: "src/untouched.rs".into(),
            status: crate::parse::FileStatus::Unmodified,
            old_path: None,
            old_mode: None,
            new_mode: None,
            is_binary: false,
            has_file_headers: false,
            old_bytes: None,
            new_bytes: None,
            new_line_count: 0,
            old_line_count: 0,
            new_content: Vec::new(),
            old_content: Vec::new(),
            hunks: Vec::new(),
            raw_hunks: Vec::new(),
            no_content: false,
        },
        FileCounts::default(),
        None,
    );
    assert_eq!(stub.status, "unmodified");
    assert_eq!(
        stub.reconstruct().status,
        crate::parse::FileStatus::Unmodified
    );
}

#[test]
fn test_format_byte_size() {
    use crate::wire::format_byte_size;

    // Exact units
    assert_eq!(format_byte_size(0), "0B");
    assert_eq!(format_byte_size(1024), "1kB");
    assert_eq!(format_byte_size(1024 * 1024), "1MB");

    // Small values
    assert_eq!(format_byte_size(511), "511B");
    assert_eq!(format_byte_size(512), "0.5kB");
    assert_eq!(format_byte_size(512 * 1024), "0.5MB");

    // Decimals
    assert_eq!(format_byte_size(1536), "1.5kB");
    assert_eq!(format_byte_size(2427), "2.4kB");
    assert_eq!(format_byte_size(5120), "5kB");
    assert_eq!(format_byte_size(10240), "10kB");
    assert_eq!(format_byte_size(138883072), "132MB");

    // At and above 5.0 the value rounds to an integer, never truncates:
    // 14849 bytes is 14.5009kB, which rounds up, not down to 14kB.
    assert_eq!(format_byte_size(14849), "15kB");
    assert_eq!(format_byte_size(15360), "15kB");

    // Large units
    assert_eq!(format_byte_size(1024 * 1024 * 1024), "1GB");
    assert_eq!(format_byte_size(1024usize.pow(4)), "1TB");
    assert_eq!(format_byte_size(1024usize.pow(5)), "1PB");
}

#[test]
fn test_output_file_release_rendered_memory() {
    let mut file = sample_output_file();
    file.counts.adds = 5;
    file.counts.dels = 2;
    let sample_row = OutputRow {
        kind: RowKind::Add,
        mov_side: None,
        new_line: Some(1),
        old_line: None,
        runs: vec![OutputRun {
            kind: RunKind::Add,
            color: TokenColor::Default,
            sgr: None,
            text: "line".into(),
        }],
        wholesale: false,
        group: None,
    };
    file.new_content = vec!["line".to_string()];
    file.hunks = vec![OutputHunk {
        old_start: 1,
        old_count: 0,
        new_start: 1,
        new_count: 1,
        rows: vec![sample_row],
    }];

    assert!(file.is_loaded());
    assert!(!file.hunks.is_empty());
    assert!(!file.new_content.is_empty());

    file.release_rendered_memory();

    assert!(!file.is_loaded());
    assert!(file.hunks.is_empty());
    assert!(file.raw_hunks.is_empty());
    assert!(file.new_content.is_empty());
    assert!(file.old_content.is_empty());
    assert!(file.content_runs.is_empty());
    assert!(file.fences.is_empty());

    // Necessary metadata preserved
    assert_eq!(file.counts.adds, 5);
    assert_eq!(file.counts.dels, 2);
    assert_eq!(file.path, Path::new("src/sample.rs"));
    assert_eq!(file.status, "modified");
}

#[test]
fn test_pipeline_output_total_counts() {
    let mut file1 = sample_output_file();
    file1.counts = crate::counts::FileCounts {
        adds: 10,
        dels: 3,
        mods: 2,
        movs: 1,
        notes: 0,
        ..Default::default()
    };

    let mut file2 = sample_output_file();
    file2.counts = crate::counts::FileCounts {
        adds: 5,
        dels: 4,
        mods: 4,
        movs: 1,
        notes: 0,
        ..Default::default()
    };

    let output = PipelineOutput {
        files: vec![file1, file2],
        branch: "main".to_string(),
        untracked_skipped: vec![],
    };

    let totals = output.total_counts();
    assert_eq!(totals.adds, 15);
    assert_eq!(totals.dels, 7);
    assert_eq!(totals.mods, 6);
    assert_eq!(totals.movs, 2);
}

#[test]
fn test_output_hunk_counts() {
    use crate::wire::MovSide;
    let mk = |kind: RowKind, mov_side: Option<MovSide>| OutputRow {
        kind,
        mov_side,
        new_line: None,
        old_line: None,
        runs: vec![],
        wholesale: false,
        group: None,
    };
    let hunk = OutputHunk {
        old_start: 1,
        old_count: 4,
        new_start: 1,
        new_count: 4,
        rows: vec![
            mk(RowKind::Del, None),
            mk(RowKind::Add, None),
            mk(RowKind::Mod, None),
            mk(RowKind::Mov, Some(MovSide::Tgt)),
            mk(RowKind::Mov, Some(MovSide::Src)),
            mk(RowKind::Ctx, None),
            mk(RowKind::Sep, None),
        ],
    };
    let counts = hunk.counts();
    assert_eq!(counts.dels, 1);
    assert_eq!(counts.adds, 1);
    assert_eq!(counts.mods, 1);
    assert_eq!(counts.movs, 1);
    assert_eq!(counts.notes, 0);
}

#[test]
fn test_row_group_wire_serialization() {
    // OutputRow with a grouped peer addition
    let row_peer_add = OutputRow {
        kind: RowKind::Add,
        mov_side: None,
        new_line: Some(142),
        old_line: None,
        runs: vec![OutputRun {
            kind: RunKind::Add,
            color: TokenColor::Default,
            sgr: None,
            text: "add text".into(),
        }],
        wholesale: false,
        group: Some(PeerGroup {
            id: GroupId(7),
            slot: 2,
            slots: 3,
            n: 2,
            m: 3,
        }),
    };
    let json_peer_add = serde_json::to_string(&row_peer_add).unwrap();
    assert!(
        json_peer_add.contains(r#""g":{"id":7,"slot":2,"slots":3,"n":2,"m":3}"#),
        "serialized OutputRow must contain peer group info: {json_peer_add}"
    );
    let de_row_peer_add: OutputRow = serde_json::from_str(&json_peer_add).unwrap();
    assert_eq!(de_row_peer_add.group, row_peer_add.group);

    // OutputRow without group: group field is omitted from JSON
    let row_none = OutputRow {
        kind: RowKind::Add,
        mov_side: None,
        new_line: Some(1),
        old_line: None,
        runs: vec![OutputRun {
            kind: RunKind::Add,
            color: TokenColor::Default,
            sgr: None,
            text: "add text".into(),
        }],
        wholesale: false,
        group: None,
    };
    let json_none = serde_json::to_string(&row_none).unwrap();
    assert!(
        !json_none.contains("\"g\""),
        "OutputRow with None group must omit g key entirely: {json_none}"
    );
    let de_row_none: OutputRow = serde_json::from_str(&json_none).unwrap();
    assert_eq!(de_row_none.group, None);

    // OutputRow with Peer group
    let peer_group = PeerGroup {
        id: GroupId(42),
        slot: 1,
        slots: 3,
        n: 2,
        m: 3,
    };
    let peer_json = serde_json::to_string(&peer_group).unwrap();
    assert_eq!(peer_json, r#"{"id":42,"slot":1,"slots":3,"n":2,"m":3}"#);
    let de_peer: PeerGroup = serde_json::from_str(&peer_json).unwrap();
    assert_eq!(de_peer, peer_group);

    let row_peer = OutputRow {
        kind: RowKind::Mod,
        mov_side: None,
        new_line: Some(289),
        old_line: Some(294),
        runs: vec![OutputRun {
            kind: RunKind::Ctx,
            color: TokenColor::Default,
            sgr: None,
            text: "fn foo()".into(),
        }],
        wholesale: false,
        group: Some(peer_group),
    };
    let json_peer = serde_json::to_string(&row_peer).unwrap();
    assert!(
        json_peer.contains(r#""g":{"id":42,"slot":1,"slots":3,"n":2,"m":3}"#),
        "serialized OutputRow must contain peer group info: {json_peer}"
    );
    let de_row_peer: OutputRow = serde_json::from_str(&json_peer).unwrap();
    assert_eq!(de_row_peer.group, Some(peer_group));

    // A moved row carries its peer group through the wire too, and keeps it
    // when the row is reconstructed back into a parse row.
    let row_peer_mov = OutputRow {
        kind: RowKind::Mov,
        mov_side: Some(crate::wire::MovSide::Tgt),
        new_line: Some(58),
        old_line: None,
        runs: vec![OutputRun {
            kind: RunKind::MovedTgt,
            color: TokenColor::Default,
            sgr: None,
            text: "moved".into(),
        }],
        wholesale: false,
        group: Some(peer_group),
    };
    let json_peer_mov = serde_json::to_string(&row_peer_mov).unwrap();
    assert!(
        json_peer_mov.contains(r#""g":{"id":42,"slot":1,"slots":3,"n":2,"m":3}"#),
        "serialized move row must contain peer group info: {json_peer_mov}"
    );
    let de_row_peer_mov: OutputRow = serde_json::from_str(&json_peer_mov).unwrap();
    assert_eq!(de_row_peer_mov.group, Some(peer_group));
    let reconstructed = crate::parse::Row::from(&de_row_peer_mov);
    assert_eq!(reconstructed.group(), Some(peer_group));

    // A context row can be a formation anchor, so its group travels the wire
    // and survives reconstruction too.
    let row_peer_ctx = OutputRow {
        kind: RowKind::Ctx,
        mov_side: None,
        new_line: Some(31),
        old_line: Some(11),
        runs: vec![OutputRun {
            kind: RunKind::Ctx,
            color: TokenColor::Default,
            sgr: None,
            text: "    }".into(),
        }],
        wholesale: false,
        group: Some(peer_group),
    };
    let json_peer_ctx = serde_json::to_string(&row_peer_ctx).unwrap();
    assert!(
        json_peer_ctx.contains(r#""g":{"id":42,"slot":1,"slots":3,"n":2,"m":3}"#),
        "serialized context row must contain peer group info: {json_peer_ctx}"
    );
    let de_row_peer_ctx: OutputRow = serde_json::from_str(&json_peer_ctx).unwrap();
    assert_eq!(de_row_peer_ctx.group, Some(peer_group));
    let reconstructed_ctx = crate::parse::Row::from(&de_row_peer_ctx);
    assert_eq!(reconstructed_ctx.kind(), RowKind::Ctx);
    assert_eq!(reconstructed_ctx.group(), Some(peer_group));
}

#[test]
fn test_compact_wire_run_and_row_serialization() {
    use crate::wire::run::{BatchedRuns, BatchedRunsRef};

    // 1. 1-element array for unstyled run (legacy bare string still
    //    deserializes)
    let run_ctx = vec![OutputRun {
        kind: RunKind::Ctx,
        color: TokenColor::Default,
        sgr: None,
        text: "hello world".into(),
    }];
    let json_ctx = serde_json::to_string(&BatchedRunsRef(&run_ctx)).unwrap();
    assert_eq!(json_ctx, r#"[[" ",["hello world"]]]"#);
    let de_ctx: BatchedRuns = serde_json::from_str(&json_ctx).unwrap();
    assert_eq!(de_ctx.0, run_ctx);
    let de_legacy_ctx: BatchedRuns = serde_json::from_str(r#"[[" ","hello world"]]"#).unwrap();
    assert_eq!(de_legacy_ctx.0, run_ctx);

    // 2. 2-element array for run with color
    let run_add = vec![OutputRun {
        kind: RunKind::Add,
        color: TokenColor::Keyword,
        sgr: None,
        text: "fn".into(),
    }];
    let json_add = serde_json::to_string(&BatchedRunsRef(&run_add)).unwrap();
    assert_eq!(json_add, r#"[["+",["fn","kw"]]]"#);
    let de_add: BatchedRuns = serde_json::from_str(&json_add).unwrap();
    assert_eq!(de_add.0, run_add);

    // 3. 3-element array for run with color and SGR
    let run_del = vec![OutputRun {
        kind: RunKind::Del,
        color: TokenColor::Italic,
        sgr: Some(14),
        text: "header".into(),
    }];
    let json_del = serde_json::to_string(&BatchedRunsRef(&run_del)).unwrap();
    assert_eq!(json_del, r#"[["-",["header","ita",14]]]"#);
    let de_del: BatchedRuns = serde_json::from_str(&json_del).unwrap();
    assert_eq!(de_del.0, run_del);

    // 4. Run with SGR but default color serializes color position as null
    let run_sgr_no_color = vec![OutputRun {
        kind: RunKind::Add,
        color: TokenColor::Default,
        sgr: Some(4),
        text: "link".into(),
    }];
    let json_sgr = serde_json::to_string(&BatchedRunsRef(&run_sgr_no_color)).unwrap();
    assert_eq!(json_sgr, r#"[["+",["link",null,4]]]"#);
    let de_sgr: BatchedRuns = serde_json::from_str(&json_sgr).unwrap();
    assert_eq!(de_sgr.0, run_sgr_no_color);

    // 5. null normalizes to TokenColor::Default on deserialize
    let de_null: BatchedRuns = serde_json::from_str(r#"[[" ",["foo",null]]]"#).unwrap();
    assert_eq!(de_null.0.len(), 1);
    assert_eq!(de_null.0[0].color, TokenColor::Default);
    assert_eq!(de_null.0[0].sgr, None);

    // 6. OutputRow serialization has no text, del_text, spans fields
    let row = OutputRow {
        kind: RowKind::Mod,
        mov_side: None,
        old_line: Some(10),
        new_line: Some(12),
        runs: vec![
            OutputRun {
                kind: RunKind::Del,
                color: TokenColor::Default,
                sgr: None,
                text: "old_call();".into(),
            },
            OutputRun {
                kind: RunKind::Add,
                color: TokenColor::Keyword,
                sgr: None,
                text: "new_call();".into(),
            },
        ],
        wholesale: false,
        group: None,
    };
    let row_json = serde_json::to_string(&row).unwrap();
    assert_eq!(
        row_json,
        r#"{"t":"row","k":"mod","ol":10,"nl":12,"r":[["-",["old_call();"]],["+",["new_call();","kw"]]]}"#
    );

    // Dynamic reconstruction (and legacy bare-string batch compatibility)
    let de_row: OutputRow = serde_json::from_str(&row_json).unwrap();
    assert_eq!(de_row.old_text(), "old_call();");
    assert_eq!(de_row.new_text(), "new_call();");
    assert_eq!(de_row.text(), "new_call();");
    let de_legacy_row: OutputRow = serde_json::from_str(
        r#"{"t":"row","k":"mod","ol":10,"nl":12,"r":[["-","old_call();"],["+",["new_call();","kw"]]]}"#,
    )
    .unwrap();
    assert_eq!(de_legacy_row, de_row);

    // Blank row omits "r"
    let blank_row = OutputRow {
        kind: RowKind::Ctx,
        mov_side: None,
        old_line: Some(10),
        new_line: Some(10),
        runs: vec![],
        wholesale: false,
        group: None,
    };
    let blank_json = serde_json::to_string(&blank_row).unwrap();
    assert_eq!(blank_json, r#"{"t":"row","k":"ctx","ol":10,"nl":10}"#);
    let de_blank: OutputRow = serde_json::from_str(&blank_json).unwrap();
    assert_eq!(de_blank.runs.len(), 0);
    assert_eq!(de_blank.text(), "");

    // Multi-batch row with whitespace absorption and coalescing
    let multi_run_row = OutputRow {
        kind: RowKind::Mod,
        mov_side: None,
        old_line: Some(10),
        new_line: Some(10),
        runs: vec![
            OutputRun {
                kind: RunKind::Ctx,
                color: TokenColor::Default,
                sgr: None,
                text: "    ".into(),
            },
            OutputRun {
                kind: RunKind::Ctx,
                color: TokenColor::Keyword,
                sgr: None,
                text: "let".into(),
            },
            OutputRun {
                kind: RunKind::Ctx,
                color: TokenColor::Default,
                sgr: None,
                text: " ".into(),
            },
            OutputRun {
                kind: RunKind::Del,
                color: TokenColor::Default,
                sgr: None,
                text: "x".into(),
            },
            OutputRun {
                kind: RunKind::Add,
                color: TokenColor::Default,
                sgr: None,
                text: "y".into(),
            },
            OutputRun {
                kind: RunKind::Ctx,
                color: TokenColor::Default,
                sgr: None,
                text: " ".into(),
            },
            OutputRun {
                kind: RunKind::Ctx,
                color: TokenColor::Operator,
                sgr: None,
                text: "=".into(),
            },
            OutputRun {
                kind: RunKind::Ctx,
                color: TokenColor::Default,
                sgr: None,
                text: " ".into(),
            },
            OutputRun {
                kind: RunKind::Ctx,
                color: TokenColor::Number,
                sgr: None,
                text: "17".into(),
            },
            OutputRun {
                kind: RunKind::Ctx,
                color: TokenColor::Operator,
                sgr: None,
                text: ";".into(),
            },
        ],
        wholesale: false,
        group: None,
    };
    let multi_json = serde_json::to_string(&multi_run_row).unwrap();
    assert_eq!(
        multi_json,
        r#"{"t":"row","k":"mod","ol":10,"nl":10,"r":[[" ",["    "],["let ","kw"]],["-",["x"]],["+",["y"]],[" ",[" = ","op"],["17","num"],[";","op"]]]}"#
    );
    let de_multi: OutputRow = serde_json::from_str(&multi_json).unwrap();
    assert_eq!(de_multi.old_text(), "    let x = 17;");
    assert_eq!(de_multi.new_text(), "    let y = 17;");

    // WireRecord::Line serializes identically to OutputRow (as a tuple)
    let line_rec = WireRecord::Line(row);
    let line_json = serde_json::to_string(&line_rec).unwrap();
    assert_eq!(line_json, row_json);
    let de_line: WireRecord = serde_json::from_str(&line_json).unwrap();
    assert_eq!(de_line, line_rec);
}

#[test]
fn test_batched_runs_streaming_edge_cases_and_canonicalize() {
    use crate::wire::run::{
        BatchedRuns, BatchedRunsRef, canonicalize_runs, canonicalize_runs_owned,
        compress_and_batch_runs,
    };

    // 1. Interleaved empty run between same-kind runs must not split the batch.
    let interleaved = vec![
        OutputRun::new(RunKind::Ctx, "a"),
        OutputRun::new(RunKind::Add, ""),
        OutputRun::new(RunKind::Ctx, "b"),
    ];
    assert_eq!(
        serde_json::to_string(&BatchedRunsRef(&interleaved)).unwrap(),
        r#"[[" ",["ab"]]]"#
    );
    assert_eq!(compress_and_batch_runs(&interleaved).len(), 1);
    assert_eq!(canonicalize_runs(&interleaved).len(), 1);
    assert_eq!(
        canonicalize_runs_owned(interleaved.clone()),
        canonicalize_runs(&interleaved)
    );

    // 2. Trailing Unicode whitespace absorption (Rule 2) and non-first-batch
    // leading whitespace absorption (Rule 3) vs first-batch indentation kept.
    let ws_cases = vec![
        OutputRun::new(RunKind::Ctx, "  "),
        OutputRun {
            kind: RunKind::Ctx,
            color: TokenColor::Operator,
            sgr: None,
            text: "=".into(),
        },
        OutputRun::new(RunKind::Ctx, "\u{00a0}"),
        OutputRun::new(RunKind::Del, "x"),
        OutputRun::new(RunKind::Add, "\u{00a0}"),
        OutputRun {
            kind: RunKind::Add,
            color: TokenColor::Operator,
            sgr: None,
            text: "+".into(),
        },
        OutputRun::new(RunKind::MovedSrc, "m1"),
        OutputRun::new(RunKind::MovedTgt, "m2"),
    ];
    let serialized = serde_json::to_string(&BatchedRunsRef(&ws_cases)).unwrap();
    let expected =
        r#"[[" ",["  "],["=\u{00a0}","op"]],["-",["x"]],["+",["\u{00a0}+","op"]],["<",["m1"]],[">",["m2"]]]"#
            .replace(r"\u{00a0}", "\u{00a0}");
    assert_eq!(serialized, expected);
    let roundtrip: BatchedRuns = serde_json::from_str(&serialized).unwrap();
    assert_eq!(roundtrip.0, canonicalize_runs(&ws_cases));
    assert_eq!(
        canonicalize_runs_owned(ws_cases.clone()),
        canonicalize_runs(&ws_cases)
    );

    // 3. More than 16 distinct runs in one batch spills SmallVec cleanly.
    let colors = [TokenColor::Keyword, TokenColor::Operator];
    let many: Vec<OutputRun> = (0..20)
        .map(|i| OutputRun {
            kind: RunKind::Ctx,
            color: colors[i % 2],
            sgr: None,
            text: format!("t{i}").into(),
        })
        .collect();
    let many_json = serde_json::to_string(&BatchedRunsRef(&many)).unwrap();
    let many_rt: BatchedRuns = serde_json::from_str(&many_json).unwrap();
    assert_eq!(many_rt.0.len(), 20);
    assert_eq!(many_rt.0, canonicalize_runs(&many));
    assert_eq!(
        canonicalize_runs_owned(many.clone()),
        canonicalize_runs(&many)
    );
}

#[test]
fn test_emit_file_jsonl_borrowed_matches_owned_wire_records() {
    use crate::wire::jsonl::{FileFooter, FileHeader, HunkHeader};

    let file = OutputFile {
        path: PathBuf::from("src/new.rs"),
        old_path: Some(PathBuf::from("src/old.rs")),
        old_mode: Some("100644".to_string()),
        new_mode: Some("100755".to_string()),
        status: FileStatus::Renamed,
        is_binary: true,
        old_bytes: Some(12),
        new_bytes: Some(34),
        new_line_count: 5,
        old_line_count: 4,
        new_content: vec![],
        old_content: vec![],
        hunks: vec![OutputHunk {
            old_start: 1,
            old_count: 1,
            new_start: 1,
            new_count: 1,
            rows: vec![OutputRow {
                kind: RowKind::Ctx,
                mov_side: None,
                old_line: Some(1),
                new_line: Some(1),
                runs: vec![OutputRun::new(RunKind::Ctx, "hello")],
                wholesale: false,
                group: None,
            }],
        }],
        raw_hunks: vec![],
        counts: FileCounts {
            adds: 1,
            dels: 2,
            mods: 3,
            movs: 0,
            ..FileCounts::default()
        },
        fences: vec![],
        notes: vec![],
        content_runs: vec![],
        raw_source: None,
        load_state: crate::wire::FileLoadState::Loaded,
    };

    let mut emitted = Vec::new();
    emit_file_jsonl(&file, &mut emitted).expect("emit_file_jsonl");
    let emitted_str = String::from_utf8(emitted).unwrap();

    let mut expected = Vec::new();
    let header = WireRecord::FileHeader(FileHeader {
        path: file.path.clone(),
        old_path: file.old_path.clone(),
        old_mode: file.old_mode.clone(),
        new_mode: file.new_mode.clone(),
        status: file.status,
        is_binary: file.is_binary,
        old_bytes: file.old_bytes,
        new_bytes: file.new_bytes,
        new_line_count: file.new_line_count,
        old_line_count: file.old_line_count,
        hunk_count: file.hunks.len(),
    });
    serde_json::to_writer(&mut expected, &header).unwrap();
    expected.push(b'\n');
    let hh = WireRecord::HunkHeader(HunkHeader {
        old_start: 1,
        old_count: 1,
        new_start: 1,
        new_count: 1,
        row_count: 1,
        section: String::new(),
    });
    serde_json::to_writer(&mut expected, &hh).unwrap();
    expected.push(b'\n');
    let line = WireRecord::Line(file.hunks[0].rows[0].clone());
    serde_json::to_writer(&mut expected, &line).unwrap();
    expected.push(b'\n');
    let footer = WireRecord::FileFooter(FileFooter {
        path: file.path.clone(),
        counts: file.counts,
        fences: file.fences.clone(),
        notes: file.notes.clone(),
    });
    serde_json::to_writer(&mut expected, &footer).unwrap();
    expected.push(b'\n');

    assert_eq!(emitted_str, String::from_utf8(expected).unwrap());
}

#[cfg(unix)]
#[test]
fn test_non_utf8_paths_wire_jsonl_common_prefix_and_notes_save() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt, path::PathBuf};

    let dir = PathBuf::from(OsStr::from_bytes(b"dir_\xff"));
    let p_a = PathBuf::from(OsStr::from_bytes(b"dir_\xff/a_\xfe.rs"));
    let p_b = PathBuf::from(OsStr::from_bytes(b"dir_\xff/b_\xfd.rs"));

    let mut f1 = sample_output_file();
    f1.path = p_a.clone();
    f1.old_path = Some(PathBuf::from(OsStr::from_bytes(b"dir_\xff/old_\xfe.rs")));
    let mut f2 = sample_output_file();
    f2.path = p_b.clone();

    let output = PipelineOutput {
        files: vec![f1.clone(), f2],
        branch: "main".to_string(),
        untracked_skipped: vec![p_b.clone()],
    };
    assert_eq!(output.common_directory_prefix(), Some(dir.clone()));
    assert_eq!(
        f1.display_path_with_prefix(Some(&dir)),
        "old_\u{FFFD}.rs -> a_\u{FFFD}.rs"
    );

    // JSON and JSONL serialization degrade non-UTF-8 paths lossily instead of
    // failing.
    let json = serde_json::to_string(&output).expect("serialize OutputFile with non-UTF-8 path");
    assert!(json.contains("a_\u{FFFD}.rs"));
    let mut jsonl = Vec::new();
    emit_file_jsonl(&f1, &mut jsonl).expect("emit JSONL with non-UTF-8 path");
    let jsonl_str = String::from_utf8(jsonl).expect("valid UTF-8 JSONL");
    assert!(jsonl_str.contains("a_\u{FFFD}.rs"));

    // NotesDB with a non-UTF-8 PathBuf key saves cleanly.
    let tmp = tempfile::tempdir().expect("tempdir");
    let notes_path = tmp.path().join("notes.json");
    let mut db = crate::notes::NotesDB::new();
    crate::notes::add_note(
        &mut db,
        "",
        crate::notes::ReviewNote {
            id: "n1".to_string(),
            file: p_a.clone(),
            location: crate::notes::NoteLocation::File,
            text: "non-utf8 path note".to_string(),
            ..Default::default()
        },
    );
    crate::notes::save_notes(
        &notes_path,
        &db,
        crate::notes::NotesStorageFormat::NoRepoKey,
        None,
    )
    .expect("save notes DB with non-UTF-8 file key");
    let raw = std::fs::read_to_string(&notes_path).expect("read saved notes");
    assert!(raw.contains("a_\u{FFFD}.rs"));
}

#[test]
fn test_macos_nfd_spaces_colons_and_unix_backslash_wire_paths() {
    use crate::wire::{format_directory_prefix, format_rename_path};

    // macOS APFS NFD decomposed directory and filenames with spaces/colons.
    let mut f1 = sample_output_file();
    f1.path = PathBuf::from("my dir/caf\u{0065}\u{0301}/a:1.rs");
    f1.old_path = Some(PathBuf::from("my dir/caf\u{0065}\u{0301}/old:1.rs"));
    let mut f2 = sample_output_file();
    f2.path = PathBuf::from("my dir/caf\u{0065}\u{0301}/b.rs");

    let output = PipelineOutput {
        files: vec![f1.clone(), f2],
        branch: "main".to_string(),
        untracked_skipped: vec![],
    };
    let expected_prefix = PathBuf::from("my dir/caf\u{0065}\u{0301}");
    assert_eq!(
        output.common_directory_prefix(),
        Some(expected_prefix.clone())
    );
    assert_eq!(
        format_directory_prefix(&expected_prefix),
        "my dir/caf\u{0065}\u{0301}/"
    );
    assert_eq!(
        f1.display_path_with_prefix(Some(&expected_prefix)),
        "old:1.rs -> a:1.rs"
    );
    assert_eq!(
        format_rename_path(
            "my dir/caf\u{0065}\u{0301}/old:1.rs",
            "my dir/caf\u{0065}\u{0301}/a:1.rs"
        ),
        "my dir/caf\u{0065}\u{0301}/{old:1.rs => a:1.rs}"
    );

    // JSON/JSONL round-trip preserves NFD bytes verbatim.
    let mut jsonl = Vec::new();
    emit_file_jsonl(&f1, &mut jsonl).expect("emit JSONL with NFD path");
    let jsonl_str = String::from_utf8(jsonl).expect("valid UTF-8");
    assert!(jsonl_str.contains("my dir/caf\u{0065}\u{0301}/a:1.rs"));

    // On Unix/macOS, literal backslashes in filenames do NOT split into a
    // synthetic directory prefix.
    #[cfg(unix)]
    {
        let mut b1 = sample_output_file();
        b1.path = PathBuf::from(r"dir\a.rs");
        let mut b2 = sample_output_file();
        b2.path = PathBuf::from(r"dir\b.rs");
        let backslash_out = PipelineOutput {
            files: vec![b1, b2],
            branch: String::new(),
            untracked_skipped: vec![],
        };
        assert_eq!(backslash_out.common_directory_prefix(), None);
        assert_eq!(
            format_rename_path(r"dir\a.rs", r"dir\b.rs"),
            r"dir\a.rs -> dir\b.rs"
        );
    }
}

#[cfg(windows)]
#[test]
fn test_windows_backslash_drive_prefix_and_lone_surrogate_wire_paths() {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};

    use crate::wire::{format_directory_prefix, format_rename_path};

    // Windows absolute paths with backslashes share a component prefix and
    // format cleanly with `/` separators.
    let mut f1 = sample_output_file();
    f1.path = PathBuf::from(r"C:\repo\src\a.rs");
    f1.old_path = Some(PathBuf::from(r"C:\repo\src\old.rs"));
    let mut f2 = sample_output_file();
    f2.path = PathBuf::from(r"C:\repo\src\b.rs");

    let output = PipelineOutput {
        files: vec![f1.clone(), f2],
        branch: "main".to_string(),
        untracked_skipped: vec![],
    };
    let expected_prefix = PathBuf::from(r"C:\repo\src");
    assert_eq!(
        output.common_directory_prefix(),
        Some(expected_prefix.clone())
    );
    assert_eq!(format_directory_prefix(&expected_prefix), "C:/repo/src/");
    assert_eq!(
        f1.display_path_with_prefix(Some(&expected_prefix)),
        "old.rs -> a.rs"
    );

    // Drive-relative Windows rename keeps `C:src/` without inserting an extra
    // slash right after `C:`.
    assert_eq!(
        format_rename_path(r"C:src\old.rs", r"C:src\new.rs"),
        "C:src/{old.rs => new.rs}"
    );
    assert_eq!(format_rename_path(r"C:a.rs", r"C:b.rs"), "C:{a.rs => b.rs}");

    // Lone UTF-16 surrogates degrade cleanly in JSON, JSONL, and NotesDB.
    let mut wide: Vec<u16> = r"dir_".encode_utf16().collect();
    wide.push(0xD800);
    wide.extend(r"\file.rs".encode_utf16());
    let sur_path = PathBuf::from(OsString::from_wide(&wide));

    let mut sf = sample_output_file();
    sf.path = sur_path.clone();
    let json = serde_json::to_string(&sf).expect("serialize Windows surrogate path");
    assert!(json.contains("dir_\u{FFFD}/file.rs"));

    let tmp = tempfile::tempdir().expect("tempdir");
    let notes_path = tmp.path().join("notes.json");
    let mut db = crate::notes::NotesDB::new();
    crate::notes::add_note(
        &mut db,
        "repo",
        "",
        crate::notes::ReviewNote {
            id: "n1".to_string(),
            file: sur_path,
            location: crate::notes::NoteLocation::File,
            text: "windows surrogate note".to_string(),
            ..Default::default()
        },
    );
    crate::notes::save_notes(&notes_path, &db).expect("save notes DB with surrogate file key");
    let raw = std::fs::read_to_string(&notes_path).expect("read saved notes");
    assert!(raw.contains("dir_\u{FFFD}/file.rs"));
}
