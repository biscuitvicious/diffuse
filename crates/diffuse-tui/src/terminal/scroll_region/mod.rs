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
    style::Modifier,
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

/// Vertical scroll direction inside a `DECSTBM` region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScrollDirection {
    /// Content moves upward on screen (user scrolled down through the
    /// document), exposing blank lines at the bottom of the region (`DL` at
    /// region top).
    Up,
    /// Content moves downward on screen (user scrolled up through the
    /// document), exposing blank lines at the top of the region (`IL` at region
    /// top).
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
    /// Net cell-write reduction compared to an unshifted full diff.
    pub saved_cells: usize,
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

fn fingerprint_rows(buf: &Buffer, content_w: usize) -> (Vec<u64>, Vec<bool>) {
    let w = buf.area.width as usize;
    let h = buf.area.height as usize;
    let mut hashes = Vec::with_capacity(h);
    let mut blanks = Vec::with_capacity(h);
    for y in 0..h {
        let row = &buf.content[y * w..y * w + content_w];
        let mut hasher = FnvHasher::default();
        let mut blank = true;
        for cell in row {
            let sym = cell.symbol();
            if sym != " " {
                blank = false;
            }
            sym.hash(&mut hasher);
            cell.fg.hash(&mut hasher);
            cell.bg.hash(&mut hasher);
            cell.modifier.hash(&mut hasher);
        }
        hashes.push(hasher.finish());
        blanks.push(blank);
    }
    (hashes, blanks)
}

fn row_diff_cells(prev: &Buffer, prev_y: usize, next: &Buffer, next_y: usize) -> usize {
    let w = prev.area.width as usize;
    let p = &prev.content[prev_y * w..(prev_y + 1) * w];
    let n = &next.content[next_y * w..(next_y + 1) * w];
    p.iter().zip(n.iter()).filter(|(a, b)| a != b).count()
}

/// Analyze `prev` and `next` screen buffers to find an optimal `DECSTBM`
/// scroll region when vertical shifting saves substantial cell writes.
#[must_use]
pub(crate) fn plan_scroll_region(prev: &Buffer, next: &Buffer) -> Option<ScrollPlan> {
    if prev.area != next.area {
        return None;
    }
    let w = prev.area.width as usize;
    let h = prev.area.height as usize;
    if w < 4 || h < MIN_SCROLL_SCREEN_HEIGHT {
        return None;
    }

    // Fingerprint content columns excluding the rightmost 1-column scrollbar so
    // thumb motion does not hide matching diff lines.
    let content_w = w.saturating_sub(1);
    let (prev_hashes, prev_blanks) = fingerprint_rows(prev, content_w);
    let (next_hashes, next_blanks) = fingerprint_rows(next, content_w);

    // Vote for the dominant non-zero vertical shift delta = prev_y - next_y.
    let mut votes = vec![0usize; 2 * h + 1];
    for y in 0..h {
        if prev_hashes[y] == next_hashes[y] || next_blanks[y] {
            continue;
        }
        let target = next_hashes[y];
        for p in 0..h {
            if p == y || prev_blanks[p] {
                continue;
            }
            if prev_hashes[p] == target {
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

    // Exact per-row unshifted diff cost across full screen width (including
    // scrollbar), plus prefix sums to evaluate every (top, bottom) in O(1).
    let unshifted: Vec<usize> = (0..h).map(|y| row_diff_cells(prev, y, next, y)).collect();
    let mut ps_exp = vec![0i64; h + 1];
    for y in 0..h {
        ps_exp[y + 1] = ps_exp[y] + (w as i64 - unshifted[y] as i64);
    }

    let (direction, best_savings, best_top, best_bottom) = if best_delta > 0 {
        let mut ps_body = vec![0i64; h - d + 1];
        for y in 0..(h - d) {
            let shifted = row_diff_cells(prev, y + d, next, y);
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
            let shifted = row_diff_cells(prev, y - d, next, y);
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

    // Require saving at least 2 full rows of cell writes to beat DECSTBM
    // overhead comfortably.
    let min_savings = (2 * w) as i64;
    if best_savings < min_savings {
        return None;
    }

    Some(ScrollPlan {
        top: best_top as u16,
        bottom: best_bottom as u16,
        lines: d as u16,
        direction,
        saved_cells: best_savings as usize,
    })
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
