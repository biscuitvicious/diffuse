//! diffuse-core — the diff-engine token-stream backend.

pub use cluster::dp::{DEFAULT_CLUSTER_BUDGET, DEFAULT_CLUSTER_PRODUCT_CAP};
pub use diffuse_git;
pub use git::{DEFAULT_CONTEXT_LINES, DEFAULT_EXPAND_LINES, ENGINE_CONTEXT};
pub use lcs::DEFAULT_TOKEN_PRODUCT_CAP;
pub use notes::{LineHash, NoteStatus, NotesDB, ReviewNote};
pub use parse::{FileStatus, PeerGroup};
pub use pipeline::{FlatRowsMode, PipelineInput, PipelineOptions};
pub use repo::{
    Repo, ReviewTarget, ReviewTargetNotesExt, RevisionRange, parse_git_rev_and_pathspecs,
};
pub use spec::{
    GitCompare, NotesScope, ReviewSpec, ReviewSubject, pathspec_clean, pathspec_has_dir_suffix,
    pathspec_is_exclude, pathspec_is_glob, pathspec_matches_single, pathspec_strip_exclude,
    pathspecs_match, validate_disk_pathspecs, validate_git_pathspecs,
};
pub use token::{TokenClass, WhitespaceKind};
pub use wire::{GroupGlyph, ModSide, PlannedRow, plan_hunk_rows};
pub mod apply;
pub mod cluster;
pub mod collapse;
pub mod counts;
pub mod ctx_split;
pub mod dbc;
pub mod git;
pub mod lcs;
pub mod logging;
pub mod merge;
pub mod moves;
pub mod notes;
pub mod old_content;
pub mod parse;
pub mod pipeline;
pub mod repo;
pub mod resurface;
pub mod scope;
pub mod shift;
pub mod similarity;
pub mod spec;
pub mod streaming;
pub mod tape;
pub(crate) mod text;
pub mod token;
pub mod visible;
pub mod wire;

#[cfg(test)]
mod big_hunk_perf_tests;
