//! Scrollbar track geometry, thumb sizing, subcell eighth-block decomposition,
//! and pointer mapping.

use crate::app::AppState;

impl AppState {
    /// Minimum scrollbar thumb height as a fraction of track height.
    pub const SCROLLBAR_MIN_PERCENT: f64 = 0.12;
    /// Absolute floor for scrollbar thumb height in visual lines.
    pub const SCROLLBAR_MIN_THUMB_LINES: usize = 2;

    /// Scrollbar thumb height for a track of height `track_h` over
    /// `total_vis_lines` visual lines with a `vh`-high viewport, or `None`
    /// when no scrollbar applies. Clamped to at least
    /// [`Self::SCROLLBAR_MIN_PERCENT`] of the track height and at least
    /// [`Self::SCROLLBAR_MIN_THUMB_LINES`].
    pub(crate) fn scrollbar_thumb_size(
        track_h: usize,
        vh: usize,
        total_vis_lines: usize,
    ) -> Option<usize> {
        if total_vis_lines <= vh {
            return None;
        }
        let max_thumb = track_h.saturating_sub(1);
        if max_thumb < Self::SCROLLBAR_MIN_THUMB_LINES {
            return None;
        }
        let min_thumb = ((track_h as f64 * Self::SCROLLBAR_MIN_PERCENT).round() as usize)
            .clamp(Self::SCROLLBAR_MIN_THUMB_LINES, max_thumb);
        let prop_thumb = ((vh as f64 / total_vis_lines as f64) * track_h as f64).round() as usize;
        Some(prop_thumb.clamp(min_thumb, max_thumb))
    }

    /// Exact fractional scroll delta per touch / wheel step on the scrollbar
    /// track.
    ///
    /// Computes the 1:1 kinematic slope of the thumb travel range: each
    /// row-step event moves by `max_scroll / span` (8 eighths = 1 terminal row
    /// of thumb travel), so dragging a finger along the track on mobile tracks
    /// at 1:1 physical speed without accumulating integer rounding drift.
    /// Clamped to at least `min_step`.
    pub(crate) fn scrollbar_step_exact(
        track_h: usize,
        vh: usize,
        total_vis_lines: usize,
        min_step: usize,
    ) -> f64 {
        let max_scroll = total_vis_lines.saturating_sub(vh);
        if max_scroll == 0 || track_h <= 1 {
            return min_step as f64;
        }
        let span =
            if let Some(thumb_size) = Self::scrollbar_thumb_size(track_h, vh, total_vis_lines) {
                track_h.saturating_sub(thumb_size).max(1)
            } else {
                track_h.max(1)
            };
        (max_scroll as f64 / span as f64).max(min_step as f64)
    }

    /// Rounded integer scroll delta per touch / wheel step on the scrollbar
    /// track (see [`Self::scrollbar_step_exact`]).
    #[cfg(test)]
    pub(crate) fn scrollbar_step(
        track_h: usize,
        vh: usize,
        total_vis_lines: usize,
        min_step: usize,
    ) -> usize {
        Self::scrollbar_step_exact(track_h, vh, total_vis_lines, min_step).round() as usize
    }

    /// Thumb `(offset, size)` for a scrollbar track of height `track_h`
    /// over `total_vis_lines` visual lines with a `vh`-high viewport at
    /// the given scroll position, or `None` when no scrollbar applies.
    /// `header_vis` is the first file header's visual height: the thumb
    /// leaves the top row once the header scrolls out. Single source of
    /// truth shared by the renderer and mouse hit-testing so the drawn
    /// thumb and the grab area can never disagree.
    pub(crate) fn scrollbar_thumb_for(
        track_h: usize,
        vh: usize,
        total_vis_lines: usize,
        scroll: usize,
        header_vis: usize,
    ) -> Option<(usize, usize)> {
        let thumb_size = Self::scrollbar_thumb_size(track_h, vh, total_vis_lines)?;
        let max_scroll = total_vis_lines.saturating_sub(vh);
        // The thumb touches the first track row only while the first
        // file's header is in view, and the last track row only while the
        // final line is in view; interior scroll positions stay strictly
        // inside the span.
        let span = track_h.saturating_sub(thumb_size);
        let header_vis = header_vis.max(1);
        let thumb_offset = if max_scroll == 0 || scroll >= max_scroll {
            span
        } else if scroll < header_vis {
            0
        } else if span >= 2 {
            let interior_min = header_vis;
            let interior_max = max_scroll.saturating_sub(1);
            if interior_max > interior_min {
                let t = (scroll.saturating_sub(interior_min) as f64)
                    / ((interior_max - interior_min) as f64);
                let num_buckets = span - 1;
                let bucket = ((t * num_buckets as f64).floor() as usize).min(span - 2);
                1 + bucket
            } else {
                1
            }
        } else {
            0
        }
        .min(span);
        Some((thumb_offset, thumb_size))
    }

    /// Current effective fractional visual scroll position for scrollbar
    /// rendering and hit-testing: returns [`Self::scrollbar_scroll_exact`]
    /// while it still agrees with integer `self.scroll`, otherwise falls back
    /// to `self.scroll as f64`.
    #[inline]
    pub(crate) fn effective_scrollbar_scroll(&self) -> f64 {
        self.scrollbar_scroll_exact
            .filter(|&v| (v.round() as usize) == self.scroll)
            .unwrap_or(self.scroll as f64)
    }

    /// Continuous half-block subcell thumb geometry over a scrollbar track of
    /// height `track_h` (`track_h * 2` vertical resolution) for an exact
    /// fractional `scroll` position within `total_vis_lines`.
    pub(crate) fn scrollbar_subcell_for_exact(
        track_h: usize,
        vh: usize,
        total_vis_lines: usize,
        scroll: f64,
    ) -> Option<ScrollbarSubcellThumb> {
        let thumb_size = Self::scrollbar_thumb_size(track_h, vh, total_vis_lines)?;
        let max_scroll = total_vis_lines.saturating_sub(vh);
        let span_halves = track_h.saturating_sub(thumb_size) * 2;
        let size_halves = thumb_size * 2;

        let start_halves = if max_scroll == 0 || span_halves == 0 || scroll <= 0.0 {
            0
        } else if scroll >= max_scroll as f64 {
            span_halves
        } else if span_halves >= 2 {
            let raw = ((scroll / max_scroll as f64) * span_halves as f64).round() as usize;
            raw.clamp(1, span_halves - 1)
        } else {
            1
        };

        Some(ScrollbarSubcellThumb {
            start_halves,
            size_halves,
            track_h,
        })
    }

    /// Continuous thumb start offset in half-row units (`0.0..=span_halves`)
    /// for an exact fractional `scroll` position.
    #[must_use]
    pub(crate) fn scrollbar_exact_start_halves(
        track_h: usize,
        thumb_size: usize,
        max_scroll: usize,
        scroll: f64,
    ) -> f64 {
        let span_halves = track_h.saturating_sub(thumb_size) * 2;
        if max_scroll == 0 || span_halves == 0 {
            0.0
        } else {
            (scroll / max_scroll as f64).clamp(0.0, 1.0) * span_halves as f64
        }
    }

    /// Exact fractional scroll position corresponding to a continuous
    /// `target_halves` offset clamped to `0.0..=span_halves`.
    #[must_use]
    pub(crate) fn scrollbar_exact_scroll_for_halves(
        track_h: usize,
        thumb_size: usize,
        max_scroll: usize,
        target_halves: f64,
    ) -> f64 {
        let span_halves = track_h.saturating_sub(thumb_size) * 2;
        if max_scroll == 0 || span_halves == 0 {
            0.0
        } else {
            (target_halves.clamp(0.0, span_halves as f64) / span_halves as f64) * max_scroll as f64
        }
    }

    /// Continuous half-block subcell thumb geometry over a scrollbar track of
    /// height `track_h` (`track_h * 2` vertical resolution) for `scroll` within
    /// `total_vis_lines`.
    #[cfg(test)]
    pub(crate) fn scrollbar_subcell_for(
        track_h: usize,
        vh: usize,
        total_vis_lines: usize,
        scroll: usize,
        _header_vis: usize,
    ) -> Option<ScrollbarSubcellThumb> {
        Self::scrollbar_subcell_for_exact(track_h, vh, total_vis_lines, scroll as f64)
    }

    /// Scroll position for a target thumb start position in `0..=span_halves`
    /// (half-rows), exact inverse of [`Self::scrollbar_subcell_for_exact`].
    pub(crate) fn scrollbar_scroll_for_halves(
        track_h: usize,
        vh: usize,
        total_vis_lines: usize,
        target_halves: usize,
    ) -> usize {
        let max_scroll = total_vis_lines.saturating_sub(vh);
        if max_scroll == 0 || track_h <= 1 {
            return 0;
        }
        let Some(thumb_size) = Self::scrollbar_thumb_size(track_h, vh, total_vis_lines) else {
            return 0;
        };
        let span_halves = track_h.saturating_sub(thumb_size) * 2;
        if span_halves == 0 || target_halves == 0 {
            return 0;
        }
        if target_halves >= span_halves {
            return max_scroll;
        }
        if max_scroll == 1 {
            return usize::from(target_halves * 2 >= span_halves);
        }
        let raw =
            ((target_halves as f64 / span_halves as f64) * max_scroll as f64).round() as usize;
        raw.clamp(1, max_scroll - 1)
    }

    /// Scroll position for a scrollbar pointer at track row `row`: maps the
    /// pointer directly onto the half-cell travel range `0..=span_halves` so
    /// clicking or dragging in the track lands on symmetric 1/2-cell boundaries
    /// with exact extremes at row `0` (`0`) and row `track_h - 1`
    /// (`max_scroll`).
    pub(crate) fn scrollbar_scroll_for_row(
        track_h: usize,
        vh: usize,
        total_vis_lines: usize,
        _header_vis: usize,
        row: usize,
    ) -> usize {
        let max_scroll = total_vis_lines.saturating_sub(vh);
        if max_scroll == 0 || track_h <= 1 {
            return 0;
        }
        if max_scroll == 1 {
            return usize::from(row >= track_h / 2);
        }
        let Some(thumb_size) = Self::scrollbar_thumb_size(track_h, vh, total_vis_lines) else {
            return 0;
        };
        let span_halves = track_h.saturating_sub(thumb_size) * 2;
        if span_halves == 0 {
            return 0;
        }
        let r = row.min(track_h - 1);
        let target_halves =
            ((r as f64 / (track_h - 1) as f64) * span_halves as f64).round() as usize;
        Self::scrollbar_scroll_for_halves(track_h, vh, total_vis_lines, target_halves)
    }
}

/// Visual classification and symmetric half-block decomposition of a single
/// scrollbar track cell.
///
/// Uses only universal non-inverted Unicode 1.1 block elements (`▄`, `▀`, `█`)
/// so every partial edge paints `fg = thumb, bg = track` with zero inverted
/// background bleed across desktop and mobile terminals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScrollbarCell {
    /// Empty track cell (no thumb present).
    Track,
    /// Solid full thumb cell (both halves occupied).
    Full,
    /// Top edge of thumb entering in the lower half of this cell (`▄`).
    TopHalf,
    /// Bottom edge of thumb exiting in the upper half of this cell (`▀`).
    BottomHalf,
}

impl ScrollbarCell {
    /// Return the universal Unicode glyph representing this cell.
    #[must_use]
    pub(crate) fn glyph(self) -> char {
        match self {
            Self::Track => '│',
            Self::Full => '█',
            Self::TopHalf => '▄',    // U+2584 LOWER HALF BLOCK
            Self::BottomHalf => '▀', // U+2580 UPPER HALF BLOCK
        }
    }

    /// Render this scrollbar cell into an ANSI SGR escape sequence string.
    #[cfg(test)]
    pub(crate) fn render_ansi(self, palette: &crate::render::UiPalette) -> String {
        use crate::render::ColorExt;
        let thumb_fg = palette.scrollbar_thumb.fg_code();
        let thumb_bg = palette.scrollbar_thumb.bg_code();
        let track_fg = palette.scrollbar_track.fg_code();
        let track_bg = palette.scrollbar_track.bg_code();
        let ch = self.glyph();

        match self {
            Self::Track => format!("{track_fg}{track_bg}{ch}\x1b[0m"),
            Self::Full => format!("{thumb_fg}{thumb_bg}{ch}\x1b[0m"),
            Self::TopHalf | Self::BottomHalf => format!("{thumb_fg}{track_bg}{ch}\x1b[0m"),
        }
    }

    /// Convert this cell into a styled Ratatui `Line`.
    pub(crate) fn to_ratatui_line(
        self,
        thumb_color: ratatui::style::Color,
        track_color: ratatui::style::Color,
    ) -> ratatui::text::Line<'static> {
        use ratatui::{
            style::Style,
            text::{Line, Span},
        };
        let ch = self.glyph().to_string();
        match self {
            Self::Track => Line::from(Span::styled(
                ch,
                Style::default().fg(track_color).bg(track_color),
            )),
            Self::Full => Line::from(Span::styled(
                ch,
                Style::default().fg(thumb_color).bg(thumb_color),
            )),
            Self::TopHalf | Self::BottomHalf => Line::from(Span::styled(
                ch,
                Style::default().fg(thumb_color).bg(track_color),
            )),
        }
    }
}

/// Symmetric half-row subcell geometry of the scrollbar thumb.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScrollbarSubcellThumb {
    /// Start position in half-rows (`0..=span * 2`).
    pub start_halves: usize,
    /// Size of the thumb in half-rows (`thumb_size * 2`).
    pub size_halves: usize,
    /// Total track height in terminal rows.
    pub track_h: usize,
}

impl ScrollbarSubcellThumb {
    /// Classify the scrollbar state for track row `r` (`0..track_h`).
    #[must_use]
    pub(crate) fn cell_at(&self, r: usize) -> ScrollbarCell {
        let c_start = r * 2;
        let c_end = (r + 1) * 2;
        let thumb_end = self.start_halves + self.size_halves;

        let ov_start = c_start.max(self.start_halves);
        let ov_end = c_end.min(thumb_end);

        if ov_start >= ov_end {
            ScrollbarCell::Track
        } else if ov_start == c_start && ov_end == c_end {
            ScrollbarCell::Full
        } else if self.start_halves > c_start {
            ScrollbarCell::TopHalf
        } else {
            ScrollbarCell::BottomHalf
        }
    }
}

#[cfg(test)]
mod tests;
