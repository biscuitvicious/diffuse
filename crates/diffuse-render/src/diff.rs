//! High-level CLI Diff Pretty-Printer.
//!
//! Formats full file diff summaries and colored hunks directly to terminal
//! output.

pub mod header;
pub mod hunk;
pub mod render;
pub mod row;

pub use header::{
    FileHeaderBanner, FileHeaderSpec, HeaderRole, HeaderSpan, RenameStyle, RenameStyleRange,
    banner_spans, file_header_banner, file_header_banner_for_focus, file_header_text,
    file_status_color, file_status_marker, raw_file_header_lines, rename_style_ranges,
    write_file_header_bar, write_file_header_bar_with_split, write_file_header_bar_with_width,
    write_raw_file_header,
};
pub use hunk::{
    DividerArrowCols, hunk_divider_arrow_cols, hunk_divider_content_spans, hunk_divider_spans,
    hunk_divider_text, hunk_leading_gap, render_hunk_divider, render_hunk_divider_with_split,
};
pub use render::{
    render_file_diff, render_file_diff_projected, render_file_diff_with_all_options,
    render_file_diff_with_options, render_file_diff_with_width, render_pipeline_output,
    render_pipeline_output_projected, render_pipeline_output_with_all_options,
    render_pipeline_output_with_options, render_pipeline_output_with_width, render_raw_file_diff,
    render_raw_file_diff_with_width, render_raw_pipeline_output,
    render_raw_pipeline_output_with_width,
};
pub use row::{GutterSide, render_source_rows};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Badge, DiffuseTheme, ansi::strip_ansi, core::PipelineOptions,
        row::split_header_pane_widths, width::display_width,
    };

    #[test]
    fn test_split_header_pane_widths_and_pager_duplication_boundaries() {
        // Boundary checks on split_header_pane_widths
        assert_eq!(split_header_pane_widths(0, 0), None);
        assert_eq!(split_header_pane_widths(1, 0), None);
        assert_eq!(split_header_pane_widths(2, 0), None);
        assert_eq!(split_header_pane_widths(161, 80), Some((80, 80)));
        assert_eq!(split_header_pane_widths(161, 81), None);
        assert_eq!(split_header_pane_widths(160, 79), Some((79, 80)));
        assert_eq!(split_header_pane_widths(160, 80), None);

        let theme = DiffuseTheme::dark();
        let diff =
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,2 @@\n-old\n+new\n ctx\n";
        let out =
            crate::core::pipeline::run_pipeline_full(diff, None, None, PipelineOptions::default());
        let file = &out.files[0];
        let hunk = &file.hunks[0];
        let badge = Badge {
            idx: 0,
            total: Some(1),
        };

        // File header exact flush (odd width = 2 * header_w + 1): final space
        // sits flush against `│` in left pane and flush against right edge in
        // right pane.
        let f_txt = file_header_text(
            file,
            &FileHeaderSpec {
                badge: Some(badge),
                is_collapsed: false,
                common_prefix: None,
            },
        );
        let fw = display_width(&f_txt);
        assert!(f_txt.ends_with(' '));

        let mut flush_buf = String::new();
        write_file_header_bar_with_split(
            &mut flush_buf,
            file,
            Some(badge),
            &theme,
            Some(fw * 2 + 1),
            true,
        )
        .unwrap();
        let flush_plain = strip_ansi(flush_buf.trim_end_matches('\n'));
        assert_eq!(flush_plain, format!("{f_txt}│{f_txt}"));

        // Even width = 2 * header_w + 2: left pane flush, right pane gets 1
        // `━`.
        let mut even_buf = String::new();
        write_file_header_bar_with_split(
            &mut even_buf,
            file,
            Some(badge),
            &theme,
            Some(fw * 2 + 2),
            true,
        )
        .unwrap();
        let even_plain = strip_ansi(even_buf.trim_end_matches('\n'));
        assert_eq!(even_plain, format!("{f_txt}│{f_txt}━"));

        // 1 column too narrow (2 * header_w): falls back to single full-width
        // bar.
        let mut over_buf = String::new();
        write_file_header_bar_with_split(
            &mut over_buf,
            file,
            Some(badge),
            &theme,
            Some(fw * 2),
            true,
        )
        .unwrap();
        let over_plain = strip_ansi(over_buf.trim_end_matches('\n'));
        assert!(!over_plain.contains('│'));
        assert_eq!(display_width(&over_plain), fw * 2);

        // Hunk divider exact flush + overflow-by-1.
        let h_txt = hunk_divider_text(badge, hunk, 0);
        let h_content = h_txt.trim_end_matches('─');
        let hw = display_width(h_content);
        assert!(h_content.ends_with(' '));

        let h_flush = strip_ansi(&render_hunk_divider_with_split(
            badge,
            hunk,
            0,
            hw * 2 + 1,
            true,
            &theme,
        ));
        assert_eq!(h_flush, format!("{h_content}│{h_content}"));

        let h_padded = strip_ansi(&render_hunk_divider_with_split(
            badge,
            hunk,
            0,
            hw * 2 + 5,
            true,
            &theme,
        ));
        assert_eq!(h_padded, format!("{h_content}──│{h_content}──"));

        let h_over = strip_ansi(&render_hunk_divider_with_split(
            badge,
            hunk,
            0,
            hw * 2,
            true,
            &theme,
        ));
        assert!(!h_over.contains('│'));
        assert_eq!(display_width(&h_over), hw * 2);
    }
}
