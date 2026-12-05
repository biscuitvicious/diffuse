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
