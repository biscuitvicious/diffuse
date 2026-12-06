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
    path::{Path, PathBuf},
};

use clap::{CommandFactory as _, Parser as _};
use clap_complete::{
    CompleteEnv,
    engine::{ArgValueCompleter, CompletionCandidate, PathCompleter, ValueCompleter as _},
};
use diffuse::{
    core::{Repo, ReviewTarget},
    git::{Repository, RevisionCandidate, RevisionKind},
};

use crate::cli::args::{Args, SubCommand};

/// Context extracted from command-line arguments preceding `--` during dynamic
/// shell completion.
#[derive(Debug, Clone)]
struct PathspecCompleteContext {
    cwd: PathBuf,
    git_revs: Vec<String>,
    staged: bool,
    already_present: HashSet<String>,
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

fn build_pathspec_context(
    pre_double_dash: &[OsString],
    already_given: &[OsString],
    current_dir: Option<&Path>,
) -> PathspecCompleteContext {
    let base_cwd = current_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));

    let already_present: HashSet<String> = already_given
        .iter()
        .map(|s| normalize_path_token(&s.to_string_lossy()))
        .collect();

    if let Ok(parsed) = Args::try_parse_from(pre_double_dash) {
        let mut cwd = base_cwd;
        for dir in &parsed.directory {
            cwd = cwd.join(dir);
        }
        let (git_revs, use_fs_fallback) = match parsed.command {
            None => (parsed.revision.git_revs, parsed.diff.is_some()),
            Some(SubCommand::Review { revision }) => (revision.git_revs, parsed.diff.is_some()),
            Some(SubCommand::Parse { .. } | SubCommand::Notes(_)) => (Vec::new(), true),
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

fn normalize_path_token(raw: &str) -> String {
    raw.strip_prefix("./").unwrap_or(raw).replace('\\', "/")
}

fn compute_cwd_rel_prefix(repo_root: &Path, cwd: &Path) -> Option<String> {
    let canon_root = repo_root
        .canonicalize()
        .unwrap_or_else(|_| repo_root.to_path_buf());
    let canon_cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
    let rel = canon_cwd.strip_prefix(&canon_root).ok()?;
    let rel_str = rel.to_string_lossy().replace('\\', "/");
    if rel_str.is_empty() {
        Some(String::new())
    } else {
        Some(format!("{}/", rel_str.trim_end_matches('/')))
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
    let target = ReviewTarget::from_parts(
        Repo::from_root(repo_root),
        ctx.git_revs.clone(),
        Vec::new(),
        ctx.staged,
    );
    let Ok(candidates) = repo.pathspec_candidates(&target) else {
        return PathCompleter::any().complete(current);
    };

    let cwd_prefix = compute_cwd_rel_prefix(repo_root, &ctx.cwd).unwrap_or_default();
    let current_str = current.to_string_lossy();
    let has_dot_slash = current_str.starts_with("./");
    let query = normalize_path_token(&current_str);

    collect_level_candidates(
        &candidates.changed,
        &candidates.unchanged,
        &cwd_prefix,
        &query,
        has_dot_slash,
        &ctx.already_present,
    )
}

fn collect_level_candidates(
    changed: &[String],
    unchanged: &[String],
    cwd_prefix: &str,
    query: &str,
    has_dot_slash: bool,
    already_present: &HashSet<String>,
) -> Vec<CompletionCandidate> {
    let dir_prefix = match query.rfind('/') {
        Some(pos) => &query[..=pos],
        None => "",
    };

    let changed_entries =
        project_level_entries(changed, cwd_prefix, query, dir_prefix, already_present);
    let unchanged_entries =
        project_level_entries(unchanged, cwd_prefix, query, dir_prefix, already_present);

    let format_candidate = |entry: &str, help_label: &'static str| {
        let value = if has_dot_slash {
            format!("./{entry}")
        } else {
            entry.to_string()
        };
        CompletionCandidate::new(value).help(Some(help_label.into()))
    };

    let mut out = Vec::with_capacity(changed_entries.len() + unchanged_entries.len());
    for entry in &changed_entries {
        out.push(format_candidate(entry, "changed"));
    }
    for entry in &unchanged_entries {
        if !changed_entries.contains(entry) {
            out.push(format_candidate(entry, "unchanged"));
        }
    }
    out
}

fn project_level_entries(
    paths: &[String],
    cwd_prefix: &str,
    query: &str,
    dir_prefix: &str,
    already_present: &HashSet<String>,
) -> BTreeSet<String> {
    let mut entries = BTreeSet::new();
    for repo_path in paths {
        let rel = if cwd_prefix.is_empty() {
            repo_path.as_str()
        } else {
            let Some(stripped) = repo_path.strip_prefix(cwd_prefix) else {
                continue;
            };
            stripped
        };
        if already_present.contains(rel) || !rel.starts_with(query) {
            continue;
        }
        let rest = &rel[dir_prefix.len()..];
        let entry = match rest.find('/') {
            Some(slash) => format!("{dir_prefix}{}/", &rest[..slash]),
            None => rel.to_string(),
        };
        entries.insert(entry);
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
    let current_str = current.to_string_lossy();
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

    filter_and_format_candidates(&raw_candidates, &current_str, None)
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
            "crates/tui/src/lib.rs".to_string(),
            "src/alpha.rs".to_string(),
            "src/beta.rs".to_string(),
        ];
        let unchanged = vec![
            "Cargo.toml".to_string(),
            "crates/core/src/lib.rs".to_string(),
            "docs/guide.md".to_string(),
            "src/gamma.rs".to_string(),
        ];

        let vals = |items: Vec<CompletionCandidate>| -> Vec<String> {
            items
                .into_iter()
                .map(|c| c.get_value().to_string_lossy().into_owned())
                .collect()
        };

        // Root level: changed dirs first, deduplicated across
        // changed/unchanged.
        let empty = HashSet::new();
        assert_eq!(
            vals(collect_level_candidates(
                &changed, &unchanged, "", "", false, &empty
            )),
            vec!["crates/", "src/", "Cargo.toml", "docs/"]
        );

        // One level inside `crates/` with `./` preserved.
        assert_eq!(
            vals(collect_level_candidates(
                &changed, &unchanged, "", "crates/", true, &empty
            )),
            vec!["./crates/tui/", "./crates/core/"]
        );

        // Subdirectory CWD with already-entered file skipped and prefix match.
        let mut already = HashSet::new();
        already.insert("alpha.rs".to_string());
        assert_eq!(
            vals(collect_level_candidates(
                &changed, &unchanged, "src/", "b", true, &already
            )),
            vec!["./beta.rs"]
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
        assert_eq!(review_ctx.git_revs, vec!["main..work"]);
        assert!(review_ctx.staged);
        assert!(!review_ctx.use_fs_fallback);
        assert!(review_ctx.already_present.contains("src/a.rs"));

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
