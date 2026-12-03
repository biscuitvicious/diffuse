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

/// Precomputed Dyck depth and enclosing container slices for both sides of a
/// DP interval.
pub(crate) type PrecomputedDyck<'a> = (&'a [u16], &'a [u16], &'a [u8], &'a [u8]);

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
/// optional precomputed Dyck state.
#[allow(clippy::too_many_arguments)]
pub(crate) fn raw_lcs_pairs_into_with_dyck(
    a: &[&str],
    b: &[&str],
    prev_a: &[&str],
    prev_b: &[&str],
    next_a: Option<&str>,
    next_b: Option<&str>,
    precomputed_dyck: Option<PrecomputedDyck<'_>>,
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
            precomputed_dyck,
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
    precomputed_dyck: Option<PrecomputedDyck<'_>>,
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
    arena.intern_pair(a, b);

    let (depth_a, depth_b, container_a, container_b) = if let Some(s) = slots {
        s.depths_and_containers(n, m)
    } else if let Some(d) = precomputed_dyck {
        d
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
        for j in 0..m {
            if is_subword_token(b[j]) {
                let (lb, rb) = subword_neighbor_flags(b, j, j > 0, j + 1 < m);
                let next_sw = j + 1 < m && are_contiguous_subwords(b[j], b[j + 1]);
                b_flags[j] = (lb as u8) | ((rb as u8) << 1) | ((next_sw as u8) << 2);
            } else {
                b_flags[j] = 0;
            }
        }
    }

    let ids_a = &arena.ids_a[..n];
    let ids_b = &arena.ids_b[..m];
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
            subword_neighbor_flags(a, i, i > 0, i + 1 < n)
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
                (b_flags[j] & 4) != 0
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
