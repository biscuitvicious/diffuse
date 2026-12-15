#[cfg(test)]
use std::path::Path;

#[cfg(test)]
use crate::core::{parse::path_display, wire::OutputFile};
use crate::render::{
    slice_by_visual_width,
    width::{display_width, grapheme_width},
};
use unicode_segmentation::UnicodeSegmentation;

/// Calculate the visible column width of a string by ignoring ANSI escape
/// sequences and measuring grapheme display widths (wide chars count two).
pub fn visible_width(s: &str) -> usize {
    let mut in_escape = false;
    let mut count = 0;
    let mut text_start: Option<usize> = None;
    for (i, c) in s.char_indices() {
        if c == '\x1b' {
            if let Some(start) = text_start.take() {
                count += display_width(&s[start..i]);
            }
            in_escape = true;
        } else if in_escape {
            if c.is_ascii_alphabetic() {
                in_escape = false;
            }
        } else if c == '\t' {
            if let Some(start) = text_start.take() {
                count += display_width(&s[start..i]);
            }
            let tab_spaces = 4 - (count % 4);
            count += tab_spaces;
        } else if text_start.is_none() {
            text_start = Some(i);
        }
    }
    if let Some(start) = text_start {
        count += display_width(&s[start..]);
    }
    count
}

/// Wrap text into segments of `max_cols` visual width.
pub fn wrap_text_by_visual_width(text: &str, max_cols: usize) -> Vec<String> {
    if max_cols == 0 {
        return vec![text.to_string()];
    }
    let total_w = visible_width(text);
    if total_w <= max_cols {
        return vec![text.to_string()];
    }
    let mut lines = Vec::new();
    let mut start_col = 0;
    while start_col < total_w {
        let piece = slice_by_visual_width(text, start_col, max_cols);
        if piece.is_empty() {
            break;
        }
        start_col += max_cols;
        lines.push(piece.into_owned());
    }
    lines
}

/// Truncate or right-pad a string with spaces to exactly `target_width`
/// terminal columns (accounting for wide characters/emojis).
pub fn truncate_pad(s: &str, target_width: usize) -> String {
    let mut current_width = 0;
    let mut out = String::new();
    for g in s.graphemes(true) {
        let gw = grapheme_width(g);
        if current_width + gw > target_width {
            break;
        }
        out.push_str(g);
        current_width += gw;
    }
    if current_width < target_width {
        out.push_str(&" ".repeat(target_width - current_width));
    }
    out
}

/// Shorten a status-bar path to fit `budget` columns, keeping the end and
/// marking the cut with a leading `…` (grapheme-safe for wide glyphs).
/// Returns `None` when the path fits or the budget cannot hold even the
/// ellipsis.
#[must_use]
pub fn truncate_status_path(path: &str, budget: usize) -> Option<String> {
    let path_w = display_width(path);
    if path_w <= budget || budget == 0 {
        return None;
    }
    let keep = budget.saturating_sub(1);
    let tail = slice_by_visual_width(path, path_w.saturating_sub(keep), keep);
    Some(format!("…{tail}"))
}

/// Current file path stripped of the shared directory prefix, rendering
/// renames as `old -> new`.
#[cfg(test)]
pub(crate) fn stripped_file_path(file: &OutputFile, common_prefix: Option<&Path>) -> String {
    let stripped_old = file.old_path.as_deref().map(|old| {
        if let Some(pfx) = common_prefix {
            path_display(old.strip_prefix(pfx).unwrap_or(old)).into_owned()
        } else {
            path_display(old).into_owned()
        }
    });
    let stripped_path = if let Some(pfx) = common_prefix {
        path_display(file.path.strip_prefix(pfx).unwrap_or(&file.path)).into_owned()
    } else {
        path_display(&file.path).into_owned()
    };
    if let Some(old) = stripped_old
        && old != stripped_path
    {
        format!("{old} -> {stripped_path}")
    } else {
        stripped_path
    }
}

/// File status tag; routine `modified`/`renamed`/`unmodified` states stay
/// unadorned.
#[cfg(test)]
pub(crate) fn file_status_tag(file: &OutputFile) -> String {
    if file.status == "renamed" || file.status == "modified" || file.status == "unmodified" {
        String::new()
    } else {
        format!(" ({})", file.status)
    }
}
