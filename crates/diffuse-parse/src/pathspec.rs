//! Pure pathspec parsing and matching shared across all review subjects (git
//! repositories, filesystem directory pairs, patch files, and diff streams).

/// Return whether a raw pathspec is an exclusion pattern (`:!pat`,
/// `:(exclude)pat`, or `^pat`).
#[must_use]
pub fn pathspec_is_exclude(raw: &str) -> bool {
    raw.starts_with(":!") || raw.starts_with(":(exclude)") || raw.starts_with('^')
}

/// Strip an exclusion prefix if present, returning `Some(inner)` for excluded
/// pathspecs and `None` for positive pathspecs.
#[must_use]
pub fn pathspec_strip_exclude(raw: &str) -> Option<&str> {
    raw.strip_prefix(":(exclude)")
        .or_else(|| raw.strip_prefix(":!"))
        .or_else(|| raw.strip_prefix('^'))
}

/// Return whether a raw pathspec contains glob metacharacters (`*`, `?`, `[`).
#[must_use]
pub fn pathspec_is_glob(raw: &str) -> bool {
    raw.contains(['*', '?', '['])
}

/// Return whether a raw pathspec explicitly names a directory via a trailing
/// path separator (`/` or `\`).
#[must_use]
pub fn pathspec_has_dir_suffix(raw: &str) -> bool {
    raw.ends_with('/') || raw.ends_with('\\')
}

/// Normalize a raw pathspec or relative path into slash-separated form without
/// leading `./` or trailing `/`.
#[must_use]
pub fn pathspec_clean(raw: &str) -> String {
    let normalized = raw.replace('\\', "/");
    let mut s = normalized.as_str();
    while let Some(rest) = s.strip_prefix("./") {
        s = rest;
    }
    s.trim_end_matches('/').to_string()
}

/// Return whether a normalized relative `path` matches a single positive
/// pathspec `pattern` (exact file match or directory prefix match).
#[must_use]
pub fn pathspec_matches_single(path: &str, pattern: &str) -> bool {
    let file_clean = pathspec_clean(path);
    let pat_clean = pathspec_clean(pattern);
    if pat_clean.is_empty() || pat_clean == "." {
        return true;
    }
    file_clean == pat_clean || file_clean.starts_with(&format!("{pat_clean}/"))
}

/// Test whether a relative `path` matches a slice of command-line pathspecs,
/// honoring exclusion patterns (`:(exclude)<pat>`, `:!<pat>`, `^<pat>`).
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
        if let Some(pat) = pathspec_strip_exclude(ps) {
            if pathspec_matches_single(path, pat) {
                return false;
            }
        } else {
            has_includes = true;
            if !matched_include && pathspec_matches_single(path, ps) {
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
        assert!(pathspec_has_dir_suffix("src\\"));
        assert!(!pathspec_has_dir_suffix("src"));

        assert_eq!(pathspec_clean("././src\\sub/"), "src/sub");
        assert_eq!(pathspec_clean("."), ".");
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
}
