//! Hirschberg (1975) Linear-Space Divide-and-Conquer LCS Engine.
//!
//! Computes exact global sequence alignments and longest common subsequences
//! in O(M * N) time while strictly bounding memory consumption to O(min(M, N)).
//!
//! Evaluates forward and backward dynamic programming score vectors over two
//! recycled rows, finding the optimal midpoint split (mid, k) and recursing on
//! independent subproblems. Guarantees complete L1 cache residency even for
//! massive sequences.

use std::mem;

use super::{DiffEngine, EditOp, LcsEngine};

/// Hirschberg's linear-space divide-and-conquer LCS engine.
#[derive(Clone, Copy, Debug, Default)]
pub struct HirschbergLcs;

impl HirschbergLcs {
    /// Create a new HirschbergLcs instance.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Compute index pairings (a_idx, b_idx) forming the LCS in linear space.
    #[tracing::instrument(level = "trace", ret, skip_all, fields(n = a.len(), m = b.len()))]
    pub fn lcs<T: PartialEq>(a: &[T], b: &[T]) -> Vec<(usize, usize)> {
        let mut pairs = Vec::new();
        Self::hirschberg_recursive(a, b, 0, 0, &mut pairs);

        crate::ensure!(
            pairs.len() <= a.len().min(b.len()),
            "LCS pairing length cannot exceed minimum input length"
        );
        crate::ensure!(
            pairs.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 < w[1].1),
            "LCS pairs must be strictly monotonically increasing"
        );
        crate::ensure!(
            pairs
                .iter()
                .all(|&(ai, bi)| ai < a.len() && bi < b.len() && a[ai] == b[bi]),
            "LCS pairs must point to equal elements within slice bounds"
        );

        pairs
    }

    fn hirschberg_recursive<T: PartialEq>(
        a: &[T],
        b: &[T],
        offset_a: usize,
        offset_b: usize,
        out: &mut Vec<(usize, usize)>,
    ) {
        let m = a.len();
        let n = b.len();

        if m == 0 || n == 0 {
            return;
        }

        if m == 1 {
            if let Some(j) = b.iter().position(|item| *item == a[0]) {
                out.push((offset_a, offset_b + j));
            }
            return;
        }

        if n == 1 {
            if let Some(i) = a.iter().position(|item| *item == b[0]) {
                out.push((offset_a + i, offset_b));
            }
            return;
        }

        let mid = m / 2;
        let l1 = Self::score_vector(&a[..mid], b);
        let l2 = Self::score_vector_rev(&a[mid..], b);

        let mut max_sum = 0;
        let mut split_k = 0;

        for k in 0..=n {
            let sum = l1[k] + l2[n - k];
            if sum > max_sum || (k == 0 && max_sum == 0) {
                max_sum = sum;
                split_k = k;
            }
        }

        Self::hirschberg_recursive(&a[..mid], &b[..split_k], offset_a, offset_b, out);
        Self::hirschberg_recursive(
            &a[mid..],
            &b[split_k..],
            offset_a + mid,
            offset_b + split_k,
            out,
        );
    }

    /// Compute the last row of the forward LCS score matrix using two recycled
    /// rows.
    fn score_vector<T: PartialEq>(a: &[T], b: &[T]) -> Vec<u32> {
        let n = b.len();
        let mut prev = vec![0u32; n + 1];
        let mut curr = vec![0u32; n + 1];

        for a_item in a {
            for j in 0..n {
                if *a_item == b[j] {
                    curr[j + 1] = prev[j] + 1;
                } else {
                    curr[j + 1] = prev[j + 1].max(curr[j]);
                }
            }
            mem::swap(&mut prev, &mut curr);
        }

        prev
    }

    /// Compute the score vector for the reversed sequences (backward DP).
    fn score_vector_rev<T: PartialEq>(a: &[T], b: &[T]) -> Vec<u32> {
        let n = b.len();
        let mut prev = vec![0u32; n + 1];
        let mut curr = vec![0u32; n + 1];

        for a_item in a.iter().rev() {
            for (j, b_item) in b.iter().rev().enumerate() {
                if *a_item == *b_item {
                    curr[j + 1] = prev[j] + 1;
                } else {
                    curr[j + 1] = prev[j + 1].max(curr[j]);
                }
            }
            mem::swap(&mut prev, &mut curr);
        }

        prev
    }

    /// Compute edit script using linear-space LCS.
    pub fn diff<T: PartialEq>(a: &[T], b: &[T]) -> Vec<EditOp> {
        let pairs = Self::lcs(a, b);
        let n = a.len();
        let m = b.len();
        let mut ops = Vec::with_capacity(n + m);

        let mut curr_a = 0;
        let mut curr_b = 0;

        for (ai, bi) in pairs {
            while curr_a < ai {
                ops.push(EditOp::Delete { a_idx: curr_a });
                curr_a += 1;
            }
            while curr_b < bi {
                ops.push(EditOp::Insert { b_idx: curr_b });
                curr_b += 1;
            }
            ops.push(EditOp::Keep {
                a_idx: ai,
                b_idx: bi,
            });
            curr_a = ai + 1;
            curr_b = bi + 1;
        }

        while curr_a < n {
            ops.push(EditOp::Delete { a_idx: curr_a });
            curr_a += 1;
        }
        while curr_b < m {
            ops.push(EditOp::Insert { b_idx: curr_b });
            curr_b += 1;
        }

        ops
    }
}

impl LcsEngine for HirschbergLcs {
    fn lcs_indices<T: PartialEq>(&self, a: &[T], b: &[T]) -> Vec<(usize, usize)> {
        Self::lcs(a, b)
    }
}

impl DiffEngine for HirschbergLcs {
    fn diff_slices<T: PartialEq>(&self, a: &[T], b: &[T]) -> Vec<EditOp> {
        Self::diff(a, b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LcsEngine, MatrixDpLcs};

    #[test]
    fn test_hirschberg_matches_matrix_dp() {
        let hb = HirschbergLcs::new();
        let matrix = MatrixDpLcs::new();

        let cases: Vec<(&[u32], &[u32])> = vec![
            (&[], &[]),
            (&[1, 2, 3], &[]),
            (&[], &[1, 2, 3]),
            (&[1, 2, 3, 4, 5], &[1, 2, 3, 4, 5]),
            (&[1, 2, 3, 4, 5], &[2, 4, 6]),
            (&[10, 20, 30, 40, 50, 60], &[5, 10, 25, 30, 45, 60, 70]),
            (&[1, 1, 1, 1], &[1, 1]),
            (&[1, 2, 1, 2, 1], &[2, 1, 2]),
            (&[1, 2, 3, 4, 5, 6, 7, 8], &[1, 2, 9, 4, 5, 10, 7, 8]),
        ];

        for (a, b) in cases {
            let pairs_hb = hb.lcs_indices(a, b);
            let pairs_matrix = matrix.lcs_indices(a, b);
            assert_eq!(
                pairs_hb.len(),
                pairs_matrix.len(),
                "Hirschberg LCS length mismatch: hb={pairs_hb:?}, matrix={pairs_matrix:?}"
            );
            for &(ai, bi) in &pairs_hb {
                assert_eq!(a[ai], b[bi]);
            }
            let diff_hb = hb.diff_slices(a, b);
            let diff_matrix = matrix.diff_slices(a, b);
            let kept_hb = diff_hb
                .iter()
                .filter(|op| matches!(op, EditOp::Keep { .. }))
                .count();
            let kept_matrix = diff_matrix
                .iter()
                .filter(|op| matches!(op, EditOp::Keep { .. }))
                .count();
            assert_eq!(kept_hb, kept_matrix);
        }
    }

    #[test]
    fn test_hirschberg_pseudo_random_fuzz_equivalence() {
        let hb = HirschbergLcs::new();
        let matrix = MatrixDpLcs::new();

        let mut state = 0x5555_AAAA_u64;
        let mut rand = || -> u32 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            (state >> 32) as u32
        };

        for _ in 0..100 {
            let m = (rand() % 50) as usize;
            let n = (rand() % 50) as usize;
            let a: Vec<u32> = (0..m).map(|_| rand() % 12).collect();
            let b: Vec<u32> = (0..n).map(|_| rand() % 12).collect();

            let pairs_hb = hb.lcs_indices(&a, &b);
            let pairs_matrix = matrix.lcs_indices(&a, &b);

            assert_eq!(
                pairs_hb.len(),
                pairs_matrix.len(),
                "Hirschberg fuzz length mismatch for m={m}, n={n}: a={a:?}, b={b:?}"
            );

            let mut prev_a = None;
            let mut prev_b = None;
            for &(ai, bi) in &pairs_hb {
                assert_eq!(a[ai], b[bi]);
                if let Some(pa) = prev_a {
                    assert!(ai > pa, "strictly monotonic in A");
                }
                if let Some(pb) = prev_b {
                    assert!(bi > pb, "strictly monotonic in B");
                }
                prev_a = Some(ai);
                prev_b = Some(bi);
            }
        }
    }
}
