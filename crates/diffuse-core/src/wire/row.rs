//! Structured Row & Tuple Serialization Schema.
//!
//! Compact array-tuple encoding for rows (`[kind, old_line, new_line, runs,
//! flags?]`), span derivation, and conversion back to structural AST `Row`
//! nodes.

use std::{fmt, ops::Not};

use serde::{Deserialize, Serialize};

use super::{MovSide, OutputRun, runs_new_text, runs_old_text};
use crate::{
    merge::RunKind,
    parse::{AddLine, CtxLine, DelLine, PeerGroup, Row, RowKind, Spans},
};

#[derive(Serialize)]
struct OutputRowWireRef<'a> {
    t: &'static str,
    k: RowKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    ol: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    nl: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    r: Option<super::run::BatchedRunsRef<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ms: Option<MovSide>,
    #[serde(skip_serializing_if = "Not::not")]
    ws: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    g: Option<PeerGroup>,
}

#[derive(Deserialize)]
struct OutputRowWireDe {
    #[serde(rename = "t", default)]
    _t: Option<String>,
    k: RowKind,
    #[serde(default)]
    ol: Option<u32>,
    #[serde(default)]
    nl: Option<u32>,
    #[serde(default)]
    r: Option<super::run::BatchedRuns>,
    #[serde(default)]
    ms: Option<MovSide>,
    #[serde(default)]
    ws: bool,
    #[serde(default)]
    g: Option<PeerGroup>,
}

/// A row in the wire-contract output: the collapse row + its merged token runs.
///
/// Serialized as a single-letter keyed dictionary:
/// `{"t": "row", "k": "ctx", "ol"?: 17, "nl"?: 18, "r"?: [[" ", ...]], ...}`.
#[derive(Clone, PartialEq, Eq, Debug, Hash)]
pub struct OutputRow {
    pub kind: RowKind,
    pub mov_side: Option<MovSide>,
    pub new_line: Option<u32>,
    pub old_line: Option<u32>,
    pub runs: Vec<OutputRun>,
    pub wholesale: bool,
    pub group: Option<PeerGroup>,
}

impl OutputRow {
    pub fn reverse(mut self) -> Self {
        self.kind = self.kind.reverse();
        self.mov_side = self.mov_side.map(|s| match s {
            MovSide::Src => MovSide::Tgt,
            MovSide::Tgt => MovSide::Src,
        });
        std::mem::swap(&mut self.new_line, &mut self.old_line);
        self.runs = self.runs.into_iter().map(OutputRun::reverse).collect();
        self.group = self.group.map(PeerGroup::reverse);
        self
    }

    #[inline]
    pub fn reconstruct(&self) -> Row {
        self.into()
    }

    /// Whether this row belongs to an N -> M peer reflow group.
    #[inline]
    pub fn is_peer(&self) -> bool {
        self.group.is_some()
    }

    /// Whether this row carries any non-context edit runs (for example, an
    /// indentation-only `Ctx` row carrying leading `Del`/`Add` whitespace
    /// runs).
    #[inline]
    pub fn has_edit_runs(&self) -> bool {
        self.runs.iter().any(|r| r.kind != RunKind::Ctx)
    }

    /// True when every non-`Ctx` run in `runs` is whitespace-only and precedes
    /// the first non-whitespace character, with at least one leading-whitespace
    /// edit and at least one non-whitespace character (so trailing, interior,
    /// and blank-line whitespace edits stay `Mod`).
    pub fn is_indent_only_runs(runs: &[OutputRun]) -> bool {
        let mut saw_non_ws = false;
        let mut saw_indent_edit = false;
        for r in runs {
            let is_ws = r.text.chars().all(char::is_whitespace);
            if r.kind != RunKind::Ctx {
                if saw_non_ws || !is_ws {
                    return false;
                }
                saw_indent_edit = true;
            } else if !is_ws {
                saw_non_ws = true;
            }
        }
        saw_indent_edit && saw_non_ws
    }

    /// Computes the new-side line text projected across this row's runs (Ctx +
    /// Add).
    #[inline]
    pub fn new_text(&self) -> String {
        runs_new_text(&self.runs)
    }

    /// Whether this row belongs to the left (deletion-side) projection:
    /// context, deletion, modification, or a moved source row.
    #[inline]
    pub fn is_del_like_row(&self) -> bool {
        match self.kind {
            RowKind::Ctx | RowKind::Del | RowKind::Mod => true,
            RowKind::Mov => self.mov_side == Some(MovSide::Src),
            _ => false,
        }
    }

    /// Whether this row belongs to the right (addition-side) projection:
    /// context, addition, modification, or a moved target (or unclassified)
    /// row.
    #[inline]
    pub fn is_add_like_row(&self) -> bool {
        match self.kind {
            RowKind::Ctx | RowKind::Add | RowKind::Mod => true,
            RowKind::Mov => self.mov_side != Some(MovSide::Src),
            _ => false,
        }
    }

    /// Computes the old-side line text projected across this row's runs (Ctx +
    /// Del).
    #[inline]
    pub fn old_text(&self) -> String {
        runs_old_text(&self.runs)
    }

    /// Main line text for display: old text for Del / MovSrc, new text for Ctx
    /// / Add / Mod / MovTgt.
    #[inline]
    pub fn text(&self) -> String {
        match self.kind {
            RowKind::Del => self.old_text(),
            RowKind::Mov if self.mov_side == Some(MovSide::Src) => self.old_text(),
            _ => self.new_text(),
        }
    }

    /// Derives change spans on demand from runs.
    #[inline]
    pub fn spans(&self) -> Spans {
        derive_spans_from_runs(&self.runs)
    }
}

/// Test support across the engine's row-level tests: whether the rendered
/// row stream links old line `old` with new line `new` — as a Mod, or as an
/// adjacent MovSrc/MovTgt pair. Representation is engine policy; the
/// pairing is the contract.
#[cfg(test)]
pub(crate) fn test_rows_pair_with(rows: &[&OutputRow], old: u32, new: u32) -> bool {
    if rows.iter().any(|r| {
        (r.kind == RowKind::Mod || (r.kind == RowKind::Ctx && r.has_edit_runs()))
            && r.old_line == Some(old)
            && r.new_line == Some(new)
    }) {
        return true;
    }
    rows.windows(2).any(|w| {
        w[0].kind == RowKind::Mov
            && w[0].mov_side == Some(MovSide::Src)
            && w[0].old_line == Some(old)
            && w[1].kind == RowKind::Mov
            && w[1].mov_side == Some(MovSide::Tgt)
            && w[1].new_line == Some(new)
    })
}

impl Serialize for OutputRow {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let r_ref = if self.runs.is_empty() {
            None
        } else {
            Some(super::run::BatchedRunsRef(&self.runs))
        };
        let wire = OutputRowWireRef {
            t: "row",
            k: self.kind,
            ol: self.old_line,
            nl: self.new_line,
            r: r_ref,
            ms: self.mov_side,
            ws: self.wholesale,
            g: self.group,
        };
        wire.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for OutputRow {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let wire = OutputRowWireDe::deserialize(deserializer)?;
        Ok(OutputRow {
            kind: wire.k,
            mov_side: wire.ms,
            new_line: wire.nl,
            old_line: wire.ol,
            runs: wire.r.map(|b| b.0).unwrap_or_default(),
            wholesale: wire.ws,
            group: wire.g,
        })
    }
}

impl From<&OutputRow> for Row {
    fn from(r: &OutputRow) -> Self {
        let cached_runs: Vec<(RunKind, String)> = r
            .runs
            .iter()
            .map(|run| (run.kind, run.text.to_string()))
            .collect();
        let spans = r.spans();
        match r.kind {
            RowKind::Ctx => {
                let old_pos = r.old_line.expect("Ctx row must have old line");
                let new_pos = r.new_line.expect("Ctx row must have new line");
                if r.has_edit_runs() {
                    Row::Mod {
                        old_line: DelLine::new(old_pos, r.old_text()),
                        new_line: AddLine::new(new_pos, r.new_text()),
                        spans,
                        cached_runs,
                        group: r.group,
                    }
                } else {
                    Row::ctx(CtxLine::new(old_pos, new_pos, r.new_text())).with_group(r.group)
                }
            }
            RowKind::Del => {
                let num = r.old_line.expect("Del row must have old line");
                let del = DelLine::new(num, r.old_text());
                Row::Del {
                    line: del,
                    spans,
                    cached_runs,
                    group: r.group,
                }
            }
            RowKind::Add => {
                let num = r.new_line.expect("Add row must have new line");
                let add = AddLine::new(num, r.new_text());
                Row::Add {
                    line: add,
                    spans,
                    cached_runs,
                    group: r.group,
                }
            }
            RowKind::Mod => {
                let old_num = r.old_line.expect("Mod row must have old line");
                let new_num = r.new_line.expect("Mod row must have new line");
                let old_line = DelLine::new(old_num, r.old_text());
                let new_line = AddLine::new(new_num, r.new_text());
                Row::Mod {
                    old_line,
                    new_line,
                    spans,
                    cached_runs,
                    group: r.group,
                }
            }
            RowKind::Mov => match r.mov_side {
                Some(MovSide::Src) => {
                    let old_num = r.old_line.expect("MovSrc row must have old line");
                    let line = DelLine::new(old_num, r.old_text());
                    Row::MovSrc {
                        line,
                        spans,
                        cached_runs,
                        group: r.group,
                    }
                }
                Some(MovSide::Tgt) | None => {
                    let new_num = r.new_line.expect("MovTgt row must have new line");
                    let line = AddLine::new(new_num, r.new_text());
                    Row::MovTgt {
                        line,
                        spans,
                        cached_runs,
                        group: r.group,
                    }
                }
            },
            RowKind::File | RowKind::Sep => Row::Sep(r.new_text()),
        }
    }
}

impl fmt::Display for OutputRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let group = match self.kind {
            RowKind::File => 'F',
            RowKind::Sep => 'S',
            _ => diffuse_parse::row::peer_group_char(self.group),
        };
        let (icon, unwrapped): (char, &[RunKind]) = match self.kind {
            RowKind::Mod => ('~', &[RunKind::Ctx]),
            RowKind::Del => ('-', &[RunKind::Del]),
            RowKind::Add => ('+', &[RunKind::Add]),
            RowKind::Mov => match self.mov_side {
                Some(MovSide::Src) => ('<', &[RunKind::Del, RunKind::MovedSrc, RunKind::Ctx]),
                Some(MovSide::Tgt) | None => {
                    ('>', &[RunKind::Add, RunKind::MovedTgt, RunKind::Ctx])
                }
            },
            RowKind::Ctx | RowKind::File | RowKind::Sep => (' ', &[RunKind::Ctx]),
        };
        diffuse_parse::row::fmt_diff_row(
            f,
            self.old_line,
            self.new_line,
            group,
            icon,
            unwrapped,
            self.runs.iter().map(|r| (r.kind, r.text.as_ref())),
        )
    }
}

/// Derives [`Spans`] change intervals from a slice of [`OutputRun`]s.
pub fn derive_spans_from_runs(runs: &[OutputRun]) -> Spans {
    let mut add = Vec::new();
    let mut del = Vec::new();
    let mut new_offset = 0usize;
    let mut old_offset = 0usize;

    for r in runs {
        let char_len = r.text.chars().count();
        match r.kind {
            RunKind::Ctx => {
                new_offset += char_len;
                old_offset += char_len;
            }
            RunKind::Add => {
                let start = new_offset;
                new_offset += char_len;
                add.push((start, new_offset));
            }
            // Moved-out source text left this line exactly like struck
            // text (old-side coverage is identical); only renderers
            // distinguish the two. See `RunKind::is_del_like`.
            RunKind::Del | RunKind::MovedSrc => {
                let start = old_offset;
                old_offset += char_len;
                del.push((start, old_offset));
            }
            // Moved-in target text is new-side-only (like filled text for
            // offset purposes) but lands in no span bucket — it is shared,
            // not novel. See `RunKind::is_add_like`.
            RunKind::MovedTgt => {
                new_offset += char_len;
            }
        }
    }

    let merge_spans = |spans: Vec<(usize, usize)>| -> Vec<(usize, usize)> {
        let mut merged: Vec<(usize, usize)> = Vec::new();
        for (s, e) in spans {
            if let Some(last) = merged.last_mut()
                && last.1 == s
            {
                last.1 = e;
            } else {
                merged.push((s, e));
            }
        }
        merged
    };

    Spans {
        del: merge_spans(del),
        add: merge_spans(add),
    }
}

#[cfg(test)]
mod tests {
    use compact_str::CompactString;
    use diffuse_syntax::color::TokenColor;

    use super::*;
    use crate::parse::{GroupId, PeerGroup};

    fn peer_group(id: u32, slot: usize, n: usize, m: usize) -> Option<PeerGroup> {
        Some(PeerGroup {
            id: GroupId(id),
            slot,
            slots: n.max(m),
            n,
            m,
        })
    }

    fn make_run(kind: RunKind, text: &str) -> OutputRun {
        OutputRun {
            kind,
            color: TokenColor::Default,
            sgr: None,
            text: CompactString::new(text),
        }
    }

    #[test]
    fn test_output_row_display_formatting_and_row_parity() {
        let grp = peer_group(1, 0, 1, 2);

        // Mod with syntax-split runs that must merge by RunKind with no styling
        let mod_row = OutputRow {
            kind: RowKind::Mod,
            mov_side: None,
            old_line: Some(999),
            new_line: Some(1000),
            runs: vec![
                OutputRun {
                    kind: RunKind::Ctx,
                    color: TokenColor::Default,
                    sgr: None,
                    text: "    ".into(),
                },
                OutputRun {
                    kind: RunKind::Ctx,
                    color: TokenColor::Keyword,
                    sgr: None,
                    text: "if ".into(),
                },
                make_run(RunKind::Del, "a"),
                OutputRun {
                    kind: RunKind::Add,
                    color: TokenColor::Function,
                    sgr: Some(1),
                    text: "b".into(),
                },
                OutputRun {
                    kind: RunKind::Ctx,
                    color: TokenColor::Operator,
                    sgr: None,
                    text: " {".into(),
                },
            ],
            wholesale: false,
            group: grp,
        };
        assert_eq!(mod_row.to_string(), " 999 1000 ╭~│    if [-a][+b] {");
        assert_eq!(mod_row.reconstruct().to_string(), mod_row.to_string());

        let grouped_cont = OutputRow {
            kind: RowKind::Add,
            mov_side: None,
            old_line: None,
            new_line: Some(1001),
            runs: vec![make_run(RunKind::Add, "    c();")],
            wholesale: false,
            group: peer_group(1, 1, 1, 2),
        };
        assert_eq!(grouped_cont.to_string(), "     1001 ╰+│    c();");
        assert_eq!(
            grouped_cont.reconstruct().to_string(),
            grouped_cont.to_string()
        );

        // Plain Del, Add, MovSrc, MovTgt unwrap single matching kind (even
        // across multiple syntax-colored runs)
        let del_row = OutputRow {
            kind: RowKind::Del,
            mov_side: None,
            old_line: Some(10),
            new_line: None,
            runs: vec![make_run(RunKind::Del, "let "), make_run(RunKind::Del, "x;")],
            wholesale: false,
            group: None,
        };
        assert_eq!(del_row.to_string(), "  10       -│let x;");
        assert_eq!(del_row.reconstruct().to_string(), del_row.to_string());

        let add_row = OutputRow {
            kind: RowKind::Add,
            mov_side: None,
            old_line: None,
            new_line: Some(11),
            runs: vec![
                OutputRun {
                    kind: RunKind::Add,
                    color: TokenColor::Keyword,
                    sgr: None,
                    text: "let ".into(),
                },
                make_run(RunKind::Add, "y;"),
            ],
            wholesale: false,
            group: None,
        };
        assert_eq!(add_row.to_string(), "       11  +│let y;");
        assert_eq!(add_row.reconstruct().to_string(), add_row.to_string());

        let mov_src = OutputRow {
            kind: RowKind::Mov,
            mov_side: Some(MovSide::Src),
            old_line: Some(46),
            new_line: None,
            runs: vec![make_run(RunKind::Del, "foo();")],
            wholesale: false,
            group: None,
        };
        assert_eq!(mov_src.to_string(), "  46       <│foo();");
        assert_eq!(mov_src.reconstruct().to_string(), mov_src.to_string());

        let mov_tgt = OutputRow {
            kind: RowKind::Mov,
            mov_side: Some(MovSide::Tgt),
            old_line: None,
            new_line: Some(52),
            runs: vec![make_run(RunKind::Add, "foo();")],
            wholesale: false,
            group: None,
        };
        assert_eq!(mov_tgt.to_string(), "       52  >│foo();");
        assert_eq!(mov_tgt.reconstruct().to_string(), mov_tgt.to_string());

        // Indent-only Ctx row retains bracketed leading indent edit
        let indent_ctx = OutputRow {
            kind: RowKind::Ctx,
            mov_side: None,
            old_line: Some(5),
            new_line: Some(6),
            runs: vec![
                make_run(RunKind::Add, "    "),
                make_run(RunKind::Ctx, "body();"),
            ],
            wholesale: false,
            group: None,
        };
        assert_eq!(indent_ctx.to_string(), "   5    6   │[+    ]body();");

        // File and Sep rows use F / S in the group slot
        let file_row = OutputRow {
            kind: RowKind::File,
            mov_side: None,
            old_line: None,
            new_line: None,
            runs: vec![make_run(RunKind::Ctx, "src/lib.rs")],
            wholesale: false,
            group: None,
        };
        assert_eq!(file_row.to_string(), "          F │src/lib.rs");

        let sep_row = OutputRow {
            kind: RowKind::Sep,
            mov_side: None,
            old_line: None,
            new_line: None,
            runs: vec![make_run(RunKind::Ctx, "@@ -1,2 +1,3 @@")],
            wholesale: false,
            group: None,
        };
        assert_eq!(sep_row.to_string(), "          S │@@ -1,2 +1,3 @@");

        // Control characters and backslashes are escaped identically to `Row`.
        let tab_row = OutputRow {
            kind: RowKind::Add,
            mov_side: None,
            old_line: None,
            new_line: Some(3),
            runs: vec![make_run(RunKind::Add, "\t\\x\n")],
            wholesale: false,
            group: None,
        };
        assert_eq!(tab_row.to_string(), "        3  +│\\t\\\\x\\n");
        assert_eq!(tab_row.reconstruct().to_string(), tab_row.to_string());
    }
}
