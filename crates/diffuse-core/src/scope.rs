//! Function scope and block-ending delimiter anchor helpers for diff pairing.

use diffuse_syntax::profile::{BlockDelimStyle, LangProfile};

/// True when the row is the last expression of its block: the next line
/// on its side is a closing delimiter at a LOWER indent (the fn's `}` after the
/// return `None`/`Some(result)` — not the inner if's `}`).
///
/// For brace languages: the next line is a lone `}` at 4 fewer spaces of indent
/// than the current line (the canonical 4-space fn-body indent). For other
/// block styles the same logic applies via `profile.is_block_close`.
pub fn is_tail_before_closing(
    line: Option<u32>,
    old_side: bool,
    old_content: Option<&[&str]>,
    new_content: Option<&[&str]>,
    profile: Option<&LangProfile>,
) -> bool {
    let Some(profile) = profile else {
        return false;
    };
    let content = if old_side { old_content } else { new_content };
    let line = match line {
        Some(l) => l as usize,
        None => return false,
    };
    let content = match content {
        Some(c) => c,
        None => return false,
    };
    if line == 0 || line > content.len() {
        return false;
    }
    let curr = content[line - 1];
    if profile.is_block_open(curr) {
        return false;
    }
    let next = match content.get(line) {
        Some(n) => n,
        None => return false,
    };
    match profile.block_style {
        BlockDelimStyle::Braces | BlockDelimStyle::Keywords => profile.is_block_close(next),
        BlockDelimStyle::IndentColon => {
            if profile.significant_indent {
                let curr_indent = curr.len() - curr.trim_start().len();
                let next_indent = next.len() - next.trim_start().len();
                !next.trim().is_empty() && next_indent < curr_indent
            } else {
                false
            }
        }
    }
}

/// The name of the function that contains `line` — the nearest preceding
/// function signature found by scanning backward through `content`.
///
/// The search is driven by `profile`:
/// - `profile.fn_decl` (if set) is the regex whose first capture group is the
///   function name.
/// - `profile.scope_stop_prefixes` list declaration-starting strings that act
///   as hard boundaries.
pub fn fn_of_str<'a>(
    content: Option<&'a [&'a str]>,
    line: Option<u32>,
    profile: Option<&LangProfile>,
) -> Option<&'a str> {
    let profile = profile?;
    let fn_re = profile.fn_decl.as_ref()?;
    let content = content?;
    let line = line? as usize;

    let stop_prefixes = profile.scope_stop_prefixes;

    for i in (0..line).rev() {
        let raw = content.get(i).copied().unwrap_or("");
        let l = raw.trim();
        if l.contains('(')
            && let Some(caps) = fn_re.captures(l)
            && let Some(m) = caps.get(1)
        {
            return Some(m.as_str());
        }
        if Some(i) != line.checked_sub(1)
            && (profile.is_block_close(l) || stop_prefixes.iter().any(|&pf| l.starts_with(pf)))
        {
            return None;
        }
    }
    None
}

/// Identifies the enclosing function of `line` (1-indexed) in `content`.
///
/// Rules:
/// - Scans upward from `line` looking for a function declaration line matching
///   `profile.fn_decl`.
/// - Stops at any non-function scope boundary (`profile.scope_stop_prefixes`).
/// - Returns `None` if `line` is before any function declaration.
/// - If `profile` or `profile.fn_decl` is `None`, returns `None` (plain text,
///   no scope detection).
pub fn fn_of(
    content: Option<&[&str]>,
    line: Option<u32>,
    profile: Option<&LangProfile>,
) -> Option<String> {
    fn_of_str(content, line, profile).map(ToString::to_string)
}

/// Return `true` if any line in `content` declares a function named `fn_name`,
/// using `profile.fn_decl`. If no profile or `fn_decl` exists, returns `false`.
pub fn fn_of_exists(
    content: Option<&[&str]>,
    fn_name: &str,
    profile: Option<&LangProfile>,
) -> bool {
    let Some(profile) = profile else {
        return false;
    };
    let Some(fn_re) = profile.fn_decl.as_ref() else {
        return false;
    };
    let Some(content) = content else {
        return false;
    };
    content.iter().any(|l| {
        let trimmed = l.trim();
        trimmed.contains(fn_name)
            && trimmed.contains('(')
            && fn_re
                .captures(trimmed)
                .is_some_and(|c| c.get(1).is_some_and(|m| m.as_str() == fn_name))
    })
}

/// Returns the slice of lines corresponding to the body of function `fn_name`
/// in `content`, bounded by the opening signature down to the enclosing block
/// close.
pub fn fn_body_lines<'a>(
    content: Option<&'a [&'a str]>,
    fn_name: &str,
    profile: Option<&LangProfile>,
) -> Option<&'a [&'a str]> {
    let profile = profile?;
    let fn_re = profile.fn_decl.as_ref()?;
    let content = content?;
    let stop_prefixes = profile.scope_stop_prefixes;

    let start_idx = content.iter().position(|l| {
        let trimmed = l.trim();
        trimmed.contains(fn_name)
            && trimmed.contains('(')
            && fn_re
                .captures(trimmed)
                .is_some_and(|c| c.get(1).is_some_and(|m| m.as_str() == fn_name))
    })?;

    let mut depth = 0i32;
    let mut end_idx = content.len();
    for (i, &line) in content[start_idx..].iter().enumerate() {
        let l = line.trim();
        if profile.is_block_open(l) {
            depth += 1;
        }
        if profile.is_block_close(l) {
            depth -= 1;
            if depth <= 0 && i > 0 {
                end_idx = start_idx + i + 1;
                break;
            }
        } else if depth <= 0 && i > 0 && stop_prefixes.iter().any(|&pf| l.starts_with(pf)) {
            end_idx = start_idx + i;
            break;
        }
    }
    Some(&content[start_idx..end_idx])
}

#[cfg(test)]
mod tests {
    // Tests for scope and brace-anchor helpers: `is_tail_before_closing` and
    // `fn_of`.

    use crate::scope::{fn_of, is_tail_before_closing};
    use diffuse_syntax::registry::lang_profile;

    #[test]
    fn tail_before_closing_brace() {
        let profile = lang_profile("rs");
        let content: &[&str] = &["        None", "    }"];
        assert!(
            is_tail_before_closing(Some(1), true, Some(content), None, profile),
            "the fn's closing brace after the tail expression"
        );
        let inner: &[&str] = &["        if x {", "        }"];
        assert!(
            !is_tail_before_closing(Some(1), true, Some(inner), None, profile),
            "an inner block's brace at the same indent is NOT the tail"
        );
        let no_brace: &[&str] = &["        None", "        let x = 1;"];
        assert!(
            !is_tail_before_closing(Some(1), true, Some(no_brace), None, profile),
            "no closing brace → not a tail"
        );
        // Without a profile, no syntax processing happens -> returns false.
        assert!(!is_tail_before_closing(
            Some(1),
            true,
            Some(content),
            None,
            None
        ));
        // A null line, or content without that line, is never a tail.
        assert!(!is_tail_before_closing(
            None,
            true,
            Some(content),
            None,
            profile
        ));
        assert!(!is_tail_before_closing(
            Some(5),
            true,
            Some(content),
            None,
            profile
        ));
        // The new side reads the new content.
        let new_content: &[&str] = &["        Some(result)", "    }"];
        assert!(
            is_tail_before_closing(Some(1), false, None, Some(new_content), profile),
            "new-side tail check"
        );
    }

    #[test]
    fn test_unindented_shell_and_two_space_tail() {
        let sh_profile = lang_profile("sh");
        // Unindented shell script:
        // if -f foo.txt; then
        // echo Foo!
        // fi
        let sh_content: &[&str] = &["if -f foo.txt; then", "echo Foo!", "fi"];
        assert!(
            is_tail_before_closing(Some(2), true, Some(sh_content), None, sh_profile),
            "echo Foo! before fi in unindented shell script must be recognized as tail"
        );

        // 2-space indented TypeScript:
        // function foo() {
        //   return 42;
        // }
        let ts_profile = lang_profile("ts");
        let ts_content: &[&str] = &["function foo() {", "  return 42;", "}"];
        assert!(
            is_tail_before_closing(Some(2), true, Some(ts_content), None, ts_profile),
            "2-space indented return before closing brace must be recognized as tail"
        );
    }

    #[test]
    fn fn_of_finds_the_nearest_preceding_fn() {
        let profile = lang_profile("rs");
        let content: &[&str] = &[
            "    pub fn lookup(&self, key: &CacheKey) -> Option<ResolutionResult> {",
            "        let _ = key;",
            "        None",
            "    }",
            "",
            "    pub fn insert(&self, key: &CacheKey) {",
        ];
        assert_eq!(
            fn_of(Some(content), Some(1), profile),
            Some("lookup".to_string()),
            "the signature itself belongs to lookup"
        );
        assert_eq!(
            fn_of(Some(content), Some(2), profile),
            Some("lookup".to_string()),
            "the body line belongs to lookup"
        );
        assert_eq!(
            fn_of(Some(content), Some(3), profile),
            Some("lookup".to_string()),
            "the tail belongs to lookup"
        );
        assert_eq!(
            fn_of(Some(content), Some(6), profile),
            Some("insert".to_string()),
            "the next signature belongs to insert"
        );
        assert_eq!(fn_of(Some(content), Some(0), profile), None);
        assert_eq!(fn_of(Some(content), Some(5), profile), None);
        assert_eq!(fn_of(None, Some(2), profile), None);
        assert_eq!(fn_of(Some(content), None, profile), None);
        let bare: &[&str] = &["let x = 1;"];
        assert_eq!(fn_of(Some(bare), Some(0), profile), None);
    }

    #[test]
    fn fn_of_python() {
        let profile = lang_profile("py");
        let content: &[&str] = &[
            "def greet(name):",
            "    return f\"hello {name}\"",
            "",
            "class Foo:",
            "    def bar(self):",
            "        pass",
        ];
        assert_eq!(
            fn_of(Some(content), Some(1), profile),
            Some("greet".to_string()),
            "def line belongs to greet"
        );
        assert_eq!(
            fn_of(Some(content), Some(2), profile),
            Some("greet".to_string()),
            "body line inside greet"
        );
        assert_eq!(
            fn_of(Some(content), Some(5), profile),
            Some("bar".to_string()),
            "method signature bar"
        );
        assert_eq!(
            fn_of(Some(content), Some(6), profile),
            Some("bar".to_string()),
            "body line inside method bar"
        );
    }

    #[test]
    fn fn_of_typescript() {
        let profile = lang_profile("ts");
        let content: &[&str] = &[
            "export function buildIndex(items: Item[]): Index {",
            "    return items.reduce((acc, x) => acc, {});",
            "}",
            "",
            "async function fetchData(url: string) {",
            "    const resp = await fetch(url);",
        ];
        assert_eq!(
            fn_of(Some(content), Some(1), profile),
            Some("buildIndex".to_string()),
            "body of buildIndex"
        );
        assert_eq!(
            fn_of(Some(content), Some(5), profile),
            Some("fetchData".to_string()),
            "body of fetchData"
        );
    }

    #[test]
    fn fn_of_go() {
        let profile = lang_profile("go");
        let content: &[&str] = &[
            "func (r *Repo) Lookup(key string) (string, bool) {",
            "    v, ok := r.m[key]",
            "    return v, ok",
            "}",
            "",
            "func NewRepo() *Repo {",
            "    return &Repo{m: make(map[string]string)}",
        ];
        assert_eq!(
            fn_of(Some(content), Some(2), profile),
            Some("Lookup".to_string()),
            "inside Lookup method"
        );
        assert_eq!(
            fn_of(Some(content), Some(6), profile),
            Some("NewRepo".to_string()),
            "inside NewRepo"
        );
    }

    #[test]
    fn fn_of_c() {
        let profile = lang_profile("c");
        let content: &[&str] = &[
            "int compute_checksum(const char *data, size_t len) {",
            "    int sum = 0;",
            "    return sum;",
            "}",
        ];
        assert_eq!(
            fn_of(Some(content), Some(1), profile),
            Some("compute_checksum".to_string()),
            "inside compute_checksum in C"
        );
    }

    #[test]
    fn fn_of_shell() {
        let profile = lang_profile("sh");
        let content: &[&str] = &["function deploy() {", "    echo \"deploying...\"", "}"];
        assert_eq!(
            fn_of(Some(content), Some(1), profile),
            Some("deploy".to_string()),
            "inside deploy function in shell"
        );
    }

    #[test]
    fn test_fn_body_lines() {
        let rs = lang_profile("rs");
        let content: &[&str] = &[
            "fn alpha() {",
            "    let x = 1;",
            "    let y = 2;",
            "}",
            "",
            "fn beta() {",
            "    let z = 3;",
            "}",
        ];
        let alpha_lines = crate::scope::fn_body_lines(Some(content), "alpha", rs);
        assert_eq!(alpha_lines, Some(&content[0..4]));
        let beta_lines = crate::scope::fn_body_lines(Some(content), "beta", rs);
        assert_eq!(beta_lines, Some(&content[5..8]));
        assert_eq!(
            crate::scope::fn_body_lines(Some(content), "nonexistent", rs),
            None
        );
    }
}
