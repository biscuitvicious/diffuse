//! Java language profile (`.java`).

use regex::Regex;

use crate::profile::{
    BlockDelimStyle, CharLiteralProfile, LangProfile, PropertySyntax, SingleQuoteKind,
};

pub const KEYWORDS: &[&str] = &[
    "abstract",
    "assert",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "default",
    "do",
    "else",
    "enum",
    "exports",
    "extends",
    "final",
    "finally",
    "for",
    "goto",
    "if",
    "implements",
    "import",
    "instanceof",
    "interface",
    "module",
    "native",
    "new",
    "non-sealed",
    "open",
    "opens",
    "package",
    "permits",
    "private",
    "protected",
    "provides",
    "public",
    "record",
    "requires",
    "return",
    "sealed",
    "static",
    "strictfp",
    "super",
    "switch",
    "synchronized",
    "this",
    "throw",
    "throws",
    "to",
    "transient",
    "transitive",
    "try",
    "uses",
    "var",
    "volatile",
    "when",
    "while",
    "with",
    "yield",
];

pub const LITERALS: &[&str] = &["false", "null", "true"];

pub const BUILTIN_TYPES: &[&str] = &[
    "boolean", "byte", "char", "double", "float", "int", "long", "short", "void",
];

pub const OPERATOR_KEYWORDS: &[&str] = &["instanceof"];

pub const CONTROL_FLOW: &[&str] = &[
    "break", "case", "catch", "continue", "default", "do", "else", "finally", "for", "goto", "if",
    "return", "switch", "throw", "try", "when", "while", "yield",
];

pub const DECLARATIONS: &[&str] = &[
    "class",
    "enum",
    "interface",
    "module",
    "package",
    "record",
    "var",
];

pub const OPERATORS: &[&str] = &[
    "!=", "%=", "&&", "&=", "*=", "++", "+=", "--", "-=", "->", "/=", "::", "<<", "<<=", "<=",
    "==", ">=", ">>", ">>=", ">>>", ">>>=", "^=", "|=", "||",
];

pub fn profile() -> LangProfile {
    LangProfile {
        name: "java",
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
                r"^\s*(?:(?:public|private|protected|static|final|abstract|synchronized|native|default|strictfp)\s+)*(?:<[^>]+>\s+)?[A-Za-z0-9_<>,?.\[\]\s]+\s+([A-Za-z_][A-Za-z0-9_]*)\s*\([^;]*\)\s*(?:throws\s+[A-Za-z0-9_.,\s]+)?\{?\s*$",
            )
            .expect("java fn_decl"),
        ),
        decl_prefixes: &[
            "class ",
            "public class ",
            "private class ",
            "protected class ",
            "final class ",
            "sealed class ",
            "interface ",
            "public interface ",
            "sealed interface ",
            "record ",
            "public record ",
            "enum ",
            "public enum ",
        ],
        stmt_head_prefixes: &["return ", "throw ", "throws ", "package ", "import "],
        operators: OPERATORS,
        scope_stop_prefixes: &["class ", "interface ", "record ", "enum ", "package "],
        exact_delimiters: BlockDelimStyle::Braces.default_exact_delimiters(),
        tail_delimiters: BlockDelimStyle::Braces.default_tail_delimiters(),
        trailing_delimiters: BlockDelimStyle::Braces.default_trailing_delimiters(),
        property_syntax: PropertySyntax::None,
        attribute_prefixes: &["@"],
        continuation_prefixes: &["&&", "||", "|", "^", "?", ":", ".", "->", "::"],
        trailing_continuation_ops: &[
            "=", "->", "&&", "||", "+", "-", "*", "/", "%", "&", "|", "^", ".", "?", ":", "<<",
            ">>", ">>>", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>=", ">>>=",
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
