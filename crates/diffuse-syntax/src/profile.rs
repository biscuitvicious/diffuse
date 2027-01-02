//! Language profile data model — the static description of a programming
//! language's syntactic shape (comment style, block delimiters, keywords,
//! function signature patterns, and fence/region rules).

pub mod block;
pub mod comment;
pub mod delimiters;
pub mod lang;
pub mod literal;

pub use block::{
    BRACE_EXACT_DELIMITERS, BRACE_TAIL_DELIMITERS, BRACE_TRAILING_DELIMITERS, BlockDelimStyle,
    CloseDelimiter, INDENT_COLON_EXACT_DELIMITERS, INDENT_COLON_TAIL_DELIMITERS,
    INDENT_COLON_TRAILING_DELIMITERS, KEYWORDS_EXACT_DELIMITERS, KEYWORDS_TAIL_DELIMITERS,
    KEYWORDS_TRAILING_DELIMITERS, PropertySyntax, default_is_continuation_phrase,
};
pub use comment::{
    BlockCommentState, GraphqlBlockStringState, JsxFrame, JsxMultilineState, LineCommentInfo,
    MarkupMultilineState, PerlMultilineState, PhpMultilineState,
};
pub use delimiters::{
    is_closing_delimiter_char, is_delimiter_char, is_delimiter_run, is_opening_delimiter_char,
    is_statement_terminator_char,
};
pub use lang::LangProfile;
pub use literal::{CharLiteralProfile, SingleQuoteKind, UnicodeEscapeStyle};

/// The ANSI SGR attributes used in styled runs.
pub const SGR_BOLD: u32 = 1;
pub const SGR_DIM: u32 = 2;
pub const SGR_ITALIC: u32 = 3;
pub const SGR_UNDERLINE: u32 = 4;
pub const SGR_STRIKE: u32 = 9;
pub const SGR_BOLD_UNDERLINE: u32 = 14;

#[cfg(test)]
mod tests {
    use crate::registry::lang_profile;

    use super::*;

    #[test]
    fn test_continuation_phrase_profile_and_default() {
        let rs = lang_profile("rs").expect("rust profile");

        // Rust profile continuation phrases
        assert!(rs.is_continuation_phrase("=> {"));
        assert!(rs.is_continuation_phrase(" => {"));
        assert!(rs.is_continuation_phrase("-> {"));
        assert!(rs.is_continuation_phrase(") {"));
        assert!(rs.is_continuation_phrase("] {"));
        assert!(rs.is_continuation_phrase("=>"));
        assert!(rs.is_continuation_phrase("->"));

        // Unicode variants
        assert!(rs.is_continuation_phrase("=> ｛"));
        assert!(rs.is_continuation_phrase("） ｛"));

        // Negative tests: delimiters alone or with commas are NOT continuation
        // phrases
        assert!(!rs.is_continuation_phrase("}"));
        assert!(!rs.is_continuation_phrase(")"));
        assert!(!rs.is_continuation_phrase("};"));
        assert!(!rs.is_continuation_phrase("),"));
        assert!(!rs.is_continuation_phrase("],"));
        assert!(!rs.is_continuation_phrase("let"));
        assert!(!rs.is_continuation_phrase("foo"));
        assert!(!rs.is_continuation_phrase("\"    let y = 2;\""));
        assert!(!rs.is_continuation_phrase("| "));
        assert!(!rs.is_continuation_phrase("::"));
        assert!(!rs.is_continuation_phrase(""));

        // Universal default fallback (no profile)
        assert!(default_is_continuation_phrase("=> {"));
        assert!(default_is_continuation_phrase(") {"));
        assert!(default_is_continuation_phrase("=> ｛"));
        assert!(!default_is_continuation_phrase("};"));
        assert!(!default_is_continuation_phrase("),"));
        assert!(!default_is_continuation_phrase("let"));
        assert!(!default_is_continuation_phrase("foo"));
    }
}
