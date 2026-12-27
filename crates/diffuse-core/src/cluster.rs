//! Context-delimited change clusters and syntax section partitioning.

pub mod dp;

use diffuse_syntax::profile::LangProfile;

use crate::parse::{Hunk, Row};

/// Classification of syntactic construct for change runs.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, Default)]
pub enum SyntaxSectionKind {
    /// Doc comment (`///`, `//!`, `/** ... */`)
    DocComment,
    /// Line comment (`//`, `#`)
    LineComment,
    /// Block comment (`/* ... */`)
    BlockComment,
    /// Attribute / decorator (`#[...]`, `@...`)
    Attribute,
    /// Top-level declaration (`fn`, `pub fn`, `struct`, `impl`, `class`, `def`,
    /// `trait`)
    Declaration,
    /// General code / expression / statement
    #[default]
    Code,
    /// Blank line
    Blank,
}

impl SyntaxSectionKind {
    /// Whether two syntax kinds can be paired as a direct in-place
    /// modification.
    #[inline]
    pub fn is_compatible(self, other: Self) -> bool {
        matches!(
            (self, other),
            (Self::DocComment, Self::DocComment)
                | (Self::LineComment, Self::LineComment)
                | (Self::BlockComment, Self::BlockComment)
                | (Self::Attribute, Self::Attribute)
                | (Self::Declaration, Self::Declaration)
                | (Self::Code, Self::Code)
                | (Self::Declaration, Self::Code)
                | (Self::Code, Self::Declaration)
                | (Self::Blank, Self::Blank)
        )
    }
}

/// Classify the syntax section of a line.
pub fn classify_syntax_section(line: &str, profile: Option<&LangProfile>) -> SyntaxSectionKind {
    let t = line.trim();
    if t.is_empty() {
        return SyntaxSectionKind::Blank;
    }
    let Some(p) = profile else {
        return SyntaxSectionKind::Code;
    };
    if p.is_doc_comment(t) {
        return SyntaxSectionKind::DocComment;
    }
    if (p.line_comment && t.starts_with("//")) || (p.hash_comment && t.starts_with('#')) {
        return SyntaxSectionKind::LineComment;
    }
    if p.block_comment && (t.starts_with("/*") || t.starts_with('*')) {
        return SyntaxSectionKind::BlockComment;
    }
    if p.is_attribute_line(t) {
        return SyntaxSectionKind::Attribute;
    }
    if p.decl_prefixes.iter().any(|&pf| t.starts_with(pf))
        || p.scope_stop_prefixes.iter().any(|&pf| t.starts_with(pf))
    {
        return SyntaxSectionKind::Declaration;
    }
    SyntaxSectionKind::Code
}

/// An atomic change cluster bounded by context lines or syntax section
/// transitions.
#[derive(Clone, Debug, PartialEq)]
pub struct ChangeCluster<'a> {
    /// Preceding context lines immediately before this cluster (for
    /// brace/syntax anchor proximity).
    pub preceding_ctx: Vec<&'a str>,
    /// Old-side rows (dels, in original hunk order).
    pub old_rows: Vec<Row>,
    /// New-side rows (adds, in original hunk order).
    pub new_rows: Vec<Row>,
    /// Following context lines immediately after this cluster (for brace/syntax
    /// anchor proximity).
    pub following_ctx: Vec<&'a str>,
    pub section: SyntaxSectionKind,
}

impl<'a> ChangeCluster<'a> {
    #[inline]
    pub fn m(&self) -> usize {
        self.old_rows.len()
    }
    #[inline]
    pub fn n(&self) -> usize {
        self.new_rows.len()
    }

    pub fn old_iter(&self) -> impl Iterator<Item = &Row> {
        self.old_rows.iter()
    }
    pub fn new_iter(&self) -> impl Iterator<Item = &Row> {
        self.new_rows.iter()
    }
    pub fn old_texts(&self) -> impl Iterator<Item = &str> {
        self.old_iter().map(Row::text)
    }
    pub fn new_texts(&self) -> impl Iterator<Item = &str> {
        self.new_iter().map(Row::text)
    }
}

/// Decomposes a hunk into a sequence of isolated change clusters and context
/// rows.
#[derive(Clone, Debug, PartialEq)]
pub enum HunkSegment<'a> {
    Context(Row),
    Cluster(ChangeCluster<'a>),
}

/// Partitions a hunk into context rows and atomic change clusters.
pub fn partition_hunk_segments<'a>(
    hunk: &'a Hunk,
    old_content: Option<&'a [&str]>,
    new_content: Option<&'a [&str]>,
    profile: Option<&LangProfile>,
) -> Vec<HunkSegment<'a>> {
    let mut segments = Vec::new();
    let mut i = 0;

    while i < hunk.rows.len() {
        if matches!(hunk.rows[i], Row::Ctx { .. }) {
            segments.push(HunkSegment::Context(hunk.rows[i].clone()));
            i += 1;
            continue;
        }

        // Collect preceding context lines from immediately preceding Ctx rows
        // (up to 6)
        let mut preceding_ctx = Vec::new();
        let mut ctx_idx = i;
        while ctx_idx > 0
            && matches!(hunk.rows[ctx_idx - 1], Row::Ctx { .. })
            && preceding_ctx.len() < 6
        {
            ctx_idx -= 1;
            preceding_ctx.push(hunk.rows[ctx_idx].text());
        }
        preceding_ctx.reverse();

        let first_kind = classify_syntax_section(hunk.rows[i].text(), profile);
        let mut old_rows = Vec::new();
        let mut new_rows = Vec::new();

        while i < hunk.rows.len() {
            if matches!(hunk.rows[i], Row::Ctx { .. }) {
                break;
            }
            let row = &hunk.rows[i];

            match row {
                Row::Del { .. } | Row::MovSrc { .. } => old_rows.push(row.clone()),
                Row::Add { .. } | Row::MovTgt { .. } => new_rows.push(row.clone()),
                Row::Mod {
                    old_line, new_line, ..
                } => {
                    old_rows.push(Row::del(old_line.clone()));
                    new_rows.push(Row::add(new_line.clone()));
                }
                Row::Ctx { .. } | Row::Sep(_) => {}
            }
            i += 1;
        }

        if preceding_ctx.is_empty() {
            if let Some(ol) = old_rows
                .first()
                .and_then(Row::old_line)
                .or_else(|| hunk.rows.first().and_then(Row::old_line))
                && let Some(oc) = old_content
                && (ol as usize) > 1
            {
                let end = ((ol as usize) - 1).min(oc.len());
                let start = end.saturating_sub(6).min(oc.len());
                for l in &oc[start..end] {
                    preceding_ctx.push(l.as_ref());
                }
            } else if let Some(nl) = new_rows
                .first()
                .and_then(Row::new_line)
                .or_else(|| hunk.rows.first().and_then(Row::new_line))
                && let Some(nc) = new_content
                && (nl as usize) > 1
            {
                let end = ((nl as usize) - 1).min(nc.len());
                let start = end.saturating_sub(6).min(nc.len());
                for l in &nc[start..end] {
                    preceding_ctx.push(l.as_ref());
                }
            }
        }

        // Collect following context lines from immediately following Ctx rows
        // (up to 6)
        let mut following_ctx = Vec::new();
        let mut f_idx = i;
        while f_idx < hunk.rows.len()
            && matches!(hunk.rows[f_idx], Row::Ctx { .. })
            && following_ctx.len() < 6
        {
            following_ctx.push(hunk.rows[f_idx].text());
            f_idx += 1;
        }

        if following_ctx.is_empty() {
            if let Some(nl) = new_rows
                .last()
                .and_then(Row::new_line)
                .or_else(|| hunk.rows.last().and_then(Row::new_line))
                && let Some(nc) = new_content
                && (nl as usize) < nc.len()
            {
                let start = (nl as usize).min(nc.len());
                let end = (start + 6).min(nc.len());
                for l in &nc[start..end] {
                    following_ctx.push(l.as_ref());
                }
            } else if let Some(ol) = old_rows
                .last()
                .and_then(Row::old_line)
                .or_else(|| hunk.rows.last().and_then(Row::old_line))
                && let Some(oc) = old_content
                && (ol as usize) < oc.len()
            {
                let start = (ol as usize).min(oc.len());
                let end = (start + 6).min(oc.len());
                for l in &oc[start..end] {
                    following_ctx.push(l.as_ref());
                }
            }
        }

        if !old_rows.is_empty() || !new_rows.is_empty() {
            segments.push(HunkSegment::Cluster(ChangeCluster {
                preceding_ctx,
                old_rows,
                new_rows,
                following_ctx,
                section: first_kind,
            }));
        }
    }
    segments
}

#[cfg(test)]
mod tests {
    // Unit tests for syntax section classification and cluster partitioning.

    use diffuse_syntax::registry::lang_profile;

    use super::*;
    use crate::parse::{AddLine, CtxLine, DelLine, Hunk, Row};

    #[test]
    fn test_classify_syntax_section() {
        let rs = lang_profile("rs");
        let py = lang_profile("py");

        assert_eq!(
            classify_syntax_section("/// Doc comment", rs),
            SyntaxSectionKind::DocComment
        );
        assert_eq!(
            classify_syntax_section("// Helper line comment", rs),
            SyntaxSectionKind::LineComment
        );
        assert_eq!(
            classify_syntax_section("# Python comment", py),
            SyntaxSectionKind::LineComment
        );
        assert_eq!(
            classify_syntax_section("#[derive(Debug, Clone)]", rs),
            SyntaxSectionKind::Attribute
        );
        assert_eq!(
            classify_syntax_section("pub fn execute_job(&self) -> Result<()> {", rs),
            SyntaxSectionKind::Declaration
        );
        assert_eq!(
            classify_syntax_section("let mut total = 0;", rs),
            SyntaxSectionKind::Code
        );
        assert_eq!(classify_syntax_section("   ", rs), SyntaxSectionKind::Blank);
        // When profile is None, all non-blank lines classify as plain Code
        assert_eq!(
            classify_syntax_section("pub fn execute_job(&self) -> Result<()> {", None),
            SyntaxSectionKind::Code
        );
    }

    #[test]
    fn test_syntax_section_compatibility() {
        assert!(SyntaxSectionKind::DocComment.is_compatible(SyntaxSectionKind::DocComment));
        assert!(SyntaxSectionKind::Code.is_compatible(SyntaxSectionKind::Code));
        assert!(SyntaxSectionKind::Code.is_compatible(SyntaxSectionKind::Declaration));
        assert!(!SyntaxSectionKind::DocComment.is_compatible(SyntaxSectionKind::Code));
        assert!(!SyntaxSectionKind::Attribute.is_compatible(SyntaxSectionKind::DocComment));
    }

    #[test]
    fn test_partition_hunk_segments_with_syntax_barriers() {
        let rs = lang_profile("rs");
        let h = Hunk {
            old_start: 1,
            old_count: 5,
            new_start: 1,
            new_count: 5,
            section: String::new(),
            rows: vec![
                Row::del(DelLine::new(1, "/// Obsolete doc")),
                Row::ctx(CtxLine::new(2, 2, "pub fn existing() {")),
                Row::add(AddLine::new(3, "    let x = 10;")),
            ],
            above_ctx: 0,
            below_ctx: 0,
        };

        let segments = partition_hunk_segments(&h, None, None, rs);
        assert_eq!(segments.len(), 3);

        // Segment 0: Doc comment deletion cluster
        match &segments[0] {
            HunkSegment::Cluster(c) => {
                assert_eq!(c.section, SyntaxSectionKind::DocComment);
                assert_eq!(c.old_rows.len(), 1);
                assert_eq!(c.new_rows.len(), 0);
            }
            _ => panic!("Expected cluster"),
        }

        // Segment 1: Context line
        match &segments[1] {
            HunkSegment::Context(r) => {
                assert_eq!(r.text(), "pub fn existing() {");
            }
            _ => panic!("Expected context"),
        }

        // Segment 2: Code addition cluster
        match &segments[2] {
            HunkSegment::Cluster(c) => {
                assert_eq!(c.section, SyntaxSectionKind::Code);
                assert_eq!(c.old_rows.len(), 0);
                assert_eq!(c.new_rows.len(), 1);
            }
            _ => panic!("Expected cluster"),
        }
    }
}
