use std::path::{Path, PathBuf};

use super::is_relevant_repo_path;

#[test]
fn test_relevant_path_accepts_working_tree_files() {
    let root = Path::new("/workspace/project");
    assert!(is_relevant_repo_path(
        Path::new("/workspace/project/src/lib.rs"),
        root
    ));
    assert!(is_relevant_repo_path(
        Path::new("/workspace/project/README.md"),
        root
    ));
    assert!(is_relevant_repo_path(
        Path::new("/workspace/project/crates/core/src/parser.rs"),
        root
    ));
}

#[test]
fn test_relevant_path_accepts_git_index_and_head() {
    let root = Path::new("/workspace/project");
    assert!(is_relevant_repo_path(
        Path::new("/workspace/project/.git/index"),
        root
    ));
    assert!(is_relevant_repo_path(
        Path::new("/workspace/project/.git/HEAD"),
        root
    ));
    assert!(is_relevant_repo_path(
        Path::new("/workspace/project/.git/MERGE_HEAD"),
        root
    ));
}

#[test]
fn test_relevant_path_accepts_git_branch_refs() {
    let root = Path::new("/workspace/project");
    assert!(is_relevant_repo_path(
        Path::new("/workspace/project/.git/refs/heads/main"),
        root
    ));
    assert!(is_relevant_repo_path(
        Path::new("/workspace/project/.git/refs/heads/feature"),
        root
    ));
}

#[test]
fn test_relevant_path_rejects_git_objects_and_pack() {
    let root = Path::new("/workspace/project");
    assert!(!is_relevant_repo_path(
        Path::new("/workspace/project/.git/objects/1a/2b3c4d"),
        root
    ));
    assert!(!is_relevant_repo_path(
        Path::new("/workspace/project/.git/objects/pack/pack-1234.pack"),
        root
    ));
}

#[test]
fn test_relevant_path_rejects_git_logs_and_hooks() {
    let root = Path::new("/workspace/project");
    assert!(!is_relevant_repo_path(
        Path::new("/workspace/project/.git/logs/HEAD"),
        root
    ));
    assert!(!is_relevant_repo_path(
        Path::new("/workspace/project/.git/logs/refs/heads/main"),
        root
    ));
    assert!(!is_relevant_repo_path(
        Path::new("/workspace/project/.git/hooks/pre-commit"),
        root
    ));
}

#[test]
fn test_relevant_path_uses_gitignore_and_info_exclude() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let repo = diffuse_git::testing::init_repo(root).unwrap();
    diffuse_git::testing::commit_files(
        &repo,
        "init",
        &[
            (".gitignore", "custom_out/\n*.log\n"),
            ("build/Dockerfile", "FROM scratch\n"),
            ("target/tracked.txt", "kept\n"),
        ],
    )
    .unwrap();
    std::fs::create_dir_all(root.join(".git/info")).unwrap();
    std::fs::write(root.join(".git/info/exclude"), "local_scratch/\n").unwrap();

    // Common directory names like `build/`, `dist/`, `target/`, `node_modules/`
    // are NOT hardcoded-ignored: they are accepted unless excluded by git.
    assert!(is_relevant_repo_path(&root.join("build/Dockerfile"), root));
    assert!(is_relevant_repo_path(&root.join("dist/bundle.js"), root));
    assert!(is_relevant_repo_path(
        &root.join("node_modules/pkg/index.js"),
        root
    ));

    // Paths matched by `.gitignore` or `.git/info/exclude` are rejected.
    assert!(!is_relevant_repo_path(
        &root.join("custom_out/nested/artifact.bin"),
        root
    ));
    assert!(!is_relevant_repo_path(&root.join("src/debug.log"), root));
    assert!(!is_relevant_repo_path(
        &root.join("local_scratch/notes.tmp"),
        root
    ));

    // A file force-tracked in the index stays relevant even if `.gitignore`
    // later matches its parent directory.
    std::fs::write(root.join(".gitignore"), "custom_out/\n*.log\ntarget/\n").unwrap();
    assert!(is_relevant_repo_path(
        &root.join("target/tracked.txt"),
        root
    ));
    assert!(!is_relevant_repo_path(
        &root.join("target/untracked.bin"),
        root
    ));
}

#[test]
fn test_relevant_path_rejects_outside_repo_or_root() {
    let root = Path::new("/workspace/project");
    assert!(!is_relevant_repo_path(
        Path::new("/workspace/other/file.txt"),
        root
    ));
    assert!(!is_relevant_repo_path(
        Path::new("/workspace/project"),
        root
    ));
}

#[test]
fn test_repo_watcher_spawns_and_detects_mutation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let (tx, rx) = std::sync::mpsc::channel();
    let _watcher = super::RepoWatcher::spawn(root.clone(), tx).expect("spawn watcher");

    // Write a file in the tempdir
    let file = root.join("src").join("test.txt");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "hello\n").unwrap();

    // Receive event within reasonable duration (e.g. 1000ms)
    let res = rx.recv_timeout(std::time::Duration::from_millis(1000));
    assert!(res.is_ok(), "must receive change pulse on file write");
}

#[test]
fn test_watchable_dirs_skip_gitignored_trees() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let repo = diffuse_git::testing::init_repo(&root).unwrap();
    diffuse_git::testing::commit_files(
        &repo,
        "init",
        &[
            (".gitignore", "target/\nignored/\n"),
            ("src/lib.rs", "fn f() {}\n"),
        ],
    )
    .unwrap();
    for dir in [
        "target/debug/deps",
        "ignored/nested",
        "crates/core/src",
        "src",
    ] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }

    let dirs: Vec<PathBuf> = super::watchable_dirs(&root, &root)
        .iter()
        .filter_map(|path| path.strip_prefix(&root).ok())
        .map(Path::to_path_buf)
        .collect();
    assert!(
        dirs.iter().any(|dir| dir == Path::new("src")),
        "content directories stay watched: {dirs:?}"
    );
    let nested_src = Path::new("crates").join("core").join("src");
    assert!(
        dirs.iter().any(|dir| dir == &nested_src),
        "nested content directories stay watched: {dirs:?}"
    );
    assert!(
        !dirs.iter().any(|dir| dir.starts_with("target")),
        "gitignored trees are pruned: {dirs:?}"
    );
    assert!(
        !dirs.iter().any(|dir| dir.starts_with("ignored")),
        "gitignored trees are pruned: {dirs:?}"
    );
}

#[test]
fn test_repo_watcher_watches_directories_created_after_spawn() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let (tx, rx) = std::sync::mpsc::channel();
    let _watcher = super::RepoWatcher::spawn(root.clone(), tx).expect("spawn watcher");

    let nested = root.join("pkg/nested");
    std::fs::create_dir_all(&nested).unwrap();
    // Wait for the directory creation event (`FsChange::Global`) so the
    // maintenance thread registers watches on the new directory tree before
    // writing inside it (especially on macOS FSEvents, which restarts its
    // stream when new paths are watched).
    let reg_deadline = std::time::Instant::now() + std::time::Duration::from_millis(1500);
    while std::time::Instant::now() < reg_deadline {
        let rem = reg_deadline.saturating_duration_since(std::time::Instant::now());
        if matches!(rx.recv_timeout(rem), Ok(super::FsChange::Global)) {
            break;
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(150));
    std::fs::write(nested.join("file.rs"), "fn main() {}\n").unwrap();

    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(3000);
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        match rx.recv_timeout(remaining) {
            Ok(super::FsChange::File(path)) if path.ends_with("pkg/nested/file.rs") => break,
            Ok(_) => continue,
            Err(err) => panic!("no event for a file written in a new directory: {err}"),
        }
    }
}

#[test]
fn test_repo_watcher_watches_directories_moved_into_the_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let _watcher = super::RepoWatcher::spawn(root.clone(), tx).expect("spawn watcher");

    let incoming = tmp.path().join("incoming");
    std::fs::create_dir_all(&incoming).unwrap();
    std::fs::write(incoming.join("a.rs"), "fn a() {}\n").unwrap();
    std::fs::rename(&incoming, root.join("moved")).unwrap();
    let reg_deadline = std::time::Instant::now() + std::time::Duration::from_millis(1500);
    while std::time::Instant::now() < reg_deadline {
        let rem = reg_deadline.saturating_duration_since(std::time::Instant::now());
        if matches!(rx.recv_timeout(rem), Ok(super::FsChange::Global)) {
            break;
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(150));
    std::fs::write(root.join("moved/after.rs"), "fn b() {}\n").unwrap();

    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(3000);
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        match rx.recv_timeout(remaining) {
            Ok(super::FsChange::File(path)) if path.ends_with("moved/after.rs") => break,
            Ok(_) => continue,
            Err(err) => panic!("no event for a file written in a moved directory: {err}"),
        }
    }
}

#[cfg(unix)]
#[test]
fn test_repo_watcher_reports_changes_through_symlinked_root() {
    // Simulates macOS `/var/folders` -> `/private/var/folders`, where the
    // caller passes a symlinked root while the OS watcher emits canonical
    // target paths.
    let tmp = tempfile::tempdir().unwrap();
    let real_root = tmp.path().join("private_repo");
    let link_root = tmp.path().join("var_repo");
    std::fs::create_dir_all(&real_root).unwrap();
    std::os::unix::fs::symlink(&real_root, &link_root).unwrap();

    let (tx, rx) = std::sync::mpsc::channel();
    let _watcher = super::RepoWatcher::spawn(link_root, tx).expect("spawn watcher");

    std::fs::write(real_root.join("hello.rs"), "fn hi() {}\n").unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(2000);
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        match rx.recv_timeout(remaining) {
            Ok(super::FsChange::File(path)) if path == Path::new("hello.rs") => break,
            Ok(_) => continue,
            Err(err) => panic!("no event for edit through symlinked repo root: {err}"),
        }
    }
}

#[test]
fn test_classify_repo_path_working_tree_vs_global() {
    use super::{FsChange, classify_repo_path};

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let repo = diffuse_git::testing::init_repo(root).unwrap();
    diffuse_git::testing::commit_files(&repo, "init", &[(".gitignore", "ignored_dir/\n")]).unwrap();

    assert_eq!(
        classify_repo_path(&root.join("src/lib.rs"), root),
        Some(FsChange::File("src/lib.rs".into()))
    );
    assert_eq!(
        classify_repo_path(&root.join("build/script.sh"), root),
        Some(FsChange::File("build/script.sh".into()))
    );
    assert_eq!(
        classify_repo_path(&root.join(".git/index"), root),
        Some(FsChange::Global)
    );
    assert_eq!(
        classify_repo_path(&root.join(".git/HEAD"), root),
        Some(FsChange::Global)
    );
    assert_eq!(
        classify_repo_path(&root.join("ignored_dir/debug/bin"), root),
        None
    );
}

#[test]
fn test_change_collector_debouncing_and_global_upgrade() {
    use super::{FsChange, FsChangeCollector, FsEvent};
    use std::time::{Duration, Instant};

    let mut collector = FsChangeCollector::new();
    let t0 = Instant::now();
    let window = Duration::from_millis(150);

    // Initial state: nothing
    assert_eq!(collector.take_debounced(t0, window), None);

    // Record file 1
    collector.record(FsChange::File("a.txt".into()), t0);
    // Before window expires: returns None
    assert_eq!(
        collector.take_debounced(t0 + Duration::from_millis(100), window),
        None
    );

    // Record file 2 at t0 + 100ms
    let t1 = t0 + Duration::from_millis(100);
    collector.record(FsChange::File("b.txt".into()), t1);

    // At t1 + 100ms (t0 + 200ms): window from t1 hasn't expired yet
    assert_eq!(
        collector.take_debounced(t1 + Duration::from_millis(100), window),
        None
    );

    // At t1 + 160ms: quiet window has passed -> emits Paths([a.txt, b.txt])
    match collector.take_debounced(t1 + Duration::from_millis(160), window) {
        Some(FsEvent::Paths(mut paths)) => {
            paths.sort();
            assert_eq!(paths, vec![PathBuf::from("a.txt"), PathBuf::from("b.txt")]);
        }
        other => panic!("expected FsEvent::Paths, got {other:?}"),
    }

    // Now test upgrade to Global:
    let t2 = Instant::now();
    collector.record(FsChange::File("c.txt".into()), t2);
    collector.record(FsChange::Global, t2);

    match collector.take_debounced(t2 + Duration::from_millis(160), window) {
        Some(FsEvent::Global) => {}
        other => panic!("expected FsEvent::Global, got {other:?}"),
    }
}

#[test]
fn test_is_mutation_event_classification() {
    use super::is_mutation_event;
    use notify::event::{
        AccessKind, AccessMode, CreateKind, DataChange, EventKind, MetadataKind, ModifyKind,
        RemoveKind,
    };

    assert!(is_mutation_event(&EventKind::Create(CreateKind::File)));
    assert!(is_mutation_event(&EventKind::Remove(RemoveKind::File)));
    assert!(is_mutation_event(&EventKind::Any));
    assert!(is_mutation_event(&EventKind::Modify(ModifyKind::Data(
        DataChange::Content
    ))));
    assert!(is_mutation_event(&EventKind::Modify(ModifyKind::Name(
        notify::event::RenameMode::Any
    ))));
    assert!(is_mutation_event(&EventKind::Modify(ModifyKind::Metadata(
        MetadataKind::WriteTime
    ))));

    // Access time updates and file access (reads/opens) must be rejected
    assert!(!is_mutation_event(&EventKind::Modify(
        ModifyKind::Metadata(MetadataKind::AccessTime)
    )));
    assert!(!is_mutation_event(&EventKind::Access(AccessKind::Open(
        AccessMode::Any
    ))));
    assert!(!is_mutation_event(&EventKind::Access(AccessKind::Read)));
    assert!(!is_mutation_event(&EventKind::Other));
}

#[test]
fn test_read_operations_do_not_trigger_fs_change() {
    let dir = tempfile::tempdir().unwrap();
    let repo_root = dir.path().to_path_buf();
    let repo = diffuse_git::testing::init_repo(&repo_root).unwrap();
    diffuse_git::testing::commit_files(&repo, "init", &[("file.txt", "hello\n")]).unwrap();

    let (tx, rx) = std::sync::mpsc::channel();
    let _watcher = super::RepoWatcher::spawn(repo_root.clone(), tx).unwrap();

    // Now perform git read operations as diffuse does on reload:
    let _res = diffuse_core::git::load_git_repo(&repo_root, &[], &[], false, 4).unwrap();

    // Give inotify a moment
    std::thread::sleep(std::time::Duration::from_millis(100));

    let mut events = Vec::new();
    while let Ok(evt) = rx.try_recv() {
        events.push(evt);
    }
    assert!(
        events.is_empty(),
        "Read operations must NOT produce FsChange events, but got: {events:?}"
    );
}

#[test]
fn test_is_notes_path() {
    use super::is_notes_path;

    let dir = tempfile::tempdir().unwrap();
    let notes_path = dir.path().join("notes.json");
    let other_path = dir.path().join("other.json");
    let nested_notes = dir.path().join("sub/notes.json");

    assert!(is_notes_path(&notes_path, &notes_path));
    assert!(!is_notes_path(&other_path, &notes_path));
    assert!(!is_notes_path(&nested_notes, &notes_path));

    // When file exists on disk
    std::fs::write(&notes_path, "{}").unwrap();
    assert!(is_notes_path(&notes_path, &notes_path));
    assert!(!is_notes_path(&other_path, &notes_path));
}

#[test]
fn test_collector_notes_and_mixed_events() {
    use super::{FsChange, FsChangeCollector, FsDiffEvent, FsEvent};
    use std::time::{Duration, Instant};

    let mut collector = FsChangeCollector::new();
    let t0 = Instant::now();
    let window = Duration::from_millis(150);

    // Only notes change
    collector.record(FsChange::Notes, t0);
    assert_eq!(
        collector.take_debounced(t0 + Duration::from_millis(160), window),
        Some(FsEvent::Notes)
    );

    // Mixed notes + file change
    let t1 = Instant::now();
    collector.record(FsChange::File("file.rs".into()), t1);
    collector.record(FsChange::Notes, t1);
    match collector.take_debounced(t1 + Duration::from_millis(160), window) {
        Some(FsEvent::DiffAndNotes { diff }) => {
            assert_eq!(diff, FsDiffEvent::Paths(vec!["file.rs".into()]));
        }
        other => panic!("expected DiffAndNotes, got {other:?}"),
    }

    // Mixed notes + global change
    let t2 = Instant::now();
    collector.record(FsChange::File("file.rs".into()), t2);
    collector.record(FsChange::Global, t2);
    collector.record(FsChange::Notes, t2);
    match collector.take_debounced(t2 + Duration::from_millis(160), window) {
        Some(FsEvent::DiffAndNotes { diff }) => {
            assert_eq!(diff, FsDiffEvent::Global);
        }
        other => panic!("expected DiffAndNotes with Global, got {other:?}"),
    }
}

#[test]
fn test_classify_repo_path_with_submodules_edge_cases() {
    use super::{
        FsChange, GitDirWatch, SubmoduleWatch, classify_created_dir,
        classify_repo_path_with_submodules,
    };

    let root = Path::new("/workspace/project");
    let repo_git = GitDirWatch {
        git_dir: PathBuf::from("/workspace/project/.git"),
        common_dir: None,
    };
    let submodules = vec![
        // Modern gitfile submodule (git_dir under .git/modules/...)
        SubmoduleWatch {
            rela_path: "tests/golden".into(),
            work_dir: PathBuf::from("/workspace/project/tests/golden"),
            git: Some(GitDirWatch {
                git_dir: PathBuf::from("/workspace/project/.git/modules/tests/golden"),
                common_dir: None,
            }),
        },
        // Old-style submodule (git_dir directly inside work_dir)
        SubmoduleWatch {
            rela_path: "vendor/lib".into(),
            work_dir: PathBuf::from("/workspace/project/vendor/lib"),
            git: Some(GitDirWatch {
                git_dir: PathBuf::from("/workspace/project/vendor/lib/.git"),
                common_dir: None,
            }),
        },
    ];

    // Modern submodule worktree files collapse to the gitlink path.
    assert_eq!(
        classify_repo_path_with_submodules(
            Path::new("/workspace/project/tests/golden/README.md"),
            root,
            Some(&repo_git),
            &submodules
        ),
        Some(FsChange::File("tests/golden".into()))
    );
    assert_eq!(
        classify_repo_path_with_submodules(
            Path::new("/workspace/project/tests/golden/corpus/expect/wire.jsonl"),
            root,
            Some(&repo_git),
            &submodules
        ),
        Some(FsChange::File("tests/golden".into()))
    );
    // Worktree root and `.git` pointer file are ignored, while unignored
    // directories (even named `target`) are NOT hardcoded-ignored.
    assert_eq!(
        classify_repo_path_with_submodules(
            Path::new("/workspace/project/tests/golden"),
            root,
            Some(&repo_git),
            &submodules
        ),
        None
    );
    assert_eq!(
        classify_repo_path_with_submodules(
            Path::new("/workspace/project/tests/golden/.git"),
            root,
            Some(&repo_git),
            &submodules
        ),
        None
    );
    assert_eq!(
        classify_repo_path_with_submodules(
            Path::new("/workspace/project/tests/golden/target/debug/out"),
            root,
            Some(&repo_git),
            &submodules
        ),
        Some(FsChange::File("tests/golden".into()))
    );

    // Modern submodule git metadata updates collapse to the gitlink path (even
    // though they sit beneath `repo_git.git_dir`), while irrelevant objects and
    // logs are discarded.
    for relevant in [
        "/workspace/project/.git/modules/tests/golden/HEAD",
        "/workspace/project/.git/modules/tests/golden/index",
        "/workspace/project/.git/modules/tests/golden/packed-refs",
        "/workspace/project/.git/modules/tests/golden/refs/heads/main",
    ] {
        assert_eq!(
            classify_repo_path_with_submodules(
                Path::new(relevant),
                root,
                Some(&repo_git),
                &submodules
            ),
            Some(FsChange::File("tests/golden".into())),
            "expected relevant submodule git metadata: {relevant}"
        );
    }
    for ignored in [
        "/workspace/project/.git/modules/tests/golden/objects/ab/cdef",
        "/workspace/project/.git/modules/tests/golden/logs/HEAD",
        "/workspace/project/.git/modules/tests/golden/COMMIT_EDITMSG",
    ] {
        assert_eq!(
            classify_repo_path_with_submodules(
                Path::new(ignored),
                root,
                Some(&repo_git),
                &submodules
            ),
            None,
            "expected ignored submodule git metadata: {ignored}"
        );
    }

    // Old-style submodule: git_dir sits inside work_dir, so git_dir filtering
    // must take precedence over work_dir matching.
    assert_eq!(
        classify_repo_path_with_submodules(
            Path::new("/workspace/project/vendor/lib/.git/HEAD"),
            root,
            Some(&repo_git),
            &submodules
        ),
        Some(FsChange::File("vendor/lib".into()))
    );
    assert_eq!(
        classify_repo_path_with_submodules(
            Path::new("/workspace/project/vendor/lib/.git/objects/12/3456"),
            root,
            Some(&repo_git),
            &submodules
        ),
        None
    );
    assert_eq!(
        classify_repo_path_with_submodules(
            Path::new("/workspace/project/vendor/lib/src/lib.rs"),
            root,
            Some(&repo_git),
            &submodules
        ),
        Some(FsChange::File("vendor/lib".into()))
    );

    // Superproject paths still classify normally.
    assert_eq!(
        classify_repo_path_with_submodules(
            Path::new("/workspace/project/src/main.rs"),
            root,
            Some(&repo_git),
            &submodules
        ),
        Some(FsChange::File("src/main.rs".into()))
    );
    assert_eq!(
        classify_repo_path_with_submodules(
            Path::new("/workspace/project/.git/packed-refs"),
            root,
            Some(&repo_git),
            &submodules
        ),
        Some(FsChange::Global)
    );

    // Linked worktree with distinct `git_dir` and `common_dir`:
    let wt_root = Path::new("/workspace/wt");
    let wt_git = GitDirWatch {
        git_dir: PathBuf::from("/workspace/main/.git/worktrees/wt"),
        common_dir: Some(PathBuf::from("/workspace/main/.git")),
    };
    assert_eq!(
        classify_repo_path_with_submodules(
            Path::new("/workspace/main/.git/worktrees/wt/index"),
            wt_root,
            Some(&wt_git),
            &[]
        ),
        Some(FsChange::Global)
    );
    assert_eq!(
        classify_repo_path_with_submodules(
            Path::new("/workspace/main/.git/refs/heads/wt-branch"),
            wt_root,
            Some(&wt_git),
            &[]
        ),
        Some(FsChange::Global)
    );
    assert_eq!(
        classify_repo_path_with_submodules(
            Path::new("/workspace/main/.git/packed-refs"),
            wt_root,
            Some(&wt_git),
            &[]
        ),
        Some(FsChange::Global)
    );
    // Main worktree's own HEAD/index and objects under `common_dir` are
    // ignored.
    assert_eq!(
        classify_repo_path_with_submodules(
            Path::new("/workspace/main/.git/HEAD"),
            wt_root,
            Some(&wt_git),
            &[]
        ),
        None
    );
    assert_eq!(
        classify_repo_path_with_submodules(
            Path::new("/workspace/main/.git/index"),
            wt_root,
            Some(&wt_git),
            &[]
        ),
        None
    );
    assert_eq!(
        classify_repo_path_with_submodules(
            Path::new("/workspace/main/.git/objects/ab/cdef"),
            wt_root,
            Some(&wt_git),
            &[]
        ),
        None
    );

    // Directory creation classification across submodule git_dir, repo_git
    // (including linked common_dir), work_dir, and superproject.
    assert_eq!(
        classify_created_dir(
            Path::new("/workspace/project/.git/modules/tests/golden/refs/heads/topic"),
            Some(root),
            Some(&repo_git),
            &submodules
        ),
        Some((false, FsChange::File("tests/golden".into())))
    );
    assert_eq!(
        classify_created_dir(
            Path::new("/workspace/project/.git/modules/tests/golden/objects/ff"),
            Some(root),
            Some(&repo_git),
            &submodules
        ),
        None
    );
    assert_eq!(
        classify_created_dir(
            Path::new("/workspace/main/.git/refs/heads/topic"),
            Some(wt_root),
            Some(&wt_git),
            &[]
        ),
        Some((false, FsChange::Global))
    );
    assert_eq!(
        classify_created_dir(
            Path::new("/workspace/main/.git/objects/ff"),
            Some(wt_root),
            Some(&wt_git),
            &[]
        ),
        None
    );
    assert_eq!(
        classify_created_dir(
            Path::new("/workspace/project/tests/golden/new_corpus"),
            Some(root),
            Some(&repo_git),
            &submodules
        ),
        Some((true, FsChange::File("tests/golden".into())))
    );
    assert_eq!(
        classify_created_dir(
            Path::new("/workspace/project/crates/new_crate"),
            Some(root),
            Some(&repo_git),
            &submodules
        ),
        Some((true, FsChange::Global))
    );

    // Gitignore-driven rejection for created directories in both superproject
    // and submodule.
    let tmp = tempfile::tempdir().unwrap();
    let real_root = tmp.path();
    let real_repo = diffuse_git::testing::init_repo(real_root).unwrap();
    diffuse_git::testing::commit_files(&real_repo, "init", &[(".gitignore", "ignored_dir/\n")])
        .unwrap();
    let sub_root = real_root.join("sub");
    std::fs::create_dir_all(&sub_root).unwrap();
    let real_sub = diffuse_git::testing::init_repo(&sub_root).unwrap();
    diffuse_git::testing::commit_files(&real_sub, "sub init", &[(".gitignore", "sub_ignored/\n")])
        .unwrap();
    let real_submodules = vec![SubmoduleWatch {
        rela_path: "sub".into(),
        work_dir: sub_root.clone(),
        git: Some(GitDirWatch {
            git_dir: sub_root.join(".git"),
            common_dir: None,
        }),
    }];

    assert_eq!(
        classify_created_dir(
            &real_root.join("ignored_dir"),
            Some(real_root),
            None,
            &real_submodules
        ),
        None
    );
    assert_eq!(
        classify_created_dir(
            &real_root.join("build"),
            Some(real_root),
            None,
            &real_submodules
        ),
        Some((true, FsChange::Global))
    );
    assert_eq!(
        classify_created_dir(
            &sub_root.join("sub_ignored"),
            Some(real_root),
            None,
            &real_submodules
        ),
        None
    );
    assert_eq!(
        classify_repo_path_with_submodules(
            &sub_root.join("sub_ignored/file.txt"),
            real_root,
            None,
            &real_submodules
        ),
        None
    );
}

#[cfg(unix)]
#[test]
fn test_non_utf8_paths_preserve_raw_bytes_for_gitignore_and_classification() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    use super::{FsChange, classify_repo_path, is_relevant_repo_path};

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let repo = diffuse_git::testing::init_repo(root).unwrap();
    diffuse_git::testing::commit_files(&repo, "init", &[("README.md", "hi\n")]).unwrap();

    // Write a `.gitignore` containing a raw non-UTF-8 directory pattern and a
    // suffix rule.
    let mut gitignore = Vec::new();
    gitignore.extend_from_slice(b"*.log\ndir_\xff/\n");
    std::fs::write(root.join(".gitignore"), gitignore).unwrap();

    // Non-UTF-8 path matching a raw-byte directory pattern in `.gitignore` must
    // be rejected (lossy UTF-8 would turn `\xff` into `\u{FFFD}` and miss).
    let raw_dir = root.join(OsStr::from_bytes(b"dir_\xff"));
    assert!(!is_relevant_repo_path(&raw_dir.join("file.txt"), root));

    // Non-UTF-8 file matching `*.log` is rejected.
    let ignored_log = root.join(OsStr::from_bytes(b"bad_\xff.log"));
    assert!(!is_relevant_repo_path(&ignored_log, root));

    // Non-ignored non-UTF-8 file stays relevant and preserves raw bytes
    // losslessly in `FsChange::File(PathBuf)`.
    let kept = root.join(OsStr::from_bytes(b"kept_\xff.txt"));
    assert!(is_relevant_repo_path(&kept, root));
    assert_eq!(
        classify_repo_path(&kept, root),
        Some(FsChange::File(PathBuf::from(OsStr::from_bytes(
            b"kept_\xff.txt"
        ))))
    );

    // Component-based `.git` check does not misclassify `.github/...` as
    // Global.
    assert_eq!(
        classify_repo_path(&root.join(".github/ci.yml"), root),
        Some(FsChange::File(".github/ci.yml".into()))
    );
}
