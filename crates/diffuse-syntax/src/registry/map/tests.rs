//! Unit tests for profile registry lookups, file pattern matching, and
//! registered profile invariants.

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
        ("App.jsx", "jsx"),
        ("SolarDial.tsx", "jsx"),
        ("migrations/001_init.sql", "sql"),
        ("src/foo.c", "c"),
        ("include/foo.h", "c"),
        ("src/foo.cc", "cpp"),
        ("src/foo.cpp", "cpp"),
        ("src/foo.cxx", "cpp"),
        ("include/foo.hh", "cpp"),
        ("include/foo.hpp", "cpp"),
        ("include/foo.hxx", "cpp"),
        ("Makefile", "makefile"),
        ("c/Makefile", "makefile"),
        ("makefile", "makefile"),
        ("GNUmakefile", "makefile"),
        ("BSDmakefile", "makefile"),
        ("Makefile.am", "makefile"),
        ("Makefile.in", "makefile"),
        ("build/Makefile.common", "makefile"),
        ("rules.mk", "makefile"),
        ("sub/common.mk", "makefile"),
        ("build.mak", "makefile"),
        ("tasks.make", "makefile"),
        ("calcus.pl", "perl"),
        ("lib/Calcus/Complex.pm", "perl"),
        ("t/calcus.t", "perl"),
        ("Makefile.PL", "perl"),
        ("sub/Makefile.PL", "perl"),
        ("Build.PL", "perl"),
        ("cpanfile", "perl"),
        ("index.html", "html"),
        ("page.htm", "html"),
        ("doc.xhtml", "html"),
        ("feed.xml", "xml"),
        ("assets/emblem.svg", "xml"),
        ("schema.xsd", "xml"),
        ("style.xsl", "xml"),
        ("Info.plist", "xml"),
        ("styles.css", "css"),
        ("css/tokens.css", "css"),
        ("styles/theme.scss", "scss"),
        ("styles/legacy.sass", "scss"),
        ("styles/vars.less", "less"),
        ("App.vue", "vue"),
        ("Counter.svelte", "svelte"),
        ("Layout.astro", "astro"),
    ] {
        assert_eq!(
            lang_profile_for_path(path).map(|p| p.name),
            Some(expected_profile),
            "path={path}"
        );
    }

    assert_eq!(lang_profile("c++").map(|p| p.name), Some("cpp"));
    for alias in ["perl", "pl"] {
        assert_eq!(
            lang_profile(alias).map(|p| p.name),
            Some("perl"),
            "alias={alias}"
        );
    }
    for (alias, expected) in [
        ("html", "html"),
        ("htm", "html"),
        ("xhtml", "html"),
        ("xml", "xml"),
        ("svg", "xml"),
        ("css", "css"),
        ("vue", "vue"),
        ("svelte", "svelte"),
        ("astro", "astro"),
        ("scss", "scss"),
        ("sass", "scss"),
        ("less", "less"),
        ("jsx", "jsx"),
        ("tsx", "jsx"),
        ("javascript", "web"),
        ("typescript", "web"),
        ("sql", "sql"),
        ("postgres", "sql"),
        ("postgresql", "sql"),
        ("pgsql", "sql"),
        ("plpgsql", "sql"),
        ("sqlite", "sql"),
        ("mysql", "sql"),
        ("tsql", "sql"),
    ] {
        assert_eq!(
            lang_profile(alias).map(|p| p.name),
            Some(expected),
            "alias={alias}"
        );
    }
    for alias in ["makefile", "make", "mk", "gnumake"] {
        assert_eq!(
            lang_profile(alias).map(|p| p.name),
            Some("makefile"),
            "alias={alias}"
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

#[test]
fn test_all_profiles_operators_sorted() {
    for prof in all_registered_profiles() {
        let mut sorted = prof.operators.to_vec();
        sorted.sort();
        assert_eq!(
            prof.operators,
            sorted.as_slice(),
            "operators in profile `{}` not sorted. Expected:\n{:?}",
            prof.name,
            sorted
        );
        for &op in prof.operators {
            assert!(
                prof.is_operator_anchor(op),
                "is_operator_anchor failed for `{op}` in profile `{}`",
                prof.name
            );
        }
        assert!(
            !prof.is_operator_anchor("not_an_operator"),
            "non-operator returned true for profile `{}`",
            prof.name
        );
    }
}

#[test]
fn test_all_profiles_keywords_sorted() {
    for prof in all_registered_profiles() {
        let mut sorted = prof.keywords.to_vec();
        sorted.sort();
        assert_eq!(
            prof.keywords,
            sorted.as_slice(),
            "keywords in profile `{}` not sorted. Expected:\n{:?}",
            prof.name,
            sorted
        );

        let mut sorted_cf = prof.control_flow_keywords.to_vec();
        sorted_cf.sort();
        assert_eq!(
            prof.control_flow_keywords,
            sorted_cf.as_slice(),
            "control_flow_keywords in profile `{}` not sorted. Expected:\n{:?}",
            prof.name,
            sorted_cf
        );

        let mut sorted_decl = prof.declaration_keywords.to_vec();
        sorted_decl.sort();
        assert_eq!(
            prof.declaration_keywords,
            sorted_decl.as_slice(),
            "declaration_keywords in profile `{}` not sorted. Expected:\n{:?}",
            prof.name,
            sorted_decl
        );

        let mut sorted_types = prof.builtin_types.to_vec();
        sorted_types.sort();
        assert_eq!(
            prof.builtin_types,
            sorted_types.as_slice(),
            "builtin_types in profile `{}` not sorted. Expected:\n{:?}",
            prof.name,
            sorted_types
        );

        let mut sorted_op_kw = prof.operator_keywords.to_vec();
        sorted_op_kw.sort();
        assert_eq!(
            prof.operator_keywords,
            sorted_op_kw.as_slice(),
            "operator_keywords in profile `{}` not sorted. Expected:\n{:?}",
            prof.name,
            sorted_op_kw
        );

        let mut sorted_pp = prof.preprocessor_directives.to_vec();
        sorted_pp.sort();
        assert_eq!(
            prof.preprocessor_directives,
            sorted_pp.as_slice(),
            "preprocessor_directives in profile `{}` not sorted. Expected:\n{:?}",
            prof.name,
            sorted_pp
        );
    }
}

#[test]
fn test_registered_extensions_resolve() {
    for &ext in REGISTERED_EXTENSIONS {
        assert!(
            lang_profile(ext).is_some(),
            "registered extension `{ext}` must resolve to a valid LangProfile"
        );
    }
}

#[test]
fn test_graphql_profile_registration() {
    assert_eq!(fence_lang_ext("graphql"), "graphql");
    assert_eq!(fence_lang_ext("gql"), "graphql");
    assert_eq!(lang_profile("graphql").map(|p| p.name), Some("graphql"));
    assert_eq!(lang_profile("gql").map(|p| p.name), Some("graphql"));
    assert_eq!(
        lang_profile_for_path("schema.graphql").map(|p| p.name),
        Some("graphql")
    );
    assert_eq!(
        lang_profile_for_path("operations.gql").map(|p| p.name),
        Some("graphql")
    );
}

#[test]
fn test_php_profile_registration() {
    assert_eq!(fence_lang_ext("php"), "php");
    assert_eq!(lang_profile("php").map(|p| p.name), Some("php"));
    assert_eq!(lang_profile("phtml").map(|p| p.name), Some("php"));
    assert_eq!(lang_profile("php_code").map(|p| p.name), Some("php_code"));
    assert_eq!(
        lang_profile_for_path("src/Station.php").map(|p| p.name),
        Some("php")
    );
    assert_eq!(
        lang_profile_for_path("templates/dashboard.phtml").map(|p| p.name),
        Some("php")
    );
}

#[test]
fn test_java_profile_registration() {
    assert_eq!(fence_lang_ext("java"), "java");
    assert_eq!(lang_profile("java").map(|p| p.name), Some("java"));
    assert_eq!(
        lang_profile_for_path("src/Main.java").map(|p| p.name),
        Some("java")
    );
    assert_eq!(lang_profile("c").map(|p| p.name), Some("c"));
}

#[test]
fn test_kotlin_profile_registration() {
    assert_eq!(fence_lang_ext("kt"), "kt");
    assert_eq!(fence_lang_ext("kts"), "kt");
    assert_eq!(fence_lang_ext("kotlin"), "kt");
    assert_eq!(lang_profile("kt").map(|p| p.name), Some("kotlin"));
    assert_eq!(lang_profile("kts").map(|p| p.name), Some("kotlin"));
    assert_eq!(lang_profile("kotlin").map(|p| p.name), Some("kotlin"));
    assert_eq!(
        lang_profile_for_path("src/Main.kt").map(|p| p.name),
        Some("kotlin")
    );
    assert_eq!(
        lang_profile_for_path("build.gradle.kts").map(|p| p.name),
        Some("kotlin")
    );
    assert_eq!(
        lang_profile_for_path("settings.gradle.kts").map(|p| p.name),
        Some("kotlin")
    );
}

#[test]
fn test_html_template_profile_registration() {
    for (ext, expected) in [
        ("jinja", "jinja"),
        ("jinja2", "jinja"),
        ("j2", "jinja"),
        ("njk", "jinja"),
        ("twig", "jinja"),
        ("hbs", "hbs"),
        ("handlebars", "hbs"),
        ("mustache", "hbs"),
        ("tmpl", "gotmpl"),
        ("gotmpl", "gotmpl"),
        ("gohtml", "gotmpl"),
    ] {
        assert_eq!(lang_profile(ext).map(|p| p.name), Some(expected));
        assert_eq!(
            lang_profile_for_path(&format!("view.{ext}")).map(|p| p.name),
            Some(expected)
        );
    }
    for (alias, expected) in [
        ("django", "jinja"),
        ("nunjucks", "jinja"),
        ("twig", "jinja"),
        ("handlebars", "hbs"),
        ("mustache", "hbs"),
        ("gohtml", "gotmpl"),
        ("gotmpl", "gotmpl"),
    ] {
        assert_eq!(fence_lang_ext(alias), expected);
    }
}
