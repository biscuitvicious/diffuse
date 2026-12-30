//! Shared status-bar layout model: one ordered segment list with overflow
//! wrapping, consumed by both renderers — the ANSI string path and the
//! ratatui span path — so their decisions can never drift apart.

use std::borrow::Cow;

use crate::render::Color;

use super::header::StatusBarContext;
use crate::render::width::display_width;

/// One logical status-bar segment. Text is plain (no ANSI); `color` and
/// `bold` carry the styling both renderers apply.
pub struct StatusSegment {
    pub text: String,
    pub color: Color,
    pub bold: bool,
}

impl StatusSegment {
    /// Visible width of the segment text.
    pub fn width(&self) -> usize {
        display_width(&self.text)
    }
}

fn push_segment(
    segs: &mut Vec<StatusSegment>,
    text: String,
    color: Color,
    bold: bool,
    p: &crate::render::UiPalette,
) {
    if !segs.is_empty() {
        segs.push(StatusSegment {
            text: " \u{00b7} ".to_string(),
            color: p.status_bar_dim,
            bold: false,
        });
        segs.push(StatusSegment { text, color, bold });
    } else {
        segs.push(StatusSegment {
            text: format!(" {text}"),
            color,
            bold,
        });
    }
}

/// Build the ordered segment list from most persistent to most ephemeral:
/// common prefix -> persistent empty-state notice (zero files) -> search
/// overlay -> hunk edit -> active `ViewMode` badge -> expanded -> col ->
/// go -> error/status message -> streaming / expanding hunk gaps.
fn segments_for(ctx: &StatusBarContext<'_>) -> Vec<StatusSegment> {
    let p = &ctx.theme.palette.ui;

    // Collect trailing segments following the common prefix
    let mut trailing: Vec<(Cow<'_, str>, Color, bool)> = Vec::new();

    // Persistent empty state (no timeout): with no files the bar carries the
    // notice instead of the main area, so the reserved slot stays meaningful
    // and the viewport keeps its geometry. While the diff is still streaming
    // the absence of files says nothing — the first file may be milliseconds
    // away — so the notice waits for the stream to finish.
    if ctx.total_files == 0 && !ctx.is_streaming {
        trailing.push((
            Cow::Borrowed("No diff to display."),
            p.status_bar_dim,
            false,
        ));
    }

    if let Some(search) = ctx.search_overlay {
        let prefix = search.direction.prefix_char();
        let (summary, color) = if search.total_matches > 0 {
            let idx = search.active_match.unwrap_or(1);
            let suffix = if search.scanning { "…" } else { "" };
            (
                format!(
                    "{prefix}{} {idx}/{}{suffix}",
                    search.query, search.total_matches
                ),
                p.warning,
            )
        } else if search.scanning {
            (
                format!("{prefix}{} scanning…", search.query),
                p.status_bar_dim,
            )
        } else {
            (format!("{prefix}{} no matches", search.query), p.count_dels)
        };
        trailing.push((Cow::Owned(summary), color, true));
    }
    if ctx.hunk_edit {
        trailing.push((Cow::Borrowed("hunk edit"), p.count_mods, true));
    }
    if ctx.total_files > 0 {
        trailing.push((
            Cow::Borrowed(ctx.view_mode.badge()),
            p.status_bar_accent,
            true,
        ));
        if !matches!(
            ctx.view_mode,
            crate::types::ViewMode::RawDiff | crate::types::ViewMode::SideBySide
        ) && ctx.expanded_diff
        {
            trailing.push((Cow::Borrowed("expanded"), p.status_bar_accent, true));
        }
    }
    if ctx.col_offset > 0 {
        trailing.push((
            Cow::Owned(format!("col {}+", ctx.col_offset)),
            p.status_bar_dim,
            false,
        ));
    }
    if !ctx.num_buffer.is_empty() {
        trailing.push((
            Cow::Owned(format!("go {}", ctx.num_buffer)),
            p.warning,
            true,
        ));
    }
    if let Some(side) = ctx.subline_drag_side {
        trailing.push((
            Cow::Owned(format!(
                "selecting ({}) \u{00b7} Tab flip \u{00b7} Esc cancel",
                side.label()
            )),
            p.accent,
            true,
        ));
    }
    if let Some((msg, is_ok)) = ctx.status_message {
        let color = if is_ok { p.header_staged } else { p.count_dels };
        trailing.push((Cow::Borrowed(msg), color, true));
    }
    if ctx.is_streaming {
        let dot = if ctx.streaming_dot.is_empty() {
            "●"
        } else {
            ctx.streaming_dot
        };
        trailing.push((Cow::Owned(format!("{dot} streaming...")), p.accent, true));
    }
    if ctx.is_expanding_gaps {
        let dot = if ctx.streaming_dot.is_empty() {
            "●"
        } else {
            ctx.streaming_dot
        };
        trailing.push((
            Cow::Owned(format!("{dot} expanding hunk gaps...")),
            p.accent,
            true,
        ));
    }

    let mut segs = Vec::new();

    // 1. Global directory prefix leads first, truncated leftmost-first so the
    // deepest part stays visible. It is budgeted against trailing segments so
    // that active view modes and ephemeral messages are not crowded out.
    if let Some(prefix) = ctx.common_prefix
        && !crate::core::parse::path_is_empty(prefix)
    {
        let prefix_display = crate::core::wire::format_directory_prefix(prefix);
        let trailing_text_width: usize = trailing.iter().map(|(t, _, _)| display_width(t)).sum();
        let trailing_separators = if trailing.is_empty() {
            0
        } else {
            (trailing.len() - 1) * 3 + 3
        };
        let trailing_width = trailing_text_width + trailing_separators;
        let budget = ctx.width.saturating_sub(1 + trailing_width);
        if budget > 0 {
            let text = super::header::truncate_status_path(&prefix_display, budget)
                .unwrap_or(prefix_display);
            push_segment(&mut segs, text, p.status_bar_dim, false, p);
        }
    }

    // 2. Trailing segments in persistent-to-ephemeral order
    for (text, color, bold) in trailing {
        push_segment(&mut segs, text.into_owned(), color, bold, p);
    }

    segs
}

/// The resolved status-bar layout: the segments to render and whether the
/// line wraps (the final cascade fallback).
pub struct StatusLayout {
    pub segments: Vec<StatusSegment>,
    pub wraps: bool,
}

/// Resolve the status-bar layout: segments when non-empty, then wrapping on
/// overflow.
pub fn status_layout(ctx: &StatusBarContext<'_>) -> StatusLayout {
    let width = ctx.width;
    let seg_width = |segs: &[StatusSegment]| segs.iter().map(StatusSegment::width).sum::<usize>();

    let segs = segments_for(ctx);
    if segs.is_empty() {
        return StatusLayout {
            segments: Vec::new(),
            wraps: false,
        };
    }
    if seg_width(&segs) <= width {
        return StatusLayout {
            segments: segs,
            wraps: false,
        };
    }

    // Overflow: wrap the segments.
    StatusLayout {
        segments: segs,
        wraps: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{counts::FileCounts, wire::OutputFile};

    fn ctx(width: usize, path: &str) -> (StatusBarContext<'static>, OutputFile) {
        let file = OutputFile {
            path: std::path::PathBuf::from(path),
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
                adds: 3,
                dels: 0,
                mods: 0,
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
        };
        (
            StatusBarContext {
                cur_fi: 0,
                total_files: 25,
                cur_hunk: 0,
                total_hunks: 1,
                hunk_edit: false,
                view_mode: crate::types::ViewMode::Unified,
                expanded_diff: false,
                col_offset: 0,
                num_buffer: "",
                common_prefix: None,
                width,
                is_streaming: false,
                is_expanding_gaps: false,
                streaming_dot: "●",
                status_message: None,
                search_overlay: None,
                subline_drag_side: None,
                file: None,
                hunk_counts: None,
                theme: crate::render::DiffuseTheme::dark(),
            },
            file,
        )
    }

    fn plain(layout: &StatusLayout) -> String {
        layout
            .segments
            .iter()
            .map(|s| s.text.as_str())
            .collect::<String>()
            .trim()
            .to_string()
    }

    #[test]
    fn test_status_layout_omits_hunk_data_and_shows_mode() {
        let (mut c, file) = ctx(80, "short.rs");
        c.file = Some(&file);
        c.cur_hunk = 0;
        c.total_hunks = 3;
        c.hunk_counts = Some(FileCounts {
            adds: 2,
            dels: 1,
            ..Default::default()
        });
        let layout = status_layout(&c);
        assert_eq!(
            plain(&layout),
            "unified diff",
            "status bar must omit hunk data and show active mode"
        );
    }

    #[test]
    fn test_layout_single_segment_when_fits() {
        let (mut c, file) = ctx(80, "short.rs");
        c.file = Some(&file);
        c.is_streaming = true;
        let layout = status_layout(&c);
        assert!(!layout.wraps);
        assert_eq!(plain(&layout), "unified diff · ● streaming...");
    }

    #[test]
    fn test_layout_multiple_segments_joined() {
        let (mut c, file) = ctx(80, "crates/diffuse-core/src/lib.rs");
        c.file = Some(&file);
        c.view_mode = crate::types::ViewMode::RawDiff;
        c.col_offset = 12;
        c.num_buffer = "42";
        let layout = status_layout(&c);
        assert!(!layout.wraps);
        assert_eq!(plain(&layout), "raw diff · col 12+ · go 42");
    }

    #[test]
    fn test_layout_wraps_when_overflows() {
        let (mut c, file) = ctx(10, "crates/diffuse-core/src/lib.rs");
        c.file = Some(&file);
        c.view_mode = crate::types::ViewMode::RawDiff;
        c.col_offset = 12;
        let layout = status_layout(&c);
        assert!(layout.wraps, "must wrap: {}", plain(&layout));
        assert_eq!(plain(&layout), "raw diff · col 12+");
    }

    #[test]
    fn test_layout_go_leads_status_message() {
        let (mut c, _file) = ctx(80, "short.rs");
        c.status_message = Some(("staged hunk", true));
        c.num_buffer = "42";
        let layout = status_layout(&c);
        assert!(!layout.wraps);
        assert_eq!(plain(&layout), "unified diff · go 42 · staged hunk");
    }

    #[test]
    fn test_layout_status_message_alone() {
        let (mut c, _file) = ctx(80, "short.rs");
        c.status_message = Some(("no staged changes", false));
        let layout = status_layout(&c);
        assert!(!layout.segments.is_empty());
        assert_eq!(plain(&layout), "unified diff · no staged changes");
    }

    #[test]
    fn test_layout_status_message_colors_by_severity() {
        let (mut c, _file) = ctx(80, "short.rs");
        c.status_message = Some(("ok note", true));
        let ok = status_layout(&c);
        let ok_seg = ok
            .segments
            .iter()
            .find(|s| s.text.trim() == "ok note")
            .expect("ok note segment");
        assert_eq!(
            ok_seg.color,
            crate::render::DiffuseTheme::dark().palette.ui.header_staged
        );
        assert!(ok_seg.bold);
        c.status_message = Some(("bad note", false));
        let err = status_layout(&c);
        let err_seg = err
            .segments
            .iter()
            .find(|s| s.text.trim() == "bad note")
            .expect("bad note segment");
        assert_eq!(
            err_seg.color,
            crate::render::DiffuseTheme::dark().palette.ui.count_dels
        );
        assert!(err_seg.bold);
    }

    #[test]
    fn test_layout_prefix_alone_when_no_segments() {
        let (mut c, _file) = ctx(80, "short.rs");
        c.common_prefix = Some(std::path::Path::new("crates/diffuse-core/src/"));
        let layout = status_layout(&c);
        assert!(!layout.wraps);
        assert_eq!(plain(&layout), "crates/diffuse-core/src/ · unified diff");
    }

    #[test]
    fn test_layout_prefix_leads_raw_diff_with_dot_separator() {
        let (mut c, _file) = ctx(80, "short.rs");
        c.view_mode = crate::types::ViewMode::RawDiff;
        c.common_prefix = Some(std::path::Path::new("crates/"));
        let layout = status_layout(&c);
        assert!(!layout.wraps);
        assert_eq!(plain(&layout), "crates/ · raw diff");
    }

    #[test]
    fn test_layout_prefix_truncates_left_keeping_deepest() {
        let (mut c, _file) = ctx(30, "short.rs");
        c.common_prefix = Some(std::path::Path::new("crates/diffuse-core/src/moves/"));
        let layout = status_layout(&c);
        let text = plain(&layout);
        assert!(
            text.contains("src/moves/"),
            "deepest path part must stay visible: {text}"
        );
        assert!(text.starts_with("…"), "cut must be marked: {text}");
        assert!(!layout.wraps, "truncated prefix must fit one line: {text}");
    }

    #[test]
    fn test_layout_prefix_budgeted_against_trailing_segments() {
        let (mut c, _file) = ctx(25, "short.rs");
        c.common_prefix = Some(std::path::Path::new("crates/diffuse-core/src/moves/"));
        c.view_mode = crate::types::ViewMode::RawDiff;
        let layout = status_layout(&c);
        let text = plain(&layout);
        assert!(
            text.ends_with(" · raw diff"),
            "trailing segment must be preserved: {text}"
        );
        assert!(
            text.starts_with("…"),
            "prefix must be truncated on left: {text}"
        );
        assert!(!layout.wraps, "budgeted prefix must not cause wrap: {text}");
    }

    #[test]
    fn test_layout_full_order_persistent_to_ephemeral() {
        let (mut c, _file) = ctx(120, "short.rs");
        c.common_prefix = Some(std::path::Path::new("crates/"));
        c.view_mode = crate::types::ViewMode::RawDiff;
        c.col_offset = 8;
        c.num_buffer = "10";
        c.status_message = Some(("note saved", true));
        let layout = status_layout(&c);
        assert!(!layout.wraps);
        assert_eq!(
            plain(&layout),
            "crates/ · raw diff · col 8+ · go 10 · note saved"
        );
    }

    #[test]
    fn test_status_bar_expanded_diff_badge() {
        let (mut c, _file) = ctx(120, "short.rs");
        c.expanded_diff = false;
        let layout = status_layout(&c);
        assert!(!plain(&layout).contains("expanded"));

        c.expanded_diff = true;
        let layout = status_layout(&c);
        assert_eq!(plain(&layout), "unified diff · expanded");

        // When in raw mode, expanded badge is suppressed in favor of raw
        // diff
        c.view_mode = crate::types::ViewMode::RawDiff;
        let layout = status_layout(&c);
        assert_eq!(plain(&layout), "raw diff");

        // When in split mode, expanded badge is suppressed and side by side
        // diff badge is shown
        c.view_mode = crate::types::ViewMode::SideBySide;
        let layout = status_layout(&c);
        assert_eq!(plain(&layout), "side by side diff");
        assert!(!plain(&layout).contains("expanded"));

        // Projection badges
        c.view_mode = crate::types::ViewMode::ProjectLeft;
        assert_eq!(plain(&status_layout(&c)), "left projection · expanded");
        c.view_mode = crate::types::ViewMode::ProjectRight;
        assert_eq!(plain(&status_layout(&c)), "right projection · expanded");

        c.expanded_diff = false;
        c.view_mode = crate::types::ViewMode::ProjectLeft;
        assert_eq!(plain(&status_layout(&c)), "left projection");
        c.view_mode = crate::types::ViewMode::ProjectRight;
        assert_eq!(plain(&status_layout(&c)), "right projection");
    }

    #[test]
    fn test_status_bar_shows_side_by_side_badge() {
        let (mut c, _f) = ctx(100, "");
        c.view_mode = crate::types::ViewMode::SideBySide;
        let layout = status_layout(&c);
        assert_eq!(plain(&layout), "side by side diff");
    }
}

#[cfg(test)]
mod empty_state_tests {
    use super::*;

    fn empty_ctx(width: usize) -> StatusBarContext<'static> {
        StatusBarContext {
            cur_fi: 0,
            total_files: 0,
            cur_hunk: 0,
            total_hunks: 0,
            hunk_edit: false,
            view_mode: crate::types::ViewMode::Unified,
            expanded_diff: false,
            col_offset: 0,
            num_buffer: "",
            common_prefix: None,
            width,
            is_streaming: false,
            is_expanding_gaps: false,
            streaming_dot: "●",
            status_message: None,
            search_overlay: None,
            subline_drag_side: None,
            file: None,
            hunk_counts: None,
            theme: crate::render::DiffuseTheme::dark(),
        }
    }

    fn plain(layout: &StatusLayout) -> String {
        layout
            .segments
            .iter()
            .map(|s| s.text.as_str())
            .collect::<String>()
            .trim()
            .to_string()
    }

    #[test]
    fn test_layout_empty_state_waits_for_the_stream() {
        let mut c = empty_ctx(80);
        c.is_streaming = true;
        let layout = status_layout(&c);
        let text = plain(&layout);
        assert!(
            !text.contains("No diff to display."),
            "empty state must not preempt the stream: {text}"
        );
        assert!(
            text.contains("streaming..."),
            "the stream indicator stands in for the files: {text}"
        );
    }

    #[test]
    fn test_layout_empty_state_when_no_files() {
        let c = empty_ctx(80);
        let layout = status_layout(&c);
        assert_eq!(plain(&layout), "No diff to display.");
    }

    #[test]
    fn test_layout_empty_state_leads_status_message() {
        let mut c = empty_ctx(80);
        c.status_message = Some(("↻ reloaded diff", true));
        assert_eq!(
            plain(&status_layout(&c)),
            "No diff to display. · ↻ reloaded diff"
        );

        c.status_message = Some(("staged hunk", true));
        assert_eq!(
            plain(&status_layout(&c)),
            "No diff to display. · staged hunk"
        );

        let mut c = empty_ctx(100);
        c.view_mode = crate::types::ViewMode::RawDiff;
        c.status_message = Some(("↻ reloaded diff", true));
        assert_eq!(
            plain(&status_layout(&c)),
            "No diff to display. · ↻ reloaded diff"
        );
    }

    #[test]
    fn test_layout_empty_state_suppresses_all_diff_mode_badges() {
        let modes = [
            crate::types::ViewMode::Unified,
            crate::types::ViewMode::SideBySide,
            crate::types::ViewMode::RawDiff,
            crate::types::ViewMode::ProjectLeft,
            crate::types::ViewMode::ProjectRight,
        ];
        for mode in modes {
            let mut c = empty_ctx(120);
            c.view_mode = mode;
            c.expanded_diff = true;
            assert_eq!(
                plain(&status_layout(&c)),
                "No diff to display.",
                "mode {mode:?} and expanded_diff must be suppressed when empty"
            );

            c.is_streaming = true;
            assert_eq!(
                plain(&status_layout(&c)),
                "● streaming...",
                "mode {mode:?} and expanded_diff must be suppressed while streaming zero files"
            );
        }
    }

    #[test]
    fn test_layout_no_empty_state_with_files() {
        let mut c = empty_ctx(80);
        c.total_files = 3;
        let layout = status_layout(&c);
        assert_eq!(plain(&layout), "unified diff");
    }

    #[test]
    fn test_layout_hunk_edit_badge_composes_transparently_in_orange() {
        let mut c = empty_ctx(100);
        c.total_files = 1;
        c.hunk_edit = true;
        c.view_mode = crate::types::ViewMode::RawDiff;
        c.common_prefix = Some(std::path::Path::new("crates/diffuse-tui/"));
        let layout = status_layout(&c);
        assert_eq!(plain(&layout), "crates/diffuse-tui/ · hunk edit · raw diff");
        let badge = layout
            .segments
            .iter()
            .find(|s| s.text.trim() == "hunk edit")
            .expect("hunk edit segment");
        assert_eq!(badge.color, c.theme.palette.ui.count_mods);
        assert!(badge.bold);
    }

    #[test]
    fn test_layout_expanding_hunk_gaps_indicator() {
        let mut c = empty_ctx(100);
        c.total_files = 1;
        c.is_expanding_gaps = true;
        c.streaming_dot = " ";
        let layout = status_layout(&c);
        assert_eq!(plain(&layout), "unified diff ·   expanding hunk gaps...");
        let seg = layout
            .segments
            .iter()
            .find(|s| s.text.contains("expanding hunk gaps..."))
            .expect("expanding hunk gaps segment");
        assert_eq!(seg.color, c.theme.palette.ui.accent);
        assert!(seg.bold);
    }

    #[test]
    fn test_layout_subline_drag_indicator() {
        let mut c = empty_ctx(100);
        c.total_files = 1;
        assert!(!plain(&status_layout(&c)).contains("selecting"));

        c.subline_drag_side = Some(crate::types::SelectionSide::New);
        let text_new = plain(&status_layout(&c));
        assert_eq!(
            text_new,
            "unified diff · selecting (new) · Tab flip · Esc cancel"
        );

        c.subline_drag_side = Some(crate::types::SelectionSide::Old);
        let text_old = plain(&status_layout(&c));
        assert_eq!(
            text_old,
            "unified diff · selecting (old) · Tab flip · Esc cancel"
        );
    }
}
