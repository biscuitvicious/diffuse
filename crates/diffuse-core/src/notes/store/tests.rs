//! Unit tests for [`NotesDB`] persistence, querying, and mutation operations.

use super::*;
use crate::notes::{DiffCoord, NoteLocation, NoteStatus, ReviewNote};

fn mk_note(id: &str, file: &str, start: u32, end: u32, text: &str) -> ReviewNote {
    ReviewNote {
        id: id.into(),
        file: file.into(),
        location: if start == end {
            NoteLocation::line(DiffCoord::new_side(start))
        } else {
            NoteLocation::range(DiffCoord::new_side(start), DiffCoord::new_side(end))
        },
        text: text.into(),
        created_at: 1000,
        content_hash: None,
        status: NoteStatus::Open,
        original_source_rows: Vec::new(),
    }
}

#[test]
fn test_notes_add_and_query() {
    let mut db = NotesDB::new();
    db.add(
        "c1",
        mk_note("n1", "src/main.rs", 10, 15, "Check `this` out"),
    );

    let rev_notes: Vec<_> = db.notes_for_file("c1", "src/main.rs").collect();
    assert_eq!(rev_notes.len(), 1);
    assert_eq!(rev_notes[0].id, "n1");
    assert_eq!(db.all_notes().count(), 1);
    assert_eq!(db.note_count(), 1);
    assert!(db.contains_rev("c1"));
    assert!(!db.is_empty());
}

#[test]
fn test_notes_remove_and_pruning() {
    let mut db = NotesDB::new();
    db.add("c1", mk_note("n1", "src/main.rs", 10, 15, "First"));
    db.add("c1", mk_note("n2", "src/main.rs", 20, 25, "Second"));

    let removed = db.remove_in_range("c1", "src/main.rs", 12, 18);
    assert_eq!(removed, 1);

    let remaining: Vec<_> = db.notes_for_file("c1", "src/main.rs").collect();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, "n2");

    // File-level note removal.
    let mut file_note = mk_note("nf", "src/main.rs", 1, 1, "File note");
    file_note.location = NoteLocation::File;
    db.add("c1", file_note);
    assert_eq!(db.remove_file_notes("c1", "src/main.rs"), 1);
    assert_eq!(db.remove_file_notes("missing", "src/main.rs"), 0);
}

#[test]
fn test_remove_by_id_targeted() {
    let mut db = NotesDB::new();
    db.add("c1", mk_note("n1", "src/main.rs", 10, 15, "First"));
    db.add(
        "c1",
        mk_note("n2", "src/main.rs", 10, 15, "Second (same line)"),
    );

    assert!(db.remove_by_id("c1", "src/main.rs", "n1"));
    let remaining: Vec<_> = db.notes_for_file("c1", "src/main.rs").collect();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, "n2");

    assert!(!db.remove_by_id("c1", "src/main.rs", "nonexistent"));
    assert!(!db.remove_by_id("unknown_rev", "src/main.rs", "n2"));
    assert!(!db.remove_by_id("c1", "unknown_file.rs", "n2"));

    assert!(db.remove_by_id("c1", "src/main.rs", "n2"));
    assert!(db.is_empty());
    assert!(!db.contains_rev("c1"));
}

#[test]
fn test_update_text_targeted() {
    let mut db = NotesDB::new();
    db.add("c1", mk_note("n1", "src/main.rs", 10, 15, "Initial text"));

    assert!(db.update_text("c1", "src/main.rs", "n1", "Updated text".into()));
    let updated: Vec<_> = db.notes_for_file("c1", "src/main.rs").collect();
    assert_eq!(updated.len(), 1);
    assert_eq!(updated[0].text, "Updated text");
    assert_eq!(updated[0].start(), 10);
    assert_eq!(updated[0].end(), 15);

    assert!(!db.update_text("c1", "src/main.rs", "nonexistent", "New".into()));
    assert!(!db.update_text("unknown_rev", "src/main.rs", "n1", "New".into()));
    assert!(!db.update_text("c1", "other.rs", "n1", "New".into()));
}

#[test]
fn test_notes_isolated_across_heads() {
    let mut db = NotesDB::new();
    db.add("h1", mk_note("n1", "lib.rs", 1, 1, "head-scoped"));

    assert_eq!(db.notes_for_file("h1", "lib.rs").count(), 1);
    assert_eq!(db.notes_for_file("", "lib.rs").count(), 0);
    assert_eq!(db.notes_for_file("h2", "lib.rs").count(), 0);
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

    assert_eq!(detect_notes_format(&keyed_file), None);
    assert!(NotesDB::load(&keyed_file, NotesStorageFormat::RepoKey, Some("repo1")).is_empty());
    assert!(NotesDB::load(&keyed_file, NotesStorageFormat::RepoKey, None).is_empty());
    assert!(NotesDB::load(&unkeyed_file, NotesStorageFormat::NoRepoKey, None).is_empty());

    let mut db1 = NotesDB::new();
    db1.add("c1", mk_note("n1", "lib.rs", 1, 1, "**important**"));
    let mut db2 = NotesDB::new();
    db2.add("c2", mk_note("n2", "other.rs", 7, 7, "second repo"));

    // RepoKey saves merge without clobbering other repos.
    db1.save(&keyed_file, NotesStorageFormat::RepoKey, Some("repo1"))
        .unwrap();
    db2.save(&keyed_file, NotesStorageFormat::RepoKey, Some("repo2"))
        .unwrap();
    assert_eq!(
        detect_notes_format(&keyed_file),
        Some(NotesStorageFormat::RepoKey)
    );
    let loaded1 = NotesDB::load(&keyed_file, NotesStorageFormat::RepoKey, Some("repo1"));
    let loaded2 = NotesDB::load(&keyed_file, NotesStorageFormat::RepoKey, Some("repo2"));
    assert_eq!(loaded1.notes_for_file("c1", "lib.rs").count(), 1);
    assert_eq!(loaded2.notes_for_file("c2", "other.rs").count(), 1);

    // Saving an empty DB removes only that repo_key entry, preserving repo2.
    NotesDB::new()
        .save(&keyed_file, NotesStorageFormat::RepoKey, Some("repo1"))
        .unwrap();
    let multi = load_multi_repo_notes(&keyed_file);
    assert!(!multi.contains_key("repo1"));
    assert!(multi.contains_key("repo2"));

    // NoRepoKey writes unwrapped 2-level JSON and ignores repo_key on load.
    db1.save(
        &unkeyed_file,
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
    let reloaded = NotesDB::load(&unkeyed_file, NotesStorageFormat::NoRepoKey, Some("other"));
    assert_eq!(
        reloaded.notes_for_file("c1", "lib.rs").next().unwrap().text,
        "**important**"
    );

    let edge = dir.path().join("edge.json");
    for content in ["{}", r#"{"rev": {}}"#, "[]", "{not valid json"] {
        fs::write(&edge, content).unwrap();
        assert_eq!(detect_notes_format(&edge), None, "content: {content}");
    }
}

#[test]
fn test_notes_db_deserialize_prunes_empty_entries() {
    let empty_array: NotesDB = serde_json::from_str(r#"{"rev1": {"a.rs": []}}"#).unwrap();
    assert!(empty_array.is_empty());
    assert_eq!(empty_array.note_count(), 0);
    assert!(!empty_array.contains_rev("rev1"));

    let empty_rev: NotesDB = serde_json::from_str(r#"{"rev1": {}}"#).unwrap();
    assert!(empty_rev.is_empty());
    assert_eq!(empty_rev.note_count(), 0);
}

#[test]
fn test_notes_db_select_revs_and_without_resolved() {
    let mut db = NotesDB::new();
    db.add("r1", mk_note("n1", "a.rs", 1, 1, "open note"));
    let mut resolved = mk_note("n2", "b.rs", 2, 2, "done");
    resolved.status = NoteStatus::Resolved;
    db.add("r1", resolved);
    db.add("r2", mk_note("n3", "c.rs", 3, 3, "other rev"));

    let only_r1 = db.select_revs(&["r1", "missing"]);
    assert_eq!(only_r1.note_count(), 2);
    assert!(only_r1.contains_rev("r1"));
    assert!(!only_r1.contains_rev("r2"));
    assert_eq!(only_r1.notes_for_rev("r1").count(), 2);

    let open_only = db.without_resolved();
    assert_eq!(open_only.note_count(), 2);
    assert!(open_only.find_by_id("n1").is_some());
    assert!(open_only.find_by_id("n2").is_none());
    assert!(open_only.find_by_id("n3").is_some());
}

#[test]
fn test_query_for_file_scoping_and_order() {
    let mut db = NotesDB::new();
    db.add("commit123", mk_note("n1", "src/lib.rs", 10, 10, "scoped"));
    db.add("commit456", mk_note("n2", "src/other.rs", 20, 20, "other"));

    assert_eq!(db.query_for_file(Some("commit123"), "src/lib.rs").len(), 1);
    assert_eq!(db.query_for_file(Some("commit12"), "src/lib.rs").len(), 1);
    assert_eq!(db.query_for_file(None, "src/lib.rs").len(), 1);
    assert!(
        db.query_for_file(Some("commit123"), "src/other.rs")
            .is_empty()
    );

    let mut ordered = NotesDB::new();
    ordered.add("c-rev", mk_note("from-c", "src/lib.rs", 1, 1, "c"));
    ordered.add("a-rev", mk_note("from-a", "src/lib.rs", 1, 1, "a"));
    ordered.add("b-rev", mk_note("from-b", "src/lib.rs", 1, 1, "b"));
    let ids: Vec<&str> = ordered
        .query_for_file(None, "src/lib.rs")
        .iter()
        .map(|n| n.id.as_str())
        .collect();
    assert_eq!(ids, vec!["from-a", "from-b", "from-c"]);
}

#[test]
fn test_files_listing() {
    let mut db = NotesDB::new();
    db.add("commit123", mk_note("n1", "src/lib.rs", 10, 10, "lib"));
    db.add(
        "commit123",
        mk_note("n2", "src/untouched.rs", 20, 20, "untouched"),
    );

    assert_eq!(
        db.files(Some("commit123")),
        vec!["src/lib.rs".to_string(), "src/untouched.rs".to_string()]
    );
    assert_eq!(
        db.files(Some("commit12")),
        vec!["src/lib.rs".to_string(), "src/untouched.rs".to_string()]
    );
    assert_eq!(
        db.files(None),
        vec!["src/lib.rs".to_string(), "src/untouched.rs".to_string()]
    );
    assert!(NotesDB::new().files(None).is_empty());
}

#[test]
fn test_status_reply_find_update_and_delete_methods() {
    let mut db = NotesDB::new();
    db.add("c1", mk_note("abc-123", "src/main.rs", 10, 10, "initial"));

    assert!(db.set_status_by_id("c1", "src/main.rs", "abc-123", NoteStatus::InProgress));
    assert_eq!(
        db.notes_for_file("c1", "src/main.rs")
            .next()
            .unwrap()
            .status,
        NoteStatus::InProgress
    );

    assert!(db.resolve_by_id("c1", "src/main.rs", "abc-123"));
    assert_eq!(
        db.notes_for_file("c1", "src/main.rs")
            .next()
            .unwrap()
            .status,
        NoteStatus::Resolved
    );

    assert!(db.reopen_by_id("c1", "src/main.rs", "abc-123"));
    assert_eq!(
        db.notes_for_file("c1", "src/main.rs")
            .next()
            .unwrap()
            .status,
        NoteStatus::Open
    );

    assert!(db.reply_by_id(
        "c1",
        "src/main.rs",
        "abc-123",
        "Addressed!",
        Some(NoteStatus::Resolved),
    ));
    let n = db.notes_for_file("c1", "src/main.rs").next().unwrap();
    assert_eq!(n.status, NoteStatus::Resolved);
    assert_eq!(n.text, "Addressed!\n\n> initial");

    assert!(db.set_status("abc-123", NoteStatus::Open));
    assert!(!db.set_status("missing", NoteStatus::Open));
    assert!(!db.set_status_by_id("c1", "src/main.rs", "missing", NoteStatus::Open));
    assert!(!db.reply_by_id("c1", "src/main.rs", "missing", "hi", None));

    let (rev, file, n) = db.find("abc-123").expect("exact");
    assert_eq!(
        (rev, file, n.id.as_str()),
        ("c1", Path::new("src/main.rs"), "abc-123")
    );
    let (rev, file, n) = db.find("abc").expect("prefix");
    assert_eq!(
        (rev, file, n.id.as_str()),
        ("c1", Path::new("src/main.rs"), "abc-123")
    );
    assert!(db.find("def").is_none());

    assert!(db.update("abc", |n| n.status = NoteStatus::Resolved));
    assert_eq!(
        db.find_by_id("abc-123").unwrap().2.status,
        NoteStatus::Resolved
    );
    assert!(db.delete("abc"));
    assert!(db.find("abc-123").is_none());
    assert!(db.is_empty());
}
