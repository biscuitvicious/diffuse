//! Vim/less-style find-all search state, smart-case matching, and match
//! navigation.

use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

use crossterm::event::KeyEvent;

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

use super::AppState;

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
    /// `true` while a background worker is scanning unloaded collapsed files
    /// for the current query.
    pub scanning: bool,
    /// Deferred jump waiting for an unloaded file to finish async loading.
    pub pending_jump: Option<PendingSearchJump>,
    /// Whether the user has manually stepped with `n`/`p` since the current
    /// query was evaluated (prevents late background matches from overriding
    /// an explicit manual step).
    pub user_stepped: bool,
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
            scanning: false,
            pending_jump: None,
            user_stepped: false,
        }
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
        self.search.as_ref().is_some_and(|s| s.scanning)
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
        self.cancel_search_scan();
        let existing_query = self
            .search
            .as_ref()
            .map(|s| s.query().to_string())
            .unwrap_or_default();
        let origin = SearchOrigin {
            row_idx: self.row_idx,
            vis_line: self.vis_line,
            scroll: self.scroll,
        };
        let state = SearchState::new_prompt(direction, &existing_query, origin);
        self.search = Some(state);
        if !existing_query.is_empty() && existing_query.chars().count() >= LIVE_SEARCH_MIN_CHARS {
            self.evaluate_active_search(&existing_query, origin.row_idx, direction);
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
            let Some(ref search) = self.search else {
                return;
            };
            (!search.evaluated, search.direction, search.origin.row_idx)
        };

        if needs_eval {
            self.evaluate_active_search(&query, origin_row, direction);
        }

        let target = if let Some(ref mut search) = self.search {
            search.mode = SearchMode::Overlay;
            search.active.and_then(|i| search.matches.get(i).cloned())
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
            search.scanning = scanning;
            search.pending_jump = None;
        }
    }

    /// Poll messages from the background unloaded-file search worker.
    ///
    /// Returns `true` if any matches arrived or the scan finished so the event
    /// loop marks the frame dirty.
    pub fn poll_search_scan(&mut self) -> bool {
        let mut msgs = Vec::new();
        let mut disconnected = false;
        if let Some(ref rx) = self.search_scan_rx {
            loop {
                match rx.try_recv() {
                    Ok(msg) => msgs.push(msg),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        if msgs.is_empty() && !disconnected {
            return false;
        }

        let active_gen = self.search_scan_gen;
        let mut changed = false;
        let mut received_matches = false;
        let mut finished = disconnected;

        for msg in msgs {
            match msg {
                SearchScanMsg::FileMatches {
                    generation,
                    file_idx,
                    file_path,
                    matches,
                } => {
                    if generation != active_gen {
                        continue;
                    }
                    if !self
                        .output
                        .files
                        .get(file_idx)
                        .is_some_and(|f| f.path == file_path)
                    {
                        continue;
                    }
                    // If the file loaded on the main thread before this worker
                    // message arrived, its exact loaded matches are already
                    // spliced in — keep those instead of raw preliminary hits.
                    if self.is_file_loaded(file_idx) {
                        continue;
                    }
                    if let Some(ref mut search) = self.search {
                        splice_file_matches(search, file_idx, matches, None);
                        changed = true;
                        received_matches = true;
                    }
                }
                SearchScanMsg::Done { generation } => {
                    if generation == active_gen {
                        finished = true;
                    }
                }
            }
        }

        if finished {
            self.search_scan_rx = None;
            if let Some(ref mut search) = self.search
                && search.scanning
            {
                search.scanning = false;
                changed = true;
            }
        }

        // While the user has not manually stepped (`n`/`p`), re-evaluate the
        // initial match from `origin_coord` whenever new background matches
        // arrive so a closer match in an unloaded file supersedes a temporary
        // wrap-around or farther hit (or fills an initially empty result set).
        if received_matches {
            let pick = self.search.as_ref().and_then(|s| {
                if !s.user_stepped && !s.matches.is_empty() {
                    Some((s.origin.row_idx, s.direction, s.mode, s.active))
                } else {
                    None
                }
            });
            if let Some((origin_row, direction, mode, prev_active)) = pick {
                let origin_coord = self.document_coord_at_flat(origin_row);
                let target = if let Some(ref mut search) = self.search {
                    let next_active = pick_initial_match(&search.matches, origin_coord, direction);
                    if next_active != prev_active {
                        search.active = next_active;
                        next_active.and_then(|i| search.matches.get(i).cloned())
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(m) = target {
                    let allow_load = mode == SearchMode::Overlay;
                    self.jump_to_search_match(&m, allow_load);
                    changed = true;
                }
            }
        }
        changed
    }

    /// Upgrade preliminary unloaded search matches for `fi` to exact rendered
    /// matches once `fi` finishes loading, and complete any deferred search
    /// jump waiting on `fi`.
    pub(crate) fn on_file_loaded_for_search(&mut self, fi: usize) {
        let Some((query, evaluated, pending_for_fi)) = self.search.as_ref().map(|s| {
            let pending = s.pending_jump.as_ref().and_then(|pj| {
                let matches_fi = pj.file_idx == fi
                    || self
                        .output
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
                search.matches.clear();
                search.active = None;
                search.evaluated = false;
                search.scanning = false;
                search.pending_jump = None;
            }
            self.restore_search_origin(origin);
            return;
        }

        let target = self.evaluate_active_search(&query, origin.row_idx, direction);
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
    ) -> Option<SearchMatch> {
        self.cancel_search_scan();
        let (matches, scanning) = self.scan_matches_and_spawn_unloaded(query);
        let origin_coord = self.document_coord_at_flat(origin_row);
        let active = pick_initial_match(&matches, origin_coord, direction);
        let target = active.and_then(|i| matches.get(i).cloned());
        if let Some(ref mut search) = self.search {
            search.matches = matches;
            search.active = active;
            search.evaluated = true;
            search.scanning = scanning;
            search.pending_jump = None;
            search.user_stepped = false;
        }
        target
    }

    fn scan_matches_and_spawn_unloaded(&mut self, query: &str) -> (Vec<SearchMatch>, bool) {
        let mut matches = self.collect_loaded_search_matches(query);
        let unloaded: Vec<(usize, PathBuf, RawFileSource)> = self
            .output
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
        let (repo_root, git_revs) = match self.spec.git_subject() {
            Some((root, compare)) => (Some(root.to_path_buf()), compare.raw_args()),
            None => (None, Vec::new()),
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
                let path_map: std::collections::HashMap<usize, PathBuf> =
                    unloaded.iter().map(|(fi, p, _)| (*fi, p.clone())).collect();
                let sources: Vec<(usize, RawFileSource)> =
                    unloaded.into_iter().map(|(fi, _, src)| (fi, src)).collect();

                diffuse_core::pipeline::scan_raw_diff_sources(
                    &sources,
                    repo_root.as_deref(),
                    &git_revs,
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
            let collected = std::sync::Mutex::new(Vec::<SearchMatch>::new());
            diffuse_core::pipeline::scan_raw_diff_sources(
                &sources,
                repo_root.as_deref(),
                &git_revs,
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
            search.user_stepped = true;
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
        if query.is_empty() || self.output.files.is_empty() {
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
                Self::build_raw_flat(&self.output, &empty_collapsed).0
            } else if self.side_by_side {
                let empty_mods = HashSet::new();
                Self::build_flat(&self.output, &empty_collapsed, &empty_mods)
            } else {
                Self::build_flat(&self.output, &empty_collapsed, &self.expanded_mods)
            };
            &owned_flat
        };

        self.scan_flat_rows_for_matches(rows_to_scan, query)
    }

    fn collect_loaded_file_search_matches(&self, fi: usize, query: &str) -> Vec<SearchMatch> {
        if query.is_empty() || fi >= self.output.files.len() || !self.is_file_loaded(fi) {
            return Vec::new();
        }
        if !self.collapsed_files.contains(&fi) {
            let start = self.flat.partition_point(|r| r.file_idx < fi);
            let end = self.flat.partition_point(|r| r.file_idx <= fi);
            return self.scan_flat_rows_for_matches(&self.flat[start..end], query);
        }
        let empty_collapsed = HashSet::new();
        let all = if self.raw_diff {
            Self::build_raw_flat(&self.output, &empty_collapsed).0
        } else if self.side_by_side {
            let empty_mods = HashSet::new();
            Self::build_flat(&self.output, &empty_collapsed, &empty_mods)
        } else {
            Self::build_flat(&self.output, &empty_collapsed, &self.expanded_mods)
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
            let Some(row) = Self::row_from_output(&self.output, self.raw_diff, item) else {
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
            if let Some(file_path) = self.output.files.get(m.file_idx).map(|f| f.path.clone())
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
                (!search.matches.is_empty()).then_some(start.min(search.matches.len() - 1))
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
mod tests {
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

    use super::*;
    use crate::{
        core::{PipelineOptions, pipeline::run_pipeline_full},
        event::handle_event,
        render::{DiffuseTheme, span::StyledSpan},
        view::{search_prompt_bar_line, span::overlay_search_highlights},
    };

    fn sample_state() -> AppState {
        let diff = "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,4 +1,5 @@
 fn alpha() {
-    let old_val = 1;
+    let new_val = 2;
+    let alpha_two = 3;
     return;
 }
";
        let out = run_pipeline_full(diff, None, None, PipelineOptions::default());
        AppState::new(
            out,
            "repo".into(),
            crate::app::temp_notes_path(),
            DiffuseTheme::dark(),
        )
    }

    #[test]
    fn test_find_smart_case_vis_ranges_tabs_unicode_and_non_overlapping() {
        assert!(find_smart_case_vis_ranges("", "abc").is_empty());
        assert!(find_smart_case_vis_ranges("abc", "").is_empty());

        // Non-overlapping occurrences.
        assert_eq!(
            find_smart_case_vis_ranges("aaaa", "aa"),
            vec![(0, 2), (2, 4)]
        );

        // Tab expansion (4 spaces) shifts visual start column.
        assert_eq!(find_smart_case_vis_ranges("\tfoo", "foo"), vec![(4, 7)]);

        // Smart-case: all-lowercase matches mixed-case Unicode; any uppercase
        // enforces case sensitivity.
        assert_eq!(
            find_smart_case_vis_ranges("日本 CAFÉ café", "café"),
            vec![(5, 9), (10, 14)]
        );
        assert_eq!(
            find_smart_case_vis_ranges("日本 CAFÉ café", "CAFÉ"),
            vec![(5, 9)]
        );
    }

    #[test]
    fn test_overlay_search_highlights_wrapping_and_unicode() {
        let theme = DiffuseTheme::dark();
        let p = &theme.palette.ui;

        // Fast path: no highlights or zero width returns input untouched.
        let spans = vec![StyledSpan::plain("  "), StyledSpan::plain("hello world")];
        assert_eq!(
            overlay_search_highlights(spans.clone(), 2, 11, 0, &[], &theme),
            spans
        );
        assert_eq!(
            overlay_search_highlights(spans.clone(), 2, 0, 0, &[(0, 5, true)], &theme),
            spans
        );

        // Wrapped segment starting at win_start=4 clips a match at [2..8) to
        // [0..4) in the body (absolute columns [2..6) after 2-col prefix).
        let seg = vec![StyledSpan::plain("  "), StyledSpan::plain("o world")];
        let out = overlay_search_highlights(seg, 2, 7, 4, &[(2, 8, true)], &theme);
        assert_eq!(out[0].text, "  ");
        assert_eq!(out[0].bg, None, "gutter must never be highlighted");
        assert_eq!(out[1].text, "o wo");
        assert_eq!(out[1].bg, Some(p.search_active_bg));
        assert_eq!(out[1].fg, Some(p.search_active_fg));
        assert!(out[1].bold);
        assert_eq!(out[2].text, "rld");
        assert_eq!(out[2].bg, None);

        // Wide CJK glyph + inactive match highlight.
        let cjk = vec![StyledSpan::plain("  "), StyledSpan::plain("日foo")];
        let out_cjk = overlay_search_highlights(cjk, 2, 5, 0, &[(2, 5, false)], &theme);
        assert_eq!(out_cjk[1].text, "日");
        assert_eq!(out_cjk[1].bg, None);
        assert_eq!(out_cjk[2].text, "foo");
        assert_eq!(out_cjk[2].bg, Some(p.search_match_bg));
        assert_eq!(out_cjk[2].fg, Some(p.search_match_fg));
    }

    #[test]
    fn test_search_prompt_readline_shortcuts_paste_empty_enter_and_backward_wrap() {
        let mut s = sample_state();
        let press = |st: &mut AppState, code: KeyCode, mods: KeyModifiers| {
            handle_event(st, Event::Key(KeyEvent::new(code, mods)));
        };

        // Open backward search (`?`), paste multi-line text -> newlines
        // stripped.
        press(&mut s, KeyCode::Char('?'), KeyModifiers::SHIFT);
        handle_event(&mut s, Event::Paste("one two\nthree\r".into()));
        assert_eq!(s.search.as_ref().unwrap().query(), "one twothree");

        // Ctrl+Backspace deletes word backward; Ctrl+Left + Ctrl+Delete deletes
        // word forward; Home/End/Alt+Left/Alt+Right navigate cursor.
        press(&mut s, KeyCode::Backspace, KeyModifiers::CONTROL);
        assert_eq!(s.search.as_ref().unwrap().query(), "one ");
        press(&mut s, KeyCode::Home, KeyModifiers::NONE);
        assert_eq!(s.search.as_ref().unwrap().cursor_col(), 0);
        press(&mut s, KeyCode::Delete, KeyModifiers::CONTROL);
        assert_eq!(s.search.as_ref().unwrap().query(), " ");
        press(&mut s, KeyCode::Char('u'), KeyModifiers::CONTROL);
        press(&mut s, KeyCode::Char('k'), KeyModifiers::CONTROL);
        assert_eq!(s.search.as_ref().unwrap().query(), "");

        // Enter on empty query cancels search.
        press(&mut s, KeyCode::Enter, KeyModifiers::NONE);
        assert!(s.search.is_none());

        // Backward search for "alpha" -> `n` steps backward (wrapping), `N`/`p`
        // step forward.
        press(&mut s, KeyCode::Char('?'), KeyModifiers::NONE);
        handle_event(&mut s, Event::Paste("alpha".into()));
        press(&mut s, KeyCode::Enter, KeyModifiers::NONE);
        let total = s.search.as_ref().unwrap().matches.len();
        assert_eq!(total, 2);
        let first_idx = s.search.as_ref().unwrap().active.unwrap();
        press(&mut s, KeyCode::Char('n'), KeyModifiers::NONE);
        let after_n = s.search.as_ref().unwrap().active.unwrap();
        assert_eq!(after_n, (first_idx + total - 1) % total);
        press(&mut s, KeyCode::Char('N'), KeyModifiers::SHIFT);
        assert_eq!(s.search.as_ref().unwrap().active.unwrap(), first_idx);

        // Toggling word_diff and raw_diff refreshes search matches cleanly.
        press(&mut s, KeyCode::Char('w'), KeyModifiers::NONE);
        press(&mut s, KeyCode::Char('R'), KeyModifiers::SHIFT);
        assert!(s.search.as_ref().unwrap().evaluated);

        // Narrow search prompt bar horizontally scrolls around cursor without
        // panicking, and zero width returns empty line.
        let theme = DiffuseTheme::dark();
        assert!(
            search_prompt_bar_line(
                0,
                SearchDirection::Forward,
                "abc",
                1,
                None,
                0,
                false,
                false,
                &theme
            )
            .spans
            .is_empty()
        );
        let narrow = search_prompt_bar_line(
            12,
            SearchDirection::Forward,
            "very_long_search_query_text",
            27,
            Some(1),
            4,
            true,
            false,
            &theme,
        );
        assert_eq!(narrow.width(), 12);

        // Scanning indicator in prompt bar: `scanning…` when 0 matches, `1/4…`
        // when matches exist.
        let scanning_zero: String = search_prompt_bar_line(
            40,
            SearchDirection::Forward,
            "needle",
            6,
            None,
            0,
            true,
            true,
            &theme,
        )
        .spans
        .iter()
        .map(|sp| sp.content.as_ref())
        .collect();
        assert!(
            scanning_zero.contains("scanning…"),
            "0 matches while scanning must show scanning…, got {scanning_zero:?}"
        );
        let scanning_some: String = search_prompt_bar_line(
            40,
            SearchDirection::Forward,
            "needle",
            6,
            Some(1),
            4,
            true,
            true,
            &theme,
        )
        .spans
        .iter()
        .map(|sp| sp.content.as_ref())
        .collect();
        assert!(
            scanning_some.contains("1/4…"),
            "partial matches while scanning must show 1/4…, got {scanning_some:?}"
        );
    }

    #[test]
    fn test_unified_pre_post_projection_dedup_ordering_tabs_and_active_precedence() {
        use crate::core::merge::RunKind;

        let run = |kind: RunKind, text: &str| OutputRun {
            kind,
            text: text.into(),
            color: Default::default(),
            sgr: None,
        };

        // Tab-expanded runs: `\t` (4 cols) + `[+fo]` (4..6) + `[-bar]` (6..9) +
        // `o` (9..10).
        let row = OutputRow {
            kind: RowKind::Mod,
            old_line: Some(1),
            new_line: Some(1),
            runs: vec![
                run(RunKind::Ctx, "\t"),
                run(RunKind::Add, "fo"),
                run(RunKind::Del, "bar"),
                run(RunKind::Ctx, "o"),
            ],
            mov_side: None,
            wholesale: false,
            group: None,
        };
        assert_eq!(
            collect_unified_row_matches(&row, false, "foo"),
            vec![vec![(4, 6), (9, 10)]],
            "tab-prefixed post-image split match must project to (4..6) + (9..10)"
        );
        assert_eq!(
            collect_unified_row_matches(&row, false, "baro"),
            vec![vec![(6, 10)]],
            "adjacent pre-image runs must merge into a single unified piece"
        );
        assert!(collect_unified_row_matches(&row, false, "fobar").is_empty());

        // Shared Ctx match deduplicates to 1 hit, while distinct Old/New hits
        // on the same slot order strictly left-to-right.
        let shared_row = OutputRow {
            kind: RowKind::Mod,
            old_line: Some(1),
            new_line: Some(1),
            runs: vec![
                run(RunKind::Ctx, "let "),
                run(RunKind::Del, "old_x"),
                run(RunKind::Add, "new_x"),
                run(RunKind::Ctx, " = val;"),
            ],
            mov_side: None,
            wholesale: false,
            group: None,
        };
        assert_eq!(
            collect_unified_row_matches(&shared_row, false, "val"),
            vec![vec![(17, 20)]],
            "shared Ctx match must appear once, not duplicated for pre and post"
        );
        assert_eq!(
            collect_unified_row_matches(&shared_row, false, "_x"),
            vec![vec![(7, 9)], vec![(12, 14)]],
            "distinct pre/post matches on same slot must order left-to-right"
        );

        // Active match takes precedence over inactive match on overlapping Ctx
        // cells.
        let theme = DiffuseTheme::dark();
        let p = &theme.palette.ui;
        let seg = vec![StyledSpan::plain("  "), StyledSpan::plain("fobaro")];
        let out = overlay_search_highlights(
            seg,
            2,
            6,
            0,
            &[(2, 6, false), (0, 2, true), (5, 6, true)],
            &theme,
        );
        let last = out.last().expect("trailing 'o' span");
        assert_eq!(last.text, "o");
        assert_eq!(last.bg, Some(p.search_active_bg));
        assert!(last.bold);
    }

    #[test]
    fn test_git_backed_unloaded_search_async_cancellation_and_manual_expand() {
        use std::time::Duration;

        use crate::core::git::load_git_repo_with_notes;
        use diffuse_git::testing::{commit_files, init_repo};

        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let repo = init_repo(root).expect("init_repo");
        commit_files(
            &repo,
            "init",
            &[
                ("alpha.rs", "fn alpha() {\n    let a = 1;\n}\n"),
                ("beta.rs", "fn beta() {\n    let b = 1;\n}\n"),
                ("gamma.rs", "fn gamma_old() {}\n"),
            ],
        )
        .expect("commit_files");

        // Modify alpha.rs, modify beta.rs with a unique needle, delete
        // gamma.rs, and add an untracked file delta.rs with another unique
        // needle.
        std::fs::write(root.join("alpha.rs"), "fn alpha() {\n    let a = 2;\n}\n").unwrap();
        std::fs::write(
            root.join("beta.rs"),
            "fn beta() {\n    let unique_beta_needle = 99;\n}\n",
        )
        .unwrap();
        std::fs::remove_file(root.join("gamma.rs")).unwrap();
        std::fs::write(root.join("delta.rs"), "fn unique_untracked_needle() {}\n").unwrap();

        let loaded = load_git_repo_with_notes(root, &[], &[], false, 4, None, None, None)
            .expect("load git repo");
        let mut out = crate::core::pipeline::run_pipeline_full(
            &loaded.diff,
            Some(loaded.new_content),
            Some(loaded.old_content),
            crate::core::PipelineOptions::default(),
        );
        // Attach Git RawFileSource descriptors matching real streaming git
        // load.
        for f in &mut out.files {
            let st = match f.status {
                crate::core::parse::FileStatus::Untracked => "untracked",
                crate::core::parse::FileStatus::Deleted => "deleted",
                crate::core::parse::FileStatus::Added => "added",
                crate::core::parse::FileStatus::Renamed => "renamed",
                _ => "modified",
            };
            f.raw_source = Some(RawFileSource::Git {
                path: f.path.clone(),
                old_path: f.old_path.clone(),
                status: st.to_string(),
            });
        }

        let spec = crate::core::ReviewSpec::git(
            root.to_path_buf(),
            diffuse_git::GitCompare::Worktree,
            Vec::new(),
            None,
        );
        let mut state = AppState::from_spec(out, spec, DiffuseTheme::dark());
        state.enable_async_on_demand();

        let beta_fi = state
            .output
            .files
            .iter()
            .position(|f| f.path == std::path::Path::new("beta.rs"))
            .expect("beta.rs present");
        let delta_fi = state
            .output
            .files
            .iter()
            .position(|f| f.path == std::path::Path::new("delta.rs"))
            .expect("delta.rs present");

        // Collapse & unload beta.rs (delta.rs is untracked -> collapsed by
        // default; explicitly release its memory too so both are unloaded
        // stubs).
        state.toggle_file_collapse(beta_fi);
        state.output.files[delta_fi].release_rendered_memory();
        assert!(!state.is_file_loaded(beta_fi));
        assert!(!state.is_file_loaded(delta_fi));

        let wait_scan = |st: &mut AppState| {
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            while st.is_search_scanning() {
                st.poll_search_scan();
                assert!(
                    std::time::Instant::now() < deadline,
                    "background search scan timed out"
                );
                thread::sleep(Duration::from_millis(2));
            }
            st.poll_search_scan();
        };
        let wait_load = |st: &mut AppState, fi: usize| {
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            while !st.is_file_loaded(fi) {
                st.poll_on_demand();
                assert!(
                    std::time::Instant::now() < deadline,
                    "on-demand file load timed out for file {fi}"
                );
                thread::sleep(Duration::from_millis(2));
            }
        };

        let press = |st: &mut AppState, code: KeyCode, mods: KeyModifiers| {
            crate::event::handle_event(st, crossterm::event::Event::Key(KeyEvent::new(code, mods)));
        };

        // 1. Search for needle in unloaded modified git file beta.rs and press
        //    Enter immediately (even before scan finishes): async scan + lazy
        //    on-demand load must expand beta.rs and jump to the matched row.
        press(&mut state, KeyCode::Char('/'), KeyModifiers::NONE);
        for ch in "unique_beta_needle".chars() {
            press(&mut state, KeyCode::Char(ch), KeyModifiers::NONE);
        }
        press(&mut state, KeyCode::Enter, KeyModifiers::NONE);
        wait_scan(&mut state);
        wait_load(&mut state, beta_fi);
        assert_eq!(state.current_file_idx(), beta_fi);
        assert!(
            state
                .search
                .as_ref()
                .unwrap()
                .matches
                .iter()
                .all(|m| !m.is_unloaded),
            "loaded beta.rs matches must be upgraded from unloaded"
        );

        // 2. Search for needle in unloaded untracked file delta.rs, cancel with
        //    Esc -> stale scan must not leak matches.
        press(&mut state, KeyCode::Char('/'), KeyModifiers::NONE);
        press(&mut state, KeyCode::Char('u'), KeyModifiers::CONTROL);
        for ch in "unique_untracked_needle".chars() {
            press(&mut state, KeyCode::Char(ch), KeyModifiers::NONE);
        }
        wait_scan(&mut state);
        assert!(
            state
                .search
                .as_ref()
                .unwrap()
                .matches
                .iter()
                .any(|m| m.file_idx == delta_fi && m.is_unloaded),
            "background scan must find needle in unloaded untracked file"
        );
        // Confirm overlay, then manually move cursor away before delta.rs
        // finishes loading -> pending_jump cleared, manual expand still
        // upgrades unloaded matches cleanly.
        press(&mut state, KeyCode::Enter, KeyModifiers::NONE);
        press(&mut state, KeyCode::Up, KeyModifiers::NONE);
        assert!(
            state.search.as_ref().unwrap().pending_jump.is_none(),
            "manual navigation must clear pending_jump"
        );
        wait_load(&mut state, delta_fi);
        assert!(
            state
                .search
                .as_ref()
                .unwrap()
                .matches
                .iter()
                .any(|m| m.file_idx == delta_fi && !m.is_unloaded),
            "async load completion must upgrade unloaded matches even without pending_jump"
        );

        // Esc cancels overlay and any scan cleanly.
        press(&mut state, KeyCode::Esc, KeyModifiers::NONE);
        assert!(state.search.is_none());
    }
}
