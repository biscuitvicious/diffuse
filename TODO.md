# diffuse — TODO and future roadmap

Outstanding work items, grouped by subsystem.

## 1. Rust binary and standalone TUI

- [ ] **Configurable keyboard shortcuts & international layout mapping**: Configurable keybindings and theme overrides loaded from `~/.config/diffuse/config.toml` (and project-level `.diffuse.toml`), addressing terminal keyboard protocol limitations on non-US keyboard layouts.
  - *Problem*: Traditional terminal protocols transmit byte sequences rather than physical OS key events. Punctuation characters common in US-centric keybindings (such as `\`, `|`, `~`, `^`, `[`, `]`, `@`) require Level 3 Shift (`AltGr`) on international layouts (e.g., Swedish, German, French AZERTY, Spanish). In legacy terminal emulators and terminal multiplexers without Kitty Keyboard Protocol support, `AltGr` is frequently intercepted as `Meta`/`Alt` (`ESC` byte prefix), sending sequences such as `\x1b+` or `\x1b<` instead of resolving the target character. Consequently, hardcoded punctuation shortcuts fail silently or require complex multi-key chords across different operating systems and terminal emulators.
  - *Solution*: Implement a declarative `[keybindings]` configuration section in `config.toml` mapping key combinations (e.g. `"b"`, `"F3"`, `"ctrl+w"`, `"\\"`) to internal `TuiCommand` actions. Provide layout-invariant unshifted defaults (such as single-letter mnemonics and standard function keys) alongside international layout presets (`default`, `nordic`, `azerty`), runtime keybinding validation with conflict detection, and an interactive keybinding inspector in the help modal displaying the active terminal's received event codes.

## 2. Streaming pipeline and incremental loading

- [ ] **On-demand chunked hunk pagination (>1000 lines OOM failsafe)**: Collapse any hunk longer than 1,000 lines from line 1,000 onward into a hidden lines bar (similar to, but visually distinct from, the hidden context lines bar). Clicking the bar loads another 1,000 lines on demand. This also applies to single-hunk files (untracked, renamed, mode changes, deleted, and so on). Load only the first 1,000 lines into memory and fetch additional lines on demand. This is the primary failsafe against out-of-memory failures on massive diffs, scaling to 1M+ line files with multiple inline-span changes per line.

## 3. UI, navigation and display features

- [ ] **Selection round: Shift-Up/Down selection**: Add Shift-Up/Down to start a selection, ending when shift is released. Pressing `v` while selecting clears the selection.
- [ ] **Subline selection with automatic clipboard copy**: Support character-level / subline selection start and end coordinates, automatically copying the selected text to the system clipboard on selection confirmation or mouse release.
- [ ] **Command palette**: Add a searchable menu of all available commands and their key shortcuts, divided into 1) contextual commands applicable to the current row (file header, hunk divider, or diff line/selection), and 2) global commands.
- [ ] **Switch to Markdown mode in TUI**: Add a TUI key shortcut for switching to Markdown mode.
- [ ] **Context gutter display for whitespace-only mod rows**: For lines with whitespace-only changes, display an empty context gutter prefix (` `) instead of a mod (`~`) row icon. Keep the subline highlighting that isolates the changed whitespace, and keep treating the row as a mod row under the hood. Only the icon changes, to reduce the cognitive load of scanning for what changed.
- [ ] **Compact path diffs for file renames in the TUI**: Inspired by git rename formatting, file renames in the TUI should only display the "actual" parts of the file path that are changed (e.g. `plan/{=> done}/x.md`). Run the global LCS algorithm over the path components to find what has been added, removed, and/or changed in the path, per component.
- [ ] **Undo mechanism for destructive changes (`x`, notes deletion)**: Add an undo mechanism to reverse destructive operations: recover discarded hunks and files (restoring changes from the safety stash commit created on `x`/`X`), and restore deleted review notes.

## 4. Notes and review state

- [ ] **Project-local notes storage (git metadata)**: Store review notes directly in project git metadata and refs by default, rather than in global database storage.

## 5. Golden acceptance and engine roadmap

- [ ] **Widen golden corpus**: Expand captured fixtures to 50–100+ realistic code diffs across diverse programming languages.
- [ ] **Multi-language diversity**: Rust, C/C++, Go, Zig, TypeScript, JavaScript, Python, JSON, YAML, Markdown, SQL, Shell.
- [ ] **TOML syntax highlighting for `Cargo.lock` & configuration files**: Support TOML syntax highlighting for `Cargo.lock` and other well-established TOML configuration filenames and locations.

## 6. Execution context and CLI

- [ ] **Use ariadne for CLI error reporting**: Replace ad-hoc error formatting with the `ariadne` crate for rich, colorful, structured CLI error reporting with source-code snippets and labels.

## 7. Codebase architecture and modularization

- [ ] **Analyze and refactor method names across entire codebase**: Analyze method and function names across the entire codebase and ensure they fulfill the method naming guidelines: describe the fulfilled behavior or return value clearly, succinctly, and unambiguously; represent the most abstract concept; avoid naming implementation details; adhere to idiomatic Rust naming conventions.
- [ ] **Audit and refactor type names for conceptual abstraction**: Audit and refactor type names (structs, enums, traits) across the codebase to adhere to the type naming guidelines: name types according to their core domain concept and semantic role, not the underlying algorithm or implementation mechanics (for example, refactor `DpOp` to `DiffOp` / `MatchOp`).

## 8. Code cleanup

- [ ] **Remove `crossterm 0.29.0` / `termina 0.3.3` workarounds once upstream fixes land**:
  - *SGR mouse underflow*: Both `crossterm 0.29.0` (`event/sys/unix/parse.rs`) and `termina 0.3.3` (`src/parse.rs:838-839`) perform unchecked `cx - 1` / `cy - 1` in `parse_csi_sgr_mouse`, panicking in dev builds (`attempt to subtract with overflow`) and wrapping to `u16::MAX` (`65535`) in release builds when a terminal or multiplexer (such as Ghostty + Zellij) emits 0-based coordinates during out-of-pane drags. Once upstream switches to `.saturating_sub(1)`, verify that out-of-pane drags emit `0` cleanly and remove `[profile.dev.package.crossterm]` / `[profile.dev.package.termina]` `overflow-checks = false` from `Cargo.toml` along with the `(mouse.column as i16).max(0)` / `(mouse.row as i16).max(0)` clamps in `crates/diffuse-tui/src/event.rs` and `crates/diffuse-tui/src/terminal/termina_input.rs`.
  - *`use-dev-tty` `poll(Duration::ZERO)` drain bug*: `crossterm 0.29.0`'s `event/source/unix/tty.rs:126` checks `while timeout.leftover().map_or(true, |t| !t.is_zero())`, which skips `self.parser.next()` and `libc::poll` whenever `timeout == Duration::ZERO` and always returns `Ok(false)` even when parsed events are already buffered in RAM. Verify whether `Duration::ZERO` drains buffered events cleanly in `crossterm 0.30` and revisit `TerminalGuard::drain_poll_timeout` in `crates/diffuse-tui/src/terminal/mod.rs`.

## 9. Row grouping, peer scope and reflow invariants

The legacy anchor/auxiliary grouping model (`RowGroup::Anchor`, `RowGroup::Aux`, `Row::AuxAdd` / `Row::AuxDel`) was removed in favor of the peer reflow engine: grouped rows are `Row::Del` / `Row::Add` members of an (N -> M) `PeerGroup` group sharing a `GroupId`. Group formation is governed by the peer atomicity, slot-monotonicity, and character-conservation invariants enforced in `wire/hunk.rs`, on top of the Dyck container-balancing baseline (`has_trailing_delimiter_expansion` in `diffuse-algo::dyck`). The anchor/aux scope-ambiguity analysis below is retained as historical context for those invariants.

### Motivating Example: Spurious Group Absorption under Ambient Delimiters

In `crates/diffuse-tui/src/app/dispatch.rs` (harvested in golden corpus `scrollbar-grab-drag`):

```rust
-            TuiCommand::MouseScrollUp(n) => {
-                self.scroll_to_visual(self.scroll.saturating_sub(n));
+            TuiCommand::MouseScrollUp { n, row, col } => {
+                self.on_mouse_scroll(true, n, row, col);
             }
```

- **Problem**: Line 45 replaces a tuple variant pattern with a struct variant pattern, both terminating with `{`. Historically, the engine checked whether `add.text()` ended with an opening delimiter (`ends_with('{')`), assuming that any line ending with an opening delimiter opened a new multi-line scope. Consequently, line 45 seeded a group, and the subsequent wholesale replacement lines (`self.scroll_to_visual(...)` / `self.on_mouse_scroll(...)`) were greedily claimed as group members, suppressing independent move relocation and pairwise alignment.
- **Implemented Baseline**: The engine now tracks terminal Dyck language pushdown container stacks (`has_trailing_delimiter_expansion` in `diffuse-algo::dyck`), requiring $N_{\text{add}}(id) > N_{\text{del}}(id)$ before an unclosed delimiter expansion group can form.

### Complementary Structural Solutions (Roadmap)

- [ ] **Trailing Context Invariance (LCS Tape Ground Truth)**: Guard peer group formation on the edit state of the trailing delimiter in the Gotoh subline alignment tape.
  - *Problem*: Even when a line ends with an opening delimiter, that delimiter may be entirely unmodified ambient context. In the example above, the Gotoh alignment between Old 45 and New 45 is:
    $$\text{`TuiCommand::MouseScrollUp` } \underline{\text{`-(n)` / `+{ n, row, col }`}} \text{ `_ =>` } \text{ `_ {`}$$
    The trailing tokens `=> {` were aligned as `RunKind::Ctx` (unmodified pre-image context).
  - *Solution*: An edit can only expand into subsequent lines if the expansion boundary itself was mutated or introduced by the change. If a modification row terminates in an unbroken run of common context (`RunKind::Ctx`), the mutation was purely internal. Disqualify lines terminating with `RunKind::Ctx` from seeding multi-line peer groups.

- [ ] **Information Conservation (The Non-Zero Reflow Invariant)**: Enforce token conservation between peer group members.
  - *Problem*: The mathematical purpose of a peer group is token conservation: explaining where struck characters relocated (`MovedSrc` $\to$ `MovedTgt`). In the motivating change, all struck characters (`-(n)`) were consumed in-place on the seeding row itself (`+{ n, row, col }`). Slicing candidate lines against the seed yielded 0 moved tokens and explained 0% of the struck content; they shared zero mutual information with the seed.
  - *Solution*: Require candidate peer lines to demonstrate non-zero token conservation (or unmatched prefix/suffix evidence) against the group's struck content before admission into the `PeerGroup` group. If slicing candidate lines produces 0 moved tokens and 0 common content with the group's delta, reject peer grouping and preserve the lines as standalone `Row::Del` / `Row::Add` / `Row::Mov` rows.
