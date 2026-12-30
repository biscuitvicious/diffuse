//! High-level CLI diff rendering entry points and pipeline formatters.

use std::collections::HashMap;

use crate::{
    Badge,
    ansi::{SGR_RESET, write_optimized_ansi_line},
    core::{
        GroupGlyph, ModSide,
        notes::{ReviewNote, note_anchors_in_rows},
        parse::RowKind,
        wire::{MovSide, OutputFile, OutputHunk, OutputNote, OutputRow, PipelineOutput},
    },
    notes::{DEFAULT_CALLOUT_WIDTH, render_output_note_callout},
    row::{styled_prefix_spans, write_raw_hunk_header, write_raw_row},
    theme::DiffuseTheme,
};

use super::{
    header::{write_file_header_bar_with_split, write_raw_file_header},
    hunk::render_hunk_divider_with_split,
    row::{GutterSide, render_row_line, render_side_by_side_row_line},
};

fn is_pure_deletion_hunk(h: &OutputHunk) -> bool {
    let has_dels = h
        .rows
        .iter()
        .any(|r| r.kind == RowKind::Del || r.mov_side == Some(MovSide::Src));
    let has_adds = h
        .rows
        .iter()
        .any(|r| matches!(r.kind, RowKind::Add | RowKind::Mod) || r.mov_side == Some(MovSide::Tgt));
    has_dels && !has_adds
}

pub(crate) fn partition_file_notes<'a>(
    file: &'a OutputFile,
    rows: &[&OutputRow],
) -> (Vec<&'a OutputNote>, HashMap<usize, Vec<&'a OutputNote>>) {
    let mut banner_notes = Vec::new();
    let mut row_notes: HashMap<usize, Vec<&'a OutputNote>> = HashMap::new();

    for note in &file.notes {
        // `File` and unresolvable coordinates never bind to a row.
        let line_coords = match &note.location {
            crate::core::notes::NoteLocation::File => None,
            crate::core::notes::NoteLocation::Line { coord } => Some((*coord, *coord)),
            crate::core::notes::NoteLocation::Range { start, end } => Some((*start, *end)),
        };
        let Some((_start_coord, end_coord)) = line_coords else {
            banner_notes.push(note);
            continue;
        };
        let rn = ReviewNote::from(note);
        if note_anchors_in_rows(&rn, rows.iter().copied()) {
            // Precise row pair matching: both line numbers must agree.
            let target_row = rows.iter().position(|r| {
                r.old_line == end_coord.old_line_num.map(|n| n.get())
                    && r.new_line == end_coord.new_line_num.map(|n| n.get())
            });
            if let Some(idx) = target_row {
                row_notes.entry(idx).or_default().push(note);
                continue;
            }
        }
        banner_notes.push(note);
    }

    (banner_notes, row_notes)
}

/// Render complete pipeline output to terminal ANSI strings.
pub fn render_pipeline_output(
    output: &PipelineOutput,
    theme: &DiffuseTheme,
    styled_prefixes: bool,
) -> String {
    render_pipeline_output_with_options(
        output,
        theme,
        styled_prefixes,
        DEFAULT_CALLOUT_WIDTH,
        None,
        None,
    )
}

/// Render complete pipeline output to terminal ANSI strings with a custom note
/// wrapping width.
pub fn render_pipeline_output_with_width(
    output: &PipelineOutput,
    theme: &DiffuseTheme,
    styled_prefixes: bool,
    width: usize,
) -> String {
    render_pipeline_output_with_options(output, theme, styled_prefixes, width, None, None)
}

/// Render complete pipeline output to terminal ANSI strings with options
/// including modification row expansion and line number width.
pub fn render_pipeline_output_with_options(
    output: &PipelineOutput,
    theme: &DiffuseTheme,
    styled_prefixes: bool,
    width: usize,
    expand_mods: Option<bool>,
    line_num_width: Option<usize>,
) -> String {
    render_pipeline_output_with_all_options(
        output,
        theme,
        styled_prefixes,
        width,
        expand_mods,
        line_num_width,
        false,
    )
}

/// Render complete pipeline output to terminal ANSI strings with options
/// including modification row expansion, line number width, and side-by-side
/// layout.
pub fn render_pipeline_output_with_all_options(
    output: &PipelineOutput,
    theme: &DiffuseTheme,
    styled_prefixes: bool,
    width: usize,
    expand_mods: Option<bool>,
    line_num_width: Option<usize>,
    side_by_side: bool,
) -> String {
    render_pipeline_output_with_gutter_side(
        output,
        theme,
        styled_prefixes,
        width,
        expand_mods,
        line_num_width,
        side_by_side,
        GutterSide::Auto,
    )
}

/// Render complete projected pipeline output (`--left` or `--right`), showing
/// only the requested side's line coordinates in the gutter. `expand_mods` is
/// ignored for single-sided projections.
pub fn render_pipeline_output_projected(
    output: &PipelineOutput,
    theme: &DiffuseTheme,
    styled_prefixes: bool,
    width: usize,
    expand_mods: Option<bool>,
    line_num_width: Option<usize>,
    side: GutterSide,
) -> String {
    render_pipeline_output_with_gutter_side(
        output,
        theme,
        styled_prefixes,
        width,
        expand_mods,
        line_num_width,
        false,
        side,
    )
}

/// Minimum file count before rendering pager pipeline output in parallel on
/// [`crate::ui_pool`].
const PARALLEL_PAGER_FILE_THRESHOLD: usize = 4;

/// Minimum row count across multiple files before rendering pager pipeline
/// output in parallel on [`crate::ui_pool`].
const PARALLEL_PAGER_ROW_THRESHOLD: usize = 256;

#[allow(clippy::too_many_arguments)]
fn render_pipeline_output_with_gutter_side(
    output: &PipelineOutput,
    theme: &DiffuseTheme,
    styled_prefixes: bool,
    width: usize,
    expand_mods: Option<bool>,
    line_num_width: Option<usize>,
    side_by_side: bool,
    gutter_side: GutterSide,
) -> String {
    let total_rows: usize = output
        .files
        .iter()
        .map(|f| f.hunks.iter().map(|h| h.rows.len()).sum::<usize>())
        .sum();
    let total = output.files.len();
    let render_one = |fi: usize, f: &OutputFile| {
        render_file_diff_with_gutter_side(
            f,
            Some(Badge {
                idx: fi,
                total: Some(total),
            }),
            theme,
            styled_prefixes,
            width,
            expand_mods,
            line_num_width,
            side_by_side,
            gutter_side,
        )
    };

    // Avoid nested cross-pool oversubscription when already executing on a
    // Rayon worker (mirroring `diffuse-git/src/diff/repo.rs`).
    let mut out = if rayon::current_thread_index().is_none()
        && (total >= PARALLEL_PAGER_FILE_THRESHOLD
            || (total > 1 && total_rows >= PARALLEL_PAGER_ROW_THRESHOLD))
    {
        use rayon::prelude::*;
        let chunks: Vec<String> = crate::ui_pool().install(|| {
            output
                .files
                .par_iter()
                .enumerate()
                .map(|(fi, f)| render_one(fi, f))
                .collect()
        });
        let total_bytes: usize = chunks.iter().map(String::len).sum();
        let mut buf = String::with_capacity(total_bytes + 4);
        for chunk in chunks {
            buf.push_str(&chunk);
        }
        buf
    } else {
        let mut buf = String::with_capacity(total_rows * 128 + total * 256 + 16);
        for (fi, f) in output.files.iter().enumerate() {
            buf.push_str(&render_one(fi, f));
        }
        buf
    };

    // Rows end with their row tint background active (the TUI relies on it
    // for width fill); the CLI stream must not leave the terminal tinted
    // after it exits.
    out.push_str("\x1b[0m");

    out
}

/// Render a single file's header bar and colored hunks.
pub fn render_file_diff(
    file: &OutputFile,
    badge: Option<Badge>,
    theme: &DiffuseTheme,
    styled_prefixes: bool,
) -> String {
    render_file_diff_with_options(
        file,
        badge,
        theme,
        styled_prefixes,
        DEFAULT_CALLOUT_WIDTH,
        None,
        None,
    )
}

/// Render a single file's header bar and colored hunks with a custom note
/// wrapping width.
pub fn render_file_diff_with_width(
    file: &OutputFile,
    badge: Option<Badge>,
    theme: &DiffuseTheme,
    styled_prefixes: bool,
    width: usize,
) -> String {
    render_file_diff_with_options(file, badge, theme, styled_prefixes, width, None, None)
}

/// Render a single file's header bar and colored hunks with custom options
/// including modification row expansion and line number width.
pub fn render_file_diff_with_options(
    file: &OutputFile,
    badge: Option<Badge>,
    theme: &DiffuseTheme,
    styled_prefixes: bool,
    width: usize,
    expand_mods: Option<bool>,
    line_num_width: Option<usize>,
) -> String {
    render_file_diff_with_all_options(
        file,
        badge,
        theme,
        styled_prefixes,
        width,
        expand_mods,
        line_num_width,
        false,
    )
}

/// Flush any lines buffered in `scratch` into `out`, optimizing ANSI SGR
/// transitions per line in a single pass without allocating a second whole-file
/// buffer.
#[inline]
fn flush_optimized_lines(scratch: &mut String, out: &mut String) {
    if scratch.is_empty() {
        return;
    }
    if !scratch.contains('\x1b') {
        out.push_str(scratch);
        scratch.clear();
        return;
    }
    for chunk in scratch.split_inclusive('\n') {
        let body = chunk.strip_suffix('\n').unwrap_or(chunk);
        if !body.contains('\x1b') {
            out.push_str(chunk);
        } else {
            write_optimized_ansi_line(out, body).expect("writing to a String cannot fail");
            if chunk.len() > body.len() {
                out.push('\n');
            }
        }
    }
    scratch.clear();
}

/// Render a single file's header bar and colored hunks with all options
/// including modification row expansion, line number width, and side-by-side
/// layout.
#[allow(clippy::too_many_arguments)]
pub fn render_file_diff_with_all_options(
    file: &OutputFile,
    badge: Option<Badge>,
    theme: &DiffuseTheme,
    styled_prefixes: bool,
    width: usize,
    expand_mods: Option<bool>,
    line_num_width: Option<usize>,
    side_by_side: bool,
) -> String {
    render_file_diff_with_gutter_side(
        file,
        badge,
        theme,
        styled_prefixes,
        width,
        expand_mods,
        line_num_width,
        side_by_side,
        GutterSide::Auto,
    )
}

/// Render a projected single-pane file diff (`--left` or `--right`), showing
/// only the requested side's line coordinates in the gutter. `expand_mods` is
/// ignored for single-sided projections.
#[allow(clippy::too_many_arguments)]
pub fn render_file_diff_projected(
    file: &OutputFile,
    badge: Option<Badge>,
    theme: &DiffuseTheme,
    styled_prefixes: bool,
    width: usize,
    expand_mods: Option<bool>,
    line_num_width: Option<usize>,
    side: GutterSide,
) -> String {
    render_file_diff_with_gutter_side(
        file,
        badge,
        theme,
        styled_prefixes,
        width,
        expand_mods,
        line_num_width,
        false,
        side,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_file_diff_with_gutter_side(
    file: &OutputFile,
    badge: Option<Badge>,
    theme: &DiffuseTheme,
    styled_prefixes: bool,
    width: usize,
    expand_mods: Option<bool>,
    line_num_width: Option<usize>,
    side_by_side: bool,
    gutter_side: GutterSide,
) -> String {
    let ln_w = line_num_width.unwrap_or(crate::row::DEFAULT_PAGER_LINE_NUM_WIDTH);
    let total_rows: usize = file.hunks.iter().map(|h| h.rows.len()).sum();
    let mut out = String::with_capacity(total_rows * 128 + 256);
    let mut line_buf = String::with_capacity(512);

    let (banner_notes, row_notes) = if !file.notes.is_empty() {
        let all_rows: Vec<&OutputRow> = file.iter_rows().collect();
        partition_file_notes(file, &all_rows)
    } else {
        (Vec::new(), HashMap::new())
    };

    let _ = write_file_header_bar_with_split(
        &mut line_buf,
        file,
        badge,
        theme,
        Some(width),
        side_by_side,
    );
    flush_optimized_lines(&mut line_buf, &mut out);

    let emit_note = |note: &OutputNote, line_buf: &mut String, out: &mut String| {
        for line in render_output_note_callout(note, false, true, theme, width) {
            line_buf.push_str(&line);
            line_buf.push_str(SGR_RESET);
            line_buf.push('\n');
            flush_optimized_lines(line_buf, out);
        }
    };

    let emit_hunk_divider =
        |hi: usize, hunk: &OutputHunk, line_buf: &mut String, out: &mut String| {
            let h_badge = Badge {
                idx: hi,
                total: Some(file.hunks.len()),
            };
            let div = render_hunk_divider_with_split(h_badge, hunk, 0, width, side_by_side, theme);
            line_buf.push_str(&div);
            line_buf.push('\n');
            flush_optimized_lines(line_buf, out);
        };

    let emit_slice = |rows: &[OutputRow],
                      start_idx: usize,
                      row_gutter_side: GutterSide,
                      line_buf: &mut String,
                      out: &mut String| {
        if side_by_side {
            for (i, r) in rows.iter().enumerate() {
                let group_glyph = GroupGlyph::for_slice_row(rows, i);
                render_side_by_side_row_line(
                    line_buf,
                    r,
                    group_glyph,
                    theme,
                    width,
                    styled_prefixes,
                    ln_w,
                    ln_w,
                );
                flush_optimized_lines(line_buf, out);
                if let Some(notes) = row_notes.get(&(start_idx + i)) {
                    for note in notes {
                        emit_note(note, line_buf, out);
                    }
                }
            }
            return;
        }

        let expand = expand_mods == Some(true) && gutter_side == GutterSide::Auto;
        for item in crate::core::plan_hunk_rows(rows, |_, r| expand && r.kind == RowKind::Mod) {
            let r = &rows[item.row_idx];
            render_row_line(
                line_buf,
                r,
                theme,
                width,
                styled_prefixes,
                item.mod_side,
                item.group_glyph,
                ln_w,
                true,
                row_gutter_side,
            );
            flush_optimized_lines(line_buf, out);
            if item.mod_side != Some(ModSide::Del)
                && let Some(notes) = row_notes.get(&(start_idx + item.row_idx))
            {
                for note in notes {
                    emit_note(note, line_buf, out);
                }
            }
        }
    };

    for note in &banner_notes {
        emit_note(note, &mut line_buf, &mut out);
    }

    let mut row_idx = 0;
    for (hi, h) in file.hunks.iter().enumerate() {
        emit_hunk_divider(hi, h, &mut line_buf, &mut out);
        let row_gutter_side = match gutter_side {
            GutterSide::Auto if is_pure_deletion_hunk(h) => GutterSide::Left,
            other => other,
        };
        emit_slice(&h.rows, row_idx, row_gutter_side, &mut line_buf, &mut out);
        row_idx += h.rows.len();
    }

    out
}

/// Render complete pipeline output in raw mode: flat green/red text with no
/// subword highlighting and no mod rows, equivalent to the TUI's `R` (raw diff)
/// toggle.
pub fn render_raw_pipeline_output(output: &PipelineOutput, theme: &DiffuseTheme) -> String {
    render_raw_pipeline_output_with_width(output, theme, DEFAULT_CALLOUT_WIDTH)
}

/// Render complete pipeline output in raw mode with a custom note wrapping
/// width.
pub fn render_raw_pipeline_output_with_width(
    output: &PipelineOutput,
    theme: &DiffuseTheme,
    width: usize,
) -> String {
    let total = output.files.len();
    let render_one = |fi: usize, f: &OutputFile| {
        render_raw_file_diff_with_width(
            f,
            Some(Badge {
                idx: fi,
                total: Some(total),
            }),
            theme,
            width,
        )
    };
    let mut out =
        if rayon::current_thread_index().is_none() && total >= PARALLEL_PAGER_FILE_THRESHOLD {
            use rayon::prelude::*;
            let chunks: Vec<String> = crate::ui_pool().install(|| {
                output
                    .files
                    .par_iter()
                    .enumerate()
                    .map(|(fi, f)| render_one(fi, f))
                    .collect()
            });
            let total_bytes: usize = chunks.iter().map(String::len).sum();
            let mut buf = String::with_capacity(total_bytes + 4);
            for chunk in chunks {
                buf.push_str(&chunk);
            }
            buf
        } else {
            let mut buf = String::new();
            for (fi, f) in output.files.iter().enumerate() {
                buf.push_str(&render_one(fi, f));
            }
            buf
        };
    out.push_str("\x1b[0m");
    out
}

/// Render a single file's diff in raw mode: flat green/red text on default
/// black background, colorized number gutter, only - and + rows (no mod rows),
/// and `@@` hunk headers, equivalent to the TUI's `R` toggle.
pub fn render_raw_file_diff(
    file: &OutputFile,
    badge: Option<Badge>,
    theme: &DiffuseTheme,
) -> String {
    render_raw_file_diff_with_width(file, badge, theme, DEFAULT_CALLOUT_WIDTH)
}

/// Render a single file's diff in raw mode with a custom width. Review
/// notes never render here: raw mode is plain unified diff, so notes stay
/// in the rich renderer and the interactive reviewer.
pub fn render_raw_file_diff_with_width(
    file: &OutputFile,
    _badge: Option<Badge>,
    theme: &DiffuseTheme,
    _width: usize,
) -> String {
    let hunks = if !file.raw_hunks.is_empty() {
        &file.raw_hunks
    } else {
        &file.hunks
    };
    let total_rows: usize = hunks.iter().map(|h| h.rows.len() + 1).sum();
    let mut out = String::with_capacity(total_rows * 128 + 256);
    let mut line_buf = String::with_capacity(512);

    let _ = write_raw_file_header(&mut line_buf, file, theme);
    flush_optimized_lines(&mut line_buf, &mut out);

    for h in hunks {
        let sep_text = format!(
            "@@ -{},{} +{},{} @@",
            h.old_start, h.old_count, h.new_start, h.new_count
        );
        let _ = write_raw_hunk_header(&mut line_buf, &sep_text, theme);
        line_buf.push('\n');
        flush_optimized_lines(&mut line_buf, &mut out);

        for r in &h.rows {
            let pfx = styled_prefix_spans(
                r.kind, r.mov_side, None, None, r.group, r.new_line, r.old_line, &r.runs, true,
                None, theme,
            );
            let text = r.text();
            let _ = write_raw_row(
                &mut line_buf,
                r.kind,
                &pfx,
                &text,
                false,
                false,
                true,
                theme,
            );
            line_buf.push('\n');
            flush_optimized_lines(&mut line_buf, &mut out);
        }
    }

    out
}

#[cfg(test)]
mod tests;
