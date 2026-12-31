# diffuse — Data Structures Reference

This document provides a comprehensive, rigorous reference of the foundational and specialized data structures implemented across the `diffuse` codebase. Each entry details:
1. **Academic Foundation & Canonical Reference**: Formal citation or structural derivation.
2. **Location in Codebase**: Exact crate and module path.
3. **Problem & Rationale ("Why")**: The memory layout, cache locality, and computational constraints.
4. **Concrete Diff Pipeline Role ("For What")**: How the structure participates in diffing, alignment, and rendering.
5. **Space & Access Complexity**: Memory bounds and lookup/mutation costs.

---

## Table of Contents

1. [Sparse, Banded & Bit-Parallel Alignment Matrices](#1-sparse-banded--bit-parallel-alignment-matrices)
   - [Skyline Profile Matrix (`SkylineMatrix<T>`)](#11-skyline-profile-matrix-skylinematrixt)
   - [Adaptive Wavefront Corridor Envelope (`AdaptiveEnvelope`)](#12-adaptive-wavefront-corridor-envelope-adaptiveenvelope)
   - [Suffix Bit-Parallel LCS Vector Grid (`SuffixPattern64` / `SuffixPatternFixed`)](#13-suffix-bit-parallel-lcs-vector-grid-suffixpattern64--suffixpatternfixed)
2. [Scratch Buffers & Thread-Local Allocation Arenas](#2-scratch-buffers--thread-local-allocation-arenas)
   - [DP Scratch Arena (`DpScratchArena`)](#21-dp-scratch-arena-dpscratcharena)
   - [Affine Gap Recycled Stripe Workspace (`AffineGapWorkspace`)](#22-affine-gap-recycled-stripe-workspace-affinegapworkspace)
   - [Gotoh Subline Scratch Arena (`LcsScratchArena`)](#23-gotoh-subline-scratch-arena-lcsscratcharena)
3. [Automata, Stacks & Formal Language Trackers](#3-automata-stacks--formal-language-trackers)
   - [Dyck Language Delimiter Stack Automaton (`SmallStack` & `DyckBalanced`)](#31-dyck-language-delimiter-stack-automaton-smallstack--dyckbalanced)
   - [Aho–Corasick State Transition Trie & Failure Table (`PrefixDfa`)](#32-ahocorasick-state-transition-trie--failure-table-prefixdfa)
4. [Lexical Pools & Symbol Interning](#4-lexical-pools--symbol-interning)
   - [Hash-Consed Lexical Interner (`TokenInterner` & `SymbolTable<T>`)](#41-hash-consed-lexical-interner-tokeninterner--symboltablet)
   - [Landmark Inverted $N$-Gram Index](#42-landmark-inverted-n-gram-index)
5. [Algebraic & Action Logs](#5-algebraic--action-logs)
   - [Invertible Monoidal Edit Tape (`Tape<T>` & `AlignmentTape`)](#51-invertible-monoidal-edit-tape-tapet--alignmenttape)
6. [Graph & Spatial Relocation Structures](#6-graph--spatial-relocation-structures)
   - [Bipartite Multiset Relocation Index & Spatial Coalescence](#61-bipartite-multiset-relocation-index--spatial-coalescence)
7. [Repository Review & Coordinate Indexes](#7-repository-review--coordinate-indexes)
   - [Coordinate-Indexed Notes Database (`NotesDB`)](#71-coordinate-indexed-notes-database-notesdb)
   - [Cache-Conscious Flat Augmented Interval Tree (`AugmentedIntervalTree<T>`)](#72-cache-conscious-flat-augmented-interval-tree-augmentedintervaltreet)
8. [Streaming & Terminal Rendering Structures](#8-streaming--terminal-rendering-structures)
   - [Priority Job Queue & In-Order Sequencer (`PriorityJobQueue`, `Sequencer<T>`)](#81-priority-job-queue--in-order-sequencer-priorityjobqueue-sequencert)
   - [Screen Row Fingerprints & Capture Staging Buffer (`RowFingerprints`, `CaptureBackend`)](#82-screen-row-fingerprints--capture-staging-buffer-rowfingerprints-capturebackend)
9. [Future Architectural Opportunities](#9-future-architectural-opportunities)
   - [Succinct Suffix Automaton / Directed Acyclic Word Graph (DAWG)](#91-succinct-suffix-automaton--directed-acyclic-word-graph-dawg)
   - [Roaring Bitmaps for Token Set Operations](#92-roaring-bitmaps-for-token-set-operations)
   - [Chunked Arena String Interner (`Symbol32`)](#93-chunked-arena-string-interner-symbol32)

---

## 1. Sparse, Banded & Bit-Parallel Alignment Matrices

### 1.1 Skyline Profile Matrix (`SkylineMatrix<T>`)

- **Canonical Reference**:
  Alan Jennings (1966). *"A Compact Storage Scheme for Simultaneous Linear Equations"*. The Computer Journal, 9(3), 281–285.  
  [Oxford Academic DOI:10.1093/comjnl/9.3.281](https://doi.org/10.1093/comjnl/9.3.281)
- **Location**:
  [`crates/diffuse-algo/src/skyline.rs`](../crates/diffuse-algo/src/skyline.rs) (`SkylineMatrix<T>`, `SkylineRow`)
- **Why It Is Used**:
  Dynamic programming alignment over large hunks ($M, N \approx 7,000$ lines) requires evaluating cells near an optimal path. A full dense matrix requires $M \times N \approx 50,000,000$ cells, incurring tens of megabytes of memory allocations and severe L3 cache thrashing. The Skyline (envelope profile) scheme stores only the active column interval $[j_{\min}(i) \dots j_{\max}(i)]$ for each row $i$ packed contiguously in a single flat `Vec<T>`.
- **For What It Is Used**:
  Generic banded-corridor grid container in `diffuse-algo`, supporting fast cell writes and backward traceback while consuming only the cell volume bounded by an adaptive corridor.
- **Complexity**:
  - Memory: $O(\sum_i (j_{\max}(i) - j_{\min}(i) + 1)) = O(K \cdot M)$ cells, where $K \ll N$.
  - Random Access (`get`, `get_mut`): $O(1)$ time via base row offset calculation: `offset + (j - start_j)`.
  - Row Slices (`row`, `row_mut`): Direct contiguous memory slice access (`&[T]`, `&mut [T]`).

---

### 1.2 Adaptive Wavefront Corridor Envelope (`AdaptiveEnvelope`)

- **Canonical Reference**:
  Santiago Marco-Sola et al. (2021). *"Fast Gap-Affine Alignment of Long Reads Using the Wavefront Alignment Algorithm"*. Bioinformatics, 37(4), 456–463.  
  [Oxford Academic DOI:10.1093/bioinformatics/btaa777](https://doi.org/10.1093/bioinformatics/btaa777)  
  Kun-Mao Chao, William R. Pearson, and Michael W. Miller (1992). *"Aligning Two Sequences Within a Specified Dynamic Programming Corridor"*. SAGMB, 4(1), 1–18.
- **Location**:
  [`crates/diffuse-algo/src/skyline.rs`](../crates/diffuse-algo/src/skyline.rs) (`AdaptiveEnvelope`, `AdaptiveEnvelopeBuilder`)
- **Why It Is Used**:
  Code hunk modifications are frequently asymmetric (e.g. inserting or deleting 50 lines within a 200-line hunk). A fixed diagonal band centered on $i = j$ drifts away from the true alignment corridor. `AdaptiveEnvelope` calculates an asymmetric corridor tracking the affine diagonal $j = i \cdot \frac{N}{M}$ with bandwidth $K = \max(K_{\min}, |M - N| + K_{\text{slack}})$ and safe cell budget clamping.
- **For What It Is Used**:
  Constructs the row boundary definitions (`SkylineRow`) passed to `SkylineMatrix::new_with_envelope` before executing corridor-bounded block DP.
- **Complexity**:
  - Construction Time: $O(M)$ time to compute row bounds.
  - Space: $O(M)$ metadata storage for row descriptors.

---

### 1.3 Suffix Bit-Parallel LCS Vector Grid (`SuffixPattern64` / `SuffixPatternFixed`)

- **Canonical Reference**:
  Gene W. Myers (1999). *"A Fast Bit-Vector Algorithm for Approximate String Matching Based on Dynamic Programming"*. Journal of the ACM, 46(3), 395–415.  
  [ACM Digital Library DOI:10.1145/316542.316550](https://doi.org/10.1145/316542.316550)  
  Heikki Hyyrö (2004). *"Bit-Parallel Computation of Local Similarity and Longest Common Subsequences"*. String Processing and Information Retrieval (SPIRE 2004), LNCS 3221, 203–214.  
  [Springer Link DOI:10.1007/978-3-540-30213-1_21](https://doi.org/10.1007/978-3-540-30213-1_21)
- **Location**:
  [`crates/diffuse-core/src/lcs/bit_parallel.rs`](../crates/diffuse-core/src/lcs/bit_parallel.rs) (`SuffixPattern64`, `SuffixPatternFixed`, `SuffixPattern`, `BitVector`, `bit_parallel_suffix_matched_chars_64`, `bit_parallel_suffix_matched_chars_128`).
- **Why It Is Used**:
  Evaluating line-level modification candidates computes sub-line token LCS across many candidate pairs per hunk. Packing dynamic programming state vectors into 64-bit and 128-bit machine registers (`u64`, `u128`) executes transitions with bitwise arithmetic (`&`, `|`, `^`, `+`, `>>`) without heap allocation. Running prefix bit-parallel DP over reversed sequences $A^R, B^R$ materializes the suffix LCS table $L[i..n, j..m]$ so forward document-order traversal satisfies the tie-breaking ladder in $O(1)$ per query via masking and hardware `popcount`.
- **For What It Is Used**:
  Powers token-level sub-line matching in `lcs_matched_chars_ids`, eliminating heap allocations for typical code lines while preserving exact golden parity.
- **Complexity**:
  - Preprocessing Time: $O(M + |\Sigma|)$ to populate pattern bitmasks.
  - DP Execution Time: $O(N \cdot \lceil M / W \rceil)$ bitwise operations, where $W \in \{64, 128\}$.
  - Suffix Query Time: $O(1)$ via masked `popcount`.
  - Space: Zero heap allocations for fixed register widths.

---

## 2. Scratch Buffers & Thread-Local Allocation Arenas

### 2.1 DP Scratch Arena (`DpScratchArena`)

- **Location**:
  [`crates/diffuse-core/src/cluster/dp/arena.rs`](../crates/diffuse-core/src/cluster/dp/arena.rs) (`DpScratchArena`, `with_tls_arena`); consumed by [`crates/diffuse-core/src/collapse/lattice.rs`](../crates/diffuse-core/src/collapse/lattice.rs)
- **Why It Is Used**:
  Diff processing solves many hunk clusters per second across worker threads. Repeatedly allocating and freeing dynamic programming score stripes causes fragmentation and allocator contention.
- **For What It Is Used**:
  Maintains thread-local recycled DP score stripes (`prev: Vec<i64>`, `cur: Vec<i64>`) across successive cluster path solves, reusing capacity via `prepare_stripes()` and `clear()`.
- **Complexity**:
  - Amortized Allocation Cost: $O(1)$ per cluster after high-water sizing.
  - Memory: Bounded by the largest cluster solved on each worker thread.

---

### 2.2 Affine Gap Recycled Stripe Workspace (`AffineGapWorkspace`)

- **Canonical Reference**:
  Osamu Gotoh (1982). *"An Improved Algorithm for Matching Biological Sequences"*. Journal of Molecular Biology, 162(3), 705–708.
- **Location**:
  [`crates/diffuse-algo/src/affine_gap.rs`](../crates/diffuse-algo/src/affine_gap.rs) (`AffineGapWorkspace`, `align_affine`)
- **Why It Is Used**:
  Sub-line Gotoh alignment maintains three concurrent recurrence planes: match/mismatch ($M$), deletion gap ($I_x$), and insertion gap ($I_y$). Recycling only the current and previous row vectors avoids allocating full 2D matrices on every call.
- **For What It Is Used**:
  Computes generic affine-gap edit scripts without allocating temporary vectors per comparison.
- **Complexity**:
  - Space: $O(\min(N, M))$ working memory.
  - Allocation: Zero heap allocations across repeated invocations on the same thread.

---

### 2.3 Gotoh Subline Scratch Arena (`LcsScratchArena`)

- **Location**:
  [`crates/diffuse-core/src/lcs/arena.rs`](../crates/diffuse-core/src/lcs/arena.rs) (`LcsScratchArena`, `Weights`)
- **Why It Is Used**:
  Sub-line token alignment in `diffuse-core` tracks Gotoh scores, consecutive run lengths, delimiter nesting depth, enclosing containers, subword boundary flags, and token-interning tables on every modified line pair. Allocating those vectors per line pair would dominate runtime on large diffs.
- **For What It Is Used**:
  Recycles sliding $O(m)$ score vectors (`m_curr`/`m_next`, `x_curr`/`x_next`, `y_curr`/`y_next`, `rl_curr`/`rl_next`), a packed 2-bit-per-state traceback grid (`tb: Vec<u8>` storing `to_m | (to_x << 2) | (to_y << 4)`), depth/container buffers, and reusable interning arrays across sub-line alignments.
- **Complexity**:
  - Score Stripe Space: $O(m)$
  - Traceback Grid Space: $O(n \cdot m)$ bytes (1 byte per cell, 4× smaller than unpacked state enums).
  - Amortized Allocation: $O(1)$ per line pair after warm-up.

---

## 3. Automata, Stacks & Formal Language Trackers

### 3.1 Dyck Language Delimiter Stack Automaton (`SmallStack` & `DyckBalanced`)

- **Canonical Reference**:
  Walther von Dyck (1882). *"Gruppentheoretische Studien"*. Mathematische Annalen, 20(1), 1–44.  
  John E. Hopcroft and Jeffrey D. Ullman (1979). *"Introduction to Automata Theory, Languages, and Computation"*. Addison-Wesley.
- **Location**:
  [`crates/diffuse-algo/src/dyck.rs`](../crates/diffuse-algo/src/dyck.rs) (`SmallStack`, `DyckBalanced`, `DelimiterCategory`, `DelimiterClassifier`, `UniversalDelimiterClassifier`)
- **Why It Is Used**:
  Programming languages form balanced Dyck-N languages over nested delimiters (`()`, `[]`, `{}`). Unbalanced delimiters across anchor boundaries fracture expressions. A stack-backed pushdown automaton tracks open delimiters and nesting depths with inline storage up to depth 32 before spilling to the heap.
- **For What It Is Used**:
  Validates delimiter parity for phrase anchors, tracks enclosing containers and nesting depths (`track_enclosing_containers`, `track_nesting_depths_into`), and computes delimiter partner offsets (`compute_delimiter_partners`).
- **Complexity**:
  - Time: $O(N)$ linear single-pass scan over tokens or characters.
  - Space: $O(D)$ stack depth; zero heap allocation for $D \le 32$.

---

### 3.2 Aho–Corasick State Transition Trie & Failure Table (`PrefixDfa`)

- **Canonical Reference**:
  Alfred V. Aho and Margaret J. Corasick (1975). *"Efficient String Matching: An Aid to Bibliographic Search"*. Communications of the ACM, 18(6), 333–340.  
  [ACM Digital Library](https://doi.org/10.1145/360825.360855)
- **Location**:
  [`crates/diffuse-algo/src/prefix_dfa.rs`](../crates/diffuse-algo/src/prefix_dfa.rs) (`PrefixDfa`)
- **Why It Is Used**:
  Testing line prefixes against many declaration keywords, comment markers, or directives simultaneously takes $O(P \cdot N)$ with naive matching. Compiling dictionaries into a deterministic trie with failure links matches in a single linear pass.
- **For What It Is Used**:
  Implements `PrefixMatcher` for linear-time prefix classification independent of dictionary size.
- **Complexity**:
  - Construction Time: $O(\sum_{p \in P} |p|)$.
  - Scan Time: $O(N)$ strictly linear in input length.
  - Space: $O(S \cdot |\Sigma|)$ where $S$ is the total number of trie states.

---

## 4. Lexical Pools & Symbol Interning

### 4.1 Hash-Consed Lexical Interner (`TokenInterner` & `SymbolTable<T>`)

- **Canonical Reference**:
  Andrei P. Ershov (1958). *"On Programming of Arithmetic Operations"*. Communications of the ACM, 1(8), 3–6.  
  [ACM Digital Library](https://doi.org/10.1145/368892.368907)
- **Location**:
  [`crates/diffuse-algo/src/interner.rs`](../crates/diffuse-algo/src/interner.rs) (`SymbolTable<T>`, `SymbolId`) and [`crates/diffuse-core/src/similarity.rs`](../crates/diffuse-core/src/similarity.rs) (`TokenInterner`).
- **Why It Is Used**:
  Comparing code lines during clustering and similarity scoring repeatedly checks token equality across candidate pairs. Interning every unique token into a dense `u32` symbol replaces repeated string comparisons with single-cycle integer equality.
- **For What It Is Used**:
  Accelerates line-similarity and token-LCS scoring across hunk clusters while retaining token classification flags and character lengths alongside integer IDs.
- **Complexity**:
  - Lookup/Intern: $O(L)$ where $L$ is token length; $O(1)$ amortized.
  - Comparison: $O(1)$ 32-bit integer equality.
  - Space: $O(U)$ where $U$ is the number of unique lexical tokens in the cluster.

---

### 4.2 Landmark Inverted $N$-Gram Index

- **Location**:
  [`crates/diffuse-algo/src/landmarks.rs`](../crates/diffuse-algo/src/landmarks.rs)
- **Why It Is Used**:
  Detecting Maximal Unique Matches (MUMs) between pre-image and post-image sequences requires identifying matching phrase anchors occurring exactly once in both inputs.
- **For What It Is Used**:
  Builds inverted hash maps from $N$-gram hashes to sequence coordinates. Entries with frequency 1 on both sides yield unique monotonic anchor pairs.
- **Complexity**:
  - Indexing Time: $O(N + M)$ linear passes.
  - Space: $O(N + M)$ hash table storage.

---

## 5. Algebraic & Action Logs

### 5.1 Invertible Monoidal Edit Tape (`Tape<T>` & `AlignmentTape`)

- **Canonical Reference**:
  Saunders Mac Lane (1971). *"Categories for the Working Mathematician"*. Springer-Verlag.
- **Location**:
  [`crates/diffuse-algo/src/tape.rs`](../crates/diffuse-algo/src/tape.rs) (`Tape<T>`, `TapeChunk<T>`, `TapeProjection`) and [`crates/diffuse-core/src/tape.rs`](../crates/diffuse-core/src/tape.rs) (`AlignmentTape`, `TapeChunk`).
- **Why It Is Used**:
  Alignment chunks (`Keep`, `Strike`, `Fill`, `Relocate`) form a monoid under sequence concatenation. Storing alignments as a typed tape enforces lossless left/right projections (`project_old`, `project_new`) and exact involution under diff reversal.
- **For What It Is Used**:
  Represents token- and character-level alignments between paired lines before lowering to wire-format `OutputRun`s and spans.
- **Complexity**:
  - Composition: $O(A + B)$ contiguous append.
  - Inversion: $O(L)$ single pass reversing chunk roles.
  - Space: $O(L)$ where $L$ is the number of chunks.

---

## 6. Graph & Spatial Relocation Structures

### 6.1 Bipartite Multiset Relocation Index & Spatial Coalescence

- **Canonical Reference**:
  Harold W. Kuhn (1955). *"The Hungarian Method for the Assignment Problem"*. Naval Research Logistics Quarterly, 2(1–2), 83–97.
- **Location**:
  [`crates/diffuse-algo/src/bipartite_matching.rs`](../crates/diffuse-algo/src/bipartite_matching.rs) (`BipartiteMatcher`, `PositionedItem`, `HunkGridNeighborhood`, `SpatialNeighborhood`, `RelocationMatches`, `greedy_multiset_match`, `expand_neighborhood_matches`, `filter_cohesion_runs`).
- **Why It Is Used**:
  Identifying moved code blocks requires pairing deleted and added lines across disparate hunks without falsely flagging isolated boilerplate lines (such as lone closing braces).
- **For What It Is Used**:
  Indexes keyed lines in hash multisets, greedily pairs matching keys, expands spatial neighborhoods to adjacent unkeyed lines, and filters out low-cohesion isolated matches before emitting `Row::MovSrc` / `Row::MovTgt`.
- **Complexity**:
  - Time: $O(L)$ with hash multiset indexing and linear neighborhood checks, where $L$ is the total row count.
  - Space: $O(L)$ position maps and match vectors.

---

## 7. Repository Review & Coordinate Indexes

### 7.1 Coordinate-Indexed Notes Database (`NotesDB`)

- **Location**:
  [`crates/diffuse-core/src/notes/store.rs`](../crates/diffuse-core/src/notes/store.rs) (`NotesDB`, `MultiRepoNotesDB`, `NotesStorageFormat`), [`crates/diffuse-core/src/notes/note.rs`](../crates/diffuse-core/src/notes/note.rs) (`ReviewNote`, `NoteLocation`, `NoteStatus`), and [`crates/diffuse-core/src/notes/anchor.rs`](../crates/diffuse-core/src/notes/anchor.rs) (`DiffCoord`, `LineHash`).
- **Why It Is Used**:
  Interactive code reviews attach notes to files, single lines, or multi-row ranges (`NoteLocation::File`, `Line { coord }`, `Range { start, end }`) and re-anchor them across edits using `LineHash` content hashes. Keeping `NotesDB` repo-resolved (`rev_key -> PathBuf -> Vec<ReviewNote>`) with private auto-pruning maps guarantees `is_empty() == (note_count() == 0)` and restricts the multi-repository `repo_key` layer strictly to persistence (`MultiRepoNotesDB`).
- **For What It Is Used**:
  Persists notes in `<git-dir>/diffuse/notes.json` (per worktree, `NotesStorageFormat::NoRepoKey`) inside git repositories, or `$XDG_STATE_HOME/diffuse/notes.json` (`~/.local/state/diffuse/notes.json`, `NotesStorageFormat::RepoKey`) outside git repositories.
- **Complexity**:
  - Query by File & Revision: $O(1)$ hash map lookup + $O(C)$ scan over notes on that file.
  - Persistence: JSON serialization with automatic empty-entry pruning.

---

### 7.2 Cache-Conscious Flat Augmented Interval Tree (`AugmentedIntervalTree<T>`)

- **Canonical Reference**:
  Thomas H. Cormen, Charles E. Leiserson, Ronald L. Rivest, and Clifford Stein (2009). *"Introduction to Algorithms"* (3rd ed.), §14.3 "Interval Trees", pp. 348–354. MIT Press.
- **Location**:
  [`crates/diffuse-algo/src/interval_tree.rs`](../crates/diffuse-algo/src/interval_tree.rs) (`AugmentedIntervalTree<T>`, `IntervalNode<T>`)
- **Why It Is Used**:
  During syntax-aware token diffing, relocation mapping, and review coordinate lookup, the engine repeatedly performs stabbing queries ($p \in [low, high)$) and range-overlap queries ($[start, end) \cap [low, high) \neq \emptyset$). Dynamic pointer-linked nodes fragment memory and thrash cache lines. Storing all nodes in a single flat `Vec<IntervalNode<T>>` with 32-bit `u32` child handles (`u32::MAX` sentinel) and subtree maximum augmentation eliminates pointer chasing and per-node heap allocation:
  $$\text{node}.\text{max} = \max(\text{node}.\text{high}, \text{left}.\text{max}, \text{right}.\text{max})$$
- **For What It Is Used**:
  Supports zero-heap-allocation stabbing and overlap queries across coordinate spans, relocation blocks, and syntax ranges using fixed stack traversal buffers.
- **Complexity**:
  - Construction: $O(N)$ from pre-sorted slices; $O(N \log N)$ from unsorted slices or vectors.
  - Stabbing / Overlap Query: $O(\log N + M)$ time with zero heap allocations.
  - Space: Contiguous $O(N)$ single flat buffer.

---

## 8. Streaming & Terminal Rendering Structures

### 8.1 Priority Job Queue & In-Order Sequencer (`PriorityJobQueue`, `Sequencer<T>`)

- **Location**:
  [`crates/diffuse-core/src/streaming.rs`](../crates/diffuse-core/src/streaming.rs) (`PriorityJobQueue`, `Sequencer<T>`, `FileJob`, `ProcessedFile`, `StreamingProducer`, `StreamingConsumer`)
- **Why It Is Used**:
  Parallelizing diff analysis across files can complete later files before earlier ones. Pairing a min-index `BinaryHeap` (`PrioritizedJob` with inverted `Ord` on `idx`) with a `BTreeMap`-backed `Sequencer<T>` ensures workers prioritize early on-screen files while consumers receive output strictly in original diff order.
- **For What It Is Used**:
  Backbone of incremental streaming for both `diffuse-tui` and non-interactive CLI modes (`--jsonl`, pager, `--markdown`, `--structure`).
- **Complexity**:
  - Enqueue / Dequeue / Reassemble: $O(\log F)$ per file, where $F$ is the number of queued or out-of-order buffered files.

---

### 8.2 Screen Row Fingerprints & Capture Staging Buffer (`RowFingerprints`, `CaptureBackend`)

- **Location**:
  [`crates/diffuse-tui/src/terminal/scroll_region.rs`](../crates/diffuse-tui/src/terminal/scroll_region.rs) (`RowFingerprints`) and [`crates/diffuse-tui/src/terminal.rs`](../crates/diffuse-tui/src/terminal.rs) (`CaptureBackend`)
- **Why It Is Used**:
  Rendering directly to a terminal backend prevents inspecting the complete post-render frame before emitting ANSI sequences. `CaptureBackend` stages each Ratatui frame and cursor position in memory so `TerminalGuard::draw` can both skip completely unchanged frames and compare 64-bit FNV-1a `RowFingerprints` to emit `DECSTBM` scroll-region shifts when scrolling vertically.
- **For What It Is Used**:
  Minimizes terminal I/O bytes and eliminates unnecessary full-screen redraws during interactive scrolling and idle ticks.
- **Complexity**:
  - Space: $O(H)$ row hashes plus one staged `Buffer` of size $W \times H$.
  - Empty-Frame Skip Check: $O(W \cdot H)$ linear buffer compare with zero terminal writes.

---

## 9. Future Architectural Opportunities

The following data structures represent identified opportunities to further optimize memory consumption, cache locality, and throughput across `diffuse`:

### 9.1 Succinct Suffix Automaton / Directed Acyclic Word Graph (DAWG)

- **Target Scenario**:
  Maximal Unique Match (MUM) detection and moved block relocation across massive files (e.g. 50,000-line generated files or data dumps), where inverted $N$-gram hash tables allocate posting vectors for every $k$-mer.
- **Proposed Data Structure**:
  A **Succinct Suffix Automaton (DAWG)** or **Compressed Suffix Array (CSA) / FM-Index** utilizing bitvectors with $O(1)$ Rank/Select primitives.
- **Projected Advantage**:
  Represents all distinct substrings of a sequence of length $N$ in at most $2N - 1$ states and $3N - 4$ transitions, reducing memory $4\times$–$8\times$ while enabling $O(L)$ substring lookup independent of file size.

---

### 9.2 Roaring Bitmaps for Token Set Operations

- **Target Scenario**:
  Line-level token set presence checks, vocabulary uniqueness filters, and relocation candidate filtering currently using `FxHashSet<u32>` or `Vec<bool>`.
- **Proposed Data Structure**:
  **Roaring Bitmaps** (compressed bitsets dividing integer space into 65,536-integer chunks across uncompressed bitsets, sorted 16-bit arrays, and run-length encoded runs).
- **Projected Advantage**:
  Executes bitwise set intersections (`AND`), unions (`OR`), and differences (`ANDNOT`) using SIMD instructions across cache lines without pointer indirection.

---

### 9.3 Chunked Arena String Interner (`Symbol32`)

- **Target Scenario**:
  AST nodes, lexical tokens, and file paths storing 24-byte `String` handles on 64-bit platforms alongside individual heap allocations.
- **Proposed Data Structure**:
  A **Chunked Arena Interner** (similar to `lasso` or `rodeo`) returning 4-byte `NonZeroU32` handles (`Symbol`).
- **Projected Advantage**:
  Reduces token descriptor footprint by $6\times$ (24 bytes to 4 bytes), improving L1/L2 cache occupancy during dynamic programming and tokenization.
