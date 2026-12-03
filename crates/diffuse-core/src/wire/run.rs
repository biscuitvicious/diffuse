//! Structured Run Data Model & Compact Run Serialization.
//!
//! Encodes syntax highlighting and intra-line diff highlights as a
//! sequence of uniform character slices carrying run kind (add/del/ctx),
//! color classification (syntax/theme token), optional markdown SGR attribute
//! modifier, and text.

use std::{borrow::Cow, fmt};

pub use compact_str::CompactString;
pub use diffuse_syntax::color::TokenColor;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use crate::merge::RunKind;

/// An individual colored text run within an [`OutputRow`](super::OutputRow).
///
/// Encodes syntax highlighting and intra-line diff highlights as a
/// sequence of uniform character slices carrying run kind (add/del/ctx),
/// color classification (syntax/theme token), optional markdown SGR attribute
/// modifier, and text.
///
/// On the wire, runs are always serialized through [`BatchedRunsRef`] as
/// contiguous `[sign, ...syntax_runs]` batches where each [`SyntaxRun`] is a
/// homogeneous positional array:
/// - 1 element: `["text"]` for unstyled runs (`TokenColor::Default`, no SGR).
/// - 2 elements: `["text", "kw"]` for styled runs without SGR.
/// - 3 elements: `["text", null, 4]` or `["text", "kw", 1]` when SGR is
///   present.
#[derive(Clone, PartialEq, Eq, Debug, Hash)]
pub struct OutputRun {
    pub kind: RunKind,
    pub color: TokenColor,
    /// The SGR attribute (the markdown emphasis — bold/italic/strike/
    /// underline) the renderer applies with the color.
    pub sgr: Option<u32>,
    pub text: CompactString,
}

impl OutputRun {
    #[inline]
    pub fn new(kind: RunKind, text: impl Into<CompactString>) -> Self {
        Self {
            kind,
            color: TokenColor::Default,
            sgr: None,
            text: text.into(),
        }
    }

    #[inline]
    pub fn sign_char(&self) -> char {
        self.kind.sign_char()
    }

    pub fn reverse(mut self) -> Self {
        self.kind = self.kind.reverse();
        self
    }
}

/// Project the forward/new text from an iterator of [`OutputRun`]s (Ctx +
/// Add; del-like runs — struck or moved-out — are old-side only).
pub fn runs_new_text<'a, I>(runs: I) -> String
where
    I: IntoIterator<Item = &'a OutputRun>,
{
    runs.into_iter()
        .filter(|r| !r.kind.is_del_like())
        .map(|r| r.text.as_str())
        .collect()
}

/// Project the reverse/old text from an iterator of [`OutputRun`]s (Ctx + Del
/// + moved-out source; new-side-only runs are excluded).
pub fn runs_old_text<'a, I>(runs: I) -> String
where
    I: IntoIterator<Item = &'a OutputRun>,
{
    runs.into_iter()
        .filter(|r| !r.kind.is_add_like())
        .map(|r| r.text.as_str())
        .collect()
}

/// A single styled syntax token run within a diff batch.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SyntaxRun {
    pub text: String,
    pub color: TokenColor,
    pub sgr: Option<u32>,
}

impl Serialize for SyntaxRun {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeSeq;
        if let Some(sgr) = self.sgr {
            let mut seq = serializer.serialize_seq(Some(3))?;
            seq.serialize_element(&self.text)?;
            if self.color.is_default() {
                seq.serialize_element(&Option::<&str>::None)?;
            } else {
                seq.serialize_element(&self.color)?;
            }
            seq.serialize_element(&sgr)?;
            seq.end()
        } else if !self.color.is_default() {
            let mut seq = serializer.serialize_seq(Some(2))?;
            seq.serialize_element(&self.text)?;
            seq.serialize_element(&self.color)?;
            seq.end()
        } else {
            let mut seq = serializer.serialize_seq(Some(1))?;
            seq.serialize_element(&self.text)?;
            seq.end()
        }
    }
}

struct SyntaxRunRef<'a> {
    text: Cow<'a, str>,
    color: TokenColor,
    sgr: Option<u32>,
}

impl Serialize for SyntaxRunRef<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeSeq;
        let text = self.text.as_ref();
        if let Some(sgr) = self.sgr {
            let mut seq = serializer.serialize_seq(Some(3))?;
            seq.serialize_element(text)?;
            if self.color.is_default() {
                seq.serialize_element(&Option::<&str>::None)?;
            } else {
                seq.serialize_element(&self.color)?;
            }
            seq.serialize_element(&sgr)?;
            seq.end()
        } else if !self.color.is_default() {
            let mut seq = serializer.serialize_seq(Some(2))?;
            seq.serialize_element(text)?;
            seq.serialize_element(&self.color)?;
            seq.end()
        } else {
            let mut seq = serializer.serialize_seq(Some(1))?;
            seq.serialize_element(text)?;
            seq.end()
        }
    }
}

/// A batch of syntax token runs sharing the same diff change category.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Batch {
    pub kind: RunKind,
    pub runs: Vec<SyntaxRun>,
}

struct BatchRef<'a> {
    kind: RunKind,
    runs: &'a [SyntaxRunRef<'a>],
}

impl Serialize for BatchRef<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeSeq;
        let mut seq = serializer.serialize_seq(Some(1 + self.runs.len()))?;
        seq.serialize_element(self.kind.sign_str())?;
        for run in self.runs {
            seq.serialize_element(run)?;
        }
        seq.end()
    }
}

#[cold]
#[inline(never)]
fn is_all_whitespace_unicode(s: &str) -> bool {
    s.chars().all(char::is_whitespace)
}

#[inline]
fn is_all_whitespace(s: &str) -> bool {
    for &b in s.as_bytes() {
        if b >= 0x80 {
            return is_all_whitespace_unicode(s);
        }
        if !matches!(b, b' ' | 0x09..=0x0d) {
            return false;
        }
    }
    true
}

#[inline]
fn push_compressed_run<'a>(
    syntax_runs: &mut SmallVec<[SyntaxRunRef<'a>; 16]>,
    r: &'a OutputRun,
    is_first_batch: bool,
) {
    if let Some(last) = syntax_runs.last_mut() {
        // Rule 1: Coalesce adjacent runs with identical color and SGR.
        if last.color == r.color && last.sgr == r.sgr {
            last.text.to_mut().push_str(&r.text);
            return;
        }

        // Rule 2: Absorb trailing whitespace into preceding run if neither has
        // SGR and the preceding run's syntax color allows whitespace
        // absorption.
        if r.sgr.is_none()
            && last.sgr.is_none()
            && last.color.allows_trailing_whitespace()
            && is_all_whitespace(&r.text)
        {
            last.text.to_mut().push_str(&r.text);
            return;
        }
    }

    // Rule 3: If this run has no SGR and allows leading whitespace, and the
    // preceding run in this batch was whitespace-only (and not line
    // indentation), absorb the leading whitespace.
    if syntax_runs.len() == 1
        && !is_first_batch
        && r.sgr.is_none()
        && syntax_runs[0].sgr.is_none()
        && r.color.allows_leading_whitespace()
        && is_all_whitespace(&syntax_runs[0].text)
    {
        let ws = syntax_runs.pop().unwrap();
        let mut merged_text = ws.text.into_owned();
        merged_text.push_str(&r.text);
        syntax_runs.push(SyntaxRunRef {
            text: Cow::Owned(merged_text),
            color: r.color,
            sgr: r.sgr,
        });
        return;
    }

    syntax_runs.push(SyntaxRunRef {
        text: Cow::Borrowed(r.text.as_ref()),
        color: r.color,
        sgr: r.sgr,
    });
}

/// Calls `visit` once per contiguous non-empty [`RunKind`] batch with its
/// compressed [`SyntaxRunRef`] slice, reusing a single stack-backed scratch
/// buffer across batches.
fn for_each_compressed_batch<'a, E>(
    runs: &'a [OutputRun],
    mut visit: impl FnMut(RunKind, &mut SmallVec<[SyntaxRunRef<'a>; 16]>) -> Result<(), E>,
) -> Result<(), E> {
    let mut syntax_runs: SmallVec<[SyntaxRunRef<'a>; 16]> = SmallVec::new();
    let mut idx = 0usize;
    let mut batch_idx = 0usize;
    while idx < runs.len() {
        while idx < runs.len() && runs[idx].text.is_empty() {
            idx += 1;
        }
        if idx >= runs.len() {
            break;
        }
        let kind = runs[idx].kind;
        let is_first_batch = batch_idx == 0;
        batch_idx += 1;
        syntax_runs.clear();
        while idx < runs.len() {
            let r = &runs[idx];
            if r.text.is_empty() {
                idx += 1;
                continue;
            }
            if r.kind != kind {
                break;
            }
            push_compressed_run(&mut syntax_runs, r, is_first_batch);
            idx += 1;
        }
        if !syntax_runs.is_empty() {
            visit(kind, &mut syntax_runs)?;
        }
    }
    Ok(())
}

/// Groups contiguous runs by [`RunKind`], strips empty runs, coalesces
/// adjacent runs with identical styling, and absorbs delimiter whitespace into
/// tokens.
pub fn compress_and_batch_runs(runs: &[OutputRun]) -> Vec<Batch> {
    let mut batches = Vec::new();
    let Ok(()) =
        for_each_compressed_batch::<std::convert::Infallible>(runs, |kind, syntax_runs| {
            let owned_runs = syntax_runs
                .drain(..)
                .map(|sr| SyntaxRun {
                    text: sr.text.into_owned(),
                    color: sr.color,
                    sgr: sr.sgr,
                })
                .collect();
            batches.push(Batch {
                kind,
                runs: owned_runs,
            });
            Ok(())
        });
    batches
}

/// Canonicalizes an owned `Vec<OutputRun>` in place by applying the same
/// batching compression as [`canonicalize_runs`]: dropping empty runs,
/// coalescing adjacent runs with identical styling, and absorbing delimiter
/// whitespace — without reallocating the vector or copying unmerged run
/// strings.
pub fn canonicalize_runs_owned(mut runs: Vec<OutputRun>) -> Vec<OutputRun> {
    let len = runs.len();
    let mut write = 0usize;
    let mut batch_start = 0usize;
    let mut batch_idx = 0usize;
    let mut cur_kind: Option<RunKind> = None;

    for read in 0..len {
        if runs[read].text.is_empty() {
            continue;
        }
        let kind = runs[read].kind;
        if cur_kind != Some(kind) {
            cur_kind = Some(kind);
            batch_start = write;
            batch_idx += 1;
        }
        let is_first_batch = batch_idx == 1;
        let batch_len = write - batch_start;

        if batch_len > 0 {
            let last_idx = write - 1;
            // Rule 1: Coalesce adjacent runs with identical color and SGR.
            if runs[last_idx].color == runs[read].color && runs[last_idx].sgr == runs[read].sgr {
                let (left, right) = runs.split_at_mut(read);
                left[last_idx].text.push_str(&right[0].text);
                continue;
            }
            // Rule 2: Absorb trailing whitespace into preceding run if neither
            // has SGR and the preceding run's syntax color allows whitespace
            // absorption.
            if runs[read].sgr.is_none()
                && runs[last_idx].sgr.is_none()
                && runs[last_idx].color.allows_trailing_whitespace()
                && is_all_whitespace(&runs[read].text)
            {
                let (left, right) = runs.split_at_mut(read);
                left[last_idx].text.push_str(&right[0].text);
                continue;
            }
        }

        // Rule 3: If this run has no SGR and allows leading whitespace, and
        // the preceding run in this batch was whitespace-only (and not line
        // indentation), absorb the leading whitespace.
        if batch_len == 1
            && !is_first_batch
            && runs[read].sgr.is_none()
            && runs[batch_start].sgr.is_none()
            && runs[read].color.allows_leading_whitespace()
            && is_all_whitespace(&runs[batch_start].text)
        {
            let color = runs[read].color;
            let sgr = runs[read].sgr;
            let (left, right) = runs.split_at_mut(read);
            left[batch_start].text.push_str(&right[0].text);
            left[batch_start].color = color;
            left[batch_start].sgr = sgr;
            continue;
        }

        if write != read {
            runs.swap(write, read);
        }
        write += 1;
    }

    runs.truncate(write);
    runs
}

/// Canonicalizes a slice of runs by applying batching compression: dropping
/// empty runs, coalescing adjacent runs with identical styling, and absorbing
/// delimiter whitespace.
pub fn canonicalize_runs(runs: &[OutputRun]) -> Vec<OutputRun> {
    let mut out = Vec::with_capacity(runs.len());
    let Ok(()) =
        for_each_compressed_batch::<std::convert::Infallible>(runs, |kind, syntax_runs| {
            for sr in syntax_runs.drain(..) {
                out.push(OutputRun {
                    kind,
                    color: sr.color,
                    sgr: sr.sgr,
                    text: CompactString::from(sr.text.as_ref()),
                });
            }
            Ok(())
        });
    out
}

/// Wrapper to serialize a slice of [`OutputRun`]s as an array of batched runs.
pub struct BatchedRunsRef<'a>(pub &'a [OutputRun]);

impl Serialize for BatchedRunsRef<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeSeq;
        let mut batch_count = 0usize;
        let mut prev_kind: Option<RunKind> = None;
        for r in self.0 {
            if !r.text.is_empty() && prev_kind != Some(r.kind) {
                batch_count += 1;
                prev_kind = Some(r.kind);
            }
        }
        let mut seq = serializer.serialize_seq(Some(batch_count))?;
        for_each_compressed_batch(self.0, |kind, syntax_runs| {
            seq.serialize_element(&BatchRef {
                kind,
                runs: syntax_runs,
            })
        })?;
        seq.end()
    }
}

/// Wrapper to deserialize an array of batched runs into `Vec<OutputRun>`.
pub struct BatchedRuns(pub Vec<OutputRun>);

struct SyntaxRunVisitor;

impl<'de> serde::de::Visitor<'de> for SyntaxRunVisitor {
    type Value = (CompactString, TokenColor, Option<u32>);

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a syntax run string or array [text, color?, sgr?]")
    }

    fn visit_str<E>(self, v: &str) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        Ok((CompactString::new(v), TokenColor::Default, None))
    }

    fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
    where
        A: serde::de::SeqAccess<'de>,
    {
        let text: CompactString = seq
            .next_element()?
            .ok_or_else(|| serde::de::Error::custom("missing syntax run text"))?;
        let color: Option<TokenColor> = seq.next_element()?;
        let sgr: Option<u32> = seq.next_element()?;
        Ok((text, color.unwrap_or_default(), sgr))
    }
}

struct BatchVisitor;

impl<'de> serde::de::Visitor<'de> for BatchVisitor {
    type Value = Vec<OutputRun>;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a batch array [sign, ...syntax_runs]")
    }

    fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
    where
        A: serde::de::SeqAccess<'de>,
    {
        let Some(sign_str) = seq.next_element::<CompactString>()? else {
            return Ok(Vec::new());
        };
        let sign_char = sign_str
            .chars()
            .next()
            .ok_or_else(|| serde::de::Error::custom("empty sign string in batch"))?;
        let kind = RunKind::from_sign_char(sign_char)
            .ok_or_else(|| serde::de::Error::custom(format!("invalid sign char '{sign_char}'")))?;

        let mut runs = Vec::new();
        struct SyntaxRunSeed;
        impl<'de> serde::de::DeserializeSeed<'de> for SyntaxRunSeed {
            type Value = (CompactString, TokenColor, Option<u32>);
            fn deserialize<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                deserializer.deserialize_any(SyntaxRunVisitor)
            }
        }

        while let Some((text, color, sgr)) = seq.next_element_seed(SyntaxRunSeed)? {
            if !text.is_empty() {
                runs.push(OutputRun {
                    kind,
                    color,
                    sgr,
                    text,
                });
            }
        }
        Ok(runs)
    }
}

struct BatchedRunsVisitor;

impl<'de> serde::de::Visitor<'de> for BatchedRunsVisitor {
    type Value = Vec<OutputRun>;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("an array of batches [[sign, ...syntax_runs], ...]")
    }

    fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
    where
        A: serde::de::SeqAccess<'de>,
    {
        let mut all_runs = Vec::new();
        struct BatchSeed;
        impl<'de> serde::de::DeserializeSeed<'de> for BatchSeed {
            type Value = Vec<OutputRun>;
            fn deserialize<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                deserializer.deserialize_seq(BatchVisitor)
            }
        }

        while let Some(batch_runs) = seq.next_element_seed(BatchSeed)? {
            all_runs.extend(batch_runs);
        }
        Ok(all_runs)
    }
}

impl<'de> Deserialize<'de> for BatchedRuns {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        deserializer
            .deserialize_seq(BatchedRunsVisitor)
            .map(BatchedRuns)
    }
}

/// Helper function to serialize batched runs for serde `serialize_with`.
pub fn serialize_batched_runs<S>(runs: &[OutputRun], serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    BatchedRunsRef(runs).serialize(serializer)
}

/// Helper function to deserialize batched runs for serde `deserialize_with`.
pub fn deserialize_batched_runs<'de, D>(deserializer: D) -> Result<Vec<OutputRun>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    BatchedRuns::deserialize(deserializer).map(|b| b.0)
}
