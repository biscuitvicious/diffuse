//! Unit tests for diff identity shift transformations.

use super::*;
use crate::parse::{AddLine, CtxLine, DelLine, Hunk, Row};
use diffuse_syntax::registry::lang_profile;

fn hunk(rows: Vec<Row>) -> Hunk {
    Hunk {
        old_start: 1,
        old_count: 1,
        new_start: 1,
        new_count: 1,
        section: String::new(),
        rows,
        above_ctx: 0,
        below_ctx: 0,
    }
}

#[test]
fn test_max_shift_down_rows() {
    let h = hunk(vec![
        Row::del(DelLine::new(10, "old line")),
        Row::add(AddLine::new(20, "line 1")),
        Row::add(AddLine::new(21, "    }")),
        Row::add(AddLine::new(22, "")),
        Row::add(AddLine::new(23, "    pub fn next() {}")),
        Row::add(AddLine::new(24, "    }")),
        Row::ctx(CtxLine::new(15, 25, "    }")),
        Row::ctx(CtxLine::new(16, 26, "")),
    ]);

    let max_rows = max_shift_down_rows(&h, 2, 6);
    assert_eq!(
        max_rows, 2,
        "Should be able to shift 2 rows (closing brace and blank line)"
    );
}

#[test]
fn test_apply_shift_down_identity() {
    let mut h = hunk(vec![
        Row::del(DelLine::new(10, "old line")),
        Row::add(AddLine::new(20, "line 1")),
        Row::add(AddLine::new(21, "    }")),
        Row::add(AddLine::new(22, "")),
        Row::add(AddLine::new(23, "    pub fn next() {}")),
        Row::ctx(CtxLine::new(12, 24, "    }")),
        Row::ctx(CtxLine::new(13, 25, "")),
    ]);

    apply_shift_down_identity(&mut h, 2, 5, 2);

    assert_eq!(h.rows.len(), 7);
    // Released adds (2,3) became context.
    assert!(
        matches!(h.rows[2], Row::Ctx { .. }),
        "released add becomes ctx"
    );
    assert_eq!(h.rows[2].new_line(), Some(21));
    assert_eq!(h.rows[2].old_line(), Some(12));
    assert!(
        matches!(h.rows[3], Row::Ctx { .. }),
        "released blank becomes ctx"
    );
    // Absorbed context (5,6) became adds.
    assert!(
        matches!(h.rows[5], Row::Add { .. }),
        "absorbed ctx becomes add"
    );
    assert_eq!(h.rows[5].new_line(), Some(24));
    assert!(
        matches!(h.rows[6], Row::Add { .. }),
        "absorbed blank becomes add"
    );
    assert_eq!(h.rows[6].new_line(), Some(25));
}

#[test]
fn test_semantic_boundary_score() {
    let rs = lang_profile("rs");
    // Boundary before a function declaration
    let score_fn = semantic_boundary_score(Some("    }"), Some("    pub fn compute() {"), rs);
    // Boundary inside function body
    let score_mid =
        semantic_boundary_score(Some("        let x = 1;"), Some("        let y = 2;"), rs);

    assert!(
        score_fn > score_mid,
        "Boundary before function declaration should score higher than mid-expression boundary"
    );

    // When profile is None, no syntax bonuses are added
    let score_none = semantic_boundary_score(Some("    }"), Some("    pub fn compute() {"), None);
    assert_eq!(score_none, 0);
}

#[test]
fn test_inline_hunk_merging() {
    let mut f = DiffFile {
        path: std::path::PathBuf::from("src/main.rs"),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: crate::parse::FileStatus::Modified,
        no_content: false,
        new_line_count: 50,
        old_line_count: 50,
        old_content: (1..=50).map(|i| format!("line {i}")).collect(),
        new_content: (1..=50).map(|i| format!("line {i}")).collect(),
        raw_hunks: Vec::new(),
        is_binary: false,
        has_file_headers: false,
        old_bytes: None,
        new_bytes: None,
        hunks: vec![
            Hunk {
                old_start: 10,
                old_count: 3,
                new_start: 10,
                new_count: 3,
                section: String::new(),
                rows: vec![
                    Row::ctx(CtxLine::new(10, 10, "line 10")),
                    Row::mod_row(
                        DelLine::new(11, "line 11"),
                        AddLine::new(11, "line 11 modified"),
                    ),
                    Row::ctx(CtxLine::new(12, 12, "line 12")),
                ],
                above_ctx: 1,
                below_ctx: 1,
            },
            Hunk {
                old_start: 15,
                old_count: 3,
                new_start: 15,
                new_count: 3,
                section: String::new(),
                rows: vec![
                    Row::ctx(CtxLine::new(15, 15, "line 15")),
                    Row::mod_row(
                        DelLine::new(16, "line 16"),
                        AddLine::new(16, "line 16 modified"),
                    ),
                    Row::ctx(CtxLine::new(17, 17, "line 17")),
                ],
                above_ctx: 1,
                below_ctx: 1,
            },
        ],
    };

    normalize_and_merge_hunks(&mut f, 6);

    assert_eq!(
        f.hunks.len(),
        1,
        "Two hunks separated by only 2 lines (gap < 2*budget) must merge into 1 contiguous hunk"
    );
    assert_eq!(f.hunks[0].old_start, 5); // expanded leading context (line 11 - 6 = line 5)
    assert_eq!(f.hunks[0].rows.len(), 18); // lines 5..=22 (6 above + mod11 + ctx12..15 + mod16 + 6 below)
}

#[test]
fn test_context_budget_normalization() {
    let mut f = DiffFile {
        path: std::path::PathBuf::from("src/main.rs"),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: crate::parse::FileStatus::Modified,
        no_content: false,
        new_line_count: 30,
        old_line_count: 30,
        old_content: (1..=30).map(|i| format!("line {i}")).collect(),
        new_content: (1..=30).map(|i| format!("line {i}")).collect(),
        raw_hunks: Vec::new(),
        is_binary: false,
        has_file_headers: false,
        old_bytes: None,
        new_bytes: None,
        hunks: vec![Hunk {
            old_start: 10,
            old_count: 1,
            new_start: 10,
            new_count: 1,
            section: String::new(),
            rows: vec![Row::mod_row(
                DelLine::new(10, "line 10"),
                AddLine::new(10, "line 10 mod"),
            )],
            above_ctx: 0,
            below_ctx: 0,
        }],
    };

    normalize_file_context_budget(&mut f, 6);

    let h = &f.hunks[0];
    assert_eq!(h.above_ctx, 6, "Must expand to 6 leading context lines");
    assert_eq!(h.below_ctx, 6, "Must expand to 6 trailing context lines");
    assert_eq!(h.rows.len(), 13); // 6 above + 1 mod + 6 below
    assert_eq!(h.old_start, 4); // line 10 - 6 = line 4
}

#[test]
fn test_semantic_slide_addition_to_function_header() {
    let h = hunk(vec![
        Row::add(AddLine::new(21, "    }")),
        Row::add(AddLine::new(22, "")),
        Row::add(AddLine::new(23, "    pub fn new_func() {")),
        Row::add(AddLine::new(24, "        step();")),
        Row::ctx(CtxLine::new(18, 25, "    }")),
        Row::ctx(CtxLine::new(19, 26, "")),
    ]);

    let profile = lang_profile("rs");
    let shifted = pass_shift_hunk(&h, profile);

    // The leading "}" and blank are released into context; the matching
    // trailing context becomes the additions.
    assert!(
        matches!(shifted.rows[0], Row::Ctx { .. }),
        "leading brace is context"
    );
    assert_eq!(shifted.rows[0].text(), "    }");
    assert!(
        matches!(shifted.rows[1], Row::Ctx { .. }),
        "blank is context"
    );
    assert_eq!(shifted.rows[2].text(), "    pub fn new_func() {");
    assert_eq!(shifted.rows[2].new_line(), Some(23));
    assert_eq!(shifted.rows[3].text(), "        step();");
    assert!(
        matches!(shifted.rows[4], Row::Add { .. }),
        "absorbed brace is add"
    );
    assert_eq!(shifted.rows[4].text(), "    }");
    assert!(
        matches!(shifted.rows[5], Row::Add { .. }),
        "absorbed blank is add"
    );
    assert_eq!(shifted.rows[5].text(), "");
}

#[test]
fn test_normalize_and_merge_hunks() {
    let mut f = DiffFile {
        path: std::path::PathBuf::from("src/main.rs"),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: crate::parse::FileStatus::Modified,
        no_content: false,
        new_line_count: 50,
        old_line_count: 50,
        old_content: (1..=50).map(|i| format!("line {i}")).collect(),
        new_content: (1..=50).map(|i| format!("line {i}")).collect(),
        raw_hunks: Vec::new(),
        is_binary: false,
        has_file_headers: false,
        old_bytes: None,
        new_bytes: None,
        hunks: vec![
            Hunk {
                old_start: 10,
                old_count: 1,
                new_start: 10,
                new_count: 1,
                section: String::new(),
                rows: vec![Row::mod_row(
                    DelLine::new(10, "line 10"),
                    AddLine::new(10, "line 10 mod"),
                )],
                above_ctx: 0,
                below_ctx: 0,
            },
            Hunk {
                old_start: 20,
                old_count: 1,
                new_start: 20,
                new_count: 1,
                section: String::new(),
                rows: vec![Row::mod_row(
                    DelLine::new(20, "line 20"),
                    AddLine::new(20, "line 20 mod"),
                )],
                above_ctx: 0,
                below_ctx: 0,
            },
        ],
    };

    // Budget = 6. Gap between line 10 and line 20 is 9 lines (< 2 * 6 = 12).
    // Expanding context causes them to touch and merge into 1 unified hunk.
    normalize_and_merge_hunks(&mut f, 6);

    assert_eq!(
        f.hunks.len(),
        1,
        "Hunks with gap 9 < 2*budget=12 must merge into 1 hunk"
    );
    assert_eq!(
        f.hunks[0].old_start, 4,
        "Must expand leading context by 6 (line 10 - 6 = line 4)"
    );
    assert_eq!(f.hunks[0].above_ctx, 6);
    assert_eq!(f.hunks[0].below_ctx, 6);
}

#[test]
fn test_semantic_slide_json_object_closing_delimiter() {
    let h = hunk(vec![
        Row::del(DelLine::new(
            2028,
            "                  \"text\": \"        \"",
        )),
        Row::add(AddLine::new(2029, "                  \"text\": \"    \"")),
        Row::add(AddLine::new(2030, "                },")),
        Row::add(AddLine::new(2031, "                {")),
        Row::add(AddLine::new(2032, "                  \"kind\": \"del\",")),
        Row::add(AddLine::new(2033, "                  \"text\": \")\"")),
        Row::ctx(CtxLine::new(2029, 2034, "                },")),
    ]);

    let profile = lang_profile("json");
    let shifted = pass_shift_hunk(&h, profile);

    assert!(
        matches!(shifted.rows[2], Row::Ctx { .. }),
        "line 2030 closing brace must be context, got {:?}",
        shifted.rows[2]
    );
    assert_eq!(shifted.rows[2].text(), "                },");
    assert_eq!(shifted.rows[2].new_line(), Some(2030));

    assert!(
        matches!(shifted.rows[6], Row::Add { .. }),
        "line 2034 closing brace must be add, got {:?}",
        shifted.rows[6]
    );
    assert_eq!(shifted.rows[6].text(), "                },");
    assert_eq!(shifted.rows[6].new_line(), Some(2034));
}

#[test]
fn test_shift_down_recognizes_python_decorator_boundary() {
    let py = lang_profile("py");
    let h = hunk(vec![
        Row::del(DelLine::new(10, "old line")),
        Row::add(AddLine::new(20, "    pass")),
        Row::add(AddLine::new(21, "    )")),
        Row::add(AddLine::new(22, "@dataclass")),
        Row::add(AddLine::new(23, "class Foo:")),
    ]);
    let shift_rows = calculate_needed_shift_down(&h, 1, 5, 2, py);
    assert_eq!(
        shift_rows, 1,
        "Should shift down closing delimiter before decorator boundary"
    );
}

#[test]
fn test_normalize_context_preserves_pure_context_hunk() {
    let mut f = DiffFile {
        path: "test.rs".into(),
        old_path: None,
        old_mode: None,
        new_mode: None,
        is_binary: false,
        has_file_headers: false,
        status: crate::parse::FileStatus::Modified,
        no_content: false,
        old_content: vec![],
        new_content: vec![],
        old_bytes: None,
        new_bytes: None,
        old_line_count: 30,
        new_line_count: 30,
        raw_hunks: Vec::new(),
        hunks: vec![Hunk {
            old_start: 1,
            old_count: 5,
            new_start: 1,
            new_count: 5,
            section: String::new(),
            rows: (1..=5)
                .map(|i| Row::ctx(CtxLine::new(i, i, format!("line {i}"))))
                .collect(),
            above_ctx: 5,
            below_ctx: 5,
        }],
    };

    normalize_context(&mut f, 2);

    assert_eq!(f.hunks.len(), 1);
    assert_eq!(
        f.hunks[0].rows.len(),
        5,
        "pure context hunk must not be trimmed to zero or below visual"
    );
}

#[test]
fn context_expansion_stops_at_snapshot_disagreement() {
    // A `-w` tape leaves whitespace-only differences inside "unchanged"
    // regions: a padding context row over such a pair would render text one
    // snapshot side contradicts. Expansion must stop at the first
    // disagreeing pair, in both directions — a no-op where both snapshots
    // agree everywhere (default tapes).
    let old_side: Vec<String> = vec![
        "a".into(),              // 1
        "b".into(),              // 2
        "    ws-differs".into(), // 3 (old: 4 spaces)
        "c".into(),              // 4
        "d".into(),              // 5
        "center".into(),         // 6 (hunk anchor row)
        "\tws-differs".into(),   // 7 (old: tab)
        "e".into(),              // 8
        "f".into(),              // 9
    ];
    let new_side: Vec<String> = vec![
        "a".into(),              // 1
        "b".into(),              // 2
        "\tws-differs".into(),   // 3 (new: tab)
        "c".into(),              // 4
        "d".into(),              // 5
        "center".into(),         // 6
        "    ws-differs".into(), // 7 (new: 4 spaces)
        "e".into(),              // 8
        "f".into(),              // 9
    ];
    let mut f = DiffFile {
        path: std::path::PathBuf::from("src/main.rs"),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: crate::parse::FileStatus::Modified,
        no_content: false,
        new_line_count: old_side.len(),
        old_line_count: new_side.len(),
        old_content: old_side,
        new_content: new_side,
        raw_hunks: Vec::new(),
        is_binary: false,
        has_file_headers: false,
        old_bytes: None,
        new_bytes: None,
        hunks: vec![Hunk {
            old_start: 6,
            old_count: 1,
            new_start: 6,
            new_count: 1,
            section: String::new(),
            rows: vec![Row::mod_row(
                DelLine::new(6, "center"),
                AddLine::new(6, "center !"),
            )],
            above_ctx: 0,
            below_ctx: 0,
        }],
    };
    normalize_file_context_budget(&mut f, 4);
    let h = &f.hunks[0];
    // Leading: position 5 agrees, position 4 agrees, position 3 differs —
    // expansion gains exactly the two agreeing rows (5, 4), never 3.
    assert_eq!(
        h.above_ctx, 2,
        "expansion stops before the disagreeing pair"
    );
    assert_eq!(h.old_start, 4);
    // Trailing: position 7 differs immediately — no trailing padding.
    assert_eq!(h.below_ctx, 0, "expansion stops at the disagreeing pair");
    assert_eq!(h.old_count, 3);
    for r in &h.rows {
        if let Row::Ctx { line: c, .. } = r {
            assert_eq!(
                f.old_content[c.old_pos as usize - 1],
                f.new_content[c.new_pos as usize - 1],
                "context rows may only sit at agreeing positions"
            );
        }
    }
}

#[test]
fn context_expansion_treats_fallback_unknown_as_agreement() {
    // The fallback content reconstruction pads unknown lines with empty
    // strings: a padding position where one side is empty is *unknown*, not
    // a disagreement — expansion keeps its legacy single-side behavior
    // (files reviewed with only one snapshot available).
    let mut f = DiffFile {
        path: std::path::PathBuf::from("src/main.rs"),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: crate::parse::FileStatus::Modified,
        no_content: false,
        new_line_count: 10,
        old_line_count: 10,
        // Old side fallback-shaped: "" pads around the tape-covered span.
        old_content: vec![String::new(); 10],
        new_content: (1..=10).map(|i| format!("line {i}")).collect(),
        raw_hunks: Vec::new(),
        is_binary: false,
        has_file_headers: false,
        old_bytes: None,
        new_bytes: None,
        hunks: vec![Hunk {
            old_start: 5,
            old_count: 1,
            new_start: 5,
            new_count: 1,
            section: String::new(),
            rows: vec![Row::mod_row(
                DelLine::new(5, "line 5"),
                AddLine::new(5, "line 5 changed"),
            )],
            above_ctx: 0,
            below_ctx: 0,
        }],
    };
    normalize_file_context_budget(&mut f, 4);
    let h = &f.hunks[0];
    assert_eq!(
        h.above_ctx, 4,
        "unknown (empty) old side must not block padding"
    );
    assert_eq!(h.below_ctx, 4);
}
