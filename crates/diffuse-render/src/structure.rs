//! Plain-text structural diff output renderer.
//!
//! Emits a style-free representation of every file, hunk, and row via
//! [`OutputRow`]'s [`Display`](std::fmt::Display) form for inspection,
//! regression diffing, and automated verification.

use std::fmt::Write as _;

use crate::core::{
    parse::path_display,
    wire::{OutputFile, PipelineOutput},
};

/// Render the structural representation of a single analyzed file.
///
/// Emits `=== <path> ===`, followed by each hunk's `@@ -old,count +new,count
/// @@` header and one line per row using [`OutputRow`]'s `Display` format,
/// terminated with a trailing blank line. Files with zero hunks (such as pure
/// renames or binary entries) emit only the file header and blank line.
pub fn render_file_structure(file: &OutputFile) -> String {
    let mut out = String::new();
    write_file_structure(file, &mut out);
    out
}

/// Render the structural representation of an entire pipeline output.
///
/// Concatenates [`render_file_structure`] for every file in order. An empty
/// [`PipelineOutput`] produces an empty string.
pub fn render_structure_output(output: &PipelineOutput) -> String {
    let mut out = String::new();
    for file in &output.files {
        write_file_structure(file, &mut out);
    }
    out
}

fn write_file_structure(file: &OutputFile, out: &mut String) {
    let _ = writeln!(out, "=== {} ===", path_display(&file.path));
    for hunk in &file.hunks {
        let _ = writeln!(
            out,
            "@@ -{},{} +{},{} @@",
            hunk.old_start, hunk.old_count, hunk.new_start, hunk.new_count
        );
        for row in &hunk.rows {
            let _ = writeln!(out, "{row}");
        }
    }
    out.push('\n');
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::core::{
        pipeline::run_pipeline,
        wire::{OutputHunk, OutputRow, OutputRun},
    };

    #[test]
    fn empty_pipeline_output_renders_empty_string() {
        let output = PipelineOutput {
            files: Vec::new(),
            branch: String::new(),
            untracked_skipped: Vec::new(),
        };
        assert_eq!(render_structure_output(&output), "");
    }

    #[test]
    fn zero_hunk_file_renders_header_and_blank_line() {
        let file = OutputFile {
            path: PathBuf::from("renamed.rs"),
            ..OutputFile::default()
        };
        assert_eq!(render_file_structure(&file), "=== renamed.rs ===\n\n");
        let output = PipelineOutput {
            files: vec![file],
            branch: String::new(),
            untracked_skipped: Vec::new(),
        };
        assert_eq!(render_structure_output(&output), "=== renamed.rs ===\n\n");
    }

    #[test]
    fn multi_file_multi_hunk_matches_per_file_concatenation() {
        let diff = concat!(
            "diff --git a/a.rs b/a.rs\n",
            "--- a/a.rs\n",
            "+++ b/a.rs\n",
            "@@ -1,2 +1,2 @@\n",
            "-let path = \"foo\\\\bar\";\n",
            "+let path = \"baz\\\\qux\";\n",
            " let keep = 1;\n",
            "@@ -10,1 +10,2 @@\n",
            " ctx();\n",
            "+added();\n",
            "diff --git a/b.rs b/b.rs\n",
            "--- a/b.rs\n",
            "+++ b/b.rs\n",
            "@@ -1,1 +1,0 @@\n",
            "-removed();\n",
        );
        let output = run_pipeline(diff, None);
        assert_eq!(output.files.len(), 2);

        let full = render_structure_output(&output);
        let joined: String = output.files.iter().map(render_file_structure).collect();
        assert_eq!(full, joined);
        assert!(full.contains("=== a.rs ===\n"));
        assert!(full.contains("@@ -1,5 +1,5 @@\n"));
        assert!(full.contains("@@ -7,4 +7,5 @@\n"));
        assert!(full.contains("=== b.rs ===\n"));
        assert!(full.contains("@@ -1,1 +1,0 @@\n"));
        assert!(full.contains("\\\\"));
    }

    #[test]
    fn row_display_escapes_control_characters() {
        let file = OutputFile {
            path: PathBuf::from("ctrl.txt"),
            hunks: vec![OutputHunk {
                old_start: 1,
                old_count: 0,
                new_start: 1,
                new_count: 1,
                rows: vec![OutputRow {
                    kind: crate::core::parse::RowKind::Add,
                    mov_side: None,
                    old_line: None,
                    new_line: Some(1),
                    runs: vec![OutputRun::new(
                        crate::core::merge::RunKind::Add,
                        "a\tb\\c\x07",
                    )],
                    wholesale: false,
                    group: None,
                }],
            }],
            ..OutputFile::default()
        };
        let rendered = render_file_structure(&file);
        assert_eq!(
            rendered,
            format!(
                "=== ctrl.txt ===\n@@ -1,0 +1,1 @@\n{}\n\n",
                file.hunks[0].rows[0]
            )
        );
        assert!(rendered.contains("\\\\"));
        assert!(rendered.contains("\\a"));
        assert!(rendered.contains("\\t"));
    }
}
