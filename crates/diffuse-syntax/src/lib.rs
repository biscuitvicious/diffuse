//! One-for-one port of `review.ts`'s syntax classification (PLAN.md §3):
//! `langProfile`, `tokenReFor`, `classifyTokens`. The output carries the
//! SEMANTIC colors (`skw`, `str`, …) — the renderer
//! maps them to theme colors.
//!
//! ## Module structure
//!
//! | Submodule | Contents |
//! |-----------|----------|
//! | [`profile`] | `LangProfile`, `BlockDelimStyle`, SGR constants |
//! | [`language`] | Per-language keyword slices and profile constructors |
//! | [`registry`] | `lang_profile`, `fence_lang_ext`, `token_re_for`, scanner |
//! | [`classifier`] | `classify_tokens`, `classify_line`, markdown classifiers |
//! | [`fence`] | `FenceRegion`, `fence_regions`, `region_at` |
//!
//! ## Usage
//!
//! Import from the specific submodule, or use [`prelude`] to pull in the
//! types that routinely appear together across the engine.

pub mod classifier;
pub mod color;
pub mod fence;
pub mod language;
pub mod markdown;
pub mod profile;
pub mod registry;

/// The syntax prelude — the handful of items that routinely appear together
/// across the pipeline, render, and notes layers. Import with
/// `use crate::prelude::*`.
pub mod prelude {
    pub use super::{
        classifier::{
            ClassifiedToken, classify_line, classify_line_with_next, classify_line_with_state,
            classify_tokens, for_each_classified_token,
            for_each_line_classified_token_with_context, for_each_line_classified_token_with_next,
            for_each_markdown_token, for_each_markdown_token_with_header, is_line_alignment_row,
            markdown_document_tokens, markdown_tokens,
        },
        color::*,
        fence::{FenceRegion, block_comment_states, fence_regions, region_at},
        profile::{
            BlockCommentState, BlockDelimStyle, CharLiteralProfile, CloseDelimiter, LangProfile,
            MarkupMultilineState, PerlMultilineState, PropertySyntax, SGR_BOLD, SGR_BOLD_UNDERLINE,
            SGR_DIM, SGR_ITALIC, SGR_STRIKE, SGR_UNDERLINE, SingleQuoteKind, UnicodeEscapeStyle,
            is_closing_delimiter_char, is_delimiter_char, is_delimiter_run,
            is_opening_delimiter_char,
        },
        registry::{
            FILE_PATTERN_RULES, FilePattern, FilePatternRule, REGISTERED_EXTENSIONS,
            all_registered_profiles, fence_lang_ext, first_word, is_word_char, lang_ext_for_path,
            lang_profile, lang_profile_for_path, lang_profile_for_path_with_rules,
            resolve_lang_ext, word_prefix, word_prefix_len,
        },
    };
}

pub use classifier::md_inner_tokens;
pub use color::TokenColor;

#[cfg(test)]
mod tests {
    use std::ptr;

    use super::{color::TokenColor, prelude::*};

    #[test]
    fn test_unicode_word_primitives_and_classification() {
        // 1. Unicode word character recognition
        assert!(is_word_char('a'));
        assert!(is_word_char('_'));
        assert!(is_word_char('1'));
        assert!(is_word_char('é'));
        assert!(is_word_char('α'));
        assert!(is_word_char('Ж'));
        assert!(is_word_char('日'));
        assert!(!is_word_char(' '));
        assert!(!is_word_char(';'));
        assert!(!is_word_char('+'));

        // 2. Unicode word prefix and first_word extraction
        assert_eq!(word_prefix("résumé_count + 1"), "résumé_count");
        assert_eq!(word_prefix("über_42;"), "über_42");
        assert_eq!(word_prefix("αριθμός_1()"), "αριθμός_1");
        assert_eq!(word_prefix("пользователь_id"), "пользователь_id");
        assert_eq!(word_prefix("ユーザー名 = val"), "ユーザー名");
        assert_eq!(first_word("   const résumé = 10;"), Some("const"));
        assert_eq!(first_word("   résumé_total"), Some("résumé_total"));
        assert_eq!(first_word("   // comment"), None);
        assert_eq!(first_word("   "), None);

        // 3. Hand-rolled token scanner preserves full multi-byte identifiers
        let rs = lang_profile("rs");
        let tokens = classify_tokens("let résumé = 42;", rs);
        assert!(
            tokens
                .iter()
                .any(|t| t.text == "résumé" && t.color == TokenColor::Default),
            "résumé should be scanned as single identifier token: {tokens:?}"
        );

        let tokens_greek = classify_tokens("let μέγιστο = 100;", rs);
        assert!(
            tokens_greek
                .iter()
                .any(|t| t.text == "μέγιστο" && t.color == TokenColor::Default),
            "μέγιστο should be scanned as single identifier token: {tokens_greek:?}"
        );

        let tokens_cjk = classify_tokens("let ユーザー_id = 1;", rs);
        assert!(
            tokens_cjk
                .iter()
                .any(|t| t.text == "ユーザー_id" && t.color == TokenColor::Default),
            "ユーザー_id should be scanned as single identifier token: {tokens_cjk:?}"
        );

        // 4. PascalCase types across Unicode uppercase
        let tokens_type = classify_tokens("let x: RésuméType = val;", rs);
        assert!(
            tokens_type
                .iter()
                .any(|t| t.text == "RésuméType" && t.color == TokenColor::Type),
            "RésuméType should be classified as TokenColor::Type: {tokens_type:?}"
        );

        let tokens_cyrillic_type = classify_tokens("let s: Счетчик = val;", rs);
        assert!(
            tokens_cyrillic_type
                .iter()
                .any(|t| t.text == "Счетчик" && t.color == TokenColor::Type),
            "Счетчик should be classified as TokenColor::Type: {tokens_cyrillic_type:?}"
        );
    }

    #[test]
    fn test_json_and_jsonl_syntax_profile() {
        let json_prof = lang_profile("json").expect("json profile");
        let jsonl_prof = lang_profile("jsonl").expect("jsonl profile");
        assert!(
            ptr::eq(json_prof, jsonl_prof),
            "json and jsonl must share the same canonical profile instance"
        );

        // Fence tag normalization
        assert_eq!(fence_lang_ext("json"), "json");
        assert_eq!(fence_lang_ext("jsonl"), "json");

        // Registered extensions
        assert!(REGISTERED_EXTENSIONS.contains(&"json"));
        assert!(REGISTERED_EXTENSIONS.contains(&"jsonl"));

        // Operator anchor
        assert!(json_prof.is_operator_anchor(":"));
        assert!(!json_prof.is_operator_anchor("="));

        // Literal detection
        assert!(json_prof.is_literal("true"));
        assert!(json_prof.is_literal("false"));
        assert!(json_prof.is_literal("null"));
        assert!(!json_prof.is_literal("undefined"));
        assert!(!json_prof.is_keyword("true"));

        // Closing delimiter classification
        assert_eq!(
            json_prof.classify_close_tail("    },"),
            CloseDelimiter::BraceSemi
        );
        assert_eq!(
            json_prof.classify_close_tail("    }"),
            CloseDelimiter::Brace
        );
        assert_eq!(
            json_prof.classify_close_tail("    ],"),
            CloseDelimiter::BracketSemi
        );
        assert_eq!(
            json_prof.classify_close_tail("    ]"),
            CloseDelimiter::Bracket
        );

        // Token classification for JSON
        let multiline_json = r#"  "enabled": true,"#;
        let tokens = classify_tokens(multiline_json, Some(json_prof));
        assert!(
            tokens
                .iter()
                .any(|t| t.color == TokenColor::Attribute && t.text == "\"enabled\""),
            "property name must be att"
        );
        assert!(
            tokens
                .iter()
                .any(|t| t.color == TokenColor::Literal && t.text == "true"),
            "boolean literal must be lit"
        );

        // Token classification for JSONL row
        let jsonl_line = r#"{"id": 42, "active": false, "data": null, "name": "diffuse"}"#;
        let tokens_l = classify_tokens(jsonl_line, Some(jsonl_prof));
        assert!(
            tokens_l
                .iter()
                .any(|t| t.color == TokenColor::Number && t.text == "42"),
            "number must be snb"
        );
        assert!(
            tokens_l
                .iter()
                .any(|t| t.color == TokenColor::Literal && t.text == "false"),
            "false must be lit"
        );
        assert!(
            tokens_l
                .iter()
                .any(|t| t.color == TokenColor::Literal && t.text == "null"),
            "null must be lit"
        );
        assert!(
            tokens_l
                .iter()
                .any(|t| t.color == TokenColor::String && t.text == "\"diffuse\""),
            "string must be str"
        );
        assert!(
            tokens_l
                .iter()
                .any(|t| t.color == TokenColor::Punctuation && t.text == ":"),
            "colon must be pnc"
        );
    }

    #[test]
    fn test_literal_token_classification_and_wire_code() {
        assert_eq!(TokenColor::Literal.wire_code(), Some("lit"));
        assert_eq!(TokenColor::from_wire_code("lit"), TokenColor::Literal);

        let go = lang_profile("go").unwrap();
        assert!(go.is_literal("true"));
        assert!(go.is_literal("false"));
        assert!(go.is_literal("nil"));
        assert!(!go.is_keyword("true"));
        assert!(!go.is_keyword("false"));

        let go_tokens = classify_tokens("ok := true && ptr != nil", Some(go));
        assert!(
            go_tokens
                .iter()
                .any(|t| t.color == TokenColor::Literal && t.text == "true"),
            "Go 'true' must be classified as TokenColor::Literal"
        );
        assert!(
            go_tokens
                .iter()
                .any(|t| t.color == TokenColor::Literal && t.text == "nil"),
            "Go 'nil' must be classified as TokenColor::Literal"
        );

        let rs = lang_profile("rs").unwrap();
        assert!(rs.is_keyword("true"));
        assert!(rs.is_keyword("false"));
        assert!(!rs.is_literal("true"));
        let rs_tokens = classify_tokens("let x = true;", Some(rs));
        assert!(
            rs_tokens
                .iter()
                .any(|t| t.color == TokenColor::Keyword && t.text == "true"),
            "Rust 'true' must be classified as TokenColor::Keyword"
        );

        let ts = lang_profile("ts").unwrap();
        assert!(ts.is_literal("true"));
        assert!(ts.is_literal("false"));
        assert!(ts.is_literal("null"));
        assert!(!ts.is_keyword("true"));
        let ts_tokens = classify_tokens("const x = null;", Some(ts));
        assert!(
            ts_tokens
                .iter()
                .any(|t| t.color == TokenColor::Literal && t.text == "null"),
            "TS 'null' must be classified as TokenColor::Literal"
        );
    }
}
