//! Invertible Alignment Tape & Reversible Run Algebra.
//!
//! Represents a token-level alignment between two lines or blocks as a
//! strongly typed, monoidal tape of atomic operations (`Keep`, `Strike`,
//! `Fill`, `Relocate`).
//!
//! Guarantees by construction:
//! - `project_old(&tape) == old_text`
//! - `project_new(&tape) == new_text`
//! - Invertibility: reverse of a tape is symmetric
//! - No lossy coordinate guessing

pub mod builder;
pub mod chunk;
pub mod core;
pub mod mdl;
pub mod spans;

pub use chunk::TapeChunk;
pub use core::AlignmentTape;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        lcs::word_spans,
        merge::{RunKind, merged_runs_from_texts},
    };

    #[test]
    fn test_alignment_tape_from_texts_agents_md() {
        let old_line =
            "The workspace also holds the engine's first consumer: **`extension/pi/`** —";
        let new_line = "The workspace also holds **`extension/pi/`** — the pi review extension";

        let tape = AlignmentTape::from_texts(old_line, new_line, None);

        assert_eq!(tape.project_old(), old_line);
        assert_eq!(tape.project_new(), new_line);

        let spans = tape.to_spans();
        let ws = word_spans(old_line, new_line);
        assert_eq!(spans.del, ws.del);
        assert_eq!(spans.add, ws.add);

        let runs = tape.to_merged_runs();
        let legacy_runs = merged_runs_from_texts(old_line, new_line, &ws);
        assert_eq!(runs, legacy_runs);
    }

    #[test]
    fn test_alignment_tape_whole_line_fallback() {
        let old_line = "completely old content";
        let new_line = "entirely different line";

        let tape = AlignmentTape::from_texts(old_line, new_line, None);
        assert_eq!(tape.project_old(), old_line);
        assert_eq!(tape.project_new(), new_line);

        let spans = tape.to_spans();
        let ws = word_spans(old_line, new_line);
        assert_eq!(spans.del, ws.del);
        assert_eq!(spans.add, ws.add);
    }

    #[test]
    fn test_alignment_tape_reversibility_property() {
        let test_pairs = [
            ("", ""),
            ("a", ""),
            ("", "b"),
            ("same", "same"),
            ("foo bar baz", "foo qux baz"),
            ("let x = 1;", "let mut x = 1;"),
            (
                "fn calculate(a: i32) -> i32 {",
                "pub fn calculate(a: i32, b: i32) -> Result<i32> {",
            ),
            ("    if k < floor {", "    if let Some(floor) = floor {"),
            (
                "/// Documentation comment here.",
                "/// Updated documentation comment here!",
            ),
            ("東京特許許可局局長", "東京特許許可局第1号局長"),
            ("emoji 🚀 rocket launch", "emoji 🛸 ufo sighting"),
            (
                "const arr = [1, 2, 3, 4, 5];",
                "const arr = [1, 2, 99, 4, 5, 6];",
            ),
            (
                "<div><span>Nested HTML</span></div>",
                "<div class=\"main\"><span>Nested HTML updated</span></div>",
            ),
        ];

        for (old_text, new_text) in test_pairs {
            let tape = AlignmentTape::from_texts(old_text, new_text, None);
            assert_eq!(
                tape.project_old(),
                old_text,
                "tape.project_old() failed for ({:?}, {:?})",
                old_text,
                new_text
            );
            assert_eq!(
                tape.project_new(),
                new_text,
                "tape.project_new() failed for ({:?}, {:?})",
                old_text,
                new_text
            );
        }
    }

    #[test]
    fn test_prefix_suffix_peeling_equivalence() {
        let old = "    let result = execute_computation(arg1, old_param, arg3);";
        let new = "    let result = execute_computation(arg1, new_param, arg3);";
        let tape = AlignmentTape::from_texts(old, new, None);

        assert_eq!(tape.project_old(), old);
        assert_eq!(tape.project_new(), new);
        assert_eq!(tape.clone().reverse().reverse(), tape);

        let runs = tape.to_merged_runs();
        let old_extracted: String = runs
            .iter()
            .filter(|r| r.kind == RunKind::Ctx || r.kind == RunKind::Del)
            .map(|r| r.text)
            .collect();
        let new_extracted: String = runs
            .iter()
            .filter(|r| r.kind == RunKind::Ctx || r.kind == RunKind::Add)
            .map(|r| r.text)
            .collect();
        assert_eq!(old_extracted, old);
        assert_eq!(new_extracted, new);

        // Trailing change (like stress test)
        let old_tail = "    let value = 42;";
        let new_tail = "    let value = 42;~";
        let tape_tail = AlignmentTape::from_texts(old_tail, new_tail, None);
        assert_eq!(tape_tail.project_old(), old_tail);
        assert_eq!(tape_tail.project_new(), new_tail);
        assert_eq!(tape_tail.clone().reverse().reverse(), tape_tail);

        // Leading change (common suffix)
        let old_head = "prev_calc(42);";
        let new_head = "next_calc(42);";
        let tape_head = AlignmentTape::from_texts(old_head, new_head, None);
        assert_eq!(tape_head.project_old(), old_head);
        assert_eq!(tape_head.project_new(), new_head);
        assert_eq!(tape_head.clone().reverse().reverse(), tape_head);

        // Trailing whitespace modification
        let old_ws = "let x = 1;   ";
        let new_ws = "let x = 1;   // comment";
        let tape_ws = AlignmentTape::from_texts(old_ws, new_ws, None);
        assert_eq!(tape_ws.project_old(), old_ws);
        assert_eq!(tape_ws.project_new(), new_ws);
        assert_eq!(tape_ws.clone().reverse().reverse(), tape_ws);
    }
}
