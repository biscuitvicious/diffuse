//! Pure pathspec parsing and matching shared across all review subjects (git
//! repositories, filesystem directory pairs, patch files, and diff streams).

/// Parsed representation of a raw pathspec, preserving magic modifiers
/// (`exclude`, `glob`) alongside the inner pattern.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ParsedPathspec<'a> {
    is_exclude: bool,
    force_root_glob: bool,
    inner: &'a str,
}

/// Parse git-style pathspec prefixes (`:!pat`, `^pat`, `:(exclude)pat`,
/// `:(glob)pat`, `:(exclude,glob)pat`, `:(glob,exclude)pat`).
fn parse_pathspec(raw: &str) -> ParsedPathspec<'_> {
    if let Some(rest) = raw.strip_prefix(":!") {
        return ParsedPathspec {
            is_exclude: true,
            force_root_glob: false,
            inner: rest,
        };
    }
    if let Some(rest) = raw.strip_prefix('^') {
        return ParsedPathspec {
            is_exclude: true,
            force_root_glob: false,
            inner: rest,
        };
    }
    if let Some(after_open) = raw.strip_prefix(":(")
        && let Some((attrs, rest)) = after_open.split_once(')')
        && !attrs.is_empty()
    {
        let mut is_exclude = false;
        let mut force_root_glob = false;
        let mut all_known = true;
        for attr in attrs.split(',') {
            match attr {
                "exclude" | "!" => is_exclude = true,
                "glob" => force_root_glob = true,
                _ => {
                    all_known = false;
                    break;
                }
            }
        }
        if all_known {
            return ParsedPathspec {
                is_exclude,
                force_root_glob,
                inner: rest,
            };
        }
    }
    ParsedPathspec {
        is_exclude: false,
        force_root_glob: false,
        inner: raw,
    }
}

/// Return whether a raw pathspec is an exclusion pattern (`:!pat`,
/// `:(exclude)pat`, `:(exclude,glob)pat`, or `^pat`).
#[must_use]
pub fn pathspec_is_exclude(raw: &str) -> bool {
    parse_pathspec(raw).is_exclude
}

/// Strip an exclusion prefix if present, returning `Some(inner)` for excluded
/// pathspecs and `None` for positive pathspecs.
#[must_use]
pub fn pathspec_strip_exclude(raw: &str) -> Option<&str> {
    let parsed = parse_pathspec(raw);
    parsed.is_exclude.then_some(parsed.inner)
}

/// Return whether a raw pathspec contains glob metacharacters (`*`, `?`, `[`).
#[must_use]
pub fn pathspec_is_glob(raw: &str) -> bool {
    parse_pathspec(raw).inner.contains(['*', '?', '['])
}

/// Return whether a raw pathspec explicitly names a directory via a trailing
/// platform path separator (`std::path::is_separator`).
#[must_use]
pub fn pathspec_has_dir_suffix(raw: &str) -> bool {
    parse_pathspec(raw).inner.ends_with(std::path::is_separator)
}

/// Normalize a raw pathspec or relative path into `/`-separated form without
/// leading `./` or trailing separators by iterating
/// [`std::path::Path::components`].
#[must_use]
pub fn pathspec_clean(raw: &str) -> String {
    use std::path::{Component, Path};

    if raw.is_empty() {
        return String::new();
    }

    let mut out = String::with_capacity(raw.len());
    let mut had_cur_dir = false;
    let mut seen_non_cur = false;
    for comp in Path::new(raw).components() {
        match comp {
            Component::CurDir if !seen_non_cur => {
                had_cur_dir = true;
            }
            Component::CurDir => {}
            Component::Prefix(prefix) => {
                seen_non_cur = true;
                out.push_str(prefix.as_os_str().to_str().unwrap_or_default());
            }
            Component::RootDir => {
                seen_non_cur = true;
                out.push('/');
            }
            Component::ParentDir => {
                seen_non_cur = true;
                if !out.is_empty() && !out.ends_with('/') {
                    out.push('/');
                }
                out.push_str("..");
            }
            Component::Normal(part) => {
                seen_non_cur = true;
                if !out.is_empty() && !out.ends_with('/') {
                    out.push('/');
                }
                out.push_str(part.to_str().unwrap_or_default());
            }
        }
    }

    if out.is_empty() && had_cur_dir {
        ".".to_string()
    } else {
        out
    }
}

/// Extract the longest leading literal (non-glob) directory prefix of a
/// pathspec, useful as a sound directory-pruning hint before exact matching.
/// Returns an empty string when the pattern can match at arbitrary top-level
/// directories (e.g. `**/structure.txt`, `*.rs`, `.`).
#[must_use]
pub fn pathspec_literal_prefix(raw: &str) -> String {
    let parsed = parse_pathspec(raw);
    let clean = pathspec_clean(parsed.inner);
    if clean.is_empty() || clean == "." {
        return String::new();
    }
    if !pathspec_is_glob(&clean) {
        return clean;
    }
    let anchored = parsed.force_root_glob || parsed.inner.contains(std::path::is_separator);
    if !anchored {
        return String::new();
    }
    let literal_segs: Vec<&str> = clean
        .split('/')
        .take_while(|seg| !seg.contains(['*', '?', '[']))
        .collect();
    literal_segs.join("/")
}

/// Return whether a normalized relative `path` matches a single positive
/// pathspec `pattern` (exact file match, directory prefix match, or glob
/// pattern supporting `*`, `**`, `?`, and `[...]` character classes).
#[must_use]
pub fn pathspec_matches_single(path: &str, pattern: &str) -> bool {
    let parsed = parse_pathspec(pattern);
    pathspec_matches_parsed(path, parsed.inner, parsed.force_root_glob)
}

fn pathspec_matches_parsed(path: &str, raw_pattern: &str, force_root_glob: bool) -> bool {
    let file_clean = pathspec_clean(path);
    let pat_clean = pathspec_clean(raw_pattern);
    if pat_clean.is_empty() || pat_clean == "." {
        return true;
    }
    if !pat_clean.contains(['*', '?', '[']) {
        return file_clean == pat_clean || file_clean.starts_with(&format!("{pat_clean}/"));
    }

    let dir_only = raw_pattern.ends_with('/') || raw_pattern.ends_with('\\');
    let anchored = force_root_glob || raw_pattern.contains('/') || raw_pattern.contains('\\');
    let path_segs: Vec<&str> = file_clean.split('/').collect();
    let mut pat_segs: Vec<&str> = Vec::new();
    if !anchored {
        pat_segs.push("**");
    }
    pat_segs.extend(pat_clean.split('/'));
    segments_match(&path_segs, &pat_segs, dir_only)
}

/// Iterative two-pointer segment matcher supporting `**` (zero or more path
/// segments) and per-segment wildcards (`*`, `?`, `[...]`).
fn segments_match(path_segs: &[&str], pat_segs: &[&str], dir_only: bool) -> bool {
    let mut pi = 0usize;
    let mut si = 0usize;
    let mut star_pi: Option<usize> = None;
    let mut star_si = 0usize;

    loop {
        if pi < pat_segs.len() && pat_segs[pi] == "**" {
            while pi < pat_segs.len() && pat_segs[pi] == "**" {
                pi += 1;
            }
            if pi == pat_segs.len() {
                return !dir_only || si < path_segs.len();
            }
            star_pi = Some(pi);
            star_si = si;
        } else if pi < pat_segs.len()
            && si < path_segs.len()
            && segment_matches(path_segs[si], pat_segs[pi])
        {
            pi += 1;
            si += 1;
        } else if pi == pat_segs.len() {
            return si < path_segs.len() || !dir_only;
        } else if let Some(sp) = star_pi
            && star_si < path_segs.len()
        {
            star_si += 1;
            si = star_si;
            pi = sp;
        } else {
            return false;
        }
    }
}

/// Iterative two-pointer single-segment glob matcher supporting `*`, `?`, and
/// `[...]` character classes (with ranges `a-z`, negation `[!...]` / `[^...]`,
/// leading `]`, and literal fallback for unclosed `[`).
fn segment_matches(text: &str, pat: &str) -> bool {
    let t: Vec<char> = text.chars().collect();
    let p: Vec<char> = pat.chars().collect();
    let mut ti = 0usize;
    let mut pi = 0usize;
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;

    while ti < t.len() {
        if pi < p.len() && p[pi] == '*' {
            while pi < p.len() && p[pi] == '*' {
                pi += 1;
            }
            star_pi = Some(pi);
            star_ti = ti;
        } else if pi < p.len() && p[pi] == '?' {
            pi += 1;
            ti += 1;
        } else if pi < p.len()
            && p[pi] == '['
            && let Some((matched, next_pi)) = match_char_class(&p, pi, t[ti])
        {
            if matched {
                pi = next_pi;
                ti += 1;
            } else if let Some(sp) = star_pi {
                star_ti += 1;
                ti = star_ti;
                pi = sp;
            } else {
                return false;
            }
        } else if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if let Some(sp) = star_pi {
            star_ti += 1;
            ti = star_ti;
            pi = sp;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Match a `[...]` character class starting at `open_idx`. Returns `None` if no
/// closing `]` exists (in which case `[` is matched literally).
fn match_char_class(pat: &[char], open_idx: usize, ch: char) -> Option<(bool, usize)> {
    let mut i = open_idx + 1;
    if i >= pat.len() {
        return None;
    }
    let negate = pat[i] == '!' || pat[i] == '^';
    if negate {
        i += 1;
    }
    let first_item = i;
    let mut matched = false;
    while i < pat.len() {
        if pat[i] == ']' && i > first_item {
            return Some((matched ^ negate, i + 1));
        }
        if i + 2 < pat.len() && pat[i + 1] == '-' && pat[i + 2] != ']' {
            if ch >= pat[i] && ch <= pat[i + 2] {
                matched = true;
            }
            i += 3;
        } else {
            if ch == pat[i] {
                matched = true;
            }
            i += 1;
        }
    }
    None
}

/// Test whether a relative `path` matches a slice of command-line pathspecs,
/// honoring exclusion patterns (`:(exclude)<pat>`, `:!<pat>`, `^<pat>`,
/// `:(exclude,glob)<pat>`).
///
/// Semantics match git pathspecs:
/// - Empty `pathspecs` matches everything.
/// - Any matching exclusion rejects `path` immediately.
/// - If any positive (include) pathspecs are present, `path` must match at
///   least one of them; if only exclusions are present, all non-excluded paths
///   match.
#[must_use]
pub fn pathspecs_match(path: &str, pathspecs: &[String]) -> bool {
    if pathspecs.is_empty() {
        return true;
    }

    let mut has_includes = false;
    let mut matched_include = false;

    for ps in pathspecs {
        let parsed = parse_pathspec(ps);
        if parsed.is_exclude {
            if pathspec_matches_parsed(path, parsed.inner, parsed.force_root_glob) {
                return false;
            }
        } else {
            has_includes = true;
            if !matched_include
                && pathspec_matches_parsed(path, parsed.inner, parsed.force_root_glob)
            {
                matched_include = true;
            }
        }
    }

    !has_includes || matched_include
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pathspec_helpers() {
        assert!(pathspec_is_exclude(":!foo"));
        assert!(pathspec_is_exclude(":(exclude)foo"));
        assert!(pathspec_is_exclude("^foo"));
        assert!(!pathspec_is_exclude("foo"));

        assert_eq!(pathspec_strip_exclude(":!foo"), Some("foo"));
        assert_eq!(pathspec_strip_exclude(":(exclude)bar/"), Some("bar/"));
        assert_eq!(pathspec_strip_exclude("^baz"), Some("baz"));
        assert_eq!(pathspec_strip_exclude("src/lib.rs"), None);

        assert!(pathspec_is_glob("src/*.rs"));
        assert!(pathspec_is_glob("src/a?.rs"));
        assert!(pathspec_is_glob("src/[ab].rs"));
        assert!(!pathspec_is_glob("src/lib.rs"));

        assert!(pathspec_has_dir_suffix("src/"));
        assert_eq!(pathspec_has_dir_suffix("src\\"), cfg!(windows));
        assert!(!pathspec_has_dir_suffix("src"));

        assert_eq!(pathspec_clean("././src/sub/"), "src/sub");
        if cfg!(windows) {
            assert_eq!(pathspec_clean("././src\\sub/"), "src/sub");
        } else {
            // On Unix, backslash is a valid literal filename character.
            assert_eq!(pathspec_clean("././src\\sub/"), "src\\sub");
        }
        assert_eq!(pathspec_clean("."), ".");
        assert_eq!(pathspec_clean("./"), ".");
        assert_eq!(pathspec_clean(""), "");
    }

    #[test]
    fn test_pathspec_matches_single_and_set() {
        assert!(pathspec_matches_single("src/lib.rs", "."));
        assert!(pathspec_matches_single("src/lib.rs", ""));
        assert!(pathspec_matches_single("src/lib.rs", "./src/"));
        assert!(pathspec_matches_single("src/lib.rs", "src/lib.rs"));
        assert!(!pathspec_matches_single("src_extra/lib.rs", "src"));

        assert!(pathspecs_match("any/file.rs", &[]));

        let inc_exc = vec!["crates/".to_string(), ":!crates/ignored".to_string()];
        assert!(pathspecs_match("crates/core/src/lib.rs", &inc_exc));
        assert!(!pathspecs_match("crates/ignored/src/lib.rs", &inc_exc));
        assert!(!pathspecs_match("docs/README.md", &inc_exc));

        let exc_only = vec![":(exclude)tests/golden".to_string(), "^dist/".to_string()];
        assert!(pathspecs_match("src/main.rs", &exc_only));
        assert!(!pathspecs_match("tests/golden/a.diff", &exc_only));
        assert!(!pathspecs_match("dist/out.js", &exc_only));
    }

    #[test]
    fn test_glob_pathspec_matching_semantics() {
        // Recursive `**` at start, middle, end, and bare
        assert!(pathspec_matches_single("structure.txt", "**/structure.txt"));
        assert!(pathspec_matches_single(
            "a/structure.txt",
            "**/structure.txt"
        ));
        assert!(pathspec_matches_single(
            "expanded-diff-badge/expect/structure.txt",
            "**/structure.txt"
        ));
        assert!(!pathspec_matches_single(
            "expanded-diff-badge/expect/wire.jsonl",
            "**/structure.txt"
        ));
        assert!(!pathspec_matches_single(
            "a/my_structure.txt",
            "**/structure.txt"
        ));

        assert!(pathspec_matches_single(
            "tests/structure.txt",
            "tests/**/structure.txt"
        ));
        assert!(pathspec_matches_single(
            "tests/golden/a/expect/structure.txt",
            "tests/**/structure.txt"
        ));
        assert!(!pathspec_matches_single(
            "other/structure.txt",
            "tests/**/structure.txt"
        ));

        assert!(pathspec_matches_single(
            "tests/golden/a/expect/structure.txt",
            "tests/golden/**"
        ));
        assert!(pathspec_matches_single("any/deep/file.rs", "**"));

        // Single-segment `*` does not cross `/`
        assert!(pathspec_matches_single(
            "crates/diffuse/src/main.rs",
            "crates/*/src/*.rs"
        ));
        assert!(!pathspec_matches_single(
            "crates/diffuse/src/cli/dispatch.rs",
            "crates/*/src/*.rs"
        ));

        // Slash-less globs match at any depth (`.gitignore`/`rg` style), while
        // leading `./` or `:(glob)` anchors to root.
        assert!(pathspec_matches_single("build.rs", "*.rs"));
        assert!(pathspec_matches_single(
            "crates/diffuse/src/main.rs",
            "*.rs"
        ));
        assert!(!pathspec_matches_single("README.md", "*.rs"));

        assert!(pathspec_matches_single("build.rs", "./*.rs"));
        assert!(!pathspec_matches_single(
            "crates/diffuse/src/main.rs",
            "./*.rs"
        ));
        assert!(pathspec_matches_single("build.rs", ":(glob)*.rs"));
        assert!(!pathspec_matches_single(
            "crates/diffuse/src/main.rs",
            ":(glob)*.rs"
        ));
        assert!(pathspec_matches_single(
            "a/b/structure.txt",
            ":(glob)**/structure.txt"
        ));

        // Trailing `/` dir-only globs match descendants, not files with the
        // same name
        assert!(pathspec_matches_single(
            "expanded-diff-badge/meta.json",
            "expanded-*/"
        ));
        assert!(!pathspec_matches_single("expanded-file.txt", "expanded-*/"));
        assert!(pathspec_matches_single(
            "a/expect/structure.txt",
            "**/expect/"
        ));
        assert!(!pathspec_matches_single("a/expect", "**/expect/"));

        // `?` and character classes `[...]`, `[a-z]`, `[!...]`, `[^...]`,
        // `[]a]`, unclosed `[`
        assert!(pathspec_matches_single("src/a1.rs", "src/a?.rs"));
        assert!(!pathspec_matches_single("src/a12.rs", "src/a?.rs"));
        assert!(!pathspec_matches_single("src/a/b.rs", "src/a?b.rs"));

        assert!(pathspec_matches_single("src/b.rs", "src/[a-c].rs"));
        assert!(!pathspec_matches_single("src/d.rs", "src/[a-c].rs"));
        assert!(pathspec_matches_single("src/d.rs", "src/[!a-c].rs"));
        assert!(pathspec_matches_single("src/d.rs", "src/[^a-c].rs"));
        assert!(!pathspec_matches_single("src/a.rs", "src/[!a-c].rs"));
        assert!(pathspec_matches_single("src/].rs", "src/[]a].rs"));
        assert!(pathspec_matches_single("src/[foo.rs", "src/[foo.rs"));

        // Exclusions with globs and `:(exclude,glob)` / `:(glob,exclude)`
        let glob_exc = vec![
            "**/*.txt".to_string(),
            ":!**/ignored/**".to_string(),
            ":(exclude,glob)**/skip.txt".to_string(),
            ":(glob,exclude)root_only*.txt".to_string(),
        ];
        assert!(pathspecs_match("a/expect/structure.txt", &glob_exc));
        assert!(!pathspecs_match("a/ignored/structure.txt", &glob_exc));
        assert!(!pathspecs_match("a/skip.txt", &glob_exc));
        assert!(!pathspecs_match("root_only_1.txt", &glob_exc));
        assert!(pathspecs_match("nested/root_only_1.txt", &glob_exc));

        // Linear-time behavior on pathological repeated wildcards
        let long_path = format!("{}z", "a/".repeat(30));
        assert!(!pathspec_matches_single(
            &long_path,
            "**/**/**/**/**/nope.rs"
        ));
        let long_seg = format!("{}b", "a".repeat(60));
        assert!(!pathspec_matches_single(&long_seg, "a*a*a*a*a*a*a*c"));

        // Literal prefix extraction for directory pruning
        assert_eq!(pathspec_literal_prefix("**/structure.txt"), "");
        assert_eq!(pathspec_literal_prefix("*.rs"), "");
        assert_eq!(pathspec_literal_prefix("./*.rs"), "");
        assert_eq!(pathspec_literal_prefix("crates/*/src/*.rs"), "crates");
        assert_eq!(
            pathspec_literal_prefix("tests/golden/**/structure.txt"),
            "tests/golden"
        );
        assert_eq!(pathspec_literal_prefix("src/lib.rs"), "src/lib.rs");
        assert_eq!(pathspec_literal_prefix("."), "");
        assert_eq!(pathspec_literal_prefix(":(unknown)foo"), ":(unknown)foo");
    }
}
