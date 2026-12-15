//! Extension and file-pattern to language profile mapping table and fence
//! tag normalization.

use std::{ffi::OsStr, path::Path, sync::LazyLock};

use crate::{
    language::{c_family, config, go, markdown, python, rust, shell, web},
    profile::LangProfile,
};

/// Pattern matching a file path to a registered language extension/profile.
///
/// Patterns operate on [`Path`] / [`OsStr`] components and filenames rather
/// than splitting `&str`, so arbitrary OS paths (including non-UTF-8 paths on
/// Unix) are handled without lossy conversion.
///
/// Patterns are evaluated in declaration order before falling back to the
/// filename's extension, allowing extensionless or non-standard filenames
/// (such as `Cargo.lock` or `.cargo/config`) to connect cleanly to an existing
/// language profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilePattern {
    /// Exact basename match via [`Path::file_name`] (e.g. `"Cargo.lock"`,
    /// `"Cargo.toml.orig"`, `"Pipfile"`).
    Basename(&'static str),
    /// Trailing path-component suffix match via [`Path::components`] (e.g.
    /// `".cargo/config"` matches `.cargo/config` and `sub/.cargo/config`, but
    /// not `my.cargo/config`).
    PathSuffix(&'static str),
    /// Basename glob pattern supporting `*` wildcards over
    /// [`OsStr::as_encoded_bytes`] (e.g. `"*.toml.in"`, `"Cargo.*.lock"`).
    BasenameGlob(&'static str),
    /// Extension match via [`Path::extension`] (excluding leading dotfiles
    /// without a second dot, such as `".toml"`).
    Extension(&'static str),
}

impl FilePattern {
    /// Returns whether this pattern matches `path`.
    #[must_use]
    pub fn matches_path<P: AsRef<Path> + ?Sized>(&self, path: &P) -> bool {
        let path = path.as_ref();
        match *self {
            Self::Basename(name) => path.file_name() == Some(OsStr::new(name)),
            Self::PathSuffix(suffix) => path_suffix_matches(path, Path::new(suffix)),
            Self::BasenameGlob(glob) => path
                .file_name()
                .is_some_and(|name| wildcard_match(glob.as_bytes(), name.as_encoded_bytes())),
            Self::Extension(ext) => path.extension() == Some(OsStr::new(ext)),
        }
    }
}

/// Declarative rule associating a [`FilePattern`] with a canonical language
/// extension key accepted by [`lang_profile`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FilePatternRule {
    pub pattern: FilePattern,
    pub ext: &'static str,
}

/// Built-in file-pattern rules connecting well-known filenames and path
/// suffixes to registered language extension keys.
///
/// Checked in order by [`lang_ext_for_path`] and [`lang_profile_for_path`]
/// before falling back to [`Path::extension`].
pub const FILE_PATTERN_RULES: &[FilePatternRule] = &[
    // Cargo & Rust TOML lock/configuration files
    FilePatternRule {
        pattern: FilePattern::Basename("Cargo.lock"),
        ext: "toml",
    },
    FilePatternRule {
        pattern: FilePattern::Basename("Cargo.toml.orig"),
        ext: "toml",
    },
    FilePatternRule {
        pattern: FilePattern::PathSuffix(".cargo/config"),
        ext: "toml",
    },
    FilePatternRule {
        pattern: FilePattern::PathSuffix(".cargo/credentials"),
        ext: "toml",
    },
    // Other well-established TOML configuration/lock files
    FilePatternRule {
        pattern: FilePattern::Basename("Pipfile"),
        ext: "toml",
    },
    FilePatternRule {
        pattern: FilePattern::Basename("poetry.lock"),
        ext: "toml",
    },
    FilePatternRule {
        pattern: FilePattern::Basename("uv.lock"),
        ext: "toml",
    },
    FilePatternRule {
        pattern: FilePattern::Basename("pdm.lock"),
        ext: "toml",
    },
    FilePatternRule {
        pattern: FilePattern::Basename("Gopkg.lock"),
        ext: "toml",
    },
    // Shell rc/login dotfiles, dotenv files, and package build scripts
    FilePatternRule {
        pattern: FilePattern::Basename(".bashrc"),
        ext: "sh",
    },
    FilePatternRule {
        pattern: FilePattern::Basename(".bash_profile"),
        ext: "sh",
    },
    FilePatternRule {
        pattern: FilePattern::Basename(".bash_logout"),
        ext: "sh",
    },
    FilePatternRule {
        pattern: FilePattern::Basename(".bash_aliases"),
        ext: "sh",
    },
    FilePatternRule {
        pattern: FilePattern::Basename(".profile"),
        ext: "sh",
    },
    FilePatternRule {
        pattern: FilePattern::Basename(".zshrc"),
        ext: "sh",
    },
    FilePatternRule {
        pattern: FilePattern::Basename(".zprofile"),
        ext: "sh",
    },
    FilePatternRule {
        pattern: FilePattern::Basename(".zshenv"),
        ext: "sh",
    },
    FilePatternRule {
        pattern: FilePattern::Basename(".zlogin"),
        ext: "sh",
    },
    FilePatternRule {
        pattern: FilePattern::Basename(".zlogout"),
        ext: "sh",
    },
    FilePatternRule {
        pattern: FilePattern::Basename("PKGBUILD"),
        ext: "sh",
    },
    FilePatternRule {
        pattern: FilePattern::Basename("APKBUILD"),
        ext: "sh",
    },
    FilePatternRule {
        pattern: FilePattern::Basename(".env"),
        ext: "sh",
    },
    FilePatternRule {
        pattern: FilePattern::BasenameGlob(".env.*"),
        ext: "sh",
    },
    // JSON lockfiles and tool configs
    FilePatternRule {
        pattern: FilePattern::Basename("flake.lock"),
        ext: "json",
    },
    FilePatternRule {
        pattern: FilePattern::Basename("Pipfile.lock"),
        ext: "json",
    },
    FilePatternRule {
        pattern: FilePattern::Basename("composer.lock"),
        ext: "json",
    },
    FilePatternRule {
        pattern: FilePattern::Basename(".swcrc"),
        ext: "json",
    },
    FilePatternRule {
        pattern: FilePattern::Basename(".watchmanconfig"),
        ext: "json",
    },
    FilePatternRule {
        pattern: FilePattern::Basename(".firebaserc"),
        ext: "json",
    },
    // YAML tool configs
    FilePatternRule {
        pattern: FilePattern::Basename(".clang-format"),
        ext: "yaml",
    },
    FilePatternRule {
        pattern: FilePattern::Basename(".clang-tidy"),
        ext: "yaml",
    },
    FilePatternRule {
        pattern: FilePattern::Basename(".clangd"),
        ext: "yaml",
    },
    FilePatternRule {
        pattern: FilePattern::Basename(".gemrc"),
        ext: "yaml",
    },
    // Python & Starlark build files
    FilePatternRule {
        pattern: FilePattern::Basename("BUILD"),
        ext: "py",
    },
    FilePatternRule {
        pattern: FilePattern::Basename("BUILD.bazel"),
        ext: "py",
    },
    FilePatternRule {
        pattern: FilePattern::Basename("WORKSPACE"),
        ext: "py",
    },
    FilePatternRule {
        pattern: FilePattern::Basename("WORKSPACE.bazel"),
        ext: "py",
    },
    FilePatternRule {
        pattern: FilePattern::Basename("BUCK"),
        ext: "py",
    },
    FilePatternRule {
        pattern: FilePattern::Basename("Tiltfile"),
        ext: "py",
    },
    FilePatternRule {
        pattern: FilePattern::Basename("SConstruct"),
        ext: "py",
    },
    FilePatternRule {
        pattern: FilePattern::Basename("SConscript"),
        ext: "py",
    },
    FilePatternRule {
        pattern: FilePattern::Basename("wscript"),
        ext: "py",
    },
];

fn path_suffix_matches(path: &Path, suffix: &Path) -> bool {
    let mut suffix_comps = suffix.components().rev();
    let mut path_comps = path.components().rev();
    let mut matched_any = false;
    for expected in &mut suffix_comps {
        matched_any = true;
        match path_comps.next() {
            Some(actual) if actual == expected => {}
            _ => return false,
        }
    }
    matched_any
}

fn wildcard_match(pattern: &[u8], text: &[u8]) -> bool {
    let (mut pi, mut ti) = (0, 0);
    let mut star_pi = None;
    let mut star_ti = 0;

    while ti < text.len() {
        if pi < pattern.len() && pattern[pi] == text[ti] {
            pi += 1;
            ti += 1;
        } else if pi < pattern.len() && pattern[pi] == b'*' {
            star_pi = Some(pi);
            pi += 1;
            star_ti = ti;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < pattern.len() && pattern[pi] == b'*' {
        pi += 1;
    }
    pi == pattern.len()
}

/// Resolve the canonical language extension key for `path` by matching `rules`
/// in declaration order and falling back to [`Path::extension`].
#[must_use]
pub fn resolve_lang_ext<'a, P: AsRef<Path> + ?Sized>(
    path: &'a P,
    rules: &[FilePatternRule],
) -> Option<&'a str> {
    let path = path.as_ref();
    for rule in rules {
        if rule.pattern.matches_path(path) {
            return Some(rule.ext);
        }
    }
    path.extension()
        .and_then(OsStr::to_str)
        .filter(|ext| !ext.is_empty())
}

/// Resolve the canonical language extension key for `path` using the built-in
/// [`FILE_PATTERN_RULES`] table and falling back to [`Path::extension`].
#[must_use]
pub fn lang_ext_for_path<P: AsRef<Path> + ?Sized>(path: &P) -> Option<&str> {
    resolve_lang_ext(path, FILE_PATTERN_RULES)
}

/// Resolve the [`LangProfile`] for `path` using [`FILE_PATTERN_RULES`] and
/// falling back to [`Path::extension`].
#[must_use]
pub fn lang_profile_for_path<P: AsRef<Path> + ?Sized>(path: &P) -> Option<&'static LangProfile> {
    lang_ext_for_path(path).and_then(lang_profile)
}

/// Resolve the [`LangProfile`] for `path`, checking `extra_rules` first, then
/// the built-in [`FILE_PATTERN_RULES`], then [`Path::extension`].
#[must_use]
pub fn lang_profile_for_path_with_rules<P: AsRef<Path> + ?Sized>(
    path: &P,
    extra_rules: &[FilePatternRule],
) -> Option<&'static LangProfile> {
    let path = path.as_ref();
    for rule in extra_rules {
        if rule.pattern.matches_path(path) {
            return lang_profile(rule.ext);
        }
    }
    lang_profile_for_path(path)
}

/// Normalize a fence tag (or file extension) to a profile key.
///
/// Language aliases map to their profile (`rust`→`rs`, `typescript`→`ts`…).
/// A Rust doc-comment fence carries a comma-separated **doctest attribute
/// list** — `rust,no_run`, `should_panic`, `edition2021`, `ignore_linux`, or
/// combos like `rust,no_run,edition2021`. Any `rust` token ⇒ a Rust example;
/// any modifier (`no_run`, `ignore`, `should_panic`, `compile_fail`,
/// `edition*`, `ignore_*`) ⇒ Rust is implied (the default lang in a `.rs`
/// doc fence is rust). A named language alias embedded in a rust crate's
/// doc (` ```python `) takes precedence and highlights as that language.
pub fn fence_lang_ext(tag: &str) -> &str {
    let mut rust_implied = false;
    for part in tag.split(',') {
        let p = part.trim();
        match p {
            "rust" => return "rs",
            "javascript" | "jsx" => return "js",
            "typescript" | "tsx" => return "ts",
            "python" => return "py",
            "shell" | "bash" | "zsh" => return "sh",
            "c++" | "cpp" => return "cpp",
            "markdown" | "md" => return "md",
            "json" | "jsonc" | "jsonl" => return "json",
            "ignore" | "no_run" | "should_panic" | "compile_fail" => rust_implied = true,
            "text" | "txt" | "plaintext" | "console" | "log" => return "",
            _ if p.starts_with("edition") || p.starts_with("ignore_") => rust_implied = true,
            _ => {}
        }
    }
    if rust_implied { "rs" } else { tag }
}

/// All registered file extensions supported by the registry.
pub const REGISTERED_EXTENSIONS: &[&str] = &[
    "rs",
    "ts",
    "tsx",
    "mts",
    "cts",
    "js",
    "jsx",
    "mjs",
    "cjs",
    "py",
    "pyi",
    "bzl",
    "sh",
    "bash",
    "zsh",
    "c",
    "h",
    "cc",
    "cpp",
    "cxx",
    "hh",
    "hpp",
    "hxx",
    "java",
    "go",
    "md",
    "markdown",
    "toml",
    "yaml",
    "yml",
    "json",
    "jsonc",
    "jsonl",
    "ndjson",
    "ipynb",
    "webmanifest",
    "geojson",
];

/// Returns all distinct language profiles registered in the syntax system.
pub fn all_registered_profiles() -> [&'static LangProfile; 10] {
    static RS: LazyLock<LangProfile> = LazyLock::new(rust::profile);
    static WEB: LazyLock<LangProfile> = LazyLock::new(web::profile);
    static PY: LazyLock<LangProfile> = LazyLock::new(python::profile);
    static SH: LazyLock<LangProfile> = LazyLock::new(shell::profile);
    static C_FAM: LazyLock<LangProfile> = LazyLock::new(c_family::profile);
    static GO: LazyLock<LangProfile> = LazyLock::new(go::profile);
    static MD: LazyLock<LangProfile> = LazyLock::new(markdown::profile);
    static TOML: LazyLock<LangProfile> = LazyLock::new(config::toml_profile);
    static YAML: LazyLock<LangProfile> = LazyLock::new(config::yaml_profile);
    static JSON: LazyLock<LangProfile> = LazyLock::new(config::json_profile);

    [
        &*RS, &*WEB, &*PY, &*SH, &*C_FAM, &*GO, &*MD, &*TOML, &*YAML, &*JSON,
    ]
}

pub fn lang_profile(ext: &str) -> Option<&'static LangProfile> {
    let [rs, web, py, sh, c_fam, go, md, toml, yaml, json] = all_registered_profiles();

    // Fence ids are LANGUAGE names (` ```rust `); the profiles are keyed by
    // the file EXTENSIONS (`rs`). Map the common aliases — and the rust
    // doctest attribute lists — so a labeled fence actually highlights.
    let ext = fence_lang_ext(ext);
    match ext {
        "rs" => Some(rs),
        "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" => Some(web),
        "py" | "pyi" | "bzl" => Some(py),
        "sh" | "bash" | "zsh" => Some(sh),
        "c" | "h" | "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" | "java" => Some(c_fam),
        "go" => Some(go),
        "md" | "markdown" => Some(md),
        "toml" => Some(toml),
        "yaml" | "yml" => Some(yaml),
        "json" | "jsonc" | "jsonl" | "ndjson" | "ipynb" | "webmanifest" | "geojson" => Some(json),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_non_salient_matches_four_way_disjunction_for_all_profiles() {
        let extra_probes = [
            "", "foo", "bar", "HashMap", "let_x", "true_val", "u32_max", "as_ref",
        ];

        for profile in all_registered_profiles() {
            let expected = |w: &str| {
                profile.is_keyword(w)
                    || profile.is_literal(w)
                    || profile.is_builtin_type(w)
                    || profile.is_operator_keyword(w)
            };

            for table in [
                profile.keywords,
                profile.literals,
                profile.builtin_types,
                profile.operator_keywords,
                profile.control_flow_keywords,
                profile.declaration_keywords,
                profile.operators,
            ] {
                for &w in table {
                    assert_eq!(
                        profile.is_non_salient(w),
                        expected(w),
                        "profile={} word={w:?}",
                        profile.name
                    );
                    if w.len() > 1 && w.is_char_boundary(w.len() - 1) {
                        let prefix = &w[..w.len() - 1];
                        assert_eq!(
                            profile.is_non_salient(prefix),
                            expected(prefix),
                            "profile={} prefix={prefix:?}",
                            profile.name
                        );
                    }
                    let suffix_us = format!("{w}_");
                    assert_eq!(
                        profile.is_non_salient(&suffix_us),
                        expected(&suffix_us),
                        "profile={} suffix={suffix_us:?}",
                        profile.name
                    );
                    let prefix_us = format!("_{w}");
                    assert_eq!(
                        profile.is_non_salient(&prefix_us),
                        expected(&prefix_us),
                        "profile={} prefix_us={prefix_us:?}",
                        profile.name
                    );
                    let upper = w.to_ascii_uppercase();
                    assert_eq!(
                        profile.is_non_salient(&upper),
                        expected(&upper),
                        "profile={} upper={upper:?}",
                        profile.name
                    );
                }
            }

            for probe in extra_probes {
                assert_eq!(
                    profile.is_non_salient(probe),
                    expected(probe),
                    "profile={} probe={probe:?}",
                    profile.name
                );
            }
        }
    }

    #[test]
    fn test_file_pattern_variants_and_edge_cases() {
        use std::path::PathBuf;

        // Basename matching across &str, Path, and PathBuf.
        let cargo_lock = FilePattern::Basename("Cargo.lock");
        assert!(cargo_lock.matches_path("Cargo.lock"));
        assert!(cargo_lock.matches_path(Path::new("crates/diffuse/Cargo.lock")));
        assert!(cargo_lock.matches_path(&PathBuf::from("crates/diffuse/Cargo.lock")));
        assert!(!cargo_lock.matches_path("Cargo.lock.bak"));
        assert!(!cargo_lock.matches_path("my-Cargo.lock"));

        // PathSuffix matched via Path::components() (normalizes `.` and anchors
        // on component boundaries).
        let cargo_cfg = FilePattern::PathSuffix(".cargo/config");
        assert!(cargo_cfg.matches_path(".cargo/config"));
        assert!(cargo_cfg.matches_path("workspace/.cargo/config"));
        assert!(cargo_cfg.matches_path("workspace/.cargo/./config"));
        assert!(!cargo_cfg.matches_path("my.cargo/config"));
        assert!(!cargo_cfg.matches_path(".cargo/config.bak"));
        assert!(!FilePattern::PathSuffix("").matches_path(".cargo/config"));

        // BasenameGlob with leading, middle, trailing, and repeated wildcards.
        let glob_mid = FilePattern::BasenameGlob("Cargo.*.lock");
        assert!(glob_mid.matches_path("Cargo.dev.lock"));
        assert!(glob_mid.matches_path("sub/Cargo..lock"));
        assert!(!glob_mid.matches_path("Cargo.lock"));

        let glob_multi = FilePattern::BasenameGlob("*.toml.*");
        assert!(glob_multi.matches_path("Cargo.toml.orig"));
        assert!(glob_multi.matches_path("a/b/config.toml.in"));
        assert!(!glob_multi.matches_path("Cargo.toml"));

        let glob_trail = FilePattern::BasenameGlob("config*");
        assert!(glob_trail.matches_path("config"));
        assert!(glob_trail.matches_path("config.local"));
        assert!(!glob_trail.matches_path("myconfig"));

        // Extension matching ignores dotfiles with no second dot and trailing
        // dots.
        let toml_ext = FilePattern::Extension("toml");
        assert!(toml_ext.matches_path("Cargo.toml"));
        assert!(toml_ext.matches_path(".rustfmt.toml"));
        assert!(toml_ext.matches_path("dir/.clippy.toml"));
        assert!(!toml_ext.matches_path(".toml"));
        assert!(!toml_ext.matches_path("Cargo.toml."));
        assert!(!toml_ext.matches_path("dir.toml/README"));

        // Non-UTF-8 OS paths (Unix) match cleanly without UTF-8 conversion.
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;

            let non_utf8_lock = Path::new(OsStr::from_bytes(b"dir\xff/Cargo.lock"));
            assert!(cargo_lock.matches_path(non_utf8_lock));
            assert_eq!(lang_ext_for_path(non_utf8_lock), Some("toml"));

            let non_utf8_cfg = Path::new(OsStr::from_bytes(b"dir\xff/.cargo/config"));
            assert!(cargo_cfg.matches_path(non_utf8_cfg));
            assert_eq!(lang_ext_for_path(non_utf8_cfg), Some("toml"));

            let non_utf8_stem = Path::new(OsStr::from_bytes(b"dir\xff/cfg\xfe.toml"));
            assert!(toml_ext.matches_path(non_utf8_stem));
            assert!(FilePattern::BasenameGlob("*.toml").matches_path(non_utf8_stem));
            assert_eq!(lang_ext_for_path(non_utf8_stem), Some("toml"));

            let non_utf8_ext = Path::new(OsStr::from_bytes(b"file.\xff"));
            assert_eq!(lang_ext_for_path(non_utf8_ext), None);
            assert!(lang_profile_for_path(non_utf8_ext).is_none());
        }

        // macOS APFS NFD decomposed Unicode in parent dirs and stems.
        let nfd_lock = Path::new("dir/caf\u{0065}\u{0301}/Cargo.lock");
        assert!(cargo_lock.matches_path(nfd_lock));
        assert_eq!(lang_ext_for_path(nfd_lock), Some("toml"));
        let nfd_cfg = Path::new("caf\u{0065}\u{0301}/.cargo/config");
        assert!(cargo_cfg.matches_path(nfd_cfg));
        assert_eq!(lang_ext_for_path(nfd_cfg), Some("toml"));
        let nfd_rs = Path::new("caf\u{0065}\u{0301}.rs");
        assert_eq!(lang_ext_for_path(nfd_rs), Some("rs"));

        // Windows backslash paths and lone UTF-16 surrogates (WTF-8).
        #[cfg(windows)]
        {
            use std::{ffi::OsString, os::windows::ffi::OsStringExt};

            assert_eq!(
                lang_ext_for_path(Path::new(r"C:\Users\me\.cargo\config")),
                Some("toml")
            );
            assert_eq!(
                lang_ext_for_path(Path::new(r"crates\foo\Cargo.lock")),
                Some("toml")
            );
            assert_eq!(
                lang_ext_for_path(Path::new(r"deploy\.env.local")),
                Some("sh")
            );

            let mut wide: Vec<u16> = r"dir_".encode_utf16().collect();
            wide.push(0xD800);
            let mut lock_wide = wide.clone();
            lock_wide.extend(r"\Cargo.lock".encode_utf16());
            let lock_path = PathBuf::from(OsString::from_wide(&lock_wide));
            assert!(cargo_lock.matches_path(&lock_path));
            assert_eq!(lang_ext_for_path(&lock_path), Some("toml"));

            let mut cfg_wide = wide.clone();
            cfg_wide.extend(r"\.cargo\config".encode_utf16());
            let cfg_path = PathBuf::from(OsString::from_wide(&cfg_wide));
            assert!(cargo_cfg.matches_path(&cfg_path));
            assert_eq!(lang_ext_for_path(&cfg_path), Some("toml"));

            let mut stem_wide = wide;
            stem_wide.extend(r"\cfg.toml".encode_utf16());
            let stem_path = PathBuf::from(OsString::from_wide(&stem_wide));
            assert!(toml_ext.matches_path(&stem_path));
            assert!(FilePattern::BasenameGlob("*.toml").matches_path(&stem_path));
            assert_eq!(lang_ext_for_path(&stem_path), Some("toml"));
        }
    }

    #[test]
    fn test_builtin_rules_and_custom_rule_overrides() {
        // Every built-in rule must resolve to a valid registered profile.
        for rule in FILE_PATTERN_RULES {
            assert!(
                lang_profile(rule.ext).is_some(),
                "built-in rule {:?} references unknown ext {:?}",
                rule.pattern,
                rule.ext
            );
        }

        // Built-in patterns across TOML, Shell, JSON, YAML, Python/Starlark,
        // and newly added extensions resolve to their expected profiles.
        for (path, expected_profile) in [
            ("Cargo.lock", "toml"),
            ("crates/foo/Cargo.lock", "toml"),
            ("vendor/pkg/Cargo.toml.orig", "toml"),
            (".cargo/config", "toml"),
            ("sub/.cargo/config", "toml"),
            (".cargo/credentials", "toml"),
            ("Pipfile", "toml"),
            ("poetry.lock", "toml"),
            ("uv.lock", "toml"),
            ("pdm.lock", "toml"),
            ("Gopkg.lock", "toml"),
            ("Cargo.toml", "toml"),
            (".rustfmt.toml", "toml"),
            ("rust-toolchain.toml", "toml"),
            (".bashrc", "shell"),
            ("home/.zshrc", "shell"),
            (".profile", "shell"),
            ("PKGBUILD", "shell"),
            ("APKBUILD", "shell"),
            (".env", "shell"),
            (".env.local", "shell"),
            ("deploy/.env.production", "shell"),
            ("scripts/init.zsh", "shell"),
            ("flake.lock", "json"),
            ("Pipfile.lock", "json"),
            ("composer.lock", "json"),
            (".swcrc", "json"),
            (".watchmanconfig", "json"),
            (".firebaserc", "json"),
            ("tsconfig.jsonc", "json"),
            ("events.ndjson", "json"),
            ("notebook.ipynb", "json"),
            ("site.webmanifest", "json"),
            ("map.geojson", "json"),
            (".clang-format", "yaml"),
            (".clang-tidy", "yaml"),
            (".clangd", "yaml"),
            (".gemrc", "yaml"),
            ("BUILD", "python"),
            ("pkg/BUILD.bazel", "python"),
            ("WORKSPACE", "python"),
            ("WORKSPACE.bazel", "python"),
            ("BUCK", "python"),
            ("Tiltfile", "python"),
            ("SConstruct", "python"),
            ("SConscript", "python"),
            ("wscript", "python"),
            ("stubs/foo.pyi", "python"),
            ("rules/defs.bzl", "python"),
            ("config.cjs", "web"),
            ("mod.mts", "web"),
            ("mod.cts", "web"),
            ("src/foo.cc", "c_family"),
            ("src/foo.cxx", "c_family"),
            ("include/foo.hh", "c_family"),
            ("include/foo.hxx", "c_family"),
        ] {
            assert_eq!(
                lang_profile_for_path(path).map(|p| p.name),
                Some(expected_profile),
                "path={path}"
            );
        }

        // Standard extensions and unknown paths still fall back cleanly.
        assert_eq!(
            lang_profile_for_path("src/main.rs").map(|p| p.name),
            Some("rust")
        );
        assert!(lang_profile_for_path("README").is_none());
        assert!(lang_profile_for_path("not.cargo/config").is_none());
        assert_eq!(lang_ext_for_path("Cargo.toml."), None);

        // Custom rules take precedence over built-in rules and extensions.
        const CUSTOM: &[FilePatternRule] = &[
            FilePatternRule {
                pattern: FilePattern::BasenameGlob("*.conf"),
                ext: "toml",
            },
            FilePatternRule {
                pattern: FilePattern::Basename("Cargo.lock"),
                ext: "yaml",
            },
        ];
        assert_eq!(
            lang_profile_for_path_with_rules("etc/app.conf", CUSTOM).map(|p| p.name),
            Some("toml")
        );
        assert_eq!(
            lang_profile_for_path_with_rules("Cargo.lock", CUSTOM).map(|p| p.name),
            Some("yaml")
        );
        // Built-in rules remain active when custom rules do not match.
        assert_eq!(
            lang_profile_for_path_with_rules(".cargo/config", CUSTOM).map(|p| p.name),
            Some("toml")
        );
    }
}
