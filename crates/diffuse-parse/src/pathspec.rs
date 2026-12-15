//! Pure pathspec parsing and matching shared across all review subjects (git
//! repositories, filesystem directory pairs, patch files, and diff streams).

use std::{
    ffi::OsStr,
    path::{Component, Path, PathBuf},
};

use crate::path::{os_str_slice_from_ascii_offset, os_str_strip_ascii_prefix};

/// Parsed representation of a raw pathspec, preserving magic modifiers
/// (`exclude`, `glob`) alongside the inner pattern.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ParsedPathspec<'a> {
    is_exclude: bool,
    force_root_glob: bool,
    inner: &'a OsStr,
}

#[inline]
fn bytes_contain_glob(bytes: &[u8]) -> bool {
    bytes.iter().any(|&b| matches!(b, b'*' | b'?' | b'['))
}

#[inline]
fn byte_is_separator(b: u8) -> bool {
    b.is_ascii() && std::path::is_separator(char::from(b))
}

/// Parse git-style pathspec prefixes (`:!pat`, `^pat`, `:(exclude)pat`,
/// `:(glob)pat`, `:(exclude,glob)pat`, `:(glob,exclude)pat`).
fn parse_pathspec(raw: &OsStr) -> ParsedPathspec<'_> {
    if let Some(rest) = os_str_strip_ascii_prefix(raw, ":!") {
        return ParsedPathspec {
            is_exclude: true,
            force_root_glob: false,
            inner: rest,
        };
    }
    if let Some(rest) = os_str_strip_ascii_prefix(raw, "^") {
        return ParsedPathspec {
            is_exclude: true,
            force_root_glob: false,
            inner: rest,
        };
    }
    if let Some(after_open) = os_str_strip_ascii_prefix(raw, ":(") {
        let after_bytes = after_open.as_encoded_bytes();
        if let Some(close_pos) = after_bytes.iter().position(|&b| b == b')')
            && close_pos > 0
            && let Ok(attrs) = std::str::from_utf8(&after_bytes[..close_pos])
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
                // `after_bytes[..=close_pos]` is pure ASCII (`attrs` matched
                // known ASCII tokens followed by `')'`).
                let rest = os_str_slice_from_ascii_offset(after_open, close_pos + 1);
                return ParsedPathspec {
                    is_exclude,
                    force_root_glob,
                    inner: rest,
                };
            }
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
pub fn pathspec_is_exclude(raw: impl AsRef<OsStr>) -> bool {
    parse_pathspec(raw.as_ref()).is_exclude
}

/// Strip an exclusion prefix if present, returning `Some(inner)` for excluded
/// pathspecs and `None` for positive pathspecs.
#[must_use]
pub fn pathspec_strip_exclude<S: AsRef<OsStr> + ?Sized>(raw: &S) -> Option<&OsStr> {
    let parsed = parse_pathspec(raw.as_ref());
    parsed.is_exclude.then_some(parsed.inner)
}

/// Return whether a raw pathspec contains glob metacharacters (`*`, `?`, `[`).
#[must_use]
pub fn pathspec_is_glob(raw: impl AsRef<OsStr>) -> bool {
    bytes_contain_glob(parse_pathspec(raw.as_ref()).inner.as_encoded_bytes())
}

/// Return whether a raw pathspec explicitly names a directory via a trailing
/// platform path separator (`std::path::is_separator`).
#[must_use]
pub fn pathspec_has_dir_suffix(raw: impl AsRef<OsStr>) -> bool {
    parse_pathspec(raw.as_ref())
        .inner
        .as_encoded_bytes()
        .last()
        .copied()
        .is_some_and(byte_is_separator)
}

/// Normalize a raw pathspec or relative path into a clean [`PathBuf`] without
/// leading `./` or trailing separators by iterating [`Path::components`].
#[must_use]
pub fn pathspec_clean(raw: impl AsRef<OsStr>) -> PathBuf {
    let raw = raw.as_ref();
    if raw.is_empty() {
        return PathBuf::new();
    }

    let mut out = PathBuf::new();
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
                out.push(prefix.as_os_str());
            }
            Component::RootDir => {
                seen_non_cur = true;
                out.push(Component::RootDir.as_os_str());
            }
            Component::ParentDir => {
                seen_non_cur = true;
                out.push(Component::ParentDir.as_os_str());
            }
            Component::Normal(part) => {
                seen_non_cur = true;
                out.push(part);
            }
        }
    }

    if out.as_os_str().is_empty() && had_cur_dir {
        PathBuf::from(".")
    } else {
        out
    }
}

/// Extract the longest leading literal (non-glob) directory prefix of a
/// pathspec, useful as a sound directory-pruning hint before exact matching.
/// Returns an empty [`PathBuf`] when the pattern can match at arbitrary
/// top-level directories (e.g. `**/structure.txt`, `*.rs`, `.`).
#[must_use]
pub fn pathspec_literal_prefix(raw: impl AsRef<OsStr>) -> PathBuf {
    let parsed = parse_pathspec(raw.as_ref());
    let clean = pathspec_clean(parsed.inner);
    if clean.as_os_str().is_empty() || clean == Path::new(".") {
        return PathBuf::new();
    }
    if !bytes_contain_glob(clean.as_os_str().as_encoded_bytes()) {
        return clean;
    }
    let anchored = parsed.force_root_glob
        || parsed
            .inner
            .as_encoded_bytes()
            .iter()
            .copied()
            .any(byte_is_separator);
    if !anchored {
        return PathBuf::new();
    }
    let mut out = PathBuf::new();
    for comp in clean.components() {
        if bytes_contain_glob(comp.as_os_str().as_encoded_bytes()) {
            break;
        }
        out.push(comp.as_os_str());
    }
    out
}

/// Return whether a normalized relative `path` matches a single positive
/// pathspec `pattern` (exact file match, directory prefix match, or glob
/// pattern supporting `*`, `**`, `?`, and `[...]` character classes).
#[must_use]
pub fn pathspec_matches_single(path: impl AsRef<Path>, pattern: impl AsRef<OsStr>) -> bool {
    let parsed = parse_pathspec(pattern.as_ref());
    pathspec_matches_parsed(path.as_ref(), parsed.inner, parsed.force_root_glob)
}

fn clean_components(path: &Path) -> Vec<&OsStr> {
    path.components()
        .filter_map(|comp| match comp {
            Component::CurDir => None,
            Component::Prefix(p) => Some(p.as_os_str()),
            Component::RootDir => Some(Component::RootDir.as_os_str()),
            Component::ParentDir => Some(Component::ParentDir.as_os_str()),
            Component::Normal(part) => Some(part),
        })
        .collect()
}

fn pathspec_matches_parsed(path: &Path, raw_pattern: &OsStr, force_root_glob: bool) -> bool {
    let pat_clean = pathspec_clean(raw_pattern);
    if pat_clean.as_os_str().is_empty() || pat_clean == Path::new(".") {
        return true;
    }

    let file_clean = pathspec_clean(path.as_os_str());
    let file_segs = clean_components(&file_clean);
    let pat_clean_segs = clean_components(&pat_clean);

    if !bytes_contain_glob(pat_clean.as_os_str().as_encoded_bytes()) {
        return file_segs.starts_with(&pat_clean_segs);
    }

    let raw_bytes = raw_pattern.as_encoded_bytes();
    let dir_only = raw_bytes.last().copied().is_some_and(byte_is_separator);
    let anchored = force_root_glob || raw_bytes.iter().copied().any(byte_is_separator);

    let mut pat_segs: Vec<&OsStr> = Vec::with_capacity(pat_clean_segs.len() + 1);
    if !anchored {
        pat_segs.push(OsStr::new("**"));
    }
    pat_segs.extend(pat_clean_segs);
    segments_match(&file_segs, &pat_segs, dir_only)
}

/// Iterative two-pointer segment matcher supporting `**` (zero or more path
/// segments) and per-segment wildcards (`*`, `?`, `[...]`).
fn segments_match(path_segs: &[&OsStr], pat_segs: &[&OsStr], dir_only: bool) -> bool {
    let double_star = OsStr::new("**");
    let mut pi = 0usize;
    let mut si = 0usize;
    let mut star_pi: Option<usize> = None;
    let mut star_si = 0usize;

    loop {
        if pi < pat_segs.len() && pat_segs[pi] == double_star {
            while pi < pat_segs.len() && pat_segs[pi] == double_star {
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
fn segment_matches(text: &OsStr, pat: &OsStr) -> bool {
    if let (Some(t), Some(p)) = (text.to_str(), pat.to_str()) {
        segment_matches_chars(t, p)
    } else {
        segment_matches_bytes(text.as_encoded_bytes(), pat.as_encoded_bytes())
    }
}

fn segment_matches_chars(text: &str, pat: &str) -> bool {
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

fn segment_matches_bytes(t: &[u8], p: &[u8]) -> bool {
    let mut ti = 0usize;
    let mut pi = 0usize;
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;

    while ti < t.len() {
        if pi < p.len() && p[pi] == b'*' {
            while pi < p.len() && p[pi] == b'*' {
                pi += 1;
            }
            star_pi = Some(pi);
            star_ti = ti;
        } else if pi < p.len() && p[pi] == b'?' {
            pi += 1;
            ti += 1;
        } else if pi < p.len()
            && p[pi] == b'['
            && let Some((matched, next_pi)) = match_byte_class(p, pi, t[ti])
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

    while pi < p.len() && p[pi] == b'*' {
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

fn match_byte_class(pat: &[u8], open_idx: usize, b: u8) -> Option<(bool, usize)> {
    let mut i = open_idx + 1;
    if i >= pat.len() {
        return None;
    }
    let negate = pat[i] == b'!' || pat[i] == b'^';
    if negate {
        i += 1;
    }
    let first_item = i;
    let mut matched = false;
    while i < pat.len() {
        if pat[i] == b']' && i > first_item {
            return Some((matched ^ negate, i + 1));
        }
        if i + 2 < pat.len() && pat[i + 1] == b'-' && pat[i + 2] != b']' {
            if b >= pat[i] && b <= pat[i + 2] {
                matched = true;
            }
            i += 3;
        } else {
            if b == pat[i] {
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
pub fn pathspecs_match<P: AsRef<Path>, S: AsRef<OsStr>>(path: P, pathspecs: &[S]) -> bool {
    if pathspecs.is_empty() {
        return true;
    }

    let path = path.as_ref();
    let mut has_includes = false;
    let mut matched_include = false;

    for ps in pathspecs {
        let parsed = parse_pathspec(ps.as_ref());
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

        assert_eq!(pathspec_strip_exclude(":!foo"), Some(OsStr::new("foo")));
        assert_eq!(
            pathspec_strip_exclude(":(exclude)bar/"),
            Some(OsStr::new("bar/"))
        );
        assert_eq!(pathspec_strip_exclude("^baz"), Some(OsStr::new("baz")));
        assert_eq!(pathspec_strip_exclude("src/lib.rs"), None);

        assert!(pathspec_is_glob("src/*.rs"));
        assert!(pathspec_is_glob("src/a?.rs"));
        assert!(pathspec_is_glob("src/[ab].rs"));
        assert!(!pathspec_is_glob("src/lib.rs"));

        assert!(pathspec_has_dir_suffix("src/"));
        assert_eq!(pathspec_has_dir_suffix("src\\"), cfg!(windows));
        assert!(!pathspec_has_dir_suffix("src"));

        assert_eq!(pathspec_clean("././src/sub/"), PathBuf::from("src/sub"));
        if cfg!(windows) {
            assert_eq!(pathspec_clean("././src\\sub/"), PathBuf::from("src/sub"));
        } else {
            // On Unix, backslash is a valid literal filename character.
            assert_eq!(pathspec_clean("././src\\sub/"), PathBuf::from("src\\sub"));
        }
        assert_eq!(pathspec_clean("."), PathBuf::from("."));
        assert_eq!(pathspec_clean("./"), PathBuf::from("."));
        assert_eq!(pathspec_clean(""), PathBuf::from(""));
    }

    #[test]
    fn test_pathspec_matches_single_and_set() {
        assert!(pathspec_matches_single("src/lib.rs", "."));
        assert!(pathspec_matches_single("src/lib.rs", ""));
        assert!(pathspec_matches_single("src/lib.rs", "./src/"));
        assert!(pathspec_matches_single("src/lib.rs", "src/lib.rs"));
        assert!(!pathspec_matches_single("src_extra/lib.rs", "src"));

        assert!(pathspecs_match("any/file.rs", &[] as &[&str]));

        let inc_exc = vec!["crates/", ":!crates/ignored"];
        assert!(pathspecs_match("crates/core/src/lib.rs", &inc_exc));
        assert!(!pathspecs_match("crates/ignored/src/lib.rs", &inc_exc));
        assert!(!pathspecs_match("docs/README.md", &inc_exc));

        let exc_only = vec![":(exclude)tests/golden", "^dist/"];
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
            "**/*.txt",
            ":!**/ignored/**",
            ":(exclude,glob)**/skip.txt",
            ":(glob,exclude)root_only*.txt",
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
        assert_eq!(pathspec_literal_prefix("**/structure.txt"), PathBuf::new());
        assert_eq!(pathspec_literal_prefix("*.rs"), PathBuf::new());
        assert_eq!(pathspec_literal_prefix("./*.rs"), PathBuf::new());
        assert_eq!(
            pathspec_literal_prefix("crates/*/src/*.rs"),
            PathBuf::from("crates")
        );
        assert_eq!(
            pathspec_literal_prefix("tests/golden/**/structure.txt"),
            PathBuf::from("tests/golden")
        );
        assert_eq!(
            pathspec_literal_prefix("src/lib.rs"),
            PathBuf::from("src/lib.rs")
        );
        assert_eq!(pathspec_literal_prefix("."), PathBuf::new());
        assert_eq!(
            pathspec_literal_prefix(":(unknown)foo"),
            PathBuf::from(":(unknown)foo")
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_non_utf8_pathspec_matching_and_clean() {
        use std::os::unix::ffi::OsStrExt;

        let dir_and_file = Path::new(OsStr::from_bytes(b"dir\xff/sub/file\xfe.rs"));
        let exact = OsStr::from_bytes(b"dir\xff/sub/file\xfe.rs");
        let dir_prefix = OsStr::from_bytes(b"./dir\xff/");
        let glob_pat = OsStr::from_bytes(b"dir\xff/*/file?.rs");
        let excl_pat = OsStr::from_bytes(b":!dir\xff/sub/*");

        assert_eq!(
            pathspec_clean(dir_prefix),
            PathBuf::from(OsStr::from_bytes(b"dir\xff"))
        );
        assert_eq!(
            pathspec_literal_prefix(glob_pat),
            PathBuf::from(OsStr::from_bytes(b"dir\xff"))
        );
        assert!(pathspec_matches_single(dir_and_file, exact));
        assert!(pathspec_matches_single(dir_and_file, dir_prefix));
        assert!(pathspec_matches_single(dir_and_file, glob_pat));
        assert!(!pathspecs_match(dir_and_file, &[excl_pat]));
        assert_eq!(
            pathspec_strip_exclude(excl_pat),
            Some(OsStr::from_bytes(b"dir\xff/sub/*"))
        );
    }

    #[test]
    fn test_macos_nfd_unicode_and_special_chars_pathspecs() {
        // macOS APFS/HFS+ NFD decomposed Unicode (`e` + U+0301), spaces, and
        // literal colons/quotes in filenames.
        let nfd_file = Path::new("my dir/caf\u{0065}\u{0301}.rs");
        assert!(pathspec_matches_single(nfd_file, "my dir/"));
        assert!(pathspec_matches_single(
            nfd_file,
            "my dir/caf\u{0065}\u{0301}.rs"
        ));
        assert!(pathspec_matches_single(nfd_file, "my dir/*.rs"));
        assert_eq!(
            pathspec_literal_prefix("my dir/caf\u{0065}\u{0301}/*.rs"),
            PathBuf::from("my dir/caf\u{0065}\u{0301}")
        );
        assert_eq!(
            pathspec_clean("./my dir/caf\u{0065}\u{0301}/"),
            PathBuf::from("my dir/caf\u{0065}\u{0301}")
        );

        // Literal colons (valid in macOS/POSIX filenames, shown as `/` in
        // Finder) must not be confused with pathspec magic unless prefixed
        // with `:` magic syntax.
        let colon_file = Path::new("dir/foo:bar.rs");
        assert!(pathspec_matches_single(colon_file, "dir/foo:bar.rs"));
        assert!(pathspec_matches_single(colon_file, "dir/*:*.rs"));
        assert!(!pathspec_is_exclude("dir/foo:bar.rs"));
    }

    #[cfg(unix)]
    #[test]
    fn test_unix_literal_backslash_filename_is_not_a_separator() {
        // On macOS and Linux, `\` is a valid literal filename character, never
        // a directory separator.
        let path = Path::new(r"dir\literal.rs");
        assert!(!pathspec_has_dir_suffix(r"dir\"));
        assert_eq!(
            pathspec_clean(r"dir\literal.rs"),
            PathBuf::from(r"dir\literal.rs")
        );
        assert!(pathspec_matches_single(path, r"dir\literal.rs"));
        assert!(!pathspec_matches_single(
            Path::new("dir/literal.rs"),
            r"dir\literal.rs"
        ));
        assert!(!pathspec_matches_single(path, "dir/"));
    }

    #[cfg(windows)]
    #[test]
    fn test_windows_backslash_and_lone_surrogate_pathspecs() {
        use std::{ffi::OsString, os::windows::ffi::OsStringExt};

        // Windows backslash pathspecs match git's forward-slash paths.
        let git_path = Path::new("crates/diffuse-core/src/lib.rs");
        assert!(pathspec_has_dir_suffix(r"crates\diffuse-core\"));
        assert!(pathspec_matches_single(git_path, r"crates\diffuse-core\"));
        assert!(pathspec_matches_single(
            git_path,
            r".\crates\diffuse-core\src\lib.rs"
        ));
        assert!(pathspec_matches_single(git_path, r"crates\**\*.rs"));
        assert!(!pathspecs_match(
            git_path,
            &[r"crates\", r":(exclude)crates\diffuse-core\"]
        ));
        assert_eq!(
            pathspec_literal_prefix(r"crates\*\src\*.rs"),
            PathBuf::from("crates")
        );

        // Lone UTF-16 surrogates (WTF-8) survive pathspec parsing and matching
        // without lossy UTF-8 conversion.
        let mut dir_units: Vec<u16> = "dir_".encode_utf16().collect();
        dir_units.push(0xD800);
        let dir_os = OsString::from_wide(&dir_units);

        let mut path_os = dir_os.clone();
        path_os.push(r"\sub\file.rs");
        let path = PathBuf::from(&path_os);

        let mut clean_in = OsString::from(r".\");
        clean_in.push(&dir_os);
        clean_in.push(r"\");
        assert_eq!(pathspec_clean(&clean_in), PathBuf::from(&dir_os));

        let mut excl = OsString::from(":!");
        excl.push(&dir_os);
        excl.push(r"\sub\*");
        assert!(pathspec_matches_single(&path, &clean_in));
        assert!(!pathspecs_match(&path, &[&excl]));
        let mut expected = dir_os.clone();
        expected.push(r"\sub\*");
        assert_eq!(pathspec_strip_exclude(&excl), Some(expected.as_os_str()));
    }
}
