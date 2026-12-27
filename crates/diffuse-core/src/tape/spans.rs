//! Merged run synthesis, span construction, and whitespace adjustment.

use std::{slice, str};

use crate::{
    lcs::{char_len, char_slice},
    merge::{Run, RunKind},
    parse::Spans,
    tape::{AlignmentTape, TapeChunk},
};

/// Alignment between two leading-indentation whitespace runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LeadingIndentSplit<'a> {
    /// Identical leading indentation on both lines.
    Same(&'a str),
    /// New line indented further, sharing `shared` as a trailing suffix.
    Indented { added: &'a str, shared: &'a str },
    /// New line dedented, sharing `shared` as a trailing suffix of `old_ws`.
    Dedented { removed: &'a str, shared: &'a str },
}

/// Splits two leading-indentation runs into their common trailing suffix and
/// any added or removed prefix, returning `None` when neither is a suffix of
/// the other (for example mixed tabs and spaces).
pub(crate) fn split_leading_indent<'a>(
    old_ws: &'a str,
    new_ws: &'a str,
) -> Option<LeadingIndentSplit<'a>> {
    if old_ws == new_ws {
        Some(LeadingIndentSplit::Same(new_ws))
    } else if old_ws.len() < new_ws.len()
        && let Some(added) = new_ws.strip_suffix(old_ws)
    {
        Some(LeadingIndentSplit::Indented {
            added,
            shared: &new_ws[added.len()..],
        })
    } else if old_ws.len() > new_ws.len()
        && let Some(removed) = old_ws.strip_suffix(new_ws)
    {
        Some(LeadingIndentSplit::Dedented {
            removed,
            shared: new_ws,
        })
    } else {
        None
    }
}

#[inline]
fn is_ws_char(c: char) -> bool {
    c.is_whitespace() || c == '\u{200b}'
}

#[inline]
fn all_ws_or_empty(s: &str) -> bool {
    s.chars().all(is_ws_char)
}

/// Peel shared leading and/or trailing whitespace (`is_ws_char`) from a
/// non-leading `(Strike, Fill)` pair into `Ctx` runs, slicing from the new side
/// (`a`) so downstream pointer-contiguity coalescing stays intact.
///
/// Only peels when whitespace-run lengths differ across sides or at least one
/// side is pure whitespace — the exact cases where whole-token whitespace LCS
/// fails to match a shared whitespace prefix/suffix, while leaving equal-width
/// boundary whitespace on manually constructed chunks untouched. Returns `true`
/// when at least one shared whitespace character was peeled.
fn push_non_leading_ws_peeled<'a>(d: &'a str, a: &'a str, runs: &mut Vec<Run<'a>>) -> bool {
    let d_lead = d.len() - d.trim_start_matches(is_ws_char).len();
    let a_lead = a.len() - a.trim_start_matches(is_ws_char).len();
    let lead_share: usize =
        if d_lead > 0 && a_lead > 0 && (d_lead != a_lead || d_lead == d.len() || a_lead == a.len())
        {
            d[..d_lead]
                .chars()
                .zip(a[..a_lead].chars())
                .take_while(|(dc, ac)| dc == ac)
                .map(|(dc, _)| dc.len_utf8())
                .sum()
        } else {
            0
        };

    let d_mid = &d[lead_share..];
    let a_mid = &a[lead_share..];
    let d_trail = d_mid.len() - d_mid.trim_end_matches(is_ws_char).len();
    let a_trail = a_mid.len() - a_mid.trim_end_matches(is_ws_char).len();
    let trail_share: usize = if d_trail > 0
        && a_trail > 0
        && (d_trail != a_trail || d_trail == d_mid.len() || a_trail == a_mid.len())
    {
        d_mid[d_mid.len() - d_trail..]
            .chars()
            .rev()
            .zip(a_mid[a_mid.len() - a_trail..].chars().rev())
            .take_while(|(dc, ac)| dc == ac)
            .map(|(dc, _)| dc.len_utf8())
            .sum()
    } else {
        0
    };

    if lead_share == 0 && trail_share == 0 {
        return false;
    }

    if lead_share > 0 {
        runs.push(Run {
            kind: RunKind::Ctx,
            text: &a[..lead_share],
        });
    }
    let d_core = &d_mid[..d_mid.len() - trail_share];
    let a_core = &a_mid[..a_mid.len() - trail_share];
    if !d_core.is_empty() {
        runs.push(Run {
            kind: RunKind::Del,
            text: d_core,
        });
    }
    if !a_core.is_empty() {
        runs.push(Run {
            kind: RunKind::Add,
            text: a_core,
        });
    }
    if trail_share > 0 {
        runs.push(Run {
            kind: RunKind::Ctx,
            text: &a[a.len() - trail_share..],
        });
    }
    true
}

impl<'a> AlignmentTape<'a> {
    /// Convert alignment chunks directly into renderer `Run` items without
    /// heuristic reconstruction.
    pub fn to_merged_runs(&self) -> Vec<Run<'a>> {
        Self::runs_from_chunks(&self.chunks)
    }

    /// Render merged runs from an explicit chunk stream (same presentation
    /// logic as [`Self::to_merged_runs`], decoupled from fresh alignment).
    /// Used to honor stored spans that record a customized pairing.
    pub(crate) fn runs_from_chunks(chunks: &[TapeChunk<'a>]) -> Vec<Run<'a>> {
        let mut runs: Vec<Run<'a>> = Vec::with_capacity(chunks.len() + 4);
        let mut is_leading = true;
        let mut idx = 0;

        while idx < chunks.len() {
            // Check for adjacent (Strike, Fill) pair
            if idx + 1 < chunks.len()
                && let (TapeChunk::Strike(d), TapeChunk::Fill(a)) = (&chunks[idx], &chunks[idx + 1])
            {
                if is_leading {
                    let d_ws_len = d.len() - d.trim_start().len();
                    let a_ws_len = a.len() - a.trim_start().len();
                    if d_ws_len > 0
                        && a_ws_len > 0
                        && let Some(split) = split_leading_indent(&d[..d_ws_len], &a[..a_ws_len])
                    {
                        match split {
                            LeadingIndentSplit::Same(shared) => {
                                runs.push(Run {
                                    kind: RunKind::Ctx,
                                    text: shared,
                                });
                            }
                            LeadingIndentSplit::Indented { added, shared } => {
                                runs.push(Run {
                                    kind: RunKind::Add,
                                    text: added,
                                });
                                runs.push(Run {
                                    kind: RunKind::Ctx,
                                    text: shared,
                                });
                            }
                            LeadingIndentSplit::Dedented { removed, shared } => {
                                runs.push(Run {
                                    kind: RunKind::Del,
                                    text: removed,
                                });
                                runs.push(Run {
                                    kind: RunKind::Ctx,
                                    text: shared,
                                });
                            }
                        }
                        if d_ws_len < d.len() {
                            runs.push(Run {
                                kind: RunKind::Del,
                                text: &d[d_ws_len..],
                            });
                        }
                        if a_ws_len < a.len() {
                            runs.push(Run {
                                kind: RunKind::Add,
                                text: &a[a_ws_len..],
                            });
                        }
                        is_leading = false;
                        idx += 2;
                        continue;
                    }
                } else if push_non_leading_ws_peeled(d, a, &mut runs) {
                    idx += 2;
                    continue;
                }
            }

            let chunk = &chunks[idx];
            match chunk {
                TapeChunk::Keep(text) => {
                    if !all_ws_or_empty(text) {
                        is_leading = false;
                    }
                    runs.push(Run {
                        kind: RunKind::Ctx,
                        text,
                    });
                }
                TapeChunk::Strike(text) => {
                    if !all_ws_or_empty(text) {
                        is_leading = false;
                    }
                    runs.push(Run {
                        kind: RunKind::Del,
                        text,
                    });
                }
                TapeChunk::Fill(text) => {
                    if !all_ws_or_empty(text) {
                        is_leading = false;
                    }
                    runs.push(Run {
                        kind: RunKind::Add,
                        text,
                    });
                }
                TapeChunk::Relocate { text, .. } => {
                    if !all_ws_or_empty(text) {
                        is_leading = false;
                    }
                    runs.push(Run {
                        kind: RunKind::Ctx,
                        text,
                    });
                }
            }
            idx += 1;
        }

        // Coalesce adjacent contiguous runs of the same kind
        let mut coalesced: Vec<Run<'a>> = Vec::with_capacity(runs.len());
        for run in runs {
            if let Some(last) = coalesced.last_mut()
                && last.kind == run.kind
            {
                let last_ptr = last.text.as_ptr() as usize;
                let run_ptr = run.text.as_ptr() as usize;
                if last_ptr + last.text.len() == run_ptr {
                    let combined_len = last.text.len() + run.text.len();
                    // SAFETY: both last.text and run.text are valid UTF-8
                    // contiguous slices of the same parent string.
                    unsafe {
                        let combined_slice =
                            slice::from_raw_parts(last.text.as_ptr(), combined_len);
                        last.text = str::from_utf8_unchecked(combined_slice);
                    }
                    continue;
                }
            }
            coalesced.push(run);
        }
        coalesced
    }

    /// Build tape chunks directly from stored spans (both sides non-empty).
    /// Returns `None` unless spans are pairwise well-formed: sorted,
    /// non-overlapping, in-bounds, equal del/add counts, and every common
    /// gap byte-identical on both sides. Callers fall back to a fresh tape
    /// then, so behavior on ordinary inputs is unchanged.
    pub(crate) fn chunks_from_spans(
        del_text: &'a str,
        add_text: &'a str,
        spans: &Spans,
    ) -> Option<Vec<TapeChunk<'a>>> {
        let ok_side = |ranges: &[(usize, usize)], len: usize| {
            let mut pos = 0usize;
            for &(s, e) in ranges {
                if s < pos || e < s || e > len {
                    return false;
                }
                pos = e;
            }
            true
        };
        let del_len = char_len(del_text);
        let add_len = char_len(add_text);
        if !ok_side(&spans.del, del_len) || !ok_side(&spans.add, add_len) {
            return None;
        }
        if spans.del.len() != spans.add.len() {
            return None;
        }
        let mut chunks: Vec<TapeChunk<'a>> = Vec::new();
        let mut pd = 0usize;
        let mut pa = 0usize;
        for (&(ds, de), &(as_, ae)) in spans.del.iter().zip(spans.add.iter()) {
            let gap_del = char_slice(del_text, pd, ds);
            let gap_add = char_slice(add_text, pa, as_);
            if gap_del != gap_add {
                return None;
            }
            if ds > pd {
                // Gap text from the ADD side: downstream whitespace
                // splitting slices the Fill chunk, and coalescing needs
                // a shared parent.
                chunks.push(TapeChunk::Keep(gap_add));
            }
            if de > ds {
                chunks.push(TapeChunk::Strike(char_slice(del_text, ds, de)));
            }
            if ae > as_ {
                chunks.push(TapeChunk::Fill(char_slice(add_text, as_, ae)));
            }
            pd = de;
            pa = ae;
        }
        if pd < del_len || pa < add_len {
            let tail_del = char_slice(del_text, pd, del_len);
            let tail_add = char_slice(add_text, pa, add_len);
            if tail_del != tail_add {
                return None;
            }
            if !tail_add.is_empty() {
                chunks.push(TapeChunk::Keep(tail_add));
            }
        }
        Some(chunks)
    }

    /// Computes canonical `Spans { del, add }` from the alignment tape.
    pub fn to_spans(&self) -> Spans {
        let mut del: Vec<(usize, usize)> = Vec::new();
        let mut add: Vec<(usize, usize)> = Vec::new();

        let mut old_pos = 0usize;
        let mut new_pos = 0usize;

        for chunk in &self.chunks {
            match chunk {
                TapeChunk::Keep(text) => {
                    let len = char_len(text);
                    old_pos += len;
                    new_pos += len;
                }
                TapeChunk::Strike(text) => {
                    let len = char_len(text);
                    let start = old_pos;
                    old_pos += len;
                    if let Some(last) = del.last_mut()
                        && last.1 == start
                    {
                        last.1 = old_pos;
                    } else {
                        del.push((start, old_pos));
                    }
                }
                TapeChunk::Fill(text) => {
                    let len = char_len(text);
                    let start = new_pos;
                    new_pos += len;
                    if let Some(last) = add.last_mut()
                        && last.1 == start
                    {
                        last.1 = new_pos;
                    } else {
                        add.push((start, new_pos));
                    }
                }
                TapeChunk::Relocate { text, .. } => {
                    let len = char_len(text);
                    old_pos += len;
                    new_pos += len;
                }
            }
        }

        if old_pos == 0 && del.is_empty() {
            del.push((0, 0));
        }
        if new_pos == 0 && add.is_empty() {
            add.push((0, 0));
        }

        Spans { del, add }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_alignment_tape_basic_invariants() {
        let mut tape = AlignmentTape::default();
        tape.push(TapeChunk::Keep("Hello "));
        tape.push(TapeChunk::Strike("brave "));
        tape.push(TapeChunk::Fill("wonderful "));
        tape.push(TapeChunk::Keep("world!"));

        assert_eq!(tape.project_old(), "Hello brave world!");
        assert_eq!(tape.project_new(), "Hello wonderful world!");

        let runs = tape.to_merged_runs();
        assert_eq!(runs.len(), 4);
        assert_eq!(runs[0].kind, RunKind::Ctx);
        assert_eq!(runs[0].text, "Hello ");
        assert_eq!(runs[1].kind, RunKind::Del);
        assert_eq!(runs[1].text, "brave ");
        assert_eq!(runs[2].kind, RunKind::Add);
        assert_eq!(runs[2].text, "wonderful ");
        assert_eq!(runs[3].kind, RunKind::Ctx);
        assert_eq!(runs[3].text, "world!");

        let spans = tape.to_spans();
        assert_eq!(spans.del, vec![(6, 12)]);
        assert_eq!(spans.add, vec![(6, 16)]);
    }

    #[test]
    fn test_alignment_tape_whitespace_minimum() {
        let old_line = "    return true;";
        let new_line = "        return true;";

        let tape = AlignmentTape::from_texts(old_line, new_line, None);
        assert_eq!(tape.project_old(), old_line);
        assert_eq!(tape.project_new(), new_line);

        let runs = tape.to_merged_runs();
        // 4 spaces Add + (4 spaces + "return true;") Common
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].kind, RunKind::Add);
        assert_eq!(runs[0].text, "    ");
        assert_eq!(runs[1].kind, RunKind::Ctx);
        assert_eq!(runs[1].text, "    return true;");
    }

    #[test]
    fn test_non_leading_strike_fill_peels_shared_whitespace_affixes() {
        let as_pairs = |runs: &[Run<'_>]| -> Vec<(RunKind, String)> {
            let mut out: Vec<(RunKind, String)> = Vec::new();
            for r in runs {
                if let Some(last) = out.last_mut()
                    && last.0 == r.kind
                {
                    last.1.push_str(r.text);
                } else {
                    out.push((r.kind, r.text.to_string()));
                }
            }
            out
        };

        // 1. Structure-diff degrouping: 6 shared spaces before `╭` vs 7 spaces
        //    must keep the 6 spaces as Ctx and strike/fill only `╭` -> ` `.
        let old = " 314      ╭-│                expanded_mods_count: if self.is_side_by_side() {";
        let new = " 314       -│                expanded_mods_count: if self.is_side_by_side() {";
        let runs = AlignmentTape::from_texts(old, new, None).to_merged_runs();
        assert_eq!(
            as_pairs(&runs),
            vec![
                (RunKind::Ctx, " 314      ".to_string()),
                (RunKind::Del, "╭".to_string()),
                (RunKind::Add, " ".to_string()),
                (
                    RunKind::Ctx,
                    "-│                expanded_mods_count: if self.is_side_by_side() {"
                        .to_string(),
                ),
            ]
        );

        // 2. Reverse direction (adding a group border): 6 shared spaces stay
        //    Ctx.
        let rev = AlignmentTape::from_texts(new, old, None).to_merged_runs();
        assert_eq!(
            as_pairs(&rev),
            vec![
                (RunKind::Ctx, " 314      ".to_string()),
                (RunKind::Del, " ".to_string()),
                (RunKind::Add, "╭".to_string()),
                (
                    RunKind::Ctx,
                    "-│                expanded_mods_count: if self.is_side_by_side() {"
                        .to_string(),
                ),
            ]
        );

        // 3. Direct chunk tests for trailing-only, leading+trailing, pure-ws,
        //    multi-byte Unicode whitespace (`\u{00a0}`, `\u{200b}`), and
        //    mismatched whitespace (`\t` vs ` `) falling through untouched.
        let trail_only = AlignmentTape::runs_from_chunks(&[
            TapeChunk::Keep("x"),
            TapeChunk::Strike("╭    "),
            TapeChunk::Fill("     "),
        ]);
        assert_eq!(
            as_pairs(&trail_only),
            vec![
                (RunKind::Ctx, "x".to_string()),
                (RunKind::Del, "╭".to_string()),
                (RunKind::Add, " ".to_string()),
                (RunKind::Ctx, "    ".to_string()),
            ]
        );

        let both_ends = AlignmentTape::runs_from_chunks(&[
            TapeChunk::Keep("TUI"),
            TapeChunk::Strike("       "),
            TapeChunk::Fill(" today, a    "),
            TapeChunk::Keep("│"),
        ]);
        assert_eq!(
            as_pairs(&both_ends),
            vec![
                (RunKind::Ctx, "TUI ".to_string()),
                (RunKind::Del, "  ".to_string()),
                (RunKind::Add, "today, a".to_string()),
                (RunKind::Ctx, "    │".to_string()),
            ]
        );

        let pure_ws = AlignmentTape::runs_from_chunks(&[
            TapeChunk::Keep("a"),
            TapeChunk::Strike("   "),
            TapeChunk::Fill("     "),
            TapeChunk::Keep("b"),
        ]);
        assert_eq!(
            as_pairs(&pure_ws),
            vec![
                (RunKind::Ctx, "a   ".to_string()),
                (RunKind::Add, "  ".to_string()),
                (RunKind::Ctx, "b".to_string()),
            ]
        );

        let unicode_ws = AlignmentTape::runs_from_chunks(&[
            TapeChunk::Keep("x"),
            TapeChunk::Strike("\u{00a0}\u{200b}╭\u{00a0}"),
            TapeChunk::Fill("\u{00a0}\u{200b} \u{00a0}"),
        ]);
        assert_eq!(
            as_pairs(&unicode_ws),
            vec![
                (RunKind::Ctx, "x\u{00a0}\u{200b}".to_string()),
                (RunKind::Del, "╭".to_string()),
                (RunKind::Add, " ".to_string()),
                (RunKind::Ctx, "\u{00a0}".to_string()),
            ]
        );

        let unequal_both_non_ws = AlignmentTape::runs_from_chunks(&[
            TapeChunk::Keep("317"),
            TapeChunk::Strike("  311 "),
            TapeChunk::Fill("     -   "),
            TapeChunk::Keep("│"),
        ]);
        assert_eq!(
            as_pairs(&unequal_both_non_ws),
            vec![
                (RunKind::Ctx, "317  ".to_string()),
                (RunKind::Del, "311".to_string()),
                (RunKind::Add, "   -  ".to_string()),
                (RunKind::Ctx, " │".to_string()),
            ]
        );

        let mismatched_ws = AlignmentTape::runs_from_chunks(&[
            TapeChunk::Keep("x"),
            TapeChunk::Strike("\tfoo\t"),
            TapeChunk::Fill(" bar "),
        ]);
        assert_eq!(
            as_pairs(&mismatched_ws),
            vec![
                (RunKind::Ctx, "x".to_string()),
                (RunKind::Del, "\tfoo\t".to_string()),
                (RunKind::Add, " bar ".to_string()),
            ]
        );
    }
}
