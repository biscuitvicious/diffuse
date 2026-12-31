# diffuse — Algorithms Reference

This document provides a comprehensive, rigorous reference of the algorithms, mathematical models, and formal systems implemented across the `diffuse` codebase.

> [!NOTE]
> For the concrete memory layouts, cache locality strategies, thread-local allocation arenas, and data structures (including `SkylineMatrix`, `AdaptiveEnvelope`, `LcsScratchArena`, and interning pools), see the companion specification in [`Data Structures.md`](Data%20Structures.md).

Each entry details:
1. **Academic Foundation & Original Paper**: Formal citation with links to the paper or canonical specification.
2. **Location in Codebase**: Exact crate and module path.
3. **Problem & Rationale ("Why")**: The design challenge and mathematical necessity.
4. **Concrete Diff Pipeline Role ("For What")**: How it transforms tokens, lines, hunks, or terminals.
5. **Complexity Profile**: Asymptotic time and space complexity.

---

## Table of Contents

1. [Sequence Differencing & Minimal Edit Scripts](#1-sequence-differencing--minimal-edit-scripts)
   - [Myers' $O(ND)$ Difference Algorithm](#11-myers-ond-difference-algorithm)
   - [Hirschberg's Linear-Space LCS Algorithm](#12-hirschbergs-linear-space-lcs-algorithm)
   - [Hunt–Szymanski Fast LCS Algorithm](#13-huntszymanski-fast-lcs-algorithm)
   - [Bit-Parallel Dynamic Programming (Myers–Hyyrö Bit-Vector)](#14-bit-parallel-dynamic-programming-myershyyrö-bit-vector)
   - [Banded / Corridor-Bounded Dynamic Programming](#15-banded--corridor-bounded-dynamic-programming)
2. [Sequence Alignment & Anti-Fragmentation](#2-sequence-alignment--anti-fragmentation)
   - [Gotoh's Affine Gap Cost Dynamic Programming](#21-gotohs-affine-gap-cost-dynamic-programming)
3. [Landmark Indexing, Suffix Search & Phrase Anchoring](#3-landmark-indexing-suffix-search--phrase-anchoring)
   - [Maximal Unique Matches (MUMs) & $N$-Gram Phrase Anchoring](#31-maximal-unique-matches-mums--n-gram-phrase-anchoring)
   - [Aho–Corasick Trie & Deterministic Finite Automata (Prefix DFA)](#32-ahocorasick-trie--deterministic-finite-automata-prefix-dfa)
4. [Formal Languages, Containers & Delimiter Balancing](#4-formal-languages-containers--delimiter-balancing)
   - [Dyck Language Delimiter Balancer & Stack Automaton](#41-dyck-language-delimiter-balancer--stack-automaton)
5. [Lattice Optimization & Cluster Path Alignment](#5-lattice-optimization--cluster-path-alignment)
   - [Monotone Cluster Path Alignment & Corridor Block DP](#51-monotone-cluster-path-alignment--corridor-block-dp)
6. [Information Theory & Statistical Weighting](#6-information-theory--statistical-weighting)
   - [Shannon Information Entropy & Term Specificity (TF-IDF Weighting)](#61-shannon-information-entropy--term-specificity-tf-idf-weighting)
7. [Similarity Metrics, Assignment & Relocation](#7-similarity-metrics-assignment--relocation)
   - [Jaccard Metric & Normalized Levenshtein Token Ratio](#71-jaccard-metric--normalized-levenshtein-token-ratio)
   - [Bipartite Matching & Spatial Coalescence (Move Detection)](#72-bipartite-matching--spatial-coalescence-move-detection)
   - [Semantic Boundary Disambiguation (Hunk Shifting)](#73-semantic-boundary-disambiguation-hunk-shifting)
8. [Algebraic Systems & Memory Structures](#8-algebraic-systems--memory-structures)
   - [Invertible Monoidal Edit Tape Algebra](#81-invertible-monoidal-edit-tape-algebra)
   - [Hash-Consing & Symbol Interning](#82-hash-consing--symbol-interning)
   - [Cache-Optimized Hash Tables (FxHash)](#83-cache-optimized-hash-tables-fxhash)
9. [Perception, Accessibility & Color Systems](#9-perception-accessibility--color-systems)
   - [ITU-R BT.709 Relative Luminance & Background Classification](#91-itu-r-bt709-relative-luminance--background-classification)
   - [WCAG 2.1 Contrast Ratio Verification](#92-wcag-21-contrast-ratio-verification)
10. [Parsing, Syntax & Verification](#10-parsing-syntax--verification)
    - [Deterministic Lexical Scanner & Markdown Parsing](#101-deterministic-lexical-scanner--markdown-parsing)
    - [Design by Contract (DbC) & Hoare Logic Invariant Enforcement](#102-design-by-contract-dbc--hoare-logic-invariant-enforcement)
11. [Terminal Rendering & Streaming Scheduling](#11-terminal-rendering--streaming-scheduling)
    - [Buffer-Driven `DECSTBM` Scroll-Region Planning & FNV-1a Fingerprinting](#111-buffer-driven-decstbm-scroll-region-planning--fnv-1a-fingerprinting)
    - [Priority-Scheduled Parallel Diff Streaming & In-Order Reassembly](#112-priority-scheduled-parallel-diff-streaming--in-order-reassembly)

---

## 1. Sequence Differencing & Minimal Edit Scripts

### 1.1 Myers' $O(ND)$ Difference Algorithm

- **Paper / Canonical Reference**:
  Eugene W. Myers (1986). *"An $O(ND)$ Difference Algorithm and Its Variations"*. Algorithmica, 1(2), 251–266.  
  [Paper PDF](http://www.xmailserver.org/diff2.pdf) · [Springer DOI:10.1007/BF01840446](https://doi.org/10.1007/BF01840446)
- **Location**:
  [`crates/diffuse-algo/src/myers_ond.rs`](../crates/diffuse-algo/src/myers_ond.rs)
- **Why It Is Used**:
  Computes the shortest edit script (SES) between two sequences with runtime proportional to the number of differences $D$ rather than sequence length $N$. In typical code diffs where most lines or tokens are unchanged ($D \ll N$), Myers runs in near-linear time ($O(N + D^2)$) instead of standard quadratic dynamic programming ($O(N^2)$).
- **For What It Is Used**:
  Serves as a primary diff engine implementation for the generic `DiffEngine` trait, generating elementary edit operations (`Keep`, `Insert`, `Delete`) across arbitrary item sequences.
- **Complexity**:
  - Time: $O((N + M) D)$, where $N, M$ are sequence lengths and $D$ is the size of the minimal edit script.
  - Space: $O(D^2)$ standard, or $O(N + M)$ with divide-and-conquer linear-space variant.

---

### 1.2 Hirschberg's Linear-Space LCS Algorithm

- **Paper / Canonical Reference**:
  Daniel S. Hirschberg (1975). *"A Linear Space Algorithm for Computing Maximal Common Subsequences"*. Communications of the ACM, 18(6), 341–343.  
  [ACM Digital Library](https://doi.org/10.1145/360825.360861) · [CMU Paper PDF](https://www.cs.cmu.edu/~ckingsf/bio/resources/hirschberg-cacm.pdf)
- **Location**:
  [`crates/diffuse-algo/src/hirschberg.rs`](../crates/diffuse-algo/src/hirschberg.rs)
- **Why It Is Used**:
  Standard Wagner–Fischer dynamic programming requires an $O(N \cdot M)$ matrix, which causes prohibitive memory allocations and cache misses when diffing large files (e.g. 50,000 lines or tokens). Hirschberg combines forward and backward 1D dynamic programming sweeps with recursive divide-and-conquer to determine the midpoint crossover, reducing memory consumption to strictly $O(\min(N, M))$.
- **For What It Is Used**:
  Provides a linear-memory LCS engine (`HirschbergLcs`) for large sequences where allocating a full 2D scoring matrix would exceed memory budgets.
- **Complexity**:
  - Time: $O(N \cdot M)$
  - Space: $O(\min(N, M))$

---

### 1.3 Hunt–Szymanski Fast LCS Algorithm

- **Paper / Canonical Reference**:
  James W. Hunt and Thomas G. Szymanski (1977). *"A Fast Algorithm for Computing Longest Common Subsequences"*. Communications of the ACM, 20(5), 350–353.  
  [ACM Digital Library](https://doi.org/10.1145/359581.359603) · [Dartmouth Paper PDF](https://www.cs.dartmouth.edu/~doug/hunt.pdf)
- **Location**:
  [`crates/diffuse-algo/src/hunt_szymanski.rs`](../crates/diffuse-algo/src/hunt_szymanski.rs)
- **Why It Is Used**:
  When the sequence alphabet is large and identical matches between the two sequences are sparse (low match count $r$), standard dynamic programming does wasteful work on non-matching cells. Hunt–Szymanski indexes identical pairs using an inverted index and computes the LCS via Patience-sorting / Longest Increasing Subsequence (LIS) with binary search in $O((r + N) \log N)$ time.
- **For What It Is Used**:
  Implements `HuntSzymanskiLcs`, offering sub-quadratic performance on token sequences with high vocabulary diversity.
- **Complexity**:
  - Time: $O((r + N) \log N)$, where $r$ is the number of matching pairs ($r \le N \cdot M$).
  - Space: $O(r + N)$

---

### 1.4 Bit-Parallel Dynamic Programming (Myers–Hyyrö Bit-Vector)

- **Paper / Canonical Reference**:
  Gene Myers (1999). *"A Fast Bit-Vector Algorithm for Approximate String Matching Based on Dynamic Programming"*. Journal of the ACM, 46(3), 395–415.  
  [ACM Digital Library](https://doi.org/10.1145/316542.316550)  
  Heikki Hyyrö (2004). *"Bit-Parallel Computation of Local Similarity Scores"*. In: Combinatorial Pattern Matching (CPM 2004), LNCS 3109, 211–225.  
  [Springer DOI:10.1007/978-3-540-27801-6_16](https://doi.org/10.1007/978-3-540-27801-6_16)
- **Location**:
  [`crates/diffuse-algo/src/bit_parallel.rs`](../crates/diffuse-algo/src/bit_parallel.rs) (`BitParallelLcs`) and [`crates/diffuse-core/src/lcs/bit_parallel.rs`](../crates/diffuse-core/src/lcs/bit_parallel.rs) (`bit_parallel_suffix_matched_chars_64`, `bit_parallel_suffix_matched_chars_128`).
- **Why It Is Used**:
  Calculates the exact LCS using bitwise CPU word operations (AND, OR, XOR, shifts, additions). By packing 64 (or 128) dynamic programming matrix cells into machine registers (`u64` / `u128`), the algorithm processes DP diagonals in parallel without heap allocation for typical code lines.
- **For What It Is Used**:
  `BitParallelLcs` provides the generic `LcsEngine` implementation in `diffuse-algo`, while `diffuse-core` executes reversed-sequence suffix bit-parallel DP to match the exact forward tie-breaking ladder required by token-level similarity scoring.
- **Complexity**:
  - Time: $O(\lceil M/w \rceil \cdot N)$, where $w \in \{64, 128\}$.
  - Space: $O(\lceil M/w \rceil \cdot |\Sigma| + \lceil M/w \rceil \cdot N)$ for traceback.

---

### 1.5 Banded / Corridor-Bounded Dynamic Programming

- **Paper / Canonical Reference**:
  Esko Ukkonen (1985). *"Algorithms for Approximate String Matching"*. Information and Control, 64(1–3), 100–118.  
  [ScienceDirect DOI:10.1016/S0019-9958(85)80046-2](https://doi.org/10.1016/S0019-9958(85)80046-2)
- **Location**:
  [`crates/diffuse-algo/src/bounded_dp.rs`](../crates/diffuse-algo/src/bounded_dp.rs)
- **Why It Is Used**:
  When two sequences are known to be similar or when changes are localized, exploring cells far from the matrix main diagonal ($|i - j| > k$) is mathematically guaranteed to yield suboptimal paths. Banded DP restricts evaluation strictly to a corridor of width $2k + 1$ centered on the diagonal.
- **For What It Is Used**:
  Provides `BoundedDpLcs`, delivering guaranteed $O(k \cdot N)$ runtime for lines and hunks where divergence is constrained within a maximum displacement parameter $k$.
- **Complexity**:
  - Time: $O(k \cdot \min(N, M))$
  - Space: $O(k \cdot \min(N, M))$

---

## 2. Sequence Alignment & Anti-Fragmentation

### 2.1 Gotoh's Affine Gap Cost Dynamic Programming

- **Paper / Canonical Reference**:
  Osamu Gotoh (1982). *"An Improved Algorithm for Matching Biological Sequences"*. Journal of Molecular Biology, 162(3), 705–708.  
  [ScienceDirect DOI:10.1016/0022-2836(82)90398-9](https://doi.org/10.1016/0022-2836(82)90398-9) · [Paper PDF](https://www.cs.cmu.edu/~ckingsf/bio/resources/gotoh-gap-penalty.pdf)
- **Location**:
  [`crates/diffuse-algo/src/affine_gap.rs`](../crates/diffuse-algo/src/affine_gap.rs) (`align_affine`, `AffineGapWorkspace`, `AffineGapPenalties`, `AffineAlignmentSteps`, `DiffuseAffineExt`) and [`crates/diffuse-core/src/lcs/arena.rs`](../crates/diffuse-core/src/lcs/arena.rs) (`Weights`, `LcsScratchArena`).
- **Why It Is Used**:
  Standard LCS assigns uniform cost to every gap character or token ($c(\text{gap}) = k \cdot g$). This causes fragmentation artifacts where contiguous deletions/insertions are broken up to preserve isolated, coincidental punctuation or single characters (e.g. aligning underscores across unrelated identifiers). Gotoh's algorithm introduces affine gap penalties:
  $$\text{Cost}(\text{gap of length } k) = \alpha + \beta \cdot k \quad (\text{where } \alpha > \beta)$$
  Opening a gap pays a high initial penalty $\alpha$ (`gap_open = 18`), while extending an existing gap pays a smaller incremental penalty $\beta$ (`gap_extend = 2`). This favors contiguous replacement blocks over scattered multi-run token shredding.
- **For What It Is Used**:
  Core alignment engine for subword and token-level diffing, incorporating contiguous run, subword boundary, and delimiter nesting-depth bonuses.
- **Complexity**:
  - Time: $O(N \cdot M)$ using 3 recurrence states ($M$, $I_x$, $I_y$).
  - Space: $O(\min(N, M))$ sliding score rows plus a packed 1-byte-per-cell traceback grid (when traceback is required).

---

## 3. Landmark Indexing, Suffix Search & Phrase Anchoring

### 3.1 Maximal Unique Matches (MUMs) & $N$-Gram Phrase Anchoring

- **Paper / Canonical Reference**:
  Arthur L. Delcher, Simon Kasif, Robert D. Fleischmann, Jeremy Peterson, Owen White, Steven L. Salzberg (1999). *"Alignment of Whole Genomes"*. Nucleic Acids Research, 27(11), 2369–2376.  
  [Nucleic Acids Research](https://doi.org/10.1093/nar/27.11.2369) · [NCBI PMC148464](https://www.ncbi.nlm.nih.gov/pmc/articles/PMC148464/)  
  Richard M. Karp, Raymond E. Miller, Arnold L. Rosenberg (1972). *"Rapid Identification of Repeated Patterns in Strings, Trees and Arrays"*. STOC '72, 125–136.  
  [ACM Digital Library](https://doi.org/10.1145/800152.804905)
- **Location**:
  [`crates/diffuse-algo/src/landmarks.rs`](../crates/diffuse-algo/src/landmarks.rs) (`find_mums`, `find_monotonic_chain`, `find_monotonic_mums`, `find_unique_anchors`, `Landmarks`, `DiffuseSequenceExt`); consumed in [`crates/diffuse-core/src/token.rs`](../crates/diffuse-core/src/token.rs) (`multi_token_phrase_anchors`, `entropy_anchors`) and [`crates/diffuse-core/src/collapse/lattice.rs`](../crates/diffuse-core/src/collapse/lattice.rs).
- **Why It Is Used**:
  Micro-token LCS algorithms easily get trapped in local optima (e.g. matching single quotes, dots, or common keywords in misaligned positions). Multi-token phrases that occur *exactly once* in both the old and new text (Maximal Unique Matches) provide unambiguous macro-anchors.
- **For What It Is Used**:
  Forms Phase 1 of sequence alignment: extracts high-entropy $n$-gram phrases ($\ge 2$ non-whitespace tokens) unique to both sides, balances their structural delimiters, and locks them as fixed landmarks before fine-grained subword alignment runs between them.
- **Complexity**:
  - Time: $O(N \cdot K)$, where $K$ is maximum phrase window size.
  - Space: $O(N)$ inverted hash index.

---

### 3.2 Aho–Corasick Trie & Deterministic Finite Automata (Prefix DFA)

- **Paper / Canonical Reference**:
  Alfred V. Aho and Margaret J. Corasick (1975). *"Efficient String Matching: An Aid to Bibliographic Search"*. Communications of the ACM, 18(6), 333–340.  
  [ACM Digital Library](https://doi.org/10.1145/360825.360855) · [Paper PDF](https://cr.yp.to/bib/1975/aho.pdf)  
  Edward Fredkin (1960). *"Trie Memory"*. Communications of the ACM, 3(9), 490–499.  
  [ACM Digital Library](https://doi.org/10.1145/367390.367400)
- **Location**:
  [`crates/diffuse-algo/src/prefix_dfa.rs`](../crates/diffuse-algo/src/prefix_dfa.rs)
- **Why It Is Used**:
  Testing line prefixes against many declaration keywords (`fn`, `pub fn`, `async fn`, `class`, `interface`, etc.) naively causes $O(P \cdot L)$ string comparisons per line. A deterministic finite prefix automaton compiles all candidate dictionary prefixes into a trie with failure transitions, matching the longest prefix in a single linear pass over the line text.
- **For What It Is Used**:
  Implements the `PrefixMatcher` trait, providing linear-time dictionary lookups for language declaration prefixes, comment markers, and scope keywords.
- **Complexity**:
  - Construction Time: $O(\sum |p_i|)$ over dictionary patterns.
  - Query Time: $O(L)$ where $L$ is the length of the inspected line (independent of dictionary size).
  - Space: $O(\text{states} \times |\Sigma|)$.

---

## 4. Formal Languages, Containers & Delimiter Balancing

### 4.1 Dyck Language Delimiter Balancer & Stack Automaton

- **Paper / Canonical Reference**:
  Walther von Dyck (1882). *"Gruppentheoretische Studien"*. Mathematische Annalen, 20(1), 1–44.  
  [Springer DOI:10.1007/BF01443322](https://doi.org/10.1007/BF01443322)  
  Noam Chomsky and Marcel-Paul Schützenberger (1963). *"The Algebraic Theory of Context-Free Languages"*. In: Computer Programming and Formal Systems, Studies in Logic and the Foundations of Mathematics, 35, 118–161.  
  [ScienceDirect DOI:10.1016/S0049-237X(08)72019-6](https://doi.org/10.1016/S0049-237X(08)72019-6)
- **Location**:
  [`crates/diffuse-algo/src/dyck.rs`](../crates/diffuse-algo/src/dyck.rs) (`trim_balanced_boundaries`, `track_enclosing_containers`, `compute_delimiter_partners`, `DyckBalanced`, `SmallStack`, `DelimiterClassifier`, `UniversalDelimiterClassifier`); consumed in [`crates/diffuse-core/src/token.rs`](../crates/diffuse-core/src/token.rs) (`compute_token_containers`, `compute_parenthesis_depth`).
- **Why It Is Used**:
  Greedy phrase matching across boundaries frequently captures opening delimiters (e.g. `(` or backtick `` ` ``) without their closing partners, or vice versa. Slicing open an atomic container breaks the structural semantics of code expressions. A deterministic pushdown automaton over the Dyck language $\mathcal{D}_n$ verifies container parity and trims dangling boundaries.
- **For What It Is Used**:
  Guarantees that anchored $n$-gram phrases never slice across unclosed delimiters (parentheses, brackets, braces, double quotes, single quotes, backticks), preserving atomic code expressions like `` `default` ``.
- **Complexity**:
  - Time: $O(N)$ single-pass pushdown traversal.
  - Space: $O(D)$ stack depth, allocated inline with zero heap allocation up to $D \le 32$ via `SmallStack`.

---

## 5. Lattice Optimization & Cluster Path Alignment

### 5.1 Monotone Cluster Path Alignment & Corridor Block DP

- **Paper / Canonical Reference**:
  Richard Bellman (1957). *"Dynamic Programming"*. Princeton University Press.  
  [Princeton University Press](https://press.princeton.edu/books/hardcover/9780691146683/dynamic-programming)  
  Robert A. Wagner and Michael J. Fischer (1974). *"The String-to-String Correction Problem"*. Journal of the ACM, 21(1), 168–173.  
  [ACM Digital Library](https://doi.org/10.1145/321796.321811)  
  Kun-Mao Chao, William R. Pearson, and Michael W. Miller (1992). *"Aligning Two Sequences Within a Specified Dynamic Programming Corridor"*. SAGMB, 4(1), 1–18.
- **Location**:
  - Production cluster solver: [`crates/diffuse-core/src/collapse/lattice.rs`](../crates/diffuse-core/src/collapse/lattice.rs) with parameters in [`crates/diffuse-core/src/cluster/dp/config.rs`](../crates/diffuse-core/src/cluster/dp/config.rs) and scratch arena in [`crates/diffuse-core/src/cluster/dp/arena.rs`](../crates/diffuse-core/src/cluster/dp/arena.rs).
  - Generic corridor-bounded block-DP primitives: [`crates/diffuse-algo/src/block_dp.rs`](../crates/diffuse-algo/src/block_dp.rs) (`BlockDpWorkspace`, `BlockTransition`) and [`crates/diffuse-algo/src/skyline.rs`](../crates/diffuse-algo/src/skyline.rs) (`SkylineMatrix`, `AdaptiveEnvelope`).
- **Why It Is Used**:
  Diff hunks often contain asymmetric reflows where deleted lines expand into multiple added lines ($1\text{-to-}K$) or collapse ($K\text{-to-}1$). Solving an entire change cluster $(n \text{ old}, m \text{ new})$ as a single monotone path avoids artificial rectangle boundaries so distant correspondences remain visible to the alignment:
  $$V(i, j) = \max\begin{cases} V(i - 1, j - 1) + \text{pair\_evidence}(o_{i-1}, n_{j-1}) & \text{(Diag)} \\ V(i - 1, j) - \gamma & \text{(DropOld)} \\ V(i, j - 1) - \gamma & \text{(DropNew)} \end{cases}$$
  where $\gamma = \text{PATH\_GAP\_COST} = 10$ (matching the 10-point per-character match reward, so a pair worth $k$ characters may bridge $k$ rows). Clusters exceeding `DEFAULT_CLUSTER_BUDGET` ($10^7$ cells) fall back cleanly without exhausting memory.
- **For What It Is Used**:
  Decides line correspondences across each change cluster (seeded by unique landmark anchors from `find_unique_anchors`), after which reflow formation extraction (`collapse/{reflow,slot,relocate}.rs`) builds `Mod` rows and N → M peer groups.
- **Complexity**:
  - Time: $O(n \cdot m)$ bounded by `DEFAULT_CLUSTER_BUDGET` (or $O(M \cdot K_{\text{band}} \cdot K_{\text{reflow}})$ for generic `SkylineMatrix` corridor DP).
  - Space: $O(m)$ score stripes recycled via `DpScratchArena` (plus traceback).

---

## 6. Information Theory & Statistical Weighting

### 6.1 Shannon Information Entropy & Term Specificity (TF-IDF Weighting)

- **Paper / Canonical Reference**:
  Claude E. Shannon (1948). *"A Mathematical Theory of Communication"*. Bell System Technical Journal, 27(3), 379–423.  
  [IEEE Xplore](https://ieeexplore.ieee.org/document/6773024) · [Bell Labs Paper PDF](https://people.math.harvard.edu/~ctm/home/text/others/shannon/entropy/entropy.pdf)  
  Karen Spärck Jones (1972). *"A Statistical Interpretation of Term Specificity and its Application in Retrieval"*. Journal of Documentation, 28(1), 11–21.  
  [Emerald DOI:10.1108/eb026526](https://doi.org/10.1108/eb026526)
- **Location**:
  [`crates/diffuse-algo/src/entropy.rs`](../crates/diffuse-algo/src/entropy.rs) (`FrequencyRanker`, `EntropyFiltered`, `DiffuseEntropyExt`); consumed in [`crates/diffuse-core/src/token.rs`](../crates/diffuse-core/src/token.rs) (`entropy_anchors`, `token_self_information`, `MIN_PHRASE_ENTROPY`, `MIN_SINGLE_TOKEN_ENTROPY`).
- **Why It Is Used**:
  Frequent tokens like punctuation (`(`, `)`, `;`, `,`) and generic keywords (`let`, `fn`, `return`) occur repeatedly and easily create false-positive alignments. Rare tokens (long identifier names, distinctive literals) carry high self-information:
  $$I(x) = -\log_2 p(x)$$
- **For What It Is Used**:
  Filters and ranks candidate anchors by self-information and uniqueness within the diff hunk, ensuring only semantically distinctive tokens serve as alignment anchors.
- **Complexity**:
  - Time: $O(N)$ histogram accumulation and entropy filtering.
  - Space: $O(V)$ where $V \le N$ is unique token vocabulary size.

---

## 7. Similarity Metrics, Assignment & Relocation

### 7.1 Jaccard Metric & Normalized Levenshtein Token Ratio

- **Paper / Canonical Reference**:
  Paul Jaccard (1912). *"The Distribution of the Flora in the Alpine Zone"*. New Phytologist, 11(2), 37–50.  
  [Wiley DOI:10.1111/j.1469-8137.1912.tb05611.x](https://doi.org/10.1111/j.1469-8137.1912.tb05611.x)  
  Vladimir I. Levenshtein (1966). *"Binary Codes Capable of Correcting Deletions, Insertions, and Reversals"*. Soviet Physics Doklady, 10(8), 707–710.  
  [Math-Net Archive](https://www.mathnet.ru/php/archive.phtml?wnode=18128&jrn=dan&paperid=31464&option_lang=eng)
- **Location**:
  [`crates/diffuse-core/src/similarity.rs`](../crates/diffuse-core/src/similarity.rs) (`line_similarity`, `line_similarity_parts`)
- **Why It Is Used**:
  Determining whether a deleted line and an added line represent an in-place modification (`Mod`) requires an objective similarity coefficient normalized to $[0.0, 1.0]$ and invariant to leading indentation.
- **For What It Is Used**:
  Calculates token-LCS shared-character fractions and add-side coverage ratios (`SimilarityParts`) to distinguish true in-place modifications from fragment insertions or coincidental token overlaps.
- **Complexity**:
  - Time: $O(|A| \cdot |B|)$ over non-whitespace token strings.
  - Space: $O(\min(|A|, |B|))$.

---

### 7.2 Bipartite Matching & Spatial Coalescence (Move Detection)

- **Paper / Canonical Reference**:
  Harold W. Kuhn (1955). *"The Hungarian Method for the Assignment Problem"*. Naval Research Logistics Quarterly, 2(1–2), 83–97.  
  [Wiley DOI:10.1002/nav.3800020109](https://doi.org/10.1002/nav.3800020109)  
  James Munkres (1957). *"Algorithms for the Assignment and Transportation Problems"*. Journal of the SIAM, 5(1), 32–38.  
  [SIAM DOI:10.1137/0105003](https://doi.org/10.1137/0105003)
- **Location**:
  [`crates/diffuse-algo/src/bipartite_matching.rs`](../crates/diffuse-algo/src/bipartite_matching.rs) (`BipartiteMatcher`, `greedy_multiset_match`, `expand_neighborhood_matches`, `filter_cohesion_runs`) and [`crates/diffuse-core/src/moves.rs`](../crates/diffuse-core/src/moves.rs) (`mark_moves`, `mark_moves_with_profile`).
- **Why It Is Used**:
  When blocks of code or renumbered sections relocate elsewhere in a file, displaying them as pure deletions and insertions inflates change statistics and forces reviewers to re-read identical code. Detecting moved lines across hunks requires bipartite multiset matching with spatial clustering to avoid false positives on trivial repeated lines (such as closing braces).
- **For What It Is Used**:
  Performs multiset matching over keyed items (`PositionedItem<K, P>`), expands spatial neighborhoods to adjacent unkeyed lines (`SpatialNeighborhood<P>`), enforces block cohesion rules (`filter_cohesion_runs`), and emits `Row::MovSrc` / `Row::MovTgt` relocations.
- **Complexity**:
  - Time: $O(L)$ with hash multiset indexing and linear neighborhood checks, where $L$ is the total row count in the file.
  - Space: $O(L)$ hash map of positions and match vectors.

---

### 7.3 Semantic Boundary Disambiguation (Hunk Shifting)

- **Paper / Canonical Reference**:
  Fitash Nurul Nugroho, Hideaki Hata, Kenichi Matsumoto (2019). *"How Different are Different Diff Algorithms in Git?"*. Empirical Software Engineering, 25, 790–823.  
  [Springer DOI:10.1007/s10664-019-09772-z](https://doi.org/10.1007/s10664-019-09772-z)  
  Michael D. Ernst (2001). *"Research Directions in Software Evolution: Quick and Clean Diffs"*. ACM SIGSOFT Software Engineering Notes.
- **Location**:
  [`crates/diffuse-core/src/shift.rs`](../crates/diffuse-core/src/shift.rs) (`semantic_boundary_score`, `pass_shift_hunk`)
- **Why It Is Used**:
  Diff hunks generated by Git are often mathematically valid but semantically unnatural (e.g. slicing an added function midway through its signature or splitting between closing braces). Shifting a hunk boundary up or down by absorbing and releasing identical lines preserves exact equivalence while aligning boundaries to natural semantic breaks.
- **For What It Is Used**:
  Computes semantic boundary scores based on blank lines, language declaration headers, comment lines, and scope closing braces to slide hunk windows into readable positions.
- **Complexity**:
  - Time: $O(C)$ where $C$ is the number of context shift lines.
  - Space: $O(1)$ in-place row slice rotation.

---

## 8. Algebraic Systems & Memory Structures

### 8.1 Invertible Monoidal Edit Tape Algebra

- **Paper / Canonical Reference**:
  Saunders Mac Lane (1971). *"Categories for the Working Mathematician"*. Graduate Texts in Mathematics 5, Springer-Verlag.  
  [Springer DOI:10.1007/978-1-4757-4721-8](https://doi.org/10.1007/978-1-4757-4721-8)  
  Rolf Landauer (1961). *"Irreversibility and Heat Generation in the Computing Process"*. IBM Journal of Research and Development, 5(3), 183–191.  
  [IBM JRD DOI:10.1147/rd.53.0183](https://doi.org/10.1147/rd.53.0183)
- **Location**:
  [`crates/diffuse-algo/src/tape.rs`](../crates/diffuse-algo/src/tape.rs) (`Tape<T>`, `TapeChunk<T>`, `TapeProjection`) and [`crates/diffuse-core/src/tape.rs`](../crates/diffuse-core/src/tape.rs) (`AlignmentTape`, `TapeChunk`).
- **Why It Is Used**:
  Diff outputs frequently suffer from coordinate desynchronization and non-invertibility. The Alignment Tape models edits as an invertible monoid with typed chunks (`Keep`, `Strike`, `Fill`, `Relocate`) and projection functors:
  $$\pi_{\text{left}}(\text{tape}) = \text{OldText}, \quad \pi_{\text{right}}(\text{tape}) = \text{NewText}$$
- **For What It Is Used**:
  Serves as the algebraic representation for token and subword alignments, ensuring lossless round-trip reconstruction and symmetric involution under diff reversal ($\text{invert}(\text{invert}(T)) = T$).
- **Complexity**:
  - Time: $O(N)$ tape construction, composition, and streaming projection.
  - Space: $O(N)$ contiguous chunk vector.

---

### 8.2 Hash-Consing & Symbol Interning

- **Paper / Canonical Reference**:
  Andrei P. Ershov (1958). *"On Programming of Arithmetic Operations"*. Communications of the ACM, 1(8), 3–6.  
  [ACM Digital Library](https://doi.org/10.1145/368892.368907)  
  John McCarthy (1960). *"Recursive Functions of Symbolic Expressions and Their Computation by Machine, Part I"*. Communications of the ACM, 3(4), 184–195.  
  [ACM Digital Library](https://doi.org/10.1145/367177.367199)
- **Location**:
  [`crates/diffuse-algo/src/interner.rs`](../crates/diffuse-algo/src/interner.rs) (`SymbolTable<T>`, `SymbolId`) and [`crates/diffuse-core/src/similarity.rs`](../crates/diffuse-core/src/similarity.rs) (`TokenInterner`).
- **Why It Is Used**:
  Comparing strings during token LCS and DP transitions repeatedly evaluates string equality and pointer chasing. Hash-consing maps every unique token to a compact `u32` integer symbol upon first ingestion.
- **For What It Is Used**:
  Provides bidirectional symbol mapping (`intern`, `intern_borrowed`, `resolve`), enabling token comparisons as single-cycle integer equality checks (`a_id == b_id`).
- **Complexity**:
  - Interning Time: $O(L)$ per token string length on first insertion; $O(1)$ amortized lookup.
  - Comparison Time: $O(1)$ integer compare.
  - Space: $O(U)$ where $U$ is the number of distinct token symbols.

---

### 8.3 Cache-Optimized Hash Tables (FxHash)

- **Paper / Canonical Reference**:
  Thomas Wang / Mozilla `FxHash` (multiplicative non-cryptographic hashing).
- **Location**:
  Used across [`diffuse-core`](../crates/diffuse-core/) via `rustc_hash::{FxHashMap, FxHashSet}`.
- **Why It Is Used**:
  Rust's default SipHash protects against hash-flooding DoS attacks at additional per-lookup CPU cost. In a local diff engine, cryptographic hashing is unnecessary; `FxHash` uses fast multiplication and bit rotation for lower lookup overhead.
- **For What It Is Used**:
  Powers snapshot line lookup sets, inverted token indices, move detection hash tables, and alignment tables.
- **Complexity**:
  - Lookup/Insertion: $O(1)$ average time.

---

## 9. Perception, Accessibility & Color Systems

### 9.1 ITU-R BT.709 Relative Luminance & Background Classification

- **Paper / Canonical Reference**:
  ITU-R Recommendation BT.709-6 (2015). *"Parameter Values for the HDTV Standards for Production and International Programme Exchange"*.  
  [ITU-R BT.709-6](https://www.itu.int/rec/R-REC-BT.709)
- **Location**:
  [`crates/diffuse-render/src/theme/detect.rs`](../crates/diffuse-render/src/theme/detect.rs) (`relative_luminance`, `classify_luminance`)
- **Why It Is Used**:
  When `--theme=auto` queries a terminal's background color via OSC 11 (`rgb:RRRR/GGGG/BBBB`), the engine must classify the reported color as light or dark in a perceptually accurate way rather than averaging raw RGB channels. Using ITU-R BT.709 relative luminance:
  $$Y = 0.2126 \cdot R + 0.7152 \cdot G + 0.0722 \cdot B$$
  reflects human sensitivity to green, red, and blue channels.
- **For What It Is Used**:
  Classifies OSC 11 background replies (`Y > 0.5` → `TerminalMode::Light`, otherwise `TerminalMode::Dark`) to select the appropriate built-in palette automatically.
- **Complexity**:
  - Time: $O(1)$
  - Space: $O(1)$

---

### 9.2 WCAG 2.1 Contrast Ratio Verification

- **Paper / Canonical Reference**:
  World Wide Web Consortium (W3C) (2018). *"Web Content Accessibility Guidelines (WCAG) 2.1 — Guideline 1.4.3 Contrast (Minimum)"*.  
  [W3C Recommendation](https://www.w3.org/TR/WCAG21/#contrast-minimum)
- **Location**:
  [`crates/diffuse-render/src/theme/palette.rs`](../crates/diffuse-render/src/theme/palette.rs) (`color_luminance` and contrast/monotonic-luminance verification tests)
- **Why It Is Used**:
  Diff highlights must remain legible across dark and light palettes. WCAG 2.1 defines the contrast ratio between lighter luminance $L_1$ and darker luminance $L_2$:
  $$\text{Ratio} = \frac{L_1 + 0.05}{L_2 + 0.05}$$
- **For What It Is Used**:
  Verifies minimum WCAG AA contrast ($\ge 4.5:1$ for normal text) and monotonic background luminance progression across resting, cursor-focused, and intra-line fill states in automated palette tests.
- **Complexity**:
  - Time: $O(1)$ per palette entry.
  - Space: $O(1)$.

---

## 10. Parsing, Syntax & Verification

### 10.1 Deterministic Lexical Scanner & Markdown Parsing

- **Reference**:
  Hand-rolled longest-prefix character-class lexical scanner; CommonMark / GitHub-Flavored Markdown via [`pulldown-cmark`](https://github.com/pulldown-cmark/pulldown-cmark).
- **Location**:
  - Lexical scanner: [`crates/diffuse-syntax/src/registry/scanner.rs`](../crates/diffuse-syntax/src/registry/scanner.rs) (`for_each_syntax_token_span`, `syntax_token_spans`)
  - Language profiles & registry: [`crates/diffuse-syntax/src/registry/map.rs`](../crates/diffuse-syntax/src/registry/map.rs) (12 profiles: Rust, Web TS/JS, Python/Starlark, Shell, Makefile, C/Java, C++, Go, Markdown, TOML, YAML, JSON/JSONL)
  - Markdown parser: [`crates/diffuse-syntax/src/markdown.rs`](../crates/diffuse-syntax/src/markdown.rs)
  - Code-fence region tracking: [`crates/diffuse-syntax/src/fence.rs`](../crates/diffuse-syntax/src/fence.rs) (`fence_regions`, `region_at`)
- **Why It Is Used**:
  Multi-alternative regular expressions with word boundaries and non-greedy block comments fall back to slow NFA execution (~47 µs/call). A hand-rolled byte/char scanner preserves the exact alternation priority order while cutting tokenization latency to nanoseconds per character (~50× faster).
- **For What It Is Used**:
  Classifies syntax tokens (keywords, operators, punctuation, types, functions, literals, strings, comments) across every supported language profile, parses GFM blocks/inline emphasis, and detects embedded fenced code blocks for nested language highlighting.
- **Complexity**:
  - Time: $O(L)$ linear scan per line (fast ASCII byte path with full Unicode fallback).
  - Space: $O(1)$ streaming callback overhead (ASCII path).

---

### 10.2 Design by Contract (DbC) & Hoare Logic Invariant Enforcement

- **Paper / Canonical Reference**:
  C. A. R. Hoare (1969). *"An Axiomatic Basis for Computer Programming"*. Communications of the ACM, 12(10), 576–580.  
  [ACM Digital Library](https://doi.org/10.1145/363235.363259)  
  Bertrand Meyer (1992). *"Applying 'Design by Contract'"*. IEEE Computer, 25(10), 40–51.  
  [IEEE Xplore DOI:10.1109/2.161279](https://doi.org/10.1109/2.161279)
- **Location**:
  [`crates/diffuse-algo/src/dbc.rs`](../crates/diffuse-algo/src/dbc.rs) and [`crates/diffuse-core/src/dbc.rs`](../crates/diffuse-core/src/dbc.rs) (`require!`, `ensure!`, `invariant!`)
- **Why It Is Used**:
  Diff pipelines are vulnerable to silent coordinate drift, index off-by-one errors, and inconsistent tape states if invariants go unchecked. DbC encodes Hoare triples $\{P\}\;S\;\{Q\}$ directly in runtime code:
  - $\{P\}$ Preconditions (`require!`)
  - $\{Q\}$ Postconditions (`ensure!`)
  - Structural Invariants (`invariant!`)
- **For What It Is Used**:
  Validates bidirectional projection invariants across alignment tapes, hunk index bounds, and non-empty coordinates during debug and test runs (`cfg!(debug_assertions)`), while compiling to zero-cost no-ops in release builds.
- **Complexity**:
  - Debug Builds: $O(1)$ boolean assertion check.
  - Release Builds: Zero runtime overhead.

---

## 11. Terminal Rendering & Streaming Scheduling

### 11.1 Buffer-Driven `DECSTBM` Scroll-Region Planning & FNV-1a Fingerprinting

- **Reference**:
  DEC VT100/VT220 `DECSTBM` (Set Top and Bottom Margins) with `DL`/`IL` line delete/insert; Fowler–Noll–Vo (FNV-1a) 64-bit non-cryptographic hash.
- **Location**:
  [`crates/diffuse-tui/src/terminal/scroll_region.rs`](../crates/diffuse-tui/src/terminal/scroll_region.rs) (`RowFingerprints`, `plan_scroll_region_with_fingerprints`, `apply_scroll_to_buffer`)
- **Why It Is Used**:
  Vertical scrolling in a full-screen diff viewer normally causes Ratatui's cell diff to repaint nearly every cell on screen. Comparing 64-bit FNV-1a row fingerprints between the previous and next frames detects contiguous shifted viewport bands and emits a compact `DECSTBM` + `CUP` + `DL`/`IL` sequence instead, repainting only newly exposed rows and changed chrome.
- **For What It Is Used**:
  Reduces ANSI output bandwidth during scrolling in `diffuse-tui` whenever at least 3 non-blank rows match, screen height is at least 6 rows, and estimated savings are at least 128 bytes. Can be disabled via `DIFFUSE_SCROLL_REGION=0`.
- **Complexity**:
  - Time: $O(H \cdot W)$ for row hashing and shift matching over viewport dimensions.
  - Space: $O(H)$ fingerprint vector.

---

### 11.2 Priority-Scheduled Parallel Diff Streaming & In-Order Reassembly

- **Location**:
  [`crates/diffuse-core/src/streaming.rs`](../crates/diffuse-core/src/streaming.rs) (`PriorityJobQueue`, `Sequencer<T>`, `spawn_streaming_pipeline_mapped`, `stream_diff_reader_with_paths`)
- **Why It Is Used**:
  Large changesets (100k+ changed lines across many files) would introduce noticeable startup delay if processed sequentially or rendered only after the last file completes. Dispatching per-file jobs through a min-index priority queue prioritizes early visible files across worker threads while an in-order `BTreeMap` sequencer emits completed files strictly in diff order.
- **For What It Is Used**:
  Powers incremental startup and background reloads in both `diffuse-tui` and streaming CLI outputs (`--jsonl`, pager mode).
- **Complexity**:
  - Dispatch / Reassembly: $O(\log F)$ per file pushed to the heap or buffered in the sequencer, where $F$ is the number of in-flight files.
