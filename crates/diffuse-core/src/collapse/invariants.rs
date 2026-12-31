//! Contract postcondition invariants and structural integrity assertions for
//! collapsed hunks.

use rustc_hash::{FxHashMap, FxHashSet};

use crate::parse::{Hunk, Row};

/// Contract Invariant 1: Reflow Cluster Confinement.
///
/// Contract Invariant 2: Syntactic Continuation Continuity.
///
/// A standalone or orphaned deletion sequence in the visual row stream must
/// not start with a syntactic continuation operator (e.g. `&&`, `||`, access
/// `.`, `,`, `)`, `}`) if its syntactic parent line in the old file (`d_old -
/// 1`) was also deleted in the diff.
pub fn check_no_orphaned_continuation_dels(h: &Hunk, res: &[Row]) -> Result<(), String> {
    for (i, r) in res.iter().enumerate() {
        let Row::Del {
            line: d,
            group: None,
            ..
        } = r
        else {
            continue;
        };
        // Only inspect the head of a deletion run
        if i > 0 && matches!(res[i - 1], Row::Del { .. }) {
            continue;
        }
        let t = d.text.trim_start();
        let is_continuation = t.starts_with("&&")
            || t.starts_with("||")
            || (t.starts_with('.') && !t.starts_with(".."));
        if is_continuation {
            let prev_old = d.num.saturating_sub(1);
            // Walk backwards in res to see if a context line intervened between
            // prev_old and d.
            let mut ctx_intervened = false;
            for prev in res[..i].iter().rev() {
                if matches!(prev, Row::Ctx { .. }) {
                    ctx_intervened = true;
                    break;
                }
                if let Some(ol) = prev.old_line()
                    && ol <= prev_old
                {
                    // Found a non-context row at or before prev_old in the same
                    // change cluster.
                    break;
                }
            }
            if ctx_intervened {
                let prev_was_del_in_hunk = h
                    .rows
                    .iter()
                    .any(|row| matches!(row, Row::Del { line: d0, .. } if d0.num == prev_old));
                if prev_was_del_in_hunk {
                    return Err(format!(
                        "Orphaned continuation deletion at visual row {i} (old line {}): {:?} (syntactic parent old line {prev_old} was deleted in the hunk but separated across context lines from its continuation)",
                        d.num,
                        d.text.trim()
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Contract Invariant 3: Context-Relative Old-Line Monotonicity.
///
/// Context lines represent immutable checkpoints present in both old and new
/// files. In the visual stream, for every context row C with old line C_old:
/// 1. Every row before C with an old line must satisfy old < C_old.
/// 2. Every row after C with an old line must satisfy old > C_old.
pub fn check_context_old_line_monotonicity(res: &[Row]) -> Result<(), String> {
    let mut max_old: Option<(u32, usize)> = None;
    let mut last_ctx: Option<(u32, usize)> = None;

    for (i, r) in res.iter().enumerate() {
        if let Row::Ctx { line: c, .. } = r {
            let c_old = c.old_pos;
            if let Some((old, prev_idx)) = max_old
                && old >= c_old
            {
                return Err(format!(
                    "Monotonicity violation: row at visual index {prev_idx} has old line {old} >= context line at visual index {i} with old line {c_old} (row: {:?}, context: {:?})",
                    res[prev_idx].text().trim(),
                    c.text.trim()
                ));
            }
        }
        if let Some(old) = r.old_line() {
            if let Some((ctx_old, ctx_idx)) = last_ctx
                && old <= ctx_old
            {
                return Err(format!(
                    "Monotonicity violation: row at visual index {i} has old line {old} <= context line at visual index {ctx_idx} with old line {ctx_old} (row: {:?}, context: {:?})",
                    r.text().trim(),
                    res[ctx_idx].text().trim()
                ));
            }
            if max_old.is_none_or(|(prev_max, _)| old > prev_max) {
                max_old = Some((old, i));
            }
        }
        if let Row::Ctx { line: c, .. } = r
            && last_ctx.is_none_or(|(prev_ctx, _)| c.old_pos > prev_ctx)
        {
            last_ctx = Some((c.old_pos, i));
        }
    }
    Ok(())
}

/// Contract Invariant 4: Addition Block Structural Non-Penetration (Topological
/// Del/Add Invariant).
///
/// In a raw diff cluster where deletions precede additions, an unpaired
/// deletion from that cluster must not be placed after the additions of that
/// cluster (or inside compound addition statements after opening delimiters).
pub fn check_del_add_topological_order(h: &Hunk, res: &[Row]) -> Result<(), String> {
    let has_unpaired_del = res
        .iter()
        .any(|r| matches!(r, Row::Del { group: None, .. }));
    let has_unpaired_add = res
        .iter()
        .any(|r| matches!(r, Row::Add { group: None, .. }));
    if !has_unpaired_del || !has_unpaired_add {
        return Ok(());
    }

    let mut old_pos_idx: FxHashMap<u32, usize> =
        FxHashMap::with_capacity_and_hasher(h.rows.len(), Default::default());
    let mut new_pos_idx: FxHashMap<u32, usize> =
        FxHashMap::with_capacity_and_hasher(h.rows.len(), Default::default());
    for (idx, r) in h.rows.iter().enumerate() {
        if let Some(ol) = r.old_line() {
            old_pos_idx.entry(ol).or_insert(idx);
        }
        if let Some(nl) = r.new_line() {
            new_pos_idx.entry(nl).or_insert(idx);
        }
    }

    let segments = crate::cluster::partition_hunk_segments(h, None, None, None);
    for seg in segments {
        let crate::cluster::HunkSegment::Cluster(cluster) = seg else {
            continue;
        };
        if cluster.old_rows.is_empty() || cluster.new_rows.is_empty() {
            continue;
        }
        let max_raw_del = cluster
            .old_rows
            .iter()
            .filter_map(Row::old_line)
            .filter_map(|num| old_pos_idx.get(&num).copied())
            .max();
        let min_raw_add = cluster
            .new_rows
            .iter()
            .filter_map(Row::new_line)
            .filter_map(|num| new_pos_idx.get(&num).copied())
            .min();

        let (Some(max_raw_del), Some(min_raw_add)) = (max_raw_del, min_raw_add) else {
            continue;
        };

        if max_raw_del < min_raw_add {
            let cluster_dels: FxHashSet<u32> =
                cluster.old_rows.iter().filter_map(Row::old_line).collect();
            let cluster_adds: FxHashSet<u32> =
                cluster.new_rows.iter().filter_map(Row::new_line).collect();

            // Find all Mod or Ctx reference rows in res that belong to this
            // cluster
            let cluster_mods: Vec<(u32, u32)> = res
                .iter()
                .filter_map(|r| match r {
                    Row::Mod {
                        old_line, new_line, ..
                    } if cluster_dels.contains(&old_line.num)
                        && cluster_adds.contains(&new_line.num) =>
                    {
                        Some((old_line.num, new_line.num))
                    }
                    Row::Ctx { line: c, .. }
                        if cluster_dels.contains(&c.old_pos)
                            && cluster_adds.contains(&c.new_pos) =>
                    {
                        Some((c.old_pos, c.new_pos))
                    }
                    _ => None,
                })
                .collect();

            for (vi, r) in res.iter().enumerate() {
                if let Row::Del {
                    line: d,
                    group: None,
                    ..
                } = r
                    && cluster_dels.contains(&d.num)
                {
                    // Find the seed new line for deletion d: the new line of
                    // the latest Mod/Ctx row in the cluster with old_line <=
                    // d.num.
                    let d_seed_new = cluster_mods
                        .iter()
                        .filter(|&&(old_num, _)| old_num <= d.num)
                        .map(|&(_, new_num)| new_num)
                        .max()
                        .unwrap_or(0);

                    for (vj, prev) in res[..vi].iter().enumerate().rev() {
                        if matches!(prev, Row::Ctx { .. }) {
                            break;
                        }
                        if let Some(nl) = prev.new_line()
                            && cluster_adds.contains(&nl)
                            && matches!(prev, Row::Add { group: None, .. })
                            && nl > d_seed_new
                        {
                            return Err(format!(
                                "Topological del/add inversion: unpaired deletion at visual row {vi} (old line {}, seed new {d_seed_new}) appears after pure addition at visual row {vj} (new line {nl}): deletion {:?} after addition {:?}",
                                d.num,
                                d.text.trim(),
                                prev.text().trim()
                            ));
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{fs, path::PathBuf};

    use diffuse_syntax::registry::lang_profile;

    use super::*;
    use crate::{
        collapse::collapse_hunk_rows,
        parse::{AddLine, CtxLine, DelLine},
    };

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

    fn load_scrollbar_grab_drag_dispatch_hunk() -> Option<Hunk> {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let patch_path =
            manifest_dir.join("../../tests/golden/diffuse/scrollbar-grab-drag/fixture/diff.patch");
        let patch = fs::read_to_string(&patch_path).ok()?;
        let files = crate::parse::parse_diff(&patch).unwrap();
        let dispatch = files
            .iter()
            .find(|f| f.path.to_string_lossy().contains("dispatch.rs"))
            .expect("dispatch.rs must exist");
        Some(dispatch.hunks[1].clone())
    }

    #[test]
    fn test_dbc_invariant_2_no_orphaned_continuation_dels() {
        let Some(h) = load_scrollbar_grab_drag_dispatch_hunk() else {
            return;
        };
        let profile = lang_profile("rs");
        let res = collapse_hunk_rows(&h, None, None, profile);

        check_no_orphaned_continuation_dels(&h, &res)
            .expect("No orphaned continuation deletions violated");
    }

    #[test]
    fn test_dbc_invariant_3_context_old_line_monotonicity() {
        let Some(h) = load_scrollbar_grab_drag_dispatch_hunk() else {
            return;
        };
        let profile = lang_profile("rs");
        let res = collapse_hunk_rows(&h, None, None, profile);

        check_context_old_line_monotonicity(&res).expect("Context old line monotonicity violated");
    }

    #[test]
    fn test_dbc_invariant_4_del_add_topological_order() {
        let Some(h) = load_scrollbar_grab_drag_dispatch_hunk() else {
            return;
        };
        let profile = lang_profile("rs");
        let res = collapse_hunk_rows(&h, None, None, profile);

        check_del_add_topological_order(&h, &res).expect("Del/add topological order violated");
    }

    #[test]
    fn test_dbc_macro_invariant_2_no_orphaned_continuation_dels() {
        let Some(h) = load_scrollbar_grab_drag_dispatch_hunk() else {
            return;
        };
        let profile = lang_profile("rs");
        let res = collapse_hunk_rows(&h, None, None, profile);
        crate::invariant!(
            check_no_orphaned_continuation_dels(&h, &res).is_ok(),
            "{}",
            check_no_orphaned_continuation_dels(&h, &res)
                .err()
                .unwrap_or_default()
        );
    }

    #[test]
    fn test_dbc_macro_invariant_3_context_old_line_monotonicity() {
        let Some(h) = load_scrollbar_grab_drag_dispatch_hunk() else {
            return;
        };
        let profile = lang_profile("rs");
        let res = collapse_hunk_rows(&h, None, None, profile);
        crate::invariant!(
            check_context_old_line_monotonicity(&res).is_ok(),
            "{}",
            check_context_old_line_monotonicity(&res)
                .err()
                .unwrap_or_default()
        );
    }

    #[test]
    fn test_dbc_macro_invariant_4_del_add_topological_order() {
        let Some(h) = load_scrollbar_grab_drag_dispatch_hunk() else {
            return;
        };
        let profile = lang_profile("rs");
        let res = collapse_hunk_rows(&h, None, None, profile);
        crate::invariant!(
            check_del_add_topological_order(&h, &res).is_ok(),
            "{}",
            check_del_add_topological_order(&h, &res)
                .err()
                .unwrap_or_default()
        );
    }

    #[test]
    fn test_reflow_filter_preserves_context_old_line_monotonicity() {
        let h = hunk(vec![
            Row::ctx(CtxLine::new(1, 1, "context before")),
            Row::add(AddLine::new(2, "}")),
            Row::del(DelLine::new(2, "files.push(item);")),
            Row::add(AddLine::new(3, "files.push(item);")),
            Row::del(DelLine::new(3, "}")),
            Row::ctx(CtxLine::new(4, 4, "context after")),
        ]);
        let profile = lang_profile("rs");
        let res = collapse_hunk_rows(&h, None, None, profile);
        assert!(check_context_old_line_monotonicity(&res).is_ok());

        // Direct O(n) monotonicity violation checks (before-ctx and after-ctx).
        let bad_before = vec![
            Row::del(DelLine::new(5, "old5")),
            Row::ctx(CtxLine::new(4, 4, "ctx4")),
        ];
        assert!(check_context_old_line_monotonicity(&bad_before).is_err());

        let bad_after = vec![
            Row::ctx(CtxLine::new(4, 4, "ctx4")),
            Row::del(DelLine::new(3, "old3")),
        ];
        assert!(check_context_old_line_monotonicity(&bad_after).is_err());

        // Direct topological del/add check: fast-exit when no unpaired del/add,
        // and error when an unpaired del follows an unpaired add from the same
        // del-before-add raw cluster.
        let raw_h = hunk(vec![
            Row::del(DelLine::new(1, "old1")),
            Row::add(AddLine::new(1, "new1")),
        ]);
        assert!(
            check_del_add_topological_order(&raw_h, &[Row::del(DelLine::new(1, "old1"))]).is_ok()
        );
        let inverted = vec![
            Row::add(AddLine::new(1, "new1")),
            Row::del(DelLine::new(1, "old1")),
        ];
        assert!(check_del_add_topological_order(&raw_h, &inverted).is_err());
    }
}
