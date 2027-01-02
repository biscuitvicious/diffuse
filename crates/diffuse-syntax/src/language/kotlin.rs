//! Kotlin language profile (`.kt`, `.kts`).

use regex::Regex;

use crate::profile::{
    BlockDelimStyle, CharLiteralProfile, LangProfile, PropertySyntax, SingleQuoteKind,
};

pub const KEYWORDS: &[&str] = &[
    "abstract",
    "actual",
    "annotation",
    "as",
    "break",
    "by",
    "catch",
    "class",
    "companion",
    "const",
    "constructor",
    "continue",
    "crossinline",
    "data",
    "do",
    "else",
    "enum",
    "expect",
    "external",
    "final",
    "finally",
    "for",
    "fun",
    "if",
    "import",
    "in",
    "infix",
    "init",
    "inline",
    "inner",
    "interface",
    "internal",
    "is",
    "lateinit",
    "noinline",
    "object",
    "open",
    "operator",
    "out",
    "override",
    "package",
    "private",
    "protected",
    "public",
    "reified",
    "return",
    "sealed",
    "super",
    "suspend",
    "tailrec",
    "this",
    "throw",
    "try",
    "typealias",
    "typeof",
    "val",
    "var",
    "vararg",
    "when",
    "where",
    "while",
];

pub const LITERALS: &[&str] = &["false", "null", "true"];

pub const BUILTIN_TYPES: &[&str] = &[
    "Any", "Array", "Boolean", "Byte", "Char", "Double", "Float", "Int", "List", "Long", "Map",
    "Nothing", "Set", "Short", "String", "Unit",
];

pub const OPERATOR_KEYWORDS: &[&str] = &["as", "in", "is"];

pub const CONTROL_FLOW: &[&str] = &[
    "break", "catch", "continue", "do", "else", "finally", "for", "if", "return", "throw", "try",
    "when", "while",
];

pub const DECLARATIONS: &[&str] = &[
    "class",
    "companion",
    "constructor",
    "data",
    "enum",
    "fun",
    "init",
    "interface",
    "object",
    "package",
    "sealed",
    "typealias",
    "val",
    "var",
];

pub const OPERATORS: &[&str] = &[
    "!!", "!=", "!==", "%=", "&&", "*=", "++", "+=", "--", "-=", "->", "..", "..<", "/=", "::",
    "<=", "==", "===", ">=", "?.", "?:", "||",
];

pub fn profile() -> LangProfile {
    LangProfile {
        name: "kotlin",
        keywords: KEYWORDS,
        literals: LITERALS,
        builtin_types: BUILTIN_TYPES,
        operator_keywords: OPERATOR_KEYWORDS,
        preprocessor_directives: &[],
        control_flow_keywords: CONTROL_FLOW,
        declaration_keywords: DECLARATIONS,
        line_comment: true,
        block_comment: true,
        types_by_case: true,
        hash_comment: false,
        fence: None,
        unlabeled_fence_lang: None,
        fence_strip: None,
        markdown: false,
        block_style: BlockDelimStyle::Braces,
        significant_indent: false,
        tail_return_arrow: false,
        fn_decl: Some(
            Regex::new(
                r"^\s*(?:(?:public|private|protected|internal|open|final|abstract|override|suspend|inline|tailrec|infix|operator|external|actual|expect)\s+)*fun\s+(?:<[^>]+>\s+)?(?:[A-Za-z0-9_<>,?.\[\]]+\.)?([A-Za-z_][A-Za-z0-9_]*)\s*\(",
            )
            .expect("kotlin fn_decl"),
        ),
        decl_prefixes: &[
            "fun ",
            "private fun ",
            "public fun ",
            "internal fun ",
            "override fun ",
            "suspend fun ",
            "inline fun ",
            "operator fun ",
            "class ",
            "data class ",
            "sealed class ",
            "interface ",
            "sealed interface ",
            "object ",
            "companion object",
            "enum class ",
            "typealias ",
            "val ",
            "var ",
        ],
        stmt_head_prefixes: &["return ", "throw ", "package ", "import "],
        operators: OPERATORS,
        scope_stop_prefixes: &["class ", "interface ", "object ", "enum class ", "package "],
        exact_delimiters: BlockDelimStyle::Braces.default_exact_delimiters(),
        tail_delimiters: BlockDelimStyle::Braces.default_tail_delimiters(),
        trailing_delimiters: BlockDelimStyle::Braces.default_trailing_delimiters(),
        property_syntax: PropertySyntax::None,
        attribute_prefixes: &["@"],
        continuation_prefixes: &["&&", "||", "?.", "?:", "!!", ".", "->", "::", "..", "..<"],
        trailing_continuation_ops: &[
            "=", "->", "&&", "||", "+", "-", "*", "/", "%", ".", "?.", "?:", "..", "..<", "+=",
            "-=", "*=", "/=", "%=",
        ],
        import_prefixes: &["import ", "package "],
        section_headers: false,
        single_quote: SingleQuoteKind::Char(CharLiteralProfile::C_FAMILY),
        raw_hash_strings: false,
        makefile: false,
        python_prefixed_strings: false,
        slash_regex: false,
        non_salient: Default::default(),
    }
    .finalize_non_salient()
}
