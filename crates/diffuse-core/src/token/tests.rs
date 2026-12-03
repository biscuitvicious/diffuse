use crate::{
    lcs::tokenize_line,
    token::{
        MIN_SINGLE_TOKEN_ENTROPY, TokenClass, WhitespaceKind, classify_token,
        classify_token_whitespace, classify_whitespace, entropy_anchors,
        multi_token_phrase_anchors, token_self_information,
    },
};
use diffuse_syntax::registry::lang_profile;

#[test]
fn test_token_classification() {
    let rs_profile = lang_profile("rs");

    assert_eq!(classify_token("   ", None), TokenClass::Whitespace);
    assert_eq!(classify_token("\t", None), TokenClass::Whitespace);
    assert_eq!(classify_token(";", None), TokenClass::Delimiter);
    assert_eq!(classify_token("(", None), TokenClass::Delimiter);
    assert_eq!(classify_token(")", None), TokenClass::Delimiter);
    assert_eq!(classify_token("{", None), TokenClass::Delimiter);
    assert_eq!(classify_token("}", None), TokenClass::Delimiter);
    assert_eq!(classify_token("（", None), TokenClass::Delimiter);
    assert_eq!(classify_token("）", None), TokenClass::Delimiter);
    assert_eq!(classify_token("【", None), TokenClass::Delimiter);
    assert_eq!(classify_token("】", None), TokenClass::Delimiter);
    assert_eq!(classify_token("«", None), TokenClass::Delimiter);
    assert_eq!(classify_token("»", None), TokenClass::Delimiter);
    assert_eq!(classify_token("；", None), TokenClass::Delimiter);

    assert_eq!(classify_token("=", None), TokenClass::Operator);
    assert_eq!(classify_token("=>", rs_profile), TokenClass::Operator);
    assert_eq!(classify_token("->", rs_profile), TokenClass::Operator);

    assert_eq!(classify_token("fn", rs_profile), TokenClass::Keyword);
    assert_eq!(classify_token("let", rs_profile), TokenClass::Keyword);
    assert_eq!(classify_token("struct", rs_profile), TokenClass::Keyword);

    assert_eq!(
        classify_token("first_ascii_word", None),
        TokenClass::Identifier
    );
    assert_eq!(
        classify_token("calculate_hash", None),
        TokenClass::Identifier
    );
    assert_eq!(classify_token("MyStruct", None), TokenClass::Identifier);
    assert_eq!(classify_token("résumé_count", None), TokenClass::Identifier);
    assert_eq!(
        classify_token("über_funktion", None),
        TokenClass::Identifier
    );
    assert_eq!(classify_token("αριθμός_1", None), TokenClass::Identifier);
    assert_eq!(classify_token("СчетчикСтрок", None), TokenClass::Identifier);
    assert_eq!(classify_token("ユーザー_id", None), TokenClass::Identifier);

    assert_eq!(classify_token("\u{00a0}", None), TokenClass::Whitespace);
    assert_eq!(classify_token("\u{200b}", None), TokenClass::Whitespace);

    assert_eq!(classify_token("123", None), TokenClass::Literal);
    assert_eq!(classify_token("0x42", None), TokenClass::Literal);

    assert_eq!(classify_token("the", None), TokenClass::FunctionWord);
    assert_eq!(classify_token("workspace", None), TokenClass::ProseWord);
    assert_eq!(classify_token("consumer", None), TokenClass::ProseWord);
}

#[test]
fn test_token_self_information() {
    let rs_profile = lang_profile("rs");

    let info_the = token_self_information("the", None);
    let info_a = token_self_information("a", None);
    let info_semicolon = token_self_information(";", None);
    let info_ident = token_self_information("calculate_hash", rs_profile);
    let info_keyword = token_self_information("struct", rs_profile);

    // Short stop words and punctuation must score below
    // MIN_SINGLE_TOKEN_ENTROPY
    assert!(
        info_the < MIN_SINGLE_TOKEN_ENTROPY,
        "info_the ({info_the}) should be < {MIN_SINGLE_TOKEN_ENTROPY}"
    );
    assert!(
        info_a < MIN_SINGLE_TOKEN_ENTROPY,
        "info_a ({info_a}) should be < {MIN_SINGLE_TOKEN_ENTROPY}"
    );
    assert!(
        info_semicolon < MIN_SINGLE_TOKEN_ENTROPY,
        "info_semicolon ({info_semicolon}) should be < {MIN_SINGLE_TOKEN_ENTROPY}"
    );

    // Significant keywords and identifiers must score well above
    // MIN_SINGLE_TOKEN_ENTROPY
    assert!(
        info_ident > MIN_SINGLE_TOKEN_ENTROPY,
        "info_ident ({info_ident}) should be > {MIN_SINGLE_TOKEN_ENTROPY}"
    );
    assert!(
        info_keyword > MIN_SINGLE_TOKEN_ENTROPY,
        "info_keyword ({info_keyword}) should be > {MIN_SINGLE_TOKEN_ENTROPY}"
    );
}

#[test]
fn test_multi_token_phrase_detection() {
    let a: Vec<&str> = tokenize_line("fn calculate_hash(key: &str) -> u64 {").collect();
    let b: Vec<&str> =
        tokenize_line("pub fn calculate_hash(key: &str) -> u64 /* fast */ {").collect();

    let rs_profile = lang_profile("rs");
    let phrase_anchors = multi_token_phrase_anchors(&a, &b, rs_profile);
    assert!(
        !phrase_anchors.is_empty(),
        "Should find multi-token phrase anchors"
    );

    // All anchored token pairs must match identically
    for &(ai, bi) in &phrase_anchors {
        assert_eq!(a[ai], b[bi]);
    }
}

#[test]
fn test_entropy_anchors_agents_md_line_21() {
    let old_line = "The workspace also holds the engine's first consumer: **`extension/pi/`** —";
    let new_line = "The workspace also holds **`extension/pi/`** — the pi review extension";

    let ot: Vec<&str> = tokenize_line(old_line).collect();
    let nt: Vec<&str> = tokenize_line(new_line).collect();

    let anchors = entropy_anchors(&ot, &nt, None);

    // Ensure anchors are monotonic
    for w in anchors.windows(2) {
        assert!(
            w[0].0 < w[1].0,
            "Anchors must strictly increase on old index"
        );
        assert!(
            w[0].1 < w[1].1,
            "Anchors must strictly increase on new index"
        );
    }

    // Verify that "the" from old line ("the engine's") does NOT anchor to "the"
    // on new line ("the pi review")
    for &(oi, ni) in &anchors {
        if ot[oi] == "the" {
            panic!("Orphan 'the' was anchored across phrase boundaries: ({oi}, {ni})");
        }
    }

    // Anchors include high-entropy prefix tokens
    let old_ws_pos = ot.iter().position(|&t| t == "workspace").unwrap();
    let new_ws_pos = nt.iter().position(|&t| t == "workspace").unwrap();
    assert!(anchors.contains(&(old_ws_pos, new_ws_pos)));

    // When used in word_spans, produces exact intended spans without stop-word
    // misalignments
    let spans = crate::lcs::word_spans(old_line, new_line);
    assert_eq!(spans.del, vec![(25, 54)]);
    assert_eq!(spans.add, vec![(46, 70)]);
}

#[test]
fn test_entropy_anchors_subword_not_anchored_to_standalone_token() {
    let old = "    /// Resolve a theme by name (`\"magic\"`, `\"deep_black\"`, `\"legacy\"`).";
    let new = "    /// Resolve a theme by name (`\"default\"`, `\"dark\"`, `\"black\"`).";
    let ot: Vec<&str> = tokenize_line(old).collect();
    let nt: Vec<&str> = tokenize_line(new).collect();
    let anchors = entropy_anchors(&ot, &nt, None);

    // "black" in old is a subword continuation of "deep_black" (preceded by
    // "_"). In new, "black" is a standalone string literal.
    // It must NOT be selected as a single-token anchor.
    for &(oi, ni) in &anchors {
        if ot[oi] == "black" {
            panic!(
                "Subword 'black' from 'deep_black' was falsely anchored to standalone 'black': ({oi}, {ni})"
            );
        }
    }
}

#[test]
fn test_entropy_anchors_prose_word_not_anchored_to_code_span() {
    let old = "    /// falling back to the default `magic` theme if unset or invalid.";
    let new = "    /// falling back to `default` if unset or invalid.";
    let ot: Vec<&str> = tokenize_line(old).collect();
    let nt: Vec<&str> = tokenize_line(new).collect();
    let anchors = entropy_anchors(&ot, &nt, None);

    // "default" in old is a prose word outside backticks.
    // In new, "default" is inside a code span `default`.
    // It must NOT be anchored across container boundaries.
    for &(oi, ni) in &anchors {
        if ot[oi] == "default" {
            panic!("Prose 'default' was falsely anchored to code-span 'default': ({oi}, {ni})");
        }
    }
}

#[test]
fn test_classify_whitespace_roles() {
    // Leading, internal, and trailing in a single line:
    // "    let   x   =   1;   "
    let tokens: Vec<&str> = tokenize_line("    let   x   =   1;   ").collect();
    // tokens: ["    ", "let", "   ", "x", "   ", "=", "   ", "1", ";", "   "]
    assert_eq!(classify_whitespace(&tokens, 0), WhitespaceKind::Leading);
    assert_eq!(classify_whitespace(&tokens, 2), WhitespaceKind::Internal);
    assert_eq!(classify_whitespace(&tokens, 4), WhitespaceKind::Internal);
    assert_eq!(classify_whitespace(&tokens, 6), WhitespaceKind::Internal);
    assert_eq!(
        classify_whitespace(&tokens, tokens.len() - 1),
        WhitespaceKind::Trailing
    );

    // Multi-token leading whitespace (e.g. tabs and spaces):
    let multi_lead: Vec<&str> = vec!["\t", "    ", "foo"];
    assert_eq!(classify_whitespace(&multi_lead, 0), WhitespaceKind::Leading);
    assert_eq!(classify_whitespace(&multi_lead, 1), WhitespaceKind::Leading);

    // Multi-token trailing whitespace:
    let multi_trail: Vec<&str> = vec!["foo", "  ", "\t"];
    assert_eq!(
        classify_whitespace(&multi_trail, 1),
        WhitespaceKind::Trailing
    );
    assert_eq!(
        classify_whitespace(&multi_trail, 2),
        WhitespaceKind::Trailing
    );

    // Line with solely whitespace:
    let all_ws_single: Vec<&str> = vec!["    "];
    assert_eq!(
        classify_whitespace(&all_ws_single, 0),
        WhitespaceKind::Leading
    );
    let all_ws_multi: Vec<&str> = vec!["  ", "\t", " "];
    assert_eq!(
        classify_whitespace(&all_ws_multi, 0),
        WhitespaceKind::Leading
    );
    assert_eq!(
        classify_whitespace(&all_ws_multi, 1),
        WhitespaceKind::Leading
    );
    assert_eq!(
        classify_whitespace(&all_ws_multi, 2),
        WhitespaceKind::Leading
    );
}

#[test]
fn test_classify_token_whitespace() {
    let tokens: Vec<&str> = tokenize_line("  let x; ").collect();
    assert_eq!(
        classify_token_whitespace(&tokens, 0),
        Some(WhitespaceKind::Leading)
    );
    assert_eq!(classify_token_whitespace(&tokens, 1), None); // "let"
    assert_eq!(
        classify_token_whitespace(&tokens, 2),
        Some(WhitespaceKind::Internal)
    );
    assert_eq!(classify_token_whitespace(&tokens, 3), None); // "x"
    assert_eq!(classify_token_whitespace(&tokens, 4), None); // ";"
    assert_eq!(
        classify_token_whitespace(&tokens, 5),
        Some(WhitespaceKind::Trailing)
    );
    assert_eq!(classify_token_whitespace(&tokens, 99), None); // out of bounds
}

#[test]
fn test_whitespace_kind_weights_and_rewards() {
    // Leading: 1 unit per ~4 spaces, minimum 1.0
    assert_eq!(WhitespaceKind::Leading.token_weight(1), 1.0);
    assert_eq!(WhitespaceKind::Leading.token_weight(4), 1.0);
    assert_eq!(WhitespaceKind::Leading.token_weight(8), 2.0);
    assert_eq!(WhitespaceKind::Leading.token_weight(44), 11.0);

    // Internal: full character count
    assert_eq!(WhitespaceKind::Internal.token_weight(1), 1.0);
    assert_eq!(WhitespaceKind::Internal.token_weight(4), 4.0);
    assert_eq!(WhitespaceKind::Internal.token_weight(10), 10.0);

    // Trailing: zero weight
    assert_eq!(WhitespaceKind::Trailing.token_weight(1), 0.0);
    assert_eq!(WhitespaceKind::Trailing.token_weight(20), 0.0);

    // Match rewards
    assert_eq!(WhitespaceKind::Leading.match_reward(), 2);
    assert_eq!(WhitespaceKind::Internal.match_reward(), 2);
    assert_eq!(WhitespaceKind::Trailing.match_reward(), 0);
}

#[test]
#[should_panic(expected = "token index out of bounds")]
fn test_classify_whitespace_out_of_bounds() {
    let tokens: Vec<&str> = vec![" "];
    classify_whitespace(&tokens, 5);
}

#[test]
#[should_panic(expected = "expected whitespace token")]
fn test_classify_whitespace_non_ws() {
    let tokens: Vec<&str> = vec!["let"];
    classify_whitespace(&tokens, 0);
}

#[test]
fn test_multi_token_phrase_anchors_indexed_matching() {
    let rs = lang_profile("rs");
    // Sequence with repeated prefix, unique core phrase, and repeated suffix
    let a: Vec<&str> = vec![
        "pub",
        " ",
        "fn",
        " ",
        "process_item",
        "(",
        "data",
        ":",
        " ",
        "&",
        "[",
        "u8",
        "]",
        ")",
        " ",
        "->",
        " ",
        "Result",
        "<",
        "()",
        ">",
    ];
    let b: Vec<&str> = vec![
        "pub",
        " ",
        "async",
        " ",
        "fn",
        " ",
        "process_item",
        "(",
        "data",
        ":",
        " ",
        "&",
        "[",
        "u8",
        "]",
        ")",
        " ",
        "->",
        " ",
        "Result",
        "<",
        "()",
        ">",
    ];

    let anchors = multi_token_phrase_anchors(&a, &b, rs);
    assert!(
        !anchors.is_empty(),
        "must find phrase anchors between matching signatures"
    );
    for &(ai, bi) in &anchors {
        assert_eq!(a[ai], b[bi], "anchored tokens must match verbatim");
    }
}

#[test]
fn test_compute_parenthesis_depth() {
    use crate::token::{compute_parenthesis_depth, compute_token_containers};

    let tokens = vec!["a", "(", "b", "(", "c", ")", "d", ")", "e"];
    let containers = compute_token_containers(&tokens);
    let depths = compute_parenthesis_depth(&tokens, &containers);
    assert_eq!(depths, vec![0, 0, 1, 1, 2, 1, 1, 0, 0]);

    // Parentheses inside string literals must not increment depth
    let quoted_tokens = vec![
        "let", " ", "x", " ", "=", " ", "\"", "(", "foo", ")", "\"", ";",
    ];
    let quoted_containers = compute_token_containers(&quoted_tokens);
    let quoted_depths = compute_parenthesis_depth(&quoted_tokens, &quoted_containers);
    assert!(quoted_depths.iter().all(|&d| d == 0));

    // Unmatched closing parentheses saturate at 0
    let unmatched = vec![")", "x", ")", "("];
    let unmatched_containers = compute_token_containers(&unmatched);
    let unmatched_depths = compute_parenthesis_depth(&unmatched, &unmatched_containers);
    assert_eq!(unmatched_depths, vec![0, 0, 0, 0]);
}

#[test]
fn test_entropy_anchors_rejects_discordant_dyck_depths() {
    let rs = diffuse_syntax::registry::lang_profile("rs");
    let old = "        if stack.last() == Some(&ContainerKind::Backtick) {";
    let new = "        .map(|opt| opt.and_then(ContainerKind::from_id))";
    let ot: Vec<&str> = crate::lcs::tokenize_line(old).collect();
    let nt: Vec<&str> = crate::lcs::tokenize_line(new).collect();
    let anchors = entropy_anchors(&ot, &nt, rs);
    assert!(
        anchors.is_empty(),
        "ContainerKind must not be anchored across discordant Dyck container depths: {:?}",
        anchors
    );
}

#[test]
fn test_entropy_anchors_rejects_bilaterally_ungrounded_single_token() {
    let old = "The quick brown fox jumps over the lazy dog.";
    let new = "In the morning, hunters know that fox hunting is dangerous.";
    let ot: Vec<&str> = crate::lcs::tokenize_line(old).collect();
    let nt: Vec<&str> = crate::lcs::tokenize_line(new).collect();
    let anchors = entropy_anchors(&ot, &nt, None);
    assert!(
        anchors.is_empty(),
        "fox must not be anchored when bilaterally ungrounded across disjoint contexts: {:?}",
        anchors
    );
}

#[test]
fn test_entropy_anchors_empty_and_large_token_slices() {
    assert!(entropy_anchors(&[], &["foo"], None).is_empty());
    assert!(entropy_anchors(&["foo"], &[], None).is_empty());

    // >64 tokens exercises the heap-backed TokenDyckBuffers branch in both
    // `entropy_anchors` and `multi_token_phrase_anchors`.
    let mut a: Vec<&str> = vec!["(", "a", ")"];
    let mut b: Vec<&str> = vec!["(", "b", ")"];
    for _ in 0..22 {
        a.extend([" ", "pad", ","]);
        b.extend([" ", "pad", ","]);
    }
    a.extend([" ", "unique_anchor_token"]);
    b.extend([" ", "unique_anchor_token"]);
    assert!(a.len() > 64 && b.len() > 64);

    let anchors = entropy_anchors(&a, &b, None);
    assert!(
        anchors.contains(&(a.len() - 1, b.len() - 1)),
        "expected unique anchor on >64-token line: {anchors:?}"
    );
}
