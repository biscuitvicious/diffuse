//! Ports of the collapse tests from test/review.test.ts: the similarity
//! pairing + the declaration section-stop, the `None` ↔ `Some(result)`
//! brace stop, the reflow pairing, the reverse stretch.

use std::time::Instant;

use super::*;
use crate::{
    collapse::collapse_hunk_rows,
    merge::{RunKind, merged_runs},
    moves::mark_moves,
    parse::{AddLine, CtxLine, DelLine, DiffFile, FileStatus, GroupId, Hunk, Row, RowKind},
};
use diffuse_syntax::registry::lang_profile;

fn row(kind: RowKind, text: &str, new_line: Option<u32>, old_line: Option<u32>) -> Row {
    match kind {
        RowKind::Del => {
            let num = old_line.expect("Del row requires old_line in test helper");
            Row::del(DelLine::new(num, text))
        }
        RowKind::Add => {
            let num = new_line.expect("Add row requires new_line in test helper");
            Row::add(AddLine::new(num, text))
        }
        RowKind::Mod => {
            let old_num = old_line.expect("Mod row requires old_line in test helper");
            let new_num = new_line.expect("Mod row requires new_line in test helper");
            Row::mod_row(DelLine::new(old_num, text), AddLine::new(new_num, text))
        }
        RowKind::Ctx => {
            let old_num = old_line.expect("Ctx row requires old_line in test helper");
            let new_num = new_line.expect("Ctx row requires new_line in test helper");
            Row::ctx(CtxLine::new(old_num, new_num, text))
        }
        RowKind::Mov => {
            if let Some(old) = old_line {
                Row::mov_src(DelLine::new(old, text))
            } else {
                let new_num =
                    new_line.expect("Mov row requires new_line when not old_line in test helper");
                Row::mov_tgt(AddLine::new(new_num, text))
            }
        }
        RowKind::File | RowKind::Sep => Row::Sep(text.to_string()),
    }
}

fn moved_row(kind: RowKind, text: &str, new_line: Option<u32>, old_line: Option<u32>) -> Row {
    match kind {
        RowKind::Del => Row::mov_src(DelLine::new(
            old_line.expect("old_line required in test helper"),
            text,
        )),
        _ => Row::mov_tgt(AddLine::new(
            new_line.expect("new_line required in test helper"),
            text,
        )),
    }
}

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

fn file(hunks: Vec<Hunk>) -> DiffFile {
    DiffFile {
        path: "f.rs".into(),
        old_path: None,
        old_mode: None,
        new_mode: None,
        status: FileStatus::Modified,
        is_binary: false,
        has_file_headers: false,
        old_bytes: None,
        new_bytes: None,
        new_line_count: 20,
        old_line_count: 20,
        new_content: Vec::new(),
        old_content: Vec::new(),
        hunks,
        raw_hunks: Vec::new(),
        no_content: false,
    }
}

// The similarity pairing + declaration section-stop: the old lookup must
// pair with the NEW lookup (not the FIFO-next doc comment), the additions
// render BEFORE the mod, and comment blocks are their own sections.
#[test]
fn similarity_pairing_and_section_stop() {
    let h = hunk(vec![
        row(
            RowKind::Del,
            "    pub fn lookup(&self, key: &CacheKey) -> Option<ResolutionResult> {",
            None,
            Some(133),
        ),
        row(
            RowKind::Add,
            "    /// Current epoch. A resolution must snapshot this *before* its first",
            Some(134),
            None,
        ),
        row(
            RowKind::Add,
            "    /// lookup and pass it to both `lookup` and `insert`.",
            Some(135),
            None,
        ),
        row(
            RowKind::Add,
            "    pub fn epoch(&self) -> u64 {",
            Some(136),
            None,
        ),
        row(
            RowKind::Add,
            "        self.epoch.load(Ordering::Relaxed)",
            Some(137),
            None,
        ),
        row(RowKind::Add, "    }", Some(138), None),
        row(RowKind::Add, "", Some(139), None),
        row(
            RowKind::Add,
            "    pub fn lookup(&self, key: &CacheKey, epoch: u64) -> Option<ResolutionResult> {",
            Some(140),
            None,
        ),
    ]);
    let c = collapse_hunk_rows(&h, None, None, None);
    let mod_idx = c
        .iter()
        .position(|r| r.kind() == RowKind::Mod)
        .expect("lookup pairs with lookup");
    assert!(
        c[mod_idx].text().contains("epoch: u64"),
        "the mod's add is the new lookup"
    );
    assert!(
        c[0].kind() == RowKind::Add && c[0].new_line() == Some(134),
        "adds lead the block"
    );
    assert!(mod_idx > 0, "mod sits after its preceding additions");
    assert!(
        c.iter()
            .any(|r| r.kind() == RowKind::Add && r.text().contains("pub fn epoch")),
        "the epoch method is its own section"
    );
    assert_eq!(
        c.iter()
            .filter(|r| r.kind() == RowKind::Add && r.text().contains("///"))
            .count(),
        2,
        "the doc comment lines are separate adds"
    );
}

// A preceding `}` is not a sound return-slot signal: it can also close a
// block inside a continued expression. The del `None` therefore pairs by
// content with the mid-block `return None;`, and `Some(result)` after the
// brace remains an add.
#[test]
fn brace_close_tail_does_not_claim_slot() {
    let mut old_content: Vec<&str> = vec![""; 130];
    old_content[113] = "    }"; // the fn's closing brace after the del
    let mut new_content: Vec<&str> = vec![""; 320];
    new_content[155] = "    }"; // the fn's closing brace after Some(result)
    new_content[299] = "        None"; // a verbatim None elsewhere
    let h = hunk(vec![
        row(
            RowKind::Del,
            "        self.cache.borrow_mut().pop(key);",
            None,
            Some(111),
        ),
        row(
            RowKind::Del,
            "        self.results.borrow_mut().pop(key);",
            None,
            Some(112),
        ),
        row(RowKind::Del, "        None", None, Some(113)),
        row(
            RowKind::Add,
            "        let (entry_epoch, result) = self.results.borrow_mut().get(key)?.clone();",
            Some(147),
            None,
        ),
        row(
            RowKind::Add,
            "        if entry_epoch != epoch {",
            Some(148),
            None,
        ),
        row(RowKind::Add, "            return None;", Some(153), None),
        row(RowKind::Add, "        }", Some(154), None),
        row(RowKind::Add, "        Some(result)", Some(155), None),
    ]);
    let profile = lang_profile("rs");
    let c = collapse_hunk_rows(&h, Some(&old_content), Some(&new_content), profile);
    let none_mod = c
        .iter()
        .find(|r| r.kind() == RowKind::Mod && r.old_text() == Some("        None"))
        .expect("the None mod");
    assert_eq!(
        none_mod.new_line(),
        Some(153),
        "content pairs None with the verbatim `return None;`"
    );
    assert!(
        c.iter()
            .any(|r| r.kind() == RowKind::Add && r.new_line() == Some(155)),
        "`Some(result)` after the brace stays an add"
    );
}

// In indentation-based languages like Python, the block close is defined by a
// dedent boundary. Tail statements right before the dedent pair appropriately.
#[test]
fn python_block_tail_dedent_none_some_result() {
    let mut old_content: Vec<&str> = vec![""; 130];
    old_content[113] = "def next_fn():"; // dedent boundary after return None
    let mut new_content: Vec<&str> = vec![""; 320];
    new_content[155] = "def next_fn():"; // dedent boundary after return result
    new_content[299] = "        return None"; // a verbatim return None elsewhere
    let h = hunk(vec![
        row(RowKind::Del, "    self.cache.pop(key)", None, Some(111)),
        row(RowKind::Del, "    self.results.pop(key)", None, Some(112)),
        row(RowKind::Del, "    return None", None, Some(113)),
        row(
            RowKind::Add,
            "    result = self.results.get(key)",
            Some(147),
            None,
        ),
        row(RowKind::Add, "    if not result:", Some(148), None),
        row(RowKind::Add, "        return None", Some(153), None),
        row(RowKind::Add, "    return result", Some(155), None),
    ]);
    let py = lang_profile("py");
    let c = collapse_hunk_rows(&h, Some(&old_content), Some(&new_content), py);
    let none_mod = c
        .iter()
        .find(|r| r.kind() == RowKind::Mod && r.old_text() == Some("    return None"))
        .expect("the None mod in python");
    assert_eq!(
        none_mod.new_line(),
        Some(153),
        "the python dedent pairs return None with verbatim return None"
    );
}

// The reflow pairing: the first del carries the change, the reflows drop —
// the `resolved_layers` / `.iter()` / `.any(…)` one-liner fold.
#[test]
fn reflow_pairing_first_del() {
    let h = hunk(vec![
        row(
            RowKind::Del,
            "        self.resolved_layers",
            None,
            Some(756),
        ),
        row(RowKind::Del, "            .iter()", None, Some(757)),
        row(
            RowKind::Del,
            "            .any(|l| l.path().join(sub_path).is_dir())",
            None,
            Some(758),
        ),
        row(
            RowKind::Add,
            "        self.layers.iter().any(|l| l.path().join(sub_path).is_dir())",
            Some(912),
            None,
        ),
    ]);
    let c = collapse_hunk_rows(&h, None, None, None);
    assert_eq!(c.len(), 3, "1 mod + 2 dels");
    // The path pairs the one-liner with the line whose text it carries (the
    // `.any(…)` tail); the head and `.iter()` stay plain deletions.
    assert_eq!(c[0].kind(), RowKind::Del);
    assert_eq!(c[0].old_line(), Some(756));
    assert_eq!(c[1].kind(), RowKind::Del);
    assert_eq!(c[1].old_line(), Some(757));
    let m = &c[2];
    assert_eq!(m.kind(), RowKind::Mod);
    assert_eq!(m.old_line(), Some(758));
    assert_eq!(m.new_line(), Some(912));
    assert!(
        !crate::merge::merged_runs(m).is_empty(),
        "the modification must carry word-diff runs"
    );

    // The same shape with the `let up` receiver: the reflowed tail is the
    // correspondence and the two receiver lines remain deletions.
    let h2 = hunk(vec![
        row(
            RowKind::Del,
            "        let up = self.resolved_layers[ro_match + 1..]",
            None,
            Some(745),
        ),
        row(RowKind::Del, "            .iter()", None, Some(746)),
        row(
            RowKind::Del,
            "            .find(|l| l.is_upper())?;",
            None,
            Some(747),
        ),
        row(
            RowKind::Add,
            "        let up = self.layers[ro_match + 1..].iter().find(|l| l.is_upper())?;",
            Some(903),
            None,
        ),
    ]);
    let c2 = collapse_hunk_rows(&h2, None, None, None);
    assert_eq!(c2.len(), 3, "1 mod + 2 dels");
    let m2 = c2
        .iter()
        .find(|r| r.kind() == RowKind::Mod)
        .expect("the reflowed correspondence");
    // The head `let up = self.resolved_layers[…]` is a prefix of the merged
    // line, so the path pairs it rather than the deeper `.find(…)` tail.
    assert_eq!(m2.old_line(), Some(745));
    assert_eq!(m2.new_line(), Some(903));
    let runs2 = crate::merge::merged_runs(m2);
    assert_eq!(
        crate::merge::project_reverse(&runs2),
        m2.old_text().unwrap()
    );
    assert_eq!(crate::merge::project_forward(&runs2), m2.text());
}

#[test]
fn test_moved_line_duplicate_in_added_block_stays_add() {
    let mut f = file(vec![hunk(vec![
        row(
            RowKind::Del,
            "        self.cache.borrow_mut().pop(key);",
            None,
            Some(111),
        ),
        row(
            RowKind::Del,
            "        self.results.borrow_mut().pop(key);",
            None,
            Some(112),
        ),
        row(
            RowKind::Add,
            "            self.cache.borrow_mut().pop(key);",
            Some(143),
            None,
        ),
        row(
            RowKind::Add,
            "            self.results.borrow_mut().pop(key);",
            Some(144),
            None,
        ),
        row(
            RowKind::Add,
            "        if entry_epoch != epoch {",
            Some(148),
            None,
        ),
        row(
            RowKind::Add,
            "            self.cache.borrow_mut().pop(key);",
            Some(151),
            None,
        ),
        row(
            RowKind::Add,
            "            self.results.borrow_mut().pop(key);",
            Some(152),
            None,
        ),
        row(RowKind::Add, "        }", Some(154), None),
    ])]);
    mark_moves(&mut f);
    let c = collapse_hunk_rows(&f.hunks[0], None, None, None);
    // Duplicate lines leave the alignment free to choose which occurrence a
    // deletion corresponds to. The path aligns the trailing duplicates, so
    // the earlier additions stay additions and the modifications land on
    // 151/152.
    let kind_at = |new: u32| {
        c.iter()
            .find(|r| r.new_line() == Some(new))
            .map(|r| r.kind())
    };
    assert_eq!(kind_at(143), Some(RowKind::Add));
    assert_eq!(kind_at(144), Some(RowKind::Add));
    assert_eq!(kind_at(148), Some(RowKind::Add));
    let r151 = c
        .iter()
        .find(|r| r.new_line() == Some(151))
        .expect("line 151 exists");
    assert_eq!(r151.kind(), RowKind::Mod);
    assert_eq!(r151.old_line(), Some(111));
    let r152 = c
        .iter()
        .find(|r| r.new_line() == Some(152))
        .expect("line 152 exists");
    assert_eq!(r152.kind(), RowKind::Mod);
    assert_eq!(r152.old_line(), Some(112));
}

#[test]
fn test_fn_signature_pairs_with_same_fn_name() {
    let old_content: Vec<&str> = vec![
        "    pub fn lookup(&self, key: &CacheKey) -> Option<ResolutionResult> {",
        "        None",
        "    }",
    ];
    let new_content: Vec<&str> = vec![
        "    pub fn epoch(&self) -> u64 {",
        "        0",
        "    }",
        "",
        "    pub fn lookup(&self, key: &CacheKey, epoch: u64) -> Option<ResolutionResult> {",
        "        None",
        "    }",
    ];
    let h = hunk(vec![
        row(
            RowKind::Del,
            "    pub fn lookup(&self, key: &CacheKey) -> Option<ResolutionResult> {",
            None,
            Some(1),
        ),
        row(
            RowKind::Add,
            "    pub fn epoch(&self) -> u64 {",
            Some(1),
            None,
        ),
        row(RowKind::Add, "        0", Some(2), None),
        row(RowKind::Add, "    }", Some(3), None),
        row(RowKind::Add, "", Some(4), None),
        row(
            RowKind::Add,
            "    pub fn lookup(&self, key: &CacheKey, epoch: u64) -> Option<ResolutionResult> {",
            Some(5),
            None,
        ),
    ]);
    let c = collapse_hunk_rows(&h, Some(&old_content), Some(&new_content), None);
    let mod_row = c
        .iter()
        .find(|r| r.kind() == RowKind::Mod)
        .expect("mod row");
    assert_eq!(
        mod_row.new_line(),
        Some(5),
        "old lookup pairs with new lookup signature, not epoch"
    );
    let epoch_row = c
        .iter()
        .find(|r| r.new_line() == Some(1))
        .expect("epoch row");
    assert_eq!(epoch_row.kind(), RowKind::Add, "epoch is an added fn");
}

#[test]
fn markdown_table_1_to_1_pairing() {
    let h = hunk(vec![
        row(
            RowKind::Del,
            "| `hunkPath`, `unquoteGitPath`, `parseDiff` (579) | diff → hunks/rows, the fixture shape |",
            None,
            Some(40),
        ),
        row(
            RowKind::Del,
            "| `addCount` (237), `delCount` (261) | hunk new/old side extents |",
            None,
            Some(41),
        ),
        row(
            RowKind::Del,
            "| `tokenizeLine` (906), `lcsPairs` (927), `spansFrom` (988), `wordSpans` (1011) | the word-level LCS |",
            None,
            Some(42),
        ),
        row(
            RowKind::Del,
            "| `lineSimilarity` (1230), `lineSimilarityParts` (1239) | pairing scores |",
            None,
            Some(43),
        ),
        row(
            RowKind::Del,
            "| `markMoves` (1150) | exact-content relocation + the block-move rule |",
            None,
            Some(44),
        ),
        row(
            RowKind::Del,
            "| `collapseHunkRows` (1303) | pairing, stretch, reverse-stretch, reflow, the ordered walk — **the big one** |",
            None,
            Some(45),
        ),
        row(
            RowKind::Add,
            "| `hunkPath`, `unquoteGitPath`, `parseDiff` | diff → hunks/rows, the fixture shape |",
            Some(41),
            None,
        ),
        row(
            RowKind::Add,
            "| `addCount`/`delCount` | hunk new/old side extents |",
            Some(42),
            None,
        ),
        row(
            RowKind::Add,
            "| `tokenizeLine`, `lcsPairs`, `spansFrom`, `wordSpans` | the word-level LCS |",
            Some(43),
            None,
        ),
        row(
            RowKind::Add,
            "| `lineSimilarity`, `lineSimilarityParts` | pairing scores |",
            Some(44),
            None,
        ),
        row(
            RowKind::Add,
            "| `markMoves` | exact-content relocation + the block-move rule |",
            Some(45),
            None,
        ),
        row(
            RowKind::Add,
            "| `collapseHunkRows` | pairing, stretch, reverse-stretch, reflow, the ordered walk — **the big one** |",
            Some(46),
            None,
        ),
    ]);
    let c = collapse_hunk_rows(&h, None, None, None);
    assert_eq!(
        c.iter().filter(|r| r.kind() == RowKind::Mod).count(),
        6,
        "all 6 rows pair 1-to-1 as mod rows"
    );
}

// The stretch-window scan is LAZY: the eager build materialized every
// sub-window of every consecutive-add run (n³/6 elements — a diff with a
// huge whole-file add OOMs both engines before the pairing ran). The scan
// is generated on demand and bounded by the 4× content rule, so a 5000-line
// add with no dels costs nothing.
#[test]
fn whole_file_add_no_oom() {
    let adds: Vec<Row> = (1..=5000)
        .map(|i| {
            row(
                RowKind::Add,
                &format!("let value_{i} = fn_{i}(param_{i}); // filler {i}"),
                Some(i),
                None,
            )
        })
        .collect();
    let h = hunk(adds);
    let t = Instant::now();
    let c = collapse_hunk_rows(&h, None, None, None);
    assert_eq!(c.len(), 5000, "all adds survive unpaired");
    assert!(
        t.elapsed().as_secs() < 10,
        "no eager window blowup (took {:?})",
        t.elapsed()
    );
}

#[test]
fn single_del_pairs_1_to_1_with_best_matching_add() {
    let h = hunk(vec![
        row(RowKind::Del, "if k < floor {", None, Some(10)),
        row(
            RowKind::Add,
            "let mut floor = self.floors.last();",
            Some(20),
            None,
        ),
        row(RowKind::Add, "if let Some(floor) = floor {", Some(21), None),
        row(RowKind::Add, "&& k > floor", Some(22), None),
        row(RowKind::Add, "{", Some(23), None),
    ]);
    let c = collapse_hunk_rows(&h, None, None, lang_profile("rs"));
    let m = c
        .iter()
        .find(|r| r.old_line() == Some(10))
        .expect("the mod row");
    assert_eq!(m.kind(), RowKind::Mod);
    assert_eq!(m.new_line(), Some(21));
    assert_eq!(
        m.text(),
        "if let Some(floor) = floor {",
        "statement head if pairs with if let Some"
    );
}

#[test]
fn test_multiline_expansion_subword_distribution() {
    let h = hunk(vec![
        row(
            RowKind::Del,
            "                if k < floor {",
            None,
            Some(1040),
        ),
        row(
            RowKind::Add,
            "                if let Some(floor) = floor",
            Some(1082),
            None,
        ),
        row(
            RowKind::Add,
            "                    && k > floor",
            Some(1083),
            None,
        ),
        row(RowKind::Add, "                {", Some(1084), None),
    ]);
    let c = collapse_hunk_rows(&h, None, None, lang_profile("rs"));
    assert_eq!(c.len(), 3);
    assert_eq!(c[0].kind(), RowKind::Mod);
    assert_eq!(c[0].new_line(), Some(1082));
    assert_eq!(c[0].text(), "                if let Some(floor) = floor");

    assert_eq!(c[1].kind(), RowKind::Add);
    assert_eq!(c[1].new_line(), Some(1083));
    assert_eq!(c[1].text(), "                    && k > floor");

    assert_eq!(c[2].kind(), RowKind::Add);
    assert_eq!(c[2].new_line(), Some(1084));
}

// Kept-del placement: a genuinely removed line renders right after the mod
// whose old position preceded it, never interrupting the adds.
#[test]
fn kept_del_follows_head_mod() {
    let h2 = hunk(vec![
        row(
            RowKind::Del,
            "        if fingerprint.is_valid() {",
            None,
            Some(108),
        ),
        row(
            RowKind::Del,
            "            return self.results.borrow_mut().get(key).cloned();",
            None,
            Some(109),
        ),
        row(
            RowKind::Add,
            "        if !fingerprint.is_valid() {",
            Some(142),
            None,
        ),
        moved_row(
            RowKind::Add,
            "            self.cache.borrow_mut().pop(key);",
            Some(143),
            None,
        ),
        moved_row(
            RowKind::Add,
            "            self.results.borrow_mut().pop(key);",
            Some(144),
            None,
        ),
        row(RowKind::Add, "            return None;", Some(145), None),
    ]);
    let c = collapse_hunk_rows(&h2, None, None, lang_profile("rs"));
    assert_eq!(c[0].kind(), RowKind::Mod, "mod leads");
    assert_eq!(c[0].new_line(), Some(142));
    assert_eq!(c[1].kind(), RowKind::Del, "kept del follows its head mod");
    assert_eq!(c[1].old_line(), Some(109));
    assert_eq!(c[2].kind(), RowKind::Mov, "then the moves");
    assert_eq!(c[2].new_line(), Some(143));
    assert!(c[2].is_moved());
    assert_eq!(c[3].kind(), RowKind::Mov, "then the moves");
    assert_eq!(c[3].new_line(), Some(144));
    assert!(c[3].is_moved());
    assert_eq!(c[4].kind(), RowKind::Add, "then pure add");
    assert_eq!(c[4].new_line(), Some(145));
}

// Multi-line deletion into a 1-to-1 mod row: the first line pairs into a
// single-line mod row, verbatim reflows drop, and the remaining deleted lines
// render as separate `-` lines (no internal newlines / multi-line folded rows).
#[test]
fn multiline_del_mount_pairs_1_to_1_with_two_del_rows() {
    let h = hunk(vec![
        row(RowKind::Del, "        self.mount_stack", None, Some(1019)),
        row(RowKind::Del, "            .filesystems", None, Some(1020)),
        row(RowKind::Del, "            .iter()", None, Some(1021)),
        row(
            RowKind::Del,
            "            .rfind(|fs| guest_path.starts_with(fs.mount_point()))",
            None,
            Some(1022),
        ),
        row(
            RowKind::Del,
            "            .map(|fs| fs.as_ref() as &dyn Filesystem)",
            None,
            Some(1023),
        ),
        row(
            RowKind::Add,
            "        self.mount_stack.get(guest_path)",
            Some(1060),
            None,
        ),
        row(RowKind::Add, "    }", Some(1061), None),
    ]);
    let mut old_content: Vec<&str> = vec![""; 1030];
    old_content[1023] = "    }";
    let mut new_content: Vec<&str> = vec![""; 20];
    new_content[8] = "    pub fn get(&self, guest_path: &Path) -> Option<&dyn Filesystem> {";
    new_content[9] = "        self.filesystems";
    new_content[10] = "            .iter()";
    new_content[11] = "            .rfind(|fs| guest_path.starts_with(fs.mount_point()))";
    new_content[12] = "            .map(|fs| fs.as_ref() as &dyn Filesystem)";
    new_content[13] = "    }";
    let c = collapse_hunk_rows(&h, Some(&old_content), Some(&new_content), None);
    let rmod = c
        .iter()
        .find(|r| r.kind() == RowKind::Mod)
        .expect("the 1-to-1 mod row");
    assert_eq!(
        rmod.old_text(),
        Some("        self.mount_stack"),
        "the mod row's old_text is strictly single-line"
    );
    assert_eq!(rmod.new_line(), Some(1060));
    assert_eq!(
        c.iter().filter(|r| r.kind() == RowKind::Del).count(),
        4,
        "the 4 remaining deleted lines render as separate `-` lines"
    );
}

#[test]
fn no_similarity_pairing_across_different_functions() {
    let h = hunk(vec![
        row(
            RowKind::Del,
            "            .find(|l| l.is_upper())?;",
            None,
            Some(747),
        ),
        row(
            RowKind::Add,
            "        self.layers.iter().any(|l| l.path().join(sub_path).is_dir())",
            Some(912),
            None,
        ),
    ]);
    let mut old_content: Vec<&str> = vec![""; 800];
    let mut new_content: Vec<&str> = vec![""; 1000];
    old_content[739] = "fn resolve_layer_stack() {";
    old_content[746] = "            .find(|l| l.is_upper())?;";
    old_content[770] = "fn dir_exists_at(&self, sub_path: &Path) -> bool {";
    new_content[739] = "fn resolve_layer_stack() {";
    new_content[899] = "fn dir_exists_at(&self, sub_path: &Path) -> bool {";
    new_content[911] = "        self.layers.iter().any(|l| l.path().join(sub_path).is_dir())";

    let collapsed = collapse_hunk_rows(&h, Some(&old_content), Some(&new_content), None);
    let has_mod = collapsed.iter().any(|r| r.kind() == RowKind::Mod);
    assert!(
        !has_mod,
        "del in resolve_layer_stack must NOT pair as a Mod row with add in dir_exists_at"
    );
}

#[test]
fn struct_and_fn_visibility_change_pairs_across_doc_comments() {
    let h = hunk(vec![
        row(RowKind::Add, "/// new doc comment line", Some(575), None),
        row(
            RowKind::Del,
            "pub(super) struct ResolvedOverlayLayer {",
            None,
            Some(496),
        ),
        row(
            RowKind::Add,
            "pub struct ResolvedOverlayLayer {",
            Some(584),
            None,
        ),
    ]);
    let collapsed = collapse_hunk_rows(&h, None, None, None);
    let mod_row = collapsed.iter().find(|r| r.kind() == RowKind::Mod);
    assert!(
        mod_row.is_some(),
        "pub(super) struct and pub struct must pair into a Mod row across doc comment adds"
    );
    assert_eq!(mod_row.unwrap().old_line(), Some(496));
    assert_eq!(mod_row.unwrap().new_line(), Some(584));
}

#[test]
fn refactored_fn_renamed_lines_pair_as_mod() {
    let h = hunk(vec![
        row(
            RowKind::Del,
            "                    resolved_layers: unresolved,",
            None,
            Some(254),
        ),
        row(
            RowKind::Add,
            "                    layers: unresolved,",
            Some(302),
            None,
        ),
    ]);
    let mut old_content = vec![""; 300];
    let mut new_content = vec![""; 350];
    old_content[200] = "fn to_os_string(&self) {";
    new_content[280] = "fn into_filesystem(self) {";

    let collapsed = collapse_hunk_rows(&h, Some(&old_content), Some(&new_content), None);
    let mod_row = collapsed.iter().find(|r| r.kind() == RowKind::Mod);
    assert!(
        mod_row.is_some(),
        "lines inside a renamed method must pair as a Mod row when old fn name does not exist in new content"
    );
    assert_eq!(mod_row.unwrap().old_line(), Some(254));
    assert_eq!(mod_row.unwrap().new_line(), Some(302));
}

#[test]
fn comment_block_reflow_subword_pairing() {
    let h = hunk(vec![
        row(
            RowKind::Del,
            "            // Walk the non-top-upper layers top → bottom, honoring each",
            None,
            Some(1078),
        ),
        row(
            RowKind::Del,
            "            // layer's markers — a frozen (snapshotted) upper carries whiteouts and opaque dirs",
            None,
            Some(1079),
        ),
        row(
            RowKind::Del,
            "            // that must mask everything below them.",
            None,
            Some(1080),
        ),
        row(
            RowKind::Add,
            "            // Walk the non-top-upper lowers top → bottom, honoring each layer's markers —",
            Some(1078),
            None,
        ),
        row(
            RowKind::Add,
            "            // a frozen (snapshotted) layer carries",
            Some(1079),
            None,
        ),
        row(
            RowKind::Add,
            "            // whiteouts and opaque dirs that must mask everything below it.",
            Some(1080),
            None,
        ),
    ]);

    let _collapsed = collapse_hunk_rows(&h, None, None, None);
}

#[test]
fn test_resolved_layers_subword_collapse() {
    let h = hunk(vec![
        row(
            RowKind::Del,
            "        self.resolved_layers = resolved;",
            None,
            Some(612),
        ),
        row(
            RowKind::Add,
            "        self.layers = resolved;",
            Some(770),
            None,
        ),
    ]);
    let collapsed = collapse_hunk_rows(&h, None, None, None);
    assert_eq!(collapsed.len(), 1, "Should collapse to 1 Mod row");
    assert_eq!(collapsed[0].kind(), RowKind::Mod);
}

#[test]
fn test_closing_brace_released_from_add_block() {
    let h = hunk(vec![
        row(RowKind::Del, "        self.mount_stack", None, Some(1020)),
        row(RowKind::Del, "            .filesystems", None, Some(1021)),
        row(RowKind::Del, "            .iter()", None, Some(1022)),
        row(
            RowKind::Del,
            "            .rfind(|fs| guest_path.starts_with(fs.mount_point()))",
            None,
            Some(1023),
        ),
        row(
            RowKind::Del,
            "            .map(|fs| fs.as_ref() as &dyn Filesystem)",
            None,
            Some(1024),
        ),
        row(
            RowKind::Add,
            "        self.mount_stack.get(guest_path)",
            Some(1060),
            None,
        ),
        row(RowKind::Add, "    }", Some(1061), None),
        row(RowKind::Add, "", Some(1062), None),
        row(
            RowKind::Add,
            "    /// Mutable variant of [`Self::find_mount`] — for live mode changes",
            Some(1063),
            None,
        ),
        row(
            RowKind::Add,
            "    pub fn find_mount_mut(&mut self, guest_path: &Path) -> Option<&mut dyn Filesystem> {",
            Some(1064),
            None,
        ),
        row(
            RowKind::Add,
            "        self.mount_stack.get_mut(guest_path)",
            Some(1065),
            None,
        ),
        row(RowKind::Ctx, "    }", Some(1066), Some(1025)),
        row(RowKind::Ctx, "", Some(1067), Some(1026)),
    ]);

    let mut new_content: Vec<&str> = vec![""; 1100];
    new_content[1059] = "        self.mount_stack.get(guest_path)";
    new_content[1060] = "    }";
    new_content[1061] = "";
    new_content[1062] = "    /// Mutable variant of [`Self::find_mount`] — for live mode changes";
    new_content[1063] =
        "    pub fn find_mount_mut(&mut self, guest_path: &Path) -> Option<&mut dyn Filesystem> {";
    new_content[1064] = "        self.mount_stack.get_mut(guest_path)";
    new_content[1065] = "    }";
    new_content[1066] = "";

    let rs = lang_profile("rs");
    let collapsed = collapse_hunk_rows(&h, None, Some(&new_content), rs);
    // The mod leads; the reflowed del chain follows; the released `}` and blank
    // read as context, and the absorbed trailing `}` and blank read as adds.
    assert_eq!(collapsed[0].kind(), RowKind::Mod);
    assert_eq!(collapsed[0].new_line(), Some(1060));
    assert_eq!(collapsed[1].kind(), RowKind::Del);
    assert_eq!(
        collapsed[5].kind(),
        RowKind::Ctx,
        "released brace is context"
    );
    assert_eq!(collapsed[5].new_line(), Some(1061));
    assert_eq!(
        collapsed[6].kind(),
        RowKind::Ctx,
        "released blank is context"
    );
    assert_eq!(collapsed[6].new_line(), Some(1062));
    assert_eq!(collapsed[7].kind(), RowKind::Add);
    assert_eq!(collapsed[7].new_line(), Some(1063));
    assert_eq!(collapsed[10].kind(), RowKind::Add, "absorbed brace is add");
    assert_eq!(collapsed[10].new_line(), Some(1066));
    assert_eq!(collapsed[11].new_line(), Some(1067));
}

#[test]
fn test_hunk_stable_pairing_prevents_cross_block_mispairing() {
    let h = hunk(vec![
        // Function alpha
        row(RowKind::Del, "pub fn alpha() -> u32 {", None, Some(10)),
        row(RowKind::Del, "    let val = 42;", None, Some(11)),
        row(RowKind::Del, "    val", None, Some(12)),
        row(RowKind::Del, "}", None, Some(13)),
        // Function beta
        row(RowKind::Del, "pub fn beta() -> u32 {", None, Some(20)),
        row(RowKind::Del, "    let val = 99;", None, Some(21)),
        row(RowKind::Del, "    val", None, Some(22)),
        row(RowKind::Del, "}", None, Some(23)),
        // New adds
        row(RowKind::Add, "pub fn alpha() -> u64 {", Some(10), None),
        row(RowKind::Add, "    let val = 4200;", Some(11), None),
        row(RowKind::Add, "    val", Some(12), None),
        row(RowKind::Add, "}", Some(13), None),
        row(RowKind::Add, "pub fn beta() -> u64 {", Some(20), None),
        row(RowKind::Add, "    let val = 9900;", Some(21), None),
        row(RowKind::Add, "    val", Some(22), None),
        row(RowKind::Add, "}", Some(23), None),
    ]);

    let rs = lang_profile("rs");
    let collapsed = collapse_hunk_rows(&h, None, None, rs);
    let alpha_head = collapsed
        .iter()
        .find(|r| r.text().contains("pub fn alpha()"))
        .expect("alpha head");
    assert_eq!(alpha_head.kind(), RowKind::Mod);
    assert_eq!(alpha_head.new_line(), Some(10));

    let beta_head = collapsed
        .iter()
        .find(|r| r.text().contains("pub fn beta()"))
        .expect("beta head");
    assert_eq!(beta_head.kind(), RowKind::Mod);
    assert_eq!(beta_head.new_line(), Some(20));

    // let val = 42 (old 11) must pair with let val = 4200 (new 11)
    let val_4200 = collapsed
        .iter()
        .find(|r| r.text().contains("let val = 4200"))
        .expect("val 4200");
    assert_eq!(val_4200.kind(), RowKind::Mod);
    assert_eq!(val_4200.old_line(), Some(11));

    // let val = 99 (old 21) must pair with let val = 9900 (new 21)
    let val_9900 = collapsed
        .iter()
        .find(|r| r.text().contains("let val = 9900"))
        .expect("val 9900");
    assert_eq!(val_9900.kind(), RowKind::Mod);
    assert_eq!(val_9900.old_line(), Some(21));
}

#[test]
fn test_unpaired_del_settles_after_intermediate_context() {
    let h = hunk(vec![
        row(
            RowKind::Ctx,
            "        let prefix = true;",
            Some(300),
            Some(200),
        ),
        row(
            RowKind::Ctx,
            "        let stats = self.stats();",
            Some(301),
            Some(201),
        ),
        row(
            RowKind::Del,
            "        dropped_legacy_cleanup();",
            None,
            Some(202),
        ),
        row(RowKind::Add, "        let alpha = 100;", Some(302), None),
        row(RowKind::Add, "        let beta = 200;", Some(303), None),
    ]);

    let collapsed = collapse_hunk_rows(&h, None, None, None);

    // Row 0: let prefix Ctx at line 300
    assert_eq!(collapsed[0].kind(), RowKind::Ctx);
    assert_eq!(collapsed[0].new_line(), Some(300));

    // Row 1: let stats Ctx at line 301
    assert_eq!(collapsed[1].kind(), RowKind::Ctx);
    assert_eq!(collapsed[1].new_line(), Some(301));

    // Row 2: dropped_legacy_cleanup Del at old line 202 (must sit AFTER let
    // stats Ctx, NOT at top of hunk)
    assert_eq!(collapsed[2].kind(), RowKind::Del);
    assert_eq!(collapsed[2].old_line(), Some(202));

    // Row 3: let alpha Add at line 302
    assert_eq!(collapsed[3].kind(), RowKind::Add);
    assert_eq!(collapsed[3].new_line(), Some(302));

    // Row 4: let beta Add at line 303
    assert_eq!(collapsed[4].kind(), RowKind::Add);
    assert_eq!(collapsed[4].new_line(), Some(303));
}

#[test]
fn test_comment_lines_do_not_pair_with_code_lines() {
    let h = hunk(vec![
        row(
            RowKind::Del,
            "    /// The `env` field uses `Arc<RefCell<ProcessEnvironment>>`.",
            None,
            Some(70),
        ),
        row(
            RowKind::Del,
            "            env: Arc::new(RefCell::new(ProcessEnvironment::new(identity))),",
            None,
            Some(87),
        ),
        row(
            RowKind::Add,
            "            env: Shared::new(ProcessEnvironment::new(identity)),",
            Some(79),
            None,
        ),
    ]);

    let collapsed = collapse_hunk_rows(&h, None, None, None);

    // Row 0: Deleted doc comment stays Del (does not pair with code line)
    assert_eq!(collapsed[0].kind(), RowKind::Del);
    assert_eq!(collapsed[0].old_line(), Some(70));

    // Row 1: Code replacement pairs as Mod with the code line
    assert_eq!(collapsed[1].kind(), RowKind::Mod);
    assert_eq!(collapsed[1].old_line(), Some(87));
    assert_eq!(collapsed[1].new_line(), Some(79));
}

#[test]
fn test_shared_head_with_shared_whole_word_still_pairs() {
    // Control: the same compound head+adjacent shape keeps pairing when
    // the shared whole-word salient token (`retry_count`, 11 chars)
    // clears the matched-salient floor. `retry();` holds the factored
    // group compound via its `retry` subword edge without contending for
    // the add (no shared raw tokens, so its slot score is negative).
    let h = hunk(vec![
        row(RowKind::Del, "    if retry_count > 0 {", None, Some(10)),
        row(RowKind::Del, "    retry();", None, Some(11)),
        row(RowKind::Add, "    if retry_count > 1 {", Some(10), None),
    ]);

    let collapsed = collapse_hunk_rows(&h, None, None, None);

    let mods: Vec<_> = collapsed
        .iter()
        .filter(|r| r.kind() == RowKind::Mod)
        .collect();
    assert_eq!(
        mods.len(),
        1,
        "exactly one Mod must form, got: {collapsed:?}"
    );
    assert_eq!(mods[0].old_line(), Some(10));
    assert_eq!(mods[0].new_line(), Some(10));
}

#[test]
fn test_lone_head_only_pair_does_not_pair() {
    // A lone 1-del / 1-add pair sharing only the `fn` head and no salient
    // token. The retired singleton head gate is gone: correspondence is the
    // path's decision, and a rename is a modification, so the pair is kept
    // as an ungrouped mod.
    let h = hunk(vec![
        row(RowKind::Del, "    fn row() {", None, Some(10)),
        row(RowKind::Add, "    fn total() {", Some(10), None),
    ]);

    let collapsed = collapse_hunk_rows(&h, None, None, lang_profile("rs"));
    assert_eq!(collapsed.len(), 1);
    assert_eq!(collapsed[0].kind(), RowKind::Mod);
    assert_eq!(collapsed[0].old_line(), Some(10));
    assert_eq!(collapsed[0].new_line(), Some(10));
    assert_eq!(collapsed[0].group(), None);
}

#[test]
fn test_cross_context_pairing_is_forbidden() {
    let h = hunk(vec![
        // Cluster 0
        row(
            RowKind::Del,
            "        let old_result = compute_total(a, b);",
            None,
            Some(10),
        ),
        // Context barrier
        row(
            RowKind::Ctx,
            "        let unchanged_barrier = step();",
            Some(20),
            Some(11),
        ),
        // Cluster 1
        row(
            RowKind::Add,
            "        let new_result = compute_total(a, b);",
            Some(21),
            None,
        ),
    ]);

    let collapsed = collapse_hunk_rows(&h, None, None, None);

    // Row 0 in Cluster 0 remains a Del
    assert_eq!(collapsed[0].kind(), RowKind::Del);
    assert_eq!(collapsed[0].old_line(), Some(10));

    // Row 1 is the Context barrier
    assert_eq!(collapsed[1].kind(), RowKind::Ctx);
    assert_eq!(collapsed[1].new_line(), Some(20));

    // Row 2 in Cluster 1 remains an Add (not paired across the context barrier)
    assert_eq!(collapsed[2].kind(), RowKind::Add);
    assert_eq!(collapsed[2].new_line(), Some(21));
}

#[test]
fn test_multiline_statement_expansion_preserves_closing_delimiter() {
    let h = hunk(vec![
        row(
            RowKind::Del,
            "    let p3 = pass_filter_reflows(h, &p2.out, &p2.kept_dels, &p2.pure_adds, &pairing_ctx);",
            None,
            Some(76),
        ),
        row(
            RowKind::Add,
            "    let p3 = pass_filter_reflows(",
            Some(76),
            None,
        ),
        row(RowKind::Add, "        h,", Some(77), None),
        row(RowKind::Add, "        &p2.out,", Some(78), None),
        row(RowKind::Add, "        &p2.kept_dels,", Some(79), None),
        row(RowKind::Add, "        &p2.pure_adds,", Some(80), None),
        row(RowKind::Add, "        &pairing_ctx,", Some(81), None),
        row(RowKind::Add, "        profile,", Some(82), None),
        row(RowKind::Add, "    );", Some(83), None),
    ]);

    let rs = lang_profile("rs");
    let collapsed = collapse_hunk_rows(&h, None, None, rs);

    // Row on 81 (&pairing_ctx,) should NOT carry `);` as a deleted span
    let row_81 = collapsed
        .iter()
        .find(|r| r.new_line() == Some(81))
        .expect("row 81");
    let del_spans_81 = row_81.spans().map(|s| &s.del).cloned().unwrap_or_default();
    let del_texts_81: Vec<&str> = del_spans_81
        .iter()
        .map(|&(s, e)| &row_81.old_text().unwrap()[s..e])
        .collect();
    assert!(
        !del_texts_81.iter().any(|t| t.contains(");")),
        "row 81 must not delete `);` because `);` is on line 83: del_spans={del_texts_81:?}"
    );

    // Row on 83 (    );) should recognize `);` as common
    let row_83 = collapsed
        .iter()
        .find(|r| r.new_line() == Some(83))
        .expect("row 83");
    let add_spans_83 = row_83.spans().map(|s| &s.add).cloned().unwrap_or_default();
    let add_texts_83: Vec<&str> = add_spans_83
        .iter()
        .map(|&(s, e)| &row_83.text()[s..e])
        .collect();
    assert!(
        !add_texts_83.iter().any(|t| t.contains(");")),
        "row 83 must not mark `);` as added; it should be common: add_spans={add_texts_83:?}"
    );
}
#[test]
fn wrap_tail_reflow_keeps_source_strike() {
    // A fmt re-wrap: the old line's tail `b[j-1]` wraps onto its own new
    // line.  The mod row must still strike the tail that left it — the add
    // row below materializes the wrapped line, but the source strike is
    // what tells the reviewer the content moved from here to there.
    let rs = diffuse_syntax::registry::lang_profile("rs");
    let h = hunk(vec![
        row(
            RowKind::Del,
            "        // DP columns: v_cols[j] represents the bit-vector after processing b[j-1]",
            None,
            Some(36),
        ),
        row(
            RowKind::Add,
            "        // DP columns: v_cols[j] represents the bit-vector after processing",
            Some(36),
            None,
        ),
        row(RowKind::Add, "        // b[j-1]", Some(37), None),
    ]);
    let c = collapse_hunk_rows(&h, None, None, rs);
    assert_eq!(c.len(), 2, "one mod + one add");
    assert_eq!(c[0].kind(), RowKind::Mod);
    let spans = c[0].spans().expect("mod spans");
    assert_eq!(
        spans.del,
        vec![(75, 82)],
        "the wrapped tail ` b[j-1]` stays struck on the mod row; got {spans:?}"
    );
    assert_eq!(c[1].kind(), RowKind::Add);
}

#[test]
fn test_wholesale_replacement_mod_deconstructs_to_del_and_add() {
    let old_line = "alpha beta gamma delta epsilon zeta eta theta iota kappa";
    let new_line = "lambda mu nu xi omicron pi rho sigma tau upsilon phi";

    let h = hunk(vec![
        row(RowKind::Del, old_line, None, Some(220)),
        row(RowKind::Add, new_line, Some(220), None),
    ]);

    let c = collapse_hunk_rows(&h, None, None, None);
    assert_eq!(
        c.len(),
        2,
        "must deconstruct wholesale replacement into 2 rows (del + add)"
    );
    assert_eq!(c[0].kind(), RowKind::Del, "first row must be Del");
    assert_eq!(c[0].old_line(), Some(220));
    assert_eq!(c[0].text(), old_line);
    assert_eq!(c[1].kind(), RowKind::Add, "second row must be Add");
    assert_eq!(c[1].new_line(), Some(220));
    assert_eq!(c[1].text(), new_line);
    assert!(
        c.iter().all(|r| !matches!(r, Row::Mod { .. })),
        "no wholesale Mod row may exist"
    );
}

#[test]
fn test_polished_wholesale_pair_deconstructs_to_del_and_add() {
    // Render-time MDL polish can dissolve every non-whitespace Ctx run of a
    // pair that evidence admitted. The emitted pair must still deconstruct
    // to Del + Add rather than surface a wholesale Mod row.
    let pad3 = " ".repeat(3);
    let pad6 = " ".repeat(6);
    let pad12 = " ".repeat(12);
    let pad144 = " ".repeat(144);
    let old_line = [
        "{48;2;255;235;236}{38;2;207;34;46} {3}",
        &pad3,
        "63{0}{48;2;255;235;236}{38;2;207;34;46}",
        &pad6,
        "-",
        &pad12,
        "Cow::Borrowed(\"expanded mods\"){38;2;36;41;47}",
        &pad144,
        "{48;2;240;242;245}{38;2;240;242;245}│{0}",
    ]
    .concat();
    let pad32 = " ".repeat(32);
    let pad2 = " ".repeat(2);
    let pad153 = " ".repeat(153);
    let new_line = [
        "{48;2;250;250;250}{38;2;36;41;47}",
        &pad32,
        "{38;2;101;109;118}│{38;2;175;184;193}",
        &pad3,
        "910",
        &pad2,
        "910",
        &pad2,
        "{38;2;36;41;47}",
        &pad153,
        "{48;2;240;242;245}{38;2;240;242;245}│{0}",
    ]
    .concat();

    let h = hunk(vec![
        row(RowKind::Del, &old_line, None, Some(23)),
        row(RowKind::Add, &new_line, Some(20), None),
    ]);
    let c = collapse_hunk_rows(&h, None, None, None);
    assert_eq!(c.len(), 2, "wholesale pair must deconstruct into Del + Add");
    assert!(matches!(c[0], Row::Del { .. }));
    assert!(matches!(c[1], Row::Add { .. }));
}

#[test]
fn test_long_json_lines_produce_granular_subline_spans_under_raised_cap() {
    let old_line = "{\"t\":\"line\",\"kind\":\"mod\",\"newLine\":170,\"oldLine\":164,\"text\":\"      rewrites). Break only for syntax (no `undefined`, no dynamic typing)\",\"delText\":\"  Break only for syntax (no `undefined`, no dynamic typing) and naming\",\"spans\":{\"del\":[[0,2],[59,70]],\"add\":[[0,17]]},\"runs\":[{\"kind\":\"del\",\"text\":\"  \"},{\"kind\":\"add\",\"color\":\"text\",\"text\":\"      rewrites). \"},{\"kind\":\"common\",\"color\":\"text\",\"text\":\"Break only for syntax (no `undefined`, no dynamic typing)\"},{\"kind\":\"del\",\"text\":\" and naming\"}]}";
    let new_line = "{\"t\":\"line\",\"kind\":\"mod\",\"newLine\":170,\"oldLine\":164,\"text\":\"      rewrites). Break only for syntax (no `undefined`, no dynamic typing)\",\"delText\":\"  Break only for syntax (no `undefined`, no dynamic typing) and naming\",\"spans\":{\"del\":[[0,2],[59,70]],\"add\":[[0,17]]},\"runs\":[{\"kind\":\"add\",\"color\":\"text\",\"text\":\"    \"},{\"kind\":\"common\",\"color\":\"text\",\"text\":\"  \"},{\"kind\":\"add\",\"color\":\"text\",\"text\":\"rewrites). \"},{\"kind\":\"common\",\"color\":\"text\",\"text\":\"Break only for syntax (no `undefined`, no dynamic typing)\"},{\"kind\":\"del\",\"text\":\" and naming\"}]}";

    let h = hunk(vec![
        row(RowKind::Del, old_line, None, Some(220)),
        row(RowKind::Add, new_line, Some(220), None),
    ]);

    let c = collapse_hunk_rows(&h, None, None, None);
    assert_eq!(
        c.len(),
        1,
        "must pair into 1 mod row with raised token product cap"
    );
    assert_eq!(c[0].kind(), RowKind::Mod);
    let spans = c[0].spans().expect("mod spans must be present");
    assert!(!spans.del.is_empty(), "del spans must not be empty");
    assert!(!spans.add.is_empty(), "add spans must not be empty");
    assert_ne!(spans.del, vec![(0, old_line.len())]);
    assert_ne!(spans.add, vec![(0, new_line.len())]);
}

#[test]
fn test_json_property_modification_pairs_when_text_appears_elsewhere() {
    let old_content = vec![
        "                  \"color\": \"text\",",
        "                  \"text\": \"        \"",
        "                },",
        "                  \"text\": \"        \"",
    ];
    let new_content = vec![
        "                  \"color\": \"text\",",
        "                  \"text\": \"    \"",
        "                },",
        "                  \"text\": \"        \"",
    ];

    let h = hunk(vec![
        Row::ctx(CtxLine::new(
            2027,
            2028,
            "                  \"color\": \"text\",",
        )),
        Row::del(DelLine::new(
            2028,
            "                  \"text\": \"        \"",
        )),
        Row::add(AddLine::new(2029, "                  \"text\": \"    \"")),
        Row::ctx(CtxLine::new(2029, 2030, "                },")),
    ]);

    let profile = lang_profile("json");
    let c = collapse_hunk_rows(&h, Some(&old_content), Some(&new_content), profile);

    let mod_row = c.iter().find(|r| r.kind() == RowKind::Mod);
    assert!(
        mod_row.is_some(),
        "del 2028 and add 2029 must pair into a Mod row, got: {:?}",
        c
    );
    let m = mod_row.unwrap();
    assert_eq!(m.old_line(), Some(2028));
    assert_eq!(m.new_line(), Some(2029));
    assert_eq!(
        m.old_text(),
        Some("                  \"text\": \"        \"")
    );
    assert_eq!(m.text(), "                  \"text\": \"    \"");
}

#[test]
fn test_palette_tweaks_render_txt_ansi_pair() {
    let del = "{48;5;22}{38;5;151} 148 {38;5;120}+{39}{23}{48;5;22}            {48;5;22}{48;5;22}sim{48;5;22}{48;5;22}{38;5;117}:{39}{48;5;22}{48;5;22} {48;5;22}{48;5;22}{38;5;147}if{39}{48;5;22}{48;5;22} {48;5;22}{48;5;22}ot{48;5;22}{48;5;22}{38;5;117}.{39}{48;5;22}{48;5;22}trimmed{48;5;22}{48;5;22} {48;5;22}{48;5;22}{38;5;117}={39}{48;5;22}{48;5;22}{38;5;117}={39}{48;5;22}{48;5;22} {48;5;22}{48;5;22}nt{48;5;22}{48;5;22}{38;5;117}.{39}{48;5;22}{48;5;22}trimmed{48;5;22}{48;5;22} {48;5;22}{48;5;22}{38;5;117}{{39}{48;5;22}{48;5;22} {48;5;22}{48;5;22}{38;5;221}1.0{39}{48;5;22}{48;5;22} {48;5;22}{48;5;22}{38;5;117}}{39}{48;5;22}{48;5;22} {48;5;22}{48;5;22}{38;5;147}else{39}{48;5;22}{48;5;22} {48;5;22}{48;5;22}{38;5;117}{{39}{48;5;22}{48;5;22} {48;5;22}{48;5;22}{38;5;221}0.0{39}{48;5;22}{48;5;22} {48;5;22}{48;5;22}{38;5;117}}{39}{48;5;22}{48;5;22}{38;5;117},{39}{48;5;22}{48;5;22}{0}";
    let add = "{48;2;22;38;23}{38;5;120} 148 {38;5;120}+{39}{23}{48;2;22;38;23}            {48;2;22;38;23}{48;2;22;38;23}sim{48;2;22;38;23}{48;2;22;38;23}{38;5;117}:{39}{48;2;22;38;23}{48;2;22;38;23} {48;2;22;38;23}{48;2;22;38;23}{38;5;147}if{39}{48;2;22;38;23}{48;2;22;38;23} {48;2;22;38;23}{48;2;22;38;23}ot{48;2;22;38;23}{48;2;22;38;23}{38;5;117}.{39}{48;2;22;38;23}{48;2;22;38;23}trimmed{48;2;22;38;23}{48;2;22;38;23} {48;2;22;38;23}{48;2;22;38;23}{38;5;117}={39}{48;2;22;38;23}{48;2;22;38;23}{38;5;117}={39}{48;2;22;38;23}{48;2;22;38;23} {48;2;22;38;23}{48;2;22;38;23}nt{48;2;22;38;23}{48;2;22;38;23}{38;5;117}.{39}{48;2;22;38;23}{48;2;22;38;23}trimmed{48;2;22;38;23}{48;2;22;38;23} {48;2;22;38;23}{48;2;22;38;23}{38;5;117}{{39}{48;2;22;38;23}{48;2;22;38;23} {48;2;22;38;23}{48;2;22;38;23}{38;5;221}1.0{39}{48;2;22;38;23}{48;2;22;38;23} {48;2;22;38;23}{48;2;22;38;23}{38;5;117}}{39}{48;2;22;38;23}{48;2;22;38;23} {48;2;22;38;23}{48;2;22;38;23}{38;5;147}else{39}{48;2;22;38;23}{48;2;22;38;23} {48;2;22;38;23}{48;2;22;38;23}{38;5;117}{{39}{48;2;22;38;23}{48;2;22;38;23} {48;2;22;38;23}{48;2;22;38;23}{38;5;221}0.0{39}{48;2;22;38;23}{48;2;22;38;23} {48;2;22;38;23}{48;2;22;38;23}{38;5;117}}{39}{48;2;22;38;23}{48;2;22;38;23}{38;5;117},{39}{48;2;22;38;23}{48;2;22;38;23}{0}";

    let h = hunk(vec![
        row(RowKind::Del, del, None, Some(148)),
        row(RowKind::Add, add, Some(148), None),
    ]);

    let c = collapse_hunk_rows(&h, None, None, None);
    assert_eq!(c.len(), 2);
    assert_eq!(c[0].kind(), RowKind::Del);
    assert_eq!(c[1].kind(), RowKind::Add);
    assert!(c.iter().all(|r| !matches!(r, Row::Mod { .. })));
}

#[test]
fn test_multiline_to_single_line_collapse_reflow() {
    let old_dels = vec![
        row(
            RowKind::Del,
            "pub(crate) fn is_statement_start(",
            None,
            Some(512),
        ),
        row(RowKind::Del, "    text: &str,", None, Some(513)),
        row(
            RowKind::Del,
            "    profile: Option<&crate::syntax::profile::LangProfile>,",
            None,
            Some(514),
        ),
        row(RowKind::Del, ") -> bool {", None, Some(515)),
    ];
    let new_adds = vec![row(
        RowKind::Add,
        "pub(crate) fn is_statement_start(text: &str, profile: Option<&LangProfile>) -> bool {",
        Some(515),
        None,
    )];

    let mut rows = old_dels;
    rows.extend(new_adds);
    let h = hunk(rows);
    let profile = lang_profile("rust");

    let c = collapse_hunk_rows(&h, None, None, profile);

    // Assert: 1 seed Mod row + 3 grouped Del rows
    assert_eq!(
        c.len(),
        4,
        "Expected 1 seed Mod row + 3 grouped dels, got: {:?}",
        c
    );
    assert_eq!(c[0].kind(), RowKind::Mod);
    assert_eq!(c[0].old_line(), Some(512));
    assert_eq!(c[0].new_line(), Some(515));
    assert!(matches!(
        c[0].group(),
        Some(PeerGroup {
            slot: 0,
            n: 4,
            m: 1,
            ..
        })
    ));

    assert_eq!(c[1].kind(), RowKind::Del);
    assert_eq!(c[1].old_line(), Some(513));
    assert!(matches!(
        c[1].group(),
        Some(PeerGroup {
            slot: 1,
            n: 4,
            m: 1,
            ..
        })
    ));

    assert_eq!(c[2].kind(), RowKind::Del);
    assert_eq!(c[2].old_line(), Some(514));
    assert!(matches!(
        c[2].group(),
        Some(PeerGroup {
            slot: 2,
            n: 4,
            m: 1,
            ..
        })
    ));

    assert_eq!(c[3].kind(), RowKind::Del);
    assert_eq!(c[3].old_line(), Some(515));
    assert!(matches!(
        c[3].group(),
        Some(PeerGroup {
            slot: 3,
            n: 4,
            m: 1,
            ..
        })
    ));
}

#[test]
fn test_linenum_u32_lcs_collapse_walk_stepwise() {
    let patch_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/golden/linenum-u32/fixture/diff.patch");
    let Ok(patch) = std::fs::read_to_string(&patch_path) else {
        return;
    };
    let patch_lines: Vec<&str> = patch.lines().collect();
    let file_patch = patch_lines[3948..3977].join("\n");
    let files = diffuse_parse::parse_diff(&file_patch).unwrap();
    let hunk = &files[0].hunks[0];
    let rs = lang_profile("rs");
    let res = collapse_hunk_rows(hunk, None, None, rs);
    let mut prev_old = None;
    for (i, r) in res.iter().enumerate() {
        if let Some(ol) = r.old_line() {
            if let Some(prev) = prev_old {
                assert_eq!(
                    ol,
                    prev + 1,
                    "old_line non-stepwise at row {i}: expected {}, got {}",
                    prev + 1,
                    ol
                );
            }
            prev_old = Some(ol);
        }
    }
}

#[test]
fn test_parallel_assemble_mods_multi_row_parity() {
    let mut rows = Vec::new();
    for i in 1..=32 {
        rows.push(row(
            RowKind::Del,
            &format!("    let count_{i} = calculate_value(param_{i});"),
            None,
            Some(i as u32),
        ));
    }
    for i in 1..=32 {
        rows.push(row(
            RowKind::Add,
            &format!("    let count_{i} = calculate_value(param_{i}, extra_flag);"),
            Some(i as u32),
            None,
        ));
    }
    let h = hunk(rows);
    let collapsed = collapse_hunk_rows(&h, None, None, None);
    assert_eq!(collapsed.len(), 32, "Expected 32 Mod rows");
    for (idx, r) in collapsed.iter().enumerate() {
        let i = idx + 1;
        match r {
            Row::Mod {
                old_line,
                new_line,
                spans,
                ..
            } => {
                assert_eq!(old_line.num, i as u32);
                assert_eq!(new_line.num, i as u32);
                assert_eq!(
                    old_line.text,
                    format!("    let count_{i} = calculate_value(param_{i});")
                );
                assert_eq!(
                    new_line.text,
                    format!("    let count_{i} = calculate_value(param_{i}, extra_flag);")
                );
                assert!(!spans.is_empty(), "Mod row must have subword spans");
            }
            _ => panic!("Expected Row::Mod at index {idx}, got {r:?}"),
        }
    }
}

#[test]
fn test_expansion_group_seed_and_tail_tagging() {
    use crate::parse::PeerGroup;
    let h = hunk(vec![
        row(
            RowKind::Del,
            "use std::{cell::RefCell, num::NonZeroUsize, os::unix::fs::MetadataExt, path::PathBuf};",
            None,
            Some(1),
        ),
        row(RowKind::Add, "use std::{", Some(1), None),
        row(RowKind::Add, "    cell::RefCell,", Some(2), None),
        row(RowKind::Add, "    num::NonZeroUsize,", Some(3), None),
        row(
            RowKind::Add,
            "    os::unix::fs::MetadataExt,",
            Some(4),
            None,
        ),
        row(RowKind::Add, "    path::PathBuf,", Some(5), None),
        row(
            RowKind::Add,
            "    sync::atomic::{AtomicU64, Ordering},",
            Some(6),
            None,
        ),
        row(RowKind::Add, "};", Some(7), None),
    ]);
    let rs = lang_profile("rs");
    let c = collapse_hunk_rows(&h, None, None, rs);
    assert_eq!(c[0].kind(), RowKind::Mod);
    assert!(
        matches!(
            c[0].group(),
            Some(PeerGroup {
                slot: 0,
                n: 1,
                m: 7,
                ..
            })
        ),
        "Expansion seed row must have PeerGroup slot 0"
    );
    for (idx, r) in c[1..].iter().enumerate() {
        assert_eq!(r.kind(), RowKind::Add);
        assert!(
            matches!(r.group(), Some(PeerGroup { slot, n: 1, m: 7, .. }) if slot == idx + 1),
            "Expansion tail add row at index {idx} must have PeerGroup with slot {}",
            idx + 1
        );
    }
}

#[test]
fn test_grouped_deletion_in_expansion_block_receives_row_group_peer() {
    let h = hunk(vec![
        row(
            RowKind::Del,
            "    /// movs, notes). At most five segments exist, stored inline. Empty when",
            None,
            Some(53),
        ),
        row(
            RowKind::Del,
            "    /// [`FileCounts::is_empty`].",
            None,
            Some(54),
        ),
        row(
            RowKind::Del,
            "    pub fn segments(&self) -> SmallVec<[CountSegment; 5]> {",
            None,
            Some(55),
        ),
        row(
            RowKind::Add,
            "    /// movs, notes, in_progress, resolved). At most seven segments exist,",
            Some(67),
            None,
        ),
        row(
            RowKind::Add,
            "    /// stored inline. Empty when [`FileCounts::is_empty`].",
            Some(68),
            None,
        ),
        row(
            RowKind::Add,
            "    pub fn segments(&self) -> SmallVec<[CountSegment; 7]> {",
            Some(69),
            None,
        ),
    ]);
    let rs = lang_profile("rs");
    let c = collapse_hunk_rows(&h, None, None, rs);

    // Lines 53/67 and 54/68 wrap `"stored inline. Empty when"` across the
    // doc-comment boundary and therefore form a 2×2 prose peer group, while the
    // following code signature 55/69 pairs one-to-one with no group.
    assert_eq!(c.len(), 3);
    for (row, (old, new)) in c.iter().zip([(53, 67), (54, 68), (55, 69)]) {
        assert_eq!(row.kind(), RowKind::Mod);
        assert_eq!(row.old_line(), Some(old));
        assert_eq!(row.new_line(), Some(new));
    }
    assert!(
        c[0].group().is_some() && c[1].group().is_some(),
        "wrapped doc-comment lines 53/67 and 54/68 must form a prose peer group"
    );
    assert!(
        c[0].cached_runs()
            .iter()
            .any(|(k, t)| *k == RunKind::MovedSrc && t.contains("stored inline. Empty when")),
        "53/67 must relocate `stored inline. Empty when`: {:?}",
        c[0].cached_runs()
    );
    assert!(
        c[2].group().is_none(),
        "code signature 55/69 must not be grouped with the doc-comment wrap"
    );
}

/// Seeded groups must not swallow run members: a verbatim seed pairs
/// 1-to-1, and sibling dels of the same run still render (as
/// reflow pairs or standalone dels) — never vanish. Every old line
/// renders.
#[test]
fn seeded_group_does_not_absorb_run_members() {
    // Mirrors the `word_spans` early-return refactor: old `};` (indent 8)
    // seeds with new `};` (indent 4); the DP pairs the `WordSpans {`
    // bodies; the leftover lone-`}` dels must reflow-pair, never vanish.
    let h = hunk(vec![
        row(RowKind::Del, "        };", None, Some(549)),
        row(RowKind::Del, "    }", None, Some(550)),
        row(RowKind::Del, "    WordSpans {", None, Some(551)),
        row(RowKind::Del, "        del: x,", None, Some(552)),
        row(RowKind::Del, "        add: y,", None, Some(553)),
        row(RowKind::Del, "    }", None, Some(554)),
        row(RowKind::Add, "        }", Some(844), None),
        row(RowKind::Add, "    } else {", Some(845), None),
        row(RowKind::Add, "    WordSpans {", Some(846), None),
        row(RowKind::Add, "        del: x,", Some(847), None),
        row(RowKind::Add, "        add: y,", Some(848), None),
        row(RowKind::Add, "        }", Some(849), None),
        row(RowKind::Add, "    };", Some(850), None),
    ]);
    let rs = lang_profile("rs");
    let c = collapse_hunk_rows(&h, None, None, rs);
    let rendered_old: std::collections::HashSet<u32> =
        c.iter().filter_map(|r| r.old_line()).collect();
    for n in 549..=554 {
        assert!(
            rendered_old.contains(&n),
            "old line {n} must render (Mod, Del, or reflow), got olds {rendered_old:?}"
        );
    }
    assert!(
        c.iter()
            .any(|r| r.kind() == RowKind::Del && r.old_line() == Some(549))
    );
    assert!(
        c.iter()
            .any(|r| r.kind() == RowKind::Add && r.new_line() == Some(850))
    );
}

/// In a 1-to-K expansion where an import list expands into multiple imports,
/// unrelated additions (e.g. `io::{self, Write}`) must not hijack the
/// structural delimiters (`::{`, `,`, `}`) from the donor line's true
/// continuation row (`sync::{Arc, Mutex, MutexGuard}`).
#[test]
fn test_import_block_expansion_delimiter_hijacking() {
    let h = hunk(vec![
        row(RowKind::Del, "use std::sync::{Arc, Mutex};", None, Some(1)),
        row(RowKind::Add, "use std::{", Some(1), None),
        row(RowKind::Add, "    fs,", Some(2), None),
        row(RowKind::Add, "    io::{self, Write},", Some(3), None),
        row(
            RowKind::Add,
            "    sync::{Arc, Mutex, MutexGuard},",
            Some(4),
            None,
        ),
        row(RowKind::Add, "};", Some(5), None),
    ]);
    let rs = lang_profile("rs");
    let c = collapse_hunk_rows(&h, None, None, rs);

    // Line 2 (fs,) and Line 3 (io::{self, Write},) are independent additions.
    // They must NOT hijack delimiters (::{, }, ,) from the donor line.
    let io_row = c
        .iter()
        .find(|r| r.text().contains("io::{"))
        .expect("io row");
    let io_runs = merged_runs(io_row);
    let io_moved_runs: Vec<_> = io_runs
        .iter()
        .filter(|r| r.kind == RunKind::MovedTgt)
        .collect();
    assert!(
        io_moved_runs.is_empty(),
        "io row must not claim MovedTgt tokens from donor line, but claimed: {io_moved_runs:?}"
    );

    // Line 4 (sync::{Arc, Mutex, MutexGuard},) is the true reflow destination
    // of sync::{Arc, Mutex}. Its own ::{ must NOT be an Add while sync is
    // MovedTgt.
    let sync_row = c
        .iter()
        .find(|r| r.text().contains("sync::{"))
        .expect("sync row");
    let sync_runs = merged_runs(sync_row);
    let delim_run = sync_runs
        .iter()
        .find(|r| r.text.contains("::{"))
        .expect("sync row ::{ run");
    assert_ne!(
        delim_run.kind,
        RunKind::Add,
        "sync row's ::{{ delimiter must not be demoted to Add by another line's claim"
    );

    // Concatenating the non-add tokens across the visual reflow group:
    // Seed context + tail MovedTgt tokens must reconstruct the exact original
    // old line.
    let mut reconstructed = String::new();
    for r in &c {
        for run in merged_runs(r) {
            if run.kind == RunKind::Ctx || run.kind == RunKind::MovedTgt {
                reconstructed.push_str(run.text);
            }
        }
    }
    assert_eq!(
        reconstructed, "use std::sync::{Arc, Mutex};",
        "Reflow group non-add runs must reconstruct original old line, got: {reconstructed:?}"
    );
}

#[test]
fn test_import_expansion_reaches_terminal_close_delimiter() {
    let h = hunk(vec![
        row(
            RowKind::Del,
            "use std::{collections::HashMap, sync::Arc};",
            None,
            Some(23),
        ),
        row(RowKind::Add, "use std::{", Some(23), None),
        row(RowKind::Add, "    borrow::Cow,", Some(24), None),
        row(RowKind::Add, "    collections::HashMap,", Some(25), None),
        row(RowKind::Add, "    fs, mem,", Some(26), None),
        row(RowKind::Add, "    num::NonZero,", Some(27), None),
        row(RowKind::Add, "    path::Path,", Some(28), None),
        row(RowKind::Add, "    sync::{", Some(29), None),
        row(RowKind::Add, "        Arc,", Some(30), None),
        row(
            RowKind::Add,
            "        atomic::{self, AtomicU64},",
            Some(31),
            None,
        ),
        row(RowKind::Add, "    },", Some(32), None),
        row(RowKind::Add, "    time::Instant,", Some(33), None),
        row(RowKind::Add, "};", Some(34), None),
    ]);
    let rs = lang_profile("rs");
    let c = collapse_hunk_rows(&h, None, None, rs);

    // Line 34 (};) must be part of the reflow group with seed 23
    let last_row = c
        .iter()
        .find(|r| r.text() == "};")
        .expect("terminal }; row");
    assert!(
        matches!(
            last_row.group(),
            Some(crate::parse::PeerGroup { n: 1, m: 12, .. })
        ),
        "terminal '}};' row must be in the reflow group with n=1, m=12"
    );

    // Line 23 (use std::{) must NOT have a struck ';'
    let seed_row = &c[0];
    let seed_del_runs: Vec<_> = merged_runs(seed_row)
        .into_iter()
        .filter(|r| r.kind == RunKind::Del && r.text.contains(';'))
        .collect();
    assert!(
        seed_del_runs.is_empty(),
        "seed row must not strike out ';' when terminal '}};' is part of reflow group, but found: {seed_del_runs:?}"
    );

    // The seed row reconstructs the old line in full (Ctx + MovedSrc + Del).
    let seed_reconstructed: String = merged_runs(&c[0])
        .into_iter()
        .filter(|r| r.kind == RunKind::Ctx || r.kind == RunKind::MovedSrc || r.kind == RunKind::Del)
        .map(|r| r.text)
        .collect();
    assert_eq!(
        seed_reconstructed, "use std::{collections::HashMap, sync::Arc};",
        "Seed row must reconstruct the old line"
    );

    // Concatenating surviving runs (Ctx + MovedTgt) across the reflow rows
    // matches surviving tokens.
    let surviving: String = c
        .iter()
        .flat_map(merged_runs)
        .filter(|r| r.kind == RunKind::Ctx || r.kind == RunKind::MovedTgt)
        .map(|r| r.text)
        .collect();
    assert_eq!(
        surviving, "use std::{collections::HashMap,sync::Arc};",
        "Surviving text across reflow rows must match"
    );
}

#[test]
fn test_import_expansion_with_misaligned_brace_indentation() {
    // Del line is indented with 4 spaces; terminal brace has 8 spaces
    // (misaligned).
    let h = hunk(vec![
        row(
            RowKind::Del,
            "    use std::{collections::HashMap, sync::Arc};",
            None,
            Some(10),
        ),
        row(RowKind::Add, "    use std::{", Some(10), None),
        row(
            RowKind::Add,
            "        collections::HashMap,",
            Some(11),
            None,
        ),
        row(RowKind::Add, "        sync::{", Some(12), None),
        row(RowKind::Add, "            Arc,", Some(13), None),
        row(RowKind::Add, "          },", Some(14), None), // misaligned inner brace (10 spaces)
        row(RowKind::Add, "        };", Some(15), None),   /* misaligned terminal brace (8
                                                            * spaces vs del's 4) */
    ]);
    let rs = lang_profile("rs");
    let c = collapse_hunk_rows(&h, None, None, rs);

    // Terminal row must be part of the reflow group with seed 10
    let last_row = c
        .iter()
        .find(|r| r.text().trim() == "};")
        .expect("terminal }; row");
    assert!(
        matches!(
            last_row.group(),
            Some(crate::parse::PeerGroup { n: 1, m: 6, .. })
        ),
        "terminal '}};' row with misaligned indent must still be in the reflow group"
    );

    // Seed row must not strike out ';'
    let seed_del_runs: Vec<_> = merged_runs(&c[0])
        .into_iter()
        .filter(|r| r.kind == RunKind::Del && r.text.contains(';'))
        .collect();
    assert!(
        seed_del_runs.is_empty(),
        "seed row must not strike out ';' when terminal '}};' is part of reflow group"
    );

    // Terminal row must have }; marked as MovedTgt, with leading indent marked
    // as Add
    let tgt_runs: Vec<_> = merged_runs(last_row)
        .into_iter()
        .filter(|r| r.kind == RunKind::MovedTgt)
        .map(|r| r.text)
        .collect();
    assert_eq!(
        tgt_runs,
        vec!["};"],
        "misaligned terminal row must claim '}};' as MovedTgt"
    );
}

#[test]
fn test_import_nesting_outer_wrapper_braces_are_add_fill() {
    let h = hunk(vec![
        row(
            RowKind::Del,
            "use std::io::{BufRead, Write};",
            None,
            Some(7),
        ),
        row(RowKind::Add, "use std::{", Some(7), None),
        row(
            RowKind::Add,
            "    io::{self, BufRead, Write},",
            Some(8),
            None,
        ),
        row(RowKind::Add, "    ops,", Some(9), None),
        row(RowKind::Add, "};", Some(10), None),
    ]);
    let rs = lang_profile("rs");
    let c = collapse_hunk_rows(&h, None, None, rs);

    // Reconstruction invariant: concatenating non-add runs across the group
    // must yield the original line "use std::io::{BufRead, Write};"
    let reconstructed: String = c
        .iter()
        .flat_map(merged_runs)
        .filter(|r| r.kind != RunKind::Add && r.kind != RunKind::Del && r.kind != RunKind::MovedSrc)
        .map(|r| r.text)
        .collect();
    assert_eq!(
        reconstructed, "use std::io::{BufRead, Write};",
        "Non-add runs across reflow group must reconstruct original line"
    );
}

#[test]
fn test_multiline_import_collapse_nested_core() {
    let diff = r#"diff --git a/crates/diffuse-tui/src/app/geometry/tests.rs b/crates/diffuse-tui/src/app/geometry/tests.rs
--- a/crates/diffuse-tui/src/app/geometry/tests.rs
+++ b/crates/diffuse-tui/src/app/geometry/tests.rs
@@ -2,7 +2,13 @@ use std::collections::HashMap;
 
 use crate::{
     app::{AppState, temp_notes_path},
-    core::{PipelineOptions, parse::RowKind, pipeline::run_pipeline_full, wire::PipelineOutput},
+    core::{
+        PipelineOptions,
+        merge::RunKind,
+        parse::RowKind,
+        pipeline::run_pipeline_full,
+        wire::{OutputRun, PipelineOutput},
+    },
     view::{truncate_pad, visible_width},
 };
"#;
    let out = crate::pipeline::run_pipeline_diff(diff);
    let rows = &out.files[0].hunks[0].rows;
    assert!(
        rows.iter().any(|r| r.kind == crate::parse::RowKind::Mod),
        "Expected core::{{...}} reflow to pair into Mod"
    );
}

#[test]
fn test_multiline_inter_argument_residue_localized_to_group_tail() {
    let old_line = "check!(r.del_text().is_some(), \"{}: mod row carries delText\", f.path);";
    let h = hunk(vec![
        row(RowKind::Del, old_line, None, Some(332)),
        row(RowKind::Add, "check!(", Some(332), None),
        row(RowKind::Add, "    r.del_text().is_some(),", Some(333), None),
        row(
            RowKind::Add,
            "    \"{}: mod row carries delText\",",
            Some(334),
            None,
        ),
        row(RowKind::Add, "    f.path", Some(335), None),
        row(RowKind::Add, ");", Some(336), None),
    ]);
    let rs = lang_profile("rs");
    let c = collapse_hunk_rows(&h, None, None, rs);

    assert_eq!(c.len(), 5);
    // Peer reflow pairs with the most content-rich line (slot 2) as Mod, and
    // remaining slots as Add
    assert!(c.iter().any(|r| r.kind() == RowKind::Mod));
    for (expected_slot, r) in c.iter().enumerate() {
        assert!(
            matches!(r.group(), Some(PeerGroup { slot, n: 1, m: 5, .. }) if slot == expected_slot),
            "Row {expected_slot} must have slot {expected_slot}, got: {:?}",
            r.group()
        );
    }
    assert_peer_group_invariants(&c);
}

#[test]
fn test_multiline_deleted_identifier_localized_to_group_row() {
    let old_line = "check!(a, deleted_arg, c);";
    let h = hunk(vec![
        row(RowKind::Del, old_line, None, Some(10)),
        row(RowKind::Add, "check!(", Some(10), None),
        row(RowKind::Add, "    a,", Some(11), None),
        row(RowKind::Add, "    c,", Some(12), None),
        row(RowKind::Add, ");", Some(13), None),
    ]);
    let rs = lang_profile("rs");
    let c = collapse_hunk_rows(&h, None, None, rs);

    // Seed row retains deleted_arg as struck Del
    let seed_del_runs: Vec<_> = merged_runs(&c[0])
        .into_iter()
        .filter(|r| r.kind == RunKind::Del)
        .collect();
    assert!(
        seed_del_runs.iter().any(|r| r.text.contains("deleted_arg")),
        "Seed row should retain deleted_arg as struck Del, but found: {:?}",
        seed_del_runs
    );

    // Tail row 1 (a,) carries MovedTgt("a,")
    let tail_runs = merged_runs(&c[1]);
    assert!(
        tail_runs
            .iter()
            .any(|r| r.kind == RunKind::MovedTgt && r.text.contains('a')),
        "Tail row 1 should carry 'a' as MovedTgt, but got runs: {:?}",
        tail_runs
    );
}

#[test]
fn test_multiline_reflow_closing_terminator_does_not_attach_to_intermediate_item() {
    let old_line = "    let last_line_hash = hash_line_content(\"    let y = 2;\");";
    let h = hunk(vec![
        row(RowKind::Del, old_line, None, Some(308)),
        row(
            RowKind::Add,
            "    let compound_hash = LineHash::from_lines([",
            Some(312),
            None,
        ),
        row(RowKind::Add, "        \"    let x = 1;\",", Some(313), None),
        row(RowKind::Add, "        \"    let y = 2;\",", Some(314), None),
        row(RowKind::Add, "    ]);", Some(315), None),
    ]);
    let rs = lang_profile("rs");
    let c = collapse_hunk_rows(&h, None, None, rs);

    let tail = c.iter().find(|r| r.text().contains("let x = 1")).unwrap();
    let tail_dels: Vec<_> = merged_runs(tail)
        .into_iter()
        .filter(|r| r.kind == RunKind::Del)
        .collect();
    assert!(
        tail_dels.is_empty(),
        "Intermediate item should not have Del attached, got: {:?}",
        tail_dels
    );
}

#[test]
fn test_prefix_companion_does_not_steal_seed_call_arguments() {
    let old_line = "            ctx.theme.write_token(\"text\", text, \"ctx\", None, None, out);";
    let h = hunk(vec![
        row(RowKind::Del, old_line, None, Some(376)),
        row(RowKind::Add, "            ctx.theme", Some(381), None),
        row(
            RowKind::Add,
            "                .write_token(TokenColor::Default, text, \"ctx\", None, None, out);",
            Some(382),
            None,
        ),
    ]);
    let rs = lang_profile("rs");
    let c = collapse_hunk_rows(&h, None, None, rs);

    let pfx = c.iter().find(|r| r.text().contains("ctx.theme")).unwrap();
    let pfx_has_text_del = merged_runs(pfx)
        .into_iter()
        .any(|r| r.kind == RunKind::Del && r.text.contains("text"));
    assert!(
        !pfx_has_text_del,
        "Prefix row ctx.theme must not steal 'text' deletion from method call"
    );
}

#[test]
fn test_residue_inside_call_does_not_append_after_trailing_comma() {
    let old_line = "let line_hash = line_content.as_deref().map(hash_line_content);";
    let h = hunk(vec![
        row(RowKind::Del, old_line, None, Some(223)),
        row(
            RowKind::Add,
            "let line_hash = if !selected_lines.is_empty() {",
            Some(224),
            None,
        ),
        row(
            RowKind::Add,
            "    selected_lines.iter().map(|s| s.as_str()),",
            Some(225),
            None,
        ),
        row(RowKind::Add, "} else {", Some(226), None),
        row(RowKind::Add, "    None", Some(227), None),
        row(RowKind::Add, "};", Some(228), None),
    ]);
    let rs = lang_profile("rs");
    let c = collapse_hunk_rows(&h, None, None, rs);

    let map_row = c.iter().find(|r| r.text().contains(".map")).unwrap();
    let runs = merged_runs(map_row);
    if let Some(pos) = runs
        .iter()
        .position(|r| r.kind == RunKind::Del && r.text.contains("hash_line_content"))
    {
        let subsequent_runs = &runs[pos + 1..];
        let del_precedes_comma = subsequent_runs.iter().any(|r| r.text.contains(','));
        assert!(
            del_precedes_comma,
            "hash_line_content deletion must be inside map, preceding the trailing comma, but runs are: {:?}",
            runs
        );
    }
}

#[test]
fn test_multiline_call_reflow_does_not_attach_closing_paren_to_seed() {
    let old_line = "    assert_eq!(super::resolve_theme(Some(\"dark\")), DiffuseTheme::dark());";
    let h = hunk(vec![
        row(RowKind::Del, old_line, None, Some(134)),
        row(RowKind::Add, "    assert_eq!(", Some(134), None),
        row(
            RowKind::Add,
            "        super::resolve_theme(Some(\"dark\"), false),",
            Some(135),
            None,
        ),
        row(
            RowKind::Add,
            "        DiffuseTheme::dark()",
            Some(136),
            None,
        ),
        row(RowKind::Add, "    );", Some(137), None),
    ]);
    let rs = lang_profile("rs");
    let c = collapse_hunk_rows(&h, None, None, rs);

    let seed = c.iter().find(|r| r.old_line_num() == Some(134)).unwrap();
    let seed_runs = merged_runs(seed);
    // Seed row assert_eq!( must not contain any deleted paren
    let has_paren_del = seed_runs
        .iter()
        .any(|r| r.kind == RunKind::Del && r.text.contains(')'));
    assert!(
        !has_paren_del,
        "Seed row assert_eq!( must not contain deleted ')', but runs are: {:?}",
        seed_runs
    );

    // The path pairs the call body (`new 135`) while the enclosing
    // `assert_eq!(` ... `);` frame attaches around it as a 1x4 formation,
    // relocating the head wrapper and trailing argument out as moved text.
    let body = c
        .iter()
        .find(|r| r.old_line_num() == Some(134))
        .expect("body mod row");
    assert_eq!(body.kind(), RowKind::Mod);
    assert_eq!(body.new_line_num(), Some(135));
    for new in [134, 136, 137] {
        let row = c
            .iter()
            .find(|r| r.new_line_num() == Some(new))
            .unwrap_or_else(|| panic!("row for new line {new}"));
        assert_eq!(row.kind(), RowKind::Add);
        assert!(
            row.group().is_some(),
            "enclosing-frame row {new} belongs to the expansion formation"
        );
    }
    let moved: String = c
        .iter()
        .flat_map(merged_runs)
        .filter(|r| r.kind == RunKind::MovedSrc)
        .map(|r| r.text)
        .collect();
    assert!(
        moved.contains("assert_eq!(") && moved.contains("DiffuseTheme::dark()"),
        "the reflowed wrapper and tail must move out as MovedSrc, got: {moved:?}"
    );
}

#[test]
fn test_multiline_match_arm_expansion_monotonicity() {
    let old_line = "                Row::Add(add_line) | Row::MovTgt(add_line) => {";
    let h = hunk(vec![
        row(RowKind::Del, old_line, None, Some(136)),
        row(
            RowKind::Add,
            "                Row::Add(add_line)",
            Some(136),
            None,
        ),
        row(
            RowKind::Add,
            "                | Row::MovTgt { line: add_line, .. }",
            Some(137),
            None,
        ),
        row(
            RowKind::Add,
            "                | Row::AuxAdd { line: add_line, .. } => {",
            Some(138),
            None,
        ),
    ]);
    let rs = lang_profile("rs");
    let c = collapse_hunk_rows(&h, None, None, rs);

    // The path pairs the first arm row; the two-side Dyck stack keeps the
    // expansion open until line 138 re-opens `{`, forming a 1×3 formation
    // across all three arm rows.
    let head = &c[0];
    assert_eq!(head.kind(), RowKind::Mod);
    assert_eq!(
        (head.old_line_num(), head.new_line_num()),
        (Some(136), Some(136))
    );
    assert!(matches!(
        head.group(),
        Some(PeerGroup {
            slot: 0,
            n: 1,
            m: 3,
            ..
        })
    ));
    assert_eq!(c[1].kind(), RowKind::Add);
    assert_eq!(c[1].new_line_num(), Some(137));
    assert!(matches!(
        c[1].group(),
        Some(PeerGroup {
            slot: 1,
            n: 1,
            m: 3,
            ..
        })
    ));
    assert!(
        merged_runs(&c[1])
            .iter()
            .any(|r| r.kind == RunKind::MovedTgt && r.text.contains("Row::MovTgt")),
        "grouped continuation must mark Row::MovTgt as MovedTgt, got: {:?}",
        merged_runs(&c[1])
    );
    assert_eq!(c[2].kind(), RowKind::Add);
    assert_eq!(c[2].new_line_num(), Some(138));
    assert!(matches!(
        c[2].group(),
        Some(PeerGroup {
            slot: 2,
            n: 1,
            m: 3,
            ..
        })
    ));
    assert!(
        merged_runs(&c[2])
            .iter()
            .any(|r| r.kind == RunKind::MovedTgt && r.text.contains('{')),
        "closing arm row must carry relocated '{{', got: {:?}",
        merged_runs(&c[2])
    );
}

#[test]
fn test_multiline_expansion_universal_unicode_delimiters_no_profile() {
    let old_line = "alpha（content）beta";
    let h = hunk(vec![
        row(RowKind::Del, old_line, None, Some(1)),
        row(RowKind::Add, "alpha", Some(1), None),
        row(RowKind::Add, "prefix content suffix", Some(2), None),
        row(RowKind::Add, "beta", Some(3), None),
    ]);
    let c = collapse_hunk_rows(&h, None, None, None);
    let seed_runs = merged_runs(&c[0]);
    assert!(
        seed_runs
            .iter()
            .any(|r| r.kind == RunKind::Del && r.text == "（"),
        "seed must carry struck opening unicode bracket '（', got: {:?}",
        seed_runs
    );
    let tail = &c[1];
    let tail_runs = merged_runs(tail);
    assert!(
        tail_runs
            .iter()
            .any(|r| r.kind == RunKind::MovedTgt && r.text == "content"),
        "tail must carry moved 'content', got: {:?}",
        tail_runs
    );
}

fn load_scrollbar_grab_drag_dispatch_hunk() -> Option<Hunk> {
    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let patch_path = manifest_dir.join("../../tests/golden/scrollbar-grab-drag/fixture/diff.patch");
    let patch = std::fs::read_to_string(&patch_path).ok()?;
    let files = crate::parse::parse_diff(&patch).unwrap();
    let dispatch = files
        .iter()
        .find(|f| f.path.to_string_lossy().contains("dispatch.rs"))
        .expect("dispatch.rs must exist");
    Some(dispatch.hunks[1].clone())
}

#[test]
fn test_dbc_invariant_2_no_orphaned_continuation_dels() {
    let Some(h) = load_scrollbar_grab_drag_dispatch_hunk() else {
        return;
    };
    let profile = diffuse_syntax::registry::lang_profile("rs");
    let res = collapse_hunk_rows(&h, None, None, profile);

    check_no_orphaned_continuation_dels(&h, &res)
        .expect("No orphaned continuation deletions violated");
}

#[test]
fn test_dbc_invariant_3_context_old_line_monotonicity() {
    let Some(h) = load_scrollbar_grab_drag_dispatch_hunk() else {
        return;
    };
    let profile = diffuse_syntax::registry::lang_profile("rs");
    let res = collapse_hunk_rows(&h, None, None, profile);

    check_context_old_line_monotonicity(&res).expect("Context old line monotonicity violated");
}

#[test]
fn test_dbc_invariant_4_del_add_topological_order() {
    let Some(h) = load_scrollbar_grab_drag_dispatch_hunk() else {
        return;
    };
    let profile = diffuse_syntax::registry::lang_profile("rs");
    let res = collapse_hunk_rows(&h, None, None, profile);

    check_del_add_topological_order(&h, &res).expect("Del/add topological order violated");
}

#[test]
fn test_dbc_macro_invariant_2_no_orphaned_continuation_dels() {
    let Some(h) = load_scrollbar_grab_drag_dispatch_hunk() else {
        return;
    };
    let profile = diffuse_syntax::registry::lang_profile("rs");
    let res = collapse_hunk_rows(&h, None, None, profile);
    crate::invariant!(
        check_no_orphaned_continuation_dels(&h, &res).is_ok(),
        "{}",
        check_no_orphaned_continuation_dels(&h, &res)
            .err()
            .unwrap_or_default()
    );
}

#[test]
fn test_dbc_macro_invariant_3_context_old_line_monotonicity() {
    let Some(h) = load_scrollbar_grab_drag_dispatch_hunk() else {
        return;
    };
    let profile = diffuse_syntax::registry::lang_profile("rs");
    let res = collapse_hunk_rows(&h, None, None, profile);
    crate::invariant!(
        check_context_old_line_monotonicity(&res).is_ok(),
        "{}",
        check_context_old_line_monotonicity(&res)
            .err()
            .unwrap_or_default()
    );
}

#[test]
fn test_dbc_macro_invariant_4_del_add_topological_order() {
    let Some(h) = load_scrollbar_grab_drag_dispatch_hunk() else {
        return;
    };
    let profile = diffuse_syntax::registry::lang_profile("rs");
    let res = collapse_hunk_rows(&h, None, None, profile);
    crate::invariant!(
        check_del_add_topological_order(&h, &res).is_ok(),
        "{}",
        check_del_add_topological_order(&h, &res)
            .err()
            .unwrap_or_default()
    );
}

#[test]
fn test_reflow_filter_preserves_context_old_line_monotonicity() {
    let h = hunk(vec![
        Row::ctx(CtxLine::new(1, 1, "context before")),
        Row::add(crate::parse::AddLine::new(2, "}")),
        Row::del(crate::parse::DelLine::new(2, "files.push(item);")),
        Row::add(crate::parse::AddLine::new(3, "files.push(item);")),
        Row::del(crate::parse::DelLine::new(3, "}")),
        Row::ctx(CtxLine::new(4, 4, "context after")),
    ]);
    let profile = diffuse_syntax::registry::lang_profile("rs");
    let res = collapse_hunk_rows(&h, None, None, profile);
    assert!(check_context_old_line_monotonicity(&res).is_ok());

    // Direct O(n) monotonicity violation checks (before-ctx and after-ctx).
    let bad_before = vec![
        Row::del(crate::parse::DelLine::new(5, "old5")),
        Row::ctx(CtxLine::new(4, 4, "ctx4")),
    ];
    assert!(check_context_old_line_monotonicity(&bad_before).is_err());

    let bad_after = vec![
        Row::ctx(CtxLine::new(4, 4, "ctx4")),
        Row::del(crate::parse::DelLine::new(3, "old3")),
    ];
    assert!(check_context_old_line_monotonicity(&bad_after).is_err());

    // Direct topological del/add check: fast-exit when no unpaired del/add,
    // and error when an unpaired del follows an unpaired add from the same
    // del-before-add raw cluster.
    let raw_h = hunk(vec![
        Row::del(crate::parse::DelLine::new(1, "old1")),
        Row::add(crate::parse::AddLine::new(1, "new1")),
    ]);
    assert!(
        check_del_add_topological_order(&raw_h, &[Row::del(crate::parse::DelLine::new(1, "old1"))])
            .is_ok()
    );
    let inverted = vec![
        Row::add(crate::parse::AddLine::new(1, "new1")),
        Row::del(crate::parse::DelLine::new(1, "old1")),
    ];
    assert!(check_del_add_topological_order(&raw_h, &inverted).is_err());
}

#[test]
fn test_token_rs_line_722_not_wholesale_mod() {
    let Ok(old) = std::fs::read_to_string(
        "../../tests/golden/container-compatibility/fixture/old/crates/diffuse-core/src/token.rs",
    )
    .or_else(|_| {
        std::fs::read_to_string(
            "tests/golden/container-compatibility/fixture/old/crates/diffuse-core/src/token.rs",
        )
    }) else {
        return;
    };
    let Ok(new) = std::fs::read_to_string(
        "../../tests/golden/container-compatibility/fixture/new/crates/diffuse-core/src/token.rs",
    )
    .or_else(|_| {
        std::fs::read_to_string(
            "tests/golden/container-compatibility/fixture/new/crates/diffuse-core/src/token.rs",
        )
    }) else {
        return;
    };
    let profile = diffuse_syntax::registry::lang_profile("rs");
    let (hunks, _) = diffuse_git::diff_text(&old, &new, 3, diffuse_git::WhitespaceMode::Exact);
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let collapsed =
        crate::collapse::collapse_hunk_rows(&hunks[1], Some(&old_lines), Some(&new_lines), profile);

    // Line 722 must not pair with line 687 as a Mod row!
    for r in &collapsed {
        if let Row::Mod {
            old_line, new_line, ..
        } = r
        {
            assert!(
                !(old_line.num == 687 && new_line.num == 722),
                "Line 687 and 722 must not pair as Mod row; got: {:?}",
                crate::merge::merged_runs(r)
            );
        }
    }
}

#[test]
fn test_peer_opening_delimiter_matches_trailing_delimiter_from_reflowed_row() {
    let old_line =
        "                            && matches!(prev, Row::Add(_)) && nl > d_anchor_new {";
    let h = hunk(vec![
        row(RowKind::Del, old_line, None, Some(2588)),
        row(
            RowKind::Add,
            "                            && matches!(prev, Row::Add(_))",
            Some(2589),
            None,
        ),
        row(
            RowKind::Add,
            "                            && nl > d_anchor_new",
            Some(2590),
            None,
        ),
        row(RowKind::Add, "                        {", Some(2591), None),
    ]);
    let rs = lang_profile("rs");
    let c = collapse_hunk_rows(&h, None, None, rs);

    // Row 1 (grouped with 2590: && nl > d_anchor_new) must NOT contain struck
    // '{'
    let first_add = &c[1];
    let first_add_runs = merged_runs(first_add);
    assert!(
        !first_add_runs
            .iter()
            .any(|r| r.kind == RunKind::Del && r.text.contains('{')),
        "Line 2590 must not contain struck '{{', got: {:?}",
        first_add_runs
    );

    // Row 2 (peer-grouped with 2591: {) must match '{' as MovedTgt
    let second_add = &c[2];
    let second_add_runs = merged_runs(second_add);
    assert!(
        second_add_runs
            .iter()
            .any(|r| r.kind == RunKind::MovedTgt && r.text == "{"),
        "Line 2591 must have MovedTgt '{{', got: {:?}",
        second_add_runs
    );
}

#[test]
fn test_peer_single_delimiter_reflow_without_alphanumeric_deletion() {
    let old_line = "                    && ol <= prev_old {";
    let h = hunk(vec![
        row(RowKind::Del, old_line, None, Some(2455)),
        row(
            RowKind::Add,
            "                    && ol <= prev_old",
            Some(2455),
            None,
        ),
        row(RowKind::Add, "                {", Some(2456), None),
    ]);
    let rs = lang_profile("rs");
    let c = collapse_hunk_rows(&h, None, None, rs);

    assert_eq!(c.len(), 2);
    let seed = &c[0];
    let seed_runs = merged_runs(seed);
    assert!(matches!(
        seed.group(),
        Some(PeerGroup {
            slot: 0,
            n: 1,
            m: 2,
            ..
        })
    ));
    assert!(
        seed_runs
            .iter()
            .any(|r| r.kind == RunKind::Del && r.text == " "),
        "Preceding space must be struck, got: {:?}",
        seed_runs
    );
    assert!(
        seed_runs
            .iter()
            .any(|r| r.kind == RunKind::MovedSrc && r.text == "{"),
        "Seed must have MovedSrc for '{{', got: {:?}",
        seed_runs
    );

    let tail = &c[1];
    let tail_runs = merged_runs(tail);
    assert!(matches!(
        tail.group(),
        Some(PeerGroup {
            slot: 1,
            n: 1,
            m: 2,
            ..
        })
    ));
    assert!(
        tail_runs
            .iter()
            .any(|r| r.kind == RunKind::MovedTgt && r.text == "{"),
        "Tail must have MovedTgt for '{{', got: {:?}",
        tail_runs
    );
}

#[test]
fn test_grouped_delimiter_run_with_whitespace_variation() {
    let old_line = "    let foo = bar [ (";
    let h = hunk(vec![
        row(RowKind::Del, old_line, None, Some(10)),
        row(RowKind::Add, "    let foo = bar", Some(10), None),
        row(RowKind::Add, "        [(", Some(11), None),
    ]);
    let rs = lang_profile("rs");
    let c = collapse_hunk_rows(&h, None, None, rs);

    assert_eq!(c.len(), 2);
    let seed = &c[0];
    let seed_runs = merged_runs(seed);
    assert!(matches!(
        seed.group(),
        Some(PeerGroup {
            slot: 0,
            n: 1,
            m: 2,
            ..
        })
    ));
    assert!(
        seed_runs
            .iter()
            .any(|r| r.kind == RunKind::Del && r.text.contains(' ')),
        "Preceding whitespace must show as struck Del, got: {:?}",
        seed_runs
    );
    assert!(
        seed_runs
            .iter()
            .any(|r| r.kind == RunKind::MovedSrc && r.text.contains('[')),
        "Seed must have MovedSrc for '[', got: {:?}",
        seed_runs
    );
    assert!(
        seed_runs
            .iter()
            .any(|r| r.kind == RunKind::MovedSrc && r.text.contains('(')),
        "Seed must have MovedSrc for '(', got: {:?}",
        seed_runs
    );

    let tail = &c[1];
    let tail_runs = merged_runs(tail);
    assert!(matches!(
        tail.group(),
        Some(PeerGroup {
            slot: 1,
            n: 1,
            m: 2,
            ..
        })
    ));
    assert!(
        tail_runs
            .iter()
            .any(|r| r.kind == RunKind::Add && r.text.contains("        ")),
        "Indentation must show as Add, got: {:?}",
        tail_runs
    );
    assert!(
        tail_runs
            .iter()
            .any(|r| r.kind == RunKind::MovedTgt && r.text.contains('[')),
        "Tail must have MovedTgt for '[', got: {:?}",
        tail_runs
    );
    assert!(
        tail_runs
            .iter()
            .any(|r| r.kind == RunKind::MovedTgt && r.text.contains('(')),
        "Tail must have MovedTgt for '(', got: {:?}",
        tail_runs
    );
}

#[test]
fn test_residual_declaration_roles_and_rivals() {
    use super::residual::{declaration_role, has_verbatim_rival};

    // Declarations
    assert_eq!(declaration_role("pub struct Foo {"), Some("struct"));
    assert_eq!(declaration_role("pub(crate) enum Bar {"), Some("enum"));
    assert_eq!(
        declaration_role("export interface Baz {"),
        Some("interface")
    );
    assert_eq!(declaration_role("async fn run()"), Some("fn"));
    assert_eq!(
        declaration_role("pub const MAX: usize = 10;"),
        Some("const")
    );
    assert_eq!(declaration_role("let x = 1;"), None);
    assert_eq!(declaration_role(""), None);

    // Verbatim rivals
    let snapshot = ["    pub enum Side {", "    fn run() {}"];
    assert!(has_verbatim_rival("   ", Some(&snapshot)));
    assert!(has_verbatim_rival("pub enum Side {", Some(&snapshot)));
    assert!(!has_verbatim_rival(
        "pub struct DiffCoord {",
        Some(&snapshot)
    ));
    assert!(!has_verbatim_rival("pub enum Side {", None));
}

#[test]
fn test_normalize_identical_mods_converts_faithful_pair_to_ctx() {
    let h = hunk(vec![]);
    let res = vec![
        row(RowKind::Ctx, "    handle_event(", Some(920), Some(914)),
        row(RowKind::Mod, "    );", Some(923), Some(917)),
        row(RowKind::Ctx, "    assert_eq!(x);", Some(924), Some(921)),
    ];
    let out = pass_normalize_identical_mods(&h, res, &Default::default());
    assert_eq!(
        out[1].kind(),
        RowKind::Ctx,
        "faithful identical Mod must become Ctx"
    );
    assert_eq!(out[1].old_line(), Some(917));
    assert_eq!(out[1].new_line(), Some(923));
}

#[test]
fn test_normalize_identical_mods_keeps_crossed_pair_as_mod() {
    // Miniature of the theme-light-toggle `);` case: a leftover del with a
    // higher old line sits before the identical pair, so no Ctx placement
    // is legal and the pair must stay Mod (never trip the DBC).
    let h = hunk(vec![]);
    let res = vec![
        row(RowKind::Del, "    assert!(", None, Some(918)),
        row(RowKind::Mod, "    );", Some(923), Some(917)),
    ];
    let out = pass_normalize_identical_mods(&h, res, &Default::default());
    assert_eq!(
        out[1].kind(),
        RowKind::Mod,
        "crossed identical pair must stay Mod"
    );
}

#[test]
fn test_normalize_identical_mods_skips_pinned_but_converts_plain() {
    use crate::parse::Spans;
    let h = hunk(vec![]);
    let pinned = Row::Mod {
        old_line: DelLine::new(1, "    };"),
        new_line: AddLine::new(2, "    };"),
        spans: Spans {
            del: vec![],
            add: vec![],
        },
        cached_runs: vec![],
        group: None,
    };
    let res = vec![
        pinned,
        row(RowKind::Mod, "    };", Some(4), Some(3)),
        row(RowKind::Del, "    changed;", None, Some(5)),
    ];
    let pinned_lines: rustc_hash::FxHashSet<u32> = [2].into_iter().collect();
    let out = pass_normalize_identical_mods(&h, res, &pinned_lines);
    assert_eq!(out[0].kind(), RowKind::Mod, "pinned Mod must be untouched");
    assert_eq!(
        out[1].kind(),
        RowKind::Ctx,
        "plain identical Mod must become Ctx"
    );
    assert_eq!(out[2].kind(), RowKind::Del);
}

#[test]
fn test_normalize_identical_mods_skips_pinned_new_lines() {
    // A pinned Mod whose joined del_text equals the add text must stay
    // Mod: absorbed member lines (e.g. opt-2 `win` + `.iter()`) need the
    // paired row to render, and converting it would drop them from the stream.
    use rustc_hash::FxHashSet;
    let h = hunk(vec![]);
    let res = vec![row(RowKind::Mod, "    win.iter()", Some(371), Some(371))];
    let pinned: FxHashSet<u32> = [371].into_iter().collect();
    let out = pass_normalize_identical_mods(&h, res, &pinned);
    assert_eq!(out[0].kind(), RowKind::Mod, "pinned Mod must stay Mod");
}

#[test]
fn test_collapse_two_to_one_emits_peer_mod_and_grouped_del() {
    let rs = lang_profile("rs");
    let h = hunk(vec![
        Row::del(DelLine::new(10, "fn render(&self) -> String {")),
        Row::del(DelLine::new(11, "    return self.name.clone(); }")),
        Row::add(AddLine::new(
            21,
            "fn render(&self) -> String { return self.name.clone(); }",
        )),
    ]);
    let out = collapse_hunk_rows(&h, None, None, rs);
    assert_eq!(
        out.len(),
        2,
        "Expected exactly 2 rows (peer Mod + grouped Del), got: {out:?}"
    );
    match &out[0] {
        Row::Mod {
            old_line,
            new_line,
            group,
            ..
        } => {
            assert_eq!(old_line.num, 10);
            assert_eq!(old_line.text, "fn render(&self) -> String {");
            assert_eq!(new_line.num, 21);
            assert_eq!(
                new_line.text,
                "fn render(&self) -> String { return self.name.clone(); }"
            );
            assert!(matches!(
                group,
                Some(PeerGroup {
                    slot: 0,
                    n: 2,
                    m: 1,
                    ..
                })
            ));
        }
        _ => panic!("Expected Row::Mod at index 0, got {:?}", out[0]),
    }
    match &out[1] {
        Row::Del { line, group, .. } => {
            assert_eq!(line.num, 11);
            assert_eq!(line.text, "    return self.name.clone(); }");
            assert!(matches!(
                group,
                Some(PeerGroup {
                    slot: 1,
                    n: 2,
                    m: 1,
                    ..
                })
            ));
        }
        _ => panic!("Expected Row::Del at index 1, got {:?}", out[1]),
    }
}

#[test]
fn test_lcs_mod_hunk_15_stepwise() {
    let diff = r#"diff --git a/src/lcs/mod.rs b/crates/diffuse-core/src/lcs/mod.rs
--- a/src/lcs/mod.rs
+++ b/crates/diffuse-core/src/lcs/mod.rs
@@ -541,15 +836,39 @@
         matched_chars as f64 / char_len(new_text) as f64
     } else {
         0.0
     };
-    if !has_anchors && ratio < 0.25 {
-        return WordSpans {
+    let res = if !has_anchors && ratio < 0.25 {
+        WordSpans {
             del: vec![(0, char_len(old_text))],
             add: vec![(0, char_len(new_text))],
-        };
-    }
-    WordSpans {
-        del: merge_whitespace_gaps(old_text, spans_from(old_text, &ot, &matched_old)),
-        add: merge_whitespace_gaps(new_text, spans_from(new_text, &nt, &matched_new)),
-    }
+        }
+    } else {
+        WordSpans {
+            del: merge_whitespace_gaps(old_text, spans_from(old_text, &ot, &matched_old)),
+            add: merge_whitespace_gaps(new_text, spans_from(new_text, &nt, &matched_new)),
+        }
+    };
+
+    crate::ensure!(
+        res.del
+            .iter()
+            .all(|&(start, end)| start <= end && end <= char_len(old_text)),
+        "WordSpans del spans must fall within old_text bounds"
+    );
+    crate::ensure!(
+        res.add
+            .iter()
+            .all(|&(start, end)| start <= end && end <= char_len(new_text)),
+        "WordSpans add spans must fall within new_text bounds"
+    );
+    crate::ensure!(
+        res.del.windows(2).all(|w| w[0].1 <= w[1].0),
+        "WordSpans del spans must be non-overlapping and sorted"
+    );
+    crate::ensure!(
+        res.add.windows(2).all(|w| w[0].1 <= w[1].0),
+        "WordSpans add spans must be non-overlapping and sorted"
+    );
+
+    res
 }
"#;
    let files = crate::parse::parse_diff(diff).unwrap();
    assert_eq!(files.len(), 1);
    let hunk = &files[0].hunks[0];
    let profile = lang_profile("rs");
    let c = collapse_hunk_rows(hunk, None, None, profile);
    let mut prev_old = None;
    for (i, r) in c.iter().enumerate() {
        if let Some(ol) = r.old_line() {
            if let Some(prev) = prev_old {
                assert_eq!(
                    ol,
                    prev + 1,
                    "old_line non-stepwise at row {i}: expected {}, got {}",
                    prev + 1,
                    ol
                );
            }
            prev_old = Some(ol);
        }
    }
}

#[test]
fn test_interior_donor_inlining_mod_group_assembly() {
    let rs = lang_profile("rs");
    let h = hunk(vec![
        Row::del(DelLine::new(
            227,
            "                let scrollbar_seek = is_on_scrollbar;",
        )),
        Row::del(DelLine::new(228, "                if scrollbar_seek {")),
        Row::add(AddLine::new(237, "                if is_on_scrollbar {")),
    ]);
    let out = collapse_hunk_rows(&h, None, None, rs);
    assert_eq!(out.len(), 2, "donor deletion plus the seed modification");
    assert_eq!(out[0].kind(), RowKind::Del);
    assert_eq!(out[0].old_line(), Some(227));
    assert_eq!(out[1].kind(), RowKind::Mod);
    assert_eq!(out[1].old_line(), Some(228));
    assert_eq!(out[1].new_line(), Some(237));
    assert!(
        out[0].group().is_some()
            && out[1].group().is_some()
            && out[0].group().map(|g| g.id) == out[1].group().map(|g| g.id),
        "whole-symbol residual conservation must unify 227 and 228/237: {out:?}"
    );
    assert!(
        out[0]
            .cached_runs()
            .iter()
            .any(|(k, t)| *k == RunKind::MovedSrc && t == "is_on_scrollbar"),
        "227 must donate `is_on_scrollbar`: {:?}",
        out[0].cached_runs()
    );
    assert!(
        out[1]
            .cached_runs()
            .iter()
            .any(|(k, t)| *k == RunKind::MovedTgt && t == "is_on_scrollbar"),
        "228/237 must receive `is_on_scrollbar`: {:?}",
        out[1].cached_runs()
    );
    assert!(
        out[1]
            .cached_runs()
            .iter()
            .any(|(k, t)| *k == RunKind::Ctx && t.contains("if ")),
        "228/237 must keep `if ` as Ctx: {:?}",
        out[1].cached_runs()
    );
}

#[test]
fn test_compound_mod_group_closure_reflow_assembly() {
    let rs = diffuse_syntax::registry::lang_profile("rs");
    let h = hunk(vec![
        Row::del(DelLine::new(
            293,
            "                                    let hit =",
        )),
        Row::del(DelLine::new(
            294,
            "                                        |pat: &str| wrapped_glyph_hit(&txt, pat, seg_off, col, cw);",
        )),
        Row::add(AddLine::new(
            288,
            "                                        let hit = |pat: &str| {",
        )),
        Row::add(AddLine::new(
            289,
            "                                            wrapped_glyph_hit(&txt, pat, seg_off, col, cw)",
        )),
        Row::add(AddLine::new(
            290,
            "                                        };",
        )),
    ]);
    let out = collapse_hunk_rows(&h, None, None, rs);
    assert_eq!(
        out.len(),
        3,
        "Expected exactly 3 rows (seed Mod + grouped Mod + grouped Add), got: {out:?}"
    );
    assert_eq!(out[0].kind(), RowKind::Mod);
    assert_eq!(
        (out[0].old_line(), out[0].new_line()),
        (Some(293), Some(288))
    );
    assert!(matches!(
        out[0].group(),
        Some(PeerGroup {
            slot: 0,
            n: 2,
            m: 3,
            ..
        })
    ));
    assert!(
        merged_runs(&out[0])
            .iter()
            .any(|r| r.kind == RunKind::MovedTgt && r.text == "|pat: &str| "),
        "Row 0 must carry MovedTgt '|pat: &str| ', got: {:?}",
        merged_runs(&out[0])
    );

    assert_eq!(out[1].kind(), RowKind::Mod);
    assert_eq!(
        (out[1].old_line(), out[1].new_line()),
        (Some(294), Some(289))
    );
    assert!(matches!(
        out[1].group(),
        Some(PeerGroup {
            slot: 1,
            n: 2,
            m: 3,
            ..
        })
    ));
    assert!(
        merged_runs(&out[1])
            .iter()
            .any(|r| r.kind == RunKind::MovedSrc && r.text == "|pat: &str| "),
        "Row 1 must carry MovedSrc '|pat: &str| ', got: {:?}",
        merged_runs(&out[1])
    );

    assert_eq!(out[2].kind(), RowKind::Add);
    assert_eq!(out[2].new_line(), Some(290));
    assert!(matches!(
        out[2].group(),
        Some(PeerGroup {
            slot: 2,
            n: 2,
            m: 3,
            ..
        })
    ));
}

/// Builds a grouped `Del` member carrying one relocated run.
fn moved_src_member(line: u32, text: &str, moved: &str, group: PeerGroup) -> Row {
    Row::Del {
        line: DelLine::new(line, text),
        spans: crate::parse::Spans::default(),
        cached_runs: vec![(RunKind::MovedSrc, moved.to_string())],
        group: Some(group),
    }
}

/// Builds a grouped `Add` member carrying one relocated run.
fn moved_tgt_member(line: u32, text: &str, moved: &str, group: PeerGroup) -> Row {
    Row::Add {
        line: AddLine::new(line, text),
        spans: crate::parse::Spans::default(),
        cached_runs: vec![(RunKind::MovedTgt, moved.to_string())],
        group: Some(group),
    }
}

/// Builds a plain `Del` row carrying no group.
fn plain_del(line: u32, text: &str) -> Row {
    Row::Del {
        line: DelLine::new(line, text),
        spans: crate::parse::Spans::default(),
        cached_runs: vec![(RunKind::Del, text.to_string())],
        group: None,
    }
}

/// Builds a plain `Add` row carrying no group.
fn plain_add(line: u32, text: &str) -> Row {
    Row::Add {
        line: AddLine::new(line, text),
        spans: crate::parse::Spans::default(),
        cached_runs: vec![(RunKind::Add, text.to_string())],
        group: None,
    }
}

/// Builds a grouped `Del` row that relocates nothing.
fn grouped_del(line: u32, text: &str, group: PeerGroup) -> Row {
    Row::Del {
        line: DelLine::new(line, text),
        spans: crate::parse::Spans::default(),
        cached_runs: vec![(RunKind::Del, text.to_string())],
        group: Some(group),
    }
}

/// Builds a grouped `Add` row that relocates nothing.
fn grouped_add(line: u32, text: &str, group: PeerGroup) -> Row {
    Row::Add {
        line: AddLine::new(line, text),
        spans: crate::parse::Spans::default(),
        cached_runs: vec![(RunKind::Add, text.to_string())],
        group: Some(group),
    }
}

#[test]
fn test_recalibrate_dissolves_group_without_relocated_text() {
    let group = |slot| PeerGroup {
        id: GroupId(4),
        slot,
        slots: 2,
        n: 2,
        m: 2,
    };
    let mut rows = vec![
        Row::Mod {
            old_line: DelLine::new(10, "let a = 1;"),
            new_line: AddLine::new(10, "let a = 2;"),
            spans: crate::parse::Spans::default(),
            cached_runs: vec![
                (RunKind::Ctx, "let a = ".to_string()),
                (RunKind::Del, "1".to_string()),
                (RunKind::Add, "2".to_string()),
            ],
            group: Some(group(0)),
        },
        Row::Add {
            line: AddLine::new(11, "let b = 3;"),
            spans: crate::parse::Spans::default(),
            cached_runs: vec![(RunKind::Add, "let b = 3;".to_string())],
            group: Some(group(1)),
        },
    ];

    normalize::recalibrate_peer_groups(&mut rows);

    assert_eq!(
        rows[0].group(),
        None,
        "a rewritten Mod with no relocated text is not a peer group"
    );
    assert_eq!(rows[1].group(), None, "nor are its pure-Add siblings");
    assert_eq!(rows[0].kind(), RowKind::Mod, "the row itself is preserved");
}

#[test]
fn test_recalibrate_keeps_group_witnessed_only_by_whole_row_moves() {
    // A relocated block carries no word-level runs: its evidence is the move
    // rows themselves, so a two-slot 1-to-1 formation must survive.
    let group = |slot| PeerGroup {
        id: GroupId(11),
        slot,
        slots: 2,
        n: 1,
        m: 1,
    };
    let mut rows = vec![
        Row::MovSrc {
            line: DelLine::new(30, "let a = 1;"),
            spans: crate::parse::Spans::default(),
            cached_runs: Vec::new(),
            group: Some(group(0)),
        },
        Row::MovTgt {
            line: AddLine::new(70, "let a = 1;"),
            spans: crate::parse::Spans::default(),
            cached_runs: Vec::new(),
            group: Some(group(1)),
        },
    ];

    normalize::recalibrate_peer_groups(&mut rows);

    assert_eq!(
        rows[0].group(),
        Some(PeerGroup {
            id: GroupId(11),
            slot: 0,
            slots: 2,
            n: 1,
            m: 1
        }),
        "whole-row moves need no word-level runs to witness a formation"
    );
    assert_eq!(
        rows[1].group(),
        Some(PeerGroup {
            id: GroupId(11),
            slot: 1,
            slots: 2,
            n: 1,
            m: 1
        })
    );
    assert_eq!(rows[0].kind(), RowKind::Mov, "the move rows stay intact");
    assert_eq!(rows[1].kind(), RowKind::Mov);
}

#[test]
fn test_recalibrate_keeps_ctx_anchor_inside_formation() {
    // A context row is an anchor, not a boundary: it occupies one slot on each
    // side and keeps holding the changes around it together.
    let group = |slot| PeerGroup {
        id: GroupId(13),
        slot,
        slots: 3,
        n: 3,
        m: 3,
    };
    let mut rows = vec![
        moved_src_member(40, "let a = moved;", "moved", group(0)),
        Row::Ctx {
            line: CtxLine::new(41, 80, "    }"),
            group: Some(group(1)),
        },
        moved_tgt_member(90, "let a = moved;", "moved", group(2)),
    ];

    normalize::recalibrate_peer_groups(&mut rows);

    let expected = |slot| PeerGroup {
        id: GroupId(13),
        slot,
        slots: 3,
        n: 2,
        m: 2,
    };
    assert_eq!(
        rows[1].group(),
        Some(expected(1)),
        "the context anchor stays a member of the formation"
    );
    assert_eq!(rows[1].kind(), RowKind::Ctx, "it remains context");
    assert_eq!(rows[0].group(), Some(expected(0)));
    assert_eq!(rows[2].group(), Some(expected(2)));
}

#[test]
fn test_recalibrate_dissolves_lone_ctx_anchor() {
    // A formation that is nothing but one context slot carries no relocation.
    let mut rows = vec![Row::Ctx {
        line: CtxLine::new(5, 6, "    }"),
        group: Some(PeerGroup {
            id: GroupId(14),
            slot: 0,
            slots: 1,
            n: 1,
            m: 1,
        }),
    }];

    normalize::recalibrate_peer_groups(&mut rows);

    assert_eq!(rows[0].group(), None);
    assert_eq!(rows[0].kind(), RowKind::Ctx);
}

#[test]
fn test_swap_mod_to_ctx_preserves_peer_group() {
    // Converting an identical Mod to context is a kind change within the same
    // slot, so the formation membership travels with it.
    let group = PeerGroup {
        id: GroupId(21),
        slot: 3,
        slots: 4,
        n: 3,
        m: 4,
    };
    let mut row = Row::Mod {
        old_line: DelLine::new(10, "    }"),
        new_line: AddLine::new(20, "    }"),
        spans: crate::parse::Spans::default(),
        cached_runs: Vec::new(),
        group: Some(group),
    };

    let original = normalize::swap_mod_to_ctx(&mut row).expect("identical mod converts to context");

    assert_eq!(original.group(), Some(group), "the replaced row is the Mod");
    assert!(matches!(row, Row::Ctx { .. }), "the slot becomes context");
    assert_eq!(row.group(), Some(group), "the anchor keeps its formation");
}

#[test]
fn test_recalibrate_keeps_group_without_mod_anchor() {
    let group = |slot| PeerGroup {
        id: GroupId(7),
        slot,
        slots: 4,
        n: 4,
        m: 5,
    };
    let mut rows = vec![
        moved_src_member(20, "let x = shared;", "shared", group(0)),
        moved_src_member(21, "let y = moved;", "moved", group(1)),
        moved_tgt_member(20, "let a = shared;", "shared", group(2)),
        moved_tgt_member(21, "let b = moved;", "moved", group(3)),
    ];

    normalize::recalibrate_peer_groups(&mut rows);

    let expected = PeerGroup {
        id: GroupId(7),
        slot: 0,
        slots: 4,
        n: 2,
        m: 2,
    };
    for (slot, row) in rows.iter().enumerate() {
        assert_eq!(
            row.group(),
            Some(PeerGroup { slot, ..expected }),
            "relocated text needs no Mod anchor; slots and counts are recomputed"
        );
    }
}

#[test]
fn test_recalibrate_split_renumbers_slots_and_recounts() {
    let stale = |slot| PeerGroup {
        id: GroupId(9),
        slot,
        slots: 9,
        n: 4,
        m: 4,
    };
    let mut rows = vec![
        moved_src_member(30, "a shared b", "shared", stale(0)),
        moved_src_member(31, "a other b", "other", stale(1)),
        moved_tgt_member(30, "c shared d", "shared", stale(2)),
        moved_tgt_member(31, "c other d", "other", stale(3)),
        Row::ctx(CtxLine::new(32, 32, "    between();")),
        moved_src_member(33, "e third f", "third", stale(5)),
        moved_src_member(34, "e fourth f", "fourth", stale(6)),
        moved_tgt_member(33, "g third h", "third", stale(8)),
        moved_tgt_member(34, "g fourth h", "fourth", stale(9)),
    ];

    normalize::recalibrate_peer_groups(&mut rows);

    for (slot, row) in rows[..4].iter().enumerate() {
        assert_eq!(
            row.group(),
            Some(PeerGroup {
                id: GroupId(9),
                slot,
                slots: 4,
                n: 2,
                m: 2,
            }),
            "first fragment keeps its id but restarts slots and counts"
        );
    }
    assert_eq!(rows[4].group(), None, "the interrupting Ctx stays plain");
    for (slot, row) in rows[5..].iter().enumerate() {
        assert_eq!(
            row.group(),
            Some(PeerGroup {
                id: GroupId(10),
                slot,
                slots: 4,
                n: 2,
                m: 2,
            }),
            "a split fragment is a new formation with its own id and slots"
        );
    }
}

#[test]
fn test_recalibrate_same_slot_pair_dissolves_to_plain_mod() {
    let group = PeerGroup {
        id: GroupId(3),
        slot: 0,
        slots: 1,
        n: 1,
        m: 1,
    };
    let mut rows = vec![Row::Mod {
        old_line: DelLine::new(5, "let a = 1;"),
        new_line: AddLine::new(5, "let a = 2;"),
        spans: crate::parse::Spans::default(),
        cached_runs: vec![
            (RunKind::Ctx, "let a = ".to_string()),
            (RunKind::Del, "1".to_string()),
            (RunKind::Add, "2".to_string()),
        ],
        group: Some(group),
    }];

    normalize::recalibrate_peer_groups(&mut rows);

    assert_eq!(rows.len(), 1, "the modification stays one row");
    assert_eq!(rows[0].kind(), RowKind::Mod);
    assert_eq!(rows[0].group(), None, "a same-slot pair is just a Mod");
}

#[test]
fn test_recalibrate_same_slot_moved_pair_dissolves_to_plain_mod() {
    // A single row can carry relocated runs, but one slot is a modification,
    // not a transition between rows.
    let mut rows = vec![Row::Mod {
        old_line: DelLine::new(5, "let a = 1;"),
        new_line: AddLine::new(5, "let b = 2;"),
        spans: crate::parse::Spans::default(),
        cached_runs: vec![
            (RunKind::MovedSrc, "a".to_string()),
            (RunKind::MovedTgt, "b".to_string()),
        ],
        group: Some(PeerGroup {
            id: GroupId(13),
            slot: 0,
            slots: 1,
            n: 1,
            m: 1,
        }),
    }];

    normalize::recalibrate_peer_groups(&mut rows);

    assert_eq!(rows.len(), 1, "the row itself is preserved");
    assert_eq!(rows[0].kind(), RowKind::Mod);
    assert_eq!(
        rows[0].group(),
        None,
        "relocated text inside one slot is still just a Mod"
    );
}

#[test]
fn test_recalibrate_two_slot_pair_with_moves_keeps_group() {
    let group = |slot| PeerGroup {
        id: GroupId(6),
        slot,
        slots: 2,
        n: 1,
        m: 1,
    };
    let mut rows = vec![
        moved_src_member(20, "a shared", "shared", group(0)),
        moved_tgt_member(20, "b shared", "shared", group(1)),
    ];

    normalize::recalibrate_peer_groups(&mut rows);

    assert_eq!(
        rows[0].group(),
        Some(PeerGroup {
            id: GroupId(6),
            slot: 0,
            slots: 2,
            n: 1,
            m: 1,
        })
    );
    assert_eq!(
        rows[1].group(),
        Some(PeerGroup {
            id: GroupId(6),
            slot: 1,
            slots: 2,
            n: 1,
            m: 1,
        }),
        "a two-slot pair that observes relocated text is a real transition"
    );
}

#[test]
fn test_recalibrate_two_slot_pair_without_moves_dissolves_to_del_then_add() {
    let group = |slot| PeerGroup {
        id: GroupId(8),
        slot,
        slots: 2,
        n: 1,
        m: 1,
    };
    let mut rows = vec![
        grouped_del(5, "let a = 1;", group(0)),
        grouped_add(5, "let a = 2;", group(1)),
    ];

    normalize::recalibrate_peer_groups(&mut rows);

    assert_eq!(
        rows.len(),
        2,
        "nothing is shared, so the pair stays two independent rows"
    );
    let kinds: Vec<RowKind> = rows.iter().map(Row::kind).collect();
    assert_eq!(kinds, vec![RowKind::Del, RowKind::Add]);
    assert_eq!(rows[0].old_line(), Some(5));
    assert_eq!(rows[1].new_line(), Some(5));
    assert!(rows.iter().all(|r| r.group().is_none()));
}

#[test]
fn test_recalibrate_dissolved_fragment_merges_into_surrounding_run() {
    let pair = |slot| PeerGroup {
        id: GroupId(12),
        slot,
        slots: 2,
        n: 1,
        m: 1,
    };
    let mut rows = vec![
        Row::ctx(CtxLine::new(3, 3, "before")),
        plain_del(4, "old a"),
        plain_del(5, "old b"),
        grouped_add(6, "new a", pair(0)),
        grouped_del(7, "old c", pair(1)),
        plain_add(8, "new b"),
        plain_add(9, "new c"),
        Row::Mod {
            old_line: DelLine::new(10, "tail"),
            new_line: AddLine::new(10, "tail"),
            spans: crate::parse::Spans::default(),
            cached_runs: vec![(RunKind::Ctx, "tail".to_string())],
            group: None,
        },
    ];

    normalize::recalibrate_peer_groups(&mut rows);

    let kinds: Vec<RowKind> = rows.iter().map(Row::kind).collect();
    assert_eq!(
        kinds,
        vec![
            RowKind::Ctx,
            RowKind::Del,
            RowKind::Del,
            RowKind::Del,
            RowKind::Add,
            RowKind::Add,
            RowKind::Add,
            RowKind::Mod,
        ],
        "the dissolved pair is folded into one run with its neighbours"
    );
    let old_lines: Vec<u32> = rows.iter().filter_map(Row::old_line).collect();
    let new_lines: Vec<u32> = rows.iter().filter_map(Row::new_line).collect();
    assert_eq!(old_lines, vec![3, 4, 5, 7, 10], "deletions stay ascending");
    assert_eq!(new_lines, vec![3, 6, 8, 9, 10], "additions stay ascending");
    assert!(rows.iter().all(|r| r.group().is_none()));
}

#[test]
fn test_recalibrate_dissolved_rows_reset_to_context_order() {
    let group = |slot| PeerGroup {
        id: GroupId(11),
        slot,
        slots: 3,
        n: 1,
        m: 2,
    };
    let mut rows = vec![
        grouped_add(6, "second", group(0)),
        grouped_del(5, "first", group(1)),
        grouped_add(7, "third", group(2)),
    ];

    normalize::recalibrate_peer_groups(&mut rows);

    let kinds: Vec<RowKind> = rows.iter().map(Row::kind).collect();
    assert_eq!(
        kinds,
        vec![RowKind::Del, RowKind::Add, RowKind::Add],
        "dissolved rows are reset to the surrounding deletion-then-addition order"
    );
    assert!(rows.iter().all(|r| r.group().is_none()));
}

/// Long insertion runs must not manufacture formations. Twelve inserted lines
/// push `cargo install …` eleven rows down the diagonal, yet its deleted
/// partner is accounted for in full by `"${CARGO[@]}" install …`, and the
/// indented `echo …` is likewise a complete explanation of its deleted twin.
/// Both pair as plain modifications; everything the pairing leaves over stays
/// a plain deletion or addition, with no formation to justify.
#[test]
fn long_insertion_run_pairs_mods_instead_of_forming_a_group() {
    let h = hunk(vec![
        row(
            RowKind::Del,
            "  cargo \"+$TOOLCHAIN\" install --locked --path crates/diffuse --force \"$@\"",
            None,
            Some(10),
        ),
        row(RowKind::Del, "else", None, Some(11)),
        row(
            RowKind::Del,
            "  cargo install --locked --path crates/diffuse --force \"$@\"",
            None,
            Some(12),
        ),
        row(RowKind::Del, "fi", None, Some(13)),
        row(
            RowKind::Del,
            "echo \"diffuse binary installed to $(which diffuse)\"",
            None,
            Some(14),
        ),
        row(RowKind::Del, "", None, Some(15)),
        row(
            RowKind::Del,
            "if [ -f \"extension/pi/scripts/install.sh\" ]; then",
            None,
            Some(16),
        ),
        row(
            RowKind::Del,
            "  PROFILE=release ./extension/pi/scripts/install.sh",
            None,
            Some(17),
        ),
        row(
            RowKind::Add,
            "  CARGO=(cargo \"+$TOOLCHAIN\")",
            Some(18),
            None,
        ),
        row(RowKind::Add, "fi", Some(19), None),
        row(RowKind::Add, "", Some(20), None),
        row(
            RowKind::Add,
            "# diffuse-harvest is opt-in: the default install ships only the diffuse CLI.",
            Some(21),
            None,
        ),
        row(RowKind::Add, "BINS=(--bin diffuse)", Some(22), None),
        row(
            RowKind::Add,
            "if [ \"${INSTALL_HARVEST:-}\" = \"1\" ]; then",
            Some(23),
            None,
        ),
        row(
            RowKind::Add,
            "  BINS+=(--bin diffuse-harvest)",
            Some(24),
            None,
        ),
        row(RowKind::Add, "fi", Some(25), None),
        row(RowKind::Add, "", Some(26), None),
        row(
            RowKind::Add,
            "PROFILE=\"${PROFILE:-release}\"",
            Some(27),
            None,
        ),
        row(
            RowKind::Add,
            "if [ \"$PROFILE\" = \"dev\" ]; then",
            Some(28),
            None,
        ),
        row(
            RowKind::Add,
            "  \"${CARGO[@]}\" install --locked --debug --path crates/diffuse \"${BINS[@]}\" --force \"$@\"",
            Some(29),
            None,
        ),
        row(
            RowKind::Add,
            "  echo \"diffuse binary installed to $(which diffuse) (dev)\"",
            Some(30),
            None,
        ),
        row(RowKind::Add, "else", Some(31), None),
        row(
            RowKind::Add,
            "  \"${CARGO[@]}\" install --locked --path crates/diffuse \"${BINS[@]}\" --force \"$@\"",
            Some(32),
            None,
        ),
        row(
            RowKind::Add,
            "  echo \"diffuse binary installed to $(which diffuse)\"",
            Some(33),
            None,
        ),
    ]);
    let c = collapse_hunk_rows(&h, None, None, None);

    assert!(
        c.iter().all(|r| r.group().is_none()),
        "no formation is invented for text the pairing explains: {c:#?}"
    );
    let mods: Vec<(Option<u32>, Option<u32>)> = c
        .iter()
        .filter(|r| r.kind() == RowKind::Mod)
        .map(|r| (r.old_line(), r.new_line()))
        .collect();
    assert_eq!(
        mods,
        vec![
            (Some(10), Some(29)),
            (Some(12), Some(32)),
            (Some(14), Some(33))
        ],
        "each completely explained deletion pairs with its explanation: {c:#?}"
    );
    let dels: Vec<Option<u32>> = c
        .iter()
        .filter(|r| r.kind() == RowKind::Del)
        .map(Row::old_line)
        .collect();
    assert_eq!(
        dels,
        vec![Some(13), Some(15), Some(16), Some(17)],
        "unexplained deletions stay plain and ungrouped: {c:#?}"
    );
}

#[test]
fn test_collapse_hunk_doc_comment_partial_truncation() {
    let rs = diffuse_syntax::registry::lang_profile("rs");
    let h = Hunk {
        old_start: 3,
        old_count: 5,
        new_start: 3,
        new_count: 3,
        section: String::new(),
        above_ctx: 1,
        below_ctx: 1,
        rows: vec![
            Row::ctx(CtxLine::new(3, 3, "//! Context above")),
            Row::del(DelLine::new(
                4,
                "//! run UNCHANGED on top. The target: the frozen `mirage-2025-08` wire,",
            )),
            Row::del(DelLine::new(
                5,
                "//! byte-identical; other corpora are allowed drift while the DP replaces",
            )),
            Row::del(DelLine::new(6, "//! the greedy heuristics.")),
            Row::add(AddLine::new(4, "//! run UNCHANGED on top.")),
            Row::ctx(CtxLine::new(7, 5, "//! Context below")),
        ],
    };
    let collapsed = collapse_hunk_rows(&h, None, None, rs);
    assert_eq!(collapsed.len(), 5);
    assert!(matches!(collapsed[0], Row::Ctx { .. }));
    assert!(matches!(collapsed[1], Row::Mod { .. }));
    assert_eq!(collapsed[1].text(), "//! run UNCHANGED on top.");
    assert_eq!(collapsed[1].old_line(), Some(4));
    assert_eq!(collapsed[1].new_line(), Some(4));
    assert!(matches!(collapsed[2], Row::Del { .. }));
    assert!(matches!(collapsed[3], Row::Del { .. }));
    assert!(matches!(collapsed[4], Row::Ctx { .. }));
}

#[test]
fn test_expansion_companion_adds_receive_donor_spans() {
    let rs = diffuse_syntax::registry::lang_profile("rs");
    let h = Hunk {
        old_start: 53,
        old_count: 1,
        new_start: 53,
        new_count: 4,
        section: String::new(),
        rows: vec![
            Row::del(DelLine::new(
                53,
                "    syntax::prelude::{CloseDelimiter, first_ascii_word},",
            )),
            Row::add(AddLine::new(53, "    syntax::{")),
            Row::add(AddLine::new(
                54,
                "        prelude::{CloseDelimiter, first_ascii_word},",
            )),
            Row::add(AddLine::new(55, "        profile::LangProfile,")),
            Row::add(AddLine::new(56, "    },")),
        ],
        above_ctx: 0,
        below_ctx: 0,
    };

    let collapsed = collapse_hunk_rows(&h, None, None, rs);
    assert_eq!(collapsed.len(), 4);
    let anchor = collapsed
        .iter()
        .find_map(|row| match row {
            Row::Mod {
                old_line,
                new_line,
                spans,
                ..
            } if new_line.text.starts_with("        prelude::") => {
                Some((old_line, new_line, spans))
            }
            _ => None,
        })
        .expect("anchor Mod for the donor line");
    assert_eq!(
        anchor.0.text,
        "    syntax::prelude::{CloseDelimiter, first_ascii_word},"
    );
    assert!(
        !anchor.2.add.contains(&(0, anchor.1.text.len())),
        "the shared continuation must not be marked as a wholesale addition"
    );
    match &collapsed[0] {
        Row::Add {
            line,
            cached_runs,
            group,
            ..
        } => {
            assert_eq!(line.text, "    syntax::{");
            assert!(
                group.is_some(),
                "the head addition belongs to the formation"
            );
            assert!(
                cached_runs
                    .iter()
                    .any(|(kind, text)| *kind == crate::merge::RunKind::MovedTgt
                        && text == "syntax::"),
                "the head must carry the relocated prefix, got: {cached_runs:?}"
            );
        }
        other => panic!("Expected grouped Add for prefix row, got {:?}", other),
    }
}

/// Phase 6.1: a distant candidate without shared salient content stays plain
/// `Del`/`Add`, and a weak distant candidate cannot displace stronger local
/// correspondences across an intervening gap.
#[test]
fn far_pair_requires_evidence_that_outbids_the_gap() {
    let rs = diffuse_syntax::registry::lang_profile("rs");

    // 1. Long jump with no shared salient content stays Del/Add with no group.
    let unrelated = hunk(vec![
        row(
            RowKind::Del,
            "    let old_metric = compute_latency(samples);",
            None,
            Some(10),
        ),
        row(
            RowKind::Add,
            "    tracing::info!(\"starting background sync\");",
            Some(10),
            None,
        ),
        row(
            RowKind::Add,
            "    let cache_dir = resolve_cache_path();",
            Some(11),
            None,
        ),
        row(
            RowKind::Add,
            "    let manifest = load_workspace_manifest();",
            Some(12),
            None,
        ),
        row(
            RowKind::Add,
            "    let renderer = build_terminal_surface();",
            Some(13),
            None,
        ),
        row(
            RowKind::Add,
            "    let result = dispatch_user_action(event);",
            Some(14),
            None,
        ),
    ]);
    let collapsed = collapse_hunk_rows(&unrelated, None, None, rs);
    assert!(
        collapsed.iter().all(|r| r.kind() != RowKind::Mod),
        "distant lines without shared salient content must stay Del/Add: {collapsed:#?}"
    );
    assert!(collapsed.iter().all(|r| r.group().is_none()));

    // 2. A weak distant candidate (sharing only a short identifier across six
    //    intervening matched lines) cannot outbid the local path's
    //    correspondences.
    let competing = hunk(vec![
        row(RowKind::Del, "    foo(alpha);", None, Some(1)),
        row(RowKind::Del, "    let stable_one = 100;", None, Some(2)),
        row(RowKind::Del, "    let stable_two = 200;", None, Some(3)),
        row(RowKind::Del, "    let stable_three = 300;", None, Some(4)),
        row(RowKind::Del, "    let stable_four = 400;", None, Some(5)),
        row(RowKind::Add, "    let stable_one = 101;", Some(1), None),
        row(RowKind::Add, "    let stable_two = 201;", Some(2), None),
        row(RowKind::Add, "    let stable_three = 301;", Some(3), None),
        row(RowKind::Add, "    let stable_four = 401;", Some(4), None),
        row(RowKind::Add, "    bar(alpha, zzz);", Some(5), None),
    ]);
    let out = collapse_hunk_rows(&competing, None, None, rs);
    let mods: Vec<(Option<u32>, Option<u32>)> = out
        .iter()
        .filter(|r| r.kind() == RowKind::Mod)
        .map(|r| (r.old_line(), r.new_line()))
        .collect();
    assert_eq!(
        mods,
        vec![
            (Some(2), Some(1)),
            (Some(3), Some(2)),
            (Some(4), Some(3)),
            (Some(5), Some(4)),
        ],
        "local correspondences must beat the distant weak jump: {out:#?}"
    );
    assert!(
        out.iter()
            .any(|r| r.kind() == RowKind::Del && r.old_line() == Some(1)),
        "outbid old row stays Del"
    );
    assert!(
        out.iter()
            .any(|r| r.kind() == RowKind::Add && r.new_line() == Some(5)),
        "outbid new row stays Add"
    );
}

/// Phase 1.6 (3): an open continuation line (`=`, `=>`, `->`) whose following
/// line shares no salient tokens with the deleted line stays a plain `Add`,
/// rather than being forced into a formation.
#[test]
fn open_continuation_without_shared_tokens_stays_plain() {
    let rs = diffuse_syntax::registry::lang_profile("rs");
    let h = hunk(vec![
        row(
            RowKind::Del,
            "    let target = compute_previous_value(old_arg);",
            None,
            Some(10),
        ),
        row(RowKind::Add, "    let target =", Some(10), None),
        row(
            RowKind::Add,
            "        derive_replacement_metric(fresh_input);",
            Some(11),
            None,
        ),
    ]);
    let out = collapse_hunk_rows(&h, None, None, rs);
    assert_eq!(out.len(), 2, "expected Mod + plain Add: {out:#?}");
    assert_eq!(out[0].kind(), RowKind::Mod);
    assert_eq!(out[1].kind(), RowKind::Add);
    assert!(
        out.iter().all(|r| r.group().is_none()),
        "open continuation with no shared tokens must not force a formation: {out:#?}"
    );
}

/// Phase 3.3 reference fixture 1 (`scrollbar-grab-drag`, `command.rs`):
/// `MouseScrollUp(usize),` expanded into a struct variant renders as a 1x5
/// formation with the `Mod` first, four `Add` rows, and the trailing comma
/// relocated (`MovedSrc` -> `MovedTgt`).
#[test]
fn scrollbar_mouse_scroll_up_expansion_types_relocated_comma() {
    let rs = diffuse_syntax::registry::lang_profile("rs");
    let h = hunk(vec![
        row(RowKind::Del, "    MouseScrollUp(usize),", None, Some(74)),
        row(RowKind::Add, "    MouseScrollUp {", Some(74), None),
        row(RowKind::Add, "        n: usize,", Some(75), None),
        row(RowKind::Add, "        row: usize,", Some(76), None),
        row(RowKind::Add, "        col: usize,", Some(77), None),
        row(RowKind::Add, "    },", Some(78), None),
    ]);
    let out = collapse_hunk_rows(&h, None, None, rs);
    assert_eq!(out.len(), 5, "expected 1x5 formation: {out:#?}");
    assert_eq!(out[0].kind(), RowKind::Mod);
    for (slot, r) in out.iter().enumerate() {
        if slot > 0 {
            assert_eq!(r.kind(), RowKind::Add);
        }
        let g = r.group().expect("every row belongs to 1x5 formation");
        assert_eq!((g.slot, g.n, g.m), (slot, 1, 5));
    }
    assert!(
        out[0]
            .cached_runs()
            .iter()
            .any(|(k, t)| *k == crate::merge::RunKind::MovedSrc && t == ","),
        "trailing comma must be typed MovedSrc on slot 0: {:?}",
        out[0].cached_runs()
    );
    assert!(
        out[4]
            .cached_runs()
            .iter()
            .any(|(k, t)| *k == crate::merge::RunKind::MovedTgt && t == ","),
        "trailing comma must be typed MovedTgt on slot 4: {:?}",
        out[4].cached_runs()
    );
    assert_peer_group_invariants(&out);
}

/// Phase 3.3 reference fixture 2 (`scrollbar-grab-drag`, `event.rs`):
/// `MouseScrollDown(3)` rewritten to `MouseScrollDown { n: 3, row, col }`
/// renders as a single ungrouped `Mod` carrying `n: 3` as filled text.
#[test]
fn scrollbar_mouse_scroll_down_call_stays_ungrouped_mod() {
    let rs = diffuse_syntax::registry::lang_profile("rs");
    let h = hunk(vec![
        row(
            RowKind::Del,
            "            state.execute(TuiCommand::MouseScrollDown(3));",
            None,
            Some(330),
        ),
        row(
            RowKind::Add,
            "            state.execute(TuiCommand::MouseScrollDown { n: 3, row, col });",
            Some(332),
            None,
        ),
    ]);
    let out = collapse_hunk_rows(&h, None, None, rs);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].kind(), RowKind::Mod);
    assert_eq!(out[0].group(), None);
    let added: String = out[0]
        .cached_runs()
        .iter()
        .filter(|(k, _)| *k == crate::merge::RunKind::Add)
        .map(|(_, t)| t.as_str())
        .collect();
    assert!(
        added.contains("n: 3") && added.contains("row") && added.contains("col"),
        "struct fields must be filled in the single Mod: {:?}",
        out[0].cached_runs()
    );
}

#[test]
fn param_expansion_keeps_coupled_types_and_blocks_repeated_type_scavenging() {
    let rs = diffuse_syntax::registry::lang_profile("rs");

    for ty in ["usize", "ScrollPx"] {
        let h = hunk(vec![
            row(
                RowKind::Del,
                &format!(
                    "    pub(crate) fn scrollbar_scroll_for_row(track_h: {ty}, max_scroll: {ty}, row: {ty}) -> {ty} {{"
                ),
                None,
                Some(295),
            ),
            row(
                RowKind::Add,
                "    pub(crate) fn scrollbar_scroll_for_row(",
                Some(362),
                None,
            ),
            row(
                RowKind::Add,
                &format!("        track_h: {ty},"),
                Some(363),
                None,
            ),
            row(RowKind::Add, &format!("        vh: {ty},"), Some(364), None),
            row(
                RowKind::Add,
                &format!("        total_vis_lines: {ty},"),
                Some(365),
                None,
            ),
            row(
                RowKind::Add,
                &format!("        header_vis: {ty},"),
                Some(366),
                None,
            ),
            row(
                RowKind::Add,
                &format!("        row: {ty},"),
                Some(367),
                None,
            ),
            row(RowKind::Add, &format!("    ) -> {ty} {{"), Some(368), None),
        ]);
        let out = collapse_hunk_rows(&h, None, None, rs);
        assert_eq!(out.len(), 7, "type={ty}");

        // Head row keeps `max_scroll: <ty>, ` deleted (not scavenged).
        let del_text: String = out[0]
            .cached_runs()
            .iter()
            .filter(|(k, _)| *k == crate::merge::RunKind::Del)
            .map(|(_, t)| t.as_str())
            .collect();
        assert_eq!(
            del_text,
            format!(" max_scroll: {ty}, "),
            "deleted param must keep its coupled type deleted (type={ty}): {:?}",
            out[0].cached_runs()
        );

        // `track_h: <ty>,` moves intact (no filled `<ty>,`).
        let moved_363: String = out[1]
            .cached_runs()
            .iter()
            .filter(|(k, _)| *k == crate::merge::RunKind::MovedTgt)
            .map(|(_, t)| t.as_str())
            .collect();
        assert_eq!(
            moved_363,
            format!("track_h: {ty},"),
            "track_h and its type must move together (type={ty}): {:?}",
            out[1].cached_runs()
        );

        // Brand-new params (`vh`, `total_vis_lines`, `header_vis`) stay 100%
        // pure Add.
        for idx in [2, 3, 4] {
            assert!(
                out[idx]
                    .cached_runs()
                    .iter()
                    .all(|(k, _)| *k == crate::merge::RunKind::Add),
                "added param slot {idx} must not scavenge `{ty}`: {:?}",
                out[idx].cached_runs()
            );
        }

        // `row: <ty>` and `) -> <ty> {` move intact.
        let moved_367: String = out[5]
            .cached_runs()
            .iter()
            .filter(|(k, _)| *k == crate::merge::RunKind::MovedTgt)
            .map(|(_, t)| t.as_str())
            .collect();
        assert_eq!(moved_367, format!("row: {ty}"), "type={ty}");

        let moved_368: String = out[6]
            .cached_runs()
            .iter()
            .filter(|(k, _)| *k == crate::merge::RunKind::MovedTgt)
            .map(|(_, t)| t.as_str())
            .collect();
        assert_eq!(moved_368, format!(") -> {ty} {{"), "type={ty}");
        assert_peer_group_invariants(&out);
    }

    // Unique 1-to-1 user-defined type still moves when a parameter is renamed.
    let unique_h = hunk(vec![
        row(
            RowKind::Del,
            "fn f(old_name: MyUniqueWidget, keep: usize) {",
            None,
            Some(1),
        ),
        row(RowKind::Add, "fn f(", Some(1), None),
        row(RowKind::Add, "    new_name: MyUniqueWidget,", Some(2), None),
        row(RowKind::Add, "    keep: usize,", Some(3), None),
        row(RowKind::Add, ") {", Some(4), None),
    ]);
    let unique_out = collapse_hunk_rows(&unique_h, None, None, rs);
    assert!(
        unique_out[1]
            .cached_runs()
            .iter()
            .any(|(k, t)| *k == crate::merge::RunKind::MovedTgt && t.contains("MyUniqueWidget")),
        "unique 1-to-1 user type must still move: {:?}",
        unique_out[1].cached_runs()
    );
}
