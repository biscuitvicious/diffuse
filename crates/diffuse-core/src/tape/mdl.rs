//! Two-Part Minimum Description Length (MDL) scoring and interior-anchor
//! coarsening for sub-line alignment tapes.
//!
//! Models a line correspondence `(old, new)` via two competing hypotheses over
//! the non-whitespace character stream:
//!
//! - **H0 (unpaired `Del + Add`)**: encode `old` and `new` independently.
//! - **H1 (paired `Mod` via tape `T`)**: encode shared `Ctx` characters once
//!   (saving `I(Ctx) = 2.0 * ctx_alnum + 0.5 * ctx_punct` bits) while paying
//!   the exact non-redundant combinatorial description length of `k` matched
//!   `Ctx` blocks interleaved with `del_nws` deleted and `add_nws` added
//!   non-whitespace characters: `L_tape(T) = log2(C(ctx_nws - 1, k - 1)) +
//!   log2(C(del_nws + k, k))
//!   + log2(C(add_nws + k, k)) + gamma(k)`.
//!
//! Shared by both sub-line tape construction ([`prune_interior_pairs_mdl`],
//! pruning overfitting interior bridges whose cut cost exceeds their
//! self-information) and line-pair evidence ([`tape_mdl_summary`]).

use crate::{
    lcs::token_is_ws,
    merge::{Run, RunKind},
};

/// Shannon source entropy rate (bits per alphanumeric content character).
pub const CONTENT_ENTROPY_BITS_PER_CHAR: f64 = 2.0;

/// Structural punctuation entropy rate (bits per non-alphanumeric,
/// non-whitespace character).
pub const PUNCT_ENTROPY_BITS_PER_CHAR: f64 = 0.5;

/// Summary of a rendered alignment tape's Two-Part MDL metrics over its
/// non-whitespace character stream.
#[derive(Clone, Copy, Debug, Default)]
pub struct TapeMdlSummary {
    /// Source bits saved by sharing `Ctx` characters.
    pub saved_bits: f64,
    /// Combinatorial cut-point + marginal Elias-gamma model cost in bits.
    pub model_bits: f64,
    /// Net compression `saved_bits - model_bits` (positive when H1 compresses).
    pub net_bits: f64,
    /// Number of maximal non-whitespace edit islands in the tape.
    pub islands: usize,
    /// Number of maximal non-whitespace `Ctx` blocks in the tape.
    pub ctx_blocks: usize,
    /// Non-whitespace character counts in `Ctx`, `Del`, and `Add`.
    pub ctx_nws: usize,
    pub del_nws: usize,
    pub add_nws: usize,
    /// Alphanumeric character counts deleted / added (0 indicates pure
    /// one-sided content containment).
    pub del_alnum: usize,
    pub add_alnum: usize,
}

/// Exact `log2(n choose k)` in bits, computed without overflow in
/// `O(min(k, n - k))`.
#[inline]
#[must_use]
pub fn log2_binom(n: usize, k: usize) -> f64 {
    if k == 0 || k >= n {
        return 0.0;
    }
    let k = k.min(n - k);
    let mut sum = 0.0_f64;
    for i in 1..=k {
        sum += ((n - k + i) as f64 / i as f64).log2();
    }
    sum
}

/// Universal Elias-gamma code length in bits for a positive integer `n >= 1`:
/// `2 * floor(log2(n)) + 1`.
#[inline]
#[must_use]
pub fn elias_gamma_bits(n: usize) -> f64 {
    if n <= 1 {
        return 1.0;
    }
    2.0 * (n.ilog2() as f64) + 1.0
}

/// Exact non-redundant combinatorial model cost (bits) for an alignment tape
/// with `ctx_blocks` maximal `Ctx` blocks (totalling `ctx_nws` non-whitespace
/// characters) interleaved with `del_nws` deleted and `add_nws` added
/// non-whitespace characters:
///
/// - `log2(C(ctx_nws - 1, k - 1))`: partition `ctx_nws` into `k` positive block
///   lengths (encoded once, never double-counted across `old` and `new`).
/// - `log2(C(del_nws + k, k))`: distribute `del_nws` across the `k + 1` slots
///   around the `k` `Ctx` blocks (0 bits when `del_nws == 0`).
/// - `log2(C(add_nws + k, k))`: distribute `add_nws` across the `k + 1` slots
///   around the `k` `Ctx` blocks (0 bits when `add_nws == 0`).
/// - `gamma(k)`: Elias-gamma code for `k >= 1`.
#[inline]
#[must_use]
pub fn tape_model_bits(ctx_nws: usize, del_nws: usize, add_nws: usize, ctx_blocks: usize) -> f64 {
    if ctx_blocks == 0 || ctx_nws == 0 {
        return 0.0;
    }
    log2_binom(ctx_nws.saturating_sub(1), ctx_blocks.saturating_sub(1))
        + log2_binom(del_nws + ctx_blocks, ctx_blocks)
        + log2_binom(add_nws + ctx_blocks, ctx_blocks)
        + elias_gamma_bits(ctx_blocks)
}

/// Compute the Two-Part MDL summary of an actual rendered run sequence.
#[must_use]
pub fn tape_mdl_summary(runs: &[Run<'_>]) -> TapeMdlSummary {
    let mut ctx_nws = 0usize;
    let mut del_nws = 0usize;
    let mut add_nws = 0usize;
    let mut ctx_alnum = 0usize;
    let mut ctx_punct = 0usize;
    let mut del_alnum = 0usize;
    let mut add_alnum = 0usize;
    let mut ctx_blocks = 0usize;
    let mut islands = 0usize;
    let mut state: Option<bool> = None; // Some(true) = in Ctx, Some(false) = in Edit

    for run in runs {
        let (nws, alnum) = count_nws_alnum(run.text);
        if nws == 0 {
            continue;
        }
        if run.kind == RunKind::Ctx {
            ctx_nws += nws;
            ctx_alnum += alnum;
            ctx_punct += nws - alnum;
            if state != Some(true) {
                ctx_blocks += 1;
                state = Some(true);
            }
        } else {
            if state != Some(false) {
                islands += 1;
                state = Some(false);
            }
            if run.kind.is_del_like() {
                del_nws += nws;
                del_alnum += alnum;
            } else if run.kind.is_add_like() {
                add_nws += nws;
                add_alnum += alnum;
            }
        }
    }

    let saved_bits = CONTENT_ENTROPY_BITS_PER_CHAR * (ctx_alnum as f64)
        + PUNCT_ENTROPY_BITS_PER_CHAR * (ctx_punct as f64);
    let model_bits = tape_model_bits(ctx_nws, del_nws, add_nws, ctx_blocks);
    TapeMdlSummary {
        saved_bits,
        model_bits,
        net_bits: saved_bits - model_bits,
        islands,
        ctx_blocks,
        ctx_nws,
        del_nws,
        add_nws,
        del_alnum,
        add_alnum,
    }
}

/// True when `runs` has `>= 2` edit islands that all apply the exact same
/// `(del, add)` substitution (e.g. `line_hash: n.line_hash` ->
/// `content_hash: n.content_hash`). Under Kolmogorov/MDL, a repeated identical
/// substitution is one rule rather than independent edit noise.
#[must_use]
pub fn is_uniform_repeated_substitution(runs: &[Run<'_>]) -> bool {
    let mut first_pair: Option<(String, String)> = None;
    let mut island_count = 0usize;
    let mut cur_del = String::new();
    let mut cur_add = String::new();
    let mut in_edit = false;

    let flush = |cur_del: &mut String,
                 cur_add: &mut String,
                 first_pair: &mut Option<(String, String)>,
                 island_count: &mut usize|
     -> bool {
        let d = cur_del.trim();
        let a = cur_add.trim();
        if d.is_empty() && a.is_empty() {
            cur_del.clear();
            cur_add.clear();
            return true;
        }
        *island_count += 1;
        let ok = match first_pair {
            None => {
                *first_pair = Some((d.to_string(), a.to_string()));
                true
            }
            Some((fd, fa)) => fd == d && fa == a,
        };
        cur_del.clear();
        cur_add.clear();
        ok
    };

    for run in runs {
        if run.kind == RunKind::Ctx {
            if !run.text.trim().is_empty() && in_edit {
                if !flush(
                    &mut cur_del,
                    &mut cur_add,
                    &mut first_pair,
                    &mut island_count,
                ) {
                    return false;
                }
                in_edit = false;
            }
        } else {
            in_edit = true;
            if run.kind.is_del_like() {
                cur_del.push_str(run.text);
            } else if run.kind.is_add_like() {
                cur_add.push_str(run.text);
            }
        }
    }
    if in_edit
        && !flush(
            &mut cur_del,
            &mut cur_add,
            &mut first_pair,
            &mut island_count,
        )
    {
        return false;
    }
    island_count >= 2
}

/// Controls when [`prune_interior_pairs_mdl`] coarsens interior matched
/// bridges on a sub-line alignment tape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CoarsenMode {
    /// Rescue-only: coarsen only heavily fragmented (`>= 3` islands) tapes
    /// that fail Two-Part MDL (`initial_score <= 0.0`). Used by pairing
    /// evidence so display polish never rescues a rejected `Del + Add` pair.
    RescueOnly,
    /// Rescue + display polish: in addition to rescue mode, polish
    /// already-compressing (`initial_score > 0.0`) tapes by dissolving
    /// low-information interior bridges whenever doing so strictly increases
    /// Two-Part MDL compression, provided the bridge is either flanked on both
    /// sides by two-sided substitutions (`Del + Add`), or carries word
    /// characters (`alnum > 0`) between two edits where at least one side is a
    /// two-sided substitution (preserving code delimiters next to one-sided
    /// edits and never fabricating an edit between two pure
    /// deletions/additions).
    RescueAndPolish,
}

/// Level 2: Prune overfitting interior matched blocks from `sorted_pairs`
/// under Two-Part MDL compression (`I(T) - L_tape(T)`).
///
/// - When `initial_score <= 0.0`: rescues heavily fragmented (`>= 3` edit
///   islands) alignments when dissolving a subset of interior bridges recovers
///   a compressing backbone (`best_score > 0.0`).
/// - When `initial_score > 0.0` and `mode == CoarsenMode::RescueAndPolish`:
///   polishes already-compressing alignments by dissolving low-information
///   interior bridges flanked immediately on both sides by two-sided
///   substitutions (`Del + Add`) whenever doing so strictly improves MDL.
///
/// Exact shared boundary `prefix` (`0..prefix`) and `suffix`
/// (`len - suffix..len`) tokens, leading non-whitespace anchors of either
/// side (no prior `Del` or no prior `Add`), pure one-sided content edits
/// (`del_alnum == 0 || add_alnum == 0`), and uniform repeated substitutions
/// are always protected. Returns `true` when at least one interior matched
/// block was pruned.
pub(crate) fn prune_interior_pairs_mdl(
    ot: &[&str],
    nt: &[&str],
    prefix: usize,
    suffix: usize,
    sorted_pairs: &mut Vec<(usize, usize)>,
    mode: CoarsenMode,
) -> bool {
    if sorted_pairs.is_empty() {
        return false;
    }

    let old_suf_start = ot.len().saturating_sub(suffix);
    let new_suf_start = nt.len().saturating_sub(suffix);

    #[derive(Clone, Copy)]
    enum SegKind {
        Ctx {
            pair_start: usize,
            pair_end: usize,
            protected: bool,
        },
        Del,
        Add,
    }
    #[derive(Clone, Copy)]
    struct Seg {
        kind: SegKind,
        alnum: usize,
        punct: usize,
    }

    let mut segs: Vec<Seg> = Vec::with_capacity(sorted_pairs.len() * 2 + 2);
    let mut old_nws = 0usize;
    let mut new_nws = 0usize;
    let mut del_alnum = 0usize;
    let mut add_alnum = 0usize;

    let push_gap = |segs: &mut Vec<Seg>,
                    old_nws: &mut usize,
                    new_nws: &mut usize,
                    del_alnum: &mut usize,
                    add_alnum: &mut usize,
                    o_from: usize,
                    o_to: usize,
                    n_from: usize,
                    n_to: usize| {
        let mut d_nws = 0usize;
        let mut d_al = 0usize;
        for &tok in &ot[o_from..o_to] {
            let (n, a) = count_nws_alnum(tok);
            d_nws += n;
            d_al += a;
        }
        if d_nws > 0 {
            *old_nws += d_nws;
            *del_alnum += d_al;
            segs.push(Seg {
                kind: SegKind::Del,
                alnum: d_al,
                punct: d_nws - d_al,
            });
        }
        let mut a_nws = 0usize;
        let mut a_al = 0usize;
        for &tok in &nt[n_from..n_to] {
            let (n, a) = count_nws_alnum(tok);
            a_nws += n;
            a_al += a;
        }
        if a_nws > 0 {
            *new_nws += a_nws;
            *add_alnum += a_al;
            segs.push(Seg {
                kind: SegKind::Add,
                alnum: a_al,
                punct: a_nws - a_al,
            });
        }
    };

    // Group contiguous matched pairs (separating only at non-whitespace edit
    // gaps) into Ctx segments.
    let mut oi = 0usize;
    let mut ni = 0usize;
    let mut p = 0usize;
    while p < sorted_pairs.len() {
        let (po, pn) = sorted_pairs[p];
        if po > oi || pn > ni {
            push_gap(
                &mut segs,
                &mut old_nws,
                &mut new_nws,
                &mut del_alnum,
                &mut add_alnum,
                oi,
                po,
                ni,
                pn,
            );
        }
        let block_start = p;
        let mut cur_o;
        let mut cur_n;
        let mut c_nws = 0usize;
        let mut c_al = 0usize;
        let mut protected = false;
        loop {
            let (bo, bn) = sorted_pairs[p];
            if bo < prefix || bn < prefix || bo >= old_suf_start || bn >= new_suf_start {
                protected = true;
            }
            let (n, a) = count_nws_alnum(nt[bn]);
            c_nws += n;
            c_al += a;
            cur_o = bo + 1;
            cur_n = bn + 1;
            p += 1;
            if p >= sorted_pairs.len() {
                break;
            }
            let (next_o, next_n) = sorted_pairs[p];
            let gap_has_nws = ot[cur_o..next_o].iter().any(|t| !token_is_ws(t))
                || nt[cur_n..next_n].iter().any(|t| !token_is_ws(t));
            if gap_has_nws {
                break;
            }
        }
        if c_nws > 0 {
            old_nws += c_nws;
            new_nws += c_nws;
            segs.push(Seg {
                kind: SegKind::Ctx {
                    pair_start: block_start,
                    pair_end: p,
                    protected,
                },
                alnum: c_al,
                punct: c_nws - c_al,
            });
        }
        oi = cur_o;
        ni = cur_n;
    }
    if oi < ot.len() || ni < nt.len() {
        push_gap(
            &mut segs,
            &mut old_nws,
            &mut new_nws,
            &mut del_alnum,
            &mut add_alnum,
            oi,
            ot.len(),
            ni,
            nt.len(),
        );
    }

    // Pure one-sided content edits never have confetti bridges to prune.
    if del_alnum == 0 || add_alnum == 0 {
        return false;
    }

    // Check uniform repeated substitution over the edit gaps before pruning.
    let mut edit_islands = 0usize;
    let mut in_edit = false;
    let mut seen_del = false;
    let mut seen_add = false;
    let mut rescue_candidates: Vec<usize> = Vec::new();
    let mut polish_candidates: Vec<usize> = Vec::new();
    let mut total_ctx = 0usize;
    for (idx, seg) in segs.iter().enumerate() {
        match seg.kind {
            SegKind::Ctx { protected, .. } => {
                total_ctx += 1;
                if !protected {
                    // Rescue candidates: interior bridges flanked on the left
                    // by edits on *both* sides (protecting leading anchors)
                    // and on the right by an edit.
                    let has_left_both = seen_del && seen_add;
                    let has_right_edit = idx + 1 < segs.len();
                    if has_left_both && has_right_edit {
                        rescue_candidates.push(idx);
                    }
                    // Polish candidates (for already-compressing tapes):
                    // - Any interior bridge flanked immediately on BOTH sides
                    //   by two-sided substitutions (`Del + Add`).
                    // - Any word-bearing interior bridge (`seg.alnum > 0`)
                    //   between two edits where at least one side is two-sided
                    //   (merges prose/path/expression word bridges while
                    //   protecting code delimiters like `=`, `);` next to
                    //   one-sided edits and never fabricating a synthetic edit
                    //   between two pure deletions/additions).
                    if mode == CoarsenMode::RescueAndPolish {
                        let mut left_del = false;
                        let mut left_add = false;
                        for prev in segs[..idx].iter().rev() {
                            match prev.kind {
                                SegKind::Ctx { .. } => break,
                                SegKind::Del => left_del = true,
                                SegKind::Add => left_add = true,
                            }
                        }
                        let mut right_del = false;
                        let mut right_add = false;
                        for next in &segs[idx + 1..] {
                            match next.kind {
                                SegKind::Ctx { .. } => break,
                                SegKind::Del => right_del = true,
                                SegKind::Add => right_add = true,
                            }
                        }
                        let left_any = left_del || left_add;
                        let right_any = right_del || right_add;
                        let left_both = left_del && left_add;
                        let right_both = right_del && right_add;
                        if (left_both && right_both)
                            || (left_any && right_any && (left_both || right_both) && seg.alnum > 0)
                        {
                            polish_candidates.push(idx);
                        }
                    }
                }
                in_edit = false;
            }
            SegKind::Del => {
                seen_del = true;
                if !in_edit {
                    edit_islands += 1;
                    in_edit = true;
                }
            }
            SegKind::Add => {
                seen_add = true;
                if !in_edit {
                    edit_islands += 1;
                    in_edit = true;
                }
            }
        }
    }

    if edit_islands < 2 || (rescue_candidates.is_empty() && polish_candidates.is_empty()) {
        return false;
    }

    // Protect uniform repeated substitutions (e.g. `line_hash: n.line_hash` ->
    // `content_hash: n.content_hash`) so `s/a/b/g` edits stay fine-grained.
    if is_uniform_repeated_token_gaps(ot, nt, sorted_pairs) {
        return false;
    }

    let eval_keep = |keep: &[bool]| -> f64 {
        let mut ctx_nws = 0usize;
        let mut ctx_blocks = 0usize;
        let mut saved = 0.0_f64;
        let mut in_ctx = false;

        for (idx, seg) in segs.iter().enumerate() {
            if matches!(seg.kind, SegKind::Ctx { .. }) && keep[idx] {
                ctx_nws += seg.alnum + seg.punct;
                saved += CONTENT_ENTROPY_BITS_PER_CHAR * (seg.alnum as f64)
                    + PUNCT_ENTROPY_BITS_PER_CHAR * (seg.punct as f64);
                if !in_ctx {
                    ctx_blocks += 1;
                    in_ctx = true;
                }
            } else {
                in_ctx = false;
            }
        }
        if ctx_blocks == 0 {
            return f64::NEG_INFINITY;
        }
        let del_nws = old_nws.saturating_sub(ctx_nws);
        let add_nws = new_nws.saturating_sub(ctx_nws);
        saved - tape_model_bits(ctx_nws, del_nws, add_nws, ctx_blocks)
    };

    let mut keep = vec![true; segs.len()];
    let initial_score = eval_keep(&keep);
    let candidates = if initial_score <= 0.0 {
        if edit_islands < 3 {
            return false;
        }
        rescue_candidates
    } else if mode == CoarsenMode::RescueAndPolish {
        polish_candidates
    } else {
        return false;
    };
    if candidates.is_empty() {
        return false;
    }
    let mut best_score = initial_score;
    let mut best_keep = keep.clone();

    let k = candidates.len();
    // Never leave zero Ctx segments via interior pruning if all Ctx segments
    // were candidates — only prune down to the best non-empty coarsening.
    if k <= 12 {
        for mask in 0usize..(1usize << k) {
            if mask == (1usize << k) - 1 {
                continue;
            }
            for (bit, &seg_idx) in candidates.iter().enumerate() {
                keep[seg_idx] = (mask >> bit) & 1 != 0;
            }
            if total_ctx == k && mask == 0 {
                continue;
            }
            let score = eval_keep(&keep);
            if score > best_score {
                best_score = score;
                best_keep.copy_from_slice(&keep);
            }
        }
    } else {
        let mut kept_total = total_ctx;
        loop {
            let mut best_drop: Option<(usize, f64)> = None;
            for &seg_idx in &candidates {
                if !keep[seg_idx] || kept_total <= 1 {
                    continue;
                }
                keep[seg_idx] = false;
                let score = eval_keep(&keep);
                keep[seg_idx] = true;
                if score > best_score && best_drop.is_none_or(|(_, s)| score > s) {
                    best_drop = Some((seg_idx, score));
                }
            }
            match best_drop {
                Some((drop_idx, score)) => {
                    keep[drop_idx] = false;
                    kept_total -= 1;
                    best_score = score;
                    best_keep.copy_from_slice(&keep);
                }
                None => break,
            }
        }
    }

    // Only commit a coarsening when H1(T') actually compresses over H0
    // (`best_score > 0.0`). If no coarsening beats H0, leave the tape alone
    // (pair evidence dissolves non-compressing pairings into Del + Add, while
    // forced sub-line diffs of short lines keep their fine-grained matches).
    if best_score <= 0.0 || best_score <= initial_score {
        return false;
    }

    // Collect pair indices belonging to dropped interior Ctx segments, plus any
    // non-boundary pure-whitespace pairs that sit in a gap where at least one
    // interior Ctx segment was dropped (preventing orphaned `" "` anchors in
    // the middle of a coarsened edit span).
    let mut drop_pair = vec![false; sorted_pairs.len()];
    let mut prev_kept_end = 0usize;
    let mut dropped_in_interval = false;
    for (idx, seg) in segs.iter().enumerate() {
        if let SegKind::Ctx {
            pair_start,
            pair_end,
            ..
        } = seg.kind
        {
            if best_keep[idx] {
                if dropped_in_interval {
                    for (pi, &(bo, bn)) in sorted_pairs
                        .iter()
                        .enumerate()
                        .take(pair_start)
                        .skip(prev_kept_end)
                    {
                        let is_boundary = bo < prefix
                            || bn < prefix
                            || bo >= old_suf_start
                            || bn >= new_suf_start;
                        if !is_boundary {
                            drop_pair[pi] = true;
                        }
                    }
                }
                prev_kept_end = pair_end;
                dropped_in_interval = false;
            } else {
                dropped_in_interval = true;
            }
        }
    }
    if dropped_in_interval {
        for (pi, &(bo, bn)) in sorted_pairs.iter().enumerate().skip(prev_kept_end) {
            let is_boundary =
                bo < prefix || bn < prefix || bo >= old_suf_start || bn >= new_suf_start;
            if !is_boundary {
                drop_pair[pi] = true;
            }
        }
    }

    let mut i = 0usize;
    sorted_pairs.retain(|_| {
        let keep_this = !drop_pair[i];
        i += 1;
        keep_this
    });
    true
}

#[inline]
fn count_nws_alnum(s: &str) -> (usize, usize) {
    let mut nws = 0usize;
    let mut alnum = 0usize;
    for ch in s.chars() {
        if !ch.is_whitespace() {
            nws += 1;
            if ch.is_alphanumeric() {
                alnum += 1;
            }
        }
    }
    (nws, alnum)
}

fn is_uniform_repeated_token_gaps(
    ot: &[&str],
    nt: &[&str],
    sorted_pairs: &[(usize, usize)],
) -> bool {
    let mut first: Option<(String, String)> = None;
    let mut count = 0usize;
    let mut oi = 0usize;
    let mut ni = 0usize;

    let mut check_gap = |o_from: usize, o_to: usize, n_from: usize, n_to: usize| -> bool {
        let d: String = ot[o_from..o_to].concat();
        let a: String = nt[n_from..n_to].concat();
        let dt = d.trim();
        let at = a.trim();
        if dt.is_empty() && at.is_empty() {
            return true;
        }
        count += 1;
        match &first {
            None => {
                first = Some((dt.to_string(), at.to_string()));
                true
            }
            Some((fd, fa)) => fd == dt && fa == at,
        }
    };

    for &(po, pn) in sorted_pairs {
        if (po > oi || pn > ni) && !check_gap(oi, po, ni, pn) {
            return false;
        }
        oi = po + 1;
        ni = pn + 1;
    }
    if (oi < ot.len() || ni < nt.len()) && !check_gap(oi, ot.len(), ni, nt.len()) {
        return false;
    }
    count >= 2
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lcs::tokenize_line;

    #[test]
    fn combinatorics_and_gamma_edge_cases() {
        assert_eq!(log2_binom(10, 0), 0.0);
        assert_eq!(log2_binom(10, 10), 0.0);
        assert_eq!(log2_binom(10, 15), 0.0);
        assert!((log2_binom(5, 2) - 10.0_f64.log2()).abs() < 1e-12);
        assert!((log2_binom(5, 3) - log2_binom(5, 2)).abs() < 1e-12);

        assert_eq!(elias_gamma_bits(0), 1.0);
        assert_eq!(elias_gamma_bits(1), 1.0);
        assert_eq!(elias_gamma_bits(2), 3.0);
        assert_eq!(elias_gamma_bits(3), 3.0);
        assert_eq!(elias_gamma_bits(4), 5.0);

        assert_eq!(tape_model_bits(0, 5, 5, 1), 0.0);
        assert_eq!(tape_model_bits(5, 5, 5, 0), 0.0);
        // Pure insertion (del == 0) pays 0 bits for the empty deletion side.
        let pure_ins = tape_model_bits(10, 0, 6, 1);
        assert!((pure_ins - (7.0_f64.log2() + 1.0)).abs() < 1e-12);
    }

    #[test]
    fn summary_and_uniform_repeated_substitution_branches() {
        let empty = tape_mdl_summary(&[]);
        assert_eq!(empty.ctx_blocks, 0);
        assert_eq!(empty.islands, 0);
        assert_eq!(empty.model_bits, 0.0);

        // Whitespace-only runs are ignored; MovedSrc/MovedTgt count as del/add.
        let moved_runs = [
            Run {
                kind: RunKind::Ctx,
                text: "   ",
            },
            Run {
                kind: RunKind::Ctx,
                text: "alpha",
            },
            Run {
                kind: RunKind::MovedSrc,
                text: "old",
            },
            Run {
                kind: RunKind::MovedTgt,
                text: "new",
            },
        ];
        let s = tape_mdl_summary(&moved_runs);
        assert_eq!(
            (s.ctx_blocks, s.islands, s.ctx_nws, s.del_alnum, s.add_alnum),
            (1, 1, 5, 3, 3)
        );
        assert!(!is_uniform_repeated_substitution(&moved_runs));

        // Repeated identical substitution (including whitespace-only edit gap)
        // returns true; a mismatching second island returns false.
        let uniform = [
            Run {
                kind: RunKind::Del,
                text: "line",
            },
            Run {
                kind: RunKind::Add,
                text: "content",
            },
            Run {
                kind: RunKind::Ctx,
                text: "_hash: n.",
            },
            Run {
                kind: RunKind::Del,
                text: " ",
            },
            Run {
                kind: RunKind::Ctx,
                text: " ",
            },
            Run {
                kind: RunKind::Del,
                text: "line",
            },
            Run {
                kind: RunKind::Add,
                text: "content",
            },
            Run {
                kind: RunKind::Ctx,
                text: "_hash,",
            },
        ];
        assert!(is_uniform_repeated_substitution(&uniform));

        let non_uniform = [
            Run {
                kind: RunKind::Del,
                text: "line",
            },
            Run {
                kind: RunKind::Add,
                text: "content",
            },
            Run {
                kind: RunKind::Ctx,
                text: "_hash: n.",
            },
            Run {
                kind: RunKind::Del,
                text: "other",
            },
            Run {
                kind: RunKind::Add,
                text: "content",
            },
            Run {
                kind: RunKind::Ctx,
                text: "_hash,",
            },
        ];
        assert!(!is_uniform_repeated_substitution(&non_uniform));
    }

    #[test]
    fn prune_interior_pairs_covers_early_exits_and_greedy_fallback() {
        // Empty pairs -> false.
        let mut pairs = Vec::new();
        assert!(!prune_interior_pairs_mdl(
            &["a"],
            &["b"],
            0,
            0,
            &mut pairs,
            CoarsenMode::RescueAndPolish,
        ));

        // Pure one-sided content addition (`del_alnum == 0`) -> false.
        let ot: Vec<&str> = tokenize_line("a, b, c, d").collect();
        let nt: Vec<&str> = tokenize_line("x1 a, x2 b, x3 c, x4 d").collect();
        let mut pure_pairs = vec![(0, 2), (1, 3), (3, 6), (4, 7), (6, 10), (7, 11), (9, 14)];
        assert!(!prune_interior_pairs_mdl(
            &ot,
            &nt,
            0,
            0,
            &mut pure_pairs,
            CoarsenMode::RescueAndPolish,
        ));

        // Uniform repeated substitution -> false.
        let ot_u: Vec<&str> = tokenize_line("old_a + old_b + old_c").collect();
        let nt_u: Vec<&str> = tokenize_line("new_a + new_b + new_c").collect();
        let mut u_pairs: Vec<(usize, usize)> = ot_u
            .iter()
            .enumerate()
            .filter_map(|(i, &t)| (t != "old").then_some((i, i)))
            .collect();
        assert!(!prune_interior_pairs_mdl(
            &ot_u,
            &nt_u,
            0,
            0,
            &mut u_pairs,
            CoarsenMode::RescueAndPolish,
        ));

        // Coherent already-compressing 3-island edit (`initial_score > 0`):
        // RescueOnly leaves it untouched, while RescueAndPolish coarsens the
        // low-information punctuation bridges between the 3 substitutions.
        let ot_c: Vec<&str> = tokenize_line(
            "/// Resolve a theme by name (`\"magic\"`, `\"deep_black\"`, `\"legacy\"`).",
        )
        .collect();
        let nt_c: Vec<&str> =
            tokenize_line("/// Resolve a theme by name (`\"default\"`, `\"dark\"`, `\"black\"`).")
                .collect();
        let mut c_pairs: Vec<(usize, usize)> = crate::lcs::raw_lcs_pairs(&ot_c, &nt_c)
            .into_iter()
            .collect();
        c_pairs.sort_unstable_by_key(|&(o, _)| o);
        assert!(!prune_interior_pairs_mdl(
            &ot_c,
            &nt_c,
            10,
            3,
            &mut c_pairs,
            CoarsenMode::RescueOnly,
        ));
        assert!(prune_interior_pairs_mdl(
            &ot_c,
            &nt_c,
            10,
            3,
            &mut c_pairs,
            CoarsenMode::RescueAndPolish,
        ));

        // Non-compressing 2-island edit (`initial_score <= 0` with `< 3`
        // islands) is never rescued in either mode.
        let ot_nc: Vec<&str> = tokenize_line("alpha_one x beta_two").collect();
        let nt_nc: Vec<&str> = tokenize_line("gamma_three x delta_four").collect();
        let mut nc_pairs = vec![(1, 1), (2, 2), (3, 3)];
        assert!(!prune_interior_pairs_mdl(
            &ot_nc,
            &nt_nc,
            0,
            0,
            &mut nc_pairs,
            CoarsenMode::RescueAndPolish,
        ));

        // `k > 12` interior candidates exercises greedy backward elimination
        // and cleans up non-boundary orphaned whitespace pairs between dropped
        // bridges while preserving the compressing prefix.
        let mut old_s = String::from("shared_long_coherent_prefix_anchor(");
        let mut new_s = String::from("shared_long_coherent_prefix_anchor(");
        for i in 0..14 {
            old_s.push_str(&format!("oldval{i:02} , "));
            new_s.push_str(&format!("newarg{i:02} , "));
        }
        old_s.push_str("oldtail");
        new_s.push_str("newtail");
        let ot_g: Vec<&str> = tokenize_line(&old_s).collect();
        let nt_g: Vec<&str> = tokenize_line(&new_s).collect();
        let prefix = ot_g
            .iter()
            .zip(nt_g.iter())
            .take_while(|(a, b)| a == b)
            .count();
        let mut g_pairs: Vec<(usize, usize)> = (0..prefix)
            .map(|i| (i, i))
            .chain(
                ot_g.iter()
                    .enumerate()
                    .skip(prefix)
                    .filter_map(|(i, &t)| (t == "," || t == " ").then_some((i, i))),
            )
            .collect();
        assert!(prune_interior_pairs_mdl(
            &ot_g,
            &nt_g,
            prefix,
            0,
            &mut g_pairs,
            CoarsenMode::RescueOnly,
        ));
        assert_eq!(g_pairs.len(), prefix);
    }

    #[test]
    fn test_alignment_tape_backtick_path_not_fragmented() {
        let old = "5. **Install the extension** — `extension/pi/scripts/install.sh`";
        let new = "5. **Install (dev by default)** — `./scripts/check.sh` already installs";
        let tape = crate::tape::AlignmentTape::from_texts(old, new, None);
        let runs = tape.to_merged_runs();
        let tuples: Vec<(RunKind, &str)> = runs.iter().map(|r| (r.kind, r.text)).collect();

        // Two-Part MDL interior-anchor coarsening prunes the overfitting
        // interior bridges (`** — \``, `scripts/`, `.sh\``) whose combinatorial
        // cut cost exceeds their self-information, leaving only the exact
        // shared prefix:
        assert_eq!(
            tuples,
            vec![
                (RunKind::Ctx, "5. **Install "),
                (
                    RunKind::Del,
                    "the extension** — `extension/pi/scripts/install.sh`"
                ),
                (
                    RunKind::Add,
                    "(dev by default)** — `./scripts/check.sh` already installs"
                ),
            ]
        );
    }

    #[test]
    fn test_mdl_polish_merges_low_info_bridge_between_two_sided_substitutions_only() {
        let rs = diffuse_syntax::registry::lang_profile("rs");

        // 1. Low-information interior bridge ("a") flanked immediately on BOTH
        //    sides by two-sided substitutions (diffcoord-anchoring:545) merges
        //    into one crisp replacement span under Two-Part MDL polish.
        let old_prose = "/// Check whether a note anchors cleanly in a file's content lines. Anchoring semantics:";
        let new_prose =
            "/// Check whether a note anchors against a row slice. Anchoring semantics:";
        let runs =
            crate::tape::AlignmentTape::from_texts(old_prose, new_prose, rs).to_merged_runs();
        let pairs: Vec<(RunKind, &str)> = runs.iter().map(|r| (r.kind, r.text)).collect();
        assert_eq!(
            pairs,
            vec![
                (RunKind::Ctx, "/// Check whether a note anchors "),
                (RunKind::Del, "cleanly in a file's content lines"),
                (RunKind::Add, "against a row slice"),
                (RunKind::Ctx, ". Anchoring semantics:"),
            ],
            "low-info interior bridge between two-sided substitutions must merge"
        );

        // 2. Interior bridge adjacent to a ONE-SIDED edit (pure Del or pure
        //    Add) must NOT be dissolved, so polish never fabricates a synthetic
        //    Del/Add.
        let old_onesided = "long_about = \"Create a new review note anchored to a specific file and line range. \\";
        let new_onesided =
            "long_about = \"Create a new review note anchored to diff coordinates on a file. \\";
        let os_runs =
            crate::tape::AlignmentTape::from_texts(old_onesided, new_onesided, rs).to_merged_runs();
        assert!(
            os_runs
                .iter()
                .any(|r| r.kind == RunKind::Ctx && r.text.contains("file")),
            "bridge flanked by one-sided deletions must stay Ctx (no fabricated `+file`): {os_runs:?}"
        );

        let old_tail = "assert_eq!(f.hunks[0].old_start, 10);";
        let new_tail = "assert_eq!(f.hunks[0].old_start, 5); // expanded leading context (line 11 - 6 = line 5)";
        let tail_runs =
            crate::tape::AlignmentTape::from_texts(old_tail, new_tail, rs).to_merged_runs();
        assert!(
            tail_runs
                .iter()
                .any(|r| r.kind == RunKind::Ctx && r.text == ");"),
            "delimiter-only bridge before a one-sided trailing comment addition must stay Ctx: {tail_runs:?}"
        );

        // 3. Word-bearing interior bridge (`alnum > 0`) flanked by one
        //    two-sided substitution and one one-sided edit merges cleanly
        //    (prose/phrase).
        let old_word = "// Deserialize note without lineHash (new schema)";
        let new_word = "// Deserialize note without contentHash";
        let word_runs =
            crate::tape::AlignmentTape::from_texts(old_word, new_word, rs).to_merged_runs();
        let word_pairs: Vec<(RunKind, &str)> = word_runs.iter().map(|r| (r.kind, r.text)).collect();
        assert_eq!(
            word_pairs,
            vec![
                (RunKind::Ctx, "// Deserialize note without "),
                (RunKind::Del, "lineHash (new schema)"),
                (RunKind::Add, "contentHash"),
            ],
            "word bridge with one two-sided flank and one one-sided flank must merge"
        );

        // 4. Leading non-whitespace anchor after pure-whitespace indent change
        //    is not an interior bridge and stays Ctx.
        let old_lead = "        let tok = theme.render_token(\"muted\", \"|\", rk, None, None);";
        let new_lead = "    let code_ctx = theme.render_token(TokenColor::Code, \"code\", \"ctx\", None, None);";
        let lead_runs =
            crate::tape::AlignmentTape::from_texts(old_lead, new_lead, rs).to_merged_runs();
        assert!(
            lead_runs
                .iter()
                .any(|r| r.kind == RunKind::Ctx && r.text.contains("let ")),
            "leading `let ` anchor after indent-only change must stay Ctx: {lead_runs:?}"
        );
    }
}
