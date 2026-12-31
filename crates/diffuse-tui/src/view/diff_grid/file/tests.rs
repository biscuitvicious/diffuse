use std::path::{Path, PathBuf};

use super::*;
use crate::{
    core::{counts::FileCounts, wire::OutputFile},
    render::{Badge, DiffuseTheme},
};

fn dummy_file() -> OutputFile {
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
        counts: FileCounts {
            adds: 5,
            dels: 2,
            mods: 1,
            movs: 0,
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
    }
}

#[test]
fn test_file_header_has_background_stripe() {
    use ratatui::style::Color;

    let f = dummy_file();
    let badge = Badge {
        idx: 0,
        total: Some(1),
    };
    let theme = DiffuseTheme::dark();

    let unselected = file_header_line(&f, badge, false, false, false, false, 80, &theme);
    let style = unselected.spans[0].style;
    assert_eq!(
        style.bg,
        Some(Color::Indexed(233)),
        "unselected file header must have default file_header_bg_rest (233) background stripe"
    );
    assert_eq!(
        style.fg,
        Some(Color::Indexed(214)),
        "unselected file header must have default file_header_fg_rest (214)"
    );

    let current_file = file_header_line(&f, badge, false, false, true, false, 80, &theme);
    let style = current_file.spans[0].style;
    assert_eq!(
        style.bg,
        Some(Color::Indexed(233)),
        "current file header keeps rest bg (bg only highlights when selected/hovered directly)"
    );
    assert_eq!(
        style.fg,
        Some(Color::Rgb(255, 225, 74)),
        "current file header must have brightened file_header_fg_current"
    );

    let selected = file_header_line(&f, badge, false, true, true, false, 80, &theme);
    let style = selected.spans[0].style;
    assert_eq!(
        style.bg,
        Some(Color::Indexed(238)),
        "selected file header must have default file_header_bg_selected (238)"
    );
    assert_eq!(
        style.fg,
        Some(Color::Rgb(255, 233, 140)),
        "selected file header must have brightest file_header_fg_selected"
    );
}

#[test]
fn test_binary_file_header_has_no_expand_caret() {
    let mut f = dummy_file();
    f.is_binary = true;
    f.path = PathBuf::from("test.png");
    let rendered = file_header_line(
        &f,
        Badge {
            idx: 0,
            total: Some(1),
        },
        false,
        false,
        false,
        false,
        80,
        &DiffuseTheme::dark(),
    )
    .to_string();
    assert!(
        !rendered.contains('▼'),
        "binary file must not show expanded caret ▼"
    );
    assert!(
        !rendered.contains('▶'),
        "binary file must not show collapsed caret ▶"
    );
    assert!(
        rendered.contains("━━━━ 1/1 M test.png −2 +5 ~1"),
        "binary file header must start with flat rule, badge, and status marker without caret: {rendered:?}"
    );
    assert!(
        rendered.contains(" (binary)"),
        "binary file header must carry the status tag: {rendered:?}"
    );
}

#[test]
fn test_render_file_header_segment_narrow_width() {
    let file = OutputFile {
        path: PathBuf::from("crates/diffuse-tui/src/view/modals/mod.rs"),
        old_path: Some(PathBuf::from("crates/diffuse-tui/src/view/modals.rs")),
        old_mode: None,
        new_mode: None,
        status: diffuse_core::FileStatus::Renamed,
        new_line_count: 10,
        old_line_count: 10,
        new_content: vec![],
        old_content: vec![],
        hunks: vec![],
        raw_hunks: vec![],
        counts: Default::default(),
        fences: vec![],
        notes: vec![],
        content_runs: vec![],
        is_binary: false,
        old_bytes: None,
        new_bytes: None,
        raw_source: None,
        load_state: diffuse_core::wire::FileLoadState::Loaded,
    };

    let rendered_seg0 = file_header_segment_line(
        &file,
        Badge {
            idx: 0,
            total: Some(1),
        },
        false,
        false,
        false,
        false,
        0,
        55,
        &DiffuseTheme::dark(),
        None,
    );
    let vw0 = rendered_seg0.width();
    assert_eq!(
        vw0, 55,
        "file header segment 0 visual width must be exactly 55 on 55-col viewport"
    );
    assert!(
        rendered_seg0
            .to_string()
            .contains("crates/diffuse-tui/src/view/")
            && rendered_seg0.to_string().contains("modals.rs"),
        "rendered banner segment 0 must preserve the un-truncated directory prefix and from path"
    );

    let rendered_seg1 = file_header_segment_line(
        &file,
        Badge {
            idx: 0,
            total: Some(1),
        },
        false,
        false,
        false,
        false,
        55,
        55,
        &DiffuseTheme::dark(),
        None,
    );
    let vw1 = rendered_seg1.width();
    assert_eq!(
        vw1, 55,
        "file header segment 1 visual width must be exactly 55 on 55-col viewport"
    );
    assert!(
        rendered_seg1.to_string().contains("mod.rs"),
        "rendered banner segment 1 must contain the wrapped rename target"
    );
}

#[test]
fn test_file_header_wrapping_preserves_common_prefix_and_underline() {
    let file = OutputFile {
        path: PathBuf::from("crates/diffuse-core/src/algo.rs"),
        old_path: Some(PathBuf::from("crates/diffuse-core/src/algo/mod.rs")),
        old_mode: None,
        new_mode: None,
        status: diffuse_core::FileStatus::Renamed,
        counts: FileCounts::default(),
        hunks: vec![],
        raw_hunks: vec![],
        old_line_count: 10,
        new_line_count: 10,
        new_content: vec![],
        old_content: vec![],
        fences: vec![],
        notes: vec![],
        content_runs: vec![],
        is_binary: false,
        old_bytes: Some(100),
        new_bytes: Some(100),
        raw_source: None,
        load_state: diffuse_core::wire::FileLoadState::Loaded,
    };

    let theme = DiffuseTheme::dark();
    let common_prefix = Some(Path::new("crates/"));

    // Total plain text:
    // "━━━━ ▶ R diffuse-core/src/{algo/mod.rs => algo.rs} (100B) -0 +0 ~0 "
    let full_text = file_header_text_with_prefix(
        &file,
        Badge {
            idx: 0,
            total: Some(1),
        },
        true,
        common_prefix,
    );
    assert!(
        full_text.contains("diffuse-core/src/{algo/mod.rs => algo.rs}"),
        "full text must keep the full un-mangled rename path without initial ellipsis: {full_text}"
    );

    // Render segment 0 at width 45
    let seg0 = file_header_segment_line(
        &file,
        Badge {
            idx: 0,
            total: Some(1),
        },
        true,
        false,
        false,
        false,
        0,
        45,
        &theme,
        common_prefix,
    );
    assert_eq!(seg0.width(), 45, "segment 0 must be 45 visual columns");
    // Common prefix on segment 0 stays plain in the banner path color; inside
    // `{old => new}`, `<old>` is italic with strikethrough and `<new>` is bold.
    let path_fg = crate::view::to_color(
        theme.palette[crate::render::Cursor::Rest]
            .file_header
            .fg_or_path(),
    );
    let common = seg0
        .spans
        .iter()
        .find(|s| s.content.contains("diffuse-core/src/"))
        .expect("common prefix span");
    assert!(
        !common
            .style
            .add_modifier
            .contains(ratatui::style::Modifier::BOLD)
            && !common
                .style
                .add_modifier
                .contains(ratatui::style::Modifier::ITALIC)
            && !common
                .style
                .add_modifier
                .contains(ratatui::style::Modifier::CROSSED_OUT),
        "segment 0 must keep common prefix plain without initial ellipsis or shortening: {seg0:?}"
    );
    assert_eq!(
        common.style.fg,
        Some(path_fg),
        "common prefix keeps the banner path foreground"
    );

    // Render segment 1 at width 45
    let seg1 = file_header_segment_line(
        &file,
        Badge {
            idx: 0,
            total: Some(1),
        },
        true,
        false,
        false,
        false,
        45,
        45,
        &theme,
        common_prefix,
    );
    assert_eq!(seg1.width(), 45, "segment 1 must be 45 visual columns");
    assert!(
        seg1.to_string().contains("(renamed, 100B)"),
        "segment 1 must contain the wrapped suffix: {seg1:?}"
    );
}

#[test]
fn test_file_header_styles_multiple_rename_segments() {
    use ratatui::style::Modifier;

    let file = OutputFile {
        path: PathBuf::from("a/X/c/Y/e.rs"),
        old_path: Some(PathBuf::from("a/b/c/d/e.rs")),
        status: diffuse_core::FileStatus::Renamed,
        load_state: diffuse_core::wire::FileLoadState::Loaded,
        ..Default::default()
    };

    let theme = DiffuseTheme::dark();
    let line = file_header_segment_line(
        &file,
        Badge {
            idx: 0,
            total: Some(1),
        },
        true,
        false,
        false,
        false,
        0,
        80,
        &theme,
        None,
    );
    let text = line.to_string();
    assert!(
        text.contains("a/{b => X}/c/{d => Y}/e.rs"),
        "banner must render compact rename path: {text}"
    );

    let path_fg = crate::view::to_color(
        theme.palette[crate::render::Cursor::Rest]
            .file_header
            .fg_or_path(),
    );
    let common: Vec<&str> = line
        .spans
        .iter()
        .filter(|s| {
            !s.style.add_modifier.contains(Modifier::BOLD)
                && !s.style.add_modifier.contains(Modifier::CROSSED_OUT)
                && s.style.fg == Some(path_fg)
        })
        .map(|s| s.content.as_ref())
        .collect();
    assert_eq!(
        common,
        vec!["a/{", " => ", "}/c/{", " => ", "}/e.rs", " (renamed)"],
        "common segments, delimiters, and status tag must stay plain in the banner path color: {line:?}"
    );

    let old_parts: Vec<&str> = line
        .spans
        .iter()
        .filter(|s| {
            !s.style.add_modifier.contains(Modifier::BOLD)
                && s.style.add_modifier.contains(Modifier::ITALIC)
                && s.style.add_modifier.contains(Modifier::CROSSED_OUT)
                && s.style.fg == Some(path_fg)
        })
        .map(|s| s.content.as_ref())
        .collect();
    assert_eq!(
        old_parts,
        vec!["b", "d"],
        "every `<old>` side must be italic strikethrough in the banner path color: {line:?}"
    );

    let new_parts: Vec<&str> = line
        .spans
        .iter()
        .filter(|s| {
            s.style.add_modifier.contains(Modifier::BOLD)
                && !s.style.add_modifier.contains(Modifier::CROSSED_OUT)
                && s.style.fg == Some(path_fg)
        })
        .map(|s| s.content.as_ref())
        .collect();
    assert_eq!(
        new_parts,
        vec!["X", "Y"],
        "every `<new>` side must be bold in the banner path color: {line:?}"
    );
}

#[test]
fn test_file_header_text_identical_formatted_size() {
    let mut f = dummy_file();
    f.old_bytes = Some(15110);
    f.new_bytes = Some(15115);
    let banner = file_header_text(
        &f,
        Badge {
            idx: 0,
            total: Some(1),
        },
        false,
    );
    assert!(
        banner.contains("(15kB +5B)"),
        "banner must contain '(15kB +5B)', got: {banner}"
    );

    // Exact equal byte sizes render single size without delta
    f.old_bytes = Some(15110);
    f.new_bytes = Some(15110);
    let banner_exact = file_header_text(
        &f,
        Badge {
            idx: 0,
            total: Some(1),
        },
        false,
    );
    assert!(
        banner_exact.contains("(15kB)"),
        "banner must contain '(15kB)', got: {banner_exact}"
    );
}

#[test]
fn test_file_header_modified_status_omitted_and_other_statuses_displayed() {
    let mut f = dummy_file();
    f.status = diffuse_core::FileStatus::Modified;
    let banner = file_header_text(
        &f,
        Badge {
            idx: 0,
            total: Some(1),
        },
        false,
    );
    assert!(
        !banner.contains("(modified)"),
        "file header banner must omit '(modified)', got: {banner}"
    );
    assert!(
        banner.contains("━━━━ ▼ 1/1 M src/main.rs −2 +5 ~1"),
        "file header banner should directly show badge, status marker, path, and counts without '(modified)', got: {banner}"
    );

    f.status = diffuse_core::FileStatus::Added;
    let banner_added = file_header_text(
        &f,
        Badge {
            idx: 0,
            total: Some(1),
        },
        false,
    );
    assert!(
        banner_added.contains("(added)"),
        "file header banner must display '(added)', got: {banner_added}"
    );

    f.status = diffuse_core::FileStatus::Deleted;
    let banner_del = file_header_text(
        &f,
        Badge {
            idx: 0,
            total: Some(1),
        },
        false,
    );
    assert!(
        banner_del.contains("(deleted)"),
        "file header banner must display '(deleted)', got: {banner_del}"
    );

    f.status = diffuse_core::FileStatus::Modified;
    f.is_binary = true;
    let banner_bin = file_header_text(
        &f,
        Badge {
            idx: 0,
            total: Some(1),
        },
        false,
    );
    assert!(
        banner_bin.contains("(binary)"),
        "file header banner must display '(binary)', got: {banner_bin}"
    );
}

#[test]
fn test_file_header_counts_colored_like_status_bar() {
    let mut f = dummy_file();
    f.counts.dels = 2;
    f.counts.adds = 5;
    f.counts.mods = 1;
    let theme = DiffuseTheme::dark();
    let seg = file_header_segment_line(
        &f,
        Badge {
            idx: 0,
            total: Some(1),
        },
        false,
        false,
        false,
        false,
        0,
        80,
        &theme,
        None,
    );
    // Same red/green/orange count colors as the status bar counts.
    let has_colored = |text: &str, fg: ratatui::style::Color| {
        seg.spans
            .iter()
            .any(|s| s.content.contains(text) && s.style.fg == Some(fg))
    };
    assert!(
        has_colored("−2", ratatui::style::Color::Indexed(203)),
        "deletion count must be red: {seg:?}"
    );
    assert!(
        has_colored("+5", ratatui::style::Color::Indexed(120)),
        "addition count must be green: {seg:?}"
    );
    assert!(
        has_colored("~1", ratatui::style::Color::Indexed(214)),
        "mod count must be orange: {seg:?}"
    );
    // Filename renders in status-bar white.
    assert!(
        has_colored("src/main.rs", ratatui::style::Color::Indexed(251)),
        "rest-state filename must be muted: {seg:?}"
    );
    // Cursor states brighten the path: selected brightest, current middle.
    let seg_cur = file_header_segment_line(
        &f,
        Badge {
            idx: 0,
            total: Some(1),
        },
        false,
        false,
        true,
        false,
        0,
        80,
        &theme,
        None,
    );
    assert!(
        seg_cur
            .spans
            .iter()
            .any(|s| s.content.contains("src/main.rs")
                && s.style.fg == Some(ratatui::style::Color::Rgb(233, 233, 233))),
        "current-state filename must brighten over rest: {seg_cur:?}"
    );
    let seg_sel = file_header_segment_line(
        &f,
        Badge {
            idx: 0,
            total: Some(1),
        },
        false,
        true,
        false,
        false,
        0,
        80,
        &theme,
        None,
    );
    assert!(
        seg_sel
            .spans
            .iter()
            .any(|s| s.content.contains("src/main.rs")
                && s.style.fg == Some(ratatui::style::Color::Indexed(255))),
        "selected-state filename must be brightest: {seg_sel:?}"
    );
    // Counts follow the path, before the status parens.
    let plain = seg.to_string();
    let counts_at = plain.find('−').expect("counts present");
    let path_at = plain.find("src/main.rs").expect("path present");
    assert!(path_at < counts_at, "counts must follow path: {plain:?}");
}

#[test]
fn test_file_header_zero_counts_omitted() {
    let mut f = dummy_file();
    f.counts.dels = 0;
    f.counts.adds = 0;
    f.counts.mods = 0;
    let banner = file_header_text(
        &f,
        Badge {
            idx: 0,
            total: Some(1),
        },
        false,
    );
    assert!(
        !banner.contains("~0") && !banner.contains("−0") && !banner.contains("+0"),
        "zero counts must be omitted: {banner:?}"
    );
    assert!(
        banner.contains("━━━━ ▼ 1/1 M src/main.rs "),
        "no double space when counts omitted: {banner:?}"
    );
}

#[test]
fn test_file_header_rename_prefix_underline_offsets_past_badge() {
    use ratatui::style::Modifier;

    let mut f = dummy_file();
    f.old_path = Some(PathBuf::from("crates/core/old.rs"));
    f.path = PathBuf::from("crates/core/new.rs");
    let line = file_header_line(
        &f,
        Badge {
            idx: 11,
            total: Some(34),
        },
        false,
        false,
        false,
        false,
        100,
        &DiffuseTheme::dark(),
    );
    let plain = line.to_string();
    assert!(
        plain.starts_with("━━━━ ▼ 12/34 M crates/core/"),
        "badge and status marker must precede renamed path: {plain:?}"
    );
    let theme = DiffuseTheme::dark();
    let path_fg = crate::view::to_color(
        theme.palette[crate::render::Cursor::Rest]
            .file_header
            .fg_or_path(),
    );
    let common: String = line
        .spans
        .iter()
        .filter(|s| {
            s.style.fg == Some(path_fg)
                && !s.style.add_modifier.contains(Modifier::BOLD)
                && !s.style.add_modifier.contains(Modifier::CROSSED_OUT)
        })
        .map(|s| s.content.as_ref())
        .collect();
    assert_eq!(
        common, "crates/core/{ => }",
        "rename shared prefix and delimiters must stay plain: {line:?}"
    );
    let old_part: String = line
        .spans
        .iter()
        .filter(|s| {
            s.style.fg == Some(path_fg)
                && !s.style.add_modifier.contains(Modifier::BOLD)
                && s.style.add_modifier.contains(Modifier::ITALIC)
                && s.style.add_modifier.contains(Modifier::CROSSED_OUT)
        })
        .map(|s| s.content.as_ref())
        .collect();
    assert_eq!(
        old_part, "old.rs",
        "rename `<old>` side must be italic strikethrough: {line:?}"
    );
    let new_part: String = line
        .spans
        .iter()
        .filter(|s| {
            s.style.fg == Some(path_fg)
                && s.style.add_modifier.contains(Modifier::BOLD)
                && !s.style.add_modifier.contains(Modifier::CROSSED_OUT)
        })
        .map(|s| s.content.as_ref())
        .collect();
    assert_eq!(
        new_part, "new.rs",
        "rename `<new>` side must be bold: {line:?}"
    );
}

#[test]
fn test_raw_file_header_segment_line_formatting_and_colors() {
    let theme = DiffuseTheme::dark();
    let f = dummy_file();

    // Segment 0: minus line
    let seg0 = raw_file_header_segment_line(&f, 0, 80, &theme, false, false, false);
    assert_eq!(seg0.to_string().trim_end(), "--- a/src/main.rs");
    let span0 = &seg0.spans[0];
    assert_eq!(
        span0.style.fg,
        Some(ratatui::style::Color::Indexed(214)),
        "resting file header must use file header yellow (214)"
    );

    // Segment 1: plus line
    let seg1 = raw_file_header_segment_line(&f, 1, 80, &theme, false, false, false);
    assert_eq!(seg1.to_string().trim_end(), "+++ b/src/main.rs");
    let span1 = &seg1.spans[0];
    assert_eq!(
        span1.style.fg,
        Some(ratatui::style::Color::Indexed(214)),
        "resting file header must use file header yellow (214)"
    );

    // Selected state
    let seg_sel = raw_file_header_segment_line(&f, 0, 80, &theme, true, false, false);
    assert_eq!(
        seg_sel.spans[0].style.fg,
        Some(ratatui::style::Color::Rgb(255, 233, 140)),
        "selected file header must use brightest selected yellow"
    );

    // Added file uses /dev/null on minus side
    let mut f_added = dummy_file();
    f_added.status = diffuse_core::FileStatus::Added;
    let seg_added0 = raw_file_header_segment_line(&f_added, 0, 80, &theme, false, false, false);
    assert_eq!(seg_added0.to_string().trim_end(), "--- /dev/null");

    // Deleted file uses /dev/null on plus side
    let mut f_deleted = dummy_file();
    f_deleted.status = diffuse_core::FileStatus::Deleted;
    let seg_del1 = raw_file_header_segment_line(&f_deleted, 1, 80, &theme, false, false, false);
    assert_eq!(seg_del1.to_string().trim_end(), "+++ /dev/null");

    // Renamed file uses old_path on minus side
    let mut f_renamed = dummy_file();
    f_renamed.status = diffuse_core::FileStatus::Renamed;
    f_renamed.old_path = Some(PathBuf::from("src/old.rs"));
    let seg_ren0 = raw_file_header_segment_line(&f_renamed, 0, 80, &theme, false, false, false);
    assert_eq!(seg_ren0.to_string().trim_end(), "--- a/src/old.rs");
}
