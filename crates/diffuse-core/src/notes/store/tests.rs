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

    add_note(&mut db, "c1", note.clone());

    let rev_notes: Vec<_> = notes_for_file(&db, "c1", "src/main.rs").collect();
    assert_eq!(rev_notes.len(), 1);
    assert_eq!(rev_notes[0].id, "n1");

    let all: Vec<_> = all_notes(&db).collect();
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

    add_note(&mut db, "c1", note1);
    add_note(&mut db, "c1", note2);

    let removed = remove_notes_in_range(&mut db, "c1", "src/main.rs", 12, 18);
    assert_eq!(removed, 1);

    let remaining: Vec<_> = notes_for_file(&db, "c1", "src/main.rs").collect();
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

    add_note(&mut db, "c1", note1);
    add_note(&mut db, "c1", note2);

    assert!(remove_note_by_id(&mut db, "c1", "src/main.rs", "n1"));
    let remaining: Vec<_> = notes_for_file(&db, "c1", "src/main.rs").collect();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, "n2");
    assert_eq!(remaining[0].text, "Second (same line)");

    // Non-existent ID, rev, or file returns false.
    assert!(!remove_note_by_id(
        &mut db,
        "c1",
        "src/main.rs",
        "nonexistent"
    ));
    assert!(!remove_note_by_id(
        &mut db,
        "unknown_rev",
        "src/main.rs",
        "n2"
    ));
    assert!(!remove_note_by_id(&mut db, "c1", "unknown_file.rs", "n2"));

    // Removing last note cleans up file and rev entries in DB.
    assert!(remove_note_by_id(&mut db, "c1", "src/main.rs", "n2"));
    assert_eq!(notes_for_file(&db, "c1", "src/main.rs").count(), 0);
    assert!(!db.contains_key("c1"));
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
    add_note(&mut db, "c1", note);

    assert!(update_note_text(
        &mut db,
        "c1",
        "src/main.rs",
        "n1",
        "Updated text".into()
    ));

    let updated: Vec<_> = notes_for_file(&db, "c1", "src/main.rs").collect();
    assert_eq!(updated.len(), 1);
    assert_eq!(updated[0].id, "n1");
    assert_eq!(updated[0].text, "Updated text");
    assert_eq!(updated[0].start(), 10);
    assert_eq!(updated[0].end(), 15);
    assert_eq!(updated[0].created_at, 1000);

    assert!(!update_note_text(
        &mut db,
        "c1",
        "src/main.rs",
        "nonexistent",
        "New text".into()
    ));
    assert!(!update_note_text(
        &mut db,
        "unknown_rev",
        "src/main.rs",
        "n1",
        "New text".into()
    ));
    assert!(!update_note_text(
        &mut db,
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
    add_note(&mut db, "h1", note);

    assert_eq!(notes_for_file(&db, "h1", "lib.rs").count(), 1);
    assert_eq!(notes_for_file(&db, "", "lib.rs").count(), 0);
    assert_eq!(notes_for_file(&db, "h2", "lib.rs").count(), 0);
}

#[test]
fn test_commit_spec_matches() {
    assert!(commit_spec_matches("abc12345", "abc12"));
    assert!(commit_spec_matches("abc12", "abc12345"));
    assert!(commit_spec_matches("abc12345", "abc12345"));
    assert!(!commit_spec_matches("abc12345", "def678"));

    assert!(!commit_spec_matches("abc12..def34", "abc12"));
    assert!(!commit_spec_matches("abc12", "abc12..def34"));

    assert!(commit_spec_matches("abc12345..def67890", "abc12..def67"));
    assert!(commit_spec_matches("abc12..def67", "abc12345..def67890"));
    assert!(!commit_spec_matches("abc12345..def67890", "xyz99..def67"));
    assert!(!commit_spec_matches("abc12345..def67890", "abc12..xyz99"));
}

#[test]
fn test_notes_persistence_repo_key_and_no_repo_key() {
    let dir = tempfile::tempdir().unwrap();
    let keyed_file = dir.path().join("shared.json");
    let unkeyed_file = dir.path().join("local").join("notes.json");

    // Missing files return empty DBs and None format.
    assert_eq!(detect_notes_format(&keyed_file), None);
    assert!(load_notes(&keyed_file, NotesStorageFormat::RepoKey, Some("repo1")).is_empty());
    assert!(load_notes(&keyed_file, NotesStorageFormat::RepoKey, None).is_empty());
    assert!(load_notes(&unkeyed_file, NotesStorageFormat::NoRepoKey, None).is_empty());

    let mut db1 = NotesDB::new();
    add_note(
        &mut db1,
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
    let mut db2 = NotesDB::new();
    add_note(
        &mut db2,
        "c2",
        ReviewNote {
            id: "n2".into(),
            file: "other.rs".into(),
            location: NoteLocation::line(DiffCoord::new_side(7)),
            text: "second repo".into(),
            created_at: 600,
            content_hash: None,
            ..Default::default()
        },
    );

    // RepoKey saves merge without clobbering other repos.
    save_notes(
        &keyed_file,
        &db1,
        NotesStorageFormat::RepoKey,
        Some("repo1"),
    )
    .unwrap();
    save_notes(
        &keyed_file,
        &db2,
        NotesStorageFormat::RepoKey,
        Some("repo2"),
    )
    .unwrap();
    assert_eq!(
        detect_notes_format(&keyed_file),
        Some(NotesStorageFormat::RepoKey)
    );
    let loaded1 = load_notes(&keyed_file, NotesStorageFormat::RepoKey, Some("repo1"));
    let loaded2 = load_notes(&keyed_file, NotesStorageFormat::RepoKey, Some("repo2"));
    assert_eq!(notes_for_file(&loaded1, "c1", "lib.rs").count(), 1);
    assert_eq!(notes_for_file(&loaded2, "c2", "other.rs").count(), 1);

    // Saving an empty DB removes only that repo_key entry, preserving repo2.
    save_notes(
        &keyed_file,
        &NotesDB::new(),
        NotesStorageFormat::RepoKey,
        Some("repo1"),
    )
    .unwrap();
    let multi = load_multi_repo_notes(&keyed_file);
    assert!(!multi.contains_key("repo1"));
    assert!(multi.contains_key("repo2"));

    // NoRepoKey writes unwrapped 2-level JSON and ignores repo_key on load.
    save_notes(
        &unkeyed_file,
        &db1,
        NotesStorageFormat::NoRepoKey,
        Some("ignored"),
    )
    .unwrap();
    assert_eq!(
        detect_notes_format(&unkeyed_file),
        Some(NotesStorageFormat::NoRepoKey)
    );
    let raw: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&unkeyed_file).unwrap()).unwrap();
    let top = raw.as_object().expect("top-level JSON object");
    assert_eq!(top.len(), 1);
    assert!(top.contains_key("c1"));
    assert!(!top.contains_key("ignored"));
    let reloaded = load_notes(&unkeyed_file, NotesStorageFormat::NoRepoKey, Some("other"));
    assert_eq!(
        notes_for_file(&reloaded, "c1", "lib.rs")
            .next()
            .unwrap()
            .text,
        "**important**"
    );

    // detect_notes_format edge cases: empty {}, nested empty {"rev": {}},
    // non-object JSON, corrupt JSON.
    let edge = dir.path().join("edge.json");
    for content in ["{}", r#"{"rev": {}}"#, "[]", "{not valid json"] {
        fs::write(&edge, content).unwrap();
        assert_eq!(detect_notes_format(&edge), None, "content: {content}");
    }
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
    add_note(&mut db, "commit123", note1.clone());
    add_note(&mut db, "commit456", note2.clone());

    assert_eq!(
        query_notes_for_file(&db, Some("commit123"), "src/lib.rs").len(),
        1
    );
    assert_eq!(
        query_notes_for_file(&db, Some("commit12"), "src/lib.rs").len(),
        1
    );
    assert_eq!(query_notes_for_file(&db, None, "src/lib.rs").len(), 1);
    assert!(
        query_notes_for_file(&db, Some("commit123"), "src/other.rs").is_empty(),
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
    add_note(&mut db, "c-rev", mk("from-c"));
    add_note(&mut db, "a-rev", mk("from-a"));
    add_note(&mut db, "b-rev", mk("from-b"));

    let all = query_notes_for_file(&db, None, "src/lib.rs");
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
    add_note(&mut db, "commit123", note1);
    add_note(&mut db, "commit123", note2);

    assert_eq!(
        note_files_for_repo(&db, Some("commit123")),
        vec!["src/lib.rs".to_string(), "src/untouched.rs".to_string()]
    );
    assert_eq!(
        note_files_for_repo(&db, Some("commit12")),
        vec!["src/lib.rs".to_string(), "src/untouched.rs".to_string()]
    );
    assert_eq!(
        note_files_for_repo(&db, None),
        vec!["src/lib.rs".to_string(), "src/untouched.rs".to_string()]
    );
    assert!(note_files_for_repo(&NotesDB::new(), None).is_empty());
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
    add_note(&mut db, "c1", note);

    assert!(set_note_status_by_id(
        &mut db,
        "c1",
        "src/lib.rs",
        "n1",
        NoteStatus::InProgress
    ));
    let n = notes_for_file(&db, "c1", "src/lib.rs").next().unwrap();
    assert_eq!(n.status, NoteStatus::InProgress);

    assert!(resolve_note_by_id(&mut db, "c1", "src/lib.rs", "n1"));
    let n = notes_for_file(&db, "c1", "src/lib.rs").next().unwrap();
    assert_eq!(n.status, NoteStatus::Resolved);

    assert!(reopen_note_by_id(&mut db, "c1", "src/lib.rs", "n1"));
    let n = notes_for_file(&db, "c1", "src/lib.rs").next().unwrap();
    assert_eq!(n.status, NoteStatus::Open);

    assert!(reply_to_note_by_id(
        &mut db,
        "c1",
        "src/lib.rs",
        "n1",
        "Addressed!",
        Some(NoteStatus::Resolved)
    ));
    let n = notes_for_file(&db, "c1", "src/lib.rs").next().unwrap();
    assert_eq!(n.status, NoteStatus::Resolved);
    assert_eq!(n.text, "Addressed!\n\n> initial comment");

    assert!(!set_note_status_by_id(
        &mut db,
        "c1",
        "src/lib.rs",
        "missing",
        NoteStatus::Open
    ));
    assert!(!reply_to_note_by_id(
        &mut db,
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
    add_note(&mut db, "commit1", note1);

    let (rev, file, n) = find_note_in_repo(&db, "abc-123").expect("found");
    assert_eq!(rev, "commit1");
    assert_eq!(file, "src/main.rs");
    assert_eq!(n.id, "abc-123");

    let (rev, file, n) = find_note_in_repo(&db, "abc").expect("found prefix");
    assert_eq!(rev, "commit1");
    assert_eq!(file, "src/main.rs");
    assert_eq!(n.id, "abc-123");

    assert!(find_note_in_repo(&db, "def").is_none());

    let updated = update_note_in_repo(&mut db, "abc", |n| {
        n.status = NoteStatus::Resolved;
    });
    assert!(updated);
    let (_, _, n) = find_note_in_repo(&db, "abc-123").unwrap();
    assert_eq!(n.status, NoteStatus::Resolved);

    assert!(delete_note_in_repo(&mut db, "abc"));
    assert!(find_note_in_repo(&db, "abc-123").is_none());
}
