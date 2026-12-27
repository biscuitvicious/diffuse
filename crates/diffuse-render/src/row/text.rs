//! Visual column measurement, tab expansion, and display text slicing.

use std::borrow::Cow;
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    core::{
        merge::RunKind,
        parse::RowKind,
        wire::{ModSide, MovSide, OutputRow, OutputRun},
    },
    width::{char_width, display_width, grapheme_width, is_printable_ascii},
};

/// Which subset of an [`OutputRow`]'s runs contributes to a text projection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunProjection {
    /// Every run (`Ctx`, `Del`, `Add`, `MovedSrc`, `MovedTgt`), matching
    /// merged word-diff display.
    All,
    /// Old-side runs (`!kind.is_add_like()`), matching [`OutputRow::old_text`].
    Old,
    /// New-side runs (`!kind.is_del_like()`), matching [`OutputRow::new_text`].
    New,
}

#[inline]
fn run_matches_projection(kind: RunKind, proj: RunProjection) -> bool {
    match proj {
        RunProjection::All => true,
        RunProjection::Old => !kind.is_add_like(),
        RunProjection::New => !kind.is_del_like(),
    }
}

/// Zero-allocation-fast-path visual column width across a projected subset of
/// [`OutputRun`]s, matching `display_text` + `expand_tabs` + `display_width`
/// (when `expand_tabs_first == false`) or `expand_tabs` + grapheme skip +
/// `display_width` (when `expand_tabs_first == true`).
pub fn runs_visual_width(
    runs: &[OutputRun],
    proj: RunProjection,
    tab_width: usize,
    col_offset: usize,
    expand_tabs_first: bool,
) -> usize {
    let tab_w = tab_width.max(1);
    let mut col = 0usize;
    let mut saw_tab = false;
    let mut fast_ok = true;
    let mut non_empty_count = 0usize;
    let mut total_bytes = 0usize;
    let mut only_run = "";

    for run in runs {
        if !run_matches_projection(run.kind, proj) || run.text.is_empty() {
            continue;
        }
        non_empty_count += 1;
        only_run = &run.text;
        total_bytes += run.text.len();
        if !fast_ok {
            continue;
        }
        let bytes = run.text.as_bytes();
        if is_printable_ascii(&run.text) {
            col += bytes.len();
        } else {
            for &b in bytes {
                if b == b'\t' {
                    saw_tab = true;
                    col += tab_w - (col % tab_w);
                } else if (0x20..=0x7E).contains(&b) {
                    col += 1;
                } else {
                    fast_ok = false;
                    break;
                }
            }
        }
    }

    if non_empty_count == 0 {
        return 0;
    }
    if fast_ok {
        if col_offset == 0 {
            return col;
        }
        if !saw_tab {
            return col.saturating_sub(col_offset);
        }
    }
    if non_empty_count == 1 && col_offset == 0 && !only_run.contains('\t') {
        return display_width(only_run);
    }

    let joined: Cow<'_, str> = if non_empty_count == 1 {
        Cow::Borrowed(only_run)
    } else {
        let mut s = String::with_capacity(total_bytes);
        for run in runs {
            if run_matches_projection(run.kind, proj) {
                s.push_str(&run.text);
            }
        }
        Cow::Owned(s)
    };

    if expand_tabs_first {
        let exp = expand_tabs(&joined, tab_w);
        let rem: &str = if col_offset > 0 {
            match exp.grapheme_indices(true).nth(col_offset) {
                Some((start, _)) => &exp[start..],
                None => "",
            }
        } else {
            &exp
        };
        display_width(rem)
    } else {
        let rem: &str = if col_offset > 0 {
            match joined.grapheme_indices(true).nth(col_offset) {
                Some((start, _)) => &joined[start..],
                None => "",
            }
        } else {
            &joined
        };
        let exp = expand_tabs(rem, tab_w);
        display_width(exp)
    }
}

/// Visual column width of an [`OutputRow`] in unified or raw-diff mode,
/// without allocating intermediate display strings on the common path.
#[inline]
pub fn row_display_visual_width(
    row: &OutputRow,
    mod_side: Option<ModSide>,
    raw_diff: bool,
    col_offset: usize,
    word_diff: bool,
) -> usize {
    let proj = match mod_side {
        Some(ModSide::Del) => RunProjection::Old,
        Some(ModSide::Add) => RunProjection::New,
        None => {
            let use_merged = !raw_diff
                && word_diff
                && !row.runs.is_empty()
                && (row.kind == RowKind::Mod
                    || row.kind == RowKind::Mov
                    || (row.kind == RowKind::Add && row.is_peer())
                    || (row.kind == RowKind::Ctx && row.has_edit_runs()));
            if use_merged {
                RunProjection::All
            } else {
                match row.kind {
                    RowKind::Del => RunProjection::Old,
                    RowKind::Mov if row.mov_side == Some(MovSide::Src) => RunProjection::Old,
                    _ => RunProjection::New,
                }
            }
        }
    };
    let effective_offset = if raw_diff { 0 } else { col_offset };
    runs_visual_width(&row.runs, proj, 4, effective_offset, false)
}

/// Extract display text of a row considering word diff and column offset.
pub fn display_text(
    text: &str,
    is_peer_row: bool,
    kind: RowKind,
    runs: &[OutputRun],
    col_offset: usize,
    word_diff: bool,
) -> String {
    let use_merged = (kind == RowKind::Mod
        || kind == RowKind::Mov
        || (kind == RowKind::Add && is_peer_row)
        || (kind == RowKind::Ctx
            && runs
                .iter()
                .any(|r| r.kind != crate::core::merge::RunKind::Ctx)))
        && word_diff
        && !runs.is_empty();

    // Measure what renders: every `MovedSrc` run relocated to a different slot
    // and renders struck through on its source row (same-slot text is `Ctx`),
    // so all merged runs contribute to visual width and wrapping geometry.
    let full_text = if use_merged {
        runs.iter().map(|r| r.text.as_str()).collect::<String>()
    } else {
        text.to_string()
    };

    if col_offset > 0 {
        full_text.graphemes(true).skip(col_offset).collect()
    } else {
        full_text
    }
}

/// Expands tabs to spaces using tab stops of `tab_width` columns.
pub fn expand_tabs(s: &str, tab_width: usize) -> Cow<'_, str> {
    if !s.contains('\t') {
        return Cow::Borrowed(s);
    }
    let tab_w = tab_width.max(1);
    let mut out = String::with_capacity(s.len() + 16);
    let mut col = 0usize;
    for c in s.chars() {
        if c == '\t' {
            let spaces = tab_w - (col % tab_w);
            for _ in 0..spaces {
                out.push(' ');
            }
            col += spaces;
        } else {
            let w = char_width(c);
            col += w;
            out.push(c);
        }
    }
    Cow::Owned(out)
}

/// Expands tabs to spaces across a slice of [`OutputRun`]s, keeping visual
/// column alignment consistent across token boundaries.
pub fn expand_runs_tabs(runs: &[OutputRun], tab_width: usize) -> Vec<OutputRun> {
    if !runs.iter().any(|r| r.text.contains('\t')) {
        return runs.to_vec();
    }
    let tab_w = tab_width.max(1);
    let mut out = Vec::with_capacity(runs.len());
    let mut col = 0usize;
    for r in runs {
        if !r.text.contains('\t') {
            for c in r.text.chars() {
                col += char_width(c);
            }
            out.push(r.clone());
        } else {
            let mut exp = String::with_capacity(r.text.len() + 8);
            for c in r.text.chars() {
                if c == '\t' {
                    let spaces = tab_w - (col % tab_w);
                    for _ in 0..spaces {
                        exp.push(' ');
                    }
                    col += spaces;
                } else {
                    let w = char_width(c);
                    col += w;
                    exp.push(c);
                }
            }
            out.push(OutputRun {
                kind: r.kind,
                color: r.color,
                sgr: r.sgr,
                text: exp.into(),
            });
        }
    }
    out
}

/// Scans forward from a non-ASCII (or `\r`) boundary byte to the next safe
/// UAX #29 grapheme break point where fast ASCII chunking can resume.
///
/// Checking `bytes[i - 1] < 0x80` before breaking at printable ASCII ensures
/// Unicode `Prepend` characters (UAX #29 GB9b, e.g. `U+0600` + `'1'`) remain
/// attached to their following ASCII character.
#[inline]
fn non_ascii_span_end(bytes: &[u8], start: usize) -> usize {
    let len = bytes.len();
    let mut i = start + 1;
    while i < len {
        let nb = bytes[i];
        if nb < 0x80 {
            if nb != b'\n' && (nb < 0x20 || nb == 0x7f) {
                break;
            }
            if (0x20..0x7f).contains(&nb)
                && bytes[i - 1] < 0x80
                && (i + 1 >= len || bytes[i + 1] < 0x80)
            {
                break;
            }
        }
        i += 1;
    }
    i
}

/// Computes the exact grapheme-sum visual width
/// (`s.graphemes(true).map(grapheme_width).sum()`) using a chunked ASCII fast
/// path that skips `unicode_segmentation` over printable-ASCII runs and
/// standalone non-CR ASCII control bytes (UAX #29 GB4).
#[inline]
pub(crate) fn grapheme_sum_width(s: &str) -> usize {
    if is_printable_ascii(s) {
        return s.len();
    }
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut width = 0usize;
    while i < len {
        let b = bytes[i];
        if (0x20..0x7f).contains(&b) {
            let start = i;
            i += 1;
            while i < len && (0x20..0x7f).contains(&bytes[i]) {
                i += 1;
            }
            if i < len && bytes[i] >= 0x80 {
                // Keep the last ASCII byte attached to the following non-ASCII
                // byte in case of a combining mark (e.g. `e\u{0301}`).
                i -= 1;
                width += i - start;
            } else {
                width += i - start;
                continue;
            }
        } else if b < 0x80 && b != b'\r' {
            // UAX #29 GB4: Control ÷ Any; standalone 1-byte grapheme cluster.
            width += grapheme_width(&s[i..i + 1]);
            i += 1;
            continue;
        }
        let span_end = non_ascii_span_end(bytes, i);
        for g in s[i..span_end].graphemes(true) {
            width += grapheme_width(g);
        }
        i = span_end;
    }
    width
}

/// Slices text by visual terminal column width rather than raw bytes or
/// character counts, returning a borrowed subslice without allocating on the
/// printable-ASCII, tab-free fast path and skipping `unicode_segmentation` over
/// contiguous printable-ASCII runs and standalone non-CR ASCII control bytes.
pub fn slice_by_visual_width(text: &str, start_col: usize, max_cols: usize) -> Cow<'_, str> {
    if is_printable_ascii(text) {
        let start = start_col.min(text.len());
        let end = start.saturating_add(max_cols).min(text.len());
        return Cow::Borrowed(&text[start..end]);
    }
    let exp_text = expand_tabs(text, 4);
    if is_printable_ascii(&exp_text) {
        let start = start_col.min(exp_text.len());
        let end = start.saturating_add(max_cols).min(exp_text.len());
        return Cow::Owned(exp_text[start..end].to_string());
    }
    let s = exp_text.as_ref();
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut current_col = 0usize;
    let mut accumulated = 0usize;
    let end_col = start_col.saturating_add(max_cols);
    let mut out = String::new();

    while i < len {
        let b = bytes[i];
        if (0x20..0x7f).contains(&b) {
            let start = i;
            i += 1;
            while i < len && (0x20..0x7f).contains(&bytes[i]) {
                i += 1;
            }
            if i < len && bytes[i] >= 0x80 {
                i -= 1;
            }
            let run_len = i - start;
            if run_len > 0 {
                let run_end_col = current_col + run_len;
                if run_end_col > start_col && current_col < end_col {
                    let take_from = start_col.saturating_sub(current_col);
                    let remaining_budget = max_cols.saturating_sub(accumulated);
                    let take_end = take_from
                        .saturating_add(remaining_budget)
                        .min(end_col - current_col)
                        .min(run_len);
                    if take_end > take_from {
                        out.push_str(&s[start + take_from..start + take_end]);
                        accumulated += take_end - take_from;
                    }
                }
                current_col = run_end_col;
                if current_col >= end_col {
                    break;
                }
                if i == len || bytes[i] < 0x80 {
                    continue;
                }
            }
        } else if b < 0x80 && b != b'\r' {
            let g = &s[i..i + 1];
            let gw = grapheme_width(g);
            if current_col >= start_col && accumulated + gw <= max_cols {
                out.push_str(g);
                accumulated += gw;
            }
            current_col += gw;
            i += 1;
            if current_col >= end_col {
                break;
            }
            continue;
        }

        let span_end = non_ascii_span_end(bytes, i);
        for g in s[i..span_end].graphemes(true) {
            let gw = grapheme_width(g);
            if current_col >= start_col && accumulated + gw <= max_cols {
                out.push_str(g);
                accumulated += gw;
            }
            current_col += gw;
            if current_col >= end_col {
                return Cow::Owned(out);
            }
        }
        i = span_end;
    }
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use diffuse_syntax::color::TokenColor;

    use super::*;
    use crate::core::{merge::RunKind, parse::RowKind, wire::OutputRun};

    #[test]
    fn test_expand_tabs_and_runs() {
        assert_eq!(expand_tabs("hello world", 4), "hello world");
        assert_eq!(expand_tabs("\thello", 4), "    hello");
        assert_eq!(expand_tabs("a\tb", 4), "a   b");
        assert_eq!(expand_tabs("abcd\te", 4), "abcd    e");
        assert_eq!(expand_tabs("\t\t", 4), "        ");

        let runs = vec![
            OutputRun {
                kind: RunKind::Ctx,
                color: TokenColor::Default,
                sgr: None,
                text: "\t".into(),
            },
            OutputRun {
                kind: RunKind::Add,
                color: TokenColor::Default,
                sgr: None,
                text: "x\ty".into(),
            },
        ];
        let exp = expand_runs_tabs(&runs, 4);
        assert_eq!(exp[0].text, "    ");
        assert_eq!(exp[1].text, "x   y");
    }

    #[test]
    fn test_display_text_includes_moved_source_runs() {
        // Geometry must measure what renders: moved-out cross-slot source text
        // renders struck through on its source row, so display_text includes
        // it.
        let runs = vec![
            OutputRun {
                kind: RunKind::Ctx,
                color: TokenColor::Default,
                sgr: None,
                text: "    assert_eq!(".into(),
            },
            OutputRun {
                kind: RunKind::MovedSrc,
                color: TokenColor::Default,
                sgr: None,
                text: "super::resolve_theme".into(),
            },
            OutputRun {
                kind: RunKind::Del,
                color: TokenColor::Default,
                sgr: None,
                text: " ".into(),
            },
        ];
        let disp = display_text("    assert_eq!(", false, RowKind::Mod, &runs, 0, true);
        assert_eq!(disp, "    assert_eq!(super::resolve_theme ");
    }
    #[test]
    fn test_peer_add_row_use_merged_display_text() {
        let runs = vec![
            OutputRun {
                kind: RunKind::Del,
                color: TokenColor::Default,
                sgr: None,
                text: "old_part".into(),
            },
            OutputRun {
                kind: RunKind::Add,
                color: TokenColor::Default,
                sgr: None,
                text: "new_part".into(),
            },
        ];
        // With is_peer_row = true, display_text merges the del and add runs.
        let disp_peer = display_text("new_part", true, RowKind::Add, &runs, 0, true);
        assert_eq!(disp_peer, "old_partnew_part");

        // With is_peer_row = false, display_text does not merge; returns text.
        let disp_plain = display_text("new_part", false, RowKind::Add, &runs, 0, true);
        assert_eq!(disp_plain, "new_part");
    }

    #[test]
    fn test_slice_by_visual_width_ascii_and_unicode_fast_paths() {
        use std::borrow::Cow;

        // Printable ASCII, tab-free fast path borrows directly without
        // allocating (including start >= len and max_cols = usize::MAX).
        assert!(matches!(
            slice_by_visual_width("abcdef", 0, 3),
            Cow::Borrowed("abc")
        ));
        assert!(matches!(
            slice_by_visual_width("abcdef", 2, 3),
            Cow::Borrowed("cde")
        ));
        assert!(matches!(
            slice_by_visual_width("abcdef", 10, 3),
            Cow::Borrowed("")
        ));
        assert!(matches!(
            slice_by_visual_width("abcdef", 0, usize::MAX),
            Cow::Borrowed("abcdef")
        ));
        assert!(matches!(
            slice_by_visual_width("abcdef", 2, usize::MAX),
            Cow::Borrowed("cdef")
        ));

        // Control characters, tabs, and wide Unicode fall back to tab-expanded
        // / grapheme slicing, including graphemes and tabs straddling wrap
        // boundaries.
        // Control characters count as zero columns, so taking 2 visual columns
        // from "a\x07bc" includes both 'a' and 'b'.
        assert_eq!(slice_by_visual_width("a\x07bc", 0, 2), "a\x07b");
        assert_eq!(slice_by_visual_width("\tabc", 2, 4), "  ab");
        assert_eq!(slice_by_visual_width("a\tb", 2, 3), "  b");
        assert_eq!(slice_by_visual_width("a✅b", 1, 2), "✅");
        // Wide grapheme at columns 1..3 straddling end (cols 0..2) or start
        // (cols 2..4)
        assert_eq!(slice_by_visual_width("a✅b", 0, 2), "a");
        assert_eq!(slice_by_visual_width("a✅b", 2, 2), "b");
        assert_eq!(slice_by_visual_width("漢a字", 0, 3), "漢a");
        assert_eq!(slice_by_visual_width("漢a字", 1, 2), "a");
        assert_eq!(slice_by_visual_width("漢a字", 1, 3), "a字");
        assert_eq!(slice_by_visual_width("漢a字", 3, 2), "字");
    }

    #[test]
    fn test_chunked_ascii_width_and_slicing_match_naive_graphemes_exhaustively() {
        use unicode_segmentation::UnicodeSegmentation;

        use crate::width::grapheme_width;

        let naive_slice = |text: &str, start_col: usize, max_cols: usize| -> String {
            let exp = expand_tabs(text, 4);
            let mut current_col = 0;
            let mut out = String::new();
            let mut accumulated = 0;
            let end_col = start_col.saturating_add(max_cols);
            for g in exp.graphemes(true) {
                let gw = grapheme_width(g);
                if current_col >= start_col && accumulated + gw <= max_cols {
                    out.push_str(g);
                    accumulated += gw;
                }
                current_col += gw;
                if current_col >= end_col {
                    break;
                }
            }
            out
        };

        let corpus = [
            "",
            "plain printable ascii 1234567890",
            "cafe\u{0301} and re\u{0301}sume\u{0301}!",
            "a\u{0308}b\u{0301}c",
            "line1\r\nline2\rline3\n",
            "\x1b[38;5;208mhello ─ world → end\x1b[0m",
            "bell\x07after\x7fdel\x00nul",
            "prefix ── middle ── suffix",
            "emoji 👨‍👩‍👧‍👦 flag 🇺🇸 check ✅ end",
            "cjk 漢字abc日本語def",
            "prepend \u{0600}123 after",
            "\tindented\twith → arrow\tand ✅",
            "a\tb\u{0301}c\x1b[1md",
        ];

        for &s in &corpus {
            let naive_w: usize = s.graphemes(true).map(grapheme_width).sum();
            assert_eq!(grapheme_sum_width(s), naive_w, "width mismatch for {s:?}");

            for start in 0..=(naive_w + 2) {
                for max_cols in [0, 1, 2, 3, 5, 8, 20, usize::MAX] {
                    assert_eq!(
                        slice_by_visual_width(s, start, max_cols).as_ref(),
                        naive_slice(s, start, max_cols),
                        "slice mismatch for {s:?} start={start} max={max_cols}"
                    );
                }
            }
        }
    }
}
