# diffuse — TODO and future roadmap

Outstanding work items, grouped by subsystem.

## 1. Rust binary and standalone TUI

- [ ] **Configurable keyboard shortcuts & international layout mapping**: Configurable keybindings and theme overrides loaded from `~/.config/diffuse/config.toml` (and project-level `.diffuse.toml`), addressing terminal keyboard protocol limitations on non-US keyboard layouts.
  - *Problem*: Traditional terminal protocols transmit byte sequences rather than physical OS key events. Punctuation characters common in US-centric keybindings (such as `\`, `|`, `~`, `^`, `[`, `]`, `@`) require Level 3 Shift (`AltGr`) on international layouts (e.g., Swedish, German, French AZERTY, Spanish). In legacy terminal emulators and terminal multiplexers without Kitty Keyboard Protocol support, `AltGr` is frequently intercepted as `Meta`/`Alt` (`ESC` byte prefix), sending sequences such as `\x1b+` or `\x1b<` instead of resolving the target character. Consequently, hardcoded punctuation shortcuts fail silently or require complex multi-key chords across different operating systems and terminal emulators.
  - *Solution*: Implement a declarative `[keybindings]` configuration section in `config.toml` mapping key combinations (e.g. `"b"`, `"F3"`, `"ctrl+w"`, `"\\"`) to internal `TuiCommand` actions. Provide layout-invariant unshifted defaults (such as single-letter mnemonics and standard function keys) alongside international layout presets (`default`, `nordic`, `azerty`), runtime keybinding validation with conflict detection, and an interactive keybinding inspector in the help modal displaying the active terminal's received event codes.

## 2. UI, navigation and display features

- [ ] **Subline selection with automatic clipboard copy**: Support character-level / subline selection start and end coordinates, automatically copying the selected text to the system clipboard on selection confirmation or mouse release.

## 3. Notes and review state

- [ ] **Project-local notes storage (git metadata)**: Store review notes directly in project git metadata and refs by default, rather than in global database storage.

## 4. Golden acceptance and engine roadmap

- [ ] **Widen golden corpus**: Expand captured fixtures to 50–100+ realistic code diffs across diverse programming languages.
- [ ] **Multi-language diversity**: Rust, C/C++, Go, Zig, TypeScript, JavaScript, Python, JSON, YAML, Markdown, SQL, Shell.

## 5. Execution context and CLI

- [ ] **Use ariadne for CLI error reporting**: Replace ad-hoc error formatting with the `ariadne` crate for rich, colorful, structured CLI error reporting with source-code snippets and labels.

## 6. Code cleanup

- [ ] **Remove `termina 0.3.3` workaround once upstream fixes land**:
  - *SGR mouse underflow*: `termina 0.3.3` (`src/parse.rs:838-839`) performs unchecked `cx - 1` / `cy - 1` in `parse_csi_sgr_mouse`, panicking in dev builds (`attempt to subtract with overflow`) and wrapping to `u16::MAX` (`65535`) in release builds when a terminal or multiplexer (such as Ghostty + Zellij) emits 0-based coordinates during out-of-pane drags. Once upstream switches to `.saturating_sub(1)`, verify that out-of-pane drags emit `0` cleanly and remove `[profile.dev.package.termina]` `overflow-checks = false` from `Cargo.toml` along with the `(mouse.column as i16).max(0)` / `(mouse.row as i16).max(0)` clamps in `crates/diffuse-tui/src/event.rs` and `crates/diffuse-tui/src/terminal/termina_input.rs`.
