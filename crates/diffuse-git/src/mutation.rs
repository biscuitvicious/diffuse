//! In-process Git index mutation, hunk staging/unstaging/discard, and safety
//! stash checkpoints.

mod apply;
mod checkpoint;
mod discard;
mod snapshot;
mod stage;

pub use apply::apply_hunk_to_buffer;
pub use checkpoint::{create_stash_checkpoint, default_signature};
pub(crate) use checkpoint::{index_mode_to_entry_kind, open_or_create_index};
pub use discard::{discard_file, discard_hunk};
pub use snapshot::{
    IndexEntrySnapshot, WorktreeFileSnapshot, restore_index_entry, restore_worktree_file,
    snapshot_index_entry, snapshot_worktree_file,
};
pub use stage::{stage_file, stage_hunk, unstage_file, unstage_hunk};

#[cfg(test)]
mod tests {
    use std::fs;

    use crate::{
        GitCompare, Repository,
        diff::{WhitespaceMode, diff_repository},
        testing::{commit_files, init_repo},
    };

    use super::*;

    #[test]
    fn test_mutation_stage_and_unstage_flow() {
        let dir = tempfile::tempdir().unwrap();
        let repo = init_repo(dir.path()).unwrap();
        let base_code = "\
fn one() {}
// padding 1
// padding 2
// padding 3
// padding 4
// padding 5
// padding 6
// padding 7
// padding 8
// padding 9
// padding 10
fn two() {}
";
        commit_files(&repo, "init", &[("code.rs", base_code)]).unwrap();

        // Modify code.rs: two separate functions modified
        let mod_code = "\
fn one() {
    println!(\"one\");
}
// padding 1
// padding 2
// padding 3
// padding 4
// padding 5
// padding 6
// padding 7
// padding 8
// padding 9
// padding 10
fn two() {
    println!(\"two\");
}
";
        fs::write(dir.path().join("code.rs"), mod_code).unwrap();

        let repo = Repository::open(dir.path()).unwrap();

        // Generate diff between index and worktree
        let res =
            diff_repository(&repo, &GitCompare::Worktree, &[], 0, WhitespaceMode::Exact).unwrap();
        assert_eq!(res.files.len(), 1);
        let f = &res.files[0];
        assert_eq!(f.hunks.len(), 2);

        // 1. Stage only hunk 0
        stage_hunk(&repo, "code.rs", &f.hunks[0]).unwrap();

        // Verify index now contains hunk 0 applied, but NOT hunk 1
        let index_blob = repo.load_index_blob("code.rs").unwrap();
        let index_text = String::from_utf8(index_blob.data).unwrap();
        assert!(index_text.contains("println!(\"one\");"));
        assert!(!index_text.contains("println!(\"two\");"));

        // 2. Unstage hunk 0 back
        unstage_hunk(&repo, "code.rs", &f.hunks[0]).unwrap();
        let index_blob = repo.load_index_blob("code.rs").unwrap();
        let index_text = String::from_utf8(index_blob.data).unwrap();
        assert_eq!(index_text, base_code);

        // 3. Stage whole file
        stage_file(&repo, "code.rs").unwrap();
        let index_blob = repo.load_index_blob("code.rs").unwrap();
        let index_text = String::from_utf8(index_blob.data).unwrap();
        assert!(index_text.contains("println!(\"one\");"));
        assert!(index_text.contains("println!(\"two\");"));

        // 4. Unstage whole file
        unstage_file(&repo, "code.rs").unwrap();
        let index_blob = repo.load_index_blob("code.rs").unwrap();
        let index_text = String::from_utf8(index_blob.data).unwrap();
        assert_eq!(index_text, base_code);

        // 5. Discard hunk 0 from worktree
        let stash = discard_hunk(&repo, "code.rs", &f.hunks[0]).unwrap();
        assert!(stash.is_some());
        let worktree_text = fs::read_to_string(dir.path().join("code.rs")).unwrap();
        assert!(!worktree_text.contains("println!(\"one\");"));
        assert!(worktree_text.contains("println!(\"two\");"));

        // 6. Discard whole file
        let stash2 = discard_file(&repo, "code.rs").unwrap();
        assert!(stash2.is_some());
        let worktree_text = fs::read_to_string(dir.path().join("code.rs")).unwrap();
        assert_eq!(worktree_text, base_code);
    }
}
