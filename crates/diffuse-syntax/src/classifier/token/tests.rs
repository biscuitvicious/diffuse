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
    // Raw strings containing `#[test]` must remain a single String token.
    for raw in [r##"let s = r"#[test]";"##, r###"let s = r#"#[test]"#;"###] {
        let rs_raw = colors_of(raw, Some(rs));
        assert!(
            !rs_raw.iter().any(|&(col, _)| col == TokenColor::Attribute),
            "raw string must not trigger attribute highlighting: {rs_raw:?}"
        );
        let expected_lit = raw
            .strip_prefix("let s = ")
            .unwrap()
            .strip_suffix(';')
            .unwrap();
        assert!(
            rs_raw.contains(&(TokenColor::String, expected_lit)),
            "expected whole raw string literal {expected_lit:?}: {rs_raw:?}"
        );
    }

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

#[test]
fn test_rust_raw_hash_strings_and_non_rust_raw_strings() {
    let rs = lang_profile("rs").expect("rs profile");
    let py = lang_profile("py").expect("py profile");

    // Plain Rust raw strings, including literal trailing backslashes.
    for lit in [r#"r"hello""#, r#"r"foo\""#, r#"r"foo\\""#] {
        assert_eq!(
            colors_of(lit, Some(rs)),
            vec![(TokenColor::String, lit)],
            "plain Rust raw string {lit:?}"
        );
    }

    // Hash-delimited Rust raw strings (empty, embedded quotes, adjacent quote
    // before closing `"#`, and nested hash counts).
    for lit in [
        r##"r#"hello "world"!"#"##,
        r###"r##"a "# b"##"###,
        r##"r#"foo""#"##,
        r##"r#""#"##,
    ] {
        assert_eq!(
            colors_of(lit, Some(rs)),
            vec![(TokenColor::String, lit)],
            "hash-delimited Rust raw string {lit:?}"
        );
    }

    // Extra trailing `#` stays separate Punctuation.
    assert_eq!(
        colors_of(r####"r##"x"###"####, Some(rs)),
        vec![
            (TokenColor::String, r###"r##"x"##"###),
            (TokenColor::Punctuation, "#"),
        ]
    );

    // Rust raw strings combined with attributes.
    let rs_attr_str = colors_of(r##"let s = r#"#[test]"#;"##, Some(rs));
    assert!(
        !rs_attr_str
            .iter()
            .any(|&(col, _)| col == TokenColor::Attribute),
        "raw string containing #[test] must not highlight as Attribute: {rs_attr_str:?}"
    );
    assert!(rs_attr_str.contains(&(TokenColor::String, r##"r#"#[test]"#"##)));

    let rs_doc = colors_of(r##"#[doc = r#"hello "world""#]"##, Some(rs));
    assert!(rs_doc.contains(&(TokenColor::Attribute, "doc")));
    assert!(rs_doc.contains(&(TokenColor::Operator, "=")));
    assert!(rs_doc.contains(&(TokenColor::String, r##"r#"hello "world""#"##)));

    // Rust byte and C raw strings.
    for lit in [
        r#"br"bytes\""#,
        r##"br#"bytes "x""#"##,
        r#"cr"cstr\""#,
        r##"cr#"cstr "x""#"##,
    ] {
        assert_eq!(
            colors_of(lit, Some(rs)),
            vec![(TokenColor::String, lit)],
            "byte/C Rust raw string {lit:?}"
        );
    }

    // Unicode fallback path (non-ASCII input line).
    let uni = colors_of(r##"let s = r#"em — dash "quoted""#;"##, Some(rs));
    assert!(
        uni.contains(&(TokenColor::String, r##"r#"em — dash "quoted""#"##)),
        "unicode raw string: {uni:?}"
    );
    let uni_byte = colors_of(r##"let b = br#"ü "x""#;"##, Some(rs));
    assert!(
        uni_byte.contains(&(TokenColor::String, r##"br#"ü "x""#"##)),
        "unicode byte raw string: {uni_byte:?}"
    );

    // Raw string immediately followed by `(` must stay String, not Function.
    let call_shape = colors_of(r###"r##"r#*"##("###, Some(rs));
    assert_eq!(
        call_shape,
        vec![
            (TokenColor::String, r###"r##"r#*"##"###),
            (TokenColor::Punctuation, "("),
        ]
    );

    // Negative cases in Rust.
    for raw_id in ["r#match", "r#type"] {
        assert!(
            !colors_of(raw_id, Some(rs))
                .iter()
                .any(|&(col, _)| col == TokenColor::String),
            "raw identifier {raw_id:?} must not classify as String"
        );
    }
    for ident in ["break", "crate", "br", "cr", "r"] {
        assert!(
            !colors_of(ident, Some(rs))
                .iter()
                .any(|&(col, _)| col == TokenColor::String),
            "identifier/keyword {ident:?} must not classify as String"
        );
    }
    let unterm = colors_of(r##"let s = r#"unterminated "inner""##, Some(rs));
    assert!(
        unterm
            .iter()
            .any(|&(col, t)| col == TokenColor::Default && t == "r")
            && !unterm
                .iter()
                .any(|&(col, t)| col == TokenColor::String && t.starts_with("r#")),
        "unterminated raw string must not classify as a raw String: {unterm:?}"
    );

    // Non-Rust (Python) keeps backslash-escaped quotes and `#` comments.
    assert_eq!(
        colors_of(r#"r"foo\"bar""#, Some(py)),
        vec![(TokenColor::String, r#"r"foo\"bar""#)]
    );
    assert_eq!(
        colors_of(r##"r"foo"#comment"##, Some(py)),
        vec![
            (TokenColor::String, r#"r"foo""#),
            (TokenColor::Comment, "#comment"),
        ]
    );
    assert_eq!(
        colors_of(r##"r#"foo"#"##, Some(py)),
        vec![
            (TokenColor::Default, "r"),
            (TokenColor::Comment, r##"#"foo"#"##),
        ]
    );
}

#[test]
fn test_makefile_syntax_classification() {
    let mk = lang_profile("mk").expect("makefile profile");

    // Comments.
    assert_eq!(
        colors_of("# build config", Some(mk)),
        vec![(TokenColor::Comment, "# build config")]
    );

    // Directives and keywords.
    for (line, kw) in [
        ("include rules.mk", "include"),
        ("-include deps.mk", "include"),
        ("sinclude opt.mk", "sinclude"),
        ("ifeq ($(OS),Windows_NT)", "ifeq"),
        ("ifneq ($(A),$(B))", "ifneq"),
        ("ifdef DEBUG", "ifdef"),
        ("ifndef RELEASE", "ifndef"),
        ("else", "else"),
        ("endif", "endif"),
        ("define FOO", "define"),
        ("endef", "endef"),
        ("export BAR", "export"),
        ("override CC = gcc", "override"),
        ("private X = 1", "private"),
        ("undefine FOO", "undefine"),
        ("unexport BAR", "unexport"),
        ("vpath %.c src", "vpath"),
    ] {
        let toks = colors_of(line, Some(mk));
        assert!(
            toks.contains(&(TokenColor::Keyword, kw)),
            "expected keyword {kw:?} in {line:?}: {toks:?}"
        );
    }

    // Variable assignments.
    for (line, lhs, op) in [
        ("CC ?= cc", "CC", "?"),
        ("LDLIBS := -lm", "LDLIBS", ":"),
        ("FOO ::= bar", "FOO", ":"),
        ("CFLAGS += -Wall", "CFLAGS", "+"),
        ("VER != uname", "VER", "!"),
        ("SIMPLE = a:b", "SIMPLE", "="),
        ("export BAR := 1", "BAR", ":"),
    ] {
        let toks = colors_of(line, Some(mk));
        assert!(
            toks.contains(&(TokenColor::Type, lhs)),
            "expected LHS var {lhs:?} as Type in {line:?}: {toks:?}"
        );
        assert!(
            toks.contains(&(TokenColor::Operator, op)),
            "expected assignment op {op:?} as Operator in {line:?}: {toks:?}"
        );
        assert!(
            toks.contains(&(TokenColor::Operator, "=")),
            "expected `=` as Operator in {line:?}: {toks:?}"
        );
    }
    let exp_toks = colors_of("export BAR := 1", Some(mk));
    assert!(exp_toks.contains(&(TokenColor::Keyword, "export")));
    let ovr_toks = colors_of("override CC = gcc", Some(mk));
    assert!(ovr_toks.contains(&(TokenColor::Keyword, "override")));
    let prv_toks = colors_of("private X = 1", Some(mk));
    assert!(prv_toks.contains(&(TokenColor::Keyword, "private")));

    // Special built-in targets.
    for (line, name) in [
        (".PHONY: all test clean", "PHONY"),
        (".DELETE_ON_ERROR:", "DELETE_ON_ERROR"),
        (".ONESHELL:", "ONESHELL"),
    ] {
        let toks = colors_of(line, Some(mk));
        assert!(
            toks.contains(&(TokenColor::Attribute, ".")),
            "expected `.` as Attribute in {line:?}: {toks:?}"
        );
        assert!(
            toks.contains(&(TokenColor::Attribute, name)),
            "expected {name:?} as Attribute in {line:?}: {toks:?}"
        );
        assert!(
            toks.contains(&(TokenColor::Punctuation, ":")),
            "expected `:` as Punctuation in {line:?}: {toks:?}"
        );
    }

    // Rule targets and order-only prerequisite `|`.
    let all_toks = colors_of("all: $(BIN)", Some(mk));
    assert!(all_toks.contains(&(TokenColor::Function, "all")));
    assert!(all_toks.contains(&(TokenColor::Type, "BIN")));

    let clean_toks = colors_of("clean:", Some(mk));
    assert!(clean_toks.contains(&(TokenColor::Function, "clean")));
    assert!(clean_toks.contains(&(TokenColor::Punctuation, ":")));

    let pat_toks = colors_of("$(OBJ_DIR)/%.o: $(SRC_DIR)/%.c | $(OBJ_DIR)", Some(mk));
    assert!(pat_toks.contains(&(TokenColor::Type, "OBJ_DIR")));
    assert!(pat_toks.contains(&(TokenColor::Type, "SRC_DIR")));
    assert!(pat_toks.contains(&(TokenColor::Operator, "|")));

    // Variable and automatic variable references, plus escaped `$$`.
    for (line, expected_var) in [
        ("$(BUILD_DIR)", "BUILD_DIR"),
        ("${CC}", "CC"),
        ("$(@D)", "@"),
        ("$(SRCS:.c=.o)", "SRCS"),
    ] {
        let toks = colors_of(line, Some(mk));
        assert!(
            toks.contains(&(TokenColor::Type, expected_var)),
            "expected var {expected_var:?} as Type in {line:?}: {toks:?}"
        );
    }
    for auto in ["@", "<", "^", "*", "?", "+", "|"] {
        let s = format!("${auto}");
        let toks = colors_of(&s, Some(mk));
        assert_eq!(
            toks,
            vec![(TokenColor::Type, "$"), (TokenColor::Type, auto)],
            "auto var {s:?}: {toks:?}"
        );
    }
    for escaped in ["$$HOME", "$$@"] {
        let toks = colors_of(escaped, Some(mk));
        assert!(
            !toks.iter().any(|&(c, _)| c == TokenColor::Type),
            "escaped dollar {escaped:?} must not trigger Type: {toks:?}"
        );
        assert_eq!(toks[0], (TokenColor::Punctuation, "$"));
        assert_eq!(toks[1], (TokenColor::Punctuation, "$"));
    }

    // Built-in Make functions vs plain variable with matching name.
    let patsubst_toks = colors_of(
        "$(patsubst $(SRC_DIR)/%.c,$(OBJ_DIR)/%.o,$(LIB_SRCS))",
        Some(mk),
    );
    assert!(patsubst_toks.contains(&(TokenColor::Function, "patsubst")));
    assert!(patsubst_toks.contains(&(TokenColor::Type, "SRC_DIR")));
    assert!(patsubst_toks.contains(&(TokenColor::Type, "OBJ_DIR")));
    assert!(patsubst_toks.contains(&(TokenColor::Type, "LIB_SRCS")));

    let filter_out_toks = colors_of("$(filter-out %.h,$(SRCS))", Some(mk));
    assert!(filter_out_toks.contains(&(TokenColor::Function, "filter")));
    assert!(filter_out_toks.contains(&(TokenColor::Function, "-")));
    assert!(filter_out_toks.contains(&(TokenColor::Function, "out")));
    assert!(filter_out_toks.contains(&(TokenColor::Type, "SRCS")));

    let nested_if = colors_of("$(if $(filter $(A),$(B)),$(C),$(D))", Some(mk));
    assert!(nested_if.contains(&(TokenColor::Function, "if")));
    assert!(nested_if.contains(&(TokenColor::Function, "filter")));
    for v in ["A", "B", "C", "D"] {
        assert!(nested_if.contains(&(TokenColor::Type, v)));
    }

    let shell_toks = colors_of("$(shell uname)", Some(mk));
    assert!(shell_toks.contains(&(TokenColor::Function, "shell")));

    let dir_var = colors_of("$(dir)", Some(mk));
    assert!(
        dir_var.contains(&(TokenColor::Type, "dir")),
        "`$(dir)` without args must classify as variable Type: {dir_var:?}"
    );

    // Computed nested variable name `$($(VAR))`.
    let nested_var = colors_of("$($(VAR))", Some(mk));
    assert!(
        nested_var.contains(&(TokenColor::Type, "VAR")),
        "nested var `$($(VAR))`: {nested_var:?}"
    );

    // Recipe lines.
    let echo_toks = colors_of("\t@echo \"done\"", Some(mk));
    assert!(echo_toks.contains(&(TokenColor::Attribute, "@")));
    assert!(echo_toks.contains(&(TokenColor::String, "\"done\"")));

    let cc_toks = colors_of("\t$(CC) $(CFLAGS) -o $@ $<", Some(mk));
    assert!(cc_toks.contains(&(TokenColor::Type, "CC")));
    assert!(cc_toks.contains(&(TokenColor::Type, "CFLAGS")));
    assert!(cc_toks.contains(&(TokenColor::Type, "@")));
    assert!(cc_toks.contains(&(TokenColor::Type, "<")));

    let cont_toks = colors_of("\t-Wall", Some(mk));
    assert!(
        !cont_toks.iter().any(|&(c, _)| c == TokenColor::Attribute),
        "flag continuation `-Wall` must not highlight `-` as Attribute: {cont_toks:?}"
    );

    // Profile structural queries.
    assert!(mk.is_attribute_line(".PHONY: all test"));
    assert!(mk.is_import_statement("include rules.mk"));
    assert!(mk.is_import_statement("-include deps.mk"));
    assert!(mk.is_import_statement("sinclude opt.mk"));
    assert_eq!(
        mk.fn_decl
            .as_ref()
            .and_then(|re| re.captures("all: $(BIN)"))
            .and_then(|c| c.get(1))
            .map(|m| m.as_str()),
        Some("all")
    );
    assert!(mk.has_open_trailing_operator("LIB_SRCS := \\"));
}

#[test]
fn test_python_match_case_and_prefixed_strings() {
    let py = lang_profile("py").expect("python profile");
    let rs = lang_profile("rs").expect("rust profile");

    // Python 3.10+ soft keywords `match` / `case`.
    let m_toks = colors_of("    match expr:", Some(py));
    assert!(m_toks.contains(&(TokenColor::Keyword, "match")));
    let c_toks = colors_of("        case NumberLit(value=value):", Some(py));
    assert!(c_toks.contains(&(TokenColor::Keyword, "case")));

    // 1-char and 2-char prefixed strings (both quotes, mixed case, empty).
    for lit in [
        r#"f"error: {exc}""#,
        r#"f'{"expr":{x}}'"#,
        r#"F"hi""#,
        r#"b"bytes""#,
        r#"b'bytes'"#,
        r#"r'raw\n'"#,
        r#"R"raw""#,
        r#"u"uni""#,
        r#"u'uni'"#,
        r#"f"""#,
        r#"f''"#,
        r#"rf"raw {x}""#,
        r#"fr'raw {x}'"#,
        r#"rb"raw bytes""#,
        r#"br'raw bytes'"#,
        r#"RF"hi""#,
        r#"Br'hi'"#,
    ] {
        assert_eq!(
            colors_of(lit, Some(py)),
            vec![(TokenColor::String, lit)],
            "prefixed Python string {lit:?}"
        );
    }

    // Single-line triple-quoted strings (with and without prefix).
    for lit in [
        r#""""say "hi" """"#,
        r#"'''it's ok'''"#,
        r#"f"""hello "world" {x}""""#,
        r#"r'''raw 'x' '''"#,
    ] {
        assert_eq!(
            colors_of(lit, Some(py)),
            vec![(TokenColor::String, lit)],
            "triple-quoted Python string {lit:?}"
        );
    }

    // Unicode fallback path.
    let uni_f = colors_of(r#"msg = f"café: {x}""#, Some(py));
    assert!(
        uni_f.contains(&(TokenColor::String, r#"f"café: {x}""#)),
        "unicode f-string: {uni_f:?}"
    );
    let uni_rf = colors_of(r#"raw = rf'naïve {y}'"#, Some(py));
    assert!(
        uni_rf.contains(&(TokenColor::String, r#"rf'naïve {y}'"#)),
        "unicode rf-string: {uni_rf:?}"
    );
    let uni_doc = colors_of(r#"doc = """em — "dash" """"#, Some(py));
    assert!(
        uni_doc.contains(&(TokenColor::String, r#""""em — "dash" """"#)),
        "unicode triple-quoted string: {uni_doc:?}"
    );

    // Negative cases: normal identifiers, unterminated prefix, non-Python.
    for ident in ["for", "from", "break", "return", "false", "bin", "rf_val"] {
        assert!(
            !colors_of(ident, Some(py))
                .iter()
                .any(|&(col, _)| col == TokenColor::String),
            "identifier {ident:?} must not classify as String"
        );
    }
    let unterm = colors_of(r#"f"unterminated"#, Some(py));
    assert!(
        unterm.contains(&(TokenColor::Default, "f")),
        "unterminated f-string must not classify `f` as String: {unterm:?}"
    );
    let rs_f = colors_of(r#"f"hi""#, Some(rs));
    assert!(
        rs_f.contains(&(TokenColor::Default, "f"))
            && rs_f.contains(&(TokenColor::String, r#""hi""#)),
        "Rust must not merge Python string prefix `f`: {rs_f:?}"
    );

    // PEP 695 context-aware `type` soft keyword.
    for alias in [
        "type Expr = NumberLit | ImagLit",
        "    type Point[T] = tuple[T, T]",
        "type MultiLine[",
    ] {
        let toks = colors_of(alias, Some(py));
        assert!(
            toks.contains(&(TokenColor::Keyword, "type")),
            "expected `type` as Keyword in {alias:?}: {toks:?}"
        );
    }
    for (expr, expected) in [
        ("type(x)", TokenColor::Function),
        ("type = 1", TokenColor::Default),
        ("x: type[int]", TokenColor::Default),
        ("isinstance(x, type)", TokenColor::Default),
        ("type is int", TokenColor::Default),
    ] {
        let toks = colors_of(expr, Some(py));
        assert!(
            toks.contains(&(expected, "type")),
            "expected `type` as {expected:?} in {expr:?}: {toks:?}"
        );
    }
}

#[test]
fn test_typescript_keywords_classification() {
    let ts = lang_profile("ts").expect("typescript profile");

    for (line, expected_kws) in [
        (
            r#"export type TokenKind = "number" | "eof";"#,
            &["export", "type"][..],
        ),
        (
            r#"import type { Expr } from "./ast.ts";"#,
            &["import", "type", "from"],
        ),
        ("readonly re: number;", &["readonly"]),
        (
            "function f(argv: readonly string[]): void",
            &["function", "readonly"],
        ),
        (
            "abstract class Base implements Foo { protected override run(): void {} }",
            &["abstract", "class", "implements", "protected", "override"],
        ),
        (
            "class Derived { private x = 1; public y = 2; }",
            &["class", "private", "public"],
        ),
        (
            "declare namespace Ns { type Keys<T> = keyof T; type Unwrap<T> = T extends Array<infer U> ? U : T; }",
            &["declare", "namespace", "type", "keyof", "extends", "infer"],
        ),
        (
            "const m = {} satisfies Record<string, number>;",
            &["const", "satisfies"],
        ),
    ] {
        let toks = colors_of(line, Some(ts));
        for &kw in expected_kws {
            assert!(
                toks.contains(&(TokenColor::Keyword, kw)),
                "expected keyword {kw:?} in {line:?}: {toks:?}"
            );
        }
    }

    for kw in ["keyof", "satisfies"] {
        assert!(
            ts.is_operator_keyword(kw),
            "expected {kw:?} in web::OPERATOR_KEYWORDS"
        );
    }
    assert!(
        ts.is_declaration_keyword("namespace"),
        "expected `namespace` in web::DECLARATIONS"
    );
}

#[test]
fn multiline_block_comment_opening_continuation_and_nesting() {
    let js = lang_profile("js").unwrap();
    let rs = lang_profile("rs").unwrap();
    let py = lang_profile("py").unwrap();

    // Unclosed opening `/* ...` (ASCII and Unicode) runs to EOL as Comment.
    assert_eq!(
        colors_of("/* opening note", Some(js)),
        vec![(TokenColor::Comment, "/* opening note")]
    );
    assert_eq!(
        colors_of("/* café — note", Some(js)),
        vec![(TokenColor::Comment, "/* café — note")]
    );

    // Continuation line at plain depth 1: leading whitespace Default, body Comment.
    let cont = classify_line_with_state(
        " * @param {number} x",
        Some(js),
        None,
        BlockCommentState::plain(1),
    );
    assert_eq!(
        cont.iter().map(|t| (t.color, t.text)).collect::<Vec<_>>(),
        vec![
            (TokenColor::Default, " "),
            (TokenColor::Comment, "* @param {number} x"),
        ]
    );

    // Whitespace-only continuation line stays Default.
    let blank = classify_line_with_state("   ", Some(js), None, BlockCommentState::plain(1));
    assert_eq!(
        blank.iter().map(|t| (t.color, t.text)).collect::<Vec<_>>(),
        vec![(TokenColor::Default, "   ")]
    );

    // Inline backtick code inside a continuation line keeps accent delimiters + inner code.
    let bt = classify_line_with_state(
        " * Uses `const` here",
        Some(js),
        None,
        BlockCommentState::plain(1),
    );
    let bt_pairs: Vec<_> = bt.iter().map(|t| (t.color, t.text)).collect();
    assert!(bt_pairs.contains(&(TokenColor::Default, " ")));
    assert!(bt_pairs.contains(&(TokenColor::Comment, "* Uses ")));
    assert!(bt_pairs.contains(&(TokenColor::Delimiter, "`")));
    assert!(bt_pairs.contains(&(TokenColor::Keyword, "const")));
    assert!(bt_pairs.contains(&(TokenColor::Comment, " here")));

    // Mid-line close followed by code.
    let close_code = classify_line_with_state(
        " */ const x = 1;",
        Some(js),
        None,
        BlockCommentState::plain(1),
    );
    let cc_pairs: Vec<_> = close_code.iter().map(|t| (t.color, t.text)).collect();
    assert_eq!(cc_pairs[0], (TokenColor::Default, " "));
    assert_eq!(cc_pairs[1], (TokenColor::Comment, "*/"));
    assert!(cc_pairs.contains(&(TokenColor::Keyword, "const")));
    assert!(cc_pairs.contains(&(TokenColor::Number, "1")));

    // Mid-line close followed by code and another unclosed `/*`.
    let close_reopen = classify_line_with_state(
        " */ const x = 1; /* next",
        Some(js),
        None,
        BlockCommentState::plain(1),
    );
    let cr_pairs: Vec<_> = close_reopen.iter().map(|t| (t.color, t.text)).collect();
    assert_eq!(cr_pairs[1], (TokenColor::Comment, "*/"));
    assert!(cr_pairs.contains(&(TokenColor::Keyword, "const")));
    assert_eq!(
        cr_pairs.last().copied(),
        Some((TokenColor::Comment, "/* next"))
    );

    // Rust nested block comments: single-line and multi-line depth 2 / depth 1.
    let rs_single = colors_of("/* outer /* inner */ still */ let x = 1;", Some(rs));
    assert_eq!(
        rs_single[0],
        (TokenColor::Comment, "/* outer /* inner */ still */")
    );
    assert!(rs_single.contains(&(TokenColor::Keyword, "let")));

    let rs_d2 = classify_line_with_state(
        "still inner */ still outer",
        Some(rs),
        None,
        BlockCommentState::plain(2),
    );
    assert_eq!(
        rs_d2.iter().map(|t| (t.color, t.text)).collect::<Vec<_>>(),
        vec![(TokenColor::Comment, "still inner */ still outer")]
    );

    let rs_d1 =
        classify_line_with_state("*/ let x = 1;", Some(rs), None, BlockCommentState::plain(1));
    let rs_d1_pairs: Vec<_> = rs_d1.iter().map(|t| (t.color, t.text)).collect();
    assert_eq!(rs_d1_pairs[0], (TokenColor::Comment, "*/"));
    assert!(rs_d1_pairs.contains(&(TokenColor::Keyword, "let")));

    // Non-nesting JS block comment closes at the first `*/`.
    let js_non_nested = colors_of("/* outer /* inner */ const x = 1;", Some(js));
    assert_eq!(
        js_non_nested[0],
        (TokenColor::Comment, "/* outer /* inner */")
    );
    assert!(js_non_nested.contains(&(TokenColor::Keyword, "const")));

    // Non-block-comment language ignores `block_comment_state.depth > 0`.
    let py_toks =
        classify_line_with_state("def foo():", Some(py), None, BlockCommentState::plain(1));
    assert_eq!(
        (py_toks[0].color, py_toks[0].text),
        (TokenColor::Keyword, "def")
    );
}

#[test]
fn doc_block_comment_at_tag_highlighting() {
    let js = lang_profile("js").unwrap();
    let pairs_with_state = |line: &'static str, state: BlockCommentState| {
        classify_line_with_state(line, Some(js), None, state)
            .into_iter()
            .map(|t| (t.color, t.text))
            .collect::<Vec<_>>()
    };

    // Single-line doc blocks.
    assert_eq!(
        colors_of("/** @type {number} */", Some(js)),
        vec![
            (TokenColor::Comment, "/**"),
            (TokenColor::Comment, " "),
            (TokenColor::Attribute, "@type"),
            (TokenColor::Comment, " "),
            (TokenColor::Punctuation, "{"),
            (TokenColor::Type, "number"),
            (TokenColor::Punctuation, "}"),
            (TokenColor::Comment, " */"),
        ]
    );
    assert_eq!(
        colors_of("/** @param {A} a @returns {B} */", Some(js)),
        vec![
            (TokenColor::Comment, "/**"),
            (TokenColor::Comment, " "),
            (TokenColor::Attribute, "@param"),
            (TokenColor::Comment, " "),
            (TokenColor::Punctuation, "{"),
            (TokenColor::Type, "A"),
            (TokenColor::Punctuation, "}"),
            (TokenColor::Comment, " "),
            (TokenColor::Default, "a"),
            (TokenColor::Comment, " "),
            (TokenColor::Attribute, "@returns"),
            (TokenColor::Comment, " "),
            (TokenColor::Punctuation, "{"),
            (TokenColor::Type, "B"),
            (TokenColor::Punctuation, "}"),
            (TokenColor::Comment, " */"),
        ]
    );
    assert_eq!(
        colors_of("/**@deprecated*/", Some(js)),
        vec![
            (TokenColor::Comment, "/**"),
            (TokenColor::Attribute, "@deprecated"),
            (TokenColor::Comment, "*/"),
        ]
    );

    // Nested braces and quotes inside `{Type}`, plus unclosed `{` fallback.
    let nested_ty = colors_of("/** @type {ReadonlyArray<{ kind: string }>} */", Some(js));
    assert!(nested_ty.contains(&(TokenColor::Type, "ReadonlyArray")));
    assert!(nested_ty.contains(&(TokenColor::Type, "string")));
    assert_eq!(
        nested_ty.last().copied(),
        Some((TokenColor::Comment, " */"))
    );

    let import_ty = pairs_with_state(
        " * @param {import(\"./v.js\").Complex} value",
        BlockCommentState::doc(1),
    );
    assert!(import_ty.contains(&(TokenColor::String, "\"./v.js\"")));
    assert!(import_ty.contains(&(TokenColor::Type, "Complex")));
    assert!(import_ty.contains(&(TokenColor::Default, "value")));

    assert_eq!(
        pairs_with_state(" * @param {unclosed", BlockCommentState::doc(1)),
        vec![
            (TokenColor::Default, " "),
            (TokenColor::Comment, "* "),
            (TokenColor::Attribute, "@param"),
            (TokenColor::Comment, " {unclosed"),
        ]
    );

    // Optional `[name]` and `[name=default]` parameters.
    assert_eq!(
        pairs_with_state(
            " * @param {number | null} [col=null]",
            BlockCommentState::doc(1)
        ),
        vec![
            (TokenColor::Default, " "),
            (TokenColor::Comment, "* "),
            (TokenColor::Attribute, "@param"),
            (TokenColor::Comment, " "),
            (TokenColor::Punctuation, "{"),
            (TokenColor::Type, "number"),
            (TokenColor::Default, " "),
            (TokenColor::Operator, "|"),
            (TokenColor::Default, " "),
            (TokenColor::Literal, "null"),
            (TokenColor::Punctuation, "}"),
            (TokenColor::Comment, " "),
            (TokenColor::Punctuation, "["),
            (TokenColor::Default, "col"),
            (TokenColor::Operator, "="),
            (TokenColor::Literal, "null"),
            (TokenColor::Punctuation, "]"),
        ]
    );
    assert_eq!(
        pairs_with_state(
            " * @param {number} [im=0] Imaginary component.",
            BlockCommentState::doc(1),
        ),
        vec![
            (TokenColor::Default, " "),
            (TokenColor::Comment, "* "),
            (TokenColor::Attribute, "@param"),
            (TokenColor::Comment, " "),
            (TokenColor::Punctuation, "{"),
            (TokenColor::Type, "number"),
            (TokenColor::Punctuation, "}"),
            (TokenColor::Comment, " "),
            (TokenColor::Punctuation, "["),
            (TokenColor::Default, "im"),
            (TokenColor::Operator, "="),
            (TokenColor::Number, "0"),
            (TokenColor::Punctuation, "]"),
            (TokenColor::Comment, " Imaginary component."),
        ]
    );
    let opt_name = pairs_with_state(" * @param {string} [name]", BlockCommentState::doc(1));
    assert!(opt_name.contains(&(TokenColor::Punctuation, "[")));
    assert!(opt_name.contains(&(TokenColor::Default, "name")));
    assert!(opt_name.contains(&(TokenColor::Punctuation, "]")));

    let opt_kw = pairs_with_state(
        " * @param {string} [type=\"text\"]",
        BlockCommentState::doc(1),
    );
    assert!(
        opt_kw.contains(&(TokenColor::Default, "type")),
        "keyword-named optional param must stay Default: {opt_kw:?}"
    );
    assert!(opt_kw.contains(&(TokenColor::String, "\"text\"")));

    let opt_call = pairs_with_state(
        " * @param {string[]} [argv=process.argv.slice(2)]",
        BlockCommentState::doc(1),
    );
    assert!(opt_call.contains(&(TokenColor::Default, "argv")));
    assert!(opt_call.contains(&(TokenColor::Function, "slice")));
    assert!(opt_call.contains(&(TokenColor::Number, "2")));

    let opt_obj = pairs_with_state(
        " * @param {{ deg?: boolean }} [options={}]",
        BlockCommentState::doc(1),
    );
    assert!(opt_obj.contains(&(TokenColor::Type, "boolean")));
    assert!(opt_obj.contains(&(TokenColor::Default, "options")));
    assert!(opt_obj.contains(&(TokenColor::Operator, "=")));

    // Prose brackets are not treated as optional parameters.
    assert_eq!(
        pairs_with_state(" * @param [see docs]", BlockCommentState::doc(1)),
        vec![
            (TokenColor::Default, " "),
            (TokenColor::Comment, "* "),
            (TokenColor::Attribute, "@param"),
            (TokenColor::Comment, " [see docs]"),
        ]
    );

    // Bare params: keyword-named, dotted, rest, and untyped JavaDoc.
    let kw_param = pairs_with_state(" * @param {string} from desc", BlockCommentState::doc(1));
    assert!(kw_param.contains(&(TokenColor::Default, "from")));
    assert_eq!(
        kw_param.last().copied(),
        Some((TokenColor::Comment, " desc"))
    );

    let dotted = pairs_with_state(
        " * @param {number} opts.deg desc",
        BlockCommentState::doc(1),
    );
    assert!(dotted.contains(&(TokenColor::Default, "opts")));
    assert!(dotted.contains(&(TokenColor::Punctuation, ".")));
    assert!(dotted.contains(&(TokenColor::Default, "deg")));
    assert_eq!(dotted.last().copied(), Some((TokenColor::Comment, " desc")));

    let rest = pairs_with_state(" * @param {number} ...args", BlockCommentState::doc(1));
    assert!(rest.contains(&(TokenColor::Operator, "...")));
    assert!(rest.contains(&(TokenColor::Default, "args")));

    assert_eq!(
        pairs_with_state(" * @param x desc", BlockCommentState::doc(1)),
        vec![
            (TokenColor::Default, " "),
            (TokenColor::Comment, "* "),
            (TokenColor::Attribute, "@param"),
            (TokenColor::Comment, " "),
            (TokenColor::Default, "x"),
            (TokenColor::Comment, " desc"),
        ]
    );

    // Type-only and plain tags keep trailing prose as Comment.
    assert_eq!(
        pairs_with_state(
            " * @returns {number} Exit status code",
            BlockCommentState::doc(1)
        ),
        vec![
            (TokenColor::Default, " "),
            (TokenColor::Comment, "* "),
            (TokenColor::Attribute, "@returns"),
            (TokenColor::Comment, " "),
            (TokenColor::Punctuation, "{"),
            (TokenColor::Type, "number"),
            (TokenColor::Punctuation, "}"),
            (TokenColor::Comment, " Exit status code"),
        ]
    );
    assert_eq!(
        pairs_with_state(
            " * @file calcus — CLI calculator",
            BlockCommentState::doc(1)
        ),
        vec![
            (TokenColor::Default, " "),
            (TokenColor::Comment, "* "),
            (TokenColor::Attribute, "@file"),
            (TokenColor::Comment, " calcus — CLI calculator"),
        ]
    );

    // Symbol-taking tags: `@extends` and `@typedef`.
    assert_eq!(
        pairs_with_state(" * @extends Error", BlockCommentState::doc(1)),
        vec![
            (TokenColor::Default, " "),
            (TokenColor::Comment, "* "),
            (TokenColor::Attribute, "@extends"),
            (TokenColor::Comment, " "),
            (TokenColor::Type, "Error"),
        ]
    );
    assert_eq!(
        pairs_with_state(" * @extends {Error}", BlockCommentState::doc(1)),
        vec![
            (TokenColor::Default, " "),
            (TokenColor::Comment, "* "),
            (TokenColor::Attribute, "@extends"),
            (TokenColor::Comment, " "),
            (TokenColor::Punctuation, "{"),
            (TokenColor::Type, "Error"),
            (TokenColor::Punctuation, "}"),
        ]
    );
    assert_eq!(
        pairs_with_state(" * @typedef {object} Expr", BlockCommentState::doc(1)),
        vec![
            (TokenColor::Default, " "),
            (TokenColor::Comment, "* "),
            (TokenColor::Attribute, "@typedef"),
            (TokenColor::Comment, " "),
            (TokenColor::Punctuation, "{"),
            (TokenColor::Type, "object"),
            (TokenColor::Punctuation, "}"),
            (TokenColor::Comment, " "),
            (TokenColor::Type, "Expr"),
        ]
    );

    // Multi-line continuation inside a doc block.
    assert_eq!(
        pairs_with_state(" * @param {number} x", BlockCommentState::doc(1)),
        vec![
            (TokenColor::Default, " "),
            (TokenColor::Comment, "* "),
            (TokenColor::Attribute, "@param"),
            (TokenColor::Comment, " "),
            (TokenColor::Punctuation, "{"),
            (TokenColor::Type, "number"),
            (TokenColor::Punctuation, "}"),
            (TokenColor::Comment, " "),
            (TokenColor::Default, "x"),
        ]
    );
    assert_eq!(
        pairs_with_state(
            " * See {@link Foo} and {@inheritdoc}",
            BlockCommentState::doc(1),
        ),
        vec![
            (TokenColor::Default, " "),
            (TokenColor::Comment, "* See {"),
            (TokenColor::Attribute, "@link"),
            (TokenColor::Comment, " Foo} and {"),
            (TokenColor::Attribute, "@inheritdoc"),
            (TokenColor::Comment, "}"),
        ]
    );

    // Inline backtick spans take precedence over `@tag` highlighting.
    let bt_tag = pairs_with_state(" * Uses `@param` in backticks", BlockCommentState::doc(1));
    assert!(
        !bt_tag
            .iter()
            .any(|(c, t)| *c == TokenColor::Attribute && *t == "@param"),
        "`@param` inside backticks must not be tagged as doc Attribute: {bt_tag:?}"
    );
    let after_bt = pairs_with_state(" * `foo`@param bar", BlockCommentState::doc(1));
    assert!(
        !after_bt.iter().any(|(c, _)| *c == TokenColor::Attribute),
        "`@param` immediately after backtick without boundary must stay Comment: {after_bt:?}"
    );

    // Non-matches inside `/** ... */`: emails, `<btn>@x,y`, scoped packages, digits.
    for non_match in [
        " * Contact user@example.com for help",
        " * Shows \"mouse <btn>@x,y\" when active",
        " * Pulls @earendil-works/pi-tui and @scope/pkg",
        " * Version @123",
    ] {
        let toks = pairs_with_state(non_match, BlockCommentState::doc(1));
        assert!(
            !toks.iter().any(|(c, _)| *c == TokenColor::Attribute),
            "must not highlight `@...` as Attribute in {non_match:?}: {toks:?}"
        );
    }

    // Plain block comments, banners, empty `/**/`, and line comments never trigger doc tags.
    assert!(
        !colors_of("/* @param {number} x */", Some(js))
            .iter()
            .any(|(c, _)| *c == TokenColor::Attribute)
    );
    assert!(
        !pairs_with_state(" * @param {number} x", BlockCommentState::plain(1))
            .iter()
            .any(|(c, _)| *c == TokenColor::Attribute)
    );
    assert!(
        !colors_of("/*** @param ***/", Some(js))
            .iter()
            .any(|(c, _)| *c == TokenColor::Attribute)
    );
    assert_eq!(
        colors_of("/**/", Some(js)),
        vec![(TokenColor::Comment, "/**/")]
    );
    assert!(
        !colors_of("// @param x", Some(js))
            .iter()
            .any(|(c, _)| *c == TokenColor::Attribute)
    );
}

#[test]
fn slash_regex_literal_and_division_disambiguation() {
    let js = lang_profile("js").unwrap();

    // Regex positions after operators, open delimiters, prefix keywords,
    // start-of-line, and inline block comments.
    for (line, expected) in [
        ("const re = /[ \\t\\n\\r]+/y;", "/[ \\t\\n\\r]+/y"),
        ("s.match(/foo/g)", "/foo/g"),
        ("assert.throws(fn, /err/)", "/err/"),
        ("const o = { r: /bar/i };", "/bar/i"),
        ("const arr = [/baz/u];", "/baz/u"),
        ("if (!/^-/.test(arg)) {}", "/^-/"),
        ("const f = () => /ok/;", "/ok/"),
        ("return /abc/m;", "/abc/m"),
        ("case /xyz/:", "/xyz/"),
        ("/^start/.test(s)", "/^start/"),
        ("const re = /* note */ /after/g;", "/after/g"),
        ("const cls = /[a/b]+/g;", "/[a/b]+/g"),
        ("const esc = /foo\\/bar/i;", "/foo\\/bar/i"),
        ("const uni = /café—+/u;", "/café—+/u"),
        ("const all = /a/dgimsuvy;", "/a/dgimsuvy"),
    ] {
        let toks = colors_of(line, Some(js));
        assert!(
            toks.contains(&(TokenColor::Regex, expected)),
            "expected Regex {expected:?} in {line:?}, got {toks:?}"
        );
    }

    // Division and postfix ++/-- must stay Operator, never Regex.
    for div_line in [
        "const x = a / b / c;",
        "const x = (a + b) / (c + d);",
        "const x = 1 / 2 / 3;",
        "const x = x++ / 2;",
        "const x = x-- / 2;",
        "return this.#re / d;",
        "const x = fn() / 2;",
    ] {
        let toks = colors_of(div_line, Some(js));
        assert!(
            !toks.iter().any(|&(c, _)| c == TokenColor::Regex),
            "division line must not produce Regex in {div_line:?}, got {toks:?}"
        );
        assert!(
            toks.contains(&(TokenColor::Operator, "/")),
            "division `/` must be Operator in {div_line:?}, got {toks:?}"
        );
    }

    // Non-regex edge cases: shebang, JSX closing tags, unclosed, comments, strings, tilde.
    for non_re in [
        "#!/usr/bin/env node",
        "<span>a</span><span>b</span>",
        "const x = /unterminated",
        "// /not/",
        "/* /not/ */",
        "const s = \"/not/\";",
        "const p = ~/foo/bar;",
    ] {
        let toks = colors_of(non_re, Some(js));
        assert!(
            !toks.iter().any(|&(c, _)| c == TokenColor::Regex),
            "must not produce Regex in {non_re:?}, got {toks:?}"
        );
    }

    // Non-`slash_regex` languages never produce Regex tokens.
    for ext in ["rs", "c", "go", "py"] {
        let prof = lang_profile(ext).unwrap();
        for sample in ["return /a/b;", "x = /a/;"] {
            let toks = colors_of(sample, Some(prof));
            assert!(
                !toks.iter().any(|&(c, _)| c == TokenColor::Regex),
                "language {ext} must not highlight regex literals in {sample:?}: {toks:?}"
            );
        }
    }
}

#[test]
fn test_perl_syntax_highlighting() {
    let pl = lang_profile("pl").expect("perl profile registered");
    assert_eq!(pl.name, "perl");

    // Keywords.
    for kw in [
        "use", "my", "sub", "return", "elsif", "unless", "try", "catch", "package", "bless", "die",
    ] {
        let line = format!("{kw} ");
        let toks = colors_of(&line, Some(pl));
        assert_eq!(
            toks.first().copied(),
            Some((TokenColor::Keyword, kw)),
            "expected keyword {kw:?}, got {toks:?}"
        );
    }

    // Operator keywords.
    for op in [
        "and", "cmp", "eq", "ge", "gt", "le", "lt", "ne", "not", "or", "x", "xor",
    ] {
        let line = format!("$a {op} $b");
        let toks = colors_of(&line, Some(pl));
        assert!(
            toks.contains(&(TokenColor::Keyword, op)),
            "expected operator keyword {op:?}, got {toks:?}"
        );
    }

    // Literals.
    for lit in ["true", "false", "undef"] {
        let line = format!("return {lit};");
        let toks = colors_of(&line, Some(pl));
        assert!(
            toks.contains(&(TokenColor::Literal, lit)),
            "expected literal {lit:?}, got {toks:?}"
        );
    }

    // Sigil variables matching keywords/operator-keywords/uppercase stay Default.
    for (line, ident) in [
        ("sub foo ($class, $x, $state, $sub) {}", "class"),
        ("sub foo ($class, $x, $state, $sub) {}", "x"),
        ("sub foo ($class, $x, $state, $sub) {}", "state"),
        ("sub foo ($class, $x, $state, $sub) {}", "sub"),
        ("my @args = @ARGV;", "ARGV"),
        ("my $home = $ENV{HOME};", "ENV"),
    ] {
        let toks = colors_of(line, Some(pl));
        assert!(
            toks.contains(&(TokenColor::Default, ident)),
            "expected sigil variable {ident:?} in {line:?} to stay Default, got {toks:?}"
        );
    }

    // PascalCase / ALL_CAPS bare identifiers highlight as Type.
    for (line, ty) in [
        ("package Calcus::Error;", "Calcus"),
        ("package Calcus::Error;", "Error"),
        ("return abs($x) < ZERO_SNAP;", "ZERO_SNAP"),
    ] {
        let toks = colors_of(line, Some(pl));
        assert!(
            toks.contains(&(TokenColor::Type, ty)),
            "expected Type {ty:?} in {line:?}, got {toks:?}"
        );
    }

    // Function calls.
    for (line, func) in [
        ("my $r = sqrt($x);", "sqrt"),
        ("my $s = sprintf(\"%.2f\", $x);", "sprintf"),
    ] {
        let toks = colors_of(line, Some(pl));
        assert!(
            toks.contains(&(TokenColor::Function, func)),
            "expected Function {func:?} in {line:?}, got {toks:?}"
        );
    }

    // `#` comments and shebang (never Regex).
    for cmt in ["#!/usr/bin/env perl", "# comment here"] {
        let toks = colors_of(cmt, Some(pl));
        assert_eq!(toks, vec![(TokenColor::Comment, cmt)]);
    }

    // Defined-or `//` is Operator, never Comment and never Regex.
    for line in ["my $v = $a // $b / 2;", "$a // 0", "// $fallback / 2"] {
        let toks = colors_of(line, Some(pl));
        assert!(
            !toks.iter().any(|&(c, _)| c == TokenColor::Comment),
            "defined-or `//` must not be Comment in {line:?}: {toks:?}"
        );
        assert!(
            !toks.iter().any(|&(c, _)| c == TokenColor::Regex),
            "defined-or `//` must not start Regex in {line:?}: {toks:?}"
        );
        assert!(
            toks.iter()
                .filter(|&&(c, t)| c == TokenColor::Operator && t == "/")
                .count()
                >= 2,
            "expected `/` operators for `//` in {line:?}: {toks:?}"
        );
    }
    let fallback_re = colors_of("$a // /fallback/", Some(pl));
    assert!(
        fallback_re.contains(&(TokenColor::Regex, "/fallback/")),
        "expected `/fallback/` as Regex after `//`, got {fallback_re:?}"
    );

    // Regex literals after `=~`, `!~`, `(`, `,` (including Unicode).
    for (line, expected) in [
        ("$s =~ /\\G[ \\t\\n\\r]+/gc", "/\\G[ \\t\\n\\r]+/gc"),
        ("$s !~ /foo/i", "/foo/i"),
        ("my @parts = split(/e/i, $s, 2);", "/e/i"),
        ("$s =~ /café+/u", "/café+/u"),
    ] {
        let toks = colors_of(line, Some(pl));
        assert!(
            toks.contains(&(TokenColor::Regex, expected)),
            "expected Regex {expected:?} in {line:?}, got {toks:?}"
        );
    }

    // Division stays Operator, never Regex.
    for div_line in ["my $z = $a / $b;", "my $z = ($a + $b) / 2;"] {
        let toks = colors_of(div_line, Some(pl));
        assert!(
            !toks.iter().any(|&(c, _)| c == TokenColor::Regex),
            "division must not produce Regex in {div_line:?}: {toks:?}"
        );
        assert!(
            toks.contains(&(TokenColor::Operator, "/")),
            "division `/` must be Operator in {div_line:?}: {toks:?}"
        );
    }

    // Single-quoted and double-quoted strings.
    let str_toks = colors_of("my $a = 'hello'; my $b = \"world\";", Some(pl));
    assert!(str_toks.contains(&(TokenColor::String, "'hello'")));
    assert!(str_toks.contains(&(TokenColor::String, "\"world\"")));

    // Array sigil at line start is NOT an Attribute.
    let arr_toks = colors_of("@tokens = ();", Some(pl));
    assert!(
        !arr_toks.iter().any(|&(c, _)| c == TokenColor::Attribute),
        "array sigil `@tokens` must not be Attribute: {arr_toks:?}"
    );
}

#[test]
fn test_perl_polish_pod_regex_qw_heredoc() {
    let pl = lang_profile("pl").expect("perl profile registered");

    // 1. POD blocks: directives as Attribute, body/remainder as Comment, code resumes after `=cut`.
    let pod_lines = [
        "=head1 NAME",
        "",
        "Calcus::CLI - Parses C<--deg>, C<0>/C<1>",
        "",
        "=head1 DESCRIPTION",
        "my $not_code = 1;",
        "=cut",
        "package Calcus::CLI;",
    ];
    let pod_states = pl.compute_block_comment_states(&pod_lines);
    assert_eq!(pod_states.len(), pod_lines.len());

    let classify_line_toks = |line: &'static str, st| -> Vec<(TokenColor, &'static str)> {
        classify_line_with_state(line, Some(pl), None, st)
            .into_iter()
            .map(|t| (t.color, t.text))
            .collect()
    };

    assert_eq!(
        classify_line_toks(pod_lines[0], pod_states[0]),
        vec![
            (TokenColor::Attribute, "=head1"),
            (TokenColor::Comment, " NAME"),
        ]
    );
    assert!(
        classify_line_toks(pod_lines[2], pod_states[2])
            .iter()
            .all(|&(c, _)| c == TokenColor::Comment),
        "POD body line must be all Comment: {:?}",
        classify_line_toks(pod_lines[2], pod_states[2])
    );
    assert!(
        classify_line_toks(pod_lines[5], pod_states[5])
            .iter()
            .all(|&(c, _)| c == TokenColor::Comment),
        "POD body line with code-like text must be Comment"
    );
    assert_eq!(
        classify_line_toks(pod_lines[6], pod_states[6]),
        vec![(TokenColor::Attribute, "=cut")]
    );
    assert!(
        classify_line_toks(pod_lines[7], pod_states[7]).contains(&(TokenColor::Keyword, "package")),
        "code must resume normally after =cut"
    );

    // Hunk-only back-marking on unmatched `=cut`.
    let hunk_pod = ["Some POD prose", "with C<^> operator", "=cut", "my $x = 1;"];
    let hunk_states = pl.compute_hunk_block_comment_states(&hunk_pod);
    assert!(
        classify_line_toks(hunk_pod[0], hunk_states[0])
            .iter()
            .all(|&(c, _)| c == TokenColor::Comment),
        "unmatched `=cut` must back-mark preceding lines as POD"
    );
    assert!(
        classify_line_toks(hunk_pod[1], hunk_states[1])
            .iter()
            .all(|&(c, _)| c == TokenColor::Comment)
    );
    assert_eq!(
        classify_line_toks(hunk_pod[2], hunk_states[2]),
        vec![(TokenColor::Attribute, "=cut")]
    );
    assert!(classify_line_toks(hunk_pod[3], hunk_states[3]).contains(&(TokenColor::Keyword, "my")));

    // 2. `qr/.../`, `m/.../`, `s/.../.../` regex and substitution literals.
    for (line, expected) in [
        ("qr/out of range/", "qr/out of range/"),
        ("qr/expected '\\)'/", "qr/expected '\\)'/"),
        ("qr/0\\.\\.=15/", "qr/0\\.\\.=15/"),
        ("my $re = qr{foo}ix;", "qr{foo}ix"),
        ("my $re = qr/café+/u;", "qr/café+/u"),
        ("$s =~ s/0+$//;", "s/0+$//"),
        ("$s =~ s/\\.$//;", "s/\\.$//"),
        ("$s =~ s/foo/bar/gi;", "s/foo/bar/gi"),
        ("$s =~ s{foo}{bar}g;", "s{foo}{bar}g"),
        ("$s =~ s/[a/b]/x/g;", "s/[a/b]/x/g"),
        ("$s =~ m/foo/i;", "m/foo/i"),
        ("$s =~ m{bar}x;", "m{bar}x"),
    ] {
        let toks = colors_of(line, Some(pl));
        assert!(
            toks.contains(&(TokenColor::Regex, expected)),
            "expected Regex {expected:?} in {line:?}, got {toks:?}"
        );
    }

    for non_re in [
        "my $v = $qr / 2;",
        "my $v = $s / 2;",
        "$obj->m(1);",
        "$obj->s(1);",
        "my $m = 1;",
        "sub s ($x) {}",
        "my %h = (m => 1, s => 2);",
    ] {
        let toks = colors_of(non_re, Some(pl));
        assert!(
            !toks.iter().any(|&(c, _)| c == TokenColor::Regex),
            "must not produce Regex in {non_re:?}: {toks:?}"
        );
    }

    // 3. `qw(...)` single-line and multi-line.
    let single_qw = colors_of("use POSIX qw(ceil floor fmod log10);", Some(pl));
    assert!(
        single_qw.contains(&(TokenColor::Keyword, "qw"))
            && single_qw.contains(&(TokenColor::Punctuation, "("))
            && single_qw.contains(&(TokenColor::String, "ceil floor fmod log10"))
            && single_qw.contains(&(TokenColor::Punctuation, ")")),
        "unexpected single-line qw tokens: {single_qw:?}"
    );

    let sigil_qw = colors_of(
        "our @EXPORT_OK = qw(%CONSTANTS %BUILTINS eval_ast);",
        Some(pl),
    );
    assert!(
        sigil_qw.contains(&(TokenColor::String, "%CONSTANTS %BUILTINS eval_ast")),
        "unexpected sigil qw tokens: {sigil_qw:?}"
    );

    for (line, expected_inner) in [
        ("my @a = qw/a b/;", "a b"),
        ("my @a = qw(café naïve);", "café naïve"),
        ("my @a = qw(a (b) c);", "a (b) c"),
    ] {
        let toks = colors_of(line, Some(pl));
        assert!(
            toks.contains(&(TokenColor::Keyword, "qw"))
                && toks.contains(&(TokenColor::String, expected_inner)),
            "expected qw inner {expected_inner:?} in {line:?}, got {toks:?}"
        );
    }
    let empty_qw = colors_of("my @a = qw();", Some(pl));
    assert!(
        empty_qw.contains(&(TokenColor::Keyword, "qw"))
            && empty_qw.contains(&(TokenColor::Punctuation, "("))
            && empty_qw.contains(&(TokenColor::Punctuation, ")")),
        "unexpected empty qw tokens: {empty_qw:?}"
    );

    let ml_qw = [
        "use Calcus::Lexer qw(",
        "    TOK_NUMBER",
        "    tokenize",
        ");",
        "sub foo {}",
    ];
    let qw_states = pl.compute_block_comment_states(&ml_qw);
    assert_eq!(
        classify_line_toks(ml_qw[0], qw_states[0])
            .into_iter()
            .filter(|t| t.1 == "qw" || t.1 == "(")
            .collect::<Vec<_>>(),
        vec![(TokenColor::Keyword, "qw"), (TokenColor::Punctuation, "(")]
    );
    assert_eq!(
        classify_line_toks(ml_qw[1], qw_states[1]),
        vec![
            (TokenColor::Default, "    "),
            (TokenColor::String, "TOK_NUMBER"),
        ]
    );
    assert_eq!(
        classify_line_toks(ml_qw[2], qw_states[2]),
        vec![
            (TokenColor::Default, "    "),
            (TokenColor::String, "tokenize"),
        ]
    );
    assert_eq!(
        classify_line_toks(ml_qw[3], qw_states[3]),
        vec![
            (TokenColor::Punctuation, ")"),
            (TokenColor::Punctuation, ";"),
        ]
    );
    assert!(classify_line_toks(ml_qw[4], qw_states[4]).contains(&(TokenColor::Keyword, "sub")));

    for non_qw in ["my $qw = 1;", "$obj->qw(1);", "sub qw_test () {}"] {
        let toks = colors_of(non_qw, Some(pl));
        assert!(
            !toks
                .iter()
                .any(|&(c, t)| c == TokenColor::Keyword && t == "qw"),
            "must not highlight qw as Keyword in {non_qw:?}: {toks:?}"
        );
    }

    // 4. Heredocs (single-quoted, indented, double-quoted, bareword) + precedence edge cases.
    let hd_lines = [
        "return <<'END_USAGE';",
        "usage: calcus",
        "  --deg",
        "=head1 not pod",
        "=cut",
        "END_USAGE",
        "}",
    ];
    let hd_states = pl.compute_block_comment_states(&hd_lines);
    let hd_open = classify_line_toks(hd_lines[0], hd_states[0]);
    assert!(
        hd_open.contains(&(TokenColor::Keyword, "return"))
            && hd_open.contains(&(TokenColor::Operator, "<"))
            && hd_open.contains(&(TokenColor::String, "'END_USAGE'")),
        "unexpected heredoc opener tokens: {hd_open:?}"
    );
    for idx in 1..=5 {
        assert_eq!(
            classify_line_toks(hd_lines[idx], hd_states[idx]),
            vec![(TokenColor::String, hd_lines[idx])],
            "heredoc line {idx} must be String"
        );
    }
    assert_eq!(
        classify_line_toks(hd_lines[6], hd_states[6]),
        vec![(TokenColor::Punctuation, "}")]
    );

    let ind_hd = ["my $s = <<~'END';", "  hello", "    END", "my $after = 1;"];
    let ind_states = pl.compute_block_comment_states(&ind_hd);
    assert_eq!(
        classify_line_toks(ind_hd[1], ind_states[1]),
        vec![(TokenColor::String, "  hello")]
    );
    assert_eq!(
        classify_line_toks(ind_hd[2], ind_states[2]),
        vec![(TokenColor::String, "    END")]
    );
    assert!(classify_line_toks(ind_hd[3], ind_states[3]).contains(&(TokenColor::Keyword, "my")));

    for opener in ["my $s = <<\"EOF\";", "my $s = <<EOF;"] {
        let lines = [opener, "body", "EOF", "return;"];
        let sts = pl.compute_block_comment_states(&lines);
        assert_eq!(
            sts[1].perl,
            crate::profile::BlockCommentState::perl_heredoc("EOF", false)
                .unwrap()
                .perl
        );
        assert_eq!(sts[3].perl, crate::profile::PerlMultilineState::None);
    }

    // Non-heredocs must not enter heredoc state.
    for non_hd in [
        "my $x = $a << 2;",
        "my $x = $a << $b;",
        "my $x = MASK<<SHIFT;",
        "# return <<'END';",
        "my $s = \"<<'END'\";",
    ] {
        let lines = [non_hd, "next line;"];
        let sts = pl.compute_block_comment_states(&lines);
        assert_eq!(
            sts[1].perl,
            crate::profile::PerlMultilineState::None,
            "must not enter heredoc state for {non_hd:?}"
        );
    }

    // Heredoc opener inside POD stays Comment.
    let pod_hd = ["=head1 TEST", "return <<'END';", "still pod", "=cut"];
    let pod_hd_states = pl.compute_block_comment_states(&pod_hd);
    assert_eq!(
        pod_hd_states[1].perl,
        crate::profile::PerlMultilineState::Pod
    );
    assert_eq!(
        pod_hd_states[2].perl,
        crate::profile::PerlMultilineState::Pod
    );
}

#[test]
fn test_function_declarations_and_generic_brackets() {
    let angle_colors =
        |line: &'static str, prof: &'static LangProfile| -> Vec<(TokenColor, &'static str)> {
            colors_of(line, Some(prof))
                .into_iter()
                .filter(|&(_, t)| t == "<" || t == ">")
                .collect()
        };

    // 1. Perl
    let pl = lang_profile("pl").unwrap();
    for (line, name) in [
        ("sub parse_unary ($self) {", "parse_unary"),
        ("sub foo {", "foo"),
        ("my sub _helper ($x) {", "_helper"),
        ("method bar ($y) {", "bar"),
    ] {
        let toks = colors_of(line, Some(pl));
        assert!(
            toks.contains(&(TokenColor::Function, name)),
            "expected Perl Function {name:?} in {line:?}: {toks:?}"
        );
    }
    let anon = colors_of("sub { eval_expression('1') }", Some(pl));
    assert!(
        anon.contains(&(TokenColor::Punctuation, "{")),
        "anonymous sub brace must stay Punctuation: {anon:?}"
    );
    let sub_var = colors_of("my $sub = 1;", Some(pl));
    assert!(
        sub_var.contains(&(TokenColor::Default, "sub")),
        "$sub must stay Default: {sub_var:?}"
    );

    // 2. Rust
    let rs = lang_profile("rs").unwrap();
    let rs_ser = colors_of(
        "pub fn serialize<S: serde::Serializer>(&self) -> Result<Vec<u8>, Error> {",
        Some(rs),
    );
    assert!(
        rs_ser.contains(&(TokenColor::Function, "serialize")),
        "expected Rust generic fn `serialize` as Function: {rs_ser:?}"
    );
    let rs_ser_angles: Vec<TokenColor> = rs_ser
        .iter()
        .enumerate()
        .filter(|&(_, &(_, t))| t == "<" || t == ">")
        .filter(|&(idx, _)| idx == 0 || rs_ser[idx - 1].1 != "-")
        .map(|(_, &(c, _))| c)
        .collect();
    assert_eq!(
        rs_ser_angles,
        vec![TokenColor::Punctuation; 6],
        "expected all 6 generic `<`/`>` in serialize sig as Punctuation: {rs_ser:?}"
    );

    let rs_nested = colors_of("HashMap<PathBuf, Arc<String>>", Some(rs));
    assert_eq!(
        rs_nested
            .iter()
            .filter(|&&(_, t)| t == "<" || t == ">")
            .map(|&(c, _)| c)
            .collect::<Vec<_>>(),
        vec![TokenColor::Punctuation; 4],
        "nested generic `>>` must classify as Punctuation: {rs_nested:?}"
    );

    let rs_lt = colors_of(
        "fn stripped_paths<'a>(p: &'a Path) -> Option<&'a Path>",
        Some(rs),
    );
    assert!(
        rs_lt.contains(&(TokenColor::Function, "stripped_paths")),
        "expected `stripped_paths` as Function: {rs_lt:?}"
    );
    let rs_lt_angles: Vec<TokenColor> = rs_lt
        .iter()
        .enumerate()
        .filter(|&(_, &(_, t))| t == "<" || t == ">")
        .filter(|&(idx, _)| idx == 0 || rs_lt[idx - 1].1 != "-")
        .map(|(_, &(c, _))| c)
        .collect();
    assert_eq!(
        rs_lt_angles,
        vec![TokenColor::Punctuation; 4],
        "lifetime generic `<'a>` and `Option<&'a Path>` must be Punctuation: {rs_lt:?}"
    );

    for (line, fn_name) in [
        ("let n = s.parse::<usize>();", "parse"),
        ("let v = iter.collect::<Vec<_>>();", "collect"),
    ] {
        let toks = colors_of(line, Some(rs));
        assert!(
            toks.contains(&(TokenColor::Function, fn_name)),
            "expected turbofish call {fn_name:?} as Function in {line:?}: {toks:?}"
        );
        assert!(
            toks.iter()
                .filter(|&&(_, t)| t == "<" || t == ">")
                .all(|&(c, _)| c == TokenColor::Punctuation),
            "expected turbofish `<`/`>` as Punctuation in {line:?}: {toks:?}"
        );
    }

    let fn_ptr = colors_of("fn(i32) -> i32", Some(rs));
    assert!(
        !fn_ptr.iter().any(|&(c, _)| c == TokenColor::Function),
        "fn pointer type must not emit Function: {fn_ptr:?}"
    );
    assert!(
        fn_ptr.contains(&(TokenColor::Operator, ">")),
        "fn pointer `->` must stay Operator: {fn_ptr:?}"
    );

    for line in [
        "Box<dyn FnMut(usize) -> bool + 'a>",
        "impl<T> Foo<T>",
        "for<'a> Fn(&'a str)",
    ] {
        let toks = colors_of(line, Some(rs));
        let gen_angles: Vec<TokenColor> = toks
            .iter()
            .enumerate()
            .filter(|&(_, &(_, t))| t == "<" || t == ">")
            .filter(|&(idx, _)| idx == 0 || toks[idx - 1].1 != "-")
            .map(|(_, &(c, _))| c)
            .collect();
        assert!(
            !gen_angles.is_empty() && gen_angles.iter().all(|&c| c == TokenColor::Punctuation),
            "expected generic `<`/`>` as Punctuation in {line:?}: {toks:?}"
        );
    }

    // Rust non-generics stay Operator.
    for line in [
        "if a < b && c > d {}",
        "if a<b && c>d {}",
        "let x = 1 << 4; let y = x >> 2;",
        "a <= b || c >= d",
    ] {
        let angles = angle_colors(line, rs);
        assert!(
            !angles.is_empty() && angles.iter().all(|&(c, _)| c == TokenColor::Operator),
            "comparison/shift `<`/`>` must stay Operator in {line:?}: {angles:?}"
        );
    }

    // 3. C++
    let cpp = lang_profile("cpp").unwrap();
    let cpp_tpl = colors_of("template <typename T> T clamp_val(T x)", Some(cpp));
    assert!(cpp_tpl.contains(&(TokenColor::Keyword, "template")));
    assert!(cpp_tpl.contains(&(TokenColor::Keyword, "typename")));
    assert_eq!(
        angle_colors("template <typename T> T clamp_val(T x)", cpp),
        vec![
            (TokenColor::Punctuation, "<"),
            (TokenColor::Punctuation, ">")
        ]
    );
    assert_eq!(
        angle_colors("std::complex<double> z; std::vector<std::string> v;", cpp),
        vec![
            (TokenColor::Punctuation, "<"),
            (TokenColor::Punctuation, ">"),
            (TokenColor::Punctuation, "<"),
            (TokenColor::Punctuation, ">"),
        ]
    );
    let cpp_get = colors_of("auto n = std::get<BinaryNode>(node);", Some(cpp));
    assert!(cpp_get.contains(&(TokenColor::Function, "get")));
    assert_eq!(
        angle_colors("auto n = std::get<BinaryNode>(node);", cpp),
        vec![
            (TokenColor::Punctuation, "<"),
            (TokenColor::Punctuation, ">")
        ]
    );
    let cpp_cast = colors_of("static_cast<double>(x)", Some(cpp));
    assert!(cpp_cast.contains(&(TokenColor::Keyword, "static_cast")));
    assert_eq!(
        angle_colors("static_cast<double>(x)", cpp),
        vec![
            (TokenColor::Punctuation, "<"),
            (TokenColor::Punctuation, ">")
        ]
    );
    for line in [
        "#include <cmath>",
        "std::cout << x << \"\\n\";",
        "if (a < b && c > d)",
    ] {
        let angles = angle_colors(line, cpp);
        assert!(
            !angles.is_empty() && angles.iter().all(|&(c, _)| c == TokenColor::Operator),
            "C++ non-generic `<`/`>` must stay Operator in {line:?}: {angles:?}"
        );
    }

    // 4. TypeScript / JS (`web`)
    let ts = lang_profile("ts").unwrap();
    let ts_id = colors_of("function identity<T>(x: T): Array<T> {", Some(ts));
    assert!(ts_id.contains(&(TokenColor::Function, "identity")));
    assert_eq!(
        angle_colors("function identity<T>(x: T): Array<T> {", ts),
        vec![
            (TokenColor::Punctuation, "<"),
            (TokenColor::Punctuation, ">"),
            (TokenColor::Punctuation, "<"),
            (TokenColor::Punctuation, ">"),
        ]
    );
    let ts_gen = colors_of(
        "function* gen<T>(): Map<string, (x: number) => number>",
        Some(ts),
    );
    assert!(ts_gen.contains(&(TokenColor::Function, "gen")));
    let ts_gen_angles: Vec<TokenColor> = ts_gen
        .iter()
        .enumerate()
        .filter(|&(_, &(_, t))| t == "<" || t == ">")
        .filter(|&(idx, _)| idx == 0 || ts_gen[idx - 1].1 != "=")
        .map(|(_, &(c, _))| c)
        .collect();
    assert_eq!(ts_gen_angles, vec![TokenColor::Punctuation; 4]);
    let ts_hook = colors_of("const [v, setV] = useState<string>(\"hi\");", Some(ts));
    assert!(ts_hook.contains(&(TokenColor::Function, "useState")));
    assert_eq!(
        angle_colors("const [v, setV] = useState<string>(\"hi\");", ts),
        vec![
            (TokenColor::Punctuation, "<"),
            (TokenColor::Punctuation, ">")
        ]
    );
    let ts_rec = colors_of("type R = Record<'a' | 'b', number>;", Some(ts));
    assert!(ts_rec.contains(&(TokenColor::String, "'a'")));
    assert_eq!(
        angle_colors("type R = Record<'a' | 'b', number>;", ts),
        vec![
            (TokenColor::Punctuation, "<"),
            (TokenColor::Punctuation, ">")
        ]
    );
    for line in ["<span>a</span><span>b</span>", "const x = a < b && c > d;"] {
        let angles = angle_colors(line, ts);
        assert!(
            !angles.is_empty() && angles.iter().all(|&(c, _)| c == TokenColor::Operator),
            "TS/JSX non-generic `<`/`>` must stay Operator in {line:?}: {angles:?}"
        );
    }

    // 5. Go
    let go = lang_profile("go").unwrap();
    for (line, fn_name) in [
        ("func max_val[T any](a, b T) T {", "max_val"),
        ("v := max_val[int](1, 2)", "max_val"),
        ("func (c Complex) format_real() string {", "format_real"),
    ] {
        let toks = colors_of(line, Some(go));
        assert!(
            toks.contains(&(TokenColor::Function, fn_name)),
            "expected Go Function {fn_name:?} in {line:?}: {toks:?}"
        );
    }
    let go_closure = colors_of("fn := func(x int) int { return x }", Some(go));
    assert!(
        !go_closure.iter().any(|&(c, _)| c == TokenColor::Function),
        "Go anonymous func must not highlight param/return as Function: {go_closure:?}"
    );

    // 6. Python
    let py = lang_profile("py").unwrap();
    let py_def = colors_of("def first[T](xs: list[T]) -> T:", Some(py));
    assert!(py_def.contains(&(TokenColor::Function, "first")));

    // 7. Shell
    let sh = lang_profile("sh").unwrap();
    for line in ["function check_deps {", "check_deps () {"] {
        let toks = colors_of(line, Some(sh));
        assert!(
            toks.contains(&(TokenColor::Function, "check_deps")),
            "expected Shell Function `check_deps` in {line:?}: {toks:?}"
        );
    }
}

#[test]
fn test_rust_macro_highlighting() {
    let rs = lang_profile("rs").unwrap();

    for (line, name) in [
        ("assert!(x == 1);", "assert"),
        ("assert_eq!(a, b);", "assert_eq"),
        ("let v = vec![1, 2, 3];", "vec"),
        ("let s = format!(\"{x}\");", "format"),
        ("serde_json::json! { \"a\": 1 }", "json"),
        ("MyMacro!(1);", "MyMacro"),
    ] {
        let toks = colors_of(line, Some(rs));
        assert!(
            toks.contains(&(TokenColor::Function, name))
                && toks.contains(&(TokenColor::Function, "!")),
            "expected Rust macro {name}! as Function in {line:?}: {toks:?}"
        );
    }

    let def = colors_of("macro_rules! corpus_tests {", Some(rs));
    assert!(
        def.contains(&(TokenColor::Keyword, "macro_rules"))
            && def.contains(&(TokenColor::Keyword, "!"))
            && def.contains(&(TokenColor::Function, "corpus_tests")),
        "expected macro_rules! as Keyword and name as Function: {def:?}"
    );

    // Non-macro `!` stays Operator / Punctuation.
    for line in ["if a != b {}", "if a!=b {}"] {
        let toks = colors_of(line, Some(rs));
        assert!(toks.contains(&(TokenColor::Default, "a")), "{toks:?}");
        assert!(toks.contains(&(TokenColor::Operator, "!")), "{toks:?}");
    }
    let neg = colors_of("let ok = !flag;", Some(rs));
    assert!(neg.contains(&(TokenColor::Operator, "!")), "{neg:?}");
    assert!(neg.contains(&(TokenColor::Default, "flag")), "{neg:?}");

    let never = colors_of("fn diverge() -> ! { loop {} }", Some(rs));
    assert!(never.contains(&(TokenColor::Operator, "!")), "{never:?}");

    let inner_attr = colors_of("#![allow(dead_code)]", Some(rs));
    assert!(
        inner_attr.contains(&(TokenColor::Punctuation, "!")),
        "inner attribute `!` must stay Punctuation: {inner_attr:?}"
    );

    // Non-Rust languages must not highlight `foo!(...)` as a macro.
    let ts = lang_profile("ts").unwrap();
    let ts_toks = colors_of("foo!(bar);", Some(ts));
    assert!(
        ts_toks.contains(&(TokenColor::Default, "foo")),
        "{ts_toks:?}"
    );
    assert!(
        ts_toks.contains(&(TokenColor::Operator, "!")),
        "{ts_toks:?}"
    );
}

#[test]
fn test_html_and_xml_syntax_highlighting() {
    let html = lang_profile("html").expect("html profile registered");
    let xml = lang_profile("xml").expect("xml profile registered");
    assert_eq!(html.name, "html");
    assert_eq!(xml.name, "xml");

    let assert_roundtrip = |line: &str, toks: &[(TokenColor, &str)]| {
        let rebuilt: String = toks.iter().map(|t| t.1).collect();
        assert_eq!(rebuilt, line, "text roundtrip mismatch: {toks:?}");
    };

    // <!DOCTYPE html>
    let dt_line = "<!DOCTYPE html>";
    let dt = colors_of(dt_line, Some(html));
    assert_roundtrip(dt_line, &dt);
    assert!(dt.contains(&(TokenColor::Punctuation, "<!")), "{dt:?}");
    assert!(dt.contains(&(TokenColor::Keyword, "DOCTYPE")), "{dt:?}");
    assert!(dt.contains(&(TokenColor::Type, "html")), "{dt:?}");
    assert!(dt.contains(&(TokenColor::Punctuation, ">")), "{dt:?}");

    // <?xml version="1.0" encoding="UTF-8"?>
    let pi_line = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>";
    let pi = colors_of(pi_line, Some(xml));
    assert_roundtrip(pi_line, &pi);
    assert!(pi.contains(&(TokenColor::Punctuation, "<?")), "{pi:?}");
    assert!(pi.contains(&(TokenColor::Keyword, "xml")), "{pi:?}");
    assert!(pi.contains(&(TokenColor::Attribute, "version")), "{pi:?}");
    assert!(pi.contains(&(TokenColor::Attribute, "encoding")), "{pi:?}");
    assert!(pi.contains(&(TokenColor::Operator, "=")), "{pi:?}");
    assert!(pi.contains(&(TokenColor::String, "\"1.0\"")), "{pi:?}");
    assert!(pi.contains(&(TokenColor::String, "\"UTF-8\"")), "{pi:?}");
    assert!(pi.contains(&(TokenColor::Punctuation, "?>")), "{pi:?}");

    // Opening, closing, self-closing, hyphenated, and boolean attrs.
    let tag_line = "<header class=\"site-header\"></header>";
    let tags = colors_of(tag_line, Some(html));
    assert_roundtrip(tag_line, &tags);
    assert!(tags.contains(&(TokenColor::Punctuation, "<")), "{tags:?}");
    assert!(tags.contains(&(TokenColor::Keyword, "header")), "{tags:?}");
    assert!(tags.contains(&(TokenColor::Attribute, "class")), "{tags:?}");
    assert!(tags.contains(&(TokenColor::Operator, "=")), "{tags:?}");
    assert!(
        tags.contains(&(TokenColor::String, "\"site-header\"")),
        "{tags:?}"
    );
    assert!(tags.contains(&(TokenColor::Punctuation, "</")), "{tags:?}");

    let svg_line = "<path d=\"M16 44\" stroke-width=\"2\"/>";
    let svg = colors_of(svg_line, Some(xml));
    assert_roundtrip(svg_line, &svg);
    assert!(svg.contains(&(TokenColor::Keyword, "path")), "{svg:?}");
    assert!(
        svg.contains(&(TokenColor::Attribute, "stroke-width")),
        "{svg:?}"
    );
    assert!(svg.contains(&(TokenColor::Punctuation, "/>")), "{svg:?}");

    let bool_line = "<input id=\"x\" required>";
    let btoks = colors_of(bool_line, Some(html));
    assert_roundtrip(bool_line, &btoks);
    assert!(
        btoks.contains(&(TokenColor::Attribute, "required")),
        "{btoks:?}"
    );

    // Entities and plain text (plus bare `&`).
    let ent_line = "47&deg;36&prime;N &amp; café &#x2014; &#169; A & B";
    let ent = colors_of(ent_line, Some(html));
    assert_roundtrip(ent_line, &ent);
    for e in ["&deg;", "&prime;", "&amp;", "&#x2014;", "&#169;"] {
        assert!(ent.contains(&(TokenColor::Literal, e)), "{e}: {ent:?}");
    }
    assert!(
        ent.iter()
            .any(|&(c, t)| c == TokenColor::Default && t.contains("A & B")),
        "bare `&` should remain Default: {ent:?}"
    );

    // Single-line and multi-line comments + hunk-only back-marking.
    let single_cmt = "<!-- Meridian Observatory -->";
    assert_eq!(
        colors_of(single_cmt, Some(html)),
        vec![(TokenColor::Comment, single_cmt)]
    );

    let ml_cmt = ["<!--", "  line one", "  line two", "-->", "<main>"];
    let cmt_sts = html.compute_block_comment_states(&ml_cmt);
    for i in 0..4 {
        let toks: Vec<_> = classify_line_with_state(ml_cmt[i], Some(html), None, cmt_sts[i])
            .into_iter()
            .map(|t| (t.color, t.text))
            .collect();
        assert_roundtrip(ml_cmt[i], &toks);
        assert!(
            toks.iter().all(|&(c, _)| c == TokenColor::Comment),
            "comment line {i} must be all Comment: {toks:?}"
        );
    }
    let after_cmt: Vec<_> = classify_line_with_state(ml_cmt[4], Some(html), None, cmt_sts[4])
        .into_iter()
        .map(|t| (t.color, t.text))
        .collect();
    assert!(
        after_cmt.contains(&(TokenColor::Keyword, "main")),
        "{after_cmt:?}"
    );

    let hunk_cmt = ["continued comment", "-->", "<footer>"];
    let hunk_sts = html.compute_hunk_block_comment_states(&hunk_cmt);
    let hk0: Vec<_> = classify_line_with_state(hunk_cmt[0], Some(html), None, hunk_sts[0])
        .into_iter()
        .map(|t| (t.color, t.text))
        .collect();
    assert!(
        hk0.iter().all(|&(c, _)| c == TokenColor::Comment),
        "unmatched `-->` must back-mark preceding line as Comment: {hk0:?}"
    );

    // CDATA single-line and multi-line.
    let cdata_line = "<summary type=\"html\"><![CDATA[<p>Hi</p>]]></summary>";
    let cd = colors_of(cdata_line, Some(xml));
    assert_roundtrip(cdata_line, &cd);
    assert!(cd.contains(&(TokenColor::Punctuation, "<![")), "{cd:?}");
    assert!(cd.contains(&(TokenColor::Keyword, "CDATA")), "{cd:?}");
    assert!(cd.contains(&(TokenColor::Punctuation, "[")), "{cd:?}");
    assert!(cd.contains(&(TokenColor::String, "<p>Hi</p>")), "{cd:?}");
    assert!(cd.contains(&(TokenColor::Punctuation, "]]>")), "{cd:?}");

    // Multi-line opening tag.
    let ml_tag = ["<input", "  id=\"obs-time\"", "  required", ">", "text"];
    let tag_sts = html.compute_block_comment_states(&ml_tag);
    let t1: Vec<_> = classify_line_with_state(ml_tag[1], Some(html), None, tag_sts[1])
        .into_iter()
        .map(|t| (t.color, t.text))
        .collect();
    assert_roundtrip(ml_tag[1], &t1);
    assert!(t1.contains(&(TokenColor::Attribute, "id")), "{t1:?}");
    assert!(t1.contains(&(TokenColor::Operator, "=")), "{t1:?}");
    assert!(t1.contains(&(TokenColor::String, "\"obs-time\"")), "{t1:?}");
    let t2: Vec<_> = classify_line_with_state(ml_tag[2], Some(html), None, tag_sts[2])
        .into_iter()
        .map(|t| (t.color, t.text))
        .collect();
    assert!(t2.contains(&(TokenColor::Attribute, "required")), "{t2:?}");
    let t3: Vec<_> = classify_line_with_state(ml_tag[3], Some(html), None, tag_sts[3])
        .into_iter()
        .map(|t| (t.color, t.text))
        .collect();
    assert_eq!(t3, vec![(TokenColor::Punctuation, ">")]);
}

#[test]
fn test_css_syntax_highlighting() {
    let css = lang_profile("css").expect("css profile registered");
    assert_eq!(css.name, "css");

    let assert_roundtrip = |line: &str, toks: &[(TokenColor, &str)]| {
        let rebuilt: String = toks.iter().map(|t| t.1).collect();
        assert_eq!(rebuilt, line, "text roundtrip mismatch: {toks:?}");
    };

    // At-rules.
    for (line, expected) in [
        (
            "@layer reset, tokens;",
            vec![(TokenColor::Keyword, "@layer")],
        ),
        (
            "@import url(\"css/reset.css\") layer(reset);",
            vec![
                (TokenColor::Keyword, "@import"),
                (TokenColor::Function, "url"),
                (TokenColor::String, "\"css/reset.css\""),
                (TokenColor::Function, "layer"),
            ],
        ),
        (
            "@media (prefers-color-scheme: dark) {",
            vec![
                (TokenColor::Keyword, "@media"),
                (TokenColor::Attribute, "prefers-color-scheme"),
            ],
        ),
        (
            "@supports (color: oklch(0% 0 0)) {",
            vec![
                (TokenColor::Keyword, "@supports"),
                (TokenColor::Attribute, "color"),
                (TokenColor::Function, "oklch"),
                (TokenColor::Number, "0%"),
            ],
        ),
        (
            "@keyframes meridian-rise {",
            vec![
                (TokenColor::Keyword, "@keyframes"),
                (TokenColor::Type, "meridian-rise"),
            ],
        ),
    ] {
        let toks = colors_of(line, Some(css));
        assert_roundtrip(line, &toks);
        for want in expected {
            assert!(
                toks.contains(&want),
                "expected {want:?} in {line:?}, got {toks:?}"
            );
        }
    }

    // Selectors.
    for (line, expected) in [
        ("body {", vec![(TokenColor::Keyword, "body")]),
        (
            "a:hover {",
            vec![(TokenColor::Keyword, "a"), (TokenColor::Attribute, "hover")],
        ),
        (
            ".log-card[data-featured=\"true\"] {",
            vec![
                (TokenColor::Type, "log-card"),
                (TokenColor::Attribute, "data-featured"),
                (TokenColor::Operator, "="),
                (TokenColor::String, "\"true\""),
            ],
        ),
        (
            ":root:not([data-theme=\"light\"]) {",
            vec![
                (TokenColor::Attribute, "root"),
                (TokenColor::Attribute, "not"),
                (TokenColor::Attribute, "data-theme"),
                (TokenColor::String, "\"light\""),
            ],
        ),
        (
            "a[href^=\"http\"]::after {",
            vec![
                (TokenColor::Keyword, "a"),
                (TokenColor::Attribute, "href"),
                (TokenColor::Operator, "^="),
                (TokenColor::String, "\"http\""),
                (TokenColor::Attribute, "after"),
            ],
        ),
        (
            ".card > h2 + p {",
            vec![
                (TokenColor::Type, "card"),
                (TokenColor::Operator, ">"),
                (TokenColor::Keyword, "h2"),
                (TokenColor::Operator, "+"),
                (TokenColor::Keyword, "p"),
            ],
        ),
        ("from {", vec![(TokenColor::Keyword, "from")]),
        ("to {", vec![(TokenColor::Keyword, "to")]),
        ("50% {", vec![(TokenColor::Number, "50%")]),
    ] {
        let toks = colors_of(line, Some(css));
        assert_roundtrip(line, &toks);
        for want in expected {
            assert!(
                toks.contains(&want),
                "expected {want:?} in {line:?}, got {toks:?}"
            );
        }
    }

    // Declarations (hex color must NEVER be treated as `#` comment).
    for (line, expected) in [
        (
            "  --surface-canvas: #f6f4ee;",
            vec![
                (TokenColor::Type, "--surface-canvas"),
                (TokenColor::Literal, "#f6f4ee"),
            ],
        ),
        (
            "  background-color: var(--surface-card);",
            vec![
                (TokenColor::Attribute, "background-color"),
                (TokenColor::Function, "var"),
                (TokenColor::Type, "--surface-card"),
            ],
        ),
        (
            "  padding: 0.75rem 1.25rem;",
            vec![
                (TokenColor::Attribute, "padding"),
                (TokenColor::Number, "0.75rem"),
                (TokenColor::Number, "1.25rem"),
            ],
        ),
        (
            "  font-family: Georgia, \"Times New Roman\", serif;",
            vec![
                (TokenColor::Attribute, "font-family"),
                (TokenColor::String, "\"Times New Roman\""),
            ],
        ),
        (
            "  animation-duration: 0.01ms !important;",
            vec![
                (TokenColor::Attribute, "animation-duration"),
                (TokenColor::Number, "0.01ms"),
                (TokenColor::Keyword, "!important"),
            ],
        ),
        (
            "  left: -9999px;",
            vec![
                (TokenColor::Attribute, "left"),
                (TokenColor::Number, "-9999px"),
            ],
        ),
        (
            "  margin: 0;",
            vec![(TokenColor::Attribute, "margin"), (TokenColor::Number, "0")],
        ),
    ] {
        let toks = colors_of(line, Some(css));
        assert_roundtrip(line, &toks);
        for want in expected {
            assert!(
                toks.contains(&want),
                "expected {want:?} in {line:?}, got {toks:?}"
            );
        }
    }

    // Multi-line CSS block comment.
    let ml_css = ["/* header", "   tokens */", "body {"];
    let sts = css.compute_block_comment_states(&ml_css);
    let c1: Vec<_> = classify_line_with_state(ml_css[1], Some(css), None, sts[1])
        .into_iter()
        .map(|t| (t.color, t.text))
        .collect();
    assert!(
        c1.iter()
            .all(|&(c, t)| c == TokenColor::Comment || t.trim().is_empty()),
        "CSS continuation comment must be Comment: {c1:?}"
    );
    let c2: Vec<_> = classify_line_with_state(ml_css[2], Some(css), None, sts[2])
        .into_iter()
        .map(|t| (t.color, t.text))
        .collect();
    assert!(c2.contains(&(TokenColor::Keyword, "body")), "{c2:?}");
}

#[test]
fn test_html_inline_embedded_languages_and_attributes() {
    use crate::fence::{block_comment_states, fence_regions, region_at};

    let html = lang_profile("html").expect("html profile registered");
    let css = lang_profile("css").expect("css profile registered");

    let assert_roundtrip = |line: &str, toks: &[(TokenColor, &str)]| {
        let rebuilt: String = toks.iter().map(|t| t.1).collect();
        assert_eq!(rebuilt, line, "text roundtrip mismatch: {toks:?}");
    };

    // End-to-end multi-line HTML with embedded `<style>`, `<script>`, and JSON-LD.
    let doc = [
        "<html>",
        "<style>",
        "  /* css",
        "     banner */",
        "  body { color: #f6f4ee; margin: 0; }",
        "</style>",
        "<script>",
        "  /**",
        "   * init app",
        "   */",
        "  const re = /abc/i;",
        "  boot(re);",
        "</script>",
        "<script type=\"application/ld+json\">",
        "  {\"@type\": \"Observatory\", \"active\": true}",
        "</script>",
        "</html>",
    ];
    let regions = fence_regions(&doc, Some(html));
    let states = block_comment_states(&doc, Some(html), &regions);
    let classify_doc_line = |idx: usize| -> Vec<(TokenColor, &str)> {
        let line = doc[idx];
        let rg = region_at(&regions, (idx + 1) as u32);
        let mut out = Vec::new();
        for_each_line_classified_token_with_context(
            line,
            doc.get(idx + 1).copied(),
            Some(html),
            rg,
            states.get(idx).copied().unwrap_or_default(),
            |t| out.push((t.color, t.text)),
        );
        assert_roundtrip(line, &out);
        out
    };

    assert!(classify_doc_line(1).contains(&(TokenColor::Keyword, "style")));
    assert!(
        classify_doc_line(3)
            .iter()
            .all(|&(c, t)| c == TokenColor::Comment || t.trim().is_empty())
    );
    let css_line = classify_doc_line(4);
    assert!(
        css_line.contains(&(TokenColor::Keyword, "body")),
        "{css_line:?}"
    );
    assert!(
        css_line.contains(&(TokenColor::Attribute, "color")),
        "{css_line:?}"
    );
    assert!(
        css_line.contains(&(TokenColor::Literal, "#f6f4ee")),
        "{css_line:?}"
    );
    assert!(
        css_line.contains(&(TokenColor::Attribute, "margin")),
        "{css_line:?}"
    );
    assert!(
        css_line.contains(&(TokenColor::Number, "0")),
        "{css_line:?}"
    );
    assert!(classify_doc_line(5).contains(&(TokenColor::Keyword, "style")));
    assert!(classify_doc_line(6).contains(&(TokenColor::Keyword, "script")));
    assert!(
        classify_doc_line(8)
            .iter()
            .all(|&(c, t)| c == TokenColor::Comment || t.trim().is_empty())
    );
    let js_line = classify_doc_line(10);
    assert!(
        js_line.contains(&(TokenColor::Keyword, "const")),
        "{js_line:?}"
    );
    assert!(
        js_line.contains(&(TokenColor::Regex, "/abc/i")),
        "{js_line:?}"
    );
    let js_call = classify_doc_line(11);
    assert!(
        js_call.contains(&(TokenColor::Function, "boot")),
        "{js_call:?}"
    );
    let json_line = classify_doc_line(14);
    assert!(
        json_line.contains(&(TokenColor::Attribute, "\"@type\"")),
        "{json_line:?}"
    );
    assert!(
        json_line.contains(&(TokenColor::Literal, "true")),
        "{json_line:?}"
    );
    assert!(classify_doc_line(15).contains(&(TokenColor::Keyword, "script")));

    // Single-line embedded `<style>` and `<script>` tags.
    for (line, expected) in [
        (
            "<style>body { color: #f6f4ee; margin: 0; } a { color: #09f; }</style>",
            vec![
                (TokenColor::Keyword, "style"),
                (TokenColor::Keyword, "body"),
                (TokenColor::Attribute, "color"),
                (TokenColor::Literal, "#f6f4ee"),
                (TokenColor::Attribute, "margin"),
                (TokenColor::Number, "0"),
                (TokenColor::Keyword, "a"),
                (TokenColor::Literal, "#09f"),
            ],
        ),
        (
            "<script>const x = 42;</script>",
            vec![
                (TokenColor::Keyword, "script"),
                (TokenColor::Keyword, "const"),
                (TokenColor::Number, "42"),
            ],
        ),
        (
            "<script type=\"application/json\">{\"ok\": true, \"n\": 3}</script>",
            vec![
                (TokenColor::Attribute, "\"ok\""),
                (TokenColor::Literal, "true"),
                (TokenColor::Number, "3"),
            ],
        ),
        (
            "<style>body {",
            vec![
                (TokenColor::Keyword, "style"),
                (TokenColor::Keyword, "body"),
            ],
        ),
    ] {
        let toks = colors_of(line, Some(html));
        assert_roundtrip(line, &toks);
        for want in expected {
            assert!(
                toks.contains(&want),
                "expected {want:?} in {line:?}, got {toks:?}"
            );
        }
    }

    // Non-JS `<script type="text/plain">` stays Default; external `src=` stays markup.
    let plain_script = colors_of(
        "<script type=\"text/plain\">const x = 1;</script>",
        Some(html),
    );
    assert_roundtrip(
        "<script type=\"text/plain\">const x = 1;</script>",
        &plain_script,
    );
    assert!(
        !plain_script
            .iter()
            .any(|&(c, t)| c == TokenColor::Keyword && t == "const"),
        "text/plain script must not highlight JS: {plain_script:?}"
    );
    let ext_script = colors_of("<script src=\"app.js\"></script>", Some(html));
    assert_roundtrip("<script src=\"app.js\"></script>", &ext_script);
    assert!(ext_script.contains(&(TokenColor::String, "\"app.js\"")));

    // Inline `style` attributes (double-quoted, single-quoted, spaces around `=`, SVG, empty, malformed).
    for (line, expected) in [
        (
            "<div style=\"--bg: #0f172a; color: #f6f4ee; background-color: var(--bg); margin: 0 1rem !important; /* note */\"></div>",
            vec![
                (TokenColor::Attribute, "style"),
                (TokenColor::String, "\""),
                (TokenColor::Type, "--bg"),
                (TokenColor::Literal, "#0f172a"),
                (TokenColor::Attribute, "color"),
                (TokenColor::Literal, "#f6f4ee"),
                (TokenColor::Attribute, "background-color"),
                (TokenColor::Function, "var"),
                (TokenColor::Attribute, "margin"),
                (TokenColor::Number, "0"),
                (TokenColor::Number, "1rem"),
                (TokenColor::Keyword, "!important"),
                (TokenColor::Comment, "/* note */"),
            ],
        ),
        (
            "<p style = 'display: grid; font-family: \"Inter\", sans-serif'></p>",
            vec![
                (TokenColor::Attribute, "style"),
                (TokenColor::String, "'"),
                (TokenColor::Attribute, "display"),
                (TokenColor::Attribute, "font-family"),
                (TokenColor::String, "\"Inter\""),
            ],
        ),
        (
            "<rect style=\"fill: #fff; stroke-width: 2px\"/>",
            vec![
                (TokenColor::Attribute, "style"),
                (TokenColor::Literal, "#fff"),
                (TokenColor::Attribute, "stroke-width"),
                (TokenColor::Number, "2px"),
            ],
        ),
        (
            "<span style=\"\"></span>",
            vec![
                (TokenColor::Attribute, "style"),
                (TokenColor::String, "\"\""),
            ],
        ),
        (
            "<span style=\"calc(1px + 2px);\"></span>",
            vec![(TokenColor::Function, "calc"), (TokenColor::Number, "1px")],
        ),
    ] {
        let toks = colors_of(line, Some(html));
        assert_roundtrip(line, &toks);
        for want in expected {
            assert!(
                toks.contains(&want),
                "expected {want:?} in {line:?}, got {toks:?}"
            );
        }
    }

    // Inline DOM event handlers vs non-handler `on*` attributes.
    for (line, expected) in [
        (
            "<button onclick=\"toggleTheme(this)\">Theme</button>",
            vec![
                (TokenColor::Attribute, "onclick"),
                (TokenColor::String, "\""),
                (TokenColor::Function, "toggleTheme"),
                (TokenColor::Keyword, "this"),
            ],
        ),
        (
            "<form onsubmit=\"return checkForm(event)\"></form>",
            vec![
                (TokenColor::Attribute, "onsubmit"),
                (TokenColor::Keyword, "return"),
                (TokenColor::Function, "checkForm"),
            ],
        ),
        (
            "<input ONCHANGE='setMode(\"dark\")'>",
            vec![
                (TokenColor::Attribute, "ONCHANGE"),
                (TokenColor::String, "'"),
                (TokenColor::Function, "setMode"),
                (TokenColor::String, "\"dark\""),
            ],
        ),
    ] {
        let toks = colors_of(line, Some(html));
        assert_roundtrip(line, &toks);
        for want in expected {
            assert!(
                toks.contains(&want),
                "expected {want:?} in {line:?}, got {toks:?}"
            );
        }
    }

    for (line, plain_val) in [
        ("<div only=\"true\"></div>", "\"true\""),
        ("<div once=\"1\"></div>", "\"1\""),
        ("<div onboard=\"yes\"></div>", "\"yes\""),
    ] {
        let toks = colors_of(line, Some(html));
        assert_roundtrip(line, &toks);
        assert!(
            toks.contains(&(TokenColor::String, plain_val)),
            "non-handler attribute must stay plain String in {line:?}: {toks:?}"
        );
    }

    // Single-line CSS rules in plain CSS profile.
    for (line, expected) in [
        (
            "body { color: #f6f4ee; margin: 0; }",
            vec![
                (TokenColor::Keyword, "body"),
                (TokenColor::Punctuation, "{"),
                (TokenColor::Attribute, "color"),
                (TokenColor::Literal, "#f6f4ee"),
                (TokenColor::Attribute, "margin"),
                (TokenColor::Number, "0"),
                (TokenColor::Punctuation, "}"),
            ],
        ),
        (
            "body {}",
            vec![
                (TokenColor::Keyword, "body"),
                (TokenColor::Punctuation, "{"),
                (TokenColor::Punctuation, "}"),
            ],
        ),
    ] {
        let toks = colors_of(line, Some(css));
        assert_roundtrip(line, &toks);
        for want in expected {
            assert!(
                toks.contains(&want),
                "expected {want:?} in {line:?}, got {toks:?}"
            );
        }
    }
}

#[test]
fn test_sfc_vue_svelte_astro_and_frontmatter_highlighting() {
    use crate::fence::{block_comment_states, fence_regions, region_at};

    let vue = lang_profile("vue").expect("vue profile");
    let svelte = lang_profile("svelte").expect("svelte profile");
    let astro = lang_profile("astro").expect("astro profile");

    let assert_roundtrip = |line: &str, toks: &[(TokenColor, &str)]| {
        let rebuilt: String = toks.iter().map(|t| t.1).collect();
        assert_eq!(rebuilt, line, "text roundtrip mismatch: {toks:?}");
    };

    // Vue: directive shorthands, JS/TS directive values, mustache interpolation,
    // plain attributes, and single-line `<script lang="ts">` / `<style lang="scss">`.
    for (line, expected) in [
        (
            "<button @click=\"increment(1)\" @submit.prevent=\"save()\" :class=\"{ active: isReady }\" v-if=\"items.length > 0\" v-for=\"item in items\" #header>Go</button>",
            vec![
                (TokenColor::Attribute, "@click"),
                (TokenColor::Function, "increment"),
                (TokenColor::Number, "1"),
                (TokenColor::Attribute, "@submit.prevent"),
                (TokenColor::Function, "save"),
                (TokenColor::Attribute, ":class"),
                (TokenColor::Attribute, "v-if"),
                (TokenColor::Number, "0"),
                (TokenColor::Attribute, "v-for"),
                (TokenColor::Keyword, "in"),
                (TokenColor::Attribute, "#header"),
            ],
        ),
        (
            "<div class=\"card\" v-cloak></div>",
            vec![
                (TokenColor::Attribute, "class"),
                (TokenColor::String, "\"card\""),
                (TokenColor::Attribute, "v-cloak"),
            ],
        ),
        (
            "<p>Total: {{ count + 1 }}</p>",
            vec![
                (TokenColor::Punctuation, "{{"),
                (TokenColor::Operator, "+"),
                (TokenColor::Number, "1"),
                (TokenColor::Punctuation, "}}"),
            ],
        ),
        (
            "<script lang=\"ts\">const n: number = 1;</script>",
            vec![(TokenColor::Keyword, "const"), (TokenColor::Number, "1")],
        ),
        (
            "<style lang=\"scss\">.box { color: #fff; }</style>",
            vec![
                (TokenColor::Type, "box"),
                (TokenColor::Attribute, "color"),
                (TokenColor::Literal, "#fff"),
            ],
        ),
    ] {
        let toks = colors_of(line, Some(vue));
        assert_roundtrip(line, &toks);
        for want in expected {
            assert!(
                toks.contains(&want),
                "Vue: expected {want:?} in {line:?}, got {toks:?}"
            );
        }
    }

    // Svelte: directives, braced attribute expressions, template blocks, inline expressions.
    for (line, expected) in [
        (
            "<button on:click={() => count += 1} class:active={isActive} {disabled}>Go</button>",
            vec![
                (TokenColor::Attribute, "on:click"),
                (TokenColor::Punctuation, "{"),
                (TokenColor::Operator, "="),
                (TokenColor::Operator, ">"),
                (TokenColor::Operator, "+"),
                (TokenColor::Number, "1"),
                (TokenColor::Attribute, "class:active"),
                (TokenColor::Punctuation, "}"),
            ],
        ),
        (
            "{#if count > 0}",
            vec![(TokenColor::Keyword, "#if"), (TokenColor::Number, "0")],
        ),
        (
            "{:else if count === 0}",
            vec![
                (TokenColor::Keyword, ":else"),
                (TokenColor::Keyword, "if"),
                (TokenColor::Operator, "="),
                (TokenColor::Number, "0"),
            ],
        ),
        ("{:else}", vec![(TokenColor::Keyword, ":else")]),
        ("{/if}", vec![(TokenColor::Keyword, "/if")]),
        (
            "{#each items as item (item.id)}",
            vec![(TokenColor::Keyword, "#each")],
        ),
        ("{/each}", vec![(TokenColor::Keyword, "/each")]),
        ("{@html rendered}", vec![(TokenColor::Keyword, "@html")]),
        (
            "{@const doubled = count * 2}",
            vec![(TokenColor::Keyword, "@const"), (TokenColor::Number, "2")],
        ),
        (
            "<p>{count + 1}</p>",
            vec![
                (TokenColor::Punctuation, "{"),
                (TokenColor::Operator, "+"),
                (TokenColor::Number, "1"),
                (TokenColor::Punctuation, "}"),
            ],
        ),
    ] {
        let toks = colors_of(line, Some(svelte));
        assert_roundtrip(line, &toks);
        for want in expected {
            assert!(
                toks.contains(&want),
                "Svelte: expected {want:?} in {line:?}, got {toks:?}"
            );
        }
    }

    // Astro: end-to-end frontmatter + template expressions + `<style is:global>` / `<script>`.
    let astro_doc = [
        "---",
        "interface Props { title: string; }",
        "const { title } = Astro.props;",
        "---",
        "<Layout title={title}>",
        "  <h1>{title.toUpperCase()}</h1>",
        "</Layout>",
        "<style is:global>",
        "  h1 { color: #f6f4ee; }",
        "</style>",
        "<script>",
        "  const ready = true;",
        "</script>",
    ];
    let regions = fence_regions(&astro_doc, Some(astro));
    let states = block_comment_states(&astro_doc, Some(astro), &regions);
    let classify_astro = |idx: usize| -> Vec<(TokenColor, &str)> {
        let line = astro_doc[idx];
        let rg = region_at(&regions, (idx + 1) as u32);
        let mut out = Vec::new();
        for_each_line_classified_token_with_context(
            line,
            astro_doc.get(idx + 1).copied(),
            Some(astro),
            rg,
            states.get(idx).copied().unwrap_or_default(),
            |t| out.push((t.color, t.text)),
        );
        assert_roundtrip(line, &out);
        out
    };
    assert_eq!(classify_astro(0), vec![(TokenColor::FenceBorder, "---")]);
    assert!(classify_astro(1).contains(&(TokenColor::Keyword, "interface")));
    assert!(classify_astro(2).contains(&(TokenColor::Keyword, "const")));
    assert_eq!(classify_astro(3), vec![(TokenColor::FenceBorder, "---")]);
    assert!(classify_astro(4).contains(&(TokenColor::Punctuation, "{")));
    assert!(classify_astro(5).contains(&(TokenColor::Function, "toUpperCase")));
    assert!(classify_astro(8).contains(&(TokenColor::Literal, "#f6f4ee")));
    assert!(classify_astro(11).contains(&(TokenColor::Keyword, "const")));
}

#[test]
fn test_scss_and_less_syntax_highlighting() {
    let scss = lang_profile("scss").expect("scss profile registered");
    let less = lang_profile("less").expect("less profile registered");
    let vue = lang_profile("vue").expect("vue profile registered");

    let assert_roundtrip = |line: &str, toks: &[(TokenColor, &str)]| {
        let rebuilt: String = toks.iter().map(|t| t.1).collect();
        assert_eq!(rebuilt, line, "text roundtrip mismatch: {toks:?}");
    };

    // SCSS lines.
    for (line, expected) in [
        (
            "// full-line SCSS comment",
            vec![(TokenColor::Comment, "// full-line SCSS comment")],
        ),
        (
            "  color: $primary; // trailing note",
            vec![
                (TokenColor::Attribute, "color"),
                (TokenColor::Type, "$primary"),
                (TokenColor::Comment, "// trailing note"),
            ],
        ),
        (
            "  background: url(https://example.com/a.png);",
            vec![
                (TokenColor::Attribute, "background"),
                (TokenColor::Function, "url"),
            ],
        ),
        (
            "$primary: #f59e0b !default;",
            vec![
                (TokenColor::Type, "$primary"),
                (TokenColor::Literal, "#f59e0b"),
                (TokenColor::Keyword, "!default"),
            ],
        ),
        (
            "$gap: 1rem !global;",
            vec![
                (TokenColor::Type, "$gap"),
                (TokenColor::Number, "1rem"),
                (TokenColor::Keyword, "!global"),
            ],
        ),
        (
            "  gap: tokens.$gap * 2;",
            vec![
                (TokenColor::Attribute, "gap"),
                (TokenColor::Type, "$gap"),
                (TokenColor::Operator, "*"),
                (TokenColor::Number, "2"),
            ],
        ),
        (
            "  &:hover {",
            vec![(TokenColor::Keyword, "&"), (TokenColor::Attribute, "hover")],
        ),
        ("  &--active {", vec![(TokenColor::Keyword, "&")]),
        (
            "  & > .child {",
            vec![
                (TokenColor::Keyword, "&"),
                (TokenColor::Operator, ">"),
                (TokenColor::Type, "child"),
            ],
        ),
        (
            ".icon-#{$name} {",
            vec![
                (TokenColor::Type, "icon-"),
                (TokenColor::Punctuation, "#{"),
                (TokenColor::Type, "$name"),
                (TokenColor::Punctuation, "}"),
            ],
        ),
        (
            "  width: calc(#{$gap} * 2);",
            vec![
                (TokenColor::Attribute, "width"),
                (TokenColor::Function, "calc"),
                (TokenColor::Punctuation, "#{"),
                (TokenColor::Type, "$gap"),
                (TokenColor::Punctuation, "}"),
                (TokenColor::Operator, "*"),
                (TokenColor::Number, "2"),
            ],
        ),
        (
            "@use \"tokens\" as t;",
            vec![
                (TokenColor::Keyword, "@use"),
                (TokenColor::String, "\"tokens\""),
                (TokenColor::Keyword, "as"),
            ],
        ),
        (
            "@forward \"colors\" with ($primary: #f59e0b);",
            vec![
                (TokenColor::Keyword, "@forward"),
                (TokenColor::Keyword, "with"),
                (TokenColor::Type, "$primary"),
                (TokenColor::Literal, "#f59e0b"),
            ],
        ),
        (
            "@mixin card($bg: #fff, $pad: 1rem) {",
            vec![
                (TokenColor::Keyword, "@mixin"),
                (TokenColor::Function, "card"),
                (TokenColor::Type, "$bg"),
                (TokenColor::Literal, "#fff"),
                (TokenColor::Type, "$pad"),
                (TokenColor::Number, "1rem"),
            ],
        ),
        (
            "@mixin clearfix {",
            vec![
                (TokenColor::Keyword, "@mixin"),
                (TokenColor::Function, "clearfix"),
            ],
        ),
        (
            "  @include clearfix;",
            vec![
                (TokenColor::Keyword, "@include"),
                (TokenColor::Function, "clearfix"),
            ],
        ),
        (
            "  @include card(1rem);",
            vec![
                (TokenColor::Keyword, "@include"),
                (TokenColor::Function, "card"),
                (TokenColor::Number, "1rem"),
            ],
        ),
        (
            "  @include m.card(t.$surface, m.rem(20));",
            vec![
                (TokenColor::Keyword, "@include"),
                (TokenColor::Default, "m"),
                (TokenColor::Function, "card"),
                (TokenColor::Default, "t"),
                (TokenColor::Type, "$surface"),
                (TokenColor::Function, "rem"),
                (TokenColor::Number, "20"),
            ],
        ),
        (
            "  @include m.clearfix;",
            vec![
                (TokenColor::Keyword, "@include"),
                (TokenColor::Default, "m"),
                (TokenColor::Function, "clearfix"),
            ],
        ),
        (
            "  @return ($px / 16) * 1rem;",
            vec![
                (TokenColor::Keyword, "@return"),
                (TokenColor::Type, "$px"),
                (TokenColor::Operator, "/"),
                (TokenColor::Number, "16"),
                (TokenColor::Operator, "*"),
                (TokenColor::Number, "1rem"),
            ],
        ),
        (
            ".#{$prefix}-dial {",
            vec![
                (TokenColor::Punctuation, "."),
                (TokenColor::Punctuation, "#{"),
                (TokenColor::Type, "$prefix"),
                (TokenColor::Punctuation, "}"),
                (TokenColor::Type, "-dial"),
            ],
        ),
        (
            "@function double($n) {",
            vec![
                (TokenColor::Keyword, "@function"),
                (TokenColor::Function, "double"),
                (TokenColor::Type, "$n"),
            ],
        ),
        (
            "  @return $n * 2;",
            vec![
                (TokenColor::Keyword, "@return"),
                (TokenColor::Type, "$n"),
                (TokenColor::Operator, "*"),
                (TokenColor::Number, "2"),
            ],
        ),
        (
            "@if $dark == true {",
            vec![
                (TokenColor::Keyword, "@if"),
                (TokenColor::Type, "$dark"),
                (TokenColor::Operator, "="),
                (TokenColor::Literal, "true"),
            ],
        ),
        (
            "@else if $size > 0 {",
            vec![
                (TokenColor::Keyword, "@else"),
                (TokenColor::Keyword, "if"),
                (TokenColor::Type, "$size"),
                (TokenColor::Operator, ">"),
                (TokenColor::Number, "0"),
            ],
        ),
        (
            "@each $k, $v in $map {",
            vec![
                (TokenColor::Keyword, "@each"),
                (TokenColor::Type, "$k"),
                (TokenColor::Type, "$v"),
                (TokenColor::Keyword, "in"),
                (TokenColor::Type, "$map"),
            ],
        ),
        (
            "@for $i from 1 through 4 {",
            vec![
                (TokenColor::Keyword, "@for"),
                (TokenColor::Type, "$i"),
                (TokenColor::Keyword, "from"),
                (TokenColor::Number, "1"),
                (TokenColor::Keyword, "through"),
                (TokenColor::Number, "4"),
            ],
        ),
    ] {
        let toks = colors_of(line, Some(scss));
        assert_roundtrip(line, &toks);
        for want in expected {
            assert!(
                toks.contains(&want),
                "SCSS: expected {want:?} in {line:?}, got {toks:?}"
            );
        }
    }

    let url_toks = colors_of("  background: url(https://example.com/a.png);", Some(scss));
    assert!(
        !url_toks.iter().any(|&(c, _)| c == TokenColor::Comment),
        "URL `https://` must not trigger line comment: {url_toks:?}"
    );

    // Single-line SCSS inside Vue `<style lang="scss">`.
    let vue_scss = colors_of(
        "<style lang=\"scss\">.box { color: $gold; }</style>",
        Some(vue),
    );
    assert_roundtrip(
        "<style lang=\"scss\">.box { color: $gold; }</style>",
        &vue_scss,
    );
    assert!(
        vue_scss.contains(&(TokenColor::Type, "$gold")),
        "Vue inline SCSS must classify `$gold` as Type: {vue_scss:?}"
    );

    // Less lines.
    for (line, expected) in [
        (
            "// Less line comment",
            vec![(TokenColor::Comment, "// Less line comment")],
        ),
        (
            "@primary: #f59e0b;",
            vec![
                (TokenColor::Type, "@primary"),
                (TokenColor::Literal, "#f59e0b"),
            ],
        ),
        (
            "@pad: 0.75rem;",
            vec![(TokenColor::Type, "@pad"), (TokenColor::Number, "0.75rem")],
        ),
        (
            "  color: @primary; // trailing",
            vec![
                (TokenColor::Attribute, "color"),
                (TokenColor::Type, "@primary"),
                (TokenColor::Comment, "// trailing"),
            ],
        ),
        (
            "  padding: @pad * 2;",
            vec![
                (TokenColor::Attribute, "padding"),
                (TokenColor::Type, "@pad"),
                (TokenColor::Operator, "*"),
                (TokenColor::Number, "2"),
            ],
        ),
        (
            "  &:focus-visible {",
            vec![
                (TokenColor::Keyword, "&"),
                (TokenColor::Attribute, "focus-visible"),
            ],
        ),
        (
            ".@{prefix}-dial {",
            vec![
                (TokenColor::Punctuation, "."),
                (TokenColor::Punctuation, "@{"),
                (TokenColor::Type, "prefix"),
                (TokenColor::Punctuation, "}"),
                (TokenColor::Type, "-dial"),
            ],
        ),
        (
            ".theme-@{name} {",
            vec![
                (TokenColor::Type, "theme-"),
                (TokenColor::Punctuation, "@{"),
                (TokenColor::Type, "name"),
                (TokenColor::Punctuation, "}"),
            ],
        ),
        (
            "@media (min-width: 48rem) {",
            vec![
                (TokenColor::Keyword, "@media"),
                (TokenColor::Attribute, "min-width"),
                (TokenColor::Number, "48rem"),
            ],
        ),
        (
            "@import \"base.less\";",
            vec![
                (TokenColor::Keyword, "@import"),
                (TokenColor::String, "\"base.less\""),
            ],
        ),
    ] {
        let toks = colors_of(line, Some(less));
        assert_roundtrip(line, &toks);
        for want in expected {
            assert!(
                toks.contains(&want),
                "Less: expected {want:?} in {line:?}, got {toks:?}"
            );
        }
    }
    let less_var = colors_of("@primary: #f59e0b;", Some(less));
    assert!(
        !less_var.iter().any(|&(c, _)| c == TokenColor::Keyword),
        "Less variable declaration must be Type, not Keyword: {less_var:?}"
    );
}

#[test]
fn test_yaml_toml_json_key_and_header_highlighting() {
    let yaml = lang_profile("yaml").expect("yaml profile");
    let toml = lang_profile("toml").expect("toml profile");
    let json = lang_profile("json").expect("json profile");

    let assert_roundtrip = |line: &str, toks: &[(TokenColor, &str)]| {
        let rebuilt: String = toks.iter().map(|t| t.1).collect();
        assert_eq!(rebuilt, line, "text roundtrip mismatch: {toks:?}");
    };

    // YAML.
    for (line, expected) in [
        (
            "stations:",
            vec![
                (TokenColor::Attribute, "stations"),
                (TokenColor::Punctuation, ":"),
            ],
        ),
        (
            "  - id: meridian",
            vec![
                (TokenColor::Punctuation, "-"),
                (TokenColor::Attribute, "id"),
                (TokenColor::Punctuation, ":"),
                (TokenColor::Default, "meridian"),
            ],
        ),
        (
            "  lat: -32.38 # south",
            vec![
                (TokenColor::Attribute, "lat"),
                (TokenColor::Number, "-32.38"),
                (TokenColor::Comment, "# south"),
            ],
        ),
        (
            "  draft: false",
            vec![
                (TokenColor::Attribute, "draft"),
                (TokenColor::Literal, "false"),
            ],
        ),
        (
            "  value: null",
            vec![
                (TokenColor::Attribute, "value"),
                (TokenColor::Literal, "null"),
            ],
        ),
        (
            "  base: &defaults",
            vec![
                (TokenColor::Attribute, "base"),
                (TokenColor::Type, "&defaults"),
            ],
        ),
        (
            "  <<: *defaults",
            vec![
                (TokenColor::Attribute, "<<"),
                (TokenColor::Type, "*defaults"),
            ],
        ),
        (
            "  tag: !!str foo",
            vec![(TokenColor::Attribute, "tag"), (TokenColor::Type, "!!str")],
        ),
        (
            "  \"@context\": \"https://schema.org\"",
            vec![
                (TokenColor::Attribute, "\"@context\""),
                (TokenColor::String, "\"https://schema.org\""),
            ],
        ),
        (
            "  url: https://example.com",
            vec![
                (TokenColor::Attribute, "url"),
                (TokenColor::Punctuation, ":"),
            ],
        ),
        (
            "  inline: { id: meridian, lat: 51.48 }",
            vec![
                (TokenColor::Attribute, "inline"),
                (TokenColor::Attribute, "id"),
                (TokenColor::Attribute, "lat"),
                (TokenColor::Number, "51.48"),
            ],
        ),
        (
            "  - solar",
            vec![
                (TokenColor::Punctuation, "-"),
                (TokenColor::Default, "solar"),
            ],
        ),
        (
            "  - \"astro\"",
            vec![
                (TokenColor::Punctuation, "-"),
                (TokenColor::String, "\"astro\""),
            ],
        ),
        (
            "  - 42",
            vec![(TokenColor::Punctuation, "-"), (TokenColor::Number, "42")],
        ),
        (
            "  script: |-",
            vec![
                (TokenColor::Attribute, "script"),
                (TokenColor::Operator, "|-"),
            ],
        ),
        ("# comment", vec![(TokenColor::Comment, "# comment")]),
        ("---", vec![(TokenColor::Punctuation, "---")]),
        ("...", vec![(TokenColor::Punctuation, "...")]),
    ] {
        let toks = colors_of(line, Some(yaml));
        assert_roundtrip(line, &toks);
        for want in expected {
            assert!(
                toks.contains(&want),
                "YAML: expected {want:?} in {line:?}, got {toks:?}"
            );
        }
    }
    let url_yaml = colors_of("  url: https://example.com", Some(yaml));
    assert!(
        !url_yaml
            .iter()
            .any(|&(c, t)| c == TokenColor::Attribute && t == "https"),
        "URL scheme must not be classified as YAML key: {url_yaml:?}"
    );

    // TOML.
    for (line, expected) in [
        (
            "[solar]",
            vec![
                (TokenColor::Punctuation, "["),
                (TokenColor::Type, "solar"),
                (TokenColor::Punctuation, "]"),
            ],
        ),
        (
            "[workspace.dependencies]",
            vec![
                (TokenColor::Type, "workspace"),
                (TokenColor::Punctuation, "."),
                (TokenColor::Type, "dependencies"),
            ],
        ),
        (
            "[[bin]]",
            vec![
                (TokenColor::Punctuation, "[["),
                (TokenColor::Type, "bin"),
                (TokenColor::Punctuation, "]]"),
            ],
        ),
        (
            "[target.'cfg(unix)'.dependencies]",
            vec![
                (TokenColor::Type, "target"),
                (TokenColor::Type, "'cfg(unix)'"),
                (TokenColor::Type, "dependencies"),
            ],
        ),
        (
            "title = \"Solar Dial\"",
            vec![
                (TokenColor::Attribute, "title"),
                (TokenColor::Operator, "="),
                (TokenColor::String, "\"Solar Dial\""),
            ],
        ),
        (
            "stage = 3",
            vec![
                (TokenColor::Attribute, "stage"),
                (TokenColor::Operator, "="),
                (TokenColor::Number, "3"),
            ],
        ),
        (
            "civil_twilight = -6",
            vec![
                (TokenColor::Attribute, "civil_twilight"),
                (TokenColor::Number, "-6"),
            ],
        ),
        (
            "enabled = true",
            vec![
                (TokenColor::Attribute, "enabled"),
                (TokenColor::Literal, "true"),
            ],
        ),
        (
            "profile.release.lto = true",
            vec![
                (TokenColor::Attribute, "profile"),
                (TokenColor::Attribute, "release"),
                (TokenColor::Attribute, "lto"),
                (TokenColor::Literal, "true"),
            ],
        ),
        (
            "\"a.b\" = 'raw\\path'",
            vec![
                (TokenColor::Attribute, "\"a.b\""),
                (TokenColor::String, "'raw\\path'"),
            ],
        ),
        (
            "serde = { version = \"1.0\", features = [\"derive\"] } # dep",
            vec![
                (TokenColor::Attribute, "serde"),
                (TokenColor::Attribute, "version"),
                (TokenColor::String, "\"1.0\""),
                (TokenColor::Attribute, "features"),
                (TokenColor::String, "\"derive\""),
                (TokenColor::Comment, "# dep"),
            ],
        ),
        (
            "  \"derive\", # ok",
            vec![
                (TokenColor::String, "\"derive\""),
                (TokenColor::Punctuation, ","),
                (TokenColor::Comment, "# ok"),
            ],
        ),
        (
            "updated = 2027-01-02",
            vec![
                (TokenColor::Attribute, "updated"),
                (TokenColor::Literal, "2027-01-02"),
            ],
        ),
    ] {
        let toks = colors_of(line, Some(toml));
        assert_roundtrip(line, &toks);
        for want in expected {
            assert!(
                toks.contains(&want),
                "TOML: expected {want:?} in {line:?}, got {toks:?}"
            );
        }
    }

    // JSON / JSONC.
    for (line, expected) in [
        (
            "  \"@context\": \"https://schema.org\",",
            vec![
                (TokenColor::Attribute, "\"@context\""),
                (TokenColor::Punctuation, ":"),
                (TokenColor::String, "\"https://schema.org\""),
            ],
        ),
        (
            "  { \"id\": \"meridian\", \"lat\": -32.38, \"active\": true, \"note\": null }",
            vec![
                (TokenColor::Attribute, "\"id\""),
                (TokenColor::String, "\"meridian\""),
                (TokenColor::Attribute, "\"lat\""),
                (TokenColor::Number, "-32.38"),
                (TokenColor::Attribute, "\"active\""),
                (TokenColor::Literal, "true"),
                (TokenColor::Attribute, "\"note\""),
                (TokenColor::Literal, "null"),
            ],
        ),
        (
            "  [\"a\", \"b\"]",
            vec![(TokenColor::String, "\"a\""), (TokenColor::String, "\"b\"")],
        ),
        ("  \"unclosed", vec![(TokenColor::String, "\"unclosed")]),
        (
            "  // jsonc comment",
            vec![(TokenColor::Comment, "// jsonc comment")],
        ),
        ("  /* block */", vec![(TokenColor::Comment, "/* block */")]),
    ] {
        let toks = colors_of(line, Some(json));
        assert_roundtrip(line, &toks);
        for want in expected {
            assert!(
                toks.contains(&want),
                "JSON: expected {want:?} in {line:?}, got {toks:?}"
            );
        }
    }
    let single_q = colors_of("'hello'", Some(json));
    assert_roundtrip("'hello'", &single_q);
    assert!(
        single_q
            .iter()
            .all(|&(c, _)| c != TokenColor::String && c != TokenColor::CharLiteral),
        "JSON must not treat single quotes as String: {single_q:?}"
    );
}

#[test]
fn test_js_template_literal_interpolation() {
    let assert_roundtrip = |line: &str, toks: &[(TokenColor, &str)]| {
        let joined: String = toks.iter().map(|&(_, t)| t).collect();
        assert_eq!(joined, line, "token stream must preserve exact input bytes");
    };

    let js = lang_profile("js").expect("js profile");
    let ts = lang_profile("ts").expect("ts profile");
    let go = lang_profile("go").expect("go profile");

    // Basic interpolation with property access, function call, and arithmetic.
    let basic = "const msg = `telemetry: ${station.id} (${count + 1})`;";
    let basic_toks = colors_of(basic, Some(js));
    assert_roundtrip(basic, &basic_toks);
    for want in [
        (TokenColor::Keyword, "const"),
        (TokenColor::String, "`telemetry: "),
        (TokenColor::Punctuation, "${"),
        (TokenColor::Default, "station"),
        (TokenColor::Punctuation, "."),
        (TokenColor::Default, "id"),
        (TokenColor::Punctuation, "}"),
        (TokenColor::String, " ("),
        (TokenColor::Default, "count"),
        (TokenColor::Operator, "+"),
        (TokenColor::Number, "1"),
        (TokenColor::String, ")`"),
    ] {
        assert!(
            basic_toks.contains(&want),
            "basic template: expected {want:?}, got {basic_toks:?}"
        );
    }

    // Nested template literal inside `${...}` and function call.
    let nested = "const s = `outer ${wrap(`inner ${x}`)} end`;";
    let nested_toks = colors_of(nested, Some(ts));
    assert_roundtrip(nested, &nested_toks);
    for want in [
        (TokenColor::String, "`outer "),
        (TokenColor::Function, "wrap"),
        (TokenColor::String, "`inner "),
        (TokenColor::Default, "x"),
        (TokenColor::String, "`"),
        (TokenColor::String, " end`"),
    ] {
        assert!(
            nested_toks.contains(&want),
            "nested template: expected {want:?}, got {nested_toks:?}"
        );
    }

    // Nested object braces and `}` inside a quoted string must not close `${...}` early.
    let braced = r#"const s = `val=${({ a: "}" }).a}`;"#;
    let braced_toks = colors_of(braced, Some(js));
    assert_roundtrip(braced, &braced_toks);
    for want in [
        (TokenColor::String, "`val="),
        (TokenColor::String, "\"}\""),
        (TokenColor::Default, "a"),
        (TokenColor::String, "`"),
    ] {
        assert!(
            braced_toks.contains(&want),
            "braced template: expected {want:?}, got {braced_toks:?}"
        );
    }

    // Escaped `${` and escaped backtick stay a single flat String token.
    let escaped = r#"const s = `literal \${not_expr} and \`tick\``;"#;
    let escaped_toks = colors_of(escaped, Some(js));
    assert_roundtrip(escaped, &escaped_toks);
    assert!(
        escaped_toks.contains(&(TokenColor::String, r#"`literal \${not_expr} and \`tick\``"#)),
        "escaped template must stay single String: {escaped_toks:?}"
    );

    // Plain backtick without interpolation stays a single String token.
    let plain = "const s = `plain`;";
    let plain_toks = colors_of(plain, Some(js));
    assert_roundtrip(plain, &plain_toks);
    assert!(plain_toks.contains(&(TokenColor::String, "`plain`")));

    // Unclosed template literal roundtrips cleanly without panicking.
    let unclosed = "const s = `hello ${x}";
    let unclosed_toks = colors_of(unclosed, Some(js));
    assert_roundtrip(unclosed, &unclosed_toks);

    // Non-ASCII Unicode inside template literal and interpolation.
    let unicode = "const s = `λ=${α + 1}°`;";
    let unicode_toks = colors_of(unicode, Some(ts));
    assert_roundtrip(unicode, &unicode_toks);
    for want in [
        (TokenColor::String, "`λ="),
        (TokenColor::Punctuation, "${"),
        (TokenColor::Default, "α"),
        (TokenColor::Operator, "+"),
        (TokenColor::Number, "1"),
        (TokenColor::Punctuation, "}"),
        (TokenColor::String, "°`"),
    ] {
        assert!(
            unicode_toks.contains(&want),
            "unicode template: expected {want:?}, got {unicode_toks:?}"
        );
    }

    // Go raw backtick string has NO `${...}` interpolation.
    let go_raw = "s := `hello ${not_interp}`";
    let go_toks = colors_of(go_raw, Some(go));
    assert_roundtrip(go_raw, &go_toks);
    assert!(
        go_toks.contains(&(TokenColor::String, "`hello ${not_interp}`")),
        "Go raw string must NOT interpolate: {go_toks:?}"
    );
}

#[test]
fn test_jsx_tsx_markup_highlighting() {
    let assert_roundtrip = |line: &str, toks: &[(TokenColor, &str)]| {
        let joined: String = toks.iter().map(|&(_, t)| t).collect();
        assert_eq!(joined, line, "token stream must preserve exact input bytes");
    };

    let jsx = lang_profile("jsx").expect("jsx profile");
    let tsx = lang_profile("tsx").expect("tsx profile");
    let ts = lang_profile("ts").expect("ts profile");
    assert_eq!(jsx.name, "jsx");
    assert_eq!(tsx.name, "jsx");
    assert_eq!(ts.name, "web");

    // Opening tag with string, braced expression, and boolean attributes.
    let open = r#"return <Button className="primary" onClick={handleClick} disabled>;"#;
    let open_toks = colors_of(open, Some(tsx));
    assert_roundtrip(open, &open_toks);
    for want in [
        (TokenColor::Keyword, "return"),
        (TokenColor::Punctuation, "<"),
        (TokenColor::Keyword, "Button"),
        (TokenColor::Attribute, "className"),
        (TokenColor::Operator, "="),
        (TokenColor::String, "\"primary\""),
        (TokenColor::Attribute, "onClick"),
        (TokenColor::Punctuation, "{"),
        (TokenColor::Default, "handleClick"),
        (TokenColor::Punctuation, "}"),
        (TokenColor::Attribute, "disabled"),
        (TokenColor::Punctuation, ">"),
    ] {
        assert!(
            open_toks.contains(&want),
            "JSX opening tag: expected {want:?}, got {open_toks:?}"
        );
    }

    // Self-closing dotted component with spread and nested object literal.
    let self_close = r##"<SolarDial.Header {...props} style={{ color: "#fff" }} />"##;
    let sc_toks = colors_of(self_close, Some(jsx));
    assert_roundtrip(self_close, &sc_toks);
    for want in [
        (TokenColor::Punctuation, "<"),
        (TokenColor::Keyword, "SolarDial.Header"),
        (TokenColor::Punctuation, "{"),
        (TokenColor::Operator, "."),
        (TokenColor::Default, "props"),
        (TokenColor::Punctuation, "}"),
        (TokenColor::Attribute, "style"),
        (TokenColor::String, "\"#fff\""),
        (TokenColor::Punctuation, "/>"),
    ] {
        assert!(
            sc_toks.contains(&want),
            "JSX self-closing: expected {want:?}, got {sc_toks:?}"
        );
    }

    // Fragments, nested tags, HTML entities, and child expression.
    let frag = "<><span>Station &mdash; {count + 1}</span></>";
    let frag_toks = colors_of(frag, Some(tsx));
    assert_roundtrip(frag, &frag_toks);
    for want in [
        (TokenColor::Punctuation, "<>"),
        (TokenColor::Keyword, "span"),
        (TokenColor::Literal, "&mdash;"),
        (TokenColor::Punctuation, "{"),
        (TokenColor::Default, "count"),
        (TokenColor::Operator, "+"),
        (TokenColor::Number, "1"),
        (TokenColor::Punctuation, "}"),
        (TokenColor::Punctuation, "</>"),
    ] {
        assert!(
            frag_toks.contains(&want),
            "JSX fragment: expected {want:?}, got {frag_toks:?}"
        );
    }

    // Recursive JSX inside `{...}` expression.
    let mapped = "{items.map((item) => <li key={item.id}>{item.name}</li>)}";
    let map_toks = colors_of(mapped, Some(tsx));
    assert_roundtrip(mapped, &map_toks);
    for want in [
        (TokenColor::Function, "map"),
        (TokenColor::Operator, "="),
        (TokenColor::Operator, ">"),
        (TokenColor::Keyword, "li"),
        (TokenColor::Attribute, "key"),
    ] {
        assert!(
            map_toks.contains(&want),
            "JSX recursive map: expected {want:?}, got {map_toks:?}"
        );
    }

    // JSX comment inside braces.
    let jsx_comment = "{/* Render dial */}";
    let jc_toks = colors_of(jsx_comment, Some(tsx));
    assert_roundtrip(jsx_comment, &jc_toks);
    assert_eq!(
        jc_toks,
        vec![
            (TokenColor::Punctuation, "{"),
            (TokenColor::Comment, "/* Render dial */"),
            (TokenColor::Punctuation, "}"),
        ]
    );

    // Multi-line opening tag head (unclosed at EOL).
    let ml_head = r#"<Button className="primary""#;
    let ml_toks = colors_of(ml_head, Some(tsx));
    assert_roundtrip(ml_head, &ml_toks);
    for want in [
        (TokenColor::Punctuation, "<"),
        (TokenColor::Keyword, "Button"),
        (TokenColor::Attribute, "className"),
        (TokenColor::String, "\"primary\""),
    ] {
        assert!(
            ml_toks.contains(&want),
            "JSX multiline head: expected {want:?}, got {ml_toks:?}"
        );
    }

    // TSX generic & comparison disambiguation (must NOT classify as JSX tags).
    let use_state = "const [count, setCount] = useState<number>(0);";
    let us_toks = colors_of(use_state, Some(tsx));
    assert_roundtrip(use_state, &us_toks);
    for want in [
        (TokenColor::Function, "useState"),
        (TokenColor::Punctuation, "<"),
        (TokenColor::Type, "number"),
        (TokenColor::Punctuation, ">"),
    ] {
        assert!(
            us_toks.contains(&want),
            "TSX generic call: expected {want:?}, got {us_toks:?}"
        );
    }

    let record = "const table: Record<string, User> = {};";
    let rec_toks = colors_of(record, Some(tsx));
    assert_roundtrip(record, &rec_toks);
    for want in [
        (TokenColor::Type, "Record"),
        (TokenColor::Punctuation, "<"),
        (TokenColor::Type, "string"),
        (TokenColor::Type, "User"),
        (TokenColor::Punctuation, ">"),
    ] {
        assert!(
            rec_toks.contains(&want),
            "TSX generic type: expected {want:?}, got {rec_toks:?}"
        );
    }

    for generic_arrow in [
        "const id = <T extends object>(x: T) => x;",
        "const id2 = <T,>(x: T) => x;",
        "const id3 = <T>(x: T) => x;",
    ] {
        let toks = colors_of(generic_arrow, Some(tsx));
        assert_roundtrip(generic_arrow, &toks);
        assert!(
            !toks
                .iter()
                .any(|&(c, t)| c == TokenColor::Keyword && t == "T"),
            "TSX arrow generic must NOT classify `T` as JSX tag in {generic_arrow:?}: {toks:?}"
        );
    }

    for cmp in [
        "if (a < b && c > d) return a;",
        "const ok = x < y || z > w;",
    ] {
        let toks = colors_of(cmp, Some(tsx));
        assert_roundtrip(cmp, &toks);
        let angles: Vec<_> = toks
            .iter()
            .filter(|&&(_, t)| t == "<" || t == ">")
            .collect();
        assert!(
            !angles.is_empty() && angles.iter().all(|&&(c, _)| c == TokenColor::Operator),
            "comparisons must stay Operator in {cmp:?}: {toks:?}"
        );
    }

    // Comments, strings, template literals, and regexes must not trigger JSX.
    assert!(
        colors_of("// <NotATag />", Some(tsx)).contains(&(TokenColor::Comment, "// <NotATag />"))
    );
    assert!(
        colors_of(r#"const s = "<NotATag />";"#, Some(tsx))
            .contains(&(TokenColor::String, "\"<NotATag />\""))
    );
    let tpl_not_jsx = "const s = `<NotATag ${x} />`;";
    let tpl_toks = colors_of(tpl_not_jsx, Some(tsx));
    assert_roundtrip(tpl_not_jsx, &tpl_toks);
    assert!(tpl_toks.contains(&(TokenColor::String, "`<NotATag ")));
    let regex_not_jsx = "const re = /<tag>/g;";
    let re_toks = colors_of(regex_not_jsx, Some(tsx));
    assert_roundtrip(regex_not_jsx, &re_toks);
    assert!(re_toks.contains(&(TokenColor::Regex, "/<tag>/g")));

    // `.ts` (web profile) must NOT interpret `<Button>` as JSX markup.
    let ts_angle = colors_of("return <Button>x;", Some(ts));
    assert!(
        !ts_angle
            .iter()
            .any(|&(c, t)| c == TokenColor::Keyword && t == "Button"),
        ".ts profile must NOT classify <Button> as JSX: {ts_angle:?}"
    );
}

#[test]
fn test_jsx_tsx_multiline_state_and_generic_components() {
    let assert_roundtrip = |line: &str, toks: &[(TokenColor, &str)]| {
        let joined: String = toks.iter().map(|&(_, t)| t).collect();
        assert_eq!(joined, line, "token stream must preserve exact input bytes");
    };

    let tsx = lang_profile("tsx").expect("tsx profile");
    let classify_lines = |lines: &[&'static str]| -> Vec<Vec<(TokenColor, &'static str)>> {
        let states = tsx.compute_block_comment_states(lines);
        assert_eq!(states.len(), lines.len());
        lines
            .iter()
            .zip(states)
            .map(|(&line, st)| {
                let toks: Vec<(TokenColor, &'static str)> =
                    classify_line_with_state(line, Some(tsx), None, st)
                        .into_iter()
                        .map(|t| (t.color, t.text))
                        .collect();
                assert_roundtrip(line, &toks);
                toks
            })
            .collect()
    };

    // 1. Generic JSX component calls (unclosed head and self-closing nested generic).
    let gen_head = "<DataTable<Station>";
    let gen_head_toks = colors_of(gen_head, Some(tsx));
    assert_roundtrip(gen_head, &gen_head_toks);
    for want in [
        (TokenColor::Punctuation, "<"),
        (TokenColor::Keyword, "DataTable"),
        (TokenColor::Type, "Station"),
        (TokenColor::Punctuation, ">"),
    ] {
        assert!(
            gen_head_toks.contains(&want),
            "generic JSX head: expected {want:?}, got {gen_head_toks:?}"
        );
    }

    let gen_sc = "<DataTable<Record<string, User>> rows={xs} />";
    let gen_sc_toks = colors_of(gen_sc, Some(tsx));
    assert_roundtrip(gen_sc, &gen_sc_toks);
    for want in [
        (TokenColor::Punctuation, "<"),
        (TokenColor::Keyword, "DataTable"),
        (TokenColor::Type, "Record"),
        (TokenColor::Type, "string"),
        (TokenColor::Type, "User"),
        (TokenColor::Attribute, "rows"),
        (TokenColor::Punctuation, "/>"),
    ] {
        assert!(
            gen_sc_toks.contains(&want),
            "generic JSX self-close: expected {want:?}, got {gen_sc_toks:?}"
        );
    }

    // 2. Multi-line opening tag with keyword-named, hyphenated, boolean, and braced attrs,
    //    followed by multi-line JSX child prose and closing tag.
    let tag_lines = [
        "<span",
        "  {...rest}",
        r#"  type="button""#,
        r#"  aria-live="polite""#,
        r#"  data-active={isOn ? "true" : "false"}"#,
        "  compact",
        "  style={{",
        r#"    display: "inline-flex","#,
        r#"    padding: compact ? "0.1rem" : "0.2rem","#,
        "  }}",
        ">",
        "  No matching observatories from the default catalog in this view.",
        "</span>",
    ];
    let tag_toks = classify_lines(&tag_lines);
    assert!(tag_toks[2].contains(&(TokenColor::Attribute, "type")));
    assert!(!tag_toks[2].contains(&(TokenColor::Keyword, "type")));
    assert!(tag_toks[3].contains(&(TokenColor::Attribute, "aria-live")));
    assert!(!tag_toks[3].contains(&(TokenColor::Operator, "-")));
    assert!(tag_toks[4].contains(&(TokenColor::Attribute, "data-active")));
    assert!(!tag_toks[4].contains(&(TokenColor::Operator, "-")));
    assert!(tag_toks[5].contains(&(TokenColor::Attribute, "compact")));
    assert!(tag_toks[6].contains(&(TokenColor::Attribute, "style")));
    assert!(tag_toks[7].contains(&(TokenColor::String, "\"inline-flex\"")));
    assert!(tag_toks[7].contains(&(TokenColor::Punctuation, ":")));
    assert!(tag_toks[8].contains(&(TokenColor::Operator, "?")));
    assert!(tag_toks[10].contains(&(TokenColor::Punctuation, ">")));
    assert!(
        tag_toks[11].iter().all(|&(c, _)| c == TokenColor::Default),
        "JSX child prose must stay Default: {:?}",
        tag_toks[11]
    );
    assert_eq!(
        tag_toks[12],
        vec![
            (TokenColor::Punctuation, "</"),
            (TokenColor::Keyword, "span"),
            (TokenColor::Punctuation, ">"),
        ]
    );

    // 3. Multi-line JSX children with HTML entities, inline expressions, and nested `.map`.
    let nested_lines = [
        "<svg>",
        "  <desc>",
        "    Solar altitude arc &mdash; current elevation {reading.elevation.toFixed(1)}&#176;",
        "  </desc>",
        "  <button",
        r#"    type="button""#,
        r#"    className="sort-header""#,
        "  >",
        "    Export CSV",
        "  </button>",
        "  {ZENITH_TICKS.map((deg) => {",
        "    const rad = (deg * Math.PI) / 180;",
        "    return (",
        "      <line",
        "        key={deg}",
        "        x1={x1.toFixed(1)}",
        "      />",
        "    );",
        "  })}",
        "</svg>",
    ];
    let nested_toks = classify_lines(&nested_lines);
    for want in [
        (TokenColor::Literal, "&mdash;"),
        (TokenColor::Literal, "&#176;"),
        (TokenColor::Function, "toFixed"),
        (TokenColor::Number, "1"),
    ] {
        assert!(
            nested_toks[2].contains(&want),
            "JSX child entity/expr line: expected {want:?}, got {:?}",
            nested_toks[2]
        );
    }
    assert!(
        !nested_toks[2]
            .iter()
            .any(|&(c, t)| c == TokenColor::Type && t.trim() == "Solar"),
        "JSX child prose word `Solar` must not be Type: {:?}",
        nested_toks[2]
    );
    assert!(nested_toks[4].contains(&(TokenColor::Keyword, "button")));
    assert!(nested_toks[5].contains(&(TokenColor::Attribute, "type")));
    assert!(nested_toks[6].contains(&(TokenColor::Attribute, "className")));
    assert!(
        nested_toks[8]
            .iter()
            .all(|&(c, _)| c == TokenColor::Default)
    );
    assert!(nested_toks[11].contains(&(TokenColor::Keyword, "const")));
    assert!(nested_toks[14].contains(&(TokenColor::Attribute, "key")));
    assert!(nested_toks[15].contains(&(TokenColor::Attribute, "x1")));

    // 4. Multi-line JSX block comment `{/* ... \n ... */}` returns to Children state.
    let comment_lines = [
        "<div>",
        "  {/* First comment line",
        "      second comment line */}",
        "  Plain text from catalog",
        "</div>",
    ];
    let comment_toks = classify_lines(&comment_lines);
    assert!(
        comment_toks[2]
            .iter()
            .any(|&(c, t)| c == TokenColor::Comment && t.contains("second comment line")),
        "multi-line JSX comment interior must be Comment: {:?}",
        comment_toks[2]
    );
    assert!(
        comment_toks[3]
            .iter()
            .all(|&(c, _)| c == TokenColor::Default),
        "JSX child prose after multi-line comment must stay Default: {:?}",
        comment_toks[3]
    );
}

#[test]
fn test_sql_syntax_highlighting() {
    let assert_roundtrip = |line: &str, toks: &[(TokenColor, &str)]| {
        let joined: String = toks.iter().map(|&(_, t)| t).collect();
        assert_eq!(joined, line, "token stream must preserve exact input bytes");
    };

    let sql = lang_profile("sql").expect("sql profile registered");
    assert_eq!(sql.name, "sql");

    for (line, expected) in [
        (
            r#"Create TABLE "stations" (id UUID PRIMARY KEY, name varchar(64) NOT NULL, elev NUMERIC(10, 2) DEFAULT 0, active BOOLEAN DEFAULT TRUE, meta JSONB, ts TIMESTAMPTZ);"#,
            vec![
                (TokenColor::Keyword, "Create"),
                (TokenColor::Keyword, "TABLE"),
                (TokenColor::Default, "\"stations\""),
                (TokenColor::Type, "UUID"),
                (TokenColor::Keyword, "PRIMARY"),
                (TokenColor::Keyword, "KEY"),
                (TokenColor::Type, "varchar"),
                (TokenColor::Keyword, "NOT"),
                (TokenColor::Literal, "NULL"),
                (TokenColor::Type, "NUMERIC"),
                (TokenColor::Number, "10"),
                (TokenColor::Number, "2"),
                (TokenColor::Keyword, "DEFAULT"),
                (TokenColor::Number, "0"),
                (TokenColor::Type, "BOOLEAN"),
                (TokenColor::Literal, "TRUE"),
                (TokenColor::Type, "JSONB"),
                (TokenColor::Type, "TIMESTAMPTZ"),
            ],
        ),
        (
            r#"INSERT INTO stations ("station_id", name) VALUES ($1, 'O''Brien') ON CONFLICT DO UPDATE SET name = :name RETURNING id;"#,
            vec![
                (TokenColor::Keyword, "INSERT"),
                (TokenColor::Keyword, "INTO"),
                (TokenColor::Default, "\"station_id\""),
                (TokenColor::Keyword, "VALUES"),
                (TokenColor::Type, "$1"),
                (TokenColor::String, "'O''Brien'"),
                (TokenColor::Keyword, "ON"),
                (TokenColor::Keyword, "CONFLICT"),
                (TokenColor::Keyword, "DO"),
                (TokenColor::Keyword, "UPDATE"),
                (TokenColor::Keyword, "SET"),
                (TokenColor::Type, ":name"),
                (TokenColor::Keyword, "RETURNING"),
            ],
        ),
        (
            r#"select COUNT(*), COALESCE(elev, 0), lower(name), "a""b" FROM stations LEFT JOIN obs ON obs.sid = stations.id WHERE elev >= 1e-5 AND status <> 'off' AND id IN (1, 2) AND EXISTS (SELECT 1) GROUP BY name HAVING COUNT(*) > 0 ORDER BY name DESC LIMIT 10;"#,
            vec![
                (TokenColor::Keyword, "select"),
                (TokenColor::Function, "COUNT"),
                (TokenColor::Function, "COALESCE"),
                (TokenColor::Function, "lower"),
                (TokenColor::Default, "\"a\"\"b\""),
                (TokenColor::Keyword, "LEFT"),
                (TokenColor::Keyword, "JOIN"),
                (TokenColor::Operator, ">="),
                (TokenColor::Number, "1e-5"),
                (TokenColor::Keyword, "AND"),
                (TokenColor::Operator, "<>"),
                (TokenColor::Keyword, "IN"),
                (TokenColor::Keyword, "EXISTS"),
                (TokenColor::Keyword, "GROUP"),
                (TokenColor::Keyword, "BY"),
                (TokenColor::Keyword, "HAVING"),
                (TokenColor::Keyword, "ORDER"),
                (TokenColor::Keyword, "DESC"),
                (TokenColor::Keyword, "LIMIT"),
            ],
        ),
        (
            "SELECT payload::jsonb->'a'->>'b', tags || 'x', meta @> '{}', 0x1F, 3.14, false, null, 'café' != 'x' AND a <= b;",
            vec![
                (TokenColor::Operator, "::"),
                (TokenColor::Type, "jsonb"),
                (TokenColor::Operator, "->"),
                (TokenColor::Operator, "->>"),
                (TokenColor::Operator, "||"),
                (TokenColor::Operator, "@>"),
                (TokenColor::Number, "0x1F"),
                (TokenColor::Number, "3.14"),
                (TokenColor::Literal, "false"),
                (TokenColor::Literal, "null"),
                (TokenColor::String, "'café'"),
                (TokenColor::Operator, "!="),
                (TokenColor::Operator, "<="),
                (TokenColor::Punctuation, ";"),
            ],
        ),
        (
            "SELECT 'it''s -- not comment' -- trailing note",
            vec![
                (TokenColor::String, "'it''s -- not comment'"),
                (TokenColor::Comment, "-- trailing note"),
            ],
        ),
        (
            "SELECT $$dollar quoted$$, E'esc\\n', `tick_id` FROM t; /* inline */",
            vec![
                (TokenColor::String, "$$dollar quoted$$"),
                (TokenColor::String, "E'esc\\n'"),
                (TokenColor::Default, "`tick_id`"),
                (TokenColor::Comment, "/* inline */"),
            ],
        ),
        (
            "SELECT 'unterminated",
            vec![
                (TokenColor::Keyword, "SELECT"),
                (TokenColor::String, "'unterminated"),
            ],
        ),
    ] {
        let toks = colors_of(line, Some(sql));
        assert_roundtrip(line, &toks);
        for want in expected {
            assert!(
                toks.contains(&want),
                "SQL: expected {want:?} in {line:?}, got {toks:?}"
            );
        }
    }

    // Ensure `varchar(64)` / `NUMERIC(10, 2)` are NOT misclassified as Function.
    let type_toks = colors_of("varchar(64) NUMERIC(10, 2)", Some(sql));
    assert!(!type_toks.iter().any(|&(c, _)| c == TokenColor::Function));
    // Ensure double-quoted identifiers are NOT misclassified as String.
    let ident_toks = colors_of(r#"SELECT "station_id" FROM t;"#, Some(sql));
    assert!(!ident_toks.iter().any(|&(c, _)| c == TokenColor::String));
    // Ensure `::jsonb` does NOT turn `:jsonb` into a bind parameter.
    let cast_toks = colors_of("x::jsonb", Some(sql));
    assert!(cast_toks.contains(&(TokenColor::Operator, "::")));
    assert!(cast_toks.contains(&(TokenColor::Type, "jsonb")));

    // Multi-line comment state: `-- /*` and `'it''s /*'` must NOT open a block comment.
    let lines = [
        "-- /* not a block comment",
        "SELECT 'it''s /* not a comment';",
        "/* real block",
        "   SELECT not_a_keyword;",
        "*/ SELECT 1;",
    ];
    let states = sql.compute_block_comment_states(&lines);
    assert_eq!(states[1].depth, 0);
    assert_eq!(states[2].depth, 0);
    assert_eq!(states[3].depth, 1);
    assert_eq!(states[4].depth, 1);
    let line_toks: Vec<Vec<(TokenColor, &str)>> = lines
        .iter()
        .zip(states)
        .map(|(&line, st)| {
            let toks: Vec<(TokenColor, &str)> = classify_line_with_state(line, Some(sql), None, st)
                .into_iter()
                .map(|t| (t.color, t.text))
                .collect();
            assert_roundtrip(line, &toks);
            toks
        })
        .collect();
    assert!(
        line_toks[3]
            .iter()
            .all(|&(c, t)| c == TokenColor::Comment || t.trim().is_empty())
    );
    assert!(line_toks[4].contains(&(TokenColor::Comment, "*/")));
    assert!(line_toks[4].contains(&(TokenColor::Keyword, "SELECT")));
    assert!(line_toks[4].contains(&(TokenColor::Number, "1")));

    // Polish items 1–4: PostgreSQL / PL/pgSQL keywords, `:=`, multi-line `$$` delimiters,
    // and `Function` suppression after `TABLE`, `REFERENCES`, `INTO`, `USING`, `AS`, `ON`.
    for (line, expected) in [
        (
            "ROWS BETWEEN 6 PRECEDING AND CURRENT ROW; FETCH FIRST 10 ROWS ONLY; NULLS LAST; FOLLOWING UNBOUNDED",
            vec![
                (TokenColor::Keyword, "PRECEDING"),
                (TokenColor::Keyword, "CURRENT"),
                (TokenColor::Keyword, "FIRST"),
                (TokenColor::Keyword, "ONLY"),
                (TokenColor::Keyword, "LAST"),
                (TokenColor::Keyword, "FOLLOWING"),
                (TokenColor::Keyword, "UNBOUNDED"),
            ],
        ),
        (
            "SIMILAR ARRAY WITHIN MATERIALIZED GENERATED ALWAYS STORED PARTITION BY RANGE (observed_at) LIST HASH OF FOR",
            vec![
                (TokenColor::Keyword, "SIMILAR"),
                (TokenColor::Keyword, "ARRAY"),
                (TokenColor::Keyword, "WITHIN"),
                (TokenColor::Keyword, "MATERIALIZED"),
                (TokenColor::Keyword, "GENERATED"),
                (TokenColor::Keyword, "ALWAYS"),
                (TokenColor::Keyword, "STORED"),
                (TokenColor::Keyword, "RANGE"),
                (TokenColor::Keyword, "LIST"),
                (TokenColor::Keyword, "HASH"),
                (TokenColor::Keyword, "OF"),
                (TokenColor::Keyword, "FOR"),
            ],
        ),
        (
            "RETURNS TRIGGER LANGUAGE plpgsql BEFORE AFTER INSTEAD EACH EXECUTE SAVEPOINT RELEASE EXPLAIN (ANALYZE, BUFFERS, VERBOSE)",
            vec![
                (TokenColor::Keyword, "RETURNS"),
                (TokenColor::Keyword, "LANGUAGE"),
                (TokenColor::Keyword, "BEFORE"),
                (TokenColor::Keyword, "AFTER"),
                (TokenColor::Keyword, "INSTEAD"),
                (TokenColor::Keyword, "EACH"),
                (TokenColor::Keyword, "EXECUTE"),
                (TokenColor::Keyword, "SAVEPOINT"),
                (TokenColor::Keyword, "RELEASE"),
                (TokenColor::Keyword, "ANALYZE"),
                (TokenColor::Keyword, "BUFFERS"),
                (TokenColor::Keyword, "VERBOSE"),
            ],
        ),
        (
            "DECLARE max_allowed CONSTANT NUMERIC := 20.0; RAISE EXCEPTION NOTICE WARNING; RETURN ELSIF LOOP WHILE EXIT PERFORM;",
            vec![
                (TokenColor::Keyword, "DECLARE"),
                (TokenColor::Keyword, "CONSTANT"),
                (TokenColor::Type, "NUMERIC"),
                (TokenColor::Operator, ":="),
                (TokenColor::Keyword, "RAISE"),
                (TokenColor::Keyword, "EXCEPTION"),
                (TokenColor::Keyword, "NOTICE"),
                (TokenColor::Keyword, "WARNING"),
                (TokenColor::Keyword, "RETURN"),
                (TokenColor::Keyword, "ELSIF"),
                (TokenColor::Keyword, "LOOP"),
                (TokenColor::Keyword, "WHILE"),
                (TokenColor::Keyword, "EXIT"),
                (TokenColor::Keyword, "PERFORM"),
            ],
        ),
        (
            "AS $$",
            vec![(TokenColor::Keyword, "AS"), (TokenColor::Punctuation, "$$")],
        ),
        (
            "$$;",
            vec![
                (TokenColor::Punctuation, "$$"),
                (TokenColor::Punctuation, ";"),
            ],
        ),
        (
            "CREATE TABLE IF NOT EXISTS telemetry.observations_archive (id BIGINT) REFERENCES telemetry.stations (id) INSERT INTO telemetry.observations (id) USING gin (payload) AS band(entry) ON telemetry.observations (id)",
            vec![
                (TokenColor::Keyword, "TABLE"),
                (TokenColor::Keyword, "IF"),
                (TokenColor::Keyword, "NOT"),
                (TokenColor::Keyword, "EXISTS"),
                (TokenColor::Default, "observations_archive"),
                (TokenColor::Keyword, "REFERENCES"),
                (TokenColor::Default, "stations"),
                (TokenColor::Keyword, "INTO"),
                (TokenColor::Default, "observations"),
                (TokenColor::Keyword, "USING"),
                (TokenColor::Default, "gin"),
                (TokenColor::Keyword, "AS"),
                (TokenColor::Default, "band"),
                (TokenColor::Keyword, "ON"),
            ],
        ),
        (
            "CREATE OR REPLACE FUNCTION telemetry.validate_observation() EXECUTE FUNCTION telemetry.validate_observation(); LEFT JOIN LATERAL jsonb_array_elements(o.payload->'bands') AS band(entry)",
            vec![
                (TokenColor::Function, "validate_observation"),
                (TokenColor::Function, "jsonb_array_elements"),
                (TokenColor::Default, "band"),
            ],
        ),
    ] {
        let toks = colors_of(line, Some(sql));
        assert_roundtrip(line, &toks);
        for want in expected {
            assert!(
                toks.contains(&want),
                "SQL polish: expected {want:?} in {line:?}, got {toks:?}"
            );
        }
    }

    // Explicitly verify `$$;` is never a single String token, and `validate_observation`
    // is classified as Function at both definition and EXECUTE FUNCTION call sites.
    let close_toks = colors_of("$$;", Some(sql));
    assert!(!close_toks.iter().any(|&(c, _)| c == TokenColor::String));
    let fn_sites = colors_of(
        "CREATE OR REPLACE FUNCTION telemetry.validate_observation() EXECUTE FUNCTION telemetry.validate_observation();",
        Some(sql),
    );
    assert_eq!(
        fn_sites
            .iter()
            .filter(|&&tok| tok == (TokenColor::Function, "validate_observation"))
            .count(),
        2
    );
    let table_toks = colors_of(
        "CREATE TABLE IF NOT EXISTS telemetry.observations_archive (id BIGINT) REFERENCES telemetry.stations (id) USING gin (payload) AS band(entry) ON telemetry.observations (id)",
        Some(sql),
    );
    assert!(
        !table_toks.iter().any(|&(c, _)| c == TokenColor::Function),
        "table/alias/index names after SQL DDL/clause keywords must not be Function: {table_toks:?}"
    );
}

#[test]
fn test_graphql_syntax_highlighting() {
    let assert_roundtrip = |line: &str, toks: &[(TokenColor, &str)]| {
        let joined: String = toks.iter().map(|&(_, t)| t).collect();
        assert_eq!(joined, line, "token stream must preserve exact input bytes");
    };

    let gql = lang_profile("graphql").expect("graphql profile registered");
    assert_eq!(gql.name, "graphql");

    for (line, expected) in [
        (
            "schema { query: Query mutation: Mutation subscription: Subscription }",
            vec![
                (TokenColor::Keyword, "schema"),
                (TokenColor::Punctuation, "{"),
                (TokenColor::Keyword, "query"),
                (TokenColor::Punctuation, ":"),
                (TokenColor::Type, "Query"),
                (TokenColor::Keyword, "mutation"),
                (TokenColor::Type, "Mutation"),
                (TokenColor::Keyword, "subscription"),
                (TokenColor::Type, "Subscription"),
                (TokenColor::Punctuation, "}"),
            ],
        ),
        (
            "type Station implements Node & Timestamped @key(fields: \"id\") { id: ID! type: StationKind! input: RecordObservationInput! on: Boolean }",
            vec![
                (TokenColor::Keyword, "type"),
                (TokenColor::Type, "Station"),
                (TokenColor::Keyword, "implements"),
                (TokenColor::Type, "Node"),
                (TokenColor::Operator, "&"),
                (TokenColor::Type, "Timestamped"),
                (TokenColor::Attribute, "@key"),
                (TokenColor::String, "\"id\""),
                (TokenColor::Type, "ID"),
                (TokenColor::Operator, "!"),
                (TokenColor::Default, "type"),
                (TokenColor::Type, "StationKind"),
                (TokenColor::Default, "input"),
                (TokenColor::Type, "RecordObservationInput"),
                (TokenColor::Default, "on"),
                (TokenColor::Type, "Boolean"),
            ],
        ),
        (
            "scalar UUID @specifiedBy(url: \"https://example.com\")",
            vec![
                (TokenColor::Keyword, "scalar"),
                (TokenColor::Type, "UUID"),
                (TokenColor::Attribute, "@specifiedBy"),
                (TokenColor::String, "\"https://example.com\""),
            ],
        ),
        (
            "interface Node { id: ID! } union Event = A | B enum Sky { CLEAR @deprecated(reason: \"old\") } input Filter @oneOf { id: ID }",
            vec![
                (TokenColor::Keyword, "interface"),
                (TokenColor::Keyword, "union"),
                (TokenColor::Operator, "|"),
                (TokenColor::Keyword, "enum"),
                (TokenColor::Literal, "CLEAR"),
                (TokenColor::Attribute, "@deprecated"),
                (TokenColor::Keyword, "input"),
                (TokenColor::Attribute, "@oneOf"),
            ],
        ),
        (
            "directive @rateLimit(maxCalls: Int! = 60) repeatable on FIELD_DEFINITION | OBJECT | INPUT_OBJECT",
            vec![
                (TokenColor::Keyword, "directive"),
                (TokenColor::Attribute, "@rateLimit"),
                (TokenColor::Type, "Int"),
                (TokenColor::Operator, "="),
                (TokenColor::Number, "60"),
                (TokenColor::Keyword, "repeatable"),
                (TokenColor::Keyword, "on"),
                (TokenColor::Literal, "FIELD_DEFINITION"),
                (TokenColor::Literal, "OBJECT"),
                (TokenColor::Literal, "INPUT_OBJECT"),
            ],
        ),
        (
            "extend schema @link(url: \"https://specs.apollo.dev/federation/v2.9\", import: [\"@key\"])",
            vec![
                (TokenColor::Keyword, "extend"),
                (TokenColor::Keyword, "schema"),
                (TokenColor::Attribute, "@link"),
                (TokenColor::Punctuation, "["),
                (TokenColor::Punctuation, "]"),
            ],
        ),
        (
            "query StationOverview($region: RegionCode!, $limit: Int = 25, $after: String) { observations(first: $limit, direction: DESC) { ...StationCore ... on OpticalReading @defer(if: true) @stream(initialCount: 3) { id } } }",
            vec![
                (TokenColor::Keyword, "query"),
                (TokenColor::Function, "StationOverview"),
                (TokenColor::Type, "$region"),
                (TokenColor::Type, "RegionCode"),
                (TokenColor::Type, "$limit"),
                (TokenColor::Number, "25"),
                (TokenColor::Type, "$after"),
                (TokenColor::Type, "String"),
                (TokenColor::Function, "observations"),
                (TokenColor::Literal, "DESC"),
                (TokenColor::Operator, "..."),
                (TokenColor::Type, "StationCore"),
                (TokenColor::Keyword, "on"),
                (TokenColor::Type, "OpticalReading"),
                (TokenColor::Attribute, "@defer"),
                (TokenColor::Literal, "true"),
                (TokenColor::Attribute, "@stream"),
                (TokenColor::Number, "3"),
            ],
        ),
        (
            "query Ping { check(lat: -32.3801, drift: 1.25e-3, ok: false, empty: null) } # trailing comment",
            vec![
                (TokenColor::Keyword, "query"),
                (TokenColor::Function, "Ping"),
                (TokenColor::Number, "-32.3801"),
                (TokenColor::Number, "1.25e-3"),
                (TokenColor::Literal, "false"),
                (TokenColor::Literal, "null"),
                (TokenColor::Comment, "# trailing comment"),
            ],
        ),
        (
            "fragment Core on Station { label: \"a\\\"b\", desc: \"\"\"hi \\\"\"\" there\"\"\" }",
            vec![
                (TokenColor::Keyword, "fragment"),
                (TokenColor::Type, "Core"),
                (TokenColor::Keyword, "on"),
                (TokenColor::Type, "Station"),
                (TokenColor::String, "\"a\\\"b\""),
                (TokenColor::String, "\"\"\"hi \\\"\"\" there\"\"\""),
            ],
        ),
    ] {
        let toks = colors_of(line, Some(gql));
        assert_roundtrip(line, &toks);
        for want in expected {
            assert!(
                toks.contains(&want),
                "GraphQL: expected {want:?} in {line:?}, got {toks:?}"
            );
        }
    }

    use crate::profile::GraphqlBlockStringState;

    // Single-line standalone description renders CommonMark Markdown with GraphQL code spans.
    let single_doc = r#""""Tracks **stations** via `@key` and [spec](https://graphql.org).""""#;
    let doc_toks = colors_of(single_doc, Some(gql));
    assert_roundtrip(single_doc, &doc_toks);
    assert_eq!(doc_toks[0], (TokenColor::Comment, r#"""""#));
    assert_eq!(
        doc_toks[doc_toks.len() - 1],
        (TokenColor::Comment, r#"""""#)
    );
    assert!(
        doc_toks.contains(&(TokenColor::Bold, "stations")),
        "{doc_toks:?}"
    );
    assert!(
        doc_toks.contains(&(TokenColor::Attribute, "@key")),
        "{doc_toks:?}"
    );
    assert!(
        doc_toks.contains(&(TokenColor::Link, "spec")),
        "{doc_toks:?}"
    );
    assert!(
        doc_toks.contains(&(TokenColor::Url, "https://graphql.org")),
        "{doc_toks:?}"
    );

    // Multi-line standalone `"""..."""` descriptions track `GraphqlBlockStringState::Doc`
    // and render CommonMark Markdown with GraphQL inline code spans.
    let doc_lines = [
        r#""""opening description"#,
        "# Overview",
        "**bold** and `TelemetryEvent`",
        "type NotKeyword",
        r#"end with escaped \""" still doc"#,
        r#"""" type Station { id: ID! }"#,
    ];
    let doc_states = gql.compute_block_comment_states(&doc_lines);
    assert_eq!(doc_states[0].graphql, GraphqlBlockStringState::None);
    assert_eq!(doc_states[1].graphql, GraphqlBlockStringState::Doc);
    assert_eq!(doc_states[2].graphql, GraphqlBlockStringState::Doc);
    assert_eq!(doc_states[3].graphql, GraphqlBlockStringState::Doc);
    assert_eq!(doc_states[4].graphql, GraphqlBlockStringState::Doc);
    assert_eq!(doc_states[5].graphql, GraphqlBlockStringState::Doc);
    let doc_line_toks: Vec<Vec<(TokenColor, &str)>> = doc_lines
        .iter()
        .zip(doc_states)
        .map(|(&line, st)| {
            let toks: Vec<(TokenColor, &str)> = classify_line_with_state(line, Some(gql), None, st)
                .into_iter()
                .map(|t| (t.color, t.text))
                .collect();
            assert_roundtrip(line, &toks);
            toks
        })
        .collect();
    assert_eq!(doc_line_toks[0][0], (TokenColor::Comment, r#"""""#));
    assert!(
        doc_line_toks[1]
            .iter()
            .any(|&(c, _)| c != TokenColor::String),
        "doc heading line must render as Markdown/Comment, got {:?}",
        doc_line_toks[1]
    );
    assert!(
        doc_line_toks[2].contains(&(TokenColor::Bold, "bold")),
        "{:?}",
        doc_line_toks[2]
    );
    assert!(
        doc_line_toks[2].contains(&(TokenColor::Type, "TelemetryEvent")),
        "{:?}",
        doc_line_toks[2]
    );
    assert!(
        doc_line_toks[3]
            .iter()
            .all(|&(c, t)| c == TokenColor::Comment || t.trim().is_empty()),
        "prose keyword inside GraphQL doc must stay Comment: {:?}",
        doc_line_toks[3]
    );
    assert!(
        doc_line_toks[4]
            .iter()
            .all(|&(c, t)| c == TokenColor::Comment || t.trim().is_empty()),
        "escaped triple-quote must not close GraphQL doc: {:?}",
        doc_line_toks[4]
    );
    assert!(doc_line_toks[5].contains(&(TokenColor::Comment, r#"""""#)));
    assert!(doc_line_toks[5].contains(&(TokenColor::Keyword, "type")));
    assert!(doc_line_toks[5].contains(&(TokenColor::Type, "Station")));
    assert!(doc_line_toks[5].contains(&(TokenColor::Type, "ID")));

    // Value block strings (`notes: """`) track `GraphqlBlockStringState::Value` and stay String.
    let val_lines = [
        r#"  notes: """"#,
        "# not a heading",
        "**not bold** and `not code`",
        r#"  """"#,
    ];
    let val_states = gql.compute_block_comment_states(&val_lines);
    assert_eq!(val_states[0].graphql, GraphqlBlockStringState::None);
    assert_eq!(val_states[1].graphql, GraphqlBlockStringState::Value);
    assert_eq!(val_states[2].graphql, GraphqlBlockStringState::Value);
    assert_eq!(val_states[3].graphql, GraphqlBlockStringState::Value);
    let val_line_toks: Vec<Vec<(TokenColor, &str)>> = val_lines
        .iter()
        .zip(val_states)
        .map(|(&line, st)| {
            let toks: Vec<(TokenColor, &str)> = classify_line_with_state(line, Some(gql), None, st)
                .into_iter()
                .map(|t| (t.color, t.text))
                .collect();
            assert_roundtrip(line, &toks);
            toks
        })
        .collect();
    assert!(val_line_toks[0].contains(&(TokenColor::String, r#"""""#)));
    assert_eq!(val_line_toks[1], vec![(TokenColor::String, val_lines[1])]);
    assert_eq!(val_line_toks[2], vec![(TokenColor::String, val_lines[2])]);
    assert_eq!(val_line_toks[3], vec![(TokenColor::String, val_lines[3])]);
}

#[test]
fn test_php_syntax_highlighting() {
    let assert_roundtrip = |line: &str, toks: &[(TokenColor, &str)]| {
        let joined: String = toks.iter().map(|&(_, t)| t).collect();
        assert_eq!(joined, line, "token stream must preserve exact input bytes");
    };

    let php_code = lang_profile("php_code").expect("php_code profile registered");
    assert_eq!(php_code.name, "php_code");

    for (line, expected) in [
        (
            "<?php declare(strict_types=1); namespace Solstice\\Observatory; use Attribute;",
            vec![
                (TokenColor::Punctuation, "<?php"),
                (TokenColor::Keyword, "declare"),
                (TokenColor::Keyword, "namespace"),
                (TokenColor::Type, "Solstice"),
                (TokenColor::Type, "Observatory"),
                (TokenColor::Keyword, "use"),
                (TokenColor::Type, "Attribute"),
            ],
        ),
        (
            "readonly class Station { public function display(string $name, float|int|null $elev): string { return $this->fmt($name); } }",
            vec![
                (TokenColor::Keyword, "readonly"),
                (TokenColor::Keyword, "class"),
                (TokenColor::Type, "Station"),
                (TokenColor::Keyword, "public"),
                (TokenColor::Keyword, "function"),
                (TokenColor::Function, "display"),
                (TokenColor::Type, "string"),
                (TokenColor::Punctuation, "$"),
                (TokenColor::Default, "name"),
                (TokenColor::Type, "float"),
                (TokenColor::Operator, "|"),
                (TokenColor::Type, "int"),
                (TokenColor::Literal, "null"),
                (TokenColor::Punctuation, "$"),
                (TokenColor::Default, "elev"),
                (TokenColor::Keyword, "return"),
                (TokenColor::Keyword, "$this"),
                (TokenColor::Operator, "->"),
                (TokenColor::Function, "fmt"),
            ],
        ),
        (
            "enum Region: string { case North = 'north'; } $x = match ($a) { 1 => true, default => false };",
            vec![
                (TokenColor::Keyword, "enum"),
                (TokenColor::Type, "Region"),
                (TokenColor::Keyword, "case"),
                (TokenColor::Type, "North"),
                (TokenColor::String, "'north'"),
                (TokenColor::Keyword, "match"),
                (TokenColor::Number, "1"),
                (TokenColor::Operator, "=>"),
                (TokenColor::Literal, "true"),
                (TokenColor::Keyword, "default"),
                (TokenColor::Literal, "false"),
            ],
        ),
        (
            "#[Route('/api/stations', methods: ['GET'])] # trailing comment",
            vec![
                (TokenColor::Punctuation, "#["),
                (TokenColor::Attribute, "Route"),
                (TokenColor::String, "'/api/stations'"),
                (TokenColor::Default, "methods"),
                (TokenColor::String, "'GET'"),
                (TokenColor::Punctuation, "]"),
                (TokenColor::Comment, "# trailing comment"),
            ],
        ),
        (
            r#"#[Override, \App\Route('/x')]"#,
            vec![
                (TokenColor::Punctuation, "#["),
                (TokenColor::Attribute, "Override"),
                (TokenColor::Attribute, "App"),
                (TokenColor::Attribute, "Route"),
                (TokenColor::String, "'/x'"),
                (TokenColor::Punctuation, "]"),
            ],
        ),
        (
            "$a?->b ??= $c <=> $d; $eq = ($a === $b) && ($c !== $d); $v = [...$xs]; self::call();",
            vec![
                (TokenColor::Operator, "?->"),
                (TokenColor::Operator, "??="),
                (TokenColor::Operator, "<=>"),
                (TokenColor::Operator, "==="),
                (TokenColor::Operator, "!=="),
                (TokenColor::Operator, "..."),
                (TokenColor::Keyword, "self"),
                (TokenColor::Operator, "::"),
                (TokenColor::Function, "call"),
            ],
        ),
        (
            "const A = 0x1F; const B = 0b1010; const C = 1_000; const D = 1.5e-3; $dir = __DIR__; $ok = fn(int $n): bool => $n > 0;",
            vec![
                (TokenColor::Number, "0x1F"),
                (TokenColor::Number, "0b1010"),
                (TokenColor::Number, "1_000"),
                (TokenColor::Number, "1.5e-3"),
                (TokenColor::Literal, "__DIR__"),
                (TokenColor::Keyword, "fn"),
                (TokenColor::Type, "int"),
                (TokenColor::Type, "bool"),
                (TokenColor::Operator, "=>"),
            ],
        ),
        (
            "foreach ($items as $item): endforeach; // comment",
            vec![
                (TokenColor::Keyword, "foreach"),
                (TokenColor::Keyword, "as"),
                (TokenColor::Keyword, "endforeach"),
                (TokenColor::Comment, "// comment"),
            ],
        ),
    ] {
        let toks = colors_of(line, Some(php_code));
        assert_roundtrip(line, &toks);
        for want in expected {
            assert!(
                toks.contains(&want),
                "PHP: expected {want:?} in {line:?}, got {toks:?}"
            );
        }
    }

    // PHPDoc multi-line block comment preserves state; `#[Route(...)]` does NOT start a comment.
    let doc_lines = [
        "/** Summary",
        " * @param string $code Station slug.",
        " * @return void",
        " */",
        "#[Route('/x')]",
        "public function go(): void {}",
    ];
    let states = php_code.compute_block_comment_states(&doc_lines);
    assert_eq!(states[0].depth, 0);
    assert_eq!(states[1].depth, 1);
    assert!(states[1].is_doc);
    assert_eq!(states[4].depth, 0);
    assert_eq!(states[5].depth, 0);

    // PHPDoc bare types (`list<string>`, `array<string, float|int|null>`, `Generator<int, string>`)
    // and `$param` names inside `/** ... */` doc blocks.
    for (line, st, expected) in [
        (
            " * @param list<string> $methods Allowed HTTP verbs.",
            BlockCommentState::doc(1),
            vec![
                (TokenColor::Attribute, "@param"),
                (TokenColor::Type, "list"),
                (TokenColor::Punctuation, "<"),
                (TokenColor::Type, "string"),
                (TokenColor::Punctuation, ">"),
                (TokenColor::Punctuation, "$"),
                (TokenColor::Default, "methods"),
                (TokenColor::Comment, " Allowed HTTP verbs."),
            ],
        ),
        (
            "/** @var array<string, float|int|null> */",
            BlockCommentState::default(),
            vec![
                (TokenColor::Attribute, "@var"),
                (TokenColor::Type, "array"),
                (TokenColor::Punctuation, "<"),
                (TokenColor::Type, "string"),
                (TokenColor::Punctuation, ","),
                (TokenColor::Type, "float"),
                (TokenColor::Operator, "|"),
                (TokenColor::Type, "int"),
                (TokenColor::Literal, "null"),
                (TokenColor::Punctuation, ">"),
            ],
        ),
        (
            " * @return Generator<int, string> Streamed lines.",
            BlockCommentState::doc(1),
            vec![
                (TokenColor::Attribute, "@return"),
                (TokenColor::Type, "Generator"),
                (TokenColor::Type, "int"),
                (TokenColor::Type, "string"),
                (TokenColor::Comment, " Streamed lines."),
            ],
        ),
        (
            " * @var string $code Station slug.",
            BlockCommentState::doc(1),
            vec![
                (TokenColor::Attribute, "@var"),
                (TokenColor::Type, "string"),
                (TokenColor::Punctuation, "$"),
                (TokenColor::Default, "code"),
                (TokenColor::Comment, " Station slug."),
            ],
        ),
        (
            " * @param $untyped Bare untyped param.",
            BlockCommentState::doc(1),
            vec![
                (TokenColor::Attribute, "@param"),
                (TokenColor::Punctuation, "$"),
                (TokenColor::Default, "untyped"),
                (TokenColor::Comment, " Bare untyped param."),
            ],
        ),
        (
            " * @return string Formatted station title.",
            BlockCommentState::doc(1),
            vec![
                (TokenColor::Attribute, "@return"),
                (TokenColor::Type, "string"),
                (TokenColor::Comment, " Formatted station title."),
            ],
        ),
        (
            " * @param callable(float): float $fn",
            BlockCommentState::doc(1),
            vec![
                (TokenColor::Attribute, "@param"),
                (TokenColor::Type, "callable"),
                (TokenColor::Punctuation, "("),
                (TokenColor::Type, "float"),
                (TokenColor::Punctuation, ")"),
                (TokenColor::Punctuation, ":"),
                (TokenColor::Default, " "),
                (TokenColor::Type, "float"),
                (TokenColor::Punctuation, "$"),
                (TokenColor::Default, "fn"),
            ],
        ),
        (
            " * @param string ...$args Extra arguments.",
            BlockCommentState::doc(1),
            vec![
                (TokenColor::Attribute, "@param"),
                (TokenColor::Type, "string"),
                (TokenColor::Operator, "..."),
                (TokenColor::Punctuation, "$"),
                (TokenColor::Default, "args"),
                (TokenColor::Comment, " Extra arguments."),
            ],
        ),
        (
            " * @return callable(list<Complex>, int, string): Complex",
            BlockCommentState::doc(1),
            vec![
                (TokenColor::Attribute, "@return"),
                (TokenColor::Type, "callable"),
                (TokenColor::Type, "list"),
                (TokenColor::Type, "Complex"),
                (TokenColor::Type, "int"),
                (TokenColor::Type, "string"),
                (TokenColor::Punctuation, ":"),
                (TokenColor::Type, "Complex"),
            ],
        ),
        (
            " * @param callable(int): callable(string): ?bool $cb",
            BlockCommentState::doc(1),
            vec![
                (TokenColor::Attribute, "@param"),
                (TokenColor::Type, "callable"),
                (TokenColor::Type, "int"),
                (TokenColor::Type, "string"),
                (TokenColor::Operator, "?"),
                (TokenColor::Type, "bool"),
                (TokenColor::Punctuation, "$"),
                (TokenColor::Default, "cb"),
            ],
        ),
        (
            " * @return string: plain description",
            BlockCommentState::doc(1),
            vec![
                (TokenColor::Attribute, "@return"),
                (TokenColor::Type, "string"),
                (TokenColor::Punctuation, ":"),
                (TokenColor::Comment, " plain description"),
            ],
        ),
    ] {
        let toks: Vec<(TokenColor, &str)> =
            classify_line_with_state(line, Some(php_code), None, st)
                .into_iter()
                .map(|t| (t.color, t.text))
                .collect();
        assert_roundtrip(line, &toks);
        for want in expected {
            assert!(
                toks.contains(&want),
                "PHPDoc: expected {want:?} in {line:?}, got {toks:?}"
            );
        }
    }

    // Hybrid HTML+PHP markup host.
    let php_host = lang_profile("php").expect("php host profile registered");
    for (line, expected) in [
        (
            "<h1><?= htmlspecialchars($name) ?></h1>",
            vec![
                (TokenColor::Keyword, "h1"),
                (TokenColor::Punctuation, "<?="),
                (TokenColor::Function, "htmlspecialchars"),
                (TokenColor::Punctuation, "$"),
                (TokenColor::Default, "name"),
                (TokenColor::Punctuation, "?>"),
            ],
        ),
        (
            "<?php if ($a > $b): ?>",
            vec![
                (TokenColor::Punctuation, "<?php"),
                (TokenColor::Keyword, "if"),
                (TokenColor::Punctuation, "$"),
                (TokenColor::Default, "a"),
                (TokenColor::Operator, ">"),
                (TokenColor::Punctuation, "$"),
                (TokenColor::Default, "b"),
                (TokenColor::Punctuation, "?>"),
            ],
        ),
        (
            r#"<span class="badge <?= $cls ?>">ok</span>"#,
            vec![
                (TokenColor::Keyword, "span"),
                (TokenColor::Attribute, "class"),
                (TokenColor::Punctuation, "<?="),
                (TokenColor::Punctuation, "$"),
                (TokenColor::Default, "cls"),
                (TokenColor::Punctuation, "?>"),
            ],
        ),
        (
            r#"<option value="<?= $val ?>" <?= $sel === $val ? 'selected' : '' ?>>"#,
            vec![
                (TokenColor::Keyword, "option"),
                (TokenColor::Attribute, "value"),
                (TokenColor::Punctuation, "$"),
                (TokenColor::Default, "sel"),
                (TokenColor::Operator, "==="),
                (TokenColor::String, "'selected'"),
                (TokenColor::Punctuation, "?>"),
            ],
        ),
    ] {
        let toks = colors_of(line, Some(php_host));
        assert_roundtrip(line, &toks);
        for want in expected {
            assert!(
                toks.contains(&want),
                "PHP host: expected {want:?} in {line:?}, got {toks:?}"
            );
        }
    }

    // CLI shebang on PHP host is a Comment; non-PHP HTML host leaves it Default.
    assert_eq!(
        colors_of("#!/usr/bin/env php", Some(php_host)),
        vec![(TokenColor::Comment, "#!/usr/bin/env php")]
    );
    let html_host = lang_profile("html").expect("html host profile registered");
    assert_eq!(
        colors_of("#!not-php", Some(html_host)),
        vec![(TokenColor::Default, "#!not-php")]
    );

    // Multi-line PHP nowdoc (`<<<'TXT'`) and indented heredoc (`<<<INFO`) stay String.
    let nowdoc_lines = [
        "        return <<<'TXT'",
        "Solstice elevation estimates include nominal atmospheric refraction.",
        "/* not a comment",
        "TXT;",
        "        return 1;",
    ];
    let nd_states = php_code.compute_block_comment_states(&nowdoc_lines);
    let nd_toks: Vec<Vec<(TokenColor, &str)>> = nowdoc_lines
        .iter()
        .zip(nd_states)
        .map(|(&line, st)| {
            let toks: Vec<(TokenColor, &str)> =
                classify_line_with_state(line, Some(php_code), None, st)
                    .into_iter()
                    .map(|t| (t.color, t.text))
                    .collect();
            assert_roundtrip(line, &toks);
            toks
        })
        .collect();
    assert!(nd_toks[0].contains(&(TokenColor::String, "<<<'TXT'")));
    assert_eq!(nd_toks[1], vec![(TokenColor::String, nowdoc_lines[1])]);
    assert_eq!(nd_toks[2], vec![(TokenColor::String, nowdoc_lines[2])]);
    assert_eq!(
        nd_toks[3],
        vec![(TokenColor::String, "TXT"), (TokenColor::Punctuation, ";")]
    );
    assert!(nd_toks[4].contains(&(TokenColor::Keyword, "return")));
    assert!(nd_toks[4].contains(&(TokenColor::Number, "1")));

    let heredoc_lines = [
        "        return <<<INFO",
        "Station {$this->code}: online",
        "    INFO;",
    ];
    let hd_states = php_code.compute_block_comment_states(&heredoc_lines);
    let hd_toks: Vec<Vec<(TokenColor, &str)>> = heredoc_lines
        .iter()
        .zip(hd_states)
        .map(|(&line, st)| {
            let toks: Vec<(TokenColor, &str)> =
                classify_line_with_state(line, Some(php_code), None, st)
                    .into_iter()
                    .map(|t| (t.color, t.text))
                    .collect();
            assert_roundtrip(line, &toks);
            toks
        })
        .collect();
    assert_eq!(hd_toks[1], vec![(TokenColor::String, heredoc_lines[1])]);
    assert_eq!(
        hd_toks[2],
        vec![
            (TokenColor::Default, "    "),
            (TokenColor::String, "INFO"),
            (TokenColor::Punctuation, ";"),
        ]
    );

    // Strings and comments containing `<<<TXT` must NOT enter heredoc state.
    for non_hd in [r#"$s = "<<<TXT";"#, "// <<<TXT"] {
        let lines = [non_hd, "return 1;"];
        let sts = php_code.compute_block_comment_states(&lines);
        assert_eq!(
            sts[1].php,
            crate::profile::PhpMultilineState::None,
            "must not enter PHP heredoc state for {non_hd:?}"
        );
    }
}

#[test]
fn test_html_template_syntax_highlighting() {
    use crate::profile::MarkupMultilineState;

    let assert_roundtrip = |line: &str, toks: &[(TokenColor, &str)]| {
        let joined: String = toks.iter().map(|(_, s)| *s).collect();
        assert_eq!(joined, line, "roundtrip mismatch for {line:?}");
    };
    let assert_has =
        |line: &str, prof: Option<&crate::profile::LangProfile>, want: &[(TokenColor, &str)]| {
            let toks = colors_of(line, prof);
            assert_roundtrip(line, &toks);
            for item in want {
                assert!(
                    toks.contains(item),
                    "expected {item:?} in {line:?} ({:?}), got {toks:?}",
                    prof.map(|p| p.name)
                );
            }
        };

    // --- Jinja2 / Django / Nunjucks / Twig ---
    let jinja = lang_profile("jinja").expect("jinja profile registered");
    assert_has(
        "{% extends 'base.html' %}",
        Some(jinja),
        &[
            (TokenColor::Punctuation, "{%"),
            (TokenColor::Keyword, "extends"),
            (TokenColor::String, "'base.html'"),
            (TokenColor::Punctuation, "%}"),
        ],
    );
    assert_has(
        "{% if s.elev > 1500 and not s.hidden %}",
        Some(jinja),
        &[
            (TokenColor::Keyword, "if"),
            (TokenColor::Operator, ">"),
            (TokenColor::Number, "1500"),
            (TokenColor::Keyword, "and"),
            (TokenColor::Keyword, "not"),
        ],
    );
    assert_has(
        "{{ s.elev | round(1) | default('n/a') }}",
        Some(jinja),
        &[
            (TokenColor::Punctuation, "{{"),
            (TokenColor::Operator, "|"),
            (TokenColor::Function, "round"),
            (TokenColor::Number, "1"),
            (TokenColor::Function, "default"),
            (TokenColor::String, "'n/a'"),
            (TokenColor::Punctuation, "}}"),
        ],
    );
    assert_has(
        "{%- macro badge(text) -%}{{- text -}}{%- endmacro -%}",
        Some(jinja),
        &[
            (TokenColor::Punctuation, "{%-"),
            (TokenColor::Keyword, "macro"),
            (TokenColor::Function, "badge"),
            (TokenColor::Punctuation, "-%}"),
            (TokenColor::Punctuation, "{{-"),
            (TokenColor::Punctuation, "-}}"),
            (TokenColor::Keyword, "endmacro"),
        ],
    );
    assert_has(
        r#"<option value="{{ s.code }}" {% if sel %}selected{% endif %}>"#,
        Some(jinja),
        &[
            (TokenColor::Keyword, "option"),
            (TokenColor::Attribute, "value"),
            (TokenColor::Punctuation, "{{"),
            (TokenColor::Punctuation, "}}"),
            (TokenColor::Punctuation, "{%"),
            (TokenColor::Keyword, "if"),
            (TokenColor::Keyword, "endif"),
        ],
    );
    // Multi-line Jinja comment state.
    let jinja_lines = ["{# opening comment", "still comment", "end #}<div>ok</div>"];
    let j_states = jinja.compute_block_comment_states(&jinja_lines);
    assert_eq!(j_states[1].markup, MarkupMultilineState::JinjaComment);
    assert_eq!(j_states[2].markup, MarkupMultilineState::JinjaComment);
    let j2_toks: Vec<(TokenColor, &str)> =
        classify_line_with_state(jinja_lines[2], Some(jinja), None, j_states[2])
            .into_iter()
            .map(|t| (t.color, t.text))
            .collect();
    assert_roundtrip(jinja_lines[2], &j2_toks);
    assert!(j2_toks.contains(&(TokenColor::Comment, "end #}")));
    assert!(j2_toks.contains(&(TokenColor::Keyword, "div")));

    // Embedded `<style>` / `<script>` fence regions work in Jinja templates.
    let j_fence_lines = [
        "<style>",
        ".dial { color: #fff; }",
        "</style>",
        "<script>",
        "const x = 1;",
        "</script>",
    ];
    let j_fences = crate::fence::fence_regions(&j_fence_lines, Some(jinja));
    assert_eq!(j_fences.len(), 2);
    assert_eq!(j_fences[0].lang.as_deref(), Some("css"));
    assert_eq!(j_fences[1].lang.as_deref(), Some("js"));

    // --- Handlebars / Mustache ---
    let hbs = lang_profile("hbs").expect("hbs profile registered");
    assert_has(
        "{{! inline comment }}",
        Some(hbs),
        &[(TokenColor::Comment, "{{! inline comment }}")],
    );
    assert_has(
        "{{#each stations as |station|}}",
        Some(hbs),
        &[
            (TokenColor::Punctuation, "{{"),
            (TokenColor::Keyword, "#each"),
            (TokenColor::Keyword, "as"),
            (TokenColor::Punctuation, "|"),
            (TokenColor::Punctuation, "}}"),
        ],
    );
    assert_has(
        "{{#if (gt station.elev 1500)}}{{else}}{{/if}}",
        Some(hbs),
        &[
            (TokenColor::Keyword, "#if"),
            (TokenColor::Function, "gt"),
            (TokenColor::Number, "1500"),
            (TokenColor::Keyword, "else"),
            (TokenColor::Keyword, "/if"),
        ],
    );
    assert_has(
        "{{> badge label=station.region idx=@index self=this.name}}",
        Some(hbs),
        &[
            (TokenColor::Punctuation, ">"),
            (TokenColor::Function, "badge"),
            (TokenColor::Attribute, "label"),
            (TokenColor::Operator, "="),
            (TokenColor::Attribute, "@index"),
            (TokenColor::Keyword, "this"),
        ],
    );
    assert_has(
        "{{{ rawHtml }}}",
        Some(hbs),
        &[
            (TokenColor::Punctuation, "{{{"),
            (TokenColor::Punctuation, "}}}"),
        ],
    );
    assert_has(
        r#"<button class="btn {{#if active}}is-on{{/if}}" {{#if disabled}}disabled{{/if}}>go</button>"#,
        Some(hbs),
        &[
            (TokenColor::Keyword, "button"),
            (TokenColor::Attribute, "class"),
            (TokenColor::Keyword, "#if"),
            (TokenColor::Keyword, "/if"),
        ],
    );
    // Multi-line Handlebars block comment `{{!-- ... --}}` ignores inner `}}`.
    let hbs_lines = [
        "{{!-- block comment",
        "still }} inside",
        "done --}}<span>hi</span>",
    ];
    let h_states = hbs.compute_block_comment_states(&hbs_lines);
    assert_eq!(h_states[1].markup, MarkupMultilineState::HbsBlockComment);
    assert_eq!(h_states[2].markup, MarkupMultilineState::HbsBlockComment);
    let h2_toks: Vec<(TokenColor, &str)> =
        classify_line_with_state(hbs_lines[2], Some(hbs), None, h_states[2])
            .into_iter()
            .map(|t| (t.color, t.text))
            .collect();
    assert_roundtrip(hbs_lines[2], &h2_toks);
    assert!(h2_toks.contains(&(TokenColor::Comment, "done --}}")));
    assert!(h2_toks.contains(&(TokenColor::Keyword, "span")));

    // --- Go html/template ---
    let gotmpl = lang_profile("gotmpl").expect("gotmpl profile registered");
    assert_has(
        r#"{{- define "almanac" -}}"#,
        Some(gotmpl),
        &[
            (TokenColor::Punctuation, "{{-"),
            (TokenColor::Keyword, "define"),
            (TokenColor::String, r#""almanac""#),
            (TokenColor::Punctuation, "-}}"),
        ],
    );
    assert_has(
        "      {{range .Stations}}",
        Some(gotmpl),
        &[
            (TokenColor::Default, "      "),
            (TokenColor::Punctuation, "{{"),
            (TokenColor::Keyword, "range"),
            (TokenColor::Punctuation, "."),
            (TokenColor::Default, "Stations"),
            (TokenColor::Punctuation, "}}"),
        ],
    );
    assert_has(
        "    <p>Elevation: {{station.elev}} m</p>",
        Some(hbs),
        &[
            (TokenColor::Default, "Elevation: "),
            (TokenColor::Punctuation, "{{"),
            (TokenColor::Punctuation, "}}"),
            (TokenColor::Default, " m"),
        ],
    );
    assert_has(
        "{{range $i, $s := .Stations}}",
        Some(gotmpl),
        &[
            (TokenColor::Keyword, "range"),
            (TokenColor::Punctuation, "$"),
            (TokenColor::Default, "i"),
            (TokenColor::Default, "s"),
            (TokenColor::Operator, ":="),
            (TokenColor::Punctuation, "."),
            (TokenColor::Default, "Stations"),
        ],
    );
    assert_has(
        "{{if and $s.Active (gt $s.Elev 0)}}",
        Some(gotmpl),
        &[
            (TokenColor::Keyword, "if"),
            (TokenColor::Function, "and"),
            (TokenColor::Function, "gt"),
            (TokenColor::Number, "0"),
        ],
    );
    assert_has(
        r#"{{$s.Elev | printf "%.1f"}}"#,
        Some(gotmpl),
        &[
            (TokenColor::Punctuation, "$"),
            (TokenColor::Operator, "|"),
            (TokenColor::Function, "printf"),
            (TokenColor::String, r#""%.1f""#),
        ],
    );
    assert_has(
        r#"{{template "footer" .}}"#,
        Some(gotmpl),
        &[
            (TokenColor::Keyword, "template"),
            (TokenColor::String, r#""footer""#),
        ],
    );
    assert_has(
        r#"<option value="{{.Code}}" {{if .Selected}}selected{{end}}>"#,
        Some(gotmpl),
        &[
            (TokenColor::Keyword, "option"),
            (TokenColor::Attribute, "value"),
            (TokenColor::Keyword, "if"),
            (TokenColor::Keyword, "end"),
        ],
    );
    // Multi-line Go template comment `{{/* ... */}}`.
    let go_lines = ["{{/* opening", "middle", "close */ -}}<div>ok</div>"];
    let g_states = gotmpl.compute_block_comment_states(&go_lines);
    assert_eq!(g_states[1].markup, MarkupMultilineState::GoTplComment);
    assert_eq!(g_states[2].markup, MarkupMultilineState::GoTplComment);
    let g2_toks: Vec<(TokenColor, &str)> =
        classify_line_with_state(go_lines[2], Some(gotmpl), None, g_states[2])
            .into_iter()
            .map(|t| (t.color, t.text))
            .collect();
    assert_roundtrip(go_lines[2], &g2_toks);
    assert!(g2_toks.contains(&(TokenColor::Comment, "close */ -}}")));
    assert!(g2_toks.contains(&(TokenColor::Keyword, "div")));

    // Standard HTML profile must NOT treat template delimiters as template tags.
    let html = lang_profile("html").expect("html profile registered");
    for plain in ["{{ x }}", "{% if a %}", "{# comment #}"] {
        assert_eq!(
            colors_of(plain, Some(html)),
            vec![(TokenColor::Default, plain)]
        );
    }
}

#[test]
fn test_java_syntax_highlighting() {
    let java = lang_profile("java").expect("java profile registered");
    assert_eq!(java.name, "java");

    let assert_has = |line: &str, want: &[(TokenColor, &str)]| {
        let toks = colors_of(line, Some(java));
        let joined: String = toks.iter().map(|(_, s)| *s).collect();
        assert_eq!(joined, line, "roundtrip mismatch for {line:?}");
        for item in want {
            assert!(
                toks.contains(item),
                "expected {item:?} in {line:?}, got {toks:?}"
            );
        }
    };

    assert_has(
        "package calcus; import java.util.Map;",
        &[
            (TokenColor::Keyword, "package"),
            (TokenColor::Keyword, "import"),
            (TokenColor::Type, "Map"),
        ],
    );
    assert_has(
        "public sealed interface Expr permits NumberExpr, CallExpr {}",
        &[
            (TokenColor::Keyword, "public"),
            (TokenColor::Keyword, "sealed"),
            (TokenColor::Keyword, "interface"),
            (TokenColor::Type, "Expr"),
            (TokenColor::Keyword, "permits"),
            (TokenColor::Type, "NumberExpr"),
            (TokenColor::Type, "CallExpr"),
        ],
    );
    assert_has(
        "public record Complex(double re, double im) {}",
        &[
            (TokenColor::Keyword, "public"),
            (TokenColor::Keyword, "record"),
            (TokenColor::Type, "Complex"),
            (TokenColor::Type, "double"),
        ],
    );
    assert_has(
        "try { var x = switch (expr) { case NumberExpr n when n.value() == 0 -> null; default -> true; }; } catch (Exception e) { return false; } finally {}",
        &[
            (TokenColor::Keyword, "try"),
            (TokenColor::Keyword, "var"),
            (TokenColor::Keyword, "switch"),
            (TokenColor::Keyword, "case"),
            (TokenColor::Keyword, "when"),
            (TokenColor::Operator, "-"),
            (TokenColor::Operator, ">"),
            (TokenColor::Literal, "null"),
            (TokenColor::Keyword, "default"),
            (TokenColor::Literal, "true"),
            (TokenColor::Keyword, "catch"),
            (TokenColor::Type, "Exception"),
            (TokenColor::Keyword, "return"),
            (TokenColor::Literal, "false"),
            (TokenColor::Keyword, "finally"),
        ],
    );
    assert_has(
        "@SuppressWarnings(\"unchecked\")",
        &[
            (TokenColor::Attribute, "SuppressWarnings"),
            (TokenColor::String, "\"unchecked\""),
        ],
    );
    assert_has(
        "    @Override public String toString()",
        &[
            (TokenColor::Attribute, "Override"),
            (TokenColor::Keyword, "public"),
            (TokenColor::Type, "String"),
            (TokenColor::Function, "toString"),
        ],
    );
    assert_has(
        "boolean ok = x instanceof String && n == 1_000 || h == 0xFF;",
        &[
            (TokenColor::Type, "boolean"),
            (TokenColor::Keyword, "instanceof"),
            (TokenColor::Type, "String"),
            (TokenColor::Number, "1_000"),
            (TokenColor::Number, "0xFF"),
        ],
    );
    assert_has(
        "char ch = '\\n'; int s = a >>> 1; var fn = Math::sqrt;",
        &[
            (TokenColor::Type, "char"),
            (TokenColor::CharLiteral, "'\\n'"),
            (TokenColor::Type, "int"),
            (TokenColor::Operator, ">"),
            (TokenColor::Punctuation, ":"),
        ],
    );

    // Javadoc `@param` and `@return`.
    let doc_lines = [
        "/**",
        " * @param value Input value.",
        " * @return Formatted text.",
        " */",
    ];
    let doc_states = java.compute_block_comment_states(&doc_lines);
    let p_toks: Vec<(TokenColor, &str)> =
        classify_line_with_state(doc_lines[1], Some(java), None, doc_states[1])
            .into_iter()
            .map(|t| (t.color, t.text))
            .collect();
    assert!(p_toks.contains(&(TokenColor::Attribute, "@param")));
    assert!(p_toks.contains(&(TokenColor::Default, "value")));

    // Multi-line Java `"""..."""` text block (including escaped `\"""`).
    let tb_lines = [
        r#"        String usage = """"#,
        "usage: calcus [OPTIONS] <EXPR>...",
        r#"escaped \""" stays inside"#,
        r#"            """;"#,
        "        return usage;",
    ];
    let tb_states = java.compute_block_comment_states(&tb_lines);
    assert!(!tb_states[0].triple_quote);
    assert!(tb_states[1].triple_quote);
    assert!(tb_states[2].triple_quote);
    assert!(tb_states[3].triple_quote);
    assert!(!tb_states[4].triple_quote);
    let tb_toks: Vec<Vec<(TokenColor, &str)>> = tb_lines
        .iter()
        .zip(tb_states)
        .map(|(&line, st)| {
            let toks: Vec<(TokenColor, &str)> =
                classify_line_with_state(line, Some(java), None, st)
                    .into_iter()
                    .map(|t| (t.color, t.text))
                    .collect();
            let joined: String = toks.iter().map(|(_, s)| *s).collect();
            assert_eq!(joined, line, "roundtrip mismatch for {line:?}");
            toks
        })
        .collect();
    assert!(tb_toks[0].contains(&(TokenColor::String, r#"""""#)));
    assert_eq!(tb_toks[1], vec![(TokenColor::String, tb_lines[1])]);
    assert_eq!(tb_toks[2], vec![(TokenColor::String, tb_lines[2])]);
    assert!(tb_toks[3].contains(&(TokenColor::String, r#"            """"#)));
    assert!(tb_toks[3].contains(&(TokenColor::Punctuation, ";")));
    assert!(tb_toks[4].contains(&(TokenColor::Keyword, "return")));

    // Single-line text block stays String and does not leak state.
    let single_tb = [r#"String s = """hello""";"#, "return s;"];
    let single_states = java.compute_block_comment_states(&single_tb);
    assert!(!single_states[1].triple_quote);
    assert_has(single_tb[0], &[(TokenColor::String, r#""""hello""""#)]);

    // Generics `<...>` and diamond operator `<>` are Punctuation; relational `<`/`>` stay Operator.
    assert_has(
        "List<Expr> items = new ArrayList<>(); Map<String, List<Complex>> m;",
        &[
            (TokenColor::Type, "List"),
            (TokenColor::Punctuation, "<"),
            (TokenColor::Punctuation, ">"),
            (TokenColor::Type, "ArrayList"),
            (TokenColor::Type, "Map"),
            (TokenColor::Type, "Complex"),
        ],
    );
    let rel_toks = colors_of("if (a < b && c > d)", Some(java));
    assert!(rel_toks.contains(&(TokenColor::Operator, "<")));
    assert!(rel_toks.contains(&(TokenColor::Operator, ">")));

    // Java numeric suffixes (`d`/`f`/`L`) and `0b` / `0x` literals (ASCII and Unicode paths).
    for line in [
        "double a = 0.5d; float b = 3.14f; long c = 42L; int d = 0b1010_0101; long e = 0xFF_ABL;",
        "double a = 0.5d; float b = 3.14f; long c = 42L; int d = 0b1010_0101; long e = 0xFF_ABL; // café",
    ] {
        assert_has(
            line,
            &[
                (TokenColor::Number, "0.5d"),
                (TokenColor::Number, "3.14f"),
                (TokenColor::Number, "42L"),
                (TokenColor::Number, "0b1010_0101"),
                (TokenColor::Number, "0xFF_ABL"),
            ],
        );
    }
}

#[test]
fn test_kotlin_syntax_highlighting() {
    let kt = lang_profile("kt").expect("kotlin profile registered");
    assert_eq!(kt.name, "kotlin");

    let assert_has = |line: &str, expected: &[(TokenColor, &str)]| {
        let toks = colors_of(line, Some(kt));
        let joined: String = toks.iter().map(|(_, s)| *s).collect();
        assert_eq!(joined, line, "roundtrip mismatch for {line:?}");
        for &(color, text) in expected {
            assert!(
                toks.contains(&(color, text)),
                "expected ({color:?}, {text:?}) in {toks:?} for line {line:?}"
            );
        }
    };

    // Keywords, literals, builtin types, and `fun` declaration name highlighting.
    assert_has(
        "package calcus; import kotlin.math.PI",
        &[
            (TokenColor::Keyword, "package"),
            (TokenColor::Keyword, "import"),
        ],
    );
    assert_has(
        "sealed interface Expr; data class Num(val v: Double) : Expr; object Empty",
        &[
            (TokenColor::Keyword, "sealed"),
            (TokenColor::Keyword, "interface"),
            (TokenColor::Keyword, "data"),
            (TokenColor::Keyword, "class"),
            (TokenColor::Keyword, "val"),
            (TokenColor::Keyword, "object"),
            (TokenColor::Type, "Expr"),
            (TokenColor::Type, "Num"),
            (TokenColor::Type, "Double"),
            (TokenColor::Type, "Empty"),
        ],
    );
    assert_has(
        "companion object { suspend inline fun <reified T> parse(x: List<T>): T where T : Any { return x.first() } }",
        &[
            (TokenColor::Keyword, "companion"),
            (TokenColor::Keyword, "suspend"),
            (TokenColor::Keyword, "inline"),
            (TokenColor::Keyword, "fun"),
            (TokenColor::Keyword, "reified"),
            (TokenColor::Keyword, "where"),
            (TokenColor::Punctuation, "<"),
            (TokenColor::Punctuation, ">"),
            (TokenColor::Type, "List"),
            (TokenColor::Type, "Any"),
            (TokenColor::Function, "parse"),
        ],
    );
    assert_has(
        "override lateinit var name: String; typealias Fn = (Int) -> Unit; val ok = true && false && null != x",
        &[
            (TokenColor::Keyword, "override"),
            (TokenColor::Keyword, "lateinit"),
            (TokenColor::Keyword, "var"),
            (TokenColor::Keyword, "typealias"),
            (TokenColor::Type, "String"),
            (TokenColor::Type, "Int"),
            (TokenColor::Type, "Unit"),
            (TokenColor::Literal, "true"),
            (TokenColor::Literal, "false"),
            (TokenColor::Literal, "null"),
            (TokenColor::Operator, "-"),
            (TokenColor::Operator, ">"),
        ],
    );
    assert_has(
        "fun evaluate(args: List<Double>): Double = when (val x = args.get(0)) { in 0..10 -> x; is Double -> x as Double; else -> by }",
        &[
            (TokenColor::Function, "evaluate"),
            (TokenColor::Keyword, "when"),
            (TokenColor::Function, "get"),
            (TokenColor::Keyword, "in"),
            (TokenColor::Keyword, "is"),
            (TokenColor::Keyword, "as"),
            (TokenColor::Default, "by"),
            (TokenColor::Operator, "."),
        ],
    );
    assert_has("val x by lazy { 1 }", &[(TokenColor::Keyword, "by")]);
    assert_has(
        "class Impl(b: Base) : List<Int> by b",
        &[(TokenColor::Keyword, "by"), (TokenColor::Type, "List")],
    );

    // Annotations including use-site targets and inline parameter annotations; labels are NOT attributes.
    assert_has(
        "@JvmStatic fun setup() {}",
        &[
            (TokenColor::Attribute, "@"),
            (TokenColor::Attribute, "JvmStatic"),
            (TokenColor::Function, "setup"),
        ],
    );
    assert_has(
        r#"@get:JvmName("getValue") val v: Int = 1"#,
        &[
            (TokenColor::Attribute, "@"),
            (TokenColor::Attribute, "get"),
            (TokenColor::Punctuation, ":"),
            (TokenColor::Attribute, "JvmName"),
            (TokenColor::String, r#""getValue""#),
            (TokenColor::Keyword, "val"),
        ],
    );
    assert_has(
        r#"@file:Suppress("UNUSED")"#,
        &[
            (TokenColor::Attribute, "@"),
            (TokenColor::Attribute, "file"),
            (TokenColor::Punctuation, ":"),
            (TokenColor::Attribute, "Suppress"),
            (TokenColor::String, r#""UNUSED""#),
        ],
    );
    assert_has(
        r#"fun f(@Suppress("X") a: Int) = a"#,
        &[
            (TokenColor::Attribute, "@"),
            (TokenColor::Attribute, "Suppress"),
            (TokenColor::String, r#""X""#),
            (TokenColor::Type, "Int"),
        ],
    );
    let label_toks = colors_of("return@loop this@Outer", Some(kt));
    assert!(
        !label_toks.iter().any(|(c, _)| *c == TokenColor::Attribute),
        "labels must not highlight as Attribute: {label_toks:?}"
    );

    // Nested block comments (single-line and multi-line).
    assert_has(
        "/* outer /* inner */ still comment */ val x = 1",
        &[
            (TokenColor::Comment, "/* outer /* inner */ still comment */"),
            (TokenColor::Keyword, "val"),
            (TokenColor::Number, "1"),
        ],
    );
    let nc_lines = [
        "/* outer",
        "   /* inner */",
        "   still comment */",
        "val x = 1",
    ];
    let nc_states = kt.compute_block_comment_states(&nc_lines);
    assert_eq!(nc_states[1].depth, 1);
    assert_eq!(nc_states[2].depth, 1);
    assert_eq!(nc_states[3].depth, 0);
    assert_eq!(
        classify_line_with_state(nc_lines[2], Some(kt), None, nc_states[2])
            .into_iter()
            .map(|t| (t.color, t.text))
            .collect::<Vec<_>>(),
        vec![
            (TokenColor::Default, "   "),
            (TokenColor::Comment, "still comment */"),
        ]
    );

    // KDoc `@param` tags.
    let doc_lines = ["/**", " * @param value Input value.", " */"];
    let doc_states = kt.compute_block_comment_states(&doc_lines);
    let doc_toks: Vec<(TokenColor, &str)> =
        classify_line_with_state(doc_lines[1], Some(kt), None, doc_states[1])
            .into_iter()
            .map(|t| (t.color, t.text))
            .collect();
    assert!(doc_toks.contains(&(TokenColor::Attribute, "@param")));
    assert!(doc_toks.contains(&(TokenColor::Default, "value")));

    // Raw triple-quoted strings (literal backslashes + multi-line interpolation).
    let raw_single = r#"val p = """\""" + 1"#;
    assert_has(
        raw_single,
        &[
            (TokenColor::String, r#""""\""""#),
            (TokenColor::Operator, "+"),
            (TokenColor::Number, "1"),
        ],
    );
    let tb_lines = [
        r#"val usage = """"#,
        "usage: $name ${x + 1}",
        r#"path C:\tmp\file"#,
        r#"""".trimIndent()"#,
        "val done = true",
    ];
    let tb_states = kt.compute_block_comment_states(&tb_lines);
    assert!(!tb_states[0].triple_quote);
    assert!(tb_states[1].triple_quote);
    assert!(tb_states[2].triple_quote);
    assert!(tb_states[3].triple_quote);
    assert!(!tb_states[4].triple_quote);
    let tb1: Vec<(TokenColor, &str)> =
        classify_line_with_state(tb_lines[1], Some(kt), None, tb_states[1])
            .into_iter()
            .map(|t| (t.color, t.text))
            .collect();
    assert!(tb1.contains(&(TokenColor::Punctuation, "$")));
    assert!(tb1.contains(&(TokenColor::Default, "name")));
    assert!(tb1.contains(&(TokenColor::Punctuation, "${")));
    assert!(tb1.contains(&(TokenColor::Number, "1")));
    assert!(tb1.contains(&(TokenColor::Punctuation, "}")));
    let tb3: Vec<(TokenColor, &str)> =
        classify_line_with_state(tb_lines[3], Some(kt), None, tb_states[3])
            .into_iter()
            .map(|t| (t.color, t.text))
            .collect();
    assert!(tb3.contains(&(TokenColor::Function, "trimIndent")));

    // Double-quoted string interpolation (including nested quotes inside `${...}` and `\$lit`).
    assert_has(
        r#"val s = "hello $name, ${a + map["k"]}, \$lit""#,
        &[
            (TokenColor::String, r#""hello "#),
            (TokenColor::Punctuation, "$"),
            (TokenColor::Default, "name"),
            (TokenColor::Punctuation, "${"),
            (TokenColor::String, r#""k""#),
            (TokenColor::Punctuation, "}"),
            (TokenColor::String, r#", \$lit""#),
        ],
    );

    // Operators and numeric literals (ASCII and Unicode).
    let op_toks = colors_of(
        "val r = a?.b ?: c!!; val fnRef = ::parse; val eq = a === b || a !== b; val rng = 0..<n",
        Some(kt),
    );
    for (op, expected_color) in [
        ("?", TokenColor::Operator),
        ("!", TokenColor::Operator),
        ("=", TokenColor::Operator),
        ("|", TokenColor::Operator),
        (".", TokenColor::Operator),
        ("<", TokenColor::Operator),
    ] {
        assert!(
            op_toks.contains(&(expected_color, op)),
            "expected ({expected_color:?}, {op:?}) in {op_toks:?}"
        );
    }
    for line in [
        "val a = 1_000_000L; val b = 0xFF_EC; val c = 0b1010_0101; val d = 1.5f; val e = 42u; val f = 42UL; val r = 1..10",
        "val a = 1_000_000L; val b = 0xFF_EC; val c = 0b1010_0101; val d = 1.5f; val e = 42u; val f = 42UL; val r = 1..10 // café",
    ] {
        assert_has(
            line,
            &[
                (TokenColor::Number, "1_000_000L"),
                (TokenColor::Number, "0xFF_EC"),
                (TokenColor::Number, "0b1010_0101"),
                (TokenColor::Number, "1.5f"),
                (TokenColor::Number, "42u"),
                (TokenColor::Number, "42UL"),
                (TokenColor::Number, "1"),
                (TokenColor::Operator, "."),
                (TokenColor::Number, "10"),
            ],
        );
    }

    // Generic function calls (including nested/nullable type args and trailing lambdas).
    assert_has(
        "val tokens = mutableListOf<Token>()",
        &[
            (TokenColor::Function, "mutableListOf"),
            (TokenColor::Punctuation, "<"),
            (TokenColor::Type, "Token"),
            (TokenColor::Punctuation, ">"),
        ],
    );
    assert_has(
        r#"tasks.register<JavaExec>("unitTest")"#,
        &[
            (TokenColor::Function, "register"),
            (TokenColor::Punctuation, "<"),
            (TokenColor::Type, "JavaExec"),
            (TokenColor::Punctuation, ">"),
        ],
    );
    assert_has(
        "val m = mutableMapOf<String, List<Token?>>()",
        &[
            (TokenColor::Function, "mutableMapOf"),
            (TokenColor::Punctuation, "<"),
            (TokenColor::Type, "String"),
            (TokenColor::Type, "List"),
            (TokenColor::Type, "Token"),
            (TokenColor::Punctuation, ">"),
        ],
    );
    assert_has(
        r#"val xs = buildList<String> { add("a") }"#,
        &[
            (TokenColor::Function, "buildList"),
            (TokenColor::Punctuation, "<"),
            (TokenColor::Type, "String"),
            (TokenColor::Punctuation, ">"),
            (TokenColor::Function, "add"),
        ],
    );
    assert_has(
        "if (a < b && c > d) {",
        &[
            (TokenColor::Default, "a"),
            (TokenColor::Operator, "<"),
            (TokenColor::Operator, ">"),
        ],
    );

    // Contextual / modifier / soft keywords vs. identifiers.
    assert_has(
        "val open = advance(); val inner = parseExpr(); val actual = expected; val data = open.col",
        &[
            (TokenColor::Default, "open"),
            (TokenColor::Default, "inner"),
            (TokenColor::Default, "actual"),
            (TokenColor::Default, "data"),
        ],
    );
    assert_has(
        "open in set; data as Int; value is Double",
        &[
            (TokenColor::Default, "open"),
            (TokenColor::Keyword, "in"),
            (TokenColor::Default, "data"),
            (TokenColor::Keyword, "as"),
            (TokenColor::Default, "value"),
            (TokenColor::Keyword, "is"),
        ],
    );
    assert_has(
        "open class Base; inner class Node; actual fun now() = 1; expect class Clock; data object Empty; enum class Kind; annotation class Tag; private const val X = 1",
        &[
            (TokenColor::Keyword, "open"),
            (TokenColor::Keyword, "inner"),
            (TokenColor::Keyword, "actual"),
            (TokenColor::Keyword, "expect"),
            (TokenColor::Keyword, "data"),
            (TokenColor::Keyword, "enum"),
            (TokenColor::Keyword, "annotation"),
            (TokenColor::Keyword, "private"),
            (TokenColor::Keyword, "const"),
        ],
    );
    // Soft keyword `value`: modifier before `class`, identifier inside primary constructor.
    let value_toks: Vec<(TokenColor, &str)> =
        colors_of("@JvmInline value class Meter(val value: Double)", Some(kt))
            .into_iter()
            .filter(|&(_, t)| t == "value")
            .collect();
    assert_eq!(
        value_toks,
        vec![
            (TokenColor::Keyword, "value"),
            (TokenColor::Default, "value"),
        ]
    );
    // Soft keywords `get` and `set`: property accessors vs. calls/declarations/variables.
    assert_has(
        "val isFinite: Boolean get() = re.isFinite()",
        &[(TokenColor::Keyword, "get")],
    );
    assert_has("get() { return x }", &[(TokenColor::Keyword, "get")]);
    assert_has("set(v) { count = v }", &[(TokenColor::Keyword, "set")]);
    assert_has("private set", &[(TokenColor::Keyword, "set")]);
    assert_has("private get", &[(TokenColor::Keyword, "get")]);
    assert_has(
        "args.get(0); allWarningsAsErrors.set(true); val x = get(); fun get() = 1; fun set(v: Int) = v; val get = 1; val set = 2",
        &[
            (TokenColor::Function, "get"),
            (TokenColor::Function, "set"),
            (TokenColor::Default, "get"),
            (TokenColor::Default, "set"),
        ],
    );
    for neg in [
        "args.get(0)",
        "allWarningsAsErrors.set(true)",
        "val x = get()",
        "fun get() = 1",
        "fun set(v: Int) = v",
        "val get = 1; val set = 2",
    ] {
        let toks = colors_of(neg, Some(kt));
        assert!(
            !toks
                .iter()
                .any(|&(c, t)| c == TokenColor::Keyword && (t == "get" || t == "set")),
            "expected no Keyword get/set in {neg:?}, got {toks:?}"
        );
    }
    // `init` and `constructor`.
    assert_has("init { setup() }", &[(TokenColor::Keyword, "init")]);
    assert_has(
        "class Foo private constructor(val x: Int)",
        &[
            (TokenColor::Keyword, "private"),
            (TokenColor::Keyword, "constructor"),
        ],
    );
    assert_has(
        "fun init() {}; val init = 0; val constructor = 1; obj.constructor()",
        &[
            (TokenColor::Function, "init"),
            (TokenColor::Default, "init"),
            (TokenColor::Default, "constructor"),
            (TokenColor::Function, "constructor"),
        ],
    );
    // Variance `out`.
    assert_has(
        "interface Box<out T>; fun f(a: Map<String, out Any>)",
        &[(TokenColor::Keyword, "out")],
    );
    let out_neg = colors_of("val out = 1; System.out; foo(a, out)", Some(kt));
    assert!(
        !out_neg
            .iter()
            .any(|&(c, t)| c == TokenColor::Keyword && t == "out"),
        "expected out as non-keyword in {out_neg:?}"
    );
    // `suspend` function types and lambdas vs. identifier/call.
    assert_has(
        "val fn: suspend () -> Unit; val s: suspend CoroutineScope.() -> Unit; val l = suspend { 1 }",
        &[(TokenColor::Keyword, "suspend")],
    );
    assert_eq!(
        colors_of("val suspend = true; job.suspend()", Some(kt))
            .into_iter()
            .filter(|&(_, t)| t == "suspend")
            .collect::<Vec<_>>(),
        vec![
            (TokenColor::Default, "suspend"),
            (TokenColor::Function, "suspend"),
        ]
    );
    // Parameter/type-parameter modifiers `vararg`, `noinline`, `crossinline`, `reified`.
    assert_has(
        "inline fun <reified T> f(crossinline a: () -> Unit, noinline b: () -> Unit, vararg c: T)",
        &[
            (TokenColor::Keyword, "reified"),
            (TokenColor::Keyword, "crossinline"),
            (TokenColor::Keyword, "noinline"),
            (TokenColor::Keyword, "vararg"),
        ],
    );
    assert_eq!(
        colors_of("val vararg = 1; foo.reified", Some(kt))
            .into_iter()
            .filter(|&(_, t)| t == "vararg" || t == "reified")
            .collect::<Vec<_>>(),
        vec![
            (TokenColor::Default, "vararg"),
            (TokenColor::Default, "reified"),
        ]
    );
    // `where`.
    assert_has(
        "fun <T> f(x: T) where T : Any",
        &[(TokenColor::Keyword, "where")],
    );
    assert_eq!(
        colors_of("val where = 1; where.isEmpty()", Some(kt))
            .into_iter()
            .filter(|&(_, t)| t == "where")
            .collect::<Vec<_>>(),
        vec![
            (TokenColor::Default, "where"),
            (TokenColor::Default, "where"),
        ]
    );

    // Kotlin/JS `dynamic` type in type positions vs. regular identifier/member/call.
    for line in [
        r#"val x: dynamic = js("1")"#,
        "fun f(a: dynamic): dynamic?",
        "val y = x as dynamic",
        "val z = x as? dynamic",
        "val xs: Array<dynamic>",
        "val m: Map<String, out dynamic>",
    ] {
        let dyn_toks: Vec<(TokenColor, &str)> = colors_of(line, Some(kt))
            .into_iter()
            .filter(|&(_, t)| t == "dynamic")
            .collect();
        assert!(
            !dyn_toks.is_empty() && dyn_toks.iter().all(|&(c, _)| c == TokenColor::Type),
            "expected all `dynamic` as Type in {line:?}, got {dyn_toks:?}"
        );
    }
    for line in [
        "val dynamic = true",
        "fun dynamic() = 1",
        "obj.dynamic",
        "Foo::dynamic",
        "val x = a ?: dynamic",
        "foo(dynamic)",
        "if (a < dynamic && dynamic > b) {}",
    ] {
        let dyn_toks: Vec<(TokenColor, &str)> = colors_of(line, Some(kt))
            .into_iter()
            .filter(|&(_, t)| t == "dynamic")
            .collect();
        assert!(
            !dyn_toks.is_empty()
                && dyn_toks
                    .iter()
                    .all(|&(c, _)| !matches!(c, TokenColor::Type | TokenColor::Keyword)),
            "expected `dynamic` as non-Type/non-Keyword in {line:?}, got {dyn_toks:?}"
        );
    }
    assert_eq!(
        colors_of("var x: dynamic = dynamic", Some(kt))
            .into_iter()
            .filter(|&(_, t)| t == "dynamic")
            .collect::<Vec<_>>(),
        vec![
            (TokenColor::Type, "dynamic"),
            (TokenColor::Default, "dynamic"),
        ]
    );

    // Single-line property accessor backing `field` keyword vs. regular identifier.
    for line in [
        "val x: Int get() = field + 1",
        "val x: String get() = field.trim()",
        "var x: Int = 0; set(v) { if (v >= 0) field = v }",
        "set(v) { field = v }",
    ] {
        let field_toks: Vec<(TokenColor, &str)> = colors_of(line, Some(kt))
            .into_iter()
            .filter(|&(_, t)| t == "field")
            .collect();
        assert_eq!(
            field_toks,
            vec![(TokenColor::Keyword, "field")],
            "expected `field` as Keyword in {line:?}, got {field_toks:?}"
        );
    }
    for line in [
        "val field = 1",
        "fun f() { field = 2 }",
        "get() = obj.field",
        "set(field) { this.x = 1 }",
        r#"val s = "get() = " + field"#,
        "args.get(0); field = 1",
    ] {
        let field_toks: Vec<(TokenColor, &str)> = colors_of(line, Some(kt))
            .into_iter()
            .filter(|&(_, t)| t == "field")
            .collect();
        assert!(
            !field_toks.is_empty() && field_toks.iter().all(|&(c, _)| c == TokenColor::Default),
            "expected `field` as Default in {line:?}, got {field_toks:?}"
        );
    }
    assert_eq!(
        colors_of(
            "var x: Int = 0; set(v) { field = v }; val y = field",
            Some(kt)
        )
        .into_iter()
        .filter(|&(_, t)| t == "field")
        .collect::<Vec<_>>(),
        vec![
            (TokenColor::Keyword, "field"),
            (TokenColor::Default, "field"),
        ]
    );
    assert_eq!(
        colors_of("val x: Int get() = field; val y = field", Some(kt))
            .into_iter()
            .filter(|&(_, t)| t == "field")
            .collect::<Vec<_>>(),
        vec![
            (TokenColor::Keyword, "field"),
            (TokenColor::Default, "field"),
        ]
    );
}
