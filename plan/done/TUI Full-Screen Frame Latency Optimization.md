# TUI Full-Screen Frame Latency Optimization

## Roadmap & Status

- [x] **Step 1 (Action)** — [Eliminate Quadratic Layout & Metadata Scans (`O(log N)` File/Hunk Indexing, Zero-Alloc Prefix, Fast-Path Notes)](#step-1-action--eliminate-quadratic-layout--metadata-scans-olog-n-filehunk-indexing-zero-alloc-prefix-fast-path-notes)
- [x] **Step 2 (Action)** — [Eliminate Per-Frame Full-Changeset Allocations (`Arc<CachedGeometry>`, `O(1)` Band/Extent Predicates, Sorted Hunk Cursor)](#step-2-action--eliminate-per-frame-full-changeset-allocations-arccachedgeometry-o1-bandextent-predicates-sorted-hunk-cursor)
- [x] **Step 3 (Action)** — [Zero-Allocation Streaming Row Width Measurement for Unified and Side-by-Side Geometry](#step-3-action--zero-allocation-streaming-row-width-measurement-for-unified-and-side-by-side-geometry)
- [x] **Step 4 (Experiment)** — [Cold-Cache First-Frame & Live-Resize Geometry Acceleration (Intrinsic Width Cache vs. Parallel `compute_geometry` vs. Hybrid)](#step-4-experiment--cold-cache-first-frame--live-resize-geometry-acceleration-intrinsic-width-cache-vs-parallel-compute_geometry-vs-hybrid) *(promoted → Step 6)*
- [x] **Step 5 (Experiment)** — [Viewport Rasterization Floor & Terminal Flush Optimization (Buffered `DECSET 2026`, Direct `Buffer` Widget, Zero-Churn Spans)](#step-5-experiment--viewport-rasterization-floor--terminal-flush-optimization-buffered-decset-2026-direct-buffer-widget-zero-churn-spans) *(promoted → Step 7)*
- [x] **Step 6 (Action)** — [Rayon-Parallel Width-Independent `IntrinsicWidths` Cache in `diffuse-tui`](#step-6-action--rayon-parallel-width-independent-intrinsicwidths-cache-in-diffuse-tui)
- [x] **Step 7 (Action)** — [Direct ASCII-Fast-Path `Buffer` Renderer and Buffered `DECSET 2026` Terminal Flush](#step-7-action--direct-ascii-fast-path-buffer-renderer-and-buffered-decset-2026-terminal-flush)

---

## Executive Summary

Profiling full-screen TUI rendering (`AppState::render_ratatui_frame` + `Terminal::draw`) in release mode against a large real-world changeset (`19258749a718fd1ec31443c130e25bfe3a5ac53b..734664234f8e3d16b5bd9eedfc35543939b96b58`: 384 files, 126,380 output rows, 102,320 flat rows, 1,347 hunks) reveals that a worst-case full-screen refresh currently takes **`108.8–114.3 ms`** (~9 FPS) on a cold geometry cache (resize, mode toggle, file collapse, streaming append) and **`30.6 ms`** (~32 FPS) even on a warm-cache scroll near the top of the diff.

Actual synthesis and rasterization of the 50–60 visible viewport rows plus encoding ~32.5 KB of ANSI terminal cells accounts for only **`~0.4–0.8 ms`**. Over **99%** of a cold frame and **85–98%** of a warm frame is spent in whole-changeset work proportional to total diff size $N$ rather than viewport height $H$:

1. **Quadratic `file_header_row_idx` scans (`23.5 ms` warm top scroll; `11.8 ms` cold `note_callouts`)**: `sticky_header_info_from_layout` iterates backwards over all files calling `self.flat.iter().position(...)` twice per frame (~48M iterations at the top of a 384-file diff), and `note_callouts` repeats the same scan even when `notes` is empty.
2. **Repeated `common_directory_prefix()` (`20.6 ms` cold; `160 µs` warm)**: `PipelineOutput::common_directory_prefix` splits all file paths into `Vec<Vec<&str>>` (`53.8 µs`/call) and is invoked inside `compute_geometry` once per file header (`384×`) plus 3× per frame.
3. **Triple `CachedGeometry` deep-clone + full-changeset per-frame scratch vectors (`~3 ms` every warm frame)**: `cached_geometry` / `cached_geometry_tuple` deep-clone `4 × 102,320 × 8 B ≈ 3.3 MB` three times per frame (~10 MB copied), while `band_rows()` (`102 KB`), `hunk_ctx_extent_rows()` (`102 KB` + 102k scan), and `div_at: HashMap` (1,347 inserts) allocate and scan the full changeset on every frame.
4. **Per-row heap allocations in `compute_geometry` (`~48 ms` cold)**: Measuring wrapped segment counts for 102,320 rows allocates 2–3 `String`s per row (`r.text()`/`old_text()`/`new_text()`, `display_text()`, `expand_tabs()`) sequentially on one thread and recomputes width-independent text widths from scratch on every terminal resize.
5. **Viewport rasterization & terminal flush floor (`~0.4–0.8 ms`)**: Intermediate `Vec<StyledSpan>`/`Vec<Line>` allocations, boundary hunk scans in `hunk_expand_icon_for_segment`, and unbuffered `Stdout` (`LineWriter` 1 KB chunks without `DECSET 2026` synchronized output).

This plan reduces worst-case full-screen refresh latency from **`108–114 ms` → `< 2 ms`** (cold) and **`30.6 ms` → `< 0.5 ms`** (warm), achieving strictly $O(\log N + H)$ steady-state frame rendering.

### Governing Invariant

> **Exact Visual & Behavioral Fidelity**: Every optimization in this plan must preserve **cell-for-cell identical Ratatui `Buffer` output** across all 23 frozen golden corpora (`tests/golden/*.tui.*.render.*.txt`), all existing `diffuse-tui` and `diffuse-render` unit/integration tests, and interactive navigation, scrolling, sticky header, selection, notes, and modal semantics. Every step pauses for human UI sanity verification before committing.

---

## Baseline Validation Matrix (`07d1526`, 4-Core Linux Release)

Benchmark changeset: `19258749a718fd1ec31443c130e25bfe3a5ac53b..734664234f8e3d16b5bd9eedfc35543939b96b58` (384 files, 126,380 output rows, 102,320 flat rows, 1,347 hunks).

| Scenario | Baseline Median | Baseline Min | Primary Cost Driver |
|---|---:|---:|---|
| Cold unified `~160×50` (top, `scroll=20`) | `108.81 ms` | `106.24 ms` | `visual_geometry` (`81.38 ms`) + sticky (`23.5 ms`) |
| Cold side-by-side `~220×60` (top, `scroll=20`) | `114.28 ms` | `108.72 ms` | `visual_geometry` (`77.85 ms`) + sticky (`23.5 ms`) |
| Warm unified `160×50` (top, `scroll=20/70`) | `30.64 ms` | `28.51 ms` | 2× `sticky_header_info` (`23.5 ms`) + 3× geo clone (`~3 ms`) |
| Warm unified `160×50` (bottom, file #383) | `3.70 ms` | `3.24 ms` | 3× geo clone + `band_rows` + `hunk_ctx_extent_rows` + `div_at` |
| Warm side-by-side `220×60` (densest file #186) | `25.83 ms` | `22.66 ms` | Mid-diff sticky scan + clones + scratch vecs |
| Warm side-by-side `220×60` + `CrosstermBackend` flush | `24.91 ms` | `22.13 ms` | Same + `32.5 KB` ANSI serialization |
| Sub-component: `visual_geometry(159)` [unified] | `81.38 ms` | — | `48 ms` row allocs + `20.6 ms` prefix + `11.8 ms` notes |
| Sub-component: `file_header_row_idx() × 384` | `11.77 ms` | — | $O(F \times N)$ linear scan |
| Sub-component: `common_directory_prefix()` (1×) | `53.8 µs` | — | 385 `Vec` allocations splitting all paths |

---

## Step 1 (Action) — Eliminate Quadratic Layout & Metadata Scans (`O(log N)` File/Hunk Indexing, Zero-Alloc Prefix, Fast-Path Notes)

Expected effect: Cold full-screen frame `108.8 ms → ~52 ms` (−52%); warm top-of-diff scroll `30.6 ms → ~3.7 ms` (−88%).

- **Where**:
  - [`crates/diffuse-tui/src/app/flat.rs`](../../crates/diffuse-tui/src/app/flat.rs) (`file_header_row_idx`, `last_row_of_file`, `build_hunk_starts`).
  - [`crates/diffuse-tui/src/app/render/viewport.rs`](../../crates/diffuse-tui/src/app/render/viewport.rs) (`sticky_header_info_from_layout`, hoist `common_prefix`).
  - [`crates/diffuse-tui/src/app/navigation/hunk.rs`](../../crates/diffuse-tui/src/app/navigation/hunk.rs) (`current_hunk`, `hunk_nav_anchor`, `land_on_first_hunk`, `next_hunk`, `prev_hunk`).
  - [`crates/diffuse-tui/src/app/notes/callout.rs`](../../crates/diffuse-tui/src/app/notes/callout.rs) (`note_callouts`, `note_block_lines`, `note_callout_layout_for_row`).
  - [`crates/diffuse-tui/src/app/geometry/vis.rs`](../../crates/diffuse-tui/src/app/geometry/vis.rs) (hoist `common_prefix` once outside `compute_geometry` loop).
  - [`crates/diffuse-core/src/wire/pipeline.rs`](../../crates/diffuse-core/src/wire/pipeline.rs) (zero-allocation streaming `common_directory_prefix`).
- **Algorithm**:
  1. Exploit the structural invariant that `self.flat` is monotonically non-decreasing by `file_idx` and a file's `FileHeader` (when present) is always its first flat row:
     - `file_header_row_idx(fi)`: `let idx = self.flat.partition_point(|r| r.file_idx < fi);` and verify `self.flat.get(idx).is_some_and(|r| r.file_idx == fi && r.is_file_header())`.
     - `last_row_of_file(fi)`: `let next = self.flat.partition_point(|r| r.file_idx <= fi);` returning `next.saturating_sub(1)` when `next > 0` (matching prior fallback behavior).
     - `build_hunk_starts`: replace per-file linear `.position(...)` with `partition_point`.
  2. Rewrite `sticky_header_info_from_layout` to locate the active file directly from `starts`:
     - `let top_flat = starts.partition_point(|&s| s <= self.scroll).saturating_sub(1);`
     - Derive `active_fi` from `self.flat[top_flat].file_idx` (walking back only if a file somehow lacks a header, matching exact existing semantics), look up `banner_row = self.file_header_row_idx(active_fi)` and `next_banner_vis` via `active_fi + 1`, and binary-search `self.hunk_starts` (sorted by `(file, hunk)` and `flat`) for `active_fi`'s hunk slice without allocating `Vec<&HunkStart>`.
  3. Binary-search `self.hunk_starts` in `current_hunk()` and `next_hunk()`/`prev_hunk()`.
  4. Rewrite `PipelineOutput::common_directory_prefix()` to intersect directory prefixes in-place over `&str` slices without allocating `Vec<&str>` / `Vec<Vec<&str>>` (exiting early as soon as the prefix becomes empty), and hoist `common_prefix` once in `compute_geometry` and `render_diff_viewport_lines`.
  5. Short-circuit `note_callouts()` immediately when `self.notes.is_empty()` (returning an empty `HashMap` in $O(1)$), and in `note_block_lines` / `note_callout_layout_for_row` target only `self.flat[row_idx].file_idx` instead of looping over all files.
- **Invariant & tests**: Add unit tests verifying `file_header_row_idx`, `last_row_of_file`, `sticky_header_info_from_layout` (top, mid, bottom, collapsed files, boundary transition rows), `current_hunk`, and `common_directory_prefix` (root file, single file, nested shared prefix, renames with differing directories) produce exact results across edge cases.

---

## Step 2 (Action) — Eliminate Per-Frame Full-Changeset Allocations (`Arc<CachedGeometry>`, `O(1)` Band/Extent Predicates, Sorted Hunk Cursor)

Expected effect: Warm full-screen frame drops from `~3.7 ms` → **`< 0.8 ms`** across top, middle, and bottom of 100k-row diffs; zero whole-changeset heap allocations on steady-state frames.

- **Where**:
  - [`crates/diffuse-tui/src/app/mod.rs`](../../crates/diffuse-tui/src/app/mod.rs) (`geo_cache: [Option<Arc<CachedGeometry>>; 2]`).
  - [`crates/diffuse-tui/src/app/geometry/vis.rs`](../../crates/diffuse-tui/src/app/geometry/vis.rs) (`cached_geometry` returning `Arc<CachedGeometry>`, storing cached `common_prefix` and `total_counts` inside `CachedGeometry`, replacing `div_at: HashMap` in `compute_geometry` with a monotonic cursor over `self.hunk_starts`).
  - [`crates/diffuse-tui/src/app/render/ratatui.rs`](../../crates/diffuse-tui/src/app/render/ratatui.rs) (use `Arc<CachedGeometry>` once, reuse cached `total_counts`/`common_prefix`, eliminate redundant second `Layout::split`).
  - [`crates/diffuse-tui/src/app/render/viewport.rs`](../../crates/diffuse-tui/src/app/render/viewport.rs) (replace `band_rows()`, `hunk_ctx_extent_rows()`, and `div_at: HashMap` with $O(1)$ predicates and a sorted `hunk_starts` cursor).
  - [`crates/diffuse-tui/src/app/selection.rs`](../../crates/diffuse-tui/src/app/selection.rs) (add `SelectionBand` $O(1)$ predicate).
  - [`crates/diffuse-tui/src/app/geometry/divider.rs`](../../crates/diffuse-tui/src/app/geometry/divider.rs) (add `HunkCtxExtent` $O(1)$ predicate).
- **Algorithm**:
  1. Change `geo_cache` to `[Option<Arc<CachedGeometry>>; 2]`. `cached_geometry` returns `Arc<CachedGeometry>` via `Arc::clone` (0 bytes copied vs. ~10 MB/frame across the 3 callers in `ratatui.rs` and `viewport.rs`).
  2. Replace `band_rows() -> Vec<bool>` in `render_diff_viewport_lines` with a compact `SelectionBand` (`None | AnchorRange { lo, hi } | Confirmed { file_idx, sel }`) whose `contains(state, idx)` checks only the ~50 rendered rows in $O(1)$.
  3. Replace `hunk_ctx_extent_rows() -> Vec<bool>` in `render_diff_viewport_lines` with a compact `Option<HunkCtxExtent>` (`file_idx`, `old_lo..old_hi`, `new_lo..new_hi`) checked in $O(1)$ on visible diff rows.
  4. Replace `div_at: HashMap<usize, (usize, usize)>` in both `compute_geometry` and `render_diff_viewport_lines` with a cursor starting at `hunk_starts.partition_point(|h| h.flat < first_idx)` advancing monotonically alongside `idx` (zero allocations, $O(\log H + \text{visible})$).
  5. Compute `main_chunks` in `render_ratatui_frame` directly from `chunks` by clamping `.width = main_area.width` instead of invoking Ratatui's Cassowary `Layout::split` solver a second time for identical vertical constraints.
- **Invariant & tests**: Unit tests asserting `SelectionBand::contains` matches `band_rows()` across active anchor, cross-file anchor, confirmed selection, and bottom gap dividers; `HunkCtxExtent::contains` matches `hunk_ctx_extent_rows()` across overlapping old/new line ranges; full golden `.tui.*.render.*.txt` parity.

---

## Step 3 (Action) — Zero-Allocation Streaming Row Width Measurement for Unified and Side-by-Side Geometry

Expected effect: Cold `compute_geometry` drops from `~48 ms` → **`~2–5 ms`** (~10–20× speedup on cold miss) by eliminating ~250k–300k per-row `String` allocations.

- **Where**:
  - [`crates/diffuse-render/src/row/text.rs`](../../crates/diffuse-render/src/row/text.rs) (add zero-allocation `tab_expanded_visual_width`, `runs_tab_expanded_visual_width`, and `row_display_visual_width`).
  - [`crates/diffuse-render/src/row/segment.rs`](../../crates/diffuse-render/src/row/segment.rs) (update `side_by_side_row_seg_count` to measure `old_text` / `new_text` directly across `&[OutputRun]` / `&str` without allocating `String`s).
  - [`crates/diffuse-tui/src/app/geometry/vis.rs`](../../crates/diffuse-tui/src/app/geometry/vis.rs) (update `row_seg_count_with_gutter` to call `row_display_visual_width` instead of `r.text()` + `display_text()` + `expand_tabs()`).
- **Algorithm**:
  1. Implement `tab_expanded_visual_width(s: &str, tab_width: usize, col_offset: usize) -> usize` and a multi-slice `runs_tab_expanded_visual_width`:
     - **Fast path** (`col_offset == 0` and every byte in the slice/runs is printable ASCII `0x20..=0x7E`, which excludes `\t` and all non-ASCII): width is simply the sum of byte lengths (`O(N)` SIMD-friendly byte check, zero allocations, zero UTF-8 decoding).
     - **Tab-only ASCII path** (`col_offset == 0`, ASCII with `\t`): advance `col` by `tab_w - (col % tab_w)` on `\t` and `+1` on printable ASCII without allocating an expanded `String`.
     - **General Unicode / `col_offset > 0` path**: stream grapheme clusters across the runs/slices, tracking grapheme skip count (`col_offset`) and tab-stop column advances identically to `display_text` + `expand_tabs` + `display_width` without heap allocation.
  2. For `side_by_side_row_seg_count`, iterate `r.runs` filtered by left-pane (`Del`/`Ctx`/`MovedSrc`) or right-pane (`Add`/`Ctx`/`MovedTgt`) directly (matching `r.old_text()` / `r.new_text()` byte-for-byte when `r.text` is lazy!) rather than allocating two `String`s per row.
- **Invariant & tests**: Exhaustive parity unit tests in `diffuse-render` comparing the zero-alloc width functions against the legacy `display_text` + `expand_tabs` + `display_width` pipeline across empty lines, pure ASCII, tabs at every column mod 4 (including tabs spanning `OutputRun` boundaries), combining marks (`e\u{0301}`), CJK wide chars, emoji ZWJ sequences, ANSI control bytes, `col_offset > 0`, `word_diff` on/off, `Row::Mod`/`Mov`/`Add`/`Del`/`Ctx`, and `ExpandedMod`.

---

## Step 4 (Experiment) — Cold-Cache First-Frame & Live-Resize Geometry Acceleration (Intrinsic Width Cache vs. Parallel `compute_geometry` vs. Hybrid)

- **Hypothesis**: Caching width-independent intrinsic visual widths (`u32` per flat row at `col_offset == 0`) reduces consecutive live-resize frames to pure `div_ceil` integer division (`< 0.3 ms` for 102k rows), while Rayon-parallelizing cold width computation cuts the very first cold frame (`~3–5 ms` → `< 1.5 ms`).
- **Falsifier**: Any height or wrap-count discrepancy vs. single-threaded `compute_geometry` on unified, side-by-side, raw-diff, `col_offset > 0`, `word_diff` toggle, file collapse, context expansion, or streaming `append_file` — or `< 2×` speedup on cold resize/first-frame latency (or excessive memory overhead > 2 MB for 100k rows).
- **Competing Variants**:
  1. **Width-Independent `IntrinsicWidths` Cache (`Vec<u32>` / `Vec<(u32, u32)>`)**: Populated lazily on first geometry build (invalidated only by `bump_content()`, *not* by `content_width` or line-number-width changes). On terminal resize, `compute_geometry` divides cached widths by `text_cols` (or `(left_cols, right_cols)`) with zero text inspection.
  2. **Rayon-Parallel `compute_geometry` Only**: Keep `AppState` stateless across resizes, parallelizing per-row width measurement across Rayon threads into `seg_counts`, followed by a fast sequential prefix sum into `starts`.
  3. **Hybrid (Parallel Cold Fill + Cached `IntrinsicWidths` + Incremental `append_file`)**: Parallelize the initial cold fill of `IntrinsicWidths`, reuse it across all subsequent resizes, and append only the new file's widths during streaming ingestion.
- **Probe**: Prototype all three variants uncommitted against the 384-file / 102k-row benchmark changeset; measure (a) very first cold frame, (b) 10 consecutive terminal-resize widths (160→180 unified and 200→240 split), (c) streaming `append_file` cadence, and (d) heap memory footprint. Verify 100% golden and unit test parity.

- **Result — Promote → Step 6 (Action)**: Variant 3 (Hybrid: Rayon-parallel cold fill + cached width-independent `IntrinsicWidths` + salient hunk-divider width caching) won decisively with 100% element-for-element parity across all 102,320 rows in unified (`159`, `80`) and side-by-side (`219`, `140`):

  | Metric (384 files / 102,320 flat rows) | Step 3 Baseline | V1 (Seq Cache) | V2 (Par No-Cache) | V3 (Hybrid Par + Cache) |
  |---|---:|---:|---:|---:|
  | First cold geometry build | `21.93 ms` | `26.40 ms` | `7.10 ms` | **`7.54 ms`** (both modes; `~4–5 ms` active-mode only) |
  | Live-resize unified (`159`) | `21.93 ms` | `1.42 ms` | `7.10 ms` | **`1.42 ms`** (**15.4× vs Step 3; 57× vs baseline**) |
  | Live-resize split (`219`) | `23.46 ms` | `1.48 ms` | `~7.5 ms` | **`1.48 ms`** (**15.9× vs Step 3; 52.6× vs baseline**) |
  | Extra cache memory | `0 KB` | `1,204 KB` | `0 KB` | **`400–800 KB`** (active-mode only) |

  - **Invariants learned**: (1) `hunk_divider_text` called `hunk.counts()` (scanning all 126k rows) and formatted UTF-8 `─` strings; caching `divider_salient_width` (exact by theorem: `salient_end.div_ceil(cw).max(1)`) eliminates `3.3 ms` per resize. (2) `file_badge` depends on `is_initial_streaming()`, so `IntrinsicWidths` must key on `(raw_diff, word_diff, side_by_side, col_offset, is_initial_streaming)`. (3) Caching only the active mode (`Unified` `Vec<u32>` = 400 KB or `Split` `Vec<(u32, u32)>` = 800 KB) cuts both memory and first-frame cold fill cost vs. populating both modes eagerly.

---

## Step 5 (Experiment) — Viewport Rasterization Floor & Terminal Flush Optimization (Buffered `DECSET 2026`, Direct `Buffer` Widget, Zero-Churn Spans)

- **Hypothesis**: Once whole-changeset overhead is eliminated (`< 1 ms`), eliminating redundant intermediate `Vec<StyledSpan>` / `Vec<Line<'static>>` allocations in the visible 50–60 rows, avoiding hunk-length scans in `hunk_expand_icon_for_segment`, and buffering `CrosstermBackend` writes into a 64 KB `BufWriter<Stdout>` wrapped in Synchronized Output (`\x1b[?2026h` ... `\x1b[?2026l`) will shave the remaining per-frame CPU and syscall floor by `30–50%` and eliminate visual tearing on full-screen repaints.
- **Falsifier**: Any single cell difference in Ratatui `Buffer` output across all `.tui.*.render.*.txt` goldens or unit tests, any terminal compatibility issue with `DECSET 2026`, or `< 15%` measurable reduction on the remaining viewport-draw + `CrosstermBackend` flush latency.
- **Competing Variants**:
  1. **Buffered `CrosstermBackend<BufWriter<Stdout>>` + `DECSET 2026` + `hunk_expand_icon` $O(1)$ Boundary Check + Single-Pass `fit_line`**: Keep Ratatui `Paragraph`, eliminate `pad_spans`'s double `Vec` copy and `hunk_expand_icon_for_segment`'s hunk scan on first/last hunk rows, and flush terminal output in one `write(2)` syscall inside a synchronized update frame.
  2. **Direct Ratatui `Buffer` Grid Widget**: Render visible `StyledSpan`s directly into `ratatui::buffer::Buffer` cells (`buf.set_stringn` / cell loop) without constructing `Vec<Line<'static>>` / `Vec<Span<'static>>` or going through `Paragraph` widget layout.
- **Probe**: Profile the post-Step-4 frame breakdown with `perf` and release microbenchmarks (both `TestBackend` and `CrosstermBackend<Vec<u8>>` / real PTY write count via `strace -c`), compare Variants 1 and 2 head-to-head on dense Unicode/ANSI split-view frames (220×60), and verify 100% cell-for-cell equivalence across all TUI goldens.

- **Result — Promote → Step 7 (Action)**: Micro-profiling the warm frame exposed two dominant floor costs — both dramatically larger than our own viewport synthesis (`91.8 µs` unified / `228.9 µs` split):
  1. **Ratatui `Paragraph::render` dominates CPU (`521 µs` unified / `891 µs` split)** because it runs `unicode_segmentation::Graphemes` + `unicode_width` on every single character of all 8,000–13,200 cells (including trailing ASCII spaces). Direct ASCII-fast-path `Buffer` rasterization (`render_lines_to_buffer`) cut rasterization by **4.44–4.63×** (`521 µs → 112 µs` unified; `891 µs → 201 µs` split) with **0 cell differences** across all 13,200 cells.
  2. **`CrosstermBackend<Stdout>` issues `22,207` `write()` calls per `220×60` frame** (32,542 bytes) against `Stdout`'s 1 KB `LineWriter` mutex. Wrapping `Stdout` in `BufWriter::with_capacity(64 * 1024, stdout)` drops `write()` calls from **`22,207` → `2`** (11,100× fewer calls), and bracketing draws with `BeginSynchronizedUpdate` / `EndSynchronizedUpdate` (`DECSET 2026`) makes full-screen repaints atomic in supporting terminals.
  - **Invariant learned**: Keeping `render_diff_viewport_lines` producing `Vec<Line<'static>>` (already only `91–229 µs`) and replacing `Paragraph::render` with `render_lines_to_buffer` captures the full 4.5× rasterization win with ~70 lines of code and zero disruption to existing tests or APIs.

---

## Step 6 (Action) — Rayon-Parallel Width-Independent `IntrinsicWidths` Cache in `diffuse-tui`

Expected effect: First cold frame drops from `~28 ms` → **`~5–8 ms`** (Rayon-parallel fill), and every subsequent terminal resize / gutter-width / note-mutation geometry rebuild drops from `~28 ms` → **`~2.5 ms`** (`~1.4 ms` geometry + `~1.1 ms` viewport draw) with `400–800 KB` cache footprint for 100k rows.

- **Where**:
  - [`crates/diffuse-tui/Cargo.toml`](../../crates/diffuse-tui/Cargo.toml) (add `rayon = { workspace = true }`).
  - [`crates/diffuse-tui/src/app/mod.rs`](../../crates/diffuse-tui/src/app/mod.rs) (`intrinsic_widths: Option<geometry::IntrinsicWidths>`).
  - [`crates/diffuse-tui/src/app/geometry/vis.rs`](../../crates/diffuse-tui/src/app/geometry/vis.rs) (`IntrinsicWidths`, `IntrinsicWidthsData`, parallel `build_intrinsic_widths`, fast integer-`div_ceil` `layout_from_intrinsic`, invalidated in `bump_content()` only — preserved across `bump_notes()` and width changes).
  - [`crates/diffuse-tui/src/view/diff_grid/hunk.rs`](../../crates/diffuse-tui/src/view/diff_grid/hunk.rs) (`divider_salient_width`).
- **Algorithm**:
  1. Key `IntrinsicWidths` on `(raw_diff, word_diff, side_by_side, col_offset, is_initial_streaming)`.
  2. When missing or key-mismatched inside `cached_geometry`, populate `IntrinsicWidths` in parallel via `rayon::prelude::*` over `self.flat` (storing `Unified { row_w: Vec<u32>, raw_header_w: Vec<(usize, u32, u32)> }` or `Split { pane_w: Vec<(u32, u32)> }`) and over `self.hunk_starts` (`hunk_div_w: Vec<u32>` via `divider_salient_width`). Use sequential iteration when `self.flat.len() < 512` to avoid Rayon dispatch overhead on small diffs.
  3. On every `cached_geometry` miss (terminal resize, scrollbar toggle, old-gutter toggle, note edit), derive `(starts, counts, seg_counts, nav_counts, total_vis_lines)` from `IntrinsicWidths` in a tight integer `div_ceil` + prefix-sum pass without touching `OutputRun`s or formatting divider strings.
  4. Clear `self.intrinsic_widths` in `bump_content()` (content/collapse/expand/raw mutations); keep it intact across `bump_notes()` and viewport width changes.
- **Invariant & tests**: Unit tests verifying `divider_salient_width(txt).div_ceil(cw).max(1) == divider_seg_count(txt, cw)` across `cw = 1..=200`, and exact equality between `cached_geometry(cw)` (cold and consecutive resized widths) and `visual_geometry(cw)` across unified, split, raw-diff, `word_diff = false`, `col_offset > 0`, collapsed files, bottom gap dividers, and notes.

---

## Step 7 (Action) — Direct ASCII-Fast-Path `Buffer` Renderer and Buffered `DECSET 2026` Terminal Flush

Expected effect: Cuts Ratatui viewport rasterization by **4.4–4.6×** (`521 µs → 112 µs` unified `160×50`; `891 µs → 201 µs` split `220×60`), drops full `TestBackend::draw` warm frames to **`~0.4–0.9 ms`**, and cuts terminal `write()` calls per full-screen repaint from **`22,207` → `1–2`** with atomic `DECSET 2026` synchronized updates.

- **Where**:
  - [`crates/diffuse-tui/src/view/span.rs`](../../crates/diffuse-tui/src/view/span.rs) (`render_lines_to_buffer`, `render_line_to_buffer`, `fill_rect_bg`).
  - [`crates/diffuse-tui/src/app/render/ratatui.rs`](../../crates/diffuse-tui/src/app/render/ratatui.rs) (render Header, Status, Diff grid, Scrollbar, and Bottom ribbon directly into `f.buffer_mut()` via `render_lines_to_buffer`).
  - [`crates/diffuse-tui/src/terminal.rs`](../../crates/diffuse-tui/src/terminal.rs) (`CrosstermBackend<BufWriter<Stdout>>` with 64 KB buffer + `BeginSynchronizedUpdate` / `EndSynchronizedUpdate` around `TerminalGuard::draw`).
- **Algorithm**:
  1. In `render_lines_to_buffer(lines, area, base_style, buf)`: intersect `area` with `buf.area`, iterate rows `0..area.height`, and for each span fast-path printable ASCII (`0x20..=0x7E`) using a static 1-byte ASCII lookup slice (writing `cell.set_symbol(ascii_str(b))` and style fields directly without `unicode_segmentation` or `unicode_width`), falling back to `s.graphemes(true)` only for non-ASCII spans; fill trailing columns and unused rows directly with `base_style` spaces.
  2. Replace `Paragraph::new(...)` on the 5 non-modal main screen areas in `render_ratatui_frame` with `render_lines_to_buffer` / `render_line_to_buffer`.
  3. Wrap `Stdout` in `BufWriter::with_capacity(64 * 1024, stdout)` inside `TerminalGuard` and emit `BeginSynchronizedUpdate` before `terminal.draw(f)` and `EndSynchronizedUpdate` + `flush()` immediately after.
- **Invariant & tests**: Exhaustive cell-for-cell parity tests in `view/span.rs` asserting `render_lines_to_buffer` produces an identical Ratatui `Buffer` to `Paragraph::new(lines).style(base_style)` across printable ASCII, CJK double-width chars, emoji ZWJ sequences, combining marks, wide chars clipped at right edge, modifiers, fg/bg inheritance, empty lines, and out-of-bounds areas; full golden `.tui.*.render.*.txt` parity.

---

## Final Validation Matrix (4-Core Linux Release, Baseline `07d1526` vs. Completed Plan)

Benchmark changeset: `19258749a718fd1ec31443c130e25bfe3a5ac53b..734664234f8e3d16b5bd9eedfc35543939b96b58` (384 files, 126,380 output rows, 102,320 flat rows, 1,347 hunks; 0 golden diffs across all 23 corpora):

| Scenario | Baseline (`07d1526`) | Final (Step 7) | Total Speedup |
|---|---:|---:|---:|
| **First-cold unified `160×50`** (empty caches) | `108.81 ms` | **`8.59 ms`** (`4.79 ms` min) | **12.7×** |
| **First-cold split `220×60`** (empty caches) | `114.28 ms` | **`10.46 ms`** (`9.32 ms` min) | **10.9×** |
| **Live-resize unified `~160×50`** (width ticks) | `108.81 ms` | **`1.96 ms`** (`0.93 ms` min) | **55.5×** |
| **Live-resize split `~220×60`** (width ticks) | `114.28 ms` | **`2.57 ms`** (`1.60 ms` min) | **44.5×** |
| **Warm unified `160×50` (top scroll)** | `30.64 ms` | **`0.687 ms`** (`0.602 ms` min) | **44.6×** |
| **Warm unified `160×50` (bottom scroll)** | `3.70 ms` | **`0.615 ms`** (`0.551 ms` min) | **6.0×** |
| **Warm split `220×60` (densest file #186)** | `25.83 ms` | **`0.994 ms`** (`0.856 ms` min) | **26.0×** |
| **Warm split `220×60` + `CrosstermBackend` flush** | `24.91 ms` | **`1.658 ms`** (`32,542 B`, `2` writes vs `22,207`) | **15.0×** |
