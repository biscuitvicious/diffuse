//! TUI App State Machine, Layout Engine & Flat Visual Row Navigation.

use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool, mpsc},
    time::Instant,
};

use crate::{
    core::{
        notes::NotesDB,
        wire::{OutputFile, PipelineOutput},
    },
    render::DiffuseTheme,
    types::{FlatRow, HunkMeta, HunkStart, ModRowKey, Selection},
};

mod anchor;
pub(crate) mod click;
mod collapse;
mod context;
mod dispatch;
mod file_browser;
mod finder;
mod flat;
pub(crate) mod geometry;
mod init;
mod load;
mod navigation;
mod notes;
mod projection;
mod query;
mod render;
pub mod search;
mod selection;
mod settle;
mod status;
pub(crate) mod subline;
mod sync;
mod undo;

pub use crate::types::ProjectionMode;
pub use click::MULTI_CLICK_TIMEOUT;
pub use notes::VisualTarget;
pub(crate) use projection::ActiveFileChange;
pub use search::{
    LIVE_SEARCH_MIN_CHARS, PendingSearchJump, SearchDirection, SearchMatch, SearchMode,
    SearchOrigin, SearchSide, SearchState, find_smart_case_vis_ranges,
};
pub use settle::{
    CALM_RENDER_CADENCE, SEARCH_INPUT_DEBOUNCE, SETTLE_GRACE_DELAY, SettleGate, SettleTick,
};
pub use status::StatusMessage;
pub use undo::{UNDO_HINT, UndoEntry};

pub struct AppState {
    /// Unified (source-of-truth) pipeline output. Every mutation targets this
    /// field; derived projections are cached separately and never overwrite it.
    pub base_output: PipelineOutput,
    /// Cached Left projection (derived from `base_output`).
    pub left_output: Option<PipelineOutput>,
    /// Cached Right projection (derived from `base_output`).
    pub right_output: Option<PipelineOutput>,
    pub flat: Vec<FlatRow>,
    pub row_idx: usize,
    pub vis_line: usize,
    /// Transient mouse-pointer hover target in the diff viewport, independent
    /// of the keyboard cursor (`row_idx` / `vis_line`).
    pub hover: Option<crate::types::HoverTarget>,
    pub scroll: usize,
    pub col_offset: usize,
    pub num_buffer: String,
    pub syntax_on: bool,
    pub word_diff: bool,
    pub raw_diff: bool,
    /// Whether hunk/file git mutation keys (`s`/`u`/`U`/`x` discard/`X`) are
    /// unlocked (toggled with `H`; otherwise transparent).
    pub hunk_edit: bool,
    pub show_help: bool,
    pub help_scroll: usize,
    pub help_max_scroll: usize,
    pub help_inner_h: usize,
    /// Active vim/less-style find-all search session (prompt or overlay).
    pub search: Option<SearchState>,
    pub note_draft: Option<String>,
    pub note_editor: Option<crate::editor::Editor>,
    pub editing_note_id: Option<String>,
    pub anchor: Option<usize>,
    pub sel_pivot: Option<usize>,
    pub confirmed_sel: Option<Selection>,
    /// Active or confirmed character-/word-/line-level subline selection.
    pub subline_sel: Option<crate::types::SublineSelection>,
    /// Single-click code-area anchor waiting for drag movement before
    /// promoting into `subline_sel`.
    pub(crate) pending_subline_anchor: Option<subline::PendingSublineAnchor>,
    /// Last code-area click anchor preserved across `Up` and scrolling so
    /// `Shift+Click` / right-click can start a subline selection from it.
    pub(crate) subline_pivot: Option<subline::PendingSublineAnchor>,
    /// Last left-click timestamp/coordinates for double-/triple-click detection.
    pub(crate) clicks: click::ClickTracker,
    /// Text queued by selection copy for the live TUI loop to emit via OSC 52
    /// and `arboard`. Kept on `AppState` so tests never touch the OS clipboard.
    pub pending_clipboard: Option<String>,
    /// Whether the current `confirmed_sel` was created/extended by an active
    /// `Shift+Up`/`Shift+Down` selection round (cleared on any unshifted
    /// navigation or selection clear).
    pub shift_selecting: bool,
    pub theme: DiffuseTheme,
    pub repo: String,
    /// Canonical specification of the active review session: subject (git repo,
    /// path pair, patch file, or diff stream), pathspec scope, and notes scope.
    pub spec: diffuse_core::ReviewSpec,
    pub should_quit: bool,
    /// Ephemeral action feedback rendered at the front of the secondary
    /// status bar. All messages expire (errors linger longer); expiry is
    /// polled by the event loop and lazily on render so the reserved secondary
    /// slot simply goes blank.
    pub status_message: Option<StatusMessage>,
    /// Single-slot snapshot of the latest undoable edit operation (git
    /// stage/unstage/discard or note add/edit/delete).
    pub last_undo: Option<UndoEntry>,
    pub viewport_height: usize,
    pub screen_height: usize,
    pub show_resolved_notes: bool,
    /// Whether note callouts display the note's original source snapshot.
    pub show_note_source: bool,
    pub notes: NotesDB,
    pub hunk_starts: Vec<HunkStart>,
    hunk_meta: Vec<Vec<HunkMeta>>,
    note_id_counter: u64,
    pub pending_editor: Option<crate::editor::EditorRequest>,
    pub file_finder: Option<crate::finder::FileFinderState>,
    pub command_palette: Option<crate::palette::CommandPaletteState>,
    pub collapsed_files: HashSet<usize>,
    pub expanded_mods: HashSet<ModRowKey>,
    /// Global modification row expansion state (Some(true) = expanded,
    /// Some(false) = collapsed, None = mode ignores mod expansion).
    pub expand_mods: Option<bool>,
    /// Old line number tracking (max line number and column width).
    pub old_line_num: crate::types::LineNumTracking,
    /// New line number tracking (max line number and column width).
    pub new_line_num: crate::types::LineNumTracking,
    /// User toggle for whether the old line number gutter is displayed:
    /// `None` = auto-activate if diff content cols >= 100,
    /// `Some(true)` = forced visible, `Some(false)` = forced hidden.
    pub show_old_line_gutter: Option<bool>,
    /// User toggle for whether the left-hand file browser pane is displayed:
    /// `None` = auto-show when >1 file and remaining diff width >= 100
    /// (unified) or >= 80 per pane (split); `Some(true)` = forced visible;
    /// `Some(false)` = forced hidden.
    pub show_file_browser: Option<bool>,
    /// Independent vertical scroll offset of the file browser tree.
    pub file_browser_scroll: usize,
    /// Exact fractional scroll offset for the file browser scrollbar.
    pub file_browser_scroll_exact: Option<f64>,
    /// Whether the user is currently dragging the file browser scrollbar thumb.
    pub is_dragging_file_browser_scrollbar: bool,
    /// Signed sub-cell grab offset recorded when dragging the file browser
    /// scrollbar thumb.
    pub file_browser_scrollbar_drag_grab: Option<isize>,
    /// Continuous half-row grab offset recorded during an SGR-Pixels file
    /// browser scrollbar drag.
    pub(crate) file_browser_scrollbar_drag_grab_exact: Option<f64>,
    /// Transient hovered row index in the flattened file browser tree.
    pub file_browser_hover: Option<usize>,
    /// Whether the mouse pointer is currently hovering anywhere inside the
    /// visible file browser pane (including padding and its scrollbar).
    pub file_browser_hovered: bool,
    /// Horizontal X offset where the diff viewport begins (`0` when the file
    /// browser is hidden, `file_browser.total_w` when visible).
    pub last_diff_x: usize,
    /// Content width of the file browser pane on the last rendered frame (`0`
    /// when hidden).
    pub last_file_browser_width: usize,
    /// Whether the file browser pane rendered its own scrollbar on the last
    /// frame.
    pub last_file_browser_has_scrollbar: bool,
    /// Cached flattened file browser tree; invalidated in `bump_content`.
    pub(crate) file_browser_tree: Option<Arc<Vec<crate::file_browser::FileTreeRow>>>,
    /// Last active diff `file_idx` that auto-scrolled into view in the file
    /// browser, preventing redundant re-scrolls during independent browsing.
    pub(crate) file_browser_last_synced_file: Option<usize>,
    /// Explicit line number width override (Some(0..=16)), or None for
    /// adaptive dynamic width.
    pub explicit_line_num_width: Option<usize>,
    /// Visual context budget (leading/trailing context lines) used when
    /// projecting/resetting hunks. Adapts to `--context`.
    pub visual_context: usize,
    /// Whether the diff is displayed in side-by-side (split dual-pane) layout.
    pub side_by_side: bool,
    /// Which projection of the diff runs is rendered in the unified diff
    /// grid (`Unified`, `Left`, or `Right`).
    pub projection_mode: crate::types::ProjectionMode,
    /// Explicit side-by-side preference if set via CLI flag (`--side-by-side`
    /// -> `Some(true)`, `--unified` -> `Some(false)`) or interactive toggle
    /// in-TUI (`\` / `|` / `F3`).
    ///
    /// When `None`, side-by-side mode automatically adapts based on terminal
    /// width (active iff both panes individually receive >= 60 text columns
    /// after subtracting scrollbar, divider, and gutters).
    pub explicit_side_by_side: Option<bool>,
    pub loading_files: HashSet<usize>,
    /// Grace-delay gate for on-demand collapsed file loads; suppresses
    /// `streaming...` during [`SETTLE_GRACE_DELAY`] so fast loads do not flash.
    pub(crate) loading_gate: Option<SettleGate>,
    pub(crate) gap_expand: Option<context::reset::GapExpandState>,
    pub on_demand_tx: Option<mpsc::Sender<(usize, OutputFile)>>,
    pub on_demand_rx: Option<mpsc::Receiver<(usize, OutputFile)>>,
    pub(crate) search_scan_gen: u64,
    pub(crate) search_scan_cancel: Arc<AtomicBool>,
    pub(crate) search_scan_rx: Option<mpsc::Receiver<search::SearchScanMsg>>,
    pub last_content_width: usize,
    pub terminal_width: usize,
    pub is_dragging_scrollbar: bool,
    /// Signed sub-cell grab offset `(click_row * 2) - start_halves` recorded
    /// when a scrollbar thumb drag begins, preserving half-cell phase.
    pub scrollbar_drag_grab: Option<isize>,
    /// Continuous half-row grab offset recorded during an SGR-Pixels scrollbar
    /// drag.
    pub(crate) scrollbar_drag_grab_exact: Option<f64>,
    /// Exact fractional visual scroll position accumulated across consecutive
    /// relative scrollbar touch/wheel events so integer rounding cannot drift
    /// over long drags. Cleared on any non-scrollbar scroll.
    pub scrollbar_scroll_exact: Option<f64>,
    pub last_viewport_start: usize,
    pub is_streaming: bool,
    pub pending_force_reload: bool,
    /// Targeted notes re-stream requested by an in-process note mutation, with
    /// the file paths noted *before* the mutation (so deleting the last note on
    /// a synthetic file still re-streams it for removal). The event loop
    /// consumes it to re-stream only the affected files.
    pub pending_notes_reload: Option<Vec<PathBuf>>,
    pub commit_range: Option<String>,
    pub last_stream_activity: Option<Instant>,
    pub start_time: Instant,
    pub expand_lines: usize,
    /// Viewport pin set by programmatic view pivots (context expansion):
    /// `(scroll, row_idx_at_pin_time)`. Every `render_frame` applies it
    /// verbatim instead of re-clamping around the cursor — until the cursor
    /// moves or new user input arrives (see `execute`).
    scroll_pin: Option<(usize, usize)>,
    /// Pending auto-scroll on expansion load: `(file_idx, row_idx, scroll)`.
    /// Preserved while streaming, invalidated if the user moves cursor or makes
    /// any UI state change.
    pub(crate) auto_scroll_on_load: Option<(usize, usize, usize)>,
    /// Deferred jump from a file-browser click or file-finder confirmation on
    /// an unloaded collapsed file, waiting up to [`SETTLE_GRACE_DELAY`] so fast
    /// loads settle in one atomic paint without flashing a collapsed header.
    pub(crate) pending_file_jump: Option<load::PendingFileJump>,
    /// Cached visual geometry (see geometry.rs); cleared by bump_content /
    /// bump_notes on any content or notes mutation.
    pub(crate) geo_cache: [Option<Arc<geometry::CachedGeometry>>; 2],
    /// Cached width-independent per-row and hunk-divider visual widths, preserved
    /// across terminal resizes and note mutations; cleared by `bump_content`.
    pub(crate) intrinsic_widths: Option<geometry::IntrinsicWidths>,
    /// Outer rectangle of the topmost modal rendered on the most recent frame
    /// (used for outside-click dismissal without passing clicks through to the
    /// diff grid).
    pub(crate) last_modal_area: Option<ratatui::layout::Rect>,
}

impl AppState {
    /// Returns `true` when any modal overlay (help, file finder, or note
    /// editor/draft) owns keyboard input and must receive every keystroke
    /// verbatim without command coalescing.
    #[must_use]
    pub fn is_in_modal(&self) -> bool {
        self.show_help
            || self.is_search_prompt_active()
            || self.file_finder.is_some()
            || self.command_palette.is_some()
            || self.note_editor.is_some()
            || self.note_draft.is_some()
    }
}

/// Return a notes database path that does not exist and cannot be created on
/// any platform, keeping unit tests isolated without leaving files on disk.
#[cfg(test)]
pub(crate) fn temp_notes_path() -> std::path::PathBuf {
    #[cfg(windows)]
    {
        std::path::PathBuf::from(r"\\.\NUL\diffuse-test-notes.json")
    }
    #[cfg(not(windows))]
    {
        std::path::PathBuf::from("/dev/null/diffuse-test-notes.json")
    }
}

#[cfg(test)]
mod tests;
