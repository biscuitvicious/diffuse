//! File and row count calculation for review summaries.

use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use crate::parse::{DiffFile, Row};

/// Aggregated line-level change counts for a diff file, including attached
/// review notes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileCounts {
    pub adds: usize,
    pub dels: usize,
    pub mods: usize,
    pub movs: usize,
    /// Number of active open review notes attached to this file (Open).
    #[serde(default, skip_serializing_if = "usize_is_zero")]
    pub notes: usize,
    /// Number of in-progress review notes attached to this file.
    #[serde(default, skip_serializing_if = "usize_is_zero")]
    pub in_progress_notes: usize,
    /// Number of resolved review notes attached to this file.
    #[serde(default, skip_serializing_if = "usize_is_zero")]
    pub resolved_notes: usize,
}

fn usize_is_zero(v: &usize) -> bool {
    *v == 0
}

/// Which mod-count bucket a display segment belongs to. Renderers map this
/// to their own highlight palette; the marker glyphs live on
/// [`CountSegment`] so every counts format shares one source of truth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CountKind {
    Dels,
    Adds,
    Mods,
    Movs,
    Notes,
    InProgressNotes,
    ResolvedNotes,
}

/// One non-zero mod-count segment for display: its bucket, marker glyph, and
/// value. Renderers join `marker + value` segments with a single space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CountSegment {
    pub kind: CountKind,
    pub marker: &'static str,
    pub value: usize,
}

impl FileCounts {
    /// Returns `true` when all counts are zero (no changes and no notes).
    pub fn is_empty(&self) -> bool {
        self.adds == 0
            && self.dels == 0
            && self.mods == 0
            && self.movs == 0
            && self.notes == 0
            && self.in_progress_notes == 0
            && self.resolved_notes == 0
    }

    /// Non-zero count segments in stable display order (dels, adds, mods,
    /// movs, notes, in_progress, resolved). At most seven segments exist,
    /// stored inline. Empty when [`FileCounts::is_empty`].
    pub fn segments(&self) -> SmallVec<CountSegment, 7> {
        let mut out = SmallVec::new();
        if self.dels > 0 {
            out.push(CountSegment {
                kind: CountKind::Dels,
                marker: "−",
                value: self.dels,
            });
        }
        if self.adds > 0 {
            out.push(CountSegment {
                kind: CountKind::Adds,
                marker: "+",
                value: self.adds,
            });
        }
        if self.mods > 0 {
            out.push(CountSegment {
                kind: CountKind::Mods,
                marker: "~",
                value: self.mods,
            });
        }
        if self.movs > 0 {
            out.push(CountSegment {
                kind: CountKind::Movs,
                marker: "≈",
                value: self.movs,
            });
        }
        if self.notes > 0 {
            out.push(CountSegment {
                kind: CountKind::Notes,
                marker: "💬",
                value: self.notes,
            });
        }
        if self.in_progress_notes > 0 {
            out.push(CountSegment {
                kind: CountKind::InProgressNotes,
                marker: "🔄",
                value: self.in_progress_notes,
            });
        }
        if self.resolved_notes > 0 {
            out.push(CountSegment {
                kind: CountKind::ResolvedNotes,
                marker: "✅",
                value: self.resolved_notes,
            });
        }
        out
    }

    pub fn reverse(self) -> Self {
        let rev = FileCounts {
            adds: self.dels,
            dels: self.adds,
            mods: self.mods,
            movs: self.movs,
            notes: self.notes,
            in_progress_notes: self.in_progress_notes,
            resolved_notes: self.resolved_notes,
        };

        crate::ensure!(
            rev.adds == self.dels
                && rev.dels == self.adds
                && rev.mods == self.mods
                && rev.movs == self.movs
                && rev.notes == self.notes
                && rev.in_progress_notes == self.in_progress_notes
                && rev.resolved_notes == self.resolved_notes,
            "FileCounts::reverse must swap adds and dels while preserving mods, movs, and notes"
        );

        rev
    }
}

/// Display counts: each visual row contributes exactly once.
/// A mod is one logical change (+1 mod). A moved pair is one logical
/// relocation — only the target side counts (+1 mov); the source side
/// is absorbed like a mod's old line.
///
/// Note: this function cannot know the note count (notes live in the
/// per-repo [`crate::notes::NotesDB`], outside the parsed diff), so it
/// returns `notes: 0`. The pipeline (`process_single_diff_file`) stamps the
/// real count onto `OutputFile::counts.notes` after attaching the file's
/// notes, which feeds the per-file header counts and the
/// [`crate::wire::PipelineOutput::total_counts`] aggregate.
#[tracing::instrument(level = "trace", ret, skip(f), fields(path = %f.path.display()))]
pub fn file_counts(f: &DiffFile) -> FileCounts {
    let mut adds = 0usize;
    let mut dels = 0usize;
    let mut mods = 0usize;
    let mut movs = 0usize;
    for h in &f.hunks {
        for r in &h.rows {
            match r {
                Row::Add { .. } => adds += 1,
                Row::Del { .. } => dels += 1,
                Row::Mod { .. } => mods += 1,
                Row::MovTgt { .. } => movs += 1,
                Row::MovSrc { .. } | Row::Ctx { .. } | Row::Sep(_) => {}
            }
        }
    }
    let counts = FileCounts {
        adds,
        dels,
        mods,
        movs,
        notes: 0,
        in_progress_notes: 0,
        resolved_notes: 0,
    };

    crate::ensure!(
        counts.adds == adds && counts.dels == dels && counts.mods == mods && counts.movs == movs,
        "Calculated FileCounts must match row accumulations"
    );

    counts
}

#[cfg(test)]
mod tests {
    // Unit tests for file and row count calculation.

    use crate::{
        collapse::collapse_hunk_rows,
        counts::{CountKind, FileCounts, file_counts},
        moves::mark_moves,
        parse::{AddLine, DelLine, DiffFile, FileStatus, Hunk, Row},
    };

    fn del(num: u32, text: &str) -> Row {
        Row::del(DelLine::new(num, text))
    }

    fn add(num: u32, text: &str) -> Row {
        Row::add(AddLine::new(num, text))
    }

    fn hunk(rows: Vec<Row>) -> Hunk {
        Hunk {
            old_start: 1,
            old_count: 3,
            new_start: 1,
            new_count: 3,
            section: String::new(),
            rows,
            above_ctx: 0,
            below_ctx: 0,
        }
    }

    fn file(hunks: Vec<Hunk>) -> DiffFile {
        DiffFile {
            path: "f.rs".into(),
            old_path: None,
            old_mode: None,
            new_mode: None,
            status: FileStatus::Modified,
            is_binary: false,
            has_file_headers: false,
            old_bytes: None,
            new_bytes: None,
            new_line_count: 20,
            old_line_count: 20,
            new_content: Vec::new(),
            old_content: Vec::new(),
            hunks,
            raw_hunks: Vec::new(),
            no_content: false,
        }
    }

    // The modified-pair block: after the collapse, the mod absorbs two tail
    // lines (the section add + the closing blank) which count as adds; the
    // absorbed reflow leaves no moved rows.
    #[test]
    fn counts_after_modified_pair_collapse() {
        let mut f = file(vec![hunk(vec![
            del(1, "let old_result = calculate();"),
            add(1, "let new_result = calculate();"),
            add(2, "extra line"),
            add(3, ""), // section break
            del(4, "moved line"),
            add(4, "moved line"),
            add(5, "after the blank"),
        ])]);
        mark_moves(&mut f);
        f.hunks[0].rows = collapse_hunk_rows(&f.hunks[0], None, None, None);
        let counts = file_counts(&f);
        assert_eq!(
            counts,
            FileCounts {
                adds: 3,
                mods: 1,
                movs: 1,
                ..Default::default()
            },
            "counts +3 ~1 ~1 — the mod pair, the moved pair, and the tail lines count as adds"
        );
    }

    // A plain del→add pair that does NOT collapse (no similarity) counts one
    // del and one add.
    #[test]
    fn counts_plain_del_and_add() {
        let mut f = file(vec![hunk(vec![
            del(1, "old one"),
            add(1, "completely different"),
        ])]);
        mark_moves(&mut f);
        f.hunks[0].rows = collapse_hunk_rows(&f.hunks[0], None, None, None);
        let counts = file_counts(&f);
        assert_eq!(counts.adds, 1, "one add");
        assert_eq!(counts.dels, 1, "one del");
        assert_eq!(counts.mods, 0);
        assert_eq!(counts.movs, 0);
    }

    // A moved pair counts as one relocation — only the target side counts.
    #[test]
    fn counts_moved_pair_is_neither_add_nor_del() {
        let mut f = file(vec![hunk(vec![del(1, "moved line"), add(1, "moved line")])]);
        mark_moves(&mut f);
        f.hunks[0].rows = collapse_hunk_rows(&f.hunks[0], None, None, None);
        let counts = file_counts(&f);
        // The moved pair: Row::Mov counts as +1 mov.
        assert_eq!(
            counts,
            FileCounts {
                movs: 1,
                ..Default::default()
            },
            "a moved pair counts as one mov"
        );
    }

    #[test]
    fn segments_collect_nonzero_counts_in_display_order() {
        let counts = FileCounts {
            adds: 15,
            dels: 0,
            mods: 6,
            movs: 2,
            notes: 1,
            in_progress_notes: 2,
            resolved_notes: 3,
        };
        let segments = counts.segments();
        let kinds: Vec<CountKind> = segments.iter().map(|s| s.kind).collect();
        assert_eq!(
            kinds,
            vec![
                CountKind::Adds,
                CountKind::Mods,
                CountKind::Movs,
                CountKind::Notes,
                CountKind::InProgressNotes,
                CountKind::ResolvedNotes,
            ],
            "zero dels must be skipped, order must be stable"
        );
        let texts: Vec<String> = segments
            .iter()
            .map(|s| format!("{}{}", s.marker, s.value))
            .collect();
        assert_eq!(texts, vec!["+15", "~6", "≈2", "💬1", "🔄2", "✅3"]);

        let empty = FileCounts::default().segments();
        assert!(empty.is_empty(), "all-zero counts yield no segments");

        let dels_only = FileCounts {
            dels: 4,
            ..Default::default()
        }
        .segments();
        assert_eq!(dels_only.len(), 1);
        assert_eq!(dels_only[0].kind, CountKind::Dels);
        assert_eq!(dels_only[0].marker, "−");
    }
}
