use super::*;
use crate::merge::RunKind;

#[test]
fn test_diffuse_theme_magic_to_default() {
    let old = "    let rendered = render_pipeline_output(&out, &DiffuseTheme::MAGIC, true);";
    let new = "    let rendered = render_pipeline_output(&out, &DiffuseTheme::dark(), true);";
    let tape = AlignmentTape::from_texts(old, new, None);
    eprintln!("THEME TAPE: {:#?}", tape);
    let runs = tape.to_merged_runs();
    eprintln!("THEME RUNS: {:#?}", runs);
    let del_run = runs.iter().find(|r| r.kind == RunKind::Del).unwrap();
    assert_eq!(del_run.text, "MAGIC");
}

#[test]
fn test_alignment_tape_backtick_clean_single_edits_preserved() {
    // Flag insertion inside backticks:
    let old1 = "- `cargo clippy -- -D warnings`";
    let new1 = "- `cargo +nightly clippy -- -D warnings`";
    let tape1 = AlignmentTape::from_texts(old1, new1, None);
    let runs1 = tape1.to_merged_runs();
    let add_run = runs1.iter().find(|r| r.kind == RunKind::Add);
    assert!(add_run.is_some());
    assert_eq!(add_run.unwrap().text, "+nightly ");

    // Prefix deletion inside backticks:
    let old2 = "/// `resolved_layers` is populated";
    let new2 = "/// `layers` is populated";
    let tape2 = AlignmentTape::from_texts(old2, new2, None);
    let runs2 = tape2.to_merged_runs();
    let del_run = runs2.iter().find(|r| r.kind == RunKind::Del);
    assert!(del_run.is_some());
    assert_eq!(del_run.unwrap().text, "resolved_");
}

#[test]
fn test_paths_with_different_roots_and_basenames_not_fragmented() {
    let old = "Run extension/pi/scripts/install.sh now";
    let new = "Run ./scripts/check.sh now";
    let tape = AlignmentTape::from_texts(old, new, None);
    let runs = tape.to_merged_runs();
    let tuples: Vec<(RunKind, &str)> = runs.iter().map(|r| (r.kind, r.text)).collect();

    // Generic alignment aligns identical subwords and punctuation (`scripts/`
    // and `.sh`) without path-specific heuristics:
    assert_eq!(
        tuples,
        vec![
            (RunKind::Ctx, "Run "),
            (RunKind::Del, "extension/pi/"),
            (RunKind::Add, "./"),
            (RunKind::Ctx, "scripts/"),
            (RunKind::Del, "install"),
            (RunKind::Add, "check"),
            (RunKind::Ctx, ".sh now"),
        ]
    );
}

#[test]
fn test_theme_table_code_span_alignment() {
    let old = "| `--theme <NAME>` | Color theme (`magic` default, `default`, etc.) |";
    let new = "| `--theme <NAME>` | Color theme (`default`, `dark`, `black`) |";
    let tape = AlignmentTape::from_texts(old, new, None);
    let runs = tape.to_merged_runs();

    assert_eq!(runs.len(), 6);
    assert_eq!(runs[0].kind, RunKind::Ctx);
    assert_eq!(runs[0].text, "| `--theme <NAME>` | Color theme (");
    assert_eq!(runs[1].kind, RunKind::Del);
    assert_eq!(runs[1].text, "`magic` default, ");
    assert_eq!(runs[2].kind, RunKind::Ctx);
    assert_eq!(runs[2].text, "`default`, ");
    assert_eq!(runs[3].kind, RunKind::Del);
    assert_eq!(runs[3].text, "etc.");
    assert_eq!(runs[4].kind, RunKind::Add);
    assert_eq!(runs[4].text, "`dark`, `black`");
    assert_eq!(runs[5].kind, RunKind::Ctx);
    assert_eq!(runs[5].text, ") |");
}

#[test]
fn test_theme_line_259() {
    let old = "    /// Resolve a theme by name (`\"magic\"`, `\"deep_black\"`, `\"legacy\"`).";
    let new = "    /// Resolve a theme by name (`\"default\"`, `\"dark\"`, `\"black\"`).";
    let tape = AlignmentTape::from_texts(old, new, None);
    assert_eq!(tape.project_old(), old);
    assert_eq!(tape.project_new(), new);

    let runs = tape.to_merged_runs();
    let del_texts: Vec<&str> = runs
        .iter()
        .filter(|r| r.kind == RunKind::Del)
        .map(|r| r.text)
        .collect();
    let add_texts: Vec<&str> = runs
        .iter()
        .filter(|r| r.kind == RunKind::Add)
        .map(|r| r.text)
        .collect();
    assert_eq!(del_texts, vec!["magic\"`, `\"deep_black\"`, `\"legacy"]);
    assert_eq!(add_texts, vec!["default\"`, `\"dark\"`, `\"black"]);
}

#[test]
fn test_ansi_and_digit_letter_boundary_subword_alignment() {
    // 141mstruct vs 147mstruct: mstruct must be Common
    let old = "    assert!(md.contains(\"\\x1b[38;5;141mstruct\\x1b[39m\"));";
    let new = "    assert!(md.contains(\"\\x1b[38;5;147mstruct\\x1b[39m\"));";
    let tape = AlignmentTape::from_texts(old, new, None);
    let runs = tape.to_merged_runs();

    assert!(
        runs.iter()
            .any(|r| r.kind == RunKind::Ctx && r.text.contains("mstruct")),
        "mstruct must be common context, got runs: {:#?}",
        runs
    );
    let del_run = runs.iter().find(|r| r.kind == RunKind::Del).unwrap();
    assert_eq!(del_run.text, "141");
    let add_run = runs.iter().find(|r| r.kind == RunKind::Add).unwrap();
    assert_eq!(add_run.text, "147");

    // 123m vs 456m: m must be Common
    let old2 = "let val = 123m;";
    let new2 = "let val = 456m;";
    let tape2 = AlignmentTape::from_texts(old2, new2, None);
    let runs2 = tape2.to_merged_runs();
    assert!(
        runs2
            .iter()
            .any(|r| r.kind == RunKind::Ctx && r.text.starts_with('m')),
        "m must be common context, got runs: {:#?}",
        runs2
    );
    let del_run2 = runs2.iter().find(|r| r.kind == RunKind::Del).unwrap();
    assert_eq!(del_run2.text, "123");
    let add_run2 = runs2.iter().find(|r| r.kind == RunKind::Add).unwrap();
    assert_eq!(add_run2.text, "456");

    // 173mConfig vs Config: Config must be Common
    let old3 = "    assert!(md.contains(\"\\x1b[38;5;173mConfig\\x1b[39m\"));";
    let new3 = "    assert!(md.contains(\"Config\"));";
    let tape3 = AlignmentTape::from_texts(old3, new3, None);
    let runs3 = tape3.to_merged_runs();
    assert!(
        runs3
            .iter()
            .any(|r| r.kind == RunKind::Ctx && r.text == "Config"),
        "Config must be common context, got runs: {:#?}",
        runs3
    );
}

#[test]
fn test_subword_cohesion_identifier_not_split_across_del() {
    let old = "import { existsSync, readFileSync } from \"node:fs\";";
    let new = "import { existsSync } from \"node:fs\";";
    let tape = AlignmentTape::from_texts(old, new, None);
    let runs = tape.to_merged_runs();
    assert!(
        runs.iter()
            .any(|r| r.kind == RunKind::Ctx && r.text.contains("existsSync")),
        "existsSync must remain intact as common context, got runs: {:#?}",
        runs
    );
}

#[test]
fn test_unindented_closing_delimiter_recognized_as_common() {
    let old = "                },";
    let new = "            },";
    let tape = AlignmentTape::from_texts(old, new, None);
    let runs = tape.to_merged_runs();
    assert!(
        runs.iter()
            .any(|r| r.kind == RunKind::Ctx && r.text.ends_with("},")),
        "bracket '}},' must be common context, got runs: {:#?}",
        runs
    );
    assert!(
        !runs
            .iter()
            .any(|r| (r.kind == RunKind::Del || r.kind == RunKind::Add) && r.text.contains('}')),
        "bracket '}}' must not be struck or filled, got runs: {:#?}",
        runs
    );

    // Also verify closing brace alone
    let old_brace = "                }";
    let new_brace = "            }";
    let tape_brace = AlignmentTape::from_texts(old_brace, new_brace, None);
    let runs_brace = tape_brace.to_merged_runs();
    assert!(
        runs_brace
            .iter()
            .any(|r| r.kind == RunKind::Ctx && r.text.ends_with('}')),
        "brace '}}' must be common context, got runs: {:#?}",
        runs_brace
    );

    // Also verify closing paren with indentation increase
    let old_paren = "    )";
    let new_paren = "        )";
    let tape_paren = AlignmentTape::from_texts(old_paren, new_paren, None);
    let runs_paren = tape_paren.to_merged_runs();
    assert!(
        runs_paren
            .iter()
            .any(|r| r.kind == RunKind::Ctx && r.text.ends_with(')')),
        "paren ')' must be common context, got runs: {:#?}",
        runs_paren
    );
}

#[test]
fn test_line_77_style_methods_no_fragmentation() {
    let old = "    assert_eq!(s_add.tint_style(), Style::new().bg(Color::Fixed(22)));";
    let new = "    assert_eq!(add_style.tint_bg, theme.palette.add_tint_bg);";
    let tape = AlignmentTape::from_texts(old, new, None);
    let runs = tape.to_merged_runs();
    let run_tuples: Vec<(RunKind, &str)> = runs.iter().map(|r| (r.kind, r.text)).collect();
    assert_eq!(
        run_tuples,
        vec![
            (RunKind::Ctx, "    assert_eq!("),
            (RunKind::Del, "s_add"),
            (RunKind::Add, "add_style"),
            (RunKind::Ctx, ".tint_"),
            (RunKind::Del, "style()"),
            (RunKind::Add, "bg"),
            (RunKind::Ctx, ", "),
            (RunKind::Del, "Style::new().bg(Color::Fixed(22))"),
            (RunKind::Add, "theme.palette.add_tint_bg"),
            (RunKind::Ctx, ");"),
        ]
    );
}

#[test]
fn test_line_200_target_vis_no_chimera() {
    let old = "                        let target_vis = ((row_in_vh as f64 / (vh - 1) as f64) * max_scroll as f64)";
    let new = "                    let target_vis = Self::scrollbar_scroll_for_row(vh, max_scroll, row_relative);";
    let tape = AlignmentTape::from_texts(old, new, None);
    let runs = tape.to_merged_runs();
    let run_tuples: Vec<(RunKind, &str)> = runs.iter().map(|r| (r.kind, r.text)).collect();
    assert_eq!(
        run_tuples,
        vec![
            (RunKind::Del, "    "),
            (RunKind::Ctx, "                    let target_vis = "),
            (RunKind::Del, "((row_in_vh as f64 / (vh - 1) as f64) *"),
            (RunKind::Add, "Self::scrollbar_scroll_for_row(vh,"),
            (RunKind::Ctx, " max_scroll"),
            (RunKind::Del, " as f64)"),
            (RunKind::Add, ", row_relative);"),
        ]
    );
}

#[test]
fn test_opposite_boundary_subword_inversion_not_matched() {
    // Suffix vs Prefix: "s_add" vs "add_style" -> "add" is not matched across
    // inverted boundaries
    let tape1 = AlignmentTape::from_texts("s_add", "add_style", None);
    let runs1 = tape1.to_merged_runs();
    let tuples1: Vec<(RunKind, &str)> = runs1.iter().map(|r| (r.kind, r.text)).collect();
    assert_eq!(
        tuples1,
        vec![(RunKind::Del, "s_add"), (RunKind::Add, "add_style")]
    );

    // Prefix vs Suffix: "add_style" vs "s_add"
    let tape2 = AlignmentTape::from_texts("add_style", "s_add", None);
    let runs2 = tape2.to_merged_runs();
    let tuples2: Vec<(RunKind, &str)> = runs2.iter().map(|r| (r.kind, r.text)).collect();
    assert_eq!(
        tuples2,
        vec![(RunKind::Del, "add_style"), (RunKind::Add, "s_add")]
    );

    // Prefix vs Prefix: "row_in_vh" vs "row_relative" -> common prefix "row_"
    // preserved
    let tape3 = AlignmentTape::from_texts("row_in_vh", "row_relative", None);
    let runs3 = tape3.to_merged_runs();
    let tuples3: Vec<(RunKind, &str)> = runs3.iter().map(|r| (r.kind, r.text)).collect();
    assert_eq!(
        tuples3,
        vec![
            (RunKind::Ctx, "row_"),
            (RunKind::Del, "in_vh"),
            (RunKind::Add, "relative"),
        ]
    );

    // Suffix vs Suffix: "old_row" vs "new_row" -> common suffix "_row"
    // preserved
    let tape4 = AlignmentTape::from_texts("old_row", "new_row", None);
    let runs4 = tape4.to_merged_runs();
    let tuples4: Vec<(RunKind, &str)> = runs4.iter().map(|r| (r.kind, r.text)).collect();
    assert_eq!(
        tuples4,
        vec![
            (RunKind::Del, "old"),
            (RunKind::Add, "new"),
            (RunKind::Ctx, "_row"),
        ]
    );

    // Standalone vs Prefix: "row" vs "row_relative" -> common "row" preserved
    let tape5 = AlignmentTape::from_texts("row", "row_relative", None);
    let runs5 = tape5.to_merged_runs();
    let tuples5: Vec<(RunKind, &str)> = runs5.iter().map(|r| (r.kind, r.text)).collect();
    assert_eq!(
        tuples5,
        vec![(RunKind::Ctx, "row"), (RunKind::Add, "_relative")]
    );

    // Standalone vs Suffix: "row" vs "old_row" -> common "row" preserved
    let tape6 = AlignmentTape::from_texts("row", "old_row", None);
    let runs6 = tape6.to_merged_runs();
    let tuples6: Vec<(RunKind, &str)> = runs6.iter().map(|r| (r.kind, r.text)).collect();
    assert_eq!(tuples6, vec![(RunKind::Add, "old_"), (RunKind::Ctx, "row")]);
}

#[test]
fn test_common_whitespace_does_not_overpower_dissimilar_lines() {
    let old = "                                            })";
    let new = "                                            wrapped_glyph_hit(&txt, pat, seg_off, col, cw)";
    let tape = AlignmentTape::from_texts(old, new, None);
    assert_eq!(
        tape.chunks(),
        &[TapeChunk::Strike(old), TapeChunk::Fill(new)]
    );
}

#[test]
fn test_method_call_parens_insertion_before_trailing_comma() {
    let profile = diffuse_syntax::registry::lang_profile("rs");
    let old = "                            ar.del_text, er.del_text";
    let new = "                            ar.del_text(),";
    let tape = AlignmentTape::from_texts(old, new, profile);
    assert_eq!(tape.project_old(), old);
    assert_eq!(tape.project_new(), new);
    let runs = tape.to_merged_runs();
    assert_eq!(runs.len(), 4);
    assert_eq!(runs[0].kind, RunKind::Ctx);
    assert_eq!(runs[0].text, "                            ar.del_text");
    assert_eq!(runs[1].kind, RunKind::Add);
    assert_eq!(runs[1].text, "()");
    assert_eq!(runs[2].kind, RunKind::Ctx);
    assert_eq!(runs[2].text, ",");
    assert_eq!(runs[3].kind, RunKind::Del);
    assert_eq!(runs[3].text, " er.del_text");
}

#[test]
fn test_let_pairs_let_matched_tape() {
    let profile = diffuse_syntax::registry::lang_profile("rs");
    let old = "    let pairs = crate::lcs::lcs_pairs_ids(&ot.ids, nt_ids, ws, alnum);";
    let new = "    let matched =";
    let tape = AlignmentTape::from_texts(old, new, profile);
    assert_eq!(tape.project_old(), old);
    assert_eq!(tape.project_new(), new);
    let runs = tape.to_merged_runs();
    assert_eq!(runs.len(), 5);
    assert_eq!(runs[0].kind, RunKind::Ctx);
    assert_eq!(runs[0].text, "    let ");
    assert_eq!(runs[1].kind, RunKind::Del);
    assert_eq!(runs[1].text, "pairs");
    assert_eq!(runs[2].kind, RunKind::Add);
    assert_eq!(runs[2].text, "matched");
    assert_eq!(runs[3].kind, RunKind::Ctx);
    assert_eq!(runs[3].text, " =");
    assert_eq!(runs[4].kind, RunKind::Del);
    assert_eq!(
        runs[4].text,
        " crate::lcs::lcs_pairs_ids(&ot.ids, nt_ids, ws, alnum);"
    );
}

#[test]
fn test_tuple_call_to_struct_literal_not_interleaved() {
    let profile = diffuse_syntax::registry::lang_profile("rs");

    // Case 1: tuple variant constructor call with literal 3
    let old = "            state.execute(TuiCommand::MouseScrollDown(3));";
    let new = "            state.execute(TuiCommand::MouseScrollDown { n: 3, row, col });";

    let tape = AlignmentTape::from_texts(old, new, profile);
    assert_eq!(tape.project_old(), old);
    assert_eq!(tape.project_new(), new);
    let runs = tape.to_merged_runs();

    let del_runs: Vec<&str> = runs
        .iter()
        .filter(|r| r.kind == RunKind::Del)
        .map(|r| r.text)
        .collect();
    let add_runs: Vec<&str> = runs
        .iter()
        .filter(|r| r.kind == RunKind::Add)
        .map(|r| r.text)
        .collect();

    assert_eq!(del_runs, vec!["(3)"]);
    assert_eq!(add_runs, vec![" { n: 3, row, col }"]);

    // Case 2: tuple pattern match with identifier `n`
    let old2 = "            TuiCommand::MouseScrollDown(n) => {";
    let new2 = "            TuiCommand::MouseScrollDown { n, row, col } => {";

    let tape2 = AlignmentTape::from_texts(old2, new2, profile);
    assert_eq!(tape2.project_old(), old2);
    assert_eq!(tape2.project_new(), new2);
    let runs2 = tape2.to_merged_runs();

    let del_runs2: Vec<&str> = runs2
        .iter()
        .filter(|r| r.kind == RunKind::Del)
        .map(|r| r.text)
        .collect();
    let add_runs2: Vec<&str> = runs2
        .iter()
        .filter(|r| r.kind == RunKind::Add)
        .map(|r| r.text)
        .collect();

    assert_eq!(del_runs2, vec!["(n)"]);
    assert_eq!(add_runs2, vec![" { n, row, col }"]);
}

#[test]
fn test_tape_uncrosses_interleaved_delimiter_chunks() {
    let profile = diffuse_syntax::registry::lang_profile("rs");
    let old = "    let val = compute(foo[idx]);";
    let new = "    let val = compute(foo(idx));";

    let tape = AlignmentTape::from_texts(old, new, profile);
    assert_eq!(tape.project_old(), old);
    assert_eq!(tape.project_new(), new);
    let runs = tape.to_merged_runs();

    // `[idx]` to `(idx)` must be replaced atomically as `-[idx]+(idx)`
    // without interleaving `[` and `(`.
    let del_runs: Vec<&str> = runs
        .iter()
        .filter(|r| r.kind == RunKind::Del)
        .map(|r| r.text)
        .collect();
    let add_runs: Vec<&str> = runs
        .iter()
        .filter(|r| r.kind == RunKind::Add)
        .map(|r| r.text)
        .collect();

    assert_eq!(del_runs, vec!["[idx]"]);
    assert_eq!(add_runs, vec!["(idx)"]);
}

#[test]
fn test_tape_does_not_match_stray_parens_across_bracket_containers() {
    let profile = diffuse_syntax::registry::lang_profile("rs");
    let old = "    let mut result = Vec::with_capacity(items.len());";
    let new = "    let mut out = vec![0u8; items.len()];";

    let tape = AlignmentTape::from_texts(old, new, profile);
    assert_eq!(tape.project_old(), old);
    assert_eq!(tape.project_new(), new);
    let runs = tape.to_merged_runs();

    let common_texts: Vec<&str> = runs
        .iter()
        .filter(|r| r.kind == RunKind::Ctx)
        .map(|r| r.text)
        .collect();

    assert_eq!(common_texts, vec!["    let mut ", " = ", ";"]);
}

#[test]
fn test_subword_not_matched_to_split_identifier() {
    let profile = diffuse_syntax::registry::lang_profile("rs");
    let old = "    self.scroll_to_visual(self.scroll.saturating_sub(n));";
    let new = "    self.on_mouse_scroll(true, n, row, col);";

    let tape = AlignmentTape::from_texts(old, new, profile);
    assert_eq!(tape.project_old(), old);
    assert_eq!(tape.project_new(), new);
    let runs = tape.to_merged_runs();

    // `on_mouse_scroll` must remain intact as a whole token, not split into
    // `on_mouse_` and `scroll`
    assert!(
        runs.iter()
            .any(|r| r.kind == RunKind::Add && r.text == "on_mouse_scroll"),
        "on_mouse_scroll must remain intact as a complete added identifier: {:#?}",
        runs
    );
    assert!(
        !runs
            .iter()
            .any(|r| r.kind == RunKind::Add && r.text == "on_mouse_"),
        "on_mouse_scroll must not be split on subword scroll: {:#?}",
        runs
    );
}

#[test]
fn test_tape_inner_container_salience_purges_empty_to_nonempty_across_distinct_callers() {
    let profile = diffuse_syntax::registry::lang_profile("rs");
    let old = "        if containers[idx].is_none() {";
    let new = "        if !containers[idx].is_some_and(|c| c.is_quoted()) {";

    let tape = AlignmentTape::from_texts(old, new, profile);
    assert_eq!(tape.project_old(), old);
    assert_eq!(tape.project_new(), new);
    let runs = tape.to_merged_runs();

    let common_texts: Vec<&str> = runs
        .iter()
        .filter(|r| r.kind == RunKind::Ctx)
        .map(|r| r.text)
        .collect();
    assert_eq!(
        common_texts,
        vec!["        if ", "containers[idx].is_", " {"]
    );

    let del_texts: Vec<&str> = runs
        .iter()
        .filter(|r| r.kind == RunKind::Del)
        .map(|r| r.text)
        .collect();
    assert_eq!(del_texts, vec!["none()"]);

    let add_texts: Vec<&str> = runs
        .iter()
        .filter(|r| r.kind == RunKind::Add)
        .map(|r| r.text)
        .collect();
    assert_eq!(add_texts, vec!["!", "some_and(|c| c.is_quoted())"]);
}

#[test]
fn test_line_722_chunks() {
    let rs = diffuse_syntax::registry::lang_profile("rs");
    let old = "        if stack.last() == Some(&ContainerKind::Backtick) {";
    let new = "        .map(|opt| opt.and_then(ContainerKind::from_id))";
    let tape = AlignmentTape::from_texts(old, new, rs);
    assert_eq!(
        tape.chunks,
        vec![TapeChunk::Strike(old), TapeChunk::Fill(new)]
    );
}

#[test]
fn test_long_lines_exceeding_raw_token_product_cap_align_via_trimmed_middle_and_anchors() {
    // 1. Single mid-line edit past cap (>500 tokens on both sides, so ot*nt > 250_000).
    let prefix = "word ".repeat(280);
    let suffix = " tail".repeat(25);
    let old_mid = format!("| `Env` | {prefix}alpha_old{suffix} |");
    let new_mid = format!("| `Env` | {prefix}beta_new_token{suffix} |");
    assert!(
        tokenize_line(&old_mid).count() * tokenize_line(&new_mid).count()
            > DEFAULT_TOKEN_PRODUCT_CAP
    );
    let tape_mid = AlignmentTape::from_texts(&old_mid, &new_mid, None);
    assert_eq!(tape_mid.project_old(), old_mid);
    assert_eq!(tape_mid.project_new(), new_mid);
    assert!(
        tape_mid
            .chunks
            .iter()
            .any(|c| matches!(c, TapeChunk::Keep(_))),
        "single mid-line edit past cap must preserve Keep prefix/suffix: {:?}",
        tape_mid.chunks
    );
    assert!(
        tape_mid
            .chunks
            .iter()
            .any(|c| matches!(c, TapeChunk::Strike(s) if *s == "alpha_old")),
        "expected localized Strike(\"alpha_old\"), got {:?}",
        tape_mid.chunks
    );
    assert!(
        tape_mid
            .chunks
            .iter()
            .any(|c| matches!(c, TapeChunk::Fill(s) if *s == "beta_new_token")),
        "expected localized Fill(\"beta_new_token\"), got {:?}",
        tape_mid.chunks
    );

    // 2. Pure mid-line insertion past cap (mid_old == 0, mid_new > 0).
    let suffix_ins = "tail ".repeat(25);
    let old_ins = format!("| `Pid` | {prefix}{suffix_ins}|");
    let new_ins = format!("| `Pid` | {prefix}inserted_clause {suffix_ins}|");
    assert!(
        tokenize_line(&old_ins).count() * tokenize_line(&new_ins).count()
            > DEFAULT_TOKEN_PRODUCT_CAP
    );
    let tape_ins = AlignmentTape::from_texts(&old_ins, &new_ins, None);
    assert_eq!(tape_ins.project_old(), old_ins);
    assert_eq!(tape_ins.project_new(), new_ins);
    assert!(
        !tape_ins
            .chunks
            .iter()
            .any(|c| matches!(c, TapeChunk::Strike(_))),
        "pure mid-line insertion past cap must have zero Strike chunks: {:?}",
        tape_ins.chunks
    );
    assert!(
        tape_ins
            .chunks
            .iter()
            .any(|c| matches!(c, TapeChunk::Fill(s) if *s == "inserted_clause ")),
        "expected localized Fill(\"inserted_clause \"), got {:?}",
        tape_ins.chunks
    );

    // 3. Two localized edits near both ends of a long line with unique anchors in
    //    between so even `mid_old * mid_new > cap`, yet each gap stays small.
    let middle: String = (0..260)
        .map(|i| {
            let a = (b'a' + ((i / 26) % 26) as u8) as char;
            let b = (b'a' + (i % 26) as u8) as char;
            format!("term{a}{b} ")
        })
        .collect();
    let old_ends = format!("start_old {middle}end_old");
    let new_ends = format!("start_new {middle}end_new");
    let ot_e = tokenize_line(&old_ends).count();
    let nt_e = tokenize_line(&new_ends).count();
    assert!(
        ot_e * nt_e > DEFAULT_TOKEN_PRODUCT_CAP,
        "test setup must exceed cap: {ot_e} * {nt_e}"
    );
    let tape_ends = AlignmentTape::from_texts(&old_ends, &new_ends, None);
    assert_eq!(tape_ends.project_old(), old_ends);
    assert_eq!(tape_ends.project_new(), new_ends);
    assert!(
        tape_ends
            .chunks
            .iter()
            .any(|c| matches!(c, TapeChunk::Keep(s) if s.contains("termdw"))),
        "anchored gaps past cap must align unchanged middle: {:?}",
        tape_ends.chunks
    );

    // 4. Genuinely unrelated long lines exceeding cap still fall back wholesale.
    let old_unrel: String = (0..280).map(|i| format!("oldtok{i} ")).collect();
    let new_unrel: String = (0..280).map(|i| format!("newtok{i} ")).collect();
    assert!(
        tokenize_line(&old_unrel).count() * tokenize_line(&new_unrel).count()
            > DEFAULT_TOKEN_PRODUCT_CAP
    );
    let tape_unrel = AlignmentTape::from_texts(&old_unrel, &new_unrel, None);
    assert_eq!(
        tape_unrel.chunks,
        vec![TapeChunk::Strike(&old_unrel), TapeChunk::Fill(&new_unrel)],
        "unrelated long lines past cap must still fall back wholesale"
    );
}

#[test]
fn test_purge_partner_discordant_delimiters_branches() {
    let fmt_runs = |tape: &AlignmentTape<'_>| -> String {
        let mut out = String::new();
        for run in tape.to_merged_runs() {
            match run.kind {
                RunKind::Ctx => out.push_str(run.text),
                RunKind::Del | RunKind::MovedSrc => {
                    out.push_str("[-");
                    out.push_str(run.text);
                    out.push(']');
                }
                RunKind::Add | RunKind::MovedTgt => {
                    out.push_str("[+");
                    out.push_str(run.text);
                    out.push(']');
                }
            }
        }
        out
    };

    // Forward and exact reverse prefix-to-postfix rewrite.
    let fwd = AlignmentTape::from_texts(
        "yield Math.exp(args.get(0));",
        "yield args.get(0).exp();",
        None,
    );
    assert_eq!(
        fmt_runs(&fwd),
        "yield [-Math.exp(]args.get(0)[-)][+.exp()];"
    );
    let rev = AlignmentTape::from_texts(
        "yield args.get(0).exp();",
        "yield Math.exp(args.get(0));",
        None,
    );
    assert_eq!(
        fmt_runs(&rev),
        "yield [+Math.exp(]args.get(0)[-.exp()][+)];"
    );

    // Semicolon-free trailing `)` must not be resurrected by emit_gap tail recovery.
    let py_fwd =
        AlignmentTape::from_texts("return math.exp(args[0])", "return args[0].exp()", None);
    assert_eq!(fmt_runs(&py_fwd), "return [-math.exp(]args[0][-)][+.exp()]");
    let py_rev =
        AlignmentTape::from_texts("return args[0].exp()", "return math.exp(args[0])", None);
    assert_eq!(fmt_runs(&py_rev), "return [+math.exp(]args[0][-.exp()][+)]");

    // Multi-arg matched interior must NOT purge `)` into `[-)][+)]`.
    let pow = AlignmentTape::from_texts(
        "yield Math.pow(args.get(0), 2);",
        "yield args.get(0).pow(2);",
        None,
    );
    let pow_s = fmt_runs(&pow);
    assert!(
        !pow_s.contains("[-)][+)]"),
        "matched interior must keep shared closing paren: {pow_s}"
    );

    // Changed-arg pure-edit container produces balanced deletion and addition.
    let scale = AlignmentTape::from_texts("yield Math.scale(x, 10);", "yield x.scale(20);", None);
    assert_eq!(
        fmt_runs(&scale),
        "yield [-Math.scale(]x[-, 10)][+.scale(20)];"
    );

    // Unclosed multi-line bracket (`partner == None`), matched-partner rename, and
    // bracket-free line remain untouched.
    let unclosed = AlignmentTape::from_texts("foo(bar(x", "baz(bar(x", None);
    assert_eq!(fmt_runs(&unclosed), "[-foo][+baz](bar(x");
    let rename = AlignmentTape::from_texts("foo(x)", "bar(x)", None);
    assert_eq!(fmt_runs(&rename), "[-foo][+bar](x)");
    let plain = AlignmentTape::from_texts("alpha beta gamma", "alpha delta gamma", None);
    assert_eq!(fmt_runs(&plain), "alpha [-beta][+delta] gamma");

    // Evidence mode (`RescueOnly`) must NOT purge the discordant delimiter.
    let ev = AlignmentTape::from_texts_for_evidence(
        "yield Math.exp(args.get(0));",
        "yield args.get(0).exp();",
        None,
        DEFAULT_TOKEN_PRODUCT_CAP,
    );
    assert_eq!(fmt_runs(&ev), "yield [-Math.exp(]args.get(0)[+.exp(]);");

    // Long line (> 64 tokens on both sides) exercises Vec heap fallback path.
    let pad: String = (0..40).map(|i| format!("w{i} ")).collect();
    let long_old = format!("{pad}yield Math.exp(args.get(0));");
    let long_new = format!("{pad}yield args.get(0).exp();");
    assert!(tokenize_line(&long_old).count() > 64);
    assert!(tokenize_line(&long_new).count() > 64);
    let long_tape = AlignmentTape::from_texts(&long_old, &long_new, None);
    assert_eq!(
        fmt_runs(&long_tape),
        format!("{pad}yield [-Math.exp(]args.get(0)[-)][+.exp()];")
    );
}

#[test]
fn test_rehome_mispaired_delimiters_branches() {
    let fmt_runs = |tape: &AlignmentTape<'_>| -> String {
        let mut out = String::new();
        for run in tape.to_merged_runs() {
            match run.kind {
                RunKind::Ctx => out.push_str(run.text),
                RunKind::Del | RunKind::MovedSrc => {
                    out.push_str("[-");
                    out.push_str(run.text);
                    out.push(']');
                }
                RunKind::Add | RunKind::MovedTgt => {
                    out.push_str("[+");
                    out.push_str(run.text);
                    out.push(']');
                }
            }
        }
        out
    };

    // Forward closing-delimiter rehoming.
    let fwd = AlignmentTape::from_texts(
        "yield Math.ceil(args.get(0));",
        "yield Complex.real(args.get(0).re());",
        None,
    );
    assert_eq!(
        fmt_runs(&fwd),
        "yield [-Math.ceil][+Complex.real](args.get(0)[+.re()]);"
    );

    // Exact reverse closing-delimiter rehoming.
    let rev = AlignmentTape::from_texts(
        "yield Complex.real(args.get(0).re());",
        "yield Math.ceil(args.get(0));",
        None,
    );
    assert_eq!(
        fmt_runs(&rev),
        "yield [-Complex.real][+Math.ceil](args.get(0)[-.re()]);"
    );

    // Opening-delimiter rehoming (symmetric branch).
    let open = AlignmentTape::from_texts(
        "format_real(-0.0)",
        "format_complex(Complex(-0.0, -0.0))",
        None,
    );
    assert_eq!(
        fmt_runs(&open),
        "format_[-real][+complex]([+Complex(]-0.0[+, -0.0)])"
    );
    let open_rev = AlignmentTape::from_texts(
        "format_complex(Complex(-0.0, -0.0))",
        "format_real(-0.0)",
        None,
    );
    assert_eq!(
        fmt_runs(&open_rev),
        "format_[-complex][+real]([-Complex(]-0.0[-, -0.0)])"
    );

    // Evidence mode (`RescueOnly`) must NOT rehome.
    let ev = AlignmentTape::from_texts_for_evidence(
        "yield Math.ceil(args.get(0));",
        "yield Complex.real(args.get(0).re());",
        None,
        DEFAULT_TOKEN_PRODUCT_CAP,
    );
    assert_eq!(
        fmt_runs(&ev),
        "yield [-Math.ceil][+Complex.real](args.get(0[+).re(]));"
    );

    // Long line (> 64 tokens on both sides) exercises Vec heap fallback path.
    let pad: String = (0..40).map(|i| format!("w{i} ")).collect();
    let long_old = format!("{pad}yield Math.ceil(args.get(0));");
    let long_new = format!("{pad}yield Complex.real(args.get(0).re());");
    assert!(tokenize_line(&long_old).count() > 64);
    assert!(tokenize_line(&long_new).count() > 64);
    let long_tape = AlignmentTape::from_texts(&long_old, &long_new, None);
    assert_eq!(
        fmt_runs(&long_tape),
        format!("{pad}yield [-Math.ceil][+Complex.real](args.get(0)[+.re()]);")
    );

    // Bracket-free line fast-return.
    let plain = AlignmentTape::from_texts("alpha beta gamma", "alpha delta gamma", None);
    assert_eq!(fmt_runs(&plain), "alpha [-beta][+delta] gamma");
}

#[test]
fn test_lift_depth_discordant_containers_branches() {
    let fmt_runs = |tape: &AlignmentTape<'_>| -> String {
        let mut out = String::new();
        for run in tape.to_merged_runs() {
            match run.kind {
                RunKind::Ctx => out.push_str(run.text),
                RunKind::Del | RunKind::MovedSrc => {
                    out.push_str("[-");
                    out.push_str(run.text);
                    out.push(']');
                }
                RunKind::Add | RunKind::MovedTgt => {
                    out.push_str("[+");
                    out.push_str(run.text);
                    out.push(']');
                }
            }
        }
        out
    };

    // Forward lift.
    let fwd = AlignmentTape::from_texts(
        "return new NumberExpr(tok.value());",
        "return new NumberExpr(Complex.real(tok.value()));",
        None,
    );
    assert_eq!(
        fmt_runs(&fwd),
        "return new NumberExpr([+Complex.real(]tok.value()[+)]);"
    );

    // Exact reverse lift (symmetric `old` side branch).
    let rev = AlignmentTape::from_texts(
        "return new NumberExpr(Complex.real(tok.value()));",
        "return new NumberExpr(tok.value());",
        None,
    );
    assert_eq!(
        fmt_runs(&rev),
        "return new NumberExpr([-Complex.real(]tok.value()[-)]);"
    );

    // Multi-level wrapping.
    let multi = AlignmentTape::from_texts("foo(x)", "foo(a(b(x)))", None);
    assert_eq!(fmt_runs(&multi), "foo([+a(b(]x[+))])");

    // Sibling edits inside the wrapper.
    let sib_r = AlignmentTape::from_texts("foo(x)", "foo(bar(x) + 1)", None);
    assert_eq!(fmt_runs(&sib_r), "foo([+bar(]x[+) + 1])");
    let sib_l = AlignmentTape::from_texts("foo(x)", "foo(1 + bar(x))", None);
    assert_eq!(fmt_runs(&sib_l), "foo([+1 + bar(]x[+)])");

    // Zero-gap-increase guard blocks non-flush outer wrapper (when inner
    // `(tok.value())` is matched as a balanced pair, `foo` before `foo(`
    // prevents splitting the insertion gap).
    let non_flush = AlignmentTape::from_texts(
        "let x = (tok.value());",
        "let x = foo((tok.value()));",
        None,
    );
    assert_eq!(fmt_runs(&non_flush), "let x = [+foo(](tok.value())[+)];");

    // Monotonicity guard blocks outer wrapper around matched callee.
    let mono = AlignmentTape::from_texts("let x = a(b(c));", "let x = d(a(b(c)));", None);
    assert_eq!(fmt_runs(&mono), "let x = [+d(]a(b(c))[+)];");

    // Evidence mode (`RescueOnly`) must NOT lift.
    let ev = AlignmentTape::from_texts_for_evidence(
        "return new NumberExpr(tok.value());",
        "return new NumberExpr(Complex.real(tok.value()));",
        None,
        DEFAULT_TOKEN_PRODUCT_CAP,
    );
    assert_eq!(
        fmt_runs(&ev),
        "return new NumberExpr[+(Complex.real](tok.value())[+)];"
    );

    // Long line (> 64 tokens on both sides) exercises Vec heap fallback path.
    let pad: String = (0..40).map(|i| format!("w{i} ")).collect();
    let long_old = format!("{pad}return new NumberExpr(tok.value());");
    let long_new = format!("{pad}return new NumberExpr(Complex.real(tok.value()));");
    assert!(tokenize_line(&long_old).count() > 64);
    assert!(tokenize_line(&long_new).count() > 64);
    let long_tape = AlignmentTape::from_texts(&long_old, &long_new, None);
    assert_eq!(
        fmt_runs(&long_tape),
        format!("{pad}return new NumberExpr([+Complex.real(]tok.value()[+)]);")
    );
}
