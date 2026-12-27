use std::{fs, path::Path};

use diffuse_parse::Hunk;
use gix::bstr::ByteSlice;

use super::{
    apply::apply_hunk_to_buffer,
    checkpoint::{entry_kind_to_index_mode, file_stat, open_or_create_index},
};
use crate::{Repository, path::path_to_bstring};

/// Stage a whole file from the working tree into the Git index (`git add --
/// <path>`).
pub fn stage_file(repo: &Repository, file_path: impl AsRef<Path>) -> Result<(), String> {
    let file_path = file_path.as_ref();
    let work_dir = repo
        .work_dir()
        .ok_or_else(|| "cannot stage in bare repository".to_string())?;
    let full_path = work_dir.join(file_path);
    let bpath_buf = path_to_bstring(file_path);
    let bpath = bpath_buf.as_bstr();

    let mut index = open_or_create_index(repo.raw())?;

    if full_path.exists() {
        let bytes = fs::read(&full_path)
            .map_err(|e| format!("failed to read file '{}': {e}", file_path.display()))?;
        let blob_id = repo
            .raw()
            .write_blob(&bytes)
            .map_err(|e| format!("failed to write blob: {e}"))?;

        #[cfg(unix)]
        let mode = if let Ok(m) = fs::symlink_metadata(&full_path) {
            use std::os::unix::fs::PermissionsExt;
            if m.permissions().mode() & 0o111 != 0 {
                gix::index::entry::Mode::FILE_EXECUTABLE
            } else {
                gix::index::entry::Mode::FILE
            }
        } else {
            gix::index::entry::Mode::FILE
        };
        #[cfg(not(unix))]
        let mode = gix::index::entry::Mode::FILE;

        let stat = file_stat(&full_path);

        if let Ok(entry_idx) = index.entry_index_by_path(bpath) {
            let entry = &mut index.entries_mut()[entry_idx];
            entry.id = blob_id.detach();
            entry.mode = mode;
            entry.stat = stat;
        } else {
            index.dangerously_push_entry(
                stat,
                blob_id.detach(),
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

/// Unstage a whole file from the Git index back to HEAD (`git reset -q --
/// <path>`).
pub fn unstage_file(repo: &Repository, file_path: impl AsRef<Path>) -> Result<(), String> {
    let file_path = file_path.as_ref();
    let bpath_buf = path_to_bstring(file_path);
    let bpath = bpath_buf.as_bstr();

    let mut index = open_or_create_index(repo.raw())?;

    let head_entry = {
        let head_commit = repo.raw().head_commit().ok();
        let head_tree = head_commit.as_ref().and_then(|c| c.tree().ok());
        head_tree.as_ref().and_then(|t| {
            t.lookup_entry_by_path(file_path).ok().flatten().map(|e| {
                let mode = entry_kind_to_index_mode(e.mode().into());
                let id = e.id().detach();
                (mode, id)
            })
        })
    };

    if let Some((mode, id)) = head_entry {
        if let Ok(entry_idx) = index.entry_index_by_path(bpath) {
            let entry = &mut index.entries_mut()[entry_idx];
            entry.id = id;
            entry.mode = mode;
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

/// Stage a single hunk from unstaged changes into the Git index.
pub fn stage_hunk(
    repo: &Repository,
    file_path: impl AsRef<Path>,
    hunk: &Hunk,
) -> Result<(), String> {
    let file_path = file_path.as_ref();
    let base_bytes =
        crate::objects::load_index_blob_bytes(repo.raw(), file_path).unwrap_or_default();

    let new_bytes = apply_hunk_to_buffer(&base_bytes, hunk, false)?;

    let blob_id = repo
        .raw()
        .write_blob(&new_bytes)
        .map_err(|e| format!("failed to write blob: {e}"))?;

    let bpath_buf = path_to_bstring(file_path);
    let bpath = bpath_buf.as_bstr();
    let mut index = open_or_create_index(repo.raw())?;

    let work_dir = repo.work_dir();
    let full_path = work_dir.map(|w| w.join(file_path));

    // Clear the cached working-tree stat whenever the index blob is patched
    // independently of the full file on disk; copying the working-tree stat
    // would cause git to treat the file as clean and hide remaining unstaged
    // hunks.
    if let Ok(entry_idx) = index.entry_index_by_path(bpath) {
        let entry = &mut index.entries_mut()[entry_idx];
        entry.id = blob_id.detach();
        entry.stat = gix::index::entry::Stat::default();
    } else {
        #[cfg(unix)]
        let mode = if let Some(m) = full_path
            .as_ref()
            .and_then(|p| fs::symlink_metadata(p).ok())
        {
            use std::os::unix::fs::PermissionsExt;
            if m.permissions().mode() & 0o111 != 0 {
                gix::index::entry::Mode::FILE_EXECUTABLE
            } else {
                gix::index::entry::Mode::FILE
            }
        } else {
            gix::index::entry::Mode::FILE
        };
        #[cfg(not(unix))]
        let mode = {
            let _ = &full_path;
            gix::index::entry::Mode::FILE
        };

        index.dangerously_push_entry(
            gix::index::entry::Stat::default(),
            blob_id.detach(),
            gix::index::entry::Flags::empty(),
            mode,
            bpath,
        );
        index.sort_entries();
    }

    index.remove_tree();
    index
        .write(Default::default(), Default::default())
        .map_err(|e| format!("failed to write git index: {e}"))?;

    Ok(())
}

/// Unstage a single hunk from the Git index back to HEAD.
pub fn unstage_hunk(
    repo: &Repository,
    file_path: impl AsRef<Path>,
    hunk: &Hunk,
) -> Result<(), String> {
    let file_path = file_path.as_ref();
    let index_bytes = crate::objects::load_index_blob_bytes(repo.raw(), file_path)
        .ok_or_else(|| format!("file '{}' is not in index", file_path.display()))?;

    let reverted_bytes = apply_hunk_to_buffer(&index_bytes, hunk, true)?;

    let head_blob = {
        let head_commit = repo.raw().head_commit().ok();
        let head_tree = head_commit.as_ref().and_then(|c| c.tree().ok());
        head_tree.as_ref().and_then(|t| {
            t.lookup_entry_by_path(file_path)
                .ok()
                .flatten()
                .and_then(|e| {
                    let id = e.id().detach();
                    repo.raw().find_blob(id).ok().map(|b| (id, b.data.to_vec()))
                })
        })
    };

    let bpath_buf = path_to_bstring(file_path);
    let bpath = bpath_buf.as_bstr();
    let mut index = open_or_create_index(repo.raw())?;

    let entry_idx = index
        .entry_index_by_path(bpath)
        .map_err(|_| format!("entry '{}' not found in index", file_path.display()))?;

    let new_id = if let Some((head_id, ref head_data)) = head_blob {
        if head_data == &reverted_bytes {
            Some(head_id)
        } else {
            Some(
                repo.raw()
                    .write_blob(&reverted_bytes)
                    .map_err(|e| format!("failed to write blob: {e}"))?
                    .detach(),
            )
        }
    } else if reverted_bytes.is_empty() {
        index.remove_entry_at_index(entry_idx);
        None
    } else {
        Some(
            repo.raw()
                .write_blob(&reverted_bytes)
                .map_err(|e| format!("failed to write blob: {e}"))?
                .detach(),
        )
    };

    if let Some(id) = new_id {
        let entry = &mut index.entries_mut()[entry_idx];
        entry.id = id;
        // Clear cached stat so git/diffuse re-hash the working-tree file
        // instead of treating stale pre-unstage stat as clean.
        entry.stat = gix::index::entry::Stat::default();
    }

    index.remove_tree();
    index
        .write(Default::default(), Default::default())
        .map_err(|e| format!("failed to write git index: {e}"))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{ffi::OsString, fs};

    use crate::{
        GitCompare, Repository,
        diff::{WhitespaceMode, diff_repository},
        testing::{commit_files, init_repo},
    };

    use super::*;

    #[test]
    fn test_stage_and_unstage_hunk_do_not_poison_index_stat_cache() {
        let dir = tempfile::tempdir().unwrap();
        let base_code = "\
fn one() {
    println!(\"1\");
}
// pad 1
// pad 2
// pad 3
// pad 4
// pad 5
// pad 6
// pad 7
// pad 8
fn two() {
    println!(\"2\");
}
";
        let mod_code = "\
fn one() {
    println!(\"one\");
}
// pad 1
// pad 2
// pad 3
// pad 4
// pad 5
// pad 6
// pad 7
// pad 8
fn two() {
    println!(\"two\");
}
";
        let init = init_repo(dir.path()).unwrap();
        commit_files(&init, "init", &[("code.rs", base_code)]).unwrap();
        fs::write(dir.path().join("code.rs"), mod_code).unwrap();

        let repo = Repository::open(dir.path()).unwrap();
        let initial =
            diff_repository(&repo, &GitCompare::Worktree, &[], 0, WhitespaceMode::Exact).unwrap();
        assert_eq!(initial.files.len(), 1);
        let hunks = &initial.files[0].hunks;
        assert_eq!(hunks.len(), 2);

        let assert_stat_cleared = |repo: &Repository, path: &str| {
            let index = repo.raw().open_index().unwrap();
            let entry = index
                .entry_by_path(gix::bstr::BStr::new(path.as_bytes()))
                .unwrap_or_else(|| panic!("expected index entry for {path}"));
            assert_eq!(
                entry.stat,
                gix::index::entry::Stat::default(),
                "index stat cache for '{path}' must be cleared after partial index mutation"
            );
        };

        // 1. Stage only hunk 0: worktree diff MUST still show hunk 1 and index
        //    stat must be cleared so non-racy stat checks cannot hide remaining
        //    hunks.
        stage_hunk(&repo, "code.rs", &hunks[0]).unwrap();
        assert_stat_cleared(&repo, "code.rs");
        let wt_after_stage =
            diff_repository(&repo, &GitCompare::Worktree, &[], 0, WhitespaceMode::Exact).unwrap();
        assert_eq!(
            wt_after_stage.files.len(),
            1,
            "staging hunk 0 must leave hunk 1 visible in worktree diff"
        );
        assert_eq!(wt_after_stage.files[0].hunks.len(), 1);

        let staged_after_stage =
            diff_repository(&repo, &GitCompare::Staged, &[], 0, WhitespaceMode::Exact).unwrap();
        assert_eq!(staged_after_stage.files.len(), 1);
        assert_eq!(staged_after_stage.files[0].hunks.len(), 1);

        // 2. Unstage hunk 0 back to HEAD: index stat must be cleared and
        //    worktree diff MUST show both hunks again.
        unstage_hunk(&repo, "code.rs", &staged_after_stage.files[0].hunks[0]).unwrap();
        assert_stat_cleared(&repo, "code.rs");
        let wt_after_unstage =
            diff_repository(&repo, &GitCompare::Worktree, &[], 0, WhitespaceMode::Exact).unwrap();
        assert_eq!(
            wt_after_unstage.files.len(),
            1,
            "unstaging hunk 0 must keep worktree changes visible"
        );
        assert_eq!(wt_after_unstage.files[0].hunks.len(), 2);

        // 3. Stage the whole file (legitimately populates index stat from
        //    disk), then unstage hunk 0 (partial revert where index != HEAD):
        //    index stat must be cleared and worktree diff MUST show hunk 0.
        stage_file(&repo, "code.rs").unwrap();
        let staged_all =
            diff_repository(&repo, &GitCompare::Staged, &[], 0, WhitespaceMode::Exact).unwrap();
        assert_eq!(staged_all.files[0].hunks.len(), 2);
        unstage_hunk(&repo, "code.rs", &staged_all.files[0].hunks[0]).unwrap();
        assert_stat_cleared(&repo, "code.rs");
        let wt_after_partial_unstage =
            diff_repository(&repo, &GitCompare::Worktree, &[], 0, WhitespaceMode::Exact).unwrap();
        assert_eq!(
            wt_after_partial_unstage.files.len(),
            1,
            "partial unstage after stage_file must reveal unstaged hunk in worktree diff"
        );
        assert_eq!(wt_after_partial_unstage.files[0].hunks.len(), 1);

        // 4. Untracked file (no HEAD blob): stage a single hunk via
        //    `stage_hunk` (new index entry), then stage whole file and unstage
        //    just line2 (non-HEAD non-empty revert).
        let new_file = dir.path().join("new.rs");
        fs::write(&new_file, "line1\nline2\n").unwrap();
        let parsed_add = diffuse_parse::parse_diff(
            "diff --git a/new.rs b/new.rs\n--- /dev/null\n+++ b/new.rs\n@@ -0,0 +1,1 @@\n+line1\n",
        )
        .unwrap();
        stage_hunk(&repo, "new.rs", &parsed_add[0].hunks[0]).unwrap();
        assert_stat_cleared(&repo, "new.rs");
        let wt_new = diff_repository(
            &repo,
            &GitCompare::Worktree,
            &[OsString::from("new.rs")],
            0,
            WhitespaceMode::Exact,
        )
        .unwrap();
        assert_eq!(
            wt_new.files.len(),
            1,
            "partially staged new file must still show unstaged line2 in worktree diff"
        );

        // Stage whole new file, then unstage just line2 (non-HEAD non-empty
        // revert).
        stage_file(&repo, "new.rs").unwrap();
        let parsed_line2 = diffuse_parse::parse_diff(
            "diff --git a/new.rs b/new.rs\n--- a/new.rs\n+++ b/new.rs\n@@ -1,1 +1,2 @@\n line1\n+line2\n",
        )
        .unwrap();
        unstage_hunk(&repo, "new.rs", &parsed_line2[0].hunks[0]).unwrap();
        assert_stat_cleared(&repo, "new.rs");
        let wt_new_after_unstage = diff_repository(
            &repo,
            &GitCompare::Worktree,
            &[OsString::from("new.rs")],
            0,
            WhitespaceMode::Exact,
        )
        .unwrap();
        assert_eq!(
            wt_new_after_unstage.files.len(),
            1,
            "unstaging hunk from non-HEAD file must reveal unstaged line2 in worktree diff"
        );
    }
}
