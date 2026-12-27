use std::path::PathBuf;

use crate::{
    app::{AppState, temp_notes_path, tests::sample_output},
    core::{PipelineOptions, parse::RowKind, pipeline::run_pipeline_full},
};

#[test]
fn test_raw_diff_uncollapses_mod_and_renders() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    assert!(!state.raw_diff);
    state.toggle_raw_diff();
    assert!(state.raw_diff);

    let del = state
        .flat
        .iter()
        .find(|fr| state.row_of(fr).is_some_and(|r| r.kind == RowKind::Del));
    assert!(
        del.is_some()
            && state
                .row_of(del.unwrap())
                .unwrap()
                .old_text()
                .contains("old comment"),
        "the mod pair must un-collapse into a - line"
    );
    let add = state.flat.iter().find(|fr| {
        state
            .row_of(fr)
            .is_some_and(|r| r.kind == RowKind::Add && r.new_text().contains("new comment"))
    });
    assert!(add.is_some(), "the mod pair must un-collapse into a + line");

    let sep = state.flat.iter().find(|fr| fr.is_hunk_divider());
    assert!(sep.is_some());

    let frame = state.render_frame(120, 40);
    assert!(frame.contains("@@ -1025,3 +1025,4 @@"), "raw @@ header");
    // Raw markers render in kind colors. Asserted on visible text plus
    // live color, not byte adjacency (the optimizer drops redundant
    // repeats, carrying the color forward instead).
    for (marker, color) in [("-", "\x1b[38;5;203m"), ("+", "\x1b[38;5;120m")] {
        let raw_line = frame
            .lines()
            .find(|l| crate::render::ansi::strip_ansi(l).contains(marker) && l.contains("comment"))
            .unwrap_or_else(|| panic!("raw {marker} marker line must render"));
        assert!(
            raw_line.contains(color),
            "raw {marker} lines render {color} marker and text: {raw_line:?}"
        );
    }
}

#[test]
fn test_raw_diff_toggle_anchors_cursor() {
    let mut state = AppState::new(
        sample_output(),
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    // flat[5] is the mod pair (new 1026); walk onto it.
    for _ in 0..4 {
        state.move_down();
    }
    let r = state.row_of(&state.flat[state.row_idx]).unwrap();
    assert_eq!(r.kind, RowKind::Mod);
    assert_eq!(r.new_line, Some(1026));

    state.toggle_raw_diff();
    let r = state.row_of(&state.flat[state.row_idx]).unwrap();
    assert_eq!(
        r.kind,
        RowKind::Add,
        "the cursor resolves to the + line of the pair"
    );
    assert_eq!(r.new_line, Some(1026), "same coordinate after the switch");

    state.toggle_raw_diff();
    let r = state.row_of(&state.flat[state.row_idx]).unwrap();
    assert_eq!(
        AppState::row_coord(r),
        Some(1026),
        "round-tripping lands back on the same line"
    );
    assert!(!state.raw_diff);
}

#[test]
fn test_raw_diff_exact_input_reproduction() {
    let diff = "diff --git a/cache.rs b/cache.rs\n--- a/cache.rs\n+++ b/cache.rs\n@@ -1,4 +1,4 @@\n-fn a() {\n-    let x = 1;\n-    let y = 2;\n+fn a() {\n+    let x = 10;\n+    let y = 20;\n }\n";
    let new_content = [(
        PathBuf::from("cache.rs"),
        "fn a() {\n    let x = 10;\n    let y = 20;\n}\n".to_string(),
    )]
    .into_iter()
    .collect();
    let old_content = [(
        PathBuf::from("cache.rs"),
        "fn a() {\n    let x = 1;\n    let y = 2;\n}\n".to_string(),
    )]
    .into_iter()
    .collect();

    let out = run_pipeline_full(
        diff,
        Some(new_content),
        Some(old_content),
        PipelineOptions::default(),
    );
    let mut state = AppState::new(
        out,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.toggle_raw_diff();
    assert!(state.raw_diff);

    let kinds: Vec<RowKind> = state
        .flat
        .iter()
        .filter(|r| !r.is_file_header() && !r.is_hunk_divider())
        .map(|r| state.row_of(r).unwrap().kind)
        .collect();

    // Exact match with diff input: 3 deletions, 3 additions, 1 context line
    assert_eq!(
        kinds,
        vec![
            RowKind::Del,
            RowKind::Del,
            RowKind::Del,
            RowKind::Add,
            RowKind::Add,
            RowKind::Add,
            RowKind::Ctx,
        ],
        "raw diff must reproduce the exact hunk row sequence from the input diff"
    );
}

#[test]
fn test_toggle_raw_diff_preserves_cursor_screen_pivot() {
    let mut diff = String::from(
        "diff --git a/test.rs b/test.rs\n--- a/test.rs\n+++ b/test.rs\n@@ -1,50 +1,50 @@\n",
    );
    let mut lines = Vec::new();
    for i in 1..=50 {
        if i == 25 {
            diff.push_str("- line 25\n+ line 25 mod\n");
            lines.push(" line 25 mod".to_string());
        } else {
            diff.push_str(&format!(" line {i}\n"));
            lines.push(format!(" line {i}"));
        }
    }
    let new_content = [(PathBuf::from("test.rs"), lines.join("\n") + "\n")]
        .into_iter()
        .collect();
    let out = run_pipeline_full(diff, Some(new_content), None, PipelineOptions::default());
    let mut state = AppState::new(
        out,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.viewport_height = 10;
    state.last_content_width = 80;
    state.render_frame(80, 10);

    // Position cursor at modified line (row 7) and scroll down by 2
    state.scroll = 2;
    state.row_idx = 7;
    let visual_screen_y = state.cursor_visual_line().saturating_sub(state.scroll);

    state.toggle_raw_diff();
    assert!(state.raw_diff);

    let raw_screen_y = state.cursor_visual_line().saturating_sub(state.scroll);
    assert_eq!(
        visual_screen_y, raw_screen_y,
        "cursor screen-y position relative to viewport top must be preserved across raw diff toggle"
    );

    // Toggle back and verify round-trip stability
    state.toggle_raw_diff();
    assert!(!state.raw_diff);
    let roundtrip_screen_y = state.cursor_visual_line().saturating_sub(state.scroll);
    assert_eq!(
        visual_screen_y, roundtrip_screen_y,
        "cursor screen-y position must match after roundtrip toggle"
    );
}

#[test]
fn test_raw_diff_no_right_padding_or_scrollbar() {
    let diff = r#"diff --git a/test.rs b/test.rs
--- a/test.rs
+++ b/test.rs
@@ -1,3 +1,3 @@
 -let short = 1;
 +let short = 2;
 "#;
    let new_content = [(PathBuf::from("test.rs"), "let short = 2;\n".to_string())]
        .into_iter()
        .collect();
    let out = run_pipeline_full(diff, Some(new_content), None, PipelineOptions::default());
    let mut state = AppState::new(
        out,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.viewport_height = 20;
    state.toggle_raw_diff();
    let frame = state.render_frame(80, 20);
    let lines: Vec<&str> = frame.lines().collect();

    // Check the viewport rows (excluding header/ribbon) do not draw a scrollbar
    for line in &lines[2..lines.len() - 2] {
        assert!(
            !line.contains('█') && !line.contains('│'),
            "raw diff must not draw scrollbar"
        );
    }
}

#[test]
fn test_raw_diff_wrapped_line_no_false_trailing_highlight() {
    let diff = r#"diff --git a/test.rs b/test.rs
--- a/test.rs
+++ b/test.rs
@@ -1,0 +1,1 @@
+6. Segment Rule: Each upper captures the contiguous run of read-only layers directly beneath it.
"#;
    let new_content = [(
            PathBuf::from("test.rs"),
            "6. Segment Rule: Each upper captures the contiguous run of read-only layers directly beneath it.\n".to_string(),
        )]
        .into_iter()
        .collect();
    let out = run_pipeline_full(diff, Some(new_content), None, PipelineOptions::default());
    let mut state = AppState::new(
        out,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.viewport_height = 20;
    state.toggle_raw_diff();
    assert!(state.raw_diff);

    // Render at width 40 so the line wraps into multiple segments
    let frame = state.render_frame(40, 20);
    let lines: Vec<&str> = frame.lines().collect();

    // The first segment of the wrapped line must not contain green background
    // highlight \x1b[48;2;28;99;52m (default add_fill_bg)
    for line in &lines[2..4] {
        assert!(
            !line.contains("\x1b[48;2;28;99;52m"),
            "wrapped line segments without trailing spaces must not highlight intermediate spaces: {line}"
        );
    }
}

#[test]
fn test_toggle_raw_diff_from_deleted_line_to_merged_mod_line() {
    let diff = r#"diff --git a/cache.rs b/cache.rs
--- a/cache.rs
+++ b/cache.rs
@@ -80,6 +86,6 @@
  context line 80
  context line 81
-/// LRU cache for path resolution results with modtime validation.
+/// LRU cache for path resolution results with modtime validation and
  context line 83
  context line 84
 "#;
    let new_content = [(
            PathBuf::from("cache.rs"),
            "context line 80\ncontext line 81\n/// LRU cache for path resolution results with modtime validation and\ncontext line 83\ncontext line 84\n".to_string(),
        )]
        .into_iter()
        .collect();
    let old_content = [(
            PathBuf::from("cache.rs"),
            "context line 80\ncontext line 81\n/// LRU cache for path resolution results with modtime validation.\ncontext line 83\ncontext line 84\n".to_string(),
        )]
        .into_iter()
        .collect();
    let out = run_pipeline_full(
        diff,
        Some(new_content),
        Some(old_content),
        PipelineOptions::default(),
    );
    let mut state = AppState::new(
        out,
        "test_repo".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );
    state.viewport_height = 20;

    // Switch to raw diff
    state.toggle_raw_diff();
    assert!(state.raw_diff);

    // Find the deleted line in raw diff (old_line = Some(82))
    let del_idx = state
        .flat
        .iter()
        .position(|r| {
            state
                .row_of(r)
                .is_some_and(|row| row.kind == RowKind::Del && row.old_line == Some(82))
        })
        .expect("must find deleted line 82 in raw diff");
    state.row_idx = del_idx;

    // Hit R to toggle back to visual diff
    state.toggle_raw_diff();
    assert!(!state.raw_diff);

    let current_row = &state.flat[state.row_idx];
    assert!(
        !current_row.is_file_header(),
        "must not jump to file header row"
    );
    let current_out = state.row_of(current_row).unwrap();
    assert_eq!(
        current_out.old_line,
        Some(82),
        "selected row in visual diff must have old_line 82"
    );
    assert_eq!(
        current_out.new_line,
        Some(88),
        "selected row in visual diff must be the merged mod line 88"
    );
}

#[test]
fn test_cache_rs_lines_115_and_141_stick_to_screen() {
    let diff = r#"diff --git a/src/tracer/vfs/cache.rs b/src/tracer/vfs/cache.rs
index 6f6222d..4aa7a1d 100644
--- a/src/tracer/vfs/cache.rs
+++ b/src/tracer/vfs/cache.rs
@@ -1,7 +1,13 @@
-use std::{cell::RefCell, num::NonZeroUsize, os::unix::fs::MetadataExt, path::PathBuf};
+use std::{
+    cell::RefCell,
+    num::NonZeroUsize,
+    os::unix::fs::MetadataExt,
+    path::PathBuf,
+    sync::atomic::{AtomicU64, Ordering},
+};

 use lru::LruCache;

 use super::{Intent, Links, ResolutionResult};

 // ── Cache Key
@@ -76,57 +82,104 @@ impl ResolutionFingerprint {
 }

 // ── Resolution Cache ────────────────────────────────────────────────────────

 const DEFAULT_CAPACITY: usize = 2048;

-/// LRU cache for path resolution results with modtime validation.
+/// LRU cache for path resolution results with modtime validation and
+/// **epoch-based invalidation**.
+///
+/// Every entry is tagged with the epoch snapshot taken when its resolution
+/// *started* (`VFS::resolve` reads the epoch before lookup). A mode flip /
+/// mount mutation bumps the epoch atomically:
+///
+/// - `lookup` rejects any entry whose tag differs from the caller's snapshot
+///   — a result computed under a pre-flip mount state is never served.
+/// - `insert` drops any entry whose tag is stale *at insert time* — a
+///   resolution that started before a flip but finishes its (possibly
+///   copy-up) computation after the bump cannot re-populate the cache with a
+///   pre-flip result (the in-flight-insert race). The epoch read at resolve
+///   start is the coherence anchor: an insert under an old epoch means the
+///   computation spanned a flip, so the result is discarded.
+///
+/// The epoch is a single `AtomicU64` — when the VFS becomes shared
+/// (multi-threaded multi-guest, plan/TOKIO_MULTITHREADED_HYPERVISOR.md) the
+/// bump stays a single atomic store; the `set_mode` + bump pair must then sit
+/// in one critical section (the per-guest `Mutex` from phase M2).
 #[derive(Debug)]
 pub(super) struct ResolutionCache {
     cache: RefCell<LruCache<CacheKey, ResolutionFingerprint>>,
-    results: RefCell<LruCache<CacheKey, ResolutionResult>>,
+    results: RefCell<LruCache<CacheKey, (u64, ResolutionResult)>>,
+    epoch: AtomicU64,
 }

 impl Clone for ResolutionCache {
     fn clone(&self) -> Self {
         Self {
             cache: RefCell::new(LruCache::new(NonZeroUsize::new(DEFAULT_CAPACITY).unwrap())),
             results: RefCell::new(LruCache::new(NonZeroUsize::new(DEFAULT_CAPACITY).unwrap())),
+            epoch: AtomicU64::new(self.epoch.load(Ordering::Relaxed)),
         }
     }
 }

 impl ResolutionCache {
     pub fn new() -> Self {
         Self {
             cache: RefCell::new(LruCache::new(NonZeroUsize::new(DEFAULT_CAPACITY).unwrap())),
             results: RefCell::new(LruCache::new(NonZeroUsize::new(DEFAULT_CAPACITY).unwrap())),
+            epoch: AtomicU64::new(0),
         }
     }

-    pub fn lookup(&self, key: &CacheKey) -> Option<ResolutionResult> {
+    /// Current epoch. A resolution must snapshot this *before* its first
+    /// lookup and pass it to both `lookup` and `insert`.
+    pub fn epoch(&self) -> u64 {
+        self.epoch.load(Ordering::Relaxed)
+    }
+
+    pub fn lookup(&self, key: &CacheKey, epoch: u64) -> Option<ResolutionResult> {
         let fingerprint = self.cache.borrow().peek(key)?.clone();
-        if fingerprint.is_valid() {
-            return self.results.borrow_mut().get(key).cloned();
+        if !fingerprint.is_valid() {
+            self.cache.borrow_mut().pop(key);
+            self.results.borrow_mut().pop(key);
+            return None;
         }
-        self.cache.borrow_mut().pop(key);
-        self.results.borrow_mut().pop(key);
-        None
+        let (entry_epoch, result) = self.results.borrow_mut().get(key)?.clone();
+        if entry_epoch != epoch {
+            // Computed under an older mount state: the epoch bump (mode flip,
+            // mount mutation) invalidated it.
+            self.cache.borrow_mut().pop(key);
+            self.results.borrow_mut().pop(key);
+            return None;
         }
         Some(result)
     }

     pub fn insert(
         &self,
         key: CacheKey,
         result: ResolutionResult,
         fingerprint: ResolutionFingerprint,
+        epoch: u64,
     ) {
+        // The epoch read at resolve start is the coherence anchor. If it is
+        // already stale, the computation spanned a mode flip / mount change —
+        // discard the result rather than cache a mixed-state entry.
+        if self.epoch.load(Ordering::Relaxed) != epoch {
+            return;
+        }
         self.cache.borrow_mut().put(key.clone(), fingerprint);
-        self.results.borrow_mut().put(key, result);
+        self.results.borrow_mut().put(key, (epoch, result));
     }

+    /// Invalidate every cached entry. Epoch-based: a single atomic bump makes
+    /// all entries computed under an older epoch stale at lookup — race-free
+    /// even against an in-flight resolution inserting after this call (the
+    /// insert carries the pre-bump epoch and is dropped or never served).
+    /// The physical clear additionally bounds memory.
     pub fn clear(&self) {
+        self.epoch.fetch_add(1, Ordering::Relaxed);
         self.cache.borrow_mut().clear();
         self.results.borrow_mut().clear();
     }
 }
"#;
    let out = run_pipeline_full(diff, None, None, PipelineOptions::default());
    let mut state = AppState::new(
        out,
        "mirage".into(),
        temp_notes_path(),
        crate::render::DiffuseTheme::dark(),
    );

    // Exact reproduction test matching user's terminal geometry (74 rows, 300
    // cols) on mirage.work
    let vis_idx_115 = state
        .flat
        .iter()
        .position(|r| {
            r.file_idx == 3 && state.row_of(r).is_some_and(|row| row.new_line == Some(115))
        })
        .unwrap_or_else(|| {
            state
                .flat
                .iter()
                .position(|r| state.row_of(r).is_some_and(|row| row.new_line == Some(115)))
                .unwrap_or_else(|| panic!("must find line 115"))
        });
    state.row_idx = vis_idx_115;
    state.vis_line = 0;

    // Set scroll so line 90 is at the top of the viewport (matching visual
    // screenshot)
    let vis_idx_90 = state
        .flat
        .iter()
        .position(|r| {
            r.file_idx == state.flat[vis_idx_115].file_idx
                && state.row_of(r).is_some_and(|row| row.new_line == Some(90))
        })
        .unwrap_or_else(|| panic!("must find line 90"));
    state.scroll = state.visual_geometry(300).0[vis_idx_90];

    let frame_vis = state.render_frame(300, 74);
    let vis_cursor_line = frame_vis
        .lines()
        .enumerate()
        .skip(2)
        .find(|(_, l)| l.contains("115"))
        .map(|(i, _)| i)
        .unwrap_or_else(|| panic!("line 115 not in visual frame"));

    state.toggle_raw_diff();
    let frame_raw = state.render_frame(300, 74);
    let raw_cursor_line = frame_raw
        .lines()
        .enumerate()
        .skip(2)
        .find(|(_, l)| l.contains("115"))
        .map(|(i, _)| i)
        .unwrap_or_else(|| panic!("line 115 not in raw frame"));

    assert_eq!(
        vis_cursor_line, raw_cursor_line,
        "line 115 cursor screen line must not jump on 74x300 terminal: vis={vis_cursor_line}, raw={raw_cursor_line}"
    );

    // Switch back to visual mode for the loop test
    if state.raw_diff {
        state.toggle_raw_diff();
    }

    // Test line 115 and line 141 specifically, across different viewport
    // heights and scroll positions
    for target_line in [115, 141] {
        for vh in [25, 30, 40, 50] {
            let vis_idx = state
                .flat
                .iter()
                .position(|r| {
                    state.row_of(r).is_some_and(|row| {
                        row.new_line == Some(target_line) || row.old_line == Some(target_line)
                    })
                })
                .unwrap_or_else(|| panic!("must find line {target_line} in visual flat"));
            state.row_idx = vis_idx;
            state.vis_line = 0;
            state.scroll = 0;

            let _ = state.render_frame(120, vh);
            let vis_screen_y = state.cursor_visual_line().saturating_sub(state.scroll);

            state.toggle_raw_diff();
            let _ = state.render_frame(120, vh);
            let raw_screen_y = state.cursor_visual_line().saturating_sub(state.scroll);

            assert_eq!(
                vis_screen_y, raw_screen_y,
                "line {target_line} (vh={vh}) screen Y must match on toggle to raw: vis={vis_screen_y}, raw={raw_screen_y}"
            );

            state.toggle_raw_diff();
            let _ = state.render_frame(120, vh);
            let roundtrip_screen_y = state.cursor_visual_line().saturating_sub(state.scroll);

            assert_eq!(
                vis_screen_y, roundtrip_screen_y,
                "line {target_line} (vh={vh}) screen Y must match on roundtrip toggle: vis={vis_screen_y}, roundtrip={roundtrip_screen_y}"
            );
        }
    }

    // Test line 115 in raw diff
    if !state.raw_diff {
        state.toggle_raw_diff();
    }
    assert!(state.raw_diff);

    let raw_idx_115 = state
        .flat
        .iter()
        .position(|r| state.row_of(r).is_some_and(|row| row.new_line == Some(115)))
        .unwrap_or_else(|| panic!("must find line 115 in raw flat"));
    state.row_idx = raw_idx_115;
    state.scroll = 30;

    let frame_raw_115 = state.render_frame(120, 30);
    let is_cursor_line = |l: &&str| {
        l.contains("\x1b[48;5;237m")
            || l.contains("\x1b[48;2;54;54;54m")
            || l.contains("\x1b[48;2;36;56;37m")
            || l.contains("\x1b[48;2;77;31;33m")
    };
    let raw_115_cursor_line = frame_raw_115
        .lines()
        .enumerate()
        .skip(2)
        .find(|(_, l)| is_cursor_line(l))
        .map(|(i, _)| i)
        .unwrap_or_else(|| panic!("raw 115 cursor line not found"));

    state.toggle_raw_diff();
    assert!(!state.raw_diff);

    let frame_vis_115 = state.render_frame(120, 30);
    let vis_115_cursor_line = frame_vis_115
        .lines()
        .enumerate()
        .skip(2)
        .find(|(_, l)| is_cursor_line(l))
        .map(|(i, _)| i)
        .unwrap_or_else(|| panic!("visual 115 cursor line not found"));

    assert_eq!(
        raw_115_cursor_line, vis_115_cursor_line,
        "cursor screen line on line 115 must not move when switching from raw to visual diff"
    );
}
