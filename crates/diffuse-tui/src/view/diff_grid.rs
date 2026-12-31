//! Diff grid row, hunk divider, and file header line formatting.

pub mod file;
pub mod hunk;

pub use file::{
    FILE_HEADER_INDICATOR_COL, file_header_line, file_header_segment_line,
    file_header_segment_line_for_focus, file_header_text, file_header_text_with_prefix,
    raw_file_header_segment_line, raw_file_header_segment_line_for_focus,
};
pub use hunk::{
    DividerArrowCols, bottom_gap_divider_arrow_cols, bottom_gap_divider_content_width,
    bottom_gap_divider_line, bottom_gap_divider_segment_line,
    bottom_gap_divider_segment_line_for_focus, bottom_gap_divider_text, divider_salient_width,
    divider_seg_count, hunk_divider_arrow_cols, hunk_divider_content_width, hunk_divider_line,
    hunk_divider_segment_line, hunk_divider_segment_line_for_focus, hunk_divider_text,
};

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::{
        core::{
            counts::FileCounts,
            wire::{OutputFile, OutputHunk},
        },
        render::{Badge, Cursor, DiffuseTheme, FocusCategory, width::display_width},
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

    fn dummy_hunk() -> OutputHunk {
        OutputHunk {
            old_start: 1,
            old_count: 5,
            new_start: 1,
            new_count: 5,
            rows: vec![],
        }
    }

    #[test]
    fn test_ratatui_diff_grid_lines() {
        let file = OutputFile {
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

        let f_line = file_header_line(
            &file,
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
        );
        assert!(f_line.to_string().contains("src/main.rs"));
        assert!(f_line.to_string().contains("▼"));

        let hunk = OutputHunk {
            old_start: 1,
            old_count: 5,
            new_start: 1,
            new_count: 6,
            rows: vec![],
        };
        let h_line = hunk_divider_line(
            Badge {
                idx: 0,
                total: Some(1),
            },
            &hunk,
            10,
            true,
            80,
            &DiffuseTheme::dark(),
        );
        assert!(h_line.to_string().contains("1/1"));
        assert!(h_line.to_string().contains("· 10 ▲"));

        let b_line = bottom_gap_divider_line(5, false, false, 80, &DiffuseTheme::dark());
        assert!(b_line.to_string().contains("──── ▼ 5 ────"));
    }

    #[test]
    fn test_split_headers_exact_flush_and_overflow_boundaries() {
        let theme = DiffuseTheme::dark();
        let f = dummy_file();
        let badge = Badge {
            idx: 0,
            total: Some(1),
        };
        let h = dummy_hunk();
        let h = &h;

        // 1. File header: exact flush (2 * fw + 1), padded, and overflow by 1
        //    (2 * fw).
        let f_txt = file_header_text(&f, badge, false);
        let fw = display_width(&f_txt);
        assert!(f_txt.ends_with(' '));

        let f_flush = file_header_segment_line_for_focus(
            &f,
            badge,
            false,
            FocusCategory::Cursor,
            Cursor::Rest,
            0,
            fw * 2 + 1,
            true,
            &theme,
            None,
        );
        assert_eq!(f_flush.to_string(), format!("{f_txt}│{f_txt}"));

        let f_even = file_header_segment_line_for_focus(
            &f,
            badge,
            false,
            FocusCategory::Cursor,
            Cursor::Rest,
            0,
            fw * 2 + 2,
            true,
            &theme,
            None,
        );
        assert_eq!(f_even.to_string(), format!("{f_txt}│{f_txt}━"));

        let f_over = file_header_segment_line_for_focus(
            &f,
            badge,
            false,
            FocusCategory::Cursor,
            Cursor::Rest,
            0,
            fw * 2,
            true,
            &theme,
            None,
        );
        assert!(!f_over.to_string().contains('│'));

        // 2. Hunk divider: exact flush, padded, and overflow by 1.
        let hw = hunk_divider_content_width(badge, h, 12);
        let h_content = hunk_divider_text(badge, h, 12)
            .trim_end_matches('─')
            .to_string();
        assert_eq!(display_width(&h_content), hw);

        let h_flush = hunk_divider_segment_line_for_focus(
            badge,
            h,
            12,
            FocusCategory::Cursor,
            Cursor::Rest,
            0,
            hw * 2 + 1,
            true,
            &theme,
        );
        assert_eq!(h_flush.to_string(), format!("{h_content}│{h_content}"));

        let h_over = hunk_divider_segment_line_for_focus(
            badge,
            h,
            12,
            FocusCategory::Cursor,
            Cursor::Rest,
            0,
            hw * 2,
            true,
            &theme,
        );
        assert!(!h_over.to_string().contains('│'));

        // 3. Bottom-gap divider: exact flush, padded, and overflow by 1.
        let gw = bottom_gap_divider_content_width(42);
        let g_content = "──── ▼ 42 ";
        assert_eq!(display_width(g_content), gw);

        let g_flush = bottom_gap_divider_segment_line_for_focus(
            42,
            FocusCategory::Cursor,
            Cursor::Rest,
            0,
            gw * 2 + 1,
            true,
            &theme,
        );
        assert_eq!(g_flush.to_string(), format!("{g_content}│{g_content}"));

        let g_padded = bottom_gap_divider_segment_line_for_focus(
            42,
            FocusCategory::Cursor,
            Cursor::Rest,
            0,
            gw * 2 + 5,
            true,
            &theme,
        );
        assert_eq!(g_padded.to_string(), format!("{g_content}──│{g_content}──"));

        let g_over = bottom_gap_divider_segment_line_for_focus(
            42,
            FocusCategory::Cursor,
            Cursor::Rest,
            0,
            gw * 2,
            true,
            &theme,
        );
        assert!(!g_over.to_string().contains('│'));
    }

    #[test]
    fn test_collapsed_split_file_header_is_not_duplicated() {
        let theme = DiffuseTheme::dark();
        let f = dummy_file();
        let badge = Badge {
            idx: 0,
            total: Some(1),
        };
        let filename = f.path.to_string_lossy();

        let expanded_txt = file_header_text(&f, badge, false);
        let collapsed_txt = file_header_text(&f, badge, true);
        let w = display_width(&expanded_txt).max(display_width(&collapsed_txt)) * 2 + 10;

        let expanded = file_header_segment_line_for_focus(
            &f,
            badge,
            false,
            FocusCategory::Cursor,
            Cursor::Rest,
            0,
            w,
            true,
            &theme,
            None,
        )
        .to_string();
        assert!(expanded.contains('│'));
        assert_eq!(expanded.matches(filename.as_ref()).count(), 2);

        let collapsed = file_header_segment_line_for_focus(
            &f,
            badge,
            true,
            FocusCategory::Cursor,
            Cursor::Rest,
            0,
            w,
            true,
            &theme,
            None,
        )
        .to_string();
        assert!(!collapsed.contains('│'));
        assert_eq!(collapsed.matches(filename.as_ref()).count(), 1);
        assert_eq!(display_width(&collapsed), w);
        assert!(collapsed.ends_with('━'));
    }
}
