//! CLI routing integration tests: piped/redirected invocations must never
//! fall into the extension JSON contract, and non-interactive output must
//! never try to open the interactive TUI.

#[cfg(unix)]
use std::fs::File;
use std::{
    fs,
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use diffuse_git::testing::{commit_files, init_repo};

/// Serialize `openpty()` (whose `ptsname()` is not thread-safe on macOS) and
/// `pre_exec` PTY spawns, and mark both PTY ends `FD_CLOEXEC` so concurrent
/// child processes never inherit sibling PTY descriptors.
#[cfg(unix)]
static PTY_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(unix)]
fn open_cloexec_pty(mut winsize: Option<libc::winsize>) -> (File, File) {
    use std::os::fd::FromRawFd;

    let _guard = PTY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut master_fd: libc::c_int = -1;
    let mut slave_fd: libc::c_int = -1;
    let ws_ptr = winsize
        .as_mut()
        .map_or(std::ptr::null_mut(), std::ptr::from_mut);
    // SAFETY: `master_fd`/`slave_fd` are valid out-pointers, `name` and `termp`
    // are null, and `ws_ptr` is either null or points to a live `winsize`.
    // Passing `*mut` coerces to `*const` on Linux and matches `*mut` on macOS.
    let rc = unsafe {
        libc::openpty(
            &mut master_fd,
            &mut slave_fd,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            ws_ptr,
        )
    };
    assert_eq!(rc, 0, "openpty failed: {}", std::io::Error::last_os_error());
    // SAFETY: `openpty` succeeded and returned two freshly opened unique fds.
    let master = unsafe { File::from_raw_fd(master_fd) };
    let slave = unsafe { File::from_raw_fd(slave_fd) };
    for fd in [master_fd, slave_fd] {
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        if flags >= 0 {
            let _ = unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) };
        }
    }
    (master, slave)
}

/// `diffuse < /dev/null | cat` with no git args and no JSON payload must
/// route to the standalone reviewer (git repo resolution), never to the
/// JSON contract — which would silently swallow the empty stdin and emit an
/// empty JSON document with exit 0.
#[test]
fn empty_piped_stdin_routes_to_standalone_reviewer() {
    // A provably NON-git dir: the standalone path fails with the repo error
    // (exit 2); the JSON path would exit 0 with `{"files":[]}`.
    let dir = tempfile::tempdir().unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdin.take()); // close stdin immediately: EOF, no payload
    let out = child.wait_with_output().unwrap();

    assert_eq!(
        out.status.code(),
        Some(2),
        "standalone routing must exit 2 on a non-repo dir (stdout: {})",
        String::from_utf8_lossy(&out.stdout)
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("not a git repository"),
        "stderr must report the repo error, got: {err}"
    );
}

#[test]
fn non_git_directory_exits_with_stderr_error_without_tui() {
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .output()
        .unwrap();

    assert_eq!(
        out.status.code(),
        Some(2),
        "must exit 2 on non-repo dir when invoked directly"
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("not a git repository"),
        "stderr must report 'not a git repository', got: {err}"
    );
    assert!(
        out.stdout.is_empty(),
        "stdout must remain completely empty (no TUI escape codes), got: {}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[cfg(unix)]
#[test]
fn non_git_directory_in_pty_terminal_exits_with_stderr_without_tui() {
    let (_master, slave) = open_cloexec_pty(None);

    let dir = tempfile::tempdir().unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .stdin(slave.try_clone().unwrap())
        .stdout(slave)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let out = child.wait_with_output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(2),
        "must exit 2 on non-repo dir even when stdin/stdout are a tty"
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("not a git repository"),
        "stderr must report 'not a git repository', got: {err}"
    );
}

/// `diffuse | prog` on a real repo: piped stdout must produce the full ANSI
/// render — never the JSON contract and never the alternate-screen TUI.
#[test]
fn piped_stdout_renders_not_json_and_not_tui() {
    let dir = setup_repo();
    let mut child = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdin.take());
    let out = child.wait_with_output().unwrap();

    assert_eq!(out.status.code(), Some(0), "render must succeed");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !stdout.trim_start().starts_with('{'),
        "must not emit the JSON contract, got: {:.200}",
        stdout
    );
    assert!(
        stdout.contains("\x1b["),
        "must emit an ANSI-styled render, got: {:.200}",
        stdout
    );
    assert!(
        !stdout.contains("?1049"),
        "must not enter the alternate screen (no TUI when piped)"
    );
}

fn setup_repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let repo = init_repo(dir.path()).unwrap();
    commit_files(&repo, "init", &[("a.txt", "one\ntwo\n")]).unwrap();
    fs::write(dir.path().join("a.txt"), "one\ntwo\nthree\n").unwrap();
    fs::write(dir.path().join("b.txt"), "hello\nworld\n").unwrap();
    dir
}

#[test]
fn jsonl_streaming_emits_valid_json_lines() {
    let diff = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,1 +1,1 @@\n-one\n+ONE\ndiff --git a/b.txt b/b.txt\n--- a/b.txt\n+++ b/b.txt\n@@ -1,1 +1,1 @@\n-two\n+TWO\n";
    let mut child = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("--jsonl")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let mut stdin = child.stdin.take().unwrap();
    Write::write_all(&mut stdin, diff.as_bytes()).unwrap();
    drop(stdin);

    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0));

    let stdout = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = stdout.trim().lines().collect();
    assert!(!lines.is_empty(), "must emit JSON lines");

    for line in &lines {
        let rec: diffuse::core::wire::jsonl::WireRecord =
            serde_json::from_str(line).expect("valid WireRecord JSON line");
        match rec {
            diffuse::core::wire::jsonl::WireRecord::FileHeader(h) => {
                assert!(!h.path.is_empty());
            }
            diffuse::core::wire::jsonl::WireRecord::HunkHeader(_) => {}
            diffuse::core::wire::jsonl::WireRecord::Line(l) => {
                assert!(!l.text().is_empty());
            }
            diffuse::core::wire::jsonl::WireRecord::FileFooter(f) => {
                assert!(!diffuse::core::parse::path_is_empty(&f.path));
            }
        }
    }

    let decoded =
        diffuse::core::wire::jsonl::decode_jsonl_str(&stdout).expect("valid JSONL stream");
    assert_eq!(decoded.len(), 2, "must decode exactly two files");
    assert_eq!(decoded[0].path, Path::new("a.txt"));
    assert_eq!(decoded[1].path, Path::new("b.txt"));
}

#[test]
fn non_tui_mode_handles_broken_pipe_cleanly() {
    let dir = setup_repo();
    let mut child = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("--no-tui")
        .current_dir(dir.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();

    // Drop stdout pipe reader immediately to simulate `diffuse | head -n 1`
    drop(child.stdout.take());
    let _ = child.wait();
}

/// Regression ceiling for `diffuse --no-tui` on a 60-file repository diff.
/// Causal non-buffering progressive delivery is verified independently (without
/// wall-clock sensitivity) by
/// `diffuse_core::streaming::tests::stream_diff_reader_emits_first_file_before_second_file_finishes`.
#[test]
fn large_changeset_progressive_streaming_performance() {
    let dir = tempfile::tempdir().unwrap();

    let repo = init_repo(dir.path()).unwrap();

    // Create 60 files
    let file_contents: Vec<(String, String)> = (0..60)
        .map(|i| {
            (
                format!("file_{i}.rs"),
                format!("fn func_{i}() {{\n    println!(\"hello {i}\");\n}}\n"),
            )
        })
        .collect();
    let file_refs: Vec<(&str, &str)> = file_contents
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    commit_files(&repo, "init commit", &file_refs).unwrap();

    // Modify all 60 files
    for i in 0..60 {
        fs::write(
            dir.path().join(format!("file_{i}.rs")),
            format!("fn func_{i}() {{\n    println!(\"modified {i}\");\n}}\n"),
        )
        .unwrap();
    }

    let start = Instant::now();
    let mut child = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("--no-tui")
        .current_dir(dir.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut first_line = String::new();
    BufRead::read_line(&mut stdout, &mut first_line).unwrap();
    let time_to_first_file = start.elapsed();

    let budget = scaled_latency_budget(Duration::from_secs(3));
    assert!(
        !first_line.is_empty(),
        "must yield first file line progressively"
    );
    assert!(
        time_to_first_file < budget,
        "time to first file ({time_to_first_file:?}) must be under {budget:?}"
    );

    io::copy(&mut stdout, &mut io::sink()).unwrap();
    let status = child.wait().unwrap();
    assert!(status.success());
}

/// `diffuse -C <dir>` from an external non-git directory must change directory
/// to `<dir>` and successfully discover and review the target git repository.
#[test]
fn test_c_flag_changes_directory() {
    let repo_dir = setup_repo();
    let outside_dir = tempfile::tempdir().unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("-C")
        .arg(repo_dir.path())
        .arg("--no-tui")
        .current_dir(outside_dir.path())
        .output()
        .unwrap();

    assert_eq!(
        out.status.code(),
        Some(0),
        "diffuse -C <dir> must exit 0, stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("a.txt") || stdout.contains("b.txt"),
        "stdout must contain diff from target repo, got: {stdout}"
    );
}

/// Multiple `-C` flags must evaluate sequentially (e.g., `-C <parent> -C
/// <child>`).
#[test]
fn test_multiple_c_flags_evaluate_sequentially() {
    let parent = tempfile::tempdir().unwrap();
    let child_repo = parent.path().join("sub_repo");
    fs::create_dir_all(&child_repo).unwrap();

    let repo = init_repo(&child_repo).unwrap();
    commit_files(&repo, "nested init", &[("nested.rs", "fn nested() {}\n")]).unwrap();
    fs::write(child_repo.join("nested.rs"), "fn nested_mod() {}\n").unwrap();

    let outside = tempfile::tempdir().unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("-C")
        .arg(parent.path())
        .arg("-C")
        .arg("sub_repo")
        .arg("--no-tui")
        .current_dir(outside.path())
        .output()
        .unwrap();

    assert_eq!(
        out.status.code(),
        Some(0),
        "sequential -C must succeed, stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("nested.rs"),
        "stdout must contain diff for nested.rs, got: {stdout}"
    );
}

/// `diffuse review [git_args...] --pager` explicit subcommand runs the
/// reviewer.
#[test]
fn test_cli_review_subcommand() {
    let repo_dir = setup_repo();
    let out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("review")
        .arg("--pager")
        .current_dir(&repo_dir)
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(&repo_dir);

    assert_eq!(
        out.status.code(),
        Some(0),
        "diffuse review --pager must exit 0, stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("\x1b["),
        "stdout must contain ANSI colored diff"
    );
}

/// `diffuse --pager` and `diffuse -p` should activate pager mode.
#[test]
fn test_cli_pager_flag() {
    let repo_dir = setup_repo();
    let out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("-p")
        .current_dir(&repo_dir)
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(&repo_dir);

    assert_eq!(
        out.status.code(),
        Some(0),
        "diffuse -p must exit 0, stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("\x1b["),
        "stdout must contain ANSI colored diff"
    );
    let plain = diffuse_render::ansi::strip_ansi(&stdout);
    // The pager streams, so the banner carries the position alone: the total
    // is not known until the stream ends.
    assert!(
        plain.contains("▼ 1 M a.txt "),
        "pager banner must carry the file position: {plain:.400}"
    );
    assert!(
        plain.contains("▼ 2 ? b.txt "),
        "pager banner must carry the last file position: {plain:.400}"
    );
    assert!(
        !plain.contains("1/2") && !plain.contains("2/2"),
        "a streaming banner must not claim a total: {plain:.400}"
    );
}

/// `diffuse parse --json` should parse diff and emit JSON token stream.
#[test]
fn test_cli_parse_subcommand_json() {
    let diff_input = r#"diff --git a/hello.rs b/hello.rs
index 0000000..1111111 100644
--- a/hello.rs
+++ b/hello.rs
@@ -1 +1 @@
-println!("old");
+println!("new");
"#;

    let mut child = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("parse")
        .arg("--json")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(diff_input.as_bytes())
        .unwrap();
    drop(child.stdin.take());

    let out = child.wait_with_output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "diffuse parse --json must exit 0, stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.trim().starts_with('{'),
        "must emit JSON object, got: {stdout}"
    );
    assert!(stdout.contains("\"files\""), "must contain files field");
}

/// `diffuse parse --jsonl` should parse diff and emit JSON Lines.
#[test]
fn test_cli_parse_subcommand_jsonl() {
    let diff_input = r#"diff --git a/hello.rs b/hello.rs
index 0000000..1111111 100644
--- a/hello.rs
+++ b/hello.rs
@@ -1 +1 @@
-println!("old");
+println!("new");
"#;

    let mut child = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("parse")
        .arg("--jsonl")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(diff_input.as_bytes())
        .unwrap();
    drop(child.stdin.take());

    let out = child.wait_with_output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "diffuse parse --jsonl must exit 0, stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = stdout.trim().lines().collect();
    assert!(!lines.is_empty(), "must emit JSONL lines");
    assert!(
        lines[0].starts_with('{'),
        "must be JSON line, got: {}",
        lines[0]
    );
    let decoded = diffuse::core::wire::jsonl::decode_jsonl_str(&stdout).expect("decode jsonl");
    assert_eq!(decoded.len(), 1, "must decode 1 file");
    assert_eq!(decoded[0].path, Path::new("hello.rs"));
}

/// `diffuse parse --diff <file>` should read diff from file and emit JSON.
#[test]
fn test_cli_parse_with_diff_file() {
    let dir = tempfile::tempdir().unwrap();
    let diff_file = dir.path().join("test.patch");
    fs::write(
        &diff_file,
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-1\n+2\n",
    )
    .unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("parse")
        .arg("--diff")
        .arg(&diff_file)
        .output()
        .unwrap();

    assert_eq!(
        out.status.code(),
        Some(0),
        "diffuse parse --diff must exit 0, stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.trim().starts_with('{'));
    assert!(stdout.contains("\"a.txt\""));
}

/// `diffuse review HEAD~1 --pager` reviews specified commit range.
#[test]
fn test_cli_review_commit_range() {
    let repo = setup_repo();
    let out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("review")
        .arg("HEAD")
        .arg("-p")
        .current_dir(repo.path())
        .output()
        .unwrap();

    assert_eq!(
        out.status.code(),
        Some(0),
        "diffuse review HEAD -p must exit 0, stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("\x1b["));
}

/// `diffuse <ref>` diffs the given ref against the working tree, not HEAD
/// against the working tree.
#[test]
fn single_ref_diffs_against_working_tree_not_head() {
    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path();
    let repo = init_repo(repo_dir).unwrap();
    commit_files(&repo, "c1", &[("file.rs", "let v = 1;\n")]).unwrap();
    commit_files(
        &repo,
        "c2",
        &[("file.rs", "let v = 1;\nlet committed = 2;\n")],
    )
    .unwrap();

    let run = |dir: &Path| {
        let out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
            .arg("--no-color")
            .arg("-p")
            .arg("HEAD~1")
            .current_dir(dir)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "diffuse -p HEAD~1 must exit 0, stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };

    // Clean working tree: HEAD~1 and the working tree still differ by the
    // committed change above.
    let clean = run(repo_dir);
    assert!(
        clean.contains("let committed = 2;"),
        "diff must compare HEAD~1 with the working tree, got: {clean}"
    );

    // Unstaged edit: both the committed change and the working-tree edit
    // must appear relative to HEAD~1.
    fs::write(
        repo_dir.join("file.rs"),
        "let v = 1;\nlet committed = 2;\nlet working = 3;\n",
    )
    .unwrap();
    let dirty = run(repo_dir);
    assert!(
        dirty.contains("let committed = 2;"),
        "diff must include the change between HEAD~1 and HEAD: {dirty}"
    );
    assert!(
        dirty.contains("let working = 3;"),
        "diff must include the unstaged working-tree change: {dirty}"
    );
}

/// `diffuse --staged <ref>` (and `--cached`, `-s`, `<ref> --staged`,
/// `review --staged <ref>`) diffs `<ref>` against the staged index, including
/// committed and staged changes since `<ref>` while excluding unstaged
/// working-tree edits and untracked files.
#[test]
fn single_ref_staged_diffs_ref_against_index() {
    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path();
    let repo = init_repo(repo_dir).unwrap();
    commit_files(
        &repo,
        "c1",
        &[
            ("file.rs", "let v = 1;\n"),
            ("staged.rs", "let s = 1;\n"),
            ("clean.rs", "let c = 1;\n"),
        ],
    )
    .unwrap();
    commit_files(
        &repo,
        "c2",
        &[("file.rs", "let v = 1;\nlet committed = 2;\n")],
    )
    .unwrap();

    // Stage an edit to staged.rs, then add further unstaged edits to both
    // staged.rs and file.rs, plus an untracked file.
    fs::write(repo_dir.join("staged.rs"), "let s = 1;\nlet staged = 2;\n").unwrap();
    diffuse_git::stage_file(&repo, "staged.rs").unwrap();
    fs::write(
        repo_dir.join("staged.rs"),
        "let s = 1;\nlet staged = 2;\nlet unstaged_after_stage = 3;\n",
    )
    .unwrap();
    fs::write(
        repo_dir.join("file.rs"),
        "let v = 1;\nlet committed = 2;\nlet working_only = 3;\n",
    )
    .unwrap();
    fs::write(repo_dir.join("untracked.rs"), "let u = 1;\n").unwrap();

    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
            .args(args)
            .current_dir(repo_dir)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "diffuse {:?} must exit 0, stderr: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };

    for args in [
        &["--no-color", "-p", "--staged", "HEAD~1"][..],
        &["--no-color", "-p", "HEAD~1", "--staged"][..],
        &["--no-color", "-p", "--cached", "HEAD~1"][..],
        &["--no-color", "-p", "-s", "HEAD~1"][..],
        &["review", "--no-color", "-p", "--staged", "HEAD~1"][..],
    ] {
        let stdout = run(args);
        assert!(
            stdout.contains("let committed = 2;"),
            "diffuse {args:?} must include HEAD~1..HEAD changes, got:\n{stdout}"
        );
        assert!(
            stdout.contains("let staged = 2;"),
            "diffuse {args:?} must include staged index changes, got:\n{stdout}"
        );
        assert!(
            !stdout.contains("let working_only = 3;"),
            "diffuse {args:?} must exclude unstaged edits on file.rs, got:\n{stdout}"
        );
        assert!(
            !stdout.contains("let unstaged_after_stage = 3;"),
            "diffuse {args:?} must exclude unstaged edits after staging, got:\n{stdout}"
        );
        assert!(
            !stdout.contains("untracked.rs"),
            "diffuse {args:?} must exclude untracked files, got:\n{stdout}"
        );
    }

    // Explicit unmodified pathspec in `--staged <ref>` mode must still
    // materialize the file as Unmodified.
    let json_stdout = run(&["--json", "--staged", "HEAD~1", "--", "clean.rs"]);
    let parsed: diffuse::wire::PipelineOutput = serde_json::from_str(&json_stdout).unwrap();
    assert_eq!(parsed.files.len(), 1);
    assert_eq!(parsed.files[0].path, Path::new("clean.rs"));
    assert_eq!(
        parsed.files[0].status,
        diffuse::core::FileStatus::Unmodified
    );
}

/// `diffuse -U 3 -p` honors context flag.
#[test]
fn test_cli_context_flag() {
    let repo = setup_repo();
    let out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("-U")
        .arg("3")
        .arg("-p")
        .current_dir(repo.path())
        .output()
        .unwrap();

    assert_eq!(
        out.status.code(),
        Some(0),
        "diffuse -U 3 -p must exit 0, stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// `diffuse -m` emits valid GitHub-Flavored Markdown diff output.
#[test]
fn test_cli_markdown_flag() {
    let repo = setup_repo();
    let out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("-m")
        .current_dir(repo.path())
        .output()
        .unwrap();

    assert_eq!(
        out.status.code(),
        Some(0),
        "diffuse -m must exit 0, stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("### Diff Summary"),
        "stdout must contain summary table: {stdout}"
    );
    assert!(
        stdout.contains("<details open>"),
        "stdout must contain details: {stdout}"
    );
    assert!(
        stdout.contains("```diff"),
        "stdout must contain diff code blocks: {stdout}"
    );
}

/// `cat diff | diffuse -m` emits valid Markdown from piped stdin.
#[test]
fn test_cli_markdown_piped_diff() {
    let diff = "diff --git a/hello.rs b/hello.rs\n--- a/hello.rs\n+++ b/hello.rs\n@@ -1,1 +1,1 @@\n-hello\n+world\n";
    let mut child = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("-m")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    child
        .stdin
        .take()
        .unwrap()
        .write_all(diff.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();

    assert_eq!(
        out.status.code(),
        Some(0),
        "piped diffuse -m must exit 0, stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("### Diff Summary"));
    assert!(stdout.contains("`hello.rs`"));
    assert!(stdout.contains("-hello\n+world"));
}

/// `diffuse -m --color=always` emits ANSI color codes in Markdown output.
#[test]
fn test_cli_markdown_color_flag() {
    let repo_dir = setup_repo();
    let out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("-m")
        .arg("--color=always")
        .current_dir(&repo_dir)
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(&repo_dir);

    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("\x1b["));
    assert!(stdout.contains("\x1b[0m"));
    assert!(stdout.contains("Diff Summary"));
}

/// `diffuse --raw` on a git repo emits flat green/red colorized output:
/// no JSON, no subword spans, plain unified-diff-style coloring.
#[test]
fn test_cli_raw_flag_emits_ansi_not_json() {
    let repo_dir = setup_repo();
    let out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("--raw")
        .current_dir(&repo_dir)
        .output()
        .unwrap();

    assert_eq!(
        out.status.code(),
        Some(0),
        "diffuse --raw must exit 0, stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    // Must have ANSI color codes
    assert!(
        stdout.contains("\x1b["),
        "raw output must contain ANSI codes, got: {:.200}",
        stdout
    );
    // Must NOT be JSON
    assert!(
        !stdout.trim_start().starts_with('{'),
        "raw output must not be JSON, got: {:.200}",
        stdout
    );
    // Raw mode uses flat green (120) for additions and red (203) for deletions
    assert!(
        stdout.contains("\x1b[38;5;120m") || stdout.contains("\x1b[38;5;203m"),
        "raw output must contain raw-mode fg colors, got: {:.200}",
        stdout
    );
}

/// `diffuse --raw` on piped diff input emits flat colorized output.
#[test]
fn test_cli_raw_flag_with_piped_diff() {
    let diff = r#"diff --git a/hello.rs b/hello.rs
index 0000000..1111111 100644
--- a/hello.rs
+++ b/hello.rs
@@ -1,3 +1,3 @@
 fn main() {
-    println!("hello");
+    println!("world");
 }
"#;

    let mut child = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("--raw")
        .arg("--color=always")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    child
        .stdin
        .take()
        .unwrap()
        .write_all(diff.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();

    assert_eq!(
        out.status.code(),
        Some(0),
        "piped diffuse --raw must exit 0, stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("\x1b[38;5;214m--- a/hello.rs"),
        "raw header minus line must be colored in file header yellow (214), got: {stdout}"
    );
    assert!(
        stdout.contains("\x1b[38;5;214m+++ b/hello.rs"),
        "raw header plus line must be colored in file header yellow (214), got: {stdout}"
    );
    assert!(
        stdout.contains("\x1b[38;2;196;102;255m@@ -1,3 +1,3 @@"),
        "raw hunk header must be colored in hunk header purple, got: {stdout}"
    );
    assert!(
        stdout.contains("\x1b[38;5;120m") || stdout.contains("\x1b[38;5;203m"),
        "raw output must use raw-mode colors, got: {:.300}",
        stdout
    );
    // Must contain hunk header
    assert!(
        stdout.contains("@@ -1,3 +1,3 @@"),
        "raw output must contain hunk header, got: {stdout}"
    );
    // Number gutter and change type symbols are styled: walk SGR
    // foreground state and assert the symbol renders while its kind color
    // is live (byte adjacency is not asserted — the optimizer legitimately
    // drops redundant repeats, carrying the color forward instead).
    assert!(
        gutter_symbol_live_color(&stdout, '+', 120) || gutter_symbol_live_color(&stdout, '-', 203),
        "change type symbols must be colorized, got: {stdout}"
    );
    assert!(!stdout.trim_start().starts_with('{'), "must not be JSON");
}

/// Scan `output` for a gutter line whose change symbol (`+`/`-`) renders
/// while 256-palette foreground `fg` is live. Tracks a tiny subset of SGR
/// (38;5;N, 39/0 resets) — enough to assert visual semantics without
/// depending on exact escape placement.
fn gutter_symbol_live_color(output: &str, symbol: char, fg: u8) -> bool {
    for raw_line in output.lines() {
        let stripped = strip_ansi_codes(raw_line);
        if stripped.starts_with("---") || stripped.starts_with("+++") {
            continue;
        }
        let Some(sym_idx) = stripped.find(symbol) else {
            continue;
        };
        // Only gutter symbols (within the pager gutter) count, not code
        // content.
        if sym_idx >= diffuse_render::gutter_width(diffuse_render::DEFAULT_PAGER_LINE_NUM_WIDTH) {
            continue;
        }
        let mut live_fg: Option<u8> = None;
        let bytes = raw_line.as_bytes();
        let mut i = 0;
        let mut vis_idx = 0usize;
        while i < bytes.len() {
            if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'[' {
                let mut j = i + 2;
                while j < bytes.len() && (bytes[j].is_ascii_digit() || bytes[j] == b';') {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'm' {
                    let body = &raw_line[i + 2..j];
                    let params: Vec<u32> = body.split(';').filter_map(|w| w.parse().ok()).collect();
                    match params.as_slice() {
                        [0] | [] => live_fg = None,
                        [39] => live_fg = None,
                        [38, 5, n] => live_fg = Some(*n as u8),
                        _ => {}
                    }
                    i = j + 1;
                    continue;
                }
            }
            if vis_idx == sym_idx {
                return live_fg == Some(fg);
            }
            vis_idx += raw_line[i..].chars().next().map_or(1, |_c| 1);
            i += raw_line[i..].chars().next().map_or(1, |c| c.len_utf8());
        }
    }
    false
}

/// Strip `\x1b[...m` SGR sequences (only) for structural assertions.
fn strip_ansi_codes(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'[' {
            let mut j = i + 2;
            while j < bytes.len() && (bytes[j].is_ascii_digit() || bytes[j] == b';') {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'm' {
                i = j + 1;
                continue;
            }
        }
        let c = s[i..].chars().next().unwrap_or('\u{FFFD}');
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// `diffuse parse --raw` on a git repo emits raw ANSI diff.
#[test]
fn test_cli_parse_raw_subcommand() {
    let repo_dir = setup_repo();
    let out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .args(["parse", "--raw"])
        .current_dir(&repo_dir)
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("\x1b["));
    assert!(!stdout.trim_start().starts_with('{'));
}

/// Setting `DIFFUSE_LOG_FILE` writes structured tracing log events to that
/// file.
#[test]
fn test_cli_diffuse_log_file() {
    let repo_dir = setup_repo();
    let log_file = tempfile::NamedTempFile::new().unwrap();
    let log_path = log_file.path().to_path_buf();

    let out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("-p")
        .env("DIFFUSE_LOG_FILE", &log_path)
        .env("DIFFUSE_LOG", "trace")
        .current_dir(&repo_dir)
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(0));
    // The log file was created/opened
    assert!(log_path.exists());
}

/// Raw diff stream stdin contract (diff → wire JSON) piped into `diffuse
/// --json`.
#[test]
fn test_diff_stream_stdin_wire_contract() {
    let diff = "diff --git a/test.rs b/test.rs\nindex 0000000..1111111 100644\n--- a/test.rs\n+++ b/test.rs\n@@ -1 +1 @@\n-old\n+new\n";

    let mut child = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("--json")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(diff.as_bytes())
        .unwrap();
    drop(child.stdin.take());

    let out = child.wait_with_output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "diffuse --json must exit 0, stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let wire: serde_json::Value = serde_json::from_str(&String::from_utf8_lossy(&out.stdout))
        .expect("stdout must be wire JSON");
    assert_eq!(wire["files"].as_array().unwrap().len(), 1);
    assert_eq!(wire["files"][0]["path"], "test.rs");
    assert_eq!(wire["files"][0]["hunks"].as_array().unwrap().len(), 1);
}

#[test]
fn diffuse_staged_flag_excludes_untracked_files() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();

    let repo = init_repo(dir).unwrap();
    commit_files(&repo, "init", &[("tracked.rs", "fn tracked() {}\n")]).unwrap();

    // Create untracked file
    fs::write(dir.join("untracked.rs"), "fn untracked() {}\n").unwrap();

    // 1. With --staged
    let out_staged = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("-p")
        .arg("--staged")
        .current_dir(dir)
        .output()
        .unwrap();

    assert_eq!(
        out_staged.status.code(),
        Some(0),
        "diffuse -p --staged must exit 0, stderr: {}",
        String::from_utf8_lossy(&out_staged.stderr)
    );
    let stdout_staged = String::from_utf8_lossy(&out_staged.stdout);
    assert!(
        !stdout_staged.contains("untracked.rs"),
        "diffuse --staged stdout must NOT contain untracked files, got: {stdout_staged}"
    );

    // 2. With --cached
    let out_cached = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("-p")
        .arg("--cached")
        .current_dir(dir)
        .output()
        .unwrap();

    assert_eq!(
        out_cached.status.code(),
        Some(0),
        "diffuse -p --cached must exit 0, stderr: {}",
        String::from_utf8_lossy(&out_cached.stderr)
    );
    let stdout_cached = String::from_utf8_lossy(&out_cached.stdout);
    assert!(
        !stdout_cached.contains("untracked.rs"),
        "diffuse --cached stdout must NOT contain untracked files, got: {stdout_cached}"
    );

    // 3. With -s (short flag parsed by Clap)
    let out_short_s = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("-p")
        .arg("-s")
        .current_dir(dir)
        .output()
        .unwrap();

    assert_eq!(
        out_short_s.status.code(),
        Some(0),
        "diffuse -p -s must exit 0, stderr: {}",
        String::from_utf8_lossy(&out_short_s.stderr)
    );
    let stdout_short_s = String::from_utf8_lossy(&out_short_s.stdout);
    assert!(
        !stdout_short_s.contains("untracked.rs"),
        "diffuse -p -s stdout must NOT contain untracked files, got: {stdout_short_s}"
    );

    // 4. With review --staged subcommand parsed by Clap
    let out_review_staged = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("review")
        .arg("-p")
        .arg("--staged")
        .current_dir(dir)
        .output()
        .unwrap();

    assert_eq!(
        out_review_staged.status.code(),
        Some(0),
        "diffuse review -p --staged must exit 0, stderr: {}",
        String::from_utf8_lossy(&out_review_staged.stderr)
    );
    let stdout_review_staged = String::from_utf8_lossy(&out_review_staged.stdout);
    assert!(
        !stdout_review_staged.contains("untracked.rs"),
        "diffuse review -p --staged stdout must NOT contain untracked files, got: {stdout_review_staged}"
    );
}

#[test]
fn test_cli_notes_subcommand_suite() {
    use diffuse::core::{
        merge::RunKind,
        notes::{NoteStatus, NotesDB, ReviewNote},
        parse::RowKind,
        wire::{OutputRow, OutputRun},
    };

    let dir = tempfile::tempdir().unwrap();
    let notes_path = dir.path().join("notes.json");
    let mut db = NotesDB::new();
    let source_row = OutputRow {
        kind: RowKind::Ctx,
        mov_side: None,
        old_line: None,
        new_line: Some(10),
        runs: vec![OutputRun::new(RunKind::Ctx, "fn original() {}".to_string())],
        wholesale: false,
        group: None,
    };

    let note_open = ReviewNote {
        id: "note-open".into(),
        file: "src/lib.rs".into(),
        location: diffuse::core::notes::NoteLocation::line(
            diffuse::core::notes::DiffCoord::new_side(10),
        ),
        text: "Fix this issue".into(),
        created_at: 1000,
        content_hash: None,
        status: NoteStatus::Open,
        original_source_rows: vec![source_row],
    };
    let note_prog = ReviewNote {
        id: "note-prog".into(),
        file: "src/lib.rs".into(),
        location: diffuse::core::notes::NoteLocation::line(
            diffuse::core::notes::DiffCoord::new_side(20),
        ),
        text: "Working on refactor".into(),
        created_at: 1001,
        content_hash: None,
        status: NoteStatus::InProgress,
        original_source_rows: Vec::new(),
    };
    let note_res = ReviewNote {
        id: "note-res".into(),
        file: "src/main.rs".into(),
        location: diffuse::core::notes::NoteLocation::line(
            diffuse::core::notes::DiffCoord::new_side(30),
        ),
        text: "Already resolved".into(),
        created_at: 1002,
        content_hash: None,
        status: NoteStatus::Resolved,
        original_source_rows: Vec::new(),
    };

    db.add("", note_open);
    db.add("", note_prog);
    db.add("", note_res);
    db.save(
        &notes_path,
        diffuse::core::notes::NotesStorageFormat::RepoKey,
        Some("repo1"),
    )
    .unwrap();

    let notes_file_arg = notes_path.to_str().unwrap();

    // 1. Default notes list: shows Open and InProgress, with resolved summary
    //    count
    let out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("repo1")
        .arg("notes")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("Fix this issue"));
    assert!(stdout.contains("Working on refactor"));
    assert!(!stdout.contains("Already resolved"));
    assert!(stdout.contains("1 resolved"));

    // 2. List --resolved: shows only resolved notes
    let out_res = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("repo1")
        .arg("notes")
        .arg("list")
        .arg("--resolved")
        .output()
        .unwrap();
    assert_eq!(out_res.status.code(), Some(0));
    let stdout_res = String::from_utf8_lossy(&out_res.stdout);
    assert!(!stdout_res.contains("Fix this issue"));
    assert!(stdout_res.contains("Already resolved"));

    // 3. List --in-progress: shows only in-progress notes
    let out_prog = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("repo1")
        .arg("notes")
        .arg("list")
        .arg("--in-progress")
        .output()
        .unwrap();
    assert_eq!(out_prog.status.code(), Some(0));
    let stdout_prog = String::from_utf8_lossy(&out_prog.stdout);
    assert!(stdout_prog.contains("Working on refactor"));
    assert!(!stdout_prog.contains("Fix this issue"));
    assert!(!stdout_prog.contains("Already resolved"));

    // 4. List --all: shows all notes
    let out_all = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("repo1")
        .arg("notes")
        .arg("list")
        .arg("--all")
        .output()
        .unwrap();
    assert_eq!(out_all.status.code(), Some(0));
    let stdout_all = String::from_utf8_lossy(&out_all.stdout);
    assert!(stdout_all.contains("Fix this issue"));
    assert!(stdout_all.contains("Working on refactor"));
    assert!(stdout_all.contains("Already resolved"));

    // 5. List --json: JSON payload with notes array and resolvedCount
    let out_json = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("repo1")
        .arg("notes")
        .arg("list")
        .arg("--json")
        .output()
        .unwrap();
    assert_eq!(out_json.status.code(), Some(0));
    let v: serde_json::Value = serde_json::from_slice(&out_json.stdout).unwrap();
    assert_eq!(v["resolvedCount"], 1);
    assert_eq!(v["notes"].as_array().unwrap().len(), 2);

    // 6. Show with --show-source
    let out_show = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("repo1")
        .arg("notes")
        .arg("show")
        .arg("note-open")
        .arg("--show-source")
        .output()
        .unwrap();
    assert_eq!(out_show.status.code(), Some(0));
    let stdout_show = String::from_utf8_lossy(&out_show.stdout);
    assert!(stdout_show.contains("Note:     note-open"));
    assert!(stdout_show.contains("fn original() {}"));
    assert!(
        !stdout_show.contains('│'),
        "source lines must not have indentation '│': {stdout_show}"
    );
    assert!(stdout_show.contains("Fix this issue"));

    // 7. Reply with --resolve
    let out_reply = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("repo1")
        .arg("notes")
        .arg("reply")
        .arg("note-open")
        .arg("-m")
        .arg("I have addressed it")
        .arg("--resolve")
        .output()
        .unwrap();
    assert_eq!(out_reply.status.code(), Some(0));
    let db = diffuse::core::notes::NotesDB::load(
        &notes_path,
        diffuse::core::notes::NotesStorageFormat::RepoKey,
        Some("repo1"),
    );
    let (_, _, note) = db.find_by_id("note-open").unwrap();
    assert_eq!(note.status, NoteStatus::Resolved);
    assert_eq!(note.text, "I have addressed it\n\n> Fix this issue");

    // 8. Progress
    let out_mark_prog = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("repo1")
        .arg("notes")
        .arg("progress")
        .arg("note-open")
        .output()
        .unwrap();
    assert_eq!(out_mark_prog.status.code(), Some(0));
    let db = diffuse::core::notes::NotesDB::load(
        &notes_path,
        diffuse::core::notes::NotesStorageFormat::RepoKey,
        Some("repo1"),
    );
    let (_, _, note) = db.find_by_id("note-open").unwrap();
    assert_eq!(note.status, NoteStatus::InProgress);

    // 9. Open / Reopen
    let out_open = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("repo1")
        .arg("notes")
        .arg("open")
        .arg("note-open")
        .output()
        .unwrap();
    assert_eq!(out_open.status.code(), Some(0));
    let db = diffuse::core::notes::NotesDB::load(
        &notes_path,
        diffuse::core::notes::NotesStorageFormat::RepoKey,
        Some("repo1"),
    );
    let (_, _, note) = db.find_by_id("note-open").unwrap();
    assert_eq!(note.status, NoteStatus::Open);

    // 10. Status explicit
    let out_status = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("repo1")
        .arg("notes")
        .arg("status")
        .arg("note-open")
        .arg("resolved")
        .output()
        .unwrap();
    assert_eq!(out_status.status.code(), Some(0));
    let db = diffuse::core::notes::NotesDB::load(
        &notes_path,
        diffuse::core::notes::NotesStorageFormat::RepoKey,
        Some("repo1"),
    );
    let (_, _, note) = db.find_by_id("note-open").unwrap();
    assert_eq!(note.status, NoteStatus::Resolved);
}

#[test]
fn test_cli_notes_add_subcommand() {
    use diffuse::core::notes::NoteStatus;

    let tmp = tempfile::tempdir().unwrap();
    let notes_path = tmp.path().join("notes.json");
    let notes_file_arg = notes_path.to_str().unwrap();

    // A real repository with an uncommitted modification: the create flow
    // anchors notes against the reviewed diff rows.
    let repo = init_repo(tmp.path()).unwrap();
    let _ = commit_files(
        &repo,
        "commit 1",
        &[(
            "foo.rs",
            "fn first() {}\nfn second() {}\nfn third() {}\nfn fourth() {}\n",
        )],
    )
    .unwrap();
    std::fs::write(
        tmp.path().join("foo.rs"),
        "fn first() {}\nfn second() renamed() {}\nfn third() {}\n",
    )
    .unwrap();

    // 1. Create a note with coordinates in the target string: the stored rows
    //    are the actual diff rows the note was created against.
    let out1 = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(tmp.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("test-repo")
        .arg("notes")
        .arg("add")
        .arg("foo.rs:1-2")
        .arg("-m")
        .arg("First two functions")
        .output()
        .unwrap();
    assert_eq!(
        out1.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out1.stderr)
    );
    let db = diffuse::core::notes::NotesDB::load(
        &notes_path,
        diffuse::core::notes::NotesStorageFormat::RepoKey,
        Some("test-repo"),
    );
    let notes = db.query_for_file(None, "foo.rs");
    assert_eq!(notes.len(), 1);
    let n1 = &notes[0];
    assert_eq!(n1.file, Path::new("foo.rs"));
    assert_eq!(n1.start(), 1);
    assert_eq!(n1.end(), 2);
    assert_eq!(n1.status, NoteStatus::Open);
    assert_eq!(n1.text, "First two functions");
    assert_eq!(n1.original_source_rows.len(), 2);
    assert_eq!(n1.original_source_rows[0].text(), "fn first() {}");
    assert_eq!(
        n1.original_source_rows[1].text(),
        "fn second() renamed() {}"
    );
    // Both context and modification rows carry their corresponding line
    // numbers.
    assert_eq!(n1.original_source_rows[0].old_line, Some(1));
    assert_eq!(n1.original_source_rows[0].new_line, Some(1));
    assert_eq!(n1.original_source_rows[1].old_line, Some(2));
    assert!(n1.content_hash.is_some());

    // 2. Create a note with explicit --new and --status
    let out2 = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(tmp.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("test-repo")
        .arg("notes")
        .arg("add")
        .arg("foo.rs")
        .arg("--new")
        .arg("3")
        .arg("-m")
        .arg("Third function")
        .arg("--status")
        .arg("in-progress")
        .output()
        .unwrap();
    assert_eq!(out2.status.code(), Some(0));
    let db = diffuse::core::notes::NotesDB::load(
        &notes_path,
        diffuse::core::notes::NotesStorageFormat::RepoKey,
        Some("test-repo"),
    );
    let notes = db.query_for_file(None, "foo.rs");
    assert_eq!(notes.len(), 2);
    let n2 = &notes[1];
    assert_eq!(n2.start(), 3);
    assert_eq!(n2.end(), 3);
    assert_eq!(n2.status, NoteStatus::InProgress);

    // 3. Create a note on the pre-image side of a deletion
    std::fs::write(
        tmp.path().join("foo.rs"),
        "fn first() {}\nfn second() renamed() {}\n",
    )
    .unwrap();
    let out3 = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(tmp.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("test-repo")
        .arg("notes")
        .arg("add")
        .arg("foo.rs")
        .arg("--old")
        .arg("3")
        .arg("-m")
        .arg("Deleted third function")
        .output()
        .unwrap();
    assert_eq!(
        out3.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out3.stderr)
    );
    let db = diffuse::core::notes::NotesDB::load(
        &notes_path,
        diffuse::core::notes::NotesStorageFormat::RepoKey,
        Some("test-repo"),
    );
    let notes = db.query_for_file(None, "foo.rs");
    assert_eq!(notes.len(), 3);
    let n3 = &notes[2];
    assert_eq!(n3.start(), 3);
    assert!(n3.original_source_rows[0].old_line.is_some());
    assert_eq!(n3.original_source_rows[0].text(), "fn third() {}");

    // 4. A both-side anchor must locate the same diff rows
    let out4 = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(tmp.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("test-repo")
        .arg("notes")
        .arg("add")
        .arg("foo.rs")
        .arg("--old")
        .arg("7")
        .arg("--new")
        .arg("1")
        .arg("-m")
        .arg("Conflicting sides")
        .output()
        .unwrap();
    assert_eq!(out4.status.code(), Some(1));

    // 5. Missing files are rejected
    let out5 = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(tmp.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("test-repo")
        .arg("notes")
        .arg("add")
        .arg("missing.rs:10")
        .arg("-m")
        .arg("Missing file note")
        .output()
        .unwrap();
    assert_eq!(out5.status.code(), Some(1));

    // 6. Using alias 'create' and --json
    let out6 = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(tmp.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("test-repo")
        .arg("notes")
        .arg("create")
        .arg("foo.rs:1")
        .arg("-m")
        .arg("JSON create")
        .arg("--json")
        .output()
        .unwrap();
    assert_eq!(out6.status.code(), Some(0));
    let v: serde_json::Value = serde_json::from_slice(&out6.stdout).unwrap();
    assert_eq!(v["file"], "foo.rs");
    assert_eq!(v["text"], "JSON create");
    assert!(v["location"]["coord"].is_object());

    // 7. Using -r / --rev to create and list notes against a commit range
    let c2 = commit_files(
        &repo,
        "commit 2",
        &[("foo.rs", "fn first() {}\nfn second() {}\n")],
    )
    .unwrap();
    let c3 = commit_files(
        &repo,
        "commit 3",
        &[("foo.rs", "fn first() {}\nfn second() {}\nfn third() {}\n")],
    )
    .unwrap();
    let c1_sha = repo.rev_to_full_hash("HEAD~2").unwrap();
    let c2_sha = c2.to_string();
    let c3_sha = c3.to_string();

    let out7 = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(tmp.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("test-repo")
        .arg("notes")
        .arg("create")
        .arg("foo.rs:1")
        .arg("-m")
        .arg("Range note")
        .arg("-r")
        .arg(format!("{c1_sha}..{c3_sha}"))
        .output()
        .unwrap();
    assert_eq!(
        out7.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out7.stderr)
    );

    let db = diffuse::core::notes::NotesDB::load(
        &notes_path,
        diffuse::core::notes::NotesStorageFormat::RepoKey,
        Some("test-repo"),
    );
    let expected_rev_key = format!("{c1_sha}..{c2_sha}");
    assert!(
        db.contains_rev(&expected_rev_key),
        "expected rev key {expected_rev_key} in test-repo, found: {:?}",
        db.rev_keys().collect::<Vec<_>>()
    );

    // Query back using list -r
    let out_list = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(tmp.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("test-repo")
        .arg("notes")
        .arg("list")
        .arg("-r")
        .arg(format!("{c1_sha}..{c3_sha}"))
        .arg("--json")
        .output()
        .unwrap();
    assert_eq!(out_list.status.code(), Some(0));
    let list_v: serde_json::Value = serde_json::from_slice(&out_list.stdout).unwrap();
    assert_eq!(list_v["notes"].as_array().unwrap().len(), 1);
    assert_eq!(list_v["notes"][0]["text"], "Range note");

    // Query back using diffuse notes <c1>..<c3> (positional range arg, default
    // list action)
    let out_pos = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(tmp.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("test-repo")
        .arg("notes")
        .arg(format!("{c1_sha}..{c3_sha}"))
        .output()
        .unwrap();
    assert_eq!(out_pos.status.code(), Some(0));
    let stdout_pos = String::from_utf8_lossy(&out_pos.stdout);
    assert!(stdout_pos.contains("Range note"));
    assert!(v["contentHash"].is_string());
    assert!(!v["originalSourceRows"].as_array().unwrap().is_empty());
}

#[test]
fn test_notes_list_revisions_and_pathspecs() {
    use diffuse::core::notes::{NoteStatus, ReviewNote};

    let dir = tempfile::tempdir().unwrap();
    let repo = init_repo(dir.path()).unwrap();

    // Commit 1 (c1)
    let c1 = commit_files(
        &repo,
        "commit 1",
        &[("src/a.txt", "hello\nworld\n"), ("src/b.txt", "foo\nbar\n")],
    )
    .unwrap()
    .to_string();

    // Commit 2 (c2)
    let c2 = commit_files(
        &repo,
        "commit 2",
        &[
            ("src/a.txt", "hello\nworld\nextra\n"),
            ("doc/readme.txt", "documentation\n"),
        ],
    )
    .unwrap()
    .to_string();

    let notes_file = tempfile::NamedTempFile::new().unwrap();
    let notes_path = notes_file.path().to_path_buf();
    let mut db = diffuse::core::notes::NotesDB::load(
        &notes_path,
        diffuse::core::notes::NotesStorageFormat::RepoKey,
        Some("test-repo"),
    );

    // Notes on c1
    let note_c1_a = ReviewNote {
        id: "c1-a".into(),
        file: "src/a.txt".into(),
        location: diffuse::core::notes::NoteLocation::line(
            diffuse::core::notes::DiffCoord::new_side(1),
        ),
        text: "Note on c1 file a".into(),
        created_at: 100,
        status: NoteStatus::Open,
        ..Default::default()
    };
    let note_c1_b = ReviewNote {
        id: "c1-b".into(),
        file: "src/b.txt".into(),
        location: diffuse::core::notes::NoteLocation::line(
            diffuse::core::notes::DiffCoord::new_side(1),
        ),
        text: "Note on c1 file b".into(),
        created_at: 101,
        status: NoteStatus::Open,
        ..Default::default()
    };
    db.add(&c1, note_c1_a);
    db.add(&c1, note_c1_b);

    // Notes on c2
    let note_c2_a = ReviewNote {
        id: "c2-a".into(),
        file: "src/a.txt".into(),
        location: diffuse::core::notes::NoteLocation::line(
            diffuse::core::notes::DiffCoord::new_side(1),
        ),
        text: "Note on c2 file a".into(),
        created_at: 200,
        status: NoteStatus::Open,
        ..Default::default()
    };
    let note_c2_doc = ReviewNote {
        id: "c2-doc".into(),
        file: "doc/readme.txt".into(),
        location: diffuse::core::notes::NoteLocation::line(
            diffuse::core::notes::DiffCoord::new_side(1),
        ),
        text: "Note on c2 doc".into(),
        created_at: 201,
        status: NoteStatus::Open,
        ..Default::default()
    };
    db.add(&c2, note_c2_a);
    db.add(&c2, note_c2_doc);
    db.save(
        &notes_path,
        diffuse::core::notes::NotesStorageFormat::RepoKey,
        Some("test-repo"),
    )
    .unwrap();

    let notes_file_arg = notes_path.to_str().unwrap();

    // 1. Default `diffuse notes list`: scoped to working tree HEAD (c2)
    let out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("test-repo")
        .arg("notes")
        .arg("list")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("Note on c2 file a"));
    assert!(stdout.contains("Note on c2 doc"));
    assert!(!stdout.contains("Note on c1 file a"));
    assert!(!stdout.contains("Note on c1 file b"));

    // 2. `diffuse notes list HEAD~1`: scoped to c1
    let out_c1 = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("test-repo")
        .arg("notes")
        .arg("list")
        .arg("HEAD~1")
        .output()
        .unwrap();
    assert_eq!(out_c1.status.code(), Some(0));
    let stdout_c1 = String::from_utf8_lossy(&out_c1.stdout);
    assert!(stdout_c1.contains("Note on c1 file a"));
    assert!(stdout_c1.contains("Note on c1 file b"));
    assert!(!stdout_c1.contains("Note on c2 file a"));
    assert!(!stdout_c1.contains("Note on c2 doc"));

    // 3. `diffuse notes list -- src/a.txt`: scoped to working tree HEAD (c2),
    //    filtered to src/a.txt
    let out_file = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("test-repo")
        .arg("notes")
        .arg("list")
        .arg("--")
        .arg("src/a.txt")
        .output()
        .unwrap();
    assert_eq!(out_file.status.code(), Some(0));
    let stdout_file = String::from_utf8_lossy(&out_file.stdout);
    assert!(stdout_file.contains("Note on c2 file a"));
    assert!(!stdout_file.contains("Note on c2 doc"));
    assert!(!stdout_file.contains("Note on c1 file a"));
    // 4. `diffuse notes list HEAD~1 -- src/b.txt`: scoped to c1 and filtered to
    //    src/b.txt
    let out_c1_b = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("test-repo")
        .arg("notes")
        .arg("list")
        .arg("HEAD~1")
        .arg("--")
        .arg("src/b.txt")
        .output()
        .unwrap();
    assert_eq!(out_c1_b.status.code(), Some(0));
    let stdout_c1_b = String::from_utf8_lossy(&out_c1_b.stdout);
    assert!(stdout_c1_b.contains("Note on c1 file b"));
    assert!(!stdout_c1_b.contains("Note on c1 file a"));
    assert!(!stdout_c1_b.contains("Note on c2 file a"));

    // 5. `diffuse notes list HEAD~1 -- src/a.txt`: using -- separator syntax
    let out_dash = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("test-repo")
        .arg("notes")
        .arg("list")
        .arg("HEAD~1")
        .arg("--")
        .arg("src/a.txt")
        .output()
        .unwrap();
    assert_eq!(out_dash.status.code(), Some(0));
    let stdout_dash = String::from_utf8_lossy(&out_dash.stdout);
    assert!(stdout_dash.contains("Note on c1 file a"));
    assert!(!stdout_dash.contains("Note on c1 file b"));

    // 6. Shorthand `diffuse notes HEAD~1`: defaults to list action
    let out_short_rev = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("test-repo")
        .arg("notes")
        .arg("HEAD~1")
        .output()
        .unwrap();
    assert_eq!(out_short_rev.status.code(), Some(0));
    let stdout_short_rev = String::from_utf8_lossy(&out_short_rev.stdout);
    assert!(stdout_short_rev.contains("Note on c1 file a"));
    assert!(stdout_short_rev.contains("Note on c1 file b"));
    assert!(!stdout_short_rev.contains("Note on c2 file a"));

    // 7. Shorthand `diffuse notes -- doc/readme.txt`: defaults to list with
    //    path filter
    let out_short_path = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("test-repo")
        .arg("notes")
        .arg("--")
        .arg("doc/readme.txt")
        .output()
        .unwrap();
    assert_eq!(out_short_path.status.code(), Some(0));
    let stdout_short_path = String::from_utf8_lossy(&out_short_path.stdout);
    assert!(stdout_short_path.contains("Note on c2 doc"));
    assert!(!stdout_short_path.contains("Note on c2 file a"));
    assert!(!stdout_short_path.contains("Note on c1"));

    // 8. `diffuse notes list --staged`: scopes to working tree HEAD (c2)
    let out_staged = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("test-repo")
        .arg("notes")
        .arg("list")
        .arg("--staged")
        .output()
        .unwrap();
    assert_eq!(out_staged.status.code(), Some(0));
    let stdout_staged = String::from_utf8_lossy(&out_staged.stdout);
    assert!(stdout_staged.contains("Note on c2 file a"));
    assert!(stdout_staged.contains("Note on c2 doc"));
    assert!(!stdout_staged.contains("Note on c1"));
}

#[test]
fn test_cli_notes_markdown_highlighting() {
    use diffuse::core::notes::{NoteStatus, NotesDB, ReviewNote};

    let dir = tempfile::tempdir().unwrap();
    let notes_path = dir.path().join("notes.json");
    let mut db = NotesDB::new();
    let note = ReviewNote {
        id: "note-md".into(),
        file: "src/main.rs".into(),
        location: diffuse::core::notes::NoteLocation::line(
            diffuse::core::notes::DiffCoord::new_side(42),
        ),
        text:
            "# Important\nPlease inspect **this** change and `call_fn()`:\n```rust\nlet x = 1;\n```"
                .into(),
        created_at: 1000,
        content_hash: None,
        status: NoteStatus::Open,
        original_source_rows: Vec::new(),
    };
    db.add("", note);
    db.save(
        &notes_path,
        diffuse::core::notes::NotesStorageFormat::RepoKey,
        Some("repo1"),
    )
    .unwrap();

    let notes_file_arg = notes_path.to_str().unwrap();

    // 1. Without color: plain markdown preserved verbatim with 2-space
    //    indentation
    let out_plain = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("repo1")
        .arg("--color=never")
        .arg("notes")
        .arg("list")
        .output()
        .unwrap();
    assert_eq!(out_plain.status.code(), Some(0));
    let stdout_plain = String::from_utf8_lossy(&out_plain.stdout);
    assert!(stdout_plain.contains("  # Important"));
    assert!(stdout_plain.contains("  Please inspect **this** change and `call_fn()`:"));
    assert!(stdout_plain.contains("  ```rust"));
    assert!(stdout_plain.contains("  let x = 1;"));
    assert!(stdout_plain.contains("  ```"));
    assert!(!stdout_plain.contains("\x1b["));

    // 2. With --color=always: ANSI SGR highlighting applied to markdown tokens
    //    and fences
    let out_color = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("repo1")
        .arg("--color=always")
        .arg("notes")
        .arg("list")
        .output()
        .unwrap();
    assert_eq!(out_color.status.code(), Some(0));
    let stdout_color = String::from_utf8_lossy(&out_color.stdout);
    assert!(stdout_color.contains("  "));
    assert!(stdout_color.contains("Important"));
    assert!(stdout_color.contains("\x1b[1m"));
    assert!(stdout_color.contains("this"));
    assert!(stdout_color.contains("call_fn()"));
    assert!(stdout_color.contains("let"));

    // 3. With show command and --color=always
    let out_show = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .arg("--notes-file")
        .arg(notes_file_arg)
        .arg("--repo-key")
        .arg("repo1")
        .arg("--color=always")
        .arg("notes")
        .arg("show")
        .arg("note-md")
        .output()
        .unwrap();
    assert_eq!(out_show.status.code(), Some(0));
    let stdout_show = String::from_utf8_lossy(&out_show.stdout);
    assert!(stdout_show.contains("Text:\n"));
    assert!(stdout_show.contains("Important"));
    assert!(stdout_show.contains("\x1b[1m"));
}

/// Regression: one-shot runs that do not print to the terminal must never
/// emit the OSC 11 background query (`ESC ] 11 ; ?`). The terminal answers
/// with its background as *input*; when the 30ms read times out, the late
/// response leaks into the shell as echoed garbage and phantom typed text
/// (`11;rgb:...`). Only the interactive TUI and the pager — both printing to
/// the terminal the user reads — may query; this covers the bare early-exit
/// path that never reaches TUI takeover.
#[cfg(unix)]
#[test]
fn pty_one_shot_run_never_emits_osc11_background_query() {
    use std::io::Read;

    {
        let extra_args = &[] as &[&str];
        let (mut master, slave) = open_cloexec_pty(None);

        // Scrub every env indicator so detection can only succeed via query;
        // force a query-capable TERM so the test is not vacuous.
        let dir = tempfile::tempdir().unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_diffuse"))
            .current_dir(dir.path())
            .args(extra_args)
            .stdin(slave.try_clone().unwrap())
            .stdout(slave)
            .stderr(Stdio::piped())
            .env("TERM", "xterm")
            .env_remove("DIFFUSE_THEME")
            .env_remove("COLORFGBG")
            .env_remove("TERM_BACKGROUND")
            .spawn()
            .unwrap();

        // Drain the pty master on a side thread. Break on EOF *or* read error:
        // Linux reports EIO instead of EOF once the slave side closes.
        let reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let mut chunk = [0u8; 256];
            loop {
                match master.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    Err(_) => break,
                }
            }
            buf
        });

        let out = child.wait_with_output().unwrap();
        let pty_bytes = reader.join().expect("pty reader thread panicked");

        assert_eq!(
            out.status.code(),
            Some(2),
            "must exit 2 on non-repo dir (args {extra_args:?}, stderr: {})",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            !pty_bytes.windows(5).any(|w| w == b"]11;?"),
            "one-shot run {extra_args:?} must not emit the OSC 11 query, pty saw: {pty_bytes:?}"
        );
    }
}

/// The pager asks for the background only while its output is the terminal
/// the user reads. Redirected pager output must stay query-free, so no late
/// reply can land in the shell's input queue.
#[cfg(unix)]
#[test]
fn pager_with_piped_stdout_never_emits_osc11_background_query() {
    use std::os::unix::process::CommandExt;

    let (_master, slave) = open_cloexec_pty(None);
    let repo = setup_repo();

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_diffuse"));
    cmd.arg("-p")
        .current_dir(repo.path())
        .stdin(slave)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("TERM", "xterm")
        .env_remove("DIFFUSE_THEME")
        .env_remove("COLORFGBG")
        .env_remove("TERM_BACKGROUND");
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }

    let out = cmd.output().unwrap();
    assert!(
        !out.stdout.windows(5).any(|window| window == b"]11;?"),
        "redirected pager output must not carry the OSC 11 query, saw: {:?}",
        String::from_utf8_lossy(&out.stdout)
    );
}

/// A redirected run must honor the background the environment declares: a
/// pipe is not a reason to fall back to dark.
#[test]
fn piped_output_uses_the_background_the_environment_declares() {
    let repo = setup_repo();
    let out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("-p")
        .current_dir(repo.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("TERM", "xterm")
        .env("TERM_BACKGROUND", "light")
        .env_remove("DIFFUSE_THEME")
        .env_remove("COLORFGBG")
        .output()
        .unwrap();

    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.stdout
            .windows(LIGHT_ADD_TINT.len())
            .any(|window| window == LIGHT_ADD_TINT),
        "piped output must use the declared light background"
    );
    assert!(
        !out.stdout
            .windows(DARK_ADD_TINT.len())
            .any(|window| window == DARK_ADD_TINT),
        "piped output must not fall back to the dark palette"
    );
}

/// Piped diff into `diffuse -p` still renders to the user's controlling
/// terminal (`/dev/tty`), so it must probe OSC 11 on `/dev/tty` instead of
/// falling back to the dark palette when `stdin` is a pipe.
#[cfg(unix)]
#[test]
fn piped_stdin_pager_queries_dev_tty_and_adopts_light_theme() {
    use std::{
        io::{Read, Write},
        os::unix::process::CommandExt,
    };

    const SAMPLE_DIFF: &str = "\
diff --git a/sample.txt b/sample.txt
--- a/sample.txt
+++ b/sample.txt
@@ -1,1 +1,2 @@
 alpha
+beta
";
    const OSC11_LIGHT_REPLY: &[u8] = b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\";

    let (mut master, slave) = open_cloexec_pty(None);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_diffuse"));
    cmd.arg("-p")
        .stdin(Stdio::piped())
        .stdout(slave)
        .stderr(Stdio::piped())
        .env("TERM", "xterm")
        .env_remove("DIFFUSE_THEME")
        .env_remove("COLORFGBG")
        .env_remove("TERM_BACKGROUND");
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            libc::ioctl(libc::STDOUT_FILENO, libc::TIOCSCTTY as _, 0);
            Ok(())
        });
    }

    let mut child = cmd.spawn().expect("spawn diffuse -p");
    drop(cmd);
    if let Some(mut child_stdin) = child.stdin.take() {
        child_stdin
            .write_all(SAMPLE_DIFF.as_bytes())
            .expect("write sample diff");
    }

    let mut seen = Vec::new();
    let mut replied = false;
    let mut chunk = [0u8; 4096];
    let reader = std::thread::spawn(move || {
        loop {
            match master.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    seen.extend_from_slice(&chunk[..n]);
                    if !replied && seen.windows(6).any(|w| w == b"\x1b]11;?") {
                        replied = true;
                        master
                            .write_all(OSC11_LIGHT_REPLY)
                            .expect("reply to OSC 11 query");
                    }
                }
                Err(_) => break,
            }
        }
        (seen, replied)
    });

    let out = child.wait_with_output().expect("wait for diffuse -p");
    let (pty_bytes, replied) = reader.join().expect("pty reader panicked");

    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        replied,
        "piped stdin pager must emit OSC 11 query on controlling tty, saw: {:?}",
        String::from_utf8_lossy(&pty_bytes)
    );
    assert!(
        pty_bytes
            .windows(LIGHT_ADD_TINT.len())
            .any(|w| w == LIGHT_ADD_TINT),
        "piped stdin pager must adopt the reported light theme, saw: {:?}",
        String::from_utf8_lossy(&pty_bytes)
    );
    assert!(
        !pty_bytes
            .windows(DARK_ADD_TINT.len())
            .any(|w| w == DARK_ADD_TINT),
        "piped stdin pager must not fall back to the dark palette"
    );
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                // Golden acceptance test suites store historical corpus
                // snapshots which must not be inspected as live workspace code.
                if entry.file_name() != "golden" {
                    collect_rs_files(&path, out);
                }
            } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }
}

/// Regression and architectural guard: verify that zero subprocess git
/// invocations exist anywhere across any Rust source file in the workspace.
#[test]
fn assert_zero_git_subprocess_invocations_in_workspace() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace_root = manifest_dir.parent().unwrap().parent().unwrap();
    let mut rs_files = Vec::new();

    for dir_name in ["crates", "tests"] {
        collect_rs_files(&workspace_root.join(dir_name), &mut rs_files);
    }

    let mut violations = Vec::new();
    for path in rs_files {
        let content = fs::read_to_string(&path).unwrap();
        for (idx, line) in content.lines().enumerate() {
            if line.contains("Command::new(\"git\")") || line.contains("Command::new(\"git.exe\")")
            {
                violations.push(format!("{}:{}: {}", path.display(), idx + 1, line.trim()));
            }
        }
    }

    assert!(
        violations.is_empty(),
        "Detected forbidden git subprocess invocations:\n{}",
        violations.join("\n")
    );
}

#[test]
fn test_dynamic_completion_git_revisions_and_ranges() {
    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path();
    let repo = diffuse_git::testing::init_repo(repo_dir).unwrap();
    diffuse_git::testing::commit_files(&repo, "Initial commit", &[("file.txt", "hello\n")])
        .unwrap();

    // Create a sub-directory to verify parent directory walk
    let sub = repo_dir.join("sub/path");
    fs::create_dir_all(&sub).unwrap();

    // Test completion of HEAD from sub-directory
    let out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("--")
        .arg("diffuse")
        .arg("HEA")
        .current_dir(&sub)
        .env("COMPLETE", "bash")
        .env("_CLAP_COMPLETE_INDEX", "1")
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("HEAD"), "stdout: {stdout}");

    // Test completion of relative notation HEAD~
    let out_rel = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("--")
        .arg("diffuse")
        .arg("HEAD~")
        .current_dir(&sub)
        .env("COMPLETE", "bash")
        .env("_CLAP_COMPLETE_INDEX", "1")
        .output()
        .unwrap();

    assert_eq!(out_rel.status.code(), Some(0));
    let stdout_rel = String::from_utf8_lossy(&out_rel.stdout);
    assert!(stdout_rel.contains("HEAD~1"), "stdout: {stdout_rel}");

    // Test completion of commit ranges main..HEA
    let out_range = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("--")
        .arg("diffuse")
        .arg("main..HEA")
        .current_dir(&sub)
        .env("COMPLETE", "bash")
        .env("_CLAP_COMPLETE_INDEX", "1")
        .output()
        .unwrap();

    assert_eq!(out_range.status.code(), Some(0));
    let stdout_range = String::from_utf8_lossy(&out_range.stdout);
    assert!(
        stdout_range.contains("main..HEAD"),
        "stdout: {stdout_range}"
    );
}

#[test]
fn test_dynamic_completion_pathspecs_after_double_dash() {
    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path();
    let repo = diffuse_git::testing::init_repo(repo_dir).unwrap();

    // Commit v1: top-level file, unchanged directory, nested subdir, and files
    // that will change or be deleted in v2.
    let c1 = diffuse_git::testing::commit_files(
        &repo,
        "v1",
        &[
            ("top_unchanged.md", "# top\n"),
            ("docs/guide.md", "# guide\n"),
            ("src/unchanged.rs", "fn stay() {}\n"),
            ("src/sub/deep.rs", "fn deep() {}\n"),
            ("src/changed.rs", "fn old() {}\n"),
            ("src/removed.rs", "fn gone() {}\n"),
        ],
    )
    .unwrap();
    diffuse_git::testing::create_tag(&repo, "v1", c1).unwrap();

    // Commit v2: deletes src/removed.rs, modifies src/changed.rs, adds
    // src/added.rs.
    diffuse_git::testing::delete_files(&repo, "remove", &["src/removed.rs"]).unwrap();
    let c2 = diffuse_git::testing::commit_files(
        &repo,
        "v2",
        &[
            ("src/changed.rs", "fn new() {}\n"),
            ("src/added.rs", "fn brand_new() {}\n"),
        ],
    )
    .unwrap();
    diffuse_git::testing::create_tag(&repo, "v2", c2).unwrap();

    // Commit v3 (after v2): adds a file that does NOT exist in v1..v2.
    diffuse_git::testing::commit_files(&repo, "v3", &[("later_only.rs", "fn later() {}\n")])
        .unwrap();

    // Local working-tree modification + untracked file.
    fs::write(repo_dir.join("src/unchanged.rs"), "fn stay_dirty() {}\n").unwrap();
    fs::write(repo_dir.join("local_untracked.txt"), "scratch\n").unwrap();

    let run_complete = |cwd: &std::path::Path, words: &[&str], index: usize| -> Vec<String> {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_diffuse"));
        cmd.arg("--")
            .args(words)
            .current_dir(cwd)
            .env("COMPLETE", "bash")
            .env("_CLAP_COMPLETE_INDEX", index.to_string());
        let out = cmd.output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "completion stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|l| !l.is_empty())
            .map(ToString::to_string)
            .collect()
    };

    // 1. `diffuse v1..v2 -- <TAB>` at root: single-level entries only,
    //    directories containing changes first, unchanged entries after, and no
    //    nested paths, subcommands, git refs, or files absent from v1..v2.
    let sep = std::path::MAIN_SEPARATOR_STR;
    let range_root = run_complete(repo_dir, &["diffuse", "v1..v2", "--", ""], 3);
    assert_eq!(
        range_root,
        vec![
            format!("src{sep}"),
            format!("docs{sep}"),
            "top_unchanged.md".to_string(),
        ],
        "root completion must only list top-level entries with changed dirs first"
    );

    // 2. Drill into `src/`: direct children only, changed files before
    //    unchanged files and subdirs, no deeply nested `src/sub/deep.rs`.
    let range_src = run_complete(repo_dir, &["diffuse", "v1..v2", "--", "src/"], 3);
    assert_eq!(
        range_src,
        vec![
            "src/added.rs".to_string(),
            "src/changed.rs".to_string(),
            "src/removed.rs".to_string(),
            format!("src/sub{sep}"),
            "src/unchanged.rs".to_string(),
        ],
        "directory completion must show direct children with changed files first"
    );

    // 3. Drill one level deeper into `src/sub/`.
    let range_sub = run_complete(repo_dir, &["diffuse", "v1..v2", "--", "src/sub/"], 3);
    assert_eq!(range_sub, vec!["src/sub/deep.rs".to_string()]);

    // 4. Subdirectory CWD + prefix filtering + deduplication of already-given.
    let sub_items = run_complete(
        &repo_dir.join("src"),
        &["diffuse", "v1..v2", "--", "added.rs", "ch"],
        4,
    );
    assert_eq!(sub_items, vec!["changed.rs".to_string()]);

    // 5. Working-tree `diffuse -- <TAB>`: single-level root entries with
    //    changed/untracked entries before unchanged entries.
    let wt_root = run_complete(repo_dir, &["diffuse", "--", ""], 2);
    assert_eq!(
        wt_root,
        vec![
            "local_untracked.txt".to_string(),
            format!("src{sep}"),
            format!("docs{sep}"),
            "later_only.rs".to_string(),
            "top_unchanged.md".to_string(),
        ],
        "working-tree root completion must stay single-level with dirty/untracked first"
    );
}

#[test]
fn test_explicit_unmodified_file_pathspec_vs_directory_pathspec() {
    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path();
    let repo = diffuse_git::testing::init_repo(repo_dir).unwrap();

    let c1 = diffuse_git::testing::commit_files(
        &repo,
        "v1",
        &[
            ("docs/guide.md", "# Guide\nLine two\n"),
            ("src/changed.rs", "fn old() {}\n"),
            ("src/unchanged.rs", "fn stay() {}\n"),
        ],
    )
    .unwrap();
    diffuse_git::testing::create_tag(&repo, "v1", c1).unwrap();

    let c2 = diffuse_git::testing::commit_files(
        &repo,
        "v2",
        &[
            ("src/changed.rs", "fn new() {}\n"),
            ("src/added.rs", "fn added() {}\n"),
        ],
    )
    .unwrap();
    diffuse_git::testing::create_tag(&repo, "v2", c2).unwrap();

    // Dirty working tree + untracked file to ensure worktree pathspecs also
    // isolate strictly to the requested file(s).
    fs::write(repo_dir.join("src/changed.rs"), "fn dirty() {}\n").unwrap();
    fs::write(repo_dir.join("scratch.txt"), "untracked\n").unwrap();

    let run_json = |args: &[&str]| -> diffuse::core::wire::PipelineOutput {
        let out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
            .args(args)
            .current_dir(repo_dir)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "diffuse {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).expect("valid PipelineOutput JSON")
    };

    // 1. Exact unchanged file in commit range -> ONLY that file, marked
    //    Unmodified, with its content synthesized as common context.
    let single_unmod = run_json(&["--json", "v1..v2", "--", "docs/guide.md"]);
    assert_eq!(single_unmod.files.len(), 1);
    assert_eq!(single_unmod.files[0].path, Path::new("docs/guide.md"));
    assert_eq!(
        single_unmod.files[0].status,
        diffuse::core::FileStatus::Unmodified
    );
    assert!(
        !single_unmod.files[0].hunks.is_empty(),
        "unmodified file must synthesize context hunk so user can inspect content"
    );

    // 2. Directory pathspec containing only unchanged files -> 0 files (never
    //    expands unmodified files for directories).
    let dir_unchanged = run_json(&["--json", "v1..v2", "--", "docs/"]);
    assert!(
        dir_unchanged.files.is_empty(),
        "directory pathspec with no changes must remain empty: {:?}",
        dir_unchanged
            .files
            .iter()
            .map(|f| &f.path)
            .collect::<Vec<_>>()
    );
    let dir_no_slash = run_json(&["--json", "v1..v2", "--", "docs"]);
    assert!(
        dir_no_slash.files.is_empty(),
        "directory pathspec without trailing slash must also remain empty"
    );

    // 3. Directory pathspec containing mixed changed & unchanged files -> ONLY
    //    changed files in that directory.
    let dir_mixed = run_json(&["--json", "v1..v2", "--", "src/"]);
    let mut dir_paths: Vec<&Path> = dir_mixed.files.iter().map(|f| f.path.as_path()).collect();
    dir_paths.sort_unstable();
    assert_eq!(
        dir_paths,
        vec![Path::new("src/added.rs"), Path::new("src/changed.rs")]
    );

    // 4. Combined changed + unchanged exact file pathspecs -> both shown,
    //    nothing else.
    let combined = run_json(&["--json", "v1..v2", "--", "src/changed.rs", "docs/guide.md"]);
    assert_eq!(combined.files.len(), 2);
    assert_eq!(combined.files[0].path, Path::new("src/changed.rs"));
    assert_eq!(
        combined.files[0].status,
        diffuse::core::FileStatus::Modified
    );
    assert_eq!(combined.files[1].path, Path::new("docs/guide.md"));
    assert_eq!(
        combined.files[1].status,
        diffuse::core::FileStatus::Unmodified
    );

    // 5. Working-tree exact unchanged file -> ONLY that file, Unmodified.
    let wt_unmod = run_json(&["--json", "--", "docs/guide.md"]);
    assert_eq!(wt_unmod.files.len(), 1);
    assert_eq!(wt_unmod.files[0].path, Path::new("docs/guide.md"));
    assert_eq!(
        wt_unmod.files[0].status,
        diffuse::core::FileStatus::Unmodified
    );

    // 6. Staged exact unchanged file -> ONLY that file, Unmodified.
    let staged_unmod = run_json(&["--json", "--staged", "--", "docs/guide.md"]);
    assert_eq!(staged_unmod.files.len(), 1);
    assert_eq!(staged_unmod.files[0].path, Path::new("docs/guide.md"));
    assert_eq!(
        staged_unmod.files[0].status,
        diffuse::core::FileStatus::Unmodified
    );
}

#[test]
fn test_git_missing_pathspec_fails_fast_and_excludes_allowed() {
    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path();
    let repo = diffuse_git::testing::init_repo(repo_dir).unwrap();

    let c1 =
        diffuse_git::testing::commit_files(&repo, "v1", &[("src/a.rs", "fn a1() {}\n")]).unwrap();
    diffuse_git::testing::create_tag(&repo, "v1", c1).unwrap();
    let c2 =
        diffuse_git::testing::commit_files(&repo, "v2", &[("src/a.rs", "fn a2() {}\n")]).unwrap();
    diffuse_git::testing::create_tag(&repo, "v2", c2).unwrap();

    for args in [
        &["--json", "v1..v2", "--", "does_not_exist.rs"][..],
        &["--json", "--", "does_not_exist.rs"][..],
        &["--json", "--staged", "--", "does_not_exist.rs"][..],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
            .args(args)
            .current_dir(repo_dir)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(2),
            "missing git pathspec for {args:?} must fail fast with exit 2"
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("does_not_exist.rs"),
            "stderr must identify missing pathspec: {stderr}"
        );
    }

    // Exclusion of a nonexistent path never fails.
    let excl = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .args(["--json", "v1..v2", "--", ":!does_not_exist.rs"])
        .current_dir(repo_dir)
        .output()
        .unwrap();
    assert_eq!(
        excl.status.code(),
        Some(0),
        "excluding a nonexistent path must succeed, stderr: {}",
        String::from_utf8_lossy(&excl.stderr)
    );
}

#[test]
fn test_paths_diff_pathspec_filtering_unmodified_and_fail_fast() {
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

    let run = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_diffuse"))
            .arg("--json")
            .arg(&old_dir)
            .arg(&new_dir)
            .arg("--")
            .args(extra)
            .output()
            .unwrap()
    };

    // Exact unchanged file -> Unmodified with content hunk.
    let out_same = run(&["sub/same.rs"]);
    assert_eq!(out_same.status.code(), Some(0));
    let parsed_same: diffuse::core::wire::PipelineOutput =
        serde_json::from_slice(&out_same.stdout).unwrap();
    assert_eq!(parsed_same.files.len(), 1);
    assert_eq!(parsed_same.files[0].path, Path::new("sub/same.rs"));
    assert_eq!(
        parsed_same.files[0].status,
        diffuse::core::FileStatus::Unmodified
    );
    assert!(!parsed_same.files[0].hunks.is_empty());

    // Directory pathspec -> changed files only.
    let out_dir = run(&["sub/"]);
    assert_eq!(out_dir.status.code(), Some(0));
    let parsed_dir: diffuse::core::wire::PipelineOutput =
        serde_json::from_slice(&out_dir.stdout).unwrap();
    assert_eq!(parsed_dir.files.len(), 1);
    assert_eq!(parsed_dir.files[0].path, Path::new("sub/mod.rs"));

    // Exclusion pathspec -> other.rs only.
    let out_excl = run(&[":!sub/"]);
    assert_eq!(out_excl.status.code(), Some(0));
    let parsed_excl: diffuse::core::wire::PipelineOutput =
        serde_json::from_slice(&out_excl.stdout).unwrap();
    assert_eq!(parsed_excl.files.len(), 1);
    assert_eq!(parsed_excl.files[0].path, Path::new("other.rs"));

    // Nonexistent pathspec -> fail fast with exit 2.
    let out_missing = run(&["missing.rs"]);
    assert_eq!(out_missing.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out_missing.stderr).contains("missing.rs"),
        "stderr must mention missing.rs"
    );
}

#[test]
fn test_patch_and_stdin_single_pass_pathspecs_warnings_and_exit_code() {
    let tmp = tempfile::tempdir().unwrap();
    let patch_path = tmp.path().join("changes.patch");
    let multi_patch = "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1 +1 @@
-old_a
+new_a
diff --git a/b.rs b/b.rs
--- a/b.rs
+++ b/b.rs
@@ -1 +1 @@
-old_b
+new_b
diff --git a/sub/c.rs b/sub/c.rs
--- a/sub/c.rs
+++ b/sub/c.rs
@@ -1 +1 @@
-old_c
+new_c
";
    fs::write(&patch_path, multi_patch).unwrap();

    // 1. Exact matching pathspec on --diff -> exit 0, only a.rs, empty stderr.
    let ok_out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .args(["--json", "--diff"])
        .arg(&patch_path)
        .args(["--", "a.rs"])
        .output()
        .unwrap();
    assert_eq!(ok_out.status.code(), Some(0));
    assert!(ok_out.stderr.is_empty());
    let ok_parsed: diffuse::core::wire::PipelineOutput =
        serde_json::from_slice(&ok_out.stdout).unwrap();
    assert_eq!(ok_parsed.files.len(), 1);
    assert_eq!(ok_parsed.files[0].path, Path::new("a.rs"));

    // 2. Exclusion on --diff -> exit 0, b.rs + sub/c.rs.
    let excl_out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .args(["--json", "--diff"])
        .arg(&patch_path)
        .args(["--", ":!a.rs"])
        .output()
        .unwrap();
    assert_eq!(excl_out.status.code(), Some(0));
    let excl_parsed: diffuse::core::wire::PipelineOutput =
        serde_json::from_slice(&excl_out.stdout).unwrap();
    let excl_paths: Vec<&Path> = excl_parsed.files.iter().map(|f| f.path.as_path()).collect();
    assert_eq!(excl_paths, vec![Path::new("b.rs"), Path::new("sub/c.rs")]);

    // 3. Partial match on --diff -> emits matching a.rs, warns on missing.rs,
    //    exits 2.
    let warn_out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .args(["--json", "--diff"])
        .arg(&patch_path)
        .args(["--", "a.rs", "missing.rs"])
        .output()
        .unwrap();
    assert_eq!(warn_out.status.code(), Some(2));
    let warn_parsed: diffuse::core::wire::PipelineOutput =
        serde_json::from_slice(&warn_out.stdout).unwrap();
    assert_eq!(warn_parsed.files.len(), 1);
    assert_eq!(warn_parsed.files[0].path, Path::new("a.rs"));
    let warn_err = String::from_utf8_lossy(&warn_out.stderr);
    assert!(
        warn_err.contains("missing.rs"),
        "stderr must warn on missing.rs: {warn_err}"
    );

    // 4. Stdin single-pass streaming with matching + missing pathspecs.
    let mut child = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .args(["--json", "--", "a.rs", "missing_stdin.rs"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    Write::write_all(child.stdin.as_mut().unwrap(), multi_patch.as_bytes()).unwrap();
    drop(child.stdin.take());
    let stdin_out = child.wait_with_output().unwrap();
    assert_eq!(stdin_out.status.code(), Some(2));
    let stdin_parsed: diffuse::core::wire::PipelineOutput =
        serde_json::from_slice(&stdin_out.stdout).unwrap();
    assert_eq!(stdin_parsed.files.len(), 1);
    assert_eq!(stdin_parsed.files[0].path, Path::new("a.rs"));
    assert!(String::from_utf8_lossy(&stdin_out.stderr).contains("missing_stdin.rs"));

    // 5. Pager badge index stays dense (1, not 3) when earlier chunks are
    //    filtered out.
    let pager_out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .args(["--no-tui", "--no-color", "--diff"])
        .arg(&patch_path)
        .args(["--", "sub/c.rs"])
        .output()
        .unwrap();
    assert_eq!(pager_out.status.code(), Some(0));
    let pager_stdout = String::from_utf8_lossy(&pager_out.stdout);
    assert!(
        pager_stdout.contains("▼ 1 M sub/c.rs "),
        "first emitted file must have badge 1, got:\n{pager_stdout}"
    );
}

#[test]
fn test_glob_pathspecs_across_git_paths_patch_and_stream() {
    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path().join("repo");
    fs::create_dir_all(&repo_dir).unwrap();
    let repo = diffuse_git::testing::init_repo(&repo_dir).unwrap();
    diffuse_git::testing::commit_files(
        &repo,
        "base",
        &[
            ("alpha/expect/structure.txt", "a1\n"),
            ("alpha/expect/wire.jsonl", "w1\n"),
            ("beta/expect/structure.txt", "b1\n"),
        ],
    )
    .unwrap();

    fs::write(repo_dir.join("alpha/expect/structure.txt"), "a2\n").unwrap();
    fs::write(repo_dir.join("alpha/expect/wire.jsonl"), "w2\n").unwrap();
    fs::write(repo_dir.join("beta/expect/structure.txt"), "b2\n").unwrap();

    // 1. Git worktree with `-C <repo> -- '**/structure.txt'`
    let wt_out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .args(["-C"])
        .arg(&repo_dir)
        .args(["--json", "--", "**/structure.txt"])
        .output()
        .unwrap();
    assert_eq!(wt_out.status.code(), Some(0));
    let wt_parsed: diffuse::core::wire::PipelineOutput =
        serde_json::from_slice(&wt_out.stdout).unwrap();
    let mut wt_paths: Vec<&Path> = wt_parsed.files.iter().map(|f| f.path.as_path()).collect();
    wt_paths.sort_unstable();
    assert_eq!(
        wt_paths,
        vec![
            Path::new("alpha/expect/structure.txt"),
            Path::new("beta/expect/structure.txt")
        ]
    );

    // 2. Git commit range with glob include + glob exclude
    diffuse_git::testing::commit_files(
        &repo,
        "update",
        &[
            ("alpha/expect/structure.txt", "a2\n"),
            ("alpha/expect/wire.jsonl", "w2\n"),
            ("beta/expect/structure.txt", "b2\n"),
        ],
    )
    .unwrap();
    let range_out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .args(["-C"])
        .arg(&repo_dir)
        .args([
            "--json",
            "HEAD~1..HEAD",
            "--",
            "**/structure.txt",
            ":!beta/**",
        ])
        .output()
        .unwrap();
    assert_eq!(range_out.status.code(), Some(0));
    let range_parsed: diffuse::core::wire::PipelineOutput =
        serde_json::from_slice(&range_out.stdout).unwrap();
    assert_eq!(range_parsed.files.len(), 1);
    assert_eq!(
        range_parsed.files[0].path,
        Path::new("alpha/expect/structure.txt")
    );

    // 3. Directory-pair (`Paths`) diff with glob pathspec
    let d1 = tmp.path().join("d1");
    let d2 = tmp.path().join("d2");
    fs::create_dir_all(d1.join("sub")).unwrap();
    fs::create_dir_all(d2.join("sub")).unwrap();
    fs::write(d1.join("sub/structure.txt"), "old\n").unwrap();
    fs::write(d2.join("sub/structure.txt"), "new\n").unwrap();
    fs::write(d1.join("sub/other.jsonl"), "old\n").unwrap();
    fs::write(d2.join("sub/other.jsonl"), "new\n").unwrap();
    let dir_out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("--json")
        .arg(&d1)
        .arg(&d2)
        .args(["--", "**/structure.txt"])
        .output()
        .unwrap();
    assert_eq!(dir_out.status.code(), Some(0));
    let dir_parsed: diffuse::core::wire::PipelineOutput =
        serde_json::from_slice(&dir_out.stdout).unwrap();
    assert_eq!(dir_parsed.files.len(), 1);
    assert_eq!(dir_parsed.files[0].path, Path::new("sub/structure.txt"));

    // 4. Patch file (`--diff`) with matching glob (exit 0) and unmatched glob
    //    (warning + exit 2)
    let patch = "\
diff --git a/a/expect/structure.txt b/a/expect/structure.txt
--- a/a/expect/structure.txt
+++ b/a/expect/structure.txt
@@ -1 +1 @@
-old
+new
diff --git a/a/expect/wire.jsonl b/a/expect/wire.jsonl
--- a/a/expect/wire.jsonl
+++ b/a/expect/wire.jsonl
@@ -1 +1 @@
-old
+new
";
    let patch_path = tmp.path().join("test.patch");
    fs::write(&patch_path, patch).unwrap();
    let patch_ok = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .args(["--json", "--diff"])
        .arg(&patch_path)
        .args(["--", "**/structure.txt"])
        .output()
        .unwrap();
    assert_eq!(patch_ok.status.code(), Some(0));
    let patch_parsed: diffuse::core::wire::PipelineOutput =
        serde_json::from_slice(&patch_ok.stdout).unwrap();
    assert_eq!(patch_parsed.files.len(), 1);
    assert_eq!(
        patch_parsed.files[0].path,
        Path::new("a/expect/structure.txt")
    );

    let patch_miss = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .args(["--json", "--diff"])
        .arg(&patch_path)
        .args(["--", "**/structure.txt", "**/*.md"])
        .output()
        .unwrap();
    assert_eq!(patch_miss.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&patch_miss.stderr).contains("**/*.md"));

    // 5. Real fixed golden corpus check (when initialized): glob include +
    //    exclude over `viewport-scroll-boundaries` fixture snapshots and patch
    //    (deterministic and fast regardless of submodule HEAD history).
    let golden_fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/golden/diffuse/viewport-scroll-boundaries/fixture");
    if golden_fixture.join("diff.patch").exists() {
        let g_out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
            .arg("--json")
            .arg(golden_fixture.join("old"))
            .arg(golden_fixture.join("new"))
            .args(["--", "**/tests.rs", ":!**/event/**"])
            .output()
            .unwrap();
        assert_eq!(g_out.status.code(), Some(0));
        let g_parsed: diffuse::core::wire::PipelineOutput =
            serde_json::from_slice(&g_out.stdout).unwrap();
        let mut g_paths: Vec<&Path> = g_parsed.files.iter().map(|f| f.path.as_path()).collect();
        g_paths.sort_unstable();
        assert_eq!(
            g_paths,
            vec![
                Path::new("crates/diffuse-tui/src/app/geometry/tests.rs"),
                Path::new("crates/diffuse-tui/src/app/navigation/tests.rs"),
            ]
        );
    }
}

#[test]
fn piped_diff_with_redirected_stdout_never_enters_tui() {
    let diff =
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,1 +1,1 @@\n-one\n+ONE\n";
    let mut child = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let mut stdin = child.stdin.take().unwrap();
    Write::write_all(&mut stdin, diff.as_bytes()).unwrap();
    drop(stdin);

    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !stdout.contains("?1049"),
        "must not enter alternate screen when stdout is redirected"
    );
    assert!(stdout.contains("a.txt"));
}

#[test]
fn piped_diff_with_non_tui_flags() {
    let diff =
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,1 +1,1 @@\n-one\n+ONE\n";
    for flag in ["-p", "--no-tui", "--raw"] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_diffuse"))
            .arg(flag)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();

        let mut stdin = child.stdin.take().unwrap();
        Write::write_all(&mut stdin, diff.as_bytes()).unwrap();
        drop(stdin);

        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(0));
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(!stdout.contains("?1049"));
        assert!(stdout.contains("a.txt"));
    }
}

#[cfg(unix)]
#[test]
fn piped_diff_into_diffuse_with_pty_and_pager_flag_never_enters_tui() {
    let (mut master, slave) = open_cloexec_pty(None);

    let diff =
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,1 +1,1 @@\n-one\n+ONE\n";
    let mut child = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("-p")
        .stdin(Stdio::piped())
        .stdout(slave)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let mut stdin = child.stdin.take().unwrap();
    Write::write_all(&mut stdin, diff.as_bytes()).unwrap();
    drop(stdin);

    let reader = std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = Vec::new();
        let mut chunk = [0u8; 256];
        loop {
            match master.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
                Err(_) => break,
            }
        }
        buf
    });

    let out = child.wait_with_output().unwrap();
    let pty_bytes = reader.join().unwrap();
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&pty_bytes);
    assert!(
        !stdout.contains("?1049"),
        "must not enter TUI when -p is specified"
    );
    assert!(stdout.contains("a.txt"));
}

#[cfg(unix)]
#[test]
fn piped_diff_into_diffuse_with_pty_stdout_enters_tui_and_quits() {
    use std::{io::Read, os::unix::process::CommandExt};

    let winsize = libc::winsize {
        ws_row: 24,
        ws_col: 80,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let (mut master, slave) = open_cloexec_pty(Some(winsize));

    let diff =
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,1 +1,1 @@\n-one\n+ONE\n";
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_diffuse"));
    cmd.arg("--theme")
        .arg("dark")
        .stdin(Stdio::piped())
        .stdout(slave)
        .stderr(Stdio::piped());

    unsafe {
        cmd.pre_exec(move || {
            libc::setsid();
            libc::ioctl(1, libc::TIOCSCTTY as _, 0);
            Ok(())
        });
    }

    let mut child = cmd.spawn().unwrap();
    drop(cmd);

    let mut stdin = child.stdin.take().unwrap();
    Write::write_all(&mut stdin, diff.as_bytes()).unwrap();
    drop(stdin);

    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 1024];
        let mut answered_query = false;
        let mut sent_q = false;

        loop {
            match master.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    if !answered_query && buf.windows(3).any(|w| w == b"[6n" || w == b"[?u") {
                        let _ = master.write_all(b"\x1b[1;1R");
                        let _ = master.flush();
                        answered_query = true;
                    }
                    if !sent_q && buf.windows(5).any(|w| w == b"?1049") {
                        let _ = master.write_all(b"q");
                        let _ = master.flush();
                        sent_q = true;
                    }
                }
                Err(_) => break,
            }
        }
        buf
    });

    let out = child.wait_with_output().unwrap();
    let pty_bytes = reader.join().unwrap_or_default();
    let stdout = String::from_utf8_lossy(&pty_bytes);

    assert_eq!(
        out.status.code(),
        Some(0),
        "TUI must exit cleanly with 0 on 'q', stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout.contains("?1049"),
        "must enter alternate screen TUI when stdin is piped and stdout is a PTY, got: {stdout}"
    );
    assert!(
        stdout.contains("<stdin>"),
        "must display '<stdin>' as header title, got: {stdout}"
    );
    assert!(
        !stdout.contains("\u{2387}"),
        "must not display branch glyph when diff is piped, got: {stdout}"
    );
    assert!(
        !stdout.contains("diffuse"),
        "must not display git repo name when diff is piped, got: {stdout}"
    );
}

/// Scale a wall-clock latency budget for emulated runners (such as QEMU
/// user-mode or Wine via `DIFFUSE_TEST_TIMEOUT_SCALE`) or shared CI runners
/// (`CI` env var defaults to `3x`). Local runs and `scripts/check.sh` keep the
/// exact `1x` baseline reference scale.
fn scaled_latency_budget(base: Duration) -> Duration {
    let scale = std::env::var("DIFFUSE_TEST_TIMEOUT_SCALE")
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|&n| n >= 1)
        .unwrap_or_else(|| {
            if std::env::var_os("CI").is_some() {
                3
            } else {
                1
            }
        });
    base.saturating_mul(scale)
}

/// Add-row tint of the bundled light theme, as the pager paints it.
const LIGHT_ADD_TINT: &[u8] = b"48;2;230;246;236";

/// Add-row tint of the bundled dark theme, as the pager paints it.
const DARK_ADD_TINT: &[u8] = b"48;2;28;50;30";

#[cfg(unix)]
mod pty_tests {
    use super::*;

    /// Budget for the TUI to take over the terminal, measured from spawn.
    /// Generous enough to absorb dev-binary startup under parallel test load
    /// while remaining strictly below the 500 ms SGR-Pixels probe timeout so
    /// any blocking capability probe still fails immediately.
    const TAKEOVER_BUDGET: Duration = Duration::from_millis(350);

    /// Budget for the first diff frame to render, measured from spawn.
    const FIRST_FRAME_BUDGET: Duration = Duration::from_millis(1000);

    /// What a light terminal replies to the OSC 11 background query.
    const OSC11_LIGHT_REPLY: &[u8] = b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\";

    /// The light palette's base background.
    const LIGHT_PALETTE_BG: &[u8] = b"48;2;250;250;250";

    /// The dark palette's base background.
    const DARK_PALETTE_BG: &[u8] = b"48;5;233";

    /// A running interactive review attached to a pty, with the terminal on
    /// both stdin and stdout: the only configuration that reaches the TUI.
    struct PtyReview {
        child: std::process::Child,
        master: Option<File>,
        _repo: tempfile::TempDir,
    }

    impl PtyReview {
        fn master_mut(&mut self) -> &mut File {
            self.master
                .as_mut()
                .expect("pty master remains open until Drop")
        }
    }

    impl Drop for PtyReview {
        fn drop(&mut self) {
            // Close the PTY master BEFORE waiting on the child: on macOS (XNU),
            // an exiting child with unread PTY output blocks in `ttywait` until
            // the master end is drained or closed, deadlocking `child.wait()`.
            drop(self.master.take());
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    /// Spawn the interactive review on an 80×24 pty, optionally pinning the
    /// theme. The pty answers no query, so any startup path that waits for a
    /// terminal reply shows up as a stall.
    fn spawn_review_on_pty(theme: Option<&str>) -> PtyReview {
        spawn_on_pty(&[], theme)
    }

    /// Spawn the one-shot pager on an 80×24 pty, optionally pinning the theme.
    fn spawn_pager_on_pty(theme: Option<&str>) -> PtyReview {
        spawn_on_pty(&["-p"], theme)
    }

    /// Spawn `diffuse` with the terminal on both stdin and stdout, the only
    /// configuration in which background detection can reach the terminal.
    fn spawn_on_pty(extra_args: &[&str], theme: Option<&str>) -> PtyReview {
        use std::os::{fd::AsRawFd, unix::process::CommandExt};

        let winsize = libc::winsize {
            ws_row: 24,
            ws_col: 80,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let (master, slave) = open_cloexec_pty(Some(winsize));
        let raw = master.as_raw_fd();

        let repo = setup_repo();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_diffuse"));
        cmd.args(extra_args);
        if let Some(theme) = theme {
            cmd.arg("--theme").arg(theme);
        }
        cmd.current_dir(repo.path())
            .stdin(slave.try_clone().unwrap())
            .stdout(slave)
            .stderr(Stdio::piped())
            // Detection must rest on the terminal's answer, never on the ambient
            // environment of the machine running the tests.
            .env("TERM", "xterm")
            .env_remove("DIFFUSE_THEME")
            .env_remove("COLORFGBG")
            .env_remove("TERM_BACKGROUND");

        unsafe {
            cmd.pre_exec(move || {
                libc::setsid();
                libc::ioctl(1, libc::TIOCSCTTY as _, 0);
                Ok(())
            });
        }

        let _spawn_guard = PTY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let child = cmd.spawn().unwrap();
        drop(_spawn_guard);
        drop(cmd);

        // Non-blocking reads keep the waits honest: a child that writes nothing
        // at all cannot hold the reader past its budget.
        let flags = unsafe { libc::fcntl(raw, libc::F_GETFL) };
        assert!(flags >= 0, "fcntl(F_GETFL) failed on the pty master");
        let set = unsafe { libc::fcntl(raw, libc::F_SETFL, flags | libc::O_NONBLOCK) };
        assert_eq!(set, 0, "fcntl(F_SETFL) failed on the pty master");

        PtyReview {
            child,
            master: Some(master),
            _repo: repo,
        }
    }

    /// Wait until `needle` appears in the terminal output. Returns how long it
    /// took, or everything the terminal received when it never appeared.
    fn wait_for_output(
        pty: &mut PtyReview,
        needle: &[u8],
        budget: Duration,
    ) -> Result<Duration, Vec<u8>> {
        use io::Read;

        let started = Instant::now();
        let mut seen = Vec::new();
        let mut chunk = [0u8; 4096];
        while started.elapsed() < budget {
            match pty.master_mut().read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => seen.extend_from_slice(&chunk[..n]),
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
                Err(_) => break,
            }
            if seen.windows(needle.len()).any(|window| window == needle) {
                return Ok(started.elapsed());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Err(seen)
    }

    /// Wait until `needle` appears, answering the OSC 11 background query the
    /// way a light terminal would. Returns how long it took, or everything the
    /// terminal received when it never appeared.
    fn wait_for_output_as_light_terminal(
        pty: &mut PtyReview,
        needle: &[u8],
        budget: Duration,
    ) -> Result<Duration, Vec<u8>> {
        use io::{Read, Write};

        let started = Instant::now();
        let mut seen = Vec::new();
        let mut answered = false;
        let mut chunk = [0u8; 4096];
        while started.elapsed() < budget {
            match pty.master_mut().read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    seen.extend_from_slice(&chunk[..n]);
                    if !answered && seen.windows(6).any(|window| window == b"\x1b]11;?") {
                        answered = true;
                        pty.master_mut()
                            .write_all(OSC11_LIGHT_REPLY)
                            .expect("failed to answer the OSC 11 query");
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
                Err(_) => break,
            }
            if seen.windows(needle.len()).any(|window| window == needle) {
                return Ok(started.elapsed());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Err(seen)
    }

    /// Wait until `needle` appears, answering the OSC 11 query as a light
    /// terminal after `delay`. Terminal emulators are not instant, and a reply
    /// the pager stops waiting for is echoed by the shell as typed text.
    fn wait_for_output_as_slow_light_terminal(
        pty: &mut PtyReview,
        needle: &[u8],
        budget: Duration,
        delay: Duration,
    ) -> Result<Duration, Vec<u8>> {
        use io::{Read, Write};

        let started = Instant::now();
        let mut seen = Vec::new();
        let mut answered = false;
        let mut chunk = [0u8; 4096];
        while started.elapsed() < budget {
            match pty.master_mut().read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    seen.extend_from_slice(&chunk[..n]);
                    if !answered && seen.windows(6).any(|window| window == b"\x1b]11;?") {
                        answered = true;
                        std::thread::sleep(delay);
                        // The child may already have exited; the write only
                        // fails when it has, which is exactly the failure under
                        // test.
                        let _ = pty.master_mut().write_all(OSC11_LIGHT_REPLY);
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
                Err(_) => break,
            }
            if seen.windows(needle.len()).any(|window| window == needle) {
                return Ok(started.elapsed());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Err(seen)
    }

    /// The TUI must take over the terminal promptly. Startup may not block on a
    /// terminal capability probe: a terminal that never answers one still has
    /// to see the interface immediately.
    #[test]
    fn tui_takes_over_the_terminal_promptly() {
        let mut pty = spawn_review_on_pty(Some("dark"));
        let budget = scaled_latency_budget(TAKEOVER_BUDGET);
        let elapsed =
            wait_for_output(&mut pty, b"?1049", Duration::from_secs(5)).unwrap_or_else(|seen| {
                panic!("TUI never entered the alternate screen, pty saw: {seen:?}")
            });

        assert!(
            elapsed < budget,
            "TUI took {elapsed:?} to take over the terminal, budget is {budget:?}"
        );
    }

    /// A terminal that answers no query must still get the interface. No
    /// startup path may wait for a reply, least of all one whose absence is
    /// fatal.
    #[test]
    fn tui_renders_when_the_terminal_answers_no_query() {
        let mut pty = spawn_review_on_pty(Some("dark"));
        let budget = scaled_latency_budget(FIRST_FRAME_BUDGET);
        let rendered = wait_for_output(&mut pty, b"a.txt", budget).unwrap_or_else(|seen| {
            panic!(
                "the review never rendered on a terminal that answers no query, pty saw: {seen:?}"
            )
        });

        assert!(
            rendered < budget,
            "the first frame took {rendered:?}, budget is {budget:?}"
        );
        assert_eq!(
            pty.child.try_wait().unwrap(),
            None,
            "the review exited after rendering its first frame"
        );
    }

    /// The theme must follow the background the terminal reports: an `auto` run
    /// in a light terminal renders the light palette, never the dark fallback.
    #[test]
    fn tui_uses_the_background_the_terminal_reports() {
        let mut pty = spawn_review_on_pty(None);
        let budget = scaled_latency_budget(FIRST_FRAME_BUDGET);
        let _ = wait_for_output_as_light_terminal(&mut pty, LIGHT_PALETTE_BG, budget)
            .unwrap_or_else(|seen| {
                let painted = if seen
                    .windows(DARK_PALETTE_BG.len())
                    .any(|w| w == DARK_PALETTE_BG)
                {
                    "painted the dark palette"
                } else {
                    "painted neither palette"
                };
                panic!(
                    "the terminal reported a light background but the review {painted}, pty saw: {seen:?}"
                )
            });
    }

    /// The pager must follow the background the terminal reports: `diffuse -p`
    /// in a light terminal renders the light palette, never the dark fallback.
    #[test]
    fn pager_uses_the_background_the_terminal_reports() {
        let mut pty = spawn_pager_on_pty(None);
        let _ = wait_for_output_as_light_terminal(
        &mut pty,
        LIGHT_ADD_TINT,
        Duration::from_secs(5),
    )
    .unwrap_or_else(|seen| {
        let painted = if seen
            .windows(DARK_ADD_TINT.len())
            .any(|window| window == DARK_ADD_TINT)
        {
            "painted the dark palette"
        } else {
            "painted neither palette"
        };
        panic!(
            "the terminal reported a light background but the pager {painted}, pty saw: {seen:?}"
        )
    });
    }

    /// A terminal that answers the background query with a little latency still
    /// decides the pager's theme: the reply may not be treated as absent,
    /// because the shell then reads it as typed text.
    #[test]
    fn pager_waits_for_a_slow_terminal_answer() {
        let mut pty = spawn_pager_on_pty(None);
        let _ = wait_for_output_as_slow_light_terminal(
            &mut pty,
            LIGHT_ADD_TINT,
            Duration::from_secs(5),
            Duration::from_millis(80),
        )
        .unwrap_or_else(|seen| {
            panic!(
                "a delayed light answer must still select the light palette, pty saw: {:?}",
                String::from_utf8_lossy(&seen)
            )
        });
    }

    /// A high-latency terminal (e.g. Tailscale + SSH + Zellij, RTT > 250 ms)
    /// answering OSC 11 after the initial startup wait must never echo
    /// `11;rgb:...` onto the terminal and must still switch the `termina` TUI
    /// live from its dark fallback to the reported light palette once the
    /// reply arrives.
    #[test]
    fn tui_late_osc11_reply_never_echoes_and_updates_theme_on_termina() {
        use io::{Read, Write};

        let mut pty = spawn_review_on_pty(None);
        let started = Instant::now();
        let mut seen = Vec::new();
        let mut query_seen = false;
        let mut answered_at: Option<Instant> = None;
        let mut alt_screen_seen_at: Option<Instant> = None;
        let mut dark_frame_seen_at: Option<Instant> = None;
        let mut chunk = [0u8; 4096];
        let budget = Duration::from_secs(2);

        while started.elapsed() < budget {
            match pty.master_mut().read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    seen.extend_from_slice(&chunk[..n]);
                    if alt_screen_seen_at.is_none() && seen.windows(5).any(|w| w == b"?1049") {
                        alt_screen_seen_at = Some(Instant::now());
                    }
                    if !query_seen && seen.windows(6).any(|w| w == b"\x1b]11;?") {
                        query_seen = true;
                    }
                    if dark_frame_seen_at.is_none()
                        && seen
                            .windows(DARK_PALETTE_BG.len())
                            .any(|w| w == DARK_PALETTE_BG)
                    {
                        dark_frame_seen_at = Some(Instant::now());
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
                Err(_) => break,
            }
            if answered_at.is_none() && query_seen && dark_frame_seen_at.is_some() {
                answered_at = Some(Instant::now());
                pty.master_mut()
                    .write_all(OSC11_LIGHT_REPLY)
                    .expect("failed to answer late OSC 11 query");
            }
            if answered_at.is_some()
                && seen
                    .windows(LIGHT_PALETTE_BG.len())
                    .any(|w| w == LIGHT_PALETTE_BG)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }

        assert!(
            query_seen,
            "TUI must emit the OSC 11 query before a late reply is sent, pty saw: {:?}",
            String::from_utf8_lossy(&seen)
        );
        // `alt_screen_seen_at`, `dark_frame_seen_at`, and `answered_at` can be
        // sampled in the same loop iteration (and thus the same 24 MHz
        // `mach_absolute_time` tick on Apple Silicon), whereas any post-reply
        // output arrives in a later iteration after `sleep(1ms)`, so `<=`
        // handles clock granularity while still catching ordering regressions.
        assert!(
            alt_screen_seen_at
                .zip(answered_at)
                .is_some_and(|(alt, ans)| alt <= ans),
            "TUI must enter alternate screen before the late OSC 11 reply is sent, alt_screen={:?}, answered={:?}",
            alt_screen_seen_at.map(|t| t.duration_since(started)),
            answered_at.map(|t| t.duration_since(started)),
        );
        assert!(
            dark_frame_seen_at
                .zip(answered_at)
                .is_some_and(|(dark, ans)| dark <= ans),
            "TUI must render its dark fallback before the late OSC 11 reply is sent, dark={:?}, answered={:?}",
            dark_frame_seen_at.map(|t| t.duration_since(started)),
            answered_at.map(|t| t.duration_since(started)),
        );
        assert!(
            !seen.windows(7).any(|w| w == b"11;rgb:"),
            "late OSC 11 reply must never be echoed onto the terminal, pty saw: {:?}",
            String::from_utf8_lossy(&seen)
        );
        assert!(
            seen.windows(LIGHT_PALETTE_BG.len())
                .any(|w| w == LIGHT_PALETTE_BG),
            "termina TUI must adopt the light palette when a late OSC 11 reply arrives, pty saw: {:?}",
            String::from_utf8_lossy(&seen)
        );
    }

    /// Piped diff into `diffuse` (TUI mode) still renders to the controlling
    /// terminal, so OSC 11 must still run via `/dev/tty` and adopt the light
    /// palette without consuming or colliding with piped stdin.
    #[test]
    fn piped_stdin_tui_probes_osc11_and_adopts_light_theme() {
        use std::{
            io::{Read, Write},
            os::unix::{io::AsRawFd, process::CommandExt},
        };

        const SAMPLE_DIFF: &str = "\
diff --git a/sample.txt b/sample.txt
--- a/sample.txt
+++ b/sample.txt
@@ -1,1 +1,2 @@
 alpha
+beta
";

        let winsize = libc::winsize {
            ws_row: 24,
            ws_col: 80,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let (mut master, slave) = open_cloexec_pty(Some(winsize));
        unsafe {
            let flags = libc::fcntl(master.as_raw_fd(), libc::F_GETFL);
            libc::fcntl(master.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK);
        }

        let mut cmd = Command::new(env!("CARGO_BIN_EXE_diffuse"));
        cmd.stdin(Stdio::piped())
            .stdout(slave)
            .stderr(Stdio::piped())
            .env("TERM", "xterm")
            .env_remove("DIFFUSE_THEME")
            .env_remove("COLORFGBG")
            .env_remove("TERM_BACKGROUND");
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                libc::ioctl(libc::STDOUT_FILENO, libc::TIOCSCTTY as _, 0);
                Ok(())
            });
        }

        let mut child = cmd.spawn().expect("spawn piped TUI diffuse");
        drop(cmd);
        if let Some(mut child_stdin) = child.stdin.take() {
            child_stdin
                .write_all(SAMPLE_DIFF.as_bytes())
                .expect("write sample diff");
        }

        let started = Instant::now();
        let budget = Duration::from_secs(3);
        let mut seen = Vec::new();
        let mut query_seen = false;
        let mut replied = false;
        let mut light_seen = false;
        let mut chunk = [0u8; 4096];

        while started.elapsed() < budget {
            match master.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    seen.extend_from_slice(&chunk[..n]);
                    if !query_seen && seen.windows(6).any(|w| w == b"\x1b]11;?") {
                        query_seen = true;
                    }
                    if seen
                        .windows(LIGHT_PALETTE_BG.len())
                        .any(|w| w == LIGHT_PALETTE_BG)
                    {
                        light_seen = true;
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
                Err(_) => break,
            }
            if query_seen && !replied {
                replied = true;
                let _ = master.write_all(OSC11_LIGHT_REPLY);
            }
            if light_seen {
                let _ = master.write_all(b"q");
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }

        if !light_seen {
            let _ = master.write_all(b"q");
            let _ = child.kill();
        }
        let _ = child.wait();
        assert!(
            query_seen,
            "piped stdin TUI must emit the OSC 11 query, pty saw: {:?}",
            String::from_utf8_lossy(&seen)
        );
        assert!(
            !seen.windows(7).any(|w| w == b"11;rgb:"),
            "OSC 11 reply must never be echoed onto the terminal, pty saw: {:?}",
            String::from_utf8_lossy(&seen)
        );
        assert!(
            light_seen,
            "piped stdin TUI must adopt the light palette, pty saw: {:?}",
            String::from_utf8_lossy(&seen)
        );
    }

    /// A light terminal answering OSC 11 within the 250 ms startup wait (e.g.
    /// SSH / Electron ~25–150 ms RTT) must render its very first frame in the
    /// light palette with zero inverted dark-mode flash.
    #[test]
    fn tui_delayed_light_osc11_within_startup_budget_never_flashes_dark() {
        use io::{Read, Write};

        let mut pty = spawn_review_on_pty(None);
        let started = Instant::now();
        let mut seen = Vec::new();
        let mut query_seen_at: Option<Instant> = None;
        let mut answered = false;
        let mut chunk = [0u8; 4096];
        let delay = Duration::from_millis(100);
        let budget = Duration::from_secs(2);

        while started.elapsed() < budget {
            match pty.master_mut().read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    seen.extend_from_slice(&chunk[..n]);
                    if query_seen_at.is_none() && seen.windows(6).any(|w| w == b"\x1b]11;?") {
                        query_seen_at = Some(Instant::now());
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
                Err(_) => break,
            }
            if !answered
                && let Some(t) = query_seen_at
                && t.elapsed() >= delay
            {
                answered = true;
                pty.master_mut()
                    .write_all(OSC11_LIGHT_REPLY)
                    .expect("failed to answer delayed OSC 11 query");
            }
            if answered
                && seen
                    .windows(LIGHT_PALETTE_BG.len())
                    .any(|w| w == LIGHT_PALETTE_BG)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }

        assert!(
            !seen.windows(7).any(|w| w == b"11;rgb:"),
            "delayed OSC 11 reply must never be echoed onto the terminal, pty saw: {:?}",
            String::from_utf8_lossy(&seen)
        );
        assert!(
            !seen
                .windows(DARK_PALETTE_BG.len())
                .any(|w| w == DARK_PALETTE_BG),
            "TUI must not flash an inverted dark frame when light OSC 11 arrives within startup budget, pty saw: {:?}",
            String::from_utf8_lossy(&seen)
        );
        assert!(
            seen.windows(LIGHT_PALETTE_BG.len())
                .any(|w| w == LIGHT_PALETTE_BG),
            "TUI must render in the light palette when OSC 11 arrives within startup budget, pty saw: {:?}",
            String::from_utf8_lossy(&seen)
        );
    }

    /// A delayed SGR-Pixels (`DECRQM ?1016`) + XTWINOPS (`14t`/`16t`) + `DA1`
    /// reply arriving after alternate-screen takeover must still enable
    /// `?1016h` asynchronously without blocking startup.
    #[test]
    fn tui_late_sgr_pixels_reply_enables_1016_without_blocking_takeover() {
        use io::{Read, Write};

        const SGR_PIXELS_QUERY: &[u8] = b"\x1b[?1016$p";
        const SGR_PIXELS_ENABLE: &[u8] = b"\x1b[?1016h";
        const SGR_PIXELS_REPLY: &[u8] = b"\x1b[?1016;2$y\x1b[4;646;1767t\x1b[6;21;8t\x1b[?1;2c";

        let mut pty = spawn_review_on_pty(Some("dark"));
        let started = Instant::now();
        let mut seen = Vec::new();
        let mut alt_screen_seen_at: Option<Instant> = None;
        let mut query_seen_at: Option<Instant> = None;
        let mut answered_at: Option<Instant> = None;
        let mut chunk = [0u8; 4096];
        let delay = Duration::from_millis(75);
        let budget = Duration::from_secs(2);

        while started.elapsed() < budget {
            match pty.master_mut().read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    seen.extend_from_slice(&chunk[..n]);
                    if alt_screen_seen_at.is_none() && seen.windows(5).any(|w| w == b"?1049") {
                        alt_screen_seen_at = Some(Instant::now());
                    }
                    if query_seen_at.is_none()
                        && seen
                            .windows(SGR_PIXELS_QUERY.len())
                            .any(|w| w == SGR_PIXELS_QUERY)
                    {
                        query_seen_at = Some(Instant::now());
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
                Err(_) => break,
            }
            if answered_at.is_none()
                && let Some(t) = query_seen_at
                && t.elapsed() >= delay
            {
                answered_at = Some(Instant::now());
                pty.master_mut()
                    .write_all(SGR_PIXELS_REPLY)
                    .expect("failed to answer delayed SGR-Pixels probe");
            }
            if answered_at.is_some()
                && seen
                    .windows(SGR_PIXELS_ENABLE.len())
                    .any(|w| w == SGR_PIXELS_ENABLE)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }

        assert!(
            alt_screen_seen_at
                .zip(answered_at)
                .is_some_and(|(alt, ans)| alt < ans),
            "TUI must enter alternate screen before the delayed 75ms SGR-Pixels reply is sent, alt_screen={:?}, answered={:?}",
            alt_screen_seen_at.map(|t| t.duration_since(started)),
            answered_at.map(|t| t.duration_since(started)),
        );
        assert!(
            seen.windows(SGR_PIXELS_ENABLE.len())
                .any(|w| w == SGR_PIXELS_ENABLE),
            "TUI must enable ?1016h after receiving a delayed SGR-Pixels reply, pty saw: {:?}",
            String::from_utf8_lossy(&seen)
        );
    }

    /// Sending `OSC 11` before `DA1` guarantees FIFO terminals answer OSC 11
    /// before finalizing `PendingSgrProbe`; even if a terminal emits `DA1`
    /// followed by a split OSC 11 reply across two chunks, the TUI must keep
    /// buffering until OSC 11 completes, switch to light mode, never echo the
    /// reply, and enable `?1016h`.
    #[test]
    fn tui_split_da1_and_osc11_reply_adopts_light_theme_and_enables_1016() {
        use io::{Read, Write};

        const OSC11_QUERY_BYTES: &[u8] = b"\x1b]11;?";
        const DA1_QUERY_BYTES: &[u8] = b"\x1b[c";
        const SGR_PIXELS_ENABLE: &[u8] = b"\x1b[?1016h";
        const CHUNK_1: &[u8] =
            b"\x1b[?1016;2$y\x1b[4;646;1767t\x1b[6;21;8t\x1b[?1;2c\x1b]11;rgb:ffff/";
        const CHUNK_2: &[u8] = b"ffff/ffff\x1b\\";

        let mut pty = spawn_review_on_pty(None);
        let started = Instant::now();
        let mut seen = Vec::new();
        let mut queries_seen_at: Option<Instant> = None;
        let mut sent_chunk1_at: Option<Instant> = None;
        let mut sent_chunk2 = false;
        let mut chunk = [0u8; 4096];
        let budget = Duration::from_secs(2);

        while started.elapsed() < budget {
            match pty.master_mut().read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    seen.extend_from_slice(&chunk[..n]);
                    if queries_seen_at.is_none()
                        && seen
                            .windows(OSC11_QUERY_BYTES.len())
                            .any(|w| w == OSC11_QUERY_BYTES)
                        && seen
                            .windows(DA1_QUERY_BYTES.len())
                            .any(|w| w == DA1_QUERY_BYTES)
                    {
                        queries_seen_at = Some(Instant::now());
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
                Err(_) => break,
            }
            if sent_chunk1_at.is_none()
                && let Some(t) = queries_seen_at
                && t.elapsed() >= Duration::from_millis(40)
            {
                sent_chunk1_at = Some(Instant::now());
                pty.master_mut()
                    .write_all(CHUNK_1)
                    .expect("failed to write DA1 + partial OSC 11 chunk");
            }
            if !sent_chunk2
                && let Some(t) = sent_chunk1_at
                && t.elapsed() >= Duration::from_millis(25)
            {
                sent_chunk2 = true;
                pty.master_mut()
                    .write_all(CHUNK_2)
                    .expect("failed to write OSC 11 completion chunk");
            }
            if sent_chunk2
                && seen
                    .windows(SGR_PIXELS_ENABLE.len())
                    .any(|w| w == SGR_PIXELS_ENABLE)
                && seen
                    .windows(LIGHT_PALETTE_BG.len())
                    .any(|w| w == LIGHT_PALETTE_BG)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }

        let osc_pos = seen
            .windows(OSC11_QUERY_BYTES.len())
            .position(|w| w == OSC11_QUERY_BYTES);
        let da1_pos = seen
            .windows(DA1_QUERY_BYTES.len())
            .position(|w| w == DA1_QUERY_BYTES);
        assert!(
            osc_pos.zip(da1_pos).is_some_and(|(o, d)| o < d),
            "OSC 11 query must be emitted before DA1 sentinel, osc_pos={osc_pos:?}, da1_pos={da1_pos:?}, pty saw: {:?}",
            String::from_utf8_lossy(&seen)
        );
        assert!(
            !seen.windows(7).any(|w| w == b"11;rgb:"),
            "split OSC 11 reply must never be echoed onto the terminal, pty saw: {:?}",
            String::from_utf8_lossy(&seen)
        );
        assert!(
            seen.windows(SGR_PIXELS_ENABLE.len())
                .any(|w| w == SGR_PIXELS_ENABLE),
            "TUI must enable ?1016h after split DA1 + OSC 11 reply, pty saw: {:?}",
            String::from_utf8_lossy(&seen)
        );
        assert!(
            !seen
                .windows(DARK_PALETTE_BG.len())
                .any(|w| w == DARK_PALETTE_BG),
            "TUI must not flash an inverted dark frame when split DA1 + OSC 11 arrives within startup budget, pty saw: {:?}",
            String::from_utf8_lossy(&seen)
        );
        assert!(
            seen.windows(LIGHT_PALETTE_BG.len())
                .any(|w| w == LIGHT_PALETTE_BG),
            "TUI must adopt the light palette when OSC 11 is split across the DA1 chunk boundary, pty saw: {:?}",
            String::from_utf8_lossy(&seen)
        );
    }
}

#[cfg(unix)]
#[test]
fn piped_large_multi_file_diff_into_diffuse_with_pty_stdout_never_panics() {
    use std::{io::Read, os::unix::process::CommandExt};

    let winsize = libc::winsize {
        ws_row: 24,
        ws_col: 80,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let (mut master, slave) = open_cloexec_pty(Some(winsize));

    let mut diff = String::new();
    for fi in 0..10 {
        diff.push_str(&format!(
            "diff --git a/file_{fi}.rs b/file_{fi}.rs\n--- a/file_{fi}.rs\n+++ b/file_{fi}.rs\n@@ -1,101 +1,101 @@\n"
        ));
        for li in 0..50 {
            diff.push_str(&format!(" ctx line {li} in file {fi}\n"));
        }
        diff.push_str(&format!("-old line in file {fi}\n+new line in file {fi}\n"));
        for li in 50..100 {
            diff.push_str(&format!(" ctx line {li} in file {fi}\n"));
        }
    }

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_diffuse"));
    cmd.arg("--theme")
        .arg("dark")
        .stdin(Stdio::piped())
        .stdout(slave)
        .stderr(Stdio::piped());

    unsafe {
        cmd.pre_exec(move || {
            libc::setsid();
            libc::ioctl(1, libc::TIOCSCTTY as _, 0);
            Ok(())
        });
    }

    let mut child = cmd.spawn().unwrap();
    drop(cmd);

    let mut stdin = child.stdin.take().unwrap();
    Write::write_all(&mut stdin, diff.as_bytes()).unwrap();
    drop(stdin);

    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 1024];
        let mut answered_query = false;
        let mut sent_q = false;

        loop {
            match master.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    if !answered_query && buf.windows(3).any(|w| w == b"[6n" || w == b"[?u") {
                        let _ = master.write_all(b"\x1b[1;1R");
                        let _ = master.flush();
                        answered_query = true;
                    }
                    if !sent_q && buf.windows(5).any(|w| w == b"?1049") {
                        let _ = master.write_all(b"q");
                        let _ = master.flush();
                        sent_q = true;
                    }
                }
                Err(_) => break,
            }
        }
        buf
    });

    let out = child.wait_with_output().unwrap();
    let _ = reader.join();

    assert_eq!(
        out.status.code(),
        Some(0),
        "large piped diff must exit cleanly with 0 on 'q', stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn piped_diff_in_git_repo_does_not_synthesize_lines_from_matching_local_git_repo() {
    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path();
    let repo = diffuse_git::testing::init_repo(repo_dir).unwrap();

    // Commit file.rs with local content containing local lines
    let local_content = "local_line_1\nlocal_line_2\nlocal_line_3\nlocal_line_4\nlocal_line_5\n";
    diffuse_git::testing::commit_files(&repo, "initial", &[("file.rs", local_content)]).unwrap();

    // The piped diff has a change for file.rs with entirely different external
    // lines
    let diff = "diff --git a/file.rs b/file.rs\n--- a/file.rs\n+++ b/file.rs\n@@ -1,3 +1,3 @@\n external_ctx\n-external_old\n+external_new\n external_ctx2\n";

    // Run diffuse with json output to check wire representation
    let output = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(repo_dir)
        .arg("--json")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            child
                .stdin
                .take()
                .unwrap()
                .write_all(diff.as_bytes())
                .unwrap();
            child.wait_with_output()
        })
        .unwrap();

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !stdout.contains("local_line"),
        "must not synthesize or read lines from matching local git repo, got: {stdout}"
    );
    assert!(stdout.contains("external_ctx"));

    let wire: diffuse_core::wire::PipelineOutput = serde_json::from_str(&stdout).unwrap();
    assert_eq!(wire.files.len(), 1);
    let f = &wire.files[0];
    assert_eq!(f.path, Path::new("file.rs"));
    assert_eq!(f.counts.mods, 1);
    assert_eq!(f.counts.adds, 0);
    assert_eq!(f.counts.dels, 0);
}

#[test]
fn test_cli_side_by_side_and_unified_args() {
    let output = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(output.status.success());
    let help = String::from_utf8_lossy(&output.stdout);
    assert!(help.contains("--side-by-side"));
    assert!(help.contains("--split"));
    assert!(help.contains("--unified"));
    assert!(help.contains("--left"));
    assert!(help.contains("--right"));
}

#[test]
fn test_cli_pager_left_and_right_projection() {
    let diff_input = "\
diff --git a/added.rs b/added.rs
new file mode 100644
--- /dev/null
+++ b/added.rs
@@ -0,0 +1 @@
+pub fn added_only() {}
diff --git a/deleted.rs b/deleted.rs
deleted file mode 100644
--- a/deleted.rs
+++ /dev/null
@@ -1 +0,0 @@
-pub fn deleted_only() {}
diff --git a/mod.rs b/mod.rs
--- a/mod.rs
+++ b/mod.rs
@@ -10,3 +40,3 @@
 fn keep() {}
-let x = old_value;
+let x = new_value;
 }
";

    let run = |extra_args: &[&str]| -> String {
        let mut child = Command::new(env!("CARGO_BIN_EXE_diffuse"))
            .args(extra_args)
            .arg("--no-color")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(diff_input.as_bytes())
            .unwrap();
        drop(child.stdin.take());
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "diffuse {extra_args:?} failed, stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        diffuse_render::ansi::strip_ansi(&String::from_utf8_lossy(&out.stdout))
    };

    // --left implies pager mode, overrides --side-by-side, drops added-only
    // files/runs, and prints old-side line numbers (including on Mod rows).
    let left = run(&["--left", "--side-by-side"]);
    assert!(
        !left.contains("added.rs"),
        "added file must be dropped: {left}"
    );
    assert!(
        left.contains("deleted.rs"),
        "deleted file must survive: {left}"
    );
    assert!(left.contains("old_value"), "old run must survive: {left}");
    assert!(
        !left.contains("new_value"),
        "new run must be dropped: {left}"
    );
    assert!(
        !left.contains('│'),
        "projection must stay single-pane: {left}"
    );
    assert!(
        left.lines()
            .any(|l| l.contains("11") && l.contains("old_value")),
        "left projection must display old line 11 on Mod row: {left}"
    );

    // --right drops deleted-only files/runs and prints new-side line numbers.
    let right = run(&["--right"]);
    assert!(
        right.contains("added.rs"),
        "added file must survive: {right}"
    );
    assert!(
        !right.contains("deleted.rs"),
        "deleted file must be dropped: {right}"
    );
    assert!(right.contains("new_value"), "new run must survive: {right}");
    assert!(
        !right.contains("old_value"),
        "old run must be dropped: {right}"
    );
    assert!(
        right
            .lines()
            .any(|l| l.contains("41") && l.contains("new_value")),
        "right projection must display new line 41 on Mod row: {right}"
    );

    // Last flag wins when both --left and --right are passed.
    let last_wins = run(&["--left", "--right"]);
    assert_eq!(last_wins, right);
}

#[test]
fn test_cli_pager_side_by_side() {
    let diff_input = r#"diff --git a/hello.rs b/hello.rs
index 0000000..1111111 100644
--- a/hello.rs
+++ b/hello.rs
@@ -1 +1 @@
-println!("old");
+println!("new");
"#;

    let mut child = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("-p")
        .arg("--side-by-side")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(diff_input.as_bytes())
        .unwrap();
    drop(child.stdin.take());

    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "diffuse -p --side-by-side must succeed, stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains('│'),
        "must contain side-by-side vertical divider, got: {stdout}"
    );
    let plain = diffuse_render::ansi::strip_ansi(&stdout);
    assert!(plain.contains("println!(\"old\");"));
    assert!(plain.contains("println!(\"new\");"));
}

#[test]
fn git_review_json_with_rev_and_open_stdin_does_not_hang() {
    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path();
    let repo = init_repo(repo_dir).unwrap();
    commit_files(&repo, "initial", &[("file.rs", "line 1\n")]).unwrap();
    commit_files(&repo, "second", &[("file.rs", "line 1\nline 2\n")]).unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("--json")
        .arg("HEAD~1..HEAD")
        .current_dir(repo_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if start.elapsed() > Duration::from_millis(1500) {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(10));
    };

    assert!(
        status.is_some(),
        "diffuse --json HEAD~1..HEAD with open stdin pipe hung and had to be killed"
    );
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let wire: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("must emit valid JSON");
    assert_eq!(wire["files"].as_array().unwrap().len(), 1);
    assert_eq!(wire["files"][0]["path"], "file.rs");
}

#[test]
fn git_review_subcommand_json_with_rev_does_not_hang() {
    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path();
    let repo = init_repo(repo_dir).unwrap();
    commit_files(&repo, "initial", &[("file.rs", "line 1\n")]).unwrap();
    commit_files(&repo, "second", &[("file.rs", "line 1\nline 2\n")]).unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("review")
        .arg("--json")
        .arg("HEAD~1..HEAD")
        .current_dir(repo_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if start.elapsed() > Duration::from_millis(1500) {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(10));
    };

    assert!(
        status.is_some(),
        "diffuse review --json HEAD~1 with open stdin pipe hung and had to be killed"
    );
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let wire: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("must emit valid JSON");
    assert_eq!(wire["files"].as_array().unwrap().len(), 1);
    assert_eq!(wire["files"][0]["path"], "file.rs");
}

/// A hunk header claiming more lines than its body carries must be refused
/// on stderr with the input-error status — never rendered with wrong line
/// numbers, and never swallowed as an empty success.
#[test]
fn corrupt_hunk_counts_exit_2_with_informative_stderr() {
    let diff = "diff --git a/f.rs b/f.rs\nindex 111..222 100644\n--- a/f.rs\n+++ b/f.rs\n@@ -1,6 +1,6 @@ fn f()\n ctx\n-del\n+add\n";
    let mut child = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("--jsonl")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let mut stdin = child.stdin.take().unwrap();
    Write::write_all(&mut stdin, diff.as_bytes()).unwrap();
    drop(stdin);
    let out = child.wait_with_output().unwrap();

    assert_eq!(
        out.status.code(),
        Some(2),
        "corrupt hunk counts must exit 2 (stdout: {})",
        String::from_utf8_lossy(&out.stdout)
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("corrupt diff"),
        "stderr must report the corrupt diff, got: {err}"
    );
    assert!(
        err.contains("f.rs") && err.contains("claims 6 old / 6 new"),
        "stderr must name the file and both extents, got: {err}"
    );
}

/// `notes add --diff/--old-dir/--new-dir` outside a repository must anchor
/// the note against the given patch and snapshots — never against the
/// working tree. The cwd carries a decoy `foo.rs` the old code would read;
/// the snapshots carry the real review content.
#[test]
fn notes_add_honours_explicit_diff_and_snapshot_dirs_outside_repo() {
    let tmp = tempfile::tempdir().unwrap();
    // Decoy working-tree content: must never leak into the created notes.
    fs::write(tmp.path().join("foo.rs"), "decoy line\n".repeat(5)).unwrap();

    let old_dir = tmp.path().join("old");
    let new_dir = tmp.path().join("new");
    fs::create_dir_all(&old_dir).unwrap();
    fs::create_dir_all(&new_dir).unwrap();
    fs::write(
        old_dir.join("foo.rs"),
        "fn first() {}\nfn second() {}\nfn third() {}\nfn fourth() {}\n",
    )
    .unwrap();
    fs::write(
        new_dir.join("foo.rs"),
        "fn first() {}\nfn second() renamed() {}\nfn third() {}\n",
    )
    .unwrap();

    let patch = "diff --git a/foo.rs b/foo.rs\n--- a/foo.rs\n+++ b/foo.rs\n\
@@ -1,4 +1,3 @@\n fn first() {}\n-fn second() {}\n+fn second() renamed() {}\n fn third() {}\n-fn fourth() {}\n";
    let patch_path = tmp.path().join("change.patch");
    fs::write(&patch_path, patch).unwrap();
    let notes_path = tmp.path().join("notes.json");

    let run_add = |coords: &[&str], msg: &str| -> std::process::Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_diffuse"));
        cmd.current_dir(tmp.path())
            .arg("--notes-file")
            .arg(&notes_path)
            .arg("--repo-key")
            .arg("test-repo")
            .arg("--diff")
            .arg(&patch_path)
            .arg("--old-dir")
            .arg(&old_dir)
            .arg("--new-dir")
            .arg(&new_dir)
            .arg("notes")
            .arg("add")
            .arg("foo.rs");
        for coord in coords {
            cmd.arg(coord);
        }
        cmd.arg("-m").arg(msg).output().unwrap()
    };

    // New-side note on the renamed line.
    let out = run_add(&["--new", "2"], "Second function renamed");
    assert_eq!(
        out.status.code(),
        Some(0),
        "new-side add must exit 0, stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    // Old-side note on the deleted line: impossible without the old snapshot.
    let out_old = run_add(&["--old", "4"], "Deleted fourth function");
    assert_eq!(
        out_old.status.code(),
        Some(0),
        "old-side add must exit 0, stderr: {}",
        String::from_utf8_lossy(&out_old.stderr)
    );

    let db = diffuse::core::notes::NotesDB::load(
        &notes_path,
        diffuse::core::notes::NotesStorageFormat::RepoKey,
        Some("test-repo"),
    );
    let notes = db.query_for_file(None, "foo.rs");
    assert_eq!(notes.len(), 2);

    let renamed = notes
        .iter()
        .find(|n| n.text == "Second function renamed")
        .expect("new-side note present");
    assert_eq!(renamed.original_source_rows.len(), 1);
    assert_eq!(
        renamed.original_source_rows[0].text(),
        "fn second() renamed() {}",
        "new-side note must anchor to the new snapshot, not the cwd decoy"
    );
    assert_eq!(renamed.original_source_rows[0].new_line, Some(2));
    assert!(
        renamed.content_hash.is_some(),
        "anchored note must carry a content hash"
    );

    let deleted = notes
        .iter()
        .find(|n| n.text == "Deleted fourth function")
        .expect("old-side note present");
    assert_eq!(deleted.original_source_rows.len(), 1);
    assert_eq!(
        deleted.original_source_rows[0].text(),
        "fn fourth() {}",
        "old-side note must anchor to the old snapshot"
    );
    assert_eq!(deleted.original_source_rows[0].old_line, Some(4));
}

#[test]
fn test_unified_facade_submodules() {
    let diff =
        "diff --git a/foo.rs b/foo.rs\n--- a/foo.rs\n+++ b/foo.rs\n@@ -1 +1 @@\n-old\n+new\n";
    let out = diffuse::core::pipeline::run_pipeline(diff, None);
    assert_eq!(out.files.len(), 1);

    let theme = diffuse::render::default_theme();
    let rendered = diffuse::render::render_pipeline_output(&out, &theme, false);
    assert!(!rendered.is_empty());

    let prof = diffuse::syntax::registry::lang_profile("rs");
    assert!(prof.is_some());

    let lcs = diffuse::algo::MyersOnD;
    let indices = diffuse::algo::LcsEngine::lcs_indices(&lcs, &[1, 2], &[1, 2]);
    assert_eq!(indices, vec![(0, 0), (1, 1)]);
}

#[test]
fn test_prelude_reexports() {
    use diffuse::prelude::*;

    let diff =
        "diff --git a/foo.rs b/foo.rs\n--- a/foo.rs\n+++ b/foo.rs\n@@ -1 +1 @@\n-old\n+new\n";
    let out = run_pipeline(diff, None);
    assert_eq!(out.files.len(), 1);
    let theme = default_theme();
    let rendered = render_pipeline_output(&out, &theme, false);
    assert!(!rendered.is_empty());

    let md = render_markdown_output(&out, &MarkdownOptions::default());
    assert!(md.contains("### Diff Summary"));
    assert!(md.contains("```diff"));

    let raw = render_raw_pipeline_output(&out, &theme);
    assert!(!raw.is_empty());

    const { assert!(DEFAULT_CLUSTER_BUDGET > 0) };

    let stripped = strip_ansi("\x1b[31mhello\x1b[0m");
    assert_eq!(stripped, "hello");
    assert!(!SGR_RESET.is_empty());

    let _status = NoteStatus::Open;

    let prof: Option<&LangProfile> = lang_profile("rs");
    assert!(prof.is_some());

    let lcs = MyersOnD;
    assert_eq!(lcs.lcs_indices(&[1], &[1]), vec![(0, 0)]);
}

#[test]
fn test_render_with_expand_mods_options() {
    use diffuse::prelude::*;

    let diff = "diff --git a/foo.rs b/foo.rs\n--- a/foo.rs\n+++ b/foo.rs\n@@ -1 +1 @@\n-old_value\n+new_value\n";
    let out = run_pipeline(diff, None);
    let theme = default_theme();

    // Default / None / Some(false): collapsed mod line with ~
    let collapsed_none = render_pipeline_output_with_options(&out, &theme, false, 80, None, None);
    let collapsed_false =
        render_pipeline_output_with_options(&out, &theme, false, 80, Some(false), None);
    assert_eq!(collapsed_none, collapsed_false);
    let stripped_collapsed = strip_ansi(&collapsed_none);
    assert!(
        stripped_collapsed.contains("    1 ~"),
        "collapsed mode must render modification row glyph '~'"
    );
    assert!(!stripped_collapsed.contains("    1~-"));
    assert!(!stripped_collapsed.contains("    1~+"));

    // Some(true): expanded mod lines emit separate '~-' and '~+' rows (unboxed
    // when ungrouped)
    let expanded = render_pipeline_output_with_options(&out, &theme, false, 80, Some(true), None);
    let stripped_expanded = strip_ansi(&expanded);
    assert!(
        stripped_expanded.contains("    1~-") && stripped_expanded.contains("old_value"),
        "expanded mode must contain deletion line with old_value:\n{stripped_expanded}"
    );
    assert!(
        stripped_expanded.contains("    1~+") && stripped_expanded.contains("new_value"),
        "expanded mode must contain addition line with new_value:\n{stripped_expanded}"
    );
    assert!(
        !stripped_expanded.contains("    1 ~"),
        "expanded mode must not keep collapsed '~' row:\n{stripped_expanded}"
    );
}

// macOS APFS rejects invalid UTF-8 bytes in on-disk filenames (`EILSEQ`), so
// this filesystem-level non-UTF-8 test targets non-macOS Unix filesystems.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn test_cli_non_utf8_paths_direct_diff_pathspec_theme_and_notes() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    let tmp = tempfile::tempdir().unwrap();
    let old_dir = tmp.path().join(OsStr::from_bytes(b"old_\xfe"));
    let new_dir = tmp.path().join(OsStr::from_bytes(b"new_\xff"));
    fs::create_dir_all(&old_dir).unwrap();
    fs::create_dir_all(&new_dir).unwrap();

    let rel_name = OsStr::from_bytes(b"mod_\xfd.rs");
    let old_file = old_dir.join(rel_name);
    let new_file = new_dir.join(rel_name);
    fs::write(&old_file, "fn old_fn() {}\n").unwrap();
    fs::write(&new_file, "fn new_fn() {}\n").unwrap();

    // 1. Direct 2-file comparison via free CLI args with non-UTF-8 paths.
    let out_files = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("--json")
        .arg(&old_file)
        .arg(&new_file)
        .output()
        .unwrap();
    assert!(
        out_files.status.success(),
        "direct non-UTF-8 file diff failed: {}",
        String::from_utf8_lossy(&out_files.stderr)
    );
    let wire_files: diffuse::core::wire::PipelineOutput =
        serde_json::from_slice(&out_files.stdout).expect("valid JSON");
    assert_eq!(wire_files.files.len(), 1);

    // 2. Directory comparison with explicit non-UTF-8 pathspec after `--`.
    let out_dirs = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("--json")
        .arg(&old_dir)
        .arg(&new_dir)
        .arg("--")
        .arg(rel_name)
        .output()
        .unwrap();
    assert!(
        out_dirs.status.success(),
        "directory non-UTF-8 pathspec diff failed: {}",
        String::from_utf8_lossy(&out_dirs.stderr)
    );
    let wire_dirs: diffuse::core::wire::PipelineOutput =
        serde_json::from_slice(&out_dirs.stdout).expect("valid JSON");
    assert_eq!(wire_dirs.files.len(), 1);
    assert!(wire_dirs.files[0].path.to_string_lossy().contains("mod_"));

    // 3. Custom theme at non-UTF-8 path + non-UTF-8 --diff and --notes-file.
    let theme_path = tmp.path().join(OsStr::from_bytes(b"theme_\xfc.toml"));
    fs::write(&theme_path, "inherits = \"dark\"\nname = \"non-utf8\"\n").unwrap();
    let patch_path = tmp.path().join(OsStr::from_bytes(b"change_\xfb.patch"));
    fs::write(
        &patch_path,
        "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-old\n+new\n",
    )
    .unwrap();
    let notes_path = tmp.path().join(OsStr::from_bytes(b"notes_\xfa.json"));
    let out_patch = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("-p")
        .arg("--theme")
        .arg(&theme_path)
        .arg("--diff")
        .arg(&patch_path)
        .arg("--notes-file")
        .arg(&notes_path)
        .output()
        .unwrap();
    assert!(
        out_patch.status.success(),
        "non-UTF-8 --theme/--diff/--notes-file failed: {}",
        String::from_utf8_lossy(&out_patch.stderr)
    );
    assert!(
        String::from_utf8_lossy(&out_patch.stderr).is_empty(),
        "theme at non-UTF-8 path must load without fallback warning, got: {}",
        String::from_utf8_lossy(&out_patch.stderr)
    );

    // 4. `diffuse notes add <non-utf8-path>:1` inside a temp dir with non-UTF-8
    //    notes DB path.
    let mut target = rel_name.to_os_string();
    target.push(":1");
    let out_note = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(&new_dir)
        .arg("--notes-file")
        .arg(&notes_path)
        .arg("--repo-key")
        .arg("non-utf8-repo")
        .arg("notes")
        .arg("add")
        .arg(&target)
        .arg("-m")
        .arg("check non-utf8 file")
        .output()
        .unwrap();
    assert!(
        out_note.status.success(),
        "notes add on non-UTF-8 target failed: {}",
        String::from_utf8_lossy(&out_note.stderr)
    );
    assert!(notes_path.is_file());
}

#[test]
fn test_cli_macos_nfd_spaces_colons_and_symlinked_cwd() {
    let tmp = tempfile::tempdir().unwrap();
    let old_dir = tmp.path().join("old dir");
    let new_dir = tmp.path().join("new dir");
    fs::create_dir_all(&old_dir).unwrap();
    fs::create_dir_all(&new_dir).unwrap();

    // macOS APFS NFD decomposed filename with spaces
    let nfd_rel = "caf\u{0065}\u{0301} file.rs";
    fs::write(old_dir.join(nfd_rel), "fn old() {}\n").unwrap();
    fs::write(new_dir.join(nfd_rel), "fn new() {}\n").unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("--json")
        .arg(&old_dir)
        .arg(&new_dir)
        .arg("--")
        .arg(nfd_rel)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "NFD/space directory diff failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let wire: diffuse::core::wire::PipelineOutput =
        serde_json::from_slice(&out.stdout).expect("valid JSON");
    assert_eq!(wire.files.len(), 1);
    assert_eq!(wire.files[0].path, Path::new(nfd_rel));

    // Unix/macOS: filename containing a literal `:` works with both
    // `<file>:<line>` and `<file> --new <line>`, and running inside a
    // symlinked repo working directory (simulating macOS `/var` ->
    // `/private/var`) resolves subdirectory scoping cleanly.
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        let colon_name = "foo:bar.rs";
        fs::write(new_dir.join(colon_name), "line 1\nline 2\n").unwrap();
        let notes_path = tmp.path().join("colon_notes.json");
        let add_with_flag = Command::new(env!("CARGO_BIN_EXE_diffuse"))
            .current_dir(&new_dir)
            .arg("--notes-file")
            .arg(&notes_path)
            .arg("--repo-key")
            .arg("colon-repo")
            .arg("notes")
            .arg("add")
            .arg(colon_name)
            .arg("--new")
            .arg("1")
            .arg("-m")
            .arg("colon filename with explicit --new")
            .output()
            .unwrap();
        assert!(
            add_with_flag.status.success(),
            "notes add on colon filename with --new failed: {}",
            String::from_utf8_lossy(&add_with_flag.stderr)
        );

        // Even a file literally named `foo:42` works both with `--new 1`
        // (unsplit) and with `foo:42:2` (trailing `:line`).
        let num_colon_name = "foo:42";
        fs::write(new_dir.join(num_colon_name), "line 1\nline 2\n").unwrap();
        let add_num_colon_flag = Command::new(env!("CARGO_BIN_EXE_diffuse"))
            .current_dir(&new_dir)
            .arg("--notes-file")
            .arg(&notes_path)
            .arg("--repo-key")
            .arg("colon-repo")
            .arg("notes")
            .arg("add")
            .arg(num_colon_name)
            .arg("--new")
            .arg("1")
            .arg("-m")
            .arg("numeric colon filename with --new")
            .output()
            .unwrap();
        assert!(
            add_num_colon_flag.status.success(),
            "notes add on `foo:42` with --new failed: {}",
            String::from_utf8_lossy(&add_num_colon_flag.stderr)
        );
        let add_num_colon_suffix = Command::new(env!("CARGO_BIN_EXE_diffuse"))
            .current_dir(&new_dir)
            .arg("--notes-file")
            .arg(&notes_path)
            .arg("--repo-key")
            .arg("colon-repo")
            .arg("notes")
            .arg("add")
            .arg("foo:42:2")
            .arg("-m")
            .arg("numeric colon filename with :2")
            .output()
            .unwrap();
        assert!(
            add_num_colon_suffix.status.success(),
            "notes add on `foo:42:2` failed: {}",
            String::from_utf8_lossy(&add_num_colon_suffix.stderr)
        );

        let real_repo = tmp.path().join("private_repo");
        let link_repo = tmp.path().join("var_repo");
        fs::create_dir_all(real_repo.join("sub")).unwrap();
        let repo = init_repo(&real_repo).unwrap();
        commit_files(&repo, "init", &[("root.rs", "a\n"), ("sub/mod.rs", "b\n")]).unwrap();
        fs::write(real_repo.join("root.rs"), "a2\n").unwrap();
        fs::write(real_repo.join("sub/mod.rs"), "b2\n").unwrap();
        symlink(&real_repo, &link_repo).unwrap();

        let scoped = Command::new(env!("CARGO_BIN_EXE_diffuse"))
            .current_dir(link_repo.join("sub"))
            .arg("--json")
            .arg("--")
            .arg("sub/mod.rs")
            .output()
            .unwrap();
        assert!(
            scoped.status.success(),
            "symlinked cwd subdir diff failed: {}",
            String::from_utf8_lossy(&scoped.stderr)
        );
        let wire_sub: diffuse::core::wire::PipelineOutput =
            serde_json::from_slice(&scoped.stdout).expect("valid JSON");
        assert_eq!(wire_sub.files.len(), 1);
        assert_eq!(wire_sub.files[0].path, Path::new("sub/mod.rs"));

        // Dynamic pathspec completion inside the symlinked subdir must strip
        // `sub/` via canonicalized `subdir_prefix_bstring`, offering `mod.rs`
        // rather than `sub/mod.rs` or `root.rs`.
        let comp = Command::new(env!("CARGO_BIN_EXE_diffuse"))
            .arg("--")
            .arg("diffuse")
            .arg("--")
            .arg("m")
            .current_dir(link_repo.join("sub"))
            .env("COMPLETE", "bash")
            .env("_CLAP_COMPLETE_INDEX", "2")
            .output()
            .unwrap();
        assert!(
            comp.status.success(),
            "symlinked cwd completion failed: {}",
            String::from_utf8_lossy(&comp.stderr)
        );
        let comp_out = String::from_utf8_lossy(&comp.stdout);
        assert!(
            comp_out.contains("mod.rs") && !comp_out.contains("root.rs"),
            "expected subdir-relative completion `mod.rs`, got: {comp_out:?}"
        );
    }
}

#[cfg(windows)]
#[test]
fn test_cli_windows_backslash_pathspec() {
    let tmp = tempfile::tempdir().unwrap();
    let old_dir = tmp.path().join("old");
    let new_dir = tmp.path().join("new");
    fs::create_dir_all(old_dir.join("sub")).unwrap();
    fs::create_dir_all(new_dir.join("sub")).unwrap();
    fs::write(old_dir.join("root.rs"), "a\n").unwrap();
    fs::write(new_dir.join("root.rs"), "a2\n").unwrap();
    fs::write(old_dir.join(r"sub\mod.rs"), "b\n").unwrap();
    fs::write(new_dir.join(r"sub\mod.rs"), "b2\n").unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .arg("--json")
        .arg(&old_dir)
        .arg(&new_dir)
        .arg("--")
        .arg(r"sub\mod.rs")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "Windows backslash pathspec diff failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let wire: diffuse::core::wire::PipelineOutput =
        serde_json::from_slice(&out.stdout).expect("valid JSON");
    assert_eq!(wire.files.len(), 1);
    assert_eq!(wire.files[0].path, Path::new("sub/mod.rs"));
}

#[test]
fn structure_flag_git_review_and_review_subcommand() {
    let dir = setup_repo();

    let out_root = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .arg("--structure")
        .output()
        .unwrap();
    assert_eq!(
        out_root.status.code(),
        Some(0),
        "diffuse --structure failed: {}",
        String::from_utf8_lossy(&out_root.stderr)
    );

    let out_review = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .args(["review", "--structure"])
        .output()
        .unwrap();
    assert_eq!(
        out_review.status.code(),
        Some(0),
        "diffuse review --structure failed: {}",
        String::from_utf8_lossy(&out_review.stderr)
    );

    let stdout_root = String::from_utf8(out_root.stdout).unwrap();
    let stdout_review = String::from_utf8(out_review.stdout).unwrap();
    assert_eq!(stdout_root, stdout_review);
    assert!(stdout_root.contains("=== a.txt ==="));
    assert!(stdout_root.contains("@@ "));
    assert!(!stdout_root.contains('\x1b'));

    let out_json = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .arg("--json")
        .output()
        .unwrap();
    assert_eq!(out_json.status.code(), Some(0));
    let wire: diffuse::core::wire::PipelineOutput =
        serde_json::from_slice(&out_json.stdout).unwrap();
    assert_eq!(stdout_root, diffuse::render_structure_output(&wire));
}

#[test]
fn structure_flag_piped_stdin_and_parse_subcommand() {
    let diff = concat!(
        "diff --git a/mod.rs b/mod.rs\n",
        "--- a/mod.rs\n",
        "+++ b/mod.rs\n",
        "@@ -1,2 +1,2 @@\n",
        "-let x = 1;\n",
        "+let x = 2;\n",
        " let y = 3;\n",
        "diff --git a/added.rs b/added.rs\n",
        "new file mode 100644\n",
        "--- /dev/null\n",
        "+++ b/added.rs\n",
        "@@ -0,0 +1,1 @@\n",
        "+fn added() {}\n",
        "diff --git a/old_name.rs b/new_name.rs\n",
        "similarity index 100%\n",
        "rename from old_name.rs\n",
        "rename to new_name.rs\n",
    );
    let expected = diffuse::render_structure_output(&diffuse::run_pipeline(diff, None));
    assert!(expected.contains("=== mod.rs ===\n"));
    assert!(expected.contains("=== added.rs ===\n"));
    assert!(expected.contains("=== new_name.rs ===\n\n"));

    for args in [
        vec!["--structure"],
        vec!["parse", "--structure"],
        vec!["--structure", "parse"],
        vec!["--structure", "--color=always"],
    ] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_diffuse"))
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(diff.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "diffuse {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert!(!stdout.contains('\x1b'), "must never emit ANSI: {args:?}");
        assert_eq!(stdout, expected, "mismatch for diffuse {args:?}");
    }
}

#[test]
fn structure_flag_direct_path_diff() {
    let tmp = tempfile::tempdir().unwrap();
    let old_file = tmp.path().join("old.rs");
    let new_file = tmp.path().join("new.rs");
    fs::write(&old_file, "fn alpha() {}\n").unwrap();
    fs::write(&new_file, "fn beta() {}\n").unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .args(["--structure", "--color=always"])
        .arg(&old_file)
        .arg(&new_file)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "direct path --structure failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.starts_with("=== "));
    assert!(stdout.contains(" ===\n@@ -1,1 +1,1 @@\n"));
    assert!(stdout.contains("alpha"));
    assert!(stdout.contains("beta"));
    assert!(!stdout.contains('\x1b'));
}

#[test]
fn structure_flag_empty_diff() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .args(["parse", "--structure"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdin.take());
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty());

    let dir = tempfile::tempdir().unwrap();
    let repo = init_repo(dir.path()).unwrap();
    commit_files(&repo, "init", &[("a.txt", "one\n")]).unwrap();
    let clean_out = Command::new(env!("CARGO_BIN_EXE_diffuse"))
        .current_dir(dir.path())
        .arg("--structure")
        .output()
        .unwrap();
    assert_eq!(clean_out.status.code(), Some(0));
    assert!(clean_out.stdout.is_empty());
}

#[test]
fn structure_flag_golden_corpus_parity() {
    let corpus = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/golden/diffuse/pi-extension-rust-backend");
    let diff_path = corpus.join("fixture/diff.patch");
    let expected_path = corpus.join("expect/structure.txt");
    if !diff_path.exists() || !expected_path.exists() {
        return;
    }

    let diff = fs::read(&diff_path).unwrap();
    let expected = fs::read_to_string(&expected_path).unwrap();

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_diffuse"));
    cmd.args(["parse", "--structure"]);
    let old_dir = corpus.join("fixture/old");
    let new_dir = corpus.join("fixture/new");
    if old_dir.is_dir() {
        cmd.arg("--old-dir").arg(&old_dir);
    }
    if new_dir.is_dir() {
        cmd.arg("--new-dir").arg(&new_dir);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(&diff).unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "parse --structure failed on pi-extension-rust-backend: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8(out.stdout).unwrap(), expected);
}

fn isolated_log_state_dir(base: &Path) -> PathBuf {
    let base_str = base.to_string_lossy().into_owned();
    diffuse::logging::default_state_dir_for(
        std::env::consts::OS,
        |k| match k {
            "XDG_STATE_HOME" | "HOME" | "LOCALAPPDATA" => Some(base_str.clone()),
            _ => None,
        },
        |_| false,
    )
    .expect("state dir for current OS")
}

fn configure_isolated_log_env(cmd: &mut Command, base: &Path) {
    cmd.env("XDG_STATE_HOME", base)
        .env("HOME", base)
        .env("LOCALAPPDATA", base)
        .env_remove("XDG_DATA_HOME")
        .env_remove("DIFFUSE_LOG_FILE")
        .env_remove("RUST_LOG_FILE")
        .env_remove("DIFFUSE_LOG")
        .env_remove("RUST_LOG");
}

#[test]
fn logging_off_does_not_create_log_file() {
    let tmp = tempfile::tempdir().unwrap();
    let state_dir = isolated_log_state_dir(tmp.path());

    for val in [None, Some("off")] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_diffuse"));
        configure_isolated_log_env(&mut cmd, tmp.path());
        if let Some(v) = val {
            cmd.env("DIFFUSE_LOG", v);
        }
        let mut child = cmd
            .args(["parse", "--structure"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        drop(child.stdin.take());
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(0));
        assert!(!state_dir.join("logs").exists());
        assert!(!state_dir.join("diffuse.log").exists());
    }
}

#[test]
fn logging_enabled_creates_per_instance_uncompressed_logs() {
    let tmp = tempfile::tempdir().unwrap();
    let state_dir = isolated_log_state_dir(tmp.path());
    let diff = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-old\n+new\n";

    for _ in 0..2 {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_diffuse"));
        configure_isolated_log_env(&mut cmd, tmp.path());
        cmd.env("DIFFUSE_LOG", "debug");
        let mut child = cmd
            .args(["parse", "--structure"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(diff.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(0));
    }

    let logs_dir = state_dir.join("logs");
    let mut entries: Vec<PathBuf> = fs::read_dir(&logs_dir)
        .expect("logs dir created when logging enabled")
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    assert_eq!(
        entries.len(),
        2,
        "each process must write its own log file: {entries:?}"
    );
    for entry in &entries {
        let name = entry.file_name().unwrap().to_string_lossy();
        assert!(name.starts_with("diffuse-") && name.ends_with(".log"));
        assert!(!name.ends_with(".gz"));
        let contents = fs::read_to_string(entry).expect("active log stays plain UTF-8 text");
        assert!(!contents.is_empty());
    }
}

#[test]
fn prune_cli_dry_run_non_tty_guard_and_yes_deletion() {
    let tmp = tempfile::tempdir().unwrap();
    let state_dir = isolated_log_state_dir(tmp.path());
    let logs_dir = state_dir.join("logs");
    fs::create_dir_all(&logs_dir).unwrap();

    let inactive_log = logs_dir.join("diffuse-2020-01-01T00-00-00-1.log");
    let inactive_gz = logs_dir.join("diffuse-2020-01-01T00-00-00-1.part1.log.gz");
    let legacy_log = state_dir.join("diffuse.log");
    let notes_file = state_dir.join("notes.json");
    let active_log = logs_dir.join("diffuse-2026-12-28T00-00-00-99999.log");

    fs::write(&inactive_log, "old-log").unwrap();
    fs::write(&inactive_gz, "old-gz").unwrap();
    fs::write(&legacy_log, "old-legacy").unwrap();
    fs::write(&notes_file, "{}").unwrap();
    fs::write(&active_log, "active").unwrap();

    let _active_lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&active_log)
        .unwrap();
    _active_lock.try_lock().unwrap();

    // Dry run prints candidates without deleting.
    let mut dry_cmd = Command::new(env!("CARGO_BIN_EXE_diffuse"));
    configure_isolated_log_env(&mut dry_cmd, tmp.path());
    let dry_out = dry_cmd
        .args(["logs", "prune", "--days", "0", "--dry-run"])
        .output()
        .unwrap();
    assert_eq!(dry_out.status.code(), Some(0));
    let dry_stdout = String::from_utf8_lossy(&dry_out.stdout);
    assert!(dry_stdout.contains("Dry run"));
    assert!(dry_stdout.contains("diffuse-2020-01-01T00-00-00-1.log"));
    assert!(inactive_log.exists());
    assert!(inactive_gz.exists());
    assert!(legacy_log.exists());

    // Non-interactive stdin without --yes refuses with exit 2.
    let mut refuse_cmd = Command::new(env!("CARGO_BIN_EXE_diffuse"));
    configure_isolated_log_env(&mut refuse_cmd, tmp.path());
    let refuse_out = refuse_cmd
        .args(["logs", "prune", "--days", "0"])
        .stdin(Stdio::piped())
        .output()
        .unwrap();
    assert_eq!(refuse_out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&refuse_out.stderr).contains("--yes"));
    assert!(inactive_log.exists());

    // --yes deletes unlocked managed logs and skips active locked log & notes.
    let mut yes_cmd = Command::new(env!("CARGO_BIN_EXE_diffuse"));
    configure_isolated_log_env(&mut yes_cmd, tmp.path());
    let yes_out = yes_cmd
        .args(["logs", "prune", "--days", "0", "--yes"])
        .output()
        .unwrap();
    assert_eq!(
        yes_out.status.code(),
        Some(0),
        "prune --yes failed: {}",
        String::from_utf8_lossy(&yes_out.stderr)
    );
    assert!(!inactive_log.exists());
    assert!(!inactive_gz.exists());
    assert!(!legacy_log.exists());
    assert!(active_log.exists());
    assert!(notes_file.exists());

    // Fresh unlocked log is kept under default --days 7.
    let fresh_log = logs_dir.join("diffuse-2026-12-28T16-00-00-123.log");
    fs::write(&fresh_log, "fresh").unwrap();
    let mut keep_cmd = Command::new(env!("CARGO_BIN_EXE_diffuse"));
    configure_isolated_log_env(&mut keep_cmd, tmp.path());
    let keep_out = keep_cmd
        .args(["logs", "prune", "--days", "7", "--yes"])
        .output()
        .unwrap();
    assert_eq!(keep_out.status.code(), Some(0));
    assert!(fresh_log.exists());
}

#[test]
fn notes_default_project_local_storage_in_git_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let state_base = tmp.path().join("state");
    let state_dir = isolated_log_state_dir(&state_base);
    let repo_dir = tmp.path().join("repo");
    fs::create_dir_all(repo_dir.join("src")).unwrap();

    let repo = init_repo(&repo_dir).unwrap();
    let head = commit_files(
        &repo,
        "init",
        &[("src/lib.rs", "pub fn answer() -> u32 {\n    41\n}\n")],
    )
    .unwrap()
    .to_string();
    fs::write(
        repo_dir.join("src/lib.rs"),
        "pub fn answer() -> u32 {\n    42\n}\n",
    )
    .unwrap();

    let run_diffuse = |cwd: &Path, args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_diffuse"));
        configure_isolated_log_env(&mut cmd, &state_base);
        cmd.current_dir(cwd).args(args).output().unwrap()
    };

    // 1. Add note without --notes-file -> stored unwrapped in <repo>/.git/diffuse/notes.json.
    let add_out = run_diffuse(
        &repo_dir,
        &["notes", "add", "src/lib.rs:2", "-m", "local note", "--json"],
    );
    assert!(
        add_out.status.success(),
        "notes add failed: {}",
        String::from_utf8_lossy(&add_out.stderr)
    );
    let created: serde_json::Value = serde_json::from_slice(&add_out.stdout).unwrap();
    let note_id = created["id"].as_str().unwrap().to_string();

    let local_notes_path = repo_dir.join(".git").join("diffuse").join("notes.json");
    assert!(local_notes_path.is_file());
    let raw: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&local_notes_path).unwrap()).unwrap();
    let top = raw.as_object().expect("top-level JSON object");
    assert!(
        top.contains_key(&head),
        "expected HEAD key {head}, got {top:?}"
    );
    assert_eq!(top.len(), 1);
    assert!(!state_dir.join("notes.json").exists());

    let statuses = diffuse_git::Repository::open(&repo_dir)
        .unwrap()
        .status_unstaged(&[])
        .unwrap();
    assert!(
        !statuses.iter().any(|s| {
            let p = s.path.to_string_lossy();
            p.contains("diffuse") || p.contains("notes.json")
        }),
        "project-local notes must not appear in git status: {statuses:?}"
    );

    // 2. List, reply, resolve, and diff --json --resolved operate on local notes.
    let list_out = run_diffuse(&repo_dir, &["notes", "list", "--json"]);
    assert!(list_out.status.success());
    let list_val: serde_json::Value = serde_json::from_slice(&list_out.stdout).unwrap();
    assert_eq!(list_val["notes"].as_array().unwrap().len(), 1);

    let reply_out = run_diffuse(&repo_dir, &["notes", "reply", &note_id, "-m", "ack"]);
    assert!(reply_out.status.success());
    let resolve_out = run_diffuse(&repo_dir, &["notes", "resolve", &note_id]);
    assert!(resolve_out.status.success());

    // Unwrapped format preserved after mutations.
    let raw_after: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&local_notes_path).unwrap()).unwrap();
    assert_eq!(raw_after.as_object().unwrap().len(), 1);
    assert!(raw_after.as_object().unwrap().contains_key(&head));

    let diff_out = run_diffuse(&repo_dir, &["--json", "--resolved"]);
    assert!(diff_out.status.success());
    let diff_stdout = String::from_utf8_lossy(&diff_out.stdout);
    assert!(diff_stdout.contains("ack"));
    assert!(diff_stdout.contains("local note"));

    // 3. Moving/renaming the repo directory preserves notes lookup.
    let moved_dir = tmp.path().join("repo-moved");
    fs::rename(&repo_dir, &moved_dir).unwrap();
    let moved_list = run_diffuse(&moved_dir, &["notes", "list", "--all", "--json"]);
    assert!(moved_list.status.success());
    let moved_val: serde_json::Value = serde_json::from_slice(&moved_list.stdout).unwrap();
    assert_eq!(moved_val["notes"].as_array().unwrap().len(), 1);
    assert_eq!(moved_val["notes"][0]["id"].as_str(), Some(note_id.as_str()));

    // 4. Linked worktree keeps isolated per-worktree notes in .git/worktrees/<name>/diffuse/notes.json.
    let wt_dir = tmp.path().join("wt-notes");
    let wt_meta = moved_dir.join(".git").join("worktrees").join("wt-notes");
    fs::create_dir_all(wt_dir.join("src")).unwrap();
    fs::create_dir_all(&wt_meta).unwrap();
    fs::write(wt_meta.join("commondir"), "../..\n").unwrap();
    fs::write(
        wt_meta.join("gitdir"),
        format!("{}\n", wt_dir.join(".git").display()),
    )
    .unwrap();
    fs::write(wt_meta.join("HEAD"), format!("{head}\n")).unwrap();
    fs::copy(moved_dir.join(".git").join("index"), wt_meta.join("index")).unwrap();
    fs::write(
        wt_dir.join(".git"),
        format!("gitdir: {}\n", wt_meta.display()),
    )
    .unwrap();
    fs::write(
        wt_dir.join("src/lib.rs"),
        "pub fn answer() -> u32 {\n    41\n}\n",
    )
    .unwrap();

    let wt_note_out = run_diffuse(
        &wt_dir,
        &[
            "notes",
            "add",
            "src/lib.rs:1",
            "-m",
            "worktree note",
            "--json",
        ],
    );
    assert!(wt_note_out.status.success());
    let wt_notes_path = moved_dir
        .join(".git")
        .join("worktrees")
        .join("wt-notes")
        .join("diffuse")
        .join("notes.json");
    assert!(wt_notes_path.is_file());

    let main_all: serde_json::Value = serde_json::from_slice(
        &run_diffuse(&moved_dir, &["notes", "list", "--all", "--json"]).stdout,
    )
    .unwrap();
    let wt_all: serde_json::Value =
        serde_json::from_slice(&run_diffuse(&wt_dir, &["notes", "list", "--all", "--json"]).stdout)
            .unwrap();
    assert_eq!(main_all["notes"].as_array().unwrap().len(), 1);
    assert_eq!(wt_all["notes"].as_array().unwrap().len(), 1);
    assert_ne!(
        main_all["notes"][0]["id"].as_str(),
        wt_all["notes"][0]["id"].as_str()
    );

    // 5. Explicit --notes-file without --repo-key writes unwrapped NoRepoKey
    //    format (inside a git repo).
    let standalone_file = tmp.path().join("standalone.json");
    let standalone_out = run_diffuse(
        &moved_dir,
        &[
            "--notes-file",
            standalone_file.to_str().unwrap(),
            "notes",
            "add",
            "src/lib.rs:1",
            "-m",
            "standalone note",
        ],
    );
    assert!(standalone_out.status.success());
    let standalone_raw: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&standalone_file).unwrap()).unwrap();
    let standalone_top = standalone_raw.as_object().unwrap();
    assert_eq!(standalone_top.len(), 1);
    assert!(
        standalone_top.contains_key(&head),
        "expected unwrapped HEAD key {head}, got {standalone_top:?}"
    );

    // 6. Explicit --notes-file without --repo-key also works outside a git repo.
    let non_git_dir = tmp.path().join("non-git");
    fs::create_dir_all(&non_git_dir).unwrap();
    fs::write(non_git_dir.join("note.txt"), "hello\n").unwrap();
    let non_git_notes = tmp.path().join("outside.json");
    let outside_add = run_diffuse(
        &non_git_dir,
        &[
            "--notes-file",
            non_git_notes.to_str().unwrap(),
            "notes",
            "add",
            "note.txt:1",
            "-m",
            "outside note",
        ],
    );
    assert!(
        outside_add.status.success(),
        "notes add outside git with --notes-file failed: {}",
        String::from_utf8_lossy(&outside_add.stderr)
    );
    let outside_list = run_diffuse(
        &non_git_dir,
        &[
            "--notes-file",
            non_git_notes.to_str().unwrap(),
            "notes",
            "list",
            "--json",
        ],
    );
    assert!(outside_list.status.success());
    let outside_val: serde_json::Value = serde_json::from_slice(&outside_list.stdout).unwrap();
    assert_eq!(outside_val["notes"].as_array().unwrap().len(), 1);

    // 7. Explicit --notes-file with --repo-key writes RepoKey format and
    //    merges multiple repos without clobbering.
    let shared_file = tmp.path().join("shared-repokey.json");
    let add_proj_a = run_diffuse(
        &moved_dir,
        &[
            "--notes-file",
            shared_file.to_str().unwrap(),
            "--repo-key",
            "proj-a",
            "notes",
            "add",
            "src/lib.rs:1",
            "-m",
            "note a",
        ],
    );
    assert!(add_proj_a.status.success());
    let add_proj_b = run_diffuse(
        &moved_dir,
        &[
            "--notes-file",
            shared_file.to_str().unwrap(),
            "--repo-key",
            "proj-b",
            "notes",
            "add",
            "src/lib.rs:1",
            "-m",
            "note b",
        ],
    );
    assert!(add_proj_b.status.success());
    let shared_raw: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&shared_file).unwrap()).unwrap();
    let shared_top = shared_raw.as_object().unwrap();
    assert!(shared_top.contains_key("proj-a"));
    assert!(shared_top.contains_key("proj-b"));

    // 8. Pointing --notes-file at an existing RepoKey file without --repo-key
    //    inside a git repo auto-detects RepoKey and preserves existing entries.
    let canon_moved = diffuse_git::path::canonicalize_path(&moved_dir);
    let add_auto = run_diffuse(
        &moved_dir,
        &[
            "--notes-file",
            shared_file.to_str().unwrap(),
            "notes",
            "add",
            "src/lib.rs:1",
            "-m",
            "note auto",
        ],
    );
    assert!(add_auto.status.success());
    let shared_after: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&shared_file).unwrap()).unwrap();
    let after_top = shared_after.as_object().unwrap();
    assert!(after_top.contains_key("proj-a"));
    assert!(after_top.contains_key("proj-b"));
    assert!(
        after_top.contains_key(canon_moved.to_str().unwrap()),
        "expected key {:?} in {:?}",
        canon_moved,
        after_top.keys().collect::<Vec<_>>()
    );
}
