# Intermediate Representation and Algorithmic Acceleration Experiments

## Roadmap & Status

- [x] **Step 1 (Experiment)** — [Parallel and Chunk-Hash Rename Detection in `diffuse-git`](#step-1-experiment--parallel-and-chunk-hash-rename-detection-in-diffuse-git) *(promoted → Step 8)*
- [x] **Step 2 (Experiment)** — [Unified Interned Token Stream and Pruned/Banded Gotoh DP](#step-2-experiment--unified-interned-token-stream-and-prunedbanded-gotoh-dp) *(pivoted → Step 11)*
- [x] **Step 3 (Experiment)** — [Direct Stateful ANSI Emission and Zero-Allocation Visual Slicing](#step-3-experiment--direct-stateful-ansi-emission-and-zero-allocation-visual-slicing) *(pivoted → Step 12)*
- [x] **Step 4 (Experiment)** — [Flattening Per-Row Run Allocations and Fused One-Shot Emission](#step-4-experiment--flattening-per-row-run-allocations-and-fused-one-shot-emission) *(dropped)*
- [x] **Step 5 (Experiment)** — [Single-Probe Identifier Classification and Salience Lookup in `diffuse-syntax`](#step-5-experiment--single-probe-identifier-classification-and-salience-lookup-in-diffuse-syntax) *(pivoted → Step 10)*
- [x] **Step 6 (Experiment)** — [Precomputed Row Metadata Shared Across Move Relocation and Collapse](#step-6-experiment--precomputed-row-metadata-shared-across-move-relocation-and-collapse) *(promoted → Step 9)*
- [x] **Step 7 (Experiment)** — [Direct Wire Row Serialization and Pre-Batched Run Emission](#step-7-experiment--direct-wire-row-serialization-and-pre-batched-run-emission) *(dropped)*
- [x] **Step 8 (Action)** — [Parallel Pruned Rename Detection in `diffuse-git`](#step-8-action--parallel-pruned-rename-detection-in-diffuse-git)
- [x] **Step 9 (Action)** — [ASCII Fast-Path Trimming in Move and Collapse Passes](#step-9-action--ascii-fast-path-trimming-in-move-and-collapse-passes)
- [x] **Step 10 (Action)** — [Fused Non-Salient Lookup in `diffuse-syntax`](#step-10-action--fused-non-salient-lookup-in-diffuse-syntax)
- [x] **Step 11 (Action)** — [Shared Interned Token IDs Between Anchoring and Gotoh DP](#step-11-action--shared-interned-token-ids-between-anchoring-and-gotoh-dp)
- [ ] **Step 12 (Action)** — [Allocation-Free Visual Slicing in `diffuse-render`](#step-12-action--allocation-free-visual-slicing-in-diffuse-render)

---

## Executive Summary

Following the structural optimizations completed through commit `a17a13a` (OID-direct parallel `diffuse-git` streaming, `CompactString` inline runs, lazy `raw_hunks`, zero-copy snapshots, 2-row / 1-byte-traceback Gotoh DP, parallel worker-mapped rendering, streaming JSON, and a unified Rayon thread pool), release wall times on the 384-file `HEAD~200..HEAD` (5.1 MB, 126,380 rows) benchmark reached `0.258s` (`pipe --json`), `0.262s` (`pipe --jsonl`), `0.267s` (`pipe --markdown`), `0.398s` (`pipe --color=always`), and `0.858s–1.018s` across native `gix` modes.

Post-`a17a13a` CPU profiling (`perf record -F 999`) reveals that the remaining runtime is dominated not by micro-level inefficiencies, but by **intermediate computation and representation boundaries** across the pipeline:

1. **Single-threaded rename similarity in `gix`** (`gix_imara_diff::Myers::run` + `Interner<&[u8]>::intern` + preprocessing = **~32.5% of total `gix --json` CPU**, accounting for most of the remaining gap between `gix` `~0.90s` and `pipe` `~0.26s`).
2. **Repeated per-stage tokenization, re-interning, and unpruned $O(nm)$ Gotoh DP** (**~23% of `pipe --json` CPU**).
3. **Two-stage ANSI generation and post-hoc SGR re-parsing**, plus per-row string materialization and grapheme slicing (**~18% of `pipe --color=always` CPU**).
4. **Per-row `Vec<OutputRun>` heap allocations and full `OutputFile` tree materialization** in one-shot CLI modes (**~13% of `pipe --json` CPU** in allocator and memory copy overhead).
5. **Repeated binary-search `memcmp` scans** during syntax keyword/type/salience classification (**~7.4% of `pipe --json` CPU**).
6. **Repeated Unicode `.trim()` and salience recomputation** across move detection and collapse passes (**~4.7% of `pipe --json` CPU**).
7. **Generic `serde_json` trait dispatch and re-batching** during wire serialization (**~4.4% of `pipe --json` CPU**).

Unlike strictly local refactors, each of these opportunities alters **intermediate data representations or internal calculation strategies** (for example, changing how candidate pairs are pruned, how SGR transitions are tracked during emission, or how rename candidates are scored) while aiming to preserve **byte-for-byte identical final output**. This plan therefore structures every opportunity as an empirical **Experiment** first. Only variants empirically proven to preserve output identity (or surface strictly explainable, zero-regression boundary behavior reviewed under `tests/AGENTS.md`) are promoted into final production **Actions**.

### Governing Invariant

> **Strict Output Equivalence**: Every promoted internal structural or algorithmic optimization must produce **byte-for-byte identical output** on all frozen golden corpora (`tests/golden/*`: `.wire.jsonl`, `.pager.render.{dark,light,raw}.txt`, `.tui.*.render.*.txt`, `.markdown.md`) and across all 9 pinned SHA-256 verification outputs on the 384-file repository range `19258749a718..734664234f8e`, unless an explicit, human-reviewed golden improvement is approved under [`tests/AGENTS.md`](../tests/AGENTS.md).

### Outcome of the Experiments

Probing showed that the post-`a17a13a` CPU profile is flat: outside `gix` rename detection, no single stage exceeds ~8% of `pipe --json` CPU, and the hypothesized gains for Steps 2–7 were overstated by 2–10×. Only Step 1 yields a large improvement (native `gix` modes: wall `0.93s → 0.26s`, user `1.55s → 0.86s`). Steps 9–12 are individually small (2–4% CPU each, ~10% combined) and are ordered by benefit-to-risk ratio. Steps 4 and 7 were retired because their measured upper bounds (≤1% and ≤4.7% CPU, the latter partially off the critical path in worker-mapped serialization) do not justify their API churn against a frozen wire contract.

---

## Baseline Validation Matrix (`a17a13a`, 4-Core Linux Release)

Every Experiment below is evaluated against both the frozen golden suite (`crates/diffuse/tests/golden.rs`) and the pinned 384-file range `19258749a718fd1ec31443c130e25bfe3a5ac53b..734664234f8e3d16b5bd9eedfc35543939b96b58`:

| Target | Mode | Baseline Median (`a17a13a`) | Pinned SHA-256 Prefix | Top Remaining `perf` Share |
|---|---|---:|---|---|
| `pipe` (5.1 MB) | `--json` | `0.258s` (`0.839u`, `0.052s`) | `a8ff37d10954` | DP + intern/tokenize `~23%`, alloc/copy `~13%`, `memcmp` `~4.8%`, JSON ser `~4.4%` |
| `pipe` (5.1 MB) | `--jsonl` | `0.262s` (`0.866u`, `0.042s`) | `4fb602caa899` | Same core engine + JSONL serialization |
| `pipe` (5.1 MB) | `--markdown` | `0.267s` (`0.835u`, `0.054s`) | `4eea28fe91f5` | Same core engine + Markdown emission |
| `pipe` (5.1 MB) | `--color=always` | `0.398s` (`1.174u`, `0.045s`) | `b7374e50ad99` | `write_optimized_ansi_line` + `memchr` + `slice_by_visual_width` + `Graphemes` `~18%` |
| `gix` (384 files) | `--json` | `1.004s` (`1.606u`, `0.088s`) | `fb62b8cfc575` | `gix_imara_diff::Myers::run` + `Interner` + preprocess `~32.5%` |
| `gix` (384 files) | `--jsonl` | `0.905s` (`1.556u`, `0.090s`) | `91f0ed7c2b61` | Same `gix` tree-diff rename phase |
| `gix` (384 files) | `--color=always` | `1.018s` (`1.758u`, `0.084s`) | `96d0a8e2ac1d` | `gix` rename phase + ANSI render pipeline |
| `gix` (384 files) | `--markdown` | `0.858s` (`1.491u`, `0.072s`) | `3810a9efebae` | `gix` rename phase + Markdown emission |
| `gix` (`--jobs 1`) | `--json` | — | `fb62b8cfc575` | Determinism and deadlock-freedom check |

---

## Step 1 (Experiment) — Parallel and Chunk-Hash Rename Detection in `diffuse-git`

- **Hypothesis**: Replacing `gix`'s single-threaded `diff_tree_to_tree` Myers-based rename similarity tracker (`~32.5%` of total `gix --json` CPU, running serially before parallel file diffing begins) with parallelized rename detection over tree-diff additions and deletions will reduce native `gix` wall time by `35–55%` (from `~0.90–1.00s` toward `~0.45–0.55s`) while producing identical rename pairings and final wire output.
- **Falsifier**: Any rename pairing mismatch relative to `gix::Repository::diff_tree_to_tree` (missed rename, spurious rename, or altered tie-break among equal-similarity candidates) on `HEAD~200..HEAD`, multi-commit repository histories, or `diffuse-git` rename tests; or negligible wall-time improvement if tree traversal rather than rename similarity dominates.
- **Competing Variants**:
  1. **Exact-OID + Parallel Rayon Myers**: Disable `gix` built-in rewrites during `diff_tree_to_tree` (collecting raw additions/deletions in milliseconds), resolve exact-OID identical-blob renames in $O(D + A)$, then evaluate remaining size-filtered `(del, add)` candidate pairs in parallel on Rayon using `gix_imara_diff` with the exact same similarity threshold (`50%`) and tie-break order.
  2. **Git-Style 64-Byte Chunk-Hash Fingerprint (Parallel)**: Match `git diff`'s `diffcore-delta` algorithm — compute 64-byte chunk/line hash tables per deleted and added blob in parallel, score candidate pairs in $O(|C_d| + |C_a|)$ arithmetic without running Myers DP at all, and fall back to exact Myers only for borderline scores within `±2%` of the `50%` threshold.
  3. **Size-Filtered Parallel Myers with Shared Interner Reuse**: Retain Myers scoring for all non-exact candidates, but reuse a single per-worker `Interner` and pre-intern each deleted/added blob once rather than re-interning every `(del, add)` pair $D \times A$ times.
- **Probe**: Time `status_commit_range` in isolation on `HEAD~200..HEAD` (plus 3 additional ranges across repository history with heavy renames/deletes) to confirm the exact serial share, then prototype all three variants uncommitted and compare emitted `Vec<GitFileStatus>` (paths, statuses, rename pairs, ordering) and pinned `gix` SHA-256 outputs plus median-of-3 wall/user times against `a17a13a`.

- **Result — Promote → Step 8 (Action)**: Variant 2's approximation was dropped; Variant 1 with an exact line-multiset bound was adopted (Variant 3's interner reuse is subsumed because only survivors reach Myers).
  - `gix`'s tracker has no size or content pre-filter: on `19258749a718..734664234f8e` (195 deleted/added candidates → 8,580 pairs) `diff_tree_to_tree` with rewrites takes **626 ms**; with rewrites disabled it takes **2.3 ms**.

  | Variant | Rename phase | Myers calls | `gix --json` wall / user | Output |
  |---|---:|---:|---:|---|
  | baseline (`gix` rewrites) | 626 ms | 8,580 | `0.93s / 1.55s` | reference |
  | size bound only, parallel Myers | 69 ms | 1,963 | `0.32s / 1.06s` | identical |
  | **size + exact line-multiset byte bound** | **24 ms** | **9** | **`0.263s / 0.86s`** | identical |
  | 64-byte chunk estimate, `±5%` Myers fallback | 22 ms | 6 | `0.26s / 0.85s` | identical on this range, approximate in principle |

  - The multiset bound is exact: every line Myers can match occurs in both files, so `Σ min(count_old, count_new) × line_len ≤ old_len` upper-bounds the retained bytes; pairs whose bound divided by `max(old_len, new_len)` is below `0.5` cannot reach the threshold. It prunes 1,954 of the 1,963 size survivors with no approximation, so the chunk estimate adds nothing but risk.
  - Identity: `--json` and `--color=always` SHA-256 match the pinned values and the baseline on `HEAD~50..HEAD`, `HEAD~100..HEAD~50`, and `HEAD~300..HEAD~150`.
  - **Surprise (mismatch on `HEAD~500..HEAD~300`)**: `gix` emits one extra directory-level `Rewrite` (`crates/diffuse-core/src/algo` → `crates/diffuse-algo`, mode `40000`, zero hunks), produced by its relation-id directory matching (`emit_child_renames_matching_identity` / `match_renamed_directories`); the prototype skipped tree entries and omitted it. Current production output therefore contains this directory entry as a file-level `renamed` record.
  - **Invariant learned**: pairing must replay the tracker's sequential greedy order exactly (ids-then-location sort, exact-OID pass preferring same basename, then best-similarity with same-basename tie-break, then unmatched entries sorted by location); only the *scoring* of candidate pairs may be parallelized or pruned.

---

## Step 2 (Experiment) — Unified Interned Token Stream and Pruned/Banded Gotoh DP

- **Hypothesis**: Sharing a single per-line-pair interned token representation (dense `u32` IDs plus precomputed per-token bitflags and Dyck state) across anchor extraction, Gotoh DP, and Level-B filtering — combined with safe common prefix/suffix pruning or exact banded/branch-and-bound Gotoh DP — will cut `raw_lcs_dp_into` + interning + tokenization + subword-neighbor CPU (`~23%` of `pipe --json`) by `35–55%` with zero output divergence.
- **Falsifier**: Even a single differing `(old_idx, new_idx)` alignment pair or run boundary across all golden corpora or the 384-file `HEAD~200..HEAD` diff (for example, caused by affine gap-open costs, `run_len` continuation bonuses, or Dyck depth ties behaving differently when prefixes/suffixes are stripped or bands are bounded).
- **Competing Variants**:
  1. **Unified Interned Token Context (Zero Algorithmic Change)**: Intern `(ot, nt)` exactly once in `AlignmentTape::from_texts_with_cap`, precomputing per-token flags (`is_ws`, `is_alnum`, `is_subword`, `next_contiguous_subword`, `is_delim`, `is_func_word`) and feeding the same `ids_a`/`ids_b`/flags into both `entropy_anchors_with_dyck` and `raw_lcs_dp_into` (eliminating duplicate interning and repeated `are_contiguous_subwords` / `subword_neighbor_flags` calls).
  2. **Context-Preserving Prefix/Suffix Trimming + Unified Context**: Before calling unanchored `raw_lcs_dp_into`, strip identical leading/trailing token runs that cannot participate in cross-boundary `run_len` or subword-cohesion tie changes (preserving exact `prev_a`/`prev_b`/`next_a`/`next_b` lookahead and verifying boundary safety conditions), reducing DP grid area $(n \times m)$ to $((n - p - s) \times (m - p - s))$.
  3. **Exact Iterative-Widening Banded Gotoh DP**: Run Gotoh DP inside a diagonal band `|i - j| <= B` (starting at `B = max(|n - m| + 8, 16)`) with an exact upper-bound optimality certificate (if the maximum possible score outside the band cannot beat the best in-band score, stop immediately; otherwise double `B` up to full DP). Mathematically guaranteed optimal while skipping off-diagonal work on long lines.
- **Probe**: Prototype all three variants uncommitted, assert exact pair-for-pair equality against the baseline Gotoh DP across all unit tests, all 23 golden corpora, and the 384-file `HEAD~200..HEAD` SHA-256 suite, and record `perf` sample counts and median-of-3 timings.

- **Result — Pivot → Step 11 (Action)**: Variants 2 and 3 dropped; Variant 1 retained in reduced form.
  - DP statistics on the 5.1 MB patch: **56,527** Gotoh calls, **3.94 M** cells total (mean 70 cells/call); only **2,232** calls exceed 400 cells (1.68 M cells). Per-call overhead (tokenization, interning, flag recomputation) dominates over grid area, so grid-area reductions have a low ceiling.
  - Variant 2 (common prefix/suffix trimming) **diverges**: `--json` output differs from the first affected hunk (byte 52,054). Trimming removes lookahead and `i + 1 == n`/`j + 1 == m` container checks, `run_len` continuation bonuses, and whitespace-kind context, all of which depend on tokens adjacent to the trimmed boundary. Even if it were exact, it would only remove 37% of cells (~2–3% CPU).
  - Variant 3 (banded DP) is bounded by the same share: only 1.68 M cells lie in calls where a band could pay off (≤ ~3% CPU), and the Gotoh recurrence with `run_len` tie-breaks has no cheap optimality certificate. Dropped without implementation.
  - Variant 1 (single interning shared with anchor extraction, no algorithmic change): hashes identical; `pipe --json` user `0.878s → 0.839s` (**−4%**, noisy), real within noise.
  - **Invariant learned**: Gotoh scores are boundary-dependent, so any sub-interval reduction must preserve the exact adjacent-token context; interning and metadata may be shared, but the DP grid may not be altered.

---

## Step 3 (Experiment) — Direct Stateful ANSI Emission and Zero-Allocation Visual Slicing

- **Hypothesis**: Replacing the two-pass ANSI rendering pipeline (format raw SGR codes into `line_buf` → re-parse every escape sequence in `write_optimized_ansi_line` + `memchr_aligned`, **~8.6% of `--color=always` CPU**) with a single-pass stateful SGR delta writer — and eliminating intermediate `r.text()` `String` concatenation plus `slice_by_visual_width` / `Graphemes::next` heap allocations (**~6.6% of `--color=always` CPU**) — will cut `pipe --color=always` and `gix --color=always` CPU by `15–22%` with byte-for-byte identical ANSI output.
- **Falsifier**: Any single byte difference in ANSI escape ordering, redundant reset emission, wrapping break column, tab expansion, or wide-grapheme truncation across `.pager.render.{dark,light,raw}.txt` goldens or the `HEAD~200..HEAD` `--color=always` / `--raw` SHA-256 outputs.
- **Competing Variants**:
  1. **Direct Stateful SGR Emitter (`AnsiState` Delta Writer)**: Track `(fg, bg, bold, italic, underline, strike)` directly inside row/header/divider emission and write minimal SGR transitions straight into the file output buffer, bypassing `line_buf` and `write_optimized_ansi_line` entirely.
  2. **Zero-Allocation `OutputRun` Width & Slice Streaming**: Compute visual display width and slice wrapped segments directly over `&[OutputRun]` slices (using a fast ASCII/single-byte path and writing sliced substrings directly into `out: &mut String` without allocating `r.text()` or per-run `slice_by_visual_width` `String`s).
  3. **Combined Stateful SGR Writer + Zero-Allocation Run Streaming**: Fuse Variants 1 and 2 into one direct `&[OutputRun] -> out` pass with zero intermediate string allocations and zero ANSI re-parsing.
- **Probe**: Prototype each variant uncommitted and diff byte-for-byte against all `.pager.render.{dark,light,raw}.txt` golden files (including side-by-side, expanded-mods, wrapped Unicode/CJK, and tab-heavy fixtures) and the pinned `HEAD~200..HEAD` `--color=always` SHA-256 hash; measure `perf` samples and median-of-3 wall/user times.

- **Result — Pivot → Step 12 (Action)**: The direct SGR emitter rewrite is dropped; allocation-free visual slicing is retained.
  - Upper bound for Variant 1, measured by bypassing `write_optimized_ansi_line` entirely (output grows 8.6%, 27.1 MB → 29.4 MB, so the bound is slightly pessimistic): `pipe --color=always` user `1.217s → 1.123s` (**−7.7%**), real `0.397s → 0.370s` (−6.8%). The hypothesized 15–22% is falsified; a real emitter still has to track state, so realistic gain is ~3–4%, confined to color modes.
  - Variant 2's targets (`runs_new_text` 0.86%, `slice_by_visual_width` 2.82%, `Graphemes::next` 2.90% partially) bound the gain at ≤ ~6.6% of color CPU, realistically 2–3%.
  - The direct emitter touches `diff/render.rs`, `diff/row.rs`, `row/segment.rs`, `diff/header.rs`, and `diff/hunk.rs` and their ~7,000 lines of golden-guarded tests for ≤ 4% gain in one mode.
  - **Invariant learned**: the post-hoc SGR optimizer is a deletion machine over a correct emitter; it costs ≤ 8% in color modes and is the safer place to keep minimality.

---

## Step 4 (Experiment) — Flattening Per-Row Run Allocations and Fused One-Shot Emission

- **Hypothesis**: Eliminating the `126,380+` per-row `Vec<OutputRun>` heap allocations (and, in one-shot CLI modes, bypassing intermediate `Vec<OutputHunk>` / `Vec<OutputRow>` materialization altogether) will eliminate a large fraction of the remaining `13.1%` allocator and `memmove`/`memcpy` overhead in `pipe --json` / `--jsonl` / `--color=always` while preserving identical wire and terminal output.
- **Falsifier**: Regression in `OutputRow` struct size/cache locality (if inline `SmallVec` bloat slows cloning or TUI scrolling), increased peak RSS, or any divergence in `counts.mods`, indent-only `Mod → Ctx` reclassification, or JSON/ANSI output.
- **Competing Variants**:
  1. **Inline Small Run Storage (`SmallVec<[OutputRun; 4]>`)**: Replace `OutputRow::runs: Vec<OutputRun>` with `SmallVec<[OutputRun; 4]>` (median row has `4.2` runs; eliminates ~55–65% of per-row `Vec` heap alloc/free pairs while keeping `OutputRow` self-contained).
  2. **Per-File Flat Run Slab (`Vec<OutputRun>` + `Range<u32>`)**: Keep `OutputRow` compact (16–24 bytes) by storing all runs for a file in a single contiguous `Vec<OutputRun>` owned by `OutputFile` (or `OutputHunk`), reducing `126,380` allocations to `384` (one per file) with superior cache prefetching during serialization and rendering.
  3. **Fused One-Shot Row Streaming (Bypass `OutputFile` Materialization)**: In CLI one-shot modes (`--jsonl`, `--json`, `--color=always`), reuse a single thread-local `Vec<OutputRun>` scratch buffer per worker thread: classify each row → canonicalize in-place → serialize JSON/JSONL or render ANSI directly into the per-file byte buffer → clear scratch, never allocating a per-row `Vec<OutputRun>` or `OutputRow` heap tree at all.
- **Probe**: Prototype Variants 1, 2 (scoped to `OutputHunk` or internal pipeline), and 3 uncommitted on `HEAD~200..HEAD` and the golden suite; measure wall time, user CPU, peak RSS (`/usr/bin/time -v` or `/proc/self/status` VmHWM), and TUI memory footprint, and verify 9/9 SHA-256 matches.

- **Result — Drop**: The premise (per-row `Vec<OutputRun>` dominating the 13% allocator share) is not supported.
  - Call-graph profiling (1,733 samples) attributes allocator work to many unrelated sites: `RawVec<Row>::grow_one` (reallocation of per-hunk row vectors), `String`/`Vec<u8>::extend_from_slice`, interning tables, and zeroed scratch buffers. The 126,380 per-row run vectors cost ~126 k malloc/free pairs ≈ 5 ms of ~840 ms CPU (**~0.6%**).
  - Variant 1 (`SmallVec<[OutputRun; 4]>`) requires changing `OutputRow`, `canonicalize_runs_owned`, `colored_runs_with_next`, and deserialization (four compile fixes at the first attempt) to avoid an alloc-then-copy; it enlarges every `OutputRow` by ≥ 4×`size_of::<OutputRun>()` for ≤ 0.6%. Variant 3 is bounded by the same share plus ~0.6% for row-vector growth.
  - **Invariant learned**: the remaining allocator overhead is diffuse; fixing it requires many small capacity hints, not one structural change, and is below the threshold for a plan step.

---

## Step 5 (Experiment) — Single-Probe Identifier Classification and Salience Lookup in `diffuse-syntax`

- **Hypothesis**: Replacing repeated sorted-slice `binary_search` calls (`sorted_contains` across `keywords`, `types`, `constants`, `non_salient`, contributing the bulk of `__memcmp_avx2_movbe`'s `4.83%` plus `is_non_salient`'s `0.94%` in `pipe --json`) with a single-probe static lookup table per `LangProfile` will cut syntax classification and salience-checking CPU by `40–60%` with zero classification differences.
- **Falsifier**: Any differing `TokenColor` or `is_non_salient` classification across all language profiles (Rust, TypeScript, JavaScript, Python, Go, C/C++, Zig, Java, Shell, SQL, YAML, JSON, Markdown) or any golden corpus, or binary size bloat exceeding ~50 KiB.
- **Competing Variants**:
  1. **Length + First-Byte Bitmask Pre-Filter**: Precompute a `const u64` length mask and `const [u64; 2]` ASCII first-byte mask per sorted table so non-matching identifiers reject in 2 bitwise ops before touching `binary_search`.
  2. **Fused Single-Probe Static Table (`phf` or Length-Bucketed Jump Table)**: Combine `keywords`, `types`, `constants`, and `non_salient` per language into a single compile-time lookup returning `(TokenColor, bool /* non_salient */)` in at most 1 probe and 0–1 `memcmp`.
  3. **Runtime OnceLock `FxHashMap` Built Lazily per `LangProfile`**: Initialize a flat `FxHashMap<&'static str, IdentInfo>` once per active language profile on first use (zero build-script or proc-macro dependencies, $O(1)$ lookup per identifier).
- **Probe**: Exhaustively test all identifiers extracted from all 23 golden corpora plus `HEAD~200..HEAD` against every `LangProfile` to assert 100% classification equivalence across all three variants; compare `perf` `__memcmp_avx2_movbe` sample counts, compile time, binary size, and median-of-3 release wall/user times.

- **Result — Pivot → Step 10 (Action)**: Variant 3's mechanism works but its runtime cache is a probe-grade shape; the production form is a profile-owned fused set.
  - `LangProfile::is_non_salient` performs up to four sequential binary searches (keywords, literals, builtin types, operator keywords) and is invoked from `line_has_salient_token`, `token_is_salient`, `similarity.rs`, and collapse projection.
  - Fused union lookup (one hash probe per call, keyed per profile): hashes identical; `pipe --json` user `0.836s → 0.817s` (**−2.3%**), real `0.251s → 0.246s`. `is_non_salient` inclusive share was 2.25% plus its `memcmp` share, so the ceiling is ~3%.
  - Variant 1 (first-byte/length pre-filter) is partially present already (`sorted_contains` rejects on the first-byte range) and was not probed separately.
  - **Invariant learned**: membership is a pure function of `(profile, word)`; fusing the four tables cannot change classification as long as the union is built from exactly those four slices.

---

## Step 6 (Experiment) — Precomputed Row Metadata Shared Across Move Relocation and Collapse

- **Hypothesis**: Computing normalized row metadata once per hunk/file — specifically ASCII-fast-path trimmed byte bounds (`trimmed_start..trimmed_end`), content hash, delimiter classification, and `is_salient_move_line` — and sharing it across `mark_cross_cluster_moves`, `collapse_hunk_rows`, `mark_moves`, and `absorb_mov_tails` will eliminate most of `<str>::trim_matches::<char::is_whitespace>` (`2.23%`), `is_salient_move_line` (`1.58%`), and `PreparedRow::build` (`0.84%`) with identical move and collapse results.
- **Falsifier**: Any difference in whitespace trimming on non-ASCII Unicode whitespace characters (e.g., NBSP `\u{00A0}`, ideographic space `\u{3000}`) or any stale metadata after row mutation/collapse altering move boundaries or peer groups.
- **Competing Variants**:
  1. **ASCII-Fast-Path `trim_ascii_or_unicode` Helper**: Replace hot `.trim()` calls with an inline ASCII byte-trim fast path that falls back to `str::trim()` only when leading/trailing bytes are `>= 0x80` (zero representation change).
  2. **Per-Hunk Precomputed Row Metadata Table**: Compute a compact `RowMeta { trim_range, hash, is_salient, is_exact_close }` slice once before move/collapse passes and pass it into `hunk_row_clusters_salient`, move candidate filtering, and `PreparedRow::build`, updating entries only for newly synthesized rows.
  3. **Interned Line Signatures Across Move Passes**: Map unique trimmed line strings across all hunks in a file to dense `u32` line IDs once before `mark_cross_cluster_moves`, turning cross-hunk exact/salience comparisons in `moves.rs` into `u32` lookups and eliminating repeated string hashing and trimming.
- **Probe**: Prototype all three variants uncommitted, add explicit non-ASCII whitespace edge-case tests, and validate 100% identical outputs across all 23 golden corpora and `HEAD~200..HEAD` SHA-256 hashes alongside `perf` sample reductions.

- **Result — Promote → Step 9 (Action)**: Variant 1 promoted; Variants 2 and 3 not pursued.
  - ASCII fast-path trim (fall back to `str::trim` when either boundary byte is ≥ `0x80`; ASCII whitespace set `' '`, `0x09..=0x0D` equals `char::is_whitespace` on ASCII, including vertical tab and form feed) substituted for all 72 `.trim()` calls in `moves.rs` and `collapse/`: `--json` and `--jsonl` SHA-256 identical; `pipe --json` user `0.848s → 0.825s` (**−2.7%**), real `0.252s → 0.247s`.
  - Variants 2 and 3 are bounded by `is_salient_move_line` (2.77% inclusive, which Step 10 also reduces) and `PreparedRow::build` (0.84%); a per-hunk metadata table or cross-hunk line interning adds invalidation risk after row mutation for ≤ ~3% more.
  - **Invariant learned**: only the Unicode-whitespace boundary can differ, and it is handled by falling back to `str::trim` when a boundary byte is non-ASCII; NBSP (`U+00A0`), `U+0085`, and ideographic space (`U+3000`) need explicit tests.

---

## Step 7 (Experiment) — Direct Wire Row Serialization and Pre-Batched Run Emission

- **Hypothesis**: Replacing `serde_json`'s generic per-field/per-run trait serializer on `OutputRow` / `BatchedRunsRef` (`format_escaped_str` `2.32%` + `BatchedRunsRef::serialize` `2.04%` = `4.36%` of `pipe --json` CPU) with a direct byte-buffer JSON writer using a fast ASCII no-escape bulk copy — and optionally emitting pre-batched runs directly from `canonicalize_runs_owned` so serialization skips re-running `for_each_compressed_batch` — will cut JSON/JSONL serialization CPU by `40–65%` with byte-for-byte identical wire output.
- **Falsifier**: Any JSON escaping bug (control characters `< 0x20`, `"`, `\`, UTF-8 multi-byte sequences), key ordering difference, optional-field omission mismatch (`ol`/`nl`/`r`/`w`/`g`/`ms`), or batch-splitting divergence against `serde_json::to_vec` on any golden `.wire.jsonl` or `HEAD~200..HEAD`.
- **Competing Variants**:
  1. **Fast-Copy Direct JSON Row Writer**: Serialize `OutputRow` and `BatchedRunsRef` directly into `&mut Vec<u8>` (scanning chunks with a 64-bit SWAR / byte-table escape check so clean runs `extend_from_slice` in one `memcpy`), keeping `serde::Deserialize` unchanged.
  2. **Skip Redundant Re-Compression During Wire Serialization**: Since `build_hunk_output_row` already calls `canonicalize_runs_owned` (guaranteed coalesced and whitespace-absorbed), add a direct batch-streaming serializer over already-canonical `runs` (validated by a `debug_assert!` in dev/test builds) without constructing temporary `SmallVec<SyntaxRunRef>` buffers during serialization.
  3. **Combined Direct Row Writer + Zero-Recompression Streaming**: Fuse Variants 1 and 2 so `OutputRow` writes straight from canonical `&[OutputRun]` into `&mut Vec<u8>` in a single linear scan.
- **Probe**: Prototype all three variants uncommitted, verify byte-for-byte SHA-256 identity against `serde_json` across all 23 golden `.wire.jsonl` files, fuzz/edge-case test control-char & quote escaping, and measure `pipe --json` / `pipe --jsonl` wall and CPU times.

- **Result — Drop**: The ceiling does not justify replacing `serde_json` on a frozen wire contract.
  - `format_escaped_str` (2.6%) plus `BatchedRunsRef::serialize` (2.14%) total **4.7%** of `pipe --json` CPU in the call-graph profile. Serialization already executes inside the parallel worker-mapped sequencer, so a 2× faster writer yields ~2.3% CPU and ≲ 1% wall.
  - A SWAR escape scan can only accelerate the `format_escaped_str` fraction (`serde_json` already uses a 256-entry byte table); skipping `for_each_compressed_batch` re-compression removes at most the 2.14% self time of `BatchedRunsRef::serialize`, and requires a `debug_assert!`-guarded canonical-run invariant across every producer of `OutputRow::runs`.
  - **Invariant learned**: wire serialization is no longer on the critical path after Milestone D; further speedups there need to beat the cost of maintaining a second serializer in lockstep with `Deserialize`.

---

## Step 8 (Action) — Parallel Pruned Rename Detection in `diffuse-git`

Expected effect: native `gix` modes `~0.93s → ~0.26s` wall and `~1.55s → ~0.86s` user on the 384-file range (−72% / −45%), with identical output.

- **Where**: `status_commit_range` in [`crates/diffuse-git/src/status.rs`](../crates/diffuse-git/src/status.rs). Call `diff_tree_to_tree` with `Some(gix::diff::Options::default())` (rewrites disabled) and resolve renames in `diffuse-git`.
- **Pairing algorithm** (replaying `gix_diff::rewrites::Tracker` exactly):
  1. Sort candidate changes by `(object id, location, kind, entry mode)`.
  2. Exact-OID pass in destination order (skipping the empty blob), preferring a same-basename source, then first in sort order; respect entry-kind compatibility (blob/link/commit).
  3. Similarity pass for the remaining non-empty blobs of kind blob, honoring the `1000 × 1000` permutation limit. Load each deleted/added blob once in parallel; for each `(deleted, added)` pair apply, in order: the exact size bound `min/max < 0.5`; the exact line-multiset bound over sorted `(line hash, line length)` signatures; and only then `gix` Myers with the tracker's byte-weighted similarity formula (`(old_len − removed_bytes) / max(old_len, new_len) ≥ 0.5`). Evaluate destinations in parallel, then replay the sequential greedy selection (highest similarity, same-basename tie-break, earliest source) to preserve sequential semantics.
  4. Emit modifications as encountered, then renames in tracker order, then unmatched additions/deletions sorted by location.
- **Directory renames**: not replicated. `gix`'s tree-level `Rewrite` entries (directory pairs synthesized from child renames, observed as a zero-hunk `renamed` entry with mode `40000` on `HEAD~500..HEAD~300`) are filtered out of `status_commit_range` ahead of this step, consistent with the existing tree-entry filtering of additions, deletions, and modifications. The new pairing therefore handles blob, link, and gitlink entries only and needs no relation-id emulation; the shared baseline for identity comparison is the filtered output.
- **Constraints**: no approximation (the 64-byte chunk estimate is rejected); binary blobs and symlink/gitlink entries participate only in exact-OID matching as in `gix`; pathspec filtering applies after pairing as today; `--jobs 1` remains deterministic.
- **Regression ranges** (add as tests where the golden submodule or fixtures permit): `HEAD~50..HEAD`, `HEAD~100..HEAD~50`, `HEAD~300..HEAD~150`, `HEAD~500..HEAD~300`, plus synthetic repositories for tie-breaks (equal similarity with and without same basename), empty-blob handling, binary blobs, exceeded limit, and directory renames.
- **Out of scope**: `status_staged` and `status_unstaged` use `gix`'s index-side rename tracking and are unaffected.

## Step 9 (Action) — ASCII Fast-Path Trimming in Move and Collapse Passes

Expected effect: `~2–3%` CPU in all modes.

- Add one shared trim helper (ASCII whitespace set `' '`, `0x09..=0x0D`; byte scan from both ends; delegate to `str::trim` whenever a boundary byte is `≥ 0x80`) and replace the hot `.trim()` call sites in [`crates/diffuse-core/src/moves.rs`](../crates/diffuse-core/src/moves.rs) and [`crates/diffuse-core/src/collapse/`](../crates/diffuse-core/src/collapse/); replace only call sites in non-test, non-cold paths.
- Unit tests for the boundary cases not covered by goldens: NBSP, `U+0085`, `U+3000`, vertical tab, form feed, empty and all-whitespace strings, and mixed ASCII/Unicode boundaries.

## Step 10 (Action) — Fused Non-Salient Lookup in `diffuse-syntax`

Expected effect: `~2–3%` CPU in all modes.

- Make `LangProfile::is_non_salient` a single lookup over the union of `keywords`, `literals`, `builtin_types`, and `operator_keywords`, owned directly by the profile (`FxHashSet<&'static str>`, populated once when each `LazyLock<LangProfile>` initializes via `finalize_non_salient`, avoiding per-call `OnceLock` atomic checks).
- Keep the individual predicates (`is_keyword`, `is_literal`, …) unchanged; add a test asserting `is_non_salient` equals the four-way disjunction for every word in every profile's four tables and for adversarial near-misses (prefixes, suffixes, case variants).

## Step 11 (Action) — Shared Interned Token IDs Between Anchoring and Gotoh DP

Expected effect: `~3–4%` CPU in all modes (single interning per line pair; optionally shared per-token flags).

- In [`crates/diffuse-core/src/tape/builder.rs`](../crates/diffuse-core/src/tape/builder.rs), pass the dense token IDs already produced by `entropy_anchors_with_dyck` into `raw_lcs_dp_into` (sliced by `offset_a`/`offset_b` for anchor-bounded sub-intervals) through an explicit context argument instead of re-interning each sub-interval in `LcsScratchArena::intern_pair`; retain `intern_pair` for callers without precomputed IDs (slot-aware collapse pairing).
- Optionally precompute `is_ws`/`is_alnum`/`is_subword`/next-contiguous flags once per line and feed them to both consumers, eliminating repeated `are_contiguous_subwords` calls (`~2%` in the profile).
- Do not trim prefixes/suffixes or band the DP (Step 2 findings): the grid and its boundary context stay unchanged.

## Step 12 (Action) — Allocation-Free Visual Slicing in `diffuse-render`

Expected effect: `~2–3%` CPU in color modes only.

- In [`crates/diffuse-render/src/row/text.rs`](../crates/diffuse-render/src/row/text.rs), return borrowed slices from `slice_by_visual_width` on the printable-ASCII, tab-free path and avoid the `r.text()` `String` per row in `render_row_line` by measuring and slicing over `&[OutputRun]` directly; keep the SGR optimizer and emitter structure unchanged.
- Golden `.pager.render.*.txt` and `.tui.*.render.*.txt` outputs must remain byte-identical; add unit tests for wide graphemes and tabs straddling a wrap boundary if not already exercised by goldens.
