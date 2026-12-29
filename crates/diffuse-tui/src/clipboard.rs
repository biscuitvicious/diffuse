//! Terminal clipboard output: OSC 52 escape sequence encoding with lazy
//! native OS clipboard fallback via `arboard`.

use std::io;

const BASE64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Encode raw bytes as standard RFC 4648 base64 with `=` padding.
#[must_use]
pub fn base64_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);

        out.push(BASE64_TABLE[(b0 >> 2) as usize] as char);
        out.push(BASE64_TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(BASE64_TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(BASE64_TABLE[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Format an OSC 52 clipboard-write sequence targeting the system clipboard
/// (`c`).
#[must_use]
pub fn format_osc52(text: &str) -> String {
    format!("\x1b]52;c;{}\x07", base64_encode(text.as_bytes()))
}

/// Live-session clipboard writer. Writes OSC 52 first (works over SSH and
/// persists after exit in supporting terminals/multiplexers), then attempts a
/// lazy native `arboard` copy as fallback for terminals without OSC 52.
pub struct ClipboardSink {
    native: Option<arboard::Clipboard>,
    native_attempted: bool,
}

impl Default for ClipboardSink {
    fn default() -> Self {
        Self::new()
    }
}

impl ClipboardSink {
    /// Construct a new lazily initialized clipboard sink.
    #[must_use]
    pub fn new() -> Self {
        Self {
            native: None,
            native_attempted: false,
        }
    }

    /// Copy `text` via OSC 52 and native OS clipboard fallback, ignoring
    /// errors in headless or unsupported environments.
    pub fn copy(&mut self, text: &str, write_osc52: impl FnOnce(&str) -> io::Result<()>) {
        let _ = write_osc52(text);
        if !self.native_attempted {
            self.native_attempted = true;
            self.native = arboard::Clipboard::new().ok();
        }
        if let Some(ref mut cb) = self.native {
            let _ = cb.set_text(text.to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_base64_encode_remainders_utf8_and_whitespace() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foob"), "Zm9vYg==");
        assert_eq!(base64_encode(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_encode("a\tb\n—".as_bytes()), "YQliCuKAlA==");
    }

    #[test]
    fn test_format_osc52_wraps_base64_payload() {
        assert_eq!(format_osc52(""), "\x1b]52;c;\x07");
        assert_eq!(format_osc52("hello"), "\x1b]52;c;aGVsbG8=\x07");
        assert_eq!(format_osc52("a\nb"), "\x1b]52;c;YQpi\x07");
    }
}
