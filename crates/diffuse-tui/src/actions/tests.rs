use std::{fs, path::PathBuf};

use diffuse_git::testing::{commit_files, init_repo};

use super::*;
use crate::core::git::load_git_repo;

#[test]
fn test_parse_hunk_header() {
    assert_eq!(
        parse_hunk_header("@@ -10,5 +20,8 @@ fn test()"),
        Some((10, 20))
    );
    assert_eq!(parse_hunk_header("@@ -1 +1 @@"), Some((1, 1)));
    assert_eq!(parse_hunk_header("invalid"), None);
}

fn setup_test_git_repo() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let repo = init_repo(dir.path()).unwrap();
    commit_files(&repo, "init", &[("file.rs", "fn one() {}\nfn two() {}\n")]).unwrap();

    // Modify file.rs
    fs::write(
        dir.path().join("file.rs"),
        "fn one() {\n    println!(\"1\");\n}\nfn two() {}\n",
    )
    .unwrap();

    let notes_path = dir.path().join("notes.json");
    (dir, notes_path)
}

#[test]
fn test_git_stage_unstage_reload_flow() {
    let (repo_dir, notes_path) = setup_test_git_repo();
    let repo_root = repo_dir.path().to_path_buf();
    let git_res = load_git_repo(&repo_root, &[], &[], false, ENGINE_CONTEXT).unwrap();
    let out = run_pipeline_full(
        &git_res.diff,
        Some(git_res.new_content),
        Some(git_res.old_content),
        PipelineOptions::default(),
    );

    let mut state = AppState::new(
        out,
        "test".into(),
        notes_path,
        crate::render::DiffuseTheme::dark(),
    )
    .with_repo_context(repo_root.clone(), Vec::new(), false);

    assert_eq!(state.output.files.len(), 1);

    // Stage hunk
    let res = stage_action(&mut state, &repo_root, false);
    assert!(res.is_ok(), "staging hunk succeeded");

    // Reload diff for working directory - should be clean
    reload_diff(&mut state, &repo_root, &[]).unwrap();
    assert!(state.output.files.is_empty(), "working tree is now clean");

    // Reload diff with staged: true
    let git_res_staged = load_git_repo(&repo_root, &[], &[], true, ENGINE_CONTEXT).unwrap();
    let out_staged = run_pipeline_full(
        &git_res_staged.diff,
        Some(git_res_staged.new_content),
        Some(git_res_staged.old_content),
        PipelineOptions::default(),
    );
    state.reload(out_staged);
    state.target.staged = true;
    assert_eq!(state.output.files.len(), 1, "staged diff has 1 file");

    // Unstage hunk
    let res = unstage_action(&mut state, &repo_root, false);
    assert!(res.is_ok(), "unstaging succeeded");

    // Reload staged diff - should now be clean
    reload_diff(&mut state, &repo_root, &[]).unwrap();
    assert!(state.output.files.is_empty(), "index is now clean");
}

#[test]
fn test_git_discard_flow() {
    let (repo_dir, notes_path) = setup_test_git_repo();
    let repo_root = repo_dir.path().to_path_buf();
    let git_res = load_git_repo(&repo_root, &[], &[], false, ENGINE_CONTEXT).unwrap();
    let out = run_pipeline_full(
        &git_res.diff,
        Some(git_res.new_content),
        Some(git_res.old_content),
        PipelineOptions::default(),
    );

    let mut state = AppState::new(
        out,
        "test".into(),
        notes_path,
        crate::render::DiffuseTheme::dark(),
    )
    .with_repo_context(repo_root.clone(), Vec::new(), false);

    assert_eq!(state.output.files.len(), 1);

    // Discard hunk
    let res = discard_action(&mut state, &repo_root, false);
    assert!(res.is_ok(), "discard succeeded");

    // Reload diff - working tree must now be clean
    reload_diff(&mut state, &repo_root, &[]).unwrap();
    assert!(
        state.output.files.is_empty(),
        "working tree is clean after discard"
    );
}

#[test]
fn test_toggle_staged_action_flow() {
    let (repo_dir, notes_path) = setup_test_git_repo();
    let repo_root = repo_dir.path().to_path_buf();
    let git_res = load_git_repo(&repo_root, &[], &[], false, ENGINE_CONTEXT).unwrap();
    let out = run_pipeline_full(
        &git_res.diff,
        Some(git_res.new_content),
        Some(git_res.old_content),
        PipelineOptions::default(),
    );

    let mut state = AppState::new(
        out,
        "test".into(),
        notes_path,
        crate::render::DiffuseTheme::dark(),
    )
    .with_repo_context(repo_root.clone(), Vec::new(), false);

    // 1. Initially unstaged: toggle when staged has NO changes -> switches to
    //    staged view (empty) without an error message.
    let git_revs = state.git_revs.clone();
    toggle_staged_action(&mut state, &repo_root, &git_revs).unwrap();
    assert!(state.target.is_staged());
    assert!(state.output.files.is_empty());

    // Toggle back to unstaged (working tree still has changes) -> success.
    let git_revs = state.git_revs.clone();
    toggle_staged_action(&mut state, &repo_root, &git_revs).unwrap();
    assert!(!state.target.is_staged());
    assert_eq!(state.output.files.len(), 1, "unstaged view has 1 file");

    // 2. Stage hunk
    stage_action(&mut state, &repo_root, false).unwrap();
    // After staging, index has staged changes.
    // Toggle to staged:
    let git_revs = state.git_revs.clone();
    toggle_staged_action(&mut state, &repo_root, &git_revs).unwrap();
    assert!(state.target.is_staged());
    assert_eq!(state.output.files.len(), 1, "staged view has 1 file");

    // 3. Now in staged view: toggle back to unstaged (which is now clean) ->
    //    switches to unstaged view (empty) without an error message.
    let git_revs = state.git_revs.clone();
    toggle_staged_action(&mut state, &repo_root, &git_revs).unwrap();
    assert!(!state.target.is_staged(), "must switch to unstaged view");
    assert!(state.output.files.is_empty());

    // 4. Add new unstaged change to working tree
    fs::write(
        repo_root.join("file.rs"),
        "fn one() {\n    println!(\"1\");\n}\nfn two() { println!(\"2\"); }\n",
    )
    .unwrap();

    // Reload to pick up the new unstaged change.
    let git_revs = state.git_revs.clone();
    reload_diff(&mut state, &repo_root, &git_revs).unwrap();
    assert!(!state.target.is_staged());
    assert_eq!(state.output.files.len(), 1, "unstaged view has 1 file");

    // 5. Viewing a commit range -> Err
    state.commit_range = Some("HEAD~1..HEAD".into());
    let git_revs = state.git_revs.clone();
    let err3 = toggle_staged_action(&mut state, &repo_root, &git_revs).unwrap_err();
    assert!(err3.contains("commit range"));
}

#[test]
fn test_reload_specific_files() {
    use crate::actions::reload_specific_files;
    use std::fs;

    let (repo_dir, notes_path) = setup_test_git_repo();
    let repo_root = repo_dir.path().to_path_buf();

    // Create a second file in git repo
    fs::write(repo_root.join("b.txt"), "original b\n").unwrap();
    let repo = diffuse_git::Repository::open(&repo_root).unwrap();
    diffuse_git::testing::commit_files(&repo, "commit b", &[("b.txt", "original b\n")]).unwrap();

    // Modify both file.rs and b.txt
    fs::write(
        repo_root.join("file.rs"),
        "fn one() {\n    println!(\"modified\");\n}\n",
    )
    .unwrap();
    fs::write(repo_root.join("b.txt"), "modified b\n").unwrap();

    let git_res = load_git_repo(&repo_root, &[], &[], false, ENGINE_CONTEXT).unwrap();
    let out = run_pipeline_full(
        &git_res.diff,
        Some(git_res.new_content),
        Some(git_res.old_content),
        PipelineOptions::default(),
    );

    let mut state = AppState::new(
        out,
        "test".into(),
        notes_path,
        crate::render::DiffuseTheme::dark(),
    )
    .with_repo_context(repo_root.clone(), Vec::new(), false);

    assert_eq!(state.output.files.len(), 2);
    let original_b_hunk = state
        .output
        .files
        .iter()
        .find(|f| f.path == "b.txt")
        .unwrap()
        .hunks[0]
        .clone();

    // 1. Modify only file.rs on disk again
    fs::write(
        repo_root.join("file.rs"),
        "fn one() {\n    println!(\"modified v2\");\n}\n",
    )
    .unwrap();

    // Reload only file.rs
    let count =
        reload_specific_files(&mut state, &repo_root, &[], &["file.rs".to_string()]).unwrap();
    assert_eq!(count, 1);
    assert_eq!(state.output.files.len(), 2);

    let updated_file_rs = state
        .output
        .files
        .iter()
        .find(|f| f.path == "file.rs")
        .unwrap();
    let all_text = updated_file_rs.hunks[0]
        .rows
        .iter()
        .map(|r| r.text())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        all_text.contains("modified v2"),
        "file.rs must have v2 content"
    );

    let untouched_b = state
        .output
        .files
        .iter()
        .find(|f| f.path == "b.txt")
        .unwrap();
    assert_eq!(
        untouched_b.hunks[0].rows, original_b_hunk.rows,
        "b.txt must be untouched"
    );

    // 2. Revert b.txt back to original
    fs::write(repo_root.join("b.txt"), "original b\n").unwrap();

    // Reload b.txt -> since it has no diff hunks, it must be removed from
    // output.files
    let count2 =
        reload_specific_files(&mut state, &repo_root, &[], &["b.txt".to_string()]).unwrap();
    assert_eq!(count2, 1);
    assert_eq!(state.output.files.len(), 1, "clean b.txt must be removed");
    assert_eq!(state.output.files[0].path, "file.rs");

    // 3. Reload empty list
    assert_eq!(
        reload_specific_files(&mut state, &repo_root, &[], &[]).unwrap(),
        0
    );
}

#[test]
fn test_reload_diff_and_toggle_staged_preserve_pathspecs() {
    use crate::actions::{reload_diff, reload_specific_files, toggle_staged_action};
    use std::fs;

    let (repo_dir, notes_path) = setup_test_git_repo();
    let repo_root = repo_dir.path().to_path_buf();
    let repo = diffuse_git::Repository::open(&repo_root).unwrap();

    diffuse_git::testing::commit_files(
        &repo,
        "add clean and staged files",
        &[
            ("clean.rs", "fn clean() {}\n"),
            ("staged.rs", "fn staged_v1() {}\n"),
        ],
    )
    .unwrap();

    // Unstaged change to file.rs, staged change to staged.rs, clean.rs
    // untouched.
    fs::write(
        repo_root.join("file.rs"),
        "fn one() {\n    println!(\"unstaged\");\n}\n",
    )
    .unwrap();
    fs::write(repo_root.join("staged.rs"), "fn staged_v2() {}\n").unwrap();
    diffuse_git::stage_file(&repo, "staged.rs").unwrap();

    // 1. State scoped to explicit unmodified file `clean.rs`.
    let target = diffuse_core::ReviewTarget::from_parts(
        diffuse_core::Repo::from_root(&repo_root),
        Vec::new(),
        vec!["clean.rs".to_string()],
        false,
    );
    let mut state = AppState::new(
        diffuse_core::wire::PipelineOutput {
            files: Vec::new(),
            branch: String::new(),
            untracked_skipped: Vec::new(),
        },
        "test".into(),
        notes_path.clone(),
        crate::render::DiffuseTheme::dark(),
    )
    .with_target(target);

    reload_diff(&mut state, &repo_root, &[]).unwrap();
    assert_eq!(
        state.output.files.len(),
        1,
        "reload_diff must not leak unrelated dirty files when pathspecs are set"
    );
    assert_eq!(state.output.files[0].path, "clean.rs");
    assert_eq!(
        state.output.files[0].status,
        diffuse_core::FileStatus::Unmodified
    );

    // Toggling to staged must also preserve pathspecs and not leak staged.rs.
    toggle_staged_action(&mut state, &repo_root, &[]).unwrap();
    assert!(state.target.is_staged());
    assert_eq!(
        state.output.files.len(),
        1,
        "toggle_staged_action must preserve pathspecs"
    );
    assert_eq!(state.output.files[0].path, "clean.rs");
    assert_eq!(
        state.output.files[0].status,
        diffuse_core::FileStatus::Unmodified
    );

    // 2. State scoped to explicit file `file.rs`: reverting it on disk must
    //    keep it visible as Unmodified on targeted reload.
    let target_file = diffuse_core::ReviewTarget::from_parts(
        diffuse_core::Repo::from_root(&repo_root),
        Vec::new(),
        vec!["file.rs".to_string()],
        false,
    );
    let mut state2 = AppState::new(
        diffuse_core::wire::PipelineOutput {
            files: Vec::new(),
            branch: String::new(),
            untracked_skipped: Vec::new(),
        },
        "test".into(),
        notes_path,
        crate::render::DiffuseTheme::dark(),
    )
    .with_target(target_file);
    reload_diff(&mut state2, &repo_root, &[]).unwrap();
    assert_eq!(state2.output.files.len(), 1);
    assert_eq!(
        state2.output.files[0].status,
        diffuse_core::FileStatus::Modified
    );

    // Revert file.rs to HEAD content.
    let head_bytes = repo.load_blob("HEAD", "file.rs").unwrap().data;
    fs::write(repo_root.join("file.rs"), head_bytes).unwrap();
    reload_specific_files(&mut state2, &repo_root, &[], &["file.rs".to_string()]).unwrap();
    assert_eq!(state2.output.files.len(), 1);
    assert_eq!(state2.output.files[0].path, "file.rs");
    assert_eq!(
        state2.output.files[0].status,
        diffuse_core::FileStatus::Unmodified
    );
}
