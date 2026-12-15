//! Unified diff parsing and core AST data structures.
//!
//! Models the diff hierarchy: `DiffFile` -> `Hunk` -> `Row`.

pub mod diff;
pub mod error;
pub mod file;
pub mod hunk;
pub mod path;
pub mod pathspec;
pub mod row;

pub use diff::{
    ParseDiffOptions, parse_diff, parse_diff_for_each, parse_diff_from_reader,
    parse_diff_from_reader_with_options, parse_diff_lines, parse_diff_lines_with_options,
    parse_diff_lines_with_raw, parse_diff_with_raw_from_reader, zero_hunk_section,
};
pub use error::{HunkCountMismatch, check_hunk, check_hunk_counts};
pub use file::{
    DiffFile, FileStatus, hunk_path, is_valid_diff_file, parse_diff_git_paths, unquote_git_path,
};
pub use hunk::{Hunk, add_count, del_count, parse_hunk_header};
pub use path::{
    os_str_split_at_ascii_byte, path_display, path_from_bytes, path_is_empty, serde_opt_path,
    serde_opt_path_ref, serde_path, serde_path_ref, serde_vec_path,
};
pub use pathspec::{
    pathspec_clean, pathspec_has_dir_suffix, pathspec_is_exclude, pathspec_is_glob,
    pathspec_literal_prefix, pathspec_matches_single, pathspec_strip_exclude, pathspecs_match,
};
pub use row::{AddLine, CtxLine, DelLine, GroupId, PeerGroup, Row, RowKind, RunKind, Spans};

#[cfg(test)]
mod tests;
