use super::{counts::format_counts_spans, text::truncate_pad};
use crate::{
    core::counts::FileCounts,
    render::{DiffuseTheme, UiPalette, width::display_width},
};
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};

/// File count badge in the primary header bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderFileCount {
    /// Exact count of reviewed files (e.g. `4 files` or `1 file`).
    Exact(usize),
    /// Count is unknown while streaming the diff (`? files`).
    Streaming,
    /// Count badge is omitted (e.g. empty diff or dropped on narrow screens).
    None,
}

impl HeaderFileCount {
    /// Whether any file count badge is presented.
    #[must_use]
    pub fn is_some(&self) -> bool {
        !matches!(self, Self::None)
    }

    /// Format the badge text (e.g. `" 4 files"`, `" 1 file"`, `" ? files"`), or
    /// `None` if omitted.
    #[must_use]
    pub fn badge_text(&self) -> Option<String> {
        match *self {
            Self::Exact(n) => Some(format!(" {n} {}", if n == 1 { "file" } else { "files" })),
            Self::Streaming => Some(" ? files".to_string()),
            Self::None => None,
        }
    }
}

impl From<usize> for HeaderFileCount {
    fn from(n: usize) -> Self {
        Self::Exact(n)
    }
}

impl From<Option<usize>> for HeaderFileCount {
    fn from(opt: Option<usize>) -> Self {
        match opt {
            Some(n) => Self::Exact(n),
            None => Self::None,
        }
    }
}

/// Render the review header bar as a styled Ratatui [`Line`] with theme
/// support: repo name, branch/commit-range glyph, the number of reviewed
/// files, and global counts.
#[allow(clippy::too_many_arguments)]
pub fn header_bar_line(
    repo: &str,
    theme: &DiffuseTheme,
    global_counts: Option<FileCounts>,
    branch: Option<&str>,
    commit_range: Option<&str>,
    is_staged: bool,
    total_files: impl Into<HeaderFileCount>,
    width: usize,
) -> Line<'static> {
    let file_count = total_files.into();
    let mut spans = header_bar_spans(
        repo,
        theme,
        global_counts,
        branch,
        commit_range,
        is_staged,
        file_count,
    );
    // The change counts say more than the file count, so the file count is what
    // gives way first when the bar cannot hold the whole header.
    if file_count.is_some() && spans_width(&spans) > width {
        spans = header_bar_spans(
            repo,
            theme,
            global_counts,
            branch,
            commit_range,
            is_staged,
            HeaderFileCount::None,
        );
    }
    let bg = crate::view::to_color(theme.palette.ui.header_bar_bg);
    Line::from(spans).style(Style::default().bg(bg))
}

/// Visible width of a span sequence in terminal cells.
fn spans_width(spans: &[Span<'_>]) -> usize {
    spans.iter().map(|span| display_width(&span.content)).sum()
}

/// Build the header bar spans: repo name, branch/commit-range glyph, the
/// reviewed file count, and global change counts.
fn header_bar_spans(
    repo: &str,
    theme: &DiffuseTheme,
    global_counts: Option<FileCounts>,
    branch: Option<&str>,
    commit_range: Option<&str>,
    is_staged: bool,
    file_count: HeaderFileCount,
) -> Vec<Span<'static>> {
    let mut spans = vec![
        Span::raw(" "),
        Span::styled(
            repo.to_string(),
            Style::default()
                .fg(crate::view::to_color(theme.palette.ui.header_repo))
                .add_modifier(Modifier::BOLD),
        ),
    ];

    if let Some(range) = commit_range
        && !range.is_empty()
    {
        spans.push(Span::styled(
            " \u{2387}",
            Style::default().fg(crate::view::to_color(theme.palette.ui.header_dim)),
        ));
        spans.push(Span::styled(
            range.to_string(),
            Style::default()
                .fg(crate::view::to_color(theme.palette.ui.header_branch))
                .add_modifier(Modifier::BOLD),
        ));
        if is_staged {
            push_staged_badge(&mut spans, theme, true);
        }
    } else if let Some(b) = branch.filter(|b| !b.is_empty()) {
        spans.push(Span::styled(
            " \u{2387}",
            Style::default().fg(crate::view::to_color(theme.palette.ui.header_dim)),
        ));
        spans.push(Span::styled(
            b.to_string(),
            Style::default()
                .fg(crate::view::to_color(theme.palette.ui.header_branch))
                .add_modifier(Modifier::BOLD),
        ));
        if is_staged {
            push_staged_badge(&mut spans, theme, true);
        }
    } else if is_staged {
        spans.push(Span::styled(
            " \u{2387}",
            Style::default().fg(crate::view::to_color(theme.palette.ui.header_dim)),
        ));
        push_staged_badge(&mut spans, theme, false);
    }

    if let Some(text) = file_count.badge_text() {
        spans.push(Span::styled(
            text,
            Style::default().fg(crate::view::to_color(theme.palette.ui.header_dim)),
        ));
    }

    if let Some(ref gc) = global_counts
        && !gc.is_empty()
    {
        // No dot separator: the branch glyph (or repo name) already
        // separates the global counts.
        spans.push(Span::raw(" "));
        spans.extend(format_counts_spans(gc, &theme.palette.ui));
    }

    spans
}

fn push_staged_badge(spans: &mut Vec<Span<'static>>, theme: &DiffuseTheme, leading_space: bool) {
    spans.push(Span::styled(
        if leading_space { " (" } else { "(" },
        Style::default().fg(crate::view::to_color(theme.palette.ui.header_dim)),
    ));
    spans.push(Span::styled(
        "staged",
        Style::default()
            .fg(crate::view::to_color(theme.palette.ui.header_staged))
            .add_modifier(Modifier::BOLD),
    ));
    spans.push(Span::styled(
        ")",
        Style::default().fg(crate::view::to_color(theme.palette.ui.header_dim)),
    ));
}

/// Active bottom-ribbon mode selecting which shortcut legend to display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RibbonMode {
    /// Standard diff review mode.
    Normal,
    /// Hunk/file git mutation mode (`H`).
    HunkEdit,
    /// Interactive search prompt active in the 2nd status bar (`/` or `?`).
    SearchPrompt,
    /// Find next/prev keyboard overlay after confirming a search (`Enter`).
    SearchOverlay,
}

/// Render the bottom navigation key-bindings ribbon as a styled Ratatui
/// [`Line`] in normal review mode.
pub fn bottom_ribbon_line(width: usize, ui: &UiPalette) -> Line<'static> {
    bottom_ribbon_line_for(width, ui, RibbonMode::Normal)
}

/// Render the bottom navigation key-bindings ribbon as a styled Ratatui
/// [`Line`], switching to hunk-editing hints when `hunk_edit` is active.
pub fn bottom_ribbon_line_for_mode(width: usize, ui: &UiPalette, hunk_edit: bool) -> Line<'static> {
    let mode = if hunk_edit {
        RibbonMode::HunkEdit
    } else {
        RibbonMode::Normal
    };
    bottom_ribbon_line_for(width, ui, mode)
}

/// Render the bottom navigation key-bindings ribbon for the given
/// [`RibbonMode`].
pub fn bottom_ribbon_line_for(width: usize, ui: &UiPalette, mode: RibbonMode) -> Line<'static> {
    let bg = crate::view::to_color(ui.bg_base);
    let raw = match mode {
        RibbonMode::HunkEdit => {
            " [H/Esc]exit [s]tage [u]nstage [U]unstage file [x]discard [X]discard file [t]staged [j/k]hunk [n/p]file"
        }
        RibbonMode::SearchPrompt => " [Enter]confirm [Esc]cancel [Backspace]delete [Ctrl+u]clear",
        RibbonMode::SearchOverlay => " [Esc]exit [n/p]match [/]fwd [?]back [j/k]hunk",
        RibbonMode::Normal => {
            " [h]help [q]uit [:]cmd [j/k]hunk [n/p]file [/]find [m]note [Enter]toggle [v]select [o]edit [t]staged [T]theme"
        }
    };
    let ribbon_text = truncate_pad(raw, width);

    Line::from(Span::styled(
        ribbon_text,
        Style::default().fg(crate::view::to_color(ui.ribbon_text)),
    ))
    .style(Style::default().bg(bg))
}

#[cfg(test)]
mod tests {
    use ratatui::style::{Color, Modifier};

    use super::*;
    use crate::{core::counts::FileCounts, render::DiffuseTheme};

    #[test]
    fn test_header_bar_none_file_no_diffs() {
        let line = header_bar_line(
            "my_repo",
            &DiffuseTheme::dark(),
            None,
            None,
            None,
            false,
            None,
            usize::MAX,
        );
        assert!(line.to_string().contains("my_repo"));
        assert!(
            !line.to_string().contains("crates/"),
            "header line must not contain the prefix"
        );

        let plain_line = header_bar_line(
            "my_repo",
            &DiffuseTheme::dark(),
            None,
            None,
            None,
            false,
            None,
            usize::MAX,
        );
        assert!(plain_line.to_string().contains("my_repo"));
    }

    #[test]
    fn test_header_bar_shows_branch_indicator() {
        // Ratatui header with branch — verify spans contain branch
        let line = header_bar_line(
            "diffuse",
            &DiffuseTheme::dark(),
            None,
            Some("main"),
            None,
            false,
            None,
            usize::MAX,
        );
        let text = line.to_string();
        assert!(
            text.contains("\u{2387}"),
            "header line must show branch glyph"
        );
        assert!(text.contains("main"), "header line must show branch name");

        // Verify the branch spans are styled correctly
        let branch_span = line
            .spans
            .iter()
            .find(|s| s.content == "main")
            .expect("must have branch span");
        assert_eq!(branch_span.style.fg, Some(Color::Indexed(231)));
        assert!(branch_span.style.add_modifier.contains(Modifier::BOLD));

        // The branch glyph span must directly precede the branch name with no
        // dot separator span in between.
        let glyph_idx = line
            .spans
            .iter()
            .position(|s| s.content == " \u{2387}")
            .expect("must have branch glyph span");
        assert!(
            line.spans[..glyph_idx]
                .iter()
                .all(|s| !s.content.contains('\u{00b7}')),
            "TUI header must not place a dot between repo name and branch glyph"
        );
        assert_eq!(
            line.spans[glyph_idx + 1].content,
            "main",
            "branch glyph span must directly precede the branch name span"
        );

        // Commit range shows the same branch glyph in header
        let line_range = header_bar_line(
            "diffuse",
            &DiffuseTheme::dark(),
            None,
            None,
            Some("v1.0..v2.0"),
            false,
            None,
            usize::MAX,
        );
        assert!(line_range.to_string().contains("v1.0..v2.0"));
        assert!(line_range.to_string().contains("\u{2387}"));
    }

    #[test]
    fn test_header_bar_shows_staged_indicator() {
        // When is_staged is true, the header must show `(staged)` after the
        // branch. Ratatui line with is_staged
        let line = header_bar_line(
            "diffuse",
            &DiffuseTheme::dark(),
            None,
            Some("work"),
            None,
            true,
            None,
            usize::MAX,
        );
        let text = line.to_string();
        assert!(text.contains("work"), "Ratatui line must show branch name");
        assert!(
            text.contains("(staged)"),
            "Ratatui line must show (staged) indicator"
        );

        // Verify staged span styling: "staged" span has Color 120 (green) +
        // bold
        let staged_span = line
            .spans
            .iter()
            .find(|s| s.content == "staged")
            .expect("must have staged span");
        assert_eq!(staged_span.style.fg, Some(Color::Indexed(120)));
        assert!(staged_span.style.add_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn test_header_bar_shows_staged_indicator_on_ref_range() {
        let line = header_bar_line(
            "diffuse",
            &DiffuseTheme::dark(),
            None,
            Some("work"),
            Some("HEAD~1.."),
            true,
            None,
            usize::MAX,
        );
        let text = line.to_string();
        assert!(
            text.contains("HEAD~1.. (staged)"),
            "header must display staged badge alongside base ref range, got: {text}"
        );
        let staged_span = line
            .spans
            .iter()
            .find(|s| s.content == "staged")
            .expect("must have staged span");
        assert_eq!(staged_span.style.fg, Some(Color::Indexed(120)));
        assert!(staged_span.style.add_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn test_top_header_drops_file_section_and_counts_dot() {
        let global = FileCounts {
            adds: 15,
            dels: 7,
            mods: 6,
            movs: 0,
            notes: 2,
            ..Default::default()
        };
        // Ratatui header renders the exact compact form.
        let line = header_bar_line(
            "diffuse",
            &DiffuseTheme::dark(),
            Some(global),
            Some("main"),
            None,
            false,
            None,
            usize::MAX,
        );
        assert_eq!(
            line.to_string(),
            " diffuse \u{2387}main −7 +15 ~6 💬2",
            "unexpected top header text"
        );
    }

    #[test]
    fn test_header_bar_carries_the_file_count() {
        let theme = DiffuseTheme::dark();
        let counts = FileCounts {
            adds: 10,
            mods: 73,
            ..Default::default()
        };

        let line = header_bar_line(
            "diffuse",
            &theme,
            Some(counts),
            Some("work"),
            None,
            false,
            Some(11),
            usize::MAX,
        )
        .to_string();
        let branch_at = line.find("work").expect("header must carry the branch");
        let files_at = line
            .find("11 files")
            .expect("header must carry the file count");
        let counts_at = line
            .find("+10")
            .expect("header must carry the change counts");
        assert!(
            branch_at < files_at && files_at < counts_at,
            "the file count sits between the branch and the counts: {line}"
        );

        let singular = header_bar_line(
            "diffuse",
            &theme,
            None,
            Some("work"),
            None,
            false,
            Some(1),
            usize::MAX,
        )
        .to_string();
        assert!(
            singular.contains("1 file"),
            "one file is singular: {singular}"
        );
        assert!(
            !singular.contains("1 files"),
            "no plural for one file: {singular}"
        );

        let unknown = header_bar_line(
            "diffuse",
            &theme,
            None,
            Some("work"),
            None,
            false,
            None,
            usize::MAX,
        )
        .to_string();
        assert!(
            !unknown.contains("file"),
            "an unknown count is omitted: {unknown}"
        );

        let streaming = header_bar_line(
            "diffuse",
            &theme,
            None,
            Some("work"),
            None,
            false,
            HeaderFileCount::Streaming,
            usize::MAX,
        )
        .to_string();
        assert!(
            streaming.contains("? files"),
            "streaming renders '? files': {streaming}"
        );
    }

    #[test]
    fn test_header_file_count_from_conversions() {
        assert_eq!(HeaderFileCount::from(5), HeaderFileCount::Exact(5));
        assert_eq!(HeaderFileCount::from(Some(3)), HeaderFileCount::Exact(3));
        assert_eq!(HeaderFileCount::from(None), HeaderFileCount::None);
        assert!(HeaderFileCount::Exact(5).is_some());
        assert!(HeaderFileCount::Streaming.is_some());
        assert!(!HeaderFileCount::None.is_some());
        assert_eq!(
            HeaderFileCount::Exact(1).badge_text(),
            Some(" 1 file".to_string())
        );
        assert_eq!(
            HeaderFileCount::Exact(4).badge_text(),
            Some(" 4 files".to_string())
        );
        assert_eq!(
            HeaderFileCount::Streaming.badge_text(),
            Some(" ? files".to_string())
        );
        assert_eq!(HeaderFileCount::None.badge_text(), None);
    }

    #[test]
    fn test_header_bar_drops_the_file_count_before_the_change_counts() {
        let theme = DiffuseTheme::dark();
        let counts = FileCounts {
            adds: 10,
            mods: 73,
            ..Default::default()
        };

        let wide = header_bar_line(
            "diffuse",
            &theme,
            Some(counts),
            Some("work"),
            None,
            false,
            Some(11),
            80,
        )
        .to_string();
        assert!(
            wide.contains("11 files"),
            "a wide header keeps the file count: {wide}"
        );
        assert!(
            wide.contains("+10") && wide.contains("~73"),
            "a wide header keeps the change counts: {wide}"
        );

        let narrow = header_bar_line(
            "diffuse",
            &theme,
            Some(counts),
            Some("work"),
            None,
            false,
            Some(11),
            25,
        )
        .to_string();
        assert!(
            !narrow.contains("11 files"),
            "a narrow header drops the file count: {narrow}"
        );
        assert!(
            narrow.contains("+10") && narrow.contains("~73"),
            "a narrow header keeps the change counts: {narrow}"
        );
    }
}
