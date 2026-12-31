//! Large-hunk pairing regression tests: whole-file replacements built from
//! the golden render.txt (very long lines), exercising the narrow-band
//! corridor and parallel candidate scoring end to end through the pipeline.

use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

use crate::{PipelineOptions, pipeline::run_pipeline_full};

fn load_render_txt() -> Option<Vec<String>> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/golden/diffuse/pi-extension-rust-backend/expect/pager.render.dark.txt"
    );
    Some(
        fs::read_to_string(path)
            .ok()?
            .lines()
            .map(|l| l.to_string())
            .collect(),
    )
}

/// Pair a whole-file replacement of the first `num_lines` render.txt lines
/// (every third line perturbed palette-code style) and return the elapsed
/// pairing time.
fn pairing_time(num_lines: usize) -> Option<Duration> {
    let old_lines: Vec<String> = load_render_txt()?.into_iter().take(num_lines).collect();
    let n = old_lines.len();
    assert!(n > 0);
    let new_lines: Vec<String> = old_lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            if i % 3 == 0 {
                format!("{l}~")
            } else {
                l.clone()
            }
        })
        .collect();

    let mut diff = format!(
        "diff --git a/render.txt b/render.txt\n--- a/render.txt\n+++ b/render.txt\n@@ -1,{n} +1,{n} @@\n"
    );
    for l in &old_lines {
        diff.push('-');
        diff.push_str(l);
        diff.push('\n');
    }
    for l in &new_lines {
        diff.push('+');
        diff.push_str(l);
        diff.push('\n');
    }
    let mut new_content = HashMap::new();
    new_content.insert(PathBuf::from("render.txt"), new_lines.join("\n") + "\n");
    let mut old_content = HashMap::new();
    old_content.insert(PathBuf::from("render.txt"), old_lines.join("\n") + "\n");

    let t = Instant::now();
    let out = run_pipeline_full(
        &diff,
        Some(new_content),
        Some(old_content),
        PipelineOptions::default(),
    );
    let elapsed = t.elapsed();
    let rows: usize = out
        .files
        .iter()
        .flat_map(|f| &f.hunks)
        .map(|h| h.rows.len())
        .sum();
    eprintln!("paired {rows} rows in {elapsed:?}");
    assert!(!out.files.is_empty());
    Some(elapsed)
}

/// Scale a wall-clock latency budget for emulated runners (such as QEMU
/// user-mode or Wine via `DIFFUSE_TEST_TIMEOUT_SCALE`) or shared CI runners
/// (`CI` env var defaults to `3x`). Local runs and `scripts/check.sh` keep the
/// exact `1x` baseline reference scale.
fn scaled_latency_budget(base: Duration) -> Duration {
    let scale = std::env::var("DIFFUSE_TEST_TIMEOUT_SCALE")
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|&n| n >= 1)
        .unwrap_or_else(|| {
            if std::env::var_os("CI").is_some() {
                3
            } else {
                1
            }
        });
    base.saturating_mul(scale)
}

#[test]
fn test_big_replace_pairing_time() {
    // Gated: past the narrow-band threshold with realistic long lines.
    let Some(elapsed) = pairing_time(1100) else {
        return;
    };
    assert!(
        elapsed < scaled_latency_budget(Duration::from_secs(3)),
        "large-hunk pairing regressed (narrow band not engaging?): {elapsed:?}"
    );
}

/// Real-world-anchored stress coverage for the pairing corridor. Deliberate
/// exception to the unit (<0.5s) and binary (<1.5s) budgets: the full
/// 7174-line workload is the only fixture that exercises the narrow-band
/// corridor at production scale, and its ~0.6s dev cost guards directly
/// against minutes-scale pairing regressions.
#[test]
fn test_stress_full_replace_pairing_time() {
    let Some(elapsed) = pairing_time(7174) else {
        return;
    };
    assert!(
        elapsed < scaled_latency_budget(Duration::from_secs(10)),
        "full-workload pairing regressed: {elapsed:?}"
    );
}

fn wholesale_pairing_time(num_lines: usize) -> Option<Duration> {
    let old_lines: Vec<String> = load_render_txt()?.into_iter().take(num_lines).collect();
    let n = old_lines.len();
    assert!(n > 0);
    let new_lines: Vec<String> = old_lines.iter().map(|l| format!("{l}~")).collect();

    let mut diff = format!(
        "diff --git a/render.txt b/render.txt\n--- a/render.txt\n+++ b/render.txt\n@@ -1,{n} +1,{n} @@\n"
    );
    for l in &old_lines {
        diff.push('-');
        diff.push_str(l);
        diff.push('\n');
    }
    for l in &new_lines {
        diff.push('+');
        diff.push_str(l);
        diff.push('\n');
    }
    let mut new_content = HashMap::new();
    new_content.insert(PathBuf::from("render.txt"), new_lines.join("\n") + "\n");
    let mut old_content = HashMap::new();
    old_content.insert(PathBuf::from("render.txt"), old_lines.join("\n") + "\n");

    let t = Instant::now();
    let out = run_pipeline_full(
        &diff,
        Some(new_content),
        Some(old_content),
        PipelineOptions::default(),
    );
    let elapsed = t.elapsed();
    let rows: usize = out
        .files
        .iter()
        .flat_map(|f| &f.hunks)
        .map(|h| h.rows.len())
        .sum();
    eprintln!("wholesale paired {rows} rows in {elapsed:?}");
    assert!(!out.files.is_empty());
    Some(elapsed)
}

#[test]
fn test_wholesale_replace_pairing_time() {
    let Some(elapsed) = wholesale_pairing_time(1000) else {
        return;
    };
    // Single-tape borrowed evidence scoring + pre-tape compound gating brought
    // 1,000 long-line affix replacements down to ~150ms solo (from ~550ms
    // post-lattice and ~2.5s–3.2s before tape unification). Keep a 1.5s budget
    // so parallel workspace runs never flake while catching multi-tape
    // regressions immediately.
    assert!(
        elapsed < scaled_latency_budget(Duration::from_millis(1500)),
        "wholesale replacement pairing regressed: {elapsed:?}"
    );
}
