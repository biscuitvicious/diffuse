use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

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

    assert_eq!(state.base_output.files.len(), 1);

    // Stage hunk
    let res = stage_action(&mut state, false);
    assert!(res.is_ok(), "staging hunk succeeded");

    // Reload diff for working directory - should be clean
    reload_diff(&mut state).unwrap();
    assert!(
        state.base_output.files.is_empty(),
        "working tree is now clean"
    );

    // Reload diff with staged: true
    let git_res_staged = load_git_repo(&repo_root, &[], &[], true, ENGINE_CONTEXT).unwrap();
    let out_staged = run_pipeline_full(
        &git_res_staged.diff,
        Some(git_res_staged.new_content),
        Some(git_res_staged.old_content),
        PipelineOptions::default(),
    );
    state.reload(out_staged);
    if let Some((_, cmp)) = state.spec.git_subject_mut() {
        *cmp = crate::core::GitCompare::Staged;
    }
    assert_eq!(state.base_output.files.len(), 1, "staged diff has 1 file");

    // Unstage hunk
    let res = unstage_action(&mut state, false);
    assert!(res.is_ok(), "unstaging succeeded");

    // Reload staged diff - should now be clean
    reload_diff(&mut state).unwrap();
    assert!(state.base_output.files.is_empty(), "index is now clean");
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

    assert_eq!(state.base_output.files.len(), 1);

    // Discard hunk
    let res = discard_action(&mut state, false);
    assert!(res.is_ok(), "discard succeeded");

    // Reload diff - working tree must now be clean
    reload_diff(&mut state).unwrap();
    assert!(
        state.base_output.files.is_empty(),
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
    toggle_staged_action(&mut state).unwrap();
    assert!(state.spec.is_staged());
    assert!(state.base_output.files.is_empty());

    // Toggle back to unstaged (working tree still has changes) -> success.
    toggle_staged_action(&mut state).unwrap();
    assert!(!state.spec.is_staged());
    assert_eq!(state.base_output.files.len(), 1, "unstaged view has 1 file");

    // 2. Stage hunk
    stage_action(&mut state, false).unwrap();
    // After staging, index has staged changes.
    // Toggle to staged:
    toggle_staged_action(&mut state).unwrap();
    assert!(state.spec.is_staged());
    assert_eq!(state.base_output.files.len(), 1, "staged view has 1 file");

    // 3. Now in staged view: toggle back to unstaged (which is now clean) ->
    //    switches to unstaged view (empty) without an error message.
    toggle_staged_action(&mut state).unwrap();
    assert!(!state.spec.is_staged(), "must switch to unstaged view");
    assert!(state.base_output.files.is_empty());

    // 4. Add new unstaged change to working tree
    fs::write(
        repo_root.join("file.rs"),
        "fn one() {\n    println!(\"1\");\n}\nfn two() { println!(\"2\"); }\n",
    )
    .unwrap();

    // Reload to pick up the new unstaged change.
    reload_diff(&mut state).unwrap();
    assert!(!state.spec.is_staged());
    assert_eq!(state.base_output.files.len(), 1, "unstaged view has 1 file");

    // 5. Viewing a commit range -> Err
    state.commit_range = Some("HEAD~1..HEAD".into());
    let err3 = toggle_staged_action(&mut state).unwrap_err();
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

    assert_eq!(state.base_output.files.len(), 2);
    let original_b_hunk = state
        .base_output
        .files
        .iter()
        .find(|f| f.path == Path::new("b.txt"))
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
    let count = reload_specific_files(&mut state, &[PathBuf::from("file.rs")]).unwrap();
    assert_eq!(count, 1);
    assert_eq!(state.base_output.files.len(), 2);

    let updated_file_rs = state
        .base_output
        .files
        .iter()
        .find(|f| f.path == Path::new("file.rs"))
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
        .base_output
        .files
        .iter()
        .find(|f| f.path == Path::new("b.txt"))
        .unwrap();
    assert_eq!(
        untouched_b.hunks[0].rows, original_b_hunk.rows,
        "b.txt must be untouched"
    );

    // 2. Revert b.txt back to original
    fs::write(repo_root.join("b.txt"), "original b\n").unwrap();

    // Reload b.txt -> since it has no diff hunks, it must be removed from
    // output.files
    let count2 = reload_specific_files(&mut state, &[PathBuf::from("b.txt")]).unwrap();
    assert_eq!(count2, 1);
    assert_eq!(
        state.base_output.files.len(),
        1,
        "clean b.txt must be removed"
    );
    assert_eq!(state.base_output.files[0].path, Path::new("file.rs"));

    // 3. Reload empty list
    assert_eq!(reload_specific_files(&mut state, &[]).unwrap(), 0);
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
    let spec = diffuse_core::ReviewSpec::git(
        &repo_root,
        diffuse_core::GitCompare::Worktree,
        vec![OsString::from("clean.rs")],
        Some(diffuse_core::NotesScope::new(
            notes_path.clone(),
            "test",
            None,
        )),
    );
    let mut state = AppState::from_spec(
        diffuse_core::wire::PipelineOutput {
            files: Vec::new(),
            branch: String::new(),
            untracked_skipped: Vec::new(),
        },
        spec,
        crate::render::DiffuseTheme::dark(),
    );

    reload_diff(&mut state).unwrap();
    assert_eq!(
        state.base_output.files.len(),
        1,
        "reload_diff must not leak unrelated dirty files when pathspecs are set"
    );
    assert_eq!(state.base_output.files[0].path, Path::new("clean.rs"));
    assert_eq!(
        state.base_output.files[0].status,
        diffuse_core::FileStatus::Unmodified
    );

    // Toggling to staged must also preserve pathspecs and not leak staged.rs.
    toggle_staged_action(&mut state).unwrap();
    assert!(state.spec.is_staged());
    assert_eq!(
        state.base_output.files.len(),
        1,
        "toggle_staged_action must preserve pathspecs"
    );
    assert_eq!(state.base_output.files[0].path, Path::new("clean.rs"));
    assert_eq!(
        state.base_output.files[0].status,
        diffuse_core::FileStatus::Unmodified
    );

    // 2. State scoped to explicit file `file.rs`: reverting it on disk must
    //    keep it visible as Unmodified on targeted reload.
    let spec_file = diffuse_core::ReviewSpec::git(
        &repo_root,
        diffuse_core::GitCompare::Worktree,
        vec![OsString::from("file.rs")],
        Some(diffuse_core::NotesScope::new(notes_path, "test", None)),
    );
    let mut state2 = AppState::from_spec(
        diffuse_core::wire::PipelineOutput {
            files: Vec::new(),
            branch: String::new(),
            untracked_skipped: Vec::new(),
        },
        spec_file,
        crate::render::DiffuseTheme::dark(),
    );
    reload_diff(&mut state2).unwrap();
    assert_eq!(state2.base_output.files.len(), 1);
    assert_eq!(
        state2.base_output.files[0].status,
        diffuse_core::FileStatus::Modified
    );

    // Revert file.rs to HEAD content.
    let head_bytes = repo.load_blob("HEAD", "file.rs").unwrap().data;
    fs::write(repo_root.join("file.rs"), head_bytes).unwrap();
    reload_specific_files(&mut state2, &[PathBuf::from("file.rs")]).unwrap();
    assert_eq!(state2.base_output.files.len(), 1);
    assert_eq!(state2.base_output.files[0].path, Path::new("file.rs"));
    assert_eq!(
        state2.base_output.files[0].status,
        diffuse_core::FileStatus::Unmodified
    );
}

#[test]
fn test_undo_git_stage_unstage_and_discard() {
    use crate::command::TuiCommand;

    let (repo_dir, notes_path) = setup_test_git_repo();
    let repo_root = repo_dir.path().to_path_buf();
    let original_worktree = fs::read(repo_root.join("file.rs")).unwrap();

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

    // Move onto a hunk row.
    state.row_idx = state
        .flat
        .iter()
        .position(|r| matches!(r.kind, crate::types::FlatRowKind::DiffRow { .. }))
        .unwrap();

    // 1. Stage hunk -> status mentions Ctrl+z -> Undo restores unstaged diff.
    state.execute(TuiCommand::Stage);
    assert!(
        state
            .status_message
            .as_ref()
            .unwrap()
            .text
            .contains("Ctrl+z to undo"),
        "expected undo hint, got {:?}",
        state.status_message
    );
    assert!(state.base_output.files.is_empty());

    state.execute(TuiCommand::Undo);
    assert_eq!(state.base_output.files.len(), 1);
    assert!(state.last_undo.is_none());

    // Second undo does nothing and reports nothing to undo.
    state.execute(TuiCommand::Undo);
    assert!(
        state
            .status_message
            .as_ref()
            .unwrap()
            .text
            .contains("nothing to undo")
    );

    // 2. Stage hunk, switch to staged view, unstage hunk -> Undo re-stages it.
    state.row_idx = state
        .flat
        .iter()
        .position(|r| matches!(r.kind, crate::types::FlatRowKind::DiffRow { .. }))
        .unwrap();
    state.execute(TuiCommand::Stage);
    toggle_staged_action(&mut state).unwrap();
    assert_eq!(state.base_output.files.len(), 1);
    state.row_idx = state
        .flat
        .iter()
        .position(|r| matches!(r.kind, crate::types::FlatRowKind::DiffRow { .. }))
        .unwrap();
    state.execute(TuiCommand::Unstage);
    assert!(state.base_output.files.is_empty());
    state.execute(TuiCommand::Undo);
    assert_eq!(state.base_output.files.len(), 1);

    // 3. Unstage whole file -> Undo re-stages it.
    state.execute(TuiCommand::UnstageFile);
    assert!(state.base_output.files.is_empty());
    state.execute(TuiCommand::Undo);
    assert_eq!(state.base_output.files.len(), 1);

    // 4. Unstage file cleanly and switch back to unstaged view, then discard
    //    hunk.
    state.execute(TuiCommand::UnstageFile);
    toggle_staged_action(&mut state).unwrap();
    assert_eq!(state.base_output.files.len(), 1);
    state.row_idx = state
        .flat
        .iter()
        .position(|r| matches!(r.kind, crate::types::FlatRowKind::DiffRow { .. }))
        .unwrap();
    state.execute(TuiCommand::Discard);
    assert_ne!(
        fs::read(repo_root.join("file.rs")).unwrap(),
        original_worktree
    );
    assert!(
        state
            .status_message
            .as_ref()
            .unwrap()
            .text
            .contains("Ctrl+z to undo")
    );
    state.execute(TuiCommand::Undo);
    assert_eq!(
        fs::read(repo_root.join("file.rs")).unwrap(),
        original_worktree
    );
    assert_eq!(state.base_output.files.len(), 1);

    // 5. Discard whole file -> Undo restores exact working-tree bytes.
    state.execute(TuiCommand::DiscardFile);
    assert_ne!(
        fs::read(repo_root.join("file.rs")).unwrap(),
        original_worktree
    );
    state.execute(TuiCommand::Undo);
    assert_eq!(
        fs::read(repo_root.join("file.rs")).unwrap(),
        original_worktree
    );
    assert_eq!(state.base_output.files.len(), 1);

    // 6. Discard untracked file -> Undo recreates it with exact bytes.
    let untracked = repo_root.join("new_file.txt");
    fs::write(&untracked, b"hello untracked\n").unwrap();
    reload_diff(&mut state).unwrap();
    let new_idx = state
        .base_output
        .files
        .iter()
        .position(|f| f.path == Path::new("new_file.txt"))
        .unwrap();
    state.row_idx = state
        .flat
        .iter()
        .position(|r| r.file_idx == new_idx)
        .unwrap();
    state.execute(TuiCommand::DiscardFile);
    assert!(!untracked.exists());
    state.execute(TuiCommand::Undo);
    assert_eq!(fs::read(&untracked).unwrap(), b"hello untracked\n");
    // Cursor jumps back to the restored untracked file.
    assert_eq!(
        state.current_file().map(|f| f.path.as_path()),
        Some(Path::new("new_file.txt"))
    );

    // 7. Discard hunk in file.rs, move cursor to new_file.txt, Undo -> jumps
    //    back to file.rs.
    let file_idx = state
        .base_output
        .files
        .iter()
        .position(|f| f.path == Path::new("file.rs"))
        .unwrap();
    state.row_idx = state
        .flat
        .iter()
        .position(|r| {
            r.file_idx == file_idx && matches!(r.kind, crate::types::FlatRowKind::DiffRow { .. })
        })
        .unwrap();
    state.execute(TuiCommand::Discard);
    let other_idx = state
        .base_output
        .files
        .iter()
        .position(|f| f.path == Path::new("new_file.txt"))
        .unwrap();
    state.row_idx = state
        .flat
        .iter()
        .position(|r| r.file_idx == other_idx)
        .unwrap();
    assert_eq!(
        state.current_file().map(|f| f.path.as_path()),
        Some(Path::new("new_file.txt"))
    );
    state.execute(TuiCommand::Undo);
    assert_eq!(
        state.current_file().map(|f| f.path.as_path()),
        Some(Path::new("file.rs"))
    );
}

#[test]
fn test_toggle_staged_for_single_ref_and_header_render() {
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    use diffuse_git::testing::commit_files;

    let tmp = tempfile::tempdir().unwrap();
    let repo_root = tmp.path().to_path_buf();
    let repo = init_repo(&repo_root).unwrap();
    commit_files(
        &repo,
        "c1",
        &[("a.rs", "fn a() {}\n"), ("b.rs", "fn b() {}\n")],
    )
    .unwrap();
    commit_files(&repo, "c2", &[("a.rs", "fn a() { 1; }\n")]).unwrap();

    // Stage a change to b.rs, make an unstaged edit to a.rs, and add an
    // untracked file.
    fs::write(repo_root.join("b.rs"), "fn b() { 2; }\n").unwrap();
    diffuse_git::stage_file(&repo, "b.rs").unwrap();
    fs::write(repo_root.join("a.rs"), "fn a() { 1; }\nfn wt_only() {}\n").unwrap();
    fs::write(repo_root.join("untracked.rs"), "fn u() {}\n").unwrap();

    let notes_path = repo_root.join("notes.json");
    let compare = diffuse_core::GitCompare::resolve(&repo, &["HEAD~1".to_string()], false);
    let git_res =
        load_git_compare_with_notes(&repo_root, &compare, &[], ENGINE_CONTEXT, None, None, None)
            .unwrap();
    let out = run_pipeline_full(
        &git_res.diff,
        Some(git_res.new_content),
        Some(git_res.old_content),
        PipelineOptions::default(),
    );
    let spec = diffuse_core::ReviewSpec::git(
        &repo_root,
        compare,
        Vec::new(),
        Some(diffuse_core::NotesScope::new(notes_path, "test", None)),
    );
    let mut state = AppState::from_spec(out, spec, crate::render::DiffuseTheme::dark());

    let render_header = |s: &mut AppState| -> String {
        let buf = s.render_to_buffer(100, 20);
        (0..100)
            .map(|x| buf[(x, 0)].symbol())
            .collect::<Vec<_>>()
            .join("")
    };

    // Initial state: `diffuse HEAD~1` (RevToWorktree) includes a.rs (with
    // unstaged edit), b.rs (staged), and untracked.rs.
    assert!(!state.spec.is_staged());
    let header_wt = render_header(&mut state);
    assert!(
        header_wt.contains("HEAD~1.."),
        "header must display base ref in RevToWorktree mode, got: {header_wt}"
    );
    assert!(
        !header_wt.contains("(staged)"),
        "header must not display (staged) in RevToWorktree mode, got: {header_wt}"
    );
    let all_text_wt = state
        .base_output
        .files
        .iter()
        .flat_map(|f| f.hunks.iter())
        .flat_map(|h| h.rows.iter())
        .map(|r| r.text())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(all_text_wt.contains("wt_only"));
    assert!(
        state
            .base_output
            .files
            .iter()
            .any(|f| f.path == Path::new("untracked.rs"))
    );

    // Press 't': switch to diffing HEAD~1 against the index.
    crate::event::handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE)),
    );
    assert!(
        state.status_message.is_none(),
        "pressing 't' on `diffuse <ref>` must succeed, got: {:?}",
        state.status_message
    );
    assert!(
        state.spec.is_staged(),
        "pressing 't' must enter staged mode"
    );
    let header_idx = render_header(&mut state);
    assert!(
        header_idx.contains("HEAD~1.. (staged)"),
        "header must display `HEAD~1.. (staged)` after toggling, got: {header_idx}"
    );
    let all_text_idx = state
        .base_output
        .files
        .iter()
        .flat_map(|f| f.hunks.iter())
        .flat_map(|h| h.rows.iter())
        .map(|r| r.text())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        all_text_idx.contains("fn a() { 1; }"),
        "staged ref view must include HEAD~1..HEAD change: {all_text_idx}"
    );
    assert!(
        all_text_idx.contains("fn b() { 2; }"),
        "staged ref view must include staged index change: {all_text_idx}"
    );
    assert!(
        !all_text_idx.contains("wt_only"),
        "staged ref view must exclude unstaged working-tree edits: {all_text_idx}"
    );
    assert!(
        !state
            .base_output
            .files
            .iter()
            .any(|f| f.path == Path::new("untracked.rs")),
        "staged ref view must exclude untracked files"
    );

    // Press 't' again: switch back to diffing HEAD~1 against the working tree.
    crate::event::handle_event(
        &mut state,
        Event::Key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE)),
    );
    assert!(state.status_message.is_none());
    assert!(!state.spec.is_staged());
    let header_back = render_header(&mut state);
    assert!(header_back.contains("HEAD~1.."));
    assert!(!header_back.contains("(staged)"));
    assert!(
        state
            .base_output
            .files
            .iter()
            .any(|f| f.path == Path::new("untracked.rs")),
        "toggling back must restore working-tree view including untracked files"
    );

    // On-demand expansion of a lazily collapsed file in RevToIndex mode must
    // load the index blob rather than the working-tree file.
    toggle_staged_action(&mut state).unwrap();
    let a_idx = state
        .base_output
        .files
        .iter()
        .position(|f| f.path == Path::new("a.rs"))
        .unwrap();
    state.base_output.files[a_idx].hunks.clear();
    state.base_output.files[a_idx].raw_source = Some(diffuse_core::wire::RawFileSource::Git {
        path: PathBuf::from("a.rs"),
        old_path: None,
        status: "modified".to_string(),
    });
    let loaded = state
        .render_file_on_demand_sync(a_idx)
        .expect("on-demand load in RevToIndex mode must succeed");
    let loaded_text = loaded
        .hunks
        .iter()
        .flat_map(|h| h.rows.iter())
        .map(|r| r.text())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        loaded_text.contains("fn a() { 1; }"),
        "on-demand load must include HEAD~1..index change: {loaded_text}"
    );
    assert!(
        !loaded_text.contains("wt_only"),
        "on-demand load in RevToIndex mode must exclude unstaged working-tree edit: {loaded_text}"
    );

    // Starting directly from `diffuse --staged HEAD~1 -- a.rs` preserves both
    // the base ref and pathspecs across 't'.
    let spec_idx = diffuse_core::ReviewSpec::git(
        &repo_root,
        diffuse_core::GitCompare::RevToIndex {
            base: "HEAD~1".to_string(),
        },
        vec![OsString::from("a.rs")],
        None,
    );
    let mut state_idx = AppState::from_spec(
        diffuse_core::wire::PipelineOutput {
            files: Vec::new(),
            branch: String::new(),
            untracked_skipped: Vec::new(),
        },
        spec_idx,
        crate::render::DiffuseTheme::dark(),
    );
    reload_diff(&mut state_idx).unwrap();
    assert_eq!(state_idx.base_output.files.len(), 1);
    assert_eq!(state_idx.base_output.files[0].path, Path::new("a.rs"));
    toggle_staged_action(&mut state_idx).unwrap();
    assert_eq!(
        state_idx.spec.compare(),
        Some(&diffuse_core::GitCompare::RevToWorktree {
            base: "HEAD~1".to_string(),
        })
    );
    assert_eq!(state_idx.base_output.files.len(), 1);
    assert_eq!(state_idx.base_output.files[0].path, Path::new("a.rs"));
}
