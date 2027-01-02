# tests/ — integration & acceptance test guidelines

Project-wide conventions live in the root [`AGENTS.md`](../AGENTS.md); this
file covers the integration/acceptance side: the golden corpora, the fixture
file types, regeneration mechanics, and — most importantly — the review
discipline for any change in golden output.

## What lives here

- [`crates/diffuse/tests/golden.rs`](../crates/diffuse/tests/golden.rs) — the Rust golden acceptance: **two legs** over every frozen
  corpus, both asserting the wire-contract invariants and byte-identical
  output:
  1. **lib leg** — embed the engine, run the full pipeline directly.
  2. **bin leg** — spawn the built `diffuse` binary, feed it the same input,
     decode its JSON, run the SAME walk.

  The bin leg pins the wire contract ([`crates/diffuse-core/src/wire.rs`](../crates/diffuse-core/src/wire.rs)) to the engine: a JSON
  schema change breaks it even if engine semantics are unchanged.
- `golden/` — the frozen corpora (below).

## The golden corpora & validation status

> [!IMPORTANT]
> **Golden Validation Scores**:
> - **Validated Goldens (`expanded-diff-badge` at 100%, `scrollbar-grab-drag` at 98%)**: Hand-reviewed against the current lattice engine and verified as clean rendering baselines (with minor residual niggles noted for `scrollbar-grab-drag`). They serve as a strong signal against unintended regressions while allowing deliberate refinements and demonstrable improvements.
> - **0% Validated Goldens (all others)**: Re-baselined following the lattice rework and not yet re-audited end-to-end for ideal rendering quality. They serve to detect and classify engine changes rather than certify a final rendering record, and carry lower inertia when algorithmic improvements produce demonstrably cleaner diffs.

| corpus | rust walk | render golden | validation | notes |
|---|---|---|---|---|
| `diffuse/expanded-diff-badge` | ✅ | ✅ | **100% validated** | Expanded-diff toggle, status bar badge, and multi-island subword evidence gate; hand-reviewed clean baseline |
| `diffuse/scrollbar-grab-drag` | ✅ | ✅ | **98% validated** | Scrollbar grab drag, 12% min size, touch velocity scaling, and dispatch extraction (minor residual niggles) |
| `diffuse/theme-scrollbar-palette` | ✅ | ✅ | 0% validated | Theme palette, scrollbar colors, and render extraction (unreviewed post-lattice rework) |
| `diffuse/theme-light-toggle` | ✅ | ✅ | 0% validated | Light theme, terminal luminance, and import alignment fixture |
| `diffuse/row-groups-contrast` | ✅ | ✅ | 0% validated | Row groups, dark theme context contrast, and goto buffer navigation |
| `diffuse/rust-lifetime-char` | ✅ | ✅ | 0% validated | Rust lifetimes distinction and language-specific char literal parsing |
| `diffuse/pi-extension-rust-backend` | ✅ | ✅ | 0% validated | Pi review extension moved into workspace rendering from the Rust backend |
| `diffuse/opt-1-cache-regex-window-slice` | ✅ | ✅ | 0% validated | Perf commit captured as fixture |
| `diffuse/opt-2-cache-markdown-regex` | ✅ | ✅ | 0% validated | Perf commit captured as fixture |
| `diffuse/opt-3-cache-lang-profile` | ✅ | ✅ | 0% validated | Perf commit captured as fixture |
| `diffuse/opt-4-manual-scanner-prefilter` | ✅ | ✅ | 0% validated | Reflow atomicity and delimiter alignment (unreviewed post-lattice rework) |
| `diffuse/diffuse-history-mid` | ✅ | ✅ | 0% validated | Pinned 100-commit window, absolute ids |
| `synthetic/untracked-files` | ✅ | ✅ | 0% validated | Synthetic untracked additions and status representation |
| `diffuse/review-notes` | ✅ | ✅ | 0% validated | Review notes anchoring, commit scoping isolation, and callouts |
| `diffuse/ansi-optimizer` | ✅ | ✅ | 0% validated | SGR transition collapsing and terminal escape sequence optimization |
| `diffuse/fn-return-tail` | ✅ | ✅ | 0% validated | Return type slot pairing and trailing delimiter boundary alignment |
| `diffuse/osc11-query-gate` | ✅ | ✅ | 0% validated | Terminal mode query gating and interactive reflow expansion |
| `diffuse/linenum-u32` | ✅ | ✅ | 0% validated | Primitive line numbers and non-zero constructor preconditions refactoring |
| `diffuse/viewport-scroll-boundaries` | ✅ | ✅ | 0% validated | Viewport scroll boundaries and reflow expansion |
| `diffuse/container-compatibility` | ✅ | ✅ | 0% validated | Container compatibility in Gotoh alignment and submodule commit pairing (unreviewed post-lattice rework) |
| `diffuse/diffcoord-anchoring` | ✅ | ✅ | 0% validated | Two-sided coordinate anchoring, multi-line ranges, rich markdown formatting, and unanchored source line preservation |
| `diffuse/os-native-paths` | ✅ | ✅ | 0% validated | OS-native `PathBuf`/`OsString` migration across 119 files, Windows/macOS path handling, and 6-target CI test matrix |
| `calcus/c-4` | ✅ | ✅ | 0% validated | `calcus` C11 stage 4: complex numbers (`i`, rectangular/polar operations, branch cuts, and formatting) |
| `calcus/c-5` | ✅ | ✅ | 0% validated | `calcus` C11 stage 5: trigonometry, CLI flags, and multi-file module split (`calcus.c` split into `complex_math`, `lexer`, `parser`, `eval`, `format`, `main`) |
| `calcus/cpp-3` | ✅ | ✅ | 0% validated | `calcus` C++20 stage 3: `std::variant` AST refactor, right-associative exponentiation, constants (`pi`, `e`, `tau`), and real math builtins |
| `calcus/cpp-4` | ✅ | ✅ | 0% validated | `calcus` C++20 stage 4: `std::complex<double>` value model, imaginary literals, `conj`/`re`/`im`/`arg`, and complex formatting |
| `calcus/go-4` | ✅ | ✅ | 0% validated | `calcus` Go stage 4: `complex128` + `math/cmplx`, imaginary literals, `conj`/`re`/`im`/`arg`, `clearNegZero` branch-cut handling, and complex formatting |
| `calcus/go-5` | ✅ | ✅ | 0% validated | `calcus` Go stage 5: trigonometry, CLI flags, RFC-8259 JSON formatting, and module split (`main.go` split into `cmd/calcus/` and `internal/calc/`) |
| `calcus/python-4` | ✅ | ✅ | 0% validated | `calcus` Python 3.12 stage 4: `Complex` frozen dataclass, imaginary literals, `conj`/`re`/`im`/`arg`, `-0.0` branch-cut normalization, and complex formatting |
| `calcus/python-5` | ✅ | ✅ | 0% validated | `calcus` Python 3.12 stage 5: trigonometry, CLI flags, RFC-8259 JSON formatting, and module split (`calcus.py` split into `calcus/` package and `tests/`) |
| `calcus/typescript-3` | ✅ | ✅ | 0% validated | `calcus` TypeScript stage 3 (Node 22): discriminated-union AST, right-associative exponentiation, constants (`pi`, `e`, `tau`), and real math builtins |
| `calcus/typescript-4` | ✅ | ✅ | 0% validated | `calcus` TypeScript stage 4 (Node 22): `Complex` class with Smith's scaled division, imaginary literals, `conj`/`re`/`im`/`arg`, and complex formatting |
| `calcus/javascript-3` | ✅ | ✅ | 0% validated | `calcus` JavaScript stage 3 (Node 22 ESM): frozen AST factories, sticky-regex generator lexer, right-associative exponentiation, `Map`-backed constants and builtins |
| `calcus/javascript-4` | ✅ | ✅ | 0% validated | `calcus` JavaScript stage 4 (Node 22 ESM): `Complex` class with ES2022 private `#re`/`#im` fields, imaginary literals, `conj`/`re`/`im`/`arg`, and complex formatting |
| `calcus/perl-3` | ✅ | ✅ | 0% validated | `calcus` Perl v5.40 stage 3: hashref AST, right-associative exponentiation, constants (`pi`, `e`, `tau`), and real math builtins |
| `calcus/perl-4` | ✅ | ✅ | 0% validated | `calcus` Perl v5.40 stage 4: `Calcus::Complex` package with Smith's scaled division, imaginary literals, `conj`/`re`/`im`/`arg`, and complex formatting |
| `calcus/perl-5` | ✅ | ✅ | 0% validated | `calcus` Perl v5.40 stage 5: trigonometry, CLI flags, RFC-8259 JSON formatting, and module split (`calcus.pl` split into `lib/Calcus/*.pm` and `t/calcus.t`) |
| `web/meridian-3` | ✅ | ✅ | 0% validated | `web/meridian` stage 3: `archive.html` ephemeris table & disclosures, Atom 1.0 `feed.xml` with `<![CDATA[...]]>`, and responsive `@media` CSS |
| `web/meridian-4` | ✅ | ✅ | 0% validated | `web/meridian` stage 4: dark/light theme (`prefers-color-scheme`, `[data-theme]`), `@supports (color: oklch(...))`, `@keyframes`, `:has()`, `currentColor` SVG emblem, and accessibility landmarks |
| `web/meridian-5` | ✅ | ✅ | 0% validated | `web/meridian` stage 5: `@layer` + `@import` CSS split into `css/{reset,tokens,layout,components,print}.css`, print stylesheet, and validated HTML5 `report.html` form |
| `web/solstice-html-2` | ✅ | ✅ | 0% validated | `web/solstice/html` stage 2: interactive solar math, inline DOM event handlers (`onchange`, `oninput`, `onclick`, `onsubmit`, `onkeydown`), inline SVG arc, JSDoc + regex in `<script>`, single-line `<script>`, and `compass.svg` |
| `web/solstice-html-3` | ✅ | ✅ | 0% validated | `web/solstice/html` stage 3: dark/dusk themes, `@supports (color: oklch(...))`, JSON-LD, importmap, ES module, plain `text/plain` script, `currentColor` SVGs, and `twilight-band.svg` |
| `web/solstice-html-4` | ✅ | ✅ | 0% validated | `web/solstice/html` stage 4: 6-station filterable catalog, JSON/CSV export handlers, `onfocus` keyboard handler, `@media print`, single-line `<style media="print">`, and SVG `<desc>` metadata |
| `web/solstice-astro-2` | ✅ | ✅ | 0% validated | `web/solstice/astro` stage 2: Astro islands composing Vue directives (`@click`, `:class`, `v-for`, `#caption`), Svelte module script & control blocks (`{#if}`, `{:else if}`, `{@const}`, `{@html}`), theme tokens, and Markdown YAML frontmatter + fenced Vue |
| `web/solstice-astro-3` | ✅ | ✅ | 0% validated | `web/solstice/astro` stage 3: Vue `v-model`/`v-show`/keyboard handlers, Svelte `{#await}`/`:then`/`{#key}`, Astro JSON-LD & `@media print`, and Markdown TOML frontmatter + fenced Svelte/Astro |
| `web/solstice-scss-2` | ✅ | ✅ | 0% validated | `web/solstice/scss` stage 2: modular `@use`/`@forward` split, `@mixin`/`@include`/`@function`/`@return`/`@if`, `!default`, `//` comments vs URL `https://`, and Less `@{...}` interpolation |
| `web/solstice-scss-3` | ✅ | ✅ | 0% validated | `web/solstice/scss` stage 3: `!global`, `$themes` map (`@each`), `@for` tick loop with `#{...}`, `@media print`, `!important`, and Less dark mode tokens |
| `web/solstice-react-2` | ✅ | ✅ | 0% validated | `web/solstice/react` stage 2: generic `<DataTable<Station>`, multi-line JSX attrs, compound `SolarDial.Legend`/`StatusBadge.Group`, fragments `<>`/`</>`, arrow generics, and template literals |
| `web/solstice-react-3` | ✅ | ✅ | 0% validated | `web/solstice/react` stage 3: bare nested multi-line JSX tags, hyphenated/keyword attrs (`type`, `aria-live`, `aria-pressed`, `aria-sort`, `data-active`), child prose, HTML entities (`&mdash;`, `&#176;`), and CSV regex literal |
| `data/sql-2` | ✅ | ✅ | 0% validated | `data/sql` stage 2: recursive station tree CTE, sliding window frames (`PRECEDING`, `CURRENT ROW`), `LATERAL` JSONB expansion, `FILTER` aggregates, generated column, GIN index, and materialized view |
| `data/sql-3` | ✅ | ✅ | 0% validated | `data/sql` stage 3: `-- /* ... */` line comment, `EXPLAIN (ANALYZE, BUFFERS)`, `SIMILAR TO`, range-partitioned rollup table, PL/pgSQL `$$` trigger function (`:=`, `RAISE EXCEPTION`), and staged CTE upsert |
| `data/graphql-2` | ✅ | ✅ | 0% validated | `data/graphql` stage 2: `TelemetryEvent` union, `Calibrated` interface, repeatable `@rateLimit`/`@auth` directives, `@oneOf` input, `@defer`/`@stream`, inline fragments, multi-line block strings, and `Subscription` root |
| `data/graphql-3` | ✅ | ✅ | 0% validated | `data/graphql` stage 3: Apollo Federation v2 `federation.graphql` (`@link`, composite `@key`, `@shareable`, `@requires`, `@provides`, `@interfaceObject`, `@composeDirective`), composed fragments, introspection, and batch mutation |
| `web/solstice-php-2` | ✅ | ✅ | 0% validated | `web/solstice/php` stage 2: PHP 8 attributes (`#[Attribute]`, `#[Route]`, `#[Override]`), `#` comments vs attributes, arrow functions, union types, `<=>`, `??=`, heredoc/nowdoc, and inline `<?= ... ?>` inside `<option>` |
| `web/solstice-php-3` | ✅ | ✅ | 0% validated | `web/solstice/php` stage 3: `TelemetryFormat` interface, `LogsTelemetry` trait, `yield` generator, `try`/`catch`/`finally`, `self::`/`static::`, `__DIR__`/`__CLASS__`, numeric literals, and hybrid `<style>`+`<script>`+PHP |

The terminal render walk in [`crates/diffuse/tests/golden.rs`](../crates/diffuse/tests/golden.rs) (`terminal_render_golden_walk`)
covers the corpora; it locks `.pager.render.dark.txt`, `.pager.render.light.txt`,
`.pager.render.raw.txt`, `.pager.render.side-by-side.txt`, `.pager.render.expanded.txt`,
`.pager.render.left.txt`, and `.pager.render.right.txt` pager renders, alongside the
`.tui.{init,top,bot}.{48x24,120x36,200x60}.render.{dark,light}.txt`
interactive reviewer frames. `tests/golden/` is the single canonical copy.

## Fixture file structure per corpus

All fixture files live under dedicated subdirectories `tests/golden/<project>/<corpus>/`
as plain, uncompressed files for optimal git visual tracking and diffing (for
example, `tests/golden/diffuse/<corpus>/`, `tests/golden/synthetic/untracked-files/`,
and `tests/golden/calcus/<lang>-<stage>/`).
Frozen inputs live under `fixture/` as a sparse workspace-relative tree so the
harness can pass them straight to `--old-dir`/`--new-dir`; expected outputs
live under `expect/`:

1. **`fixture/diff.patch`** — the frozen unified diff patch.
2. **`meta.json`** (corpus root) — provenance only: the harvested `revision` (pinned to short commit ids or `<ref>^!` for single-commit ranges), plus `repo_key`/`rev_key` when the corpus carries review notes. It lists no file paths — the file set is derived from `fixture/diff.patch` itself (new side keyed by `path`, old side by the rename source), and side presence from the trees below: a path with `fixture/old/<path>` has old-side content, and one with `fixture/new/<path>` has new-side content.
3. **`fixture/old/<path>` / `fixture/new/<path>`** — individual uncompressed snapshots for old and new file contents, stored at their workspace-relative paths (added files appear only under `new/`, deleted files only under `old/`).
4. **`fixture/notes.json`** — harvested review notes, when the corpus carries them.

All reference outputs generated by the engine live under the dedicated `expect/` subdirectory:

5. **`expect/wire.jsonl`** — the frozen *wire-contract output* (token-stream JSON Lines) of the lib leg; both legs match it byte-for-byte. Changes whenever engine behavior **deliberately** changes.
6. **`expect/pager.render.dark.txt`** — the frozen *terminal rendered* pager output under default dark theme. It locks the hand-tuned visual preferences (strike/fill minimums, anchor pairings, move-block shape, reverse-stretch).
7. **`expect/pager.render.light.txt`** — the frozen *terminal rendered* pager output under light theme (`DiffuseTheme::light()`).
8. **`expect/pager.render.raw.txt`** — the frozen *terminal rendered* pager output under raw diff mode (`--raw`).
9. **`expect/pager.render.side-by-side.txt`** — the frozen dark-theme pager output under split dual-pane layout (161 columns: 80-col left pane, 1-col divider, 80-col right pane).
10. **`expect/pager.render.expanded.txt`** — the frozen dark-theme pager output with modification rows expanded (`--expand-mods`).
11. **`expect/pager.render.left.txt`** — the frozen dark-theme pager output projected to the left (pre-image) side (`--left`).
12. **`expect/pager.render.right.txt`** — the frozen dark-theme pager output projected to the right (post-image) side (`--right`).
13. **`expect/tui.{init,top,bot}.{48x24,120x36,200x60}.render.{dark,light}.txt`** — the frozen *interactive TUI* screen renders across three states (`init` pre-stream, `top` post-stream initial view, and `bot` after navigating to bottom via `G`) and three viewport dimensions: phone (`48x24`), 720p desktop (`120x36`), and 1200p+ desktop (`200x60`).
14. **`expect/markdown.md`** — the frozen *GitHub-Flavored Markdown* output locking table metrics and code representation.
15. **`expect/structure.txt`** — the frozen *structural row dump*: every row of every hunk rendered through its `Display` form (`[group]{old:>4} {new:>4} [icon]│[runs]`, merged same-kind runs, no styling, backslashes and ASCII control characters backslash-escaped), under `=== path ===` and `@@ … @@` headings. Emitted by `diffuse --structure` / `diffuse parse --structure` (`diffuse::render_structure_output` / `diffuse::render_file_structure`), and validated by both the library leg (`assert_structure_matches`, **first** in `run_lib_leg` ahead of `expect/wire.jsonl` so pairing, move, grouping, and subword regressions fail with a concise unified diff before full wire inspection) and the binary leg (`run_bin_structure_leg`). Regenerate with `UPDATE_STRUCTURE=1`.

The binary smoke suite (`bin_smoke_untracked_files`, `bin_smoke_expanded_diff_badge`, `bin_smoke_review_notes`) runs `diffuse` end-to-end across all four CLI output legs (`--jsonl` via `run_bin_leg`, `--structure` via `run_bin_structure_leg`, `-m` via `run_bin_markdown_leg`, and `--pager --unified --color=always --theme dark` via `run_bin_pager_leg`) concurrently per corpus, while all 26 corpora execute the full in-process library acceptance (`golden_acceptance` and `projection_idempotence`).

## Building a new golden fixture

A new corpus is a **deliberate corpus change** — it requires human
sign-off (root `AGENTS.md`). The fixture lands in `tests/golden/` as the
single canonical copy of the Rust acceptance.

### 1. Pick the source repo and range

- **Snapshot corpora** (`diffuse/<name>`, e.g. `diffuse/pi-extension-rust-backend`): a small,
  curated diff exercising the paths under development.
- **History corpora** (`<repo>-history-mid`, e.g. `diffuse-history-mid`):
  a whole-evolution stress corpus — a fixed window of a repo's history
  (e.g. `HEAD~100..HEAD`), never so large the fixture stops being useful
  (multi-MB JSON, minutes-long walks).

Always harvest with **absolute ranges** (`harvest` resolves any
expression to short commit ids or `<ref>^!`, so the recorded revision can never
re-resolve to a different window).
When harvesting from the `diffuse` repository itself, `harvest` automatically
excludes `tests/golden` and `tests/lang` from the diff and creates lightweight git tags (`<name>`
for single commits, or `<name>-beg` and `<name>-end` for multi-commit ranges)
pointing to the harvested revisions. `harvest` also auto-tags harvested commits
when harvesting from `tests/lang` (`diffuse-lang`), using `<project>/<name>`
(derived from `--output`, e.g., `calcus/c-4`, `web/solstice-react-2`, `data/sql-2`)
to avoid collisions across subprojects sharing a language target. This provides direct
reference parity and enables rendering the golden changeset via `diffuse <tag>^!`.

### 2. Harvest the corpus

```sh
harvest -o tests/golden/<project>/<name> <base>..<head>
```

The harvester writes `fixture/diff.patch`, the old/new side snapshots as
sparse trees under `fixture/old/` and `fixture/new/`, `meta.json` (the pinned
revision plus note keys) at the corpus root, and `fixture/notes.json`
when review notes are present.
which creates a lightweight git tag at the harvested commit in the source
repository (named after the corpus directory, or a custom name if specified
via `--tag <name>`). This ensures immediate visual verification and review
via `diffuse <name>^!`. The old-side snapshots are what `apply_oracle`
needs to mechanically prove `apply(diff, old) == new` — a range harvest always
carries them.

### 3. Probe before wiring

Run the pipeline + the cluster DP verifier over the raw fixture first
(e.g., verifying pipeline timing, cluster count, transition histogram,
and absence of projection failures). A corpus that trips invariant
failures or pathological runtime should be fixed or rejected **before**
it joins `corpus_tests!` — a frozen corpus that fails is a blocker, not a
signal.

### 4. Wire it in

- [`crates/diffuse/tests/golden.rs`](../crates/diffuse/tests/golden.rs) → `corpus_tests!`: add
  `(<mod_name>, "<project>/<name>", <num_files>)` — asserts that the corpus parses into
  the exact expected number of files.

### 5. Generate the expected outputs

- **wire/render/markdown** — `GEN_GOLDEN=1 cargo test --test golden`
  (writes every corpus's frozen outputs; unchanged ones rewrite
  byte-identically, so it is safe). The individual flags `UPDATE_WIRE`,
  `UPDATE_RENDER` (or `UPDATE_PAGER` / `UPDATE_TUI`), `UPDATE_MARKDOWN`, and
  `UPDATE_STRUCTURE` scope a single output type.

### 6. Review & land

- The wire diff for a new corpus is pure addition — agent-review it for
  the usual quality signals (sane pairings, no garbage mods), then get
  the human's visual sign-off on the rendered scrolldown before landing.
- Update the corpora table above (and any stale counts in docs).

## Regeneration mechanics

- **wire/render/markdown** — run the rust acceptance with `GEN_GOLDEN=1`
  or the scoped flags (`UPDATE_WIRE=1`, `UPDATE_RENDER=1`, `UPDATE_PAGER=1`,
  `UPDATE_TUI=1`, `UPDATE_MARKDOWN=1`, `UPDATE_STRUCTURE=1` — e.g. `UPDATE_RENDER=1 cargo test --test golden`).
  Without a flag, a mismatch prints a structured per-row diff and fails.
- **Never regenerate any golden to make a test pass.** A failing golden
  means the engine deviates from the reviewed ideal; find the deviation.

## Review discipline for golden changes — the signoff gate

**Every change in golden output (`*.wire.jsonl`, `*.render.txt`,
`*.markdown.md`) requires BOTH agent review and human review.**

### Agent review (every time, before presenting the change)

The agent must walk the diff and **assert the new representation is
strictly better — or at least equivalently good — than the previous one**.
Concretely:

- Every changed region must be attributable to the intended behavior
  change; there must be no unexplained changes elsewhere in the corpus.
- Row-kind flips (`add`↔`ctx`, `mod`↔`del`+`add`, …), line renumbering,
  and moved rows must be consistent with the intent (e.g. semantic sliding
  snapping a boundary), not artifacts.
- Token runs must not degrade: common runs shouldn't shrink, struck/fill
  fragmentation shouldn't grow, and mid-word splits shouldn't appear where
  they didn't before.
- The full invariant walk and `apply_oracle` (string & hunk equivalence)
  must pass on every corpus.

**Anything questionable — anything the agent cannot confidently assert is
better-or-equivalent — requires explicit human review and signoff before
the fixture is accepted.** When in doubt, flag it and pause; do not
rationalize a suspicious diff.

### Human review & signoff

- The human does a **visual review** of the rendered before/after to catch
  obvious visual defects (mispaired lines, garbled runs, nonsense hunks) that
  mechanical checks cannot detect.
- Golden fixtures land in the tree only after this signoff — normally just
  before committing (per the root commit policy).
- If the user has instructed the agent to commit automatically, the agent
  may mark a phase complete after its own agent review above — but it must
  still **highlight anything that looks suspicious and pause for review,
  even when explicitly asked to commit.**

### Tie-in with plan phase status

Phase checkboxes in `plan/` follow [`plan/Plan Guidelines.md`](../plan/Plan%20Guidelines.md):
a phase is marked done (`[x]`) only after review — human review in the
normal flow, agent review (per above) when auto-commit was instructed.
While work is underway, the phase carries the in-progress marker (`[·]`).
