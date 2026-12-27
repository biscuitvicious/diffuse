//! Pure in-process unified diff generator with trim-equality semantics.

pub mod file;
pub mod hunk;
pub mod line;
pub mod repo;

pub use file::{
    FileDiffParams, FileDiffResult, generate_file_diff, generate_file_diff_ast,
    generate_file_diff_ast_with_options,
};
pub use hunk::{AstHunkConsumer, diff_buffers, diff_buffers_ast, diff_text};
pub use line::{DiffLine, DiffLines, WhitespaceMode, split_lines};
pub use repo::{
    RepoDiffResult, StreamedFileDiff, StreamedRepoSummary, diff_paths, diff_paths_with_pathspecs,
    diff_repository, stream_repository_diffs, stream_repository_diffs_with_options,
};
