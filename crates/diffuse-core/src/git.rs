//! Git plumbing, ref resolution, and repo status loader for diffuse.

pub mod blob;
pub mod load;
pub mod stream;

use std::{
    collections::{HashMap, HashSet},
    ffi::{OsStr, OsString},
    fs,
    path::{Path, PathBuf},
};

use diffuse_parse::{path_display, path_is_empty};

pub use blob::{load_git_blob, load_git_blobs_batch, load_git_blobs_native};
pub use diffuse_git::{
    GitCompare, RefPair, Repository, RevisionCandidate, RevisionKind, WhitespaceMode, diff_paths,
    diff_paths_with_pathspecs, diff_repository, generate_file_diff, pathspecs_match,
};
pub use load::{
    load_git_compare_subset_with_notes, load_git_compare_with_notes, load_git_repo,
    load_git_repo_subset_with_notes, load_git_repo_with_notes, load_single_file_diff,
    load_single_file_diff_for_compare,
};
pub use stream::{stream_git_compare_to_producer, stream_git_repo_to_producer};

/// Fixed unified-diff context width used when generating diffs from git (`-U`).
///
/// This is the *engine* band: the DP/shift engine needs enough context around
/// changes to slide hunks and anchor against syntax. It is separate from the
/// *visual* context the user controls via `-U/--context` — the pipeline's last
/// step normalizes the engine's context down (or up) to the requested visual
/// width.
pub const ENGINE_CONTEXT: usize = 4;

/// Default *visual* context lines (`-U/--context` default). Displayed context,
/// applied by the pipeline's final normalization step.
pub const DEFAULT_CONTEXT_LINES: usize = 4;

/// Default number of lines to expand up and down when activating a hidden gap
/// separator.
pub const DEFAULT_EXPAND_LINES: usize = 10;

/// Check if the directory is inside a git repository or worktree.
pub fn is_inside_work_tree(cwd: &Path) -> bool {
    gix::discover(cwd).is_ok()
}

/// Bare unified-diff header (no hunks) for a file surfaced solely so review
/// notes or explicit unmodified pathspecs can be displayed.
pub(crate) fn synthetic_unmodified_diff(file_path: &Path) -> String {
    synthetic_unmodified_diff_for_file(file_path, false)
}

/// Bare unified-diff header for an unmodified file, appending a binary marker
/// when `is_binary` is true so diff parsers classify the file as binary.
pub(crate) fn synthetic_unmodified_diff_for_file(file_path: &Path, is_binary: bool) -> String {
    let display = path_display(file_path);
    let mut s = format!(
        "diff --git a/{display} b/{display}\nunmodified file mode 100644\n--- a/{display}\n+++ b/{display}\n"
    );
    if is_binary {
        s.push_str(&format!(
            "Binary files a/{display} and b/{display} differ\n"
        ));
    }
    s
}

/// Resolved snapshot of an explicitly named pathspec that exists in the active
/// target without any diff changes.
pub(crate) struct ExplicitUnmodifiedFile {
    pub path: PathBuf,
    pub content: Option<String>,
    pub byte_len: usize,
    pub is_binary: bool,
}

/// Resolve an exact file pathspec (not a directory, glob, or exclusion) to an
/// [`ExplicitUnmodifiedFile`] when it exists in the active target and has not
/// already been emitted in `seen_paths`.
pub(crate) fn load_explicit_unchanged_file(
    repo_root: &Path,
    git_repo: &diffuse_git::Repository,
    refs: &RefPair,
    staged: bool,
    raw_pathspec: &OsStr,
    active_filter_paths: &[OsString],
    seen_paths: &HashSet<PathBuf>,
) -> Option<ExplicitUnmodifiedFile> {
    if diffuse_parse::pathspec::pathspec_is_exclude(raw_pathspec)
        || diffuse_parse::pathspec::pathspec_has_dir_suffix(raw_pathspec)
        || diffuse_parse::pathspec::pathspec_is_glob(raw_pathspec)
    {
        return None;
    }

    let clean = diffuse_parse::pathspec::pathspec_clean(raw_pathspec);
    if path_is_empty(&clean) || clean == Path::new(".") {
        return None;
    }

    let work_dir = git_repo.work_dir().unwrap_or(repo_root);
    let mut candidate_paths = vec![clean.clone()];
    if let Some(prefix_bstr) = diffuse_git::path::subdir_prefix_bstring(work_dir, repo_root) {
        let prefix = diffuse_git::path::bstr_to_path_buf(prefix_bstr.as_ref());
        if !clean.starts_with(&prefix) {
            candidate_paths.push(prefix.join(&clean));
        }
    }

    for candidate in candidate_paths {
        if seen_paths.contains(&candidate) || !pathspecs_match(&candidate, active_filter_paths) {
            continue;
        }
        if let Some(loaded) =
            load_target_file_snapshot(work_dir, git_repo, refs, staged, &candidate)
        {
            return Some(loaded);
        }
    }
    None
}

fn load_target_file_snapshot(
    work_dir: &Path,
    git_repo: &diffuse_git::Repository,
    refs: &RefPair,
    staged: bool,
    path: &Path,
) -> Option<ExplicitUnmodifiedFile> {
    if staged {
        let fallback_ref = refs.old_ref.as_deref().unwrap_or("HEAD");
        let blob = git_repo
            .load_blob("", path)
            .or_else(|| git_repo.load_blob(fallback_ref, path))?;
        return Some(blob_to_unmodified_file(path, blob));
    }

    if !refs.worktree_new {
        let tree_ref = refs.new_ref.as_deref().or(refs.old_ref.as_deref())?;
        let blob = git_repo.load_blob(tree_ref, path)?;
        return Some(blob_to_unmodified_file(path, blob));
    }

    let abs = work_dir.join(path);
    if !abs.is_file() {
        return None;
    }
    let bytes = fs::read(&abs).ok()?;
    let byte_len = bytes.len();
    let is_binary =
        diffuse_git::status::is_binary_buf(&bytes) || git_repo.is_path_binary(path, &bytes);
    let content = (!is_binary).then(|| String::from_utf8_lossy(&bytes).into_owned());
    Some(ExplicitUnmodifiedFile {
        path: path.to_path_buf(),
        content,
        byte_len,
        is_binary,
    })
}

fn blob_to_unmodified_file(path: &Path, blob: diffuse_git::GitBlob) -> ExplicitUnmodifiedFile {
    let byte_len = blob.data.len();
    let is_binary = blob.is_binary || diffuse_git::status::is_binary_buf(&blob.data);
    let content = (!is_binary).then(|| String::from_utf8_lossy(&blob.data).into_owned());
    ExplicitUnmodifiedFile {
        path: path.to_path_buf(),
        content,
        byte_len,
        is_binary,
    }
}

/// Get current repository branch name via native gix.
pub fn get_current_branch(cwd: &Path) -> String {
    diffuse_git::Repository::discover(cwd)
        .ok()
        .and_then(|r| r.current_branch())
        .unwrap_or_default()
}

/// Resolve old/new git refs from base args (e.g. `main..feature`, `HEAD^!`,
/// `main...feature`).
pub fn resolve_refs(_cwd: &Path, base_args: &[String], staged: bool) -> RefPair {
    RefPair::resolve(base_args, staged)
}

/// Resolves commit range short hashes from base args (e.g. `main..feature` ->
/// `1a2b3c4..5d6e7f8`). Returns `None` if the diff is not a commit-to-commit
/// range (e.g. diff against working tree).
pub fn resolve_commit_range(cwd: &Path, base_args: &[String]) -> Option<String> {
    diffuse_git::Repository::discover(cwd)
        .ok()
        .and_then(|r| r.resolve_commit_range(base_args))
}

#[derive(Debug, Clone)]
pub struct GitFileItem {
    pub path: PathBuf,
    pub status: String,
    pub old_path: Option<PathBuf>,
    pub new_content: Option<String>,
    pub old_content: Option<String>,
    pub no_content: bool,
}

#[derive(Debug)]
pub struct LoadGitResult {
    pub diff: String,
    pub new_content: HashMap<PathBuf, String>,
    pub old_content: HashMap<PathBuf, String>,
    pub branch: String,
    pub untracked_skipped: Vec<PathBuf>,
    pub commit_range: Option<String>,
}

#[cfg(test)]
mod tests;
