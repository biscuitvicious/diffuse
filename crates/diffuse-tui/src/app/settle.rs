//! Grace-delay and calm-cadence timer gate shared across streaming, reloads,
//! on-demand file loading, and background search scans.
//!
//! Fast operations that complete within [`SETTLE_GRACE_DELAY`] settle in a
//! single atomic paint without flashing transient indicators (`streaming...`,
//! `reloading diff...`, `scanning…`). Longer operations surface their
//! indicator once the grace window elapses and flush batched updates at
//! [`CALM_RENDER_CADENCE`] until completion.

use std::time::{Duration, Instant};

/// Delay after the last search prompt keystroke before re-evaluating matches
/// in interactive (async) mode. Pressing `Enter` bypasses this delay.
pub const SEARCH_INPUT_DEBOUNCE: Duration = Duration::from_millis(100);

/// Initial quiet grace window before surfacing transient `streaming...`,
/// `reloading diff...`, or `scanning…` indicators or flushing partial streamed
/// batches.
pub const SETTLE_GRACE_DELAY: Duration = Duration::from_millis(120);

/// Calm render cadence for flushing batched streaming/scan updates once an
/// operation outlives [`SETTLE_GRACE_DELAY`].
pub const CALM_RENDER_CADENCE: Duration = Duration::from_millis(120);

/// Outcome of polling a [`SettleGate`] at a point in time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettleTick {
    /// Still inside the quiet grace window or between calm flush intervals.
    Wait,
    /// The initial [`SETTLE_GRACE_DELAY`] just elapsed: surface the transient
    /// indicator and flush any buffered items.
    GraceExpired,
    /// A [`CALM_RENDER_CADENCE`] interval elapsed with pending items ready to
    /// flush.
    CadenceDue,
}

/// Pure `Instant`-driven gate tracking an operation's grace window and
/// subsequent calm flush cadence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettleGate {
    started_at: Instant,
    last_flush: Instant,
    surfaced: bool,
}

impl SettleGate {
    /// Begin a new quiet grace window starting at `now`.
    #[must_use]
    pub const fn start(now: Instant) -> Self {
        Self {
            started_at: now,
            last_flush: now,
            surfaced: false,
        }
    }

    /// Begin an already-surfaced gate (used after a bounded blocking grace
    /// wait has already elapsed and painted).
    #[must_use]
    pub const fn start_surfaced(now: Instant) -> Self {
        Self {
            started_at: now,
            last_flush: now,
            surfaced: true,
        }
    }

    /// Whether the grace window has elapsed and the transient indicator is
    /// currently visible.
    #[must_use]
    pub const fn is_surfaced(&self) -> bool {
        self.surfaced
    }

    /// Advance the gate to `now`, reporting whether the grace window just
    /// expired or a calm-cadence flush is due (when `has_pending` is true).
    pub fn poll(&mut self, now: Instant, has_pending: bool) -> SettleTick {
        if !self.surfaced {
            if now.duration_since(self.started_at) >= SETTLE_GRACE_DELAY {
                self.surfaced = true;
                self.last_flush = now;
                return SettleTick::GraceExpired;
            }
            return SettleTick::Wait;
        }
        if has_pending && now.duration_since(self.last_flush) >= CALM_RENDER_CADENCE {
            self.last_flush = now;
            return SettleTick::CadenceDue;
        }
        SettleTick::Wait
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_settle_gate_grace_and_cadence_transitions() {
        let t0 = Instant::now();
        let mut gate = SettleGate::start(t0);
        assert!(!gate.is_surfaced());
        assert_eq!(
            gate.poll(t0 + Duration::from_millis(60), true),
            SettleTick::Wait
        );
        assert!(!gate.is_surfaced());

        let t_grace = t0 + SETTLE_GRACE_DELAY;
        assert_eq!(gate.poll(t_grace, false), SettleTick::GraceExpired);
        assert!(gate.is_surfaced());

        // No pending items -> stays Wait even past cadence interval.
        assert_eq!(
            gate.poll(t_grace + CALM_RENDER_CADENCE, false),
            SettleTick::Wait
        );
        // Pending items before cadence -> Wait.
        assert_eq!(
            gate.poll(t_grace + Duration::from_millis(40), true),
            SettleTick::Wait
        );
        // Pending items at cadence -> CadenceDue, resets last_flush.
        let t_flush = t_grace + CALM_RENDER_CADENCE;
        assert_eq!(gate.poll(t_flush, true), SettleTick::CadenceDue);
        assert_eq!(
            gate.poll(t_flush + Duration::from_millis(50), true),
            SettleTick::Wait
        );
    }
}
