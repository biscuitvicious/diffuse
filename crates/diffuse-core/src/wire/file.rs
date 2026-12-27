//! Output File Model & Rename Path Formatting.
//!
//! Encodes the primary per-file diff metadata, hunks, pre-classified context
//! runs, and display formatting for paths, modes, and sizes.

use std::{
    ops::Not,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use serde::{Deserialize, Serialize};

use super::{MovSide, OutputFence, OutputHunk, OutputNote, OutputRow, OutputRun, format_byte_size};
use crate::{
    counts::FileCounts,
    merge::RunKind,
    parse::{
        DiffFile, FileStatus, GroupId, RowKind, path_display, path_is_empty, serde_opt_path,
        serde_path,
    },
};

pub const NON_EXISTENT_SYMBOL: &str = "×";
pub const UNKNOWN_SYMBOL: &str = "?";
pub const ARROW_SYMBOL: &str = "➞";

/// Explicit load state of an [`OutputFile`], avoiding ambiguous heuristics
/// based on empty hunk vectors or zero change counts.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum FileLoadState {
    /// Diff rows and metadata are materialized in memory (may legitimately have
    /// zero hunks, e.g. binary files or metadata-only renames/mode changes).
    #[default]
    Loaded,
    /// Lightweight stub or memory-released collapsed entry awaiting on-demand
    /// rendering from `raw_source`.
    Unloaded,
}

/// The engine's complete, rendered output for a single changed file.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[derive(Default)]
pub struct OutputFile {
    #[serde(with = "serde_path")]
    pub path: PathBuf,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "serde_opt_path"
    )]
    pub old_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_mode: Option<String>,
    pub status: FileStatus,
    #[serde(default, skip_serializing_if = "Not::not")]
    pub is_binary: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_bytes: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_bytes: Option<usize>,
    pub new_line_count: usize,
    pub old_line_count: usize,
    #[serde(default, skip_serializing)]
    pub new_content: Vec<String>,
    #[serde(default, skip_serializing)]
    pub old_content: Vec<String>,
    pub hunks: Vec<OutputHunk>,
    #[serde(default, skip_serializing)]
    pub raw_hunks: Vec<OutputHunk>,
    pub counts: FileCounts,
    /// The fence regions (the wire's syntax-region spans — line 1-indexed).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fences: Vec<OutputFence>,
    /// The review notes attached to this file (with engine-classified markdown
    /// runs).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<OutputNote>,
    /// Pre-classified syntax token runs for all context/content lines of the
    /// file.
    #[serde(skip)]
    pub content_runs: Vec<Vec<OutputRun>>,
    /// Source descriptor for on-demand lazy rendering (internal engine use
    /// only).
    #[serde(default, skip_serializing)]
    pub raw_source: Option<RawFileSource>,
    /// Explicit load state (internal runtime tracking; omitted from wire JSON
    /// so serialized output remains byte-identical).
    #[serde(skip)]
    pub load_state: FileLoadState,
}

/// Source information to allow on-demand rendering of an `OutputFile`.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum RawFileSource {
    /// Can be re-loaded directly from git repository on demand.
    Git {
        #[serde(with = "serde_path")]
        path: PathBuf,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            with = "serde_opt_path"
        )]
        old_path: Option<PathBuf>,
        status: String,
    },
    /// In-memory diff fallback for non-git diffs (piped diffs, synthetic diffs,
    /// unit tests). The diff is shared (`Arc`) — never cloned per file — so
    /// retaining it for on-demand reload costs one pointer per file.
    Raw {
        #[serde(with = "serde_path")]
        path: PathBuf,
        diff: Arc<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        new_content: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        old_content: Option<String>,
    },
}

/// Adapt peer-group metadata in a projected row slice: drop removed (opposing)
/// members, renumber slots, and update N/M counts so the group reflects the
/// surviving side.
fn adjust_peer_groups(rows: &mut [OutputRow], left: bool) {
    use rustc_hash::FxHashMap;
    // Collect indices per group id, preserving row order.
    let mut group_indices: FxHashMap<GroupId, Vec<usize>> = FxHashMap::default();
    for (i, r) in rows.iter().enumerate() {
        if let Some(g) = &r.group {
            group_indices.entry(g.id).or_default().push(i);
        }
    }
    for (_id, indices) in group_indices {
        let count = indices.len();
        if count == 0 {
            continue;
        }
        if count == 1 {
            // A single surviving member is no longer a peer group.
            for &i in &indices {
                rows[i].group = None;
            }
            continue;
        }
        for (pos, &i) in indices.iter().enumerate() {
            if let Some(g) = &mut rows[i].group {
                g.slots = count;
                g.slot = pos;
                if left {
                    g.n = count;
                    g.m = 0;
                } else {
                    g.n = 0;
                    g.m = count;
                }
            }
        }
    }
}

/// Whether `r` still carries any non-`Ctx` run after projecting onto the left
/// or right side (so pass 1 of `project_hunks` matches `has_edit_runs()` after
/// filtering without cloning runs).
#[inline]
fn row_has_surviving_edit_runs(r: &OutputRow, left: bool) -> bool {
    r.runs.iter().any(|run| {
        run.kind != RunKind::Ctx
            && if left {
                !run.kind.is_add_like()
            } else {
                !run.kind.is_del_like()
            }
    })
}

/// Filter, slice around surviving changes, project runs, and adjust peer
/// groups for a slice of hunks onto either the left (`left == true`) or right
/// (`left == false`) side. Slicing runs on borrowed row indices before any
/// `OutputRow` or `OutputRun` is cloned so expanded context outside
/// `±context` is never allocated.
fn project_hunks(hunks: &[OutputHunk], context: usize, left: bool) -> Vec<OutputHunk> {
    let mut projected = Vec::new();
    let mut surviving: Vec<usize> = Vec::new();
    let mut change_positions: Vec<usize> = Vec::new();

    for h in hunks {
        surviving.clear();
        change_positions.clear();

        for (i, r) in h.rows.iter().enumerate() {
            let keep_row = if left {
                r.is_del_like_row()
            } else {
                r.is_add_like_row()
            };
            if !keep_row {
                continue;
            }
            if r.kind != RowKind::Ctx || row_has_surviving_edit_runs(r, left) {
                change_positions.push(surviving.len());
            }
            surviving.push(i);
        }

        // Drop hunks that contain no change rows after projection.
        if change_positions.is_empty() {
            continue;
        }

        // Compute peer-group adjustments only across rows that land in each
        // sliced output window; peer rows are always change rows, so adjacent
        // members never sit across a context gap wider than `2 * context`.
        for (s_pos, e_pos) in
            super::hunk::slice_windows(&change_positions, surviving.len(), context)
        {
            let mut rows = Vec::with_capacity(e_pos - s_pos + 1);
            for &row_idx in &surviving[s_pos..=e_pos] {
                let r = &h.rows[row_idx];
                let runs = r
                    .runs
                    .iter()
                    .filter(|run| {
                        if left {
                            !run.kind.is_add_like()
                        } else {
                            !run.kind.is_del_like()
                        }
                    })
                    .cloned()
                    .collect();
                // Keep both `old_line` and `new_line` metadata intact so review
                // notes, context resets, and cursor snapshots remain anchored
                // across projections. The TUI hides the irrelevant gutter
                // column at render time.
                rows.push(OutputRow {
                    kind: r.kind,
                    mov_side: r.mov_side,
                    new_line: r.new_line,
                    old_line: r.old_line,
                    runs,
                    wholesale: r.wholesale,
                    group: r.group,
                });
            }
            if rows.is_empty() {
                continue;
            }
            adjust_peer_groups(&mut rows, left);
            projected.push(super::hunk::hunk_from_rows(rows, h.old_start, h.new_start));
        }
    }
    projected
}

impl OutputFile {
    /// Create a lightweight collapsed stub that skips pipeline execution.
    pub fn collapsed_stub(
        f: &DiffFile,
        counts: FileCounts,
        raw_source: Option<RawFileSource>,
    ) -> Self {
        let load_state =
            if f.is_binary || (counts.adds == 0 && counts.dels == 0 && counts.mods == 0) {
                FileLoadState::Loaded
            } else {
                FileLoadState::Unloaded
            };
        Self {
            path: f.path.clone(),
            old_path: f.old_path.clone(),
            old_mode: f.old_mode.clone(),
            new_mode: f.new_mode.clone(),
            status: f.status,
            is_binary: f.is_binary,
            old_bytes: f.old_bytes,
            new_bytes: f.new_bytes,
            new_line_count: f.new_line_count,
            old_line_count: f.old_line_count,
            new_content: Vec::new(),
            old_content: Vec::new(),
            hunks: Vec::new(),
            raw_hunks: Vec::new(),
            counts,
            fences: Vec::new(),
            notes: Vec::new(),
            content_runs: Vec::new(),
            raw_source,
            load_state,
        }
    }

    /// Whether this file's full diff rows and hunks are currently loaded in
    /// memory.
    #[inline]
    pub fn is_loaded(&self) -> bool {
        self.load_state == FileLoadState::Loaded
    }

    /// Iterate over every rendered row across all hunks in order without
    /// allocating a flattened buffer.
    #[inline]
    pub fn iter_rows(&self) -> impl Iterator<Item = &OutputRow> {
        self.hunks.iter().flat_map(|h| h.rows.iter())
    }

    /// Project this file to the left (deletion) side: drop added files, filter
    /// rows and runs to deletion-like content, trim/split hunks, and recompute
    /// counts. Returns `None` when no hunks survive.
    pub fn project_left(&self, context: usize) -> Option<Self> {
        self.project(context, true, true)
    }

    /// Project this file to the right (addition) side: drop deleted files,
    /// filter rows and runs to addition-like content, trim/split hunks, and
    /// recompute counts. Returns `None` when no hunks survive.
    pub fn project_right(&self, context: usize) -> Option<Self> {
        self.project(context, false, true)
    }

    /// Same as [`Self::project_left`], omitting `raw_hunks`, `old_content`,
    /// `new_content`, and `content_runs` so TUI projection caches avoid
    /// duplicating large buffers already held in the master output.
    pub fn project_left_slim(&self, context: usize) -> Option<Self> {
        self.project(context, true, false)
    }

    /// Same as [`Self::project_right`], omitting `raw_hunks`, `old_content`,
    /// `new_content`, and `content_runs` so TUI projection caches avoid
    /// duplicating large buffers already held in the master output.
    pub fn project_right_slim(&self, context: usize) -> Option<Self> {
        self.project(context, false, false)
    }

    fn project(&self, context: usize, left: bool, retain_ancillary: bool) -> Option<Self> {
        use crate::parse::FileStatus;
        if left && self.status == FileStatus::Added {
            return None;
        }
        if !left && self.status == FileStatus::Deleted {
            return None;
        }

        // Preserve unloaded/lazy-collapsed stubs when metadata indicates
        // surviving changes on the requested side so toggling projection does
        // not silently drop collapsed files before they are expanded.
        if !self.is_loaded() {
            let has_side_changes = if left {
                self.counts.dels > 0 || self.counts.mods > 0 || self.counts.movs > 0
            } else {
                self.counts.adds > 0 || self.counts.mods > 0 || self.counts.movs > 0
            };
            return has_side_changes.then(|| self.clone());
        }

        let new_hunks = project_hunks(&self.hunks, context, left);
        if new_hunks.is_empty() {
            return None;
        }
        let new_raw = if retain_ancillary {
            project_hunks(&self.raw_hunks, context, left)
        } else {
            Vec::new()
        };

        let mut counts = crate::counts::FileCounts::default();
        for h in &new_hunks {
            let hc = h.counts();
            counts.adds += hc.adds;
            counts.dels += hc.dels;
            counts.mods += hc.mods;
            counts.movs += hc.movs;
        }
        counts.notes = self.counts.notes;
        counts.in_progress_notes = self.counts.in_progress_notes;
        counts.resolved_notes = self.counts.resolved_notes;

        Some(OutputFile {
            path: self.path.clone(),
            old_path: self.old_path.clone(),
            old_mode: self.old_mode.clone(),
            new_mode: self.new_mode.clone(),
            status: self.status,
            is_binary: self.is_binary,
            old_bytes: self.old_bytes,
            new_bytes: self.new_bytes,
            new_line_count: self.new_line_count,
            old_line_count: self.old_line_count,
            new_content: if retain_ancillary {
                self.new_content.clone()
            } else {
                Vec::new()
            },
            old_content: if retain_ancillary {
                self.old_content.clone()
            } else {
                Vec::new()
            },
            hunks: new_hunks,
            raw_hunks: new_raw,
            counts,
            fences: self.fences.clone(),
            notes: self.notes.clone(),
            content_runs: if retain_ancillary {
                self.content_runs.clone()
            } else {
                Vec::new()
            },
            raw_source: self.raw_source.clone(),
            load_state: self.load_state,
        })
    }

    /// Release heavy row and syntax allocations when collapsed, keeping only
    /// metadata.
    pub fn release_rendered_memory(&mut self) {
        self.hunks.clear();
        self.hunks.shrink_to_fit();
        self.raw_hunks.clear();
        self.raw_hunks.shrink_to_fit();
        self.new_content.clear();
        self.new_content.shrink_to_fit();
        self.old_content.clear();
        self.old_content.shrink_to_fit();
        self.content_runs.clear();
        self.content_runs.shrink_to_fit();
        self.fences.clear();
        self.fences.shrink_to_fit();
        self.load_state = FileLoadState::Unloaded;
    }

    pub fn reverse(mut self) -> Self {
        if let Some(old) = self.old_path {
            self.old_path = Some(std::mem::replace(&mut self.path, old));
        }
        std::mem::swap(&mut self.old_mode, &mut self.new_mode);
        std::mem::swap(&mut self.old_bytes, &mut self.new_bytes);
        std::mem::swap(&mut self.old_line_count, &mut self.new_line_count);
        std::mem::swap(&mut self.old_content, &mut self.new_content);
        self.status = self.status.reverse();
        self.hunks = self.hunks.into_iter().map(OutputHunk::reverse).collect();
        self.raw_hunks = self
            .raw_hunks
            .into_iter()
            .map(OutputHunk::reverse)
            .collect();
        self.counts = self.counts.reverse();
        self.notes = self.notes.into_iter().map(OutputNote::reverse).collect();
        self.content_runs = self
            .content_runs
            .into_iter()
            .map(|runs| runs.into_iter().map(OutputRun::reverse).collect())
            .collect();
        self
    }

    pub fn reconstruct(&self) -> DiffFile {
        DiffFile {
            path: self.path.clone(),
            old_path: self.old_path.clone(),
            old_mode: self.old_mode.clone(),
            new_mode: self.new_mode.clone(),
            status: self.status,
            is_binary: self.is_binary,
            has_file_headers: false,
            old_bytes: self.old_bytes,
            new_bytes: self.new_bytes,
            new_line_count: self.new_line_count,
            old_line_count: self.old_line_count,
            new_content: self.new_content.clone(),
            old_content: self.old_content.clone(),
            hunks: self.hunks.iter().map(OutputHunk::reconstruct).collect(),
            raw_hunks: self.raw_hunks.iter().map(OutputHunk::reconstruct).collect(),
            no_content: self.new_content.is_empty() && self.old_content.is_empty(),
        }
    }

    #[inline]
    pub fn old_byte_size(&self) -> Option<usize> {
        self.old_bytes
    }

    #[inline]
    pub fn new_byte_size(&self) -> Option<usize> {
        self.new_bytes
    }

    #[inline]
    pub fn byte_size(&self) -> Option<usize> {
        if self.status == "deleted" || (self.status == "untracked" && self.new_bytes.is_none()) {
            self.old_bytes
        } else {
            self.new_bytes
        }
    }

    /// Formats the file size, displaying the current size alongside the change
    /// delta if modified (e.g. `24kB +3.3kB` or `21kB −1.2kB`), a single size
    /// if unchanged, or `+size` / `−size` for added, untracked, and deleted
    /// files.
    pub fn display_size(&self) -> String {
        if self.old_bytes.is_none() && self.new_bytes.is_none() {
            return String::new();
        }
        let new_fmt = self.new_bytes.map(format_byte_size);
        let old_fmt = self.old_bytes.map(format_byte_size);
        if self.status == "added" {
            match new_fmt {
                Some(n) => format!("+{n}"),
                None => UNKNOWN_SYMBOL.to_string(),
            }
        } else if self.status == "deleted" {
            match old_fmt {
                Some(o) => format!("−{o}"),
                None => UNKNOWN_SYMBOL.to_string(),
            }
        } else if self.status == "untracked" {
            let fmt = new_fmt.or(old_fmt);
            match fmt {
                Some(s) => format!("+{s}"),
                None => UNKNOWN_SYMBOL.to_string(),
            }
        } else {
            match (self.old_bytes, self.new_bytes) {
                (Some(o), Some(n)) => {
                    let base = format_byte_size(n);
                    let delta = n as i64 - o as i64;
                    if delta > 0 {
                        let delta_fmt = format_byte_size(delta as usize);
                        format!("{base} +{delta_fmt}")
                    } else if delta < 0 {
                        let delta_fmt = format_byte_size((-delta) as usize);
                        format!("{base} −{delta_fmt}")
                    } else {
                        base
                    }
                }
                (Some(o), None) => {
                    let o_fmt = format_byte_size(o);
                    format!("{o_fmt} {ARROW_SYMBOL} {UNKNOWN_SYMBOL}")
                }
                (None, Some(n)) => {
                    let n_fmt = format_byte_size(n);
                    format!("{UNKNOWN_SYMBOL} {ARROW_SYMBOL} {n_fmt}")
                }
                (None, None) => String::new(),
            }
        }
    }

    /// Format status description for banners, markdown summary, and pretty
    /// printing, incorporating mode changes and byte size (e.g. "mode
    /// 100644 ➞ 100755, 1.2kB", "1kB ➞ 2kB", "1.2kB", etc.).
    pub fn display_status(&self) -> String {
        let size_str = self.display_size();
        let mode_suffix = match (&self.old_mode, &self.new_mode) {
            (Some(old_m), Some(new_m)) if old_m != new_m => {
                Some(format!("mode {old_m} {ARROW_SYMBOL} {new_m}"))
            }
            _ => None,
        };

        if self.is_binary {
            let mut parts = Vec::new();
            if self.status == "untracked" {
                parts.push("untracked");
            }
            parts.push("binary");
            if let Some(ref mode_str) = mode_suffix {
                parts.push(mode_str.as_str());
            }
            if !size_str.is_empty() {
                parts.push(&size_str);
            }
            return parts.join(", ");
        }

        match (self.status.as_str(), mode_suffix) {
            // Added/renamed/deleted share the generic shape below; only the
            // mode-change prefix is special.
            ("mode changed" | "modified", Some(mode_str)) => {
                let prefix =
                    if self.counts.adds == 0 && self.counts.dels == 0 && self.counts.mods == 0 {
                        mode_str
                    } else {
                        format!("modified, {mode_str}")
                    };
                if size_str.is_empty() {
                    prefix
                } else {
                    format!("{prefix}, {size_str}")
                }
            }
            ("modified" | "unmodified", None) => {
                if size_str.is_empty() {
                    self.status.to_string()
                } else {
                    size_str
                }
            }
            (s, Some(mode_str)) => {
                if size_str.is_empty() {
                    format!("{s}, {mode_str}")
                } else {
                    format!("{s}, {mode_str}, {size_str}")
                }
            }
            (s, None) => {
                if size_str.is_empty() {
                    s.to_string()
                } else {
                    format!("{s}, {size_str}")
                }
            }
        }
    }

    /// Format the file's path for display, using rename syntax
    /// `old -> new` when renamed. If `common_prefix` is supplied (e.g.
    /// `"crates/diffuse-core/src"`), that directory prefix is stripped.
    pub fn display_path_with_prefix(&self, common_prefix: Option<&Path>) -> String {
        let (old, new) = self.stripped_paths(common_prefix);
        if let Some(old_p) = old {
            format_rename_path(old_p, new)
        } else {
            path_display(new).into_owned()
        }
    }

    /// Format the file's path for display in ANSI styled banners.
    pub fn display_path_styled(&self, common_prefix: Option<&Path>, fg_code: &str) -> String {
        let (old, new) = self.stripped_paths(common_prefix);
        if let Some(old_p) = old {
            format_rename_path_styled(old_p, new, fg_code)
        } else {
            path_display(new).into_owned()
        }
    }

    fn stripped_paths<'a>(&'a self, common_prefix: Option<&Path>) -> (Option<&'a Path>, &'a Path) {
        let strip = |p: &'a Path| -> &'a Path {
            match common_prefix {
                Some(prefix) => p.strip_prefix(prefix).unwrap_or(p),
                None => p,
            }
        };
        let new = strip(&self.path);
        match self.old_path.as_deref() {
            Some(old) if old != self.path => (Some(strip(old)), new),
            _ => (None, new),
        }
    }

    /// Format the file's path for display in Markdown.
    pub fn display_path_markdown(&self) -> String {
        if let Some(ref old) = self.old_path
            && old != &self.path
        {
            format_rename_path_markdown(old, &self.path)
        } else {
            path_display(&self.path).into_owned()
        }
    }

    /// Format the file's path for display, using rename syntax
    /// `old -> new` when renamed.
    pub fn display_path(&self) -> String {
        self.display_path_with_prefix(None)
    }

    /// Validates core invariants on this OutputFile: path presence, counts
    /// conservation, fence bounds & disjointness, and internal hunk
    /// invariants.
    pub fn validate_invariants(&self) -> Result<(), String> {
        if path_is_empty(&self.path) {
            return Err("OutputFile path must not be empty".to_string());
        }
        let path_disp = path_display(&self.path);
        if self.status == "renamed" && self.old_path.is_none() {
            return Err(format!("{path_disp}: renamed file must have old_path"));
        }

        for (i, fence) in self.fences.iter().enumerate() {
            if fence.start > fence.end || fence.end > self.new_line_count as u32 {
                return Err(format!(
                    "{path_disp}: fence {i} out of bounds [{}..={}] (new_line_count={})",
                    fence.start, fence.end, self.new_line_count
                ));
            }
            if i > 0 && self.fences[i - 1].end + 1 >= fence.start {
                return Err(format!(
                    "{path_disp}: fences overlap or touch: fence {} ends at {}, next starts at {}",
                    i - 1,
                    self.fences[i - 1].end,
                    fence.start
                ));
            }
        }

        if self.is_loaded() {
            let mut adds = 0usize;
            let mut dels = 0usize;
            let mut mods = 0usize;
            let mut movs = 0usize;
            for h in &self.hunks {
                for r in &h.rows {
                    match r.kind {
                        RowKind::Mov => {
                            if r.mov_side != Some(MovSide::Src) {
                                movs += 1;
                            }
                        }
                        RowKind::Add => adds += 1,
                        RowKind::Del => dels += 1,
                        RowKind::Mod => mods += 1,
                        _ => {}
                    }
                }
            }
            if self.counts.adds != adds
                || self.counts.dels != dels
                || self.counts.mods != mods
                || self.counts.movs != movs
            {
                return Err(format!(
                    "{path_disp}: counts mismatch (counts: {:?}, walked: +{adds} -{dels} ~{mods} ^{movs})",
                    self.counts
                ));
            }

            let mut sum_hunk_counts = FileCounts::default();
            for (h_idx, h) in self.hunks.iter().enumerate() {
                let hc = h.counts();
                if hc.adds > self.counts.adds
                    || hc.dels > self.counts.dels
                    || hc.mods > self.counts.mods
                    || hc.movs > self.counts.movs
                {
                    return Err(format!(
                        "{path_disp}: hunk {h_idx} counts ({hc:?}) exceed file counts ({:?})",
                        self.counts
                    ));
                }
                sum_hunk_counts.adds += hc.adds;
                sum_hunk_counts.dels += hc.dels;
                sum_hunk_counts.mods += hc.mods;
                sum_hunk_counts.movs += hc.movs;
            }
            if sum_hunk_counts.adds != self.counts.adds
                || sum_hunk_counts.dels != self.counts.dels
                || sum_hunk_counts.mods != self.counts.mods
                || sum_hunk_counts.movs != self.counts.movs
            {
                return Err(format!(
                    "{path_disp}: hunk counts sum ({sum_hunk_counts:?}) does not match file counts ({:?})",
                    self.counts
                ));
            }

            let profile = diffuse_syntax::registry::lang_profile_for_path(&self.path);

            // Universal closed-economy thermodynamic invariant:
            // Across the entire file, the multiset of characters in
            // RunKind::MovedSrc must exactly equal the multiset of characters
            // in RunKind::MovedTgt. (Note: characters rather than token runs
            // are checked here because `OutputRun` on the new side is
            // partitioned into syntactic highlight tokens, whereas `MovedSrc`
            // on the old side is emitted whole).
            let mut file_moved_src = Vec::new();
            let mut file_moved_tgt = Vec::new();
            for h in &self.hunks {
                for r in &h.rows {
                    for run in &r.runs {
                        match run.kind {
                            RunKind::MovedSrc => file_moved_src
                                .extend(run.text.chars().filter(|c| !c.is_whitespace())),
                            RunKind::MovedTgt => file_moved_tgt
                                .extend(run.text.chars().filter(|c| !c.is_whitespace())),
                            _ => {}
                        }
                    }
                }
            }
            file_moved_src.sort_unstable();
            file_moved_tgt.sort_unstable();
            if file_moved_src != file_moved_tgt {
                return Err(format!(
                    "{path_disp}: file-level moved character conservation mismatch (∑ MovedSrc ≢ ∑ MovedTgt):\n  MovedSrc: {:?}\n  MovedTgt: {:?}",
                    file_moved_src, file_moved_tgt
                ));
            }

            for (h_idx, h) in self.hunks.iter().enumerate() {
                if let Err(e) = h.validate_invariants_with_profile(profile) {
                    return Err(format!("{path_disp}: hunk {h_idx}: {e}"));
                }
            }

            for (h_idx, h) in self.raw_hunks.iter().enumerate() {
                if let Err(e) = h.validate_invariants_with_profile(profile) {
                    return Err(format!("{path_disp}: raw_hunk {h_idx}: {e}"));
                }
            }
        }

        Ok(())
    }
}

fn join_components(parts: &[Component<'_>]) -> String {
    let mut out = String::new();
    let mut prev_was_prefix = false;
    for comp in parts {
        match comp {
            Component::Prefix(p) => {
                out.push_str(&p.as_os_str().to_string_lossy());
                prev_was_prefix = true;
            }
            Component::RootDir => {
                out.push('/');
                prev_was_prefix = false;
            }
            Component::CurDir => {
                if !out.is_empty() && !out.ends_with('/') && !prev_was_prefix {
                    out.push('/');
                }
                out.push('.');
                prev_was_prefix = false;
            }
            Component::ParentDir => {
                if !out.is_empty() && !out.ends_with('/') && !prev_was_prefix {
                    out.push('/');
                }
                out.push_str("..");
                prev_was_prefix = false;
            }
            Component::Normal(part) => {
                if !out.is_empty() && !out.ends_with('/') && !prev_was_prefix {
                    out.push('/');
                }
                out.push_str(&part.to_string_lossy());
                prev_was_prefix = false;
            }
        }
    }
    out
}

/// One segment of a component-level diff between two renamed paths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenamePart {
    /// Unchanged path components, including any `/` separator adjacent to a
    /// neighboring [`RenamePart::Changed`] segment (except after a root `/`
    /// or lone Windows drive prefix).
    Common(String),
    /// Differing path components rendered in git-style `{old => new}` form.
    /// Either `old` or `new` may be empty for pure insertions or deletions.
    Changed { old: String, new: String },
}

enum RawRenamePart<'a> {
    Common(usize, usize),
    Changed(&'a [Component<'a>], &'a [Component<'a>]),
}

/// Computes a component-level LCS diff between `old_path` and `new_path`.
///
/// Returns `None` when the paths are equal, have identical component sequences,
/// or share zero path components (callers fall back to `old -> new`).
pub fn diff_rename_path(
    old_path: impl AsRef<Path>,
    new_path: impl AsRef<Path>,
) -> Option<Vec<RenamePart>> {
    let old_path = old_path.as_ref();
    let new_path = new_path.as_ref();
    if old_path == new_path {
        return None;
    }

    let old_parts: Vec<Component<'_>> = old_path.components().collect();
    let new_parts: Vec<Component<'_>> = new_path.components().collect();
    let lcs = diffuse_algo::HirschbergLcs::lcs(&old_parts, &new_parts);
    if lcs.is_empty() {
        return None;
    }

    let mut raw: Vec<RawRenamePart<'_>> = Vec::new();
    let mut oi = 0;
    let mut ni = 0;
    for (ao, bn) in lcs {
        if ao > oi || bn > ni {
            raw.push(RawRenamePart::Changed(
                &old_parts[oi..ao],
                &new_parts[ni..bn],
            ));
        }
        if let Some(RawRenamePart::Common(_, end)) = raw.last_mut() {
            *end = ao + 1;
        } else {
            raw.push(RawRenamePart::Common(ao, ao + 1));
        }
        oi = ao + 1;
        ni = bn + 1;
    }
    if oi < old_parts.len() || ni < new_parts.len() {
        raw.push(RawRenamePart::Changed(&old_parts[oi..], &new_parts[ni..]));
    }
    if !raw.iter().any(|p| matches!(p, RawRenamePart::Changed(..))) {
        return None;
    }

    let mut parts = Vec::with_capacity(raw.len());
    for (i, part) in raw.iter().enumerate() {
        match *part {
            RawRenamePart::Common(start, end) => {
                let slice = &old_parts[start..end];
                let mut text = join_components(slice);
                if i > 0 && !text.starts_with('/') {
                    text.insert(0, '/');
                }
                if i + 1 < raw.len()
                    && !text.ends_with('/')
                    && !matches!(slice, [Component::Prefix(_)])
                {
                    text.push('/');
                }
                parts.push(RenamePart::Common(text));
            }
            RawRenamePart::Changed(old_slice, new_slice) => {
                parts.push(RenamePart::Changed {
                    old: join_components(old_slice),
                    new: join_components(new_slice),
                });
            }
        }
    }
    Some(parts)
}

/// Formats a rename from `old_path` to `new_path` using git-style compact
/// component diffs (`plan/{ => done}/x.md`) when components are shared, or
/// `old -> new` when no components match.
pub fn format_rename_path(old_path: impl AsRef<Path>, new_path: impl AsRef<Path>) -> String {
    let old_path = old_path.as_ref();
    let new_path = new_path.as_ref();
    if old_path == new_path {
        return path_display(new_path).into_owned();
    }

    let Some(parts) = diff_rename_path(old_path, new_path) else {
        return format!("{} -> {}", path_display(old_path), path_display(new_path));
    };

    let mut out = String::new();
    for part in parts {
        match part {
            RenamePart::Common(text) => out.push_str(&text),
            RenamePart::Changed { old, new } => {
                out.push('{');
                out.push_str(&old);
                out.push_str(" => ");
                out.push_str(&new);
                out.push('}');
            }
        }
    }
    out
}

/// Formats a rename from `old_path` to `new_path` with ANSI styling:
/// - Shared path segments and `{`, ` => `, `}` delimiters render plainly.
/// - Changed segments render `<old>` in italic strikethrough and `<new>` in
///   bold.
pub fn format_rename_path_styled(
    old_path: impl AsRef<Path>,
    new_path: impl AsRef<Path>,
    _fg_code: &str,
) -> String {
    let old_path = old_path.as_ref();
    let new_path = new_path.as_ref();
    if old_path == new_path {
        return path_display(new_path).into_owned();
    }

    let Some(parts) = diff_rename_path(old_path, new_path) else {
        return format!("{} -> {}", path_display(old_path), path_display(new_path));
    };

    let mut out = String::new();
    for part in parts {
        match part {
            RenamePart::Common(text) => out.push_str(&text),
            RenamePart::Changed { old, new } => {
                out.push('{');
                if !old.is_empty() {
                    out.push_str("\x1b[3;9m");
                    out.push_str(&old);
                    out.push_str("\x1b[23;29m");
                }
                out.push_str(" => ");
                if !new.is_empty() {
                    out.push_str("\x1b[1m");
                    out.push_str(&new);
                    out.push_str("\x1b[22m");
                }
                out.push('}');
            }
        }
    }
    out
}

/// Formats a rename from `old_path` to `new_path` for GitHub-Flavored Markdown:
/// - Shared path segments (and adjacent `/` separators) are underlined
///   (`<u>...</u>`).
/// - Changed segments render in git-style `{old => new}` form.
pub fn format_rename_path_markdown(
    old_path: impl AsRef<Path>,
    new_path: impl AsRef<Path>,
) -> String {
    let old_path = old_path.as_ref();
    let new_path = new_path.as_ref();
    if old_path == new_path {
        return path_display(new_path).into_owned();
    }

    let Some(parts) = diff_rename_path(old_path, new_path) else {
        return format!("{} -> {}", path_display(old_path), path_display(new_path));
    };

    let mut out = String::new();
    for part in parts {
        match part {
            RenamePart::Common(text) => {
                out.push_str("<u>");
                out.push_str(&text);
                out.push_str("</u>");
            }
            RenamePart::Changed { old, new } => {
                out.push('{');
                out.push_str(&old);
                out.push_str(" => ");
                out.push_str(&new);
                out.push('}');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use compact_str::CompactString;
    use diffuse_syntax::color::TokenColor;

    use super::*;
    use crate::{merge::RunKind, parse::RowKind, wire::OutputRow};

    fn make_run(kind: RunKind, text: &str) -> OutputRun {
        OutputRun {
            kind,
            color: TokenColor::Default,
            sgr: None,
            text: CompactString::new(text),
        }
    }

    #[test]
    fn test_output_file_counts_and_fence_invariants() {
        let mut file = OutputFile {
            path: PathBuf::from("src/main.rs"),
            counts: FileCounts {
                adds: 1,
                dels: 0,
                mods: 0,
                movs: 0,
                ..Default::default()
            },
            hunks: vec![OutputHunk {
                rows: vec![OutputRow {
                    kind: RowKind::Add,
                    mov_side: None,
                    new_line: Some(1),
                    old_line: None,
                    runs: vec![make_run(RunKind::Add, "line 1")],
                    wholesale: false,
                    group: None,
                }],
                ..Default::default()
            }],
            ..Default::default()
        };

        assert!(file.validate_invariants().is_ok());

        // Mismatched counts
        file.counts.adds = 2; // expected 1
        assert!(file.validate_invariants().is_err());
        file.counts.adds = 1;

        // Hunk count exceeds file count
        file.hunks[0].rows.push(OutputRow {
            kind: RowKind::Add,
            mov_side: None,
            new_line: Some(2),
            old_line: None,
            runs: vec![make_run(RunKind::Add, "line 2")],
            wholesale: false,
            group: None,
        });
        assert!(file.validate_invariants().is_err());
        file.hunks[0].rows.pop();

        // Overlapping fences
        file.new_line_count = 100;
        file.fences = vec![
            OutputFence {
                start: 10,
                end: 20,
                lang: "rs".to_string(),
            },
            OutputFence {
                start: 15, // overlaps with 10..=20
                end: 30,
                lang: "rs".to_string(),
            },
        ];
        assert!(file.validate_invariants().is_err());
    }

    #[test]
    fn test_output_file_untracked_reverse_involution() {
        let file = OutputFile {
            path: PathBuf::from("src/untracked.rs"),
            status: FileStatus::Untracked,
            new_bytes: Some(42),
            old_bytes: None,
            new_line_count: 2,
            old_line_count: 0,
            counts: FileCounts {
                adds: 2,
                dels: 0,
                mods: 0,
                movs: 0,
                ..Default::default()
            },
            hunks: vec![OutputHunk {
                old_start: 0,
                old_count: 0,
                new_start: 1,
                new_count: 2,
                rows: vec![
                    OutputRow {
                        kind: RowKind::Add,
                        mov_side: None,
                        new_line: Some(1),
                        old_line: None,
                        runs: vec![make_run(RunKind::Add, "line 1")],
                        wholesale: false,
                        group: None,
                    },
                    OutputRow {
                        kind: RowKind::Add,
                        mov_side: None,
                        new_line: Some(2),
                        old_line: None,
                        runs: vec![make_run(RunKind::Add, "line 2")],
                        wholesale: false,
                        group: None,
                    },
                ],
            }],
            new_content: vec!["line 1".to_string(), "line 2".to_string()],
            ..Default::default()
        };

        assert_eq!(file.byte_size(), Some(42));
        assert_eq!(file.display_size(), "+42B");

        let rev = file.clone().reverse();
        assert_eq!(rev.status, "untracked");
        assert_eq!(rev.byte_size(), Some(42));
        assert_eq!(rev.display_size(), "+42B");
        assert_eq!(rev.counts.adds, 0);
        assert_eq!(rev.counts.dels, 2);

        let rev_rev = rev.reverse();
        assert_eq!(rev_rev, file);
    }

    #[test]
    fn test_output_file_moved_character_conservation() {
        let mut file = OutputFile {
            path: PathBuf::from("src/test.rs"),
            status: FileStatus::Modified,
            new_line_count: 2,
            old_line_count: 2,
            counts: FileCounts {
                mods: 2,
                ..Default::default()
            },
            hunks: vec![OutputHunk {
                old_start: 1,
                old_count: 2,
                new_start: 1,
                new_count: 2,
                rows: vec![
                    OutputRow {
                        kind: RowKind::Mod,
                        mov_side: None,
                        new_line: Some(1),
                        old_line: Some(1),
                        runs: vec![
                            make_run(RunKind::Ctx, "foo("),
                            make_run(RunKind::MovedSrc, "bar"),
                            make_run(RunKind::Ctx, ")"),
                        ],
                        wholesale: false,
                        group: None,
                    },
                    OutputRow {
                        kind: RowKind::Mod,
                        mov_side: None,
                        new_line: Some(2),
                        old_line: Some(2),
                        runs: vec![
                            make_run(RunKind::Ctx, "baz("),
                            make_run(RunKind::MovedTgt, "bar"),
                            make_run(RunKind::Ctx, ")"),
                        ],
                        wholesale: false,
                        group: None,
                    },
                ],
            }],
            ..Default::default()
        };

        assert!(file.validate_invariants().is_ok());

        // Introduce mismatch: MovedTgt has "qux" instead of "bar"
        file.hunks[0].rows[1].runs[1] = make_run(RunKind::MovedTgt, "qux");
        let err = file.validate_invariants().unwrap_err();
        assert!(err.contains("moved character conservation mismatch"));
    }

    #[test]
    fn test_output_file_explicit_load_state() {
        let mut loaded = OutputFile {
            path: PathBuf::from("empty.rs"),
            status: FileStatus::Modified,
            counts: FileCounts {
                adds: 1,
                ..Default::default()
            },
            ..Default::default()
        };
        // Empty hunks alone must not masquerade as unloaded.
        assert_eq!(loaded.load_state, FileLoadState::Loaded);
        assert!(loaded.is_loaded());

        loaded.release_rendered_memory();
        assert_eq!(loaded.load_state, FileLoadState::Unloaded);
        assert!(!loaded.is_loaded());
    }
}
