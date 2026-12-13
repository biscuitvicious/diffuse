//! Native Diffuse Interactive TUI Engine.

pub use diffuse_core as core;
pub use diffuse_render as render;
pub use diffuse_render::ColorExt;
pub use diffuse_syntax as syntax;

pub mod actions;
pub mod app;
pub mod command;
pub mod editor;
pub mod event;
pub mod file_browser;
pub mod finder;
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
pub use terminal::{PollOutcome, TerminalGuard};
pub use types::{
    CursorSnapshot, FlatRow, FlatRowKind, HunkExpandIcon, HunkMeta, HunkStart, LineNumTracking,
    ModRowKey, Selection, StickyHeaderInfo, StickyHunkInfo,
};

use std::{
    collections::HashSet,
    io,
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
fn affected_notes_files(state: &AppState, previously: &[String]) -> Vec<String> {
    let mut affected: HashSet<String> = diffuse_core::notes::note_files_for_repo(
        &state.notes,
        state.spec.repo_key(),
        state.spec.rev_key(),
    )
    .into_iter()
    .collect();
    for p in previously {
        affected.insert(p.clone());
    }
    for f in &state.output.files {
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
fn apply_targeted_notes_reload(state: &mut AppState, previously: &[String]) -> bool {
    if state.spec.git_subject().is_none() {
        return false;
    }
    let paths = affected_notes_files(state, previously);
    if paths.is_empty() {
        return false;
    }
    match crate::actions::reload_specific_files(state, &paths) {
        Ok(n) => {
            if n > 0 {
                state.set_status_message(
                    format!(
                        "↻ notes updated ({} file{})",
                        n,
                        if n == 1 { "" } else { "s" }
                    ),
                    true,
                );
            }
            true
        }
        Err(e) => {
            state.set_status_message(e, false);
            true
        }
    }
}

fn trigger_streaming_reload(
    state: &mut AppState,
    streaming_rx: &mut Option<Receiver<OutputFile>>,
    stream_meta: &mut Option<StreamMeta>,
    streaming_active: &mut bool,
    reload_snapshot: &mut Option<CursorSnapshot>,
    reload_seen_paths: &mut Option<HashSet<String>>,
    announce: bool,
) {
    let Some((repo_root, compare)) = state.spec.git_subject() else {
        return;
    };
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

    *streaming_rx = Some(consumer.into_receiver());
    *stream_meta = Some(StreamMeta::Git(new_meta_rx));
    *streaming_active = true;

    // Snapshot cursor anchor and screen position to avoid jumping or blanking
    *reload_snapshot = Some(state.capture_cursor_snapshot());
    *reload_seen_paths = Some(HashSet::new());

    // Light up streaming indicator without blanking screen content
    state.is_streaming = true;
    state.record_stream_activity();
    if announce {
        state.set_status_message("↻ reloading diff...".into(), true);
    }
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
    /// Poll timeout used when draining queued input bursts.
    fn drain_poll_timeout(&self) -> Duration {
        Duration::ZERO
    }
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
}

impl Session for TerminalGuard {
    fn poll_outcome(&self, timeout: Duration) -> PollOutcome {
        TerminalGuard::poll_outcome(self, timeout)
    }

    fn drain_poll_timeout(&self) -> Duration {
        TerminalGuard::drain_poll_timeout(self)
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
    run_session(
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
    )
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

    let mut streaming_rx = streaming_rx;
    let mut stream_meta = stream_meta;
    let mut reload_snapshot: Option<CursorSnapshot> = None;
    let mut reload_seen_paths: Option<HashSet<String>> = None;
    if streaming_rx.is_some() {
        state.is_streaming = true;
    }
    let mut streaming_active = streaming_rx.is_some();
    let mut dirty = false;
    let mut last_size = session.size();
    let mut last_dot = state.streaming_dot();
    let mut last_batch_at: Option<Instant> = None;
    let mut theme_overridden = false;

    // Present the first frame before any work whose cost scales with the
    // repository: ingesting a streamed file and registering the filesystem
    // watcher each walk content of unbounded size, and either can hold the
    // first paint back by hundreds of milliseconds in a large tree.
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

        if _watcher.is_none()
            && let Some(rx) = watcher_rx.as_ref()
            && let Ok(adopted) = rx.try_recv()
        {
            _watcher = adopted;
            watcher_rx = None;
            // The registration walk descends the tree one directory at a time.
            // A change made in a directory that was not yet watched produced no
            // event, and the diff that started before the walk cannot contain
            // it. Rebuilding the diff now that every directory is watched
            // closes that gap; anything later is delivered as an event. The
            // rebuild is silent, because nothing the user did caused it.
            trigger_streaming_reload(
                &mut state,
                &mut streaming_rx,
                &mut stream_meta,
                &mut streaming_active,
                &mut reload_snapshot,
                &mut reload_seen_paths,
                false,
            );
            dirty = true;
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

                    let old_note_files: Vec<String> = if reload_notes {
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
                        let _ = apply_targeted_notes_reload(&mut state, &old_note_files);
                    }

                    if let Some(diff) = diff_action {
                        match diff {
                            crate::watcher::FsDiffEvent::Paths(paths) => {
                                let paths: Vec<String> = if state.spec.paths.is_empty() {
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
                                                "↻ live reload ({} file{})",
                                                n,
                                                if n == 1 { "" } else { "s" }
                                            );
                                            state.set_status_message(msg, true);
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
                                trigger_streaming_reload(
                                    &mut state,
                                    &mut streaming_rx,
                                    &mut stream_meta,
                                    &mut streaming_active,
                                    &mut reload_snapshot,
                                    &mut reload_seen_paths,
                                    true,
                                );
                                dirty = true;
                            }
                        }
                    }
                }
            }
        }

        if state.pending_force_reload {
            state.pending_force_reload = false;
            trigger_streaming_reload(
                &mut state,
                &mut streaming_rx,
                &mut stream_meta,
                &mut streaming_active,
                &mut reload_snapshot,
                &mut reload_seen_paths,
                true,
            );
            dirty = true;
        }

        if let Some(previously) = state.pending_notes_reload.take()
            && apply_targeted_notes_reload(&mut state, &previously)
        {
            dirty = true;
        }

        if let Some(ref sm) = stream_meta {
            match sm {
                StreamMeta::Git(mrx) => match mrx.try_recv() {
                    Ok(Ok(meta)) => {
                        state.output.branch = meta.branch;
                        state.output.untracked_skipped = meta.untracked_skipped;
                        if meta.commit_range.is_some() {
                            state.commit_range = meta.commit_range;
                        }
                        dirty = true;
                    }
                    Ok(Err(err)) => {
                        state.set_status_message(err, false);
                        dirty = true;
                    }
                    Err(_) => {}
                },
                StreamMeta::Diff(drx) => {
                    if let Ok(outcome) = drx.try_recv() {
                        if let Err(err) = outcome.parse_result {
                            state.set_status_message(format!("corrupt diff: {err}"), false);
                            dirty = true;
                        } else if !outcome.unmatched_pathspecs.is_empty() {
                            let joined = outcome.unmatched_pathspecs.join(", ");
                            state.set_status_message(
                                format!("warning: pathspec not found in diff: {joined}"),
                                false,
                            );
                            dirty = true;
                        }
                    }
                }
            }
        }

        if streaming_active && let Some(ref rx) = streaming_rx {
            loop {
                match rx.try_recv() {
                    Ok(file) => {
                        if let (Some(snapshot), Some(seen)) =
                            (&reload_snapshot, &mut reload_seen_paths)
                        {
                            seen.insert(file.path.clone());
                            state.replace_or_insert_file(file, snapshot);
                        } else {
                            state.append_file(file);
                        }
                        dirty = true;
                    }
                    Err(TryRecvError::Empty) => {
                        break;
                    }
                    Err(TryRecvError::Disconnected) => {
                        streaming_active = false;
                        if state.loading_files.is_empty() {
                            state.is_streaming = false;
                        }
                        if let (Some(snapshot), Some(seen)) =
                            (reload_snapshot.take(), reload_seen_paths.take())
                        {
                            state.output.files.retain(|f| seen.contains(&f.path));
                            if state.output.files.is_empty() {
                                let empty_out = diffuse_core::wire::PipelineOutput {
                                    files: Vec::new(),
                                    branch: state.output.branch.clone(),
                                    untracked_skipped: state.output.untracked_skipped.clone(),
                                };
                                state.reload(empty_out);
                            } else {
                                state.rebuild_flat_preserving_snapshot(&snapshot);
                            }
                        }
                        if state
                            .status_message
                            .as_ref()
                            .is_some_and(|(msg, _, _)| msg.starts_with("↻ reloading diff"))
                        {
                            state.status_message = None;
                        }
                        dirty = true;
                        break;
                    }
                }
            }
        }

        let is_any_streaming = streaming_active || !state.loading_files.is_empty();
        if is_any_streaming {
            let cur_dot = state.streaming_dot();
            if cur_dot != last_dot {
                dirty = true;
                last_dot = cur_dot;
            }
        }

        let size = session.size();
        if size != last_size {
            dirty = true;
            last_size = size;
            state.screen_height = size.1 as usize;
            state.terminal_width = size.0 as usize;
            state.adapt_side_by_side_to_width(size.0 as usize);
        }

        if state.poll_status_expiry(std::time::Instant::now()) {
            dirty = true;
        }

        if dirty {
            let cur_size = session.size();
            state.adapt_side_by_side_to_width(cur_size.0 as usize);
            session.draw_frame(&mut state)?;
            dirty = false;
        }

        let poll_duration = if is_any_streaming {
            Duration::from_millis(20)
        } else {
            Duration::from_millis(100)
        };

        let drain_timeout = session.drain_poll_timeout();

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
                    match session.poll_outcome(drain_timeout) {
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
