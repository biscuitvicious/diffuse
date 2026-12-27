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

#[cfg(test)]
mod tests {
    use std::{ffi::OsString, fs};

    use crate::{
        Repository,
        testing::{commit_files, create_tag, delete_files, init_repo, init_test_git_repo},
    };

    use super::*;

    #[test]
    fn test_parse_git_rev_and_pathspecs_native() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (c1, _c2, _c3, _c4) = init_test_git_repo(dir);

        // Explicit separator --
        let (revs, paths) = parse_git_rev_and_pathspecs(
            Some(dir),
            &[
                OsString::from("HEAD"),
                OsString::from("--"),
                OsString::from("file.txt"),
            ],
        );
        assert_eq!(revs, vec!["HEAD"]);
        assert_eq!(paths, vec![OsString::from("file.txt")]);

        // Disambiguation: commit hash vs file
        let (revs2, paths2) = parse_git_rev_and_pathspecs(
            Some(dir),
            &[OsString::from(&c1), OsString::from("file.txt")],
        );
        assert_eq!(revs2, vec![c1]);
        assert_eq!(paths2, vec![OsString::from("file.txt")]);
    }

    #[test]
    fn test_review_target_native() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (c1, c2, _, c4) = init_test_git_repo(dir);

        let repo = Repository::open(dir).unwrap();
        // Single-commit range c1..c2 displays c2^!
        let cmp = GitCompare::resolve(&repo, &[format!("{c1}..{c2}")], false);
        assert!(cmp.is_range());
        assert!(!cmp.is_staged());
        assert_eq!(cmp.commit_range(&repo), Some(format!("{}^!", &c2[..7])));

        // Multi-commit range c1..c4 remains c1..c4
        let multi_cmp = GitCompare::resolve(&repo, &[format!("{c1}..{c4}")], false);
        assert_eq!(
            multi_cmp.commit_range(&repo),
            Some(format!("{}..{}", &c1[..7], &c4[..7]))
        );
    }

    #[test]
    fn test_git_compare_modes_and_pathspec_exists() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = init_repo(tmp.path()).unwrap();

        let c1 = commit_files(
            &repo,
            "c1",
            &[
                ("docs/guide.md", "# Guide\n"),
                ("src/a.rs", "fn a1() {}\n"),
                ("src/removed.rs", "fn gone() {}\n"),
            ],
        )
        .unwrap();
        create_tag(&repo, "t1", c1).unwrap();

        delete_files(&repo, "del", &["src/removed.rs"]).unwrap();
        let c2 = commit_files(&repo, "c2", &[("src/a.rs", "fn a2() {}\n")]).unwrap();
        create_tag(&repo, "t2", c2).unwrap();

        // Compare mode parsing & helpers
        let wt = GitCompare::from_args(&[], false);
        assert!(!wt.is_staged() && !wt.is_range() && wt.range().is_none());
        assert!(wt.raw_args().is_empty());
        assert!(wt.commit_range(&repo).is_none());
        assert!(wt.single_commit(&repo).is_none());

        let staged = GitCompare::from_args(&[], true);
        assert!(staged.is_staged() && !staged.is_range());
        assert_eq!(staged.to_ref_pair().old_ref.as_deref(), Some("HEAD"));
        assert_eq!(staged.to_ref_pair().new_ref.as_deref(), Some(""));

        let rev_wt = GitCompare::from_args(&["t1".to_string()], false);
        assert_eq!(
            rev_wt,
            GitCompare::RevToWorktree {
                base: "t1".to_string()
            }
        );
        assert!(!rev_wt.is_staged());
        assert_eq!(rev_wt.base_ref(), Some("t1"));
        assert_eq!(rev_wt.raw_args(), vec!["t1"]);
        assert_eq!(rev_wt.to_ref_pair().old_ref.as_deref(), Some("t1"));
        assert!(rev_wt.to_ref_pair().worktree_new);

        let rev_idx = GitCompare::from_args(&["t1".to_string()], true);
        assert_eq!(
            rev_idx,
            GitCompare::RevToIndex {
                base: "t1".to_string()
            }
        );
        assert!(rev_idx.is_staged() && !rev_idx.is_range() && rev_idx.range().is_none());
        assert_eq!(rev_idx.base_ref(), Some("t1"));
        assert_eq!(rev_idx.raw_args(), vec!["t1"]);
        assert_eq!(rev_idx.to_ref_pair().old_ref.as_deref(), Some("t1"));
        assert_eq!(rev_idx.to_ref_pair().new_ref.as_deref(), Some(""));
        assert!(!rev_idx.to_ref_pair().worktree_new);
        assert!(rev_idx.commit_range(&repo).is_none());
        assert!(rev_idx.single_commit(&repo).is_none());

        // toggle_staged transitions across all modes
        assert_eq!(wt.toggle_staged(), Some(staged.clone()));
        assert_eq!(staged.toggle_staged(), Some(wt.clone()));
        assert_eq!(rev_wt.toggle_staged(), Some(rev_idx.clone()));
        assert_eq!(rev_idx.toggle_staged(), Some(rev_wt.clone()));
        assert_eq!(wt.base_ref(), None);
        assert_eq!(staged.base_ref(), None);

        let range = GitCompare::resolve(&repo, &["t1..t2".to_string()], false);
        assert!(range.is_range());
        assert_eq!(range.base_ref(), None);
        assert_eq!(range.toggle_staged(), None);
        assert!(range.commit_range(&repo).is_some());
        assert!(range.single_commit(&repo).is_none());

        let single = GitCompare::resolve(&repo, &["t2^!".to_string()], false);
        assert!(single.is_range());
        assert_eq!(
            single.single_commit(&repo).as_deref(),
            Some(c2.to_string().as_str())
        );

        // pathspec_exists across modes
        assert!(repo.pathspec_exists(&range, "docs/guide.md"));
        assert!(repo.pathspec_exists(&range, "docs/"));
        assert!(repo.pathspec_exists(&range, "src/removed.rs"));
        assert!(repo.pathspec_exists(&range, "."));
        assert!(!repo.pathspec_exists(&range, "nonexistent.rs"));

        // Untracked file exists in worktree, not in staged or t1..t2
        fs::write(tmp.path().join("local.txt"), "hi\n").unwrap();
        assert!(repo.pathspec_exists(&wt, "local.txt"));
        assert!(!repo.pathspec_exists(&staged, "local.txt"));
        assert!(!repo.pathspec_exists(&range, "local.txt"));
        assert!(repo.pathspec_exists(&staged, "docs/guide.md"));
        assert!(repo.pathspec_exists(&staged, "docs"));
        assert!(repo.pathspec_exists(&rev_wt, "src/removed.rs"));
        assert!(!repo.pathspec_exists(&rev_wt, "missing.rs"));
        assert!(repo.pathspec_exists(&rev_idx, "src/removed.rs"));
        assert!(repo.pathspec_exists(&rev_idx, "docs/guide.md"));
        assert!(!repo.pathspec_exists(&rev_idx, "local.txt"));
        assert!(!repo.pathspec_exists(&rev_idx, "missing.rs"));
    }
}
