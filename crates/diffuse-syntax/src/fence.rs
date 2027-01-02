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
    if profile.is_markup() {
        return markup_fence_regions(lines, profile.name == "astro", profile.name == "php");
    }
    let Some(fence) = profile.fence.as_ref() else {
        return Vec::new();
    };
    let mut regions: Vec<FenceRegion> = Vec::new();
    let mut start_idx = 0usize;
    if profile.markdown
        && let Some((fm_region, next_idx)) = detect_markdown_frontmatter(lines)
    {
        regions.push(fm_region);
        start_idx = next_idx;
    }
    // None = closed; Some(None) = open (plain); Some(Some(lang)) = open.
    let mut state: Option<Option<String>> = None;
    let mut region_start: u32 = 0;
    for (i, line) in lines.iter().enumerate().skip(start_idx) {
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

/// Determine whether an opening HTML/SVG tag embeds an inline language block.
///
/// Returns:
/// - `None` if `tag_name` is not `<style>`/`<script>`, or if `<script>` has a
///   `src` attribute (external script).
/// - `Some(Some(lang))` for recognized embedded languages (`"css"`, `"js"`,
///   `"json"`).
/// - `Some(None)` for explicit unrecognized `type` values (plain unhighlighted
///   region).
pub(crate) fn embedded_markup_lang(tag_name: &str, attrs: &str) -> Option<Option<&'static str>> {
    let is_style = tag_name.eq_ignore_ascii_case("style");
    let is_script = tag_name.eq_ignore_ascii_case("script");
    if !is_style && !is_script {
        return None;
    }

    let mut has_src = false;
    let mut type_val: Option<&str> = None;
    let mut lang_val: Option<&str> = None;

    let bytes = attrs.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    while i < n {
        while i < n && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= n {
            break;
        }
        let name_start = i;
        while i < n && !bytes[i].is_ascii_whitespace() && !matches!(bytes[i], b'=' | b'>' | b'/') {
            i += 1;
        }
        let name = &attrs[name_start..i];
        while i < n && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let val = if i < n && bytes[i] == b'=' {
            i += 1;
            while i < n && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < n && matches!(bytes[i], b'"' | b'\'') {
                let q = bytes[i];
                i += 1;
                let vstart = i;
                while i < n && bytes[i] != q {
                    i += 1;
                }
                let vend = i;
                if i < n {
                    i += 1;
                }
                Some(&attrs[vstart..vend])
            } else {
                let vstart = i;
                while i < n && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                    i += 1;
                }
                Some(&attrs[vstart..i])
            }
        } else {
            if name.is_empty() {
                i += 1;
            }
            None
        };

        if name.eq_ignore_ascii_case("src") {
            has_src = true;
        } else if name.eq_ignore_ascii_case("type") {
            type_val = val;
        } else if name.eq_ignore_ascii_case("lang") {
            lang_val = val;
        }
    }

    if is_script {
        if has_src {
            return None;
        }
        if let Some(raw_lang) = lang_val {
            let lang = raw_lang.trim().to_ascii_lowercase();
            return match lang.as_str() {
                "" => Some(Some("js")),
                "ts" | "typescript" => Some(Some("ts")),
                "js" | "javascript" => Some(Some("js")),
                "jsx" | "tsx" => Some(Some("jsx")),
                "json" => Some(Some("json")),
                _ => Some(None),
            };
        }
        let Some(raw) = type_val else {
            return Some(Some("js"));
        };
        let mime = raw
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if mime.is_empty()
            || matches!(
                mime.as_str(),
                "text/javascript"
                    | "application/javascript"
                    | "module"
                    | "text/ecmascript"
                    | "application/ecmascript"
            )
        {
            Some(Some("js"))
        } else if matches!(
            mime.as_str(),
            "application/json" | "application/ld+json" | "importmap" | "speculationrules"
        ) || mime.ends_with("+json")
        {
            Some(Some("json"))
        } else {
            Some(None)
        }
    } else {
        if let Some(raw_lang) = lang_val {
            let lang = raw_lang.trim().to_ascii_lowercase();
            return match lang.as_str() {
                "" | "css" | "postcss" => Some(Some("css")),
                "scss" | "sass" => Some(Some("scss")),
                "less" => Some(Some("less")),
                _ => Some(None),
            };
        }
        let Some(raw) = type_val else {
            return Some(Some("css"));
        };
        let mime = raw
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if mime.is_empty() || mime == "text/css" {
            Some(Some("css"))
        } else {
            Some(None)
        }
    }
}

/// Find the first ASCII case-insensitive closing tag `</<tag_name>...>` in
/// `text`, returning `(start_of_close_tag, end_after_gt)`.
pub(crate) fn find_closing_markup_tag(text: &str, tag_name: &str) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let tbytes = tag_name.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    while i + 2 + tbytes.len() <= n {
        if bytes[i] == b'<'
            && bytes[i + 1] == b'/'
            && bytes[i + 2..i + 2 + tbytes.len()].eq_ignore_ascii_case(tbytes)
        {
            let after = i + 2 + tbytes.len();
            let valid_boundary = bytes
                .get(after)
                .is_none_or(|b| *b == b'>' || b.is_ascii_whitespace());
            if valid_boundary {
                let mut j = after;
                while j < n && bytes[j] != b'>' {
                    j += 1;
                }
                let end = if j < n { j + 1 } else { n };
                return Some((i, end));
            }
        }
        i += 1;
    }
    None
}

/// Find the end byte offset of an opening tag body (just after `>`), tracking
/// whether the tag self-closed (`/>`). Returns `None` if `>` is not on this
/// slice.
fn scan_tag_close(text: &str, mut i: usize) -> Option<(usize, bool)> {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut last_non_ws: Option<u8> = None;
    while i < n {
        let b = bytes[i];
        if b == b'"' || b == b'\'' {
            let q = b;
            i += 1;
            while i < n && bytes[i] != q {
                i += 1;
            }
            if i < n {
                i += 1;
            }
            last_non_ws = Some(q);
            continue;
        }
        if b == b'>' {
            return Some((i + 1, last_non_ws == Some(b'/')));
        }
        if !b.is_ascii_whitespace() {
            last_non_ws = Some(b);
        }
        i += 1;
    }
    None
}

struct ActiveMarkupRegion {
    tag: &'static str,
    start: u32,
    lang: Option<String>,
}

struct PendingMarkupOpener {
    tag: &'static str,
    attrs: String,
}

/// Detect leading YAML (`---` ... `---`/`...`) or TOML (`+++` ... `+++`)
/// frontmatter at line 1 of a Markdown document. Requires a closing delimiter
/// and at least one key/value separator (`:` for YAML, `=` for TOML) so
/// horizontal rules separated by prose are not misclassified.
fn detect_markdown_frontmatter<S: AsRef<str>>(lines: &[S]) -> Option<(FenceRegion, usize)> {
    let first = lines.first()?.as_ref().trim();
    let (lang, closes, sep) = match first {
        "---" => ("yaml", ["---", "..."], ':'),
        "+++" => ("toml", ["+++", "+++"], '='),
        _ => return None,
    };
    let mut saw_kv = false;
    for (idx, line) in lines.iter().enumerate().skip(1) {
        let t = line.as_ref().trim();
        if closes.contains(&t) {
            if !saw_kv || idx <= 1 {
                return None;
            }
            return Some((
                FenceRegion {
                    start: 2,
                    end: idx as u32,
                    lang: Some(lang.to_string()),
                },
                idx + 1,
            ));
        }
        if !t.is_empty() && !t.starts_with('#') && t.contains(sep) {
            saw_kv = true;
        }
    }
    None
}

/// Scan PHP code on a line starting at `i` for closing `?>`, updating
/// persistent block-comment and quote state across lines.
///
/// Note: in PHP, single-line `//` and `#` comments terminate at `?>`.
fn scan_php_close_tag(
    line: &str,
    mut i: usize,
    in_block_comment: &mut bool,
    in_quote: &mut Option<u8>,
) -> Option<usize> {
    let bytes = line.as_bytes();
    let n = bytes.len();
    while i < n {
        let b = bytes[i];
        if *in_block_comment {
            if bytes[i..].starts_with(b"*/") {
                *in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if let Some(q) = *in_quote {
            if b == b'\\' {
                i = (i + 2).min(n);
                continue;
            }
            if b == q {
                *in_quote = None;
            }
            i += 1;
            continue;
        }
        if bytes[i..].starts_with(b"?>") {
            return Some(i);
        }
        if bytes[i..].starts_with(b"//") || (b == b'#' && bytes.get(i + 1) != Some(&b'[')) {
            if let Some(rel) = line[i..].find("?>") {
                return Some(i + rel);
            }
            break;
        }
        if bytes[i..].starts_with(b"/*") {
            *in_block_comment = true;
            i += 2;
            continue;
        }
        if b == b'\'' || b == b'"' {
            *in_quote = Some(b);
            i += 1;
            continue;
        }
        i += 1;
    }
    None
}

/// Walk HTML, XML, SFC, or PHP lines and detect multi-line `<style>` / `<script>`
/// regions (plus leading `---` TS frontmatter for Astro and multi-line
/// `<?php ... ?>` / `<?= ... ?>` regions for PHP) while respecting
/// `<!-- ... -->` comments and `<![CDATA[...]]>` sections.
fn markup_fence_regions<S: AsRef<str>>(
    lines: &[S],
    allow_frontmatter: bool,
    is_php: bool,
) -> Vec<FenceRegion> {
    let mut regions: Vec<FenceRegion> = Vec::new();
    let mut start_idx = 0usize;
    if allow_frontmatter
        && lines.first().is_some_and(|l| l.as_ref().trim() == "---")
        && let Some(close_idx) = lines
            .iter()
            .enumerate()
            .skip(1)
            .find_map(|(idx, l)| (l.as_ref().trim() == "---").then_some(idx))
    {
        if close_idx > 1 {
            regions.push(FenceRegion {
                start: 2,
                end: close_idx as u32,
                lang: Some("ts".to_string()),
            });
        }
        start_idx = close_idx + 1;
    }

    let mut in_comment = false;
    let mut in_cdata = false;
    let mut active: Option<ActiveMarkupRegion> = None;
    let mut pending: Option<PendingMarkupOpener> = None;
    let mut php_start: Option<u32> = None;
    let mut php_block_comment = false;
    let mut php_quote: Option<u8> = None;

    for (idx, line) in lines.iter().enumerate().skip(start_idx) {
        let line = line.as_ref();
        let line_num = (idx + 1) as u32;
        let bytes = line.as_bytes();
        let n = bytes.len();
        let mut i = 0usize;

        while i < n {
            if let Some(start) = php_start {
                if let Some(close_pos) =
                    scan_php_close_tag(line, i, &mut php_block_comment, &mut php_quote)
                {
                    if start < line_num {
                        regions.push(FenceRegion {
                            start,
                            end: line_num - 1,
                            lang: Some("php_code".to_string()),
                        });
                    }
                    php_start = None;
                    php_block_comment = false;
                    php_quote = None;
                    i = close_pos + 2;
                    continue;
                }
                break;
            }

            if let Some(ref act) = active {
                if let Some((_rel, end_after_gt)) = find_closing_markup_tag(&line[i..], act.tag) {
                    if act.start < line_num {
                        regions.push(FenceRegion {
                            start: act.start,
                            end: line_num - 1,
                            lang: act.lang.clone(),
                        });
                    }
                    active = None;
                    i += end_after_gt;
                    continue;
                }
                break;
            }

            if in_comment {
                if let Some(rel) = line[i..].find("-->") {
                    in_comment = false;
                    i += rel + 3;
                    continue;
                }
                break;
            }

            if in_cdata {
                if let Some(rel) = line[i..].find("]]>") {
                    in_cdata = false;
                    i += rel + 3;
                    continue;
                }
                break;
            }

            if let Some(mut opener) = pending.take() {
                if let Some((end_after_gt, self_closed)) = scan_tag_close(line, i) {
                    let close_byte = end_after_gt - 1;
                    let attrs_end = if self_closed {
                        close_byte.saturating_sub(1)
                    } else {
                        close_byte
                    };
                    if !opener.attrs.is_empty() {
                        opener.attrs.push(' ');
                    }
                    opener.attrs.push_str(&line[i..attrs_end]);
                    i = end_after_gt;
                    if !self_closed
                        && let Some(lang_opt) = embedded_markup_lang(opener.tag, &opener.attrs)
                    {
                        if let Some((_rel, close_end)) =
                            find_closing_markup_tag(&line[i..], opener.tag)
                        {
                            i += close_end;
                        } else {
                            active = Some(ActiveMarkupRegion {
                                tag: opener.tag,
                                start: line_num + 1,
                                lang: lang_opt.map(String::from),
                            });
                        }
                    }
                    continue;
                }
                if !opener.attrs.is_empty() {
                    opener.attrs.push(' ');
                }
                opener.attrs.push_str(&line[i..]);
                pending = Some(opener);
                break;
            }

            if bytes[i..].starts_with(b"<!--") {
                if let Some(rel) = line[i + 4..].find("-->") {
                    i += 4 + rel + 3;
                } else {
                    in_comment = true;
                    break;
                }
                continue;
            }

            if bytes[i..].starts_with(b"<![CDATA[") {
                if let Some(rel) = line[i + 9..].find("]]>") {
                    i += 9 + rel + 3;
                } else {
                    in_cdata = true;
                    break;
                }
                continue;
            }

            if is_php
                && bytes[i] == b'<'
                && let Some(tag_len) = crate::classifier::php::match_php_open_tag(&bytes[i..])
            {
                let mut tmp_block = false;
                let mut tmp_quote = None;
                if let Some(close_pos) =
                    scan_php_close_tag(line, i + tag_len, &mut tmp_block, &mut tmp_quote)
                {
                    i = close_pos + 2;
                    continue;
                }
                php_start = Some(line_num + 1);
                php_block_comment = tmp_block;
                php_quote = tmp_quote;
                break;
            }

            if bytes[i] == b'<' {
                let rest = &bytes[i + 1..];
                let tag = if rest.len() >= 5
                    && rest[..5].eq_ignore_ascii_case(b"style")
                    && rest
                        .get(5)
                        .is_none_or(|b| b.is_ascii_whitespace() || matches!(*b, b'>' | b'/'))
                {
                    Some("style")
                } else if rest.len() >= 6
                    && rest[..6].eq_ignore_ascii_case(b"script")
                    && rest
                        .get(6)
                        .is_none_or(|b| b.is_ascii_whitespace() || matches!(*b, b'>' | b'/'))
                {
                    Some("script")
                } else {
                    None
                };

                if let Some(tag_name) = tag {
                    let attrs_start = i + 1 + tag_name.len();
                    if let Some((end_after_gt, self_closed)) = scan_tag_close(line, attrs_start) {
                        let close_byte = end_after_gt - 1;
                        let attrs_end = if self_closed {
                            close_byte.saturating_sub(1)
                        } else {
                            close_byte
                        };
                        let attrs = &line[attrs_start..attrs_end];
                        i = end_after_gt;
                        if !self_closed
                            && let Some(lang_opt) = embedded_markup_lang(tag_name, attrs)
                        {
                            if let Some((_rel, close_end)) =
                                find_closing_markup_tag(&line[i..], tag_name)
                            {
                                i += close_end;
                            } else {
                                active = Some(ActiveMarkupRegion {
                                    tag: tag_name,
                                    start: line_num + 1,
                                    lang: lang_opt.map(String::from),
                                });
                            }
                        }
                        continue;
                    }
                    pending = Some(PendingMarkupOpener {
                        tag: tag_name,
                        attrs: line[attrs_start..].to_string(),
                    });
                    break;
                }
            }

            i += 1;
        }
    }

    if let Some(start) = php_start {
        let last = lines.len() as u32;
        if start <= last {
            regions.push(FenceRegion {
                start,
                end: last,
                lang: Some("php_code".to_string()),
            });
        }
    }

    if let Some(act) = active {
        let last = lines.len() as u32;
        if act.start <= last {
            regions.push(FenceRegion {
                start: act.start,
                end: last,
                lang: act.lang,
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
    match region.lang.as_deref() {
        Some("php") => lang_profile("php_code"),
        Some(lang) => lang_profile(lang),
        None => None,
    }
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

    #[test]
    fn markup_fence_regions_for_html_and_xml() {
        let html = lang_profile("html").unwrap();
        let xml = lang_profile("xml").unwrap();

        // `<style>` and `<script>` variants in HTML.
        let doc = lines(&[
            "<style>",
            "  /* css",
            "     comment */",
            "  body { color: #fff; }",
            "</style>",
            "<style media=\"print\" type=\"text/css\">",
            "  .nav { display: none; }",
            "</style>",
            "<script>",
            "  /**",
            "   * js doc",
            "   */",
            "  if (a < b) { run(); }",
            "</script>",
            "<script defer>",
            "  init();",
            "</script>",
            "<script type=\"module\">",
            "  import { x } from './m.js';",
            "</script>",
            "<script type=\"text/javascript; charset=utf-8\">",
            "  var old = 1;",
            "</script>",
            "<script type=\"application/javascript\">",
            "  const n = 2;",
            "</script>",
            "<script type=\"application/ld+json\">",
            "  { \"@context\": \"https://schema.org\" }",
            "</script>",
            "<script type=\"application/json\">",
            "  { \"ok\": true }",
            "</script>",
            "<script type=\"importmap\">",
            "  { \"imports\": {} }",
            "</script>",
            "<script type=\"speculationrules\">",
            "  { \"prerender\": [] }",
            "</script>",
            "<script type=\"application/geo+json\">",
            "  { \"type\": \"FeatureCollection\" }",
            "</script>",
            "<script src=\"app.js\">",
            "  ignored();",
            "</script>",
            "<script",
            "  src=\"multi.js\"",
            ">",
            "  ignored2();",
            "</script>",
            "<script type=\"text/plain\">",
            "  not javascript",
            "</script>",
            "<script type=\"text/template\">",
            "  <div>raw</div>",
            "</script>",
            "<script",
            "  type=\"application/ld+json\"",
            ">",
            "{",
            "  \"a\": 1",
            "}",
            "</script>",
            "<script />",
            "<style />",
            "<style>body { color: #fff; }</style>",
            "<script>const x = 1;</script>",
            "<!-- <style>",
            "  body { color: red; }",
            "</style> -->",
            "<!--",
            "<script>",
            "  bad();",
            "</script>",
            "-->",
            "<![CDATA[<style>",
            "  raw",
            "</style>]]>",
            "<STYLE data-type=\"ignored\" data-src=\"ignored\">",
            "  p { margin: 0; }",
            "</Style>",
            "<SCRIPT TYPE=\"MODULE\">",
            "  export const ok = true;",
            "</SCRIPT>",
            "<script>const a = 1;</script><style>",
            "  h1 { color: #000; }",
            "</style>",
            "<style>",
            "  footer { padding: 1rem; }",
        ]);

        let regions = fence_regions(&doc, Some(html));
        let summary: Vec<_> = regions
            .iter()
            .map(|r| (r.start, r.end, r.lang.as_deref()))
            .collect();
        assert_eq!(
            summary,
            vec![
                (2, 4, Some("css")),
                (7, 7, Some("css")),
                (10, 13, Some("js")),
                (16, 16, Some("js")),
                (19, 19, Some("js")),
                (22, 22, Some("js")),
                (25, 25, Some("js")),
                (28, 28, Some("json")),
                (31, 31, Some("json")),
                (34, 34, Some("json")),
                (37, 37, Some("json")),
                (40, 40, Some("json")),
                (51, 51, None),
                (54, 54, None),
                (59, 61, Some("json")),
                (79, 79, Some("css")),
                (82, 82, Some("js")),
                (85, 85, Some("css")),
                (88, 88, Some("css")),
            ],
            "unexpected HTML fence regions: {summary:?}"
        );

        // `block_comment_states` tracks CSS `/* ... */` and JS `/** ... */`
        // independently and resets across boundaries without leaking `<` inside JS.
        let states = block_comment_states(&doc, Some(html), &regions);
        assert_eq!(states.len(), doc.len());
        assert_eq!(states[2], BlockCommentState::plain(1));
        assert_eq!(states[3], BlockCommentState::default());
        assert_eq!(states[10], BlockCommentState::doc(1));
        assert_eq!(states[11], BlockCommentState::doc(1));
        assert_eq!(states[12], BlockCommentState::default());
        assert_eq!(states[13], BlockCommentState::default());
        assert_eq!(states[14], BlockCommentState::default());

        // `<style>` inside SVG (`xml` profile).
        let svg = lines(&[
            "<svg xmlns=\"http://www.w3.org/2000/svg\">",
            "  <style>",
            "    .ring { fill: none; }",
            "  </style>",
            "</svg>",
        ]);
        let svg_regions = fence_regions(&svg, Some(xml));
        assert_eq!(
            svg_regions,
            vec![FenceRegion {
                start: 3,
                end: 3,
                lang: Some("css".to_string()),
            }]
        );
    }

    #[test]
    fn sfc_and_frontmatter_fence_regions() {
        let md = lang_profile("md").unwrap();
        let vue = lang_profile("vue").expect("vue profile");
        let svelte = lang_profile("svelte").expect("svelte profile");
        let astro = lang_profile("astro").expect("astro profile");

        // Vue SFC: `<script setup lang="ts">`, `<script lang="js">`, `<style scoped lang="scss">`,
        // `<style module lang="css">`, unknown `<style lang="stylus">`, and `<template>`.
        let vue_doc = lines(&[
            "<script setup lang=\"ts\">",
            "/**",
            " * Vue script doc",
            " */",
            "const count = ref<number>(0);",
            "</script>",
            "<script lang=\"js\" data-lang=\"ts\">",
            "export default {};",
            "</script>",
            "<template>",
            "  <div class=\"card\">{{ count }}</div>",
            "</template>",
            "<style scoped lang=\"scss\">",
            "  .card { color: #fff; }",
            "</style>",
            "<style module lang=\"css\">",
            "  .mod { display: grid; }",
            "</style>",
            "<style lang=\"stylus\">",
            "  .card",
            "    color red",
            "</style>",
        ]);
        let vue_regions = fence_regions(&vue_doc, Some(vue));
        let vue_summary: Vec<_> = vue_regions
            .iter()
            .map(|r| (r.start, r.end, r.lang.as_deref()))
            .collect();
        assert_eq!(
            vue_summary,
            vec![
                (2, 5, Some("ts")),
                (8, 8, Some("js")),
                (14, 14, Some("scss")),
                (17, 17, Some("css")),
                (20, 21, None),
            ],
            "unexpected Vue fence regions: {vue_summary:?}"
        );
        let vue_states = block_comment_states(&vue_doc, Some(vue), &vue_regions);
        assert_eq!(vue_states[2], BlockCommentState::doc(1));
        assert_eq!(vue_states[3], BlockCommentState::doc(1));
        assert_eq!(vue_states[4], BlockCommentState::default());

        // Svelte SFC: `<script context="module" lang="ts">`, `<script>`, `<style lang="scss">`,
        // plus braced `>` inside an opening tag must not break `MarkupMultilineState::Tag`.
        let svelte_doc = lines(&[
            "<script context=\"module\" lang=\"ts\">",
            "  export const prerender = true;",
            "</script>",
            "<script>",
            "  let count = 0;",
            "</script>",
            "<Button",
            "  on:click={() => count > 1}",
            "  class=\"primary\"",
            ">",
            "  Click",
            "</Button>",
            "<style lang=\"scss\">",
            "  button { color: #09f; }",
            "</style>",
            "<style lang=\"less\">",
            "  @accent: #f59e0b;",
            "</style>",
        ]);
        let svelte_summary: Vec<_> = fence_regions(&svelte_doc, Some(svelte))
            .into_iter()
            .map(|r| (r.start, r.end, r.lang))
            .collect();
        assert_eq!(
            svelte_summary,
            vec![
                (2, 2, Some("ts".to_string())),
                (5, 5, Some("js".to_string())),
                (14, 14, Some("scss".to_string())),
                (17, 17, Some("less".to_string())),
            ]
        );
        let svelte_states = block_comment_states(&svelte_doc, Some(svelte), &[]);
        assert_eq!(
            svelte_states[7].markup,
            crate::profile::MarkupMultilineState::Tag
        );
        assert_eq!(
            svelte_states[8].markup,
            crate::profile::MarkupMultilineState::Tag
        );
        assert_eq!(
            svelte_states[10].markup,
            crate::profile::MarkupMultilineState::None
        );

        // Astro: leading `---` TS frontmatter, `<style is:global>`, `<script>`,
        // and a later `---` in the template body must NOT open a second region.
        let astro_doc = lines(&[
            "---",
            "/* frontmatter",
            "   note */",
            "const title: string = \"Solstice\";",
            "---",
            "<Layout title={title}>",
            "  ---",
            "  <p>body</p>",
            "</Layout>",
            "<style is:global>",
            "  h1 { color: #fff; }",
            "</style>",
            "<script>",
            "  console.log(\"ok\");",
            "</script>",
        ]);
        let astro_regions = fence_regions(&astro_doc, Some(astro));
        let astro_summary: Vec<_> = astro_regions
            .iter()
            .map(|r| (r.start, r.end, r.lang.as_deref()))
            .collect();
        assert_eq!(
            astro_summary,
            vec![
                (2, 4, Some("ts")),
                (11, 11, Some("css")),
                (14, 14, Some("js")),
            ]
        );
        let astro_states = block_comment_states(&astro_doc, Some(astro), &astro_regions);
        assert_eq!(astro_states[2], BlockCommentState::plain(1));
        assert_eq!(astro_states[3], BlockCommentState::default());

        // Unterminated Astro `---` does NOT swallow the file.
        let unclosed_astro = lines(&["---", "const a = 1;", "<p>hi</p>"]);
        assert!(fence_regions(&unclosed_astro, Some(astro)).is_empty());

        // Markdown YAML frontmatter + subsequent Rust code fence.
        let md_yaml = lines(&[
            "---",
            "title: Solstice",
            "draft: false",
            "---",
            "# Heading",
            "```rust",
            "let x = 1;",
            "```",
        ]);
        let md_yaml_summary: Vec<_> = fence_regions(&md_yaml, Some(md))
            .into_iter()
            .map(|r| (r.start, r.end, r.lang))
            .collect();
        assert_eq!(
            md_yaml_summary,
            vec![
                (2, 3, Some("yaml".to_string())),
                (7, 7, Some("rust".to_string())),
            ]
        );

        // Markdown TOML frontmatter (`+++`).
        let md_toml = lines(&["+++", "title = \"Notes\"", "+++", "Body"]);
        let md_toml_summary: Vec<_> = fence_regions(&md_toml, Some(md))
            .into_iter()
            .map(|r| (r.start, r.end, r.lang))
            .collect();
        assert_eq!(md_toml_summary, vec![(2, 2, Some("toml".to_string()))]);

        // Horizontal rules without key-value pairs or closing fence are NOT frontmatter.
        let hr_only = lines(&["---", "Just prose without colons", "---"]);
        assert!(fence_regions(&hr_only, Some(md)).is_empty());
        let hr_unclosed = lines(&["---", "title: nope"]);
        assert!(fence_regions(&hr_unclosed, Some(md)).is_empty());

        // SCSS/Less line comments (`//`) must not open multi-line block comments.
        let scss = lang_profile("scss").expect("scss profile");
        let less = lang_profile("less").expect("less profile");
        let comment_doc = lines(&[
            "// /* not a block comment",
            "$primary: #fff;",
            "/* real",
            "   comment */",
            "body {}",
        ]);
        let none = BlockCommentState::default();
        assert_eq!(
            block_comment_states(&comment_doc, Some(scss), &[]),
            vec![none, none, none, BlockCommentState::plain(1), none]
        );
        assert_eq!(
            block_comment_states(&comment_doc, Some(less), &[]),
            vec![none, none, none, BlockCommentState::plain(1), none]
        );

        // `<script lang="tsx">` and `<script lang="jsx">` resolve to the JSX profile,
        // while `ts`/`js` remain on the standard web profile.
        assert_eq!(
            embedded_markup_lang("script", r#" lang="tsx""#),
            Some(Some("jsx"))
        );
        assert_eq!(
            embedded_markup_lang("script", r#" lang="jsx""#),
            Some(Some("jsx"))
        );
        assert_eq!(
            embedded_markup_lang("script", r#" lang="ts""#),
            Some(Some("ts"))
        );
        assert_eq!(
            embedded_markup_lang("script", r#" lang="js""#),
            Some(Some("js"))
        );
    }

    #[test]
    fn php_fence_regions_and_markdown_mapping() {
        let php = lang_profile("php").expect("php profile");

        // Pure PHP file (`<?php` on line 1, no closing `?>`).
        let pure = lines(&["<?php", "declare(strict_types=1);", "class Station {}"]);
        assert_eq!(
            fence_regions(&pure, Some(php)),
            vec![FenceRegion {
                start: 2,
                end: 3,
                lang: Some("php_code".to_string()),
            }]
        );

        // Hybrid `.phtml` with multi-line `<?php ... ?>` (ignoring `?>` inside string/comment),
        // `<style>`, and `<script>`.
        let hybrid = lines(&[
            "<?php",
            "$marker = '?> not closing';",
            "/* ?> still comment */",
            "#[Route('/api')]",
            "?>",
            "<html>",
            "<style>",
            "body { color: #111; }",
            "</style>",
            "<script>",
            "const ok = true;",
            "</script>",
            "</html>",
        ]);
        assert_eq!(
            fence_regions(&hybrid, Some(php)),
            vec![
                FenceRegion {
                    start: 2,
                    end: 4,
                    lang: Some("php_code".to_string()),
                },
                FenceRegion {
                    start: 8,
                    end: 8,
                    lang: Some("css".to_string()),
                },
                FenceRegion {
                    start: 11,
                    end: 11,
                    lang: Some("js".to_string()),
                },
            ]
        );

        // Markdown ```php fences route to `php_code` instead of the HTML host profile.
        let md_region = FenceRegion {
            start: 2,
            end: 3,
            lang: Some("php".to_string()),
        };
        assert_eq!(region_profile(&md_region).map(|p| p.name), Some("php_code"));
    }
}
