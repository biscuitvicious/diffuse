//! Generic Skyline Matrix (Variable-Band Profile Storage) and Adaptive
//! Wavefront Corridor Builder.
//!
//! # Mathematical Foundation
//! In sequence differencing and dynamic programming, standard rectangular
//! $O(M \times N)$ matrices require prohibitive memory when aligning large
//! changesets. This module implements **Profile / Skyline Storage**
//! (Jennings, 1966), where each row $i \in [0 \dots M]$ stores only its active
//! column corridor $[j_{\min}(i) \dots j_{\max}(i)]$ contiguously in a single
//! flat allocation.
//!
//! Paired with **Adaptive Banded DP** (Chao et al., 1992) and **Wavefront
//! Alignment** principles (Marco-Sola et al., 2021), the corridor dynamically
//! tracks the expected trajectory $j = \lfloor i \cdot N / M \rfloor$,
//! stretching locally where changes diverge and contracting along clean
//! matches.

use std::ops::RangeInclusive;

/// Metadata for a single row in the skyline envelope.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SkylineRow {
    /// Leftmost valid column index for this row ($j_{\min}$).
    pub start: usize,
    /// Rightmost valid column index for this row ($j_{\max}$, inclusive).
    pub end: usize,
    /// Starting offset in the contiguous cell storage buffer.
    pub offset: usize,
}

/// A cache-optimized, variable-bandwidth dynamic programming matrix.
///
/// Cells within the active envelope are stored contiguously in a single vector.
/// Accessing $(i, j)$ resolves in $O(1)$ arithmetic with zero heap or hashing
/// overhead. Any cell coordinates outside the active envelope return `None`.
#[derive(Clone, Debug, Default)]
pub struct SkylineMatrix<T> {
    rows: Vec<SkylineRow>,
    cells: Vec<T>,
    m: usize,
    n: usize,
}

impl<T> SkylineMatrix<T> {
    /// Creates an empty matrix with no pre-allocated envelope.
    #[must_use]
    pub const fn new_empty() -> Self {
        Self {
            rows: Vec::new(),
            cells: Vec::new(),
            m: 0,
            n: 0,
        }
    }

    /// Number of rows ($M$). Valid row indices are in `0..=M`.
    #[must_use]
    #[inline(always)]
    pub fn m(&self) -> usize {
        self.m
    }

    /// Number of columns ($N$). Valid column indices are in `0..=N`.
    #[must_use]
    #[inline(always)]
    pub fn n(&self) -> usize {
        self.n
    }

    /// Total number of cells allocated across all rows within the envelope.
    #[must_use]
    #[inline(always)]
    pub fn cell_count(&self) -> usize {
        self.cells.len()
    }

    /// Checks if coordinate $(i, j)$ is within the active skyline envelope.
    #[must_use]
    #[inline(always)]
    pub fn is_in_envelope(&self, i: usize, j: usize) -> bool {
        if i > self.m {
            return false;
        }
        let row = self.rows[i];
        j >= row.start && j <= row.end
    }

    /// Returns the active column range $[j_{\min} \dots j_{\max}]$ for row $i$.
    ///
    /// # Panics
    /// Panics if $i > M$.
    #[must_use]
    #[inline(always)]
    pub fn row_range(&self, i: usize) -> RangeInclusive<usize> {
        let row = self.rows[i];
        row.start..=row.end
    }

    /// Direct $O(1)$ read of cell $(i, j)$.
    ///
    /// Returns `None` if $(i, j)$ is outside the active skyline envelope.
    #[must_use]
    #[inline(always)]
    pub fn get(&self, i: usize, j: usize) -> Option<&T> {
        if i > self.m {
            return None;
        }
        let row = self.rows[i];
        if j >= row.start && j <= row.end {
            Some(&self.cells[row.offset + (j - row.start)])
        } else {
            None
        }
    }

    /// Direct $O(1)$ mutable access to cell $(i, j)$.
    ///
    /// Returns `None` if $(i, j)$ is outside the active skyline envelope.
    #[must_use]
    #[inline(always)]
    pub fn get_mut(&mut self, i: usize, j: usize) -> Option<&mut T> {
        if i > self.m {
            return None;
        }
        let row = self.rows[i];
        if j >= row.start && j <= row.end {
            let idx = row.offset + (j - row.start);
            Some(&mut self.cells[idx])
        } else {
            None
        }
    }
}

impl<T: Clone> SkylineMatrix<T> {
    /// Constructs a new `SkylineMatrix` initialized with the given per-row
    /// bounds and default cell value.
    ///
    /// # Arguments
    /// * `m` - Sequence A length (rows $0 \dots M$).
    /// * `n` - Sequence B length (columns $0 \dots N$).
    /// * `bounds` - Slice of length $M + 1$, where `bounds[i] = (start_j,
    ///   end_j)`.
    /// * `default_val` - Value used to populate every cell in the envelope.
    #[must_use]
    pub fn new_with_envelope(
        m: usize,
        n: usize,
        bounds: &[(usize, usize)],
        default_val: T,
    ) -> Self {
        let mut matrix = Self::new_empty();
        matrix.init_envelope(m, n, bounds, default_val);
        matrix
    }

    /// Re-initializes this matrix with a new envelope, reusing existing vector
    /// capacities to avoid heap allocations.
    pub fn init_envelope(&mut self, m: usize, n: usize, bounds: &[(usize, usize)], default_val: T) {
        self.m = m;
        self.n = n;
        self.rows.clear();
        self.rows.reserve(m + 1);

        let mut offset = 0;
        for &(start, end) in bounds.iter().take(m + 1) {
            let clamped_start = start.min(n);
            let clamped_end = end.min(n).max(clamped_start);
            let len = clamped_end - clamped_start + 1;
            self.rows.push(SkylineRow {
                start: clamped_start,
                end: clamped_end,
                offset,
            });
            offset += len;
        }

        self.cells.clear();
        self.cells.resize(offset, default_val);
    }
}

/// Computed envelope bounds representing active column ranges for each row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdaptiveEnvelope {
    /// Active $(j_{\min}, j_{\max})$ column bounds for each row $i \in [0 \dots
    /// M]$.
    pub bounds: Vec<(usize, usize)>,
    /// Total number of active cells across all rows.
    pub total_cells: usize,
}

/// Builder for computing adaptive wavefront corridor envelopes.
#[derive(Clone, Copy, Debug)]
pub struct AdaptiveEnvelopeBuilder {
    m: usize,
    n: usize,
    bandwidth_min: usize,
    bandwidth_slack: usize,
    budget: usize,
}

impl AdaptiveEnvelopeBuilder {
    /// Create a new envelope builder for a grid of size $(M + 1) \times (N +
    /// 1)$.
    #[must_use]
    pub const fn new(m: usize, n: usize) -> Self {
        Self {
            m,
            n,
            bandwidth_min: 64,
            bandwidth_slack: 32,
            budget: 10_000_000,
        }
    }

    /// Set the minimum corridor half-bandwidth ($K_{\min}$). Default: 64.
    #[must_use]
    pub const fn with_bandwidth_min(mut self, min: usize) -> Self {
        self.bandwidth_min = min;
        self
    }

    /// Set the asymmetric bandwidth slack added to $|M - N|$. Default: 32.
    #[must_use]
    pub const fn with_bandwidth_slack(mut self, slack: usize) -> Self {
        self.bandwidth_slack = slack;
        self
    }

    /// Set the maximum cell budget ceiling. Default: 10,000,000.
    #[must_use]
    pub const fn with_budget(mut self, budget: usize) -> Self {
        self.budget = budget;
        self
    }

    /// Build the adaptive envelope corridor.
    #[must_use]
    pub fn build(self) -> AdaptiveEnvelope {
        let m = self.m;
        let n = self.n;

        // If the full rectangular matrix fits within budget and bandwidth
        // covers it:
        let full_cells = (m + 1).saturating_mul(n + 1);
        let delta = (m as isize - n as isize).unsigned_abs();
        let desired_k = self.bandwidth_min.max(delta + self.bandwidth_slack);

        if full_cells <= self.budget && desired_k >= m.max(n) {
            let bounds = vec![(0, n); m + 1];
            return AdaptiveEnvelope {
                bounds,
                total_cells: full_cells,
            };
        }

        // Otherwise, construct a diagonal corridor centered on expected slope j
        // = i * N / M.
        let mut k = desired_k;
        let mut envelope = Self::compute_corridor(m, n, k);

        // If total cells exceed the budget, adaptively clamp K down to a
        // minimum of 4.
        if envelope.total_cells > self.budget {
            let safe_k = self.budget.saturating_sub(m + 1) / (2 * (m + 1).max(1));
            if safe_k >= 4 {
                k = k.min(safe_k);
                envelope = Self::compute_corridor(m, n, k);
            }
        }

        envelope
    }

    fn compute_corridor(m: usize, n: usize, k: usize) -> AdaptiveEnvelope {
        let mut bounds = Vec::with_capacity(m + 1);
        let mut total_cells = 0;

        for i in 0..=m {
            let expected_j = if m == 0 {
                0
            } else {
                (i * n).checked_div(m).unwrap_or(0)
            };

            let start_j = expected_j.saturating_sub(k);
            let end_j = (expected_j + k).min(n);

            bounds.push((start_j, end_j));
            total_cells += end_j - start_j + 1;
        }

        AdaptiveEnvelope {
            bounds,
            total_cells,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_skyline_matrix_rectangular_full_coverage() {
        let m = 3;
        let n = 4;
        let bounds = vec![(0, n); m + 1];
        let mut matrix = SkylineMatrix::new_with_envelope(m, n, &bounds, -1i32);

        assert_eq!(matrix.m(), m);
        assert_eq!(matrix.n(), n);
        assert_eq!(matrix.cell_count(), (m + 1) * (n + 1));

        // Initially all default values
        for i in 0..=m {
            assert_eq!(matrix.row_range(i), 0..=n);
            for j in 0..=n {
                assert_eq!(matrix.get(i, j), Some(&-1));
            }
        }

        // Out-of-bounds coordinates return None
        assert_eq!(matrix.get(m + 1, 0), None);
        assert_eq!(matrix.get(0, n + 1), None);

        // Mutation works as expected
        *matrix.get_mut(1, 2).unwrap() = 42;
        assert_eq!(matrix.get(1, 2), Some(&42));
        assert_eq!(matrix.get(1, 1), Some(&-1));
    }

    #[test]
    fn test_skyline_matrix_banded_diagonal() {
        // 5x5 matrix with bandwidth K=1 (diagonal i-1..=i+1)
        let m = 4;
        let n = 4;
        let bounds = vec![
            (0, 1), // row 0: j in 0..=1
            (0, 2), // row 1: j in 0..=2
            (1, 3), // row 2: j in 1..=3
            (2, 4), // row 3: j in 2..=4
            (3, 4), // row 4: j in 3..=4
        ];
        let mut matrix = SkylineMatrix::new_with_envelope(m, n, &bounds, 0u32);

        assert_eq!(matrix.cell_count(), 2 + 3 + 3 + 3 + 2); // 13 cells instead of 25

        // In-corridor cells are accessible
        assert!(matrix.is_in_envelope(0, 0));
        assert!(matrix.is_in_envelope(0, 1));
        assert!(matrix.is_in_envelope(2, 2));
        assert!(matrix.is_in_envelope(4, 4));

        // Outside-corridor cells return None
        assert_eq!(matrix.get(0, 2), None);
        assert_eq!(matrix.get(2, 0), None);
        assert_eq!(matrix.get(4, 0), None);
        assert!(!matrix.is_in_envelope(4, 2));

        // Can mutate inside corridor
        *matrix.get_mut(2, 3).unwrap() = 100;
        assert_eq!(matrix.get(2, 3), Some(&100));
    }

    #[test]
    fn test_skyline_matrix_reuse_with_init_envelope() {
        let mut matrix = SkylineMatrix::new_empty();
        assert_eq!(matrix.cell_count(), 0);

        let bounds1 = vec![(0, 2), (0, 2)];
        matrix.init_envelope(1, 2, &bounds1, 10);
        assert_eq!(matrix.cell_count(), 6);
        assert_eq!(matrix.get(0, 1), Some(&10));

        // Reuse with a different envelope
        let bounds2 = vec![(0, 1), (1, 2), (2, 2)];
        matrix.init_envelope(2, 2, &bounds2, 20);
        assert_eq!(matrix.cell_count(), 5);
        assert_eq!(matrix.get(0, 0), Some(&20));
        assert_eq!(matrix.get(0, 2), None);
        assert_eq!(matrix.get(1, 1), Some(&20));
        assert_eq!(matrix.get(2, 2), Some(&20));
    }

    #[test]
    fn test_adaptive_envelope_builder_small_cluster_full_coverage() {
        let m = 10;
        let n = 10;
        let envelope = AdaptiveEnvelopeBuilder::new(m, n)
            .with_bandwidth_min(64)
            .with_bandwidth_slack(32)
            .with_budget(10_000)
            .build();

        // Since m, n <= bandwidth_min, it covers the entire (m+1)*(n+1) grid
        assert_eq!(envelope.total_cells, (m + 1) * (n + 1));
        for (start, end) in envelope.bounds {
            assert_eq!(start, 0);
            assert_eq!(end, n);
        }
    }

    #[test]
    fn test_adaptive_envelope_builder_large_equal_replacement() {
        let m = 1000;
        let n = 1000;
        let envelope = AdaptiveEnvelopeBuilder::new(m, n)
            .with_bandwidth_min(32)
            .with_bandwidth_slack(16)
            .with_budget(1_000_000)
            .build();

        // Corridor of K=32 around diagonal i == j
        // Start of row 0 must be 0, end of row m must be n
        assert_eq!(envelope.bounds[0].0, 0);
        assert_eq!(envelope.bounds[0].1, 32);
        assert_eq!(envelope.bounds[m].1, n);

        // Total cells must be O(K * m), far below m * n (1,000,000)
        assert!(envelope.total_cells < (m + 1) * 66);
        assert!(envelope.total_cells > (m + 1) * 32);
    }

    #[test]
    fn test_adaptive_envelope_builder_asymmetric_burst() {
        let m = 20;
        let n = 100;
        let envelope = AdaptiveEnvelopeBuilder::new(m, n)
            .with_bandwidth_min(32)
            .with_bandwidth_slack(16)
            .with_budget(100_000)
            .build();

        // Delta = 80, so K >= 80 + 16 = 96
        // Corridor start at (0, 0) and end at (20, 100)
        assert_eq!(envelope.bounds[0].0, 0);
        assert_eq!(envelope.bounds[m].1, n);
        assert!(envelope.total_cells <= 100_000);
    }

    #[test]
    fn test_adaptive_envelope_builder_budget_clamping() {
        let m = 500;
        let n = 500;
        // Tight budget of 5000 cells for 501 rows (clamps from K=64 to K=4)
        let envelope = AdaptiveEnvelopeBuilder::new(m, n)
            .with_bandwidth_min(64)
            .with_bandwidth_slack(32)
            .with_budget(5000)
            .build();

        assert!(envelope.total_cells <= 5000);
        assert_eq!(envelope.bounds[0].0, 0);
        assert_eq!(envelope.bounds[m].1, n);
    }

    #[test]
    fn test_skyline_matrix_zero_dimension_and_boundaries() {
        // M = 0, N = 0
        let bounds = vec![(0, 0)];
        let mut matrix = SkylineMatrix::new_with_envelope(0, 0, &bounds, 7);
        assert_eq!(matrix.cell_count(), 1);
        assert_eq!(matrix.get(0, 0), Some(&7));
        assert_eq!(matrix.get(0, 1), None);
        assert_eq!(matrix.get(1, 0), None);
        assert!(!matrix.is_in_envelope(1, 0));
        assert_eq!(matrix.get_mut(1, 0), None);
        *matrix.get_mut(0, 0).unwrap() = 8;
        assert_eq!(matrix.get(0, 0), Some(&8));

        // M = 0, N = 5 (pure addition cluster)
        let env_add = AdaptiveEnvelopeBuilder::new(0, 5).build();
        assert_eq!(env_add.bounds.len(), 1);
        assert_eq!(env_add.bounds[0], (0, 5));

        // M = 5, N = 0 (pure deletion cluster)
        let env_del = AdaptiveEnvelopeBuilder::new(5, 0).build();
        assert_eq!(env_del.bounds.len(), 6);
        for b in env_del.bounds {
            assert_eq!(b, (0, 0));
        }
    }
}
