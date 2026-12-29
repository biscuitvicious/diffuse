//! Native Diffuse Interactive TUI Engine.

pub use diffuse_core as core;
pub use diffuse_render as render;
pub use diffuse_render::ColorExt;
pub use diffuse_syntax as syntax;

pub mod actions;
pub mod app;
pub mod clipboard;
pub mod command;
pub mod editor;
pub mod event;
pub mod file_browser;
pub mod finder;
pub mod palette;
pub mod terminal;
pub mod types;
pub mod view;
pub mod watcher;

pub use actions::{
    discard_action, reload_diff, stage_action, toggle_staged_action, unstage_action,
};
pub use app::AppState;
pub use command::TuiCommand;
pub use editor::{Editor, open_editor, resolve_editor_args};
pub use event::handle_event;
pub use finder::FileFinderState;
pub use palette::CommandPaletteState;
pub use terminal::{PollOutcome, TerminalGuard};
pub use types::{
    CursorSnapshot, FlatRow, FlatRowKind, HunkExpandIcon, HunkMeta, HunkStart, LineNumTracking,
    ModRowKey, Selection, SelectionGranularity, SelectionSide, StickyHeaderInfo, StickyHunkInfo,
    SublinePos, SublineSelection,
};

use std::{
    collections::HashSet,
    io,
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

use crate::core::{
    DEFAULT_EXPAND_LINES, ReviewSpec,
    streaming::{GitRepoMeta, StreamParseOutcome},
    wire::{OutputFile, PipelineOutput},
};

/// Asynchronous stream metadata channel accompanying a streaming TUI session.
pub enum StreamMeta {
    /// Repository branch, commit-range, and untracked summary for git reviews.
    Git(Receiver<Result<GitRepoMeta, String>>),
    /// End-of-stream parse diagnostics and unmatched pathspecs for patch/stdin
    /// diff streams.
    Diff(Receiver<StreamParseOutcome>),
}

/// Collect the paths that must be re-streamed after a notes change: every file
/// that currently carries notes (visible or not), plus `previously` noted paths
/// so note removal can drop a synthetic file from the view.
fn affected_notes_files(state: &AppState, previously: &[PathBuf]) -> Vec<PathBuf> {
    let mut affected: HashSet<PathBuf> = diffuse_core::notes::note_files_for_repo(
        &state.notes,
        state.spec.repo_key(),
        state.spec.rev_key(),
    )
    .into_iter()
    .collect();
    for p in previously {
        affected.insert(p.clone());
    }
    for f in &state.active_output().files {
        if f.counts.notes > 0 || f.counts.resolved_notes > 0 || f.counts.in_progress_notes > 0 {
            affected.insert(f.path.clone());
        }
    }
    if state.spec.paths.is_empty() {
        affected.into_iter().collect()
    } else {
        affected
            .into_iter()
            .filter(|p| diffuse_core::pathspecs_match(p, &state.spec.paths))
            .collect()
    }
}

/// Re-stream exactly the files affected by a notes change and reflect the
/// outcome in the status bar. Assumes the notes database in `state` already
/// contains the post-change state. Returns whether the view changed.
fn apply_targeted_notes_reload(
    state: &mut AppState,
    previously: &[PathBuf],
    announce: bool,
) -> bool {
    if state.spec.git_subject().is_none() {
        return false;
    }
    let paths = affected_notes_files(state, previously);
    if paths.is_empty() {
        return false;
    }
    match crate::actions::reload_specific_files(state, &paths) {
        Ok(n) => {
            if announce && n > 0 {
                state.set_background_status_message(format!(
                    "↻ notes updated ({} file{})",
                    n,
                    if n == 1 { "" } else { "s" }
                ));
            }
            true
        }
        Err(e) => {
            state.set_status_message(e, false);
            true
        }
    }
}

struct ReloadTracking {
    snapshot: CursorSnapshot,
    seen_paths: HashSet<PathBuf>,
}

enum StreamPoll {
    Active(bool),
    Finished,
}

/// Active background diff stream (initial startup stream or async git reload)
/// plus its metadata channel, cursor-preserving reload tracker, and settle
/// gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReloadAnnounce {
    Silent,
    Background,
    User,
}

struct ActiveStream {
    rx: Receiver<OutputFile>,
    meta: Option<StreamMeta>,
    reload: Option<ReloadTracking>,
    pending_files: Vec<OutputFile>,
    gate: app::SettleGate,
    announce_reload: ReloadAnnounce,
    disconnected: bool,
    finalized: bool,
}

impl ActiveStream {
    fn new(
        rx: Receiver<OutputFile>,
        meta: Option<StreamMeta>,
        reload: Option<ReloadTracking>,
        now: Instant,
        announce_reload: ReloadAnnounce,
    ) -> Self {
        Self {
            rx,
            meta,
            reload,
            pending_files: Vec::new(),
            gate: app::SettleGate::start(now),
            announce_reload,
            disconnected: false,
            finalized: false,
        }
    }

    fn spawn_git_reload(
        state: &mut AppState,
        announce: ReloadAnnounce,
        now: Instant,
    ) -> Option<Self> {
        let (repo_root, compare) = state.spec.git_subject()?;
        let repo_root = repo_root.to_path_buf();
        let compare = compare.clone();
        let pathspecs = state.spec.paths.clone();
        let _ = state.reload_notes_from_disk();
        let notes_db = state.visible_notes_db();
        let pipeline_opts = diffuse_core::PipelineOptions::default()
            .with_notes(
                Some(notes_db),
                state.spec.repo_key().map(ToString::to_string),
                state.spec.rev_key().map(ToString::to_string),
            )
            .with_expand_lines(state.expand_lines)
            .with_lazy_collapsed(true)
            .with_show_resolved(true);

        let (consumer, new_meta_rx) = diffuse_core::streaming::spawn_git_compare_stream_pipeline(
            repo_root,
            compare,
            pathspecs,
            diffuse_core::git::ENGINE_CONTEXT,
            pipeline_opts,
            None,
        );

        let snapshot = state.capture_cursor_snapshot();
        Some(Self::new(
            consumer.into_receiver(),
            Some(StreamMeta::Git(new_meta_rx)),
            Some(ReloadTracking {
                snapshot,
                seen_paths: HashSet::new(),
            }),
            now,
            announce,
        ))
    }

    fn flush_files(&mut self, state: &mut AppState) -> bool {
        if self.pending_files.is_empty() {
            return false;
        }
        // Bound the work per flush so the UI thread never stalls while the
        // backend workers are busy: stage a limited batch, then rebuild the
        // flat list once. Remaining files stay pending for the next heartbeat.
        const BATCH: usize = 40;
        const BUDGET_MS: u128 = 50;
        let mut batch: Vec<OutputFile> = Vec::new();
        let start = std::time::Instant::now();
        while !self.pending_files.is_empty()
            && batch.len() < BATCH
            && (batch.is_empty() || start.elapsed().as_millis() < BUDGET_MS)
        {
            batch.push(self.pending_files.remove(0));
        }
        if batch.is_empty() {
            return false;
        }
        self.apply_batch(state, batch);
        true
    }

    /// Apply one batch of streamed/reloaded files atomically: capture the
    /// cursor snapshot, mutate `base_output` and projection caches, and rebuild
    /// `flat`, `hunk_starts`, `hunk_meta`, and line-number widths once so the
    /// rendered state is never out of sync with `active_output()`.
    fn apply_batch(&mut self, state: &mut AppState, files: Vec<OutputFile>) {
        if files.is_empty() {
            return;
        }
        let snapshot = self
            .reload
            .as_ref()
            .map(|r| r.snapshot.clone())
            .unwrap_or_else(|| state.capture_cursor_snapshot());
        let is_reload = self.reload.is_some();
        for file in files {
            if let Some(ref mut reload) = self.reload {
                reload.seen_paths.insert(file.path.clone());
                state.stage_reloaded_file(file);
            } else {
                state.stage_streamed_file(file);
            }
        }
        if is_reload {
            state.finish_staged_reload(&snapshot);
        } else {
            if state.expand_mods == Some(true) {
                state.populate_all_expanded_mods();
            }
            state.rebuild_flat_preserving_snapshot(&snapshot);
            state.recalculate_line_num_width();
            state.bump_content();
        }
    }

    /// Drain the entire pending queue in one pass (used when the stream has
    /// finished and the backend workers are idle, so contention is low).
    fn flush_all(&mut self, state: &mut AppState) -> bool {
        if self.pending_files.is_empty() {
            return false;
        }
        let files = std::mem::take(&mut self.pending_files);
        self.apply_batch(state, files);
        true
    }

    /// Wait up to [`app::SETTLE_GRACE_DELAY`] for a fast initial stream to
    /// finish before drawing frame 0. Returns `true` if the stream remains
    /// active after the grace window, or `false` if it settled completely.
    fn settle_initial(&mut self, state: &mut AppState, clock: &impl Fn() -> Instant) -> bool {
        let deadline = clock() + app::SETTLE_GRACE_DELAY;
        loop {
            drain_stream_meta(state, &mut self.meta);
            let now = clock();
            let remaining = deadline.saturating_duration_since(now);
            if remaining.is_zero() {
                return self.surface_initial(state, now);
            }
            match self.rx.recv_timeout(remaining) {
                Ok(file) => self.pending_files.push(file),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    drain_stream_meta(state, &mut self.meta);
                    self.flush_all(state);
                    state.is_streaming = false;
                    return false;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    drain_stream_meta(state, &mut self.meta);
                    return self.surface_initial(state, clock());
                }
            }
        }
    }

    fn surface_initial(&mut self, state: &mut AppState, now: Instant) -> bool {
        self.gate = app::SettleGate::start_surfaced(now);
        self.flush_files(state);
        state.is_streaming = true;
        state.record_stream_activity_at(now);
        true
    }

    fn poll(&mut self, state: &mut AppState, now: Instant) -> StreamPoll {
        let mut dirty = drain_stream_meta(state, &mut self.meta) && self.gate.is_surfaced();
        if !self.disconnected {
            loop {
                match self.rx.try_recv() {
                    Ok(file) => self.pending_files.push(file),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.disconnected = true;
                        break;
                    }
                }
            }
        }
        if self.disconnected && !self.finalized {
            self.finalized = true;
            drain_stream_meta(state, &mut self.meta);
            self.flush_all(state);
            if let Some(reload) = self.reload.take() {
                state.retain_files_preserving_snapshot(&reload.seen_paths, &reload.snapshot);
                state.refresh_search_matches();
            }
            match self.announce_reload {
                ReloadAnnounce::Background => {
                    state.set_background_status_message("↻ reloaded diff".into());
                }
                ReloadAnnounce::User => {
                    state.set_status_message("↻ reloaded diff".into(), true);
                }
                ReloadAnnounce::Silent => {
                    if state
                        .status_message
                        .as_ref()
                        .is_some_and(|msg| msg.text.starts_with("↻ reloading diff"))
                    {
                        state.status_message = None;
                    }
                }
            }
            if self.pending_files.is_empty() && state.loading_files.is_empty() {
                state.is_streaming = false;
            }
            return StreamPoll::Active(true);
        }

        if self.disconnected && self.pending_files.is_empty() {
            state.is_streaming = false;
            return StreamPoll::Finished;
        }

        if !self.disconnected {
            match self.gate.poll(now, !self.pending_files.is_empty()) {
                app::SettleTick::GraceExpired => {
                    self.flush_files(state);
                    state.is_streaming = true;
                    state.record_stream_activity_at(now);
                    match self.announce_reload {
                        ReloadAnnounce::Background => {
                            state.set_background_status_message("↻ reloading diff...".into());
                        }
                        ReloadAnnounce::User => {
                            state.set_status_message("↻ reloading diff...".into(), true);
                        }
                        ReloadAnnounce::Silent => {}
                    }
                    dirty = true;
                }
                app::SettleTick::CadenceDue => {
                    if self.flush_files(state) {
                        dirty = true;
                    }
                }
                app::SettleTick::Wait => {}
            }
        } else {
            if self.flush_all(state) {
                dirty = true;
            }
            if self.pending_files.is_empty() && state.loading_files.is_empty() {
                state.is_streaming = false;
                dirty = true;
            }
        }

        StreamPoll::Active(dirty)
    }
}

fn drain_stream_meta(state: &mut AppState, stream_meta: &mut Option<StreamMeta>) -> bool {
    let Some(sm) = stream_meta.as_ref() else {
        return false;
    };
    let mut clear_meta = false;
    let changed = match sm {
        StreamMeta::Git(mrx) => match mrx.try_recv() {
            Ok(Ok(meta)) => {
                clear_meta = true;
                state.set_stream_metadata(meta.branch, meta.untracked_skipped);
                if meta.commit_range.is_some() {
                    state.commit_range = meta.commit_range;
                }
                true
            }
            Ok(Err(err)) => {
                clear_meta = true;
                state.set_status_message(err, false);
                true
            }
            Err(TryRecvError::Disconnected) => {
                clear_meta = true;
                false
            }
            Err(TryRecvError::Empty) => false,
        },
        StreamMeta::Diff(drx) => match drx.try_recv() {
            Ok(outcome) => {
                clear_meta = true;
                if let Err(err) = outcome.parse_result {
                    state.set_status_message(format!("corrupt diff: {err}"), false);
                    true
                } else if !outcome.unmatched_pathspecs.is_empty() {
                    let joined = outcome
                        .unmatched_pathspecs
                        .iter()
                        .map(|p| p.to_string_lossy())
                        .collect::<Vec<_>>()
                        .join(", ");
                    state.set_status_message(
                        format!("warning: pathspec not found in diff: {joined}"),
                        false,
                    );
                    true
                } else {
                    false
                }
            }
            Err(TryRecvError::Disconnected) => {
                clear_meta = true;
                false
            }
            Err(TryRecvError::Empty) => false,
        },
    };
    if clear_meta {
        *stream_meta = None;
    }
    changed
}

/// Theme selection passed to [`run_tui`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TuiTheme {
    /// Explicitly resolved theme (CLI flag, config, or environment); skip
    /// in-session OSC 11 probing.
    Resolved(crate::render::DiffuseTheme),
    /// Probe the terminal's background luminance via OSC 11 inside the TUI's
    /// active raw-mode session, starting with the supplied fallback if the
    /// terminal has not replied before frame 0.
    AutoDetect(crate::render::DiffuseTheme),
}

impl TuiTheme {
    fn fallback(self) -> crate::render::DiffuseTheme {
        match self {
            Self::Resolved(theme) | Self::AutoDetect(theme) => theme,
        }
    }

    fn probe_osc11(self) -> bool {
        matches!(self, Self::AutoDetect(_))
    }
}

impl From<crate::render::DiffuseTheme> for TuiTheme {
    fn from(theme: crate::render::DiffuseTheme) -> Self {
        Self::Resolved(theme)
    }
}

fn theme_for_mode(mode: crate::render::theme::TerminalMode) -> crate::render::DiffuseTheme {
    match mode {
        crate::render::theme::TerminalMode::Light => crate::render::DiffuseTheme::light(),
        crate::render::theme::TerminalMode::Dark => crate::render::DiffuseTheme::dark(),
    }
}

fn apply_detected_background_mode(
    state: &mut AppState,
    mode: crate::render::theme::TerminalMode,
    theme_overridden: bool,
) -> bool {
    if theme_overridden {
        return false;
    }
    let detected = theme_for_mode(mode);
    if state.theme == detected {
        return false;
    }
    state.set_theme(detected);
    true
}

/// The terminal surface the interactive run loop drives.
///
/// [`TerminalGuard`] is the production implementation. Tests substitute a
/// synthetic session to drive [`run_session`] without a real terminal.
pub trait Session {
    /// Poll the input source, waiting at most `timeout` for an event.
    fn poll_outcome(&self, timeout: Duration) -> PollOutcome;
    /// Background luminance mode resolved synchronously during terminal
    /// initialization, if an in-session OSC 11 probe succeeded before frame 0.
    fn initial_background_mode(&self) -> Option<crate::render::theme::TerminalMode> {
        None
    }
    /// Current terminal size as `(columns, rows)`.
    fn size(&self) -> (u16, u16);
    /// Render one frame of `state`.
    fn draw_frame(&mut self, state: &mut AppState) -> io::Result<()>;
    /// Release the terminal before running an external program.
    fn suspend(&mut self) -> io::Result<()>;
    /// Reclaim the terminal after an external program exits.
    fn resume(&mut self) -> io::Result<()>;
    /// Write an OSC 52 clipboard-copy escape sequence to the terminal.
    fn write_osc52(&mut self, _text: &str) -> io::Result<()> {
        Ok(())
    }
}

impl Session for TerminalGuard {
    fn poll_outcome(&self, timeout: Duration) -> PollOutcome {
        TerminalGuard::poll_outcome(self, timeout)
    }

    fn initial_background_mode(&self) -> Option<crate::render::theme::TerminalMode> {
        TerminalGuard::initial_background_mode(self)
    }

    fn size(&self) -> (u16, u16) {
        TerminalGuard::size(self)
    }

    fn draw_frame(&mut self, state: &mut AppState) -> io::Result<()> {
        self.draw(|frame| state.render_ratatui_frame(frame))
    }

    fn suspend(&mut self) -> io::Result<()> {
        TerminalGuard::suspend(self)
    }

    fn resume(&mut self) -> io::Result<()> {
        TerminalGuard::resume(self)
    }

    fn write_osc52(&mut self, text: &str) -> io::Result<()> {
        TerminalGuard::write_osc52(self, text)
    }
}

/// Launch and run the interactive TUI application with live streaming file
/// ingestion.
#[allow(clippy::too_many_arguments)]
pub fn run_tui(
    initial_output: PipelineOutput,
    streaming_rx: Option<Receiver<OutputFile>>,
    stream_meta: Option<StreamMeta>,
    spec: ReviewSpec,
    expand_lines: usize,
    theme: impl Into<TuiTheme>,
    show_resolved: bool,
    show_source: bool,
    watch: bool,
    expand_mods: Option<bool>,
    line_num_width: Option<usize>,
    side_by_side: Option<bool>,
) -> io::Result<()> {
    let theme = theme.into();
    let mut guard = TerminalGuard::enter_with_osc11_probe(theme.probe_osc11())?;
    run_session_inner(
        &mut guard,
        initial_output,
        streaming_rx,
        stream_meta,
        spec,
        expand_lines,
        theme.fallback(),
        show_resolved,
        show_source,
        watch,
        expand_mods,
        line_num_width,
        side_by_side,
        Instant::now,
        ExitCleanup::SuspendAndForget,
    )
}

/// Controls teardown behavior after the interactive loop exits normally.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExitCleanup {
    /// Drop `AppState` and background watcher normally (used by library/test
    /// callers that stay alive after [`run_session`] returns).
    Drop,
    /// Restore the terminal immediately and skip recursive heap deallocation
    /// and watcher-thread join because the CLI process is about to exit.
    SuspendAndForget,
}

/// Drive the interactive loop until the user quits or the session reports that
/// its terminal is gone.
#[allow(clippy::too_many_arguments)]
pub fn run_session<S: Session + ?Sized>(
    session: &mut S,
    initial_output: PipelineOutput,
    streaming_rx: Option<Receiver<OutputFile>>,
    stream_meta: Option<StreamMeta>,
    spec: ReviewSpec,
    expand_lines: usize,
    theme: crate::render::DiffuseTheme,
    show_resolved: bool,
    show_source: bool,
    watch: bool,
    expand_mods: Option<bool>,
    line_num_width: Option<usize>,
    side_by_side: Option<bool>,
) -> io::Result<()> {
    run_session_with_clock(
        session,
        initial_output,
        streaming_rx,
        stream_meta,
        spec,
        expand_lines,
        theme,
        show_resolved,
        show_source,
        watch,
        expand_mods,
        line_num_width,
        side_by_side,
        Instant::now,
    )
}

/// Like [`run_session`], but reads the current time from `clock`.
///
/// Production callers pass [`Instant::now`]. Tests can pass a doctored clock
/// (for example a closure returning a fixed `Instant`) to drive grace-period
/// and settle transitions deterministically.
#[allow(clippy::too_many_arguments)]
pub fn run_session_with_clock<S: Session + ?Sized, C: Fn() -> Instant>(
    session: &mut S,
    initial_output: PipelineOutput,
    streaming_rx: Option<Receiver<OutputFile>>,
    stream_meta: Option<StreamMeta>,
    spec: ReviewSpec,
    expand_lines: usize,
    theme: crate::render::DiffuseTheme,
    show_resolved: bool,
    show_source: bool,
    watch: bool,
    expand_mods: Option<bool>,
    line_num_width: Option<usize>,
    side_by_side: Option<bool>,
    clock: C,
) -> io::Result<()> {
    run_session_inner(
        session,
        initial_output,
        streaming_rx,
        stream_meta,
        spec,
        expand_lines,
        theme,
        show_resolved,
        show_source,
        watch,
        expand_mods,
        line_num_width,
        side_by_side,
        clock,
        ExitCleanup::Drop,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_session_inner<S: Session + ?Sized, C: Fn() -> Instant>(
    session: &mut S,
    initial_output: PipelineOutput,
    streaming_rx: Option<Receiver<OutputFile>>,
    mut stream_meta: Option<StreamMeta>,
    spec: ReviewSpec,
    expand_lines: usize,
    theme: crate::render::DiffuseTheme,
    show_resolved: bool,
    show_source: bool,
    watch: bool,
    expand_mods: Option<bool>,
    line_num_width: Option<usize>,
    side_by_side: Option<bool>,
    clock: C,
    exit_cleanup: ExitCleanup,
) -> io::Result<()> {
    let theme = session
        .initial_background_mode()
        .map(theme_for_mode)
        .unwrap_or(theme);
    let (term_w, _) = session.size();
    let mut state = AppState::from_spec(initial_output, spec, theme);
    state = state
        .with_expand_lines(expand_lines)
        .with_show_resolved_notes(show_resolved)
        .with_show_note_source(show_source)
        .with_expand_mods(expand_mods)
        .with_line_num_width(line_num_width);
    let initial_sbs =
        side_by_side.unwrap_or_else(|| state.is_wide_enough_for_side_by_side(term_w as usize));
    state = state
        .with_side_by_side(initial_sbs)
        .with_explicit_side_by_side(side_by_side);
    state.enable_async_on_demand();

    let (fs_tx, fs_rx) = mpsc::channel();
    let mut fs_collector = crate::watcher::FsChangeCollector::new();

    let mut standalone_meta = if streaming_rx.is_none() {
        stream_meta.take()
    } else {
        None
    };
    let mut active_stream = streaming_rx
        .map(|rx| ActiveStream::new(rx, stream_meta, None, clock(), ReloadAnnounce::Silent));
    let mut dirty = false;
    let mut last_size = session.size();
    let mut last_batch_at: Option<Instant> = None;
    let mut theme_overridden = false;

    // Bounded initial settle window: wait up to `SETTLE_GRACE_DELAY` for small
    // repositories to finish streaming completely before drawing frame 0, so
    // fast diffs render in a single clean paint with zero `streaming...` flash.
    // Large repositories that outlive the grace window still present frame 0
    // promptly with `streaming...` and flush further files on a calm cadence.
    if let Some(ref mut stream) = active_stream
        && !stream.settle_initial(&mut state, &clock)
    {
        active_stream = None;
    }
    let mut last_dot = state.streaming_dot();
    let mut clipboard = clipboard::ClipboardSink::new();

    let cur_size = session.size();
    state.adapt_side_by_side_to_width(cur_size.0 as usize);
    session.draw_frame(&mut state)?;

    // Registering the watch walks every directory under the repository, which
    // costs hundreds of milliseconds in a large tree. It runs on a helper
    // thread while the review is already on screen, and the loop adopts the
    // watcher as soon as it is ready.
    let (watcher_tx, watcher_rx) = mpsc::channel();
    let watch_repo_root = (!state.spec.is_range())
        .then(|| state.spec.repo_root().map(std::path::Path::to_path_buf))
        .flatten();
    let watch_notes_path = state
        .spec
        .notes_db_path()
        .filter(|p| !p.as_os_str().is_empty())
        .map(std::path::Path::to_path_buf);
    let mut watcher_rx =
        (watch && (watch_repo_root.is_some() || watch_notes_path.is_some())).then_some(watcher_rx);
    let mut _watcher: Option<crate::watcher::RepoWatcher> = None;
    if watcher_rx.is_some() {
        std::thread::spawn(move || {
            let registered = crate::watcher::RepoWatcher::spawn_with_notes(
                watch_repo_root,
                watch_notes_path,
                fs_tx,
            );
            let _ = watcher_tx.send(registered.ok());
        });
    }

    while !state.should_quit {
        if state.poll_on_demand() {
            dirty = true;
        }
        if state.poll_loading_indicator() {
            dirty = true;
        }
        if state.poll_gap_expand() {
            dirty = true;
        }
        if state.poll_search_scan() {
            dirty = true;
        }

        if _watcher.is_none()
            && let Some(rx) = watcher_rx.as_ref()
            && let Ok(adopted) = rx.try_recv()
        {
            _watcher = adopted;
            watcher_rx = None;
            // Do not re-stream the whole diff just because the watcher became
            // ready: the initial stream already covers every file. Re-streaming
            // here rebuilds the flat view per file (O(N^2)) and freezes the UI.
            // The watcher only reacts to real filesystem events below.
        }

        if _watcher.is_some() {
            while let Ok(change) = fs_rx.try_recv() {
                fs_collector.record(change, Instant::now());
            }

            const FS_DEBOUNCE_WINDOW: Duration = Duration::from_millis(150);
            if let Some(event) = fs_collector.take_debounced(Instant::now(), FS_DEBOUNCE_WINDOW) {
                if state.is_reload_deferred() {
                    match event {
                        crate::watcher::FsEvent::Notes => {
                            fs_collector.pending_notes = true;
                        }
                        crate::watcher::FsEvent::Global => {
                            fs_collector.pending_global = true;
                        }
                        crate::watcher::FsEvent::Paths(paths) => {
                            for p in paths {
                                fs_collector.pending_files.insert(p);
                            }
                        }
                        crate::watcher::FsEvent::DiffAndNotes { diff } => {
                            fs_collector.pending_notes = true;
                            match diff {
                                crate::watcher::FsDiffEvent::Global => {
                                    fs_collector.pending_global = true;
                                }
                                crate::watcher::FsDiffEvent::Paths(paths) => {
                                    for p in paths {
                                        fs_collector.pending_files.insert(p);
                                    }
                                }
                            }
                        }
                    }
                    fs_collector.last_activity = Some(Instant::now() - FS_DEBOUNCE_WINDOW);
                } else {
                    let mut reload_notes = false;
                    let mut diff_action = None;
                    match event {
                        crate::watcher::FsEvent::Notes => {
                            reload_notes = true;
                        }
                        crate::watcher::FsEvent::Paths(paths) => {
                            diff_action = Some(crate::watcher::FsDiffEvent::Paths(paths));
                        }
                        crate::watcher::FsEvent::Global => {
                            diff_action = Some(crate::watcher::FsDiffEvent::Global);
                        }
                        crate::watcher::FsEvent::DiffAndNotes { diff } => {
                            reload_notes = true;
                            diff_action = Some(diff);
                        }
                    }

                    let old_note_files: Vec<PathBuf> = if reload_notes {
                        diffuse_core::notes::note_files_for_repo(
                            &state.notes,
                            state.spec.repo_key(),
                            state.spec.rev_key(),
                        )
                    } else {
                        Vec::new()
                    };
                    let notes_reloaded = if reload_notes {
                        state.reload_notes_from_disk()
                    } else {
                        None
                    };
                    if notes_reloaded.is_some() {
                        dirty = true;
                        // Re-stream only the files touched by added/removed
                        // notes (including unchanged files that gained or lost
                        // a note) instead of reloading the whole repository.
                        let _ = apply_targeted_notes_reload(&mut state, &old_note_files, true);
                    }

                    if let Some(diff) = diff_action {
                        match diff {
                            crate::watcher::FsDiffEvent::Paths(paths) => {
                                let paths: Vec<PathBuf> = if state.spec.paths.is_empty() {
                                    paths
                                } else {
                                    paths
                                        .into_iter()
                                        .filter(|p| {
                                            diffuse_core::pathspecs_match(p, &state.spec.paths)
                                        })
                                        .collect()
                                };
                                if !paths.is_empty() {
                                    match actions::reload_specific_files(&mut state, &paths) {
                                        Ok(n) => {
                                            let msg = format!(
                                                "↻ reloaded diff ({} file{})",
                                                n,
                                                if n == 1 { "" } else { "s" }
                                            );
                                            state.set_background_status_message(msg);
                                            dirty = true;
                                        }
                                        Err(e) => {
                                            state.set_status_message(e, false);
                                            dirty = true;
                                        }
                                    }
                                }
                            }
                            crate::watcher::FsDiffEvent::Global => {
                                if let Some(stream) = ActiveStream::spawn_git_reload(
                                    &mut state,
                                    ReloadAnnounce::Background,
                                    clock(),
                                ) {
                                    active_stream = Some(stream);
                                }
                            }
                        }
                    }
                }
            }
        }

        if state.pending_force_reload {
            state.pending_force_reload = false;
            if let Some(stream) =
                ActiveStream::spawn_git_reload(&mut state, ReloadAnnounce::User, clock())
            {
                active_stream = Some(stream);
            }
        }

        if let Some(previously) = state.pending_notes_reload.take()
            && apply_targeted_notes_reload(&mut state, &previously, false)
        {
            dirty = true;
        }

        if let Some(ref mut stream) = active_stream {
            let pr = stream.poll(&mut state, clock());
            match pr {
                StreamPoll::Active(changed) => {
                    if changed {
                        dirty = true;
                    }
                }
                StreamPoll::Finished => {
                    active_stream = None;
                    dirty = true;
                }
            }
        } else if drain_stream_meta(&mut state, &mut standalone_meta) {
            dirty = true;
        }

        if state.is_streaming || state.is_expanding_gaps_visible() {
            let cur_dot = state.streaming_dot();
            if cur_dot != last_dot {
                dirty = true;
                last_dot = cur_dot;
            }
        }

        let has_active_timers = active_stream.is_some()
            || !state.loading_files.is_empty()
            || state.has_pending_gap_expand()
            || state.has_pending_search_work();

        let size = session.size();
        if size != last_size {
            dirty = true;
            last_size = size;
            state.screen_height = size.1 as usize;
            state.terminal_width = size.0 as usize;
            state.adapt_side_by_side_to_width(size.0 as usize);
        }

        if state.poll_status_expiry(clock()) {
            dirty = true;
        }

        if dirty {
            let cur_size = session.size();
            state.adapt_side_by_side_to_width(cur_size.0 as usize);
            session.draw_frame(&mut state)?;
            dirty = false;
        }

        let poll_duration = if has_active_timers || state.is_streaming {
            Duration::from_millis(20)
        } else {
            Duration::from_millis(100)
        };

        match session.poll_outcome(poll_duration) {
            PollOutcome::Event(event) => {
                let batch_started = Instant::now();
                let since_last_batch_us = last_batch_at
                    .map(|prev| batch_started.duration_since(prev).as_micros() as u64)
                    .unwrap_or(0);
                last_batch_at = Some(batch_started);

                let mut batch = Vec::with_capacity(8);
                let mut raw_events = 1usize;
                event::push_coalesced_event(&mut batch, event);
                loop {
                    match session.poll_outcome(Duration::ZERO) {
                        PollOutcome::Event(next_event) => {
                            raw_events += 1;
                            event::push_coalesced_event(&mut batch, next_event);
                        }
                        PollOutcome::BackgroundMode(mode) => {
                            if apply_detected_background_mode(&mut state, mode, theme_overridden) {
                                dirty = true;
                            }
                        }
                        PollOutcome::Idle => break,
                        PollOutcome::Disconnected => {
                            state.should_quit = true;
                            break;
                        }
                    }
                }
                let coalesced_events = batch.len();
                let prev_theme = state.theme;
                let handled = event::dispatch_event_batch(&mut state, batch);
                if let Some(text) = state.take_pending_clipboard() {
                    clipboard.copy(&text, |s| session.write_osc52(s));
                }
                if state.theme != prev_theme {
                    theme_overridden = true;
                }
                tracing::debug!(
                    raw_events,
                    coalesced_events,
                    handled,
                    since_last_batch_us,
                    dispatch_us = batch_started.elapsed().as_micros() as u64,
                    scroll = state.scroll,
                    row_idx = state.row_idx,
                    "tui_event_batch"
                );
                if handled {
                    dirty = true;
                }
            }
            PollOutcome::BackgroundMode(mode) => {
                if apply_detected_background_mode(&mut state, mode, theme_overridden) {
                    dirty = true;
                }
            }
            PollOutcome::Idle => {}
            PollOutcome::Disconnected => {
                // The session's terminal is gone (closed pty, hung-up
                // multiplexer pane). Leaving the loop restores the terminal
                // and exits instead of spinning on a dead descriptor.
                state.should_quit = true;
            }
        }

        if let Some(req) = state.pending_editor.take() {
            let repo_root = state
                .spec
                .repo_root()
                .map(std::path::Path::to_path_buf)
                .unwrap_or_default();
            let _ = session.suspend();
            let _ = editor::open_editor(&req.file, req.line, req.range, &repo_root);
            let _ = session.resume();
            let _ = actions::reload_diff(&mut state);
            dirty = true;
        }
    }

    if exit_cleanup == ExitCleanup::SuspendAndForget {
        let _ = session.suspend();
        // Process exit is imminent: skip recursive frees of diff rows/runs and
        // synchronous watcher-thread teardown so the OS reclaims pages and
        // descriptors immediately.
        std::mem::forget((state, _watcher, active_stream));
    }

    Ok(())
}

/// Launch and run the interactive TUI application with static output.
pub fn run_interactive_tui(
    output: PipelineOutput,
    spec: ReviewSpec,
    theme: crate::render::DiffuseTheme,
) -> io::Result<()> {
    run_tui(
        output,
        None,
        None,
        spec,
        DEFAULT_EXPAND_LINES,
        theme,
        false,
        false,
        false,
        Some(false),
        None,
        None,
    )
}

#[cfg(test)]
mod stream_reload_tests {
    use super::*;
    use crate::{
        app::{AppState, temp_notes_path},
        core::{PipelineOptions, pipeline::run_pipeline_full},
        render::DiffuseTheme,
    };

    fn pipeline_files(diff: &str) -> Vec<OutputFile> {
        run_pipeline_full(diff, None, None, PipelineOptions::default()).files
    }

    fn diff_for(path: &str, old: &str, new: &str) -> String {
        format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,1 +1,1 @@\n-{old}\n+{new}\n"
        )
    }

    fn reload_stream(state: &mut AppState) -> ActiveStream {
        let (tx, rx) = mpsc::channel();
        drop(tx);
        ActiveStream::new(
            rx,
            None,
            Some(ReloadTracking {
                snapshot: state.capture_cursor_snapshot(),
                seen_paths: HashSet::new(),
            }),
            Instant::now(),
            ReloadAnnounce::Background,
        )
    }

    #[test]
    fn flush_reload_batch_stages_and_rebuilds_once() {
        let initial = format!(
            "{}{}",
            diff_for("a.rs", "fn old_a() {}", "fn new_a() {}"),
            diff_for("b.rs", "fn old_b() {}", "fn new_b() {}"),
        );
        let mut state = AppState::new(
            PipelineOutput {
                files: pipeline_files(&initial),
                branch: "main".into(),
                untracked_skipped: Vec::new(),
            },
            "test".into(),
            temp_notes_path(),
            DiffuseTheme::dark(),
        );
        let mut stream = reload_stream(&mut state);
        let updated_a =
            pipeline_files(&diff_for("a.rs", "fn old_a() {}", "fn v2_a() {}")).remove(0);
        let new_c = OutputFile {
            path: PathBuf::from("c.rs"),
            status: "untracked".into(),
            ..Default::default()
        };
        stream.pending_files = vec![updated_a, new_c];

        assert!(stream.flush_files(&mut state));

        let paths: Vec<String> = state
            .active_output()
            .files
            .iter()
            .map(|f| f.path.to_string_lossy().into_owned())
            .collect();
        assert_eq!(paths, vec!["a.rs", "b.rs", "c.rs"]);
        assert!(state.collapsed_files.contains(&2));
        let a_text: String = state.active_output().files[0]
            .iter_rows()
            .map(|r| r.text())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            a_text.contains("v2_a"),
            "reloaded content must replace the old file rows: {a_text}"
        );
        assert!(
            state.flat.iter().any(|r| state.row_of(r).is_some()),
            "flat view must be rebuilt for the staged batch"
        );
        let seen = &stream.reload.as_ref().unwrap().seen_paths;
        assert!(seen.contains(&PathBuf::from("a.rs")));
        assert!(seen.contains(&PathBuf::from("c.rs")));
    }

    #[test]
    fn flush_reload_respects_expanded_mods() {
        let initial = diff_for("a.rs", "fn old_a() {}", "fn new_a() {}");
        let mut state = AppState::new(
            PipelineOutput {
                files: pipeline_files(&initial),
                branch: "main".into(),
                untracked_skipped: Vec::new(),
            },
            "test".into(),
            temp_notes_path(),
            DiffuseTheme::dark(),
        )
        .with_expand_mods(Some(true));
        let mut stream = reload_stream(&mut state);
        stream.pending_files = pipeline_files(&diff_for("a.rs", "fn old_a() {}", "fn v3_a() {} "));

        assert!(stream.flush_files(&mut state));
        let a_text: String = state.active_output().files[0]
            .iter_rows()
            .map(|r| r.text())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(a_text.contains("v3_a"));
        assert!(
            !state.expanded_mods.is_empty(),
            "expanded mods must be repopulated after the batch rebuild"
        );
    }

    #[test]
    fn stream_finished_clears_streaming_after_final_flush() {
        let mut state = AppState::new(
            PipelineOutput {
                files: Vec::new(),
                branch: "main".into(),
                untracked_skipped: Vec::new(),
            },
            "test".into(),
            temp_notes_path(),
            DiffuseTheme::dark(),
        );
        state.is_streaming = true;
        let (tx, rx) = mpsc::channel();
        let mut stream = ActiveStream::new(rx, None, None, Instant::now(), ReloadAnnounce::Silent);
        drop(tx);
        stream.pending_files = pipeline_files(&diff_for("a.rs", "fn one() {}", "fn two() {}"));
        assert!(matches!(
            stream.poll(&mut state, Instant::now()),
            StreamPoll::Active(true)
        ));
        assert!(stream.pending_files.is_empty());
        assert!(!state.is_streaming);
        assert!(matches!(
            stream.poll(&mut state, Instant::now()),
            StreamPoll::Finished
        ));
        assert!(!state.is_streaming);
    }

    fn reload_state(path: &str, old: &str, new: &str) -> AppState {
        AppState::new(
            PipelineOutput {
                files: pipeline_files(&diff_for(path, old, new)),
                branch: "main".into(),
                untracked_skipped: Vec::new(),
            },
            "test".into(),
            temp_notes_path(),
            DiffuseTheme::dark(),
        )
    }

    fn reloading_stream(
        state: &mut AppState,
        rx: Receiver<OutputFile>,
        started_at: Instant,
    ) -> ActiveStream {
        ActiveStream::new(
            rx,
            None,
            Some(ReloadTracking {
                snapshot: state.capture_cursor_snapshot(),
                seen_paths: HashSet::new(),
            }),
            started_at,
            ReloadAnnounce::Background,
        )
    }

    #[test]
    fn reload_settling_before_grace_does_not_flash_streaming_indicator() {
        let mut state = reload_state("a.rs", "fn old_a() {}", "fn new_a() {}");
        let (tx, rx) = mpsc::channel();
        let t0 = Instant::now();
        let mut stream = reloading_stream(&mut state, rx, t0);
        tx.send(pipeline_files(&diff_for("a.rs", "fn old_a() {}", "fn v2_a() {}")).remove(0))
            .unwrap();
        drop(tx);

        // A poll inside the grace window settles the completed stream without
        // surfacing the transient reloading indicator.
        let polled = stream.poll(&mut state, t0 + Duration::from_millis(10));
        assert!(matches!(polled, StreamPoll::Active(true)));
        assert!(!state.is_streaming);
        assert_eq!(
            state.status_message.as_ref().map(|m| m.text.as_str()),
            Some("↻ reloaded diff")
        );
        assert!(matches!(
            stream.poll(&mut state, t0 + Duration::from_millis(20)),
            StreamPoll::Finished
        ));
    }

    #[test]
    fn reload_outliving_grace_surfaces_reloading_indicator() {
        let mut state = reload_state("a.rs", "fn old_a() {}", "fn new_a() {}");
        let (tx, rx) = mpsc::channel();
        let t0 = Instant::now();
        let mut stream = reloading_stream(&mut state, rx, t0);

        // Inside the grace window nothing surfaces.
        assert!(matches!(
            stream.poll(&mut state, t0 + Duration::from_millis(10)),
            StreamPoll::Active(false)
        ));
        assert!(!state.is_streaming);
        assert!(state.status_message.is_none());

        // At the grace boundary the reloading indicator and streaming flag
        // surface.
        assert!(matches!(
            stream.poll(&mut state, t0 + app::SETTLE_GRACE_DELAY),
            StreamPoll::Active(true)
        ));
        assert!(state.is_streaming);
        assert_eq!(
            state.status_message.as_ref().map(|m| m.text.as_str()),
            Some("↻ reloading diff...")
        );

        // Completing the stream replaces the indicator with the completion
        // badge.
        tx.send(pipeline_files(&diff_for("a.rs", "fn old_a() {}", "fn v3_a() {}")).remove(0))
            .unwrap();
        drop(tx);
        stream.poll(
            &mut state,
            t0 + app::SETTLE_GRACE_DELAY + Duration::from_millis(10),
        );
        assert!(!state.is_streaming);
        assert_eq!(
            state.status_message.as_ref().map(|m| m.text.as_str()),
            Some("↻ reloaded diff")
        );
    }

    #[test]
    fn background_reload_preserves_active_user_action_message() {
        let mut state = reload_state("a.rs", "fn old_a() {}", "fn new_a() {}");
        let t0 = Instant::now();
        state.set_status_message_at("undid discard hunk".into(), true, t0);

        // Background reload completing while the user-action message is still
        // unexpired must update the diff without clobbering the message.
        let (tx, rx) = mpsc::channel();
        let mut bg = reloading_stream(&mut state, rx, t0);
        tx.send(pipeline_files(&diff_for("a.rs", "fn old_a() {}", "fn v2_a() {}")).remove(0))
            .unwrap();
        drop(tx);
        bg.poll(&mut state, t0 + Duration::from_millis(200));
        assert_eq!(
            state.status_message.as_ref().map(|m| m.text.as_str()),
            Some("undid discard hunk")
        );
        assert!(state.status_message.as_ref().unwrap().is_user_action);

        // After the user-action TTL expires, a background reload displays.
        state.set_background_status_message_at(
            "↻ reloaded diff".into(),
            t0 + AppState::STATUS_OK_TTL,
        );
        assert_eq!(
            state.status_message.as_ref().map(|m| m.text.as_str()),
            Some("↻ reloaded diff")
        );
        assert!(!state.status_message.as_ref().unwrap().is_user_action);

        // An explicit user force-reload always replaces any active message.
        state.set_status_message_at("undid stage hunk".into(), true, t0);
        let (tx2, rx2) = mpsc::channel();
        let mut user = ActiveStream::new(
            rx2,
            None,
            Some(ReloadTracking {
                snapshot: state.capture_cursor_snapshot(),
                seen_paths: HashSet::new(),
            }),
            t0,
            ReloadAnnounce::User,
        );
        tx2.send(pipeline_files(&diff_for("a.rs", "fn old_a() {}", "fn v3_a() {}")).remove(0))
            .unwrap();
        drop(tx2);
        user.poll(&mut state, t0 + Duration::from_millis(50));
        assert_eq!(
            state.status_message.as_ref().map(|m| m.text.as_str()),
            Some("↻ reloaded diff")
        );
        assert!(state.status_message.as_ref().unwrap().is_user_action);
    }
}
