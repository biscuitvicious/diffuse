//! Proportional column squashing, box-drawing border synthesis, and table cell
//! wrapping.

use std::{borrow::Cow, cmp};
use unicode_segmentation::UnicodeSegmentation;

use super::{
    types::{Run, VisualLine},
    wrap::push_merged,
};
use crate::width::{display_width, grapheme_width};

/// Proportionally squash column widths when total natural width exceeds the
/// available budget, maintaining at least 1 column width per column.
pub(crate) fn squash_table_widths(natural_widths: &[usize], budget: usize) -> Vec<usize> {
    let n = natural_widths.len();
    if n == 0 {
        return Vec::new();
    }
    let total_natural: usize = natural_widths.iter().sum();
    if total_natural <= budget {
        return natural_widths.to_vec();
    }
    let budget = budget.max(n);
    let float_widths: Vec<(usize, f64, f64)> = natural_widths
        .iter()
        .enumerate()
        .map(|(i, &w)| {
            let ideal = (w as f64 / total_natural as f64) * budget as f64;
            let frac = ideal - ideal.floor();
            (i, ideal, frac)
        })
        .collect();

    let mut widths = vec![1usize; n];
    let mut current_sum: usize = 0;
    for (i, ideal, _) in &float_widths {
        let w = (ideal.floor() as usize).max(1);
        widths[*i] = w;
        current_sum += w;
    }

    if current_sum < budget {
        let mut by_frac = float_widths.clone();
        by_frac.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(cmp::Ordering::Equal));
        let diff = budget - current_sum;
        for item in by_frac.iter().take(diff) {
            widths[item.0] += 1;
        }
    } else if current_sum > budget {
        while current_sum > budget {
            let mut reduced = false;
            let max_w = widths.iter().copied().max().unwrap_or(1);
            if max_w <= 1 {
                break;
            }
            for w in widths.iter_mut() {
                if *w == max_w && *w > 1 {
                    *w -= 1;
                    current_sum -= 1;
                    reduced = true;
                    if current_sum == budget {
                        break;
                    }
                }
            }
            if !reduced {
                break;
            }
        }
    }

    widths
}

/// Wrap cell runs to fit within `col_width`, breaking on word boundaries
/// where possible and falling back to grapheme hard-breaks for over-wide words.
pub(crate) fn wrap_table_cell(runs: &[Run], col_width: usize) -> Vec<Vec<Run>> {
    let col_width = col_width.max(1);
    if runs.is_empty() {
        return vec![Vec::new()];
    }
    let total_w: usize = runs.iter().map(|r| display_width(&r.text)).sum();
    if total_w <= col_width {
        return vec![runs.to_vec()];
    }

    struct Token<'a> {
        run: &'a Run,
        text: &'a str,
        is_space: bool,
        width: usize,
    }
    let mut tokens: Vec<Token<'_>> = Vec::new();
    for run in runs {
        let s = &run.text;
        let mut char_indices = s.char_indices().peekable();
        while let Some((start, c)) = char_indices.next() {
            let is_space = c.is_whitespace();
            let mut end = start + c.len_utf8();
            while let Some(&(_, next_c)) = char_indices.peek() {
                if next_c.is_whitespace() == is_space {
                    char_indices.next();
                    end += next_c.len_utf8();
                } else {
                    break;
                }
            }
            let text = &s[start..end];
            tokens.push(Token {
                run,
                text,
                is_space,
                width: display_width(text),
            });
        }
    }

    let mut lines: Vec<Vec<Run>> = vec![Vec::new()];
    let mut current_width = 0usize;

    for token in tokens {
        if token.is_space {
            if current_width == 0 {
                // Drop leading whitespace at start of a wrapped line.
                continue;
            }
            if current_width + token.width <= col_width {
                current_width += token.width;
                push_merged(
                    lines.last_mut().unwrap(),
                    Run {
                        color: token.run.color,
                        sgr: token.run.sgr,
                        underline: token.run.underline,
                        strike: token.run.strike,
                        dim: token.run.dim,
                        text: Cow::Owned(token.text.to_string()),
                    },
                );
            } else {
                lines.push(Vec::new());
                current_width = 0;
            }
        } else if current_width + token.width <= col_width {
            current_width += token.width;
            push_merged(
                lines.last_mut().unwrap(),
                Run {
                    color: token.run.color,
                    sgr: token.run.sgr,
                    underline: token.run.underline,
                    strike: token.run.strike,
                    dim: token.run.dim,
                    text: Cow::Owned(token.text.to_string()),
                },
            );
        } else if current_width > 0 {
            lines.push(Vec::new());
            current_width = 0;
            if token.width <= col_width {
                current_width = token.width;
                push_merged(
                    lines.last_mut().unwrap(),
                    Run {
                        color: token.run.color,
                        sgr: token.run.sgr,
                        underline: token.run.underline,
                        strike: token.run.strike,
                        dim: token.run.dim,
                        text: Cow::Owned(token.text.to_string()),
                    },
                );
            } else {
                for (g, gw) in token.text.graphemes(true).map(|g| (g, grapheme_width(g))) {
                    if current_width + gw > col_width && current_width > 0 {
                        lines.push(Vec::new());
                        current_width = 0;
                    }
                    current_width += gw;
                    push_merged(
                        lines.last_mut().unwrap(),
                        Run {
                            color: token.run.color,
                            sgr: token.run.sgr,
                            underline: token.run.underline,
                            strike: token.run.strike,
                            dim: token.run.dim,
                            text: Cow::Owned(g.to_string()),
                        },
                    );
                }
            }
        } else {
            for (g, gw) in token.text.graphemes(true).map(|g| (g, grapheme_width(g))) {
                if current_width + gw > col_width && current_width > 0 {
                    lines.push(Vec::new());
                    current_width = 0;
                }
                current_width += gw;
                push_merged(
                    lines.last_mut().unwrap(),
                    Run {
                        color: token.run.color,
                        sgr: token.run.sgr,
                        underline: token.run.underline,
                        strike: token.run.strike,
                        dim: token.run.dim,
                        text: Cow::Owned(g.to_string()),
                    },
                );
            }
        }
    }

    if lines.is_empty() {
        lines.push(Vec::new());
    }
    lines
}

/// Unicode box-drawing separator sized to the column widths.
///
/// `chars` defines `[left, bar, joint, right]`.
pub(crate) fn table_rule(
    widths: &[usize],
    chars: [char; 4],
    indent: usize,
    bars: usize,
    border: &dyn Fn(Cow<'static, str>) -> Run,
) -> VisualLine {
    let [left, bar, joint, right] = chars;
    let mut text = String::new();
    text.push(left);
    for (i, w) in widths.iter().enumerate() {
        for _ in 0..w + 2 {
            text.push(bar);
        }
        text.push(if i + 1 == widths.len() { right } else { joint });
    }
    VisualLine {
        bars,
        indent,
        marker: Vec::new(),
        content: vec![border(Cow::Owned(text))],
    }
}

#[cfg(test)]
mod tests {
    use diffuse_syntax::color::TokenColor;

    use super::super::{
        markdown_lines,
        test_support::{plain, rendered},
    };
    use crate::{syntax::profile::SGR_BOLD, width::display_width};

    #[test]
    fn test_table_aligned_renders_with_borders_and_padding() {
        let src = "\
| Name | Age |
| :--- | ---: |
| Alice | 30 |
| Bob | 7 |";
        let lines = markdown_lines(src, 40);
        let texts: Vec<String> = lines.iter().map(plain).collect();
        assert_eq!(
            texts,
            vec![
                "┌───────┬─────┐",
                "│ Name  │ Age │",
                "╞═══════╪═════╡",
                "│ Alice │  30 │",
                "├───────┼─────┤",
                "│ Bob   │   7 │",
                "└───────┴─────┘",
            ]
        );

        // Verify header cells have bold, underline, and yellow italic color
        let head_line = &lines[1];
        let name_run = head_line
            .runs
            .iter()
            .find(|r| r.text.contains("Name"))
            .unwrap();
        assert_eq!(
            name_run.color,
            TokenColor::TableHeader,
            "header color must be table_header thd"
        );
        assert_eq!(name_run.sgr, Some(SGR_BOLD), "header must be bold");
        assert!(name_run.underline, "header runs must be underlined");

        // Verify border characters and width invariance across all lines
        let expected_width = 15;
        for (i, line) in texts.iter().enumerate() {
            assert_eq!(
                display_width(line),
                expected_width,
                "line {i} width must match: {line:?}"
            );
        }
    }

    #[test]
    fn test_table_column_alignment_left_right_center() {
        let src = "\
| Left | Center | Right |
| :--- | :---: | ---: |
| L | C | R |";
        let lines = markdown_lines(src, 40);
        let texts: Vec<String> = lines.iter().map(plain).collect();
        assert_eq!(
            texts,
            vec![
                "┌──────┬────────┬───────┐",
                "│ Left │ Center │ Right │",
                "╞══════╪════════╪═══════╡",
                "│ L    │   C    │     R │",
                "└──────┴────────┴───────┘",
            ]
        );
    }

    #[test]
    fn test_table_squash_when_over_wide() {
        let src = "\
| Parameter | Description |
| :--- | :--- |
| configuration_mode | Specifies the system operational mode for background indexing |
| timeout_milliseconds | Milliseconds to wait before giving up on connection |";

        let max_width = 40;
        let lines = markdown_lines(src, max_width);
        let texts: Vec<String> = lines.iter().map(plain).collect();

        // Must not exceed max_width
        for (i, line) in texts.iter().enumerate() {
            let w = display_width(line);
            assert!(
                w <= max_width,
                "table visual line {i} (w={w}) exceeds content width {max_width}: {line:?}"
            );
        }

        // Must have wrapped lines (more than 1 top + 1 head + 1 mid + 2 body
        // rows + 1 bot = 6 lines)
        assert!(
            texts.len() > 6,
            "over-wide table must wrap cell content across multiple lines: {texts:?}"
        );

        // All lines must start and end with proper box-drawing characters
        assert!(texts[0].starts_with('┌') && texts[0].ends_with('┐'));
        assert!(texts.last().unwrap().starts_with('└') && texts.last().unwrap().ends_with('┘'));
        for line in &texts[1..texts.len() - 1] {
            assert!(
                line.starts_with('│') || line.starts_with('├') || line.starts_with('╞'),
                "row or joint rule: {line:?}"
            );
        }
    }

    #[test]
    fn test_table_cell_wrapping_preserves_inline_formatting() {
        let src = "\
| Header | Description |
| :--- | :--- |
| Item | **A very long bold text description that definitely wraps across lines** |";

        let lines = rendered(src, 36);
        let joined = lines.join("\n");
        // Bold SGR must be present
        assert!(joined.contains("\x1b[1m"), "bold SGR in {joined:?}");
        assert!(joined.contains("bold"), "bold text in {joined:?}");
        assert!(!joined.contains("**"), "no markdown markers: {joined:?}");

        // Content width must not exceed 36
        let plain_lines = markdown_lines(src, 36);
        for (i, line) in plain_lines.iter().enumerate() {
            let w = display_width(plain(line));
            assert!(w <= 36, "line {i} (w={w}) must fit width 36: {line:?}");
        }
    }

    #[test]
    fn test_table_cell_with_strikethrough_renders_dim_and_strike() {
        yansi::enable();
        let src = "| Col |\n| --- |\n| ~~deprecated~~ |";
        let lines = rendered(src, 40);
        let joined = lines.join("\n");
        assert!(
            joined.contains("\x1b[2;9m\x1b[38;5;231mdeprecated\x1b[39m\x1b[29m\x1b[22m"),
            "must emit dim + strike stacked SGR with explicit plain-text color in cell: {joined:?}"
        );
    }
}
