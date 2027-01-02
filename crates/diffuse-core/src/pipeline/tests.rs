use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use diffuse_syntax::color::TokenColor;

use super::*;
use crate::{
    lcs::word_spans,
    merge::{RunKind, display_text},
    parse::{AddLine, DelLine, DiffFile, Row, RowKind},
};

#[test]
fn test_mod_comment_row_preserves_comment_color_after_subword_fill() {
    let diff = "diff --git a/test.rs b/test.rs\n--- a/test.rs\n+++ b/test.rs\n@@ -1,1 +1,1 @@\n-// The lowest layer the lower-walk may descend to: a directory found with\n+// The deepest layer the below-walk may descend to: a directory found with\n";
    let mut new_content = HashMap::new();
    new_content.insert(
        PathBuf::from("test.rs"),
        "// The deepest layer the below-walk may descend to: a directory found with\n".to_string(),
    );
    let output = run_pipeline(diff, Some(new_content));
    let row = &output.files[0].hunks[0].rows[0];
    let common_after = row.runs.iter().find(|r| r.text.contains("layer the"));
    assert!(common_after.is_some(), "common run 'layer the' exists");
    assert_eq!(
        common_after.unwrap().color,
        TokenColor::Comment,
        "text after fill preserves com color"
    );
}

#[test]
fn test_comment_reflow_del_span_positioning() {
    // Row 1078: `lowers` is deleted before `non-top-upper layers` is added, and
    // trailing `layer's markers —` lands at the end
    let old_1078 = "// Walk the lowers top → bottom, honoring each layer's markers —";
    let new_1078 = "// Walk the non-top-upper layers top → bottom, honoring each";
    let r_1078 = Row::mod_with_spans(
        DelLine::new(1078, old_1078),
        AddLine::new(1078, new_1078),
        word_spans(old_1078, new_1078),
    );
    let runs_1078 = crate::merge::merged_runs(&r_1078);
    let non_common_1078: Vec<(RunKind, &str)> = runs_1078
        .iter()
        .filter(|r| r.kind != RunKind::Ctx)
        .map(|r| (r.kind, r.text))
        .collect();
    assert_eq!(
        non_common_1078,
        vec![
            (RunKind::Del, "lowers"),
            (RunKind::Add, "non-top-upper layers"),
            (RunKind::Del, " layer's markers —"),
        ],
        "1078: lowers deletes before non-top-upper layers adds, layer's markers strikes at end"
    );

    // Row 1079: `layer's markers — ` adds at start, `upper`->`layer` pairs,
    // `whiteouts...` strikes at end of `carries` (not inside `ca...rries`)
    let old_1079 = "// a frozen (snapshotted) upper carries whiteouts and opaque dirs";
    let new_1079 = "// layer's markers — a frozen (snapshotted) layer carries";
    let r_1079 = Row::mod_with_spans(
        DelLine::new(1079, old_1079),
        AddLine::new(1079, new_1079),
        word_spans(old_1079, new_1079),
    );
    let runs_1079 = crate::merge::merged_runs(&r_1079);
    let non_common_1079: Vec<(RunKind, &str)> = runs_1079
        .iter()
        .filter(|r| r.kind != RunKind::Ctx)
        .map(|r| (r.kind, r.text))
        .collect();
    assert_eq!(
        non_common_1079,
        vec![
            (RunKind::Add, "layer's markers — "),
            (RunKind::Del, "upper"),
            (RunKind::Add, "layer"),
            (RunKind::Del, " whiteouts and opaque dirs"),
        ],
        "1079: layer's markers adds at start, upper->layer pairs, whiteouts strikes at end of carries"
    );
}

#[test]
fn test_wire_reconstruct_and_reverse() {
    let diff = "diff --git a/src/a.rs b/src/a.rs
index 111..222 100644
--- a/src/a.rs
+++ b/src/a.rs
@@ -10,1 +10,2 @@ fn old() {
-old line one
+new line one
+new line two
";
    let mut new_content = HashMap::new();
    new_content.insert(
        PathBuf::from("src/a.rs"),
        "new line one\nnew line two".to_string(),
    );

    let wire = run_pipeline(diff, Some(new_content));
    let reconstructed_files = wire.reconstruct();
    assert_eq!(reconstructed_files.len(), 1);
    assert_eq!(reconstructed_files[0].path, Path::new("src/a.rs"));

    // Involution on wire output: wire.reverse().reverse() == wire
    let wire_rev = wire.clone().reverse();
    assert_eq!(wire_rev.clone().reverse(), wire);

    // Reconstruct from reverse wire matches reversed AST files
    let rev_files_from_wire = wire_rev.reconstruct();
    let rev_files_direct: Vec<DiffFile> = reconstructed_files
        .into_iter()
        .map(DiffFile::reverse)
        .collect();
    assert_eq!(rev_files_from_wire[0].path, rev_files_direct[0].path);
    assert_eq!(
        rev_files_from_wire[0].hunks.len(),
        rev_files_direct[0].hunks.len()
    );
    for (h1, h2) in rev_files_from_wire[0]
        .hunks
        .iter()
        .zip(rev_files_direct[0].hunks.iter())
    {
        assert_eq!(h1.old_start, h2.old_start);
        assert_eq!(h1.new_start, h2.new_start);
        assert_eq!(h1.rows.len(), h2.rows.len());
        for (r1, r2) in h1.rows.iter().zip(h2.rows.iter()) {
            assert_eq!(r1.kind(), r2.kind());
            assert_eq!(r1.text(), r2.text());
            assert_eq!(r1.new_line(), r2.new_line());
            assert_eq!(r1.old_line(), r2.old_line());
        }
    }
}

#[test]
fn test_run_pipeline_full_with_old_contents() {
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -250,2 +250,2 @@\n                     origin: Mount::Overlay {\n-                    resolved_layers: unresolved,\n+                    layers: unresolved,\n";
    let mut new_content = HashMap::new();
    new_content.insert(
        PathBuf::from("src/lib.rs"),
        "pub fn into_filesystem() {\n    Box::new(OverlayFilesystem {\n        layers: unresolved,\n    })\n}".to_string(),
    );
    let mut old_content = HashMap::new();
    old_content.insert(
        PathBuf::from("src/lib.rs"),
        "pub fn into_filesystem() {\n    Box::new(OverlayFilesystem {\n        resolved_layers: unresolved,\n    })\n}".to_string(),
    );
    let out = run_pipeline_full(
        diff,
        Some(new_content),
        Some(old_content),
        PipelineOptions::default(),
    );
    let mod_row = out.files[0].hunks[0]
        .rows
        .iter()
        .find(|r| r.kind == RowKind::Mod);
    assert!(
        mod_row.is_some(),
        "resolved_layers and layers pair into a Mod row"
    );
    let runs = &mod_row.unwrap().runs;
    let del_run = runs.iter().find(|r| r.kind == RunKind::Del);
    assert_eq!(del_run.map(|r| r.text.as_str()), Some("resolved_"));
}

#[test]
fn test_cargo_config_toml_runner_pairing() {
    let diff = r#"diff --git a/.cargo/config.toml b/.cargo/config.toml
index 759adaf..fbe3b20 100644
--- a/.cargo/config.toml
+++ b/.cargo/config.toml
@@ -1,5 +1,9 @@
 [env]
 CARGO_WORKSPACE_DIR = { value = "", relative = true }
+RUST_TEST_THREADS = { value = "4" }
+
+[alias]
+regen = "run -p linux --bin mirage-registry-gen --target x86_64-unknown-linux-gnu -- src/registry/generated.rs"

 [build]
 target = [ "x86_64-unknown-linux-musl", "x86_64-unknown-linux-gnu" ]
@@ -7,23 +11,30 @@ target = [ "x86_64-unknown-linux-musl", "x86_64-unknown-linux-gnu" ]
 [target.x86_64-unknown-linux-musl]
 linker = "clang"
 rustflags = [ "-C", "target-feature=+crt-static", "-C", "link-arg=-fuse-ld=mold" ]
-runner = ["sh", "-c", 'if [ "$(uname -m)" = "x86_64" ]; then echo "Running on x86_64: $*"; "$@"; else echo "WARNING: Skipping runner on non-x86_64 arch (got $(uname -m))"; exit 1; fi', "--"]
+runner = ["sh", "-c", 'if [ "$(uname -m)" = "x86_64" ]; then "$@"; fi', "--"]

 [target.x86_64-unknown-linux-gnu]
 linker = "clang"
 rustflags = ["-C", "link-arg=-fuse-ld=mold"]
-runner = ["sh", "-c", 'if [ "$(uname -m)" = "x86_64" ]; then echo "Running on x86_64: $*"; "$@"; else echo "WARNING: Skipping runner on non-x86_64 arch (got $(uname -m))"; exit 1; fi', "--"]
+runner = ["sh", "-c", 'if [ "$(uname -m)" = "x86_64" ]; then "$@"; fi', "--"]

 [target.aarch64-unknown-linux-musl.env]
 RUST_TEST_THREADS = "1"

 [target.aarch64-unknown-linux-musl]
 linker = "aarch64-linux-gnu-gcc"
-rustflags = ["-C", "target-feature=+crt-static"]
-runner = "qemu-aarch64-static"
+rustflags = ["-C", "target-feature=+crt-static", "--cfg", 'remote_exec="adb"']
+runner = ["sh", "-c", 'BIN=${1##*/}; if [ -n "$MIRAGE_REMOTE_HOST" ] && [ ! "${BIN#e2e-}" = "$BIN" ]; then $CARGO_WORKSPACE_DIR/scripts/android-test-runner "$@"; else qemu-aarch64-static "$@"; fi', "--"]

 [target.aarch64-linux-android]
 # Linker is provided via CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER in the environment
 # to keep this file agnostic of the local build environment.
-rustflags = []
-runner = ["sh", "-c", 'if [ "$(uname -m)" = "aarch64" ]; then "$@"; fi', "--"]
+rustflags = ["--cfg", 'remote_exec="adb"']
+runner = "scripts/android-test-runner"
+
+[target.x86_64-linux-android]
+# Linker is provided via CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER in the environment
+# to keep this file agnostic of the local build environment.
+rustflags = ["--cfg", 'remote_exec="adb"']
+runner = "scripts/android-test-runner"
+"#;
    let mut new_content = HashMap::new();
    new_content.insert(
        PathBuf::from(".cargo/config.toml"),
        r#"[env]
CARGO_WORKSPACE_DIR = { value = "", relative = true }
RUST_TEST_THREADS = { value = "4" }

[alias]
regen = "run -p linux --bin mirage-registry-gen --target x86_64-unknown-linux-gnu -- src/registry/generated.rs"

[build]
target = [ "x86_64-unknown-linux-musl", "x86_64-unknown-linux-gnu" ]

[target.x86_64-unknown-linux-musl]
linker = "clang"
rustflags = [ "-C", "target-feature=+crt-static", "-C", "link-arg=-fuse-ld=mold" ]
runner = ["sh", "-c", 'if [ "$(uname -m)" = "x86_64" ]; then "$@"; fi', "--"]

[target.x86_64-unknown-linux-gnu]
linker = "clang"
rustflags = ["-C", "link-arg=-fuse-ld=mold"]
runner = ["sh", "-c", 'if [ "$(uname -m)" = "x86_64" ]; then "$@"; fi', "--"]

[target.aarch64-unknown-linux-musl.env]
RUST_TEST_THREADS = "1"

[target.aarch64-unknown-linux-musl]
linker = "aarch64-linux-gnu-gcc"
rustflags = ["-C", "target-feature=+crt-static", "--cfg", 'remote_exec="adb"']
runner = ["sh", "-c", 'BIN=${1##*/}; if [ -n "$MIRAGE_REMOTE_HOST" ] && [ ! "${BIN#e2e-}" = "$BIN" ]; then $CARGO_WORKSPACE_DIR/scripts/android-test-runner "$@"; else qemu-aarch64-static "$@"; fi', "--"]

[target.aarch64-linux-android]
# Linker is provided via CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER in the environment
# to keep this file agnostic of the local build environment.
rustflags = ["--cfg", 'remote_exec="adb"']
runner = "scripts/android-test-runner"

[target.x86_64-linux-android]
# Linker is provided via CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER in the environment
# to keep this file agnostic of the local build environment.
rustflags = ["--cfg", 'remote_exec="adb"']
runner = "scripts/android-test-runner"
"#.to_string(),
    );

    let output = run_pipeline_full(diff, Some(new_content), None, PipelineOptions::default());
    let rows = &output.files[0].hunks[0].rows;

    // 1. Assert that there is NO floating del under [env] (between lines 1 and
    //    6)
    for r in &rows[..6] {
        assert_ne!(
            r.kind,
            RowKind::Del,
            "no del rows should float into the top [env] section"
        );
    }

    // 2. Assert that runner in x86_64-unknown-linux-musl is paired as 1-to-1
    //    Mod (old 10 -> new 14)
    let musl_runner = rows.iter().find(|r| r.new_line == Some(14));
    assert!(musl_runner.is_some());
    assert_eq!(musl_runner.unwrap().kind, RowKind::Mod);
    assert_eq!(musl_runner.unwrap().old_line, Some(10));

    // 3. Assert that runner in x86_64-unknown-linux-gnu is paired as 1-to-1 Mod
    //    (old 15 -> new 19)
    let gnu_runner = rows.iter().find(|r| r.new_line == Some(19));
    assert!(gnu_runner.is_some());
    assert_eq!(gnu_runner.unwrap().kind, RowKind::Mod);
    assert_eq!(gnu_runner.unwrap().old_line, Some(15));

    // 4. The aarch64-musl runner is replaced wholesale: the old short command
    //    is deleted and the new scripted runner is added.
    let aarch64_musl_runner = rows.iter().find(|r| r.new_line == Some(27));
    assert!(aarch64_musl_runner.is_some());
    assert_eq!(aarch64_musl_runner.unwrap().kind, RowKind::Add);
    assert_eq!(aarch64_musl_runner.unwrap().old_line, None);
    assert!(
        rows.iter()
            .any(|r| r.kind == RowKind::Del && r.old_line == Some(23))
    );

    // 5. The aarch64-linux-android runner is replaced wholesale (just like
    //    aarch64-musl above): once MDL coarsening prunes stray quote/hyphen
    //    punctuation bridges inside the old shell command, the old scripted
    //    runner is deleted and both new short string runners are additions.
    let android_runner = rows.iter().find(|r| r.new_line == Some(33));
    assert!(android_runner.is_some());
    assert_eq!(android_runner.unwrap().kind, RowKind::Add);
    assert_eq!(android_runner.unwrap().old_line, None);
    let android_runner_tail = rows.iter().find(|r| r.new_line == Some(39));
    assert!(android_runner_tail.is_some());
    assert_eq!(android_runner_tail.unwrap().kind, RowKind::Add);
    assert_eq!(android_runner_tail.unwrap().old_line, None);
    assert!(
        rows.iter()
            .any(|r| r.kind == RowKind::Del && r.old_line == Some(29))
    );

    // 6. With the scripted runner dissolved wholesale, `old 28` (`rustflags`)
    //    stays in its own `[target.aarch64-linux-android]` section (`new 32`),
    //    and the newly added `[target.x86_64-linux-android]` block (`new 38`)
    //    stays an addition.
    let android_rustflags = rows.iter().find(|r| r.new_line == Some(32));
    assert!(android_rustflags.is_some());
    assert_eq!(android_rustflags.unwrap().kind, RowKind::Mod);
    assert_eq!(android_rustflags.unwrap().old_line, Some(28));
    let android_rustflags_tail = rows.iter().find(|r| r.new_line == Some(38));
    assert!(android_rustflags_tail.is_some());
    assert_eq!(android_rustflags_tail.unwrap().kind, RowKind::Add);
    assert_eq!(android_rustflags_tail.unwrap().old_line, None);
}

#[test]
fn test_visible_context_rows_populate_text() {
    let diff = r#"diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 fn foo() {
-    let x = 1;
+    let x = 2;
 }
"#;
    let new_content_str = "fn foo() {\n    let x = 2;\n}";
    let mut new_content = HashMap::new();
    new_content.insert(PathBuf::from("src/lib.rs"), new_content_str.to_string());

    let output = run_pipeline(diff, Some(new_content));
    assert_eq!(output.files.len(), 1);
    let file = &output.files[0];
    assert!(
        !file.new_content.is_empty(),
        "file.new_content must not be empty"
    );

    let ctx_rows: Vec<_> = file
        .iter_rows()
        .filter(|r| r.kind == RowKind::Ctx)
        .collect();
    assert_eq!(
        ctx_rows.len(),
        2,
        "must have visible context rows: 'fn foo() {{' and '}}'"
    );
    assert_eq!(ctx_rows[0].text(), "fn foo() {");
    assert_eq!(ctx_rows[1].text(), "}");
}

#[test]
fn test_run_pipeline_with_no_contents_autonomous() {
    let diff = r#"diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,4 +1,4 @@
 fn foo() {
-    let x = 1;
+    let x = 2;
     return x;
 }
"#;
    let output = run_pipeline_diff(diff);
    assert_eq!(output.files.len(), 1);
    let file = &output.files[0];
    assert_eq!(file.path, Path::new("src/lib.rs"));
    assert_eq!(file.hunks.len(), 1);
    assert_eq!(file.hunks[0].rows.len(), 4); // Ctx, Mod, Ctx, Ctx
    assert_eq!(file.new_content.len(), 4);
    assert_eq!(file.old_content.len(), 4);
}

#[test]
fn leading_indent_shift_row_runs_satisfy_wire_invariants() {
    // The 12→20 space indent shift with a mid-line rewrite (merge/mod.rs:558
    // in the diffuse-history-mid corpus): the wire runs must concatenate to
    // the row's display text, and stripping the del runs must leave exactly
    // the new line.
    let diff = "\
diff --git a/src/merge/mod.rs b/src/merge/mod.rs
index 1111111..2222222 100644
--- a/src/merge/mod.rs
+++ b/src/merge/mod.rs
@@ -556,5 +556,5 @@
         }
             if same_kind && share > 0 {
-            last.text.push_str(&run.text);
+                    last.text.len() + run.text.len(),
             } else {
                 out.push(run.clone());
";
    let output = run_pipeline(diff, None);
    let mut checked = 0;
    for f in &output.files {
        for h in &f.hunks {
            for r in &h.rows {
                if r.kind != RowKind::Mod {
                    continue;
                }
                checked += 1;
                let concat: String = r.runs.iter().map(|x| x.text.as_str()).collect();
                assert_eq!(
                    concat,
                    display_text(&Row::from(r)),
                    "runs must concatenate to the display text"
                );
                let kept: String = r
                    .runs
                    .iter()
                    .filter(|x| x.kind != RunKind::Del)
                    .map(|x| x.text.as_str())
                    .collect();
                assert_eq!(kept, r.text(), "strike-removed runs must be the new line");
            }
        }
    }
    assert_eq!(checked, 1, "the crafted diff yields exactly one mod row");
}

#[test]
fn test_moved_line_source_in_source_hunk_and_target_in_target_hunk() {
    let diff = r#"diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -10,4 +10,3 @@
 fn alpha() {
-    moved_statement();
     remain_a();
 }
@@ -50,3 +49,4 @@
 fn beta() {
+    moved_statement();
     remain_b();
 }
"#;
    let output = run_pipeline_diff(diff);
    assert_eq!(output.files.len(), 1);
    let file = &output.files[0];
    assert_eq!(file.hunks.len(), 2);

    // Hunk 0 (source) has the MovSource row
    let h0_mov_src = file.hunks[0]
        .rows
        .iter()
        .find(|r| r.mov_side == Some(MovSide::Src));
    assert!(
        h0_mov_src.is_some(),
        "Hunk 0 (source) must contain the MovSide::Src row"
    );
    let src_row = h0_mov_src.unwrap();
    assert_eq!(src_row.old_line, Some(11));
    assert_eq!(src_row.new_line, None);
    assert_eq!(src_row.text(), "    moved_statement();");

    // Hunk 0 must NOT contain MovSide::Tgt
    assert!(
        file.hunks[0]
            .rows
            .iter()
            .all(|r| r.mov_side != Some(MovSide::Tgt)),
        "Hunk 0 must not contain MovSide::Tgt"
    );

    // Hunk 1 (target) has the MovTarget row
    let h1_mov_tgt = file.hunks[1]
        .rows
        .iter()
        .find(|r| r.mov_side == Some(MovSide::Tgt));
    assert!(
        h1_mov_tgt.is_some(),
        "Hunk 1 (target) must contain the MovSide::Tgt row"
    );
    let tgt_row = h1_mov_tgt.unwrap();
    assert_eq!(tgt_row.new_line, Some(50));
    assert_eq!(tgt_row.text(), "    moved_statement();");

    // Hunk 1 must NOT contain MovSide::Src
    assert!(
        file.hunks[1]
            .rows
            .iter()
            .all(|r| r.mov_side != Some(MovSide::Src)),
        "Hunk 1 must not contain MovSide::Src"
    );

    // In flattened file.rows: the source and target rows must be in separate
    // positions
    let all_rows: Vec<_> = file.iter_rows().collect();
    let src_idx = all_rows
        .iter()
        .position(|r| r.mov_side == Some(MovSide::Src))
        .expect("source row in file hunks");
    let tgt_idx = all_rows
        .iter()
        .position(|r| r.mov_side == Some(MovSide::Tgt))
        .expect("target row in file hunks");

    assert!(
        src_idx < tgt_idx,
        "Source row must appear before target row in file.rows"
    );
    // They must not be adjacent (they belong to separate hunks)
    assert!(
        tgt_idx - src_idx > 1,
        "Source and target rows must not be adjacent when separated by hunks: src at {src_idx}, tgt at {tgt_idx}"
    );
}

#[test]
fn test_pipeline_pure_rename_renders_entire_file_as_context() {
    let diff = "diff --git a/old.rs b/new.rs\nsimilarity index 100%\nrename from old.rs\nrename to new.rs\n";
    let mut new_content = HashMap::new();
    new_content.insert(
        PathBuf::from("new.rs"),
        "fn alpha() {\n    println!(\"hello\");\n}\n".to_string(),
    );
    let output = run_pipeline(diff, Some(new_content));
    assert_eq!(output.files.len(), 1);
    let f = &output.files[0];
    assert_eq!(f.path, Path::new("new.rs"));
    assert_eq!(f.old_path, Some(PathBuf::from("old.rs")));
    assert_eq!(f.status, "renamed");
    assert_eq!(f.counts.adds, 0);
    assert_eq!(f.counts.dels, 0);
    assert_eq!(f.counts.mods, 0);
    assert_eq!(f.counts.movs, 0);
    assert_eq!(f.hunks.len(), 1);
    assert_eq!(f.hunks[0].rows.len(), 3);
    assert_eq!(f.hunks[0].rows[0].kind, RowKind::Ctx);
    assert_eq!(f.hunks[0].rows[0].text(), "fn alpha() {");
    assert_eq!(f.hunks[0].rows[0].new_line, Some(1));
    assert_eq!(f.hunks[0].rows[0].old_line, Some(1));
    assert_eq!(f.hunks[0].rows[1].kind, RowKind::Ctx);
    assert_eq!(f.hunks[0].rows[1].text(), "    println!(\"hello\");");
    assert_eq!(f.hunks[0].rows[2].kind, RowKind::Ctx);
    assert_eq!(f.hunks[0].rows[2].text(), "}");
    assert_eq!(f.hunks[0].rows.len(), 3);
}

#[test]
fn test_head_commit_hunk_render() {
    let diff = r#"diff --git a/crates/diffuse-core/src/moves/mod.rs b/crates/diffuse-core/src/moves/mod.rs
--- a/crates/diffuse-core/src/moves/mod.rs
+++ b/crates/diffuse-core/src/moves/mod.rs
@@ -143,14 +147,61 @@ pub fn mark_moves(f: &mut DiffFile) {
             if matches!(r, Row::Del { .. }) {
                 run.push((hi, ri));
             } else {
-                // flush the run
-                if !run.is_empty() && !moved_dels.contains(&run[0]) {
-                    unmark_positions
-                        .extend(run.iter().copied().filter(|pos| moved_dels.contains(pos)));
+                if !run.is_empty() {
+                    let moved_in_run: Vec<RowPos> = run
+                        .iter()
+                        .copied()
+                        .filter(|pos| moved_dels.contains(pos))
+                        .collect();
+                    if run.len() > 1
+                        && (moved_in_run.len() < 2
+                            || !moved_dels.contains(&run[0])
+                            || moved_in_run.len() < run.len())
+                    {
+                        let prefix_len = run
+                            .iter()
+                            .take_while(|pos| moved_dels.contains(pos))
+                            .count();
+                        if prefix_len < 2 || prefix_len < moved_in_run.len() {
+                            unmark_positions.extend(moved_in_run);
+                        } else {
+                            unmark_positions.extend(
+                                run.iter()
+                                    .skip(prefix_len)
+                                    .copied()
+                                    .filter(|pos| moved_dels.contains(pos)),
+                            );
+                        }
+                    }
+                }
                 run.clear();
             }
         }
-        if !run.is_empty() && !moved_dels.contains(&run[0]) {
-            unmark_positions.extend(run.iter().copied().filter(|pos| moved_dels.contains(pos)));
+        if !run.is_empty() {
+            let moved_in_run: Vec<RowPos> = run
+                .iter()
+                .copied()
+                .filter(|pos| moved_dels.contains(pos))
+                .collect();
+            if run.len() > 1
+                && (moved_in_run.len() < 2
+                    || !moved_dels.contains(&run[0])
+                    || moved_in_run.len() < run.len())
+            {
+                let prefix_len = run
+                    .iter()
+                    .take_while(|pos| moved_dels.contains(pos))
+                    .count();
+                if prefix_len < 2 || prefix_len < moved_in_run.len() {
+                    unmark_positions.extend(moved_in_run);
+                } else {
+                    unmark_positions.extend(
+                        run.iter()
+                            .skip(prefix_len)
+                            .copied()
+                            .filter(|pos| moved_dels.contains(pos)),
+                    );
+                }
+            }
         }
     }
"#;

    let output = run_pipeline_diff(diff);
    assert_eq!(output.files.len(), 1);
    let rows = &output.files[0].hunks[0].rows;

    let r150 = rows
        .iter()
        .find(|r| r.text().trim() == "if !run.is_empty() {")
        .expect("line 150 row");
    assert_eq!(
        r150.kind,
        crate::parse::RowKind::Mod,
        "line 150 should pair with the old if statement as Mod"
    );
    assert_eq!(
        r150.old_text().trim(),
        "if !run.is_empty() && !moved_dels.contains(&run[0]) {"
    );
    assert_eq!(
        r150.spans().del,
        vec![(35, 68)],
        "parentheses of !run.is_empty() must remain intact and not split"
    );
    assert_eq!(r150.spans().add, vec![]);

    let r156 = rows
        .iter()
        .find(|r| r.text().trim() == "if run.len() > 1")
        .expect("line 156 row");
    assert_eq!(
        r156.kind,
        crate::parse::RowKind::Add,
        "line 156 should be a clean pure Add"
    );
    assert_eq!(r156.old_text(), "");

    let r154 = rows
        .iter()
        .find(|r| r.old_line == Some(154))
        .expect("line 154 row");
    // Old line 154
    // (`unmark_positions.extend(run.iter().copied().filter(...));`)
    // expands directly into the multi-line call starting at new line 198
    // (`unmark_positions.extend(\n run.iter().skip(prefix_len)...`), rather
    // than pairing with the unrelated `moved_in_run` branch at line 196.
    assert_eq!(r154.kind, crate::parse::RowKind::Mod);
    assert_eq!(r154.new_line, Some(198));

    let r_filter = rows
        .iter()
        .find(|r| r.text().trim() == ".filter(|pos| moved_dels.contains(pos)),")
        .expect("filter row");
    // The filter row exists verbatim on the old side, so it aligns rather
    // than appearing as new content.
    assert_eq!(r_filter.kind, crate::parse::RowKind::Mod);
}

#[test]
fn test_pipeline_options_token_product_cap_controls_subword_granularity() {
    let diff = r#"diff --git a/test.txt b/test.txt
--- a/test.txt
+++ b/test.txt
@@ -1,1 +1,1 @@
-alpha beta gamma delta epsilon zeta eta theta iota kappa
+lambda mu nu xi omicron pi rho sigma tau upsilon
"#;

    let opts_low = PipelineOptions::default().with_token_product_cap(10);
    let out_low = run_pipeline_full(diff, None, None, opts_low);
    let row_low = &out_low.files[0].hunks[0].rows[0];
    assert_eq!(row_low.kind, crate::parse::RowKind::Del);

    let opts_high = PipelineOptions::default().with_token_product_cap(250_000);
    let out_high = run_pipeline_full(diff, None, None, opts_high);
    assert_eq!(out_high.files.len(), 1);
}

#[test]
fn test_long_markdown_table_row_pairs_as_mod_past_token_product_cap() {
    let prefix = "shared_token ".repeat(260);
    let suffix = " trailing_token".repeat(25);
    let old_row =
        format!("| `ProcessEnvironment` | `process_env.rs` | {prefix}old_clause{suffix} |");
    let new_row =
        format!("| `ProcessEnvironment` | `process_env.rs` | {prefix}new_clause{suffix} |");
    assert!(
        crate::lcs::tokenize_line(&old_row).count() * crate::lcs::tokenize_line(&new_row).count()
            > crate::lcs::DEFAULT_TOKEN_PRODUCT_CAP
    );
    let diff = format!(
        "diff --git a/AGENTS.md b/AGENTS.md\n--- a/AGENTS.md\n+++ b/AGENTS.md\n@@ -1,1 +1,1 @@\n-{old_row}\n+{new_row}\n"
    );
    let out = run_pipeline_full(&diff, None, None, PipelineOptions::default());
    let rows = &out.files[0].hunks[0].rows;
    assert_eq!(
        rows.len(),
        1,
        "long edited Markdown table row must pair into a single Mod row, got {} rows",
        rows.len()
    );
    assert_eq!(rows[0].kind, crate::parse::RowKind::Mod);

    // Genuinely unrelated long lines still stay pure Del + Add.
    let old_unrel: String = (0..280).map(|i| format!("oldword{i} ")).collect();
    let new_unrel: String = (0..280).map(|i| format!("newword{i} ")).collect();
    let unrel_diff = format!(
        "diff --git a/AGENTS.md b/AGENTS.md\n--- a/AGENTS.md\n+++ b/AGENTS.md\n@@ -1,1 +1,1 @@\n-{old_unrel}\n+{new_unrel}\n"
    );
    let out_unrel = run_pipeline_full(&unrel_diff, None, None, PipelineOptions::default());
    assert!(
        out_unrel.files[0].hunks[0]
            .rows
            .iter()
            .all(|r| r.kind == crate::parse::RowKind::Del || r.kind == crate::parse::RowKind::Add),
        "unrelated long lines past cap must stay Del + Add"
    );
}

#[test]
fn test_pipeline_options_cluster_product_cap_controls_wholesale_fallback() {
    let mut diff = String::from(
        "diff --git a/test.rs b/test.rs\n--- a/test.rs\n+++ b/test.rs\n@@ -1,15 +1,15 @@\n",
    );
    for i in 1..=15 {
        diff.push_str(&format!("-fn func_{i}() {{ let val = {i}; }}\n"));
    }
    for i in 1..=15 {
        diff.push_str(&format!("+fn func_{i}() {{ let val = {i} + 1; }}\n"));
    }

    let opts_low = PipelineOptions::default().with_cluster_product_cap(50);
    let out_low = run_pipeline_full(&diff, None, None, opts_low);
    // Under low cap (15 * 15 = 225 > 50), cluster falls back to wholesale pure
    // Del then pure Add
    assert!(
        out_low.files[0].hunks[0]
            .rows
            .iter()
            .all(|r| r.kind == crate::parse::RowKind::Del || r.kind == crate::parse::RowKind::Add)
    );

    let opts_high = PipelineOptions::default().with_cluster_product_cap(100_000);
    let out_high = run_pipeline_full(&diff, None, None, opts_high);
    // Under high cap, lines pair into Mod rows
    assert!(
        out_high.files[0].hunks[0]
            .rows
            .iter()
            .any(|r| r.kind == crate::parse::RowKind::Mod)
    );
}

#[test]
fn test_pipeline_low_caps_do_not_leak_across_multi_hunk_rayon_runs() {
    let mut low_diff = String::from(
        "diff --git a/low.rs b/low.rs\n--- a/low.rs\n+++ b/low.rs\n@@ -1,15 +1,15 @@\n",
    );
    for i in 1..=15 {
        low_diff.push_str(&format!("-fn low_{i}() {{ let val = {i}; }}\n"));
    }
    for i in 1..=15 {
        low_diff.push_str(&format!("+fn low_{i}() {{ let val = {i} + 1; }}\n"));
    }
    let opts_low = PipelineOptions::default()
        .with_cluster_product_cap(50)
        .with_token_product_cap(10);
    for _ in 0..8 {
        let low_out = run_pipeline_full(&low_diff, None, None, opts_low.clone());
        assert!(
            low_out.files[0].hunks[0]
                .rows
                .iter()
                .all(|r| r.kind != crate::parse::RowKind::Mod)
        );
    }

    // Subsequent multi-hunk diff with default caps must pair every hunk into
    // Mod rows even when inner Rayon workers previously ran the low-cap job.
    let mut multi =
        String::from("diff --git a/multi.rs b/multi.rs\n--- a/multi.rs\n+++ a/multi.rs\n");
    for h in 0..6 {
        let start = h * 40 + 1;
        multi.push_str(&format!("@@ -{start},12 +{start},12 @@\n"));
        for i in 0..12 {
            multi.push_str(&format!("-fn f_{h}_{i}() {{ let value_{i} = {i}; }}\n"));
        }
        for i in 0..12 {
            multi.push_str(&format!("+fn f_{h}_{i}() {{ let value_{i} = {i} + 1; }}\n"));
        }
    }
    let out = run_pipeline_full(&multi, None, None, PipelineOptions::default());
    assert_eq!(out.files[0].hunks.len(), 6);
    for (hi, hunk) in out.files[0].hunks.iter().enumerate() {
        assert!(
            hunk.rows
                .iter()
                .any(|r| r.kind == crate::parse::RowKind::Mod),
            "hunk {hi} must not inherit a stale low cluster cap from a Rayon worker"
        );
    }
}

#[test]
fn test_pipeline_notes_counts_with_resolved_repo() {
    let diff = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,2 +1,2 @@\n-old one\n+new one\n old two\n";
    let mut db = crate::notes::NotesDB::new();
    for (i, text) in ["note one", "note two"].iter().enumerate() {
        db.add(
            "",
            ReviewNote {
                id: format!("n{i}"),
                file: PathBuf::from("a.txt"),
                location: crate::notes::NoteLocation::line(crate::notes::DiffCoord::new_side(1)),
                text: text.to_string(),
                created_at: 0,
                content_hash: None,
                ..Default::default()
            },
        );
    }
    // A note on a file absent from the diff must not leak into counts.
    db.add(
        "",
        ReviewNote {
            id: "other".to_string(),
            file: PathBuf::from("unrelated.rs"),
            location: crate::notes::NoteLocation::line(crate::notes::DiffCoord::new_side(1)),
            text: "other".to_string(),
            created_at: 0,
            content_hash: None,
            ..Default::default()
        },
    );

    // The streaming TUI passes the *resolved* repo name (dir basename or
    // --repo-key) — with it, per-file counts.notes and the global sum populate.
    let opts = PipelineOptions::default().with_notes(Some(db), None);
    let out = run_pipeline_full(diff, None, None, opts);
    assert_eq!(out.files.len(), 1);
    assert_eq!(
        out.files[0].counts.notes, 2,
        "file counts.notes must reflect attached notes"
    );
    assert_eq!(out.files[0].notes.len(), 2);
    let total = out.total_counts();
    assert_eq!(
        total.notes, 2,
        "PipelineOutput total_counts must sum per-file notes"
    );

    // Without a repo key the pipeline cannot match notes — the header falls
    // back to zero (this is why the TUI must pass the resolved repo).
    let out_no_repo = run_pipeline_full(diff, None, None, PipelineOptions::default());
    assert_eq!(out_no_repo.files[0].counts.notes, 0);
    assert_eq!(out_no_repo.total_counts().notes, 0);
}

#[test]
fn test_pipeline_note_status_filtering_and_counts() {
    use crate::notes::{NoteStatus, ReviewNote};

    let diff = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,2 +1,2 @@\n-old one\n+new one\n old two\n";
    let mut db = crate::notes::NotesDB::new();
    db.add(
        "",
        ReviewNote {
            id: "n_open".to_string(),
            file: PathBuf::from("a.txt"),
            location: crate::notes::NoteLocation::line(crate::notes::DiffCoord::new_side(1)),
            text: "open note".to_string(),
            status: NoteStatus::Open,
            ..Default::default()
        },
    );
    db.add(
        "",
        ReviewNote {
            id: "n_in_progress".to_string(),
            file: PathBuf::from("a.txt"),
            location: crate::notes::NoteLocation::line(crate::notes::DiffCoord::new_side(1)),
            text: "in progress note".to_string(),
            status: NoteStatus::InProgress,
            ..Default::default()
        },
    );
    db.add(
        "",
        ReviewNote {
            id: "n_resolved".to_string(),
            file: PathBuf::from("a.txt"),
            location: crate::notes::NoteLocation::line(crate::notes::DiffCoord::new_side(1)),
            text: "resolved note".to_string(),
            status: NoteStatus::Resolved,
            ..Default::default()
        },
    );

    // Default: show_resolved = false. Only active (Open + InProgress) notes
    // returned.
    let opts = PipelineOptions::default().with_notes(Some(db.clone()), None);
    let out = run_pipeline_full(diff, None, None, opts);
    assert_eq!(out.files.len(), 1);
    let counts = out.files[0].counts;
    assert_eq!(counts.notes, 1, "open notes count");
    assert_eq!(counts.in_progress_notes, 1, "in-progress notes count");
    assert_eq!(counts.resolved_notes, 1, "resolved notes count");
    assert_eq!(
        out.files[0].notes.len(),
        2,
        "only active notes in default output"
    );
    assert_eq!(out.files[0].notes[0].status, NoteStatus::Open);
    assert_eq!(out.files[0].notes[1].status, NoteStatus::InProgress);

    let total = out.total_counts();
    assert_eq!(total.notes, 1);
    assert_eq!(total.in_progress_notes, 1);
    assert_eq!(total.resolved_notes, 1);

    // With show_resolved = true: all notes returned.
    let opts_all = PipelineOptions::default()
        .with_notes(Some(db), None)
        .with_show_resolved(true);
    let out_all = run_pipeline_full(diff, None, None, opts_all);
    assert_eq!(
        out_all.files[0].notes.len(),
        3,
        "all notes including resolved"
    );
    assert_eq!(out_all.files[0].notes[2].status, NoteStatus::Resolved);
}

#[test]
fn test_pipeline_preserves_all_notes_in_counts() {
    use crate::notes::{LineHash, ReviewNote};

    let diff = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,2 +1,2 @@\n-old one\n+new one\n old two\n";
    let mut db = crate::notes::NotesDB::new();

    // 1. Note with a content_hash -> kept
    db.add(
        "",
        ReviewNote {
            id: "clean".into(),
            file: "a.txt".into(),
            location: crate::notes::NoteLocation::line(crate::notes::DiffCoord::new_side(1)),
            text: "clean note".into(),
            created_at: 0,
            content_hash: Some(LineHash::from_hex("0000bad1").unwrap()),
            ..Default::default()
        },
    );

    // 2. Note whose hash matches nothing -> kept (displayed on file banner)
    db.add(
        "",
        ReviewNote {
            id: "mismatch".into(),
            file: "a.txt".into(),
            location: crate::notes::NoteLocation::line(crate::notes::DiffCoord::new_side(1)),
            text: "mismatched note".into(),
            created_at: 0,
            content_hash: Some(LineHash::from_hex("deadbeef").unwrap()),
            ..Default::default()
        },
    );

    // 3. Nonexistent line note -> kept (displayed on file banner)
    db.add(
        "",
        ReviewNote {
            id: "orphan".into(),
            file: "a.txt".into(),
            location: crate::notes::NoteLocation::line(crate::notes::DiffCoord::new_side(9999)),
            text: "orphan note".into(),
            created_at: 0,
            content_hash: Some(LineHash::from_hex("deadbeef").unwrap()),
            ..Default::default()
        },
    );

    // 4. Note without a content_hash on an existing line -> kept (displayed on
    //    file banner)
    db.add(
        "",
        ReviewNote {
            id: "unhashed".into(),
            file: "a.txt".into(),
            location: crate::notes::NoteLocation::line(crate::notes::DiffCoord::new_side(2)),
            text: "unhashed note".into(),
            created_at: 0,
            content_hash: None,
            ..Default::default()
        },
    );

    let opts = PipelineOptions::default().with_notes(Some(db), None);
    let out = run_pipeline_full(diff, None, None, opts);
    assert_eq!(out.files.len(), 1);
    assert_eq!(
        out.files[0].counts.notes, 4,
        "all notes (clean, mismatch, orphan, unhashed) must be retained in counts"
    );
    assert_eq!(out.files[0].notes.len(), 4);
    let note_ids: Vec<_> = out.files[0].notes.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(note_ids, vec!["clean", "mismatch", "orphan", "unhashed"]);
    assert_eq!(out.total_counts().notes, 4);
}

#[test]
fn test_markdown_and_doc_comment_table_pipeline() {
    let diff = "diff --git a/test.md b/test.md\n\
                --- a/test.md\n\
                +++ b/test.md\n\
                @@ -1,0 +1,3 @@\n\
                +| Col A | Col B |\n\
                +| :--- | :---: |\n\
                +| val1 | val2 |\n\
                diff --git a/test.rs b/test.rs\n\
                --- a/test.rs\n\
                +++ b/test.rs\n\
                @@ -1,0 +1,3 @@\n\
                +/// | Header A | Header B |\n\
                +/// | :--- | :---: |\n\
                +/// | Item 1 | Item 2 |\n";

    let mut new_content = HashMap::new();
    new_content.insert(
        PathBuf::from("test.md"),
        "| Col A | Col B |\n| :--- | :---: |\n| val1 | val2 |\n".to_string(),
    );
    new_content.insert(
        PathBuf::from("test.rs"),
        "/// | Header A | Header B |\n/// | :--- | :---: |\n/// | Item 1 | Item 2 |\n".to_string(),
    );

    let output = run_pipeline(diff, Some(new_content));
    assert_eq!(output.files.len(), 2);

    // 1. Verify test.md
    let md_file = &output.files[0];
    let md_rows = &md_file.hunks[0].rows;
    assert_eq!(md_rows.len(), 3);

    // Markdown Header row: pipes table borders, header text table_header with
    // SGR 14 (bold underline)
    let header_runs = &md_rows[0].runs;
    let pipe_runs: Vec<_> = header_runs
        .iter()
        .filter(|r| r.text.as_str() == "|")
        .collect();
    assert_eq!(pipe_runs.len(), 3);
    for p in pipe_runs {
        assert_eq!(p.color, TokenColor::TableBorder);
    }
    let col_a = header_runs
        .iter()
        .find(|r| r.text.contains("Col A"))
        .unwrap();
    assert_eq!(col_a.color, TokenColor::TableHeader);
    assert_eq!(col_a.sgr, Some(14));

    // Markdown Alignment row: pipes and dashes table borders
    let align_runs = &md_rows[1].runs;
    for r in align_runs {
        assert_eq!(r.color, TokenColor::TableBorder);
    }

    // Markdown Body row: pipes table borders
    let body_runs = &md_rows[2].runs;
    let body_pipes: Vec<_> = body_runs
        .iter()
        .filter(|r| r.text.as_str() == "|")
        .collect();
    assert_eq!(body_pipes.len(), 3);
    for p in body_pipes {
        assert_eq!(p.color, TokenColor::TableBorder);
    }

    // 2. Verify test.rs (Rust doc comment table)
    let rs_file = &output.files[1];
    let rs_rows = &rs_file.hunks[0].rows;
    assert_eq!(rs_rows.len(), 3);

    // Doc comment Header row: /// is com, pipes table borders,
    // headers table_header with SGR 14
    let rs_header_runs = &rs_rows[0].runs;
    assert_eq!(rs_header_runs[0].color, TokenColor::Comment);
    assert_eq!(rs_header_runs[0].text.as_str(), "/// ");
    let rs_pipe_runs: Vec<_> = rs_header_runs
        .iter()
        .filter(|r| r.text.as_str() == "|")
        .collect();
    assert_eq!(rs_pipe_runs.len(), 3);
    for p in rs_pipe_runs {
        assert_eq!(p.color, TokenColor::TableBorder);
    }
    let hdr_a = rs_header_runs
        .iter()
        .find(|r| r.text.contains("Header A"))
        .unwrap();
    assert_eq!(hdr_a.color, TokenColor::TableHeader);
    assert_eq!(hdr_a.sgr, Some(14));

    // Doc comment Alignment row: /// and space are com, pipes and
    // dashes table borders
    let rs_align_runs = &rs_rows[1].runs;
    assert_eq!(rs_align_runs[0].color, TokenColor::Comment);
    assert_eq!(rs_align_runs[0].text.as_str(), "/// ");
    for r in &rs_align_runs[1..] {
        assert_eq!(r.color, TokenColor::TableBorder);
    }

    // Doc comment Body row: /// is com, pipes table borders
    let rs_body_runs = &rs_rows[2].runs;
    assert_eq!(rs_body_runs[0].color, TokenColor::Comment);
    let rs_body_pipes: Vec<_> = rs_body_runs
        .iter()
        .filter(|r| r.text.as_str() == "|")
        .collect();
    assert_eq!(rs_body_pipes.len(), 3);
    for p in rs_body_pipes {
        assert_eq!(p.color, TokenColor::TableBorder);
    }
}

#[test]
fn test_mod_row_in_table_structure_with_adds_and_dels() {
    let diff = "diff --git a/table.md b/table.md\n\
                --- a/table.md\n\
                +++ b/table.md\n\
                @@ -1,3 +1,3 @@\n\
                -| Feature | Old Description |\n\
                +| Feature | New Description |\n\
                -| | |\n\
                +| :--- | :---: |\n\
                -| `--theme <NAME>` | Color theme (`magic` default, `default`, etc.) |\n\
                +| `--theme <NAME>` | Color theme (`default`, `dark`, `black`) |\n";

    let mut new_content = HashMap::new();
    new_content.insert(
        PathBuf::from("table.md"),
        "| Feature | New Description |\n| :--- | :---: |\n| `--theme <NAME>` | Color theme (`default`, `dark`, `black`) |\n".to_string(),
    );
    let mut old_content = HashMap::new();
    old_content.insert(
        PathBuf::from("table.md"),
        "| Feature | Old Description |\n| | |\n| `--theme <NAME>` | Color theme (`magic` default, `default`, etc.) |\n".to_string(),
    );

    let opts = PipelineOptions::default().with_lazy_collapsed(false);
    let output = run_pipeline_full(diff, Some(new_content), Some(old_content), opts);
    assert_eq!(output.files.len(), 1);
    let rows = &output.files[0].hunks[0].rows;
    assert_eq!(rows.len(), 3);

    // Row 0: Modified Header Row
    // | Feature | Old Description | -> | Feature | New Description |
    let row0 = &rows[0];
    assert_eq!(row0.kind, RowKind::Mod);
    // Unchanged pipes are Common and table borders
    let row0_pipes: Vec<_> = row0
        .runs
        .iter()
        .filter(|r| r.text.as_str() == "|")
        .collect();
    assert_eq!(row0_pipes.len(), 3);
    for p in row0_pipes {
        assert_eq!(p.kind, RunKind::Ctx);
        assert_eq!(p.color, TokenColor::TableBorder);
    }
    // "Feature" is Ctx and table_header with SGR 14 (header)
    let feat = row0
        .runs
        .iter()
        .find(|r| r.text.contains("Feature"))
        .unwrap();
    assert_eq!(feat.kind, RunKind::Ctx);
    assert_eq!(feat.color, TokenColor::TableHeader);
    assert_eq!(feat.sgr, Some(14));

    // "Old" is Del
    let old_run = row0.runs.iter().find(|r| r.text.contains("Old")).unwrap();
    assert_eq!(old_run.kind, RunKind::Del);

    // "New" is Add, table_header with SGR 14 (header)
    let new_run = row0.runs.iter().find(|r| r.text.contains("New")).unwrap();
    assert_eq!(new_run.kind, RunKind::Add);
    assert_eq!(new_run.color, TokenColor::TableHeader);
    assert_eq!(new_run.sgr, Some(14));

    // "Description" is Ctx and table_header with SGR 14 (header)
    let desc = row0
        .runs
        .iter()
        .find(|r| r.text.contains("Description"))
        .unwrap();
    assert_eq!(desc.kind, RunKind::Ctx);
    assert_eq!(desc.color, TokenColor::TableHeader);
    assert_eq!(desc.sgr, Some(14));

    // Row 2: Modified Body Row with multiple adds and dels:
    // | `--theme <NAME>` | Color theme (`magic` default, `default`, etc.) |
    // -> | `--theme <NAME>` | Color theme (`default`, `dark`, `black`) |
    let row3 = &rows[2];
    assert_eq!(row3.kind, RowKind::Mod);

    // Unchanged pipes are Ctx and table borders
    let row3_pipes: Vec<_> = row3
        .runs
        .iter()
        .filter(|r| r.text.as_str() == "|")
        .collect();
    assert_eq!(row3_pipes.len(), 3);
    for p in row3_pipes {
        assert_eq!(p.kind, RunKind::Ctx);
        assert_eq!(p.color, TokenColor::TableBorder);
    }

    // Code span `--theme <NAME>` is Ctx and styled code
    let theme_code = row3
        .runs
        .iter()
        .find(|r| r.text.contains("--theme <NAME>"))
        .unwrap();
    assert_eq!(theme_code.kind, RunKind::Ctx);
    assert_eq!(theme_code.color, TokenColor::Code);

    // Del runs: `magic` default, and etc.
    let magic_del = row3.runs.iter().find(|r| r.text.contains("magic")).unwrap();
    assert_eq!(magic_del.kind, RunKind::Del);

    // Add runs: `dark`, `black`
    let dark_add = row3.runs.iter().find(|r| r.text.contains("dark")).unwrap();
    assert_eq!(dark_add.kind, RunKind::Add);
    assert_eq!(dark_add.color, TokenColor::Code);
}

#[test]
fn test_unrecognized_fence_language_normalizes_to_empty() {
    let diff = "\
diff --git a/test.md b/test.md
new file mode 100644
--- /dev/null
+++ b/test.md
@@ -0,0 +1,4 @@
+```mermaid
+flowchart TD
+  A --> B
+```
";
    let output = run_pipeline_diff(diff);
    assert_eq!(output.files.len(), 1);
    let file = &output.files[0];
    assert_eq!(file.fences.len(), 1);
    assert_eq!(file.fences[0].lang, "");
}

/// Build a gap-note fixture: context rows for the span `start..=end` with
/// per-line content from `line_text`, plus the matching note whose location,
/// stored rows, and content hash derive from those rows.
fn gap_note(
    id: &str,
    text: &str,
    start: u32,
    end: u32,
    new_side: bool,
    line_text: impl Fn(u32) -> String,
) -> crate::notes::ReviewNote {
    let rows: Vec<crate::wire::OutputRow> = (start..=end)
        .map(|n| crate::wire::OutputRow {
            kind: RowKind::Ctx,
            mov_side: None,
            // New-side gap rows carry both coordinates (old == new in
            // unchanged regions); old-side gap rows carry only the old one.
            old_line: Some(n),
            new_line: new_side.then_some(n),
            runs: vec![crate::wire::OutputRun {
                kind: crate::merge::RunKind::Ctx,
                color: TokenColor::Default,
                sgr: None,
                text: line_text(n).into(),
            }],
            wholesale: false,
            group: None,
        })
        .collect();
    let first = crate::notes::DiffCoord::from_row(&rows[0]).unwrap();
    let last = crate::notes::DiffCoord::from_row(rows.last().unwrap()).unwrap();
    crate::notes::ReviewNote {
        id: id.into(),
        file: "test.rs".into(),
        location: if start == end {
            crate::notes::NoteLocation::Line { coord: first }
        } else {
            crate::notes::NoteLocation::Range {
                start: first,
                end: last,
            }
        },
        text: text.into(),
        created_at: 1000,
        original_source_rows: rows.clone(),
        content_hash: crate::notes::LineHash::of_rows(&rows),
        ..Default::default()
    }
}

#[test]
fn test_isolated_note_hunk_synthesis() {
    let mut lines = Vec::new();
    for i in 1..=100 {
        lines.push(format!("line {i}"));
    }
    let full_content = lines.join("\n");

    let diff = "\
diff --git a/test.rs b/test.rs
--- a/test.rs
+++ b/test.rs
@@ -10,3 +10,3 @@
 line 10
-line 11
+line 11 modified
 line 12
";
    let mut new_content = HashMap::new();
    new_content.insert(PathBuf::from("test.rs"), full_content);

    let mut db = crate::notes::NotesDB::new();
    db.add(
        "",
        gap_note("note-isolated", "isolated review note", 80, 80, true, |n| {
            format!("line {n}")
        }),
    );

    let opts = PipelineOptions::default()
        .with_notes(Some(db), None)
        .with_visual_context(4);

    let output = PipelineInput::new(diff)
        .with_new_content(new_content)
        .with_options(opts)
        .run();

    assert_eq!(output.files.len(), 1);
    let f = &output.files[0];
    assert_eq!(f.counts.notes, 1);
    assert_eq!(
        f.hunks.len(),
        2,
        "Expected 2 hunks: 1 diff hunk and 1 synthetic note hunk"
    );
    let h2 = &f.hunks[1];
    assert_eq!(h2.new_start, 76);
    assert_eq!(h2.new_count, 9); // lines 76..=84 is 9 lines
    assert!(h2.rows.iter().all(|r| r.kind == RowKind::Ctx));
    assert!(f.iter_rows().any(|r| r.new_line == Some(80)));
}

#[test]
fn test_boundary_adjacent_note_merging() {
    let mut lines = Vec::new();
    for i in 1..=100 {
        lines.push(format!("line {i}"));
    }
    let full_content = lines.join("\n");

    let diff = "\
diff --git a/test.rs b/test.rs
--- a/test.rs
+++ b/test.rs
@@ -10,3 +10,3 @@
 line 10
-line 11
+line 11 modified
 line 12
";
    let mut new_content = HashMap::new();
    new_content.insert(PathBuf::from("test.rs"), full_content);

    let mut db = crate::notes::NotesDB::new();
    // Diff hunk with visual_context=4 ends around line 12 + 4 = 16.
    // Note at line 20 is distance 4 from hunk end (<= 2*N = 8), so it merges.
    db.add(
        "",
        gap_note(
            "note-adjacent",
            "boundary adjacent note",
            20,
            20,
            true,
            |n| format!("line {n}"),
        ),
    );

    let opts = PipelineOptions::default()
        .with_notes(Some(db), None)
        .with_visual_context(4);

    let output = PipelineInput::new(diff)
        .with_new_content(new_content)
        .with_options(opts)
        .run();

    assert_eq!(output.files.len(), 1);
    let f = &output.files[0];
    assert_eq!(f.counts.notes, 1);
    assert_eq!(
        f.hunks.len(),
        1,
        "Expected single merged hunk for adjacent note"
    );
    let h = &f.hunks[0];
    // Trailing context should extend to at least note.end + 4 = 24
    let h_end = h.new_start + h.new_count - 1;
    assert!(
        h_end >= 24,
        "Hunk end should be at least line 24, got {h_end}"
    );
    assert!(f.iter_rows().any(|r| r.new_line == Some(20)));
}

#[test]
fn test_multi_note_clustering_in_gap() {
    let mut lines = Vec::new();
    for i in 1..=100 {
        lines.push(format!("line {i}"));
    }
    let full_content = lines.join("\n");

    let diff = "\
diff --git a/test.rs b/test.rs
--- a/test.rs
+++ b/test.rs
@@ -10,3 +10,3 @@
 line 10
-line 11
+line 11 modified
 line 12
";
    let mut new_content = HashMap::new();
    new_content.insert(PathBuf::from("test.rs"), full_content);

    let mut db = crate::notes::NotesDB::new();
    // Note 1 at line 60, Note 2 at line 65. Distance is 5 <= 2*N = 8, so
    // cluster together.
    db.add(
        "",
        gap_note("note-cluster-1", "cluster 1", 60, 60, true, |n| {
            format!("line {n}")
        }),
    );
    db.add(
        "",
        gap_note("note-cluster-2", "cluster 2", 65, 65, true, |n| {
            format!("line {n}")
        }),
    );

    let opts = PipelineOptions::default()
        .with_notes(Some(db), None)
        .with_visual_context(4);

    let output = PipelineInput::new(diff)
        .with_new_content(new_content)
        .with_options(opts)
        .run();

    assert_eq!(output.files.len(), 1);
    let f = &output.files[0];
    assert_eq!(f.counts.notes, 2);
    assert_eq!(
        f.hunks.len(),
        2,
        "Expected 2 hunks: 1 diff hunk and 1 clustered note hunk"
    );
    let h2 = &f.hunks[1];
    // Span is [60-4 .. 65+4] = [56 .. 69]
    assert_eq!(h2.new_start, 56);
    assert_eq!(h2.new_count, 14); // lines 56..=69 is 14 lines
    assert!(f.iter_rows().any(|r| r.new_line == Some(60)));
    assert!(f.iter_rows().any(|r| r.new_line == Some(65)));
}

#[test]
fn test_missing_snapshot_content_fallback() {
    let diff = "\
diff --git a/test.rs b/test.rs
--- a/test.rs
+++ b/test.rs
@@ -10,3 +10,3 @@
 line 10
-line 11
+line 11 modified
 line 12
";
    let mut db = crate::notes::NotesDB::new();
    let note = ReviewNote {
        id: "note-no-snap".into(),
        file: "test.rs".into(),
        location: crate::notes::NoteLocation::line(crate::notes::DiffCoord::new_side(80)),
        text: "note without snapshot".into(),
        created_at: 1000,
        // No stored rows and no content hash: the note cannot anchor, so no
        // context hunk may be synthesized for it.
        content_hash: None,
        ..Default::default()
    };
    db.add("", note);

    let opts = PipelineOptions::default()
        .with_notes(Some(db), None)
        .with_visual_context(4);

    // No snapshot provided
    let output = PipelineInput::new(diff).with_options(opts).run();

    assert_eq!(output.files.len(), 1);
    let f = &output.files[0];
    assert_eq!(f.counts.notes, 1);
    // Without snapshot, cannot synthesize context hunk in gap
    assert_eq!(f.hunks.len(), 1);
}

#[test]
fn test_note_on_old_side_gap_line_mapping() {
    // Old file: 100 lines
    let mut old_lines = Vec::new();
    for i in 1..=100 {
        old_lines.push(format!("old line {i}"));
    }
    let old_content = old_lines.join("\n");

    // New file: lines 1..9 unchanged, line 10 replaced with 4 lines (+3 net
    // lines), lines 11..100 shifted by +3
    let mut new_lines = Vec::new();
    for i in 1..=9 {
        new_lines.push(format!("old line {i}"));
    }
    new_lines.push("inserted a".to_string());
    new_lines.push("inserted b".to_string());
    new_lines.push("inserted c".to_string());
    new_lines.push("inserted d".to_string());
    for i in 11..=100 {
        new_lines.push(format!("old line {i}"));
    }
    let new_content = new_lines.join("\n");

    let diff = "\
diff --git a/test.rs b/test.rs
--- a/test.rs
+++ b/test.rs
@@ -10,1 +10,4 @@
-old line 10
+inserted a
+inserted b
+inserted c
+inserted d
";
    let mut new_map = HashMap::new();
    new_map.insert(PathBuf::from("test.rs"), new_content);
    let mut old_map = HashMap::new();
    old_map.insert(PathBuf::from("test.rs"), old_content);

    let mut db = crate::notes::NotesDB::new();
    // Note on Old side at line 50. Delta is +3, so new line is 53.
    db.add(
        "",
        gap_note("note-old-side", "old side note", 50, 50, false, |n| {
            format!("old line {n}")
        }),
    );

    let opts = PipelineOptions::default()
        .with_notes(Some(db), None)
        .with_visual_context(4);

    let output = PipelineInput::new(diff)
        .with_new_content(new_map)
        .with_old_content(old_map)
        .with_options(opts)
        .run();

    assert_eq!(output.files.len(), 1);
    let f = &output.files[0];
    assert_eq!(f.counts.notes, 1);
    assert_eq!(
        f.hunks.len(),
        2,
        "Expected 2 hunks: 1 diff hunk and 1 synthetic note hunk"
    );
    let h2 = &f.hunks[1];
    // New span is 53 - 4 = 49 to 53 + 4 = 57 (9 lines)
    assert_eq!(h2.new_start, 49);
    assert_eq!(h2.new_count, 9);
    // Old span is 50 - 4 = 46 to 50 + 4 = 54 (9 lines)
    assert_eq!(h2.old_start, 46);
    assert_eq!(h2.old_count, 9);

    // Context row for note must carry both new_line (53) and old_line (50)
    let matching_row = f.iter_rows().find(|r| r.old_line == Some(50));
    assert!(
        matching_row.is_some(),
        "Context row for old line 50 must exist"
    );
    assert_eq!(matching_row.unwrap().new_line, Some(53));
}

#[test]
fn test_synthetic_note_hunk_anchoring() {
    let diff = "diff --git a/test.rs b/test.rs\n--- a/test.rs\n+++ b/test.rs\n@@ -1,3 +1,3 @@\n ctx1\n-old\n+new\n ctx2\n";
    let new_content: String = (1..=100).map(|i| format!("line {i}\n")).collect();
    let old_content: String = (1..=100).map(|i| format!("line {i}\n")).collect();

    let mut new_map = HashMap::new();
    new_map.insert(PathBuf::from("test.rs"), new_content);
    let mut old_map = HashMap::new();
    old_map.insert(PathBuf::from("test.rs"), old_content);

    // Note 1: multi-line note (lines 50..=52) that matches cleanly and is
    // unique.
    let mut db = crate::notes::NotesDB::new();
    db.add(
        "",
        gap_note("note-unique", "clean match", 50, 52, true, |n| {
            format!("line {n}")
        }),
    );

    let opts = PipelineOptions::default()
        .with_notes(Some(db), None)
        .with_visual_context(4);

    let output = PipelineInput::new(diff)
        .with_new_content(new_map.clone())
        .with_old_content(old_map.clone())
        .with_options(opts)
        .run();

    assert_eq!(output.files.len(), 1);
    let f = &output.files[0];
    assert_eq!(
        f.hunks.len(),
        2,
        "Hunk must be synthesized for cleanly anchored note"
    );

    // Note 2: stored rows do NOT match the file content -> gate rejects the
    // note and no hunk is synthesized!
    let mut db2 = crate::notes::NotesDB::new();
    db2.add(
        "",
        gap_note("note-mismatched", "mismatch", 50, 52, true, |n| {
            format!("changed {n}")
        }),
    );
    let opts2 = PipelineOptions::default()
        .with_notes(Some(db2), None)
        .with_visual_context(4);

    let output2 = PipelineInput::new(diff)
        .with_new_content(new_map)
        .with_old_content(old_map)
        .with_options(opts2)
        .run();

    assert_eq!(
        output2.files[0].hunks.len(),
        1,
        "Mismatched note must not synthesize a hunk"
    );
}

#[test]
fn test_collapse_block_wholesale_rejection_preserves_absorbed_dels() {
    let diff = "diff --git a/test.rs b/test.rs\n--- a/test.rs\n+++ b/test.rs\n@@ -1,3 +1,1 @@\n-let mut selected_lines = Vec::new();\n-for fr in &self.flat {\n-    if fr.file_idx != sel.file_idx {\n+let selected_rows: Vec<_> = self\n";
    let old_content = "let mut selected_lines = Vec::new();\nfor fr in &self.flat {\n    if fr.file_idx != sel.file_idx {\n";
    let new_content = "let selected_rows: Vec<_> = self\n";

    let mut old_map = HashMap::new();
    old_map.insert(PathBuf::from("test.rs"), old_content.to_string());
    let mut new_map = HashMap::new();
    new_map.insert(PathBuf::from("test.rs"), new_content.to_string());

    let out = PipelineInput::new(diff)
        .with_new_content(new_map)
        .with_old_content(old_map)
        .run();

    let f = &out.files[0];
    let old_lines: Vec<Option<u32>> = f.hunks[0].rows.iter().map(|r| r.old_line).collect();
    assert!(old_lines.contains(&Some(1)), "old line 1 must render");
    assert!(
        old_lines.contains(&Some(2)),
        "old line 2 must render even when wholesale collapse block is rejected"
    );
    assert!(old_lines.contains(&Some(3)), "old line 3 must render");
}

/// Expand anchors must mark reflow-moved source text as moved-out instead
/// of struck: the old tail survives verbatim in the aux rows, so striking
/// it claims a deletion that never happened (struck + context implies the
/// text occurs twice in old). Only genuinely deleted text stays struck.
#[test]
fn test_expand_anchor_marks_moved_source() {
    let diff = r#"diff --git a/crates/diffuse/src/main_tests.rs b/crates/diffuse/src/main_tests.rs
--- a/crates/diffuse/src/main_tests.rs
+++ b/crates/diffuse/src/main_tests.rs
@@ -131,5 +131,8 @@ fn test_resolve_theme_prefers_cli_flag() {
     let _guard = ENV_MUTEX.lock().unwrap();
     unsafe { env::remove_var("DIFFUSE_THEME") };
     assert_eq!(super::resolve_theme(Some("dark")), DiffuseTheme::dark());
-    assert_eq!(super::resolve_theme(Some("light")), DiffuseTheme::light());
+    assert_eq!(
+        super::resolve_theme(Some("light"), false),
+        DiffuseTheme::light()
+    );
     let auto_theme = super::resolve_theme(Some("auto"));
"#;

    let output = run_pipeline_diff(diff);
    assert_eq!(output.files.len(), 1);
    let rows = &output.files[0].hunks[0].rows;

    let anchor = rows
        .iter()
        .find(|r| {
            r.kind == crate::parse::RowKind::Mod && r.group.is_some() && r.old_line == Some(134)
        })
        .expect("expand anchor mod for old line 134");
    let kinds: Vec<crate::merge::RunKind> = anchor.runs.iter().map(|r| r.kind).collect();
    assert!(
        kinds.contains(&crate::merge::RunKind::MovedSrc),
        "anchor must carry moved-out runs, got: {:?}",
        anchor.runs.iter().map(|r| &r.text).collect::<Vec<_>>()
    );
    // Moved text is never struck ...
    for r in &anchor.runs {
        if r.kind == crate::merge::RunKind::Del {
            assert!(
                !r.text.contains("super") && !r.text.contains("DiffuseTheme"),
                "moved text must not be struck: {:?}",
                r.text
            );
        }
    }
    // ... and moved runs cover the reflowed head boilerplate, while the
    // shared callee survives as context (it occurs verbatim on both sides).
    let moved_text: String = anchor
        .runs
        .iter()
        .filter(|r| r.kind == crate::merge::RunKind::MovedSrc)
        .map(|r| r.text.as_str())
        .collect();
    assert!(
        moved_text.contains("assert_eq!(") && moved_text.contains("DiffuseTheme::light()"),
        "moved runs must cover the reflowed wrapper and tail, got: {moved_text:?}"
    );
    assert!(
        anchor
            .runs
            .iter()
            .any(|r| r.kind == crate::merge::RunKind::Ctx && r.text.contains("resolve_theme")),
        "the shared callee must survive as context, got: {:?}",
        anchor.runs
    );
}

/// Expand aux rows mark moved-in target text: context that survived from
/// the anchor donor renders as moved-target, keeping the wire's account of
/// where text came from (the anchor's moved-out mark is the other half).
#[test]
fn test_expand_aux_marks_moved_target() {
    let diff = r#"diff --git a/crates/diffuse/src/main_tests.rs b/crates/diffuse/src/main_tests.rs
--- a/crates/diffuse/src/main_tests.rs
+++ b/crates/diffuse/src/main_tests.rs
@@ -131,5 +131,8 @@ fn test_resolve_theme_prefers_cli_flag() {
     let _guard = ENV_MUTEX.lock().unwrap();
     unsafe { env::remove_var("DIFFUSE_THEME") };
     assert_eq!(super::resolve_theme(Some("dark")), DiffuseTheme::dark());
-    assert_eq!(super::resolve_theme(Some("light")), DiffuseTheme::light());
+    assert_eq!(
+        super::resolve_theme(Some("light"), false),
+        DiffuseTheme::light()
+    );
     let auto_theme = super::resolve_theme(Some("auto"));
"#;

    let output = run_pipeline_diff(diff);
    let rows = &output.files[0].hunks[0].rows;
    let aux = rows
        .iter()
        .find(|r| {
            r.kind == crate::parse::RowKind::Add && r.group.is_some() && r.new_line == Some(136)
        })
        .expect("expand aux add for new line 136");
    // Every run is either moved-in target, novel fill, or struck residue:
    // no plain context (everything shared came from the donor).
    for r in &aux.runs {
        assert!(
            matches!(
                r.kind,
                crate::merge::RunKind::MovedTgt
                    | crate::merge::RunKind::Add
                    | crate::merge::RunKind::Del
            ),
            "aux runs must be target, fill, or struck residue, got: {:?}:{}",
            r.kind,
            r.text
        );
    }
    let moved_text: String = aux
        .runs
        .iter()
        .filter(|r| r.kind == crate::merge::RunKind::MovedTgt)
        .map(|r| r.text.as_str())
        .collect();
    assert!(
        moved_text.contains("DiffuseTheme"),
        "aux moved-in text must cover the reflowed tail, got: {moved_text:?}"
    );
    // Genuinely novel fills keep their kind (the `false` argument rides
    // on the anchor Mod's Add run).
    let peer_id = aux.group.map(|g| g.id).expect("aux peer id");
    assert!(
        rows.iter()
            .filter(|r| r.group.map(|g| g.id) == Some(peer_id))
            .flat_map(|r| r.runs.iter())
            .any(|r| r.kind == crate::merge::RunKind::Add && r.text.contains("false")),
        "novel fills must stay Add somewhere in the peer group, got: {:?}",
        rows.iter()
            .filter(|r| r.group.map(|g| g.id) == Some(peer_id))
            .flat_map(|r| r.runs.iter())
            .map(|r| format!("{:?}:{}", r.kind, r.text))
            .collect::<Vec<_>>()
    );
}

/// Reflow anchors pair the statement head with the block's head line: old
/// `use std::...` anchors at new `use std::{` (same head, same indent,
/// same line number), with the continuation lines as aux adds — not at the
/// highest-content-overlap continuation line deeper in the block.
#[test]
fn test_reflow_anchor_prefers_head_line() {
    let diff = r#"diff --git a/crates/diffuse-render/src/ansi.rs b/crates/diffuse-render/src/ansi.rs
--- a/crates/diffuse-render/src/ansi.rs
+++ b/crates/diffuse-render/src/ansi.rs
@@ -4,5 +4,8 @@
 //! Enforces that no raw `\x1b[...]` strings are hardcoded across modules.
 
-use std::fmt::{self, Write};
+use std::{
+    borrow::Cow,
+    fmt::{self, Write},
+};
 
 pub use yansi::{Color, Condition, Paint, Style};
"#;

    let output = run_pipeline_diff(diff);
    assert_eq!(output.files.len(), 1);
    let rows = &output.files[0].hunks[0].rows;
    let anchor = rows
        .iter()
        .find(|r| r.kind == crate::parse::RowKind::Mod && r.group.is_some())
        .expect("reflow peer mod");
    assert_eq!(
        (anchor.old_line, anchor.new_line),
        (Some(6), Some(6)),
        "anchor must pair the statement head lines, got old={:?} new={:?}",
        anchor.old_line,
        anchor.new_line
    );
    let peer_id = anchor.group.unwrap().id;
    for new_line in [7, 8, 9] {
        assert!(
            rows.iter()
                .any(|r| r.new_line == Some(new_line) && r.group.map(|g| g.id) == Some(peer_id)),
            "new line {new_line} must be an aux add of the peer group"
        );
    }
}

/// Upward reflow absorption: when an old single-line statement reflows into
/// multiple new lines where the anchor pairs with the continuation line due to
/// indentation shift or content mass, the preceding statement head addition is
/// absorbed upwards into the group based on information-content evidence
/// explaining the struck prefix.
#[test]
fn test_reflow_upward_expansion_anchors_and_groups() {
    let diff = r#"diff --git a/crates/diffuse-tui/src/app/dispatch.rs b/crates/diffuse-tui/src/app/dispatch.rs
--- a/crates/diffuse-tui/src/app/dispatch.rs
+++ b/crates/diffuse-tui/src/app/dispatch.rs
@@ -350,3 +350,4 @@
         if in_viewport {
+            self.vis_line =
+                (target_vis - s).min(nav_counts[i].saturating_sub(1));
-            self.vis_line = (target_vis - s).min(nav_counts[i].saturating_sub(1));
         }
"#;

    let output = run_pipeline_diff(diff);
    assert_eq!(output.files.len(), 1);
    let rows = &output.files[0].hunks[0].rows;

    let anchor = rows
        .iter()
        .find(|r| {
            r.kind == crate::parse::RowKind::Mod && r.group.is_some() && r.old_line == Some(351)
        })
        .expect("anchor mod for old line 351");
    // The old line pairs with its continuation; the split-off head is the
    // grouped addition that leads the formation.
    assert_eq!(anchor.new_line, Some(352));
    let peer_id = anchor.group.unwrap().id;

    let aux = rows
        .iter()
        .find(|r| {
            r.kind == crate::parse::RowKind::Add
                && r.group.map(|g| g.id) == Some(peer_id)
                && r.new_line == Some(351)
        })
        .expect("upward aux add for new line 351");

    assert!(
        aux.runs
            .iter()
            .any(|r| r.kind == crate::merge::RunKind::MovedTgt && r.text.contains("vis_line")),
        "aux add must mark the relocated head text, got runs: {:?}",
        aux.runs
    );

    assert_eq!(
        aux.runs.first().map(|r| (r.kind, r.text.as_str())),
        Some((crate::merge::RunKind::Add, "            ")),
        "aux add leading indentation: {:?}",
        aux.runs
    );

    assert!(
        anchor
            .runs
            .iter()
            .any(|r| r.kind == crate::merge::RunKind::MovedSrc && r.text.contains("vis_line")),
        "anchor mod must mark the relocated head text instead of striking it, got runs: {:?}",
        anchor.runs
    );
}

/// Upward reflow collapse: when multiple old lines collapse into a single new
/// line where the anchor pairs with the continuation line due to indentation
/// shift or content mass, the preceding statement head deletion is absorbed
/// into the collapse group based on information-content evidence explaining the
/// addition deficit.
#[test]
fn test_reflow_collapse_anchors_and_groups() {
    let diff = r#"diff --git a/crates/diffuse-tui/src/app/dispatch.rs b/crates/diffuse-tui/src/app/dispatch.rs
--- a/crates/diffuse-tui/src/app/dispatch.rs
+++ b/crates/diffuse-tui/src/app/dispatch.rs
@@ -350,4 +350,3 @@
         if in_viewport {
-            self.vis_line =
-                (target_vis - s).min(nav_counts[i].saturating_sub(1));
+            self.vis_line = (target_vis - s).min(nav_counts[i].saturating_sub(1));
         }
"#;

    let output = run_pipeline_diff(diff);
    assert_eq!(output.files.len(), 1);
    let rows = &output.files[0].hunks[0].rows;

    // The merged line pairs with its continuation row; the head line, whose
    // text is a prefix of both sides, rides as the grouped deletion.
    let anchor = rows
        .iter()
        .find(|r| r.kind == crate::parse::RowKind::Mod && r.group.is_some())
        .expect("anchor mod for the merged line");
    assert_eq!((anchor.old_line, anchor.new_line), (Some(352), Some(351)));
    let peer_id = anchor.group.unwrap().id;

    let aux = rows
        .iter()
        .find(|r| {
            r.kind == crate::parse::RowKind::Del
                && r.group.map(|g| g.id) == Some(peer_id)
                && r.old_line == Some(351)
        })
        .expect("collapse aux del for old line 351");

    assert!(
        aux.runs
            .iter()
            .any(|r| r.kind == crate::merge::RunKind::MovedSrc && r.text.contains("vis_line")),
        "aux del must mark moved source text, got runs: {:?}",
        aux.runs
    );

    assert!(
        anchor
            .runs
            .iter()
            .any(|r| r.kind == crate::merge::RunKind::MovedTgt && r.text.contains("vis_line")),
        "anchor mod must mark the relocated head text, got runs: {:?}",
        anchor.runs
    );
}

/// Upward reflow collapse: when multiple old lines collapse into a single new
/// line where the anchor pairs with a lower continuation line (due to identical
/// indentation and content mass), the preceding unattached statement-head
/// deletion is absorbed upward into the collapse group based on prefix
/// evidence.
#[test]
fn test_reflow_upward_collapse_anchors_and_groups() {
    let diff = r#"diff --git a/src/example.rs b/src/example.rs
--- a/src/example.rs
+++ b/src/example.rs
@@ -10,2 +10,1 @@
-        prefix_token_setup();
-    continuation_line_with_heavy_payload(arg1, arg2);
+    prefix_token_setup(); continuation_line_with_heavy_payload(arg1, arg2);
"#;

    let output = run_pipeline_diff(diff);
    assert_eq!(output.files.len(), 1);
    let rows = &output.files[0].hunks[0].rows;

    // The path pairs the continuation line with the merged row and keeps the
    // head deletion in the same 2-to-1 formation.
    let anchor = rows
        .iter()
        .find(|r| r.kind == crate::parse::RowKind::Mod && r.group.is_some())
        .expect("anchor mod for the merged line");
    assert_eq!((anchor.old_line, anchor.new_line), (Some(11), Some(10)));
    let peer_id = anchor.group.unwrap().id;

    let aux = rows
        .iter()
        .find(|r| {
            r.kind == crate::parse::RowKind::Del
                && r.group.map(|g| g.id) == Some(peer_id)
                && r.old_line == Some(10)
        })
        .expect("collapse aux del for old line 10");
    assert!(
        aux.runs
            .iter()
            .any(|r| r.kind == crate::merge::RunKind::MovedSrc
                && r.text.contains("prefix_token_setup")),
        "aux del must mark moved source text, got runs: {:?}",
        aux.runs
    );
    assert!(
        anchor
            .runs
            .iter()
            .any(|r| r.kind == crate::merge::RunKind::MovedTgt
                && r.text.contains("prefix_token_setup")),
        "anchor mod must mark moved target text, got runs: {:?}",
        anchor.runs
    );
}

/// Verbatim seeding forces the true move over a content-similar rival:
/// old `let prefix` reflows with its tail moving several lines down while
/// a novel `{repo_name}` line shares the head nearby. The seeded verbatim
/// pair must win; the rival stays a pure addition.
#[test]
fn test_verbatim_seed_forces_true_move_over_rival() {
    let diff = "diff --git a/f.rs b/f.rs\n--- a/f.rs\n+++ b/f.rs\n@@ -1,3 +1,4 @@\n ctx\n-        let prefix = format!(\"{r}@\");\n+            let prefix = format!(\"{repo_name}@\");\n+            let prefix = format!(\"{r}@\");\n ctx2\n";

    let output = run_pipeline_diff(diff);
    assert_eq!(output.files.len(), 1);
    let rows = &output.files[0].hunks[0].rows;
    let verbatim = rows
        .iter()
        .find(|r| {
            r.kind == crate::parse::RowKind::Ctx
                && r.has_edit_runs()
                && r.old_line == Some(2)
                && r.text().contains("{r}@")
        })
        .expect("verbatim reindent must pair as indent-only Ctx");
    assert_eq!(
        verbatim.new_line,
        Some(3),
        "verbatim pair must target the identical line, got new={:?}",
        verbatim.new_line
    );
    let rival = rows
        .iter()
        .find(|r| r.new_line == Some(2))
        .expect("rival row");
    assert_eq!(
        rival.kind,
        crate::parse::RowKind::Add,
        "rival novel line must stay a pure addition, got {:?}",
        rival.kind
    );
}

/// Aux moved-in marking is multiplicity-aware: the old head line carries
/// two brackets (`{…}`) while the reflowed group carries four. Exactly two
/// of the four may render as context (survivors); the other two must render
/// as fill. All-context claims the same occurrence twice.
#[test]
fn test_reflow_aux_brackets_obey_multiplicity() {
    let diff = r#"diff --git a/crates/diffuse-render/src/ansi.rs b/crates/diffuse-render/src/ansi.rs
--- a/crates/diffuse-render/src/ansi.rs
+++ b/crates/diffuse-render/src/ansi.rs
@@ -4,5 +4,8 @@
 //! Enforces that no raw `\x1b[...]` strings are hardcoded across modules.

-use std::fmt::{self, Write};
+use std::{
+    borrow::Cow,
+    fmt::{self, Write},
+};

 pub use yansi::{Color, Condition, Paint, Style};
"#;

    let output = run_pipeline_diff(diff);
    let rows = &output.files[0].hunks[0].rows;
    let group: Vec<_> = rows.iter().filter(|r| r.group.is_some()).collect();
    assert_eq!(
        group.len(),
        4,
        "one mod plus three grouped rows, got {group:?}"
    );
    let mut ctx = 0usize;
    let mut fill = 0usize;
    for row in &group {
        for run in &row.runs {
            for ch in run.text.chars() {
                if ch == '{' || ch == '}' {
                    match run.kind {
                        crate::merge::RunKind::Add => fill += 1,
                        // MovedTgt renders exactly as context.
                        _ if run.kind == crate::merge::RunKind::Ctx
                            || run.kind == crate::merge::RunKind::MovedTgt =>
                        {
                            ctx += 1;
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    assert_eq!(
        (ctx, fill),
        (2, 2),
        "two brackets survive as context, two render as fill (old carries 2, new carries 4)"
    );
}

/// Strict ordered replay: every Mod row's runs must apply left-to-right
/// over (del_text, new text) — Ctx checks both cursors with equality,
/// Del/MovedSrc consume old, Add/MovedTgt consume new — ending with both
/// sides fully consumed. This locks plumbing integrity (spans → runs →
/// wire): any corruption, cursor drift, or dropped span fails here.
#[test]
fn test_mod_rows_replay_cleanly() {
    let diff = r#"diff --git a/crates/diffuse-render/src/ansi.rs b/crates/diffuse-render/src/ansi.rs
--- a/crates/diffuse-render/src/ansi.rs
+++ b/crates/diffuse-render/src/ansi.rs
@@ -4,5 +4,8 @@
 //! Enforces that no raw `\x1b[...]` strings are hardcoded across modules.

-use std::fmt::{self, Write};
+use std::{
+    borrow::Cow,
+    fmt::{self, Write},
+};

 pub use yansi::{Color, Condition, Paint, Style};
"#;

    let output = run_pipeline_diff(diff);
    let rows = &output.files[0].hunks[0].rows;
    let mut mods = 0;
    for r in rows.iter().filter(|r| r.kind == crate::parse::RowKind::Mod) {
        mods += 1;
        let old: Vec<char> = r.old_text().chars().collect();
        let new: Vec<char> = r.new_text().chars().collect();
        let (mut o, mut n) = (0usize, 0usize);
        for run in &r.runs {
            let t: Vec<char> = run.text.chars().collect();
            match run.kind {
                crate::merge::RunKind::Ctx => {
                    assert_eq!(
                        &old[o..o + t.len()],
                        &t[..],
                        "ctx run must match old at cursor (old={:?})",
                        r.old_text()
                    );
                    assert_eq!(
                        &new[n..n + t.len()],
                        &t[..],
                        "ctx run must match new at cursor (new={:?})",
                        r.new_text()
                    );
                    o += t.len();
                    n += t.len();
                }
                crate::merge::RunKind::Del | crate::merge::RunKind::MovedSrc => {
                    assert_eq!(&old[o..o + t.len()], &t[..], "del run must match old");
                    o += t.len();
                }
                crate::merge::RunKind::Add | crate::merge::RunKind::MovedTgt => {
                    assert_eq!(&new[n..n + t.len()], &t[..], "add run must match new");
                    n += t.len();
                }
            }
        }
        assert_eq!(o, old.len(), "old side fully consumed");
        assert_eq!(n, new.len(), "new side fully consumed");
    }
    assert!(mods > 0, "hunk must contain a Mod row");
}

/// Contiguity across non-moved old runs: replay a Mod row's runs tracking the
/// old offset of the last same-slot run (`Ctx`/`Del` advance it; `MovedSrc`
/// relocates text to a peer row and must not precede a `Ctx` anchor without
/// an intervening `Del`). Every run must match `old` monotonically.
#[test]
fn test_mod_rows_visible_contiguity() {
    let diff = r#"diff --git a/crates/diffuse-render/src/ansi.rs b/crates/diffuse-render/src/ansi.rs
--- a/crates/diffuse-render/src/ansi.rs
+++ b/crates/diffuse-render/src/ansi.rs
@@ -4,5 +4,8 @@
 //! Enforces that no raw `\x1b[...]` strings are hardcoded across modules.

-use std::fmt::{self, Write};
+use std::{
+    borrow::Cow,
+    fmt::{self, Write},
+};

 pub use yansi::{Color, Condition, Paint, Style};
"#;

    let output = run_pipeline_diff(diff);
    let rows = &output.files[0].hunks[0].rows;
    let mut mods = 0;
    for r in rows.iter().filter(|r| r.kind == crate::parse::RowKind::Mod) {
        mods += 1;
        let old: Vec<char> = r.old_text().chars().collect();
        let (mut o, mut vo) = (0usize, 0usize);
        for run in &r.runs {
            let t: Vec<char> = run.text.chars().collect();
            match run.kind {
                crate::merge::RunKind::Ctx => {
                    assert_eq!(
                        o,
                        vo,
                        "ctx run {:?} follows skipped moved-out text; reader cannot verify it (old={:?})",
                        run.text,
                        r.old_text()
                    );
                    assert_eq!(&old[o..o + t.len()], &t[..]);
                    o += t.len();
                    vo = o;
                }
                crate::merge::RunKind::Del => {
                    assert!(o >= vo, "run must not go backward");
                    assert_eq!(&old[o..o + t.len()], &t[..]);
                    o += t.len();
                    vo = o;
                }
                crate::merge::RunKind::MovedSrc => {
                    assert!(o >= vo, "run must not go backward");
                    assert_eq!(&old[o..o + t.len()], &t[..]);
                    o += t.len();
                }
                crate::merge::RunKind::Add | crate::merge::RunKind::MovedTgt => {}
            }
        }
        assert_eq!(o, old.len(), "old side fully consumed");
    }
    assert!(mods > 0, "hunk must contain a Mod row");
}

/// A split statement keeps its head pairing: old `let heading = ...` pairs
/// with the unfinished `let heading =` head (new-432, context indent) and
/// the moved-down value lines join the same peer group — never the reverse
/// (pairing on the content-heavy tail with the head as fragment).
#[test]
fn test_reflow_head_pairs_split_declaration() {
    let diff = r#"diff --git a/src/syntax/mod.rs b/src/syntax/mod.rs
--- a/src/syntax/mod.rs
+++ b/src/syntax/mod.rs
@@ -423,9 +423,15 @@ pub fn fence_regions(lines: &[String], profile: Option<&LangProfile>) -> Vec<Fen
 /// `markdownTokens` ported): `#`-headings (the marker muted, the title
 /// accent + bold), inline code (syntax-string), `**bold**`, `*italic*`,
 /// `~~strike~~`, `[text](url)` — the SGR rides the token.
 pub fn markdown_tokens(text: &str) -> Vec<ClassifiedToken> {
-    let heading = Regex::new(r"^(#{1,6})(\s+)(.*)$").expect("the md heading");
+    // The md regexes are FIXED — compile ONCE (the classify runs per row /
+    // per merged fragment; a recompile per call was the classify's cost for
+    // the markdown corpus).
+    static HEADING: OnceLock<Regex> = OnceLock::new();
+    static MD_INLINE: OnceLock<Regex> = OnceLock::new();
+    let heading =
+        HEADING.get_or_init(|| Regex::new(r"^(#{1,6})(\s+)(.*)$").expect("the md heading"));
     if let Some(h) = heading.captures(text) {
         return vec![];
     }
"#;

    let output = run_pipeline_diff(diff);
    assert_eq!(output.files.len(), 1);
    let rows = &output.files[0].hunks[0].rows;
    let anchor = rows
        .iter()
        .find(|r| {
            r.kind == crate::parse::RowKind::Mod && r.old_line == Some(427) && r.group.is_some()
        })
        .expect("reflow peer mod on the declaration head");
    assert_eq!(
        (anchor.old_line, anchor.new_line),
        (Some(427), Some(432)),
        "peer mod pairs the heavy expression, got old={:?} new={:?}",
        anchor.old_line,
        anchor.new_line
    );
    let peer_id = anchor.group.unwrap().id;
    assert!(
        rows.iter()
            .any(|r| r.new_line == Some(433) && r.group.map(|g| g.id) == Some(peer_id)),
        "split declaration tail must attach as peer"
    );
}

#[test]
fn test_pipeline_mov_src_and_tgt_carry_matching_runs() {
    let diff = r#"diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -10,4 +10,3 @@
 fn alpha() {
-        calculate_total(items);
     remain_a();
 }
@@ -50,3 +49,4 @@
 fn beta() {
+    calculate_total(items);
     remain_b();
 }
"#;

    let output = run_pipeline_diff(diff);
    assert_eq!(output.files.len(), 1);
    let rows: Vec<_> = output.files[0]
        .hunks
        .iter()
        .flat_map(|h| &h.rows)
        .filter(|r| r.kind == crate::parse::RowKind::Mov)
        .collect();
    assert_eq!(rows.len(), 2);
    let src = rows
        .iter()
        .find(|r| r.mov_side == Some(crate::wire::MovSide::Src))
        .unwrap();
    let tgt = rows
        .iter()
        .find(|r| r.mov_side == Some(crate::wire::MovSide::Tgt))
        .unwrap();

    assert_eq!(src.old_line, Some(11));
    assert_eq!(src.new_line, None);
    assert_eq!(tgt.old_line, None);
    assert_eq!(tgt.new_line, Some(50));

    assert_eq!(src.text(), "        calculate_total(items);");
    assert_eq!(tgt.text(), "    calculate_total(items);");

    assert_eq!(
        src.runs, tgt.runs,
        "MovSrc and MovTgt must carry identical runs on wire"
    );
    assert!(
        src.runs
            .iter()
            .any(|r| r.kind == crate::merge::RunKind::Del),
        "Runs must include deleted indentation"
    );
}

#[test]
fn test_contiguous_ngram_block_pipeline_integration() {
    let diff = r#"diff --git a/test.rs b/test.rs
--- a/test.rs
+++ b/test.rs
@@ -1,12 +1,7 @@
 ctx_before
-        step_one();
-        if condition {
-            common_helper();
-            break;
-        }
-        step_two();
-        if other_condition {
-            common_helper();
-            break;
-        }
+            step_one();
+            if condition {
+                common_helper();
+                break;
+            }
 ctx_after
"#;

    let output = run_pipeline_diff(diff);
    assert_eq!(output.files.len(), 1);
    let rows = &output.files[0].hunks[0].rows;
    // Two structurally identical blocks exist on the old side and one on the
    // new side. The path aligns the trailing block: its rows carry the same
    // indentation as the new block, and the earlier block renders as deleted.
    for (old_l, new_l) in [(2, 2), (3, 3), (9, 4), (10, 5), (11, 6)] {
        let paired = rows.iter().find(|r| {
            r.kind == crate::parse::RowKind::Ctx
                && r.has_edit_runs()
                && r.old_line == Some(old_l)
                && r.new_line == Some(new_l)
        });
        assert!(
            paired.is_some(),
            "expected indent-only Ctx row pairing old line {old_l} with new line {new_l}, rows:\n{:#?}",
            rows.iter()
                .map(|r| (r.kind, r.old_line, r.new_line, r.text()))
                .collect::<Vec<_>>()
        );
    }
    for old_l in 4..=8 {
        assert!(
            rows.iter()
                .any(|r| r.kind == crate::parse::RowKind::Del && r.old_line == Some(old_l)),
            "unpaired first block row {old_l} must render as a deletion"
        );
    }
}

#[test]
fn test_keyword_only_match_across_offset_drift_rejected() {
    let diff = r#"diff --git a/test.rs b/test.rs
--- a/test.rs
+++ b/test.rs
@@ -1,5 +1,8 @@
 ctx_before
-    if handled {
-        break;
-    }
+    let filler = 1;
+    let another = 2;
+    let third = 3;
+    if !is_binary {
+        do_something();
+    }
 ctx_after
"#;

    let output = run_pipeline_diff(diff);
    assert_eq!(output.files.len(), 1);
    let rows = &output.files[0].hunks[0].rows;
    // Correspondence is the path's decision. With the three insertions ahead
    // of it, the old condition is the only candidate for the new one, and the
    // shared `if … {` frame makes the rewrite a modification; the test pins
    // that the deleted body row does not come along.
    let condition = rows.iter().find(|r| {
        r.kind == crate::parse::RowKind::Mod && r.old_line == Some(2) && r.text().contains("if")
    });
    assert!(
        condition.is_some(),
        "the condition rewrite must pair: {rows:?}"
    );
    assert!(
        rows.iter()
            .any(|r| r.kind == crate::parse::RowKind::Del && r.old_line == Some(3))
    );
}

#[test]
fn test_tier2_residual_declaration_pairing() {
    let diff = r#"diff --git a/src/types.rs b/src/types.rs
--- a/src/types.rs
+++ b/src/types.rs
@@ -20,6 +20,5 @@ ctx_before
-pub enum Side {
-    Old,
-    New,
-}
+pub struct DiffCoord {
+    pub line: u32,
+}
 ctx_after
"#;

    let output = run_pipeline_diff(diff);
    assert_eq!(output.files.len(), 1);
    let rows = &output.files[0].hunks[0].rows;
    let type_mod = rows.iter().find(|r| {
        r.kind == crate::parse::RowKind::Mod && r.old_line == Some(20) && r.new_line == Some(20)
    });
    assert!(
        type_mod.is_some(),
        "residual declaration replacement pub enum Side <-> pub struct DiffCoord must pair in Tier 2: {rows:?}"
    );
}

#[test]
fn test_tier2_residual_rival_in_content_prevents_theft() {
    let diff = r#"diff --git a/src/types.rs b/src/types.rs
--- a/src/types.rs
+++ b/src/types.rs
@@ -20,6 +20,5 @@ ctx_before
-pub enum Side {
-    Old,
-    New,
-}
+pub struct DiffCoord {
+    pub line: u32,
+}
 ctx_after
"#;

    let mut new_content = std::collections::HashMap::new();
    // Simulate that `pub enum Side {` was moved elsewhere in the new file
    // snapshot.
    new_content.insert(
        PathBuf::from("src/types.rs"),
        "ctx_before\npub struct DiffCoord {\n    pub line: u32,\n}\nctx_after\npub enum Side {\n    Old,\n    New,\n}\n".to_string(),
    );

    let output = run_pipeline_full(diff, Some(new_content), None, PipelineOptions::default());
    assert_eq!(output.files.len(), 1);
    let rows = &output.files[0].hunks[0].rows;
    let spurious_mod = rows.iter().find(|r| {
        r.kind == crate::parse::RowKind::Mod && r.old_line == Some(20) && r.new_line == Some(20)
    });
    assert!(
        spurious_mod.is_none(),
        "residual pairing must not steal a line that has a verbatim twin elsewhere in content: {rows:?}"
    );
}

#[test]
fn test_indent_only_mod_converts_to_ctx_with_runs_and_excludes_from_mod_counts() {
    use crate::{
        merge::RunKind,
        wire::{OutputRow, OutputRun},
    };

    // 1. Predicate edge cases
    let r = |k: RunKind, t: &'static str| OutputRun::new(k, t);
    assert!(OutputRow::is_indent_only_runs(&[
        r(RunKind::Add, "    "),
        r(RunKind::Ctx, "    let x = 1;"),
    ]));
    assert!(OutputRow::is_indent_only_runs(&[
        r(RunKind::Del, "    "),
        r(RunKind::Ctx, "    let x = 1;"),
    ]));
    assert!(OutputRow::is_indent_only_runs(&[
        r(RunKind::Del, "\t"),
        r(RunKind::Add, "    "),
        r(RunKind::Ctx, "let x = 1;"),
    ]));
    // Trailing whitespace change stays Mod
    assert!(!OutputRow::is_indent_only_runs(&[
        r(RunKind::Ctx, "    let x = 1;"),
        r(RunKind::Add, "  "),
    ]));
    // Interior whitespace change stays Mod
    assert!(!OutputRow::is_indent_only_runs(&[
        r(RunKind::Ctx, "    let x"),
        r(RunKind::Add, " "),
        r(RunKind::Ctx, "= 1;"),
    ]));
    // Blank-to-spaces stays Mod (no non-whitespace code)
    assert!(!OutputRow::is_indent_only_runs(&[r(RunKind::Add, "    ")]));
    // Identical line (no edit runs) returns false
    assert!(!OutputRow::is_indent_only_runs(&[r(
        RunKind::Ctx,
        "    let x = 1;"
    )]));
    // Code edit + indent change stays Mod
    assert!(!OutputRow::is_indent_only_runs(&[
        r(RunKind::Add, "    "),
        r(RunKind::Del, "foo"),
        r(RunKind::Add, "bar"),
        r(RunKind::Ctx, "();"),
    ]));

    // 2. End-to-end pipeline: pure reindent hunk stays anchored, emits
    //    RowKind::Ctx with leading Add/Del runs, and does not count as Mod.
    let diff = "\
diff --git a/demo.rs b/demo.rs
--- a/demo.rs
+++ b/demo.rs
@@ -1,4 +1,4 @@
 fn main() {
-    let a = 1;
-        let b = 2;
+        let a = 1;
+    let b = 2;
 }
";
    let out = crate::pipeline::run_pipeline(diff, None);
    let file = &out.files[0];
    assert_eq!(
        file.counts.mods, 0,
        "indent-only mods must not count toward ~"
    );
    let rows = &file.hunks[0].rows;
    let row_a = rows.iter().find(|r| r.new_line == Some(2)).unwrap();
    assert_eq!(row_a.kind, crate::parse::RowKind::Ctx);
    assert_eq!(row_a.old_text(), "    let a = 1;");
    assert_eq!(row_a.new_text(), "        let a = 1;");
    assert!(row_a.has_edit_runs());
    let row_b = rows.iter().find(|r| r.new_line == Some(3)).unwrap();
    assert_eq!(row_b.kind, crate::parse::RowKind::Ctx);
    assert_eq!(row_b.old_text(), "        let b = 2;");
    assert_eq!(row_b.new_text(), "    let b = 2;");
    assert!(row_b.has_edit_runs());
}

#[test]
fn test_pipeline_options_raw_hunks_cache() {
    use crate::pipeline::{PipelineOptions, run_pipeline_full};

    let mod_diff = "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ a/a.rs
@@ -1,3 +1,3 @@
 fn f() {
-    let x = 1;
+    let x = 2;
 }
";
    // `include_raw_hunks = false` leaves the raw hunk cache empty.
    let out_no_raw = run_pipeline_full(
        mod_diff,
        None,
        None,
        PipelineOptions::default().with_include_raw_hunks(false),
    );
    assert!(out_no_raw.files[0].raw_hunks.is_empty());
    assert_eq!(out_no_raw.files[0].hunks.len(), 1);
}

#[test]
fn test_retain_content_false_and_lazy_raw_hunks_parity() {
    use std::collections::HashMap;

    assert_eq!(
        std::mem::size_of::<crate::wire::CompactString>(),
        std::mem::size_of::<std::borrow::Cow<'static, str>>(),
        "CompactString must not exceed Cow<'static, str> in size"
    );

    let old_src = "fn f() {\n    let x = 1;\n    println!(\"{x}\");\n}\n";
    let new_src = "fn f() {\n    let x = 2;\n    println!(\"{x}\");\n}\n";
    let diff = "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ a/a.rs
@@ -1,4 +1,4 @@
 fn f() {
-    let x = 1;
+    let x = 2;
     println!(\"{x}\");
 }
";

    let mut old_map = HashMap::new();
    old_map.insert(PathBuf::from("a.rs"), old_src.to_string());
    let mut new_map = HashMap::new();
    new_map.insert(PathBuf::from("a.rs"), new_src.to_string());

    let retained = run_pipeline_full(
        diff,
        Some(new_map.clone()),
        Some(old_map.clone()),
        PipelineOptions::default(),
    );
    let lean = run_pipeline_full(
        diff,
        Some(new_map),
        Some(old_map),
        PipelineOptions::default()
            .with_include_raw_hunks(false)
            .with_retain_content(false),
    );

    assert_eq!(lean.files[0].hunks, retained.files[0].hunks);
    assert_eq!(lean.files[0].counts, retained.files[0].counts);
    assert_eq!(
        lean.files[0].old_line_count,
        retained.files[0].old_line_count
    );
    assert_eq!(
        lean.files[0].new_line_count,
        retained.files[0].new_line_count
    );
    assert!(lean.files[0].new_content.is_empty());
    assert!(lean.files[0].old_content.is_empty());
    assert!(lean.files[0].raw_hunks.is_empty());
    assert!(lean.files[0].raw_source.is_none());

    // Reader parser with lazy raw_hunks skips eager cloning, while
    // `process_single_diff_file` still materializes `raw_hunks` if requested.
    let mut parsed = Vec::new();
    diffuse_parse::parse_diff_from_reader_with_options(
        std::io::Cursor::new(diff.as_bytes()),
        diffuse_parse::ParseDiffOptions {
            include_raw_hunks: false,
            include_raw_text: false,
        },
        |f, raw| {
            assert!(f.raw_hunks.is_empty());
            assert!(raw.is_empty());
            parsed.push(f);
        },
    )
    .unwrap();
    assert_eq!(parsed.len(), 1);
    let out_with_raw = process_single_diff_file(
        parsed.pop().unwrap(),
        Some(new_src),
        Some(old_src),
        None,
        &PipelineOptions::default().with_include_raw_hunks(true),
    );
    assert_eq!(out_with_raw.raw_hunks, retained.files[0].raw_hunks);
}

#[test]
fn hunk_only_block_comment_backmarks_until_unmatched_close() {
    let diff = "\
diff --git a/a.js b/a.js
--- a/a.js
+++ b/a.js
@@ -1,4 +1,4 @@
  * still inside comment
  */
-const a = 1;
+const a = 2;
 const b = 3;
";
    let out = run_pipeline_full(diff, None, None, PipelineOptions::default());
    let rows = &out.files[0].hunks[0].rows;
    assert_eq!(rows.len(), 4);

    let line1 = &rows[0];
    assert!(
        line1
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Comment && r.text.contains("* still inside comment")),
        "hunk-only line before unmatched `*/` must be Comment: {:?}",
        line1.runs
    );

    let line2 = &rows[1];
    assert!(
        line2
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Comment && r.text == "*/"),
        "closing `*/` line must be Comment: {:?}",
        line2.runs
    );

    let line4 = &rows[3];
    assert!(
        line4
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Keyword && r.text.trim() == "const"),
        "code after `*/` must highlight `const` as Keyword: {:?}",
        line4.runs
    );
}

#[test]
fn render_plain_common_context_highlights_multiline_js_block_comment() {
    let js = diffuse_syntax::registry::lang_profile("js");
    let lines = ["/**", " * description", " */", "const x = 1;"];
    let rows = crate::pipeline::context::render_plain_common_context(&lines, js);
    assert_eq!(rows.len(), 4);
    assert!(
        rows[0].runs.iter().all(|r| r.color == TokenColor::Comment),
        "opening `/**` must be Comment: {:?}",
        rows[0].runs
    );
    assert!(
        rows[1]
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Comment && r.text == "* description"),
        "continuation line must be Comment: {:?}",
        rows[1].runs
    );
    assert!(
        rows[2]
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Comment && r.text == "*/"),
        "closing `*/` must be Comment: {:?}",
        rows[2].runs
    );
    assert!(
        rows[3]
            .runs
            .iter()
            .any(|r| r.color == TokenColor::Keyword && r.text.trim() == "const"),
        "code after close must highlight normally: {:?}",
        rows[3].runs
    );
}
