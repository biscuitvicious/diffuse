//! Token classifier — semantic syntax coloring of text spans.
//!
//! `classify_tokens` is the hot path: it splits a text fragment into tokens
//! via the hand-rolled scanner and maps each token to a semantic color name
//! (`skw`, `str`, …). The markdown classifiers
//! (`markdown_tokens`, `md_inner_tokens`) handle doc-comment prose and the
//! markdown default region.

pub mod config;
pub mod css;
pub mod graphql;
pub mod jsx;
pub mod makefile;
pub mod markdown;
pub mod markup;
pub mod php;
pub mod sql;
pub mod style;
pub mod table;
pub mod template;
pub mod token;

pub use markdown::{
    for_each_markdown_token, for_each_markdown_token_with_header, for_each_md_inner_token,
    markdown_document_tokens, markdown_tokens, md_inner_tokens,
};
pub use table::is_line_alignment_row;
pub use token::{
    ClassifiedToken, classify_line, classify_line_with_next, classify_line_with_state,
    classify_tokens, for_each_classified_token, for_each_classified_token_with_header,
    for_each_line_classified_token, for_each_line_classified_token_with_context,
    for_each_line_classified_token_with_next,
};

#[cfg(test)]
mod tests {
    use crate::{color::TokenColor, profile::SGR_BOLD_UNDERLINE, registry::lang_profile};

    use super::*;

    #[test]
    fn test_markdown_table_header_style_stacking_and_no_underlined_spaces() {
        let md = lang_profile("md").unwrap();
        let header_line = "| **Name** | `Type` | Description |";
        let next_line = "| :--- | :---: | ---: |";

        // 1. Single-line classification with next alignment line (diff hunk
        //    mode)
        let single_toks = classify_line_with_next(header_line, Some(next_line), Some(md), None);
        let reconstructed_single: String = single_toks.iter().map(|t| t.text).collect();
        assert_eq!(reconstructed_single, header_line);

        // Whitespace tokens must not be underlined
        for t in &single_toks {
            if t.text.trim().is_empty() {
                assert_eq!(
                    t.sgr, None,
                    "whitespace token {:?} must not be underlined",
                    t.text
                );
            }
        }

        // `Name` must be bld with stacked bold+underline
        let name_tok = single_toks
            .iter()
            .find(|t| t.text == "Name")
            .expect("Name token");
        assert_eq!(name_tok.color, TokenColor::Bold);
        assert_eq!(name_tok.sgr, Some(SGR_BOLD_UNDERLINE));

        // `Type` must be code with stacked bold+underline
        let type_tok = single_toks
            .iter()
            .find(|t| t.text == "Type")
            .expect("Type token");
        assert_eq!(type_tok.color, TokenColor::Code);
        assert_eq!(type_tok.sgr, Some(SGR_BOLD_UNDERLINE));

        // `Description` must be table_header with bold+underline
        let desc_tok = single_toks
            .iter()
            .find(|t| t.text == "Description")
            .expect("Description token");
        assert_eq!(desc_tok.color, TokenColor::TableHeader);
        assert_eq!(desc_tok.sgr, Some(SGR_BOLD_UNDERLINE));

        // All `|` must be table borders
        for t in single_toks.iter().filter(|t| t.text == "|") {
            assert_eq!(t.color, TokenColor::TableBorder);
            assert_eq!(t.sgr, None);
        }

        // Delimiters around `**Name**` and `` `Type` `` must be bold and
        // underlined
        let star_toks: Vec<_> = single_toks.iter().filter(|t| t.text == "**").collect();
        assert_eq!(star_toks.len(), 2, "must have 2 star tokens in single line");
        for t in star_toks {
            assert_eq!(t.color, TokenColor::Delimiter);
            assert_eq!(t.sgr, Some(SGR_BOLD_UNDERLINE));
        }

        let tick_toks: Vec<_> = single_toks.iter().filter(|t| t.text == "`").collect();
        assert_eq!(tick_toks.len(), 2, "must have 2 tick tokens in single line");
        for t in tick_toks {
            assert_eq!(t.color, TokenColor::Delimiter);
            assert_eq!(t.sgr, Some(SGR_BOLD_UNDERLINE));
        }

        // 2. Multi-line document classification (editor mode)
        let doc = format!("{header_line}\n{next_line}\n| foo | `u32` | desc |");
        let doc_lines = markdown_document_tokens(&doc);
        let doc_header_toks = &doc_lines[0];
        let reconstructed_doc: String = doc_header_toks.iter().map(|t| t.text).collect();
        assert_eq!(reconstructed_doc, header_line);

        for t in doc_header_toks {
            if t.text.trim().is_empty() {
                assert_eq!(
                    t.sgr, None,
                    "doc whitespace token {:?} must not be underlined",
                    t.text
                );
            }
        }

        let doc_name_tok = doc_header_toks
            .iter()
            .find(|t| t.text == "Name")
            .expect("Name token");
        assert_eq!(doc_name_tok.color, TokenColor::Bold);
        assert_eq!(doc_name_tok.sgr, Some(SGR_BOLD_UNDERLINE));

        let doc_type_tok = doc_header_toks
            .iter()
            .find(|t| t.text == "Type")
            .expect("Type token");
        assert_eq!(doc_type_tok.color, TokenColor::Code);
        assert_eq!(doc_type_tok.sgr, Some(SGR_BOLD_UNDERLINE));

        let doc_desc_tok = doc_header_toks
            .iter()
            .find(|t| t.text == "Description")
            .expect("Description token");
        assert_eq!(doc_desc_tok.color, TokenColor::TableHeader);
        assert_eq!(doc_desc_tok.sgr, Some(SGR_BOLD_UNDERLINE));

        let doc_star_toks: Vec<_> = doc_header_toks.iter().filter(|t| t.text == "**").collect();
        assert_eq!(
            doc_star_toks.len(),
            2,
            "must have 2 star tokens in doc header"
        );
        for t in doc_star_toks {
            assert_eq!(t.color, TokenColor::Delimiter);
            assert_eq!(t.sgr, Some(SGR_BOLD_UNDERLINE));
        }

        let doc_tick_toks: Vec<_> = doc_header_toks.iter().filter(|t| t.text == "`").collect();
        assert_eq!(
            doc_tick_toks.len(),
            2,
            "must have 2 tick tokens in doc header"
        );
        for t in doc_tick_toks {
            assert_eq!(t.color, TokenColor::Delimiter);
            assert_eq!(t.sgr, Some(SGR_BOLD_UNDERLINE));
        }
    }
}
