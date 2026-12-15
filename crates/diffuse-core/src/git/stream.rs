use std::{
    collections::HashSet,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use super::{
    blob::load_git_blob, get_current_branch, is_inside_work_tree, load_explicit_unchanged_file,
    synthetic_unmodified_diff, synthetic_unmodified_diff_for_file,
};

///// Progressive streaming producer for git diff and blob retrieval.
/// Directly emits `FileJob`s to `StreamingProducer` as each file's diff chunk
/// is encountered.
#[expect(clippy::too_many_arguments)]
#[tracing::instrument(
    level = "trace",
    skip(paths, producer, meta_tx, notes_db),
    fields(
        repo_root = %repo_root.display(),
        base_args = ?base_args,
        path_count = paths.len(),
        staged,
        context
    )
)]
pub fn stream_git_repo_to_producer(
    repo_root: &Path,
    base_args: &[String],
    paths: &[OsString],
    staged: bool,
    context: usize,
    producer: crate::streaming::StreamingProducer,
    meta_tx: &std::sync::mpsc::Sender<Result<crate::streaming::GitRepoMeta, String>>,
    notes_db: Option<&crate::notes::NotesDB>,
    repo_key: Option<&str>,
    rev_key: Option<&str>,
) {
    let compare = diffuse_git::GitCompare::from_args(base_args, staged);
    stream_git_compare_to_producer(
        repo_root, &compare, paths, context, producer, meta_tx, notes_db, repo_key, rev_key,
    );
}

/// Progressive streaming producer for a typed [`diffuse_git::GitCompare`] and
/// pathspec slice.
#[expect(clippy::too_many_arguments)]
#[tracing::instrument(
    level = "trace",
    skip(paths, producer, meta_tx, notes_db),
    fields(
        repo_root = %repo_root.display(),
        compare = ?compare,
        path_count = paths.len(),
        context
    )
)]
pub fn stream_git_compare_to_producer(
    repo_root: &Path,
    compare: &diffuse_git::GitCompare,
    paths: &[OsString],
    context: usize,
    producer: crate::streaming::StreamingProducer,
    meta_tx: &std::sync::mpsc::Sender<Result<crate::streaming::GitRepoMeta, String>>,
    notes_db: Option<&crate::notes::NotesDB>,
    repo_key: Option<&str>,
    rev_key: Option<&str>,
) {
    if !is_inside_work_tree(repo_root) {
        let _ = meta_tx.send(Err(format!(
            "not a git repository (or any of the parent directories): {}",
            repo_root.display()
        )));
        producer.finish();
        return;
    }

    let branch = get_current_branch(repo_root);
    tracing::info!(branch = %branch, "Streaming git repository diff");

    let mut seen_paths: HashSet<PathBuf> = HashSet::new();
    let refs = compare.to_ref_pair();
    let staged = compare.is_staged();

    let git_repo = match diffuse_git::Repository::open(repo_root)
        .or_else(|_| diffuse_git::Repository::discover(repo_root))
    {
        Ok(r) => r,
        Err(e) => {
            let _ = meta_tx.send(Err(format!("cannot open repository: {e}")));
            producer.finish();
            return;
        }
    };

    let mut file_idx = 0;
    let summary = match diffuse_git::stream_repository_diffs_with_options(
        &git_repo,
        compare,
        paths,
        context as u32,
        diffuse_git::WhitespaceMode::Exact,
        false,
        |item| {
            seen_paths.insert(item.file.path.clone());
            if let Some(ref old) = item.file.old_path {
                seen_paths.insert(old.clone());
            }
            producer.push(crate::streaming::FileJob {
                idx: file_idx,
                file: item.file,
                new_content: item.new_content.map(Arc::new),
                old_content: item.old_content.map(Arc::new),
                diff_fallback: None,
            });
            file_idx += 1;
        },
    ) {
        Ok(s) => s,
        Err(e) => {
            let _ = meta_tx.send(Err(format!("diff repository failed: {e}")));
            producer.finish();
            return;
        }
    };

    // Explicitly named exact file pathspecs that exist unchanged in the target.
    for raw_ps in paths {
        if let Some(unmod) = load_explicit_unchanged_file(
            repo_root,
            &git_repo,
            &refs,
            staged,
            raw_ps,
            paths,
            &seen_paths,
        ) {
            let mut f = crate::parse::DiffFile::new(&unmod.path);
            f.status = crate::parse::FileStatus::Unmodified;
            f.has_file_headers = true;
            f.is_binary = unmod.is_binary;
            f.new_bytes = Some(unmod.byte_len);
            f.old_bytes = Some(unmod.byte_len);
            let synthetic_diff = synthetic_unmodified_diff_for_file(&unmod.path, unmod.is_binary);
            let arc_c = unmod.content.map(Arc::new);
            producer.push(crate::streaming::FileJob {
                idx: file_idx,
                file: f,
                new_content: arc_c.as_ref().map(Arc::clone),
                old_content: arc_c,
                diff_fallback: Some(Arc::new(synthetic_diff)),
            });
            seen_paths.insert(unmod.path);
            file_idx += 1;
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

                if !has_anchor {
                    // No anchoring notes: show the file header and any
                    // unanchored notes, but do not load the file contents as
                    // context.
                    let mut f = crate::parse::DiffFile::new(&file_path);
                    f.status = crate::parse::FileStatus::Unmodified;
                    f.has_file_headers = true;
                    producer.push(crate::streaming::FileJob {
                        idx: file_idx,
                        file: f,
                        new_content: None,
                        old_content: None,
                        diff_fallback: Some(Arc::new(synthetic_unmodified_diff(&file_path))),
                    });
                    seen_paths.insert(file_path);
                    file_idx += 1;
                    continue;
                }

                let mut f = crate::parse::DiffFile::new(&file_path);
                f.status = crate::parse::FileStatus::Unmodified;
                f.has_file_headers = true;
                f.new_bytes = Some(c.len());
                f.old_bytes = Some(c.len());
                let synthetic_diff = synthetic_unmodified_diff(&file_path);
                let arc_c = Arc::new(c);
                producer.push(crate::streaming::FileJob {
                    idx: file_idx,
                    file: f,
                    new_content: Some(Arc::clone(&arc_c)),
                    old_content: Some(arc_c),
                    diff_fallback: Some(Arc::new(synthetic_diff)),
                });
                seen_paths.insert(file_path);
                file_idx += 1;
            }
        }
    }

    let commit_range = compare.commit_range(&git_repo);
    let _ = meta_tx.send(Ok(crate::streaming::GitRepoMeta {
        branch,
        untracked_skipped: summary.untracked_skipped,
        commit_range,
    }));
    producer.finish();
}
