//! File banner and header bar formatting.
//!
//! A file banner is defined once, here, as plain text plus an ordered list of
//! styled runs. Renderers only serialize those runs: the interactive TUI as
//! Ratatui spans, the pager and batch printer as ANSI. Content, ordering, and
//! colors therefore cannot drift between modes.

use std::{
    fmt::{self, Write},
    path::Path,
};

use unicode_segmentation::UnicodeSegmentation;
use yansi::Color;

use crate::{
    Badge,
    ansi::{ColorExt, FG_RESET, SGR_RESET, strip_ansi},
    core::{parse::FileStatus, wire::OutputFile},
    counts::{count_cells, format_counts_plain},
    span::{StyledSpan, slice_spans},
    theme::{Cursor, DiffuseTheme, FocusCategory, SurfaceColors, UiPalette},
    width::{display_width, grapheme_width, is_printable_ascii},
};

/// Which banner a caller draws: its position badge (absent while streaming),
/// its collapse state, and the shared directory prefix stripped from the path.
#[derive(Clone, Copy, Debug, Default)]
pub struct FileHeaderSpec<'a> {
    pub badge: Option<Badge>,
    pub is_collapsed: bool,
    pub common_prefix: Option<&'a Path>,
}

/// Styling role of one banner run, independent of any renderer's escape
/// syntax.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderRole {
    /// Badge, separators, collapse tag, and trailing gap: the banner's base
    /// foreground, bold.
    Base,
    /// File path and status parens: the banner's path color, never bold.
    Path,
    /// One change-count cell: bold in its bucket color.
    Count(Color),
}

/// One ordered, styled run of a file banner. Concatenating every `text` in
/// order yields [`FileHeaderBanner::text`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeaderSpan {
    pub text: String,
    pub role: HeaderRole,
}

/// The canonical file banner: its plain text, its styled runs, and the
/// surface they paint on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileHeaderBanner {
    pub surface: SurfaceColors,
    pub text: String,
    pub spans: Vec<HeaderSpan>,
}

/// Single-character status indicator for a file header or file tree row.
#[must_use]
pub const fn file_status_marker(status: FileStatus) -> &'static str {
    match status {
        FileStatus::Added => "A",
        FileStatus::Deleted => "D",
        FileStatus::Modified => "M",
        FileStatus::Renamed => "R",
        FileStatus::Untracked => "?",
        FileStatus::ModeChanged => "m",
        FileStatus::Unmodified => " ",
    }
}

/// Foreground color for a file status marker, shared by file headers and the
/// file browser pane.
#[must_use]
pub const fn file_status_color(status: FileStatus, ui: &UiPalette) -> Color {
    match status {
        FileStatus::Added | FileStatus::Untracked => ui.count_adds,
        FileStatus::Deleted => ui.count_dels,
        FileStatus::Modified => ui.count_mods,
        FileStatus::Renamed => ui.count_movs,
        FileStatus::ModeChanged => ui.warning,
        FileStatus::Unmodified => ui.status_bar_dim,
    }
}

/// Status suffix rules shared by every mode: routine states stay unadorned.
fn status_tag(file: &OutputFile) -> String {
    let status = file.display_status();
    if status.is_empty() || status == "modified" || status == "unmodified" {
        String::new()
    } else {
        format!(" ({status})")
    }
}

/// Walk the banner in render order, accumulating plain text and (when a
/// palette is supplied) the matching styled runs.
fn walk(
    file: &OutputFile,
    spec: &FileHeaderSpec<'_>,
    ui: Option<&UiPalette>,
) -> (String, Vec<HeaderSpan>) {
    let mut text = String::with_capacity(96);
    let mut spans: Vec<HeaderSpan> = Vec::with_capacity(12);
    let base = |text: &str| HeaderSpan {
        text: text.to_string(),
        role: HeaderRole::Base,
    };

    // Indicator: heavy ruler, collapse caret (regular files only), and position
    // badge. Keeping the caret immediately after the leading ruler fixes its
    // column regardless of badge width.
    let mut indicator = String::from("━━━━ ");
    if !file.is_binary {
        indicator.push_str(if spec.is_collapsed { "▶ " } else { "▼ " });
    }
    if let Some(badge) = spec.badge {
        indicator.push_str(&badge.number_text());
        indicator.push(' ');
    }
    text.push_str(&indicator);
    spans.push(base(&indicator));

    let marker = file_status_marker(file.status);
    if marker != " " {
        text.push_str(marker);
        text.push(' ');
        spans.push(HeaderSpan {
            text: marker.to_string(),
            role: match ui {
                Some(ui) => HeaderRole::Count(file_status_color(file.status, ui)),
                None => HeaderRole::Base,
            },
        });
        spans.push(base(" "));
    }

    let path = file.display_path_with_prefix(spec.common_prefix);
    spans.push(HeaderSpan {
        text: path.clone(),
        role: HeaderRole::Path,
    });
    text.push_str(&path);

    let counts_text = format_counts_plain(&file.counts);
    if !counts_text.is_empty() {
        text.push(' ');
        spans.push(base(" "));
        match ui {
            Some(ui) => {
                for (i, cell) in count_cells(&file.counts, ui).iter().enumerate() {
                    if i > 0 {
                        text.push(' ');
                        spans.push(base(" "));
                    }
                    let cell_text = format!("{}{}", cell.marker, cell.value);
                    text.push_str(&cell_text);
                    spans.push(HeaderSpan {
                        text: cell_text,
                        role: HeaderRole::Count(cell.color),
                    });
                }
            }
            None => text.push_str(&counts_text),
        }
    }

    let status = status_tag(file);
    if !status.is_empty() {
        spans.push(HeaderSpan {
            text: status.clone(),
            role: HeaderRole::Path,
        });
        text.push_str(&status);
    }

    if !file.notes.is_empty() {
        let notes = format!(
            " · {} note{}",
            file.notes.len(),
            if file.notes.len() == 1 { "" } else { "s" }
        );
        text.push_str(&notes);
        spans.push(base(&notes));
    }

    // The trailing gap separates the banner from the next row.
    text.push(' ');
    spans.push(base(" "));

    (text, spans)
}

/// Plain text of a file banner.
#[must_use]
pub fn file_header_text(file: &OutputFile, spec: &FileHeaderSpec<'_>) -> String {
    walk(file, spec, None).0
}

/// The canonical banner: text, styled runs, and the surface for `tier`.
#[must_use]
pub fn file_header_banner(
    file: &OutputFile,
    spec: &FileHeaderSpec<'_>,
    theme: &DiffuseTheme,
    tier: Cursor,
) -> FileHeaderBanner {
    file_header_banner_for_focus(file, spec, theme, FocusCategory::Cursor, tier)
}

/// The canonical banner: text, styled runs, and the surface for `(category,
/// tier)`.
#[must_use]
pub fn file_header_banner_for_focus(
    file: &OutputFile,
    spec: &FileHeaderSpec<'_>,
    theme: &DiffuseTheme,
    category: FocusCategory,
    tier: Cursor,
) -> FileHeaderBanner {
    let (text, mut spans) = walk(file, spec, Some(&theme.palette.ui));
    // A text-only walk leaves the count runs unexpanded; rebuild nothing here
    // because the palette path above always expands them.
    spans.shrink_to_fit();
    FileHeaderBanner {
        surface: theme.palette.tier_for(category, tier).file_header,
        text,
        spans,
    }
}

/// Format a file's header bar into an output buffer. Mirrors the TUI banner
/// exactly: same indicator, badge, path, counts, and status parens.
pub fn write_file_header_bar<W: Write>(
    out: &mut W,
    file: &OutputFile,
    badge: Option<Badge>,
    theme: &DiffuseTheme,
) -> fmt::Result {
    write_file_header_bar_with_width(out, file, badge, theme, None)
}

/// Format a file's header bar into an output buffer, extending the banner
/// across `width` with the same ruler fill the TUI uses.
pub fn write_file_header_bar_with_width<W: Write>(
    out: &mut W,
    file: &OutputFile,
    badge: Option<Badge>,
    theme: &DiffuseTheme,
    width: Option<usize>,
) -> fmt::Result {
    write_file_header_bar_with_split(out, file, badge, theme, width, false)
}

/// Format a file's header bar into an output buffer, duplicating the header in
/// both panes when `side_by_side` is true and the banner fits in both panes.
pub fn write_file_header_bar_with_split<W: Write>(
    out: &mut W,
    file: &OutputFile,
    badge: Option<Badge>,
    theme: &DiffuseTheme,
    width: Option<usize>,
    side_by_side: bool,
) -> fmt::Result {
    let spec = FileHeaderSpec {
        badge,
        is_collapsed: false,
        common_prefix: None,
    };
    let banner = file_header_banner(file, &spec, theme, Cursor::Rest);
    let surface = banner.surface;
    let bg_code = surface.bg.bg_code();
    let base_fg = surface.fg.fg_code();
    // Style decisions live in `banner_spans`; the role machine below only
    // preserves the exact open/close skeleton (bold base runs emit bare
    // text, path runs drop bold around their color, count runs keep the
    // redundant bold set before their color).
    let styled = banner_spans(&banner, &[]);

    let write_banner_runs = |bar: &mut String| -> fmt::Result {
        for (span, styled_span) in banner.spans.iter().zip(&styled) {
            let fg_code = styled_span
                .fg
                .map(|color| color.fg_code())
                .unwrap_or_default();
            match span.role {
                HeaderRole::Base => bar.push_str(&styled_span.text),
                HeaderRole::Path => write!(
                    bar,
                    "\x1b[22m{fg_code}{}\x1b[39m\x1b[1m{base_fg}",
                    styled_span.text
                )?,
                HeaderRole::Count(_) => {
                    write!(bar, "\x1b[1m{fg_code}{}\x1b[39m{base_fg}", styled_span.text)?;
                }
            }
        }
        Ok(())
    };

    let mut bar = String::with_capacity(banner.text.len() * 2 + 128);
    write!(bar, "{bg_code}\x1b[1m{base_fg}")?;

    let header_w = display_width(&banner.text);
    if side_by_side
        && let Some(width) = width
        && let Some((left_w, right_w)) = crate::row::split_header_pane_widths(width, header_w)
    {
        write_banner_runs(&mut bar)?;
        if left_w > header_w {
            bar.push_str(&"━".repeat(left_w - header_w));
        }
        let divider_fg = crate::row::split_divider_span(theme, None)
            .fg
            .map(|c| c.fg_code())
            .unwrap_or_default();
        write!(bar, "\x1b[22m{divider_fg}│\x1b[1m{base_fg}")?;
        write_banner_runs(&mut bar)?;
        if right_w > header_w {
            bar.push_str(&"━".repeat(right_w - header_w));
        }
    } else {
        write_banner_runs(&mut bar)?;
        if let Some(width) = width
            && width > 0
        {
            let visible = display_width(strip_ansi(&bar));
            if visible < width {
                bar.push_str(&"━".repeat(width - visible));
            }
        }
    }

    writeln!(bar, "{SGR_RESET}")?;
    out.write_str(&bar)
}

/// Return the two traditional raw unified-diff header lines: `--- {old_side}`
/// and `+++ {new_side}`.
///
/// Paths carry git's `a/`/`b/` prefixes with `/dev/null` on the missing
/// side of added, untracked, and deleted files; renames read the old path
/// on the minus side.
#[must_use]
pub fn raw_file_header_lines(file: &OutputFile) -> (String, String) {
    let old_side = match file.status {
        FileStatus::Added | FileStatus::Untracked => "/dev/null".to_string(),
        _ => format!(
            "a/{}",
            crate::core::parse::path_display(file.old_path.as_deref().unwrap_or(&file.path))
        ),
    };
    let new_side = match file.status {
        FileStatus::Deleted => "/dev/null".to_string(),
        _ => format!("b/{}", crate::core::parse::path_display(&file.path)),
    };
    (format!("--- {old_side}"), format!("+++ {new_side}"))
}

/// Format a file's raw-mode header: traditional unified-diff `---`/`+++`
/// lines, each riding whole-line in the file header foreground (file header
/// yellow). Paths carry git's `a/`/`b/` prefixes with `/dev/null` on the
/// missing side of added, untracked, and deleted files; renames read the
/// old path on the minus side. No badge, counts, or ruler fill: traditional
/// headers carry no metadata, and only the foreground state is touched, so
/// each line closes with a foreground reset.
pub fn write_raw_file_header<W: Write>(
    out: &mut W,
    file: &OutputFile,
    theme: &DiffuseTheme,
) -> fmt::Result {
    let header_fg = theme.palette[Cursor::Rest].file_header.fg;
    let (line1, line2) = raw_file_header_lines(file);
    writeln!(out, "{}{line1}{FG_RESET}", header_fg.fg_code())?;
    writeln!(out, "{}{line2}{FG_RESET}", header_fg.fg_code())
}

/// Styling applied to one changed side inside a `{old => new}` rename segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenameStyle {
    /// `<old>` side inside `{old => new}`, rendered italic with
    /// strikethrough.
    Old,
    /// `<new>` side inside `{old => new}`, rendered bold.
    New,
}

/// One styled visual-column range inside a file banner's rename path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenameStyleRange {
    pub start: usize,
    pub end: usize,
    pub style: RenameStyle,
}

/// Compute sorted, non-overlapping visual-column ranges styling `<old>` italic
/// with strikethrough and `<new>` bold inside every `{old => new}` segment of
/// `banner`'s path.
#[must_use]
pub fn rename_style_ranges(
    file: &OutputFile,
    banner: &FileHeaderBanner,
    common_prefix: Option<&Path>,
) -> Vec<RenameStyleRange> {
    use crate::core::wire::{RenamePart, diff_rename_path};

    let Some(old_path) = file.old_path.as_deref() else {
        return Vec::new();
    };
    if old_path == file.path {
        return Vec::new();
    }

    let (old, new) = match common_prefix {
        Some(prefix) => (
            old_path.strip_prefix(prefix).unwrap_or(old_path),
            file.path.strip_prefix(prefix).unwrap_or(&file.path),
        ),
        None => (old_path, file.path.as_path()),
    };

    let Some(parts) = diff_rename_path(old, new) else {
        return Vec::new();
    };

    // Path starts after the leading ruler, optional collapse caret, and badge.
    let mut col: usize = banner
        .spans
        .iter()
        .take_while(|s| s.role != HeaderRole::Path)
        .map(|s| display_width(&s.text))
        .sum();
    let mut ranges = Vec::new();
    for part in parts {
        match part {
            RenamePart::Common(text) => {
                col += display_width(&text);
            }
            RenamePart::Changed { old, new } => {
                // `{old => new}`
                col += 1;
                let old_w = display_width(&old);
                if old_w > 0 {
                    ranges.push(RenameStyleRange {
                        start: col,
                        end: col + old_w,
                        style: RenameStyle::Old,
                    });
                }
                col += old_w + 4;
                let new_w = display_width(&new);
                if new_w > 0 {
                    ranges.push(RenameStyleRange {
                        start: col,
                        end: col + new_w,
                        style: RenameStyle::New,
                    });
                }
                col += new_w + 1;
            }
        }
    }
    ranges
}

/// Project a canonical [`FileHeaderBanner`] onto ordered [`StyledSpan`]s:
/// the span-native twin of the ANSI banner serializer in
/// [`write_file_header_bar_with_width`]. Base runs render bold in the
/// surface foreground, path runs in the path color without bold, and count
/// runs bold in their bucket color; every span rides on the banner surface
/// background. `rename_ranges` overlays `<old>` with italic strikethrough and
/// `<new>` with bold inside `{old => new}` segments, keeping the banner's path
/// color and preserving each overlapped span's other flags.
#[must_use]
pub fn banner_spans(
    banner: &FileHeaderBanner,
    rename_ranges: &[RenameStyleRange],
) -> Vec<StyledSpan> {
    let bg = Some(banner.surface.bg);
    let mut spans = Vec::with_capacity(banner.spans.len());
    for span in &banner.spans {
        let styled = match span.role {
            HeaderRole::Base => {
                StyledSpan::styled(span.text.clone(), Some(banner.surface.fg), bg).with_bold(true)
            }
            HeaderRole::Path => {
                StyledSpan::styled(span.text.clone(), Some(banner.surface.fg_or_path()), bg)
            }
            HeaderRole::Count(color) => {
                StyledSpan::styled(span.text.clone(), Some(color), bg).with_bold(true)
            }
        };
        spans.push(styled);
    }
    if !rename_ranges.is_empty() {
        spans = apply_rename_ranges(spans, rename_ranges);
    }
    spans
}

/// Overlay sorted, non-overlapping rename style ranges onto `spans`, splitting
/// overlapped spans and preserving their other flags.
fn apply_rename_ranges(spans: Vec<StyledSpan>, ranges: &[RenameStyleRange]) -> Vec<StyledSpan> {
    let mut out = Vec::with_capacity(spans.len() + ranges.len() * 2);
    let mut col = 0usize;
    let mut r_idx = 0usize;
    for span in spans {
        let span_width: usize = if is_printable_ascii(&span.text) {
            span.text.len()
        } else {
            span.text.graphemes(true).map(grapheme_width).sum()
        };
        let span_start = col;
        let span_end = col + span_width;
        col = span_end;

        while r_idx < ranges.len() && ranges[r_idx].end <= span_start {
            r_idx += 1;
        }
        if r_idx >= ranges.len() || ranges[r_idx].start >= span_end || span.text.is_empty() {
            out.push(span);
            continue;
        }

        let mut cursor = span_start;
        while r_idx < ranges.len() && ranges[r_idx].start < span_end {
            let range = ranges[r_idx];
            let low = range.start.max(cursor);
            let high = range.end.min(span_end);
            if low > cursor {
                out.extend(slice_spans(
                    std::slice::from_ref(&span),
                    cursor - span_start,
                    low - cursor,
                ));
            }
            if high > low {
                let mut pieces =
                    slice_spans(std::slice::from_ref(&span), low - span_start, high - low);
                for piece in &mut pieces {
                    match range.style {
                        RenameStyle::Old => {
                            piece.italic = true;
                            piece.strikethrough = true;
                        }
                        RenameStyle::New => piece.bold = true,
                    }
                }
                out.extend(pieces);
            }
            cursor = high;
            if range.end <= span_end {
                r_idx += 1;
            } else {
                break;
            }
        }
        if cursor < span_end {
            out.extend(slice_spans(
                std::slice::from_ref(&span),
                cursor - span_start,
                span_end - cursor,
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests;
