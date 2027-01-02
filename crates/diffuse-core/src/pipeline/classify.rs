//! Token syntax classification, SGR mapping, and hunk row building.

use std::{borrow::Cow, mem};

use diffuse_syntax::{
    classifier::{
        ClassifiedToken, for_each_classified_token, for_each_classified_token_with_header,
        for_each_line_classified_token_with_context, for_each_markdown_token_with_header,
        is_line_alignment_row,
    },
    color::TokenColor,
    fence::{FenceRegion, region_at},
    profile::{BlockCommentState, LangProfile},
    registry::lang_profile,
};

use crate::{
    merge::{RunKind, is_wholesale_mod, merged_runs_with_profile},
    parse::{Row, RowKind},
    wire::{CompactString, MovSide, OutputRow, OutputRun},
};

/// Convert a token slice into a [`CompactString`], storing strings up to 24
/// bytes inline without heap allocation.
#[inline]
pub fn token_cow(s: &str) -> CompactString {
    CompactString::new(s)
}

/// The merged runs with the semantic syntax colors on the common/add runs.
pub fn colored_runs(
    r: &Row,
    profile: Option<&LangProfile>,
    regions: &[FenceRegion],
) -> Vec<OutputRun> {
    colored_runs_with_next(r, None, profile, regions)
}

pub fn colored_runs_with_next(
    r: &Row,
    next_line: Option<&str>,
    profile: Option<&LangProfile>,
    regions: &[FenceRegion],
) -> Vec<OutputRun> {
    colored_runs_with_context(r, next_line, profile, regions, BlockCommentState::default())
}

pub fn colored_runs_with_context(
    r: &Row,
    next_line: Option<&str>,
    profile: Option<&LangProfile>,
    regions: &[FenceRegion],
    block_comment_state: BlockCommentState,
) -> Vec<OutputRun> {
    let mut out = Vec::new();
    let new_line = r.new_line();
    let region = new_line.and_then(|n| region_at(regions, n));

    let use_merged = matches!(r, Row::Mod { .. } | Row::Add { group: Some(_), .. })
        || !r.cached_runs().is_empty();

    if !use_merged {
        if matches!(r, Row::Add { .. } | Row::MovTgt { .. } | Row::Ctx { .. }) {
            let kind = if matches!(r, Row::Add { .. } | Row::MovTgt { .. }) {
                RunKind::Add
            } else {
                RunKind::Ctx
            };
            for_each_ctx_line_token(
                r.text(),
                new_line,
                next_line,
                profile,
                regions,
                block_comment_state,
                |t| {
                    if !t.text.is_empty() {
                        out.push(OutputRun {
                            kind,
                            color: t.color,
                            sgr: t.sgr,
                            text: token_cow(t.text),
                        });
                    }
                },
            );
        } else if !r.text().is_empty() {
            out.push(OutputRun {
                kind: RunKind::Del,
                color: TokenColor::Default,
                sgr: None,
                text: token_cow(r.text()),
            });
        }
        return out;
    }

    thread_local! {
        static CTX_SCRATCH: std::cell::RefCell<Vec<ClassifiedToken<'static>>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    let target_text: Cow<'_, str> =
        if matches!(r, Row::MovSrc { .. }) && !r.cached_runs().is_empty() {
            let mut s = String::new();
            for (kind, t) in r.cached_runs() {
                if !kind.is_del_like() {
                    s.push_str(t);
                }
            }
            Cow::Owned(s)
        } else {
            Cow::Borrowed(r.text())
        };

    CTX_SCRATCH.with(|cell| {
        let mut full_tokens = cell.borrow_mut();
        full_tokens.clear();
        for_each_ctx_line_token(
            &target_text,
            new_line,
            next_line,
            profile,
            regions,
            block_comment_state,
            |t| {
                // Safety: tokens are only accessed within this block while
                // target_text is alive.
                let tok_static =
                    unsafe { mem::transmute::<ClassifiedToken<'_>, ClassifiedToken<'static>>(t) };
                full_tokens.push(tok_static);
            },
        );

        let mut add_pos = 0usize;
        for run in merged_runs_with_profile(r, profile) {
            if run.kind.is_del_like() {
                // Old-side runs (`Del` and `MovedSrc`) are absent from the new
                // line, so emit them whole without new-side syntax slicing;
                // renderers style them in their respective `del`/`movsrc`
                // highlight channels.
                push_output_run(
                    &mut out,
                    OutputRun {
                        kind: run.kind,
                        color: TokenColor::Default,
                        sgr: None,
                        text: token_cow(run.text),
                    },
                );
            } else {
                let run_len = if run.text.is_ascii() {
                    run.text.len()
                } else {
                    run.text.chars().count()
                };
                let end_pos = add_pos + run_len;
                let mut had_frags = false;
                for_each_sliced_token(&full_tokens, add_pos, end_pos, |t| {
                    had_frags = true;
                    push_output_run(
                        &mut out,
                        OutputRun {
                            kind: run.kind,
                            color: t.color,
                            sgr: t.sgr,
                            text: token_cow(t.text),
                        },
                    );
                });
                add_pos = end_pos;
                if !had_frags {
                    let push_t = |t: ClassifiedToken| {
                        push_output_run(
                            &mut out,
                            OutputRun {
                                kind: run.kind,
                                color: t.color,
                                sgr: t.sgr,
                                text: token_cow(t.text),
                            },
                        );
                    };
                    match region {
                        Some(rg) => for_each_classified_token(
                            run.text,
                            rg.lang.as_deref().and_then(lang_profile),
                            push_t,
                        ),
                        None => {
                            if profile.is_some_and(|p| p.markdown) {
                                for_each_markdown_token_with_header(
                                    run.text,
                                    next_line.is_some_and(is_line_alignment_row),
                                    push_t,
                                );
                            } else {
                                for_each_classified_token_with_header(
                                    run.text,
                                    profile,
                                    next_line.is_some_and(is_line_alignment_row),
                                    push_t,
                                );
                            }
                        }
                    }
                }
            }
        }
        full_tokens.clear();
    });
    if out.is_empty() && r.text().is_empty() {
        if matches!(r, Row::Add { group: Some(_), .. }) {
            out.push(OutputRun {
                kind: RunKind::Add,
                color: TokenColor::Default,
                sgr: None,
                text: token_cow(""),
            });
        } else if matches!(r, Row::Del { group: Some(_), .. }) {
            out.push(OutputRun {
                kind: RunKind::Del,
                color: TokenColor::Default,
                sgr: None,
                text: token_cow(""),
            });
        }
    }
    out
}

#[inline(always)]
fn push_output_run(out: &mut Vec<OutputRun>, run: OutputRun) {
    if run.text.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut()
        && last.kind == run.kind
        && last.color == run.color
        && last.sgr == run.sgr
    {
        last.text.push_str(&run.text);
        return;
    }
    out.push(run);
}

pub(crate) fn for_each_ctx_line_token<'a>(
    text: &'a str,
    new_line: Option<u32>,
    next_line: Option<&str>,
    profile: Option<&LangProfile>,
    regions: &[FenceRegion],
    block_comment_state: BlockCommentState,
    mut f: impl FnMut(ClassifiedToken<'a>),
) {
    let is_delimiter = if regions.is_empty() || !profile.is_some_and(|p| p.fence.is_some()) {
        false
    } else if let Some(n) = new_line {
        let idx = regions.partition_point(|rg| rg.end + 1 < n);
        (idx < regions.len()
            && (n + 1 == regions[idx].start || (n > 0 && n - 1 == regions[idx].end)))
            || (idx + 1 < regions.len()
                && (n + 1 == regions[idx + 1].start || (n > 0 && n - 1 == regions[idx + 1].end)))
    } else {
        false
    };
    if is_delimiter {
        if let Some(strip) = profile.and_then(|p| p.fence_strip.as_ref())
            && let Some(m) = strip.find(text)
            && m.start() == 0
            && m.end() > 0
        {
            f(ClassifiedToken {
                color: TokenColor::Comment,
                sgr: None,
                text: &text[..m.end()],
            });
            f(ClassifiedToken {
                color: TokenColor::FenceBorder,
                sgr: None,
                text: &text[m.end()..],
            });
            return;
        }
        f(ClassifiedToken {
            color: TokenColor::FenceBorder,
            sgr: None,
            text,
        });
        return;
    }
    let region = new_line.and_then(|n| region_at(regions, n));
    for_each_line_classified_token_with_context(
        text,
        next_line,
        profile,
        region,
        block_comment_state,
        f,
    );
}

#[cfg(test)]
pub(crate) fn classify_ctx_line<'a>(
    text: &'a str,
    new_line: Option<u32>,
    profile: Option<&LangProfile>,
    regions: &[FenceRegion],
) -> Vec<ClassifiedToken<'a>> {
    let mut out = Vec::new();
    for_each_ctx_line_token(
        text,
        new_line,
        None,
        profile,
        regions,
        BlockCommentState::default(),
        |t| out.push(t),
    );
    out
}

fn for_each_sliced_token<'a>(
    tokens: &[ClassifiedToken<'a>],
    start_char: usize,
    end_char: usize,
    mut f: impl FnMut(ClassifiedToken<'a>),
) -> bool {
    let mut found = false;
    let mut pos = 0;
    for tok in tokens {
        let tok_len = if tok.text.is_ascii() {
            tok.text.len()
        } else {
            tok.text.chars().count()
        };
        let tok_start = pos;
        let tok_end = pos + tok_len;
        pos = tok_end;
        if tok_end <= start_char || tok_start >= end_char {
            continue;
        }
        let s = start_char.saturating_sub(tok_start);
        let e = end_char.min(tok_end) - tok_start;
        let piece: &'a str = if tok.text.is_ascii() {
            &tok.text[s..e]
        } else {
            crate::lcs::char_slice(tok.text, s, e)
        };
        if !piece.is_empty() {
            found = true;
            f(ClassifiedToken {
                color: tok.color,
                sgr: tok.sgr,
                text: piece,
            });
        }
    }
    found
}

/// Tokenizes and classifies a single context line into styled `OutputRun`s
/// based on file extension and line number.
pub fn context_line_runs(line_text: &str, line_num: Option<u32>, ext: &str) -> Vec<OutputRun> {
    context_line_runs_with_state(line_text, line_num, ext, BlockCommentState::default())
}

/// Tokenizes and classifies a single context line into styled `OutputRun`s
/// given the incoming multi-line `/* ... */` block-comment state.
pub fn context_line_runs_with_state(
    line_text: &str,
    line_num: Option<u32>,
    ext: &str,
    block_comment_state: BlockCommentState,
) -> Vec<OutputRun> {
    let profile = lang_profile(ext);
    let mut runs = Vec::new();
    for_each_ctx_line_token(
        line_text,
        line_num,
        None,
        profile,
        &[],
        block_comment_state,
        |tk| {
            if !tk.text.is_empty() {
                runs.push(OutputRun {
                    kind: crate::merge::RunKind::Ctx,
                    color: tk.color,
                    sgr: tk.sgr,
                    text: CompactString::new(tk.text),
                });
            }
        },
    );
    crate::wire::run::canonicalize_runs_owned(runs)
}

pub fn build_hunk_output_row(
    r: &Row,
    next_line: Option<&str>,
    profile: Option<&LangProfile>,
    regions: &[FenceRegion],
) -> OutputRow {
    build_hunk_output_row_with_state(r, next_line, profile, regions, BlockCommentState::default())
}

pub fn build_hunk_output_row_with_state(
    r: &Row,
    next_line: Option<&str>,
    profile: Option<&LangProfile>,
    regions: &[FenceRegion],
    block_comment_state: BlockCommentState,
) -> OutputRow {
    let (kind, mov_side, new_line, old_line) = match r {
        Row::MovSrc { line, .. } => (RowKind::Mov, Some(MovSide::Src), None, Some(line.num)),
        Row::MovTgt { line, .. } => (RowKind::Mov, Some(MovSide::Tgt), Some(line.num), None),
        _ => (r.kind(), None, r.new_line(), r.old_line()),
    };
    let runs = crate::wire::run::canonicalize_runs_owned(colored_runs_with_context(
        r,
        next_line,
        profile,
        regions,
        block_comment_state,
    ));
    let indent_only_mod = matches!(r, Row::Mod { .. }) && OutputRow::is_indent_only_runs(&runs);
    let kind = if indent_only_mod { RowKind::Ctx } else { kind };
    OutputRow {
        kind,
        mov_side,
        new_line,
        old_line,
        runs,
        wholesale: !indent_only_mod && matches!(r, Row::Mod { .. }) && is_wholesale_mod(r),
        group: r.group(),
    }
}

#[cfg(test)]
mod tests {
    use diffuse_syntax::{color::TokenColor, fence::FenceRegion, registry::lang_profile};

    use super::*;
    use crate::{
        lcs::{merged_runs_for_evidence_with_profile, word_spans_with_profile},
        merge::RunKind,
        parse::{AddLine, DelLine, Row},
        wire::OutputRun,
    };

    #[test]
    fn test_fence_delimiter_line_preserves_comment_prefix_color() {
        let profile = lang_profile("rs");
        let regions = vec![FenceRegion {
            start: 2,
            end: 3,
            lang: Some("rs".to_string()),
        }];
        let tokens = classify_ctx_line("/// ```ignore", Some(1), profile, &regions);
        assert_eq!(
            tokens.len(),
            2,
            "delimiter line produces 2 tokens (prefix + fence)"
        );
        assert_eq!(
            tokens[0].color,
            TokenColor::Comment,
            "comment prefix is com"
        );
        assert_eq!(tokens[0].text, "/// ");
        assert_eq!(tokens[1].color, TokenColor::FenceBorder, "fence is fbo");
        assert_eq!(tokens[1].text, "```ignore");
    }

    #[test]
    fn test_markup_embedded_boundaries_keep_tag_highlighting() {
        use diffuse_syntax::fence::fence_regions;

        let xml = lang_profile("xml");
        let svg_lines = [
            "<svg>",
            "  <style>",
            "    .a { color: #fff; }",
            "  </style>",
            "</svg>",
        ];
        let svg_regions = fence_regions(&svg_lines, xml);
        let style_open = classify_ctx_line(svg_lines[1], Some(2), xml, &svg_regions);
        assert!(
            !style_open
                .iter()
                .any(|t| t.color == TokenColor::FenceBorder),
            "SVG <style> must not be dimmed as FenceBorder: {style_open:?}"
        );
        assert!(
            style_open
                .iter()
                .any(|t| t.color == TokenColor::Keyword && t.text == "style"),
            "SVG <style> tag name must be Keyword: {style_open:?}"
        );
        assert!(
            style_open
                .iter()
                .any(|t| t.color == TokenColor::Punctuation && t.text == "<"),
            "SVG <style> `<` must be Punctuation: {style_open:?}"
        );
        let css_line = classify_ctx_line(svg_lines[2], Some(3), xml, &svg_regions);
        assert!(
            css_line
                .iter()
                .any(|t| t.color == TokenColor::Type && t.text == "a"),
            "CSS selector inside SVG <style> must be Type: {css_line:?}"
        );
        assert!(
            css_line
                .iter()
                .any(|t| t.color == TokenColor::Attribute && t.text == "color"),
            "CSS property inside SVG <style> must be Attribute: {css_line:?}"
        );
        assert!(
            css_line
                .iter()
                .any(|t| t.color == TokenColor::Literal && t.text == "#fff"),
            "CSS hex literal inside SVG <style> must be Literal: {css_line:?}"
        );
        let style_close = classify_ctx_line(svg_lines[3], Some(4), xml, &svg_regions);
        assert!(
            !style_close
                .iter()
                .any(|t| t.color == TokenColor::FenceBorder),
            "SVG </style> must not be dimmed as FenceBorder: {style_close:?}"
        );
        assert!(
            style_close
                .iter()
                .any(|t| t.color == TokenColor::Keyword && t.text == "style"),
            "SVG </style> tag name must be Keyword: {style_close:?}"
        );

        let html = lang_profile("html");
        let html_lines = [
            "<script type=\"application/ld+json\">",
            "  {\"ok\": true}",
            "</script>",
        ];
        let html_regions = fence_regions(&html_lines, html);
        let script_open = classify_ctx_line(html_lines[0], Some(1), html, &html_regions);
        assert!(
            !script_open
                .iter()
                .any(|t| t.color == TokenColor::FenceBorder),
            "HTML <script> must not be dimmed as FenceBorder: {script_open:?}"
        );
        assert!(
            script_open
                .iter()
                .any(|t| t.color == TokenColor::Keyword && t.text == "script"),
            "{script_open:?}"
        );
        assert!(
            script_open
                .iter()
                .any(|t| t.color == TokenColor::Attribute && t.text == "type"),
            "{script_open:?}"
        );
        assert!(
            script_open
                .iter()
                .any(|t| t.color == TokenColor::Operator && t.text == "="),
            "{script_open:?}"
        );
        assert!(
            script_open
                .iter()
                .any(|t| t.color == TokenColor::String && t.text == "\"application/ld+json\""),
            "{script_open:?}"
        );
        let json_line = classify_ctx_line(html_lines[1], Some(2), html, &html_regions);
        assert!(
            json_line
                .iter()
                .any(|t| t.color == TokenColor::Attribute && t.text == "\"ok\""),
            "{json_line:?}"
        );
        assert!(
            json_line
                .iter()
                .any(|t| t.color == TokenColor::Literal && t.text == "true"),
            "{json_line:?}"
        );
        let script_close = classify_ctx_line(html_lines[2], Some(3), html, &html_regions);
        assert!(
            !script_close
                .iter()
                .any(|t| t.color == TokenColor::FenceBorder),
            "{script_close:?}"
        );
        assert!(
            script_close
                .iter()
                .any(|t| t.color == TokenColor::Keyword && t.text == "script"),
            "{script_close:?}"
        );
    }

    // Render unification: a row carrying cached merged runs must render those
    // cached runs verbatim, while an uncached row falls back to recomputing the
    // polished render tape.
    #[test]
    fn test_colored_runs_prefers_cached_profiled_runs() {
        let profile = lang_profile("rs");
        let del = "    assert_eq!(f.hunks[0].rows.len(), 8); // lines 10..=17";
        let add = "    assert_eq!(f.hunks[0].rows.len(), 18); // lines 5..=22 (6 above + mod11 + ctx12..15 + mod16 + 6 below)";
        let spans = word_spans_with_profile(del, add, profile);
        let plain = Row::mod_with_spans(DelLine::new(1, del), AddLine::new(1, add), spans.clone());
        let kinds = |runs: &[OutputRun]| {
            runs.iter()
                .map(|r| (format!("{:?}", r.kind), r.text.to_string()))
                .collect::<Vec<_>>()
        };
        assert!(
            kinds(&colored_runs(&plain, None, &[]))
                .contains(&("Del".to_string(), "8); // lines 10..=17".to_string())),
            "uncached row recomputes the polished render tape"
        );

        let cached: Vec<(RunKind, String)> =
            merged_runs_for_evidence_with_profile(del, add, profile)
                .into_iter()
                .map(|r| (r.kind, r.text.to_string()))
                .collect();
        let stored =
            Row::mod_with_alignment(DelLine::new(1, del), AddLine::new(1, add), spans, cached);
        let rendered = kinds(&colored_runs(&stored, None, &[]));
        for want in [("Del", "10"), ("Add", "5"), ("Ctx", "..="), ("Del", "17")] {
            assert!(
                rendered.contains(&(want.0.to_string(), want.1.to_string())),
                "cached row must render its stored runs verbatim, missing {want:?}"
            );
        }
    }
}
