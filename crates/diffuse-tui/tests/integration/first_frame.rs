//! Startup latency coverage for the interactive loop.
//!
//! The loop renders through a [`Session`]; this test supplies a session backed
//! by an in-memory Ratatui buffer so the first presented frame can be inspected
//! and timed without a terminal.

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    io,
    sync::mpsc,
    time::{Duration, Instant},
};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use diffuse_tui::{
    AppState, PollOutcome, Session,
    core::{
        DEFAULT_EXPAND_LINES, PipelineOptions, ReviewSpec, pipeline::run_pipeline_full,
        wire::PipelineOutput,
    },
    render::{DiffuseTheme, theme::TerminalMode},
    run_session, run_session_with_clock,
};
use ratatui::{Terminal, backend::TestBackend, layout::Rect};

const WIDTH: u16 = 80;
const HEIGHT: u16 = 24;

/// Ceiling for presenting the first frame. The stall this test guards against
/// was measured in seconds, so a quarter second leaves ample margin.
const FIRST_FRAME_BUDGET: Duration = Duration::from_millis(250);

fn sample_output() -> PipelineOutput {
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n fn hello() {\n-    println!(\"old\");\n+    println!(\"new\");\n }\n";
    run_pipeline_full(diff, None, None, PipelineOptions::default())
}

/// A session that renders into an in-memory buffer, records every frame, and
/// ends the loop after `polls_left` idle polls.
struct BufferedSession {
    terminal: RefCell<Terminal<TestBackend>>,
    polls_left: Cell<usize>,
    events: RefCell<VecDeque<PollOutcome>>,
    initial_bg_mode: Option<TerminalMode>,
    drawn: usize,
    first_frame: Option<(Instant, String)>,
    frames: Vec<String>,
    themes: Vec<DiffuseTheme>,
    width: Cell<u16>,
    height: Cell<u16>,
    /// End the loop once the reload completion badge has settled into the
    /// rendered frames, so tests do not depend on a fixed poll budget for
    /// background reload work.
    disconnect_on_reloaded_badge: bool,
    /// Callback run once the first frame has been recorded. Tests use it to
    /// release an open stream only after frame 0 was rendered.
    on_first_frame: RefCell<Option<Box<dyn FnOnce()>>>,
}

impl BufferedSession {
    fn new(polls_left: usize) -> Self {
        Self::with_dimensions(WIDTH, HEIGHT, polls_left)
    }

    fn with_dimensions(width: u16, height: u16, polls_left: usize) -> Self {
        let backend = TestBackend::new(width, height);
        Self {
            terminal: RefCell::new(
                Terminal::new(backend).expect("in-memory terminal must construct"),
            ),
            polls_left: Cell::new(polls_left),
            events: RefCell::new(VecDeque::new()),
            initial_bg_mode: None,
            drawn: 0,
            first_frame: None,
            frames: Vec::new(),
            themes: Vec::new(),
            width: Cell::new(width),
            height: Cell::new(height),
            disconnect_on_reloaded_badge: false,
            on_first_frame: RefCell::new(None),
        }
    }

    fn with_disconnect_on_reloaded_badge(mut self) -> Self {
        self.disconnect_on_reloaded_badge = true;
        self
    }

    fn with_on_first_frame(mut self, callback: impl FnOnce() + 'static) -> Self {
        self.on_first_frame = RefCell::new(Some(Box::new(callback)));
        self
    }

    fn with_initial_bg_mode(mut self, mode: TerminalMode) -> Self {
        self.initial_bg_mode = Some(mode);
        self
    }

    fn push_event(&self, event: Event) {
        self.events
            .borrow_mut()
            .push_back(PollOutcome::Event(event));
    }

    fn push_bg_mode(&self, mode: TerminalMode) {
        self.events
            .borrow_mut()
            .push_back(PollOutcome::BackgroundMode(mode));
    }

    fn push_idle(&self) {
        self.events.borrow_mut().push_back(PollOutcome::Idle);
    }

    /// Flatten the rendered buffer into text with one line per terminal row.
    fn screen_text(&self) -> String {
        let term = self.terminal.borrow();
        let buffer = term.backend().buffer();
        let mut text = String::new();
        let (w, h) = (self.width.get(), self.height.get());
        for y in 0..h {
            for x in 0..w {
                text.push_str(buffer[(x, y)].symbol());
            }
            text.push('\n');
        }
        text
    }
}

impl Session for BufferedSession {
    fn initial_background_mode(&self) -> Option<TerminalMode> {
        self.initial_bg_mode
    }

    fn poll_outcome(&self, _timeout: Duration) -> PollOutcome {
        // The first frame with the completion badge is painted before the
        // deferred flat rebuild; the next frame carries the rebuilt diff.
        // Wait for both so the test sees the settled content before exiting.
        if self.disconnect_on_reloaded_badge
            && self.frames.len() >= 2
            && self
                .frames
                .iter()
                .rev()
                .take(2)
                .all(|frame| frame.contains("↻ reloaded diff"))
        {
            return PollOutcome::Disconnected;
        }
        if let Some(outcome) = self.events.borrow_mut().pop_front() {
            if let PollOutcome::Event(Event::Resize(w, h)) = outcome {
                self.width.set(w);
                self.height.set(h);
                let mut term = self.terminal.borrow_mut();
                term.backend_mut().resize(w, h);
                let _ = term.resize(Rect::new(0, 0, w, h));
            }
            return outcome;
        }
        let remaining = self.polls_left.get();
        if remaining == 0 {
            return PollOutcome::Disconnected;
        }
        self.polls_left.set(remaining - 1);
        PollOutcome::Idle
    }

    fn size(&self) -> (u16, u16) {
        (self.width.get(), self.height.get())
    }

    fn draw_frame(&mut self, state: &mut AppState) -> io::Result<()> {
        self.terminal
            .borrow_mut()
            .draw(|frame| state.render_ratatui_frame(frame))
            .map_err(io::Error::other)?;
        self.drawn += 1;
        let screen = self.screen_text();
        self.themes.push(state.theme);
        if self.first_frame.is_none() {
            self.first_frame = Some((Instant::now(), screen.clone()));
        }
        self.frames.push(screen);
        if let Some(callback) = self.on_first_frame.borrow_mut().take() {
            callback();
        }
        Ok(())
    }

    fn suspend(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn resume(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A clock that advances by [`STEPPING_CLOCK_INCREMENT`] on every read, so
/// grace-period checks expire without waiting on real time.
fn stepping_clock() -> impl Fn() -> Instant {
    const STEPPING_CLOCK_INCREMENT: Duration = Duration::from_millis(200);
    let now = Cell::new(Instant::now());
    move || {
        let current = now.get();
        now.set(current + STEPPING_CLOCK_INCREMENT);
        current
    }
}

/// Wraps [`BufferedSession`] and sleeps briefly on each `Idle` poll so
/// background threads (slow streams or git reloads) can make real wall-clock
/// progress before the session disconnects.
struct PacedSession {
    inner: BufferedSession,
}

impl Session for PacedSession {
    fn poll_outcome(&self, timeout: Duration) -> PollOutcome {
        let out = self.inner.poll_outcome(timeout);
        if matches!(out, PollOutcome::Idle) {
            std::thread::sleep(Duration::from_millis(10));
        }
        out
    }

    fn size(&self) -> (u16, u16) {
        self.inner.size()
    }

    fn draw_frame(&mut self, state: &mut AppState) -> io::Result<()> {
        self.inner.draw_frame(state)
    }

    fn suspend(&mut self) -> io::Result<()> {
        self.inner.suspend()
    }

    fn resume(&mut self) -> io::Result<()> {
        self.inner.resume()
    }
}

/// A streamed file large enough that building its view is not free.
fn large_streamed_file() -> diffuse_tui::core::wire::OutputFile {
    let mut diff = String::from(
        "diff --git a/big.rs b/big.rs\n--- a/big.rs\n+++ b/big.rs\n@@ -1,200 +1,200 @@\n",
    );
    for i in 0..200 {
        diff.push_str(&format!("-let old_{i} = {i};\n+let new_{i} = {i};\n"));
    }
    let mut output = run_pipeline_full(&diff, None, None, PipelineOptions::default());
    output.files.remove(0)
}

#[test]
fn first_frame_is_presented_promptly() {
    let mut session = BufferedSession::new(0);
    let target = ReviewSpec::diff_stream("diffuse", vec![], None);

    let started = Instant::now();
    run_session(
        &mut session,
        sample_output(),
        None,
        None,
        target,
        DEFAULT_EXPAND_LINES,
        DiffuseTheme::dark(),
        false,
        false,
        false,
        None,
        None,
        None,
    )
    .expect("the loop returns after the session disconnects");
    let elapsed = started.elapsed();

    let (presented_at, screen) = session
        .first_frame
        .expect("the loop must present a frame before polling");
    assert!(
        presented_at >= started,
        "the first frame must be presented after the loop starts"
    );
    assert_eq!(
        session.drawn, 1,
        "the loop must present one frame before the disconnect ends it"
    );
    assert!(
        elapsed < FIRST_FRAME_BUDGET,
        "first frame took {elapsed:?}, budget is {FIRST_FRAME_BUDGET:?}"
    );
    assert!(
        screen.contains("lib.rs"),
        "first frame must show the changed file:\n{screen}"
    );
    assert!(
        screen.contains("diffuse"),
        "first frame must show the review title:\n{screen}"
    );
}

/// A stream that finishes within the initial grace window settles directly into
/// frame 0 with no `streaming...` flash; a stream still open past the grace
/// window shows `streaming...` rather than prematurely claiming the diff is
/// empty, then updates once the stream disconnects.
#[test]
fn empty_state_notice_waits_for_the_stream() {
    // 1. Fast empty stream (closes immediately): settles straight into frame 0
    //    with no `streaming...` flash.
    let mut fast_session = BufferedSession::new(1);
    let (fast_tx, fast_rx) = mpsc::channel::<diffuse_tui::core::wire::OutputFile>();
    drop(fast_tx);

    run_session(
        &mut fast_session,
        PipelineOutput {
            files: Vec::new(),
            branch: String::new(),
            untracked_skipped: Vec::new(),
        },
        Some(fast_rx),
        None,
        ReviewSpec::diff_stream("diffuse", vec![], None),
        DEFAULT_EXPAND_LINES,
        DiffuseTheme::dark(),
        false,
        false,
        false,
        None,
        None,
        None,
    )
    .expect("the loop returns after the session disconnects");

    assert!(
        !fast_session.frames[0].contains("streaming..."),
        "a fast empty stream must not flash streaming... on frame 0:\n{}",
        fast_session.frames[0]
    );
    assert!(
        fast_session.frames[0].contains("No diff to display."),
        "a fast empty stream must settle directly into the empty-state verdict:\n{}",
        fast_session.frames[0]
    );

    // 2. Slow empty stream (stays open past the 120ms grace window): frame 0
    //    must show `streaming...` (not "No diff to display.") while the stream
    //    is still open, and report empty once the stream disconnects. The
    //    sender is dropped only after frame 0 has been rendered, so frame 0 is
    //    guaranteed to be painted before the stream ends without any live
    //    timing budget.
    let (slow_tx, slow_rx) = mpsc::channel::<diffuse_tui::core::wire::OutputFile>();
    let mut slow_session = BufferedSession::new(2).with_on_first_frame(move || drop(slow_tx));

    run_session_with_clock(
        &mut slow_session,
        PipelineOutput {
            files: Vec::new(),
            branch: String::new(),
            untracked_skipped: Vec::new(),
        },
        Some(slow_rx),
        None,
        ReviewSpec::diff_stream("diffuse", vec![], None),
        DEFAULT_EXPAND_LINES,
        DiffuseTheme::dark(),
        false,
        false,
        false,
        None,
        None,
        None,
        stepping_clock(),
    )
    .expect("the loop returns after the session disconnects");

    let first_screen = &slow_session.frames[0];
    assert!(
        !first_screen.contains("No diff to display."),
        "slow stream frame 0 must not call the undelivered diff empty:\n{first_screen}"
    );
    assert!(
        first_screen.contains("streaming..."),
        "slow stream frame 0 must show that the stream is still running:\n{first_screen}"
    );
    let last = slow_session
        .frames
        .last()
        .expect("the loop must present frames");
    assert!(
        last.contains("No diff to display."),
        "once the slow stream ends, an empty diff must be reported:\n{last}"
    );
}

/// Files that finish streaming within the initial grace window settle into
/// frame 0 in a single paint with no `streaming...` flash; files arriving later
/// in a slow stream still allow frame 0 within the startup budget.
#[test]
fn fast_initial_stream_settles_without_streaming_flash() {
    let mut session = BufferedSession::new(1);
    let target = ReviewSpec::diff_stream("diffuse", vec![], None);
    let (streaming_tx, streaming_rx) = mpsc::channel();
    streaming_tx
        .send(large_streamed_file())
        .expect("queue the streamed file before the loop starts");
    drop(streaming_tx);

    run_session(
        &mut session,
        PipelineOutput {
            files: Vec::new(),
            branch: String::new(),
            untracked_skipped: Vec::new(),
        },
        Some(streaming_rx),
        None,
        target,
        DEFAULT_EXPAND_LINES,
        DiffuseTheme::dark(),
        false,
        false,
        false,
        None,
        None,
        None,
    )
    .expect("the loop returns after the session disconnects");

    assert!(
        session.frames[0].contains("big.rs"),
        "a fast initial stream must settle big.rs directly into frame 0:\n{}",
        session.frames[0]
    );
    assert!(
        !session.frames[0].contains("streaming..."),
        "a fast initial stream must not flash streaming... on frame 0:\n{}",
        session.frames[0]
    );
    assert_eq!(
        session.drawn, 1,
        "a fast initial stream must render in one single paint"
    );
}

/// Pressing `r` on a small git repo reloads in one batched update without
/// flashing `streaming...` or `↻ reloading diff...`, and leaves the `↻ reloaded
/// diff` completion badge in the status bar.
#[test]
fn fast_force_reload_leaves_reloaded_badge_without_streaming_flash() {
    use diffuse_git::testing::{commit_files, init_repo};
    use diffuse_tui::core::git::load_git_repo_with_notes;

    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    let repo = init_repo(root).expect("init_repo");
    commit_files(&repo, "init", &[("a.rs", "fn a() {\n    let x = 1;\n}\n")]).expect("commit");
    std::fs::write(root.join("a.rs"), "fn a() {\n    let x = 2;\n}\n").unwrap();

    let loaded = load_git_repo_with_notes(root, &[], &[], false, 4, None, None, None).unwrap();
    let out = run_pipeline_full(
        &loaded.diff,
        Some(loaded.new_content),
        Some(loaded.old_content),
        PipelineOptions::default(),
    );

    // Mutate file on disk before pressing `r`.
    std::fs::write(root.join("a.rs"), "fn a() {\n    let x = 42;\n}\n").unwrap();

    let session = BufferedSession::new(300).with_disconnect_on_reloaded_badge();
    session.push_event(Event::Key(KeyEvent::new(
        KeyCode::Char('r'),
        KeyModifiers::NONE,
    )));
    let target = ReviewSpec::git(
        root.to_path_buf(),
        diffuse_git::GitCompare::Worktree,
        Vec::new(),
        None,
    );

    // Freeze the clock so the grace window never expires: the reload must
    // settle when the stream disconnects, regardless of how long the git
    // worker actually takes on the host.
    let frozen_now = Instant::now();
    let mut paced = PacedSession { inner: session };
    run_session_with_clock(
        &mut paced,
        out,
        None,
        None,
        target,
        DEFAULT_EXPAND_LINES,
        DiffuseTheme::dark(),
        false,
        false,
        false,
        None,
        None,
        None,
        move || frozen_now,
    )
    .expect("run_session");

    let frames = &paced.inner.frames;
    assert!(
        frames
            .iter()
            .all(|f| !f.contains("streaming...") && !f.contains("reloading diff")),
        "fast `r` reload must not flash streaming... or reloading diff:\n{:?}",
        frames
    );
    let last = frames.last().expect("frames");
    assert!(
        last.contains("42;"),
        "reloaded diff content must appear:\n{last}"
    );
    assert!(
        last.contains("↻ reloaded diff"),
        "completed `r` reload must leave the `↻ reloaded diff` badge:\n{last}"
    );
}

#[test]
fn test_run_session_with_expand_mods_expands_mod_rows() {
    let mut session = BufferedSession::new(1);
    let target = ReviewSpec::diff_stream("diffuse", vec![], None);
    let (streaming_tx, streaming_rx) = mpsc::channel();
    let diff = "diff --git a/test.rs b/test.rs\n--- a/test.rs\n+++ b/test.rs\n@@ -1,3 +1,3 @@\n fn main() {\n-    let a = 1;\n+    let a = 10;\n }\n";
    let file = run_pipeline_full(diff, None, None, PipelineOptions::default())
        .files
        .into_iter()
        .next()
        .unwrap();
    streaming_tx.send(file).unwrap();
    drop(streaming_tx);

    run_session(
        &mut session,
        PipelineOutput {
            files: Vec::new(),
            branch: String::new(),
            untracked_skipped: Vec::new(),
        },
        Some(streaming_rx),
        None,
        target,
        DEFAULT_EXPAND_LINES,
        DiffuseTheme::dark(),
        false,
        false,
        false,
        Some(true),
        None,
        None,
    )
    .expect("the loop returns");

    let last_frame = session.frames.last().unwrap();
    eprintln!("LAST FRAME:\n{last_frame}");
    assert!(last_frame.contains("2 -    let a = 1;"));
    assert!(last_frame.contains("2 +    let a = 10;"));
}

#[test]
fn slow_streamed_file_clears_streaming_label() {
    let (slow_tx, slow_rx) = mpsc::channel::<diffuse_tui::core::wire::OutputFile>();
    let mut slow_session = BufferedSession::new(2).with_on_first_frame(move || {
        let _ = slow_tx.send(large_streamed_file());
        drop(slow_tx);
    });

    run_session_with_clock(
        &mut slow_session,
        PipelineOutput {
            files: Vec::new(),
            branch: String::new(),
            untracked_skipped: Vec::new(),
        },
        Some(slow_rx),
        None,
        ReviewSpec::diff_stream("diffuse", vec![], None),
        DEFAULT_EXPAND_LINES,
        DiffuseTheme::dark(),
        false,
        false,
        false,
        None,
        None,
        None,
        stepping_clock(),
    )
    .expect("the loop returns after the session disconnects");

    let first = &slow_session.frames[0];
    assert!(
        first.contains("streaming..."),
        "slow stream frame 0 must show that the stream is still running:\n{first}"
    );
    let last = slow_session
        .frames
        .last()
        .expect("the loop must present frames");
    assert!(
        last.contains("big.rs"),
        "final frame must show streamed file:\n{last}"
    );
    assert!(
        !last.contains("streaming..."),
        "final frame must clear streaming label:\n{last}"
    );
}

fn is_split_sample_frame(screen: &str) -> bool {
    screen
        .lines()
        .any(|line| line.contains(r#"println!("old");"#) && line.contains(r#"println!("new");"#))
}

#[test]
fn test_run_session_auto_defaults_side_by_side_on_wide_terminal() {
    let mut session = BufferedSession::with_dimensions(190, 24, 0);
    let target = ReviewSpec::diff_stream("diffuse", vec![], None);
    run_session(
        &mut session,
        sample_output(),
        None,
        None,
        target,
        DEFAULT_EXPAND_LINES,
        DiffuseTheme::dark(),
        false,
        false,
        false,
        None,
        None,
        None,
    )
    .expect("the loop returns");

    let screen = &session.first_frame.unwrap().1;
    assert!(
        is_split_sample_frame(screen),
        "190-col terminal must auto-default to side-by-side:\n{screen}"
    );
}

#[test]
fn test_run_session_defaults_to_unified_on_narrow_terminal() {
    let mut session = BufferedSession::with_dimensions(120, 24, 0);
    let target = ReviewSpec::diff_stream("diffuse", vec![], None);
    run_session(
        &mut session,
        sample_output(),
        None,
        None,
        target,
        DEFAULT_EXPAND_LINES,
        DiffuseTheme::dark(),
        false,
        false,
        false,
        None,
        None,
        None,
    )
    .expect("the loop returns");

    let screen = &session.first_frame.unwrap().1;
    assert!(
        !is_split_sample_frame(screen),
        "120-col terminal must default to unified diff:\n{screen}"
    );
}

#[test]
fn test_run_session_auto_adapts_to_resize() {
    let session = BufferedSession::with_dimensions(190, 24, 2);
    session.push_event(Event::Resize(180, 24));
    session.push_idle();
    session.push_event(Event::Resize(190, 24));
    session.push_idle();

    let mut session = session;
    let target = ReviewSpec::diff_stream("diffuse", vec![], None);
    run_session(
        &mut session,
        sample_output(),
        None,
        None,
        target,
        DEFAULT_EXPAND_LINES,
        DiffuseTheme::dark(),
        false,
        false,
        false,
        None,
        None,
        None,
    )
    .expect("the loop returns");

    assert!(session.frames.len() >= 3);
    assert!(
        is_split_sample_frame(&session.frames[0]),
        "Frame 1 at 190 cols must be split mode:\n{}",
        session.frames[0]
    );
    assert!(
        !is_split_sample_frame(&session.frames[1]),
        "Frame 2 at 180 cols must adapt to unified mode:\n{}",
        session.frames[1]
    );
    assert!(
        is_split_sample_frame(&session.frames[2]),
        "Frame 3 at 190 cols must adapt to split mode:\n{}",
        session.frames[2]
    );
}

#[test]
fn test_run_session_explicit_cli_side_by_side_does_not_adapt() {
    let session = BufferedSession::with_dimensions(190, 24, 1);
    session.push_event(Event::Resize(120, 24));

    let mut session = session;
    let target = ReviewSpec::diff_stream("diffuse", vec![], None);
    run_session(
        &mut session,
        sample_output(),
        None,
        None,
        target,
        DEFAULT_EXPAND_LINES,
        DiffuseTheme::dark(),
        false,
        false,
        false,
        None,
        None,
        Some(true),
    )
    .expect("the loop returns");

    assert!(session.frames.len() >= 2);
    assert!(is_split_sample_frame(&session.frames[0]));
    assert!(
        is_split_sample_frame(&session.frames[1]),
        "Frame 2 at 120 cols must remain split when explicit:\n{}",
        session.frames[1]
    );
}

#[test]
fn test_run_session_explicit_cli_unified_does_not_adapt() {
    let session = BufferedSession::with_dimensions(120, 24, 1);
    session.push_event(Event::Resize(190, 24));

    let mut session = session;
    let target = ReviewSpec::diff_stream("diffuse", vec![], None);
    run_session(
        &mut session,
        sample_output(),
        None,
        None,
        target,
        DEFAULT_EXPAND_LINES,
        DiffuseTheme::dark(),
        false,
        false,
        false,
        None,
        None,
        Some(false),
    )
    .expect("the loop returns");

    assert!(session.frames.len() >= 2);
    assert!(!is_split_sample_frame(&session.frames[0]));
    assert!(
        !is_split_sample_frame(&session.frames[1]),
        "Frame 2 at 190 cols must remain unified when explicit:\n{}",
        session.frames[1]
    );
}

#[test]
fn test_run_session_explicit_shortcut_locks_mode_across_resize() {
    let session = BufferedSession::with_dimensions(190, 24, 2);
    session.push_event(Event::Key(KeyEvent::new(
        KeyCode::Char('\\'),
        KeyModifiers::NONE,
    )));
    session.push_idle();
    session.push_event(Event::Resize(200, 24));
    session.push_idle();

    let mut session = session;
    let target = ReviewSpec::diff_stream("diffuse", vec![], None);
    run_session(
        &mut session,
        sample_output(),
        None,
        None,
        target,
        DEFAULT_EXPAND_LINES,
        DiffuseTheme::dark(),
        false,
        false,
        false,
        None,
        None,
        None,
    )
    .expect("the loop returns");

    assert!(session.frames.len() >= 3);
    assert!(is_split_sample_frame(&session.frames[0]));
    assert!(!is_split_sample_frame(&session.frames[1]));
    assert!(
        !is_split_sample_frame(&session.frames[2]),
        "Frame 3 at 200 cols must remain unified after user toggled:\n{}",
        session.frames[2]
    );
}

#[test]
fn test_run_session_f3_shortcut_toggles_side_by_side() {
    let session = BufferedSession::with_dimensions(120, 24, 1);
    // 120 cols defaults to unified mode. Pressing F3 toggles to split mode.
    session.push_event(Event::Key(KeyEvent::new(KeyCode::F(3), KeyModifiers::NONE)));

    let mut session = session;
    let target = ReviewSpec::diff_stream("diffuse", vec![], None);
    run_session(
        &mut session,
        sample_output(),
        None,
        None,
        target,
        DEFAULT_EXPAND_LINES,
        DiffuseTheme::dark(),
        false,
        false,
        false,
        None,
        None,
        None,
    )
    .expect("the loop returns");

    assert!(session.frames.len() >= 2);
    assert!(!is_split_sample_frame(&session.frames[0]));
    assert!(
        is_split_sample_frame(&session.frames[1]),
        "Frame 2 after F3 must be split mode:\n{}",
        session.frames[1]
    );
}

#[test]
fn test_run_session_b_shortcut_toggles_side_by_side() {
    let session = BufferedSession::with_dimensions(120, 24, 1);
    // 120 cols defaults to unified mode. Pressing 'b' toggles to split mode.
    session.push_event(Event::Key(KeyEvent::new(
        KeyCode::Char('b'),
        KeyModifiers::NONE,
    )));

    let mut session = session;
    let target = ReviewSpec::diff_stream("diffuse", vec![], None);
    run_session(
        &mut session,
        sample_output(),
        None,
        None,
        target,
        DEFAULT_EXPAND_LINES,
        DiffuseTheme::dark(),
        false,
        false,
        false,
        None,
        None,
        None,
    )
    .expect("the loop returns");

    assert!(session.frames.len() >= 2);
    assert!(!is_split_sample_frame(&session.frames[0]));
    assert!(
        is_split_sample_frame(&session.frames[1]),
        "Frame 2 after 'b' must be split mode:\n{}",
        session.frames[1]
    );
}

#[test]
fn test_run_session_osc11_initial_late_and_manual_override() {
    // 1. Synchronous initial_background_mode sets frame 0 directly to light.
    let mut initial = BufferedSession::new(0).with_initial_bg_mode(TerminalMode::Light);
    run_session(
        &mut initial,
        sample_output(),
        None,
        None,
        ReviewSpec::diff_stream("diffuse", vec![], None),
        DEFAULT_EXPAND_LINES,
        DiffuseTheme::dark(),
        false,
        false,
        false,
        None,
        None,
        None,
    )
    .expect("session exits cleanly");
    assert_eq!(initial.themes, vec![DiffuseTheme::light()]);

    // 2. Late BackgroundMode updates theme live at idle AND mid-drain, while a
    //    manual ToggleTheme (`T`) locks out any later BackgroundMode reply.
    let mut late = BufferedSession::new(1);
    // Idle poll receives a late Light reply -> redraws with light theme.
    late.push_bg_mode(TerminalMode::Light);
    // Mid-drain burst: 'j' followed by Dark reply during drain -> switches to
    // dark.
    late.push_event(Event::Key(KeyEvent::new(
        KeyCode::Char('j'),
        KeyModifiers::NONE,
    )));
    late.push_bg_mode(TerminalMode::Dark);
    late.push_idle();
    // User explicitly toggles theme ('T') -> light, locking out subsequent
    // replies.
    late.push_event(Event::Key(KeyEvent::new(
        KeyCode::Char('T'),
        KeyModifiers::SHIFT,
    )));
    late.push_idle();
    late.push_bg_mode(TerminalMode::Dark);
    run_session(
        &mut late,
        sample_output(),
        None,
        None,
        ReviewSpec::diff_stream("diffuse", vec![], None),
        DEFAULT_EXPAND_LINES,
        DiffuseTheme::dark(),
        false,
        false,
        false,
        None,
        None,
        None,
    )
    .expect("session exits cleanly");
    assert_eq!(
        late.themes,
        vec![
            DiffuseTheme::dark(),  // Frame 0 fallback
            DiffuseTheme::light(), // Late idle BackgroundMode(Light)
            DiffuseTheme::dark(),  // Mid-drain BackgroundMode(Dark)
            DiffuseTheme::light(), // Manual ToggleTheme ('T'); later Dark ignored
        ]
    );
}
