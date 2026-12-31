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

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use crate::{
        app::{AppState, temp_notes_path, tests::sample_output},
        core::wire::PipelineOutput,
    };

    #[test]
    fn test_file_badge_omits_total_while_streaming() {
        let diff = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-old\n+new\ndiff --git a/b.rs b/b.rs\n--- a/b.rs\n+++ b/b.rs\n@@ -1 +1 @@\n-old\n+new\n";
        let output = crate::core::pipeline::run_pipeline_full(
            diff,
            None,
            None,
            crate::core::PipelineOptions::default(),
        );
        assert_eq!(output.files.len(), 2, "both files must be present");
        let mut state = AppState::new(
            output,
            "repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );

        state.is_streaming = true;
        let streaming = state.render_frame(120, 20);
        let plain_streaming = crate::render::strip_ansi(&streaming);
        assert!(
            plain_streaming.contains("▼ 1 M a.rs "),
            "streaming banner keeps the position:\n{plain_streaming}"
        );
        assert!(
            !plain_streaming.contains("▼ 1/2 M a.rs"),
            "streaming banner must omit the still-growing total:\n{plain_streaming}"
        );

        state.is_streaming = false;
        let loaded = state.render_frame(120, 20);
        let plain_loaded = crate::render::strip_ansi(&loaded);
        assert!(
            plain_loaded.contains("▼ 1/2 M a.rs"),
            "the total appears once the diff is loaded:\n{plain_loaded}"
        );
    }

    #[test]
    fn test_app_streaming_dot_blinking_and_pause() {
        let output = PipelineOutput {
            files: vec![],
            branch: "work".into(),
            untracked_skipped: vec![],
        };
        let mut state = AppState::new(
            output,
            "repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );

        // When not streaming, dot is always "●"
        state.is_streaming = false;
        assert_eq!(state.streaming_dot(), "●");

        // When streaming, but no data received yet: steady dot "●"
        state.is_streaming = true;
        state.last_stream_activity = None;
        assert_eq!(state.streaming_dot(), "●");

        // When data is actively arriving (< 500ms):
        let t0 = Instant::now();
        state.start_time = t0;
        state.record_stream_activity_at(t0);

        // Active, phase 0 (0..200ms): dot is "●"
        let t_100ms = t0 + Duration::from_millis(100);
        assert_eq!(state.streaming_dot_at(t_100ms), "●");

        // Active, phase 1 (200..400ms): dot is " " (blinking off)
        let t_250ms = t0 + Duration::from_millis(250);
        assert_eq!(state.streaming_dot_at(t_250ms), " ");

        // Active, phase 2 (400..500ms): dot is "●" (blinking on)
        let t_450ms = t0 + Duration::from_millis(450);
        assert_eq!(state.streaming_dot_at(t_450ms), "●");

        // Delay reached (>= 500ms without new data): pauses blinking (steady
        // dot "●")
        let t_600ms = t0 + Duration::from_millis(600);
        assert_eq!(state.streaming_dot_at(t_600ms), "●");

        // New data arrives at 600ms!
        state.record_stream_activity_at(t_600ms);
        // Active again at 600ms..800ms: phase at 700ms is (700/200)%2 = 1 -> "
        // " (resumes blinking!)
        let t_700ms = t0 + Duration::from_millis(700);
        assert_eq!(state.streaming_dot_at(t_700ms), " ");
    }

    #[test]
    fn test_status_message_moves_to_secondary_and_expires() {
        use std::time::{Duration, Instant};

        let mut state = AppState::new(
            sample_output(),
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        state.num_buffer.clear();
        let baseline = state.render_frame(100, 30);
        let base_start = state.last_viewport_start;
        let base_vh = state.viewport_height;
        let base_lines: Vec<String> = baseline.lines().map(|l| l.to_string()).collect();

        // Message goes to the secondary bar at the top, not a separate row.
        state.set_status_message("staged hunk".to_string(), true);
        let frame = state.render_frame(100, 30);
        assert_eq!(
            state.last_viewport_start, base_start,
            "message must not add a row above the viewport"
        );
        assert_eq!(
            state.viewport_height, base_vh,
            "message must not shrink the viewport"
        );
        let lines: Vec<String> = frame.lines().map(|l| l.to_string()).collect();
        assert_eq!(lines.len(), base_lines.len(), "frame stays stable");
        assert!(
            lines[..base_start]
                .iter()
                .any(|l| l.contains("staged hunk")),
            "message must render in the secondary slot above diff"
        );
        assert!(
            !lines
                .iter()
                .skip(base_start + base_vh)
                .any(|l| l.contains("staged hunk")),
            "message must not render below the viewport"
        );

        // `go` leads status message segment.
        state.num_buffer = "42".to_string();
        let frame2 = state.render_frame(100, 30);
        let msg_line = frame2
            .lines()
            .map(crate::render::strip_ansi)
            .find(|l| l.contains("staged hunk"))
            .expect("message line must exist");
        let (mi, gi) = (
            msg_line.find("staged hunk").unwrap(),
            msg_line.find("go 42").unwrap(),
        );
        assert!(gi < mi, "`go` segment leads message: {msg_line}");

        // Expiry: ok messages time out, errors linger longer but also expire.
        state.set_status_message_at(
            "staged hunk".to_string(),
            true,
            Instant::now() - Duration::from_secs(60),
        );
        assert!(
            state.visible_status_message().is_none(),
            "stale ok message must read as expired"
        );
        let frame3 = state.render_frame(100, 30);
        assert!(
            !frame3.contains("staged hunk"),
            "expired message must disappear from the frame"
        );

        state.set_status_message_at(
            "no staged changes".to_string(),
            false,
            Instant::now() - Duration::from_secs(5),
        );
        assert!(
            state.visible_status_message().is_some(),
            "recent error must still be visible"
        );
        state.set_status_message_at(
            "no staged changes".to_string(),
            false,
            Instant::now() - Duration::from_secs(60),
        );
        assert!(
            state.visible_status_message().is_none(),
            "stale error must eventually expire"
        );
        assert!(
            state.poll_status_expiry(Instant::now()),
            "poll must report clearing an expired message"
        );
        assert!(state.status_message.is_none());
        assert!(
            !state.poll_status_expiry(Instant::now()),
            "poll on empty must report nothing cleared"
        );
        state.set_status_message("fresh".to_string(), true);
        assert!(
            !state.poll_status_expiry(Instant::now()),
            "poll on fresh message must keep it"
        );
    }

    #[test]
    fn test_header_file_count_waits_for_the_stream() {
        let diff = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-old\n+new\ndiff --git a/b.rs b/b.rs\n--- a/b.rs\n+++ b/b.rs\n@@ -1 +1 @@\n-old\n+new\n";
        let output = crate::core::pipeline::run_pipeline_full(
            diff,
            None,
            None,
            crate::core::PipelineOptions::default(),
        );
        let mut state = AppState::new(
            output,
            "repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );

        state.is_streaming = true;
        assert_eq!(
            state.header_file_count(),
            crate::view::HeaderFileCount::Streaming
        );
        assert_eq!(state.file_badge(0).total, None);
        let streaming = state.render_frame(120, 20);
        assert!(
            !streaming.contains("2 files") && !streaming.contains("1 file"),
            "a growing total is not announced:\n{streaming}"
        );
        assert!(
            streaming.contains("? files"),
            "initial streaming displays '? files':\n{streaming}"
        );

        // Single-file re-streaming retains the constant file badge.
        state.loading_files.insert(0);
        assert_eq!(
            state.header_file_count(),
            crate::view::HeaderFileCount::Exact(2)
        );
        assert_eq!(state.file_badge(0).total, Some(2));
        let single_file_streaming = state.render_frame(120, 20);
        assert!(
            single_file_streaming.contains("2 files"),
            "single-file streaming preserves exact file badge:\n{single_file_streaming}"
        );
        assert!(
            !single_file_streaming.contains("? files"),
            "single-file streaming does not show '? files':\n{single_file_streaming}"
        );
        state.loading_files.clear();

        state.is_streaming = false;
        assert_eq!(
            state.header_file_count(),
            crate::view::HeaderFileCount::Exact(2)
        );
        assert_eq!(state.file_badge(0).total, Some(2));
        let loaded = state.render_frame(120, 20);
        assert!(
            loaded.contains("2 files"),
            "the loaded total is announced:\n{loaded}"
        );

        let empty_output = PipelineOutput {
            files: Vec::new(),
            branch: "main".into(),
            untracked_skipped: Vec::new(),
        };
        let empty_state = AppState::new(
            empty_output,
            "repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );
        assert_eq!(
            empty_state.header_file_count(),
            crate::view::HeaderFileCount::None
        );
    }
}
