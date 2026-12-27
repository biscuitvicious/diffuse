//! Output Hunk & Invariant Validation Models.
//!
//! Encodes hunk-level change coordinates, collapsed rows, and comprehensive
//! invariant validation (line number monotonicity, span bounds, disk-exactness,
//! and reflow conservation).

use diffuse_syntax::profile::LangProfile;
use serde::{Deserialize, Serialize};

use super::OutputRow;
use crate::{
    counts::FileCounts,
    merge::RunKind,
    parse::{GroupId, Hunk, PeerGroup, RowKind},
};

/// Identifies which side of a moved line an [`OutputRow`] represents.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Hash)]
#[serde(rename_all = "lowercase")]
pub enum MovSide {
    Src,
    Tgt,
}

/// Identifies which side of an expanded modification line an expanded row
/// represents.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Hash)]
#[serde(rename_all = "lowercase")]
pub enum ModSide {
    /// Pre-image side (deletion half displaying old line/text).
    Del,
    /// Post-image side (addition half displaying new line/text).
    Add,
}

/// Identifies the light box border glyph position within a multiline peer
/// group (`┌`, `│`, `└`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Hash, Default)]
#[serde(rename_all = "lowercase")]
pub enum GroupGlyph {
    /// Light top corner ("┌") - first line of a peer group.
    #[default]
    Top,
    /// Light vertical bar ("│") - intermediate line or continuation of a peer
    /// group.
    Mid,
    /// Light bottom corner ("└") - last line of a peer group.
    Bottom,
}

impl GroupGlyph {
    /// The box border glyph character.
    #[inline]
    pub const fn as_char(self) -> char {
        match self {
            Self::Top => '┌',
            Self::Mid => '│',
            Self::Bottom => '└',
        }
    }

    /// The box border glyph string slice.
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Top => "┌",
            Self::Mid => "│",
            Self::Bottom => "└",
        }
    }

    /// Returns true if this is the bottom corner of a box, terminating the
    /// enclosing group.
    #[inline]
    pub const fn is_bottom(self) -> bool {
        matches!(self, Self::Bottom)
    }

    /// Glyph for a row belonging to a peer group given whether it is the first
    /// and/or last row of that group.
    #[inline]
    pub const fn for_slot(is_first: bool, is_last: bool) -> Self {
        if is_first && !is_last {
            Self::Top
        } else if is_last && !is_first {
            Self::Bottom
        } else {
            Self::Mid
        }
    }

    /// Compute the peer-group box glyph for `rows[idx]` from its neighbors in
    /// the hunk/file slice, returning `None` if `rows[idx]` is not in a
    /// multiline peer group.
    #[inline]
    pub fn for_slice_row(rows: &[OutputRow], idx: usize) -> Option<Self> {
        let g = rows.get(idx)?.group?;
        if !g.is_multiline() {
            return None;
        }
        let is_first = idx == 0 || rows[idx - 1].group.map(|p| p.id) != Some(g.id);
        let is_last = idx + 1 >= rows.len() || rows[idx + 1].group.map(|p| p.id) != Some(g.id);
        Some(Self::for_slot(is_first, is_last))
    }

    /// Resolve the box glyph for visual segment `s_idx` of `seg_count` wrapped
    /// lines.
    ///
    /// Opening [`Self::Top`] (`┌`) appears on segment `0` and continues with
    /// [`Self::Mid`] (`│`). Closing [`Self::Bottom`] (`└`) defers to the final
    /// wrapped segment (`seg_count - 1`) while earlier segments draw
    /// [`Self::Mid`] (`│`).
    #[inline]
    pub const fn for_wrapped_segment(
        glyph: Option<Self>,
        s_idx: usize,
        seg_count: usize,
    ) -> Option<Self> {
        let Some(g) = glyph else {
            return None;
        };
        if seg_count <= 1 {
            return Some(g);
        }
        if g.is_bottom() {
            if s_idx + 1 == seg_count {
                Some(Self::Bottom)
            } else {
                Some(Self::Mid)
            }
        } else if s_idx == 0 {
            Some(g)
        } else {
            Some(Self::Mid)
        }
    }
}

/// A single display row planned from a hunk/file slice, carrying its source
/// index, optional expanded modification side, and resolved peer-group border
/// glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlannedRow {
    pub row_idx: usize,
    pub mod_side: Option<ModSide>,
    pub group_glyph: Option<GroupGlyph>,
}

/// Plan visual emission order and peer-group box-drawing glyphs for a hunk/file
/// row slice.
///
/// Within any contiguous run of `{Del, MovSrc, Add, MovTgt, expanded-Mod}`
/// rows (bounded by multiline peer-group boundaries and barrier rows such as
/// `Ctx` or unexpanded `Mod`), expanded modifications reflow all deletions
/// (`Del`, `MovSrc`, `ExpandedMod::Del`) ahead of all additions (`Add`,
/// `MovTgt`, `ExpandedMod::Add`), preserving original relative order within
/// each side.
///
/// - Multiline peer groups carry a light box border (`┌`/`│`/`└`) across all
///   slots (both collapsed and expanded).
/// - Ungrouped rows (including expanded modifications) carry no box border
///   (`group_glyph: None`).
pub fn plan_hunk_rows<F>(rows: &[OutputRow], mut is_expanded_mod: F) -> Vec<PlannedRow>
where
    F: FnMut(usize, &OutputRow) -> bool,
{
    let expanded: Vec<bool> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| r.kind == RowKind::Mod && is_expanded_mod(i, r))
        .collect();
    let multiline_gid = |row: &OutputRow| row.group.filter(|g| g.is_multiline()).map(|g| g.id);
    let is_del_like = |row: &OutputRow| {
        row.kind == RowKind::Del || (row.kind == RowKind::Mov && row.mov_side == Some(MovSide::Src))
    };
    let is_add_like = |row: &OutputRow| {
        row.kind == RowKind::Add || (row.kind == RowKind::Mov && row.mov_side == Some(MovSide::Tgt))
    };
    let is_reorderable =
        |idx: usize| expanded[idx] || is_del_like(&rows[idx]) || is_add_like(&rows[idx]);

    let push_run = |out: &mut Vec<(usize, Option<ModSide>)>, start: usize, end: usize| {
        let has_expanded = (start..end).any(|idx| expanded[idx]);
        if !has_expanded {
            for idx in start..end {
                out.push((idx, None));
            }
            return;
        }
        // Old-side items (Del, MovSrc, and expanded Mod Del) first, preserving
        // order
        for idx in start..end {
            if expanded[idx] {
                out.push((idx, Some(ModSide::Del)));
            } else if is_del_like(&rows[idx]) {
                out.push((idx, None));
            }
        }
        // New-side items (Add, MovTgt, and expanded Mod Add) second, preserving
        // order
        for idx in start..end {
            if expanded[idx] {
                out.push((idx, Some(ModSide::Add)));
            } else if is_add_like(&rows[idx]) {
                out.push((idx, None));
            }
        }
    };

    let mut planned = Vec::with_capacity(rows.len());
    let mut i = 0;
    while i < rows.len() {
        if let Some(gid) = multiline_gid(&rows[i]) {
            let mut g_end = i + 1;
            while g_end < rows.len() && multiline_gid(&rows[g_end]) == Some(gid) {
                g_end += 1;
            }
            let mut items: Vec<(usize, Option<ModSide>)> = Vec::with_capacity(g_end - i);
            let mut k = i;
            while k < g_end {
                if !is_reorderable(k) {
                    items.push((k, None));
                    k += 1;
                } else {
                    let mut r_end = k + 1;
                    while r_end < g_end && is_reorderable(r_end) {
                        r_end += 1;
                    }
                    push_run(&mut items, k, r_end);
                    k = r_end;
                }
            }
            let len = items.len();
            for (idx, &(row_idx, mod_side)) in items.iter().enumerate() {
                let group_glyph = Some(GroupGlyph::for_slot(idx == 0, idx + 1 == len));
                planned.push(PlannedRow {
                    row_idx,
                    mod_side,
                    group_glyph,
                });
            }
            i = g_end;
        } else if !is_reorderable(i) {
            planned.push(PlannedRow {
                row_idx: i,
                mod_side: None,
                group_glyph: None,
            });
            i += 1;
        } else {
            let mut u_end = i + 1;
            while u_end < rows.len()
                && multiline_gid(&rows[u_end]).is_none()
                && is_reorderable(u_end)
            {
                u_end += 1;
            }
            let mut items: Vec<(usize, Option<ModSide>)> = Vec::with_capacity(u_end - i);
            push_run(&mut items, i, u_end);
            for &(row_idx, mod_side) in &items {
                planned.push(PlannedRow {
                    row_idx,
                    mod_side,
                    group_glyph: None,
                });
            }
            i = u_end;
        }
    }

    planned
}

/// A hunk in the wire contract: change coordinates and its collapsed rows.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[derive(Default)]
pub struct OutputHunk {
    pub old_start: u32,
    pub old_count: u32,
    pub new_start: u32,
    pub new_count: u32,
    pub rows: Vec<OutputRow>,
}

impl OutputHunk {
    /// Split and trim an `OutputHunk`'s rows around change blocks so that every
    /// change has at most `default_ctx` surrounding context lines, and any
    /// interior context run > 2 * default_ctx forms a new hunk divider gap.
    /// Mirrors the TUI's `reset_hunk_slices` logic, operating on wire rows.
    pub fn reset_slices(hunk: &OutputHunk, default_ctx: usize) -> Vec<OutputHunk> {
        let change_indices: Vec<usize> = hunk
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.kind != RowKind::Ctx || r.has_edit_runs())
            .map(|(i, _)| i)
            .collect();

        if change_indices.is_empty() {
            let mut trimmed_rows = hunk.rows.clone();
            if trimmed_rows.len() > default_ctx {
                trimmed_rows.truncate(default_ctx);
            }
            return vec![OutputHunk {
                old_start: hunk.old_start,
                old_count: trimmed_rows.len() as u32,
                new_start: hunk.new_start,
                new_count: trimmed_rows.len() as u32,
                rows: trimmed_rows,
            }];
        }

        let hunk_slices = slice_windows(&change_indices, hunk.rows.len(), default_ctx);
        let mut new_hunks = Vec::with_capacity(hunk_slices.len());
        for (s_idx, e_idx) in hunk_slices {
            let rows = hunk.rows[s_idx..=e_idx].to_vec();
            if rows.is_empty() {
                continue;
            }
            new_hunks.push(hunk_from_rows(rows, hunk.old_start, hunk.new_start));
        }

        new_hunks
    }
}

/// Compute inclusive `(start, end)` slice windows around `change_indices`
/// within a row sequence of length `total` using `default_ctx` lines of
/// surrounding context. Gaps strictly larger than `2 * default_ctx` split into
/// separate windows.
pub(crate) fn slice_windows(
    change_indices: &[usize],
    total: usize,
    default_ctx: usize,
) -> Vec<(usize, usize)> {
    debug_assert!(!change_indices.is_empty());
    let mut windows = Vec::new();
    let mut current_start = change_indices[0].saturating_sub(default_ctx);

    for pair in change_indices.windows(2) {
        let prev_change = pair[0];
        let next_change = pair[1];
        let ctx_between = next_change.saturating_sub(prev_change + 1);
        if ctx_between > 2 * default_ctx {
            let current_end = (prev_change + default_ctx).min(next_change - 1);
            windows.push((current_start, current_end));
            current_start = next_change.saturating_sub(default_ctx);
        }
    }

    let last_change = *change_indices.last().unwrap();
    let last_end = (last_change + default_ctx).min(total.saturating_sub(1));
    windows.push((current_start, last_end));
    windows
}

/// Construct an [`OutputHunk`] from a non-empty sliced row vector, deriving
/// header spans from the first and last rows with fallback start coordinates.
pub(crate) fn hunk_from_rows(
    rows: Vec<OutputRow>,
    fallback_old_start: u32,
    fallback_new_start: u32,
) -> OutputHunk {
    let first_row = rows
        .first()
        .expect("hunk_from_rows requires non-empty rows");
    let last_row = rows.last().expect("hunk_from_rows requires non-empty rows");
    let old_start = first_row.old_line.unwrap_or(fallback_old_start);
    let new_start = first_row.new_line.unwrap_or(fallback_new_start);
    let old_end = last_row.old_line.unwrap_or(old_start);
    let new_end = last_row.new_line.unwrap_or(new_start);
    let old_count = old_end.saturating_sub(old_start) + 1;
    let new_count = new_end.saturating_sub(new_start) + 1;
    OutputHunk {
        old_start,
        old_count,
        new_start,
        new_count,
        rows,
    }
}

impl OutputHunk {
    pub fn reverse(mut self) -> Self {
        std::mem::swap(&mut self.old_start, &mut self.new_start);
        std::mem::swap(&mut self.old_count, &mut self.new_count);
        self.rows = self.rows.into_iter().map(OutputRow::reverse).collect();
        self
    }

    /// Aggregated line-level change counts for this hunk's rows, mirroring
    /// [`crate::counts::file_counts`] row semantics (relocations count at
    /// target side; source side is absorbed; context and separators
    /// excluded). Notes attach at file level, so `notes` is always 0 — note
    /// counts are never attributed to hunks.
    pub fn counts(&self) -> FileCounts {
        let mut counts = FileCounts::default();
        for r in &self.rows {
            match r.kind {
                RowKind::Del => counts.dels += 1,
                RowKind::Add => counts.adds += 1,
                RowKind::Mod => counts.mods += 1,
                RowKind::Mov if r.mov_side != Some(MovSide::Src) => counts.movs += 1,
                _ => {}
            }
        }
        counts
    }

    pub fn reconstruct(&self) -> Hunk {
        Hunk {
            old_start: self.old_start,
            old_count: self.old_count,
            new_start: self.new_start,
            new_count: self.new_count,
            section: String::new(),
            rows: self.rows.iter().map(OutputRow::reconstruct).collect(),
            above_ctx: 0,
            below_ctx: 0,
        }
    }

    pub fn validate_invariants(&self) -> Result<(), String> {
        self.validate_invariants_with_profile(None)
    }

    pub fn validate_invariants_with_profile(
        &self,
        profile: Option<&LangProfile>,
    ) -> Result<(), String> {
        let mut last_new = None;
        let mut last_old = None;

        for (row_idx, r) in self.rows.iter().enumerate() {
            // New line number monotonicity (strict stepwise unbroken sequence)
            if let Some(nl) = r.new_line {
                if let Some(prev) = last_new
                    && nl != prev + 1
                {
                    return Err(format!(
                        "Hunk row {row_idx}: new_line non-stepwise: expected {}, got {nl}",
                        prev + 1
                    ));
                }
                last_new = Some(nl);
            }

            // Old line number monotonicity (strict stepwise unbroken sequence)
            if let Some(ol) = r.old_line {
                if let Some(prev) = last_old
                    && ol != prev + 1
                {
                    return Err(format!(
                        "Hunk row {row_idx}: old_line non-stepwise: expected {}, got {ol}",
                        prev + 1
                    ));
                }
                last_old = Some(ol);
            }

            // Line number invariants per row kind
            match r.kind {
                RowKind::Add => {
                    if r.new_line.is_none() || r.old_line.is_some() {
                        return Err(format!(
                            "Hunk row {row_idx}: Add row invalid line numbers (new={:?}, old={:?})",
                            r.new_line, r.old_line
                        ));
                    }
                }
                RowKind::Del => {
                    if r.old_line.is_none() || r.new_line.is_some() {
                        return Err(format!(
                            "Hunk row {row_idx}: Del row invalid line numbers (new={:?}, old={:?})",
                            r.new_line, r.old_line
                        ));
                    }
                    if r.group.is_some() {
                        if r.runs
                            .iter()
                            .any(|run| run.kind != RunKind::Del && run.kind != RunKind::MovedSrc)
                        {
                            return Err(format!(
                                "Hunk row {row_idx}: peer-grouped Del row has non-Del/non-MovedSrc runs"
                            ));
                        }
                    } else if r.runs.iter().any(|run| run.kind != RunKind::Del) {
                        return Err(format!("Hunk row {row_idx}: Del row has non-Del runs"));
                    }
                }
                RowKind::Mod => {
                    if r.new_line.is_none() || r.old_line.is_none() {
                        return Err(format!(
                            "Hunk row {row_idx}: Mod row invalid line numbers (new={:?}, old={:?})",
                            r.new_line, r.old_line
                        ));
                    }
                    if r.wholesale {
                        return Err(format!("Hunk row {row_idx}: Mod row must not be wholesale"));
                    }
                }
                RowKind::Ctx => {
                    if r.new_line.is_none() || r.old_line.is_none() {
                        return Err(format!(
                            "Hunk row {row_idx}: Ctx row invalid line numbers (new={:?}, old={:?})",
                            r.new_line, r.old_line
                        ));
                    }
                    if r.has_edit_runs() && !OutputRow::is_indent_only_runs(&r.runs) {
                        return Err(format!(
                            "Hunk row {row_idx}: Ctx row has non-indent edit runs"
                        ));
                    }
                }
                RowKind::Mov => {
                    if r.mov_side == Some(MovSide::Src) {
                        if r.old_line.is_none() || r.new_line.is_some() {
                            return Err(format!(
                                "Hunk row {row_idx}: MovSrc row invalid line numbers (new={:?}, old={:?})",
                                r.new_line, r.old_line
                            ));
                        }
                    } else if r.new_line.is_none() || r.old_line.is_some() {
                        return Err(format!(
                            "Hunk row {row_idx}: MovTgt row invalid line numbers (new={:?}, old={:?})",
                            r.new_line, r.old_line
                        ));
                    }
                }
                _ => {}
            }

            // Spans bounds and ordering
            let spans = r.spans();
            let new_char_len = r.new_text().chars().count();
            let mut prev_add_end = 0;
            for &(s, e) in &spans.add {
                if s > e || e > new_char_len || s < prev_add_end {
                    return Err(format!(
                        "Hunk row {row_idx}: invalid add span [{s}..{e}] for text length {new_char_len}"
                    ));
                }
                prev_add_end = e;
            }

            let old_char_len = r.old_text().chars().count();
            let mut prev_del_end = 0;
            for &(s, e) in &spans.del {
                if s > e || e > old_char_len || s < prev_del_end {
                    return Err(format!(
                        "Hunk row {row_idx}: invalid del span [{s}..{e}] for old text length {old_char_len}"
                    ));
                }
                prev_del_end = e;
            }

            // Disk-exact invariant:
            // Forward: non-del-like runs concatenate to row.new_text()
            if r.kind == RowKind::Mod || (r.kind == RowKind::Add && r.is_peer()) {
                let kept: String = r
                    .runs
                    .iter()
                    .filter(|x| !x.kind.is_del_like())
                    .map(|x| x.text.as_str())
                    .collect();
                if kept != r.new_text() {
                    return Err(format!(
                        "Hunk row {row_idx}: forward text mismatch: kept {kept:?} != text {:?}",
                        r.new_text()
                    ));
                }
            }
            // Reverse: non-add-like runs concatenate to row.old_text()
            if r.kind == RowKind::Mod || (r.kind == RowKind::Del && r.is_peer()) {
                let rev: String = r
                    .runs
                    .iter()
                    .filter(|x| !x.kind.is_add_like())
                    .map(|x| x.text.as_str())
                    .collect();
                let old_text = r.old_text();
                if rev != old_text {
                    return Err(format!(
                        "Hunk row {row_idx}: reverse text mismatch: rev {rev:?} != old_text {old_text:?}"
                    ));
                }
            }
        }

        // Reflow groups invariant within the hunk
        self.validate_reflow_groups(profile)?;

        Ok(())
    }

    fn validate_reflow_groups(&self, _profile: Option<&LangProfile>) -> Result<(), String> {
        // Validate Peer Groups:
        // 1. Peer group atomicity: all rows with the same GroupId must form an
        //    unbroken contiguous slice.
        // 2. Peer group slots: slot indices must be strictly monotonic.
        // 3. Peer group lines: old_line and new_line must be strictly
        //    monotonic.
        // 4. Closed-economy conservation: sum(MovedSrc chars) == sum(MovedTgt
        //    chars).
        let mut peer_groups: rustc_hash::FxHashMap<GroupId, Vec<(usize, &OutputRow)>> =
            rustc_hash::FxHashMap::default();
        for (i, r) in self.rows.iter().enumerate() {
            if let Some(PeerGroup { id, .. }) = r.group {
                peer_groups.entry(id).or_default().push((i, r));
            }
        }
        for (id, members) in peer_groups {
            for window in members.windows(2) {
                if window[1].0 != window[0].0 + 1 {
                    return Err(format!(
                        "Peer group {id} atomicity violation: interrupted at row indices {} and {}",
                        window[0].0, window[1].0
                    ));
                }
            }

            let member_count = members.len();
            let mut last_old = None;
            let mut last_new = None;
            let mut group_moved_src = Vec::new();
            let mut group_moved_tgt = Vec::new();

            for (expected_slot, (_, r)) in members.iter().enumerate() {
                if let Some(PeerGroup { slot, slots, .. }) = r.group {
                    if slot != expected_slot {
                        return Err(format!(
                            "Peer group {id} slot mismatch: expected {expected_slot}, got {slot}"
                        ));
                    }
                    if slots != member_count {
                        return Err(format!(
                            "Peer group {id} slots count mismatch: declared {slots}, actual {member_count}"
                        ));
                    }
                }

                if let Some(ol) = r.old_line {
                    if let Some(prev) = last_old
                        && ol <= prev
                    {
                        return Err(format!(
                            "Peer group {id} old line {ol} <= previous old line {prev}"
                        ));
                    }
                    last_old = Some(ol);
                }

                if let Some(nl) = r.new_line {
                    if let Some(prev) = last_new
                        && nl <= prev
                    {
                        return Err(format!(
                            "Peer group {id} new line {nl} <= previous new line {prev}"
                        ));
                    }
                    last_new = Some(nl);
                }

                for run in &r.runs {
                    match run.kind {
                        RunKind::MovedSrc => {
                            group_moved_src.extend(run.text.chars().filter(|c| !c.is_whitespace()))
                        }
                        RunKind::MovedTgt => {
                            group_moved_tgt.extend(run.text.chars().filter(|c| !c.is_whitespace()))
                        }
                        _ => {}
                    }
                }
            }

            group_moved_src.sort_unstable();
            group_moved_tgt.sort_unstable();
            if group_moved_src != group_moved_tgt {
                return Err(format!(
                    "Peer group {id} character conservation mismatch: MovedSrc={:?} vs MovedTgt={:?}",
                    group_moved_src, group_moved_tgt
                ));
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests;
