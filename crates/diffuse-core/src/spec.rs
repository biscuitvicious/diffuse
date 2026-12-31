//! Canonical review specification ([`ReviewSpec`]), inspection subject
//! ([`ReviewSubject`]), and notes scoping ([`NotesScope`]).

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use diffuse_git::path::{canonicalize_path, subdir_prefix_bstring};
pub use diffuse_git::{GitCompare, RevisionRange};
use diffuse_parse::path_is_empty;
pub use diffuse_parse::pathspec::{
    pathspec_clean, pathspec_has_dir_suffix, pathspec_is_exclude, pathspec_is_glob,
    pathspec_matches_single, pathspec_strip_exclude, pathspecs_match,
};

use crate::notes::{NotesDB, NotesStorageFormat, load_notes, save_notes};

fn canonicalize_root(path: &Path) -> PathBuf {
    canonicalize_path(path)
}

/// Persistence location and lookup keys for review notes.
///
/// Always carries a concrete database path (`db_path`), storage layout
/// (`format`), and repository/subject key (`repo_key`). Disable notes entirely
/// by storing `None` in [`ReviewSpec::notes`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotesScope {
    /// Path to the notes JSON database file.
    pub db_path: PathBuf,
    /// On-disk JSON layout of the notes database file.
    pub format: NotesStorageFormat,
    /// Repository or subject identifier scoping notes lookup.
    pub repo_key: String,
    /// Optional revision key scoping notes lookup (commit hash, range, or
    /// `--rev-key` override).
    pub rev_key: Option<String>,
}

impl NotesScope {
    /// Construct a [`NotesScope`] with an explicit database path, repository
    /// key, and optional revision key.
    #[must_use]
    pub fn new(
        db_path: impl Into<PathBuf>,
        repo_key: impl Into<String>,
        rev_key: Option<String>,
    ) -> Self {
        Self {
            db_path: db_path.into(),
            format: NotesStorageFormat::RepoKey,
            repo_key: repo_key.into(),
            rev_key,
        }
    }

    /// Set the on-disk storage layout for this notes scope.
    #[must_use]
    pub fn with_format(mut self, format: NotesStorageFormat) -> Self {
        self.format = format;
        self
    }

    /// Load the notes database backing this scope from disk.
    #[must_use]
    pub fn load(&self) -> NotesDB {
        let key = (!self.repo_key.is_empty()).then_some(self.repo_key.as_str());
        load_notes(&self.db_path, self.format, key)
    }

    /// Persist `db` to the file backing this scope using its configured format.
    pub fn save(&self, db: &NotesDB) -> std::io::Result<()> {
        let key = (!self.repo_key.is_empty()).then_some(self.repo_key.as_str());
        save_notes(&self.db_path, db, self.format, key)
    }

    /// Construct a [`NotesScope`] backed by
    /// [`crate::notes::default_notes_path`].
    #[must_use]
    pub fn with_default_path(repo_key: impl Into<String>, rev_key: Option<String>) -> Self {
        Self::new(crate::notes::default_notes_path(), repo_key, rev_key)
    }

    /// Override the revision key on this notes scope.
    #[must_use]
    pub fn with_rev_key(mut self, rev_key: impl Into<String>) -> Self {
        self.rev_key = Some(rev_key.into());
        self
    }

    /// Override the revision key on this notes scope if `Some`.
    #[must_use]
    pub fn with_rev_key_opt(mut self, rev_key: Option<String>) -> Self {
        if let Some(rk) = rev_key {
            self.rev_key = Some(rk);
        }
        self
    }

    /// Override the repository key on this notes scope if `Some` and non-empty.
    #[must_use]
    pub fn with_repo_key_opt(mut self, repo_key: Option<String>) -> Self {
        if let Some(rk) = repo_key
            && !rk.is_empty()
        {
            self.repo_key = rk;
        }
        self
    }

    /// Identify revision keys in `db` matching this scope.
    #[must_use]
    pub fn matched_rev_keys<'a>(&self, db: &'a NotesDB) -> Vec<&'a str> {
        let mut matched = Vec::new();
        if let Some(target_rev) = self.rev_key.as_deref() {
            for cand_rev in db.keys() {
                if cand_rev == target_rev || crate::notes::commit_spec_matches(target_rev, cand_rev)
                {
                    matched.push(cand_rev.as_str());
                }
            }
        } else {
            for cand_rev in db.keys() {
                matched.push(cand_rev.as_str());
            }
        }

        matched.sort_unstable();
        matched.dedup();
        matched
    }
}

/// What is being inspected in a diffuse session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewSubject {
    /// A git repository and the two states within it being compared.
    Git {
        /// Canonical repository root directory.
        root: PathBuf,
        /// Which two states inside the repository are compared.
        compare: GitCompare,
    },
    /// A direct filesystem comparison between two files or directories.
    Paths {
        /// Left-hand (old) file or directory path.
        old: PathBuf,
        /// Right-hand (new) file or directory path.
        new: PathBuf,
    },
    /// A standalone unified diff / patch file (`--diff <file>`).
    PatchFile(PathBuf),
    /// A unified diff streamed over standard input or constructed in memory.
    DiffStream {
        /// Display label (e.g. `"<stdin>"`, fixture name, or synthetic title).
        label: String,
    },
}

impl ReviewSubject {
    /// Default repository key derived from this subject when no explicit
    /// `--repo-key` override is supplied.
    #[must_use]
    pub fn default_repo_key(&self) -> String {
        match self {
            Self::Git { root, .. } => root.to_string_lossy().into_owned(),
            Self::Paths { old, new } => format!("{} ↔ {}", old.display(), new.display()),
            Self::PatchFile(path) => path.to_string_lossy().into_owned(),
            Self::DiffStream { label } => label.clone(),
        }
    }

    /// Default revision key derived from this subject when no explicit
    /// `--rev-key` override is supplied.
    #[must_use]
    pub fn default_rev_key(&self) -> Option<String> {
        match self {
            Self::Git { root, compare } => diffuse_git::Repository::open(root)
                .or_else(|_| diffuse_git::Repository::discover(root))
                .ok()
                .and_then(|r| compare.notes_rev_key(&r)),
            Self::Paths { .. } | Self::PatchFile(_) | Self::DiffStream { .. } => None,
        }
    }
}

/// Complete specification of a diffuse session: what is being inspected, which
/// paths within it are in scope, and whether/where review notes are attached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewSpec {
    /// The underlying subject being inspected.
    pub subject: ReviewSubject,
    /// Pathspecs / file filters applied uniformly across every subject.
    pub paths: Vec<OsString>,
    /// `Some(scope)` when review notes are enabled; `None` disables notes.
    pub notes: Option<NotesScope>,
}

impl ReviewSpec {
    /// Construct a git repository review specification.
    #[must_use]
    pub fn git(
        root: impl Into<PathBuf>,
        compare: GitCompare,
        paths: Vec<OsString>,
        notes: Option<NotesScope>,
    ) -> Self {
        let root = canonicalize_root(&root.into());
        Self {
            subject: ReviewSubject::Git { root, compare },
            paths,
            notes,
        }
    }

    /// Construct a direct file/directory pair comparison specification.
    #[must_use]
    pub fn paths(
        old: impl Into<PathBuf>,
        new: impl Into<PathBuf>,
        paths: Vec<OsString>,
        notes: Option<NotesScope>,
    ) -> Self {
        Self {
            subject: ReviewSubject::Paths {
                old: old.into(),
                new: new.into(),
            },
            paths,
            notes,
        }
    }

    /// Construct a standalone patch-file review specification.
    #[must_use]
    pub fn patch_file(
        path: impl Into<PathBuf>,
        paths: Vec<OsString>,
        notes: Option<NotesScope>,
    ) -> Self {
        Self {
            subject: ReviewSubject::PatchFile(path.into()),
            paths,
            notes,
        }
    }

    /// Construct a streamed or in-memory unified diff review specification.
    #[must_use]
    pub fn diff_stream(
        label: impl Into<String>,
        paths: Vec<OsString>,
        notes: Option<NotesScope>,
    ) -> Self {
        Self {
            subject: ReviewSubject::DiffStream {
                label: label.into(),
            },
            paths,
            notes,
        }
    }

    /// Resolve a [`NotesScope`] from this subject's defaults plus optional CLI
    /// overrides (`db_path`, `repo_key`, `rev_key`).
    #[must_use]
    pub fn resolve_notes_scope(
        subject: &ReviewSubject,
        db_path: PathBuf,
        repo_key_override: Option<String>,
        rev_key_override: Option<String>,
    ) -> NotesScope {
        let repo_key = repo_key_override
            .filter(|k| !k.is_empty())
            .unwrap_or_else(|| subject.default_repo_key());
        let rev_key = rev_key_override.or_else(|| subject.default_rev_key());
        NotesScope::new(db_path, repo_key, rev_key)
    }

    /// Attach or replace pathspecs on this specification.
    #[must_use]
    pub fn with_paths(mut self, paths: Vec<OsString>) -> Self {
        self.paths = paths;
        self
    }

    /// Attach or replace the notes scope on this specification.
    #[must_use]
    pub fn with_notes(mut self, notes: Option<NotesScope>) -> Self {
        self.notes = notes;
        self
    }

    /// Borrow the git `(root, compare)` pair when inspecting a git repository.
    #[must_use]
    pub fn git_subject(&self) -> Option<(&Path, &GitCompare)> {
        match &self.subject {
            ReviewSubject::Git { root, compare } => Some((root.as_path(), compare)),
            _ => None,
        }
    }

    /// Mutably borrow the git `(root, compare)` pair when inspecting a git
    /// repository.
    pub fn git_subject_mut(&mut self) -> Option<(&Path, &mut GitCompare)> {
        match &mut self.subject {
            ReviewSubject::Git { root, compare } => Some((root.as_path(), compare)),
            _ => None,
        }
    }

    /// Repository root path when inspecting a git repository.
    #[must_use]
    pub fn repo_root(&self) -> Option<&Path> {
        self.git_subject().map(|(root, _)| root)
    }

    /// Active git comparison mode when inspecting a git repository.
    #[must_use]
    pub fn compare(&self) -> Option<&GitCompare> {
        self.git_subject().map(|(_, compare)| compare)
    }

    /// Whether this specification inspects staged git changes.
    #[must_use]
    pub fn is_staged(&self) -> bool {
        self.compare().is_some_and(GitCompare::is_staged)
    }

    /// Whether this specification inspects a commit-to-commit git range.
    #[must_use]
    pub fn is_range(&self) -> bool {
        self.compare().is_some_and(GitCompare::is_range)
    }

    /// Notes database path when notes are enabled.
    #[must_use]
    pub fn notes_db_path(&self) -> Option<&Path> {
        self.notes.as_ref().map(|n| n.db_path.as_path())
    }

    /// Repository key for notes lookup when notes are enabled.
    #[must_use]
    pub fn repo_key(&self) -> Option<&str> {
        self.notes
            .as_ref()
            .map(|n| n.repo_key.as_str())
            .filter(|k| !k.is_empty())
    }

    /// Revision key for notes lookup when notes are enabled.
    #[must_use]
    pub fn rev_key(&self) -> Option<&str> {
        self.notes.as_ref().and_then(|n| n.rev_key.as_deref())
    }

    /// Formatted commit range label (e.g. `c1..c2` or `c2^!`) when inspecting a
    /// git commit range.
    #[must_use]
    pub fn commit_range(&self) -> Option<String> {
        let (root, compare) = self.git_subject()?;
        let repo = diffuse_git::Repository::open(root)
            .or_else(|_| diffuse_git::Repository::discover(root))
            .ok()?;
        compare.commit_range(&repo)
    }

    /// Full commit hash when inspecting a single git commit (`c^!` or `p..c`).
    #[must_use]
    pub fn single_commit(&self) -> Option<String> {
        let (root, compare) = self.git_subject()?;
        let repo = diffuse_git::Repository::open(root)
            .or_else(|_| diffuse_git::Repository::discover(root))
            .ok()?;
        compare.single_commit(&repo)
    }

    /// Active git branch name, or empty string for non-git subjects.
    #[must_use]
    pub fn branch(&self) -> String {
        let Some((root, _)) = self.git_subject() else {
            return String::new();
        };
        diffuse_git::Repository::open(root)
            .or_else(|_| diffuse_git::Repository::discover(root))
            .ok()
            .and_then(|r| r.current_branch())
            .unwrap_or_default()
    }

    /// Human-readable display title for TUI headers and exports.
    #[must_use]
    pub fn display_name(&self) -> String {
        if let Some(key) = self.repo_key() {
            if let Some(name) = Path::new(key).file_name().and_then(|f| f.to_str())
                && !name.is_empty()
            {
                return name.to_string();
            }
            return key.to_string();
        }
        match &self.subject {
            ReviewSubject::Git { root, .. } => root
                .file_name()
                .map(|f| f.to_string_lossy())
                .filter(|s| !s.is_empty())
                .map_or_else(|| "<unnamed>".to_string(), |s| s.into_owned()),
            ReviewSubject::Paths { old, new } => {
                format!("{} ↔ {}", old.display(), new.display())
            }
            ReviewSubject::PatchFile(path) => path
                .file_name()
                .map(|f| f.to_string_lossy())
                .filter(|s| !s.is_empty())
                .map_or_else(|| path.display().to_string(), |s| s.into_owned()),
            ReviewSubject::DiffStream { label } => {
                if label.is_empty() {
                    "<unnamed>".to_string()
                } else {
                    label.clone()
                }
            }
        }
    }

    /// Check whether `file_path` matches `self.paths`, supporting exclusions,
    /// directory prefixes, and `current_dir`-relative specs for git subjects.
    #[must_use]
    pub fn matches_path(&self, file_path: impl AsRef<Path>, current_dir: &Path) -> bool {
        let file_path = file_path.as_ref();
        if self.paths.is_empty() {
            return true;
        }
        if pathspecs_match(file_path, &self.paths) {
            return true;
        }
        // Also support pathspecs relative to `current_dir` inside a git repo.
        let Some((root, _)) = self.git_subject() else {
            return false;
        };
        let canon_root = canonicalize_path(root);
        let canon_cwd = canonicalize_path(current_dir);
        let resolved: Vec<OsString> = self
            .paths
            .iter()
            .map(|spec| {
                if let Some(inner) = pathspec_strip_exclude(spec) {
                    if let Ok(rel) = canon_cwd.join(inner).strip_prefix(&canon_root)
                        && !path_is_empty(rel)
                    {
                        let mut out = OsString::from(":!");
                        out.push(rel.as_os_str());
                        return out;
                    }
                    return spec.clone();
                }
                if let Ok(rel) = canon_cwd.join(spec).strip_prefix(&canon_root)
                    && !path_is_empty(rel)
                {
                    return rel.as_os_str().to_os_string();
                }
                spec.clone()
            })
            .collect();
        pathspecs_match(file_path, &resolved)
    }
}

/// Validate positive literal pathspecs against a git repository and comparison
/// mode, returning any pathspecs that do not exist as a file or directory in
/// the target. Exclusions (`:!`, `:(exclude)`, `^`) and globs (`*`, `?`, `[`)
/// never fail validation.
pub fn validate_git_pathspecs(
    repo_root: &Path,
    repo: &diffuse_git::Repository,
    compare: &GitCompare,
    paths: &[OsString],
) -> Result<(), Vec<OsString>> {
    if paths.is_empty() {
        return Ok(());
    }

    let work_dir = repo.work_dir().unwrap_or(repo_root);
    let subdir_rel: Option<PathBuf> = subdir_prefix_bstring(work_dir, repo_root)
        .map(|b| diffuse_git::path::bstr_to_path_buf(b.as_ref()));

    let mut missing = Vec::new();
    for raw_ps in paths {
        if pathspec_is_exclude(raw_ps) || pathspec_is_glob(raw_ps) {
            continue;
        }
        let clean = pathspec_clean(raw_ps);
        if path_is_empty(&clean) || clean == Path::new(".") {
            continue;
        }
        let exists = repo.pathspec_exists(compare, &clean)
            || subdir_rel
                .as_ref()
                .is_some_and(|prefix| repo.pathspec_exists(compare, prefix.join(&clean)));
        if !exists {
            missing.push(raw_ps.clone());
        }
    }

    if missing.is_empty() {
        Ok(())
    } else {
        Err(missing)
    }
}

/// Validate positive literal pathspecs against a direct file/directory pair
/// comparison on disk, returning any pathspecs that do not exist in either
/// `old` or `new`. Exclusions and globs never fail validation.
pub fn validate_disk_pathspecs(
    old: &Path,
    new: &Path,
    paths: &[OsString],
) -> Result<(), Vec<OsString>> {
    if paths.is_empty() {
        return Ok(());
    }

    let both_dirs = old.is_dir() && new.is_dir();

    let mut missing = Vec::new();
    for raw_ps in paths {
        if pathspec_is_exclude(raw_ps) || pathspec_is_glob(raw_ps) {
            continue;
        }
        let clean = pathspec_clean(raw_ps);
        if path_is_empty(&clean) || clean == Path::new(".") {
            continue;
        }
        let exists = if both_dirs {
            old.join(&clean).exists() || new.join(&clean).exists()
        } else {
            pathspec_matches_single(old, raw_ps) || pathspec_matches_single(new, raw_ps)
        };
        if !exists {
            missing.push(raw_ps.clone());
        }
    }

    if missing.is_empty() {
        Ok(())
    } else {
        Err(missing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_notes_scope_matched_rev_keys() {
        let mut db = NotesDB::new();
        let make_note = |id: &str| crate::notes::ReviewNote {
            id: id.into(),
            file: "a.rs".into(),
            text: "hi".into(),
            ..Default::default()
        };
        crate::notes::add_note(&mut db, "abc1234", make_note("n1"));
        crate::notes::add_note(&mut db, "def5678", make_note("n2"));

        let all_revs = NotesScope::new("/tmp/notes.json", "myrepo", None);
        assert_eq!(all_revs.matched_rev_keys(&db), vec!["abc1234", "def5678"]);

        let one_rev = NotesScope::new("/tmp/notes.json", "myrepo", Some("abc1234".into()));
        assert_eq!(one_rev.matched_rev_keys(&db), vec!["abc1234"]);

        let empty_db = NotesDB::new();
        assert!(all_revs.matched_rev_keys(&empty_db).is_empty());
    }

    #[test]
    fn test_notes_scope_load_and_save_formats() {
        let dir = tempfile::tempdir().unwrap();
        let keyed_path = dir.path().join("keyed.json");
        let unkeyed_path = dir.path().join("unkeyed.json");

        let mut db = NotesDB::new();
        crate::notes::add_note(
            &mut db,
            "rev1",
            crate::notes::ReviewNote {
                id: "n1".into(),
                file: "a.rs".into(),
                text: "hello".into(),
                ..Default::default()
            },
        );

        let keyed_scope = NotesScope::new(&keyed_path, "myrepo", Some("rev1".into()));
        assert_eq!(
            keyed_scope.format,
            crate::notes::NotesStorageFormat::RepoKey
        );
        keyed_scope.save(&db).unwrap();
        let raw_keyed: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&keyed_path).unwrap()).unwrap();
        assert!(raw_keyed.as_object().unwrap().contains_key("myrepo"));
        let loaded_keyed = keyed_scope.load();
        assert_eq!(
            crate::notes::notes_for_file(&loaded_keyed, "rev1", "a.rs").count(),
            1
        );

        let unkeyed_scope = NotesScope::new(&unkeyed_path, "myrepo", Some("rev1".into()))
            .with_format(crate::notes::NotesStorageFormat::NoRepoKey);
        assert_eq!(
            unkeyed_scope.format,
            crate::notes::NotesStorageFormat::NoRepoKey
        );
        unkeyed_scope.save(&db).unwrap();
        let raw: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&unkeyed_path).unwrap()).unwrap();
        assert!(raw.as_object().unwrap().contains_key("rev1"));
        assert!(!raw.as_object().unwrap().contains_key("myrepo"));

        let loaded_unkeyed = NotesScope::new(&unkeyed_path, "renamed", Some("rev1".into()))
            .with_format(crate::notes::NotesStorageFormat::NoRepoKey)
            .load();
        assert_eq!(
            crate::notes::notes_for_file(&loaded_unkeyed, "rev1", "a.rs").count(),
            1
        );
    }

    #[test]
    fn test_review_spec_subjects_display_and_notes_disabled() {
        let stream = ReviewSpec::diff_stream("<stdin>", vec![], None);
        assert_eq!(stream.display_name(), "<stdin>");
        assert!(stream.git_subject().is_none());
        assert!(stream.repo_key().is_none());
        assert!(stream.notes_db_path().is_none());
        assert!(!stream.is_staged());
        assert!(!stream.is_range());

        let unnamed = ReviewSpec::diff_stream("", vec![], None);
        assert_eq!(unnamed.display_name(), "<unnamed>");

        let patch = ReviewSpec::patch_file(
            "/tmp/changes.patch",
            vec!["src/".into()],
            Some(NotesScope::new(
                "/tmp/notes.json",
                "custom-key",
                Some("rev1".into()),
            )),
        );
        assert_eq!(patch.display_name(), "custom-key");
        assert_eq!(patch.repo_key(), Some("custom-key"));
        assert_eq!(patch.rev_key(), Some("rev1"));
        assert_eq!(patch.notes_db_path(), Some(Path::new("/tmp/notes.json")));
        assert!(patch.matches_path("src/lib.rs", Path::new("/tmp")));
        assert!(!patch.matches_path("docs/a.md", Path::new("/tmp")));

        let paths = ReviewSpec::paths("old_dir", "new_dir", vec![], None);
        assert_eq!(paths.display_name(), "old_dir ↔ new_dir");
    }

    #[test]
    fn test_review_spec_git_subject_and_subdir_matches_path() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let repo = diffuse_git::testing::init_repo(dir).unwrap();
        let c1 = diffuse_git::testing::commit_files(&repo, "c1", &[("src/a.rs", "fn a() {}\n")])
            .unwrap();
        let c2 = diffuse_git::testing::commit_files(&repo, "c2", &[("src/a.rs", "fn b() {}\n")])
            .unwrap();

        let compare = GitCompare::resolve(&repo, &[format!("{c1}..{c2}")], false);
        let subject = ReviewSubject::Git {
            root: canonicalize_root(dir),
            compare: compare.clone(),
        };
        let notes = ReviewSpec::resolve_notes_scope(&subject, dir.join("notes.json"), None, None);
        let mut spec = ReviewSpec::git(dir, compare, vec!["a.rs".into()], Some(notes));

        assert!(spec.is_range());
        assert!(!spec.is_staged());
        assert!(spec.commit_range().is_some());
        assert_eq!(
            spec.single_commit().as_deref(),
            Some(c2.to_string().as_str())
        );
        assert!(!spec.branch().is_empty());
        assert!(spec.matches_path("src/a.rs", &dir.join("src")));
        assert!(!spec.matches_path("src/b.rs", &dir.join("src")));

        // Symlinked `current_dir` (simulating macOS `/var/folders` ->
        // `/private/var/folders`) must still match repo-relative paths.
        #[cfg(unix)]
        {
            let link_tmp = tempfile::tempdir().unwrap();
            let link_dir = link_tmp.path().join("var_link");
            std::os::unix::fs::symlink(dir, &link_dir).unwrap();
            assert!(spec.matches_path("src/a.rs", &link_dir.join("src")));
            assert!(!spec.matches_path("src/b.rs", &link_dir.join("src")));
        }

        // Mutable access allows switching comparison mode cleanly.
        if let Some((_, cmp)) = spec.git_subject_mut() {
            *cmp = GitCompare::Staged;
        }
        assert!(spec.is_staged());
        assert!(!spec.is_range());
    }

    #[test]
    fn test_validate_git_and_disk_pathspecs_edge_branches() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let repo = diffuse_git::testing::init_repo(dir).unwrap();
        diffuse_git::testing::commit_files(&repo, "init", &[("sub/file.rs", "fn f() {}\n")])
            .unwrap();

        let cmp = GitCompare::Worktree;
        // Subdirectory CWD resolves relative file name.
        assert!(
            validate_git_pathspecs(
                &dir.join("sub"),
                &repo,
                &cmp,
                &[
                    "file.rs".into(),
                    ":!ignored".into(),
                    "sub/*.rs".into(),
                    ".".into()
                ],
            )
            .is_ok()
        );
        assert_eq!(
            validate_git_pathspecs(&dir.join("sub"), &repo, &cmp, &["absent.rs".into()]),
            Err(vec![OsString::from("absent.rs")])
        );

        // File-to-file disk validation.
        let f1 = dir.join("f1.txt");
        let f2 = dir.join("f2.txt");
        std::fs::write(&f1, "a\n").unwrap();
        std::fs::write(&f2, "b\n").unwrap();
        assert!(validate_disk_pathspecs(&f1, &f2, &[":!nope".into(), ".".into()]).is_ok());
        assert!(validate_disk_pathspecs(&f1, &f2, &[f2.as_os_str().to_os_string()]).is_ok());
        assert_eq!(
            validate_disk_pathspecs(&f1, &f2, &["other.txt".into()]),
            Err(vec![OsString::from("other.txt")])
        );
    }
}
