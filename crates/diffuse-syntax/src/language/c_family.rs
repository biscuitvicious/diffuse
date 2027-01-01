//! C and C++ language profiles (shared base tables, distinct keyword sets).

use regex::Regex;

use crate::profile::{BlockDelimStyle, LangProfile};

pub const C_KEYWORDS: &[&str] = &[
    "_Alignas",
    "_Alignof",
    "_Atomic",
    "_Bool",
    "_Complex",
    "_Generic",
    "_Imaginary",
    "_Noreturn",
    "_Static_assert",
    "_Thread_local",
    "auto",
    "break",
    "case",
    "char",
    "const",
    "continue",
    "default",
    "do",
    "double",
    "else",
    "enum",
    "extern",
    "float",
    "for",
    "goto",
    "if",
    "inline",
    "int",
    "long",
    "register",
    "restrict",
    "return",
    "short",
    "signed",
    "sizeof",
    "static",
    "struct",
    "switch",
    "typedef",
    "union",
    "unsigned",
    "void",
    "volatile",
    "while",
];

pub const C_OPERATORS: &[&str] = &[
    "!=", "%=", "&&", "&=", "*=", "++", "+=", "--", "-=", "->", "/=", "<<", "<<=", "<=", "==",
    ">=", ">>", ">>=", "^=", "|=", "||",
];

pub const C_LITERALS: &[&str] = &["NULL", "false", "true"];

pub const C_CONTROL_FLOW: &[&str] = &[
    "break", "case", "continue", "default", "do", "else", "for", "goto", "if", "return", "switch",
    "while",
];

pub const C_DECLARATIONS: &[&str] = &["enum", "struct", "typedef", "union"];

pub const C_OPERATOR_KEYWORDS: &[&str] = &["sizeof"];

pub const CPP_KEYWORDS: &[&str] = &[
    "alignas",
    "alignof",
    "asm",
    "auto",
    "break",
    "case",
    "catch",
    "char",
    "class",
    "co_await",
    "co_return",
    "co_yield",
    "concept",
    "const",
    "const_cast",
    "consteval",
    "constexpr",
    "constinit",
    "continue",
    "decltype",
    "default",
    "delete",
    "do",
    "double",
    "dynamic_cast",
    "else",
    "enum",
    "explicit",
    "export",
    "extern",
    "final",
    "float",
    "for",
    "friend",
    "goto",
    "if",
    "inline",
    "int",
    "long",
    "mutable",
    "namespace",
    "new",
    "noexcept",
    "operator",
    "override",
    "private",
    "protected",
    "public",
    "register",
    "reinterpret_cast",
    "requires",
    "return",
    "short",
    "signed",
    "static",
    "static_assert",
    "static_cast",
    "struct",
    "switch",
    "template",
    "this",
    "thread_local",
    "throw",
    "try",
    "typedef",
    "typeid",
    "typename",
    "union",
    "unsigned",
    "using",
    "virtual",
    "void",
    "volatile",
    "while",
];

pub const CPP_OPERATORS: &[&str] = &[
    "!=", "%=", "&&", "&=", "*=", "++", "+=", "--", "-=", "->", "->*", ".*", "/=", "::", "<<",
    "<<=", "<=", "<=>", "==", ">=", ">>", ">>=", "^=", "|=", "||",
];

pub const CPP_LITERALS: &[&str] = &["NULL", "false", "nullptr", "true"];

pub const CPP_CONTROL_FLOW: &[&str] = &[
    "break",
    "case",
    "catch",
    "co_await",
    "co_return",
    "co_yield",
    "continue",
    "default",
    "do",
    "else",
    "for",
    "goto",
    "if",
    "return",
    "switch",
    "throw",
    "try",
    "while",
];

pub const CPP_DECLARATIONS: &[&str] = &[
    "class",
    "concept",
    "enum",
    "namespace",
    "struct",
    "template",
    "typedef",
    "union",
    "using",
];

pub const CPP_OPERATOR_KEYWORDS: &[&str] = &[
    "and", "and_eq", "bitand", "bitor", "compl", "not", "not_eq", "or", "or_eq", "sizeof", "xor",
    "xor_eq",
];

pub const BUILTIN_TYPES: &[&str] = &[
    "bool",
    "char",
    "char16_t",
    "char32_t",
    "char8_t",
    "double",
    "float",
    "int",
    "int16_t",
    "int32_t",
    "int64_t",
    "int8_t",
    "intptr_t",
    "long",
    "ptrdiff_t",
    "short",
    "signed",
    "size_t",
    "ssize_t",
    "uint16_t",
    "uint32_t",
    "uint64_t",
    "uint8_t",
    "uintptr_t",
    "unsigned",
    "void",
    "wchar_t",
];

pub const PREPROCESSOR_DIRECTIVES: &[&str] = &[
    "define", "elif", "else", "endif", "error", "if", "ifdef", "ifndef", "include", "line",
    "pragma", "undef", "warning",
];

fn fn_decl_regex() -> Regex {
    // C/C++ function definitions are hard to distinguish from declarations;
    // capture the name from the last word-token before the opening paren.
    Regex::new(r"^\s*(?:[A-Za-z0-9_<>:*&\s]+\s+)+([A-Za-z0-9_]+)\s*\([^;]*\)\s*\{?\s*$")
        .expect("c/cpp fn_decl")
}

/// C language profile (also temporarily serves Java until a dedicated Java
/// profile is introduced).
pub fn c_profile() -> LangProfile {
    LangProfile {
        name: "c",
        keywords: C_KEYWORDS,
        literals: C_LITERALS,
        builtin_types: BUILTIN_TYPES,
        operator_keywords: C_OPERATOR_KEYWORDS,
        preprocessor_directives: PREPROCESSOR_DIRECTIVES,
        control_flow_keywords: C_CONTROL_FLOW,
        declaration_keywords: C_DECLARATIONS,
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
        fn_decl: Some(fn_decl_regex()),
        decl_prefixes: &["struct ", "enum ", "typedef ", "union "],
        stmt_head_prefixes: &[],
        operators: C_OPERATORS,
        scope_stop_prefixes: &["struct ", "enum ", "union "],
        exact_delimiters: BlockDelimStyle::Braces.default_exact_delimiters(),
        tail_delimiters: BlockDelimStyle::Braces.default_tail_delimiters(),
        trailing_delimiters: BlockDelimStyle::Braces.default_trailing_delimiters(),
        property_syntax: crate::profile::PropertySyntax::None,
        attribute_prefixes: &["[[", "__attribute__", "@"],
        continuation_prefixes: &["&&", "||", "|", "^", "* ", "<<", "%", ".", "->"],
        trailing_continuation_ops: &[
            "=", "->", "&&", "||", "+", "-", "*", "/", "%", "&", "|", "^", ".", "?", "<<", ">>",
            "\\", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>=",
        ],
        import_prefixes: &["#include "],
        section_headers: false,
        single_quote: crate::profile::SingleQuoteKind::Char(
            crate::profile::CharLiteralProfile::C_FAMILY,
        ),
        raw_hash_strings: false,
        makefile: false,
        python_prefixed_strings: false,
        slash_regex: false,
        non_salient: Default::default(),
    }
    .finalize_non_salient()
}

/// C++ language profile.
pub fn cpp_profile() -> LangProfile {
    LangProfile {
        name: "cpp",
        keywords: CPP_KEYWORDS,
        literals: CPP_LITERALS,
        builtin_types: BUILTIN_TYPES,
        operator_keywords: CPP_OPERATOR_KEYWORDS,
        preprocessor_directives: PREPROCESSOR_DIRECTIVES,
        control_flow_keywords: CPP_CONTROL_FLOW,
        declaration_keywords: CPP_DECLARATIONS,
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
        tail_return_arrow: true,
        fn_decl: Some(fn_decl_regex()),
        decl_prefixes: &[
            "class ",
            "struct ",
            "enum ",
            "enum class ",
            "typedef ",
            "template ",
            "namespace ",
            "using ",
            "concept ",
        ],
        stmt_head_prefixes: &[],
        operators: CPP_OPERATORS,
        scope_stop_prefixes: &["class ", "struct ", "enum ", "enum class ", "namespace "],
        exact_delimiters: BlockDelimStyle::Braces.default_exact_delimiters(),
        tail_delimiters: BlockDelimStyle::Braces.default_tail_delimiters(),
        trailing_delimiters: BlockDelimStyle::Braces.default_trailing_delimiters(),
        property_syntax: crate::profile::PropertySyntax::None,
        attribute_prefixes: &["[[", "__attribute__"],
        continuation_prefixes: &[
            "&&", "||", "|", "^", "* ", "<<", "%", ".", ".*", "->", "->*", "and ", "or ",
        ],
        trailing_continuation_ops: &[
            "=", "->", "->*", ".*", "&&", "||", "and", "or", "+", "-", "*", "/", "%", "&", "|",
            "^", ".", "?", "<<", ">>", "\\", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=",
            ">>=",
        ],
        import_prefixes: &["#include ", "import ", "using namespace "],
        section_headers: false,
        single_quote: crate::profile::SingleQuoteKind::Char(
            crate::profile::CharLiteralProfile::C_FAMILY,
        ),
        raw_hash_strings: false,
        makefile: false,
        python_prefixed_strings: false,
        slash_regex: false,
        non_salient: Default::default(),
    }
    .finalize_non_salient()
}
