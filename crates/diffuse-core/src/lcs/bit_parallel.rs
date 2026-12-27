//! Bit-Parallel LCS (Myers 1999 / Hyyrö 2004 / Crochemore et al. 2001)
//!
//! Word-level parallel dynamic programming for sequence alignment.
//! Represents the DP matrix state as bit-vectors in CPU registers,
//! achieving $O(N \cdot \lceil M / W \rceil)$ throughput with zero heap
//! allocations.

pub mod fixed;
pub mod ladder;
pub mod pattern;
pub mod word;

pub use fixed::{BitVector, SuffixPatternFixed};
pub use pattern::{
    SuffixPattern, bit_parallel_suffix_matched_chars, bit_parallel_suffix_matched_chars_scratch,
};
pub use word::{
    BIT_PARALLEL_WORD_SIZE, SuffixPattern64, bit_parallel_lcs_len_64, bit_parallel_lcs_len_128,
    bit_parallel_matched_chars, bit_parallel_matched_chars_64, bit_parallel_matched_chars_128,
    bit_parallel_suffix_matched_chars_64, bit_parallel_suffix_matched_chars_64_scratch,
    bit_parallel_suffix_matched_chars_128,
};

#[cfg(test)]
pub(super) fn scalar_suffix_matched_chars_ref(
    a: &[u32],
    b: &[u32],
    id_ws: &[bool],
    id_alnum: &[bool],
    b_token_chars: &[usize],
) -> usize {
    let n = a.len();
    let m = b.len();
    if n == 0 || m == 0 {
        return 0;
    }
    let stride = m + 1;
    let mut dp = vec![0u32; (n + 1) * stride];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i * stride + j] = if a[i] == b[j] {
                dp[(i + 1) * stride + (j + 1)] + 1
            } else {
                dp[(i + 1) * stride + j].max(dp[i * stride + (j + 1)])
            };
        }
    }
    if dp[0] == 0 {
        return 0;
    }
    let mut matched = 0usize;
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
                && dp[i * stride + j + 1] == dp[i * stride + j]
                && (j + 1..m)
                    .any(|k| b[k] == a[i] && dp[(i + 1) * stride + k + 1] + 1 == dp[i * stride + j])
            {
                j += 1;
                continue;
            }
            matched += b_token_chars[j];
            i += 1;
            j += 1;
            in_add_run = false;
        } else if dp[(i + 1) * stride + j] > dp[i * stride + j + 1] {
            i += 1;
        } else if dp[(i + 1) * stride + j] < dp[i * stride + j + 1] {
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
        } else if !b[j + 1..].contains(&a[i])
            || (!id_alnum[a[i] as usize] && id_alnum[b[j] as usize])
        {
            i += 1;
        } else {
            j += 1;
            in_add_run = true;
        }
    }
    matched
}
