use ratatui::{
    Terminal,
    backend::TestBackend,
    layout::Rect,
    widgets::{Block, Borders, Paragraph},
};

#[test]
fn test_ratatui_test_backend_draw() {
    let backend = TestBackend::new(40, 10);
    let mut terminal = Terminal::new(backend).unwrap();

    terminal
        .draw(|f| {
            let size = f.area();
            assert_eq!(size, Rect::new(0, 0, 40, 10));
            let p = Paragraph::new("diffuse review").block(Block::default().borders(Borders::ALL));
            f.render_widget(p, size);
        })
        .unwrap();

    let buffer = terminal.backend().buffer();
    assert_eq!(buffer[(1, 1)].symbol(), "d");
}

use std::{io, time::Duration};

use crossterm::event::Event;

use super::{CountingWriter, PollOutcome, classify_poll};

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
    // A hung-up descriptor never blocks: poll reports "no event" immediately
    // instead of waiting out the timeout, which would spin the render loop.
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
    use super::BackendKind;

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
fn test_termina_mode_sequences_skip_hover_1003() {
    use super::{write_termina_enter_modes, write_termina_leave_modes};

    let mut enter = Vec::new();
    write_termina_enter_modes(&mut enter).unwrap();
    let enter_s = String::from_utf8(enter).unwrap();
    assert!(enter_s.contains("\x1b[?1049h"));
    assert!(enter_s.contains("\x1b[?1000h"));
    assert!(enter_s.contains("\x1b[?1002h"));
    assert!(enter_s.contains("\x1b[?1006h"));
    assert!(enter_s.contains("\x1b[?2004h"));
    assert!(enter_s.contains("\x1b[?25l"));
    assert!(
        !enter_s.contains("1003"),
        "termina mode setup must not enable noisy AnyEventMouse (1003) hover tracking"
    );

    let mut leave = Vec::new();
    write_termina_leave_modes(&mut leave).unwrap();
    let leave_s = String::from_utf8(leave).unwrap();
    assert!(leave_s.contains("\x1b[?2026l"));
    assert!(leave_s.contains("\x1b[?1049l"));
    assert!(leave_s.contains("\x1b[?25h"));
}

#[test]
fn test_convert_termina_event_covers_keys_mouse_and_ignored_events() {
    use crossterm::event::{
        KeyCode as CtCode, KeyEventKind as CtKind, KeyModifiers as CtMod, MouseButton as CtBtn,
        MouseEventKind as CtMouseKind,
    };
    use ratatui::termina::{
        WindowSize as TermSize,
        escape::csi::{Csi, Mode},
        event::{
            Event as TEvent, KeyCode as TCode, KeyEvent as TKey, KeyEventKind as TKind,
            KeyEventState as TState, MediaKeyCode, ModifierKeyCode, Modifiers as TMod,
            MouseButton as TBtn, MouseEvent as TMouse, MouseEventKind as TMouseKind,
        },
    };

    use super::termina_input::convert_termina_event;

    // Key press + modifiers + repeat vs ignored release
    let all_mods = TMod::SHIFT | TMod::CONTROL | TMod::ALT | TMod::SUPER | TMod::HYPER | TMod::META;
    let press = convert_termina_event(TEvent::Key(TKey {
        code: TCode::Char('j'),
        kind: TKind::Press,
        modifiers: all_mods,
        state: TState::NONE,
    }))
    .unwrap();
    let Event::Key(k) = press else {
        panic!("expected key")
    };
    assert_eq!(k.code, CtCode::Char('j'));
    assert_eq!(k.kind, CtKind::Press);
    assert_eq!(
        k.modifiers,
        CtMod::SHIFT | CtMod::CONTROL | CtMod::ALT | CtMod::SUPER | CtMod::HYPER | CtMod::META
    );

    let repeat = convert_termina_event(TEvent::Key(TKey {
        code: TCode::PageDown,
        kind: TKind::Repeat,
        modifiers: TMod::NONE,
        state: TState::NONE,
    }))
    .unwrap();
    assert!(matches!(
        repeat,
        Event::Key(ke) if ke.code == CtCode::PageDown && ke.kind == CtKind::Repeat
    ));

    assert!(
        convert_termina_event(TEvent::Key(TKey {
            code: TCode::Char('j'),
            kind: TKind::Release,
            modifiers: TMod::NONE,
            state: TState::NONE,
        }))
        .is_none(),
        "key release must be ignored"
    );

    // Exhaustive mapped key codes
    for (tcode, ctcode) in [
        (TCode::Enter, CtCode::Enter),
        (TCode::Backspace, CtCode::Backspace),
        (TCode::Tab, CtCode::Tab),
        (TCode::Escape, CtCode::Esc),
        (TCode::Left, CtCode::Left),
        (TCode::Right, CtCode::Right),
        (TCode::Up, CtCode::Up),
        (TCode::Down, CtCode::Down),
        (TCode::Home, CtCode::Home),
        (TCode::End, CtCode::End),
        (TCode::BackTab, CtCode::BackTab),
        (TCode::PageUp, CtCode::PageUp),
        (TCode::Insert, CtCode::Insert),
        (TCode::Delete, CtCode::Delete),
        (TCode::Function(3), CtCode::F(3)),
        (TCode::Null, CtCode::Null),
    ] {
        let ev = convert_termina_event(TEvent::Key(TKey::new(tcode, TMod::NONE))).unwrap();
        assert!(matches!(ev, Event::Key(ke) if ke.code == ctcode));
    }

    // Ignored key codes
    for ignored in [
        TCode::CapsLock,
        TCode::Modifier(ModifierKeyCode::LeftShift),
        TCode::Media(MediaKeyCode::Play),
    ] {
        assert!(convert_termina_event(TEvent::Key(TKey::new(ignored, TMod::NONE))).is_none());
    }

    // Mouse kinds & buttons
    for (tkind, ctkind) in [
        (TMouseKind::Down(TBtn::Left), CtMouseKind::Down(CtBtn::Left)),
        (TMouseKind::Up(TBtn::Right), CtMouseKind::Up(CtBtn::Right)),
        (
            TMouseKind::Drag(TBtn::Middle),
            CtMouseKind::Drag(CtBtn::Middle),
        ),
        (TMouseKind::Moved, CtMouseKind::Moved),
        (TMouseKind::ScrollDown, CtMouseKind::ScrollDown),
        (TMouseKind::ScrollUp, CtMouseKind::ScrollUp),
        (TMouseKind::ScrollLeft, CtMouseKind::ScrollLeft),
        (TMouseKind::ScrollRight, CtMouseKind::ScrollRight),
    ] {
        let ev = convert_termina_event(TEvent::Mouse(TMouse {
            kind: tkind,
            column: 12,
            row: 34,
            modifiers: TMod::SHIFT,
        }))
        .unwrap();
        assert!(matches!(
            ev,
            Event::Mouse(m)
                if m.kind == ctkind
                    && m.column == 12
                    && m.row == 34
                    && m.modifiers == CtMod::SHIFT
        ));
    }

    // Wrapped u16::MAX from termina 0.3.3 `0u16 - 1` SGR mouse underflow clamps
    // to 0.
    let underflow = convert_termina_event(TEvent::Mouse(TMouse {
        kind: TMouseKind::Drag(TBtn::Left),
        column: u16::MAX,
        row: u16::MAX,
        modifiers: TMod::NONE,
    }))
    .unwrap();
    assert!(matches!(
        underflow,
        Event::Mouse(m) if m.column == 0 && m.row == 0
    ));

    // Resize, Focus, Paste, and ignored CSI reply
    assert_eq!(
        convert_termina_event(TEvent::WindowResized(TermSize {
            cols: 120,
            rows: 40,
            pixel_width: None,
            pixel_height: None,
        })),
        Some(Event::Resize(120, 40))
    );
    assert_eq!(
        convert_termina_event(TEvent::FocusIn),
        Some(Event::FocusGained)
    );
    assert_eq!(
        convert_termina_event(TEvent::FocusOut),
        Some(Event::FocusLost)
    );
    assert_eq!(
        convert_termina_event(TEvent::Paste("hi".into())),
        Some(Event::Paste("hi".into()))
    );
    assert!(
        convert_termina_event(TEvent::Csi(Csi::Mode(Mode::ResetMode(
            ratatui::termina::escape::csi::TerminalMode::Code(
                ratatui::termina::escape::csi::TerminalModeCode::Insert
            )
        ))))
        .is_none()
    );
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

    use super::CountingTerminaTerminal;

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
fn test_extract_termina_osc11_mode_covers_light_dark_query_and_non_bg() {
    use diffuse_render::theme::TerminalMode;
    use ratatui::termina::{
        escape::osc::{ColorOrQuery, DynamicColorNumber, Osc},
        event::Event as TEvent,
        style::RgbColor,
    };

    use super::termina_input::extract_termina_osc11_mode;

    assert_eq!(
        extract_termina_osc11_mode(&TEvent::Osc(Osc::ChangeDynamicColors(
            DynamicColorNumber::TextBackgroundColor,
            vec![ColorOrQuery::Color(RgbColor::new(250, 250, 250))],
        ))),
        Some(TerminalMode::Light)
    );
    assert_eq!(
        extract_termina_osc11_mode(&TEvent::Osc(Osc::ChangeDynamicColors(
            DynamicColorNumber::TextBackgroundColor,
            vec![ColorOrQuery::Color(RgbColor::new(28, 28, 31))],
        ))),
        Some(TerminalMode::Dark)
    );
    assert_eq!(
        extract_termina_osc11_mode(&TEvent::Osc(Osc::ChangeDynamicColors(
            DynamicColorNumber::TextBackgroundColor,
            vec![ColorOrQuery::Query],
        ))),
        None
    );
    assert_eq!(
        extract_termina_osc11_mode(&TEvent::Osc(Osc::ChangeDynamicColors(
            DynamicColorNumber::TextForegroundColor,
            vec![ColorOrQuery::Color(RgbColor::new(255, 255, 255))],
        ))),
        None
    );
    assert_eq!(extract_termina_osc11_mode(&TEvent::FocusIn), None);
}

#[test]
fn test_capture_backend_tracks_cursor_requests() {
    use ratatui::{
        backend::{Backend, ClearType},
        layout::{Position, Size},
    };

    use super::CaptureBackend;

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
