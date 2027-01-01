//! Fence region detection — finds the `FenceRegion` spans (fenced code blocks)
//! inside a file's line sequence, and provides lookup helpers.

use super::{
    profile::{BlockCommentState, LangProfile},
    registry::lang_profile,
};

/// A syntax region: the span of lines (1-indexed, inclusive) whose content
/// classifies with a different language than the file's — the fenced code.
/// The delimiter lines (start-1 / end+1, when within the file) classify in
/// the file's default and render muted. `lang` = the region language (None
/// = the plain "code" style — no syntax, no highlighting).
#[derive(Clone, Debug, PartialEq)]
pub struct FenceRegion {
    pub start: u32,
    pub end: u32,
    pub lang: Option<String>,
}

/// Walk the file's lines and find its fence regions — the generic version of
/// the renderer's old markdown-only fence toggle. A line matching the
/// profile's fence pattern toggles (open on the first match, close on the
/// next — no nesting); the region language = the captured group, or the
/// profile's `unlabeled_fence_lang`, or the plain "code" style. An
/// unterminated fence runs to the file's end.
pub fn fence_regions<S: AsRef<str>>(
    lines: &[S],
    profile: Option<&LangProfile>,
) -> Vec<FenceRegion> {
    let Some(profile) = profile else {
        return Vec::new();
    };
    let Some(fence) = profile.fence.as_ref() else {
        return Vec::new();
    };
    let mut regions: Vec<FenceRegion> = Vec::new();
    // None = closed; Some(None) = open (plain); Some(Some(lang)) = open.
    let mut state: Option<Option<String>> = None;
    let mut region_start: u32 = 0;
    for (i, line) in lines.iter().enumerate() {
        let line = line.as_ref();
        let n = (i + 1) as u32;
        if fence.is_match(line) {
            let captured_tag = fence
                .captures(line)
                .and_then(|c| c.iter().last().flatten())
                .map(|m| m.as_str().trim())
                .unwrap_or("");
            match state {
                None => {
                    let lang = if captured_tag.is_empty() {
                        profile.unlabeled_fence_lang.map(String::from)
                    } else {
                        Some(captured_tag.to_string())
                    };
                    state = Some(lang);
                    region_start = n + 1;
                }
                Some(_) => {
                    if !captured_tag.is_empty() {
                        // A tagged fence line (`/// ```ignore`) is an opening
                        // fence — if a previous fence
                        // was unclosed, close it at n-1 and start a new region
                        // at n+1.
                        if region_start < n {
                            regions.push(FenceRegion {
                                start: region_start,
                                end: n - 1,
                                lang: state.clone().flatten(),
                            });
                        }
                        state = Some(Some(captured_tag.to_string()));
                        region_start = n + 1;
                    } else {
                        // A bare fence (`/// ```) closes the open region.
                        if region_start < n {
                            regions.push(FenceRegion {
                                start: region_start,
                                end: n - 1,
                                lang: state.clone().flatten(),
                            });
                        }
                        state = None;
                    }
                }
            }
        }
    }
    if let Some(lang) = state {
        let last = lines.len() as u32;
        if region_start <= last {
            regions.push(FenceRegion {
                start: region_start,
                end: last,
                lang,
            });
        }
    }
    regions
}

/// The line's region (if its line number is inside a fence region's code
/// span) — the renderer's ctx/tail rows look up their line's language here.
pub fn region_at(regions: &[FenceRegion], line: u32) -> Option<&FenceRegion> {
    let idx = regions.partition_point(|r| r.end < line);
    if idx < regions.len() && regions[idx].start <= line && line <= regions[idx].end {
        Some(&regions[idx])
    } else {
        None
    }
}

/// Resolve the `LangProfile` for a `FenceRegion` (via its `lang` tag).
pub fn region_profile(region: &FenceRegion) -> Option<&'static LangProfile> {
    region.lang.as_deref().and_then(lang_profile)
}

/// Computes incoming `/* ... */` block-comment state for every line (0-indexed
/// corresponding to `lines`), tracking `file_profile` outside fence regions and
/// resetting to `BlockCommentState::default()` at each fence region boundary.
///
/// Returns an empty `Vec` when neither `file_profile` nor any region profile
/// supports block comments.
pub fn block_comment_states<S: AsRef<str>>(
    lines: &[S],
    file_profile: Option<&LangProfile>,
    regions: &[FenceRegion],
) -> Vec<BlockCommentState> {
    let any_block = file_profile.is_some_and(LangProfile::has_multiline_lex_state)
        || regions
            .iter()
            .any(|rg| region_profile(rg).is_some_and(LangProfile::has_multiline_lex_state));
    if !any_block {
        return Vec::new();
    }

    let fence_strip = file_profile.and_then(|p| p.fence_strip.as_ref());
    let mut out = Vec::with_capacity(lines.len());
    let mut file_state = BlockCommentState::default();
    let mut region_state = BlockCommentState::default();
    let mut active_region_start: Option<u32> = None;

    for (i, line) in lines.iter().enumerate() {
        let line = line.as_ref();
        let line_num = (i + 1) as u32;
        if let Some(rg) = region_at(regions, line_num) {
            if active_region_start != Some(rg.start) {
                active_region_start = Some(rg.start);
                region_state = BlockCommentState::default();
            }
            let effective = if let Some(strip) = fence_strip
                && let Some(m) = strip.find(line)
                && m.start() == 0
                && m.end() > 0
            {
                &line[m.end()..]
            } else {
                line
            };
            if let Some(rp) = region_profile(rg)
                && rp.has_multiline_lex_state()
            {
                out.push(region_state);
                region_state = rp.advance_block_comment_state(effective, region_state);
            } else {
                out.push(BlockCommentState::default());
            }
        } else {
            active_region_start = None;
            region_state = BlockCommentState::default();
            if let Some(fp) = file_profile
                && fp.has_multiline_lex_state()
            {
                out.push(file_state);
                file_state = fp.advance_block_comment_state(line, file_state);
            } else {
                out.push(BlockCommentState::default());
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use std::{ptr::addr_eq, string::ToString};

    use super::*;

    // Rust doc-comment fences with doctest execution modifiers — `no_run`,
    // `ignore`, `should_panic`, `compile_fail`, `edition2021`, `ignore_linux`,
    // and combos like `rust,no_run,edition2021` — still contain valid Rust
    // syntax and must open a region that RESOLVES to the `rs` profile. The
    // fence regex's capture group must accept commas, and `lang_profile` must
    // recognize the modifier list as Rust (bare `no_run`/`edition*` tags imply
    // Rust inside a `.rs` doc). The region's `lang` carries the raw tag; the
    // profile is resolved per-row via `lang_profile(lang)`.
    fn lines(v: &[&str]) -> Vec<String> {
        v.iter().map(ToString::to_string).collect()
    }

    /// Assert the region's tag resolves to a target profile key.
    fn region_is(rs: &LangProfile, doc: &[String], want: &str) {
        let regions = fence_regions(doc, Some(rs));
        assert_eq!(regions.len(), 1, "should open exactly one region");
        let lang = regions[0].lang.as_deref().expect("region has a lang");
        let resolved = lang_profile(lang).expect("lang resolves to a profile");
        let want_prof = lang_profile(want).unwrap();
        assert!(
            addr_eq(resolved, want_prof),
            "tag `{lang}` must resolve to the `{want}` profile"
        );
    }

    #[test]
    fn rust_doc_fence_with_execution_modifier_opens_rust_region() {
        let rs = lang_profile("rs").unwrap();
        let cases = [
            "```rust",
            "```rust,no_run",
            "```no_run",
            "```should_panic",
            "```compile_fail",
            "```ignore",
            "```edition2021",
            "```ignore_linux",
            "```rust,no_run,edition2021",
            "```no_run,ignore",
        ];
        for tag in cases {
            let doc = lines(&[
                "/// leading prose.",
                &format!("/// {tag}"),
                "/// let x = 42;",
                "/// ```",
                "/// trailing prose.",
            ]);
            region_is(rs, &doc, "rs");
            // The code line (line 3) is inside the region bounded by the
            // opening fence (line 2) and closing fence (line 4).
            let regions = fence_regions(&doc, Some(rs));
            assert_eq!(regions[0].start, 3);
            assert_eq!(regions[0].end, 3);
        }
    }

    #[test]
    fn rust_doc_fence_unlabeled_defaults_to_rust() {
        let rs = lang_profile("rs").unwrap();
        let doc = lines(&["/// ```", "/// let x = 5;", "/// ```"]);
        region_is(rs, &doc, "rs");
    }

    #[test]
    fn rust_doc_fence_named_other_language_overrides_rust_default() {
        // A ` ```python ` example embedded in a rust crate's doc highlights
        // as python, not rust — the language alias takes precedence over the
        // implied-rust default.
        let rs = lang_profile("rs").unwrap();
        let doc = lines(&["/// ```python", "/// def f(): pass", "/// ```"]);
        region_is(rs, &doc, "py");
    }

    #[test]
    fn md_fence_with_rust_modifier_opens_rust_region() {
        let md = lang_profile("md").unwrap();
        let doc = lines(&["```rust,no_run", "let x = 42;", "```"]);
        let regions = fence_regions(&doc, Some(md));
        assert_eq!(regions.len(), 1);
        let lang = regions[0].lang.as_deref().expect("region has a lang");
        assert!(
            addr_eq(lang_profile(lang).unwrap(), lang_profile("rs").unwrap()),
            "md fence tag `{lang}` must resolve to the rs profile"
        );
    }

    #[test]
    fn fence_regions_unclosed_ignore_block_does_not_invert_subsequent_prose() {
        let rs = lang_profile("rs").unwrap();
        let lines = vec![
            "/// ```ignore".to_string(),
            "/// let x = 1;".to_string(),
            "/// ```ignore".to_string(),
            "/// let y = 2;".to_string(),
            "/// ```".to_string(),
            "/// **Closure / `fn` item (typed handle)** — a single serialized payload in,"
                .to_string(),
            "/// ```ignore".to_string(),
            "/// let z = 3;".to_string(),
            "/// ```".to_string(),
        ];
        let regions = fence_regions(&lines, Some(rs));
        let line6_region = region_at(&regions, 6);
        assert!(
            line6_region.is_none(),
            "line 6 prose comment is NOT inside a code fence region"
        );
    }

    #[test]
    fn block_comment_states_tracks_files_and_fences() {
        let js = lang_profile("js").unwrap();
        let rs = lang_profile("rs").unwrap();
        let md = lang_profile("md").unwrap();
        let py = lang_profile("py").unwrap();
        let none = BlockCommentState::default();

        // Plain JS file: doc block, plain block, banner, empty `/**/`.
        let js_doc = lines(&[
            "/**",
            " * body",
            " */",
            "/* plain",
            " * body",
            " */",
            "/*** banner",
            " * line",
            " */",
            "/**/",
            "const x = 1;",
        ]);
        assert_eq!(
            block_comment_states(&js_doc, Some(js), &[]),
            vec![
                none,
                BlockCommentState::doc(1),
                BlockCommentState::doc(1),
                none,
                BlockCommentState::plain(1),
                BlockCommentState::plain(1),
                none,
                BlockCommentState::plain(1),
                BlockCommentState::plain(1),
                none,
                none,
            ]
        );

        // Plain Rust file with nested `/** /* */ */` keeps `is_doc = true`.
        let rs_doc = lines(&[
            "/** outer",
            "/* inner",
            "inner end */",
            "outer end */",
            "let x = 1;",
        ]);
        assert_eq!(
            block_comment_states(&rs_doc, Some(rs), &[]),
            vec![
                none,
                BlockCommentState::doc(1),
                BlockCommentState::doc(2),
                BlockCommentState::doc(1),
                none,
            ]
        );

        // Markdown file with fenced `js` multi-line doc block comment.
        let md_doc = lines(&[
            "# Title",
            "```js",
            "/**",
            " * note",
            " */",
            "const a = 1;",
            "```",
            "after",
        ]);
        let md_regions = fence_regions(&md_doc, Some(md));
        assert_eq!(
            block_comment_states(&md_doc, Some(md), &md_regions),
            vec![
                none,
                none,
                none,
                BlockCommentState::doc(1),
                BlockCommentState::doc(1),
                none,
                none,
                none,
            ]
        );

        // Rust `///` doc-comment fence containing a multi-line `/* ... */` block comment.
        let doc_fence = lines(&[
            "/// ```rust",
            "/// /* open",
            "/// inner",
            "/// */",
            "/// let x = 1;",
            "/// ```",
        ]);
        let doc_regions = fence_regions(&doc_fence, Some(rs));
        assert_eq!(
            block_comment_states(&doc_fence, Some(rs), &doc_regions),
            vec![
                none,
                none,
                BlockCommentState::plain(1),
                BlockCommentState::plain(1),
                none,
                none,
            ]
        );

        // Languages without block comments and plain markdown return empty vec.
        let py_doc = lines(&["x = 1", "y = 2"]);
        assert!(block_comment_states(&py_doc, Some(py), &[]).is_empty());
        let plain_md = lines(&["# Title", "Body"]);
        assert!(block_comment_states(&plain_md, Some(md), &[]).is_empty());
    }
}
