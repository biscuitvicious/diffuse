//! Translation from `termina` typed terminal events to the canonical
//! `crossterm::event::Event` model consumed by `diffuse-tui`.

use crossterm::event::{
    Event as CtEvent, KeyCode as CtKeyCode, KeyEvent as CtKeyEvent, KeyEventKind as CtKeyEventKind,
    KeyEventState as CtKeyEventState, KeyModifiers as CtModifiers, MouseButton as CtMouseButton,
    MouseEvent as CtMouseEvent, MouseEventKind as CtMouseEventKind,
};
use diffuse_render::theme::{TerminalMode, classify_luminance};
use ratatui::termina::{
    escape::osc::{ColorOrQuery, DynamicColorNumber, Osc},
    event::{
        Event as TermEvent, KeyCode as TermKeyCode, KeyEvent as TermKeyEvent,
        KeyEventKind as TermKeyEventKind, Modifiers as TermModifiers,
        MouseButton as TermMouseButton, MouseEvent as TermMouseEvent,
        MouseEventKind as TermMouseEventKind,
    },
};

fn convert_modifiers(mods: TermModifiers) -> CtModifiers {
    let mut out = CtModifiers::NONE;
    if mods.contains(TermModifiers::SHIFT) {
        out |= CtModifiers::SHIFT;
    }
    if mods.contains(TermModifiers::CONTROL) {
        out |= CtModifiers::CONTROL;
    }
    if mods.contains(TermModifiers::ALT) {
        out |= CtModifiers::ALT;
    }
    if mods.contains(TermModifiers::SUPER) {
        out |= CtModifiers::SUPER;
    }
    if mods.contains(TermModifiers::HYPER) {
        out |= CtModifiers::HYPER;
    }
    if mods.contains(TermModifiers::META) {
        out |= CtModifiers::META;
    }
    out
}

fn convert_key_code(code: TermKeyCode) -> Option<CtKeyCode> {
    Some(match code {
        TermKeyCode::Char(c) => CtKeyCode::Char(c),
        TermKeyCode::Enter => CtKeyCode::Enter,
        TermKeyCode::Backspace => CtKeyCode::Backspace,
        TermKeyCode::Tab => CtKeyCode::Tab,
        TermKeyCode::Escape => CtKeyCode::Esc,
        TermKeyCode::Left => CtKeyCode::Left,
        TermKeyCode::Right => CtKeyCode::Right,
        TermKeyCode::Up => CtKeyCode::Up,
        TermKeyCode::Down => CtKeyCode::Down,
        TermKeyCode::Home => CtKeyCode::Home,
        TermKeyCode::End => CtKeyCode::End,
        TermKeyCode::BackTab => CtKeyCode::BackTab,
        TermKeyCode::PageUp => CtKeyCode::PageUp,
        TermKeyCode::PageDown => CtKeyCode::PageDown,
        TermKeyCode::Insert => CtKeyCode::Insert,
        TermKeyCode::Delete => CtKeyCode::Delete,
        TermKeyCode::Function(n) => CtKeyCode::F(n),
        TermKeyCode::Null => CtKeyCode::Null,
        TermKeyCode::KeypadBegin
        | TermKeyCode::CapsLock
        | TermKeyCode::ScrollLock
        | TermKeyCode::NumLock
        | TermKeyCode::PrintScreen
        | TermKeyCode::Pause
        | TermKeyCode::Menu
        | TermKeyCode::Modifier(_)
        | TermKeyCode::Media(_) => return None,
    })
}

fn convert_key_event(key: TermKeyEvent) -> Option<CtEvent> {
    let kind = match key.kind {
        TermKeyEventKind::Press => CtKeyEventKind::Press,
        TermKeyEventKind::Repeat => CtKeyEventKind::Repeat,
        TermKeyEventKind::Release => return None,
    };
    let code = convert_key_code(key.code)?;
    let modifiers = convert_modifiers(key.modifiers);
    Some(CtEvent::Key(CtKeyEvent {
        code,
        modifiers,
        kind,
        state: CtKeyEventState::NONE,
    }))
}

fn convert_mouse_button(button: TermMouseButton) -> CtMouseButton {
    match button {
        TermMouseButton::Left => CtMouseButton::Left,
        TermMouseButton::Right => CtMouseButton::Right,
        TermMouseButton::Middle => CtMouseButton::Middle,
    }
}

fn convert_mouse_event(mouse: TermMouseEvent) -> CtEvent {
    let kind = match mouse.kind {
        TermMouseEventKind::Down(b) => CtMouseEventKind::Down(convert_mouse_button(b)),
        TermMouseEventKind::Up(b) => CtMouseEventKind::Up(convert_mouse_button(b)),
        TermMouseEventKind::Drag(b) => CtMouseEventKind::Drag(convert_mouse_button(b)),
        TermMouseEventKind::Moved => CtMouseEventKind::Moved,
        TermMouseEventKind::ScrollDown => CtMouseEventKind::ScrollDown,
        TermMouseEventKind::ScrollUp => CtMouseEventKind::ScrollUp,
        TermMouseEventKind::ScrollLeft => CtMouseEventKind::ScrollLeft,
        TermMouseEventKind::ScrollRight => CtMouseEventKind::ScrollRight,
    };
    // Clamp wrapped negative SGR coordinates (`0u16.wrapping_sub(1) ==
    // u16::MAX` from `termina 0.3.3` `src/parse.rs:838-839`) back to 0.
    let column = (mouse.column as i16).max(0) as u16;
    let row = (mouse.row as i16).max(0) as u16;
    CtEvent::Mouse(CtMouseEvent {
        kind,
        column,
        row,
        modifiers: convert_modifiers(mouse.modifiers),
    })
}

/// Extract the terminal background luminance mode from a `termina` OSC 11
/// (`TextBackgroundColor`) dynamic-color response, if present.
#[must_use]
pub(crate) fn extract_termina_osc11_mode(event: &TermEvent) -> Option<TerminalMode> {
    let TermEvent::Osc(Osc::ChangeDynamicColors(DynamicColorNumber::TextBackgroundColor, colors)) =
        event
    else {
        return None;
    };
    let ColorOrQuery::Color(rgb) = colors.first()? else {
        return None;
    };
    // Expand 8-bit channels (`0xRR`) to 16-bit (`0xRRRR`) matching `detect.rs`.
    Some(classify_luminance(
        u16::from(rgb.red) * 0x0101,
        u16::from(rgb.green) * 0x0101,
        u16::from(rgb.blue) * 0x0101,
    ))
}

/// Convert a [`termina::Event`](TermEvent) into a [`crossterm::event::Event`],
/// returning `None` for key releases, non-actionable modifier/media keys, and
/// raw protocol responses (`Csi` / `Osc` / `Dcs`).
#[must_use]
pub(crate) fn convert_termina_event(event: TermEvent) -> Option<CtEvent> {
    match event {
        TermEvent::Key(key) => convert_key_event(key),
        TermEvent::Mouse(mouse) => Some(convert_mouse_event(mouse)),
        TermEvent::WindowResized(size) => Some(CtEvent::Resize(size.cols, size.rows)),
        TermEvent::FocusIn => Some(CtEvent::FocusGained),
        TermEvent::FocusOut => Some(CtEvent::FocusLost),
        TermEvent::Paste(text) => Some(CtEvent::Paste(text)),
        TermEvent::Csi(_) | TermEvent::Osc(_) | TermEvent::Dcs(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use crossterm::event::{
        Event, KeyCode as CtCode, KeyEventKind as CtKind, KeyModifiers as CtMod,
        MouseButton as CtBtn, MouseEventKind as CtMouseKind,
    };
    use diffuse_render::theme::TerminalMode;
    use ratatui::termina::{
        WindowSize as TermSize,
        escape::{
            csi::{Csi, Mode},
            osc::{ColorOrQuery, DynamicColorNumber, Osc},
        },
        event::{
            Event as TEvent, KeyCode as TCode, KeyEvent as TKey, KeyEventKind as TKind,
            KeyEventState as TState, MediaKeyCode, ModifierKeyCode, Modifiers as TMod,
            MouseButton as TBtn, MouseEvent as TMouse, MouseEventKind as TMouseKind,
        },
        style::RgbColor,
    };

    use super::*;

    #[test]
    fn test_convert_termina_event_covers_keys_mouse_and_ignored_events() {
        // Key press + modifiers + repeat vs ignored release
        let all_mods =
            TMod::SHIFT | TMod::CONTROL | TMod::ALT | TMod::SUPER | TMod::HYPER | TMod::META;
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

        // Wrapped u16::MAX from termina 0.3.3 `0u16 - 1` SGR mouse underflow
        // clamps to 0.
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
    fn test_extract_termina_osc11_mode_covers_light_dark_query_and_non_bg() {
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
}
