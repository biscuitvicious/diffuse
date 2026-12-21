use diffuse_syntax::color::TokenColor;

use super::*;
use crate::{
    merge::RunKind,
    parse::{GroupId, PeerGroup, RowKind},
};

fn peer_group(id: u32, slot: usize, n: usize, m: usize) -> Option<PeerGroup> {
    Some(PeerGroup {
        id: GroupId(id),
        slot,
        slots: n.max(m),
        n,
        m,
    })
}

fn make_run(kind: RunKind, text: &str) -> OutputRun {
    OutputRun {
        kind,
        color: TokenColor::Default,
        sgr: None,
        text: CompactString::new(text),
    }
}

#[test]
fn test_group_glyph_variants_and_helpers() {
    assert_eq!(GroupGlyph::Top.as_char(), '┌');
    assert_eq!(GroupGlyph::Top.as_str(), "┌");
    assert!(!GroupGlyph::Top.is_bottom());

    assert_eq!(GroupGlyph::Mid.as_char(), '│');
    assert_eq!(GroupGlyph::Mid.as_str(), "│");
    assert!(!GroupGlyph::Mid.is_bottom());

    assert_eq!(GroupGlyph::Bottom.as_char(), '└');
    assert_eq!(GroupGlyph::Bottom.as_str(), "└");
    assert!(GroupGlyph::Bottom.is_bottom());

    // Group slot helper (heavy strokes ┌ / │ / └)
    assert_eq!(GroupGlyph::for_slot(true, false), GroupGlyph::Top);
    assert_eq!(GroupGlyph::for_slot(false, false), GroupGlyph::Mid);
    assert_eq!(GroupGlyph::for_slot(false, true), GroupGlyph::Bottom);
    assert_eq!(GroupGlyph::for_slot(true, true), GroupGlyph::Mid);

    // Slice neighbor lookup
    let make_row = |group: Option<PeerGroup>| OutputRow {
        kind: RowKind::Add,
        mov_side: None,
        old_line: None,
        new_line: Some(1),
        group,
        runs: vec![],
        wholesale: false,
    };
    let rows = vec![
        make_row(None),
        make_row(peer_group(1, 0, 1, 1)), // non-multiline
        make_row(peer_group(2, 0, 1, 3)),
        make_row(peer_group(2, 1, 1, 3)),
        make_row(peer_group(2, 2, 1, 3)),
        make_row(peer_group(3, 0, 2, 1)),
        make_row(peer_group(3, 1, 2, 1)),
    ];
    assert_eq!(GroupGlyph::for_slice_row(&rows, 0), None);
    assert_eq!(GroupGlyph::for_slice_row(&rows, 1), None);
    assert_eq!(GroupGlyph::for_slice_row(&rows, 2), Some(GroupGlyph::Top));
    assert_eq!(GroupGlyph::for_slice_row(&rows, 3), Some(GroupGlyph::Mid));
    assert_eq!(
        GroupGlyph::for_slice_row(&rows, 4),
        Some(GroupGlyph::Bottom)
    );
    assert_eq!(GroupGlyph::for_slice_row(&rows, 5), Some(GroupGlyph::Top));
    assert_eq!(
        GroupGlyph::for_slice_row(&rows, 6),
        Some(GroupGlyph::Bottom)
    );
    assert_eq!(GroupGlyph::for_slice_row(&rows, 99), None);

    // Wrapped segment resolution
    assert_eq!(GroupGlyph::for_wrapped_segment(None, 0, 2), None);
    assert_eq!(
        GroupGlyph::for_wrapped_segment(Some(GroupGlyph::Bottom), 0, 1),
        Some(GroupGlyph::Bottom)
    );
    assert_eq!(
        GroupGlyph::for_wrapped_segment(Some(GroupGlyph::Top), 0, 2),
        Some(GroupGlyph::Top)
    );
    assert_eq!(
        GroupGlyph::for_wrapped_segment(Some(GroupGlyph::Top), 1, 2),
        Some(GroupGlyph::Mid)
    );
    assert_eq!(
        GroupGlyph::for_wrapped_segment(Some(GroupGlyph::Bottom), 0, 3),
        Some(GroupGlyph::Mid)
    );
    assert_eq!(
        GroupGlyph::for_wrapped_segment(Some(GroupGlyph::Bottom), 1, 3),
        Some(GroupGlyph::Mid)
    );
    assert_eq!(
        GroupGlyph::for_wrapped_segment(Some(GroupGlyph::Bottom), 2, 3),
        Some(GroupGlyph::Bottom)
    );
}

#[test]
fn test_plan_hunk_rows_reflows_expanded_mods_and_frames_groups() {
    let mk = |kind: RowKind, group: Option<PeerGroup>| OutputRow {
        kind,
        mov_side: None,
        old_line: matches!(kind, RowKind::Del | RowKind::Mod | RowKind::Ctx).then_some(1),
        new_line: matches!(kind, RowKind::Add | RowKind::Mod | RowKind::Ctx).then_some(1),
        group,
        runs: vec![],
        wholesale: false,
    };

    // 1. Grouped [Del, Mod, Del, Mod, Del] (app/geometry.rs pattern): dels
    //    merge upward, adds merge downward, framed by heavy ┌ / │ / └
    let g = |slot| peer_group(1, slot, 5, 2);
    let grouped = vec![
        mk(RowKind::Del, g(0)),
        mk(RowKind::Mod, g(1)),
        mk(RowKind::Del, g(2)),
        mk(RowKind::Mod, g(3)),
        mk(RowKind::Del, g(4)),
    ];
    let p_grouped = plan_hunk_rows(&grouped, |_, r| r.kind == RowKind::Mod);
    assert_eq!(
        p_grouped,
        vec![
            PlannedRow {
                row_idx: 0,
                mod_side: None,
                group_glyph: Some(GroupGlyph::Top),
            },
            PlannedRow {
                row_idx: 1,
                mod_side: Some(ModSide::Del),
                group_glyph: Some(GroupGlyph::Mid),
            },
            PlannedRow {
                row_idx: 2,
                mod_side: None,
                group_glyph: Some(GroupGlyph::Mid),
            },
            PlannedRow {
                row_idx: 3,
                mod_side: Some(ModSide::Del),
                group_glyph: Some(GroupGlyph::Mid),
            },
            PlannedRow {
                row_idx: 4,
                mod_side: None,
                group_glyph: Some(GroupGlyph::Mid),
            },
            PlannedRow {
                row_idx: 1,
                mod_side: Some(ModSide::Add),
                group_glyph: Some(GroupGlyph::Mid),
            },
            PlannedRow {
                row_idx: 3,
                mod_side: Some(ModSide::Add),
                group_glyph: Some(GroupGlyph::Bottom),
            },
        ]
    );

    // 2. Ungrouped [Del, Mod, Del, Mod, Add]: all dels precede all adds, and
    //    ungrouped rows carry no box drawing (None).
    let ungrouped_del = vec![
        mk(RowKind::Del, None),
        mk(RowKind::Mod, None),
        mk(RowKind::Del, None),
        mk(RowKind::Mod, None),
        mk(RowKind::Add, None),
    ];
    let p_u1 = plan_hunk_rows(&ungrouped_del, |_, r| r.kind == RowKind::Mod);
    assert_eq!(
        p_u1,
        vec![
            PlannedRow {
                row_idx: 0,
                mod_side: None,
                group_glyph: None,
            },
            PlannedRow {
                row_idx: 1,
                mod_side: Some(ModSide::Del),
                group_glyph: None,
            },
            PlannedRow {
                row_idx: 2,
                mod_side: None,
                group_glyph: None,
            },
            PlannedRow {
                row_idx: 3,
                mod_side: Some(ModSide::Del),
                group_glyph: None,
            },
            PlannedRow {
                row_idx: 1,
                mod_side: Some(ModSide::Add),
                group_glyph: None,
            },
            PlannedRow {
                row_idx: 3,
                mod_side: Some(ModSide::Add),
                group_glyph: None,
            },
            PlannedRow {
                row_idx: 4,
                mod_side: None,
                group_glyph: None,
            },
        ]
    );

    // 3. Ungrouped [Mod, Add, Mod]: dels merge up, adds merge down, unframed.
    let ungrouped_add = vec![
        mk(RowKind::Mod, None),
        mk(RowKind::Add, None),
        mk(RowKind::Mod, None),
    ];
    let p_u2 = plan_hunk_rows(&ungrouped_add, |_, r| r.kind == RowKind::Mod);
    assert_eq!(
        p_u2,
        vec![
            PlannedRow {
                row_idx: 0,
                mod_side: Some(ModSide::Del),
                group_glyph: None,
            },
            PlannedRow {
                row_idx: 2,
                mod_side: Some(ModSide::Del),
                group_glyph: None,
            },
            PlannedRow {
                row_idx: 0,
                mod_side: Some(ModSide::Add),
                group_glyph: None,
            },
            PlannedRow {
                row_idx: 1,
                mod_side: None,
                group_glyph: None,
            },
            PlannedRow {
                row_idx: 2,
                mod_side: Some(ModSide::Add),
                group_glyph: None,
            },
        ]
    );

    // 4. Unexpanded Mod acts as a barrier
    let p_partial = plan_hunk_rows(&grouped, |idx, _| idx == 1);
    assert_eq!(p_partial.len(), 6);
    assert_eq!(p_partial[0].row_idx, 0);
    assert_eq!(p_partial[1].row_idx, 1);
    assert_eq!(p_partial[1].mod_side, Some(ModSide::Del));
    assert_eq!(p_partial[2].row_idx, 2);
    assert_eq!(p_partial[3].row_idx, 1);
    assert_eq!(p_partial[3].mod_side, Some(ModSide::Add));
    assert_eq!(p_partial[4].row_idx, 3);
    assert_eq!(p_partial[4].mod_side, None);
    assert_eq!(p_partial[5].row_idx, 4);

    // 5. MovSrc merges upward with Dels and MovTgt merges downward with Adds
    let mk_mov = |side: MovSide, group: Option<PeerGroup>| OutputRow {
        kind: RowKind::Mov,
        mov_side: Some(side),
        old_line: (side == MovSide::Src).then_some(1),
        new_line: (side == MovSide::Tgt).then_some(1),
        group,
        runs: vec![],
        wholesale: false,
    };
    let mov_ungrouped = vec![
        mk_mov(MovSide::Src, None),
        mk(RowKind::Mod, None),
        mk_mov(MovSide::Src, None),
        mk_mov(MovSide::Tgt, None),
        mk(RowKind::Mod, None),
        mk_mov(MovSide::Tgt, None),
    ];
    let p_mov = plan_hunk_rows(&mov_ungrouped, |_, r| r.kind == RowKind::Mod);
    assert_eq!(
        p_mov,
        vec![
            PlannedRow {
                row_idx: 0,
                mod_side: None,
                group_glyph: None,
            },
            PlannedRow {
                row_idx: 1,
                mod_side: Some(ModSide::Del),
                group_glyph: None,
            },
            PlannedRow {
                row_idx: 2,
                mod_side: None,
                group_glyph: None,
            },
            PlannedRow {
                row_idx: 4,
                mod_side: Some(ModSide::Del),
                group_glyph: None,
            },
            PlannedRow {
                row_idx: 1,
                mod_side: Some(ModSide::Add),
                group_glyph: None,
            },
            PlannedRow {
                row_idx: 3,
                mod_side: None,
                group_glyph: None,
            },
            PlannedRow {
                row_idx: 4,
                mod_side: Some(ModSide::Add),
                group_glyph: None,
            },
            PlannedRow {
                row_idx: 5,
                mod_side: None,
                group_glyph: None,
            },
        ]
    );
}

#[test]
fn test_output_hunk_valid_invariants() {
    let hunk = OutputHunk {
        old_start: 1,
        old_count: 3,
        new_start: 1,
        new_count: 3,
        rows: vec![
            OutputRow {
                kind: RowKind::Ctx,
                mov_side: None,
                new_line: Some(1),
                old_line: Some(1),
                runs: vec![make_run(RunKind::Ctx, "fn main() {")],
                wholesale: false,
                group: None,
            },
            OutputRow {
                kind: RowKind::Mod,
                mov_side: None,
                new_line: Some(2),
                old_line: Some(2),
                runs: vec![
                    make_run(RunKind::Ctx, "    let x = "),
                    make_run(RunKind::Del, "1"),
                    make_run(RunKind::Add, "2"),
                    make_run(RunKind::Ctx, ";"),
                ],
                wholesale: false,
                group: None,
            },
            OutputRow {
                kind: RowKind::Ctx,
                mov_side: None,
                new_line: Some(3),
                old_line: Some(3),
                runs: vec![make_run(RunKind::Ctx, "}")],
                wholesale: false,
                group: None,
            },
        ],
    };

    assert!(hunk.validate_invariants().is_ok());
}

#[test]
fn test_output_hunk_monotonicity_violations() {
    // Non-monotonic new_line
    let hunk_bad_new = OutputHunk {
        old_start: 1,
        old_count: 2,
        new_start: 1,
        new_count: 2,
        rows: vec![
            OutputRow {
                kind: RowKind::Add,
                mov_side: None,
                new_line: Some(10),
                old_line: None,
                runs: vec![make_run(RunKind::Add, "line 10")],
                wholesale: false,
                group: None,
            },
            OutputRow {
                kind: RowKind::Add,
                mov_side: None,
                new_line: Some(10), // equal is also non-monotonic
                old_line: None,
                runs: vec![make_run(RunKind::Add, "line 10 duplicate")],
                wholesale: false,
                group: None,
            },
        ],
    };
    assert!(hunk_bad_new.validate_invariants().is_err());
}

#[test]
fn test_output_hunk_row_kind_line_number_violations() {
    // Add with old_line
    let row_add_with_old = OutputRow {
        kind: RowKind::Add,
        mov_side: None,
        new_line: Some(1),
        old_line: Some(1),
        runs: vec![make_run(RunKind::Add, "test")],
        wholesale: false,
        group: None,
    };
    let hunk = OutputHunk {
        rows: vec![row_add_with_old],
        ..Default::default()
    };
    assert!(hunk.validate_invariants().is_err());

    // Del with new_line
    let row_del_with_new = OutputRow {
        kind: RowKind::Del,
        mov_side: None,
        new_line: Some(1),
        old_line: Some(1),
        runs: vec![make_run(RunKind::Del, "test")],
        wholesale: false,
        group: None,
    };
    let hunk = OutputHunk {
        rows: vec![row_del_with_new],
        ..Default::default()
    };
    assert!(hunk.validate_invariants().is_err());

    // Mod missing old_line
    let row_mod_no_old = OutputRow {
        kind: RowKind::Mod,
        mov_side: None,
        new_line: Some(1),
        old_line: None,
        runs: vec![make_run(RunKind::Add, "test")],
        wholesale: false,
        group: None,
    };
    let hunk = OutputHunk {
        rows: vec![row_mod_no_old],
        ..Default::default()
    };
    assert!(hunk.validate_invariants().is_err());

    // MovSrc with new_line
    let row_mov_src_with_new = OutputRow {
        kind: RowKind::Mov,
        mov_side: Some(MovSide::Src),
        new_line: Some(1),
        old_line: Some(1),
        runs: vec![make_run(RunKind::Del, "test")],
        wholesale: false,
        group: None,
    };
    let hunk = OutputHunk {
        rows: vec![row_mov_src_with_new],
        ..Default::default()
    };
    assert!(hunk.validate_invariants().is_err());

    // MovTgt with old_line
    let row_mov_tgt_with_old = OutputRow {
        kind: RowKind::Mov,
        mov_side: Some(MovSide::Tgt),
        new_line: Some(1),
        old_line: Some(1),
        runs: vec![make_run(RunKind::Add, "test")],
        wholesale: false,
        group: None,
    };
    let hunk = OutputHunk {
        rows: vec![row_mov_tgt_with_old],
        ..Default::default()
    };
    assert!(hunk.validate_invariants().is_err());
}

#[test]
fn test_output_hunk_wholesale_mod_violation() {
    let row_wholesale = OutputRow {
        kind: RowKind::Mod,
        mov_side: None,
        new_line: Some(1),
        old_line: Some(1),
        runs: vec![make_run(RunKind::Del, "old"), make_run(RunKind::Add, "new")],
        wholesale: true,
        group: None,
    };
    let hunk = OutputHunk {
        rows: vec![row_wholesale],
        ..Default::default()
    };
    assert!(hunk.validate_invariants().is_err());
}

#[test]
fn test_output_hunk_disk_exact_violations() {
    // Forward text mismatch: Mod row with text that does not equal non-del runs
    // When a Del row contains non-Del runs (e.g. Add run):
    let bad_del = OutputRow {
        kind: RowKind::Del,
        mov_side: None,
        new_line: None,
        old_line: Some(1),
        runs: vec![make_run(RunKind::Del, "old"), make_run(RunKind::Add, "new")],
        wholesale: false,
        group: None,
    };
    let hunk_bad_del = OutputHunk {
        rows: vec![bad_del],
        ..Default::default()
    };
    assert!(hunk_bad_del.validate_invariants().is_err());
    // When a Ctx row contains non-Ctx runs (e.g. Del run):
    let bad_ctx = OutputRow {
        kind: RowKind::Ctx,
        mov_side: None,
        new_line: Some(1),
        old_line: Some(1),
        runs: vec![
            make_run(RunKind::Ctx, "abc"),
            make_run(RunKind::Del, "extra del"),
        ],
        wholesale: false,
        group: None,
    };
    let hunk_bad_ctx = OutputHunk {
        rows: vec![bad_ctx],
        ..Default::default()
    };
    assert!(hunk_bad_ctx.validate_invariants().is_err());
}

#[test]
fn test_output_hunk_reflow_violations() {
    // 1. Peer group atomicity violation: same group interrupted by a row from
    //    another group.
    let hunk_split = OutputHunk {
        rows: vec![
            OutputRow {
                kind: RowKind::Del,
                mov_side: None,
                new_line: None,
                old_line: Some(5),
                runs: vec![make_run(RunKind::Del, "gone")],
                wholesale: false,
                group: peer_group(1, 0, 2, 2),
            },
            OutputRow {
                kind: RowKind::Del,
                mov_side: None,
                new_line: None,
                old_line: Some(6),
                runs: vec![make_run(RunKind::Del, "other")],
                wholesale: false,
                group: peer_group(2, 0, 1, 1),
            },
            OutputRow {
                kind: RowKind::Add,
                mov_side: None,
                new_line: Some(5),
                old_line: None,
                runs: vec![make_run(RunKind::Add, "novel")],
                wholesale: false,
                group: peer_group(1, 2, 2, 2),
            },
        ],
        ..Default::default()
    };
    assert!(hunk_split.validate_invariants().is_err());

    // 2. Peer group new lines non-monotonic.
    let hunk_new_non_monotonic = OutputHunk {
        rows: vec![
            OutputRow {
                kind: RowKind::Mod,
                mov_side: None,
                new_line: Some(10),
                old_line: Some(10),
                runs: vec![
                    make_run(RunKind::Ctx, "use std::{"),
                    make_run(RunKind::MovedSrc, "io, ops"),
                ],
                wholesale: false,
                group: peer_group(1, 0, 1, 3),
            },
            OutputRow {
                kind: RowKind::Add,
                mov_side: None,
                new_line: Some(12),
                old_line: None,
                runs: vec![make_run(RunKind::MovedTgt, "io,")],
                wholesale: false,
                group: peer_group(1, 1, 1, 3),
            },
            OutputRow {
                kind: RowKind::Add,
                mov_side: None,
                new_line: Some(11), // 11 <= 12 non-monotonic!
                old_line: None,
                runs: vec![make_run(RunKind::MovedTgt, "ops")],
                wholesale: false,
                group: peer_group(1, 2, 1, 3),
            },
        ],
        ..Default::default()
    };
    assert!(hunk_new_non_monotonic.validate_invariants().is_err());

    // 3. Peer group slot indices non-monotonic.
    let hunk_slot_non_monotonic = OutputHunk {
        rows: vec![
            OutputRow {
                kind: RowKind::Del,
                mov_side: None,
                new_line: None,
                old_line: Some(10),
                runs: vec![make_run(RunKind::Del, "gone")],
                wholesale: false,
                group: peer_group(1, 1, 2, 1),
            },
            OutputRow {
                kind: RowKind::Del,
                mov_side: None,
                new_line: None,
                old_line: Some(11),
                runs: vec![make_run(RunKind::Del, "also gone")],
                wholesale: false,
                group: peer_group(1, 0, 2, 1),
            },
        ],
        ..Default::default()
    };
    assert!(hunk_slot_non_monotonic.validate_invariants().is_err());

    // 4. Peer group character conservation mismatch.
    let hunk_char_mismatch = OutputHunk {
        rows: vec![
            OutputRow {
                kind: RowKind::Mod,
                mov_side: None,
                new_line: Some(10),
                old_line: Some(10),
                runs: vec![
                    make_run(RunKind::Ctx, "items = ["),
                    make_run(RunKind::MovedSrc, "alpha, beta"),
                ],
                wholesale: false,
                group: peer_group(1, 0, 1, 2),
            },
            OutputRow {
                kind: RowKind::Add,
                mov_side: None,
                new_line: Some(11),
                old_line: None,
                runs: vec![make_run(RunKind::MovedTgt, "alpha, gamma")], // gamma != beta
                wholesale: false,
                group: peer_group(1, 1, 1, 2),
            },
        ],
        ..Default::default()
    };
    assert!(hunk_char_mismatch.validate_invariants().is_err());

    // 5. Peer group declared slots count disagrees with member count.
    let hunk_slots_mismatch = OutputHunk {
        rows: vec![
            OutputRow {
                kind: RowKind::Mod,
                mov_side: None,
                new_line: Some(10),
                old_line: Some(10),
                runs: vec![
                    make_run(RunKind::Ctx, "items = ["),
                    make_run(RunKind::MovedSrc, "alpha"),
                ],
                wholesale: false,
                group: Some(PeerGroup {
                    id: GroupId(1),
                    slot: 0,
                    slots: 3,
                    n: 1,
                    m: 2,
                }),
            },
            OutputRow {
                kind: RowKind::Add,
                mov_side: None,
                new_line: Some(11),
                old_line: None,
                runs: vec![make_run(RunKind::MovedTgt, "alpha")],
                wholesale: false,
                group: Some(PeerGroup {
                    id: GroupId(1),
                    slot: 1,
                    slots: 3,
                    n: 1,
                    m: 2,
                }),
            },
        ],
        ..Default::default()
    };
    let err = hunk_slots_mismatch.validate_invariants().unwrap_err();
    assert!(
        err.contains("slots count mismatch"),
        "expected slots count mismatch error, got: {err}"
    );
}

#[test]
fn test_output_file_counts_and_fence_invariants() {
    let mut file = OutputFile {
        path: std::path::PathBuf::from("src/main.rs"),
        counts: FileCounts {
            adds: 1,
            dels: 0,
            mods: 0,
            movs: 0,
            ..Default::default()
        },
        hunks: vec![OutputHunk {
            rows: vec![OutputRow {
                kind: RowKind::Add,
                mov_side: None,
                new_line: Some(1),
                old_line: None,
                runs: vec![make_run(RunKind::Add, "line 1")],
                wholesale: false,
                group: None,
            }],
            ..Default::default()
        }],
        ..Default::default()
    };

    assert!(file.validate_invariants().is_ok());

    // Mismatched counts
    file.counts.adds = 2; // expected 1
    assert!(file.validate_invariants().is_err());
    file.counts.adds = 1;

    // Hunk count exceeds file count
    file.hunks[0].rows.push(OutputRow {
        kind: RowKind::Add,
        mov_side: None,
        new_line: Some(2),
        old_line: None,
        runs: vec![make_run(RunKind::Add, "line 2")],
        wholesale: false,
        group: None,
    });
    assert!(file.validate_invariants().is_err());
    file.hunks[0].rows.pop();

    // Overlapping fences
    file.new_line_count = 100;
    file.fences = vec![
        OutputFence {
            start: 10,
            end: 20,
            lang: "rs".to_string(),
        },
        OutputFence {
            start: 15, // overlaps with 10..=20
            end: 30,
            lang: "rs".to_string(),
        },
    ];
    assert!(file.validate_invariants().is_err());
}

#[test]
fn test_output_file_untracked_reverse_involution() {
    let file = OutputFile {
        path: std::path::PathBuf::from("src/untracked.rs"),
        status: FileStatus::Untracked,
        new_bytes: Some(42),
        old_bytes: None,
        new_line_count: 2,
        old_line_count: 0,
        counts: FileCounts {
            adds: 2,
            dels: 0,
            mods: 0,
            movs: 0,
            ..Default::default()
        },
        hunks: vec![OutputHunk {
            old_start: 0,
            old_count: 0,
            new_start: 1,
            new_count: 2,
            rows: vec![
                OutputRow {
                    kind: RowKind::Add,
                    mov_side: None,
                    new_line: Some(1),
                    old_line: None,
                    runs: vec![make_run(RunKind::Add, "line 1")],
                    wholesale: false,
                    group: None,
                },
                OutputRow {
                    kind: RowKind::Add,
                    mov_side: None,
                    new_line: Some(2),
                    old_line: None,
                    runs: vec![make_run(RunKind::Add, "line 2")],
                    wholesale: false,
                    group: None,
                },
            ],
        }],
        new_content: vec!["line 1".to_string(), "line 2".to_string()],
        ..Default::default()
    };

    assert_eq!(file.byte_size(), Some(42));
    assert_eq!(file.display_size(), "+42B");

    let rev = file.clone().reverse();
    assert_eq!(rev.status, "untracked");
    assert_eq!(rev.byte_size(), Some(42));
    assert_eq!(rev.display_size(), "+42B");
    assert_eq!(rev.counts.adds, 0);
    assert_eq!(rev.counts.dels, 2);

    let rev_rev = rev.reverse();
    assert_eq!(rev_rev, file);
}

#[test]
fn test_output_file_moved_character_conservation() {
    let mut file = OutputFile {
        path: std::path::PathBuf::from("src/test.rs"),
        status: FileStatus::Modified,
        new_line_count: 2,
        old_line_count: 2,
        counts: FileCounts {
            mods: 2,
            ..Default::default()
        },
        hunks: vec![OutputHunk {
            old_start: 1,
            old_count: 2,
            new_start: 1,
            new_count: 2,
            rows: vec![
                OutputRow {
                    kind: RowKind::Mod,
                    mov_side: None,
                    new_line: Some(1),
                    old_line: Some(1),
                    runs: vec![
                        make_run(RunKind::Ctx, "foo("),
                        make_run(RunKind::MovedSrc, "bar"),
                        make_run(RunKind::Ctx, ")"),
                    ],
                    wholesale: false,
                    group: None,
                },
                OutputRow {
                    kind: RowKind::Mod,
                    mov_side: None,
                    new_line: Some(2),
                    old_line: Some(2),
                    runs: vec![
                        make_run(RunKind::Ctx, "baz("),
                        make_run(RunKind::MovedTgt, "bar"),
                        make_run(RunKind::Ctx, ")"),
                    ],
                    wholesale: false,
                    group: None,
                },
            ],
        }],
        ..Default::default()
    };

    assert!(file.validate_invariants().is_ok());

    // Introduce mismatch: MovedTgt has "qux" instead of "bar"
    file.hunks[0].rows[1].runs[1] = make_run(RunKind::MovedTgt, "qux");
    let err = file.validate_invariants().unwrap_err();
    assert!(err.contains("moved character conservation mismatch"));
}

#[test]
fn test_output_row_display_formatting_and_row_parity() {
    let grp = peer_group(1, 0, 1, 2);

    // Mod with syntax-split runs that must merge by RunKind with no styling
    let mod_row = OutputRow {
        kind: RowKind::Mod,
        mov_side: None,
        old_line: Some(999),
        new_line: Some(1000),
        runs: vec![
            OutputRun {
                kind: RunKind::Ctx,
                color: TokenColor::Default,
                sgr: None,
                text: "    ".into(),
            },
            OutputRun {
                kind: RunKind::Ctx,
                color: TokenColor::Keyword,
                sgr: None,
                text: "if ".into(),
            },
            make_run(RunKind::Del, "a"),
            OutputRun {
                kind: RunKind::Add,
                color: TokenColor::Function,
                sgr: Some(1),
                text: "b".into(),
            },
            OutputRun {
                kind: RunKind::Ctx,
                color: TokenColor::Operator,
                sgr: None,
                text: " {".into(),
            },
        ],
        wholesale: false,
        group: grp,
    };
    assert_eq!(mod_row.to_string(), " 999 1000 ╭~│    if [-a][+b] {");
    assert_eq!(mod_row.reconstruct().to_string(), mod_row.to_string());

    let grouped_cont = OutputRow {
        kind: RowKind::Add,
        mov_side: None,
        old_line: None,
        new_line: Some(1001),
        runs: vec![make_run(RunKind::Add, "    c();")],
        wholesale: false,
        group: peer_group(1, 1, 1, 2),
    };
    assert_eq!(grouped_cont.to_string(), "     1001 ╰+│    c();");
    assert_eq!(
        grouped_cont.reconstruct().to_string(),
        grouped_cont.to_string()
    );

    // Plain Del, Add, MovSrc, MovTgt unwrap single matching kind (even across
    // multiple syntax-colored runs)
    let del_row = OutputRow {
        kind: RowKind::Del,
        mov_side: None,
        old_line: Some(10),
        new_line: None,
        runs: vec![make_run(RunKind::Del, "let "), make_run(RunKind::Del, "x;")],
        wholesale: false,
        group: None,
    };
    assert_eq!(del_row.to_string(), "  10       -│let x;");
    assert_eq!(del_row.reconstruct().to_string(), del_row.to_string());

    let add_row = OutputRow {
        kind: RowKind::Add,
        mov_side: None,
        old_line: None,
        new_line: Some(11),
        runs: vec![
            OutputRun {
                kind: RunKind::Add,
                color: TokenColor::Keyword,
                sgr: None,
                text: "let ".into(),
            },
            make_run(RunKind::Add, "y;"),
        ],
        wholesale: false,
        group: None,
    };
    assert_eq!(add_row.to_string(), "       11  +│let y;");
    assert_eq!(add_row.reconstruct().to_string(), add_row.to_string());

    let mov_src = OutputRow {
        kind: RowKind::Mov,
        mov_side: Some(MovSide::Src),
        old_line: Some(46),
        new_line: None,
        runs: vec![make_run(RunKind::Del, "foo();")],
        wholesale: false,
        group: None,
    };
    assert_eq!(mov_src.to_string(), "  46       <│foo();");
    assert_eq!(mov_src.reconstruct().to_string(), mov_src.to_string());

    let mov_tgt = OutputRow {
        kind: RowKind::Mov,
        mov_side: Some(MovSide::Tgt),
        old_line: None,
        new_line: Some(52),
        runs: vec![make_run(RunKind::Add, "foo();")],
        wholesale: false,
        group: None,
    };
    assert_eq!(mov_tgt.to_string(), "       52  >│foo();");
    assert_eq!(mov_tgt.reconstruct().to_string(), mov_tgt.to_string());

    // Indent-only Ctx row retains bracketed leading indent edit
    let indent_ctx = OutputRow {
        kind: RowKind::Ctx,
        mov_side: None,
        old_line: Some(5),
        new_line: Some(6),
        runs: vec![
            make_run(RunKind::Add, "    "),
            make_run(RunKind::Ctx, "body();"),
        ],
        wholesale: false,
        group: None,
    };
    assert_eq!(indent_ctx.to_string(), "   5    6   │[+    ]body();");

    // File and Sep rows use F / S in the group slot
    let file_row = OutputRow {
        kind: RowKind::File,
        mov_side: None,
        old_line: None,
        new_line: None,
        runs: vec![make_run(RunKind::Ctx, "src/lib.rs")],
        wholesale: false,
        group: None,
    };
    assert_eq!(file_row.to_string(), "          F │src/lib.rs");

    let sep_row = OutputRow {
        kind: RowKind::Sep,
        mov_side: None,
        old_line: None,
        new_line: None,
        runs: vec![make_run(RunKind::Ctx, "@@ -1,2 +1,3 @@")],
        wholesale: false,
        group: None,
    };
    assert_eq!(sep_row.to_string(), "          S │@@ -1,2 +1,3 @@");

    // Control characters and backslashes are escaped identically to `Row`.
    let tab_row = OutputRow {
        kind: RowKind::Add,
        mov_side: None,
        old_line: None,
        new_line: Some(3),
        runs: vec![make_run(RunKind::Add, "\t\\x\n")],
        wholesale: false,
        group: None,
    };
    assert_eq!(tab_row.to_string(), "        3  +│\\t\\\\x\\n");
    assert_eq!(tab_row.reconstruct().to_string(), tab_row.to_string());
}

#[test]
fn test_pipeline_output_project_left_drops_added_and_zeroes_adds() {
    // Build a minimal two-file output: one added, one modified.
    let added_file = OutputFile {
        path: std::path::PathBuf::from("added.rs"),
        status: FileStatus::Added,
        counts: FileCounts {
            adds: 2,
            ..Default::default()
        },
        hunks: vec![OutputHunk {
            old_start: 0,
            old_count: 0,
            new_start: 1,
            new_count: 2,
            rows: vec![
                OutputRow {
                    kind: RowKind::Add,
                    mov_side: None,
                    new_line: Some(1),
                    old_line: None,
                    runs: vec![make_run(RunKind::Add, "a")],
                    wholesale: false,
                    group: None,
                },
                OutputRow {
                    kind: RowKind::Add,
                    mov_side: None,
                    new_line: Some(2),
                    old_line: None,
                    runs: vec![make_run(RunKind::Add, "b")],
                    wholesale: false,
                    group: None,
                },
            ],
        }],
        ..Default::default()
    };
    let modified_file = OutputFile {
        path: std::path::PathBuf::from("mod.rs"),
        status: FileStatus::Modified,
        counts: FileCounts {
            adds: 1,
            dels: 1,
            mods: 0,
            ..Default::default()
        },
        hunks: vec![OutputHunk {
            old_start: 1,
            old_count: 2,
            new_start: 1,
            new_count: 2,
            rows: vec![
                OutputRow {
                    kind: RowKind::Del,
                    mov_side: None,
                    new_line: None,
                    old_line: Some(1),
                    runs: vec![make_run(RunKind::Del, "old")],
                    wholesale: false,
                    group: None,
                },
                OutputRow {
                    kind: RowKind::Add,
                    mov_side: None,
                    new_line: Some(1),
                    old_line: None,
                    runs: vec![make_run(RunKind::Add, "new")],
                    wholesale: false,
                    group: None,
                },
            ],
        }],
        ..Default::default()
    };
    let out = PipelineOutput {
        files: vec![added_file, modified_file],
        branch: String::new(),
        untracked_skipped: Vec::new(),
    };

    let left = out.project_left(4);
    // added file dropped
    assert_eq!(left.files.len(), 1);
    assert_eq!(left.files[0].path, std::path::PathBuf::from("mod.rs"));
    // adds count is 0
    assert_eq!(left.files[0].counts.adds, 0);
    // del row survives
    assert!(
        left.files[0].hunks[0]
            .rows
            .iter()
            .any(|r| r.kind == RowKind::Del)
    );
    // no add rows
    assert!(
        !left.files[0].hunks[0]
            .rows
            .iter()
            .any(|r| r.kind == RowKind::Add)
    );
}

#[test]
fn test_pipeline_output_project_right_drops_deleted_and_zeroes_dels() {
    let deleted_file = OutputFile {
        path: std::path::PathBuf::from("deleted.rs"),
        status: FileStatus::Deleted,
        counts: FileCounts {
            dels: 2,
            ..Default::default()
        },
        hunks: vec![OutputHunk {
            old_start: 1,
            old_count: 2,
            new_start: 0,
            new_count: 0,
            rows: vec![OutputRow {
                kind: RowKind::Del,
                mov_side: None,
                new_line: None,
                old_line: Some(1),
                runs: vec![make_run(RunKind::Del, "a")],
                wholesale: false,
                group: None,
            }],
        }],
        ..Default::default()
    };
    let modified_file = OutputFile {
        path: std::path::PathBuf::from("mod.rs"),
        status: FileStatus::Modified,
        counts: FileCounts {
            adds: 1,
            dels: 1,
            ..Default::default()
        },
        hunks: vec![OutputHunk {
            old_start: 1,
            old_count: 2,
            new_start: 1,
            new_count: 2,
            rows: vec![
                OutputRow {
                    kind: RowKind::Del,
                    mov_side: None,
                    new_line: None,
                    old_line: Some(1),
                    runs: vec![make_run(RunKind::Del, "old")],
                    wholesale: false,
                    group: None,
                },
                OutputRow {
                    kind: RowKind::Add,
                    mov_side: None,
                    new_line: Some(1),
                    old_line: None,
                    runs: vec![make_run(RunKind::Add, "new")],
                    wholesale: false,
                    group: None,
                },
            ],
        }],
        ..Default::default()
    };
    let out = PipelineOutput {
        files: vec![deleted_file, modified_file],
        branch: String::new(),
        untracked_skipped: Vec::new(),
    };

    let right = out.project_right(4);
    assert_eq!(right.files.len(), 1);
    assert_eq!(right.files[0].counts.dels, 0);
    assert!(
        right.files[0].hunks[0]
            .rows
            .iter()
            .any(|r| r.kind == RowKind::Add)
    );
    assert!(
        !right.files[0].hunks[0]
            .rows
            .iter()
            .any(|r| r.kind == RowKind::Del)
    );
}

#[test]
fn test_project_mod_row_keeps_mod_and_projects_runs() {
    let row = OutputRow {
        kind: RowKind::Mod,
        mov_side: None,
        new_line: Some(2),
        old_line: Some(2),
        runs: vec![
            make_run(RunKind::Ctx, "x = "),
            make_run(RunKind::Del, "1"),
            make_run(RunKind::Add, "2"),
        ],
        wholesale: false,
        group: None,
    };
    let hunk = OutputHunk {
        old_start: 2,
        old_count: 1,
        new_start: 2,
        new_count: 1,
        rows: vec![row],
    };
    let file = OutputFile {
        path: std::path::PathBuf::from("m.rs"),
        status: FileStatus::Modified,
        counts: FileCounts {
            mods: 1,
            ..Default::default()
        },
        hunks: vec![hunk],
        ..Default::default()
    };
    let out = PipelineOutput {
        files: vec![file],
        branch: String::new(),
        untracked_skipped: Vec::new(),
    };
    let left = out.project_left(4);
    assert_eq!(left.files[0].hunks[0].rows[0].kind, RowKind::Mod);
    assert_eq!(left.files[0].hunks[0].rows[0].old_line, Some(2));
    assert_eq!(left.files[0].hunks[0].rows[0].new_line, Some(2));
    // add run removed
    assert!(
        !left.files[0].hunks[0].rows[0]
            .runs
            .iter()
            .any(|r| r.kind.is_add_like())
    );
    let right = out.project_right(4);
    assert_eq!(right.files[0].hunks[0].rows[0].kind, RowKind::Mod);
    assert_eq!(right.files[0].hunks[0].rows[0].old_line, Some(2));
    assert_eq!(right.files[0].hunks[0].rows[0].new_line, Some(2));
    assert!(
        !right.files[0].hunks[0].rows[0]
            .runs
            .iter()
            .any(|r| r.kind.is_del_like())
    );
}

#[test]
fn test_project_slim_omits_ancillary_and_slices_expanded_context() {
    let mut rows = Vec::new();
    for line in 1..=30u32 {
        let row = match line {
            5 => OutputRow {
                kind: RowKind::Del,
                mov_side: None,
                new_line: None,
                old_line: Some(line),
                runs: vec![make_run(RunKind::Del, "removed")],
                wholesale: false,
                group: None,
            },
            25 => OutputRow {
                kind: RowKind::Add,
                mov_side: None,
                new_line: Some(line),
                old_line: None,
                runs: vec![make_run(RunKind::Add, "added")],
                wholesale: false,
                group: None,
            },
            _ => OutputRow {
                kind: RowKind::Ctx,
                mov_side: None,
                new_line: Some(line),
                old_line: Some(line),
                runs: vec![make_run(RunKind::Ctx, "ctx")],
                wholesale: false,
                group: None,
            },
        };
        rows.push(row);
    }
    let hunk = OutputHunk {
        old_start: 1,
        old_count: 30,
        new_start: 1,
        new_count: 30,
        rows,
    };
    let file = OutputFile {
        path: std::path::PathBuf::from("big.rs"),
        status: FileStatus::Modified,
        counts: FileCounts {
            adds: 1,
            dels: 1,
            ..Default::default()
        },
        old_content: vec!["old".into()],
        new_content: vec!["new".into()],
        content_runs: vec![vec![make_run(RunKind::Ctx, "old")]],
        raw_hunks: vec![hunk.clone()],
        hunks: vec![hunk],
        ..Default::default()
    };
    let out = PipelineOutput {
        files: vec![file],
        branch: String::new(),
        untracked_skipped: Vec::new(),
    };

    let left_full = out.project_left(2);
    let left_slim = out.project_left_slim(2);
    assert_eq!(left_slim.files[0].hunks, left_full.files[0].hunks);
    assert_eq!(left_slim.files[0].counts, left_full.files[0].counts);
    assert_eq!(left_slim.files[0].hunks.len(), 1);
    assert_eq!(left_slim.files[0].hunks[0].rows.len(), 5);
    assert!(left_slim.files[0].old_content.is_empty());
    assert!(left_slim.files[0].new_content.is_empty());
    assert!(left_slim.files[0].content_runs.is_empty());
    assert!(left_slim.files[0].raw_hunks.is_empty());

    let right_full = out.project_right(2);
    let right_slim = out.project_right_slim(2);
    assert_eq!(right_slim.files[0].hunks, right_full.files[0].hunks);
    assert_eq!(right_slim.files[0].counts, right_full.files[0].counts);
    assert_eq!(right_slim.files[0].hunks.len(), 1);
    assert_eq!(right_slim.files[0].hunks[0].rows.len(), 5);
    assert!(right_slim.files[0].old_content.is_empty());
    assert!(right_slim.files[0].new_content.is_empty());
    assert!(right_slim.files[0].content_runs.is_empty());
    assert!(right_slim.files[0].raw_hunks.is_empty());
}

#[test]
fn test_output_file_explicit_load_state() {
    let mut loaded = OutputFile {
        path: std::path::PathBuf::from("empty.rs"),
        status: FileStatus::Modified,
        counts: FileCounts {
            adds: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    // Empty hunks alone must not masquerade as unloaded.
    assert_eq!(loaded.load_state, FileLoadState::Loaded);
    assert!(loaded.is_loaded());

    loaded.release_rendered_memory();
    assert_eq!(loaded.load_state, FileLoadState::Unloaded);
    assert!(!loaded.is_loaded());
}
