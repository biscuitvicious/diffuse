use std::{
    collections::HashSet,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use super::{
    GitFileItem, LoadGitResult, blob::load_git_blob, get_current_branch, is_inside_work_tree,
    load_explicit_unchanged_file, synthetic_unmodified_diff, synthetic_unmodified_diff_for_file,
};

#[tracing::instrument(
    level = "trace",
    ret,
    err,
    skip(paths, notes_db),
    fields(
        repo_root = %repo_root.display(),
        base_args = ?base_args,
        path_count = paths.len(),
        staged,
        context
    )
)]
#[allow(clippy::too_many_arguments)]
pub fn load_git_repo_with_notes(
    repo_root: &Path,
    base_args: &[String],
    paths: &[OsString],
    staged: bool,
    context: usize,
    notes_db: Option<&crate::notes::NotesDB>,
    repo_key: Option<&str>,
    rev_key: Option<&str>,
) -> Result<LoadGitResult, String> {
    load_git_repo_subset_with_notes(
        repo_root, base_args, paths, paths, staged, context, notes_db, repo_key, rev_key,
    )
}

/// Like [`load_git_repo_with_notes`], separating the diff filter `paths` (for
/// example, a subset of files flagged by a filesystem watcher) from
/// `explicit_pathspecs` (user-supplied pathspecs whose exact unchanged files
/// should still be materialized as [`crate::parse::FileStatus::Unmodified`]).
#[allow(clippy::too_many_arguments)]
pub fn load_git_repo_subset_with_notes(
    repo_root: &Path,
    base_args: &[String],
    paths: &[OsString],
    explicit_pathspecs: &[OsString],
    staged: bool,
    context: usize,
    notes_db: Option<&crate::notes::NotesDB>,
    repo_key: Option<&str>,
    rev_key: Option<&str>,
) -> Result<LoadGitResult, String> {
    let compare = diffuse_git::GitCompare::from_args(base_args, staged);
    load_git_compare_subset_with_notes(
        repo_root,
        &compare,
        paths,
        explicit_pathspecs,
        context,
        notes_db,
        repo_key,
        rev_key,
    )
}

/// Load a git repository diff for a typed [`diffuse_git::GitCompare`] and
/// pathspec filter, attaching notes-scoped unmodified files.
#[allow(clippy::too_many_arguments)]
pub fn load_git_compare_with_notes(
    repo_root: &Path,
    compare: &diffuse_git::GitCompare,
    paths: &[OsString],
    context: usize,
    notes_db: Option<&crate::notes::NotesDB>,
    repo_key: Option<&str>,
    rev_key: Option<&str>,
) -> Result<LoadGitResult, String> {
    load_git_compare_subset_with_notes(
        repo_root, compare, paths, paths, context, notes_db, repo_key, rev_key,
    )
}

/// Like [`load_git_compare_with_notes`], separating the diff filter `paths`
/// (e.g. watcher-dirty files) from `explicit_pathspecs` (user-supplied
/// pathspecs whose exact unchanged files materialize as
/// [`crate::parse::FileStatus::Unmodified`]).
#[allow(clippy::too_many_arguments)]
pub fn load_git_compare_subset_with_notes(
    repo_root: &Path,
    compare: &diffuse_git::GitCompare,
    paths: &[OsString],
    explicit_pathspecs: &[OsString],
    context: usize,
    notes_db: Option<&crate::notes::NotesDB>,
    repo_key: Option<&str>,
    rev_key: Option<&str>,
) -> Result<LoadGitResult, String> {
    if !is_inside_work_tree(repo_root) {
        return Err(format!(
            "not a git repository (or any of the parent directories): {}",
            repo_root.display()
        ));
    }

    let branch = get_current_branch(repo_root);
    let refs = compare.to_ref_pair();
    let staged = compare.is_staged();
    let git_repo = diffuse_git::Repository::open(repo_root)
        .or_else(|_| diffuse_git::Repository::discover(repo_root))
        .map_err(|e| format!("cannot open repository: {e}"))?;

    let repo_diff = diffuse_git::diff_repository(
        &git_repo,
        compare,
        paths,
        context as u32,
        diffuse_git::WhitespaceMode::Exact,
    )
    .map_err(|e| format!("diff repository failed: {e}"))?;

    let mut diff = repo_diff.diff;
    let mut files: Vec<GitFileItem> = Vec::with_capacity(repo_diff.files.len());
    for f in &repo_diff.files {
        let status_str = match f.status {
            diffuse_parse::FileStatus::Added => "added",
            diffuse_parse::FileStatus::Deleted => "deleted",
            diffuse_parse::FileStatus::Renamed => "renamed",
            diffuse_parse::FileStatus::Untracked => "untracked",
            diffuse_parse::FileStatus::ModeChanged => "mode_changed",
            diffuse_parse::FileStatus::Unmodified => "unmodified",
            _ => "modified",
        };
        files.push(GitFileItem {
            path: f.path.clone(),
            status: status_str.to_string(),
            old_path: f.old_path.clone(),
            new_content: repo_diff.new_content.get(&f.path).cloned(),
            old_content: repo_diff
                .old_content
                .get(f.old_path.as_deref().unwrap_or(&f.path))
                .cloned(),
            no_content: false,
        });
    }

    let mut seen_paths: HashSet<PathBuf> = HashSet::with_capacity(files.len());
    for f in &files {
        seen_paths.insert(f.path.clone());
        if let Some(ref old) = f.old_path {
            seen_paths.insert(old.clone());
        }
    }
    let mut new_content = repo_diff.new_content;
    let mut old_content = repo_diff.old_content;

    // Explicitly named exact file pathspecs that exist unchanged in the target.
    for raw_ps in explicit_pathspecs {
        if let Some(unmod) = load_explicit_unchanged_file(
            repo_root,
            &git_repo,
            &refs,
            staged,
            raw_ps,
            paths,
            &seen_paths,
        ) {
            if !diff.is_empty() && !diff.ends_with('\n') {
                diff.push('\n');
            }
            diff.push_str(&synthetic_unmodified_diff_for_file(
                &unmod.path,
                unmod.is_binary,
            ));
            if let Some(c) = unmod.content {
                new_content.insert(unmod.path.clone(), c.clone());
                old_content.insert(unmod.path.clone(), c);
            }
            seen_paths.insert(unmod.path);
        }
    }

    // Unmodified files carrying review notes.
    if let Some(db) = notes_db {
        let default_repo_key = repo_root
            .canonicalize()
            .unwrap_or_else(|_| repo_root.to_path_buf());
        let default_repo_key_str = default_repo_key.to_string_lossy();
        let effective_repo_key = repo_key.or(Some(default_repo_key_str.as_ref()));
        let default_rev_key = compare.notes_rev_key(&git_repo);
        let effective_rev_key = rev_key.or(default_rev_key.as_deref());
        let note_files =
            crate::notes::note_files_for_repo(db, effective_repo_key, effective_rev_key);
        for file_path in note_files {
            if seen_paths.contains(&file_path) {
                continue;
            }
            if !paths.is_empty() && !diffuse_parse::pathspec::pathspecs_match(&file_path, paths) {
                continue;
            }

            let content = if refs.worktree_new {
                let abs = repo_root.join(&file_path);
                fs::read_to_string(&abs).ok()
            } else if let Some(ref new_ref) = refs.new_ref {
                load_git_blob(repo_root, new_ref, &file_path).0
            } else {
                let old_tree_ref = refs.old_ref.as_deref().unwrap_or("HEAD");
                load_git_blob(repo_root, old_tree_ref, &file_path).0
            };

            if let Some(c) = content {
                let file_lines = crate::pipeline::split_content_lines(&c);
                let file_notes =
                    crate::notes::query_notes_for_file(db, repo_key, rev_key, &file_path);
                if file_notes.is_empty() {
                    continue;
                }
                let has_anchor = file_notes
                    .iter()
                    .any(|n| crate::notes::note_anchors_in_context_lines(n, &file_lines));
                if !diff.is_empty() && !diff.ends_with('\n') {
                    diff.push('\n');
                }
                diff.push_str(&synthetic_unmodified_diff(&file_path));
                if has_anchor {
                    new_content.insert(file_path.clone(), c.clone());
                    old_content.insert(file_path.clone(), c);
                }
                seen_paths.insert(file_path);
            }
        }
    }

    let commit_range = compare.commit_range(&git_repo);
    Ok(LoadGitResult {
        diff,
        new_content,
        old_content,
        branch,
        untracked_skipped: repo_diff.untracked_skipped,
        commit_range,
    })
}

#[inline]
pub fn load_git_repo(
    repo_root: &Path,
    base_args: &[String],
    paths: &[OsString],
    staged: bool,
    context: usize,
) -> Result<LoadGitResult, String> {
    load_git_repo_with_notes(
        repo_root, base_args, paths, staged, context, None, None, None,
    )
}

/// Raw single-file diff output before syntax/LCS pipeline rendering.
pub(crate) struct RawSingleFileDiff {
    pub file: crate::parse::DiffFile,
    pub patch: String,
    pub old_bytes: Option<Vec<u8>>,
    pub new_bytes: Option<Vec<u8>>,
}

/// Generate a raw single-file diff using a pre-opened repository handle and
/// resolved ref pair, skipping syntax highlighting and sub-line alignment.
#[allow(clippy::too_many_arguments)]
pub(crate) fn load_raw_single_file_diff_with_repo(
    repo_root: &Path,
    repo: Option<&diffuse_git::Repository>,
    refs: Option<&diffuse_git::RefPair>,
    path: &Path,
    old_path: Option<&Path>,
    status: &str,
    context: usize,
) -> Option<RawSingleFileDiff> {
    if status == "untracked" {
        let abs = repo_root.join(path);
        let bytes = fs::read(&abs).ok()?;
        let is_binary = bytes.contains(&0);
        let res = diffuse_git::generate_file_diff(diffuse_git::FileDiffParams {
            path,
            old_path: None,
            old_bytes: None,
            new_bytes: Some(&bytes),
            status: crate::parse::FileStatus::Untracked,
            old_mode: None,
            new_mode: Some("100644"),
            is_binary,
            context: context as u32,
            mode: diffuse_git::WhitespaceMode::Exact,
        });
        return Some(RawSingleFileDiff {
            file: res.file,
            patch: res.patch,
            old_bytes: None,
            new_bytes: Some(bytes),
        });
    }

    let repo = repo?;
    let refs = refs?;

    let old_lookup = old_path.unwrap_or(path);
    let old_bytes = if status == "added" || status == "untracked" {
        None
    } else if let Some(ref r) = refs.old_ref {
        repo.load_blob(r, old_lookup).map(|b| b.data)
    } else {
        repo.load_blob("", old_lookup)
            .or_else(|| repo.load_blob("HEAD", old_lookup))
            .map(|b| b.data)
    };
    let new_bytes = if status == "deleted" {
        None
    } else if refs.worktree_new {
        if let Ok(b) = fs::read(repo_root.join(path)) {
            Some(b)
        } else if let Ok(sub) = gix::open(repo_root.join(path))
            && let Ok(head) = sub.head_id()
        {
            Some(format!("Subproject commit {head}\n").into_bytes())
        } else {
            None
        }
    } else if let Some(ref r) = refs.new_ref {
        repo.load_blob(r, path).map(|b| b.data)
    } else {
        fs::read(repo_root.join(path)).ok()
    };
    let active_bytes = new_bytes.as_deref().or(old_bytes.as_deref()).unwrap_or(b"");
    let is_binary = repo.is_path_binary(path, active_bytes)
        || old_bytes.as_ref().is_some_and(|b| b.contains(&0))
        || new_bytes.as_ref().is_some_and(|b| b.contains(&0));

    let st = match status {
        "renamed" => crate::parse::FileStatus::Renamed,
        "mode changed" => crate::parse::FileStatus::ModeChanged,
        "deleted" => crate::parse::FileStatus::Deleted,
        "added" => crate::parse::FileStatus::Added,
        "untracked" => crate::parse::FileStatus::Untracked,
        "unmodified" => crate::parse::FileStatus::Unmodified,
        _ => crate::parse::FileStatus::Modified,
    };

    let res = diffuse_git::generate_file_diff(diffuse_git::FileDiffParams {
        path,
        old_path,
        old_bytes: old_bytes.as_deref(),
        new_bytes: new_bytes.as_deref(),
        status: st,
        old_mode: None,
        new_mode: None,
        is_binary,
        context: context as u32,
        mode: diffuse_git::WhitespaceMode::Exact,
    });

    Some(RawSingleFileDiff {
        file: res.file,
        patch: res.patch,
        old_bytes,
        new_bytes,
    })
}

/// Load and process the diff for a single file on demand from a git repository
/// using a typed [`diffuse_git::GitCompare`].
#[tracing::instrument(
    level = "debug",
    skip(repo_root, compare, opts),
    fields(path = %path.display(), status)
)]
pub fn load_single_file_diff_for_compare(
    repo_root: &Path,
    compare: &diffuse_git::GitCompare,
    path: &Path,
    old_path: Option<&Path>,
    status: &str,
    context: usize,
    opts: &crate::pipeline::PipelineOptions,
) -> Option<crate::wire::OutputFile> {
    let raw = if status == "untracked" {
        load_raw_single_file_diff_with_repo(repo_root, None, None, path, old_path, status, context)?
    } else {
        let refs = compare.to_ref_pair();
        let repo = diffuse_git::Repository::open(repo_root)
            .or_else(|_| diffuse_git::Repository::discover(repo_root))
            .ok()?;
        load_raw_single_file_diff_with_repo(
            repo_root,
            Some(&repo),
            Some(&refs),
            path,
            old_path,
            status,
            context,
        )?
    };

    let new_content_str = raw
        .new_bytes
        .as_ref()
        .and_then(|b| std::str::from_utf8(b).ok());
    let old_content_str = raw
        .old_bytes
        .as_ref()
        .and_then(|b| std::str::from_utf8(b).ok());

    let mut rendered = crate::pipeline::process_single_diff_file(
        raw.file,
        new_content_str,
        old_content_str,
        Some(Arc::new(raw.patch)),
        opts,
    );
    rendered.raw_source = Some(crate::wire::RawFileSource::Git {
        path: path.to_path_buf(),
        old_path: old_path.map(Path::to_path_buf),
        status: status.to_string(),
    });
    Some(rendered)
}

/// Load and process the diff for a single file on demand from a git repository.
#[tracing::instrument(
    level = "debug",
    skip(repo_root, base_args, opts),
    fields(path = %path.display(), status)
)]
pub fn load_single_file_diff(
    repo_root: &Path,
    base_args: &[String],
    path: &Path,
    old_path: Option<&Path>,
    status: &str,
    context: usize,
    opts: &crate::pipeline::PipelineOptions,
) -> Option<crate::wire::OutputFile> {
    let compare = diffuse_git::GitCompare::from_args(base_args, false);
    load_single_file_diff_for_compare(repo_root, &compare, path, old_path, status, context, opts)
}
