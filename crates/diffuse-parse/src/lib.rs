//! Unified diff parsing and core AST data structures.
//!
//! Models the diff hierarchy: `DiffFile` -> `Hunk` -> `Row`.

pub mod diff;
pub mod error;
pub mod file;
pub mod hunk;
pub mod path;
pub mod pathspec;
pub mod row;

pub use diff::{
    ParseDiffOptions, parse_diff, parse_diff_for_each, parse_diff_from_reader,
    parse_diff_from_reader_with_options, parse_diff_lines, parse_diff_lines_with_options,
    parse_diff_lines_with_raw, parse_diff_with_raw_from_reader, zero_hunk_section,
};
pub use error::{HunkCountMismatch, check_hunk, check_hunk_counts};
pub use file::{
    DiffFile, FileStatus, hunk_path, is_valid_diff_file, parse_diff_git_paths, unquote_git_path,
};
pub use hunk::{Hunk, add_count, del_count, parse_hunk_header};
pub use path::{
    os_str_split_at_ascii_byte, path_display, path_from_bytes, path_is_empty, serde_opt_path,
    serde_opt_path_ref, serde_path, serde_path_ref, serde_vec_path,
};
pub use pathspec::{
    pathspec_clean, pathspec_has_dir_suffix, pathspec_is_exclude, pathspec_is_glob,
    pathspec_literal_prefix, pathspec_matches_single, pathspec_strip_exclude, pathspecs_match,
};
pub use row::{AddLine, CtxLine, DelLine, GroupId, PeerGroup, Row, RowKind, RunKind, Spans};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_diff_components_reverse_involution() {
        let files = parse_diff(diff::tests::DIFF).unwrap();
        for f in &files {
            let rev = f.clone().reverse();
            assert_eq!(
                rev.reverse(),
                *f,
                "DiffFile reverse is an involution for {}",
                f.path.display()
            );
            for h in &f.hunks {
                let h_rev = h.clone().reverse();
                assert_eq!(h_rev.reverse(), *h, "Hunk reverse is an involution");
                for r in &h.rows {
                    let r_rev = r.clone().reverse();
                    assert_eq!(r_rev.reverse(), *r, "Row reverse is an involution");
                }
            }
        }

        // Spans reverse
        let spans = Spans {
            del: vec![(0, 5), (10, 15)],
            add: vec![(2, 8)],
        };
        let rev_spans = spans.clone().reverse();
        assert_eq!(rev_spans.del, spans.add);
        assert_eq!(rev_spans.add, spans.del);
        assert_eq!(rev_spans.reverse(), spans);

        // Mod row reverse
        let mod_row = Row::mod_with_spans(
            DelLine::new(38, "old line text"),
            AddLine::new(42, "new line text"),
            spans.clone(),
        );
        let rev_mod = mod_row.clone().reverse();
        assert_eq!(rev_mod.kind(), RowKind::Mod);
        assert_eq!(rev_mod.text(), "old line text");
        assert_eq!(rev_mod.old_text(), Some("new line text"));
        assert_eq!(rev_mod.new_line(), Some(38));
        assert_eq!(rev_mod.old_line(), Some(42));
        assert_eq!(rev_mod.reverse(), mod_row);

        // MovSrc <-> MovTgt reverse
        let mov_src = Row::MovSrc {
            line: DelLine::new(10, "moved text"),
            spans: spans.clone(),
            cached_runs: vec![(RunKind::MovedSrc, "moved text".to_string())],
            group: None,
        };
        let rev_mov = mov_src.clone().reverse();
        assert_eq!(rev_mov.kind(), RowKind::Mov);
        assert_eq!(rev_mov.new_line(), Some(10));
        assert_eq!(rev_mov.reverse(), mov_src);

        // Grouped Add <-> Del reverse preserves the peer group (with N/M
        // swapped)
        let grouped_add = Row::Add {
            line: AddLine::new(105, "grouped text"),
            spans: spans.clone(),
            cached_runs: vec![(RunKind::MovedTgt, "grouped text".to_string())],
            group: Some(PeerGroup {
                id: GroupId(3),
                slot: 1,
                slots: 3,
                n: 2,
                m: 3,
            }),
        };
        let rev_grouped = grouped_add.clone().reverse();
        assert_eq!(
            rev_grouped.group(),
            Some(PeerGroup {
                id: GroupId(3),
                slot: 1,
                slots: 3,
                n: 3,
                m: 2,
            })
        );
        assert_eq!(rev_grouped.old_line(), Some(105));
        assert_eq!(rev_grouped.reverse(), grouped_add);

        // Grouped Mod reverse swaps the peer group N/M like any group member
        let grouped_mod = Row::Mod {
            old_line: DelLine::new(38, "old line text"),
            new_line: AddLine::new(42, "new line text"),
            spans: spans.clone(),
            cached_runs: Vec::new(),
            group: Some(PeerGroup {
                id: GroupId(3),
                slot: 1,
                slots: 3,
                n: 2,
                m: 3,
            }),
        };
        let rev_grouped_mod = grouped_mod.clone().reverse();
        assert_eq!(
            rev_grouped_mod.group(),
            Some(PeerGroup {
                id: GroupId(3),
                slot: 1,
                slots: 3,
                n: 3,
                m: 2,
            })
        );
        assert_eq!(rev_grouped_mod.reverse(), grouped_mod);
    }
}
