//! Row & Segment Renderer with subword styling, background tinting, and column
//! slicing.

pub mod gutter;
pub mod note;
pub mod raw;
pub mod segment;
pub mod text;

#[cfg(test)]
mod tests;

pub use gutter::{
    DEFAULT_PAGER_LINE_NUM_WIDTH, ELLIPSIS, GROUP_BOX_BOTTOM_PREFIXES, GROUP_BOX_PREFIXES,
    GUTTER_SPACES, LINE_NUM_SPACES, MAX_LINE_NUM_BUF_LEN, MAX_LINE_NUM_WIDTH,
    MIN_SIDE_BY_SIDE_PANE_CHARS, STATIC_SPACES, SplitPaneLayout,
    continuation_prefix_plain_with_group_glyph,
    continuation_prefix_plain_with_group_glyph_and_width,
    continuation_prefix_plain_with_group_glyph_and_widths, continuation_prefix_spans,
    continuation_prefix_spans_with_group_glyph,
    continuation_prefix_spans_with_group_glyph_and_width,
    continuation_prefix_spans_with_group_glyph_and_widths, continuation_prefix_spans_with_width,
    dual_gutter_width, format_line_num, gutter_width, is_left_active, is_right_active,
    is_wide_enough_for_side_by_side, mov_glyph, mov_glyph_with_group, prefix_of,
    prefix_of_with_mod_side, prefix_of_with_mod_side_and_width, prefix_of_with_mod_side_and_widths,
    split_divider_span, split_gutter_widths, split_header_pane_widths,
    split_left_continuation_prefix_plain, split_left_glyph, split_left_glyph_with_group,
    split_left_prefix_of, split_pane_layout, split_pane_widths,
    split_right_continuation_prefix_plain, split_right_glyph, split_right_glyph_with_group,
    split_right_prefix_of, static_spaces, styled_prefix_spans, styled_prefix_spans_with_width,
    styled_prefix_spans_with_widths, styled_prefix_spans_with_widths_for_focus,
    styled_split_left_continuation_prefix_spans,
    styled_split_left_continuation_prefix_spans_with_group_glyph, styled_split_left_prefix_spans,
    styled_split_left_prefix_spans_with_group_glyph,
    styled_split_left_prefix_spans_with_group_glyph_for_focus,
    styled_split_right_continuation_prefix_spans,
    styled_split_right_continuation_prefix_spans_with_group_glyph, styled_split_right_prefix_spans,
    styled_split_right_prefix_spans_with_group_glyph,
    styled_split_right_prefix_spans_with_group_glyph_for_focus, write_gutter_prefix,
};
pub use note::{note_segment_spans, render_note_segment, write_note_segment};
pub use raw::{
    raw_hunk_header_spans, raw_hunk_header_spans_for_focus, raw_row_spans, raw_row_spans_for_focus,
    render_raw_row, write_raw_hunk_header, write_raw_row,
};
pub use segment::{
    RowSegmentLine, is_common_only_row, is_pure_deletion_mod, pane_text_seg_count,
    render_row_segment, render_side_by_side_row_segment, row_segment_spans,
    row_segment_spans_for_focus, side_by_side_row_seg_count, side_by_side_row_segment_spans,
    side_by_side_row_segment_spans_for_focus, write_row_segment, write_side_by_side_row_segment,
    write_spans_ansi,
};
pub(crate) use segment::{
    is_plain_old_side, run_included_for_segment, write_row_segment_with_width,
};
pub use text::{
    RunProjection, display_text, expand_runs_tabs, expand_tabs, row_display_visual_width,
    runs_visual_width, slice_by_visual_width,
};
