//! Review note domain model, location, and lifecycle status.

use std::{borrow::Cow, num::NonZeroU32, path::PathBuf};

use serde::{Deserialize, Serialize};

use super::anchor::{DiffCoord, LineHash};
use crate::parse::serde_path;

/// Line number, 1-indexed, optional.
pub type LineNum = Option<std::num::NonZeroU32>;

/// Where a review note is anchored.
///
/// File notes attach to the file as a whole and render on the file header
/// banner; line notes attach to a diff row coordinate and re-anchor by content
/// hash across reloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[derive(Default)]
pub enum NoteLocation {
    /// The file as a whole; rendered on the file header banner.
    #[default]
    File,
    /// Single diff row anchor.
    Line { coord: DiffCoord },
    /// Multi-row range anchor.
    Range { start: DiffCoord, end: DiffCoord },
}

impl NoteLocation {
    /// Construct a single-row line location from a coordinate.
    #[inline]
    #[must_use]
    pub const fn line(coord: DiffCoord) -> Self {
        Self::Line { coord }
    }

    /// Construct a multi-row range location from start and end coordinates.
    #[inline]
    #[must_use]
    pub const fn range(start: DiffCoord, end: DiffCoord) -> Self {
        Self::Range { start, end }
    }

    /// Whether this note targets the file as a whole.
    #[inline]
    pub const fn is_file(&self) -> bool {
        matches!(self, Self::File)
    }

    /// The coordinate anchoring this location on its primary side: the line
    /// coordinate, or the range start for ranges.
    #[inline]
    #[must_use]
    pub const fn primary_coord(&self) -> Option<DiffCoord> {
        match self {
            Self::File => None,
            Self::Line { coord } | Self::Range { start: coord, .. } => Some(*coord),
        }
    }

    /// Reverse old/new line numbers for the location.
    #[inline]
    pub fn reverse(self) -> Self {
        match self {
            Self::File => Self::File,
            Self::Line { coord } => Self::Line {
                coord: DiffCoord {
                    old_line_num: coord.new_line_num,
                    new_line_num: coord.old_line_num,
                },
            },
            Self::Range { start, end } => Self::Range {
                start: DiffCoord {
                    old_line_num: start.new_line_num,
                    new_line_num: start.old_line_num,
                },
                end: DiffCoord {
                    old_line_num: end.new_line_num,
                    new_line_num: end.old_line_num,
                },
            },
        }
    }

    /// Human-readable location label: `old 12` for a pre-image-only line,
    /// plain `12` or `1-3` for post-image numbers, or `12-old 15`
    /// spanning a cross-side coordinate pair. File-level notes label as
    /// `file`.
    #[inline]
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::File => "file".to_string(),
            Self::Line { coord } => coord.label(),
            Self::Range { start, end } => format!("{}-{}", start.label(), end.label()),
        }
    }
}

/// Lifecycle status of a review note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum NoteStatus {
    /// Active open feedback (default).
    #[default]
    Open,
    /// Note is actively being addressed.
    InProgress,
    /// Note has been resolved / completed.
    Resolved,
}

impl NoteStatus {
    #[inline]
    pub const fn is_open(&self) -> bool {
        matches!(self, Self::Open)
    }

    #[inline]
    pub const fn is_in_progress(&self) -> bool {
        matches!(self, Self::InProgress)
    }

    #[inline]
    pub const fn is_resolved(&self) -> bool {
        matches!(self, Self::Resolved)
    }

    /// Whether this status counts as active/open (Open or InProgress).
    #[inline]
    pub const fn counts_as_open(&self) -> bool {
        matches!(self, Self::Open | Self::InProgress)
    }

    /// Next status in the cyclic toggle: Open -> InProgress -> Resolved ->
    /// Open.
    #[inline]
    pub const fn cycle(&self) -> Self {
        match self {
            Self::Open => Self::InProgress,
            Self::InProgress => Self::Resolved,
            Self::Resolved => Self::Open,
        }
    }

    /// Display glyph corresponding to the status.
    #[inline]
    pub const fn glyph(&self) -> &'static str {
        match self {
            Self::Open => "💬",
            Self::InProgress => "🔄",
            Self::Resolved => "✅",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewNote {
    pub id: String,
    #[serde(with = "serde_path")]
    pub file: PathBuf,
    pub location: NoteLocation,
    pub text: String,
    pub created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<LineHash>,
    /// Note lifecycle status: Open (default), InProgress, or Resolved.
    #[serde(default, skip_serializing_if = "NoteStatus::is_open")]
    pub status: NoteStatus,
    /// The output rows captured at note creation time — the original source
    /// the note was written against, preserved for display and hashed into
    /// the content hash.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub original_source_rows: Vec<crate::wire::OutputRow>,
}

impl Default for ReviewNote {
    fn default() -> Self {
        Self {
            id: String::new(),
            file: PathBuf::new(),
            location: NoteLocation::default(),
            text: String::new(),
            created_at: 0,
            content_hash: None,
            status: NoteStatus::Open,
            original_source_rows: Vec::new(),
        }
    }
}

impl ReviewNote {
    /// First line number of the location (preferring the new side), 0 for
    /// file notes or empty coordinates.
    #[inline]
    pub fn start(&self) -> u32 {
        match &self.location {
            NoteLocation::Line { coord } => coord
                .new_line_num
                .or(coord.old_line_num)
                .map_or(0, NonZeroU32::get),
            NoteLocation::Range { start, .. } => start
                .new_line_num
                .or(start.old_line_num)
                .map_or(0, NonZeroU32::get),
            NoteLocation::File => 0,
        }
    }

    /// Last line number of the location (preferring the new side), 0 for
    /// file notes or empty coordinates.
    #[inline]
    pub fn end(&self) -> u32 {
        match &self.location {
            NoteLocation::Line { coord } => coord
                .new_line_num
                .or(coord.old_line_num)
                .map_or(0, NonZeroU32::get),
            NoteLocation::Range { end, .. } => end
                .new_line_num
                .or(end.old_line_num)
                .map_or(0, NonZeroU32::get),
            NoteLocation::File => 0,
        }
    }
}

/// Resolve the `(side, start, end)` line span of a note location for hunk
/// synthesis and row targeting. Prefers new-side numbering when a new line
/// number exists on the coordinate; falls back to old-side numbering.
/// `None` for file notes or coordinates with no line number at all.
pub fn note_line_span(location: &NoteLocation) -> Option<(crate::visible::Side, u32, u32)> {
    let coord_num = |c: &DiffCoord| -> Option<(crate::visible::Side, u32)> {
        if let Some(n) = c.new_line_num {
            Some((crate::visible::Side::New, n.get()))
        } else {
            c.old_line_num.map(|n| (crate::visible::Side::Old, n.get()))
        }
    };
    match *location {
        NoteLocation::File => None,
        NoteLocation::Line { coord } => coord_num(&coord).map(|(side, n)| (side, n, n)),
        NoteLocation::Range { start, end } => {
            let (side_a, n_a) = coord_num(&start)?;
            let (side_b, n_b) = coord_num(&end)?;
            if side_a != side_b {
                return None;
            }
            Some((side_a, n_a.min(n_b), n_a.max(n_b)))
        }
    }
}

/// Normalize non-fenced note text for inline callout rendering:
/// - Strips leading and trailing whitespace
/// - Collapses all runs of whitespace (spaces, tabs, newlines) into a single
///   space
/// - Returns `Cow::Borrowed` when no whitespace normalization is needed
pub fn normalize_note_text<'a>(text: &'a str) -> Cow<'a, str> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Cow::Borrowed("");
    }

    let mut prev_is_space = false;
    let mut needs_rebuild = false;
    for b in trimmed.bytes() {
        if b == b' ' {
            if prev_is_space {
                needs_rebuild = true;
                break;
            }
            prev_is_space = true;
        } else if b.is_ascii_whitespace() {
            needs_rebuild = true;
            break;
        } else {
            prev_is_space = false;
        }
    }

    if !needs_rebuild {
        return Cow::Borrowed(trimmed);
    }

    let mut words = trimmed.split_whitespace();
    let first = words.next().unwrap_or("");
    let mut out = String::with_capacity(trimmed.len());
    out.push_str(first);
    for w in words {
        out.push(' ');
        out.push_str(w);
    }
    Cow::Owned(out)
}

/// Prepend a reply text to an existing note, blockquoting the previous note
/// text.
pub fn reply_to_note_text(original: &str, reply: &str) -> String {
    let quoted = original
        .lines()
        .map(|l| format!("> {l}"))
        .collect::<Vec<_>>()
        .join("\n");
    format!("{reply}\n\n{quoted}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_diff_coord_helpers_and_note_location_constructors() {
        let c_new = DiffCoord::new_side(42);
        assert_eq!(c_new.new_line_num.map(|n| n.get()), Some(42));
        assert_eq!(c_new.old_line_num, None);

        let c_old = DiffCoord::old_side(17);
        assert_eq!(c_old.old_line_num.map(|n| n.get()), Some(17));
        assert_eq!(c_old.new_line_num, None);

        let c_both = DiffCoord::both(17, 42);
        assert_eq!(c_both.old_line_num.map(|n| n.get()), Some(17));
        assert_eq!(c_both.new_line_num.map(|n| n.get()), Some(42));

        let loc_line = NoteLocation::line(c_both);
        assert_eq!(loc_line, NoteLocation::Line { coord: c_both });
        assert_eq!(loc_line.primary_coord(), Some(c_both));

        let loc_range = NoteLocation::range(c_old, c_new);
        assert_eq!(
            loc_range,
            NoteLocation::Range {
                start: c_old,
                end: c_new
            }
        );
        assert_eq!(loc_range.primary_coord(), Some(c_old));

        let loc_file = NoteLocation::File;
        assert_eq!(loc_file.primary_coord(), None);
    }

    #[test]
    fn test_normalize_note_text_multiline() {
        let single = "Single line without trailing whitespace";
        let norm_single = normalize_note_text(single);
        assert!(
            matches!(norm_single, Cow::Borrowed(_)),
            "Single line should return Cow::Borrowed"
        );
        assert_eq!(norm_single, single);

        let single_word = "  Word   ";
        let norm_word = normalize_note_text(single_word);
        assert!(
            matches!(norm_word, Cow::Borrowed(_)),
            "Single word should return Cow::Borrowed slice"
        );
        assert_eq!(norm_word, "Word");

        let single_trailing = "   Single line with trailing whitespace   ";
        let norm_trailing = normalize_note_text(single_trailing);
        assert!(
            matches!(norm_trailing, Cow::Borrowed(_)),
            "Trimmed multi-word line without internal whitespace runs should return Cow::Borrowed subslice"
        );
        assert_eq!(norm_trailing, "Single line with trailing whitespace");

        let multi_whitespace =
            "  Hello   world\t\twith   multiple   spaces  \n  and\ttabs\n\nand newlines   ";
        let norm_ws = normalize_note_text(multi_whitespace);
        assert!(
            matches!(norm_ws, Cow::Owned(_)),
            "Collapsed whitespace should return Cow::Owned"
        );
        assert_eq!(
            norm_ws,
            "Hello world with multiple spaces and tabs and newlines"
        );
    }

    #[test]
    fn test_note_serialization_with_content_hash() {
        let hash = LineHash::from_hex("12345678").unwrap();
        let note = ReviewNote {
            id: "n1".into(),
            file: "src/lib.rs".into(),
            location: NoteLocation::line(DiffCoord::new_side(10)),
            text: "my note".into(),
            created_at: 1000,
            content_hash: Some(hash),
            ..Default::default()
        };
        let json = serde_json::to_string(&note).unwrap();
        assert!(json.contains("\"contentHash\":\"12345678\""));
        assert!(
            json.contains("\"location\":{\"kind\":\"line\",\"coord\":{\"newLineNum\":10}}"),
            "wire shape: {json}"
        );

        // Deserialize note with contentHash
        let deserialized: ReviewNote = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.content_hash, Some(hash));

        // Deserialize note without contentHash
        let plain_json = r#"{"id":"n2","file":"lib.rs","location":{"kind":"line","coord":{"newLineNum":5}},"text":"hi","createdAt":500}"#;
        let plain_note: ReviewNote = serde_json::from_str(plain_json).unwrap();
        assert_eq!(plain_note.content_hash, None);
    }

    #[test]
    fn test_note_status_lifecycle_and_serialization() {
        assert_eq!(NoteStatus::default(), NoteStatus::Open);
        assert!(NoteStatus::Open.is_open());
        assert!(!NoteStatus::Open.is_in_progress());
        assert!(!NoteStatus::Open.is_resolved());
        assert!(NoteStatus::Open.counts_as_open());
        assert_eq!(NoteStatus::Open.glyph(), "💬");
        assert_eq!(NoteStatus::Open.cycle(), NoteStatus::InProgress);

        assert!(!NoteStatus::InProgress.is_open());
        assert!(NoteStatus::InProgress.is_in_progress());
        assert!(!NoteStatus::InProgress.is_resolved());
        assert!(NoteStatus::InProgress.counts_as_open());
        assert_eq!(NoteStatus::InProgress.glyph(), "🔄");
        assert_eq!(NoteStatus::InProgress.cycle(), NoteStatus::Resolved);

        assert!(!NoteStatus::Resolved.is_open());
        assert!(!NoteStatus::Resolved.is_in_progress());
        assert!(NoteStatus::Resolved.is_resolved());
        assert!(!NoteStatus::Resolved.counts_as_open());
        assert_eq!(NoteStatus::Resolved.glyph(), "✅");
        assert_eq!(NoteStatus::Resolved.cycle(), NoteStatus::Open);

        // Serialization & backward compatibility
        let note_open = ReviewNote {
            id: "1".into(),
            file: "a.rs".into(),
            location: NoteLocation::line(DiffCoord::new_side(1)),
            text: "hello".into(),
            created_at: 100,
            content_hash: None,
            status: NoteStatus::Open,
            original_source_rows: Vec::new(),
        };
        let json_open = serde_json::to_string(&note_open).unwrap();
        assert!(!json_open.contains("\"status\""));
        assert!(!json_open.contains("\"contentHash\""));

        let note_in_progress = ReviewNote {
            status: NoteStatus::InProgress,
            content_hash: Some(LineHash::from_hex("deadbeef").unwrap()),
            ..note_open.clone()
        };
        let json_ip = serde_json::to_string(&note_in_progress).unwrap();
        assert!(json_ip.contains("\"status\":\"inProgress\""));
        assert!(json_ip.contains("\"contentHash\":"));

        let note_resolved = ReviewNote {
            status: NoteStatus::Resolved,
            ..note_open.clone()
        };
        let json_res = serde_json::to_string(&note_resolved).unwrap();
        assert!(json_res.contains("\"status\":\"resolved\""));

        // Deserialization without status defaults properly
        let raw = r#"{"id":"2","file":"b.rs","location":{"kind":"line","coord":{"newLineNum":5}},"text":"plain","createdAt":200}"#;
        let parsed: ReviewNote = serde_json::from_str(raw).unwrap();
        assert_eq!(parsed.status, NoteStatus::Open);
        assert_eq!(parsed.content_hash, None);
    }

    #[test]
    fn test_reply_to_note_text() {
        let original = "Single line comment";
        let reply = "Done in commit 123";
        let formatted = reply_to_note_text(original, reply);
        assert_eq!(formatted, "Done in commit 123\n\n> Single line comment");

        let multiline = "Line 1\nLine 2\nLine 3";
        let reply2 = "Fixed";
        let formatted2 = reply_to_note_text(multiline, reply2);
        assert_eq!(formatted2, "Fixed\n\n> Line 1\n> Line 2\n> Line 3");
    }

    #[test]
    fn test_coord_and_location_label_formatting() {
        // 1. Single coordinate with new line: shows new line without labelling
        //    it
        let new_only = DiffCoord::new_side(42);
        assert_eq!(new_only.label(), "42");
        assert_eq!(NoteLocation::line(new_only).label(), "42");

        // 2. Single coordinate with both old and new (same): shows line number
        //    without labelling it
        let both_same = DiffCoord::both(15, 15);
        assert_eq!(both_same.label(), "15");
        assert_eq!(NoteLocation::line(both_same).label(), "15");

        // 3. Single coordinate with both old and new (different, e.g. on mod
        //    row): only shows "new" coord without labelling it
        let both_diff = DiffCoord::both(30, 32);
        assert_eq!(both_diff.label(), "32");
        assert_eq!(NoteLocation::line(both_diff).label(), "32");

        // 4. Single coordinate with old line only (e.g. deletion row): shows
        //    "old" coord
        let old_only = DiffCoord::old_side(10);
        assert_eq!(old_only.label(), "old 10");
        assert_eq!(NoteLocation::line(old_only).label(), "old 10");

        // 5. Range over modification rows: old 1615/new 1617 to old 1616/new
        //    1618 -> simply "1617-1618"
        let mod_start = DiffCoord::both(1615, 1617);
        let mod_end = DiffCoord::both(1616, 1618);
        let range_mod = NoteLocation::range(mod_start, mod_end);
        assert_eq!(range_mod.label(), "1617-1618");

        // 6. Range from modification row to deletion row: old 8/new 12 to old
        //    10 -> "12-old 10"
        let mixed_start = DiffCoord::both(8, 12);
        let mixed_end = DiffCoord::old_side(10);
        let range_mixed = NoteLocation::range(mixed_start, mixed_end);
        assert_eq!(range_mixed.label(), "12-old 10");

        // 7. Range over deletion rows only: old 5 to old 9 -> "old 5-old 9"
        let del_start = DiffCoord::old_side(5);
        let del_end = DiffCoord::old_side(9);
        let range_del = NoteLocation::range(del_start, del_end);
        assert_eq!(range_del.label(), "old 5-old 9");

        // 8. Range from deletion row to addition row: old 5 to new 12 -> "old
        //    5-12"
        let del_to_add = NoteLocation::range(DiffCoord::old_side(5), DiffCoord::new_side(12));
        assert_eq!(del_to_add.label(), "old 5-12");

        // 9. File-level note -> "file"
        assert_eq!(NoteLocation::File.label(), "file");

        // 10. Empty coordinate (both None) -> empty string
        let empty_coord = DiffCoord::from_numbers(None, None);
        assert_eq!(empty_coord, None);
    }
}
