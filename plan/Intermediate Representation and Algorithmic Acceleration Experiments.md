# Intermediate Representation and Algorithmic Acceleration Experiments

## Roadmap & Status

- [ ] **Step 1 (Experiment)** — [Parallel and Chunk-Hash Rename Detection in `diffuse-git`](#step-1-experiment--parallel-and-chunk-hash-rename-detection-in-diffuse-git)
- [ ] **Step 2 (Experiment)** — [Unified Interned Token Stream and Pruned/Banded Gotoh DP](#step-2-experiment--unified-interned-token-stream-and-prunedbanded-gotoh-dp)
- [ ] **Step 3 (Experiment)** — [Direct Stateful ANSI Emission and Zero-Allocation Visual Slicing](#step-3-experiment--direct-stateful-ansi-emission-and-zero-allocation-visual-slicing)
- [ ] **Step 4 (Experiment)** — [Flattening Per-Row Run Allocations and Fused One-Shot Emission](#step-4-experiment--flattening-per-row-run-allocations-and-fused-one-shot-emission)
- [ ] **Step 5 (Experiment)** — [Single-Probe Identifier Classification and Salience Lookup in `diffuse-syntax`](#step-5-experiment--single-probe-identifier-classification-and-salience-lookup-in-diffuse-syntax)
- [ ] **Step 6 (Experiment)** — [Precomputed Row Metadata Shared Across Move Relocation and Collapse](#step-6-experiment--precomputed-row-metadata-shared-across-move-relocation-and-collapse)
- [ ] **Step 7 (Experiment)** — [Direct Wire Row Serialization and Pre-Batched Run Emission](#step-7-experiment--direct-wire-row-serialization-and-pre-batched-run-emission)
- [ ] **Step 8 (Action)** — [Promote Validated Experiment Winners into Production Implementations](#step-8-action--promote-validated-experiment-winners-into-production-implementations)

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

---

## Step 2 (Experiment) — Unified Interned Token Stream and Pruned/Banded Gotoh DP

- **Hypothesis**: Sharing a single per-line-pair interned token representation (dense `u32` IDs plus precomputed per-token bitflags and Dyck state) across anchor extraction, Gotoh DP, and Level-B filtering — combined with safe common prefix/suffix pruning or exact banded/branch-and-bound Gotoh DP — will cut `raw_lcs_dp_into` + interning + tokenization + subword-neighbor CPU (`~23%` of `pipe --json`) by `35–55%` with zero output divergence.
- **Falsifier**: Even a single differing `(old_idx, new_idx)` alignment pair or run boundary across all golden corpora or the 384-file `HEAD~200..HEAD` diff (for example, caused by affine gap-open costs, `run_len` continuation bonuses, or Dyck depth ties behaving differently when prefixes/suffixes are stripped or bands are bounded).
- **Competing Variants**:
  1. **Unified Interned Token Context (Zero Algorithmic Change)**: Intern `(ot, nt)` exactly once in `AlignmentTape::from_texts_with_cap`, precomputing per-token flags (`is_ws`, `is_alnum`, `is_subword`, `next_contiguous_subword`, `is_delim`, `is_func_word`) and feeding the same `ids_a`/`ids_b`/flags into both `entropy_anchors_with_dyck` and `raw_lcs_dp_into` (eliminating duplicate interning and repeated `are_contiguous_subwords` / `subword_neighbor_flags` calls).
  2. **Context-Preserving Prefix/Suffix Trimming + Unified Context**: Before calling unanchored `raw_lcs_dp_into`, strip identical leading/trailing token runs that cannot participate in cross-boundary `run_len` or subword-cohesion tie changes (preserving exact `prev_a`/`prev_b`/`next_a`/`next_b` lookahead and verifying boundary safety conditions), reducing DP grid area $(n \times m)$ to $((n - p - s) \times (m - p - s))$.
  3. **Exact Iterative-Widening Banded Gotoh DP**: Run Gotoh DP inside a diagonal band `|i - j| <= B` (starting at `B = max(|n - m| + 8, 16)`) with an exact upper-bound optimality certificate (if the maximum possible score outside the band cannot beat the best in-band score, stop immediately; otherwise double `B` up to full DP). Mathematically guaranteed optimal while skipping off-diagonal work on long lines.
- **Probe**: Prototype all three variants uncommitted, assert exact pair-for-pair equality against the baseline Gotoh DP across all unit tests, all 23 golden corpora, and the 384-file `HEAD~200..HEAD` SHA-256 suite, and record `perf` sample counts and median-of-3 timings.

---

## Step 3 (Experiment) — Direct Stateful ANSI Emission and Zero-Allocation Visual Slicing

- **Hypothesis**: Replacing the two-pass ANSI rendering pipeline (format raw SGR codes into `line_buf` → re-parse every escape sequence in `write_optimized_ansi_line` + `memchr_aligned`, **~8.6% of `--color=always` CPU**) with a single-pass stateful SGR delta writer — and eliminating intermediate `r.text()` `String` concatenation plus `slice_by_visual_width` / `Graphemes::next` heap allocations (**~6.6% of `--color=always` CPU**) — will cut `pipe --color=always` and `gix --color=always` CPU by `15–22%` with byte-for-byte identical ANSI output.
- **Falsifier**: Any single byte difference in ANSI escape ordering, redundant reset emission, wrapping break column, tab expansion, or wide-grapheme truncation across `.pager.render.{dark,light,raw}.txt` goldens or the `HEAD~200..HEAD` `--color=always` / `--raw` SHA-256 outputs.
- **Competing Variants**:
  1. **Direct Stateful SGR Emitter (`AnsiState` Delta Writer)**: Track `(fg, bg, bold, italic, underline, strike)` directly inside row/header/divider emission and write minimal SGR transitions straight into the file output buffer, bypassing `line_buf` and `write_optimized_ansi_line` entirely.
  2. **Zero-Allocation `OutputRun` Width & Slice Streaming**: Compute visual display width and slice wrapped segments directly over `&[OutputRun]` slices (using a fast ASCII/single-byte path and writing sliced substrings directly into `out: &mut String` without allocating `r.text()` or per-run `slice_by_visual_width` `String`s).
  3. **Combined Stateful SGR Writer + Zero-Allocation Run Streaming**: Fuse Variants 1 and 2 into one direct `&[OutputRun] -> out` pass with zero intermediate string allocations and zero ANSI re-parsing.
- **Probe**: Prototype each variant uncommitted and diff byte-for-byte against all `.pager.render.{dark,light,raw}.txt` golden files (including side-by-side, expanded-mods, wrapped Unicode/CJK, and tab-heavy fixtures) and the pinned `HEAD~200..HEAD` `--color=always` SHA-256 hash; measure `perf` samples and median-of-3 wall/user times.

---

## Step 4 (Experiment) — Flattening Per-Row Run Allocations and Fused One-Shot Emission

- **Hypothesis**: Eliminating the `126,380+` per-row `Vec<OutputRun>` heap allocations (and, in one-shot CLI modes, bypassing intermediate `Vec<OutputHunk>` / `Vec<OutputRow>` materialization altogether) will eliminate a large fraction of the remaining `13.1%` allocator and `memmove`/`memcpy` overhead in `pipe --json` / `--jsonl` / `--color=always` while preserving identical wire and terminal output.
- **Falsifier**: Regression in `OutputRow` struct size/cache locality (if inline `SmallVec` bloat slows cloning or TUI scrolling), increased peak RSS, or any divergence in `counts.mods`, indent-only `Mod → Ctx` reclassification, or JSON/ANSI output.
- **Competing Variants**:
  1. **Inline Small Run Storage (`SmallVec<[OutputRun; 4]>`)**: Replace `OutputRow::runs: Vec<OutputRun>` with `SmallVec<[OutputRun; 4]>` (median row has `4.2` runs; eliminates ~55–65% of per-row `Vec` heap alloc/free pairs while keeping `OutputRow` self-contained).
  2. **Per-File Flat Run Slab (`Vec<OutputRun>` + `Range<u32>`)**: Keep `OutputRow` compact (16–24 bytes) by storing all runs for a file in a single contiguous `Vec<OutputRun>` owned by `OutputFile` (or `OutputHunk`), reducing `126,380` allocations to `384` (one per file) with superior cache prefetching during serialization and rendering.
  3. **Fused One-Shot Row Streaming (Bypass `OutputFile` Materialization)**: In CLI one-shot modes (`--jsonl`, `--json`, `--color=always`), reuse a single thread-local `Vec<OutputRun>` scratch buffer per worker thread: classify each row → canonicalize in-place → serialize JSON/JSONL or render ANSI directly into the per-file byte buffer → clear scratch, never allocating a per-row `Vec<OutputRun>` or `OutputRow` heap tree at all.
- **Probe**: Prototype Variants 1, 2 (scoped to `OutputHunk` or internal pipeline), and 3 uncommitted on `HEAD~200..HEAD` and the golden suite; measure wall time, user CPU, peak RSS (`/usr/bin/time -v` or `/proc/self/status` VmHWM), and TUI memory footprint, and verify 9/9 SHA-256 matches.

---

## Step 5 (Experiment) — Single-Probe Identifier Classification and Salience Lookup in `diffuse-syntax`

- **Hypothesis**: Replacing repeated sorted-slice `binary_search` calls (`sorted_contains` across `keywords`, `types`, `constants`, `non_salient`, contributing the bulk of `__memcmp_avx2_movbe`'s `4.83%` plus `is_non_salient`'s `0.94%` in `pipe --json`) with a single-probe static lookup table per `LangProfile` will cut syntax classification and salience-checking CPU by `40–60%` with zero classification differences.
- **Falsifier**: Any differing `TokenColor` or `is_non_salient` classification across all language profiles (Rust, TypeScript, JavaScript, Python, Go, C/C++, Zig, Java, Shell, SQL, YAML, JSON, Markdown) or any golden corpus, or binary size bloat exceeding ~50 KiB.
- **Competing Variants**:
  1. **Length + First-Byte Bitmask Pre-Filter**: Precompute a `const u64` length mask and `const [u64; 2]` ASCII first-byte mask per sorted table so non-matching identifiers reject in 2 bitwise ops before touching `binary_search`.
  2. **Fused Single-Probe Static Table (`phf` or Length-Bucketed Jump Table)**: Combine `keywords`, `types`, `constants`, and `non_salient` per language into a single compile-time lookup returning `(TokenColor, bool /* non_salient */)` in at most 1 probe and 0–1 `memcmp`.
  3. **Runtime OnceLock `FxHashMap` Built Lazily per `LangProfile`**: Initialize a flat `FxHashMap<&'static str, IdentInfo>` once per active language profile on first use (zero build-script or proc-macro dependencies, $O(1)$ lookup per identifier).
- **Probe**: Exhaustively test all identifiers extracted from all 23 golden corpora plus `HEAD~200..HEAD` against every `LangProfile` to assert 100% classification equivalence across all three variants; compare `perf` `__memcmp_avx2_movbe` sample counts, compile time, binary size, and median-of-3 release wall/user times.

---

## Step 6 (Experiment) — Precomputed Row Metadata Shared Across Move Relocation and Collapse

- **Hypothesis**: Computing normalized row metadata once per hunk/file — specifically ASCII-fast-path trimmed byte bounds (`trimmed_start..trimmed_end`), content hash, delimiter classification, and `is_salient_move_line` — and sharing it across `mark_cross_cluster_moves`, `collapse_hunk_rows`, `mark_moves`, and `absorb_mov_tails` will eliminate most of `<str>::trim_matches::<char::is_whitespace>` (`2.23%`), `is_salient_move_line` (`1.58%`), and `PreparedRow::build` (`0.84%`) with identical move and collapse results.
- **Falsifier**: Any difference in whitespace trimming on non-ASCII Unicode whitespace characters (e.g., NBSP `\u{00A0}`, ideographic space `\u{3000}`) or any stale metadata after row mutation/collapse altering move boundaries or peer groups.
- **Competing Variants**:
  1. **ASCII-Fast-Path `trim_ascii_or_unicode` Helper**: Replace hot `.trim()` calls with an inline ASCII byte-trim fast path that falls back to `str::trim()` only when leading/trailing bytes are `>= 0x80` (zero representation change).
  2. **Per-Hunk Precomputed Row Metadata Table**: Compute a compact `RowMeta { trim_range, hash, is_salient, is_exact_close }` slice once before move/collapse passes and pass it into `hunk_row_clusters_salient`, move candidate filtering, and `PreparedRow::build`, updating entries only for newly synthesized rows.
  3. **Interned Line Signatures Across Move Passes**: Map unique trimmed line strings across all hunks in a file to dense `u32` line IDs once before `mark_cross_cluster_moves`, turning cross-hunk exact/salience comparisons in `moves.rs` into `u32` lookups and eliminating repeated string hashing and trimming.
- **Probe**: Prototype all three variants uncommitted, add explicit non-ASCII whitespace edge-case tests, and validate 100% identical outputs across all 23 golden corpora and `HEAD~200..HEAD` SHA-256 hashes alongside `perf` sample reductions.

---

## Step 7 (Experiment) — Direct Wire Row Serialization and Pre-Batched Run Emission

- **Hypothesis**: Replacing `serde_json`'s generic per-field/per-run trait serializer on `OutputRow` / `BatchedRunsRef` (`format_escaped_str` `2.32%` + `BatchedRunsRef::serialize` `2.04%` = `4.36%` of `pipe --json` CPU) with a direct byte-buffer JSON writer using a fast ASCII no-escape bulk copy — and optionally emitting pre-batched runs directly from `canonicalize_runs_owned` so serialization skips re-running `for_each_compressed_batch` — will cut JSON/JSONL serialization CPU by `40–65%` with byte-for-byte identical wire output.
- **Falsifier**: Any JSON escaping bug (control characters `< 0x20`, `"`, `\`, UTF-8 multi-byte sequences), key ordering difference, optional-field omission mismatch (`ol`/`nl`/`r`/`w`/`g`/`ms`), or batch-splitting divergence against `serde_json::to_vec` on any golden `.wire.jsonl` or `HEAD~200..HEAD`.
- **Competing Variants**:
  1. **Fast-Copy Direct JSON Row Writer**: Serialize `OutputRow` and `BatchedRunsRef` directly into `&mut Vec<u8>` (scanning chunks with a 64-bit SWAR / byte-table escape check so clean runs `extend_from_slice` in one `memcpy`), keeping `serde::Deserialize` unchanged.
  2. **Skip Redundant Re-Compression During Wire Serialization**: Since `build_hunk_output_row` already calls `canonicalize_runs_owned` (guaranteed coalesced and whitespace-absorbed), add a direct batch-streaming serializer over already-canonical `runs` (validated by a `debug_assert!` in dev/test builds) without constructing temporary `SmallVec<SyntaxRunRef>` buffers during serialization.
  3. **Combined Direct Row Writer + Zero-Recompression Streaming**: Fuse Variants 1 and 2 so `OutputRow` writes straight from canonical `&[OutputRun]` into `&mut Vec<u8>` in a single linear scan.
- **Probe**: Prototype all three variants uncommitted, verify byte-for-byte SHA-256 identity against `serde_json` across all 23 golden `.wire.jsonl` files, fuzz/edge-case test control-char & quote escaping, and measure `pipe --json` / `pipe --jsonl` wall and CPU times.

---

## Step 8 (Action) — Promote Validated Experiment Winners into Production Implementations

*Pending resolution of Steps 1–7.*

As each Experiment completes its empirical probe and corpus-wide evaluation, winning variants (proven byte-for-byte identical on all 23 golden corpora and the 9-mode `HEAD~200..HEAD` SHA-256 harness, with measurable release speedup) will be promoted into dedicated, independently committed Actions here, while non-viable or divergent variants will be pivoted or retired per [`Plan Guidelines.md`](Plan%20Guidelines.md).
