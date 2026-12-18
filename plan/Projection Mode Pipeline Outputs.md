# Projection Mode Pipeline Outputs — Engineering Plan

- [ ] Phase 1 (Action) — Core projection primitives (`diffuse-core`)
- [ ] Phase 2 (Action) — TUI state partitioning across projections (`diffuse-tui`)
- [ ] Phase 3 (Action) — On-demand projection and toggle wiring (`diffuse-tui`)
- [ ] Phase 4 (Action) — Remove render-time run filtering (`diffuse-tui`)
- [ ] Phase 5 (Action) — Streaming and reload invalidation (`diffuse-tui`)
- [ ] Phase 6 (Action) — Geometry and intrinsic-width simplification (`diffuse-tui`)
- [ ] Phase 7 (Action) — Tests, golden invariants, and sign-off

---

## 1. Executive Summary

The current `ProjectionMode` implementation filters runs at render time inside the unified diff grid. That keeps the underlying `PipelineOutput` unchanged, but it leaves add-like or del-like rows in place and only hides their runs. As a result, context runs around removed changes still merge into long runs, and geometry still measures the unified row set.

This plan changes projection into a **full subtractive transformation of the entire `PipelineOutput`**. `project_left` and `project_right` produce complete, standalone `PipelineOutput` values:

- Rows that do not belong to the projection are removed.
- `Mod` rows are copied with their runs projected to the chosen side.
- Hunks are trimmed and split using the existing context-reset logic so context runs never exceed the configured budget.
- Files that lose all hunks, or that are purely added (left) or purely deleted (right), are removed.

The TUI keeps three outputs: Unified (always), Left (lazy), and Right (lazy). Toggling `Ctrl-l` / `Ctrl-r` swaps the active `output`, rebuilds the flat view, and lets geometry recompute on demand. Projections are cached in `Option` slots and invalidated when the base output changes.

---

## 2. Architectural Principles

1. **Subtractive only**: Projection never adds rows, runs, or hunks. It only removes or splits.
2. **Reuse existing trimming**: Hunk context trimming and splitting reuse `reset_hunk_slices` (move to `diffuse-core` if needed).
3. **Lazy and cached**: Left and Right projections are computed once per base output and stored. They are never recomputed while the base output is unchanged.
4. **Independent geometry**: Each projection has its own flat rows, hunk starts, line-number tracking, and cached geometry. Geometry cache keys include the active projection mode.
5. **Base output is truth**: The Unified output is always retained as the source for projections and for reload/streaming.
6. **Invariant honesty**: Projected outputs may not satisfy the strict wire invariants of a fresh pipeline run (for example, a `Mod` row whose runs are projected to one side). The TUI does not validate projected outputs, and golden corpora are unaffected because projection is TUI-only.

---

## 3. State Partitioning

`AppState` gains the following fields:

- `base_output: PipelineOutput` — the Unified pipeline output. Always present and always complete.
- `left_output: Option<PipelineOutput>` — cached Left projection.
- `right_output: Option<PipelineOutput>` — cached Right projection.
- `projection_mode: ProjectionMode` — already present.

The active output is selected by a helper:

```rust
pub fn active_output(&self) -> &PipelineOutput {
    match self.projection_mode {
        ProjectionMode::Unified => &self.base_output,
        ProjectionMode::Left => self.left_output.as_ref().unwrap_or(&self.base_output),
        ProjectionMode::Right => self.right_output.as_ref().unwrap_or(&self.base_output),
    }
}
```

During the transition, `self.output` can remain the active output for compatibility, but mutations should update `base_output` and invalidate cached projections. The preferred end state is to remove `output` and use `base_output` plus `active_output()` everywhere; that is a mechanical, file-by-file migration.

---

## 4. Phase 1 — Core projection primitives (`diffuse-core`)

### Objective

Implement `project_left` and `project_right` on `PipelineOutput`.

### Files

- `crates/diffuse-core/src/wire/pipeline.rs` — add projection methods.
- `crates/diffuse-core/src/wire/file.rs` — add `OutputFile` projection helper.
- `crates/diffuse-core/src/wire/hunk.rs` — add `OutputHunk` projection helper or reuse trimming.
- `crates/diffuse-core/src/shift.rs` or a new `crates/diffuse-core/src/pipeline/projection.rs` — trimming/splitting for `OutputHunk`.

### Implementation details

1. Add row classification helpers:
   - `OutputRow::is_del_like_row()` — `Ctx`, `Del`, `Mod`, or `Mov` with `mov_side == Some(MovSide::Src)`.
   - `OutputRow::is_add_like_row()` — `Ctx`, `Add`, `Mod`, or `Mov` with `mov_side == Some(MovSide::Tgt)` (or `None` for `Mov`).
2. Add run projection:
   - Left: keep runs where `!run.kind.is_add_like()`.
   - Right: keep runs where `!run.kind.is_del_like()`.
   - Line numbers: Left carries only `old_line` (set `new_line = None` on every row, including `Mod` and `Ctx`); Right carries only `new_line` (set `old_line = None`). The non-carried hunk side is zeroed (`start = 0`, `count = 0`).
3. `project_left` algorithm per file:
   - Skip files with `status == "added"`.
   - For each hunk, filter rows with `is_del_like_row`; for `Mod` rows, clone and replace `runs` with the left projection; drop rows that become empty after run filtering.
   - Drop hunks with no remaining rows.
   - Apply `reset_hunk_slices`-style trimming/splitting with the configured context budget to each hunk.
   - Drop hunks that become empty.
   - If no hunks remain, drop the file.
   - Recompute `counts` (adds/dels/mods/movs) from the projected hunks; keep note counts from the original file.
   - Recompute `rows` as the concatenation of projected hunk rows.
   - Project `raw_hunks` with the same row filter and trimming.
4. `project_right` is the mirror: skip `status == "deleted"`, filter add-like rows, project runs right.
5. Add unit tests covering row filtering, run projection, hunk splitting, file removal, and count recomputation.

### Open question

Should a `Mod` row that projects to one side keep its `Mod` kind (and its `new_line` / `old_line`) or become `Del` / `Add`? The current render-time implementation keeps `Mod`. This plan keeps `Mod` for parity. If invariants matter later, conversion can be added in a follow-up.

---

## 5. Phase 2 — TUI state partitioning across projections (`diffuse-tui`)

### Objective

Add base output and cached projection slots to `AppState`.

### Files

- `crates/diffuse-tui/src/app/mod.rs` — add fields.
- `crates/diffuse-tui/src/app/init.rs` — initialize fields.

### Implementation details

1. Add `base_output`, `left_output`, `right_output` to `AppState`.
2. In `from_spec`, set `base_output = output` and cache slots to `None`.
3. Add `active_output()` and `active_output_mut()` helpers.
4. Update `reload`, `reload_files`, `stage_reloaded_file`, and `reset_for_streaming_reload` to operate on `base_output` and clear cache slots.
5. Keep `output` as a compatibility alias during migration; set it to the active output on toggle and reload.

---

## 6. Phase 3 — On-demand projection and toggle wiring (`diffuse-tui`)

### Objective

Compute projections on demand and swap the active output on toggle.

### Files

- `crates/diffuse-tui/src/app/dispatch/command.rs` — toggle methods.
- `crates/diffuse-tui/src/command.rs` — already has toggle commands.
- `crates/diffuse-tui/src/event.rs` — already wired.

### Implementation details

1. `toggle_projection_left`:
   - If already `Left`, set mode to `Unified`.
   - Else set mode to `Left`, compute `left_output` from `base_output` if `None`, and swap `output` to it.
   - Rebuild flat, hunk starts, hunk meta, and line-number widths.
   - `bump_content()`.
2. `toggle_projection_right` mirrors.
3. `set_projection_mode` routes to the same logic.
4. When switching back to `Unified`, restore `output = base_output` (clone or move) and rebuild.

---

## 7. Phase 4 — Remove render-time run filtering (`diffuse-tui`)

### Objective

Stop filtering runs in the viewport because the active output is already projected.

### Files

- `crates/diffuse-tui/src/app/render/viewport.rs` — remove `proj_runs` filtering and `row_text` overrides for projection mode.
- `crates/diffuse-tui/src/app/geometry/vis.rs` — remove projection branches in `build_intrinsic_widths`; use `row_display_visual_width` for all modes.

### Implementation details

1. In the viewport, use `r.text()` and `r.runs` directly.
2. In geometry, measure widths with the unified path for all projection modes because the rows already contain only the relevant runs.

---

## 8. Phase 5 — Streaming and reload invalidation (`diffuse-tui`)

### Objective

Keep projections consistent when the base output changes.

### Files

- `crates/diffuse-tui/src/lib.rs` — stream apply/finalize.
- `crates/diffuse-tui/src/app/sync/reload.rs` — reload helpers.

### Implementation details

1. When a stream starts, clear `left_output` and `right_output`.
2. When streaming files arrive, stage them into `base_output` (not the projected output).
3. If the active mode is projected, either:
   - keep the projected output stale and recompute at stream end, or
   - recompute the projection for affected files incrementally.
   The simpler and safer choice is to recompute the whole projection once the stream finishes.
4. On reload completion, if projected mode is active, recompute the projection and swap.

---

## 9. Phase 6 — Geometry and intrinsic-width simplification (`diffuse-tui`)

### Objective

Ensure geometry is recomputed per projection.

### Implementation details

1. `CachedGeometry` already stores `projection_mode`; keep it.
2. `IntrinsicWidthsKey` already stores `projection_mode`; keep it.
3. Because projected outputs have different rows, `bump_content()` on toggle clears caches. No change needed beyond Phase 3.

---

## 10. Phase 7 — Tests, golden invariants, and sign-off

### Objective

Verify correctness and non-regression.

### Implementation details

1. Unit tests for `project_left` / `project_right` in `diffuse-core`.
2. TUI integration tests toggling projection on a golden corpus and checking that add-like or del-like rows are absent from the rendered buffer.
3. Verify all 23 golden corpora remain byte-identical for Unified mode.
4. Run `scripts/check.sh`.

---

## 11. Open Questions

1. **Mod row kind**: Keep `Mod` (parity with render-time filtering) or convert to `Del`/`Add`? Keeping `Mod` is simpler and matches the current viewport behavior.
2. **Context budget**: Use `ENGINE_CONTEXT` (4) or a configurable value stored in `AppState`? The TUI already uses `DEFAULT_CONTEXT_LINES` (4) for context reset. A new `visual_context` field on `AppState` would allow `--context` to affect projection.
3. **Side-by-side interaction**: Should projection disable side-by-side, or should both compose? Composing them would require side-by-side rendering of an already-projected output, which is harmless but may be confusing.
4. **Count semantics**: Should projected file counts reflect only the surviving side, or the original counts? This plan recomputes from surviving rows.