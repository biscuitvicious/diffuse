# diffuse — TODO and future roadmap

Outstanding work items.

- [ ] **Project-local notes storage (git metadata)**: Store review notes directly in project git metadata and refs by default, rather than in global database storage.
- [ ] **Widen golden corpus**: Expand captured fixtures to 50–100+ realistic code diffs across diverse programming languages.
  - *Multi-language diversity*: Rust, C/C++, Go, Zig, TypeScript, JavaScript, Python, JSON, YAML, Markdown, SQL, Shell.
- [ ] **Remove `termina 0.3.3` workaround once upstream fixes land**:
  - *SGR mouse underflow*: `termina 0.3.3` (`src/parse.rs:838-839`) performs unchecked `cx - 1` / `cy - 1` in `parse_csi_sgr_mouse`, panicking in dev builds (`attempt to subtract with overflow`) and wrapping to `u16::MAX` (`65535`) in release builds when a terminal or multiplexer (such as Ghostty + Zellij) emits 0-based coordinates during out-of-pane drags. Once upstream switches to `.saturating_sub(1)`, verify that out-of-pane drags emit `0` cleanly and remove `[profile.dev.package.termina]` `overflow-checks = false` from `Cargo.toml` along with the `(mouse.column as i16).max(0)` / `(mouse.row as i16).max(0)` clamps in `crates/diffuse-tui/src/event.rs` and `crates/diffuse-tui/src/terminal/termina_input.rs`.
