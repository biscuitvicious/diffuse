//! Unit tests for find-all search matching, debounce, scan settle, and
//! unloaded-file handling.

use std::time::Duration;

use crate::event::{Event, KeyCode, KeyEvent, KeyModifiers};

use super::*;
use crate::{
    app::{CALM_RENDER_CADENCE, SETTLE_GRACE_DELAY},
    core::{PipelineOptions, pipeline::run_pipeline_full},
    event::handle_event,
    render::{DiffuseTheme, span::StyledSpan},
    view::{search_prompt_bar_line, span::overlay_search_highlights},
};

fn sample_state() -> AppState {
    let diff = "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,4 +1,5 @@
 fn alpha() {
-    let old_val = 1;
+    let new_val = 2;
+    let alpha_two = 3;
     return;
 }
";
    let out = run_pipeline_full(diff, None, None, PipelineOptions::default());
    AppState::new(
        out,
        "repo".into(),
        crate::app::temp_notes_path(),
        DiffuseTheme::dark(),
    )
}

#[test]
fn test_find_smart_case_vis_ranges_tabs_unicode_and_non_overlapping() {
    assert!(find_smart_case_vis_ranges("", "abc").is_empty());
    assert!(find_smart_case_vis_ranges("abc", "").is_empty());

    // Non-overlapping occurrences.
    assert_eq!(
        find_smart_case_vis_ranges("aaaa", "aa"),
        vec![(0, 2), (2, 4)]
    );

    // Tab expansion (4 spaces) shifts visual start column.
    assert_eq!(find_smart_case_vis_ranges("\tfoo", "foo"), vec![(4, 7)]);

    // Smart-case: all-lowercase matches mixed-case Unicode; any uppercase
    // enforces case sensitivity.
    assert_eq!(
        find_smart_case_vis_ranges("日本 CAFÉ café", "café"),
        vec![(5, 9), (10, 14)]
    );
    assert_eq!(
        find_smart_case_vis_ranges("日本 CAFÉ café", "CAFÉ"),
        vec![(5, 9)]
    );
}

#[test]
fn test_overlay_search_highlights_wrapping_and_unicode() {
    let theme = DiffuseTheme::dark();
    let p = &theme.palette.ui;

    // Fast path: no highlights or zero width returns input untouched.
    let spans = vec![StyledSpan::plain("  "), StyledSpan::plain("hello world")];
    assert_eq!(
        overlay_search_highlights(spans.clone(), 2, 11, 0, &[], &theme),
        spans
    );
    assert_eq!(
        overlay_search_highlights(spans.clone(), 2, 0, 0, &[(0, 5, true)], &theme),
        spans
    );

    // Wrapped segment starting at win_start=4 clips a match at [2..8) to
    // [0..4) in the body (absolute columns [2..6) after 2-col prefix).
    let seg = vec![StyledSpan::plain("  "), StyledSpan::plain("o world")];
    let out = overlay_search_highlights(seg, 2, 7, 4, &[(2, 8, true)], &theme);
    assert_eq!(out[0].text, "  ");
    assert_eq!(out[0].bg, None, "gutter must never be highlighted");
    assert_eq!(out[1].text, "o wo");
    assert_eq!(out[1].bg, Some(p.search_active_bg));
    assert_eq!(out[1].fg, Some(p.search_active_fg));
    assert!(out[1].bold);
    assert_eq!(out[2].text, "rld");
    assert_eq!(out[2].bg, None);

    // Wide CJK glyph + inactive match highlight.
    let cjk = vec![StyledSpan::plain("  "), StyledSpan::plain("日foo")];
    let out_cjk = overlay_search_highlights(cjk, 2, 5, 0, &[(2, 5, false)], &theme);
    assert_eq!(out_cjk[1].text, "日");
    assert_eq!(out_cjk[1].bg, None);
    assert_eq!(out_cjk[2].text, "foo");
    assert_eq!(out_cjk[2].bg, Some(p.search_match_bg));
    assert_eq!(out_cjk[2].fg, Some(p.search_match_fg));
}

#[test]
fn test_search_prompt_readline_shortcuts_paste_empty_enter_and_backward_wrap() {
    let mut s = sample_state();
    let press = |st: &mut AppState, code: KeyCode, mods: KeyModifiers| {
        handle_event(st, Event::Key(KeyEvent::new(code, mods)));
    };

    // Open backward search (`?`), paste multi-line text -> newlines
    // stripped.
    press(&mut s, KeyCode::Char('?'), KeyModifiers::SHIFT);
    handle_event(&mut s, Event::Paste("one two\nthree\r".into()));
    assert_eq!(s.search.as_ref().unwrap().query(), "one twothree");

    // Ctrl+Backspace deletes word backward; Ctrl+Left + Ctrl+Delete deletes
    // word forward; Home/End/Alt+Left/Alt+Right navigate cursor.
    press(&mut s, KeyCode::Backspace, KeyModifiers::CONTROL);
    assert_eq!(s.search.as_ref().unwrap().query(), "one ");
    press(&mut s, KeyCode::Home, KeyModifiers::NONE);
    assert_eq!(s.search.as_ref().unwrap().cursor_col(), 0);
    press(&mut s, KeyCode::Delete, KeyModifiers::CONTROL);
    assert_eq!(s.search.as_ref().unwrap().query(), " ");
    press(&mut s, KeyCode::Char('u'), KeyModifiers::CONTROL);
    press(&mut s, KeyCode::Char('k'), KeyModifiers::CONTROL);
    assert_eq!(s.search.as_ref().unwrap().query(), "");

    // Enter on empty query cancels search.
    press(&mut s, KeyCode::Enter, KeyModifiers::NONE);
    assert!(s.search.is_none());

    // Backward search for "alpha" -> `n` steps backward (wrapping), `N`/`p`
    // step forward.
    press(&mut s, KeyCode::Char('?'), KeyModifiers::NONE);
    handle_event(&mut s, Event::Paste("alpha".into()));
    press(&mut s, KeyCode::Enter, KeyModifiers::NONE);
    let total = s.search.as_ref().unwrap().matches.len();
    assert_eq!(total, 2);
    let first_idx = s.search.as_ref().unwrap().active.unwrap();
    press(&mut s, KeyCode::Char('n'), KeyModifiers::NONE);
    let after_n = s.search.as_ref().unwrap().active.unwrap();
    assert_eq!(after_n, (first_idx + total - 1) % total);
    press(&mut s, KeyCode::Char('N'), KeyModifiers::SHIFT);
    assert_eq!(s.search.as_ref().unwrap().active.unwrap(), first_idx);

    // Toggling word_diff and raw_diff refreshes search matches cleanly.
    press(&mut s, KeyCode::Char('w'), KeyModifiers::NONE);
    press(&mut s, KeyCode::Char('R'), KeyModifiers::SHIFT);
    assert!(s.search.as_ref().unwrap().evaluated);

    // Narrow search prompt bar horizontally scrolls around cursor without
    // panicking, and zero width returns empty line.
    let theme = DiffuseTheme::dark();
    assert!(
        search_prompt_bar_line(
            0,
            SearchDirection::Forward,
            "abc",
            1,
            None,
            0,
            false,
            false,
            &theme
        )
        .spans
        .is_empty()
    );
    let narrow = search_prompt_bar_line(
        12,
        SearchDirection::Forward,
        "very_long_search_query_text",
        27,
        Some(1),
        4,
        true,
        false,
        &theme,
    );
    assert_eq!(narrow.width(), 12);

    // Scanning indicator in prompt bar: `scanning…` when 0 matches, `1/4…`
    // when matches exist.
    let scanning_zero: String = search_prompt_bar_line(
        40,
        SearchDirection::Forward,
        "needle",
        6,
        None,
        0,
        true,
        true,
        &theme,
    )
    .spans
    .iter()
    .map(|sp| sp.content.as_ref())
    .collect();
    assert!(
        scanning_zero.contains("scanning…"),
        "0 matches while scanning must show scanning…, got {scanning_zero:?}"
    );
    let scanning_some: String = search_prompt_bar_line(
        40,
        SearchDirection::Forward,
        "needle",
        6,
        Some(1),
        4,
        true,
        true,
        &theme,
    )
    .spans
    .iter()
    .map(|sp| sp.content.as_ref())
    .collect();
    assert!(
        scanning_some.contains("1/4…"),
        "partial matches while scanning must show 1/4…, got {scanning_some:?}"
    );
}

#[test]
fn test_unified_pre_post_projection_dedup_ordering_tabs_and_active_precedence() {
    use crate::core::merge::RunKind;

    let run = |kind: RunKind, text: &str| OutputRun {
        kind,
        text: text.into(),
        color: Default::default(),
        sgr: None,
    };

    // Tab-expanded runs: `\t` (4 cols) + `[+fo]` (4..6) + `[-bar]` (6..9) +
    // `o` (9..10).
    let row = OutputRow {
        kind: RowKind::Mod,
        old_line: Some(1),
        new_line: Some(1),
        runs: vec![
            run(RunKind::Ctx, "\t"),
            run(RunKind::Add, "fo"),
            run(RunKind::Del, "bar"),
            run(RunKind::Ctx, "o"),
        ],
        mov_side: None,
        wholesale: false,
        group: None,
    };
    assert_eq!(
        collect_unified_row_matches(&row, false, "foo"),
        vec![vec![(4, 6), (9, 10)]],
        "tab-prefixed post-image split match must project to (4..6) + (9..10)"
    );
    assert_eq!(
        collect_unified_row_matches(&row, false, "baro"),
        vec![vec![(6, 10)]],
        "adjacent pre-image runs must merge into a single unified piece"
    );
    assert!(collect_unified_row_matches(&row, false, "fobar").is_empty());

    // Shared Ctx match deduplicates to 1 hit, while distinct Old/New hits
    // on the same slot order strictly left-to-right.
    let shared_row = OutputRow {
        kind: RowKind::Mod,
        old_line: Some(1),
        new_line: Some(1),
        runs: vec![
            run(RunKind::Ctx, "let "),
            run(RunKind::Del, "old_x"),
            run(RunKind::Add, "new_x"),
            run(RunKind::Ctx, " = val;"),
        ],
        mov_side: None,
        wholesale: false,
        group: None,
    };
    assert_eq!(
        collect_unified_row_matches(&shared_row, false, "val"),
        vec![vec![(17, 20)]],
        "shared Ctx match must appear once, not duplicated for pre and post"
    );
    assert_eq!(
        collect_unified_row_matches(&shared_row, false, "_x"),
        vec![vec![(7, 9)], vec![(12, 14)]],
        "distinct pre/post matches on same slot must order left-to-right"
    );

    // Active match takes precedence over inactive match on overlapping Ctx
    // cells.
    let theme = DiffuseTheme::dark();
    let p = &theme.palette.ui;
    let seg = vec![StyledSpan::plain("  "), StyledSpan::plain("fobaro")];
    let out = overlay_search_highlights(
        seg,
        2,
        6,
        0,
        &[(2, 6, false), (0, 2, true), (5, 6, true)],
        &theme,
    );
    let last = out.last().expect("trailing 'o' span");
    assert_eq!(last.text, "o");
    assert_eq!(last.bg, Some(p.search_active_bg));
    assert!(last.bold);
}

#[test]
fn test_git_backed_unloaded_search_async_cancellation_and_manual_expand() {
    use std::time::Duration;

    use crate::core::git::load_git_repo_with_notes;
    use diffuse_git::testing::{commit_files, init_repo};

    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    let repo = init_repo(root).expect("init_repo");
    commit_files(
        &repo,
        "init",
        &[
            ("alpha.rs", "fn alpha() {\n    let a = 1;\n}\n"),
            ("beta.rs", "fn beta() {\n    let b = 1;\n}\n"),
            ("gamma.rs", "fn gamma_old() {}\n"),
        ],
    )
    .expect("commit_files");

    // Modify alpha.rs, modify beta.rs with a unique needle, delete
    // gamma.rs, and add an untracked file delta.rs with another unique
    // needle.
    std::fs::write(root.join("alpha.rs"), "fn alpha() {\n    let a = 2;\n}\n").unwrap();
    std::fs::write(
        root.join("beta.rs"),
        "fn beta() {\n    let unique_beta_needle = 99;\n}\n",
    )
    .unwrap();
    std::fs::remove_file(root.join("gamma.rs")).unwrap();
    std::fs::write(root.join("delta.rs"), "fn unique_untracked_needle() {}\n").unwrap();

    let loaded =
        load_git_repo_with_notes(root, &[], &[], false, 4, None, None).expect("load git repo");
    let mut out = crate::core::pipeline::run_pipeline_full(
        &loaded.diff,
        Some(loaded.new_content),
        Some(loaded.old_content),
        crate::core::PipelineOptions::default(),
    );
    // Attach Git RawFileSource descriptors matching real streaming git
    // load.
    for f in &mut out.files {
        let st = match f.status {
            crate::core::parse::FileStatus::Untracked => "untracked",
            crate::core::parse::FileStatus::Deleted => "deleted",
            crate::core::parse::FileStatus::Added => "added",
            crate::core::parse::FileStatus::Renamed => "renamed",
            _ => "modified",
        };
        f.raw_source = Some(RawFileSource::Git {
            path: f.path.clone(),
            old_path: f.old_path.clone(),
            status: st.to_string(),
        });
    }

    let spec = crate::core::ReviewSpec::git(
        root.to_path_buf(),
        diffuse_git::GitCompare::Worktree,
        Vec::new(),
        None,
    );
    let mut state = AppState::from_spec(out, spec, DiffuseTheme::dark());
    state.enable_async_on_demand();

    let beta_fi = state
        .base_output
        .files
        .iter()
        .position(|f| f.path == std::path::Path::new("beta.rs"))
        .expect("beta.rs present");
    let delta_fi = state
        .base_output
        .files
        .iter()
        .position(|f| f.path == std::path::Path::new("delta.rs"))
        .expect("delta.rs present");

    // Collapse & unload beta.rs (delta.rs is untracked -> collapsed by
    // default; explicitly release its memory too so both are unloaded
    // stubs).
    state.toggle_file_collapse(beta_fi);
    state.base_output.files[delta_fi].release_rendered_memory();
    assert!(!state.is_file_loaded(beta_fi));
    assert!(!state.is_file_loaded(delta_fi));

    let wait_scan = |st: &mut AppState| {
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while st.is_search_scanning() {
            st.poll_search_scan();
            assert!(
                std::time::Instant::now() < deadline,
                "background search scan timed out"
            );
            thread::sleep(Duration::from_millis(2));
        }
        st.poll_search_scan();
    };
    let wait_load = |st: &mut AppState, fi: usize| {
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while !st.is_file_loaded(fi) {
            st.poll_on_demand();
            assert!(
                std::time::Instant::now() < deadline,
                "on-demand file load timed out for file {fi}"
            );
            thread::sleep(Duration::from_millis(2));
        }
    };

    let press = |st: &mut AppState, code: KeyCode, mods: KeyModifiers| {
        crate::event::handle_event(st, crate::event::Event::Key(KeyEvent::new(code, mods)));
    };

    // 1. Search for needle in unloaded modified git file beta.rs and press
    //    Enter immediately (even before scan finishes): async scan + lazy
    //    on-demand load must expand beta.rs and jump to the matched row.
    press(&mut state, KeyCode::Char('/'), KeyModifiers::NONE);
    for ch in "unique_beta_needle".chars() {
        press(&mut state, KeyCode::Char(ch), KeyModifiers::NONE);
    }
    press(&mut state, KeyCode::Enter, KeyModifiers::NONE);
    wait_scan(&mut state);
    wait_load(&mut state, beta_fi);
    assert_eq!(state.current_file_idx(), beta_fi);
    assert!(
        state
            .search
            .as_ref()
            .unwrap()
            .matches
            .iter()
            .all(|m| !m.is_unloaded),
        "loaded beta.rs matches must be upgraded from unloaded"
    );

    // 2. Search for needle in unloaded untracked file delta.rs, cancel with Esc
    //    -> stale scan must not leak matches.
    press(&mut state, KeyCode::Char('/'), KeyModifiers::NONE);
    press(&mut state, KeyCode::Char('u'), KeyModifiers::CONTROL);
    for ch in "unique_untracked_needle".chars() {
        press(&mut state, KeyCode::Char(ch), KeyModifiers::NONE);
    }
    assert!(
        state.has_pending_search_work() && !state.is_search_scanning(),
        "typing in async prompt must hold evaluation behind debounce"
    );
    let _ = state.poll_search_at(Instant::now() + SEARCH_INPUT_DEBOUNCE);
    wait_scan(&mut state);
    assert!(
        state
            .search
            .as_ref()
            .unwrap()
            .matches
            .iter()
            .any(|m| m.file_idx == delta_fi && m.is_unloaded),
        "background scan must find needle in unloaded untracked file"
    );
    // Confirm overlay, then manually move cursor away before delta.rs
    // finishes loading -> pending_jump cleared, manual expand still
    // upgrades unloaded matches cleanly.
    press(&mut state, KeyCode::Enter, KeyModifiers::NONE);
    press(&mut state, KeyCode::Up, KeyModifiers::NONE);
    assert!(
        state.search.as_ref().unwrap().pending_jump.is_none(),
        "manual navigation must clear pending_jump"
    );
    wait_load(&mut state, delta_fi);
    assert!(
        state
            .search
            .as_ref()
            .unwrap()
            .matches
            .iter()
            .any(|m| m.file_idx == delta_fi && !m.is_unloaded),
        "async load completion must upgrade unloaded matches even without pending_jump"
    );

    // Esc cancels overlay and any scan cleanly.
    press(&mut state, KeyCode::Esc, KeyModifiers::NONE);
    assert!(state.search.is_none());
}

#[test]
fn test_search_debounce_grace_and_calm_cadence_timestamps() {
    let mut s = sample_state();
    s.enable_async_on_demand();
    let t0 = Instant::now();

    // Simulate a live typing debounce + slow background scan with a manual
    // channel so every timestamp boundary is tested deterministically.
    let origin = SearchOrigin {
        row_idx: s.row_idx,
        vis_line: s.vis_line,
        scroll: s.scroll,
    };
    let mut st = SearchState::new_prompt(SearchDirection::Forward, "alpha", origin);
    let (tx, rx) = mpsc::channel();
    s.search_scan_gen = 7;
    s.search_scan_rx = Some(rx);
    st.evaluated = true;
    st.phase = SearchPhase::Scanning(ScanProgress::new(t0, Some(Vec::new()), false));
    s.search = Some(st);

    let file0_path = s.base_output.files[0].path.clone();
    // Force file 0 unloaded so background FileMatches are accepted.
    s.base_output.files[0].release_rendered_memory();

    let mk_match = |col: usize| SearchMatch {
        file_idx: 0,
        hunk_idx: 0,
        row_in_hunk: 0,
        side: SearchSide::Unified,
        pieces: vec![(col, col + 5)],
        old_line: Some(1),
        new_line: Some(1),
        is_unloaded: true,
    };

    // 1. Before SETTLE_GRACE_DELAY: arriving match is buffered silently and
    //    `show_scanning()` stays false (no premature redraw).
    tx.send(SearchScanMsg::FileMatches {
        generation: 7,
        file_idx: 0,
        file_path: file0_path.clone(),
        matches: vec![mk_match(0)],
    })
    .unwrap();
    assert!(!s.poll_search_at(t0 + Duration::from_millis(60)));
    assert!(!s.search.as_ref().unwrap().show_scanning());
    assert!(s.search.as_ref().unwrap().matches.is_empty());

    // 2. At SETTLE_GRACE_DELAY: `show_scanning()` turns true and staged match
    //    flushes cleanly.
    let t_grace = t0 + SETTLE_GRACE_DELAY;
    assert!(s.poll_search_at(t_grace));
    assert!(s.search.as_ref().unwrap().show_scanning());
    assert_eq!(s.search.as_ref().unwrap().matches.len(), 1);

    // 3. Before CALM_RENDER_CADENCE: further arriving matches stay buffered.
    tx.send(SearchScanMsg::FileMatches {
        generation: 7,
        file_idx: 0,
        file_path: file0_path,
        matches: vec![mk_match(0), mk_match(8)],
    })
    .unwrap();
    assert!(!s.poll_search_at(t_grace + Duration::from_millis(40)));
    assert_eq!(s.search.as_ref().unwrap().matches.len(), 1);

    // 4. At CALM_RENDER_CADENCE: buffered matches flush in one calm step.
    let t_cadence = t_grace + CALM_RENDER_CADENCE;
    assert!(s.poll_search_at(t_cadence));
    assert_eq!(s.search.as_ref().unwrap().matches.len(), 2);

    // 5. On Done: scan finishes immediately and clears the scanning phase.
    tx.send(SearchScanMsg::Done { generation: 7 }).unwrap();
    assert!(s.poll_search_at(t_cadence + Duration::from_millis(5)));
    assert!(!s.search.as_ref().unwrap().is_scanning());
    assert!(!s.search.as_ref().unwrap().show_scanning());
}

fn unloaded_scan_state(
    jump_on_done: bool,
) -> (AppState, mpsc::Sender<SearchScanMsg>, Instant, PathBuf) {
    let mut s = sample_state();
    s.enable_async_on_demand();
    let t0 = Instant::now();
    let origin = SearchOrigin {
        row_idx: s.row_idx,
        vis_line: s.vis_line,
        scroll: s.scroll,
    };
    let mut st = SearchState::new_prompt(SearchDirection::Forward, "alpha", origin);
    st.mode = SearchMode::Overlay;
    st.evaluated = true;
    st.phase = SearchPhase::Scanning(ScanProgress::new(t0, Some(Vec::new()), jump_on_done));
    let (tx, rx) = mpsc::channel();
    s.search_scan_gen = 3;
    s.search_scan_rx = Some(rx);
    s.search = Some(st);
    s.base_output.files[0].release_rendered_memory();
    let path = s.base_output.files[0].path.clone();
    (s, tx, t0, path)
}

fn unloaded_match() -> SearchMatch {
    SearchMatch {
        file_idx: 0,
        hunk_idx: 0,
        row_in_hunk: 0,
        side: SearchSide::Unified,
        pieces: vec![(0, 5)],
        old_line: Some(1),
        new_line: Some(1),
        is_unloaded: true,
    }
}

/// A scan that outlives the grace window must still reveal the best match once
/// it completes: the grace flush alone must not consume the pending jump.
#[test]
fn test_slow_scan_overlay_jumps_once_on_done_after_grace_flush() {
    let (mut s, tx, t0, path) = unloaded_scan_state(true);
    tx.send(SearchScanMsg::FileMatches {
        generation: 3,
        file_idx: 0,
        file_path: path,
        matches: vec![unloaded_match()],
    })
    .unwrap();

    assert!(s.poll_search_at(t0 + SETTLE_GRACE_DELAY));
    assert!(
        s.search.as_ref().unwrap().pending_jump.is_none(),
        "the grace flush must not jump"
    );

    tx.send(SearchScanMsg::Done { generation: 3 }).unwrap();
    assert!(s.poll_search_at(t0 + SETTLE_GRACE_DELAY * 4));
    assert!(
        s.search.as_ref().unwrap().pending_jump.is_some(),
        "completion must jump to the best match, loading its unloaded file"
    );
}

/// A manual step during the scan cancels the post-scan jump, and a refresh scan
/// (which never owned the jump) leaves the viewport alone.
#[test]
fn test_scan_done_does_not_jump_after_manual_step_or_for_refresh() {
    for owns_jump in [true, false] {
        let (mut s, tx, t0, path) = unloaded_scan_state(owns_jump);
        if owns_jump {
            s.search.as_mut().unwrap().cancel_jump_on_done();
        }
        tx.send(SearchScanMsg::FileMatches {
            generation: 3,
            file_idx: 0,
            file_path: path,
            matches: vec![unloaded_match()],
        })
        .unwrap();
        tx.send(SearchScanMsg::Done { generation: 3 }).unwrap();
        assert!(s.poll_search_at(t0 + Duration::from_millis(5)));
        let search = s.search.as_ref().unwrap();
        assert_eq!(search.matches.len(), 1, "matches commit either way");
        assert!(
            search.pending_jump.is_none(),
            "no jump when it was not owed"
        );
    }
}

/// Reopening the prompt from the overlay keeps the previous matches on screen
/// while the fresh scan runs, instead of blanking them.
#[test]
fn test_reopen_prompt_keeps_previous_matches_during_rescan() {
    let mut s = sample_state();
    s.enable_async_on_demand();
    s.toggle_file_collapse(0);
    let origin = SearchOrigin {
        row_idx: s.row_idx,
        vis_line: s.vis_line,
        scroll: s.scroll,
    };
    let mut st = SearchState::new_prompt(SearchDirection::Forward, "alpha", origin);
    st.mode = SearchMode::Overlay;
    st.evaluated = true;
    st.matches = vec![unloaded_match()];
    st.active = Some(0);
    s.search = Some(st);

    s.start_search(SearchDirection::Backward);

    let search = s.search.as_ref().unwrap();
    assert_eq!(search.mode, SearchMode::Prompt);
    assert_eq!(search.direction, SearchDirection::Backward);
    assert_eq!(search.query(), "alpha");
    assert!(
        search.is_scanning(),
        "the query is re-evaluated against the worktree"
    );
    assert_eq!(search.matches.len(), 1, "previous matches stay visible");
    assert_eq!(search.active, Some(0));
}

#[test]
fn test_splice_file_matches_clearing_last_active_match_does_not_overflow() {
    let origin = SearchOrigin {
        row_idx: 0,
        vis_line: 0,
        scroll: 0,
    };

    // Removing the only match in file 0 leaves matches empty -> active becomes None.
    let mut search = SearchState::new_prompt(SearchDirection::Forward, "alpha", origin);
    search.matches = vec![unloaded_match()];
    search.active = Some(0);
    assert_eq!(splice_file_matches(&mut search, 0, Vec::new(), None), None);
    assert!(search.matches.is_empty());
    assert_eq!(search.active, None);

    // Removing file 1's match when file 0 still has a match clamps active to 0.
    let mut m0 = unloaded_match();
    m0.file_idx = 0;
    let mut m1 = unloaded_match();
    m1.file_idx = 1;
    search.matches = vec![m0, m1];
    search.active = Some(1);
    assert_eq!(splice_file_matches(&mut search, 1, Vec::new(), None), None);
    assert_eq!(search.matches.len(), 1);
    assert_eq!(search.active, Some(0));
}

#[test]
fn test_active_search_updates_across_filesystem_reloads_positive_and_negative() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let repo = diffuse_git::testing::init_repo(root).unwrap();
    diffuse_git::testing::commit_files(&repo, "init", &[("a.rs", "fn old() {}\n")]).unwrap();
    std::fs::write(root.join("a.rs"), "fn alpha_hit() {}\n").unwrap();

    let load_state = || {
        let loaded =
            crate::core::git::load_git_repo_with_notes(root, &[], &[], false, 4, None, None)
                .unwrap();
        let out = crate::core::pipeline::run_pipeline_full(
            &loaded.diff,
            Some(loaded.new_content),
            Some(loaded.old_content),
            crate::core::PipelineOptions::default(),
        );
        let spec = crate::core::ReviewSpec::git(
            root.to_path_buf(),
            diffuse_git::GitCompare::Worktree,
            Vec::new(),
            None,
        );
        let mut s = AppState::from_spec(out, spec, DiffuseTheme::dark());
        s.enable_async_on_demand();
        s
    };

    let status_bar_text = |s: &mut AppState| -> String {
        let buf = s.render_to_buffer(100, 20);
        (0..100u16)
            .map(|x| buf[(x, 1)].symbol())
            .collect::<String>()
    };

    let wait_scan = |st: &mut AppState| {
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while st.is_search_scanning() {
            st.poll_search_scan();
            assert!(
                std::time::Instant::now() < deadline,
                "background search scan timed out"
            );
            thread::sleep(Duration::from_millis(2));
        }
        st.poll_search_scan();
    };

    // Start with one positive match in a.rs.
    let mut state = load_state();
    state.start_search(SearchDirection::Forward);
    state.handle_search_prompt_paste("alpha_hit");
    state.confirm_search_prompt();
    let s = state.search.as_ref().unwrap();
    assert_eq!(s.matches.len(), 1);
    assert_eq!(s.active, Some(0));
    assert!(
        status_bar_text(&mut state).contains("1/1"),
        "expected 1/1 in status bar, got {:?}",
        status_bar_text(&mut state)
    );

    // 1. Positive -> Negative (file stays in diff, match removed).
    std::fs::write(root.join("a.rs"), "fn beta_only() {}\n").unwrap();
    crate::actions::reload_specific_files(&mut state, &[PathBuf::from("a.rs")]).unwrap();
    let s = state.search.as_ref().unwrap();
    assert!(s.matches.is_empty());
    assert_eq!(s.active, None);
    assert!(
        status_bar_text(&mut state).contains("no matches"),
        "expected 'no matches' in status bar, got {:?}",
        status_bar_text(&mut state)
    );

    // 2. Negative -> Positive (loaded file gains two matches via reload_specific_files).
    std::fs::write(
        root.join("a.rs"),
        "fn alpha_hit() {}\nfn alpha_hit_two() {}\n",
    )
    .unwrap();
    crate::actions::reload_specific_files(&mut state, &[PathBuf::from("a.rs")]).unwrap();
    let s = state.search.as_ref().unwrap();
    assert_eq!(s.matches.len(), 2);
    assert_eq!(s.active, Some(0));
    assert!(
        status_bar_text(&mut state).contains("1/2"),
        "expected 1/2 in status bar, got {:?}",
        status_bar_text(&mut state)
    );

    // 3. Positive -> Negative when diff becomes completely empty (Bug 1: reload early return).
    std::fs::write(root.join("a.rs"), "fn old() {}\n").unwrap();
    crate::actions::reload_diff(&mut state).unwrap();
    assert!(state.active_output().files.is_empty());
    let s = state.search.as_ref().unwrap();
    assert!(
        s.matches.is_empty(),
        "empty diff reload must clear stale search matches"
    );
    assert_eq!(s.active, None);
    let bar = status_bar_text(&mut state);
    assert!(
        bar.contains("no matches"),
        "expected 'no matches' on empty diff reload, got {bar:?}"
    );

    // 4. Negative -> Positive via newly added lazy-collapsed untracked file (Bug 3: commit_finished_scan).
    std::fs::write(root.join("extra.rs"), "fn alpha_hit() {}\n").unwrap();
    let loaded =
        crate::core::git::load_git_repo_with_notes(root, &[], &[], false, 4, None, None).unwrap();
    let mut lazy_out = crate::core::pipeline::run_pipeline_full(
        &loaded.diff,
        Some(loaded.new_content),
        Some(loaded.old_content),
        crate::core::PipelineOptions::default().with_lazy_collapsed(true),
    );
    let mut extra_file = lazy_out.files.remove(0);
    extra_file.raw_source = Some(RawFileSource::Git {
        path: PathBuf::from("extra.rs"),
        old_path: None,
        status: "untracked".to_string(),
    });
    let snap = state.capture_cursor_snapshot();
    state.replace_or_insert_file(extra_file, &snap);
    wait_scan(&mut state);
    let s = state.search.as_ref().unwrap();
    assert_eq!(s.matches.len(), 1);
    assert_eq!(
        s.active,
        Some(0),
        "commit_finished_scan must select active match when transitioning 0 -> >0"
    );
    assert!(status_bar_text(&mut state).contains("1/1"));

    // 5. Retain with empty seen set must clear matches (Bug 2: retain_files_preserving_snapshot).
    let snap2 = state.capture_cursor_snapshot();
    state.retain_files_preserving_snapshot(&std::collections::HashSet::new(), &snap2);
    let s = state.search.as_ref().unwrap();
    assert!(
        s.matches.is_empty(),
        "retain_files_preserving_snapshot must refresh search matches"
    );
    assert_eq!(s.active, None);

    // 6. Negative -> Positive via on_file_loaded_for_search without pending jump (Bug 4).
    let full_loaded =
        crate::core::git::load_git_repo_with_notes(root, &[], &[], false, 4, None, None).unwrap();
    let full_out = crate::core::pipeline::run_pipeline_full(
        &full_loaded.diff,
        Some(full_loaded.new_content),
        Some(full_loaded.old_content),
        crate::core::PipelineOptions::default(),
    );
    state.base_output = full_out;
    state.rebuild_flat_preserving_snapshot(&snap2);
    let s = state.search.as_mut().unwrap();
    assert!(s.matches.is_empty());
    assert_eq!(s.active, None);
    state.on_file_loaded_for_search(0);
    let s = state.search.as_ref().unwrap();
    assert_eq!(s.matches.len(), 1);
    assert_eq!(
        s.active,
        Some(0),
        "on_file_loaded_for_search must set active when transitioning 0 -> >0"
    );
}

#[test]
fn test_active_search_updates_across_filesystem_reloads_positive_and_negative() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let repo = diffuse_git::testing::init_repo(root).unwrap();
    diffuse_git::testing::commit_files(&repo, "init", &[("a.rs", "fn old() {}\n")]).unwrap();
    std::fs::write(root.join("a.rs"), "fn alpha_hit() {}\n").unwrap();

    let load_state = || {
        let loaded = crate::core::git::load_git_repo_with_notes(
            root,
            &[],
            &[],
            false,
            4,
            None,
            None,
        )
        .unwrap();
        let out = crate::core::pipeline::run_pipeline_full(
            &loaded.diff,
            Some(loaded.new_content),
            Some(loaded.old_content),
            crate::core::PipelineOptions::default(),
        );
        let spec = crate::core::ReviewSpec::git(
            root.to_path_buf(),
            diffuse_git::GitCompare::Worktree,
            Vec::new(),
            None,
        );
        let mut s = AppState::from_spec(out, spec, DiffuseTheme::dark());
        s.enable_async_on_demand();
        s
    };

    let status_bar_text = |s: &mut AppState| -> String {
        let buf = s.render_to_buffer(100, 20);
        (0..100u16)
            .map(|x| buf[(x, 1)].symbol())
            .collect::<String>()
    };

    let wait_scan = |st: &mut AppState| {
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while st.is_search_scanning() {
            st.poll_search_scan();
            assert!(
                std::time::Instant::now() < deadline,
                "background search scan timed out"
            );
            thread::sleep(Duration::from_millis(2));
        }
        st.poll_search_scan();
    };

    // Start with one positive match in a.rs.
    let mut state = load_state();
    state.start_search(SearchDirection::Forward);
    state.handle_search_prompt_paste("alpha_hit");
    state.confirm_search_prompt();
    let s = state.search.as_ref().unwrap();
    assert_eq!(s.matches.len(), 1);
    assert_eq!(s.active, Some(0));
    assert!(
        status_bar_text(&mut state).contains("1/1"),
        "expected 1/1 in status bar, got {:?}",
        status_bar_text(&mut state)
    );

    // 1. Positive -> Negative (file stays in diff, match removed).
    std::fs::write(root.join("a.rs"), "fn beta_only() {}\n").unwrap();
    crate::actions::reload_specific_files(&mut state, &[PathBuf::from("a.rs")]).unwrap();
    let s = state.search.as_ref().unwrap();
    assert!(s.matches.is_empty());
    assert_eq!(s.active, None);
    assert!(
        status_bar_text(&mut state).contains("no matches"),
        "expected 'no matches' in status bar, got {:?}",
        status_bar_text(&mut state)
    );

    // 2. Negative -> Positive (loaded file gains two matches via reload_specific_files).
    std::fs::write(
        root.join("a.rs"),
        "fn alpha_hit() {}\nfn alpha_hit_two() {}\n",
    )
    .unwrap();
    crate::actions::reload_specific_files(&mut state, &[PathBuf::from("a.rs")]).unwrap();
    let s = state.search.as_ref().unwrap();
    assert_eq!(s.matches.len(), 2);
    assert_eq!(s.active, Some(0));
    assert!(
        status_bar_text(&mut state).contains("1/2"),
        "expected 1/2 in status bar, got {:?}",
        status_bar_text(&mut state)
    );

    // 3. Positive -> Negative when diff becomes completely empty (Bug 1: reload early return).
    std::fs::write(root.join("a.rs"), "fn old() {}\n").unwrap();
    crate::actions::reload_diff(&mut state).unwrap();
    assert!(state.active_output().files.is_empty());
    let s = state.search.as_ref().unwrap();
    assert!(
        s.matches.is_empty(),
        "empty diff reload must clear stale search matches"
    );
    assert_eq!(s.active, None);
    let bar = status_bar_text(&mut state);
    assert!(
        bar.contains("no matches"),
        "expected 'no matches' on empty diff reload, got {bar:?}"
    );

    // 4. Negative -> Positive via newly added lazy-collapsed untracked file (Bug 3: commit_finished_scan).
    std::fs::write(root.join("extra.rs"), "fn alpha_hit() {}\n").unwrap();
    let loaded = crate::core::git::load_git_repo_with_notes(
        root,
        &[],
        &[],
        false,
        4,
        None,
        None,
    )
    .unwrap();
    let mut lazy_out = crate::core::pipeline::run_pipeline_full(
        &loaded.diff,
        Some(loaded.new_content),
        Some(loaded.old_content),
        crate::core::PipelineOptions::default().with_lazy_collapsed(true),
    );
    let mut extra_file = lazy_out.files.remove(0);
    extra_file.raw_source = Some(RawFileSource::Git {
        path: PathBuf::from("extra.rs"),
        old_path: None,
        status: "untracked".to_string(),
    });
    let snap = state.capture_cursor_snapshot();
    state.replace_or_insert_file(extra_file, &snap);
    wait_scan(&mut state);
    let s = state.search.as_ref().unwrap();
    assert_eq!(s.matches.len(), 1);
    assert_eq!(
        s.active,
        Some(0),
        "commit_finished_scan must select active match when transitioning 0 -> >0"
    );
    assert!(status_bar_text(&mut state).contains("1/1"));

    // 5. Retain with empty seen set must clear matches (Bug 2: retain_files_preserving_snapshot).
    let snap2 = state.capture_cursor_snapshot();
    state.retain_files_preserving_snapshot(&std::collections::HashSet::new(), &snap2);
    let s = state.search.as_ref().unwrap();
    assert!(
        s.matches.is_empty(),
        "retain_files_preserving_snapshot must refresh search matches"
    );
    assert_eq!(s.active, None);

    // 6. Negative -> Positive via on_file_loaded_for_search without pending jump (Bug 4).
    let full_loaded = crate::core::git::load_git_repo_with_notes(
        root,
        &[],
        &[],
        false,
        4,
        None,
        None,
    )
    .unwrap();
    let full_out = crate::core::pipeline::run_pipeline_full(
        &full_loaded.diff,
        Some(full_loaded.new_content),
        Some(full_loaded.old_content),
        crate::core::PipelineOptions::default(),
    );
    state.base_output = full_out;
    state.rebuild_flat_preserving_snapshot(&snap2);
    let s = state.search.as_mut().unwrap();
    assert!(s.matches.is_empty());
    assert_eq!(s.active, None);
    state.on_file_loaded_for_search(0);
    let s = state.search.as_ref().unwrap();
    assert_eq!(s.matches.len(), 1);
    assert_eq!(
        s.active,
        Some(0),
        "on_file_loaded_for_search must set active when transitioning 0 -> >0"
    );
}
