//! Unit tests for identical-mod normalization and peer-group recalibration.

use rustc_hash::FxHashSet;

use super::*;
use crate::{
    merge::RunKind,
    parse::{AddLine, CtxLine, DelLine, GroupId, Hunk, PeerGroup, Row, RowKind, Spans},
};

fn row(kind: RowKind, text: &str, new_line: Option<u32>, old_line: Option<u32>) -> Row {
    match kind {
        RowKind::Ctx => Row::ctx(CtxLine::new(
            old_line.expect("Ctx row requires old_line"),
            new_line.expect("Ctx row requires new_line"),
            text,
        )),
        RowKind::Del => Row::del(DelLine::new(
            old_line.expect("Del row requires old_line"),
            text,
        )),
        RowKind::Add => Row::add(AddLine::new(
            new_line.expect("Add row requires new_line"),
            text,
        )),
        RowKind::Mod => Row::mod_with_spans(
            DelLine::new(old_line.expect("Mod row requires old_line"), text),
            AddLine::new(new_line.expect("Mod row requires new_line"), text),
            Spans::default(),
        ),
        _ => panic!("unsupported row kind in normalize test helper: {kind:?}"),
    }
}

fn hunk(rows: Vec<Row>) -> Hunk {
    Hunk {
        old_start: 1,
        old_count: 1,
        new_start: 1,
        new_count: 1,
        section: String::new(),
        rows,
        above_ctx: 0,
        below_ctx: 0,
    }
}

/// Builds a grouped `Del` member carrying one relocated run.
fn moved_src_member(line: u32, text: &str, moved: &str, group: PeerGroup) -> Row {
    Row::Del {
        line: DelLine::new(line, text),
        spans: Spans::default(),
        cached_runs: vec![(RunKind::MovedSrc, moved.to_string())],
        group: Some(group),
    }
}

/// Builds a grouped `Add` member carrying one relocated run.
fn moved_tgt_member(line: u32, text: &str, moved: &str, group: PeerGroup) -> Row {
    Row::Add {
        line: AddLine::new(line, text),
        spans: Spans::default(),
        cached_runs: vec![(RunKind::MovedTgt, moved.to_string())],
        group: Some(group),
    }
}

/// Builds a plain `Del` row carrying no group.
fn plain_del(line: u32, text: &str) -> Row {
    Row::Del {
        line: DelLine::new(line, text),
        spans: Spans::default(),
        cached_runs: vec![(RunKind::Del, text.to_string())],
        group: None,
    }
}

/// Builds a plain `Add` row carrying no group.
fn plain_add(line: u32, text: &str) -> Row {
    Row::Add {
        line: AddLine::new(line, text),
        spans: Spans::default(),
        cached_runs: vec![(RunKind::Add, text.to_string())],
        group: None,
    }
}

/// Builds a grouped `Del` row that relocates nothing.
fn grouped_del(line: u32, text: &str, group: PeerGroup) -> Row {
    Row::Del {
        line: DelLine::new(line, text),
        spans: Spans::default(),
        cached_runs: vec![(RunKind::Del, text.to_string())],
        group: Some(group),
    }
}

/// Builds a grouped `Add` row that relocates nothing.
fn grouped_add(line: u32, text: &str, group: PeerGroup) -> Row {
    Row::Add {
        line: AddLine::new(line, text),
        spans: Spans::default(),
        cached_runs: vec![(RunKind::Add, text.to_string())],
        group: Some(group),
    }
}

#[test]
fn test_normalize_identical_mods_converts_faithful_pair_to_ctx() {
    let h = hunk(vec![]);
    let res = vec![
        row(RowKind::Ctx, "    handle_event(", Some(920), Some(914)),
        row(RowKind::Mod, "    );", Some(923), Some(917)),
        row(RowKind::Ctx, "    assert_eq!(x);", Some(924), Some(921)),
    ];
    let out = pass_normalize_identical_mods(&h, res, &Default::default());
    assert_eq!(
        out[1].kind(),
        RowKind::Ctx,
        "faithful identical Mod must become Ctx"
    );
    assert_eq!(out[1].old_line(), Some(917));
    assert_eq!(out[1].new_line(), Some(923));
}

#[test]
fn test_normalize_identical_mods_keeps_crossed_pair_as_mod() {
    // Miniature of the theme-light-toggle `);` case: a leftover del with a
    // higher old line sits before the identical pair, so no Ctx placement
    // is legal and the pair must stay Mod (never trip the DBC).
    let h = hunk(vec![]);
    let res = vec![
        row(RowKind::Del, "    assert!(", None, Some(918)),
        row(RowKind::Mod, "    );", Some(923), Some(917)),
    ];
    let out = pass_normalize_identical_mods(&h, res, &Default::default());
    assert_eq!(
        out[1].kind(),
        RowKind::Mod,
        "crossed identical pair must stay Mod"
    );
}

#[test]
fn test_normalize_identical_mods_skips_pinned_but_converts_plain() {
    let h = hunk(vec![]);
    let pinned = Row::Mod {
        old_line: DelLine::new(1, "    };"),
        new_line: AddLine::new(2, "    };"),
        spans: Spans {
            del: vec![],
            add: vec![],
        },
        cached_runs: vec![],
        group: None,
    };
    let res = vec![
        pinned,
        row(RowKind::Mod, "    };", Some(4), Some(3)),
        row(RowKind::Del, "    changed;", None, Some(5)),
    ];
    let pinned_lines: FxHashSet<u32> = [2].into_iter().collect();
    let out = pass_normalize_identical_mods(&h, res, &pinned_lines);
    assert_eq!(out[0].kind(), RowKind::Mod, "pinned Mod must be untouched");
    assert_eq!(
        out[1].kind(),
        RowKind::Ctx,
        "plain identical Mod must become Ctx"
    );
    assert_eq!(out[2].kind(), RowKind::Del);
}

#[test]
fn test_normalize_identical_mods_skips_pinned_new_lines() {
    // A pinned Mod whose joined del_text equals the add text must stay
    // Mod: absorbed member lines (e.g. opt-2 `win` + `.iter()`) need the
    // paired row to render, and converting it would drop them from the stream.
    let h = hunk(vec![]);
    let res = vec![row(RowKind::Mod, "    win.iter()", Some(371), Some(371))];
    let pinned: FxHashSet<u32> = [371].into_iter().collect();
    let out = pass_normalize_identical_mods(&h, res, &pinned);
    assert_eq!(out[0].kind(), RowKind::Mod, "pinned Mod must stay Mod");
}

#[test]
fn test_recalibrate_dissolves_group_without_relocated_text() {
    let group = |slot| PeerGroup {
        id: GroupId(4),
        slot,
        slots: 2,
        n: 2,
        m: 2,
    };
    let mut rows = vec![
        Row::Mod {
            old_line: DelLine::new(10, "let a = 1;"),
            new_line: AddLine::new(10, "let a = 2;"),
            spans: Spans::default(),
            cached_runs: vec![
                (RunKind::Ctx, "let a = ".to_string()),
                (RunKind::Del, "1".to_string()),
                (RunKind::Add, "2".to_string()),
            ],
            group: Some(group(0)),
        },
        Row::Add {
            line: AddLine::new(11, "let b = 3;"),
            spans: Spans::default(),
            cached_runs: vec![(RunKind::Add, "let b = 3;".to_string())],
            group: Some(group(1)),
        },
    ];

    recalibrate_peer_groups(&mut rows);

    assert_eq!(
        rows[0].group(),
        None,
        "a rewritten Mod with no relocated text is not a peer group"
    );
    assert_eq!(rows[1].group(), None, "nor are its pure-Add siblings");
    assert_eq!(rows[0].kind(), RowKind::Mod, "the row itself is preserved");
}

#[test]
fn test_recalibrate_keeps_group_witnessed_only_by_whole_row_moves() {
    // A relocated block carries no word-level runs: its evidence is the move
    // rows themselves, so a two-slot 1-to-1 formation must survive.
    let group = |slot| PeerGroup {
        id: GroupId(11),
        slot,
        slots: 2,
        n: 1,
        m: 1,
    };
    let mut rows = vec![
        Row::MovSrc {
            line: DelLine::new(30, "let a = 1;"),
            spans: Spans::default(),
            cached_runs: Vec::new(),
            group: Some(group(0)),
        },
        Row::MovTgt {
            line: AddLine::new(70, "let a = 1;"),
            spans: Spans::default(),
            cached_runs: Vec::new(),
            group: Some(group(1)),
        },
    ];

    recalibrate_peer_groups(&mut rows);

    assert_eq!(
        rows[0].group(),
        Some(PeerGroup {
            id: GroupId(11),
            slot: 0,
            slots: 2,
            n: 1,
            m: 1
        }),
        "whole-row moves need no word-level runs to witness a formation"
    );
    assert_eq!(
        rows[1].group(),
        Some(PeerGroup {
            id: GroupId(11),
            slot: 1,
            slots: 2,
            n: 1,
            m: 1
        })
    );
    assert_eq!(rows[0].kind(), RowKind::Mov, "the move rows stay intact");
    assert_eq!(rows[1].kind(), RowKind::Mov);
}

#[test]
fn test_recalibrate_keeps_ctx_anchor_inside_formation() {
    // A context row is an anchor, not a boundary: it occupies one slot on each
    // side and keeps holding the changes around it together.
    let group = |slot| PeerGroup {
        id: GroupId(13),
        slot,
        slots: 3,
        n: 3,
        m: 3,
    };
    let mut rows = vec![
        moved_src_member(40, "let a = moved;", "moved", group(0)),
        Row::Ctx {
            line: CtxLine::new(41, 80, "    }"),
            group: Some(group(1)),
        },
        moved_tgt_member(90, "let a = moved;", "moved", group(2)),
    ];

    recalibrate_peer_groups(&mut rows);

    let expected = |slot| PeerGroup {
        id: GroupId(13),
        slot,
        slots: 3,
        n: 2,
        m: 2,
    };
    assert_eq!(
        rows[1].group(),
        Some(expected(1)),
        "the context anchor stays a member of the formation"
    );
    assert_eq!(rows[1].kind(), RowKind::Ctx, "it remains context");
    assert_eq!(rows[0].group(), Some(expected(0)));
    assert_eq!(rows[2].group(), Some(expected(2)));
}

#[test]
fn test_recalibrate_dissolves_lone_ctx_anchor() {
    // A formation that is nothing but one context slot carries no relocation.
    let mut rows = vec![Row::Ctx {
        line: CtxLine::new(5, 6, "    }"),
        group: Some(PeerGroup {
            id: GroupId(14),
            slot: 0,
            slots: 1,
            n: 1,
            m: 1,
        }),
    }];

    recalibrate_peer_groups(&mut rows);

    assert_eq!(rows[0].group(), None);
    assert_eq!(rows[0].kind(), RowKind::Ctx);
}

#[test]
fn test_swap_mod_to_ctx_preserves_peer_group() {
    // Converting an identical Mod to context is a kind change within the same
    // slot, so the formation membership travels with it.
    let group = PeerGroup {
        id: GroupId(21),
        slot: 3,
        slots: 4,
        n: 3,
        m: 4,
    };
    let mut row = Row::Mod {
        old_line: DelLine::new(10, "    }"),
        new_line: AddLine::new(20, "    }"),
        spans: Spans::default(),
        cached_runs: Vec::new(),
        group: Some(group),
    };

    let original = swap_mod_to_ctx(&mut row).expect("identical mod converts to context");

    assert_eq!(original.group(), Some(group), "the replaced row is the Mod");
    assert!(matches!(row, Row::Ctx { .. }), "the slot becomes context");
    assert_eq!(row.group(), Some(group), "the anchor keeps its formation");
}

#[test]
fn test_recalibrate_keeps_group_without_mod_anchor() {
    let group = |slot| PeerGroup {
        id: GroupId(7),
        slot,
        slots: 4,
        n: 4,
        m: 5,
    };
    let mut rows = vec![
        moved_src_member(20, "let x = shared;", "shared", group(0)),
        moved_src_member(21, "let y = moved;", "moved", group(1)),
        moved_tgt_member(20, "let a = shared;", "shared", group(2)),
        moved_tgt_member(21, "let b = moved;", "moved", group(3)),
    ];

    recalibrate_peer_groups(&mut rows);

    let expected = PeerGroup {
        id: GroupId(7),
        slot: 0,
        slots: 4,
        n: 2,
        m: 2,
    };
    for (slot, row) in rows.iter().enumerate() {
        assert_eq!(
            row.group(),
            Some(PeerGroup { slot, ..expected }),
            "relocated text needs no Mod anchor; slots and counts are recomputed"
        );
    }
}

#[test]
fn test_recalibrate_split_renumbers_slots_and_recounts() {
    let stale = |slot| PeerGroup {
        id: GroupId(9),
        slot,
        slots: 9,
        n: 4,
        m: 4,
    };
    let mut rows = vec![
        moved_src_member(30, "a shared b", "shared", stale(0)),
        moved_src_member(31, "a other b", "other", stale(1)),
        moved_tgt_member(30, "c shared d", "shared", stale(2)),
        moved_tgt_member(31, "c other d", "other", stale(3)),
        Row::ctx(CtxLine::new(32, 32, "    between();")),
        moved_src_member(33, "e third f", "third", stale(5)),
        moved_src_member(34, "e fourth f", "fourth", stale(6)),
        moved_tgt_member(33, "g third h", "third", stale(8)),
        moved_tgt_member(34, "g fourth h", "fourth", stale(9)),
    ];

    recalibrate_peer_groups(&mut rows);

    for (slot, row) in rows[..4].iter().enumerate() {
        assert_eq!(
            row.group(),
            Some(PeerGroup {
                id: GroupId(9),
                slot,
                slots: 4,
                n: 2,
                m: 2,
            }),
            "first fragment keeps its id but restarts slots and counts"
        );
    }
    assert_eq!(rows[4].group(), None, "the interrupting Ctx stays plain");
    for (slot, row) in rows[5..].iter().enumerate() {
        assert_eq!(
            row.group(),
            Some(PeerGroup {
                id: GroupId(10),
                slot,
                slots: 4,
                n: 2,
                m: 2,
            }),
            "a split fragment is a new formation with its own id and slots"
        );
    }
}

#[test]
fn test_recalibrate_same_slot_pair_dissolves_to_plain_mod() {
    let group = PeerGroup {
        id: GroupId(3),
        slot: 0,
        slots: 1,
        n: 1,
        m: 1,
    };
    let mut rows = vec![Row::Mod {
        old_line: DelLine::new(5, "let a = 1;"),
        new_line: AddLine::new(5, "let a = 2;"),
        spans: Spans::default(),
        cached_runs: vec![
            (RunKind::Ctx, "let a = ".to_string()),
            (RunKind::Del, "1".to_string()),
            (RunKind::Add, "2".to_string()),
        ],
        group: Some(group),
    }];

    recalibrate_peer_groups(&mut rows);

    assert_eq!(rows.len(), 1, "the modification stays one row");
    assert_eq!(rows[0].kind(), RowKind::Mod);
    assert_eq!(rows[0].group(), None, "a same-slot pair is just a Mod");
}

#[test]
fn test_recalibrate_same_slot_moved_pair_dissolves_to_plain_mod() {
    // A single row can carry relocated runs, but one slot is a modification,
    // not a transition between rows.
    let mut rows = vec![Row::Mod {
        old_line: DelLine::new(5, "let a = 1;"),
        new_line: AddLine::new(5, "let b = 2;"),
        spans: Spans::default(),
        cached_runs: vec![
            (RunKind::MovedSrc, "a".to_string()),
            (RunKind::MovedTgt, "b".to_string()),
        ],
        group: Some(PeerGroup {
            id: GroupId(13),
            slot: 0,
            slots: 1,
            n: 1,
            m: 1,
        }),
    }];

    recalibrate_peer_groups(&mut rows);

    assert_eq!(rows.len(), 1, "the row itself is preserved");
    assert_eq!(rows[0].kind(), RowKind::Mod);
    assert_eq!(
        rows[0].group(),
        None,
        "relocated text inside one slot is still just a Mod"
    );
}

#[test]
fn test_recalibrate_two_slot_pair_with_moves_keeps_group() {
    let group = |slot| PeerGroup {
        id: GroupId(6),
        slot,
        slots: 2,
        n: 1,
        m: 1,
    };
    let mut rows = vec![
        moved_src_member(20, "a shared", "shared", group(0)),
        moved_tgt_member(20, "b shared", "shared", group(1)),
    ];

    recalibrate_peer_groups(&mut rows);

    assert_eq!(
        rows[0].group(),
        Some(PeerGroup {
            id: GroupId(6),
            slot: 0,
            slots: 2,
            n: 1,
            m: 1,
        })
    );
    assert_eq!(
        rows[1].group(),
        Some(PeerGroup {
            id: GroupId(6),
            slot: 1,
            slots: 2,
            n: 1,
            m: 1,
        }),
        "a two-slot pair that observes relocated text is a real transition"
    );
}

#[test]
fn test_recalibrate_two_slot_pair_without_moves_dissolves_to_del_then_add() {
    let group = |slot| PeerGroup {
        id: GroupId(8),
        slot,
        slots: 2,
        n: 1,
        m: 1,
    };
    let mut rows = vec![
        grouped_del(5, "let a = 1;", group(0)),
        grouped_add(5, "let a = 2;", group(1)),
    ];

    recalibrate_peer_groups(&mut rows);

    assert_eq!(
        rows.len(),
        2,
        "nothing is shared, so the pair stays two independent rows"
    );
    let kinds: Vec<RowKind> = rows.iter().map(Row::kind).collect();
    assert_eq!(kinds, vec![RowKind::Del, RowKind::Add]);
    assert_eq!(rows[0].old_line(), Some(5));
    assert_eq!(rows[1].new_line(), Some(5));
    assert!(rows.iter().all(|r| r.group().is_none()));
}

#[test]
fn test_recalibrate_dissolved_fragment_merges_into_surrounding_run() {
    let pair = |slot| PeerGroup {
        id: GroupId(12),
        slot,
        slots: 2,
        n: 1,
        m: 1,
    };
    let mut rows = vec![
        Row::ctx(CtxLine::new(3, 3, "before")),
        plain_del(4, "old a"),
        plain_del(5, "old b"),
        grouped_add(6, "new a", pair(0)),
        grouped_del(7, "old c", pair(1)),
        plain_add(8, "new b"),
        plain_add(9, "new c"),
        Row::Mod {
            old_line: DelLine::new(10, "tail"),
            new_line: AddLine::new(10, "tail"),
            spans: Spans::default(),
            cached_runs: vec![(RunKind::Ctx, "tail".to_string())],
            group: None,
        },
    ];

    recalibrate_peer_groups(&mut rows);

    let kinds: Vec<RowKind> = rows.iter().map(Row::kind).collect();
    assert_eq!(
        kinds,
        vec![
            RowKind::Ctx,
            RowKind::Del,
            RowKind::Del,
            RowKind::Del,
            RowKind::Add,
            RowKind::Add,
            RowKind::Add,
            RowKind::Mod,
        ],
        "the dissolved pair is folded into one run with its neighbours"
    );
    let old_lines: Vec<u32> = rows.iter().filter_map(Row::old_line).collect();
    let new_lines: Vec<u32> = rows.iter().filter_map(Row::new_line).collect();
    assert_eq!(old_lines, vec![3, 4, 5, 7, 10], "deletions stay ascending");
    assert_eq!(new_lines, vec![3, 6, 8, 9, 10], "additions stay ascending");
    assert!(rows.iter().all(|r| r.group().is_none()));
}

#[test]
fn test_recalibrate_dissolved_rows_reset_to_context_order() {
    let group = |slot| PeerGroup {
        id: GroupId(11),
        slot,
        slots: 3,
        n: 1,
        m: 2,
    };
    let mut rows = vec![
        grouped_add(6, "second", group(0)),
        grouped_del(5, "first", group(1)),
        grouped_add(7, "third", group(2)),
    ];

    recalibrate_peer_groups(&mut rows);

    let kinds: Vec<RowKind> = rows.iter().map(Row::kind).collect();
    assert_eq!(
        kinds,
        vec![RowKind::Del, RowKind::Add, RowKind::Add],
        "dissolved rows are reset to the surrounding deletion-then-addition order"
    );
    assert!(rows.iter().all(|r| r.group().is_none()));
}
