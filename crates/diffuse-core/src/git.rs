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
mod tests {
    use std::{fs, slice, sync::mpsc};

    use diffuse_git::testing::{commit_files, init_repo};

    use super::*;

    #[test]
    fn test_resolve_refs_two_dot() {
        let refs = resolve_refs(Path::new("."), &["main..feature".into()], false);
        assert!(!refs.worktree_new);
        assert_eq!(refs.new_ref.as_deref(), Some("feature"));
        assert_eq!(refs.old_ref.as_deref(), Some("main"));
    }

    #[test]
    fn test_resolve_refs_single_ref() {
        let refs = resolve_refs(Path::new("."), &["main".into()], false);
        assert!(refs.worktree_new);
        assert_eq!(refs.new_ref, None);
        assert_eq!(refs.old_ref.as_deref(), Some("main"));
    }

    #[test]
    fn test_resolve_refs_caret_exclamation() {
        let refs = resolve_refs(Path::new("."), &["abc1234^!".into()], false);
        assert!(!refs.worktree_new);
        assert_eq!(refs.new_ref.as_deref(), Some("abc1234"));
        assert_eq!(refs.old_ref.as_deref(), Some("abc1234^"));
    }

    #[test]
    fn test_fixed_commit_range_excludes_untracked_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();

        let repo = init_repo(dir).unwrap();
        commit_files(&repo, "commit1", &[("a.rs", "fn a() {}\n")]).unwrap();
        commit_files(&repo, "commit2", &[("a.rs", "fn a() { 1 }\n")]).unwrap();

        // Untracked file — must NOT appear when diffing a fixed range
        fs::write(dir.join("bogus_untracked.txt"), "I should not appear\n").unwrap();

        let range = "HEAD~1..HEAD".to_string();
        let res = load_git_repo(dir, slice::from_ref(&range), &[], false, 4).unwrap();
        assert!(
            !res.diff.contains("bogus_untracked.txt"),
            "fixed commit range must not include untracked files in diff"
        );
        assert!(
            !res.new_content
                .contains_key(Path::new("bogus_untracked.txt")),
            "fixed commit range must not include untracked files in new_content"
        );

        // Also verify via the streaming path
        let (producer, consumer) = crate::streaming::spawn_streaming_pipeline(
            Some(1),
            crate::pipeline::PipelineOptions::default(),
        );
        let (meta_tx, _meta_rx) = mpsc::channel();
        stream_git_repo_to_producer(
            dir,
            &[range],
            &[],
            false,
            4,
            producer,
            &meta_tx,
            None,
            None,
            None,
        );
        let files: Vec<_> = consumer.collect();
        assert!(
            files
                .iter()
                .all(|f| f.path != Path::new("bogus_untracked.txt")),
            "streaming: fixed commit range must not include untracked files"
        );

        // Clean up
        fs::remove_file(dir.join("bogus_untracked.txt")).unwrap();
    }

    #[test]
    fn test_git_diff_additions_only_still_fetches_old_size() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();

        let repo = init_repo(dir).unwrap();
        let initial_content = "# Initial Title\nLine 1\nLine 2\n";
        commit_files(&repo, "commit1", &[("doc.md", initial_content)]).unwrap();

        // Append a line: only additions (+1), 0 deletions (-0)
        let appended_content = "# Initial Title\nLine 1\nLine 2\nLine 3 added\n";
        fs::write(dir.join("doc.md"), appended_content).unwrap();

        // 1. Test load_git_repo
        let res = load_git_repo(dir, &[], &[], false, 4).unwrap();
        assert!(
            res.old_content.contains_key(Path::new("doc.md")),
            "old_content must be fetched even when diff has 0 deletions"
        );
        assert_eq!(
            res.old_content.get(Path::new("doc.md")).unwrap(),
            initial_content
        );

        // 2. Test stream_git_repo_to_producer
        let (producer, consumer) = crate::streaming::spawn_streaming_pipeline(
            Some(1),
            crate::pipeline::PipelineOptions::default(),
        );
        let (meta_tx, _meta_rx) = mpsc::channel();
        stream_git_repo_to_producer(
            dir,
            &[],
            &[],
            false,
            4,
            producer,
            &meta_tx,
            None,
            None,
            None,
        );
        let files: Vec<_> = consumer.collect();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].old_bytes, Some(initial_content.len()));
        assert_eq!(
            files[0].old_content,
            initial_content
                .lines()
                .map(|s| s.to_string())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_resolve_commit_range_in_repo() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();

        let repo = init_repo(dir).unwrap();
        commit_files(&repo, "c1", &[("a.rs", "fn a() {}\n")]).unwrap();
        let c1_hash = repo.rev_to_short_hash("HEAD").unwrap();

        commit_files(&repo, "c2", &[("a.rs", "fn a() { 1 }\n")]).unwrap();
        let c2_hash = repo.rev_to_short_hash("HEAD").unwrap();

        commit_files(&repo, "c3", &[("a.rs", "fn a() { 2 }\n")]).unwrap();
        let c3_hash = repo.rev_to_short_hash("HEAD").unwrap();

        // Two-dot range representing 1 commit with HEAD resolves to HEAD^!
        let r1 = resolve_commit_range(dir, &["HEAD~1..HEAD".into()]);
        assert_eq!(r1, Some("HEAD^!".into()));

        // Two-dot range representing 1 commit with raw hashes resolves to
        // end_hash^!
        let r1_hash = resolve_commit_range(dir, &[format!("{c2_hash}..{c3_hash}")]);
        assert_eq!(r1_hash, Some(format!("{c3_hash}^!")));

        // Two-dot range representing multiple commits (c1..c3) remains
        // start..end
        let r1_multi = resolve_commit_range(dir, &[format!("{c1_hash}..{c3_hash}")]);
        assert_eq!(r1_multi, Some(format!("{c1_hash}..{c3_hash}")));

        // Three-dot range
        let r2 = resolve_commit_range(dir, &["HEAD~1...HEAD".into()]);
        assert_eq!(r2, Some(format!("{c2_hash}...{c3_hash}")));

        // Caret-exclamation
        let r3 = resolve_commit_range(dir, &["HEAD^!".into()]);
        assert_eq!(r3, Some("HEAD^!".into()));

        // Two positional commit args (single commit with HEAD)
        let r4 = resolve_commit_range(dir, &["HEAD~1".into(), "HEAD".into()]);
        assert_eq!(r4, Some("HEAD^!".into()));

        // Two positional commit args (single commit with raw hashes)
        let r4_hash = resolve_commit_range(dir, &[c2_hash.clone(), c3_hash.clone()]);
        assert_eq!(r4_hash, Some(format!("{c3_hash}^!")));

        // Two positional commit args (multiple commits)
        let r4_multi = resolve_commit_range(dir, &[c1_hash.clone(), c3_hash.clone()]);
        assert_eq!(r4_multi, Some(format!("{c1_hash}..{c3_hash}")));

        // Non-commit ranges:
        assert_eq!(resolve_commit_range(dir, &[]), None);
        assert_eq!(resolve_commit_range(dir, &["--staged".into()]), None);
        assert_eq!(resolve_commit_range(dir, &["--cached".into()]), None);
        assert_eq!(resolve_commit_range(dir, &["HEAD".into()]), None);
        assert_eq!(resolve_commit_range(dir, &["a.rs".into()]), None);

        // Also test that load_git_repo populates commit_range with HEAD^!
        let res = load_git_repo(dir, &["HEAD~1..HEAD".into()], &[], false, 4).unwrap();
        assert_eq!(res.commit_range, Some("HEAD^!".into()));
    }

    #[test]
    fn test_load_explicit_unchanged_file_edge_branches() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let repo = init_repo(dir).unwrap();

        commit_files(&repo, "init", &[("sub/text.rs", "fn hi() {}\n")]).unwrap();
        // Commit a binary file too.
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("sub/data.bin"), b"\x00\x01\x02bin").unwrap();
        diffuse_git::stage_file(&repo, "sub/data.bin").unwrap();
        // Leave data.bin staged-only (or commit via git) — check worktree
        // binary resolution against clean working tree file.
        commit_files(&repo, "more", &[("other.rs", "fn other() {}\n")]).unwrap();

        let git_repo = diffuse_git::Repository::open(dir).unwrap();
        let refs = resolve_refs(dir, &[], false);
        let seen = HashSet::new();

        // Exclusions, globs, directories, empty/dot, and nonexistent paths
        // return None.
        for pat in [
            ":!sub/text.rs",
            ":(exclude)sub/text.rs",
            "^sub/text.rs",
            "sub/",
            "sub/*",
            "sub/text.r?",
            "sub/[t]ext.rs",
            ".",
            "",
            "sub",
            "does_not_exist.rs",
        ] {
            assert!(
                load_explicit_unchanged_file(
                    dir,
                    &git_repo,
                    &refs,
                    false,
                    OsStr::new(pat),
                    &[],
                    &seen
                )
                .is_none(),
                "pattern `{pat}` must not resolve as an explicit unmodified file"
            );
        }

        // Binary file resolves with `is_binary = true` and `content = None`.
        let bin = load_explicit_unchanged_file(
            dir,
            &git_repo,
            &refs,
            false,
            OsStr::new("./sub/data.bin"),
            &[],
            &seen,
        )
        .expect("binary file must resolve");
        assert_eq!(bin.path, Path::new("sub/data.bin"));
        assert!(bin.is_binary);
        assert!(bin.content.is_none());
        assert_eq!(bin.byte_len, 6);

        // Subdirectory CWD resolves repo-relative path automatically.
        let sub_cwd = dir.join("sub");
        let from_sub = load_explicit_unchanged_file(
            &sub_cwd,
            &git_repo,
            &refs,
            false,
            OsStr::new("text.rs"),
            &[],
            &seen,
        )
        .expect("file relative to subdir CWD must resolve");
        assert_eq!(from_sub.path, Path::new("sub/text.rs"));
        assert!(!from_sub.is_binary);
        assert_eq!(from_sub.content.as_deref(), Some("fn hi() {}\n"));
    }
}
