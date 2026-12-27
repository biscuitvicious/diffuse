//! Pre-mutation snapshots and restore helpers for in-session Git undo.

use std::{
    fs,
    path::{Path, PathBuf},
};

use gix::bstr::ByteSlice;

use super::checkpoint::open_or_create_index;
use crate::{Repository, path::path_to_bstring};

/// Pre-mutation snapshot of a single file entry in the Git index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexEntrySnapshot {
    pub path: PathBuf,
    pub entry: Option<(gix::index::entry::Mode, gix::ObjectId)>,
}

/// Pre-mutation snapshot of a single file in the working tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreeFileSnapshot {
    pub path: PathBuf,
    /// `None` if the file did not exist before the mutation.
    pub content: Option<Vec<u8>>,
    /// Unix file permission bits when available and `content` is `Some`.
    #[cfg(unix)]
    pub mode: Option<u32>,
}

/// Capture the current index entry for `file_path` (or `None` if absent).
pub fn snapshot_index_entry(
    repo: &Repository,
    file_path: impl AsRef<Path>,
) -> Result<IndexEntrySnapshot, String> {
    let file_path = file_path.as_ref();
    let bpath_buf = path_to_bstring(file_path);
    let bpath = bpath_buf.as_bstr();
    let index = open_or_create_index(repo.raw())?;
    let entry = index.entry_index_by_path(bpath).ok().map(|idx| {
        let e = &index.entries()[idx];
        (e.mode, e.id)
    });
    Ok(IndexEntrySnapshot {
        path: file_path.to_path_buf(),
        entry,
    })
}

/// Restore a single file's Git index entry from a previously captured snapshot.
pub fn restore_index_entry(repo: &Repository, snapshot: &IndexEntrySnapshot) -> Result<(), String> {
    let bpath_buf = path_to_bstring(&snapshot.path);
    let bpath = bpath_buf.as_bstr();
    let mut index = open_or_create_index(repo.raw())?;

    if let Some((mode, id)) = snapshot.entry {
        if let Ok(entry_idx) = index.entry_index_by_path(bpath) {
            let entry = &mut index.entries_mut()[entry_idx];
            entry.id = id;
            entry.mode = mode;
            // Clear cached stat so git/diffuse re-hash the working-tree file.
            entry.stat = gix::index::entry::Stat::default();
        } else {
            index.dangerously_push_entry(
                gix::index::entry::Stat::default(),
                id,
                gix::index::entry::Flags::empty(),
                mode,
                bpath,
            );
            index.sort_entries();
        }
    } else if let Ok(entry_idx) = index.entry_index_by_path(bpath) {
        index.remove_entry_at_index(entry_idx);
    }

    index.remove_tree();
    index
        .write(Default::default(), Default::default())
        .map_err(|e| format!("failed to write git index: {e}"))?;
    Ok(())
}

/// Capture the current working-tree bytes (and Unix mode) for `file_path`.
pub fn snapshot_worktree_file(
    repo: &Repository,
    file_path: impl AsRef<Path>,
) -> Result<WorktreeFileSnapshot, String> {
    let file_path = file_path.as_ref();
    let work_dir = repo
        .work_dir()
        .ok_or_else(|| "cannot snapshot in bare repository".to_string())?;
    let full_path = work_dir.join(file_path);

    if !full_path.exists() {
        return Ok(WorktreeFileSnapshot {
            path: file_path.to_path_buf(),
            content: None,
            #[cfg(unix)]
            mode: None,
        });
    }

    let content = fs::read(&full_path)
        .map_err(|e| format!("failed to read file '{}': {e}", file_path.display()))?;
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        fs::symlink_metadata(&full_path)
            .ok()
            .map(|m| m.permissions().mode())
    };
    Ok(WorktreeFileSnapshot {
        path: file_path.to_path_buf(),
        content: Some(content),
        #[cfg(unix)]
        mode,
    })
}

/// Restore a working-tree file from a previously captured snapshot.
pub fn restore_worktree_file(
    repo: &Repository,
    snapshot: &WorktreeFileSnapshot,
) -> Result<(), String> {
    let work_dir = repo
        .work_dir()
        .ok_or_else(|| "cannot restore in bare repository".to_string())?;
    let full_path = work_dir.join(&snapshot.path);

    match &snapshot.content {
        Some(bytes) => {
            if let Some(parent) = full_path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            fs::write(&full_path, bytes)
                .map_err(|e| format!("failed to write file '{}': {e}", snapshot.path.display()))?;
            #[cfg(unix)]
            if let Some(mode) = snapshot.mode {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&full_path, fs::Permissions::from_mode(mode));
            }
        }
        None => {
            if full_path.exists() {
                fs::remove_file(&full_path).map_err(|e| {
                    format!("failed to remove file '{}': {e}", snapshot.path.display())
                })?;
            }
        }
    }

    Ok(())
}
