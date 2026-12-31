//! Unit tests for semantic token classification and line token scanning.

use crate::profile::SGR_BOLD_UNDERLINE;

use super::*;

// The semantic colors, per the TS test's theme codes.
fn color_of(c: TokenColor) -> &'static str {
    match c {
        TokenColor::Keyword => "31",
        TokenColor::Comment => "32",
        TokenColor::String => "33",
        TokenColor::Number => "34",
        TokenColor::Type => "35",
        TokenColor::Function => "36",
        TokenColor::Operator => "37",
        _ => "90",
    }
}

fn has_color(text: &str, profile: Option<&LangProfile>, code: &str, needle: &str) -> bool {
    classify_tokens(text, profile)
        .iter()
        .any(|t| t.text == needle && color_of(t.color) == code)
}

// Plain (`//`, `/*`, `#`) comments are NOT markdown: only inline `` `code` ``
// spans render (accent backticks + Rust-classified inner); no `**bold**`,
// `*italic*`, `~~strike~~`, `[link](url)`. Doc comments (`///`, `//!`) ARE
// markdown — full emphasis. The split lives in
// `for_each_comment_with_backticks`.
fn colors_of<'a>(text: &'a str, profile: Option<&LangProfile>) -> Vec<(TokenColor, &'a str)> {
    classify_tokens(text, profile)
        .into_iter()
        .map(|t| (t.color, t.text))
        .collect()
}

#[test]
fn test_lazy_header_detection_preserves_markdown_and_doc_comment_tables() {
    let md = lang_profile("md");
    let md_hdr = classify_line_with_next("| Col A | Col B |", Some("| --- | --- |"), md, None);
    let md_body = classify_line_with_next("| Col A | Col B |", Some("| 1 | 2 |"), md, None);
    assert_ne!(
        md_hdr, md_body,
        "markdown table header should differ from body row"
    );

    let rs = lang_profile("rs");
    let doc_hdr =
        classify_line_with_next("/// | Col A | Col B |", Some("/// | --- | --- |"), rs, None);
    let doc_body =
        classify_line_with_next("/// | Col A | Col B |", Some("/// | 1 | 2 |"), rs, None);
    assert_ne!(
        doc_hdr, doc_body,
        "doc-comment table header should still detect alignment row lazily"
    );

    let code_a = classify_line_with_next("let x = a | b;", Some("| --- | --- |"), rs, None);
    let code_b = classify_line_with_next("let x = a | b;", None, rs, None);
    assert_eq!(code_a, code_b, "non-comment code must ignore next_line");
}

#[test]
fn syntax_classification() {
    let rust = lang_profile("rs").unwrap();
    let rs = Some(rust);
    assert!(has_color("fn main() {", rs, "31", "fn"), "fn keyword");
    assert!(
        has_color("let mut x = 42;", rs, "31", "let")
            && has_color("let mut x = 42;", rs, "31", "mut"),
        "let/mut keywords"
    );
    assert!(
        has_color("// a comment", rs, "32", "// a comment"),
        "line comment"
    );
    assert!(has_color("let s = \"hi\";", rs, "33", "\"hi\""), "string");
    assert!(has_color("x = 0x1F;", rs, "34", "0x1F"), "hex number");
    assert!(has_color("Foo::new()", rs, "35", "Foo"), "capitalized type");
    assert!(has_color("call_it()", rs, "36", "call_it"), "function call");
    assert!(has_color("plain", rs, "90", "plain"), "plain identifier");
    // A comment after code keeps the rest tokenized.
    let mixed = classify_tokens("fn f() { // note", rs);
    assert!(
        mixed
            .iter()
            .any(|t| t.color == TokenColor::Comment && t.text == "// note"),
        "comment after code"
    );
    assert!(
        mixed
            .iter()
            .any(|t| t.color == TokenColor::Keyword && t.text == "fn"),
        "fn still a keyword"
    );
    // Hash comments only for hashComment languages (python vs rust attrs).
    let py = lang_profile("py").unwrap();
    let py_tokens = classify_tokens("# derive", Some(py));
    assert!(
        py_tokens.iter().any(|t| t.color == TokenColor::Comment),
        "py hash comment"
    );
    let rust_attr = classify_tokens("#[derive]", rs);
    assert!(
        !rust_attr.iter().any(|t| t.color == TokenColor::Comment),
        "rust # is not a comment"
    );
    // Unknown language → plain text.
    let plain = classify_tokens("anything", None);
    assert_eq!(plain.len(), 1);
    assert_eq!(plain[0].color, TokenColor::Default);
    assert_eq!(plain[0].text, "anything");

    // Backticks inside doc comments get accent backticks + Rust syntax tokens.
    let doc_bt = classify_tokens("/// Uses `VFS::resolve` to read.", rs);
    assert!(
        doc_bt
            .iter()
            .any(|t| t.color == TokenColor::Comment && t.text.contains("Uses"))
    );

    assert!(
        doc_bt
            .iter()
            .any(|t| t.color == TokenColor::Delimiter && t.text == "`")
    );
    assert!(
        doc_bt
            .iter()
            .any(|t| t.color == TokenColor::Type && t.text == "VFS")
    );
    assert!(
        doc_bt
            .iter()
            .any(|t| t.color == TokenColor::Punctuation && t.text == ":")
    );
    assert!(
        doc_bt
            .iter()
            .any(|t| t.color == TokenColor::Comment && t.text == " to read.")
    );
}

#[test]
fn test_builtin_type_and_operator_keyword_classification() {
    let rs = lang_profile("rs");
    let tokens = classify_tokens("let x = 1.0 as f64;", rs);
    assert!(
        tokens
            .iter()
            .any(|t| t.color == TokenColor::Type && t.text == "f64"),
        "f64 should classify as TokenColor::Type: {tokens:?}"
    );
    assert!(
        tokens
            .iter()
            .any(|t| t.color == TokenColor::Keyword && t.text == "as"),
        "as should classify as TokenColor::Keyword: {tokens:?}"
    );

    let ts = lang_profile("ts");
    let ts_tokens = classify_tokens("let val: number = 5;", ts);
    assert!(
        ts_tokens
            .iter()
            .any(|t| t.color == TokenColor::Type && t.text == "number"),
        "TS number should classify as TokenColor::Type: {ts_tokens:?}"
    );

    let c = lang_profile("c");
    let c_tokens = classify_tokens("int x = 5;", c);
    assert!(
        c_tokens
            .iter()
            .any(|t| t.color == TokenColor::Type && t.text == "int"),
        "C int should classify as TokenColor::Type: {c_tokens:?}"
    );
}

#[test]
fn plain_comment_backtick_renders_as_rust_no_markdown() {
    let rs = lang_profile("rs").unwrap();
    // A `//` comment: the `` `if`/`k` `` backtick spans render as accent +
    // Rust-classified, but the surrounding text (and the `**not bold**`,
    // `*not italic*`, `[not link](url)`) stays comment-colored — no emphasis.
    let toks = colors_of(
        "// keep its `if`/`k`/`floor {` fragments; **not bold** *not italic* [not link](u)",
        Some(rs),
    );
    // backtick delimiters are dlm
    assert!(
        toks.iter()
            .any(|&(c, t)| c == TokenColor::Delimiter && t == "`"),
        "backticks delimiter"
    );
    // inner `if` / `k` classify as Rust keyword (kwd), not comment
    assert!(
        toks.iter()
            .any(|&(c, t)| c == TokenColor::Keyword && t == "if"),
        "`if` inside backticks renders as a Rust keyword"
    );
    // the `**not bold**` text outside backticks stays com — no bld
    assert!(
        toks.iter()
            .any(|&(c, t)| c == TokenColor::Comment && t.contains("**not bold**")),
        "`**bold**` in a plain comment (outside backticks) stays comment-colored"
    );
    // `[not link](u)` outside backticks stays com — no url
    assert!(
        toks.iter()
            .any(|&(c, t)| c == TokenColor::Comment && t.contains("[not link]")),
        "`[link](url)` in a plain comment stays comment-colored"
    );
    // no bld / ita / stk / lnk / url tokens at all
    assert!(
        toks.iter().all(|&(c, _)| !matches!(
            c,
            TokenColor::Bold
                | TokenColor::Italic
                | TokenColor::Strike
                | TokenColor::Link
                | TokenColor::Url
        )),
        "no markdown emphasis tokens in a plain comment"
    );
}

#[test]
fn doc_comment_full_markdown_renders() {
    let rs = lang_profile("rs").unwrap();
    // A `///` doc comment: `**bold**` renders as dlm `**` + bld body,
    // and `` `code` `` renders as dlm backticks + Rust inner.
    let toks = colors_of("/// **bold** and `code`", Some(rs));
    assert!(
        toks.iter()
            .any(|&(c, t)| c == TokenColor::Bold && t == "bold"),
        "doc bold renders"
    );
    assert!(
        toks.iter()
            .any(|&(c, t)| c == TokenColor::Delimiter && t == "`"),
        "doc backticks delimiter"
    );
    assert!(
        toks.iter()
            .any(|&(c, t)| c == TokenColor::Keyword || t == "code"),
        "doc inner code classified"
    );
}

#[test]
fn test_doc_comment_table() {
    let rs = lang_profile("rs").unwrap();
    let toks = classify_line("/// | Col A | Col B |", Some(rs), None);
    assert!(
        toks.iter()
            .any(|t| t.color == TokenColor::TableBorder && t.text.contains('|')),
        "pipes in doc comment table must be table borders"
    );
    let align_toks = classify_line("/// |---|---|", Some(rs), None);
    assert!(
        align_toks
            .iter()
            .any(|t| t.color == TokenColor::TableBorder && t.text.contains('|')),
        "pipes in doc comment alignment row must be table borders"
    );
    assert!(
        align_toks
            .iter()
            .all(|t| t.color == TokenColor::TableBorder || t.color == TokenColor::Comment),
        "alignment row must only contain table_border or comment prefix tokens"
    );
}

#[test]
fn test_doc_comment_table_with_header_and_body() {
    let rs = lang_profile("rs").unwrap();
    let header = "/// | Col A | Col B |";
    let align = "/// |---|---|";
    let body = "/// | 1 | 2 |";

    let h_toks = classify_line_with_next(header, Some(align), Some(rs), None);
    assert!(
        h_toks
            .iter()
            .any(|t| t.color == TokenColor::TableBorder && t.text.contains('|')),
        "header pipes must be table borders"
    );
    assert!(
        h_toks.iter().any(|t| t.color == TokenColor::TableHeader
            && t.sgr == Some(SGR_BOLD_UNDERLINE)
            && t.text.contains("Col A")),
        "header cells must be table_header with bold+underline"
    );

    let a_toks = classify_line_with_next(align, Some(body), Some(rs), None);
    assert!(
        a_toks
            .iter()
            .all(|t| t.color == TokenColor::TableBorder || t.color == TokenColor::Comment),
        "alignment row must be table borders"
    );

    let b_toks = classify_line_with_next(body, None, Some(rs), None);
    assert!(
        b_toks
            .iter()
            .any(|t| t.color == TokenColor::TableBorder && t.text.contains('|')),
        "body pipes must be table borders"
    );
    assert!(
        b_toks
            .iter()
            .any(|t| t.color == TokenColor::Comment && t.text.contains('1')),
        "body cells must be com"
    );
}

#[test]
fn plain_comment_without_backtick_is_uniform_comment() {
    let rs = lang_profile("rs").unwrap();
    // No backtick, no markdown triggers → the whole line is one com
    // token.
    let toks = colors_of(
        "// a plain comment with **stars** and *italics* but no backticks",
        Some(rs),
    );
    assert_eq!(toks.len(), 1, "one token");
    assert_eq!(toks[0].0, TokenColor::Comment);
}

#[test]
fn test_rust_lifetimes_and_char_literals() {
    let rs = lang_profile("rs").unwrap();

    // 1. Rust lifetimes must NOT parse as string or char literal!
    // The `'` should be operator/dlm and `a` should be identifier.
    let toks = colors_of("&'a str", Some(rs));
    assert!(
        toks.iter()
            .all(|&(c, _)| c != TokenColor::String && c != TokenColor::CharLiteral),
        "lifetime &'a must not parse as string or char literal: got {toks:?}"
    );
    assert!(
        toks.iter()
            .any(|&(c, t)| c == TokenColor::Default && t == "a"),
        "lifetime identifier 'a' should be classified as identifier/default: got {toks:?}"
    );

    let toks_static = colors_of("&'static str", Some(rs));
    assert!(
        toks_static
            .iter()
            .all(|&(c, _)| c != TokenColor::String && c != TokenColor::CharLiteral),
        "lifetime &'static must not parse as string or char literal: got {toks_static:?}"
    );
    assert!(
        toks_static
            .iter()
            .any(|&(c, t)| c == TokenColor::Keyword && t == "static"),
        "lifetime 'static' should classify 'static' as keyword: got {toks_static:?}"
    );

    // 2. Valid Rust char literals
    for valid in &[
        "'a'",
        r"'\''",
        r"'\\'",
        r"'\n'",
        r"'\t'",
        r"'\0'",
        r"'\x7f'",
        r"'\u{1F980}'",
        "'🦀'",
    ] {
        let toks_char = colors_of(valid, Some(rs));
        assert_eq!(
            toks_char,
            vec![(TokenColor::CharLiteral, *valid)],
            "char literal {valid} should parse as TokenColor::CharLiteral"
        );
    }

    // 3. Invalid Rust char literals: multi-char strings or invalid escapes
    for invalid in &["'abc'", "''", r"'\x80'", r"'\u{110000}'"] {
        let toks_inv = colors_of(invalid, Some(rs));
        assert!(
            toks_inv
                .iter()
                .all(|&(c, _)| c != TokenColor::CharLiteral && c != TokenColor::String),
            "invalid char literal {invalid} should not parse as TokenColor::CharLiteral or String: got {toks_inv:?}"
        );
    }

    // 4. Languages with single-quote strings (e.g. Python, JS) must still parse
    //    'abc' as String
    let py = lang_profile("py").unwrap();
    let toks_py = colors_of("'hello'", Some(py));
    assert_eq!(
        toks_py,
        vec![(TokenColor::String, "'hello'")],
        "python single-quoted string should remain TokenColor::String"
    );

    // 5. C-family char literals (e.g. octal \177, \xFF)
    let c = lang_profile("c").unwrap();
    let toks_c = colors_of(r"'\xFF'", Some(c));
    assert_eq!(toks_c, vec![(TokenColor::CharLiteral, r"'\xFF'")]);
    let toks_c_inv = colors_of("'hello'", Some(c));
    assert!(
        toks_c_inv
            .iter()
            .all(|&(col, _)| col != TokenColor::CharLiteral && col != TokenColor::String),
        "multi-char 'hello' in C should not parse as CharLiteral or String"
    );

    // 6. Go rune literals
    let go = lang_profile("go").unwrap();
    let toks_go = colors_of(r"'\u0041'", Some(go));
    assert_eq!(toks_go, vec![(TokenColor::CharLiteral, r"'\u0041'")]);

    // 7. JSON does not support single quotes at all
    let json = lang_profile("json").unwrap();
    let toks_json = colors_of("'hello'", Some(json));
    assert!(
        toks_json
            .iter()
            .all(|&(col, _)| col != TokenColor::String && col != TokenColor::CharLiteral),
        "JSON should not parse single quotes as String or CharLiteral"
    );
}

#[test]
fn test_operator_vs_punctuation_classification() {
    let rs = lang_profile("rs").unwrap();
    let rs_toks = colors_of(
        "fn f(a: i32) -> bool { a > 0 && b != 1 || c * 2 == 4; }",
        Some(rs),
    );
    for op in ["-", ">", "&", "!", "=", "|", "*"] {
        assert!(
            rs_toks
                .iter()
                .any(|&(c, t)| c == TokenColor::Operator && t == op),
            "Rust `{op}` must classify as Operator: {rs_toks:?}"
        );
    }
    for pnc in ["(", ")", ":", "{", "}", ";"] {
        assert!(
            rs_toks
                .iter()
                .any(|&(c, t)| c == TokenColor::Punctuation && t == pnc),
            "Rust `{pnc}` must classify as Punctuation: {rs_toks:?}"
        );
    }

    // Rust range `..=` tokens are Operator; member `.`, path `:`, and lifetime `'` are Punctuation.
    let range_toks = colors_of("0..=10", Some(rs));
    let dot_eq: Vec<(TokenColor, &str)> = range_toks
        .into_iter()
        .filter(|&(_, t)| t == "." || t == "=")
        .collect();
    assert_eq!(
        dot_eq,
        vec![
            (TokenColor::Operator, "."),
            (TokenColor::Operator, "."),
            (TokenColor::Operator, "="),
        ]
    );

    let member_toks = colors_of("self.foo.bar()", Some(rs));
    assert!(
        member_toks
            .iter()
            .filter(|&&(_, t)| t == ".")
            .all(|&(c, _)| c == TokenColor::Punctuation),
        "single `.` member access must be Punctuation: {member_toks:?}"
    );

    let path_toks = colors_of("Foo::new()", Some(rs));
    assert!(
        path_toks
            .iter()
            .filter(|&&(_, t)| t == ":")
            .all(|&(c, _)| c == TokenColor::Punctuation),
        "`::` path separator must be Punctuation: {path_toks:?}"
    );

    let life_toks = colors_of("&'a str", Some(rs));
    assert!(
        life_toks
            .iter()
            .any(|&(c, t)| c == TokenColor::Operator && t == "&"),
        "`&` in `&'a str` must be Operator: {life_toks:?}"
    );
    assert!(
        life_toks
            .iter()
            .any(|&(c, t)| c == TokenColor::Punctuation && t == "'"),
        "`'` in `&'a str` must be Punctuation: {life_toks:?}"
    );

    // C expressions
    let c = lang_profile("c").unwrap();
    let c_toks = colors_of("*out = c_make(a.re * b.re - a.im * b.im);", Some(c));
    for op in ["*", "=", "-"] {
        assert!(
            c_toks
                .iter()
                .any(|&(col, t)| col == TokenColor::Operator && t == op),
            "C `{op}` must classify as Operator: {c_toks:?}"
        );
    }
    for pnc in ["(", ")", ".", ";"] {
        assert!(
            c_toks
                .iter()
                .any(|&(col, t)| col == TokenColor::Punctuation && t == pnc),
            "C `{pnc}` must classify as Punctuation: {c_toks:?}"
        );
    }

    let c_cond = colors_of("if (denom == 0.0 || !isfinite(denom))", Some(c));
    for op in ["=", "|", "!"] {
        assert!(
            c_cond
                .iter()
                .any(|&(col, t)| col == TokenColor::Operator && t == op),
            "C `{op}` must classify as Operator: {c_cond:?}"
        );
    }

    // Go short declaration `:=`
    let go = lang_profile("go").unwrap();
    let go_toks = colors_of("ok := true && ptr != nil", Some(go));
    for op in [":", "=", "&", "!"] {
        assert!(
            go_toks
                .iter()
                .any(|&(col, t)| col == TokenColor::Operator && t == op),
            "Go `{op}` must classify as Operator: {go_toks:?}"
        );
    }
}

#[test]
fn test_c_preprocessor_directives_as_keywords() {
    let c = lang_profile("c").unwrap();
    for (line, directive) in [
        ("#include <math.h>", "include"),
        ("#define CALCUS_PI 3.14", "define"),
        ("  #  ifndef CALCUS_H", "ifndef"),
        ("#endif", "endif"),
    ] {
        let toks = colors_of(line, Some(c));
        assert!(
            toks.iter()
                .any(|&(col, t)| col == TokenColor::Keyword && t == "#"),
            "`#` in `{line}` must be Keyword: {toks:?}"
        );
        assert!(
            toks.iter()
                .any(|&(col, t)| col == TokenColor::Keyword && t == directive),
            "`{directive}` in `{line}` must be Keyword: {toks:?}"
        );
    }

    // Stringification `#x` inside `#define` is NOT a directive keyword.
    let macro_toks = colors_of("#define STR(x) #x", Some(c));
    let hashes: Vec<TokenColor> = macro_toks
        .iter()
        .filter(|&&(_, t)| t == "#")
        .map(|&(col, _)| col)
        .collect();
    assert_eq!(hashes, vec![TokenColor::Keyword, TokenColor::Punctuation]);

    // Unknown directive falls back to Punctuation + Default.
    let unknown = colors_of("#unknown_directive", Some(c));
    assert_eq!(
        unknown,
        vec![
            (TokenColor::Punctuation, "#"),
            (TokenColor::Default, "unknown_directive"),
        ]
    );

    // Normal C identifiers matching directive names stay Default.
    let vars = colors_of("int line = 0; int error = 1; int include = 2;", Some(c));
    for ident in ["line", "error", "include"] {
        assert!(
            vars.iter()
                .any(|&(col, t)| col == TokenColor::Default && t == ident),
            "C identifier `{ident}` must remain Default: {vars:?}"
        );
    }

    // Rust attribute `#` stays Punctuation.
    let rs = lang_profile("rs").unwrap();
    let attr = colors_of("#[derive(Debug)]", Some(rs));
    for pnc in ["#", "[", "(", ")", "]"] {
        assert!(
            attr.iter()
                .any(|&(col, t)| col == TokenColor::Punctuation && t == pnc),
            "Rust attribute `{pnc}` must be Punctuation: {attr:?}"
        );
    }
}

#[test]
fn test_cpp_vs_c_keyword_classification() {
    let cpp = lang_profile("cpp").unwrap();
    let cpp_kw_line = "namespace class public private explicit using template typename constexpr noexcept auto decltype override final virtual new delete try catch throw static_cast";
    let cpp_kw_toks = colors_of(cpp_kw_line, Some(cpp));
    for kw in cpp_kw_line.split_whitespace() {
        assert!(
            cpp_kw_toks
                .iter()
                .any(|&(col, t)| col == TokenColor::Keyword && t == kw),
            "C++ keyword `{kw}` must classify as Keyword: {cpp_kw_toks:?}"
        );
    }

    let cpp_lit_toks = colors_of("nullptr true false", Some(cpp));
    for lit in ["nullptr", "true", "false"] {
        assert!(
            cpp_lit_toks
                .iter()
                .any(|&(col, t)| col == TokenColor::Literal && t == lit),
            "C++ literal `{lit}` must classify as Literal: {cpp_lit_toks:?}"
        );
    }

    let cpp_type_toks = colors_of("size_t double bool", Some(cpp));
    for ty in ["size_t", "double", "bool"] {
        assert!(
            cpp_type_toks
                .iter()
                .any(|&(col, t)| col == TokenColor::Type && t == ty),
            "C++ type `{ty}` must classify as Type: {cpp_type_toks:?}"
        );
    }

    for (line, directive) in [("#include <vector>", "include"), ("#pragma once", "pragma")] {
        let toks = colors_of(line, Some(cpp));
        assert!(
            toks.iter()
                .any(|&(col, t)| col == TokenColor::Keyword && t == "#")
                && toks
                    .iter()
                    .any(|&(col, t)| col == TokenColor::Keyword && t == directive),
            "C++ directive `{line}` must classify as Keyword: {toks:?}"
        );
    }

    // C++-only words remain plain identifiers under the C profile.
    let c = lang_profile("c").unwrap();
    let c_non_kw = colors_of("namespace class constexpr noexcept template using", Some(c));
    for ident in [
        "namespace",
        "class",
        "constexpr",
        "noexcept",
        "template",
        "using",
    ] {
        assert!(
            c_non_kw
                .iter()
                .any(|&(col, t)| col == TokenColor::Default && t == ident),
            "C++-only word `{ident}` must remain Default in C: {c_non_kw:?}"
        );
    }

    let c_kw = colors_of("struct typedef static const return sizeof", Some(c));
    for kw in ["struct", "typedef", "static", "const", "return", "sizeof"] {
        assert!(
            c_kw.iter()
                .any(|&(col, t)| col == TokenColor::Keyword && t == kw),
            "C keyword `{kw}` must classify as Keyword: {c_kw:?}"
        );
    }
}

#[test]
fn test_attribute_highlighting_across_languages() {
    let cpp = lang_profile("cpp").expect("cpp profile");
    let c = lang_profile("c").expect("c profile");
    let rs = lang_profile("rs").expect("rs profile");
    let py = lang_profile("py").expect("py profile");
    let ts = lang_profile("ts").expect("ts profile");
    let java = lang_profile("java").expect("java profile");
    let go = lang_profile("go").expect("go profile");

    // C++ `[[...]]` attributes (including namespaced, multi, and message arg).
    assert!(
        colors_of("[[nodiscard]] int f();", Some(cpp))
            .contains(&(TokenColor::Attribute, "nodiscard"))
    );
    let cpp_ns = colors_of("[[gnu::always_inline]]", Some(cpp));
    assert!(cpp_ns.contains(&(TokenColor::Attribute, "gnu")));
    assert!(cpp_ns.contains(&(TokenColor::Attribute, "always_inline")));
    let cpp_msg = colors_of(r#"[[nodiscard("reason")]]"#, Some(cpp));
    assert!(cpp_msg.contains(&(TokenColor::Attribute, "nodiscard")));
    assert!(cpp_msg.contains(&(TokenColor::String, r#""reason""#)));
    let cpp_multi = colors_of("[[maybe_unused, nodiscard]]", Some(cpp));
    assert!(cpp_multi.contains(&(TokenColor::Attribute, "maybe_unused")));
    assert!(cpp_multi.contains(&(TokenColor::Attribute, "nodiscard")));
    // Negative: C++ lambda inside subscript `a[[](){ return 0; }()]` must NOT highlight as Attribute.
    assert!(
        !colors_of("a[[](){ return 0; }()]", Some(cpp))
            .iter()
            .any(|&(col, _)| col == TokenColor::Attribute)
    );

    // GNU `__attribute__((...))` in C/C++.
    let gnu_unused = colors_of("__attribute__((unused)) int x;", Some(c));
    assert!(gnu_unused.contains(&(TokenColor::Attribute, "__attribute__")));
    assert!(gnu_unused.contains(&(TokenColor::Attribute, "unused")));
    let gnu_fmt = colors_of("__attribute__((format(printf, 1, 2)))", Some(cpp));
    assert!(gnu_fmt.contains(&(TokenColor::Attribute, "__attribute__")));
    assert!(gnu_fmt.contains(&(TokenColor::Attribute, "format")));
    assert!(gnu_fmt.contains(&(TokenColor::Default, "printf")));
    assert!(gnu_fmt.contains(&(TokenColor::Number, "1")));

    // Rust `#[...]` and `#![...]` attributes.
    assert!(colors_of("#[test]", Some(rs)).contains(&(TokenColor::Attribute, "test")));
    assert!(colors_of("#[inline]", Some(rs)).contains(&(TokenColor::Attribute, "inline")));
    assert!(colors_of("#[must_use]", Some(rs)).contains(&(TokenColor::Attribute, "must_use")));
    let rs_inner = colors_of("#![allow(dead_code)]", Some(rs));
    assert!(rs_inner.contains(&(TokenColor::Attribute, "allow")));
    assert!(rs_inner.contains(&(TokenColor::Default, "dead_code")));
    let rs_derive = colors_of("#[derive(Debug, Clone)]", Some(rs));
    assert!(rs_derive.contains(&(TokenColor::Attribute, "derive")));
    assert!(rs_derive.contains(&(TokenColor::Type, "Debug")));
    let rs_path = colors_of("#[tokio::main]", Some(rs));
    assert!(rs_path.contains(&(TokenColor::Attribute, "tokio")));
    assert!(rs_path.contains(&(TokenColor::Attribute, "main")));
    let rs_doc = colors_of(r#"#[doc = "hi"]"#, Some(rs));
    assert!(rs_doc.contains(&(TokenColor::Attribute, "doc")));
    assert!(rs_doc.contains(&(TokenColor::Operator, "=")));
    assert!(rs_doc.contains(&(TokenColor::String, r#""hi""#)));
    // Raw string containing `#[test]` must remain a String.
    let rs_raw = colors_of(r##"let s = r"#[test]";"##, Some(rs));
    assert!(!rs_raw.iter().any(|&(col, _)| col == TokenColor::Attribute));
    assert!(rs_raw.contains(&(TokenColor::String, r##"r"#[test]""##)));

    // Python / TypeScript / Java `@decorator` annotations.
    let py_prop = colors_of("    @property", Some(py));
    assert!(py_prop.contains(&(TokenColor::Attribute, "@")));
    assert!(py_prop.contains(&(TokenColor::Attribute, "property")));
    let py_dotted = colors_of(r#"@pytest.mark.parametrize("x", [1])"#, Some(py));
    assert!(py_dotted.contains(&(TokenColor::Attribute, "@")));
    assert!(py_dotted.contains(&(TokenColor::Attribute, "pytest")));
    assert!(py_dotted.contains(&(TokenColor::Punctuation, ".")));
    assert!(py_dotted.contains(&(TokenColor::Attribute, "mark")));
    assert!(py_dotted.contains(&(TokenColor::Attribute, "parametrize")));
    assert!(py_dotted.contains(&(TokenColor::String, r#""x""#)));
    // Negative: Python matrix multiplication `res = a @ b` must NOT highlight as Attribute.
    assert!(
        !colors_of("res = a @ b", Some(py))
            .iter()
            .any(|&(col, _)| col == TokenColor::Attribute)
    );
    let ts_dec = colors_of("@Component({})", Some(ts));
    assert!(ts_dec.contains(&(TokenColor::Attribute, "@")));
    assert!(ts_dec.contains(&(TokenColor::Attribute, "Component")));
    let java_ann = colors_of("    @Override", Some(java));
    assert!(java_ann.contains(&(TokenColor::Attribute, "@")));
    assert!(java_ann.contains(&(TokenColor::Attribute, "Override")));

    // Go `//go:<directive>` compiler directives.
    let go_build = colors_of("//go:build linux && amd64", Some(go));
    assert!(go_build.contains(&(TokenColor::Attribute, "//go:build")));
    assert!(go_build.contains(&(TokenColor::Comment, " linux && amd64")));
    let go_embed = colors_of("//go:embed assets/*", Some(go));
    assert!(go_embed.contains(&(TokenColor::Attribute, "//go:embed")));
    assert!(go_embed.contains(&(TokenColor::Comment, " assets/*")));
    let go_noinline = colors_of("//go:noinline", Some(go));
    assert_eq!(go_noinline, vec![(TokenColor::Attribute, "//go:noinline")]);
    // Negative: normal Go comment starting with `// go:` stays Comment.
    assert_eq!(
        colors_of("// go: not a directive", Some(go)),
        vec![(TokenColor::Comment, "// go: not a directive")]
    );
}
