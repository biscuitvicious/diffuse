//! Unit tests for `NotesDB` persistence, querying, and mutation operations.

use super::*;
use crate::notes::{DiffCoord, NoteLocation, NoteStatus, ReviewNote};

#[test]
fn test_notes_add_and_query() {
    let mut db = NotesDB::new();
    let note = ReviewNote {
        id: "n1".into(),
        file: "src/main.rs".into(),
        location: NoteLocation::range(DiffCoord::new_side(10), DiffCoord::new_side(15)),
        text: "Check `this` out".into(),
        created_at: 1000,
        content_hash: None,
        ..Default::default()
    };

    add_note(&mut db, "myrepo", "c1", note.clone());

    let repo_notes: Vec<_> = notes_for_file(&db, "myrepo", "c1", "src/main.rs").collect();
    assert_eq!(repo_notes.len(), 1);
    assert_eq!(repo_notes[0].id, "n1");

    let all: Vec<_> = all_notes(&db, "myrepo").collect();
    assert_eq!(all.len(), 1);
}

#[test]
fn test_notes_remove() {
    let mut db = NotesDB::new();
    let note1 = ReviewNote {
        id: "n1".into(),
        file: "src/main.rs".into(),
        location: NoteLocation::range(DiffCoord::new_side(10), DiffCoord::new_side(15)),
        text: "First".into(),
        created_at: 1000,
        content_hash: None,
        ..Default::default()
    };
    let note2 = ReviewNote {
        id: "n2".into(),
        file: "src/main.rs".into(),
        location: NoteLocation::range(DiffCoord::new_side(20), DiffCoord::new_side(25)),
        text: "Second".into(),
        created_at: 1001,
        content_hash: None,
        ..Default::default()
    };

    add_note(&mut db, "myrepo", "c1", note1);
    add_note(&mut db, "myrepo", "c1", note2);

    let removed = remove_notes_in_range(&mut db, "myrepo", "c1", "src/main.rs", 12, 18);
    assert_eq!(removed, 1);

    let remaining: Vec<_> = notes_for_file(&db, "myrepo", "c1", "src/main.rs").collect();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, "n2");
}

#[test]
fn test_remove_note_by_id_targeted() {
    let mut db = NotesDB::new();
    let note1 = ReviewNote {
        id: "n1".into(),
        file: "src/main.rs".into(),
        location: NoteLocation::range(DiffCoord::new_side(10), DiffCoord::new_side(15)),
        text: "First".into(),
        created_at: 1000,
        content_hash: None,
        ..Default::default()
    };
    let note2 = ReviewNote {
        id: "n2".into(),
        file: "src/main.rs".into(),
        location: NoteLocation::range(DiffCoord::new_side(10), DiffCoord::new_side(15)),
        text: "Second (same line)".into(),
        created_at: 1001,
        content_hash: None,
        ..Default::default()
    };

    add_note(&mut db, "myrepo", "c1", note1);
    add_note(&mut db, "myrepo", "c1", note2);

    // Target specifically note1
    assert!(remove_note_by_id(
        &mut db,
        "myrepo",
        "c1",
        "src/main.rs",
        "n1"
    ));
    let remaining: Vec<_> = notes_for_file(&db, "myrepo", "c1", "src/main.rs").collect();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, "n2");
    assert_eq!(remaining[0].text, "Second (same line)");

    // Non-existent ID, rev, or repo returns false
    assert!(!remove_note_by_id(
        &mut db,
        "myrepo",
        "c1",
        "src/main.rs",
        "nonexistent"
    ));
    assert!(!remove_note_by_id(
        &mut db,
        "unknown_repo",
        "c1",
        "src/main.rs",
        "n2"
    ));
    assert!(!remove_note_by_id(
        &mut db,
        "myrepo",
        "unknown_rev",
        "src/main.rs",
        "n2"
    ));
    assert!(!remove_note_by_id(
        &mut db,
        "myrepo",
        "c1",
        "unknown_file.rs",
        "n2"
    ));

    // Removing last note cleans up file entry in DB
    assert!(remove_note_by_id(
        &mut db,
        "myrepo",
        "c1",
        "src/main.rs",
        "n2"
    ));
    assert_eq!(
        notes_for_file(&db, "myrepo", "c1", "src/main.rs").count(),
        0
    );
    assert!(!db.get("myrepo").unwrap().contains_key("c1"));
}

#[test]
fn test_update_note_text_targeted() {
    let mut db = NotesDB::new();
    let note = ReviewNote {
        id: "n1".into(),
        file: "src/main.rs".into(),
        location: NoteLocation::range(DiffCoord::new_side(10), DiffCoord::new_side(15)),
        text: "Initial text".into(),
        created_at: 1000,
        content_hash: None,
        ..Default::default()
    };
    add_note(&mut db, "myrepo", "c1", note);

    assert!(update_note_text(
        &mut db,
        "myrepo",
        "c1",
        "src/main.rs",
        "n1",
        "Updated text".into()
    ));

    let updated: Vec<_> = notes_for_file(&db, "myrepo", "c1", "src/main.rs").collect();
    assert_eq!(updated.len(), 1);
    assert_eq!(updated[0].id, "n1");
    assert_eq!(updated[0].text, "Updated text");
    assert_eq!(updated[0].start(), 10);
    assert_eq!(updated[0].end(), 15);
    assert_eq!(updated[0].created_at, 1000);

    // Non-existent ID, file, rev, or repo returns false
    assert!(!update_note_text(
        &mut db,
        "myrepo",
        "c1",
        "src/main.rs",
        "nonexistent",
        "New text".into()
    ));
    assert!(!update_note_text(
        &mut db,
        "unknown_repo",
        "c1",
        "src/main.rs",
        "n1",
        "New text".into()
    ));
    assert!(!update_note_text(
        &mut db,
        "myrepo",
        "unknown_rev",
        "src/main.rs",
        "n1",
        "New text".into()
    ));
    assert!(!update_note_text(
        &mut db,
        "myrepo",
        "c1",
        "other.rs",
        "n1",
        "New text".into()
    ));
}

#[test]
fn test_notes_isolated_across_heads() {
    let mut db = NotesDB::new();
    let note = ReviewNote {
        id: "n1".into(),
        file: "lib.rs".into(),
        location: NoteLocation::line(DiffCoord::new_side(1)),
        text: "head-scoped".into(),
        created_at: 1,
        content_hash: None,
        ..Default::default()
    };
    add_note(&mut db, "myrepo", "h1", note);

    assert_eq!(notes_for_file(&db, "myrepo", "h1", "lib.rs").count(), 1);
    // Bare repo or a different head must not see the note.
    assert_eq!(notes_for_file(&db, "myrepo", "", "lib.rs").count(), 0);
    assert_eq!(notes_for_file(&db, "myrepo", "h2", "lib.rs").count(), 0);
}

#[test]
fn test_commit_spec_matches() {
    // Both single commits: prefix matching in both directions
    assert!(commit_spec_matches("abc12345", "abc12"));
    assert!(commit_spec_matches("abc12", "abc12345"));
    assert!(commit_spec_matches("abc12345", "abc12345"));
    assert!(!commit_spec_matches("abc12345", "def678"));

    // Range vs single commit: never matches
    assert!(!commit_spec_matches("abc12..def34", "abc12"));
    assert!(!commit_spec_matches("abc12", "abc12..def34"));

    // Both ranges: both base and tip must match
    assert!(commit_spec_matches("abc12345..def67890", "abc12..def67"));
    assert!(commit_spec_matches("abc12..def67", "abc12345..def67890"));
    assert!(!commit_spec_matches("abc12345..def67890", "xyz99..def67"));
    assert!(!commit_spec_matches("abc12345..def67890", "abc12..xyz99"));
}

#[test]
fn test_notes_persistence() {
    let tmp = tempfile::NamedTempFile::new().unwrap();
    let file = tmp.path();

    let mut db = NotesDB::new();
    add_note(
        &mut db,
        "repo1",
        "c1",
        ReviewNote {
            id: "n1".into(),
            file: "lib.rs".into(),
            location: NoteLocation::line(DiffCoord::old_side(1)),
            text: "**important**".into(),
            created_at: 500,
            content_hash: None,
            ..Default::default()
        },
    );

    save_notes(file, &db).unwrap();

    let loaded = load_notes(file);
    assert_eq!(loaded.len(), 1);
    let loaded_notes: Vec<_> = notes_for_file(&loaded, "repo1", "c1", "lib.rs").collect();
    assert_eq!(loaded_notes.len(), 1);
    assert_eq!(loaded_notes[0].text, "**important**");
}

#[test]
fn test_query_notes_for_file_scoping_and_standalone() {
    let mut db = NotesDB::new();
    let note1 = ReviewNote {
        id: "n1".into(),
        file: "src/lib.rs".into(),
        location: NoteLocation::line(DiffCoord::new_side(10)),
        text: "note on scoped commit".into(),
        created_at: 1000,
        content_hash: None,
        ..Default::default()
    };
    let note2 = ReviewNote {
        id: "n2".into(),
        file: "src/other.rs".into(),
        location: NoteLocation::line(DiffCoord::new_side(20)),
        text: "note on other file".into(),
        created_at: 1001,
        content_hash: None,
        ..Default::default()
    };
    add_note(&mut db, "myrepo", "commit123", note1.clone());
    add_note(&mut db, "standalone_repo", "", note2.clone());

    // 1. Exact match
    let exact = query_notes_for_file(&db, Some("myrepo"), Some("commit123"), "src/lib.rs");
    assert_eq!(exact.len(), 1);
    assert_eq!(exact[0].id, "n1");

    // 2. Prefix match on revision
    let prefix_match = query_notes_for_file(&db, Some("myrepo"), Some("commit12"), "src/lib.rs");
    assert_eq!(prefix_match.len(), 1);
    assert_eq!(prefix_match[0].id, "n1");

    // 3. Querying with rev = None queries across all revisions for that repo
    let all_revs = query_notes_for_file(&db, Some("myrepo"), None, "src/lib.rs");
    assert_eq!(all_revs.len(), 1);
    assert_eq!(all_revs[0].id, "n1");

    let standalone = query_notes_for_file(&db, Some("standalone_repo"), None, "src/other.rs");
    assert_eq!(standalone.len(), 1);
    assert_eq!(standalone[0].id, "n2");

    // 4. Missing repo returns empty vec (fail-fast: notes disabled outside
    //    repo)
    let missing_repo = query_notes_for_file(&db, None, None, "src/lib.rs");
    assert!(missing_repo.is_empty());

    // 5. Querying scoped commit does not leak notes from other commits
    let mut db_multi = NotesDB::new();
    add_note(&mut db_multi, "myrepo", "commit123", note1.clone());
    add_note(&mut db_multi, "myrepo", "commit456", note2.clone());
    let leaked = query_notes_for_file(&db_multi, Some("myrepo"), Some("commit123"), "src/other.rs");
    assert!(
        leaked.is_empty(),
        "Notes from commit456 must not leak when querying commit123"
    );
}

#[test]
fn test_query_notes_for_file_multi_rev_order_is_deterministic() {
    let mk = |id: &str| ReviewNote {
        id: id.into(),
        file: "src/lib.rs".into(),
        location: NoteLocation::line(DiffCoord::new_side(1)),
        text: id.into(),
        created_at: 1000,
        content_hash: None,
        ..Default::default()
    };
    let mut db = NotesDB::new();
    add_note(&mut db, "myrepo", "c-rev", mk("from-c"));
    add_note(&mut db, "myrepo", "a-rev", mk("from-a"));
    add_note(&mut db, "myrepo", "b-rev", mk("from-b"));

    // rev_key=None spans all revisions: must come back in sorted rev order.
    let all = query_notes_for_file(&db, Some("myrepo"), None, "src/lib.rs");
    let ids: Vec<&str> = all.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(ids, vec!["from-a", "from-b", "from-c"]);
}

#[test]
fn test_note_files_for_repo() {
    let mut db = NotesDB::new();
    let note1 = ReviewNote {
        id: "n1".into(),
        file: "src/lib.rs".into(),
        location: NoteLocation::line(DiffCoord::new_side(10)),
        text: "note on lib".into(),
        created_at: 1000,
        content_hash: None,
        ..Default::default()
    };
    let note2 = ReviewNote {
        id: "n2".into(),
        file: "src/untouched.rs".into(),
        location: NoteLocation::line(DiffCoord::new_side(20)),
        text: "note on untouched".into(),
        created_at: 1001,
        content_hash: None,
        ..Default::default()
    };
    add_note(&mut db, "myrepo", "commit123", note1);
    add_note(&mut db, "myrepo", "commit123", note2);

    // Exact rev match
    let files = note_files_for_repo(&db, Some("myrepo"), Some("commit123"));
    assert_eq!(
        files,
        vec!["src/lib.rs".to_string(), "src/untouched.rs".to_string()]
    );

    // Prefix rev match
    let files = note_files_for_repo(&db, Some("myrepo"), Some("commit12"));
    assert_eq!(
        files,
        vec!["src/lib.rs".to_string(), "src/untouched.rs".to_string()]
    );

    // Query across all revisions
    let files = note_files_for_repo(&db, Some("myrepo"), None);
    assert_eq!(
        files,
        vec!["src/lib.rs".to_string(), "src/untouched.rs".to_string()]
    );

    // None repo returns empty
    let files = note_files_for_repo(&db, None, None);
    assert!(files.is_empty());

    // Non-existent repo returns empty
    let empty_db = NotesDB::new();
    let files = note_files_for_repo(&empty_db, Some("other"), None);
    assert!(files.is_empty());
}

#[test]
fn test_notes_db_status_and_reply_operations() {
    let mut db = NotesDB::new();
    let note = ReviewNote {
        id: "n1".into(),
        file: "src/lib.rs".into(),
        location: NoteLocation::line(DiffCoord::new_side(10)),
        text: "initial comment".into(),
        created_at: 1000,
        content_hash: None,
        status: NoteStatus::Open,
        original_source_rows: Vec::new(),
    };
    add_note(&mut db, "repo1", "c1", note);

    // set_note_status_by_id
    assert!(set_note_status_by_id(
        &mut db,
        "repo1",
        "c1",
        "src/lib.rs",
        "n1",
        NoteStatus::InProgress
    ));
    let n = notes_for_file(&db, "repo1", "c1", "src/lib.rs")
        .next()
        .unwrap();
    assert_eq!(n.status, NoteStatus::InProgress);

    // resolve_note_by_id
    assert!(resolve_note_by_id(
        &mut db,
        "repo1",
        "c1",
        "src/lib.rs",
        "n1"
    ));
    let n = notes_for_file(&db, "repo1", "c1", "src/lib.rs")
        .next()
        .unwrap();
    assert_eq!(n.status, NoteStatus::Resolved);

    // reopen_note_by_id
    assert!(reopen_note_by_id(
        &mut db,
        "repo1",
        "c1",
        "src/lib.rs",
        "n1"
    ));
    let n = notes_for_file(&db, "repo1", "c1", "src/lib.rs")
        .next()
        .unwrap();
    assert_eq!(n.status, NoteStatus::Open);

    // reply_to_note_by_id with status update
    assert!(reply_to_note_by_id(
        &mut db,
        "repo1",
        "c1",
        "src/lib.rs",
        "n1",
        "Addressed!",
        Some(NoteStatus::Resolved)
    ));
    let n = notes_for_file(&db, "repo1", "c1", "src/lib.rs")
        .next()
        .unwrap();
    assert_eq!(n.status, NoteStatus::Resolved);
    assert_eq!(n.text, "Addressed!\n\n> initial comment");

    // Missing notes return false
    assert!(!set_note_status_by_id(
        &mut db,
        "repo1",
        "c1",
        "src/lib.rs",
        "missing",
        NoteStatus::Open
    ));
    assert!(!set_note_status_by_id(
        &mut db,
        "missing_repo",
        "c1",
        "src/lib.rs",
        "n1",
        NoteStatus::Open
    ));
    assert!(!reply_to_note_by_id(
        &mut db,
        "repo1",
        "c1",
        "src/lib.rs",
        "missing",
        "hi",
        None
    ));
}

#[test]
fn test_find_and_update_note_in_repo() {
    let mut db = NotesDB::new();
    let note1 = ReviewNote {
        id: "abc-123".into(),
        file: "src/main.rs".into(),
        location: NoteLocation::line(DiffCoord::new_side(10)),
        text: "first note".into(),
        created_at: 100,
        content_hash: None,
        status: NoteStatus::Open,
        original_source_rows: Vec::new(),
    };
    let note2 = ReviewNote {
        id: "def-456".into(),
        file: "src/util.rs".into(),
        location: NoteLocation::line(DiffCoord::old_side(20)),
        text: "second note".into(),
        created_at: 200,
        content_hash: None,
        status: NoteStatus::InProgress,
        original_source_rows: Vec::new(),
    };
    add_note(&mut db, "myrepo", "commit1", note1);
    add_note(&mut db, "other", "commit2", note2);

    // Exact match by id with repo
    let (rev, file, n) = find_note_in_repo(&db, "myrepo", "abc-123").expect("found");
    assert_eq!(rev, "commit1");
    assert_eq!(file, "src/main.rs");
    assert_eq!(n.id, "abc-123");

    // Prefix match
    let (rev, file, n) = find_note_in_repo(&db, "myrepo", "abc").expect("found prefix");
    assert_eq!(rev, "commit1");
    assert_eq!(file, "src/main.rs");
    assert_eq!(n.id, "abc-123");

    // Note from other repo is NOT found in myrepo (fail-fast isolation!)
    assert!(find_note_in_repo(&db, "myrepo", "def").is_none());

    // Update note in repo
    let updated = update_note_in_repo(&mut db, "myrepo", "abc", |n| {
        n.status = NoteStatus::Resolved;
    });
    assert!(updated);
    let (_, _, n) = find_note_in_repo(&db, "myrepo", "abc-123").unwrap();
    assert_eq!(n.status, NoteStatus::Resolved);

    // Delete note in repo
    assert!(delete_note_in_repo(&mut db, "myrepo", "abc"));
    assert!(find_note_in_repo(&db, "myrepo", "abc-123").is_none());
}
