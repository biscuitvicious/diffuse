//! Fixture serialization, repository detection, and golden tagging.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    process,
};

use serde::Serialize;

use diffuse::core::notes::MultiRepoNotesDB;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FixtureOutput {
    #[serde(skip_serializing)]
    pub diff: String,
    #[serde(skip_serializing)]
    pub new_content: HashMap<PathBuf, String>,
    #[serde(skip_serializing)]
    pub old_content: HashMap<PathBuf, String>,
    /// The revision (range) this fixture was harvested from, pinned to
    /// absolute short commit ids (`WORKTREE` records the working tree's
    /// `HEAD`). The diff and the old/new side contents travel as separate
    /// corpus files (`fixture/diff.patch`, `fixture/old/<path>`,
    /// `fixture/new/<path>`) — never inside the JSON.
    pub revision: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rev_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<MultiRepoNotesDB>,
}

/// Detects whether `repo_root` is the diffuse codebase using Cargo metadata /
/// manifests.
pub fn is_diffuse_repo(repo_root: &Path) -> bool {
    let manifest = repo_root.join("Cargo.toml");
    if !manifest.is_file() {
        return false;
    }
    // Fast path: inspect root or cli manifest directly
    if let Ok(content) = fs::read_to_string(&manifest)
        && (content.contains("diffuse-core") || content.contains("name = \"diffuse\""))
    {
        return true;
    }
    let cli_manifest = repo_root.join("crates/diffuse/Cargo.toml");
    if let Ok(content) = fs::read_to_string(&cli_manifest)
        && content.contains("name = \"diffuse\"")
    {
        return true;
    }
    // Fallback: query cargo metadata
    if let Ok(out) = process::Command::new("cargo")
        .arg("metadata")
        .arg("--format-version=1")
        .arg("--no-deps")
        .arg("--manifest-path")
        .arg(&manifest)
        .output()
        && out.status.success()
        && let Ok(val) = serde_json::from_slice::<serde_json::Value>(&out.stdout)
        && let Some(pkgs) = val["packages"].as_array()
    {
        return pkgs.iter().any(|p| p["name"] == "diffuse");
    }
    false
}

/// Detects whether `repo_root` is the `diffuse-lang` companion repository.
pub fn is_lang_repo(repo_root: &Path) -> bool {
    if !repo_root.join("calcus/SPEC.md").is_file() {
        return false;
    }
    fs::read_to_string(repo_root.join("calcus/spec/stages.yaml"))
        .is_ok_and(|content| content.lines().any(|line| line.trim() == "project: calcus"))
}

/// Controls how `harvest` derives a lightweight git tag name from `--output`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoTagMode {
    /// Disable automatic tagging (explicit `--tag` still uses `<basename>`).
    None,
    /// Tag using the output directory basename (`<name>`).
    Basename,
    /// Tag using `<project>/<name>` derived from `--output`'s parent and basename.
    ProjectQualified,
}

fn derive_output_tag(output: &Path, mode: AutoTagMode) -> Option<String> {
    let base = output
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())?;
    if mode == AutoTagMode::ProjectQualified
        && let Some(project) = output
            .parent()
            .and_then(Path::file_name)
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
    {
        return Some(format!("{project}/{base}"));
    }
    Some(base.to_string())
}

/// Resolves the golden fixture name for tagging: either explicit `--tag <NAME>`
/// or derived from `--output` according to `auto_tag_mode`.
pub fn resolve_golden_name(
    tag_arg: Option<&str>,
    output: Option<&Path>,
    auto_tag_mode: AutoTagMode,
) -> Result<Option<String>, String> {
    if let Some(tag_val) = tag_arg {
        if !tag_val.is_empty() {
            return Ok(Some(tag_val.to_string()));
        }
        let name = output
            .and_then(|p| derive_output_tag(p, auto_tag_mode))
            .ok_or_else(|| {
                "--tag requires a tag name or an --output directory path from which to derive one"
                    .to_string()
            })?;
        return Ok(Some(name));
    }
    if auto_tag_mode != AutoTagMode::None {
        return Ok(output.and_then(|p| derive_output_tag(p, auto_tag_mode)));
    }
    Ok(None)
}
