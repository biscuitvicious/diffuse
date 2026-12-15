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
        } else if self.cur.is_none() {
            return Ok(());
        } else if self.opts.include_raw_text {
            self.cur_raw.push_str(line);
            self.cur_raw.push('\n');
        }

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
        } else if line.starts_with("@@ ") {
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
