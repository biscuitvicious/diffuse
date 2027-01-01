//! Path segmentation: turns a cluster path into formations and plain rows.
//!
//! A solved cluster path is decomposed into its monotone sequence of `Diag`
//! correspondences and the `K + 1` two-sided gaps `(gap.old, gap.new)` between
//! them, making segmentation invariant to arbitrary 1D `DropOld`/`DropNew`
//! tie-break ordering in mixed gaps. Membership in a formation window is
//! decided by information, never by position:
//!
//! - **Construct continuity.** Each line reduces to its unmatched leading
//!   closers and trailing openers via `UniversalDelimiterClassifier`. Skips on
//!   each side join a correspondence independently while the two sides' Dyck
//!   stacks diverge, or when one or more interior correspondences sit inside a
//!   balanced single-side enclosing frame (with multi-`Diag` frames restricted
//!   to non-brace expression wrappers); speculative extensions commit only when
//!   the two sides converge.
//! - **Unmatched salient evidence.** When a balanced correspondence does not
//!   extend by delimiter balance, adjacent skips sharing unmatched whole-symbol
//!   salient content (tracked by token multiplicity) join the window
//!   independently, guarded against verbatim pairs, symmetric block openers,
//!   and comment/code boundaries. Following deeper-indented skips drain
//!   residual donor tokens across multiple balanced lines with bounded MDL gap
//!   bridging and high-water-mark commitment.
//!
//! Everything else stays a plain deletion or addition. This is what prevents a
//! hull: rows that took part in no correspondence never become members.

use crate::text::trim_ascii_fast;

use std::ops::Range;

use diffuse_algo::{DelimiterCategory, UniversalDelimiterClassifier};
use diffuse_syntax::{
    prelude::first_word,
    profile::{LangProfile, LineCommentInfo},
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::{
    collapse::prose::{
        is_prose_boundary_wrap_in_block, is_prose_or_comment_line_with_info,
        prose_prefix_sig_in_block,
    },
    lcs::{
        DEFAULT_TOKEN_PRODUCT_CAP, merged_runs_for_evidence_with_profile_and_cap, token_is_salient,
        tokenize_line, tokenizer::is_common_keyword,
    },
    merge::RunKind,
    parse::Row,
};

use super::lattice::{ClusterPath, HunkCommentTables, SnapshotTrimSets};

/// Maximum consecutive zero-match rows that multi-row residual draining may
/// speculatively bridge while waiting for downstream conserved tokens to pay
/// off the gap's non-whitespace cost.
const MAX_RESIDUAL_GAP_ROWS: usize = 2;

/// One position of a segmented cluster, in emission order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Segment {
    /// A correspondence that stands alone: a plain modification.
    Pair { old: usize, new: usize },
    /// A formation span with at least one participating skip.
    Window {
        old: Range<usize>,
        new: Range<usize>,
    },
    /// A deletion that belongs to no formation.
    Del { old: usize },
    /// An addition that belongs to no formation.
    Add { new: usize },
}

/// Segments one solved cluster path into formations and plain rows.
pub fn segment_path(
    path: &ClusterPath,
    old_rows: &[Row],
    new_rows: &[Row],
    profile: Option<&LangProfile>,
) -> Vec<Segment> {
    segment_path_with_cap(path, old_rows, new_rows, profile, DEFAULT_TOKEN_PRODUCT_CAP)
}

pub(crate) fn segment_path_with_cap(
    path: &ClusterPath,
    old_rows: &[Row],
    new_rows: &[Row],
    profile: Option<&LangProfile>,
    token_product_cap: usize,
) -> Vec<Segment> {
    let snapshots = SnapshotTrimSets::new(None, None);
    let comments = HunkCommentTables::for_cluster_rows(old_rows, new_rows, &snapshots, profile);
    segment_path_with_comments(
        path,
        old_rows,
        new_rows,
        &comments,
        profile,
        token_product_cap,
    )
}

pub(crate) fn segment_path_with_comments(
    path: &ClusterPath,
    old_rows: &[Row],
    new_rows: &[Row],
    comments: &HunkCommentTables<'_>,
    profile: Option<&LangProfile>,
    token_product_cap: usize,
) -> Vec<Segment> {
    PathSegmenter::new(
        path,
        old_rows,
        new_rows,
        comments,
        profile,
        token_product_cap,
    )
    .segment()
}

/// Two independent ordered skip queues between consecutive `Diag` anchors.
#[derive(Clone, Debug)]
struct Gap {
    old: Range<usize>,
    new: Range<usize>,
}

/// Which side of a cluster owns an enclosing delimiter frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Old,
    New,
}

/// A segmented window over `diags[first_diag..=last_diag]` claiming `old` and
/// `new` cluster row ranges.
#[derive(Clone, Debug)]
struct WindowSpan {
    first_diag: usize,
    last_diag: usize,
    old: Range<usize>,
    new: Range<usize>,
    prose_folded: bool,
}

impl WindowSpan {
    fn single_pair(diag_idx: usize, old: usize, new: usize) -> Self {
        Self {
            first_diag: diag_idx,
            last_diag: diag_idx,
            old: old..old + 1,
            new: new..new + 1,
            prose_folded: false,
        }
    }

    fn has_skips(&self) -> bool {
        let diag_count = self.last_diag - self.first_diag + 1;
        self.old.len() > diag_count || self.new.len() > diag_count
    }
}

/// Reduced unmatched delimiters of a single line, ignoring string literals,
/// character literals, and ANSI escape sequences.
///
/// After canceling intra-line balanced pairs, a line's delimiter effect is its
/// unmatched leading closers (`closes`, left-to-right) followed by its
/// unmatched trailing openers (`opens`, left-to-right).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct LineDelims {
    closes: Vec<u8>,
    opens: Vec<u8>,
}

impl LineDelims {
    fn of(row: &Row) -> Self {
        let text = trim_ascii_fast(row.text());
        let bytes = text.as_bytes();
        let len = bytes.len();
        let mut closes = Vec::new();
        let mut opens = Vec::new();
        let mut in_str = false;
        let mut str_char = b'"';
        let mut escaped = false;
        let mut i = 0;

        while i < len {
            let b = bytes[i];
            if escaped {
                escaped = false;
                i += 1;
                continue;
            }
            if in_str {
                if b == b'\\' {
                    escaped = true;
                } else if b == str_char {
                    in_str = false;
                }
                i += 1;
                continue;
            }
            if b == 0x1b && i + 1 < len && bytes[i + 1] == b'[' {
                i += 2;
                while i < len && !bytes[i].is_ascii_alphabetic() {
                    i += 1;
                }
                if i < len {
                    i += 1;
                }
                continue;
            }
            if b == b'"' || b == b'`' {
                in_str = true;
                str_char = b;
                i += 1;
                continue;
            }
            if b == b'\'' {
                let is_char_lit = (i + 2 < len && bytes[i + 2] == b'\'')
                    || (i + 3 < len && bytes[i + 1] == b'\\' && bytes[i + 3] == b'\'');
                if is_char_lit {
                    in_str = true;
                    str_char = b'\'';
                }
                i += 1;
                continue;
            }
            let ch = text[i..].chars().next().expect("valid UTF-8 boundary");
            match UniversalDelimiterClassifier.classify_char(ch) {
                Some(DelimiterCategory::Open(id)) => opens.push(id),
                Some(DelimiterCategory::Close(id)) => {
                    if opens.last() == Some(&id) {
                        opens.pop();
                    } else {
                        closes.push(id);
                    }
                }
                _ => {}
            }
            i += ch.len_utf8();
        }

        Self { closes, opens }
    }
}

/// Precomputed per-row delimiter and salient-token tables for one path,
/// decomposed into monotone `Diag` anchors and two-sided inter-`Diag` gaps.
struct PathSegmenter<'a> {
    diags: Vec<(usize, usize)>,
    gaps: Vec<Gap>,
    old_rows: &'a [Row],
    new_rows: &'a [Row],
    profile: Option<&'a LangProfile>,
    token_product_cap: usize,
    old_tokens: Vec<FxHashMap<&'a str, usize>>,
    new_tokens: Vec<FxHashMap<&'a str, usize>>,
    old_delims: Vec<LineDelims>,
    new_delims: Vec<LineDelims>,
    old_comments: Vec<LineCommentInfo>,
    new_comments: Vec<LineCommentInfo>,
}

/// Result of attempting to extend one side forward via operator valence and
/// deeper-indented continuations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ValenceOutcome {
    /// No operator-valence or leading-continuation chain started at this head.
    None,
    /// Committed balanced extension ending exclusively at `end`.
    Extended(usize),
    /// A continuation opened a delimiter that never closed inside the gap;
    /// rolled back so downstream single-skip heuristics do not claim a
    /// half-open construct.
    Unbalanced,
}

impl<'a> PathSegmenter<'a> {
    fn new(
        path: &ClusterPath,
        old_rows: &'a [Row],
        new_rows: &'a [Row],
        comments: &HunkCommentTables<'_>,
        profile: Option<&'a LangProfile>,
        token_product_cap: usize,
    ) -> Self {
        let (diags, gaps) = decompose_path(path, old_rows.len(), new_rows.len());
        let old_comments = old_rows
            .iter()
            .map(|r| comments.old.info_for(r.old_line(), r.text(), profile))
            .collect();
        let new_comments = new_rows
            .iter()
            .map(|r| comments.new.info_for(r.new_line(), r.text(), profile))
            .collect();
        Self {
            diags,
            gaps,
            old_rows,
            new_rows,
            profile,
            token_product_cap,
            old_tokens: whole_salient_tokens(old_rows, profile),
            new_tokens: whole_salient_tokens(new_rows, profile),
            old_delims: old_rows.iter().map(LineDelims::of).collect(),
            new_delims: new_rows.iter().map(LineDelims::of).collect(),
            old_comments,
            new_comments,
        }
    }

    fn segment(&self) -> Vec<Segment> {
        let mut windows: Vec<WindowSpan> = Vec::new();
        let mut floor_old = 0usize;
        let mut floor_new = 0usize;
        let mut p = 0usize;

        while p < self.diags.len() {
            let gap_in = &self.gaps[p];
            let f_old = floor_old.max(gap_in.old.start);
            let f_new = floor_new.max(gap_in.new.start);

            let win = if self.is_blank_pair(p) {
                let (o, n) = self.diags[p];
                WindowSpan::single_pair(p, o, n)
            } else {
                self.build_window(p, f_old, f_new)
            };

            floor_old = win.old.end;
            floor_new = win.new.end;
            p = win.last_diag + 1;
            windows.push(win);
        }

        self.emit_segments(&windows)
    }

    fn is_blank_pair(&self, diag_idx: usize) -> bool {
        let (o, n) = self.diags[diag_idx];
        is_blank(&self.old_rows[o]) && is_blank(&self.new_rows[n])
    }

    fn side_rows(&self, side: Side) -> &'a [Row] {
        match side {
            Side::Old => self.old_rows,
            Side::New => self.new_rows,
        }
    }

    fn side_delims(&self, side: Side) -> &[LineDelims] {
        match side {
            Side::Old => &self.old_delims,
            Side::New => &self.new_delims,
        }
    }

    fn side_tokens(&self, side: Side) -> &[FxHashMap<&'a str, usize>] {
        match side {
            Side::Old => &self.old_tokens,
            Side::New => &self.new_tokens,
        }
    }

    fn gap_side(&self, gap_idx: usize, side: Side) -> Range<usize> {
        match side {
            Side::Old => self.gaps[gap_idx].old.clone(),
            Side::New => self.gaps[gap_idx].new.clone(),
        }
    }

    fn side_comments(&self, side: Side) -> &[LineCommentInfo] {
        match side {
            Side::Old => &self.old_comments,
            Side::New => &self.new_comments,
        }
    }

    /// Comment/code parity: never absorb a code skip into a comment pair or a
    /// comment skip into a code pair (Markdown `#` headings are prose, not
    /// code-vs-comment transitions).
    fn comment_parity_ok(&self, side: Side, skip: usize, ao: usize, an: usize) -> bool {
        if let Some(p) = self.profile
            && !p.markdown
        {
            let head_old_comment = self.old_comments[ao].is_comment_only;
            let head_new_comment = self.new_comments[an].is_comment_only;
            let skip_comment = self.side_comments(side)[skip].is_comment_only;
            if head_old_comment == head_new_comment && skip_comment != head_old_comment {
                return false;
            }
        }
        true
    }

    fn shares_unmatched_salient(&self, side: Side, skip: usize, ao: usize, an: usize) -> bool {
        if trim_ascii_fast(self.old_rows[ao].text()) == trim_ascii_fast(self.new_rows[an].text()) {
            return false;
        }
        if !self.comment_parity_ok(side, skip, ao, an) {
            return false;
        }
        let (skip_tokens, donor_tokens, kept_tokens) = match side {
            Side::Old => (
                &self.old_tokens[skip],
                &self.new_tokens[an],
                &self.old_tokens[ao],
            ),
            Side::New => (
                &self.new_tokens[skip],
                &self.old_tokens[ao],
                &self.new_tokens[an],
            ),
        };
        let candidates: FxHashSet<&str> = skip_tokens
            .keys()
            .copied()
            .filter(|&w| {
                let donor_count = donor_tokens.get(w).copied().unwrap_or(0);
                let kept_count = kept_tokens.get(w).copied().unwrap_or(0);
                donor_count > kept_count
            })
            .collect();
        if candidates.is_empty() {
            return false;
        }
        has_unexplained_whole_identifier(
            side,
            self.old_rows[ao].text(),
            self.new_rows[an].text(),
            &candidates,
            self.profile,
            self.token_product_cap,
        )
    }

    /// Whole salient donor-token multiplicities on the opposite side of
    /// `(ao, an)` that remain completely inside unexplained edit runs of the
    /// pair's 1D alignment.
    fn unexplained_residual_counts(
        &self,
        side: Side,
        ao: usize,
        an: usize,
    ) -> FxHashMap<&'a str, usize> {
        let mut residual = FxHashMap::default();
        if trim_ascii_fast(self.old_rows[ao].text()) == trim_ascii_fast(self.new_rows[an].text()) {
            return residual;
        }
        let (donor_text, donor_tokens, kept_tokens) = match side {
            Side::Old => (
                self.new_rows[an].text(),
                &self.new_tokens[an],
                &self.old_tokens[ao],
            ),
            Side::New => (
                self.old_rows[ao].text(),
                &self.old_tokens[ao],
                &self.new_tokens[an],
            ),
        };
        let deficits: FxHashMap<&'a str, usize> = donor_tokens
            .iter()
            .filter_map(|(&w, &donor_count)| {
                let kept_count = kept_tokens.get(w).copied().unwrap_or(0);
                (donor_count > kept_count).then(|| (w, donor_count - kept_count))
            })
            .collect();
        if deficits.is_empty() {
            return residual;
        }
        let covered = donor_unexplained_mask(
            side,
            self.old_rows[ao].text(),
            self.new_rows[an].text(),
            self.profile,
            self.token_product_cap,
        );
        for (start, end, word) in whole_identifier_spans(donor_text) {
            if let Some(&deficit) = deficits.get(word)
                && covered[start..end].iter().all(|&b| b)
            {
                let entry = residual.entry(word).or_insert(0);
                if *entry < deficit {
                    *entry += 1;
                }
            }
        }
        residual
    }

    fn salient_preceding_skip(
        &self,
        side: Side,
        p: usize,
        floor: usize,
        ao: usize,
        an: usize,
    ) -> Option<usize> {
        let gap_end = self.gap_side(p, side).end;
        if gap_end <= floor {
            return None;
        }
        let skip = gap_end - 1;
        (!is_blank(&self.side_rows(side)[skip])
            && self.shares_unmatched_salient(side, skip, ao, an))
        .then_some(skip)
    }

    /// Scans forward from `gaps[p + 1]` on `side`, draining unexplained whole
    /// salient tokens from the opposite head row. Same-indent, dedented, and
    /// prose heads keep the single-skip rule; deeper-indented code heads scan
    /// across balanced lines, bridging up to `MAX_RESIDUAL_GAP_ROWS`
    /// consecutive zero-match rows only when subsequent conserved tokens pay
    /// off their non-whitespace cost, and commit strictly at the high-water
    /// mark.
    fn salient_following_end(&self, side: Side, p: usize, ao: usize, an: usize) -> Option<usize> {
        let gap = self.gap_side(p + 1, side);
        if gap.is_empty() {
            return None;
        }
        let rows = self.side_rows(side);
        let first_row = &rows[gap.start];
        if is_blank(first_row) || !self.comment_parity_ok(side, gap.start, ao, an) {
            return None;
        }
        let mut residual = self.unexplained_residual_counts(side, ao, an);
        if residual.is_empty() {
            return None;
        }
        let side_tokens = self.side_tokens(side);
        let head_idx = match side {
            Side::Old => ao,
            Side::New => an,
        };
        let head_text = rows[head_idx].text();
        let head_info = self.side_comments(side)[head_idx];
        let head_indent = indent_columns(head_text);
        if indent_columns(first_row.text()) <= head_indent
            || is_prose_or_comment_line_with_info(head_text, self.profile, head_info)
        {
            return (drain_row_tokens(&side_tokens[gap.start], &mut residual) > 0)
                .then_some(gap.start + 1);
        }

        let delims = self.side_delims(side);
        let mut remaining_tokens: usize = residual.values().sum();
        let mut delim_stack: Vec<u8> = Vec::new();
        let mut committed_end = gap.start;
        let mut pending_gap_rows = 0usize;
        let mut pending_gap_nws = 0usize;
        let mut recovered_since_gap = 0usize;
        let mut unit_rows = 0usize;
        let mut unit_nws = 0usize;
        let mut unit_recovered = 0usize;
        let mut idx = gap.start;

        while idx < gap.end {
            let row = &rows[idx];
            let text = row.text();
            if is_blank(row) || !self.comment_parity_ok(side, idx, ao, an) {
                break;
            }
            if delim_stack.is_empty() {
                let indent = indent_columns(text);
                if indent <= head_indent {
                    if committed_end > gap.start
                        && indent == head_indent
                        && is_allman_block_opener(text, &delims[idx])
                    {
                        return None;
                    }
                    break;
                }
                if idx > gap.start && self.profile.is_some_and(|prof| prof.is_decl_break(text)) {
                    break;
                }
            }
            if !apply_delims_forward(&mut delim_stack, &delims[idx]) {
                break;
            }
            let drained = drain_row_tokens(&side_tokens[idx], &mut residual);
            if idx == gap.start
                && delim_stack.is_empty()
                && self.profile.is_some_and(|prof| prof.is_decl_break(text))
            {
                return (drained > 0).then_some(gap.start + 1);
            }
            if drained > 0 {
                remaining_tokens = residual.values().sum();
            }
            unit_rows += 1;
            unit_nws += non_ws_chars(text);
            unit_recovered += drained;
            idx += 1;

            if delim_stack.is_empty() {
                if unit_recovered > 0 {
                    recovered_since_gap += unit_recovered;
                    if pending_gap_nws == 0 || recovered_since_gap >= pending_gap_nws {
                        committed_end = idx;
                        pending_gap_rows = 0;
                        pending_gap_nws = 0;
                        recovered_since_gap = 0;
                    }
                } else {
                    pending_gap_rows += unit_rows;
                    pending_gap_nws += unit_nws;
                    if pending_gap_rows > MAX_RESIDUAL_GAP_ROWS {
                        break;
                    }
                }
                unit_rows = 0;
                unit_nws = 0;
                unit_recovered = 0;
                if remaining_tokens == 0 {
                    if idx < gap.end
                        && !is_blank(&rows[idx])
                        && indent_columns(rows[idx].text()) == head_indent
                        && is_allman_block_opener(rows[idx].text(), &delims[idx])
                    {
                        return None;
                    }
                    break;
                }
            }
        }

        (committed_end > gap.start).then_some(committed_end)
    }

    /// Computes the maximal window starting at correspondence `p`, bounded on
    /// the left by `(floor_old, floor_new)` within `gaps[p]`.
    fn build_window(&self, p: usize, floor_old: usize, floor_new: usize) -> WindowSpan {
        let (ao, an) = self.diags[p];
        let mut old_start = ao;
        let mut new_start = an;
        let mut old_end = ao + 1;
        let mut new_end = an + 1;
        let mut last_diag = p;

        // 1. Backwards: close leading unmatched closers that differ between the
        //    two sides of row `p`, scanning `gaps[p].old` and `gaps[p].new`
        //    independently so unrelated opposite-side skips are never absorbed.
        let bwd_old = &self.old_delims[ao].closes;
        let bwd_new = &self.new_delims[an].closes;
        if bwd_old != bwd_new
            && let Some((os, ns)) =
                self.converge_backward(p, floor_old, floor_new, bwd_old, bwd_new)
        {
            old_start = os;
            new_start = ns;
        }

        // 2. Forwards: extend while trailing opener stacks differ, first within
        //    `gaps[p + 1]` independently per side, then tentatively folding
        //    subsequent correspondences if still open.
        let fwd_old = &self.old_delims[ao].opens;
        let fwd_new = &self.new_delims[an].opens;
        if fwd_old != fwd_new {
            if let Some((oe, ne)) = self.converge_forward(p + 1, fwd_old, fwd_new) {
                old_end = oe;
                new_end = ne;
            } else if p + 1 < self.diags.len()
                && let Some((end_diag, oe, ne)) = self.fold_multi_pair(p, fwd_old, fwd_new)
            {
                last_diag = end_diag;
                old_end = oe;
                new_end = ne;
            }
        }

        let delim_extended = old_start < ao
            || new_start < an
            || old_end > ao + 1
            || new_end > an + 1
            || last_diag > p;

        // 3. Enclosing frame: claim an `old`-only or `new`-only balanced outer
        //    delimiter frame spanning one or more interior `Diag` steps while
        //    leaving unrelated opposite-side skips outside the window.
        if !delim_extended
            && bwd_old == bwd_new
            && fwd_old == fwd_new
            && let Some(frame) = self.try_enclosing_frame(p, floor_old, floor_new)
        {
            return frame;
        }

        // 3.5. Per-language operator valence & deeper-indented continuation:
        //      when bracket stacks agree on both sides of a non-verbatim code
        //      correspondence, follow unsatisfied trailing operators (from the
        //      active language profile) and leading continuation operators
        //      across deeper-indented lines inside `gaps[p + 1]`, committing
        //      only when any nested delimiters close cleanly.
        let is_symmetric_opener = !fwd_old.is_empty() && fwd_old == fwd_new;
        let is_symmetric_closer = !bwd_old.is_empty() && bwd_old == bwd_new;
        let mut val_old = ValenceOutcome::None;
        let mut val_new = ValenceOutcome::None;
        if !delim_extended
            && !is_symmetric_opener
            && trim_ascii_fast(self.old_rows[ao].text())
                != trim_ascii_fast(self.new_rows[an].text())
            && let Some(prof) = self.profile
            && !self.old_comments[ao].is_comment_only
            && !self.new_comments[an].is_comment_only
        {
            val_old = self.scan_valence_forward(Side::Old, p, ao, ao, an, prof);
            val_new = self.scan_valence_forward(Side::New, p, an, ao, an, prof);
            if let ValenceOutcome::Extended(oe) = val_old {
                old_end = oe;
            }
            if let ValenceOutcome::Extended(ne) = val_new {
                new_end = ne;
            }
        }

        // 3.75. Prose/comment cross-`Diag` boundary-wrap folding: chain
        //       consecutive prose/comment correspondences inside the same
        //       paragraph (matching indent & comment/blockquote prefix, no
        //       blank lines, at most 2 prose gap rows per side) whenever an
        //       unmatched tail wraps onto the opposite head.
        let mut prose_folded = false;
        if !delim_extended
            && val_old == ValenceOutcome::None
            && val_new == ValenceOutcome::None
            && let Some((end_diag, oe, ne)) = self.fold_prose_boundary_wraps(p)
        {
            last_diag = end_diag;
            old_end = oe;
            new_end = ne;
            prose_folded = true;
        }

        // 4. Unmatched salient evidence: when delimiter balance did not extend
        //    the correspondence, check the immediately adjacent skip on each
        //    side independently (invariant to 1D `DropOld`/`DropNew` order).
        //    Following skips attach to `last_diag` so trailing skips stay
        //    connected to the tail of a folded prose wrap chain.
        if !delim_extended && !is_symmetric_closer {
            if let Some(so) = self.salient_preceding_skip(Side::Old, p, floor_old, ao, an) {
                old_start = so;
            }
            if let Some(sn) = self.salient_preceding_skip(Side::New, p, floor_new, ao, an) {
                new_start = sn;
            }
        }
        let (tail_o, tail_n) = self.diags[last_diag];
        let tail_sym_opener = !self.old_delims[tail_o].opens.is_empty()
            && self.old_delims[tail_o].opens == self.new_delims[tail_n].opens;
        let tail_sym_block_open = self.profile.is_some_and(|prof| {
            prof.is_block_open(self.old_rows[tail_o].text())
                && prof.is_block_open(self.new_rows[tail_n].text())
        });
        if !delim_extended && !tail_sym_opener && !tail_sym_block_open {
            if (prose_folded || val_old != ValenceOutcome::Unbalanced)
                && let Some(oe) = self.salient_following_end(Side::Old, last_diag, tail_o, tail_n)
            {
                old_end = old_end.max(oe);
            }
            if (prose_folded || val_new != ValenceOutcome::Unbalanced)
                && let Some(ne) = self.salient_following_end(Side::New, last_diag, tail_o, tail_n)
            {
                new_end = new_end.max(ne);
            }
        }

        WindowSpan {
            first_diag: p,
            last_diag,
            old: old_start..old_end,
            new: new_start..new_end,
            prose_folded,
        }
    }

    /// Chains consecutive prose/comment `Diag` pairs starting at `seed_diag`
    /// while each adjacent pair exhibits a directional boundary wrap inside the
    /// same comment/blockquote paragraph.
    fn fold_prose_boundary_wraps(&self, seed_diag: usize) -> Option<(usize, usize, usize)> {
        let mut cur_q = seed_diag;
        while cur_q + 1 < self.diags.len() {
            let (co, cn) = self.diags[cur_q];
            let (no, nn) = self.diags[cur_q + 1];
            if self.is_blank_pair(cur_q + 1) {
                break;
            }
            let co_text = self.old_rows[co].text();
            let cn_text = self.new_rows[cn].text();
            let no_text = self.old_rows[no].text();
            let nn_text = self.new_rows[nn].text();
            let co_info = self.old_comments[co];
            let cn_info = self.new_comments[cn];
            let no_info = self.old_comments[no];
            let nn_info = self.new_comments[nn];
            if !is_prose_or_comment_line_with_info(co_text, self.profile, co_info)
                || !is_prose_or_comment_line_with_info(cn_text, self.profile, cn_info)
                || !is_prose_or_comment_line_with_info(no_text, self.profile, no_info)
                || !is_prose_or_comment_line_with_info(nn_text, self.profile, nn_info)
            {
                break;
            }
            let gap = &self.gaps[cur_q + 1];
            if gap.old.len() > 2 || gap.new.len() > 2 {
                break;
            }
            let gap_is_prose = gap.old.clone().all(|i| {
                is_prose_or_comment_line_with_info(
                    self.old_rows[i].text(),
                    self.profile,
                    self.old_comments[i],
                )
            }) && gap.new.clone().all(|i| {
                is_prose_or_comment_line_with_info(
                    self.new_rows[i].text(),
                    self.profile,
                    self.new_comments[i],
                )
            });
            if !gap_is_prose {
                break;
            }
            if prose_prefix_sig_in_block(co_text, self.profile, co_info.in_block_comment)
                != prose_prefix_sig_in_block(no_text, self.profile, no_info.in_block_comment)
                || prose_prefix_sig_in_block(cn_text, self.profile, cn_info.in_block_comment)
                    != prose_prefix_sig_in_block(nn_text, self.profile, nn_info.in_block_comment)
            {
                break;
            }
            if !is_prose_boundary_wrap_in_block(
                (co_text, co_info.in_block_comment),
                (cn_text, cn_info.in_block_comment),
                (no_text, no_info.in_block_comment),
                (nn_text, nn_info.in_block_comment),
                self.profile,
            ) {
                break;
            }
            cur_q += 1;
        }
        (cur_q > seed_diag).then(|| {
            let (no, nn) = self.diags[cur_q];
            (cur_q, no + 1, nn + 1)
        })
    }

    /// Scans forward within `gaps[p + 1]` on `side` for deeper-indented
    /// continuations authorized by the active language profile's trailing or
    /// leading continuation operators. Speculatively absorbs nested bracketed
    /// constructs on the RHS and commits only at balanced delimiter points that
    /// carry unmatched content evidence against the opposite head row.
    fn scan_valence_forward(
        &self,
        side: Side,
        p: usize,
        head_idx: usize,
        ao: usize,
        an: usize,
        profile: &LangProfile,
    ) -> ValenceOutcome {
        let gap = self.gap_side(p + 1, side);
        if gap.is_empty() {
            return ValenceOutcome::None;
        }
        let rows = self.side_rows(side);
        let delims = self.side_delims(side);
        let head_indent = indent_columns(rows[head_idx].text());
        let mut prev_idx = head_idx;
        let mut delim_stack: Vec<u8> = Vec::new();
        let mut committed_end = gap.start;
        let mut saw_unbalanced = false;
        let mut idx = gap.start;

        while idx < gap.end {
            let row = &rows[idx];
            let text = row.text();
            if is_blank(row) || self.side_comments(side)[idx].is_comment_only {
                break;
            }
            if delim_stack.is_empty() {
                let indent = indent_columns(text);
                if indent <= head_indent {
                    // A same-indent block opener (e.g. an Allman `{` following
                    // a multi-line `if ... && ...` condition header) means the
                    // scanned continuation lines are an unclosed block header
                    // rather than a standalone expression; roll back cleanly.
                    if committed_end > gap.start
                        && indent == head_indent
                        && is_allman_block_opener(text, &delims[idx])
                    {
                        return ValenceOutcome::Unbalanced;
                    }
                    break;
                }
                if idx > gap.start && trim_ascii_fast(rows[prev_idx].text()).ends_with(';') {
                    break;
                }
                if first_word(trim_ascii_fast(text)).is_some_and(|w| {
                    profile.is_declaration_keyword(w) && w != "function" && w != "func"
                }) {
                    break;
                }
                let prev_open = profile.has_open_trailing_operator(rows[prev_idx].text());
                let cur_cont = profile.has_leading_continuation_operator(text);
                if !(prev_open || cur_cont) {
                    break;
                }
            }
            if !apply_delims_forward(&mut delim_stack, &delims[idx]) {
                break;
            }
            prev_idx = idx;
            idx += 1;
            if delim_stack.is_empty() {
                committed_end = idx;
            } else {
                saw_unbalanced = true;
            }
        }

        if committed_end > gap.start {
            if self.valence_span_has_evidence(side, gap.start..committed_end, ao, an, profile) {
                ValenceOutcome::Extended(committed_end)
            } else {
                ValenceOutcome::None
            }
        } else if saw_unbalanced {
            ValenceOutcome::Unbalanced
        } else {
            ValenceOutcome::None
        }
    }

    /// Information-conservation gate for operator-valence continuations: an
    /// indented continuation span represents a reflow (rather than a brand-new
    /// replacement expression) only when it shares unmatched content with the
    /// opposite head row — either a salient word match or an exact unmatched
    /// alphanumeric token (identifiers, literals, numbers; excluding bare
    /// punctuation and control-flow/declaration keywords).
    fn valence_span_has_evidence(
        &self,
        side: Side,
        span: Range<usize>,
        ao: usize,
        an: usize,
        profile: &LangProfile,
    ) -> bool {
        for skip in span.clone() {
            if self.shares_unmatched_salient(side, skip, ao, an) {
                return true;
            }
        }
        let (same_head, opp_head) = match side {
            Side::Old => (self.old_rows[ao].text(), self.new_rows[an].text()),
            Side::New => (self.new_rows[an].text(), self.old_rows[ao].text()),
        };
        let same_alnum = alnum_token_counts(same_head);
        let opp_alnum = alnum_token_counts(opp_head);
        let rows = self.side_rows(side);
        for skip in span {
            for tok in tokenize_line(rows[skip].text()) {
                if !tok.chars().any(char::is_alphanumeric)
                    || profile.is_control_flow(tok)
                    || profile.is_declaration_keyword(tok)
                {
                    continue;
                }
                let opp_count = opp_alnum.get(tok).copied().unwrap_or(0);
                let same_count = same_alnum.get(tok).copied().unwrap_or(0);
                if opp_count > same_count {
                    return true;
                }
            }
        }
        false
    }

    /// Scans backward within `gaps[gap_idx]` (bounded by
    /// `floor_old`/`floor_new`) to make `bwd_old` and `bwd_new` converge
    /// without pulling unrelated opposite-side skips into a single-side
    /// delimiter closure.
    fn converge_backward(
        &self,
        gap_idx: usize,
        floor_old: usize,
        floor_new: usize,
        bwd_old: &[u8],
        bwd_new: &[u8],
    ) -> Option<(usize, usize)> {
        let gap = &self.gaps[gap_idx];
        let common = common_suffix_len(bwd_old, bwd_new);
        let common_slice = &bwd_old[bwd_old.len() - common..];
        converge_gap_sides(
            bwd_old,
            bwd_new,
            common_slice,
            (gap.old.end, gap.new.end),
            |target| self.scan_side_backward(Side::Old, floor_old..gap.old.end, bwd_old, target),
            |target| self.scan_side_backward(Side::New, floor_new..gap.new.end, bwd_new, target),
        )
    }

    fn scan_side_backward(
        &self,
        side: Side,
        range: Range<usize>,
        start_closes: &[u8],
        target_closes: &[u8],
    ) -> Option<usize> {
        let rows = self.side_rows(side);
        let delims = self.side_delims(side);
        let mut stack = start_closes.to_vec();
        let mut idx = range.end;
        while idx > range.start && stack != target_closes {
            let prev = idx - 1;
            if is_blank(&rows[prev]) || !apply_delims_backward(&mut stack, &delims[prev]) {
                return None;
            }
            idx = prev;
        }
        (stack == target_closes).then_some(idx)
    }

    /// Scans forward within `gaps[gap_idx]` to make `fwd_old` and `fwd_new`
    /// converge without pulling unrelated opposite-side skips into a
    /// single-side delimiter closure.
    fn converge_forward(
        &self,
        gap_idx: usize,
        fwd_old: &[u8],
        fwd_new: &[u8],
    ) -> Option<(usize, usize)> {
        let gap = &self.gaps[gap_idx];
        let common = common_prefix_len(fwd_old, fwd_new);
        let common_slice = &fwd_old[..common];
        converge_gap_sides(
            fwd_old,
            fwd_new,
            common_slice,
            (gap.old.start, gap.new.start),
            |target| self.scan_side_forward(Side::Old, gap.old.clone(), fwd_old, target),
            |target| self.scan_side_forward(Side::New, gap.new.clone(), fwd_new, target),
        )
    }

    fn scan_side_forward(
        &self,
        side: Side,
        range: Range<usize>,
        start_opens: &[u8],
        target_opens: &[u8],
    ) -> Option<usize> {
        let rows = self.side_rows(side);
        let delims = self.side_delims(side);
        let mut stack = start_opens.to_vec();
        let mut idx = range.start;
        while idx < range.end && stack != target_opens {
            if is_blank(&rows[idx]) || !apply_delims_forward(&mut stack, &delims[idx]) {
                return None;
            }
            idx += 1;
        }
        (stack == target_opens).then_some(idx)
    }

    /// Detects an `old`-only or `new`-only balanced outer delimiter frame
    /// starting in `gaps[p]` and closing in `gaps[q + 1]` across one or more
    /// interior `Diag` steps (`p..=q`), while leaving unrelated skips on the
    /// opposite side outside the window.
    fn try_enclosing_frame(
        &self,
        p: usize,
        floor_old: usize,
        floor_new: usize,
    ) -> Option<WindowSpan> {
        self.try_enclosing_frame_side(Side::Old, p, floor_old)
            .or_else(|| self.try_enclosing_frame_side(Side::New, p, floor_new))
    }

    fn try_enclosing_frame_side(&self, side: Side, p: usize, floor: usize) -> Option<WindowSpan> {
        let gap_in = self.gap_side(p, side);
        let rows = self.side_rows(side);
        let delims = self.side_delims(side);

        // Collect candidate opener rows in `floor..gap_in.end` before any blank
        // line, ordered outermost first.
        let mut candidates = Vec::new();
        let mut j = gap_in.end;
        while j > floor {
            let prev = j - 1;
            if is_blank(&rows[prev]) {
                break;
            }
            if !delims[prev].opens.is_empty() {
                candidates.push(prev);
            }
            j = prev;
        }
        candidates.reverse();

        let brace_id = match UniversalDelimiterClassifier.classify_char('{') {
            Some(DelimiterCategory::Open(id)) => Some(id),
            _ => None,
        };

        for op_start in candidates {
            let Some(enc_stack) = open_frame_stack(&delims[op_start..gap_in.end]) else {
                continue;
            };

            // Multi-`Diag` enclosing frames are restricted to expression
            // wrappers (`(`, `[`), never `{` statement blocks (`for`/`while`/
            // `if`/`fn` bodies), so unwrapping a multi-statement control-flow
            // block never drags its entire body into one giant formation.
            let max_q = if brace_id.is_some_and(|id| enc_stack.contains(&id)) {
                p + 1
            } else {
                self.diags.len()
            };

            let (mut old_stack, mut new_stack) = match side {
                Side::Old => (enc_stack, Vec::new()),
                Side::New => (Vec::new(), enc_stack),
            };

            for q in p..max_q {
                if q > p && !self.apply_full_gap_fwd(q, &mut old_stack, &mut new_stack) {
                    break;
                }
                if self.is_blank_pair(q) {
                    break;
                }
                let (qo, qn) = self.diags[q];
                if !apply_delims_forward(&mut old_stack, &self.old_delims[qo])
                    || !apply_delims_forward(&mut new_stack, &self.new_delims[qn])
                {
                    break;
                }

                // Check whether the frame side closes cleanly in `gaps[q + 1]`.
                let gap_out = self.gap_side(q + 1, side);
                let (frame_stack, other_stack) = match side {
                    Side::Old => (&old_stack, &new_stack),
                    Side::New => (&new_stack, &old_stack),
                };
                if let Some(close_end) =
                    self.scan_side_forward(side, gap_out.clone(), frame_stack, other_stack)
                    && (close_end > gap_out.start || q > p)
                {
                    let (p_old, p_new) = self.diags[p];
                    let (old, new) = match side {
                        Side::Old => (op_start..close_end, p_new..qn + 1),
                        Side::New => (p_old..qo + 1, op_start..close_end),
                    };
                    return Some(WindowSpan {
                        first_diag: p,
                        last_diag: q,
                        old,
                        new,
                        prose_folded: false,
                    });
                }
            }
        }
        None
    }

    fn apply_full_gap_fwd(
        &self,
        gap_idx: usize,
        old_stack: &mut Vec<u8>,
        new_stack: &mut Vec<u8>,
    ) -> bool {
        let gap = &self.gaps[gap_idx];
        for o in gap.old.clone() {
            if is_blank(&self.old_rows[o]) || !apply_delims_forward(old_stack, &self.old_delims[o])
            {
                return false;
            }
        }
        for n in gap.new.clone() {
            if is_blank(&self.new_rows[n]) || !apply_delims_forward(new_stack, &self.new_delims[n])
            {
                return false;
            }
        }
        true
    }

    /// Tentatively absorbs subsequent correspondences while the two sides'
    /// opener stacks remain divergent, returning `(last_diag, old_end,
    /// new_end)` only if they converge cleanly.
    fn fold_multi_pair(
        &self,
        seed_diag: usize,
        start_old: &[u8],
        start_new: &[u8],
    ) -> Option<(usize, usize, usize)> {
        let mut tent_old = start_old.to_vec();
        let mut tent_new = start_new.to_vec();

        for q in (seed_diag + 1)..self.diags.len() {
            if !self.apply_full_gap_fwd(q, &mut tent_old, &mut tent_new) {
                return None;
            }
            if tent_old == tent_new {
                let prev_gap = &self.gaps[q];
                return Some((q - 1, prev_gap.old.end, prev_gap.new.end));
            }
            if self.is_blank_pair(q) {
                return None;
            }
            let (qo, qn) = self.diags[q];
            if !apply_delims_forward(&mut tent_old, &self.old_delims[qo])
                || !apply_delims_forward(&mut tent_new, &self.new_delims[qn])
            {
                return None;
            }
            if tent_old == tent_new {
                return Some((q, qo + 1, qn + 1));
            }
            if let Some((oe, ne)) = self.converge_forward(q + 1, &tent_old, &tent_new) {
                return Some((q, oe, ne));
            }
        }
        None
    }

    /// Emits segments in canonical order: unclaimed deletions before unclaimed
    /// additions in every gap between windows, plain `Pair`s for skip-free
    /// windows, and `Window`s for formations carrying at least one skip.
    fn emit_segments(&self, windows: &[WindowSpan]) -> Vec<Segment> {
        let mut segments = Vec::new();
        let (mut oi, mut ni) = (0usize, 0usize);

        for win in windows {
            while oi < win.old.start {
                segments.push(Segment::Del { old: oi });
                oi += 1;
            }
            while ni < win.new.start {
                segments.push(Segment::Add { new: ni });
                ni += 1;
            }

            if win.has_skips() || win.prose_folded {
                segments.push(Segment::Window {
                    old: win.old.clone(),
                    new: win.new.clone(),
                });
            } else {
                for &(old, new) in &self.diags[win.first_diag..=win.last_diag] {
                    segments.push(Segment::Pair { old, new });
                }
            }
            oi = win.old.end;
            ni = win.new.end;
        }

        while oi < self.old_rows.len() {
            segments.push(Segment::Del { old: oi });
            oi += 1;
        }
        while ni < self.new_rows.len() {
            segments.push(Segment::Add { new: ni });
            ni += 1;
        }

        segments
    }
}

fn decompose_path(
    path: &ClusterPath,
    old_len: usize,
    new_len: usize,
) -> (Vec<(usize, usize)>, Vec<Gap>) {
    let diags = path.diag_pairs();
    let mut gaps = Vec::with_capacity(diags.len() + 1);
    let (mut prev_o, mut prev_n) = (0usize, 0usize);
    for &(do_idx, dn_idx) in &diags {
        gaps.push(Gap {
            old: prev_o..do_idx,
            new: prev_n..dn_idx,
        });
        prev_o = do_idx + 1;
        prev_n = dn_idx + 1;
    }
    gaps.push(Gap {
        old: prev_o..old_len,
        new: prev_n..new_len,
    });
    (diags, gaps)
}

/// Resolves a stack divergence `(old_stack, new_stack)` whose shared base is
/// `common_slice` (a common suffix backward or common prefix forward) by
/// trying: (1) closing the excess side(s), (2) letting the shorter side catch
/// up, and (3) closing both sides independently down to `common_slice`.
fn converge_gap_sides(
    old_stack: &[u8],
    new_stack: &[u8],
    common_slice: &[u8],
    unchanged: (usize, usize),
    mut scan_old: impl FnMut(&[u8]) -> Option<usize>,
    mut scan_new: impl FnMut(&[u8]) -> Option<usize>,
) -> Option<(usize, usize)> {
    let common = common_slice.len();
    // 1. Prefer closing the side(s) with excess unmatched delimiters.
    if old_stack.len() > common
        && let Some(o) = scan_old(new_stack)
    {
        return Some((o, unchanged.1));
    }
    if new_stack.len() > common
        && let Some(n) = scan_new(old_stack)
    {
        return Some((unchanged.0, n));
    }
    // 2. Otherwise allow the shorter side to catch up (e.g. a reflowed `{` or
    //    `=> {` moved onto an adjacent line).
    if old_stack.len() == common
        && let Some(o) = scan_old(new_stack)
    {
        return Some((o, unchanged.1));
    }
    if new_stack.len() == common
        && let Some(n) = scan_new(old_stack)
    {
        return Some((unchanged.0, n));
    }
    // 3. Finally, close both sides independently down to their shared base.
    if old_stack.len() > common
        && new_stack.len() > common
        && let Some(o) = scan_old(common_slice)
        && let Some(n) = scan_new(common_slice)
    {
        return Some((o, n));
    }
    None
}

/// Accumulates the strictly-open delimiter stack across a candidate frame
/// prefix, returning `None` if any row closes outside the frame or empties it.
fn open_frame_stack(delims: &[LineDelims]) -> Option<Vec<u8>> {
    let mut stack = Vec::new();
    for delim in delims {
        if !apply_delims_forward(&mut stack, delim) || stack.is_empty() {
            return None;
        }
    }
    (!stack.is_empty()).then_some(stack)
}

fn common_prefix_len(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b.iter()).take_while(|(x, y)| x == y).count()
}

fn common_suffix_len(a: &[u8], b: &[u8]) -> usize {
    a.iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count()
}

/// Byte-indexed mask marking unexplained edit runs (`Add` for `Side::Old`,
/// `Del` for `Side::New`) on the donor side of `(old_anchor, new_anchor)`.
fn donor_unexplained_mask(
    side: Side,
    old_anchor: &str,
    new_anchor: &str,
    profile: Option<&LangProfile>,
    token_product_cap: usize,
) -> Vec<bool> {
    let (donor_text, target_kind, on_donor_side): (&str, RunKind, fn(RunKind) -> bool) = match side
    {
        Side::Old => (new_anchor, RunKind::Add, |k| !k.is_del_like()),
        Side::New => (old_anchor, RunKind::Del, |k| !k.is_add_like()),
    };
    let runs = merged_runs_for_evidence_with_profile_and_cap(
        old_anchor,
        new_anchor,
        profile,
        token_product_cap,
    );
    let mut covered = vec![false; donor_text.len()];
    let mut off = 0usize;
    for r in &runs {
        if on_donor_side(r.kind) {
            let len = r.text.len();
            if r.kind == target_kind {
                let end = (off + len).min(covered.len());
                for b in &mut covered[off..end] {
                    *b = true;
                }
            }
            off += len;
        }
    }
    covered
}

/// Returns `true` when at least one whole-identifier occurrence in `candidates`
/// on the donor side of `(old_anchor, new_anchor)` lies completely inside
/// unexplained edit runs (`Add` for `Side::Old`, `Del` for `Side::New`) of the
/// pair's 1D alignment, ruling out partially-matched compound renames.
fn has_unexplained_whole_identifier(
    side: Side,
    old_anchor: &str,
    new_anchor: &str,
    candidates: &FxHashSet<&str>,
    profile: Option<&LangProfile>,
    token_product_cap: usize,
) -> bool {
    let donor_text = match side {
        Side::Old => new_anchor,
        Side::New => old_anchor,
    };
    let covered = donor_unexplained_mask(side, old_anchor, new_anchor, profile, token_product_cap);
    whole_identifier_spans(donor_text).any(|(start, end, word)| {
        candidates.contains(word) && covered[start..end].iter().all(|&b| b)
    })
}

/// True when `text` starts a same-indent Allman block opener (e.g. `{`
/// following a multi-line condition header) rather than a standalone
/// expression continuation.
fn is_allman_block_opener(text: &str, delims: &LineDelims) -> bool {
    delims.closes.is_empty()
        && !delims.opens.is_empty()
        && text.trim_start().chars().next().is_some_and(|ch| {
            matches!(
                UniversalDelimiterClassifier.classify_char(ch),
                Some(DelimiterCategory::Open(_))
            )
        })
}

fn non_ws_chars(text: &str) -> usize {
    text.chars().filter(|c| !c.is_whitespace()).count()
}

/// Decrements matching entries in `residual` by the multiplicities present in
/// `row_tokens`, returning total recovered character count.
fn drain_row_tokens(
    row_tokens: &FxHashMap<&str, usize>,
    residual: &mut FxHashMap<&str, usize>,
) -> usize {
    let mut recovered = 0usize;
    for (&word, &count) in row_tokens {
        if let Some(rem) = residual.get_mut(word)
            && *rem > 0
        {
            let take = count.min(*rem);
            *rem -= take;
            recovered += take * word.chars().count();
        }
    }
    recovered
}

/// Iterates maximal contiguous `[alphanumeric | '_']` whole-identifier byte
/// spans within `text`.
fn whole_identifier_spans(text: &str) -> impl Iterator<Item = (usize, usize, &str)> {
    let len = text.len();
    let mut idx = 0usize;
    std::iter::from_fn(move || {
        while idx < len {
            let ch = text[idx..].chars().next()?;
            if ch.is_alphanumeric() || ch == '_' {
                let start = idx;
                idx += ch.len_utf8();
                while idx < len {
                    let next = text[idx..].chars().next()?;
                    if next.is_alphanumeric() || next == '_' {
                        idx += next.len_utf8();
                    } else {
                        break;
                    }
                }
                return Some((start, idx, &text[start..idx]));
            }
            idx += ch.len_utf8();
        }
        None
    })
}

/// Applies `delims` forward onto an active opener stack. Returns `false` if a
/// leading closer does not match the top of `stack` (exiting an outer scope or
/// mismatched delimiter).
fn apply_delims_forward(stack: &mut Vec<u8>, delims: &LineDelims) -> bool {
    for &c in &delims.closes {
        if stack.last() == Some(&c) {
            stack.pop();
        } else {
            return false;
        }
    }
    stack.extend_from_slice(&delims.opens);
    true
}

/// Applies `delims` backward onto pending unmatched closers (left-to-right).
/// Returns `false` if a trailing opener does not match the leftmost pending
/// closer.
fn apply_delims_backward(pending_closes: &mut Vec<u8>, delims: &LineDelims) -> bool {
    for &o in delims.opens.iter().rev() {
        if pending_closes.first() == Some(&o) {
            pending_closes.remove(0);
        } else {
            return false;
        }
    }
    if !delims.closes.is_empty() {
        pending_closes.splice(0..0, delims.closes.iter().copied());
    }
    true
}

fn is_blank(row: &Row) -> bool {
    trim_ascii_fast(row.text()).is_empty()
}

/// Visual leading-indentation width in columns (tab = 4 columns, space = 1).
fn indent_columns(line: &str) -> usize {
    let mut cols = 0usize;
    for b in line.bytes() {
        match b {
            b' ' => cols += 1,
            b'\t' => cols += 4,
            _ => break,
        }
    }
    cols
}

fn alnum_token_counts(text: &str) -> FxHashMap<&str, usize> {
    let mut counts = FxHashMap::default();
    for tok in tokenize_line(text) {
        if tok.chars().any(char::is_alphanumeric) {
            *counts.entry(tok).or_insert(0) += 1;
        }
    }
    counts
}

/// Whole salient identifiers (`len >= 4`, contiguous `[alnum | '_']`) of each
/// row with multiplicities, for exact whole-symbol conservation tests.
///
/// Using whole identifiers rather than `_`-split subwords prevents distinct
/// compound names sharing a subword (e.g. `scrollbar_seek` vs
/// `is_on_scrollbar`) from canceling each other out and prevents clipped
/// subwords (e.g. `coord` inside `flat_row_coord`) from forging false links.
fn whole_salient_tokens<'a>(
    rows: &'a [Row],
    profile: Option<&LangProfile>,
) -> Vec<FxHashMap<&'a str, usize>> {
    rows.iter()
        .map(|row| {
            let mut salient: FxHashMap<&'a str, usize> = FxHashMap::default();
            for (_, _, word) in whole_identifier_spans(row.text()) {
                if word.len() >= 4 && !is_common_keyword(word) && token_is_salient(word, profile) {
                    *salient.entry(word).or_insert(0) += 1;
                }
            }
            salient
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        collapse::lattice::PathStep,
        parse::{AddLine, DelLine},
    };

    fn del_row(num: u32, text: &str) -> Row {
        Row::del(DelLine::new(num, text))
    }

    fn add_row(num: u32, text: &str) -> Row {
        Row::add(AddLine::new(num, text))
    }

    fn segment(old: &[&str], new: &[&str], steps: &[PathStep]) -> Vec<Segment> {
        segment_with_profile(old, new, steps, None)
    }

    fn segment_with_profile(
        old: &[&str],
        new: &[&str],
        steps: &[PathStep],
        profile: Option<&LangProfile>,
    ) -> Vec<Segment> {
        let old_rows: Vec<Row> = old
            .iter()
            .enumerate()
            .map(|(i, t)| del_row(i as u32 + 1, t))
            .collect();
        let new_rows: Vec<Row> = new
            .iter()
            .enumerate()
            .map(|(i, t)| add_row(i as u32 + 1, t))
            .collect();
        let path = ClusterPath {
            steps: steps.to_vec(),
            score: 0,
        };
        segment_path(&path, &old_rows, &new_rows, profile)
    }

    #[test]
    fn plateau_of_one_is_a_plain_pair() {
        let segments = segment(&["let alpha = 1;"], &["let alpha = 1;"], &[PathStep::Diag]);
        assert_eq!(segments, vec![Segment::Pair { old: 0, new: 0 }]);
    }

    #[test]
    fn plateau_of_k_is_k_plain_pairs() {
        let segments = segment(
            &["let alpha = 1;", "let beta = 2;"],
            &["let alpha = 1;", "let beta = 2;"],
            &[PathStep::Diag, PathStep::Diag],
        );
        assert_eq!(
            segments,
            vec![
                Segment::Pair { old: 0, new: 0 },
                Segment::Pair { old: 1, new: 1 },
            ]
        );
    }

    #[test]
    fn leading_skip_without_evidence_stays_plain() {
        let segments = segment(
            &["totally unrelated prose here", "let alpha = 1;"],
            &["let alpha = 1;"],
            &[PathStep::DropOld, PathStep::Diag],
        );
        assert_eq!(
            segments,
            vec![Segment::Del { old: 0 }, Segment::Pair { old: 1, new: 0 }]
        );
    }

    #[test]
    fn leading_skip_that_opens_a_construct_joins_the_window() {
        let segments = segment(
            &["        Some(", "        value);"],
            &["        value;"],
            &[PathStep::DropOld, PathStep::Diag],
        );
        assert_eq!(
            segments,
            vec![Segment::Window {
                old: 0..2,
                new: 0..1
            }]
        );
    }

    #[test]
    fn trailing_skip_without_evidence_stays_plain() {
        let segments = segment(
            &["let alpha = 1;"],
            &["let alpha = 1;", "totally unrelated prose here"],
            &[PathStep::Diag, PathStep::DropNew],
        );
        assert_eq!(
            segments,
            vec![Segment::Pair { old: 0, new: 0 }, Segment::Add { new: 1 },]
        );
    }

    #[test]
    fn trailing_skip_carrying_relocated_text_extends_the_span() {
        let segments = segment(
            &["    self.vis = (target_slot - offset).min(limit);"],
            &[
                "    self.vis =",
                "            (target_slot - offset).min(limit);",
            ],
            &[PathStep::Diag, PathStep::DropNew],
        );
        assert_eq!(
            segments,
            vec![Segment::Window {
                old: 0..1,
                new: 0..2
            }]
        );
    }

    #[test]
    fn trailing_skip_closing_a_construct_extends_the_span() {
        let segments = segment(
            &["    let hit =", "        |pat: &str| call(pat);"],
            &[
                "    let hit = |pat: &str| {",
                "        call(pat);",
                "    };",
            ],
            &[PathStep::Diag, PathStep::Diag, PathStep::DropNew],
        );
        assert_eq!(
            segments,
            vec![Segment::Window {
                old: 0..2,
                new: 0..3
            }]
        );
    }

    #[test]
    fn interior_skip_is_retained_inside_the_window() {
        let segments = segment(
            &["        let x = value", "        value"],
            &[
                "        let x = Some(",
                "        value",
                "        ).clamp(x);",
            ],
            &[PathStep::Diag, PathStep::Diag, PathStep::DropNew],
        );
        assert_eq!(
            segments,
            vec![Segment::Window {
                old: 0..2,
                new: 0..3
            }]
        );
    }

    #[test]
    fn span_whose_construct_never_closes_is_not_a_formation() {
        let segments = segment(
            &["    let x = foo("],
            &["    let x = bar(", "        first,", "        second,"],
            &[PathStep::Diag, PathStep::DropNew, PathStep::DropNew],
        );
        assert_eq!(
            segments,
            vec![
                Segment::Pair { old: 0, new: 0 },
                Segment::Add { new: 1 },
                Segment::Add { new: 2 },
            ]
        );
    }

    #[test]
    fn prose_with_an_unbalanced_bracket_stays_plain() {
        let segments = segment(
            &["(see the note"],
            &["(see the note, revised", "and continued"],
            &[PathStep::Diag, PathStep::DropNew],
        );
        assert_eq!(
            segments,
            vec![Segment::Pair { old: 0, new: 0 }, Segment::Add { new: 1 }]
        );
    }

    #[test]
    fn consecutive_windows_stay_separate() {
        let segments = segment(
            &["    let alpha = 1,", "    let beta = 2,"],
            &[
                "    let alpha = {",
                "        first: 1,",
                "    },",
                "    let beta = {",
                "        second: 2,",
                "    },",
            ],
            &[
                PathStep::Diag,
                PathStep::DropNew,
                PathStep::DropNew,
                PathStep::Diag,
                PathStep::DropNew,
                PathStep::DropNew,
            ],
        );
        assert_eq!(
            segments,
            vec![
                Segment::Window {
                    old: 0..1,
                    new: 0..3
                },
                Segment::Window {
                    old: 1..2,
                    new: 3..6
                },
            ]
        );
    }

    #[test]
    fn collapsed_construct_joins_from_the_leading_side() {
        let segments = segment(
            &["    let alpha = Some(", "        value", "    );"],
            &["    let alpha = Some(value);"],
            &[PathStep::Diag, PathStep::DropOld, PathStep::DropOld],
        );
        assert_eq!(
            segments,
            vec![Segment::Window {
                old: 0..3,
                new: 0..1
            }]
        );
    }

    /// Specification test on the motivating hunk (`theme-scrollbar-palette`,
    /// `AGENTS.md` 18–25): the paragraph rewrite the factorizer read as one
    /// 4×4 hull (three additions, one modification, three deletions).
    ///
    /// The path keeps the single admissible correspondence (`old 0 ↔ new 3`)
    /// and segments only the immediately adjacent continuation (`old 1`,
    /// carrying the relocated `"the pi review extension"` phrase) into a tight
    /// `2×1` formation; every surrounding addition and deletion stays plain,
    /// eliminating the 4×4 hull. See §2.4 of the plan for why `pair_evidence`
    /// admits only `old 0 ↔ new 3` (old 1 ↔ new 4 sits at 29% salient overlap,
    /// below the 30% floor, and old 2 ↔ new 5 shares no salient token).
    #[test]
    fn paragraph_reflow_pairs_continuations_instead_of_hull_group() {
        let old = [
            "The workspace also holds the engine's first consumer: **`extension/pi/`** —",
            "the pi review extension. The extension is a **thin client**: `/review`",
            "resolves the git repository, stops the pi TUI, and spawns the bundled",
            "`diffuse` binary (`bin/diffuse`) in interactive TUI mode with `stdio: \"inherit\"`.",
            "All diff parsing, rendering, TUI interaction, note persistence, and git actions",
            "are owned entirely by the native Rust implementation in `crates/`.",
        ];
        let new = [
            "The primary review flow is the `diffuse` CLI binary itself (interactive TUI",
            "reviewer, `--print` pager, `--json` token-stream output).",
            "",
            "The workspace also holds **`extension/pi/`** — the pi review extension",
            "(a thin client over the bundled binary). It remains a supported customer",
            "of the engine and a project deliverable; its dev install is handled",
            "automatically by `./scripts/check.sh`, so install it explicitly only if",
            "requested.",
        ];
        let old_rows: Vec<Row> = old
            .iter()
            .enumerate()
            .map(|(i, t)| del_row(18 + i as u32, t))
            .collect();
        let new_rows: Vec<Row> = new
            .iter()
            .enumerate()
            .map(|(i, t)| add_row(18 + i as u32, t))
            .collect();
        let path =
            super::super::lattice::solve_cluster_path(&old_rows, &new_rows, None, None, None);
        let segments = segment_path(&path, &old_rows, &new_rows, None);

        // Only the relocated continuation (`old 1` carrying "the pi review
        // extension") joins `old 0 -> new 3` in a tight 2×1 formation; the
        // surrounding unrelated additions and deletions stay plain (no hull).
        let windows: Vec<(Range<usize>, Range<usize>)> = segments
            .iter()
            .filter_map(|segment| match segment {
                Segment::Window { old, new } => Some((old.clone(), new.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(
            windows,
            vec![(0..2, 3..4)],
            "tight 2×1 continuation formation without hull; segments {segments:?}"
        );
        assert_eq!(
            segments
                .iter()
                .filter(|s| matches!(s, Segment::Del { .. }))
                .count(),
            4
        );
        assert_eq!(
            segments
                .iter()
                .filter(|s| matches!(s, Segment::Add { .. }))
                .count(),
            7
        );
    }

    #[test]
    fn synchronized_blank_pair_separates_windows() {
        let segments = segment(
            &["let alpha = 1;", "", "let beta = 2;"],
            &["let alpha = 1;", "", "let beta = 2;"],
            &[PathStep::Diag, PathStep::Diag, PathStep::Diag],
        );
        assert_eq!(
            segments,
            vec![
                Segment::Pair { old: 0, new: 0 },
                Segment::Pair { old: 1, new: 1 },
                Segment::Pair { old: 2, new: 2 },
            ]
        );
    }

    #[test]
    fn adjacent_expanded_enum_variants_both_form_windows() {
        let segments = segment(
            &["    MouseScrollUp(usize),", "    MouseScrollDown(usize),"],
            &[
                "    MouseScrollUp {",
                "        n: usize,",
                "        row: usize,",
                "        col: usize,",
                "    },",
                "    MouseScrollDown {",
                "        n: usize,",
                "        row: usize,",
                "        col: usize,",
                "    },",
            ],
            &[
                PathStep::Diag,
                PathStep::DropNew,
                PathStep::DropNew,
                PathStep::DropNew,
                PathStep::DropNew,
                PathStep::Diag,
                PathStep::DropNew,
                PathStep::DropNew,
                PathStep::DropNew,
                PathStep::DropNew,
            ],
        );
        assert_eq!(
            segments,
            vec![
                Segment::Window {
                    old: 0..1,
                    new: 0..5,
                },
                Segment::Window {
                    old: 1..2,
                    new: 5..10,
                },
            ]
        );
    }

    #[test]
    fn unclosed_expansion_dissolves_to_plain_rows() {
        let segments = segment(
            &["    foo(a, b);"],
            &["    foo(", "        a,", "        b,"],
            &[PathStep::Diag, PathStep::DropNew, PathStep::DropNew],
        );
        assert_eq!(
            segments,
            vec![
                Segment::Pair { old: 0, new: 0 },
                Segment::Add { new: 1 },
                Segment::Add { new: 2 },
            ]
        );
    }

    #[test]
    fn verbatim_closed_pair_does_not_absorb_unrelated_adjacent_add() {
        let segments = segment(
            &["                self.is_dragging_scrollbar = false;"],
            &[
                "        self.is_dragging_scrollbar = false;",
                "        self.scrollbar_drag_grab = None;",
            ],
            &[PathStep::Diag, PathStep::DropNew],
        );
        assert_eq!(
            segments,
            vec![Segment::Pair { old: 0, new: 0 }, Segment::Add { new: 1 }]
        );
    }

    #[test]
    fn symmetric_opener_does_not_absorb_body_statement() {
        let segments = segment(
            &["    if !run.is_empty() && !moved_dels.contains(&run[0]) {"],
            &[
                "    if !run.is_empty() {",
                "        let moved_in_run: Vec<usize> = run.clone();",
            ],
            &[PathStep::Diag, PathStep::DropNew],
        );
        assert_eq!(
            segments,
            vec![Segment::Pair { old: 0, new: 0 }, Segment::Add { new: 1 }]
        );
    }

    #[test]
    fn multiline_signature_collapse_converges_on_paren_to_brace() {
        let segments = segment(
            &[
                "pub(crate) fn is_statement_start(",
                "    text: &str,",
                "    profile: Option<&LangProfile>,",
                ") -> bool {",
            ],
            &[
                "pub(crate) fn is_statement_start(text: &str, profile: Option<&LangProfile>) -> bool {",
            ],
            &[
                PathStep::Diag,
                PathStep::DropOld,
                PathStep::DropOld,
                PathStep::DropOld,
            ],
        );
        assert_eq!(
            segments,
            vec![Segment::Window {
                old: 0..4,
                new: 0..1,
            }]
        );
    }

    /// Reproduces `scrollbar-grab-drag` `geometry.rs` (`old 230..=235` ->
    /// `new 237..=244`): an `old`-only `Some(` ... `)` wrapper spans two
    /// `Diag` correspondences while 5 unrelated pure additions sit in the
    /// preceding gap. Both 1D `DropOld`/`DropNew` tie-break orders must yield
    /// the same hull-free `5x2` window with the 5 pure additions emitted ahead
    /// as plain `Add` rows.
    #[test]
    fn two_sided_gap_enclosing_frame_wraps_multiple_diags_without_hull() {
        let old = [
            "        let max_thumb = track_h.saturating_sub(1).max(2);",
            "        Some(",
            "            ((vh as f64 / total_vis_lines as f64) * track_h as f64)",
            "                .round()",
            "                .clamp(2.0, max_thumb as f64) as usize,",
            "        )",
        ];
        let new = [
            "        let max_thumb = track_h.saturating_sub(1);",
            "        if max_thumb < Self::SCROLLBAR_MIN_THUMB_LINES {",
            "            return None;",
            "        }",
            "        let min_thumb = ((track_h as f64 * Self::SCROLLBAR_MIN_PERCENT).round() as usize)",
            "            .clamp(Self::SCROLLBAR_MIN_THUMB_LINES, max_thumb);",
            "        let prop_thumb = ((vh as f64 / total_vis_lines as f64) * track_h as f64).round() as usize;",
            "        Some(prop_thumb.clamp(min_thumb, max_thumb))",
        ];
        let expected = vec![
            Segment::Pair { old: 0, new: 0 },
            Segment::Add { new: 1 },
            Segment::Add { new: 2 },
            Segment::Add { new: 3 },
            Segment::Add { new: 4 },
            Segment::Add { new: 5 },
            Segment::Window {
                old: 1..6,
                new: 6..8,
            },
        ];

        // Order 1: DropOld before DropNew in the mixed gap.
        let steps_old_first = [
            PathStep::Diag,
            PathStep::DropOld,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::Diag,
            PathStep::DropOld,
            PathStep::Diag,
            PathStep::DropOld,
        ];
        assert_eq!(
            segment(&old, &new, &steps_old_first),
            expected,
            "DropOld-first mixed gap must form hull-free 5x2 window"
        );

        // Order 2: DropNew before DropOld in the mixed gap.
        let steps_new_first = [
            PathStep::Diag,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropOld,
            PathStep::Diag,
            PathStep::DropOld,
            PathStep::Diag,
            PathStep::DropOld,
        ];
        assert_eq!(
            segment(&old, &new, &steps_new_first),
            expected,
            "DropNew-first mixed gap must produce identical hull-free 5x2 window"
        );
    }

    /// A mixed inter-`Diag` gap must attach a salient skip on one side
    /// regardless of whether the 1D path emitted `DropOld` or `DropNew` first,
    /// without dragging the opposite side's unrelated skip into the window.
    #[test]
    fn two_sided_gap_salient_attachment_ignores_tie_break_order() {
        let old = ["    let value = compute_alpha();", "    input_token"];
        let new = [
            "    let value = compute_alpha(input_token);",
            "    unrelated_added_line();",
        ];
        // Even if DropNew precedes DropOld in the 1D path, `old[1]` shares
        // unmatched salient `input_token` with `new[0]` (relocated into the
        // Mod) and joins while `new[1]` stays a plain Add.
        let steps = [PathStep::Diag, PathStep::DropNew, PathStep::DropOld];
        assert_eq!(
            segment(&old, &new, &steps),
            vec![
                Segment::Window {
                    old: 0..2,
                    new: 0..1,
                },
                Segment::Add { new: 1 },
            ]
        );
    }

    /// A `{` statement block (`for`/`if`/`while`) wrapping multiple `Diag`
    /// correspondences must not be absorbed into one multi-`Diag` enclosing
    /// frame.
    #[test]
    fn brace_block_wrapping_multiple_diags_stays_plain() {
        let old = [
            "    for item in items {",
            "        let a = compute_old(item);",
            "        let b = finish_old(a);",
            "    }",
        ];
        let new = [
            "    let a = compute_new(item);",
            "    let b = finish_new(a);",
        ];
        let steps = [
            PathStep::DropOld,
            PathStep::Diag,
            PathStep::Diag,
            PathStep::DropOld,
        ];
        assert_eq!(
            segment(&old, &new, &steps),
            vec![
                Segment::Del { old: 0 },
                Segment::Pair { old: 1, new: 0 },
                Segment::Pair { old: 2, new: 1 },
                Segment::Del { old: 3 },
            ]
        );
    }

    /// Symmetric `new`-side multi-`Diag` enclosing frame (`Some(` ... `)`)
    /// wraps multiple interior correspondences while leaving unrelated `old`
    /// deletions outside the window.
    #[test]
    fn new_side_enclosing_frame_wraps_multiple_diags_without_hull() {
        let old = [
            "    let deleted_before = 1;",
            "    let x = alpha(1);",
            "    let y = beta(2);",
        ];
        let new = [
            "    Some(",
            "        let x = alpha(10);",
            "        let y = beta(20);",
            "    )",
        ];
        let steps = [
            PathStep::DropOld,
            PathStep::DropNew,
            PathStep::Diag,
            PathStep::Diag,
            PathStep::DropNew,
        ];
        assert_eq!(
            segment(&old, &new, &steps),
            vec![
                Segment::Del { old: 0 },
                Segment::Window {
                    old: 1..3,
                    new: 0..4,
                },
            ]
        );
    }

    /// Multi-line leading-operator continuation chains (`&&`, `||`, `.method`)
    /// extend across all indented continuation lines on both expansion (`1×3`)
    /// and collapse (`3×1`), stopping at same-indent sibling statements.
    #[test]
    fn operator_valence_claims_multiline_leading_continuation_chain() {
        let rs = diffuse_syntax::registry::lang_profile("rs");
        let old = ["    let ok = foo && bar && baz;"];
        let new = [
            "    let ok = foo",
            "        && bar",
            "        && baz;",
            "    let sibling = 1;",
        ];
        let steps = [
            PathStep::Diag,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
        ];
        assert_eq!(
            segment_with_profile(&old, &new, &steps, rs),
            vec![
                Segment::Window {
                    old: 0..1,
                    new: 0..3,
                },
                Segment::Add { new: 3 },
            ]
        );

        // Symmetric 3×1 collapse on the old side.
        let collapse_steps = [
            PathStep::Diag,
            PathStep::DropOld,
            PathStep::DropOld,
            PathStep::DropOld,
        ];
        assert_eq!(
            segment_with_profile(&new, &old, &collapse_steps, rs),
            vec![
                Segment::Window {
                    old: 0..3,
                    new: 0..1,
                },
                Segment::Del { old: 3 },
            ]
        );
    }

    /// An open assignment head (`let res =`) whose indented RHS opens and
    /// closes a multi-line bracketed call (`compute(\n a,\n b,\n );`) absorbs
    /// the entire balanced RHS rather than cutting mid-call; if the RHS bracket
    /// never closes inside the gap, the speculative extension rolls back.
    #[test]
    fn operator_valence_closes_nested_bracketed_rhs_and_rolls_back_if_unbalanced() {
        let rs = diffuse_syntax::registry::lang_profile("rs");
        let old = ["    let res = compute(alpha, beta);"];
        let new = [
            "    let res =",
            "        compute(",
            "            alpha,",
            "            beta,",
            "        );",
            "    let after = 1;",
        ];
        let steps = [
            PathStep::Diag,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
        ];
        assert_eq!(
            segment_with_profile(&old, &new, &steps, rs),
            vec![
                Segment::Window {
                    old: 0..1,
                    new: 0..5,
                },
                Segment::Add { new: 5 },
            ]
        );

        // Unclosed bracket on the indented RHS rolls back instead of leaving an
        // unbalanced window.
        let unbalanced_new = ["    let res =", "        compute(", "            alpha,"];
        let unbal_steps = [PathStep::Diag, PathStep::DropNew, PathStep::DropNew];
        assert_eq!(
            segment_with_profile(&old, &unbalanced_new, &unbal_steps, rs),
            vec![
                Segment::Pair { old: 0, new: 0 },
                Segment::Add { new: 1 },
                Segment::Add { new: 2 },
            ]
        );
    }

    /// Per-language atomicity: Rust's `:` acts as a field continuation
    /// (`field:\n    value,`), whereas Python's `:` is a block header
    /// (`if cond:\n    body()`) and must not swallow the block body.
    #[test]
    fn operator_valence_is_atomic_per_language_for_colon() {
        let rs = diffuse_syntax::registry::lang_profile("rs");
        let py = diffuse_syntax::registry::lang_profile("py");

        let rs_old = ["    count: true,"];
        let rs_new = ["    count:", "        true,"];
        let steps = [PathStep::Diag, PathStep::DropNew];
        assert_eq!(
            segment_with_profile(&rs_old, &rs_new, &steps, rs),
            vec![Segment::Window {
                old: 0..1,
                new: 0..2,
            }]
        );

        let py_old = ["if old_cond:"];
        let py_new = ["if new_cond:", "    unrelated_body()"];
        assert_eq!(
            segment_with_profile(&py_old, &py_new, &steps, py),
            vec![Segment::Pair { old: 0, new: 0 }, Segment::Add { new: 1 },]
        );
    }

    /// Non-salient RHS after an open arrow (`Pattern =>\n    true,`) still
    /// joins via operator valence, while comment lines and same-indent siblings
    /// stop the scan.
    #[test]
    fn operator_valence_handles_non_salient_rhs_and_respects_comment_barrier() {
        let rs = diffuse_syntax::registry::lang_profile("rs");
        let old = ["    Kind::Alpha => true,"];
        let new = ["    Kind::Alpha =>", "        true,", "        // note"];
        let steps = [PathStep::Diag, PathStep::DropNew, PathStep::DropNew];
        assert_eq!(
            segment_with_profile(&old, &new, &steps, rs),
            vec![
                Segment::Window {
                    old: 0..1,
                    new: 0..2,
                },
                Segment::Add { new: 2 },
            ]
        );

        // Replacement literal with zero shared tokens stays plain.
        let replaced = ["    Kind::Alpha =>", "        false,"];
        let rep_steps = [PathStep::Diag, PathStep::DropNew];
        assert_eq!(
            segment_with_profile(&old, &replaced, &rep_steps, rs),
            vec![Segment::Pair { old: 0, new: 0 }, Segment::Add { new: 1 },]
        );
    }

    /// A multi-line condition header whose opening `{` sits at `head_indent`
    /// (`if cond\n    && ...\n{`) is an unclosed block construct when the
    /// opposite side is a single expression; operator valence must roll back
    /// rather than slicing the condition header off its block body.
    #[test]
    fn operator_valence_rolls_back_multiline_header_before_block_opener() {
        let rs = diffuse_syntax::registry::lang_profile("rs");
        let old = [
            "    let target = if item.is_valid()",
            "        && note_matches(item)",
            "        && let Some(inline_idx) = slot",
            "    {",
            "        inline_idx",
            "    };",
        ];
        let new = ["    let target = self.note_target(file_idx, item);"];
        let steps = [
            PathStep::Diag,
            PathStep::DropOld,
            PathStep::DropOld,
            PathStep::DropOld,
            PathStep::DropOld,
            PathStep::DropOld,
        ];
        assert_eq!(
            segment_with_profile(&old, &new, &steps, rs),
            vec![
                Segment::Pair { old: 0, new: 0 },
                Segment::Del { old: 1 },
                Segment::Del { old: 2 },
                Segment::Del { old: 3 },
                Segment::Del { old: 4 },
                Segment::Del { old: 5 },
            ]
        );
    }

    /// Comment/code parity in Step 4 blocks both directions (code head must not
    /// absorb a comment skip; comment head must not absorb a code skip) while
    /// leaving Markdown `#` headings exempt because they are prose.
    #[test]
    fn step4_comment_code_parity_blocks_cross_boundary_skips_and_exempts_markdown() {
        let rs = diffuse_syntax::registry::lang_profile("rs");
        let md = diffuse_syntax::registry::lang_profile("md");

        // Code head must not absorb an adjacent comment skip sharing
        // `widget_id`.
        let old_code = ["let alpha = build_alpha();", "// mention widget_id here"];
        let new_code = ["let alpha = build_alpha(widget_id);"];
        assert_eq!(
            segment_with_profile(
                &old_code,
                &new_code,
                &[PathStep::Diag, PathStep::DropOld],
                rs
            ),
            vec![Segment::Pair { old: 0, new: 0 }, Segment::Del { old: 1 }]
        );

        // Markdown `#` heading is prose, not a code-vs-comment boundary.
        let old_md = ["# Section overview", "details about widget_id"];
        let new_md = ["# Section overview for widget_id"];
        assert_eq!(
            segment_with_profile(&old_md, &new_md, &[PathStep::Diag, PathStep::DropOld], md),
            vec![Segment::Window {
                old: 0..2,
                new: 0..1
            }]
        );
    }

    #[test]
    fn prose_boundary_wrap_folding_respects_prefix_blank_and_gap_limits() {
        let rs = diffuse_syntax::registry::lang_profile("rs");

        // Differing comment prefix (`///` vs `//`) must not fold.
        let old_pfx = ["/// alpha beta gamma delta", "// gamma delta epsilon"];
        let new_pfx = ["/// alpha beta", "// epsilon zeta"];
        assert_eq!(
            segment_with_profile(&old_pfx, &new_pfx, &[PathStep::Diag, PathStep::Diag], rs),
            vec![
                Segment::Pair { old: 0, new: 0 },
                Segment::Pair { old: 1, new: 1 },
            ]
        );

        // Intervening gap exceeding 2 rows must not fold.
        let old_gap = [
            "/// alpha beta",
            "/// filler one",
            "/// filler two",
            "/// filler three",
            "/// gamma delta epsilon",
        ];
        let new_gap = ["/// alpha beta gamma delta", "/// epsilon zeta"];
        assert_eq!(
            segment_with_profile(
                &old_gap,
                &new_gap,
                &[
                    PathStep::Diag,
                    PathStep::DropOld,
                    PathStep::DropOld,
                    PathStep::DropOld,
                    PathStep::Diag,
                ],
                rs,
            ),
            vec![
                Segment::Pair { old: 0, new: 0 },
                Segment::Del { old: 1 },
                Segment::Del { old: 2 },
                Segment::Del { old: 3 },
                Segment::Pair { old: 4, new: 1 },
            ]
        );
    }

    #[test]
    fn whole_symbol_residual_admits_inlining_and_extraction_symmetrically() {
        let rs = diffuse_syntax::registry::lang_profile("rs");

        // Inlining (`Side::Old` skip): `scrollbar_seek` and `is_on_scrollbar`
        // share subword `scrollbar`, yet `is_on_scrollbar` is a genuine whole-
        // symbol deficit (`1 > 0`) lying 100% inside the anchor's `Add` run.
        assert_eq!(
            segment_with_profile(
                &[
                    "                let scrollbar_seek = is_on_scrollbar;",
                    "                if scrollbar_seek {",
                ],
                &["                if is_on_scrollbar {"],
                &[PathStep::DropOld, PathStep::Diag],
                rs,
            ),
            vec![Segment::Window {
                old: 0..2,
                new: 0..1,
            }]
        );

        // Extraction (`Side::New` skip): exact diff-reversal dual.
        assert_eq!(
            segment_with_profile(
                &["                if is_on_scrollbar {"],
                &[
                    "                let scrollbar_seek = is_on_scrollbar;",
                    "                if scrollbar_seek {",
                ],
                &[PathStep::DropNew, PathStep::Diag],
                rs,
            ),
            vec![Segment::Window {
                old: 0..1,
                new: 0..2,
            }]
        );
    }

    #[test]
    fn whole_symbol_residual_rejects_transposition_partial_rename_and_clipped_subwords() {
        let rs = diffuse_syntax::registry::lang_profile("rs");

        // 1. Intra-line transposition (`note` appears once on each side of the
        //    anchor): zero net whole-symbol deficit, so preceding `note` skip
        //    must stay ungrouped.
        assert_eq!(
            segment_with_profile(
                &["    /// the row for `note.end`. Otherwise, falls back to"],
                &[
                    "    /// the flat row matching the note's end coordinate",
                    "    /// receives the callout. Otherwise, the note falls back to",
                ],
                &[PathStep::DropNew, PathStep::Diag],
                rs,
            ),
            vec![Segment::Add { new: 0 }, Segment::Pair { old: 0, new: 1 }]
        );

        // 2. Partial compound-identifier rename (`new_line:` -> `let mut new =`
        //    where `new` is aligned as `Ctx`): `new_line` is not 100% inside
        //    unexplained edit runs, so adjacent `new_line` skip is rejected.
        assert_eq!(
            segment_with_profile(
                &["                new_line: AddLine::with_spans("],
                &[
                    "                old.group = new_line.group;",
                    "                let mut new = AddLine::with_spans(",
                ],
                &[PathStep::DropNew, PathStep::Diag],
                rs,
            ),
            vec![Segment::Add { new: 0 }, Segment::Pair { old: 0, new: 1 }]
        );

        // 3. Clipped subword (`flat_row_coord` vs `coord`): not a whole-symbol
        //    match, so deleted line must stay separate.
        assert_eq!(
            segment_with_profile(
                &[
                    "    let line = self.flat_row_coord(fr).unwrap_or(0);",
                    "    format!(\"{file_path}:{line}\")",
                ],
                &["    format!(\"{file_path}:{coord}\")"],
                &[PathStep::DropOld, PathStep::Diag],
                rs,
            ),
            vec![Segment::Del { old: 0 }, Segment::Pair { old: 1, new: 0 }]
        );

        // 4. Empty donor salient identifiers (short / keyword-only tokens) and
        //    Unicode whole-symbol boundary handling.
        assert_eq!(
            segment_with_profile(
                &["    let x = 1;", "    if a {"],
                &["    if b {"],
                &[PathStep::DropOld, PathStep::Diag],
                rs,
            ),
            vec![Segment::Del { old: 0 }, Segment::Pair { old: 1, new: 0 }]
        );
        assert_eq!(
            segment_with_profile(
                &["    let über_tmp = naïve_val;", "    if über_tmp {"],
                &["    if naïve_val {"],
                &[PathStep::DropOld, PathStep::Diag],
                rs,
            ),
            vec![Segment::Window {
                old: 0..2,
                new: 0..1,
            }]
        );
    }

    #[test]
    fn residual_draining_expands_multiline_across_interior_insertion_without_profile() {
        let old = ["export type Expr = NumberLit | IdentRef | UnaryOp | BinaryOp | CallExpr;"];
        let new = [
            "export type Expr =",
            "  | NumberLit",
            "  | ImagLit",
            "  | IdentRef",
            "  | UnaryOp",
            "  | BinaryOp",
            "  | CallExpr;",
            "  | TrailingUnrelated",
            "const after = 1;",
        ];
        let steps = [
            PathStep::Diag,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
        ];
        assert_eq!(
            segment(&old, &new, &steps),
            vec![
                Segment::Window {
                    old: 0..1,
                    new: 0..7,
                },
                Segment::Add { new: 7 },
                Segment::Add { new: 8 },
            ]
        );
    }

    #[test]
    fn residual_draining_collapses_symmetrically_on_old_side() {
        let old = [
            "export type Expr =",
            "  | NumberLit",
            "  | LegacyLit",
            "  | IdentRef",
            "  | UnaryOp",
            "  | BinaryOp",
            "  | CallExpr;",
            "  | TrailingUnrelated",
        ];
        let new = ["export type Expr = NumberLit | IdentRef | UnaryOp | BinaryOp | CallExpr;"];
        let steps = [
            PathStep::Diag,
            PathStep::DropOld,
            PathStep::DropOld,
            PathStep::DropOld,
            PathStep::DropOld,
            PathStep::DropOld,
            PathStep::DropOld,
            PathStep::DropOld,
        ];
        assert_eq!(
            segment(&old, &new, &steps),
            vec![
                Segment::Window {
                    old: 0..7,
                    new: 0..1,
                },
                Segment::Del { old: 7 },
            ]
        );
    }

    #[test]
    fn residual_draining_respects_mdl_gap_cost_and_max_gap_rows() {
        // (a) Long zero-match interior line exceeds the 5-char token recovery.
        let old_long_gap = ["export type Expr = NumberLit | alpha;"];
        let new_long_gap = [
            "export type Expr =",
            "  | NumberLit",
            "  | very_long_completely_unrelated_expression_payload",
            "  | alpha;",
        ];
        let steps_4 = [
            PathStep::Diag,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
        ];
        assert_eq!(
            segment(&old_long_gap, &new_long_gap, &steps_4),
            vec![
                Segment::Window {
                    old: 0..1,
                    new: 0..2,
                },
                Segment::Add { new: 2 },
                Segment::Add { new: 3 },
            ]
        );

        // (b) Three consecutive short zero-match lines exceed MAX_RESIDUAL_GAP_ROWS (2).
        let old_3gap = ["export type Expr = NumberLit | IdentRef | UnaryOp | BinaryOp;"];
        let new_3gap = [
            "export type Expr =",
            "  | NumberLit",
            "  | x1",
            "  | x2",
            "  | x3",
            "  | IdentRef",
            "  | UnaryOp",
            "  | BinaryOp;",
        ];
        let steps_8 = [
            PathStep::Diag,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
        ];
        assert_eq!(
            segment(&old_3gap, &new_3gap, &steps_8),
            vec![
                Segment::Window {
                    old: 0..1,
                    new: 0..2,
                },
                Segment::Add { new: 2 },
                Segment::Add { new: 3 },
                Segment::Add { new: 4 },
                Segment::Add { new: 5 },
                Segment::Add { new: 6 },
                Segment::Add { new: 7 },
            ]
        );

        // (c) Leading 1-row zero-match insertion is bridged once downstream
        //     conserved tokens pay off its non-whitespace cost.
        let old_lead = ["export type Expr = NumberLit | IdentRef;"];
        let new_lead = [
            "export type Expr =",
            "  | FirstNew",
            "  | NumberLit",
            "  | IdentRef;",
        ];
        assert_eq!(
            segment(&old_lead, &new_lead, &steps_4),
            vec![Segment::Window {
                old: 0..1,
                new: 0..4,
            }]
        );
    }

    #[test]
    fn residual_draining_guards_block_openers_decl_breaks_delimiters_and_multiplicity() {
        let py = diffuse_syntax::registry::lang_profile("py");
        let ts = diffuse_syntax::registry::lang_profile("ts");

        // (a) Python symmetric block opener must not absorb indented body rows.
        let py_old = ["def process(alpha, beta, gamma):"];
        let py_new = [
            "def process(alpha):",
            "    beta = compute_beta()",
            "    gamma = compute_gamma()",
        ];
        let steps_3 = [PathStep::Diag, PathStep::DropNew, PathStep::DropNew];
        assert_eq!(
            segment_with_profile(&py_old, &py_new, &steps_3, py),
            vec![
                Segment::Pair { old: 0, new: 0 },
                Segment::Add { new: 1 },
                Segment::Add { new: 2 },
            ]
        );

        // (b) Declaration break stops multi-row scan, and a decl_break at
        //     gap.start draining 0 tokens is not bridged.
        let ts_old = ["export type Expr = NumberLit | IdentRef;"];
        let ts_new_mid_decl = [
            "export type Expr =",
            "  | NumberLit",
            "  let extra = IdentRef;",
        ];
        assert_eq!(
            segment_with_profile(&ts_old, &ts_new_mid_decl, &steps_3, ts),
            vec![
                Segment::Window {
                    old: 0..1,
                    new: 0..2,
                },
                Segment::Add { new: 2 },
            ]
        );
        let ts_new_lead_decl = [
            "export type Expr =",
            "  let unrelated = 1;",
            "  | NumberLit",
        ];
        assert_eq!(
            segment_with_profile(&ts_old, &ts_new_lead_decl, &steps_3, ts),
            vec![
                Segment::Pair { old: 0, new: 0 },
                Segment::Add { new: 1 },
                Segment::Add { new: 2 },
            ]
        );

        // (c) Nested balanced delimiter block commits once closed; unclosed `{`
        //     does not commit a half-open block.
        let bal_old = ["export type Expr = NumberLit | IdentRef;"];
        let bal_new = [
            "export type Expr =",
            "  | NumberLit",
            "  | {",
            "      kind: IdentRef;",
            "    }",
        ];
        let steps_5 = [
            PathStep::Diag,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
        ];
        assert_eq!(
            segment(&bal_old, &bal_new, &steps_5),
            vec![Segment::Window {
                old: 0..1,
                new: 0..5,
            }]
        );
        let unbal_new = [
            "export type Expr =",
            "  | NumberLit",
            "  | {",
            "      kind: IdentRef;",
        ];
        let steps_4 = [
            PathStep::Diag,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
        ];
        assert_eq!(
            segment(&bal_old, &unbal_new, &steps_4),
            vec![
                Segment::Window {
                    old: 0..1,
                    new: 0..2,
                },
                Segment::Add { new: 2 },
                Segment::Add { new: 3 },
            ]
        );

        // (d) Allman `{` at head_indent immediately after deeper-indented rows
        //     rolls back cleanly even without a language profile.
        let allman_old = ["if condition_alpha && condition_beta"];
        let allman_new = [
            "if condition_alpha",
            "  && condition_beta",
            "{",
            "  body();",
            "}",
        ];
        assert_eq!(
            segment(&allman_old, &allman_new, &steps_5),
            vec![
                Segment::Pair { old: 0, new: 0 },
                Segment::Add { new: 1 },
                Segment::Add { new: 2 },
                Segment::Add { new: 3 },
                Segment::Add { new: 4 },
            ]
        );

        // (e) Token multiplicity exhaustion stops after consuming the sole
        //     residual `alpha`.
        let mult_old = ["let res = compute(alpha);"];
        let mult_new = ["let res =", "    first(alpha),", "    second(alpha);"];
        assert_eq!(
            segment(&mult_old, &mult_new, &steps_3),
            vec![
                Segment::Window {
                    old: 0..1,
                    new: 0..2,
                },
                Segment::Add { new: 2 },
            ]
        );
    }

    #[test]
    fn operator_valence_claims_trailing_new_branch_via_leading_continuation_ops() {
        let ts = diffuse_syntax::registry::lang_profile("ts");
        let cpp = diffuse_syntax::registry::lang_profile("cpp");
        let rs = diffuse_syntax::registry::lang_profile("rs");
        let go = diffuse_syntax::registry::lang_profile("go");

        // TypeScript union with newly appended trailing arm.
        let ts_old = ["export type Expr = NumberLit | IdentRef;"];
        let ts_new = [
            "export type Expr =",
            "  | NumberLit",
            "  | IdentRef",
            "  | NewTailLit;",
            "const sibling = 1;",
        ];
        let steps_5 = [
            PathStep::Diag,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
        ];
        assert_eq!(
            segment_with_profile(&ts_old, &ts_new, &steps_5, ts),
            vec![
                Segment::Window {
                    old: 0..1,
                    new: 0..4,
                },
                Segment::Add { new: 4 },
            ]
        );

        // TypeScript nullish coalescing (`??`) with trailing new fallback.
        let nullish_old = ["const val = first ?? second;"];
        let nullish_new = ["const val = first", "  ?? second", "  ?? fallback;"];
        let steps_3 = [PathStep::Diag, PathStep::DropNew, PathStep::DropNew];
        assert_eq!(
            segment_with_profile(&nullish_old, &nullish_new, &steps_3, ts),
            vec![Segment::Window {
                old: 0..1,
                new: 0..3,
            }]
        );

        // TypeScript ternary (`? ` / `: `) with trailing new branch.
        let tern_old = ["const out = cond ? alpha : beta;"];
        let tern_new = ["const out = cond", "  ? alpha", "  : beta", "  : gamma;"];
        let steps_4 = [
            PathStep::Diag,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
        ];
        assert_eq!(
            segment_with_profile(&tern_old, &tern_new, &steps_4, ts),
            vec![Segment::Window {
                old: 0..1,
                new: 0..4,
            }]
        );

        // C++ stream insertion (`<<`) with trailing new item.
        let cpp_old = ["std::cout << alpha << beta;"];
        let cpp_new = [
            "std::cout",
            "    << alpha",
            "    << beta",
            "    << std::endl;",
        ];
        assert_eq!(
            segment_with_profile(&cpp_old, &cpp_new, &steps_4, cpp),
            vec![Segment::Window {
                old: 0..1,
                new: 0..4,
            }]
        );

        // Rust bitwise OR (`| `) with trailing new flag.
        let rs_old = ["let flags = FLAG_A | FLAG_B;"];
        let rs_new = ["let flags = FLAG_A", "    | FLAG_B", "    | FLAG_NEW;"];
        assert_eq!(
            segment_with_profile(&rs_old, &rs_new, &steps_3, rs),
            vec![Segment::Window {
                old: 0..1,
                new: 0..3,
            }]
        );

        // Rust closure (`|x|`) is NOT treated as a continuation.
        let rs_closure_old = ["let f = make_alpha(input);"];
        let rs_closure_new = ["let f = make_alpha(other);", "    |x| compute(x);"];
        let steps_2 = [PathStep::Diag, PathStep::DropNew];
        assert_eq!(
            segment_with_profile(&rs_closure_old, &rs_closure_new, &steps_2, rs),
            vec![Segment::Pair { old: 0, new: 0 }, Segment::Add { new: 1 }]
        );

        // Go address-of (`&Other{}`) is NOT treated as a continuation.
        let go_old = ["cfg := buildConfig(alpha)"];
        let go_new = ["cfg := buildConfig(beta)", "    &Other{}"];
        assert_eq!(
            segment_with_profile(&go_old, &go_new, &steps_2, go),
            vec![Segment::Pair { old: 0, new: 0 }, Segment::Add { new: 1 }]
        );

        // `;`-terminated continuation stops the valence chain even when the
        // following indented line begins with a continuation prefix.
        let semi_old = ["export type Expr = NumberLit | IdentRef;"];
        let semi_new = [
            "export type Expr =",
            "  | NumberLit;",
            "  | AfterSemicolon;",
        ];
        assert_eq!(
            segment_with_profile(&semi_old, &semi_new, &steps_3, ts),
            vec![
                Segment::Window {
                    old: 0..1,
                    new: 0..2,
                },
                Segment::Add { new: 2 },
            ]
        );
    }

    #[test]
    fn syntactic_block_comment_tracking_distinguishes_code_stars_and_unstarred_blocks() {
        let ts = diffuse_syntax::registry::lang_profile("ts");
        let rs = diffuse_syntax::registry::lang_profile("rs");

        // (a) TypeScript `**` leading continuation works end-to-end when not
        //     inside an open `/*` block comment.
        let exp_old = ["const x = base ** exp1 ** exp2;"];
        let exp_new = ["const x = base", "  ** exp1", "  ** exp2", "  ** exp3;"];
        let steps_4 = [
            PathStep::Diag,
            PathStep::DropNew,
            PathStep::DropNew,
            PathStep::DropNew,
        ];
        assert_eq!(
            segment_with_profile(&exp_old, &exp_new, &steps_4, ts),
            vec![Segment::Window {
                old: 0..1,
                new: 0..4,
            }]
        );

        // (b) Code head opening `/*` must not absorb an unstarred continuation
        //     comment line even when it mentions an unmatched token `alpha`.
        let blk_old = ["let x = alpha;"];
        let blk_new = ["let x = 17; /* note", "   still comment about alpha", "*/"];
        let steps_3 = [PathStep::Diag, PathStep::DropNew, PathStep::DropNew];
        assert_eq!(
            segment_with_profile(&blk_old, &blk_new, &steps_3, ts),
            vec![
                Segment::Pair { old: 0, new: 0 },
                Segment::Add { new: 1 },
                Segment::Add { new: 2 },
            ]
        );

        // (c) Hunk-only fallback back-marks lines before unmatched `*/` as
        //     comments (so `solve_cluster_path` refuses to pair them with
        //     code), while standalone `*ptr = alpha;` outside any block
        //     comment attaches normally as code.
        let close_old_rows = [del_row(1, "let x = alpha;")];
        let close_new_rows = [
            add_row(1, "let x = 17;"),
            add_row(2, "  mentions alpha"),
            add_row(3, "*/"),
        ];
        let close_path = super::super::lattice::solve_cluster_path(
            &close_old_rows,
            &close_new_rows,
            None,
            None,
            ts,
        );
        assert_eq!(close_path.pairs(), 0);

        let ptr_old = ["let x = alpha;"];
        let ptr_new = ["let x = 17;", "*ptr = alpha;"];
        let steps_2 = [PathStep::Diag, PathStep::DropNew];
        assert_eq!(
            segment_with_profile(&ptr_old, &ptr_new, &steps_2, rs),
            vec![Segment::Window {
                old: 0..1,
                new: 0..2,
            }]
        );

        // (d) Inline `/* ... */` on a code line is classified as code in
        //     `pair_evidence`.
        assert!(
            crate::collapse::evidence::pair_evidence(
                "let x = 17; /* warning: don't change */",
                "let x = 18; /* warning: don't change */",
                None,
                None,
                ts,
            )
            .is_some()
        );
        assert!(
            crate::collapse::evidence::pair_evidence(
                "let x = 17; /* warning: don't change */",
                "let x = 18;",
                None,
                None,
                ts,
            )
            .is_some()
        );
    }
}
