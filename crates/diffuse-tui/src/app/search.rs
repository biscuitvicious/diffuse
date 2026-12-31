//! Vim/less-style find-all search state, smart-case matching, and match
//! navigation.

use std::{
    collections::{HashMap, HashSet},
    mem,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Instant,
};

use crate::event::KeyEvent;

use crate::{
    core::{
        ModSide,
        parse::{DiffFile, Row, RowKind},
        wire::{MovSide, OutputRow, OutputRun, RawFileSource},
    },
    editor::{Editor, EditorAction},
    render::{
        expand_runs_tabs, expand_tabs,
        width::{display_width, grapheme_width},
    },
    types::{FlatRow, FlatRowKind},
    view::RibbonMode,
};

use super::{AppState, SEARCH_INPUT_DEBOUNCE, SettleGate, SettleTick};

/// Minimum query length (in Unicode scalar values) that triggers live
/// incremental search while typing in the search prompt. Pressing `Enter`
/// forces search even for shorter (1–2 character) queries.
pub const LIVE_SEARCH_MIN_CHARS: usize = 3;

/// Search direction (`/` forward, `?` backward).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchDirection {
    Forward,
    Backward,
}

impl SearchDirection {
    /// Prompt prefix symbol for this direction (`'/'` or `'?'`).
    #[must_use]
    pub const fn prefix_char(self) -> char {
        match self {
            Self::Forward => '/',
            Self::Backward => '?',
        }
    }
}

/// Interactive phase of the find-all search workflow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchMode {
    /// Modal prompt in the 2nd status bar; typing edits the query with
    /// Readline shortcuts and live-searches once `>= LIVE_SEARCH_MIN_CHARS`.
    Prompt,
    /// Find next/prev keyboard overlay (`n`/`p`, `/`, `?`, `Esc`) keeping
    /// normal cursor/hunk/scroll navigation transparent.
    Overlay,
}

/// Rendered text surface within a diff row that holds a search match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchSide {
    /// Unified single-pane row (including inline `Mod` all-runs text and raw
    /// diff lines).
    Unified,
    /// Left pane in side-by-side view, or the deleted half of an expanded
    /// `Mod` row.
    Old,
    /// Right pane in side-by-side view, or the added half of an expanded `Mod`
    /// row.
    New,
}

/// One literal substring hit inside a diff row, addressed by structural row
/// coordinates (stable across file collapse/expand) and one or more tab-
/// expanded display-column ranges on the rendered row surface.
///
/// Usually `pieces` has length 1; in unified inline mode it splits into
/// multiple disjoint pieces when a pre-image or post-image match spans across
/// opposing-side runs (for example, `[+fo][-bar]o` matching `"foo"` produces
/// `[(0, 2), (5, 6)]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchMatch {
    pub file_idx: usize,
    pub hunk_idx: usize,
    pub row_in_hunk: usize,
    pub side: SearchSide,
    /// Non-empty, ascending, non-overlapping `(vis_start, vis_end)` display-
    /// column ranges on the rendered row surface.
    pub pieces: Vec<(usize, usize)>,
    /// 1-based old-side line number of the matched row, if any (stable across
    /// collapse/reload).
    pub old_line: Option<u32>,
    /// 1-based new-side line number of the matched row, if any (stable across
    /// collapse/reload).
    pub new_line: Option<u32>,
    /// `true` while this match came from a lightweight raw-diff scan of an
    /// unloaded file and has not yet been upgraded to exact rendered pieces.
    pub is_unloaded: bool,
}

impl SearchMatch {
    /// First highlighted display column of this match.
    #[must_use]
    pub fn first_col(&self) -> usize {
        self.pieces.first().map_or(0, |&(s, _)| s)
    }
}

/// Deferred search jump waiting for an unloaded file to finish on-demand
/// rendering after the user navigated to a match inside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingSearchJump {
    pub file_idx: usize,
    pub file_path: PathBuf,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub first_col: usize,
}

/// Message streamed from the background unloaded-file search worker back to
/// [`AppState::poll_search_scan`].
pub(crate) enum SearchScanMsg {
    FileMatches {
        generation: u64,
        file_idx: usize,
        file_path: PathBuf,
        matches: Vec<SearchMatch>,
    },
    Done {
        generation: u64,
    },
}

/// Pre-prompt cursor and scroll snapshot restored if the user cancels the
/// prompt with `Esc` or edits below [`LIVE_SEARCH_MIN_CHARS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchOrigin {
    pub row_idx: usize,
    pub vis_line: usize,
    pub scroll: usize,
}

/// Background-work phase of a search session. Exactly one phase holds at a
/// time, so a debounce timer and a running scan can never coexist.
#[derive(Clone, Debug, Default)]
pub(crate) enum SearchPhase {
    /// `matches` reflect the current query; no work is pending.
    #[default]
    Idle,
    /// The user is still typing: evaluation fires once `deadline` passes.
    Debouncing { deadline: Instant },
    /// A background worker is scanning unloaded collapsed files.
    Scanning(ScanProgress),
}

/// Staging buffers and settle timing for an in-flight background scan.
#[derive(Clone, Debug)]
pub(crate) struct ScanProgress {
    gate: SettleGate,
    /// Loaded-file matches held back so loaded and unloaded results commit in
    /// one swap; the previous `matches` stay visible until then.
    staged_loaded: Option<Vec<SearchMatch>>,
    /// Unloaded-file matches buffered until the next flush.
    staged_unloaded: Vec<(usize, Vec<SearchMatch>)>,
    /// Whether to select and jump to the initial match once the scan is done
    /// (cleared when the user steps manually with `n`/`p`).
    jump_on_done: bool,
}

impl ScanProgress {
    fn new(now: Instant, staged_loaded: Option<Vec<SearchMatch>>, jump_on_done: bool) -> Self {
        Self {
            gate: SettleGate::start(now),
            staged_loaded,
            staged_unloaded: Vec::new(),
            jump_on_done,
        }
    }

    /// Commit every staged match into `search`.
    fn flush_into(&mut self, search: &mut SearchState) {
        if let Some(loaded) = self.staged_loaded.take() {
            search.matches = loaded;
            search.active = None;
        }
        for (file_idx, file_matches) in mem::take(&mut self.staged_unloaded) {
            splice_file_matches(search, file_idx, file_matches, None);
        }
    }
}

/// Active find-all search session owned by [`AppState`].
#[derive(Clone, Debug)]
pub struct SearchState {
    pub mode: SearchMode,
    pub direction: SearchDirection,
    editor: Editor,
    /// All matches in document order across all files (including collapsed
    /// files).
    pub matches: Vec<SearchMatch>,
    /// Index into `matches` of the currently active match, if any.
    pub active: Option<usize>,
    /// Saved cursor/scroll state before entering the prompt.
    pub origin: SearchOrigin,
    /// Whether `matches` has been evaluated for the current query (false while
    /// typing a 1–2 char query before pressing `Enter`).
    pub evaluated: bool,
    /// Debounce / background-scan state.
    pub(crate) phase: SearchPhase,
    /// Deferred jump waiting for an unloaded file to finish async loading.
    pub pending_jump: Option<PendingSearchJump>,
}

impl SearchState {
    /// Create a new search prompt pre-populated with `initial_query` (cursor
    /// placed at the end).
    #[must_use]
    pub fn new_prompt(
        direction: SearchDirection,
        initial_query: &str,
        origin: SearchOrigin,
    ) -> Self {
        let mut editor = Editor::new(initial_query);
        let col = initial_query.chars().count();
        editor.set_cursor(0, col);
        Self {
            mode: SearchMode::Prompt,
            direction,
            editor,
            matches: Vec::new(),
            active: None,
            origin,
            evaluated: false,
            phase: SearchPhase::Idle,
            pending_jump: None,
        }
    }

    /// Return to the prompt from the find overlay, keeping the query and the
    /// already-computed matches visible until a fresh evaluation commits.
    pub(crate) fn reopen_prompt(&mut self, direction: SearchDirection, origin: SearchOrigin) {
        let col = self.query().chars().count();
        self.editor.set_cursor(0, col);
        self.mode = SearchMode::Prompt;
        self.direction = direction;
        self.origin = origin;
        self.phase = SearchPhase::Idle;
        self.pending_jump = None;
    }

    /// Drop all matches and any pending jump or background work.
    pub(crate) fn reset_matches(&mut self) {
        self.matches.clear();
        self.active = None;
        self.phase = SearchPhase::Idle;
        self.pending_jump = None;
    }

    /// Whether a background scan of unloaded files is in flight.
    #[must_use]
    pub fn is_scanning(&self) -> bool {
        matches!(self.phase, SearchPhase::Scanning(_))
    }

    /// Whether the `scanning…` indicator should be visible: the scan outlived
    /// the settle grace window.
    #[must_use]
    pub fn show_scanning(&self) -> bool {
        matches!(&self.phase, SearchPhase::Scanning(progress) if progress.gate.is_surfaced())
    }

    /// Whether a debounce timer or background scan needs the event loop to
    /// keep polling.
    #[must_use]
    pub fn has_pending_work(&self) -> bool {
        !matches!(self.phase, SearchPhase::Idle)
    }

    /// Cancel the post-scan jump to the initial match (the user stepped
    /// manually, so late results must not move the viewport).
    fn cancel_jump_on_done(&mut self) {
        if let SearchPhase::Scanning(progress) = &mut self.phase {
            progress.jump_on_done = false;
        }
    }

    /// Run `f` against the in-flight [`ScanProgress`] with simultaneous
    /// access to the rest of the state; `None` when no scan is running.
    fn with_progress<R>(&mut self, f: impl FnOnce(&mut ScanProgress, &mut Self) -> R) -> Option<R> {
        let SearchPhase::Scanning(mut progress) = mem::take(&mut self.phase) else {
            return None;
        };
        let out = f(&mut progress, self);
        self.phase = SearchPhase::Scanning(progress);
        Some(out)
    }

    /// Current query text in the prompt or overlay.
    #[must_use]
    pub fn query(&self) -> &str {
        self.editor.lines().first().map_or("", String::as_str)
    }

    /// Cursor column (in Unicode scalar values) within the single-line prompt.
    #[must_use]
    pub fn cursor_col(&self) -> usize {
        self.editor.cursor().1
    }

    /// 1-based index of the active match for status-bar display.
    #[must_use]
    pub fn active_display_index(&self) -> Option<usize> {
        self.active.map(|idx| idx + 1)
    }
}

/// Find all non-overlapping smart-case literal matches of `query` in `text`,
/// returning `(vis_start, vis_end)` display-column ranges after 4-space tab
/// expansion.
///
/// Smart-case: case-insensitive when `query` contains no uppercase characters;
/// case-sensitive otherwise.
#[must_use]
pub fn find_smart_case_vis_ranges(text: &str, query: &str) -> Vec<(usize, usize)> {
    if query.is_empty() || text.is_empty() {
        return Vec::new();
    }

    let expanded = expand_tabs(text, 4);
    let expanded_query = expand_tabs(query, 4);
    let haystack = expanded.as_ref();
    let needle = expanded_query.as_ref();
    let case_sensitive = needle.chars().any(char::is_uppercase);

    if case_sensitive {
        return find_exact_vis_ranges(haystack, needle);
    }

    // Fast path for ASCII haystack + ASCII needle (the common code case):
    // every ASCII printable byte has display width 1, so byte indices equal
    // visual columns unless control chars are present.
    if haystack.is_ascii()
        && needle.is_ascii()
        && haystack.bytes().all(|b| (0x20..=0x7E).contains(&b))
    {
        let hay_lower = haystack.to_ascii_lowercase();
        let needle_lower = needle.to_ascii_lowercase();
        let mut out = Vec::new();
        let mut pos = 0usize;
        while pos + needle_lower.len() <= hay_lower.len() {
            let Some(rel) = hay_lower[pos..].find(&needle_lower) else {
                break;
            };
            let start = pos + rel;
            let end = start + needle_lower.len();
            out.push((start, end));
            pos = end;
        }
        return out;
    }

    // General Unicode case-insensitive path: preserve each original
    // grapheme/char's exact display-column span across Unicode lowercasing.
    let needle_chars: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
    if needle_chars.is_empty() {
        return Vec::new();
    }
    let mut lowered: Vec<(char, usize, usize)> = Vec::with_capacity(haystack.len());
    let mut vis_col = 0usize;
    let mut buf = [0u8; 4];
    for ch in haystack.chars() {
        let s = ch.encode_utf8(&mut buf);
        let w = grapheme_width(s);
        let c_start = vis_col;
        let c_end = vis_col + w;
        vis_col = c_end;
        for lc in ch.to_lowercase() {
            lowered.push((lc, c_start, c_end));
        }
    }

    let nlen = needle_chars.len();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + nlen <= lowered.len() {
        if (0..nlen).all(|k| lowered[i + k].0 == needle_chars[k]) {
            let vis_start = lowered[i].1;
            let vis_end = lowered[i + nlen - 1].2;
            out.push((vis_start, vis_end));
            i += nlen;
        } else {
            i += 1;
        }
    }
    out
}

fn find_exact_vis_ranges(haystack: &str, needle: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut byte_cursor = 0usize;
    let mut vis_cursor = 0usize;
    for (start, matched) in haystack.match_indices(needle) {
        vis_cursor += display_width(&haystack[byte_cursor..start]);
        let vis_start = vis_cursor;
        let match_w = display_width(matched);
        vis_cursor += match_w;
        byte_cursor = start + matched.len();
        out.push((vis_start, vis_cursor));
    }
    out
}

/// Whether `row` renders content in the left (old) pane in side-by-side mode.
#[inline]
fn is_left_active(kind: RowKind, mov_side: Option<MovSide>) -> bool {
    !matches!(kind, RowKind::Add) && mov_side != Some(MovSide::Tgt)
}

/// Whether `row` renders content in the right (new) pane in side-by-side mode.
#[inline]
fn is_right_active(kind: RowKind, mov_side: Option<MovSide>) -> bool {
    !matches!(kind, RowKind::Del) && mov_side != Some(MovSide::Src)
}

/// A single run's mapping from its pre-image or post-image column range into
/// the unified inline display column range.
struct ProjectedRunSpan {
    img_start: usize,
    img_end: usize,
    unified_start: usize,
}

/// Search either the pre-image (`is_old == true`: `Ctx + Del + MovedSrc`) or
/// the post-image (`is_old == false`: `Ctx + Add + MovedTgt`) of a unified
/// inline row's runs and project each hit back into one or more unified inline
/// display-column pieces, skipping opposing-side runs.
fn project_image_matches_to_unified(
    runs: &[OutputRun],
    query: &str,
    is_old: bool,
) -> Vec<Vec<(usize, usize)>> {
    let expanded_storage: Option<Vec<OutputRun>> = if runs.iter().any(|r| r.text.contains('\t')) {
        Some(expand_runs_tabs(runs, 4))
    } else {
        None
    };
    let runs = expanded_storage.as_deref().unwrap_or(runs);

    let mut img_text = String::new();
    let mut segments: Vec<ProjectedRunSpan> = Vec::new();
    let mut unified_col = 0usize;
    let mut img_col = 0usize;

    for run in runs {
        let w = display_width(&run.text);
        let in_image = if is_old {
            !run.kind.is_add_like()
        } else {
            !run.kind.is_del_like()
        };
        if in_image && w > 0 {
            img_text.push_str(&run.text);
            segments.push(ProjectedRunSpan {
                img_start: img_col,
                img_end: img_col + w,
                unified_start: unified_col,
            });
            img_col += w;
        }
        unified_col += w;
    }

    if img_text.is_empty() {
        return Vec::new();
    }

    let img_hits = find_smart_case_vis_ranges(&img_text, query);
    let mut projected = Vec::with_capacity(img_hits.len());
    for (m_start, m_end) in img_hits {
        let mut pieces: Vec<(usize, usize)> = Vec::new();
        for seg in &segments {
            if seg.img_end <= m_start {
                continue;
            }
            if seg.img_start >= m_end {
                break;
            }
            let lo = m_start.max(seg.img_start);
            let hi = m_end.min(seg.img_end);
            let u_lo = seg.unified_start + (lo - seg.img_start);
            let u_hi = seg.unified_start + (hi - seg.img_start);
            if let Some(last) = pieces.last_mut()
                && last.1 == u_lo
            {
                last.1 = u_hi;
            } else {
                pieces.push((u_lo, u_hi));
            }
        }
        if !pieces.is_empty() {
            projected.push(pieces);
        }
    }
    projected
}

/// Collect unified inline matches for a row by searching its pre-image and
/// post-image separately, deduplicating identical shared-context projections,
/// and ordering left-to-right within the slot (pre-image before post-image on
/// ties).
fn collect_unified_row_matches(
    row: &OutputRow,
    raw_diff: bool,
    query: &str,
) -> Vec<Vec<(usize, usize)>> {
    let has_inline_split = !raw_diff
        && !row.runs.is_empty()
        && (row.kind == RowKind::Mod || (row.kind == RowKind::Ctx && row.has_edit_runs()));

    if !has_inline_split {
        return find_smart_case_vis_ranges(&row.text(), query)
            .into_iter()
            .map(|range| vec![range])
            .collect();
    }

    let old_hits = project_image_matches_to_unified(&row.runs, query, true);
    let new_hits = project_image_matches_to_unified(&row.runs, query, false);

    // Tag with image rank (`0` = pre-image, `1` = post-image) and drop exact
    // duplicate projections (e.g. matches lying strictly within shared `Ctx`
    // runs that appear once on screen).
    let mut combined: Vec<(u8, Vec<(usize, usize)>)> =
        Vec::with_capacity(old_hits.len() + new_hits.len());
    for pieces in old_hits {
        combined.push((0, pieces));
    }
    for pieces in new_hits {
        if !combined.iter().any(|(_, existing)| existing == &pieces) {
            combined.push((1, pieces));
        }
    }
    combined.sort_by_key(|(rank, pieces)| (pieces[0].0, *rank));
    combined.into_iter().map(|(_, pieces)| pieces).collect()
}

impl AppState {
    /// Whether the modal search prompt in the 2nd status bar currently owns
    /// keyboard input.
    #[must_use]
    pub fn is_search_prompt_active(&self) -> bool {
        matches!(
            self.search,
            Some(SearchState {
                mode: SearchMode::Prompt,
                ..
            })
        )
    }

    /// Whether the find next/prev keyboard overlay is currently active.
    #[must_use]
    pub fn is_search_overlay_active(&self) -> bool {
        matches!(
            self.search,
            Some(SearchState {
                mode: SearchMode::Overlay,
                ..
            })
        )
    }

    /// Active bottom-ribbon mode for rendering.
    #[must_use]
    pub fn active_ribbon_mode(&self) -> RibbonMode {
        if self.is_search_prompt_active() {
            RibbonMode::SearchPrompt
        } else if self.is_search_overlay_active() {
            RibbonMode::SearchOverlay
        } else if self.hunk_edit {
            RibbonMode::HunkEdit
        } else {
            RibbonMode::Normal
        }
    }

    /// Whether a background search scan of unloaded collapsed files is
    /// currently in progress.
    #[must_use]
    pub fn is_search_scanning(&self) -> bool {
        self.search.as_ref().is_some_and(SearchState::is_scanning)
    }

    /// Whether a search typing debounce timer or background unloaded-file scan
    /// is currently pending (used by the event loop to keep a responsive poll
    /// interval).
    #[must_use]
    pub fn has_pending_search_work(&self) -> bool {
        self.search
            .as_ref()
            .is_some_and(SearchState::has_pending_work)
    }

    /// Cancel any in-flight background search scan worker and drop its channel.
    pub(crate) fn cancel_search_scan(&mut self) {
        self.search_scan_cancel.store(true, Ordering::Relaxed);
        self.search_scan_rx = None;
    }

    /// Clear any deferred jump waiting on an async file load (for example,
    /// when the user manually moves the cursor away).
    pub(crate) fn clear_pending_search_jump(&mut self) {
        if let Some(ref mut search) = self.search {
            search.pending_jump = None;
        }
    }

    /// Open the modal search prompt in `direction` (`/` or `?`).
    ///
    /// If the find overlay is already active, pre-fills the prompt with the
    /// current query so the user can edit or redirect it immediately.
    pub fn start_search(&mut self, direction: SearchDirection) {
        self.clear_hover();
        let origin = SearchOrigin {
            row_idx: self.row_idx,
            vis_line: self.vis_line,
            scroll: self.scroll,
        };
        match self.search.as_mut() {
            // Keep the previous matches visible while the fresh scan runs.
            Some(search) => search.reopen_prompt(direction, origin),
            None => self.search = Some(SearchState::new_prompt(direction, "", origin)),
        }
        let query = self
            .search
            .as_ref()
            .map(|s| s.query().to_string())
            .unwrap_or_default();
        if query.chars().count() >= LIVE_SEARCH_MIN_CHARS {
            self.evaluate_active_search(&query, origin.row_idx, direction, Instant::now());
        }
    }

    /// Handle a key event while the modal search prompt is active.
    pub fn handle_search_prompt_key(&mut self, key: KeyEvent) {
        let action = {
            let Some(ref mut search) = self.search else {
                return;
            };
            if search.mode != SearchMode::Prompt {
                return;
            }
            search.editor.handle_single_line_key(key)
        };

        match action {
            EditorAction::Submit => self.confirm_search_prompt(),
            EditorAction::Cancel => self.cancel_search(),
            EditorAction::Modified => self.on_search_query_modified(),
            EditorAction::CursorMoved | EditorAction::None => {}
        }
    }

    /// Handle pasted text while the modal search prompt is active, stripping
    /// line breaks to keep the prompt single-line.
    pub fn handle_search_prompt_paste(&mut self, text: &str) {
        let sanitized: String = text.chars().filter(|&c| c != '\r' && c != '\n').collect();
        if sanitized.is_empty() {
            return;
        }
        if let Some(ref mut search) = self.search
            && search.mode == SearchMode::Prompt
        {
            search.editor.insert_str(&sanitized);
            self.on_search_query_modified();
        }
    }

    /// Confirm the search prompt (`Enter`): forces evaluation even for 1–2
    /// character queries, jumps to the active match, and transitions to the
    /// find next/prev overlay. An empty query cancels search cleanly.
    pub fn confirm_search_prompt(&mut self) {
        let Some(query) = self.search.as_ref().map(|s| s.query().to_string()) else {
            return;
        };
        if query.is_empty() {
            self.cancel_search();
            return;
        }

        let (needs_eval, direction, origin_row) = {
            let Some(ref mut search) = self.search else {
                return;
            };
            let was_debouncing = matches!(search.phase, SearchPhase::Debouncing { .. });
            if was_debouncing {
                search.phase = SearchPhase::Idle;
            }
            (
                !search.evaluated || was_debouncing,
                search.direction,
                search.origin.row_idx,
            )
        };

        if needs_eval {
            self.evaluate_active_search(&query, origin_row, direction, Instant::now());
        }

        let target = if let Some(ref mut search) = self.search {
            search.mode = SearchMode::Overlay;
            // While a scan that owns the initial jump is still running, wait
            // for it to finish so the overlay jumps once to the true best
            // match.
            let defers_jump = matches!(
                &search.phase,
                SearchPhase::Scanning(progress) if progress.jump_on_done
            );
            if defers_jump {
                None
            } else {
                search.active.and_then(|i| search.matches.get(i).cloned())
            }
        } else {
            None
        };

        if let Some(m) = target {
            self.jump_to_search_match(&m, true);
        }
    }

    /// Cancel the active search session (`Esc`). When cancelled from the
    /// prompt, restores the pre-prompt cursor and scroll position.
    pub fn cancel_search(&mut self) {
        self.cancel_search_scan();
        let Some(search) = self.search.take() else {
            return;
        };
        if search.mode == SearchMode::Prompt {
            self.restore_search_origin(search.origin);
        }
    }

    /// Jump to the next match in the active search direction (`n`).
    pub fn search_next(&mut self) {
        self.step_search_match(true);
    }

    /// Jump to the previous match opposite the active search direction
    /// (`p` / `N`).
    pub fn search_prev(&mut self) {
        self.step_search_match(false);
    }

    /// Re-scan matches when the visible diff representation changes (split
    /// mode, raw diff, word diff, mod expansion, reload) while search is
    /// active.
    pub fn refresh_search_matches(&mut self) {
        let Some((query, evaluated, prev_active, direction)) = self.search.as_ref().map(|s| {
            (
                s.query().to_string(),
                s.evaluated,
                s.active.and_then(|i| s.matches.get(i).cloned()),
                s.direction,
            )
        }) else {
            return;
        };
        if !evaluated || query.is_empty() {
            return;
        }
        self.cancel_search_scan();
        let now = Instant::now();
        let (matches, scanning) = self.scan_matches_and_spawn_unloaded(&query);
        let active = if matches.is_empty() {
            None
        } else if let Some(prev) = prev_active {
            let prev_col = prev.first_col();
            matches
                .iter()
                .position(|m| {
                    m.file_idx == prev.file_idx
                        && m.hunk_idx == prev.hunk_idx
                        && m.row_in_hunk == prev.row_in_hunk
                        && m.first_col() == prev_col
                })
                .or_else(|| {
                    pick_initial_match(
                        &matches,
                        (prev.file_idx, prev.hunk_idx, prev.row_in_hunk),
                        direction,
                    )
                })
        } else {
            let cur_coord = self.document_coord_at_flat(self.row_idx);
            pick_initial_match(&matches, cur_coord, direction)
        };
        if let Some(ref mut search) = self.search {
            search.matches = matches;
            search.active = active;
            search.phase = if scanning {
                // A refresh keeps the cursor where it is: no jump when done.
                SearchPhase::Scanning(ScanProgress::new(now, None, false))
            } else {
                SearchPhase::Idle
            };
            search.pending_jump = None;
        }
    }

    /// Poll pending search typing debounce timers and messages from the
    /// background unloaded-file search worker at `Instant::now()`.
    ///
    /// Returns `true` if visible search state changed so the event loop marks
    /// the frame dirty.
    pub fn poll_search_scan(&mut self) -> bool {
        self.poll_search_at(Instant::now())
    }

    /// Deterministic timestamped variant of [`Self::poll_search_scan`]: fires
    /// an expired typing debounce, stages background scan results, and
    /// commits them atomically on completion or on the settle gate's grace
    /// and cadence ticks.
    pub fn poll_search_at(&mut self, now: Instant) -> bool {
        let debounced = self.fire_search_debounce(now);
        let (msgs, disconnected) = self.drain_search_scan_msgs();
        let finished = self.stage_search_scan_msgs(msgs) || disconnected;
        if finished {
            return self.commit_finished_scan() || debounced;
        }
        self.tick_scan_gate(now) || debounced
    }

    /// Evaluate the query once the typing debounce deadline has passed.
    fn fire_search_debounce(&mut self, now: Instant) -> bool {
        let due = self.search.as_ref().and_then(|search| match search.phase {
            SearchPhase::Debouncing { deadline } if now >= deadline => {
                Some((search.query().to_string(), search.origin, search.direction))
            }
            _ => None,
        });
        let Some((query, origin, direction)) = due else {
            return false;
        };
        if let Some(search) = self.search.as_mut() {
            search.phase = SearchPhase::Idle;
        }
        if query.chars().count() < LIVE_SEARCH_MIN_CHARS {
            return false;
        }
        let target = self.evaluate_active_search(&query, origin.row_idx, direction, now);
        if self.is_search_scanning() {
            return false;
        }
        match target {
            Some(m) => self.jump_to_search_match(&m, false),
            None => self.restore_search_origin(origin),
        }
        true
    }

    /// Drain ready messages from the background scan worker.
    fn drain_search_scan_msgs(&mut self) -> (Vec<SearchScanMsg>, bool) {
        let mut msgs = Vec::new();
        let Some(rx) = self.search_scan_rx.as_ref() else {
            return (msgs, false);
        };
        loop {
            match rx.try_recv() {
                Ok(msg) => msgs.push(msg),
                Err(mpsc::TryRecvError::Empty) => return (msgs, false),
                Err(mpsc::TryRecvError::Disconnected) => return (msgs, true),
            }
        }
    }

    /// Buffer scan results for the current generation; `true` once the
    /// worker reported `Done`.
    fn stage_search_scan_msgs(&mut self, msgs: Vec<SearchScanMsg>) -> bool {
        let active_gen = self.search_scan_gen;
        let mut finished = false;
        for msg in msgs {
            match msg {
                SearchScanMsg::FileMatches {
                    generation,
                    file_idx,
                    file_path,
                    matches,
                } => {
                    let current = self
                        .active_output()
                        .files
                        .get(file_idx)
                        .is_some_and(|f| f.path == file_path);
                    if generation != active_gen || !current || self.is_file_loaded(file_idx) {
                        continue;
                    }
                    if let Some(SearchState {
                        phase: SearchPhase::Scanning(progress),
                        ..
                    }) = self.search.as_mut()
                    {
                        progress.staged_unloaded.push((file_idx, matches));
                    }
                }
                SearchScanMsg::Done { generation } => finished |= generation == active_gen,
            }
        }
        finished
    }

    /// Commit everything staged by a finished scan and, when the scan owns
    /// the initial jump, select and reveal the best match exactly once.
    fn commit_finished_scan(&mut self) -> bool {
        self.search_scan_rx = None;
        let Some(search) = self.search.as_mut() else {
            return false;
        };
        let SearchPhase::Scanning(mut progress) = mem::take(&mut search.phase) else {
            return false;
        };
        progress.flush_into(search);
        if !progress.jump_on_done {
            let needs_active = search.active.is_none() && !search.matches.is_empty();
            if needs_active {
                let cur_coord = self.document_coord_at_flat(self.row_idx);
                if let Some(search) = self.search.as_mut() {
                    search.active =
                        pick_initial_match(&search.matches, cur_coord, search.direction);
                }
            }
            return true;
        }
        let (origin, direction, mode) = (search.origin, search.direction, search.mode);
        if search.matches.is_empty() {
            if mode == SearchMode::Prompt {
                self.restore_search_origin(origin);
            }
            return true;
        }
        let origin_coord = self.document_coord_at_flat(origin.row_idx);
        let target = self.search.as_mut().and_then(|search| {
            search.active = pick_initial_match(&search.matches, origin_coord, direction);
            search.active.and_then(|i| search.matches.get(i).cloned())
        });
        if let Some(m) = target {
            self.jump_to_search_match(&m, mode == SearchMode::Overlay);
        }
        true
    }

    /// Advance the settle gate: surface `scanning…` once the grace window
    /// ends and flush buffered matches at the calm cadence.
    fn tick_scan_gate(&mut self, now: Instant) -> bool {
        let Some(origin_row) = self.search.as_ref().map(|s| s.origin.row_idx) else {
            return false;
        };
        let origin_coord = self.document_coord_at_flat(origin_row);
        let Some(search) = self.search.as_mut() else {
            return false;
        };
        let tick = search.with_progress(|progress, search| {
            let tick = progress
                .gate
                .poll(now, !progress.staged_unloaded.is_empty());
            if tick != SettleTick::Wait {
                progress.flush_into(search);
            }
            tick
        });
        if tick.is_none_or(|t| t == SettleTick::Wait) {
            return false;
        }
        if search.active.is_none() && !search.matches.is_empty() {
            search.active = pick_initial_match(&search.matches, origin_coord, search.direction);
        }
        true
    }

    /// Upgrade preliminary unloaded search matches for `fi` to exact rendered
    /// matches once `fi` finishes loading, and complete any deferred search
    /// jump waiting on `fi`.
    pub(crate) fn on_file_loaded_for_search(&mut self, fi: usize) {
        let Some((query, evaluated, pending_for_fi)) = self.search.as_ref().map(|s| {
            let pending = s.pending_jump.as_ref().and_then(|pj| {
                let matches_fi = pj.file_idx == fi
                    || self
                        .active_output()
                        .files
                        .get(fi)
                        .is_some_and(|f| f.path == pj.file_path);
                matches_fi.then(|| pj.clone())
            });
            (s.query().to_string(), s.evaluated, pending)
        }) else {
            return;
        };
        if !evaluated || query.is_empty() {
            return;
        }

        let new_file_matches = self.collect_loaded_file_search_matches(fi, &query);
        let cur_coord = self.document_coord_at_flat(self.row_idx);
        let jump_target = if let Some(ref mut search) = self.search {
            let resolved_pending = splice_file_matches(
                search,
                fi,
                new_file_matches,
                pending_for_fi
                    .as_ref()
                    .map(|pj| (pj.old_line, pj.new_line, pj.first_col)),
            );
            if pending_for_fi.is_some() {
                search.pending_jump = None;
                if let Some(idx) = resolved_pending {
                    search.active = Some(idx);
                    search.matches.get(idx).cloned()
                } else {
                    None
                }
            } else {
                if search.active.is_none() && !search.matches.is_empty() {
                    search.active =
                        pick_initial_match(&search.matches, cur_coord, search.direction);
                }
                None
            }
        } else {
            None
        };

        if let Some(m) = jump_target {
            self.jump_to_search_match(&m, false);
        }
    }

    /// Mark existing search matches for `fi` as unloaded when `fi` is collapsed
    /// and its rendered memory is released.
    pub(crate) fn on_file_collapsed_for_search(&mut self, fi: usize) {
        if let Some(ref mut search) = self.search {
            for m in &mut search.matches {
                if m.file_idx == fi {
                    m.is_unloaded = true;
                }
            }
            if search
                .pending_jump
                .as_ref()
                .is_some_and(|pj| pj.file_idx == fi)
            {
                search.pending_jump = None;
            }
        }
    }

    /// Incorporate a newly streamed file arriving via `append_file` into an
    /// already-evaluated search session.
    pub(crate) fn on_streamed_file_arrived_for_search(&mut self, fi: usize) {
        if !self.search.as_ref().is_some_and(|s| s.evaluated) {
            return;
        }
        if self.is_file_loaded(fi) {
            self.on_file_loaded_for_search(fi);
        } else {
            self.refresh_search_matches();
        }
    }

    /// Return `(vis_start, vis_end, is_active)` highlight ranges for a single
    /// rendered row and side in $O(\log M)$ time.
    #[must_use]
    pub fn search_highlights_for_row(
        &self,
        file_idx: usize,
        hunk_idx: usize,
        row_in_hunk: usize,
        side: SearchSide,
    ) -> Vec<(usize, usize, bool)> {
        let Some(ref search) = self.search else {
            return Vec::new();
        };
        if !search.evaluated || search.matches.is_empty() {
            return Vec::new();
        }
        let key = (file_idx, hunk_idx, row_in_hunk);
        let start = search
            .matches
            .partition_point(|m| (m.file_idx, m.hunk_idx, m.row_in_hunk) < key);
        let mut out = Vec::new();
        for (idx, m) in search.matches.iter().enumerate().skip(start) {
            if (m.file_idx, m.hunk_idx, m.row_in_hunk) != key {
                break;
            }
            if m.side == side && !m.is_unloaded {
                let is_active = search.active == Some(idx);
                for &(vs, ve) in &m.pieces {
                    out.push((vs, ve, is_active));
                }
            }
        }
        out
    }

    fn on_search_query_modified(&mut self) {
        let Some((query, direction, origin)) = self
            .search
            .as_ref()
            .map(|s| (s.query().to_string(), s.direction, s.origin))
        else {
            return;
        };

        if query.chars().count() < LIVE_SEARCH_MIN_CHARS {
            self.cancel_search_scan();
            if let Some(ref mut search) = self.search {
                search.reset_matches();
                search.evaluated = false;
            }
            self.restore_search_origin(origin);
            return;
        }

        if self.on_demand_tx.is_some() {
            // Interactive async mode: debounce evaluation while the user is
            // still typing so prompt echo is instant and the viewport stays
            // calm until typing pauses (or `Enter` flushes immediately).
            self.cancel_search_scan();
            if let Some(ref mut search) = self.search {
                search.pending_jump = None;
                search.phase = SearchPhase::Debouncing {
                    deadline: Instant::now() + SEARCH_INPUT_DEBOUNCE,
                };
            }
            return;
        }

        let target = self.evaluate_active_search(&query, origin.row_idx, direction, Instant::now());
        if let Some(m) = target {
            self.jump_to_search_match(&m, false);
        } else if !self.is_search_scanning() {
            self.restore_search_origin(origin);
        }
    }

    fn evaluate_active_search(
        &mut self,
        query: &str,
        origin_row: usize,
        direction: SearchDirection,
        now: Instant,
    ) -> Option<SearchMatch> {
        self.cancel_search_scan();
        let (matches, scanning) = self.scan_matches_and_spawn_unloaded(query);
        if scanning {
            if let Some(ref mut search) = self.search {
                search.evaluated = true;
                search.pending_jump = None;
                search.phase = SearchPhase::Scanning(ScanProgress::new(now, Some(matches), true));
            }
            return None;
        }
        let origin_coord = self.document_coord_at_flat(origin_row);
        let active = pick_initial_match(&matches, origin_coord, direction);
        let target = active.and_then(|i| matches.get(i).cloned());
        if let Some(ref mut search) = self.search {
            search.matches = matches;
            search.active = active;
            search.evaluated = true;
            search.phase = SearchPhase::Idle;
            search.pending_jump = None;
        }
        target
    }

    fn scan_matches_and_spawn_unloaded(&mut self, query: &str) -> (Vec<SearchMatch>, bool) {
        let mut matches = self.collect_loaded_search_matches(query);
        let unloaded: Vec<(usize, PathBuf, RawFileSource)> = self
            .active_output()
            .files
            .iter()
            .enumerate()
            .filter_map(|(fi, f)| {
                if !f.is_loaded() && !f.is_binary {
                    f.raw_source
                        .as_ref()
                        .map(|src| (fi, f.path.clone(), src.clone()))
                } else {
                    None
                }
            })
            .collect();

        if unloaded.is_empty() {
            return (matches, false);
        }

        let side_by_side = self.is_side_by_side();
        let raw_diff = self.raw_diff;
        let context = diffuse_core::ENGINE_CONTEXT;
        let (repo_root, compare) = match self.spec.git_subject() {
            Some((root, compare)) => (Some(root.to_path_buf()), Some(compare.clone())),
            None => (None, None),
        };

        if self.on_demand_tx.is_some() {
            self.search_scan_gen = self.search_scan_gen.wrapping_add(1);
            let generation = self.search_scan_gen;
            let cancel = Arc::new(AtomicBool::new(false));
            self.search_scan_cancel = Arc::clone(&cancel);
            let (tx, rx) = mpsc::channel();
            self.search_scan_rx = Some(rx);
            let query_owned = query.to_string();

            thread::spawn(move || {
                let path_map: HashMap<usize, PathBuf> =
                    unloaded.iter().map(|(fi, p, _)| (*fi, p.clone())).collect();
                let sources: Vec<(usize, RawFileSource)> =
                    unloaded.into_iter().map(|(fi, _, src)| (fi, src)).collect();

                diffuse_core::pipeline::scan_raw_diff_sources(
                    &sources,
                    repo_root.as_deref(),
                    compare.as_ref(),
                    context,
                    &cancel,
                    &|fi, diff_file| {
                        if cancel.load(Ordering::Relaxed) {
                            return;
                        }
                        let file_matches = collect_raw_diff_file_matches(
                            fi,
                            &diff_file,
                            &query_owned,
                            side_by_side,
                            raw_diff,
                        );
                        if !file_matches.is_empty()
                            && !cancel.load(Ordering::Relaxed)
                            && let Some(file_path) = path_map.get(&fi).cloned()
                        {
                            let _ = tx.send(SearchScanMsg::FileMatches {
                                generation,
                                file_idx: fi,
                                file_path,
                                matches: file_matches,
                            });
                        }
                    },
                );
                if !cancel.load(Ordering::Relaxed) {
                    let _ = tx.send(SearchScanMsg::Done { generation });
                }
            });

            (matches, true)
        } else {
            let sources: Vec<(usize, RawFileSource)> =
                unloaded.into_iter().map(|(fi, _, src)| (fi, src)).collect();
            let cancel = AtomicBool::new(false);
            let collected = Mutex::new(Vec::<SearchMatch>::new());
            diffuse_core::pipeline::scan_raw_diff_sources(
                &sources,
                repo_root.as_deref(),
                compare.as_ref(),
                context,
                &cancel,
                &|fi, diff_file| {
                    let file_matches = collect_raw_diff_file_matches(
                        fi,
                        &diff_file,
                        query,
                        side_by_side,
                        raw_diff,
                    );
                    if !file_matches.is_empty()
                        && let Ok(mut guard) = collected.lock()
                    {
                        guard.extend(file_matches);
                    }
                },
            );
            if let Ok(extra) = collected.into_inner() {
                matches.extend(extra);
                matches.sort_by_key(|m| (m.file_idx, m.hunk_idx, m.row_in_hunk, m.first_col()));
            }
            (matches, false)
        }
    }

    fn step_search_match(&mut self, forward_in_direction: bool) {
        let target = {
            let Some(ref mut search) = self.search else {
                return;
            };
            if search.matches.is_empty() {
                return;
            }
            let len = search.matches.len();
            let step_down = match search.direction {
                SearchDirection::Forward => forward_in_direction,
                SearchDirection::Backward => !forward_in_direction,
            };
            let next_idx = match search.active {
                Some(cur) if step_down => (cur + 1) % len,
                Some(cur) => (cur + len - 1) % len,
                None if step_down => 0,
                None => len - 1,
            };
            search.active = Some(next_idx);
            search.cancel_jump_on_done();
            search.matches[next_idx].clone()
        };

        self.jump_to_search_match(&target, true);
    }

    fn restore_search_origin(&mut self, origin: SearchOrigin) {
        if self.flat.is_empty() {
            self.row_idx = 0;
            self.vis_line = 0;
            self.scroll = 0;
            return;
        }
        self.row_idx = origin.row_idx.min(self.flat.len() - 1);
        self.vis_line = origin.vis_line;
        self.scroll = origin.scroll;
    }

    fn document_coord_at_flat(&self, flat_idx: usize) -> (usize, usize, usize) {
        let Some(item) = self.flat.get(flat_idx) else {
            return (0, 0, 0);
        };
        match item.kind {
            FlatRowKind::FileHeader => (item.file_idx, 0, 0),
            FlatRowKind::HunkDivider { hunk_idx } => (item.file_idx, hunk_idx, 0),
            FlatRowKind::DiffRow {
                hunk_idx, row_idx, ..
            }
            | FlatRowKind::ExpandedMod {
                hunk_idx, row_idx, ..
            } => (item.file_idx, hunk_idx, row_idx),
            FlatRowKind::BottomGapDivider { .. } => (item.file_idx, usize::MAX, usize::MAX),
        }
    }

    fn collect_loaded_search_matches(&self, query: &str) -> Vec<SearchMatch> {
        if query.is_empty() || self.active_output().files.is_empty() {
            return Vec::new();
        }
        // Build an uncollapsed flat sequence only when at least one file is
        // collapsed; otherwise scan `self.flat` directly with zero extra
        // allocation.
        let owned_flat: Vec<FlatRow>;
        let rows_to_scan: &[FlatRow] = if self.collapsed_files.is_empty() {
            &self.flat
        } else {
            let empty_collapsed = HashSet::new();
            owned_flat = if self.raw_diff {
                Self::build_raw_flat(self.active_output(), &empty_collapsed).0
            } else if !self.allows_mod_expansion() {
                let empty_mods = HashSet::new();
                Self::build_flat(self.active_output(), &empty_collapsed, &empty_mods)
            } else {
                Self::build_flat(self.active_output(), &empty_collapsed, &self.expanded_mods)
            };
            &owned_flat
        };

        self.scan_flat_rows_for_matches(rows_to_scan, query)
    }

    fn collect_loaded_file_search_matches(&self, fi: usize, query: &str) -> Vec<SearchMatch> {
        if query.is_empty() || fi >= self.active_output().files.len() || !self.is_file_loaded(fi) {
            return Vec::new();
        }
        if !self.collapsed_files.contains(&fi) {
            let start = self.flat.partition_point(|r| r.file_idx < fi);
            let end = self.flat.partition_point(|r| r.file_idx <= fi);
            return self.scan_flat_rows_for_matches(&self.flat[start..end], query);
        }
        let empty_collapsed = HashSet::new();
        let all = if self.raw_diff {
            Self::build_raw_flat(self.active_output(), &empty_collapsed).0
        } else if !self.allows_mod_expansion() {
            let empty_mods = HashSet::new();
            Self::build_flat(self.active_output(), &empty_collapsed, &empty_mods)
        } else {
            Self::build_flat(self.active_output(), &empty_collapsed, &self.expanded_mods)
        };
        let start = all.partition_point(|r| r.file_idx < fi);
        let end = all.partition_point(|r| r.file_idx <= fi);
        self.scan_flat_rows_for_matches(&all[start..end], query)
    }

    fn scan_flat_rows_for_matches(
        &self,
        rows_to_scan: &[FlatRow],
        query: &str,
    ) -> Vec<SearchMatch> {
        let side_by_side = self.is_side_by_side();
        let mut matches = Vec::new();

        for item in rows_to_scan {
            let Some(row) = Self::row_from_output(self.active_output(), self.raw_diff, item) else {
                continue;
            };
            match item.kind {
                FlatRowKind::DiffRow {
                    hunk_idx, row_idx, ..
                } => {
                    if side_by_side {
                        if is_left_active(row.kind, row.mov_side) {
                            let text = row.old_text();
                            for (vis_start, vis_end) in find_smart_case_vis_ranges(&text, query) {
                                matches.push(SearchMatch {
                                    file_idx: item.file_idx,
                                    hunk_idx,
                                    row_in_hunk: row_idx,
                                    side: SearchSide::Old,
                                    pieces: vec![(vis_start, vis_end)],
                                    old_line: row.old_line,
                                    new_line: row.new_line,
                                    is_unloaded: false,
                                });
                            }
                        }
                        if is_right_active(row.kind, row.mov_side) {
                            let text = row.new_text();
                            for (vis_start, vis_end) in find_smart_case_vis_ranges(&text, query) {
                                matches.push(SearchMatch {
                                    file_idx: item.file_idx,
                                    hunk_idx,
                                    row_in_hunk: row_idx,
                                    side: SearchSide::New,
                                    pieces: vec![(vis_start, vis_end)],
                                    old_line: row.old_line,
                                    new_line: row.new_line,
                                    is_unloaded: false,
                                });
                            }
                        }
                    } else {
                        for pieces in collect_unified_row_matches(row, self.raw_diff, query) {
                            matches.push(SearchMatch {
                                file_idx: item.file_idx,
                                hunk_idx,
                                row_in_hunk: row_idx,
                                side: SearchSide::Unified,
                                pieces,
                                old_line: row.old_line,
                                new_line: row.new_line,
                                is_unloaded: false,
                            });
                        }
                    }
                }
                FlatRowKind::ExpandedMod {
                    hunk_idx,
                    row_idx,
                    side,
                    ..
                } => {
                    let (text, search_side) = match side {
                        ModSide::Del => (row.old_text(), SearchSide::Old),
                        ModSide::Add => (row.new_text(), SearchSide::New),
                    };
                    for (vis_start, vis_end) in find_smart_case_vis_ranges(&text, query) {
                        matches.push(SearchMatch {
                            file_idx: item.file_idx,
                            hunk_idx,
                            row_in_hunk: row_idx,
                            side: search_side,
                            pieces: vec![(vis_start, vis_end)],
                            old_line: row.old_line,
                            new_line: row.new_line,
                            is_unloaded: false,
                        });
                    }
                }
                _ => {}
            }
        }
        matches
    }

    fn jump_to_search_match(&mut self, m: &SearchMatch, allow_load: bool) {
        if !self.is_file_loaded(m.file_idx) {
            if !allow_load {
                // During live prompt typing, scroll to the collapsed file's
                // header without triggering full-pipeline rendering on
                // intermediate query prefixes.
                if let Some(header_flat) = self
                    .flat
                    .iter()
                    .position(|r| r.file_idx == m.file_idx && r.is_file_header())
                {
                    self.jump_to_row_centered(header_flat);
                }
                return;
            }
            if let Some(file_path) = self
                .active_output()
                .files
                .get(m.file_idx)
                .map(|f| f.path.clone())
                && let Some(ref mut search) = self.search
            {
                search.pending_jump = Some(PendingSearchJump {
                    file_idx: m.file_idx,
                    file_path,
                    old_line: m.old_line,
                    new_line: m.new_line,
                    first_col: m.first_col(),
                });
            }
            if self.collapsed_files.remove(&m.file_idx) {
                self.rebuild_flat_preserving_cursor(m.file_idx);
                self.recalculate_line_num_width();
            }
            if let Some(header_flat) = self
                .flat
                .iter()
                .position(|r| r.file_idx == m.file_idx && r.is_file_header())
            {
                self.jump_to_row_centered(header_flat);
            }
            self.request_file_load(m.file_idx);
            return;
        }

        self.clear_pending_search_jump();

        // Auto-expand collapsed (already-loaded) file before resolving flat
        // index.
        if self.collapsed_files.remove(&m.file_idx) {
            self.rebuild_flat_preserving_cursor(m.file_idx);
            self.recalculate_line_num_width();
        }

        let target_flat = self.flat.iter().position(|item| {
            if item.file_idx != m.file_idx {
                return false;
            }
            match item.kind {
                FlatRowKind::DiffRow {
                    hunk_idx, row_idx, ..
                } => hunk_idx == m.hunk_idx && row_idx == m.row_in_hunk,
                FlatRowKind::ExpandedMod {
                    hunk_idx,
                    row_idx,
                    side,
                    ..
                } => {
                    hunk_idx == m.hunk_idx
                        && row_idx == m.row_in_hunk
                        && matches!(
                            (side, m.side),
                            (ModSide::Del, SearchSide::Old) | (ModSide::Add, SearchSide::New)
                        )
                }
                _ => false,
            }
        });

        let Some(flat_idx) = target_flat else {
            return;
        };

        self.jump_to_row_centered(flat_idx);
    }
}

/// Scan a lightweight parsed [`DiffFile`] (unloaded collapsed file) for
/// smart-case literal matches without running syntax highlighting or LCS
/// alignment.
fn collect_raw_diff_file_matches(
    file_idx: usize,
    diff_file: &DiffFile,
    query: &str,
    side_by_side: bool,
    raw_diff: bool,
) -> Vec<SearchMatch> {
    if query.is_empty() || diff_file.is_binary {
        return Vec::new();
    }
    let split = side_by_side && !raw_diff;
    let mut out = Vec::new();
    for (hunk_idx, hunk) in diff_file.hunks.iter().enumerate() {
        for (row_in_hunk, row) in hunk.rows.iter().enumerate() {
            match row {
                Row::Ctx { line, .. } => {
                    let hits = find_smart_case_vis_ranges(&line.text, query);
                    for (vs, ve) in hits {
                        if split {
                            out.push(SearchMatch {
                                file_idx,
                                hunk_idx,
                                row_in_hunk,
                                side: SearchSide::Old,
                                pieces: vec![(vs, ve)],
                                old_line: Some(line.old_pos),
                                new_line: Some(line.new_pos),
                                is_unloaded: true,
                            });
                            out.push(SearchMatch {
                                file_idx,
                                hunk_idx,
                                row_in_hunk,
                                side: SearchSide::New,
                                pieces: vec![(vs, ve)],
                                old_line: Some(line.old_pos),
                                new_line: Some(line.new_pos),
                                is_unloaded: true,
                            });
                        } else {
                            out.push(SearchMatch {
                                file_idx,
                                hunk_idx,
                                row_in_hunk,
                                side: SearchSide::Unified,
                                pieces: vec![(vs, ve)],
                                old_line: Some(line.old_pos),
                                new_line: Some(line.new_pos),
                                is_unloaded: true,
                            });
                        }
                    }
                }
                Row::Del { line, .. } | Row::MovSrc { line, .. } => {
                    let side = if split {
                        SearchSide::Old
                    } else {
                        SearchSide::Unified
                    };
                    for (vs, ve) in find_smart_case_vis_ranges(&line.text, query) {
                        out.push(SearchMatch {
                            file_idx,
                            hunk_idx,
                            row_in_hunk,
                            side,
                            pieces: vec![(vs, ve)],
                            old_line: Some(line.num),
                            new_line: None,
                            is_unloaded: true,
                        });
                    }
                }
                Row::Add { line, .. } | Row::MovTgt { line, .. } => {
                    let side = if split {
                        SearchSide::New
                    } else {
                        SearchSide::Unified
                    };
                    for (vs, ve) in find_smart_case_vis_ranges(&line.text, query) {
                        out.push(SearchMatch {
                            file_idx,
                            hunk_idx,
                            row_in_hunk,
                            side,
                            pieces: vec![(vs, ve)],
                            old_line: None,
                            new_line: Some(line.num),
                            is_unloaded: true,
                        });
                    }
                }
                Row::Mod {
                    old_line, new_line, ..
                } => {
                    let old_side = if split {
                        SearchSide::Old
                    } else {
                        SearchSide::Unified
                    };
                    for (vs, ve) in find_smart_case_vis_ranges(&old_line.text, query) {
                        out.push(SearchMatch {
                            file_idx,
                            hunk_idx,
                            row_in_hunk,
                            side: old_side,
                            pieces: vec![(vs, ve)],
                            old_line: Some(old_line.num),
                            new_line: Some(new_line.num),
                            is_unloaded: true,
                        });
                    }
                    let new_side = if split {
                        SearchSide::New
                    } else {
                        SearchSide::Unified
                    };
                    for (vs, ve) in find_smart_case_vis_ranges(&new_line.text, query) {
                        out.push(SearchMatch {
                            file_idx,
                            hunk_idx,
                            row_in_hunk,
                            side: new_side,
                            pieces: vec![(vs, ve)],
                            old_line: Some(old_line.num),
                            new_line: Some(new_line.num),
                            is_unloaded: true,
                        });
                    }
                }
                Row::Sep(_) => {}
            }
        }
    }
    out
}

/// Replace all matches belonging to `file_idx` in `search.matches` while
/// preserving document order and adjusting `search.active`.
///
/// When `target_hint` (`(old_line, new_line, first_col)`) is provided, returns
/// the index in `search.matches` best matching that line coordinate inside
/// `file_idx`.
fn splice_file_matches(
    search: &mut SearchState,
    file_idx: usize,
    new_matches: Vec<SearchMatch>,
    target_hint: Option<(Option<u32>, Option<u32>, usize)>,
) -> Option<usize> {
    let start = search.matches.partition_point(|m| m.file_idx < file_idx);
    let end = search.matches.partition_point(|m| m.file_idx <= file_idx);
    let old_len = end - start;
    let new_len = new_matches.len();

    let prev_active_in_file = search.active.and_then(|idx| {
        if idx >= start && idx < end {
            let m = &search.matches[idx];
            Some((m.old_line, m.new_line, m.first_col()))
        } else {
            None
        }
    });

    search.matches.splice(start..end, new_matches);

    let find_in_file = |hint: (Option<u32>, Option<u32>, usize)| -> Option<usize> {
        if new_len == 0 {
            return None;
        }
        let slice = &search.matches[start..start + new_len];
        let (old_l, new_l, col) = hint;
        // 1. Exact line pair + closest column.
        let rel = slice
            .iter()
            .enumerate()
            .filter(|(_, m)| {
                (old_l.is_some() && m.old_line == old_l) || (new_l.is_some() && m.new_line == new_l)
            })
            .min_by_key(|(_, m)| {
                let exact_both = u8::from(!(m.old_line == old_l && m.new_line == new_l));
                let col_dist = m.first_col().abs_diff(col);
                (exact_both, col_dist)
            })
            .map(|(i, _)| i)
            .unwrap_or(0);
        Some(start + rel)
    };

    if let Some(active) = search.active {
        if active >= end {
            search.active = Some(active - old_len + new_len);
        } else if active >= start {
            search.active = prev_active_in_file.and_then(find_in_file).or_else(|| {
                search
                    .matches
                    .len()
                    .checked_sub(1)
                    .map(|last| start.min(last))
            });
        }
    }

    target_hint.and_then(find_in_file)
}

fn pick_initial_match(
    matches: &[SearchMatch],
    origin_coord: (usize, usize, usize),
    direction: SearchDirection,
) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    match direction {
        SearchDirection::Forward => {
            let pos =
                matches.partition_point(|m| (m.file_idx, m.hunk_idx, m.row_in_hunk) < origin_coord);
            Some(if pos < matches.len() { pos } else { 0 })
        }
        SearchDirection::Backward => {
            let pos = matches
                .partition_point(|m| (m.file_idx, m.hunk_idx, m.row_in_hunk) <= origin_coord);
            Some(if pos > 0 { pos - 1 } else { matches.len() - 1 })
        }
    }
}

#[cfg(test)]
mod tests;
