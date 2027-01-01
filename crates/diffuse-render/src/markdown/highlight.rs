use crate::theme::DiffuseTheme;
use diffuse_syntax::color::TokenColor;

/// Write a single line of Markdown text into an output buffer with syntax
/// highlighting using the specified language profile (or the standard Markdown
/// profile) and theme.
pub fn write_markdown_line_highlighted<W: std::fmt::Write>(
    out: &mut W,
    line: &str,
    colorize: bool,
    theme: &DiffuseTheme,
    row_profile: Option<&crate::syntax::profile::LangProfile>,
    next_line: Option<&str>,
) -> std::fmt::Result {
    if colorize {
        let mut tokens = Vec::new();
        crate::syntax::classifier::for_each_line_classified_token_with_next(
            line,
            next_line,
            row_profile,
            None,
            |t| tokens.push(t),
        );
        if !tokens.is_empty() {
            for tok in tokens {
                theme.write_token(tok.color, tok.text, "ctx", None, tok.sgr, out);
            }
            out.write_str("\x1b[0m")?;
        } else if !line.is_empty() {
            theme.write_token(TokenColor::Default, line, "ctx", None, None, out);
            out.write_str("\x1b[0m")?;
        }
    } else {
        out.write_str(line)?;
    }
    Ok(())
}

/// Renders multiline Markdown text line-by-line using the nondestructive
/// Markdown syntax highlighter and the "md" language profile, preserving all
/// source characters, indentation, and formatting.
pub fn render_markdown_lines(
    text: &str,
    theme: &DiffuseTheme,
    colorize: bool,
    prefix: &str,
) -> Vec<String> {
    render_markdown_lines_with_width(text, theme, colorize, prefix, 0)
}

/// Renders multiline Markdown text line-by-line using the nondestructive
/// Markdown syntax highlighter and the "md" language profile, with line
/// wrapping at the specified width and prefix padding on all continuation
/// lines. When width is 0, lines are not wrapped.
pub fn render_markdown_lines_with_width(
    text: &str,
    theme: &DiffuseTheme,
    colorize: bool,
    prefix: &str,
    width: usize,
) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::with_capacity(lines.len());
    let md_profile = crate::syntax::registry::lang_profile("md");
    let mut active_fence_profile: Option<&crate::syntax::profile::LangProfile> = None;
    let mut fence_block_state = crate::syntax::profile::BlockCommentState::default();
    let prefix_w = crate::width::display_width(prefix);

    for (i, line) in lines.iter().enumerate() {
        let next_line = lines.get(i + 1).copied();
        let trimmed = line.trim();
        let is_fence_line = trimmed.starts_with("```") || trimmed.starts_with("~~~");
        let (row_profile, close_fence_after, in_fence) = if is_fence_line {
            let tag = trimmed.trim_start_matches(['`', '~']).trim();
            fence_block_state = crate::syntax::profile::BlockCommentState::default();
            if !tag.is_empty() {
                active_fence_profile = crate::syntax::registry::lang_profile(tag);
                (md_profile, false, false)
            } else if active_fence_profile.is_some() {
                (md_profile, true, false)
            } else {
                active_fence_profile = None;
                (md_profile, false, false)
            }
        } else if let Some(fence_prof) = active_fence_profile {
            (Some(fence_prof), false, true)
        } else {
            (md_profile, false, false)
        };

        let mut tokens = Vec::new();
        let line_state = if in_fence {
            fence_block_state
        } else {
            crate::syntax::profile::BlockCommentState::default()
        };
        crate::syntax::classifier::for_each_line_classified_token_with_context(
            line,
            next_line,
            row_profile,
            None,
            line_state,
            |t| tokens.push(t),
        );
        if in_fence && let Some(fence_prof) = active_fence_profile {
            fence_block_state = fence_prof.advance_block_comment_state(line, fence_block_state);
        }
        let runs: Vec<crate::core::wire::OutputRun> = tokens
            .into_iter()
            .map(|t| crate::core::wire::OutputRun {
                kind: crate::core::merge::RunKind::Ctx,
                color: t.color,
                sgr: t.sgr,
                text: crate::core::wire::CompactString::new(t.text),
            })
            .collect();

        let exp_line = crate::row::expand_tabs(line, 4);
        let line_len = crate::width::display_width(&exp_line);

        let (seg_count, text_cols) = match width {
            w if w > prefix_w => {
                let cols = w - prefix_w;
                let count = if line_len == 0 {
                    1
                } else {
                    line_len.div_ceil(cols)
                };
                (count, cols)
            }
            _ => (1, usize::MAX),
        };

        for s_idx in 0..seg_count {
            let seg_start = s_idx * text_cols;
            let seg_end = seg_start.saturating_add(text_cols);
            let mut line_buf = String::with_capacity(prefix.len() + text_cols.min(line_len) + 32);
            let _ = crate::row::write_note_segment(
                &mut line_buf,
                line,
                &runs,
                seg_start,
                seg_end,
                prefix,
                colorize,
                theme,
            );
            if colorize && !line.is_empty() {
                line_buf.push_str("\x1b[0m");
            }
            out.push(line_buf);
        }

        if close_fence_after {
            active_fence_profile = None;
        }
    }

    out
}

/// Renders multiline Markdown text into a single String using the
/// nondestructive Markdown syntax highlighter and the "md" language profile.
pub fn render_markdown_text(
    text: &str,
    theme: &DiffuseTheme,
    colorize: bool,
    prefix: &str,
) -> String {
    render_markdown_text_with_width(text, theme, colorize, prefix, 0)
}

/// Renders multiline Markdown text into a single String using the
/// nondestructive Markdown syntax highlighter and the "md" language profile,
/// with wrapping at the specified width and prefix padding on all continuation
/// lines.
pub fn render_markdown_text_with_width(
    text: &str,
    theme: &DiffuseTheme,
    colorize: bool,
    prefix: &str,
    width: usize,
) -> String {
    let lines = render_markdown_lines_with_width(text, theme, colorize, prefix, width);
    if lines.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(text.len() + lines.len() * (prefix.len() + 32));
    for line in lines {
        out.push_str(&line);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use diffuse_syntax::color::TokenColor;

    use super::*;
    use crate::{Cursor, DiffKind, DiffuseTheme, ansi::ColorExt};

    #[test]
    fn test_render_markdown_lines_uncolorized_preserves_text_with_prefix() {
        let md = "# Title\n\nSome **bold** and `code` text.\n- item 1\n- item 2";
        let theme = DiffuseTheme::dark();
        let lines = render_markdown_lines(md, &theme, false, "  ");
        assert_eq!(
            lines,
            vec![
                "  # Title",
                "  ",
                "  Some **bold** and `code` text.",
                "  - item 1",
                "  - item 2",
            ]
        );

        let text = render_markdown_text(md, &theme, false, "  ");
        assert_eq!(
            text,
            "  # Title\n  \n  Some **bold** and `code` text.\n  - item 1\n  - item 2\n"
        );
    }

    #[test]
    fn test_render_markdown_lines_colorized_applies_markdown_highlighting_and_fences() {
        let md = "### Header\nParagraph with **bold** and `inline`.\n```rust\nlet mut x = 42;\n```\nAfter fence";
        let theme = DiffuseTheme::dark();
        let lines = render_markdown_lines(md, &theme, true, "  ");
        assert_eq!(lines.len(), 6);

        // Line 0: Header - starts with indent, contains ANSI bold and Delimiter
        // color, ends with SGR reset
        assert!(lines[0].starts_with("  "));
        assert!(lines[0].ends_with("\x1b[0m"));
        assert!(lines[0].contains("Header"));

        // Line 1: Bold and inline code
        assert!(lines[1].starts_with("  "));
        assert!(lines[1].contains("**"));
        assert!(lines[1].contains("bold"));
        assert!(lines[1].contains("`"));
        assert!(lines[1].contains("inline"));

        // Line 2: Fence opening
        assert!(lines[2].contains("```rust"));

        // Line 3: Fenced Rust line - 'let' and 'mut' must receive keyword
        // coloring
        assert!(lines[3].contains("let"));
        assert!(lines[3].contains("mut"));
        assert!(lines[3].contains("42"));
        // Keyword color for Rust in default theme is non-empty
        let kw_color = theme.palette[Cursor::Rest][DiffKind::Ctx]
            .syntax
            .token_color(TokenColor::Keyword)
            .unwrap();
        let kw_ansi = kw_color.fg_code();
        assert!(
            lines[3].contains(&kw_ansi),
            "fenced rust code must receive keyword styling"
        );

        // Line 4: Fence closing
        assert!(lines[4].contains("```"));

        // Line 5: After fence
        assert!(lines[5].contains("After fence"));
    }

    #[test]
    fn test_render_markdown_lines_table_formatting() {
        let md = "| Col A | Col B |\n|---|---|\n| 1 | 2 |";
        let theme = DiffuseTheme::dark();
        let lines = render_markdown_lines(md, &theme, true, "");
        assert_eq!(lines.len(), 3);
        let head_color = theme.palette[Cursor::Rest][DiffKind::Ctx]
            .syntax
            .token_color(TokenColor::TableHeader)
            .unwrap();
        let head_ansi = head_color.fg_code();
        assert!(
            lines[0].contains(&head_ansi),
            "table header row must be highlighted as TableHeader"
        );
    }

    #[test]
    fn test_render_markdown_lines_empty_and_blank() {
        let theme = DiffuseTheme::dark();
        assert!(render_markdown_lines("", &theme, false, "  ").is_empty());
        assert!(render_markdown_lines("", &theme, true, "  ").is_empty());
        assert_eq!(render_markdown_text("", &theme, false, "  "), "");
        assert_eq!(render_markdown_text("", &theme, true, "  "), "");
    }

    #[test]
    fn test_render_markdown_lines_wrapping_adds_padding_to_wrapped_lines() {
        let md = "This is a long line of markdown that will wrap into multiple visual lines when wrapped at 40 columns.";
        let theme = DiffuseTheme::dark();
        let lines = render_markdown_lines_with_width(md, &theme, false, "  ", 40);
        assert!(lines.len() >= 2, "must wrap into at least 2 lines");
        for line in &lines {
            assert!(
                line.starts_with("  "),
                "every wrapped line must have 2-space padding: {line:?}"
            );
            assert!(
                crate::width::display_width(line) <= 40,
                "wrapped line must not exceed 40 columns: {line:?}"
            );
        }

        let color_lines = render_markdown_lines_with_width(md, &theme, true, "  ", 40);
        assert_eq!(color_lines.len(), lines.len());
        for line in &color_lines {
            assert!(
                line.starts_with("  "),
                "every wrapped colorized line must have 2-space padding: {line:?}"
            );
            assert!(line.ends_with("\x1b[0m"));
        }
    }

    #[test]
    fn test_render_markdown_lines_fenced_js_multiline_block_comment() {
        let md = "```js\n/**\n * doc body\n * @param {number} x\n */\nconst x = 1;\n```";
        let theme = DiffuseTheme::dark();
        let lines = render_markdown_lines(md, &theme, true, "");
        assert_eq!(lines.len(), 7);

        let com_ansi = theme.palette[Cursor::Rest][DiffKind::Ctx]
            .syntax
            .token_color(TokenColor::Comment)
            .unwrap()
            .fg_code();
        let att_ansi = theme.palette[Cursor::Rest][DiffKind::Ctx]
            .syntax
            .token_color(TokenColor::Attribute)
            .unwrap()
            .fg_code();
        let kw_ansi = theme.palette[Cursor::Rest][DiffKind::Ctx]
            .syntax
            .token_color(TokenColor::Keyword)
            .unwrap()
            .fg_code();

        for idx in [1, 2, 3, 4] {
            assert!(
                lines[idx].contains(&com_ansi),
                "fenced JS block-comment line {idx} must be colored as Comment: {:?}",
                lines[idx]
            );
        }
        assert!(
            lines[3].contains(&att_ansi),
            "fenced JS JSDoc `@param` must be colored as Attribute: {:?}",
            lines[3]
        );
        assert!(
            lines[5].contains(&kw_ansi),
            "code after JS block comment must be colored as Keyword: {:?}",
            lines[5]
        );
    }
}
