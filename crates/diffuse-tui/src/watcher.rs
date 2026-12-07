//! Filesystem watching and event filtering for live repository reload.

use std::{
    collections::HashSet,
    path::{Component, Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

use gix::bstr::{BString, ByteSlice};
use notify::{
    Config, Event, RecommendedWatcher, RecursiveMode, Watcher,
    event::{EventKind, MetadataKind, ModifyKind},
};

/// Check whether a filesystem notification event represents an actual data/file
/// mutation (and not a read or access-time update).
#[must_use]
pub fn is_mutation_event(kind: &EventKind) -> bool {
    match kind {
        EventKind::Create(_) | EventKind::Remove(_) | EventKind::Any => true,
        EventKind::Modify(modify_kind) => {
            !matches!(modify_kind, ModifyKind::Metadata(MetadataKind::AccessTime))
        }
        EventKind::Access(_) | EventKind::Other => false,
    }
}

/// Check whether a path relative to a `.git` metadata directory can alter
/// repository diff state (index, `HEAD`, merge/rebase state, refs, or
/// `packed-refs`).
fn is_relevant_git_dir_entry(rel: &Path) -> bool {
    let mut comps = rel.components();
    let Some(Component::Normal(first)) = comps.next() else {
        return false;
    };
    if comps.next().is_none() {
        return first == "index"
            || first == "HEAD"
            || first == "MERGE_HEAD"
            || first == "CHERRY_PICK_HEAD"
            || first == "REVERT_HEAD"
            || first == "packed-refs";
    }
    first == "refs"
}

/// Check whether a path relative to a linked worktree's shared `common_dir`
/// can alter diff state in that worktree (`packed-refs` or `refs/**`),
/// excluding the main worktree's own `HEAD` and `index`.
fn is_relevant_common_dir_entry(rel: &Path) -> bool {
    let mut comps = rel.components();
    let Some(Component::Normal(first)) = comps.next() else {
        return false;
    };
    if comps.next().is_none() {
        return first == "packed-refs";
    }
    first == "refs"
}

/// Convert a repository-relative `Path` into a lossless git-style `/`-joined
/// byte path by iterating `Path::components`.
fn rel_path_to_bstring(rel: &Path) -> Option<BString> {
    let mut out = BString::default();
    for comp in rel.components() {
        let Component::Normal(part) = comp else {
            continue;
        };
        let bytes = gix::path::os_str_into_bstr(part).ok()?;
        if !out.is_empty() {
            out.push(b'/');
        }
        out.extend_from_slice(bytes.as_ref());
    }
    (!out.is_empty()).then_some(out)
}

/// Check whether `rel` (a repository-relative path) is ignored by `repo_root`'s
/// git exclude rules (`.gitignore`, `.git/info/exclude`, and global excludes).
///
/// Ancestor directories are checked with `Mode::DIR` before the entry itself to
/// match git's directory-pruning semantics. Tracked files in the index remain
/// relevant even when matched by an ignore rule. Returns `false` if `repo_root`
/// cannot be opened as a git repository so non-git paths fail open.
fn is_git_ignored(repo_root: &Path, rel: &Path, is_dir: bool) -> bool {
    let Ok(repo) = gix::open(repo_root) else {
        return false;
    };
    let Some(worktree) = repo.worktree() else {
        return false;
    };
    let Ok(mut stack) = worktree.excludes(None) else {
        return false;
    };

    let mut parts = rel.components().filter_map(|comp| match comp {
        Component::Normal(part) => Some(part),
        _ => None,
    });
    let Some(first) = parts.next() else {
        return false;
    };

    let mut prefix = BString::default();
    let mut excluded = false;
    let mut cur = first;
    loop {
        let Ok(bytes) = gix::path::os_str_into_bstr(cur) else {
            return false;
        };
        if !prefix.is_empty() {
            prefix.push(b'/');
        }
        prefix.extend_from_slice(bytes.as_ref());

        let next = parts.next();
        if !excluded {
            let entry_is_dir = next.is_some() || is_dir;
            let mode = entry_is_dir.then_some(gix::index::entry::Mode::DIR);
            if stack
                .at_entry(prefix.as_bstr(), mode)
                .is_ok_and(|platform| platform.excluded_kind().is_some())
            {
                excluded = true;
            }
        }
        match next {
            Some(next_part) => cur = next_part,
            None => break,
        }
    }

    if !excluded {
        return false;
    }

    // Tracked files force-added to the index still affect diffs even if an
    // ignore rule matches them.
    if !is_dir
        && repo
            .index_or_empty()
            .ok()
            .is_some_and(|idx| idx.entry_by_path(prefix.as_bstr()).is_some())
    {
        return false;
    }

    true
}

/// Check whether a path modified on disk is relevant to working tree diffs.
#[must_use]
pub fn is_relevant_repo_path(path: &Path, repo_root: &Path) -> bool {
    let Ok(rel) = path.strip_prefix(repo_root) else {
        return false;
    };
    let Some(Component::Normal(first)) = rel.components().next() else {
        return false;
    };

    // Git internal metadata handling:
    if first == ".git" {
        return rel
            .strip_prefix(".git")
            .is_ok_and(is_relevant_git_dir_entry);
    }

    // Respect `.gitignore`, `.git/info/exclude`, and global git excludes:
    !is_git_ignored(repo_root, rel, path.is_dir())
}

/// Check whether `path` modified on disk points to the review notes database
/// file.
#[must_use]
pub fn is_notes_path(path: &Path, notes_path: &Path) -> bool {
    if path == notes_path {
        return true;
    }
    if let (Ok(c1), Ok(c2)) = (path.canonicalize(), notes_path.canonicalize())
        && c1 == c2
    {
        return true;
    }
    if let (Some(n1), Some(n2)) = (path.file_name(), notes_path.file_name())
        && n1 == n2
        && let (Some(p1), Some(p2)) = (path.parent(), notes_path.parent())
    {
        if p1 == p2 {
            return true;
        }
        if let (Ok(cp1), Ok(cp2)) = (p1.canonicalize(), p2.canonicalize())
            && cp1 == cp2
        {
            return true;
        }
    }
    false
}

/// Classification of a single raw filesystem mutation event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FsChange {
    /// Working tree file mutation (path relative to repo root).
    File(String),
    /// Repository-level metadata change (.git/index, .git/HEAD, refs).
    Global,
    /// Review notes database file mutation.
    Notes,
}

/// Classify a path modification into a working tree file change or global git
/// metadata change.
#[must_use]
pub fn classify_repo_path(path: &Path, repo_root: &Path) -> Option<FsChange> {
    if !is_relevant_repo_path(path, repo_root) {
        return None;
    }
    let rel = path.strip_prefix(repo_root).ok()?;
    if matches!(rel.components().next(), Some(Component::Normal(first)) if first == ".git") {
        return Some(FsChange::Global);
    }
    // Non-UTF-8 paths cannot be represented losslessly as UTF-8 pathspecs, so
    // escalate to a repository-level reload rather than dropping them.
    let rel_str = rel_path_to_bstring(rel).and_then(|bytes| String::from_utf8(bytes.into()).ok());
    Some(match rel_str {
        Some(path) => FsChange::File(path),
        None => FsChange::Global,
    })
}

/// Resolved git metadata directories for a repository or submodule.
///
/// In a normal repository or submodule, `git_dir` and `common_dir` are the same
/// directory (`common_dir` is `None`). In a linked worktree, `git_dir` holds
/// worktree-local state (`HEAD`, `index`, merge/cherry-pick/revert heads) while
/// `common_dir` holds shared references (`refs/**`, `packed-refs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GitDirWatch {
    /// Per-worktree git metadata directory (`repo.git_dir()`).
    pub(crate) git_dir: PathBuf,
    /// Shared git metadata directory (`repo.common_dir()`), when distinct from
    /// `git_dir`.
    pub(crate) common_dir: Option<PathBuf>,
}

impl GitDirWatch {
    /// Resolve `git_dir` and (when distinct) `common_dir` from a `gix`
    /// repository.
    fn from_repo(repo: &gix::Repository) -> Self {
        let raw_git_dir = repo.git_dir().to_path_buf();
        let git_dir = raw_git_dir.canonicalize().unwrap_or(raw_git_dir);
        let raw_common = repo.common_dir().to_path_buf();
        let common = raw_common.canonicalize().unwrap_or(raw_common);
        let common_dir = (common != git_dir).then_some(common);
        Self {
            git_dir,
            common_dir,
        }
    }

    /// Watch diff-relevant metadata directories without watching the object
    /// store.
    fn watch(&self, watcher: &mut RecommendedWatcher) {
        watch_git_dir(watcher, &self.git_dir);
        if let Some(ref common_dir) = self.common_dir {
            watch_git_dir(watcher, common_dir);
        }
    }

    /// Check whether `path` falls inside this repository's git metadata
    /// directories. Returns `Some(true)` for diff-relevant entries,
    /// `Some(false)` for irrelevant entries (objects, logs, or main-worktree
    /// private state in a shared `common_dir`), and `None` if `path` is outside
    /// these directories.
    pub(crate) fn classify_path(&self, path: &Path) -> Option<bool> {
        if let Ok(rel) = path.strip_prefix(&self.git_dir) {
            return Some(is_relevant_git_dir_entry(rel));
        }
        if let Some(ref common_dir) = self.common_dir
            && let Ok(rel) = path.strip_prefix(common_dir)
        {
            return Some(is_relevant_common_dir_entry(rel));
        }
        None
    }
}

/// Discovered git submodule paths watched alongside the superproject.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SubmoduleWatch {
    /// Normalized repository-relative gitlink path (e.g. `tests/golden`).
    pub(crate) rela_path: String,
    /// Absolute path to the submodule's working tree under `repo_root`.
    pub(crate) work_dir: PathBuf,
    /// Resolved git metadata directories for the submodule, when initialized.
    pub(crate) git: Option<GitDirWatch>,
}

/// Discover the repository's resolved git/common directories and configured
/// submodules under `repo_root`.
fn discover_repo_layout(repo_root: &Path) -> (Option<GitDirWatch>, Vec<SubmoduleWatch>) {
    let Ok(repo) = gix::open(repo_root) else {
        return (None, Vec::new());
    };
    let repo_git = Some(GitDirWatch::from_repo(&repo));
    let Ok(Some(submodules)) = repo.submodules() else {
        return (repo_git, Vec::new());
    };
    let mut out = Vec::new();
    for sm in submodules {
        let Ok(raw_path) = sm.path() else {
            continue;
        };
        let Ok(rel_path) = gix::path::from_bstr(raw_path.as_bstr()) else {
            continue;
        };
        let Some(rela_path) =
            rel_path_to_bstring(&rel_path).and_then(|bytes| String::from_utf8(bytes.into()).ok())
        else {
            continue;
        };
        let work_dir = repo_root.join(rel_path.as_ref());
        let git = sm
            .open()
            .ok()
            .flatten()
            .map(|sub_repo| GitDirWatch::from_repo(&sub_repo));
        out.push(SubmoduleWatch {
            rela_path,
            work_dir,
            git,
        });
    }
    (repo_git, out)
}

/// Result of matching a filesystem path against discovered submodules.
enum SubmoduleHit {
    /// Path falls inside a submodule's git metadata directory;
    /// `Some(rela_path)` when the entry can affect diff state, `None` when
    /// irrelevant (objects, logs, etc.).
    GitDir(Option<String>),
    /// Path falls inside a submodule's working tree; `Some(rela_path)` when
    /// relevant, `None` for the submodule root, `.git`, or gitignored entries.
    WorkDir(Option<String>),
}

/// Match `path` against discovered submodules, checking git metadata
/// directories before working trees because old-style submodules place `.git/`
/// directly inside their working tree.
fn match_submodule_path(
    path: &Path,
    is_dir: bool,
    submodules: &[SubmoduleWatch],
) -> Option<SubmoduleHit> {
    for sm in submodules {
        if let Some(ref git) = sm.git
            && let Some(relevant) = git.classify_path(path)
        {
            let hit = relevant.then(|| sm.rela_path.clone());
            return Some(SubmoduleHit::GitDir(hit));
        }
    }

    for sm in submodules {
        if let Ok(rel) = path.strip_prefix(&sm.work_dir) {
            let hit = match rel.components().next() {
                Some(Component::Normal(first))
                    if first != ".git" && !is_git_ignored(&sm.work_dir, rel, is_dir) =>
                {
                    Some(sm.rela_path.clone())
                }
                _ => None,
            };
            return Some(SubmoduleHit::WorkDir(hit));
        }
    }

    None
}

/// Classify a path modification into a working tree file change or global git
/// metadata change, collapsing mutations inside any submodule worktree or
/// submodule git metadata directory into the submodule's gitlink path and
/// recognizing resolved `git_dir` / `common_dir` paths (including linked
/// worktrees and standalone submodules).
pub(crate) fn classify_repo_path_with_submodules(
    path: &Path,
    repo_root: &Path,
    repo_git: Option<&GitDirWatch>,
    submodules: &[SubmoduleWatch],
) -> Option<FsChange> {
    // Check submodules before `repo_git` because modern submodule gitdirs live
    // under `<superproject>/.git/modules/...`.
    if let Some(hit) = match_submodule_path(path, path.is_dir(), submodules) {
        return match hit {
            SubmoduleHit::GitDir(rela) | SubmoduleHit::WorkDir(rela) => rela.map(FsChange::File),
        };
    }

    if let Some(relevant) = repo_git.and_then(|git| git.classify_path(path)) {
        return relevant.then_some(FsChange::Global);
    }

    classify_repo_path(path, repo_root)
}

/// Classify a newly created or moved-in directory into whether it needs a new
/// watch registration and which `FsChange` to emit.
pub(crate) fn classify_created_dir(
    path: &Path,
    repo_root: Option<&Path>,
    repo_git: Option<&GitDirWatch>,
    submodules: &[SubmoduleWatch],
) -> Option<(bool, FsChange)> {
    if let Some(hit) = match_submodule_path(path, true, submodules) {
        return match hit {
            SubmoduleHit::GitDir(rela) => rela.map(|p| (false, FsChange::File(p))),
            SubmoduleHit::WorkDir(rela) => rela.map(|p| (true, FsChange::File(p))),
        };
    }

    if let Some(relevant) = repo_git.and_then(|git| git.classify_path(path)) {
        return relevant.then_some((false, FsChange::Global));
    }

    if let Some(root) = repo_root
        && let Ok(rel) = path.strip_prefix(root)
        && matches!(
            rel.components().next(),
            Some(Component::Normal(first)) if first != ".git"
        )
        && is_git_ignored(root, rel, true)
    {
        return None;
    }

    Some((true, FsChange::Global))
}

/// Sub-classification of diff-related reloads in a consolidated event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FsDiffEvent {
    /// Changes localized to specific working tree source paths (relative to
    /// repo root).
    Paths(Vec<String>),
    /// Repository-level metadata change requiring global reload (.git/index,
    /// .git/HEAD, refs).
    Global,
}

/// Consolidated, debounced event ready for execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FsEvent {
    /// Changes localized to specific working tree source paths (relative to
    /// repo root).
    Paths(Vec<String>),
    /// Repository-level metadata change requiring global reload (.git/index,
    /// .git/HEAD, refs).
    Global,
    /// Review notes database file modified on disk.
    Notes,
    /// Both diff files and review notes changed within the quiet window.
    DiffAndNotes { diff: FsDiffEvent },
}

/// Collector that aggregates and debounces incoming `FsChange` events over a
/// quiet window.
#[derive(Debug, Default)]
pub struct FsChangeCollector {
    pub pending_files: HashSet<String>,
    pub pending_global: bool,
    pub pending_notes: bool,
    pub last_activity: Option<Instant>,
}

impl FsChangeCollector {
    /// Create a new, empty change collector.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record an incoming filesystem change and refresh the activity timestamp.
    pub fn record(&mut self, change: FsChange, now: Instant) {
        self.last_activity = Some(now);
        match change {
            FsChange::Global => self.pending_global = true,
            FsChange::File(path) => {
                self.pending_files.insert(path);
            }
            FsChange::Notes => {
                self.pending_notes = true;
            }
        }
    }

    /// Check if the quiet window has elapsed and return the consolidated event
    /// to execute.
    pub fn take_debounced(&mut self, now: Instant, quiet_window: Duration) -> Option<FsEvent> {
        let last = self.last_activity?;
        if now.duration_since(last) < quiet_window {
            return None;
        }

        self.last_activity = None;
        let notes = std::mem::take(&mut self.pending_notes);

        let diff = if self.pending_global {
            self.pending_global = false;
            self.pending_files.clear();
            Some(FsDiffEvent::Global)
        } else if !self.pending_files.is_empty() {
            let files = std::mem::take(&mut self.pending_files);
            Some(FsDiffEvent::Paths(files.into_iter().collect()))
        } else {
            None
        };

        match (diff, notes) {
            (Some(diff), true) => Some(FsEvent::DiffAndNotes { diff }),
            (Some(FsDiffEvent::Global), false) => Some(FsEvent::Global),
            (Some(FsDiffEvent::Paths(paths)), false) => Some(FsEvent::Paths(paths)),
            (None, true) => Some(FsEvent::Notes),
            (None, false) => None,
        }
    }
}

/// Directories under `repo_root`, starting at `start`, that can hold diffable
/// content.
///
/// Git's own ignore rules decide what to prune: a tree whose events
/// [`classify_repo_path`] discards anyway (build output, dependency caches,
/// anything matched by `.gitignore`, `.git/info/exclude`, or the global
/// ignore file) is never registered, which is what keeps registration
/// proportional to the source tree instead of to every cache on disk. When the
/// ignore data cannot be read the whole tree is returned: slower, but never a
/// missing directory.
fn watchable_dirs(repo_root: &Path, start: &Path) -> Vec<PathBuf> {
    watchable_dirs_excluding(repo_root, start, &[])
}

/// Like [`watchable_dirs`], stopping descent at any directory in `skip_roots`
/// (used to avoid double-walking submodule trees whose own ignore rules apply).
fn watchable_dirs_excluding(
    repo_root: &Path,
    start: &Path,
    skip_roots: &[PathBuf],
) -> Vec<PathBuf> {
    let mut dirs = vec![start.to_path_buf()];
    let filtered = gix::open(repo_root).ok().is_some_and(|repo| {
        let Some(worktree) = repo.worktree() else {
            return false;
        };
        let Ok(mut stack) = worktree.excludes(None) else {
            return false;
        };
        collect_dirs(repo_root, start, skip_roots, &mut stack, &mut dirs);
        true
    });
    if !filtered {
        collect_unfiltered(start, skip_roots, &mut dirs);
    }
    dirs.sort();
    dirs.dedup();
    dirs
}

/// Walk `dir`, appending every descendant directory that git does not exclude.
fn collect_dirs(
    repo_root: &Path,
    dir: &Path,
    skip_roots: &[PathBuf],
    stack: &mut gix::AttributeStack<'_>,
    out: &mut Vec<PathBuf>,
) {
    for path in child_dirs(dir) {
        if skip_roots.contains(&path) {
            continue;
        }
        let Ok(rel) = path.strip_prefix(repo_root) else {
            continue;
        };
        let Some(rel_bstr) = rel_path_to_bstring(rel) else {
            continue;
        };
        let ignored = stack
            .at_entry(rel_bstr.as_bstr(), Some(gix::index::entry::Mode::DIR))
            .is_ok_and(|platform| platform.excluded_kind().is_some());
        if ignored {
            continue;
        }
        out.push(path.clone());
        collect_dirs(repo_root, &path, skip_roots, stack, out);
    }
}

/// Walk `dir`, appending every descendant directory.
fn collect_unfiltered(dir: &Path, skip_roots: &[PathBuf], out: &mut Vec<PathBuf>) {
    for path in child_dirs(dir) {
        if skip_roots.contains(&path) {
            continue;
        }
        out.push(path.clone());
        collect_unfiltered(&path, skip_roots, out);
    }
}

/// Child directories of `dir`, excluding the git metadata directory.
fn child_dirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| entry.file_name() != ".git")
        .map(|entry| entry.path())
        .collect()
}

/// Watch the diff-relevant metadata of a git directory (`HEAD`, `index`,
/// `packed-refs`, and `refs/**`), without watching its object store.
fn watch_git_dir(watcher: &mut RecommendedWatcher, git_dir: &Path) {
    if git_dir.is_dir() {
        let _ = watcher.watch(git_dir, RecursiveMode::NonRecursive);
        let refs = git_dir.join("refs");
        if refs.is_dir() {
            let _ = watcher.watch(&refs, RecursiveMode::Recursive);
        }
    }
}

/// Filesystem repository watcher that triggers notifications on relevant file
/// mutations.
pub struct RepoWatcher {
    stop: mpsc::Sender<()>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for RepoWatcher {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl RepoWatcher {
    /// Spawn a background filesystem watcher on `repo_root` that sends
    /// classified changes to `tx`.
    pub fn spawn(repo_root: PathBuf, tx: mpsc::Sender<FsChange>) -> Result<Self, notify::Error> {
        Self::spawn_with_notes(Some(repo_root), None, tx)
    }

    /// Spawn a background filesystem watcher on optional `repo_root` and
    /// optional `notes_path` that sends classified changes to `tx`.
    ///
    /// Registration watches the source tree directory by directory, pruned by
    /// git's ignore rules. A watch that covers only its own directory needs
    /// upkeep, so a directory created or moved into the tree is handed to a
    /// maintenance thread that registers it, and the mutation is also reported
    /// as a repository-level change so anything written into it before its
    /// watch existed is picked up
    /// (`test_repo_watcher_watches_directories_created_after_spawn`,
    /// `test_repo_watcher_watches_directories_moved_into_the_tree`).
    pub fn spawn_with_notes(
        repo_root: Option<PathBuf>,
        notes_path: Option<PathBuf>,
        tx: mpsc::Sender<FsChange>,
    ) -> Result<Self, notify::Error> {
        let (directory_requests, directory_rx) = mpsc::channel::<PathBuf>();
        let (stop, stop_rx) = mpsc::channel::<()>();
        let (repo_git, submodules) = repo_root
            .as_deref()
            .filter(|root| root.exists())
            .map(discover_repo_layout)
            .unwrap_or_default();
        let registration = directory_requests.clone();
        let root_for_filter = repo_root.clone();
        let repo_git_for_filter = repo_git.clone();
        let notes_for_filter = notes_path.clone();
        let submodules_for_filter = submodules.clone();

        let event_handler = move |res: Result<Event, notify::Error>| {
            let Ok(event) = res else {
                return;
            };
            if !is_mutation_event(&event.kind) {
                return;
            }
            for p in &event.paths {
                if let Some(ref np) = notes_for_filter
                    && is_notes_path(p, np)
                {
                    let _ = tx.send(FsChange::Notes);
                    continue;
                }
                // A directory that appears in the tree needs a watch of its
                // own. The accompanying change covers whatever was written into
                // it before that watch existed.
                if p.is_dir()
                    && matches!(
                        event.kind,
                        EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(_))
                    )
                {
                    if let Some((register, change)) = classify_created_dir(
                        p,
                        root_for_filter.as_deref(),
                        repo_git_for_filter.as_ref(),
                        &submodules_for_filter,
                    ) {
                        if register {
                            let _ = registration.send(p.clone());
                        }
                        let _ = tx.send(change);
                    }
                    continue;
                }
                if let Some(ref root) = root_for_filter
                    && let Some(change) = classify_repo_path_with_submodules(
                        p,
                        root,
                        repo_git_for_filter.as_ref(),
                        &submodules_for_filter,
                    )
                {
                    let _ = tx.send(change);
                }
            }
        };

        let mut watcher = RecommendedWatcher::new(event_handler, Config::default())?;

        if let Some(ref root) = repo_root
            && root.exists()
        {
            let skip_roots: Vec<PathBuf> =
                submodules.iter().map(|sm| sm.work_dir.clone()).collect();
            let mut dirs = watchable_dirs_excluding(root, root, &skip_roots);
            for sm in &submodules {
                if sm.work_dir.is_dir() {
                    dirs.extend(watchable_dirs(&sm.work_dir, &sm.work_dir));
                }
            }
            dirs.sort();
            dirs.dedup();
            for dir in dirs {
                let _ = watcher.watch(&dir, RecursiveMode::NonRecursive);
            }
            // Only the git metadata that can change the diff is watched: the
            // object store below it never is.
            if let Some(ref git) = repo_git {
                git.watch(&mut watcher);
            }
            for sm in &submodules {
                if let Some(ref git) = sm.git {
                    git.watch(&mut watcher);
                }
            }
        }

        if let Some(ref np) = notes_path {
            if let Some(parent) = np.parent() {
                let _ = std::fs::create_dir_all(parent);
                if parent.exists() {
                    let _ = watcher.watch(parent, RecursiveMode::NonRecursive);
                } else if np.exists() {
                    let _ = watcher.watch(np, RecursiveMode::NonRecursive);
                }
            } else if np.exists() {
                let _ = watcher.watch(np, RecursiveMode::NonRecursive);
            }
        }

        let root_for_thread = repo_root.clone();
        let submodule_work_dirs: Vec<PathBuf> =
            submodules.into_iter().map(|sm| sm.work_dir).collect();
        let thread = std::thread::spawn(move || {
            let mut watcher = watcher;
            loop {
                if stop_rx.try_recv().is_ok() {
                    break;
                }
                match directory_rx.recv_timeout(Duration::from_millis(20)) {
                    Ok(dir) => {
                        let dirs = if let Some(sm_root) =
                            submodule_work_dirs.iter().find(|sm| dir.starts_with(sm))
                        {
                            watchable_dirs(sm_root, &dir)
                        } else {
                            match root_for_thread {
                                Some(ref root) if dir.starts_with(root) => {
                                    watchable_dirs(root, &dir)
                                }
                                _ => vec![dir],
                            }
                        };
                        for dir in dirs {
                            let _ = watcher.watch(&dir, RecursiveMode::NonRecursive);
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        });

        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }
}

#[cfg(test)]
mod tests;
