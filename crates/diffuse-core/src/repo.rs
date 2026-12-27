//! Repository and revision range re-exports from `diffuse-git`.

pub use diffuse_git::{GitCompare, Repo, RevisionRange, parse_git_rev_and_pathspecs};

#[cfg(test)]
mod tests {
    use std::path::Path;

    use diffuse_git::testing::{commit_files, init_repo};

    use crate::{
        GitCompare, NotesScope, ReviewSpec, ReviewSubject,
        repo::{Repo, RevisionRange, parse_git_rev_and_pathspecs},
    };

    fn init_test_git_repo(dir: &Path) -> (String, String, String, String) {
        let repo = init_repo(dir).unwrap();
        let c1 = commit_files(&repo, "c1", &[("file.txt", "line 1\n")])
            .unwrap()
            .to_string();
        let c2 = commit_files(&repo, "c2", &[("file.txt", "line 1\nline 2\n")])
            .unwrap()
            .to_string();
        let c3 = commit_files(&repo, "c3", &[("file.txt", "line 1\nline 2\nline 3\n")])
            .unwrap()
            .to_string();
        let c4 = commit_files(
            &repo,
            "c4",
            &[("file.txt", "line 1\nline 2\nline 3\nline 4\n")],
        )
        .unwrap()
        .to_string();

        (c1, c2, c3, c4)
    }

    #[test]
    fn test_repo_construction_and_queries() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (_c1, _, _, c4) = init_test_git_repo(dir);

        // 1. From root: infers display name from dir name
        let repo = Repo::from_root(dir);
        assert!(repo.root().is_some());
        let expected_name = dir.file_name().unwrap().to_str().unwrap();
        assert_eq!(repo.display_name(), expected_name);
        assert!(repo.is_work_tree());
        assert_eq!(repo.head_commit(), Some(c4.clone()));
        assert!(repo.key().is_some());

        // 2. Overridden key
        let repo_keyed = repo.clone().with_key("custom-repo");
        assert_eq!(repo_keyed.display_name(), "custom-repo");
        assert_eq!(repo_keyed.key(), Some("custom-repo"));

        // 3. From key only (unrooted)
        let unrooted = Repo::from_key("unrooted-repo");
        assert_eq!(unrooted.root(), None);
        assert_eq!(unrooted.display_name(), "unrooted-repo");
        assert_eq!(unrooted.key(), Some("unrooted-repo"));
        assert!(!unrooted.is_work_tree());
        assert_eq!(unrooted.head_commit(), None);
        assert_eq!(unrooted.branch(), "");

        // 4. Discover from inside work tree
        let discovered = Repo::discover(dir);
        assert!(discovered.is_some());
        let discovered = discovered.unwrap();
        assert_eq!(discovered.head_commit(), Some(c4));
    }

    #[test]
    fn test_revision_range_tuple_struct() {
        let range = RevisionRange::new("c1", "c2");
        assert_eq!(range.bottom(), "c1");
        assert_eq!(range.top(), "c2");
        assert_eq!(range.0, "c1");
        assert_eq!(range.1, "c2");
        assert_eq!(range.to_string(), "c1..c2");

        // Pattern matching
        let RevisionRange(b, t) = &range;
        assert_eq!(b, "c1");
        assert_eq!(t, "c2");
    }

    #[test]
    fn test_revision_range_resolution() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (c1, c2, c3, _c4) = init_test_git_repo(dir);
        let (s1, s2, s3) = (&c1[..7], &c2[..7], &c3[..7]);

        // 1. Single-arg range c1..c2
        let r1 = RevisionRange::resolve(dir, &[format!("{c1}..{c2}")]).unwrap();
        assert_eq!(r1.to_string(), format!("{s1}..{s2}"));

        // 2. Two-arg range [c1, c3]
        let r2 = RevisionRange::resolve(dir, &[c1.clone(), c3.clone()]).unwrap();
        assert_eq!(r2.bottom(), s1);
        assert_eq!(r2.top(), s3);

        // 3. Single-commit notation c3^! -> parent..c3
        let r3 = RevisionRange::resolve(dir, &[format!("{c3}^!")]).unwrap();
        assert_eq!(r3.bottom(), s2);
        assert_eq!(r3.top(), s3);

        // 4. Working tree diffs (empty args, --staged, --cached, single ref
        //    without range) -> None
        assert_eq!(RevisionRange::resolve(dir, &[]), None);
        assert_eq!(RevisionRange::resolve(dir, &["--staged".into()]), None);
        assert_eq!(RevisionRange::resolve(dir, &["--cached".into()]), None);
    }

    #[test]
    fn test_review_spec_queries() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (c1, c2, c3, c4) = init_test_git_repo(dir);
        let (s1, s4) = (&c1[..7], &c4[..7]);
        let git_repo = diffuse_git::Repository::open(dir).unwrap();
        let notes_path = dir.join("notes.json");

        let make_spec = |revs: Vec<String>, staged: bool| {
            let compare = GitCompare::resolve(&git_repo, &revs, staged);
            let subject = ReviewSubject::Git {
                root: dir.canonicalize().unwrap(),
                compare,
            };
            let scope = ReviewSpec::resolve_notes_scope(
                &subject,
                notes_path.clone(),
                Some("myrepo".into()),
                None,
            );
            ReviewSpec {
                subject,
                paths: vec![],
                notes: Some(scope),
            }
        };

        // 1. Reviewing a commit range c1..c4
        let spec_range = make_spec(vec![format!("{c1}..{c4}")], false);
        assert!(spec_range.is_range());
        assert_eq!(
            spec_range.compare().and_then(GitCompare::range),
            Some(&RevisionRange(s1.to_string(), s4.to_string()))
        );
        assert_eq!(spec_range.commit_range(), Some(format!("{s1}..{s4}")));
        assert_eq!(spec_range.display_name(), "myrepo");
        assert!(spec_range.repo_root().is_some());
        assert_eq!(spec_range.rev_key(), Some(format!("{c1}..{c3}").as_str()));
        assert_eq!(spec_range.repo_key(), Some("myrepo"));
        assert!(!spec_range.is_staged());

        // 1b. Single-commit range c1..c2 enters single-commit path
        let spec_single_range = make_spec(vec![format!("{c1}..{c2}")], false);
        assert_eq!(spec_single_range.rev_key(), Some(c1.as_str()));
        assert_eq!(spec_single_range.repo_key(), Some("myrepo"));

        // 2. Reviewing working tree (empty args)
        let spec_wt = make_spec(vec![], false);
        assert!(!spec_wt.is_range());
        assert_eq!(spec_wt.commit_range(), None);
        assert_eq!(spec_wt.rev_key(), Some(c4.as_str()));
        assert_eq!(spec_wt.repo_key(), Some("myrepo"));
        assert!(!spec_wt.is_staged());

        // 3. Staged spec
        let spec_staged = make_spec(vec![], true);
        assert!(spec_staged.is_staged());

        // 4. Unrooted / diff-stream review spec
        let spec_stream = ReviewSpec::diff_stream(
            "piped-repo",
            vec![],
            Some(NotesScope::new(notes_path, "piped-repo", None)),
        );
        assert!(!spec_stream.is_range());
        assert_eq!(spec_stream.rev_key(), None);
        assert_eq!(spec_stream.repo_key(), Some("piped-repo"));
        assert_eq!(spec_stream.repo_root(), None);
        assert_eq!(spec_stream.branch(), "");

        // 5. Git spec branch forwarding
        let spec_from_root = ReviewSpec::git(dir, GitCompare::Worktree, vec![], None);
        assert!(spec_from_root.repo_root().is_some());
        assert!(!spec_from_root.branch().is_empty());
    }

    #[test]
    fn test_repo_edge_cases_and_branches() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();

        // Discover in non-git directory returns None
        assert_eq!(Repo::discover(dir), None);

        // Empty override key falls back to root dir name
        let repo_empty_key = Repo::from_root(dir).with_key("");
        let expected = dir.file_name().unwrap().to_str().unwrap();
        assert_eq!(repo_empty_key.display_name(), expected);

        let unrooted_empty = Repo::from_key("");
        assert_eq!(unrooted_empty.display_name(), "<unnamed>");

        // Triple-dot resolution
        let (c1, _, _, c4) = init_test_git_repo(dir);
        let s1 = &c1[..7];
        let s4 = &c4[..7];
        let r_dot3 = RevisionRange::resolve(dir, &[format!("{c1}...{c4}")]).unwrap();
        assert_eq!(r_dot3.bottom(), s1);
        assert_eq!(r_dot3.top(), s4);

        // Single branch name without range (working tree comparison against
        // branch)
        assert_eq!(RevisionRange::resolve(dir, &["HEAD".into()]), None);
    }

    #[test]
    fn test_review_spec_revisions_and_pathspecs() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (c1, c2, c3, c4) = init_test_git_repo(dir);
        let git_repo = diffuse_git::Repository::open(dir).unwrap();
        let notes_path = dir.join("notes.json");

        let build_from_args = |raw: Vec<String>| {
            let raw_os: Vec<std::ffi::OsString> = raw.into_iter().map(Into::into).collect();
            let (revs, paths) = parse_git_rev_and_pathspecs(Some(dir), &raw_os);
            let compare = GitCompare::resolve(&git_repo, &revs, false);
            let subject = ReviewSubject::Git {
                root: dir.canonicalize().unwrap(),
                compare,
            };
            let scope = ReviewSpec::resolve_notes_scope(
                &subject,
                notes_path.clone(),
                Some("myrepo".into()),
                None,
            );
            ReviewSpec {
                subject,
                paths,
                notes: Some(scope),
            }
        };

        // 1. Single commit argument `c1`
        let spec_c1 = build_from_args(vec![c1.clone()]);
        assert_eq!(
            spec_c1.compare().map(GitCompare::raw_args),
            Some(vec![c1.clone()])
        );
        assert!(spec_c1.paths.is_empty());
        assert_eq!(spec_c1.rev_key(), Some(c1.as_str()));
        assert_eq!(spec_c1.repo_key(), Some("myrepo"));

        // 2. Pathspec argument `file.txt` only
        let spec_path = build_from_args(vec!["file.txt".into()]);
        assert_eq!(spec_path.compare(), Some(&GitCompare::Worktree));
        assert_eq!(spec_path.paths, vec!["file.txt"]);
        assert_eq!(spec_path.rev_key(), Some(c4.as_str()));
        assert_eq!(spec_path.repo_key(), Some("myrepo"));
        assert!(spec_path.matches_path("file.txt", dir));
        assert!(!spec_path.matches_path("other.rs", dir));

        // 3. Commit + pathspec `c1 file.txt`
        let spec_both = build_from_args(vec![c1.clone(), "file.txt".into()]);
        assert_eq!(
            spec_both.compare().map(GitCompare::raw_args),
            Some(vec![c1.clone()])
        );
        assert_eq!(spec_both.paths, vec!["file.txt"]);
        assert_eq!(spec_both.rev_key(), Some(c1.as_str()));
        assert!(spec_both.matches_path("file.txt", dir));

        // 4. Using `--` separator syntax
        let spec_sep = build_from_args(vec![c1.clone(), "--".into(), "file.txt".into()]);
        assert_eq!(
            spec_sep.compare().map(GitCompare::raw_args),
            Some(vec![c1.clone()])
        );
        assert_eq!(spec_sep.paths, vec!["file.txt"]);

        // 5. Database keys matching via NotesScope
        let mut db = crate::notes::NotesDB::new();
        let note = crate::notes::ReviewNote {
            id: "n1".into(),
            file: "file.txt".into(),
            location: crate::notes::NoteLocation::line(crate::notes::DiffCoord::new_side(1)),
            text: "Note".into(),
            ..Default::default()
        };
        crate::notes::add_note(&mut db, "myrepo", &c1, note.clone());
        crate::notes::add_note(&mut db, "myrepo", &c4, note.clone());
        crate::notes::add_note(&mut db, "myrepo", &format!("{c1}..{c3}"), note.clone());
        crate::notes::add_note(&mut db, "myrepo", "", note);

        let keys_c1 = spec_c1.notes.as_ref().unwrap().matched_rev_keys(&db);
        assert_eq!(keys_c1, vec![c1.as_str()]);

        let keys_head = spec_path.notes.as_ref().unwrap().matched_rev_keys(&db);
        assert_eq!(keys_head, vec![c4.as_str()]);

        let spec_range = build_from_args(vec![format!("{c1}..{c4}")]);
        let keys_range = spec_range.notes.as_ref().unwrap().matched_rev_keys(&db);
        assert_eq!(keys_range, vec![format!("{c1}..{c3}").as_str()]);

        let spec_empty = build_from_args(vec![c2.clone()]);
        assert!(
            spec_empty
                .notes
                .as_ref()
                .unwrap()
                .matched_rev_keys(&db)
                .is_empty()
        );

        let unrooted_scope = NotesScope::new(notes_path, "myrepo", None);
        let range_key = format!("{c1}..{c3}");
        let mut expected_all = vec!["", c1.as_str(), c4.as_str(), range_key.as_str()];
        expected_all.sort_unstable();
        let mut actual_unrooted = unrooted_scope.matched_rev_keys(&db);
        actual_unrooted.sort_unstable();
        assert_eq!(actual_unrooted, expected_all);
    }
}
