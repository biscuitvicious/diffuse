//! Translation from `termina` typed terminal events to the canonical
//! [`crate::event::Event`] model consumed by `diffuse-tui`.

#[cfg(any(unix, test))]
use diffuse_render::theme::parse_osc11_response;
use diffuse_render::theme::{TerminalMode, classify_luminance};
use ratatui::termina::{
    WindowSize as TermWindowSize,
    escape::osc::{ColorOrQuery, DynamicColorNumber, Osc},
    event::{
        Event as TermEvent, KeyCode as TermKeyCode, KeyEvent as TermKeyEvent,
        KeyEventKind as TermKeyEventKind, Modifiers as TermModifiers,
        MouseButton as TermMouseButton, MouseEvent as TermMouseEvent,
        MouseEventKind as TermMouseEventKind,
    },
};

use crate::event::{
    Event as CtEvent, KeyCode as CtKeyCode, KeyEvent as CtKeyEvent, KeyEventKind as CtKeyEventKind,
    KeyEventState as CtKeyEventState, KeyModifiers as CtModifiers, MouseButton as CtMouseButton,
    MouseEvent as CtMouseEvent, MouseEventKind as CtMouseEventKind, PixelY,
};

/// Pixel-to-cell mapping snapshot for the active terminal grid when SGR-Pixels
/// (`?1016h`) mouse mode is enabled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PixelGrid {
    pub(crate) cols: u16,
    pub(crate) rows: u16,
    pub(crate) pixel_width: u16,
    pub(crate) pixel_height: u16,
}

impl PixelGrid {
    /// Construct a validated [`PixelGrid`] from explicit cell and pixel
    /// dimensions, returning `None` if cell dimensions are zero or pixel
    /// dimensions are smaller than the cell grid.
    #[must_use]
    pub(crate) fn from_dimensions(
        cols: u16,
        rows: u16,
        pixel_width: u16,
        pixel_height: u16,
    ) -> Option<Self> {
        if cols == 0 || rows == 0 || pixel_width < cols || pixel_height < rows {
            return None;
        }
        Some(Self {
            cols,
            rows,
            pixel_width,
            pixel_height,
        })
    }

    /// Construct a validated [`PixelGrid`] from a [`termina::WindowSize`],
    /// returning `None` if cell or pixel dimensions are missing or degenerate
    /// (`pixel_width < cols` or `pixel_height < rows`).
    #[must_use]
    pub(crate) fn from_window_size(ws: TermWindowSize) -> Option<Self> {
        Self::from_dimensions(ws.cols, ws.rows, ws.pixel_width?, ws.pixel_height?)
    }

    /// Construct a validated [`PixelGrid`] from cell counts and per-cell pixel
    /// dimensions (supporting fractional HiDPI cell sizes).
    #[must_use]
    pub(crate) fn from_cell_size(cols: u16, rows: u16, cell_w: f64, cell_h: f64) -> Option<Self> {
        if !cell_w.is_finite() || !cell_h.is_finite() || cell_w <= 0.0 || cell_h <= 0.0 {
            return None;
        }
        let pw_f = (f64::from(cols) * cell_w).round();
        let ph_f = (f64::from(rows) * cell_h).round();
        let max = f64::from(u16::MAX);
        if !(1.0..=max).contains(&pw_f) || !(1.0..=max).contains(&ph_f) {
            return None;
        }
        Self::from_dimensions(cols, rows, pw_f as u16, ph_f as u16)
    }

    /// Derive per-cell pixel dimensions `(cell_w, cell_h)` from this grid.
    #[must_use]
    pub(crate) fn cell_size(self) -> Option<(f64, f64)> {
        if self.cols == 0
            || self.rows == 0
            || self.pixel_width < self.cols
            || self.pixel_height < self.rows
        {
            return None;
        }
        Some((
            f64::from(self.pixel_width) / f64::from(self.cols),
            f64::from(self.pixel_height) / f64::from(self.rows),
        ))
    }

    /// Map 0-based pixel coordinates `(px, py)` to clamped 0-based cell
    /// `(column, row)` plus the clamped vertical [`PixelY`].
    #[must_use]
    pub(crate) fn map_pixels(self, px: u16, py: u16) -> (u16, u16, PixelY) {
        let col = ((u32::from(px) * u32::from(self.cols)) / u32::from(self.pixel_width))
            .min(u32::from(self.cols.saturating_sub(1))) as u16;
        let row = ((u32::from(py) * u32::from(self.rows)) / u32::from(self.pixel_height))
            .min(u32::from(self.rows.saturating_sub(1))) as u16;
        let pixel_y = PixelY {
            y_px: py.min(self.pixel_height.saturating_sub(1)),
            pixel_height: self.pixel_height,
        };
        (col, row, pixel_y)
    }
}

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

fn convert_mouse_event(mouse: TermMouseEvent, pixel_grid: Option<PixelGrid>) -> CtEvent {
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
    let modifiers = convert_modifiers(mouse.modifiers);
    if let Some(grid) = pixel_grid {
        let (column, row, pixel_y) = grid.map_pixels(mouse.column, mouse.row);
        return CtEvent::MousePixel(
            CtMouseEvent {
                kind,
                column,
                row,
                modifiers,
            },
            pixel_y,
        );
    }
    // Clamp wrapped negative SGR coordinates (`0u16.wrapping_sub(1) ==
    // u16::MAX` from `termina 0.3.3` `src/parse.rs:838-839`) back to 0.
    let column = (mouse.column as i16).max(0) as u16;
    let row = (mouse.row as i16).max(0) as u16;
    CtEvent::Mouse(CtMouseEvent {
        kind,
        column,
        row,
        modifiers,
    })
}

/// Combined result of the startup SGR-Pixels / XTWINOPS probe.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SgrPixelsProbe {
    pub(crate) sgr_pixels: Option<bool>,
    pub(crate) window_pixels: Option<(u16, u16)>,
    pub(crate) cell_pixels: Option<(u16, u16)>,
}

/// DECRQM query for SGR-Pixels (`?1016`), XTWINOPS text-area pixel size
/// (`14t`), and cell pixel size (`16t`). Sent before `OSC 11` and the `DA1`
/// sentinel so FIFO terminals deliver the entire OSC 11 reply before `DA1`.
#[cfg(unix)]
pub(crate) const SGR_PIXELS_PROBE_QUERIES: &[u8] = b"\x1b[?1016$p\x1b[14t\x1b[16t";

/// Primary device attributes (`DA1`) sentinel appended last to the startup
/// probe so terminals terminate the probe immediately without waiting for
/// timeout.
#[cfg(unix)]
pub(crate) const DA1_QUERY: &[u8] = b"\x1b[c";

/// Parse a raw terminal byte buffer for a `DECRPM` reply to mode `1016`
/// (`CSI ? 1016 ; <Ps> $ y`), returning `Some(true)` for set/reset/
/// permanently-set (`1`/`2`/`3`), `Some(false)` for not-recognized/
/// permanently-reset (`0`/`4`), or `None` when absent or malformed.
#[cfg(any(unix, test))]
#[must_use]
pub(crate) fn parse_decrpm_sgr_pixels(buf: &[u8]) -> Option<bool> {
    const PREFIX: &[u8] = b"\x1b[?1016;";
    let mut i = 0;
    while let Some(offset) = buf[i..].windows(PREFIX.len()).position(|w| w == PREFIX) {
        let rest = &buf[i + offset + PREFIX.len()..];
        if let Some(end) = rest.windows(2).position(|w| w == b"$y") {
            return match &rest[..end] {
                b"1" | b"2" | b"3" => Some(true),
                b"0" | b"4" => Some(false),
                _ => None,
            };
        }
        i += offset + PREFIX.len();
    }
    None
}

/// Parse an XTWINOPS size reply (`<prefix><height>;<width>t`) into
/// `Some((width, height))` when both dimensions are non-zero `u16` values.
#[cfg(any(unix, test))]
#[must_use]
fn parse_csi_size_t(buf: &[u8], prefix: &[u8]) -> Option<(u16, u16)> {
    let mut i = 0;
    while let Some(offset) = buf[i..].windows(prefix.len()).position(|w| w == prefix) {
        let rest = &buf[i + offset + prefix.len()..];
        if let Some(end) = rest.iter().position(|&b| b == b't') {
            let body = std::str::from_utf8(&rest[..end]).ok()?;
            let mut parts = body.split(';');
            let height = parts.next()?.parse::<u16>().ok()?;
            let width = parts.next()?.parse::<u16>().ok()?;
            if parts.next().is_some() || width == 0 || height == 0 {
                return None;
            }
            return Some((width, height));
        }
        i += offset + prefix.len();
    }
    None
}

/// Parse the combined raw reply to [`SGR_PIXELS_PROBE_QUERY`].
#[cfg(any(unix, test))]
#[must_use]
pub(crate) fn parse_sgr_pixels_probe(buf: &[u8]) -> SgrPixelsProbe {
    SgrPixelsProbe {
        sgr_pixels: parse_decrpm_sgr_pixels(buf),
        window_pixels: parse_csi_size_t(buf, b"\x1b[4;"),
        cell_pixels: parse_csi_size_t(buf, b"\x1b[6;"),
    }
}

/// Returns the byte offset immediately after the `c` terminator of a primary
/// device attributes (`DA1`) response (`CSI ? <params> c`), if present.
#[cfg(any(unix, test))]
#[must_use]
pub(crate) fn da1_response_end(buf: &[u8]) -> Option<usize> {
    const INTRO: &[u8] = b"\x1b[?";
    let mut i = 0;
    while let Some(offset) = buf[i..].windows(INTRO.len()).position(|w| w == INTRO) {
        let params_start = i + offset + INTRO.len();
        let rest = &buf[params_start..];
        if let Some(term) = rest.iter().position(|b| !matches!(b, b'0'..=b'9' | b';'))
            && rest[term] == b'c'
        {
            return Some(params_start + term + 1);
        }
        i = params_start;
    }
    None
}

/// Returns `true` when `buf` contains a primary device attributes (`DA1`)
/// response (`CSI ? <params> c`), indicating the terminal has finished
/// answering [`DA1_QUERY`].
#[cfg(any(unix, test))]
#[must_use]
pub(crate) fn has_da1_response(buf: &[u8]) -> bool {
    da1_response_end(buf).is_some()
}

/// Returns `true` when `buf` has a `DA1` reply followed by a trailing lone
/// `ESC` or an unterminated `OSC` (`ESC ] ...`) sequence, so the startup probe
/// keeps buffering instead of dropping a split reply across the reader handoff.
#[cfg(any(unix, test))]
#[must_use]
pub(crate) fn has_trailing_incomplete_osc(buf: &[u8]) -> bool {
    let Some(da1_end) = da1_response_end(buf) else {
        return false;
    };
    let tail = &buf[da1_end..];
    if tail.ends_with(b"\x1b") {
        return true;
    }
    if let Some(osc_start) = tail.windows(2).rposition(|w| w == b"\x1b]") {
        let after = &tail[osc_start + 2..];
        let terminated = after.contains(&0x07) || after.windows(2).any(|w| w == b"\x1b\\");
        return !terminated;
    }
    false
}

/// Extract a completed OSC 11 background luminance reply directly from raw
/// bytes, returning `None` if absent, unterminated, or malformed.
#[cfg(any(unix, test))]
#[must_use]
pub(crate) fn extract_completed_osc11_mode(buf: &[u8]) -> Option<TerminalMode> {
    const PREFIX: &[u8] = b"\x1b]11;";
    let mut i = 0;
    while let Some(offset) = buf[i..].windows(PREFIX.len()).position(|w| w == PREFIX) {
        let start = i + offset;
        let body = &buf[start + PREFIX.len()..];
        let bel_end = body.iter().position(|&b| b == 0x07).map(|p| p + 1);
        let st_end = body.windows(2).position(|w| w == b"\x1b\\").map(|p| p + 2);
        let end = match (bel_end, st_end) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let end = end?;
        let slice = &buf[start..start + PREFIX.len() + end];
        if let Ok(text) = std::str::from_utf8(slice)
            && let Some((r, g, b)) = parse_osc11_response(text)
        {
            return Some(classify_luminance(r, g, b));
        }
        i = start + PREFIX.len() + end;
    }
    None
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

/// Convert a [`termina::Event`](TermEvent) into a [`crate::event::Event`]
/// using `pixel_grid` when SGR-Pixels (`?1016h`) mouse mode is active.
#[must_use]
pub(crate) fn convert_termina_event_with_pixels(
    event: TermEvent,
    pixel_grid: Option<PixelGrid>,
) -> Option<CtEvent> {
    match event {
        TermEvent::Key(key) => convert_key_event(key),
        TermEvent::Mouse(mouse) => Some(convert_mouse_event(mouse, pixel_grid)),
        TermEvent::WindowResized(size) => Some(CtEvent::Resize(size.cols, size.rows)),
        TermEvent::FocusIn => Some(CtEvent::FocusGained),
        TermEvent::FocusOut => Some(CtEvent::FocusLost),
        TermEvent::Paste(text) => Some(CtEvent::Paste(text)),
        TermEvent::Csi(_) | TermEvent::Osc(_) | TermEvent::Dcs(_) => None,
    }
}

/// Convert a [`termina::Event`](TermEvent) into a [`crate::event::Event`],
/// returning `None` for key releases, non-actionable modifier/media keys, and
/// raw protocol responses (`Csi` / `Osc` / `Dcs`).
#[cfg(test)]
#[must_use]
pub(crate) fn convert_termina_event(event: TermEvent) -> Option<CtEvent> {
    convert_termina_event_with_pixels(event, None)
}

#[cfg(test)]
mod tests {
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
    use crate::event::{
        Event, KeyCode as CtCode, KeyEventKind as CtKind, KeyModifiers as CtMod,
        MouseButton as CtBtn, MouseEventKind as CtMouseKind,
    };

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

    #[test]
    fn test_pixel_grid_validation_mapping_and_sgr_pixels_decrpm() {
        assert_eq!(
            PixelGrid::from_window_size(TermSize {
                cols: 80,
                rows: 24,
                pixel_width: None,
                pixel_height: Some(480),
            }),
            None
        );
        assert_eq!(
            PixelGrid::from_window_size(TermSize {
                cols: 80,
                rows: 24,
                pixel_width: Some(79),
                pixel_height: Some(480),
            }),
            None
        );
        let grid = PixelGrid::from_window_size(TermSize {
            cols: 80,
            rows: 24,
            pixel_width: Some(800),
            pixel_height: Some(480),
        })
        .expect("valid pixel grid");
        assert_eq!(
            grid.map_pixels(0, 0),
            (
                0,
                0,
                PixelY {
                    y_px: 0,
                    pixel_height: 480,
                }
            )
        );
        assert_eq!(
            grid.map_pixels(999, 999),
            (
                79,
                23,
                PixelY {
                    y_px: 479,
                    pixel_height: 480,
                }
            )
        );

        let ev = convert_termina_event_with_pixels(
            TEvent::Mouse(TMouse {
                kind: TMouseKind::Drag(TBtn::Left),
                column: 790,
                row: 240,
                modifiers: TMod::NONE,
            }),
            Some(grid),
        )
        .unwrap();
        assert_eq!(
            ev,
            Event::MousePixel(
                CtMouseEvent {
                    kind: CtMouseKind::Drag(CtBtn::Left),
                    column: 79,
                    row: 12,
                    modifiers: CtModifiers::NONE,
                },
                PixelY {
                    y_px: 240,
                    pixel_height: 480,
                }
            )
        );

        assert_eq!(parse_decrpm_sgr_pixels(b"\x1b[?1016;1$y"), Some(true));
        assert_eq!(parse_decrpm_sgr_pixels(b"\x1b[?1016;2$y"), Some(true));
        assert_eq!(parse_decrpm_sgr_pixels(b"\x1b[?1016;3$y"), Some(true));
        assert_eq!(parse_decrpm_sgr_pixels(b"\x1b[?1016;0$y"), Some(false));
        assert_eq!(parse_decrpm_sgr_pixels(b"\x1b[?1016;4$y"), Some(false));
        assert_eq!(parse_decrpm_sgr_pixels(b"\x1b[?1016;5$y"), None);
        assert_eq!(parse_decrpm_sgr_pixels(b"\x1b[?1016;1$"), None);
        assert_eq!(parse_decrpm_sgr_pixels(b"\x1b[?2026;1$y"), None);
        assert_eq!(parse_decrpm_sgr_pixels(b""), None);
        assert_eq!(
            parse_decrpm_sgr_pixels(b"abc\x1b[?1016;2$y\x1b[?62;22c"),
            Some(true)
        );
        assert_eq!(
            parse_sgr_pixels_probe(b"\x1b[?1016;2$y\x1b[4;620;1908t\x1b[6;20;9t\x1b[?62;22c"),
            SgrPixelsProbe {
                sgr_pixels: Some(true),
                window_pixels: Some((1908, 620)),
                cell_pixels: Some((9, 20)),
            }
        );
        assert_eq!(
            parse_sgr_pixels_probe(b"\x1b[4;0;1908t\x1b[6;20;9;1t"),
            SgrPixelsProbe {
                sgr_pixels: None,
                window_pixels: None,
                cell_pixels: None,
            }
        );
        assert_eq!(
            parse_sgr_pixels_probe(b"\x1b[4;620;1908"),
            SgrPixelsProbe::default()
        );
        assert_eq!(PixelGrid::from_dimensions(0, 24, 800, 480), None);
        assert_eq!(PixelGrid::from_dimensions(80, 24, 79, 480), None);
        assert_eq!(PixelGrid::from_cell_size(80, 24, 0.0, 20.0), None);
        assert_eq!(PixelGrid::from_cell_size(80, 24, -1.0, 20.0), None);
        assert_eq!(PixelGrid::from_cell_size(80, 24, f64::NAN, 20.0), None);
        assert_eq!(PixelGrid::from_cell_size(80, 24, 1000.0, 20.0), None);
        let from_cell = PixelGrid::from_cell_size(80, 24, 9.0, 20.0).expect("valid cell grid");
        assert_eq!(from_cell.pixel_width, 720);
        assert_eq!(from_cell.pixel_height, 480);
        assert_eq!(from_cell.cell_size(), Some((9.0, 20.0)));
        // Captured Ghostty (SSH) reply
        assert_eq!(
            parse_sgr_pixels_probe(b"\x1b[?1016;2$y\x1b[4;1995;3830t\x1b[6;21;10t\x1b[?62;22;52c"),
            SgrPixelsProbe {
                sgr_pixels: Some(true),
                window_pixels: Some((3830, 1995)),
                cell_pixels: Some((10, 21)),
            }
        );
        // Captured Antigravity IDE (xterm.js, fractional DPR) reply
        assert_eq!(
            parse_sgr_pixels_probe(b"\x1b[?1016;2$y\x1b[4;646;1767t\x1b[6;21;8t\x1b[?1;2c"),
            SgrPixelsProbe {
                sgr_pixels: Some(true),
                window_pixels: Some((1767, 646)),
                cell_pixels: Some((8, 21)),
            }
        );
        let frac = PixelGrid::from_dimensions(212, 31, 1767, 646).expect("valid fractional grid");
        let (cw, ch) = frac.cell_size().expect("cell size");
        let rebuilt = PixelGrid::from_cell_size(212, 31, cw, ch).expect("rebuilt fractional grid");
        assert_eq!(rebuilt.pixel_width, 1767);
        assert_eq!(rebuilt.pixel_height, 646);
        assert!(has_da1_response(b"\x1b[?62;22c"));
        assert!(has_da1_response(b"\x1b[?c"));
        assert!(has_da1_response(b"\x1b[?1016;2$y\x1b[?62;22c"));
        assert!(!has_da1_response(b"\x1b[?1016;2$y"));
        assert!(!has_da1_response(b"\x1b[?62;22m"));
        assert!(!has_da1_response(b"\x1b[?62;22"));
    }

    #[test]
    fn test_da1_response_end_and_trailing_incomplete_osc() {
        assert_eq!(da1_response_end(b"\x1b[?1016;2$y"), None);
        assert!(!has_trailing_incomplete_osc(b"\x1b[?1016;2$y"));

        // Standard FIFO reply: OSC 11 arrives before DA1.
        let fifo = b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\\x1b[?1;2c";
        assert!(has_da1_response(fifo));
        assert!(!has_trailing_incomplete_osc(fifo));

        // Complete OSC 11 after DA1 (ST and BEL terminators).
        assert!(!has_trailing_incomplete_osc(
            b"\x1b[?1;2c\x1b]11;rgb:ffff/ffff/ffff\x1b\\"
        ));
        assert!(!has_trailing_incomplete_osc(
            b"\x1b[?1;2c\x1b]11;rgb:0000/0000/0000\x07"
        ));

        // Partial OSC 11 or trailing ESC after DA1 must keep buffering.
        assert!(has_trailing_incomplete_osc(b"\x1b[?1;2c\x1b]11;rgb:ffff/"));
        assert!(has_trailing_incomplete_osc(b"\x1b[?1;2c\x1b"));
    }

    #[test]
    fn test_extract_completed_osc11_mode() {
        assert_eq!(
            extract_completed_osc11_mode(b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\"),
            Some(TerminalMode::Light)
        );
        assert_eq!(
            extract_completed_osc11_mode(b"\x1b]11;rgb:00/00/00\x07"),
            Some(TerminalMode::Dark)
        );
        assert_eq!(
            extract_completed_osc11_mode(b"\x1b]11;rgb:f/f/f\x1b\\"),
            Some(TerminalMode::Light)
        );
        assert_eq!(
            extract_completed_osc11_mode(b"\x1b]11;rgb:ffff/ffff/ffff"),
            None
        );
        assert_eq!(
            extract_completed_osc11_mode(b"\x1b]10;rgb:ffff/ffff/ffff\x1b\\"),
            None
        );
    }
}
