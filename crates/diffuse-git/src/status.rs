//! Git working tree status, directory traversal (dirwalk), and whitespace
//! reconciliation.

use std::{
    collections::BTreeSet,
    fs,
    ops::ControlFlow,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

pub use diffuse_parse::pathspec::pathspecs_match;
use diffuse_parse::pathspec::{
    pathspec_clean, pathspec_is_glob, pathspec_literal_prefix, pathspec_strip_exclude,
};
use gix::bstr::{BString, ByteSlice};

use crate::{GitCompare, GitError, Repository, objects::peel_to_tree, path::rel_path_to_bstring};

/// Canonical 8,000-byte null-byte binary check matching Git and Gitoxide.
pub fn is_binary_buf(buf: &[u8]) -> bool {
    let check = &buf[..buf.len().min(8000)];
    check.contains(&0)
}

/// Completion candidates for git pathspecs scoped to a [`GitCompare`],
/// partitioned into changed files (highest priority) and unchanged files that
/// still exist in the target's tree(s) or working tree.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PathspecCandidates {
    /// Repository-relative paths modified, added, deleted, or renamed in the
    /// target, sorted lexicographically.
    pub changed: Vec<BString>,
    /// Repository-relative paths that exist in the target's tree(s) (or index
    /// for working-tree / staged reviews) and are not in [`Self::changed`],
    /// sorted lexicographically.
    pub unchanged: Vec<BString>,
}

/// Result of untracked file discovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UntrackedOutput {
    /// Discovered untracked files formatted as synthetic
    /// [`diffuse_parse::DiffFile`]s.
    pub files: Vec<diffuse_parse::DiffFile>,
    /// Repository-relative paths of untracked files skipped due to binary
    /// content.
    pub skipped_binary: Vec<String>,
}

/// Status of a file relative to index, worktree, or commit tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitFileStatus {
    /// Repository-relative path of the file (new path for additions/renames).
    pub path: String,
    /// Previous path if renamed.
    pub old_path: Option<String>,
    /// High-level file status.
    pub status: diffuse_parse::FileStatus,
    /// Whether the file is classified as binary.
    pub is_binary: bool,
    /// Mode on old side (octal string, e.g. "100644").
    pub old_mode: Option<String>,
    /// Mode on new side (octal string, e.g. "100755").
    pub new_mode: Option<String>,
    /// Git object ID on the old side, when already known from tree/index diff.
    pub old_id: Option<gix::ObjectId>,
    /// Git object ID on the new side, when already known from tree/index diff.
    pub new_id: Option<gix::ObjectId>,
    /// Whether a submodule entry (`160000`) has dirty worktree/index changes.
    pub submodule_dirty: bool,
}

impl GitFileStatus {
    /// Convert this status item into a canonical [`diffuse_parse::DiffFile`].
    pub fn to_diff_file(&self) -> diffuse_parse::DiffFile {
        let mut f = diffuse_parse::DiffFile::new(&self.path);
        f.old_path = self.old_path.clone();
        f.status = self.status;
        f.is_binary = self.is_binary;
        f.old_mode = self.old_mode.clone();
        f.new_mode = self.new_mode.clone();
        f.has_file_headers = true;
        f
    }
}

impl Repository {
    /// The root path of the working directory, returning an error if bare.
    pub fn root_path(&self) -> Result<&Path, GitError> {
        self.work_dir().ok_or_else(|| {
            GitError::OperationFailed("repository has no working directory".to_string())
        })
    }

    /// Discover untracked repository-relative file paths matching optional
    /// `pathspecs`.
    ///
    /// Respects `.gitignore` rules hierarchically, `.git/info/exclude`, and
    /// global gitignore.
    pub fn untracked_paths(&self, pathspecs: &[String]) -> Result<Vec<PathBuf>, GitError> {
        let index = self.inner.index_or_empty()?;
        let should_interrupt = AtomicBool::new(false);
        let options = self
            .inner
            .dirwalk_options()?
            .emit_untracked(gix::dir::walk::EmissionMode::Matching);

        let mut collect = gix::dir::walk::delegate::Collect::default();
        let prefilter = gix_prefilter_pathspecs(pathspecs);
        let patterns: Vec<&gix::bstr::BStr> = prefilter.iter().map(|p| p.as_bstr()).collect();

        self.inner
            .dirwalk(&index, patterns, &should_interrupt, options, &mut collect)?;

        let mut untracked = Vec::new();
        for (entry, _) in collect.into_entries_by_path() {
            if entry.status == gix::dir::entry::Status::Untracked
                && entry.disk_kind.map(|k| !k.is_dir()).unwrap_or(true)
            {
                let Ok(rel_path) = gix::path::from_bstr(entry.rela_path.as_bstr()) else {
                    continue;
                };
                let matches = pathspecs.is_empty()
                    || entry
                        .rela_path
                        .to_str()
                        .is_ok_and(|rel| pathspecs_match(rel, pathspecs));
                if matches {
                    untracked.push(rel_path.into_owned());
                }
            }
        }
        Ok(untracked)
    }

    /// Discover untracked files and synthesize [`diffuse_parse::DiffFile`]
    /// records for text files, separating binary files into
    /// `skipped_binary`.
    pub fn untracked_files(&self, pathspecs: &[String]) -> Result<UntrackedOutput, GitError> {
        let paths = self.untracked_paths(pathspecs)?;
        let workdir = self.root_path()?;
        let mut files = Vec::new();
        let mut skipped_binary = Vec::new();

        for rel_buf in paths {
            let abs_path = workdir.join(&rel_buf);
            let rel_str = rel_path_to_bstring(&rel_buf)
                .map(|b| String::from_utf8_lossy(b.as_ref()).into_owned())
                .unwrap_or_else(|| rel_buf.to_string_lossy().into_owned());

            let bytes = match fs::read(&abs_path) {
                Ok(b) => b,
                Err(_) => continue,
            };

            // Detect binary via 8,000-byte null check
            if is_binary_buf(&bytes) {
                skipped_binary.push(rel_str);
                continue;
            }

            let text = match String::from_utf8(bytes) {
                Ok(t) => t,
                Err(_) => {
                    skipped_binary.push(rel_str);
                    continue;
                }
            };

            let line_count = text.lines().count();
            let mut synthetic_diff = format!(
                "diff --git a/{rel_str} b/{rel_str}\nuntracked file mode 100644\n--- /dev/null\n+++ b/{rel_str}\n"
            );
            if line_count > 0 {
                synthetic_diff.push_str(&format!("@@ -0,0 +1,{line_count} @@\n"));
                for line in text.lines() {
                    synthetic_diff.push('+');
                    synthetic_diff.push_str(line);
                    synthetic_diff.push('\n');
                }
            }

            let mut parsed = diffuse_parse::parse_diff(&synthetic_diff)
                .expect("synthetic untracked diff is hunk-count exact by construction");
            for f in &mut parsed {
                f.status = diffuse_parse::FileStatus::Untracked;
                f.new_bytes = Some(text.len());
            }
            files.extend(parsed);
        }

        Ok(UntrackedOutput {
            files,
            skipped_binary,
        })
    }

    /// Query high-level file status entries for a given [`GitCompare`] and
    /// pathspec filter.
    pub fn file_statuses(
        &self,
        compare: &GitCompare,
        pathspecs: &[String],
    ) -> Result<Vec<GitFileStatus>, GitError> {
        match compare {
            GitCompare::Range { range, .. } => {
                self.status_commit_range(&range.0, &range.1, pathspecs)
            }
            GitCompare::Staged => self.status_staged(pathspecs),
            GitCompare::Worktree | GitCompare::RevToWorktree { .. } => {
                self.status_unstaged(pathspecs)
            }
        }
    }

    /// Return whether a positive literal pathspec (file or directory) exists in
    /// the active `compare` target (endpoint tree(s), staged index, or working
    /// tree).
    #[must_use]
    pub fn pathspec_exists(&self, compare: &GitCompare, raw_pathspec: &str) -> bool {
        let clean = pathspec_clean(raw_pathspec);
        if clean.is_empty() || clean == "." {
            return true;
        }
        let tree_has_path = |rev: &str| -> bool {
            let Ok(oid) = self.inner.rev_parse_single(rev.trim()) else {
                return false;
            };
            let Some(tree) = peel_to_tree(&self.inner, oid.detach()) else {
                return false;
            };
            tree.lookup_entry_by_path(&clean).ok().flatten().is_some()
        };
        let index_has_path = || -> bool {
            let Ok(index) = self.inner.index_or_empty() else {
                return false;
            };
            let clean_bytes = clean.as_bytes();
            let dir_prefix = format!("{clean}/");
            let dir_prefix_bytes = dir_prefix.as_bytes();
            index.entries().iter().any(|entry| {
                let p = entry.path(&index).as_bytes();
                p == clean_bytes || p.starts_with(dir_prefix_bytes)
            })
        };

        match compare {
            GitCompare::Range { range, .. } => tree_has_path(&range.1) || tree_has_path(&range.0),
            GitCompare::Staged => index_has_path() || tree_has_path("HEAD"),
            GitCompare::Worktree => {
                let on_disk = self
                    .work_dir()
                    .is_some_and(|work_dir| work_dir.join(&clean).exists());
                on_disk || index_has_path() || tree_has_path("HEAD")
            }
            GitCompare::RevToWorktree { base } => {
                let on_disk = self
                    .work_dir()
                    .is_some_and(|work_dir| work_dir.join(&clean).exists());
                on_disk || tree_has_path(base) || index_has_path() || tree_has_path("HEAD")
            }
        }
    }

    /// List pathspec completion candidates for a [`GitCompare`]: files changed
    /// in the comparison come first in [`PathspecCandidates::changed`],
    /// followed by unchanged files that exist in the comparison's tree(s) (or
    /// index/HEAD for working-tree and staged reviews).
    ///
    /// For commit-to-commit ranges (`a..b`, `c^!`, etc.), local working-tree
    /// files that do not exist in either endpoint tree are excluded.
    pub fn pathspec_candidates(
        &self,
        compare: &GitCompare,
    ) -> Result<PathspecCandidates, GitError> {
        let mut changed = BTreeSet::new();
        let mut all = BTreeSet::new();

        match compare {
            GitCompare::Range { range, .. } => {
                let old_id = self.inner.rev_parse_single(range.0.trim())?.detach();
                let new_id = self.inner.rev_parse_single(range.1.trim())?.detach();
                let old_tree = peel_to_tree(&self.inner, old_id).ok_or_else(|| {
                    GitError::InvalidRef(format!("failed to peel {} to tree", range.0))
                })?;
                let new_tree = peel_to_tree(&self.inner, new_id).ok_or_else(|| {
                    GitError::InvalidRef(format!("failed to peel {} to tree", range.1))
                })?;

                collect_tree_diff_paths(&self.inner, &old_tree, &new_tree, &mut changed)?;
                collect_tree_file_paths(&old_tree, &mut all);
                collect_tree_file_paths(&new_tree, &mut all);
            }
            GitCompare::Staged => {
                for st in self.status_staged(&[])? {
                    changed.insert(BString::from(st.path));
                    if let Some(old) = st.old_path {
                        changed.insert(BString::from(old));
                    }
                }
                if let Ok(head_id) = self.inner.head_tree_id()
                    && let Some(head_tree) = peel_to_tree(&self.inner, head_id.detach())
                {
                    collect_tree_file_paths(&head_tree, &mut all);
                }
                collect_index_file_paths(&self.inner, &mut all);
            }
            GitCompare::Worktree | GitCompare::RevToWorktree { .. } => {
                if let GitCompare::RevToWorktree { base } = compare
                    && let Ok(oid) = self.inner.rev_parse_single(base.trim())
                    && let Some(base_tree) = peel_to_tree(&self.inner, oid.detach())
                {
                    collect_tree_file_paths(&base_tree, &mut all);
                    if let Ok(head_id) = self.inner.head_tree_id()
                        && let Some(head_tree) = peel_to_tree(&self.inner, head_id.detach())
                    {
                        let _ = collect_tree_diff_paths(
                            &self.inner,
                            &base_tree,
                            &head_tree,
                            &mut changed,
                        );
                    }
                    if let Ok(staged) = self.status_staged(&[]) {
                        for st in staged {
                            changed.insert(BString::from(st.path));
                            if let Some(old) = st.old_path {
                                changed.insert(BString::from(old));
                            }
                        }
                    }
                } else if let Ok(head_id) = self.inner.head_tree_id()
                    && let Some(head_tree) = peel_to_tree(&self.inner, head_id.detach())
                {
                    collect_tree_file_paths(&head_tree, &mut all);
                }

                for st in self.status_unstaged(&[])? {
                    changed.insert(BString::from(st.path));
                    if let Some(old) = st.old_path {
                        changed.insert(BString::from(old));
                    }
                }
                if let Ok(untracked) = self.untracked_paths(&[]) {
                    for p in untracked {
                        if let Some(rel_bstr) = rel_path_to_bstring(&p) {
                            changed.insert(rel_bstr);
                        }
                    }
                }
                collect_index_file_paths(&self.inner, &mut all);
            }
        }

        let unchanged = all.into_iter().filter(|p| !changed.contains(p)).collect();
        Ok(PathspecCandidates {
            changed: changed.into_iter().collect(),
            unchanged,
        })
    }

    /// Diff two historical commits or refspecs and report file modifications,
    /// additions, deletions, and renames.
    pub fn status_commit_range(
        &self,
        old_rev: &str,
        new_rev: &str,
        pathspecs: &[String],
    ) -> Result<Vec<GitFileStatus>, GitError> {
        let old_id = self.inner.rev_parse_single(old_rev.trim())?.detach();
        let new_id = self.inner.rev_parse_single(new_rev.trim())?.detach();

        let old_tree = peel_to_tree(&self.inner, old_id)
            .ok_or_else(|| GitError::InvalidRef(format!("failed to peel {old_rev} to tree")))?;
        let new_tree = peel_to_tree(&self.inner, new_id)
            .ok_or_else(|| GitError::InvalidRef(format!("failed to peel {new_rev} to tree")))?;

        let (configured_rewrites, is_configured) =
            gix::diff::new_rewrites(&self.inner.config_snapshot(), true).unwrap_or((None, false));
        let rewrites = if is_configured {
            configured_rewrites
        } else {
            Some(gix::diff::Rewrites::default())
        };

        // Delegate copy-tracking configurations to gix directly; standard
        // rename tracking (or disabled rewrites) uses the parallel pruned
        // resolver over raw tree-diff changes.
        if rewrites.as_ref().is_some_and(|rw| rw.copies.is_some()) {
            let changes = self.inner.diff_tree_to_tree(
                Some(&old_tree),
                Some(&new_tree),
                Some(gix::diff::Options::default().with_rewrites(rewrites)),
            )?;
            return Ok(collect_tree_changes(changes, pathspecs));
        }

        let raw_changes = self.inner.diff_tree_to_tree(
            Some(&old_tree),
            Some(&new_tree),
            Some(gix::diff::Options::default()),
        )?;

        Ok(crate::rename::resolve_tree_changes_with_renames(
            &self.inner,
            raw_changes,
            rewrites,
            pathspecs,
        ))
    }

    /// Open the Git index fresh from disk (falling back to an empty in-memory
    /// index when `.git/index` does not yet exist). Avoids `gix`'s mtime-cached
    /// `index_or_empty()`, which can return a stale snapshot if the index was
    /// rewritten within the same filesystem timestamp tick.
    fn open_fresh_index(&self) -> Result<gix::index::File, GitError> {
        match self.inner.open_index() {
            Ok(index) => Ok(index),
            Err(_) if !self.inner.index_path().exists() => {
                let state = gix::index::State::new(self.inner.object_hash());
                Ok(gix::index::File::from_state(state, self.inner.index_path()))
            }
            Err(e) => Err(GitError::OperationFailed(format!(
                "failed to open git index: {e}"
            ))),
        }
    }

    /// Query staged changes comparing `HEAD^{tree}` to the current index.
    pub fn status_staged(&self, pathspecs: &[String]) -> Result<Vec<GitFileStatus>, GitError> {
        let head_tree_id = self
            .inner
            .head_tree_id_or_empty()
            .map_err(|e| GitError::OperationFailed(format!("failed to get HEAD tree: {e}")))?;
        let index = self.open_fresh_index()?;

        let mut statuses = Vec::new();
        self.inner.tree_index_status(
            &head_tree_id,
            &index,
            None,
            gix::status::tree_index::TrackRenames::AsConfigured,
            |change, _, _| {
                let (path, old_path, status, old_mode, new_mode, old_id, new_id) = match change {
                    gix::diff::index::ChangeRef::Addition {
                        location,
                        entry_mode,
                        id,
                        ..
                    } => (
                        location.to_string(),
                        None,
                        diffuse_parse::FileStatus::Added,
                        None,
                        Some(format!("{:o}", entry_mode.bits())),
                        None,
                        Some(id.into_owned()),
                    ),
                    gix::diff::index::ChangeRef::Deletion {
                        location,
                        entry_mode,
                        id,
                        ..
                    } => (
                        location.to_string(),
                        None,
                        diffuse_parse::FileStatus::Deleted,
                        Some(format!("{:o}", entry_mode.bits())),
                        None,
                        Some(id.into_owned()),
                        None,
                    ),
                    gix::diff::index::ChangeRef::Modification {
                        location,
                        previous_entry_mode,
                        entry_mode,
                        previous_id,
                        id,
                        ..
                    } => {
                        let st = if previous_id == id && previous_entry_mode != entry_mode {
                            diffuse_parse::FileStatus::ModeChanged
                        } else {
                            diffuse_parse::FileStatus::Modified
                        };
                        (
                            location.to_string(),
                            None,
                            st,
                            Some(format!("{:o}", previous_entry_mode.bits())),
                            Some(format!("{:o}", entry_mode.bits())),
                            Some(previous_id.into_owned()),
                            Some(id.into_owned()),
                        )
                    }
                    gix::diff::index::ChangeRef::Rewrite {
                        source_location,
                        source_id,
                        location,
                        entry_mode,
                        id,
                        ..
                    } => (
                        location.to_string(),
                        Some(source_location.to_string()),
                        diffuse_parse::FileStatus::Renamed,
                        None,
                        Some(format!("{:o}", entry_mode.bits())),
                        Some(source_id.into_owned()),
                        Some(id.into_owned()),
                    ),
                };

                if pathspecs_match(&path, pathspecs)
                    || old_path
                        .as_ref()
                        .is_some_and(|p| pathspecs_match(p, pathspecs))
                {
                    statuses.push(GitFileStatus {
                        path,
                        old_path,
                        status,
                        is_binary: false,
                        old_mode,
                        new_mode,
                        old_id,
                        new_id,
                        submodule_dirty: false,
                    });
                }

                Ok(ControlFlow::Continue(()))
            },
        )?;

        Ok(statuses)
    }

    /// Query unstaged changes comparing the current index to the active working
    /// tree.
    pub fn status_unstaged(&self, pathspecs: &[String]) -> Result<Vec<GitFileStatus>, GitError> {
        let index = self.open_fresh_index()?;
        let platform = self
            .inner
            .status(gix::progress::Discard)?
            .index(gix::worktree::IndexPersistedOrInMemory::InMemory(index))
            .index_worktree_rewrites(Some(gix::diff::Rewrites::default()))
            .index_worktree_submodules(gix::status::Submodule::AsConfigured { check_dirty: true })
            .untracked_files(gix::status::UntrackedFiles::None);

        let patterns = gix_prefilter_pathspecs(pathspecs);

        let iter = platform.into_index_worktree_iter(patterns)?;
        let mut statuses = Vec::new();

        for item_res in iter {
            let item = item_res?;
            let summary = match item.summary() {
                Some(s) => s,
                None => continue,
            };

            let path = item.rela_path().to_string();
            let mut old_path = None;
            let mut old_mode = None;
            let new_mode = match &item {
                gix::status::index_worktree::Item::Modification {
                    status:
                        gix::status::plumbing::index_as_worktree::EntryStatus::Change(
                            gix::status::plumbing::index_as_worktree::Change::Type {
                                worktree_mode,
                            },
                        ),
                    ..
                } => Some(format!("{:o}", worktree_mode.bits())),
                _ => None,
            };

            let file_status = match summary {
                gix::status::plumbing::index_as_worktree_with_renames::Summary::Removed => {
                    diffuse_parse::FileStatus::Deleted
                }
                gix::status::plumbing::index_as_worktree_with_renames::Summary::TypeChange => {
                    diffuse_parse::FileStatus::ModeChanged
                }
                gix::status::plumbing::index_as_worktree_with_renames::Summary::Modified
                | gix::status::plumbing::index_as_worktree_with_renames::Summary::Conflict => {
                    diffuse_parse::FileStatus::Modified
                }
                gix::status::plumbing::index_as_worktree_with_renames::Summary::IntentToAdd
                | gix::status::plumbing::index_as_worktree_with_renames::Summary::Added => {
                    diffuse_parse::FileStatus::Added
                }
                gix::status::plumbing::index_as_worktree_with_renames::Summary::Renamed
                | gix::status::plumbing::index_as_worktree_with_renames::Summary::Copied => {
                    if let gix::status::index_worktree::Item::Rewrite { source, .. } = &item {
                        old_path = Some(source.rela_path().to_string());
                    }
                    diffuse_parse::FileStatus::Renamed
                }
            };

            let mut old_id = None;
            let mut new_id = None;
            let mut submodule_dirty = false;
            if let gix::status::index_worktree::Item::Modification { entry, status, .. } = &item {
                old_mode = Some(format!("{:o}", entry.mode.bits()));
                old_id = Some(entry.id);
                if let gix::status::plumbing::index_as_worktree::EntryStatus::Change(
                    gix::status::plumbing::index_as_worktree::Change::SubmoduleModification(
                        sub_status,
                    ),
                ) = status
                {
                    new_id = sub_status.checked_out_head_id;
                    submodule_dirty = sub_status.changes.as_ref().is_some_and(|c| !c.is_empty());
                }
            }
            let new_mode = new_mode
                .or_else(|| (old_mode.as_deref() == Some("160000")).then(|| "160000".to_string()));

            if !pathspecs.is_empty()
                && !pathspecs_match(&path, pathspecs)
                && !old_path
                    .as_deref()
                    .is_some_and(|op| pathspecs_match(op, pathspecs))
            {
                continue;
            }

            statuses.push(GitFileStatus {
                path,
                old_path,
                status: file_status,
                is_binary: false,
                old_mode,
                new_mode,
                old_id,
                new_id,
                submodule_dirty,
            });
        }

        Ok(statuses)
    }
}

/// Build a sound directory-pruning pathspec list for `gix` (`dirwalk` and
/// `into_index_worktree_iter`) whose matched set is always a superset of
/// [`pathspecs_match`].
fn gix_prefilter_pathspecs(pathspecs: &[String]) -> Vec<BString> {
    if pathspecs.is_empty() {
        return Vec::new();
    }
    let mut includes: Vec<BString> = Vec::new();
    let mut excludes: Vec<BString> = Vec::new();
    let mut any_unbounded_include = false;

    for ps in pathspecs {
        if let Some(inner) = pathspec_strip_exclude(ps) {
            if !pathspec_is_glob(ps) {
                let clean = pathspec_clean(inner);
                if !clean.is_empty() && clean != "." {
                    excludes.push(BString::from(format!(":(exclude){clean}")));
                }
            }
        } else {
            let prefix = pathspec_literal_prefix(ps);
            if prefix.is_empty() {
                any_unbounded_include = true;
            } else {
                includes.push(BString::from(prefix));
            }
        }
    }

    if any_unbounded_include {
        excludes
    } else {
        includes.extend(excludes);
        includes
    }
}

/// Collect every changed non-tree path between `old_tree` and `new_tree`
/// without running expensive rename similarity scoring (fast path for shell
/// completion).
fn collect_tree_diff_paths(
    repo: &gix::Repository,
    old_tree: &gix::Tree<'_>,
    new_tree: &gix::Tree<'_>,
    out: &mut BTreeSet<BString>,
) -> Result<(), GitError> {
    let changes = repo.diff_tree_to_tree(
        Some(old_tree),
        Some(new_tree),
        Some(gix::diff::Options::default()),
    )?;
    for change in changes {
        match change {
            gix::object::tree::diff::ChangeDetached::Addition {
                location,
                entry_mode,
                ..
            }
            | gix::object::tree::diff::ChangeDetached::Deletion {
                location,
                entry_mode,
                ..
            } if !entry_mode.is_tree() => {
                out.insert(location);
            }
            gix::object::tree::diff::ChangeDetached::Modification {
                location,
                entry_mode,
                previous_entry_mode,
                ..
            } if !entry_mode.is_tree() && !previous_entry_mode.is_tree() => {
                out.insert(location);
            }
            gix::object::tree::diff::ChangeDetached::Rewrite {
                source_location,
                location,
                entry_mode,
                ..
            } if !entry_mode.is_tree() => {
                out.insert(location);
                out.insert(source_location);
            }
            _ => {}
        }
    }
    Ok(())
}

/// Collect every non-tree file path present in `tree`.
fn collect_tree_file_paths(tree: &gix::Tree<'_>, out: &mut BTreeSet<BString>) {
    let mut recorder = gix::traverse::tree::Recorder::default();
    if tree.traverse().breadthfirst(&mut recorder).is_ok() {
        for entry in recorder.records {
            if !entry.mode.is_tree() {
                out.insert(entry.filepath);
            }
        }
    }
}

/// Collect every path currently tracked in the repository index.
fn collect_index_file_paths(repo: &gix::Repository, out: &mut BTreeSet<BString>) {
    if let Ok(index) = repo.index_or_empty() {
        for entry in index.entries() {
            out.insert(entry.path(&index).to_owned());
        }
    }
}

/// Convert `gix` tree-diff changes directly into [`GitFileStatus`] entries,
/// skipping tree-mode records (including directory-level `Rewrite`s).
fn collect_tree_changes(
    changes: Vec<gix::object::tree::diff::ChangeDetached>,
    pathspecs: &[String],
) -> Vec<GitFileStatus> {
    let mut statuses = Vec::new();
    for change in changes {
        let (path, old_path, status, old_mode, new_mode, old_id, new_id) = match change {
            gix::object::tree::diff::ChangeDetached::Addition {
                location,
                entry_mode,
                id,
                ..
            } => {
                if entry_mode.is_tree() {
                    continue;
                }
                (
                    location.to_string(),
                    None,
                    diffuse_parse::FileStatus::Added,
                    None,
                    Some(format!("{:o}", entry_mode.value())),
                    None,
                    Some(id),
                )
            }
            gix::object::tree::diff::ChangeDetached::Deletion {
                location,
                entry_mode,
                id,
                ..
            } => {
                if entry_mode.is_tree() {
                    continue;
                }
                (
                    location.to_string(),
                    None,
                    diffuse_parse::FileStatus::Deleted,
                    Some(format!("{:o}", entry_mode.value())),
                    None,
                    Some(id),
                    None,
                )
            }
            gix::object::tree::diff::ChangeDetached::Modification {
                location,
                previous_entry_mode,
                entry_mode,
                previous_id,
                id,
            } => {
                if entry_mode.is_tree() || previous_entry_mode.is_tree() {
                    continue;
                }
                let st = if previous_id == id && previous_entry_mode != entry_mode {
                    diffuse_parse::FileStatus::ModeChanged
                } else {
                    diffuse_parse::FileStatus::Modified
                };
                (
                    location.to_string(),
                    None,
                    st,
                    Some(format!("{:o}", previous_entry_mode.value())),
                    Some(format!("{:o}", entry_mode.value())),
                    Some(previous_id),
                    Some(id),
                )
            }
            gix::object::tree::diff::ChangeDetached::Rewrite {
                source_location,
                source_id,
                location,
                entry_mode,
                id,
                ..
            } => {
                if entry_mode.is_tree() {
                    continue;
                }
                (
                    location.to_string(),
                    Some(source_location.to_string()),
                    diffuse_parse::FileStatus::Renamed,
                    None,
                    Some(format!("{:o}", entry_mode.value())),
                    Some(source_id),
                    Some(id),
                )
            }
        };

        if pathspecs_match(&path, pathspecs)
            || old_path
                .as_ref()
                .is_some_and(|p| pathspecs_match(p, pathspecs))
        {
            statuses.push(GitFileStatus {
                path,
                old_path,
                status,
                is_binary: false,
                old_mode,
                new_mode,
                old_id,
                new_id,
                submodule_dirty: false,
            });
        }
    }
    statuses
}
