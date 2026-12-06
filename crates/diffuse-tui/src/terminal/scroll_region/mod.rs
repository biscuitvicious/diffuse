//! Buffer-driven `DECSTBM` scroll-region planner and ANSI emitter.
//!
//! Compares the previous terminal screen [`Buffer`] against the next rendered
//! [`Buffer`] to detect vertical viewport shifts, emit a compact `DECSTBM` +
//! `CUP` + `DL`/`IL` escape sequence, and synchronize the shadow screen buffer
//! so Ratatui's cell diff only paints newly exposed rows and changed chrome.

use std::{
    hash::{Hash, Hasher},
    io::{self, Write},
};

use ratatui::{
    buffer::{Buffer, Cell},
    layout::Rect,
    style::{Color, Modifier},
};

/// Minimal FNV-1a 64-bit hasher for fast non-cryptographic row fingerprinting.
struct FnvHasher(u64);

impl Default for FnvHasher {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Hasher for FnvHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

/// Minimum number of matching shifted non-blank rows required before evaluating
/// a candidate scroll delta.
const MIN_MATCHING_ROWS: usize = 3;

/// Minimum height (rows) for scroll-region shifting to be worthwhile.
const MIN_SCROLL_SCREEN_HEIGHT: usize = 6;

/// Minimum estimated ANSI wire-byte savings required before emitting the
/// ~24-byte `DECSTBM` + `CUP` + `DL`/`IL` + reset sequence.
const MIN_SAVED_BYTES: i64 = 128;

/// Approximate ANSI cursor-positioning escape length (`\x1b[row;colH`).
const CURSOR_MOVE_BYTES: usize = 8;

/// Vertical scroll direction inside a `DECSTBM` region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScrollDirection {
    /// Content moves upward on screen (user scrolled down through the
    /// document), exposing blank lines at the bottom of the region (`DL` at
    /// region top).
    Up,
    /// Content moves downward on screen (user scrolled up through the
    /// document), exposing blank lines at the top of the region (`IL` at
    /// region top).
    Down,
}

/// Planned `DECSTBM` scroll operation over 0-based row range `top..bottom`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScrollPlan {
    /// 0-based half-open row range (`top..bottom`) to scroll.
    pub top: u16,
    pub bottom: u16,
    /// Number of rows to shift (`1..bottom - top`).
    pub lines: u16,
    /// Direction of on-screen content motion.
    pub direction: ScrollDirection,
    /// Net estimated ANSI wire-byte reduction compared to an unshifted diff.
    pub saved_bytes: usize,
}

impl ScrollPlan {
    /// Signed shift for telemetry (`+lines` when content moves up / scrolling
    /// down through the diff, `-lines` when content moves down).
    #[must_use]
    pub const fn signed_delta(self) -> i32 {
        match self.direction {
            ScrollDirection::Up => self.lines as i32,
            ScrollDirection::Down => -(self.lines as i32),
        }
    }
}

/// Cached per-row hashes, blank flags, and estimated full-row serialized ANSI
/// byte costs for a rendered [`Buffer`], reused across consecutive frames to
/// halve hashing work.
pub(crate) struct RowFingerprints {
    area: Rect,
    hashes: Vec<u64>,
    blanks: Vec<bool>,
    full_bytes: Vec<usize>,
}

impl RowFingerprints {
    /// Compute fingerprints and serialized row byte costs for every row of
    /// `buf` in a single linear pass.
    #[must_use]
    pub(crate) fn compute(buf: &Buffer) -> Self {
        let w = buf.area.width as usize;
        let h = buf.area.height as usize;
        let content_w = w.saturating_sub(1);
        let mut hashes = Vec::with_capacity(h);
        let mut blanks = Vec::with_capacity(h);
        let mut full_bytes = Vec::with_capacity(h);

        for y in 0..h {
            let row = &buf.content[y * w..(y + 1) * w];
            let mut hasher = FnvHasher::default();
            let mut blank = true;
            let mut row_bytes = 0usize;
            for (x, cell) in row.iter().enumerate() {
                let sym = cell.symbol();
                if x < content_w {
                    if sym != " " {
                        blank = false;
                    }
                    sym.hash(&mut hasher);
                    cell.fg.hash(&mut hasher);
                    cell.bg.hash(&mut hasher);
                    cell.modifier.hash(&mut hasher);
                }
                row_bytes += cell_wire_bytes(row, x);
            }
            hashes.push(hasher.finish());
            blanks.push(blank);
            full_bytes.push(row_bytes);
        }

        Self {
            area: buf.area,
            hashes,
            blanks,
            full_bytes,
        }
    }
}

#[inline]
const fn color_sgr_bytes(color: Color) -> usize {
    match color {
        Color::Reset
        | Color::Black
        | Color::Red
        | Color::Green
        | Color::Yellow
        | Color::Blue
        | Color::Magenta
        | Color::Cyan
        | Color::Gray
        | Color::DarkGray
        | Color::LightRed
        | Color::LightGreen
        | Color::LightYellow
        | Color::LightBlue
        | Color::LightMagenta
        | Color::LightCyan
        | Color::White => 2,
        Color::Indexed(_) => 8,
        Color::Rgb(_, _, _) => 14,
    }
}

/// Estimate the serialized ANSI wire bytes emitted for `row[x]`: UTF-8 symbol
/// length plus SGR framing and `fg`/`bg`/modifier escape parameters on style
/// transitions (and cursor move at `x == 0`).
#[inline]
pub(crate) fn cell_wire_bytes(row: &[Cell], x: usize) -> usize {
    let cell = &row[x];
    let mut bytes = cell.symbol().len();
    if x == 0 {
        bytes += CURSOR_MOVE_BYTES + 3 + color_sgr_bytes(cell.fg) + color_sgr_bytes(cell.bg);
        if !cell.modifier.is_empty() {
            bytes += 3;
        }
        return bytes;
    }
    let left = &row[x - 1];
    let fg_changed = cell.fg != left.fg;
    let bg_changed = cell.bg != left.bg;
    let mod_changed = cell.modifier != left.modifier;
    if fg_changed || bg_changed || mod_changed {
        bytes += 3;
        if fg_changed {
            bytes += color_sgr_bytes(cell.fg);
        }
        if bg_changed {
            bytes += color_sgr_bytes(cell.bg);
        }
        if mod_changed {
            bytes += 3;
        }
    }
    bytes
}

/// Parse `DIFFUSE_SCROLL_REGION` (`0`/`false`/`off`/`no` disables; default on).
#[must_use]
pub(crate) fn parse_scroll_region_env(value: Option<&str>) -> bool {
    !matches!(
        value.map(str::trim),
        Some(v)
            if v.eq_ignore_ascii_case("0")
                || v.eq_ignore_ascii_case("false")
                || v.eq_ignore_ascii_case("off")
                || v.eq_ignore_ascii_case("no")
    )
}

/// Resolve whether `DECSTBM` scroll-region shifting is enabled from env.
#[must_use]
pub(crate) fn scroll_region_enabled_from_env() -> bool {
    parse_scroll_region_env(std::env::var("DIFFUSE_SCROLL_REGION").ok().as_deref())
}

/// Sentinel cell written into newly exposed rows of the shadow screen buffer.
///
/// Uses a non-control Private Use Area glyph (display width 1, never panics
/// `cell_width` and never triggers wide-char diff paths) combined with
/// `RAPID_BLINK | HIDDEN` so it never matches any rendered cell, guaranteeing
/// that `Buffer::diff_iter` repaints 100% of newly exposed rows regardless of
/// terminal BCE behavior.
#[must_use]
fn invalidated_cell() -> Cell {
    let mut cell = Cell::EMPTY;
    cell.set_symbol("\u{E000}");
    cell.modifier = Modifier::RAPID_BLINK | Modifier::HIDDEN;
    cell
}

fn row_diff_bytes(
    prev: &Buffer,
    prev_fp: &RowFingerprints,
    prev_y: usize,
    next: &Buffer,
    next_fp: &RowFingerprints,
    next_y: usize,
) -> usize {
    let w = prev.area.width as usize;
    let p = &prev.content[prev_y * w..(prev_y + 1) * w];
    let n = &next.content[next_y * w..(next_y + 1) * w];
    // Fast path: when content columns `0..w-1` have matching fingerprints, only
    // verify the rightmost scrollbar column if the content slice matches.
    if prev_fp.hashes[prev_y] == next_fp.hashes[next_y] && p[..w - 1] == n[..w - 1] {
        return if p[w - 1] != n[w - 1] {
            CURSOR_MOVE_BYTES + cell_wire_bytes(n, w - 1)
        } else {
            0
        };
    }
    let mut bytes = 0usize;
    let mut prev_emitted = false;
    for x in 0..w {
        if p[x] != n[x] {
            if !prev_emitted && x > 0 {
                bytes += CURSOR_MOVE_BYTES;
            }
            bytes += cell_wire_bytes(n, x);
            prev_emitted = true;
        } else {
            prev_emitted = false;
        }
    }
    bytes
}

/// Analyze `prev` and `next` screen buffers using precomputed
/// [`RowFingerprints`] to find an optimal `DECSTBM` scroll region when
/// vertical shifting saves substantial ANSI wire output.
#[must_use]
pub(crate) fn plan_scroll_region_with_fingerprints(
    prev: &Buffer,
    prev_fp: &RowFingerprints,
    next: &Buffer,
    next_fp: &RowFingerprints,
) -> Option<ScrollPlan> {
    if prev.area != next.area || prev_fp.area != prev.area || next_fp.area != next.area {
        return None;
    }
    let w = prev.area.width as usize;
    let h = prev.area.height as usize;
    if w < 4 || h < MIN_SCROLL_SCREEN_HEIGHT {
        return None;
    }

    // Vote for the dominant non-zero vertical shift delta = prev_y - next_y.
    let mut votes = vec![0usize; 2 * h + 1];
    for y in 0..h {
        if prev_fp.hashes[y] == next_fp.hashes[y] || next_fp.blanks[y] {
            continue;
        }
        let target = next_fp.hashes[y];
        for p in 0..h {
            if p == y || prev_fp.blanks[p] {
                continue;
            }
            if prev_fp.hashes[p] == target {
                let delta = p as isize - y as isize;
                votes[(delta + h as isize) as usize] += 1;
            }
        }
    }

    let mut best_delta: isize = 0;
    let mut best_votes: usize = 0;
    for (idx, &count) in votes.iter().enumerate() {
        let delta = idx as isize - h as isize;
        if delta == 0 {
            continue;
        }
        if count > best_votes {
            best_votes = count;
            best_delta = delta;
        }
    }
    if best_votes < MIN_MATCHING_ROWS {
        return None;
    }

    let d = best_delta.unsigned_abs();
    if d == 0 || d >= h {
        return None;
    }

    // Per-row estimated ANSI wire bytes for unshifted diff vs full-row repaint
    // of newly exposed rows, plus prefix sums to evaluate every (top, bottom)
    // candidate in O(1).
    let unshifted: Vec<usize> = (0..h)
        .map(|y| row_diff_bytes(prev, prev_fp, y, next, next_fp, y))
        .collect();
    let mut ps_exp = vec![0i64; h + 1];
    for y in 0..h {
        ps_exp[y + 1] = ps_exp[y] + (next_fp.full_bytes[y] as i64 - unshifted[y] as i64);
    }

    let (direction, best_savings, best_top, best_bottom) = if best_delta > 0 {
        let mut ps_body = vec![0i64; h - d + 1];
        for y in 0..(h - d) {
            let shifted = row_diff_bytes(prev, prev_fp, y + d, next, next_fp, y);
            ps_body[y + 1] = ps_body[y] + (unshifted[y] as i64 - shifted as i64);
        }
        let mut best = (0i64, 0usize, 0usize);
        for top in 0..(h - d) {
            for bottom in (top + d + 1)..=h {
                let body_gain = ps_body[bottom - d] - ps_body[top];
                let exposed_cost = ps_exp[bottom] - ps_exp[bottom - d];
                let savings = body_gain - exposed_cost;
                if savings > best.0
                    || (savings == best.0 && savings > 0 && (bottom - top) < (best.2 - best.1))
                {
                    best = (savings, top, bottom);
                }
            }
        }
        (ScrollDirection::Up, best.0, best.1, best.2)
    } else {
        let mut ps_body = vec![0i64; h + 1];
        for y in d..h {
            let shifted = row_diff_bytes(prev, prev_fp, y - d, next, next_fp, y);
            ps_body[y + 1] = ps_body[y] + (unshifted[y] as i64 - shifted as i64);
        }
        let mut best = (0i64, 0usize, 0usize);
        for top in 0..(h - d) {
            for bottom in (top + d + 1)..=h {
                let body_gain = ps_body[bottom] - ps_body[top + d];
                let exposed_cost = ps_exp[top + d] - ps_exp[top];
                let savings = body_gain - exposed_cost;
                if savings > best.0
                    || (savings == best.0 && savings > 0 && (bottom - top) < (best.2 - best.1))
                {
                    best = (savings, top, bottom);
                }
            }
        }
        (ScrollDirection::Down, best.0, best.1, best.2)
    };

    if best_savings < MIN_SAVED_BYTES {
        return None;
    }

    Some(ScrollPlan {
        top: best_top as u16,
        bottom: best_bottom as u16,
        lines: d as u16,
        direction,
        saved_bytes: best_savings as usize,
    })
}

/// Convenience wrapper computing fingerprints on the fly (used in tests).
#[cfg(test)]
#[must_use]
pub(crate) fn plan_scroll_region(prev: &Buffer, next: &Buffer) -> Option<ScrollPlan> {
    let prev_fp = RowFingerprints::compute(prev);
    let next_fp = RowFingerprints::compute(next);
    plan_scroll_region_with_fingerprints(prev, &prev_fp, next, &next_fp)
}

/// Emit the buffered `DECSTBM` + `CUP` + `DL`/`IL` + `DECSTBM`-reset sequence
/// without flushing, so it stays inside the frame's synchronized update block.
pub(crate) fn write_scroll_region<W: Write>(out: &mut W, plan: ScrollPlan) -> io::Result<()> {
    let top1 = plan.top + 1;
    let bot1 = plan.bottom;
    let op = match plan.direction {
        ScrollDirection::Up => 'M',
        ScrollDirection::Down => 'L',
    };
    write!(
        out,
        "\x1b[0m\x1b[{top1};{bot1}r\x1b[{top1};1H\x1b[{}{op}\x1b[r",
        plan.lines
    )
}

/// Apply `plan` to the shadow `screen` buffer so it matches the terminal state
/// immediately after [`write_scroll_region`], marking newly exposed rows with
/// [`invalidated_cell`] so the subsequent diff repaints them unconditionally.
pub(crate) fn apply_scroll_to_buffer(screen: &mut Buffer, plan: ScrollPlan) {
    let w = screen.area.width as usize;
    let top = plan.top as usize;
    let bot = plan.bottom as usize;
    let n = plan.lines as usize;
    debug_assert!(top < bot && bot <= screen.area.height as usize && n < bot - top);
    let sentinel = invalidated_cell();
    match plan.direction {
        ScrollDirection::Up => {
            for y in top..(bot - n) {
                let src = (y + n) * w;
                let dst = y * w;
                for x in 0..w {
                    screen.content[dst + x] = screen.content[src + x].clone();
                }
            }
            for y in (bot - n)..bot {
                let row_start = y * w;
                for x in 0..w {
                    screen.content[row_start + x] = sentinel.clone();
                }
            }
        }
        ScrollDirection::Down => {
            for y in ((top + n)..bot).rev() {
                let src = (y - n) * w;
                let dst = y * w;
                for x in 0..w {
                    screen.content[dst + x] = screen.content[src + x].clone();
                }
            }
            for y in top..(top + n) {
                let row_start = y * w;
                for x in 0..w {
                    screen.content[row_start + x] = sentinel.clone();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
