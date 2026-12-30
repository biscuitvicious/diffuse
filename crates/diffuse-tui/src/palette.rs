//! Declarative command catalog and command palette modal state.
//!
//! [`COMMAND_CATALOG`] is the single source of truth for both the command
//! palette (`:` / `Ctrl+p`) and the key bindings help modal (`h` / `F1`).

use crate::{
    app::{AppState, SearchDirection, VisualTarget},
    command::TuiCommand,
    core::parse::RowKind,
    editor::Editor,
    finder::score_text_match,
    types::FlatRowKind,
};

/// Section grouping for command palette entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandScope {
    /// Commands specific to the focused row, note, or selection.
    Row,
    /// Commands acting on the hunk owning the cursor row.
    Hunk,
    /// Commands acting on the file owning the cursor row.
    File,
    /// Commands available regardless of the focused row.
    Global,
}

/// One declarative entry in [`COMMAND_CATALOG`].
pub struct CommandEntry {
    pub label: &'static str,
    pub shortcut: &'static str,
    pub scope: CommandScope,
    pub build_command: fn(&AppState) -> TuiCommand,
    pub is_available: fn(&AppState) -> bool,
    /// Optional `(keys, description)` row emitted by [`help_entries`] for the
    /// key bindings help modal. Paired opposing actions share one row.
    pub help: Option<(&'static str, &'static str)>,
}

/// Canonical catalog of TUI commands, ordered to match the key bindings help
/// modal. The command palette groups entries by [`CommandScope`].
pub const COMMAND_CATALOG: &[CommandEntry] = &[
    CommandEntry {
        label: "Next / prev line",
        shortcut: "↓ / ↑",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::MoveDown(1),
        is_available: |_| false,
        help: Some(("↓ / ↑", "next / prev line")),
    },
    CommandEntry {
        label: "Next hunk",
        shortcut: "j · }",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::JumpHunkNext,
        is_available: has_files,
        help: Some(("j · } / k · {", "next / prev hunk")),
    },
    CommandEntry {
        label: "Previous hunk",
        shortcut: "k · {",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::JumpHunkPrev,
        is_available: has_files,
        help: None,
    },
    CommandEntry {
        label: "Page down",
        shortcut: "Space · PgDn · Ctrl+d · Ctrl+f",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::PageDown,
        is_available: has_files,
        help: Some(("Space · PgDn · Ctrl+d · Ctrl+f", "page down")),
    },
    CommandEntry {
        label: "Page up",
        shortcut: "PgUp · Ctrl+u · Ctrl+b",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::PageUp,
        is_available: has_files,
        help: Some(("PgUp · Ctrl+u · Ctrl+b", "page up")),
    },
    CommandEntry {
        label: "Go to bottom",
        shortcut: "G · End",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::MoveToBottom,
        is_available: has_files,
        help: Some(("G · End / g · Home", "bottom / top")),
    },
    CommandEntry {
        label: "Go to top",
        shortcut: "g · Home",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::MoveToTop,
        is_available: has_files,
        help: None,
    },
    CommandEntry {
        label: "Jump to line number",
        shortcut: "<num>g · <num>G",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::MoveToTop,
        is_available: |_| false,
        help: Some(("<num>g · <num>G", "jump to line number")),
    },
    CommandEntry {
        label: "Jump to opposing moved line",
        shortcut: "M · %",
        scope: CommandScope::Row,
        build_command: |_| TuiCommand::JumpOpposingSide,
        is_available: is_on_moved_row,
        help: Some(("M · %", "jump to opposing moved line")),
    },
    CommandEntry {
        label: "Next file",
        shortcut: "n · ] · Tab",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::JumpFileNext,
        is_available: has_multiple_files,
        help: Some(("n · ] · Tab / p · [ · S-Tab", "next / prev file")),
    },
    CommandEntry {
        label: "Previous file",
        shortcut: "p · [ · S-Tab",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::JumpFilePrev,
        is_available: has_multiple_files,
        help: None,
    },
    CommandEntry {
        label: "Find file in diff",
        shortcut: "@ · F",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::OpenFileFinder,
        is_available: has_files,
        help: Some(("@ · F", "find file in diff")),
    },
    CommandEntry {
        label: "Search forward",
        shortcut: "/",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::StartSearch(SearchDirection::Forward),
        is_available: has_files,
        help: Some(("/ · ?", "search forward / backward")),
    },
    CommandEntry {
        label: "Search backward",
        shortcut: "?",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::StartSearch(SearchDirection::Backward),
        is_available: has_files,
        help: None,
    },
    CommandEntry {
        label: "Next search match",
        shortcut: "n",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::SearchNext,
        is_available: has_search,
        help: None,
    },
    CommandEntry {
        label: "Previous search match",
        shortcut: "p",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::SearchPrev,
        is_available: has_search,
        help: None,
    },
    CommandEntry {
        label: "Cancel search",
        shortcut: "Esc",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::SearchCancel,
        is_available: has_search,
        help: None,
    },
    CommandEntry {
        label: "Collapse / expand file",
        shortcut: "Enter",
        scope: CommandScope::File,
        build_command: |s| TuiCommand::ToggleCollapseFile(Some(s.current_file_idx())),
        is_available: can_collapse_file,
        help: Some(("Enter", "toggle file collapse / jump opposing")),
    },
    CommandEntry {
        label: "Expand hidden context",
        shortcut: "Enter",
        scope: CommandScope::Hunk,
        build_command: |_| TuiCommand::ToggleCollapseFile(None),
        is_available: is_on_divider,
        help: None,
    },
    CommandEntry {
        label: "Toggle mod line expand",
        shortcut: "Enter",
        scope: CommandScope::Row,
        build_command: |_| TuiCommand::ToggleCollapseFile(None),
        is_available: |s| s.allows_mod_expansion() && s.is_cursor_on_mod_row(),
        help: None,
    },
    CommandEntry {
        label: "Scroll right / left",
        shortcut: "→ / ←",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::ScrollRight(4),
        is_available: |_| false,
        help: Some(("→ / ←", "right / left scroll")),
    },
    CommandEntry {
        label: "Start / end of line",
        shortcut: "^ · 0 / $",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::ScrollRight(16),
        is_available: |_| false,
        help: Some(("^ · 0 / $", "start / end of line")),
    },
    CommandEntry {
        label: "Toggle word diff",
        shortcut: "w",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::ToggleWordDiff,
        is_available: |_| true,
        help: Some(("w", "toggle word diff")),
    },
    CommandEntry {
        label: "Toggle syntax highlight",
        shortcut: "y",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::ToggleSyntax,
        is_available: |_| true,
        help: Some(("y", "toggle syntax highlight")),
    },
    CommandEntry {
        label: "Toggle raw diff view",
        shortcut: "R",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::ToggleRawDiff,
        is_available: |_| true,
        help: Some(("R", "toggle raw diff view")),
    },
    CommandEntry {
        label: "Toggle old-line gutter",
        shortcut: "#",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::ToggleOldLineGutter,
        is_available: |_| true,
        help: Some(("#", "toggle old-line gutter")),
    },
    CommandEntry {
        label: "Toggle file browser",
        shortcut: "f · F4",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::ToggleFileBrowser,
        is_available: |_| true,
        help: Some(("f · F4", "toggle file browser")),
    },
    CommandEntry {
        label: "Toggle side-by-side diff",
        shortcut: r"\ · | · b · F3",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::ToggleSideBySide,
        is_available: |_| true,
        help: Some((r"\ · | · b · F3", "toggle side-by-side diff")),
    },
    CommandEntry {
        label: "Toggle left projection",
        shortcut: "Ctrl+l",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::ToggleProjectionLeft,
        is_available: |_| true,
        help: Some(("Ctrl+l / Ctrl+r", "left / right projection")),
    },
    CommandEntry {
        label: "Toggle right projection",
        shortcut: "Ctrl+r",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::ToggleProjectionRight,
        is_available: |_| true,
        help: None,
    },
    CommandEntry {
        label: "Toggle expand all mods",
        shortcut: "e",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::ToggleExpandAllMods,
        is_available: AppState::allows_mod_expansion,
        help: None,
    },
    CommandEntry {
        label: "Force reload diff",
        shortcut: "r",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::ForceReload,
        is_available: |_| true,
        help: Some(("r", "force reload diff")),
    },
    CommandEntry {
        label: "Toggle staged / unstaged",
        shortcut: "t",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::ToggleStaged,
        is_available: has_git_subject,
        help: Some(("t", "toggle staged / unstaged")),
    },
    CommandEntry {
        label: "Toggle hunk edit mode",
        shortcut: "H",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::ToggleHunkEdit,
        is_available: has_git_subject,
        help: Some(("H", "toggle hunk edit mode")),
    },
    CommandEntry {
        label: "Stage hunk",
        shortcut: "s",
        scope: CommandScope::Hunk,
        build_command: |_| TuiCommand::Stage,
        is_available: can_edit_hunk,
        help: Some(("H: s / u", "stage / unstage hunk")),
    },
    CommandEntry {
        label: "Unstage hunk",
        shortcut: "u",
        scope: CommandScope::Hunk,
        build_command: |_| TuiCommand::Unstage,
        is_available: can_edit_hunk,
        help: None,
    },
    CommandEntry {
        label: "Unstage file",
        shortcut: "U",
        scope: CommandScope::File,
        build_command: |_| TuiCommand::UnstageFile,
        is_available: can_edit_file,
        help: Some(("H: U / X", "unstage / discard file")),
    },
    CommandEntry {
        label: "Discard file",
        shortcut: "X",
        scope: CommandScope::File,
        build_command: |_| TuiCommand::DiscardFile,
        is_available: can_edit_file,
        help: None,
    },
    CommandEntry {
        label: "Cycle note status",
        shortcut: "x",
        scope: CommandScope::Row,
        build_command: |_| TuiCommand::CycleNoteStatus,
        is_available: is_on_note,
        help: Some(("x / H: x", "cycle note / discard hunk")),
    },
    CommandEntry {
        label: "Discard hunk",
        shortcut: "x",
        scope: CommandScope::Hunk,
        build_command: |_| TuiCommand::Discard,
        is_available: can_edit_hunk,
        help: None,
    },
    CommandEntry {
        label: "Undo last edit",
        shortcut: "Ctrl+z",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::Undo,
        is_available: |s| s.last_undo.is_some(),
        help: Some(("Ctrl+z", "undo last edit")),
    },
    CommandEntry {
        label: "Toggle line selection",
        shortcut: "v · V · S-↑/↓",
        scope: CommandScope::Row,
        build_command: |_| TuiCommand::ToggleSelection,
        is_available: is_on_diff_row,
        help: Some(("v · V · S-↑/↓", "toggle / shift-select lines")),
    },
    CommandEntry {
        label: "Clear selection",
        shortcut: "Esc",
        scope: CommandScope::Row,
        build_command: |_| TuiCommand::ClearSelection,
        is_available: has_selection,
        help: None,
    },
    CommandEntry {
        label: "Open in editor",
        shortcut: "o · O",
        scope: CommandScope::Row,
        build_command: |_| TuiCommand::OpenEditor,
        is_available: |s| s.current_file().is_some(),
        help: Some(("o · O", "open in editor")),
    },
    CommandEntry {
        label: "Toggle light / dark theme",
        shortcut: "T · Ctrl+t · F2",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::ToggleTheme,
        is_available: |_| true,
        help: Some(("T · Ctrl+t · F2", "toggle light / dark theme")),
    },
    CommandEntry {
        label: "Expand all context",
        shortcut: "a · +",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::ExpandAllHidden,
        is_available: has_files,
        help: Some(("a · +", "expand all context")),
    },
    CommandEntry {
        label: "Expand hunk context",
        shortcut: "",
        scope: CommandScope::Hunk,
        build_command: |_| TuiCommand::ExpandCurrentHunkContext,
        is_available: |s| s.has_hidden_above_current_hunk() || s.has_hidden_below_current_hunk(),
        help: None,
    },
    CommandEntry {
        label: "Expand hunk context up",
        shortcut: "",
        scope: CommandScope::Hunk,
        build_command: |_| TuiCommand::ExpandCurrentHunkAbove,
        is_available: AppState::has_hidden_above_current_hunk,
        help: None,
    },
    CommandEntry {
        label: "Expand hunk context down",
        shortcut: "",
        scope: CommandScope::Hunk,
        build_command: |_| TuiCommand::ExpandCurrentHunkBelow,
        is_available: AppState::has_hidden_below_current_hunk,
        help: None,
    },
    CommandEntry {
        label: "Collapse hunk context",
        shortcut: "c",
        scope: CommandScope::Hunk,
        build_command: |_| TuiCommand::ResetCurrentHunkContext,
        is_available: |s| is_on_hunk_divider(s) || is_on_diff_row(s),
        help: Some(("c / C", "collapse hunk / all context")),
    },
    CommandEntry {
        label: "Collapse hunk context up",
        shortcut: "",
        scope: CommandScope::Hunk,
        build_command: |_| TuiCommand::CollapseCurrentHunkAbove,
        is_available: AppState::has_expanded_above_current_hunk,
        help: None,
    },
    CommandEntry {
        label: "Collapse hunk context down",
        shortcut: "",
        scope: CommandScope::Hunk,
        build_command: |_| TuiCommand::CollapseCurrentHunkBelow,
        is_available: AppState::has_expanded_below_current_hunk,
        help: None,
    },
    CommandEntry {
        label: "Collapse all context",
        shortcut: "C",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::ResetAllContext,
        is_available: has_files,
        help: None,
    },
    CommandEntry {
        label: "Copy selection",
        shortcut: "y",
        scope: CommandScope::Row,
        build_command: |_| TuiCommand::CopySelection,
        is_available: has_selection,
        help: Some((
            "drag / Ctrl+drag / r-click / Tab",
            "select / old / extend / flip",
        )),
    },
    CommandEntry {
        label: "Flip selection side",
        shortcut: "Tab",
        scope: CommandScope::Row,
        build_command: |_| TuiCommand::FlipSelectionSide,
        is_available: |s| s.subline_sel.is_some(),
        help: None,
    },
    CommandEntry {
        label: "Add note",
        shortcut: "m",
        scope: CommandScope::Row,
        build_command: |_| TuiCommand::StartNoteDraft,
        is_available: |s| has_notes(s) && s.current_flat_row().is_some(),
        help: Some(("m", "new note")),
    },
    CommandEntry {
        label: "Delete note",
        shortcut: "d",
        scope: CommandScope::Row,
        build_command: |_| TuiCommand::DeleteNote,
        is_available: |s| has_notes(s) && (is_on_note(s) || has_selection(s)),
        help: Some(("d", "delete note")),
    },
    CommandEntry {
        label: "Toggle resolved notes",
        shortcut: "z",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::ToggleShowResolvedNotes,
        is_available: has_notes,
        help: Some(("z", "toggle resolved notes")),
    },
    CommandEntry {
        label: "Toggle note source",
        shortcut: "S",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::ToggleShowNoteSource,
        is_available: has_notes,
        help: Some(("S", "toggle note source")),
    },
    CommandEntry {
        label: "Command palette",
        shortcut: ": · Ctrl+p",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::OpenCommandPalette,
        is_available: |_| false,
        help: Some((": · Ctrl+p", "command palette")),
    },
    CommandEntry {
        label: "Toggle help",
        shortcut: "h · F1",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::ToggleHelp,
        is_available: |_| true,
        help: Some(("h · F1", "toggle help")),
    },
    CommandEntry {
        label: "Quit",
        shortcut: "q · Ctrl+c",
        scope: CommandScope::Global,
        build_command: |_| TuiCommand::Quit,
        is_available: |_| true,
        help: Some(("q · Ctrl+c", "quit")),
    },
];

/// Return the ordered `(keys, description)` rows for the key bindings help
/// modal, derived directly from [`COMMAND_CATALOG`].
#[must_use]
pub fn help_entries() -> Vec<(&'static str, &'static str)> {
    COMMAND_CATALOG.iter().filter_map(|e| e.help).collect()
}

fn has_files(state: &AppState) -> bool {
    !state.active_output().files.is_empty()
}

fn has_multiple_files(state: &AppState) -> bool {
    state.active_output().files.len() > 1
}

fn has_git_subject(state: &AppState) -> bool {
    state.spec.git_subject().is_some()
}

fn has_notes(state: &AppState) -> bool {
    state.spec.notes.is_some()
}

fn has_search(state: &AppState) -> bool {
    state.search.is_some()
}

fn has_selection(state: &AppState) -> bool {
    state.has_any_selection()
}

fn can_collapse_file(state: &AppState) -> bool {
    state.current_file().is_some_and(|f| !f.is_binary)
}

fn is_on_hunk_divider(state: &AppState) -> bool {
    state.is_cursor_on_hunk_divider().is_some()
}

fn is_on_divider(state: &AppState) -> bool {
    state.is_cursor_on_hunk_divider().is_some() || state.is_cursor_on_bottom_divider().is_some()
}

fn is_on_diff_row(state: &AppState) -> bool {
    matches!(
        state.current_flat_row().map(|r| r.kind),
        Some(FlatRowKind::DiffRow { .. } | FlatRowKind::ExpandedMod { .. })
    )
}

fn is_on_moved_row(state: &AppState) -> bool {
    state
        .current_flat_row()
        .and_then(|fr| state.row_of(fr))
        .is_some_and(|r| r.kind == RowKind::Mov)
}

fn is_on_note(state: &AppState) -> bool {
    matches!(
        state.visual_target_at(state.row_idx, state.vis_line),
        Some(VisualTarget::Note { .. })
    )
}

fn can_edit_hunk(state: &AppState) -> bool {
    state.hunk_edit && has_git_subject(state) && (is_on_divider(state) || is_on_diff_row(state))
}

fn can_edit_file(state: &AppState) -> bool {
    state.hunk_edit && has_git_subject(state) && state.current_file().is_some()
}

/// One scored command match inside [`CommandPaletteState`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteItem {
    pub entry_idx: usize,
    pub score: i64,
    /// Byte indices inside `COMMAND_CATALOG[entry_idx].label` matched by the
    /// query.
    pub match_indices: Vec<usize>,
}

/// Recorded screen geometry for the last rendered command palette frame,
/// used to hit-test mouse hover and click events against the exact visible
/// rows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PaletteHitMap {
    pub modal_x: u16,
    pub modal_y: u16,
    pub modal_w: u16,
    pub modal_h: u16,
    pub list_y: u16,
    /// For each visible row starting at `list_y`, `Some(item_idx)` for an
    /// actionable command or `None` for a section header / empty-state row.
    pub visible_items: Vec<Option<usize>>,
}

impl PaletteHitMap {
    /// Return the palette item index at terminal cell `(row, col)`, if any.
    #[must_use]
    pub fn item_at(&self, row: usize, col: usize) -> Option<usize> {
        let inner_x0 = self.modal_x.saturating_add(1) as usize;
        let inner_x1 = self.modal_x.saturating_add(self.modal_w).saturating_sub(1) as usize;
        if col < inner_x0 || col >= inner_x1 {
            return None;
        }
        let rel_row = row.checked_sub(self.list_y as usize)?;
        self.visible_items.get(rel_row).copied().flatten()
    }

    /// Whether terminal cell `(row, col)` lies inside the palette border.
    #[must_use]
    pub fn contains(&self, row: usize, col: usize) -> bool {
        let x0 = self.modal_x as usize;
        let x1 = self.modal_x.saturating_add(self.modal_w) as usize;
        let y0 = self.modal_y as usize;
        let y1 = self.modal_y.saturating_add(self.modal_h) as usize;
        col >= x0 && col < x1 && row >= y0 && row < y1
    }
}

/// Interactive state for the command palette modal (`:` / `Ctrl+p`).
#[derive(Clone, Debug)]
pub struct CommandPaletteState {
    pub editor: Editor,
    pub row: Vec<PaletteItem>,
    pub hunk: Vec<PaletteItem>,
    pub file: Vec<PaletteItem>,
    pub global: Vec<PaletteItem>,
    pub selected_idx: usize,
    pub scroll_offset: usize,
    pub hit_map: PaletteHitMap,
}

impl CommandPaletteState {
    #[must_use]
    pub fn new(state: &AppState) -> Self {
        let mut palette = Self {
            editor: Editor::new(""),
            row: Vec::new(),
            hunk: Vec::new(),
            file: Vec::new(),
            global: Vec::new(),
            selected_idx: 0,
            scroll_offset: 0,
            hit_map: PaletteHitMap::default(),
        };
        palette.update_matches(state);
        palette
    }

    #[must_use]
    pub fn query(&self) -> String {
        self.editor.text()
    }

    #[must_use]
    pub fn total_items(&self) -> usize {
        self.row.len() + self.hunk.len() + self.file.len() + self.global.len()
    }

    /// Iterate through all visible sections in display order.
    #[must_use]
    pub fn sections(&self) -> [(&'static str, &[PaletteItem]); 4] {
        [
            ("ROW", &self.row),
            ("HUNK", &self.hunk),
            ("FILE", &self.file),
            ("GLOBAL", &self.global),
        ]
    }

    /// Rebuild filtered `ROW`, `HUNK`, `FILE`, and `GLOBAL` lists from the
    /// current state and query string.
    pub fn update_matches(&mut self, state: &AppState) {
        let query = self.query();
        let trimmed = query.trim();
        let mut row = Vec::new();
        let mut hunk = Vec::new();
        let mut file = Vec::new();
        let mut global = Vec::new();

        for (idx, entry) in COMMAND_CATALOG.iter().enumerate() {
            if !(entry.is_available)(state) {
                continue;
            }
            let item = if trimmed.is_empty() {
                PaletteItem {
                    entry_idx: idx,
                    score: 0,
                    match_indices: Vec::new(),
                }
            } else {
                let lower_label = entry.label.to_lowercase();
                let lower_full = format!("{lower_label} {}", entry.shortcut.to_lowercase());
                let Some((score, raw_indices)) =
                    score_text_match(&lower_full, &lower_label, 0, trimmed)
                else {
                    continue;
                };
                let match_indices = raw_indices
                    .into_iter()
                    .filter(|&i| i < entry.label.len())
                    .collect();
                PaletteItem {
                    entry_idx: idx,
                    score,
                    match_indices,
                }
            };

            match entry.scope {
                CommandScope::Row => row.push(item),
                CommandScope::Hunk => hunk.push(item),
                CommandScope::File => file.push(item),
                CommandScope::Global => global.push(item),
            }
        }

        if !trimmed.is_empty() {
            let cmp = |a: &PaletteItem, b: &PaletteItem| {
                b.score
                    .cmp(&a.score)
                    .then_with(|| a.entry_idx.cmp(&b.entry_idx))
            };
            row.sort_by(cmp);
            hunk.sort_by(cmp);
            file.sort_by(cmp);
            global.sort_by(cmp);
        }

        self.row = row;
        self.hunk = hunk;
        self.file = file;
        self.global = global;
        if self.selected_idx >= self.total_items() {
            self.selected_idx = 0;
            self.scroll_offset = 0;
        }
    }

    #[must_use]
    pub fn selected_command(&self, state: &AppState) -> Option<TuiCommand> {
        let item = self
            .row
            .iter()
            .chain(&self.hunk)
            .chain(&self.file)
            .chain(&self.global)
            .nth(self.selected_idx)?;
        Some((COMMAND_CATALOG[item.entry_idx].build_command)(state))
    }

    pub fn move_down(&mut self) {
        let total = self.total_items();
        if total > 0 {
            self.selected_idx = (self.selected_idx + 1) % total;
        }
    }

    pub fn move_up(&mut self) {
        let total = self.total_items();
        if total > 0 {
            self.selected_idx = if self.selected_idx == 0 {
                total - 1
            } else {
                self.selected_idx - 1
            };
        }
    }

    pub fn page_down(&mut self, step: usize) {
        let total = self.total_items();
        if total > 0 {
            self.selected_idx = (self.selected_idx + step).min(total - 1);
        }
    }

    pub fn page_up(&mut self, step: usize) {
        if self.total_items() > 0 {
            self.selected_idx = self.selected_idx.saturating_sub(step);
        }
    }
}
