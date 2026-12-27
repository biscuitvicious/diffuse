use diffuse_parse::{AddLine, CtxLine, DelLine, Hunk, Row};
use gix::{
    bstr::ByteSlice,
    diff::blob::{
        Algorithm, InternedInput, UnifiedDiff, diff_with_slider_heuristics,
        unified_diff::{ConsumeHunk, ContextSize, DiffLineKind, HunkHeader},
    },
};

use super::line::{DiffLines, WhitespaceMode, split_lines};

/// Hunk consumer accumulating structured [`diffuse_parse::Hunk`] instances
/// and optional unified diff text.
pub struct AstHunkConsumer<'a> {
    pub hunks: Vec<Hunk>,
    pub patch: String,
    old_lines: &'a [&'a [u8]],
    new_lines: &'a [&'a [u8]],
    build_patch: bool,
}

impl<'a> AstHunkConsumer<'a> {
    pub fn new(old_lines: &'a [&'a [u8]], new_lines: &'a [&'a [u8]]) -> Self {
        Self {
            hunks: Vec::new(),
            patch: String::new(),
            old_lines,
            new_lines,
            build_patch: true,
        }
    }

    pub fn new_ast_only(old_lines: &'a [&'a [u8]], new_lines: &'a [&'a [u8]]) -> Self {
        Self {
            hunks: Vec::new(),
            patch: String::new(),
            old_lines,
            new_lines,
            build_patch: false,
        }
    }
}

impl<'a> ConsumeHunk for AstHunkConsumer<'a> {
    type Out = (Vec<Hunk>, String);

    fn consume_hunk(
        &mut self,
        header: HunkHeader,
        lines: &[(DiffLineKind, &[u8])],
    ) -> std::io::Result<()> {
        let mut hunk = Hunk {
            old_start: header.before_hunk_start,
            old_count: header.before_hunk_len,
            new_start: header.after_hunk_start,
            new_count: header.after_hunk_len,
            section: String::new(),
            rows: Vec::with_capacity(lines.len()),
            above_ctx: 0,
            below_ctx: 0,
        };

        if self.build_patch {
            use std::fmt::Write;
            let _ = writeln!(
                self.patch,
                "@@ -{},{} +{},{} @@",
                header.before_hunk_start,
                header.before_hunk_len,
                header.after_hunk_start,
                header.after_hunk_len
            );
        }

        let mut old_pos = header.before_hunk_start;
        let mut new_pos = header.after_hunk_start;

        for &(kind, fallback_bytes) in lines {
            let line_bytes = match kind {
                DiffLineKind::Context => {
                    if new_pos > 0 && (new_pos as usize) <= self.new_lines.len() {
                        self.new_lines[(new_pos - 1) as usize]
                    } else if old_pos > 0 && (old_pos as usize) <= self.old_lines.len() {
                        self.old_lines[(old_pos - 1) as usize]
                    } else {
                        fallback_bytes
                    }
                }
                DiffLineKind::Remove => {
                    if old_pos > 0 && (old_pos as usize) <= self.old_lines.len() {
                        self.old_lines[(old_pos - 1) as usize]
                    } else {
                        fallback_bytes
                    }
                }
                DiffLineKind::Add => {
                    if new_pos > 0 && (new_pos as usize) <= self.new_lines.len() {
                        self.new_lines[(new_pos - 1) as usize]
                    } else {
                        fallback_bytes
                    }
                }
            };

            let text = line_bytes.to_str_lossy();
            let text_trimmed = text.trim_end_matches(['\r', '\n']);

            match kind {
                DiffLineKind::Context => {
                    if self.build_patch {
                        self.patch.push(' ');
                        self.patch.push_str(&text);
                        if !text.ends_with('\n') {
                            self.patch.push('\n');
                        }
                    }
                    hunk.rows.push(Row::ctx(CtxLine::new(
                        old_pos,
                        new_pos,
                        text_trimmed.to_string(),
                    )));
                    old_pos += 1;
                    new_pos += 1;
                }
                DiffLineKind::Remove => {
                    if self.build_patch {
                        self.patch.push('-');
                        self.patch.push_str(&text);
                        if !text.ends_with('\n') {
                            self.patch.push('\n');
                        }
                    }
                    hunk.rows
                        .push(Row::del(DelLine::new(old_pos, text_trimmed.to_string())));
                    old_pos += 1;
                }
                DiffLineKind::Add => {
                    if self.build_patch {
                        self.patch.push('+');
                        self.patch.push_str(&text);
                        if !text.ends_with('\n') {
                            self.patch.push('\n');
                        }
                    }
                    hunk.rows
                        .push(Row::add(AddLine::new(new_pos, text_trimmed.to_string())));
                    new_pos += 1;
                }
            }
        }

        self.hunks.push(hunk);
        Ok(())
    }

    fn finish(self) -> Self::Out {
        (self.hunks, self.patch)
    }
}

/// Compute unified diff hunks and patch text between two byte buffers.
pub fn diff_buffers(
    old: &[u8],
    new: &[u8],
    context: u32,
    mode: WhitespaceMode,
) -> (Vec<Hunk>, String) {
    let old_lines = split_lines(old);
    let new_lines = split_lines(new);
    let old_source = DiffLines::new(old, mode);
    let new_source = DiffLines::new(new, mode);
    let input = InternedInput::new(old_source, new_source);
    let diff = diff_with_slider_heuristics(Algorithm::Histogram, &input);
    let consumer = AstHunkConsumer::new(&old_lines, &new_lines);
    let unified = UnifiedDiff::new(&diff, &input, consumer, ContextSize::symmetrical(context));
    unified.consume().unwrap_or_default()
}

/// Compute structured diff hunks between two byte buffers without formatting
/// unified patch text.
pub fn diff_buffers_ast(old: &[u8], new: &[u8], context: u32, mode: WhitespaceMode) -> Vec<Hunk> {
    let old_lines = split_lines(old);
    let new_lines = split_lines(new);
    let old_source = DiffLines::new(old, mode);
    let new_source = DiffLines::new(new, mode);
    let input = InternedInput::new(old_source, new_source);
    let diff = diff_with_slider_heuristics(Algorithm::Histogram, &input);
    let consumer = AstHunkConsumer::new_ast_only(&old_lines, &new_lines);
    let unified = UnifiedDiff::new(&diff, &input, consumer, ContextSize::symmetrical(context));
    unified.consume().unwrap_or_default().0
}

/// Convenience wrapper for diffing string slices.
pub fn diff_text(old: &str, new: &str, context: u32, mode: WhitespaceMode) -> (Vec<Hunk>, String) {
    diff_buffers(old.as_bytes(), new.as_bytes(), context, mode)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_diff_text_identical() {
        let text = "fn foo() {\n    println!(\"hello\");\n}\n";
        let (hunks, patch) = diff_text(text, text, 3, WhitespaceMode::TrimEquality);
        assert!(hunks.is_empty());
        assert!(patch.is_empty());
    }

    #[test]
    fn test_diff_text_trim_equality_leading_trailing() {
        let old = "fn foo() {\n    let a = 1;\n    let b = 2;\n}\n";
        let new = "fn foo() {\n        let a = 1;\n        let b = 2;\n}\n";

        // Exact mode catches indentation difference
        let (exact_hunks, exact_patch) = diff_text(old, new, 3, WhitespaceMode::Exact);
        assert_eq!(exact_hunks.len(), 1);
        assert!(exact_patch.contains("-    let a = 1;"));
        assert!(exact_patch.contains("+        let a = 1;"));

        // TrimEquality mode treats re-indented lines as equivalent (0 hunks)
        let (trim_hunks, trim_patch) = diff_text(old, new, 3, WhitespaceMode::TrimEquality);
        assert!(trim_hunks.is_empty());
        assert!(trim_patch.is_empty());
    }

    #[test]
    fn test_diff_text_trim_equality_internal_whitespace_preserved() {
        let old = "let a = 1;\n";
        let new = "let  a = 1;\n";

        // Internal whitespace differences are preserved under TrimEquality
        let (hunks, patch) = diff_text(old, new, 3, WhitespaceMode::TrimEquality);
        assert_eq!(hunks.len(), 1);
        assert!(patch.contains("-let a = 1;\n"));
        assert!(patch.contains("+let  a = 1;\n"));
    }

    #[test]
    fn test_diff_text_structure_and_context() {
        let old = "c1\nc2\nold_mid\nc3\nc4\n";
        let new = "c1\nc2\nnew_mid\nc3\nc4\n";

        let (hunks, patch) = diff_text(old, new, 2, WhitespaceMode::TrimEquality);
        assert_eq!(hunks.len(), 1);
        let h = &hunks[0];
        assert_eq!(h.old_start, 1);
        assert_eq!(h.old_count, 5);
        assert_eq!(h.new_start, 1);
        assert_eq!(h.new_count, 5);
        assert_eq!(h.rows.len(), 6); // c1, c2, -old_mid, +new_mid, c3, c4

        assert!(
            matches!(&h.rows[0], Row::Ctx { line: c, .. } if c.old_pos == 1 && c.new_pos == 1 && c.text == "c1")
        );
        assert!(
            matches!(&h.rows[1], Row::Ctx { line: c, .. } if c.old_pos == 2 && c.new_pos == 2 && c.text == "c2")
        );
        assert!(
            matches!(&h.rows[2], Row::Del { line: d, .. } if d.num == 3 && d.text == "old_mid")
        );
        assert!(
            matches!(&h.rows[3], Row::Add { line: a, .. } if a.num == 3 && a.text == "new_mid")
        );
        assert!(
            matches!(&h.rows[4], Row::Ctx { line: c, .. } if c.old_pos == 4 && c.new_pos == 4 && c.text == "c3")
        );
        assert!(
            matches!(&h.rows[5], Row::Ctx { line: c, .. } if c.old_pos == 5 && c.new_pos == 5 && c.text == "c4")
        );

        assert!(patch.starts_with("@@ -1,5 +1,5 @@\n"));
    }

    #[test]
    fn test_trim_equality_preserves_indentation() {
        let old = "\
fn outer() {
    fn inner() {
        // level 2
    }
}
fn other() {
    let x = 1;
}
";
        let new = "\
fn outer() {
    fn inner() {
        // level 2 modified
    }
}
fn other() {
    let x = 2;
}
";
        let (hunks, patch) = diff_text(old, new, 3, WhitespaceMode::TrimEquality);
        assert!(!hunks.is_empty());
        // Verify that the indentation of closing braces at different
        // indentation levels is preserved accurately without interning bleed.
        // In a unified diff, context lines are prefixed with ' ', so 4 leading
        // spaces becomes 5 leading spaces.
        assert!(patch.contains("     }\n }\n"));
        for hunk in &hunks {
            for row in &hunk.rows {
                if row.text().trim() == "}" {
                    // Must be either "    }" (4 spaces) or "}" (0 spaces), not
                    // corrupted
                    assert!(row.text() == "    }" || row.text() == "}");
                }
            }
        }
    }
}
