//! GNU Make / Makefile language profile.

use regex::Regex;

use crate::profile::{BlockDelimStyle, LangProfile, PropertySyntax, SingleQuoteKind};

pub const KEYWORDS: &[&str] = &[
    "define", "else", "endef", "endif", "export", "ifdef", "ifeq", "ifndef", "ifneq", "include",
    "override", "private", "sinclude", "undefine", "unexport", "vpath",
];

pub const OPERATORS: &[&str] = &["!=", "+=", "::=", ":=", "?="];

pub const CONTROL_FLOW: &[&str] = &["else", "endif", "ifdef", "ifeq", "ifndef", "ifneq"];

pub const DECLARATIONS: &[&str] = &["define", "export", "override", "private", "vpath"];

pub const SPECIAL_TARGETS: &[&str] = &[
    ".DEFAULT",
    ".DELETE_ON_ERROR",
    ".EXPORT_ALL_VARIABLES",
    ".IGNORE",
    ".INTERMEDIATE",
    ".LOW_RESOLUTION_TIME",
    ".NOTPARALLEL",
    ".ONESHELL",
    ".PHONY",
    ".POSIX",
    ".PRECIOUS",
    ".SECONDARY",
    ".SECONDEXPANSION",
    ".SILENT",
    ".SUFFIXES",
];

pub const BUILTIN_FUNCTIONS: &[&str] = &[
    "abspath",
    "addprefix",
    "addsuffix",
    "and",
    "basename",
    "call",
    "dir",
    "error",
    "eval",
    "file",
    "filter",
    "filter-out",
    "findstring",
    "firstword",
    "flavor",
    "foreach",
    "if",
    "info",
    "intcmp",
    "join",
    "lastword",
    "let",
    "notdir",
    "or",
    "origin",
    "patsubst",
    "realpath",
    "shell",
    "sort",
    "strip",
    "subst",
    "suffix",
    "value",
    "warning",
    "wildcard",
    "word",
    "wordlist",
    "words",
];

/// Returns whether `name` is a GNU Make special built-in target (e.g.
/// `.PHONY`, `.DELETE_ON_ERROR`).
#[inline]
pub fn is_special_target(name: &str) -> bool {
    SPECIAL_TARGETS.binary_search(&name).is_ok()
}

/// Returns whether `name` is a GNU Make built-in function name (e.g.
/// `patsubst`, `filter-out`, `shell`).
#[inline]
pub fn is_builtin_function(name: &str) -> bool {
    BUILTIN_FUNCTIONS.binary_search(&name).is_ok()
}

pub fn profile() -> LangProfile {
    LangProfile {
        name: "makefile",
        keywords: KEYWORDS,
        literals: &[],
        builtin_types: &[],
        operator_keywords: &[],
        preprocessor_directives: &[],
        control_flow_keywords: CONTROL_FLOW,
        declaration_keywords: DECLARATIONS,
        hash_comment: true,
        line_comment: false,
        block_comment: false,
        types_by_case: false,
        fence: None,
        unlabeled_fence_lang: None,
        fence_strip: None,
        markdown: false,
        block_style: BlockDelimStyle::IndentColon,
        significant_indent: true,
        tail_return_arrow: false,
        fn_decl: Some(
            Regex::new(r"^([A-Za-z0-9_/%-][A-Za-z0-9_./%-]*)\s*:(?:$|:[^=]|[^=:])")
                .expect("makefile target"),
        ),
        decl_prefixes: &["define ", "export ", "override ", "private ", "vpath "],
        stmt_head_prefixes: &["export ", "override ", "private ", "undefine ", "unexport "],
        operators: OPERATORS,
        scope_stop_prefixes: &["define "],
        exact_delimiters: BlockDelimStyle::IndentColon.default_exact_delimiters(),
        tail_delimiters: BlockDelimStyle::IndentColon.default_tail_delimiters(),
        trailing_delimiters: BlockDelimStyle::IndentColon.default_trailing_delimiters(),
        property_syntax: PropertySyntax::ColonOrEquals,
        attribute_prefixes: SPECIAL_TARGETS,
        continuation_prefixes: &["&&", "||", "|"],
        trailing_continuation_ops: &["\\", "&&", "||", "|"],
        import_prefixes: &["include ", "-include ", "sinclude "],
        section_headers: false,
        single_quote: SingleQuoteKind::String,
        raw_hash_strings: false,
        makefile: true,
        python_prefixed_strings: false,
        slash_regex: false,
        non_salient: Default::default(),
    }
    .finalize_non_salient()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_makefile_tables_are_sorted() {
        let mut special = SPECIAL_TARGETS.to_vec();
        special.sort();
        assert_eq!(SPECIAL_TARGETS, special.as_slice());

        let mut funcs = BUILTIN_FUNCTIONS.to_vec();
        funcs.sort();
        assert_eq!(BUILTIN_FUNCTIONS, funcs.as_slice());
    }
}
