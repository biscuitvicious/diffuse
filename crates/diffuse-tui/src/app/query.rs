//! Row queries — coordinate and content access over the flat list.

use crate::{
    core::{
        parse::RowKind,
        pipeline::context_line_runs_with_state,
        wire::{OutputFile, OutputRow, OutputRun, PipelineOutput},
    },
    types::{FlatRow, FlatRowKind, ModRowKey},
};

use super::AppState;

impl AppState {
    pub fn row_of(&self, fr: &FlatRow) -> Option<&OutputRow> {
        Self::row_from_output(self.active_output(), self.raw_diff, fr)
    }

    pub fn row_from_output<'a>(
        output: &'a PipelineOutput,
        raw_diff: bool,
        fr: &FlatRow,
    ) -> Option<&'a OutputRow> {
        let (hunk_idx, row_idx) = match fr.kind {
            FlatRowKind::DiffRow {
                hunk_idx, row_idx, ..
            }
            | FlatRowKind::ExpandedMod {
                hunk_idx, row_idx, ..
            } => (hunk_idx, row_idx),
            _ => return None,
        };
        let file = output.files.get(fr.file_idx).unwrap_or_else(|| {
            panic!(
                "FlatRow file_idx {} out of bounds (output has {} files)",
                fr.file_idx,
                output.files.len()
            )
        });
        if raw_diff {
            let hunks = if !file.raw_hunks.is_empty() {
                &file.raw_hunks
            } else {
                &file.hunks
            };
            let hunk = hunks.get(hunk_idx).unwrap_or_else(|| {
                panic!(
                    "FlatRow hunk_idx {} out of bounds for '{}' (has {} hunks)",
                    hunk_idx,
                    file.path.display(),
                    hunks.len()
                )
            });
            Some(hunk.rows.get(row_idx).unwrap_or_else(|| {
                panic!(
                    "FlatRow row_idx {} out of bounds for '{}' hunk {} (has {} rows)",
                    row_idx,
                    file.path.display(),
                    hunk_idx,
                    hunk.rows.len()
                )
            }))
        } else {
            let hunk = file.hunks.get(hunk_idx).unwrap_or_else(|| {
                panic!(
                    "FlatRow hunk_idx {} out of bounds for '{}' (has {} hunks)",
                    hunk_idx,
                    file.path.display(),
                    file.hunks.len()
                )
            });
            Some(hunk.rows.get(row_idx).unwrap_or_else(|| {
                panic!(
                    "FlatRow row_idx {} out of bounds for '{}' hunk {} (has {} rows)",
                    row_idx,
                    file.path.display(),
                    hunk_idx,
                    hunk.rows.len()
                )
            }))
        }
    }

    pub fn flat_coord(output: &PipelineOutput, raw_diff: bool, fr: &FlatRow) -> Option<u32> {
        let row = Self::row_from_output(output, raw_diff, fr)?;
        match fr.kind {
            FlatRowKind::ExpandedMod {
                side: diffuse_core::ModSide::Del,
                ..
            } => row.old_line,
            FlatRowKind::ExpandedMod {
                side: diffuse_core::ModSide::Add,
                ..
            } => row.new_line,
            _ => Self::row_coord(row),
        }
    }

    pub fn flat_row_coord(&self, fr: &FlatRow) -> Option<u32> {
        Self::flat_coord(self.active_output(), self.raw_diff, fr)
    }

    pub fn row_coord(row: &OutputRow) -> Option<u32> {
        row.new_line.or(row.old_line)
    }

    pub(crate) fn get_line_runs(f: &OutputFile, line_num: u32, line_text: &str) -> Vec<OutputRun> {
        let line_idx = (line_num.saturating_sub(1)) as usize;
        if let Some(runs) = f.content_runs.get(line_idx)
            && !runs.is_empty()
        {
            return runs.clone();
        }
        let ext = diffuse_syntax::registry::lang_ext_for_path(&f.path).unwrap_or("");
        let state = diffuse_syntax::registry::lang_profile(ext)
            .filter(|p| p.block_comment)
            .map(|p| {
                f.new_content.iter().take(line_idx).fold(
                    diffuse_syntax::profile::BlockCommentState::default(),
                    |s, l| p.advance_block_comment_state(l, s),
                )
            })
            .unwrap_or_default();
        context_line_runs_with_state(line_text, Some(line_num), ext, state)
    }

    pub(crate) fn flat_pos_of_coord(
        &self,
        file_idx: usize,
        new_line: Option<u32>,
        old_line: Option<u32>,
    ) -> Option<usize> {
        self.flat.iter().position(|fr| {
            fr.file_idx == file_idx
                && fr.is_diff_row()
                && self.row_of(fr).is_some_and(|r| {
                    if let Some(nl) = new_line {
                        r.new_line == Some(nl)
                    } else if let Some(ol) = old_line {
                        r.old_line == Some(ol)
                    } else {
                        false
                    }
                })
        })
    }

    pub(crate) fn next_coord_row(&self, from: usize) -> usize {
        for i in from..self.flat.len() {
            if self.flat_row_coord(&self.flat[i]).is_some() {
                return i;
            }
        }
        from
    }

    pub(crate) fn prev_coord_row(&self, from: usize) -> usize {
        let hi = from.min(self.flat.len().saturating_sub(1));
        for i in (0..=hi).rev() {
            if self.flat_row_coord(&self.flat[i]).is_some() {
                return i;
            }
        }
        from
    }

    #[inline]
    pub fn total_mod_rows(&self) -> usize {
        self.active_output().total_counts().mods
    }

    #[inline]
    pub fn is_mod_expanded(&self, file_idx: usize, row: &OutputRow) -> bool {
        if !self.allows_mod_expansion() {
            false
        } else {
            self.expanded_mods.contains(&ModRowKey::new(file_idx, row))
        }
    }

    #[inline]
    pub fn is_cursor_on_mod_row(&self) -> bool {
        let Some(item) = self.flat.get(self.row_idx) else {
            return false;
        };
        if item.is_expanded_mod() {
            return true;
        }
        if !item.is_diff_row() {
            return false;
        }
        self.row_of(item).is_some_and(|r| r.kind == RowKind::Mod)
    }
}

#[cfg(test)]
mod tests {
    use crate::{app::AppState, types::FlatRow};

    #[test]
    fn test_flat_coord_for_expanded_mod() {
        let diff = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,1 +1,1 @@\n-hello old world\n+hello new world\n";
        let output = crate::core::pipeline::run_pipeline_full(
            diff,
            None,
            None,
            crate::core::PipelineOptions::default(),
        );
        let fr_del = FlatRow::expanded_mod(
            0,
            0,
            0,
            diffuse_core::ModSide::Del,
            Some(diffuse_core::GroupGlyph::Top),
        );
        let fr_add = FlatRow::expanded_mod(
            0,
            0,
            0,
            diffuse_core::ModSide::Add,
            Some(diffuse_core::GroupGlyph::Bottom),
        );
        assert_eq!(AppState::flat_coord(&output, false, &fr_del), Some(1));
        assert_eq!(AppState::flat_coord(&output, false, &fr_add), Some(1));
    }

    #[test]
    fn test_get_line_runs_tracks_multiline_block_comment() {
        use std::path::PathBuf;

        use diffuse_core::wire::OutputFile;
        use diffuse_syntax::color::TokenColor;

        let new_content = vec![
            "/**".to_string(),
            " * doc line".to_string(),
            " */".to_string(),
            "const x = 1;".to_string(),
        ];
        let file = OutputFile {
            path: PathBuf::from("a.js"),
            new_line_count: new_content.len(),
            new_content,
            load_state: diffuse_core::wire::FileLoadState::Loaded,
            ..Default::default()
        };

        let line2 = AppState::get_line_runs(&file, 2, " * doc line");
        assert!(
            line2
                .iter()
                .any(|r| r.color == TokenColor::Comment && r.text == "* doc line"),
            "expanded context line inside JS block comment must be Comment: {line2:?}"
        );

        let line4 = AppState::get_line_runs(&file, 4, "const x = 1;");
        assert!(
            line4
                .iter()
                .any(|r| r.color == TokenColor::Keyword && r.text.trim() == "const"),
            "code line after JS block comment must highlight normally: {line4:?}"
        );
    }
}
