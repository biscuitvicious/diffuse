//! Unit tests for word-level diff spans and merged run synthesis.

use super::*;
use crate::{
    lcs::char_slice,
    merge::{RunKind, merged_runs},
};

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
    let (_, expected_cap) = word_spans_and_runs_with_profile_and_cap("a b c d", "e f g h", rs, 1);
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

#[test]
fn word_diff_highlighting() {
    // Underscores and operators are separate tokens, so
    // identifier/operator edits highlight the changed part only.
    let ws = word_spans(
        "fn old_name(x: u32) -> u32 {",
        "fn new_name(x: u64) -> u64 {",
    );
    assert_eq!(ws.add.len(), 3, "word diff add spans");
    assert_eq!(ws.del.len(), 3, "word diff del spans");
    let add_text = "fn new_name(x: u64) -> u64 {";
    assert_eq!(
        char_slice(add_text, ws.add[0].0, ws.add[0].1),
        "new",
        "add span 0"
    );
    assert_eq!(
        char_slice(add_text, ws.add[1].0, ws.add[1].1),
        "64",
        "add span 1"
    );
    assert_eq!(
        char_slice(add_text, ws.add[2].0, ws.add[2].1),
        "64",
        "add span 2"
    );
}

#[test]
fn identical_lines_have_no_spans() {
    let same = word_spans("abc def", "abc def");
    assert_eq!(same.add.len(), 0);
    assert_eq!(same.del.len(), 0);
}

#[test]
fn one_changed_word_each_side() {
    let word_diff = word_spans("hello world", "goodbye world");
    assert_eq!(word_diff.add.len(), 1);
    assert_eq!(word_diff.del.len(), 1);
}

#[test]
fn operator_token_granularity() {
    let ws = word_spans("a => b", "a -> b");
    assert_eq!(
        char_slice("a => b", ws.del[0].0, ws.del[0].1),
        "=>",
        "operator token span"
    );
}

// Backticks split from identifiers (markdown code markers): with
// `` `resolved`` + `layers`` as tokens the shared `layers` can never match
// the add's `` `layers` `` and the WHOLE `` `resolved_layers` `` becomes
// one removal span. Split, the span is just `resolved_` and the mod reads
// `resolved_` overstruck inside the intact code markers.
#[test]
fn backticks_split_from_identifiers() {
    let del = "/// `resolved_layers` is populated during [`prepare`](Filesystem::prepare).";
    let add = "/// `layers` is populated during [`prepare`](Filesystem::prepare).";
    let ws = word_spans(del, add);
    assert_eq!(ws.del.len(), 1, "one removal span");
    assert_eq!(
        char_slice(del, ws.del[0].0, ws.del[0].1),
        "resolved_",
        "the span is just resolved_"
    );
    assert_eq!(ws.add.len(), 0, "nothing is added");
    // A changed identifier inside the markers keeps the markers common.
    let w2 = word_spans("`foo` and `bar`", "`foo` and `baz`");
    assert_eq!(w2.del.len(), 1, "one del");
    assert_eq!(w2.add.len(), 1, "one add");
    assert_eq!(w2.add[0].1 - w2.add[0].0, 3, "only bar→baz");
}

// Delimiters are single-char tokens (parens stay common): `…anchors).` →
// `…anchors),` shares the `)` — only the period becomes the comma. If
// `).`/`),` glued into single tokens the LCS could never match the shared
// paren and the whole `).` would be struck.
#[test]
fn delimiters_are_single_char_tokens() {
    let del = "    /// Resolved overlay layers (canonicalized, with TOCTOU anchors).";
    let add = "    /// Resolved overlay layers (canonicalized, with TOCTOU anchors),";
    let ws = word_spans(del, add);
    assert_eq!(ws.del.len(), 1, "one del span");
    assert_eq!(
        char_slice(del, ws.del[0].0, ws.del[0].1),
        ".",
        "del span is just the period"
    );
    assert_eq!(ws.add.len(), 1, "one add span");
    assert_eq!(
        char_slice(add, ws.add[0].0, ws.add[0].1),
        ",",
        "add span is just the comma"
    );
    // The range operator: `..` and `..=` are operator-class tokens (glued
    // by design — operator changes are one span), so the `..` → `..=`
    // change spans the whole operator + the added bound.
    let rg = word_spans("x[1..]", "x[1..=2]");
    assert_eq!(rg.add.len(), 1, "one add span");
    assert_eq!(
        char_slice("x[1..=2]", rg.add[0].0, rg.add[0].1),
        "..=2",
        "operator span covers the changed operator"
    );
}

// Whole-line span for mostly-rewritten lines (no spurious gaps): an
// append-only change spans just the appended text; a full rewrite is one
// whole-line span; a genuine one-word change stays partial.
#[test]
fn whole_line_span_for_mostly_rewritten_lines() {
    let append = word_spans(
        "same shared prefix content",
        "same shared prefix content plus a new tail here",
    );
    assert_eq!(append.add.len(), 1, "append-only span");
    assert!(append.add[0].0 > 0, "the prefix stays common");
    let rewrite = word_spans(
        "**TOCTOU Anchor Protection**: Every `AnchoredPath` opens an `O_PATH` file descriptor.",
        "**Segment Rule (all precedence)**: each upper captures the contiguous run of read-only layers.",
    );
    assert_eq!(rewrite.add.len(), 1, "rewritten line is one full span");
    let full = "**Segment Rule (all precedence)**: each upper captures the contiguous run of read-only layers.";
    assert_eq!(rewrite.add[0].0, 0);
    assert_eq!(rewrite.add[0].1, full.chars().count(), "the whole line");
    let partial = word_spans("fn old_name(x: u32)", "fn new_name(x: u64)");
    assert!(partial.add.len() >= 2, "partial change stays partial");
    assert_ne!(partial.add[0].0, 0, "the common prefix is not struck");
}

// Unicode whitespace subwords (character class, not individual picks): a
// nbsp (U+00A0, in White_Space) vs a tab, a zero-width space (U+200B) vs a
// space, and an ideographic space (U+3000) vs 3 spaces — the whitespace
// change must NOT swallow the identifier: both a del and an add survive.
#[test]
fn unicode_whitespace_subwords() {
    let cases: [(&str, &str); 3] = [
        ("\u{00a0}self.x", "\tself.x"),
        ("\u{200b}self.x", " self.x"),
        ("\u{3000}self.x", "   self.x"),
    ];
    for (del, add) in cases {
        let ws = word_spans(del, add);
        assert!(
            !ws.del.is_empty() && !ws.add.is_empty(),
            "unicode whitespace subwords: {del:?} vs {add:?}"
        );
    }
}

#[test]
fn test_add_span_covers_let_some_floor_equals() {
    let old_line = "                if k < floor {";
    let new_line = "                if let Some(floor) = floor";
    let spans = word_spans(old_line, new_line);
    assert_eq!(
        spans.add,
        vec![(19, 36)],
        "addition span covers 'let Some(floor) ='"
    );
    assert_eq!(
        spans.del,
        vec![(19, 22), (28, 30)],
        "del spans cover 'k <' and ' {{', with ' floor' common"
    );
}

#[test]
fn test_semantic_delimiter_atomicity_and_literals() {
    // 1. Lifetime updates: &'a str -> &'static str
    let old1 = "fn get_name(&self) -> &'a str;";
    let new1 = "fn get_name(&self) -> &'static str;";
    let lifetime_ws = word_spans(old1, new1);
    assert_eq!(lifetime_ws.del.len(), 1);
    assert_eq!(lifetime_ws.add.len(), 1);
    assert_eq!(
        char_slice(new1, lifetime_ws.add[0].0, lifetime_ws.add[0].1),
        "'static"
    );

    // 2. String literal content update: "Alice" -> "Bob"
    let old2 = "let name = \"Alice\";";
    let new2 = "let name = \"Bob\";";
    let str_ws = word_spans(old2, new2);
    assert_eq!(str_ws.del.len(), 1);
    assert_eq!(str_ws.add.len(), 1);
    assert_eq!(char_slice(new2, str_ws.add[0].0, str_ws.add[0].1), "Bob");

    // 3. String literal to macro expansion: "Alice" -> format!("{user}")
    let old3 = "let name = \"Alice\";";
    let new3 = "let name = format!(\"{user}\");";
    let macro_ws = word_spans(old3, new3);
    assert_eq!(macro_ws.del.len(), 1);
    assert_eq!(
        char_slice(old3, macro_ws.del[0].0, macro_ws.del[0].1),
        "Alice"
    );
}

#[test]
fn test_subword_token_length_weighting_preserves_operators() {
    let old_line = "            if h.rows[di].text().trim() == at {";
    let new_line = "            if h.rows[di].text() == a.text() {";
    let profile = diffuse_syntax::registry::lang_profile("rs");
    let ws = word_spans_with_profile(old_line, new_line, profile);

    assert_eq!(ws.del.len(), 2, "deleted .trim() and at");
    assert_eq!(char_slice(old_line, ws.del[0].0, ws.del[0].1), ".trim()");
    assert_eq!(char_slice(old_line, ws.del[1].0, ws.del[1].1), "at");

    assert_eq!(ws.add.len(), 1, "added a.text()");
    assert_eq!(char_slice(new_line, ws.add[0].0, ws.add[0].1), "a.text()");
}

#[test]
fn test_del_identifier_with_common_prefix() {
    let del = "                    } else if is_closing || is_continuation || matches_del {";
    let add = "                    } else if is_continuation || matches_del {";
    let ws = word_spans(del, add);
    assert_eq!(ws.add.len(), 0);
    assert_eq!(ws.del.len(), 1);
    assert_eq!(char_slice(del, ws.del[0].0, ws.del[0].1), "is_closing || ");
}

#[test]
fn test_repeated_identifier_prefers_longer_contiguous_match() {
    let del =
        "        let first_ascii_word = first_ascii_word(text).map(|w| arena.interner.intern(w));";
    let add = "            first_ascii_word(text).map(|w| arena.interner.intern(w))";
    let ws = word_spans(del, add);

    // The second "first_ascii_word" (the function call) must be matched.
    // Everything before it in del is unmatched as one contiguous run — the 8
    // leading spaces token is not equal to the 12-space token in add, so it
    // too lands in the deletion.
    assert_eq!(ws.del.len(), 2);
    assert_eq!(
        char_slice(del, ws.del[0].0, ws.del[0].1),
        "        let first_ascii_word = "
    );
    assert_eq!(char_slice(del, ws.del[1].0, ws.del[1].1), ";");

    // The 12-space indentation token in add is unmatched (no identical token in
    // del).
    assert_eq!(ws.add.len(), 1);
    assert_eq!(char_slice(add, ws.add[0].0, ws.add[0].1), "            ");
}

#[test]
fn test_lcs_symmetric_tie_breaker_json_runs() {
    let old_line = r#"{"t":"line","kind":"mod","newLine":111,"oldLine":86,"text":"  run with the extension).","delText":"  and expectations).","spans":{"del":[[0,20]],"add":[[0,26]]},"runs":[{"kind":"del","text":"  and expectations)."},{"kind":"add","color":"text","text":"  run with the extension)."}]}"#;
    let new_line = r#"{"t":"line","kind":"mod","newLine":111,"oldLine":86,"text":"  run with the extension).","delText":"  and expectations).","spans":{"del":[[0,20]],"add":[[0,26]]},"runs":[{"kind":"common","color":"text","text":"  "},{"kind":"del","text":"and expectations)."},{"kind":"add","color":"text","text":"run with the extension)."}]}"#;
    let profile = diffuse_syntax::registry::lang_profile("json");
    let ws = word_spans_with_profile(old_line, new_line, profile);

    let r = crate::parse::Row::mod_with_spans(
        crate::parse::DelLine::new(90, old_line),
        crate::parse::AddLine::new(90, new_line),
        ws,
    );
    let runs = merged_runs(&r);
    // Find the run that adds the new object: it must start cleanly with
    // {"kind":"common" rather than splitting "kind" from its value.
    let add_run = runs
        .iter()
        .find(|run| matches!(run.kind, RunKind::Add))
        .expect("should have an add run");
    assert_eq!(
        add_run.text,
        "{\"kind\":\"common\",\"color\":\"text\",\"text\":\"  \"},"
    );
}

#[test]
fn test_word_spans_empty_inputs() {
    let ws_both_empty = word_spans("", "");
    assert_eq!(ws_both_empty.del, vec![(0, 0)]);
    assert_eq!(ws_both_empty.add, vec![(0, 0)]);

    let ws_old_empty = word_spans("", "new content");
    assert_eq!(ws_old_empty.del, vec![(0, 0)]);
    assert_eq!(ws_old_empty.add, vec![(0, "new content".chars().count())]);

    let ws_new_empty = word_spans("old content", "");
    assert_eq!(ws_new_empty.del, vec![(0, "old content".chars().count())]);
    assert_eq!(ws_new_empty.add, vec![(0, 0)]);
}

#[test]
fn test_word_spans_with_cap_exceeded_on_untrimmed_middle() {
    // 10 tokens on old, 10 tokens on new, product = 100
    let old = "alpha beta gamma delta epsilon zeta eta theta iota kappa";
    let new = "lambda mu nu xi omicron pi rho sigma tau upsilon";

    // When cap is 50 (< 100), word diffing falls back:
    let ws_capped = word_spans_with_profile_and_cap(old, new, None, 50);
    assert_eq!(ws_capped.del, vec![(0, old.chars().count())]);
    assert_eq!(ws_capped.add, vec![(0, new.chars().count())]);

    // When cap is 200 (> 100), word diffing runs normally:
    let ws_uncapped = word_spans_with_profile_and_cap(old, new, None, 200);
    assert_eq!(ws_uncapped.del, vec![(0, old.chars().count())]);
    assert_eq!(ws_uncapped.add, vec![(0, new.chars().count())]);
}

#[test]
fn test_long_json_record_subline_highlighting_with_raised_cap() {
    let old_line = "{\"t\":\"line\",\"kind\":\"mod\",\"newLine\":170,\"oldLine\":164,\"text\":\"      rewrites). Break only for syntax (no `undefined`, no dynamic typing)\",\"delText\":\"  Break only for syntax (no `undefined`, no dynamic typing) and naming\",\"spans\":{\"del\":[[0,2],[59,70]],\"add\":[[0,17]]},\"runs\":[{\"kind\":\"del\",\"text\":\"  \"},{\"kind\":\"add\",\"color\":\"text\",\"text\":\"      rewrites). \"},{\"kind\":\"common\",\"color\":\"text\",\"text\":\"Break only for syntax (no `undefined`, no dynamic typing)\"},{\"kind\":\"del\",\"text\":\" and naming\"}]}";
    let new_line = "{\"t\":\"line\",\"kind\":\"mod\",\"newLine\":170,\"oldLine\":164,\"text\":\"      rewrites). Break only for syntax (no `undefined`, no dynamic typing)\",\"delText\":\"  Break only for syntax (no `undefined`, no dynamic typing) and naming\",\"spans\":{\"del\":[[0,2],[59,70]],\"add\":[[0,17]]},\"runs\":[{\"kind\":\"add\",\"color\":\"text\",\"text\":\"    \"},{\"kind\":\"common\",\"color\":\"text\",\"text\":\"  \"},{\"kind\":\"add\",\"color\":\"text\",\"text\":\"rewrites). \"},{\"kind\":\"common\",\"color\":\"text\",\"text\":\"Break only for syntax (no `undefined`, no dynamic typing)\"},{\"kind\":\"del\",\"text\":\" and naming\"}]}";

    // With old cap of 40,000: falls back to whole-line strike/fill:
    let ws_old_cap = word_spans_with_profile_and_cap(old_line, new_line, None, 40_000);
    assert_eq!(ws_old_cap.del, vec![(0, old_line.chars().count())]);
    assert_eq!(ws_old_cap.add, vec![(0, new_line.chars().count())]);

    // With new cap of 250,000: produces granular subline spans:
    let ws_new_cap = word_spans_with_profile_and_cap(old_line, new_line, None, 250_000);
    assert_ne!(ws_new_cap.del, vec![(0, old_line.chars().count())]);
    assert_ne!(ws_new_cap.add, vec![(0, new_line.chars().count())]);
    assert!(!ws_new_cap.del.is_empty());
    assert!(!ws_new_cap.add.is_empty());
}

#[test]
fn test_agents_md_subword_alignment() {
    let old_line = "The workspace also holds the engine's first consumer: **`extension/pi/`** —";
    let new_line = "The workspace also holds **`extension/pi/`** — the pi review extension";
    let ws = word_spans(old_line, new_line);
    // "the engine's first consumer: " deleted from old line
    assert_eq!(ws.del, vec![(25, 54)]);
    // " the pi review extension" added to new line
    assert_eq!(ws.add, vec![(46, 70)]);
}

#[test]
fn test_do_not_split_path_on_isolated_dot() {
    let old = "  `extension/pi/scripts/install.sh` syncs review.ts + the binary into";
    let new = "  `extension/pi/scripts/install.sh` only if requested); `./scripts/install.sh`";
    let ws = word_spans(old, new);
    // Should NOT match the dot between review.ts and install.sh!
    // The changed segment should be a single contiguous deletion and addition.
    assert_eq!(ws.del, vec![(36, 69)]);
    assert_eq!(ws.add, vec![(36, 78)]);
}

#[test]
fn test_path_dot_matching_extension_preserves_common_ext() {
    let old = "let f = open(\"input.rs\");";
    let new = "let f = open(\"output.rs\");";
    let ws = word_spans(old, new);
    assert_eq!(ws.del, vec![(14, 19)]); // "input"
    assert_eq!(ws.add, vec![(14, 20)]); // "output"
}

#[test]
fn test_path_dot_matching_basename_preserves_common_prefix() {
    let old = "let script = \"install.sh\";";
    let new = "let script = \"install.bash\";";
    let ws = word_spans(old, new);
    assert_eq!(ws.del, vec![(22, 24)]); // "sh"
    assert_eq!(ws.add, vec![(22, 26)]); // "bash"
}

#[test]
fn test_path_dot_with_slashes_unmatched_extension() {
    let old = "load(\"dir/foo.custom1\");";
    let new = "load(\"other/bar.custom2\");";
    let ws = word_spans(old, new);
    // Generic alignment replaces differing prefixes and digit suffixes while
    // matching common `.custom` without domain-specific path rules:
    assert_eq!(ws.del, vec![(6, 13), (20, 21)]);
    assert_eq!(ws.add, vec![(6, 15), (22, 23)]);
}

#[test]
fn test_note_lines_addition_alignment() {
    // Verifies that contiguous snake_case subwords retain internal lexical
    // cohesion rather than splitting across adjacent binary operator
    // insertions.
    let old = "            nav_counts.push((div_lines + row_segs + note_lines).max(1));";
    let new = "            nav_counts.push((div_lines + row_segs + note_lines + trailing_gap_lines).max(1));";
    let (_, runs) = word_spans_and_runs_with_profile(old, new, None);
    let formatted: String = runs
        .iter()
        .map(|(kind, text)| match kind {
            RunKind::Ctx => text.clone(),
            RunKind::Del | RunKind::MovedSrc => format!("[-{text}-]"),
            RunKind::MovedTgt => format!("[>{text}>]"),
            RunKind::Add => format!("{{+{text}+}}"),
        })
        .collect();
    assert_eq!(
        formatted,
        "            nav_counts.push((div_lines + row_segs + note_lines{+ + trailing_gap_lines+}).max(1));"
    );
}

#[test]
fn test_token_is_alnum_replacement() {
    // Verifies that compound identifiers whose prefixes and suffixes both
    // differ undergo wholesale replacement rather than splicing
    // coincidental internal subwords.
    let old = "        && token_is_alnum(t1)";
    let new = "        && is_subword_token(t1)";
    let (_, runs) = word_spans_and_runs_with_profile(old, new, None);
    let formatted: String = runs
        .iter()
        .map(|(kind, text)| match kind {
            RunKind::Ctx => text.clone(),
            RunKind::Del | RunKind::MovedSrc => format!("[-{text}-]"),
            RunKind::MovedTgt => format!("[>{text}>]"),
            RunKind::Add => format!("{{+{text}+}}"),
        })
        .collect();
    assert_eq!(
        formatted,
        "        && [-token_is_alnum-]{+is_subword_token+}(t1)"
    );
}

#[test]
fn test_prefix_gutter_comment_alignment() {
    let old = "/// Generate plain 6-character prefix gutter (` 123 + `, ` 123≈+`, ` 123≈-`).";
    let new = "/// Generate plain 6-character prefix gutter (` 123 +`, ` 123 -`, ` 123 ~`, `";
    let (_, runs) = word_spans_and_runs_with_profile(old, new, None);
    let formatted: String = runs
        .iter()
        .map(|(kind, text)| match kind {
            RunKind::Ctx => text.clone(),
            RunKind::Del | RunKind::MovedSrc => format!("[-{text}-]"),
            RunKind::MovedTgt => format!("[>{text}>]"),
            RunKind::Add => format!("{{+{text}+}}"),
        })
        .collect();
    assert_eq!(
        formatted,
        "/// Generate plain 6-character prefix gutter (` 123 +[- -]`, ` 123[-≈+-]{+ -+}`, ` 123[-≈--]{+ ~`, +}`[-).-]"
    );
}

#[test]
fn test_path_change_local_to_parenthetical_addition() {
    let old = "Defaults to ~/.pi/review/notes.json.\"";
    let new =
        "Defaults to $XDG_STATE_HOME/diffuse/notes.json (or ~/.local/state/diffuse/notes.json).\"";
    let (_, runs) = word_spans_and_runs_with_profile(old, new, None);
    let formatted: String = runs
        .iter()
        .map(|(kind, text)| match kind {
            RunKind::Ctx => text.clone(),
            RunKind::Del | RunKind::MovedSrc => format!("[-{text}-]"),
            RunKind::MovedTgt => format!("[>{text}>]"),
            RunKind::Add => format!("{{+{text}+}}"),
        })
        .collect();
    assert_eq!(
        formatted,
        "Defaults to [-~/.pi/review-]{+$XDG_STATE_HOME/diffuse+}/notes.json{+ (or ~/.local/state/diffuse/notes.json)+}.\""
    );
}

#[test]
fn test_pi_review_path_alignment() {
    let old = "   TypeScript. It lives at `~/lab/pi-review/review.ts` (the functions";
    let new = "   TypeScript. It lives at `extension/pi/review.ts` in this workspace (the";
    let (_, runs) = word_spans_and_runs_with_profile(old, new, None);
    let formatted: String = runs
        .iter()
        .map(|(kind, text)| match kind {
            RunKind::Ctx => text.clone(),
            RunKind::Del | RunKind::MovedSrc => format!("[-{text}-]"),
            RunKind::MovedTgt => format!("[>{text}>]"),
            RunKind::Add => format!("{{+{text}+}}"),
        })
        .collect();
    assert_eq!(
        formatted,
        "   TypeScript. It lives at `[-~/lab/pi-review-]{+extension/pi+}/review.ts` {+in this workspace +}(the[- functions-]"
    );
}

#[test]
fn test_unicode_subline_alignment() {
    let old = "    let résultat_ancien = calculer_total(valeur);";
    let new = "    let résultat_nouveau = calculer_total(valeur);";
    let (_, runs) = word_spans_and_runs_with_profile(old, new, None);
    let formatted: String = runs
        .iter()
        .map(|(kind, text)| match kind {
            RunKind::Ctx => text.clone(),
            RunKind::Del | RunKind::MovedSrc => format!("[-{text}-]"),
            RunKind::MovedTgt => format!("[>{text}>]"),
            RunKind::Add => format!("{{+{text}+}}"),
        })
        .collect();
    assert_eq!(
        formatted,
        "    let résultat_[-ancien-]{+nouveau+} = calculer_total(valeur);"
    );
}

#[test]
fn test_lcs_does_not_fragment_on_unbalanced_container_delimiter() {
    let old_line = r#""fn test() {\n    let x = 1;\n""#;
    let new_line = r#""{prefix}    let x = 1;\n""#;
    let spans = word_spans(old_line, new_line);
    assert_eq!(
        spans.del.len(),
        1,
        "expected 1 contiguous deletion span: {:?}",
        spans.del
    );
    assert_eq!(
        spans.add.len(),
        1,
        "expected 1 contiguous addition span: {:?}",
        spans.add
    );
    assert_eq!(
        char_slice(old_line, spans.del[0].0, spans.del[0].1),
        r#"fn test() {\n"#
    );
    assert_eq!(
        char_slice(new_line, spans.add[0].0, spans.add[0].1),
        "{prefix}"
    );
}
