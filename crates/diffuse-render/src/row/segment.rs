//! Diff row segment rendering with ANSI styling, background tinting, and column
//! slicing.

use std::{borrow::Cow, fmt, fmt::Write};
use unicode_segmentation::UnicodeSegmentation;

use super::{
    gutter::{is_left_active, is_right_active, write_gutter_prefix},
    text::{
        display_text, expand_runs_tabs, expand_tabs, grapheme_sum_width, slice_by_visual_width,
    },
};
use crate::{
    ansi::{Color, ColorExt},
    core::{
        lcs::char_slice,
        merge::RunKind,
        parse::{RowKind, Spans},
        wire::{ModSide, MovSide, OutputRow, OutputRun},
    },
    span::{StyledSpan, pad_spans, spans_width, write_span_token, write_styled_slice},
    theme::{Cursor, DiffKind, DiffuseTheme, FocusCategory},
    width::{display_width, grapheme_width, is_printable_ascii},
};

/// Write a background escape, optionally skipping emission when `dedup_bg` is
/// enabled and the effective background already matches `cur_bg`.
#[inline]
fn write_opt_bg_tracked<W: Write>(
    out: &mut W,
    bg: Option<Color>,
    dedup_bg: bool,
    cur_bg: &mut Option<Color>,
) -> fmt::Result {
    let Some(color) = bg.filter(|color| *color != Color::Primary) else {
        return Ok(());
    };
    if dedup_bg && *cur_bg == Some(color) {
        return Ok(());
    }
    color.write_bg(out)?;
    *cur_bg = Some(color);
    Ok(())
}

/// Incremental visual-width accumulator over an emitted sequence of text
/// slices, matching `display_width(&expand_tabs(&strip_ansi(..), 4))` with a
/// zero-allocation fast path when no tabs, embedded escapes, or cross-slice
/// non-ASCII boundaries occur.
struct StreamWidth {
    width: usize,
    prev_ended_non_ascii: bool,
    needs_concat: bool,
}

impl StreamWidth {
    #[inline]
    fn new() -> Self {
        Self {
            width: 0,
            prev_ended_non_ascii: false,
            needs_concat: false,
        }
    }

    #[inline]
    fn push(&mut self, text: &str) {
        if self.needs_concat {
            return;
        }
        let bytes = text.as_bytes();
        if bytes.is_empty() {
            return;
        }
        if bytes.iter().all(|&b| (0x20..0x7f).contains(&b)) {
            self.width += bytes.len();
            self.prev_ended_non_ascii = false;
            return;
        }
        let starts_non_ascii = bytes[0] >= 0x80;
        if (self.prev_ended_non_ascii && starts_non_ascii)
            || bytes.contains(&b'\t')
            || bytes.contains(&0x1b)
        {
            self.needs_concat = true;
            return;
        }
        self.width += display_width(text);
        self.prev_ended_non_ascii = bytes[bytes.len() - 1] >= 0x80;
    }

    fn finish<'a>(self, parts: impl Iterator<Item = &'a str>) -> usize {
        if !self.needs_concat {
            return self.width;
        }
        let mut plain = String::new();
        for text in parts {
            if text.contains('\x1b') {
                plain.push_str(&crate::ansi::strip_ansi(text));
            } else {
                plain.push_str(text);
            }
        }
        let exp = expand_tabs(&plain, 4);
        display_width(&exp)
    }
}

/// Computes the exact visual column width of the concatenated plain text of
/// `prefix` and `body`, matching `display_width(&expand_tabs(&strip_ansi(..),
/// 4))`.
fn emitted_spans_visual_width(prefix: &[StyledSpan], body: &[StyledSpan]) -> usize {
    let mut acc = StreamWidth::new();
    for span in prefix.iter().chain(body.iter()) {
        acc.push(&span.text);
    }
    acc.finish(prefix.iter().chain(body.iter()).map(|s| s.text.as_str()))
}

/// Check whether a row consists solely of common/context runs.
/// Addition rows added in diffs are never treated as context rows.
#[inline]
pub fn is_common_only_row(_kind: RowKind, _runs: &[OutputRun]) -> bool {
    false
}

/// Check if a mod row is a pure deletion (e.g. whitespace-only additions).
pub fn is_pure_deletion_mod(spans: &Spans, text: &str) -> bool {
    spans.add.iter().all(|&(s, e)| {
        if s <= e {
            char_slice(text, s, e).trim().is_empty()
        } else {
            true
        }
    })
}

/// Effective row kind for styling: an expanded or side-by-side half of a
/// [`RowKind::Mod`] row styles as [`RowKind::Del`] or [`RowKind::Add`] rather
/// than [`RowKind::Mod`]. Indentation-only [`RowKind::Ctx`] rows retain
/// [`RowKind::Ctx`] even when split across panes with a `mod_side` filter.
#[inline]
const fn effective_row_kind(kind: RowKind, mod_side: Option<ModSide>) -> RowKind {
    match (kind, mod_side) {
        (RowKind::Mod, Some(ModSide::Del)) => RowKind::Del,
        (RowKind::Mod, Some(ModSide::Add)) => RowKind::Add,
        _ => kind,
    }
}

/// Whether a token run is included in a row segment given its move/mod side.
#[inline]
pub(crate) fn run_included_for_segment(
    mov_side: Option<MovSide>,
    mod_side: Option<ModSide>,
    tok_kind: RunKind,
) -> bool {
    match (mov_side, mod_side) {
        (Some(MovSide::Src), _) | (_, Some(ModSide::Del)) => !tok_kind.is_add_like(),
        (Some(MovSide::Tgt), _) | (_, Some(ModSide::Add)) => !tok_kind.is_del_like(),
        _ => true,
    }
}

/// True when an old-side-only row (`Del`, `MovSrc`, or the `Del` half of a
/// split/expanded `Mod`) carries no inline highlights (`Ctx` or `MovedSrc`),
/// so the whole body renders in its flat row foreground without strikethrough.
#[inline]
pub(crate) fn is_plain_old_side(
    kind: RowKind,
    mov_side: Option<MovSide>,
    mod_side: Option<ModSide>,
    runs: &[OutputRun],
) -> bool {
    (effective_row_kind(kind, mod_side) == RowKind::Del || mov_side == Some(MovSide::Src))
        && !runs
            .iter()
            .any(|t| matches!(t.kind, RunKind::Ctx | RunKind::MovedSrc))
}

/// Write a single slice/segment of a row with full ANSI styling directly to a
/// buffer. Style decisions come from [`row_segment_spans`]; this keeps the
/// exact emission skeleton (lead background, gutter prefix, per-run
/// backgrounds, trail background) so output stays byte-identical.
/// `is_continuation` selects the wrapped-segment prefix spelling (no
/// italic-off quirks, as on the ANSI path).
#[allow(clippy::too_many_arguments)]
pub fn write_row_segment<W: Write>(
    out: &mut W,
    text: &str,
    is_peer_row: bool,
    kind: RowKind,
    mov_side: Option<MovSide>,
    mod_side: Option<ModSide>,
    runs: &[OutputRun],
    seg_start: usize,
    seg_end: usize,
    prefix: &[StyledSpan],
    is_continuation: bool,
    selected: bool,
    band: bool,
    col_offset: usize,
    word_diff: bool,
    syntax_on: bool,
    theme: &DiffuseTheme,
) -> fmt::Result {
    write_row_segment_with_width(
        out,
        text,
        is_peer_row,
        kind,
        mov_side,
        mod_side,
        runs,
        seg_start,
        seg_end,
        prefix,
        is_continuation,
        selected,
        band,
        col_offset,
        word_diff,
        syntax_on,
        theme,
        false,
    )
    .map(|_| ())
}

/// Same as [`write_row_segment`], returning the rendered visual column width so
/// callers can right-pad without stripping ANSI escapes from the emitted line.
/// When `dedup_bg` is `true`, redundant consecutive background escapes are
/// omitted on the fly (producing identical output after `optimize_ansi`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn write_row_segment_with_width<W: Write>(
    out: &mut W,
    text: &str,
    is_peer_row: bool,
    kind: RowKind,
    mov_side: Option<MovSide>,
    mod_side: Option<ModSide>,
    runs: &[OutputRun],
    seg_start: usize,
    seg_end: usize,
    prefix: &[StyledSpan],
    is_continuation: bool,
    selected: bool,
    band: bool,
    col_offset: usize,
    word_diff: bool,
    syntax_on: bool,
    theme: &DiffuseTheme,
    dedup_bg: bool,
) -> Result<usize, fmt::Error> {
    let ctx_tinted = theme.palette[Cursor::Rest][DiffKind::Ctx].surface.bg != Color::Primary;
    // Mirrors the old `prefix.starts_with("\\x1b")` probe: a prefix with
    // no foreground color carries no escapes.
    let has_styled_prefix = prefix
        .iter()
        .any(|span| span.fg.is_some_and(|color| color != Color::Primary))
        || selected
        || band
        || ctx_tinted;
    let is_ctx = matches!(kind, RowKind::Ctx) || is_common_only_row(kind, runs);
    let effective_kind = effective_row_kind(kind, mod_side);
    let has_trail_bg = selected || band || !is_ctx || ctx_tinted;
    let is_mov_src = mov_side == Some(MovSide::Src);
    let is_del_num = effective_kind == RowKind::Del || is_mov_src;
    let mid_italic_off = is_del_num && !is_continuation;
    let mut cur_bg: Option<Color> = None;

    // Zero-allocation fast path for full (unwrapped, un-offset) rows: streams
    // prefix + runs directly into `out` without allocating `Vec<StyledSpan>` or
    // copying run strings.
    let is_full_row = seg_start == 0 && seg_end == usize::MAX && col_offset == 0;
    if is_full_row {
        let is_mov_tgt = mov_side == Some(MovSide::Tgt);
        let is_del_row = !is_ctx && effective_kind == RowKind::Del;
        let is_mod_row = effective_kind == RowKind::Mod;

        let band_bg = theme.palette[Cursor::Row].band.bg;
        let ctx_cursor_bg = theme.palette[Cursor::Row][DiffKind::Ctx].surface.bg;
        let ctx_tint_bg = theme.palette[Cursor::Rest][DiffKind::Ctx].surface.bg;

        let s_mod = theme.row_style(RowKind::Mod);
        let s_del = theme.row_style(RowKind::Del);
        let s_add = theme.row_style(RowKind::Add);
        let s_movsrc = theme.row_style_for_diff(DiffKind::MovSrc);
        let s_movtgt = theme.row_style_for_diff(DiffKind::MovTgt);

        let line_bg = if is_ctx {
            if selected {
                Some(ctx_cursor_bg)
            } else if band {
                Some(band_bg)
            } else {
                Some(ctx_tint_bg)
            }
        } else if is_mod_row {
            if selected {
                Some(s_mod.cursor_bg)
            } else if band {
                Some(band_bg)
            } else {
                Some(s_mod.tint_bg)
            }
        } else if is_mov_src {
            if selected {
                Some(s_movsrc.cursor_bg)
            } else if band {
                Some(band_bg)
            } else {
                Some(s_movsrc.tint_bg)
            }
        } else if is_mov_tgt {
            if selected {
                Some(s_movtgt.cursor_bg)
            } else if band {
                Some(band_bg)
            } else {
                Some(s_movtgt.tint_bg)
            }
        } else if is_del_row {
            if selected {
                Some(s_del.cursor_bg)
            } else if band {
                Some(band_bg)
            } else {
                Some(s_del.tint_bg)
            }
        } else if selected {
            Some(s_add.cursor_bg)
        } else if band {
            Some(band_bg)
        } else {
            Some(s_add.tint_bg)
        };

        let word_bg = if selected {
            s_mod.fill_cursor_bg
        } else {
            s_mod.fill_bg
        };
        let del_bg = s_del.fill_bg;
        let del_fg = s_del.fg;
        let del_fill_fg = s_del.fill_fg;
        let movsrc_bg = s_movsrc.fill_bg;
        let movsrc_fg = s_movsrc.fg;
        let movsrc_fill_fg = s_movsrc.fill_fg;

        let has_subwords = runs.iter().any(|t| t.kind == RunKind::Add)
            && runs.iter().any(|t| t.kind != RunKind::Add);
        let is_expansion_add = kind == RowKind::Add && is_peer_row;

        let run_included =
            |tok_kind: RunKind| run_included_for_segment(mov_side, mod_side, tok_kind);

        if has_styled_prefix {
            write_opt_bg_tracked(out, line_bg, dedup_bg, &mut cur_bg)?;
        }
        write_gutter_prefix(out, prefix, mid_italic_off, !is_continuation)?;

        let mut width_acc = StreamWidth::new();
        for p in prefix {
            if p.text.contains('\x1b') {
                cur_bg = None;
            }
            width_acc.push(&p.text);
        }

        let is_plain_del = is_plain_old_side(kind, mov_side, mod_side, runs);
        let filtered_empty = !runs.iter().any(|r| run_included(r.kind));

        if is_plain_del || filtered_empty {
            let fg = if is_plain_del {
                Some(if is_mov_src { movsrc_fg } else { del_fg })
            } else {
                None
            };
            write_opt_bg_tracked(out, line_bg, dedup_bg, &mut cur_bg)?;
            write_styled_slice(out, text, fg, false, None)?;
            if text.contains('\x1b') {
                cur_bg = None;
            }
            if !is_plain_del && !runs.is_empty() {
                write_opt_bg_tracked(out, line_bg, dedup_bg, &mut cur_bg)?;
            }
            width_acc.push(text);
            if has_trail_bg {
                write_opt_bg_tracked(out, line_bg, dedup_bg, &mut cur_bg)?;
            }
            return Ok(width_acc.finish(
                prefix
                    .iter()
                    .map(|p| p.text.as_str())
                    .chain(std::iter::once(text)),
            ));
        }

        for tok in runs {
            if !run_included(tok.kind) || tok.text.is_empty() {
                continue;
            }
            let bg = match tok.kind {
                RunKind::Del if kind != RowKind::Del => del_bg,
                RunKind::MovedSrc if !is_mov_src => movsrc_bg,
                RunKind::Add
                    if is_mod_row
                        || has_subwords
                        || is_expansion_add
                        || mod_side == Some(ModSide::Add) =>
                {
                    word_bg
                }
                _ => line_bg,
            };
            let is_struck = match tok.kind {
                RunKind::Del => kind != RowKind::Del,
                RunKind::MovedSrc => !is_mov_src,
                _ => false,
            };
            let (fg, strikethrough, sgr) = if is_struck {
                let struck_fg = if tok.kind == RunKind::MovedSrc {
                    movsrc_fill_fg
                } else {
                    del_fill_fg
                };
                (Some(struck_fg), true, None)
            } else if is_del_row && tok.kind != RunKind::Add {
                (Some(del_fg), false, None)
            } else if is_mov_src && tok.kind != RunKind::Add {
                (Some(movsrc_fg), false, None)
            } else if !syntax_on {
                (None, false, None)
            } else if is_mov_tgt && (!has_subwords || tok.kind != RunKind::Add) {
                (
                    theme.token_fg_for_diff(tok.color, DiffKind::MovTgt),
                    false,
                    tok.sgr,
                )
            } else {
                (
                    theme.token_fg(tok.color, effective_kind, tok.kind),
                    false,
                    tok.sgr,
                )
            };

            write_opt_bg_tracked(out, bg, dedup_bg, &mut cur_bg)?;
            write_styled_slice(out, &tok.text, fg, strikethrough, sgr)?;
            if tok.text.contains('\x1b') {
                cur_bg = None;
            }
            if sgr.is_some() || !strikethrough {
                write_opt_bg_tracked(out, bg, dedup_bg, &mut cur_bg)?;
            }
            width_acc.push(&tok.text);
        }

        if has_trail_bg {
            write_opt_bg_tracked(out, line_bg, dedup_bg, &mut cur_bg)?;
        }
        return Ok(width_acc.finish(
            prefix.iter().map(|p| p.text.as_str()).chain(
                runs.iter()
                    .filter(|t| run_included(t.kind) && !t.text.is_empty())
                    .map(|t| t.text.as_ref()),
            ),
        ));
    }

    let row = row_segment_spans(
        text,
        is_peer_row,
        kind,
        mov_side,
        mod_side,
        runs,
        seg_start,
        seg_end,
        prefix.to_vec(),
        selected,
        band,
        col_offset,
        word_diff,
        syntax_on,
        theme,
    );
    if has_styled_prefix {
        write_opt_bg_tracked(out, row.line_bg, dedup_bg, &mut cur_bg)?;
    }
    write_gutter_prefix(out, prefix, mid_italic_off, !is_continuation)?;
    for p in prefix {
        if p.text.contains('\x1b') {
            cur_bg = None;
        }
    }
    let body = &row.spans[prefix.len()..];
    // Fast-path conditions mirror `row_segment_spans`: plain old-side rows and
    // run-less rows render one body span with no trailing background.
    let is_plain_del = is_plain_old_side(kind, mov_side, mod_side, runs);
    let body_empty = runs.is_empty();
    let emitted_body = if is_plain_del || body_empty {
        if let Some(span) = body.first() {
            write_opt_bg_tracked(out, span.bg, dedup_bg, &mut cur_bg)?;
            write_span_token(out, span)?;
            if span.text.contains('\x1b') {
                cur_bg = None;
            }
            &body[..1]
        } else {
            &body[..0]
        }
    } else {
        for span in body {
            write_opt_bg_tracked(out, span.bg, dedup_bg, &mut cur_bg)?;
            write_span_token(out, span)?;
            if span.text.contains('\x1b') {
                cur_bg = None;
            }
            // Deletion-run spans close without a trailing background, as
            // on the ANSI path; every other run repaints its background.
            if span.sgrs.is_some() || !span.strikethrough {
                write_opt_bg_tracked(out, span.bg, dedup_bg, &mut cur_bg)?;
            }
        }
        body
    };
    if has_trail_bg {
        write_opt_bg_tracked(out, row.line_bg, dedup_bg, &mut cur_bg)?;
    }
    Ok(emitted_spans_visual_width(prefix, emitted_body))
}

/// Render a single slice/segment of a row with full ANSI styling.
/// Style decisions come from [`row_segment_spans`]; emission keeps the
/// exact skeleton so output stays byte-identical.
#[allow(clippy::too_many_arguments)]
pub fn render_row_segment(
    text: &str,
    is_peer_row: bool,
    kind: RowKind,
    mov_side: Option<MovSide>,
    runs: &[OutputRun],
    seg_start: usize,
    seg_end: usize,
    prefix: &[StyledSpan],
    is_continuation: bool,
    selected: bool,
    band: bool,
    col_offset: usize,
    word_diff: bool,
    syntax_on: bool,
    theme: &DiffuseTheme,
) -> String {
    let mut out = String::with_capacity(text.len() + 64);
    let _ = write_row_segment(
        &mut out,
        text,
        is_peer_row,
        kind,
        mov_side,
        None,
        runs,
        seg_start,
        seg_end,
        prefix,
        is_continuation,
        selected,
        band,
        col_offset,
        word_diff,
        syntax_on,
        theme,
    );
    out
}

#[allow(clippy::too_many_arguments)]
pub fn render_row_segment_with_mod_side(
    text: &str,
    is_peer_row: bool,
    kind: RowKind,
    mov_side: Option<MovSide>,
    mod_side: Option<ModSide>,
    runs: &[OutputRun],
    seg_start: usize,
    seg_end: usize,
    prefix: &[StyledSpan],
    is_continuation: bool,
    selected: bool,
    band: bool,
    col_offset: usize,
    word_diff: bool,
    syntax_on: bool,
    theme: &DiffuseTheme,
) -> String {
    let mut out = String::with_capacity(text.len() + 64);
    let _ = write_row_segment(
        &mut out,
        text,
        is_peer_row,
        kind,
        mov_side,
        mod_side,
        runs,
        seg_start,
        seg_end,
        prefix,
        is_continuation,
        selected,
        band,
        col_offset,
        word_diff,
        syntax_on,
        theme,
    );
    out
}

/// A row segment as ordered styled spans plus its resolved line background:
/// the span-native twin of [`render_row_segment`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowSegmentLine {
    /// Ordered styled spans covering the segment window, prefix first.
    pub spans: Vec<StyledSpan>,
    /// Resolved line background ([`None`] inherits the canvas). The prefix
    /// and any padding ride on it, exactly as the ANSI lead and trail
    /// backgrounds.
    pub line_bg: Option<Color>,
}

/// Build the span-native twin of [`render_row_segment`]: identical text,
/// foregrounds, backgrounds, and modifiers as ordered [`StyledSpan`]s, so
/// the Ratatui grid path renders without an ANSI round-trip. Branching
/// mirrors [`write_row_segment`] arm-for-arm (including tab expansion,
/// column-offset mapping, and the full-row fast path); the ANSI function
/// stays the canonical batch serializer.
#[allow(clippy::too_many_arguments)]
pub fn row_segment_spans(
    text: &str,
    is_peer_row: bool,
    kind: RowKind,
    mov_side: Option<MovSide>,
    mod_side: Option<ModSide>,
    runs: &[OutputRun],
    seg_start: usize,
    seg_end: usize,
    prefix: Vec<StyledSpan>,
    selected: bool,
    band: bool,
    col_offset: usize,
    word_diff: bool,
    syntax_on: bool,
    theme: &DiffuseTheme,
) -> RowSegmentLine {
    row_segment_spans_for_focus(
        text,
        is_peer_row,
        kind,
        mov_side,
        mod_side,
        runs,
        seg_start,
        seg_end,
        prefix,
        selected.then_some(FocusCategory::Cursor),
        band,
        col_offset,
        word_diff,
        syntax_on,
        theme,
    )
}

/// Same as [`row_segment_spans`], resolving row highlight from `row_focus`
/// (`Some(Cursor)` / `Some(Hover)` or `None`).
#[allow(clippy::too_many_arguments)]
pub fn row_segment_spans_for_focus(
    text: &str,
    is_peer_row: bool,
    kind: RowKind,
    mov_side: Option<MovSide>,
    mod_side: Option<ModSide>,
    runs: &[OutputRun],
    seg_start: usize,
    seg_end: usize,
    prefix: Vec<StyledSpan>,
    row_focus: Option<FocusCategory>,
    band: bool,
    col_offset: usize,
    word_diff: bool,
    syntax_on: bool,
    theme: &DiffuseTheme,
) -> RowSegmentLine {
    let is_ctx = matches!(kind, RowKind::Ctx) || is_common_only_row(kind, runs);
    let effective_kind = effective_row_kind(kind, mod_side);
    let is_mov_src = mov_side == Some(MovSide::Src);
    let is_mov_tgt = mov_side == Some(MovSide::Tgt);
    let is_del_row = !is_ctx && effective_kind == RowKind::Del;
    let is_mod_row = effective_kind == RowKind::Mod;

    let focus_cat = row_focus.unwrap_or(FocusCategory::Cursor);
    let is_focused = row_focus.is_some();

    let band_bg = theme.palette[Cursor::Row].band.bg;
    let ctx_cursor_bg = theme.palette.tier_for(focus_cat, Cursor::Row)[DiffKind::Ctx]
        .surface
        .bg;
    let ctx_tint_bg = theme.palette[Cursor::Rest][DiffKind::Ctx].surface.bg;

    let s_mod = theme.row_style_for_focus(focus_cat, DiffKind::Mod);
    let s_del = theme.row_style_for_focus(focus_cat, DiffKind::Del);
    let s_add = theme.row_style_for_focus(focus_cat, DiffKind::Add);
    let s_movsrc = theme.row_style_for_focus(focus_cat, DiffKind::MovSrc);
    let s_movtgt = theme.row_style_for_focus(focus_cat, DiffKind::MovTgt);

    let line_bg = if is_ctx {
        if is_focused {
            Some(ctx_cursor_bg)
        } else if band {
            Some(band_bg)
        } else {
            Some(ctx_tint_bg)
        }
    } else if is_mod_row {
        if is_focused {
            Some(s_mod.cursor_bg)
        } else if band {
            Some(band_bg)
        } else {
            Some(s_mod.tint_bg)
        }
    } else if is_mov_src {
        if is_focused {
            Some(s_movsrc.cursor_bg)
        } else if band {
            Some(band_bg)
        } else {
            Some(s_movsrc.tint_bg)
        }
    } else if is_mov_tgt {
        if is_focused {
            Some(s_movtgt.cursor_bg)
        } else if band {
            Some(band_bg)
        } else {
            Some(s_movtgt.tint_bg)
        }
    } else if is_del_row {
        if is_focused {
            Some(s_del.cursor_bg)
        } else if band {
            Some(band_bg)
        } else {
            Some(s_del.tint_bg)
        }
    } else if is_focused {
        Some(s_add.cursor_bg)
    } else if band {
        Some(band_bg)
    } else {
        Some(s_add.tint_bg)
    };

    let word_bg = if is_focused {
        s_mod.fill_cursor_bg
    } else {
        s_mod.fill_bg
    };
    let del_bg = s_del.fill_bg;
    let del_fg = s_del.fg;
    let del_fill_fg = s_del.fill_fg;
    let movsrc_bg = s_movsrc.fill_bg;
    let movsrc_fg = s_movsrc.fg;
    let movsrc_fill_fg = s_movsrc.fill_fg;

    let mut spans: Vec<StyledSpan> = prefix;
    for span in &mut spans {
        span.bg = line_bg;
    }

    let has_subwords =
        runs.iter().any(|t| t.kind == RunKind::Add) && runs.iter().any(|t| t.kind != RunKind::Add);
    let is_expansion_add = kind == RowKind::Add && is_peer_row;

    let filtered_runs: Vec<OutputRun>;
    let runs: &[OutputRun] = match (mov_side, mod_side) {
        (Some(MovSide::Src), _) | (_, Some(ModSide::Del)) => {
            filtered_runs = runs
                .iter()
                .filter(|t| !t.kind.is_add_like())
                .cloned()
                .collect();
            &filtered_runs
        }
        (Some(MovSide::Tgt), _) | (_, Some(ModSide::Add)) => {
            filtered_runs = runs
                .iter()
                .filter(|t| !t.kind.is_del_like())
                .cloned()
                .collect();
            &filtered_runs
        }
        _ => runs,
    };

    let base_bg = |tok_kind: RunKind| -> Option<Color> {
        match tok_kind {
            RunKind::Del if kind != RowKind::Del => del_bg,
            RunKind::MovedSrc if !is_mov_src => movsrc_bg,
            RunKind::Add
                if is_mod_row
                    || has_subwords
                    || is_expansion_add
                    || mod_side == Some(ModSide::Add) =>
            {
                word_bg
            }
            _ => line_bg,
        }
    };

    let is_struck_tok = |tok_kind: RunKind| -> bool {
        match tok_kind {
            RunKind::Del => kind != RowKind::Del,
            RunKind::MovedSrc => !is_mov_src,
            _ => false,
        }
    };

    let token_span_for = |tok: &OutputRun, piece: &str| -> StyledSpan {
        if is_mov_tgt && (!has_subwords || tok.kind != RunKind::Add) {
            theme.token_span_for_diff(tok.color, piece, DiffKind::MovTgt, tok.sgr)
        } else {
            theme.token_span(tok.color, piece, effective_kind, tok.kind, tok.sgr)
        }
    };

    let style_run = |tok: &OutputRun, piece: String| -> StyledSpan {
        let bg = base_bg(tok.kind);
        if is_struck_tok(tok.kind) {
            let struck_fg = if tok.kind == RunKind::MovedSrc {
                movsrc_fill_fg
            } else {
                del_fill_fg
            };
            StyledSpan {
                text: piece,
                fg: Some(struck_fg),
                bg,
                bold: false,
                dim: false,
                italic: false,
                underline: false,
                strikethrough: true,
                sgrs: None,
            }
        } else if is_del_row && tok.kind != RunKind::Add {
            StyledSpan::styled(piece, Some(del_fg), bg)
        } else if is_mov_src && tok.kind != RunKind::Add {
            StyledSpan::styled(piece, Some(movsrc_fg), bg)
        } else if !syntax_on {
            StyledSpan::styled(piece, None, bg)
        } else {
            let mut span = token_span_for(tok, &piece);
            span.bg = bg;
            span
        }
    };

    let is_full_row = seg_start == 0 && seg_end == usize::MAX && col_offset == 0;

    let (runs_storage, runs): (Option<Vec<OutputRun>>, &[OutputRun]) =
        if !is_full_row && runs.iter().any(|r| r.text.contains('\t')) {
            let exp = expand_runs_tabs(runs, 4);
            (Some(exp), &[])
        } else {
            (None, runs)
        };
    let runs = runs_storage.as_deref().unwrap_or(runs);

    let exp_text = if !is_full_row && text.contains('\t') {
        Cow::Owned(expand_tabs(text, 4).into_owned())
    } else {
        Cow::Borrowed(text)
    };
    let text = exp_text.as_ref();

    if is_plain_old_side(kind, mov_side, mod_side, runs) {
        let body = if is_full_row {
            text.to_string()
        } else {
            let disp = display_text(text, is_peer_row, kind, runs, col_offset, word_diff);
            slice_by_visual_width(&disp, seg_start, seg_end.saturating_sub(seg_start)).into_owned()
        };
        // Deletion and plain MovSrc rows render as plain filled text: no
        // strikethrough (the strike is reserved for inline deletion/moved-out
        // spans inside mod/edited rows).
        let plain_fg = if is_mov_src { movsrc_fg } else { del_fg };
        spans.push(StyledSpan {
            text: body,
            fg: Some(plain_fg),
            bg: line_bg,
            bold: false,
            dim: false,
            italic: false,
            underline: false,
            strikethrough: false,
            sgrs: None,
        });
        return RowSegmentLine { spans, line_bg };
    }

    if runs.is_empty() {
        let body = if is_full_row {
            text.to_string()
        } else {
            let disp = display_text(text, is_peer_row, kind, runs, col_offset, word_diff);
            slice_by_visual_width(&disp, seg_start, seg_end.saturating_sub(seg_start)).into_owned()
        };
        spans.push(StyledSpan::styled(body, None, line_bg));
        return RowSegmentLine { spans, line_bg };
    }

    if is_full_row {
        for tok in runs {
            if tok.text.is_empty() {
                continue;
            }
            spans.push(style_run(tok, tok.text.to_string()));
        }
        return RowSegmentLine { spans, line_bg };
    }

    let skipped_visual: usize = if col_offset == 0 {
        0
    } else {
        runs.iter()
            .flat_map(|tok| tok.text.graphemes(true))
            .take(col_offset)
            .map(grapheme_width)
            .sum()
    };
    let mut pos = 0usize;
    for tok in runs {
        let ascii = is_printable_ascii(&tok.text);
        let tok_width: usize = if ascii {
            tok.text.len()
        } else {
            grapheme_sum_width(&tok.text)
        };
        let tok_start = pos;
        let tok_end = pos + tok_width;
        pos = tok_end;

        let d_start = tok_start.saturating_sub(skipped_visual);
        let d_end = tok_end.saturating_sub(skipped_visual);
        if d_end <= seg_start || d_start >= seg_end {
            continue;
        }

        let s = seg_start.max(d_start);
        let e = seg_end.min(d_end);
        let sub_piece = if ascii {
            let start = (s + skipped_visual)
                .saturating_sub(tok_start)
                .min(tok.text.len());
            let end = start
                .saturating_add(e.saturating_sub(s))
                .min(tok.text.len());
            tok.text[start..end].to_string()
        } else {
            slice_by_visual_width(
                &tok.text,
                (s + skipped_visual).saturating_sub(tok_start),
                e.saturating_sub(s),
            )
            .into_owned()
        };
        if sub_piece.is_empty() {
            continue;
        }

        spans.push(style_run(tok, sub_piece));
    }

    RowSegmentLine { spans, line_bg }
}

/// Write a slice of styled spans to an ANSI writer, updating background
/// escapes only when the background changes and resetting at the end.
pub fn write_spans_ansi<W: Write>(out: &mut W, spans: &[StyledSpan]) -> fmt::Result {
    let mut cur_bg: Option<Color> = None;
    for span in spans {
        let effective_bg = span.bg.filter(|c| *c != Color::Primary);
        if effective_bg != cur_bg {
            match effective_bg {
                Some(color) => color.write_bg(out)?,
                None => out.write_str(crate::ansi::BG_RESET)?,
            }
            cur_bg = effective_bg;
        }
        write_span_token(out, span)?;
    }
    if cur_bg.is_some() {
        out.write_str(crate::ansi::BG_RESET)?;
    }
    Ok(())
}

/// Visual segment count for text wrapped to `cols` columns, optionally
/// accounting for a horizontal scroll column offset.
#[inline]
pub fn pane_text_seg_count(text: &str, cols: usize, col_offset: usize) -> usize {
    let exp = expand_tabs(text, 4);
    let rem: &str = if col_offset > 0 {
        use unicode_segmentation::UnicodeSegmentation;
        match exp.grapheme_indices(true).nth(col_offset) {
            Some((start, _)) => &exp[start..],
            None => "",
        }
    } else {
        &exp
    };
    let len = display_width(rem);
    if len == 0 {
        1
    } else {
        len.div_ceil(cols.max(1))
    }
}

/// Calculate the visual line segment count for an [`OutputRow`] in side-by-side
/// layout given left and right pane column budgets and visual column scroll
/// offset.
pub fn side_by_side_row_seg_count(
    r: &OutputRow,
    left_cols: usize,
    right_cols: usize,
    col_offset: usize,
) -> usize {
    let l_segs = if is_left_active(r.kind, r.mov_side) {
        let len = super::text::runs_visual_width(
            &r.runs,
            super::text::RunProjection::Old,
            4,
            col_offset,
            true,
        );
        if len == 0 {
            1
        } else {
            len.div_ceil(left_cols.max(1))
        }
    } else {
        0
    };
    let r_segs = if is_right_active(r.kind, r.mov_side) {
        let len = super::text::runs_visual_width(
            &r.runs,
            super::text::RunProjection::New,
            4,
            col_offset,
            true,
        );
        if len == 0 {
            1
        } else {
            len.div_ceil(right_cols.max(1))
        }
    } else {
        0
    };
    l_segs.max(r_segs).max(1)
}

fn build_blank_pane_spans(
    pane_width: usize,
    mut prefix: Vec<StyledSpan>,
    blank_bg: Option<Color>,
) -> (Vec<StyledSpan>, Option<Color>) {
    for span in &mut prefix {
        span.bg = blank_bg;
    }
    let padded = pad_spans(prefix, pane_width, blank_bg);
    (padded, blank_bg)
}

#[allow(clippy::too_many_arguments)]
fn build_pane_segment_spans(
    text: &str,
    is_peer: bool,
    kind: RowKind,
    mov_side: Option<MovSide>,
    mod_side: Option<ModSide>,
    runs: &[OutputRun],
    seg_idx: usize,
    pane_width: usize,
    prefix: Vec<StyledSpan>,
    row_focus: Option<FocusCategory>,
    band: bool,
    col_offset: usize,
    word_diff: bool,
    syntax_on: bool,
    theme: &DiffuseTheme,
) -> (Vec<StyledSpan>, Option<Color>) {
    let gutter_w = spans_width(&prefix);
    let cols = pane_width.saturating_sub(gutter_w).max(1);
    let seg_start = seg_idx * cols;
    let seg_end = seg_start + cols;
    let line = row_segment_spans_for_focus(
        text, is_peer, kind, mov_side, mod_side, runs, seg_start, seg_end, prefix, row_focus, band,
        col_offset, word_diff, syntax_on, theme,
    );
    let padded = pad_spans(line.spans, pane_width, line.line_bg);
    (padded, line.line_bg)
}

/// Compose a side-by-side row segment consisting of the left (old / pre-image)
/// pane, a 1-column vertical divider (`│`), and the right (new / post-image)
/// pane.
#[allow(clippy::too_many_arguments)]
pub fn side_by_side_row_segment_spans(
    row: &OutputRow,
    s_idx: usize,
    left_width: usize,
    right_width: usize,
    left_prefix: Vec<StyledSpan>,
    right_prefix: Vec<StyledSpan>,
    selected: bool,
    band: bool,
    col_offset: usize,
    word_diff: bool,
    syntax_on: bool,
    theme: &DiffuseTheme,
) -> RowSegmentLine {
    side_by_side_row_segment_spans_for_focus(
        row,
        s_idx,
        left_width,
        right_width,
        left_prefix,
        right_prefix,
        selected.then_some(FocusCategory::Cursor),
        band,
        col_offset,
        word_diff,
        syntax_on,
        theme,
    )
}

/// Same as [`side_by_side_row_segment_spans`], resolving row highlight from
/// `row_focus` (`Some(Cursor)` / `Some(Hover)` or `None`).
#[allow(clippy::too_many_arguments)]
pub fn side_by_side_row_segment_spans_for_focus(
    row: &OutputRow,
    s_idx: usize,
    left_width: usize,
    right_width: usize,
    left_prefix: Vec<StyledSpan>,
    right_prefix: Vec<StyledSpan>,
    row_focus: Option<FocusCategory>,
    band: bool,
    col_offset: usize,
    word_diff: bool,
    syntax_on: bool,
    theme: &DiffuseTheme,
) -> RowSegmentLine {
    if left_width == 0 && right_width == 0 {
        return RowSegmentLine {
            spans: Vec::new(),
            line_bg: None,
        };
    }

    let ctx_bg = theme.palette[Cursor::Rest][DiffKind::Ctx].surface.bg;
    let blank_bg = match row_focus {
        Some(cat) => Some(theme.palette.tier_for(cat, Cursor::Row).band.bg),
        None if band => Some(theme.palette[Cursor::Row].band.bg),
        None => Some(ctx_bg),
    };

    let (left_spans, left_bg) = if left_width == 0 {
        (Vec::new(), None)
    } else if is_left_active(row.kind, row.mov_side) {
        let mod_side =
            if row.kind == RowKind::Mod || (row.kind == RowKind::Ctx && row.has_edit_runs()) {
                Some(ModSide::Del)
            } else {
                None
            };
        build_pane_segment_spans(
            &row.old_text(),
            row.is_peer(),
            row.kind,
            row.mov_side,
            mod_side,
            &row.runs,
            s_idx,
            left_width,
            left_prefix,
            row_focus,
            band,
            col_offset,
            word_diff,
            syntax_on,
            theme,
        )
    } else {
        build_blank_pane_spans(left_width, left_prefix, blank_bg)
    };

    let (right_spans, _right_bg) = if right_width == 0 {
        (Vec::new(), None)
    } else if is_right_active(row.kind, row.mov_side) {
        let mod_side =
            if row.kind == RowKind::Mod || (row.kind == RowKind::Ctx && row.has_edit_runs()) {
                Some(ModSide::Add)
            } else {
                None
            };
        build_pane_segment_spans(
            &row.new_text(),
            row.is_peer(),
            row.kind,
            row.mov_side,
            mod_side,
            &row.runs,
            s_idx,
            right_width,
            right_prefix,
            row_focus,
            band,
            col_offset,
            word_diff,
            syntax_on,
            theme,
        )
    } else {
        build_blank_pane_spans(right_width, right_prefix, blank_bg)
    };

    let line_bg = if row.kind == RowKind::Ctx {
        left_bg
    } else {
        blank_bg
    };

    let mut spans = Vec::with_capacity(left_spans.len() + right_spans.len() + 1);
    spans.extend(left_spans);

    if left_width > 0 && right_width > 0 {
        let divider_color = theme.palette[Cursor::Rest][DiffKind::Ctx]
            .syntax
            .table_border;
        spans.push(StyledSpan::styled("│", Some(divider_color), blank_bg));
    }

    spans.extend(right_spans);

    RowSegmentLine { spans, line_bg }
}

/// Write a side-by-side row segment directly to an ANSI output writer.
#[allow(clippy::too_many_arguments)]
pub fn write_side_by_side_row_segment<W: Write>(
    out: &mut W,
    row: &OutputRow,
    s_idx: usize,
    left_width: usize,
    right_width: usize,
    left_prefix: &[StyledSpan],
    right_prefix: &[StyledSpan],
    selected: bool,
    band: bool,
    col_offset: usize,
    word_diff: bool,
    syntax_on: bool,
    theme: &DiffuseTheme,
) -> fmt::Result {
    let seg_line = side_by_side_row_segment_spans(
        row,
        s_idx,
        left_width,
        right_width,
        left_prefix.to_vec(),
        right_prefix.to_vec(),
        selected,
        band,
        col_offset,
        word_diff,
        syntax_on,
        theme,
    );
    write_spans_ansi(out, &seg_line.spans)
}

/// Render a side-by-side row segment with ANSI escape sequences to a
/// [`String`].
#[allow(clippy::too_many_arguments)]
pub fn render_side_by_side_row_segment(
    row: &OutputRow,
    s_idx: usize,
    left_width: usize,
    right_width: usize,
    left_prefix: &[StyledSpan],
    right_prefix: &[StyledSpan],
    selected: bool,
    band: bool,
    col_offset: usize,
    word_diff: bool,
    syntax_on: bool,
    theme: &DiffuseTheme,
) -> String {
    let mut out = String::with_capacity(left_width + right_width + 64);
    let _ = write_side_by_side_row_segment(
        &mut out,
        row,
        s_idx,
        left_width,
        right_width,
        left_prefix,
        right_prefix,
        selected,
        band,
        col_offset,
        word_diff,
        syntax_on,
        theme,
    );
    out
}
