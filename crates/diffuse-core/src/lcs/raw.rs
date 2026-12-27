//! Raw dynamic programming token alignment and Gotoh 3-state affine gap
//! scoring.

use std::{cell::RefCell, mem, ops::Range};

use rustc_hash::FxHashMap;

use super::{
    arena::{LcsScratchArena, NEG_INF, Weights},
    pairs::subword_neighbor_flags,
    tokenizer::{
        are_contiguous_subwords, char_len, is_subword_token, token_is_alnum, token_is_ws,
        token_ws_kind, tokens_can_match,
    },
};

/// Precomputed per-side 2D token stream, line/slot coordinates, and Dyck
/// container state for slot-aware Gotoh LCS.
pub(crate) struct Side2D<'a> {
    pub(crate) tokens: &'a [&'a str],
    pub(crate) lines: &'a [usize],
    pub(crate) line_ranges: &'a [Range<usize>],
    pub(crate) slot_of_line: &'a [usize],
    pub(crate) depths: &'a [u16],
    pub(crate) containers: &'a [u8],
}

/// Slot-aware scoring context for one anchor-bounded interval
/// `(offset_a.., offset_b..)` inside a 2D multi-line alignment.
pub(crate) struct SlotAffinity<'a> {
    pub(crate) old: &'a Side2D<'a>,
    pub(crate) new: &'a Side2D<'a>,
    pub(crate) offset_a: usize,
    pub(crate) offset_b: usize,
    pub(crate) max_slot_distance: usize,
    pub(crate) same_slot_alnum_bonus: i32,
    pub(crate) same_slot_punct_bonus: i32,
}

impl<'a> SlotAffinity<'a> {
    #[inline]
    fn slot_pair(&self, i: usize, j: usize) -> (usize, usize) {
        let la = self.old.lines[self.offset_a + i];
        let lb = self.new.lines[self.offset_b + j];
        (self.old.slot_of_line[la], self.new.slot_of_line[lb])
    }

    /// Whether `(i, j)` is a strictly interior whitespace token sandwiched
    /// between identical non-whitespace tokens on both its left and right
    /// within the same `(old_line, new_line)` pair, with at least one
    /// alphanumeric neighbor (so bare punctuation clusters such as `- [ ]` or
    /// `) => {` do not gain cross-slot bridging power).
    #[inline]
    fn is_interior_ws_bridge(&self, i: usize, j: usize) -> bool {
        let gi = self.offset_a + i;
        let gj = self.offset_b + j;
        let ra = &self.old.line_ranges[self.old.lines[gi]];
        let rb = &self.new.line_ranges[self.new.lines[gj]];
        if !(gi > ra.start && gi + 1 < ra.end && gj > rb.start && gj + 1 < rb.end) {
            return false;
        }
        let prev_a = self.old.tokens[gi - 1];
        let next_a = self.old.tokens[gi + 1];
        !token_is_ws(prev_a)
            && !token_is_ws(next_a)
            && (token_is_alnum(prev_a) || token_is_alnum(next_a))
            && prev_a == self.new.tokens[gj - 1]
            && next_a == self.new.tokens[gj + 1]
    }

    #[inline]
    fn pair_permitted(&self, i: usize, j: usize, is_ws: bool) -> bool {
        let (sa, sb) = self.slot_pair(i, j);
        if sa.abs_diff(sb) > self.max_slot_distance {
            return false;
        }
        sa == sb || !is_ws || self.is_interior_ws_bridge(i, j)
    }

    #[inline]
    fn tokens_can_match(&self, i: usize, j: usize) -> bool {
        let gi = self.offset_a + i;
        let gj = self.offset_b + j;
        let ra = &self.old.line_ranges[self.old.lines[gi]];
        let rb = &self.new.line_ranges[self.new.lines[gj]];
        tokens_can_match(
            &self.old.tokens[ra.clone()],
            &self.new.tokens[rb.clone()],
            &[],
            &[],
            None,
            None,
            gi - ra.start,
            gj - rb.start,
        )
    }

    #[inline]
    fn same_slot_bonus(&self, i: usize, j: usize, is_ws: bool, token: &str) -> i32 {
        let (sa, sb) = self.slot_pair(i, j);
        if sa != sb || is_ws {
            return 0;
        }
        if token_is_alnum(token) {
            self.same_slot_alnum_bonus
        } else {
            self.same_slot_punct_bonus
        }
    }

    #[inline]
    fn same_line_neighbors(
        &self,
        i: usize,
        j: usize,
        n: usize,
        m: usize,
    ) -> (bool, bool, bool, bool) {
        let gi = self.offset_a + i;
        let gj = self.offset_b + j;
        let la = self.old.lines[gi];
        let lb = self.new.lines[gj];
        (
            i > 0 && self.old.lines[gi - 1] == la,
            i + 1 < n && self.old.lines[gi + 1] == la,
            j > 0 && self.new.lines[gj - 1] == lb,
            j + 1 < m && self.new.lines[gj + 1] == lb,
        )
    }

    #[inline]
    fn ws_match_reward(&self, i: usize) -> i32 {
        let gi = self.offset_a + i;
        let range = &self.old.line_ranges[self.old.lines[gi]];
        token_ws_kind(&self.old.tokens[range.clone()], &[], None, gi - range.start).match_reward()
    }

    #[inline]
    fn depths_and_containers(
        &self,
        n: usize,
        m: usize,
    ) -> (&'a [u16], &'a [u16], &'a [u8], &'a [u8]) {
        (
            &self.old.depths[self.offset_a..self.offset_a + n],
            &self.new.depths[self.offset_b..self.offset_b + m],
            &self.old.containers[self.offset_a..self.offset_a + n],
            &self.new.containers[self.offset_b..self.offset_b + m],
        )
    }
}

thread_local! {
    static SCRATCH_ARENA: RefCell<LcsScratchArena> = RefCell::new(LcsScratchArena::default());
}

/// Core LCS backtrace over string slices.
pub fn raw_lcs_pairs(a: &[&str], b: &[&str]) -> FxHashMap<usize, usize> {
    raw_lcs_pairs_with_context(a, b, &[], &[], None, None)
}

/// Core LCS backtrace with optional boundary lookahead tokens from parent line.
pub fn raw_lcs_pairs_with_lookahead(
    a: &[&str],
    b: &[&str],
    next_a: Option<&str>,
    next_b: Option<&str>,
) -> FxHashMap<usize, usize> {
    raw_lcs_pairs_with_context(a, b, &[], &[], next_a, next_b)
}

/// Whether `t` is a paired syntactic container delimiter.
#[inline]
pub fn is_container_delim(t: &str) -> bool {
    matches!(
        t,
        "(" | ")" | "[" | "]" | "{" | "}" | "<" | ">" | "`" | "\"" | "'"
    )
}

/// Token match reward for Gotoh affine gap sequence alignment.
#[inline]
fn token_match_reward(t: &str) -> i32 {
    if token_is_ws(t) {
        2
    } else if is_container_delim(t) {
        20
    } else if token_is_alnum(t) {
        let len = char_len(t) as i32;
        if len <= 2 { 10 } else { 14 + len.min(10) * 2 }
    } else if char_len(t) <= 1 {
        // Low-entropy isolated punctuation and single-character operators
        // are weighted strictly below affine gap opening + extension (20),
        // preventing isolated punctuation matches across disjoint semantic
        // units.
        4
    } else {
        10
    }
}

/// Core sequence alignment backtrace with Gotoh 3-state affine gap dynamic
/// programming using a reusable scratch arena and default weights.
pub fn raw_lcs_pairs_with_arena(
    arena: &mut LcsScratchArena,
    a: &[&str],
    b: &[&str],
    prev_a: &[&str],
    prev_b: &[&str],
    next_a: Option<&str>,
    next_b: Option<&str>,
) -> FxHashMap<usize, usize> {
    raw_lcs_pairs_with_arena_and_weights(
        arena,
        a,
        b,
        prev_a,
        prev_b,
        next_a,
        next_b,
        &Weights::DEFAULT,
    )
}

/// Precomputed per-line Dyck nesting state and shared interned token IDs
/// passed from anchor extraction into Gotoh DP intervals.
#[derive(Clone, Copy)]
pub(crate) struct PrecomputedLcsContext<'a> {
    pub(crate) depth_a: &'a [u16],
    pub(crate) depth_b: &'a [u16],
    pub(crate) container_a: &'a [u8],
    pub(crate) container_b: &'a [u8],
    pub(crate) ids_a: &'a [u32],
    pub(crate) ids_b: &'a [u32],
}

impl<'a> PrecomputedLcsContext<'a> {
    /// Slices the precomputed context to a sub-interval `(range_a, range_b)`.
    #[inline]
    pub(crate) fn slice(&self, range_a: Range<usize>, range_b: Range<usize>) -> Self {
        Self {
            depth_a: &self.depth_a[range_a.clone()],
            depth_b: &self.depth_b[range_b.clone()],
            container_a: &self.container_a[range_a.clone()],
            container_b: &self.container_b[range_b.clone()],
            ids_a: &self.ids_a[range_a],
            ids_b: &self.ids_b[range_b],
        }
    }
}

/// Core sequence alignment backtrace with Gotoh 3-state affine gap dynamic
/// programming using a reusable scratch arena and custom weights.
#[allow(clippy::too_many_arguments)]
pub fn raw_lcs_pairs_with_arena_and_weights(
    arena: &mut LcsScratchArena,
    a: &[&str],
    b: &[&str],
    prev_a: &[&str],
    prev_b: &[&str],
    next_a: Option<&str>,
    next_b: Option<&str>,
    weights: &Weights,
) -> FxHashMap<usize, usize> {
    let mut vec = Vec::with_capacity(a.len().min(b.len()));
    raw_lcs_dp_into(
        arena, a, b, prev_a, prev_b, next_a, next_b, weights, None, None, 0, 0, &mut vec,
    );
    vec.into_iter().collect()
}

/// 2D slot-aware Gotoh alignment over an interval `(a, b)` using thread-local
/// scratch memory, enforcing cross-slot whitespace prohibition, slot distance
/// bounds, line-bounded subword contiguity, and same-slot affinity.
pub(crate) fn raw_lcs_pairs_with_slots(
    a: &[&str],
    b: &[&str],
    slots: &SlotAffinity<'_>,
) -> FxHashMap<usize, usize> {
    SCRATCH_ARENA.with_borrow_mut(|arena| {
        let mut vec = Vec::with_capacity(a.len().min(b.len()));
        raw_lcs_dp_into(
            arena,
            a,
            b,
            &[],
            &[],
            None,
            None,
            &Weights::DEFAULT,
            Some(slots),
            None,
            0,
            0,
            &mut vec,
        );
        vec.into_iter().collect()
    })
}

/// Appends Gotoh alignment pairs `(offset_a + i, offset_b + j)` in strictly
/// ascending order into `out`, reusing thread-local scratch memory and
/// optional precomputed Dyck state and interned token IDs.
#[allow(clippy::too_many_arguments)]
pub(crate) fn raw_lcs_pairs_into_with_ctx(
    a: &[&str],
    b: &[&str],
    prev_a: &[&str],
    prev_b: &[&str],
    next_a: Option<&str>,
    next_b: Option<&str>,
    precomputed: Option<PrecomputedLcsContext<'_>>,
    offset_a: usize,
    offset_b: usize,
    out: &mut Vec<(usize, usize)>,
) {
    SCRATCH_ARENA.with_borrow_mut(|arena| {
        raw_lcs_dp_into(
            arena,
            a,
            b,
            prev_a,
            prev_b,
            next_a,
            next_b,
            &Weights::DEFAULT,
            None,
            precomputed,
            offset_a,
            offset_b,
            out,
        );
    });
}

#[allow(clippy::too_many_arguments)]
fn raw_lcs_dp_into(
    arena: &mut LcsScratchArena,
    a: &[&str],
    b: &[&str],
    prev_a: &[&str],
    prev_b: &[&str],
    next_a: Option<&str>,
    next_b: Option<&str>,
    weights: &Weights,
    slots: Option<&SlotAffinity<'_>>,
    precomputed: Option<PrecomputedLcsContext<'_>>,
    offset_a: usize,
    offset_b: usize,
    out: &mut Vec<(usize, usize)>,
) {
    let n = a.len();
    let m = b.len();
    if n == 0 || m == 0 {
        return;
    }

    let stride = m + 1;
    let total_cells = (n + 1) * stride;

    arena.prepare(total_cells, n, m);
    let (ids_a, ids_b): (&[u32], &[u32]) = if let Some(ctx) = precomputed {
        debug_assert_eq!(ctx.ids_a.len(), n);
        debug_assert_eq!(ctx.ids_b.len(), m);
        (ctx.ids_a, ctx.ids_b)
    } else {
        arena.intern_pair(a, b);
        (&arena.ids_a[..n], &arena.ids_b[..m])
    };

    let (depth_a, depth_b, container_a, container_b) = if let Some(s) = slots {
        s.depths_and_containers(n, m)
    } else if let Some(ctx) = precomputed {
        (ctx.depth_a, ctx.depth_b, ctx.container_a, ctx.container_b)
    } else {
        diffuse_algo::track_depths_and_enclosing_into(
            prev_a,
            a,
            &diffuse_algo::UniversalDelimiterClassifier,
            &mut arena.depth_a[..n],
            &mut arena.container_a[..n],
        );
        diffuse_algo::track_depths_and_enclosing_into(
            prev_b,
            b,
            &diffuse_algo::UniversalDelimiterClassifier,
            &mut arena.depth_b[..m],
            &mut arena.container_b[..m],
        );
        (
            &arena.depth_a[..n],
            &arena.depth_b[..m],
            &arena.container_a[..n],
            &arena.container_b[..m],
        )
    };

    if slots.is_none() {
        let b_flags = &mut arena.b_subword_flags[..m];
        let mut prev_contig = false;
        for j in 0..m {
            let next_contig = j + 1 < m && are_contiguous_subwords(b[j], b[j + 1]);
            // Note: `are_contiguous_subwords` requires both endpoints to be
            // subword tokens, so `prev_contig` / `next_contig` are only true
            // when `b[j]` is a subword token. Bit 0 = lb, bit 1 = rb (=
            // next_sw).
            b_flags[j] = (prev_contig as u8) | ((next_contig as u8) << 1);
            prev_contig = next_contig;
        }
    }

    let b_flags = &arena.b_subword_flags[..m];

    let mut m_curr = &mut arena.m_curr[..stride];
    let mut m_next = &mut arena.m_next[..stride];
    let mut x_curr = &mut arena.x_curr[..stride];
    let mut x_next = &mut arena.x_next[..stride];
    let mut y_curr = &mut arena.y_curr[..stride];
    let mut y_next = &mut arena.y_next[..stride];
    let mut rl_curr = &mut arena.rl_curr[..stride];
    let mut rl_next = &mut arena.rl_next[..stride];
    let tb = &mut arena.tb[..total_cells];

    // Backward Gotoh DP over suffixes: cell (i, j) aligns a[i..n] and b[j..m].
    // Initialize row `n` in `*_next`.
    m_next.fill(NEG_INF);
    m_next[m] = 0;
    x_next.fill(NEG_INF);
    y_next[m] = NEG_INF;
    rl_next.fill(0);
    let row_n = n * stride;
    for j in (0..m).rev() {
        y_next[j] = -weights.gap_open - ((m - j) as i32) * weights.gap_extend;
        tb[row_n + j] = 2 << 4;
    }

    let gap_open_ext = weights.gap_open + weights.gap_extend;
    let gap_ext = weights.gap_extend;

    for i in (0..n).rev() {
        let row_i = i * stride;
        let a_i = a[i];
        let id_a = ids_a[i];
        let is_ws = token_is_ws(a_i);
        let ca = crate::token::ContainerKind::from_id(container_a[i]);
        let depth_a_i = depth_a[i];
        let is_subword = is_subword_token(a_i);
        let a_next_subword = i + 1 < n && are_contiguous_subwords(a_i, a[i + 1]);
        let (la_no_slot, ra_no_slot) = if slots.is_none() && is_subword {
            let la = i > 0 && are_contiguous_subwords(a[i - 1], a_i);
            (la, a_next_subword)
        } else {
            (false, false)
        };
        let mut cached_base_r: Option<i32> = None;

        // Column `m` base case for row `i`.
        m_curr[m] = NEG_INF;
        y_curr[m] = NEG_INF;
        rl_curr[m] = 0;
        x_curr[m] = -weights.gap_open - ((n - i) as i32) * weights.gap_extend;
        tb[row_i + m] = 1 << 2;

        for j in (0..m).rev() {
            // State X: deletion of a[i]
            let cx = x_next[j].saturating_sub(gap_ext);
            let cm_x = m_next[j].saturating_sub(gap_open_ext);
            let cy = y_next[j].saturating_sub(gap_ext);
            let (best_x, to_x) = if cx >= cm_x && cx >= cy {
                (cx, 1u8)
            } else if cy >= cm_x {
                (cy, 2u8)
            } else {
                (cm_x, 0u8)
            };
            x_curr[j] = best_x;

            // State Y: insertion of b[j]
            let cy = y_curr[j + 1].saturating_sub(gap_ext);
            let cm_y = m_curr[j + 1].saturating_sub(gap_open_ext);
            let cx = x_curr[j + 1].saturating_sub(gap_ext);
            let (best_y, to_y) = if cy >= cm_y && cy >= cx {
                (cy, 2u8)
            } else if cx >= cm_y {
                (cx, 1u8)
            } else {
                (cm_y, 0u8)
            };
            y_curr[j] = best_y;

            let xy_tb = (to_x << 2) | (to_y << 4);

            // Fast integer reject: tokens_can_match always requires a[i] ==
            // b[j].
            if id_a != ids_b[j] {
                m_curr[j] = NEG_INF;
                rl_curr[j] = 0;
                tb[row_i + j] = xy_tb;
                continue;
            }

            // State M: match a[i] with b[j]
            let (
                can_match,
                same_slot_bonus,
                same_line_prev_a,
                same_line_next_a,
                same_line_prev_b,
                same_line_next_b,
            ) = if let Some(s) = slots {
                if !s.pair_permitted(i, j, is_ws) {
                    m_curr[j] = NEG_INF;
                    rl_curr[j] = 0;
                    tb[row_i + j] = xy_tb;
                    continue;
                }
                let (prev_a_ok, next_a_ok, prev_b_ok, next_b_ok) =
                    s.same_line_neighbors(i, j, n, m);
                (
                    s.tokens_can_match(i, j),
                    s.same_slot_bonus(i, j, is_ws, a_i),
                    prev_a_ok,
                    next_a_ok,
                    prev_b_ok,
                    next_b_ok,
                )
            } else {
                (
                    tokens_can_match(a, b, prev_a, prev_b, next_a, next_b, i, j),
                    0,
                    i > 0,
                    i + 1 < n,
                    j > 0,
                    j + 1 < m,
                )
            };

            if !can_match {
                m_curr[j] = NEG_INF;
                rl_curr[j] = 0;
                tb[row_i + j] = xy_tb;
                continue;
            }

            let cb = crate::token::ContainerKind::from_id(container_b[j]);
            if !crate::token::ContainerKind::is_compatible_with(ca, cb) {
                m_curr[j] = NEG_INF;
                rl_curr[j] = 0;
                tb[row_i + j] = xy_tb;
                continue;
            }

            let (la, ra, lb, rb) = if is_subword {
                if slots.is_none() {
                    let bf = b_flags[j];
                    (la_no_slot, ra_no_slot, (bf & 1) != 0, (bf & 2) != 0)
                } else {
                    let (la, ra) = subword_neighbor_flags(a, i, same_line_prev_a, same_line_next_a);
                    let (lb, rb) = subword_neighbor_flags(b, j, same_line_prev_b, same_line_next_b);
                    (la, ra, lb, rb)
                }
            } else {
                (false, false, false, false)
            };

            let depth_b_j = depth_b[j];
            if is_subword && (la != lb || ra != rb) && (depth_a_i != depth_b_j || ca != cb) {
                m_curr[j] = NEG_INF;
                rl_curr[j] = 0;
                tb[row_i + j] = xy_tb;
                continue;
            }

            let depth_matched = depth_a_i == depth_b_j;
            let next_rl = if is_ws { 0 } else { rl_next[j + 1] };
            let b_next_subword = if slots.is_none() {
                (b_flags[j] & 2) != 0
            } else {
                same_line_next_b && are_contiguous_subwords(b[j], b[j + 1])
            };
            let is_subword_pair = same_line_next_a && a_next_subword && b_next_subword;
            let subword_bonus = if is_subword_pair {
                weights.subword_bonus
            } else {
                0
            };
            let same_line_continuation = slots.is_none() || (same_line_next_a && same_line_next_b);
            let same_container = depth_matched
                && same_line_continuation
                && (i + 1 == n || j + 1 == m || depth_a[i + 1] == depth_b[j + 1]);
            let run_bonus = if is_ws || !same_container {
                0
            } else {
                weights.contig_bonus + (next_rl.min(8) as i32) * 2 + subword_bonus
            };
            let next_m_val = m_next[j + 1].saturating_add(run_bonus);
            let next_x = x_next[j + 1];
            let next_y = y_next[j + 1];
            let (best_next, to_m, rl) = if next_m_val >= next_x && next_m_val >= next_y {
                (
                    next_m_val,
                    0u8,
                    if same_container { next_rl + 1 } else { 1 },
                )
            } else if next_x >= next_y {
                (next_x, 1u8, 1)
            } else {
                (next_y, 2u8, 1)
            };
            let base_r = *cached_base_r.get_or_insert_with(|| {
                if is_ws {
                    if let Some(s) = slots {
                        s.ws_match_reward(i)
                    } else {
                        token_ws_kind(a, prev_a, next_a, i).match_reward()
                    }
                } else {
                    token_match_reward(a_i)
                }
            });
            let depth_diff = (depth_a_i as i32 - depth_b_j as i32).abs();
            let depth_adj = if depth_diff == 0 {
                weights.depth_match_bonus
            } else {
                -depth_diff * weights.depth_mismatch_penalty
            };
            let boundary_adj = if is_subword {
                if la == lb && ra == rb {
                    weights.boundary_match_bonus
                } else {
                    -weights.boundary_mismatch_penalty
                }
            } else {
                0
            };
            let r = (base_r + depth_adj + boundary_adj + same_slot_bonus).max(0);
            m_curr[j] = r.saturating_add(best_next);
            rl_curr[j] = if is_ws { 0 } else { rl };
            tb[row_i + j] = to_m | xy_tb;
        }

        mem::swap(&mut m_curr, &mut m_next);
        mem::swap(&mut x_curr, &mut x_next);
        mem::swap(&mut y_curr, &mut y_next);
        mem::swap(&mut rl_curr, &mut rl_next);
    }

    let start_m = m_next[0];
    let start_x = x_next[0];
    let start_y = y_next[0];
    let mut cur_state = if start_m >= start_x && start_m >= start_y {
        0u8
    } else if start_x >= start_y {
        1u8
    } else {
        2u8
    };

    let mut i = 0usize;
    let mut j = 0usize;

    while i < n || j < m {
        let byte = tb[i * stride + j];
        match cur_state {
            0 => {
                if i < n && j < m {
                    out.push((offset_a + i, offset_b + j));
                    cur_state = byte & 0b11;
                    i += 1;
                    j += 1;
                } else {
                    break;
                }
            }
            1 => {
                if i < n {
                    cur_state = (byte >> 2) & 0b11;
                    i += 1;
                } else {
                    break;
                }
            }
            2 => {
                if j < m {
                    cur_state = (byte >> 4) & 0b11;
                    j += 1;
                } else {
                    break;
                }
            }
            _ => break,
        }
    }
}

/// Core sequence alignment backtrace with Gotoh 3-state affine gap dynamic
/// programming using thread-local scratch memory.
pub fn raw_lcs_pairs_with_context(
    a: &[&str],
    b: &[&str],
    prev_a: &[&str],
    prev_b: &[&str],
    next_a: Option<&str>,
    next_b: Option<&str>,
) -> FxHashMap<usize, usize> {
    SCRATCH_ARENA.with_borrow_mut(|arena| {
        raw_lcs_pairs_with_arena(arena, a, b, prev_a, prev_b, next_a, next_b)
    })
}

#[cfg(test)]
mod tests {
    use smallvec::SmallVec;

    use super::*;
    use crate::{
        lcs::{lcs_pairs_anchored_vec_with_ctx, tokenize_line},
        token::entropy_anchors_with_dyck_and_ids,
    };

    #[test]
    fn test_precomputed_lcs_context_matches_standalone_dp_on_lines_and_subintervals() {
        let cases = [
            (
                "let foo_bar = compute_value(alpha_one, beta_two);",
                "let foo_baz = compute_result(alpha_one, gamma_two);",
            ),
            (
                "fn process(a: Vec<u32>, b: &[u8]) -> Result<usize, Error> {",
                "fn transform(a: SmallVec<[u32; 4]>, b: &[u8]) -> Result<usize, MyError> {",
            ),
            ("a b c a b c", "a x c a y c"),
            ("", "non_empty"),
        ];

        let classifier = diffuse_algo::UniversalDelimiterClassifier;
        for (old_line, new_line) in cases {
            let ot: Vec<&str> = tokenize_line(old_line).collect();
            let nt: Vec<&str> = tokenize_line(new_line).collect();

            let mut d_old = vec![0u16; ot.len()];
            let mut c_old = vec![0u8; ot.len()];
            diffuse_algo::track_depths_and_enclosing_into(
                &[],
                &ot,
                &classifier,
                &mut d_old,
                &mut c_old,
            );
            let mut d_new = vec![0u16; nt.len()];
            let mut c_new = vec![0u8; nt.len()];
            diffuse_algo::track_depths_and_enclosing_into(
                &[],
                &nt,
                &classifier,
                &mut d_new,
                &mut c_new,
            );

            let mut ids_a = SmallVec::<u32, 64>::new();
            let mut ids_b = SmallVec::<u32, 64>::new();
            let anchors = entropy_anchors_with_dyck_and_ids(
                &ot, &nt, None, &d_old, &c_old, &d_new, &c_new, &mut ids_a, &mut ids_b,
            );

            if ot.is_empty() || nt.is_empty() {
                assert!(ids_a.is_empty() && ids_b.is_empty());
                continue;
            }

            let ctx = PrecomputedLcsContext {
                depth_a: &d_old,
                depth_b: &d_new,
                container_a: &c_old,
                container_b: &c_new,
                ids_a: &ids_a,
                ids_b: &ids_b,
            };

            let with_ctx = lcs_pairs_anchored_vec_with_ctx(&ot, &nt, &anchors, Some(ctx));
            let without_ctx = lcs_pairs_anchored_vec_with_ctx(&ot, &nt, &anchors, None);
            assert_eq!(with_ctx, without_ctx, "anchored mismatch for {old_line:?}");

            let mut raw_with_ctx = Vec::new();
            raw_lcs_pairs_into_with_ctx(
                &ot,
                &nt,
                &[],
                &[],
                None,
                None,
                Some(ctx),
                0,
                0,
                &mut raw_with_ctx,
            );
            let mut raw_without_ctx = Vec::new();
            raw_lcs_pairs_into_with_ctx(
                &ot,
                &nt,
                &[],
                &[],
                None,
                None,
                None,
                0,
                0,
                &mut raw_without_ctx,
            );
            assert_eq!(
                raw_with_ctx, raw_without_ctx,
                "raw mismatch for {old_line:?}"
            );
        }
    }

    #[test]
    fn test_repeated_identifier_raw_lcs_subproblem() {
        // Directly test raw_lcs_pairs_with_lookahead on the sub-segment that
        // lcs_pairs_anchored produces for the prefix before the "text" anchor.
        // Note: '_' is an operator char, so "first_ascii_word" tokenizes into
        // ["first", "_", "ascii", "_", "word"] — the variable-binding
        // occurrence spans a[3..7], the function-call occurrence a[11..15],
        // with "(" at a[16]. b = ["            ", "first", "_", "ascii", "_",
        // "word", "("].
        let a_sub: Vec<&str> =
            tokenize_line("        let first_ascii_word = first_ascii_word(").collect();
        let b_sub: Vec<&str> = tokenize_line("            first_ascii_word(").collect();
        let pairs = raw_lcs_pairs_with_lookahead(&a_sub, &b_sub, Some("text"), Some("text"));
        // Must match the SECOND "first_ascii_word" (the function call) and the
        // trailing "(", NOT the variable-binding occurrence.
        let a_matched: Vec<usize> = {
            let mut v: Vec<usize> = pairs.keys().copied().collect();
            v.sort();
            v
        };
        assert_eq!(
            a_matched,
            vec![11, 12, 13, 14, 15, 16],
            "must match the function-call occurrence (a[11..15]) + '(', not the \
             variable binding (a[3..7]); got {a_matched:?}"
        );
    }

    #[test]
    fn test_lcs_preserves_intact_parentheses_over_subsequent_identical_delimiter() {
        let old_line = "if !run.is_empty() && !moved_dels.contains(&run[0]) {";
        let new_line = "if !run.is_empty() {";
        let ot: Vec<&str> = tokenize_line(old_line).collect();
        let nt: Vec<&str> = tokenize_line(new_line).collect();
        let pairs = raw_lcs_pairs(&ot, &nt);
        // In ot, token 7 is ')' from 'is_empty()' and token 21 is ')' from
        // 'contains(&run[0])'. In nt, token 7 is ')' from 'is_empty()'.
        // The LCS must pair nt[7] with ot[7], not ot[21].
        assert_eq!(
            pairs.get(&7),
            Some(&7),
            "closing paren of is_empty() must pair with intact paren, not distant delimiter"
        );
        let spans = crate::lcs::word_spans(old_line, new_line);
        assert_eq!(spans.add.len(), 0, "no added spans");
        assert_eq!(spans.del.len(), 1, "one contiguous deletion span");
        assert_eq!(
            crate::lcs::char_slice(old_line, spans.del[0].0, spans.del[0].1),
            "&& !moved_dels.contains(&run[0]) "
        );
    }

    #[test]
    fn test_lcs_preserves_contiguous_chained_method_calls() {
        let old_line = "builder.set_timeout(10).set_retries(3).build();";
        let new_line = "builder.set_retries(3).build();";
        let ot: Vec<&str> = tokenize_line(old_line).collect();
        let nt: Vec<&str> = tokenize_line(new_line).collect();
        let pairs = raw_lcs_pairs(&ot, &nt);
        // In ot: 0: builder, 1: ., 2: set, 3: _, 4: timeout, 5: (, 6: 10, 7: ),
        // 8: ., 9: set, 10: _, 11: retries ... In nt: 0: builder, 1: ., 2: set,
        // 3: _, 4: retries, 5: (, 6: 3, 7: ), 8: ., 9: build ... set_retries in
        // old_line (tokens 9..=11) should pair with set_retries in new_line
        // (tokens 2..=4).
        assert_eq!(
            pairs.get(&9),
            Some(&2),
            "set in set_retries pairs correctly"
        );
        assert_eq!(
            pairs.get(&11),
            Some(&4),
            "retries in set_retries pairs correctly"
        );
        let spans = crate::lcs::word_spans(old_line, new_line);
        assert_eq!(spans.add.len(), 0, "no added spans");
        assert_eq!(spans.del.len(), 1, "deletion must cover .set_timeout(10)");
        assert_eq!(
            crate::lcs::char_slice(old_line, spans.del[0].0, spans.del[0].1),
            ".set_timeout(10)"
        );
    }

    #[test]
    fn test_lcs_tie_breaker_skips_in_b_for_longer_affinity() {
        let a_tokens = vec!["target", "tail", "tail", "tail", "tail", "tail"];
        let mut b_tokens = vec!["target"];
        b_tokens.extend(["filler"; 5]);
        b_tokens.push("target");
        b_tokens.extend(["tail"; 5]);

        let pairs = raw_lcs_pairs(&a_tokens, &b_tokens);
        assert_eq!(pairs.get(&0), Some(&6));
    }

    #[test]
    fn test_unweighted_lcs_fragments_unknown_extension_dot() {
        let a = ["foo", ".", "custom1"];
        let b = ["bar", ".", "custom2"];
        let pairs = raw_lcs_pairs(&a, &b);
        // In current code, because "custom1" is not in the hardcoded table of
        // 40 extensions, raw_lcs_pairs fragments the edit and matches the lone
        // dot! Under Gotoh affine gap scoring, this isolated dot will be
        // cleanly rejected.
        assert!(
            pairs.is_empty(),
            "Expected wholesale replacement without matching isolated dot between unknown extensions, got: {pairs:?}"
        );
    }

    #[test]
    fn test_leading_whitespace_does_not_match_internal_whitespace() {
        let a = ["    ", "foo"];
        let b = ["bar", "    ", "foo"];
        let pairs = raw_lcs_pairs(&a, &b);
        assert_eq!(
            pairs.get(&0),
            None,
            "Leading indentation must not match internal formatting whitespace: {pairs:?}"
        );
    }

    #[test]
    fn test_trailing_whitespace_does_not_match_leading_whitespace() {
        let a = ["foo", "   "];
        let b = ["   ", "foo"];
        let pairs = raw_lcs_pairs(&a, &b);
        assert_eq!(
            pairs.get(&1),
            None,
            "Trailing whitespace must not match leading indentation: {pairs:?}"
        );
    }

    #[test]
    fn test_scratch_arena_equivalence_and_reuse() {
        let a1 = ["alpha", "beta", "gamma", "delta"];
        let b1 = ["alpha", "gamma", "delta", "epsilon"];
        let p1 = raw_lcs_pairs(&a1, &b1);

        // Call with different sizes to exercise resize and dirty buffer
        // overwrite
        let a2 = ["x", "y"];
        let b2 = ["x", "z", "y"];
        let p2 = raw_lcs_pairs(&a2, &b2);

        let p1_repeat = raw_lcs_pairs(&a1, &b1);
        assert_eq!(p1, p1_repeat);

        let p2_repeat = raw_lcs_pairs(&a2, &b2);
        assert_eq!(p2, p2_repeat);
    }
}
