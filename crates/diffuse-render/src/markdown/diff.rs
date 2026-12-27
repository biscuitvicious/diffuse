use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};

use super::{highlight::write_markdown_line_highlighted, options::MarkdownOptions};
use crate::{
    ansi::optimize_ansi,
    core::{
        parse::RowKind,
        wire::{MovSide, OutputFile, PipelineOutput},
    },
    theme::DiffuseTheme,
};

/// Compute the raw diff deletion and addition line counts for a file.
pub fn file_raw_counts(file: &OutputFile) -> (usize, usize) {
    let mut dels = 0;
    let mut adds = 0;
    for hunk in &file.hunks {
        for row in &hunk.rows {
            match row.kind {
                RowKind::Del => dels += 1,
                RowKind::Add => adds += 1,
                RowKind::Mod => {
                    dels += 1;
                    adds += 1;
                }
                _ => {}
            }
        }
    }
    if file.hunks.is_empty() {
        dels = file.counts.dels + file.counts.mods;
        adds = file.counts.adds + file.counts.mods;
    }
    (dels, adds)
}

fn format_md_path(path: &Path) -> Cow<'_, str> {
    let display = crate::core::parse::path_display(path);
    if display.contains('\t') {
        Cow::Owned(display.replace('\t', "⇥"))
    } else {
        display
    }
}

fn format_md_rename_path(old_path: &Path, new_path: &Path) -> String {
    let formatted = crate::core::wire::format_rename_path(old_path, new_path);
    if formatted.contains('\t') {
        formatted.replace('\t', "⇥")
    } else {
        formatted
    }
}

/// Lightweight per-file summary metadata extracted from an [`OutputFile`] so
/// parallel Markdown rendering workers can drop each [`OutputFile`] immediately
/// after rendering its body while still emitting the top-level summary table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkdownFileSummary {
    pub path: PathBuf,
    pub old_path: Option<PathBuf>,
    pub display_status: String,
    pub dels: usize,
    pub adds: usize,
}

/// Extract lightweight summary metadata from an [`OutputFile`] for
/// [`render_markdown_summary`].
pub fn summarize_file_markdown(file: &OutputFile) -> MarkdownFileSummary {
    let (dels, adds) = file_raw_counts(file);
    MarkdownFileSummary {
        path: file.path.clone(),
        old_path: file.old_path.clone(),
        display_status: file.display_status().to_string(),
        dels,
        adds,
    }
}

/// Render the Markdown executive summary table (or `"*No changes detected.*"`
/// when `summaries` is empty) from pre-extracted per-file summaries.
pub fn render_markdown_summary(
    summaries: &[MarkdownFileSummary],
    options: &MarkdownOptions,
) -> String {
    let mut out = String::new();
    let theme = options.theme;

    if summaries.is_empty() {
        push_md_line(&mut out, "*No changes detected.*", options.colorize, &theme);
        return out;
    }

    if options.summary_table {
        let mut total_adds = 0usize;
        let mut total_dels = 0usize;

        for s in summaries {
            total_dels += s.dels;
            total_adds += s.adds;
        }

        let file_count = summaries.len();
        let file_word = if file_count == 1 { "file" } else { "files" };

        push_md_line(&mut out, "### Diff Summary", options.colorize, &theme);
        out.push('\n');
        push_md_line(
            &mut out,
            &format!(
                "**{} {} changed**: **-{}** deletions, **+{}** additions",
                file_count, file_word, total_dels, total_adds
            ),
            options.colorize,
            &theme,
        );
        out.push('\n');

        push_md_line(
            &mut out,
            "| File | Status | -Dels | +Adds |",
            options.colorize,
            &theme,
        );
        push_md_line(&mut out, "|---|---|---|---|", options.colorize, &theme);
        for s in summaries {
            let path_display = if let Some(ref old_path) = s.old_path {
                if old_path != &s.path {
                    format_md_rename_path(old_path, &s.path)
                } else {
                    format_md_path(&s.path).into_owned()
                }
            } else {
                format_md_path(&s.path).into_owned()
            };
            let row = format!(
                "| `{}` | `{}` | -{} | +{} |",
                path_display, s.display_status, s.dels, s.adds
            );
            push_md_line(&mut out, &row, options.colorize, &theme);
        }
        out.push('\n');
    }

    out
}

/// Render an entire [`PipelineOutput`] as GitHub-Flavored Markdown.
pub fn render_markdown_output(output: &PipelineOutput, options: &MarkdownOptions) -> String {
    let summaries: Vec<MarkdownFileSummary> =
        output.files.iter().map(summarize_file_markdown).collect();
    let mut out = render_markdown_summary(&summaries, options);
    if output.files.is_empty() {
        return out;
    }

    // 2. Per-file diff blocks
    for (idx, file) in output.files.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(&render_file_markdown(file, options));
    }

    out
}

/// Render a single [`OutputFile`] as GitHub-Flavored Markdown.
pub fn render_file_markdown(file: &OutputFile, options: &MarkdownOptions) -> String {
    let mut out = String::new();
    let theme = options.theme;
    let (dels, adds) = file_raw_counts(file);
    let stats = format!("{}: -{} +{}", file.display_status(), dels, adds);
    let md_path = if let Some(ref old_path) = file.old_path {
        if old_path != &file.path {
            format_md_rename_path(old_path, &file.path)
        } else {
            format_md_path(&file.path).into_owned()
        }
    } else {
        format_md_path(&file.path).into_owned()
    };

    if options.collapsible {
        let has_content_changes = dels > 0 || adds > 0;
        let is_open = options.default_open
            && !file.is_binary
            && file.status != "untracked"
            && (file.status != "renamed" || has_content_changes)
            && (file.status != "mode changed" || has_content_changes);
        let open_attr = if is_open { " open" } else { "" };
        let open_tag = format!("<details{}>", open_attr);
        let summary_tag = format!(
            "<summary><b>{}</b> <code>({})</code></summary>",
            md_path, stats
        );
        push_md_line(&mut out, &open_tag, options.colorize, &theme);
        push_md_line(&mut out, &summary_tag, options.colorize, &theme);
        out.push('\n');
    } else {
        let header = format!("### {} `({})`", md_path, stats);
        push_md_line(&mut out, &header, options.colorize, &theme);
        out.push('\n');
    }

    let profile = crate::syntax::registry::lang_profile_for_path(&file.path);
    let ctx = MarkdownRenderCtx {
        colorize: options.colorize,
        theme: &theme,
        profile,
    };

    let mut active_fence_profile = None;

    let hunks = if !file.raw_hunks.is_empty() {
        &file.raw_hunks
    } else {
        &file.hunks
    };

    if file.is_binary {
        push_md_line(&mut out, "```diff", options.colorize, &theme);
        push_diff_line(&mut out, '#', " Binary files differ", options.colorize);
        push_md_line(&mut out, "```", options.colorize, &theme);
    } else if hunks.is_empty() {
        push_md_line(&mut out, "```diff", options.colorize, &theme);
        push_diff_line(&mut out, '#', " (No diff content)", options.colorize);
        push_md_line(&mut out, "```", options.colorize, &theme);
    } else {
        push_md_line(&mut out, "```diff", options.colorize, &theme);
        for (h_idx, hunk) in hunks.iter().enumerate() {
            if h_idx > 0 {
                out.push('\n');
            }
            let hunk_header = format!(
                "@@ -{},{} +{},{} @@",
                hunk.old_start, hunk.old_count, hunk.new_start, hunk.new_count
            );
            push_hunk_header(&mut out, &hunk_header, options.colorize);

            for row in &hunk.rows {
                match row.kind {
                    RowKind::Ctx => {
                        let text = row.new_text();
                        push_diff_row(&mut out, ' ', &text, &mut active_fence_profile, &ctx);
                    }
                    RowKind::Add => {
                        let text = row.new_text();
                        push_diff_row(&mut out, '+', &text, &mut active_fence_profile, &ctx);
                    }
                    RowKind::Del => {
                        let text = row.old_text();
                        push_diff_row(&mut out, '-', &text, &mut active_fence_profile, &ctx);
                    }
                    RowKind::Mod => {
                        let old_text = row.old_text();
                        let mut old_fence = active_fence_profile;
                        push_diff_row(&mut out, '-', &old_text, &mut old_fence, &ctx);
                        let new_text = row.new_text();
                        push_diff_row(&mut out, '+', &new_text, &mut active_fence_profile, &ctx);
                    }
                    RowKind::Mov => match row
                        .mov_side
                        .expect("RowKind::Mov rows must specify mov_side")
                    {
                        MovSide::Src => {
                            let text = row.old_text();
                            push_diff_row(&mut out, '-', &text, &mut active_fence_profile, &ctx);
                        }
                        MovSide::Tgt => {
                            let text = row.new_text();
                            push_diff_row(&mut out, '+', &text, &mut active_fence_profile, &ctx);
                        }
                    },
                    RowKind::File | RowKind::Sep => {}
                }
            }
        }
        push_md_line(&mut out, "```", options.colorize, &theme);
    }

    // 3. Render Review Notes callouts if present
    if options.include_notes && (!file.notes.is_empty() || file.counts.resolved_notes > 0) {
        let mut rendered_notes = 0;
        for note in &file.notes {
            if !options.show_resolved_notes && note.status.is_resolved() {
                continue;
            }
            if rendered_notes == 0 {
                out.push('\n');
            }
            rendered_notes += 1;
            let line_info = match crate::core::notes::note_line_span(&note.location) {
                Some((_, start, end)) if start == end => format!("**Line {}**", start),
                Some((_, start, end)) => format!("**Lines {}-{}**", start, end),
                None => "**File**".to_string(),
            };
            let glyph = note.status.glyph();
            push_md_line(&mut out, "> [!NOTE]", options.colorize, &theme);
            {
                let mut lines = note.text.lines();
                if let Some(first_line) = lines.next() {
                    push_md_line(
                        &mut out,
                        &format!("> {glyph} {line_info}: {first_line}"),
                        options.colorize,
                        &theme,
                    );
                    for text_line in lines {
                        if text_line.is_empty() {
                            push_md_line(&mut out, ">", options.colorize, &theme);
                        } else {
                            push_md_line(
                                &mut out,
                                &format!("> {text_line}"),
                                options.colorize,
                                &theme,
                            );
                        }
                    }
                } else {
                    push_md_line(
                        &mut out,
                        &format!("> {glyph} {line_info}"),
                        options.colorize,
                        &theme,
                    );
                }
            }
            if options.show_source && !note.original_source_rows.is_empty() {
                push_md_line(&mut out, ">", options.colorize, &theme);
                push_md_line(&mut out, "> ```diff", options.colorize, &theme);
                for row in &note.original_source_rows {
                    for_each_diff_line(row, |prefix, text| {
                        push_md_line(
                            &mut out,
                            &format!("> {prefix}{text}"),
                            options.colorize,
                            &theme,
                        );
                    });
                }
                push_md_line(&mut out, "> ```", options.colorize, &theme);
            }
            push_md_line(&mut out, ">", options.colorize, &theme);
        }

        // Summary count of resolved notes omitted
        if !options.show_resolved_notes && file.counts.resolved_notes > 0 {
            if rendered_notes == 0 {
                out.push('\n');
            }
            let resolved_word = if file.counts.resolved_notes == 1 {
                "note"
            } else {
                "notes"
            };
            push_md_line(
                &mut out,
                &format!(
                    "*✅ {} resolved {} omitted (use --resolved or --all to show)*",
                    file.counts.resolved_notes, resolved_word
                ),
                options.colorize,
                &theme,
            );
        }
    }

    if options.collapsible {
        out.push('\n');
        push_md_line(&mut out, "</details>", options.colorize, &theme);
    }

    optimize_ansi(&out).into_owned()
}

struct MarkdownRenderCtx<'a> {
    colorize: bool,
    theme: &'a DiffuseTheme,
    profile: Option<&'a crate::syntax::profile::LangProfile>,
}

fn for_each_diff_line(row: &crate::core::wire::OutputRow, mut f: impl FnMut(char, String)) {
    match row.kind {
        RowKind::Ctx => f(' ', row.new_text()),
        RowKind::Add => f('+', row.new_text()),
        RowKind::Del => f('-', row.old_text()),
        RowKind::Mod => {
            f('-', row.old_text());
            f('+', row.new_text());
        }
        RowKind::Mov => match row.mov_side {
            Some(MovSide::Src) => f('-', row.old_text()),
            Some(MovSide::Tgt) => f('+', row.new_text()),
            None => {}
        },
        RowKind::File | RowKind::Sep => {}
    }
}

fn push_md_line(out: &mut String, line: &str, colorize: bool, theme: &DiffuseTheme) {
    let md_profile = crate::syntax::registry::lang_profile("md");
    let _ = write_markdown_line_highlighted(out, line, colorize, theme, md_profile, None);
    out.push('\n');
}

fn push_hunk_header(out: &mut String, header: &str, colorize: bool) {
    if colorize {
        out.push_str("\x1b[1m\x1b[38;5;220m");
        out.push_str(header);
        out.push_str("\x1b[0m\n");
    } else {
        out.push_str(header);
        out.push('\n');
    }
}

fn push_diff_line(out: &mut String, prefix: char, text: &str, colorize: bool) {
    if colorize {
        out.push_str("\x1b[1m\x1b[38;5;220m");
        out.push(prefix);
        out.push_str(text);
        out.push_str("\x1b[0m\n");
    } else {
        out.push(prefix);
        out.push_str(text);
        out.push('\n');
    }
}

fn push_diff_row<'a>(
    out: &mut String,
    prefix: char,
    text: &str,
    active_fence_profile: &mut Option<&'a crate::syntax::profile::LangProfile>,
    ctx: &MarkdownRenderCtx<'a>,
) {
    if ctx.colorize {
        match prefix {
            '+' => out.push_str("\x1b[38;5;120m+\x1b[39m"),
            '-' => out.push_str("\x1b[38;5;203m-\x1b[39m"),
            _ => out.push(' '),
        }

        let trimmed = text.trim();
        let is_fence_line = trimmed.starts_with("```") || trimmed.starts_with("~~~");
        let row_profile = if is_fence_line {
            let tag = trimmed.trim_start_matches(['`', '~']).trim();
            if !tag.is_empty() {
                *active_fence_profile = crate::syntax::registry::lang_profile(tag);
            } else {
                *active_fence_profile = None;
            }
            ctx.profile
        } else if let Some(fence_prof) = *active_fence_profile {
            Some(fence_prof)
        } else {
            ctx.profile
        };

        let _ = write_markdown_line_highlighted(out, text, true, ctx.theme, row_profile, None);
        out.push('\n');
    } else {
        out.push(prefix);
        out.push_str(text);
        out.push('\n');
    }
}

#[cfg(test)]
mod tests;
