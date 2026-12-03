//! ASCII fast-path text utilities shared across diff-analysis passes.

/// Trims leading and trailing Unicode whitespace identically to [`str::trim`],
/// using a byte-level ASCII scan on the common path and delegating to
/// [`str::trim`] only when a boundary byte is non-ASCII (`>= 0x80`).
#[inline]
pub(crate) fn trim_ascii_fast(s: &str) -> &str {
    let bytes = s.as_bytes();
    let mut start = 0usize;
    let mut end = bytes.len();
    while start < end && is_ascii_unicode_whitespace(bytes[start]) {
        start += 1;
    }
    if start < end && bytes[start] >= 0x80 {
        return trim_unicode_fallback(&s[start..]);
    }
    while end > start && is_ascii_unicode_whitespace(bytes[end - 1]) {
        end -= 1;
    }
    if end > start && bytes[end - 1] >= 0x80 {
        return trim_unicode_fallback(&s[start..end]);
    }
    &s[start..end]
}

#[inline]
fn is_ascii_unicode_whitespace(b: u8) -> bool {
    matches!(b, b' ' | 0x09..=0x0d)
}

#[cold]
#[inline(never)]
fn trim_unicode_fallback(s: &str) -> &str {
    s.trim()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_trim_ascii_fast_matches_std_on_all_ascii_bytes() {
        for b in 0u8..=127 {
            let ch = b as char;
            let s = format!("{ch}abc{ch}");
            assert_eq!(trim_ascii_fast(&s), s.trim(), "byte 0x{b:02x}");
            let single = ch.to_string();
            assert_eq!(trim_ascii_fast(&single), single.trim(), "single 0x{b:02x}");
        }
    }

    #[test]
    fn test_trim_ascii_fast_unicode_and_boundary_cases() {
        let cases = [
            "",
            "   \t\r\n\x0b\x0c  ",
            "plain",
            "  \t hello world \r\n",
            "\x0bvertical\x0c",
            "\u{00A0}nbsp\u{00A0}",
            "  \u{00A0}mixed leading and trailing\u{00A0}\t ",
            "\u{0085}nel\u{0085}",
            "\u{3000}ideographic\u{3000}",
            " \u{3000}\u{00A0}\u{0085} ",
            "  café  ",
            "é",
            "  é",
            "é  ",
            "a\u{00A0}b",
        ];
        for s in cases {
            assert_eq!(trim_ascii_fast(s), s.trim(), "case {s:?}");
        }
    }
}
