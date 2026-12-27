//! Pure Gitoxide repository operations, revision resolution, tree diffing,
//! and index mutation for diffuse.

pub mod diff;
pub mod mutation;
pub mod objects;
pub mod path;
pub mod repository;
pub mod status;
pub mod testing;
pub mod types;

pub use diff::{
    FileDiffParams, FileDiffResult, RepoDiffResult, StreamedFileDiff, StreamedRepoSummary,
    WhitespaceMode, diff_buffers, diff_buffers_ast, diff_paths, diff_paths_with_pathspecs,
    diff_repository, diff_text, generate_file_diff, generate_file_diff_ast,
    generate_file_diff_ast_with_options, stream_repository_diffs,
    stream_repository_diffs_with_options,
};
pub use mutation::{
    apply_hunk_to_buffer, create_stash_checkpoint, discard_file, discard_hunk, stage_file,
    stage_hunk, unstage_file, unstage_hunk,
};
pub use repository::{Repository, RevisionCandidate, RevisionKind};
pub use status::{GitFileStatus, PathspecCandidates, UntrackedOutput, pathspecs_match};
pub use types::{
    GitBlob, GitCompare, GitDiffOptions, GitError, RefPair, Repo, RevisionRange,
    parse_git_rev_and_pathspecs,
};

#[cfg(test)]
mod tests {
    // macOS APFS rejects invalid UTF-8 bytes in on-disk filenames (`EILSEQ`).
    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn test_non_utf8_untracked_file_reads_and_completes_losslessly() {
        use std::{
            ffi::OsStr,
            fs,
            os::unix::ffi::OsStrExt,
            path::{Path, PathBuf},
        };

        use super::*;

        let tmp = tempfile::tempdir().unwrap();
        let repo = testing::init_repo(tmp.path()).unwrap();
        testing::commit_files(&repo, "init", &[("README.md", "hi\n")]).unwrap();

        let raw_name = OsStr::from_bytes(b"notes_\xff.txt");
        let raw_path = tmp.path().join(raw_name);
        fs::write(&raw_path, "hello raw bytes\n").unwrap();

        // `untracked_paths` returns the exact byte path so disk reads succeed.
        let untracked = repo.untracked_paths(&[]).unwrap();
        assert_eq!(untracked, vec![PathBuf::from(raw_name)]);

        let out = repo.untracked_files(&[]).unwrap();
        assert_eq!(
            out.files.len(),
            1,
            "untracked non-UTF-8 filename must be read and diffed rather than dropped with ENOENT"
        );
        assert_eq!(out.files[0].path, Path::new(raw_name));

        // `stage_file`, `status_staged`, `diff_repository`, and `discard_file`
        // operate losslessly on non-UTF-8 paths.
        stage_file(&repo, Path::new(raw_name)).unwrap();
        let staged = repo.status_staged(&[raw_name.to_os_string()]).unwrap();
        assert_eq!(staged.len(), 1);
        assert_eq!(staged[0].path, Path::new(raw_name));

        fs::write(&raw_path, "modified raw bytes\n").unwrap();
        let wt_diff = diff_repository(
            &repo,
            &GitCompare::Worktree,
            &[raw_name.to_os_string()],
            3,
            WhitespaceMode::Exact,
        )
        .unwrap();
        assert_eq!(wt_diff.files.len(), 1);
        assert_eq!(wt_diff.files[0].path, Path::new(raw_name));
        assert_eq!(
            wt_diff
                .new_content
                .get(Path::new(raw_name))
                .map(String::as_str),
            Some("modified raw bytes\n")
        );

        discard_file(&repo, Path::new(raw_name)).unwrap();
        assert_eq!(fs::read_to_string(&raw_path).unwrap(), "hello raw bytes\n");
        unstage_file(&repo, Path::new(raw_name)).unwrap();

        // `pathspec_candidates` preserves raw bytes losslessly for shell
        // completion.
        let candidates = repo.pathspec_candidates(&GitCompare::Worktree).unwrap();
        assert!(
            candidates
                .changed
                .iter()
                .any(|p| p.as_slice() == b"notes_\xff.txt"),
            "expected raw non-UTF-8 byte path in candidates: {:?}",
            candidates.changed
        );
        assert_eq!(
            path::bstr_to_os_string(gix::bstr::BStr::new(b"dir_\xff/sub/")).as_deref(),
            Some(OsStr::from_bytes(b"dir_\xff/sub/"))
        );
    }
}
