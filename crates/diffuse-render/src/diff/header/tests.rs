use std::path::PathBuf;

use super::*;
use crate::{
    Badge, DiffuseTheme,
    ansi::{ColorExt, strip_ansi},
    core::wire::OutputFile,
    span::spans_width,
    theme::Cursor,
};

#[test]
fn test_write_file_header_bar_direct_buffer() {
    yansi::enable();
    let mut file = OutputFile {
        path: PathBuf::from("src/lib.rs"),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: diffuse_core::FileStatus::Modified,
        new_line_count: 1,
        old_line_count: 1,
        new_content: vec![],
        old_content: vec![],
        hunks: vec![],
        raw_hunks: vec![],
        counts: diffuse_core::counts::FileCounts {
            adds: 5,
            dels: 2,
            mods: 3,
            movs: 1,
            notes: 0,
            ..Default::default()
        },
        fences: vec![],
        notes: vec![],
        content_runs: vec![],
        is_binary: false,
        old_bytes: None,
        new_bytes: None,
        raw_source: None,
        load_state: diffuse_core::wire::FileLoadState::Loaded,
    };
    let mut buf = String::new();
    write_file_header_bar(&mut buf, &file, None, &DiffuseTheme::dark()).unwrap();
    assert!(buf.starts_with("\x1b[48;5;233m\x1b[1m\x1b[38;5;214m"));
    assert!(buf.contains("+5"));
    assert!(buf.contains("−2"));
    assert!(buf.contains("~3"));
    assert!(buf.contains("≈1"));
    assert!(buf.ends_with("\x1b[0m\n"));
    // The canonical banner ends with a gap before the next row.
    assert!(buf.ends_with(" \x1b[0m\n"));
    assert!(!buf.contains("(modified)"));
    let plain = strip_ansi(&buf);
    assert!(plain.contains("src/lib.rs −2 +5 ~3 ≈1"));

    // And with added status:
    file.status = diffuse_core::FileStatus::Added;
    let mut buf_added = String::new();
    write_file_header_bar(&mut buf_added, &file, None, &DiffuseTheme::dark()).unwrap();
    assert!(buf_added.contains("(added)"));
    // Badged variant carries the file position badge.
    let mut buf_badged = String::new();
    write_file_header_bar(
        &mut buf_badged,
        &file,
        Some(Badge {
            idx: 0,
            total: Some(2),
        }),
        &DiffuseTheme::dark(),
    )
    .unwrap();
    assert!(
        buf_badged.contains("1/2"),
        "badged banner must show file position: {buf_badged:?}"
    );
}

#[test]
fn test_status_suffix_unmodified_unadorned() {
    let file = diffuse_core::wire::OutputFile {
        path: PathBuf::from("src/untouched.rs"),
        status: diffuse_core::FileStatus::Unmodified,
        ..Default::default()
    };

    let mut buf = String::new();
    write_file_header_bar(&mut buf, &file, None, &DiffuseTheme::dark()).unwrap();
    assert!(!buf.contains("(unmodified)"));
}

#[test]
fn test_write_file_header_bar_without_width_ends_with_a_gap() {
    let file = OutputFile {
        path: PathBuf::from("src/lib.rs"),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: diffuse_core::FileStatus::Modified,
        new_line_count: 1,
        old_line_count: 1,
        new_content: vec![],
        old_content: vec![],
        hunks: vec![],
        raw_hunks: vec![],
        counts: diffuse_core::counts::FileCounts::default(),
        fences: vec![],
        notes: vec![],
        content_runs: vec![],
        is_binary: false,
        old_bytes: None,
        new_bytes: None,
        raw_source: None,
        load_state: diffuse_core::wire::FileLoadState::Loaded,
    };
    let mut buf = String::new();
    write_file_header_bar(&mut buf, &file, None, &DiffuseTheme::dark()).unwrap();
    assert!(buf.ends_with("\x1b[0m\n"));
    assert!(buf.ends_with(" \x1b[0m\n"));
}

fn banner_test_file() -> OutputFile {
    OutputFile {
        path: PathBuf::from("src/main.rs"),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: diffuse_core::FileStatus::Modified,
        new_line_count: 10,
        old_line_count: 10,
        new_content: vec![],
        old_content: vec![],
        hunks: vec![],
        raw_hunks: vec![],
        counts: diffuse_core::counts::FileCounts {
            adds: 5,
            dels: 2,
            ..Default::default()
        },
        fences: vec![],
        notes: vec![],
        content_runs: vec![],
        is_binary: false,
        old_bytes: None,
        new_bytes: None,
        raw_source: None,
        load_state: diffuse_core::wire::FileLoadState::Loaded,
    }
}

#[test]
fn test_banner_spans_carry_banner_text_and_roles() {
    let theme = DiffuseTheme::dark();
    let file = banner_test_file();
    let banner = file_header_banner(
        &file,
        &FileHeaderSpec {
            badge: Some(Badge {
                idx: 0,
                total: Some(1),
            }),
            is_collapsed: false,
            common_prefix: None,
        },
        &theme,
        Cursor::Rest,
    );
    let spans = banner_spans(&banner, &[]);
    let text: String = spans.iter().map(|span| span.text.as_str()).collect();
    assert_eq!(
        text, banner.text,
        "spans must concatenate to the banner text"
    );
    // The path run is not bold; the base and count runs are.
    let path = spans
        .iter()
        .find(|span| span.text == "src/main.rs")
        .expect("path span");
    assert!(!path.bold, "path span must not be bold");
    assert_eq!(path.fg, Some(banner.surface.fg_or_path()));
    let base = spans.first().expect("indicator span");
    assert!(base.bold, "indicator span must be bold");
    let count = spans
        .iter()
        .find(|span| span.text == "+5")
        .expect("count span");
    assert!(count.bold, "count span must be bold");
    assert_eq!(count.fg, Some(theme.palette.ui.count_adds));
    // Every span rides on the banner surface background.
    assert!(spans.iter().all(|span| span.bg == Some(banner.surface.bg)));
    assert_eq!(
        spans_width(&spans),
        crate::width::display_width(&banner.text)
    );
}

#[test]
fn test_banner_spans_underline_rename_range() {
    let theme = DiffuseTheme::dark();
    let mut file = banner_test_file();
    file.old_path = Some(PathBuf::from("src/old.rs"));
    let banner = file_header_banner(
        &file,
        &FileHeaderSpec {
            badge: None,
            is_collapsed: false,
            common_prefix: None,
        },
        &theme,
        Cursor::Rest,
    );
    // Overlay ranges are visual columns, not byte indices: the banner
    // indicator holds multibyte rules.
    let old_idx = banner.text.find("old.rs").expect("old side in banner");
    let old_start = crate::width::display_width(&banner.text[..old_idx]);
    let old_end = old_start + "old.rs".len();
    let new_idx = banner.text.find("main.rs").expect("new side in banner");
    let new_start = crate::width::display_width(&banner.text[..new_idx]);
    let new_end = new_start + "main.rs".len();
    let spans = banner_spans(
        &banner,
        &[
            RenameStyleRange {
                start: old_start,
                end: old_end,
                style: RenameStyle::Old,
            },
            RenameStyleRange {
                start: new_start,
                end: new_end,
                style: RenameStyle::New,
            },
        ],
    );
    let text: String = spans.iter().map(|span| span.text.as_str()).collect();
    assert_eq!(text, banner.text, "overlay must not change banner text");
    let plain_path: Vec<_> = spans.iter().filter(|span| span.text == "src/{").collect();
    assert_eq!(plain_path.len(), 1, "prefix and brace stay plain");
    assert_eq!(plain_path[0].fg, Some(banner.surface.fg_or_path()));
    assert!(!plain_path[0].bold && !plain_path[0].italic && !plain_path[0].strikethrough);
    let old_span: Vec<_> = spans
        .iter()
        .filter(|span| span.italic && span.strikethrough)
        .collect();
    assert_eq!(old_span.len(), 1, "exactly `<old>` is italic strikethrough");
    assert_eq!(old_span[0].text, "old.rs");
    assert_eq!(old_span[0].fg, Some(banner.surface.fg_or_path()));
    assert!(!old_span[0].bold);
    let new_span: Vec<_> = spans
        .iter()
        .filter(|span| span.bold && span.fg == Some(banner.surface.fg_or_path()))
        .collect();
    assert_eq!(new_span.len(), 1, "exactly `<new>` is bold");
    assert_eq!(new_span[0].text, "main.rs");
    assert!(!new_span[0].italic && !new_span[0].strikethrough);
}

/// Raw-mode file headers use traditional unified-diff markers: `---` and `+++`
/// riding whole-line in the file header yellow foreground.
fn raw_header_color() -> String {
    let theme = DiffuseTheme::dark();
    theme.palette[Cursor::Rest].file_header.fg.fg_code()
}

fn raw_header_rendered(file: &OutputFile) -> String {
    let mut buf = String::new();
    write_raw_file_header(&mut buf, file, &DiffuseTheme::dark()).unwrap();
    buf
}

#[test]
fn test_raw_file_header_modified_paths() {
    let rendered = raw_header_rendered(&banner_test_file());
    assert_eq!(
        strip_ansi(&rendered),
        "--- a/src/main.rs\n+++ b/src/main.rs\n"
    );
    let header_fg = raw_header_color();
    assert!(
        rendered.contains(&format!("{header_fg}--- a/src/main.rs")),
        "minus line rides whole-line in the file header foreground"
    );
    assert!(
        rendered.contains(&format!("{header_fg}+++ b/src/main.rs")),
        "plus line rides whole-line in the file header foreground"
    );
}

#[test]
fn test_raw_file_header_added_uses_dev_null() {
    let mut file = banner_test_file();
    file.path = PathBuf::from("new.txt");
    file.status = diffuse_core::FileStatus::Added;
    assert_eq!(
        strip_ansi(&raw_header_rendered(&file)),
        "--- /dev/null\n+++ b/new.txt\n"
    );
}

#[test]
fn test_raw_file_header_deleted_uses_dev_null() {
    let mut file = banner_test_file();
    file.path = PathBuf::from("old.txt");
    file.status = diffuse_core::FileStatus::Deleted;
    assert_eq!(
        strip_ansi(&raw_header_rendered(&file)),
        "--- a/old.txt\n+++ /dev/null\n"
    );
}

#[test]
fn test_raw_file_header_rename_uses_old_path() {
    let mut file = banner_test_file();
    file.path = PathBuf::from("new.txt");
    file.old_path = Some(PathBuf::from("old.txt"));
    file.status = diffuse_core::FileStatus::Renamed;
    assert_eq!(
        strip_ansi(&raw_header_rendered(&file)),
        "--- a/old.txt\n+++ b/new.txt\n"
    );
}

#[test]
fn test_raw_file_header_untracked_uses_dev_null() {
    let mut file = banner_test_file();
    file.path = PathBuf::from("fresh.txt");
    file.status = diffuse_core::FileStatus::Untracked;
    assert_eq!(
        strip_ansi(&raw_header_rendered(&file)),
        "--- /dev/null\n+++ b/fresh.txt\n"
    );
}

#[test]
fn test_file_header_reordered_layout() {
    let mut file = OutputFile {
        path: PathBuf::from("app.rs"),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: diffuse_core::FileStatus::Modified,
        new_line_count: 10,
        old_line_count: 10,
        new_content: vec![],
        old_content: vec![],
        hunks: vec![],
        raw_hunks: vec![],
        counts: diffuse_core::counts::FileCounts {
            adds: 2,
            dels: 1,
            ..Default::default()
        },
        fences: vec![],
        notes: vec![],
        content_runs: vec![],
        is_binary: false,
        old_bytes: Some(9216),
        new_bytes: Some(9216),
        raw_source: None,
        load_state: diffuse_core::wire::FileLoadState::Loaded,
    };
    let spec = FileHeaderSpec {
        badge: Some(Badge {
            idx: 0,
            total: Some(7),
        }),
        is_collapsed: false,
        common_prefix: None,
    };
    let text = file_header_text(&file, &spec);
    assert_eq!(text, "━━━━ ▼ 1/7 M app.rs −1 +2 (9kB) ");

    // Binary file: no caret
    file.is_binary = true;
    let text_bin = file_header_text(&file, &spec);
    assert_eq!(text_bin, "━━━━ 1/7 M app.rs −1 +2 (binary, 9kB) ");
}

#[test]
fn test_file_header_banner_size_delta_plain_coloring() {
    let theme = DiffuseTheme::dark();
    let mut file = banner_test_file();
    // Modified file with positive delta: 21,000 -> 24,300 (+3.2kB)
    file.old_bytes = Some(21000);
    file.new_bytes = Some(24300);

    let spec = FileHeaderSpec {
        badge: Some(Badge {
            idx: 0,
            total: Some(1),
        }),
        is_collapsed: false,
        common_prefix: None,
    };
    let banner = file_header_banner(&file, &spec, &theme, Cursor::Rest);
    assert_eq!(banner.text, "━━━━ ▼ 1/1 M src/main.rs −2 +5 (24kB +3.2kB) ");

    // Verify status tag uses plain HeaderRole::Path
    let status_span = banner
        .spans
        .iter()
        .find(|s| s.text == " (24kB +3.2kB)")
        .expect("must have status tag span");
    assert_eq!(status_span.role, HeaderRole::Path);

    // Negative delta (shrinkage): 24,300 -> 21,000 (-3.2kB)
    file.old_bytes = Some(24300);
    file.new_bytes = Some(21000);
    let banner_neg = file_header_banner(&file, &spec, &theme, Cursor::Rest);
    assert_eq!(
        banner_neg.text,
        "━━━━ ▼ 1/1 M src/main.rs −2 +5 (21kB −3.2kB) "
    );
    let neg_span = banner_neg
        .spans
        .iter()
        .find(|s| s.text == " (21kB −3.2kB)")
        .expect("must have status tag span");
    assert_eq!(neg_span.role, HeaderRole::Path);

    // Added file: +24kB
    file.status = diffuse_core::FileStatus::Added;
    file.old_bytes = None;
    file.new_bytes = Some(24300);
    let banner_add = file_header_banner(&file, &spec, &theme, Cursor::Rest);
    assert_eq!(
        banner_add.text,
        "━━━━ ▼ 1/1 A src/main.rs −2 +5 (added, +24kB) "
    );
    let add_span = banner_add
        .spans
        .iter()
        .find(|s| s.text == " (added, +24kB)")
        .expect("must have status tag span");
    assert_eq!(add_span.role, HeaderRole::Path);

    // Deleted file: −21kB
    file.status = diffuse_core::FileStatus::Deleted;
    file.old_bytes = Some(21000);
    file.new_bytes = None;
    let banner_del = file_header_banner(&file, &spec, &theme, Cursor::Rest);
    assert_eq!(
        banner_del.text,
        "━━━━ ▼ 1/1 D src/main.rs −2 +5 (deleted, −21kB) "
    );
    let del_span = banner_del
        .spans
        .iter()
        .find(|s| s.text == " (deleted, −21kB)")
        .expect("must have status tag span");
    assert_eq!(del_span.role, HeaderRole::Path);
}

#[test]
fn test_collapsed_file_header_omits_collapsed_badge() {
    let theme = DiffuseTheme::dark();
    let file = banner_test_file();
    let spec = FileHeaderSpec {
        badge: Some(Badge {
            idx: 0,
            total: Some(1),
        }),
        is_collapsed: true,
        common_prefix: None,
    };
    let text = file_header_text(&file, &spec);
    assert!(
        text.contains("▶ "),
        "collapsed header must keep the collapsed caret: {text:?}"
    );
    assert!(
        !text.contains("[collapsed]"),
        "collapsed header must omit [collapsed] badge: {text:?}"
    );
    let banner = file_header_banner(&file, &spec, &theme, Cursor::Rest);
    assert_eq!(banner.text, text);
    assert!(banner.spans.iter().all(|s| !s.text.contains("[collapsed]")));
}

#[test]
fn test_file_header_status_markers_and_colors() {
    let theme = DiffuseTheme::dark();
    let ui = &theme.palette.ui;
    let cases = [
        (diffuse_core::FileStatus::Added, "A", ui.count_adds),
        (diffuse_core::FileStatus::Deleted, "D", ui.count_dels),
        (diffuse_core::FileStatus::Modified, "M", ui.count_mods),
        (diffuse_core::FileStatus::Renamed, "R", ui.count_movs),
        (diffuse_core::FileStatus::Untracked, "?", ui.count_adds),
        (diffuse_core::FileStatus::ModeChanged, "m", ui.warning),
        (diffuse_core::FileStatus::Unmodified, " ", ui.status_bar_dim),
    ];
    let spec = FileHeaderSpec {
        badge: Some(Badge {
            idx: 0,
            total: Some(1),
        }),
        is_collapsed: false,
        common_prefix: None,
    };
    for (status, expected_marker, expected_color) in cases {
        assert_eq!(file_status_marker(status), expected_marker);
        assert_eq!(file_status_color(status, ui), expected_color);
        let mut file = banner_test_file();
        file.status = status;
        let banner = file_header_banner(&file, &spec, &theme, Cursor::Rest);
        if status == diffuse_core::FileStatus::Unmodified {
            assert!(
                banner.text.starts_with("━━━━ ▼ 1/1 src/main.rs"),
                "unmodified file header must stay unadorned without double space: {:?}",
                banner.text
            );
        } else {
            let expected_prefix = format!("━━━━ ▼ 1/1 {expected_marker} src/main.rs");
            assert!(
                banner.text.starts_with(&expected_prefix),
                "expected prefix {expected_prefix:?}, got {:?}",
                banner.text
            );
            let marker_span = banner
                .spans
                .iter()
                .find(|s| s.text == expected_marker)
                .expect("status marker span");
            assert_eq!(marker_span.role, HeaderRole::Count(expected_color));
        }
    }
}
