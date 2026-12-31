//! Filesystem path resolution, unique ID generation, and git revision scoping.

use std::{
    env,
    ffi::OsString,
    path::{Path, PathBuf},
    process,
    time::{SystemTime, UNIX_EPOCH},
};

use super::store::{NotesStorageFormat, detect_notes_format};

/// Default state directory for diffuse: `$XDG_STATE_HOME/diffuse`, else
/// `~/.local/state/diffuse`, else `.diffuse` relative to the cwd.
///
/// Callers may override the notes location via `--notes-file`.
pub fn default_state_dir() -> PathBuf {
    state_dir_from(env::var_os("XDG_STATE_HOME"), env::var_os("HOME"))
}

pub(crate) fn state_dir_from(xdg_state_home: Option<OsString>, home: Option<OsString>) -> PathBuf {
    if let Some(x) = xdg_state_home {
        return PathBuf::from(x).join("diffuse");
    }
    if let Some(h) = home {
        return PathBuf::from(h)
            .join(".local")
            .join("state")
            .join("diffuse");
    }
    PathBuf::from(".diffuse")
}

/// Default notes database path (`$XDG_STATE_HOME/diffuse/notes.json`).
pub fn default_notes_path() -> PathBuf {
    default_state_dir().join("notes.json")
}

/// Per-worktree project-local notes path (`<git-dir>/diffuse/notes.json`) for
/// the git repository containing `path`, or `None` outside a git repository.
pub fn git_notes_path(path: &Path) -> Option<PathBuf> {
    let repo = diffuse_git::Repository::open(path)
        .or_else(|_| diffuse_git::Repository::discover(path))
        .ok()?;
    Some(repo.git_dir().join("diffuse").join("notes.json"))
}

/// Resolve the notes database path and storage format for an invocation.
///
/// Precedence:
/// 1. Explicit `--notes-file`:
///    - `--repo-key ""` forces [`NotesStorageFormat::NoRepoKey`].
///    - An existing non-empty file preserves its detected layout.
///    - A new or empty file selects [`NotesStorageFormat::RepoKey`] when
///      `--repo-key` is explicitly supplied, otherwise
///      [`NotesStorageFormat::NoRepoKey`].
/// 2. Inside a git repository: `<git-dir>/diffuse/notes.json` using
///    [`NotesStorageFormat::NoRepoKey`].
/// 3. Outside a git repository: [`default_notes_path`] using
///    [`NotesStorageFormat::RepoKey`].
pub fn resolve_notes_location(
    explicit_notes_file: Option<PathBuf>,
    repo_root: Option<&Path>,
    explicit_repo_key: Option<&str>,
) -> (PathBuf, NotesStorageFormat) {
    if let Some(path) = explicit_notes_file {
        if explicit_repo_key == Some("") {
            return (path, NotesStorageFormat::NoRepoKey);
        }
        if let Some(detected) = detect_notes_format(&path) {
            return (path, detected);
        }
        let format = if explicit_repo_key.is_some() {
            NotesStorageFormat::RepoKey
        } else {
            NotesStorageFormat::NoRepoKey
        };
        return (path, format);
    }
    if let Some(local_path) = repo_root.and_then(git_notes_path) {
        return (local_path, NotesStorageFormat::NoRepoKey);
    }
    (default_notes_path(), NotesStorageFormat::RepoKey)
}

/// Default TUI resume-position path (`$XDG_STATE_HOME/diffuse/state.json`).
pub fn default_state_path() -> PathBuf {
    default_state_dir().join("state.json")
}

/// Current Unix time in milliseconds, for note `created_at`.
pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Generate a unique review note ID with millisecond timestamp, process ID,
/// and monotonic sequence counter.
pub fn generate_note_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{:x}-{:x}-{:x}", now_millis(), process::id(), count)
}

/// Resolve the HEAD commit hash of the repository containing `repo_root`.
/// Returns `None` outside a work tree or when the repo has no commits yet.
pub fn head_commit(repo_root: &Path) -> Option<String> {
    diffuse_git::Repository::open(repo_root)
        .ok()
        .and_then(|r| r.head_commit_hash())
}

/// Resolve the commit hash to scope review notes to.
///
/// When reviewing a commit range (e.g. `main..feature`, `A...B`, `HEAD^!`),
/// notes are keyed off the second-to-last (next newest) commit in the range.
/// When reviewing uncommitted changes against the working tree (or when the
/// range has no parent), notes fall back to the live HEAD commit.
pub fn notes_commit(repo_root: &Path, git_revs: &[String]) -> Option<String> {
    diffuse_git::Repository::open(repo_root)
        .ok()
        .and_then(|r| r.notes_commit(git_revs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_state_dir_prefers_xdg_state_home() {
        assert_eq!(
            state_dir_from(
                Some(OsString::from("/xdg")),
                Some(OsString::from("/home/u"))
            ),
            PathBuf::from("/xdg/diffuse")
        );
    }

    #[test]
    fn test_state_dir_falls_back_to_local_state() {
        assert_eq!(
            state_dir_from(None, Some(OsString::from("/home/u"))),
            PathBuf::from("/home/u/.local/state/diffuse")
        );
    }

    #[test]
    fn test_state_dir_last_resort_is_cwd() {
        assert_eq!(state_dir_from(None, None), PathBuf::from(".diffuse"));
    }

    #[test]
    fn test_default_notes_path_lives_in_state_dir() {
        let dir = default_state_dir();
        assert_eq!(default_notes_path(), dir.join("notes.json"));
        assert_eq!(default_state_path(), dir.join("state.json"));
    }

    #[test]
    fn test_head_commit_resolves_temp_repo() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        // Not a repo yet: no HEAD.
        assert_eq!(head_commit(dir), None);

        let repo = diffuse_git::testing::init_repo(dir).unwrap();
        // No commits yet: no HEAD.
        assert_eq!(head_commit(dir), None);

        diffuse_git::testing::commit_files(&repo, "commit1", &[("a.rs", "fn a() {}\n")]).unwrap();

        let head = head_commit(dir).expect("HEAD must resolve after a commit");
        assert_eq!(head.len(), 40);
        assert!(head.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn test_notes_commit_for_ranges() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();

        let repo = diffuse_git::testing::init_repo(dir).unwrap();

        diffuse_git::testing::commit_files(&repo, "commit1", &[("a.rs", "1\n")]).unwrap();
        let c1 = head_commit(dir).unwrap();

        diffuse_git::testing::commit_files(&repo, "commit2", &[("a.rs", "2\n")]).unwrap();
        let c2 = head_commit(dir).unwrap();

        diffuse_git::testing::commit_files(&repo, "commit3", &[("a.rs", "3\n")]).unwrap();
        let c3 = head_commit(dir).unwrap();

        diffuse_git::testing::commit_files(&repo, "commit4", &[("a.rs", "4\n")]).unwrap();
        let c4 = head_commit(dir).unwrap();

        // 1. Working tree / no range -> keys off HEAD (c4)
        assert_eq!(notes_commit(dir, &[]), Some(c4.clone()));

        // 2. Single-commit range c1..c2 -> next newest in range is c1 (commit
        //    before c2)
        let r_1_2 = vec![format!("{c1}..{c2}")];
        assert_eq!(notes_commit(dir, &r_1_2), Some(c1.clone()));

        // 3. Multi-commit range c1..c4 (commits: c2, c3, c4) -> base c1, parent
        //    of tip c4 is c3 -> c1..c3
        let r_1_4 = vec![format!("{c1}..{c4}")];
        assert_eq!(notes_commit(dir, &r_1_4), Some(format!("{c1}..{c3}")));

        // 4. Single-commit notation c3^! -> commit before c3 is c2
        let r_c3_head = vec![format!("{c3}^!")];
        assert_eq!(notes_commit(dir, &r_c3_head), Some(c2.clone()));

        // 5. Two ref arguments [c1, c3] (commits: c2, c3) -> base c1, parent of
        //    tip c3 is c2 -> c1..c2
        let r_two_refs = vec![c1.clone(), c3.clone()];
        assert_eq!(notes_commit(dir, &r_two_refs), Some(format!("{c1}..{c2}")));
    }

    #[test]
    fn test_generate_note_id_is_unique_and_non_empty() {
        let id1 = generate_note_id();
        let id2 = generate_note_id();
        assert!(!id1.is_empty());
        assert!(!id2.is_empty());
        assert_ne!(id1, id2);
        assert_eq!(id1.split('-').count(), 3);
    }

    #[test]
    fn test_git_notes_path_and_resolve_location() {
        use super::super::store::{
            MultiRepoNotesDB, NotesDB, NotesStorageFormat, add_note, save_multi_repo_notes,
            save_notes,
        };

        // No repo root -> user-state RepoKey fallback.
        assert_eq!(
            resolve_notes_location(None, None, None),
            (default_notes_path(), NotesStorageFormat::RepoKey)
        );

        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();

        // Non-git directory -> None / RepoKey fallback.
        assert_eq!(git_notes_path(dir), None);
        assert_eq!(
            resolve_notes_location(None, Some(dir), None),
            (default_notes_path(), NotesStorageFormat::RepoKey)
        );

        // Normal git repo.
        let repo_dir = dir.join("main");
        std::fs::create_dir_all(repo_dir.join("sub")).unwrap();
        let repo = diffuse_git::testing::init_repo(&repo_dir).unwrap();
        let head =
            diffuse_git::testing::commit_files(&repo, "init", &[("a.rs", "fn a() {}\n")]).unwrap();

        let canon_repo = repo_dir.canonicalize().unwrap();
        let expected_main = canon_repo.join(".git").join("diffuse").join("notes.json");
        let canon_notes = |p: PathBuf| {
            p.parent()
                .unwrap()
                .parent()
                .unwrap()
                .canonicalize()
                .unwrap()
                .join("diffuse")
                .join("notes.json")
        };
        assert_eq!(
            git_notes_path(&repo_dir).map(canon_notes),
            Some(expected_main.clone())
        );

        // Subdirectory discovers the same git metadata file.
        assert_eq!(
            git_notes_path(&repo_dir.join("sub")).map(canon_notes),
            Some(expected_main.clone())
        );

        let (resolved_path, resolved_fmt) = resolve_notes_location(None, Some(&repo_dir), None);
        assert_eq!(resolved_fmt, NotesStorageFormat::NoRepoKey);
        assert_eq!(canon_notes(resolved_path), expected_main);

        // Explicit --notes-file cases:
        // 1. New file without --repo-key -> NoRepoKey.
        let new_unkeyed = dir.join("new_unkeyed.json");
        assert_eq!(
            resolve_notes_location(Some(new_unkeyed.clone()), Some(&repo_dir), None),
            (new_unkeyed, NotesStorageFormat::NoRepoKey)
        );
        // 2. New file with explicit --repo-key <KEY> -> RepoKey.
        let new_keyed = dir.join("new_keyed.json");
        assert_eq!(
            resolve_notes_location(Some(new_keyed.clone()), Some(&repo_dir), Some("my-repo")),
            (new_keyed, NotesStorageFormat::RepoKey)
        );
        // 3. Explicit --repo-key "" always forces NoRepoKey (even on existing RepoKey file).
        let existing_keyed = dir.join("existing_keyed.json");
        let mut inner = NotesDB::new();
        add_note(
            &mut inner,
            "r1",
            super::super::note::ReviewNote {
                id: "n1".into(),
                file: "a.rs".into(),
                text: "hi".into(),
                ..Default::default()
            },
        );
        let mut multi = MultiRepoNotesDB::new();
        multi.insert("repo1".into(), inner.clone());
        save_multi_repo_notes(&existing_keyed, &multi).unwrap();
        assert_eq!(
            resolve_notes_location(Some(existing_keyed.clone()), Some(&repo_dir), None),
            (existing_keyed.clone(), NotesStorageFormat::RepoKey)
        );
        assert_eq!(
            resolve_notes_location(Some(existing_keyed.clone()), Some(&repo_dir), Some("")),
            (existing_keyed, NotesStorageFormat::NoRepoKey)
        );
        // 4. Existing NoRepoKey file preserves NoRepoKey even if --repo-key is supplied.
        let existing_unkeyed = dir.join("existing_unkeyed.json");
        save_notes(
            &existing_unkeyed,
            &inner,
            NotesStorageFormat::NoRepoKey,
            None,
        )
        .unwrap();
        assert_eq!(
            resolve_notes_location(
                Some(existing_unkeyed.clone()),
                Some(&repo_dir),
                Some("ignored")
            ),
            (existing_unkeyed, NotesStorageFormat::NoRepoKey)
        );

        // Linked git worktree gets its own per-worktree metadata file.
        let wt_dir = dir.join("wt");
        let wt_meta = repo_dir.join(".git").join("worktrees").join("wt");
        std::fs::create_dir_all(&wt_dir).unwrap();
        std::fs::create_dir_all(&wt_meta).unwrap();
        std::fs::write(wt_meta.join("commondir"), "../..\n").unwrap();
        std::fs::write(
            wt_meta.join("gitdir"),
            format!("{}\n", wt_dir.join(".git").display()),
        )
        .unwrap();
        std::fs::write(wt_meta.join("HEAD"), format!("{head}\n")).unwrap();
        std::fs::write(
            wt_dir.join(".git"),
            format!("gitdir: {}\n", wt_meta.display()),
        )
        .unwrap();

        let wt_notes = git_notes_path(&wt_dir).expect("worktree notes path");
        let wt_git_dir = wt_notes
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .canonicalize()
            .unwrap();
        let expected_wt_git_dir = canon_repo.join(".git").join("worktrees").join("wt");
        assert_eq!(wt_git_dir, expected_wt_git_dir);
        assert_ne!(wt_notes, expected_main);
    }
}
