//! Unit tests for diffuse-git repository operations and types.

use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

use crate::{
    GitBlob, GitCompare, GitDiffOptions, RefPair, Repo, Repository, RevisionRange,
    parse_git_rev_and_pathspecs,
};

fn init_test_git_repo(dir: &Path) -> (String, String, String, String) {
    let repo = crate::testing::init_repo(dir).unwrap();
    let c1 = crate::testing::commit_files(&repo, "c1", &[("file.txt", "line 1\n")])
        .unwrap()
        .to_string();
    let c2 = crate::testing::commit_files(&repo, "c2", &[("file.txt", "line 1\nline 2\n")])
        .unwrap()
        .to_string();
    let c3 = crate::testing::commit_files(&repo, "c3", &[("file.txt", "line 1\nline 2\nline 3\n")])
        .unwrap()
        .to_string();
    let c4 = crate::testing::commit_files(
        &repo,
        "c4",
        &[("file.txt", "line 1\nline 2\nline 3\nline 4\n")],
    )
    .unwrap()
    .to_string();

    (c1, c2, c3, c4)
}

#[test]
fn test_git_diff_options_defaults() {
    let opts = GitDiffOptions::default();
    assert_eq!(opts.context_lines, 4);
    assert!(opts.find_renames);
    assert_eq!(opts.rename_threshold, 50);
    assert!(!opts.ignore_indentation);
}

#[test]
fn test_git_blob_constructors() {
    let blob = GitBlob::new("abc1234", b"hello world".to_vec(), false);
    assert_eq!(blob.id, "abc1234");
    assert_eq!(blob.data, b"hello world");
    assert_eq!(blob.as_str(), Some("hello world"));
    assert!(!blob.is_binary());

    let invalid_utf8 = GitBlob::new("xyz", vec![0xFF, 0xFE, 0xFD], true);
    assert_eq!(invalid_utf8.as_str(), None);
    assert!(invalid_utf8.is_binary());
}

#[test]
fn test_repo_discovery_and_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (_c1, _c2, _c3, c4) = init_test_git_repo(dir);

    // Repo from root (canonicalize both sides so Windows 8.3 short paths like
    // `RUNNER~1` and macOS `/var` -> `/private/var` symlinks compare equal).
    let expected_root = crate::path::canonicalize_path(dir);
    let repo = Repo::from_root(dir);
    assert_eq!(
        repo.root().map(crate::path::canonicalize_path),
        Some(expected_root.clone())
    );
    assert!(repo.is_work_tree());
    assert_eq!(repo.head_commit(), Some(c4.clone()));
    assert!(!repo.branch().is_empty());

    // Repo discover from subpath
    let sub = dir.join("nested/subdir");
    fs::create_dir_all(&sub).unwrap();
    let discovered = Repo::discover(&sub).expect("discovery from subdir");
    assert_eq!(
        discovered.root().map(crate::path::canonicalize_path),
        Some(expected_root.clone())
    );
    assert_eq!(discovered.head_commit(), Some(c4));

    // Discover outside repo
    let non_repo = tempfile::tempdir().unwrap();
    assert!(Repo::discover(non_repo.path()).is_none());

    // With key and key_opt
    let repo_with_key = repo.clone().with_key("my-repo");
    assert_eq!(repo_with_key.key(), Some("my-repo"));
    assert_eq!(repo_with_key.display_name(), "my-repo");
    let repo_opt = repo.clone().with_key_opt(Some("opt-repo".to_string()));
    assert_eq!(repo_opt.key(), Some("opt-repo"));
    assert_eq!(repo_opt.display_name(), "opt-repo");

    // Rooted without explicit key uses canonical path for key, file_name for
    // display
    let expected_name = dir.file_name().unwrap().to_str().unwrap();
    assert_eq!(repo.key(), Some(expected_root.to_str().unwrap()));
    assert_eq!(repo.display_name(), expected_name);

    // Unrooted without key returns None for key, "<unnamed>" for display
    let unrooted_empty = Repo {
        root: None,
        key: None,
    };
    assert_eq!(unrooted_empty.key(), None);
    assert_eq!(unrooted_empty.display_name(), "<unnamed>");

    // Unrooted with key
    let unrooted_key = Repo::from_key("custom");
    assert_eq!(unrooted_key.key(), Some("custom"));
    assert_eq!(unrooted_key.display_name(), "custom");
}

#[test]
fn test_repository_native_methods() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (c1, c2, _c3, c4) = init_test_git_repo(dir);

    let repo = Repository::open(dir).unwrap();
    assert_eq!(repo.work_dir(), Some(dir));
    assert_eq!(repo.head_commit_hash(), Some(c4.clone()));
    assert_eq!(
        repo.head_commit_id().map(|id| id.to_string()),
        Some(c4.clone())
    );

    // Commit check
    assert!(repo.is_commit("HEAD"));
    assert!(repo.is_commit(&c1));
    assert!(!repo.is_commit("nonexistent-rev-xyz"));
    assert!(!repo.is_commit(""));

    // Hash resolution
    let short_head = repo.rev_to_short_hash("HEAD").unwrap();
    assert_eq!(short_head.len(), 7);
    assert!(c4.starts_with(&short_head));
    assert_eq!(repo.rev_to_full_hash("HEAD"), Some(c4.clone()));
    assert_eq!(repo.rev_to_short_hash(""), None);
    assert_eq!(repo.rev_to_full_hash(""), None);

    // Commit range resolution: single-commit range c1..c2 resolves to c2^!
    let range_str = repo.resolve_commit_range(&[format!("{c1}..{c2}")]).unwrap();
    assert_eq!(range_str, format!("{}^!", &c2[..7]));

    let two_arg_range = repo
        .resolve_commit_range(&[c1.clone(), c2.clone()])
        .unwrap();
    assert_eq!(two_arg_range, format!("{}^!", &c2[..7]));

    // Multi-commit range c1..c4 remains c1..c4
    let multi_range = repo.resolve_commit_range(&[format!("{c1}..{c4}")]).unwrap();
    assert_eq!(multi_range, format!("{}..{}", &c1[..7], &c4[..7]));

    // Notes commit resolution
    let notes_commit = repo.notes_commit(&[format!("{c1}..{c4}")]);
    assert!(notes_commit.is_some());
}

#[test]
fn test_revision_range_and_ref_pair() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (c1, c2, _, _) = init_test_git_repo(dir);

    let range = RevisionRange::resolve(dir, &[format!("{c1}..{c2}")]).unwrap();
    assert_eq!(range.bottom(), &c1[..7]);
    assert_eq!(range.top(), &c2[..7]);
    assert_eq!(format!("{range}"), format!("{}..{}", &c1[..7], &c2[..7]));

    // RefPair resolution
    let pair = RefPair::resolve(&[format!("{c1}..{c2}")], false);
    assert!(!pair.worktree_new);
    assert_eq!(pair.old_ref, Some(c1));
    assert_eq!(pair.new_ref, Some(c2));
}

#[test]
fn test_parse_git_rev_and_pathspecs_native() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (c1, _c2, _c3, _c4) = init_test_git_repo(dir);

    // Explicit separator --
    let (revs, paths) = parse_git_rev_and_pathspecs(
        Some(dir),
        &[
            OsString::from("HEAD"),
            OsString::from("--"),
            OsString::from("file.txt"),
        ],
    );
    assert_eq!(revs, vec!["HEAD"]);
    assert_eq!(paths, vec![OsString::from("file.txt")]);

    // Disambiguation: commit hash vs file
    let (revs2, paths2) = parse_git_rev_and_pathspecs(
        Some(dir),
        &[OsString::from(&c1), OsString::from("file.txt")],
    );
    assert_eq!(revs2, vec![c1]);
    assert_eq!(paths2, vec![OsString::from("file.txt")]);
}

#[test]
fn test_review_target_native() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (c1, c2, _, c4) = init_test_git_repo(dir);

    let repo = Repository::open(dir).unwrap();
    // Single-commit range c1..c2 displays c2^!
    let cmp = GitCompare::resolve(&repo, &[format!("{c1}..{c2}")], false);
    assert!(cmp.is_range());
    assert!(!cmp.is_staged());
    assert_eq!(cmp.commit_range(&repo), Some(format!("{}^!", &c2[..7])));

    // Multi-commit range c1..c4 remains c1..c4
    let multi_cmp = GitCompare::resolve(&repo, &[format!("{c1}..{c4}")], false);
    assert_eq!(
        multi_cmp.commit_range(&repo),
        Some(format!("{}..{}", &c1[..7], &c4[..7]))
    );
}

#[test]
fn test_repository_load_blob_and_batch() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let (c1, c2, c3, c4) = init_test_git_repo(dir);

    let repo = Repository::open(dir).unwrap();

    // 1. Load single blob by commit:path
    let blob_c1 = repo.load_blob(&c1, "file.txt").expect("blob c1");
    assert_eq!(blob_c1.as_str(), Some("line 1\n"));
    assert!(!blob_c1.is_binary());
    assert_eq!(blob_c1.size(), 7);

    let blob_c4 = repo.load_blob(&c4, "file.txt").expect("blob c4");
    assert_eq!(blob_c4.as_str(), Some("line 1\nline 2\nline 3\nline 4\n"));

    // 2. Load blob by ref spec ("HEAD:file.txt")
    let blob_head = repo.load_blob("HEAD", "file.txt").expect("blob head");
    assert_eq!(blob_head.as_str(), Some("line 1\nline 2\nline 3\nline 4\n"));

    // 3. Load non-existent file or ref
    assert!(repo.load_blob(&c1, "does_not_exist.txt").is_none());
    assert!(repo.load_blob("nonexistent-ref", "file.txt").is_none());

    // 4. Batch blob loading
    let specs = vec![
        format!("{c1}:file.txt"),
        format!("{c2}:file.txt"),
        format!("{c3}:file.txt"),
        format!("{c4}:file.txt"),
        "HEAD:file.txt".to_string(),
        format!("{c1}:missing.txt"),
    ];
    let loaded = repo.load_blobs_batch(&specs);
    assert_eq!(loaded.len(), 5);
    assert_eq!(
        loaded.get(&format!("{c1}:file.txt")).unwrap().as_str(),
        Some("line 1\n")
    );
    assert_eq!(
        loaded.get(&format!("{c2}:file.txt")).unwrap().as_str(),
        Some("line 1\nline 2\n")
    );
    assert_eq!(
        loaded.get(&format!("{c4}:file.txt")).unwrap().as_str(),
        Some("line 1\nline 2\nline 3\nline 4\n")
    );
    assert_eq!(
        loaded.get("HEAD:file.txt").unwrap().as_str(),
        Some("line 1\nline 2\nline 3\nline 4\n")
    );

    // 5. Batch text loading
    let texts = repo.load_blobs_text_batch(&specs);
    assert_eq!(texts.len(), 5);
    assert_eq!(
        texts.get(&format!("{c1}:file.txt")),
        Some(&"line 1\n".to_string())
    );
}

#[test]
fn test_repository_load_binary_blob() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    init_test_git_repo(dir);

    // Commit binary file
    let binary_data = vec![0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x00, 0x01, 0x00, 0x01];
    let repo = Repository::open(dir).unwrap();
    fs::write(dir.join("image.gif"), &binary_data).unwrap();
    crate::mutation::stage_file(&repo, "image.gif").unwrap();
    crate::testing::commit_index(&repo, "add image").unwrap();

    let blob = repo.load_blob("HEAD", "image.gif").expect("image blob");
    assert!(blob.is_binary());
    assert_eq!(blob.data, binary_data);
    assert_eq!(blob.as_str(), None);
}

#[test]
fn test_repository_load_index_blob() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    init_test_git_repo(dir);

    // Stage new content in index without committing
    fs::write(dir.join("staged.txt"), "staged content\n").unwrap();
    let repo = Repository::open(dir).unwrap();
    crate::mutation::stage_file(&repo, "staged.txt").unwrap();

    let blob = repo.load_blob("", "staged.txt").expect("index blob");
    assert_eq!(blob.as_str(), Some("staged content\n"));

    let blob_colon = repo.load_blob(":", "staged.txt").expect("colon index blob");
    assert_eq!(blob_colon.as_str(), Some("staged content\n"));
}

#[test]
fn test_repository_load_blob_gitattributes_binary() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    init_test_git_repo(dir);

    // Configure .gitattributes to mark text files as binary via -diff and
    // binary macro
    fs::write(
        dir.join(".gitattributes"),
        "*.custombin -diff\n*.fakebin binary\n",
    )
    .unwrap();
    fs::write(
        dir.join("clean.custombin"),
        "Clean plain text without any null bytes.\n",
    )
    .unwrap();
    fs::write(
        dir.join("clean.fakebin"),
        "Another clean plain text without null bytes.\n",
    )
    .unwrap();

    let repo = Repository::open(dir).unwrap();
    crate::mutation::stage_file(&repo, ".gitattributes").unwrap();
    crate::mutation::stage_file(&repo, "clean.custombin").unwrap();
    crate::mutation::stage_file(&repo, "clean.fakebin").unwrap();
    crate::testing::commit_index(&repo, "attributes test").unwrap();

    // 1. Check clean.custombin - must be detected as binary via -diff metadata
    let custom_blob = repo
        .load_blob("HEAD", "clean.custombin")
        .expect("custombin blob");
    assert!(
        custom_blob.is_binary(),
        ".gitattributes -diff must force binary status"
    );
    assert_eq!(custom_blob.as_str(), None);

    // 2. Check clean.fakebin - must be detected as binary via binary macro
    //    metadata
    let fake_blob = repo
        .load_blob("HEAD", "clean.fakebin")
        .expect("fakebin blob");
    assert!(
        fake_blob.is_binary(),
        ".gitattributes binary must force binary status"
    );
    assert_eq!(fake_blob.as_str(), None);
}

#[test]
fn test_repository_untracked_files() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    init_test_git_repo(dir);

    let repo = Repository::open(dir).unwrap();
    // Add .gitignore
    fs::write(dir.join(".gitignore"), "*.ignored\nignored_dir/\n").unwrap();
    crate::mutation::stage_file(&repo, ".gitignore").unwrap();
    crate::testing::commit_index(&repo, "add gitignore").unwrap();

    // Create untracked text file
    fs::write(dir.join("untracked.txt"), "hello untracked\nsecond line\n").unwrap();

    // Create nested untracked file
    fs::create_dir_all(dir.join("nested/deep")).unwrap();
    fs::write(dir.join("nested/deep/file.txt"), "nested file\n").unwrap();

    // Create ignored files
    fs::write(dir.join("test.ignored"), "ignore me\n").unwrap();
    fs::create_dir_all(dir.join("ignored_dir")).unwrap();
    fs::write(dir.join("ignored_dir/foo.txt"), "ignored foo\n").unwrap();

    // Create untracked binary file with null bytes
    let binary_bytes = vec![0x00, 0x01, 0x02, 0x00, 0x03];
    fs::write(dir.join("untracked_binary.bin"), binary_bytes).unwrap();

    let repo = Repository::open(dir).unwrap();

    // 1. Untracked paths enumeration
    let untracked_paths = repo.untracked_paths(&[]).unwrap();
    let path_strings: Vec<String> = untracked_paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();

    assert!(path_strings.contains(&"untracked.txt".to_string()));
    assert!(path_strings.contains(&"nested/deep/file.txt".to_string()));
    assert!(path_strings.contains(&"untracked_binary.bin".to_string()));
    assert!(!path_strings.contains(&"test.ignored".to_string()));
    assert!(!path_strings.contains(&"ignored_dir/foo.txt".to_string()));
    assert!(!path_strings.contains(&"file.txt".to_string()));
    assert!(!path_strings.contains(&".gitignore".to_string()));

    // 2. Untracked DiffFiles with binary detection & skipping
    let out = repo.untracked_files(&[]).unwrap();
    assert_eq!(out.files.len(), 2);
    assert_eq!(
        out.skipped_binary,
        vec![PathBuf::from("untracked_binary.bin")]
    );

    let f1 = out
        .files
        .iter()
        .find(|f| f.path == Path::new("untracked.txt"))
        .unwrap();
    assert_eq!(f1.status, diffuse_parse::FileStatus::Untracked);
    assert_eq!(f1.hunks.len(), 1);
    assert_eq!(f1.hunks[0].rows.len(), 2);

    let f2 = out
        .files
        .iter()
        .find(|f| f.path == Path::new("nested/deep/file.txt"))
        .unwrap();
    assert_eq!(f2.status, diffuse_parse::FileStatus::Untracked);
    assert_eq!(f2.hunks.len(), 1);
    assert_eq!(f2.hunks[0].rows.len(), 1);

    // 3. Pathspec filter
    let filtered = repo.untracked_files(&[OsString::from("nested/")]).unwrap();
    assert_eq!(filtered.files.len(), 1);
    assert_eq!(filtered.files[0].path, Path::new("nested/deep/file.txt"));
    assert!(filtered.skipped_binary.is_empty());
}

#[test]
fn test_repository_file_statuses_unstaged_staged_and_range() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();

    let repo = crate::testing::init_repo(dir).unwrap();
    let c1 = crate::testing::commit_files(
        &repo,
        "initial commit",
        &[
            ("file1.txt", "hello 1\n"),
            ("file2.txt", "hello 2\n"),
            ("file3.txt", "hello 3\n"),
        ],
    )
    .unwrap()
    .to_string();

    // 1. Unstaged changes in working tree:
    // Modify file1.txt, delete file2.txt
    fs::write(dir.join("file1.txt"), "hello 1 modified\n").unwrap();
    fs::remove_file(dir.join("file2.txt")).unwrap();

    let statuses = repo.file_statuses(&GitCompare::Worktree, &[]).unwrap();
    let f1 = statuses
        .iter()
        .find(|s| s.path == Path::new("file1.txt"))
        .expect("file1.txt status");
    assert_eq!(f1.status, diffuse_parse::FileStatus::Modified);

    let f2 = statuses
        .iter()
        .find(|s| s.path == Path::new("file2.txt"))
        .expect("file2.txt status");
    assert_eq!(f2.status, diffuse_parse::FileStatus::Deleted);

    // 2. Stage changes:
    // Restore file2.txt, stage file1.txt, add added.txt, git mv file3.txt ->
    // renamed3.txt
    crate::mutation::discard_file(&repo, "file2.txt").unwrap();
    crate::mutation::stage_file(&repo, "file1.txt").unwrap();
    fs::write(dir.join("added.txt"), "brand new\n").unwrap();
    crate::mutation::stage_file(&repo, "added.txt").unwrap();
    fs::rename(dir.join("file3.txt"), dir.join("renamed3.txt")).unwrap();
    crate::mutation::stage_file(&repo, "file3.txt").unwrap();
    crate::mutation::stage_file(&repo, "renamed3.txt").unwrap();

    let staged_statuses = repo.file_statuses(&GitCompare::Staged, &[]).unwrap();

    let sf1 = staged_statuses
        .iter()
        .find(|s| s.path == Path::new("file1.txt"))
        .expect("file1.txt staged");
    assert_eq!(sf1.status, diffuse_parse::FileStatus::Modified);

    let s_add = staged_statuses
        .iter()
        .find(|s| s.path == Path::new("added.txt"))
        .expect("added.txt staged");
    assert_eq!(s_add.status, diffuse_parse::FileStatus::Added);

    let s_ren = staged_statuses
        .iter()
        .find(|s| s.path == Path::new("renamed3.txt"))
        .expect("renamed3.txt staged");
    assert_eq!(s_ren.status, diffuse_parse::FileStatus::Renamed);
    assert_eq!(s_ren.old_path.as_deref(), Some(Path::new("file3.txt")));

    // 3. Commit staged changes to c2 and test commit range
    let c2 = crate::testing::commit_index(&repo, "commit c2")
        .unwrap()
        .to_string();

    let range_cmp = GitCompare::Range {
        range: RevisionRange(c1.clone(), c2.clone()),
        raw: vec![],
    };
    let range_statuses = repo.file_statuses(&range_cmp, &[]).unwrap();
    assert_eq!(range_statuses.len(), 3);
    assert!(range_statuses.iter().any(|s| {
        s.path == Path::new("file1.txt") && s.status == diffuse_parse::FileStatus::Modified
    }));
    assert!(range_statuses.iter().any(|s| {
        s.path == Path::new("added.txt") && s.status == diffuse_parse::FileStatus::Added
    }));
    assert!(range_statuses.iter().any(|s| {
        s.path == Path::new("renamed3.txt")
            && s.status == diffuse_parse::FileStatus::Renamed
            && s.old_path.as_deref() == Some(Path::new("file3.txt"))
    }));
}

/// Moving files between directories must report the file renames only: the
/// tree-level `Rewrite` that `gix` synthesizes for the moved directory pair
/// is a directory entry, not a file diff, and is filtered like every other
/// tree entry.
#[test]
fn test_range_status_omits_directory_rewrites() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();

    let repo = crate::testing::init_repo(dir).unwrap();
    let c1 = crate::testing::commit_files(
        &repo,
        "initial",
        &[
            ("old/pkg/one.txt", "alpha\nbeta\ngamma\n"),
            ("old/pkg/two.txt", "delta\nepsilon\nzeta\n"),
        ],
    )
    .unwrap()
    .to_string();

    for rel in ["old/pkg/one.txt", "old/pkg/two.txt"] {
        fs::remove_file(dir.join(rel)).unwrap();
        crate::mutation::stage_file(&repo, rel).unwrap();
    }
    fs::create_dir_all(dir.join("new/pkg")).unwrap();
    for (rel, content) in [
        ("new/pkg/one.txt", "alpha\nbeta\ngamma\n"),
        ("new/pkg/two.txt", "delta\nepsilon\nzeta\n"),
        ("new/pkg/three.txt", "eta\ntheta\niota\n"),
    ] {
        fs::write(dir.join(rel), content).unwrap();
        crate::mutation::stage_file(&repo, rel).unwrap();
    }
    let c2 = crate::testing::commit_index(&repo, "move directory")
        .unwrap()
        .to_string();

    let statuses = repo
        .status_commit_range(&c1, &c2, &[])
        .expect("range status");

    let mut summary: Vec<(String, Option<String>, diffuse_parse::FileStatus)> = statuses
        .iter()
        .map(|s| {
            (
                s.path.to_string_lossy().into_owned(),
                s.old_path
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned()),
                s.status,
            )
        })
        .collect();
    summary.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        summary,
        vec![
            (
                "new/pkg/one.txt".to_string(),
                Some("old/pkg/one.txt".to_string()),
                diffuse_parse::FileStatus::Renamed
            ),
            (
                "new/pkg/three.txt".to_string(),
                None,
                diffuse_parse::FileStatus::Added
            ),
            (
                "new/pkg/two.txt".to_string(),
                Some("old/pkg/two.txt".to_string()),
                diffuse_parse::FileStatus::Renamed
            ),
        ],
        "directory-level rewrites must not surface as file entries"
    );
}

#[test]
fn test_range_status_rename_exact_and_fuzzy_parity_with_gix() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();

    let repo = crate::testing::init_repo(dir).unwrap();

    // Base lines for fuzzy rename / tie-break tests
    let base_ten = (1..=10)
        .map(|i| format!("common line number {i:02} for similarity\n"))
        .collect::<String>();
    let fuzzy_80 = base_ten
        .replace("number 09", "changed 09")
        .replace("number 10", "changed 10");
    let low_base = (1..=10)
        .map(|i| format!("low base line number {i:02} for threshold test\n"))
        .collect::<String>();
    let low_sim = (1..=10)
        .map(|i| {
            if i <= 2 {
                format!("low base line number {i:02} for threshold test\n")
            } else {
                format!("completely unrelated replacement content line {i:02}\n")
            }
        })
        .collect::<String>();

    let tie_base = (1..=8)
        .map(|i| format!("tiebreak shared content line {i}\n"))
        .collect::<String>();
    let tie_dst = tie_base.replace("line 8", "line 8 edited");

    let greedy_src = (1..=8)
        .map(|i| format!("greedy single source content line {i}\n"))
        .collect::<String>();
    let greedy_dst_1 = greedy_src.replace("line 7", "line 7 mod A");
    let greedy_dst_2 = greedy_src.replace("line 8", "line 8 mod B");

    let bin_exact: Vec<u8> = b"BIN\x00EXACT\x00PAYLOAD\x001234567890".to_vec();
    let bin_old: Vec<u8> = b"BIN\x00MOD\x00PAYLOAD\x00AAAAAAAAAAAA".to_vec();
    let bin_new: Vec<u8> = b"BIN\x00MOD\x00PAYLOAD\x00AAAAAAAAAAB".to_vec();

    // Commit 1: write text + binary + symlink entries directly into the index
    let files_c1: &[(&str, &[u8])] = &[
        (
            "exact_a/dup.txt",
            b"identical payload for basename tiebreak\n",
        ),
        (
            "exact_a/keep.txt",
            b"anchor so exact_a is not an exact-tree dir rename\n",
        ),
        (
            "exact_b/other.txt",
            b"identical payload for basename tiebreak\n",
        ),
        ("fuzzy/src.rs", base_ten.as_bytes()),
        ("low/src.rs", low_base.as_bytes()),
        ("tie_a/target.rs", tie_base.as_bytes()),
        ("tie_b/other.rs", tie_base.as_bytes()),
        ("greedy/only.rs", greedy_src.as_bytes()),
        ("empty/old.txt", b""),
        ("bin/exact_old.bin", &bin_exact),
        ("bin/mod_old.bin", &bin_old),
        ("keep/modified.rs", b"fn a() {}\n"),
    ];
    for (rel, bytes) in files_c1 {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, bytes).unwrap();
        crate::mutation::stage_file(&repo, rel).unwrap();
    }
    let c1 = crate::testing::commit_index(&repo, "c1")
        .unwrap()
        .to_string();

    // Commit 2: delete old files, create renamed/added/modified files
    for rel in [
        "exact_a/dup.txt",
        "exact_b/other.txt",
        "fuzzy/src.rs",
        "low/src.rs",
        "tie_a/target.rs",
        "tie_b/other.rs",
        "greedy/only.rs",
        "empty/old.txt",
        "bin/exact_old.bin",
        "bin/mod_old.bin",
    ] {
        fs::remove_file(dir.join(rel)).unwrap();
        crate::mutation::stage_file(&repo, rel).unwrap();
    }
    let files_c2: &[(&str, &[u8])] = &[
        (
            "exact_dst/dup.txt",
            b"identical payload for basename tiebreak\n",
        ),
        (
            "exact_dst/extra.txt",
            b"anchor so exact_dst is not an exact-tree dir rename\n",
        ),
        ("fuzzy/dst.rs", fuzzy_80.as_bytes()),
        ("low/dst.rs", low_sim.as_bytes()),
        ("tie_dst/target.rs", tie_dst.as_bytes()),
        ("greedy/dst_1.rs", greedy_dst_1.as_bytes()),
        ("greedy/dst_2.rs", greedy_dst_2.as_bytes()),
        ("empty/new.txt", b""),
        ("bin/exact_new.bin", &bin_exact),
        ("bin/mod_new.bin", &bin_new),
        ("keep/modified.rs", b"fn a() { let x = 1; }\n"),
    ];
    for (rel, bytes) in files_c2 {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, bytes).unwrap();
        crate::mutation::stage_file(&repo, rel).unwrap();
    }
    let c2 = crate::testing::commit_index(&repo, "c2")
        .unwrap()
        .to_string();

    let statuses = repo.status_commit_range(&c1, &c2, &[]).unwrap();

    // Parity against gix built-in diff_tree_to_tree (with tree entries
    // filtered)
    let raw = repo.raw();
    let t1 = raw
        .rev_parse_single(c1.as_str())
        .unwrap()
        .object()
        .unwrap()
        .peel_to_tree()
        .unwrap();
    let t2 = raw
        .rev_parse_single(c2.as_str())
        .unwrap()
        .object()
        .unwrap()
        .peel_to_tree()
        .unwrap();
    let gix_changes = raw.diff_tree_to_tree(Some(&t1), Some(&t2), None).unwrap();
    let expected: Vec<(String, Option<String>, diffuse_parse::FileStatus)> = gix_changes
        .into_iter()
        .filter_map(|c| match c {
            gix::object::tree::diff::ChangeDetached::Addition {
                location,
                entry_mode,
                ..
            } if !entry_mode.is_tree() => {
                Some((location.to_string(), None, diffuse_parse::FileStatus::Added))
            }
            gix::object::tree::diff::ChangeDetached::Deletion {
                location,
                entry_mode,
                ..
            } if !entry_mode.is_tree() => Some((
                location.to_string(),
                None,
                diffuse_parse::FileStatus::Deleted,
            )),
            gix::object::tree::diff::ChangeDetached::Modification {
                location,
                entry_mode,
                previous_entry_mode,
                ..
            } if !entry_mode.is_tree() && !previous_entry_mode.is_tree() => Some((
                location.to_string(),
                None,
                diffuse_parse::FileStatus::Modified,
            )),
            gix::object::tree::diff::ChangeDetached::Rewrite {
                source_location,
                location,
                entry_mode,
                ..
            } if !entry_mode.is_tree() => Some((
                location.to_string(),
                Some(source_location.to_string()),
                diffuse_parse::FileStatus::Renamed,
            )),
            _ => None,
        })
        .collect();
    let actual: Vec<(String, Option<String>, diffuse_parse::FileStatus)> = statuses
        .iter()
        .map(|s| {
            (
                s.path.to_string_lossy().into_owned(),
                s.old_path
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned()),
                s.status,
            )
        })
        .collect();
    assert_eq!(
        actual, expected,
        "exact ordering and rename pairing must match gix"
    );

    // Verify specific semantic expectations
    assert!(actual.contains(&(
        "exact_dst/dup.txt".into(),
        Some("exact_a/dup.txt".into()),
        diffuse_parse::FileStatus::Renamed
    )));
    assert!(actual.contains(&(
        "fuzzy/dst.rs".into(),
        Some("fuzzy/src.rs".into()),
        diffuse_parse::FileStatus::Renamed
    )));
    assert!(actual.contains(&("low/dst.rs".into(), None, diffuse_parse::FileStatus::Added)));
    assert!(actual.contains(&(
        "tie_dst/target.rs".into(),
        Some("tie_a/target.rs".into()),
        diffuse_parse::FileStatus::Renamed
    )));
    assert!(actual.contains(&(
        "empty/new.txt".into(),
        None,
        diffuse_parse::FileStatus::Added
    )));
    assert!(actual.contains(&(
        "empty/old.txt".into(),
        None,
        diffuse_parse::FileStatus::Deleted
    )));
    assert!(actual.contains(&(
        "bin/exact_new.bin".into(),
        Some("bin/exact_old.bin".into()),
        diffuse_parse::FileStatus::Renamed
    )));
    assert!(actual.contains(&(
        "bin/mod_new.bin".into(),
        None,
        diffuse_parse::FileStatus::Added
    )));
    assert!(actual.contains(&(
        "bin/mod_old.bin".into(),
        None,
        diffuse_parse::FileStatus::Deleted
    )));

    // Pathspec filtering still matches either old_path or path on renames
    let filtered = repo
        .status_commit_range(&c1, &c2, &[OsString::from("fuzzy/src.rs")])
        .unwrap();
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].path, Path::new("fuzzy/dst.rs"));
    assert_eq!(
        filtered[0].old_path.as_deref(),
        Some(Path::new("fuzzy/src.rs"))
    );
}

#[test]
fn test_range_status_respects_diff_renames_config_and_limit() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();

    let repo = crate::testing::init_repo(dir).unwrap();
    let content_a = (1..=10)
        .map(|i| format!("alpha content line {i:02}\n"))
        .collect::<String>();
    let content_b = (1..=10)
        .map(|i| format!("beta content line {i:02}\n"))
        .collect::<String>();
    let c1 = crate::testing::commit_files(
        &repo,
        "c1",
        &[
            ("exact_old.rs", "exact identical content\n"),
            ("fuzzy_a_old.rs", &content_a),
            ("fuzzy_b_old.rs", &content_b),
        ],
    )
    .unwrap()
    .to_string();

    for rel in ["exact_old.rs", "fuzzy_a_old.rs", "fuzzy_b_old.rs"] {
        fs::remove_file(dir.join(rel)).unwrap();
        crate::mutation::stage_file(&repo, rel).unwrap();
    }
    let c2 = crate::testing::commit_files(
        &repo,
        "c2",
        &[
            ("exact_new.rs", "exact identical content\n"),
            ("fuzzy_a_new.rs", &content_a.replace("09", "99")),
            ("fuzzy_b_new.rs", &content_b.replace("09", "99")),
        ],
    )
    .unwrap()
    .to_string();

    let config_path = dir.join(".git/config");
    let orig_config = fs::read_to_string(&config_path).unwrap();

    // 1. diff.renames = false disables both exact and fuzzy renames
    fs::write(
        &config_path,
        format!("{orig_config}[diff]\n\trenames = false\n"),
    )
    .unwrap();
    let repo_disabled = Repository::open(dir).unwrap();
    let st_disabled = repo_disabled.status_commit_range(&c1, &c2, &[]).unwrap();
    assert!(
        st_disabled
            .iter()
            .all(|s| s.status != diffuse_parse::FileStatus::Renamed),
        "diff.renames=false must disable rename detection"
    );

    // 2. diff.renameLimit = 1 keeps exact-OID renames but skips 2x2 fuzzy pass
    fs::write(
        &config_path,
        format!("{orig_config}[diff]\n\trenames = true\n\trenameLimit = 1\n"),
    )
    .unwrap();
    let repo_limited = Repository::open(dir).unwrap();
    let st_limited = repo_limited.status_commit_range(&c1, &c2, &[]).unwrap();
    let renamed: Vec<&Path> = st_limited
        .iter()
        .filter(|s| s.status == diffuse_parse::FileStatus::Renamed)
        .map(|s| s.path.as_path())
        .collect();
    assert_eq!(renamed, vec![Path::new("exact_new.rs")]);

    // 3. diff.renames = copies delegates to gix copy tracking cleanly
    fs::write(
        &config_path,
        format!("{orig_config}[diff]\n\trenames = copies\n"),
    )
    .unwrap();
    let repo_copies = Repository::open(dir).unwrap();
    let st_copies = repo_copies.status_commit_range(&c1, &c2, &[]).unwrap();
    assert!(st_copies.iter().any(|s| {
        s.path == Path::new("exact_new.rs") && s.status == diffuse_parse::FileStatus::Renamed
    }));
}

#[test]
fn test_diff_text_identical() {
    let text = "fn foo() {\n    println!(\"hello\");\n}\n";
    let (hunks, patch) =
        crate::diff::diff_text(text, text, 3, crate::diff::WhitespaceMode::TrimEquality);
    assert!(hunks.is_empty());
    assert!(patch.is_empty());
}

#[test]
fn test_diff_text_trim_equality_leading_trailing() {
    let old = "fn foo() {\n    let a = 1;\n    let b = 2;\n}\n";
    let new = "fn foo() {\n        let a = 1;\n        let b = 2;\n}\n";

    // Exact mode catches indentation difference
    let (exact_hunks, exact_patch) =
        crate::diff::diff_text(old, new, 3, crate::diff::WhitespaceMode::Exact);
    assert_eq!(exact_hunks.len(), 1);
    assert!(exact_patch.contains("-    let a = 1;"));
    assert!(exact_patch.contains("+        let a = 1;"));

    // TrimEquality mode treats re-indented lines as equivalent (0 hunks)
    let (trim_hunks, trim_patch) =
        crate::diff::diff_text(old, new, 3, crate::diff::WhitespaceMode::TrimEquality);
    assert!(trim_hunks.is_empty());
    assert!(trim_patch.is_empty());
}

#[test]
fn test_diff_text_trim_equality_internal_whitespace_preserved() {
    let old = "let a = 1;\n";
    let new = "let  a = 1;\n";

    // Internal whitespace differences are preserved under TrimEquality
    let (hunks, patch) =
        crate::diff::diff_text(old, new, 3, crate::diff::WhitespaceMode::TrimEquality);
    assert_eq!(hunks.len(), 1);
    assert!(patch.contains("-let a = 1;\n"));
    assert!(patch.contains("+let  a = 1;\n"));
}

#[test]
fn test_diff_text_structure_and_context() {
    let old = "c1\nc2\nold_mid\nc3\nc4\n";
    let new = "c1\nc2\nnew_mid\nc3\nc4\n";

    let (hunks, patch) =
        crate::diff::diff_text(old, new, 2, crate::diff::WhitespaceMode::TrimEquality);
    assert_eq!(hunks.len(), 1);
    let h = &hunks[0];
    assert_eq!(h.old_start, 1);
    assert_eq!(h.old_count, 5);
    assert_eq!(h.new_start, 1);
    assert_eq!(h.new_count, 5);
    assert_eq!(h.rows.len(), 6); // c1, c2, -old_mid, +new_mid, c3, c4

    assert!(
        matches!(&h.rows[0], diffuse_parse::Row::Ctx { line: c, .. } if c.old_pos == 1 && c.new_pos == 1 && c.text == "c1")
    );
    assert!(
        matches!(&h.rows[1], diffuse_parse::Row::Ctx { line: c, .. } if c.old_pos == 2 && c.new_pos == 2 && c.text == "c2")
    );
    assert!(
        matches!(&h.rows[2], diffuse_parse::Row::Del { line: d, .. } if d.num == 3 && d.text == "old_mid")
    );
    assert!(
        matches!(&h.rows[3], diffuse_parse::Row::Add { line: a, .. } if a.num == 3 && a.text == "new_mid")
    );
    assert!(
        matches!(&h.rows[4], diffuse_parse::Row::Ctx { line: c, .. } if c.old_pos == 4 && c.new_pos == 4 && c.text == "c3")
    );
    assert!(
        matches!(&h.rows[5], diffuse_parse::Row::Ctx { line: c, .. } if c.old_pos == 5 && c.new_pos == 5 && c.text == "c4")
    );

    assert!(patch.starts_with("@@ -1,5 +1,5 @@\n"));
}

#[test]
fn test_generate_file_diff_scenarios() {
    use crate::diff::{FileDiffParams, WhitespaceMode, generate_file_diff};
    use diffuse_parse::FileStatus;

    // 1. Added text file
    let added = generate_file_diff(FileDiffParams {
        path: Path::new("added.rs"),
        old_path: None,
        old_bytes: None,
        new_bytes: Some(b"fn new_func() {}\n"),
        status: FileStatus::Added,
        old_mode: None,
        new_mode: Some("100644"),
        is_binary: false,
        context: 3,
        mode: WhitespaceMode::TrimEquality,
    });
    assert_eq!(added.file.status, FileStatus::Added);
    assert_eq!(added.file.hunks.len(), 1);
    assert!(
        added
            .patch
            .contains("new file mode 100644\n--- /dev/null\n+++ b/added.rs\n")
    );
    assert!(added.patch.contains("+fn new_func() {}\n"));

    // 2. Deleted text file
    let deleted = generate_file_diff(FileDiffParams {
        path: Path::new("deleted.rs"),
        old_path: None,
        old_bytes: Some(b"fn old_func() {}\n"),
        new_bytes: None,
        status: FileStatus::Deleted,
        old_mode: Some("100644"),
        new_mode: None,
        is_binary: false,
        context: 3,
        mode: WhitespaceMode::TrimEquality,
    });
    assert_eq!(deleted.file.status, FileStatus::Deleted);
    assert_eq!(deleted.file.hunks.len(), 1);
    assert!(
        deleted
            .patch
            .contains("deleted file mode 100644\n--- a/deleted.rs\n+++ /dev/null\n")
    );
    assert!(deleted.patch.contains("-fn old_func() {}\n"));

    // 3. Renamed file
    let renamed = generate_file_diff(FileDiffParams {
        path: Path::new("new_name.rs"),
        old_path: Some(Path::new("old_name.rs")),
        old_bytes: Some(b"same content\n"),
        new_bytes: Some(b"same content\n"),
        status: FileStatus::Renamed,
        old_mode: Some("100644"),
        new_mode: Some("100644"),
        is_binary: false,
        context: 3,
        mode: WhitespaceMode::TrimEquality,
    });
    assert_eq!(renamed.file.status, FileStatus::Renamed);
    assert_eq!(
        renamed.file.old_path.as_deref(),
        Some(Path::new("old_name.rs"))
    );
    assert!(renamed.file.hunks.is_empty());
    assert!(
        renamed
            .patch
            .contains("rename from old_name.rs\nrename to new_name.rs\n")
    );

    // 4. Binary file
    let binary = generate_file_diff(FileDiffParams {
        path: Path::new("image.png"),
        old_path: None,
        old_bytes: Some(b"\0\0PNG"),
        new_bytes: Some(b"\0\0PNG2"),
        status: FileStatus::Modified,
        old_mode: Some("100644"),
        new_mode: Some("100644"),
        is_binary: true,
        context: 3,
        mode: WhitespaceMode::TrimEquality,
    });
    assert!(binary.file.is_binary);
    assert!(binary.file.hunks.is_empty());
    assert!(
        binary
            .patch
            .contains("Binary files a/image.png and b/image.png differ\n")
    );
}

#[test]
fn test_diff_repository_unstaged_staged_and_range() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();

    let repo = crate::testing::init_repo(dir).unwrap();
    crate::testing::commit_files(
        &repo,
        "initial commit",
        &[
            ("file1.txt", "line1\nline2\nline3\n"),
            ("file2.txt", "hello world\n"),
        ],
    )
    .unwrap();

    // Modify file1: change line2 to line2_mod
    std::fs::write(dir.join("file1.txt"), "line1\nline2_mod\nline3\n").unwrap();
    // Untracked file
    std::fs::write(dir.join("untracked.txt"), "new content\n").unwrap();

    let res = crate::diff::diff_repository(
        &repo,
        &GitCompare::Worktree,
        &[],
        3,
        crate::diff::WhitespaceMode::TrimEquality,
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
    let repo = crate::testing::init_repo(dir.path()).unwrap();
    crate::testing::commit_files(&repo, "init", &[("a.txt", "one\ntwo\n")]).unwrap();
    std::fs::write(dir.path().join("a.txt"), "one\ntwo\nthree\n").unwrap();
    std::fs::write(dir.path().join("b.txt"), "hello\nworld\n").unwrap();

    let res = crate::diff::diff_repository(
        &repo,
        &GitCompare::Worktree,
        &[],
        3,
        crate::diff::WhitespaceMode::TrimEquality,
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
    let sub_repo = crate::testing::init_repo(sub.path()).unwrap();
    let sub_c1 = crate::testing::commit_files(
        &sub_repo,
        "sub commit 1",
        &[("sub_file.txt", "hello sub\n")],
    )
    .unwrap();

    // Initialize parent repo with submodule gitlink
    let parent_repo = crate::testing::init_repo(parent.path()).unwrap();
    crate::testing::commit_tree_entries(
        &parent_repo,
        "add submodule",
        &[("my_sub", gix::object::tree::EntryKind::Commit, sub_c1)],
    )
    .unwrap();

    // Make second commit in submodule
    let sub_c2 = crate::testing::commit_files(
        &sub_repo,
        "sub commit 2",
        &[("sub_file.txt", "hello sub v2\n")],
    )
    .unwrap();

    // Bump parent submodule pointer
    crate::testing::commit_tree_entries(
        &parent_repo,
        "bump submodule",
        &[("my_sub", gix::object::tree::EntryKind::Commit, sub_c2)],
    )
    .unwrap();

    let repo = Repository::open(parent.path()).unwrap();
    let cmp = GitCompare::Range {
        range: crate::types::RevisionRange("HEAD~1".to_string(), "HEAD".to_string()),
        raw: vec!["HEAD~1..HEAD".to_string()],
    };

    let res = crate::diff::diff_repository(
        &repo,
        &cmp,
        &[],
        3,
        crate::diff::WhitespaceMode::TrimEquality,
    )
    .unwrap();
    assert_eq!(res.files.len(), 1);
    let sub_file = &res.files[0];
    assert_eq!(sub_file.path, Path::new("my_sub"));
    assert!(!sub_file.hunks.is_empty());
    assert!(!sub_file.raw_hunks.is_empty());
    assert!(res.diff.contains("Subproject commit"));
}

#[test]
fn test_trim_equality_preserves_indentation() {
    let old = "\
fn outer() {
    fn inner() {
        // level 2
    }
}
fn other() {
    let x = 1;
}
";
    let new = "\
fn outer() {
    fn inner() {
        // level 2 modified
    }
}
fn other() {
    let x = 2;
}
";
    let (hunks, patch) =
        crate::diff::diff_text(old, new, 3, crate::diff::WhitespaceMode::TrimEquality);
    assert!(!hunks.is_empty());
    // Verify that the indentation of closing braces at different indentation
    // levels is preserved accurately without interning bleed. In a unified
    // diff, context lines are prefixed with ' ', so 4 leading spaces becomes 5
    // leading spaces.
    assert!(patch.contains("     }\n }\n"));
    for hunk in &hunks {
        for row in &hunk.rows {
            if row.text().trim() == "}" {
                // Must be either "    }" (4 spaces) or "}" (0 spaces), not
                // corrupted
                assert!(row.text() == "    }" || row.text() == "}");
            }
        }
    }
}

#[test]
fn test_mutation_apply_hunk_forward_and_reverse() {
    let old = "fn main() {\n    let a = 1;\n    let b = 2;\n}\n";
    let new = "fn main() {\n    let a = 10;\n    let b = 2;\n}\n";
    let (hunks, _) = crate::diff::diff_text(old, new, 3, crate::diff::WhitespaceMode::Exact);
    assert_eq!(hunks.len(), 1);

    // Forward application to old buffer produces new buffer:
    let applied = crate::mutation::apply_hunk_to_buffer(old.as_bytes(), &hunks[0], false).unwrap();
    assert_eq!(String::from_utf8(applied).unwrap(), new);

    // Reverse application to new buffer restores old buffer:
    let reverted = crate::mutation::apply_hunk_to_buffer(new.as_bytes(), &hunks[0], true).unwrap();
    assert_eq!(String::from_utf8(reverted).unwrap(), old);
}

#[test]
fn test_mutation_stage_and_unstage_flow() {
    let dir = tempfile::tempdir().unwrap();
    let repo = crate::testing::init_repo(dir.path()).unwrap();
    let base_code = "\
fn one() {}
// padding 1
// padding 2
// padding 3
// padding 4
// padding 5
// padding 6
// padding 7
// padding 8
// padding 9
// padding 10
fn two() {}
";
    crate::testing::commit_files(&repo, "init", &[("code.rs", base_code)]).unwrap();

    // Modify code.rs: two separate functions modified
    let mod_code = "\
fn one() {
    println!(\"one\");
}
// padding 1
// padding 2
// padding 3
// padding 4
// padding 5
// padding 6
// padding 7
// padding 8
// padding 9
// padding 10
fn two() {
    println!(\"two\");
}
";
    std::fs::write(dir.path().join("code.rs"), mod_code).unwrap();

    let repo = Repository::open(dir.path()).unwrap();

    // Generate diff between index and worktree
    let res = crate::diff::diff_repository(
        &repo,
        &GitCompare::Worktree,
        &[],
        0,
        crate::diff::WhitespaceMode::Exact,
    )
    .unwrap();
    assert_eq!(res.files.len(), 1);
    let f = &res.files[0];
    assert_eq!(f.hunks.len(), 2);

    // 1. Stage only hunk 0
    crate::mutation::stage_hunk(&repo, "code.rs", &f.hunks[0]).unwrap();

    // Verify index now contains hunk 0 applied, but NOT hunk 1
    let index_blob = repo.load_index_blob("code.rs").unwrap();
    let index_text = String::from_utf8(index_blob.data).unwrap();
    assert!(index_text.contains("println!(\"one\");"));
    assert!(!index_text.contains("println!(\"two\");"));

    // 2. Unstage hunk 0 back
    crate::mutation::unstage_hunk(&repo, "code.rs", &f.hunks[0]).unwrap();
    let index_blob = repo.load_index_blob("code.rs").unwrap();
    let index_text = String::from_utf8(index_blob.data).unwrap();
    assert_eq!(index_text, base_code);

    // 3. Stage whole file
    crate::mutation::stage_file(&repo, "code.rs").unwrap();
    let index_blob = repo.load_index_blob("code.rs").unwrap();
    let index_text = String::from_utf8(index_blob.data).unwrap();
    assert!(index_text.contains("println!(\"one\");"));
    assert!(index_text.contains("println!(\"two\");"));

    // 4. Unstage whole file
    crate::mutation::unstage_file(&repo, "code.rs").unwrap();
    let index_blob = repo.load_index_blob("code.rs").unwrap();
    let index_text = String::from_utf8(index_blob.data).unwrap();
    assert_eq!(index_text, base_code);

    // 5. Discard hunk 0 from worktree
    let stash = crate::mutation::discard_hunk(&repo, "code.rs", &f.hunks[0]).unwrap();
    assert!(stash.is_some());
    let worktree_text = std::fs::read_to_string(dir.path().join("code.rs")).unwrap();
    assert!(!worktree_text.contains("println!(\"one\");"));
    assert!(worktree_text.contains("println!(\"two\");"));

    // 6. Discard whole file
    let stash2 = crate::mutation::discard_file(&repo, "code.rs").unwrap();
    assert!(stash2.is_some());
    let worktree_text = std::fs::read_to_string(dir.path().join("code.rs")).unwrap();
    assert_eq!(worktree_text, base_code);
}

#[test]
fn test_testing_fixtures_builder() {
    use crate::testing::{commit_files, create_branch, create_tag, delete_files, init_repo};

    let tmp = tempfile::tempdir().unwrap();
    let repo = init_repo(tmp.path()).expect("init_repo succeeds");

    // Commit 1: add two files
    let c1 = commit_files(
        &repo,
        "initial commit",
        &[("a.txt", "hello\n"), ("sub/b.txt", "world\n")],
    )
    .expect("commit 1 succeeds");

    assert_eq!(repo.head_commit_hash().unwrap(), c1.to_string());
    assert_eq!(repo.load_blob("HEAD", "a.txt").unwrap().data, b"hello\n");
    assert_eq!(
        repo.load_blob("HEAD", "sub/b.txt").unwrap().data,
        b"world\n"
    );

    // Create branch & tag at c1
    create_branch(&repo, "feature", c1).expect("create_branch succeeds");
    create_tag(&repo, "v1.0", c1).expect("create_tag succeeds");

    // Commit 2: update a.txt and add c.txt
    let c2 = commit_files(
        &repo,
        "second commit",
        &[("a.txt", "hello modified\n"), ("c.txt", "new file\n")],
    )
    .expect("commit 2 succeeds");

    assert_eq!(repo.head_commit_hash().unwrap(), c2.to_string());
    assert_eq!(repo.rev_to_full_hash("HEAD~1").unwrap(), c1.to_string());

    // Commit 3: delete sub/b.txt
    let c3 = delete_files(&repo, "delete b", &["sub/b.txt"]).expect("delete succeeds");
    assert_eq!(repo.head_commit_hash().unwrap(), c3.to_string());
    assert!(repo.load_blob("HEAD", "sub/b.txt").is_none());

    // Diff commit 1 to commit 2 natively
    let cmp = GitCompare::resolve(&repo, &[format!("{c1}..{c2}")], false);
    let res = crate::diff::diff_repository(&repo, &cmp, &[], 3, crate::diff::WhitespaceMode::Exact)
        .expect("diff succeeds");
    assert_eq!(res.files.len(), 2);
    let a_file = res
        .files
        .iter()
        .find(|f| f.path == Path::new("a.txt"))
        .unwrap();
    assert_eq!(a_file.status, diffuse_parse::FileStatus::Modified);
}

#[test]
fn test_is_single_commit_range() {
    use crate::testing::{commit_files, commit_index_with_parents, create_tag, init_repo};

    let tmp = tempfile::tempdir().unwrap();
    let repo = init_repo(tmp.path()).expect("init_repo succeeds");

    let c1 = commit_files(&repo, "c1", &[("a.txt", "1\n")]).expect("c1");
    create_tag(&repo, "v1.0", c1).expect("tag v1.0");
    let c2 = commit_files(&repo, "c2", &[("a.txt", "2\n")]).expect("c2");
    let c3 = commit_files(&repo, "c3", &[("a.txt", "3\n")]).expect("c3");

    // Exactly one commit
    assert!(repo.is_single_commit_range(&c1.to_string(), &c2.to_string()));
    assert!(repo.is_single_commit_range(&c2.to_string(), &c3.to_string()));
    assert!(repo.is_single_commit_range("HEAD~1", "HEAD"));
    assert!(repo.is_single_commit_range("HEAD~2", "HEAD~1"));
    assert!(repo.is_single_commit_range("v1.0", "HEAD~1"));
    assert!(repo.is_single_commit_range("HEAD~1", ""));

    // Multi-commit ranges (>= 2 commits)
    assert!(!repo.is_single_commit_range(&c1.to_string(), &c3.to_string()));
    assert!(!repo.is_single_commit_range("HEAD~2", "HEAD"));

    // Zero-commit ranges
    assert!(!repo.is_single_commit_range("HEAD", "HEAD"));
    assert!(!repo.is_single_commit_range(&c2.to_string(), &c2.to_string()));
    assert!(!repo.is_single_commit_range("", "HEAD"));

    // Root commit (c1 has 0 parents)
    assert!(!repo.is_single_commit_range("HEAD", &c1.to_string()));

    // Merge commit (has multiple parents)
    let merge_commit =
        commit_index_with_parents(&repo, "merge", &[c1, c2]).expect("create merge commit");
    assert!(!repo.is_single_commit_range(&c1.to_string(), &merge_commit.to_string()));
    assert!(!repo.is_single_commit_range(&c2.to_string(), &merge_commit.to_string()));

    // Invalid / unresolvable
    assert!(!repo.is_single_commit_range("no-such-ref", "HEAD"));
    assert!(!repo.is_single_commit_range("HEAD", "no-such-ref"));

    // Non-commit objects (e.g. blob)
    let blob = repo.load_blob("HEAD", "a.txt").expect("blob");
    assert!(!repo.is_single_commit_range(&blob.id, "HEAD"));
    assert!(!repo.is_single_commit_range("HEAD", &blob.id));

    // Test resolve_commit_range for single commit vs merge commit
    let s1 = &c1.to_string()[..7];
    let s2 = &c2.to_string()[..7];
    let s3 = &c3.to_string()[..7];
    let s_merge = &merge_commit.to_string()[..7];

    // Single commit range: c1..c2 displays c2^!
    assert_eq!(
        repo.resolve_commit_range(&[format!("{c1}..{c2}")]),
        Some(format!("{s2}^!"))
    );
    assert_eq!(
        repo.resolve_commit_range(&[c1.to_string(), c2.to_string()]),
        Some(format!("{s2}^!"))
    );

    // Multi-commit range: c1..c3 remains c1..c3
    assert_eq!(
        repo.resolve_commit_range(&[format!("{c1}..{c3}")]),
        Some(format!("{s1}..{s3}"))
    );

    // Merge commit ranges: c1..merge and c2..merge have > 1 parent so they stay
    // start..end
    assert_eq!(
        repo.resolve_commit_range(&[format!("{c1}..{merge_commit}")]),
        Some(format!("{s1}..{s_merge}"))
    );
    assert_eq!(
        repo.resolve_commit_range(&[format!("{c2}..{merge_commit}")]),
        Some(format!("{s2}..{s_merge}"))
    );

    // Explicit caret-exclamation on merge commit
    assert_eq!(
        repo.resolve_commit_range(&[format!("{merge_commit}^!")]),
        Some(format!("{s_merge}^!"))
    );
}

#[test]
fn test_notes_scope_resolution() {
    use crate::testing::{commit_files, init_repo};

    let tmp = tempfile::tempdir().unwrap();
    let repo = init_repo(tmp.path()).expect("init_repo succeeds");

    let c1 = commit_files(&repo, "c1", &[("a.txt", "1\n")]).expect("c1");
    let c2 = commit_files(&repo, "c2", &[("a.txt", "2\n")]).expect("c2");
    let c3 = commit_files(&repo, "c3", &[("a.txt", "3\n")]).expect("c3");

    // 1. Working tree: resolves to HEAD (c3)
    assert_eq!(repo.notes_commit(&[]), Some(c3.to_string()));

    // 2. Single-commit range c1..c2 (1 commit): resolves to c1 (parent of c2)
    assert_eq!(
        repo.notes_commit(&[format!("{c1}..{c2}")]),
        Some(c1.to_string())
    );

    // 3. Single-commit notation c2^!: resolves to c1 (parent of c2)
    assert_eq!(
        repo.notes_commit(&[format!("{c2}^!")]),
        Some(c1.to_string())
    );

    // 4. Multi-commit range c1..c3 (c2, c3): base c1, parent of tip c3 is c2 ->
    //    "c1..c2"
    assert_eq!(
        repo.notes_commit(&[format!("{c1}..{c3}")]),
        Some(format!("{c1}..{c2}"))
    );

    // 5. Single commit ref c1: resolves to c1
    assert_eq!(repo.notes_commit(&[c1.to_string()]), Some(c1.to_string()));

    // 6. Range c1.. (equivalent to c1..HEAD): base c1, parent of tip c3 (HEAD)
    //    is c2 -> "c1..c2"
    assert_eq!(
        repo.notes_commit(&[format!("{c1}..")]),
        Some(format!("{c1}..{c2}"))
    );
}

#[test]
fn test_repository_create_tag() {
    use crate::testing::{commit_files, init_repo};

    let tmp = tempfile::tempdir().unwrap();
    let repo = init_repo(tmp.path()).expect("init_repo succeeds");
    let c1 = commit_files(&repo, "c1", &[("a.txt", "1\n")]).expect("c1");
    let c2 = commit_files(&repo, "c2", &[("a.txt", "2\n")]).expect("c2");

    // Tag commit 1
    repo.create_tag("tag-c1", &c1.to_string())
        .expect("create tag-c1");
    assert_eq!(repo.rev_to_full_hash("tag-c1").unwrap(), c1.to_string());

    // Tag commit 2 (default HEAD)
    repo.create_tag("tag-head", "").expect("create tag-head");
    assert_eq!(repo.rev_to_full_hash("tag-head").unwrap(), c2.to_string());

    // Diff using tag^!
    let cmp = GitCompare::resolve(&repo, &["tag-head^!".to_string()], false);
    let res = crate::diff::diff_repository(&repo, &cmp, &[], 3, crate::diff::WhitespaceMode::Exact)
        .expect("diff with tag^!");
    assert_eq!(res.files.len(), 1);
    assert_eq!(res.files[0].path, Path::new("a.txt"));

    // Invalid target fails
    assert!(repo.create_tag("invalid", "no-such-ref").is_err());
}

#[test]
fn test_pathspecs_match_with_excludes() {
    use crate::status::pathspecs_match;

    // Empty pathspecs matches everything
    assert!(pathspecs_match("src/lib.rs", &[] as &[&str]));

    // Plain inclusion pattern
    let inc = vec!["src/".to_string()];
    assert!(pathspecs_match("src/lib.rs", &inc));
    assert!(pathspecs_match("src/sub/mod.rs", &inc));
    assert!(!pathspecs_match("tests/main.rs", &inc));

    // Plain exclusion pattern with :(exclude)
    let exc1 = vec![":(exclude)tests/golden".to_string()];
    assert!(pathspecs_match("src/lib.rs", &exc1));
    assert!(pathspecs_match("tests/unit.rs", &exc1));
    assert!(!pathspecs_match("tests/golden/patch.diff", &exc1));
    assert!(!pathspecs_match("tests/golden", &exc1));

    // Exclusion pattern with :!
    let exc2 = vec![":!tests/golden/".to_string()];
    assert!(pathspecs_match("src/lib.rs", &exc2));
    assert!(!pathspecs_match("tests/golden/patch.diff", &exc2));

    // Exclusion pattern with ^
    let exc3 = vec!["^tests/golden".to_string()];
    assert!(pathspecs_match("src/lib.rs", &exc3));
    assert!(!pathspecs_match("tests/golden/patch.diff", &exc3));

    // Combined include and exclude
    let combo = vec![
        "crates/".to_string(),
        ":(exclude)crates/ignored".to_string(),
    ];
    assert!(pathspecs_match("crates/diffuse/src/main.rs", &combo));
    assert!(!pathspecs_match("crates/ignored/file.rs", &combo));
    assert!(!pathspecs_match("README.md", &combo));
}

#[test]
fn test_resolve_commit_display_name() {
    use crate::testing::{commit_files, create_tag, init_repo};

    let tmp = tempfile::tempdir().unwrap();
    let repo = init_repo(tmp.path()).expect("init_repo succeeds");

    let c1 = commit_files(&repo, "c1", &[("a.txt", "1\n")]).expect("c1");
    create_tag(&repo, "v1.0", c1).expect("tag v1.0");

    let c2 = commit_files(&repo, "c2", &[("a.txt", "2\n")]).expect("c2");

    repo.raw()
        .reference(
            "refs/heads/scrollbar-grab-drag",
            c2,
            gix::refs::transaction::PreviousValue::Any,
            "create branch scrollbar-grab-drag",
        )
        .expect("create branch");

    let _c3 = commit_files(&repo, "c3", &[("a.txt", "3\n")]).expect("c3");

    // 1. Exact branch name
    assert_eq!(
        repo.resolve_commit_display_name("scrollbar-grab-drag"),
        Some("scrollbar-grab-drag".to_string())
    );

    // 2. Exact tag name
    assert_eq!(
        repo.resolve_commit_display_name("v1.0"),
        Some("v1.0".to_string())
    );

    // 3. HEAD (case-insensitive)
    assert_eq!(
        repo.resolve_commit_display_name("HEAD"),
        Some("HEAD".to_string())
    );
    assert_eq!(
        repo.resolve_commit_display_name("head"),
        Some("HEAD".to_string())
    );

    // 4. Commit hash falls back to 7-character short hash
    let s1 = &c1.to_string()[..7];
    let s2 = &c2.to_string()[..7];
    assert_eq!(
        repo.resolve_commit_display_name(&c1.to_string()),
        Some(s1.to_string())
    );
    assert_eq!(
        repo.resolve_commit_display_name(&c2.to_string()),
        Some(s2.to_string())
    );

    // 5. Test resolve_commit_range preserving symbolic branch/tag/HEAD names
    assert_eq!(
        repo.resolve_commit_range(&["scrollbar-grab-drag^!".to_string()]),
        Some("scrollbar-grab-drag^!".to_string())
    );
    assert_eq!(
        repo.resolve_commit_range(&["v1.0^!".to_string()]),
        Some("v1.0^!".to_string())
    );
    assert_eq!(
        repo.resolve_commit_range(&["HEAD^!".to_string()]),
        Some("HEAD^!".to_string())
    );
    assert_eq!(
        repo.resolve_commit_range(&["head^!".to_string()]),
        Some("HEAD^!".to_string())
    );

    // Single-commit range c1..scrollbar-grab-drag resolves to
    // scrollbar-grab-drag^!
    assert_eq!(
        repo.resolve_commit_range(&[format!("{c1}..scrollbar-grab-drag")]),
        Some("scrollbar-grab-drag^!".to_string())
    );
    assert_eq!(
        repo.resolve_commit_range(&[c1.to_string(), "scrollbar-grab-drag".to_string()]),
        Some("scrollbar-grab-drag^!".to_string())
    );

    // Single-commit range HEAD~1..HEAD resolves to HEAD^!
    assert_eq!(
        repo.resolve_commit_range(&["HEAD~1..HEAD".to_string()]),
        Some("HEAD^!".to_string())
    );

    // Single-commit range c1..c2 with commit hashes displays short hash ^!
    assert_eq!(
        repo.resolve_commit_range(&[format!("{c1}..{c2}")]),
        Some(format!("{s2}^!"))
    );
}

#[test]
fn test_stream_repository_diffs_matches_diff_repository() {
    use crate::testing::{commit_files, init_repo};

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
    let full = crate::diff::diff_repository(
        &repo,
        &range_cmp,
        &[],
        3,
        crate::diff::WhitespaceMode::Exact,
    )
    .expect("diff_repository");
    let mut streamed = Vec::new();
    let summary = crate::diff::stream_repository_diffs(
        &repo,
        &range_cmp,
        &[],
        3,
        crate::diff::WhitespaceMode::Exact,
        |item| streamed.push(item),
    )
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
    std::fs::write(tmp.path().join("a.rs"), "fn a() -> i32 { 99 }\n").unwrap();
    std::fs::write(tmp.path().join("untracked.txt"), "hello\nworld\n").unwrap();
    std::fs::write(tmp.path().join("bin.dat"), b"\x00\x01\x02\x03").unwrap();

    let full_wt = crate::diff::diff_repository(
        &repo,
        &GitCompare::Worktree,
        &[],
        3,
        crate::diff::WhitespaceMode::Exact,
    )
    .expect("diff_repository worktree");
    let mut streamed_wt = Vec::new();
    let summary_wt = crate::diff::stream_repository_diffs(
        &repo,
        &GitCompare::Worktree,
        &[],
        3,
        crate::diff::WhitespaceMode::Exact,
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
fn test_pathspec_candidates_staged_and_single_rev_worktree() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = crate::testing::init_repo(tmp.path()).unwrap();
    let c1 = crate::testing::commit_files(
        &repo,
        "c1",
        &[("keep.rs", "fn keep() {}\n"), ("base.rs", "fn v1() {}\n")],
    )
    .unwrap();
    crate::testing::create_tag(&repo, "base-tag", c1).unwrap();
    crate::testing::commit_files(&repo, "c2", &[("base.rs", "fn v2() {}\n")]).unwrap();

    // Stage a modification to keep.rs.
    std::fs::write(tmp.path().join("keep.rs"), "fn keep_staged() {}\n").unwrap();
    crate::stage_file(&repo, "keep.rs").unwrap();

    let staged_cand = repo.pathspec_candidates(&GitCompare::Staged).unwrap();
    assert_eq!(staged_cand.changed, vec!["keep.rs"]);
    assert_eq!(staged_cand.unchanged, vec!["base.rs"]);

    // Single-rev vs working tree (`diffuse base-tag -- <TAB>`) marks both the
    // committed change since base-tag (`base.rs`) and staged change
    // (`keep.rs`).
    let single_rev_cmp = GitCompare::RevToWorktree {
        base: "base-tag".to_string(),
    };
    let single_cand = repo.pathspec_candidates(&single_rev_cmp).unwrap();
    assert_eq!(single_cand.changed, vec!["base.rs", "keep.rs"]);
    assert!(single_cand.unchanged.is_empty());

    // Add an untracked file and an unstaged edit on a clean file; single-rev
    // vs index (`diffuse --staged base-tag -- <TAB>`) must exclude both.
    std::fs::write(tmp.path().join("untracked.rs"), "fn u() {}\n").unwrap();
    let single_rev_idx = GitCompare::RevToIndex {
        base: "base-tag".to_string(),
    };
    let single_idx_cand = repo.pathspec_candidates(&single_rev_idx).unwrap();
    assert_eq!(single_idx_cand.changed, vec!["base.rs", "keep.rs"]);
    assert!(single_idx_cand.unchanged.is_empty());
}

#[test]
fn test_git_compare_modes_and_pathspec_exists() {
    use crate::testing::{commit_files, create_tag, delete_files, init_repo};

    let tmp = tempfile::tempdir().unwrap();
    let repo = init_repo(tmp.path()).unwrap();

    let c1 = commit_files(
        &repo,
        "c1",
        &[
            ("docs/guide.md", "# Guide\n"),
            ("src/a.rs", "fn a1() {}\n"),
            ("src/removed.rs", "fn gone() {}\n"),
        ],
    )
    .unwrap();
    create_tag(&repo, "t1", c1).unwrap();

    delete_files(&repo, "del", &["src/removed.rs"]).unwrap();
    let c2 = commit_files(&repo, "c2", &[("src/a.rs", "fn a2() {}\n")]).unwrap();
    create_tag(&repo, "t2", c2).unwrap();

    // Compare mode parsing & helpers
    let wt = crate::GitCompare::from_args(&[], false);
    assert!(!wt.is_staged() && !wt.is_range() && wt.range().is_none());
    assert!(wt.raw_args().is_empty());
    assert!(wt.commit_range(&repo).is_none());
    assert!(wt.single_commit(&repo).is_none());

    let staged = crate::GitCompare::from_args(&[], true);
    assert!(staged.is_staged() && !staged.is_range());
    assert_eq!(staged.to_ref_pair().old_ref.as_deref(), Some("HEAD"));
    assert_eq!(staged.to_ref_pair().new_ref.as_deref(), Some(""));

    let rev_wt = crate::GitCompare::from_args(&["t1".to_string()], false);
    assert_eq!(
        rev_wt,
        crate::GitCompare::RevToWorktree {
            base: "t1".to_string()
        }
    );
    assert!(!rev_wt.is_staged());
    assert_eq!(rev_wt.base_ref(), Some("t1"));
    assert_eq!(rev_wt.raw_args(), vec!["t1"]);
    assert_eq!(rev_wt.to_ref_pair().old_ref.as_deref(), Some("t1"));
    assert!(rev_wt.to_ref_pair().worktree_new);

    let rev_idx = crate::GitCompare::from_args(&["t1".to_string()], true);
    assert_eq!(
        rev_idx,
        crate::GitCompare::RevToIndex {
            base: "t1".to_string()
        }
    );
    assert!(rev_idx.is_staged() && !rev_idx.is_range() && rev_idx.range().is_none());
    assert_eq!(rev_idx.base_ref(), Some("t1"));
    assert_eq!(rev_idx.raw_args(), vec!["t1"]);
    assert_eq!(rev_idx.to_ref_pair().old_ref.as_deref(), Some("t1"));
    assert_eq!(rev_idx.to_ref_pair().new_ref.as_deref(), Some(""));
    assert!(!rev_idx.to_ref_pair().worktree_new);
    assert!(rev_idx.commit_range(&repo).is_none());
    assert!(rev_idx.single_commit(&repo).is_none());

    // toggle_staged transitions across all modes
    assert_eq!(wt.toggle_staged(), Some(staged.clone()));
    assert_eq!(staged.toggle_staged(), Some(wt.clone()));
    assert_eq!(rev_wt.toggle_staged(), Some(rev_idx.clone()));
    assert_eq!(rev_idx.toggle_staged(), Some(rev_wt.clone()));
    assert_eq!(wt.base_ref(), None);
    assert_eq!(staged.base_ref(), None);

    let range = crate::GitCompare::resolve(&repo, &["t1..t2".to_string()], false);
    assert!(range.is_range());
    assert_eq!(range.base_ref(), None);
    assert_eq!(range.toggle_staged(), None);
    assert!(range.commit_range(&repo).is_some());
    assert!(range.single_commit(&repo).is_none());

    let single = crate::GitCompare::resolve(&repo, &["t2^!".to_string()], false);
    assert!(single.is_range());
    assert_eq!(
        single.single_commit(&repo).as_deref(),
        Some(c2.to_string().as_str())
    );

    // pathspec_exists across modes
    assert!(repo.pathspec_exists(&range, "docs/guide.md"));
    assert!(repo.pathspec_exists(&range, "docs/"));
    assert!(repo.pathspec_exists(&range, "src/removed.rs"));
    assert!(repo.pathspec_exists(&range, "."));
    assert!(!repo.pathspec_exists(&range, "nonexistent.rs"));

    // Untracked file exists in worktree, not in staged or t1..t2
    std::fs::write(tmp.path().join("local.txt"), "hi\n").unwrap();
    assert!(repo.pathspec_exists(&wt, "local.txt"));
    assert!(!repo.pathspec_exists(&staged, "local.txt"));
    assert!(!repo.pathspec_exists(&range, "local.txt"));
    assert!(repo.pathspec_exists(&staged, "docs/guide.md"));
    assert!(repo.pathspec_exists(&staged, "docs"));
    assert!(repo.pathspec_exists(&rev_wt, "src/removed.rs"));
    assert!(!repo.pathspec_exists(&rev_wt, "missing.rs"));
    assert!(repo.pathspec_exists(&rev_idx, "src/removed.rs"));
    assert!(repo.pathspec_exists(&rev_idx, "docs/guide.md"));
    assert!(!repo.pathspec_exists(&rev_idx, "local.txt"));
    assert!(!repo.pathspec_exists(&rev_idx, "missing.rs"));
}

#[test]
fn test_diff_paths_with_pathspecs_and_unmodified() {
    let tmp = tempfile::tempdir().unwrap();
    let old_dir = tmp.path().join("old");
    let new_dir = tmp.path().join("new");
    std::fs::create_dir_all(old_dir.join("sub")).unwrap();
    std::fs::create_dir_all(new_dir.join("sub")).unwrap();

    std::fs::write(old_dir.join("sub/same.rs"), "fn same() {}\n").unwrap();
    std::fs::write(new_dir.join("sub/same.rs"), "fn same() {}\n").unwrap();
    std::fs::write(old_dir.join("sub/mod.rs"), "fn v1() {}\n").unwrap();
    std::fs::write(new_dir.join("sub/mod.rs"), "fn v2() {}\n").unwrap();
    std::fs::write(old_dir.join("other.rs"), "fn o1() {}\n").unwrap();
    std::fs::write(new_dir.join("other.rs"), "fn o2() {}\n").unwrap();

    // Exact unchanged file pathspec -> materialized as Unmodified
    let exact = crate::diff_paths_with_pathspecs(
        &old_dir,
        &new_dir,
        &[OsString::from("sub/same.rs")],
        3,
        crate::WhitespaceMode::Exact,
    )
    .unwrap();
    assert_eq!(exact.files.len(), 1);
    assert_eq!(exact.files[0].path, Path::new("sub/same.rs"));
    assert_eq!(exact.files[0].status, diffuse_parse::FileStatus::Unmodified);
    assert!(exact.diff.contains("unmodified file mode"));

    // Directory pathspec -> changed files only
    let dir_only = crate::diff_paths_with_pathspecs(
        &old_dir,
        &new_dir,
        &[OsString::from("sub/")],
        3,
        crate::WhitespaceMode::Exact,
    )
    .unwrap();
    assert_eq!(dir_only.files.len(), 1);
    assert_eq!(dir_only.files[0].path, Path::new("sub/mod.rs"));
    assert_eq!(
        dir_only.files[0].status,
        diffuse_parse::FileStatus::Modified
    );

    // Exclusion pathspec
    let excl = crate::diff_paths_with_pathspecs(
        &old_dir,
        &new_dir,
        &[OsString::from(":!sub/")],
        3,
        crate::WhitespaceMode::Exact,
    )
    .unwrap();
    assert_eq!(excl.files.len(), 1);
    assert_eq!(excl.files[0].path, Path::new("other.rs"));

    // Identical file-to-file pair -> Unmodified
    let ident_files = crate::diff_paths_with_pathspecs(
        &old_dir.join("sub/same.rs"),
        &new_dir.join("sub/same.rs"),
        &[],
        3,
        crate::WhitespaceMode::Exact,
    )
    .unwrap();
    assert_eq!(ident_files.files.len(), 1);
    assert_eq!(
        ident_files.files[0].status,
        diffuse_parse::FileStatus::Unmodified
    );
}

#[test]
fn test_git_worktree_untracked_and_range_glob_pathspecs() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let repo = crate::testing::init_repo(dir).unwrap();
    crate::testing::commit_files(
        &repo,
        "initial",
        &[
            ("structure.txt", "root old\n"),
            ("corpus-a/expect/structure.txt", "a old\n"),
            ("corpus-a/expect/wire.jsonl", "wire old\n"),
            ("corpus-b/expect/structure.txt", "b old\n"),
        ],
    )
    .unwrap();

    // Modify all tracked files + add untracked structure.txt and wire.jsonl
    fs::write(dir.join("structure.txt"), "root new\n").unwrap();
    fs::write(dir.join("corpus-a/expect/structure.txt"), "a new\n").unwrap();
    fs::write(dir.join("corpus-a/expect/wire.jsonl"), "wire new\n").unwrap();
    fs::write(dir.join("corpus-b/expect/structure.txt"), "b new\n").unwrap();
    fs::create_dir_all(dir.join("corpus-c/expect")).unwrap();
    fs::write(dir.join("corpus-c/expect/structure.txt"), "c new\n").unwrap();
    fs::write(dir.join("corpus-c/expect/wire.jsonl"), "c wire\n").unwrap();

    let glob = vec![OsString::from("**/structure.txt")];

    // 1. Worktree unstaged with `**/structure.txt` matches root + nested
    let unstaged = repo.status_unstaged(&glob).unwrap();
    let mut unstaged_paths: Vec<&Path> = unstaged.iter().map(|s| s.path.as_path()).collect();
    unstaged_paths.sort_unstable();
    assert_eq!(
        unstaged_paths,
        vec![
            Path::new("corpus-a/expect/structure.txt"),
            Path::new("corpus-b/expect/structure.txt"),
            Path::new("structure.txt"),
        ]
    );

    // 2. Untracked paths with `**/structure.txt` + `^corpus-b/` exclusion
    let untracked = repo.untracked_paths(&glob).unwrap();
    assert_eq!(
        untracked,
        vec![std::path::PathBuf::from("corpus-c/expect/structure.txt")]
    );

    let caret_excl = vec![
        OsString::from("**/structure.txt"),
        OsString::from("^corpus-b/"),
    ];
    let unstaged_excl = repo.status_unstaged(&caret_excl).unwrap();
    let mut excl_paths: Vec<&Path> = unstaged_excl.iter().map(|s| s.path.as_path()).collect();
    excl_paths.sort_unstable();
    assert_eq!(
        excl_paths,
        vec![
            Path::new("corpus-a/expect/structure.txt"),
            Path::new("structure.txt"),
        ]
    );

    // 3. Staged with glob + glob exclusion
    for p in [
        "structure.txt",
        "corpus-a/expect/structure.txt",
        "corpus-a/expect/wire.jsonl",
        "corpus-b/expect/structure.txt",
        "corpus-c/expect/structure.txt",
    ] {
        crate::stage_file(&repo, p).unwrap();
    }
    let staged = repo
        .status_staged(&[
            OsString::from("**/structure.txt"),
            OsString::from(":!corpus-a/**"),
        ])
        .unwrap();
    let mut staged_paths: Vec<&Path> = staged.iter().map(|s| s.path.as_path()).collect();
    staged_paths.sort_unstable();
    assert_eq!(
        staged_paths,
        vec![
            Path::new("corpus-b/expect/structure.txt"),
            Path::new("corpus-c/expect/structure.txt"),
            Path::new("structure.txt"),
        ]
    );
}

#[test]
fn test_worktree_submodule_dirty_and_pointer_bump() {
    let parent = tempfile::tempdir().unwrap();
    let sub_dir = parent.path().join("my_sub");
    fs::create_dir_all(&sub_dir).unwrap();

    // 1. Initialize submodule inside parent worktree at commit `sub_c1`.
    let sub_repo = crate::testing::init_repo(&sub_dir).unwrap();
    let sub_c1 = crate::testing::commit_files(
        &sub_repo,
        "sub commit 1",
        &[("sub_file.txt", "hello sub\n")],
    )
    .unwrap();

    // 2. Initialize parent repo with `.gitmodules` and `my_sub` gitlink in both
    //    HEAD and `.git/index`.
    let parent_repo = crate::testing::init_repo(parent.path()).unwrap();
    let gitmodules =
        "[submodule \"my_sub\"]\n\tpath = my_sub\n\turl = https://example.com/my_sub.git\n";
    fs::write(parent.path().join(".gitmodules"), gitmodules).unwrap();
    let gm_blob = parent_repo.raw().write_blob(gitmodules.as_bytes()).unwrap();
    crate::testing::commit_tree_entries(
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
    let clean = crate::diff::diff_repository(
        &repo,
        &GitCompare::Worktree,
        &[],
        3,
        crate::diff::WhitespaceMode::TrimEquality,
    )
    .unwrap();
    assert!(
        clean.files.is_empty(),
        "clean submodule must not appear in worktree diff: {:?}",
        clean.files.iter().map(|f| &f.path).collect::<Vec<_>>()
    );

    // Case A: Dirty worktree inside submodule at same commit (`sub_c1-dirty`).
    fs::write(sub_dir.join("sub_file.txt"), "hello sub dirty\n").unwrap();
    let dirty_same = crate::diff::diff_repository(
        &repo,
        &GitCompare::Worktree,
        &[],
        3,
        crate::diff::WhitespaceMode::TrimEquality,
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
    let sub_c2 = crate::testing::commit_files(
        &sub_repo,
        "sub commit 2",
        &[("sub_file.txt", "hello sub v2\n")],
    )
    .unwrap();
    let bumped_clean = crate::diff::diff_repository(
        &repo,
        &GitCompare::Worktree,
        &[],
        3,
        crate::diff::WhitespaceMode::TrimEquality,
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
    let bumped_dirty = crate::diff::diff_repository(
        &repo,
        &GitCompare::Worktree,
        &[],
        3,
        crate::diff::WhitespaceMode::TrimEquality,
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

// macOS APFS rejects invalid UTF-8 bytes in on-disk filenames (`EILSEQ`).
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn test_non_utf8_untracked_file_reads_and_completes_losslessly() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    let tmp = tempfile::tempdir().unwrap();
    let repo = crate::testing::init_repo(tmp.path()).unwrap();
    crate::testing::commit_files(&repo, "init", &[("README.md", "hi\n")]).unwrap();

    let raw_name = OsStr::from_bytes(b"notes_\xff.txt");
    let raw_path = tmp.path().join(raw_name);
    fs::write(&raw_path, "hello raw bytes\n").unwrap();

    // `untracked_paths` returns the exact byte path so disk reads succeed.
    let untracked = repo.untracked_paths(&[]).unwrap();
    assert_eq!(untracked, vec![std::path::PathBuf::from(raw_name)]);

    let out = repo.untracked_files(&[]).unwrap();
    assert_eq!(
        out.files.len(),
        1,
        "untracked non-UTF-8 filename must be read and diffed rather than dropped with ENOENT"
    );
    assert_eq!(out.files[0].path, Path::new(raw_name));

    // `stage_file`, `status_staged`, `diff_repository`, and `discard_file`
    // operate losslessly on non-UTF-8 paths.
    crate::mutation::stage_file(&repo, Path::new(raw_name)).unwrap();
    let staged = repo.status_staged(&[raw_name.to_os_string()]).unwrap();
    assert_eq!(staged.len(), 1);
    assert_eq!(staged[0].path, Path::new(raw_name));

    fs::write(&raw_path, "modified raw bytes\n").unwrap();
    let wt_diff = crate::diff::diff_repository(
        &repo,
        &GitCompare::Worktree,
        &[raw_name.to_os_string()],
        3,
        crate::diff::WhitespaceMode::Exact,
    )
    .unwrap();
    assert_eq!(wt_diff.files.len(), 1);
    assert_eq!(wt_diff.files[0].path, Path::new(raw_name));
    assert_eq!(
        wt_diff
            .new_content
            .get(Path::new(raw_name))
            .map(String::as_str),
        Some("modified raw bytes\n")
    );

    crate::mutation::discard_file(&repo, Path::new(raw_name)).unwrap();
    assert_eq!(fs::read_to_string(&raw_path).unwrap(), "hello raw bytes\n");
    crate::mutation::unstage_file(&repo, Path::new(raw_name)).unwrap();

    // `pathspec_candidates` preserves raw bytes losslessly for shell
    // completion.
    let candidates = repo.pathspec_candidates(&GitCompare::Worktree).unwrap();
    assert!(
        candidates
            .changed
            .iter()
            .any(|p| p.as_slice() == b"notes_\xff.txt"),
        "expected raw non-UTF-8 byte path in candidates: {:?}",
        candidates.changed
    );
    assert_eq!(
        crate::path::bstr_to_os_string(gix::bstr::BStr::new(b"dir_\xff/sub/")).as_deref(),
        Some(OsStr::from_bytes(b"dir_\xff/sub/"))
    );
}

#[cfg(unix)]
#[test]
fn test_symlinked_repo_root_canonicalization_matches_macos_var_symlink() {
    use std::os::unix::fs::symlink;

    // Simulates macOS `/var/folders/...` -> `/private/var/folders/...` where
    // the repo root and current working directory arrive via different sides
    // of a directory symlink.
    let tmp = tempfile::tempdir().unwrap();
    let real_root = tmp.path().join("private_root");
    let link_root = tmp.path().join("var_link");
    fs::create_dir_all(real_root.join("crates/pkg")).unwrap();
    let _repo = crate::testing::init_repo(&real_root).unwrap();
    symlink(&real_root, &link_root).unwrap();

    assert_eq!(
        crate::path::subdir_prefix_bstring(&link_root, &real_root.join("crates/pkg")),
        Some(gix::bstr::BString::from("crates/pkg/"))
    );
    assert_eq!(
        crate::path::subdir_prefix_bstring(&real_root, &link_root.join("crates/pkg")),
        Some(gix::bstr::BString::from("crates/pkg/"))
    );

    let discovered = Repo::discover(&link_root.join("crates/pkg")).expect("discover via symlink");
    assert_eq!(
        discovered.root().map(crate::path::canonicalize_path),
        Some(crate::path::canonicalize_path(&real_root))
    );
}

#[test]
fn test_stage_and_unstage_hunk_do_not_poison_index_stat_cache() {
    let dir = tempfile::tempdir().unwrap();
    let base_code = "\
fn one() {
    println!(\"1\");
}
// pad 1
// pad 2
// pad 3
// pad 4
// pad 5
// pad 6
// pad 7
// pad 8
fn two() {
    println!(\"2\");
}
";
    let mod_code = "\
fn one() {
    println!(\"one\");
}
// pad 1
// pad 2
// pad 3
// pad 4
// pad 5
// pad 6
// pad 7
// pad 8
fn two() {
    println!(\"two\");
}
";
    let init = crate::testing::init_repo(dir.path()).unwrap();
    crate::testing::commit_files(&init, "init", &[("code.rs", base_code)]).unwrap();
    std::fs::write(dir.path().join("code.rs"), mod_code).unwrap();

    let repo = Repository::open(dir.path()).unwrap();
    let initial = crate::diff::diff_repository(
        &repo,
        &GitCompare::Worktree,
        &[],
        0,
        crate::diff::WhitespaceMode::Exact,
    )
    .unwrap();
    assert_eq!(initial.files.len(), 1);
    let hunks = &initial.files[0].hunks;
    assert_eq!(hunks.len(), 2);

    let assert_stat_cleared = |repo: &Repository, path: &str| {
        let index = repo.raw().open_index().unwrap();
        let entry = index
            .entry_by_path(gix::bstr::BStr::new(path.as_bytes()))
            .unwrap_or_else(|| panic!("expected index entry for {path}"));
        assert_eq!(
            entry.stat,
            gix::index::entry::Stat::default(),
            "index stat cache for '{path}' must be cleared after partial index mutation"
        );
    };

    // 1. Stage only hunk 0: worktree diff MUST still show hunk 1 and index stat
    //    must be cleared so non-racy stat checks cannot hide remaining hunks.
    crate::mutation::stage_hunk(&repo, "code.rs", &hunks[0]).unwrap();
    assert_stat_cleared(&repo, "code.rs");
    let wt_after_stage = crate::diff::diff_repository(
        &repo,
        &GitCompare::Worktree,
        &[],
        0,
        crate::diff::WhitespaceMode::Exact,
    )
    .unwrap();
    assert_eq!(
        wt_after_stage.files.len(),
        1,
        "staging hunk 0 must leave hunk 1 visible in worktree diff"
    );
    assert_eq!(wt_after_stage.files[0].hunks.len(), 1);

    let staged_after_stage = crate::diff::diff_repository(
        &repo,
        &GitCompare::Staged,
        &[],
        0,
        crate::diff::WhitespaceMode::Exact,
    )
    .unwrap();
    assert_eq!(staged_after_stage.files.len(), 1);
    assert_eq!(staged_after_stage.files[0].hunks.len(), 1);

    // 2. Unstage hunk 0 back to HEAD: index stat must be cleared and worktree
    //    diff MUST show both hunks again.
    crate::mutation::unstage_hunk(&repo, "code.rs", &staged_after_stage.files[0].hunks[0]).unwrap();
    assert_stat_cleared(&repo, "code.rs");
    let wt_after_unstage = crate::diff::diff_repository(
        &repo,
        &GitCompare::Worktree,
        &[],
        0,
        crate::diff::WhitespaceMode::Exact,
    )
    .unwrap();
    assert_eq!(
        wt_after_unstage.files.len(),
        1,
        "unstaging hunk 0 must keep worktree changes visible"
    );
    assert_eq!(wt_after_unstage.files[0].hunks.len(), 2);

    // 3. Stage the whole file (legitimately populates index stat from disk),
    //    then unstage hunk 0 (partial revert where index != HEAD): index stat
    //    must be cleared and worktree diff MUST show hunk 0.
    crate::mutation::stage_file(&repo, "code.rs").unwrap();
    let staged_all = crate::diff::diff_repository(
        &repo,
        &GitCompare::Staged,
        &[],
        0,
        crate::diff::WhitespaceMode::Exact,
    )
    .unwrap();
    assert_eq!(staged_all.files[0].hunks.len(), 2);
    crate::mutation::unstage_hunk(&repo, "code.rs", &staged_all.files[0].hunks[0]).unwrap();
    assert_stat_cleared(&repo, "code.rs");
    let wt_after_partial_unstage = crate::diff::diff_repository(
        &repo,
        &GitCompare::Worktree,
        &[],
        0,
        crate::diff::WhitespaceMode::Exact,
    )
    .unwrap();
    assert_eq!(
        wt_after_partial_unstage.files.len(),
        1,
        "partial unstage after stage_file must reveal unstaged hunk in worktree diff"
    );
    assert_eq!(wt_after_partial_unstage.files[0].hunks.len(), 1);

    // 4. Untracked file (no HEAD blob): stage a single hunk via `stage_hunk`
    //    (new index entry), then stage whole file and unstage just line2
    //    (non-HEAD non-empty revert).
    let new_file = dir.path().join("new.rs");
    std::fs::write(&new_file, "line1\nline2\n").unwrap();
    let parsed_add = diffuse_parse::parse_diff(
        "diff --git a/new.rs b/new.rs\n--- /dev/null\n+++ b/new.rs\n@@ -0,0 +1,1 @@\n+line1\n",
    )
    .unwrap();
    crate::mutation::stage_hunk(&repo, "new.rs", &parsed_add[0].hunks[0]).unwrap();
    assert_stat_cleared(&repo, "new.rs");
    let wt_new = crate::diff::diff_repository(
        &repo,
        &GitCompare::Worktree,
        &[OsString::from("new.rs")],
        0,
        crate::diff::WhitespaceMode::Exact,
    )
    .unwrap();
    assert_eq!(
        wt_new.files.len(),
        1,
        "partially staged new file must still show unstaged line2 in worktree diff"
    );

    // Stage whole new file, then unstage just line2 (non-HEAD non-empty
    // revert).
    crate::mutation::stage_file(&repo, "new.rs").unwrap();
    let parsed_line2 = diffuse_parse::parse_diff(
        "diff --git a/new.rs b/new.rs\n--- a/new.rs\n+++ b/new.rs\n@@ -1,1 +1,2 @@\n line1\n+line2\n",
    )
    .unwrap();
    crate::mutation::unstage_hunk(&repo, "new.rs", &parsed_line2[0].hunks[0]).unwrap();
    assert_stat_cleared(&repo, "new.rs");
    let wt_new_after_unstage = crate::diff::diff_repository(
        &repo,
        &GitCompare::Worktree,
        &[OsString::from("new.rs")],
        0,
        crate::diff::WhitespaceMode::Exact,
    )
    .unwrap();
    assert_eq!(
        wt_new_after_unstage.files.len(),
        1,
        "unstaging hunk from non-HEAD file must reveal unstaged line2 in worktree diff"
    );
}

#[test]
fn test_rev_to_worktree_added_and_deleted() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();

    // Deleted relative to base.
    let repo = crate::testing::init_repo(dir).unwrap();
    crate::testing::commit_files(&repo, "base", &[("gone.rs", "gone\n")]).unwrap();
    crate::testing::delete_files(&repo, "delete", &["gone.rs"]).unwrap();

    let cmp = GitCompare::RevToWorktree {
        base: "HEAD~1".to_string(),
    };
    let res = crate::diff::diff_repository(&repo, &cmp, &[], 3, crate::diff::WhitespaceMode::Exact)
        .unwrap();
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
    assert_eq!(gone.status, diffuse_parse::FileStatus::Deleted);

    // Added relative to base (base is current HEAD, file staged in index).
    let repo2 = crate::testing::init_repo(&tmp.path().join("added")).unwrap();
    crate::testing::commit_files(&repo2, "base", &[("keep.rs", "keep\n")]).unwrap();
    std::fs::write(tmp.path().join("added").join("added.rs"), "added\n").unwrap();
    crate::mutation::stage_file(&repo2, "added.rs").unwrap();
    let cmp2 = GitCompare::RevToWorktree {
        base: "HEAD".to_string(),
    };
    let res2 =
        crate::diff::diff_repository(&repo2, &cmp2, &[], 3, crate::diff::WhitespaceMode::Exact)
            .unwrap();
    assert!(
        res2.files.iter().any(|f| f.path == Path::new("added.rs")),
        "added file must be reported"
    );
    let added = res2
        .files
        .iter()
        .find(|f| f.path == Path::new("added.rs"))
        .unwrap();
    assert_eq!(added.status, diffuse_parse::FileStatus::Added);
}

#[test]
fn test_rev_to_worktree_added_then_deleted_is_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let repo = crate::testing::init_repo(dir).unwrap();
    crate::testing::commit_files(&repo, "base", &[("keep.rs", "keep\n")]).unwrap();
    std::fs::write(dir.join("temp.rs"), "temp\n").unwrap();
    crate::mutation::stage_file(&repo, "temp.rs").unwrap();
    std::fs::remove_file(dir.join("temp.rs")).unwrap();

    let cmp = GitCompare::RevToWorktree {
        base: "HEAD".to_string(),
    };
    let res = crate::diff::diff_repository(&repo, &cmp, &[], 3, crate::diff::WhitespaceMode::Exact)
        .unwrap();
    assert!(
        !res.files.iter().any(|f| f.path == Path::new("temp.rs")),
        "a file added and then deleted must not be reported"
    );
}

#[test]
fn test_rev_to_worktree_cached_deletion_restored_is_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let repo = crate::testing::init_repo(dir).unwrap();
    crate::testing::commit_files(&repo, "base", &[("cached.rs", "cached\n")]).unwrap();
    crate::testing::delete_files(&repo, "delete", &["cached.rs"]).unwrap();
    std::fs::write(dir.join("cached.rs"), "cached\n").unwrap();

    let cmp = GitCompare::RevToWorktree {
        base: "HEAD~1".to_string(),
    };
    let res = crate::diff::diff_repository(&repo, &cmp, &[], 3, crate::diff::WhitespaceMode::Exact)
        .unwrap();
    assert!(
        !res.files.iter().any(|f| f.path == Path::new("cached.rs")),
        "a cached deletion restored in the worktree must not be reported"
    );
}

#[test]
fn test_rev_to_worktree_rename() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let repo = crate::testing::init_repo(dir).unwrap();
    crate::testing::commit_files(&repo, "base", &[("old.rs", "old\n")]).unwrap();

    // Stage a rename from old.rs to new.rs without changing content.
    std::fs::rename(dir.join("old.rs"), dir.join("new.rs")).unwrap();
    crate::mutation::stage_file(&repo, "old.rs").unwrap();
    crate::mutation::stage_file(&repo, "new.rs").unwrap();

    // Worktree edit on the renamed file.
    std::fs::write(dir.join("new.rs"), "new edited\n").unwrap();

    let cmp = GitCompare::RevToWorktree {
        base: "HEAD".to_string(),
    };
    let res = crate::diff::diff_repository(&repo, &cmp, &[], 3, crate::diff::WhitespaceMode::Exact)
        .unwrap();
    let renamed = res
        .files
        .iter()
        .find(|f| f.path == Path::new("new.rs"))
        .expect("renamed file must be reported");
    assert_eq!(renamed.status, diffuse_parse::FileStatus::Renamed);
    assert_eq!(renamed.old_path.as_deref(), Some(Path::new("old.rs")));
}

#[test]
fn test_rev_to_index_added_deleted_renamed_and_invalid_ref() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let repo = crate::testing::init_repo(dir).unwrap();
    crate::testing::commit_files(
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
    std::fs::rename(dir.join("old.rs"), dir.join("new.rs")).unwrap();
    crate::mutation::stage_file(&repo, "old.rs").unwrap();
    crate::mutation::stage_file(&repo, "new.rs").unwrap();
    std::fs::write(dir.join("new.rs"), "fn unstaged_after_rename() {}\n").unwrap();

    std::fs::remove_file(dir.join("gone.rs")).unwrap();
    crate::mutation::stage_file(&repo, "gone.rs").unwrap();
    // Recreating gone.rs on disk without staging must not hide the staged
    // deletion.
    std::fs::write(dir.join("gone.rs"), "restored only in worktree\n").unwrap();

    std::fs::write(dir.join("staged_new.rs"), "fn staged_only() {}\n").unwrap();
    crate::mutation::stage_file(&repo, "staged_new.rs").unwrap();
    // Deleting staged_new.rs on disk without staging must not hide the staged
    // addition.
    std::fs::remove_file(dir.join("staged_new.rs")).unwrap();

    // Unstaged edit to keep.rs and an untracked file must be excluded.
    std::fs::write(dir.join("keep.rs"), "keep modified in worktree\n").unwrap();
    std::fs::write(dir.join("untracked.rs"), "untracked\n").unwrap();

    let cmp = GitCompare::RevToIndex {
        base: "HEAD".to_string(),
    };
    let res = crate::diff::diff_repository(&repo, &cmp, &[], 3, crate::diff::WhitespaceMode::Exact)
        .unwrap();

    let renamed = res
        .files
        .iter()
        .find(|f| f.path == Path::new("new.rs"))
        .expect("staged rename must be reported");
    assert_eq!(renamed.status, diffuse_parse::FileStatus::Renamed);
    assert_eq!(renamed.old_path.as_deref(), Some(Path::new("old.rs")));
    assert!(!res.diff.contains("unstaged_after_rename"));

    let deleted = res
        .files
        .iter()
        .find(|f| f.path == Path::new("gone.rs"))
        .expect("staged deletion must be reported");
    assert_eq!(deleted.status, diffuse_parse::FileStatus::Deleted);

    let added = res
        .files
        .iter()
        .find(|f| f.path == Path::new("staged_new.rs"))
        .expect("staged addition must be reported");
    assert_eq!(added.status, diffuse_parse::FileStatus::Added);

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
    assert!(
        crate::diff::diff_repository(&repo, &bad, &[], 3, crate::diff::WhitespaceMode::Exact)
            .is_err()
    );
}
