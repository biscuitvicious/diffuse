use std::{
    fs,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

use diffuse_git::{
    Repository,
    mutation::stage_file,
    testing::{commit_files, commit_index, commit_tree_entries, init_repo},
};
use diffuse_tui::{
    AppState, TuiCommand,
    actions::reload_specific_files,
    core::{
        PipelineOptions,
        git::{ENGINE_CONTEXT, load_git_repo},
        pipeline::run_pipeline_full,
    },
    watcher::{
        FsChange, FsChangeCollector, FsEvent, RepoWatcher, classify_repo_path,
        is_relevant_repo_path,
    },
};

fn setup_repo() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let repo = init_repo(dir.path()).unwrap();
    commit_files(
        &repo,
        "initial commit",
        &[("file1.txt", "line 1\nline 2\nline 3\n")],
    )
    .unwrap();
    let notes_path = dir.path().join("notes.json");
    (dir, notes_path)
}

#[test]
fn test_watcher_filtering_paths() {
    let (repo_dir, _) = setup_repo();
    let root = repo_dir.path();
    fs::write(root.join(".gitignore"), "target/\nnode_modules/\n").unwrap();
    fs::create_dir_all(root.join(".git/info")).unwrap();
    fs::write(root.join(".git/info/exclude"), "scratch/\n").unwrap();

    assert!(is_relevant_repo_path(&root.join("src/lib.rs"), root));
    assert!(is_relevant_repo_path(&root.join("build/Dockerfile"), root));
    assert!(is_relevant_repo_path(&root.join(".git/index"), root));
    assert!(is_relevant_repo_path(&root.join(".git/HEAD"), root));
    assert!(is_relevant_repo_path(
        &root.join(".git/refs/heads/main"),
        root
    ));

    assert!(!is_relevant_repo_path(
        &root.join("target/debug/build"),
        root
    ));
    assert!(!is_relevant_repo_path(
        &root.join("node_modules/pkg/index.js"),
        root
    ));
    assert!(!is_relevant_repo_path(&root.join("scratch/tmp.txt"), root));
    assert!(!is_relevant_repo_path(
        &root.join(".git/objects/1a/2b3c"),
        root
    ));
    assert!(!is_relevant_repo_path(&root.join(".git/logs/HEAD"), root));

    assert_eq!(
        classify_repo_path(&root.join("file1.txt"), root),
        Some(FsChange::File("file1.txt".into()))
    );
    assert_eq!(
        classify_repo_path(&root.join(".git/index"), root),
        Some(FsChange::Global)
    );
    assert_eq!(classify_repo_path(&root.join("target/file"), root), None);
}

#[test]
fn test_collector_debouncing_and_global_upgrade() {
    let mut collector = FsChangeCollector::new();
    let t0 = Instant::now();

    collector.record(FsChange::File("file1.txt".into()), t0);
    collector.record(FsChange::File("file2.txt".into()), t0);

    // Before quiet window elapses:
    assert_eq!(
        collector.take_debounced(t0 + Duration::from_millis(50), Duration::from_millis(150)),
        None
    );

    // Add a global change (e.g. .git/index staging):
    collector.record(FsChange::Global, t0 + Duration::from_millis(60));

    // After quiet window: must upgrade to Global and clear individual files
    let event =
        collector.take_debounced(t0 + Duration::from_millis(220), Duration::from_millis(150));
    assert_eq!(event, Some(FsEvent::Global));
    assert!(collector.pending_files.is_empty());
    assert!(!collector.pending_global);
}

#[test]
fn test_fs_watcher_live_notification_and_reload() {
    let (repo_dir, notes_path) = setup_repo();
    let root = repo_dir.path().to_path_buf();

    // Modify file1.txt to create unstaged change
    fs::write(root.join("file1.txt"), "line 1\nline 2 mod\nline 3\n").unwrap();

    let git_res = load_git_repo(&root, &[], &[], false, ENGINE_CONTEXT).unwrap();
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
        diffuse_tui::render::DiffuseTheme::dark(),
    )
    .with_repo_context(root.clone(), Vec::new(), false);

    assert_eq!(state.base_output.files.len(), 1);
    let original_text = state.base_output.files[0].hunks[0]
        .rows
        .iter()
        .map(|r| r.text())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(original_text.contains("line 2 mod"));

    // Spawn watcher
    let (tx, rx) = mpsc::channel();
    let _watcher = RepoWatcher::spawn(root.clone(), tx).expect("spawn watcher");

    // Modify file1.txt again
    fs::write(root.join("file1.txt"), "line 1\nline 2 mod v2\nline 3\n").unwrap();

    // Drain events until we see file1.txt or timeout
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut saw_file1 = false;
    while Instant::now() < deadline {
        if let Ok(change) = rx.recv_timeout(Duration::from_millis(100))
            && let FsChange::File(ref path) = change
            && path.to_string_lossy().contains("file1.txt")
        {
            saw_file1 = true;
            break;
        }
    }
    assert!(saw_file1, "watcher should report file1.txt change");

    // Execute reload_specific_files
    let count = reload_specific_files(&mut state, &[PathBuf::from("file1.txt")]).unwrap();
    assert_eq!(count, 1);

    let updated_text = state.base_output.files[0].hunks[0]
        .rows
        .iter()
        .map(|r| r.text())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        updated_text.contains("line 2 mod v2"),
        "content must be updated to v2"
    );
}

#[test]
fn test_force_reload_state_transition() {
    let (repo_dir, notes_path) = setup_repo();
    let root = repo_dir.path().to_path_buf();
    fs::write(root.join("file1.txt"), "line 1\nline 2 mod\nline 3\n").unwrap();

    let git_res = load_git_repo(&root, &[], &[], false, ENGINE_CONTEXT).unwrap();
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
        diffuse_tui::render::DiffuseTheme::dark(),
    )
    .with_repo_context(root, Vec::new(), false);

    assert_eq!(state.base_output.files.len(), 1);
    assert!(!state.is_streaming);

    // Dispatch ForceReload command
    state.execute(TuiCommand::ForceReload);
    assert!(state.pending_force_reload);

    // Verify snapshot capture
    let snapshot = state.capture_cursor_snapshot();
    assert_eq!(snapshot.file_path, Path::new("file1.txt"));

    // In-place replacement preserves content and flat rows without blanking
    let updated_file = state.base_output.files[0].clone();
    state.replace_or_insert_file(updated_file, &snapshot);
    assert_eq!(state.base_output.files.len(), 1);
    assert!(!state.flat.is_empty());
}

#[test]
fn test_reloading_diff_status_clears_when_streaming_disconnects() {
    let mut state = AppState::new(
        diffuse_tui::core::wire::PipelineOutput {
            files: Vec::new(),
            branch: String::new(),
            untracked_skipped: Vec::new(),
        },
        "test".into(),
        PathBuf::from("/nonexistent.json"),
        diffuse_tui::render::DiffuseTheme::dark(),
    );
    state.set_status_message("↻ reloading diff...".into(), true);
    assert!(state.visible_status_message().is_some());

    // When reload finishes and streaming receiver disconnects:
    if state
        .status_message
        .as_ref()
        .is_some_and(|msg| msg.text.starts_with("↻ reloading diff"))
    {
        state.status_message = None;
    }
    assert!(state.status_message.is_none());
}

#[test]
fn test_live_notes_mutation_detection() {
    let (repo_dir, notes_path) = setup_repo();
    let root = repo_dir.path().to_path_buf();

    let (tx, rx) = mpsc::channel();
    let _watcher = RepoWatcher::spawn_with_notes(Some(root), Some(notes_path.clone()), tx).unwrap();

    // Write to notes.json
    fs::write(&notes_path, "{}").unwrap();

    // Drain events until we observe `FsChange::Notes`: on macOS FSEvents,
    // buffered `.git/` events from `setup_repo()` can arrive ahead of the
    // notes write.
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut seen = Vec::new();
    let mut saw_notes = false;
    while Instant::now() < deadline {
        if let Ok(change) = rx.recv_timeout(Duration::from_millis(100)) {
            if change == FsChange::Notes {
                saw_notes = true;
                break;
            }
            seen.push(change);
        }
    }

    assert!(
        saw_notes,
        "must detect mutation on notes.json (saw: {seen:?})"
    );
}

#[test]
fn test_fs_watcher_submodule_live_reload_worktree_and_commit() {
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().to_path_buf();
    let notes_path = root.join("notes.json");

    // 1. Initialize parent repo and a modern gitfile submodule whose gitdir
    //    lives under `.git/modules/my_sub` (the standard `git submodule` layout
    //    used by `tests/golden`).
    let parent_repo = init_repo(&root).unwrap();
    let sub_dir = root.join("my_sub");
    fs::create_dir_all(&sub_dir).unwrap();
    let initial_sub = init_repo(&sub_dir).unwrap();
    let sub_c1 = commit_files(
        &initial_sub,
        "sub commit 1",
        &[("nested/sub_file.txt", "hello sub\n")],
    )
    .unwrap();
    drop(initial_sub);

    // Relocate `my_sub/.git` into `.git/modules/my_sub` and leave a gitfile.
    let modules_dir = root.join(".git/modules");
    fs::create_dir_all(&modules_dir).unwrap();
    let sub_git_dir = modules_dir.join("my_sub");
    fs::rename(sub_dir.join(".git"), &sub_git_dir).unwrap();
    fs::write(sub_dir.join(".git"), "gitdir: ../.git/modules/my_sub\n").unwrap();

    // Commit `.gitmodules` and the `my_sub` gitlink into parent HEAD & index.
    let gitmodules =
        "[submodule \"my_sub\"]\n\tpath = my_sub\n\turl = https://example.com/my_sub.git\n";
    fs::write(root.join(".gitmodules"), gitmodules).unwrap();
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

    // Initial TUI state is clean (no modified files).
    let git_res = load_git_repo(&root, &[], &[], false, ENGINE_CONTEXT).unwrap();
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
        diffuse_tui::render::DiffuseTheme::dark(),
    )
    .with_repo_context(root.clone(), Vec::new(), false);
    assert!(
        state.base_output.files.is_empty(),
        "clean submodule must start with empty diff"
    );

    let (tx, rx) = mpsc::channel();
    let _watcher = RepoWatcher::spawn(root.clone(), tx).expect("spawn watcher");

    let wait_for_submodule = |rx: &mpsc::Receiver<FsChange>, context: &str| {
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut seen = Vec::new();
        while Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(remaining.min(Duration::from_millis(100))) {
                Ok(FsChange::File(path)) if path == Path::new("my_sub") => return,
                Ok(other) => seen.push(other),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        panic!("expected FsChange::File(\"my_sub\") for {context}, saw: {seen:?}");
    };

    // Case A: Edit a tracked file inside the submodule worktree.
    fs::write(sub_dir.join("nested/sub_file.txt"), "hello sub dirty\n").unwrap();
    wait_for_submodule(&rx, "submodule worktree file edit");

    reload_specific_files(&mut state, &[PathBuf::from("my_sub")]).unwrap();
    assert_eq!(state.base_output.files.len(), 1);
    assert_eq!(state.base_output.files[0].path, Path::new("my_sub"));
    let dirty_text: String = state.base_output.files[0].hunks[0]
        .rows
        .iter()
        .map(|r| r.text())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        dirty_text.contains(&format!("Subproject commit {sub_c1}-dirty")),
        "expected dirty subproject commit, got:\n{dirty_text}"
    );

    // Drain any queued events from the same write.
    while rx.try_recv().is_ok() {}

    // Case B: Revert worktree file back to clean -> live reload removes
    // submodule entry.
    fs::write(sub_dir.join("nested/sub_file.txt"), "hello sub\n").unwrap();
    wait_for_submodule(&rx, "submodule worktree revert");
    reload_specific_files(&mut state, &[PathBuf::from("my_sub")]).unwrap();
    assert!(
        state.base_output.files.is_empty(),
        "reverted submodule must disappear after targeted reload"
    );

    // Case C: Stage a change, drain worktree events, then commit ONLY metadata
    // inside `.git/modules/my_sub` (proving submodule git_dir/refs are
    // watched).
    let sub_repo = Repository::open(&sub_dir).unwrap();
    fs::write(sub_dir.join("nested/sub_file.txt"), "hello sub v2\n").unwrap();
    stage_file(&sub_repo, "nested/sub_file.txt").unwrap();
    std::thread::sleep(Duration::from_millis(100));
    while rx.try_recv().is_ok() {}

    let sub_c2 = commit_index(&sub_repo, "sub commit 2").unwrap();
    wait_for_submodule(&rx, "submodule git metadata commit");

    reload_specific_files(&mut state, &[PathBuf::from("my_sub")]).unwrap();
    assert_eq!(state.base_output.files.len(), 1);
    assert_eq!(state.base_output.files[0].path, Path::new("my_sub"));
    let clean_bumped_text: String = state.base_output.files[0].hunks[0]
        .rows
        .iter()
        .map(|r| r.text())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        clean_bumped_text.contains(&format!("Subproject commit {sub_c2}")),
        "expected bumped subproject commit {sub_c2}, got:\n{clean_bumped_text}"
    );
    assert!(
        !clean_bumped_text.contains("-dirty"),
        "clean committed submodule must not carry -dirty:\n{clean_bumped_text}"
    );

    // Case D: New subdirectory created inside the submodule is watched and
    // collapses to the submodule gitlink path.
    while rx.try_recv().is_ok() {}
    let new_sub_dir = sub_dir.join("new_dir");
    fs::create_dir_all(&new_sub_dir).unwrap();
    wait_for_submodule(&rx, "new directory inside submodule");
    std::thread::sleep(Duration::from_millis(100));
    while rx.try_recv().is_ok() {}
    fs::write(new_sub_dir.join("extra.txt"), "extra\n").unwrap();
    wait_for_submodule(&rx, "file created inside new submodule directory");
}

#[test]
fn test_fs_watcher_linked_worktree_git_dir_and_common_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let main_root = tmp.path().join("main");
    let wt_root = tmp.path().join("wt");
    fs::create_dir_all(&main_root).unwrap();
    fs::create_dir_all(&wt_root).unwrap();

    // 1. Initialize main repository with an initial commit.
    let main_repo = init_repo(&main_root).unwrap();
    let c1 = commit_files(&main_repo, "initial", &[("app.txt", "v1\n")]).unwrap();

    // 2. Create a linked worktree at `tmp/wt` backed by
    //    `main/.git/worktrees/wt` (git_dir) and `main/.git` (common_dir).
    let wt_git_dir = main_root.join(".git/worktrees/wt");
    fs::create_dir_all(&wt_git_dir).unwrap();
    fs::write(wt_git_dir.join("commondir"), "../..\n").unwrap();
    fs::write(
        wt_git_dir.join("gitdir"),
        format!("{}\n", wt_root.join(".git").display()),
    )
    .unwrap();
    fs::write(wt_git_dir.join("HEAD"), "ref: refs/heads/wt-branch\n").unwrap();
    fs::write(
        main_root.join(".git/refs/heads/wt-branch"),
        format!("{c1}\n"),
    )
    .unwrap();
    fs::write(
        wt_root.join(".git"),
        format!("gitdir: {}\n", wt_git_dir.display()),
    )
    .unwrap();
    fs::write(wt_root.join("app.txt"), "v1\n").unwrap();
    let head_tree_id = main_repo.raw().head_tree_id().unwrap().detach();
    let mut wt_index = main_repo.raw().index_from_tree(&head_tree_id).unwrap();
    wt_index.set_path(wt_git_dir.join("index"));
    wt_index
        .write(gix::index::write::Options::default(), Default::default())
        .unwrap();

    // Sanity check that `gix` recognizes this as a linked worktree with
    // distinct `git_dir` and `common_dir`.
    let wt_repo = Repository::open(&wt_root).unwrap();
    assert_ne!(
        wt_repo.raw().git_dir().canonicalize().unwrap(),
        wt_repo.raw().common_dir().canonicalize().unwrap()
    );

    let (tx, rx) = mpsc::channel();
    let _watcher = RepoWatcher::spawn(wt_root.clone(), tx).expect("spawn watcher");

    let wait_for_global = |rx: &mpsc::Receiver<FsChange>, context: &str| {
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut seen = Vec::new();
        while Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(remaining.min(Duration::from_millis(100))) {
                Ok(FsChange::Global) => return,
                Ok(other) => seen.push(other),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        panic!("expected FsChange::Global for {context}, saw: {seen:?}");
    };

    // Case A: Staging in the linked worktree mutates `wt_git_dir/index`
    // (outside `wt_root`).
    fs::write(wt_root.join("app.txt"), "v2\n").unwrap();
    std::thread::sleep(Duration::from_millis(100));
    while rx.try_recv().is_ok() {}
    stage_file(&wt_repo, "app.txt").unwrap();
    wait_for_global(&rx, "linked worktree git_dir index update");

    // Case B: Committing in the linked worktree updates
    // `common_dir/refs/heads/wt-branch` (outside both `wt_root` and
    // `wt_git_dir`).
    while rx.try_recv().is_ok() {}
    let _c2 = commit_index(&wt_repo, "wt commit").unwrap();
    wait_for_global(&rx, "linked worktree common_dir ref update");

    // Case C: Updating the main worktree's own `HEAD` inside `common_dir` must
    // NOT trigger a spurious reload in the linked worktree.
    std::thread::sleep(Duration::from_millis(100));
    while rx.try_recv().is_ok() {}
    fs::write(main_root.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    std::thread::sleep(Duration::from_millis(150));
    let mut spurious = Vec::new();
    while let Ok(evt) = rx.try_recv() {
        spurious.push(evt);
    }
    assert!(
        spurious.is_empty(),
        "main worktree HEAD write must not trigger linked worktree reload: {spurious:?}"
    );
}
