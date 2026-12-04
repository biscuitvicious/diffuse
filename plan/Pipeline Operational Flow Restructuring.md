# Pipeline Operational Flow Restructuring

## Roadmap & Status

- [x] **Step 1 (Action)** — [Eliminate Quadratic `resolve_next_line` Scans and Guard Markdown Header Detection](#step-1-action--eliminate-quadratic-resolve_next_line-scans-and-guard-markdown-header-detection)
- [ ] **Step 2 (Action)** — [Hoist Per-File Lazy Snapshot Line Sets Out of Per-Cluster Collapse](#step-2-action--hoist-per-file-lazy-snapshot-line-sets-out-of-per-cluster-collapse)
- [ ] **Step 3 (Experiment)** — [Single-Pass Streaming Run Canonicalization and Monotonic Token Slicing](#step-3-experiment--single-pass-streaming-run-canonicalization-and-monotonic-token-slicing)
- [ ] **Step 4 (Experiment)** — [Batch-Mode Parallel Diff-Chunk Parsing and LPT Work Scheduling](#step-4-experiment--batch-mode-parallel-diff-chunk-parsing-and-lpt-work-scheduling)
- [ ] **Step 5 (Experiment)** — [Chunked ASCII-Run Visual Width/Slicing and Single-Pass Wrapped-Row Streaming](#step-5-experiment--chunked-ascii-run-visual-widthslicing-and-single-pass-wrapped-row-streaming)
- [ ] **Step 6 (Experiment)** — [Zero-Copy Span Storage for `cached_runs` Across Stage 3 and Stage 5](#step-6-experiment--zero-copy-span-storage-for-cached_runs-across-stage-3-and-stage-5)
- [ ] **Step 7 (Action)** — [Promote Validated Experiment Winners into Production Implementations](#step-7-action--promote-validated-experiment-winners-into-production-implementations)

---

## Executive Summary

Following the completion of [Intermediate Representation and Algorithmic Acceleration Experiments](done/Intermediate%20Representation%20and%20Algorithmic%20Acceleration%20Experiments.md) at commit `1b71d46`, native `gix` modes and piped modes now operate at comparable wall times (`0.23–0.27s` JSON/JSONL/Markdown, `0.35–0.39s` color on the 384-file / 5.1 MB benchmark range).

A 1/2/4-core scaling audit and `perf` profile at `1b71d46` reveal that remaining runtime is no longer dominated by a single hot inner loop, but by **operational-flow and cross-stage structural inefficiencies**:

1. **Super-linear cross-row and cross-hunk scans**:
   - `resolve_next_line` in [`crates/diffuse-core/src/pipeline/file.rs`](../crates/diffuse-core/src/pipeline/file.rs) executes an $O(N^2)$ forward scan over remaining rows on every deletion row (roughly 10 million wasted iterations across large deleted files in the benchmark range, `2.64%` of `pipe --json` self time), while [`for_each_line_classified_token_with_next`](../crates/diffuse-syntax/src/classifier/token.rs) evaluates `is_line_alignment_row` on every code line regardless of whether Markdown or comment-Markdown runs.
   - [`crates/diffuse-core/src/collapse/lattice.rs`](../crates/diffuse-core/src/collapse/lattice.rs) rebuilds full-file trimmed snapshot `FxHashSet<&str>`s once per declaration-bearing cluster per hunk (`O(clusters × file_lines)`), appearing as `1.45%` self time in `hashbrown::HashMap::insert` plus allocator traffic on `gix` runs.
2. **Multi-pass intermediate run materialization**:
   - [`colored_runs_with_next`](../crates/diffuse-core/src/pipeline/classify.rs) pushes 20–40 uncoalesced raw syntax tokens into a growing `Vec<OutputRun>` before [`canonicalize_runs_owned`](../crates/diffuse-core/src/wire/run.rs) immediately re-scans and collapses them back down to ~4 runs, while [`for_each_sliced_token`](../crates/diffuse-core/src/pipeline/classify.rs) re-scans `full_tokens` from index 0 on every merged run ($O(R \times T)$).
   - Stage 3 (`fill_spans`) allocates owned `String` copies in `Row::Mod::cached_runs` that Stage 5 copies again and immediately drops.
3. **Sub-linear 4-core scaling (`2.78–3.21×` on 4 cores)**:
   - Strict lowest-index scheduling in [`PriorityJobQueue`](../crates/diffuse-core/src/streaming.rs) — ideal for TUI time-to-first-screen — defers late large files (e.g. file #377, 2,582 wide ANSI/Unicode lines, and #350, 2,036 lines) to the very end of batch runs, starving worker cores during the final 40–100 ms.
   - Piped stdin diffs are parsed serially on one background thread before workers start, while file workers also contend via nested `par_iter()` calls and shared `T_STAGE` atomic counters.
4. **Mixed-ASCII grapheme fallback and per-segment re-scanning in `diffuse-render`**:
   - In `--color=always` (default width 80), `Graphemes::next` (`5.01%`) + `slice_by_visual_width` (`3.06%`) + `row_segment_spans` (`1.29%`) account for `~9.4%` of total CPU because a single non-ASCII scalar (such as `─`, `→`, or `—`) pushes the entire string through per-character `unicode_segmentation` binary searches, and every wrapped row re-runs `row_segment_spans` from column 0 per segment.

Steps 1 and 2 fix verified algorithmic complexity bugs directly as high-confidence **Actions**. Steps 3–6 are framed as lean empirical **Experiments** so that only operational restructurings proven to yield measurable wall/CPU reductions with strict byte-for-byte output equivalence are promoted into production **Actions**.

### Governing Invariant

> **Strict Output Equivalence**: Every change in this plan must preserve **byte-for-byte identical output** across all 23 frozen golden corpora (`tests/golden/*`: `.wire.jsonl`, `.pager.render.{dark,light,raw}.txt`, `.tui.*.render.*.txt`, `.markdown.md`) and all 9 pinned SHA-256 verification outputs on `19258749a718fd1ec31443c130e25bfe3a5ac53b..734664234f8e3d16b5bd9eedfc35543939b96b58` (including `--jobs 1` determinism).

---

## Baseline Validation Matrix (`1b71d46`, 4-Core Linux Release)

Benchmark range: `19258749a718fd1ec31443c130e25bfe3a5ac53b..734664234f8e3d16b5bd9eedfc35543939b96b58` (384 files, 5.1 MB patch, 126,380 rows).

| Target & Mode | `-j1` Median | `-j2` Median | `-j4` Median (Wall / User) | 4-Core Speedup | Pinned SHA-256 Prefix |
|---|---:|---:|---:|---:|---|
| `gix  --json` | `0.883s` | `0.455s` | `0.275s` / `0.834u` | `3.21×` | `fb62b8cfc575` |
| `gix  --jsonl` | — | — | `0.255s` / `0.843u` | — | `91f0ed7c2b61` |
| `gix  --color=always` | — | — | `0.387s` / `1.097u` | — | `96d0a8e2ac1d` |
| `gix  --markdown` | — | — | `0.252s` / `0.815u` | — | `3810a9efebae` |
| `pipe --json` | `0.731s` | `0.386s` | `0.243s` / `0.773u` | `3.01×` | `a8ff37d10954` |
| `pipe --jsonl` | — | — | `0.239s` / `0.765u` | — | `4fb602caa899` |
| `pipe --color=always` | `1.007s` | `0.528s` | `0.362s` / `1.012u` | `2.78×` | `b7374e50ad99` |
| `pipe --markdown` | — | — | `0.257s` / `0.806u` | — | `4eea28fe91f5` |
| `gix  --json --jobs 1` | `0.883s` | — | — | `1.00×` | `fb62b8cfc575` |

---

## Step 1 (Action) — Eliminate Quadratic `resolve_next_line` Scans and Guard Markdown Header Detection

Expected effect: `~3–4%` CPU reduction across all modes on the benchmark range, and elimination of an $O(N^2)$ scaling cliff on large deleted files and deletion-heavy hunks.

- **Where**:
  - [`crates/diffuse-core/src/pipeline/file.rs`](../crates/diffuse-core/src/pipeline/file.rs) (`map_hunk` / `resolve_next_line` and `VisibleSide::Old` context re-classification).
  - [`crates/diffuse-syntax/src/classifier/token.rs`](../crates/diffuse-syntax/src/classifier/token.rs) (`for_each_line_classified_token_with_next` / `for_each_classified_token_dyn`).
- **Algorithm**:
  1. Replace the per-row forward `h.rows[i + 1..].iter().find(|nr| nr.new_line().is_some())` scan in `map_hunk` with a single **$O(N)$ backward pre-pass** over `h.rows` producing `next_new_text: Vec<Option<&str>>` (tracking the nearest subsequent row with `new_line().is_some()`). Apply the same $O(N)$ backward pre-pass for `next_old_text` in the `VisibleSide::Old` branch.
  2. Skip `resolve_next_line` entirely for rows that never inspect `next_line` (plain `Row::Del` and `Row::MovSrc` with empty `cached_runs`).
  3. In `for_each_line_classified_token_with_next` and `for_each_classified_token_dyn`, defer evaluating `is_line_alignment_row(next_line)` until actually entering Markdown prose classification or a comment token (`for_each_comment_with_backticks`), rather than running `is_line_alignment_row` eagerly on every non-comment code line.
- **Invariant**: Markdown tables inside `.md` files and inside code doc comments (e.g. `/// | a | b |` followed by `/// |---|---|`) must classify identically; add unit tests covering deletion-heavy hunks with trailing new-side lines, pure-deletion hunks, and doc-comment table headers.

---

## Step 2 (Action) — Hoist Per-File Lazy Snapshot Line Sets Out of Per-Cluster Collapse

Expected effect: `~2–4%` CPU reduction on full-snapshot (`gix`) diffs and elimination of $O(\text{clusters} \times \text{file\_lines})$ repeated hashing on large multi-hunk files.

- **Where**:
  - [`crates/diffuse-core/src/pipeline/file.rs`](../crates/diffuse-core/src/pipeline/file.rs) (`process_single_diff_file`).
  - [`crates/diffuse-core/src/collapse/mod.rs`](../crates/diffuse-core/src/collapse/mod.rs) (`collapse_hunk_rows` and internal context threading).
  - [`crates/diffuse-core/src/collapse/lattice.rs`](../crates/diffuse-core/src/collapse/lattice.rs) (`solve_cluster_lattice`).
- **Data structure and lifecycle**:
  - Define an internal `SnapshotTrimSets<'a>` holding `old_lines: Option<&'a [&'a str]>`, `new_lines: Option<&'a [&'a str]>`, and two `OnceLock<FxHashSet<&'a str>>` caches (`old_trimmed`, `new_trimmed`).
  - Instantiate `SnapshotTrimSets` once per file in `process_single_diff_file` before hunk collapse and borrow `&SnapshotTrimSets<'_>` across all parallel `collapse_hunk_rows` calls for that file.
  - Inside `solve_cluster_lattice`, request `sets.new_trimmed()` / `sets.old_trimmed()` only when the cluster actually contains a row with `declaration_role(trim_ascii_fast(r.text())).is_some()`, preserving zero snapshot hashing for declaration-free files while guaranteeing each snapshot is hashed at most once per file.
  - Retain the existing public signature of `collapse_hunk_rows` (thin wrapper constructing a local `SnapshotTrimSets`) so external callers and unit tests remain source-compatible.
- **Invariant**: Every `PreparedRow` declaration rival check receives the exact same trimmed `FxHashSet<&str>` as today; add a unit test verifying multi-hunk collapse with declaration clusters produces identical results through both the shared-sets entry point and standalone `collapse_hunk_rows`.

---

## Step 3 (Experiment) — Single-Pass Streaming Run Canonicalization and Monotonic Token Slicing

- **Hypothesis**: Fusing `colored_runs_with_next` and `canonicalize_runs_owned` into a single incremental run builder (applying Rule 1 coalescing, Rule 2 trailing-whitespace absorption, and Rule 3 leading-whitespace absorption directly as `&str` syntax tokens arrive) — combined with advancing a monotonic cursor through `full_tokens` in `for_each_sliced_token` — will cut run construction + canonicalization + allocator overhead by `4–7%` of total `pipe --json` CPU with byte-identical `Vec<OutputRun>` output.
- **Falsifier**: Any single differing `OutputRun` boundary, color, SGR, or whitespace absorption across all 23 golden corpora or `19258749a718..734664234f8e` (especially Rule 3 leading-whitespace absorption on non-first batches and `Row::Mod` / `Row::MovSrc` merged-run slicing), or `< 2%` measured CPU reduction.
- **Competing Variants**:
  1. **Incremental `CanonicalRunBuilder` + Monotonic `full_tokens` Cursor**: Stream `&str` tokens directly into a stateful builder maintaining `(batch_start, batch_idx, cur_kind)` so coalesced/absorbed tokens append straight to `last.text` without constructing intermediate `OutputRun`s or running a second pass in `build_hunk_output_row`.
  2. **Thread-Local Raw-Run Scratch + Single-Pass Drain to `Vec<OutputRun>`**: Keep existing `canonicalize_runs_owned` logic intact, but populate a reusable thread-local scratch `Vec` before writing final canonical runs into an exact-capacity `OutputRow::runs` (eliminating per-row `Vec` over-allocation and `RawVec::grow_amortized` without duplicating canonicalization rules).
- **Probe**: Prototype both variants uncommitted against `1b71d46`, assert exact equality with `canonicalize_runs_owned(colored_runs_with_next(...))` across all unit tests and the 9-mode SHA-256 suite, and compare median-of-5 `pipe --json` and `gix --json` timings.

---

## Step 4 (Experiment) — Batch-Mode Parallel Diff-Chunk Parsing and LPT Work Scheduling

- **Hypothesis**: Restructuring batch CLI execution (`--json`, `--jsonl`, `--color=always`, `--markdown`) to schedule heavy files first (LPT: largest-file-first, while `Sequencer<T>` preserves strict `0..N-1` output order), parse raw unified-diff file chunks in parallel on Rayon workers in `pipe` mode, and eliminate nested `par_iter()` contention plus per-file `T_STAGE` atomic cache-line bouncing will improve 4-core scaling from `2.78–3.21×` toward `3.5–3.8×` (`15–25%` wall-time reduction) with zero output change.
- **Falsifier**: Any ordering difference, error-reporting divergence on corrupt hunk counts (`HunkCountMismatch` refusal semantics), increased peak RSS exceeding ~2× raw patch size, regression in TUI time-to-first-screen, or `< 8%` wall-time gain on 4 cores.
- **Competing Variants**:
  1. **LPT Batch Scheduling + Gated `T_STAGE` + Adaptive Nested Parallelism Only**: Keep serial streaming reader in `pipe` mode, but in batch modes schedule queued files by descending estimated work (`file_size` / `row_count`) once available (`gix` knows all `GitFileStatus` entries up front; `pipe` buffers or batches chunks), gate `T_STAGE` atomics, and skip nested `par_iter()` when outer file parallelism is active.
  2. **Parallel Diff-Chunk Splitting + LPT Batch Execution (`pipe` + `gix`)**: For non-interactive `pipe` stdin/file diffs, read input into a buffer, split into zero-copy per-file slices on `\ndiff --git ` headers (falling back to the streaming line parser on non-git unified diffs), schedule slices in descending byte-length order onto Rayon workers that parse + transform + map in one task, and reassemble in exact index order via `Sequencer<T>`.
  3. **Direct Worker-to-Slot Output Array (Eliminate Dedicated `Sequencer` OS Thread)**: For bounded-count batch runs (`gix` commit range or pre-split `pipe` chunks), write each worker's rendered `Vec<u8>` / `String` directly into its pre-allocated slot (or signal an index-ordered ring), removing the intermediate `Sequencer` thread and channel hop.
- **Probe**: Prototype all three variants uncommitted, verify 9/9 pinned SHA-256 hashes (including `--jobs 1` and corrupt-hunk exit status 2), measure `-j1` / `-j2` / `-j4` wall times and peak RSS (`/usr/bin/time -v`) on `19258749a718..734664234f8e`, and verify interactive TUI keeps lowest-index priority.

---

## Step 5 (Experiment) — Chunked ASCII-Run Visual Width/Slicing and Single-Pass Wrapped-Row Streaming

- **Hypothesis**: Replacing per-character `unicode_segmentation::Graphemes::next` on mixed ASCII+Unicode strings with a chunked printable-ASCII fast path (scanning ASCII runs in bulk and invoking `Graphemes` only across non-ASCII clusters) — and optionally streaming wrapped rows (`width > 0 && seg_count > 1`) in one left-to-right pass over `&[OutputRun]` instead of rebuilding `row_segment_spans` per segment — will cut `pipe --color=always` and `gix --color=always` CPU by `10–15%` with byte-identical ANSI output.
- **Falsifier**: Any single byte difference in grapheme-cluster width or wrap break column (especially ASCII base characters followed by Unicode combining marks such as `e\u{0301}`, emoji ZWJ sequences, regional indicators, CJK double-width characters, or tabs straddling wrap boundaries) across all `.pager.render.{dark,light,raw}.txt` and `.tui.*.render.*.txt` goldens or the pinned `--color=always` SHA-256 outputs.
- **Competing Variants**:
  1. **Chunked Printable-ASCII Scanner in `display_width` and `slice_by_visual_width` Only**: Advance over contiguous printable-ASCII bytes (`0x20..=0x7E`) up to the byte *before* the next non-ASCII byte (keeping the final preceding ASCII byte attached to the non-ASCII slice so combining marks like `e\u{0301}` stay in one grapheme cluster!), invoking `Graphemes` only on the non-ASCII spans.
  2. **Single-Pass Streaming Wrapped-Row Writer in `write_row_segment_with_width` / `render_row_line`**: Keep `row_segment_spans` for the TUI, but in `render_row_line` stream all wrapped segments of a row in a single left-to-right pass over `&[OutputRun]` without cloning `prefix` or allocating `Vec<StyledSpan>` per segment.
  3. **Combined Variant 1 + Variant 2**: Apply both chunked ASCII scanning and single-pass wrapped-row streaming together.
- **Probe**: Prototype all three variants uncommitted, exhaustively fuzz/unit-test combining marks (`e\u{0301}`, `a\u{0308}`), CJK, emoji ZWJ, and tabs against `unicode_segmentation::Graphemes`, verify byte-for-byte parity on all `.pager.render.*.txt` / `.tui.*.render.*.txt` goldens and pinned `--color=always` SHA-256 hashes, and record `perf` sample drops and median-of-5 timings.

---

## Step 6 (Experiment) — Zero-Copy Span Storage for `cached_runs` Across Stage 3 and Stage 5

- **Hypothesis**: Replacing `Row::Mod`'s `cached_runs: Vec<(RunKind, String)>` (which heap-allocates owned run strings in Stage 3 `fill_spans` only for Stage 5 `merged_runs_with_profile` to copy them into `Vec<Run<'a>>` and discard `f.hunks`) with compact byte-range spans referencing `old_line.text` / `new_line.text` (or `CompactString` / `SmallVec` slices) will eliminate redundant per-run string allocations and cut `pipe --json` / `gix --json` CPU by `2–4%` with identical output.
- **Falsifier**: Any offset/slice bug on `Row::MovSrc` / `Row::MovTgt` / peer-reflow rows whose `cached_runs` carry text from a different line than `old_line` / `new_line` (e.g. relocated fragments from another peer slot!), or `< 1.5%` measurable CPU reduction.
- **Competing Variants**:
  1. **`CompactString` for `cached_runs` (`Vec<(RunKind, CompactString)>`)**: Zero representation complexity, still supports arbitrary cross-line relocated text in `MovSrc` / `Add { group: Some(_) }`, eliminates heap allocations for all sub-line fragments `<= 24` bytes.
  2. **Byte-Range Spans on `Row::Mod` Only + `CompactString` on Cross-Line Peer Runs**: Store `Vec<(RunKind, u32, u32)>` (byte offsets into `old_line.text` for del-like runs and `new_line.text` for ctx/add runs) specifically for intra-line `Row::Mod` runs produced by Stage 3 `fill_spans`, keeping owned text only for cross-line peer reflow runs.
  3. **Fuse Stage 3 (`fill_spans`) with Stage 5 (`build_hunk_output_row`)**: Compute `word_spans_and_runs_with_profile` lazily or stream its `AlignmentTape` directly into `build_hunk_output_row` without persisting `cached_runs` on `Row::Mod` at all (checking first whether `normalize_context_with_lines` or `is_wholesale_mod` requires `spans` prior to Stage 5).
- **Probe**: Audit every producer and consumer of `cached_runs`, prototype the viable variants uncommitted, verify 100% golden and 9-mode SHA-256 identity, and measure wall/user CPU deltas on `HEAD~200..HEAD` plus a modification-heavy golden changeset.

---

## Step 7 (Action) — Promote Validated Experiment Winners into Production Implementations

*Pending resolution of Steps 1–6.*

After completing Steps 1–2 and running the empirical probes in Steps 3–6, winning variants (proven byte-for-byte identical across all 23 golden corpora and the 9-mode `19258749a718..734664234f8e` SHA-256 matrix, with meaningful release speedup) will be promoted into dedicated, ordered Actions here, while non-viable or low-ceiling variants will be pivoted or dropped per [`Plan Guidelines.md`](Plan%20Guidelines.md).
