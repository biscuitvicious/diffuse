use std::time::{Duration, Instant};

use super::AppState;

/// Ephemeral feedback rendered at the front of the secondary status bar.
#[derive(Clone, Debug)]
pub struct StatusMessage {
    pub text: String,
    pub is_ok: bool,
    pub created_at: Instant,
    /// True for direct user-action feedback, which background auto-reloads
    /// preserve while unexpired.
    pub is_user_action: bool,
}

impl AppState {
    pub fn record_stream_activity(&mut self) {
        self.last_stream_activity = Some(Instant::now());
    }

    pub fn record_stream_activity_at(&mut self, now: Instant) {
        self.last_stream_activity = Some(now);
    }

    /// Whether initial/global diff streaming is currently active (where the
    /// full file list is still unknown). When just re-streaming an existing
    /// file on-demand, this returns `false`.
    #[inline]
    pub fn is_initial_streaming(&self) -> bool {
        self.is_streaming && self.loading_files.is_empty()
    }

    /// Header file count indicator for the top header bar.
    #[inline]
    pub fn header_file_count(&self) -> crate::view::HeaderFileCount {
        if self.is_initial_streaming() {
            crate::view::HeaderFileCount::Streaming
        } else if !self.active_output().files.is_empty() {
            crate::view::HeaderFileCount::Exact(self.active_output().files.len())
        } else {
            crate::view::HeaderFileCount::None
        }
    }

    /// Position badge for a file, carrying the known total unless initial
    /// streaming is still populating the changeset.
    #[inline]
    pub fn file_badge(&self, file_idx: usize) -> crate::render::Badge {
        crate::render::Badge {
            idx: file_idx,
            total: (!self.is_initial_streaming()).then_some(self.active_output().files.len()),
        }
    }

    pub fn streaming_dot(&self) -> &'static str {
        self.streaming_dot_at(Instant::now())
    }

    pub fn streaming_dot_at(&self, now: Instant) -> &'static str {
        if !self.is_streaming && !self.is_expanding_gaps_visible() {
            return "●";
        }
        let Some(last_activity) = self.last_stream_activity else {
            return "●";
        };
        const DELAY_THRESHOLD: Duration = Duration::from_millis(500);
        const BLINK_INTERVAL_MS: u128 = 200;

        if now.duration_since(last_activity) < DELAY_THRESHOLD {
            let phase = (now.duration_since(self.start_time).as_millis() / BLINK_INTERVAL_MS) % 2;
            if phase == 0 { "●" } else { " " }
        } else {
            "●"
        }
    }

    /// Time-to-live for status-bar feedback: ok confirmations vanish
    /// quickly, errors linger longer. Both expire.
    pub const STATUS_OK_TTL: Duration = Duration::from_secs(4);
    pub const STATUS_ERR_TTL: Duration = Duration::from_secs(10);

    pub fn status_ttl(is_ok: bool) -> Duration {
        if is_ok {
            Self::STATUS_OK_TTL
        } else {
            Self::STATUS_ERR_TTL
        }
    }

    fn clean_status_text(msg: String) -> String {
        if msg.bytes().any(|b| matches!(b, b'\r' | b'\n' | b'\t')) {
            msg.split_whitespace().collect::<Vec<_>>().join(" ")
        } else {
            msg
        }
    }

    /// Record ephemeral feedback for a direct user action (always replaces any
    /// existing status message and is preserved over background reload notices
    /// until it expires).
    pub fn set_status_message(&mut self, msg: String, is_ok: bool) {
        self.set_status_message_at(msg, is_ok, Instant::now());
    }

    pub fn set_status_message_at(&mut self, msg: String, is_ok: bool, at: Instant) {
        self.status_message = Some(StatusMessage {
            text: Self::clean_status_text(msg),
            is_ok,
            created_at: at,
            is_user_action: true,
        });
    }

    /// Record an ephemeral background reload notice unless an unexpired
    /// user-action message is currently displayed.
    pub fn set_background_status_message(&mut self, msg: String) {
        self.set_background_status_message_at(msg, Instant::now());
    }

    pub fn set_background_status_message_at(&mut self, msg: String, at: Instant) {
        let preserve_existing = self.status_message.as_ref().is_some_and(|existing| {
            existing.is_user_action
                && at.duration_since(existing.created_at) < Self::status_ttl(existing.is_ok)
        });
        if preserve_existing {
            return;
        }
        self.status_message = Some(StatusMessage {
            text: Self::clean_status_text(msg),
            is_ok: true,
            created_at: at,
            is_user_action: false,
        });
    }

    /// The message as of `now`, or `None` when absent/expired (pure).
    pub fn status_message_at(&self, now: Instant) -> Option<(&str, bool)> {
        let msg = self.status_message.as_ref()?;
        if now.duration_since(msg.created_at) >= Self::status_ttl(msg.is_ok) {
            return None;
        }
        Some((msg.text.as_str(), msg.is_ok))
    }

    /// The currently visible message, if any.
    pub fn visible_status_message(&self) -> Option<(&str, bool)> {
        self.status_message_at(Instant::now())
    }

    /// Drop the message when past its TTL. Returns true when cleared.
    pub fn poll_status_expiry(&mut self, now: Instant) -> bool {
        let expired = match self.status_message.as_ref() {
            Some(msg) => now.duration_since(msg.created_at) >= Self::status_ttl(msg.is_ok),
            None => false,
        };
        if expired {
            self.status_message = None;
            return true;
        }
        false
    }
}
