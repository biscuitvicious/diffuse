//! Word-level diff and longest common subsequence alignment engine.

pub mod arena;
pub mod bit_parallel;
pub mod multiline;
pub mod pairs;
pub mod raw;
pub mod spans;
pub mod tokenizer;

pub use arena::{DEFAULT_TOKEN_PRODUCT_CAP, LcsScratchArena, Weights};
pub(crate) use multiline::align_lines_2d_with_comments;
pub use multiline::{
    DEFAULT_MAX_SLOT_DISTANCE, MultiLineAlignment, MultiLineConfig, MultiLineTokens,
    SAME_SLOT_ALNUM_BONUS, SAME_SLOT_PUNCT_BONUS, Token2D, WindowSlotMap, align_lines_2d,
    tokenize_lines_2d,
};
pub(crate) use pairs::{
    TokenContainerContext, filter_container_and_subword_pairs, lcs_pairs_anchored_vec_with_ctx,
    lcs_pairs_anchored_vec_with_ctx_capped,
};
pub use pairs::{
    lcs_matched_chars_ids, lcs_pairs, lcs_pairs_anchored, lcs_pairs_ids, lcs_pairs_recursive,
    lcs_pairs_with_profile,
};
pub(crate) use raw::{PrecomputedLcsContext, raw_lcs_pairs_into_with_ctx};
pub use raw::{
    is_container_delim, raw_lcs_pairs, raw_lcs_pairs_with_arena,
    raw_lcs_pairs_with_arena_and_weights, raw_lcs_pairs_with_context, raw_lcs_pairs_with_lookahead,
};
#[cfg(test)]
pub(crate) use spans::merged_runs_for_evidence_with_profile;
pub use spans::{
    WordSpans, is_affix_pair, merged_runs_for_texts_with_profile,
    merged_runs_for_texts_with_profile_and_cap, owned_runs_for_texts_with_profile,
    owned_runs_for_texts_with_profile_and_cap, spans_from, word_spans,
    word_spans_and_runs_with_profile, word_spans_and_runs_with_profile_and_cap,
    word_spans_with_profile, word_spans_with_profile_and_cap,
};
pub(crate) use spans::{
    merged_runs_for_evidence_with_profile_and_cap, spans_and_runs_for_trim_equal,
};
pub use tokenizer::{
    LineTokenizer, char_len, char_slice, for_each_token, is_token_salient_in_context,
    line_has_salient_token, token_is_alnum, token_is_salient, token_is_ws, tokenize_line,
    unique_token_anchors,
};
pub(crate) use tokenizer::{is_subword_token, tokens_can_match};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::merge::{Run, RunKind};

    #[test]
    fn test_lcs_does_not_mix_method_signature_parens_with_call_parens() {
        let old_line = r#"        "fn test() {\n    let x = 1;\n    // old comment — em dash\n}\n".to_string(),"#;
        let new_line =
            r#"        format!("{prefix}    let x = 1;\n    // old comment — em dash\n}}\n"),"#;
        let spans = word_spans(old_line, new_line);
        let first_del = char_slice(old_line, spans.del[0].0, spans.del[0].1);
        assert!(
            first_del.contains("fn test()"),
            "expected 'fn test()' to be part of the first deletion span without parens matched, got: {first_del:?}, all dels: {:?}",
            spans.del
        );
        let old_theme = "    pub fn fallback_named_color(name: &str) -> Option<&'static str> {";
        let new_theme = "    pub fn auto_detect() -> Self {";
        let (_, runs_theme) = word_spans_and_runs_with_profile(old_theme, new_theme, None);
        assert!(
            runs_theme
                .iter()
                .any(|(k, t)| *k == RunKind::Ctx && t.contains('(')),
            "expected '(' to match as context between method declarations, got: {runs_theme:?}"
        );
        assert!(
            runs_theme
                .iter()
                .any(|(k, t)| *k == RunKind::Ctx && t.contains(')')),
            "expected ')' to match as context between method declarations, got: {runs_theme:?}"
        );

        let old_line_grid = "        for cell in count_cells(&file.counts) {";
        let new_line_grid = "        for cell in count_cells(&file.counts, &theme.palette) {";
        let (_, runs_grid) = word_spans_and_runs_with_profile(old_line_grid, new_line_grid, None);
        assert!(
            runs_grid
                .iter()
                .any(|(k, t)| *k == RunKind::Ctx && t.contains(')')),
            "expected ')' to match as context in count_cells, got: {runs_grid:?}"
        );
        assert!(
            runs_grid
                .iter()
                .any(|(k, t)| *k == RunKind::Ctx && t.contains('{')),
            "expected '{{' to match as context in count_cells, got: {runs_grid:?}"
        );

        let del_text =
            "    pub fn new(output: PipelineOutput, repo: String, notes_path: PathBuf) -> Self {";
        let add_nxt = "    ) -> Self {";
        let profile = diffuse_syntax::registry::lang_profile("rs");
        let tape =
            crate::tape::AlignmentTape::from_texts_with_cap(del_text, add_nxt, profile, 40000);
        let runs_aux = tape.to_merged_runs();
        assert!(
            runs_aux
                .iter()
                .any(|r| r.kind == RunKind::Ctx && r.text.starts_with(')')),
            "expected ')' to match as context between multiline decl closing and full signature, got: {runs_aux:?}"
        );
    }

    #[test]
    fn container_delimiter_depth_preference() {
        let old_import = "    path::Path,";
        let new_import = "    path::{Path, PathBuf},";
        let profile = diffuse_syntax::registry::lang_profile("rs");
        let tape = crate::tape::AlignmentTape::from_texts(old_import, new_import, profile);
        let runs = tape.to_merged_runs();
        assert_eq!(
            runs,
            vec![
                Run {
                    kind: RunKind::Ctx,
                    text: "    path::",
                },
                Run {
                    kind: RunKind::Add,
                    text: "{",
                },
                Run {
                    kind: RunKind::Ctx,
                    text: "Path",
                },
                Run {
                    kind: RunKind::Add,
                    text: ", PathBuf}",
                },
                Run {
                    kind: RunKind::Ctx,
                    text: ",",
                },
            ]
        );
    }
}
