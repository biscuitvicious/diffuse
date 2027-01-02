//! Acceptance and regression unit tests for the golden harvest tool.

use std::{ffi::OsString, path::Path};

use clap::CommandFactory;
use diffuse_git::testing::{commit_files, init_repo};

use super::{
    args::{Args, exclude_pathspecs},
    fixture::{AutoTagMode, is_diffuse_repo, is_lang_repo, resolve_golden_name},
    git::{resolve_revision, target_revision_endpoint},
};

#[test]
fn resolves_revision_ranges_to_fixed_commit_ids() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = init_repo(dir.path()).expect("init repo");
    let c1 = commit_files(&repo, "one", &[("a.txt", "one")])
        .expect("commit 1")
        .to_string();
    let c2 = commit_files(&repo, "two", &[("a.txt", "two")])
        .expect("commit 2")
        .to_string();
    let c3 = commit_files(&repo, "three", &[("a.txt", "three")])
        .expect("commit 3")
        .to_string();

    let s1 = &c1[..7];
    let s2 = &c2[..7];
    let s3 = &c3[..7];

    // 1. Single commit range (HEAD~1..HEAD or c2..c3 or c1..c2) resolves to
    //    <short>^!
    assert_eq!(
        resolve_revision(dir.path(), "HEAD~1..HEAD").expect("resolve 1-commit range"),
        format!("{s3}^!"),
        "single commit relative range resolves to <short_hash>^!"
    );
    assert_eq!(
        resolve_revision(dir.path(), &format!("{c1}..{c2}")).expect("resolve 1-commit range"),
        format!("{s2}^!"),
        "single commit absolute range resolves to <short_hash>^!"
    );
    assert_eq!(
        resolve_revision(dir.path(), "HEAD^!").expect("resolve ^!"),
        format!("{s3}^!"),
        "explicit ^! resolves to <short_hash>^!"
    );

    // 2. Multi-commit range (HEAD~2..HEAD or c1..c3) resolves to
    //    <short_left>..<short_right>
    assert_eq!(
        resolve_revision(dir.path(), "HEAD~2..HEAD").expect("resolve multi-commit range"),
        format!("{s1}..{s3}"),
        "multi-commit relative range resolves to short sha range"
    );
    assert_eq!(
        resolve_revision(dir.path(), &format!("{c1}..{c3}")).expect("resolve multi-commit range"),
        format!("{s1}..{s3}"),
        "multi-commit absolute range resolves to short sha range"
    );

    // 3. Single revision (HEAD or commit sha) resolves to its short hash
    assert_eq!(
        resolve_revision(dir.path(), "HEAD").expect("resolve single"),
        s3,
        "single revision resolves to its short commit id"
    );

    // 4. Three-dot range is preserved with short hashes
    assert_eq!(
        resolve_revision(dir.path(), "HEAD~2...HEAD").expect("resolve merge-base range"),
        format!("{s1}...{s3}"),
        "three-dot separator is preserved with short hashes"
    );

    // 5. Open-left range (..HEAD means HEAD..HEAD, which is 0 commits)
    assert_eq!(
        resolve_revision(dir.path(), "..HEAD").expect("resolve open-left range"),
        format!("{s3}..{s3}"),
        "empty range side means HEAD"
    );

    // 6. WORKTREE mode
    assert_eq!(
        resolve_revision(dir.path(), "WORKTREE").expect("worktree passthrough"),
        "WORKTREE",
        "WORKTREE is a special mode, not a revision"
    );

    // 7. Unresolvable revisions
    assert!(
        resolve_revision(dir.path(), "no-such-rev").is_err(),
        "unresolvable revisions fail loudly"
    );
}

#[test]
fn exclude_patterns_map_to_git_exclude_pathspecs() {
    assert!(exclude_pathspecs(&[]).is_empty(), "no patterns, no specs");
    assert_eq!(
        exclude_pathspecs(&[OsString::from("tests/golden"), OsString::from("dist")]),
        vec![
            OsString::from(":(exclude)tests/golden"),
            OsString::from(":(exclude)dist")
        ],
        "each pattern becomes a git exclude pathspec"
    );
}

#[test]
fn test_harvest_clap_debug_assert_and_help() {
    Args::command().debug_assert();
    let mut cmd = Args::command();
    let help = cmd.render_help().to_string();
    assert!(help.contains("Repository & Input:"));
    assert!(help.contains("Output:"));
    assert!(help.contains("Diff Options:"));
    assert!(help.contains("TYPICAL USAGE & EXAMPLES:"));
}

#[test]
fn test_resolve_golden_name() {
    // No tag and auto-tagging disabled
    assert_eq!(
        resolve_golden_name(None, None, AutoTagMode::None).unwrap(),
        None
    );

    // Explicit tag name overrides any mode
    assert_eq!(
        resolve_golden_name(Some("my-tag"), None, AutoTagMode::None).unwrap(),
        Some("my-tag".to_string())
    );
    assert_eq!(
        resolve_golden_name(
            Some("custom/tag"),
            Some(Path::new("tests/golden/data/sql-2")),
            AutoTagMode::ProjectQualified
        )
        .unwrap(),
        Some("custom/tag".to_string())
    );

    // Basename mode derives only the output directory name
    let out = Path::new("tests/golden/diffuse/scrollbar-grab-drag");
    assert_eq!(
        resolve_golden_name(None, Some(out), AutoTagMode::Basename).unwrap(),
        Some("scrollbar-grab-drag".to_string())
    );

    // ProjectQualified mode derives `<project>/<name>` for diffuse-lang corpora
    let calcus_out = Path::new("tests/golden/calcus/c-4");
    assert_eq!(
        resolve_golden_name(None, Some(calcus_out), AutoTagMode::ProjectQualified).unwrap(),
        Some("calcus/c-4".to_string())
    );
    let sql_out = Path::new("tests/golden/data/sql-2");
    assert_eq!(
        resolve_golden_name(None, Some(sql_out), AutoTagMode::ProjectQualified).unwrap(),
        Some("data/sql-2".to_string())
    );
    // Single-component output path falls back to basename
    assert_eq!(
        resolve_golden_name(
            None,
            Some(Path::new("sql-2")),
            AutoTagMode::ProjectQualified
        )
        .unwrap(),
        Some("sql-2".to_string())
    );

    // Auto-tagging disabled without explicit tag
    assert_eq!(
        resolve_golden_name(None, Some(out), AutoTagMode::None).unwrap(),
        None
    );

    // Explicit empty tag flag (--tag without value)
    assert_eq!(
        resolve_golden_name(Some(""), Some(out), AutoTagMode::None).unwrap(),
        Some("scrollbar-grab-drag".to_string())
    );
    assert_eq!(
        resolve_golden_name(Some(""), Some(sql_out), AutoTagMode::ProjectQualified).unwrap(),
        Some("data/sql-2".to_string())
    );

    // Explicit empty tag flag without output path returns error
    assert!(resolve_golden_name(Some(""), None, AutoTagMode::None).is_err());
}

#[test]
fn test_is_diffuse_repo() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest_dir.parent().unwrap().parent().unwrap();
    assert!(is_diffuse_repo(root));

    let tmp = tempfile::tempdir().unwrap();
    assert!(!is_diffuse_repo(tmp.path()));
}

#[test]
fn test_is_lang_repo() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(!is_lang_repo(tmp.path()));

    // calcus/SPEC.md alone without calcus/spec/stages.yaml is not diffuse-lang.
    std::fs::create_dir_all(tmp.path().join("calcus/spec")).unwrap();
    std::fs::write(tmp.path().join("calcus/SPEC.md"), "# spec\n").unwrap();
    assert!(!is_lang_repo(tmp.path()));

    // calcus/spec/stages.yaml for another project is not diffuse-lang.
    std::fs::write(
        tmp.path().join("calcus/spec/stages.yaml"),
        "schema_version: 1\nproject: other\n",
    )
    .unwrap();
    assert!(!is_lang_repo(tmp.path()));

    // Matching calcus/SPEC.md + project: calcus returns true.
    std::fs::write(
        tmp.path().join("calcus/spec/stages.yaml"),
        "schema_version: 1\nproject: calcus\n",
    )
    .unwrap();
    assert!(is_lang_repo(tmp.path()));

    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest_dir.parent().unwrap().parent().unwrap();
    assert!(!is_lang_repo(root));
    let lang_dir = root.join("tests/lang");
    if lang_dir.join("calcus/SPEC.md").is_file() {
        assert!(is_lang_repo(&lang_dir));
    }
}

#[test]
fn test_target_revision_endpoint() {
    assert_eq!(target_revision_endpoint("WORKTREE"), "HEAD");
    assert_eq!(target_revision_endpoint("HEAD~1..HEAD"), "HEAD");
    assert_eq!(target_revision_endpoint("c1..c2"), "c2");
    assert_eq!(target_revision_endpoint("c2^!"), "c2");
    assert_eq!(target_revision_endpoint("HEAD^!"), "HEAD");
    assert_eq!(target_revision_endpoint("HEAD~2...HEAD"), "HEAD");
    assert_eq!(target_revision_endpoint("..HEAD"), "HEAD");
    assert_eq!(target_revision_endpoint("HEAD.."), "HEAD");
    assert_eq!(target_revision_endpoint("c1"), "c1");
    assert_eq!(target_revision_endpoint(""), "HEAD");
}
