//! Unit tests for repository-level and filesystem-path diff generation.

use std::{ffi::OsString, fs, path::Path};

use diffuse_parse::FileStatus;

use crate::{
    GitCompare, Repository, RevisionRange,
    mutation::stage_file,
    testing::{commit_files, commit_tree_entries, delete_files, init_repo},
};

use super::*;

#[test]
fn test_diff_repository_unstaged_staged_and_range() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();

    let repo = init_repo(dir).unwrap();
    commit_files(
        &repo,
        "initial commit",
        &[
            ("file1.txt", "line1\nline2\nline3\n"),
            ("file2.txt", "hello world\n"),
        ],
    )
    .unwrap();

    // Modify file1: change line2 to line2_mod
    fs::write(dir.join("file1.txt"), "line1\nline2_mod\nline3\n").unwrap();
    // Untracked file
    fs::write(dir.join("untracked.txt"), "new content\n").unwrap();

    let res = diff_repository(
        &repo,
        &GitCompare::Worktree,
        &[],
        3,
        WhitespaceMode::TrimEquality,
    )
    .unwrap();
    assert_eq!(res.files.len(), 2);
    assert!(res.diff.contains("--- a/file1.txt\n+++ b/file1.txt\n"));
    assert!(res.diff.contains("-line2\n+line2_mod\n"));
    assert!(
        res.diff
            .contains("untracked file mode 100644\n--- /dev/null\n+++ b/untracked.txt\n")
    );
    assert_eq!(
        res.old_content
            .get(Path::new("file1.txt"))
            .map(String::as_str),
        Some("line1\nline2\nline3\n")
    );
    assert_eq!(
        res.new_content
            .get(Path::new("file1.txt"))
            .map(String::as_str),
        Some("line1\nline2_mod\nline3\n")
    );
    assert_eq!(
        res.new_content
            .get(Path::new("untracked.txt"))
            .map(String::as_str),
        Some("new content\n")
    );
}

#[test]
fn test_diff_repository_on_cli_setup_repo() {
    let dir = tempfile::tempdir().unwrap();
    let repo = init_repo(dir.path()).unwrap();
    commit_files(&repo, "init", &[("a.txt", "one\ntwo\n")]).unwrap();
    fs::write(dir.path().join("a.txt"), "one\ntwo\nthree\n").unwrap();
    fs::write(dir.path().join("b.txt"), "hello\nworld\n").unwrap();

    let res = diff_repository(
        &repo,
        &GitCompare::Worktree,
        &[],
        3,
        WhitespaceMode::TrimEquality,
    )
    .unwrap();
    assert_eq!(res.files.len(), 2);
    let a_file = res
        .files
        .iter()
        .find(|f| f.path == Path::new("a.txt"))
        .unwrap();
    assert!(!a_file.hunks.is_empty(), "a.txt must have hunks");
}

#[test]
fn test_submodule_gitlink_diff() {
    let parent = tempfile::tempdir().unwrap();
    let sub = tempfile::tempdir().unwrap();

    // Initialize submodule repo
    let sub_repo = init_repo(sub.path()).unwrap();
    let sub_c1 = commit_files(
        &sub_repo,
        "sub commit 1",
        &[("sub_file.txt", "hello sub\n")],
    )
    .unwrap();

    // Initialize parent repo with submodule gitlink
    let parent_repo = init_repo(parent.path()).unwrap();
    commit_tree_entries(
        &parent_repo,
        "add submodule",
        &[("my_sub", gix::object::tree::EntryKind::Commit, sub_c1)],
    )
    .unwrap();

    // Make second commit in submodule
    let sub_c2 = commit_files(
        &sub_repo,
        "sub commit 2",
        &[("sub_file.txt", "hello sub v2\n")],
    )
    .unwrap();

    // Bump parent submodule pointer
    commit_tree_entries(
        &parent_repo,
        "bump submodule",
        &[("my_sub", gix::object::tree::EntryKind::Commit, sub_c2)],
    )
    .unwrap();

    let repo = Repository::open(parent.path()).unwrap();
    let cmp = GitCompare::Range {
        range: RevisionRange("HEAD~1".to_string(), "HEAD".to_string()),
        raw: vec!["HEAD~1..HEAD".to_string()],
    };

    let res = diff_repository(&repo, &cmp, &[], 3, WhitespaceMode::TrimEquality).unwrap();
    assert_eq!(res.files.len(), 1);
    let sub_file = &res.files[0];
    assert_eq!(sub_file.path, Path::new("my_sub"));
    assert!(!sub_file.hunks.is_empty());
    assert!(!sub_file.raw_hunks.is_empty());
    assert!(res.diff.contains("Subproject commit"));
}

#[test]
fn test_stream_repository_diffs_matches_diff_repository() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = init_repo(tmp.path()).expect("init_repo succeeds");

    // Multi-file commit range exercises the parallel OID-direct worker path.
    let c1 = commit_files(
        &repo,
        "c1",
        &[
            ("a.rs", "fn a() -> i32 { 1 }\n"),
            ("b.rs", "fn b() -> i32 { 2 }\n"),
            ("c.rs", "fn c() -> i32 { 3 }\n"),
            ("del.rs", "fn gone() {}\n"),
        ],
    )
    .expect("c1");
    let _c2 = commit_files(
        &repo,
        "c2",
        &[
            ("a.rs", "fn a() -> i32 { 10 }\n"),
            ("b.rs", "fn b() -> i32 { 20 }\n"),
            ("c.rs", "fn c() -> i32 { 30 }\n"),
            ("add.rs", "fn added() {}\n"),
        ],
    )
    .expect("c2");

    // Commit-range parity
    let range_cmp = GitCompare::resolve(&repo, &[format!("{c1}..HEAD")], false);
    let full =
        diff_repository(&repo, &range_cmp, &[], 3, WhitespaceMode::Exact).expect("diff_repository");
    let mut streamed = Vec::new();
    let summary =
        stream_repository_diffs(&repo, &range_cmp, &[], 3, WhitespaceMode::Exact, |item| {
            streamed.push(item)
        })
        .expect("stream_repository_diffs");

    assert_eq!(summary.branch, full.branch);
    assert_eq!(summary.untracked_skipped, full.untracked_skipped);
    assert_eq!(streamed.len(), full.files.len());
    for (s, f) in streamed.iter().zip(&full.files) {
        assert_eq!(s.file, *f);
        let old_key = f.old_path.as_deref().unwrap_or(&f.path);
        assert_eq!(
            s.old_content.as_deref(),
            full.old_content.get(old_key).map(String::as_str)
        );
        assert_eq!(
            s.new_content.as_deref(),
            full.new_content.get(&f.path).map(String::as_str)
        );
    }

    // Worktree unstaged + untracked + untracked binary parity
    fs::write(tmp.path().join("a.rs"), "fn a() -> i32 { 99 }\n").unwrap();
    fs::write(tmp.path().join("untracked.txt"), "hello\nworld\n").unwrap();
    fs::write(tmp.path().join("bin.dat"), b"\x00\x01\x02\x03").unwrap();

    let full_wt = diff_repository(&repo, &GitCompare::Worktree, &[], 3, WhitespaceMode::Exact)
        .expect("diff_repository worktree");
    let mut streamed_wt = Vec::new();
    let summary_wt = stream_repository_diffs(
        &repo,
        &GitCompare::Worktree,
        &[],
        3,
        WhitespaceMode::Exact,
        |item| streamed_wt.push(item),
    )
    .expect("stream_repository_diffs worktree");

    assert_eq!(summary_wt.untracked_skipped, full_wt.untracked_skipped);
    assert!(summary_wt.untracked_skipped.iter().any(|p| p == "bin.dat"));
    assert_eq!(streamed_wt.len(), full_wt.files.len());
    for (s, f) in streamed_wt.iter().zip(&full_wt.files) {
        assert_eq!(s.file, *f);
    }
}

#[test]
fn test_diff_paths_with_pathspecs_and_unmodified() {
    let tmp = tempfile::tempdir().unwrap();
    let old_dir = tmp.path().join("old");
    let new_dir = tmp.path().join("new");
    fs::create_dir_all(old_dir.join("sub")).unwrap();
    fs::create_dir_all(new_dir.join("sub")).unwrap();

    fs::write(old_dir.join("sub/same.rs"), "fn same() {}\n").unwrap();
    fs::write(new_dir.join("sub/same.rs"), "fn same() {}\n").unwrap();
    fs::write(old_dir.join("sub/mod.rs"), "fn v1() {}\n").unwrap();
    fs::write(new_dir.join("sub/mod.rs"), "fn v2() {}\n").unwrap();
    fs::write(old_dir.join("other.rs"), "fn o1() {}\n").unwrap();
    fs::write(new_dir.join("other.rs"), "fn o2() {}\n").unwrap();

    // Exact unchanged file pathspec -> materialized as Unmodified
    let exact = diff_paths_with_pathspecs(
        &old_dir,
        &new_dir,
        &[OsString::from("sub/same.rs")],
        3,
        WhitespaceMode::Exact,
    )
    .unwrap();
    assert_eq!(exact.files.len(), 1);
    assert_eq!(exact.files[0].path, Path::new("sub/same.rs"));
    assert_eq!(exact.files[0].status, FileStatus::Unmodified);
    assert!(exact.diff.contains("unmodified file mode"));

    // Directory pathspec -> changed files only
    let dir_only = diff_paths_with_pathspecs(
        &old_dir,
        &new_dir,
        &[OsString::from("sub/")],
        3,
        WhitespaceMode::Exact,
    )
    .unwrap();
    assert_eq!(dir_only.files.len(), 1);
    assert_eq!(dir_only.files[0].path, Path::new("sub/mod.rs"));
    assert_eq!(dir_only.files[0].status, FileStatus::Modified);

    // Exclusion pathspec
    let excl = diff_paths_with_pathspecs(
        &old_dir,
        &new_dir,
        &[OsString::from(":!sub/")],
        3,
        WhitespaceMode::Exact,
    )
    .unwrap();
    assert_eq!(excl.files.len(), 1);
    assert_eq!(excl.files[0].path, Path::new("other.rs"));

    // Identical file-to-file pair -> Unmodified
    let ident_files = diff_paths_with_pathspecs(
        &old_dir.join("sub/same.rs"),
        &new_dir.join("sub/same.rs"),
        &[],
        3,
        WhitespaceMode::Exact,
    )
    .unwrap();
    assert_eq!(ident_files.files.len(), 1);
    assert_eq!(ident_files.files[0].status, FileStatus::Unmodified);
}

#[test]
fn test_worktree_submodule_dirty_and_pointer_bump() {
    let parent = tempfile::tempdir().unwrap();
    let sub_dir = parent.path().join("my_sub");
    fs::create_dir_all(&sub_dir).unwrap();

    // 1. Initialize submodule inside parent worktree at commit `sub_c1`.
    let sub_repo = init_repo(&sub_dir).unwrap();
    let sub_c1 = commit_files(
        &sub_repo,
        "sub commit 1",
        &[("sub_file.txt", "hello sub\n")],
    )
    .unwrap();

    // 2. Initialize parent repo with `.gitmodules` and `my_sub` gitlink in both
    //    HEAD and `.git/index`.
    let parent_repo = init_repo(parent.path()).unwrap();
    let gitmodules =
        "[submodule \"my_sub\"]\n\tpath = my_sub\n\turl = https://example.com/my_sub.git\n";
    fs::write(parent.path().join(".gitmodules"), gitmodules).unwrap();
    let gm_blob = parent_repo.raw().write_blob(gitmodules.as_bytes()).unwrap();
    commit_tree_entries(
        &parent_repo,
        "add submodule",
        &[
            (
                ".gitmodules",
                gix::object::tree::EntryKind::Blob,
                gm_blob.detach(),
            ),
            ("my_sub", gix::object::tree::EntryKind::Commit, sub_c1),
        ],
    )
    .unwrap();
    let head_tree_id = parent_repo.raw().head_tree_id().unwrap().detach();
    let mut index = parent_repo.raw().index_from_tree(&head_tree_id).unwrap();
    index
        .write(gix::index::write::Options::default(), Default::default())
        .unwrap();

    // Clean submodule at matching commit -> no diff.
    let repo = Repository::open(parent.path()).unwrap();
    let clean = diff_repository(
        &repo,
        &GitCompare::Worktree,
        &[],
        3,
        WhitespaceMode::TrimEquality,
    )
    .unwrap();
    assert!(
        clean.files.is_empty(),
        "clean submodule must not appear in worktree diff: {:?}",
        clean.files.iter().map(|f| &f.path).collect::<Vec<_>>()
    );

    // Case A: Dirty worktree inside submodule at same commit (`sub_c1-dirty`).
    fs::write(sub_dir.join("sub_file.txt"), "hello sub dirty\n").unwrap();
    let dirty_same = diff_repository(
        &repo,
        &GitCompare::Worktree,
        &[],
        3,
        WhitespaceMode::TrimEquality,
    )
    .unwrap();
    assert_eq!(
        dirty_same.files.len(),
        1,
        "dirty submodule at same commit must appear in worktree diff"
    );
    assert_eq!(dirty_same.files[0].path, Path::new("my_sub"));
    assert!(
        dirty_same
            .diff
            .contains(&format!("-Subproject commit {sub_c1}")),
        "old side must be sub_c1: {}",
        dirty_same.diff
    );
    assert!(
        dirty_same
            .diff
            .contains(&format!("+Subproject commit {sub_c1}-dirty")),
        "new side must carry -dirty suffix: {}",
        dirty_same.diff
    );

    // Case B: New commit in submodule with clean worktree (`sub_c1` ->
    // `sub_c2`).
    let sub_c2 = commit_files(
        &sub_repo,
        "sub commit 2",
        &[("sub_file.txt", "hello sub v2\n")],
    )
    .unwrap();
    let bumped_clean = diff_repository(
        &repo,
        &GitCompare::Worktree,
        &[],
        3,
        WhitespaceMode::TrimEquality,
    )
    .unwrap();
    assert_eq!(
        bumped_clean.files.len(),
        1,
        "committed submodule pointer bump must appear in worktree diff"
    );
    assert_eq!(bumped_clean.files[0].path, Path::new("my_sub"));
    assert!(
        bumped_clean
            .diff
            .contains(&format!("-Subproject commit {sub_c1}")),
        "old side must be sub_c1: {}",
        bumped_clean.diff
    );
    assert!(
        bumped_clean
            .diff
            .contains(&format!("+Subproject commit {sub_c2}\n")),
        "clean bumped pointer must not carry -dirty: {}",
        bumped_clean.diff
    );

    // Case C: New commit in submodule AND dirty worktree (`sub_c1` ->
    // `sub_c2-dirty`).
    fs::write(sub_dir.join("sub_file.txt"), "hello sub v2 dirty\n").unwrap();
    let bumped_dirty = diff_repository(
        &repo,
        &GitCompare::Worktree,
        &[],
        3,
        WhitespaceMode::TrimEquality,
    )
    .unwrap();
    assert_eq!(bumped_dirty.files.len(), 1);
    assert_eq!(bumped_dirty.files[0].path, Path::new("my_sub"));
    assert!(
        bumped_dirty
            .diff
            .contains(&format!("-Subproject commit {sub_c1}")),
        "old side must be sub_c1: {}",
        bumped_dirty.diff
    );
    assert!(
        bumped_dirty
            .diff
            .contains(&format!("+Subproject commit {sub_c2}-dirty")),
        "dirty bumped pointer must carry -dirty: {}",
        bumped_dirty.diff
    );
}

#[test]
fn test_rev_to_worktree_added_and_deleted() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();

    // Deleted relative to base.
    let repo = init_repo(dir).unwrap();
    commit_files(&repo, "base", &[("gone.rs", "gone\n")]).unwrap();
    delete_files(&repo, "delete", &["gone.rs"]).unwrap();

    let cmp = GitCompare::RevToWorktree {
        base: "HEAD~1".to_string(),
    };
    let res = diff_repository(&repo, &cmp, &[], 3, WhitespaceMode::Exact).unwrap();
    assert!(
        res.files.iter().any(|f| f.path == Path::new("gone.rs")),
        "deleted file must be reported: {:?}",
        res.files.iter().map(|f| &f.path).collect::<Vec<_>>()
    );
    let gone = res
        .files
        .iter()
        .find(|f| f.path == Path::new("gone.rs"))
        .unwrap();
    assert_eq!(gone.status, FileStatus::Deleted);

    // Added relative to base (base is current HEAD, file staged in index).
    let repo2 = init_repo(&tmp.path().join("added")).unwrap();
    commit_files(&repo2, "base", &[("keep.rs", "keep\n")]).unwrap();
    fs::write(tmp.path().join("added").join("added.rs"), "added\n").unwrap();
    stage_file(&repo2, "added.rs").unwrap();
    let cmp2 = GitCompare::RevToWorktree {
        base: "HEAD".to_string(),
    };
    let res2 = diff_repository(&repo2, &cmp2, &[], 3, WhitespaceMode::Exact).unwrap();
    assert!(
        res2.files.iter().any(|f| f.path == Path::new("added.rs")),
        "added file must be reported"
    );
    let added = res2
        .files
        .iter()
        .find(|f| f.path == Path::new("added.rs"))
        .unwrap();
    assert_eq!(added.status, FileStatus::Added);
}

#[test]
fn test_rev_to_worktree_added_then_deleted_is_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let repo = init_repo(dir).unwrap();
    commit_files(&repo, "base", &[("keep.rs", "keep\n")]).unwrap();
    fs::write(dir.join("temp.rs"), "temp\n").unwrap();
    stage_file(&repo, "temp.rs").unwrap();
    fs::remove_file(dir.join("temp.rs")).unwrap();

    let cmp = GitCompare::RevToWorktree {
        base: "HEAD".to_string(),
    };
    let res = diff_repository(&repo, &cmp, &[], 3, WhitespaceMode::Exact).unwrap();
    assert!(
        !res.files.iter().any(|f| f.path == Path::new("temp.rs")),
        "a file added and then deleted must not be reported"
    );
}

#[test]
fn test_rev_to_worktree_cached_deletion_restored_is_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let repo = init_repo(dir).unwrap();
    commit_files(&repo, "base", &[("cached.rs", "cached\n")]).unwrap();
    delete_files(&repo, "delete", &["cached.rs"]).unwrap();
    fs::write(dir.join("cached.rs"), "cached\n").unwrap();

    let cmp = GitCompare::RevToWorktree {
        base: "HEAD~1".to_string(),
    };
    let res = diff_repository(&repo, &cmp, &[], 3, WhitespaceMode::Exact).unwrap();
    assert!(
        !res.files.iter().any(|f| f.path == Path::new("cached.rs")),
        "a cached deletion restored in the worktree must not be reported"
    );
}

#[test]
fn test_rev_to_worktree_rename() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let repo = init_repo(dir).unwrap();
    commit_files(&repo, "base", &[("old.rs", "old\n")]).unwrap();

    // Stage a rename from old.rs to new.rs without changing content.
    fs::rename(dir.join("old.rs"), dir.join("new.rs")).unwrap();
    stage_file(&repo, "old.rs").unwrap();
    stage_file(&repo, "new.rs").unwrap();

    // Worktree edit on the renamed file.
    fs::write(dir.join("new.rs"), "new edited\n").unwrap();

    let cmp = GitCompare::RevToWorktree {
        base: "HEAD".to_string(),
    };
    let res = diff_repository(&repo, &cmp, &[], 3, WhitespaceMode::Exact).unwrap();
    let renamed = res
        .files
        .iter()
        .find(|f| f.path == Path::new("new.rs"))
        .expect("renamed file must be reported");
    assert_eq!(renamed.status, FileStatus::Renamed);
    assert_eq!(renamed.old_path.as_deref(), Some(Path::new("old.rs")));
}

#[test]
fn test_rev_to_index_added_deleted_renamed_and_invalid_ref() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let repo = init_repo(dir).unwrap();
    commit_files(
        &repo,
        "base",
        &[
            ("old.rs", "fn old_fn() {}\n"),
            ("gone.rs", "gone\n"),
            ("keep.rs", "keep\n"),
        ],
    )
    .unwrap();

    // Stage a rename old.rs -> new.rs, delete gone.rs, add staged_new.rs, then
    // make unstaged edits on disk that must NOT appear in RevToIndex.
    fs::rename(dir.join("old.rs"), dir.join("new.rs")).unwrap();
    stage_file(&repo, "old.rs").unwrap();
    stage_file(&repo, "new.rs").unwrap();
    fs::write(dir.join("new.rs"), "fn unstaged_after_rename() {}\n").unwrap();

    fs::remove_file(dir.join("gone.rs")).unwrap();
    stage_file(&repo, "gone.rs").unwrap();
    // Recreating gone.rs on disk without staging must not hide the staged
    // deletion.
    fs::write(dir.join("gone.rs"), "restored only in worktree\n").unwrap();

    fs::write(dir.join("staged_new.rs"), "fn staged_only() {}\n").unwrap();
    stage_file(&repo, "staged_new.rs").unwrap();
    // Deleting staged_new.rs on disk without staging must not hide the staged
    // addition.
    fs::remove_file(dir.join("staged_new.rs")).unwrap();

    // Unstaged edit to keep.rs and an untracked file must be excluded.
    fs::write(dir.join("keep.rs"), "keep modified in worktree\n").unwrap();
    fs::write(dir.join("untracked.rs"), "untracked\n").unwrap();

    let cmp = GitCompare::RevToIndex {
        base: "HEAD".to_string(),
    };
    let res = diff_repository(&repo, &cmp, &[], 3, WhitespaceMode::Exact).unwrap();

    let renamed = res
        .files
        .iter()
        .find(|f| f.path == Path::new("new.rs"))
        .expect("staged rename must be reported");
    assert_eq!(renamed.status, FileStatus::Renamed);
    assert_eq!(renamed.old_path.as_deref(), Some(Path::new("old.rs")));
    assert!(!res.diff.contains("unstaged_after_rename"));

    let deleted = res
        .files
        .iter()
        .find(|f| f.path == Path::new("gone.rs"))
        .expect("staged deletion must be reported");
    assert_eq!(deleted.status, FileStatus::Deleted);

    let added = res
        .files
        .iter()
        .find(|f| f.path == Path::new("staged_new.rs"))
        .expect("staged addition must be reported");
    assert_eq!(added.status, FileStatus::Added);

    assert!(!res.files.iter().any(|f| f.path == Path::new("keep.rs")));
    assert!(
        !res.files
            .iter()
            .any(|f| f.path == Path::new("untracked.rs"))
    );

    // pathspec_candidates covers renames (both new and old path) and unchanged
    // keep.rs in RevToIndex mode.
    let cands = repo.pathspec_candidates(&cmp).unwrap();
    assert!(cands.changed.iter().any(|p| p == "new.rs"));
    assert!(cands.changed.iter().any(|p| p == "old.rs"));
    assert!(cands.changed.iter().any(|p| p == "staged_new.rs"));
    assert!(cands.unchanged.iter().any(|p| p == "keep.rs"));
    assert!(!cands.changed.iter().any(|p| p == "untracked.rs"));

    // Invalid base ref returns an error.
    let bad = GitCompare::RevToIndex {
        base: "nonexistent-ref-xyz".to_string(),
    };
    assert!(diff_repository(&repo, &bad, &[], 3, WhitespaceMode::Exact).is_err());
}
