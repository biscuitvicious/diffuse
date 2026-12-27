//! Terminal Session RAII wrapper, zero-copy Ratatui `Backend` facade
//! (`Crossterm` / `Termina`), raw-mode lifecycle, and per-frame telemetry.

mod scroll_region;
mod termina_input;

use std::{
    cell::{Cell as StdCell, RefCell},
    collections::VecDeque,
    io::{self, BufWriter, IsTerminal, Stdout, Write, stdout},
    ops::Range,
    panic,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use crossterm::{
    cursor,
    event::{
        self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        Event, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
    },
    execute, queue,
    terminal::{
        BeginSynchronizedUpdate, EndSynchronizedUpdate, EnterAlternateScreen, LeaveAlternateScreen,
        disable_raw_mode, enable_raw_mode, size as terminal_size,
    },
};
use diffuse_render::theme::{OSC11_QUERY, TerminalMode, query_terminal_mode_osc11_in_raw_mode};
use ratatui::{
    Frame, Terminal,
    backend::{Backend, ClearType, CrosstermBackend, TerminaBackend, WindowSize},
    buffer::{Buffer, Cell},
    layout::{Position, Rect, Size},
    termina::{
        self, EventReader, PlatformHandle, PlatformTerminal, Terminal as TerminaTerminal,
        escape::csi::{
            Csi, DecPrivateMode, DecPrivateModeCode, Keyboard, KittyKeyboardFlags, Mode,
        },
    },
};

use self::{
    scroll_region::{
        RowFingerprints, apply_scroll_to_buffer, plan_scroll_region_with_fingerprints,
        scroll_region_enabled_from_env, write_scroll_region,
    },
    termina_input::{convert_termina_event, extract_termina_osc11_mode},
};

/// Buffer capacity for batched terminal frame output (large enough to hold a
/// full `220×60` ANSI repaint in a single `write(2)` syscall).
const TERMINAL_BUF_CAPACITY: usize = 64 * 1024;

/// Maximum pre-first-frame wait for an OSC 11 reply on the `termina` backend.
/// Replies arriving later over high-latency links (SSH/VPN) are delivered
/// asynchronously via [`PollOutcome::BackgroundMode`] without ever blocking
/// startup or leaving raw mode.
const TUI_TERMINA_OSC11_INITIAL_TIMEOUT: Duration = Duration::from_millis(30);

/// Maximum in-raw-mode wait for an OSC 11 reply on the `crossterm` backend.
/// Local terminals answer in ~1 ms; 120 ms covers typical SSH/VPN round-trip
/// times so late replies neither echo on the main screen nor leak into
/// `crossterm`'s input parser (which lacks OSC support).
const TUI_CROSSTERM_OSC11_TIMEOUT: Duration = Duration::from_millis(120);

/// Active terminal communication backend selected via `DIFFUSE_BACKEND`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendKind {
    /// Crossterm fallback backend (`crossterm` + `CrosstermBackend`).
    Crossterm,
    /// Default Termina backend (`termina` + `TerminaBackend`).
    Termina,
}

impl BackendKind {
    /// Parse a backend selector value (case-insensitive), falling back to
    /// [`Self::Termina`] when unset or unrecognized.
    #[must_use]
    pub fn parse(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some(v) if v.eq_ignore_ascii_case("crossterm") => Self::Crossterm,
            _ => Self::Termina,
        }
    }

    /// Resolve the active backend from `DIFFUSE_BACKEND`.
    #[must_use]
    pub fn from_env() -> Self {
        Self::parse(std::env::var("DIFFUSE_BACKEND").ok().as_deref())
    }

    /// Short canonical identifier used in telemetry logs.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Crossterm => "crossterm",
            Self::Termina => "termina",
        }
    }
}

/// Zero-overhead `io::Write` adapter counting bytes emitted per frame so
/// tracing diagnostics can report exact wire volume without changing buffering.
pub(crate) struct CountingWriter<W> {
    inner: W,
    bytes: Arc<AtomicUsize>,
}

impl<W> CountingWriter<W> {
    fn new(inner: W, bytes: Arc<AtomicUsize>) -> Self {
        Self { inner, bytes }
    }
}

impl<W: Write> Write for CountingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.bytes.fetch_add(n, Ordering::Relaxed);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Buffered, byte-counting [`termina::Terminal`] wrapper shared with
/// [`TerminalGuard`] so `TerminaBackend` flushes each frame in one write while
/// `suspend()`/`resume()` can toggle raw/cooked mode directly on the terminal.
pub(crate) struct CountingTerminaTerminal<T> {
    inner: Rc<RefCell<T>>,
    buf: Vec<u8>,
    bytes: Arc<AtomicUsize>,
}

impl<T> CountingTerminaTerminal<T> {
    fn new(inner: Rc<RefCell<T>>, bytes: Arc<AtomicUsize>) -> Self {
        Self {
            inner,
            buf: Vec::with_capacity(TERMINAL_BUF_CAPACITY),
            bytes,
        }
    }
}

impl<T: Write> Write for CountingTerminaTerminal<T> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(buf);
        self.bytes.fetch_add(buf.len(), Ordering::Relaxed);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut inner = self.inner.borrow_mut();
        if !self.buf.is_empty() {
            let res = inner.write_all(&self.buf);
            self.buf.clear();
            res?;
        }
        inner.flush()
    }
}

impl<T: TerminaTerminal> TerminaTerminal for CountingTerminaTerminal<T> {
    fn enter_raw_mode(&mut self) -> io::Result<()> {
        self.inner.borrow_mut().enter_raw_mode()
    }

    fn enter_cooked_mode(&mut self) -> io::Result<()> {
        self.inner.borrow_mut().enter_cooked_mode()
    }

    fn get_dimensions(&self) -> io::Result<termina::WindowSize> {
        self.inner.borrow().get_dimensions()
    }

    fn event_reader(&self) -> EventReader {
        self.inner.borrow().event_reader()
    }

    fn poll<F: Fn(&termina::Event) -> bool>(
        &self,
        filter: F,
        timeout: Option<Duration>,
    ) -> io::Result<bool> {
        self.inner.borrow().poll(filter, timeout)
    }

    fn read<F: Fn(&termina::Event) -> bool>(&self, filter: F) -> io::Result<termina::Event> {
        self.inner.borrow().read(filter)
    }

    fn set_panic_hook(&mut self, f: impl Fn(&mut PlatformHandle) + Send + Sync + 'static) {
        self.inner.borrow_mut().set_panic_hook(f);
    }
}

/// Zero-copy Ratatui [`Backend`] facade dispatching statically to either
/// [`CrosstermBackend`] or [`TerminaBackend`].
pub(crate) enum TerminalBackend {
    Crossterm(CrosstermBackend<CountingWriter<BufWriter<Stdout>>>),
    Termina(TerminaBackend<CountingTerminaTerminal<PlatformTerminal>>),
}

impl TerminalBackend {
    fn kind(&self) -> BackendKind {
        match self {
            Self::Crossterm(_) => BackendKind::Crossterm,
            Self::Termina(_) => BackendKind::Termina,
        }
    }

    fn begin_sync_update(&mut self) -> io::Result<()> {
        match self {
            Self::Crossterm(b) => {
                let _ = queue!(b, BeginSynchronizedUpdate);
                Ok(())
            }
            Self::Termina(b) => write!(
                b,
                "{}",
                Csi::Mode(Mode::SetDecPrivateMode(DecPrivateMode::Code(
                    DecPrivateModeCode::SynchronizedOutput
                )))
            ),
        }
    }

    fn end_sync_update(&mut self) -> io::Result<()> {
        match self {
            Self::Crossterm(b) => {
                let _ = queue!(b, EndSynchronizedUpdate);
                Ok(())
            }
            Self::Termina(b) => write!(
                b,
                "{}",
                Csi::Mode(Mode::ResetDecPrivateMode(DecPrivateMode::Code(
                    DecPrivateModeCode::SynchronizedOutput
                )))
            ),
        }
    }
}

impl Write for TerminalBackend {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Crossterm(b) => b.write(buf),
            Self::Termina(b) => b.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Crossterm(b) => Write::flush(b),
            Self::Termina(b) => Write::flush(b),
        }
    }
}

impl Backend for TerminalBackend {
    type Error = io::Error;

    fn draw<'a, I>(&mut self, content: I) -> io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        match self {
            Self::Crossterm(b) => b.draw(content),
            Self::Termina(b) => b.draw(content),
        }
    }

    fn append_lines(&mut self, n: u16) -> io::Result<()> {
        match self {
            Self::Crossterm(b) => b.append_lines(n),
            Self::Termina(b) => b.append_lines(n),
        }
    }

    fn hide_cursor(&mut self) -> io::Result<()> {
        match self {
            Self::Crossterm(b) => b.hide_cursor(),
            Self::Termina(b) => b.hide_cursor(),
        }
    }

    fn show_cursor(&mut self) -> io::Result<()> {
        match self {
            Self::Crossterm(b) => b.show_cursor(),
            Self::Termina(b) => b.show_cursor(),
        }
    }

    fn get_cursor_position(&mut self) -> io::Result<Position> {
        match self {
            Self::Crossterm(b) => b.get_cursor_position(),
            Self::Termina(b) => b.get_cursor_position(),
        }
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
        match self {
            Self::Crossterm(b) => b.set_cursor_position(position),
            Self::Termina(b) => b.set_cursor_position(position),
        }
    }

    fn clear(&mut self) -> io::Result<()> {
        match self {
            Self::Crossterm(b) => b.clear(),
            Self::Termina(b) => b.clear(),
        }
    }

    fn clear_region(&mut self, clear_type: ClearType) -> io::Result<()> {
        match self {
            Self::Crossterm(b) => b.clear_region(clear_type),
            Self::Termina(b) => b.clear_region(clear_type),
        }
    }

    fn size(&self) -> io::Result<Size> {
        match self {
            Self::Crossterm(b) => b.size(),
            Self::Termina(b) => b.size(),
        }
    }

    fn window_size(&mut self) -> io::Result<WindowSize> {
        match self {
            Self::Crossterm(b) => b.window_size(),
            Self::Termina(b) => b.window_size(),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Crossterm(b) => Backend::flush(b),
            Self::Termina(b) => Backend::flush(b),
        }
    }

    fn scroll_region_up(&mut self, region: Range<u16>, line_count: u16) -> io::Result<()> {
        match self {
            Self::Crossterm(b) => b.scroll_region_up(region, line_count),
            Self::Termina(b) => b.scroll_region_up(region, line_count),
        }
    }

    fn scroll_region_down(&mut self, region: Range<u16>, line_count: u16) -> io::Result<()> {
        match self {
            Self::Crossterm(b) => b.scroll_region_down(region, line_count),
            Self::Termina(b) => b.scroll_region_down(region, line_count),
        }
    }
}

/// Write `termina` mode-enable escape sequences (alternate screen, button-event
/// SGR mouse tracking without noisy hover reports, bracketed paste, hidden
/// cursor, and Kitty keyboard disambiguation).
fn write_termina_enter_modes<W: Write>(out: &mut W) -> io::Result<()> {
    let set = |code| Csi::Mode(Mode::SetDecPrivateMode(DecPrivateMode::Code(code)));
    let reset = |code| Csi::Mode(Mode::ResetDecPrivateMode(DecPrivateMode::Code(code)));
    let kitty = Csi::Keyboard(Keyboard::PushFlags(
        KittyKeyboardFlags::DISAMBIGUATE_ESCAPE_CODES | KittyKeyboardFlags::REPORT_ALTERNATE_KEYS,
    ));
    write!(
        out,
        "{kitty}{}{}{}{}{}{}{}",
        set(DecPrivateModeCode::ClearAndEnableAlternateScreen),
        set(DecPrivateModeCode::MouseTracking),
        set(DecPrivateModeCode::ButtonEventMouse),
        set(DecPrivateModeCode::AnyEventMouse),
        set(DecPrivateModeCode::SGRMouse),
        set(DecPrivateModeCode::BracketedPaste),
        reset(DecPrivateModeCode::ShowCursor),
    )?;
    out.flush()
}

/// Write `termina` mode-restore escape sequences cleanly returning the terminal
/// to cooked shell state.
fn write_termina_leave_modes<W: Write>(out: &mut W) -> io::Result<()> {
    let set = |code| Csi::Mode(Mode::SetDecPrivateMode(DecPrivateMode::Code(code)));
    let reset = |code| Csi::Mode(Mode::ResetDecPrivateMode(DecPrivateMode::Code(code)));
    let pop_kitty = Csi::Keyboard(Keyboard::PopFlags(1));
    write!(
        out,
        "{}{}{}{}{}{}{}{}{pop_kitty}",
        reset(DecPrivateModeCode::SynchronizedOutput),
        reset(DecPrivateModeCode::BracketedPaste),
        reset(DecPrivateModeCode::SGRMouse),
        reset(DecPrivateModeCode::AnyEventMouse),
        reset(DecPrivateModeCode::ButtonEventMouse),
        reset(DecPrivateModeCode::MouseTracking),
        reset(DecPrivateModeCode::ClearAndEnableAlternateScreen),
        set(DecPrivateModeCode::ShowCursor),
    )?;
    out.flush()
}

enum TerminalInput {
    Crossterm,
    Termina {
        reader: EventReader,
        terminal: Rc<RefCell<PlatformTerminal>>,
    },
}

/// In-memory no-op Ratatui [`Backend`] used to stage rendered frames and
/// capture widget cursor requests before running `DECSTBM` scroll-region
/// planning and flushing the diff to [`TerminalBackend`].
struct CaptureBackend {
    size: Size,
    cursor_pos: Option<Position>,
    cursor_visible: bool,
}

impl CaptureBackend {
    fn new(size: Size) -> Self {
        Self {
            size,
            cursor_pos: None,
            cursor_visible: false,
        }
    }

    fn reset_cursor_capture(&mut self) {
        self.cursor_pos = None;
        self.cursor_visible = false;
    }
}

impl Backend for CaptureBackend {
    type Error = io::Error;

    fn draw<'a, I>(&mut self, _content: I) -> io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        Ok(())
    }

    fn hide_cursor(&mut self) -> io::Result<()> {
        self.cursor_visible = false;
        Ok(())
    }

    fn show_cursor(&mut self) -> io::Result<()> {
        self.cursor_visible = true;
        Ok(())
    }

    fn get_cursor_position(&mut self) -> io::Result<Position> {
        Ok(self.cursor_pos.unwrap_or(Position::ORIGIN))
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
        self.cursor_pos = Some(position.into());
        Ok(())
    }

    fn clear(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn clear_region(&mut self, _clear_type: ClearType) -> io::Result<()> {
        Ok(())
    }

    fn size(&self) -> io::Result<Size> {
        Ok(self.size)
    }

    fn window_size(&mut self) -> io::Result<WindowSize> {
        Ok(WindowSize {
            columns_rows: self.size,
            pixels: Size::ZERO,
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn scroll_region_up(&mut self, _region: Range<u16>, _line_count: u16) -> io::Result<()> {
        Ok(())
    }

    fn scroll_region_down(&mut self, _region: Range<u16>, _line_count: u16) -> io::Result<()> {
        Ok(())
    }
}

/// RAII Guard that manages terminal raw mode, alternate screen buffer, and
/// mouse capture using Ratatui over the selected [`TerminalBackend`].
pub struct TerminalGuard {
    backend: TerminalBackend,
    stage: Terminal<CaptureBackend>,
    screen_buf: Option<Buffer>,
    screen_fp: Option<RowFingerprints>,
    scroll_region_enabled: bool,
    cursor_visible: bool,
    input: TerminalInput,
    frame_bytes: Arc<AtomicUsize>,
    initial_bg_mode: Option<TerminalMode>,
    awaiting_osc11: StdCell<bool>,
    pending_events: RefCell<VecDeque<Event>>,
    active: bool,
}

static PANIC_HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);

/// Install a process-wide panic hook that restores the terminal (leaving
/// alternate screen, disabling raw mode, and showing cursor) before printing
/// the panic information and aborting the process.
pub fn install_panic_hook() {
    if PANIC_HOOK_INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    let default_hook = panic::take_hook();
    panic::set_hook(Box::new(move |panic_info| {
        // Reset terminal immediately before printing panic info
        let mut stdout = stdout();
        let _ = execute!(
            stdout,
            EndSynchronizedUpdate,
            PopKeyboardEnhancementFlags,
            LeaveAlternateScreen,
            DisableMouseCapture,
            DisableBracketedPaste,
            cursor::Show
        );
        let _ = disable_raw_mode();
        let _ = stdout.flush();

        eprintln!("\r\n========================================================");
        eprintln!("diffuse encountered an unexpected fatal error / panic:");
        eprintln!("========================================================");
        default_hook(panic_info);
        eprintln!("========================================================\r\n");

        // Force immediate exit of the entire process so background worker/rayon
        // panics abort the process cleanly instead of leaving the TUI running.
        std::process::exit(101);
    }));
}

/// The shortest poll timeout whose early return is diagnostic: below it, an
/// empty return is normal and carries no signal.
const EARLY_RETURN_GRACE: Duration = Duration::from_millis(10);

/// Result of polling the terminal for input.
#[derive(Debug)]
pub enum PollOutcome {
    /// A terminal event is ready.
    Event(Event),
    /// Asynchronous OSC 11 background luminance reply received during the
    /// session.
    BackgroundMode(TerminalMode),
    /// The poll waited out its timeout with no event; the terminal is healthy.
    Idle,
    /// The terminal can no longer deliver input, so the session must end.
    Disconnected,
}

/// Classify a terminal poll.
///
/// A healthy event source blocks for the full timeout when no input arrives,
/// so an `Ok(None)` that returns almost immediately means the source behind
/// stdin is gone: the controlling terminal was closed, or a multiplexer pane
/// hung up. Reporting that as [`PollOutcome::Idle`] would spin the render loop
/// at full CPU forever, because a hung-up descriptor never blocks and never
/// surfaces an error.
#[must_use]
pub fn classify_poll(
    requested: Duration,
    elapsed: Duration,
    result: io::Result<Option<Event>>,
) -> PollOutcome {
    match result {
        Ok(Some(event)) => PollOutcome::Event(event),
        Ok(None) => {
            if requested >= EARLY_RETURN_GRACE && elapsed * 2 < requested {
                PollOutcome::Disconnected
            } else {
                PollOutcome::Idle
            }
        }
        // A signal interrupted the wait; the terminal is still usable.
        Err(err) if err.kind() == io::ErrorKind::Interrupted => PollOutcome::Idle,
        Err(_) => PollOutcome::Disconnected,
    }
}

/// Clear the terminal without querying cursor position (avoiding 2 s stalls
/// on terminals that never answer DSR) so the next draw paints a fresh grid.
fn clear_backend_for_repaint(backend: &mut TerminalBackend) -> io::Result<()> {
    backend.clear_region(ClearType::All)?;
    Backend::flush(backend)
}

impl TerminalGuard {
    /// Enter raw mode, alternate screen buffer, and enable mouse capture using
    /// the backend selected by `DIFFUSE_BACKEND` (`termina` by default, or
    /// `crossterm`).
    pub fn enter() -> io::Result<Self> {
        Self::enter_with_osc11_probe(false)
    }

    /// Enter raw mode using the configured backend, optionally probing the
    /// terminal's background luminance via OSC 11 while raw mode is active.
    pub fn enter_with_osc11_probe(probe_osc11: bool) -> io::Result<Self> {
        Self::enter_with_backend(BackendKind::from_env(), probe_osc11)
    }

    /// Enter raw mode and initialize the specified [`BackendKind`].
    pub fn enter_with_backend(kind: BackendKind, probe_osc11: bool) -> io::Result<Self> {
        install_panic_hook();
        tracing::info!(
            backend = kind.as_str(),
            probe_osc11,
            "entering TUI terminal backend"
        );
        match kind {
            BackendKind::Crossterm => Self::enter_crossterm(probe_osc11),
            BackendKind::Termina => Self::enter_termina(probe_osc11),
        }
    }

    fn enter_crossterm(probe_osc11: bool) -> io::Result<Self> {
        let mut stdout = stdout();
        enable_raw_mode()?;
        // Announce the flags without asking first: a terminal that does not
        // implement the kitty keyboard protocol ignores the sequence, while
        // querying support blocks startup for seconds when a terminal does
        // not answer the query.
        let _ = execute!(
            stdout,
            PushKeyboardEnhancementFlags(
                KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
                    | KeyboardEnhancementFlags::REPORT_ALTERNATE_KEYS
            )
        );
        execute!(
            stdout,
            EnterAlternateScreen,
            EnableMouseCapture,
            EnableBracketedPaste,
            cursor::Hide
        )?;
        stdout.flush()?;
        let initial_bg_mode = if probe_osc11 {
            query_terminal_mode_osc11_in_raw_mode(TUI_CROSSTERM_OSC11_TIMEOUT)
        } else {
            None
        };
        let frame_bytes = Arc::new(AtomicUsize::new(0));
        let mut backend = TerminalBackend::Crossterm(CrosstermBackend::new(CountingWriter::new(
            BufWriter::with_capacity(TERMINAL_BUF_CAPACITY, stdout),
            Arc::clone(&frame_bytes),
        )));
        clear_backend_for_repaint(&mut backend)?;
        let size = backend.size().unwrap_or(Size::new(80, 24));
        let stage = Terminal::new(CaptureBackend::new(size))?;
        Ok(Self {
            backend,
            stage,
            screen_buf: None,
            screen_fp: None,
            scroll_region_enabled: scroll_region_enabled_from_env(),
            cursor_visible: false,
            input: TerminalInput::Crossterm,
            frame_bytes,
            initial_bg_mode,
            awaiting_osc11: StdCell::new(false),
            pending_events: RefCell::new(VecDeque::new()),
            active: true,
        })
    }

    fn enter_termina(probe_osc11: bool) -> io::Result<Self> {
        let mut raw_term = PlatformTerminal::new()?;
        raw_term.set_panic_hook(|out| {
            let _ = write_termina_leave_modes(out);
        });
        raw_term.enter_raw_mode()?;
        write_termina_enter_modes(&mut raw_term)?;
        let reader = raw_term.event_reader();

        let mut initial_bg_mode = None;
        let mut awaiting_osc11 = false;
        let mut pending_events = VecDeque::new();
        if probe_osc11 && io::stdin().is_terminal() && io::stdout().is_terminal() {
            raw_term.write_all(OSC11_QUERY)?;
            raw_term.flush()?;
            awaiting_osc11 = true;
            let deadline = Instant::now() + TUI_TERMINA_OSC11_INITIAL_TIMEOUT;
            while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
                if remaining.is_zero() || !reader.poll(Some(remaining), |_| true)? {
                    break;
                }
                let raw = reader.read(|_| true)?;
                if let Some(mode) = extract_termina_osc11_mode(&raw) {
                    initial_bg_mode = Some(mode);
                    awaiting_osc11 = false;
                    break;
                }
                if let Some(ev) = convert_termina_event(raw) {
                    pending_events.push_back(ev);
                }
            }
        }

        let shared = Rc::new(RefCell::new(raw_term));
        let frame_bytes = Arc::new(AtomicUsize::new(0));
        let mut backend = TerminalBackend::Termina(TerminaBackend::new(
            CountingTerminaTerminal::new(Rc::clone(&shared), Arc::clone(&frame_bytes)),
        ));
        clear_backend_for_repaint(&mut backend)?;
        let size = backend.size().unwrap_or(Size::new(80, 24));
        let stage = Terminal::new(CaptureBackend::new(size))?;
        Ok(Self {
            backend,
            stage,
            screen_buf: None,
            screen_fp: None,
            scroll_region_enabled: scroll_region_enabled_from_env(),
            cursor_visible: false,
            input: TerminalInput::Termina {
                reader,
                terminal: shared,
            },
            frame_bytes,
            initial_bg_mode,
            awaiting_osc11: StdCell::new(awaiting_osc11),
            pending_events: RefCell::new(pending_events),
            active: true,
        })
    }

    /// Background luminance mode resolved synchronously during startup, if any.
    #[must_use]
    pub fn initial_background_mode(&self) -> Option<TerminalMode> {
        self.initial_bg_mode
    }

    /// Active backend kind (`Crossterm` or `Termina`).
    #[must_use]
    pub fn backend_kind(&self) -> BackendKind {
        self.backend.kind()
    }

    /// Optimal drain-loop poll timeout for the active backend.
    ///
    /// - `Termina`: `Duration::ZERO` (checks buffered parsed events and
    ///   performs a non-blocking `poll(0)` immediately).
    /// - `Crossterm`: `Duration::from_millis(1)` to work around `crossterm
    ///   0.29.0`'s `tty.rs:126` bug where `poll(Duration::ZERO)` skips
    ///   already-buffered events under `use-dev-tty`.
    #[must_use]
    pub fn drain_poll_timeout(&self) -> Duration {
        match self.backend_kind() {
            BackendKind::Termina => Duration::ZERO,
            BackendKind::Crossterm => Duration::from_millis(1),
        }
    }

    /// Suspend terminal raw mode and alternate screen (e.g. to run an external
    /// editor).
    pub fn suspend(&mut self) -> io::Result<()> {
        if self.active {
            match &mut self.backend {
                TerminalBackend::Crossterm(b) => {
                    let _ = execute!(b, PopKeyboardEnhancementFlags);
                    execute!(
                        b,
                        LeaveAlternateScreen,
                        DisableMouseCapture,
                        DisableBracketedPaste,
                        cursor::Show
                    )?;
                    disable_raw_mode()?;
                    Write::flush(b)?;
                }
                TerminalBackend::Termina(b) => {
                    write_termina_leave_modes(b)?;
                    if let TerminalInput::Termina { terminal, .. } = &self.input {
                        terminal.borrow_mut().enter_cooked_mode()?;
                    }
                }
            }
            self.active = false;
        }
        Ok(())
    }

    /// Resume terminal raw mode and alternate screen after suspension.
    pub fn resume(&mut self) -> io::Result<()> {
        if !self.active {
            match &mut self.backend {
                TerminalBackend::Crossterm(b) => {
                    enable_raw_mode()?;
                    let _ = execute!(
                        b,
                        PushKeyboardEnhancementFlags(
                            KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
                                | KeyboardEnhancementFlags::REPORT_ALTERNATE_KEYS
                        )
                    );
                    execute!(
                        b,
                        EnterAlternateScreen,
                        EnableMouseCapture,
                        EnableBracketedPaste,
                        cursor::Hide
                    )?;
                    Write::flush(b)?;
                }
                TerminalBackend::Termina(b) => {
                    if let TerminalInput::Termina { terminal, .. } = &self.input {
                        terminal.borrow_mut().enter_raw_mode()?;
                    }
                    write_termina_enter_modes(b)?;
                }
            }
            clear_backend_for_repaint(&mut self.backend)?;
            self.screen_buf = None;
            self.screen_fp = None;
            self.cursor_visible = false;
            self.active = true;
        }
        Ok(())
    }

    /// Query the current terminal dimensions (columns, rows).
    pub fn size(&self) -> (u16, u16) {
        self.backend
            .size()
            .map(|s| (s.width, s.height))
            .unwrap_or_else(|_| terminal_size().unwrap_or((80, 24)))
    }

    /// Poll for a terminal event, measuring how long the wait took so that a
    /// dead event source is reported as [`PollOutcome::Disconnected`].
    pub fn poll_outcome(&self, timeout: Duration) -> PollOutcome {
        if let Some(ev) = self.pending_events.borrow_mut().pop_front() {
            return PollOutcome::Event(ev);
        }
        let started = Instant::now();
        match &self.input {
            TerminalInput::Crossterm => {
                let result = match event::poll(timeout) {
                    Ok(true) => event::read().map(Some),
                    Ok(false) => Ok(None),
                    Err(err) => Err(err),
                };
                classify_poll(timeout, started.elapsed(), result)
            }
            TerminalInput::Termina { reader, .. } => {
                match poll_termina_event(reader, timeout, started, &self.awaiting_osc11) {
                    Ok(TerminaPoll::BackgroundMode(mode)) => PollOutcome::BackgroundMode(mode),
                    Ok(TerminaPoll::Event(ev)) => PollOutcome::Event(ev),
                    Ok(TerminaPoll::None) => classify_poll(timeout, started.elapsed(), Ok(None)),
                    Err(err) => classify_poll(timeout, started.elapsed(), Err(err)),
                }
            }
        }
    }

    /// Draw a frame using Ratatui inside a `DECSET 2026` synchronized update
    /// block over the buffered backend, applying `DECSTBM` scroll-region
    /// shifting when enabled and beneficial.
    pub fn draw<F>(&mut self, f: F) -> io::Result<()>
    where
        F: FnOnce(&mut Frame),
    {
        let t0 = Instant::now();
        let size = self.backend.size()?;
        let area = Rect::new(0, 0, size.width, size.height);
        let resized = size != self.stage.backend().size;
        if resized {
            self.stage.backend_mut().size = size;
            self.stage.resize(area)?;
            self.screen_buf = None;
            self.screen_fp = None;
        }

        self.stage.backend_mut().reset_cursor_capture();
        let completed = self.stage.draw(f)?;
        let next_buf = completed.buffer;

        self.frame_bytes.store(0, Ordering::Relaxed);
        let _ = self.backend.begin_sync_update();
        if resized {
            self.backend.clear_region(ClearType::All)?;
        }

        let mut scroll_shift: i32 = 0;
        let next_fp = self
            .scroll_region_enabled
            .then(|| RowFingerprints::compute(next_buf));
        let draw_res = match self.screen_buf.as_mut() {
            Some(prev_buf) if prev_buf.area == next_buf.area => {
                if let (Some(prev_fp), Some(next_fp)) = (self.screen_fp.as_ref(), next_fp.as_ref())
                    && let Some(plan) =
                        plan_scroll_region_with_fingerprints(prev_buf, prev_fp, next_buf, next_fp)
                {
                    write_scroll_region(&mut self.backend, plan)?;
                    apply_scroll_to_buffer(prev_buf, plan);
                    scroll_shift = plan.signed_delta();
                }
                let res = self.backend.draw(prev_buf.diff_iter(next_buf));
                prev_buf.content.clone_from_slice(&next_buf.content);
                self.screen_fp = next_fp;
                res
            }
            _ => {
                let empty = Buffer::empty(next_buf.area);
                let res = self.backend.draw(empty.diff_iter(next_buf));
                self.screen_buf = Some(next_buf.clone());
                self.screen_fp = next_fp;
                res
            }
        };

        let want_cursor_pos = self.stage.backend().cursor_pos;
        let want_cursor_visible = self.stage.backend().cursor_visible;
        if want_cursor_visible && let Some(pos) = want_cursor_pos {
            self.backend.set_cursor_position(pos)?;
            self.backend.show_cursor()?;
            self.cursor_visible = true;
        } else if self.cursor_visible {
            self.backend.hide_cursor()?;
            self.cursor_visible = false;
        }

        let t_draw = Instant::now();
        let _ = self.backend.end_sync_update();
        Backend::flush(&mut self.backend)?;
        let t_flush = Instant::now();
        let bytes = self.frame_bytes.load(Ordering::Relaxed);
        tracing::debug!(
            backend = self.backend_kind().as_str(),
            scroll_region = self.scroll_region_enabled,
            scroll_shift,
            cols = size.width,
            rows = size.height,
            bytes,
            draw_us = (t_draw - t0).as_micros() as u64,
            flush_us = (t_flush - t_draw).as_micros() as u64,
            total_us = (t_flush - t0).as_micros() as u64,
            "tui_frame_emit"
        );
        draw_res
    }

    /// Write raw ANSI bytes directly to the terminal stdout.
    pub fn write_frame(&mut self, frame: &str) -> io::Result<()> {
        execute!(&mut self.backend, cursor::MoveTo(0, 0))?;
        self.backend.write_all(frame.as_bytes())?;
        Write::flush(&mut self.backend)?;
        self.screen_buf = None;
        self.screen_fp = None;
        Ok(())
    }
}

enum TerminaPoll {
    Event(Event),
    BackgroundMode(TerminalMode),
    None,
}

/// Poll `termina`'s [`EventReader`] within `timeout`, surfacing a pending
/// OSC 11 background luminance reply when `awaiting_osc11` is set and
/// discarding other protocol replies (`Csi`/`Osc`/`Dcs`) and key-release
/// events so they never accumulate in the reader's buffer.
fn poll_termina_event(
    reader: &EventReader,
    timeout: Duration,
    started: Instant,
    awaiting_osc11: &StdCell<bool>,
) -> io::Result<TerminaPoll> {
    loop {
        let remaining = timeout.saturating_sub(started.elapsed());
        if !reader.poll(Some(remaining), |_| true)? {
            return Ok(TerminaPoll::None);
        }
        let raw = reader.read(|_| true)?;
        if awaiting_osc11.get()
            && let Some(mode) = extract_termina_osc11_mode(&raw)
        {
            awaiting_osc11.set(false);
            return Ok(TerminaPoll::BackgroundMode(mode));
        }
        if let Some(ev) = convert_termina_event(raw) {
            return Ok(TerminaPoll::Event(ev));
        }
        if !timeout.is_zero() && started.elapsed() >= timeout {
            return Ok(TerminaPoll::None);
        }
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = self.suspend();
    }
}

#[cfg(test)]
mod tests {
    use std::{io, time::Duration};

    use crossterm::event::Event;
    use ratatui::{
        Terminal,
        backend::TestBackend,
        layout::Rect,
        widgets::{Block, Borders, Paragraph},
    };

    use super::*;

    #[test]
    fn test_ratatui_test_backend_draw() {
        let backend = TestBackend::new(40, 10);
        let mut terminal = Terminal::new(backend).unwrap();

        terminal
            .draw(|f| {
                let size = f.area();
                assert_eq!(size, Rect::new(0, 0, 40, 10));
                let p =
                    Paragraph::new("diffuse review").block(Block::default().borders(Borders::ALL));
                f.render_widget(p, size);
            })
            .unwrap();

        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(1, 1)].symbol(), "d");
    }

    #[test]
    fn test_counting_writer_tracks_and_resets_bytes() {
        use std::{
            io::Write,
            sync::{
                Arc,
                atomic::{AtomicUsize, Ordering},
            },
        };
        let counter = Arc::new(AtomicUsize::new(0));
        let mut cw = CountingWriter::new(Vec::new(), Arc::clone(&counter));
        cw.write_all(b"hello ").unwrap();
        cw.write_all(b"world").unwrap();
        cw.flush().unwrap();
        assert_eq!(counter.load(Ordering::Relaxed), 11);
        counter.store(0, Ordering::Relaxed);
        assert_eq!(counter.load(Ordering::Relaxed), 0);
        cw.write_all(b"!").unwrap();
        assert_eq!(counter.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn test_classify_poll_passes_events_through() {
        let outcome = classify_poll(
            Duration::from_millis(100),
            Duration::from_micros(50),
            Ok(Some(Event::Resize(80, 24))),
        );
        assert!(
            matches!(outcome, PollOutcome::Event(Event::Resize(80, 24))),
            "an arriving event is reported verbatim: {outcome:?}"
        );
    }

    #[test]
    fn test_classify_poll_treats_full_timeout_as_idle() {
        let outcome = classify_poll(
            Duration::from_millis(100),
            Duration::from_millis(100),
            Ok(None),
        );
        assert!(
            matches!(outcome, PollOutcome::Idle),
            "a poll that waited out its timeout is a healthy idle tick: {outcome:?}"
        );
    }

    #[test]
    fn test_classify_poll_rejects_early_empty_return() {
        // A hung-up descriptor never blocks: poll reports "no event"
        // immediately instead of waiting out the timeout, which would spin the
        // render loop.
        let outcome = classify_poll(
            Duration::from_millis(100),
            Duration::from_micros(200),
            Ok(None),
        );
        assert!(
            matches!(outcome, PollOutcome::Disconnected),
            "an immediate empty return means the event source is gone: {outcome:?}"
        );
    }

    #[test]
    fn test_classify_poll_ignores_zero_timeout_drain() {
        // The drain loop polls with a zero timeout, where an immediate empty
        // return is the expected result rather than a disconnect signal.
        let outcome = classify_poll(Duration::ZERO, Duration::ZERO, Ok(None));
        assert!(
            matches!(outcome, PollOutcome::Idle),
            "a zero-timeout drain is never a disconnect: {outcome:?}"
        );
    }

    #[test]
    fn test_classify_poll_maps_error_to_disconnect() {
        let outcome = classify_poll(
            Duration::from_millis(100),
            Duration::from_millis(1),
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "pty gone")),
        );
        assert!(
            matches!(outcome, PollOutcome::Disconnected),
            "an I/O error ends the session instead of being ignored: {outcome:?}"
        );
    }

    #[test]
    fn test_classify_poll_retries_on_interrupt() {
        let outcome = classify_poll(
            Duration::from_millis(100),
            Duration::from_millis(1),
            Err(io::Error::new(io::ErrorKind::Interrupted, "sigwinch")),
        );
        assert!(
            matches!(outcome, PollOutcome::Idle),
            "an interrupted wait is not a disconnect: {outcome:?}"
        );
    }

    #[test]
    fn test_backend_kind_parse_and_label() {
        assert_eq!(BackendKind::parse(None), BackendKind::Termina);
        assert_eq!(BackendKind::parse(Some("")), BackendKind::Termina);
        assert_eq!(BackendKind::parse(Some("unknown")), BackendKind::Termina);
        assert_eq!(BackendKind::parse(Some("termina")), BackendKind::Termina);
        assert_eq!(BackendKind::parse(Some(" TERMINA ")), BackendKind::Termina);
        assert_eq!(
            BackendKind::parse(Some("crossterm")),
            BackendKind::Crossterm
        );
        assert_eq!(
            BackendKind::parse(Some(" CROSSTERM ")),
            BackendKind::Crossterm
        );
        assert_eq!(BackendKind::Crossterm.as_str(), "crossterm");
        assert_eq!(BackendKind::Termina.as_str(), "termina");
    }

    #[test]
    fn test_termina_mode_sequences_enable_hover_1003() {
        let mut enter = Vec::new();
        write_termina_enter_modes(&mut enter).unwrap();
        let enter_s = String::from_utf8(enter).unwrap();
        assert!(enter_s.contains("\x1b[?1049h"));
        assert!(enter_s.contains("\x1b[?1000h"));
        assert!(enter_s.contains("\x1b[?1002h"));
        assert!(enter_s.contains("\x1b[?1003h"));
        assert!(enter_s.contains("\x1b[?1006h"));
        assert!(enter_s.contains("\x1b[?2004h"));
        assert!(enter_s.contains("\x1b[?25l"));

        let mut leave = Vec::new();
        write_termina_leave_modes(&mut leave).unwrap();
        let leave_s = String::from_utf8(leave).unwrap();
        assert!(leave_s.contains("\x1b[?2026l"));
        assert!(leave_s.contains("\x1b[?1003l"));
        assert!(leave_s.contains("\x1b[?1049l"));
        assert!(leave_s.contains("\x1b[?25h"));
    }

    #[test]
    fn test_counting_termina_terminal_batches_writes_until_flush() {
        use std::{
            cell::RefCell,
            io::Write,
            rc::Rc,
            sync::{
                Arc,
                atomic::{AtomicUsize, Ordering},
            },
        };

        let inner = Rc::new(RefCell::new(Vec::<u8>::new()));
        let counter = Arc::new(AtomicUsize::new(0));
        let mut wrapped = CountingTerminaTerminal::new(Rc::clone(&inner), Arc::clone(&counter));
        wrapped.write_all(b"abc").unwrap();
        wrapped.write_all(b"defg").unwrap();
        assert!(
            inner.borrow().is_empty(),
            "writes must stay buffered until flush"
        );
        assert_eq!(counter.load(Ordering::Relaxed), 7);
        wrapped.flush().unwrap();
        assert_eq!(&*inner.borrow(), b"abcdefg");
        wrapped.flush().unwrap();
        assert_eq!(&*inner.borrow(), b"abcdefg");
    }

    #[test]
    fn test_capture_backend_tracks_cursor_requests() {
        use ratatui::{
            backend::{Backend, ClearType},
            layout::{Position, Size},
        };

        let mut cap = CaptureBackend::new(Size::new(100, 30));
        assert_eq!(cap.size().unwrap(), Size::new(100, 30));
        assert_eq!(cap.window_size().unwrap().columns_rows, Size::new(100, 30));
        assert_eq!(cap.get_cursor_position().unwrap(), Position::ORIGIN);
        assert!(!cap.cursor_visible);

        cap.set_cursor_position(Position::new(12, 7)).unwrap();
        cap.show_cursor().unwrap();
        assert_eq!(cap.cursor_pos, Some(Position::new(12, 7)));
        assert_eq!(cap.get_cursor_position().unwrap(), Position::new(12, 7));
        assert!(cap.cursor_visible);

        cap.hide_cursor().unwrap();
        assert!(!cap.cursor_visible);
        cap.clear().unwrap();
        cap.clear_region(ClearType::All).unwrap();
        cap.scroll_region_up(0..10, 2).unwrap();
        cap.scroll_region_down(0..10, 2).unwrap();
        cap.flush().unwrap();
        cap.reset_cursor_capture();
        assert_eq!(cap.cursor_pos, None);
        assert!(!cap.cursor_visible);
    }
}
