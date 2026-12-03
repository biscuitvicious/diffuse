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
