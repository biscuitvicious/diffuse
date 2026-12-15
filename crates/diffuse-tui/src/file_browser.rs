//! File browser tree model, single-child directory flattening, and pane layout.

use std::{
    cmp::Ordering,
    collections::BTreeMap,
    ffi::OsString,
    path::{Component, Path},
};

use crate::{
    core::{parse::FileStatus, wire::OutputFile},
    render::width::display_width,
};

/// Minimum content width of the file browser pane (excluding scrollbar and
/// vertical divider).
pub const FILE_BROWSER_MIN_WIDTH: usize = 20;

/// Maximum content width of the file browser pane (excluding scrollbar and
/// vertical divider).
pub const FILE_BROWSER_MAX_WIDTH: usize = 72;

/// Minimum remaining diff grid width (in columns) required to auto-show the
/// file browser pane in unified mode.
pub const FILE_BROWSER_UNIFIED_MIN_DIFF_COLS: usize = 80;

/// Minimum remaining width per individual split pane (in columns) required to
/// auto-show the file browser pane in side-by-side mode.
pub const FILE_BROWSER_SPLIT_MIN_PANE_COLS: usize = 80;

/// Width of the vertical divider column (`│`) separating the file browser from
/// the diff viewport.
pub const FILE_BROWSER_DIVIDER_WIDTH: usize = 1;

/// Minimum full terminal width (in columns) required to auto-enable
/// side-by-side split mode alongside the left-hand file browser pane:
/// `1` (right-edge diff scrollbar) + [`FILE_BROWSER_MIN_WIDTH`] + `1`
/// (file-browser scrollbar) + [`FILE_BROWSER_DIVIDER_WIDTH`] +
/// `2 *` [`FILE_BROWSER_SPLIT_MIN_PANE_COLS`] + `1` (split center divider)
/// = `184` columns.
pub const AUTO_SPLIT_MIN_TERM_COLS: usize = 1
    + FILE_BROWSER_MIN_WIDTH
    + 1
    + FILE_BROWSER_DIVIDER_WIDTH
    + FILE_BROWSER_SPLIT_MIN_PANE_COLS * 2
    + 1;

/// One flattened visual row in the file browser tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileTreeRow {
    /// Nesting depth in the flattened tree (`0` for top-level entries).
    pub depth: usize,
    /// Directory or file payload.
    pub kind: FileTreeRowKind,
}

/// Kind of entry represented by a [`FileTreeRow`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileTreeRowKind {
    /// Directory row (possibly compacted across single-subdirectory chains,
    /// e.g. `"crates/diffuse-tui/src"`).
    Dir { name: String },
    /// Leaf file row referencing `output.files[file_idx]`.
    File { file_idx: usize, name: String },
}

/// Resolved column geometry for the left-hand file browser pane on a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FileBrowserLayout {
    /// Whether the pane is rendered on this frame.
    pub visible: bool,
    /// Content width of the tree area (excluding scrollbar and divider).
    pub content_w: usize,
    /// Whether the tree overflows vertically and needs its own 1-col scrollbar.
    pub has_scrollbar: bool,
    /// Total columns consumed from the left of the diff area
    /// (`content_w + has_scrollbar + 1` when visible, `0` when hidden).
    pub total_w: usize,
}

#[derive(Default)]
struct DirNode {
    dirs: BTreeMap<OsString, DirNode>,
    files: Vec<(OsString, usize)>,
}

fn path_tree_components(path: &Path) -> impl Iterator<Item = &std::ffi::OsStr> {
    path.components().filter_map(|c| match c {
        Component::RootDir | Component::CurDir => None,
        other => Some(other.as_os_str()),
    })
}

/// Compare two file paths in files-first tree order so that sorting files by
/// this comparator matches the exact top-to-bottom DFS order of
/// [`build_file_tree`]: at each directory level, direct leaf files sort
/// alphabetically before subdirectories, and subdirectories sort alphabetically
/// by component name.
#[must_use]
pub fn cmp_tree_path(a: &Path, b: &Path) -> Ordering {
    let mut a_it = path_tree_components(a).peekable();
    let mut b_it = path_tree_components(b).peekable();

    loop {
        match (a_it.next(), b_it.next()) {
            (Some(ac), Some(bc)) => {
                let a_is_dir = a_it.peek().is_some();
                let b_is_dir = b_it.peek().is_some();
                match (a_is_dir, b_is_dir) {
                    (false, true) => return Ordering::Less,
                    (true, false) => return Ordering::Greater,
                    _ => match ac.cmp(bc) {
                        Ordering::Equal => continue,
                        ord => return ord,
                    },
                }
            }
            (None, None) => return a.as_os_str().cmp(b.as_os_str()),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
        }
    }
}

/// Build the display-ordered file tree from `files`, emitting direct leaf
/// filenames before subdirectories at each directory level and flattening any
/// directory chain whose intermediate directories contain only one subdirectory
/// and no direct files.
#[must_use]
pub fn build_file_tree(files: &[OutputFile]) -> Vec<FileTreeRow> {
    let mut root = DirNode::default();
    for (file_idx, file) in files.iter().enumerate() {
        let mut parts: Vec<OsString> = path_tree_components(&file.path)
            .map(OsString::from)
            .collect();
        let filename = match parts.pop() {
            Some(name) => name,
            None => file.path.as_os_str().to_os_string(),
        };
        let mut node = &mut root;
        for dir in parts {
            node = node.dirs.entry(dir).or_default();
        }
        node.files.push((filename, file_idx));
    }

    let mut rows = Vec::with_capacity(files.len() * 2);
    emit_node(&mut root, 0, &mut rows);
    rows
}

fn emit_node(node: &mut DirNode, depth: usize, out: &mut Vec<FileTreeRow>) {
    node.files
        .sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    for (name, file_idx) in std::mem::take(&mut node.files) {
        out.push(FileTreeRow {
            depth,
            kind: FileTreeRowKind::File {
                file_idx,
                name: name.to_string_lossy().into_owned(),
            },
        });
    }

    let dirs = std::mem::take(&mut node.dirs);
    for (dir_name, mut child) in dirs {
        let mut label = dir_name.to_string_lossy().into_owned();
        while child.files.is_empty() && child.dirs.len() == 1 {
            let (next_name, next_node) = child.dirs.pop_first().expect("checked len == 1");
            label.push('/');
            label.push_str(&next_name.to_string_lossy());
            child = next_node;
        }
        out.push(FileTreeRow {
            depth,
            kind: FileTreeRowKind::Dir { name: label },
        });
        emit_node(&mut child, depth + 1, out);
    }
}

/// Resolve a tree row index (hovered or clicked) to the target `File` row
/// index:
/// - For a `File` row, returns `Some(tree_idx)`.
/// - For a `Dir` row, returns the index of the first (topmost) descendant
///   `File` row below it in depth-first order.
/// - Returns `None` if `tree_idx` is out of bounds or has no descendant file.
#[must_use]
pub fn resolve_tree_file_row(rows: &[FileTreeRow], tree_idx: usize) -> Option<usize> {
    let row = rows.get(tree_idx)?;
    match row.kind {
        FileTreeRowKind::File { .. } => Some(tree_idx),
        FileTreeRowKind::Dir { .. } => {
            let dir_depth = row.depth;
            for (idx, candidate) in rows.iter().enumerate().skip(tree_idx + 1) {
                if candidate.depth <= dir_depth {
                    break;
                }
                if matches!(candidate.kind, FileTreeRowKind::File { .. }) {
                    return Some(idx);
                }
            }
            None
        }
    }
}

/// Single-character status indicator for a file row in the tree.
#[must_use]
pub const fn file_status_marker(status: FileStatus) -> &'static str {
    match status {
        FileStatus::Added => "A",
        FileStatus::Deleted => "D",
        FileStatus::Modified => "M",
        FileStatus::Renamed => "R",
        FileStatus::Untracked => "?",
        FileStatus::ModeChanged => "m",
        FileStatus::Unmodified => " ",
    }
}

/// Compact plain-text change counts (`−dels +adds ~mods`) for sizing and
/// right-aligned display on file rows.
#[must_use]
pub fn compact_change_counts_plain(file: &OutputFile) -> String {
    let mut parts = Vec::with_capacity(3);
    if file.counts.dels > 0 {
        parts.push(format!("−{}", file.counts.dels));
    }
    if file.counts.adds > 0 {
        parts.push(format!("+{}", file.counts.adds));
    }
    if file.counts.mods > 0 {
        parts.push(format!("~{}", file.counts.mods));
    }
    parts.join(" ")
}

/// Note indicator suffix (`💬` or `💬N`) when a file carries open notes.
#[must_use]
pub fn file_note_badge(file: &OutputFile) -> Option<String> {
    match file.counts.notes {
        0 => None,
        1 => Some("💬".to_string()),
        n => Some(format!("💬{n}")),
    }
}

/// Ideal content width needed to fit the longest visible entry in `rows`,
/// clamped to [`FILE_BROWSER_MIN_WIDTH`]..=[`FILE_BROWSER_MAX_WIDTH`] and
/// capped at `term_width * 2 / 5` (40%).
#[must_use]
pub fn ideal_content_width(rows: &[FileTreeRow], files: &[OutputFile], term_width: usize) -> usize {
    let mut max_w = 0usize;
    for row in rows {
        let indent = 1 + row.depth * 2;
        let row_w = match &row.kind {
            FileTreeRowKind::Dir { name } => indent + display_width(name) + 1 + 1,
            FileTreeRowKind::File { file_idx, name } => {
                let mut w = indent + 2 + display_width(name);
                if let Some(file) = files.get(*file_idx) {
                    if let Some(badge) = file_note_badge(file) {
                        w += 1 + display_width(&badge);
                    }
                    let counts = compact_change_counts_plain(file);
                    if !counts.is_empty() {
                        w += 1 + display_width(&counts);
                    }
                }
                w + 1
            }
        };
        max_w = max_w.max(row_w);
    }
    let cap = (term_width * 2 / 5).max(1);
    let max_allowed = FILE_BROWSER_MAX_WIDTH.min(cap);
    let min_allowed = FILE_BROWSER_MIN_WIDTH.min(max_allowed);
    max_w.clamp(min_allowed, max_allowed)
}

/// Resolve file browser visibility and column geometry for the current frame.
///
/// - `explicit = Some(false)` always hides the pane.
/// - `explicit = Some(true)` shows the pane whenever `avail_width` can still
///   accommodate `min_diff_width` columns for the diff grid.
/// - `explicit = None` (auto):
///   - Hidden only when the diff has zero files.
///   - In unified mode, shown iff remaining diff width `>= 80`.
///   - In split mode, shown iff each split pane individually receives `>= 80`
///     columns from the remaining diff width.
///   - When long filenames exceed the spare width above the auto threshold, the
///     pane shrinks down to the available budget (at least
///     [`FILE_BROWSER_MIN_WIDTH`]) rather than auto-hiding.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn compute_file_browser_layout(
    rows: &[FileTreeRow],
    files: &[OutputFile],
    explicit: Option<bool>,
    side_by_side: bool,
    avail_width: usize,
    term_width: usize,
    viewport_height: usize,
    min_diff_width: usize,
) -> FileBrowserLayout {
    if explicit == Some(false) || files.is_empty() {
        return FileBrowserLayout::default();
    }

    let has_scrollbar = rows.len() > viewport_height && viewport_height > 2;
    let chrome_w = usize::from(has_scrollbar) + FILE_BROWSER_DIVIDER_WIDTH;
    let max_total_allowed = avail_width.saturating_sub(min_diff_width);
    if max_total_allowed <= chrome_w {
        return FileBrowserLayout::default();
    }

    let ideal_w = ideal_content_width(rows, files, term_width);
    let mut content_w = ideal_w.min(max_total_allowed - chrome_w);

    if explicit.is_none() {
        let auto_min_diff = if side_by_side {
            FILE_BROWSER_SPLIT_MIN_PANE_COLS * 2 + 1
        } else {
            FILE_BROWSER_UNIFIED_MIN_DIFF_COLS
        };
        let auto_max_total = avail_width.saturating_sub(auto_min_diff);
        let min_content = FILE_BROWSER_MIN_WIDTH.min((term_width * 2 / 5).max(1));
        if auto_max_total < min_content + chrome_w {
            return FileBrowserLayout::default();
        }
        content_w = content_w.min(auto_max_total - chrome_w);
    }

    let total_w = content_w + chrome_w;
    FileBrowserLayout {
        visible: true,
        content_w,
        has_scrollbar,
        total_w,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::counts::FileCounts;

    fn dummy_file(path: &str) -> OutputFile {
        OutputFile {
            path: std::path::PathBuf::from(path),
            status: FileStatus::Modified,
            ..OutputFile::default()
        }
    }

    #[test]
    fn test_build_file_tree_flattens_single_child_dirs_and_separates_files() {
        let files = vec![
            dummy_file("crates/diffuse-tui/src/app/render.rs"),
            dummy_file("crates/diffuse-tui/src/app/mod.rs"),
            dummy_file("crates/diffuse-tui/src/lib.rs"),
            dummy_file("README.md"),
        ];
        let tree = build_file_tree(&files);
        assert_eq!(
            tree,
            vec![
                // Files-first at every directory level: README.md precedes
                // crates/diffuse-tui/src/, and lib.rs precedes app/.
                // crates -> diffuse-tui -> src flattens because crates and
                // diffuse-tui each have only one subdir and zero direct files;
                // src stops flattening because it holds both `lib.rs` and
                // `app/`.
                FileTreeRow {
                    depth: 0,
                    kind: FileTreeRowKind::File {
                        file_idx: 3,
                        name: "README.md".to_string(),
                    },
                },
                FileTreeRow {
                    depth: 0,
                    kind: FileTreeRowKind::Dir {
                        name: "crates/diffuse-tui/src".to_string(),
                    },
                },
                FileTreeRow {
                    depth: 1,
                    kind: FileTreeRowKind::File {
                        file_idx: 2,
                        name: "lib.rs".to_string(),
                    },
                },
                FileTreeRow {
                    depth: 1,
                    kind: FileTreeRowKind::Dir {
                        name: "app".to_string(),
                    },
                },
                FileTreeRow {
                    depth: 2,
                    kind: FileTreeRowKind::File {
                        file_idx: 1,
                        name: "mod.rs".to_string(),
                    },
                },
                FileTreeRow {
                    depth: 2,
                    kind: FileTreeRowKind::File {
                        file_idx: 0,
                        name: "render.rs".to_string(),
                    },
                },
            ]
        );
    }

    #[test]
    fn test_build_file_tree_flattens_nested_chain_inside_branch() {
        let files = vec![dummy_file("a/b/c/d.rs"), dummy_file("a/e/f/g/h.rs")];
        let tree = build_file_tree(&files);
        assert_eq!(
            tree,
            vec![
                FileTreeRow {
                    depth: 0,
                    kind: FileTreeRowKind::Dir {
                        name: "a".to_string(),
                    },
                },
                FileTreeRow {
                    depth: 1,
                    kind: FileTreeRowKind::Dir {
                        name: "b/c".to_string(),
                    },
                },
                FileTreeRow {
                    depth: 2,
                    kind: FileTreeRowKind::File {
                        file_idx: 0,
                        name: "d.rs".to_string(),
                    },
                },
                FileTreeRow {
                    depth: 1,
                    kind: FileTreeRowKind::Dir {
                        name: "e/f/g".to_string(),
                    },
                },
                FileTreeRow {
                    depth: 2,
                    kind: FileTreeRowKind::File {
                        file_idx: 1,
                        name: "h.rs".to_string(),
                    },
                },
            ]
        );
    }

    #[test]
    fn test_compute_file_browser_layout_thresholds_and_overrides() {
        let mut f0 = dummy_file("a.rs");
        f0.counts = FileCounts {
            adds: 3,
            dels: 1,
            ..FileCounts::default()
        };
        let mut f1 = dummy_file("b.rs");
        f1.counts = FileCounts {
            notes: 2,
            ..FileCounts::default()
        };
        let files = vec![f0, f1];
        let tree = build_file_tree(&files);

        // Single-file diff auto-shows whenever width fits (giving visual
        // confirmation that there is only 1 file); empty diffs stay hidden.
        assert_eq!(AUTO_SPLIT_MIN_TERM_COLS, 184);
        assert!(!compute_file_browser_layout(&[], &[], None, false, 200, 200, 40, 10).visible);
        let single_files = vec![dummy_file("only.rs")];
        let single_tree = build_file_tree(&single_files);
        assert!(
            compute_file_browser_layout(&single_tree, &single_files, None, false, 200, 200, 40, 10)
                .visible
        );
        assert!(
            !compute_file_browser_layout(
                &single_tree,
                &single_files,
                None,
                false,
                100,
                100,
                40,
                10
            )
            .visible
        );
        assert!(
            compute_file_browser_layout(
                &single_tree,
                &single_files,
                Some(true),
                false,
                100,
                100,
                40,
                10
            )
            .visible
        );

        // Short entries clamp to min width 20 (+1 divider = 21 total).
        // Unified mode auto-shows iff remaining_diff_w >= 80 -> avail_width >=
        // 101.
        let l100 = compute_file_browser_layout(&tree, &files, None, false, 100, 101, 40, 10);
        assert!(!l100.visible);
        let l101 = compute_file_browser_layout(&tree, &files, None, false, 101, 102, 40, 10);
        assert!(l101.visible);
        assert_eq!(l101.content_w, 20);
        assert_eq!(l101.total_w, 21);

        // Split mode auto-shows iff each pane >= 80 -> remaining_diff_w >= 161
        // -> avail_width >= 182.
        let s181 = compute_file_browser_layout(&tree, &files, None, true, 181, 182, 40, 10);
        assert!(!s181.visible);
        let s182 = compute_file_browser_layout(&tree, &files, None, true, 182, 183, 40, 10);
        assert!(s182.visible);
        assert_eq!(s182.total_w, 21);

        // Forced off overrides wide auto; forced on overrides narrow auto.
        assert!(
            !compute_file_browser_layout(&tree, &files, Some(false), false, 200, 200, 40, 10)
                .visible
        );
        let forced_narrow =
            compute_file_browser_layout(&tree, &files, Some(true), false, 60, 60, 40, 10);
        assert!(forced_narrow.visible);
        assert_eq!(forced_narrow.content_w, 20); // clamped to min(20, 40% of 60 = 24)

        // Too narrow to preserve min_diff_width hides gracefully even when
        // forced on.
        assert!(
            !compute_file_browser_layout(&tree, &files, Some(true), false, 10, 10, 40, 10).visible
        );
    }

    #[test]
    fn test_file_browser_max_width_proportional_cap_and_auto_budget_clamping() {
        let mut f0 = dummy_file(
            "a/very_long_filename_that_exceeds_eighty_columns_when_combined_with_change_counts_0123456789.rs",
        );
        f0.counts = FileCounts {
            dels: 12,
            adds: 345,
            mods: 67,
            ..FileCounts::default()
        };
        let f1 = dummy_file("a/short.rs");
        let files = vec![f0, f1];
        let tree = build_file_tree(&files);

        // 1. On ultra-wide terminals (300 cols), long entries cap at
        //    FILE_BROWSER_MAX_WIDTH (72), not at 36.
        let wide = compute_file_browser_layout(&tree, &files, None, false, 299, 300, 40, 10);
        assert!(wide.visible);
        assert_eq!(wide.content_w, FILE_BROWSER_MAX_WIDTH);
        assert_eq!(FILE_BROWSER_MAX_WIDTH, 72);

        // 2. Proportional cap (term_width * 2 / 5 = 40%) applies when smaller
        //    than FILE_BROWSER_MAX_WIDTH (150 * 2 / 5 = 60).
        let mid_unified = compute_file_browser_layout(&tree, &files, None, false, 149, 150, 40, 10);
        assert!(mid_unified.visible);
        assert_eq!(mid_unified.content_w, 60);

        // 3. Auto-budget clamping in unified mode: at avail_width = 121
        //    (122-col terminal), unified diff needs >= 80 cols ->
        //    auto_max_total = 41 (content_w = 40 with 1-col divider), staying
        //    visible instead of hiding.
        let tight_unified =
            compute_file_browser_layout(&tree, &files, None, false, 121, 122, 40, 10);
        assert!(tight_unified.visible);
        assert_eq!(tight_unified.content_w, 40);
        assert_eq!(121 - tight_unified.total_w, 80);

        // 4. Auto-budget clamping in split mode: at avail_width = 199, two
        //    80-col panes need 161 cols -> auto_max_total = 38 (content_w = 37
        //    with 1-col divider), staying visible with (80, 80) panes.
        let tight_split = compute_file_browser_layout(&tree, &files, None, true, 199, 200, 40, 10);
        assert!(tight_split.visible);
        assert_eq!(tight_split.content_w, 37);
        assert_eq!(
            diffuse_render::split_pane_widths(199 - tight_split.total_w),
            (80, 80)
        );
    }

    #[test]
    fn test_status_markers_counts_and_note_badges() {
        assert_eq!(file_status_marker(FileStatus::Added), "A");
        assert_eq!(file_status_marker(FileStatus::Deleted), "D");
        assert_eq!(file_status_marker(FileStatus::Modified), "M");
        assert_eq!(file_status_marker(FileStatus::Renamed), "R");
        assert_eq!(file_status_marker(FileStatus::Untracked), "?");
        assert_eq!(file_status_marker(FileStatus::ModeChanged), "m");
        assert_eq!(file_status_marker(FileStatus::Unmodified), " ");

        let mut f = dummy_file("x.rs");
        assert_eq!(file_note_badge(&f), None);
        assert_eq!(compact_change_counts_plain(&f), "");

        f.counts.notes = 1;
        f.counts.adds = 4;
        f.counts.dels = 2;
        f.counts.mods = 3;
        assert_eq!(file_note_badge(&f).as_deref(), Some("💬"));
        assert_eq!(compact_change_counts_plain(&f), "−2 +4 ~3");

        f.counts.notes = 5;
        assert_eq!(file_note_badge(&f).as_deref(), Some("💬5"));
    }

    #[test]
    fn test_cmp_tree_path_total_order_and_matches_build_file_tree() {
        let paths = [
            "",
            "AGENTS.md",
            "README.md",
            "a",
            "a-b.rs",
            "a_b.rs",
            "a/x.rs",
            "a/b/c.rs",
            "crates/diffuse/src/main.rs",
            "crates/diffuse-tui/src/app.rs",
            "crates/diffuse-tui/src/app_test.rs",
            "crates/diffuse-tui/src/app/mod.rs",
            "crates/diffuse-tui/src/app/render.rs",
            "scripts/check.sh",
        ];

        // Strict weak ordering invariants: reflexivity, antisymmetry,
        // transitivity.
        for &x in &paths {
            let px = Path::new(x);
            assert_eq!(cmp_tree_path(px, px), Ordering::Equal);
            for &y in &paths {
                let py = Path::new(y);
                assert_eq!(cmp_tree_path(px, py), cmp_tree_path(py, px).reverse());
                for &z in &paths {
                    let pz = Path::new(z);
                    if cmp_tree_path(px, py) == Ordering::Less
                        && cmp_tree_path(py, pz) == Ordering::Less
                    {
                        assert_eq!(cmp_tree_path(px, pz), Ordering::Less);
                    }
                }
            }
        }

        // Sorting files by cmp_tree_path yields strictly sequential 0..N
        // file_idx values in build_file_tree DFS output.
        let mut files: Vec<OutputFile> = paths.iter().rev().map(|p| dummy_file(p)).collect();
        files.sort_by(|a, b| cmp_tree_path(&a.path, &b.path));
        let tree_indices: Vec<usize> = build_file_tree(&files)
            .into_iter()
            .filter_map(|r| match r.kind {
                FileTreeRowKind::File { file_idx, .. } => Some(file_idx),
                FileTreeRowKind::Dir { .. } => None,
            })
            .collect();
        assert_eq!(tree_indices, (0..files.len()).collect::<Vec<_>>());
    }

    #[test]
    fn test_resolve_tree_file_row_handles_dirs_empty_dirs_and_oob() {
        let rows = vec![
            FileTreeRow {
                depth: 0,
                kind: FileTreeRowKind::Dir {
                    name: "empty".to_string(),
                },
            },
            FileTreeRow {
                depth: 0,
                kind: FileTreeRowKind::Dir {
                    name: "outer".to_string(),
                },
            },
            FileTreeRow {
                depth: 1,
                kind: FileTreeRowKind::Dir {
                    name: "inner".to_string(),
                },
            },
            FileTreeRow {
                depth: 2,
                kind: FileTreeRowKind::File {
                    file_idx: 0,
                    name: "first.rs".to_string(),
                },
            },
            FileTreeRow {
                depth: 2,
                kind: FileTreeRowKind::File {
                    file_idx: 1,
                    name: "second.rs".to_string(),
                },
            },
        ];
        assert_eq!(resolve_tree_file_row(&rows, 0), None);
        assert_eq!(resolve_tree_file_row(&rows, 1), Some(3));
        assert_eq!(resolve_tree_file_row(&rows, 2), Some(3));
        assert_eq!(resolve_tree_file_row(&rows, 3), Some(3));
        assert_eq!(resolve_tree_file_row(&rows, 4), Some(4));
        assert_eq!(resolve_tree_file_row(&rows, 5), None);
    }

    #[cfg(unix)]
    #[test]
    fn test_non_utf8_paths_in_file_tree_finder_and_tui_render() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt, path::PathBuf};

        let p1 = PathBuf::from(OsStr::from_bytes(b"dir_\xff/a_\xfe.rs"));
        let p2 = PathBuf::from(OsStr::from_bytes(b"dir_\xff/b_\xfd.rs"));
        assert_eq!(cmp_tree_path(&p1, &p2), Ordering::Less);

        let f1 = OutputFile {
            path: p1.clone(),
            status: FileStatus::Modified,
            ..OutputFile::default()
        };
        let f2 = OutputFile {
            path: p2.clone(),
            status: FileStatus::Added,
            ..OutputFile::default()
        };
        let tree = build_file_tree(&[f1.clone(), f2.clone()]);
        assert_eq!(
            tree,
            vec![
                FileTreeRow {
                    depth: 0,
                    kind: FileTreeRowKind::Dir {
                        name: "dir_\u{FFFD}".to_string(),
                    },
                },
                FileTreeRow {
                    depth: 1,
                    kind: FileTreeRowKind::File {
                        file_idx: 0,
                        name: "a_\u{FFFD}.rs".to_string(),
                    },
                },
                FileTreeRow {
                    depth: 1,
                    kind: FileTreeRowKind::File {
                        file_idx: 1,
                        name: "b_\u{FFFD}.rs".to_string(),
                    },
                },
            ]
        );

        let scored = crate::finder::score_match(&p1, "a_");
        assert!(scored.is_some());

        let out = crate::core::wire::PipelineOutput {
            files: vec![f1, f2],
            branch: "main".to_string(),
            untracked_skipped: Vec::new(),
        };
        let mut state = crate::AppState::new(
            out,
            "repo".to_string(),
            crate::app::temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        let buf = state.render_to_buffer(120, 20);
        let screen: String = (0..buf.area.height)
            .map(|y| {
                (0..buf.area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(screen.contains("dir_\u{FFFD}/"));
        assert!(screen.contains("a_\u{FFFD}.rs"));
    }

    #[test]
    fn test_macos_nfd_spaces_colons_and_unix_backslash_in_file_tree_and_render() {
        use std::path::PathBuf;

        let p1 = PathBuf::from("my dir/caf\u{0065}\u{0301}/a:1.rs");
        let p2 = PathBuf::from("my dir/caf\u{0065}\u{0301}/b.rs");
        assert_eq!(cmp_tree_path(&p1, &p2), Ordering::Less);

        let f1 = OutputFile {
            path: p1.clone(),
            status: FileStatus::Modified,
            ..OutputFile::default()
        };
        let f2 = OutputFile {
            path: p2,
            status: FileStatus::Added,
            ..OutputFile::default()
        };
        let tree = build_file_tree(&[f1.clone(), f2.clone()]);
        assert_eq!(
            tree,
            vec![
                FileTreeRow {
                    depth: 0,
                    kind: FileTreeRowKind::Dir {
                        name: "my dir/caf\u{0065}\u{0301}".to_string(),
                    },
                },
                FileTreeRow {
                    depth: 1,
                    kind: FileTreeRowKind::File {
                        file_idx: 0,
                        name: "a:1.rs".to_string(),
                    },
                },
                FileTreeRow {
                    depth: 1,
                    kind: FileTreeRowKind::File {
                        file_idx: 1,
                        name: "b.rs".to_string(),
                    },
                },
            ]
        );
        assert!(crate::finder::score_match(&p1, "a:1").is_some());

        // Rendering NFD combining marks and colons into the TUI buffer must
        // not panic or mis-render the file browser pane.
        let out = crate::core::wire::PipelineOutput {
            files: vec![f1, f2],
            branch: "main".to_string(),
            untracked_skipped: Vec::new(),
        };
        let mut state = crate::AppState::new(
            out,
            "repo".to_string(),
            crate::app::temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        let buf = state.render_to_buffer(120, 20);
        let screen: String = (0..buf.area.height)
            .map(|y| {
                (0..buf.area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(screen.contains("a:1.rs"));
        assert!(screen.contains("b.rs"));

        // On Unix/macOS, a literal backslash in a filename stays a single leaf
        // file at depth 0 rather than splitting into a directory + child.
        #[cfg(unix)]
        {
            let bs = OutputFile {
                path: PathBuf::from(r"dir\leaf.rs"),
                status: FileStatus::Modified,
                ..OutputFile::default()
            };
            assert_eq!(
                build_file_tree(&[bs]),
                vec![FileTreeRow {
                    depth: 0,
                    kind: FileTreeRowKind::File {
                        file_idx: 0,
                        name: r"dir\leaf.rs".to_string(),
                    },
                }]
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn test_windows_backslash_and_lone_surrogate_paths_in_file_tree_and_render() {
        use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};

        let mut dir_wide: Vec<u16> = r"dir_".encode_utf16().collect();
        dir_wide.push(0xD800);
        let mut p1_wide = dir_wide.clone();
        p1_wide.extend(r"\a.rs".encode_utf16());
        let mut p2_wide = dir_wide;
        p2_wide.extend(r"\b.rs".encode_utf16());

        let p1 = PathBuf::from(OsString::from_wide(&p1_wide));
        let p2 = PathBuf::from(OsString::from_wide(&p2_wide));
        assert_eq!(cmp_tree_path(&p1, &p2), Ordering::Less);

        let f1 = OutputFile {
            path: p1.clone(),
            status: FileStatus::Modified,
            ..OutputFile::default()
        };
        let f2 = OutputFile {
            path: p2,
            status: FileStatus::Added,
            ..OutputFile::default()
        };
        let tree = build_file_tree(&[f1.clone(), f2.clone()]);
        assert_eq!(
            tree,
            vec![
                FileTreeRow {
                    depth: 0,
                    kind: FileTreeRowKind::Dir {
                        name: "dir_\u{FFFD}".to_string(),
                    },
                },
                FileTreeRow {
                    depth: 1,
                    kind: FileTreeRowKind::File {
                        file_idx: 0,
                        name: "a.rs".to_string(),
                    },
                },
                FileTreeRow {
                    depth: 1,
                    kind: FileTreeRowKind::File {
                        file_idx: 1,
                        name: "b.rs".to_string(),
                    },
                },
            ]
        );
        assert!(crate::finder::score_match(&p1, "a.rs").is_some());

        let out = crate::core::wire::PipelineOutput {
            files: vec![f1, f2],
            branch: "main".to_string(),
            untracked_skipped: Vec::new(),
        };
        let mut state = crate::AppState::new(
            out,
            "repo".to_string(),
            crate::app::temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        let buf = state.render_to_buffer(120, 20);
        let screen: String = (0..buf.area.height)
            .map(|y| {
                (0..buf.area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(screen.contains("dir_\u{FFFD}/"));
        assert!(screen.contains("a.rs"));
    }
}
