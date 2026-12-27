//! diffuse-algo — Renderer-agnostic, zero-I/O foundational algorithms and data
//! structures.
//!
//! # Strict Architectural Separation
//! All algorithms in this crate operate strictly on generic sequences (`&[T]
//! where T: PartialEq`, `&[u8]`, or string slices). They have **zero
//! dependency** on diffuse ASTs, hunks, rows, terminal colors, notes, or wire
//! representations.
//!
//! Higher-level diffuse components interact with algorithms exclusively through
//! these generic trait boundaries (`LcsEngine`, `DiffEngine`, `PrefixMatcher`).

use std::collections::HashMap;

pub mod affine_gap;
pub mod bipartite_matching;
pub mod bit_parallel;
pub mod block_dp;
pub mod bounded_dp;
#[macro_use]
pub mod dbc;
pub mod dyck;
pub mod entropy;
pub mod hirschberg;
pub mod hunt_szymanski;
pub mod interner;
pub mod interval_tree;
pub mod landmarks;
pub mod lcs;
pub mod myers_ond;
pub mod prefix_dfa;
pub mod skyline;
pub mod tape;

pub use bipartite_matching as bipartite;

pub use affine_gap::{
    AffineAlignmentSteps, AffineGapPenalties, AffineGapWorkspace, DiffuseAffineExt, align_affine,
};
pub use bipartite_matching::{
    BipartiteMatcher, HunkGridNeighborhood, PositionedItem, RelocationMatch, RelocationMatches,
    SpatialNeighborhood, greedy_multiset_match,
};
pub use bit_parallel::BitParallelLcs;
pub use block_dp::{
    BlockDpWorkspace, BlockTransition, BlockTransitionEvaluator, BlockTransitionsIter,
};
pub use bounded_dp::BoundedDpLcs;
pub use dyck::{
    DelimiterCategory, DelimiterClassifier, DiffuseDyckExt, DyckBalanced, SmallStack,
    UniversalDelimiterClassifier, compute_delimiter_partners, compute_delimiter_partners_into,
    terminal_dyck_stack, track_depths_and_enclosing_into, track_enclosing_containers,
    track_enclosing_containers_into, track_nesting_depths_into, track_nesting_depths_with_prev,
    track_surrounding_containers, track_surrounding_containers_into, trim_balanced_boundaries,
};
pub use entropy::{DiffuseEntropyExt, EntropyFiltered, FrequencyRanker};
pub use hirschberg::HirschbergLcs;
pub use hunt_szymanski::HuntSzymanskiLcs;
pub use interner::{SymbolId, SymbolTable};
pub use interval_tree::{AugmentedIntervalTree, IntervalNode};
pub use landmarks::{
    DiffuseSequenceExt, Landmarks, MatchInterval, find_monotonic_chain, find_monotonic_mums,
    find_mums, find_unique_anchors,
};
pub use myers_ond::MyersOnD;
pub use prefix_dfa::PrefixDfa;
pub use skyline::{AdaptiveEnvelope, AdaptiveEnvelopeBuilder, SkylineMatrix, SkylineRow};
pub use tape::{ChunkProjector, Tape, TapeChunk, TapeProjection};

/// An elementary edit operation between two generic sequences.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EditOp {
    /// An item present in both sequences at `(a_idx, b_idx)`.
    Keep { a_idx: usize, b_idx: usize },
    /// An item inserted from sequence B at `b_idx`.
    Insert { b_idx: usize },
    /// An item deleted from sequence A at `a_idx`.
    Delete { a_idx: usize },
}

/// Generic interface for Longest Common Subsequence (LCS) algorithms.
pub trait LcsEngine {
    /// Compute index pairings `(a_idx, b_idx)` forming the longest common
    /// subsequence.
    fn lcs_indices<T: PartialEq>(&self, a: &[T], b: &[T]) -> Vec<(usize, usize)>;
}

/// Generic interface for Sequence Differencing engines.
pub trait DiffEngine {
    /// Compute an optimal sequence of edit operations transforming sequence A
    /// into sequence B.
    fn diff_slices<T: PartialEq>(&self, a: &[T], b: &[T]) -> Vec<EditOp>;
}

/// Generic interface for fast prefix and pattern matching automata.
pub trait PrefixMatcher {
    /// Return the longest matching prefix slice from the dictionary, if any.
    fn longest_matching_prefix<'a>(&self, text: &'a str) -> Option<&'a str>;

    /// Return true if the text begins with any prefix from the dictionary.
    fn has_matching_prefix(&self, text: &str) -> bool {
        self.longest_matching_prefix(text).is_some()
    }
}

/// Standard 2D matrix dynamic programming LCS and Diff engine.
///
/// Serves as the canonical reference implementation and verification oracle.
#[derive(Clone, Copy, Debug, Default)]
pub struct MatrixDpLcs;

impl MatrixDpLcs {
    /// Create a new Matrix DP LCS solver instance.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl LcsEngine for MatrixDpLcs {
    fn lcs_indices<T: PartialEq>(&self, a: &[T], b: &[T]) -> Vec<(usize, usize)> {
        let m = a.len();
        let n = b.len();
        if m == 0 || n == 0 {
            return Vec::new();
        }

        let stride = n + 1;
        let mut dp = vec![0u32; (m + 1) * stride];

        for i in 0..m {
            for j in 0..n {
                if a[i] == b[j] {
                    dp[(i + 1) * stride + (j + 1)] = dp[i * stride + j] + 1;
                } else {
                    let top = dp[i * stride + (j + 1)];
                    let left = dp[(i + 1) * stride + j];
                    dp[(i + 1) * stride + (j + 1)] = top.max(left);
                }
            }
        }

        let mut i = m;
        let mut j = n;
        let mut pairs = Vec::with_capacity(dp[m * stride + n] as usize);

        while i > 0 && j > 0 {
            if a[i - 1] == b[j - 1] {
                pairs.push((i - 1, j - 1));
                i -= 1;
                j -= 1;
            } else if dp[(i - 1) * stride + j] >= dp[i * stride + (j - 1)] {
                i -= 1;
            } else {
                j -= 1;
            }
        }

        pairs.reverse();
        pairs
    }
}

impl DiffEngine for MatrixDpLcs {
    fn diff_slices<T: PartialEq>(&self, a: &[T], b: &[T]) -> Vec<EditOp> {
        let m = a.len();
        let n = b.len();
        let stride = n + 1;
        let mut dp = vec![0u32; (m + 1) * stride];

        for i in 0..m {
            for j in 0..n {
                if a[i] == b[j] {
                    dp[(i + 1) * stride + (j + 1)] = dp[i * stride + j] + 1;
                } else {
                    let top = dp[i * stride + (j + 1)];
                    let left = dp[(i + 1) * stride + j];
                    dp[(i + 1) * stride + (j + 1)] = top.max(left);
                }
            }
        }

        let mut i = m;
        let mut j = n;
        let mut ops = Vec::with_capacity(m + n);

        while i > 0 || j > 0 {
            if i > 0 && j > 0 && a[i - 1] == b[j - 1] {
                ops.push(EditOp::Keep {
                    a_idx: i - 1,
                    b_idx: j - 1,
                });
                i -= 1;
                j -= 1;
            } else if j > 0 && (i == 0 || dp[i * stride + (j - 1)] >= dp[(i - 1) * stride + j]) {
                ops.push(EditOp::Insert { b_idx: j - 1 });
                j -= 1;
            } else if i > 0 {
                ops.push(EditOp::Delete { a_idx: i - 1 });
                i -= 1;
            }
        }

        ops.reverse();
        ops
    }
}

/// Compact Trie-based dictionary prefix matcher.
#[derive(Clone, Debug, Default)]
pub struct TriePrefixMatcher {
    root: TrieNode,
}

#[derive(Clone, Debug, Default)]
struct TrieNode {
    children: HashMap<u8, TrieNode>,
    is_terminal: bool,
    prefix_len: usize,
}

impl TriePrefixMatcher {
    /// Build a prefix matcher from a collection of pattern strings.
    #[must_use]
    pub fn from_patterns<I, S>(patterns: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut root = TrieNode::default();
        for p in patterns {
            let s = p.as_ref();
            if s.is_empty() {
                continue;
            }
            let mut curr = &mut root;
            for &b in s.as_bytes() {
                curr = curr.children.entry(b).or_default();
            }
            curr.is_terminal = true;
            curr.prefix_len = s.len();
        }
        Self { root }
    }
}

impl PrefixMatcher for TriePrefixMatcher {
    fn longest_matching_prefix<'a>(&self, text: &'a str) -> Option<&'a str> {
        let bytes = text.as_bytes();
        let mut curr = &self.root;
        let mut longest = None;

        for (idx, &b) in bytes.iter().enumerate() {
            if let Some(next) = curr.children.get(&b) {
                curr = next;
                if curr.is_terminal {
                    longest = Some(idx + 1);
                }
            } else {
                break;
            }
        }

        longest.map(|len| &text[..len])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, PartialEq, Eq)]
    struct Token {
        id: u32,
        name: &'static str,
    }

    #[test]
    fn test_matrix_dp_lcs_integers() {
        let lcs = MatrixDpLcs::new();
        let a = [10, 20, 30, 40, 50];
        let b = [20, 35, 40, 60];
        let pairs = lcs.lcs_indices(&a, &b);
        assert_eq!(pairs, vec![(1, 0), (3, 2)]);
    }

    #[test]
    fn test_matrix_dp_lcs_strings() {
        let lcs = MatrixDpLcs::new();
        let a = ["the", "quick", "brown", "fox"];
        let b = ["the", "fast", "brown", "dog"];
        let pairs = lcs.lcs_indices(&a, &b);
        assert_eq!(pairs, vec![(0, 0), (2, 2)]);
    }

    #[test]
    fn test_matrix_dp_lcs_custom_structs() {
        let lcs = MatrixDpLcs::new();
        let a = [
            Token { id: 1, name: "fn" },
            Token {
                id: 2,
                name: "main",
            },
            Token { id: 3, name: "()" },
        ];
        let b = [
            Token { id: 1, name: "fn" },
            Token {
                id: 4,
                name: "test",
            },
            Token { id: 3, name: "()" },
        ];
        let pairs = lcs.lcs_indices(&a, &b);
        assert_eq!(pairs, vec![(0, 0), (2, 2)]);
    }

    #[test]
    fn test_matrix_dp_lcs_empty_and_disjoint() {
        let lcs = MatrixDpLcs::new();
        let empty: [i32; 0] = [];
        let full = [1, 2, 3];
        assert!(lcs.lcs_indices(&empty, &full).is_empty());
        assert!(lcs.lcs_indices(&full, &empty).is_empty());

        let a = [1, 2, 3];
        let b = [4, 5, 6];
        assert!(lcs.lcs_indices(&a, &b).is_empty());
    }

    #[test]
    fn test_matrix_dp_diff_slices() {
        let engine = MatrixDpLcs::new();
        let a = ["a", "b", "c", "d"];
        let b = ["a", "c", "e", "d"];
        let ops = engine.diff_slices(&a, &b);

        assert_eq!(
            ops,
            vec![
                EditOp::Keep { a_idx: 0, b_idx: 0 },
                EditOp::Delete { a_idx: 1 },
                EditOp::Keep { a_idx: 2, b_idx: 1 },
                EditOp::Insert { b_idx: 2 },
                EditOp::Keep { a_idx: 3, b_idx: 3 },
            ]
        );
    }

    #[test]
    fn test_trie_prefix_matcher() {
        let matcher =
            TriePrefixMatcher::from_patterns(["//", "/*", "///", "/**", "fn", "let mut", "let"]);

        assert_eq!(
            matcher.longest_matching_prefix("/// doc comment"),
            Some("///")
        );
        assert_eq!(
            matcher.longest_matching_prefix("// regular comment"),
            Some("//")
        );
        assert_eq!(
            matcher.longest_matching_prefix("let mut x = 1;"),
            Some("let mut")
        );
        assert_eq!(matcher.longest_matching_prefix("let x = 1;"), Some("let"));
        assert_eq!(matcher.longest_matching_prefix("fn test()"), Some("fn"));
        assert_eq!(matcher.longest_matching_prefix("struct Foo"), None);
        assert!(matcher.has_matching_prefix("/** block */"));
        assert!(!matcher.has_matching_prefix("unmatched text"));
    }
}
