//! Git repository identity and filesystem context.

use std::path::{Path, PathBuf};

use crate::path::canonicalize_path;

/// A git repository store identity, holding its filesystem root and optional
/// review key override.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Repo {
    pub root: Option<PathBuf>,
    pub key: Option<String>,
}

impl Repo {
    /// Create a repo context rooted at a directory path.
    pub fn from_root(root: impl Into<PathBuf>) -> Self {
        let p = root.into();
        Self {
            root: Some(canonicalize_path(&p)),
            key: None,
        }
    }

    /// Create an unrooted repo context with an explicit review key.
    pub fn from_key(key: impl Into<String>) -> Self {
        Self {
            root: None,
            key: Some(key.into()),
        }
    }

    /// Discover a git repository worktree starting from `cwd`.
    pub fn discover(cwd: &Path) -> Option<Self> {
        let repo = gix::discover(cwd).ok()?;
        let root = repo
            .workdir()
            .map(Path::to_path_buf)
            .or_else(|| Some(repo.git_dir().to_path_buf()))?;
        Some(Self::from_root(root))
    }

    /// Set an explicit review key override.
    pub fn with_key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Set an optional review key override if Some.
    pub fn with_key_opt(mut self, key: Option<String>) -> Self {
        if let Some(k) = key {
            self.key = Some(k);
        }
        self
    }

    /// The filesystem path to the repository root, if rooted.
    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// The repository key used for notes lookup.
    ///
    /// - If explicit `key` is set, returns that key.
    /// - Else if `root` is set, returns the canonical root path string.
    /// - Else returns `None` (no notes functionality available).
    pub fn key(&self) -> Option<&str> {
        if let Some(ref k) = self.key
            && !k.is_empty()
        {
            return Some(k.as_str());
        }
        if let Some(ref root) = self.root {
            return root.to_str();
        }
        None
    }

    /// Human-readable display name for presentation in TUI and export.
    ///
    /// - If explicit `key` is set: returns its basename if it looks like a
    ///   path, otherwise the key itself.
    /// - Else if `root` is set: returns root directory's file name.
    /// - Else returns `"<unnamed>"`.
    pub fn display_name(&self) -> &str {
        if let Some(ref k) = self.key
            && !k.is_empty()
        {
            if let Some(name) = Path::new(k).file_name().and_then(|f| f.to_str())
                && !name.is_empty()
            {
                return name;
            }
            return k.as_str();
        }
        if let Some(ref root) = self.root
            && let Some(name) = root.file_name().and_then(|f| f.to_str())
            && !name.is_empty()
        {
            return name;
        }
        "<unnamed>"
    }

    /// Resolve the live HEAD commit of this repository, if rooted.
    pub fn head_commit(&self) -> Option<String> {
        let root = self.root.as_deref()?;
        let repo = gix::open(root).ok()?;
        let head_id = repo.head_id().ok()?;
        Some(head_id.to_string())
    }

    /// Resolve the active branch of this repository, if rooted.
    pub fn branch(&self) -> String {
        let Some(root) = self.root.as_deref() else {
            return String::new();
        };
        let Ok(repo) = gix::open(root) else {
            return String::new();
        };
        repo.head_name()
            .ok()
            .flatten()
            .map(|name| name.shorten().to_string())
            .unwrap_or_default()
    }

    /// Check if this repository is inside a git work tree.
    pub fn is_work_tree(&self) -> bool {
        let Some(root) = self.root.as_deref() else {
            return false;
        };
        gix::open(root)
            .map(|r| r.workdir().is_some())
            .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use crate::{path::canonicalize_path, testing::init_test_git_repo};

    use super::*;

    #[test]
    fn test_repo_discovery_and_metadata() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (_c1, _c2, _c3, c4) = init_test_git_repo(dir);

        // Repo from root (canonicalize both sides so Windows 8.3 short paths
        // like `RUNNER~1` and macOS `/var` -> `/private/var` symlinks compare
        // equal).
        let expected_root = canonicalize_path(dir);
        let repo = Repo::from_root(dir);
        assert_eq!(
            repo.root().map(canonicalize_path),
            Some(expected_root.clone())
        );
        assert!(repo.is_work_tree());
        assert_eq!(repo.head_commit(), Some(c4.clone()));
        assert!(!repo.branch().is_empty());

        // Repo discover from subpath
        let sub = dir.join("nested/subdir");
        fs::create_dir_all(&sub).unwrap();
        let discovered = Repo::discover(&sub).expect("discovery from subdir");
        assert_eq!(
            discovered.root().map(canonicalize_path),
            Some(expected_root.clone())
        );
        assert_eq!(discovered.head_commit(), Some(c4));

        // Discover outside repo
        let non_repo = tempfile::tempdir().unwrap();
        assert!(Repo::discover(non_repo.path()).is_none());

        // With key and key_opt
        let repo_with_key = repo.clone().with_key("my-repo");
        assert_eq!(repo_with_key.key(), Some("my-repo"));
        assert_eq!(repo_with_key.display_name(), "my-repo");
        let repo_opt = repo.clone().with_key_opt(Some("opt-repo".to_string()));
        assert_eq!(repo_opt.key(), Some("opt-repo"));
        assert_eq!(repo_opt.display_name(), "opt-repo");

        // Rooted without explicit key uses canonical path for key, file_name
        // for display
        let expected_name = dir.file_name().unwrap().to_str().unwrap();
        assert_eq!(repo.key(), Some(expected_root.to_str().unwrap()));
        assert_eq!(repo.display_name(), expected_name);

        // Unrooted without key returns None for key, "<unnamed>" for display
        let unrooted_empty = Repo {
            root: None,
            key: None,
        };
        assert_eq!(unrooted_empty.key(), None);
        assert_eq!(unrooted_empty.display_name(), "<unnamed>");

        // Unrooted with key
        let unrooted_key = Repo::from_key("custom");
        assert_eq!(unrooted_key.key(), Some("custom"));
        assert_eq!(unrooted_key.display_name(), "custom");
    }
}
