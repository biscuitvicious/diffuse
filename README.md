# diffuse — terminal diff viewer & lightweight agent review

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Build & Test](https://img.shields.io/badge/checks-passing-brightgreen.svg)](scripts/check.sh)

- 100% free & open source (MIT).
- Colors any diff in the terminal.
- Interactive terminal UI for viewing and editing diffs.
- Side-by-side, unified, expanded unified, raw, and single-sided projection modes.
- High-level diff concepts: multiline reflows, moved blocks.
- Leave notes for your agent to pick up and resolve using the `diffuse notes` subcommand.
- Incremental streaming of large diffs (100k+ changed lines).
- Embeddable diff solver and algorithm library (Rust).

*diffuse* is a diff analysis engine, ANSI terminal renderer, and interactive
code review interface, implemented natively in Rust.

Conventional diff tools report only inserted and deleted lines. *diffuse*
reconstructs the finer-grained structure of a change: which removed line
became which added line, which blocks merely relocated, and what changed
within rewritten lines, down to the individual token.

---

## Table of Contents

- [1. Capabilities](#1-capabilities)
- [2. Installation](#2-installation)
- [3. Command-Line Usage](#3-command-line-usage)
  - [3.1. Interactive review](#31-interactive-review)
  - [3.2. Selecting what to review](#32-selecting-what-to-review)
  - [3.3. Non-interactive output](#33-non-interactive-output)
  - [3.4. Review notes CLI](#34-review-notes-cli)
  - [3.5. Session logs](#35-session-logs)
  - [3.6. Shell completions](#36-shell-completions)
  - [3.7. Options reference](#37-options-reference)
  - [3.8. Environment variables & custom themes](#38-environment-variables--custom-themes)
- [4. The Interactive Reviewer](#4-the-interactive-reviewer)
  - [4.1. Screen layout](#41-screen-layout)
  - [4.2. Keybindings](#42-keybindings)
  - [4.3. Mouse interaction](#43-mouse-interaction)
  - [4.4. Review notes](#44-review-notes)
- [5. Embedding *diffuse* in a Rust application](#5-embedding-diffuse-in-a-rust-application)
- [6. Key Entry Points](#6-key-entry-points)
- [7. Contributing](#7-contributing)
- [8. License](#8-license)

---

## 1. Capabilities

Given a unified diff, optionally accompanied by the pre- and post-image
file contents, *diffuse* performs the following analyses:

- **Line correspondence.** Deleted and added lines are paired into
  modifications wherever the evidence supports it. This includes
  asymmetric cases: one deletion stretched across several additions,
  several deletions merged into one addition, and re-wrapped text
  reflowed as a unit.
- **Relocation detection.** Blocks that reappear elsewhere are classified
  as moves and distinguished from genuine deletions and insertions.
- **Sub-line alignment.** Within paired lines, the engine computes
  token-level correspondence, separating unchanged characters from struck
  (removed) and filled (added) runs.
- **Syntax classification.** Tokens are annotated with language-specific
  syntactic roles (such as keywords, strings, comments, operators, and
  punctuation) across built-in profiles for Rust, TypeScript/JavaScript,
  Python/Starlark, Shell, Makefile, C, C++, Java, Go, Markdown (including
  fenced-code highlighting), TOML, YAML, and JSON/JSONL, with built-in
  filename rules for common config and build files (such as `Cargo.lock`,
  `Makefile`, `BUILD`, and `.env`).
- **Flexible layouts and projections.** Automatically uses side-by-side
  (split) layout when both panes individually reach at least 80 columns,
  alongside unified inline view, expanded modification rows, raw unified
  diff, and left (pre-image) / right (post-image) projections.
- **Live repository watching & direct path diffing.** A background
  filesystem watcher refreshes working-tree changes and notes updates
  automatically in the interactive reviewer (disable with `--no-watch`).
  Standalone files and directories can also be compared directly without
  a git repository (`diffuse old.rs new.rs`).
- **Theming and terminal integration.** Automatic light/dark background
  detection uses environment hints and non-leaking OSC 11 terminal
  queries, paired with built-in dark/light palettes and user-supplied
  TOML themes.
- **Renderer-agnostic output.** The result is a structured token stream
  per changed row, serializable as JSON or JSON Lines. The terminal
  interface is one consumer of this stream; the engine itself performs no
  terminal I/O.

## 2. Installation

A Rust toolchain is required. The canonical install builds the release
binary into the Cargo binary directory:

```bash
scripts/install.sh
```

This places the `diffuse` executable on the path (under `~/.cargo/bin`
in the standard configuration). Alternatively, install directly with
Cargo, or run from a source checkout without installing:

```bash
cargo install --path crates/diffuse
cargo run -p diffuse -- [options]
```

Use a single gate for development and verification. It checks formatting,
lints, and the full test suite:

```bash
scripts/check.sh
```

## 3. Command-Line Usage

### 3.1. Interactive review

Run `diffuse` inside a repository with no non-interactive output flags to
open the full-screen interactive reviewer over the working-tree diff:

```bash
diffuse
```

The equivalent explicit form is `diffuse review`. The interactive
reviewer launches whenever standard output is a terminal and interactive
terminal input is available (on Unix, piped diffs such as
`git diff | diffuse` open the reviewer via `/dev/tty` unless standard
output is redirected or a non-interactive flag is supplied). Otherwise,
*diffuse* falls back to non-interactive output.

In git working-tree reviews, a background filesystem watcher refreshes
the diff and notes automatically unless `--no-watch` is passed. On wide
terminals (where both panes individually reach at least 80 columns), the
reviewer enables side-by-side layout automatically; override this with
`--side-by-side` / `--split` or `--unified`.

### 3.2. Selecting what to review

Use git revisions, ranges, pathspecs, piped diffs, patch files, or direct
file/directory paths to select the change under review:

```bash
diffuse -s                  # staged changes (also --staged, --cached)
diffuse main..feature       # changes on a branch range
diffuse HEAD~3..HEAD        # a range of recent commits
diffuse -C /path/to/repo    # operate in another directory (repeatable)
diffuse main..feature -- src/lib.rs tests/   # restrict to pathspecs
diffuse old.rs new.rs       # compare two files directly
diffuse dir_a/ dir_b/       # compare two directories directly
diffuse --diff patch.diff --old-dir before/ --new-dir after/
git diff | diffuse          # read a diff from standard input
```

### 3.3. Non-interactive output

The following output modes cover scripting and integration use:

```bash
diffuse --pager             # print the rendered ANSI diff and exit
diffuse --raw               # flat red/green diff without sub-line detail
diffuse --left              # render left (pre-image) projection in pager mode
diffuse --right             # render right (post-image) projection in pager mode
diffuse --json              # token-stream JSON document on stdout
diffuse --jsonl             # token-stream JSON Lines on stdout
diffuse --markdown          # GitHub-Flavored Markdown rendering
diffuse --structure         # plain-text structural classifications and runs
git diff | diffuse parse --json       # parse an explicit diff payload (default)
git diff | diffuse parse --jsonl      # streaming JSON Lines output
git diff | diffuse parse --markdown   # Markdown rendering of a payload
git diff | diffuse parse --structure  # plain-text structural output
git diff | diffuse parse --raw        # raw colorized diff without alignment
```

The `parse` subcommand reads a diff from standard input, or from
`--diff <file>`, and emits the requested representation (`--json` by
default). The `--json` and `--jsonl` forms expose the engine's token
stream directly and constitute the machine interface for external
tooling.

### 3.4. Review notes CLI

Review notes follow a 3-state task lifecycle:

- `💬` **Open** — pending review feedback.
- `🔄` **InProgress** — feedback currently being addressed (counted as active).
- `✅` **Resolved** — completed feedback (hidden by default unless `--resolved` or `--all` is passed).

Manage notes from the command line using `diffuse notes`:

```bash
diffuse notes                              # list active (open & in-progress) notes
diffuse notes list [revs] [-- pathspecs]   # list with revision or path filtering
diffuse notes list --all                   # include resolved notes (also -a)
diffuse notes list --resolved              # show resolved notes only
diffuse notes list --in-progress           # show in-progress notes only
diffuse notes list --show-source --json    # include captured source rows as JSON
diffuse notes list -m                      # render notes as GitHub-Flavored Markdown

diffuse notes add src/lib.rs:42 "Fix typo"              # aliases: create, new
diffuse notes add src/lib.rs:10-25 "Refactor helper"    # new-side line range
diffuse notes add src/lib.rs --old 15 "Deleted line"    # pre-image coordinate
diffuse notes add src/lib.rs --new 12 -m "Note text"    # alias: --line
diffuse notes add src/lib.rs:42 --status in-progress --json
echo "Detailed note" | diffuse notes add src/lib.rs:42  # reads message from stdin

diffuse notes show <id> [--show-source] [--json | -m]
diffuse notes reply <id> "Done" --resolve               # or -m / stdin, --status <S>
diffuse notes progress <id>                             # mark in-progress
diffuse notes resolve <id>                              # mark resolved
diffuse notes open <id>                                 # reopen (alias: reopen)
diffuse notes status <id> <open|in-progress|resolved>
```

The `list` and `add` subcommands also accept `-r` / `--rev <REV>`
(alias `--revision`) to scope notes to a specific commit or revision
range.

### 3.5. Session logs

When logging is enabled via `DIFFUSE_LOG` or `RUST_LOG`, *diffuse* writes
per-instance session logs under the platform logs directory and rolls
completed chunks to `.part<N>.log.gz`. Prune inactive log files with
`diffuse logs prune` (alias `diffuse log`):

```bash
diffuse logs prune              # prompt before deleting logs older than 7 days
diffuse logs prune --days 3     # match logs older than 3 days (0 = all ages)
diffuse logs prune --dry-run    # list matching files without deleting
diffuse logs prune --yes        # skip confirmation prompt (also -y)
```

Actively locked log files from running sessions are skipped
automatically.

### 3.6. Shell completions

*diffuse* provides dynamic shell completions via `COMPLETE=<shell>` for
flags, git revisions and ranges, and revision-scoped post-`--` file
pathspecs (prioritizing changed files over unchanged files):

```bash
source <(COMPLETE=bash diffuse)
source <(COMPLETE=zsh diffuse)
COMPLETE=fish diffuse | source
```

### 3.7. Options reference

| Flag | Description |
|---|---|
| `-C <DIR>` | Change working directory before executing (repeatable, as with `git -C`) |
| `--diff <FILE>` | Read the unified diff from a file instead of standard input |
| `--old-dir <DIR>` | Root directory of old pre-image files for context hydration |
| `--new-dir <DIR>` | Root directory of new post-image files for context hydration |
| `--notes-file <PATH>` | Path to the JSON review-notes database |
| `--repo-key <KEY>` | Repository key for notes storage and lookup (pass `""` to omit the outer key on new files) |
| `--rev-key <KEY>` | Revision key for notes storage and lookup (defaults to commit hash or range) |
| `--resolved` | Include resolved notes (`✅`) in output |
| `-a, --all` | Include all notes regardless of status (alias: `--all-notes`) |
| `--show-source` | Show original source rows captured when each note was created |
| `-U, --context <LINES>` | Unified-diff context lines around changes (default: `4`) |
| `--expand-lines <LINES>` | Hidden context lines revealed per gap expansion (default: `8`) |
| `-j, --jobs <COUNT>` | Worker thread count (aliases: `--threads`, `--workers`; default: `max(1, #CPUs / 2)`) |
| `-s, --staged` | Compare staged index changes against `HEAD` or a given revision (alias: `--cached`) |
| `--no-watch` | Disable automatic filesystem watching for live working-tree changes |
| `-p, --pager`, `--no-tui` | Print the rendered ANSI diff and exit |
| `--raw` | Flat red/green diff without sub-line alignment or relocation detection |
| `--side-by-side` | Display diff in side-by-side split layout (alias: `--split`) |
| `--unified` | Display diff in unified inline layout |
| `--expand-mods` | Expand modification rows into separate deletion and addition lines (pager and TUI only) |
| `--no-expand-mods` | Keep modification rows collapsed onto single visual lines (pager and TUI only) |
| `--left` | Render left (pre-image) projection in pager mode |
| `--right` | Render right (post-image) projection in pager mode |
| `--json` | Emit the token stream as a single JSON document |
| `--jsonl` | Emit streaming token-stream JSON Lines (one file per line) |
| `-m, --markdown` | Render GitHub-Flavored Markdown |
| `--structure` | Emit plain-text structural diff output (row classifications and runs) |
| `--color <WHEN>` | ANSI colorization: `always`, `never`, or `auto` (default) |
| `--no-color` | Disable ANSI colorization (equivalent to `--color=never`) |
| `--theme <THEME>` | Color theme: `auto` (default), `default`/`dark`, `light`, a TOML path, or an installed theme name |
| `--line-number-width <WIDTH>` | Gutter line number column width (`0..=16`; `0` hides numbers; defaults to `5` in pager mode, adaptive in TUI) |
| `-h, --help` | Print help |
| `-V, --version` | Print version information |

### 3.8. Environment variables & custom themes

Custom themes are resolved in order: (1) an existing TOML file path,
(2) a built-in name (`auto`, `dark`/`default`, `light`), or (3) a theme
installed at `$XDG_CONFIG_HOME/diffuse/themes/<THEME>.toml`
(`~/.config/diffuse/themes/<THEME>.toml` when `XDG_CONFIG_HOME` is
unset).

Under `--theme=auto`, *diffuse* evaluates `DIFFUSE_THEME`,
`TERM_BACKGROUND`, and `COLORFGBG` first, and then issues an OSC 11
background luminance query when `stdout` is attached to a terminal
(both interactive TUI and pager modes, including diffs piped into
`stdin` via `/dev/tty`). When `stdout` is piped or redirected (for
example, `diffuse -p | head -10`, `diffuse -p | less -R`, or
`diffuse -p > out.txt`), OSC 11 probing is disabled so terminal state
changes cannot race with downstream programs or leak into the shell.
To force a light palette on piped or redirected output, pass
`--theme light` or export `DIFFUSE_THEME=light`, `TERM_BACKGROUND=light`,
or `COLORFGBG`; otherwise `auto` falls back to the dark palette.

| Variable | Purpose |
|---|---|
| `DIFFUSE_THEME` | Default color theme (overridden by `--theme`) |
| `TERM_BACKGROUND`, `COLORFGBG` | Fallback light/dark terminal background hints when `--theme=auto` |
| `NO_COLOR` | Disable ANSI colorization (equivalent to `--no-color`) |
| `COLORTERM` | 24-bit truecolor capability hint |
| `REVIEW_EDITOR`, `VISUAL`, `EDITOR` | External editor launched by `o` / `O` (checked in this order) |
| `DIFFUSE_LOG`, `RUST_LOG` | Tracing log filter directive (disabled by default) |
| `DIFFUSE_LOG_FILE`, `RUST_LOG_FILE` | Log destination: file path, `tcp:<addr>`, `unix:<path>`, or rolling `.log`/`.log.gz` files in the platform logs directory when unset |
| `DIFFUSE_SGR_PIXELS` | Set to `0` to disable SGR-Pixels (`?1016`) sub-row mouse tracking |
| `DIFFUSE_SCROLL_REGION` | Set to `0` to disable `DECSTBM` scroll-region optimization |
| `COMPLETE` | Shell name (`bash`, `zsh`, `fish`, etc.) for dynamic shell completions |

## 4. The Interactive Reviewer

### 4.1. Screen layout

The interactive reviewer comprises the following regions:

- **Top header bar.** Displays the repository name, `⎇` branch or commit
  range (with a `(staged)` badge when reviewing the index), the reviewed
  file count (`11 files`, or `? files` while streaming), and aggregate
  counts (`−` deletions, `+` additions, `~` modifications, `≈`
  relocations, `💬` open notes, `🔄` in-progress notes, and `✅`
  resolved notes; zero-valued categories are omitted). On narrow
  terminals, the file count badge drops first so change counts remain
  visible.
- **Secondary status bar.** Displays the shared directory prefix (when
  applicable), active search prompt or match overlay, `hunk edit` badge,
  active view-mode badge (`unified diff`, `expanded unified diff`,
  `side by side diff`, `raw diff`, `left projection`, or
  `right projection`), horizontal scroll offset (`col N+`), line-jump
  digit buffer (`go N`), active subline selection indicator, ephemeral
  action feedback, and streaming/gap-expansion notices.
- **Sticky file headers & file banners.** Each file header shows its
  status icon (`M`, `A`, `D`, `R`, `?`, or `m`), path, and per-file
  counts, and remains pinned at the top of the viewport while scrolling
  through the file.
- **File browser pane (optional, `f` / `F4`).** Collapsible left-hand
  directory tree showing file status icons, compact change counts, and
  note badges.
- **Bottom shortcut ribbon.** Context-sensitive key hints for normal,
  hunk-edit, search-prompt, and search-overlay modes.

```text
diffuse ⎇main 11 files −8588 +9374 ~343 ≈2 💬2
crates/diffuse-tui/src/ · unified diff
```

### 4.2. Keybindings

Cursor motion wraps around the edges of the content in both directions.
File (`n`/`p`) and hunk (`j`/`k`) jumps wrap as well.

| Key | Action |
|---|---|
| `↓` / `↑` | Move cursor down / up |
| `j` / `k`, `}` / `{` | Jump to next / previous hunk |
| `n` / `p`, `]` / `[`, `Tab` / `Shift-Tab` | Jump to next / previous file (`n`/`p`/`N` step matches when search overlay is active) |
| `g` / `G`, `Home` / `End` | Jump to top / bottom of diff |
| `<digits>` then `g` / `G` / `Home` / `End` | Jump to the given line number (`Backspace` deletes digits) |
| `Space`, `Ctrl-f`, `Ctrl-d`, `PgDn` | Page down |
| `Ctrl-b`, `Ctrl-u`, `PgUp` | Page up |
| `←` / `→` | Scroll horizontally; `^` / `0` resets to column 0, `$` pans right |
| `M`, `%` | Jump to opposing moved line |
| `Enter` | Collapse / expand current file, expand hidden context on a divider, or toggle mod-line expansion on a modified row |
| `@`, `F` | Fuzzy file finder (`PgUp`/`PgDn`/`Ctrl-u`/`Ctrl-d`/`Home`/`End` navigate list) |
| `/` / `?` | Search forward / backward (live highlights at ≥ 3 chars; `Enter` confirms into `n`/`p`/`N` overlay) |
| `:`, `Ctrl-p` | Command palette |
| `f`, `F4` | Toggle left-hand file browser pane |
| `\`, `\|`, `b`, `B`, `F3` | Toggle side-by-side versus unified layout |
| `e` | Toggle expanding all modification rows (in unified view) |
| `w` | Toggle sub-word diff styling |
| `y` | Toggle syntax highlighting, or copy active selection to clipboard |
| `R` | Toggle raw unified view versus aligned view |
| `#` | Toggle old-line number gutter |
| `Ctrl-l` / `Ctrl-r` | Toggle left (old) / right (new) projection |
| `a`, `A`, `+`, `E` | Expand all hidden context |
| `c` | Collapse current hunk to default context |
| `C`, `Z` | Collapse all hunks to default context |
| `r` | Force reload diff |
| `t` | Toggle staged versus unstaged changes |
| `T`, `Ctrl-t`, `F2` | Toggle light versus dark theme |
| `v`, `V` | Toggle line range selection |
| `Shift-↑` / `Shift-↓` | Start / extend line selection |
| `Tab` (with subline selection) | Flip subline selection side (old ↔ new) |
| `o`, `O` | Open the current file in `$REVIEW_EDITOR` / `$VISUAL` / `$EDITOR` |
| `H` | Toggle Hunk Edit mode |
| `s` / `u` (in Hunk Edit mode) | Stage / unstage current hunk |
| `U` (in Hunk Edit mode) | Unstage current file |
| `x` (in Hunk Edit mode, off a note) | Discard current hunk (creates a safety stash checkpoint) |
| `X` (in Hunk Edit mode) | Discard current file (creates a safety stash checkpoint) |
| `Ctrl-z` | Undo last hunk/file git edit |
| `m` | Draft a review note on the cursor or selection |
| `d`, `D` | Delete the note at the cursor or selection |
| `x` (on a note) | Cycle note status (`💬 Open` → `🔄 InProgress` → `✅ Resolved`) |
| `z` | Toggle visibility of resolved notes |
| `S` | Toggle original source rows captured with notes |
| `h`, `F1` | Toggle scrollable keybinding reference |
| `q`, `Ctrl-c` | Quit |
| `Esc` | Dismiss dialogs, search, Hunk Edit mode, or active selections |

### 4.3. Mouse interaction

- **Scrolling.** Scroll wheel works independently over the diff
  viewport, the file browser pane, and the scrollbar track. Click and
  drag the scrollbar thumb for continuous scrolling (with sub-row
  precision on terminals that advertise SGR-Pixels `?1016`).
- **Subline selection.** Click and drag across code to select text,
  `Ctrl+drag` to target the old side, right-click or right-drag to
  extend the selection, `Tab` to flip old ↔ new while selecting, and
  `y` to copy to the clipboard.
- **Navigation & folding.** Single-click a file-header caret or
  double-click a file header to collapse or expand a file; click hunk
  divider arrows (`▲` / `▼` / `◆`) to expand hidden context; click an
  entry in the file browser pane to jump to (and expand) that file.
- **Modals.** Hover, scroll, and click entries inside the file finder
  and command palette. Clicking outside any open modal (help, file
  finder, command palette, note editor, or search prompt) dismisses it.

### 4.4. Review notes

Notes drafted with `m` are persisted to a JSON notes database and
reattached to their file locations on subsequent invocations. Inside a git
repository, notes default to `<git-dir>/diffuse/notes.json` (stored per
worktree and keyed directly by revision without an outer repository key).
Outside a git repository, the database falls back to
`$XDG_STATE_HOME/diffuse/notes.json` (or
`~/.local/state/diffuse/notes.json`) in repository-keyed format. Override
the path with `--notes-file`; existing non-empty files preserve their
detected layout, and new files omit the outer repository key unless
`--repo-key <KEY>` is specified (pass `--repo-key ""` to force the
unwrapped layout explicitly).

Note counts (`💬` open, `🔄` in-progress, `✅` resolved) appear
alongside change counts in the top header bar, file headers/sticky
banners, and the file browser pane. External edits to the notes database
reload automatically when filesystem watching is enabled.

## 5. Embedding *diffuse* in a Rust application

The `diffuse` crate is both the command-line binary and a library
facade. It re-exports the workspace crates (`diffuse::algo`,
`diffuse::core`, `diffuse::render`, `diffuse::syntax`, and
`diffuse::tui`), lifts core modules (`git`, `logging`, `notes`,
`streaming`, `wire`, `ansi`, `theme`) to the crate root, and collects
frequently used items in `diffuse::prelude`. Add the dependency in
`Cargo.toml`:

```toml
[dependencies]
diffuse = "0.12"
```

Running the analysis pipeline over a unified diff yields a
`PipelineOutput`. This is the same structured token-stream payload that
the JSON wire format serializes:

```rust
use diffuse::prelude::*;

fn main() {
    let diff = r#"diff --git a/src/main.rs b/src/main.rs
--- a/src/main.rs
+++ b/src/main.rs
@@ -1,3 +1,3 @@
 fn main() {
-    println!("Hello, World!");
+    println!("Hello, diffuse!");
 }
"#;

    // Parse, detect moves, pair modifications, align tokens.
    let output: PipelineOutput = run_pipeline(diff, None);

    for file in &output.files {
        println!("File: {} ({})", file.path.display(), file.status);
        for hunk in &file.hunks {
            for row in &hunk.rows {
                println!("  [{:?}] ({:?} -> {:?})", row.kind, row.old_line, row.new_line);
                for run in &row.runs {
                    println!("    run: {:?} '{}' ({:?})", run.kind, run.text, run.color);
                }
            }
        }
    }
}
```

- Each `row` carries a `RowKind` (addition, deletion, context,
  modification, or relocation endpoint) along with optional `old_line` /
  `new_line` coordinates and `runs`.
- Each `run` carries a common, struck, filled, or moved classification
  with its syntactic `TokenColor`.
- Supply pre- and post-image file contents as
  `Option<HashMap<PathBuf, String>>` arguments to enable full-fidelity
  analysis. Pass `None` to restrict the engine to the diff text alone.
- `PipelineInput` and `run_pipeline_full` expose pipeline options:
  visual context, expansion width, worker caps, and attached notes.
- `diffuse::render` provides ANSI, Markdown, and structural rendering
  (`render_pipeline_output`, `render_file_diff`,
  `render_markdown_output`, `render_structure_output`).
- `diffuse::tui` exposes the interactive reviewer (`run_tui`,
  `run_interactive_tui`) for embedding the full interface in another
  terminal application.

---

## 6. Key Entry Points

The table below lists the workspace crates and primary entry points for
library integrators and contributors:

| Subsystem | Crate | Key Entry Points & Primitives | Primary Role |
|---|---|---|---|
| **High-level Facade** | `diffuse` | `diffuse::prelude::*`, `run_pipeline`, `run_pipeline_full`, `PipelineInput` | Unified re-exports of common pipeline and rendering primitives |
| **Diff Algorithms** | `diffuse-algo` | `MyersOnD`, `align_affine`, `HuntSzymanskiLcs`, `BipartiteMatcher`, `DyckBalanced`, `LcsEngine`, `DiffEngine` | Zero-I/O generic sequence alignment, Dyck balancing, and bipartite matching |
| **Syntax Highlighting** | `diffuse-syntax` | `LangProfile`, `lang_profile_for_path`, `fence_regions`, `classify_tokens` | Multi-language syntax classification and Markdown code-fence detection |
| **Diff Parsing** | `diffuse-parse` | `parse_diff`, `parse_diff_from_reader`, `DiffFile`, `Hunk`, `Row` | Unified diff parser, pathspec matching, and core AST types |
| **Git Integration** | `diffuse-git` | `Repository`, `diff_repository`, `stream_repository_diffs`, `stage_hunk`, `unstage_hunk`, `discard_hunk` | Pure `gix`-based repository inspection, diffing, and index mutation |
| **Analysis Pipeline & Wire** | `diffuse-core` | `run_pipeline`, `run_pipeline_full`, `stream_diff_pipeline`, `StreamingConsumer`, `OutputFile`, `OutputHunk`, `OutputRow`, `OutputRun`, `NotesDB`, `ReviewNote` | Full analysis pipeline, streaming worker pool, review notes, and JSON/JSONL wire schema |
| **Terminal Rendering** | `diffuse-render` | `render_pipeline_output`, `render_file_diff`, `render_markdown_output`, `render_structure_output`, `DiffuseTheme`, `load_theme` | ANSI styling, Markdown/structure emitters, theme loading, and display-width slicing |
| **Interactive TUI** | `diffuse-tui` | `run_tui`, `run_interactive_tui`, `AppState`, `header_bar_line` | Interactive event loop, modal dialogs, mouse interaction, and viewport state machine |

Architecture and format references:

- [Algorithms](docs/Algorithms.md)
- [Data Structures](docs/Data%20Structures.md)
- [Wire Format](docs/Wire%20Format.md)

---

## 7. Contributing

Review the contributor guidelines and project standards before submitting
pull requests:

- [Code Style & Conventions](CODE_STYLE.md) — Formatting rules, import grouping, and top-down component layout.
- [Architecture & Implementation Guidelines](GUIDELINES.md) — Subsystem boundaries, fail-fast invariants, and algorithmic decoupling rules.
- [Agent & Contributor Guidelines](AGENTS.md) — Standard development workflows, test-first discipline, and engineering plan conventions.
- [Golden Acceptance Test Guidelines](tests/AGENTS.md) — Review discipline, golden corpus validation gates, and fixture regeneration mechanics.

All pull requests must follow the test-first discipline with exhaustive
branch coverage and pass `scripts/check.sh` cleanly with zero warnings.

---

## 8. License

This project is licensed under the MIT License. See [LICENSE](LICENSE) for the full license text.
