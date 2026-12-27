//! Interactive Git Actions for Diffuse TUI (stage, unstage, discard, reload).

use std::{ffi::OsString, path::PathBuf};

use diffuse_git::mutation;

use crate::core::{
    ENGINE_CONTEXT, GitCompare, PipelineOptions,
    git::{load_git_compare_subset_with_notes, load_git_compare_with_notes},
    pipeline::run_pipeline_full,
};

use super::app::AppState;

/// Parse old and new starting line numbers from a unified diff hunk header.
pub fn parse_hunk_header(line: &str) -> Option<(u32, u32)> {
    // @@ -old,count +new,count @@
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.len() < 3 || parts[0] != "@@" {
        return None;
    }
    let old_part = parts[1].strip_prefix('-')?;
    let old_start = old_part.split(',').next()?.parse::<u32>().ok()?;

    let new_part = parts[2].strip_prefix('+')?;
    let new_start = new_part.split(',').next()?.parse::<u32>().ok()?;

    Some((old_start, new_start))
}

/// Capture the current Git index entry for the active file before a mutation.
pub fn snapshot_current_index(state: &AppState) -> Result<mutation::IndexEntrySnapshot, String> {
    let Some((repo_root, _)) = state.spec.git_subject() else {
        return Err("not in a git repository review".into());
    };
    let f = state
        .current_file()
        .ok_or_else(|| "no active file".to_string())?;
    let repo = diffuse_git::Repository::open(repo_root)
        .map_err(|e| format!("failed to open git repo: {e}"))?;
    mutation::snapshot_index_entry(&repo, &f.path)
}

/// Capture the current working-tree file before a discard mutation.
pub fn snapshot_current_worktree(
    state: &AppState,
) -> Result<mutation::WorktreeFileSnapshot, String> {
    let Some((repo_root, _)) = state.spec.git_subject() else {
        return Err("not in a git repository review".into());
    };
    let f = state
        .current_file()
        .ok_or_else(|| "no active file".to_string())?;
    let repo = diffuse_git::Repository::open(repo_root)
        .map_err(|e| format!("failed to open git repo: {e}"))?;
    mutation::snapshot_worktree_file(&repo, &f.path)
}

/// Stage the current hunk or whole file (`s`/`S`).
pub fn stage_action(state: &mut AppState, whole_file: bool) -> Result<(), String> {
    let Some((repo_root, _)) = state.spec.git_subject() else {
        return Err("cannot stage: not in a git repository review".into());
    };
    let f = state
        .current_file()
        .ok_or_else(|| "no active file".to_string())?;
    let repo = diffuse_git::Repository::open(repo_root)
        .map_err(|e| format!("failed to open git repo: {e}"))?;

    if whole_file {
        mutation::stage_file(&repo, &f.path)
    } else {
        let hi = state
            .current_hunk()
            .ok_or_else(|| "cannot find active hunk for staging".to_string())?;
        let hunk = f
            .hunks
            .get(hi)
            .ok_or_else(|| "current hunk index out of bounds in f.hunks".to_string())?
            .reconstruct();
        mutation::stage_hunk(&repo, &f.path, &hunk)
    }
}

/// Unstage the current hunk or whole file (`u`/`U`).
pub fn unstage_action(state: &mut AppState, whole_file: bool) -> Result<(), String> {
    let Some((repo_root, _)) = state.spec.git_subject() else {
        return Err("cannot unstage: not in a git repository review".into());
    };
    let f = state
        .current_file()
        .ok_or_else(|| "no active file".to_string())?;
    let repo = diffuse_git::Repository::open(repo_root)
        .map_err(|e| format!("failed to open git repo: {e}"))?;

    if whole_file {
        mutation::unstage_file(&repo, &f.path)
    } else {
        let hi = state
            .current_hunk()
            .ok_or_else(|| "cannot find active hunk for unstaging".to_string())?;
        let hunk = f
            .hunks
            .get(hi)
            .ok_or_else(|| "current hunk index out of bounds in f.hunks".to_string())?
            .reconstruct();
        mutation::unstage_hunk(&repo, &f.path, &hunk)
    }
}

/// Discard changes in the current hunk or whole file (`x`/`X`).
/// Creates a safety stash checkpoint before discarding.
pub fn discard_action(state: &mut AppState, whole_file: bool) -> Result<Option<String>, String> {
    let Some((repo_root, _)) = state.spec.git_subject() else {
        return Err("cannot discard: not in a git repository review".into());
    };
    let f = state
        .current_file()
        .ok_or_else(|| "no active file".to_string())?;
    let repo = diffuse_git::Repository::open(repo_root)
        .map_err(|e| format!("failed to open git repo: {e}"))?;

    if whole_file {
        mutation::discard_file(&repo, &f.path)
    } else {
        let hi = state
            .current_hunk()
            .ok_or_else(|| "cannot find active hunk for discard".to_string())?;
        let hunk = f
            .hunks
            .get(hi)
            .ok_or_else(|| "current hunk index out of bounds in f.hunks".to_string())?
            .reconstruct();
        mutation::discard_hunk(&repo, &f.path, &hunk)
    }
}

/// Reload the git repository diff and re-anchor state onto the active line.
pub fn reload_diff(state: &mut AppState) -> Result<(), String> {
    let Some((repo_root, compare)) = state.spec.git_subject() else {
        return Err("cannot reload diff: not in a git repository review".into());
    };
    let repo_root = repo_root.to_path_buf();
    let compare = compare.clone();
    let notes_db = state.visible_notes_db();

    let git_res = load_git_compare_with_notes(
        &repo_root,
        &compare,
        &state.spec.paths,
        ENGINE_CONTEXT,
        Some(&notes_db),
        state.spec.repo_key(),
        state.spec.rev_key(),
    )
    .map_err(|e| format!("failed to reload git repo: {e}"))?;

    let pipeline_opts = PipelineOptions::default()
        .with_notes(
            Some(state.notes.clone()),
            state.spec.repo_key().map(ToString::to_string),
            state.spec.rev_key().map(ToString::to_string),
        )
        .with_expand_lines(state.expand_lines);
    let mut new_out = run_pipeline_full(
        &git_res.diff,
        Some(git_res.new_content),
        Some(git_res.old_content),
        pipeline_opts,
    );
    new_out.branch = git_res.branch;
    new_out.untracked_skipped = git_res.untracked_skipped;
    state.commit_range = git_res.commit_range;

    state.reload(new_out);
    Ok(())
}

/// Reload a specific subset of files in the git repository diff and re-anchor
/// state. Returns the number of files checked/reloaded.
pub fn reload_specific_files(state: &mut AppState, paths: &[PathBuf]) -> Result<usize, String> {
    if paths.is_empty() {
        return Ok(0);
    }
    let Some((repo_root, compare)) = state.spec.git_subject() else {
        return Err("cannot reload files: not in a git repository review".into());
    };
    let repo_root = repo_root.to_path_buf();
    let compare = compare.clone();
    let notes_db = state.visible_notes_db();
    let os_paths: Vec<OsString> = paths.iter().map(|p| p.as_os_str().to_os_string()).collect();

    let git_res = load_git_compare_subset_with_notes(
        &repo_root,
        &compare,
        &os_paths,
        &state.spec.paths,
        ENGINE_CONTEXT,
        Some(&notes_db),
        state.spec.repo_key(),
        state.spec.rev_key(),
    )
    .map_err(|e| format!("failed to reload git repo: {e}"))?;

    let pipeline_opts = PipelineOptions::default()
        .with_notes(
            Some(state.notes.clone()),
            state.spec.repo_key().map(ToString::to_string),
            state.spec.rev_key().map(ToString::to_string),
        )
        .with_expand_lines(state.expand_lines);
    let mut new_out = run_pipeline_full(
        &git_res.diff,
        Some(git_res.new_content),
        Some(git_res.old_content),
        pipeline_opts,
    );
    new_out.branch = git_res.branch;
    new_out.untracked_skipped = git_res.untracked_skipped;
    state.commit_range = git_res.commit_range;

    let checked_count = paths.len();
    state.reload_files(new_out.files, paths);
    Ok(checked_count)
}

/// Toggle between viewing staged changes and unstaged working tree changes.
/// Always switches the view, even when the target side has no changes (the
/// empty view then follows the filesystem watcher). Returns an error only when
/// viewing a commit range, or if the git repository cannot be loaded.
pub fn toggle_staged_action(state: &mut AppState) -> Result<(), String> {
    let Some((repo_root, compare)) = state.spec.git_subject() else {
        return Err("cannot toggle staged: not in a git repository review".into());
    };
    if state.commit_range.is_some() {
        return Err("cannot switch between staged and unstaged when viewing a commit range".into());
    }
    let next_compare = match compare {
        GitCompare::Worktree => GitCompare::Staged,
        GitCompare::Staged => GitCompare::Worktree,
        GitCompare::RevToWorktree { .. } | GitCompare::Range { .. } => {
            return Err(
                "cannot switch between staged and unstaged when viewing a commit range".into(),
            );
        }
    };
    let repo_root = repo_root.to_path_buf();
    let notes_db = state.visible_notes_db();

    let git_res = load_git_compare_with_notes(
        &repo_root,
        &next_compare,
        &state.spec.paths,
        ENGINE_CONTEXT,
        Some(&notes_db),
        state.spec.repo_key(),
        state.spec.rev_key(),
    )
    .map_err(|e| format!("failed to reload git repo: {e}"))?;

    let pipeline_opts = PipelineOptions::default()
        .with_notes(
            Some(state.notes.clone()),
            state.spec.repo_key().map(ToString::to_string),
            state.spec.rev_key().map(ToString::to_string),
        )
        .with_expand_lines(state.expand_lines);
    let mut new_out = run_pipeline_full(
        &git_res.diff,
        Some(git_res.new_content),
        Some(git_res.old_content),
        pipeline_opts,
    );
    new_out.branch = git_res.branch;
    new_out.untracked_skipped = git_res.untracked_skipped;

    if let Some((_, cmp)) = state.spec.git_subject_mut() {
        *cmp = next_compare;
    }
    state.commit_range = git_res.commit_range;
    state.reload(new_out);

    Ok(())
}

#[cfg(test)]
mod tests;
