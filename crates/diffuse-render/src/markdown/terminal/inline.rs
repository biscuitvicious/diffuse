//! Inline Markdown span rendering and task checkbox glyphs.

use std::borrow::Cow;

use diffuse_syntax::color::TokenColor;

use super::types::{InlineStyle, Run};
use crate::syntax::{
    markdown::{Inline, Span, TaskState},
    profile::{SGR_BOLD, SGR_ITALIC, SGR_UNDERLINE},
};

pub(crate) fn task_glyph(state: TaskState) -> &'static str {
    match state {
        TaskState::Empty => "⬜",
        TaskState::InProgress => "🔄",
        TaskState::Checked => "✅",
    }
}

pub(crate) fn inline_runs(inline: &Inline<'_>, base: InlineStyle) -> Vec<Run> {
    let mut runs = Vec::new();
    inline_runs_into(inline, base, &mut runs);
    runs
}

pub(crate) fn inline_runs_into(inline: &Inline<'_>, base: InlineStyle, runs: &mut Vec<Run>) {
    for span in inline.spans() {
        match span {
            Span::Text(text) => {
                if !text.is_empty() {
                    runs.push(Run {
                        color: base.color,
                        sgr: base.sgr,
                        underline: base.underline,
                        strike: base.strike,
                        dim: base.dim,
                        text: Cow::Owned(text.to_string()),
                    });
                }
            }
            Span::Bold(inner) => inline_runs_into(
                inner,
                InlineStyle {
                    color: TokenColor::Bold,
                    sgr: Some(SGR_BOLD),
                    underline: base.underline,
                    strike: base.strike,
                    dim: base.dim,
                },
                runs,
            ),
            Span::Italic(inner) => inline_runs_into(
                inner,
                InlineStyle {
                    color: TokenColor::Italic,
                    sgr: Some(SGR_ITALIC),
                    underline: base.underline,
                    strike: base.strike,
                    dim: base.dim,
                },
                runs,
            ),
            Span::Strike(inner) => inline_runs_into(
                inner,
                InlineStyle {
                    color: base.color,
                    sgr: base.sgr,
                    underline: base.underline,
                    strike: true,
                    dim: true,
                },
                runs,
            ),
            // Surrounding SGR stacks; the color classifies as code.
            Span::Code(code) => runs.push(Run {
                color: TokenColor::Code,
                sgr: base.sgr,
                underline: base.underline,
                strike: base.strike,
                dim: base.dim,
                text: Cow::Owned(code.to_string()),
            }),
            Span::Link { label, url } => {
                inline_runs_into(
                    label,
                    InlineStyle {
                        color: TokenColor::Link,
                        sgr: Some(SGR_UNDERLINE),
                        underline: base.underline,
                        strike: base.strike,
                        dim: base.dim,
                    },
                    runs,
                );
                runs.push(Run {
                    color: TokenColor::LinkBorder,
                    sgr: None,
                    underline: false,
                    strike: base.strike,
                    dim: base.dim,
                    text: Cow::Borrowed(" ("),
                });
                runs.push(Run {
                    color: TokenColor::Link,
                    sgr: Some(SGR_UNDERLINE),
                    underline: base.underline,
                    strike: base.strike,
                    dim: base.dim,
                    text: Cow::Owned(url.to_string()),
                });
                runs.push(Run {
                    color: TokenColor::LinkBorder,
                    sgr: None,
                    underline: false,
                    strike: base.strike,
                    dim: base.dim,
                    text: Cow::Borrowed(")"),
                });
            }
            Span::Task(state) => {
                let mut glyph = String::with_capacity(8);
                glyph.push_str(task_glyph(*state));
                glyph.push(' ');
                runs.push(Run {
                    color: TokenColor::Delimiter,
                    sgr: None,
                    underline: false,
                    strike: false,
                    dim: false,
                    text: Cow::Owned(glyph),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use diffuse_syntax::color::TokenColor;

    use super::super::{
        markdown_lines,
        test_support::{plain, rendered},
    };

    #[test]
    fn test_emphasis_markers_absent_sgr_present() {
        let lines = rendered("**bold** and *italic* and ~~strike~~", 80);
        let joined = lines.join("\n");
        assert!(
            !joined.contains("**") && !joined.contains("~~"),
            "{joined:?}"
        );
        assert!(joined.contains("\x1b[1m"), "bold SGR in {joined:?}");
        assert!(joined.contains("\x1b[3m"), "italic SGR in {joined:?}");
        assert!(joined.contains("\x1b[2;9m"), "strike SGR in {joined:?}");
    }

    #[test]
    fn test_links_render_label_and_url() {
        let out = rendered("[label](https://example.com)", 80).join("\n");
        assert!(
            out.contains("label") && out.contains("https://example.com"),
            "{out:?}"
        );
        assert!(!out.contains("[label]"), "{out:?}");
        assert!(out.contains("\x1b[4m"), "underline SGR in {out:?}");
    }

    #[test]
    fn test_link_delimiters_use_link_border_color() {
        let lines = markdown_lines("[label](https://example.com)", 80);
        assert_eq!(lines.len(), 1);
        let colors: Vec<TokenColor> = lines[0].runs.iter().map(|r| r.color).collect();
        // " (" opener and ")" closer delimiters resolve to link_border.
        assert!(
            lines[0]
                .runs
                .iter()
                .any(|r| r.text == " (" && r.color == TokenColor::LinkBorder),
            "link opener must be lbo: {colors:?}"
        );
        assert!(
            lines[0]
                .runs
                .iter()
                .any(|r| r.text == ")" && r.color == TokenColor::LinkBorder),
            "link closer must be lbo: {colors:?}"
        );
    }

    #[test]
    fn test_code_spans_drop_backticks() {
        let out = rendered("use `code` here", 80).join("\n");
        assert!(!out.contains('`'), "{out:?}");
        assert!(out.contains("code"), "{out:?}");
    }

    #[test]
    fn test_task_list_with_inline_formatting() {
        let src = "- [x] **Bold** task with `code` and *italic* and ~~strike~~";
        let lines = markdown_lines(src, 80);
        let texts: Vec<String> = lines.iter().map(plain).collect();
        assert_eq!(
            texts,
            vec!["• ✅ Bold task with code and italic and strike"]
        );

        let out = rendered(src, 80).join("\n");
        assert!(out.contains("✅"), "glyph in {out:?}");
        assert!(out.contains("\x1b[1m"), "bold in {out:?}");
        assert!(out.contains("Bold"), "bold text in {out:?}");
        assert!(out.contains("\x1b[3m"), "italic in {out:?}");
        assert!(out.contains("italic"), "italic text in {out:?}");
        assert!(out.contains("\x1b[2;9m"), "strike in {out:?}");
        assert!(out.contains("strike"), "strike text in {out:?}");
        assert!(!out.contains("**"), "no markdown markers: {out:?}");
        assert!(!out.contains("~~"), "no markdown markers: {out:?}");
        assert!(!out.contains('`'), "no backticks: {out:?}");
        assert!(!out.contains("[x]"), "no bracket source: {out:?}");
    }

    #[test]
    fn test_strikethrough_renders_with_dim_and_strike_sgr() {
        let lines = rendered("~~deprecated~~", 80);
        let joined = lines.join("\n");
        assert!(
            joined.contains("\x1b[2;9m"),
            "must emit dim + strike stacked SGR: {joined:?}"
        );
        assert!(
            joined.contains("\x1b[29m\x1b[22m"),
            "must reset strike then dim: {joined:?}"
        );
        assert!(joined.contains("deprecated"), "text present: {joined:?}");
    }
}
