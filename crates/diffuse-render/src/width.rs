//! Terminal display-width measurement.
//!
//! Single choke point for "how many terminal columns wide is this text".
//! All layout math in the renderer and TUI must go through these helpers
//! rather than touching width crates directly, so there is exactly one
//! notion of width in the codebase:
//!
//! - Boundaries always come from [`unicode_segmentation`] extended grapheme
//!   clusters (never split a cluster).
//! - Column counts come from UAX #11 display widths: CJK wide/fullwidth and
//!   emoji-presentation graphemes occupy two columns, combining and format
//!   characters occupy zero, everything else occupies one, and control
//!   characters count as zero.

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Returns whether every byte in `s` is printable ASCII (`0x20..=0x7e`), where
/// each byte is a standalone 1-column grapheme cluster with no combining marks,
/// control codes, or multi-char ligatures.
#[inline]
pub(crate) fn is_printable_ascii(s: &str) -> bool {
    s.as_bytes().iter().all(|&b| (0x20..0x7f).contains(&b))
}

/// Display width of one extended grapheme cluster in terminal columns.
///
/// Measured in isolation: cross-grapheme UAX #11 sequencing rules (e.g. the
/// Arabic Lam-Alef ligature) do not apply. Use this when accumulating
/// widths cluster by cluster, as slicing loops do.
#[inline]
pub fn grapheme_width(glyph: impl AsRef<str>) -> usize {
    let s = glyph.as_ref();
    if is_printable_ascii(s) {
        return s.len();
    }
    if s.contains(char::is_control) {
        return 0;
    }
    s.width()
}

/// Display width of a text run in terminal columns.
///
/// Measured over the whole string so multi-character presentation
/// sequences (emoji modifiers, ZWJ sequences, regional-indicator pairs)
/// resolve exactly as terminals render them. Note this can differ from the
/// sum of [`grapheme_width`] over the string where UAX #11 assigns a
/// multi-grapheme sequence a single column.
#[inline]
pub fn display_width(text: impl AsRef<str>) -> usize {
    let s = text.as_ref();
    if is_printable_ascii(s) {
        return s.len();
    }
    if s.contains(char::is_control) {
        let filtered: String = s.chars().filter(|c| !c.is_control()).collect();
        return filtered.width();
    }
    s.width()
}

/// Display width of a single character in terminal columns; control
/// characters count as zero.
#[inline]
pub fn char_width(c: char) -> usize {
    if (0x20..0x7f).contains(&(c as u32)) {
        return 1;
    }
    c.width().unwrap_or(0)
}

/// Default fallback width in terminal columns when not attached to a terminal.
pub const DEFAULT_TERMINAL_WIDTH: usize = 80;

/// Detect the active terminal column width, falling back to
/// [`DEFAULT_TERMINAL_WIDTH`] (80) if no terminal is attached or dimensions
/// cannot be determined.
#[must_use]
pub fn detect_terminal_width() -> usize {
    detect_terminal_width_opt().unwrap_or(DEFAULT_TERMINAL_WIDTH)
}

/// Detect the active terminal column width if available.
///
/// Evaluates:
/// 1. `COLUMNS` environment variable
/// 2. Unix `ioctl(TIOCGWINSZ)` on stdout, stderr, stdin, or `/dev/tty`
/// 3. Windows `GetConsoleScreenBufferInfo` on `STD_OUTPUT_HANDLE` or
///    `STD_ERROR_HANDLE`
#[must_use]
pub fn detect_terminal_width_opt() -> Option<usize> {
    if let Ok(val) = std::env::var("COLUMNS")
        && let Ok(cols) = val.trim().parse::<usize>()
        && cols > 0
    {
        return Some(cols);
    }
    #[cfg(unix)]
    if let Some(cols) = query_terminal_cols_unix() {
        return Some(cols);
    }
    #[cfg(windows)]
    if let Some(cols) = query_terminal_cols_windows() {
        return Some(cols);
    }
    None
}

#[cfg(unix)]
fn query_fd_cols_unix(fd: libc::c_int) -> Option<usize> {
    let mut winsize = libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    if unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &mut winsize) } == 0 && winsize.ws_col > 0 {
        Some(winsize.ws_col as usize)
    } else {
        None
    }
}

#[cfg(unix)]
fn query_terminal_cols_unix() -> Option<usize> {
    use std::{fs::File, io::IsTerminal, os::fd::AsRawFd};

    let stdout = std::io::stdout();
    if stdout.is_terminal()
        && let Some(cols) = query_fd_cols_unix(stdout.as_raw_fd())
    {
        return Some(cols);
    }
    let stderr = std::io::stderr();
    if stderr.is_terminal()
        && let Some(cols) = query_fd_cols_unix(stderr.as_raw_fd())
    {
        return Some(cols);
    }
    let stdin = std::io::stdin();
    if stdin.is_terminal()
        && let Some(cols) = query_fd_cols_unix(stdin.as_raw_fd())
    {
        return Some(cols);
    }
    if let Ok(tty) = File::open("/dev/tty")
        && let Some(cols) = query_fd_cols_unix(tty.as_raw_fd())
    {
        return Some(cols);
    }
    None
}

#[cfg(windows)]
fn query_terminal_cols_windows() -> Option<usize> {
    use windows_sys::Win32::{
        Foundation::INVALID_HANDLE_VALUE,
        System::Console::{
            CONSOLE_SCREEN_BUFFER_INFO, GetConsoleScreenBufferInfo, GetStdHandle, STD_ERROR_HANDLE,
            STD_OUTPUT_HANDLE,
        },
    };

    for std_handle in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: `GetStdHandle` and `GetConsoleScreenBufferInfo` only inspect
        // the process's console handle and write into our initialized struct.
        let handle = unsafe { GetStdHandle(std_handle) };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            continue;
        }
        let mut info: CONSOLE_SCREEN_BUFFER_INFO = unsafe { std::mem::zeroed() };
        if unsafe { GetConsoleScreenBufferInfo(handle, &mut info) } != 0 {
            let cols = info.srWindow.Right.saturating_sub(info.srWindow.Left) + 1;
            if cols > 0 {
                return Some(cols as usize);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_width_basics() {
        assert_eq!(char_width('a'), 1);
        assert_eq!(char_width('\x1b'), 0);
        assert_eq!(char_width('\n'), 0);
        assert_eq!(grapheme_width("✅"), 2);
        assert_eq!(grapheme_width("💬"), 2);
        assert_eq!(grapheme_width("e\u{301}"), 1);
        assert_eq!(display_width("a✅b"), 4);
        assert_eq!(display_width(""), 0);
        assert_eq!(display_width("hello world! ~"), 14);
        assert_eq!(display_width("a\x00b\x1fc\x7fd"), 4);
        assert_eq!(display_width("a\r\nb\u{0085}c"), 3);
        assert_eq!(grapheme_width("a"), 1);
        assert_eq!(grapheme_width("\x07"), 0);
        assert_eq!(grapheme_width("\r"), 0);
        assert_eq!(grapheme_width("\r\n"), 0);
        assert_eq!(grapheme_width("\u{0085}"), 0);
        assert_eq!(char_width(' '), 1);
        assert_eq!(char_width('~'), 1);
        assert_eq!(char_width('\x7f'), 0);
        assert_eq!(char_width('中'), 2);
    }

    #[test]
    fn test_display_differs_from_grapheme_sum_on_ligatures() {
        use unicode_segmentation::UnicodeSegmentation;
        // Arabic Lam + Alef: two graphemes, but UAX #11 assigns the ligature
        // a single column when measured as a whole string.
        let ligature = "\u{644}\u{627}";
        assert_eq!(display_width(ligature), 1);
        let per_grapheme: usize = ligature.graphemes(true).map(grapheme_width).sum();
        assert_eq!(per_grapheme, 2);
    }

    #[test]
    fn test_detect_terminal_width_fallback() {
        let width = detect_terminal_width();
        assert!(width >= DEFAULT_TERMINAL_WIDTH || width > 0);
    }
}
