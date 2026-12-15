use diffuse_core::{
    merge::RunKind,
    parse::RowKind,
    wire::{OutputRow, OutputRun},
};

use super::*;

#[test]
fn test_format_rows_with_context_no_bar_and_wraps_at_width() {
    let rows = vec![OutputRow {
        kind: RowKind::Add,
        mov_side: None,
        new_line: Some(392),
        old_line: None,
        runs: vec![OutputRun::new(
            RunKind::Add,
            "fn for_each_diff_line(row: &crate::core::wire::OutputRow, mut f: impl FnMut(char, String)) {".to_string(),
        )],
        wholesale: false,
        group: None,
    }];

    // Test at width 60: must wrap and must NOT contain indentation '│'
    let formatted_60 = format_rows_with_context(&rows, false, 60);
    assert!(
        formatted_60.len() >= 2,
        "must wrap at 60 columns: got {:?}",
        formatted_60
    );
    assert!(
        formatted_60[0].contains(" 392 +"),
        "first line has diff gutter prefix: {:?}",
        formatted_60[0]
    );
    for line in &formatted_60 {
        assert!(
            !line.contains('│'),
            "must remove the indentation '│' for source lines: got {line:?}"
        );
    }

    // Test at width 120: fits on a single line without wrapping
    let formatted_120 = format_rows_with_context(&rows, false, 120);
    assert_eq!(
        formatted_120.len(),
        1,
        "must fit on single line at width 120: got {:?}",
        formatted_120
    );
    assert!(!formatted_120[0].contains('│'));
    assert!(formatted_120[0].contains(" 392 +"));
}

#[test]
fn test_format_note_text_markdown_highlighting_and_uncolored() {
    use diffuse::ansi::ColorExt;

    let text = "# Issue title\n\nPlease check **important** and `code` details:\n- item 1\n```rust\nlet x = 1;\n```";
    let uncolored = format_note_text(text, false, 0);
    assert_eq!(
        uncolored,
        vec![
            "  # Issue title",
            "  ",
            "  Please check **important** and `code` details:",
            "  - item 1",
            "  ```rust",
            "  let x = 1;",
            "  ```",
        ]
    );

    let colorized = format_note_text(text, true, 0);
    assert_eq!(colorized.len(), 7);
    for line in &colorized {
        assert!(line.starts_with("  "));
    }
    assert!(colorized[0].contains("Issue title"));
    assert!(colorized[0].contains("\x1b[1m"));
    assert!(colorized[0].ends_with("\x1b[0m"));
    assert!(colorized[2].contains("important"));
    assert!(colorized[2].contains("\x1b[1m"));

    let kw_color = DiffuseTheme::dark()
        .token_color(diffuse_syntax::TokenColor::Keyword, RowKind::Ctx)
        .unwrap();
    assert!(colorized[5].contains(&kw_color.fg_code()));
}

#[test]
fn test_format_note_text_wrapping_adds_two_space_padding_to_continuation_lines() {
    let text = "This is a single long line of note text that will exceed forty columns and wrap into multiple lines.";
    let wrapped = format_note_text(text, false, 40);
    assert!(wrapped.len() >= 2);
    for line in &wrapped {
        assert!(
            line.starts_with("  "),
            "every wrapped line must have 2-space padding: {line:?}"
        );
    }

    let wrapped_color = format_note_text(text, true, 40);
    assert_eq!(wrapped_color.len(), wrapped.len());
    for line in &wrapped_color {
        assert!(
            line.starts_with("  "),
            "every wrapped color line must have 2-space padding: {line:?}"
        );
    }
}

#[test]
fn test_split_target_colon_windows_drives_and_macos_colons() {
    use std::{
        ffi::OsStr,
        path::{Path, PathBuf},
    };

    use super::add::split_target_colon;

    // Standard POSIX/relative targets
    assert_eq!(
        split_target_colon(OsStr::new("src/lib.rs:42")),
        Some((PathBuf::from("src/lib.rs"), "42".to_string()))
    );
    assert_eq!(
        split_target_colon(OsStr::new("src/lib.rs:10-20")),
        Some((PathBuf::from("src/lib.rs"), "10-20".to_string()))
    );
    assert_eq!(split_target_colon(OsStr::new("src/lib.rs")), None);

    // Windows drive-letter paths with and without a line span
    assert_eq!(
        split_target_colon(OsStr::new(r"C:\repo\src\lib.rs:42")),
        Some((PathBuf::from(r"C:\repo\src\lib.rs"), "42".to_string()))
    );
    assert_eq!(
        split_target_colon(OsStr::new(r"C:\repo\src\lib.rs:10-20")),
        Some((PathBuf::from(r"C:\repo\src\lib.rs"), "10-20".to_string()))
    );
    assert_eq!(split_target_colon(OsStr::new(r"C:\repo\src\lib.rs")), None);
    assert_eq!(split_target_colon(OsStr::new("C:/repo/src/lib.rs")), None);
    assert_eq!(
        split_target_colon(OsStr::new("C:lib.rs:5")),
        Some((PathBuf::from("C:lib.rs"), "5".to_string()))
    );

    // macOS / POSIX filenames containing literal colons:
    // - bare filename without a trailing `:<line>` span must NEVER be split;
    // - filename with a trailing `:<line>` or `:<start>-<end>` splits on the
    //   last `:`.
    assert_eq!(split_target_colon(OsStr::new("dir/foo:bar.rs")), None);
    assert_eq!(split_target_colon(OsStr::new("a:b:c.rs")), None);
    assert_eq!(split_target_colon(OsStr::new(":42")), None);
    assert_eq!(
        split_target_colon(OsStr::new("dir/foo:bar.rs:10-20")),
        Some((PathBuf::from("dir/foo:bar.rs"), "10-20".to_string()))
    );
    assert_eq!(
        split_target_colon(OsStr::new("foo:42:10")),
        Some((PathBuf::from("foo:42"), "10".to_string()))
    );
    assert_eq!(
        split_target_colon(OsStr::new("foo.rs:0")),
        Some((PathBuf::from("foo.rs"), "0".to_string()))
    );

    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let raw = OsStr::from_bytes(b"dir_\xff/a:b.rs:42");
        assert_eq!(
            split_target_colon(raw),
            Some((
                PathBuf::from(OsStr::from_bytes(b"dir_\xff/a:b.rs")),
                "42".to_string()
            ))
        );
    }

    #[cfg(windows)]
    {
        use std::{ffi::OsString, os::windows::ffi::OsStringExt};
        // Drive-relative bare path without a numeric line span is not split.
        assert_eq!(split_target_colon(OsStr::new("C:lib.rs")), None);

        let mut wide: Vec<u16> = r"C:\dir_".encode_utf16().collect();
        wide.push(0xD800);
        wide.extend(r"\file.rs".encode_utf16());
        let bare = OsString::from_wide(&wide);
        assert_eq!(split_target_colon(&bare), None);

        let mut with_line = bare.clone();
        with_line.push(":42");
        assert_eq!(
            split_target_colon(&with_line),
            Some((PathBuf::from(&bare), "42".to_string()))
        );
    }

    // `resolve_target_and_span` preserves even filenames ending in `:<digits>`
    // (such as `foo:42`) when that unsplit file exists on disk.
    use super::add::resolve_target_and_span;
    assert_eq!(
        resolve_target_and_span(OsStr::new("foo:42"), true, |p| p == Path::new("foo:42")),
        (PathBuf::from("foo:42"), None)
    );
    assert_eq!(
        resolve_target_and_span(OsStr::new("foo:42"), false, |p| p == Path::new("foo:42")),
        (PathBuf::from("foo:42"), None)
    );
    assert_eq!(
        resolve_target_and_span(OsStr::new("foo:42:10"), false, |p| p == Path::new("foo:42")),
        (PathBuf::from("foo:42"), Some("10".to_string()))
    );
    assert_eq!(
        resolve_target_and_span(OsStr::new("foo.rs:5"), true, |p| p == Path::new("foo.rs")),
        (PathBuf::from("foo.rs"), Some("5".to_string()))
    );
}
