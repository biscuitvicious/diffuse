//! The golden acceptance — TWO legs over the frozen corpus
//! (`tests/golden/diffuse/pi-extension-rust-backend/expect/wire.jsonl`), both walking the wire-contract
//! output (PLAN.md §2) and asserting its invariants:
//!
//!   1. **lib leg** — embed the engine, run the full pipeline directly.
//!   2. **bin leg** — spawn the built `diffuse` binary, feed it the same input,
//!      decode its token-stream JSON, run the SAME walk.
//!
//! Both legs must match byte-for-byte — the bin leg pins the wire contract
//! to the engine (a schema change breaks the bin leg even if the engine's
//! semantics are unchanged).
//!
//! The walk asserts the contract is self-consistent over the real corpus:
//! the row-kind/line-number rules, the spans in bounds, the runs
//! concatenating to the display text, the header counts matching a walk of
//! the rows (incl. the mods' absorbed tails), and the two legs'
//! byte-identical canonical JSON.
//!
//! The RENDERED golden (the TUI's colored scrolldown) is walked by the
//! extension's `test/golden.test.ts` — it needs the renderer, which stays
//! in TS. This test proves the engine + the contract; the extension proves
//! the render; they meet at Phase 4's equivalence gate
//! (`REVIEW_BACKEND=rust` renders the byte-identical golden).

use std::{
    collections::HashMap,
    env,
    fs::{self},
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, LazyLock, Mutex, Once, OnceLock},
    thread,
    time::Instant,
};

use serde::{Deserialize, Serialize};

use diffuse::{
    core::{
        apply::apply_hunk_rows,
        lcs::char_len,
        merge::{RunKind, display_text_with_profile, is_wholesale_mod},
        parse::{Row, RowKind},
        pipeline::{PipelineOptions, process_single_diff_file},
        wire::{MovSide, OutputFile, OutputRow, PipelineOutput},
    },
    render::{
        Badge, DiffuseTheme, GutterSide, default_theme, encode_sgr, notes::DEFAULT_CALLOUT_WIDTH,
        raw_matches_encoded_sgr, render_file_diff_with_all_options, render_pipeline_output,
        render_pipeline_output_projected, render_pipeline_output_with_all_options,
        render_pipeline_output_with_options, render_raw_pipeline_output,
    },
    syntax::{
        profile::LangProfile,
        registry::{lang_profile, lang_profile_for_path},
    },
    tui::AppState,
};

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Fixture {
    diff: Arc<String>,
    new_content: HashMap<PathBuf, Arc<String>>,
    /// The OLD file contents, harvested alongside the diff (the apply-oracle
    /// (PLAN.md §4 Phase 6) uses it to prove `apply(diff, old) == new`
    /// mechanically — the diff is a semantic program, not just a render).
    old_content: HashMap<PathBuf, Arc<String>>,
    #[serde(skip)]
    notes_file: Option<PathBuf>,
    #[serde(skip)]
    notes_db: Option<diffuse::core::notes::NotesDB>,
    #[serde(skip)]
    repo_key: Option<String>,
    #[serde(skip)]
    rev_key: Option<String>,
}

fn golden_dir() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/golden"))
}

/// The language profile a file's rows were built with — mirrors
/// `pipeline::process_single_diff_file` (notes render as markdown; anything
/// else keys off file-pattern rules and path extension).
fn row_lang_profile(f: &OutputFile) -> Option<&'static LangProfile> {
    if f.status == "note" {
        lang_profile("md")
    } else {
        lang_profile_for_path(&f.path)
    }
}

fn is_golden_initialized_at(path: &Path) -> bool {
    path.join("diffuse/pi-extension-rust-backend")
        .join("meta.json")
        .is_file()
}

fn is_golden_initialized() -> bool {
    is_golden_initialized_at(&golden_dir())
}

fn write_file_plain(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, data)?;
    Ok(())
}

static FIXTURE_CACHE: LazyLock<Mutex<HashMap<String, Arc<Fixture>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Provenance only: the file set is derived from `fixture/diff.patch`
/// itself (new side keyed by `path`, old side by `old_path`), never listed
/// here — a manifest would be derived data drifting against the diff.
#[derive(Deserialize, Serialize)]
struct CorpusMeta {
    #[serde(default)]
    revision: String,
    #[serde(default)]
    repo_key: Option<String>,
    #[serde(default)]
    rev_key: Option<String>,
}

/// Snapshot keys derived from the parsed diff: `(new_key, old_key)`. The
/// new side is keyed by the diff's new path, the old side by the rename
/// source when present — exactly how the harvester keys its content maps.
fn fixture_snapshot_keys(diff: &str, name: &str) -> Vec<(PathBuf, PathBuf)> {
    diffuse::core::parse::parse_diff(diff)
        .unwrap_or_else(|e| panic!("failed parsing fixture/diff.patch for {name}: {e}"))
        .into_iter()
        .map(|f| {
            let old_key = f.old_path.unwrap_or_else(|| f.path.clone());
            (f.path, old_key)
        })
        .collect()
}

/// Every file under `fixture/old` and `fixture/new` must be named by the
/// diff — a stray snapshot would otherwise load silently into nothing.
fn assert_no_stray_snapshots(
    name: &str,
    keys: &[(PathBuf, PathBuf)],
    old_dir: &Path,
    new_dir: &Path,
) {
    use std::collections::HashSet;
    let expected_old: HashSet<&Path> = keys.iter().map(|(_, o)| o.as_path()).collect();
    let expected_new: HashSet<&Path> = keys.iter().map(|(n, _)| n.as_path()).collect();
    for (dir, expected, side) in [
        (old_dir, &expected_old, "old"),
        (new_dir, &expected_new, "new"),
    ]
    .into_iter()
    {
        if !dir.is_dir() {
            continue;
        }
        let mut stack = vec![dir.to_path_buf()];
        while let Some(current) = stack.pop() {
            let entries = fs::read_dir(&current)
                .unwrap_or_else(|e| panic!("failed listing {} for {name}: {e}", current.display()));
            for entry in entries {
                let entry =
                    entry.unwrap_or_else(|e| panic!("failed reading dir entry for {name}: {e}"));
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if let Ok(rel) = path.strip_prefix(dir) {
                    assert!(
                        expected.contains(rel),
                        "[{name}] stray fixture/{side} snapshot {rel:?} is not named by the diff"
                    );
                }
            }
        }
    }
}

fn load_fixture(name: &str) -> Arc<Fixture> {
    {
        let cache = FIXTURE_CACHE.lock().unwrap();
        if let Some(f) = cache.get(name) {
            return Arc::clone(f);
        }
    }
    let corpus_dir = golden_dir().join(name);
    let fixture_dir = corpus_dir.join("fixture");
    let patch_path = fixture_dir.join("diff.patch");
    let diff = fs::read_to_string(&patch_path)
        .unwrap_or_else(|e| panic!("failed reading fixture/diff.patch for {name}: {e}"));
    let meta_path = corpus_dir.join("meta.json");
    let meta_raw = fs::read_to_string(&meta_path)
        .unwrap_or_else(|e| panic!("failed reading meta.json for {name}: {e}"));
    let meta: CorpusMeta = serde_json::from_str(&meta_raw)
        .unwrap_or_else(|e| panic!("failed parsing meta.json for {name}: {e}"));
    let mut new_content = HashMap::new();
    let mut old_content = HashMap::new();
    let old_dir = fixture_dir.join("old");
    let new_dir = fixture_dir.join("new");

    // The file set comes from the diff itself: the new side is keyed by
    // the diff's new path, the old side by the rename source when present.
    let keys = fixture_snapshot_keys(&diff, name);
    assert_no_stray_snapshots(name, &keys, &old_dir, &new_dir);

    use rayon::prelude::*;
    let loaded: Vec<(PathBuf, PathBuf, Option<String>, Option<String>)> = keys
        .into_par_iter()
        .map(|(new_key, old_key)| {
            let new_disk = new_dir.join(&new_key);
            let new_str = if new_disk.is_file() {
                Some(
                    fs::read_to_string(&new_disk)
                        .unwrap_or_else(|e| panic!("failed reading {}: {e}", new_disk.display())),
                )
            } else {
                None
            };
            let old_disk = old_dir.join(&old_key);
            let old_str = if old_disk.is_file() {
                Some(
                    fs::read_to_string(&old_disk)
                        .unwrap_or_else(|e| panic!("failed reading {}: {e}", old_disk.display())),
                )
            } else {
                None
            };
            (new_key, old_key, new_str, old_str)
        })
        .collect();

    for (new_key, old_key, new_str, old_str) in &loaded {
        if let Some(new_c) = new_str {
            new_content.insert(new_key.clone(), Arc::new(new_c.clone()));
        }
        if let Some(old_c) = old_str {
            old_content.insert(old_key.clone(), Arc::new(old_c.clone()));
        }
    }

    let notes_json_path = fixture_dir.join("notes.json");
    let (notes_file, notes_db, repo_key, rev_key) = if notes_json_path.is_file() {
        let rk = meta
            .repo_key
            .clone()
            .unwrap_or_else(|| "diffuse".to_string());
        let db = diffuse::core::notes::NotesDB::load(
            &notes_json_path,
            diffuse::core::notes::NotesStorageFormat::RepoKey,
            Some(&rk),
        );
        let rvk = meta.rev_key.clone().or_else(|| {
            meta.revision
                .split_once("..")
                .map(|(b, _)| b.trim().to_string())
                .filter(|s| !s.is_empty())
        });
        (Some(notes_json_path), Some(db), Some(rk), rvk)
    } else {
        (None, None, None, None)
    };

    let f = Fixture {
        diff: Arc::new(diff),
        new_content,
        old_content,
        notes_file,
        notes_db,
        repo_key,
        rev_key,
    };
    let arc = Arc::new(f);
    let mut cache = FIXTURE_CACHE.lock().unwrap();
    cache.insert(name.to_string(), Arc::clone(&arc));
    arc
}

/// The fixture's on-disk sparse trees, passed straight to the binary legs
/// via `--old-dir`/`--new-dir` — no hydration copy: `fixture/old` and
/// `fixture/new` already mirror the workspace-relative paths.
fn fixture_old_dir(name: &str) -> Option<PathBuf> {
    let dir = golden_dir().join(name).join("fixture").join("old");
    dir.is_dir().then_some(dir)
}

fn fixture_new_dir(name: &str) -> Option<PathBuf> {
    let dir = golden_dir().join(name).join("fixture").join("new");
    dir.is_dir().then_some(dir)
}

fn expected_pager_render_path(name: &str, flavor: &str) -> PathBuf {
    golden_dir()
        .join(name)
        .join("expect")
        .join(format!("pager.render.{flavor}.txt"))
}

fn expected_tui_render_path(name: &str, screen: &str, dim: &str, flavor: &str) -> PathBuf {
    golden_dir()
        .join(name)
        .join("expect")
        .join(format!("tui.{screen}.{dim}.render.{flavor}.txt"))
}

fn expected_markdown_path(name: &str) -> PathBuf {
    golden_dir().join(name).join("expect").join("markdown.md")
}

fn expected_structure_path(name: &str) -> PathBuf {
    golden_dir().join(name).join("expect").join("structure.txt")
}

fn read_expected_bytes(path: &Path, desc: &str) -> Vec<u8> {
    fs::read(path).unwrap_or_else(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            panic!(
                "Failed to read expected {desc} from {} (file not found). Use GEN_GOLDEN=1, UPDATE_STRUCTURE=1, UPDATE_RENDER=1, UPDATE_PAGER=1, or UPDATE_TUI=1 to create/update.",
                path.display()
            );
        }
        panic!(
            "Failed to read expected {desc} from {}: {e}",
            path.display()
        );
    })
}

fn read_expected_text(path: &Path, desc: &str) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            panic!(
                "Failed to read expected {desc} from {} (file not found). Use GEN_GOLDEN=1, UPDATE_STRUCTURE=1, UPDATE_RENDER=1, UPDATE_PAGER=1, or UPDATE_TUI=1 to create/update.",
                path.display()
            );
        }
        panic!(
            "Failed to read expected {desc} from {}: {e}",
            path.display()
        );
    })
}

/// The walk: every invariant over the whole corpus. A failure increments
/// `failures` and prints the exact row; the caller asserts zero at the end.
/// Round-trip invariants, checked on live output for every corpus:
/// - old + diff = old snapshot, new − diff = new snapshot: every patch hunk
///   range renders (no drops), and every numbered row matches its snapshot line
///   (no inventions, no misnumbering). Output legitimately contains extra
///   context beyond hunk boundaries (expanded from the snapshots), so the check
///   is required-presence plus snapshot-equality, never exact row/patch
///   equality.
/// - moved-in multiplicity per hunk: moved-in tokens ⊆ struck tokens (fires on
///   double-claimed occurrences, e.g. two old brackets rendered as four context
///   brackets).
fn assert_diff_invariants(
    patch: &str,
    out: &PipelineOutput,
    corpus: &str,
    old_snap: &std::collections::HashMap<PathBuf, std::sync::Arc<String>>,
    new_snap: &std::collections::HashMap<PathBuf, std::sync::Arc<String>>,
) {
    use std::collections::HashMap;

    // Parse the patch into per-file required changed-line numbers: every
    // `-` line's old number and every `+` line's new number, tracked with
    // running counters reset at each hunk header. Context lines are
    // intentionally NOT required — the engine trims and expands context
    // windows freely; only changed lines must render.
    struct FileReq {
        display: String,
        old_path: String,
        req_old: Vec<(u32, String)>,
        req_new: Vec<(u32, String)>,
        cur_old: u32,
        cur_new: u32,
        in_hunk: bool,
    }
    let mut files: Vec<FileReq> = Vec::new();
    // Split on `diff --git` (not `+++`) so renames and deletions (`+++
    // /dev/null`) also open entries; display path prefers the new side.
    // Paths may contain unquoted spaces; the ` b/` separator between the
    // two sides is unambiguous.
    let split_paths = |line: &str| {
        let rest = line.strip_prefix("diff --git ")?;
        let cut = rest.find(" b/")?;
        let (a, b) = rest.split_at(cut);
        let strip = |p: &str| {
            p.strip_prefix("a/")
                .or_else(|| p.strip_prefix("b/"))
                .or_else(|| p.strip_prefix("/dev/null").map(|_| ""))
                .unwrap_or(p)
                .to_string()
        };
        Some((strip(a), strip(&b[1..])))
    };
    for line in patch.lines() {
        if line.starts_with("diff --git ") {
            if let Some((old_p, new_p)) = split_paths(line) {
                let display = if new_p.is_empty() {
                    old_p.clone()
                } else {
                    new_p.clone()
                };
                files.push(FileReq {
                    display,
                    old_path: old_p,
                    req_old: Vec::new(),
                    req_new: Vec::new(),
                    cur_old: 0,
                    cur_new: 0,
                    in_hunk: false,
                });
            }
        } else if line.strip_prefix("@@ ").is_some() {
            // Reset running counters from the hunk header; counts may be
            // omitted (= 1). Zero-length sides (`-0,0`) reset to 0 and
            // record nothing.
            if let Some(f) = files.last_mut() {
                let h = &line[3..];
                let mut sides = h.split(' ').filter_map(|w| {
                    if let Some((a, b)) = w.split_once(',') {
                        let a = a.trim_start_matches(['-', '+']).parse::<u32>().ok()?;
                        let b = b.trim_end_matches('@').parse::<u32>().ok();
                        Some((a, b.unwrap_or(1)))
                    } else {
                        let a = w.trim_start_matches(['-', '+']).parse::<u32>().ok()?;
                        Some((a, 1))
                    }
                });
                if let (Some((os, _)), Some((ns, _))) = (sides.next(), sides.next()) {
                    f.cur_old = os;
                    f.cur_new = ns;
                    f.in_hunk = true;
                }
            }
        } else if let Some(f) = files.last_mut() {
            if !f.in_hunk {
                continue;
            }
            match line.as_bytes().first() {
                Some(b' ') => {
                    f.cur_old += 1;
                    f.cur_new += 1;
                }
                Some(b'-') => {
                    f.req_old.push((f.cur_old, line[1..].to_string()));
                    f.cur_old += 1;
                }
                Some(b'+') => {
                    f.req_new.push((f.cur_new, line[1..].to_string()));
                    f.cur_new += 1;
                }
                _ => {}
            }
        }
    }
    // Skip files without changes (mode changes, binary notices): the engine
    // emits no rows for them.
    let files: Vec<FileReq> = files
        .into_iter()
        .filter(|f| !f.req_old.is_empty() || !f.req_new.is_empty())
        .collect();
    assert_eq!(
        files.len(),
        out.files.len(),
        "[{corpus}] patch files with changes must match output files"
    );
    use rayon::prelude::*;
    files
        .par_iter()
        .zip(out.files.par_iter())
        .enumerate()
        .for_each(|(fi, (freq, of))| {
        let (path, old_path, req_old, req_new) =
            (&freq.display, &freq.old_path, &freq.req_old, &freq.req_new);
        let old_lines: Option<Vec<&str>> = old_snap
            .get(Path::new(old_path.as_str()))
            .or_else(|| old_snap.get(Path::new(path.as_str())))
            .map(|c| c.lines().collect());
        let new_lines: Option<Vec<&str>> = new_snap
            .get(Path::new(path.as_str()))
            .or_else(|| new_snap.get(Path::new(old_path.as_str())))
            .map(|c| c.lines().collect());
        // Record an old-side line, firing on contradictory duplicates
        // (same number, different text — overlapping hunks may repeat a
        // row, but never with different content).
        let mut seen_old: HashMap<u32, String> = HashMap::new();
        let mut seen_new: HashMap<u32, String> = HashMap::new();
        let mut record_old = |n: u32, text: String| {
            if let Some(prev) = seen_old.get(&n) {
                assert!(
                    prev == &text,
                    "[{corpus}] {path} (file {fi}): old line {n} renders twice with different text: {prev:?} vs {text:?}"
                );
            } else {
                seen_old.insert(n, text);
            }
        };
        let mut record_new = |n: u32, text: String| {
            if let Some(prev) = seen_new.get(&n) {
                assert!(
                    prev == &text,
                    "[{corpus}] {path} (file {fi}): new line {n} renders twice with different text: {prev:?} vs {text:?}"
                );
            } else {
                seen_new.insert(n, text);
            }
        };
        for h in &of.hunks {
            for r in &h.rows {
                match r.kind {
                    RowKind::Ctx | RowKind::Del => {
                        if let Some(n) = r.old_line {
                            record_old(n, r.old_text());
                        }
                        if matches!(r.kind, RowKind::Ctx)
                            && let Some(n) = r.new_line
                        {
                            record_new(n, r.new_text());
                        }
                    }
                    RowKind::Mod => {
                        if let Some(n) = r.old_line {
                            record_old(n, r.old_text());
                        }
                        if let Some(n) = r.new_line {
                            record_new(n, r.new_text());
                        }
                    }
                    RowKind::Add => {
                        if let Some(n) = r.new_line {
                            record_new(n, r.new_text());
                        }
                    }
                    RowKind::Mov => {
                        if r.mov_side == Some(MovSide::Src) {
                            if let Some(n) = r.old_line {
                                record_old(n, r.old_text());
                            }
                        } else if let Some(n) = r.new_line {
                            record_new(n, r.new_text());
                        }
                    }
                    _ => {}
                }
            }
        }
        for (n, _) in req_old {
            assert!(
                seen_old.contains_key(n),
                "[{corpus}] {path} (file {fi}): old line {n} never renders"
            );
        }
        for (n, _) in req_new {
            assert!(
                seen_new.contains_key(n),
                "[{corpus}] {path} (file {fi}): new line {n} never renders"
            );
        }
        // Snapshot equality for single-line rows.
        for h in &of.hunks {
            for r in &h.rows {
                if let Some(n) = r.old_line
                    && matches!(r.kind, RowKind::Ctx | RowKind::Del | RowKind::Mod)
                    && let Some(snap) = &old_lines
                    && let Some(exp) = snap.get(n as usize - 1)
                    && r.old_text() != *exp
                {
                    panic!(
                        "[{corpus}] {path} (file {fi}): old line {n} renders as {:?}, snapshot has {exp:?}",
                        r.old_text()
                    );
                }
                if let Some(n) = r.new_line
                    && matches!(r.kind, RowKind::Ctx | RowKind::Add | RowKind::Mod)
                    && let Some(snap) = &new_lines
                    && let Some(exp) = snap.get(n as usize - 1)
                    && r.new_text() != *exp
                {
                    panic!(
                        "[{corpus}] {path} (file {fi}): new line {n} renders as {:?}, snapshot has {exp:?}",
                        r.new_text()
                    );
                }
            }
        }

        // Apply oracle: verify reconstructed hunks apply cleanly to the old
        // snapshot.
        if let Some(snap) = &old_lines {
            let snap_vec: Vec<String> = snap.iter().map(|s| s.to_string()).collect();
            let reconstructed_hunks: Vec<_> = of.hunks.iter().map(|h| h.reconstruct()).collect();
            let applied = diffuse::core::apply::apply_hunk_rows(&reconstructed_hunks, &snap_vec);
            if let Some(new_s) = &new_lines {
                let expected_new: Vec<String> = new_s.iter().map(|s| s.to_string()).collect();
                assert_eq!(
                    applied, expected_new,
                    "[{corpus}] {path} (file {fi}): apply_hunk_rows result does not match new snapshot"
                );
            }
        }

        // Peer group involution and dual reversal verification
        for (hi, oh) in of.hunks.iter().enumerate() {
            let mut i = 0;
            while i < oh.rows.len() {
                let r = &oh.rows[i];
                if let Some(gid) = r.group.map(|g| g.id) {
                    let mut group = vec![r.clone()];
                    let mut j = i + 1;
                    while j < oh.rows.len() {
                        if oh.rows[j].group.map(|g| g.id) == Some(gid) {
                            group.push(oh.rows[j].clone());
                            j += 1;
                            continue;
                        }
                        break;
                    }

                    for row in &group {
                        assert_eq!(
                            row.clone().reverse().reverse(),
                            *row,
                            "[{corpus}] {path} hunk {hi}: row involution failed: {row:?}"
                        );
                    }

                    let reversed_group: Vec<OutputRow> =
                        group.iter().cloned().map(|row| row.reverse()).collect();
                    let double_reversed: Vec<OutputRow> = reversed_group
                        .iter()
                        .cloned()
                        .map(|row| row.reverse())
                        .collect();
                    assert_eq!(
                        double_reversed, group,
                        "[{corpus}] {path} hunk {hi}: group involution failed"
                    );

                    let is_expansion = group.iter().any(|r| r.kind == RowKind::Add && r.is_peer());
                    let is_collapse = group.iter().any(|r| r.kind == RowKind::Del && r.is_peer());
                    if is_expansion {
                        assert!(
                            reversed_group
                                .iter()
                                .any(|r| r.kind == RowKind::Del && r.is_peer()),
                            "[{corpus}] {path} hunk {hi}: reversed expansion must be a collapse"
                        );
                    } else if is_collapse {
                        assert!(
                            reversed_group
                                .iter()
                                .any(|r| r.kind == RowKind::Add && r.is_peer()),
                            "[{corpus}] {path} hunk {hi}: reversed collapse must be an expansion"
                        );
                    }

                    i = j;
                } else {
                    i += 1;
                }
            }
        }
        // Moved-in multiplicity per hunk. Whitespace tokens are split
        // into single spaces: occurrence supply is positional, so a grouped
        // indent may legitimately consume part of a wider struck indent;
        // exact-string token counting would false-fire there.
        // Non-whitespace tokens stay whole (single-char delimiters
        // included — those are the double-claim signal).
        for (hi, oh) in of.hunks.iter().enumerate() {
            let mut struck: HashMap<String, usize> = HashMap::new();
            let mut moved_in: HashMap<String, usize> = HashMap::new();
            let count = |map: &mut HashMap<String, usize>, tok: &str| {
                if diffuse::core::lcs::token_is_ws(tok) {
                    for _ in tok.chars() {
                        *map.entry(" ".to_string()).or_default() += 1;
                    }
                } else {
                    *map.entry(tok.to_string()).or_default() += 1;
                }
            };
            // Merge adjacent same-kind runs first: the wire layer
            // splits runs for syntax coloring (e.g. lifetime `'` from
            // `static`) without changing kinds; tokenizing the fragments
            // would manufacture mismatches against whole-token supply.
            let mut merged: Vec<(RunKind, String)> = Vec::new();
            for r in &oh.rows {
                for run in &r.runs {
                    if let Some((k, t)) = merged.last_mut()
                        && *k == run.kind
                    {
                        t.push_str(&run.text);
                        continue;
                    }
                    merged.push((run.kind, run.text.to_string()));
                }
                merged.push((RunKind::Ctx, "\n".to_string()));
            }
            for (kind, text) in &merged {
                {
                    let toks = diffuse::core::lcs::tokenize_line(text).collect::<Vec<_>>();
                    match kind {
                        RunKind::Del | RunKind::MovedSrc => {
                            for t in toks {
                                count(&mut struck, t);
                            }
                        }
                        RunKind::MovedTgt => {
                            for t in toks {
                                count(&mut moved_in, t);
                            }
                        }
                        _ => {}
                    }
                }
            }
            for (tok, n) in &moved_in {
                let have = struck.get(tok).copied().unwrap_or(0);
                assert!(
                    have >= *n,
                    "[{corpus}] {path} hunk {hi} (file {fi}): moved-in {tok:?} ×{n} exceeds struck ×{have}"
                );
            }
        }
    });
}
fn walk_and_assert(out: &PipelineOutput, corpus: &str, num_files: usize) {
    use rayon::prelude::*;
    let mut failures = 0usize;
    macro_rules! check {
        ($cond:expr, $($arg:tt)*) => {
            if !($cond) {
                failures += 1;
                eprintln!("FAIL [{}]: {}", corpus, format_args!($($arg)*));
            }
        };
    }
    check!(
        out.files.len() == num_files,
        "corpus parses into exactly {num_files} files, got {}",
        out.files.len()
    );
    check!(
        out.validate_invariants().is_ok(),
        "{}: output wire invariants failed: {:?}",
        corpus,
        out.validate_invariants().err()
    );
    failures += out
        .files
        .par_iter()
        .map(|f| {
            let mut failures = 0usize;
            macro_rules! check {
                ($cond:expr, $($arg:tt)*) => {
                    if !($cond) {
                        failures += 1;
                        eprintln!("FAIL [{}]: {}", corpus, format_args!($($arg)*));
                    }
                };
            }
        check!(!f.path.is_empty(), "a file has an empty path");
        // The header counts must equal a re-walk of the rows
        // Each visual row contributes once. A moved pair is one relocation —
        // only the target side counts as +1 mov; the source side is absorbed.
        let mut adds = 0usize;
        let mut dels = 0usize;
        let mut mods = 0usize;
        let mut movs = 0usize;
        for h in &f.hunks {
            // Grouped peer row texts in this hunk, for the moved-out tripwire
            // below.
            let member_texts: Vec<String> = h
                .rows
                .iter()
                .filter(|r| r.is_peer())
                .map(|r| {
                    let mut s = r.text();
                    let ot = r.old_text();
                    if !ot.is_empty() {
                        s.push(' ');
                        s.push_str(&ot);
                    }
                    s
                })
                .collect();
            // Peer group deletion texts in this hunk, for the moved-in mirror.
            let member_old_texts: Vec<String> = h
                .rows
                .iter()
                .filter(|r| r.is_peer())
                .map(|r| r.old_text())
                .filter(|t| !t.is_empty())
                .collect();
            let member_new_texts: Vec<String> = h
                .rows
                .iter()
                .filter(|r| r.is_peer())
                .map(|r| r.text())
                .filter(|t| !t.is_empty())
                .collect();
            for r in &h.rows {
                match r.kind {
                    RowKind::Mov => {
                        if r.mov_side != Some(MovSide::Src) {
                            movs += 1;
                        }
                    }
                    RowKind::Add => adds += 1,
                    RowKind::Del => dels += 1,
                    RowKind::Mod => mods += 1,
                    _ => {}
                }
                // The line-number rules per kind.
                let fpath = f.path.display();
                match r.kind {
                    RowKind::Add => check!(
                        r.new_line.is_some() && r.old_line.is_none(),
                        "{}: add row has newLine {:?} and oldLine {:?}",
                        fpath,
                        r.new_line,
                        r.old_line
                    ),
                    RowKind::Del => check!(
                        r.old_line.is_some() && r.new_line.is_none(),
                        "{}: del row has newLine {:?} and oldLine {:?}",
                        fpath,
                        r.new_line,
                        r.old_line
                    ),
                    RowKind::Mov => {
                        if r.mov_side == Some(MovSide::Src) {
                            check!(
                                r.old_line.is_some() && r.new_line.is_none(),
                                "{}: mov src row has newLine {:?} and oldLine {:?}",
                                fpath,
                                r.new_line,
                                r.old_line
                            );
                        } else {
                            check!(
                                r.new_line.is_some() && r.old_line.is_none(),
                                "{}: mov tgt row has newLine {:?} and oldLine {:?}",
                                fpath,
                                r.new_line,
                                r.old_line
                            );
                        }
                    }
                    RowKind::Mod => {
                        check!(
                            r.new_line.is_some() && r.old_line.is_some(),
                            "{}: mod row has newLine {:?} and oldLine {:?}",
                            fpath,
                            r.new_line,
                            r.old_line
                        );
                    }
                    RowKind::Ctx => {
                        check!(
                            r.new_line.is_some() && r.old_line.is_some(),
                            "{}: ctx row has newLine {:?} and oldLine {:?}",
                            fpath,
                            r.new_line,
                            r.old_line
                        );
                    }
                    _ => {}
                }
                // Spans in bounds (char offsets into their own text).
                let spans = r.spans();
                let text_chars = char_len(&r.new_text());
                for &(s, e) in &spans.add {
                    check!(
                        s <= e && e <= text_chars,
                        "{}: add span {s}..{e} beyond text len {text_chars}",
                        fpath
                    );
                }
                let ot = r.old_text();
                let del_chars = char_len(&ot);
                for &(s, e) in &spans.del {
                    check!(
                        s <= e && e <= del_chars,
                        "{}: del span {s}..{e} beyond oldText len {del_chars}",
                        fpath
                    );
                }
                // The runs concatenate to the display text; del runs carry
                // no color (the strike is the renderer's), common/add do.
                // The display text derives from the row's language profile —
                // the same one the pipeline used to build the row's spans.
                let concat: String = r.runs.iter().map(|x| x.text.as_str()).collect();
                let expected = display_text_with_profile(&Row::from(r), row_lang_profile(f));
                check!(
                    concat == expected,
                    "{}:{}: runs concatenate to the display text ({} chars vs {})",
                    fpath,
                    r.new_line.unwrap_or(0),
                    concat.chars().count(),
                    expected.chars().count()
                );
                // The DISK-EXACT invariant: removing the struck (del-like)
                // content from the render must leave exactly the row's
                // new-side line — A mod or add row's non-del-like runs
                // concatenate to the new line (the old fragments), and
                // this walk locks it. Moved-out runs are old-side like
                // struck runs (see `RunKind::is_del_like`).
                if r.is_peer() {
                    let kept: String = r
                        .runs
                        .iter()
                        .filter(|x| !x.kind.is_del_like())
                        .map(|x| x.text.as_str())
                        .collect();
                    check!(
                        kept == r.new_text(),
                        "{}:{}: the strike-removed (forward) render differs from the new line",
                        fpath,
                        r.new_line.unwrap_or(0)
                    );
                }
                if r.kind == RowKind::Mod {
                    let rev: String = r
                        .runs
                        .iter()
                        .filter(|x| !x.kind.is_add_like())
                        .map(|x| x.text.as_str())
                        .collect();
                    let old_text = r.old_text();
                    check!(
                        rev == old_text,
                        "{}:{}: the add-removed (reverse) render differs from the old line. Expected: {:?}, Got: {:?}",
                        fpath,
                        r.old_line.unwrap_or(0),
                        old_text,
                        rev
                    );
                }
                for run in &r.runs {
                    match run.kind {
                        // Moved-out runs ride the del channel (no color/sgr,
                        // like struck runs); only renderers tell them apart.
                        RunKind::Del | RunKind::MovedSrc => check!(
                            run.color.is_default() && run.sgr.is_none(),
                            "{}: a del run carries no color/sgr",
                            fpath
                        ),
                        RunKind::Add | RunKind::Ctx | RunKind::MovedTgt => {
                            if let Some(s) = run.sgr {
                                check!(
                                    matches!(s, 1 | 3 | 4 | 9 | 14),
                                    "{}: invalid sgr {s} (md emphasis)",
                                    fpath
                                );
                            }
                        }
                    }
                    // Tripwire: moved-out text must survive in a same-hunk
                    // grouped row — otherwise the engine hid a genuine deletion
                    // behind the moved mark. Token granularity: the moved
                    // ranges come from word alignment, so shared tokens must
                    // survive while edge punctuation (whose occurrence
                    // identity across a reflow is ambiguous) may not match
                    // verbatim.
                    if run.kind == RunKind::MovedSrc && !run.text.is_empty() {
                        let missing: Vec<&str> = run
                            .text
                            .split(|c: char| !c.is_alphanumeric())
                            .filter(|t| !t.is_empty())
                            .filter(|t| {
                                !member_texts.iter().any(|a| a.contains(t))
                                    && !member_new_texts.iter().any(|a| a.contains(t))
                            })
                            .collect();
                        check!(
                            missing.is_empty(),
                            "{}:{}: moved-out tokens survive nowhere in-hunk: {:?} (run {:?})",
                            fpath,
                            r.old_line.unwrap_or(0),
                            missing,
                            run.text
                        );
                    }
                    // Mirror: moved-in target tokens must come from a
                    // same-hunk member's old text (expansion or collapse).
                    if run.kind == RunKind::MovedTgt && !run.text.is_empty() {
                        let missing: Vec<&str> = run
                            .text
                            .split(|c: char| !c.is_alphanumeric())
                            .filter(|t| !t.is_empty())
                            .filter(|t| {
                                !member_old_texts.iter().any(|a| a.contains(t))
                                    && !member_texts.iter().any(|a| a.contains(t))
                            })
                            .collect();
                        check!(
                            missing.is_empty(),
                            "{}:{}: moved-in tokens come from nowhere in-hunk: {:?} (run {:?})",
                            fpath,
                            r.new_line.unwrap_or(0),
                            missing,
                            run.text
                        );
                    }
                }
                if r.kind == RowKind::Mod {
                    check!(
                        r.wholesale == is_wholesale_mod(&Row::from(r)),
                        "{}: the wire wholesale flag matches the engine",
                        fpath
                    );
                }
            }
        }
        let fpath = f.path.display();
        check!(
            f.counts.adds == adds
                && f.counts.dels == dels
                && f.counts.mods == mods
                && f.counts.movs == movs,
            "{}: header counts {:?} != walked adds {adds} dels {dels} mods {mods} movs {movs}",
            fpath,
            f.counts
        );
        // The fence regions: sorted, non-overlapping, in the file's bounds,
        // and the language is a known profile or the plain style.
        for (i, fence) in f.fences.iter().enumerate() {
            check!(
                fence.start <= fence.end && fence.end <= f.new_line_count as u32,
                "{}: fence {i} out of bounds [{},{}]",
                fpath,
                fence.start,
                fence.end
            );
            if i > 0 {
                check!(
                    f.fences[i - 1].end + 1 < fence.start,
                    "{}: fences overlap (region {i})",
                    fpath
                );
            }
            // The lang is the NORMALIZED profile key the engine emits on
            // the wire (e.g. `rs`, `py`, `md` — never a raw doctest tag like
            // `rust,no_run`; the engine's `fence_lang_ext` resolves those
            // before sending). An empty lang = the plain "code" style.
            // Pin the contract: the lang either resolves to a profile or is
            // empty — a non-empty unknown is a normalization regression.
            assert!(
                fence.lang.is_empty() || lang_profile(&fence.lang).is_some(),
                "{}: fence {i} lang `{}` is not a normalized profile key (got a raw doctest tag?)",
                fpath,
                fence.lang
            );
            let _ = &fence.lang;
        }

        // 1. Verify reconstructed content completeness (only when present —
        //    lib_leg populates these in-memory; bin_leg decodes from wire JSON
        //    which omits them as of the slim format, so we skip these checks
        //    when the vecs are empty).
        if !f.new_content.is_empty() && f.status != "deleted" && f.new_line_count > 0 {
            check!(
                f.new_content.len() == f.new_line_count,
                "{}: new_content len {} != new_line_count {}",
                fpath,
                f.new_content.len(),
                f.new_line_count
            );
        }
        if !f.old_content.is_empty() && f.status != "added" && f.old_line_count > 0 {
            check!(
                f.old_content.len() == f.old_line_count,
                "{}: old_content len {} != old_line_count {}",
                fpath,
                f.old_content.len(),
                f.old_line_count
            );
        }

        // 2. Verify visible rows completeness and accuracy across hunks
        let mut last_new_line: Option<u32> = None;
        for (ri, r) in f.iter_rows().enumerate() {
            if let Some(nl) = r.new_line {
                if let Some(prev) = last_new_line
                    && nl == prev + 1
                {
                    // Sequential
                }
                last_new_line = Some(nl);
                if !f.new_content.is_empty() {
                    let expected_text = f
                        .new_content
                        .get((nl as usize) - 1)
                        .map(|s| s.as_str())
                        .unwrap_or("");
                    check!(
                        r.new_text() == expected_text,
                        "{}:{}: visible row {} text {:?} != new_content text {:?}",
                        fpath,
                        nl,
                        ri,
                        r.new_text(),
                        expected_text
                    );
                }
            } else if let Some(ol) = r.old_line
                && !f.old_content.is_empty()
            {
                let expected_text = f
                    .old_content
                    .get((ol as usize) - 1)
                    .map(|s| s.as_str())
                    .unwrap_or("");
                check!(
                    r.old_text() == expected_text,
                    "{}:{}: visible old row {} text {:?} != old_content text {:?}",
                    fpath,
                    ol,
                    ri,
                    r.old_text(),
                    expected_text
                );
            }

            if r.kind == RowKind::Ctx {
                check!(
                    r.new_line.is_some() || r.old_line.is_some(),
                    "{}: visible ctx row {} missing line number",
                    fpath,
                    ri
                );
                if !r.has_edit_runs() {
                    let concat: String = r.runs.iter().map(|x| x.text.as_str()).collect();
                    check!(
                        concat == r.new_text(),
                        "{}: visible ctx row {} runs concat {:?} != text {:?}",
                        fpath,
                        ri,
                        concat,
                        r.new_text()
                    );
                }
            }
        }
        failures
        })
        .sum::<usize>();
    assert_eq!(
        failures, 0,
        "{failures} golden-walk failure(s) — see the FAIL lines above"
    );
}

const MAX_WIRE_DIFF_FAILURES: usize = 10;

fn print_wire_diff(name: &str, actual: &PipelineOutput, expected: &PipelineOutput) {
    let mut failures: Vec<String> = Vec::new();

    if actual.files.len() != expected.files.len() {
        failures.push(format!(
            "File count mismatch: actual={}, expected={}",
            actual.files.len(),
            expected.files.len()
        ));
    }

    'files: for (fi, (af, ef)) in actual.files.iter().zip(expected.files.iter()).enumerate() {
        if af.path != ef.path {
            failures.push(format!(
                "[file {fi}] Path mismatch: actual={:?}, expected={:?}",
                af.path, ef.path
            ));
            if failures.len() >= MAX_WIRE_DIFF_FAILURES {
                break 'files;
            }
        }
        if af.status != ef.status
            || af.new_line_count != ef.new_line_count
            || af.old_line_count != ef.old_line_count
        {
            failures.push(format!(
                "[file {fi} {:?}] Metadata mismatch: status actual={:?} expected={:?}, \
                 new_line_count actual={} expected={}, old_line_count actual={} expected={}",
                af.path,
                af.status,
                ef.status,
                af.new_line_count,
                ef.new_line_count,
                af.old_line_count,
                ef.old_line_count
            ));
            if failures.len() >= MAX_WIRE_DIFF_FAILURES {
                break 'files;
            }
        }
        if af.hunks.len() != ef.hunks.len() {
            failures.push(format!(
                "[file {fi} {:?}] Hunk count mismatch: actual={}, expected={}",
                af.path,
                af.hunks.len(),
                ef.hunks.len()
            ));
            if failures.len() >= MAX_WIRE_DIFF_FAILURES {
                break 'files;
            }
        }
        'hunks: for (hi, (ah, eh)) in af.hunks.iter().zip(ef.hunks.iter()).enumerate() {
            if ah.rows.len() != eh.rows.len() {
                failures.push(format!(
                    "[file {fi} {:?} hunk {hi}] Row count mismatch: actual={}, expected={}",
                    af.path,
                    ah.rows.len(),
                    eh.rows.len()
                ));
                if failures.len() >= MAX_WIRE_DIFF_FAILURES {
                    break 'files;
                }
            }
            for (ri, (ar, er)) in ah.rows.iter().zip(eh.rows.iter()).enumerate() {
                if ar != er {
                    let mut msg = format!("[file {fi} {:?} hunk {hi} row {ri}] mismatch:", af.path);
                    if ar.kind != er.kind
                        || ar.new_line != er.new_line
                        || ar.old_line != er.old_line
                        || ar.new_text() != er.new_text()
                    {
                        msg.push_str(&format!(
                            "\n    actual:   kind={:?}, nl={:?}, ol={:?}, new_text={:?}",
                            ar.kind,
                            ar.new_line,
                            ar.old_line,
                            ar.new_text()
                        ));
                        msg.push_str(&format!(
                            "\n    expected: kind={:?}, nl={:?}, ol={:?}, new_text={:?}",
                            er.kind,
                            er.new_line,
                            er.old_line,
                            er.new_text()
                        ));
                    }
                    if ar.old_text() != er.old_text() {
                        msg.push_str(&format!(
                            "\n    old_text actual:   {:?}\n    old_text expected: {:?}",
                            ar.old_text(),
                            er.old_text()
                        ));
                    }
                    if ar.spans() != er.spans() {
                        msg.push_str(&format!(
                            "\n    spans actual:   {:?}\n    spans expected: {:?}",
                            ar.spans(),
                            er.spans()
                        ));
                    }
                    if ar.runs != er.runs {
                        msg.push_str(&format!(
                            "\n    runs actual:   {:?}\n    runs expected: {:?}",
                            ar.runs, er.runs
                        ));
                    }
                    if ar.wholesale != er.wholesale {
                        msg.push_str(&format!(
                            "\n    flags actual:   wholesale={}\n    flags expected: wholesale={}",
                            ar.wholesale, er.wholesale
                        ));
                    }
                    failures.push(msg);
                    if failures.len() >= MAX_WIRE_DIFF_FAILURES {
                        break 'hunks;
                    }
                }
            }
        }
        if af.fences != ef.fences {
            failures.push(format!(
                "[file {fi} {:?}] fences mismatch: actual={:?}, expected={:?}",
                af.path, af.fences, ef.fences
            ));
            if failures.len() >= MAX_WIRE_DIFF_FAILURES {
                break 'files;
            }
        }
    }

    let total = failures.len();
    let shown = total.min(MAX_WIRE_DIFF_FAILURES);
    eprintln!("\n----- WIRE DIFF [{name}] — {total} failure(s), showing first {shown} -----");
    for f in failures.iter().take(MAX_WIRE_DIFF_FAILURES) {
        eprintln!("  {f}");
    }
    if total > MAX_WIRE_DIFF_FAILURES {
        eprintln!(
            "  ... and {} more (increase MAX_WIRE_DIFF_FAILURES to see all)",
            total - MAX_WIRE_DIFF_FAILURES
        );
    }
    eprintln!("----- END WIRE DIFF -----\n");
}

static EXPECTED_WIRE_CACHE: LazyLock<Mutex<HashMap<String, Arc<PipelineOutput>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn load_expected_wire(name: &str) -> Arc<PipelineOutput> {
    {
        let cache = EXPECTED_WIRE_CACHE.lock().unwrap();
        if let Some(out) = cache.get(name) {
            return Arc::clone(out);
        }
    }
    let wire_jsonl_path = expected_wire_jsonl_path(name);
    let file = fs::File::open(&wire_jsonl_path).unwrap_or_else(|e| {
        panic!(
            "Failed to read expected wire JSONL for {name} from {}: {e}",
            wire_jsonl_path.display()
        )
    });
    let files = diffuse::core::wire::jsonl::decode_jsonl_reader(BufReader::new(file))
        .unwrap_or_else(|e| panic!("[{name}] failed to parse expected wire JSONL: {e}"));
    let parsed = PipelineOutput {
        files,
        branch: String::new(),
        untracked_skipped: vec![],
    };
    let arc = Arc::new(parsed);
    let mut cache = EXPECTED_WIRE_CACHE.lock().unwrap();
    cache.insert(name.to_string(), Arc::clone(&arc));
    arc
}

fn wire_files_match(a: &OutputFile, b: &OutputFile) -> bool {
    a.path == b.path
        && a.status == b.status
        && a.new_line_count == b.new_line_count
        && a.old_line_count == b.old_line_count
        && a.hunks == b.hunks
        && a.counts == b.counts
        && a.fences == b.fences
        && a.notes == b.notes
}

fn wire_outputs_match(a: &PipelineOutput, b: &PipelineOutput) -> bool {
    a.branch == b.branch
        && a.untracked_skipped == b.untracked_skipped
        && a.files.len() == b.files.len()
        && a.files
            .iter()
            .zip(&b.files)
            .all(|(fa, fb)| wire_files_match(fa, fb))
}

fn expected_wire_jsonl_path(name: &str) -> PathBuf {
    golden_dir().join(name).join("expect").join("wire.jsonl")
}

fn assert_wire_json_matches(output: &PipelineOutput, name: &str) {
    let wire_jsonl_path = expected_wire_jsonl_path(name);
    let mut jsonl_buf = Vec::new();
    for file in &output.files {
        diffuse::core::wire::jsonl::emit_file_jsonl(file, &mut jsonl_buf).expect("emit_file_jsonl");
    }

    if env::var("GEN_GOLDEN").is_ok() || env::var("UPDATE_WIRE").is_ok() {
        write_file_plain(&wire_jsonl_path, &jsonl_buf)
            .unwrap_or_else(|e| panic!("failed to write {}: {e}", wire_jsonl_path.display()));
        return;
    }

    let expected_bytes = fs::read(&wire_jsonl_path).unwrap_or_else(|e| {
        panic!(
            "Failed to read expected wire JSONL for {name} from {}: {e}",
            wire_jsonl_path.display()
        )
    });
    if jsonl_buf == expected_bytes {
        return;
    }

    let expected = load_expected_wire(name);
    if !wire_outputs_match(output, expected.as_ref()) {
        print_wire_diff(name, output, expected.as_ref());
    }
    panic!(
        "[{name}] wire JSONL output deviates from expected static golden ({}). See wire diff above. Use GEN_GOLDEN=1 or UPDATE_WIRE=1 to update.",
        wire_jsonl_path.display()
    );
}

fn print_render_diff(name: &str, actual: &str, expected: &str) {
    let expected_lines: Vec<&str> = expected.lines().collect();
    let actual_lines: Vec<&str> = actual.lines().collect();
    for (idx, (exp, act)) in expected_lines.iter().zip(actual_lines.iter()).enumerate() {
        if exp != act {
            eprintln!(
                "\nFirst mismatch at line {}:\nEXP: {exp}\nACT: {act}\n",
                idx + 1
            );
            break;
        }
    }
    eprintln!("\n----- RENDER DIFF [{name}] (first 30 lines) -----");
    let diff = difflib::unified_diff(
        &expected_lines,
        &actual_lines,
        &format!("{name}.render.txt (expected)"),
        &format!("{name}.render.txt (actual)"),
        "",
        "",
        3,
    );
    for (i, line) in diff.into_iter().enumerate() {
        if i >= 30 {
            eprintln!("... [diff truncated at 30 lines] ...");
            break;
        }
        eprintln!("{line}");
    }
    eprintln!("----- END RENDER DIFF -----\n");
}

fn assert_pager_render_flavor_matches(actual_raw: &str, name: &str, flavor: &'static str) {
    let render_path = expected_pager_render_path(name, flavor);

    if env::var("GEN_GOLDEN").is_ok()
        || env::var("UPDATE_RENDER").is_ok()
        || env::var("UPDATE_PAGER").is_ok()
        || (flavor == "raw" && env::var("UPDATE_RAW").is_ok())
    {
        let encoded = encode_sgr(actual_raw);
        write_file_plain(&render_path, encoded.as_bytes())
            .unwrap_or_else(|e| panic!("failed to write {}: {e}", render_path.display()));
        return;
    }

    let expected_bytes =
        read_expected_bytes(&render_path, &format!("{name} {flavor} pager render"));
    if !raw_matches_encoded_sgr(actual_raw.as_bytes(), &expected_bytes) {
        let actual_encoded = encode_sgr(actual_raw);
        let expected_encoded = String::from_utf8_lossy(&expected_bytes);
        print_render_diff(
            &format!("{name}.pager.render.{flavor}"),
            &actual_encoded,
            &expected_encoded,
        );
        panic!(
            "[{name}] {flavor} pager render output deviates from expected static golden ({}). See render diff above. Use GEN_GOLDEN=1, UPDATE_RENDER=1, or UPDATE_PAGER=1 to update.",
            render_path.display()
        );
    }
}

/// Side-by-side pager golden width: 80-col left pane + 1-col divider + 80-col
/// right pane.
const SIDE_BY_SIDE_PAGER_WIDTH: usize = DEFAULT_CALLOUT_WIDTH * 2 + 1;

fn assert_pager_render_matches(output: &PipelineOutput, name: &str) {
    use rayon::prelude::*;

    let dark_theme = default_theme();
    let light_theme = DiffuseTheme::light();
    let (left_output, right_output) = rayon::join(
        || output.project_left(diffuse::core::DEFAULT_CONTEXT_LINES),
        || output.project_right(diffuse::core::DEFAULT_CONTEXT_LINES),
    );

    let flavors: &[&'static str] = &[
        "dark",
        "light",
        "raw",
        "side-by-side",
        "expanded",
        "left",
        "right",
    ];
    flavors.into_par_iter().for_each(|&flavor| {
        let raw = match flavor {
            "dark" => render_pipeline_output(output, &dark_theme, true),
            "light" => render_pipeline_output(output, &light_theme, true),
            "raw" => render_raw_pipeline_output(output, &dark_theme),
            "side-by-side" => render_pipeline_output_with_all_options(
                output,
                &dark_theme,
                true,
                SIDE_BY_SIDE_PAGER_WIDTH,
                None,
                None,
                true,
            ),
            "expanded" => render_pipeline_output_with_options(
                output,
                &dark_theme,
                true,
                DEFAULT_CALLOUT_WIDTH,
                Some(true),
                None,
            ),
            "left" => render_pipeline_output_projected(
                &left_output,
                &dark_theme,
                true,
                DEFAULT_CALLOUT_WIDTH,
                None,
                None,
                GutterSide::Left,
            ),
            "right" => render_pipeline_output_projected(
                &right_output,
                &dark_theme,
                true,
                DEFAULT_CALLOUT_WIDTH,
                None,
                None,
                GutterSide::Right,
            ),
            _ => unreachable!(),
        };
        assert_pager_render_flavor_matches(&raw, name, flavor);
    });
}

const TUI_DIMENSIONS: &[(&str, u16, u16)] =
    &[("48x24", 48, 24), ("120x36", 120, 36), ("200x60", 200, 60)];

fn assert_tui_render_flavor_matches(
    actual_raw: &str,
    name: &str,
    screen: &str,
    dim: &str,
    flavor: &str,
) {
    let render_path = expected_tui_render_path(name, screen, dim, flavor);

    if env::var("GEN_GOLDEN").is_ok()
        || env::var("UPDATE_RENDER").is_ok()
        || env::var("UPDATE_TUI").is_ok()
    {
        let encoded = encode_sgr(actual_raw);
        write_file_plain(&render_path, encoded.as_bytes())
            .unwrap_or_else(|e| panic!("failed to write {}: {e}", render_path.display()));
        return;
    }

    let expected_bytes = read_expected_bytes(
        &render_path,
        &format!("{name} tui.{screen}.{dim}.render.{flavor}"),
    );
    if !raw_matches_encoded_sgr(actual_raw.as_bytes(), &expected_bytes) {
        let actual_encoded = encode_sgr(actual_raw);
        let expected_encoded = String::from_utf8_lossy(&expected_bytes);
        print_render_diff(
            &format!("{name}.tui.{screen}.{dim}.render.{flavor}"),
            &actual_encoded,
            &expected_encoded,
        );
        panic!(
            "[{name}] tui.{screen}.{dim}.render.{flavor} output deviates from expected static golden ({}). See render diff above. Use GEN_GOLDEN=1, UPDATE_RENDER=1, or UPDATE_TUI=1 to update.",
            render_path.display()
        );
    }
}

fn assert_tui_render_matches(name: &str, fixture: &Fixture, output: &PipelineOutput) {
    let repo_name = fixture.repo_key.clone().unwrap_or_else(|| name.to_string());
    let notes_path = fixture.notes_file.clone().unwrap_or_else(|| {
        #[cfg(windows)]
        {
            PathBuf::from(r"\\.\NUL\diffuse-golden-notes.json")
        }
        #[cfg(not(windows))]
        {
            PathBuf::from("/dev/null/diffuse-golden-notes.json")
        }
    });
    let spec = diffuse::core::ReviewSpec::diff_stream(
        repo_name.clone(),
        Vec::new(),
        Some(diffuse::core::NotesScope::new(
            notes_path,
            repo_name,
            fixture.rev_key.clone(),
        )),
    );

    let render_theme = |flavor: &str, theme: DiffuseTheme| {
        // 1. init: pre-streaming / frame 0 (empty files, is_streaming: true)
        let init_output = PipelineOutput {
            files: Vec::new(),
            branch: output.branch.clone(),
            untracked_skipped: output.untracked_skipped.clone(),
        };
        let mut init_state = AppState::from_spec(init_output, spec.clone(), theme);
        init_state.is_streaming = true;
        for (dim_name, width, height) in TUI_DIMENSIONS {
            let init_raw = init_state.render_frame(*width as usize, *height as usize);
            assert_tui_render_flavor_matches(&init_raw, name, "init", dim_name, flavor);
        }

        // Reuse a single AppState per theme (2 output clones total instead of 6).
        let mut view_state = AppState::from_spec(output.clone(), spec.clone(), theme);

        // 2. top: post-streaming, cursor at top across all dimensions
        for (dim_name, width, height) in TUI_DIMENSIONS {
            let top_raw = view_state.render_frame(*width as usize, *height as usize);
            assert_tui_render_flavor_matches(&top_raw, name, "top", dim_name, flavor);
        }

        // 3. bot: press G -> bottom screen across all dimensions. Iterate in
        // reverse so the largest viewport (already laid out at top) runs
        // directly; smaller viewports reset to top and lay out at (w, h)
        // before pressing G so scroll math matches a fresh AppState.
        for (idx, (dim_name, width, height)) in TUI_DIMENSIONS.iter().enumerate().rev() {
            let (w, h) = (*width as usize, *height as usize);
            if idx + 1 < TUI_DIMENSIONS.len() {
                view_state.send_char('g');
                let _ = view_state.render_frame(w, h);
            }
            view_state.send_char('G');
            let bot_raw = view_state.render_frame(w, h);
            assert_tui_render_flavor_matches(&bot_raw, name, "bot", dim_name, flavor);
        }
    };

    rayon::join(
        || render_theme("dark", default_theme()),
        || render_theme("light", DiffuseTheme::light()),
    );
}

fn print_markdown_diff(name: &str, actual: &str, expected: &str) {
    eprintln!("\n----- MARKDOWN DIFF [{name}] (first 30 lines) -----");
    let expected_lines: Vec<&str> = expected.lines().collect();
    let actual_lines: Vec<&str> = actual.lines().collect();
    let diff = difflib::unified_diff(
        &expected_lines,
        &actual_lines,
        &format!("{name}.markdown.md (expected)"),
        &format!("{name}.markdown.md (actual)"),
        "",
        "",
        3,
    );
    for (i, line) in diff.into_iter().enumerate() {
        if i >= 30 {
            eprintln!("... [diff truncated at 30 lines] ...");
            break;
        }
        eprintln!("{line}");
    }
    eprintln!("----- END MARKDOWN DIFF -----\n");
}

fn assert_markdown_matches(output: &PipelineOutput, name: &str) {
    let opts = diffuse::render::MarkdownOptions::default();
    let actual_md = diffuse::render::render_markdown_output(output, &opts);
    let md_path = expected_markdown_path(name);
    if env::var("GEN_GOLDEN").is_ok()
        || env::var("UPDATE_MARKDOWN").is_ok()
        || env::var("UPDATE_MD").is_ok()
    {
        write_file_plain(&md_path, actual_md.as_bytes())
            .unwrap_or_else(|e| panic!("failed to write {}: {e}", md_path.display()));
        return;
    }

    let expected_md = fs::read_to_string(&md_path).unwrap_or_else(|e| {
        panic!(
            "Failed to read expected markdown output for {name} from {}: {e}. Use GEN_GOLDEN=1 or UPDATE_MARKDOWN=1 to create/update.",
            md_path.display()
        )
    });

    if actual_md != expected_md {
        print_markdown_diff(name, &actual_md, &expected_md);
        panic!(
            "[{name}] markdown output deviates from expected static golden ({}). See markdown diff above. Use GEN_GOLDEN=1 or UPDATE_MARKDOWN=1 to update.",
            md_path.display()
        );
    }
}

fn format_structure_diff(name: &str, actual: &str, expected: &str) -> String {
    use std::fmt::Write as _;

    let expected_lines: Vec<&str> = expected.lines().collect();
    let actual_lines: Vec<&str> = actual.lines().collect();
    let mut out = String::new();

    let first_diff = expected_lines
        .iter()
        .zip(actual_lines.iter())
        .position(|(e, a)| e != a)
        .or_else(|| {
            (expected_lines.len() != actual_lines.len())
                .then(|| expected_lines.len().min(actual_lines.len()))
        });

    if let Some(idx) = first_diff {
        let context_lines = if idx < expected_lines.len() {
            &expected_lines[..=idx]
        } else {
            &expected_lines[..]
        };
        let enclosing_file = context_lines
            .iter()
            .rev()
            .find(|l| l.starts_with("=== ") && l.ends_with(" ==="))
            .copied();
        let enclosing_hunk = context_lines
            .iter()
            .rev()
            .take_while(|l| !(l.starts_with("=== ") && l.ends_with(" ===")))
            .find(|l| l.starts_with("@@ "))
            .copied();

        let _ = writeln!(out, "\nFirst mismatch at line {}:", idx + 1);
        if let Some(file_hdr) = enclosing_file {
            let _ = writeln!(out, "  file: {file_hdr}");
        }
        if let Some(hunk_hdr) = enclosing_hunk {
            let _ = writeln!(out, "  hunk: {hunk_hdr}");
        }
        let exp = expected_lines.get(idx).copied().unwrap_or("<EOF>");
        let act = actual_lines.get(idx).copied().unwrap_or("<EOF>");
        let _ = writeln!(out, "EXP: {exp}");
        let _ = writeln!(out, "ACT: {act}\n");
    }

    const MAX_LINES: usize = 40;
    let _ = writeln!(
        out,
        "----- STRUCTURE DIFF [{name}] (first {MAX_LINES} lines) -----"
    );
    let diff = difflib::unified_diff(
        &expected_lines,
        &actual_lines,
        &format!("{name}/expect/structure.txt (expected)"),
        &format!("{name}/expect/structure.txt (actual)"),
        "",
        "",
        3,
    );
    for (i, line) in diff.into_iter().enumerate() {
        if i >= MAX_LINES {
            let _ = writeln!(out, "... [diff truncated at {MAX_LINES} lines] ...");
            break;
        }
        let _ = writeln!(out, "{line}");
    }
    let _ = writeln!(out, "----- END STRUCTURE DIFF -----\n");
    out
}

fn print_structure_diff(name: &str, actual: &str, expected: &str) {
    eprint!("{}", format_structure_diff(name, actual, expected));
}

fn assert_structure_matches(output: &PipelineOutput, name: &str) {
    let actual = diffuse::render_structure_output(output);
    let path = expected_structure_path(name);
    if env::var("GEN_GOLDEN").is_ok() || env::var("UPDATE_STRUCTURE").is_ok() {
        write_file_plain(&path, actual.as_bytes())
            .unwrap_or_else(|e| panic!("failed to write {}: {e}", path.display()));
        return;
    }
    let expected = read_expected_text(&path, &format!("{name} structure"));
    if actual != expected {
        print_structure_diff(name, &actual, &expected);
        panic!(
            "[{name}] structure output deviates from expected static golden ({}). See structure diff above. Use GEN_GOLDEN=1 or UPDATE_STRUCTURE=1 to update (with UPDATE_WIRE=1 if wire JSONL also changed).",
            path.display()
        );
    }
}

/// Spawn the golden `diffuse` binary for a bin-leg comparison with a
/// hermetic environment: the ambient shell must not rewrite the bytes under
/// comparison (`COLUMNS` rewidths the row fills; the theme indicators
/// reselect the palette). Only diagnostics-only keys and `QEMU_LD_PREFIX`
/// (dynamic-loader sysroot for QEMU user-mode cross-testing) pass through —
/// they never affect golden stdout.
fn hermetic_bin_cmd() -> Command {
    const PASSTHROUGH: &[&str] = &["RUST_BACKTRACE", "RUST_LIB_BACKTRACE", "QEMU_LD_PREFIX"];
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_diffuse"));
    // NB: the method is `env_clear`, not `clear_env`.
    cmd.env_clear();
    for key in PASSTHROUGH {
        if let Some(val) = env::var_os(key) {
            cmd.env(key, val);
        }
    }
    // Detach from the ambient terminal session: the width probe
    // opens /dev/tty directly, bypassing piped stdio and the cleared env,
    // so a wide developer terminal would otherwise rewidth the fills even
    // with COLUMNS unset. In a fresh session there is no controlling
    // terminal, the probe fails, and the render falls back to the recorded
    // 80-column width. (Same `setsid` pattern as the pager tests in
    // `cli.rs`.)
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
    cmd
}

fn run_bin_structure_leg(name: &str) {
    if env::var("GEN_GOLDEN").is_ok() || env::var("UPDATE_STRUCTURE").is_ok() {
        return;
    }
    let fixture = load_fixture(name);
    let old_dir = fixture_old_dir(name);
    let new_dir = fixture_new_dir(name);
    let input = fixture.diff.as_bytes();
    let mut cmd = hermetic_bin_cmd();
    cmd.arg("parse").arg("--structure");
    if let Some(ref notes_path) = fixture.notes_file {
        cmd.arg("--notes-file").arg(notes_path);
    }
    if let Some(ref repo_key) = fixture.repo_key {
        cmd.arg("--repo-key").arg(repo_key);
    }
    if let Some(ref rev_key) = fixture.rev_key {
        cmd.arg("--rev-key").arg(rev_key);
    }
    if let Some(ref old_dir) = old_dir {
        cmd.arg("--old-dir").arg(old_dir);
    }
    if let Some(ref new_dir) = new_dir {
        cmd.arg("--new-dir").arg(new_dir);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the diffuse binary in structure mode");
    {
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(input)
            .expect("write the diff");
    }
    let out = child.wait_with_output().expect("wait for the bin");
    assert!(
        out.status.success(),
        "[{name}] the bin exited non-zero in structure mode: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let bin_structure = String::from_utf8_lossy(&out.stdout).into_owned();
    let path = expected_structure_path(name);
    let expected = read_expected_text(&path, &format!("{name} structure"));
    if bin_structure != expected {
        print_structure_diff(name, &bin_structure, &expected);
        panic!(
            "[{name}] bin structure output deviates from expected static golden ({}). See structure diff above.",
            path.display()
        );
    }
}

fn run_bin_markdown_leg(name: &str) {
    let fixture = load_fixture(name);
    let old_dir = fixture_old_dir(name);
    let new_dir = fixture_new_dir(name);
    let input = fixture.diff.as_bytes();
    let mut cmd = hermetic_bin_cmd();
    cmd.arg("parse").arg("-m").arg("--color=never");
    if let Some(ref notes_path) = fixture.notes_file {
        cmd.arg("--notes-file").arg(notes_path);
    }
    if let Some(ref repo_key) = fixture.repo_key {
        cmd.arg("--repo-key").arg(repo_key);
    }
    if let Some(ref rev_key) = fixture.rev_key {
        cmd.arg("--rev-key").arg(rev_key);
    }
    if let Some(ref old_dir) = old_dir {
        cmd.arg("--old-dir").arg(old_dir);
    }
    if let Some(ref new_dir) = new_dir {
        cmd.arg("--new-dir").arg(new_dir);
    }
    // stderr is piped (not inherited) so the repo's own ioctl width
    // fallback cannot see the ambient terminal either; as a bonus the
    // non-zero-exit assertion below can now actually print child stderr.
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the diffuse binary in markdown mode");
    {
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(input)
            .expect("write the diff");
    }
    let out = child.wait_with_output().expect("wait for the bin");
    assert!(
        out.status.success(),
        "[{name}] the bin exited non-zero in markdown mode: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let bin_md = String::from_utf8_lossy(&out.stdout).into_owned();
    let md_path = expected_markdown_path(name);

    if env::var("GEN_GOLDEN").is_ok()
        || env::var("UPDATE_MARKDOWN").is_ok()
        || env::var("UPDATE_MD").is_ok()
    {
        return;
    }

    let expected_md = fs::read_to_string(&md_path).unwrap_or_else(|e| {
        panic!(
            "Failed to read expected markdown output for {name} from {}: {e}. Use GEN_GOLDEN=1 or UPDATE_MARKDOWN=1 to create/update.",
            md_path.display()
        )
    });

    if bin_md != expected_md {
        print_markdown_diff(name, &bin_md, &expected_md);
        panic!(
            "[{name}] bin markdown output deviates from expected static golden ({}). See markdown diff above.",
            md_path.display()
        );
    }
}

fn run_bin_pager_leg(name: &str, output: &PipelineOutput) {
    if env::var("GEN_GOLDEN").is_ok()
        || env::var("UPDATE_RENDER").is_ok()
        || env::var("UPDATE_PAGER").is_ok()
    {
        return;
    }
    let fixture = load_fixture(name);
    let old_dir = fixture_old_dir(name);
    let new_dir = fixture_new_dir(name);
    let diff_text = Arc::clone(&fixture.diff);
    let mut cmd = hermetic_bin_cmd();
    // Do NOT pass `parse` here: `parse` defaults to JSON rather than pager.
    cmd.arg("--pager")
        .arg("--unified")
        .arg("--color=always")
        .arg("--theme")
        .arg("dark");
    if let Some(ref notes_path) = fixture.notes_file {
        cmd.arg("--notes-file").arg(notes_path);
    }
    if let Some(ref repo_key) = fixture.repo_key {
        cmd.arg("--repo-key").arg(repo_key);
    }
    if let Some(ref rev_key) = fixture.rev_key {
        cmd.arg("--rev-key").arg(rev_key);
    }
    if let Some(ref old_dir) = old_dir {
        cmd.arg("--old-dir").arg(old_dir);
    }
    if let Some(ref new_dir) = new_dir {
        cmd.arg("--new-dir").arg(new_dir);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the diffuse binary in --pager --unified mode");

    let mut stdin = child.stdin.take().expect("stdin");
    let writer_thread = thread::spawn(move || {
        let _ = stdin.write_all(diff_text.as_bytes());
        let _ = stdin.flush();
        drop(stdin);
    });

    let out = child.wait_with_output().expect("wait for the bin");
    let _ = writer_thread.join();
    assert!(
        out.status.success(),
        "[{name}] the bin exited non-zero in pager mode: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let bin_stdout = String::from_utf8_lossy(&out.stdout);
    let actual_encoded = encode_sgr(&bin_stdout);

    let dark_theme = default_theme();
    let mut expected_raw = String::new();
    for (idx, file) in output.files.iter().enumerate() {
        expected_raw.push_str(&render_file_diff_with_all_options(
            file,
            Some(Badge { idx, total: None }),
            &dark_theme,
            true,
            DEFAULT_CALLOUT_WIDTH,
            None,
            None,
            false,
        ));
    }
    let expected_encoded = encode_sgr(&expected_raw);

    if actual_encoded != expected_encoded {
        print_render_diff(
            &format!("{name}.pager.render.unified (bin)"),
            &actual_encoded,
            &expected_encoded,
        );
        panic!(
            "[{name}] bin unified pager output deviates from in-process OneShotMode::Pager render. See render diff above."
        );
    }
}

fn init_test_env() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let _ = diffuse::core::logging::init_tracing_subscriber();
        // The lib leg renders in-process and compares against colored golden
        // fixtures. On Windows the default yansi condition probes CONOUT$
        // for VT support, which fails when the test output is a pipe; force
        // color on so the in-process render matches the `--color=always`
        // binary leg.
        yansi::enable();
    });
}

fn is_generating() -> bool {
    [
        "GEN_GOLDEN",
        "UPDATE_WIRE",
        "UPDATE_RENDER",
        "UPDATE_RAW",
        "UPDATE_PAGER",
        "UPDATE_TUI",
        "UPDATE_MARKDOWN",
        "UPDATE_STRUCTURE",
    ]
    .iter()
    .any(|key| env::var(key).is_ok())
}

/// Run the pipeline one file at a time so a panic names the offending path.
/// Used only as a diagnostic when normal golden generation panics; the
/// normal path exercises the streaming pipeline.
fn run_pipeline_for_generation(fixture: &Fixture, opts: PipelineOptions) -> PipelineOutput {
    let mut new_content = fixture.new_content.clone();
    let mut old_content = fixture.old_content.clone();
    let mut files = Vec::new();
    diffuse::core::parse::parse_diff_for_each(&fixture.diff, |f| {
        let path = f.path.clone();
        let new_c = new_content.remove(&path);
        let old_lookup = f.old_path.clone().unwrap_or_else(|| path.clone());
        let old_c = old_content
            .remove(&old_lookup)
            .or_else(|| old_content.remove(&path));
        let diff_fallback = Some(Arc::clone(&fixture.diff));
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            process_single_diff_file(
                f,
                new_c.as_deref().map(|s| s.as_str()),
                old_c.as_deref().map(|s| s.as_str()),
                diff_fallback,
                &opts,
            )
        }));
        match result {
            Ok(file) => files.push(file),
            Err(payload) => {
                eprintln!("PANIC while generating file {path:?}");
                std::panic::resume_unwind(payload);
            }
        }
    })
    .expect("golden fixture diff must carry exact hunk counts");
    PipelineOutput {
        files,
        branch: String::new(),
        untracked_skipped: Vec::new(),
    }
}

type CachedPipelineSlot = Arc<OnceLock<Arc<PipelineOutput>>>;

/// Compute the canonical [`PipelineOutput`] for corpus `name` at most once per
/// test-binary process and share it across `golden_acceptance` and all
/// corpus-level regression tests.
fn cached_pipeline_output(name: &str) -> (Arc<Fixture>, Arc<PipelineOutput>) {
    static CACHE: OnceLock<Mutex<HashMap<String, CachedPipelineSlot>>> = OnceLock::new();
    let fixture = load_fixture(name);
    let slot = {
        let mut map = CACHE
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .expect("pipeline output cache lock");
        Arc::clone(
            map.entry(name.to_string())
                .or_insert_with(|| Arc::new(OnceLock::new())),
        )
    };
    let output = Arc::clone(slot.get_or_init(|| {
        let new_content = (!fixture.new_content.is_empty()).then(|| fixture.new_content.clone());
        let old_content = (!fixture.old_content.is_empty()).then(|| fixture.old_content.clone());
        let mut opts = diffuse::core::pipeline::PipelineOptions::default();
        if let Some(ref db) = fixture.notes_db {
            opts = opts
                .with_notes(Some(db.clone()), fixture.rev_key.clone())
                .with_repo_key(fixture.repo_key.clone());
        }
        Arc::new(diffuse::core::pipeline::run_pipeline_arc(
            Arc::clone(&fixture.diff),
            new_content,
            old_content,
            opts,
        ))
    }));
    (fixture, output)
}

#[allow(dead_code)]
fn run_lib_leg(name: &str, num_files: usize) -> (Arc<Fixture>, Arc<PipelineOutput>) {
    init_test_env();
    let t0 = Instant::now();
    let (fixture, output) = if env::var("GEN_GOLDEN_FILE_DIAG").is_ok() || is_generating() {
        let fixture = load_fixture(name);
        let new_content = (!fixture.new_content.is_empty()).then(|| fixture.new_content.clone());
        let old_content = (!fixture.old_content.is_empty()).then(|| fixture.old_content.clone());
        let mut opts = diffuse::core::pipeline::PipelineOptions::default();
        if let Some(ref db) = fixture.notes_db {
            opts = opts
                .with_notes(Some(db.clone()), fixture.rev_key.clone())
                .with_repo_key(fixture.repo_key.clone());
        }
        let output = if env::var("GEN_GOLDEN_FILE_DIAG").is_ok() {
            run_pipeline_for_generation(&fixture, opts)
        } else {
            let normal_opts = opts.clone();
            let normal = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                diffuse::core::pipeline::run_pipeline_arc(
                    Arc::clone(&fixture.diff),
                    new_content,
                    old_content,
                    normal_opts,
                )
            }));
            match normal {
                Ok(output) => output,
                Err(payload) => {
                    eprintln!(
                        "Golden generation panicked for corpus {name:?}; locating the file..."
                    );
                    // Re-run one file at a time to name the offending path. The
                    // diagnostic walk panics on the first bad file after
                    // printing its path, so silence the duplicate hook output
                    // and resume the original panic below.
                    let previous_hook = std::panic::take_hook();
                    std::panic::set_hook(Box::new(|_| {}));
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        run_pipeline_for_generation(&fixture, opts)
                    }));
                    std::panic::set_hook(previous_hook);
                    std::panic::resume_unwind(payload)
                }
            }
        };
        (fixture, Arc::new(output))
    } else {
        cached_pipeline_output(name)
    };
    let _t_load = t0.elapsed();
    // Validate structural output first for concise, readable failure diffs
    // before checking the full wire JSONL (which additionally pins syntax
    // colors, SGR modifiers, counts, fences, notes, and wire encoding).
    assert_structure_matches(&output, name);
    assert_wire_json_matches(&output, name);
    walk_and_assert(&output, name, num_files);
    assert_diff_invariants(
        &fixture.diff,
        &output,
        name,
        &fixture.old_content,
        &fixture.new_content,
    );
    (fixture, output)
}

fn run_bin_leg(name: &str) {
    if env::var("GEN_GOLDEN").is_ok() || env::var("UPDATE_WIRE").is_ok() {
        // `assert_wire_json_matches` in `golden_acceptance` is the sole writer
        // of `wire.jsonl` during regeneration to avoid concurrent write races.
        return;
    }
    let fixture = load_fixture(name);
    let old_dir = fixture_old_dir(name);
    let new_dir = fixture_new_dir(name);
    let diff_text = Arc::clone(&fixture.diff);
    let mut cmd = hermetic_bin_cmd();
    cmd.arg("parse").arg("--jsonl");
    if let Some(ref notes_path) = fixture.notes_file {
        cmd.arg("--notes-file").arg(notes_path);
    }
    if let Some(ref repo_key) = fixture.repo_key {
        cmd.arg("--repo-key").arg(repo_key);
    }
    if let Some(ref rev_key) = fixture.rev_key {
        cmd.arg("--rev-key").arg(rev_key);
    }
    if let Some(ref old_dir) = old_dir {
        cmd.arg("--old-dir").arg(old_dir);
    }
    if let Some(ref new_dir) = new_dir {
        cmd.arg("--new-dir").arg(new_dir);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the diffuse binary in --jsonl mode");

    let mut stdin = child.stdin.take().expect("stdin");
    let writer_thread = thread::spawn(move || {
        let _ = stdin.write_all(diff_text.as_bytes());
        let _ = stdin.flush();
        drop(stdin);
    });

    let wire_jsonl_path = expected_wire_jsonl_path(name);

    let expected_file = fs::File::open(&wire_jsonl_path).unwrap_or_else(|e| {
        panic!(
            "[{name}] failed to open expected wire.jsonl at {}: {e}",
            wire_jsonl_path.display()
        )
    });
    let mut expected_reader: Box<dyn BufRead> = Box::new(BufReader::new(expected_file));
    let mut actual_reader = BufReader::new(child.stdout.take().expect("stdout"));

    let mut failures = Vec::new();
    let mut line_idx = 0;
    let mut expected_line = String::new();
    let mut actual_line = String::new();

    loop {
        expected_line.clear();
        actual_line.clear();
        let exp_len = expected_reader.read_line(&mut expected_line).unwrap_or(0);
        let act_len = actual_reader.read_line(&mut actual_line).unwrap_or(0);

        if exp_len == 0 && act_len == 0 {
            break;
        }

        line_idx += 1;

        // Record at most MAX_WIRE_DIFF_FAILURES mismatches, but always drain
        // both streams to EOF: the child blocks writing once the stdout pipe
        // fills, so an early break here would deadlock the `child.wait()`
        // below while the child still has output in flight.
        let recording = failures.len() < MAX_WIRE_DIFF_FAILURES;

        if exp_len == 0 {
            if recording {
                failures.push(format!(
                    "Line {line_idx}: unexpected extra output from binary: {}",
                    actual_line.trim()
                ));
            }
            continue;
        }
        if act_len == 0 {
            if recording {
                failures.push(format!(
                    "Line {line_idx}: unexpected EOF from binary, expected: {}",
                    expected_line.trim()
                ));
            }
            continue;
        }

        let exp_trimmed = expected_line.trim();
        let act_trimmed = actual_line.trim();

        if exp_trimmed != act_trimmed && recording {
            failures.push(format!(
                "Line {line_idx} mismatch:\n  actual:   {act_trimmed}\n  expected: {exp_trimmed}"
            ));
        }
    }

    let _ = writer_thread.join();
    let status = child.wait().expect("wait for child");
    assert!(
        status.success(),
        "[{name}] the bin exited non-zero with status {status:?}"
    );

    if !failures.is_empty() {
        eprintln!(
            "\n----- WIRE JSONL DIFF [{name}] — showing first {} mismatch(es) -----",
            failures.len()
        );
        for f in &failures {
            eprintln!("  {f}");
        }
        eprintln!("----- END WIRE JSONL DIFF -----\n");
        panic!("[{name}] wire JSONL output deviates from expected static golden. See diff above.");
    }
}

fn run_oracle_for_corpus(name: &str, fixture: &Fixture, wire: &PipelineOutput) {
    use rayon::prelude::*;

    let parsed_diff = diffuse::core::parse::parse_diff(&fixture.diff)
        .expect("fixture diff must carry exact hunk counts");
    let mut hunks_by_path: HashMap<PathBuf, Vec<diffuse::core::parse::Hunk>> = HashMap::new();
    for f in parsed_diff {
        hunks_by_path.entry(f.path).or_default().extend(f.hunks);
    }

    let pairs: Vec<(&PathBuf, &Arc<String>, &Arc<String>)> = fixture
        .new_content
        .iter()
        .filter_map(|(path, new)| fixture.old_content.get(path).map(|old| (path, old, new)))
        .collect();

    rayon::join(
        || {
            pairs.par_iter().for_each(|(path, old, new)| {
                let Some(mut hunks) = hunks_by_path.get(*path).cloned() else {
                    panic!("{name}: no parsed diff hunks for {}", path.display());
                };
                let old_vec: Vec<String> = old.split('\n').map(String::from).collect();
                // The validity predicate is apply(resurface(tape), old) == new:
                // a whitespace-insensitive tape suppresses whitespace-only
                // changes (its context rows carry one side's text), so the tape
                // applies cleanly only after the resurface pass — a no-op for
                // default-generated tapes.
                let old_refs: Vec<&str> = old_vec.iter().map(String::as_str).collect();
                let new_refs: Vec<&str> = new.split('\n').collect();
                diffuse::core::resurface::resurface_hunks(&mut hunks, &old_refs, &new_refs);
                let applied = apply_hunk_rows(&hunks, &old_vec);
                let expected: Vec<String> = new.split('\n').map(String::from).collect();
                assert_eq!(
                    applied,
                    expected,
                    "[{name}:{}] apply(resurface(file_diff), old) != new — the fixture's diff is not a valid transformation",
                    path.display()
                );
            });
        },
        || {
            assert_eq!(
                wire.clone().reverse().reverse(),
                *wire,
                "[{name}] wire.reverse().reverse() == wire"
            );
        },
    );

    if name.starts_with("opt-") {
        let wire_rev = wire.clone().reverse();
        let reconstructed = wire.reconstruct();
        let reconstructed_rev = wire_rev.reconstruct();

        for (path, new) in &fixture.new_content {
            let Some(old_str) = fixture.old_content.get(path) else {
                continue;
            };
            let old_vec: Vec<String> = old_str.split('\n').map(String::from).collect();
            let expected: Vec<String> = new.split('\n').map(String::from).collect();

            if let Some(f_reconstructed) = reconstructed.iter().find(|f| f.path == *path) {
                let hunks = if !f_reconstructed.raw_hunks.is_empty() {
                    &f_reconstructed.raw_hunks
                } else {
                    &f_reconstructed.hunks
                };
                let applied_forward = apply_hunk_rows(hunks, &old_vec);
                assert_eq!(
                    applied_forward,
                    expected,
                    "[{name}:{}] apply(old, wire.reconstruct()) != new",
                    path.display()
                );
            }

            if let Some(f_rev_reconstructed) = reconstructed_rev.iter().find(|f| f.path == *path) {
                let hunks_rev = if !f_rev_reconstructed.raw_hunks.is_empty() {
                    &f_rev_reconstructed.raw_hunks
                } else {
                    &f_rev_reconstructed.hunks
                };
                let applied_backward = apply_hunk_rows(hunks_rev, &expected);
                assert_eq!(
                    applied_backward,
                    old_vec,
                    "[{name}:{}] apply(new, wire.reverse().reconstruct()) != old",
                    path.display()
                );
            }
        }
    }
}

fn run_acceptance_test_impl(is_inited: bool, name: &str, num_files: usize) -> bool {
    if !is_inited {
        eprintln!("tests/golden submodule is not initialized; skipping {name} golden_acceptance");
        return false;
    }
    init_test_env();
    let (fixture, output) = if env::var("GEN_GOLDEN_FILE_DIAG").is_ok() || is_generating() {
        let fixture = load_fixture(name);
        let new_content = (!fixture.new_content.is_empty()).then(|| fixture.new_content.clone());
        let old_content = (!fixture.old_content.is_empty()).then(|| fixture.old_content.clone());
        let mut opts = diffuse::core::pipeline::PipelineOptions::default();
        if let Some(ref db) = fixture.notes_db {
            opts = opts
                .with_notes(Some(db.clone()), fixture.rev_key.clone())
                .with_repo_key(fixture.repo_key.clone());
        }
        let output = if env::var("GEN_GOLDEN_FILE_DIAG").is_ok() {
            run_pipeline_for_generation(&fixture, opts)
        } else {
            let normal_opts = opts.clone();
            let normal = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                diffuse::core::pipeline::run_pipeline_arc(
                    Arc::clone(&fixture.diff),
                    new_content,
                    old_content,
                    normal_opts,
                )
            }));
            match normal {
                Ok(output) => output,
                Err(payload) => {
                    eprintln!(
                        "Golden generation panicked for corpus {name:?}; locating the file..."
                    );
                    let previous_hook = std::panic::take_hook();
                    std::panic::set_hook(Box::new(|_| {}));
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        run_pipeline_for_generation(&fixture, opts)
                    }));
                    std::panic::set_hook(previous_hook);
                    std::panic::resume_unwind(payload)
                }
            }
        };
        (fixture, Arc::new(output))
    } else {
        cached_pipeline_output(name)
    };

    // Validate structural output first for concise, readable failure diffs
    // before checking the full wire JSONL and renders in parallel.
    assert_structure_matches(&output, name);
    rayon::join(
        || {
            assert_wire_json_matches(&output, name);
            walk_and_assert(&output, name, num_files);
            assert_diff_invariants(
                &fixture.diff,
                &output,
                name,
                &fixture.old_content,
                &fixture.new_content,
            );
        },
        || {
            rayon::join(
                || assert_pager_render_matches(&output, name),
                || {
                    rayon::join(
                        || assert_tui_render_matches(name, &fixture, &output),
                        || {
                            assert_markdown_matches(&output, name);
                            run_oracle_for_corpus(name, &fixture, &output);
                        },
                    );
                },
            );
        },
    );
    true
}

fn run_acceptance_test(name: &str, num_files: usize) {
    run_acceptance_test_impl(is_golden_initialized(), name, num_files);
}

fn run_binary_test_impl(is_inited: bool, name: &str) -> bool {
    if !is_inited {
        eprintln!("tests/golden submodule is not initialized; skipping {name} bin_smoke");
        return false;
    }
    init_test_env();
    let (_, output) = cached_pipeline_output(name);
    std::thread::scope(|s| {
        let h_wire = s.spawn(|| run_bin_leg(name));
        let h_struct = s.spawn(|| run_bin_structure_leg(name));
        let h_md = s.spawn(|| run_bin_markdown_leg(name));
        let h_pager = s.spawn(|| run_bin_pager_leg(name, &output));
        h_wire.join().unwrap();
        h_struct.join().unwrap();
        h_md.join().unwrap();
        h_pager.join().unwrap();
    });
    true
}

fn run_projection_idempotence(name: &str) {
    if !is_golden_initialized() {
        return;
    }
    let (_fixture, output) = cached_pipeline_output(name);
    let left_once = output.project_left(diffuse::core::DEFAULT_CONTEXT_LINES);
    let left_twice = left_once.project_left(diffuse::core::DEFAULT_CONTEXT_LINES);
    assert_eq!(
        left_once, left_twice,
        "[{name}] project_left is not idempotent"
    );
    let right_once = output.project_right(diffuse::core::DEFAULT_CONTEXT_LINES);
    let right_twice = right_once.project_right(diffuse::core::DEFAULT_CONTEXT_LINES);
    assert_eq!(
        right_once, right_twice,
        "[{name}] project_right is not idempotent"
    );
}

#[test]
fn bin_smoke_untracked_files() {
    run_binary_test_impl(is_golden_initialized(), "synthetic/untracked-files");
}

#[test]
fn bin_smoke_expanded_diff_badge() {
    run_binary_test_impl(is_golden_initialized(), "diffuse/expanded-diff-badge");
}

#[test]
fn bin_smoke_review_notes() {
    run_binary_test_impl(is_golden_initialized(), "diffuse/review-notes");
}

macro_rules! corpus_tests {
    ($mod_name:ident, $name:expr, $num_files:expr) => {
        mod $mod_name {
            use super::*;

            #[test]
            fn golden_acceptance() {
                run_acceptance_test($name, $num_files);
            }

            #[test]
            fn projection_idempotence() {
                run_projection_idempotence($name);
            }
        }
    };
    (ignored $mod_name:ident, $name:expr, $num_files:expr) => {
        mod $mod_name {
            use super::*;

            #[test]
            #[ignore = "massive history stress corpus (run with cargo test -- --ignored)"]
            fn lib_leg() {
                if !is_golden_initialized() {
                    eprintln!(
                        "tests/golden submodule is not initialized; skipping {} lib_leg",
                        $name
                    );
                    return;
                }
                run_lib_leg($name, $num_files);
            }

            #[test]
            #[ignore = "massive history stress corpus (run with cargo test -- --ignored)"]
            fn bin_leg() {
                if !is_golden_initialized() {
                    eprintln!(
                        "tests/golden submodule is not initialized; skipping {} bin_leg",
                        $name
                    );
                    return;
                }
                run_bin_leg($name);
            }
        }
    };
}

corpus_tests!(
    pi_extension_rust_backend,
    "diffuse/pi-extension-rust-backend",
    17
);
corpus_tests!(opt_1, "diffuse/opt-1-cache-regex-window-slice", 5);
corpus_tests!(opt_2, "diffuse/opt-2-cache-markdown-regex", 2);
corpus_tests!(opt_3, "diffuse/opt-3-cache-lang-profile", 3);
corpus_tests!(opt_4, "diffuse/opt-4-manual-scanner-prefilter", 4);
corpus_tests!(diffuse_history_mid, "diffuse/diffuse-history-mid", 204);
corpus_tests!(untracked_files, "synthetic/untracked-files", 2);
corpus_tests!(
    theme_scrollbar_palette,
    "diffuse/theme-scrollbar-palette",
    34
);
corpus_tests!(theme_light_toggle, "diffuse/theme-light-toggle", 42);
corpus_tests!(row_groups_contrast, "diffuse/row-groups-contrast", 29);
corpus_tests!(rust_lifetime_char, "diffuse/rust-lifetime-char", 100);
corpus_tests!(review_notes, "diffuse/review-notes", 16);
corpus_tests!(fn_return_tail, "diffuse/fn-return-tail", 4);
corpus_tests!(osc11_query_gate, "diffuse/osc11-query-gate", 6);
corpus_tests!(ansi_optimizer, "diffuse/ansi-optimizer", 10);
corpus_tests!(linenum_u32, "diffuse/linenum-u32", 26);
corpus_tests!(scrollbar_grab_drag, "diffuse/scrollbar-grab-drag", 7);
corpus_tests!(
    viewport_scroll_boundaries,
    "diffuse/viewport-scroll-boundaries",
    6
);
corpus_tests!(
    container_compatibility,
    "diffuse/container-compatibility",
    8
);
corpus_tests!(diffcoord_anchoring, "diffuse/diffcoord-anchoring", 38);
corpus_tests!(expanded_diff_badge, "diffuse/expanded-diff-badge", 6);
corpus_tests!(os_native_paths, "diffuse/os-native-paths", 119);
corpus_tests!(calcus_c_4, "calcus/c-4", 6);
corpus_tests!(calcus_c_5, "calcus/c-5", 14);
corpus_tests!(calcus_cpp_3, "calcus/cpp-3", 4);
corpus_tests!(calcus_cpp_4, "calcus/cpp-4", 6);
corpus_tests!(calcus_go_4, "calcus/go-4", 4);
corpus_tests!(calcus_go_5, "calcus/go-5", 12);
corpus_tests!(calcus_python_4, "calcus/python-4", 4);
corpus_tests!(calcus_python_5, "calcus/python-5", 16);
corpus_tests!(calcus_typescript_3, "calcus/typescript-3", 4);
corpus_tests!(calcus_typescript_4, "calcus/typescript-4", 4);
corpus_tests!(calcus_javascript_3, "calcus/javascript-3", 4);
corpus_tests!(calcus_javascript_4, "calcus/javascript-4", 4);
corpus_tests!(calcus_perl_3, "calcus/perl-3", 4);
corpus_tests!(calcus_perl_4, "calcus/perl-4", 4);
corpus_tests!(calcus_perl_5, "calcus/perl-5", 11);
corpus_tests!(calcus_php_1, "calcus/php-1", 4);
corpus_tests!(calcus_php_2, "calcus/php-2", 3);
corpus_tests!(calcus_php_3, "calcus/php-3", 3);
corpus_tests!(calcus_php_4, "calcus/php-4", 3);
corpus_tests!(calcus_php_5, "calcus/php-5", 14);
corpus_tests!(calcus_java_1, "calcus/java-1", 8);
corpus_tests!(calcus_java_2, "calcus/java-2", 3);
corpus_tests!(calcus_java_3, "calcus/java-3", 3);
corpus_tests!(calcus_java_4, "calcus/java-4", 3);
corpus_tests!(calcus_java_5, "calcus/java-5", 15);
corpus_tests!(calcus_kotlin_1, "calcus/kotlin-1", 8);
corpus_tests!(calcus_kotlin_2, "calcus/kotlin-2", 3);
corpus_tests!(calcus_kotlin_3, "calcus/kotlin-3", 3);
corpus_tests!(calcus_kotlin_4, "calcus/kotlin-4", 3);
corpus_tests!(calcus_kotlin_5, "calcus/kotlin-5", 13);
corpus_tests!(web_meridian_3, "web/meridian-3", 7);
corpus_tests!(web_meridian_4, "web/meridian-4", 8);
corpus_tests!(web_meridian_5, "web/meridian-5", 12);
corpus_tests!(web_solstice_html_2, "web/solstice-html-2", 5);
corpus_tests!(web_solstice_html_3, "web/solstice-html-3", 6);
corpus_tests!(web_solstice_html_4, "web/solstice-html-4", 6);
corpus_tests!(web_solstice_astro_2, "web/solstice-astro-2", 9);
corpus_tests!(web_solstice_astro_3, "web/solstice-astro-3", 9);
corpus_tests!(web_solstice_scss_2, "web/solstice-scss-2", 6);
corpus_tests!(web_solstice_scss_3, "web/solstice-scss-3", 5);
corpus_tests!(web_solstice_react_2, "web/solstice-react-2", 7);
corpus_tests!(web_solstice_react_3, "web/solstice-react-3", 8);
corpus_tests!(data_sql_2, "data/sql-2", 4);
corpus_tests!(data_sql_3, "data/sql-3", 4);
corpus_tests!(data_graphql_2, "data/graphql-2", 4);
corpus_tests!(data_graphql_3, "data/graphql-3", 5);
corpus_tests!(web_solstice_php_2, "web/solstice-php-2", 5);
corpus_tests!(web_solstice_php_3, "web/solstice-php-3", 6);
corpus_tests!(web_solstice_templates_2, "web/solstice-templates-2", 4);
corpus_tests!(web_solstice_templates_3, "web/solstice-templates-3", 6);

#[test]
fn test_scrollbar_grab_drag_dispatch_hunk_2_not_collapsed() {
    if !is_golden_initialized() {
        return;
    }
    let (fixture, output) = cached_pipeline_output("diffuse/scrollbar-grab-drag");
    let path = Path::new("crates/diffuse-tui/src/app/dispatch.rs");
    let old_str = fixture.old_content.get(path).expect("old content present");
    let old_vec: Vec<String> = old_str.split('\n').map(String::from).collect();

    let file = output
        .files
        .iter()
        .find(|f| f.path == path)
        .expect("dispatch.rs in output");

    let hunk2 = &file.hunks[1];

    // 1. None of lines 393-395 must be merged into a compound Mod row with line
    //    380.
    let mod_rows_in_block: Vec<_> = hunk2
        .rows
        .iter()
        .filter(|r| {
            r.kind == RowKind::Mod
                && (r.old_line == Some(393)
                    || r.old_line == Some(394)
                    || r.old_line == Some(395)
                    || r.new_line == Some(380))
        })
        .collect();
    assert!(
        mod_rows_in_block.is_empty(),
        "Expected no spurious Mod pairing between deleted tracing::debug! block and self.on_scrollbar_drag, but found: {mod_rows_in_block:?}"
    );

    // 2. Old lines 393, 394, 395 must all be present as distinct Del rows.
    let r393 = hunk2
        .rows
        .iter()
        .find(|r| r.old_line == Some(393))
        .expect("old line 393 must exist");
    assert_eq!(r393.kind, RowKind::Del);
    assert_eq!(r393.old_text().trim(), "prev_scroll = self.scroll,");

    let r394 = hunk2
        .rows
        .iter()
        .find(|r| r.old_line == Some(394))
        .expect("old line 394 must not be swallowed into 393");
    assert_eq!(r394.kind, RowKind::Del);
    assert_eq!(r394.old_text().trim(), "\"scrollbar drag\"");

    let r395 = hunk2
        .rows
        .iter()
        .find(|r| r.old_line == Some(395))
        .expect("old line 395 must not be swallowed into 393");
    assert_eq!(r395.kind, RowKind::Del);
    assert_eq!(r395.old_text().trim(), ");");

    // 3. New line 380 must be present as a pure Add row.
    let r380 = hunk2
        .rows
        .iter()
        .find(|r| r.new_line == Some(380))
        .expect("new line 380 must exist");
    assert_eq!(r380.kind, RowKind::Add);
    assert_eq!(r380.new_text().trim(), "self.on_scrollbar_drag(row);");

    // 4. Hunk 2 must apply cleanly to the old content.
    let reconstructed_hunk = hunk2.reconstruct();
    let _applied = diffuse::core::apply::apply_hunk_rows(&[reconstructed_hunk], &old_vec);
}

/// Step 3 specification test: comment/code parity in Step 4 and Stage 1/2 prose
/// cross-slot relocation hygiene suppress bare-punctuation, stopword, mixed
/// comment/code, and lone mid-sentence noun relocations across golden corpora
/// while preserving fenced Markdown code blocks and genuine boundary wraps.
#[test]
fn test_prose_relocation_hygiene_and_comment_code_parity_across_goldens() {
    if !is_golden_initialized() {
        return;
    }

    let run_corpus = |name: &str| cached_pipeline_output(name).1;
    fn find_row<'a>(
        out: &'a PipelineOutput,
        path: &str,
        old_line: Option<u32>,
        new_line: Option<u32>,
    ) -> Option<&'a diffuse::core::wire::OutputRow> {
        let file = out.files.iter().find(|f| f.path == Path::new(path))?;
        file.hunks.iter().flat_map(|h| &h.rows).find(|r| {
            old_line.is_none_or(|ol| r.old_line == Some(ol))
                && new_line.is_none_or(|nl| r.new_line == Some(nl))
        })
    }

    // 1. Comment/code parity (`review-notes`): comment row 307/311 must not
    //    absorb deleted code line 308 (`let last_line_hash =
    //    hash_line_content...`).
    let review_notes = run_corpus("diffuse/review-notes");
    let r307 = find_row(
        &review_notes,
        "crates/diffuse-tui/src/app/notes/tests.rs",
        Some(307),
        Some(311),
    )
    .expect("review-notes 307/311");
    assert!(
        r307.group.is_none(),
        "comment line 307/311 must not form a peer group with code del 308: {r307:?}"
    );

    // 2. Bare punctuation in prose/comments must not relocate
    //    (`pi-extension-rust-backend` `.`, `rust-lifetime-char` `).`,
    //    `theme-light-toggle` `).`).
    let pi_ext = run_corpus("diffuse/pi-extension-rust-backend");
    let r83 = find_row(&pi_ext, "AGENTS.md", Some(83), Some(106))
        .expect("pi-extension-rust-backend AGENTS.md 83/106");
    assert!(
        r83.group.is_none(),
        "bare `.` must not form a peer group in AGENTS.md:83/106: {r83:?}"
    );
    let r91 = find_row(&pi_ext, "README.md", Some(91), Some(97))
        .expect("pi-extension-rust-backend README.md 91/97");
    assert!(
        r91.group.is_none(),
        "lone mid-sentence `golden` must not form a peer group in README.md:91/97: {r91:?}"
    );

    let rust_lt = run_corpus("diffuse/rust-lifetime-char");
    let r442 = find_row(
        &rust_lt,
        "crates/diffuse-core/src/cluster/render.rs",
        Some(442),
        None,
    )
    .expect("rust-lifetime-char render.rs old 442");
    assert_eq!(r442.kind, RowKind::Del);
    assert!(
        r442.group.is_none(),
        "bare `).` must not form a peer group in render.rs:442: {r442:?}"
    );

    let theme_toggle = run_corpus("diffuse/theme-light-toggle");
    let r267 = find_row(
        &theme_toggle,
        "crates/diffuse-render/src/theme.rs",
        Some(267),
        Some(273),
    )
    .expect("theme-light-toggle theme.rs 267/273");
    assert!(
        r267.group.is_none(),
        "bare `).` must not form a peer group in theme.rs:267/273: {r267:?}"
    );

    // 3. Lone mid-sentence noun (`scrollbar-grab-drag` `thumb` on deleted line
    //    291) must not relocate onto line 359.
    let sb = run_corpus("diffuse/scrollbar-grab-drag");
    let r291 = find_row(
        &sb,
        "crates/diffuse-tui/src/app/geometry.rs",
        Some(291),
        None,
    )
    .expect("scrollbar-grab-drag geometry.rs 291");
    assert!(
        !r291
            .runs
            .iter()
            .any(|run| run.kind == diffuse::core::merge::RunKind::MovedSrc),
        "deleted comment line 291 must not donate lone mid-sentence `thumb`: {r291:?}"
    );

    // 4. Fragmented Markdown rewrites (`diffuse-history-mid` CODE_STYLE.md:52
    //    and extension/pi/AGENTS.md:10) dissolve cleanly without peer groups,
    //    while genuine single-word boundary wrap (`diffcoord-anchoring`
    //    1405/1629 `them!)`) remains intact.
    let hist = run_corpus("diffuse/diffuse-history-mid");
    let r52 = find_row(&hist, "CODE_STYLE.md", Some(52), None)
        .expect("diffuse-history-mid CODE_STYLE.md old 52");
    assert_eq!(r52.kind, RowKind::Del);
    assert!(
        r52.group.is_none(),
        "dissolved CODE_STYLE.md:52 must not form a peer group: {r52:?}"
    );
    let r10 = find_row(&hist, "extension/pi/AGENTS.md", Some(10), None)
        .expect("diffuse-history-mid extension/pi/AGENTS.md old 10");
    assert_eq!(r10.kind, RowKind::Del);
    assert!(
        r10.group.is_none(),
        "stopword-only `and` must not form a peer group in extension/pi/AGENTS.md:10: {r10:?}"
    );

    let diffcoord = run_corpus("diffuse/diffcoord-anchoring");
    let r1405 = find_row(
        &diffcoord,
        "crates/diffuse-tui/src/app/notes/tests.rs",
        Some(1405),
        Some(1629),
    )
    .expect("diffcoord-anchoring notes/tests.rs 1405/1629");
    assert!(
        r1405
            .runs
            .iter()
            .any(|run| run.kind == diffuse::core::merge::RunKind::MovedSrc
                && run.text.contains("them")),
        "genuine boundary wrap `them!)` must remain relocated: {r1405:?}"
    );
}

/// Step 4 specification test: cross-`Diag` prose boundary-wrap folding,
/// paired-`Mod` comment-prefix `Ctx` preservation, and Stage 2 wholesale-bypass
/// common-token extraction rescue `scrollbar-grab-drag:290-292` (`. The thumb`)
/// and multi-line comment/Markdown wrap chains without `[-///-][+///+]` flashes
/// or skip-free code window leaks (`linenum-u32`).
#[test]
fn test_prose_boundary_wrap_folding_and_comment_prefix_preservation() {
    if !is_golden_initialized() {
        return;
    }

    let run_corpus = |name: &str| cached_pipeline_output(name).1;
    fn find_row<'a>(
        out: &'a PipelineOutput,
        path: &str,
        old_line: Option<u32>,
        new_line: Option<u32>,
    ) -> Option<&'a diffuse::core::wire::OutputRow> {
        let file = out.files.iter().find(|f| f.path == Path::new(path))?;
        file.hunks.iter().flat_map(|h| &h.rows).find(|r| {
            old_line.is_none_or(|ol| r.old_line == Some(ol))
                && new_line.is_none_or(|nl| r.new_line == Some(nl))
        })
    }
    let has_ctx_comment_prefix = |row: &diffuse::core::wire::OutputRow, marker: &str| {
        row.runs
            .iter()
            .any(|run| run.kind == diffuse::core::merge::RunKind::Ctx && run.text.contains(marker))
    };

    // 1. `scrollbar-grab-drag` `geometry.rs:290-292` -> `359-360`: `. The
    //    thumb` moves cleanly from 292 to 359, deleted line 291 stays 100% pure
    //    Del, and `///` stays Ctx on 292/360.
    let sb = run_corpus("diffuse/scrollbar-grab-drag");
    let geo = "crates/diffuse-tui/src/app/geometry.rs";
    let r290 = find_row(&sb, geo, Some(290), Some(359)).expect("geometry.rs 290/359");
    let r291 = find_row(&sb, geo, Some(291), None).expect("geometry.rs 291");
    let r292 = find_row(&sb, geo, Some(292), Some(360)).expect("geometry.rs 292/360");
    assert!(
        r290.runs
            .iter()
            .any(|r| r.kind == diffuse::core::merge::RunKind::MovedTgt
                && r.text.contains(". The thumb")),
        "359 must receive `. The thumb` as MovedTgt: {r290:?}"
    );
    assert!(
        r292.runs
            .iter()
            .any(|r| r.kind == diffuse::core::merge::RunKind::MovedSrc
                && r.text.contains(". The thumb")),
        "292 must donate `. The thumb` as MovedSrc: {r292:?}"
    );
    assert!(
        r291.runs
            .iter()
            .all(|r| r.kind == diffuse::core::merge::RunKind::Del),
        "deleted middle line 291 must stay pure Del: {r291:?}"
    );
    assert!(
        has_ctx_comment_prefix(r292, "///"),
        "292/360 must preserve `///` as Ctx: {r292:?}"
    );

    // 2. `diffcoord-anchoring` `notes.rs:110-113` (2x3) and `727-730` (4x3):
    //    wrapped phrases move cleanly and every Mod row preserves `///` as Ctx.
    let dc = run_corpus("diffuse/diffcoord-anchoring");
    let notes = "crates/diffuse-tui/src/app/notes.rs";
    let r110 = find_row(&dc, notes, Some(110), Some(111)).expect("notes.rs 110/111");
    let r111 = find_row(&dc, notes, Some(111), Some(112)).expect("notes.rs 111/112");
    assert!(
        r110.runs
            .iter()
            .any(|r| r.kind == diffuse::core::merge::RunKind::MovedSrc
                && r.text.contains("`is_current_line` is")),
        "110/111 must donate `` `is_current_line` is ``: {r110:?}"
    );
    assert!(
        has_ctx_comment_prefix(r111, "///"),
        "111/112 must preserve `///` as Ctx (no [-///-][+///+] flash): {r111:?}"
    );
    assert!(
        r111.runs
            .iter()
            .any(|r| r.kind == diffuse::core::merge::RunKind::MovedSrc
                && r.text.contains("background")),
        "111/112 must still donate `background (`Fixed(237)`).` to 113: {r111:?}"
    );

    let r728 = find_row(&dc, notes, Some(728), Some(734)).expect("notes.rs 728/734");
    let r729 = find_row(&dc, notes, Some(729), Some(735)).expect("notes.rs 729/735");
    assert!(
        r728.runs
            .iter()
            .any(|r| r.kind == diffuse::core::merge::RunKind::MovedSrc
                && r.text.contains("their target line display")),
        "728/734 must donate `their target line display`: {r728:?}"
    );
    assert!(
        has_ctx_comment_prefix(r728, "///") && has_ctx_comment_prefix(r729, "///"),
        "chained doc-comment Mod rows 728/734 and 729/735 must keep `///` as Ctx"
    );

    // 3. `pi-extension-rust-backend` `README.md:108-110` (3x3 Markdown wrap chain).
    let d26 = run_corpus("diffuse/pi-extension-rust-backend");
    let r108 = find_row(&d26, "README.md", Some(108), Some(122)).expect("README.md 108/122");
    assert!(
        r108.runs
            .iter()
            .any(|r| r.kind == diffuse::core::merge::RunKind::MovedSrc
                && r.text.contains("deliberate: it")),
        "README.md:108/122 must donate `deliberate: it`: {r108:?}"
    );

    // 4. Negative guard (`linenum-u32`): skip-free code `fold_multi_pair`
    //    blocks must remain ungrouped plain Mod rows.
    let ln = run_corpus("diffuse/linenum-u32");
    let r61 = find_row(
        &ln,
        "crates/diffuse-core/src/apply/tests.rs",
        Some(61),
        Some(61),
    )
    .expect("linenum-u32 apply/tests.rs 61/61");
    assert!(
        r61.group.is_none(),
        "skip-free code fold in linenum-u32:61 must not leak a peer group: {r61:?}"
    );
}

#[test]
fn test_scrollbar_grab_drag_dispatch_hunk_1_has_no_groups() {
    if !is_golden_initialized() {
        return;
    }
    let (_, output) = cached_pipeline_output("diffuse/scrollbar-grab-drag");
    let path = Path::new("crates/diffuse-tui/src/app/dispatch.rs");
    let file = output
        .files
        .iter()
        .find(|f| f.path == path)
        .expect("dispatch.rs in output");
    let hunk0 = &file.hunks[0];
    let r45 = hunk0
        .rows
        .iter()
        .find(|r| r.new_line == Some(45))
        .expect("line 45");
    assert_eq!(
        r45.group, None,
        "Row 45 (MouseScrollUp) must not be in a group"
    );
    let r53 = hunk0
        .rows
        .iter()
        .find(|r| r.new_line == Some(53))
        .expect("line 53");
    assert_eq!(
        r53.group, None,
        "Row 53 (MouseScrollDown) must not be in a group"
    );
    assert!(
        !hunk0.rows.iter().any(|r| r.group.is_some()),
        "Hunk 0 must not contain any spurious groups"
    );
}

#[test]
fn test_theme_scrollbar_palette_agents_md_tight_formation_no_hull() {
    if !is_golden_initialized() {
        return;
    }
    let (_, output) = cached_pipeline_output("diffuse/theme-scrollbar-palette");
    let file = output
        .files
        .iter()
        .find(|f| f.path == Path::new("AGENTS.md"))
        .expect("AGENTS.md in theme-scrollbar-palette");
    let hunk0 = &file.hunks[0];

    // Tight 2x1 formation for the relocated continuation (`old 18..=19` -> `new
    // 21`), replacing the retired factorizer's 4x4 hull.
    let mod18 = hunk0
        .rows
        .iter()
        .find(|r| r.old_line == Some(18) && r.new_line == Some(21))
        .expect("old 18 <-> new 21 Mod");
    assert_eq!(mod18.kind, RowKind::Mod);
    let g0 = mod18.group.expect("old 18 <-> new 21 in 2x1 formation");
    assert_eq!((g0.slot, g0.n, g0.m), (0, 2, 1));

    let del19 = hunk0
        .rows
        .iter()
        .find(|r| r.old_line == Some(19))
        .expect("old 19 Del");
    assert_eq!(del19.kind, RowKind::Del);
    let g1 = del19.group.expect("old 19 in 2x1 formation");
    assert_eq!((g1.id, g1.slot, g1.n, g1.m), (g0.id, 1, 2, 1));

    // All surrounding rewritten rows stay plain ungrouped adds/dels (no hull).
    for nl in [18u32, 19, 20, 22, 23, 24, 25] {
        let r = hunk0
            .rows
            .iter()
            .find(|r| r.new_line == Some(nl))
            .unwrap_or_else(|| panic!("new line {nl} present"));
        assert_eq!(r.kind, RowKind::Add, "new line {nl} must be plain Add");
        assert_eq!(
            r.group, None,
            "new line {nl} must not be absorbed into a hull"
        );
    }
    for ol in [20u32, 21, 22, 23] {
        let r = hunk0
            .rows
            .iter()
            .find(|r| r.old_line == Some(ol))
            .unwrap_or_else(|| panic!("old line {ol} present"));
        assert_eq!(r.kind, RowKind::Del, "old line {ol} must be plain Del");
        assert_eq!(
            r.group, None,
            "old line {ol} must not be absorbed into a hull"
        );
    }
}

#[test]
fn test_scrollbar_grab_drag_reference_formations_and_pairings() {
    if !is_golden_initialized() {
        return;
    }
    let (_, output) = cached_pipeline_output("diffuse/scrollbar-grab-drag");

    let file = |path: &str| {
        output
            .files
            .iter()
            .find(|f| f.path == Path::new(path))
            .unwrap_or_else(|| panic!("{path} missing from scrollbar-grab-drag"))
    };

    // 1. app.rs: two hunks, each a lone ungrouped field insertion.
    let app = file("crates/diffuse-tui/src/app.rs");
    assert_eq!(app.hunks.len(), 2);
    for (hi, h) in app.hunks.iter().enumerate() {
        let changed: Vec<_> = h.rows.iter().filter(|r| r.kind != RowKind::Ctx).collect();
        assert_eq!(
            changed.len(),
            1,
            "app.rs hunk {hi} must have one changed row"
        );
        assert_eq!(changed[0].kind, RowKind::Add);
        assert_eq!(changed[0].group, None);
    }

    // 2. command.rs: two 1x5 tuple-to-struct expansions with trailing comma
    //    relocated.
    let command = file("crates/diffuse-tui/src/command.rs");
    assert_eq!(command.hunks.len(), 1);
    for (gid, head_ol, head_nl) in [(1u32, 74u32, 74u32), (2u32, 75u32, 79u32)] {
        let members: Vec<_> = command.hunks[0]
            .rows
            .iter()
            .filter(|r| r.group.is_some_and(|g| g.id.0 == gid))
            .collect();
        assert_eq!(members.len(), 5, "command.rs group {gid} must be 1x5");
        assert_eq!(members[0].kind, RowKind::Mod);
        assert_eq!(
            (members[0].old_line, members[0].new_line),
            (Some(head_ol), Some(head_nl))
        );
        assert!(members[1..].iter().all(|r| r.kind == RowKind::Add));
        assert!(
            members[0]
                .runs
                .iter()
                .any(|run| run.kind == RunKind::MovedSrc && run.text == ","),
            "command.rs group {gid} slot 0 must relocate comma"
        );
        assert!(
            members[4]
                .runs
                .iter()
                .any(|run| run.kind == RunKind::MovedTgt && run.text == ","),
            "command.rs group {gid} slot 4 must receive comma"
        );
    }

    // 3. event.rs: both MouseScroll* calls stay single ungrouped Mod rows.
    let event = file("crates/diffuse-tui/src/event.rs");
    assert!(
        event.hunks[0].rows.iter().all(|r| r.group.is_none()),
        "event.rs must contain no groups"
    );
    for (ol, nl) in [(330u32, 332u32), (333u32, 335u32)] {
        let r = event.hunks[0]
            .rows
            .iter()
            .find(|r| r.old_line == Some(ol) && r.new_line == Some(nl))
            .unwrap_or_else(|| panic!("event.rs Mod {ol}->{nl} missing"));
        assert_eq!(r.kind, RowKind::Mod);
        assert_eq!(r.group, None);
    }

    // 4. dispatch.rs: Hunk 2 preserves 2x3 `let hit =`, 1x2 `self.vis_line =`,
    //    and 2x1 `is_on_scrollbar` inlining formations plus plain Mod for `}
    //    else {`.
    let dispatch = file("crates/diffuse-tui/src/app/dispatch.rs");
    let dh2 = &dispatch.hunks[1];
    assert!(dh2.rows.iter().any(|r| {
        r.kind == RowKind::Mod
            && r.old_line == Some(228)
            && r.new_line == Some(237)
            && r.group.is_some_and(|g| (g.n, g.m) == (2, 1))
    }));
    assert!(dh2.rows.iter().any(|r| {
        r.kind == RowKind::Mod
            && r.old_line == Some(246)
            && r.new_line == Some(239)
            && r.group.is_none()
    }));
    let hit_group: Vec<_> = dh2
        .rows
        .iter()
        .filter(|r| r.group.is_some_and(|g| (g.n, g.m) == (2, 3)))
        .collect();
    assert_eq!(hit_group.len(), 3, "dispatch.rs 2x3 let hit formation");
    let vis_group: Vec<_> = dh2
        .rows
        .iter()
        .filter(|r| r.group.is_some_and(|g| (g.n, g.m) == (1, 2)))
        .collect();
    assert_eq!(
        vis_group.len(),
        2,
        "dispatch.rs 1x2 self.vis_line formation"
    );

    // 5. geometry.rs: hull-free 5x2 `Some(` ... `)` enclosing frame in Hunk 1
    //    (with pure adds 238..=242 emitted ahead as plain Add rows), plus 2x1
    //    doc comment and 1x7 `scrollbar_scroll_for_row` signature expansion in
    //    Hunk 3.
    let geometry = file("crates/diffuse-tui/src/app/geometry.rs");
    for nl in 238u32..=242 {
        let r = geometry.hunks[0]
            .rows
            .iter()
            .find(|r| r.new_line == Some(nl))
            .unwrap_or_else(|| panic!("geometry.rs new line {nl} missing"));
        assert_eq!(
            r.kind,
            RowKind::Add,
            "geometry.rs new line {nl} must be plain Add"
        );
        assert_eq!(
            r.group, None,
            "geometry.rs new line {nl} must not be pulled into a hull"
        );
    }
    let gh1_group: Vec<_> = geometry.hunks[0]
        .rows
        .iter()
        .filter(|r| r.group.is_some_and(|g| (g.n, g.m) == (5, 2)))
        .collect();
    assert_eq!(
        gh1_group.len(),
        5,
        "geometry.rs Hunk 1 hull-free 5x2 Some(...) enclosing frame"
    );
    let gh1_moved_src: String = gh1_group
        .iter()
        .flat_map(|r| r.runs.iter())
        .filter(|run| run.kind == RunKind::MovedSrc)
        .map(|run| &*run.text)
        .collect();
    assert!(
        gh1_moved_src.contains("Some(")
            && gh1_moved_src.contains(".round()")
            && gh1_moved_src.contains(')'),
        "geometry.rs Hunk 1 5x2 frame must relocate Some(, .round(), and ): got {gh1_moved_src:?}"
    );
    let gh3_sig: Vec<_> = geometry.hunks[2]
        .rows
        .iter()
        .filter(|r| r.group.is_some_and(|g| (g.n, g.m) == (1, 7)))
        .collect();
    assert_eq!(
        gh3_sig.len(),
        7,
        "geometry.rs Hunk 3 1x7 signature expansion"
    );

    // 6. geometry/tests.rs: each kept `assert_eq!` (`0`, `73`, `1000`) pairs
    //    with its own call-body line inside a crisp 1x4 enclosing frame (three
    //    uniform 1x4 groups, zero criss-cross 2x4/3x4 groups), while the three
    //    deleted assertions (`old 389..=391`) stay plain ungrouped Del rows.
    let gtests = file("crates/diffuse-tui/src/app/geometry/tests.rs");
    let gt1 = &gtests.hunks[0];
    assert_eq!(
        gt1.rows
            .iter()
            .filter(|r| r.group.is_some_and(|g| (g.n, g.m) == (1, 4)))
            .count(),
        12,
        "geometry/tests.rs must form three uniform 1x4 assert_eq! formations"
    );
    for (ol, nl) in [(387u32, 424u32), (388u32, 428u32), (393u32, 433u32)] {
        let r = gt1
            .rows
            .iter()
            .find(|r| r.old_line == Some(ol) && r.new_line == Some(nl))
            .unwrap_or_else(|| panic!("geometry/tests.rs Mod {ol}->{nl} missing"));
        assert_eq!(r.kind, RowKind::Mod);
        assert!(r.group.is_some_and(|g| (g.n, g.m) == (1, 4)));
    }
    for ol in 389u32..=391 {
        let r = gt1
            .rows
            .iter()
            .find(|r| r.old_line == Some(ol))
            .unwrap_or_else(|| panic!("geometry/tests.rs deleted line {ol} missing"));
        assert_eq!(
            r.kind,
            RowKind::Del,
            "geometry/tests.rs old line {ol} must stay plain Del"
        );
        assert_eq!(
            r.group, None,
            "geometry/tests.rs old line {ol} must not be absorbed into a criss-cross group"
        );
    }
}

#[test]
fn fixture_dirs_match_loaded_content() {
    // The bin legs pass fixture/old and fixture/new straight to
    // --old-dir/--new-dir: the on-disk trees must match what load_fixture
    // reads into memory, with no hydration copy in between.
    if !is_golden_initialized() {
        eprintln!("tests/golden submodule is not initialized; skipping fixture dirs check");
        return;
    }
    let name = "diffuse/ansi-optimizer";
    let fixture = load_fixture(name);
    assert!(!fixture.new_content.is_empty() || !fixture.old_content.is_empty());
    let old_dir = fixture_old_dir(name).expect("ansi-optimizer has fixture/old");
    let new_dir = fixture_new_dir(name).expect("ansi-optimizer has fixture/new");
    for (path, expected) in &fixture.old_content {
        let actual = fs::read_to_string(old_dir.join(path))
            .unwrap_or_else(|e| panic!("fixture/old/{} must exist: {e}", path.display()));
        assert_eq!(
            actual.as_str(),
            expected.as_str(),
            "fixture/old/{} matches loaded old_content",
            path.display()
        );
    }
    for (path, expected) in &fixture.new_content {
        let actual = fs::read_to_string(new_dir.join(path))
            .unwrap_or_else(|e| panic!("fixture/new/{} must exist: {e}", path.display()));
        assert_eq!(
            actual.as_str(),
            expected.as_str(),
            "fixture/new/{} matches loaded new_content",
            path.display()
        );
    }
}

#[test]
fn test_golden_initialized_detection() {
    // Function-scoped TempDir: removed automatically when the test ends,
    // even on panic — unlike the previous manual `env::temp_dir()` path,
    // which lingered whenever cleanup was skipped.
    let tmp_dir = tempfile::tempdir().expect("tempdir for uninited detection test");
    let tmp = tmp_dir.path();

    // Nonexistent directory
    assert!(!is_golden_initialized_at(tmp));

    // Empty directory
    fs::create_dir_all(tmp).unwrap();
    assert!(!is_golden_initialized_at(tmp));

    // Directory with dummy file
    fs::write(tmp.join("README.md"), "hello").unwrap();
    assert!(!is_golden_initialized_at(tmp));

    // Directory with expected corpus fixture
    let corpus = tmp.join("diffuse/pi-extension-rust-backend");
    fs::create_dir_all(&corpus).unwrap();
    fs::write(corpus.join("meta.json"), "{}").unwrap();
    assert!(is_golden_initialized_at(tmp));

    // Verify uninitialized skip logic executes cleanly without panic
    assert!(!run_acceptance_test_impl(false, "test-corpus", 1));
    assert!(!run_binary_test_impl(false, "test-corpus"));
}

/// Ambient variables the golden binary legs must be immune to: the CLI
/// honors each of them, so a developer's shell exports would otherwise
/// rewrite the bytes under comparison (`COLUMNS` rewidths the row fills;
/// the theme indicators reselect the palette).
const HOSTILE_BIN_ENV: [(&str, &str); 4] = [
    ("COLUMNS", "179"),
    ("DIFFUSE_THEME", "light"),
    ("COLORFGBG", "0;15"),
    ("TERM_BACKGROUND", "light"),
];

/// Serializes ambient-environment mutation for
/// [`bin_spawn_ignores_hostile_ambient_env`]: process env is global, so the
/// hostile values are set, used, and restored while this lock is held. No
/// other test in this binary reads these keys (library legs pin the dark
/// theme and a fixed width), so the window is safe.
static BIN_ENV_GUARD: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

/// The bin legs must render byte-identical output no matter what the ambient
/// shell exports: hostile values are installed into the *process*
/// environment (exactly what an inherited ambient environment looks like to
/// the child) and the raw leg for one corpus must still match its golden.
#[test]
fn bin_spawn_ignores_hostile_ambient_env() {
    if is_generating() {
        eprintln!("skipping bin_spawn_ignores_hostile_ambient_env during golden regen");
        return;
    }
    if !is_golden_initialized() {
        eprintln!(
            "tests/golden submodule is not initialized; skipping bin_spawn_ignores_hostile_ambient_env"
        );
        return;
    }
    let _guard = BIN_ENV_GUARD.lock().unwrap();
    let saved: Vec<(&str, Option<std::ffi::OsString>)> = HOSTILE_BIN_ENV
        .iter()
        .map(|(key, _)| (*key, env::var_os(key)))
        .chain(std::iter::once((
            "RUST_BACKTRACE",
            env::var_os("RUST_BACKTRACE"),
        )))
        .collect();
    // `RUST_BACKTRACE` is diagnostics-only (child panic paths); it must pass
    // through the scrub below, so set it to prove the passthrough arm runs.
    unsafe {
        for (key, val) in HOSTILE_BIN_ENV {
            env::set_var(key, val);
        }
        env::set_var("RUST_BACKTRACE", "1");
    }
    let name = "synthetic/untracked-files";
    let fixture = load_fixture(name);
    let old_dir = fixture_old_dir(name);
    let new_dir = fixture_new_dir(name);
    let diff_text = Arc::clone(&fixture.diff);
    let mut cmd = hermetic_bin_cmd();
    cmd.arg("parse")
        .arg("--raw")
        .arg("--color=always")
        .arg("--theme")
        .arg("dark");
    if let Some(ref notes_path) = fixture.notes_file {
        cmd.arg("--notes-file").arg(notes_path);
    }
    if let Some(ref repo_key) = fixture.repo_key {
        cmd.arg("--repo-key").arg(repo_key);
    }
    if let Some(ref rev_key) = fixture.rev_key {
        cmd.arg("--rev-key").arg(rev_key);
    }
    if let Some(ref old_dir) = old_dir {
        cmd.arg("--old-dir").arg(old_dir);
    }
    if let Some(ref new_dir) = new_dir {
        cmd.arg("--new-dir").arg(new_dir);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the diffuse binary in --raw mode (hermetic env test)");
    let mut stdin = child.stdin.take().expect("stdin");
    let writer_thread = thread::spawn(move || {
        let _ = stdin.write_all(diff_text.as_bytes());
        let _ = stdin.flush();
        drop(stdin);
    });
    let out = child.wait_with_output().expect("wait for the bin");
    let _ = writer_thread.join();
    unsafe {
        for (key, prev) in saved {
            match prev {
                Some(val) => env::set_var(key, val),
                None => env::remove_var(key),
            }
        }
    }
    assert!(
        out.status.success(),
        "[{name}] the bin exited non-zero in raw mode: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let bin_raw = String::from_utf8_lossy(&out.stdout);
    let raw_path = expected_pager_render_path(name, "raw");
    let expected_bytes = read_expected_bytes(&raw_path, &format!("{name} raw pager render"));
    if !raw_matches_encoded_sgr(bin_raw.as_bytes(), &expected_bytes) {
        let actual_encoded = encode_sgr(&bin_raw);
        let expected_encoded = String::from_utf8_lossy(&expected_bytes);
        print_render_diff(
            &format!("{name}.pager.render.raw (hermetic env)"),
            &actual_encoded,
            &expected_encoded,
        );
        panic!(
            "[{name}] bin raw output changed under hostile ambient env ({}); the harness spawn is not hermetic. See render diff above.",
            raw_path.display()
        );
    }
}

#[test]
fn test_format_structure_diff_reports_enclosing_file_and_hunk() {
    let expected = "\
=== src/a.rs ===
@@ -1,3 +1,3 @@
    1    1  │fn main() {
    2    2 ~│    let [-x][+y] = 1;
    3    3  │}
";
    let actual = "\
=== src/a.rs ===
@@ -1,3 +1,3 @@
    1    1  │fn main() {
    2      -│    let x = 1;
         2 +│    let y = 1;
    3    3  │}
";
    let diff = format_structure_diff("demo", actual, expected);
    assert!(
        diff.contains("=== src/a.rs ==="),
        "must report enclosing file header:\n{diff}"
    );
    assert!(
        diff.contains("@@ -1,3 +1,3 @@"),
        "must report enclosing hunk header:\n{diff}"
    );
    assert!(
        diff.contains("demo/expect/structure.txt (expected)")
            && diff.contains("demo/expect/structure.txt (actual)"),
        "must label diff with structure.txt paths:\n{diff}"
    );
    assert!(
        diff.contains("EXP:     2    2 ~│    let [-x][+y] = 1;")
            && diff.contains("ACT:     2      -│    let x = 1;"),
        "must show first mismatch line:\n{diff}"
    );

    // Trailing-line mismatch when one side is a prefix of the other.
    let shorter = "=== src/a.rs ===\n@@ -1,1 +1,1 @@\n    1    1  │ok\n";
    let longer = "=== src/a.rs ===\n@@ -1,1 +1,1 @@\n    1    1  │ok\n    2    2  │extra\n";
    let len_diff = format_structure_diff("demo", longer, shorter);
    assert!(
        len_diff.contains("First mismatch at line 4")
            && len_diff.contains("EXP: <EOF>")
            && len_diff.contains("ACT:     2    2  │extra"),
        "must report EOF mismatch clearly:\n{len_diff}"
    );
}

#[test]
fn test_whole_symbol_residual_and_stage1_locality_golden() {
    if !is_golden_initialized() {
        return;
    }

    let run_corpus = |name: &str| cached_pipeline_output(name).1;
    fn find_row<'a>(
        out: &'a PipelineOutput,
        path: &str,
        old_line: Option<u32>,
        new_line: Option<u32>,
    ) -> Option<&'a OutputRow> {
        let file = out.files.iter().find(|f| f.path == Path::new(path))?;
        file.hunks.iter().flat_map(|h| &h.rows).find(|r| {
            old_line.is_none_or(|ol| r.old_line == Some(ol))
                && new_line.is_none_or(|nl| r.new_line == Some(nl))
        })
    }

    // 1. `scrollbar-grab-drag` `dispatch.rs:227` -> `228/237`: whole-symbol
    //    residual conservation admits the deleted `let scrollbar_seek =
    //    is_on_scrollbar;` line, Stage 1 refuses to evict `if` into `Del+Add`,
    //    and Stage 2 relocates `is_on_scrollbar` cleanly while preserving `if`
    //    and `{` as `Ctx`.
    let sb = run_corpus("diffuse/scrollbar-grab-drag");
    let r227 = find_row(
        &sb,
        "crates/diffuse-tui/src/app/dispatch.rs",
        Some(227),
        None,
    )
    .expect("scrollbar-grab-drag dispatch.rs 227");
    let r228 = find_row(
        &sb,
        "crates/diffuse-tui/src/app/dispatch.rs",
        Some(228),
        Some(237),
    )
    .expect("scrollbar-grab-drag dispatch.rs 228/237");
    assert!(
        r227.group.is_some()
            && r228.group.is_some()
            && r227.group.map(|g| g.id) == r228.group.map(|g| g.id),
        "227 and 228/237 must share a peer group: r227={r227:?}, r228={r228:?}"
    );
    assert!(
        r227.runs
            .iter()
            .any(|run| run.kind == RunKind::MovedSrc && run.text == "is_on_scrollbar"),
        "227 must donate `is_on_scrollbar` as MovedSrc: {r227:?}"
    );
    assert!(
        r228.runs
            .iter()
            .any(|run| run.kind == RunKind::MovedTgt && run.text == "is_on_scrollbar"),
        "228/237 must receive `is_on_scrollbar` as MovedTgt: {r228:?}"
    );
    assert!(
        r228.runs
            .iter()
            .any(|run| run.kind == RunKind::Ctx && run.text.contains("if ")),
        "228/237 must preserve `if ` as same-slot Ctx: {r228:?}"
    );

    // 2. `diffcoord-anchoring` `721` / `722/718`: clipped subword `coord`
    //    inside `flat_row_coord` must not falsely relocate to
    //    `format!(...{coord})`.
    let dc = run_corpus("diffuse/diffcoord-anchoring");
    let r721 = find_row(&dc, "crates/diffuse-tui/src/app/render.rs", Some(721), None)
        .expect("diffcoord-anchoring app/render.rs 721");
    assert!(
        r721.group.is_none() && !r721.runs.iter().any(|run| run.kind == RunKind::MovedSrc),
        "721 must not falsely donate clipped subword `coord`: {r721:?}"
    );

    // 3. `diffuse-history-mid` `29/31`: Stage 1 locality fallback preserves `=>
    //    RowKind::Ctx,` as Ctx while relocating `RowKind::Sep ` from line 30.
    let hist = run_corpus("diffuse/diffuse-history-mid");
    let r29 = find_row(
        &hist,
        "crates/diffuse-core/src/parse/mod.rs",
        Some(29),
        Some(31),
    )
    .expect("diffuse-history-mid parse/mod.rs 29/31");
    let r29_ctx: String = r29
        .runs
        .iter()
        .filter(|run| run.kind == RunKind::Ctx)
        .map(|run| &*run.text)
        .collect();
    assert!(
        r29_ctx.ends_with("=> RowKind::Ctx,")
            && !r29.runs.iter().any(|run| run.kind == RunKind::Del),
        "29/31 must preserve `=> RowKind::Ctx,` as Ctx without evicting it: {r29:?}"
    );

    // 4. `container-compatibility` `675/709`: zero-move dissolved window emits
    //    clean canonical 1D runs (`Ctx(",")` instead of `Del(",") + Add(",")`).
    let cc = run_corpus("diffuse/container-compatibility");
    let r675 = find_row(
        &cc,
        "crates/diffuse-core/src/token.rs",
        Some(675),
        Some(709),
    )
    .expect("container-compatibility token.rs 675/709");
    assert!(
        r675.runs
            .iter()
            .any(|run| run.kind == RunKind::Ctx && run.text == ","),
        "675/709 must keep trailing `,` as Ctx via 1D re-emission: {r675:?}"
    );
}

#[test]
fn test_subword_only_multi_island_pairs_dissolve_golden() {
    if !is_golden_initialized() {
        return;
    }

    let run_corpus = |name: &str| cached_pipeline_output(name).1;
    fn find_row<'a>(
        out: &'a PipelineOutput,
        path: &str,
        old_line: Option<u32>,
        new_line: Option<u32>,
    ) -> Option<&'a OutputRow> {
        let file = out.files.iter().find(|f| f.path == Path::new(path))?;
        file.hunks.iter().flat_map(|h| &h.rows).find(|r| {
            old_line.is_none_or(|ol| r.old_line == Some(ol))
                && new_line.is_none_or(|nl| r.new_line == Some(nl))
        })
    }

    // 1. `expanded-diff-badge`: cross-indent partial-subword matches in
    //    `ratatui.rs` (`self.expanded_mods.len()` vs `expanded_diff,`) dissolve
    //    into plain `Del` + `Add`, while equal-indent field renames with
    //    structural punctuation (`status.rs:19`) stay paired as `Mod`.
    let edb = run_corpus("diffuse/expanded-diff-badge");
    for (ol, nl) in [(178, 177), (317, 311)] {
        let del = find_row(
            &edb,
            "crates/diffuse-tui/src/app/render/ratatui.rs",
            Some(ol),
            None,
        )
        .expect("ratatui.rs old branch row");
        assert_eq!(del.kind, RowKind::Del, "ratatui.rs:{ol} must be plain Del");
        assert!(
            del.group.is_none(),
            "ratatui.rs:{ol} must not form a peer group"
        );
        let add = find_row(
            &edb,
            "crates/diffuse-tui/src/app/render/ratatui.rs",
            None,
            Some(nl),
        )
        .expect("ratatui.rs new shorthand field row");
        assert_eq!(add.kind, RowKind::Add, "ratatui.rs:{nl} must be plain Add");
        assert!(
            add.group.is_none(),
            "ratatui.rs:{nl} must not form a peer group"
        );
    }
    let status_mod = find_row(
        &edb,
        "crates/diffuse-tui/src/view/header/status.rs",
        Some(19),
        Some(19),
    )
    .expect("status.rs:19 must stay paired");
    assert_eq!(status_mod.kind, RowKind::Mod);

    // 2. `theme-scrollbar-palette`: cross-indent `y: area.y,` inside `Rect { …
    //    }` must not greedily pair with `main_area`.
    let tsp = run_corpus("diffuse/theme-scrollbar-palette");
    let rect_y = find_row(
        &tsp,
        "crates/diffuse-tui/src/app/render.rs",
        Some(507),
        None,
    )
    .expect("render.rs:507");
    assert_eq!(rect_y.kind, RowKind::Del);
    let main_area = find_row(
        &tsp,
        "crates/diffuse-tui/src/app/render.rs",
        None,
        Some(550),
    )
    .expect("render.rs:550");
    assert_eq!(main_area.kind, RowKind::Add);

    // 3. `diffcoord-anchoring`: equal-indent bare-subword `if joined != *source
    //    {` must not pair across 55 lines with `.original_source_rows`.
    let dc = run_corpus("diffuse/diffcoord-anchoring");
    let joined_if = find_row(
        &dc,
        "crates/diffuse-core/src/notes/anchor.rs",
        Some(581),
        None,
    )
    .or_else(|| {
        dc.files
            .iter()
            .flat_map(|f| f.hunks.iter().flat_map(|h| &h.rows))
            .find(|r| r.old_line == Some(581) && r.old_text().contains("if joined != *source {"))
    })
    .expect("diffcoord-anchoring line 581");
    assert_eq!(joined_if.kind, RowKind::Del);

    // 4. `diffuse-history-mid`: rejecting `.text()` vs `- add_text` lets `let
    //    leading = r` pair with `let leading = &add_text[..leading_len];`.
    let hist = run_corpus("diffuse/diffuse-history-mid");
    let leading_pair = hist
        .files
        .iter()
        .flat_map(|f| f.hunks.iter().flat_map(|h| &h.rows))
        .find(|r| r.old_line == Some(219) && r.new_line == Some(245));
    assert!(
        leading_pair.is_some_and(|r| r.kind == RowKind::Mod),
        "diffuse-history-mid 219 must pair with 245 (`let leading = &add_text[..leading_len];`)"
    );
}

#[test]
fn test_non_leading_whitespace_affix_peel_golden() {
    if !is_golden_initialized() {
        return;
    }

    let (_, out) = cached_pipeline_output("diffuse/pi-extension-rust-backend");

    // ASCII diagram row 31: shared leading space after `theme` and shared 7
    // trailing padding spaces before `│` stay `Ctx` instead of being
    // struck/added.
    let row31 = out
        .files
        .iter()
        .flat_map(|f| f.hunks.iter().flat_map(|h| &h.rows))
        .find(|r| {
            r.old_line == Some(31)
                && r.new_line == Some(31)
                && r.new_text().contains("later) — row assembly, theme")
        })
        .expect("pi-extension-rust-backend row 31");
    let rendered = row31.to_string();
    assert!(
        rendered.contains("theme [-application,][+   ]       │"),
        "shared leading & trailing whitespace must peel to Ctx: {rendered}"
    );
}

#[test]
fn test_peer_group_slots_and_display_closing_corner_golden() {
    if !is_golden_initialized() {
        return;
    }

    let (_, out) = cached_pipeline_output("diffuse/scrollbar-grab-drag");

    let mut groups_checked = 0usize;
    for file in &out.files {
        for hunk in &file.hunks {
            let mut i = 0usize;
            while i < hunk.rows.len() {
                let Some(first_g) = hunk.rows[i].group else {
                    i += 1;
                    continue;
                };
                let start = i;
                while i < hunk.rows.len() && hunk.rows[i].group.map(|g| g.id) == Some(first_g.id) {
                    i += 1;
                }
                let members = &hunk.rows[start..i];
                let expected_slots = members.len();
                assert!(expected_slots >= 2, "peer group must span >= 2 slots");
                for (idx, row) in members.iter().enumerate() {
                    let g = row.group.expect("member has group");
                    assert_eq!(g.slot, idx, "contiguous 0-based slot");
                    assert_eq!(
                        g.slots, expected_slots,
                        "PeerGroup.slots matches member count"
                    );
                    let rendered = row.to_string();
                    let expected_rail = if idx == 0 {
                        '┌'
                    } else if idx + 1 == expected_slots {
                        '└'
                    } else {
                        '│'
                    };
                    // Gutter format is `{rail}{old:>4} {new:>4} {icon}│...`:
                    // the peer-group rail occupies column 0, followed by the
                    // ASCII line-number columns, the row icon, and `'│'`.
                    let mut chars = rendered.chars();
                    let rail_char = chars.next().expect("formatted gutter has rail");
                    let (gutter_rest, _body) = chars
                        .as_str()
                        .split_once('│')
                        .expect("formatted gutter has separator");
                    let mut gutter_chars = gutter_rest.chars();
                    let icon = gutter_chars.next_back().expect("formatted gutter has icon");
                    assert!(
                        matches!(icon, ' ' | '~' | '-' | '+' | '<' | '>'),
                        "expected row icon before separator: {rendered}"
                    );
                    assert!(
                        gutter_chars
                            .as_str()
                            .chars()
                            .all(|c| c.is_ascii_digit() || c == ' '),
                        "expected only ASCII digits and spaces between rail and icon: {rendered}"
                    );
                    assert_eq!(
                        rail_char, expected_rail,
                        "row idx {idx}/{expected_slots} must render `{expected_rail}`: {rendered}"
                    );
                }
                groups_checked += 1;
            }
        }
    }
    assert!(
        groups_checked > 0,
        "scrollbar-grab-drag must contain at least one peer group"
    );
}

#[test]
fn test_side_by_side_pager_paints_ctx_bg_on_blank_panes_and_divider_golden() {
    if !is_golden_initialized() {
        return;
    }

    let (_, out) = cached_pipeline_output("diffuse/expanded-diff-badge");

    for (name, theme, expected_bg) in [
        (
            "dark",
            diffuse::render::theme::DiffuseTheme::dark(),
            "\x1b[48;5;233m",
        ),
        (
            "light",
            diffuse::render::theme::DiffuseTheme::light(),
            "\x1b[48;2;250;250;250m",
        ),
    ] {
        let rendered = diffuse::render::diff::render_pipeline_output_with_all_options(
            &out, &theme, true, 120, None, None, true,
        );
        // Find a Del-only split row (`expanded_mods_count` has a blank right
        // pane).
        let del_line = rendered
            .lines()
            .find(|l| l.contains("expanded_mods_count"))
            .expect("expanded-diff-badge must contain Del row `expanded_mods_count`");
        let body = del_line
            .trim_end_matches("\x1b[0m")
            .trim_end_matches("\x1b[49m");
        assert!(
            !body.contains("\x1b[49m"),
            "[{name}] split pager row must not reset bg to terminal default mid-line: {del_line:?}"
        );
        let (before_div, after_div) = body
            .rsplit_once('│')
            .expect("split row must contain center divider");
        assert!(
            before_div.contains(expected_bg),
            "[{name}] center divider and blank right pane must paint theme ctx canvas bg ({expected_bg:?}): {del_line:?}"
        );
        assert!(
            after_div.trim_start_matches("\x1b[39m").trim().is_empty(),
            "[{name}] blank opposing pane must remain on ctx canvas bg without resets: {after_div:?}"
        );
    }
}

#[test]
fn test_mdl_dissolves_fragmented_agents_md_and_prevents_fallback_pair() {
    if !is_golden_initialized() {
        return;
    }

    let (_, out) = cached_pipeline_output("diffuse/theme-scrollbar-palette");
    let file = out
        .files
        .iter()
        .find(|f| f.path == Path::new("AGENTS.md"))
        .expect("AGENTS.md in theme-scrollbar-palette");
    let hunk2 = &file.hunks[2];

    // Rewritten step 5 (`old 113..=115` -> `new 117..=120`) must stay cleanly
    // unpaired as 3 Dels + 4 Adds (neither 113/117 nor fallback 113/119).
    for ol in [113u32, 114, 115] {
        let r = hunk2
            .rows
            .iter()
            .find(|r| r.old_line == Some(ol))
            .unwrap_or_else(|| panic!("old line {ol} present"));
        assert_eq!(r.kind, RowKind::Del, "old line {ol} must be plain Del");
        assert_eq!(r.new_line, None);
    }
    for nl in [117u32, 118, 119, 120] {
        let r = hunk2
            .rows
            .iter()
            .find(|r| r.new_line == Some(nl))
            .unwrap_or_else(|| panic!("new line {nl} present"));
        assert_eq!(r.kind, RowKind::Add, "new line {nl} must be plain Add");
        assert_eq!(r.old_line, None);
    }

    // Fragmented conventions bullet (`old 133` vs `new 138`) must also
    // dissolve, while genuine coherent edits (`118/123`, `124/129`, `134/140`)
    // stay Mod.
    let del133 = hunk2
        .rows
        .iter()
        .find(|r| r.old_line == Some(133))
        .expect("old line 133");
    assert_eq!(del133.kind, RowKind::Del);
    let add138 = hunk2
        .rows
        .iter()
        .find(|r| r.new_line == Some(138))
        .expect("new line 138");
    assert_eq!(add138.kind, RowKind::Add);

    for (ol, nl) in [(118u32, 123u32), (124, 129), (134, 140)] {
        let m = hunk2
            .rows
            .iter()
            .find(|r| r.old_line == Some(ol) && r.new_line == Some(nl))
            .unwrap_or_else(|| panic!("coherent pair ({ol}, {nl}) must stay Mod"));
        assert_eq!(m.kind, RowKind::Mod);
    }
}

#[test]
fn test_rust_raw_hash_string_classified_whole_in_golden() {
    if !is_golden_initialized() {
        return;
    }

    use diffuse::syntax::color::TokenColor;

    let (_, out) = cached_pipeline_output("diffuse/diffcoord-anchoring");
    let file = out
        .files
        .iter()
        .find(|f| f.path == Path::new("crates/diffuse-core/src/notes/tests.rs"))
        .expect("crates/diffuse-core/src/notes/tests.rs in diffcoord-anchoring");
    let row = file
        .hunks
        .iter()
        .flat_map(|h| &h.rows)
        .find(|r| r.new_line == Some(944))
        .expect("new line 944 (plain_json raw string) in diffcoord-anchoring");

    let expected_lit = r##"r#"{"id":"n2","file":"lib.rs","location":{"kind":"line","coord":{"newLineNum":5}},"text":"hi","createdAt":500}"#"##;
    let new_line = row.new_text();
    let lit_start = new_line
        .find(expected_lit)
        .unwrap_or_else(|| panic!("expected raw string literal in {new_line:?}"));
    let lit_end = lit_start + expected_lit.len();

    let mut pos = 0usize;
    let mut covered = 0usize;
    for run in &row.runs {
        if matches!(run.kind, RunKind::Del | RunKind::MovedSrc) {
            continue;
        }
        let end = pos + run.text.len();
        if end > lit_start && pos < lit_end {
            assert_eq!(
                run.color,
                TokenColor::String,
                "run {:?} inside raw hash string must be TokenColor::String (row runs: {:?})",
                run.text,
                row.runs
            );
            covered += end.min(lit_end) - pos.max(lit_start);
        }
        pos = end;
    }
    assert_eq!(covered, expected_lit.len());
}

#[test]
fn test_makefile_highlighting_in_calcus_golden() {
    if !is_golden_initialized() {
        return;
    }

    use diffuse::syntax::color::TokenColor;

    let (_, out) = cached_pipeline_output("calcus/c-5");
    let file = out
        .files
        .iter()
        .find(|f| f.path == Path::new("c/Makefile"))
        .expect("c/Makefile in calcus/c-5");

    let find_row = |needle: &str| {
        file.hunks
            .iter()
            .flat_map(|h| &h.rows)
            .find(|r| r.new_text().contains(needle))
            .unwrap_or_else(|| panic!("row containing {needle:?} in c/Makefile"))
    };

    let has_colored = |row: &OutputRow, text: &str, color: TokenColor| {
        let new_line = row.new_text();
        let Some(span_start) = new_line.find(text) else {
            return false;
        };
        let span_end = span_start + text.len();
        let mut pos = 0usize;
        let mut covered = 0usize;
        for r in &row.runs {
            if matches!(r.kind, RunKind::Del | RunKind::MovedSrc) {
                continue;
            }
            let end = pos + r.text.len();
            if end > span_start && pos < span_end {
                if r.color != color {
                    return false;
                }
                covered += end.min(span_end) - pos.max(span_start);
            }
            pos = end;
        }
        covered == text.len()
    };

    let obj_dir = find_row("OBJ_DIR := $(BUILD_DIR)/obj");
    assert!(has_colored(obj_dir, "OBJ_DIR", TokenColor::Type));
    assert!(has_colored(obj_dir, ":=", TokenColor::Operator));
    assert!(has_colored(obj_dir, "BUILD_DIR", TokenColor::Type));

    let lib_objs = find_row("LIB_OBJS := $(patsubst $(SRC_DIR)/%.c,$(OBJ_DIR)/%.o,$(LIB_SRCS))");
    assert!(has_colored(lib_objs, "LIB_OBJS", TokenColor::Type));
    assert!(has_colored(lib_objs, "patsubst", TokenColor::Function));
    assert!(has_colored(lib_objs, "SRC_DIR", TokenColor::Type));
    assert!(has_colored(lib_objs, "OBJ_DIR", TokenColor::Type));
    assert!(has_colored(lib_objs, "LIB_SRCS", TokenColor::Type));

    let phony = find_row(".PHONY: all test unit acceptance clean");
    assert!(has_colored(phony, ".PHONY", TokenColor::Attribute));

    let all_target = find_row("all: $(BIN)");
    assert!(has_colored(all_target, "all", TokenColor::Function));
    assert!(has_colored(all_target, "BIN", TokenColor::Type));

    let compile = find_row("$(CC) $(CFLAGS) -I$(SRC_DIR) -c -o $@ $<");
    for var in ["CC", "CFLAGS", "SRC_DIR", "$@"] {
        assert!(
            has_colored(compile, var, TokenColor::Type),
            "expected {var:?} as Type in {compile:?}"
        );
    }
    assert!(
        has_colored(compile, "$<", TokenColor::Type),
        "expected `$<` as Type in {compile:?}"
    );
}

#[test]
fn test_python_highlighting_in_calcus_golden() {
    if !is_golden_initialized() {
        return;
    }

    use diffuse::syntax::color::TokenColor;

    let (_, out) = cached_pipeline_output("calcus/python-5");
    let find_file = |path: &str| {
        out.files
            .iter()
            .find(|f| f.path == Path::new(path))
            .unwrap_or_else(|| panic!("{path} in calcus/python-5"))
    };
    fn find_row<'a>(file: &'a OutputFile, needle: &str) -> &'a OutputRow {
        file.hunks
            .iter()
            .flat_map(|h| &h.rows)
            .find(|r| r.new_text().contains(needle))
            .unwrap_or_else(|| panic!("row containing {needle:?} in {}", file.path.display()))
    }

    let eval_file = find_file("python/calcus/evaluator.py");
    let match_row = find_row(eval_file, "match expr:");
    assert!(
        match_row
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Keyword && r.text.trim() == "match"),
        "expected `match` keyword in {match_row:?}"
    );
    let case_row = find_row(eval_file, "case NumberLit");
    assert!(
        case_row
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Keyword && r.text.trim() == "case"),
        "expected `case` keyword in {case_row:?}"
    );
    let fstr_row = find_row(eval_file, r#"f"unknown identifier {name!r}""#);
    assert!(
        fstr_row
            .runs
            .iter()
            .any(|r| r.color == TokenColor::String && r.text == r#"f"unknown identifier {name!r}""#),
        "expected whole f-string as single String token in {fstr_row:?}"
    );

    let fmt_file = find_file("python/calcus/formatter.py");
    let fmt_fstr = find_row(fmt_file, r#"f'{{"expr":{escaped_expr},"real":{real_num},'"#);
    assert!(
        fmt_fstr.runs.iter().any(|r| r.color == TokenColor::String
            && r.text == r#"f'{{"expr":{escaped_expr},"real":{real_num},'"#),
        "expected single-quoted f-string as single String token in {fmt_fstr:?}"
    );

    let ast_file = find_file("python/calcus/ast_nodes.py");
    let expr_alias = find_row(ast_file, "type Expr =");
    assert!(
        expr_alias
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Keyword && r.text.trim() == "type"),
        "expected `type` alias keyword in {expr_alias:?}"
    );
    let builtin_alias = find_row(eval_file, "type BuiltinFn =");
    assert!(
        builtin_alias
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Keyword && r.text.trim() == "type"),
        "expected `type` alias keyword in {builtin_alias:?}"
    );
}

#[test]
fn test_typescript_keywords_in_calcus_golden() {
    if !is_golden_initialized() {
        return;
    }

    use diffuse::syntax::color::TokenColor;

    let (_, out) = cached_pipeline_output("calcus/typescript-4");
    let ts_file = out
        .files
        .iter()
        .find(|f| f.path == Path::new("typescript/calcus.ts"))
        .expect("typescript/calcus.ts in calcus/typescript-4");

    fn find_row<'a>(file: &'a OutputFile, needle: &str) -> &'a OutputRow {
        file.hunks
            .iter()
            .flat_map(|h| &h.rows)
            .find(|r| r.new_text().contains(needle))
            .unwrap_or_else(|| panic!("row containing {needle:?} in {}", file.path.display()))
    }

    let type_row = find_row(ts_file, "export type TokenKind =");
    assert!(
        type_row.runs.iter().any(|r| {
            !matches!(r.kind, RunKind::Del | RunKind::MovedSrc)
                && r.color == TokenColor::Keyword
                && r.text.trim() == "export type"
        }),
        "expected `export type` as Keyword in {type_row:?}"
    );

    let ro_row = find_row(ts_file, "readonly re: number;");
    assert!(
        ro_row
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Keyword && r.text.trim() == "readonly"),
        "expected `readonly` as Keyword in {ro_row:?}"
    );
    assert!(
        ro_row
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Type && r.text.trim() == "number"),
        "expected `number` as Type in {ro_row:?}"
    );

    let iface_row = find_row(ts_file, "export interface ImagLit {");
    assert!(
        iface_row
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Keyword && r.text.trim() == "export interface"),
        "expected `export interface` as Keyword in {iface_row:?}"
    );
}

#[test]
fn test_calcus_typescript_expr_union_reflow() {
    if !is_golden_initialized() {
        return;
    }

    let (_, out) = cached_pipeline_output("calcus/typescript-4");
    let ts_file = out
        .files
        .iter()
        .find(|f| f.path == Path::new("typescript/calcus.ts"))
        .expect("typescript/calcus.ts in calcus/typescript-4");

    let (hunk, head) = ts_file
        .hunks
        .iter()
        .find_map(|h| {
            h.rows
                .iter()
                .find(|r| r.old_line == Some(208))
                .map(|r| (h, r))
        })
        .expect("ol 208 in typescript/calcus.ts");
    let all_rows: Vec<&OutputRow> = hunk.rows.iter().collect();
    assert_eq!(head.new_line, Some(320));
    let head_group = head
        .group
        .expect("ol 208 should anchor a 1×7 peer reflow group");
    assert_eq!(head_group.slot, 0);
    assert_eq!(head_group.slots, 7);
    assert_eq!(head_group.n, 1);
    assert_eq!(head_group.m, 7);

    let group_rows: Vec<&OutputRow> = all_rows
        .iter()
        .copied()
        .filter(|r| r.group.map(|g| g.id) == Some(head_group.id))
        .collect();
    assert_eq!(group_rows.len(), 7);
    let new_lines: Vec<Option<u32>> = group_rows.iter().map(|r| r.new_line).collect();
    assert_eq!(
        new_lines,
        vec![
            Some(320),
            Some(321),
            Some(322),
            Some(323),
            Some(324),
            Some(325),
            Some(326),
        ]
    );

    let moved_src_text: String = head
        .runs
        .iter()
        .filter(|r| r.kind == RunKind::MovedSrc)
        .map(|r| r.text.as_str())
        .collect();
    for tok in ["NumberLit", "IdentRef", "UnaryOp", "BinaryOp", "CallExpr"] {
        assert!(
            moved_src_text.contains(tok),
            "expected MovedSrc on ol 208 to contain {tok:?}, got {moved_src_text:?}"
        );
    }

    for (nl, tok) in [
        (321u32, "NumberLit"),
        (323, "IdentRef"),
        (324, "UnaryOp"),
        (325, "BinaryOp"),
        (326, "CallExpr"),
    ] {
        let row = group_rows
            .iter()
            .copied()
            .find(|r| r.new_line == Some(nl))
            .unwrap();
        let moved_tgt_text: String = row
            .runs
            .iter()
            .filter(|r| r.kind == RunKind::MovedTgt)
            .map(|r| r.text.as_str())
            .collect();
        assert!(
            moved_tgt_text.contains(tok),
            "expected MovedTgt on nl {nl} to contain {tok:?}, got {moved_tgt_text:?}"
        );
    }

    let imag_row = group_rows
        .iter()
        .copied()
        .find(|r| r.new_line == Some(322))
        .unwrap();
    assert_eq!(imag_row.kind, RowKind::Add);
    assert!(
        imag_row.runs.iter().all(|r| r.kind != RunKind::MovedTgt),
        "inserted ImagLit arm must stay pure Add runs inside the group: {imag_row:?}"
    );

    for ol in 209u32..=219 {
        let row = all_rows
            .iter()
            .copied()
            .find(|r| r.old_line == Some(ol))
            .unwrap_or_else(|| panic!("expected deleted row ol {ol}"));
        assert_eq!(
            row.group, None,
            "deleted helper row ol {ol} must stay ungrouped"
        );
    }
}

#[test]
fn test_linenum_u32_star_deref_pairs_as_code() {
    if !is_golden_initialized() {
        return;
    }

    let (_, out) = cached_pipeline_output("diffuse/linenum-u32");
    let pipeline_file = out
        .files
        .iter()
        .find(|f| f.path == Path::new("crates/diffuse-core/src/pipeline.rs"))
        .expect("crates/diffuse-core/src/pipeline.rs in diffuse/linenum-u32");
    let all_rows: Vec<&OutputRow> = pipeline_file.hunks.iter().flat_map(|h| &h.rows).collect();

    for (ol, nl, expected_old, expected_new) in [
        (518u32, 515u32, "new_line.spans = spans;", "*spans = s;"),
        (
            519u32,
            516u32,
            "new_line.cached_runs = runs;",
            "*cached_runs = runs;",
        ),
    ] {
        let row = all_rows
            .iter()
            .copied()
            .find(|r| r.old_line == Some(ol))
            .unwrap_or_else(|| panic!("expected row ol {ol}"));
        assert_eq!(row.kind, RowKind::Mod, "ol {ol} should pair as Mod");
        assert_eq!(row.new_line, Some(nl));
        assert_eq!(row.old_text().trim(), expected_old);
        assert_eq!(row.new_text().trim(), expected_new);
    }
}

#[test]
fn test_calcus_javascript_multiline_jsdoc_comment_highlighting() {
    use diffuse::syntax::color::TokenColor;

    if !is_golden_initialized() {
        return;
    }

    let (_, out) = cached_pipeline_output("calcus/javascript-4");
    let file = out
        .files
        .iter()
        .find(|f| f.path == Path::new("javascript/calcus.js"))
        .expect("javascript/calcus.js in calcus/javascript-4");
    let all_rows: Vec<&OutputRow> = file.hunks.iter().flat_map(|h| &h.rows).collect();
    let row_at_new = |nl: u32| -> &OutputRow {
        all_rows
            .iter()
            .copied()
            .find(|r| r.new_line == Some(nl))
            .unwrap_or_else(|| panic!("expected row nl {nl}"))
    };

    // Lines 73..=78: top-level JSDoc for `snapZero`, followed by `export function snapZero(x) {`.
    let open = row_at_new(73);
    assert_eq!(open.new_text(), "/**");
    assert!(
        open.runs.iter().all(|r| r.color == TokenColor::Comment),
        "opening `/**` must be Comment: {:?}",
        open.runs
    );

    // Continuation lines with prose, blank `*`, and closing `*/`.
    for nl in [74u32, 75, 78] {
        let row = row_at_new(nl);
        let mut saw_comment = false;
        let mut in_backtick = false;
        for run in &row.runs {
            if run.color == TokenColor::Default {
                assert!(
                    run.text.chars().all(|c| c == ' ' || c == '\t'),
                    "unexpected Default run on JSDoc line {nl}: {:?}",
                    row.runs
                );
                continue;
            }
            if run.color == TokenColor::Delimiter && run.text == "`" {
                in_backtick = !in_backtick;
                continue;
            }
            if in_backtick {
                continue;
            }
            assert_eq!(
                run.color,
                TokenColor::Comment,
                "JSDoc line {nl} must be Comment outside inline backticks: {:?}",
                row.runs
            );
            saw_comment = true;
        }
        assert!(
            saw_comment,
            "JSDoc line {nl} must contain a Comment run: {:?}",
            row.runs
        );
    }

    // JSDoc `@param` / `@returns` / `@type` tags highlight as Attribute along
    // with `{Type}` expressions, param names, and optional `[name=default]`
    // specs, while trailing prose descriptions stay Comment.
    let line76 = row_at_new(76);
    assert!(
        line76
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Attribute && r.text == "@param"),
        "JSDoc line 76 must highlight `@param` as Attribute: {:?}",
        line76.runs
    );
    assert!(
        line76
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Punctuation && r.text == "{"),
        "JSDoc line 76 must highlight `{{` as Punctuation: {:?}",
        line76.runs
    );
    assert!(
        line76
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Type && r.text == "number"),
        "JSDoc line 76 must highlight `number` as Type: {:?}",
        line76.runs
    );
    assert!(
        line76
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Default && r.text == "x"),
        "JSDoc line 76 must highlight param `x` as Default: {:?}",
        line76.runs
    );

    let line77 = row_at_new(77);
    assert!(
        line77
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Attribute && r.text == "@returns"),
        "JSDoc line 77 must highlight `@returns` as Attribute: {:?}",
        line77.runs
    );
    assert!(
        line77
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Type && r.text == "number"),
        "JSDoc line 77 must highlight `number` as Type: {:?}",
        line77.runs
    );

    let line87 = row_at_new(87);
    for (color, needle) in [
        (TokenColor::Attribute, "@param"),
        (TokenColor::Type, "number"),
        (TokenColor::Operator, "|"),
        (TokenColor::Literal, "null"),
        (TokenColor::Default, "col"),
        (TokenColor::Operator, "="),
        (TokenColor::Punctuation, "]"),
    ] {
        assert!(
            line87
                .runs
                .iter()
                .any(|r| r.color == color && r.text.trim() == needle),
            "JSDoc line 87 must contain ({color:?}, {needle:?}): {:?}",
            line87.runs
        );
    }

    let line111 = row_at_new(111);
    assert!(
        line111
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Attribute && r.text == "@type"),
        "single-line JSDoc line 111 must highlight `@type` as Attribute: {:?}",
        line111.runs
    );
    assert!(
        line111
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Comment && r.text == "/** "),
        "single-line JSDoc line 111 must keep `/** ` as Comment: {:?}",
        line111.runs
    );
    assert!(
        line111
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Type && r.text == "number"),
        "single-line JSDoc line 111 must highlight `number` as Type: {:?}",
        line111.runs
    );
    assert!(
        line111
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Comment && r.text == " */"),
        "single-line JSDoc line 111 must keep ` */` as Comment: {:?}",
        line111.runs
    );

    let line118 = row_at_new(118);
    assert!(
        line118
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Default && r.text == "im"),
        "JSDoc line 118 must highlight `im` as Default: {:?}",
        line118.runs
    );
    assert!(
        line118
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Number && r.text == "0"),
        "JSDoc line 118 must highlight `0` as Number: {:?}",
        line118.runs
    );
    assert!(
        line118
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Comment && r.text == " Imaginary component."),
        "JSDoc line 118 must keep trailing description as Comment: {:?}",
        line118.runs
    );

    let line183 = row_at_new(183);
    let param_count = line183
        .runs
        .iter()
        .filter(|r| r.color == TokenColor::Attribute && r.text == "@param")
        .count();
    assert_eq!(
        param_count, 2,
        "single-line JSDoc line 183 must highlight both `@param` tags as Attribute: {:?}",
        line183.runs
    );
    for (color, needle) in [
        (TokenColor::Type, "Complex"),
        (TokenColor::Default, "rhs"),
        (TokenColor::Default, "col"),
        (TokenColor::Literal, "null"),
    ] {
        assert!(
            line183
                .runs
                .iter()
                .any(|r| r.color == color && r.text.trim() == needle),
            "JSDoc line 183 must contain ({color:?}, {needle:?}): {:?}",
            line183.runs
        );
    }

    // Code immediately after `*/` resumes normal syntax highlighting.
    let code = row_at_new(79);
    assert!(
        code.runs
            .iter()
            .any(|r| r.color == TokenColor::Keyword
                && r.text.split_whitespace().any(|w| w == "export")),
        "line after JSDoc close must highlight `export` as Keyword: {:?}",
        code.runs
    );
}

#[test]
fn test_calcus_javascript_regex_literal_highlighting() {
    use diffuse::syntax::color::TokenColor;

    if !is_golden_initialized() {
        return;
    }

    let (_, js3) = cached_pipeline_output("calcus/javascript-3");
    let js3_file = js3
        .files
        .iter()
        .find(|f| f.path == Path::new("javascript/calcus.js"))
        .expect("javascript/calcus.js in calcus/javascript-3");
    let js3_rows: Vec<&OutputRow> = js3_file.hunks.iter().flat_map(|h| &h.rows).collect();

    let shebang = js3_rows
        .iter()
        .copied()
        .find(|r| r.new_line == Some(1))
        .expect("line 1 shebang in javascript-3");
    assert!(
        shebang.runs.iter().all(|r| r.color != TokenColor::Regex),
        "shebang must never highlight as Regex: {:?}",
        shebang.runs
    );

    for (nl, needle) in [
        (72u32, "/[ \\t\\n\\r]+/y"),
        (74u32, "/[A-Za-z_][A-Za-z0-9_]*/y"),
    ] {
        let row = js3_rows
            .iter()
            .copied()
            .find(|r| r.new_line == Some(nl))
            .unwrap_or_else(|| panic!("expected row nl {nl} in javascript-3"));
        assert!(
            row.runs
                .iter()
                .any(|r| r.color == TokenColor::Regex && r.text == needle),
            "expected Regex run {needle:?} on nl {nl}: {:?}",
            row.runs
        );
    }

    let (_, js4) = cached_pipeline_output("calcus/javascript-4");
    let js4_test = js4
        .files
        .iter()
        .find(|f| f.path == Path::new("javascript/calcus.test.js"))
        .expect("javascript/calcus.test.js in calcus/javascript-4");
    let test_rows: Vec<&OutputRow> = js4_test.hunks.iter().flat_map(|h| &h.rows).collect();

    let div_row = test_rows
        .iter()
        .copied()
        .find(|r| r.new_text().contains("/division by zero/"))
        .expect("division by zero assertion row");
    let div_regex_text: String = div_row
        .runs
        .iter()
        .filter(|r| !r.kind.is_del_like() && r.color == TokenColor::Regex)
        .map(|r| r.text.as_str())
        .collect();
    assert_eq!(
        div_regex_text, "/division by zero/",
        "expected /division by zero/ as Regex: {:?}",
        div_row.runs
    );
    let div_str_text: String = div_row
        .runs
        .iter()
        .filter(|r| !r.kind.is_del_like() && r.color == TokenColor::String)
        .map(|r| r.text.as_str())
        .collect();
    assert_eq!(
        div_str_text, "\"1 / 0\"",
        "expected \"1 / 0\" to remain String: {:?}",
        div_row.runs
    );

    let paren_row = test_rows
        .iter()
        .copied()
        .find(|r| r.new_text().contains("/expected '\\)'/"))
        .expect("expected ')' assertion row");
    assert!(
        paren_row
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Regex && r.text == "/expected '\\)'/"),
        "expected /expected '\\)'/ as Regex: {:?}",
        paren_row.runs
    );

    let js4_file = js4
        .files
        .iter()
        .find(|f| f.path == Path::new("javascript/calcus.js"))
        .expect("javascript/calcus.js in calcus/javascript-4");
    let js4_rows: Vec<&OutputRow> = js4_file.hunks.iter().flat_map(|h| &h.rows).collect();
    for row in js4_rows {
        let txt = row.new_text();
        if txt.contains(" / ") && !txt.trim_start().starts_with('*') && !txt.contains("/*") {
            assert!(
                row.runs.iter().all(|r| r.color != TokenColor::Regex),
                "division line must not contain Regex runs: {txt:?} -> {:?}",
                row.runs
            );
            assert!(
                row.runs
                    .iter()
                    .any(|r| r.color == TokenColor::Operator && r.text.trim() == "/"),
                "division `/` must remain Operator: {txt:?} -> {:?}",
                row.runs
            );
        }
    }
}

#[test]
fn test_calcus_perl_syntax_highlighting() {
    use diffuse::syntax::color::TokenColor;

    if !is_golden_initialized() {
        return;
    }

    let (_, pl3) = cached_pipeline_output("calcus/perl-3");
    let pl3_file = pl3
        .files
        .iter()
        .find(|f| f.path == Path::new("perl/calcus.pl"))
        .expect("perl/calcus.pl in calcus/perl-3");
    let pl3_rows: Vec<&OutputRow> = pl3_file.hunks.iter().flat_map(|h| &h.rows).collect();

    // `.pl` shebang must never highlight as Regex.
    let shebang = pl3_rows
        .iter()
        .copied()
        .find(|r| r.new_line == Some(1))
        .expect("line 1 shebang in perl-3");
    assert!(
        shebang.runs.iter().all(|r| r.color != TokenColor::Regex),
        "shebang must never highlight as Regex: {:?}",
        shebang.runs
    );
    assert!(
        shebang.runs.iter().any(|r| r.color == TokenColor::Comment),
        "shebang should highlight as Comment: {:?}",
        shebang.runs
    );

    // Core Perl keywords and operator keywords appear in perl/calcus.pl.
    assert!(
        pl3_rows.iter().any(|r| {
            r.runs.iter().any(|run| {
                run.color == TokenColor::Keyword
                    && matches!(
                        run.text.trim(),
                        "sub" | "my" | "use" | "elsif" | "unless" | "try" | "catch"
                    )
            })
        }),
        "expected Perl keywords in perl/calcus.pl"
    );
    assert!(
        pl3_rows.iter().any(|r| {
            r.runs.iter().any(|run| {
                run.color == TokenColor::Keyword
                    && matches!(run.text.trim(), "eq" | "ne" | "and" | "or" | "not")
            })
        }),
        "expected Perl operator keywords in perl/calcus.pl"
    );

    // `=~ /\G.../gc` or `=~ /.../` regexes highlight as Regex.
    let regex_row = pl3_rows
        .iter()
        .copied()
        .find(|r| r.new_text().contains("=~ /"))
        .expect("expected `=~ /.../` row in calcus/perl-3");
    assert!(
        regex_row
            .runs
            .iter()
            .any(|run| run.color == TokenColor::Regex),
        "expected Regex token on `=~ /.../` row {:?}: {:?}",
        regex_row.new_text(),
        regex_row.runs
    );

    // Division lines stay Operator, never Regex; defined-or `//` stays Operator, never Comment/Regex.
    for row in &pl3_rows {
        let txt = row.new_text();
        if txt.contains(" // ") && !txt.contains("// /") {
            assert!(
                row.runs
                    .iter()
                    .all(|r| r.color != TokenColor::Comment && r.color != TokenColor::Regex),
                "defined-or `//` must not highlight as Comment/Regex: {txt:?} -> {:?}",
                row.runs
            );
        }
        if txt.contains(" / ") && !txt.trim_start().starts_with('#') {
            assert!(
                row.runs.iter().all(|r| r.color != TokenColor::Regex),
                "division line must not contain Regex runs: {txt:?} -> {:?}",
                row.runs
            );
            assert!(
                row.runs
                    .iter()
                    .any(|r| r.color == TokenColor::Operator && r.text.trim() == "/"),
                "division `/` must remain Operator: {txt:?} -> {:?}",
                row.runs
            );
        }
    }

    // `calcus/perl-4`: `$class` variable must not highlight as Keyword; `package` must.
    let (_, pl4) = cached_pipeline_output("calcus/perl-4");
    let pl4_file = pl4
        .files
        .iter()
        .find(|f| f.path == Path::new("perl/calcus.pl"))
        .expect("perl/calcus.pl in calcus/perl-4");
    let pl4_rows: Vec<&OutputRow> = pl4_file.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(
        pl4_rows.iter().any(|r| {
            r.runs
                .iter()
                .any(|run| run.color == TokenColor::Keyword && run.text.trim() == "package")
        }),
        "expected `package` keyword in calcus/perl-4"
    );
    let class_var_row = pl4_rows
        .iter()
        .copied()
        .find(|r| r.new_text().contains("$class"))
        .expect("expected `$class` row in calcus/perl-4");
    assert!(
        class_var_row
            .runs
            .iter()
            .filter(|run| !run.kind.is_del_like() && run.text.trim() == "class")
            .all(|run| run.color == TokenColor::Default),
        "`$class` identifier must stay Default: {:?} -> {:?}",
        class_var_row.new_text(),
        class_var_row.runs
    );

    // `calcus/perl-5`: `.pm` and `.t` files receive Perl highlighting (including `split(/e/i, ...)`).
    let (_, pl5) = cached_pipeline_output("calcus/perl-5");
    let pm_file = pl5
        .files
        .iter()
        .find(|f| f.path == Path::new("perl/lib/Calcus/Format.pm"))
        .expect("perl/lib/Calcus/Format.pm in calcus/perl-5");
    let pm_rows: Vec<&OutputRow> = pm_file.hunks.iter().flat_map(|h| &h.rows).collect();
    let split_row = pm_rows
        .iter()
        .copied()
        .find(|r| r.new_text().contains("split(/e/i"))
        .expect("expected split(/e/i, ...) in Format.pm");
    assert!(
        split_row
            .runs
            .iter()
            .any(|run| run.color == TokenColor::Regex && run.text == "/e/i"),
        "expected `/e/i` Regex run in Format.pm: {:?}",
        split_row.runs
    );

    let test_file = pl5
        .files
        .iter()
        .find(|f| f.path == Path::new("perl/t/calcus.t"))
        .expect("perl/t/calcus.t in calcus/perl-5");
    let test_rows: Vec<&OutputRow> = test_file.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(
        test_rows.iter().any(|r| {
            r.runs.iter().any(|run| {
                run.color == TokenColor::Keyword && matches!(run.text.trim(), "sub" | "my" | "use")
            })
        }),
        "expected Perl keyword highlighting in perl/t/calcus.t"
    );

    // POD blocks in `calcus/perl-3`: `=head1` / `=cut` as Attribute, prose as Comment.
    let pod_head = pl3_rows
        .iter()
        .copied()
        .find(|r| r.new_text().starts_with("=head1 NAME"))
        .expect("expected =head1 NAME in calcus/perl-3");
    assert!(
        pod_head
            .runs
            .iter()
            .any(|run| run.color == TokenColor::Attribute && run.text.trim() == "=head1"),
        "expected `=head1` as Attribute: {:?}",
        pod_head.runs
    );
    let pod_cut = pl3_rows
        .iter()
        .copied()
        .find(|r| r.new_text().trim() == "=cut")
        .expect("expected =cut in calcus/perl-3");
    assert!(
        pod_cut
            .runs
            .iter()
            .any(|run| run.color == TokenColor::Attribute && run.text.trim() == "=cut"),
        "expected `=cut` as Attribute: {:?}",
        pod_cut.runs
    );
    let pod_body = pl3_rows
        .iter()
        .copied()
        .find(|r| r.new_text().contains("right-associative exponentiation"))
        .expect("expected POD body line in calcus/perl-3");
    assert!(
        pod_body
            .runs
            .iter()
            .filter(|run| !run.kind.is_del_like())
            .all(|run| run.color == TokenColor::Comment),
        "expected POD body line to be Comment: {:?}",
        pod_body.runs
    );

    // Single-line `qw(...)` in `calcus/perl-3`.
    let qw_row = pl3_rows
        .iter()
        .copied()
        .find(|r| r.new_text().contains("use POSIX qw("))
        .expect("expected use POSIX qw(...) in calcus/perl-3");
    assert!(
        qw_row
            .runs
            .iter()
            .any(|run| run.color == TokenColor::Keyword && run.text.trim() == "qw")
            && qw_row
                .runs
                .iter()
                .any(|run| run.color == TokenColor::String && run.text.contains("ceil")),
        "expected `qw` as Keyword and list words as String: {:?}",
        qw_row.runs
    );

    // `qr/.../` in `calcus/perl-3` `t/calcus.t`.
    let pl3_test = pl3
        .files
        .iter()
        .find(|f| f.path == Path::new("perl/t/calcus.t"))
        .expect("perl/t/calcus.t in calcus/perl-3");
    assert!(
        pl3_test
            .hunks
            .iter()
            .flat_map(|h| &h.rows)
            .find(|r| r.new_text().contains("qr/out of range/"))
            .expect("expected qr/out of range/ in calcus/perl-3 t/calcus.t")
            .runs
            .iter()
            .any(|run| run.color == TokenColor::Regex && run.text == "qr/out of range/"),
        "expected `qr/out of range/` as Regex"
    );

    // `calcus/perl-5`: `s/.../.../` in `Format.pm`.
    for pat in ["s/0+$//", "s/\\.$//", "s/^0+//"] {
        let row = pm_rows
            .iter()
            .copied()
            .find(|r| r.new_text().contains(pat))
            .unwrap_or_else(|| panic!("expected {pat} in Format.pm"));
        assert!(
            row.runs
                .iter()
                .any(|run| run.color == TokenColor::Regex && run.text == pat),
            "expected {pat:?} as Regex in Format.pm: {:?}",
            row.runs
        );
    }

    // `calcus/perl-5`: multi-line `qw(...)` in `Parser.pm`.
    let parser_file = pl5
        .files
        .iter()
        .find(|f| f.path == Path::new("perl/lib/Calcus/Parser.pm"))
        .expect("perl/lib/Calcus/Parser.pm in calcus/perl-5");
    let parser_rows: Vec<&OutputRow> = parser_file.hunks.iter().flat_map(|h| &h.rows).collect();
    let tok_num_row = parser_rows
        .iter()
        .copied()
        .find(|r| r.new_text().trim() == "TOK_NUMBER")
        .expect("expected TOK_NUMBER inside multi-line qw(...) in Parser.pm");
    assert!(
        tok_num_row
            .runs
            .iter()
            .any(|run| run.color == TokenColor::String && run.text.trim() == "TOK_NUMBER"),
        "expected TOK_NUMBER continuation line as String: {:?}",
        tok_num_row.runs
    );

    // `calcus/perl-5`: heredoc `<<'END_USAGE'` in `CLI.pm`.
    let cli_file = pl5
        .files
        .iter()
        .find(|f| f.path == Path::new("perl/lib/Calcus/CLI.pm"))
        .expect("perl/lib/Calcus/CLI.pm in calcus/perl-5");
    let cli_rows: Vec<&OutputRow> = cli_file.hunks.iter().flat_map(|h| &h.rows).collect();
    let usage_body = cli_rows
        .iter()
        .copied()
        .find(|r| r.new_text().contains("usage: calcus"))
        .expect("expected heredoc body line in CLI.pm");
    assert!(
        usage_body
            .runs
            .iter()
            .all(|run| run.color == TokenColor::String),
        "expected heredoc body line as String: {:?}",
        usage_body.runs
    );
    let usage_end_idx = cli_rows
        .iter()
        .position(|r| r.new_text().trim() == "END_USAGE")
        .expect("expected END_USAGE terminator in CLI.pm");
    assert!(
        cli_rows[usage_end_idx]
            .runs
            .iter()
            .all(|run| run.color == TokenColor::String),
        "expected END_USAGE terminator as String: {:?}",
        cli_rows[usage_end_idx].runs
    );
    let after_heredoc = cli_rows[usage_end_idx + 1];
    assert!(
        after_heredoc.new_text().trim() == "}"
            && after_heredoc
                .runs
                .iter()
                .all(|run| run.color == TokenColor::Punctuation),
        "expected closing brace after heredoc as Punctuation: {:?}",
        after_heredoc.runs
    );

    // `calcus/perl-5`: `qr/.../` in `t/calcus.t`.
    for pat in ["qr/tan singularity/", "qr/expected '\\)'/"] {
        let row = test_rows
            .iter()
            .copied()
            .find(|r| r.new_text().contains(pat))
            .unwrap_or_else(|| panic!("expected {pat} in calcus/perl-5 t/calcus.t"));
        assert!(
            row.runs
                .iter()
                .any(|run| run.color == TokenColor::Regex && run.text == pat),
            "expected {pat:?} as Regex in calcus/perl-5 t/calcus.t: {:?}",
            row.runs
        );
    }

    // `calcus/perl-3`: `sub parse_unary ($self) {` highlights `parse_unary` as Function.
    let parse_unary = pl3_rows
        .iter()
        .copied()
        .find(|r| r.new_text().contains("sub parse_unary ($self)"))
        .expect("expected `sub parse_unary ($self)` in calcus/perl-3");
    assert!(
        parse_unary
            .runs
            .iter()
            .any(|run| run.color == TokenColor::Function && run.text.trim() == "parse_unary"),
        "expected `parse_unary` as Function: {:?}",
        parse_unary.runs
    );

    // `calcus/perl-5`: `sub usage () {` in CLI.pm highlights `usage` as Function.
    let usage_row = cli_rows
        .iter()
        .copied()
        .find(|r| r.new_text().contains("sub usage ()"))
        .expect("expected `sub usage ()` in CLI.pm");
    assert!(
        usage_row
            .runs
            .iter()
            .any(|run| run.color == TokenColor::Function && run.text.trim() == "usage"),
        "expected `usage` as Function: {:?}",
        usage_row.runs
    );
}

#[test]
fn test_generic_fn_and_angle_brackets_in_goldens() {
    use diffuse::syntax::color::TokenColor;

    if !is_golden_initialized() {
        return;
    }

    let (_, os_paths) = cached_pipeline_output("diffuse/os-native-paths");
    let ser_row = os_paths
        .files
        .iter()
        .flat_map(|f| &f.hunks)
        .flat_map(|h| &h.rows)
        .find(|r| r.new_text().contains("fn serialize<S:"))
        .expect("expected `fn serialize<S:` in diffuse/os-native-paths");
    assert!(
        ser_row
            .runs
            .iter()
            .any(|run| run.color == TokenColor::Function && run.text.trim() == "serialize"),
        "expected generic `serialize` as Function: {:?}",
        ser_row.runs
    );
    assert!(
        ser_row
            .runs
            .iter()
            .filter(
                |run| !run.kind.is_del_like() && (run.text.contains('<') || run.text.contains('>'))
            )
            .filter(|run| !run.text.contains("->"))
            .all(|run| run.color == TokenColor::Punctuation),
        "expected generic `<`/`>` in `fn serialize<S:` as Punctuation: {:?}",
        ser_row.runs
    );

    let (_, cpp4) = cached_pipeline_output("calcus/cpp-4");
    let complex_row = cpp4
        .files
        .iter()
        .filter(|f| f.path.extension().is_some_and(|e| e == "cpp"))
        .flat_map(|f| &f.hunks)
        .flat_map(|h| &h.rows)
        .find(|r| r.new_text().contains("Result<Complex> complex_sqrt("))
        .expect("expected `Result<Complex> complex_sqrt(` in calcus/cpp-4 .cpp file");
    assert!(
        complex_row
            .runs
            .iter()
            .any(|run| run.color == TokenColor::Punctuation && run.text.contains('<'))
            && complex_row
                .runs
                .iter()
                .any(|run| run.color == TokenColor::Punctuation && run.text.contains('>')),
        "expected `Result<Complex>` angle brackets as Punctuation: {:?}",
        complex_row.runs
    );

    // Rust macro invocations in `diffuse/os-native-paths`.
    let fmt_row = os_paths
        .files
        .iter()
        .flat_map(|f| &f.hunks)
        .flat_map(|h| &h.rows)
        .find(|r| r.new_text().contains("format!(\"Subproject commit"))
        .expect("expected `format!(\"Subproject commit` in diffuse/os-native-paths");
    assert!(
        fmt_row
            .runs
            .iter()
            .any(|run| run.color == TokenColor::Function && run.text.trim() == "format!"),
        "expected `format!` as Function: {:?}",
        fmt_row.runs
    );

    let vec_row = os_paths
        .files
        .iter()
        .flat_map(|f| &f.hunks)
        .flat_map(|h| &h.rows)
        .find(|r| r.new_text().contains("vec![") && r.new_text().contains("absent.rs"))
        .expect("expected `vec![` row in diffuse/os-native-paths");
    assert!(
        vec_row
            .runs
            .iter()
            .any(|run| run.color == TokenColor::Function && run.text.trim() == "vec!"),
        "expected `vec!` as Function: {:?}",
        vec_row.runs
    );

    // `macro_rules! keep {` definition in `diffuse/ansi-optimizer`.
    let (_, ansi_opt) = cached_pipeline_output("diffuse/ansi-optimizer");
    let mr_row = ansi_opt
        .files
        .iter()
        .flat_map(|f| &f.hunks)
        .flat_map(|h| &h.rows)
        .find(|r| r.new_text().contains("macro_rules! keep {"))
        .expect("expected `macro_rules! keep {` in diffuse/ansi-optimizer");
    assert!(
        mr_row
            .runs
            .iter()
            .any(|run| run.color == TokenColor::Keyword && run.text.trim() == "macro_rules!")
            && mr_row
                .runs
                .iter()
                .any(|run| run.color == TokenColor::Function && run.text.trim() == "keep"),
        "expected `macro_rules!` as Keyword and `keep` as Function: {:?}",
        mr_row.runs
    );
}

#[test]
fn test_web_meridian_html_css_xml_highlighting() {
    use diffuse::syntax::color::TokenColor;

    if !is_golden_initialized() {
        return;
    }

    // `web/meridian-3`: HTML comments + tables, Atom XML + CDATA, CSS @media + declarations.
    let (_, m3) = cached_pipeline_output("web/meridian-3");
    let archive3 = m3
        .files
        .iter()
        .find(|f| f.path == Path::new("web/meridian/archive.html"))
        .expect("archive.html in web/meridian-3");
    let a3_rows: Vec<&OutputRow> = archive3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(
        a3_rows
            .iter()
            .find(|r| r.new_text().contains("Transit timings are reported"))
            .expect("multi-line comment row in archive.html")
            .runs
            .iter()
            .all(|run| run.color == TokenColor::Comment),
        "multi-line HTML comment must stay Comment"
    );
    let table_row = a3_rows
        .iter()
        .copied()
        .find(|r| r.new_text().contains("<table class=\"data-table\">"))
        .expect("table tag row in archive.html");
    assert!(
        table_row
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Keyword && r.text.trim() == "table")
            && table_row
                .runs
                .iter()
                .any(|r| r.color == TokenColor::Attribute && r.text == "class")
            && table_row
                .runs
                .iter()
                .any(|r| r.color == TokenColor::String && r.text == "\"data-table\""),
        "unexpected table tag runs: {:?}",
        table_row.runs
    );

    let feed3 = m3
        .files
        .iter()
        .find(|f| f.path == Path::new("web/meridian/feed.xml"))
        .expect("feed.xml in web/meridian-3");
    let f3_rows: Vec<&OutputRow> = feed3.hunks.iter().flat_map(|h| &h.rows).collect();
    let pi_row = f3_rows
        .iter()
        .copied()
        .find(|r| r.new_text().starts_with("<?xml"))
        .expect("<?xml declaration in feed.xml");
    assert!(
        pi_row
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Keyword && r.text.trim() == "xml")
            && pi_row
                .runs
                .iter()
                .any(|r| r.color == TokenColor::Attribute && r.text == "version"),
        "unexpected <?xml runs: {:?}",
        pi_row.runs
    );
    let cdata_row = f3_rows
        .iter()
        .copied()
        .find(|r| r.new_text().contains("<![CDATA["))
        .expect("CDATA row in feed.xml");
    assert!(
        cdata_row
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Keyword && r.text == "CDATA")
            && cdata_row
                .runs
                .iter()
                .any(|r| r.color == TokenColor::String && r.text.contains("Sinus Iridum")),
        "unexpected CDATA runs: {:?}",
        cdata_row.runs
    );

    let css3 = m3
        .files
        .iter()
        .find(|f| f.path == Path::new("web/meridian/styles.css"))
        .expect("styles.css in web/meridian-3");
    let c3_rows: Vec<&OutputRow> = css3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(
        c3_rows.iter().any(|r| r
            .runs
            .iter()
            .any(|run| run.color == TokenColor::Keyword && run.text.trim() == "@media")),
        "expected @media Keyword in web/meridian-3 styles.css"
    );
    let bg_row = c3_rows
        .iter()
        .copied()
        .find(|r| {
            r.new_text()
                .contains("background-color: var(--surface-card)")
        })
        .expect("background-color declaration in styles.css");
    assert!(
        bg_row
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Attribute && r.text == "background-color")
            && bg_row
                .runs
                .iter()
                .any(|r| r.color == TokenColor::Function && r.text == "var")
            && bg_row
                .runs
                .iter()
                .any(|r| r.color == TokenColor::Type && r.text == "--surface-card"),
        "unexpected CSS declaration runs: {:?}",
        bg_row.runs
    );

    // `web/meridian-4`: SVG emblem, @supports/@keyframes/:has(), aria-current & entities.
    let (_, m4) = cached_pipeline_output("web/meridian-4");
    let svg4 = m4
        .files
        .iter()
        .find(|f| f.path == Path::new("web/meridian/assets/emblem.svg"))
        .expect("emblem.svg in web/meridian-4");
    let s4_rows: Vec<&OutputRow> = svg4.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(
        s4_rows.iter().any(|r| r
            .runs
            .iter()
            .any(|run| run.color == TokenColor::Keyword && run.text.trim() == "linearGradient")),
        "expected <linearGradient Keyword in emblem.svg"
    );
    assert!(
        s4_rows
            .iter()
            .find(|r| r.new_text().contains("<!--"))
            .expect("XML comment in emblem.svg")
            .runs
            .iter()
            .all(|r| r.color == TokenColor::Comment),
        "expected XML comment in emblem.svg to be Comment"
    );

    let css4 = m4
        .files
        .iter()
        .find(|f| f.path == Path::new("web/meridian/styles.css"))
        .expect("styles.css in web/meridian-4");
    let c4_rows: Vec<&OutputRow> = css4.hunks.iter().flat_map(|h| &h.rows).collect();
    for kw in ["@supports", "@keyframes"] {
        assert!(
            c4_rows.iter().any(|r| r
                .runs
                .iter()
                .any(|run| run.color == TokenColor::Keyword && run.text.trim() == kw)),
            "expected {kw} Keyword in web/meridian-4 styles.css"
        );
    }
    assert!(
        c4_rows
            .iter()
            .find(|r| r.new_text().contains(":has("))
            .expect(":has selector in web/meridian-4 styles.css")
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Attribute && r.text == "has"),
        "expected `has` pseudo-class as Attribute"
    );

    let idx4 = m4
        .files
        .iter()
        .find(|f| f.path == Path::new("web/meridian/index.html"))
        .expect("index.html in web/meridian-4");
    let i4_rows: Vec<&OutputRow> = idx4.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(
        i4_rows
            .iter()
            .find(|r| r.new_text().contains("aria-current=\"page\""))
            .expect("aria-current row in index.html")
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Attribute && r.text == "aria-current"),
        "expected aria-current Attribute in index.html"
    );
    assert!(
        i4_rows.iter().any(|r| r
            .runs
            .iter()
            .any(|run| run.color == TokenColor::Literal && run.text == "&middot;")),
        "expected &middot; entity Literal in index.html"
    );

    // `web/meridian-5`: @layer/@import, tokens hex literal, print !important, report.html form.
    let (_, m5) = cached_pipeline_output("web/meridian-5");
    let css5 = m5
        .files
        .iter()
        .find(|f| f.path == Path::new("web/meridian/styles.css"))
        .expect("styles.css in web/meridian-5");
    let c5_rows: Vec<&OutputRow> = css5.hunks.iter().flat_map(|h| &h.rows).collect();
    for kw in ["@layer", "@import"] {
        assert!(
            c5_rows.iter().any(|r| r
                .runs
                .iter()
                .any(|run| run.color == TokenColor::Keyword && run.text.trim() == kw)),
            "expected {kw} Keyword in web/meridian-5 styles.css"
        );
    }

    let tokens5 = m5
        .files
        .iter()
        .find(|f| f.path == Path::new("web/meridian/css/tokens.css"))
        .expect("css/tokens.css in web/meridian-5");
    let tok_row = tokens5
        .hunks
        .iter()
        .flat_map(|h| &h.rows)
        .find(|r| r.new_text().contains("--surface-canvas: #f6f4ee"))
        .expect("--surface-canvas in tokens.css");
    assert!(
        tok_row
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Type && r.text == "--surface-canvas")
            && tok_row
                .runs
                .iter()
                .any(|r| r.color == TokenColor::Literal && r.text == "#f6f4ee"),
        "unexpected tokens.css runs: {:?}",
        tok_row.runs
    );

    let print5 = m5
        .files
        .iter()
        .find(|f| f.path == Path::new("web/meridian/css/print.css"))
        .expect("css/print.css in web/meridian-5");
    assert!(
        print5.hunks.iter().flat_map(|h| &h.rows).any(|r| r
            .runs
            .iter()
            .any(|run| run.color == TokenColor::Keyword && run.text.trim() == "!important")),
        "expected !important Keyword in css/print.css"
    );

    let report5 = m5
        .files
        .iter()
        .find(|f| f.path == Path::new("web/meridian/report.html"))
        .expect("report.html in web/meridian-5");
    let r5_rows: Vec<&OutputRow> = report5.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(
        r5_rows.iter().any(|r| r
            .runs
            .iter()
            .any(|run| run.color == TokenColor::Keyword && run.text.trim() == "form")),
        "expected <form Keyword in report.html"
    );
    assert!(
        r5_rows.iter().any(|r| r
            .runs
            .iter()
            .any(|run| run.color == TokenColor::Attribute && run.text.trim() == "required")),
        "expected `required` Attribute in report.html"
    );
}

#[test]
fn test_web_solstice_inline_languages_and_svg_highlighting() {
    use diffuse::syntax::color::TokenColor;

    if !is_golden_initialized() {
        return;
    }

    let has_tok = |rows: &[&OutputRow], color: TokenColor, needle: &str| {
        rows.iter().any(|r| {
            r.runs
                .iter()
                .any(|run| run.color == color && run.text.trim() == needle)
        })
    };

    // `web/solstice-html-2`: SVG `<style>`/`</style>` keep XML tag colors (never FenceBorder),
    // inline DOM event handlers, JSDoc `@param`, regex literal, and single-line `<script>`.
    let (_, s2) = cached_pipeline_output("web/solstice-html-2");
    let compass2 = s2
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/html/assets/compass.svg"))
        .expect("compass.svg in web/solstice-html-2");
    let c2_rows: Vec<&OutputRow> = compass2.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(
        !c2_rows.iter().any(|r| r
            .runs
            .iter()
            .any(|run| run.color == TokenColor::FenceBorder)),
        "compass.svg must not dim <style>/</style> as FenceBorder"
    );
    assert!(has_tok(&c2_rows, TokenColor::Keyword, "style"));
    assert!(has_tok(&c2_rows, TokenColor::Type, "rose-ring"));
    assert!(has_tok(&c2_rows, TokenColor::Literal, "#dc2626"));

    let idx2 = s2
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/html/index.html"))
        .expect("index.html in web/solstice-html-2");
    let i2_rows: Vec<&OutputRow> = idx2.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(
        !i2_rows.iter().any(|r| r
            .runs
            .iter()
            .any(|run| run.color == TokenColor::FenceBorder)),
        "index.html must not dim <style>/<script> boundaries as FenceBorder"
    );
    for attr in ["onchange", "oninput", "onclick", "onsubmit", "onkeydown"] {
        assert!(
            has_tok(&i2_rows, TokenColor::Attribute, attr),
            "expected `{attr}` Attribute in web/solstice-html-2 index.html"
        );
    }
    assert!(has_tok(&i2_rows, TokenColor::Attribute, "@param"));
    assert!(has_tok(&i2_rows, TokenColor::Keyword, "return"));
    assert!(
        i2_rows
            .iter()
            .any(|r| r.runs.iter().any(|run| run.color == TokenColor::Regex))
    );
    assert!(has_tok(&i2_rows, TokenColor::Type, "--sun-gold"));

    // `web/solstice-html-3`: `@supports`/`oklch`, JSON-LD, importmap, ES module, plain `text/plain` script,
    // and twilight-band.svg with embedded `<style>` + inline stop styles.
    let (_, s3) = cached_pipeline_output("web/solstice-html-3");
    let idx3 = s3
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/html/index.html"))
        .expect("index.html in web/solstice-html-3");
    let i3_rows: Vec<&OutputRow> = idx3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(
        !i3_rows.iter().any(|r| r
            .runs
            .iter()
            .any(|run| run.color == TokenColor::FenceBorder)),
        "web/solstice-html-3 index.html must not use FenceBorder on tag boundaries"
    );
    assert!(has_tok(&i3_rows, TokenColor::Keyword, "@supports"));
    assert!(has_tok(&i3_rows, TokenColor::Function, "oklch"));
    assert!(has_tok(&i3_rows, TokenColor::Attribute, "\"@context\""));
    assert!(has_tok(
        &i3_rows,
        TokenColor::Attribute,
        "\"solstice/telemetry\""
    ));
    assert!(has_tok(&i3_rows, TokenColor::Function, "setTheme"));
    assert!(has_tok(&i3_rows, TokenColor::Function, "formatTelemetry"));
    // Plain `type="text/plain"` note must stay Default (not highlighted as JS/CSS).
    let plain_note = i3_rows
        .iter()
        .find(|r| r.text().contains("Civil twilight ends at -6 deg"))
        .expect("ephemeris-note line in web/solstice-html-3");
    assert!(
        plain_note
            .runs
            .iter()
            .all(|run| run.color == TokenColor::Default),
        "text/plain script line must stay Default: {:?}",
        plain_note.runs
    );

    let tw3 = s3
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/html/assets/twilight-band.svg"))
        .expect("twilight-band.svg in web/solstice-html-3");
    let tw3_rows: Vec<&OutputRow> = tw3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(
        !tw3_rows.iter().any(|r| r
            .runs
            .iter()
            .any(|run| run.color == TokenColor::FenceBorder)),
        "twilight-band.svg must not dim <style>/</style> as FenceBorder"
    );
    assert!(has_tok(&tw3_rows, TokenColor::Attribute, "stop-color"));
    assert!(has_tok(&tw3_rows, TokenColor::Literal, "#0f172a"));

    // `web/solstice-html-4`: `@media print`, single-line `<style media="print">`, `onfocus`, `exportCatalog`.
    let (_, s4) = cached_pipeline_output("web/solstice-html-4");
    let idx4 = s4
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/html/index.html"))
        .expect("index.html in web/solstice-html-4");
    let i4_rows: Vec<&OutputRow> = idx4.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(
        !i4_rows.iter().any(|r| r
            .runs
            .iter()
            .any(|run| run.color == TokenColor::FenceBorder)),
        "web/solstice-html-4 index.html must not use FenceBorder on tag boundaries"
    );
    assert!(has_tok(&i4_rows, TokenColor::Keyword, "@media print"));
    assert!(has_tok(&i4_rows, TokenColor::Keyword, "!important"));
    assert!(has_tok(&i4_rows, TokenColor::Attribute, "onfocus"));
    assert!(has_tok(&i4_rows, TokenColor::Function, "exportCatalog"));
}

#[test]
fn test_web_dial_sfc_and_frontmatter_highlighting() {
    use diffuse::syntax::color::TokenColor;

    if !is_golden_initialized() {
        return;
    }

    let has_tok = |rows: &[&OutputRow], color: TokenColor, needle: &str| {
        rows.iter().any(|r| {
            r.runs
                .iter()
                .any(|run| run.color == color && run.text.trim() == needle)
        })
    };
    let no_fbd = |rows: &[&OutputRow], label: &str| {
        assert!(
            !rows.iter().any(|r| r
                .runs
                .iter()
                .any(|run| run.color == TokenColor::FenceBorder)),
            "{label} must not dim markup tag boundaries as FenceBorder"
        );
    };

    // `web/solstice-astro-2`: Vue directives/mustache, Svelte module script + control blocks,
    // Astro frontmatter + dark/dusk theme CSS, Markdown YAML frontmatter + fenced Vue.
    let (_, d2) = cached_pipeline_output("web/solstice-astro-2");
    let vue2 = d2
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/astro/src/components/SolarDial.vue"))
        .expect("SolarDial.vue in web/solstice-astro-2");
    let v2_rows: Vec<&OutputRow> = vue2.hunks.iter().flat_map(|h| &h.rows).collect();
    no_fbd(&v2_rows, "web/solstice-astro-2 SolarDial.vue");
    for attr in ["@click", ":class", "v-for", "#caption"] {
        assert!(
            has_tok(&v2_rows, TokenColor::Attribute, attr),
            "expected `{attr}` Attribute in web/solstice-astro-2 SolarDial.vue"
        );
    }
    assert!(has_tok(&v2_rows, TokenColor::Punctuation, "{{"));

    let sv2 = d2
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/astro/src/components/StationPanel.svelte"))
        .expect("StationPanel.svelte in web/solstice-astro-2");
    let s2_rows: Vec<&OutputRow> = sv2.hunks.iter().flat_map(|h| &h.rows).collect();
    no_fbd(&s2_rows, "web/solstice-astro-2 StationPanel.svelte");
    assert!(has_tok(&s2_rows, TokenColor::Keyword, "export const"));
    for kw in ["#if", ":else if", "@const", "@html"] {
        assert!(
            has_tok(&s2_rows, TokenColor::Keyword, kw),
            "expected `{kw}` Keyword in web/solstice-astro-2 StationPanel.svelte"
        );
    }

    let layout2 = d2
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/astro/src/layouts/Layout.astro"))
        .expect("Layout.astro in web/solstice-astro-2");
    let l2_rows: Vec<&OutputRow> = layout2.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_tok(&l2_rows, TokenColor::FenceBorder, "---"));
    assert!(has_tok(&l2_rows, TokenColor::Keyword, "@supports"));
    assert!(has_tok(&l2_rows, TokenColor::Function, "oklch"));

    let alm2 = d2
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/astro/src/content/almanac.md"))
        .expect("almanac.md in web/solstice-astro-2");
    assert!(
        alm2.fences.iter().any(|fg| fg.lang == "yaml"),
        "expected YAML frontmatter fence in almanac.md: {:?}",
        alm2.fences
    );
    assert!(
        alm2.fences.iter().any(|fg| fg.lang == "vue"),
        "expected Vue code fence in almanac.md: {:?}",
        alm2.fences
    );

    // `web/solstice-astro-3`: Vue v-model/v-show, Svelte #await/:then/#key, Astro JSON-LD & @media print,
    // Markdown TOML frontmatter + fenced Svelte/Astro.
    let (_, d3) = cached_pipeline_output("web/solstice-astro-3");
    let vue3 = d3
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/astro/src/components/SolarDial.vue"))
        .expect("SolarDial.vue in web/solstice-astro-3");
    let v3_rows: Vec<&OutputRow> = vue3.hunks.iter().flat_map(|h| &h.rows).collect();
    no_fbd(&v3_rows, "web/solstice-astro-3 SolarDial.vue");
    assert!(has_tok(&v3_rows, TokenColor::Attribute, "v-model"));
    assert!(has_tok(&v3_rows, TokenColor::Attribute, "v-show"));

    let sv3 = d3
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/astro/src/components/StationPanel.svelte"))
        .expect("StationPanel.svelte in web/solstice-astro-3");
    let s3_rows: Vec<&OutputRow> = sv3.hunks.iter().flat_map(|h| &h.rows).collect();
    no_fbd(&s3_rows, "web/solstice-astro-3 StationPanel.svelte");
    for kw in ["#await", ":then", "#key"] {
        assert!(
            has_tok(&s3_rows, TokenColor::Keyword, kw),
            "expected `{kw}` Keyword in web/solstice-astro-3 StationPanel.svelte"
        );
    }

    let layout3 = d3
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/astro/src/layouts/Layout.astro"))
        .expect("Layout.astro in web/solstice-astro-3");
    let l3_rows: Vec<&OutputRow> = layout3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_tok(&l3_rows, TokenColor::Keyword, "@media print"));
    assert!(has_tok(&l3_rows, TokenColor::Attribute, "\"@context\""));
    assert!(
        layout3.fences.iter().any(|fg| fg.lang == "json"),
        "expected JSON-LD fence in Layout.astro: {:?}",
        layout3.fences
    );

    let notes3 = d3
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/astro/src/content/notes.md"))
        .expect("notes.md in web/solstice-astro-3");
    for lang in ["toml", "svelte", "astro"] {
        assert!(
            notes3.fences.iter().any(|fg| fg.lang == lang),
            "expected `{lang}` fence in notes.md: {:?}",
            notes3.fences
        );
    }
    let n3_rows: Vec<&OutputRow> = notes3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_tok(&n3_rows, TokenColor::Type, "solar"));
    assert!(has_tok(&n3_rows, TokenColor::Attribute, "obliquity_deg"));

    let st2 = d2
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/astro/src/data/stations.yaml"))
        .expect("stations.yaml in web/solstice-astro-2");
    let st2_rows: Vec<&OutputRow> = st2.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_tok(&st2_rows, TokenColor::Attribute, "lat"));
    assert!(has_tok(&st2_rows, TokenColor::Attribute, "hemisphere"));

    let alm2_rows: Vec<&OutputRow> = alm2.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_tok(&alm2_rows, TokenColor::Attribute, "title"));
    assert!(has_tok(&alm2_rows, TokenColor::Attribute, "observatory"));
}

#[test]
fn test_web_solstice_scss_and_less_highlighting() {
    use diffuse::syntax::color::TokenColor;

    if !is_golden_initialized() {
        return;
    }

    let has_tok = |rows: &[&OutputRow], color: TokenColor, needle: &str| {
        rows.iter().any(|r| {
            r.runs
                .iter()
                .any(|run| run.color == color && run.text.trim() == needle)
        })
    };

    // `web/solstice-scss-2`: modular `@use`/`@forward`, namespaced `@include`,
    // `@function`/`@return`, `/` operator, `@if`, Less `@{...}` interpolation suffix.
    let (_, s2) = cached_pipeline_output("web/solstice-scss-2");
    let main2 = s2
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/scss/main.scss"))
        .expect("main.scss in web/solstice-scss-2");
    let m2_rows: Vec<&OutputRow> = main2.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_tok(&m2_rows, TokenColor::Keyword, "@forward"));
    assert!(has_tok(&m2_rows, TokenColor::Keyword, "@use"));
    assert!(has_tok(&m2_rows, TokenColor::Keyword, "@include"));
    assert!(has_tok(&m2_rows, TokenColor::Function, "card"));
    assert!(has_tok(&m2_rows, TokenColor::Function, "clearfix"));
    assert!(has_tok(&m2_rows, TokenColor::Function, "rem"));
    assert!(has_tok(&m2_rows, TokenColor::Type, "$surface"));
    assert!(has_tok(
        &m2_rows,
        TokenColor::Comment,
        "// URL must stay non-comment"
    ));

    let mix2 = s2
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/scss/_mixins.scss"))
        .expect("_mixins.scss in web/solstice-scss-2");
    let mx2_rows: Vec<&OutputRow> = mix2.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_tok(&mx2_rows, TokenColor::Keyword, "@function"));
    assert!(has_tok(&mx2_rows, TokenColor::Keyword, "@return"));
    assert!(has_tok(&mx2_rows, TokenColor::Operator, "/"));
    assert!(has_tok(&mx2_rows, TokenColor::Keyword, "@mixin"));
    assert!(has_tok(&mx2_rows, TokenColor::Keyword, "@if"));
    assert!(has_tok(&mx2_rows, TokenColor::Literal, "true"));

    let less2 = s2
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/scss/legacy-theme.less"))
        .expect("legacy-theme.less in web/solstice-scss-2");
    let l2_rows: Vec<&OutputRow> = less2.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_tok(&l2_rows, TokenColor::Type, "prefix"));
    assert!(has_tok(&l2_rows, TokenColor::Type, "-dial"));
    assert!(has_tok(&l2_rows, TokenColor::Keyword, "@media"));

    // `web/solstice-scss-3`: theme maps (`@each`), `@for` tick loop, `#{...}`, `!global`,
    // `@media print`, `!important`, and Less dark mode `@canvas-dark`.
    let (_, s3) = cached_pipeline_output("web/solstice-scss-3");
    let th3 = s3
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/scss/_themes.scss"))
        .expect("_themes.scss in web/solstice-scss-3");
    let th3_rows: Vec<&OutputRow> = th3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_tok(&th3_rows, TokenColor::Type, "$active-theme"));
    assert!(has_tok(&th3_rows, TokenColor::Keyword, "!global"));
    assert!(has_tok(&th3_rows, TokenColor::Keyword, "@each"));
    assert!(has_tok(&th3_rows, TokenColor::Keyword, "in"));
    assert!(has_tok(&th3_rows, TokenColor::Keyword, "@for"));
    assert!(has_tok(&th3_rows, TokenColor::Keyword, "from"));
    assert!(has_tok(&th3_rows, TokenColor::Keyword, "through"));
    assert!(has_tok(&th3_rows, TokenColor::Type, "$i"));

    let main3 = s3
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/scss/main.scss"))
        .expect("main.scss in web/solstice-scss-3");
    let m3_rows: Vec<&OutputRow> = main3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_tok(&m3_rows, TokenColor::Keyword, "@media print"));
    assert!(has_tok(&m3_rows, TokenColor::Keyword, "!important"));

    let less3 = s3
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/scss/legacy-theme.less"))
        .expect("legacy-theme.less in web/solstice-scss-3");
    let l3_rows: Vec<&OutputRow> = less3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_tok(&l3_rows, TokenColor::Type, "@canvas-dark"));
    assert!(has_tok(&l3_rows, TokenColor::Literal, "#0f172a"));
    assert!(has_tok(
        &l3_rows,
        TokenColor::Comment,
        "// Dark surface token"
    ));
}

#[test]
fn test_web_solstice_react_tsx_and_jsx_highlighting() {
    use diffuse::syntax::color::TokenColor;

    if !is_golden_initialized() {
        return;
    }

    let has_tok = |rows: &[&OutputRow], color: TokenColor, needle: &str| {
        rows.iter().any(|r| {
            r.runs
                .iter()
                .any(|run| run.color == color && run.text.trim() == needle)
        })
    };

    // `web/solstice-react-2`: generic `<DataTable<Station>`, multi-line JSX attrs,
    // compound components (`SolarDial.Legend`, `StatusBadge.Group`), fragments (`<>`, `</>`).
    let (_, r2) = cached_pipeline_output("web/solstice-react-2");
    let app2 = r2
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/react/src/App.tsx"))
        .expect("App.tsx in web/solstice-react-2");
    let a2_rows: Vec<&OutputRow> = app2.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_tok(&a2_rows, TokenColor::Punctuation, "<>"));
    assert!(has_tok(&a2_rows, TokenColor::Punctuation, "</>"));
    assert!(has_tok(&a2_rows, TokenColor::Keyword, "StatusBadge.Group"));
    assert!(has_tok(&a2_rows, TokenColor::Keyword, "SolarDial.Legend"));
    assert!(has_tok(&a2_rows, TokenColor::Keyword, "DataTable"));
    assert!(has_tok(&a2_rows, TokenColor::Type, "Station"));
    assert!(has_tok(&a2_rows, TokenColor::Attribute, "rows"));
    assert!(has_tok(&a2_rows, TokenColor::Attribute, "columns"));
    assert!(has_tok(&a2_rows, TokenColor::Attribute, "selectedId"));

    let badge2 = r2
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/react/src/components/StatusBadge.jsx"))
        .expect("StatusBadge.jsx in web/solstice-react-2");
    let b2_rows: Vec<&OutputRow> = badge2.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_tok(&b2_rows, TokenColor::Attribute, "aria-label"));
    assert!(has_tok(&b2_rows, TokenColor::Attribute, "role"));
    assert!(has_tok(&b2_rows, TokenColor::Attribute, "style"));
    assert!(has_tok(&b2_rows, TokenColor::Punctuation, "${"));

    // `web/solstice-react-3`: bare nested multi-line tags (`<button`, `<StatusBadge`),
    // keyword-named/hyphenated attrs (`type`, `aria-live`, `aria-pressed`, `aria-sort`,
    // `data-active`), child prose without false Keywords/Types, HTML entities, and regex.
    let (_, r3) = cached_pipeline_output("web/solstice-react-3");
    let app3 = r3
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/react/src/App.tsx"))
        .expect("App.tsx in web/solstice-react-3");
    let a3_rows: Vec<&OutputRow> = app3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_tok(&a3_rows, TokenColor::Attribute, "type"));
    assert!(has_tok(&a3_rows, TokenColor::Attribute, "aria-pressed"));
    assert!(has_tok(&a3_rows, TokenColor::Attribute, "sortKey"));
    assert!(has_tok(&a3_rows, TokenColor::Attribute, "onSort"));
    assert!(has_tok(&a3_rows, TokenColor::Literal, "&mdash;"));

    let table3 = r3
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/react/src/components/DataTable.tsx"))
        .expect("DataTable.tsx in web/solstice-react-3");
    let t3_rows: Vec<&OutputRow> = table3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_tok(&t3_rows, TokenColor::Attribute, "aria-sort"));
    assert!(has_tok(&t3_rows, TokenColor::Attribute, "data-active"));
    assert!(has_tok(&t3_rows, TokenColor::Attribute, "type"));
    let empty_prose_row = t3_rows
        .iter()
        .find(|r| {
            r.runs
                .iter()
                .map(|run| run.text.as_str())
                .collect::<String>()
                .contains("No matching observatories")
        })
        .expect("empty prose row in DataTable.tsx");
    assert!(
        empty_prose_row
            .runs
            .iter()
            .all(|run| run.color == TokenColor::Default),
        "JSX empty-state prose must stay Default: {:?}",
        empty_prose_row.runs
    );

    let dial3 = r3
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/react/src/components/SolarDial.tsx"))
        .expect("SolarDial.tsx in web/solstice-react-3");
    let d3_rows: Vec<&OutputRow> = dial3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_tok(&d3_rows, TokenColor::Literal, "&mdash;"));
    assert!(has_tok(&d3_rows, TokenColor::Literal, "&#176;"));
    assert!(has_tok(&d3_rows, TokenColor::Attribute, "x1"));

    let badge3 = r3
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/react/src/components/StatusBadge.jsx"))
        .expect("StatusBadge.jsx in web/solstice-react-3");
    let b3_rows: Vec<&OutputRow> = badge3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_tok(&b3_rows, TokenColor::Attribute, "aria-live"));
    assert!(has_tok(&b3_rows, TokenColor::Attribute, "role"));

    let types3 = r3
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/react/src/types.ts"))
        .expect("types.ts in web/solstice-react-3");
    let ty3_rows: Vec<&OutputRow> = types3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_tok(&ty3_rows, TokenColor::Regex, r#"/["\n,]/g"#));
    assert!(has_tok(&ty3_rows, TokenColor::Regex, r#"/"/g"#));
}

#[test]
fn test_data_sql_highlighting() {
    use diffuse::syntax::color::TokenColor;

    if !is_golden_initialized() {
        return;
    }

    let has_tok = |rows: &[&OutputRow], color: TokenColor, needle: &str| {
        rows.iter().any(|r| {
            r.runs
                .iter()
                .any(|run| run.color == color && run.text.trim() == needle)
        })
    };

    // `data/sql-2`: recursive CTE, window frames, LATERAL JSONB, GIN index, generated column.
    let (_, r2) = cached_pipeline_output("data/sql-2");
    let q2 = r2
        .files
        .iter()
        .find(|f| f.path == Path::new("data/sql/queries.sql"))
        .expect("queries.sql in data/sql-2");
    let q2_rows: Vec<&OutputRow> = q2.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_tok(&q2_rows, TokenColor::Keyword, "WITH RECURSIVE"));
    assert!(has_tok(
        &q2_rows,
        TokenColor::Keyword,
        "PRECEDING AND CURRENT ROW"
    ));
    assert!(has_tok(&q2_rows, TokenColor::Keyword, "ARRAY"));
    assert!(has_tok(
        &q2_rows,
        TokenColor::Function,
        "jsonb_array_elements"
    ));
    assert!(has_tok(&q2_rows, TokenColor::Default, "band"));
    assert!(!has_tok(&q2_rows, TokenColor::Function, "band"));
    assert!(has_tok(&q2_rows, TokenColor::Operator, "->>"));
    assert!(has_tok(&q2_rows, TokenColor::Operator, "@>"));
    assert!(has_tok(&q2_rows, TokenColor::Operator, "!~*"));

    let s2 = r2
        .files
        .iter()
        .find(|f| f.path == Path::new("data/sql/schema.sql"))
        .expect("schema.sql in data/sql-2");
    let s2_rows: Vec<&OutputRow> = s2.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_tok(
        &s2_rows,
        TokenColor::Keyword,
        "GENERATED ALWAYS AS"
    ));
    assert!(has_tok(&s2_rows, TokenColor::Keyword, "STORED"));
    assert!(has_tok(
        &s2_rows,
        TokenColor::Keyword,
        "CREATE MATERIALIZED VIEW"
    ));
    assert!(has_tok(&s2_rows, TokenColor::Default, "gin"));
    assert!(!has_tok(&s2_rows, TokenColor::Function, "gin"));

    // `data/sql-3`: `-- /* ... */` line comment, EXPLAIN (ANALYZE, BUFFERS), literals,
    // partitioned rollup migration, PL/pgSQL `:=` and `$$` delimiters, and Function suppression.
    let (_, r3) = cached_pipeline_output("data/sql-3");
    let q3 = r3
        .files
        .iter()
        .find(|f| f.path == Path::new("data/sql/queries.sql"))
        .expect("queries.sql in data/sql-3");
    let q3_rows: Vec<&OutputRow> = q3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_tok(
        &q3_rows,
        TokenColor::Comment,
        "/* not a block comment: recursive"
    ));
    assert!(has_tok(&q3_rows, TokenColor::Keyword, "ANALYZE"));
    assert!(has_tok(&q3_rows, TokenColor::Keyword, "BUFFERS"));
    assert!(has_tok(&q3_rows, TokenColor::Keyword, "SIMILAR TO"));
    assert!(has_tok(&q3_rows, TokenColor::Number, "1e-4"));
    assert!(has_tok(&q3_rows, TokenColor::Number, "0x1F"));
    assert!(has_tok(&q3_rows, TokenColor::String, "'O''Brien Dome'"));
    assert!(has_tok(&q3_rows, TokenColor::Default, "stations"));
    assert!(!has_tok(&q3_rows, TokenColor::Function, "stations"));

    let m3 = r3
        .files
        .iter()
        .find(|f| f.path == Path::new("data/sql/migrations/002_partitioned_rollup.sql"))
        .expect("002_partitioned_rollup.sql in data/sql-3");
    let m3_rows: Vec<&OutputRow> = m3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_tok(&m3_rows, TokenColor::Keyword, "PARTITION BY RANGE"));
    assert!(has_tok(&m3_rows, TokenColor::Keyword, "SAVEPOINT"));
    assert!(has_tok(&m3_rows, TokenColor::Keyword, "DECLARE"));
    assert!(has_tok(&m3_rows, TokenColor::Keyword, "CONSTANT"));
    assert!(has_tok(&m3_rows, TokenColor::Keyword, "RAISE EXCEPTION"));
    assert!(has_tok(&m3_rows, TokenColor::Operator, ":="));
    assert!(has_tok(&m3_rows, TokenColor::Punctuation, "$$"));
    assert!(has_tok(&m3_rows, TokenColor::Punctuation, "$$;"));
    assert!(!has_tok(&m3_rows, TokenColor::String, "$$;"));
    assert!(has_tok(
        &m3_rows,
        TokenColor::Default,
        "observations_archive"
    ));
    assert!(!has_tok(
        &m3_rows,
        TokenColor::Function,
        "observations_archive"
    ));
    assert!(has_tok(
        &m3_rows,
        TokenColor::Function,
        "validate_observation"
    ));
}

#[test]
fn test_data_graphql_highlighting() {
    use diffuse::syntax::color::TokenColor;

    if !is_golden_initialized() {
        return;
    }

    let has_run = |rows: &[&OutputRow], color: TokenColor, needle: &str| {
        rows.iter().any(|r| {
            r.runs
                .iter()
                .any(|run| run.color == color && run.text.contains(needle))
        })
    };

    // `data/graphql-2`: union, Calibrated interface, repeatable directives, @oneOf,
    // @defer/@stream, inline fragments, multi-line block string, signed/scientific numbers.
    let (_, r2) = cached_pipeline_output("data/graphql-2");
    let s2 = r2
        .files
        .iter()
        .find(|f| f.path == Path::new("data/graphql/schema.graphql"))
        .expect("schema.graphql in data/graphql-2");
    let s2_rows: Vec<&OutputRow> = s2.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&s2_rows, TokenColor::Keyword, "directive"));
    assert!(has_run(&s2_rows, TokenColor::Attribute, "@rateLimit"));
    assert!(has_run(&s2_rows, TokenColor::Attribute, "@auth"));
    assert!(has_run(&s2_rows, TokenColor::Attribute, "@oneOf"));
    assert!(has_run(&s2_rows, TokenColor::Literal, "FIELD_DEFINITION"));
    assert!(has_run(&s2_rows, TokenColor::Keyword, "union"));
    assert!(has_run(&s2_rows, TokenColor::Type, "TelemetryEvent"));
    let on_arg_row = s2_rows
        .iter()
        .find(|r| {
            r.runs
                .iter()
                .map(|run| run.text.as_str())
                .collect::<String>()
                .contains("on: Boolean")
        })
        .expect("on: Boolean row in data/graphql-2 schema.graphql");
    assert!(
        on_arg_row
            .runs
            .iter()
            .any(|run| run.color == TokenColor::Default && run.text.trim() == "on")
    );

    let o2 = r2
        .files
        .iter()
        .find(|f| f.path == Path::new("data/graphql/operations.gql"))
        .expect("operations.gql in data/graphql-2");
    let o2_rows: Vec<&OutputRow> = o2.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&o2_rows, TokenColor::Attribute, "@defer"));
    assert!(has_run(&o2_rows, TokenColor::Attribute, "@stream"));
    assert!(has_run(&o2_rows, TokenColor::Attribute, "@include"));
    assert!(has_run(&o2_rows, TokenColor::Attribute, "@skip"));
    assert!(has_run(&o2_rows, TokenColor::Operator, "..."));
    assert!(has_run(&o2_rows, TokenColor::Number, "-32.3801"));
    assert!(has_run(&o2_rows, TokenColor::Number, "20.8106"));
    assert!(has_run(&o2_rows, TokenColor::String, "1.25e-3"));
    assert!(has_run(&o2_rows, TokenColor::Literal, "null"));
    assert!(has_run(
        &o2_rows,
        TokenColor::String,
        "# Keep raw azimuth marker in note text; do not parse as comment."
    ));
    assert!(has_run(&o2_rows, TokenColor::Function, "LiveTelemetry"));

    // `data/graphql-3`: Apollo Federation v2 overlay, composed fragments, introspection.
    let (_, r3) = cached_pipeline_output("data/graphql-3");
    let f3 = r3
        .files
        .iter()
        .find(|f| f.path == Path::new("data/graphql/federation.graphql"))
        .expect("federation.graphql in data/graphql-3");
    let f3_rows: Vec<&OutputRow> = f3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&f3_rows, TokenColor::Attribute, "@link"));
    assert!(has_run(
        &f3_rows,
        TokenColor::Attribute,
        "@composeDirective"
    ));
    assert!(has_run(&f3_rows, TokenColor::Attribute, "@key"));
    assert!(has_run(&f3_rows, TokenColor::Attribute, "@shareable"));
    assert!(has_run(&f3_rows, TokenColor::Attribute, "@requires"));
    assert!(has_run(&f3_rows, TokenColor::Attribute, "@provides"));
    assert!(has_run(&f3_rows, TokenColor::Attribute, "@interfaceObject"));
    assert!(has_run(
        &f3_rows,
        TokenColor::Bold,
        "Apollo Federation v2.9"
    ));
    assert!(has_run(&f3_rows, TokenColor::Attribute, "@link"));
    assert!(has_run(&f3_rows, TokenColor::Type, "Station"));
    assert!(has_run(&f3_rows, TokenColor::Link, "Federation v2"));
    assert!(has_run(
        &f3_rows,
        TokenColor::Url,
        "https://specs.apollo.dev/federation/v2.9"
    ));

    let o3 = r3
        .files
        .iter()
        .find(|f| f.path == Path::new("data/graphql/operations.gql"))
        .expect("operations.gql in data/graphql-3");
    let o3_rows: Vec<&OutputRow> = o3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(
        &o3_rows,
        TokenColor::Function,
        "TelemetryIntrospection"
    ));
    assert!(has_run(
        &o3_rows,
        TokenColor::Function,
        "BatchRecordObservations"
    ));
    assert!(has_run(&o3_rows, TokenColor::Type, "TelemetryEnvelope"));
    assert!(has_run(&o3_rows, TokenColor::Type, "CalibratedMetrics"));
}

#[test]
fn test_web_solstice_php_highlighting() {
    use diffuse::syntax::color::TokenColor;

    if !is_golden_initialized() {
        return;
    }

    let has_run = |rows: &[&OutputRow], color: TokenColor, needle: &str| {
        rows.iter().any(|r| {
            r.runs
                .iter()
                .any(|run| run.color == color && run.text.contains(needle))
        })
    };

    // `web/solstice-php-2`: PHP 8 attributes, `#` comment vs `#[...]`, arrow functions,
    // union types, `<=>`, `??=`, heredoc/nowdoc, and inline PHP inside `<option>`.
    let (_, r2) = cached_pipeline_output("web/solstice-php-2");
    let c2 = r2
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/php/src/SolarCalculator.php"))
        .expect("SolarCalculator.php in web/solstice-php-2");
    let c2_rows: Vec<&OutputRow> = c2.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&c2_rows, TokenColor::Punctuation, "<?php"));
    assert!(has_run(
        &c2_rows,
        TokenColor::Comment,
        "# Custom route attribute"
    ));
    assert!(has_run(&c2_rows, TokenColor::Attribute, "Attribute"));
    assert!(has_run(&c2_rows, TokenColor::Type, "Attribute"));
    assert!(has_run(&c2_rows, TokenColor::Attribute, "Route"));
    assert!(has_run(&c2_rows, TokenColor::String, "'/api/stations'"));
    assert!(has_run(&c2_rows, TokenColor::String, "'GET'"));
    assert!(has_run(&c2_rows, TokenColor::Attribute, "Override"));
    assert!(has_run(&c2_rows, TokenColor::Attribute, "@param"));
    assert!(has_run(&c2_rows, TokenColor::Type, "list"));
    assert!(has_run(&c2_rows, TokenColor::Type, "string"));
    assert!(has_run(&c2_rows, TokenColor::Punctuation, "$"));
    assert!(has_run(&c2_rows, TokenColor::Default, "methods"));
    assert!(has_run(&c2_rows, TokenColor::Attribute, "@var"));
    assert!(has_run(&c2_rows, TokenColor::Type, "array"));
    assert!(has_run(&c2_rows, TokenColor::Type, "float"));
    assert!(has_run(&c2_rows, TokenColor::Type, "int"));
    assert!(has_run(&c2_rows, TokenColor::Literal, "null"));
    assert!(has_run(&c2_rows, TokenColor::Attribute, "@return"));
    assert!(has_run(&c2_rows, TokenColor::Type, "Station"));
    assert!(has_run(
        &c2_rows,
        TokenColor::String,
        "Solstice elevation estimates include nominal atmospheric refraction."
    ));
    assert!(has_run(&c2_rows, TokenColor::String, "TXT"));

    let st2 = r2
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/php/src/Station.php"))
        .expect("Station.php in web/solstice-php-2");
    let st2_rows: Vec<&OutputRow> = st2.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(
        &st2_rows,
        TokenColor::String,
        "Station {$this->code}"
    ));
    assert!(has_run(&st2_rows, TokenColor::String, "INFO"));
    assert!(has_run(&c2_rows, TokenColor::Operator, "??="));
    assert!(has_run(&c2_rows, TokenColor::Operator, "<=>"));
    assert!(has_run(&c2_rows, TokenColor::Keyword, "fn"));
    assert!(has_run(&c2_rows, TokenColor::Punctuation, "$"));
    assert!(has_run(&c2_rows, TokenColor::Default, "station"));

    let d2 = r2
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/php/templates/dashboard.phtml"))
        .expect("dashboard.phtml in web/solstice-php-2");
    let d2_rows: Vec<&OutputRow> = d2.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&d2_rows, TokenColor::Punctuation, "<?="));
    assert!(has_run(&d2_rows, TokenColor::Function, "htmlspecialchars"));
    assert!(has_run(&d2_rows, TokenColor::Punctuation, "$"));
    assert!(has_run(&d2_rows, TokenColor::Default, "selectedRegion"));
    assert!(has_run(&d2_rows, TokenColor::String, "'selected'"));

    // `web/solstice-php-3`: interface, trait, generator, try/catch/finally, numeric literals,
    // and embedded `<script>` alongside PHP in dashboard.phtml.
    let (_, r3) = cached_pipeline_output("web/solstice-php-3");
    let e3 = r3
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/php/src/TelemetryExporter.php"))
        .expect("TelemetryExporter.php in web/solstice-php-3");
    let e3_rows: Vec<&OutputRow> = e3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&e3_rows, TokenColor::Keyword, "interface"));
    assert!(has_run(&e3_rows, TokenColor::Keyword, "trait"));
    assert!(has_run(&e3_rows, TokenColor::Number, "1_000"));
    assert!(has_run(&e3_rows, TokenColor::Number, "0x1F"));
    assert!(has_run(&e3_rows, TokenColor::Number, "0b1010"));
    assert!(has_run(&e3_rows, TokenColor::Number, "1.5e-3"));
    assert!(has_run(&e3_rows, TokenColor::Literal, "__DIR__"));
    assert!(has_run(&e3_rows, TokenColor::Literal, "__CLASS__"));
    assert!(has_run(&e3_rows, TokenColor::Keyword, "yield"));
    assert!(has_run(&e3_rows, TokenColor::Keyword, "finally"));
    assert!(has_run(&e3_rows, TokenColor::Attribute, "@return"));
    assert!(has_run(&e3_rows, TokenColor::Type, "Generator"));

    let d3 = r3
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/php/templates/dashboard.phtml"))
        .expect("dashboard.phtml in web/solstice-php-3");
    let d3_rows: Vec<&OutputRow> = d3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&d3_rows, TokenColor::Keyword, "script"));
    assert!(has_run(&d3_rows, TokenColor::Keyword, "const"));
}

#[test]
fn test_calcus_php_highlighting() {
    use diffuse::syntax::color::TokenColor;

    if !is_golden_initialized() {
        return;
    }

    let has_run = |rows: &[&OutputRow], color: TokenColor, needle: &str| {
        rows.iter().any(|r| {
            r.runs
                .iter()
                .any(|run| run.color == color && run.text.contains(needle))
        })
    };

    // `calcus/php-1`: CLI shebang as Comment and `$kind` split from `TokenKind`.
    let (_, r1) = cached_pipeline_output("calcus/php-1");
    let c1 = r1
        .files
        .iter()
        .find(|f| f.path == Path::new("calcus/php/calcus.php"))
        .expect("calcus.php in calcus/php-1");
    let c1_rows: Vec<&OutputRow> = c1.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&c1_rows, TokenColor::Comment, "#!/usr/bin/env php"));
    assert!(has_run(&c1_rows, TokenColor::Type, "TokenKind"));
    assert!(has_run(&c1_rows, TokenColor::Punctuation, "$"));
    assert!(has_run(&c1_rows, TokenColor::Default, "kind"));

    // `calcus/php-3`: AST nodes, match expressions, PHPDoc `@param`/`@return` with callable
    // return types, and closures.
    let (_, r3) = cached_pipeline_output("calcus/php-3");
    let c3 = r3
        .files
        .iter()
        .find(|f| f.path == Path::new("calcus/php/calcus.php"))
        .expect("calcus.php in calcus/php-3");
    let c3_rows: Vec<&OutputRow> = c3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&c3_rows, TokenColor::Keyword, "interface"));
    assert!(has_run(&c3_rows, TokenColor::Keyword, "match"));
    assert!(has_run(&c3_rows, TokenColor::Keyword, "fn"));
    assert!(has_run(&c3_rows, TokenColor::Attribute, "@param"));
    assert!(has_run(&c3_rows, TokenColor::Punctuation, "$"));
    assert!(has_run(&c3_rows, TokenColor::Default, "node"));
    let callable_row = c3_rows
        .iter()
        .find(|r| {
            r.runs
                .iter()
                .map(|run| run.text.as_str())
                .collect::<String>()
                .contains("@param callable(float): float $fn")
        })
        .expect("callable PHPDoc row in calcus/php-3");
    assert!(
        callable_row
            .runs
            .iter()
            .filter(|run| run.color == TokenColor::Type && run.text.trim() == "float")
            .count()
            >= 2
    );
    assert!(
        callable_row
            .runs
            .iter()
            .any(|run| run.color == TokenColor::Punctuation && run.text.trim() == "$")
    );
    assert!(
        callable_row
            .runs
            .iter()
            .any(|run| run.color == TokenColor::Default && run.text.trim() == "fn")
    );

    // `calcus/php-4`: `readonly` Complex class, static factory calls, `->` method chains.
    let (_, r4) = cached_pipeline_output("calcus/php-4");
    let c4 = r4
        .files
        .iter()
        .find(|f| f.path == Path::new("calcus/php/calcus.php"))
        .expect("calcus.php in calcus/php-4");
    let c4_rows: Vec<&OutputRow> = c4.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&c4_rows, TokenColor::Keyword, "readonly"));
    assert!(has_run(&c4_rows, TokenColor::Keyword, "class"));
    assert!(has_run(&c4_rows, TokenColor::Operator, "->"));
    assert!(has_run(&c4_rows, TokenColor::Operator, "::"));
    assert!(has_run(&c4_rows, TokenColor::Number, "0.5"));

    // `calcus/php-5`: split into namespaced `src/*.php` modules with `namespace`, `use`,
    // `enum`, `match`, `=>`, heredoc usage text, and `<?php` / `declare(strict_types=1);`.
    let (_, r5) = cached_pipeline_output("calcus/php-5");
    let ev5 = r5
        .files
        .iter()
        .find(|f| f.path == Path::new("calcus/php/src/Evaluator.php"))
        .expect("Evaluator.php in calcus/php-5");
    let ev5_rows: Vec<&OutputRow> = ev5.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&ev5_rows, TokenColor::Punctuation, "<?php"));
    assert!(has_run(&ev5_rows, TokenColor::Keyword, "namespace"));
    assert!(has_run(&ev5_rows, TokenColor::Keyword, "declare"));
    assert!(has_run(&ev5_rows, TokenColor::Operator, "=>"));
    assert!(has_run(&ev5_rows, TokenColor::Keyword, "$this"));
    let ev5_ret_row = ev5_rows
        .iter()
        .find(|r| {
            r.runs
                .iter()
                .map(|run| run.text.as_str())
                .collect::<String>()
                .contains("@return callable(list<Complex>, int, string): Complex")
        })
        .expect("callable @return PHPDoc row in Evaluator.php");
    assert!(
        ev5_ret_row
            .runs
            .iter()
            .filter(|run| run.color == TokenColor::Type && run.text.trim() == "Complex")
            .count()
            >= 2
    );

    let tok5 = r5
        .files
        .iter()
        .find(|f| f.path == Path::new("calcus/php/src/Token.php"))
        .expect("Token.php in calcus/php-5");
    let tok5_rows: Vec<&OutputRow> = tok5.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&tok5_rows, TokenColor::Keyword, "enum"));

    let cli5 = r5
        .files
        .iter()
        .find(|f| f.path == Path::new("calcus/php/src/Cli.php"))
        .expect("Cli.php in calcus/php-5");
    let cli5_rows: Vec<&OutputRow> = cli5.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&cli5_rows, TokenColor::String, "USAGE"));
    assert!(has_run(&cli5_rows, TokenColor::String, "usage: calcus"));
}

#[test]
fn test_web_solstice_templates_highlighting() {
    use diffuse::syntax::color::TokenColor;

    if !is_golden_initialized() {
        return;
    }

    let has_run = |rows: &[&OutputRow], color: TokenColor, needle: &str| {
        rows.iter().any(|r| {
            r.runs
                .iter()
                .any(|run| run.color == color && run.text.contains(needle))
        })
    };

    // `web/solstice-templates-2`: multi-line template comments, filters, macros/partials,
    // Handlebars subexpressions & hash args, Go pipelines & `$var` sigils, inline tag/attr tags.
    let (_, r2) = cached_pipeline_output("web/solstice-templates-2");
    let j2 = r2
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/templates/jinja/dashboard.html.j2"))
        .expect("dashboard.html.j2 in web/solstice-templates-2");
    let j2_rows: Vec<&OutputRow> = j2.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(
        &j2_rows,
        TokenColor::Comment,
        "Solstice Jinja2 observatory dashboard."
    ));
    assert!(has_run(&j2_rows, TokenColor::Keyword, "macro"));
    assert!(has_run(&j2_rows, TokenColor::Function, "status_badge"));
    assert!(has_run(&j2_rows, TokenColor::Function, "round"));
    assert!(has_run(&j2_rows, TokenColor::Function, "default"));
    assert!(has_run(&j2_rows, TokenColor::Keyword, "option"));

    let h2 = r2
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/templates/hbs/station_card.hbs"))
        .expect("station_card.hbs in web/solstice-templates-2");
    let h2_rows: Vec<&OutputRow> = h2.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(
        &h2_rows,
        TokenColor::Comment,
        "Handlebars station cards partial."
    ));
    assert!(has_run(&h2_rows, TokenColor::Keyword, "#each"));
    assert!(has_run(&h2_rows, TokenColor::Function, "badge"));
    assert!(has_run(&h2_rows, TokenColor::Attribute, "label"));
    assert!(has_run(&h2_rows, TokenColor::Attribute, "@index"));
    assert!(has_run(&h2_rows, TokenColor::Function, "gt"));
    assert!(has_run(&h2_rows, TokenColor::Keyword, "this"));

    let g2 = r2
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/templates/go/almanac.gohtml"))
        .expect("almanac.gohtml in web/solstice-templates-2");
    let g2_rows: Vec<&OutputRow> = g2.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(
        &g2_rows,
        TokenColor::Comment,
        "Go html/template almanac view."
    ));
    assert!(has_run(&g2_rows, TokenColor::Keyword, "range"));
    assert!(has_run(&g2_rows, TokenColor::Punctuation, "$"));
    assert!(has_run(&g2_rows, TokenColor::Operator, ":="));
    assert!(has_run(&g2_rows, TokenColor::Function, "printf"));
    assert!(has_run(&g2_rows, TokenColor::Function, "and"));
    assert!(has_run(&g2_rows, TokenColor::Function, "gt"));

    // `web/solstice-templates-3`: trim markers, raw `{{{ }}}`, define/template/with,
    // and embedded `<style>` / `<script>` regions.
    let (_, r3) = cached_pipeline_output("web/solstice-templates-3");
    let j3 = r3
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/templates/jinja/dashboard.html.j2"))
        .expect("dashboard.html.j2 in web/solstice-templates-3");
    let j3_rows: Vec<&OutputRow> = j3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&j3_rows, TokenColor::Punctuation, "%-"));
    assert!(has_run(&j3_rows, TokenColor::Keyword, "style"));
    assert!(has_run(&j3_rows, TokenColor::Keyword, "script"));
    assert!(has_run(&j3_rows, TokenColor::Keyword, "const"));

    let h3 = r3
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/templates/hbs/station_card.hbs"))
        .expect("station_card.hbs in web/solstice-templates-3");
    let h3_rows: Vec<&OutputRow> = h3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&h3_rows, TokenColor::Punctuation, "{{{"));
    assert!(has_run(&h3_rows, TokenColor::Punctuation, "~"));
    assert!(has_run(&h3_rows, TokenColor::Keyword, "style"));

    let g3 = r3
        .files
        .iter()
        .find(|f| f.path == Path::new("web/solstice/templates/go/almanac.gohtml"))
        .expect("almanac.gohtml in web/solstice-templates-3");
    let g3_rows: Vec<&OutputRow> = g3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&g3_rows, TokenColor::Punctuation, "{{-"));
    assert!(has_run(&g3_rows, TokenColor::Keyword, "define"));
    assert!(has_run(&g3_rows, TokenColor::Keyword, "with"));
    assert!(has_run(&g3_rows, TokenColor::Keyword, "template"));
    assert!(has_run(&g3_rows, TokenColor::Keyword, "script"));
    assert!(has_run(&g3_rows, TokenColor::Keyword, "const"));
}

#[test]
fn test_calcus_java_highlighting() {
    use diffuse::syntax::color::TokenColor;

    if !is_golden_initialized() {
        return;
    }

    let has_run = |rows: &[&OutputRow], color: TokenColor, needle: &str| {
        rows.iter().any(|r| {
            r.runs
                .iter()
                .any(|run| run.color == color && run.text.contains(needle))
        })
    };

    // `calcus/java-3`: sealed interface, record AST, pattern switch, Javadoc `@param`/`@return`.
    let (_, r3) = cached_pipeline_output("calcus/java-3");
    let m3 = r3
        .files
        .iter()
        .find(|f| f.path == Path::new("calcus/java/src/main/java/calcus/Main.java"))
        .expect("Main.java in calcus/java-3");
    let m3_rows: Vec<&OutputRow> = m3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&m3_rows, TokenColor::Keyword, "sealed"));
    assert!(has_run(&m3_rows, TokenColor::Keyword, "interface"));
    assert!(has_run(&m3_rows, TokenColor::Keyword, "permits"));
    assert!(has_run(&m3_rows, TokenColor::Keyword, "record"));
    assert!(has_run(&m3_rows, TokenColor::Keyword, "switch"));
    assert!(has_run(&m3_rows, TokenColor::Keyword, "yield"));
    assert!(has_run(&m3_rows, TokenColor::Attribute, "@param"));
    assert!(has_run(&m3_rows, TokenColor::Attribute, "@return"));
    assert!(has_run(&m3_rows, TokenColor::Punctuation, "<"));
    assert!(has_run(&m3_rows, TokenColor::Punctuation, ">"));
    assert!(m3_rows.iter().any(|r| {
        let joined: String = r.runs.iter().map(|run| run.text.as_str()).collect();
        joined.contains("new ArrayList<>")
            && r.runs
                .iter()
                .any(|run| run.color == TokenColor::Punctuation && run.text.contains('<'))
    }));

    // `calcus/java-4`: `record Complex`, primitive `double`, `Math`, `null`, numbers.
    let (_, r4) = cached_pipeline_output("calcus/java-4");
    let m4 = r4
        .files
        .iter()
        .find(|f| f.path == Path::new("calcus/java/src/main/java/calcus/Main.java"))
        .expect("Main.java in calcus/java-4");
    let m4_rows: Vec<&OutputRow> = m4.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&m4_rows, TokenColor::Keyword, "record"));
    assert!(has_run(&m4_rows, TokenColor::Type, "Complex"));
    assert!(has_run(&m4_rows, TokenColor::Type, "double"));
    assert!(has_run(&m4_rows, TokenColor::Type, "Math"));
    assert!(has_run(&m4_rows, TokenColor::Number, "0.5"));

    // `calcus/java-5`: package split (`@FunctionalInterface`, `Complex::ln`, `"""` text block).
    let (_, r5) = cached_pipeline_output("calcus/java-5");
    let ev5 = r5
        .files
        .iter()
        .find(|f| f.path == Path::new("calcus/java/src/main/java/calcus/Evaluator.java"))
        .expect("Evaluator.java in calcus/java-5");
    let ev5_rows: Vec<&OutputRow> = ev5.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&ev5_rows, TokenColor::Keyword, "package"));
    assert!(has_run(&ev5_rows, TokenColor::Keyword, "import"));
    assert!(has_run(
        &ev5_rows,
        TokenColor::Attribute,
        "FunctionalInterface"
    ));
    assert!(has_run(&ev5_rows, TokenColor::Type, "Complex"));
    assert!(has_run(&ev5_rows, TokenColor::Punctuation, "::"));

    let cli5 = r5
        .files
        .iter()
        .find(|f| f.path == Path::new("calcus/java/src/main/java/calcus/Cli.java"))
        .expect("Cli.java in calcus/java-5");
    let cli5_rows: Vec<&OutputRow> = cli5.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(
        &cli5_rows,
        TokenColor::String,
        "usage: calcus [OPTIONS] [--] <EXPR>..."
    ));
    assert!(has_run(
        &cli5_rows,
        TokenColor::String,
        "--deg              Use degrees"
    ));

    let expr5 = r5
        .files
        .iter()
        .find(|f| f.path == Path::new("calcus/java/src/main/java/calcus/Expr.java"))
        .expect("Expr.java in calcus/java-5");
    let expr5_rows: Vec<&OutputRow> = expr5.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&expr5_rows, TokenColor::Keyword, "sealed"));
    assert!(has_run(&expr5_rows, TokenColor::Keyword, "permits"));

    let exc5 = r5
        .files
        .iter()
        .find(|f| f.path == Path::new("calcus/java/src/main/java/calcus/CalcException.java"))
        .expect("CalcException.java in calcus/java-5");
    let exc5_rows: Vec<&OutputRow> = exc5.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&exc5_rows, TokenColor::Number, "1L"));
}

#[test]
fn test_calcus_java_4_dyck_partner_closure() {
    if !is_golden_initialized() {
        return;
    }

    let (_, r4) = cached_pipeline_output("calcus/java-4");
    let m4 = r4
        .files
        .iter()
        .find(|f| f.path == Path::new("calcus/java/src/main/java/calcus/Main.java"))
        .expect("Main.java in calcus/java-4");
    let rows: Vec<&OutputRow> = m4.hunks.iter().flat_map(|h| &h.rows).collect();

    let format_row_runs = |old_line: u32, new_line: u32| -> String {
        let row = rows
            .iter()
            .find(|r| r.old_line == Some(old_line) && r.new_line == Some(new_line))
            .unwrap_or_else(|| panic!("missing row {old_line}->{new_line} in calcus/java-4"));
        assert_eq!(row.kind, RowKind::Mod);
        let mut merged: Vec<(RunKind, String)> = Vec::new();
        for run in &row.runs {
            if let Some((kind, text)) = merged.last_mut()
                && *kind == run.kind
            {
                text.push_str(&run.text);
            } else {
                merged.push((run.kind, run.text.to_string()));
            }
        }
        let mut out = String::new();
        for (kind, text) in merged {
            match kind {
                RunKind::Ctx => out.push_str(&text),
                RunKind::Del | RunKind::MovedSrc => {
                    out.push_str("[-");
                    out.push_str(&text);
                    out.push(']');
                }
                RunKind::Add | RunKind::MovedTgt => {
                    out.push_str("[+");
                    out.push_str(&text);
                    out.push(']');
                }
            }
        }
        out
    };

    assert_eq!(
        format_row_runs(317, 467),
        "                yield [-Math.floor(]args.get(0)[-)][+.conj()];"
    );
    assert_eq!(
        format_row_runs(346, 483),
        "                yield [-Math.exp(]args.get(0)[-)][+.exp()];"
    );
    assert_eq!(
        format_row_runs(392, 543),
        "        if (![-Double.isFinite(]result[-)][+.isFinite()]) {"
    );
}

#[test]
fn test_calcus_java_4_dyck_partner_rehoming() {
    if !is_golden_initialized() {
        return;
    }

    let (_, r4) = cached_pipeline_output("calcus/java-4");
    let format_file_row_runs = |rel_path: &str, old_line: u32, new_line: u32| -> String {
        let file = r4
            .files
            .iter()
            .find(|f| f.path == Path::new(rel_path))
            .unwrap_or_else(|| panic!("missing file {rel_path} in calcus/java-4"));
        let row = file
            .hunks
            .iter()
            .flat_map(|h| &h.rows)
            .find(|r| r.old_line == Some(old_line) && r.new_line == Some(new_line))
            .unwrap_or_else(|| {
                panic!("missing row {old_line}->{new_line} in {rel_path} of calcus/java-4")
            });
        assert_eq!(row.kind, RowKind::Mod);
        let mut merged: Vec<(RunKind, String)> = Vec::new();
        for run in &row.runs {
            if let Some((kind, text)) = merged.last_mut()
                && *kind == run.kind
            {
                text.push_str(&run.text);
            } else {
                merged.push((run.kind, run.text.to_string()));
            }
        }
        let mut out = String::new();
        for (kind, text) in merged {
            match kind {
                RunKind::Ctx => out.push_str(&text),
                RunKind::Del | RunKind::MovedSrc => {
                    out.push_str("[-");
                    out.push_str(&text);
                    out.push(']');
                }
                RunKind::Add | RunKind::MovedTgt => {
                    out.push_str("[+");
                    out.push_str(&text);
                    out.push(']');
                }
            }
        }
        out
    };

    assert_eq!(
        format_file_row_runs("calcus/java/src/main/java/calcus/Main.java", 313, 463),
        "                yield [-Math.abs][+Complex.real](args.get(0)[+.modulus()]);"
    );
    assert_eq!(
        format_file_row_runs("calcus/java/src/main/java/calcus/Main.java", 321, 471),
        "                yield [-Math.ceil][+Complex.real](args.get(0)[+.re()]);"
    );
    assert_eq!(
        format_file_row_runs("calcus/java/src/test/java/calcus/CalcusTest.java", 49, 56),
        "        assertEq([-0.0][+\"0\"], Main.[+formatComplex(Main.]evaluate(\"log10(1)\")[+, 9)], \"log10(1)\");"
    );
    assert_eq!(
        format_file_row_runs("calcus/java/src/test/java/calcus/CalcusTest.java", 50, 57),
        "        assertEq([-1.0][+\"1\"], Main.[+formatComplex(Main.]evaluate(\"exp(0)\")[+, 9)], \"exp(0)\");"
    );
}

#[test]
fn test_calcus_java_4_2d_cascading_dyck_rehoming() {
    if !is_golden_initialized() {
        return;
    }

    let (_, r4) = cached_pipeline_output("calcus/java-4");
    let main = r4
        .files
        .iter()
        .find(|f| f.path == Path::new("calcus/java/src/main/java/calcus/Main.java"))
        .expect("Main.java in calcus/java-4");
    let format_new_line = |new_line: u32| -> String {
        let row = main
            .hunks
            .iter()
            .flat_map(|h| &h.rows)
            .find(|r| r.new_line == Some(new_line))
            .unwrap_or_else(|| panic!("missing new line {new_line} in Main.java of calcus/java-4"));
        let mut merged: Vec<(RunKind, String)> = Vec::new();
        for run in &row.runs {
            if let Some((kind, text)) = merged.last_mut()
                && *kind == run.kind
            {
                text.push_str(&run.text);
            } else {
                merged.push((run.kind, run.text.to_string()));
            }
        }
        let mut out = String::new();
        for (kind, text) in merged {
            match kind {
                RunKind::Ctx => out.push_str(&text),
                RunKind::Del => {
                    out.push_str("[-");
                    out.push_str(&text);
                    out.push(']');
                }
                RunKind::Add => {
                    out.push_str("[+");
                    out.push_str(&text);
                    out.push(']');
                }
                RunKind::MovedSrc => {
                    out.push_str("[<");
                    out.push_str(&text);
                    out.push(']');
                }
                RunKind::MovedTgt => {
                    out.push_str("[>");
                    out.push_str(&text);
                    out.push(']');
                }
            }
        }
        out
    };

    assert_eq!(
        format_new_line(510),
        "[+                    ][>args.get(1)][+.requireReal(\"min\", call.col())]"
    );
    assert_eq!(format_new_line(511), "[+                ][>)][+)][>;]");
    assert_eq!(
        format_new_line(517),
        "[+                    ][>args.get(1)][+.requireReal(\"max\", call.col())]"
    );
    assert_eq!(format_new_line(518), "[+                ][>)][+)][>;]");
}

#[test]
fn test_calcus_java_4_depth_preserving_container_lift() {
    if !is_golden_initialized() {
        return;
    }

    let (_, r4) = cached_pipeline_output("calcus/java-4");
    let main = r4
        .files
        .iter()
        .find(|f| f.path == Path::new("calcus/java/src/main/java/calcus/Main.java"))
        .expect("Main.java in calcus/java-4");
    let row = main
        .hunks
        .iter()
        .flat_map(|h| &h.rows)
        .find(|r| r.old_line == Some(210) && r.new_line == Some(362))
        .expect("row 210->362 in Main.java of calcus/java-4");
    assert_eq!(row.kind, RowKind::Mod);

    let mut merged: Vec<(RunKind, String)> = Vec::new();
    for run in &row.runs {
        if let Some((kind, text)) = merged.last_mut()
            && *kind == run.kind
        {
            text.push_str(&run.text);
        } else {
            merged.push((run.kind, run.text.to_string()));
        }
    }
    let mut out = String::new();
    for (kind, text) in merged {
        match kind {
            RunKind::Ctx => out.push_str(&text),
            RunKind::Del | RunKind::MovedSrc => {
                out.push_str("[-");
                out.push_str(&text);
                out.push(']');
            }
            RunKind::Add | RunKind::MovedTgt => {
                out.push_str("[+");
                out.push_str(&text);
                out.push(']');
            }
        }
    }
    assert_eq!(
        out,
        "                return new NumberExpr([+Complex.real(]tok.value()[+)]);"
    );
}

#[test]
fn test_calcus_kotlin_highlighting() {
    use diffuse::syntax::color::TokenColor;

    if !is_golden_initialized() {
        return;
    }

    let has_run = |rows: &[&OutputRow], color: TokenColor, needle: &str| {
        rows.iter().any(|r| {
            r.runs
                .iter()
                .any(|run| run.color == color && run.text.contains(needle))
        })
    };

    // `calcus/java-1`: Gradle Kotlin DSL (`.kts`).
    let (_, j1) = cached_pipeline_output("calcus/java-1");
    let gradle = j1
        .files
        .iter()
        .find(|f| f.path == Path::new("calcus/java/build.gradle.kts"))
        .expect("build.gradle.kts in calcus/java-1");
    let gradle_rows: Vec<&OutputRow> = gradle.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&gradle_rows, TokenColor::Keyword, "val"));
    assert!(has_run(&gradle_rows, TokenColor::String, "Main"));
    assert!(has_run(&gradle_rows, TokenColor::Function, "withType"));

    // `calcus/kotlin-1`: Gradle Kotlin DSL (`.kts`) with Kotlin JVM plugin.
    let (_, r1) = cached_pipeline_output("calcus/kotlin-1");
    let k_gradle = r1
        .files
        .iter()
        .find(|f| f.path == Path::new("calcus/kotlin/build.gradle.kts"))
        .expect("build.gradle.kts in calcus/kotlin-1");
    let k_gradle_rows: Vec<&OutputRow> = k_gradle.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&k_gradle_rows, TokenColor::Keyword, "val"));
    assert!(has_run(&k_gradle_rows, TokenColor::Function, "register"));
    assert!(has_run(&k_gradle_rows, TokenColor::Type, "JavaExec"));
    assert!(has_run(&k_gradle_rows, TokenColor::String, "unitTest"));
    assert!(has_run(&k_gradle_rows, TokenColor::Number, "25"));
    assert!(has_run(&k_gradle_rows, TokenColor::Literal, "true"));
    assert!(has_run(&k_gradle_rows, TokenColor::Function, "set"));
    let k_test1 = r1
        .files
        .iter()
        .find(|f| f.path == Path::new("calcus/kotlin/src/test/kotlin/calcus/CalcusTest.kt"))
        .expect("CalcusTest.kt in calcus/kotlin-1");
    let k_test1_rows: Vec<&OutputRow> = k_test1.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&k_test1_rows, TokenColor::Default, "actual"));
    assert!(!has_run(&k_test1_rows, TokenColor::Keyword, "actual"));
    let k_main1 = r1
        .files
        .iter()
        .find(|f| f.path == Path::new("calcus/kotlin/src/main/kotlin/calcus/Main.kt"))
        .expect("Main.kt in calcus/kotlin-1");
    let k_main1_rows: Vec<&OutputRow> = k_main1.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(
        &k_main1_rows,
        TokenColor::Function,
        "mutableListOf"
    ));

    // `calcus/kotlin-3`: sealed interface, data class, nested block comment, KDoc.
    let (_, r3) = cached_pipeline_output("calcus/kotlin-3");
    let m3 = r3
        .files
        .iter()
        .find(|f| f.path == Path::new("calcus/kotlin/src/main/kotlin/calcus/Main.kt"))
        .expect("Main.kt in calcus/kotlin-3");
    let m3_rows: Vec<&OutputRow> = m3.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&m3_rows, TokenColor::Keyword, "sealed"));
    assert!(has_run(&m3_rows, TokenColor::Keyword, "interface"));
    assert!(has_run(&m3_rows, TokenColor::Keyword, "data"));
    assert!(has_run(&m3_rows, TokenColor::Keyword, "fun"));
    assert!(has_run(&m3_rows, TokenColor::Keyword, "when"));
    assert!(has_run(
        &m3_rows,
        TokenColor::Comment,
        "Nested block comment"
    ));
    assert!(has_run(&m3_rows, TokenColor::Attribute, "@param"));
    assert!(has_run(&m3_rows, TokenColor::Attribute, "@return"));

    // `calcus/kotlin-4`: `operator fun`, `companion object`, extension functions, `::`.
    let (_, r4) = cached_pipeline_output("calcus/kotlin-4");
    let m4 = r4
        .files
        .iter()
        .find(|f| f.path == Path::new("calcus/kotlin/src/main/kotlin/calcus/Main.kt"))
        .expect("Main.kt in calcus/kotlin-4");
    let m4_rows: Vec<&OutputRow> = m4.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&m4_rows, TokenColor::Keyword, "operator"));
    assert!(has_run(&m4_rows, TokenColor::Keyword, "companion"));
    assert!(has_run(&m4_rows, TokenColor::Keyword, "object"));
    assert!(has_run(&m4_rows, TokenColor::Type, "Complex"));
    assert!(has_run(&m4_rows, TokenColor::Type, "Double"));

    // `calcus/kotlin-5`: `@get:JvmName`, `@JvmStatic`, raw triple-quoted string with `$VERSION`.
    let (_, r5) = cached_pipeline_output("calcus/kotlin-5");
    let c5 = r5
        .files
        .iter()
        .find(|f| f.path == Path::new("calcus/kotlin/src/main/kotlin/calcus/Complex.kt"))
        .expect("Complex.kt in calcus/kotlin-5");
    let c5_rows: Vec<&OutputRow> = c5.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&c5_rows, TokenColor::Attribute, "@get"));
    assert!(has_run(&c5_rows, TokenColor::Punctuation, ":"));
    assert!(has_run(&c5_rows, TokenColor::Attribute, "JvmName"));
    assert!(has_run(&c5_rows, TokenColor::Attribute, "@JvmStatic"));
    assert!(has_run(&c5_rows, TokenColor::Keyword, "get"));

    let p5 = r5
        .files
        .iter()
        .find(|f| f.path == Path::new("calcus/kotlin/src/main/kotlin/calcus/Parser.kt"))
        .expect("Parser.kt in calcus/kotlin-5");
    let p5_rows: Vec<&OutputRow> = p5.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&p5_rows, TokenColor::Default, "open"));
    assert!(!has_run(&p5_rows, TokenColor::Keyword, "open"));
    assert!(has_run(&p5_rows, TokenColor::Default, "inner"));
    assert!(!has_run(&p5_rows, TokenColor::Keyword, "inner"));

    let cli5 = r5
        .files
        .iter()
        .find(|f| f.path == Path::new("calcus/kotlin/src/main/kotlin/calcus/Cli.kt"))
        .expect("Cli.kt in calcus/kotlin-5");
    let cli5_rows: Vec<&OutputRow> = cli5.hunks.iter().flat_map(|h| &h.rows).collect();
    assert!(has_run(&cli5_rows, TokenColor::String, "USAGE:"));
    assert!(has_run(&cli5_rows, TokenColor::Default, "VERSION"));
}
