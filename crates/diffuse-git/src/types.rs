//! Canonical Git domain types for diffuse.

pub mod compare;
pub mod error;
pub mod options;
pub mod range;
pub mod repo;

pub use compare::{GitCompare, parse_git_rev_and_pathspecs};
pub use error::GitError;
pub use options::{GitBlob, GitDiffOptions};
pub use range::{RefPair, RevisionRange};
pub use repo::Repo;
