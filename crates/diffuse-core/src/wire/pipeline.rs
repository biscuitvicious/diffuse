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
