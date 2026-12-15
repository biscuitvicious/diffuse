//! Unit tests for diff parsing and line number reconstruction.

use std::path::{Path, PathBuf};

use super::*;
const DIFF: &str = "diff --git a/src/a.rs b/src/a.rs
index 111..222 100644
--- a/src/a.rs
+++ b/src/a.rs
@@ -10,1 +10,2 @@ fn old() {
-old line one
+new line one
+new line two
diff --git a/README.md b/README.md
new file mode 100644
index 000..333
--- /dev/null
+++ b/README.md
@@ -0,0 +1,2 @@
+# Title
+Body
diff --git a/old.txt b/old.txt
deleted file mode 100644
index 444..000
--- a/old.txt
+++ /dev/null
@@ -1,2 +0,0 @@
-gone
-bye
diff --git a/old_renamed.rs b/new_renamed.rs
similarity index 90%
rename from old_renamed.rs
rename to new_renamed.rs
index 555..666 100644
--- a/old_renamed.rs
+++ b/new_renamed.rs
@@ -1,1 +1,1 @@
-same
+changed
";

#[test]
fn parse_diff_multi_file_new_deleted_rename() {
    let files = parse_diff(DIFF).unwrap();
    assert_eq!(files.len(), 4, "expected 4 files");
    let a = &files[0];
    assert_eq!(a.path, Path::new("src/a.rs"));
    assert_eq!(a.status, FileStatus::Modified, "file 0 modified");
    assert_eq!(a.hunks.len(), 1, "file 0 one hunk");
    assert_eq!(
        a.hunks[0]
            .rows
            .iter()
            .filter(|r| matches!(r, Row::Add { .. }))
            .count(),
        2,
        "2 adds"
    );
    assert_eq!(
        a.hunks[0]
            .rows
            .iter()
            .filter(|r| matches!(r, Row::Del { .. }))
            .count(),
        1,
        "1 del"
    );
    let add_row = a.hunks[0]
        .rows
        .iter()
        .find(|r| matches!(r, Row::Add { line: add_line, .. } if add_line.text == "new line one"))
        .expect("add row");
    assert_eq!(add_row.new_line(), Some(10), "add row newLine 10");
    let del_row = a.hunks[0]
        .rows
        .iter()
        .find(|r| matches!(r, Row::Del { .. }))
        .expect("del row");
    assert_eq!(del_row.old_line(), Some(10), "del row oldLine 10");
    assert_eq!(files[1].status, FileStatus::Added, "README added");
    assert_eq!(files[2].status, FileStatus::Deleted, "old.txt deleted");
    assert_eq!(files[3].status, FileStatus::Renamed);
    assert_eq!(
        files[3].old_path.as_deref(),
        Some(Path::new("old_renamed.rs")),
        "rename from"
    );
    assert_eq!(files[3].path, Path::new("new_renamed.rs"), "rename to");
}

#[test]
fn parse_diff_pure_rename_zero_hunks() {
    let diff = "diff --git a/src/old.rs b/src/new.rs
similarity index 100%
rename from src/old.rs
rename to src/new.rs
";
    let files = parse_diff(diff).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].status, FileStatus::Renamed);
    assert_eq!(files[0].old_path.as_deref(), Some(Path::new("src/old.rs")));
    assert_eq!(files[0].path, Path::new("src/new.rs"));
    assert!(files[0].hunks.is_empty());
}

#[test]
fn parse_diff_zero_hunk_modified_section_is_kept() {
    // A whitespace-insensitive tape (`git diff -w`): a file whose only
    // changes are whitespace-suppressed carries a complete `---`/`+++`
    // content section and zero hunks. It must survive parsing — the
    // resurface pass synthesizes its changes from the content snapshots.
    let diff = "diff --git a/f.rs b/f.rs
index 1111111..2222222 100644
--- a/f.rs
+++ b/f.rs
";
    let files = parse_diff(diff).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, Path::new("f.rs"));
    assert!(files[0].hunks.is_empty());
}

#[test]
fn parse_diff_bare_git_header_is_dropped() {
    // A `diff --git` line without a content section is not a file.
    let diff = "diff --git a/garbage b/garbage
";
    assert!(parse_diff(diff).unwrap().is_empty());
}

#[test]
fn test_diff_components_reverse_involution() {
    let files = parse_diff(DIFF).unwrap();
    for f in &files {
        let rev = f.clone().reverse();
        assert_eq!(
            rev.reverse(),
            *f,
            "DiffFile reverse is an involution for {}",
            f.path.display()
        );
        for h in &f.hunks {
            let h_rev = h.clone().reverse();
            assert_eq!(h_rev.reverse(), *h, "Hunk reverse is an involution");
            for r in &h.rows {
                let r_rev = r.clone().reverse();
                assert_eq!(r_rev.reverse(), *r, "Row reverse is an involution");
            }
        }
    }

    // Spans reverse
    let spans = Spans {
        del: vec![(0, 5), (10, 15)],
        add: vec![(2, 8)],
    };
    let rev_spans = spans.clone().reverse();
    assert_eq!(rev_spans.del, spans.add);
    assert_eq!(rev_spans.add, spans.del);
    assert_eq!(rev_spans.reverse(), spans);

    // Mod row reverse
    let mod_row = Row::mod_with_spans(
        DelLine::new(38, "old line text"),
        AddLine::new(42, "new line text"),
        spans.clone(),
    );
    let rev_mod = mod_row.clone().reverse();
    assert_eq!(rev_mod.kind(), RowKind::Mod);
    assert_eq!(rev_mod.text(), "old line text");
    assert_eq!(rev_mod.old_text(), Some("new line text"));
    assert_eq!(rev_mod.new_line(), Some(38));
    assert_eq!(rev_mod.old_line(), Some(42));
    assert_eq!(rev_mod.reverse(), mod_row);

    // MovSrc <-> MovTgt reverse
    let mov_src = Row::MovSrc {
        line: DelLine::new(10, "moved text"),
        spans: spans.clone(),
        cached_runs: vec![(RunKind::MovedSrc, "moved text".to_string())],
        group: None,
    };
    let rev_mov = mov_src.clone().reverse();
    assert_eq!(rev_mov.kind(), RowKind::Mov);
    assert_eq!(rev_mov.new_line(), Some(10));
    assert_eq!(rev_mov.reverse(), mov_src);

    // Grouped Add <-> Del reverse preserves the peer group (with N/M swapped)
    let grouped_add = Row::Add {
        line: AddLine::new(105, "grouped text"),
        spans: spans.clone(),
        cached_runs: vec![(RunKind::MovedTgt, "grouped text".to_string())],
        group: Some(PeerGroup {
            id: GroupId(3),
            slot: 1,
            slots: 3,
            n: 2,
            m: 3,
        }),
    };
    let rev_grouped = grouped_add.clone().reverse();
    assert_eq!(
        rev_grouped.group(),
        Some(PeerGroup {
            id: GroupId(3),
            slot: 1,
            slots: 3,
            n: 3,
            m: 2,
        })
    );
    assert_eq!(rev_grouped.old_line(), Some(105));
    assert_eq!(rev_grouped.reverse(), grouped_add);

    // Grouped Mod reverse swaps the peer group N/M like any group member
    let grouped_mod = Row::Mod {
        old_line: DelLine::new(38, "old line text"),
        new_line: AddLine::new(42, "new line text"),
        spans: spans.clone(),
        cached_runs: Vec::new(),
        group: Some(PeerGroup {
            id: GroupId(3),
            slot: 1,
            slots: 3,
            n: 2,
            m: 3,
        }),
    };
    let rev_grouped_mod = grouped_mod.clone().reverse();
    assert_eq!(
        rev_grouped_mod.group(),
        Some(PeerGroup {
            id: GroupId(3),
            slot: 1,
            slots: 3,
            n: 3,
            m: 2,
        })
    );
    assert_eq!(rev_grouped_mod.reverse(), grouped_mod);
}

#[test]
fn peer_group_wire_shape_has_no_role_tag() {
    let group = PeerGroup {
        id: GroupId(1),
        slot: 2,
        slots: 6,
        n: 5,
        m: 6,
    };
    let json = serde_json::to_string(&group).unwrap();
    assert_eq!(json, r#"{"id":1,"slot":2,"slots":6,"n":5,"m":6}"#);

    // Legacy persisted snapshots (e.g. saved `notes.json`) may omit `"slots"`;
    // deserialization defaults `slots` to 0, omits `"slots":0` on re-encode,
    // and keeps legacy `╭`/`│` display without falsely claiming `is_last()`.
    let legacy_json = r#"{"id":1,"slot":2,"n":5,"m":6}"#;
    let legacy: PeerGroup = serde_json::from_str(legacy_json).unwrap();
    assert_eq!(legacy.slots, 0);
    assert!(!legacy.is_first());
    assert!(!legacy.is_last());
    assert_eq!(crate::row::peer_group_char(Some(legacy)), '│');
    assert_eq!(serde_json::to_string(&legacy).unwrap(), legacy_json);
}

#[test]
fn test_parse_diff_tab_terminated_paths() {
    let diff = "diff --git a/plan/Ratatui Migration.md b/plan/Ratatui Migration.md\t
--- a/plan/Ratatui Migration.md\t
+++ b/plan/Ratatui Migration.md\t
@@ -1,1 +1,2 @@
 # Heading
+New Line
";
    let files = parse_diff(diff).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, Path::new("plan/Ratatui Migration.md"));
    assert!(!files[0].path.to_string_lossy().ends_with('\t'));
}

#[test]
fn test_parse_diff_quoted_paths_with_trailing_spaces_and_tabs() {
    let diff = "diff --git \"a/file with space \" \"b/file with space \"
--- \"a/file with space \"
+++ \"b/file with space \"
@@ -1,1 +1,1 @@
-old
+new
diff --git \"a/file\\twith\\ttab\" \"b/file\\twith\\ttab\"
--- \"a/file\\twith\\ttab\"
+++ \"b/file\\twith\\ttab\"
@@ -1,1 +1,1 @@
-old
+new
";
    let files = parse_diff(diff).unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].path, Path::new("file with space "));
    assert_eq!(files[1].path, Path::new("file\twith\ttab"));
}

#[test]
fn test_parse_diff_mode_change_only() {
    let diff = "diff --git a/script.sh b/script.sh
old mode 100644
new mode 100755
";
    let files = parse_diff(diff).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, Path::new("script.sh"));
    assert_eq!(files[0].old_mode.as_deref(), Some("100644"));
    assert_eq!(files[0].new_mode.as_deref(), Some("100755"));
    assert_eq!(files[0].status, FileStatus::ModeChanged);
    assert!(files[0].hunks.is_empty());
}

#[test]
fn test_parse_diff_rename_and_mode_change() {
    let diff = "diff --git a/old.sh b/new.sh
old mode 100644
new mode 100755
similarity index 100%
rename from old.sh
rename to new.sh
";
    let files = parse_diff(diff).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, Path::new("new.sh"));
    assert_eq!(files[0].old_path.as_deref(), Some(Path::new("old.sh")));
    assert_eq!(files[0].old_mode.as_deref(), Some("100644"));
    assert_eq!(files[0].new_mode.as_deref(), Some("100755"));
    assert_eq!(files[0].status, FileStatus::Renamed);
    assert!(files[0].hunks.is_empty());
}

#[test]
fn test_parse_diff_binary_files() {
    let diff = "diff --git a/logo.png b/logo.png
index 1234567..89abcdef 100644
Binary files a/logo.png and b/logo.png differ
diff --git a/old.bin b/new.bin
similarity index 80%
rename from old.bin
rename to new.bin
Binary files a/old.bin and b/new.bin differ
";
    let files = parse_diff(diff).unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].path, Path::new("logo.png"));
    assert!(files[0].is_binary);
    assert_eq!(files[0].status, FileStatus::Modified);
    assert!(files[0].hunks.is_empty());

    assert_eq!(files[1].path, Path::new("new.bin"));
    assert_eq!(files[1].old_path.as_deref(), Some(Path::new("old.bin")));
    assert!(files[1].is_binary);
    assert_eq!(files[1].status, FileStatus::Renamed);
    assert!(files[1].hunks.is_empty());
}

#[test]
fn test_parse_diff_unmodified_file() {
    let diff = "diff --git a/src/untouched.rs b/src/untouched.rs\nunmodified file mode 100644\n--- a/src/untouched.rs\n+++ b/src/untouched.rs\n";
    let files = parse_diff(diff).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, Path::new("src/untouched.rs"));
    assert_eq!(files[0].status, FileStatus::Unmodified);
    assert!(is_valid_diff_file(&files[0]));
    assert_eq!(files[0].status.reverse(), FileStatus::Unmodified);
}

#[test]
#[should_panic(expected = "line number must be non-zero (1-based)")]
fn test_del_line_zero_precondition() {
    let _ = DelLine::new(0, "deleted text");
}

#[test]
#[should_panic(expected = "line number must be non-zero (1-based)")]
fn test_add_line_zero_precondition() {
    let _ = AddLine::new(0, "added text");
}

#[test]
#[should_panic(expected = "old_pos line number must be non-zero (1-based)")]
fn test_ctx_line_zero_old_pos_precondition() {
    let _ = CtxLine::new(0, 1, "context text");
}

#[test]
#[should_panic(expected = "new_pos line number must be non-zero (1-based)")]
fn test_ctx_line_zero_new_pos_precondition() {
    let _ = CtxLine::new(1, 0, "context text");
}

#[test]
fn test_file_status_methods_and_string_equality() {
    let cases = [
        (FileStatus::Added, "added", FileStatus::Deleted),
        (FileStatus::Deleted, "deleted", FileStatus::Added),
        (FileStatus::Modified, "modified", FileStatus::Modified),
        (FileStatus::Renamed, "renamed", FileStatus::Renamed),
        (FileStatus::Untracked, "untracked", FileStatus::Untracked),
        (
            FileStatus::ModeChanged,
            "mode changed",
            FileStatus::ModeChanged,
        ),
        (FileStatus::Unmodified, "unmodified", FileStatus::Unmodified),
    ];

    for (status, str_repr, reversed) in cases {
        assert_eq!(status.as_str(), str_repr);
        assert_eq!(status.to_string(), str_repr);
        assert_eq!(status.reverse(), reversed);
        assert_eq!(status, str_repr);
        assert_eq!(str_repr, status);
        assert_eq!(&status, &str_repr);
        assert_eq!(&str_repr, &status);

        let parsed: FileStatus = str_repr.parse().unwrap();
        assert_eq!(parsed, status);

        let json = serde_json::to_string(&status).unwrap();
        assert_eq!(json, format!("\"{str_repr}\""));
        let deserialized: FileStatus = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized, status);
    }

    assert_eq!(FileStatus::default(), FileStatus::Modified);
    assert!("modechanged".parse::<FileStatus>().unwrap() == FileStatus::ModeChanged);
    assert!("invalid".parse::<FileStatus>().is_err());
}

/// An over-claimed header (6/6 for a 3-row body) must be refused, naming the
/// file, the hunk position, and both extents — even though the trailing
/// blank input line would otherwise materialize as an empty context row.
#[test]
fn test_over_claimed_hunk_header_is_refused() {
    let diff = "diff --git a/f.rs b/f.rs\nindex 111..222 100644\n--- a/f.rs\n+++ b/f.rs\n@@ -1,6 +1,6 @@ fn f()\n ctx\n-del\n+add\n";
    let err = parse_diff(diff).expect_err("over-claimed header must be refused");
    assert_eq!(err.path, Path::new("f.rs"));
    assert_eq!((err.old_start, err.new_start), (1, 1));
    assert_eq!((err.declared_old, err.declared_new), (6, 6));
    assert_eq!((err.actual_old, err.actual_new), (3, 3));
    let msg = err.to_string();
    assert!(
        msg.contains("claims 6 old / 6 new") && msg.contains("carries 3 old / 3 new"),
        "message must name both extents, got: {msg}"
    );
    assert!(
        msg.contains("'f.rs'"),
        "message must name the file, got: {msg}"
    );
}

/// An under-claimed header (1/1 for a body carrying 2/2) must be refused:
/// the rows overflow the declared extent.
#[test]
fn test_under_claimed_hunk_header_is_refused() {
    let diff = "diff --git a/f.rs b/f.rs\nindex 111..222 100644\n--- a/f.rs\n+++ b/f.rs\n@@ -1,1 +1,1 @@ fn f()\n ctx\n-del\n+add\n";
    let err = parse_diff(diff).expect_err("under-claimed header must be refused");
    assert_eq!(err.path, Path::new("f.rs"));
    assert_eq!((err.declared_old, err.declared_new), (1, 1));
    assert_eq!((err.actual_old, err.actual_new), (2, 2));
}

/// A stripped-whitespace blank line inside an exactly-claimed hunk stays a
/// tolerated empty context row consuming one line on each side.
#[test]
fn test_exact_hunk_with_blank_context_row_is_accepted() {
    let diff = "diff --git a/f.rs b/f.rs\nindex 111..222 100644\n--- a/f.rs\n+++ b/f.rs\n@@ -1,3 +1,3 @@ fn f()\n ctx\n-del\n+add\n\n";
    let files = parse_diff(diff).expect("exact counts must parse");
    assert_eq!(files.len(), 1);
    let rows = &files[0].hunks[0].rows;
    assert_eq!(
        rows.len(),
        4,
        "blank line must materialize as a context row"
    );
    match &rows[3] {
        Row::Ctx { line: c, .. } => {
            assert_eq!((c.old_pos, c.new_pos), (3, 3));
            assert!(c.text.is_empty(), "blank row carries no text");
        }
        other => panic!("blank line must parse as context, got: {other:?}"),
    }
}

/// Only the corrupt hunk's file is dropped: files parsed before the corrupt
/// hunk are still yielded, then parsing stops with the mismatch.
#[test]
fn test_first_valid_file_survives_later_corrupt_hunk() {
    let diff = "diff --git a/good.rs b/good.rs\n--- a/good.rs\n+++ b/good.rs\n@@ -1,1 +1,1 @@\n-one\n+ONE\ndiff --git a/bad.rs b/bad.rs\n--- a/bad.rs\n+++ b/bad.rs\n@@ -1,9 +1,9 @@\n-x\n+y\n";
    let mut yielded = Vec::new();
    let err = parse_diff_for_each(diff, |f| yielded.push(f.path.clone()))
        .expect_err("corrupt second file must be refused");
    assert_eq!(
        yielded,
        vec![PathBuf::from("good.rs")],
        "valid prefix must yield"
    );
    assert_eq!(err.path, Path::new("bad.rs"));
    assert_eq!((err.declared_old, err.actual_old), (9, 2));
}

/// A hunk whose header follows another hunk validates the closed hunk
/// against its own declaration, not the running counters alone.
#[test]
fn test_second_hunk_corruption_is_refused() {
    let diff = "diff --git a/f.rs b/f.rs\n--- a/f.rs\n+++ b/f.rs\n@@ -1,1 +1,1 @@\n-one\n+ONE\n@@ -2,7 +2,7 @@\n-two\n+TWO\n";
    let err = parse_diff(diff).expect_err("corrupt second hunk must be refused");
    assert_eq!((err.old_start, err.new_start), (2, 2));
    assert_eq!((err.declared_old, err.actual_old), (7, 2));
}

#[test]
fn test_row_display_formatting() {
    let top = PeerGroup {
        id: GroupId(1),
        slot: 0,
        slots: 3,
        n: 1,
        m: 3,
    };
    let cont = PeerGroup {
        id: GroupId(1),
        slot: 1,
        slots: 3,
        n: 1,
        m: 3,
    };
    let end = PeerGroup {
        id: GroupId(1),
        slot: 2,
        slots: 3,
        n: 1,
        m: 3,
    };
    let single = PeerGroup {
        id: GroupId(2),
        slot: 0,
        slots: 1,
        n: 1,
        m: 1,
    };
    let grp_top = Some(top);
    let grp_cont = Some(cont);
    let grp_end = Some(end);

    assert_eq!(crate::row::peer_group_char(None), ' ');
    assert_eq!(crate::row::peer_group_char(grp_top), '╭');
    assert_eq!(crate::row::peer_group_char(grp_cont), '│');
    assert_eq!(crate::row::peer_group_char(grp_end), '╰');
    assert_eq!(crate::row::peer_group_char(Some(single)), '│');
    assert!(top.is_first() && !top.is_last());
    assert!(!cont.is_first() && !cont.is_last());
    assert!(!end.is_first() && end.is_last());
    assert!(single.is_first() && single.is_last());

    // Ctx (plain, blank, grouped middle and closing)
    let ctx = Row::ctx(CtxLine::new(999, 1000, "    fn main() {"));
    assert_eq!(ctx.to_string(), " 999 1000   │    fn main() {");
    let blank_ctx = Row::ctx(CtxLine::new(10, 10, ""));
    assert_eq!(blank_ctx.to_string(), "  10   10   │");
    let grouped_ctx = Row::ctx(CtxLine::new(12, 14, "}")).with_group(grp_cont);
    assert_eq!(grouped_ctx.to_string(), "  12   14 │ │}");
    let grouped_end = Row::ctx(CtxLine::new(13, 15, "}")).with_group(grp_end);
    assert_eq!(grouped_end.to_string(), "  13   15 ╰ │}");

    // Del (plain unwrapped, merged same-kind unwrapped, mixed with MovedSrc,
    // all MovedSrc)
    let del = Row::del(DelLine::new(42, "    old();"));
    assert_eq!(del.to_string(), "  42       -│    old();");
    let del_merged = Row::Del {
        line: DelLine::new(42, "ab"),
        spans: Spans::default(),
        cached_runs: vec![
            (RunKind::Del, "a".to_string()),
            (RunKind::Del, String::new()),
            (RunKind::Del, "b".to_string()),
        ],
        group: None,
    };
    assert_eq!(del_merged.to_string(), "  42       -│ab");
    let del_moved = Row::Del {
        line: DelLine::new(42, "let x = foo;"),
        spans: Spans::default(),
        cached_runs: vec![
            (RunKind::Del, "let x = ".to_string()),
            (RunKind::MovedSrc, "foo".to_string()),
            (RunKind::Del, ";".to_string()),
        ],
        group: grp_top,
    };
    assert_eq!(del_moved.to_string(), "  42      ╭-│[-let x = ][<foo][-;]");
    let del_all_moved = Row::Del {
        line: DelLine::new(42, "foo"),
        spans: Spans::default(),
        cached_runs: vec![(RunKind::MovedSrc, "foo".to_string())],
        group: grp_cont,
    };
    assert_eq!(del_all_moved.to_string(), "  42      │-│[<foo]");

    // Add (plain unwrapped, mixed with MovedTgt, all MovedTgt)
    let add = Row::add(AddLine::new(7, "    new();"));
    assert_eq!(add.to_string(), "        7  +│    new();");
    let add_moved = Row::Add {
        line: AddLine::new(8, "    fmt,}"),
        spans: Spans::default(),
        cached_runs: vec![
            (RunKind::Add, "    ".to_string()),
            (RunKind::MovedTgt, "fmt".to_string()),
            (RunKind::MovedTgt, ",".to_string()),
            (RunKind::Add, "}".to_string()),
        ],
        group: grp_cont,
    };
    assert_eq!(add_moved.to_string(), "        8 │+│[+    ][>fmt,][+}]");
    let add_all_moved = Row::Add {
        line: AddLine::new(9, "};"),
        spans: Spans::default(),
        cached_runs: vec![(RunKind::MovedTgt, "};".to_string())],
        group: grp_cont,
    };
    assert_eq!(add_all_moved.to_string(), "        9 │+│[>};]");

    // Mod (merged runs, uncached fallback, identical uncached, 5-digit lines)
    let mod_row = Row::Mod {
        old_line: DelLine::new(999, "    if a {"),
        new_line: AddLine::new(1000, "    if b {"),
        spans: Spans::default(),
        cached_runs: vec![
            (RunKind::Ctx, "    ".to_string()),
            (RunKind::Ctx, "if ".to_string()),
            (RunKind::Del, "a".to_string()),
            (RunKind::Add, "b".to_string()),
            (RunKind::Ctx, " {".to_string()),
        ],
        group: grp_top,
    };
    assert_eq!(mod_row.to_string(), " 999 1000 ╭~│    if [-a][+b] {");

    let mod_uncached = Row::mod_row(DelLine::new(1, "old"), AddLine::new(2, "new"));
    assert_eq!(mod_uncached.to_string(), "   1    2  ~│[-old][+new]");

    let mod_identical_uncached =
        Row::mod_row(DelLine::new(10000, "same"), AddLine::new(10001, "same"));
    assert_eq!(mod_identical_uncached.to_string(), "10000 10001  ~│same");

    // MovSrc / MovTgt (plain unwrapped and edited)
    let mov_src = Row::MovSrc {
        line: DelLine::new(46, "foo();"),
        spans: Spans::default(),
        cached_runs: Vec::new(),
        group: None,
    };
    assert_eq!(mov_src.to_string(), "  46       <│foo();");
    let mov_src_edited = Row::MovSrc {
        line: DelLine::new(46, "    foo();"),
        spans: Spans::default(),
        cached_runs: vec![
            (RunKind::Del, "    ".to_string()),
            (RunKind::Ctx, "foo();".to_string()),
        ],
        group: grp_top,
    };
    assert_eq!(mov_src_edited.to_string(), "  46      ╭<│[-    ]foo();");

    let mov_tgt = Row::MovTgt {
        line: AddLine::new(52, "foo();"),
        spans: Spans::default(),
        cached_runs: Vec::new(),
        group: None,
    };
    assert_eq!(mov_tgt.to_string(), "       52  >│foo();");
    let mov_tgt_edited = Row::MovTgt {
        line: AddLine::new(52, "    foo();"),
        spans: Spans::default(),
        cached_runs: vec![
            (RunKind::Add, "    ".to_string()),
            (RunKind::Ctx, "foo();".to_string()),
        ],
        group: None,
    };
    assert_eq!(mov_tgt_edited.to_string(), "       52  >│[+    ]foo();");

    // Sep
    let sep = Row::Sep("@@ -1,2 +1,3 @@".to_string());
    assert_eq!(sep.to_string(), "          S │@@ -1,2 +1,3 @@");
}

#[test]
fn test_row_display_escapes_ascii_control_chars() {
    // Every ASCII control character and literal backslash is written in
    // backslash-escape form, in bare text and inside bracketed runs alike;
    // other printable ASCII and non-ASCII text pass through untouched.
    let ctx = Row::ctx(CtxLine::new(1, 1, "\0\x07\x08\t\n\x0b\x0c\r\x1b\x7f|\\|→"));
    assert_eq!(
        ctx.to_string(),
        "   1    1   │\\0\\a\\b\\t\\n\\v\\f\\r\\x1b\\x7f|\\\\|→"
    );

    let modified = Row::Mod {
        old_line: DelLine::new(2, "\told"),
        new_line: AddLine::new(2, "\tnew\r"),
        spans: Spans::default(),
        cached_runs: vec![
            (RunKind::Ctx, "\t".to_string()),
            (RunKind::Del, "old".to_string()),
            (RunKind::Add, "new\r".to_string()),
        ],
        group: None,
    };
    assert_eq!(modified.to_string(), "   2    2  ~│\\t[-old][+new\\r]");

    // Uncached Mod fallback and Sep escape too.
    let uncached = Row::mod_row(DelLine::new(3, "a\tb"), AddLine::new(3, "a\nb"));
    assert_eq!(uncached.to_string(), "   3    3  ~│[-a\\tb][+a\\nb]");
    let sep = Row::Sep("\x0c".to_string());
    assert_eq!(sep.to_string(), "          S │\\f");
}

#[cfg(unix)]
#[test]
fn test_unquote_git_path_octal_non_utf8_and_serde() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    let diff = "diff --git \"a/dir/bad\\377file.rs\" \"b/dir/bad\\377file.rs\"\n\
--- \"a/dir/bad\\377file.rs\"\n\
+++ \"b/dir/bad\\377file.rs\"\n\
@@ -1,1 +1,1 @@\n\
-old\n\
+new\n";
    let files = parse_diff(diff).unwrap();
    assert_eq!(files.len(), 1);
    let expected = Path::new(OsStr::from_bytes(b"dir/bad\xfffile.rs"));
    assert_eq!(files[0].path, expected);

    // JSON serialization must succeed with U+FFFD fallback rather than
    // erroring.
    let json = serde_json::to_string(&files[0]).unwrap();
    assert!(json.contains("\"path\":\"dir/bad\u{FFFD}file.rs\""));
}

#[test]
fn test_macos_nfd_unicode_and_quoted_paths_parse_and_display() {
    let diff = "diff --git \"a/my dir/caf\\303\\251_nfd_e\\314\\201.rs\" \"b/my dir/caf\\303\\251_nfd_e\\314\\201.rs\"\n\
--- \"a/my dir/caf\\303\\251_nfd_e\\314\\201.rs\"\n\
+++ \"b/my dir/caf\\303\\251_nfd_e\\314\\201.rs\"\n\
@@ -1,1 +1,1 @@\n\
-old\n\
+new\n";
    let files = parse_diff(diff).unwrap();
    assert_eq!(files.len(), 1);
    let expected = Path::new("my dir/caf\u{00e9}_nfd_e\u{0301}.rs");
    assert_eq!(files[0].path, expected);
    assert_eq!(
        path_display(&files[0].path).as_ref(),
        "my dir/caf\u{00e9}_nfd_e\u{0301}.rs"
    );

    // Git escaped tabs, quotes, and backslashes unquote losslessly.
    let unquoted = unquote_git_path(r#""dir/a\\b\t\"c\".rs""#);
    assert_eq!(unquoted, PathBuf::from("dir/a\\b\t\"c\".rs"));
}

#[cfg(windows)]
#[test]
fn test_windows_path_display_drive_relative_unc_verbatim_and_surrogates() {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};

    assert_eq!(path_display(Path::new(r"C:\a\b.rs")), "C:/a/b.rs");
    // Drive-relative paths must NOT gain a `/` right after `C:`.
    assert_eq!(path_display(Path::new(r"C:a\b.rs")), "C:a/b.rs");
    assert_eq!(path_display(Path::new(r".\sub\file.rs")), "./sub/file.rs");
    assert_eq!(
        path_display(Path::new(r"\\server\share\a\b.rs")),
        r"\\server\share/a/b.rs"
    );
    assert_eq!(path_display(Path::new(r"\\?\C:\a\b.rs")), r"\\?\C:/a/b.rs");

    // Lone UTF-16 surrogates (WTF-8) split cleanly on ASCII delimiters and
    // degrade to U+FFFD at the display/JSON boundary.
    let mut wide: Vec<u16> = r"C:\dir_".encode_utf16().collect();
    wide.push(0xD800);
    wide.extend(r"\file.rs:42".encode_utf16());
    let raw = OsString::from_wide(&wide);
    let colon_pos = raw
        .as_encoded_bytes()
        .iter()
        .rposition(|&b| b == b':')
        .unwrap();
    let (head, tail) = os_str_split_at_ascii_byte(&raw, colon_pos);
    assert_eq!(tail, std::ffi::OsStr::new("42"));
    assert_eq!(path_display(Path::new(head)), "C:/dir_\u{FFFD}/file.rs");

    let file = DiffFile::new(PathBuf::from(head));
    let json = serde_json::to_string(&file).unwrap();
    assert!(json.contains("\"path\":\"C:/dir_\u{FFFD}/file.rs\""));
}
