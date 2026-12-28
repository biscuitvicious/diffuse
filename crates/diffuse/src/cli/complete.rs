//! Dynamic shell completion for git revisions, branches, tags, and post-`--`
//! revision-scoped file pathspecs.
//!
//! Provides intelligent tab-completion for:
//! - Git revisions and commit ranges (`HEAD`, branches, tags, `main..feat`,
//!   `HEAD~1`), searching parent directories upward to find the repository
//!   root.
//! - Post-`--` file pathspecs scoped to the active revision range, prioritizing
//!   changed files before unchanged files that exist in the range's tree(s).

use std::{
    collections::{BTreeSet, HashSet},
    env,
    ffi::{OsStr, OsString},
    path::{Component, MAIN_SEPARATOR_STR, Path, PathBuf},
};

use clap::{CommandFactory as _, Parser as _};
use clap_complete::{
    CompleteEnv,
    engine::{ArgValueCompleter, CompletionCandidate, PathCompleter, ValueCompleter as _},
};
use diffuse::git::{GitCompare, Repository, RevisionCandidate, RevisionKind};
use diffuse_git::path::{BString, bstr_to_path_buf, canonicalize_path};

use crate::cli::args::{Args, SubCommand};

/// Context extracted from command-line arguments preceding `--` during dynamic
/// shell completion.
#[derive(Debug, Clone)]
struct PathspecCompleteContext {
    cwd: PathBuf,
    git_revs: Vec<OsString>,
    staged: bool,
    already_present: HashSet<PathBuf>,
    use_fs_fallback: bool,
}

/// Entry point invoked at the start of `main()` to handle `COMPLETE=<shell>`
/// dynamic completion requests.
///
/// Works around `clap_complete 4.6.11`'s handling of `last = true` after `--`
/// (which otherwise keeps offering subcommands and the first positional
/// `git_revs`): whenever `--` appears before the word being completed, this
/// routes completion directly to [`complete_revision_pathspecs`] while still
/// letting `CompleteEnv` handle every supported shell's wire format.
pub fn handle_dynamic_completion() {
    let Some(complete_var) = env::var_os("COMPLETE") else {
        return;
    };
    if complete_var.is_empty() || complete_var == "0" {
        return;
    }

    let raw_args: Vec<OsString> = env::args_os().collect();
    let current_dir = env::current_dir().ok();
    let escape_index = raw_args
        .iter()
        .skip(1)
        .position(|a| a == "--")
        .map(|i| i + 2);

    if let Some(words_start) = escape_index
        && words_start < raw_args.len()
    {
        let words = &raw_args[words_start..];
        let target_idx = env::var("_CLAP_COMPLETE_INDEX")
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or_else(|| words.len().saturating_sub(1));
        let search_end = target_idx.min(words.len());

        if let Some(dd_rel) = words[1..search_end].iter().position(|w| w == "--") {
            let dd_idx = 1 + dd_rel;
            let ctx = build_pathspec_context(
                &words[..dd_idx],
                &words[dd_idx + 1..search_end],
                current_dir.as_deref(),
            );

            // Rewrite pre-`--` tokens to benign placeholders of identical
            // count so `_CLAP_COMPLETE_INDEX` still points to the exact word
            // being completed and clap_complete dispatches straight into our
            // single `pathspec` completer across every shell.
            let mut rewritten = Vec::with_capacity(raw_args.len());
            rewritten.extend_from_slice(&raw_args[..words_start]);
            rewritten.push(words[0].clone());
            for _ in 1..dd_idx {
                rewritten.push(OsString::from("_"));
            }
            rewritten.push(OsString::from("--"));
            rewritten.extend_from_slice(&words[dd_idx + 1..]);

            let factory = move || {
                let ctx = ctx.clone();
                clap::Command::new("diffuse").arg(
                    clap::Arg::new("pathspec")
                        .num_args(0..)
                        .allow_hyphen_values(true)
                        .add(ArgValueCompleter::new(move |current: &OsStr| {
                            complete_revision_pathspecs(current, &ctx)
                        })),
                )
            };

            if CompleteEnv::with_factory(factory)
                .try_complete(rewritten, current_dir.as_deref())
                .unwrap_or_else(|e| e.exit())
            {
                std::process::exit(0);
            }
            return;
        }
    }

    CompleteEnv::with_factory(Args::command).complete();
}

/// Canonicalize a relative path's components (stripping `.` and duplicate
/// separators via [`Path::components`]) into an OS-native [`PathBuf`].
fn canonical_rel_path(path: &Path) -> PathBuf {
    path.components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect()
}

/// Split an in-progress CLI path token at its last OS path separator,
/// preserving the user's typed directory prefix byte-for-byte alongside the
/// canonical directory [`PathBuf`] for matching and the trailing leaf prefix.
fn split_typed_dir_and_leaf(current: &OsStr) -> (OsString, PathBuf, &OsStr) {
    let bytes = current.as_encoded_bytes();
    let Some(pos) = bytes
        .iter()
        .rposition(|&b| b.is_ascii() && std::path::is_separator(char::from(b)))
    else {
        return (OsString::new(), PathBuf::new(), current);
    };
    let (before_sep, leaf) = diffuse::core::parse::os_str_split_at_ascii_byte(current, pos);
    let mut sep_buf = [0u8; 4];
    let sep_str = char::from(bytes[pos]).encode_utf8(&mut sep_buf);
    let mut typed_prefix = OsString::from(before_sep);
    typed_prefix.push(sep_str);
    let dir_path = canonical_rel_path(Path::new(&typed_prefix));
    (typed_prefix, dir_path, leaf)
}

fn build_pathspec_context(
    pre_double_dash: &[OsString],
    already_given: &[OsString],
    current_dir: Option<&Path>,
) -> PathspecCompleteContext {
    let base_cwd = current_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));

    let already_present: HashSet<PathBuf> = already_given
        .iter()
        .map(|s| canonical_rel_path(Path::new(s)))
        .collect();

    if let Ok(parsed) = Args::try_parse_from(pre_double_dash) {
        let mut cwd = base_cwd;
        for dir in &parsed.directory {
            cwd = cwd.join(dir);
        }
        let (git_revs, use_fs_fallback) = match parsed.command {
            None => (parsed.revision.git_revs, parsed.diff.is_some()),
            Some(SubCommand::Review { revision }) => (revision.git_revs, parsed.diff.is_some()),
            Some(SubCommand::Parse { .. } | SubCommand::Notes(_) | SubCommand::Prune(_)) => {
                (Vec::new(), true)
            }
        };
        return PathspecCompleteContext {
            cwd,
            git_revs,
            staged: parsed.staged,
            already_present,
            use_fs_fallback,
        };
    }

    PathspecCompleteContext {
        cwd: base_cwd,
        git_revs: Vec::new(),
        staged: false,
        already_present,
        use_fs_fallback: false,
    }
}

/// Complete post-`--` file pathspecs for the active git revision range or
/// working tree, prioritizing files changed in the target before unchanged
/// files that exist in the target's tree(s).
fn complete_revision_pathspecs(
    current: &OsStr,
    ctx: &PathspecCompleteContext,
) -> Vec<CompletionCandidate> {
    if ctx.use_fs_fallback {
        return PathCompleter::any().complete(current);
    }

    let Some(repo) = find_git_repository(&ctx.cwd) else {
        return PathCompleter::any().complete(current);
    };
    let repo_root = repo.work_dir().unwrap_or_else(|| repo.git_dir());
    let rev_strings: Vec<String> = ctx
        .git_revs
        .iter()
        .map(|r| r.to_string_lossy().into_owned())
        .collect();
    let compare = GitCompare::resolve(&repo, &rev_strings, ctx.staged);
    let Ok(candidates) = repo.pathspec_candidates(&compare) else {
        return PathCompleter::any().complete(current);
    };

    let canon_root = canonicalize_path(repo_root);
    let canon_cwd = canonicalize_path(&ctx.cwd);
    let cwd_rel: PathBuf = canon_cwd
        .strip_prefix(&canon_root)
        .map(canonical_rel_path)
        .unwrap_or_default();

    collect_level_candidates(
        &candidates.changed,
        &candidates.unchanged,
        &cwd_rel,
        current,
        &ctx.already_present,
    )
}

fn collect_level_candidates(
    changed: &[BString],
    unchanged: &[BString],
    cwd_rel: &Path,
    current: &OsStr,
    already_present: &HashSet<PathBuf>,
) -> Vec<CompletionCandidate> {
    let (typed_prefix, dir_path, partial_leaf) = split_typed_dir_and_leaf(current);

    let changed_entries =
        project_level_entries(changed, cwd_rel, &dir_path, partial_leaf, already_present);
    let unchanged_entries =
        project_level_entries(unchanged, cwd_rel, &dir_path, partial_leaf, already_present);

    let format_candidate = |entry_name: &OsStr, is_dir: bool, help_label: &'static str| {
        let mut value = Path::new(&typed_prefix).join(entry_name).into_os_string();
        if is_dir {
            value.push(MAIN_SEPARATOR_STR);
        }
        CompletionCandidate::new(value).help(Some(help_label.into()))
    };

    let mut out = Vec::with_capacity(changed_entries.len() + unchanged_entries.len());
    for (entry_name, is_dir) in &changed_entries {
        out.push(format_candidate(entry_name, *is_dir, "changed"));
    }
    for key @ (entry_name, is_dir) in &unchanged_entries {
        if !changed_entries.contains(key) {
            out.push(format_candidate(entry_name, *is_dir, "unchanged"));
        }
    }
    out
}

fn project_level_entries(
    paths: &[BString],
    cwd_rel: &Path,
    dir_path: &Path,
    partial_leaf: &OsStr,
    already_present: &HashSet<PathBuf>,
) -> BTreeSet<(OsString, bool)> {
    let leaf_bytes = partial_leaf.as_encoded_bytes();
    let mut entries = BTreeSet::new();
    for repo_path in paths {
        let candidate = canonical_rel_path(&bstr_to_path_buf(repo_path.as_ref()));
        let rel: &Path = if cwd_rel.as_os_str().is_empty() {
            &candidate
        } else {
            let Ok(stripped) = candidate.strip_prefix(cwd_rel) else {
                continue;
            };
            stripped
        };
        if already_present.contains(rel) {
            continue;
        }
        let rest: &Path = if dir_path.as_os_str().is_empty() {
            rel
        } else {
            let Ok(stripped) = rel.strip_prefix(dir_path) else {
                continue;
            };
            stripped
        };
        let mut rest_comps = rest.components();
        let Some(Component::Normal(entry_name)) = rest_comps.next() else {
            continue;
        };
        if !entry_name.as_encoded_bytes().starts_with(leaf_bytes) {
            continue;
        }
        let is_dir = rest_comps.next().is_some();
        entries.insert((entry_name.to_os_string(), is_dir));
    }
    entries
}

/// Locate the git repository root by walking parent directories upward from
/// `start`.
#[must_use]
pub fn find_git_repository(start: &Path) -> Option<Repository> {
    for dir in start.ancestors() {
        let dot_git = dir.join(".git");
        if dot_git.exists()
            && let Ok(repo) = Repository::open(dir)
        {
            return Some(repo);
        }
    }
    Repository::discover(start).ok()
}

/// Dynamic completer function for git revision arguments.
///
/// Handles:
/// - Direct branch, tag, and HEAD completion (e.g. `mai` -> `main`)
/// - Two-dot commit ranges (e.g. `main..fe` -> `main..feat`)
/// - Three-dot commit ranges (e.g. `main...fe` -> `main...feat`)
/// - Relative revisions (e.g. `HEAD~` -> `HEAD~1`)
#[must_use]
pub fn complete_git_revision(current: &OsStr) -> Vec<CompletionCandidate> {
    let Some(current_str) = current.to_str() else {
        return Vec::new();
    };
    let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));

    let Some(repo) = find_git_repository(&cwd) else {
        return Vec::new();
    };

    let raw_candidates = repo.revision_candidates();

    // Handle range syntax: `lhs..rhs` or `lhs...rhs`
    if let Some((lhs, rhs)) = current_str.split_once("...") {
        let prefix = format!("{lhs}...");
        return filter_and_format_candidates(&raw_candidates, rhs, Some(&prefix));
    }
    if let Some((lhs, rhs)) = current_str.split_once("..") {
        let prefix = format!("{lhs}..");
        return filter_and_format_candidates(&raw_candidates, rhs, Some(&prefix));
    }

    // Relative parent notation helpers: `HEAD~` or `HEAD^`
    if current_str.starts_with("HEAD~") {
        return (1..=5)
            .map(|n| {
                let val = format!("HEAD~{n}");
                CompletionCandidate::new(val).help(Some(RevisionKind::Special.as_str().into()))
            })
            .collect();
    }
    if current_str.starts_with("HEAD^") {
        return (1..=3)
            .map(|n| {
                let val = format!("HEAD^{n}");
                CompletionCandidate::new(val).help(Some(RevisionKind::Special.as_str().into()))
            })
            .collect();
    }

    filter_and_format_candidates(&raw_candidates, current_str, None)
}

fn filter_and_format_candidates(
    candidates: &[RevisionCandidate],
    query: &str,
    range_prefix: Option<&str>,
) -> Vec<CompletionCandidate> {
    candidates
        .iter()
        .filter(|c| c.name.starts_with(query))
        .map(|c| {
            let full_val = match range_prefix {
                Some(p) => format!("{p}{}", c.name),
                None => c.name.clone(),
            };
            CompletionCandidate::new(full_val).help(Some(c.kind.as_str().into()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn test_find_git_repository_parent_walk() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let deep_sub = root.join("a/b/c/d");
        fs::create_dir_all(&deep_sub).unwrap();

        // Not a repo yet
        assert!(find_git_repository(&deep_sub).is_none());

        // Create git repo at root
        let _ = diffuse_git::testing::init_repo(root).unwrap();

        // Discovers repo from deep child
        let repo = find_git_repository(&deep_sub).expect("must discover repo from deep subpath");
        assert_eq!(repo.work_dir(), Some(root));
    }

    #[test]
    fn test_complete_git_revision_ranges_and_relative() {
        let candidates = vec![
            RevisionCandidate {
                name: "main".to_string(),
                kind: RevisionKind::LocalBranch,
            },
            RevisionCandidate {
                name: "feature-1".to_string(),
                kind: RevisionKind::LocalBranch,
            },
            RevisionCandidate {
                name: "origin/main".to_string(),
                kind: RevisionKind::RemoteBranch,
            },
            RevisionCandidate {
                name: "v1.0.0".to_string(),
                kind: RevisionKind::Tag,
            },
        ];

        // Direct matching
        let res = filter_and_format_candidates(&candidates, "fea", None);
        assert_eq!(res.len(), 1);

        // Two-dot range
        let res_range = filter_and_format_candidates(&candidates, "fea", Some("main.."));
        assert_eq!(res_range.len(), 1);

        // Three-dot range
        let res_three = filter_and_format_candidates(&candidates, "v", Some("origin/main..."));
        assert_eq!(res_three.len(), 1);
    }

    #[test]
    fn test_collect_level_candidates_handles_levels_dot_slash_and_dedup() {
        let changed = vec![
            BString::from("crates/tui/src/lib.rs"),
            BString::from("src/alpha.rs"),
            BString::from("src/beta.rs"),
        ];
        let unchanged = vec![
            BString::from("Cargo.toml"),
            BString::from("crates/core/src/lib.rs"),
            BString::from("docs/guide.md"),
            BString::from("src/gamma.rs"),
        ];

        let vals = |items: Vec<CompletionCandidate>| -> Vec<OsString> {
            items
                .into_iter()
                .map(|c| c.get_value().to_os_string())
                .collect()
        };

        // Root level: changed dirs first, deduplicated across
        // changed/unchanged, using the OS standard separator for dirs.
        let empty = HashSet::new();
        assert_eq!(
            vals(collect_level_candidates(
                &changed,
                &unchanged,
                Path::new(""),
                OsStr::new(""),
                &empty
            )),
            vec![
                OsString::from(format!("crates{MAIN_SEPARATOR_STR}")),
                OsString::from(format!("src{MAIN_SEPARATOR_STR}")),
                OsString::from("Cargo.toml"),
                OsString::from(format!("docs{MAIN_SEPARATOR_STR}")),
            ]
        );

        // One level inside `./crates/` preserves the user's exact typed prefix.
        assert_eq!(
            vals(collect_level_candidates(
                &changed,
                &unchanged,
                Path::new(""),
                OsStr::new("./crates/"),
                &empty
            )),
            vec![
                OsString::from(format!("./crates/tui{MAIN_SEPARATOR_STR}")),
                OsString::from(format!("./crates/core{MAIN_SEPARATOR_STR}")),
            ]
        );

        // Redundant separators in the user's typed prefix (`crates//t`) are
        // preserved verbatim so shells never drop the completion.
        assert_eq!(
            vals(collect_level_candidates(
                &changed,
                &unchanged,
                Path::new(""),
                OsStr::new("crates//t"),
                &empty
            )),
            vec![OsString::from(format!("crates//tui{MAIN_SEPARATOR_STR}"))]
        );

        // Subdirectory CWD with already-entered file skipped and prefix match.
        let mut already = HashSet::new();
        already.insert(PathBuf::from("alpha.rs"));
        assert_eq!(
            vals(collect_level_candidates(
                &changed,
                &unchanged,
                Path::new("src"),
                OsStr::new("./b"),
                &already
            )),
            vec![OsString::from("./beta.rs")]
        );

        // Windows backslash typed prefixes (`.\crates\t`, `.\b`) preserve `\`
        // verbatim and append `\` via `MAIN_SEPARATOR_STR`.
        #[cfg(windows)]
        {
            assert_eq!(
                vals(collect_level_candidates(
                    &changed,
                    &unchanged,
                    Path::new(""),
                    OsStr::new(r".\crates\t"),
                    &empty
                )),
                vec![OsString::from(r".\crates\tui\")]
            );
            assert_eq!(
                vals(collect_level_candidates(
                    &changed,
                    &unchanged,
                    Path::new("src"),
                    OsStr::new(r".\b"),
                    &already
                )),
                vec![OsString::from(r".\beta.rs")]
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn test_collect_level_candidates_preserves_non_utf8_os_strings() {
        use std::os::unix::ffi::OsStrExt;

        let changed = vec![BString::from(&b"dir_\xff/file_\xfe.txt"[..])];
        let empty = HashSet::new();

        // Top-level directory completion preserves raw `\xff` byte.
        let top = collect_level_candidates(
            &changed,
            &[],
            Path::new(""),
            OsStr::from_bytes(b"dir_"),
            &empty,
        );
        assert_eq!(top.len(), 1);
        assert_eq!(top[0].get_value(), OsStr::from_bytes(b"dir_\xff/"));

        // Nested file completion preserves both `\xff` and `\xfe` bytes with
        // `./` prefix intact.
        let nested = collect_level_candidates(
            &changed,
            &[],
            Path::new(""),
            OsStr::from_bytes(b"./dir_\xff/"),
            &empty,
        );
        assert_eq!(nested.len(), 1);
        assert_eq!(
            nested[0].get_value(),
            OsStr::from_bytes(b"./dir_\xff/file_\xfe.txt")
        );
    }

    #[test]
    fn test_build_pathspec_context_handles_flags_and_subcommands() {
        let dir = Path::new("/tmp");
        let review_ctx = build_pathspec_context(
            &[
                OsString::from("diffuse"),
                OsString::from("-C"),
                OsString::from("repo"),
                OsString::from("--staged"),
                OsString::from("review"),
                OsString::from("main..work"),
            ],
            &[OsString::from("./src/a.rs")],
            Some(dir),
        );
        assert_eq!(review_ctx.cwd, PathBuf::from("/tmp/repo"));
        assert_eq!(review_ctx.git_revs, vec![OsString::from("main..work")]);
        assert!(review_ctx.staged);
        assert!(!review_ctx.use_fs_fallback);
        assert!(
            review_ctx
                .already_present
                .contains(&Path::new("src").join("a.rs"))
        );

        let diff_ctx = build_pathspec_context(
            &[
                OsString::from("diffuse"),
                OsString::from("--diff"),
                OsString::from("foo.patch"),
            ],
            &[],
            Some(dir),
        );
        assert!(diff_ctx.use_fs_fallback);
    }
}
