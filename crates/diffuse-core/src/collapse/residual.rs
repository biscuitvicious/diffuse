//! Declaration-role compatibility and verbatim-rival predicates shared by
//! pair evidence scoring and slot admissibility.

use crate::text::trim_ascii_fast;

/// Identifies the declaration role of a code line, stripping common visibility
/// prefixes.
pub(crate) fn declaration_role(line: &str) -> Option<&'static str> {
    let mut words = line.split_whitespace();
    let mut first = words.next()?;
    if matches!(
        first,
        "pub"
            | "pub(crate)"
            | "pub(super)"
            | "export"
            | "declare"
            | "public"
            | "private"
            | "protected"
            | "internal"
            | "async"
    ) {
        first = words.next()?;
    }
    match first {
        "struct" => Some("struct"),
        "enum" => Some("enum"),
        "union" => Some("union"),
        "trait" => Some("trait"),
        "interface" => Some("interface"),
        "type" => Some("type"),
        "class" => Some("class"),
        "fn" | "def" | "function" => Some("fn"),
        "const" | "static" => Some("const"),
        _ => None,
    }
}

/// Checks if a trimmed line text appears verbatim anywhere in the snapshot
/// content.
pub(crate) fn has_verbatim_rival(text: &str, content: Option<&[&str]>) -> bool {
    let trimmed = trim_ascii_fast(text);
    if trimmed.is_empty() {
        return true;
    }
    content.is_some_and(|lines| lines.iter().any(|l| trim_ascii_fast(l) == trimmed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_residual_declaration_roles_and_rivals() {
        // Declarations
        assert_eq!(declaration_role("pub struct Foo {"), Some("struct"));
        assert_eq!(declaration_role("pub(crate) enum Bar {"), Some("enum"));
        assert_eq!(
            declaration_role("export interface Baz {"),
            Some("interface")
        );
        assert_eq!(declaration_role("async fn run()"), Some("fn"));
        assert_eq!(
            declaration_role("pub const MAX: usize = 10;"),
            Some("const")
        );
        assert_eq!(declaration_role("let x = 1;"), None);
        assert_eq!(declaration_role(""), None);

        // Verbatim rivals
        let snapshot = ["    pub enum Side {", "    fn run() {}"];
        assert!(has_verbatim_rival("   ", Some(&snapshot)));
        assert!(has_verbatim_rival("pub enum Side {", Some(&snapshot)));
        assert!(!has_verbatim_rival(
            "pub struct DiffCoord {",
            Some(&snapshot)
        ));
        assert!(!has_verbatim_rival("pub enum Side {", None));
    }
}
