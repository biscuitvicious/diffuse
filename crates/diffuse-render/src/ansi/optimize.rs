//! Redundant ANSI SGR escape sequence elimination and optimization.

use std::{
    borrow::Cow,
    fmt::{self, Write},
};

/// Streaming byte parser for semicolon-separated decimal CSI SGR parameters
/// (no intermediate `Vec`/`SmallVec` allocation). Empty body yields no items.
struct CsiParams<'a> {
    bytes: &'a [u8],
    pos: usize,
    done: bool,
}

impl<'a> CsiParams<'a> {
    #[inline]
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            pos: 0,
            done: bytes.is_empty(),
        }
    }

    #[inline]
    fn next(&mut self) -> Result<Option<u32>, ()> {
        if self.done {
            return Ok(None);
        }
        let mut val: u32 = 0;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            self.pos += 1;
            if b == b';' {
                return Ok(Some(val));
            }
            if b.is_ascii_digit() {
                val = val
                    .checked_mul(10)
                    .ok_or(())?
                    .checked_add(u32::from(b - b'0'))
                    .ok_or(())?;
            } else {
                return Err(());
            }
        }
        self.done = true;
        Ok(Some(val))
    }
}

/// A tracked SGR cell color: the `None` state of the holding `Option` is
/// the default. Basic SGR colors (`31`, `103`, …) compare equal to their
/// 256-palette twins (`38;5;1`, `48;5;11`, …) — same cell, different
/// spelling.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SgrColor {
    Fixed(u8),
    Rgb(u8, u8, u8),
}

/// The tracked subset of SGR cell state relevant to one line.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct SgrState {
    fg: Option<SgrColor>,
    bg: Option<SgrColor>,
    bold: bool,
    dim: bool,
    italic: bool,
    underline: bool,
    strike: bool,
}

impl SgrState {
    /// Parse and apply one CSI SGR parameter body (`ESC [ <body> m`) directly
    /// from raw bytes in a single pass. Returns `false` when the body contains
    /// unmodeled codes, colon-separated subparameters, or overflowing integers
    /// — the caller must emit the sequence and stop trusting its tracked state
    /// until a full reset.
    #[inline]
    fn apply_csi_bytes(&mut self, body: &[u8]) -> bool {
        let mut params = CsiParams::new(body);
        // `ext_color(38|48)` consumes the mode + color words that follow.
        let ext_color = |params: &mut CsiParams<'_>, colored: &mut Option<SgrColor>| -> bool {
            let Ok(mode) = params.next() else {
                return false;
            };
            match mode {
                Some(5) => {
                    let Ok(Some(n)) = params.next() else {
                        return false;
                    };
                    if n > 255 {
                        return false;
                    }
                    *colored = Some(SgrColor::Fixed(n as u8));
                    true
                }
                Some(2) => {
                    let mut rgb = [0u8; 3];
                    for c in &mut rgb {
                        let Ok(Some(n)) = params.next() else {
                            return false;
                        };
                        if n > 255 {
                            return false;
                        }
                        *c = n as u8;
                    }
                    *colored = Some(SgrColor::Rgb(rgb[0], rgb[1], rgb[2]));
                    true
                }
                _ => false,
            }
        };
        loop {
            let p = match params.next() {
                Ok(Some(p)) => p,
                Ok(None) => return true,
                Err(()) => return false,
            };
            match p {
                0 => *self = SgrState::default(),
                1 => self.bold = true,
                2 => self.dim = true,
                3 => self.italic = true,
                4 => self.underline = true,
                9 => self.strike = true,
                22 => {
                    self.bold = false;
                    self.dim = false;
                }
                23 => self.italic = false,
                24 => self.underline = false,
                29 => self.strike = false,
                30..=37 => self.fg = Some(SgrColor::Fixed((p - 30) as u8)),
                39 => self.fg = None,
                90..=97 => self.fg = Some(SgrColor::Fixed((p - 90 + 8) as u8)),
                40..=47 => self.bg = Some(SgrColor::Fixed((p - 40) as u8)),
                49 => self.bg = None,
                100..=107 => self.bg = Some(SgrColor::Fixed((p - 100 + 8) as u8)),
                38 => {
                    if !ext_color(&mut params, &mut self.fg) {
                        return false;
                    }
                }
                48 => {
                    if !ext_color(&mut params, &mut self.bg) {
                        return false;
                    }
                }
                _ => return false,
            }
        }
    }
}

/// Returns `true` when `body` parses cleanly and every parameter is `0`
/// (including empty body `ESC[m`), indicating a full SGR reset.
#[inline]
fn is_csi_full_reset(body: &[u8]) -> bool {
    let mut params = CsiParams::new(body);
    loop {
        match params.next() {
            Ok(Some(0)) => {}
            Ok(Some(_)) | Err(()) => return false,
            Ok(None) => return true,
        }
    }
}

/// Collapse redundant SGR sequences within one terminal line: a sequence
/// whose parameters change nothing about the tracked cell state is dropped.
///
/// Pure deletion machine — output bytes are always a subsequence of input,
/// so rendering can only lose redundancy, never meaning. State starts at
/// the SGR default per call (lines render independently); non-SGR escapes
/// (`\x1b[K`, …) pass through untouched. Sequences outside the model are
/// emitted verbatim and poison tracking until a full reset, so an exotic
/// code can never cause a later code to be wrongly dropped.
///
/// Streams into any `fmt::Write` sink so renderers never materialize an
/// intermediate string: this is the single implementation backing
/// [`optimize_ansi_line`].
pub fn write_optimized_ansi_line<W: Write>(out: &mut W, line: &str) -> fmt::Result {
    let bytes = line.as_bytes();
    let mut last_copied = 0;
    let mut state = SgrState::default();
    // `false` once an unmodeled sequence escapes tracking.
    let mut known = true;
    let mut i = 0;
    while let Some(rel) = line[i..].find('\x1b') {
        i += rel;
        // Scan a CSI body. Colons ride along so colon-form SGR (`38:5:1`,
        // which real terminals apply) is recognised as unmodeled rather
        // than silently passed through untracked; anything else ending in
        // a non-`m` final byte is not SGR and passes through untouched.
        if i + 1 >= bytes.len() || bytes[i + 1] != b'[' {
            i += 1;
            continue;
        }
        let mut j = i + 2;
        while j < bytes.len() && (bytes[j].is_ascii_digit() || bytes[j] == b';' || bytes[j] == b':')
        {
            j += 1;
        }
        if j >= bytes.len() || bytes[j] != b'm' {
            i += 1;
            continue;
        }
        // Bytes [i..=j]: one SGR-shaped sequence with body [i+2..j].
        let body = &bytes[i + 2..j];
        // Shared emitter for kept sequences.
        macro_rules! keep {
            () => {
                out.write_str(&line[last_copied..=j])?;
                last_copied = j + 1;
            };
        }
        if !known {
            // Conservatively emit; a full reset re-establishes knowledge.
            keep!();
            if is_csi_full_reset(body) {
                known = true;
                state = SgrState::default();
            }
            i = j + 1;
            continue;
        }
        let mut sim = state;
        if sim.apply_csi_bytes(body) {
            if sim == state {
                // No-op: drop the sequence.
                out.write_str(&line[last_copied..i])?;
                last_copied = j + 1;
            } else {
                keep!();
                state = sim;
            }
        } else {
            keep!();
            known = false;
        }
        i = j + 1;
    }
    out.write_str(&line[last_copied..])?;
    Ok(())
}

/// Convenience over [`write_optimized_ansi_line`] for callers that need an
/// owned-or-borrowed string: escape-free input borrows (no allocation),
/// anything else builds exactly once through the writer core.
#[must_use]
pub fn optimize_ansi_line(line: &str) -> Cow<'_, str> {
    if !line.contains('\x1b') {
        return Cow::Borrowed(line);
    }
    let mut out = String::with_capacity(line.len());
    write_optimized_ansi_line(&mut out, line).expect("writing to a String cannot fail");
    Cow::Owned(out)
}

/// Collapse redundant SGR sequences across a multi-line ANSI document,
/// line by line (each line renders independently, so tracking restarts
/// per line — matching what terminal emulators and the TUI's per-line
/// parser assume). Returns borrowed input when it contains no escapes at
/// all; otherwise rebuilds once directly through [`write_optimized_ansi_line`].
#[must_use]
pub fn optimize_ansi(output: &str) -> Cow<'_, str> {
    if !output.contains('\x1b') {
        return Cow::Borrowed(output);
    }
    let mut out = String::with_capacity(output.len());
    for chunk in output.split_inclusive('\n') {
        let body = chunk.strip_suffix('\n').unwrap_or(chunk);
        if !body.contains('\x1b') {
            out.push_str(chunk);
        } else {
            write_optimized_ansi_line(&mut out, body).expect("writing to a String cannot fail");
            if chunk.len() > body.len() {
                out.push('\n');
            }
        }
    }
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_optimize_ansi_drops_repeated_bg() {
        // The tripled row background from the goldens: second assertion is a
        // no-op and must go; the color change stays.
        let line = "\x1b[48;2;38;38;38m    assert_eq\x1b[48;2;38;38;38m\x1b[38;5;147mlet\x1b[39m\x1b[48;2;38;38;38m rest";
        assert_eq!(
            optimize_ansi_line(line).as_ref(),
            "\x1b[48;2;38;38;38m    assert_eq\x1b[38;5;147mlet\x1b[39m rest"
        );
    }

    #[test]
    fn test_optimize_ansi_keeps_state_changes() {
        let line = "\x1b[1mBold\x1b[22m plain \x1b[9mstruck\x1b[29m done";
        assert_eq!(optimize_ansi_line(line).as_ref(), line);
    }

    #[test]
    fn test_optimize_ansi_drops_noop_resets() {
        // FG already default: both the stray {39} and the trailing {0} are
        // no-ops. (Trailing reset with live style is kept — see below.)
        assert_eq!(optimize_ansi_line("plain\x1b[39m").as_ref(), "plain");
        assert_eq!(optimize_ansi_line("plain\x1b[0m").as_ref(), "plain");
        assert_eq!(
            optimize_ansi_line("\x1b[38;5;120mx\x1b[39m\x1b[0m").as_ref(),
            "\x1b[38;5;120mx\x1b[39m"
        );
    }

    #[test]
    fn test_optimize_ansi_never_adds_bytes() {
        // Pure deletion machine: no trailing reset is synthesized even with
        // live style — output is always a subsequence of input. (Our emitters
        // terminate every line explicitly, so no leak arises in practice.)
        assert_eq!(
            optimize_ansi_line("\x1b[38;5;120mabc").as_ref(),
            "\x1b[38;5;120mabc"
        );
    }

    #[test]
    fn test_optimize_ansi_tracks_dim_separate_from_bold() {
        // 22 clears both bold and dim: the second 22 is redundant, and bold
        // set while dim is live must still emit.
        assert_eq!(
            optimize_ansi_line("\x1b[2mdim\x1b[22m\x1b[22m").as_ref(),
            "\x1b[2mdim\x1b[22m"
        );
        assert_eq!(
            optimize_ansi_line("\x1b[2m\x1b[1mboth\x1b[22m").as_ref(),
            "\x1b[2m\x1b[1mboth\x1b[22m"
        );
    }

    #[test]
    fn test_optimize_ansi_basic_and_extended_color_equivalence() {
        // 31 and 38;5;1 address the same cell color: the repeat drops.
        assert_eq!(
            optimize_ansi_line("\x1b[38;5;1m\x1b[31mred").as_ref(),
            "\x1b[38;5;1mred"
        );
        assert_eq!(
            optimize_ansi_line("\x1b[41m\x1b[48;5;1mbg").as_ref(),
            "\x1b[41mbg"
        );
    }

    #[test]
    fn test_optimize_ansi_unknown_codes_force_conservative_mode() {
        // 7 (reverse video) is outside the model: keep it, and keep
        // everything after it until a full reset re-establishes knowledge.
        assert_eq!(
            optimize_ansi_line("\x1b[7m\x1b[31m\x1b[31m\x1b[0m\x1b[31mok").as_ref(),
            "\x1b[7m\x1b[31m\x1b[31m\x1b[0m\x1b[31mok"
        );
    }

    #[test]
    fn test_optimize_ansi_passes_through_non_sgr() {
        // Erase-line and friends are not SGR: untouched, state undisturbed.
        assert_eq!(
            optimize_ansi_line("ab\x1b[K\x1b[31mcd").as_ref(),
            "ab\x1b[K\x1b[31mcd"
        );
        assert_eq!(optimize_ansi_line("").as_ref(), "");
        assert_eq!(optimize_ansi_line("plain text").as_ref(), "plain text");
    }

    #[test]
    fn test_optimize_ansi_fused_and_empty_reset() {
        // Fused italic+color kept whole; bare ESC[m resets.
        assert_eq!(
            optimize_ansi_line("\x1b[3;38;5;203mx\x1b[23m\x1b[39m").as_ref(),
            "\x1b[3;38;5;203mx\x1b[23m\x1b[39m"
        );
        assert_eq!(optimize_ansi_line("x\x1b[m").as_ref(), "x");
    }

    #[test]
    fn test_optimize_ansi_multiline_and_fast_paths() {
        // No escapes at all: borrowed, byte-identical.
        let plain = "no escapes\nhere\n";
        assert!(matches!(optimize_ansi(plain), Cow::Borrowed(_)));
        // Mixed lines: only the redundant line is rewritten, endings kept.
        let doc = "plain\n\x1b[48;5;1m\x1b[48;5;1mbg\x1b[0m\ntail";
        assert_eq!(
            optimize_ansi(doc).as_ref(),
            "plain\n\x1b[48;5;1mbg\x1b[0m\ntail"
        );
        // Fully clean input rebuilds identically through the writer core (the
        // Borrowed fast path covers escape-free input only).
        let clean = "\x1b[31mred\x1b[39m\n";
        assert_eq!(optimize_ansi(clean).as_ref(), clean);
    }

    #[test]
    fn test_write_optimized_ansi_line_matches_cow() {
        // The writer core and the Cow convenience wrapper must agree exactly
        // on every input class: kept, dropped, unknown, and plain.
        let inputs = [
            "",
            "plain text",
            "\x1b[48;2;38;38;38m    assert_eq\x1b[48;2;38;38;38m\x1b[38;5;147mlet\x1b[39m rest",
            "\x1b[1mBold\x1b[22m plain \x1b[9mstruck\x1b[29m done\x1b[0m",
            "\x1b[7m\x1b[31m\x1b[31m\x1b[0m\x1b[31mok",
            "ab\x1b[K\x1b[31mcd",
            "\x1b[3;38;5;203mx\x1b[23m\x1b[39m",
            "\x1b[38;5;1m\x1b[31mred",
        ];
        for input in inputs {
            let mut buf = String::new();
            write_optimized_ansi_line(&mut buf, input).expect("String write");
            assert_eq!(
                buf,
                optimize_ansi_line(input).as_ref(),
                "writer/Cow agree for {input:?}"
            );
        }
    }

    #[test]
    fn test_optimize_ansi_parser_edge_cases() {
        // Empty semicolon parameters treat omitted slots as 0 (reset).
        assert_eq!(optimize_ansi_line("\x1b[;mplain").as_ref(), "plain");
        assert_eq!(
            optimize_ansi_line("\x1b[;1mbold\x1b[1;mplain").as_ref(),
            "\x1b[;1mbold\x1b[1;mplain"
        );
        // Overflowing u32 parameter poisons tracking conservatively until
        // reset.
        assert_eq!(
            optimize_ansi_line("\x1b[99999999999999999999m\x1b[31m\x1b[31m\x1b[0m\x1b[31mok")
                .as_ref(),
            "\x1b[99999999999999999999m\x1b[31m\x1b[31m\x1b[0m\x1b[31mok"
        );
        // More than 16 parameters spills SmallVec cleanly and still detects
        // no-ops.
        let many = "\x1b[1;1;1;1;1;1;1;1;1;1;1;1;1;1;1;1;1;1m";
        assert_eq!(
            optimize_ansi_line(&format!("{many}{many}x")).as_ref(),
            format!("{many}x")
        );
        // Trailing bare ESC and non-CSI ESC pass through untouched.
        assert_eq!(optimize_ansi_line("abc\x1b").as_ref(), "abc\x1b");
        assert_eq!(
            optimize_ansi_line("a\x1b]0;title\x07b").as_ref(),
            "a\x1b]0;title\x07b"
        );
        // Colon-form SGR poisons tracking until reset.
        assert_eq!(
            optimize_ansi_line("\x1b[38:5:1m\x1b[31m\x1b[31m\x1b[0mx").as_ref(),
            "\x1b[38:5:1m\x1b[31m\x1b[31m\x1b[0mx"
        );
    }
}
