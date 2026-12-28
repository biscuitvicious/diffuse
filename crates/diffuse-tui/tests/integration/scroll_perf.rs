//! Stress test for TUI scroll responsiveness on a very large diff.
//!
//! Ignored by default because it generates and processes 5 000 000 lines.
//!
//! The diff is built directly as a fake [`PipelineOutput`] in memory, bypassing
//! the engine pipeline entirely, so the test measures TUI scroll cost only.

use std::{
    cell::{Cell, RefCell},
    io,
    path::PathBuf,
    time::{Duration, Instant},
};

use diffuse_tui::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
use diffuse_tui::{
    AppState, PollOutcome, Session,
    core::{
        DEFAULT_EXPAND_LINES, FileStatus, ReviewSpec,
        counts::FileCounts,
        merge::RunKind,
        parse::RowKind,
        wire::{OutputFile, OutputHunk, OutputRow, OutputRun, PipelineOutput},
    },
    render::{DiffuseTheme, theme::TerminalMode},
    run_session,
};
use ratatui::{Terminal, backend::TestBackend};

const WIDTH: u16 = 200;
const HEIGHT: u16 = 120;
const TOTAL_LINES: usize = 5_000_000;
const KEY_REPEAT: Duration = Duration::from_millis(30);
const SCROLL_DURATION: Duration = Duration::from_secs(2);

fn next_rand(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *state
}

fn random_line(state: &mut u64) -> String {
    let len = (next_rand(state) % 101) as usize;
    (0..len)
        .map(|_| {
            let c = 32 + (next_rand(state) % 95) as u8;
            c as char
        })
        .collect()
}

fn random_name(state: &mut u64) -> String {
    let len = 8 + (next_rand(state) % 5) as usize;
    (0..len)
        .map(|_| {
            let c = b'a' + (next_rand(state) % 26) as u8;
            c as char
        })
        .collect()
}

fn fake_output() -> PipelineOutput {
    let mut rng: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut files = Vec::new();
    let mut total = 0usize;
    let mut file_idx = 0usize;
    while total < TOTAL_LINES {
        let remaining = TOTAL_LINES - total;
        let max_lines = remaining.min(10_000);
        let n = 1 + (next_rand(&mut rng) as usize % max_lines);

        let mut rows = Vec::with_capacity(n);
        for i in 0..n {
            let line = random_line(&mut rng);
            rows.push(OutputRow {
                kind: RowKind::Add,
                mov_side: None,
                new_line: Some((i + 1) as u32),
                old_line: None,
                runs: vec![OutputRun::new(RunKind::Add, line)],
                wholesale: false,
                group: None,
            });
        }
        let hunk = OutputHunk {
            old_start: 0,
            old_count: 0,
            new_start: 1,
            new_count: n as u32,
            rows,
        };
        let filename = format!("{}{}.txt", random_name(&mut rng), file_idx);
        let file = OutputFile {
            path: PathBuf::from(filename),
            status: FileStatus::Added,
            new_line_count: n,
            old_line_count: 0,
            counts: FileCounts {
                adds: n,
                ..Default::default()
            },
            hunks: vec![hunk],
            ..Default::default()
        };
        files.push(file);
        total += n;
        file_idx += 1;
    }
    PipelineOutput {
        files,
        branch: String::new(),
        untracked_skipped: Vec::new(),
    }
}

struct ScrollSession {
    terminal: RefCell<Terminal<TestBackend>>,
    width: Cell<u16>,
    height: Cell<u16>,
    last_key_press: Cell<Option<Instant>>,
    latencies: RefCell<Vec<Duration>>,
    prev_screen: RefCell<Option<String>>,
    done: Cell<bool>,
    drawn: Cell<usize>,
    started: Cell<Option<Instant>>,
    next_key: Cell<Option<Instant>>,
}

impl ScrollSession {
    fn new() -> Self {
        let backend = TestBackend::new(WIDTH, HEIGHT);
        Self {
            terminal: RefCell::new(Terminal::new(backend).expect("terminal")),
            width: Cell::new(WIDTH),
            height: Cell::new(HEIGHT),
            last_key_press: Cell::new(None),
            latencies: RefCell::new(Vec::new()),
            prev_screen: RefCell::new(None),
            done: Cell::new(false),
            drawn: Cell::new(0),
            started: Cell::new(None),
            next_key: Cell::new(None),
        }
    }

    fn screen_text(&self) -> String {
        let term = self.terminal.borrow();
        let buffer = term.backend().buffer();
        let (w, h) = (self.width.get(), self.height.get());
        let mut text = String::with_capacity((w as usize + 1) * h as usize);
        for y in 0..h {
            for x in 0..w {
                text.push_str(buffer[(x, y)].symbol());
            }
            text.push('\n');
        }
        text
    }
}

impl Session for ScrollSession {
    fn initial_background_mode(&self) -> Option<TerminalMode> {
        None
    }

    fn poll_outcome(&self, timeout: Duration) -> PollOutcome {
        if self.done.get() {
            return PollOutcome::Disconnected;
        }
        let now = Instant::now();
        if self.started.get().is_none() {
            self.started.set(Some(now));
        }
        if let Some(start) = self.started.get()
            && now.duration_since(start) >= SCROLL_DURATION
        {
            self.done.set(true);
            return PollOutcome::Disconnected;
        }

        // Determine when the next key is due.
        let next = self.next_key.get().unwrap_or(now);
        if now >= next {
            // Key is ready now.
            self.next_key.set(Some(now + KEY_REPEAT));
            self.last_key_press.set(Some(Instant::now()));
            return PollOutcome::Event(Event::Key(KeyEvent {
                code: KeyCode::PageDown,
                modifiers: KeyModifiers::NONE,
                kind: KeyEventKind::Press,
                state: KeyEventState::NONE,
            }));
        }

        let wait = next.duration_since(now);
        if timeout >= wait {
            std::thread::sleep(wait);
            let now2 = Instant::now();
            if let Some(start) = self.started.get()
                && now2.duration_since(start) >= SCROLL_DURATION
            {
                self.done.set(true);
                return PollOutcome::Disconnected;
            }
            self.next_key.set(Some(now2 + KEY_REPEAT));
            self.last_key_press.set(Some(Instant::now()));
            PollOutcome::Event(Event::Key(KeyEvent {
                code: KeyCode::PageDown,
                modifiers: KeyModifiers::NONE,
                kind: KeyEventKind::Press,
                state: KeyEventState::NONE,
            }))
        } else {
            std::thread::sleep(timeout);
            PollOutcome::Idle
        }
    }

    fn size(&self) -> (u16, u16) {
        (self.width.get(), self.height.get())
    }

    fn draw_frame(&mut self, state: &mut AppState) -> io::Result<()> {
        self.terminal
            .borrow_mut()
            .draw(|frame| state.render_ratatui_frame(frame))
            .map_err(io::Error::other)?;
        self.drawn.set(self.drawn.get() + 1);
        let screen = self.screen_text();
        if let Some(press) = self.last_key_press.take() {
            self.latencies.borrow_mut().push(press.elapsed());
        }
        *self.prev_screen.borrow_mut() = Some(screen);
        Ok(())
    }

    fn suspend(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn resume(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
#[ignore = "stress test: 500k lines, run with --ignored"]
fn scroll_huge_diff_to_bottom() {
    let started = Instant::now();
    let output = fake_output();
    eprintln!(
        "output built in {:?} ({} files)",
        started.elapsed(),
        output.files.len()
    );

    let mut session = ScrollSession::new();
    let target = ReviewSpec::diff_stream("diffuse", vec![], None);

    run_session(
        &mut session,
        output,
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
    .expect("session completes");

    let lats = session.latencies.borrow();
    let mut sorted: Vec<Duration> = lats.clone();
    sorted.sort();
    let count = sorted.len();
    let mean = if count == 0 {
        Duration::ZERO
    } else {
        sorted.iter().sum::<Duration>() / count as u32
    };
    let p50 = sorted.get(count / 2).copied().unwrap_or(Duration::ZERO);
    let p95 = sorted
        .get((count as f64 * 0.95) as usize)
        .copied()
        .unwrap_or(Duration::ZERO);
    let max = sorted.last().copied().unwrap_or(Duration::ZERO);
    let min = sorted.first().copied().unwrap_or(Duration::ZERO);

    eprintln!(
        "scroll perf: pages={count} drawn={} total={:?} min={:?} p50={:?} p95={:?} max={:?} mean={:?}",
        session.drawn.get(),
        started.elapsed(),
        min,
        p50,
        p95,
        max,
        mean
    );

    assert!(count > 0, "must scroll at least one page");
}
