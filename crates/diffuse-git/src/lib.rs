//! Pure Gitoxide repository operations, revision resolution, tree diffing,
//! and index mutation for diffuse.

pub mod diff;
pub mod mutation;
pub mod objects;
mod rename;
pub mod repository;
pub mod status;
pub mod testing;
pub mod types;

pub use diff::{
    FileDiffParams, FileDiffResult, RepoDiffResult, StreamedFileDiff, StreamedRepoSummary,
    WhitespaceMode, diff_buffers, diff_buffers_ast, diff_paths, diff_paths_with_pathspecs,
    diff_repository, diff_repository_compare, diff_text, generate_file_diff,
    generate_file_diff_ast, generate_file_diff_ast_with_options, stream_repository_diffs,
    stream_repository_diffs_compare, stream_repository_diffs_compare_with_options,
    stream_repository_diffs_with_options,
};
pub use mutation::{
    apply_hunk_to_buffer, create_stash_checkpoint, discard_file, discard_hunk, stage_file,
    stage_hunk, unstage_file, unstage_hunk,
};
pub use repository::{Repository, RevisionCandidate, RevisionKind};
pub use status::{GitFileStatus, PathspecCandidates, UntrackedOutput, pathspecs_match};
pub use types::{
    GitBlob, GitCompare, GitDiffOptions, GitError, RefPair, Repo, ReviewTarget, RevisionRange,
    parse_git_rev_and_pathspecs,
};

#[cfg(test)]
mod tests;
