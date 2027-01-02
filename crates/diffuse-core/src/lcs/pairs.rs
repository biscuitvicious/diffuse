//! Recursive Patience LCS, token anchoring, and identifier-sequence matching.

use diffuse_syntax::profile::LangProfile;
use rustc_hash::FxHashMap;

use crate::token::ContainerKind;

use super::{
    bit_parallel,
    raw::{PrecomputedLcsContext, raw_lcs_pairs_into_with_ctx, raw_lcs_pairs_with_context},
    tokenizer::{are_contiguous_subwords, is_subword_token, unique_token_anchors},
};

/// LCS backtrace: map of old-token index → matched new-token index.
/// Combines recursive Patience unique token anchoring with run-continuation
/// LCS.
pub fn lcs_pairs(a: &[&str], b: &[&str]) -> FxHashMap<usize, usize> {
    lcs_pairs_recursive(a, b, &[], &[], None, None, None)
}

/// LCS backtrace with optional syntax profile for operator anchor awareness.
pub fn lcs_pairs_with_profile(
    a: &[&str],
    b: &[&str],
    profile: Option<&LangProfile>,
) -> FxHashMap<usize, usize> {
    lcs_pairs_recursive(a, b, &[], &[], None, None, profile)
}

/// Recursive Patience LCS backtrace with anchor lookahead context.
pub fn lcs_pairs_recursive(
    a: &[&str],
    b: &[&str],
    prev_a: &[&str],
    prev_b: &[&str],
    next_a: Option<&str>,
    next_b: Option<&str>,
    profile: Option<&LangProfile>,
) -> FxHashMap<usize, usize> {
    if a.is_empty() || b.is_empty() {
        return FxHashMap::default();
    }
    let anchors = unique_token_anchors(a, b, profile);
    if anchors.is_empty() {
        return raw_lcs_pairs_with_context(a, b, prev_a, prev_b, next_a, next_b);
    }
    let mut pairs = FxHashMap::default();
    let mut a_prev = 0;
    let mut b_prev = 0;
    for (anchor_idx, &(ai, bi)) in anchors.iter().enumerate() {
        let next_bounds = anchors
            .get(anchor_idx + 1)
            .copied()
            .unwrap_or((a.len(), b.len()));
        let ((back_a, fwd_a), (back_b, fwd_b)) =
            expand_anchor_span(a, b, None, None, (ai, bi), (a_prev, b_prev), next_bounds);

        if back_a > a_prev && back_b > b_prev {
            let sub_prev_a = if a_prev == 0 { prev_a } else { &a[..a_prev] };
            let sub_prev_b = if b_prev == 0 { prev_b } else { &b[..b_prev] };
            let sub_pairs = lcs_pairs_recursive(
                &a[a_prev..back_a],
                &b[b_prev..back_b],
                sub_prev_a,
                sub_prev_b,
                Some(a[back_a]),
                Some(b[back_b]),
                profile,
            );
            for (si, sj) in sub_pairs {
                pairs.insert(a_prev + si, b_prev + sj);
            }
        }

        for (k_a, k_b) in (back_a..=fwd_a).zip(back_b..=fwd_b) {
            pairs.insert(k_a, k_b);
        }
        a_prev = fwd_a + 1;
        b_prev = fwd_b + 1;
    }
    if a_prev < a.len() && b_prev < b.len() {
        let sub_prev_a = if a_prev == 0 { prev_a } else { &a[..a_prev] };
        let sub_prev_b = if b_prev == 0 { prev_b } else { &b[..b_prev] };
        let sub_pairs = lcs_pairs_recursive(
            &a[a_prev..],
            &b[b_prev..],
            sub_prev_a,
            sub_prev_b,
            next_a,
            next_b,
            profile,
        );
        for (si, sj) in sub_pairs {
            pairs.insert(a_prev + si, b_prev + sj);
        }
    }
    pairs
}

pub fn lcs_pairs_anchored(
    a: &[&str],
    b: &[&str],
    anchors: &[(usize, usize)],
) -> FxHashMap<usize, usize> {
    lcs_pairs_anchored_vec_with_ctx(a, b, anchors, None)
        .into_iter()
        .collect()
}

/// Anchored LCS alignment returning matched `(old_idx, new_idx)` pairs in
/// strictly ascending order without intermediate `HashMap` allocations,
/// optionally reusing precomputed Dyck state and interned token IDs.
pub(crate) fn lcs_pairs_anchored_vec_with_ctx(
    a: &[&str],
    b: &[&str],
    anchors: &[(usize, usize)],
    precomputed: Option<PrecomputedLcsContext<'_>>,
) -> Vec<(usize, usize)> {
    lcs_pairs_anchored_vec_impl(a, b, anchors, precomputed, None)
        .expect("uncapped anchored LCS never overflows budget")
}

/// Anchored LCS alignment bounded by `gap_product_cap` across all
/// inter-anchor DP gaps. Returns `None` if cumulative `gap_a * gap_b` exceeds
/// `gap_product_cap`.
pub(crate) fn lcs_pairs_anchored_vec_with_ctx_capped(
    a: &[&str],
    b: &[&str],
    anchors: &[(usize, usize)],
    precomputed: Option<PrecomputedLcsContext<'_>>,
    gap_product_cap: usize,
) -> Option<Vec<(usize, usize)>> {
    lcs_pairs_anchored_vec_impl(a, b, anchors, precomputed, Some(gap_product_cap))
}

fn lcs_pairs_anchored_vec_impl(
    a: &[&str],
    b: &[&str],
    anchors: &[(usize, usize)],
    precomputed: Option<PrecomputedLcsContext<'_>>,
    gap_product_cap: Option<usize>,
) -> Option<Vec<(usize, usize)>> {
    let mut pairs = Vec::with_capacity(a.len().min(b.len()));
    let mut a_prev = 0;
    let mut b_prev = 0;
    let mut budget_used = 0usize;
    for (anchor_idx, &(ai, bi)) in anchors.iter().enumerate() {
        let next_bounds = anchors
            .get(anchor_idx + 1)
            .copied()
            .unwrap_or((a.len(), b.len()));
        let ((back_a, fwd_a), (back_b, fwd_b)) =
            expand_anchor_span(a, b, None, None, (ai, bi), (a_prev, b_prev), next_bounds);

        if back_a > a_prev && back_b > b_prev {
            if let Some(cap) = gap_product_cap {
                let prod = (back_a - a_prev).saturating_mul(back_b - b_prev);
                budget_used = budget_used.saturating_add(prod);
                if budget_used > cap {
                    return None;
                }
            }
            let sub_ctx = precomputed.map(|ctx| ctx.slice(a_prev..back_a, b_prev..back_b));
            raw_lcs_pairs_into_with_ctx(
                &a[a_prev..back_a],
                &b[b_prev..back_b],
                &a[..a_prev],
                &b[..b_prev],
                Some(a[back_a]),
                Some(b[back_b]),
                sub_ctx,
                a_prev,
                b_prev,
                &mut pairs,
            );
        }

        for (k_a, k_b) in (back_a..=fwd_a).zip(back_b..=fwd_b) {
            pairs.push((k_a, k_b));
        }
        a_prev = fwd_a + 1;
        b_prev = fwd_b + 1;
    }
    if a_prev < a.len() && b_prev < b.len() {
        if let Some(cap) = gap_product_cap {
            let prod = (a.len() - a_prev).saturating_mul(b.len() - b_prev);
            budget_used = budget_used.saturating_add(prod);
            if budget_used > cap {
                return None;
            }
        }
        let sub_ctx = precomputed.map(|ctx| ctx.slice(a_prev..a.len(), b_prev..b.len()));
        raw_lcs_pairs_into_with_ctx(
            &a[a_prev..],
            &b[b_prev..],
            &a[..a_prev],
            &b[..b_prev],
            None,
            None,
            sub_ctx,
            a_prev,
            b_prev,
            &mut pairs,
        );
    }
    Some(pairs)
}

/// The LCS over INTERNED token ids — the pairing's hot inner loop (D×A
/// runs per hunk). The String equality becomes a u32 compare; the tie-break
/// ladder's `token_is_ws`/`token_is_alnum` become array lookups (the
/// intern pool precomputed them). Used during hunk-collapse pairing.
pub fn lcs_pairs_ids(
    a: &[u32],
    b: &[u32],
    id_ws: &[bool],
    id_alnum: &[bool],
) -> FxHashMap<usize, usize> {
    let n = a.len();
    let m = b.len();
    if n == 0 || m == 0 {
        return FxHashMap::default();
    }
    let mut dp = vec![0u32; (n + 1) * (m + 1)];
    for i in (0..n).rev() {
        let row = i * (m + 1);
        let next = row + m + 1;
        let ai = a[i];
        for j in (0..m).rev() {
            dp[row + j] = if ai == b[j] {
                dp[next + j + 1] + 1
            } else {
                dp[next + j].max(dp[row + j + 1])
            };
        }
    }
    let mut pairs = FxHashMap::default();
    let mut i = 0;
    let mut j = 0;
    let mut in_add_run = false;
    while i < n && j < m {
        if a[i] == b[j] {
            if id_ws[a[i] as usize]
                && in_add_run
                && !(i + 1 < n && j + 1 < m && a[i + 1] == b[j + 1] && !id_ws[a[i + 1] as usize])
            {
                j += 1;
                continue;
            }
            if in_add_run
                && dp[i * (m + 1) + j + 1] == dp[i * (m + 1) + j]
                && (j + 1..m).any(|k| {
                    b[k] == a[i] && dp[(i + 1) * (m + 1) + k + 1] + 1 == dp[i * (m + 1) + j]
                })
            {
                j += 1;
                continue;
            }
            pairs.insert(i, j);
            i += 1;
            j += 1;
            in_add_run = false;
        } else if dp[(i + 1) * (m + 1) + j] > dp[i * (m + 1) + j + 1] {
            i += 1;
        } else if dp[(i + 1) * (m + 1) + j] < dp[i * (m + 1) + j + 1] {
            j += 1;
            in_add_run = true;
        } else if id_ws[a[i] as usize] && !id_ws[b[j] as usize] {
            if i + 1 < n && a[i + 1] == b[j] {
                i += 1;
            } else {
                j += 1;
                in_add_run = true;
            }
        } else if id_ws[b[j] as usize] && !id_ws[a[i] as usize] {
            j += 1;
            in_add_run = true;
        } else if !b[j + 1..].iter().any(|t| *t == a[i])
            || (!id_alnum[a[i] as usize] && id_alnum[b[j] as usize])
        {
            i += 1;
        } else {
            j += 1;
            in_add_run = true;
        }
    }
    pairs
}

/// The matched CHAR count of the LCS over interned ids — the window
/// scan's `sim` needs only this (NOT the pairs themselves). Same DP + the
/// SAME tie-break ladder as `lcs_pairs_ids`, but accumulates `b_token_chars[j]`
/// on each match instead of building a `HashMap` — the window scan's 42k
/// per-call `HashMaps` (alloc + per-pair inserts) were the remaining scan
/// cost. Behavior-identical to `lcs_pairs_ids(...).values().map(char).sum`.
pub fn lcs_matched_chars_ids(
    a: &[u32],
    b: &[u32],
    id_ws: &[bool],
    id_alnum: &[bool],
    b_token_chars: &[usize],
    scratch: &mut Vec<u64>,
) -> usize {
    let n = a.len();
    let m = b.len();
    if n == 0 || m == 0 {
        return 0;
    }
    if a == b {
        let mut total = 0;
        for (idx, &id) in b.iter().enumerate() {
            if let Some(&is_ws) = id_ws.get(id as usize)
                && !is_ws
            {
                total += b_token_chars.get(idx).copied().unwrap_or(0);
            }
        }
        return total;
    }
    bit_parallel::bit_parallel_suffix_matched_chars_scratch(
        a,
        b,
        id_ws,
        id_alnum,
        b_token_chars,
        scratch,
    )
}

/// Per-side token, container, depth, and optional 2D line metadata for
/// Level-B container invariance and subword cohesion filtering.
pub(crate) struct TokenContainerContext<'a> {
    pub(crate) tokens: &'a [&'a str],
    pub(crate) containers: &'a [u8],
    pub(crate) depths: &'a [u16],
    pub(crate) lines: Option<&'a [usize]>,
}

/// Computes whether `tokens[idx]` is part of a contiguous subword run to its
/// left and/or right, respecting same-line boundaries (`same_line_prev` /
/// `same_line_next`).
#[inline]
pub(crate) fn subword_neighbor_flags(
    tokens: &[&str],
    idx: usize,
    same_line_prev: bool,
    same_line_next: bool,
) -> (bool, bool) {
    let left = same_line_prev
        && is_subword_token(tokens[idx - 1])
        && are_contiguous_subwords(tokens[idx - 1], tokens[idx]);
    let right = same_line_next
        && is_subword_token(tokens[idx + 1])
        && are_contiguous_subwords(tokens[idx], tokens[idx + 1]);
    (left, right)
}

/// Level-B defense-in-depth filter shared by 1D (`AlignmentTape`) and 2D
/// (`align_lines_2d`) token alignment: purges matched pairs sitting inside
/// incompatible delimiter containers or slicing compound subwords across
/// differing container depths/kinds.
pub(crate) fn filter_container_and_subword_pairs(
    pairs: &mut Vec<(usize, usize)>,
    old: &TokenContainerContext<'_>,
    new: &TokenContainerContext<'_>,
) {
    pairs.retain(|&(oi, ni)| {
        let ca = ContainerKind::from_id(old.containers[oi]);
        let cb = ContainerKind::from_id(new.containers[ni]);
        if !ContainerKind::is_compatible_with(ca, cb) {
            return false;
        }
        if is_subword_token(old.tokens[oi]) {
            let same_prev_a = oi > 0 && old.lines.is_none_or(|la| la[oi - 1] == la[oi]);
            let same_next_a =
                oi + 1 < old.tokens.len() && old.lines.is_none_or(|la| la[oi + 1] == la[oi]);
            let same_prev_b = ni > 0 && new.lines.is_none_or(|lb| lb[ni - 1] == lb[ni]);
            let same_next_b =
                ni + 1 < new.tokens.len() && new.lines.is_none_or(|lb| lb[ni + 1] == lb[ni]);
            let (la, ra) = subword_neighbor_flags(old.tokens, oi, same_prev_a, same_next_a);
            let (lb, rb) = subword_neighbor_flags(new.tokens, ni, same_prev_b, same_next_b);
            if (la != lb || ra != rb) && (old.depths[oi] != new.depths[ni] || ca != cb) {
                return false;
            }
        }
        true
    });
}

/// Expands a unique anchor `(ai, bi)` backward and forward across matching
/// contiguous subwords within `min_bounds..max_bounds`, stopping at line
/// boundaries when `line_a` / `line_b` are supplied (2D mode).
pub(crate) fn expand_anchor_span(
    a: &[&str],
    b: &[&str],
    line_a: Option<&[usize]>,
    line_b: Option<&[usize]>,
    (ai, bi): (usize, usize),
    (min_a, min_b): (usize, usize),
    (max_a, max_b): (usize, usize),
) -> ((usize, usize), (usize, usize)) {
    let mut back_a = ai;
    let mut back_b = bi;
    while back_a > min_a
        && back_b > min_b
        && line_a.is_none_or(|la| la[back_a - 1] == la[back_a])
        && line_b.is_none_or(|lb| lb[back_b - 1] == lb[back_b])
        && is_subword_token(a[back_a - 1])
        && is_subword_token(b[back_b - 1])
        && a[back_a - 1] == b[back_b - 1]
    {
        back_a -= 1;
        back_b -= 1;
    }

    let mut fwd_a = ai;
    let mut fwd_b = bi;
    while fwd_a + 1 < max_a
        && fwd_b + 1 < max_b
        && line_a.is_none_or(|la| la[fwd_a + 1] == la[fwd_a])
        && line_b.is_none_or(|lb| lb[fwd_b + 1] == lb[fwd_b])
        && are_contiguous_subwords(a[fwd_a], a[fwd_a + 1])
        && are_contiguous_subwords(b[fwd_b], b[fwd_b + 1])
        && a[fwd_a + 1] == b[fwd_b + 1]
    {
        fwd_a += 1;
        fwd_b += 1;
    }

    ((back_a, fwd_a), (back_b, fwd_b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lcs::{tokenize_line, unique_token_anchors, word_spans};

    #[test]
    fn test_lcs_tie_break_minimizes_span_fragmentation() {
        let old_line = "if k < floor {";
        let new_line = "if let Some(floor) = floor";
        let ot: Vec<&str> = tokenize_line(old_line).collect();
        let nt: Vec<&str> = tokenize_line(new_line).collect();
        let pairs = lcs_pairs(&ot, &nt);
        assert_eq!(
            pairs.get(&6),
            Some(&11),
            "old floor pairs with RHS floor at index 11"
        );
    }

    #[test]
    fn test_patience_unique_token_anchors() {
        let old_line = "fn handle_request(&self, req: Request) -> Response";
        let new_line =
            "async fn handle_request(&self, cx: Context, req: Request) -> Result<Response>";
        let ot: Vec<&str> = tokenize_line(old_line).collect();
        let nt: Vec<&str> = tokenize_line(new_line).collect();
        let anchors = unique_token_anchors(&ot, &nt, None);
        assert!(!anchors.is_empty(), "patience anchors found");
        let _pairs = lcs_pairs(&ot, &nt);
        let spans = word_spans(old_line, new_line);
        assert!(spans.add.len() >= 2, "adds isolated by patience anchors");
    }

    #[test]
    fn test_recursive_patience_anchoring() {
        let old_text = "fn transform(user: User, profile: Profile, db: Database) -> Result<Output>";
        let new_text = "pub async fn transform(ctx: Context, user: User, metadata: Metadata, profile: Profile, db: Database) -> Result<Output, Error>";
        let ot: Vec<&str> = tokenize_line(old_text).collect();
        let nt: Vec<&str> = tokenize_line(new_text).collect();
        let pairs = lcs_pairs(&ot, &nt);
        assert!(!pairs.is_empty());
        let ws = word_spans(old_text, new_text);
        assert!(
            ws.add.len() >= 3,
            "isolated adds across multiple sub-intervals"
        );
    }
}
