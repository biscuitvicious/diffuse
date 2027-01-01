//! Unit tests for `LangProfile` syntactic predicates and line-shape helpers.

use crate::{profile::CloseDelimiter, registry::lang_profile};

/// A return-slot tail line ends in the block opener, holds `->`, and the
/// arrow's return type must exist (`-> T`) — its spelling is never
/// inspected. The owning function name resolves from the line's own
/// `fn_decl` capture first, falling back to the nearest capture in the
/// preceding context (a wrapped signature), and is absent when neither
/// exists.
#[test]
fn test_return_slot_shape_and_owner_resolution() {
    let rs = lang_profile("rs").unwrap();
    let py = lang_profile("py").unwrap();
    let ts = lang_profile("ts").unwrap();

    // Shape gate: the language itself extracts the return type between the
    // last arrow and its own block opener.
    assert_eq!(rs.return_slot_type(") -> bool {"), Some("bool"));
    assert_eq!(
        rs.return_slot_type("fn guard_ids(&self) -> DelGuards {"),
        Some("DelGuards")
    );
    assert!(!rs.is_return_tail_position(") -> {"), "typeless arrow");
    assert!(
        !rs.is_return_tail_position(") -> bool;"),
        "a signature closer is not a slot opener"
    );
    assert!(
        !rs.is_return_tail_position(") -> bool"),
        "an arrow without the trailing opener"
    );
    assert!(py.is_return_tail_position("def load_row(i: int) -> bool:"));
    assert_eq!(
        py.return_slot_type("def load_row(i: int) -> bool:"),
        Some("bool")
    );
    assert_eq!(
        ts.return_slot_type("(a, b) => b {"),
        None,
        "a language without return arrows extracts nothing"
    );

    // Owner resolution: own capture wins over context.
    assert_eq!(
        rs.current_fn_name("fn guard_ids(&self) -> DelGuards {", &["fn previous("]),
        Some("guard_ids")
    );
    assert_eq!(
        rs.current_fn_name(
            ") -> bool {",
            &["let x = 1;", "    fn guard_delims(", "    state: u32,"]
        ),
        Some("guard_delims")
    );
    assert_eq!(
        rs.current_fn_name(") -> bool {", &["let x = 1;"]),
        None,
        "no fn declaration, no owner"
    );
    assert_eq!(
        py.current_fn_name("def load_row(i: int) -> bool:", &[]),
        Some("load_row")
    );
}

#[test]
fn test_close_delimiter_and_profile_syntax_matching() {
    let rs = lang_profile("rs").expect("rust profile");
    let py = lang_profile("py").expect("python profile");
    let sh = lang_profile("sh").expect("shell profile");
    let c = lang_profile("c").expect("c profile");

    // Rust / Braces closing tails
    assert_eq!(rs.classify_close_tail("    };"), CloseDelimiter::BraceSemi);
    assert_eq!(rs.classify_close_tail("    },"), CloseDelimiter::BraceSemi);
    assert_eq!(rs.classify_close_tail("    }"), CloseDelimiter::Brace);
    assert_eq!(rs.classify_close_tail("    );"), CloseDelimiter::ParenSemi);
    assert_eq!(rs.classify_close_tail("    ),"), CloseDelimiter::ParenSemi);
    assert_eq!(rs.classify_close_tail("    )"), CloseDelimiter::Paren);
    assert_eq!(
        rs.classify_close_tail("    ];"),
        CloseDelimiter::BracketSemi
    );
    assert_eq!(
        rs.classify_close_tail("    ],"),
        CloseDelimiter::BracketSemi
    );
    assert_eq!(rs.classify_close_tail("    ]"), CloseDelimiter::Bracket);
    assert_eq!(
        rs.classify_close_tail("    let x = 1;"),
        CloseDelimiter::None
    );

    // Exact close
    assert_eq!(rs.classify_exact_close("};"), CloseDelimiter::BraceSemi);
    assert_eq!(rs.classify_exact_close("}"), CloseDelimiter::Brace);
    assert_eq!(rs.classify_exact_close(");"), CloseDelimiter::ParenSemi);
    assert_eq!(rs.classify_exact_close(")"), CloseDelimiter::Paren);
    assert_eq!(rs.classify_exact_close("let x = 1;"), CloseDelimiter::None);

    // Python / IndentColon
    assert_eq!(py.classify_close_tail("    )"), CloseDelimiter::Paren);
    assert_eq!(py.classify_close_tail("    ]"), CloseDelimiter::Bracket);
    assert_eq!(py.classify_close_tail("    }"), CloseDelimiter::Brace);
    assert_eq!(py.classify_close_tail("    pass"), CloseDelimiter::None);

    // Shell / Keywords
    assert_eq!(sh.classify_close_tail("fi"), CloseDelimiter::Keyword);
    assert_eq!(sh.classify_close_tail("done"), CloseDelimiter::Keyword);
    assert_eq!(sh.classify_close_tail("esac"), CloseDelimiter::Keyword);
    assert_eq!(sh.classify_close_tail("}"), CloseDelimiter::Brace);
    assert_eq!(sh.classify_close_tail("echo hello"), CloseDelimiter::None);

    // Exact close and tail for keywords / indent languages
    assert_eq!(sh.classify_exact_close("fi"), CloseDelimiter::Keyword);
    assert_eq!(py.classify_exact_close(")"), CloseDelimiter::Paren);

    // Declarative Delimiter Tables
    assert!(!rs.exact_delimiters.is_empty());
    assert!(!rs.tail_delimiters.is_empty());
    assert!(!rs.trailing_delimiters.is_empty());
    assert!(rs.trailing_delimiters.contains(&';'));
    assert!(c.trailing_delimiters.contains(&';'));
    assert!(py.trailing_delimiters.contains(&':'));
    assert!(!py.trailing_delimiters.contains(&';'));

    // Trailing delimiter trimming
    assert_eq!(
        rs.trim_trailing_delimiters("if !run.is_empty() {"),
        "if !run.is_empty("
    );
    assert_eq!(rs.trim_trailing_delimiters("let x = 1;"), "let x = 1");
    assert_eq!(rs.trim_trailing_delimiters("use std::{"), "use std::");
    assert_eq!(rs.trim_trailing_delimiters("use std::"), "use std::");
    assert_eq!(py.trim_trailing_delimiters("def foo():"), "def foo(");
}

#[test]
fn test_extract_property_key() {
    let json = lang_profile("json").unwrap();
    assert_eq!(
        json.extract_property_key("\"text\": \"hello\""),
        Some("text")
    );
    assert_eq!(
        json.extract_property_key("  \"kind\": \"addcommon\","),
        Some("kind")
    );
    assert_eq!(
        json.extract_property_key("\"color\": \"text\""),
        Some("color")
    );
    assert_eq!(json.extract_property_key("}"), None);

    let toml = lang_profile("toml").unwrap();
    assert_eq!(
        toml.extract_property_key("version = \"0.1.0\""),
        Some("version")
    );
    assert_eq!(
        toml.extract_property_key("diffuse-core = { path = \"...\" }"),
        Some("diffuse-core")
    );
    assert_eq!(toml.extract_property_key("[package]"), None);

    let yaml = lang_profile("yaml").unwrap();
    assert_eq!(yaml.extract_property_key("name: diffuse"), Some("name"));

    let rust = lang_profile("rs").unwrap();
    assert_eq!(rust.extract_property_key("pub text: String,"), Some("text"));
    assert_eq!(
        rust.extract_property_key("pub(crate) score: f64,"),
        Some("score")
    );
    assert_eq!(rust.extract_property_key("field: 123,"), Some("field"));
    assert_eq!(rust.extract_property_key("let x = 5;"), None);

    let c = lang_profile("c").unwrap();
    assert_eq!(c.extract_property_key("int x = 5;"), None);
}

#[test]
fn test_language_syntax_attributes_and_bypasses() {
    let rs = lang_profile("rs").unwrap();
    let py = lang_profile("py").unwrap();
    let ts = lang_profile("ts").unwrap();
    let c = lang_profile("c").unwrap();
    let go = lang_profile("go").unwrap();
    let sh = lang_profile("sh").unwrap();
    let toml = lang_profile("toml").unwrap();

    // Attribute lines
    assert!(rs.is_attribute_line("#[derive(Clone)]"));
    assert!(rs.is_attribute_line("#![no_std]"));
    assert!(!rs.is_attribute_line("let x = 5;"));
    assert!(py.is_attribute_line("@dataclass"));
    assert!(py.is_attribute_line("    @property"));
    assert!(!py.is_attribute_line("def foo():"));
    assert!(ts.is_attribute_line("@Injectable()"));
    assert!(c.is_attribute_line("[[nodiscard]]"));
    assert!(go.is_attribute_line("//go:noinline"));

    // Continuation lines
    assert!(rs.is_continuation_line("&& is_valid"));
    assert!(rs.is_continuation_line("|| is_other"));
    assert!(rs.is_continuation_line(".filter(|x| x > 0)"));
    assert!(py.is_continuation_line("and is_valid"));
    assert!(py.is_continuation_line("or is_other"));
    assert!(py.is_continuation_line("\\"));
    assert!(sh.is_continuation_line("| grep foo"));

    // Import statements
    assert!(py.is_import_statement("import sys"));
    assert!(py.is_import_statement("from os import path"));
    assert!(go.is_import_statement("import \"fmt\""));
    assert!(rs.is_import_statement("use std::sync::Arc;"));
    assert!(rs.is_import_statement("pub use std::path::Path;"));
    assert!(sh.is_import_statement("source ./env.sh"));

    // Expression open
    assert!(rs.is_expression_open("{"));
    assert!(rs.is_expression_open("("));
    assert!(rs.is_expression_open("["));
    assert!(!rs.is_expression_open("let x = 1;"));

    // Section headers
    assert!(toml.section_headers);
    assert!(!rs.section_headers);
    assert!(!py.section_headers);

    // Decl break with attributes and comments
    assert!(rs.is_decl_break("/// Doc comment"));
    assert!(rs.is_decl_break("#[derive(Debug)]"));
    assert!(py.is_decl_break("@dataclass"));
    assert!(py.is_decl_break("# A python comment"));
}

#[test]
fn test_is_statement_terminator() {
    let rs = lang_profile("rs").unwrap();
    assert!(rs.is_statement_terminator(";"));
    assert!(rs.is_statement_terminator(");"));
    assert!(rs.is_statement_terminator("};"));
    assert!(rs.is_statement_terminator("];"));
    assert!(rs.is_statement_terminator(")"));
    assert!(rs.is_statement_terminator("}"));
    assert!(rs.is_statement_terminator("]"));
    assert!(!rs.is_statement_terminator("let x = 1"));
    assert!(!rs.is_statement_terminator(","));
}

#[test]
fn test_is_opening_delimiter() {
    let rs = lang_profile("rs").unwrap();
    assert!(rs.is_opening_delimiter("("));
    assert!(rs.is_opening_delimiter("{"));
    assert!(rs.is_opening_delimiter("["));
    assert!(!rs.is_opening_delimiter(";"));
    assert!(!rs.is_opening_delimiter("foo"));

    // The entire trimmed text must itself be an opening delimiter. Identifier
    // fragments and multi-token sequences are not.
    assert!(!rs.is_opening_delimiter("::{"));
    assert!(!rs.is_opening_delimiter("(("));
    assert!(!rs.is_opening_delimiter("()"));
    assert!(!rs.is_opening_delimiter(".clone()"));
    assert!(!rs.is_opening_delimiter("foo("));

    // Unicode opening delimiters
    assert!(rs.is_opening_delimiter("（"));
    assert!(rs.is_opening_delimiter("【"));
    assert!(rs.is_opening_delimiter("«"));
    assert!(rs.is_opening_delimiter("“"));
    assert!(rs.is_opening_delimiter("⟦"));
}

#[test]
fn test_is_closing_delimiter_unicode() {
    let rs = lang_profile("rs").unwrap();
    assert!(rs.is_closing_delimiter(")"));
    assert!(rs.is_closing_delimiter("}"));
    assert!(rs.is_closing_delimiter("]"));
    assert!(rs.is_closing_delimiter(";"));

    // Unicode closing delimiters & statement terminators
    assert!(rs.is_closing_delimiter("）"));
    assert!(rs.is_closing_delimiter("】"));
    assert!(rs.is_closing_delimiter("»"));
    assert!(rs.is_closing_delimiter("”"));
    assert!(rs.is_closing_delimiter("⟧"));
    assert!(rs.is_closing_delimiter("；"));
    assert!(rs.is_statement_terminator("；"));

    // Multi-scalar / combining-mark / empty edge cases for single-grapheme
    // matching
    assert!(!rs.is_opening_delimiter(""));
    assert!(!rs.is_closing_delimiter(""));
    assert!(!rs.is_opening_delimiter("(foo"));
    assert!(!rs.is_closing_delimiter(";foo"));
    assert!(!rs.is_statement_terminator(";foo"));
    assert!(rs.is_opening_delimiter("(\u{0301}"));
    assert!(!rs.is_opening_delimiter("(\u{0301}x"));
    assert!(rs.is_opening_delimiter("（\u{0301}"));
    assert!(!rs.is_opening_delimiter("（x"));
    assert!(rs.is_closing_delimiter("）\u{0301}"));
    assert!(!rs.is_closing_delimiter("）x"));
    assert!(rs.is_statement_terminator("；\u{0301}"));
    assert!(!rs.is_statement_terminator("；x"));
}

#[test]
fn test_sorted_keyword_slice_fast_reject_boundaries() {
    let rs = lang_profile("rs").unwrap();
    let md = lang_profile("md").unwrap();

    // Empty slices (Rust has empty `literals`; Markdown has empty `keywords`).
    assert!(!rs.is_literal("true"));
    assert!(!md.is_keyword("fn"));

    // Empty word, below-first byte, above-last byte, and in-range hit/miss.
    assert!(!rs.is_keyword(""));
    assert!(!rs.is_keyword("("));
    assert!(!rs.is_keyword("Alpha"));
    assert!(!rs.is_keyword("~"));
    assert!(!rs.is_keyword("zzz"));
    assert!(rs.is_keyword("Self"));
    assert!(rs.is_keyword("fn"));
    assert!(!rs.is_keyword("fn_custom"));
}

#[test]
fn per_language_operator_valence_and_leading_continuation() {
    let rs = lang_profile("rs").unwrap();
    let py = lang_profile("py").unwrap();
    let ts = lang_profile("ts").unwrap();
    let go = lang_profile("go").unwrap();
    let sh = lang_profile("sh").unwrap();
    let json = lang_profile("json").unwrap();
    let yaml = lang_profile("yaml").unwrap();
    let md = lang_profile("md").unwrap();

    // Rust: open assignment/arrows/operators AND struct-field `:` (no `case:`
    // in Rust), but NOT postfix `?`, comparisons (`==`, `!=`, `<=`, `>=`),
    // ranges (`..`), path sep (`::`), comments, strings, or commas/semicolons.
    assert!(rs.has_open_trailing_operator("    let matched ="));
    assert!(rs.has_open_trailing_operator("    let matched = // trailing comment"));
    assert!(rs.has_open_trailing_operator("    Pattern =>"));
    assert!(rs.has_open_trailing_operator("    fn f() ->"));
    assert!(rs.has_open_trailing_operator("    fn f<'a>(x: &'a str) ->"));
    assert!(rs.has_open_trailing_operator("    field_name:"));
    assert!(rs.has_open_trailing_operator("    a &&"));
    assert!(rs.has_open_trailing_operator("    a +"));
    assert!(!rs.has_open_trailing_operator("    foo()?"));
    assert!(!rs.has_open_trailing_operator("    a =="));
    assert!(!rs.has_open_trailing_operator("    a !="));
    assert!(!rs.has_open_trailing_operator("    a <="));
    assert!(!rs.has_open_trailing_operator("    a >="));
    assert!(!rs.has_open_trailing_operator("    a.."));
    assert!(!rs.has_open_trailing_operator("    Foo::"));
    assert!(!rs.has_open_trailing_operator("    let s = \"a = // not comment\";"));
    assert!(!rs.has_open_trailing_operator("    let s = \"escaped \\\" =\""));
    assert!(!rs.has_open_trailing_operator("    let c = '/';"));
    assert!(!rs.has_open_trailing_operator("    let e = '\\'';"));
    assert!(!rs.has_open_trailing_operator("    // comment ending with ="));
    assert!(!rs.has_open_trailing_operator("    foo(a,"));
    assert!(!rs.has_open_trailing_operator("    foo();"));
    assert!(!rs.has_open_trailing_operator("    foo("));
    assert!(!rs.has_open_trailing_operator("   "));

    // Leading continuation operators in Rust: `.` matches method chains but NOT
    // `..` ranges; standalone `{`/`}` and comments do not match.
    assert!(rs.has_leading_continuation_operator("    .round()"));
    assert!(rs.has_leading_continuation_operator("    && bar"));
    assert!(rs.has_leading_continuation_operator("    || baz"));
    assert!(!rs.has_leading_continuation_operator("    ..Default::default()"));
    assert!(!rs.has_leading_continuation_operator("    {"));
    assert!(!rs.has_leading_continuation_operator("    // .comment"));
    assert!(!rs.has_leading_continuation_operator("   "));

    // Python: `:` is a block header, NOT an expression continuation; keyword
    // connectives `and` / `or` and `\` ARE trailing continuations
    // (word-bounded).
    assert!(!py.has_open_trailing_operator("if cond:"));
    assert!(!py.has_open_trailing_operator("def f(x):"));
    assert!(py.has_open_trailing_operator("x ="));
    assert!(py.has_open_trailing_operator("x =  # hash comment"));
    assert!(py.has_open_trailing_operator("if a and"));
    assert!(py.has_open_trailing_operator("total = a + \\"));
    assert!(!py.has_open_trailing_operator("expand"));
    assert!(!py.has_open_trailing_operator("s = 'a # b'"));
    assert!(py.has_leading_continuation_operator("    and b"));

    // TS/JS: ternary `?` and `??`/`?.`/`=>` are open; `:` is not (switch case).
    assert!(ts.has_open_trailing_operator("    const v = cond ?"));
    assert!(ts.has_open_trailing_operator("    const v = a ??"));
    assert!(!ts.has_open_trailing_operator("    case Foo:"));

    // Go: `:=` and `<-` are open; `:` is not (switch case).
    assert!(go.has_open_trailing_operator("    x :="));
    assert!(go.has_open_trailing_operator("    ch <-"));
    assert!(!go.has_open_trailing_operator("    case 1:"));

    // Shell: pipelines & logical connectives.
    assert!(sh.has_open_trailing_operator("    cmd |"));
    assert!(sh.has_open_trailing_operator("    cmd &&"));
    assert!(!sh.has_open_trailing_operator("    VAR=1"));

    // JSON vs YAML vs Markdown: JSON allows `:`; YAML and Markdown opt out.
    assert!(json.has_open_trailing_operator("    \"key\":"));
    assert!(!json.has_open_trailing_operator("    \"key\": \"val\""));
    assert!(!yaml.has_open_trailing_operator("key:"));
    assert!(!md.has_open_trailing_operator("heading:"));
    assert!(!md.has_leading_continuation_operator("    .item"));

    // Audited leading continuation operators across language profiles.
    let c = lang_profile("c").unwrap();
    let cpp = lang_profile("cpp").unwrap();

    assert!(ts.has_leading_continuation_operator("  | NumberLit"));
    assert!(ts.has_leading_continuation_operator("  & ExtraProps"));
    assert!(ts.has_leading_continuation_operator("  ?? fallback"));
    assert!(ts.has_leading_continuation_operator("  ? consequent"));
    assert!(ts.has_leading_continuation_operator("  : alternate"));

    assert!(py.has_leading_continuation_operator("    | str"));
    assert!(py.has_leading_continuation_operator("    & mask"));

    assert!(go.has_leading_continuation_operator("    | flagB"));
    assert!(!go.has_leading_continuation_operator("    &Config{}"));

    assert!(c.has_leading_continuation_operator("    | FLAG_B"));
    assert!(!c.has_leading_continuation_operator("    &addr"));

    assert!(cpp.has_leading_continuation_operator("    | FLAG_B"));
    assert!(cpp.has_leading_continuation_operator("    << value"));
    assert!(!cpp.has_leading_continuation_operator("    &addr"));

    assert!(rs.has_leading_continuation_operator("    | FLAG_B"));
    assert!(!rs.has_leading_continuation_operator("    |x| x + 1"));
    assert!(!rs.has_leading_continuation_operator("    |_| ()"));
    assert!(!rs.has_leading_continuation_operator("    &value"));

    // Niche leading and trailing continuation operators across all profiles.
    assert!(ts.has_leading_continuation_operator("  ^ mask"));
    assert!(!ts.has_leading_continuation_operator("  ** exp"));
    assert!(ts.has_leading_continuation_operator("  << shift"));
    assert!(ts.has_leading_continuation_operator("  % mod"));
    assert!(ts.has_leading_continuation_operator("  instanceof MyClass"));
    assert!(ts.has_open_trailing_operator("    const x = a **"));
    assert!(ts.has_open_trailing_operator("    x **="));
    assert!(ts.has_open_trailing_operator("    x <<"));
    assert!(ts.has_open_trailing_operator("    x >>"));
    assert!(ts.has_open_trailing_operator("    x >>>"));
    assert!(ts.has_open_trailing_operator("    x &="));
    assert!(ts.has_open_trailing_operator("    x |="));
    assert!(ts.has_open_trailing_operator("    x ^="));
    assert!(ts.has_open_trailing_operator("    x <<="));
    assert!(ts.has_open_trailing_operator("    x >>="));
    assert!(ts.has_open_trailing_operator("    x >>>="));
    assert!(ts.has_open_trailing_operator("    if (obj instanceof"));

    assert!(py.has_leading_continuation_operator("    ^ mask"));
    assert!(py.has_leading_continuation_operator("    << shift"));
    assert!(py.has_leading_continuation_operator("    // denom"));
    assert!(py.has_leading_continuation_operator("    % mod"));
    assert!(py.has_leading_continuation_operator("    in items"));
    assert!(py.has_leading_continuation_operator("    not in items"));
    assert!(py.has_leading_continuation_operator("    is None"));
    assert!(!py.has_leading_continuation_operator("    @decorator"));
    assert!(!py.has_leading_continuation_operator("    *args"));
    assert!(!py.has_leading_continuation_operator("    **kwargs"));
    assert!(py.has_open_trailing_operator("    res = mat_a @"));
    assert!(py.has_open_trailing_operator("    mat_a @="));
    assert!(py.has_open_trailing_operator("    if key in"));
    assert!(py.has_open_trailing_operator("    if val is"));

    assert!(go.has_leading_continuation_operator("    &^ clearMask"));
    assert!(go.has_leading_continuation_operator("    << shift"));
    assert!(go.has_leading_continuation_operator("    % mod"));
    assert!(!go.has_leading_continuation_operator("    ^bitNot"));
    assert!(go.has_open_trailing_operator("    x = a &^"));
    assert!(go.has_open_trailing_operator("    x &^="));

    assert!(c.has_leading_continuation_operator("    ^ mask"));
    assert!(c.has_leading_continuation_operator("    << shift"));
    assert!(c.has_leading_continuation_operator("    % mod"));
    assert!(c.has_open_trailing_operator("#define FOO(x) \\"));

    assert!(cpp.has_leading_continuation_operator("    ^ mask"));
    assert!(cpp.has_leading_continuation_operator("    % mod"));
    assert!(cpp.has_leading_continuation_operator("    .* member"));
    assert!(cpp.has_leading_continuation_operator("    ->* member"));
    assert!(cpp.has_leading_continuation_operator("    and cond"));
    assert!(cpp.has_leading_continuation_operator("    or fallback"));
    assert!(cpp.has_open_trailing_operator("    obj .*"));
    assert!(cpp.has_open_trailing_operator("    ptr ->*"));
    assert!(cpp.has_open_trailing_operator("    if (a and"));
    assert!(cpp.has_open_trailing_operator("    if (a or"));
    assert!(cpp.has_open_trailing_operator("#define BAR(x) \\"));

    assert!(rs.has_leading_continuation_operator("    ^ mask"));
    assert!(rs.has_leading_continuation_operator("    << shift"));
    assert!(rs.has_leading_continuation_operator("    % mod"));

    assert!(sh.has_open_trailing_operator("    cmd |&"));
}
