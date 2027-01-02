//! HTML and XML (including SVG, Atom, Sitemap) language profiles.

use crate::profile::{BlockDelimStyle, LangProfile, PropertySyntax, SingleQuoteKind};

pub fn html_profile() -> LangProfile {
    base_markup_profile("html")
}

pub fn xml_profile() -> LangProfile {
    base_markup_profile("xml")
}

pub fn vue_profile() -> LangProfile {
    base_markup_profile("vue")
}

pub fn svelte_profile() -> LangProfile {
    base_markup_profile("svelte")
}

pub fn astro_profile() -> LangProfile {
    base_markup_profile("astro")
}

pub fn php_profile() -> LangProfile {
    base_markup_profile("php")
}

pub fn jinja_profile() -> LangProfile {
    base_markup_profile("jinja")
}

pub fn hbs_profile() -> LangProfile {
    base_markup_profile("hbs")
}

pub fn gotmpl_profile() -> LangProfile {
    base_markup_profile("gotmpl")
}

fn base_markup_profile(name: &'static str) -> LangProfile {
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
        line_comment: false,
        block_comment: false,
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
        operators: &["="],
        scope_stop_prefixes: &[],
        exact_delimiters: &[],
        tail_delimiters: &[],
        trailing_delimiters: &[],
        property_syntax: PropertySyntax::None,
        attribute_prefixes: &[],
        continuation_prefixes: &[],
        trailing_continuation_ops: &[],
        import_prefixes: &[],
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
