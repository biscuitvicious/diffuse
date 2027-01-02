//! CSS language profile.

use crate::profile::{BlockDelimStyle, LangProfile, PropertySyntax, SingleQuoteKind};

pub const OPERATORS: &[&str] = &["$=", "*=", "^=", "|=", "~="];

pub fn profile() -> LangProfile {
    base_css_profile("css", false, &["@import "])
}

pub fn scss_profile() -> LangProfile {
    base_css_profile("scss", true, &["@import ", "@use ", "@forward "])
}

pub fn less_profile() -> LangProfile {
    base_css_profile("less", true, &["@import "])
}

fn base_css_profile(
    name: &'static str,
    line_comment: bool,
    import_prefixes: &'static [&'static str],
) -> LangProfile {
    LangProfile {
        name,
        keywords: &[],
        literals: &[],
        builtin_types: &[],
        operator_keywords: &[],
        preprocessor_directives: &[],
        control_flow_keywords: &[],
        declaration_keywords: &[],
        hash_comment: false,
        line_comment,
        block_comment: true,
        types_by_case: false,
        fence: None,
        unlabeled_fence_lang: None,
        fence_strip: None,
        markdown: false,
        block_style: BlockDelimStyle::Braces,
        significant_indent: false,
        tail_return_arrow: false,
        fn_decl: None,
        decl_prefixes: &[],
        stmt_head_prefixes: &[],
        operators: OPERATORS,
        scope_stop_prefixes: &[],
        exact_delimiters: BlockDelimStyle::Braces.default_exact_delimiters(),
        tail_delimiters: BlockDelimStyle::Braces.default_tail_delimiters(),
        trailing_delimiters: BlockDelimStyle::Braces.default_trailing_delimiters(),
        property_syntax: PropertySyntax::Colon,
        attribute_prefixes: &[],
        continuation_prefixes: &[","],
        trailing_continuation_ops: &[","],
        import_prefixes,
        section_headers: false,
        single_quote: SingleQuoteKind::String,
        raw_hash_strings: false,
        makefile: false,
        python_prefixed_strings: false,
        slash_regex: false,
        non_salient: Default::default(),
    }
    .finalize_non_salient()
}
