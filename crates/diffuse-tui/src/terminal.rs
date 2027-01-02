//! Terminal Session RAII wrapper over Ratatui's `TerminaBackend`, raw-mode
//! lifecycle, and per-frame telemetry.

mod scroll_region;
mod termina_input;

use std::{
    cell::{Cell as StdCell, RefCell},
    collections::VecDeque,
    io::{self, IsTerminal, Write, stdout},
    ops::Range,
    panic,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use diffuse_render::theme::{OSC11_QUERY, TerminalMode};
use ratatui::{
    Frame, Terminal,
    backend::{Backend, ClearType, TerminaBackend, WindowSize},
    buffer::{Buffer, Cell},
    layout::{Position, Rect, Size},
    termina::{
        self, EventReader, PlatformHandle, PlatformTerminal, Terminal as TerminaTerminal,
        escape::csi::{
            Csi, DecPrivateMode, DecPrivateModeCode, Keyboard, KittyKeyboardFlags, Mode,
        },
    },
};

#[cfg(unix)]
use self::termina_input::{
    DA1_QUERY, SGR_PIXELS_PROBE_QUERIES, extract_completed_osc11_mode, has_da1_response,
    has_trailing_incomplete_osc, parse_sgr_pixels_probe,
};
use self::{
    scroll_region::{
        RowFingerprints, apply_scroll_to_buffer, plan_scroll_region_with_fingerprints,
        scroll_region_enabled_from_env, write_scroll_region,
    },
    termina_input::{
        PixelGrid, SgrPixelsProbe, convert_termina_event_with_pixels, extract_termina_osc11_mode,
    },
};
use crate::event::Event;

/// Buffer capacity for batched terminal frame output (large enough to hold a
/// full `220×60` ANSI repaint in a single `write(2)` syscall).
const TERMINAL_BUF_CAPACITY: usize = 64 * 1024;

/// Maximum pre-first-frame wait for an OSC 11 reply. Matches
/// `PAGER_QUERY_TIMEOUT` (250 ms) so high-latency light terminals (SSH /
/// Electron ~25–150 ms RTT) render their first frame in the right palette
/// instead of flashing an inverted dark frame, while fast local terminals exit
/// immediately (~1–2 ms) and even slower/silent terminals fall back
/// asynchronously via [`PollOutcome::BackgroundMode`].
const TUI_OSC11_INITIAL_TIMEOUT: Duration = Duration::from_millis(250);

/// Maximum wait for the asynchronous startup `DECRQM ?1016$p` + `14t`/`16t` +
/// `DA1` probe. Sent after entering the alternate screen so it adds 0 ms to
/// terminal takeover; terminates immediately on `DA1` (~1–2 ms local, ~25 ms
/// over SSH in Ghostty, ~92 ms in Antigravity IDE/xterm.js over SSH).
#[cfg(unix)]
const TUI_SGR_PIXELS_PROBE_TIMEOUT: Duration = Duration::from_millis(500);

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

/// Returns `true` when the staged buffer and cursor match the previously
/// flushed terminal state, allowing `TerminalGuard::draw` to skip emitting
/// synchronized-update markers and flushing zero bytes.
fn should_skip_empty_frame(
    resized: bool,
    prev_buf: Option<&Buffer>,
    next_buf: &Buffer,
    rendered_cursor: Option<Position>,
    want_cursor: Option<Position>,
) -> bool {
    !resized
        && prev_buf
            .is_some_and(|prev| prev.area == next_buf.area && prev.content == next_buf.content)
        && rendered_cursor == want_cursor
}

fn begin_sync_update<W: Write>(out: &mut W) -> io::Result<()> {
    write!(
        out,
        "{}",
        Csi::Mode(Mode::SetDecPrivateMode(DecPrivateMode::Code(
            DecPrivateModeCode::SynchronizedOutput
        )))
    )
}

fn end_sync_update<W: Write>(out: &mut W) -> io::Result<()> {
    write!(
        out,
        "{}",
        Csi::Mode(Mode::ResetDecPrivateMode(DecPrivateMode::Code(
            DecPrivateModeCode::SynchronizedOutput
        )))
    )
}

/// Write `termina` mode-enable escape sequences (alternate screen, SGR mouse
/// tracking including hover reports, bracketed paste, hidden cursor, and Kitty
/// keyboard disambiguation).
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
        "{}{}{}{}{}{}{}{}{}{pop_kitty}",
        reset(DecPrivateModeCode::SynchronizedOutput),
        reset(DecPrivateModeCode::BracketedPaste),
        reset(DecPrivateModeCode::SGRPixelsMouse),
        reset(DecPrivateModeCode::SGRMouse),
        reset(DecPrivateModeCode::AnyEventMouse),
        reset(DecPrivateModeCode::ButtonEventMouse),
        reset(DecPrivateModeCode::MouseTracking),
        reset(DecPrivateModeCode::ClearAndEnableAlternateScreen),
        set(DecPrivateModeCode::ShowCursor),
    )?;
    out.flush()
}

fn write_sgr_pixels_mode<W: Write>(out: &mut W, enable: bool) -> io::Result<()> {
    let mode = DecPrivateMode::Code(DecPrivateModeCode::SGRPixelsMouse);
    let seq = if enable {
        Csi::Mode(Mode::SetDecPrivateMode(mode))
    } else {
        Csi::Mode(Mode::ResetDecPrivateMode(mode))
    };
    write!(out, "{seq}")?;
    out.flush()
}

#[cfg(unix)]
fn sgr_pixels_enabled_from_env() -> bool {
    std::env::var("DIFFUSE_SGR_PIXELS").as_deref() != Ok("0")
}

#[cfg(unix)]
const STDIN_READ_CHUNK: usize = 256;

#[cfg(unix)]
enum StdinPoll {
    Ready(Vec<u8>),
    Timeout,
    Disconnected,
}

#[cfg(unix)]
fn poll_stdin_chunk(wait_ms: i32) -> io::Result<StdinPoll> {
    loop {
        let mut fds = [libc::pollfd {
            fd: libc::STDIN_FILENO,
            events: libc::POLLIN,
            revents: 0,
        }];
        // SAFETY: `fds` points to a valid single-element stack array.
        let ret = unsafe { libc::poll(fds.as_mut_ptr(), 1, wait_ms) };
        if ret < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(io::Error::last_os_error());
        }
        if ret == 0 {
            return Ok(StdinPoll::Timeout);
        }
        let revents = fds[0].revents;
        if (revents & libc::POLLIN) == 0 {
            if (revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL)) != 0 {
                return Ok(StdinPoll::Disconnected);
            }
            return Ok(StdinPoll::Timeout);
        }
        let mut chunk = [0u8; STDIN_READ_CHUNK];
        loop {
            // SAFETY: `chunk` is a valid 256-byte mutable stack buffer.
            let read =
                unsafe { libc::read(libc::STDIN_FILENO, chunk.as_mut_ptr().cast(), chunk.len()) };
            if read < 0 {
                if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(io::Error::last_os_error());
            }
            if read == 0 {
                return Ok(StdinPoll::Disconnected);
            }
            return Ok(StdinPoll::Ready(chunk[..read as usize].to_vec()));
        }
    }
}

/// In-flight asynchronous SGR-Pixels (`?1016`) and XTWINOPS (`14t`/`16t`)
/// startup probe. Feeds every byte read from raw `stdin` into `termina`'s
/// [`termina::Parser`] so OSC 11 replies and keypresses are never delayed or
/// lost while inspecting the raw stream for `DECRPM ?1016` (which `termina`
/// 0.4.0 drops) and `DA1`.
#[cfg(unix)]
struct PendingSgrProbe {
    parser: termina::Parser,
    buf: Vec<u8>,
    started: Instant,
    deadline: Instant,
    ws: Option<termina::WindowSize>,
}

#[cfg(unix)]
impl PendingSgrProbe {
    const MAX_PROBE_BYTES: usize = 512;

    fn new(timeout: Duration, ws: Option<termina::WindowSize>) -> Self {
        let started = Instant::now();
        Self {
            parser: termina::Parser::default(),
            buf: Vec::with_capacity(96),
            started,
            deadline: started + timeout,
            ws,
        }
    }

    fn ingest(&mut self, chunk: &[u8]) {
        if self.buf.len() < Self::MAX_PROBE_BYTES {
            let take = chunk.len().min(Self::MAX_PROBE_BYTES - self.buf.len());
            self.buf.extend_from_slice(&chunk[..take]);
        }
        // Keep `maybe_more = true` while the probe is active so a chunk ending
        // in `\x1b` is never prematurely flushed as a lone Escape key.
        self.parser.parse(chunk, true);
    }

    fn finish(&mut self) {
        self.parser.parse(&[], false);
    }

    fn ready_to_finalize(&self, awaiting_osc11: bool) -> bool {
        if !has_da1_response(&self.buf) {
            return false;
        }
        if awaiting_osc11
            && self.buf.len() < Self::MAX_PROBE_BYTES
            && has_trailing_incomplete_osc(&self.buf)
        {
            return false;
        }
        true
    }
}

#[cfg(unix)]
fn drain_startup_parser(
    parser: &mut termina::Parser,
    awaiting_osc11: &mut bool,
    initial_bg_mode: &mut Option<TerminalMode>,
    pending_events: &mut VecDeque<Event>,
    pixel_grid: Option<PixelGrid>,
) {
    while let Some(raw) = parser.pop() {
        if *awaiting_osc11 && let Some(mode) = extract_termina_osc11_mode(&raw) {
            *initial_bg_mode = Some(mode);
            *awaiting_osc11 = false;
            continue;
        }
        if let Some(ev) = convert_termina_event_with_pixels(raw, pixel_grid) {
            pending_events.push_back(ev);
        }
    }
}

#[cfg(unix)]
fn apply_sgr_probe_result<W: Write>(
    out: &mut W,
    ws: Option<termina::WindowSize>,
    probe_state: &PendingSgrProbe,
) -> (bool, Option<PixelGrid>, Option<(f64, f64)>) {
    tracing::debug!(
        elapsed_ms = probe_state.started.elapsed().as_millis(),
        raw_reply = %String::from_utf8_lossy(&probe_state.buf).escape_debug(),
        "sgr-pixels startup probe reply"
    );
    let parsed = parse_sgr_pixels_probe(&probe_state.buf);
    let mut sgr_pixels_active = false;
    let mut pixel_grid = None;
    let mut pixel_cell_size = None;
    if parsed.sgr_pixels == Some(true) {
        let (grid, cell) = resolve_pixel_grid(ws, parsed, None);
        if grid.is_some() {
            let _ = write_sgr_pixels_mode(out, true);
            sgr_pixels_active = true;
            pixel_grid = grid;
            pixel_cell_size = cell;
        }
    }
    tracing::info!(
        sgr_pixels = sgr_pixels_active,
        probe = ?parsed.sgr_pixels,
        csi14t = ?parsed.window_pixels,
        csi16t = ?parsed.cell_pixels,
        window_size = ?ws,
        pixel_grid = ?pixel_grid,
        "negotiated mouse coordinate mode"
    );
    (sgr_pixels_active, pixel_grid, pixel_cell_size)
}

#[cfg(unix)]
struct StartupOsc11ProbeState {
    pending_sgr_probe: Option<PendingSgrProbe>,
    awaiting_osc11: bool,
    initial_bg_mode: Option<TerminalMode>,
    pending_events: VecDeque<Event>,
    sgr_pixels_active: bool,
    pixel_grid: Option<PixelGrid>,
    pixel_cell_size: Option<(f64, f64)>,
}

#[cfg(unix)]
fn wait_startup_osc11_with_probe<W: Write>(
    out: &mut W,
    ws: Option<termina::WindowSize>,
    deadline: Instant,
    state: &mut StartupOsc11ProbeState,
    clock: impl Fn() -> Instant,
    mut poll_chunk: impl FnMut(i32) -> io::Result<StdinPoll>,
) {
    while state.awaiting_osc11
        && state.pending_sgr_probe.is_some()
        && let Some(remaining) = deadline.checked_duration_since(clock())
        && !remaining.is_zero()
    {
        let wait_ms = remaining.as_millis().clamp(1, i32::MAX as u128) as i32;
        let Ok(StdinPoll::Ready(chunk)) = poll_chunk(wait_ms) else {
            break;
        };
        let ready = state.pending_sgr_probe.as_mut().is_some_and(|probe| {
            probe.ingest(&chunk);
            drain_startup_parser(
                &mut probe.parser,
                &mut state.awaiting_osc11,
                &mut state.initial_bg_mode,
                &mut state.pending_events,
                None,
            );
            if state.awaiting_osc11
                && let Some(mode) = extract_completed_osc11_mode(&probe.buf)
            {
                state.initial_bg_mode = Some(mode);
                state.awaiting_osc11 = false;
            }
            probe.ready_to_finalize(state.awaiting_osc11)
        });
        if ready && let Some(mut probe) = state.pending_sgr_probe.take() {
            let (active, grid, cell) = apply_sgr_probe_result(out, ws, &probe);
            state.sgr_pixels_active = active;
            state.pixel_grid = grid;
            state.pixel_cell_size = cell;
            probe.finish();
            drain_startup_parser(
                &mut probe.parser,
                &mut state.awaiting_osc11,
                &mut state.initial_bg_mode,
                &mut state.pending_events,
                state.pixel_grid,
            );
            if state.awaiting_osc11
                && let Some(mode) = extract_completed_osc11_mode(&probe.buf)
            {
                state.initial_bg_mode = Some(mode);
                state.awaiting_osc11 = false;
            }
        }
    }
}

fn resolve_pixel_grid(
    ws: Option<termina::WindowSize>,
    probe: SgrPixelsProbe,
    fallback_cell: Option<(f64, f64)>,
) -> (Option<PixelGrid>, Option<(f64, f64)>) {
    let Some(ws) = ws else {
        return (None, fallback_cell);
    };
    if let Some((pw, ph)) = probe.window_pixels
        && let Some(grid) = PixelGrid::from_dimensions(ws.cols, ws.rows, pw, ph)
    {
        return (Some(grid), grid.cell_size());
    }
    if let Some(grid) = PixelGrid::from_window_size(ws) {
        return (Some(grid), grid.cell_size());
    }
    if let Some((cw, ch)) = probe
        .cell_pixels
        .map(|(cw, ch)| (f64::from(cw), f64::from(ch)))
        .or(fallback_cell)
        && let Some(grid) = PixelGrid::from_cell_size(ws.cols, ws.rows, cw, ch)
    {
        return (Some(grid), Some((cw, ch)));
    }
    (None, fallback_cell)
}

/// In-memory no-op Ratatui [`Backend`] used to stage rendered frames and
/// capture widget cursor requests before running `DECSTBM` scroll-region
/// planning and flushing the diff to [`TerminaBackend`].
struct CaptureBackend {
    size: Size,
    cursor_pos: Option<Position>,
    cursor_visible: bool,
    cursor_slot: Rc<StdCell<Option<Position>>>,
}

impl CaptureBackend {
    fn new(size: Size) -> Self {
        Self {
            size,
            cursor_pos: None,
            cursor_visible: false,
            cursor_slot: Rc::new(StdCell::new(None)),
        }
    }

    fn sync_cursor_slot(&self) {
        self.cursor_slot
            .set(self.cursor_visible.then_some(self.cursor_pos).flatten());
    }

    fn reset_cursor_capture(&mut self) {
        self.cursor_pos = None;
        self.cursor_visible = false;
        self.sync_cursor_slot();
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
        self.sync_cursor_slot();
        Ok(())
    }

    fn show_cursor(&mut self) -> io::Result<()> {
        self.cursor_visible = true;
        self.sync_cursor_slot();
        Ok(())
    }

    fn get_cursor_position(&mut self) -> io::Result<Position> {
        Ok(self.cursor_pos.unwrap_or(Position::ORIGIN))
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
        self.cursor_pos = Some(position.into());
        self.sync_cursor_slot();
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
/// mouse capture using Ratatui over [`TerminaBackend`].
pub struct TerminalGuard {
    backend: TerminaBackend<CountingTerminaTerminal<PlatformTerminal>>,
    stage: Terminal<CaptureBackend>,
    screen_buf: Option<Buffer>,
    screen_fp: Option<RowFingerprints>,
    scroll_region_enabled: bool,
    rendered_cursor: Option<Position>,
    stage_cursor: Rc<StdCell<Option<Position>>>,
    reader: EventReader,
    terminal: Rc<RefCell<PlatformTerminal>>,
    frame_bytes: Arc<AtomicUsize>,
    initial_bg_mode: Option<TerminalMode>,
    awaiting_osc11: StdCell<bool>,
    pending_bg_mode: StdCell<Option<TerminalMode>>,
    #[cfg(unix)]
    pending_sgr_probe: RefCell<Option<PendingSgrProbe>>,
    pixel_grid: StdCell<Option<PixelGrid>>,
    pixel_cell_size: StdCell<Option<(f64, f64)>>,
    sgr_pixels_active: StdCell<bool>,
    pending_events: RefCell<VecDeque<Event>>,
    active: bool,
}

static PANIC_HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);

/// Install a process-wide panic hook that restores the terminal (leaving
/// alternate screen and showing cursor) before printing the panic information
/// and aborting the process.
pub fn install_panic_hook() {
    if PANIC_HOOK_INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    let default_hook = panic::take_hook();
    panic::set_hook(Box::new(move |panic_info| {
        let mut out = stdout();
        let _ = write_termina_leave_modes(&mut out);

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
fn clear_backend_for_repaint<B: Backend<Error = io::Error>>(backend: &mut B) -> io::Result<()> {
    backend.clear_region(ClearType::All)?;
    Backend::flush(backend)
}

impl TerminalGuard {
    /// Enter raw mode, alternate screen buffer, and enable mouse capture.
    pub fn enter() -> io::Result<Self> {
        Self::enter_with_osc11_probe(false)
    }

    /// Enter raw mode, optionally probing the terminal's background luminance
    /// via OSC 11 while raw mode is active.
    pub fn enter_with_osc11_probe(probe_osc11: bool) -> io::Result<Self> {
        install_panic_hook();
        tracing::info!(probe_osc11, "entering TUI terminal backend");
        let mut raw_term = PlatformTerminal::new()?;
        raw_term.set_panic_hook(|out| {
            let _ = write_termina_leave_modes(out);
        });
        raw_term.enter_raw_mode()?;
        write_termina_enter_modes(&mut raw_term)?;
        #[cfg(unix)]
        let stdin_is_tty = io::stdin().is_terminal();
        let stdout_is_tty = io::stdout().is_terminal();
        #[cfg(unix)]
        let is_tty = stdin_is_tty && stdout_is_tty;
        #[cfg(unix)]
        let ws = raw_term.get_dimensions().ok();
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut sgr_pixels_active = false;
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut pixel_grid = None;
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut pixel_cell_size = None;
        let mut initial_bg_mode = None;
        let mut awaiting_osc11 = false;
        let mut pending_events = VecDeque::new();
        let mut need_flush = false;
        #[cfg(unix)]
        let mut pending_sgr_probe = None;
        #[cfg(unix)]
        if is_tty && sgr_pixels_enabled_from_env() {
            if raw_term.write_all(SGR_PIXELS_PROBE_QUERIES).is_ok() {
                need_flush = true;
                pending_sgr_probe = Some(PendingSgrProbe::new(TUI_SGR_PIXELS_PROBE_TIMEOUT, ws));
            } else {
                tracing::debug!("failed to write sgr-pixels startup probe query");
            }
        }
        if stdout_is_tty && probe_osc11 {
            raw_term.write_all(OSC11_QUERY)?;
            need_flush = true;
            awaiting_osc11 = true;
        }
        #[cfg(unix)]
        if pending_sgr_probe.is_some() {
            if raw_term.write_all(DA1_QUERY).is_ok() {
                need_flush = true;
            } else {
                pending_sgr_probe = None;
            }
        }
        if need_flush {
            raw_term.flush()?;
        }

        let reader = raw_term.event_reader();
        if awaiting_osc11 {
            let deadline = Instant::now() + TUI_OSC11_INITIAL_TIMEOUT;
            #[cfg(unix)]
            if pending_sgr_probe.is_some() {
                let mut probe_state = StartupOsc11ProbeState {
                    pending_sgr_probe: pending_sgr_probe.take(),
                    awaiting_osc11,
                    initial_bg_mode,
                    pending_events: std::mem::take(&mut pending_events),
                    sgr_pixels_active,
                    pixel_grid,
                    pixel_cell_size,
                };
                wait_startup_osc11_with_probe(
                    &mut raw_term,
                    ws,
                    deadline,
                    &mut probe_state,
                    Instant::now,
                    poll_stdin_chunk,
                );
                pending_sgr_probe = probe_state.pending_sgr_probe;
                awaiting_osc11 = probe_state.awaiting_osc11;
                initial_bg_mode = probe_state.initial_bg_mode;
                pending_events = probe_state.pending_events;
                sgr_pixels_active = probe_state.sgr_pixels_active;
                pixel_grid = probe_state.pixel_grid;
                pixel_cell_size = probe_state.pixel_cell_size;
            }
            #[cfg(unix)]
            let run_reader_osc11 = awaiting_osc11 && pending_sgr_probe.is_none();
            #[cfg(not(unix))]
            let run_reader_osc11 = awaiting_osc11;
            if run_reader_osc11 {
                while awaiting_osc11
                    && let Some(remaining) = deadline.checked_duration_since(Instant::now())
                {
                    if remaining.is_zero() || !reader.poll(Some(remaining), |_| true)? {
                        break;
                    }
                    let raw = reader.read(|_| true)?;
                    if let Some(mode) = extract_termina_osc11_mode(&raw) {
                        initial_bg_mode = Some(mode);
                        awaiting_osc11 = false;
                        continue;
                    }
                    if let Some(ev) = convert_termina_event_with_pixels(raw, None) {
                        pending_events.push_back(ev);
                    }
                }
            }
        }

        let shared = Rc::new(RefCell::new(raw_term));
        let frame_bytes = Arc::new(AtomicUsize::new(0));
        let mut backend = TerminaBackend::new(CountingTerminaTerminal::new(
            Rc::clone(&shared),
            Arc::clone(&frame_bytes),
        ));
        clear_backend_for_repaint(&mut backend)?;
        let size = backend.size().unwrap_or(Size::new(80, 24));
        let capture = CaptureBackend::new(size);
        let stage_cursor = Rc::clone(&capture.cursor_slot);
        let stage = Terminal::new(capture)?;
        Ok(Self {
            backend,
            stage,
            screen_buf: None,
            screen_fp: None,
            scroll_region_enabled: scroll_region_enabled_from_env(),
            rendered_cursor: None,
            stage_cursor,
            reader,
            terminal: shared,
            frame_bytes,
            initial_bg_mode,
            awaiting_osc11: StdCell::new(awaiting_osc11),
            pending_bg_mode: StdCell::new(None),
            #[cfg(unix)]
            pending_sgr_probe: RefCell::new(pending_sgr_probe),
            pixel_grid: StdCell::new(pixel_grid),
            pixel_cell_size: StdCell::new(pixel_cell_size),
            sgr_pixels_active: StdCell::new(sgr_pixels_active),
            pending_events: RefCell::new(pending_events),
            active: true,
        })
    }

    /// Background luminance mode resolved synchronously during startup, if any.
    #[must_use]
    pub fn initial_background_mode(&self) -> Option<TerminalMode> {
        self.initial_bg_mode
    }

    #[cfg(unix)]
    fn finalize_sgr_probe(&self, mut probe_state: PendingSgrProbe) {
        let mut raw_term = self.terminal.borrow_mut();
        let ws = raw_term.get_dimensions().ok().or(probe_state.ws);
        let (active, grid, cell) = apply_sgr_probe_result(&mut *raw_term, ws, &probe_state);
        drop(raw_term);
        self.sgr_pixels_active.set(active);
        self.pixel_grid.set(grid);
        self.pixel_cell_size.set(cell);
        probe_state.finish();
        let active_grid = active.then_some(grid).flatten();
        let mut pending = self.pending_events.borrow_mut();
        while let Some(raw) = probe_state.parser.pop() {
            if self.awaiting_osc11.get()
                && let Some(mode) = extract_termina_osc11_mode(&raw)
            {
                self.awaiting_osc11.set(false);
                self.pending_bg_mode.set(Some(mode));
                continue;
            }
            if let Some(ev) = convert_termina_event_with_pixels(raw, active_grid) {
                pending.push_back(ev);
            }
        }
        if self.awaiting_osc11.get()
            && let Some(mode) = extract_completed_osc11_mode(&probe_state.buf)
        {
            self.awaiting_osc11.set(false);
            self.pending_bg_mode.set(Some(mode));
        }
    }

    /// Suspend terminal raw mode and alternate screen (e.g. to run an external
    /// editor).
    pub fn suspend(&mut self) -> io::Result<()> {
        if self.active {
            #[cfg(unix)]
            {
                self.pending_sgr_probe.borrow_mut().take();
            }
            write_termina_leave_modes(&mut self.backend)?;
            self.terminal.borrow_mut().enter_cooked_mode()?;
            self.active = false;
        }
        Ok(())
    }

    /// Resume terminal raw mode and alternate screen after suspension.
    pub fn resume(&mut self) -> io::Result<()> {
        if !self.active {
            let mut raw = self.terminal.borrow_mut();
            raw.enter_raw_mode()?;
            write_termina_enter_modes(&mut *raw)?;
            if self.sgr_pixels_active.get() {
                let (grid, cell) = resolve_pixel_grid(
                    raw.get_dimensions().ok(),
                    SgrPixelsProbe::default(),
                    self.pixel_cell_size.get(),
                );
                if grid.is_some() {
                    let _ = write_sgr_pixels_mode(&mut *raw, true);
                    self.pixel_grid.set(grid);
                    self.pixel_cell_size.set(cell);
                } else {
                    self.pixel_grid.set(None);
                    self.sgr_pixels_active.set(false);
                }
            }
            drop(raw);
            clear_backend_for_repaint(&mut self.backend)?;
            self.screen_buf = None;
            self.screen_fp = None;
            self.rendered_cursor = None;
            self.active = true;
        }
        Ok(())
    }

    /// Query the current terminal dimensions (columns, rows).
    pub fn size(&self) -> (u16, u16) {
        self.backend
            .size()
            .map(|s| (s.width, s.height))
            .unwrap_or((80, 24))
    }

    fn pop_queued_outcome(&self) -> Option<PollOutcome> {
        if let Some(mode) = self.pending_bg_mode.take() {
            return Some(PollOutcome::BackgroundMode(mode));
        }
        self.pending_events
            .borrow_mut()
            .pop_front()
            .map(PollOutcome::Event)
    }

    #[cfg(unix)]
    fn finish_pending_sgr_probe(&self) -> Option<PollOutcome> {
        if let Some(probe) = self.pending_sgr_probe.borrow_mut().take() {
            self.finalize_sgr_probe(probe);
        }
        self.pop_queued_outcome()
    }

    #[cfg(unix)]
    fn poll_pending_sgr_probe(&self, timeout: Duration, started: Instant) -> Option<PollOutcome> {
        loop {
            let active_grid = self
                .sgr_pixels_active
                .get()
                .then(|| self.pixel_grid.get())
                .flatten();
            let next_wait = {
                let mut slot = self.pending_sgr_probe.borrow_mut();
                let probe = slot.as_mut()?;
                while let Some(raw) = probe.parser.pop() {
                    if self.awaiting_osc11.get()
                        && let Some(mode) = extract_termina_osc11_mode(&raw)
                    {
                        self.awaiting_osc11.set(false);
                        return Some(PollOutcome::BackgroundMode(mode));
                    }
                    if let Some(ev) = convert_termina_event_with_pixels(raw, active_grid) {
                        return Some(PollOutcome::Event(ev));
                    }
                }
                let now = Instant::now();
                if now >= probe.deadline {
                    None
                } else {
                    let rem_call = timeout.saturating_sub(started.elapsed());
                    let rem_probe = probe.deadline.saturating_duration_since(now);
                    let wait_ms = if timeout.is_zero() {
                        0
                    } else {
                        rem_call
                            .min(rem_probe)
                            .as_millis()
                            .clamp(1, i32::MAX as u128) as i32
                    };
                    Some(wait_ms)
                }
            };
            let Some(wait_ms) = next_wait else {
                if let Some(outcome) = self.finish_pending_sgr_probe() {
                    return Some(outcome);
                }
                return (timeout.is_zero() || started.elapsed() >= timeout)
                    .then_some(PollOutcome::Idle);
            };
            match poll_stdin_chunk(wait_ms) {
                Ok(StdinPoll::Disconnected) | Err(_) => return Some(PollOutcome::Disconnected),
                Ok(StdinPoll::Timeout) => {
                    let expired = self
                        .pending_sgr_probe
                        .borrow()
                        .as_ref()
                        .is_some_and(|p| Instant::now() >= p.deadline);
                    if expired {
                        if let Some(outcome) = self.finish_pending_sgr_probe() {
                            return Some(outcome);
                        }
                        return (timeout.is_zero() || started.elapsed() >= timeout)
                            .then_some(PollOutcome::Idle);
                    }
                    if timeout.is_zero() || started.elapsed() >= timeout {
                        return Some(PollOutcome::Idle);
                    }
                }
                Ok(StdinPoll::Ready(chunk)) => {
                    let ready = if let Some(probe) = self.pending_sgr_probe.borrow_mut().as_mut() {
                        probe.ingest(&chunk);
                        let still_waiting = self.awaiting_osc11.get()
                            && extract_completed_osc11_mode(&probe.buf).is_none();
                        probe.ready_to_finalize(still_waiting)
                    } else {
                        false
                    };
                    if ready {
                        if let Some(outcome) = self.finish_pending_sgr_probe() {
                            return Some(outcome);
                        }
                        return (timeout.is_zero() || started.elapsed() >= timeout)
                            .then_some(PollOutcome::Idle);
                    }
                }
            }
        }
    }

    /// Poll for a terminal event, measuring how long the wait took so that a
    /// dead event source is reported as [`PollOutcome::Disconnected`].
    pub fn poll_outcome(&self, timeout: Duration) -> PollOutcome {
        if let Some(outcome) = self.pop_queued_outcome() {
            return outcome;
        }
        let started = Instant::now();
        #[cfg(unix)]
        if self.pending_sgr_probe.borrow().is_some()
            && let Some(outcome) = self.poll_pending_sgr_probe(timeout, started)
        {
            return outcome;
        }
        let rem = timeout.saturating_sub(started.elapsed());
        if !timeout.is_zero() && rem.is_zero() {
            return PollOutcome::Idle;
        }
        let poll_started = Instant::now();
        let active_grid = self
            .sgr_pixels_active
            .get()
            .then(|| self.pixel_grid.get())
            .flatten();
        match poll_termina_event(
            &self.reader,
            rem,
            poll_started,
            &self.awaiting_osc11,
            active_grid,
            &self.pixel_grid,
            &self.pixel_cell_size,
            &self.sgr_pixels_active,
            &self.terminal,
        ) {
            Ok(TerminaPoll::BackgroundMode(mode)) => PollOutcome::BackgroundMode(mode),
            Ok(TerminaPoll::Event(ev)) => PollOutcome::Event(ev),
            Ok(TerminaPoll::None) => classify_poll(rem, poll_started.elapsed(), Ok(None)),
            Err(err) => classify_poll(rem, poll_started.elapsed(), Err(err)),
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
        let want_cursor = self.stage_cursor.get();

        self.frame_bytes.store(0, Ordering::Relaxed);
        if should_skip_empty_frame(
            resized,
            self.screen_buf.as_ref(),
            next_buf,
            self.rendered_cursor,
            want_cursor,
        ) {
            return Ok(());
        }

        let _ = begin_sync_update(&mut self.backend);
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

        match want_cursor {
            Some(pos) => {
                self.backend.set_cursor_position(pos)?;
                self.backend.show_cursor()?;
                self.rendered_cursor = Some(pos);
            }
            None if self.rendered_cursor.is_some() => {
                self.backend.hide_cursor()?;
                self.rendered_cursor = None;
            }
            None => {}
        }

        let t_draw = Instant::now();
        let _ = end_sync_update(&mut self.backend);
        Backend::flush(&mut self.backend)?;
        let t_flush = Instant::now();
        let bytes = self.frame_bytes.load(Ordering::Relaxed);
        tracing::debug!(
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
        self.backend.write_all(b"\x1b[H")?;
        self.backend.write_all(frame.as_bytes())?;
        Write::flush(&mut self.backend)?;
        self.screen_buf = None;
        self.screen_fp = None;
        Ok(())
    }

    /// Write an OSC 52 clipboard-copy escape sequence to the terminal and
    /// flush immediately.
    pub fn write_osc52(&mut self, text: &str) -> io::Result<()> {
        write_osc52_to(&mut self.backend, text)
    }
}

fn write_osc52_to<W: Write>(out: &mut W, text: &str) -> io::Result<()> {
    let seq = crate::clipboard::format_osc52(text);
    out.write_all(seq.as_bytes())?;
    out.flush()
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
#[allow(clippy::too_many_arguments)]
fn poll_termina_event(
    reader: &EventReader,
    timeout: Duration,
    started: Instant,
    awaiting_osc11: &StdCell<bool>,
    initial_pixel_grid: Option<PixelGrid>,
    pixel_grid: &StdCell<Option<PixelGrid>>,
    pixel_cell_size: &StdCell<Option<(f64, f64)>>,
    sgr_pixels_active: &StdCell<bool>,
    terminal: &Rc<RefCell<PlatformTerminal>>,
) -> io::Result<TerminaPoll> {
    let mut cur_grid = initial_pixel_grid;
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
        if sgr_pixels_active.get()
            && let ratatui::termina::Event::WindowResized(ws) = &raw
        {
            let (next_grid, next_cell) =
                resolve_pixel_grid(Some(*ws), SgrPixelsProbe::default(), pixel_cell_size.get());
            if next_grid.is_some() {
                pixel_grid.set(next_grid);
                pixel_cell_size.set(next_cell);
                cur_grid = next_grid;
            } else {
                pixel_grid.set(None);
                sgr_pixels_active.set(false);
                cur_grid = None;
                let _ = write_sgr_pixels_mode(&mut *terminal.borrow_mut(), false);
            }
        }
        if let Some(ev) = convert_termina_event_with_pixels(raw, cur_grid) {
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

    use ratatui::{
        Terminal,
        backend::TestBackend,
        layout::Rect,
        widgets::{Block, Borders, Paragraph},
    };

    use super::*;
    use crate::event::Event;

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

    #[test]
    fn test_write_osc52_to_emits_osc52_sequence() {
        let mut buf = Vec::new();
        write_osc52_to(&mut buf, "copied").unwrap();
        assert_eq!(buf, b"\x1b]52;c;Y29waWVk\x07");
    }

    #[test]
    fn test_should_skip_empty_frame_branches() {
        use ratatui::layout::Position;

        let mut buf_a = Buffer::empty(Rect::new(0, 0, 10, 4));
        buf_a[(0, 0)].set_symbol("a");
        let buf_same = buf_a.clone();
        let mut buf_diff = buf_a.clone();
        buf_diff[(1, 0)].set_symbol("b");
        let buf_other_area = Buffer::empty(Rect::new(0, 0, 12, 4));

        let p1 = Position::new(1, 2);
        let p2 = Position::new(3, 2);

        assert!(!should_skip_empty_frame(false, None, &buf_a, None, None));
        assert!(!should_skip_empty_frame(
            true,
            Some(&buf_a),
            &buf_same,
            None,
            None
        ));
        assert!(!should_skip_empty_frame(
            false,
            Some(&buf_other_area),
            &buf_same,
            None,
            None
        ));
        assert!(!should_skip_empty_frame(
            false,
            Some(&buf_a),
            &buf_diff,
            None,
            None
        ));
        assert!(should_skip_empty_frame(
            false,
            Some(&buf_a),
            &buf_same,
            None,
            None
        ));
        assert!(should_skip_empty_frame(
            false,
            Some(&buf_a),
            &buf_same,
            Some(p1),
            Some(p1)
        ));
        assert!(!should_skip_empty_frame(
            false,
            Some(&buf_a),
            &buf_same,
            None,
            Some(p1)
        ));
        assert!(!should_skip_empty_frame(
            false,
            Some(&buf_a),
            &buf_same,
            Some(p1),
            None
        ));
        assert!(!should_skip_empty_frame(
            false,
            Some(&buf_a),
            &buf_same,
            Some(p1),
            Some(p2)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn test_wait_startup_osc11_expires_on_fake_clock_and_hands_off_probe() {
        let base = Instant::now();
        let deadline = base + TUI_OSC11_INITIAL_TIMEOUT;
        let now = StdCell::new(base);
        let calls = StdCell::new(0usize);
        let mut out = Vec::new();
        let mut state = StartupOsc11ProbeState {
            pending_sgr_probe: Some(PendingSgrProbe::new(TUI_SGR_PIXELS_PROBE_TIMEOUT, None)),
            awaiting_osc11: true,
            initial_bg_mode: None,
            pending_events: VecDeque::new(),
            sgr_pixels_active: false,
            pixel_grid: None,
            pixel_cell_size: None,
        };

        wait_startup_osc11_with_probe(
            &mut out,
            None,
            deadline,
            &mut state,
            || now.get(),
            |wait_ms| {
                let n = calls.get();
                calls.set(n + 1);
                match n {
                    0 => {
                        assert_eq!(wait_ms, 250);
                        now.set(base + Duration::from_millis(150));
                        Ok(StdinPoll::Ready(b"\x1b[?1016;2$y".to_vec()))
                    }
                    1 => {
                        assert_eq!(wait_ms, 100);
                        now.set(base + Duration::from_millis(250));
                        Ok(StdinPoll::Ready(b"\x1b[4;800;1000t".to_vec()))
                    }
                    other => panic!("unexpected poll_chunk call {other}"),
                }
            },
        );

        assert_eq!(calls.get(), 2);
        assert!(state.awaiting_osc11);
        assert_eq!(state.initial_bg_mode, None);
        assert!(state.pending_sgr_probe.is_some());
        assert!(out.is_empty());

        // Immediate exit on StdinPoll::Timeout leaves probe open for async polling.
        let mut timeout_state = StartupOsc11ProbeState {
            pending_sgr_probe: Some(PendingSgrProbe::new(TUI_SGR_PIXELS_PROBE_TIMEOUT, None)),
            awaiting_osc11: true,
            initial_bg_mode: None,
            pending_events: VecDeque::new(),
            sgr_pixels_active: false,
            pixel_grid: None,
            pixel_cell_size: None,
        };
        let timeout_calls = StdCell::new(0usize);
        wait_startup_osc11_with_probe(
            &mut out,
            None,
            deadline,
            &mut timeout_state,
            || base,
            |wait_ms| {
                assert_eq!(wait_ms, 250);
                timeout_calls.set(timeout_calls.get() + 1);
                Ok(StdinPoll::Timeout)
            },
        );
        assert_eq!(timeout_calls.get(), 1);
        assert!(timeout_state.awaiting_osc11);
        assert!(timeout_state.pending_sgr_probe.is_some());
        assert!(out.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn test_wait_startup_osc11_handles_split_escape_enables_sgr_and_preserves_keys() {
        use crate::event::KeyCode;

        let base = Instant::now();
        let deadline = base + TUI_OSC11_INITIAL_TIMEOUT;
        let now = StdCell::new(base);
        let calls = StdCell::new(0usize);
        let ws = Some(termina::WindowSize {
            cols: 100,
            rows: 40,
            pixel_width: Some(1000),
            pixel_height: Some(800),
        });
        let mut out = Vec::new();
        let mut state = StartupOsc11ProbeState {
            pending_sgr_probe: Some(PendingSgrProbe::new(TUI_SGR_PIXELS_PROBE_TIMEOUT, ws)),
            awaiting_osc11: true,
            initial_bg_mode: None,
            pending_events: VecDeque::new(),
            sgr_pixels_active: false,
            pixel_grid: None,
            pixel_cell_size: None,
        };

        wait_startup_osc11_with_probe(
            &mut out,
            ws,
            deadline,
            &mut state,
            || now.get(),
            |_| {
                let n = calls.get();
                calls.set(n + 1);
                now.set(now.get() + Duration::from_millis(40));
                match n {
                    0 => Ok(StdinPoll::Ready(
                        b"\x1b[?1016;2$y\x1b[4;800;1000t\x1b[6;20;10t\x1b[?1;2c\x1b".to_vec(),
                    )),
                    1 => Ok(StdinPoll::Ready(b"]11;rgb:ffff/ffff/ffff\x1b\\j".to_vec())),
                    other => panic!("unexpected poll_chunk call {other}"),
                }
            },
        );

        assert_eq!(calls.get(), 2);
        assert_eq!(state.initial_bg_mode, Some(TerminalMode::Light));
        assert!(!state.awaiting_osc11);
        assert!(state.pending_sgr_probe.is_none());
        assert!(state.sgr_pixels_active);
        assert!(state.pixel_grid.is_some());
        assert!(state.pixel_cell_size.is_some());
        assert!(
            out.windows(b"\x1b[?1016h".len())
                .any(|w| w == b"\x1b[?1016h"),
            "expected SGR-Pixels enable sequence in {:?}",
            String::from_utf8_lossy(&out)
        );
        assert!(
            matches!(
                state.pending_events.as_slices(),
                ([Event::Key(k)], []) if k.code == KeyCode::Char('j')
            ),
            "expected only keypress 'j', got: {:?}",
            state.pending_events
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_wait_startup_osc11_finalizes_sgr_when_da1_arrives_without_osc11() {
        let base = Instant::now();
        let deadline = base + TUI_OSC11_INITIAL_TIMEOUT;
        let now = StdCell::new(base);
        let calls = StdCell::new(0usize);
        let ws = Some(termina::WindowSize {
            cols: 100,
            rows: 40,
            pixel_width: Some(1000),
            pixel_height: Some(800),
        });
        let mut out = Vec::new();
        let mut state = StartupOsc11ProbeState {
            pending_sgr_probe: Some(PendingSgrProbe::new(TUI_SGR_PIXELS_PROBE_TIMEOUT, ws)),
            awaiting_osc11: true,
            initial_bg_mode: None,
            pending_events: VecDeque::new(),
            sgr_pixels_active: false,
            pixel_grid: None,
            pixel_cell_size: None,
        };

        wait_startup_osc11_with_probe(
            &mut out,
            ws,
            deadline,
            &mut state,
            || now.get(),
            |_| {
                let n = calls.get();
                calls.set(n + 1);
                now.set(now.get() + Duration::from_millis(30));
                assert_eq!(n, 0, "loop must exit once DA1 finalizes the probe");
                Ok(StdinPoll::Ready(
                    b"\x1b[?1016;2$y\x1b[4;800;1000t\x1b[6;20;10t\x1b[?1;2c".to_vec(),
                ))
            },
        );

        assert_eq!(calls.get(), 1);
        assert!(state.pending_sgr_probe.is_none());
        assert!(state.awaiting_osc11);
        assert_eq!(state.initial_bg_mode, None);
        assert!(state.sgr_pixels_active);
        assert!(
            out.windows(b"\x1b[?1016h".len())
                .any(|w| w == b"\x1b[?1016h"),
            "expected SGR-Pixels enable sequence in {:?}",
            String::from_utf8_lossy(&out)
        );
    }
}
