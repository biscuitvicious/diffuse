//! Extension and file-pattern to language profile mapping table and fence
//! tag normalization.

use std::{ffi::OsStr, path::Path, sync::LazyLock};

use crate::{
    language::{
        c_family, config, css, go, graphql, java, kotlin, makefile, markdown, markup, perl, php,
        python, rust, shell, sql, web,
    },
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
    // Perl (before `Makefile.*` so `Makefile.PL` resolves to Perl)
    FilePatternRule {
        pattern: FilePattern::Basename("Makefile.PL"),
        ext: "pl",
    },
    FilePatternRule {
        pattern: FilePattern::Basename("Build.PL"),
        ext: "pl",
    },
    FilePatternRule {
        pattern: FilePattern::Basename("cpanfile"),
        ext: "pl",
    },
    // Makefiles
    FilePatternRule {
        pattern: FilePattern::Basename("Makefile"),
        ext: "mk",
    },
    FilePatternRule {
        pattern: FilePattern::Basename("makefile"),
        ext: "mk",
    },
    FilePatternRule {
        pattern: FilePattern::Basename("GNUmakefile"),
        ext: "mk",
    },
    FilePatternRule {
        pattern: FilePattern::Basename("BSDmakefile"),
        ext: "mk",
    },
    FilePatternRule {
        pattern: FilePattern::BasenameGlob("Makefile.*"),
        ext: "mk",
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
            "javascript" => return "js",
            "typescript" => return "ts",
            "jsx" | "tsx" => return "jsx",
            "python" => return "py",
            "shell" | "bash" | "zsh" => return "sh",
            "c++" | "cpp" => return "cpp",
            "markdown" | "md" => return "md",
            "json" | "jsonc" | "jsonl" => return "json",
            "makefile" | "make" | "mk" | "gnumake" => return "mk",
            "perl" | "pl" => return "pl",
            "html" | "htm" | "xhtml" => return "html",
            "xml" | "svg" => return "xml",
            "css" => return "css",
            "scss" | "sass" => return "scss",
            "less" => return "less",
            "vue" => return "vue",
            "svelte" => return "svelte",
            "astro" => return "astro",
            "sql" | "postgres" | "postgresql" | "pgsql" | "plpgsql" | "sqlite" | "mysql"
            | "tsql" => return "sql",
            "graphql" | "gql" => return "graphql",
            "php" | "phtml" => return "php",
            "jinja" | "jinja2" | "j2" | "django" | "nunjucks" | "njk" | "twig" => return "jinja",
            "hbs" | "handlebars" | "mustache" => return "hbs",
            "gotmpl" | "gohtml" | "tmpl" => return "gotmpl",
            "java" => return "java",
            "kt" | "kts" | "kotlin" => return "kt",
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
    "kt",
    "kts",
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
    "mk",
    "mak",
    "make",
    "pl",
    "pm",
    "t",
    "html",
    "htm",
    "xhtml",
    "xml",
    "svg",
    "xsl",
    "xslt",
    "xsd",
    "plist",
    "css",
    "scss",
    "sass",
    "less",
    "vue",
    "svelte",
    "astro",
    "sql",
    "graphql",
    "gql",
    "php",
    "phtml",
    "jinja",
    "jinja2",
    "j2",
    "njk",
    "twig",
    "hbs",
    "handlebars",
    "mustache",
    "tmpl",
    "gotmpl",
    "gohtml",
];

/// Returns all distinct language profiles registered in the syntax system.
pub fn all_registered_profiles() -> [&'static LangProfile; 31] {
    static RS: LazyLock<LangProfile> = LazyLock::new(rust::profile);
    static WEB: LazyLock<LangProfile> = LazyLock::new(web::profile);
    static JSX: LazyLock<LangProfile> = LazyLock::new(web::jsx_profile);
    static PY: LazyLock<LangProfile> = LazyLock::new(python::profile);
    static SH: LazyLock<LangProfile> = LazyLock::new(shell::profile);
    static C: LazyLock<LangProfile> = LazyLock::new(c_family::c_profile);
    static CPP: LazyLock<LangProfile> = LazyLock::new(c_family::cpp_profile);
    static GO: LazyLock<LangProfile> = LazyLock::new(go::profile);
    static MD: LazyLock<LangProfile> = LazyLock::new(markdown::profile);
    static TOML: LazyLock<LangProfile> = LazyLock::new(config::toml_profile);
    static YAML: LazyLock<LangProfile> = LazyLock::new(config::yaml_profile);
    static JSON: LazyLock<LangProfile> = LazyLock::new(config::json_profile);
    static MAKE: LazyLock<LangProfile> = LazyLock::new(makefile::profile);
    static PERL: LazyLock<LangProfile> = LazyLock::new(perl::profile);
    static HTML: LazyLock<LangProfile> = LazyLock::new(markup::html_profile);
    static XML: LazyLock<LangProfile> = LazyLock::new(markup::xml_profile);
    static CSS: LazyLock<LangProfile> = LazyLock::new(css::profile);
    static VUE: LazyLock<LangProfile> = LazyLock::new(markup::vue_profile);
    static SVELTE: LazyLock<LangProfile> = LazyLock::new(markup::svelte_profile);
    static ASTRO: LazyLock<LangProfile> = LazyLock::new(markup::astro_profile);
    static SCSS: LazyLock<LangProfile> = LazyLock::new(css::scss_profile);
    static LESS: LazyLock<LangProfile> = LazyLock::new(css::less_profile);
    static SQL: LazyLock<LangProfile> = LazyLock::new(sql::profile);
    static GRAPHQL: LazyLock<LangProfile> = LazyLock::new(graphql::profile);
    static PHP: LazyLock<LangProfile> = LazyLock::new(markup::php_profile);
    static PHP_CODE: LazyLock<LangProfile> = LazyLock::new(php::php_code_profile);
    static JINJA: LazyLock<LangProfile> = LazyLock::new(markup::jinja_profile);
    static HBS: LazyLock<LangProfile> = LazyLock::new(markup::hbs_profile);
    static GOTMPL: LazyLock<LangProfile> = LazyLock::new(markup::gotmpl_profile);
    static JAVA: LazyLock<LangProfile> = LazyLock::new(java::profile);
    static KOTLIN: LazyLock<LangProfile> = LazyLock::new(kotlin::profile);

    [
        &*RS, &*WEB, &*JSX, &*PY, &*SH, &*C, &*CPP, &*GO, &*MD, &*TOML, &*YAML, &*JSON, &*MAKE,
        &*PERL, &*HTML, &*XML, &*CSS, &*VUE, &*SVELTE, &*ASTRO, &*SCSS, &*LESS, &*SQL, &*GRAPHQL,
        &*PHP, &*PHP_CODE, &*JINJA, &*HBS, &*GOTMPL, &*JAVA, &*KOTLIN,
    ]
}

pub fn lang_profile(ext: &str) -> Option<&'static LangProfile> {
    let [
        rs,
        web,
        jsx,
        py,
        sh,
        c,
        cpp,
        go,
        md,
        toml,
        yaml,
        json,
        make,
        perl,
        html,
        xml,
        css,
        vue,
        svelte,
        astro,
        scss,
        less,
        sql,
        graphql,
        php,
        php_code,
        jinja,
        hbs,
        gotmpl,
        java,
        kotlin,
    ] = all_registered_profiles();

    // Fence ids are LANGUAGE names (` ```rust `); the profiles are keyed by
    // the file EXTENSIONS (`rs`). Map the common aliases — and the rust
    // doctest attribute lists — so a labeled fence actually highlights.
    let ext = fence_lang_ext(ext);
    match ext {
        "rs" => Some(rs),
        "ts" | "mts" | "cts" | "js" | "mjs" | "cjs" => Some(web),
        "jsx" | "tsx" => Some(jsx),
        "py" | "pyi" | "bzl" => Some(py),
        "sh" | "bash" | "zsh" => Some(sh),
        "c" | "h" => Some(c),
        "java" => Some(java),
        "kt" | "kts" => Some(kotlin),
        "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" => Some(cpp),
        "go" => Some(go),
        "md" | "markdown" => Some(md),
        "toml" => Some(toml),
        "yaml" | "yml" => Some(yaml),
        "json" | "jsonc" | "jsonl" | "ndjson" | "ipynb" | "webmanifest" | "geojson" => Some(json),
        "mk" | "mak" | "make" => Some(make),
        "pl" | "pm" | "t" => Some(perl),
        "html" | "htm" | "xhtml" => Some(html),
        "xml" | "svg" | "xsl" | "xslt" | "xsd" | "plist" => Some(xml),
        "css" => Some(css),
        "scss" | "sass" => Some(scss),
        "less" => Some(less),
        "vue" => Some(vue),
        "svelte" => Some(svelte),
        "astro" => Some(astro),
        "sql" => Some(sql),
        "graphql" | "gql" => Some(graphql),
        "php" | "phtml" => Some(php),
        "php_code" => Some(php_code),
        "jinja" | "jinja2" | "j2" | "njk" | "twig" => Some(jinja),
        "hbs" | "handlebars" | "mustache" => Some(hbs),
        "tmpl" | "gotmpl" | "gohtml" => Some(gotmpl),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
