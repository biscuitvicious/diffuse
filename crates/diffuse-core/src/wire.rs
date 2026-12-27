//! Diffuse Wire Contract Data Models & Serialization Schema.
//!
//! Defines the structured JSON wire contract emitted by the engine and
//! consumed by the TUI, CLI (`--json` / `--jsonl`), and external tooling.

pub mod file;
pub mod hunk;
pub mod jsonl;
pub mod note;
pub mod pipeline;
pub mod row;
pub mod run;

#[cfg(test)]
mod tests;

pub use diffuse_syntax::color::TokenColor;
pub use file::*;
pub use hunk::*;
pub use jsonl::{WireRecord, decode_jsonl_records, emit_file_jsonl};
pub use note::*;
pub use pipeline::*;
pub use row::*;
pub use run::*;

pub use crate::parse::{FileStatus, GroupId, PeerGroup};

#[cfg(test)]
pub(crate) use crate::counts::FileCounts;
#[cfg(test)]
pub(crate) use row::test_rows_pair_with;
