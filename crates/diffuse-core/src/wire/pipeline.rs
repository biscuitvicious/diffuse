//! Top-Level Pipeline Output & Byte Size Models.
//!
//! Encodes the top-level wire contract payload containing processed file diffs,
//! branch metadata, byte size formatting, and directory prefix analysis.

use std::{
    fmt::{self, Debug, Display},
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use super::OutputFile;
use crate::{
    counts::FileCounts,
    parse::{DiffFile, path_display, serde_vec_path},
};

/// The top-level wire contract payload containing processed file diffs, branch
/// name, and untracked file metadata.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineOutput {
    pub files: Vec<OutputFile>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub branch: String,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        with = "serde_vec_path"
    )]
    pub untracked_skipped: Vec<PathBuf>,
}

impl PipelineOutput {
    /// Project every file to the left (deletion) side, dropping files that
    /// lose all hunks (including purely added files).
    pub fn project_left(&self, context: usize) -> Self {
        Self {
            files: self
                .files
                .iter()
                .filter_map(|f| f.project_left(context))
                .collect(),
            branch: self.branch.clone(),
            untracked_skipped: self.untracked_skipped.clone(),
        }
    }

    /// Project every file to the right (addition) side, dropping files that
    /// lose all hunks (including purely deleted files).
    pub fn project_right(&self, context: usize) -> Self {
        Self {
            files: self
                .files
                .iter()
                .filter_map(|f| f.project_right(context))
                .collect(),
            branch: self.branch.clone(),
            untracked_skipped: self.untracked_skipped.clone(),
        }
    }

    /// Same as [`Self::project_left`], omitting `raw_hunks`, `old_content`,
    /// `new_content`, and `content_runs` for TUI projection caches.
    pub fn project_left_slim(&self, context: usize) -> Self {
        Self {
            files: self
                .files
                .iter()
                .filter_map(|f| f.project_left_slim(context))
                .collect(),
            branch: self.branch.clone(),
            untracked_skipped: self.untracked_skipped.clone(),
        }
    }

    /// Same as [`Self::project_right`], omitting `raw_hunks`, `old_content`,
    /// `new_content`, and `content_runs` for TUI projection caches.
    pub fn project_right_slim(&self, context: usize) -> Self {
        Self {
            files: self
                .files
                .iter()
                .filter_map(|f| f.project_right_slim(context))
                .collect(),
            branch: self.branch.clone(),
            untracked_skipped: self.untracked_skipped.clone(),
        }
    }

    pub fn reverse(mut self) -> Self {
        self.files = self.files.into_iter().map(OutputFile::reverse).collect();
        self
    }

    pub fn reconstruct(&self) -> Vec<DiffFile> {
        self.files.iter().map(OutputFile::reconstruct).collect()
    }

    /// Computes the aggregated line-level modification counts summed across
    /// all files in this output payload, including the total number of review
    /// notes.
    pub fn total_counts(&self) -> FileCounts {
        let mut total = FileCounts::default();
        for f in &self.files {
            total.adds += f.counts.adds;
            total.dels += f.counts.dels;
            total.mods += f.counts.mods;
            total.movs += f.counts.movs;
            total.notes += f.counts.notes;
            total.in_progress_notes += f.counts.in_progress_notes;
            total.resolved_notes += f.counts.resolved_notes;
        }
        total
    }

    /// Computes the longest common directory prefix shared across all files in
    /// the diff (both `path` and `old_path`), if there are 2 or more files.
    /// Returns `Some(prefix)` (e.g. `PathBuf::from("crates/diffuse-core/src")`)
    /// or `None` if there is no shared directory prefix or fewer than 2 files.
    pub fn common_directory_prefix(&self) -> Option<PathBuf> {
        if self.files.len() < 2 {
            return None;
        }

        fn parent_components(path: &Path) -> Vec<Component<'_>> {
            let mut comps: Vec<Component<'_>> = path.components().collect();
            if comps.len() <= 1 {
                return Vec::new();
            }
            comps.pop();
            comps
        }

        let mut prefix = parent_components(&self.files[0].path);
        if prefix.is_empty() {
            return None;
        }

        let shrink = |prefix: &mut Vec<Component<'_>>, path: &Path| -> bool {
            let cand = parent_components(path);
            let common = prefix
                .iter()
                .zip(cand.iter())
                .take_while(|(a, b)| a == b)
                .count();
            prefix.truncate(common);
            !prefix.is_empty()
        };

        if let Some(ref old) = self.files[0].old_path
            && !shrink(&mut prefix, old)
        {
            return None;
        }
        for f in &self.files[1..] {
            if !shrink(&mut prefix, &f.path) {
                return None;
            }
            if let Some(ref old) = f.old_path
                && !shrink(&mut prefix, old)
            {
                return None;
            }
        }
        let mut out = PathBuf::new();
        for comp in prefix {
            out.push(comp.as_os_str());
        }
        Some(out)
    }
}

/// Format a directory prefix [`Path`] for human display with a trailing `/`
/// (preserving `"/"` without duplicating the slash).
#[must_use]
pub fn format_directory_prefix(prefix: &Path) -> String {
    let display = path_display(prefix);
    if display.ends_with('/') {
        display.into_owned()
    } else {
        format!("{display}/")
    }
}

impl PipelineOutput {
    /// Validates cross-pipeline invariants: all files are valid and total
    /// counts match.
    pub fn validate_invariants(&self) -> Result<(), String> {
        for f in &self.files {
            f.validate_invariants()?;
        }
        let total = self.total_counts();
        let mut expected = FileCounts::default();
        for f in &self.files {
            expected.adds += f.counts.adds;
            expected.dels += f.counts.dels;
            expected.mods += f.counts.mods;
            expected.movs += f.counts.movs;
            expected.notes += f.counts.notes;
            expected.in_progress_notes += f.counts.in_progress_notes;
            expected.resolved_notes += f.counts.resolved_notes;
        }
        if total != expected {
            return Err("PipelineOutput total_counts mismatch".to_string());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ByteSize(pub usize);

impl Debug for ByteSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", format_byte_size(self.0))
    }
}

impl Display for ByteSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", format_byte_size(self.0))
    }
}

pub fn format_byte_size(size: usize) -> String {
    let units = ["B", "kB", "MB", "GB", "TB", "PB"];
    let (size, unit) = units
        .into_iter()
        .enumerate()
        .rev()
        .map(|(i, u)| (size as f64 / (1u64 << (i * 10)) as f64, u))
        .find(|&(size, _)| size >= 0.5)
        .unwrap_or((size as f64, "B"));

    // Decimals only below 5.0 adjusted units; at and above, integers.
    let formatted = if size < 5.0 {
        let mut trimmed = format!("{:.1}", size);
        // Trim trailing zeros after the decimal point
        if trimmed.contains('.') {
            trimmed = trimmed
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_string();
        }
        trimmed
    } else {
        format!("{:.0}", size)
    };

    format!("{}{}", formatted, unit)
}

#[cfg(test)]
mod tests {
    use compact_str::CompactString;
    use diffuse_syntax::color::TokenColor;

    use super::*;
    use crate::{
        counts::FileCounts,
        merge::RunKind,
        parse::{FileStatus, RowKind},
        wire::{OutputHunk, OutputRow, OutputRun},
    };

    fn make_run(kind: RunKind, text: &str) -> OutputRun {
        OutputRun {
            kind,
            color: TokenColor::Default,
            sgr: None,
            text: CompactString::new(text),
        }
    }

    #[test]
    fn test_pipeline_output_project_left_drops_added_and_zeroes_adds() {
        // Build a minimal two-file output: one added, one modified.
        let added_file = OutputFile {
            path: PathBuf::from("added.rs"),
            status: FileStatus::Added,
            counts: FileCounts {
                adds: 2,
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
                        runs: vec![make_run(RunKind::Add, "a")],
                        wholesale: false,
                        group: None,
                    },
                    OutputRow {
                        kind: RowKind::Add,
                        mov_side: None,
                        new_line: Some(2),
                        old_line: None,
                        runs: vec![make_run(RunKind::Add, "b")],
                        wholesale: false,
                        group: None,
                    },
                ],
            }],
            ..Default::default()
        };
        let modified_file = OutputFile {
            path: PathBuf::from("mod.rs"),
            status: FileStatus::Modified,
            counts: FileCounts {
                adds: 1,
                dels: 1,
                mods: 0,
                ..Default::default()
            },
            hunks: vec![OutputHunk {
                old_start: 1,
                old_count: 2,
                new_start: 1,
                new_count: 2,
                rows: vec![
                    OutputRow {
                        kind: RowKind::Del,
                        mov_side: None,
                        new_line: None,
                        old_line: Some(1),
                        runs: vec![make_run(RunKind::Del, "old")],
                        wholesale: false,
                        group: None,
                    },
                    OutputRow {
                        kind: RowKind::Add,
                        mov_side: None,
                        new_line: Some(1),
                        old_line: None,
                        runs: vec![make_run(RunKind::Add, "new")],
                        wholesale: false,
                        group: None,
                    },
                ],
            }],
            ..Default::default()
        };
        let out = PipelineOutput {
            files: vec![added_file, modified_file],
            branch: String::new(),
            untracked_skipped: Vec::new(),
        };

        let left = out.project_left(4);
        // added file dropped
        assert_eq!(left.files.len(), 1);
        assert_eq!(left.files[0].path, PathBuf::from("mod.rs"));
        // adds count is 0
        assert_eq!(left.files[0].counts.adds, 0);
        // del row survives
        assert!(
            left.files[0].hunks[0]
                .rows
                .iter()
                .any(|r| r.kind == RowKind::Del)
        );
        // no add rows
        assert!(
            !left.files[0].hunks[0]
                .rows
                .iter()
                .any(|r| r.kind == RowKind::Add)
        );
    }

    #[test]
    fn test_pipeline_output_project_right_drops_deleted_and_zeroes_dels() {
        let deleted_file = OutputFile {
            path: PathBuf::from("deleted.rs"),
            status: FileStatus::Deleted,
            counts: FileCounts {
                dels: 2,
                ..Default::default()
            },
            hunks: vec![OutputHunk {
                old_start: 1,
                old_count: 2,
                new_start: 0,
                new_count: 0,
                rows: vec![OutputRow {
                    kind: RowKind::Del,
                    mov_side: None,
                    new_line: None,
                    old_line: Some(1),
                    runs: vec![make_run(RunKind::Del, "a")],
                    wholesale: false,
                    group: None,
                }],
            }],
            ..Default::default()
        };
        let modified_file = OutputFile {
            path: PathBuf::from("mod.rs"),
            status: FileStatus::Modified,
            counts: FileCounts {
                adds: 1,
                dels: 1,
                ..Default::default()
            },
            hunks: vec![OutputHunk {
                old_start: 1,
                old_count: 2,
                new_start: 1,
                new_count: 2,
                rows: vec![
                    OutputRow {
                        kind: RowKind::Del,
                        mov_side: None,
                        new_line: None,
                        old_line: Some(1),
                        runs: vec![make_run(RunKind::Del, "old")],
                        wholesale: false,
                        group: None,
                    },
                    OutputRow {
                        kind: RowKind::Add,
                        mov_side: None,
                        new_line: Some(1),
                        old_line: None,
                        runs: vec![make_run(RunKind::Add, "new")],
                        wholesale: false,
                        group: None,
                    },
                ],
            }],
            ..Default::default()
        };
        let out = PipelineOutput {
            files: vec![deleted_file, modified_file],
            branch: String::new(),
            untracked_skipped: Vec::new(),
        };

        let right = out.project_right(4);
        assert_eq!(right.files.len(), 1);
        assert_eq!(right.files[0].counts.dels, 0);
        assert!(
            right.files[0].hunks[0]
                .rows
                .iter()
                .any(|r| r.kind == RowKind::Add)
        );
        assert!(
            !right.files[0].hunks[0]
                .rows
                .iter()
                .any(|r| r.kind == RowKind::Del)
        );
    }

    #[test]
    fn test_project_mod_row_keeps_mod_and_projects_runs() {
        let row = OutputRow {
            kind: RowKind::Mod,
            mov_side: None,
            new_line: Some(2),
            old_line: Some(2),
            runs: vec![
                make_run(RunKind::Ctx, "x = "),
                make_run(RunKind::Del, "1"),
                make_run(RunKind::Add, "2"),
            ],
            wholesale: false,
            group: None,
        };
        let hunk = OutputHunk {
            old_start: 2,
            old_count: 1,
            new_start: 2,
            new_count: 1,
            rows: vec![row],
        };
        let file = OutputFile {
            path: PathBuf::from("m.rs"),
            status: FileStatus::Modified,
            counts: FileCounts {
                mods: 1,
                ..Default::default()
            },
            hunks: vec![hunk],
            ..Default::default()
        };
        let out = PipelineOutput {
            files: vec![file],
            branch: String::new(),
            untracked_skipped: Vec::new(),
        };
        let left = out.project_left(4);
        assert_eq!(left.files[0].hunks[0].rows[0].kind, RowKind::Mod);
        assert_eq!(left.files[0].hunks[0].rows[0].old_line, Some(2));
        assert_eq!(left.files[0].hunks[0].rows[0].new_line, Some(2));
        // add run removed
        assert!(
            !left.files[0].hunks[0].rows[0]
                .runs
                .iter()
                .any(|r| r.kind.is_add_like())
        );
        let right = out.project_right(4);
        assert_eq!(right.files[0].hunks[0].rows[0].kind, RowKind::Mod);
        assert_eq!(right.files[0].hunks[0].rows[0].old_line, Some(2));
        assert_eq!(right.files[0].hunks[0].rows[0].new_line, Some(2));
        assert!(
            !right.files[0].hunks[0].rows[0]
                .runs
                .iter()
                .any(|r| r.kind.is_del_like())
        );
    }

    #[test]
    fn test_project_slim_omits_ancillary_and_slices_expanded_context() {
        let mut rows = Vec::new();
        for line in 1..=30u32 {
            let row = match line {
                5 => OutputRow {
                    kind: RowKind::Del,
                    mov_side: None,
                    new_line: None,
                    old_line: Some(line),
                    runs: vec![make_run(RunKind::Del, "removed")],
                    wholesale: false,
                    group: None,
                },
                25 => OutputRow {
                    kind: RowKind::Add,
                    mov_side: None,
                    new_line: Some(line),
                    old_line: None,
                    runs: vec![make_run(RunKind::Add, "added")],
                    wholesale: false,
                    group: None,
                },
                _ => OutputRow {
                    kind: RowKind::Ctx,
                    mov_side: None,
                    new_line: Some(line),
                    old_line: Some(line),
                    runs: vec![make_run(RunKind::Ctx, "ctx")],
                    wholesale: false,
                    group: None,
                },
            };
            rows.push(row);
        }
        let hunk = OutputHunk {
            old_start: 1,
            old_count: 30,
            new_start: 1,
            new_count: 30,
            rows,
        };
        let file = OutputFile {
            path: PathBuf::from("big.rs"),
            status: FileStatus::Modified,
            counts: FileCounts {
                adds: 1,
                dels: 1,
                ..Default::default()
            },
            old_content: vec!["old".into()],
            new_content: vec!["new".into()],
            content_runs: vec![vec![make_run(RunKind::Ctx, "old")]],
            raw_hunks: vec![hunk.clone()],
            hunks: vec![hunk],
            ..Default::default()
        };
        let out = PipelineOutput {
            files: vec![file],
            branch: String::new(),
            untracked_skipped: Vec::new(),
        };

        let left_full = out.project_left(2);
        let left_slim = out.project_left_slim(2);
        assert_eq!(left_slim.files[0].hunks, left_full.files[0].hunks);
        assert_eq!(left_slim.files[0].counts, left_full.files[0].counts);
        assert_eq!(left_slim.files[0].hunks.len(), 1);
        assert_eq!(left_slim.files[0].hunks[0].rows.len(), 5);
        assert!(left_slim.files[0].old_content.is_empty());
        assert!(left_slim.files[0].new_content.is_empty());
        assert!(left_slim.files[0].content_runs.is_empty());
        assert!(left_slim.files[0].raw_hunks.is_empty());

        let right_full = out.project_right(2);
        let right_slim = out.project_right_slim(2);
        assert_eq!(right_slim.files[0].hunks, right_full.files[0].hunks);
        assert_eq!(right_slim.files[0].counts, right_full.files[0].counts);
        assert_eq!(right_slim.files[0].hunks.len(), 1);
        assert_eq!(right_slim.files[0].hunks[0].rows.len(), 5);
        assert!(right_slim.files[0].old_content.is_empty());
        assert!(right_slim.files[0].new_content.is_empty());
        assert!(right_slim.files[0].content_runs.is_empty());
        assert!(right_slim.files[0].raw_hunks.is_empty());
    }
}
