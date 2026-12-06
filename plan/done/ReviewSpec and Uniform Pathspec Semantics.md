# ReviewSpec and Uniform Pathspec Semantics

## Roadmap & Status

- [x] **Step 1 (Action)** — [Extract `diffuse-parse::pathspec`, introduce `GitCompare` in `diffuse-git`, and decouple pathspecs from comparison mode](#step-1-action--extract-diffuse-parsepathspec-introduce-gitcompare-in-diffuse-git-and-decouple-pathspecs-from-comparison-mode)
- [x] **Step 2 (Action)** — [Introduce `ReviewSpec`, `ReviewSubject`, and `NotesScope` in `diffuse-core`](#step-2-action--introduce-reviewspec-reviewsubject-and-notesscope-in-diffuse-core)
- [x] **Step 3 (Action)** — [Add uniform pathspec filtering, unmodified materialization, and fail-fast / end-of-stream pathspec validation](#step-3-action--add-uniform-pathspec-filtering-unmodified-materialization-and-fail-fast--end-of-stream-pathspec-validation)
- [x] **Step 4 (Action)** — [Migrate `diffuse-tui` `AppState`, reloads, and actions onto `ReviewSpec`](#step-4-action--migrate-diffuse-tui-appstate-reloads-and-actions-onto-reviewspec)
- [x] **Step 5 (Action)** — [Migrate `diffuse` CLI, completion, and `notes_cli` onto `ReviewSpec` and retire `ReviewTarget`](#step-5-action--migrate-diffuse-cli-completion-and-notes_cli-onto-reviewspec-and-retire-reviewtarget)

---

## Executive Summary

### Problem

`ReviewTarget` ([crates/diffuse-git/src/types/target.rs](../crates/diffuse-git/src/types/target.rs)) currently conflates three separate concerns into a single flat struct inside `diffuse-git`:

1. **Un-normalized git comparison modes**: `(range: Option<RevisionRange>, git_revs: Vec<String>, staged: bool)` allows invalid combinations (e.g., `staged: true` alongside `range: Some(...)`) and forces every consumer to repeat fragile `if/else` precedence chains.
2. **Layer leakage across crates**: `diffuse-git` carries review-notes fields (`rev_key`, `Repo::key`) while non-git inputs (`diffuse a/ b/`, `--diff foo.patch`, piped `<stdin>`) fabricate unrooted `Repo::from_key(...)` values just to give `AppState` and `notes_cli` a display title and notes key. `diffuse-core` then needs a separate `ReviewTargetNotesExt` extension trait solely because `ReviewTarget` lives in a lower crate.
3. **Inconsistent pathspec semantics and duplicated TUI state**: `AppState` mirrors seven overlapping fields (`target`, `repo`, `repo_key`, `rev_key`, `repo_root`, `git_revs`, `notes_path`) and checks `repo_root.as_os_str().is_empty()` as a git-vs-non-git sentinel. Meanwhile, `-- <pathspecs...>` filtering only operates on git reviews, not on directory pairs, patch files, or piped diff streams, and non-existent positive pathspecs silently produce empty output instead of reporting the error.

### Architectural Invariants

1. **Strict crate boundaries** ($\text{diffuse-parse} \to \text{diffuse-git} \to \text{diffuse-core} \to \text{diffuse-tui} \to \text{diffuse}$):
   - `diffuse-parse` owns pure pathspec parsing and matching (`diffuse_parse::pathspec`) with zero git/gix dependencies so both `diffuse-git` and `diffuse-core` share it cleanly.
   - `diffuse-git` models only git comparison state (`GitCompare`), with zero notes, patch-file, or stdin concepts.
   - `diffuse-core` owns `ReviewSpec`, `ReviewSubject`, and `NotesScope`.
2. **Make illegal states unrepresentable**:
   - `GitCompare` is an exhaustive four-variant enum (`Worktree`, `Staged`, `RevToWorktree`, `Range`).
   - `NotesScope` holds concrete `db_path: PathBuf` and non-empty `repo_key: String` (with optional `rev_key: Option<String>`), wrapped in `Option<NotesScope>` on `ReviewSpec` so notes are either completely disabled (`None`) or structurally valid (`Some`).
   - `ReviewSubject` is an exhaustive four-variant enum (`Git`, `Paths`, `PatchFile`, `DiffStream`) eliminating fake unrooted `Repo` sentinels.
3. **Uniform pathspec semantics across all subjects**:
   - Positive pathspecs (`paths: Vec<String>`) live once on `ReviewSpec` and apply to every subject (`Git`, `Paths`, `PatchFile`, `DiffStream`), honoring existing exclusions (`:!`, `:(exclude)`, `^`).
   - Exact unchanged file pathspecs materialize as `FileStatus::Unmodified` whenever a backing tree/directory exists (`Git` and `Paths`), while directory pathspecs emit only changed files.
   - Missing positive pathspecs never fail silently:
     - Random-access subjects (`Git`, `Paths`) **fail fast** before streaming/TUI launch (exit code `2`), while live TUI watcher reloads stay graceful if a file disappears mid-session.
     - Streaming subjects (`PatchFile`, `DiffStream`) remain strictly **single-pass**: emit all matching files as normal, track unmatched positive pathspecs, emit a warning per unmatched pathspec at end-of-stream (`stderr` in CLI / status bar in TUI), and exit with code `2` in one-shot CLI mode when one or more positive pathspecs matched nothing.
   - Exclusion patterns (`:!`, `:(exclude)`, `^`) never trigger missing-pathspec errors or warnings.

---

## Step 1 (Action) — Extract `diffuse-parse::pathspec`, introduce `GitCompare` in `diffuse-git`, and decouple pathspecs from comparison mode

### Scope & Files

- [crates/diffuse-parse/src/pathspec.rs](../crates/diffuse-parse/src/pathspec.rs) (new module) and [crates/diffuse-parse/src/lib.rs](../crates/diffuse-parse/src/lib.rs)
- [crates/diffuse-git/src/types/compare.rs](../crates/diffuse-git/src/types/compare.rs) (new module) and [crates/diffuse-git/src/types/mod.rs](../crates/diffuse-git/src/types/mod.rs)
- [crates/diffuse-git/src/status.rs](../crates/diffuse-git/src/status.rs)
- [crates/diffuse-git/src/diff/repo.rs](../crates/diffuse-git/src/diff/repo.rs)
- [crates/diffuse-git/src/lib.rs](../crates/diffuse-git/src/lib.rs)

### Design

1. Extract pure pathspec parsing and matching into [crates/diffuse-parse/src/pathspec.rs](../crates/diffuse-parse/src/pathspec.rs) (re-exported from `diffuse-parse`, `diffuse-git`, and `diffuse-core`):
   - `pathspecs_match(path: &str, pathspecs: &[String]) -> bool`
   - `pathspec_is_exclude(raw: &str) -> bool`
   - `pathspec_is_glob(raw: &str) -> bool`
   - `pathspec_clean(raw: &str) -> &str`
   - `pathspec_matches_single(path: &str, pat: &str) -> bool`
2. Define `GitCompare` in `diffuse-git`:
   ```rust
   #[derive(Debug, Clone, PartialEq, Eq)]
   pub enum GitCompare {
       /// Working tree vs. index (+ untracked files): `diffuse`
       Worktree,
       /// Staged index vs. HEAD: `diffuse --staged`
       Staged,
       /// Working tree vs. a single commit or ref: `diffuse HEAD~1`
       RevToWorktree { base: String },
       /// Commit-to-commit range: `a..b`, `a...b`, `c^!`, `a b`
       Range {
           range: RevisionRange,
           /// Raw user revspec(s) preserved for display (e.g. `HEAD^!`).
           raw: Vec<String>,
       },
   }
   ```
   Provide `GitCompare::resolve(repo: &Repository, git_revs: &[String], staged: bool) -> Self`, `GitCompare::to_ref_pair(&self) -> RefPair`, `GitCompare::commit_range(&self, repo: &Repository) -> Option<String>`, `GitCompare::single_commit(&self, repo: &Repository) -> Option<String>`, and `GitCompare::is_staged(&self) -> bool`.
3. Update `Repository` and `diff` APIs in `diffuse-git` to accept `&GitCompare` and `paths: &[String]` separately (keeping temporary thin compatibility shims on `ReviewTarget` only until Step 5 removes `ReviewTarget`):
   - `Repository::file_statuses(&self, compare: &GitCompare, paths: &[String])`
   - `Repository::pathspec_candidates(&self, compare: &GitCompare)`
   - `Repository::pathspec_exists(&self, compare: &GitCompare, raw_pathspec: &str) -> bool` (checks blob/tree existence in endpoint tree(s), index, or working tree as appropriate for `compare`)
   - `diff_repository(repo: &Repository, compare: &GitCompare, paths: &[String], context: u32, mode: WhitespaceMode)`
   - `stream_repository_diffs_with_options(repo: &Repository, compare: &GitCompare, paths: &[String], ...)`
4. Extend `diff_paths` in [crates/diffuse-git/src/diff/repo.rs](../crates/diffuse-git/src/diff/repo.rs) to accept `paths: &[String]`, filter directory walks with `pathspecs_match`, and materialize exact unchanged file pathspecs as `FileStatus::Unmodified` (while skipping unchanged files for directory pathspecs).

### Verification Targets

- Exhaustive unit tests for `GitCompare::resolve` across all four variants (including `c^!`, `a..b`, `a...b`, `a b`, single rev, staged, empty).
- Unit tests for `Repository::pathspec_exists` across commit ranges, staged, and working tree (files, directories, deleted files, nonexistent paths).
- Unit tests for `diff_paths` with directory pathspecs, exact unchanged file pathspecs, exclusions, and missing pathspecs.

---

## Step 2 (Action) — Introduce `ReviewSpec`, `ReviewSubject`, and `NotesScope` in `diffuse-core`

### Scope & Files

- [crates/diffuse-core/src/spec.rs](../crates/diffuse-core/src/spec.rs) (new module, replacing `crates/diffuse-core/src/repo.rs` extension trait role)
- [crates/diffuse-core/src/lib.rs](../crates/diffuse-core/src/lib.rs)
- [crates/diffuse-core/src/git/mod.rs](../crates/diffuse-core/src/git/mod.rs), [load.rs](../crates/diffuse-core/src/git/load.rs), [stream.rs](../crates/diffuse-core/src/git/stream.rs)

### Design

1. Define the canonical review specification types in `diffuse-core`:
   ```rust
   #[derive(Debug, Clone, PartialEq, Eq)]
   pub struct NotesScope {
       pub db_path: PathBuf,
       pub repo_key: String,
       pub rev_key: Option<String>,
   }

   #[derive(Debug, Clone, PartialEq, Eq)]
   pub enum ReviewSubject {
       Git { root: PathBuf, compare: GitCompare },
       Paths { old: PathBuf, new: PathBuf },
       PatchFile(PathBuf),
       DiffStream { label: String },
   }

   #[derive(Debug, Clone, PartialEq, Eq)]
   pub struct ReviewSpec {
       pub subject: ReviewSubject,
       pub paths: Vec<String>,
       pub notes: Option<NotesScope>,
   }
   ```
2. Move `matched_rev_keys(&self, db: &NotesDB) -> Vec<&str>` directly onto `NotesScope`, retiring the `ReviewTargetNotesExt` trait.
3. Provide ergonomic constructors and accessors on `ReviewSpec`:
   - `ReviewSpec::git(root, compare, paths, notes)`
   - `ReviewSpec::paths(old, new, paths, notes)`
   - `ReviewSpec::patch_file(path, paths, notes)`
   - `ReviewSpec::diff_stream(label, paths, notes)`
   - `ReviewSpec::display_name(&self) -> String` (derives from `notes.repo_key`, git root basename, `old ↔ new`, patch filename, or stream label)
   - `ReviewSpec::git_subject(&self) -> Option<(&Path, &GitCompare)>` and `git_subject_mut(&mut self) -> Option<(&Path, &mut GitCompare)>`
   - `ReviewSpec::notes_keys(&self) -> (Option<&str>, Option<&str>)`
   - `ReviewSpec::matches_path(&self, file_path: &str, cwd: &Path) -> bool`
4. Update `load_git_repo_with_notes`, `load_git_repo_subset_with_notes`, and `stream_git_repo_to_producer` to take `&GitCompare` and `paths: &[String]` / `explicit_paths: &[String]` directly rather than re-parsing `base_args: &[String]` and `staged: bool` at every call site.

### Verification Targets

- Unit tests in `diffuse-core` covering all four `ReviewSubject` variants, `NotesScope::matched_rev_keys`, `ReviewSpec::display_name`, and `None` vs `Some(NotesScope)` invariants.

---

## Step 3 (Action) — Add uniform pathspec filtering, unmodified materialization, and fail-fast / end-of-stream pathspec validation

### Scope & Files

- [crates/diffuse-core/src/git/mod.rs](../crates/diffuse-core/src/git/mod.rs), [load.rs](../crates/diffuse-core/src/git/load.rs), [stream.rs](../crates/diffuse-core/src/git/stream.rs)
- [crates/diffuse-core/src/streaming.rs](../crates/diffuse-core/src/streaming.rs)
- [crates/diffuse-git/src/diff/repo.rs](../crates/diffuse-git/src/diff/repo.rs)

### Design

1. **Random-access validation (`Git` and `Paths`)**:
   - Add `validate_git_pathspecs(repo_root: &Path, repo: &Repository, compare: &GitCompare, paths: &[String]) -> Result<(), Vec<String>>` and `validate_disk_pathspecs(old: &Path, new: &Path, paths: &[String]) -> Result<(), Vec<String>>`.
   - Skip exclusion patterns (`:!`, `:(exclude)`, `^`) and globs (`*`, `?`, `[`).
   - For every positive literal pathspec (handling CWD-relative normalization for `Git`), verify it exists as a file or directory in the active target (for `Git`: endpoint tree(s), index, or working tree depending on `GitCompare`; for `Paths`: `old` or `new` tree on disk).
   - Return every missing pathspec in input order so the CLI can fail fast with clear error messages and exit code `2` before starting streaming or entering the TUI.
   - Live TUI watcher reloads bypass startup fail-fast validation so deleting a file mid-session stays graceful.
2. **Unmodified materialization for `Paths`**:
   - In `diff_paths` (directory-to-directory mode), if an exact file pathspec in `paths` exists identically in `old` and `new`, emit it as `FileStatus::Unmodified` with `new_content` / `old_content` (and `is_binary` when binary), matching `Git` behavior.
   - In file-to-file mode (`diffuse a.rs b.rs`), if both files are identical, emit `FileStatus::Unmodified` rather than an empty `Modified` entry.
3. **Single-pass streaming filtering & unmatched tracking (`PatchFile` and `DiffStream`)**:
   - Extend `stream_diff_reader`, `stream_diff_reader_mapped`, and `stream_diff_reader_batch_mapped` to accept `paths: Vec<String>` and return `StreamParseOutcome { parse_result: Result<(), HunkCountMismatch>, unmatched_pathspecs: Vec<String> }`.
   - During the single parse pass, drop files failing `pathspecs_match` (checking both `f.path` and `f.old_path`) before enqueueing `FileJob`s.
   - Record which positive pathspecs matched at least one file (`!pathspec_is_exclude(ps)`).
   - After stream EOF, emit `unmatched_pathspecs` in input order via the outcome channel.

### Verification Targets

- Integration tests in [crates/diffuse/tests/cli.rs](../crates/diffuse/tests/cli.rs) covering:
  - `Git`: missing pathspec exits `2` with clear `stderr` error; exclusion of nonexistent path succeeds (`0`).
  - `Paths`: directory pair with exact unchanged file pathspec emits `FileStatus::Unmodified`; directory pathspec emits only changed files; missing pathspec exits `2`.
  - `PatchFile` (`--diff`) & `DiffStream` (stdin): matching pathspecs filter output cleanly; exclusions (`:!foo`) exclude matching files; unmatched positive pathspec still outputs all matching files, prints `diffuse: warning: pathspec '<p>' did not match any file(s)` to `stderr`, and exits `2`.
- Complementary unit tests for single-pass batch vs. sequential streaming pathspec tracking and file-to-file identical `diff_paths`.

---

## Step 4 (Action) — Migrate `diffuse-tui` `AppState`, reloads, and actions onto `ReviewSpec`

### Scope & Files

- [crates/diffuse-tui/src/app/mod.rs](../crates/diffuse-tui/src/app/mod.rs), [init.rs](../crates/diffuse-tui/src/app/init.rs), [load.rs](../crates/diffuse-tui/src/app/load.rs)
- [crates/diffuse-tui/src/app/notes/](../crates/diffuse-tui/src/app/notes/) (`mutations.rs`, `draft.rs`, `sync.rs`, `callout.rs`)
- [crates/diffuse-tui/src/actions.rs](../crates/diffuse-tui/src/actions.rs)
- [crates/diffuse-tui/src/lib.rs](../crates/diffuse-tui/src/lib.rs), [event.rs](../crates/diffuse-tui/src/event.rs), [app/dispatch/command.rs](../crates/diffuse-tui/src/app/dispatch/command.rs)
- Affected TUI unit & integration tests

### Design

1. Replace `AppState`'s duplicated context fields (`target`, `repo`, `repo_key`, `rev_key`, `repo_root`, `git_revs`, `notes_path`) with `pub spec: ReviewSpec` (retaining minimal convenience accessors on `AppState` where helpful for readability).
2. Remove the separate `notes_path: PathBuf` parameter from `run_tui` / `run_session` (already owned by `spec.notes`).
3. Simplify `actions.rs`:
   - `reload_diff`, `reload_specific_files`, `stage_action`, `unstage_action`, `discard_action`, and `toggle_staged_action` match directly on `state.spec.subject` (`ReviewSubject::Git { root, compare }`).
   - `toggle_staged_action` exhaustively matches `GitCompare::{Worktree, Staged, RevToWorktree, Range}`.
4. Surface `StreamParseOutcome.unmatched_pathspecs` in `run_session` as an ephemeral status-bar warning when a patch/stream finishes with unmatched pathspecs.
5. Guard all notes disk reads/writes on `if let Some(ref notes) = self.spec.notes`; when `None`, notes mutations and disk reloads are clean no-ops.

### Verification Targets

- Update TUI test constructors (`notes: None` when notes are not under test; `Some(NotesScope { .. })` when notes are tested).
- Verify all TUI integration tests, golden TUI renders, and `test_reload_diff_and_toggle_staged_preserve_pathspecs` pass unchanged.

---

## Step 5 (Action) — Migrate `diffuse` CLI, completion, and `notes_cli` onto `ReviewSpec` and retire `ReviewTarget`

### Scope & Files

- [crates/diffuse/src/cli/dispatch.rs](../crates/diffuse/src/cli/dispatch.rs)
- [crates/diffuse/src/cli/complete.rs](../crates/diffuse/src/cli/complete.rs)
- [crates/diffuse/src/notes_cli/](../crates/diffuse/src/notes_cli/) (`mod.rs`, `add.rs`, `list.rs`, `mutate.rs`)
- [crates/diffuse/src/bin/harvest/main.rs](../crates/diffuse/src/bin/harvest/main.rs)
- [crates/diffuse/src/lib.rs](../crates/diffuse/src/lib.rs)
- Remove [crates/diffuse-git/src/types/target.rs](../crates/diffuse-git/src/types/target.rs) and `Repo` unrooted-key hacks from [crates/diffuse-git/src/types/repo.rs](../crates/diffuse-git/src/types/repo.rs) (retaining only what pure git needs, or retiring `Repo` if `PathBuf` + `Repository` covers all remaining uses).

### Design

1. In [dispatch.rs](../crates/diffuse/src/cli/dispatch.rs):
   - Construct `ReviewSpec` once per dispatch path (`dispatch_git_review`, `dispatch_path_diff`, `dispatch_diff_stream`) with `paths` wired into all three.
   - Run `validate_git_pathspecs` / `validate_disk_pathspecs` upfront and exit `2` with diagnostic errors on missing positive pathspecs.
   - For `PatchFile` / `DiffStream` one-shot output, print warnings to `stderr` for each entry in `outcome.unmatched_pathspecs` after writing the output and exit `2` if non-empty.
2. In [complete.rs](../crates/diffuse/src/cli/complete.rs):
   - Resolve `GitCompare::resolve(&repo, &ctx.git_revs, ctx.staged)` directly and call `repo.pathspec_candidates(&compare)` without constructing a fake review target.
3. In `notes_cli` and `harvest`:
   - Construct `ReviewSpec` / `NotesScope` directly.
4. Remove deprecated `ReviewTarget` and `ReviewTargetNotesExt` re-exports from `diffuse-git`, `diffuse-core`, and `diffuse` (including prelude).

### Verification Targets

- Full `scripts/check.sh` pass (zero warnings, all unit, integration, and 23 golden acceptance tests passing cleanly).
- Verify no leftover references to `ReviewTarget` or `ReviewTargetNotesExt` remain across the workspace.
