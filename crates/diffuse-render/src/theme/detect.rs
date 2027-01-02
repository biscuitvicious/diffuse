//! Dynamic terminal mode and background luminance detection subsystem.

use std::{env, str, time::Duration};
#[cfg(unix)]
use std::{
    fs,
    io::{self, IsTerminal, Write},
    os::unix::io::AsRawFd,
    time::Instant,
};

/// OSC 11 query requesting the terminal's default background color.
pub const OSC11_QUERY: &[u8] = b"\x1b]11;?\x1b\\";

/// Grace period to finish reading an OSC 11 reply once its `\x1b]` introducer
/// has started arriving right at the deadline.
#[cfg(unix)]
const OSC11_FINISH_GRACE: Duration = Duration::from_millis(20);

/// Budget for the interactive TUI's OSC 11 read: matches
/// [`PAGER_QUERY_TIMEOUT`] so high-latency light terminals avoid flashing an
/// inverted dark initial frame.
const TUI_QUERY_TIMEOUT: Duration = Duration::from_millis(250);

/// Budget for the one-shot pager's OSC 11 read: no frame waits on it, and
/// terminal emulators under load answer well after the TUI's budget. A reply
/// hurried past is not just a lost theme, it is text the shell then reads as
/// typed input.
const PAGER_QUERY_TIMEOUT: Duration = Duration::from_millis(250);

/// Set once a one-shot pager has written the OSC 11 query, so its exit path
/// knows a reply may still be queued.
#[cfg(unix)]
static PAGER_QUERIED_BACKGROUND: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalMode {
    Dark,
    Light,
}

/// Parse `COLORFGBG` environment variable into a [`TerminalMode`].
///
/// Follows standard xterm conventions: `"fg;bg"` or `"fg;extra;bg"`.
/// ANSI color numbers 0..=6 and 8 indicate dark backgrounds.
/// ANSI color numbers 7 and 11..=15 indicate light backgrounds.
#[must_use]
pub fn parse_colorfgbg(val: &str) -> Option<TerminalMode> {
    let parts: Vec<&str> = val.split(';').collect();
    let bg_str = parts.last()?.trim();
    let bg = bg_str.parse::<u8>().ok()?;
    match bg {
        0..=6 | 8 => Some(TerminalMode::Dark),
        7 | 11..=15 => Some(TerminalMode::Light),
        232..=243 => Some(TerminalMode::Dark),
        244..=255 => Some(TerminalMode::Light),
        _ => None,
    }
}

/// Parse `TERM_BACKGROUND` environment variable into a [`TerminalMode`].
#[must_use]
pub fn parse_term_background(val: &str) -> Option<TerminalMode> {
    match val.trim().to_lowercase().as_str() {
        "light" | "white" => Some(TerminalMode::Light),
        "dark" | "black" => Some(TerminalMode::Dark),
        _ => None,
    }
}

fn parse_hex_component(hex: &str) -> Option<u16> {
    if hex.is_empty() || hex.len() > 4 {
        return None;
    }
    let val = u16::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        1 => Some(val * 0x1111),
        2 => Some(val * 0x0101),
        3 => Some((val << 4) | (val >> 8)),
        4 => Some(val),
        _ => None,
    }
}

/// Parse an OSC 11 terminal response string (e.g.
/// `\x1b]11;rgb:rrrr/gggg/bbbb\x1b\\` or `\x1b]11;rgb:rr/gg/bb\x07`) into
/// 16-bit RGB components.
#[must_use]
pub fn parse_osc11_response(resp: &str) -> Option<(u16, u16, u16)> {
    let rgb_idx = resp.find("rgb:")?;
    let rest = &resp[rgb_idx + 4..];
    let end_idx = rest.find(['\x1b', '\x07']).unwrap_or(rest.len());
    let spec = &rest[..end_idx];
    let parts: Vec<&str> = spec.split('/').collect();
    if parts.len() != 3 {
        return None;
    }
    let r = parse_hex_component(parts[0])?;
    let g = parse_hex_component(parts[1])?;
    let b = parse_hex_component(parts[2])?;
    Some((r, g, b))
}

/// Calculate perceived relative luminance using ITU-R BT.709 formula
/// (`Y = 0.2126R + 0.7152G + 0.0722B`) over normalized 16-bit RGB values.
#[must_use]
pub fn relative_luminance(r: u16, g: u16, b: u16) -> f64 {
    let r_norm = r as f64 / 65535.0;
    let g_norm = g as f64 / 65535.0;
    let b_norm = b as f64 / 65535.0;
    0.2126 * r_norm + 0.7152 * g_norm + 0.0722 * b_norm
}

/// Classify 16-bit RGB background into [`TerminalMode::Light`] or
/// [`TerminalMode::Dark`].
#[must_use]
pub fn classify_luminance(r: u16, g: u16, b: u16) -> TerminalMode {
    if relative_luminance(r, g, b) > 0.5 {
        TerminalMode::Light
    } else {
        TerminalMode::Dark
    }
}

#[cfg(unix)]
struct RawModeGuard {
    fd: libc::c_int,
    orig: libc::termios,
}

#[cfg(unix)]
impl RawModeGuard {
    fn acquire(fd: libc::c_int) -> Option<Self> {
        // SAFETY: `libc::termios` is a plain C struct initialized by
        // `tcgetattr`, and `cfmakeraw`/`tcsetattr` operate solely on our
        // caller-owned copy for `fd`.
        unsafe {
            let mut orig: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(fd, &mut orig) != 0 {
                return None;
            }
            let mut raw = orig;
            libc::cfmakeraw(&mut raw);
            if libc::tcsetattr(fd, libc::TCSANOW, &raw) != 0 {
                return None;
            }
            Some(Self { fd, orig })
        }
    }
}

#[cfg(unix)]
impl Drop for RawModeGuard {
    fn drop(&mut self) {
        // SAFETY: restores the saved `termios` snapshot captured on acquire.
        unsafe {
            libc::tcsetattr(self.fd, libc::TCSANOW, &self.orig);
        }
    }
}

#[cfg(unix)]
fn open_osc11_tty() -> Option<(libc::c_int, Option<fs::File>)> {
    if !io::stdout().is_terminal() {
        return None;
    }
    if io::stdin().is_terminal() {
        return Some((libc::STDIN_FILENO, None));
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")
        .ok()?;
    if !file.is_terminal() {
        return None;
    }
    Some((file.as_raw_fd(), Some(file)))
}

#[cfg(unix)]
fn poll_fd(fd: libc::c_int, timeout_ms: i32) -> bool {
    let mut fds = [libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    }];
    let ret = unsafe { libc::poll(fds.as_mut_ptr(), 1, timeout_ms) };
    ret > 0 && (fds[0].revents & libc::POLLIN) != 0
}

/// Read one byte from `fd` without buffering.
///
/// `io::stdin()` is buffered: a one-byte read pulls the whole reply into its
/// 8 KiB buffer and returns a single byte, so the following polls on the raw
/// descriptor find nothing and the rest of the response is lost.
#[cfg(unix)]
fn read_fd_byte(fd: libc::c_int, byte: &mut [u8; 1]) -> bool {
    let read = unsafe { libc::read(fd, byte.as_mut_ptr().cast(), 1) };
    read == 1
}

#[cfg(unix)]
fn read_osc11_in_raw_mode(
    tty_fd: libc::c_int,
    timeout: Duration,
    one_shot: bool,
) -> Option<TerminalMode> {
    let mut stdout = io::stdout().lock();
    stdout.write_all(OSC11_QUERY).ok()?;
    stdout.flush().ok()?;
    if one_shot {
        PAGER_QUERIED_BACKGROUND.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    let mut deadline = Instant::now() + timeout;
    let mut granted_grace = false;
    let mut buf = Vec::with_capacity(64);
    let mut byte = [0u8; 1];

    loop {
        let now = Instant::now();
        let Some(remaining) = deadline.checked_duration_since(now) else {
            break;
        };
        let remaining_ms = remaining.as_millis().clamp(1, i32::MAX as u128) as i32;
        if !poll_fd(tty_fd, remaining_ms) {
            break;
        }
        if read_fd_byte(tty_fd, &mut byte) {
            buf.push(byte[0]);
            if !granted_grace && buf.windows(2).any(|w| w == b"\x1b]") {
                granted_grace = true;
                deadline = deadline.max(Instant::now() + OSC11_FINISH_GRACE);
            }
            if byte[0] == 0x07
                || (buf.len() >= 2 && buf[buf.len() - 2] == 0x1b && buf[buf.len() - 1] == b'\\')
            {
                break;
            }
        } else {
            break;
        }
    }

    // A one-shot caller prints and exits right after the query: a reply still
    // in flight when the deadline expires would otherwise be read by the
    // shell as typed text. Discard what the terminal has already delivered;
    // the TUI keeps its input, where queued keys are events.
    if one_shot {
        unsafe { libc::tcflush(tty_fd, libc::TCIFLUSH) };
    }

    let text = str::from_utf8(&buf).ok()?;
    let (r, g, b) = parse_osc11_response(text)?;
    Some(classify_luminance(r, g, b))
}

#[cfg(unix)]
fn query_terminal_mode_osc11(timeout: Duration, one_shot: bool) -> Option<TerminalMode> {
    let (tty_fd, _tty_file) = open_osc11_tty()?;
    let _guard = RawModeGuard::acquire(tty_fd)?;
    read_osc11_in_raw_mode(tty_fd, timeout, one_shot)
}

#[cfg(not(unix))]
fn query_terminal_mode_osc11(_timeout: Duration, _one_shot: bool) -> Option<TerminalMode> {
    None
}

/// Discard input the terminal queued in reply to the pager's OSC 11 query.
///
/// A one-shot pager prints and exits: bytes it never read are echoed by the
/// shell as typed text (`11;rgb:...`). A no-op unless this process queried, so
/// the pager exit path may call it unconditionally.
pub fn discard_pending_terminal_input() {
    #[cfg(unix)]
    if PAGER_QUERIED_BACKGROUND.load(std::sync::atomic::Ordering::Relaxed) {
        if io::stdin().is_terminal() {
            unsafe { libc::tcflush(libc::STDIN_FILENO, libc::TCIFLUSH) };
        } else if let Ok(file) = fs::OpenOptions::new().read(true).open("/dev/tty") {
            unsafe { libc::tcflush(file.as_raw_fd(), libc::TCIFLUSH) };
        }
    }
}

/// Detect terminal background color mode across prioritized evaluation tiers:
/// 1. `DIFFUSE_THEME` environment override
/// 2. Dumb-terminal bypass
/// 3. `TERM_BACKGROUND` and `COLORFGBG` environment indicators
///
/// Never writes to the terminal: safe in one-shot (pager/pipe/redirect)
/// modes, where the environment indicators still apply, so output piped out
/// of a terminal inherits the background the user declared. Only the OSC 11
/// dynamic query in [`detect_terminal_mode_interactive`] and
/// [`detect_terminal_mode_pager`] requires the terminal on stdin and stdout.
#[must_use]
pub fn detect_terminal_mode() -> Option<TerminalMode> {
    if let Ok(val) = env::var("DIFFUSE_THEME") {
        match val.trim().to_lowercase().as_str() {
            "light" | "white" => return Some(TerminalMode::Light),
            "dark" | "black" | "default" => return Some(TerminalMode::Dark),
            "auto" => {}
            _ => {}
        }
    }

    if env::var("TERM").as_deref() == Ok("dumb") {
        return None;
    }

    if let Ok(val) = env::var("TERM_BACKGROUND")
        && let Some(mode) = parse_term_background(&val)
    {
        return Some(mode);
    }
    if let Ok(val) = env::var("COLORFGBG")
        && let Some(mode) = parse_colorfgbg(&val)
    {
        return Some(mode);
    }

    None
}

/// Full detection pipeline for interactive sessions: the environment tiers
/// of [`detect_terminal_mode`], then the OSC 11 dynamic query with a
/// 250ms timeout.
///
/// Call ONLY when the process owns the terminal for its whole lifetime
/// (raw mode held, all stdin consumed — the interactive TUI). A one-shot
/// process that queries and exits can outrun a slow terminal response;
/// the late reply then arrives as shell input — echoed garbage plus
/// phantom typed text (`11;rgb:...`).
#[must_use]
pub fn detect_terminal_mode_interactive() -> Option<TerminalMode> {
    detect_terminal_mode().or_else(|| query_terminal_mode_osc11(TUI_QUERY_TIMEOUT, false))
}

/// Detection pipeline for the one-shot pager: the environment tiers of
/// [`detect_terminal_mode`], then one OSC 11 query, whose pending reply is
/// discarded before the process prints and exits.
///
/// The environment tiers already require stdin and stdout to be terminals, so
/// piped and redirected pager output never queries. Unlike the interactive
/// pipeline the terminal returns to the shell as soon as the pager exits, so
/// this path flushes the input queue the reply would otherwise land in.
#[must_use]
pub fn detect_terminal_mode_pager() -> Option<TerminalMode> {
    detect_terminal_mode().or_else(|| query_terminal_mode_osc11(PAGER_QUERY_TIMEOUT, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_colorfgbg_parsing() {
        assert_eq!(parse_colorfgbg("15;0"), Some(TerminalMode::Dark));
        assert_eq!(parse_colorfgbg("0;15"), Some(TerminalMode::Light));
        assert_eq!(parse_colorfgbg("15;default;0"), Some(TerminalMode::Dark));
        assert_eq!(parse_colorfgbg("0;default;15"), Some(TerminalMode::Light));
        assert_eq!(parse_colorfgbg("15;7"), Some(TerminalMode::Light));
        assert_eq!(parse_colorfgbg("15;8"), Some(TerminalMode::Dark));
        assert_eq!(parse_colorfgbg("15;232"), Some(TerminalMode::Dark));
        assert_eq!(parse_colorfgbg("0;255"), Some(TerminalMode::Light));
        assert_eq!(parse_colorfgbg("invalid"), None);
        assert_eq!(parse_colorfgbg(""), None);
        assert_eq!(parse_colorfgbg("15;"), None);
    }

    #[test]
    fn test_term_background_parsing() {
        assert_eq!(parse_term_background("light"), Some(TerminalMode::Light));
        assert_eq!(parse_term_background("LIGHT"), Some(TerminalMode::Light));
        assert_eq!(parse_term_background("white"), Some(TerminalMode::Light));
        assert_eq!(parse_term_background("dark"), Some(TerminalMode::Dark));
        assert_eq!(parse_term_background("DARK"), Some(TerminalMode::Dark));
        assert_eq!(parse_term_background("black"), Some(TerminalMode::Dark));
        assert_eq!(parse_term_background("invalid"), None);
    }

    #[test]
    fn test_osc11_response_parsing() {
        // 4-digit hex
        assert_eq!(
            parse_osc11_response("\x1b]11;rgb:ffff/ffff/ffff\x1b\\"),
            Some((65535, 65535, 65535))
        );
        assert_eq!(
            parse_osc11_response("\x1b]11;rgb:0000/0000/0000\x07"),
            Some((0, 0, 0))
        );
        assert_eq!(
            parse_osc11_response("\x1b]11;rgb:1234/5678/9abc\x1b\\"),
            Some((0x1234, 0x5678, 0x9abc))
        );

        // 2-digit hex
        assert_eq!(
            parse_osc11_response("\x1b]11;rgb:ff/ee/dd\x1b\\"),
            Some((0xffff, 0xeeee, 0xdddd))
        );

        // 1-digit hex
        assert_eq!(
            parse_osc11_response("\x1b]11;rgb:f/e/d\x1b\\"),
            Some((0xffff, 0xeeee, 0xdddd))
        );

        // Malformed cases
        assert_eq!(parse_osc11_response(""), None);
        assert_eq!(parse_osc11_response("invalid"), None);
        assert_eq!(parse_osc11_response("\x1b]11;rgb:1234/5678\x1b\\"), None);
        assert_eq!(
            parse_osc11_response("\x1b]11;rgb:1234/5678/9abc/def0\x1b\\"),
            None
        );
        assert_eq!(
            parse_osc11_response("\x1b]11;rgb:gggg/0000/0000\x1b\\"),
            None
        );
    }

    #[test]
    fn test_luminance_and_classification() {
        assert_eq!(classify_luminance(0, 0, 0), TerminalMode::Dark);
        assert_eq!(classify_luminance(65535, 65535, 65535), TerminalMode::Light);
        // Dark gray
        assert_eq!(classify_luminance(8000, 8000, 8000), TerminalMode::Dark);
        // Pure white
        assert!(relative_luminance(65535, 65535, 65535) > 0.99);
        // Pure black
        assert!(relative_luminance(0, 0, 0) < 0.01);
    }
}
