//! Exhaustive comparison modes inside a git repository.

use super::range::{RefPair, RevisionRange};

/// Which two states inside a git repository are being compared.
///
/// Replaces the un-normalized `(range, git_revs, staged)` triple so impossible
/// states (such as `staged: true` combined with a commit range) cannot be
/// constructed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum GitCompare {
    /// Working tree vs. the staged index (plus untracked files): `diffuse`.
    #[default]
    Worktree,
    /// Staged index vs. `HEAD`: `diffuse --staged`.
    Staged,
    /// Working tree vs. a single commit or ref: `diffuse HEAD~1`.
    RevToWorktree {
        /// Base revision reference supplied by the user.
        base: String,
    },
    /// Staged index vs. a single commit or ref: `diffuse --staged HEAD~1`.
    RevToIndex {
        /// Base revision reference supplied by the user.
        base: String,
    },
    /// Commit-to-commit range: `a..b`, `a...b`, `c^!`, or `a b`.
    Range {
        /// Resolved `(old, new)` revision endpoints.
        range: RevisionRange,
        /// Original user revspec(s) preserved for display (e.g. `HEAD^!`).
        raw: Vec<String>,
    },
}

impl GitCompare {
    /// Parse a [`GitCompare`] from raw CLI revision arguments and the
    /// `--staged` flag.
    #[must_use]
    pub fn from_args(git_revs: &[String], staged: bool) -> Self {
        let refs = RefPair::resolve(git_revs, staged);
        if let Some(range) = refs.revision_range() {
            return Self::Range {
                range,
                raw: git_revs.to_vec(),
            };
        }
        if let Some(base) = git_revs.iter().find(|r| !r.starts_with('-')) {
            return if staged {
                Self::RevToIndex { base: base.clone() }
            } else {
                Self::RevToWorktree { base: base.clone() }
            };
        }
        if staged {
            return Self::Staged;
        }
        Self::Worktree
    }

    /// Resolve a [`GitCompare`] against an open [`crate::Repository`],
    /// resolving two-endpoint commit ranges to canonical short hashes when
    /// possible while retaining the raw revspec(s) for display.
    #[must_use]
    pub fn resolve(repo: &crate::Repository, git_revs: &[String], staged: bool) -> Self {
        if let Some(root) = repo.work_dir().or(Some(repo.git_dir()))
            && let Some(range) = RevisionRange::resolve(root, git_revs)
        {
            return Self::Range {
                range,
                raw: git_revs.to_vec(),
            };
        }
        Self::from_args(git_revs, staged)
    }

    /// Convert this comparison mode into its low-level [`RefPair`] endpoints.
    #[must_use]
    pub fn to_ref_pair(&self) -> RefPair {
        match self {
            Self::Worktree => RefPair {
                worktree_new: true,
                new_ref: None,
                old_ref: None,
            },
            Self::Staged => RefPair {
                worktree_new: false,
                new_ref: Some(String::new()),
                old_ref: Some("HEAD".to_string()),
            },
            Self::RevToWorktree { base } => RefPair {
                worktree_new: true,
                new_ref: None,
                old_ref: Some(base.clone()),
            },
            Self::RevToIndex { base } => RefPair {
                worktree_new: false,
                new_ref: Some(String::new()),
                old_ref: Some(base.clone()),
            },
            Self::Range { range, .. } => RefPair {
                worktree_new: false,
                new_ref: Some(range.1.clone()),
                old_ref: Some(range.0.clone()),
            },
        }
    }

    /// Return the raw CLI revision arguments represented by this comparison.
    #[must_use]
    pub fn raw_args(&self) -> Vec<String> {
        match self {
            Self::Worktree | Self::Staged => Vec::new(),
            Self::RevToWorktree { base } | Self::RevToIndex { base } => vec![base.clone()],
            Self::Range { range, raw } => {
                if raw.is_empty() {
                    vec![range.to_string()]
                } else {
                    raw.clone()
                }
            }
        }
    }

    /// Base revision supplied by the user for single-ref comparisons
    /// (`diffuse <ref>` or `diffuse --staged <ref>`).
    #[must_use]
    pub fn base_ref(&self) -> Option<&str> {
        match self {
            Self::RevToWorktree { base } | Self::RevToIndex { base } => Some(base.as_str()),
            Self::Worktree | Self::Staged | Self::Range { .. } => None,
        }
    }

    /// Whether this comparison diffs against the staged index (either
    /// `HEAD` vs. index or `<ref>` vs. index).
    #[must_use]
    pub fn is_staged(&self) -> bool {
        matches!(self, Self::Staged | Self::RevToIndex { .. })
    }

    /// Toggle between comparing against the working tree and comparing against
    /// the staged index, preserving any explicit base `<ref>`. Returns `None`
    /// for fixed commit-to-commit ranges.
    #[must_use]
    pub fn toggle_staged(&self) -> Option<Self> {
        match self {
            Self::Worktree => Some(Self::Staged),
            Self::Staged => Some(Self::Worktree),
            Self::RevToWorktree { base } => Some(Self::RevToIndex { base: base.clone() }),
            Self::RevToIndex { base } => Some(Self::RevToWorktree { base: base.clone() }),
            Self::Range { .. } => None,
        }
    }

    /// Whether this comparison is a commit-to-commit range.
    #[must_use]
    pub fn is_range(&self) -> bool {
        matches!(self, Self::Range { .. })
    }

    /// The `(old, new)` revision range, if this comparison is a commit range.
    #[must_use]
    pub fn range(&self) -> Option<&RevisionRange> {
        match self {
            Self::Range { range, .. } => Some(range),
            _ => None,
        }
    }

    /// Format the human-readable commit range label (e.g. `c1..c2` or `c2^!`)
    /// using `repo`, or `None` for working-tree/staged comparisons.
    #[must_use]
    pub fn commit_range(&self, repo: &crate::Repository) -> Option<String> {
        match self {
            Self::Range { range, raw } => {
                if let Some(r) = repo.resolve_commit_range(raw) {
                    return Some(r);
                }
                if repo.is_single_commit_range(&range.0, &range.1) {
                    let name = repo
                        .resolve_commit_display_name(&range.1)
                        .or_else(|| repo.rev_to_short_hash(&range.1))
                        .unwrap_or_else(|| range.1.clone());
                    return Some(format!("{name}^!"));
                }
                Some(range.to_string())
            }
            Self::Worktree
            | Self::Staged
            | Self::RevToWorktree { .. }
            | Self::RevToIndex { .. } => None,
        }
    }

    /// Resolve the single commit full hash when this comparison targets exactly
    /// one commit (`c^!` or `p..c` where `p` is `c`'s parent).
    #[must_use]
    pub fn single_commit(&self, repo: &crate::Repository) -> Option<String> {
        match self {
            Self::Range { range, .. } => {
                if repo.is_single_commit_range(&range.0, &range.1) {
                    repo.rev_to_full_hash(&range.1)
                } else {
                    None
                }
            }
            Self::Worktree
            | Self::Staged
            | Self::RevToWorktree { .. }
            | Self::RevToIndex { .. } => None,
        }
    }

    /// Resolve the revision key used for review notes attachment.
    #[must_use]
    pub fn notes_rev_key(&self, repo: &crate::Repository) -> Option<String> {
        repo.notes_commit(&self.raw_args())
    }
}

/// Separate git CLI arguments into revisions and pathspecs.
pub fn parse_git_rev_and_pathspecs(
    repo_root: Option<&std::path::Path>,
    git_args: &[std::ffi::OsString],
) -> (Vec<String>, Vec<std::ffi::OsString>) {
    if let Some(pos) = git_args.iter().position(|a| a == "--") {
        let revs = git_args[..pos]
            .iter()
            .filter_map(|a| a.to_str())
            .filter(|a| !a.starts_with('-'))
            .map(ToOwned::to_owned)
            .collect();
        let paths = git_args[pos + 1..].to_vec();
        return (revs, paths);
    }

    let mut revs = Vec::new();
    let mut paths = Vec::new();

    let repo = repo_root.and_then(|r| crate::repository::Repository::open(r).ok());

    for arg in git_args {
        let Some(arg_str) = arg.to_str() else {
            paths.push(arg.clone());
            continue;
        };
        if arg_str.starts_with('-') {
            continue;
        }
        if arg_str.contains("..") || arg_str.contains("...") || arg_str.ends_with("^!") {
            revs.push(arg_str.to_string());
            continue;
        }
        if let Some(ref r) = repo {
            let is_commit = r.is_commit(arg_str);
            if is_commit && revs.len() < 2 && !r.work_dir().is_some_and(|w| w.join(arg).exists()) {
                revs.push(arg_str.to_string());
            } else {
                paths.push(arg.clone());
            }
        } else {
            paths.push(arg.clone());
        }
    }

    (revs, paths)
}
