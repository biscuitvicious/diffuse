//! Unit tests for repository status, untracked enumeration, and pathspec
//! matching.

use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

use diffuse_parse::FileStatus;

use crate::{
    GitCompare, Repository, RevisionRange,
    mutation::{discard_file, stage_file},
    testing::{commit_files, commit_index, create_tag, init_repo, init_test_git_repo},
};

use super::*;

#[test]
fn test_repository_untracked_files() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    init_test_git_repo(dir);

    let repo = Repository::open(dir).unwrap();
    // Add .gitignore
    fs::write(dir.join(".gitignore"), "*.ignored\nignored_dir/\n").unwrap();
    stage_file(&repo, ".gitignore").unwrap();
    commit_index(&repo, "add gitignore").unwrap();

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
    assert_eq!(f1.status, FileStatus::Untracked);
    assert_eq!(f1.hunks.len(), 1);
    assert_eq!(f1.hunks[0].rows.len(), 2);

    let f2 = out
        .files
        .iter()
        .find(|f| f.path == Path::new("nested/deep/file.txt"))
        .unwrap();
    assert_eq!(f2.status, FileStatus::Untracked);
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

    let repo = init_repo(dir).unwrap();
    let c1 = commit_files(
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
    assert_eq!(f1.status, FileStatus::Modified);

    let f2 = statuses
        .iter()
        .find(|s| s.path == Path::new("file2.txt"))
        .expect("file2.txt status");
    assert_eq!(f2.status, FileStatus::Deleted);

    // 2. Stage changes:
    // Restore file2.txt, stage file1.txt, add added.txt, git mv file3.txt ->
    // renamed3.txt
    discard_file(&repo, "file2.txt").unwrap();
    stage_file(&repo, "file1.txt").unwrap();
    fs::write(dir.join("added.txt"), "brand new\n").unwrap();
    stage_file(&repo, "added.txt").unwrap();
    fs::rename(dir.join("file3.txt"), dir.join("renamed3.txt")).unwrap();
    stage_file(&repo, "file3.txt").unwrap();
    stage_file(&repo, "renamed3.txt").unwrap();

    let staged_statuses = repo.file_statuses(&GitCompare::Staged, &[]).unwrap();

    let sf1 = staged_statuses
        .iter()
        .find(|s| s.path == Path::new("file1.txt"))
        .expect("file1.txt staged");
    assert_eq!(sf1.status, FileStatus::Modified);

    let s_add = staged_statuses
        .iter()
        .find(|s| s.path == Path::new("added.txt"))
        .expect("added.txt staged");
    assert_eq!(s_add.status, FileStatus::Added);

    let s_ren = staged_statuses
        .iter()
        .find(|s| s.path == Path::new("renamed3.txt"))
        .expect("renamed3.txt staged");
    assert_eq!(s_ren.status, FileStatus::Renamed);
    assert_eq!(s_ren.old_path.as_deref(), Some(Path::new("file3.txt")));

    // 3. Commit staged changes to c2 and test commit range
    let c2 = commit_index(&repo, "commit c2").unwrap().to_string();

    let range_cmp = GitCompare::Range {
        range: RevisionRange(c1.clone(), c2.clone()),
        raw: vec![],
    };
    let range_statuses = repo.file_statuses(&range_cmp, &[]).unwrap();
    assert_eq!(range_statuses.len(), 3);
    assert!(
        range_statuses
            .iter()
            .any(|s| s.path == Path::new("file1.txt") && s.status == FileStatus::Modified)
    );
    assert!(
        range_statuses
            .iter()
            .any(|s| s.path == Path::new("added.txt") && s.status == FileStatus::Added)
    );
    assert!(range_statuses.iter().any(|s| {
        s.path == Path::new("renamed3.txt")
            && s.status == FileStatus::Renamed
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

    let repo = init_repo(dir).unwrap();
    let c1 = commit_files(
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
        stage_file(&repo, rel).unwrap();
    }
    fs::create_dir_all(dir.join("new/pkg")).unwrap();
    for (rel, content) in [
        ("new/pkg/one.txt", "alpha\nbeta\ngamma\n"),
        ("new/pkg/two.txt", "delta\nepsilon\nzeta\n"),
        ("new/pkg/three.txt", "eta\ntheta\niota\n"),
    ] {
        fs::write(dir.join(rel), content).unwrap();
        stage_file(&repo, rel).unwrap();
    }
    let c2 = commit_index(&repo, "move directory").unwrap().to_string();

    let statuses = repo
        .status_commit_range(&c1, &c2, &[])
        .expect("range status");

    let mut summary: Vec<(String, Option<String>, FileStatus)> = statuses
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
                FileStatus::Renamed
            ),
            ("new/pkg/three.txt".to_string(), None, FileStatus::Added),
            (
                "new/pkg/two.txt".to_string(),
                Some("old/pkg/two.txt".to_string()),
                FileStatus::Renamed
            ),
        ],
        "directory-level rewrites must not surface as file entries"
    );
}

#[test]
fn test_range_status_rename_exact_and_fuzzy_parity_with_gix() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();

    let repo = init_repo(dir).unwrap();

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
        stage_file(&repo, rel).unwrap();
    }
    let c1 = commit_index(&repo, "c1").unwrap().to_string();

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
        stage_file(&repo, rel).unwrap();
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
        stage_file(&repo, rel).unwrap();
    }
    let c2 = commit_index(&repo, "c2").unwrap().to_string();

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
    let expected: Vec<(String, Option<String>, FileStatus)> = gix_changes
        .into_iter()
        .filter_map(|c| match c {
            gix::object::tree::diff::ChangeDetached::Addition {
                location,
                entry_mode,
                ..
            } if !entry_mode.is_tree() => Some((location.to_string(), None, FileStatus::Added)),
            gix::object::tree::diff::ChangeDetached::Deletion {
                location,
                entry_mode,
                ..
            } if !entry_mode.is_tree() => Some((location.to_string(), None, FileStatus::Deleted)),
            gix::object::tree::diff::ChangeDetached::Modification {
                location,
                entry_mode,
                previous_entry_mode,
                ..
            } if !entry_mode.is_tree() && !previous_entry_mode.is_tree() => {
                Some((location.to_string(), None, FileStatus::Modified))
            }
            gix::object::tree::diff::ChangeDetached::Rewrite {
                source_location,
                location,
                entry_mode,
                ..
            } if !entry_mode.is_tree() => Some((
                location.to_string(),
                Some(source_location.to_string()),
                FileStatus::Renamed,
            )),
            _ => None,
        })
        .collect();
    let actual: Vec<(String, Option<String>, FileStatus)> = statuses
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
        FileStatus::Renamed
    )));
    assert!(actual.contains(&(
        "fuzzy/dst.rs".into(),
        Some("fuzzy/src.rs".into()),
        FileStatus::Renamed
    )));
    assert!(actual.contains(&("low/dst.rs".into(), None, FileStatus::Added)));
    assert!(actual.contains(&(
        "tie_dst/target.rs".into(),
        Some("tie_a/target.rs".into()),
        FileStatus::Renamed
    )));
    assert!(actual.contains(&("empty/new.txt".into(), None, FileStatus::Added)));
    assert!(actual.contains(&("empty/old.txt".into(), None, FileStatus::Deleted)));
    assert!(actual.contains(&(
        "bin/exact_new.bin".into(),
        Some("bin/exact_old.bin".into()),
        FileStatus::Renamed
    )));
    assert!(actual.contains(&("bin/mod_new.bin".into(), None, FileStatus::Added)));
    assert!(actual.contains(&("bin/mod_old.bin".into(), None, FileStatus::Deleted)));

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

    let repo = init_repo(dir).unwrap();
    let content_a = (1..=10)
        .map(|i| format!("alpha content line {i:02}\n"))
        .collect::<String>();
    let content_b = (1..=10)
        .map(|i| format!("beta content line {i:02}\n"))
        .collect::<String>();
    let c1 = commit_files(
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
        stage_file(&repo, rel).unwrap();
    }
    let c2 = commit_files(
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
        st_disabled.iter().all(|s| s.status != FileStatus::Renamed),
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
        .filter(|s| s.status == FileStatus::Renamed)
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
    assert!(
        st_copies
            .iter()
            .any(|s| s.path == Path::new("exact_new.rs") && s.status == FileStatus::Renamed)
    );
}

#[test]
fn test_pathspecs_match_with_excludes() {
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
fn test_pathspec_candidates_staged_and_single_rev_worktree() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = init_repo(tmp.path()).unwrap();
    let c1 = commit_files(
        &repo,
        "c1",
        &[("keep.rs", "fn keep() {}\n"), ("base.rs", "fn v1() {}\n")],
    )
    .unwrap();
    create_tag(&repo, "base-tag", c1).unwrap();
    commit_files(&repo, "c2", &[("base.rs", "fn v2() {}\n")]).unwrap();

    // Stage a modification to keep.rs.
    fs::write(tmp.path().join("keep.rs"), "fn keep_staged() {}\n").unwrap();
    stage_file(&repo, "keep.rs").unwrap();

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
    fs::write(tmp.path().join("untracked.rs"), "fn u() {}\n").unwrap();
    let single_rev_idx = GitCompare::RevToIndex {
        base: "base-tag".to_string(),
    };
    let single_idx_cand = repo.pathspec_candidates(&single_rev_idx).unwrap();
    assert_eq!(single_idx_cand.changed, vec!["base.rs", "keep.rs"]);
    assert!(single_idx_cand.unchanged.is_empty());
}

#[test]
fn test_git_worktree_untracked_and_range_glob_pathspecs() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let repo = init_repo(dir).unwrap();
    commit_files(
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
        vec![PathBuf::from("corpus-c/expect/structure.txt")]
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
        stage_file(&repo, p).unwrap();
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
