//! Unit tests for `DiffCoord`, `LineHash`, and review note anchoring.

use std::{
    mem,
    num::NonZeroU32,
    panic::{AssertUnwindSafe, catch_unwind},
    slice,
};

use diffuse_syntax::color::TokenColor;

use super::*;
use crate::{
    merge::RunKind,
    notes::{NoteLocation, ReviewNote},
    parse::{GroupId, PeerGroup, RowKind},
    wire::{MovSide, OutputRow, OutputRun},
};

#[test]
fn test_line_hash_zero_cost_option_representation() {
    // Zero-cost representation: Option<LineHash> occupies 4 bytes with no
    // discriminant overhead
    assert_eq!(mem::size_of::<LineHash>(), 4);
    assert_eq!(mem::size_of::<Option<LineHash>>(), 4);
    assert_eq!(mem::align_of::<Option<LineHash>>(), 4);
}

#[test]
fn test_line_hash_encapsulation_behaviour() {
    // Parsing from hex roundtrip
    let hash = LineHash::from_hex("deadbeef").unwrap();
    let hex_str = hash.to_hex();
    let parsed = LineHash::from_hex(&hex_str).unwrap();
    assert_eq!(hash, parsed);
    assert_eq!(hash.get(), parsed.get());

    // Non-zero guarantee: zero wraps to 1
    let zero_hash = LineHash::from_hex("00000000").unwrap();
    assert_eq!(zero_hash.get(), 1);
}

#[test]
fn test_row_aware_hash_and_anchoring() {
    let run = |kind: RunKind, text: &str| OutputRun {
        kind,
        color: TokenColor::Default,
        sgr: None,
        text: text.to_owned().into(),
    };
    let row = |kind: RowKind, old: Option<u32>, new: Option<u32>, text: &str| OutputRow {
        kind,
        mov_side: None,
        old_line: old,
        new_line: new,
        runs: vec![run(RunKind::Ctx, text)],
        wholesale: false,
        group: None,
    };

    // 1. Context-line gate (gap notes): the stored rows must reproduce the file
    //    content at the location's exact primary coordinates.
    let file_lines = vec![
        "// header".to_string(),
        "fn foo() {".to_string(),
        "    let x = 42;".to_string(),
        "}".to_string(),
        "// footer".to_string(),
    ];
    let ctx2 = row(RowKind::Ctx, Some(2), Some(2), "fn foo() {");
    let ctx3 = row(RowKind::Ctx, Some(3), Some(3), "    let x = 42;");
    let ctx4 = row(RowKind::Ctx, Some(4), Some(4), "}");

    let note_multi = ReviewNote {
        id: "n_multi".into(),
        file: "foo.rs".into(),
        location: NoteLocation::Range {
            start: DiffCoord::from_row(&ctx2).unwrap(),
            end: DiffCoord::from_row(&ctx4).unwrap(),
        },
        text: "check function".into(),
        original_source_rows: vec![ctx2.clone(), ctx3.clone(), ctx4.clone()],
        content_hash: LineHash::of_rows(&[ctx2.clone(), ctx3.clone(), ctx4.clone()]),
        ..Default::default()
    };

    assert!(note_anchors_in_context_lines(&note_multi, &file_lines));

    // Modified one line in the middle -> gate fails
    let file_lines_modified = vec![
        "// header".to_string(),
        "fn foo() {".to_string(),
        "    let x = 43;".to_string(),
        "}".to_string(),
        "// footer".to_string(),
    ];
    assert!(!note_anchors_in_context_lines(
        &note_multi,
        &file_lines_modified
    ));

    // Out of bounds -> gate fails
    let short_file = vec!["// header".to_string(), "fn foo() {".to_string()];
    assert!(!note_anchors_in_context_lines(&note_multi, &short_file));

    // A stored row whose text contradicts its own coordinate -> gate fails
    let note_wrong_text = ReviewNote {
        original_source_rows: vec![row(RowKind::Ctx, Some(3), Some(3), "    let x = 43;")],
        ..note_multi.clone()
    };
    assert!(!note_anchors_in_context_lines(
        &note_wrong_text,
        &file_lines
    ));

    // Out of bounds -> gate fails
    let short_file = vec!["// header".to_string(), "fn foo() {".to_string()];
    assert!(!note_anchors_in_context_lines(&note_multi, &short_file));

    // Rows without a primary-side number cannot be verified -> gate fails
    let note_unverifiable = ReviewNote {
        original_source_rows: vec![row(RowKind::Ctx, None, None, "fn foo() {")],
        ..note_multi.clone()
    };
    assert!(!note_anchors_in_context_lines(
        &note_unverifiable,
        &file_lines
    ));

    // Note without stored rows cannot anchor
    let note_without_rows = ReviewNote {
        id: "n_no_rows".into(),
        file: "foo.rs".into(),
        location: NoteLocation::range(DiffCoord::new_side(2), DiffCoord::new_side(4)),
        text: "note without rows".into(),
        content_hash: None,
        ..Default::default()
    };
    assert!(!note_anchors_in_context_lines(
        &note_without_rows,
        &file_lines
    ));

    // Coordinates still gate the lookup: duplicated chunks elsewhere in the
    // file do not re-anchor the note at a different line.
    let file_with_duplicate = vec![
        "// header".to_string(),
        "fn foo() {".to_string(),
        "    let x = 42;".to_string(),
        "}".to_string(),
        "// duplicate below".to_string(),
        "fn foo() {".to_string(),
        "    let x = 42;".to_string(),
        "}".to_string(),
    ];
    let shifted = ReviewNote {
        location: NoteLocation::Range {
            start: DiffCoord::from_row(&ctx2).unwrap(),
            end: DiffCoord {
                old_line_num: NonZeroU32::new(7),
                new_line_num: NonZeroU32::new(7),
            },
        },
        ..note_multi.clone()
    };
    assert!(
        !note_anchors_in_context_lines(&shifted, &file_with_duplicate),
        "the gate checks the exact recorded span, not a content search"
    );
    assert!(note_anchors_in_context_lines(
        &note_multi,
        &file_with_duplicate
    ));

    // 2. Output-row anchoring: exact both-side coordinate match first, then a
    //    complete structural hash comparison over the located window.

    // A mod row pairs old and new content.
    let mod_row = OutputRow {
        kind: RowKind::Mod,
        mov_side: None,
        old_line: Some(12),
        new_line: Some(15),
        runs: vec![
            run(RunKind::Ctx, "fn foo("),
            run(RunKind::Del, "old"),
            run(RunKind::Add, "new"),
            run(RunKind::Ctx, ") {}"),
        ],
        wholesale: false,
        group: None,
    };
    let old_only_row = row(RowKind::Del, Some(3), None, "old debt");
    let rows = vec![old_only_row.clone(), mod_row.clone()];

    // Note anchored to the mod row's full coordinate: both sides must
    // match.
    let note_mod = ReviewNote {
        id: "n_mod".into(),
        file: "foo.rs".into(),
        location: NoteLocation::Line {
            coord: DiffCoord::from_row(&mod_row).unwrap(),
        },
        text: "mod note".into(),
        original_source_rows: vec![mod_row.clone()],
        content_hash: LineHash::of_rows(slice::from_ref(&mod_row)),
        ..Default::default()
    };
    assert!(
        note_anchors_in_rows(&note_mod, &rows),
        "mod row anchors via exact (old, new) pair"
    );

    // Same new line number but different old side -> no anchor.
    let mismatched_side_row = OutputRow {
        kind: RowKind::Ctx,
        old_line: Some(9),
        ..mod_row.clone()
    };
    assert!(
        !note_anchors_in_rows(&note_mod, &[mismatched_side_row]),
        "coordinates must match on both sides"
    );

    // Same coordinates but recolored presentation -> the complete hash
    // detects the difference.
    let mut recolored = mod_row.clone();
    recolored.runs[1].color = TokenColor::Keyword;
    assert!(!note_anchors_in_rows(&note_mod, &[recolored]));

    // Old-side note anchors on single-side rows by exact pair.
    let note_old = ReviewNote {
        id: "n_old".into(),
        file: "foo.rs".into(),
        location: NoteLocation::Line {
            coord: DiffCoord::from_row(&old_only_row).unwrap(),
        },
        text: "old note".into(),
        original_source_rows: vec![old_only_row.clone()],
        content_hash: LineHash::of_rows(slice::from_ref(&old_only_row)),
        ..Default::default()
    };
    assert!(note_anchors_in_rows(&note_old, &rows));

    // Cross-side range: start row then scan forward until the end row.
    let second_del = row(RowKind::Del, Some(4), None, "old debt two");
    let range_rows = vec![old_only_row.clone(), second_del.clone()];
    let range_note = ReviewNote {
        id: "n_range".into(),
        file: "foo.rs".into(),
        location: NoteLocation::Range {
            start: DiffCoord::from_row(&old_only_row).unwrap(),
            end: DiffCoord::from_row(&second_del).unwrap(),
        },
        text: "range note".into(),
        original_source_rows: range_rows.clone(),
        content_hash: LineHash::of_rows(&range_rows),
        ..Default::default()
    };
    assert!(
        note_anchors_in_rows(&range_note, &range_rows),
        "range anchors when the window hash matches"
    );

    // A note whose hash covers only the start row does not anchor over the
    // full window.
    let start_only_hash = ReviewNote {
        content_hash: LineHash::of_rows(slice::from_ref(&old_only_row)),
        ..range_note.clone()
    };
    assert!(!note_anchors_in_rows(&start_only_hash, &range_rows));

    // End coord not present after start -> unanchored.
    let missing_end = ReviewNote {
        location: NoteLocation::Range {
            start: DiffCoord::from_row(&old_only_row).unwrap(),
            end: DiffCoord {
                old_line_num: NonZeroU32::new(999),
                new_line_num: None,
            },
        },
        ..range_note.clone()
    };
    assert!(!note_anchors_in_rows(&missing_end, &range_rows));

    // Hashing a window of row references equals hashing the owned rows.
    assert_eq!(
        LineHash::of_hashable(&rows.iter().collect::<Vec<_>>()),
        LineHash::of_rows(&rows).unwrap(),
        "reference and owned windows hash identically"
    );
}

#[test]
fn test_row_hash_is_complete_and_unambiguous() {
    let run = |kind: RunKind, sgr: Option<u32>, text: &str| OutputRun {
        kind,
        color: TokenColor::Default,
        sgr,
        text: text.to_owned().into(),
    };
    let base = OutputRow {
        kind: RowKind::Mod,
        mov_side: None,
        old_line: Some(12),
        new_line: Some(15),
        runs: vec![
            run(RunKind::Ctx, None, "fn foo("),
            run(RunKind::Add, None, "new"),
        ],
        wholesale: false,
        group: None,
    };
    let h = |rows: &[OutputRow]| LineHash::of_rows(rows).unwrap();
    let single = slice::from_ref(&base).to_vec();
    let h0 = h(&single);

    // Field-for-field completeness: mutating any field changes the hash.
    let mut m = base.clone();
    m.kind = RowKind::Ctx;
    assert_ne!(h(slice::from_ref(&m)), h0, "kind");
    let mut m = base.clone();
    m.mov_side = Some(MovSide::Src);
    assert_ne!(h(slice::from_ref(&m)), h0, "mov_side");
    let mut m = base.clone();
    m.old_line = Some(13);
    assert_ne!(h(slice::from_ref(&m)), h0, "old_line");
    let mut m = base.clone();
    m.new_line = Some(16);
    assert_ne!(h(slice::from_ref(&m)), h0, "new_line");
    let mut m = base.clone();
    m.wholesale = true;
    assert_ne!(h(slice::from_ref(&m)), h0, "wholesale");
    let mut m = base.clone();
    m.group = Some(PeerGroup {
        id: GroupId(9),
        slot: 0,
        slots: 2,
        n: 2,
        m: 2,
    });
    assert_ne!(h(slice::from_ref(&m)), h0, "group");
    let mut m = base.clone();
    m.runs[1].kind = RunKind::Ctx;
    assert_ne!(h(slice::from_ref(&m)), h0, "run kind");
    let mut m = base.clone();
    m.runs[0].sgr = Some(1);
    assert_ne!(h(slice::from_ref(&m)), h0, "run sgr");
    let mut m = base.clone();
    m.runs[1].text = "older".into();
    assert_ne!(h(slice::from_ref(&m)), h0, "run text");

    // Run-boundary ambiguity: distinct run splits of identical concatenated
    // text never collide.
    let split = OutputRow {
        runs: vec![
            run(RunKind::Ctx, None, "fn foo(n"),
            run(RunKind::Add, None, "ew"),
        ],
        ..base.clone()
    };
    assert_ne!(h(slice::from_ref(&split)), h0);

    // Run count participates.
    let merged = OutputRow {
        runs: vec![run(RunKind::Ctx, None, "fn foo(new")],
        ..base.clone()
    };
    assert_ne!(h(slice::from_ref(&merged)), h0);

    // Row count participates.
    let two = vec![base.clone(), base.clone()];
    assert_ne!(h(&two), h0);
}

#[test]
fn test_diff_coord_invariants() {
    // Both sides captured when available (mod/ctx rows carry both).
    let coord = DiffCoord::from_numbers(Some(3), Some(12)).unwrap();
    assert_eq!(coord.old_line_num.map(|n| n.get()), Some(3));
    assert_eq!(coord.new_line_num.map(|n| n.get()), Some(12));

    // Single-side coordinates remain single-side.
    let old_only = DiffCoord::from_numbers(Some(7), None).unwrap();
    assert!(old_only.new_line_num.is_none());
    assert!(old_only.old_line_num.is_some());
    let new_only = DiffCoord::from_numbers(None, Some(15)).unwrap();
    assert!(new_only.old_line_num.is_none());
    assert_eq!(new_only.new_line_num.map(|n| n.get()), Some(15));

    // Zero line numbers are 0-indexed sentinels and get dropped.
    let zeroed = DiffCoord::from_numbers(Some(0), Some(5)).unwrap();
    assert!(zeroed.old_line_num.is_none());
    assert_eq!(zeroed.new_line_num.map(|n| n.get()), Some(5));

    // Not-both-None invariant: by construction returns None...
    assert!(DiffCoord::from_numbers(None, None).is_none());
    // ...and `new` asserts under the DbC precondition.
    let panics = catch_unwind(AssertUnwindSafe(|| DiffCoord::new(None, None))).is_err();
    assert!(
        panics,
        "DiffCoord::new(None, None) must violate the precondition"
    );

    // `from_row` captures both sides of a mod/ctx row.
    let row = OutputRow {
        kind: RowKind::Ctx,
        mov_side: None,
        old_line: Some(4),
        new_line: Some(18),
        runs: vec![OutputRun {
            kind: RunKind::Ctx,
            color: TokenColor::Default,
            sgr: None,
            text: "line".into(),
        }],
        wholesale: false,
        group: None,
    };
    let coord = DiffCoord::from_row(&row).unwrap();
    assert_eq!(coord.old_line_num.map(|n| n.get()), Some(4));
    assert_eq!(coord.new_line_num.map(|n| n.get()), Some(18));
}
