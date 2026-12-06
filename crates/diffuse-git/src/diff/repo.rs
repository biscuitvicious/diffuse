use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
};

use diffuse_parse::{
    FileStatus,
    pathspec::{
        pathspec_clean, pathspec_has_dir_suffix, pathspec_is_exclude, pathspec_is_glob,
        pathspecs_match,
    },
};

use crate::{
    objects::{
        is_path_binary_with_platform, load_blob_bytes_by_id, load_blob_bytes_from_tree,
        load_index_blob_bytes, peel_to_tree,
    },
    status::{GitFileStatus, is_binary_buf},
};

use super::{
    file::{FileDiffParams, generate_file_diff, generate_file_diff_ast_with_options},
    line::WhitespaceMode,
};

/// Complete result of diffing a repository against a target.
#[derive(Debug, Clone, Default)]
pub struct RepoDiffResult {
    pub diff: String,
    pub files: Vec<diffuse_parse::DiffFile>,
    pub new_content: HashMap<String, String>,
    pub old_content: HashMap<String, String>,
    pub branch: Option<String>,
    pub untracked_skipped: Vec<String>,
}

/// A single streamed file diff produced by [`stream_repository_diffs`].
#[derive(Debug, Clone)]
pub struct StreamedFileDiff {
    pub file: diffuse_parse::DiffFile,
    pub old_content: Option<String>,
    pub new_content: Option<String>,
}

/// Summary metadata returned after [`stream_repository_diffs`] finishes
/// emitting all files.
#[derive(Debug, Clone, Default)]
pub struct StreamedRepoSummary {
    pub branch: Option<String>,
    pub untracked_skipped: Vec<String>,
}

struct WorkerDiffItem {
    file: diffuse_parse::DiffFile,
    patch: String,
    old_lookup: String,
    old_content: Option<String>,
    new_content: Option<String>,
}

#[allow(clippy::too_many_arguments)]
fn diff_single_status(
    local_repo: &gix::Repository,
    platform: Option<&mut gix::diff::blob::Platform>,
    old_tree: Option<&gix::Tree<'_>>,
    new_tree: Option<&gix::Tree<'_>>,
    repo_root: &Path,
    target_staged: bool,
    worktree_new: bool,
    context: u32,
    mode: WhitespaceMode,
    include_patch: bool,
    include_raw_hunks: bool,
    s: &GitFileStatus,
) -> Option<WorkerDiffItem> {
    let old_lookup = s.old_path.as_deref().unwrap_or(&s.path);
    let old_bytes: Option<Vec<u8>> = if s.status == FileStatus::Added {
        None
    } else if let Some(oid) = s.old_id {
        load_blob_bytes_by_id(local_repo, oid, s.old_mode.as_deref())
    } else if let Some(tree) = old_tree {
        load_blob_bytes_from_tree(tree, old_lookup)
    } else {
        load_index_blob_bytes(local_repo, old_lookup)
    };

    let new_bytes: Option<Vec<u8>> = if s.status == FileStatus::Deleted {
        None
    } else if worktree_new {
        if s.old_mode.as_deref() == Some("160000") || s.new_mode.as_deref() == Some("160000") {
            if let Ok(sub) = gix::open(repo_root.join(&s.path))
                && let Ok(head) = sub.head_id()
            {
                Some(format!("Subproject commit {head}\n").into_bytes())
            } else {
                None
            }
        } else {
            fs::read(repo_root.join(&s.path)).ok()
        }
    } else if let Some(oid) = s.new_id {
        load_blob_bytes_by_id(local_repo, oid, s.new_mode.as_deref())
    } else if let Some(tree) = new_tree {
        load_blob_bytes_from_tree(tree, &s.path)
    } else if target_staged {
        load_index_blob_bytes(local_repo, &s.path)
    } else {
        fs::read(repo_root.join(&s.path)).ok()
    };

    let active_bytes = new_bytes.as_deref().or(old_bytes.as_deref()).unwrap_or(b"");
    let is_binary = is_path_binary_with_platform(platform, local_repo, &s.path, active_bytes)
        || old_bytes.as_ref().is_some_and(|b| b.contains(&0))
        || new_bytes.as_ref().is_some_and(|b| b.contains(&0));

    let params = FileDiffParams {
        path: &s.path,
        old_path: s.old_path.as_deref(),
        old_bytes: old_bytes.as_deref(),
        new_bytes: new_bytes.as_deref(),
        status: s.status,
        old_mode: s.old_mode.as_deref(),
        new_mode: s.new_mode.as_deref(),
        is_binary,
        context,
        mode,
    };

    let (file, patch) = if include_patch {
        let res = generate_file_diff(params);
        (res.file, res.patch)
    } else {
        (
            generate_file_diff_ast_with_options(params, include_raw_hunks),
            String::new(),
        )
    };

    let mode_changed = match (s.old_mode.as_deref(), s.new_mode.as_deref()) {
        (Some(o), Some(n)) => o != n,
        _ => false,
    };

    if file.hunks.is_empty()
        && old_bytes.as_deref() == new_bytes.as_deref()
        && (s.status == FileStatus::Modified || s.status == FileStatus::Unmodified)
        && !mode_changed
        && !is_binary
    {
        return None;
    }

    let (old_content, new_content) = if is_binary {
        (None, None)
    } else {
        (
            old_bytes.and_then(|b| String::from_utf8(b).ok()),
            new_bytes.and_then(|b| String::from_utf8(b).ok()),
        )
    };

    Some(WorkerDiffItem {
        file,
        patch,
        old_lookup: old_lookup.to_string(),
        old_content,
        new_content,
    })
}

#[allow(clippy::too_many_arguments)]
fn run_repository_diff_stream<F>(
    repo: &crate::Repository,
    compare: &crate::GitCompare,
    pathspecs: &[String],
    context: u32,
    mode: WhitespaceMode,
    include_patch: bool,
    include_raw_hunks: bool,
    mut on_item: F,
) -> Result<StreamedRepoSummary, crate::GitError>
where
    F: FnMut(WorkerDiffItem),
{
    let statuses: Vec<GitFileStatus> = repo
        .file_statuses_for(compare, pathspecs)?
        .into_iter()
        .filter(|s| {
            pathspecs_match(&s.path, pathspecs)
                || s.old_path
                    .as_deref()
                    .is_some_and(|op| pathspecs_match(op, pathspecs))
        })
        .collect();

    let staged = compare.is_staged();
    let (old_ref, new_ref, worktree_new) = match compare {
        crate::GitCompare::Range { range, .. } => {
            (Some(range.0.as_str()), Some(range.1.as_str()), false)
        }
        crate::GitCompare::Staged => (Some("HEAD"), None, false),
        crate::GitCompare::Worktree | crate::GitCompare::RevToWorktree { .. } => (None, None, true),
    };

    // Pre-resolve tree IDs once if any status entry lacks a direct OID.
    let need_old_tree = statuses
        .iter()
        .any(|s| s.status != FileStatus::Added && s.old_id.is_none());
    let need_new_tree = !worktree_new
        && statuses
            .iter()
            .any(|s| s.status != FileStatus::Deleted && s.new_id.is_none());
    let old_tree_oid = if need_old_tree {
        old_ref.and_then(|r| {
            repo.raw()
                .rev_parse_single(r.trim())
                .ok()
                .map(|id| id.detach())
        })
    } else {
        None
    };
    let new_tree_oid = if need_new_tree {
        new_ref.and_then(|r| {
            repo.raw()
                .rev_parse_single(r.trim())
                .ok()
                .map(|id| id.detach())
        })
    } else {
        None
    };

    let repo_root = repo.work_dir().unwrap_or_else(|| repo.git_dir());
    let mut platform = repo.raw().diff_resource_cache_for_tree_diff().ok();

    if statuses.len() <= 1 || rayon::current_thread_index().is_some() {
        let old_tree = old_tree_oid.and_then(|oid| peel_to_tree(repo.raw(), oid));
        let new_tree = new_tree_oid.and_then(|oid| peel_to_tree(repo.raw(), oid));
        for s in &statuses {
            if let Some(item) = diff_single_status(
                repo.raw(),
                platform.as_mut(),
                old_tree.as_ref(),
                new_tree.as_ref(),
                repo_root,
                staged,
                worktree_new,
                context,
                mode,
                include_patch,
                include_raw_hunks,
                s,
            ) {
                on_item(item);
            }
        }
    } else {
        let num_workers = rayon::current_num_threads().min(statuses.len()).max(1);
        let shared_repo = repo.raw().clone().into_sync();
        let next_idx = AtomicUsize::new(0);
        let (tx, rx) = mpsc::channel::<(usize, Option<WorkerDiffItem>)>();

        rayon::in_place_scope(|scope| {
            for _ in 0..num_workers {
                let shared = &shared_repo;
                let statuses_ref = &statuses;
                let next = &next_idx;
                let worker_tx = tx.clone();
                scope.spawn(move |_| {
                    let local_repo = shared.to_thread_local();
                    let mut local_platform = local_repo.diff_resource_cache_for_tree_diff().ok();
                    let old_tree = old_tree_oid.and_then(|oid| peel_to_tree(&local_repo, oid));
                    let new_tree = new_tree_oid.and_then(|oid| peel_to_tree(&local_repo, oid));
                    loop {
                        let idx = next.fetch_add(1, Ordering::Relaxed);
                        if idx >= statuses_ref.len() {
                            break;
                        }
                        let res = diff_single_status(
                            &local_repo,
                            local_platform.as_mut(),
                            old_tree.as_ref(),
                            new_tree.as_ref(),
                            repo_root,
                            staged,
                            worktree_new,
                            context,
                            mode,
                            include_patch,
                            include_raw_hunks,
                            &statuses_ref[idx],
                        );
                        if worker_tx.send((idx, res)).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(tx);

            let mut pending: BTreeMap<usize, Option<WorkerDiffItem>> = BTreeMap::new();
            let mut next_emit = 0usize;
            for (idx, item) in rx {
                pending.insert(idx, item);
                while let Some(opt_item) = pending.remove(&next_emit) {
                    if let Some(ready) = opt_item {
                        on_item(ready);
                    }
                    next_emit += 1;
                }
            }
        });
    }

    let mut untracked_skipped = Vec::new();
    if !staged && worktree_new {
        let untracked_paths = repo.untracked_paths(pathspecs)?;
        for rel_buf in untracked_paths {
            let rel = rel_buf.to_string_lossy().into_owned();
            let content_bytes = match fs::read(repo_root.join(&rel_buf)) {
                Ok(b) => b,
                Err(_) => continue,
            };

            if is_binary_buf(&content_bytes) || std::str::from_utf8(&content_bytes).is_err() {
                untracked_skipped.push(rel);
                continue;
            }

            let is_binary =
                is_path_binary_with_platform(platform.as_mut(), repo.raw(), &rel, &content_bytes)
                    || content_bytes.contains(&0);

            let params = FileDiffParams {
                path: &rel,
                old_path: None,
                old_bytes: None,
                new_bytes: Some(&content_bytes),
                status: FileStatus::Untracked,
                old_mode: None,
                new_mode: Some("100644"),
                is_binary,
                context,
                mode,
            };

            let (file, patch) = if include_patch {
                let res = generate_file_diff(params);
                (res.file, res.patch)
            } else {
                (
                    generate_file_diff_ast_with_options(params, include_raw_hunks),
                    String::new(),
                )
            };

            let new_content = if is_binary {
                None
            } else {
                String::from_utf8(content_bytes).ok()
            };

            on_item(WorkerDiffItem {
                file,
                patch,
                old_lookup: rel,
                old_content: None,
                new_content,
            });
        }
    }

    let branch = repo.current_branch();
    Ok(StreamedRepoSummary {
        branch,
        untracked_skipped,
    })
}

/// Stream structured file diffs for a repository using a [`crate::GitCompare`]
/// and separate pathspec slice.
pub fn stream_repository_diffs_compare<F>(
    repo: &crate::Repository,
    compare: &crate::GitCompare,
    pathspecs: &[String],
    context: u32,
    mode: WhitespaceMode,
    on_file: F,
) -> Result<StreamedRepoSummary, crate::GitError>
where
    F: FnMut(StreamedFileDiff),
{
    stream_repository_diffs_compare_with_options(
        repo, compare, pathspecs, context, mode, true, on_file,
    )
}

/// Stream structured file diffs for a repository using a [`crate::GitCompare`]
/// and separate pathspec slice, controlling whether `DiffFile::raw_hunks` is
/// populated.
pub fn stream_repository_diffs_compare_with_options<F>(
    repo: &crate::Repository,
    compare: &crate::GitCompare,
    pathspecs: &[String],
    context: u32,
    mode: WhitespaceMode,
    include_raw_hunks: bool,
    mut on_file: F,
) -> Result<StreamedRepoSummary, crate::GitError>
where
    F: FnMut(StreamedFileDiff),
{
    run_repository_diff_stream(
        repo,
        compare,
        pathspecs,
        context,
        mode,
        false,
        include_raw_hunks,
        |item| {
            on_file(StreamedFileDiff {
                file: item.file,
                old_content: item.old_content,
                new_content: item.new_content,
            });
        },
    )
}

/// Compute unified diff for a repository using a [`crate::GitCompare`] and
/// separate pathspec slice.
pub fn diff_repository_compare(
    repo: &crate::Repository,
    compare: &crate::GitCompare,
    pathspecs: &[String],
    context: u32,
    mode: WhitespaceMode,
) -> Result<RepoDiffResult, crate::GitError> {
    let mut files = Vec::new();
    let mut diff = String::new();
    let mut new_content_map = HashMap::new();
    let mut old_content_map = HashMap::new();

    let summary = run_repository_diff_stream(
        repo,
        compare,
        pathspecs,
        context,
        mode,
        true,
        true,
        |item| {
            if !diff.is_empty() && !diff.ends_with('\n') {
                diff.push('\n');
            }
            diff.push_str(&item.patch);

            if let Some(oc) = item.old_content {
                old_content_map.insert(item.old_lookup, oc);
            }
            if let Some(nc) = item.new_content {
                new_content_map.insert(item.file.path.clone(), nc);
            }

            files.push(item.file);
        },
    )?;

    Ok(RepoDiffResult {
        diff,
        files,
        new_content: new_content_map,
        old_content: old_content_map,
        branch: summary.branch,
        untracked_skipped: summary.untracked_skipped,
    })
}

/// Stream structured file diffs for a repository in deterministic order as
/// parallel workers complete them, without formatting unified patch text.
pub fn stream_repository_diffs<F>(
    repo: &crate::Repository,
    target: &crate::ReviewTarget,
    context: u32,
    mode: WhitespaceMode,
    on_file: F,
) -> Result<StreamedRepoSummary, crate::GitError>
where
    F: FnMut(StreamedFileDiff),
{
    let compare = crate::status::compare_from_review_target(target);
    stream_repository_diffs_compare(repo, &compare, &target.pathspecs, context, mode, on_file)
}

/// Stream structured file diffs for a repository with explicit control over
/// whether `DiffFile::raw_hunks` is populated alongside `DiffFile::hunks`.
pub fn stream_repository_diffs_with_options<F>(
    repo: &crate::Repository,
    target: &crate::ReviewTarget,
    context: u32,
    mode: WhitespaceMode,
    include_raw_hunks: bool,
    on_file: F,
) -> Result<StreamedRepoSummary, crate::GitError>
where
    F: FnMut(StreamedFileDiff),
{
    let compare = crate::status::compare_from_review_target(target);
    stream_repository_diffs_compare_with_options(
        repo,
        &compare,
        &target.pathspecs,
        context,
        mode,
        include_raw_hunks,
        on_file,
    )
}

/// Compute unified diff for a repository against a review target natively.
pub fn diff_repository(
    repo: &crate::Repository,
    target: &crate::ReviewTarget,
    context: u32,
    mode: WhitespaceMode,
) -> Result<RepoDiffResult, crate::GitError> {
    let compare = crate::status::compare_from_review_target(target);
    diff_repository_compare(repo, &compare, &target.pathspecs, context, mode)
}

/// Compute unified diff between two files or two directory trees directly on
/// disk.
pub fn diff_paths(
    old_path: &Path,
    new_path: &Path,
    context: u32,
    mode: WhitespaceMode,
) -> std::io::Result<RepoDiffResult> {
    diff_paths_with_pathspecs(old_path, new_path, &[], context, mode)
}

/// Compute unified diff between two files or two directory trees directly on
/// disk, applying `pathspecs` (including exclusions and materializing exact
/// unchanged file pathspecs as [`FileStatus::Unmodified`]).
pub fn diff_paths_with_pathspecs(
    old_path: &Path,
    new_path: &Path,
    pathspecs: &[String],
    context: u32,
    mode: WhitespaceMode,
) -> std::io::Result<RepoDiffResult> {
    if !old_path.exists() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("path not found: {}", old_path.display()),
        ));
    }
    if !new_path.exists() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("path not found: {}", new_path.display()),
        ));
    }

    if old_path.is_file() && new_path.is_file() {
        let path_str = new_path.to_string_lossy();
        let old_path_str = old_path.to_string_lossy();
        if !pathspecs.is_empty()
            && !pathspecs_match(&path_str, pathspecs)
            && !pathspecs_match(&old_path_str, pathspecs)
        {
            return Ok(RepoDiffResult {
                diff: String::new(),
                files: Vec::new(),
                new_content: HashMap::new(),
                old_content: HashMap::new(),
                branch: None,
                untracked_skipped: Vec::new(),
            });
        }
        let old_bytes = fs::read(old_path)?;
        let new_bytes = fs::read(new_path)?;
        let is_binary = old_bytes.contains(&0) || new_bytes.contains(&0);
        let status = if old_bytes == new_bytes {
            FileStatus::Unmodified
        } else {
            FileStatus::Modified
        };

        let res = generate_file_diff(FileDiffParams {
            path: &path_str,
            old_path: Some(&old_path_str),
            old_bytes: Some(&old_bytes),
            new_bytes: Some(&new_bytes),
            status,
            old_mode: None,
            new_mode: None,
            is_binary,
            context,
            mode,
        });

        let mut new_content_map = HashMap::new();
        let mut old_content_map = HashMap::new();
        if !is_binary {
            if let Ok(text) = String::from_utf8(new_bytes) {
                new_content_map.insert(path_str.to_string(), text);
            }
            if let Ok(text) = String::from_utf8(old_bytes) {
                old_content_map.insert(old_path_str.to_string(), text);
            }
        }

        return Ok(RepoDiffResult {
            diff: res.patch,
            files: vec![res.file],
            new_content: new_content_map,
            old_content: old_content_map,
            branch: None,
            untracked_skipped: Vec::new(),
        });
    }

    if old_path.is_dir() && new_path.is_dir() {
        fn collect_rel_files(
            root: &Path,
            cur: &Path,
            acc: &mut Vec<PathBuf>,
        ) -> std::io::Result<()> {
            for entry in fs::read_dir(cur)? {
                let entry = entry?;
                let path = entry.path();
                let file_name = entry.file_name();
                if file_name == ".git" {
                    continue;
                }
                if path.is_dir() {
                    collect_rel_files(root, &path, acc)?;
                } else if path.is_file()
                    && let Ok(rel) = path.strip_prefix(root)
                {
                    acc.push(rel.to_path_buf());
                }
            }
            Ok(())
        }

        let mut old_files = Vec::new();
        let mut new_files = Vec::new();
        collect_rel_files(old_path, old_path, &mut old_files)?;
        collect_rel_files(new_path, new_path, &mut new_files)?;

        let mut all_paths: BTreeSet<PathBuf> = BTreeSet::new();
        all_paths.extend(old_files);
        all_paths.extend(new_files);

        let explicit_exact_files: HashSet<String> = pathspecs
            .iter()
            .filter(|ps| {
                !pathspec_is_exclude(ps) && !pathspec_is_glob(ps) && !pathspec_has_dir_suffix(ps)
            })
            .map(|ps| pathspec_clean(ps))
            .filter(|clean| !clean.is_empty() && clean != ".")
            .collect();

        let mut files = Vec::new();
        let mut diff = String::new();
        let mut new_content_map = HashMap::new();
        let mut old_content_map = HashMap::new();

        for rel in all_paths {
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            if !pathspecs_match(&rel_str, pathspecs) {
                continue;
            }
            let p_old = old_path.join(&rel);
            let p_new = new_path.join(&rel);

            let has_old = p_old.is_file();
            let has_new = p_new.is_file();

            let old_bytes = if has_old {
                Some(fs::read(&p_old)?)
            } else {
                None
            };
            let new_bytes = if has_new {
                Some(fs::read(&p_new)?)
            } else {
                None
            };

            let (status, is_binary) = match (&old_bytes, &new_bytes) {
                (Some(o), Some(n)) => {
                    let bin = o.contains(&0) || n.contains(&0);
                    if o == n {
                        if explicit_exact_files.contains(&rel_str) {
                            (FileStatus::Unmodified, bin)
                        } else {
                            continue;
                        }
                    } else {
                        (FileStatus::Modified, bin)
                    }
                }
                (None, Some(n)) => (FileStatus::Added, n.contains(&0)),
                (Some(o), None) => (FileStatus::Deleted, o.contains(&0)),
                (None, None) => continue,
            };

            let res = generate_file_diff(FileDiffParams {
                path: &rel_str,
                old_path: None,
                old_bytes: old_bytes.as_deref(),
                new_bytes: new_bytes.as_deref(),
                status,
                old_mode: None,
                new_mode: None,
                is_binary,
                context,
                mode,
            });

            if !diff.is_empty() && !diff.ends_with('\n') {
                diff.push('\n');
            }
            diff.push_str(&res.patch);

            if !is_binary {
                if let Some(nb) = new_bytes
                    && let Ok(text) = String::from_utf8(nb)
                {
                    new_content_map.insert(rel_str.clone(), text);
                }
                if let Some(ob) = old_bytes
                    && let Ok(text) = String::from_utf8(ob)
                {
                    old_content_map.insert(rel_str, text);
                }
            }

            files.push(res.file);
        }

        return Ok(RepoDiffResult {
            diff,
            files,
            new_content: new_content_map,
            old_content: old_content_map,
            branch: None,
            untracked_skipped: Vec::new(),
        });
    }

    Err(std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        format!(
            "cannot diff file with directory: '{}' and '{}'",
            old_path.display(),
            new_path.display()
        ),
    ))
}
