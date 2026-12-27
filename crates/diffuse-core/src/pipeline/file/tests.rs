//! Unit tests for single-file diff pipeline processing, sizing, and lazy
//! rendering.

use std::{fs, path::PathBuf, sync::Arc};

use super::*;
use crate::{
    parse::{AddLine, CtxLine, DelLine, FileStatus, Row, RowKind},
    pipeline::PipelineOptions,
};

#[test]
fn test_precompute_next_new_texts_matches_linear_forward_scan() {
    let rows = vec![
        Row::del(DelLine::new(1, "d1")),
        Row::del(DelLine::new(2, "d2")),
        Row::add(AddLine::new(1, "a1")),
        Row::del(DelLine::new(3, "d3")),
        Row::ctx(CtxLine::new(4, 2, "c1")),
        Row::add(AddLine::new(3, "a2")),
    ];

    let next_new = precompute_next_new_texts(&rows);
    assert_eq!(next_new.len(), rows.len());
    for i in 0..rows.len() {
        let expected = rows[i + 1..]
            .iter()
            .find(|nr| nr.new_line().is_some())
            .map(|nr| nr.text());
        assert_eq!(next_new[i], expected, "next_new mismatch at {i}");
    }

    // Pure-deletion hunk returns empty vector without allocating
    let pure_del = vec![
        Row::del(DelLine::new(1, "only del 1")),
        Row::del(DelLine::new(2, "only del 2")),
    ];
    assert!(precompute_next_new_texts(&pure_del).is_empty());
}

#[test]
fn test_binary_file_preserves_new_bytes_and_calculates_size() {
    let diff = r#"diff --git a/logo.png b/logo.png
index 0000000..abcdef1 100644
Binary files differ
"#;
    let mut f = crate::parse::parse_diff(diff)
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    f.new_bytes = Some(4096);
    f.old_bytes = Some(2048);
    let opts = PipelineOptions::default();
    let out = process_single_diff_file(f, None, None, None, &opts);
    assert!(out.is_binary);
    assert_eq!(out.new_bytes, Some(4096));
    assert_eq!(out.old_bytes, Some(2048));
    assert_eq!(out.new_byte_size(), Some(4096));
    assert_eq!(out.old_byte_size(), Some(2048));
    assert_eq!(out.display_size(), "4kB +2kB");
}

#[test]
fn test_binary_file_falls_back_to_fs_metadata_for_size() {
    let dir = tempfile::tempdir().unwrap();
    let file_path = dir.path().join("image.bin");
    fs::write(&file_path, vec![0u8; 8192]).unwrap();

    let diff = "diff --git a/image.bin b/image.bin\nBinary files differ\n";
    let f = crate::parse::parse_diff(diff)
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    let opts =
        PipelineOptions::default().with_repo_key(Some(dir.path().to_str().unwrap().to_string()));
    let out = process_single_diff_file(f, None, None, None, &opts);
    assert!(out.is_binary);
    assert_eq!(out.new_bytes, Some(8192));
    assert_eq!(out.new_byte_size(), Some(8192));
    assert_eq!(out.display_size(), "? ➞ 8kB");
}

#[test]
fn test_empty_file_size_determined_as_some_zero() {
    let diff = r#"diff --git a/.gitkeep b/.gitkeep
new file mode 100644
--- /dev/null
+++ b/.gitkeep
@@ -0,0 +0,0 @@
"#;
    let f = crate::parse::parse_diff(diff)
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    let opts = PipelineOptions::default();
    let out = process_single_diff_file(f, Some(""), None, None, &opts);
    assert_eq!(out.new_bytes, Some(0));
    assert_eq!(out.old_bytes, None);
    assert_eq!(out.new_byte_size(), Some(0));
    assert_eq!(out.old_byte_size(), None);
    assert_eq!(out.display_size(), "+0B");
}

#[test]
fn test_deleted_file_has_none_new_size_and_preserves_old_size() {
    let diff = r#"diff --git a/deleted.txt b/deleted.txt
deleted file mode 100644
--- a/deleted.txt
+++ /dev/null
@@ -1,1 +0,0 @@
-hello
"#;
    let f = crate::parse::parse_diff(diff)
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    let opts = PipelineOptions::default();
    let out = process_single_diff_file(f, None, Some("hello\n"), None, &opts);
    assert_eq!(out.new_bytes, None);
    assert_eq!(out.old_bytes, Some(6));
    assert_eq!(out.new_byte_size(), None);
    assert_eq!(out.old_byte_size(), Some(6));
    assert_eq!(out.display_size(), "−6B");
    assert_eq!(out.display_status(), "deleted, −6B");
}

#[test]
fn test_empty_file_modified_to_content_shows_zero_to_new_size() {
    let diff = r#"diff --git a/.gitkeep b/.gitkeep
--- a/.gitkeep
+++ b/.gitkeep
@@ -0,0 +1,1 @@
+keep
"#;
    let mut f = crate::parse::parse_diff(diff)
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    f.old_bytes = Some(0);
    f.new_bytes = Some(5);
    let opts = PipelineOptions::default();
    let out = process_single_diff_file(f, Some("keep\n"), Some(""), None, &opts);
    assert_eq!(out.old_bytes, Some(0));
    assert_eq!(out.new_bytes, Some(5));
    assert_eq!(out.display_size(), "5B +5B");
}

#[test]
fn test_unknown_size_does_not_show_zero_prefix() {
    let diff = r#"diff --git a/binary.dat b/binary.dat
Binary files differ
"#;
    let mut f = crate::parse::parse_diff(diff)
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    f.old_bytes = None; // could not be determined
    f.new_bytes = Some(1024);
    let opts = PipelineOptions::default();
    let out = process_single_diff_file(f, None, None, None, &opts);
    assert_eq!(out.old_bytes, None);
    assert_eq!(out.new_bytes, Some(1024));
    assert_eq!(out.display_size(), "? ➞ 1kB");
}

#[test]
fn test_modified_unknown_new_size_does_not_show_old_size() {
    let diff = r#"diff --git a/binary.dat b/binary.dat
Binary files differ
"#;
    let mut f = crate::parse::parse_diff(diff)
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    f.old_bytes = Some(1024);
    f.new_bytes = None; // could not be determined
    let opts = PipelineOptions::default();
    let out = process_single_diff_file(f, None, None, None, &opts);
    assert_eq!(out.old_bytes, Some(1024));
    assert_eq!(out.new_bytes, None);
    assert_eq!(out.display_size(), "1kB ➞ ?");
}

#[test]
fn test_modified_both_sizes_unknown() {
    let diff = r#"diff --git a/binary.dat b/binary.dat
Binary files differ
"#;
    let mut f = crate::parse::parse_diff(diff)
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    f.old_bytes = None;
    f.new_bytes = None;
    let opts = PipelineOptions::default();
    let out = process_single_diff_file(f, None, None, None, &opts);
    assert_eq!(out.old_bytes, None);
    assert_eq!(out.new_bytes, None);
    assert_eq!(out.display_size(), "");
    assert_eq!(out.display_status(), "binary");
}

#[test]
fn test_file_size_not_guessed_by_summing_lines() {
    let diff = r#"diff --git a/code.rs b/code.rs
--- a/code.rs
+++ b/code.rs
@@ -5,2 +5,2 @@
-old line
+new line
"#;
    let f = crate::parse::parse_diff(diff)
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    let opts = PipelineOptions::default();
    // Neither old_content nor new_content provided, and no git repo blob size:
    let out = process_single_diff_file(f, None, None, None, &opts);
    assert_eq!(out.old_bytes, None);
    assert_eq!(out.display_size(), "");
}

#[test]
fn test_added_and_deleted_both_sizes_unknown_renders_no_size() {
    let diff_add = r#"diff --git a/new.rs b/new.rs
new file mode 100644
--- /dev/null
+++ b/new.rs
@@ -0,0 +1,1 @@
+hello
"#;
    let f_add = crate::parse::parse_diff(diff_add)
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    let opts = PipelineOptions::default();
    let out_add = process_single_diff_file(f_add, None, None, None, &opts);
    assert_eq!(out_add.old_bytes, None);
    assert_eq!(out_add.new_bytes, None);
    assert_eq!(out_add.display_size(), "");
    assert_eq!(out_add.display_status(), "added");

    let diff_del = r#"diff --git a/old.rs b/old.rs
deleted file mode 100644
--- a/old.rs
+++ /dev/null
@@ -1,1 +0,0 @@
-hello
"#;
    let f_del = crate::parse::parse_diff(diff_del)
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    let out_del = process_single_diff_file(f_del, None, None, None, &opts);
    assert_eq!(out_del.old_bytes, None);
    assert_eq!(out_del.new_bytes, None);
    assert_eq!(out_del.display_size(), "");
    assert_eq!(out_del.display_status(), "deleted");
}

#[test]
fn test_formatted_size_identical_renders_single_size() {
    let diff = r#"diff --git a/file.rs b/file.rs
--- a/file.rs
+++ b/file.rs
@@ -1,1 +1,1 @@
-old content
+new content!
"#;
    let mut f = crate::parse::parse_diff(diff)
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    // 15110 bytes (14.755 kB) and 15115 bytes (14.760 kB) both format to
    // "14.8kB"
    f.old_bytes = Some(15110);
    f.new_bytes = Some(15115);
    let opts = PipelineOptions::default();
    let out = process_single_diff_file(f, None, None, None, &opts);
    assert_eq!(crate::wire::format_byte_size(15110), "15kB");
    assert_eq!(crate::wire::format_byte_size(15115), "15kB");
    assert_eq!(out.old_bytes, Some(15110));
    assert_eq!(out.new_bytes, Some(15115));
    // When formatted sizes match but exact delta is non-zero, renders delta
    assert_eq!(out.display_size(), "15kB +5B");
    assert_eq!(out.display_status(), "15kB +5B");

    // Exact equal byte sizes also render single formatted size
    let mut f_exact = crate::parse::parse_diff(diff)
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    f_exact.old_bytes = Some(2048);
    f_exact.new_bytes = Some(2048);
    let out_exact = process_single_diff_file(f_exact, None, None, None, &opts);
    assert_eq!(out_exact.display_size(), "2kB");
    assert_eq!(out_exact.display_status(), "2kB");
}

#[test]
fn test_lazy_collapsed_deleted_file_skips_pipeline_and_renders_all_deletes_on_expansion() {
    let diff = r#"diff --git a/deleted.rs b/deleted.rs
deleted file mode 100644
index 1111111..0000000
--- a/deleted.rs
+++ /dev/null
@@ -1,3 +0,0 @@
-line 1
-line 2
-line 3
"#;
    let old_content = "line 1\nline 2\nline 3\n";
    let f = crate::parse::parse_diff(diff)
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    assert!(is_initially_collapsed(&f));

    let lazy_opts = PipelineOptions::default().with_lazy_collapsed(true);
    let stub = process_single_diff_file(
        f,
        None,
        Some(old_content),
        Some(Arc::new(diff.to_string())),
        &lazy_opts,
    );

    assert!(!stub.is_loaded(), "lazy stub should not be loaded");
    assert_eq!(stub.counts.dels, 3);
    assert_eq!(stub.counts.adds, 0);
    assert!(stub.hunks.is_empty(), "hunks should skip processing");
    assert!(stub.raw_source.is_some());

    // Render on demand from the stored raw_source
    let source = stub.raw_source.as_ref().unwrap();
    let rendered = render_file_from_source(source, None, None, 4, &lazy_opts)
        .expect("should render on demand");

    assert!(rendered.is_loaded(), "rendered file must be loaded");
    assert_eq!(rendered.counts.dels, 3);
    assert_eq!(rendered.hunks.len(), 1);
    assert_eq!(rendered.hunks[0].rows.len(), 3);
    for row in &rendered.hunks[0].rows {
        assert_eq!(row.kind, RowKind::Del);
    }
}

#[test]
fn test_lazy_collapsed_untracked_file_skips_pipeline_and_renders_on_expansion() {
    let diff = r#"diff --git a/untracked.txt b/untracked.txt
untracked file mode 100644
--- /dev/null
+++ b/untracked.txt
@@ -0,0 +1,2 @@
+new line 1
+new line 2
"#;
    let new_content = "new line 1\nnew line 2\n";
    let mut f = crate::parse::parse_diff(diff)
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    f.status = FileStatus::Untracked;
    assert!(is_initially_collapsed(&f));

    let lazy_opts = PipelineOptions::default().with_lazy_collapsed(true);
    let stub = process_single_diff_file(
        f,
        Some(new_content),
        None,
        Some(Arc::new(diff.to_string())),
        &lazy_opts,
    );

    assert!(
        !stub.is_loaded(),
        "untracked lazy stub should not be loaded"
    );
    assert_eq!(stub.counts.adds, 2);
    assert_eq!(stub.counts.dels, 0);
    assert!(stub.hunks.is_empty());

    let source = stub.raw_source.as_ref().unwrap();
    let rendered = render_file_from_source(source, None, None, 4, &lazy_opts)
        .expect("should render on demand");

    assert!(rendered.is_loaded());
    assert_eq!(rendered.counts.adds, 2);
    assert_eq!(rendered.hunks.len(), 1);
    assert_eq!(rendered.hunks[0].rows.len(), 2);
}

// The `hit_indicator` block in dispatch.rs (scrollbar-grab-drag^!) moved
// with its indentation adjusted: the pre-pass must lock the trimmed-only
// pairs as a strong cross-cluster move group before collapse can steal
// either side into a spurious Mod (e.g. Old 330 with New 352, which share
// only the `saturating_sub(1)` token).
#[test]
fn test_cross_cluster_strong_move_group_guards_against_spurious_mod() {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest.join("../..");
    let Ok(repo) = diffuse_git::Repository::open(&repo_root) else {
        return;
    };
    let compare =
        diffuse_git::GitCompare::resolve(&repo, &["scrollbar-grab-drag^!".to_string()], false);
    let Ok(repo_diff) =
        diffuse_git::diff_repository(&repo, &compare, &[], 4, diffuse_git::WhitespaceMode::Exact)
    else {
        return;
    };

    let f = repo_diff
        .files
        .into_iter()
        .find(|f| f.path.to_string_lossy().contains("dispatch.rs"))
        .expect("dispatch.rs must be in diff");
    let new_c = repo_diff.new_content.get(&f.path).map(|s| s.as_str());
    let old_c = repo_diff
        .old_content
        .get(f.old_path.as_deref().unwrap_or(&f.path))
        .map(|s| s.as_str());
    let out = process_single_diff_file(f, new_c, old_c, None, &PipelineOptions::default());

    let rows: Vec<_> = out.hunks.iter().flat_map(|h| &h.rows).collect();

    // Verify that Old line 330 is NOT stolen into a spurious Mod with New line
    // 352
    let spurious_mod = rows
        .iter()
        .find(|r| r.kind == RowKind::Mod && r.old_line == Some(330) && r.new_line == Some(352));
    assert!(
        spurious_mod.is_none(),
        "Old line 330 must not be paired into a spurious Mod with New line 352"
    );

    // Old line 330 must pair with new line 326: the touching halves
    // collapse to a direct indent-only Ctx, never a move and never 352.
    let old_330 = rows
        .iter()
        .find(|r| r.old_line == Some(330))
        .expect("Old line 330 must exist");
    assert_eq!(
        old_330.kind,
        RowKind::Ctx,
        "Old line 330 must be indent-only Ctx, got {:?}",
        old_330.kind
    );
    assert!(old_330.has_edit_runs());
    assert_eq!(
        old_330.new_line,
        Some(326),
        "Old line 330 must pair with new line 326"
    );

    // New line 326 must be marked as indent-only Ctx paired with old 330
    let new_326 = rows
        .iter()
        .find(|r| r.new_line == Some(326))
        .expect("New line 326 must exist");
    assert_eq!(
        new_326.kind,
        RowKind::Ctx,
        "New line 326 must be indent-only Ctx, got {:?}",
        new_326.kind
    );
    assert!(new_326.has_edit_runs());
    assert_eq!(
        new_326.old_line,
        Some(330),
        "New line 326 must pair with old line 330"
    );

    // Verify that new lines 305 and 306 (break; and }) are NOT marked Mov (they
    // must not steal break; and })
    let new_305 = rows
        .iter()
        .find(|r| r.new_line == Some(305))
        .expect("New line 305 must exist");
    assert_ne!(
        new_305.kind,
        RowKind::Mov,
        "New line 305 (break;) must not be Mov (stolen from hit_indicator)"
    );

    let new_306 = rows
        .iter()
        .find(|r| r.new_line == Some(306))
        .expect("New line 306 must exist");
    assert_ne!(
        new_306.kind,
        RowKind::Mov,
        "New line 306 (}}) must not be Mov (stolen from hit_indicator)"
    );
}

// The `hit_indicator` move in dispatch.rs (scrollbar-grab-drag^!) must have
// the Mov-Ctx tail shape: the locked core (old 315-335 <-> new 310-331)
// absorbs the uniform-Δ trailing continuation (old 336-337 <-> new 332-333),
// the broken Ctx far partners stay plain Add leftovers (new 363, 365), and
// absorption stops at the genuine `vis_line` split (old 355, new 351-352).
#[test]
fn test_dispatch_move_block_absorbs_uniform_tail() {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest.join("../..");
    let Ok(repo) = diffuse_git::Repository::open(&repo_root) else {
        return;
    };
    let compare =
        diffuse_git::GitCompare::resolve(&repo, &["scrollbar-grab-drag^!".to_string()], false);
    let Ok(repo_diff) =
        diffuse_git::diff_repository(&repo, &compare, &[], 4, diffuse_git::WhitespaceMode::Exact)
    else {
        return;
    };

    let f = repo_diff
        .files
        .into_iter()
        .find(|f| f.path.to_string_lossy().contains("dispatch.rs"))
        .expect("dispatch.rs must be in diff");
    let new_c = repo_diff.new_content.get(&f.path).map(|s| s.as_str());
    let old_c = repo_diff
        .old_content
        .get(f.old_path.as_deref().unwrap_or(&f.path))
        .map(|s| s.as_str());
    let out = process_single_diff_file(f, new_c, old_c, None, &PipelineOptions::default());

    let rows: Vec<_> = out.hunks.iter().flat_map(|h| &h.rows).collect();
    let kind_of_old = |line: u32| {
        rows.iter()
            .find(|r| r.old_line == Some(line))
            .unwrap_or_else(|| panic!("Old line {line} must exist"))
            .kind
    };
    let kind_of_new = |line: u32| {
        rows.iter()
            .find(|r| r.new_line == Some(line))
            .unwrap_or_else(|| panic!("New line {line} must exist"))
            .kind
    };

    // Locked core plus absorbed uniform-Δ tail (verified: the whole
    // continuation through old 354 / new 350 is a rigid +4 shift): the
    // touching halves collapse into direct pairs — indent-only Ctx with
    // leading Add runs where the indent differs, plain Ctx for the identical
    // blank pairs (old 338 / new 334 and old 352 / new 348).
    for line in [315..=337, 339..=351, 353..=354].into_iter().flatten() {
        let row = rows
            .iter()
            .find(|r| r.old_line == Some(line))
            .unwrap_or_else(|| panic!("Old line {line} must exist"));
        assert_eq!(
            row.kind,
            RowKind::Ctx,
            "Old line {line} (uniform +4 indent) must emit as indent-only Ctx"
        );
        assert!(
            row.has_edit_runs(),
            "Old line {line} must preserve its leading indent edit runs"
        );
    }
    for line in [310..=333, 335..=347, 349..=350].into_iter().flatten() {
        let row = rows
            .iter()
            .find(|r| r.new_line == Some(line))
            .unwrap_or_else(|| panic!("New line {line} must exist"));
        assert_eq!(
            row.kind,
            RowKind::Ctx,
            "New line {line} (uniform +4 indent) must emit as indent-only Ctx"
        );
        assert!(
            row.has_edit_runs(),
            "New line {line} must preserve its leading indent edit runs"
        );
    }
    for line in [338, 352] {
        assert_eq!(
            kind_of_old(line),
            RowKind::Ctx,
            "Old line {line} must be Ctx (identical blank pair collapses)"
        );
    }
    for line in [334, 348] {
        assert_eq!(
            kind_of_new(line),
            RowKind::Ctx,
            "New line {line} must be Ctx (identical blank pair collapses)"
        );
    }

    // Orphaned Ctx far partners fall back to plain leftovers.
    for line in [363, 364, 365] {
        assert_ne!(
            kind_of_new(line),
            RowKind::Mov,
            "New line {line} must not be Mov (orphaned far partner)"
        );
    }

    // The coincidental `}`/`break;` context barriers (old 309-311 vs new
    // 345-347) split before pairing, so old 308-312 pair with their true
    // pre-move partners (new 304-308, uniform -4 shift -> indent-only Ctx)
    // instead of stranding as Del orphans; new 345-347 stay paired with
    // old 349-351 (asserted below via the absorbed-tail expectations).
    for (old_line, new_line) in [(308, 304), (309, 305), (310, 306), (311, 307), (312, 308)] {
        let row = rows
            .iter()
            .find(|r| r.old_line == Some(old_line))
            .unwrap_or_else(|| panic!("Old line {old_line} must exist"));
        assert_eq!(
            row.kind,
            RowKind::Ctx,
            "Old line {old_line} (uniform -4 indent) must emit as indent-only Ctx"
        );
        assert_eq!(row.new_line, Some(new_line));
        assert!(row.has_edit_runs());
    }
    // The absorbed tail rows collapse with their partners: new 345-347
    // are indent-only Ctx rows paired with old 349-351, not Mov leftovers.
    let hunk_rows: Vec<_> = out.hunks.iter().flat_map(|h| &h.rows).collect();
    for (new, old) in [(345, 349), (346, 350), (347, 351)] {
        let row = hunk_rows
            .iter()
            .find(|r| r.new_line == Some(new))
            .unwrap_or_else(|| panic!("New line {new} must exist"));
        assert_eq!(row.kind, RowKind::Ctx);
        assert_eq!(row.old_line, Some(old));
        assert!(row.has_edit_runs());
    }

    // Conversely, old 55 <-> new 55 (`}` closing the `MouseScrollDown` match
    // arm opened at paired Mod line 53) must stay Ctx: old 54 <-> new 434 is
    // balanced (depth 0), so tail absorption must not rip old 55 out of its
    // paired scope to attach it to `Add(435)` (`}` closing `else {`).
    let row_55 = hunk_rows
        .iter()
        .find(|r| r.old_line == Some(55))
        .expect("old line 55 must exist");
    assert_eq!(
        row_55.kind,
        RowKind::Ctx,
        "old 55 must stay Ctx paired with new 55, not MovSrc"
    );
    assert_eq!(row_55.new_line, Some(55));
    let row_435 = hunk_rows
        .iter()
        .find(|r| r.new_line == Some(435))
        .expect("new line 435 must exist");
    assert_eq!(
        row_435.kind,
        RowKind::Add,
        "new 435 must stay Add (closing `}} else {{`), not MovTgt"
    );

    // The genuine `vis_line` split edit stops the tail: old 355 stays a
    // Del, new 351-352 stay Adds.
    assert_ne!(
        kind_of_old(355),
        RowKind::Mov,
        "Old line 355 must not be Mov (genuine edit stops the tail)"
    );
    for line in [351, 352] {
        assert_ne!(
            kind_of_new(line),
            RowKind::Mov,
            "New line {line} must not be Mov (genuine edit stops the tail)"
        );
    }
}

// The dispatch.rs relocation (scrollbar-grab-drag^!) is a rigid -4 shift of
// old 314-354 onto new 310-350, but the mov expansion renders the target
// half (ending new 348) immediately followed by the source half (starting
// old 314): the halves touch. Touching corresponding halves are not a
// relocation worth showing as a move; they collapse into direct Mod rows.
#[test]
fn test_touching_move_halves_collapse_to_mod() {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest.join("../..");
    let Ok(repo) = diffuse_git::Repository::open(&repo_root) else {
        return;
    };
    let compare =
        diffuse_git::GitCompare::resolve(&repo, &["scrollbar-grab-drag^!".to_string()], false);
    let Ok(repo_diff) =
        diffuse_git::diff_repository(&repo, &compare, &[], 4, diffuse_git::WhitespaceMode::Exact)
    else {
        return;
    };

    let f = repo_diff
        .files
        .into_iter()
        .find(|f| f.path.to_string_lossy().contains("dispatch.rs"))
        .expect("dispatch.rs must be in diff");
    let new_c = repo_diff.new_content.get(&f.path).map(|s| s.as_str());
    let old_c = repo_diff
        .old_content
        .get(f.old_path.as_deref().unwrap_or(&f.path))
        .map(|s| s.as_str());
    let out = process_single_diff_file(f, new_c, old_c, None, &PipelineOptions::default());

    let rows: Vec<_> = out.hunks.iter().flat_map(|h| &h.rows).collect();
    let kind_of_old = |line: u32| {
        rows.iter()
            .find(|r| r.old_line == Some(line))
            .unwrap_or_else(|| panic!("Old line {line} must exist"))
            .kind
    };
    let kind_of_new = |line: u32| {
        rows.iter()
            .find(|r| r.new_line == Some(line))
            .unwrap_or_else(|| panic!("New line {line} must exist"))
            .kind
    };

    // The rigid -4 shift pairs old 314-354 with new 310-350 directly:
    // indent-differing pairs collapse to indent-only Ctx (with edit runs),
    // the two identical blank pairs (old 338/new 334, old 352/new 348)
    // collapse to plain Ctx.
    for line in [314..=337, 339..=351, 353..=354].into_iter().flatten() {
        let row = rows
            .iter()
            .find(|r| r.old_line == Some(line))
            .unwrap_or_else(|| panic!("Old line {line} must exist"));
        assert_eq!(
            row.kind,
            RowKind::Ctx,
            "Old line {line} must be indent-only Ctx (touching move halves collapse)"
        );
        assert!(row.has_edit_runs());
    }
    for line in [310..=333, 335..=347, 349..=350].into_iter().flatten() {
        let row = rows
            .iter()
            .find(|r| r.new_line == Some(line))
            .unwrap_or_else(|| panic!("New line {line} must exist"));
        assert_eq!(
            row.kind,
            RowKind::Ctx,
            "New line {line} must be indent-only Ctx (touching move halves collapse)"
        );
        assert!(row.has_edit_runs());
    }
    for line in [338, 352] {
        assert_eq!(
            kind_of_old(line),
            RowKind::Ctx,
            "Old line {line} must be Ctx (identical blank pair collapses)"
        );
    }
    for line in [334, 348] {
        assert_eq!(
            kind_of_new(line),
            RowKind::Ctx,
            "New line {line} must be Ctx (identical blank pair collapses)"
        );
    }

    // The touching boundary itself is gone: new 348 (old tgt end) must no
    // longer be immediately followed by old 314 (old src beg) in row order.
    // (Correspondence-aware touching is covered by the moves unit tests.)
    let pos_of_new = |line: u32| {
        rows.iter()
            .position(|r| r.new_line == Some(line))
            .unwrap_or_else(|| panic!("New line {line} must exist"))
    };
    let pos_of_old = |line: u32| {
        rows.iter()
            .position(|r| r.old_line == Some(line))
            .unwrap_or_else(|| panic!("Old line {line} must exist"))
    };
    assert_ne!(
        pos_of_old(314),
        pos_of_new(348) + 1,
        "old 314 must not immediately follow new 348 in row order"
    );
}

/// A programmatically corrupted `DiffFile` (declared counts disagreeing with
/// the parsed rows) must trip the pipeline invariant instead of rendering
/// silently wrong line numbers.
#[test]
#[should_panic(expected = "[DBC: INVARIANT FAILED]")]
fn test_process_single_diff_file_rejects_hunk_count_mismatch() {
    let diff =
        "diff --git a/f.rs b/f.rs\n--- a/f.rs\n+++ b/f.rs\n@@ -1,2 +1,2 @@\n ctx\n-old\n+new\n";
    let mut f = crate::parse::parse_diff(diff)
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    assert!(crate::parse::check_hunk_counts(&f).is_ok());
    f.hunks[0].old_count = 9;
    assert!(crate::parse::check_hunk_counts(&f).is_err());
    process_single_diff_file(f, None, None, None, &PipelineOptions::default());
}
