//! Shared multi-click streak tracking across interactive TUI targets.

use std::time::{Duration, Instant};

/// Maximum elapsed time between successive clicks at the same cell to count as
/// a double- or triple-click.
pub const MULTI_CLICK_TIMEOUT: Duration = Duration::from_millis(400);

/// Recent left-click timestamp, position, and click streak (`1..=max_count`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LastClick {
    pub(crate) at: Instant,
    pub(crate) row: usize,
    pub(crate) col: usize,
    pub(crate) count: u8,
}

/// Tracks consecutive left clicks at the same screen cell within
/// [`MULTI_CLICK_TIMEOUT`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ClickTracker {
    pub(crate) last: Option<LastClick>,
}

impl ClickTracker {
    /// Records a click at `(row, col)` and returns the resulting streak in
    /// `1..=max_count`, wrapping back to `1` after `max_count`.
    pub(crate) fn record(&mut self, row: usize, col: usize, now: Instant, max_count: u8) -> u8 {
        let count = match self.last {
            Some(prev)
                if prev.row == row
                    && prev.col == col
                    && now.saturating_duration_since(prev.at) <= MULTI_CLICK_TIMEOUT =>
            {
                (prev.count % max_count) + 1
            }
            _ => 1,
        };
        self.last = Some(LastClick {
            at: now,
            row,
            col,
            count,
        });
        count
    }

    /// Records a click for double-click detection. Returns `true` and clears
    /// the streak when the second consecutive click lands on `(row, col)`
    /// within [`MULTI_CLICK_TIMEOUT`].
    pub(crate) fn record_double(&mut self, row: usize, col: usize, now: Instant) -> bool {
        if self.record(row, col, now, 2) == 2 {
            self.clear();
            true
        } else {
            false
        }
    }

    /// Forgets the previous click so the next click starts a fresh streak.
    pub(crate) fn clear(&mut self) {
        self.last = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_cycles_up_to_max_count_and_resets_on_move_or_timeout() {
        let mut tracker = ClickTracker::default();
        let t0 = Instant::now();

        assert_eq!(tracker.record(3, 5, t0, 3), 1);
        assert_eq!(tracker.record(3, 5, t0 + Duration::from_millis(100), 3), 2);
        assert_eq!(tracker.record(3, 5, t0 + Duration::from_millis(200), 3), 3);
        assert_eq!(tracker.record(3, 5, t0 + Duration::from_millis(300), 3), 1);

        // Moving to another row or column restarts the streak.
        assert_eq!(tracker.record(4, 5, t0 + Duration::from_millis(350), 3), 1);
        assert_eq!(tracker.record(4, 6, t0 + Duration::from_millis(400), 3), 1);

        // Exceeding MULTI_CLICK_TIMEOUT restarts the streak.
        assert_eq!(
            tracker.record(
                4,
                6,
                t0 + Duration::from_millis(400) + MULTI_CLICK_TIMEOUT + Duration::from_millis(1),
                3
            ),
            1
        );
    }

    #[test]
    fn record_double_fires_once_and_clears_streak() {
        let mut tracker = ClickTracker::default();
        let t0 = Instant::now();

        assert!(!tracker.record_double(2, 8, t0));
        assert!(tracker.record_double(2, 8, t0 + Duration::from_millis(100)));
        assert_eq!(tracker.last, None);

        // A third rapid click begins a new pair rather than firing again.
        assert!(!tracker.record_double(2, 8, t0 + Duration::from_millis(200)));
        assert!(tracker.last.is_some());

        tracker.clear();
        assert_eq!(tracker.last, None);
    }
}
