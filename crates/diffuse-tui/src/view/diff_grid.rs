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
mod tests;
