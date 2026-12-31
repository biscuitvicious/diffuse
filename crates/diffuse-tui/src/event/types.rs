//! Backend-agnostic terminal input event types used across `diffuse-tui`.

use std::ops::{BitAnd, BitOr, BitOrAssign, Sub};

/// Bitflags representing active keyboard modifiers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct KeyModifiers(u8);

impl KeyModifiers {
    pub const NONE: Self = Self(0);
    pub const SHIFT: Self = Self(1 << 0);
    pub const CONTROL: Self = Self(1 << 1);
    pub const ALT: Self = Self(1 << 2);
    pub const SUPER: Self = Self(1 << 3);
    pub const HYPER: Self = Self(1 << 4);
    pub const META: Self = Self(1 << 5);

    #[inline]
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    #[inline]
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[inline]
    #[must_use]
    pub const fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }
}

impl BitOr for KeyModifiers {
    type Output = Self;

    #[inline]
    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for KeyModifiers {
    #[inline]
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl BitAnd for KeyModifiers {
    type Output = Self;

    #[inline]
    fn bitand(self, rhs: Self) -> Self::Output {
        Self(self.0 & rhs.0)
    }
}

impl Sub for KeyModifiers {
    type Output = Self;

    #[inline]
    fn sub(self, rhs: Self) -> Self::Output {
        Self(self.0 & !rhs.0)
    }
}

/// Keyboard event transition kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum KeyEventKind {
    #[default]
    Press,
    Repeat,
    Release,
}

/// Additional keyboard event state flags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct KeyEventState(u8);

impl KeyEventState {
    pub const NONE: Self = Self(0);
}

/// Logical key code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyCode {
    Char(char),
    Enter,
    Backspace,
    Tab,
    BackTab,
    Esc,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    F(u8),
    Null,
}

/// Keyboard input event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyEvent {
    pub code: KeyCode,
    pub modifiers: KeyModifiers,
    pub kind: KeyEventKind,
    pub state: KeyEventState,
}

impl KeyEvent {
    /// Construct a press event with default state.
    #[inline]
    #[must_use]
    pub const fn new(code: KeyCode, modifiers: KeyModifiers) -> Self {
        Self {
            code,
            modifiers,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        }
    }
}

/// Mouse button identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// Mouse event classification.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseEventKind {
    Down(MouseButton),
    Up(MouseButton),
    Drag(MouseButton),
    Moved,
    ScrollDown,
    ScrollUp,
    ScrollLeft,
    ScrollRight,
}

/// Vertical pixel coordinate paired with the terminal viewport's pixel height,
/// carried alongside [`MouseEvent`] when SGR-Pixels (`?1016h`) mode is active.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PixelY {
    pub y_px: u16,
    pub pixel_height: u16,
}

impl PixelY {
    /// Convert this pixel Y coordinate to continuous half-row units in
    /// `0.0..=(rows * 2) as f64`. Returns `0.0` when `pixel_height == 0` or
    /// `rows == 0`.
    #[must_use]
    pub fn to_halves(self, rows: usize) -> f64 {
        if self.pixel_height == 0 || rows == 0 {
            return 0.0;
        }
        let max_px = f64::from(self.pixel_height.saturating_sub(1).max(1));
        let max_halves = (rows * 2) as f64;
        ((f64::from(self.y_px) / max_px) * max_halves).clamp(0.0, max_halves)
    }
}

/// Mouse input event (0-based terminal coordinates).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MouseEvent {
    pub kind: MouseEventKind,
    pub column: u16,
    pub row: u16,
    pub modifiers: KeyModifiers,
}

/// Terminal input event delivered to the TUI event loop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Key(KeyEvent),
    Mouse(MouseEvent),
    MousePixel(MouseEvent, PixelY),
    Resize(u16, u16),
    FocusGained,
    FocusLost,
    Paste(String),
}

impl Event {
    /// Extract the [`MouseEvent`] and optional sub-cell [`PixelY`] for either
    /// cell-mode or SGR-Pixels mouse events.
    #[must_use]
    pub const fn mouse_parts(&self) -> Option<(MouseEvent, Option<PixelY>)> {
        match *self {
            Self::Mouse(mouse) => Some((mouse, None)),
            Self::MousePixel(mouse, py) => Some((mouse, Some(py))),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_key_modifiers_bit_ops_and_key_event_new() {
        assert!(KeyModifiers::NONE.is_empty());
        let mut mods = KeyModifiers::NONE;
        mods |= KeyModifiers::SHIFT;
        mods |= KeyModifiers::CONTROL;
        assert!(!mods.is_empty());
        assert!(mods.contains(KeyModifiers::SHIFT));
        assert!(mods.contains(KeyModifiers::SHIFT | KeyModifiers::CONTROL));
        assert!(!mods.contains(KeyModifiers::ALT));
        assert!(mods.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT));
        assert!(!mods.intersects(KeyModifiers::META));
        assert_eq!(mods & KeyModifiers::SHIFT, KeyModifiers::SHIFT);
        assert_eq!(mods - KeyModifiers::SHIFT, KeyModifiers::CONTROL);

        let key = KeyEvent::new(KeyCode::Char('k'), mods);
        assert_eq!(key.code, KeyCode::Char('k'));
        assert_eq!(key.modifiers, mods);
        assert_eq!(key.kind, KeyEventKind::Press);
        assert_eq!(key.state, KeyEventState::NONE);
    }

    #[test]
    fn test_pixel_y_to_halves_and_event_mouse_parts() {
        assert_eq!(
            PixelY {
                y_px: 10,
                pixel_height: 0,
            }
            .to_halves(24),
            0.0
        );
        assert_eq!(
            PixelY {
                y_px: 10,
                pixel_height: 480,
            }
            .to_halves(0),
            0.0
        );
        let top = PixelY {
            y_px: 0,
            pixel_height: 480,
        };
        let bot = PixelY {
            y_px: 479,
            pixel_height: 480,
        };
        let over = PixelY {
            y_px: 999,
            pixel_height: 480,
        };
        assert_eq!(top.to_halves(24), 0.0);
        assert!((bot.to_halves(24) - 48.0).abs() < 1e-9);
        assert_eq!(over.to_halves(24), 48.0);

        let m = MouseEvent {
            kind: MouseEventKind::Moved,
            column: 3,
            row: 4,
            modifiers: KeyModifiers::NONE,
        };
        assert_eq!(Event::Mouse(m).mouse_parts(), Some((m, None)));
        assert_eq!(
            Event::MousePixel(m, top).mouse_parts(),
            Some((m, Some(top)))
        );
        assert_eq!(Event::FocusGained.mouse_parts(), None);
    }
}
