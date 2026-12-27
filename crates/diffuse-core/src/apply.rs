//! Apply a unified diff to a file's old contents → the new contents.
//!
//! The Phase 6 foundation (PLAN.md §4): the **apply-oracle** — proving a
//! diff is a semantic program, not just a render. `apply_diff` is the
//! mechanical primitive: feed it the per-file diff slice + the OLD file's
//! lines, get the NEW file's lines. The oracle asserts
//! `apply(file_diff, old) == new` for every fixture that carries the old
//! side — validating the fixture is a real, applicable diff and locking
//! the engine's notion of a diff's semantics.
//!
//! The algorithm is the standard unified-diff apply: parse the hunks
//! (`@@ -oldStart,oldCount +newStart,newCount @@`), then for each hunk
//! delete `oldCount` lines at `oldStart-1` and insert the hunk's new block
//! (the context lines + the `+` lines, in order; the `-` lines dropped).
//! Hunks apply in **reverse old-start order** so an earlier hunk's offset
//! is unaffected by a later hunk's net line change.

use std::cmp::Reverse;

use crate::parse::{Hunk, Row};

/// Apply a single file's unified-diff slice to its old contents.
///
/// `file_diff` is the slice of the full diff for ONE path — from the
/// `diff --git a/<p> b/<p>` header through the next `diff --git` or the
/// end. (The full diff is multi-file; apply is per-path.) `old` is the
/// old file's lines (no trailing line-count adjustment — `split('\n')`
/// semantics, as the engine uses elsewhere).
pub fn apply_file_diff(file_diff: &str, old: &[String]) -> Vec<String> {
    let mut out: Vec<String> = old.to_vec();
    let lines: Vec<&str> = file_diff.split('\n').collect();
    let n = lines.len();
    let mut i = 0;
    while i < n && !lines[i].starts_with("@@") {
        i += 1;
    }
    // Collect the hunks (old_start, old_count, body lines).
    let mut hunks: Vec<(usize, usize, Vec<&str>)> = Vec::new();
    while i < n {
        let m = match parse_hunk_header(lines[i]) {
            Some(m) => m,
            None => {
                i += 1;
                continue;
            }
        };
        let (old_start, old_count) = (m.0, m.1);
        i += 1;
        let mut body: Vec<&str> = Vec::new();
        // A hunk body line ALWAYS starts with ' ', '+', '-', or '\'.
        while i < n && !lines[i].is_empty() && is_body_line(lines[i]) {
            body.push(lines[i]);
            i += 1;
        }
        hunks.push((old_start, old_count, body));
    }
    // Apply in reverse old-start order so earlier offsets are unaffected by
    // later hunks' net line changes.
    hunks.sort_by_key(|h| Reverse(h.0));
    for (old_start, old_count, body) in hunks {
        let mut new_lines = Vec::new();
        let mut cursor = if old_start == 0 { 0 } else { old_start - 1 };
        for line in &body {
            if let Some(ctx) = line.strip_prefix(' ') {
                if cursor < out.len() {
                    assert_eq!(
                        &out[cursor],
                        ctx,
                        "apply_file_diff: context mismatch at line {}",
                        cursor + 1
                    );
                }
                new_lines.push(ctx.to_string());
                cursor += 1;
            } else if let Some(add) = line.strip_prefix('+') {
                new_lines.push(add.to_string());
            } else if let Some(del) = line.strip_prefix('-') {
                if cursor < out.len() {
                    assert_eq!(
                        &out[cursor],
                        del,
                        "apply_file_diff: deletion mismatch at line {}",
                        cursor + 1
                    );
                }
                cursor += 1;
            }
        }
        if old_start == 0 {
            assert_eq!(
                cursor, 0,
                "apply_file_diff: old_start is 0 but consumed {cursor} lines"
            );
            out.splice(0..0, new_lines);
        } else {
            let lo = old_start - 1;
            let consumed = cursor - lo;
            assert_eq!(
                consumed, old_count,
                "apply_file_diff: hunk old_count ({old_count}) != consumed lines ({consumed}) at old_start {old_start}"
            );
            let hi = (lo + old_count).min(out.len());
            out.splice(lo..hi, new_lines);
        }
    }
    out
}

/// Apply a parsed file's hunks and rows (at any stage of transformation in
/// Phase 6) to its old contents → producing the new contents.
pub fn apply_hunk_rows(hunks: &[Hunk], old: &[String]) -> Vec<String> {
    let mut out: Vec<String> = old.to_vec();
    let mut sorted_hunks: Vec<&Hunk> = hunks.iter().collect();
    sorted_hunks.sort_by_key(|h| Reverse(h.old_start as usize));
    for h in sorted_hunks {
        let old_start = h.old_start as usize;
        let old_count = h.old_count as usize;
        let mut new_lines = Vec::new();
        let mut cursor = if old_start == 0 { 0 } else { old_start - 1 };
        for r in &h.rows {
            match r {
                Row::Ctx { line: ctx_line, .. } => {
                    if cursor < out.len() {
                        assert_eq!(
                            &out[cursor],
                            &ctx_line.text,
                            "Ctx line mismatch at line {}: expected {:?}, got {:?}",
                            cursor + 1,
                            ctx_line.text,
                            out[cursor]
                        );
                    }
                    new_lines.push(ctx_line.text.clone());
                    cursor += 1;
                }
                Row::Add { line: add_line, .. } | Row::MovTgt { line: add_line, .. } => {
                    new_lines.push(add_line.text.clone());
                }
                Row::Del { line: del_line, .. } | Row::MovSrc { line: del_line, .. } => {
                    if cursor < out.len() {
                        assert_eq!(
                            &out[cursor],
                            &del_line.text,
                            "Del line mismatch at line {}: expected {:?}, got {:?}",
                            cursor + 1,
                            del_line.text,
                            out[cursor]
                        );
                    }
                    cursor += 1;
                }
                Row::Mod {
                    old_line, new_line, ..
                } => {
                    if cursor < out.len() {
                        assert_eq!(
                            &out[cursor],
                            &old_line.text,
                            "Mod del line mismatch at line {}: expected {:?}, got {:?}",
                            cursor + 1,
                            old_line.text,
                            out[cursor]
                        );
                    }
                    cursor += 1;
                    new_lines.push(new_line.text.clone());
                }
                Row::Sep(_) => {}
            }
        }
        if old_start == 0 {
            assert_eq!(cursor, 0, "old_start is 0 but consumed {cursor} lines");
            out.splice(0..0, new_lines);
        } else {
            let lo = old_start - 1;
            let consumed = cursor - lo;
            assert_eq!(
                consumed, old_count,
                "hunk old_count ({old_count}) != consumed lines ({consumed}) at old_start {old_start}"
            );
            let hi = (lo + old_count).min(out.len());
            out.splice(lo..hi, new_lines);
        }
    }
    out
}

/// Single-stream mapping: transforms `old` lines via a sequence of rows into
/// `new` lines. `read(old_file).map(diff).collect() === new_file`
pub fn apply_stream(rows: &[Row], old: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut cursor = 0;
    for r in rows {
        match r {
            Row::Ctx { line: ctx_line, .. } => {
                if cursor < old.len() {
                    assert_eq!(
                        &old[cursor],
                        &ctx_line.text,
                        "apply_stream: context mismatch at line {}",
                        cursor + 1
                    );
                }
                out.push(ctx_line.text.clone());
                cursor += 1;
            }
            Row::Add { line: add_line, .. } | Row::MovTgt { line: add_line, .. } => {
                out.push(add_line.text.clone());
            }
            Row::Del { line: del_line, .. } | Row::MovSrc { line: del_line, .. } => {
                if cursor < old.len() {
                    assert_eq!(
                        &old[cursor],
                        &del_line.text,
                        "apply_stream: deletion mismatch at line {}",
                        cursor + 1
                    );
                }
                cursor += 1;
            }
            Row::Mod {
                old_line, new_line, ..
            } => {
                if cursor < old.len() {
                    assert_eq!(
                        &old[cursor],
                        &old_line.text,
                        "apply_stream: mod del mismatch at line {}",
                        cursor + 1
                    );
                }
                cursor += 1;
                out.push(new_line.text.clone());
            }
            Row::Sep(_) => {}
        }
    }
    out
}

/// Parse `@@ -oldStart,oldCount +newStart,newCount @@` → (oldStart, oldCount).
/// `oldCount` defaults to 1 when the `,N` is omitted (git's convention).
fn parse_hunk_header(line: &str) -> Option<(usize, usize)> {
    let rest = line.strip_prefix("@@ ")?;
    let seg = rest.split(' ').next()?;
    let seg = seg.strip_prefix('-')?;
    let mut parts = seg.split(',');
    let start: usize = parts.next()?.parse().ok()?;
    let count: usize = parts.next().map(|s| s.parse().unwrap_or(1)).unwrap_or(1);
    Some((start, count))
}

/// A hunk body line: starts with ' ', '+', '-', or '\' (the no-newline marker).
fn is_body_line(s: &str) -> bool {
    matches!(
        s.as_bytes().first(),
        Some(b' ') | Some(b'+') | Some(b'-') | Some(b'\\')
    )
}

#[cfg(test)]
mod tests {
    use std::string::ToString;

    use super::{apply_file_diff, apply_hunk_rows, apply_stream};
    use crate::parse::{AddLine, DelLine, Hunk, Row};

    fn s(lines: &[&str]) -> Vec<String> {
        lines.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn apply_a_simple_hunk() {
        let old = s(&["a", "b", "c", "d", "e"]);
        let diff = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -2,2 +2,1 @@\n-b\n c\n";
        assert_eq!(apply_file_diff(diff, &old), s(&["a", "c", "d", "e"]));
    }

    #[test]
    fn apply_insert_and_delete() {
        let old = s(&["a", "b", "c"]);
        let diff = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,1 +1,2 @@\n a\n+B\n";
        assert_eq!(apply_file_diff(diff, &old), s(&["a", "B", "b", "c"]));
    }

    #[test]
    fn apply_two_hunks_reverse_order() {
        // Two non-overlapping hunks; the second's net change must not shift
        // the first's offset (applied reverse old-start order).
        let old = s(&["a", "b", "c", "d", "e"]);
        let diff = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,1 +1,2 @@\n a\n+A\n@@ -4,1 +5,2 @@\n d\n+D\n";
        assert_eq!(
            apply_file_diff(diff, &old),
            s(&["a", "A", "b", "c", "d", "D", "e"])
        );
    }

    #[test]
    fn apply_new_file_hunk_old_start_zero() {
        let diff = "diff --git a/x b/x\nnew file mode 100644\n--- /dev/null\n+++ b/x\n@@ -0,0 +1,2 @@\n+one\n+two\n";
        assert_eq!(apply_file_diff(diff, &[]), s(&["one", "two"]));
    }

    #[test]
    fn apply_drops_no_newline_marker() {
        let old = s(&["a", "b"]);
        let diff = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -2,1 +2,1 @@\n-b\n+bee\n\\ No newline at end of file\n";
        assert_eq!(apply_file_diff(diff, &old), s(&["a", "bee"]));
    }

    #[test]
    fn apply_hunk_rows_with_mod() {
        let old = s(&["foo", "bar", "baz"]);
        let hunk = Hunk {
            old_start: 2,
            old_count: 1,
            new_start: 2,
            new_count: 1,
            section: String::new(),
            above_ctx: 0,
            below_ctx: 0,
            rows: vec![Row::mod_row(
                DelLine::new(2, "bar"),
                AddLine::new(2, "bar_modified"),
            )],
        };
        assert_eq!(
            apply_hunk_rows(&[hunk], &old),
            s(&["foo", "bar_modified", "baz"])
        );
    }

    #[test]
    fn apply_stream_with_mod() {
        let old = s(&["hello", "world"]);
        let rows = vec![
            Row::mod_row(DelLine::new(1, "hello"), AddLine::new(1, "hello,")),
            Row::mod_row(DelLine::new(2, "world"), AddLine::new(2, "world!")),
        ];
        assert_eq!(apply_stream(&rows, &old), s(&["hello,", "world!"]));
    }
}
