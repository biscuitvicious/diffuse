use ratatui::text::Line;

use crate::{
    core::wire::OutputFile,
    render::{
        Badge, Cursor, DiffuseTheme, FileHeaderBanner, FileHeaderSpec, FocusCategory, HeaderRole,
        banner_spans, file_header_banner_for_focus, file_header_text as canonical_file_header_text,
        span::{StyledSpan, slice_spans, spans_width},
        split_divider_span, split_header_pane_widths,
        width::display_width,
    },
    view::span::{fit_line, line_from_spans},
};

fn rename_prefix_visual_span(
    file: &OutputFile,
    banner: &FileHeaderBanner,
    common_prefix: Option<&str>,
) -> Option<(usize, usize)> {
    let old_path = file.old_path.as_deref()?;
    if old_path == file.path {
        return None;
    }

    let (old, new) = match common_prefix {
        Some(prefix) => {
            let stripped_old = old_path
                .strip_prefix(prefix)
                .map(|s| s.to_string())
                .unwrap_or_else(|| old_path.to_string());
            let stripped_new = file
                .path
                .strip_prefix(prefix)
                .map(|s| s.to_string())
                .unwrap_or_else(|| file.path.clone());
            (stripped_old, stripped_new)
        }
        None => (old_path.to_string(), file.path.clone()),
    };

    let old_parts: Vec<&str> = old.split('/').collect();
    let new_parts: Vec<&str> = new.split('/').collect();

    let mut common_len = 0;
    while common_len + 1 < old_parts.len()
        && common_len + 1 < new_parts.len()
        && old_parts[common_len] == new_parts[common_len]
    {
        common_len += 1;
    }

    if common_len > 0 {
        let prefix = old_parts[..common_len].join("/");
        // Prefix starts at the `HeaderRole::Path` span (after the leading
        // ruler, optional collapse caret, and position badge) and includes the
        // trailing '/'.
        let p_start: usize = banner
            .spans
            .iter()
            .take_while(|s| s.role != HeaderRole::Path)
            .map(|s| display_width(&s.text))
            .sum();
        let p_len = display_width(prefix) + 1;
        Some((p_start, p_start + p_len))
    } else {
        None
    }
}

/// Char column of the collapse/expand triangle in the file banner.
pub const FILE_HEADER_INDICATOR_COL: usize = 5;

/// Canonical plain text of a file banner row with the shared directory prefix
/// stripped.
pub fn file_header_text_with_prefix(
    file: &OutputFile,
    badge: Badge,
    is_collapsed: bool,
    common_prefix: Option<&str>,
) -> String {
    canonical_file_header_text(
        file,
        &FileHeaderSpec {
            badge: Some(badge),
            is_collapsed,
            common_prefix,
        },
    )
}

/// Canonical plain text of a file banner row.
pub fn file_header_text(file: &OutputFile, badge: Badge, is_collapsed: bool) -> String {
    file_header_text_with_prefix(file, badge, is_collapsed, None)
}

/// Render a specific visual segment of a file banner row as a styled
/// Ratatui [`Line`]: role-styled banner text sliced at `seg_start`, padded
/// with the ruler (or spaces mid-banner) to `content_width`. The direct
/// grid path: no ANSI round-trip.
#[allow(clippy::too_many_arguments)]
pub fn file_header_segment_line(
    file: &OutputFile,
    badge: Badge,
    is_collapsed: bool,
    is_selected: bool,
    is_current: bool,
    in_band: bool,
    seg_start: usize,
    content_width: usize,
    theme: &DiffuseTheme,
    common_prefix: Option<&str>,
) -> Line<'static> {
    let tier = Cursor::from_banner_state(is_selected, is_current || in_band);
    file_header_segment_line_for_focus(
        file,
        badge,
        is_collapsed,
        FocusCategory::Cursor,
        tier,
        seg_start,
        content_width,
        false,
        theme,
        common_prefix,
    )
}

/// Same as [`file_header_segment_line`], styling the banner surface from an
/// explicit `(FocusCategory, Cursor)` tier (supporting cursor and hover
/// highlights independently). When `side_by_side` is true and the banner
/// (through its trailing space) fits in both split panes, duplicates the
/// aligned header into the right pane separated by the center divider `│`.
#[allow(clippy::too_many_arguments)]
pub fn file_header_segment_line_for_focus(
    file: &OutputFile,
    badge: Badge,
    is_collapsed: bool,
    category: FocusCategory,
    tier: Cursor,
    seg_start: usize,
    content_width: usize,
    side_by_side: bool,
    theme: &DiffuseTheme,
    common_prefix: Option<&str>,
) -> Line<'static> {
    let banner = file_header_banner_for_focus(
        file,
        &FileHeaderSpec {
            badge: Some(badge),
            is_collapsed,
            common_prefix,
        },
        theme,
        category,
        tier,
    );
    let make_ruler = |len: usize| {
        StyledSpan::styled(
            "━".repeat(len),
            Some(banner.surface.fg),
            Some(banner.surface.bg),
        )
        .with_bold(true)
    };
    let total_w = display_width(&banner.text);
    if seg_start >= total_w {
        return line_from_spans(vec![make_ruler(content_width)]);
    }
    let rename = rename_prefix_visual_span(file, &banner, common_prefix);
    let spans = banner_spans(&banner, rename);

    if side_by_side
        && seg_start == 0
        && let Some((left_w, right_w)) = split_header_pane_widths(content_width, total_w)
    {
        let mut out = Vec::with_capacity(spans.len() * 2 + 3);
        out.extend(spans.iter().cloned());
        if left_w > total_w {
            out.push(make_ruler(left_w - total_w));
        }
        out.push(split_divider_span(theme, Some(banner.surface.bg)));
        out.extend(spans);
        if right_w > total_w {
            out.push(make_ruler(right_w - total_w));
        }
        return line_from_spans(out);
    }

    let mut sliced = slice_spans(&spans, seg_start, content_width);
    let piece_w = spans_width(&sliced);
    if piece_w < content_width {
        let ruler_len = content_width - piece_w;
        let fills_with_ruler = seg_start + content_width >= total_w;
        let pad_char = if fills_with_ruler { "━" } else { " " };
        sliced.push(
            StyledSpan::styled(
                pad_char.repeat(ruler_len),
                Some(banner.surface.fg),
                Some(banner.surface.bg),
            )
            .with_bold(true),
        );
    }
    line_from_spans(sliced)
}

/// Render a file banner row as a styled Ratatui [`Line`] with theme support.
#[allow(clippy::too_many_arguments)]
pub fn file_header_line(
    file: &OutputFile,
    badge: Badge,
    is_collapsed: bool,
    is_selected: bool,
    is_current: bool,
    in_band: bool,
    content_width: usize,
    theme: &DiffuseTheme,
) -> Line<'static> {
    file_header_segment_line(
        file,
        badge,
        is_collapsed,
        is_selected,
        is_current,
        in_band,
        0,
        content_width,
        theme,
        None,
    )
}

/// Render a visual segment of a raw-mode file header (`--- a/path` or `+++
/// b/path`) as a styled Ratatui [`Line`]. Sliced by visual columns and colored
/// in the file header foreground (file header yellow).
pub fn raw_file_header_segment_line(
    file: &OutputFile,
    s_idx: usize,
    content_width: usize,
    theme: &DiffuseTheme,
    is_selected: bool,
    is_current: bool,
    in_band: bool,
) -> Line<'static> {
    let tier = Cursor::from_banner_state(is_selected, is_current || in_band);
    raw_file_header_segment_line_for_focus(
        file,
        s_idx,
        content_width,
        theme,
        FocusCategory::Cursor,
        tier,
    )
}

/// Same as [`raw_file_header_segment_line`], styling the raw header surface
/// from an explicit `(FocusCategory, Cursor)` tier.
pub fn raw_file_header_segment_line_for_focus(
    file: &OutputFile,
    s_idx: usize,
    content_width: usize,
    theme: &DiffuseTheme,
    category: FocusCategory,
    tier: Cursor,
) -> Line<'static> {
    let (l1, l2) = crate::render::raw_file_header_lines(file);
    let text_cols = content_width.max(1);
    let s1 = display_width(&l1).div_ceil(text_cols).max(1);
    let piece = if s_idx < s1 {
        crate::render::slice_by_visual_width(&l1, s_idx * text_cols, text_cols)
    } else {
        crate::render::slice_by_visual_width(&l2, (s_idx - s1) * text_cols, text_cols)
    };

    let surface = theme.palette.tier_for(category, tier).file_header;
    let fg = surface.fg;
    let bg = Some(surface.bg);

    fit_line(
        vec![StyledSpan::styled(piece, Some(fg), bg)],
        content_width,
        bg,
    )
}
