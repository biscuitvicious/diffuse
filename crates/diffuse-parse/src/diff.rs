//! Unified diff parser for streaming and batch changesets.

use std::path::Path;

use crate::{
    error::{HunkCountMismatch, check_hunk},
    file::{
        DiffFile, FileStatus, hunk_path, is_valid_diff_file, parse_diff_git_paths, unquote_git_path,
    },
    hunk::{Hunk, parse_hunk_header},
    path::{path_display, path_is_empty},
    row::{AddLine, CtxLine, DelLine, Row},
};

/// The bare zero-hunk content section a suppressed path carries: complete
/// `---`/`+++` file headers, no hunks.
pub fn zero_hunk_section(path: impl AsRef<Path>) -> String {
    let display = path_display(path.as_ref());
    format!("diff --git a/{display} b/{display}\n--- a/{display}\n+++ b/{display}\n")
}

/// Controls which auxiliary fields are materialized while parsing a unified
/// diff stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseDiffOptions {
    /// Populate `DiffFile::raw_hunks` alongside `DiffFile::hunks`.
    pub include_raw_hunks: bool,
    /// Accumulate each file's raw unified diff text for the callback.
    pub include_raw_text: bool,
}

impl Default for ParseDiffOptions {
    fn default() -> Self {
        Self {
            include_raw_hunks: true,
            include_raw_text: true,
        }
    }
}

/// Validate the just-closed hunk: row line numbers advance one unit per
/// consumed side as rows parse, so at hunk close the running counters minus
/// the hunk starts equal the carried extents, which must match the declaration
/// — any disagreement means the header lied and parsing stops.
fn close_hunk(cur: &DiffFile, oi: u32, ni: u32) -> Result<(), HunkCountMismatch> {
    if let Some(h) = cur.hunks.last() {
        check_hunk(
            &cur.path,
            h.old_start,
            h.new_start,
            h.old_count,
            h.new_count,
            oi.saturating_sub(h.old_start),
            ni.saturating_sub(h.new_start),
        )?;
    }
    Ok(())
}

/// Incremental state machine for line-by-line unified diff parsing.
struct DiffLineParser {
    opts: ParseDiffOptions,
    cur: Option<DiffFile>,
    cur_raw: String,
    oi: u32,
    ni: u32,
}

impl DiffLineParser {
    fn new(opts: ParseDiffOptions) -> Self {
        Self {
            opts,
            cur: None,
            cur_raw: String::new(),
            oi: 1,
            ni: 1,
        }
    }

    fn feed_line(
        &mut self,
        line: &str,
        on_file: &mut impl FnMut(DiffFile, String),
    ) -> Result<(), HunkCountMismatch> {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            if let Some(c) = self.cur.take() {
                if is_valid_diff_file(&c) {
                    close_hunk(&c, self.oi, self.ni)?;
                    on_file(c, std::mem::take(&mut self.cur_raw));
                } else {
                    self.cur_raw.clear();
                }
            } else {
                self.cur_raw.clear();
            }
            if self.opts.include_raw_text {
                self.cur_raw.push_str(line);
                self.cur_raw.push('\n');
            }
            let (_p_a, p_b) = parse_diff_git_paths(rest);
            self.cur = Some(DiffFile {
                path: p_b.unwrap_or_default(),
                old_path: None,
                old_mode: None,
                new_mode: None,
                status: FileStatus::Modified,
                is_binary: false,
                has_file_headers: false,
                old_bytes: None,
                new_bytes: None,
                new_line_count: 0,
                old_line_count: 0,
                new_content: Vec::new(),
                old_content: Vec::new(),
                hunks: Vec::new(),
                raw_hunks: Vec::new(),
                no_content: false,
            });
            return Ok(());
        } else if self.cur.is_none() {
            return Ok(());
        } else if self.opts.include_raw_text {
            self.cur_raw.push_str(line);
            self.cur_raw.push('\n');
        }

        let in_hunks = self.cur.as_ref().is_some_and(|c| !c.hunks.is_empty());
        if line.starts_with("@@ ") {
            if let Some((old_start, old_count, new_start, new_count, section_str)) =
                parse_hunk_header(line)
            {
                if let Some(c) = self.cur.as_ref() {
                    close_hunk(c, self.oi, self.ni)?;
                }
                self.oi = old_start;
                self.ni = new_start;
                if let Some(c) = self.cur.as_mut() {
                    let section = section_str.trim().to_string();
                    if self.opts.include_raw_hunks {
                        c.raw_hunks.push(Hunk {
                            old_start,
                            old_count,
                            new_start,
                            new_count,
                            section: section.clone(),
                            rows: Vec::new(),
                            above_ctx: 0,
                            below_ctx: 0,
                        });
                    }
                    c.hunks.push(Hunk {
                        old_start,
                        old_count,
                        new_start,
                        new_count,
                        section,
                        rows: Vec::new(),
                        above_ctx: 0,
                        below_ctx: 0,
                    });
                }
            }
        } else if !in_hunks {
            if let Some(mode) = line.strip_prefix("old mode ") {
                if let Some(c) = self.cur.as_mut() {
                    c.old_mode = Some(mode.trim().to_string());
                    if c.status == FileStatus::Modified {
                        c.status = FileStatus::ModeChanged;
                    }
                }
            } else if let Some(mode) = line.strip_prefix("new mode ") {
                if let Some(c) = self.cur.as_mut() {
                    c.new_mode = Some(mode.trim().to_string());
                    if c.status == FileStatus::Modified {
                        c.status = FileStatus::ModeChanged;
                    }
                }
            } else if let Some(rest) = line.strip_prefix("mode change ") {
                if let Some(c) = self.cur.as_mut() {
                    if let Some((old_m, new_m)) = rest.split_once("->") {
                        c.old_mode = Some(old_m.trim().to_string());
                        c.new_mode = Some(new_m.trim().to_string());
                    } else {
                        c.new_mode = Some(rest.trim().to_string());
                    }
                    if c.status == FileStatus::Modified {
                        c.status = FileStatus::ModeChanged;
                    }
                }
            } else if line.starts_with("new file mode ") {
                if let Some(c) = self.cur.as_mut() {
                    c.status = FileStatus::Added;
                }
            } else if line.starts_with("deleted file mode ") {
                if let Some(c) = self.cur.as_mut() {
                    c.status = FileStatus::Deleted;
                }
            } else if line.starts_with("untracked file mode") {
                if let Some(c) = self.cur.as_mut() {
                    c.status = FileStatus::Untracked;
                }
            } else if line.starts_with("unmodified file mode") || line == "unmodified file" {
                if let Some(c) = self.cur.as_mut() {
                    c.status = FileStatus::Unmodified;
                }
            } else if let Some(rest) = line.strip_prefix("rename from ") {
                if let Some(c) = self.cur.as_mut() {
                    c.old_path = Some(unquote_git_path(rest));
                    c.status = FileStatus::Renamed;
                }
            } else if let Some(rest) = line.strip_prefix("rename to ") {
                if let Some(c) = self.cur.as_mut() {
                    c.path = unquote_git_path(rest);
                    c.status = FileStatus::Renamed;
                }
            } else if line.starts_with("GIT binary patch")
                || line.starts_with("Binary files ")
                || line == "Binary files differ"
            {
                if let Some(c) = self.cur.as_mut() {
                    c.is_binary = true;
                    if line.contains(" /dev/null and ") {
                        c.status = FileStatus::Added;
                    } else if line.contains(" and /dev/null differ") {
                        c.status = FileStatus::Deleted;
                    }
                    c.hunks.clear(); // binary: nothing to review
                    c.raw_hunks.clear();
                }
            } else if line.starts_with("+++ ") || line.starts_with("--- ") {
                if let Some(c) = self.cur.as_mut() {
                    c.has_file_headers = true;
                }
                let is_new = line.starts_with("+++ ");
                let p = hunk_path(if is_new { "+++" } else { "---" }, line);
                if is_new {
                    if let (Some(c), Some(p)) = (self.cur.as_mut(), p) {
                        c.path = p;
                    }
                } else if let (Some(c), Some(p)) = (self.cur.as_mut(), p) {
                    // Deleted files have `+++ /dev/null` (no new path) — the old
                    // path is the only path; renames carry it via `rename to`.
                    if path_is_empty(&c.path) {
                        c.path = p;
                    }
                }
            }
        } else if let Some(c) = self.cur.as_mut() {
            let Some(hunk) = c.hunks.last_mut() else {
                return Ok(());
            };
            let raw_hunk = if self.opts.include_raw_hunks {
                c.raw_hunks.last_mut()
            } else {
                None
            };
            if let Some(rest) = line.strip_prefix('+') {
                let row = Row::add(AddLine::new(self.ni, rest));
                if let Some(rh) = raw_hunk {
                    rh.rows.push(row.clone());
                }
                hunk.rows.push(row);
                self.ni += 1;
            } else if let Some(rest) = line.strip_prefix('-') {
                let row = Row::del(DelLine::new(self.oi, rest));
                if let Some(rh) = raw_hunk {
                    rh.rows.push(row.clone());
                }
                hunk.rows.push(row);
                self.oi += 1;
            } else if let Some(rest) = line.strip_prefix(' ') {
                let row = Row::ctx(CtxLine::new(self.oi, self.ni, rest));
                if let Some(rh) = raw_hunk {
                    rh.rows.push(row.clone());
                }
                hunk.rows.push(row);
                self.oi += 1;
                self.ni += 1;
            } else if line.is_empty()
                && self.ni < hunk.new_start + hunk.new_count
                && self.oi < hunk.old_start + hunk.old_count
            {
                let old_num = self.oi.max(1);
                let new_num = self.ni.max(1);
                let row = Row::ctx(CtxLine::new(old_num, new_num, ""));
                if let Some(rh) = raw_hunk {
                    rh.rows.push(row.clone());
                }
                hunk.rows.push(row);
                self.oi += 1;
                self.ni += 1;
            }
        }
        Ok(())
    }

    fn finish(
        mut self,
        on_file: &mut impl FnMut(DiffFile, String),
    ) -> Result<(), HunkCountMismatch> {
        if let Some(c) = self.cur.take()
            && is_valid_diff_file(&c)
        {
            close_hunk(&c, self.oi, self.ni)?;
            on_file(c, self.cur_raw);
        }
        Ok(())
    }
}

/// Parse a sequence of diff lines progressively with configurable
/// materialization of `raw_hunks` and raw patch text.
pub fn parse_diff_lines_with_options<I, S>(
    lines: I,
    opts: ParseDiffOptions,
    mut on_file: impl FnMut(DiffFile, String),
) -> Result<(), HunkCountMismatch>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut parser = DiffLineParser::new(opts);
    for line_ref in lines {
        parser.feed_line(line_ref.as_ref(), &mut on_file)?;
    }
    parser.finish(&mut on_file)
}

/// Parse a sequence of diff lines progressively, yielding each `DiffFile`
/// and its raw unified diff text as soon as it has been completely parsed.
///
/// Every hunk is verified at close: a header claiming more or fewer lines
/// than its body carries is corrupt input, and parsing stops with
/// [`HunkCountMismatch`] instead of rendering silently wrong line numbers.
/// Only fully validated files reach `on_file`.
pub fn parse_diff_lines_with_raw<I, S>(
    lines: I,
    on_file: impl FnMut(DiffFile, String),
) -> Result<(), HunkCountMismatch>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    parse_diff_lines_with_options(lines, ParseDiffOptions::default(), on_file)
}

/// Parse a `git diff` progressively from any `io::BufRead` with configurable
/// options, reusing a single line buffer to avoid per-line heap allocations.
pub fn parse_diff_from_reader_with_options<R: std::io::BufRead>(
    mut reader: R,
    opts: ParseDiffOptions,
    mut on_file: impl FnMut(DiffFile, String),
) -> Result<(), HunkCountMismatch> {
    let mut parser = DiffLineParser::new(opts);
    let mut buf = String::with_capacity(256);
    loop {
        buf.clear();
        match reader.read_line(&mut buf) {
            Ok(0) => break,
            Ok(_) => {
                let line = buf
                    .strip_suffix('\n')
                    .map(|s| s.strip_suffix('\r').unwrap_or(s))
                    .unwrap_or(&buf);
                parser.feed_line(line, &mut on_file)?;
            }
            Err(_) => break,
        }
    }
    parser.finish(&mut on_file)
}

/// Parse a sequence of diff lines progressively, yielding each `DiffFile`
/// as soon as it has been completely parsed.
///
/// Refuses corrupt hunks with [`HunkCountMismatch`]; see
/// [`parse_diff_lines_with_raw`].
pub fn parse_diff_lines<I, S>(
    lines: I,
    mut on_file: impl FnMut(DiffFile),
) -> Result<(), HunkCountMismatch>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    parse_diff_lines_with_raw(lines, |f, _raw| on_file(f))
}

/// Parse a `git diff` progressively from any `io::BufRead` (such as `stdin`),
/// yielding each `DiffFile` and its raw unified diff text to a callback as soon
/// as it has been completely parsed.
///
/// Refuses corrupt hunks with [`HunkCountMismatch`]; see
/// [`parse_diff_lines_with_raw`].
pub fn parse_diff_with_raw_from_reader<R: std::io::BufRead>(
    reader: R,
    on_file: impl FnMut(DiffFile, String),
) -> Result<(), HunkCountMismatch> {
    parse_diff_lines_with_raw(reader.lines().map_while(Result::ok), on_file)
}

/// Parse a `git diff` progressively, yielding each `DiffFile` to a callback
/// as soon as it has been completely parsed.
///
/// Refuses corrupt hunks with [`HunkCountMismatch`]; see
/// [`parse_diff_lines_with_raw`].
pub fn parse_diff_for_each(
    raw: &str,
    on_file: impl FnMut(DiffFile),
) -> Result<(), HunkCountMismatch> {
    parse_diff_lines(raw.split('\n'), on_file)
}

/// Parse a `git diff` progressively from any `io::BufRead` (such as `stdin`),
/// yielding each `DiffFile` to a callback as soon as it has been completely
/// parsed.
///
/// Refuses corrupt hunks with [`HunkCountMismatch`]; see
/// [`parse_diff_lines_with_raw`].
pub fn parse_diff_from_reader<R: std::io::BufRead>(
    reader: R,
    on_file: impl FnMut(DiffFile),
) -> Result<(), HunkCountMismatch> {
    parse_diff_lines(reader.lines().map_while(Result::ok), on_file)
}

/// Parse a `git diff` into files, hunks, and rows.
///
/// Fails with [`HunkCountMismatch`] when any hunk header disagrees with its
/// rows; see [`parse_diff_lines_with_raw`].
pub fn parse_diff(raw: &str) -> Result<Vec<DiffFile>, HunkCountMismatch> {
    let mut files: Vec<DiffFile> = Vec::new();
    parse_diff_for_each(raw, |f| files.push(f))?;
    Ok(files)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::PathBuf;

    use super::*;

    pub(crate) const DIFF: &str = "diff --git a/src/a.rs b/src/a.rs
index 111..222 100644
--- a/src/a.rs
+++ b/src/a.rs
@@ -10,1 +10,2 @@ fn old() {
-old line one
+new line one
+new line two
diff --git a/README.md b/README.md
new file mode 100644
index 000..333
--- /dev/null
+++ b/README.md
@@ -0,0 +1,2 @@
+# Title
+Body
diff --git a/old.txt b/old.txt
deleted file mode 100644
index 444..000
--- a/old.txt
+++ /dev/null
@@ -1,2 +0,0 @@
-gone
-bye
diff --git a/old_renamed.rs b/new_renamed.rs
similarity index 90%
rename from old_renamed.rs
rename to new_renamed.rs
index 555..666 100644
--- a/old_renamed.rs
+++ b/new_renamed.rs
@@ -1,1 +1,1 @@
-same
+changed
";

    #[test]
    fn parse_diff_multi_file_new_deleted_rename() {
        let files = parse_diff(DIFF).unwrap();
        assert_eq!(files.len(), 4, "expected 4 files");
        let a = &files[0];
        assert_eq!(a.path, Path::new("src/a.rs"));
        assert_eq!(a.status, FileStatus::Modified, "file 0 modified");
        assert_eq!(a.hunks.len(), 1, "file 0 one hunk");
        assert_eq!(
            a.hunks[0]
                .rows
                .iter()
                .filter(|r| matches!(r, Row::Add { .. }))
                .count(),
            2,
            "2 adds"
        );
        assert_eq!(
            a.hunks[0]
                .rows
                .iter()
                .filter(|r| matches!(r, Row::Del { .. }))
                .count(),
            1,
            "1 del"
        );
        let add_row = a.hunks[0]
            .rows
            .iter()
            .find(
                |r| matches!(r, Row::Add { line: add_line, .. } if add_line.text == "new line one"),
            )
            .expect("add row");
        assert_eq!(add_row.new_line(), Some(10), "add row newLine 10");
        let del_row = a.hunks[0]
            .rows
            .iter()
            .find(|r| matches!(r, Row::Del { .. }))
            .expect("del row");
        assert_eq!(del_row.old_line(), Some(10), "del row oldLine 10");
        assert_eq!(files[1].status, FileStatus::Added, "README added");
        assert_eq!(files[2].status, FileStatus::Deleted, "old.txt deleted");
        assert_eq!(files[3].status, FileStatus::Renamed);
        assert_eq!(
            files[3].old_path.as_deref(),
            Some(Path::new("old_renamed.rs")),
            "rename from"
        );
        assert_eq!(files[3].path, Path::new("new_renamed.rs"), "rename to");
    }

    #[test]
    fn parse_diff_pure_rename_zero_hunks() {
        let diff = "diff --git a/src/old.rs b/src/new.rs
similarity index 100%
rename from src/old.rs
rename to src/new.rs
";
        let files = parse_diff(diff).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].status, FileStatus::Renamed);
        assert_eq!(files[0].old_path.as_deref(), Some(Path::new("src/old.rs")));
        assert_eq!(files[0].path, Path::new("src/new.rs"));
        assert!(files[0].hunks.is_empty());
    }

    #[test]
    fn parse_diff_zero_hunk_modified_section_is_kept() {
        // A whitespace-insensitive tape (`git diff -w`): a file whose only
        // changes are whitespace-suppressed carries a complete `---`/`+++`
        // content section and zero hunks. It must survive parsing — the
        // resurface pass synthesizes its changes from the content snapshots.
        let diff = "diff --git a/f.rs b/f.rs
index 1111111..2222222 100644
--- a/f.rs
+++ b/f.rs
";
        let files = parse_diff(diff).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, Path::new("f.rs"));
        assert!(files[0].hunks.is_empty());
    }

    #[test]
    fn parse_diff_bare_git_header_is_dropped() {
        // A `diff --git` line without a content section is not a file.
        let diff = "diff --git a/garbage b/garbage
";
        assert!(parse_diff(diff).unwrap().is_empty());
    }

    #[test]
    fn test_parse_diff_tab_terminated_paths() {
        let diff = "diff --git a/plan/Ratatui Migration.md b/plan/Ratatui Migration.md\t
--- a/plan/Ratatui Migration.md\t
+++ b/plan/Ratatui Migration.md\t
@@ -1,1 +1,2 @@
 # Heading
+New Line
";
        let files = parse_diff(diff).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, Path::new("plan/Ratatui Migration.md"));
        assert!(!files[0].path.to_string_lossy().ends_with('\t'));
    }

    #[test]
    fn test_parse_diff_quoted_paths_with_trailing_spaces_and_tabs() {
        let diff = "diff --git \"a/file with space \" \"b/file with space \"
--- \"a/file with space \"
+++ \"b/file with space \"
@@ -1,1 +1,1 @@
-old
+new
diff --git \"a/file\\twith\\ttab\" \"b/file\\twith\\ttab\"
--- \"a/file\\twith\\ttab\"
+++ \"b/file\\twith\\ttab\"
@@ -1,1 +1,1 @@
-old
+new
";
        let files = parse_diff(diff).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, Path::new("file with space "));
        assert_eq!(files[1].path, Path::new("file\twith\ttab"));
    }

    #[test]
    fn test_parse_diff_mode_change_only() {
        let diff = "diff --git a/script.sh b/script.sh
old mode 100644
new mode 100755
";
        let files = parse_diff(diff).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, Path::new("script.sh"));
        assert_eq!(files[0].old_mode.as_deref(), Some("100644"));
        assert_eq!(files[0].new_mode.as_deref(), Some("100755"));
        assert_eq!(files[0].status, FileStatus::ModeChanged);
        assert!(files[0].hunks.is_empty());
    }

    #[test]
    fn test_parse_diff_rename_and_mode_change() {
        let diff = "diff --git a/old.sh b/new.sh
old mode 100644
new mode 100755
similarity index 100%
rename from old.sh
rename to new.sh
";
        let files = parse_diff(diff).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, Path::new("new.sh"));
        assert_eq!(files[0].old_path.as_deref(), Some(Path::new("old.sh")));
        assert_eq!(files[0].old_mode.as_deref(), Some("100644"));
        assert_eq!(files[0].new_mode.as_deref(), Some("100755"));
        assert_eq!(files[0].status, FileStatus::Renamed);
        assert!(files[0].hunks.is_empty());
    }

    #[test]
    fn test_parse_diff_binary_files() {
        let diff = "diff --git a/logo.png b/logo.png
index 1234567..89abcdef 100644
Binary files a/logo.png and b/logo.png differ
diff --git a/old.bin b/new.bin
similarity index 80%
rename from old.bin
rename to new.bin
Binary files a/old.bin and b/new.bin differ
";
        let files = parse_diff(diff).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, Path::new("logo.png"));
        assert!(files[0].is_binary);
        assert_eq!(files[0].status, FileStatus::Modified);
        assert!(files[0].hunks.is_empty());

        assert_eq!(files[1].path, Path::new("new.bin"));
        assert_eq!(files[1].old_path.as_deref(), Some(Path::new("old.bin")));
        assert!(files[1].is_binary);
        assert_eq!(files[1].status, FileStatus::Renamed);
        assert!(files[1].hunks.is_empty());
    }

    #[test]
    fn test_parse_diff_unmodified_file() {
        let diff = "diff --git a/src/untouched.rs b/src/untouched.rs\nunmodified file mode 100644\n--- a/src/untouched.rs\n+++ b/src/untouched.rs\n";
        let files = parse_diff(diff).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, Path::new("src/untouched.rs"));
        assert_eq!(files[0].status, FileStatus::Unmodified);
        assert!(is_valid_diff_file(&files[0]));
        assert_eq!(files[0].status.reverse(), FileStatus::Unmodified);
    }

    /// An over-claimed header (6/6 for a 3-row body) must be refused, naming
    /// the file, the hunk position, and both extents — even though the trailing
    /// blank input line would otherwise materialize as an empty context row.
    #[test]
    fn test_over_claimed_hunk_header_is_refused() {
        let diff = "diff --git a/f.rs b/f.rs\nindex 111..222 100644\n--- a/f.rs\n+++ b/f.rs\n@@ -1,6 +1,6 @@ fn f()\n ctx\n-del\n+add\n";
        let err = parse_diff(diff).expect_err("over-claimed header must be refused");
        assert_eq!(err.path, Path::new("f.rs"));
        assert_eq!((err.old_start, err.new_start), (1, 1));
        assert_eq!((err.declared_old, err.declared_new), (6, 6));
        assert_eq!((err.actual_old, err.actual_new), (3, 3));
        let msg = err.to_string();
        assert!(
            msg.contains("claims 6 old / 6 new") && msg.contains("carries 3 old / 3 new"),
            "message must name both extents, got: {msg}"
        );
        assert!(
            msg.contains("'f.rs'"),
            "message must name the file, got: {msg}"
        );
    }

    /// An under-claimed header (1/1 for a body carrying 2/2) must be refused:
    /// the rows overflow the declared extent.
    #[test]
    fn test_under_claimed_hunk_header_is_refused() {
        let diff = "diff --git a/f.rs b/f.rs\nindex 111..222 100644\n--- a/f.rs\n+++ b/f.rs\n@@ -1,1 +1,1 @@ fn f()\n ctx\n-del\n+add\n";
        let err = parse_diff(diff).expect_err("under-claimed header must be refused");
        assert_eq!(err.path, Path::new("f.rs"));
        assert_eq!((err.declared_old, err.declared_new), (1, 1));
        assert_eq!((err.actual_old, err.actual_new), (2, 2));
    }

    /// A stripped-whitespace blank line inside an exactly-claimed hunk stays a
    /// tolerated empty context row consuming one line on each side.
    #[test]
    fn test_exact_hunk_with_blank_context_row_is_accepted() {
        let diff = "diff --git a/f.rs b/f.rs\nindex 111..222 100644\n--- a/f.rs\n+++ b/f.rs\n@@ -1,3 +1,3 @@ fn f()\n ctx\n-del\n+add\n\n";
        let files = parse_diff(diff).expect("exact counts must parse");
        assert_eq!(files.len(), 1);
        let rows = &files[0].hunks[0].rows;
        assert_eq!(
            rows.len(),
            4,
            "blank line must materialize as a context row"
        );
        match &rows[3] {
            Row::Ctx { line: c, .. } => {
                assert_eq!((c.old_pos, c.new_pos), (3, 3));
                assert!(c.text.is_empty(), "blank row carries no text");
            }
            other => panic!("blank line must parse as context, got: {other:?}"),
        }
    }

    /// Only the corrupt hunk's file is dropped: files parsed before the corrupt
    /// hunk are still yielded, then parsing stops with the mismatch.
    #[test]
    fn test_first_valid_file_survives_later_corrupt_hunk() {
        let diff = "diff --git a/good.rs b/good.rs\n--- a/good.rs\n+++ b/good.rs\n@@ -1,1 +1,1 @@\n-one\n+ONE\ndiff --git a/bad.rs b/bad.rs\n--- a/bad.rs\n+++ b/bad.rs\n@@ -1,9 +1,9 @@\n-x\n+y\n";
        let mut yielded = Vec::new();
        let err = parse_diff_for_each(diff, |f| yielded.push(f.path.clone()))
            .expect_err("corrupt second file must be refused");
        assert_eq!(
            yielded,
            vec![PathBuf::from("good.rs")],
            "valid prefix must yield"
        );
        assert_eq!(err.path, Path::new("bad.rs"));
        assert_eq!((err.declared_old, err.actual_old), (9, 2));
    }

    /// A hunk whose header follows another hunk validates the closed hunk
    /// against its own declaration, not the running counters alone.
    #[test]
    fn test_second_hunk_corruption_is_refused() {
        let diff = "diff --git a/f.rs b/f.rs\n--- a/f.rs\n+++ b/f.rs\n@@ -1,1 +1,1 @@\n-one\n+ONE\n@@ -2,7 +2,7 @@\n-two\n+TWO\n";
        let err = parse_diff(diff).expect_err("corrupt second hunk must be refused");
        assert_eq!((err.old_start, err.new_start), (2, 2));
        assert_eq!((err.declared_old, err.actual_old), (7, 2));
    }

    #[cfg(unix)]
    #[test]
    fn test_unquote_git_path_octal_non_utf8_and_serde() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

        let diff = "diff --git \"a/dir/bad\\377file.rs\" \"b/dir/bad\\377file.rs\"\n\
--- \"a/dir/bad\\377file.rs\"\n\
+++ \"b/dir/bad\\377file.rs\"\n\
@@ -1,1 +1,1 @@\n\
-old\n\
+new\n";
        let files = parse_diff(diff).unwrap();
        assert_eq!(files.len(), 1);
        let expected = Path::new(OsStr::from_bytes(b"dir/bad\xfffile.rs"));
        assert_eq!(files[0].path, expected);

        // JSON serialization must succeed with U+FFFD fallback rather than
        // erroring.
        let json = serde_json::to_string(&files[0]).unwrap();
        assert!(json.contains("\"path\":\"dir/bad\u{FFFD}file.rs\""));
    }

    #[test]
    fn test_macos_nfd_unicode_and_quoted_paths_parse_and_display() {
        let diff = "diff --git \"a/my dir/caf\\303\\251_nfd_e\\314\\201.rs\" \"b/my dir/caf\\303\\251_nfd_e\\314\\201.rs\"\n\
--- \"a/my dir/caf\\303\\251_nfd_e\\314\\201.rs\"\n\
+++ \"b/my dir/caf\\303\\251_nfd_e\\314\\201.rs\"\n\
@@ -1,1 +1,1 @@\n\
-old\n\
+new\n";
        let files = parse_diff(diff).unwrap();
        assert_eq!(files.len(), 1);
        let expected = Path::new("my dir/caf\u{00e9}_nfd_e\u{0301}.rs");
        assert_eq!(files[0].path, expected);
        assert_eq!(
            path_display(&files[0].path).as_ref(),
            "my dir/caf\u{00e9}_nfd_e\u{0301}.rs"
        );

        // Git escaped tabs, quotes, and backslashes unquote losslessly.
        let unquoted = unquote_git_path(r#""dir/a\\b\t\"c\".rs""#);
        assert_eq!(unquoted, PathBuf::from("dir/a\\b\t\"c\".rs"));
    }

    #[test]
    fn test_hunk_body_lines_starting_with_triple_dash_or_plus() {
        let diff = "diff --git a/queries.sql b/queries.sql\n\
index 111..222 100644\n\
--- a/queries.sql\n\
+++ b/queries.sql\n\
@@ -1,1 +1,1 @@\n\
--- old comment\n\
+++ new counter\n";
        let files = parse_diff(diff).expect("triple-dash/plus hunk lines must parse as rows");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, Path::new("queries.sql"));
        assert_eq!(files[0].hunks.len(), 1);
        let rows = &files[0].hunks[0].rows;
        assert_eq!(rows.len(), 2);
        match &rows[0] {
            Row::Del { line, .. } => {
                assert_eq!(line.num, 1);
                assert_eq!(line.text, "-- old comment");
            }
            other => panic!("expected Row::Del, got: {other:?}"),
        }
        match &rows[1] {
            Row::Add { line, .. } => {
                assert_eq!(line.num, 1);
                assert_eq!(line.text, "++ new counter");
            }
            other => panic!("expected Row::Add, got: {other:?}"),
        }
    }
}
