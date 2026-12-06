//! Repository and revision range re-exports from `diffuse-git`.

pub use diffuse_git::{GitCompare, Repo, RevisionRange, parse_git_rev_and_pathspecs};

#[cfg(test)]
mod tests;
