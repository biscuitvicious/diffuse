//! GraphQL language profile (`.graphql`, `.gql`, SDL, operations, Apollo Federation).

use crate::profile::{BlockDelimStyle, LangProfile, PropertySyntax, SingleQuoteKind};

pub const KEYWORDS: &[&str] = &[
    "directive",
    "enum",
    "extend",
    "fragment",
    "implements",
    "input",
    "interface",
    "mutation",
    "on",
    "query",
    "repeatable",
    "scalar",
    "schema",
    "subscription",
    "type",
    "union",
];

pub const LITERALS: &[&str] = &["false", "null", "true"];

pub const BUILTIN_TYPES: &[&str] = &["Boolean", "Float", "ID", "Int", "String"];

pub const DECLARATIONS: &[&str] = &[
    "directive",
    "enum",
    "extend",
    "fragment",
    "input",
    "interface",
    "mutation",
    "query",
    "scalar",
    "schema",
    "subscription",
    "type",
    "union",
];

pub const OPERATORS: &[&str] = &["!", "&", "...", "=", "|"];

pub fn profile() -> LangProfile {
    LangProfile {
        name: "graphql",
        keywords: KEYWORDS,
        literals: LITERALS,
        builtin_types: BUILTIN_TYPES,
        operator_keywords: &[],
        preprocessor_directives: &[],
        control_flow_keywords: &[],
        declaration_keywords: DECLARATIONS,
        line_comment: false,
        block_comment: false,
        types_by_case: true,
        hash_comment: true,
        fence: None,
        unlabeled_fence_lang: None,
        fence_strip: None,
        markdown: false,
        block_style: BlockDelimStyle::Braces,
        significant_indent: false,
        tail_return_arrow: false,
        fn_decl: None,
        decl_prefixes: &[
            "type ",
            "input ",
            "interface ",
            "union ",
            "enum ",
            "scalar ",
            "directive ",
            "extend ",
            "fragment ",
            "query ",
            "mutation ",
            "subscription ",
            "schema ",
        ],
        stmt_head_prefixes: &[],
        operators: OPERATORS,
        scope_stop_prefixes: &[],
        exact_delimiters: BlockDelimStyle::Braces.default_exact_delimiters(),
        tail_delimiters: BlockDelimStyle::Braces.default_tail_delimiters(),
        trailing_delimiters: BlockDelimStyle::Braces.default_trailing_delimiters(),
        property_syntax: PropertySyntax::Colon,
        attribute_prefixes: &["@"],
        continuation_prefixes: &[],
        trailing_continuation_ops: &[],
        import_prefixes: &[],
        section_headers: false,
        single_quote: SingleQuoteKind::None,
        raw_hash_strings: false,
        makefile: false,
        python_prefixed_strings: false,
        slash_regex: false,
        non_salient: Default::default(),
    }
    .finalize_non_salient()
}
