//! Word spans calculation, tape reconstruction, and subline edit run
//! generation.

use crate::{
    merge::{Run, RunKind},
    parse::Spans,
};
use diffuse_syntax::profile::LangProfile;
use rustc_hash::FxHashSet;

use super::{arena::DEFAULT_TOKEN_PRODUCT_CAP, tokenizer::char_len};

/// Affix overlap: both sides are long enough (>= 8 bytes) and one is a
/// prefix or suffix of the other. Shared by cluster factorization edges
/// (`factor.rs`), slot-alignment scoring (`slot.rs`), and the span fast
/// path below so the three call sites cannot diverge.
#[inline]
pub fn is_affix_pair(a_trim: &str, b_trim: &str) -> bool {
    a_trim.len() >= 8
        && b_trim.len() >= 8
        && (a_trim.starts_with(b_trim)
            || b_trim.starts_with(a_trim)
            || a_trim.ends_with(b_trim)
            || b_trim.ends_with(a_trim))
}

pub fn spans_from(text: &str, toks: &[&str], matched: &FxHashSet<usize>) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut pos = 0usize;
    let mut run_start: Option<usize> = None;
    for (i, t) in toks.iter().enumerate() {
        let len = char_len(t);
        if !matched.contains(&i) {
            if run_start.is_none() {
                run_start = Some(pos);
            }
        } else if let Some(start) = run_start.take() {
            spans.push((start, pos));
        }
        pos += len;
    }
    if let Some(start) = run_start {
        spans.push((start, pos));
    }
    let _ = text;
    spans
}

/// A pair of change-span sets: char ranges into the old/new text. The
/// row's span type (`parse::Spans`) — one type for the whole pipeline.
pub type WordSpans = Spans;

/**
 * Word-level change spans between an old and a new line. Both sides get the
 * runs of tokens that have no LCS counterpart; a line with no counterpart
 * (pure add/del) yields no spans (the line-level shade covers it).
 */
#[tracing::instrument(level = "trace", ret, skip_all, fields(old_len = old_text.len(), new_len = new_text.len()))]
pub fn word_spans(old_text: &str, new_text: &str) -> WordSpans {
    word_spans_with_profile(old_text, new_text, None)
}

/**
 * Word-level change spans between an old and a new line with active syntax
 * profile.
 */
#[tracing::instrument(level = "trace", ret, skip_all, fields(old_len = old_text.len(), new_len = new_text.len()))]
pub fn word_spans_with_profile(
    old_text: &str,
    new_text: &str,
    profile: Option<&LangProfile>,
) -> WordSpans {
    word_spans_with_profile_and_cap(old_text, new_text, profile, DEFAULT_TOKEN_PRODUCT_CAP)
}

/**
 * Word-level change spans plus owned merged runs with active syntax profile
 * and default token product cap (see
 * `word_spans_and_runs_with_profile_and_cap`).
 */
pub fn word_spans_and_runs_with_profile(
    old_text: &str,
    new_text: &str,
    profile: Option<&LangProfile>,
) -> (WordSpans, Vec<(RunKind, String)>) {
    word_spans_and_runs_with_profile_and_cap(old_text, new_text, profile, DEFAULT_TOKEN_PRODUCT_CAP)
}

/// Borrowed merged runs from a single profiled alignment tape without
/// constructing `WordSpans` or cloning run text into owned `String`s.
pub fn merged_runs_for_texts_with_profile<'a>(
    old_text: &'a str,
    new_text: &'a str,
    profile: Option<&LangProfile>,
) -> Vec<Run<'a>> {
    merged_runs_for_texts_with_profile_and_cap(
        old_text,
        new_text,
        profile,
        DEFAULT_TOKEN_PRODUCT_CAP,
    )
}

/// Borrowed merged runs from a single profiled alignment tape for
/// pair-evidence evaluation (rescue-only MDL, without display polish).
#[cfg(test)]
pub(crate) fn merged_runs_for_evidence_with_profile<'a>(
    old_text: &'a str,
    new_text: &'a str,
    profile: Option<&LangProfile>,
) -> Vec<Run<'a>> {
    merged_runs_for_evidence_with_profile_and_cap(
        old_text,
        new_text,
        profile,
        DEFAULT_TOKEN_PRODUCT_CAP,
    )
}

/// Borrowed merged runs from a single profiled alignment tape for
/// pair-evidence evaluation (rescue-only MDL, without display polish) with an
/// explicit token product cap.
pub(crate) fn merged_runs_for_evidence_with_profile_and_cap<'a>(
    old_text: &'a str,
    new_text: &'a str,
    profile: Option<&LangProfile>,
    cap: usize,
) -> Vec<Run<'a>> {
    merged_runs_for_texts_impl(old_text, new_text, profile, cap, true)
}

/// Borrowed merged runs from a single profiled alignment tape with explicit
/// token product cap. Matches the run stream of
/// [`word_spans_and_runs_with_profile_and_cap`] while skipping span
/// construction and per-run `String` allocations.
pub fn merged_runs_for_texts_with_profile_and_cap<'a>(
    old_text: &'a str,
    new_text: &'a str,
    profile: Option<&LangProfile>,
    cap: usize,
) -> Vec<Run<'a>> {
    merged_runs_for_texts_impl(old_text, new_text, profile, cap, false)
}

fn fast_path_prefix_suffix_runs<'a>(old_text: &'a str, new_text: &'a str) -> Option<Vec<Run<'a>>> {
    if !old_text.is_empty() && old_text == new_text {
        return Some(vec![Run {
            kind: RunKind::Ctx,
            text: old_text,
        }]);
    }
    if !old_text.is_empty() && !new_text.is_empty() && new_text.starts_with(old_text) {
        return Some(vec![
            Run {
                kind: RunKind::Ctx,
                text: old_text,
            },
            Run {
                kind: RunKind::Add,
                text: &new_text[old_text.len()..],
            },
        ]);
    }
    if !old_text.is_empty() && !new_text.is_empty() && old_text.starts_with(new_text) {
        return Some(vec![
            Run {
                kind: RunKind::Ctx,
                text: new_text,
            },
            Run {
                kind: RunKind::Del,
                text: &old_text[new_text.len()..],
            },
        ]);
    }
    if !old_text.is_empty() && !new_text.is_empty() && new_text.ends_with(old_text) {
        let prefix_len = new_text.len() - old_text.len();
        return Some(vec![
            Run {
                kind: RunKind::Add,
                text: &new_text[..prefix_len],
            },
            Run {
                kind: RunKind::Ctx,
                text: old_text,
            },
        ]);
    }
    if !old_text.is_empty() && !new_text.is_empty() && old_text.ends_with(new_text) {
        let prefix_len = old_text.len() - new_text.len();
        return Some(vec![
            Run {
                kind: RunKind::Del,
                text: &old_text[..prefix_len],
            },
            Run {
                kind: RunKind::Ctx,
                text: new_text,
            },
        ]);
    }
    None
}

fn spans_and_owned_runs(runs: &[Run<'_>]) -> (WordSpans, Vec<(RunKind, String)>) {
    let mut del = Vec::new();
    let mut add = Vec::new();
    let mut owned = Vec::with_capacity(runs.len());
    let mut old_pos = 0usize;
    let mut new_pos = 0usize;
    for r in runs {
        let len = char_len(r.text);
        match r.kind {
            RunKind::Ctx => {
                old_pos += len;
                new_pos += len;
            }
            RunKind::Del | RunKind::MovedSrc => {
                del.push((old_pos, old_pos + len));
                old_pos += len;
            }
            RunKind::Add | RunKind::MovedTgt => {
                add.push((new_pos, new_pos + len));
                new_pos += len;
            }
        }
        owned.push((r.kind, r.text.to_string()));
    }
    if old_pos == 0 && del.is_empty() {
        del.push((0, 0));
    }
    if new_pos == 0 && add.is_empty() {
        add.push((0, 0));
    }
    (WordSpans { del, add }, owned)
}

fn split_ws_around_trim(s: &str) -> (&str, &str, &str) {
    let after_lead = s.trim_start();
    let lead_len = s.len() - after_lead.len();
    let body = after_lead.trim_end();
    let trail_start = lead_len + body.len();
    (&s[..lead_len], body, &s[trail_start..])
}

fn push_leading_ws_runs<'a>(out: &mut Vec<Run<'a>>, old_ws: &'a str, new_ws: &'a str) {
    use crate::tape::spans::{LeadingIndentSplit, split_leading_indent};

    if old_ws.is_empty() && new_ws.is_empty() {
        return;
    }
    match split_leading_indent(old_ws, new_ws) {
        Some(LeadingIndentSplit::Same(shared)) => {
            out.push(Run {
                kind: RunKind::Ctx,
                text: shared,
            });
        }
        Some(LeadingIndentSplit::Indented { added, shared }) => {
            out.push(Run {
                kind: RunKind::Add,
                text: added,
            });
            if !shared.is_empty() {
                out.push(Run {
                    kind: RunKind::Ctx,
                    text: shared,
                });
            }
        }
        Some(LeadingIndentSplit::Dedented { removed, shared }) => {
            out.push(Run {
                kind: RunKind::Del,
                text: removed,
            });
            if !shared.is_empty() {
                out.push(Run {
                    kind: RunKind::Ctx,
                    text: shared,
                });
            }
        }
        None => {
            if !old_ws.is_empty() {
                out.push(Run {
                    kind: RunKind::Del,
                    text: old_ws,
                });
            }
            if !new_ws.is_empty() {
                out.push(Run {
                    kind: RunKind::Add,
                    text: new_ws,
                });
            }
        }
    }
}

fn push_trailing_ws_runs<'a>(out: &mut Vec<Run<'a>>, old_ws: &'a str, new_ws: &'a str) {
    if old_ws.is_empty() && new_ws.is_empty() {
        return;
    }
    if old_ws == new_ws {
        out.push(Run {
            kind: RunKind::Ctx,
            text: new_ws,
        });
    } else if !old_ws.is_empty()
        && let Some(added) = new_ws.strip_prefix(old_ws)
    {
        out.push(Run {
            kind: RunKind::Ctx,
            text: old_ws,
        });
        out.push(Run {
            kind: RunKind::Add,
            text: added,
        });
    } else if !new_ws.is_empty()
        && let Some(removed) = old_ws.strip_prefix(new_ws)
    {
        out.push(Run {
            kind: RunKind::Ctx,
            text: new_ws,
        });
        out.push(Run {
            kind: RunKind::Del,
            text: removed,
        });
    } else {
        if !old_ws.is_empty() {
            out.push(Run {
                kind: RunKind::Del,
                text: old_ws,
            });
        }
        if !new_ws.is_empty() {
            out.push(Run {
                kind: RunKind::Add,
                text: new_ws,
            });
        }
    }
}

/// Spans and owned runs for a whitespace-only change (`old_text.trim() ==
/// new_text.trim()`), sharing the exact prefix/suffix placement rules of
/// [`word_spans_and_runs_with_profile_and_cap`] and
/// [`merged_runs_for_texts_with_profile_and_cap`] without invoking the
/// tokenizer, LCS DP, or `token_product_cap`.
///
/// When both leading and trailing whitespace differ, leading indentation is
/// suffix-aligned via [`crate::tape::spans::split_leading_indent`] and
/// trailing whitespace is prefix-aligned so shared whitespace stays attached
/// to the identical trimmed core on both sides.
pub(crate) fn spans_and_runs_for_trim_equal(
    old_text: &str,
    new_text: &str,
) -> (WordSpans, Vec<(RunKind, String)>) {
    debug_assert_eq!(old_text.trim(), new_text.trim());
    if let Some(runs) = fast_path_prefix_suffix_runs(old_text, new_text) {
        return spans_and_owned_runs(&runs);
    }
    let (old_lead, body, old_trail) = split_ws_around_trim(old_text);
    let (new_lead, _, new_trail) = split_ws_around_trim(new_text);
    let mut raw_runs = Vec::with_capacity(5);
    push_leading_ws_runs(&mut raw_runs, old_lead, new_lead);
    if !body.is_empty() {
        raw_runs.push(Run {
            kind: RunKind::Ctx,
            text: body,
        });
    }
    push_trailing_ws_runs(&mut raw_runs, old_trail, new_trail);

    let (spans, raw_owned) = spans_and_owned_runs(&raw_runs);
    let mut owned: Vec<(RunKind, String)> = Vec::with_capacity(raw_owned.len());
    for (kind, text) in raw_owned {
        if let Some((last_kind, last_text)) = owned.last_mut()
            && *last_kind == kind
        {
            last_text.push_str(&text);
        } else {
            owned.push((kind, text));
        }
    }
    (spans, owned)
}

fn merged_runs_for_texts_impl<'a>(
    old_text: &'a str,
    new_text: &'a str,
    profile: Option<&LangProfile>,
    cap: usize,
    for_evidence: bool,
) -> Vec<Run<'a>> {
    if let Some(runs) = fast_path_prefix_suffix_runs(old_text, new_text) {
        return runs;
    }

    let tape = if for_evidence {
        crate::tape::AlignmentTape::from_texts_for_evidence(old_text, new_text, profile, cap)
    } else {
        crate::tape::AlignmentTape::from_texts_with_cap(old_text, new_text, profile, cap)
    };
    tape.to_merged_runs()
}

/// Owned merged runs from a single profiled alignment tape without constructing
/// `WordSpans`, using [`DEFAULT_TOKEN_PRODUCT_CAP`].
pub fn owned_runs_for_texts_with_profile(
    old_text: &str,
    new_text: &str,
    profile: Option<&LangProfile>,
) -> Vec<(RunKind, String)> {
    owned_runs_for_texts_with_profile_and_cap(
        old_text,
        new_text,
        profile,
        DEFAULT_TOKEN_PRODUCT_CAP,
    )
}

/// Owned merged runs from a single profiled alignment tape with an explicit
/// token product cap.
pub fn owned_runs_for_texts_with_profile_and_cap(
    old_text: &str,
    new_text: &str,
    profile: Option<&LangProfile>,
    cap: usize,
) -> Vec<(RunKind, String)> {
    merged_runs_for_texts_with_profile_and_cap(old_text, new_text, profile, cap)
        .into_iter()
        .map(|r| (r.kind, r.text.to_string()))
        .collect()
}

#[inline]
fn truncate_for_trace(s: &str, max_len: usize) -> &str {
    match s.char_indices().nth(max_len) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

/**
 * Word-level change spans between an old and a new line with explicit token
 * product cap.
 */
#[tracing::instrument(
    level = "debug",
    ret,
    skip_all,
    fields(
        old = %truncate_for_trace(old_text, 40),
        new = %truncate_for_trace(new_text, 40),
        strategy = tracing::field::Empty,
        anchors = tracing::field::Empty,
        matched_chars = tracing::field::Empty,
        ratio = tracing::field::Empty
    )
)]
pub fn word_spans_with_profile_and_cap(
    old_text: &str,
    new_text: &str,
    profile: Option<&LangProfile>,
    cap: usize,
) -> WordSpans {
    word_spans_and_runs_with_profile_and_cap(old_text, new_text, profile, cap).0
}

/**
 * Word-level change spans plus the owned merged runs from a single
 * alignment tape build. Render unification: these runs always derive from
 * the same profiled tape as the spans, so render consuming them can never
 * contradict the spans' tape (see `merge::tests` agreement/divergence
 * pins).
 */
#[tracing::instrument(
    level = "debug",
    skip_all,
    fields(
        old = %truncate_for_trace(old_text, 40),
        new = %truncate_for_trace(new_text, 40),
        strategy = tracing::field::Empty,
        anchors = tracing::field::Empty,
        matched_chars = tracing::field::Empty,
        ratio = tracing::field::Empty
    )
)]
pub fn word_spans_and_runs_with_profile_and_cap(
    old_text: &str,
    new_text: &str,
    profile: Option<&LangProfile>,
    cap: usize,
) -> (WordSpans, Vec<(RunKind, String)>) {
    if let Some(runs) = fast_path_prefix_suffix_runs(old_text, new_text) {
        return spans_and_owned_runs(&runs);
    }

    let tape = crate::tape::AlignmentTape::from_texts_with_cap(old_text, new_text, profile, cap);
    let res = tape.to_spans();

    crate::ensure!(
        res.del
            .iter()
            .all(|&(start, end)| start <= end && end <= char_len(old_text)),
        "WordSpans del spans must fall within old_text bounds"
    );
    crate::ensure!(
        res.add
            .iter()
            .all(|&(start, end)| start <= end && end <= char_len(new_text)),
        "WordSpans add spans must fall within new_text bounds"
    );
    crate::ensure!(
        res.del.windows(2).all(|w| w[0].1 <= w[1].0),
        "WordSpans del spans must be non-overlapping and sorted"
    );
    crate::ensure!(
        res.add.windows(2).all(|w| w[0].1 <= w[1].0),
        "WordSpans add spans must be non-overlapping and sorted"
    );

    let runs = tape
        .to_merged_runs()
        .iter()
        .map(|r| (r.kind, r.text.to_string()))
        .collect();
    (res, runs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merged_runs_for_texts_matches_word_spans_and_runs_across_all_paths() {
        let rs = diffuse_syntax::registry::lang_profile("rs");
        let cases = [
            ("let x = 1;", "let x = 1;"),
            ("let x = 1;", "let x = 1; // tail"),
            ("let x = 1; // tail", "let x = 1;"),
            ("let x = 1;", "    let x = 1;"),
            ("    let x = 1;", "let x = 1;"),
            ("let alpha = compute(a, b);", "let beta = compute(a, c);"),
            ("", "added"),
            ("deleted", ""),
        ];
        for (old_text, new_text) in cases {
            let (_, expected) = word_spans_and_runs_with_profile(old_text, new_text, rs);
            let actual = owned_runs_for_texts_with_profile(old_text, new_text, rs);
            assert_eq!(
                actual, expected,
                "single-tape runs must match word_spans_and_runs_with_profile for ({old_text:?}, {new_text:?})"
            );
        }

        // Token-product cap fallback path.
        let (_, expected_cap) =
            word_spans_and_runs_with_profile_and_cap("a b c d", "e f g h", rs, 1);
        let actual_cap: Vec<(RunKind, String)> =
            merged_runs_for_texts_with_profile_and_cap("a b c d", "e f g h", rs, 1)
                .into_iter()
                .map(|r| (r.kind, r.text.to_string()))
                .collect();
        assert_eq!(actual_cap, expected_cap);
    }

    #[test]
    fn trim_equal_matches_prefix_suffix_and_diffs_both_boundaries() {
        let rs = diffuse_syntax::registry::lang_profile("rs");
        let single_side_cases = [
            ("let x = 1;", "let x = 1;"),
            ("  let x = 1;", "    let x = 1;"),
            ("    let x = 1;", "  let x = 1;"),
            ("let x = 1;  ", "let x = 1;"),
            ("let x = 1;", "let x = 1;  "),
            ("\tlet x = 1;", "    let x = 1;"),
            ("  \tlet x = 1;", "   let x = 1;"),
            ("let x = 1;  ", "    let x = 1;  "),
            ("    ", "  "),
            ("", "    "),
            ("    ", ""),
            ("\u{00a0}let x = 1;", "  let x = 1;"),
        ];
        for (old_text, new_text) in single_side_cases {
            let expected = word_spans_and_runs_with_profile(old_text, new_text, rs);
            let actual = spans_and_runs_for_trim_equal(old_text, new_text);
            assert_eq!(
                actual, expected,
                "trim_equal must match full alignment for ({old_text:?}, {new_text:?})"
            );
        }

        // When both leading and trailing whitespace differ, each boundary is
        // aligned independently using the shared prefix/suffix rules and
        // coalesced around the identical trimmed core.
        let (spans, runs) = spans_and_runs_for_trim_equal("  foo  ", "    foo ");
        assert_eq!(spans.del, vec![(6, 7)]);
        assert_eq!(spans.add, vec![(0, 2)]);
        assert_eq!(
            runs,
            vec![
                (RunKind::Add, "  ".to_string()),
                (RunKind::Ctx, "  foo ".to_string()),
                (RunKind::Del, " ".to_string()),
            ]
        );

        // Mixed tabs/spaces on the left + added trailing space on the right.
        let (spans, runs) = spans_and_runs_for_trim_equal("\ta b c;", "  a b c; ");
        assert_eq!(spans.del, vec![(0, 1)]);
        assert_eq!(spans.add, vec![(0, 2), (8, 9)]);
        assert_eq!(
            runs,
            vec![
                (RunKind::Del, "\t".to_string()),
                (RunKind::Add, "  ".to_string()),
                (RunKind::Ctx, "a b c;".to_string()),
                (RunKind::Add, " ".to_string()),
            ]
        );

        // Blank lines with differing whitespace remain exact without panic.
        let (spans, runs) = spans_and_runs_for_trim_equal("\t", "  ");
        assert_eq!(spans.del, vec![(0, 1)]);
        assert_eq!(spans.add, vec![(0, 2)]);
        assert_eq!(
            runs,
            vec![
                (RunKind::Del, "\t".to_string()),
                (RunKind::Add, "  ".to_string()),
            ]
        );

        // Dedented leading ws + added trailing ws, and mixed trailing ws.
        let (spans, runs) = spans_and_runs_for_trim_equal("    foo ", "  foo  ");
        assert_eq!(spans.del, vec![(0, 2)]);
        assert_eq!(spans.add, vec![(6, 7)]);
        assert_eq!(
            runs,
            vec![
                (RunKind::Del, "  ".to_string()),
                (RunKind::Ctx, "  foo ".to_string()),
                (RunKind::Add, " ".to_string()),
            ]
        );
        let (spans, runs) = spans_and_runs_for_trim_equal("  foo  ", "  foo\t");
        assert_eq!(spans.del, vec![(5, 7)]);
        assert_eq!(spans.add, vec![(5, 6)]);
        assert_eq!(
            runs,
            vec![
                (RunKind::Ctx, "  foo".to_string()),
                (RunKind::Del, "  ".to_string()),
                (RunKind::Add, "\t".to_string()),
            ]
        );
    }
}
