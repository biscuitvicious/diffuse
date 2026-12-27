//! Unified diff file models, status enumerations, and path header parsers.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{
    hunk::Hunk,
    path::{path_from_bytes, path_is_empty, serde_opt_path, serde_path},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileStatus {
    Added,
    Deleted,
    #[default]
    Modified,
    Renamed,
    Untracked,
    #[serde(rename = "mode changed")]
    ModeChanged,
    Unmodified,
}

impl FileStatus {
    #[inline]
    pub const fn as_str(&self) -> &'static str {
        match self {
            FileStatus::Added => "added",
            FileStatus::Deleted => "deleted",
            FileStatus::Modified => "modified",
            FileStatus::Renamed => "renamed",
            FileStatus::Untracked => "untracked",
            FileStatus::ModeChanged => "mode changed",
            FileStatus::Unmodified => "unmodified",
        }
    }

    pub const fn reverse(self) -> FileStatus {
        match self {
            FileStatus::Added => FileStatus::Deleted,
            FileStatus::Deleted => FileStatus::Added,
            FileStatus::Modified => FileStatus::Modified,
            FileStatus::Renamed => FileStatus::Renamed,
            FileStatus::Untracked => FileStatus::Untracked,
            FileStatus::ModeChanged => FileStatus::ModeChanged,
            FileStatus::Unmodified => FileStatus::Unmodified,
        }
    }
}

impl std::fmt::Display for FileStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for FileStatus {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "added" => Ok(FileStatus::Added),
            "deleted" => Ok(FileStatus::Deleted),
            "modified" => Ok(FileStatus::Modified),
            "renamed" => Ok(FileStatus::Renamed),
            "untracked" => Ok(FileStatus::Untracked),
            "mode changed" | "modechanged" => Ok(FileStatus::ModeChanged),
            "unmodified" => Ok(FileStatus::Unmodified),
            _ => Err(format!("unknown file status: {s}")),
        }
    }
}

impl PartialEq<&str> for FileStatus {
    #[inline]
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<FileStatus> for &str {
    #[inline]
    fn eq(&self, other: &FileStatus) -> bool {
        *self == other.as_str()
    }
}

impl PartialEq<str> for FileStatus {
    #[inline]
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<FileStatus> for str {
    #[inline]
    fn eq(&self, other: &FileStatus) -> bool {
        self == other.as_str()
    }
}

impl From<&str> for FileStatus {
    #[inline]
    fn from(s: &str) -> Self {
        s.parse().unwrap_or(FileStatus::Modified)
    }
}

/// A parsed diff file.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct DiffFile {
    /// Repo-relative path of the NEW side (old path for deletions).
    #[serde(with = "serde_path")]
    pub path: PathBuf,
    #[serde(with = "serde_opt_path")]
    pub old_path: Option<PathBuf>,
    pub old_mode: Option<String>,
    pub new_mode: Option<String>,
    pub status: FileStatus,
    pub is_binary: bool,
    /// The section carried `---`/`+++` unified-diff file headers: a
    /// complete content section. Zero-hunk files are real files only when
    /// this is set (whitespace-suppressed changes, pure renames aside).
    pub has_file_headers: bool,
    pub old_bytes: Option<usize>,
    pub new_bytes: Option<usize>,
    pub new_line_count: usize,
    pub old_line_count: usize,
    /// Content of the new side (worktree), for context synthesis.
    pub new_content: Vec<String>,
    /// Content of the old side (HEAD/ref), for deleted-file context.
    pub old_content: Vec<String>,
    pub hunks: Vec<Hunk>,
    pub raw_hunks: Vec<Hunk>,
    /// True when neither side's content could be loaded (no context source).
    pub no_content: bool,
}

impl DiffFile {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        DiffFile {
            path: path.into(),
            old_path: None,
            old_mode: None,
            new_mode: None,
            status: FileStatus::Modified,
            is_binary: false,
            has_file_headers: false,
            old_bytes: None,
            new_bytes: None,
            new_line_count: 0,
            old_line_count: 0,
            new_content: Vec::new(),
            old_content: Vec::new(),
            hunks: Vec::new(),
            raw_hunks: Vec::new(),
            no_content: false,
        }
    }

    pub fn reverse(mut self) -> Self {
        if let Some(old) = self.old_path {
            self.old_path = Some(std::mem::replace(&mut self.path, old));
        }
        std::mem::swap(&mut self.old_mode, &mut self.new_mode);
        std::mem::swap(&mut self.old_bytes, &mut self.new_bytes);
        std::mem::swap(&mut self.old_line_count, &mut self.new_line_count);
        std::mem::swap(&mut self.old_content, &mut self.new_content);
        self.status = self.status.reverse();
        self.hunks = self.hunks.into_iter().map(Hunk::reverse).collect();
        self.raw_hunks = self.raw_hunks.into_iter().map(Hunk::reverse).collect();
        self
    }
}

pub fn unquote_git_path(raw: &str) -> PathBuf {
    let s = raw.trim_end_matches(['\r', '\n']);
    if !s.starts_with('"') {
        return PathBuf::from(s);
    }
    let end = if s.ends_with('"') && s.len() >= 2 {
        s.len() - 1
    } else {
        s.len()
    };
    let inner = &s.as_bytes()[1..end];
    let mut out = Vec::with_capacity(inner.len());
    let mut i = 0;
    while i < inner.len() {
        if inner[i] == b'\\' && i + 1 < inner.len() {
            match inner[i + 1] {
                b'a' => {
                    out.push(0x07);
                    i += 2;
                }
                b'b' => {
                    out.push(0x08);
                    i += 2;
                }
                b't' => {
                    out.push(b'\t');
                    i += 2;
                }
                b'n' => {
                    out.push(b'\n');
                    i += 2;
                }
                b'v' => {
                    out.push(0x0b);
                    i += 2;
                }
                b'f' => {
                    out.push(0x0c);
                    i += 2;
                }
                b'r' => {
                    out.push(b'\r');
                    i += 2;
                }
                b'"' => {
                    out.push(b'"');
                    i += 2;
                }
                b'\\' => {
                    out.push(b'\\');
                    i += 2;
                }
                b'0'..=b'3'
                    if i + 3 < inner.len()
                        && (b'0'..=b'7').contains(&inner[i + 2])
                        && (b'0'..=b'7').contains(&inner[i + 3]) =>
                {
                    let val = ((inner[i + 1] - b'0') << 6)
                        | ((inner[i + 2] - b'0') << 3)
                        | (inner[i + 3] - b'0');
                    out.push(val);
                    i += 4;
                }
                other => {
                    out.push(b'\\');
                    out.push(other);
                    i += 2;
                }
            }
        } else {
            out.push(inner[i]);
            i += 1;
        }
    }
    path_from_bytes(out)
}

/// The `+++`/`---` path (minus the a/ b/ prefix, unquoted).
pub fn hunk_path(sign: &str, line: &str) -> Option<PathBuf> {
    let p_full = &line[4..];
    let p = if let Some(rest) = p_full.strip_prefix('"') {
        if let Some(end_quote) = rest.find('"') {
            &p_full[..=end_quote + 1]
        } else {
            p_full.trim_end_matches(['\r', '\n'])
        }
    } else {
        p_full
            .split('\t')
            .next()
            .unwrap_or(p_full)
            .trim_end_matches(['\r', '\n'])
    };

    if p == "/dev/null" {
        return None;
    }
    let stripped = if p.starts_with('"') {
        if let Some(rest) = p.strip_prefix("\"b/") {
            format!("\"{rest}")
        } else if let Some(rest) = p.strip_prefix("\"a/") {
            format!("\"{rest}")
        } else {
            p.to_string()
        }
    } else {
        p.strip_prefix("b/")
            .or_else(|| p.strip_prefix("a/"))
            .unwrap_or(p)
            .to_string()
    };
    let _ = sign;
    Some(unquote_git_path(&stripped))
}

pub fn parse_diff_git_paths(rest: &str) -> (Option<PathBuf>, Option<PathBuf>) {
    let mut rest = rest.trim();
    if rest.is_empty() {
        return (None, None);
    }
    let mut parts = Vec::new();
    while !rest.is_empty() {
        if rest.starts_with('"') {
            if let Some(end_quote) = rest[1..].find('"') {
                let quoted = &rest[..=end_quote + 1];
                parts.push(quoted);
                rest = rest[end_quote + 2..].trim_start();
            } else {
                parts.push(rest);
                break;
            }
        } else {
            let next_space = rest.find(' ').unwrap_or(rest.len());
            parts.push(&rest[..next_space]);
            rest = rest[next_space..].trim_start();
        }
    }

    if parts.len() >= 2 {
        let clean_a = parts[0]
            .strip_prefix("a/")
            .or_else(|| parts[0].strip_prefix("\"a/"));
        let clean_b = parts[parts.len() - 1]
            .strip_prefix("b/")
            .or_else(|| parts[parts.len() - 1].strip_prefix("\"b/"));
        (clean_a.map(unquote_git_path), clean_b.map(unquote_git_path))
    } else {
        (None, None)
    }
}

#[inline]
pub fn is_valid_diff_file(f: &DiffFile) -> bool {
    !path_is_empty(&f.path)
        && (!f.hunks.is_empty()
            || f.has_file_headers
            || f.status == FileStatus::Renamed
            || f.status == FileStatus::Untracked
            || f.status == FileStatus::ModeChanged
            || f.status == FileStatus::Unmodified
            || f.is_binary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_file_status_methods_and_string_equality() {
        let cases = [
            (FileStatus::Added, "added", FileStatus::Deleted),
            (FileStatus::Deleted, "deleted", FileStatus::Added),
            (FileStatus::Modified, "modified", FileStatus::Modified),
            (FileStatus::Renamed, "renamed", FileStatus::Renamed),
            (FileStatus::Untracked, "untracked", FileStatus::Untracked),
            (
                FileStatus::ModeChanged,
                "mode changed",
                FileStatus::ModeChanged,
            ),
            (FileStatus::Unmodified, "unmodified", FileStatus::Unmodified),
        ];

        for (status, str_repr, reversed) in cases {
            assert_eq!(status.as_str(), str_repr);
            assert_eq!(status.to_string(), str_repr);
            assert_eq!(status.reverse(), reversed);
            assert_eq!(status, str_repr);
            assert_eq!(str_repr, status);
            assert_eq!(&status, &str_repr);
            assert_eq!(&str_repr, &status);

            let parsed: FileStatus = str_repr.parse().unwrap();
            assert_eq!(parsed, status);

            let json = serde_json::to_string(&status).unwrap();
            assert_eq!(json, format!("\"{str_repr}\""));
            let deserialized: FileStatus = serde_json::from_str(&json).unwrap();
            assert_eq!(deserialized, status);
        }

        assert_eq!(FileStatus::default(), FileStatus::Modified);
        assert!("modechanged".parse::<FileStatus>().unwrap() == FileStatus::ModeChanged);
        assert!("invalid".parse::<FileStatus>().is_err());
    }
}
