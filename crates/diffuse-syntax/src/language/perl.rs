//! Perl language profile.

use regex::Regex;

use crate::profile::{BlockDelimStyle, LangProfile, PropertySyntax, SingleQuoteKind};

pub const KEYWORDS: &[&str] = &[
    "bless", "catch", "class", "continue", "default", "die", "do", "else", "elsif", "eval", "exit",
    "field", "for", "foreach", "given", "goto", "if", "import", "last", "local", "method", "my",
    "next", "no", "our", "package", "print", "redo", "require", "return", "say", "state", "sub",
    "try", "unless", "until", "use", "warn", "when", "while",
];

pub const LITERALS: &[&str] = &["false", "true", "undef"];

pub const OPERATORS: &[&str] = &[
    "!=", "!~", "%=", "&&", "&&=", "&=", "**", "**=", "*=", "++", "+=", "--", "-=", "->", "..",
    "...", ".=", "//", "//=", "/=", "<<", "<<=", "<=", "<=>", "==", "=>", "=~", ">=", ">>", ">>=",
    "^=", "|=", "||", "||=", "~~",
];

pub const CONTROL_FLOW: &[&str] = &[
    "catch", "continue", "default", "die", "do", "else", "elsif", "exit", "for", "foreach",
    "given", "goto", "if", "last", "next", "redo", "return", "try", "unless", "until", "when",
    "while",
];

pub const DECLARATIONS: &[&str] = &[
    "class", "field", "local", "method", "my", "our", "package", "state", "sub",
];

pub const OPERATOR_KEYWORDS: &[&str] = &[
    "and", "cmp", "eq", "ge", "gt", "le", "lt", "ne", "not", "or", "x", "xor",
];

pub fn profile() -> LangProfile {
    LangProfile {
        name: "perl",
        keywords: KEYWORDS,
        literals: LITERALS,
        builtin_types: &[],
        operator_keywords: OPERATOR_KEYWORDS,
        preprocessor_directives: &[],
        control_flow_keywords: CONTROL_FLOW,
        declaration_keywords: DECLARATIONS,
        hash_comment: true,
        line_comment: false,
        types_by_case: true,
        block_comment: false,
        fence: None,
        unlabeled_fence_lang: None,
        fence_strip: None,
        markdown: false,
        block_style: BlockDelimStyle::Braces,
        significant_indent: false,
        tail_return_arrow: false,
        fn_decl: Some(
            Regex::new(r"^\s*(?:(?:my|our|state)\s+)?(?:sub|method)\s+([A-Za-z_][A-Za-z0-9_]*)")
                .expect("perl fn_decl"),
        ),
        decl_prefixes: &[
            "sub ",
            "my sub ",
            "our sub ",
            "state sub ",
            "method ",
            "package ",
            "class ",
        ],
        stmt_head_prefixes: &[
            "my ", "our ", "state ", "local ", "use ", "require ", "no ", "return ", "die ",
            "warn ", "say ", "print ", "exit ",
        ],
        operators: OPERATORS,
        scope_stop_prefixes: &["package ", "class "],
        exact_delimiters: BlockDelimStyle::Braces.default_exact_delimiters(),
        tail_delimiters: BlockDelimStyle::Braces.default_tail_delimiters(),
        trailing_delimiters: BlockDelimStyle::Braces.default_trailing_delimiters(),
        property_syntax: PropertySyntax::None,
        attribute_prefixes: &[],
        continuation_prefixes: &[
            "&&", "||", "//", "|", "&", "^", "**", "* ", "<<", "%", ".", "->", "=>", "? ", ": ",
            "and ", "or ", "eq ", "ne ", "lt ", "gt ", "le ", "ge ", "cmp ", "=~", "!~",
        ],
        trailing_continuation_ops: &[
            "=", "=>", "->", "&&", "||", "//", "+", "-", "*", "/", "%", "**", ".", "&", "|", "^",
            "<<", ">>", "?", "=~", "!~", "+=", "-=", "*=", "/=", "%=", "**=", ".=", "&=", "|=",
            "^=", "<<=", ">>=", "&&=", "||=", "//=", "and", "or", "eq", "ne", "lt", "gt", "le",
            "ge", "cmp",
        ],
        import_prefixes: &["use ", "require ", "no "],
        section_headers: false,
        single_quote: SingleQuoteKind::String,
        raw_hash_strings: false,
        makefile: false,
        python_prefixed_strings: false,
        slash_regex: true,
        non_salient: Default::default(),
    }
    .finalize_non_salient()
}
