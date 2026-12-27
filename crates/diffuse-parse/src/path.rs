//! Lossless filesystem path helpers and JSON-compatible serde adapters.
//!
//! Internally, all diff, git, core, render, TUI, and CLI models carry OS-native
//! [`PathBuf`]/[`OsString`] values so non-UTF-8 paths survive end-to-end
//! without corruption. At human-display and JSON wire boundaries, paths are
//! projected through [`path_display`] so valid UTF-8 paths serialize
//! byte-for-byte identically to plain strings and non-UTF-8 paths degrade
//! cleanly with U+FFFD replacement rather than failing serialization.

use std::{
    borrow::Cow,
    ffi::OsStr,
    path::{Path, PathBuf},
};

/// Convert raw OS path bytes into a [`PathBuf`].
///
/// On Unix this is completely lossless via `OsStringExt::from_vec`. On
/// non-Unix targets invalid UTF-8 sequences fall back to U+FFFD replacement.
#[must_use]
pub fn path_from_bytes(bytes: Vec<u8>) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        PathBuf::from(std::ffi::OsString::from_vec(bytes))
    }
    #[cfg(not(unix))]
    {
        PathBuf::from(String::from_utf8_lossy(&bytes).into_owned())
    }
}

/// Format a [`Path`] as a forward-slash display/wire string.
///
/// Returns `Cow::Borrowed` with zero allocation for valid UTF-8 paths that do
/// not require separator normalization. On non-Unix targets containing `\`
/// separators, components are joined with `/`.
#[must_use]
pub fn path_display(path: &Path) -> Cow<'_, str> {
    #[cfg(unix)]
    {
        path.to_string_lossy()
    }
    #[cfg(not(unix))]
    {
        use std::path::Component;
        if let Some(s) = path.to_str()
            && !s.contains('\\')
        {
            return Cow::Borrowed(s);
        }
        let mut out = String::new();
        let mut prev_was_prefix = false;
        for comp in path.components() {
            match comp {
                Component::Prefix(prefix) => {
                    out.push_str(&prefix.as_os_str().to_string_lossy());
                    prev_was_prefix = true;
                }
                Component::RootDir => {
                    out.push('/');
                    prev_was_prefix = false;
                }
                Component::CurDir => {
                    if !out.is_empty() && !out.ends_with('/') && !prev_was_prefix {
                        out.push('/');
                    }
                    out.push('.');
                    prev_was_prefix = false;
                }
                Component::ParentDir => {
                    if !out.is_empty() && !out.ends_with('/') && !prev_was_prefix {
                        out.push('/');
                    }
                    out.push_str("..");
                    prev_was_prefix = false;
                }
                Component::Normal(part) => {
                    if !out.is_empty() && !out.ends_with('/') && !prev_was_prefix {
                        out.push('/');
                    }
                    out.push_str(&part.to_string_lossy());
                    prev_was_prefix = false;
                }
            }
        }
        Cow::Owned(out)
    }
}

/// Return whether `path` is empty (`""`).
#[inline]
#[must_use]
pub fn path_is_empty(path: &Path) -> bool {
    path.as_os_str().is_empty()
}

/// Slice an [`OsStr`] at a byte offset guaranteed to lie on an ASCII boundary
/// (i.e. preceded by pure ASCII bytes).
#[inline]
#[must_use]
pub(crate) fn os_str_slice_from_ascii_offset(os: &OsStr, offset: usize) -> &OsStr {
    let bytes = os.as_encoded_bytes();
    debug_assert!(offset <= bytes.len());
    debug_assert!(bytes[..offset].is_ascii());
    let rest = &bytes[offset..];
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        OsStr::from_bytes(rest)
    }
    #[cfg(not(unix))]
    {
        // SAFETY: `bytes` came from `OsStr::as_encoded_bytes()` and every byte
        // before `offset` is ASCII (0x00..=0x7F), which is always a valid
        // encoded boundary per `OsStr::as_encoded_bytes` documentation.
        unsafe { OsStr::from_encoded_bytes_unchecked(rest) }
    }
}

/// Split an [`OsStr`] around an ASCII delimiter byte at `offset`, returning
/// `(before, after)` without requiring valid UTF-8 on either side.
///
/// # Panics
/// Panics in debug builds if `offset >= os.as_encoded_bytes().len()` or if the
/// byte at `offset` is not ASCII (`0x00..=0x7F`).
#[inline]
#[must_use]
pub fn os_str_split_at_ascii_byte(os: &OsStr, offset: usize) -> (&OsStr, &OsStr) {
    let bytes = os.as_encoded_bytes();
    debug_assert!(offset < bytes.len());
    debug_assert!(bytes[offset].is_ascii());
    let before = &bytes[..offset];
    let after = &bytes[offset + 1..];
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        (OsStr::from_bytes(before), OsStr::from_bytes(after))
    }
    #[cfg(not(unix))]
    {
        // SAFETY: `bytes` came from `OsStr::as_encoded_bytes()` and
        // `bytes[offset]` is a single ASCII byte (0x00..=0x7F), which is valid
        // UTF-8 and can never split a multi-byte UTF-8 or WTF-8 surrogate
        // sequence. Both slices therefore lie on valid encoded boundaries.
        unsafe {
            (
                OsStr::from_encoded_bytes_unchecked(before),
                OsStr::from_encoded_bytes_unchecked(after),
            )
        }
    }
}

/// Strip a pure-ASCII prefix from an [`OsStr`] without requiring valid UTF-8
/// in the remainder.
#[inline]
#[must_use]
pub(crate) fn os_str_strip_ascii_prefix<'a>(os: &'a OsStr, prefix: &str) -> Option<&'a OsStr> {
    debug_assert!(prefix.is_ascii());
    if os.as_encoded_bytes().starts_with(prefix.as_bytes()) {
        Some(os_str_slice_from_ascii_offset(os, prefix.len()))
    } else {
        None
    }
}

/// Serde adapter for `PathBuf` fields: serializes via [`path_display`] so
/// UTF-8 paths match plain JSON strings byte-for-byte and non-UTF-8 paths
/// degrade cleanly instead of erroring.
pub mod serde_path {
    use std::path::{Path, PathBuf};

    use serde::{Deserialize, Deserializer, Serializer};

    use super::path_display;

    pub fn serialize<S>(path: &Path, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&path_display(path))
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<PathBuf, D::Error>
    where
        D: Deserializer<'de>,
    {
        String::deserialize(deserializer).map(PathBuf::from)
    }
}

/// Serde adapter for `Option<PathBuf>` fields.
pub mod serde_opt_path {
    use std::path::PathBuf;

    use serde::{Deserialize, Deserializer, Serializer};

    use super::path_display;

    pub fn serialize<S>(path: &Option<PathBuf>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match path {
            Some(p) => serializer.serialize_some(path_display(p).as_ref()),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<PathBuf>, D::Error>
    where
        D: Deserializer<'de>,
    {
        Option::<String>::deserialize(deserializer).map(|opt| opt.map(PathBuf::from))
    }
}

/// Serde adapter for `Vec<PathBuf>` fields.
pub mod serde_vec_path {
    use std::path::PathBuf;

    use serde::{Deserialize, Deserializer, Serializer, ser::SerializeSeq};

    use super::path_display;

    pub fn serialize<S>(paths: &[PathBuf], serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut seq = serializer.serialize_seq(Some(paths.len()))?;
        for path in paths {
            seq.serialize_element(path_display(path).as_ref())?;
        }
        seq.end()
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Vec<PathBuf>, D::Error>
    where
        D: Deserializer<'de>,
    {
        Vec::<String>::deserialize(deserializer).map(|v| v.into_iter().map(PathBuf::from).collect())
    }
}

/// Serde serializer for borrowed `&Path` fields in streaming wire records.
pub mod serde_path_ref {
    use std::path::Path;

    use serde::Serializer;

    use super::path_display;

    pub fn serialize<S>(path: &&Path, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&path_display(path))
    }
}

/// Serde serializer for borrowed `Option<&Path>` fields in streaming wire
/// records.
pub mod serde_opt_path_ref {
    use std::path::Path;

    use serde::Serializer;

    use super::path_display;

    pub fn serialize<S>(path: &Option<&Path>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match path {
            Some(p) => serializer.serialize_some(path_display(p).as_ref()),
            None => serializer.serialize_none(),
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};

    use super::*;
    use crate::file::DiffFile;

    #[test]
    fn test_windows_path_display_drive_relative_unc_verbatim_and_surrogates() {
        assert_eq!(path_display(Path::new(r"C:\a\b.rs")), "C:/a/b.rs");
        // Drive-relative paths must NOT gain a `/` right after `C:`.
        assert_eq!(path_display(Path::new(r"C:a\b.rs")), "C:a/b.rs");
        assert_eq!(path_display(Path::new(r".\sub\file.rs")), "./sub/file.rs");
        assert_eq!(
            path_display(Path::new(r"\\server\share\a\b.rs")),
            r"\\server\share/a/b.rs"
        );
        assert_eq!(path_display(Path::new(r"\\?\C:\a\b.rs")), r"\\?\C:/a/b.rs");

        // Lone UTF-16 surrogates (WTF-8) split cleanly on ASCII delimiters and
        // degrade to U+FFFD at the display/JSON boundary.
        let mut wide: Vec<u16> = r"C:\dir_".encode_utf16().collect();
        wide.push(0xD800);
        wide.extend(r"\file.rs:42".encode_utf16());
        let raw = OsString::from_wide(&wide);
        let colon_pos = raw
            .as_encoded_bytes()
            .iter()
            .rposition(|&b| b == b':')
            .unwrap();
        let (head, tail) = os_str_split_at_ascii_byte(&raw, colon_pos);
        assert_eq!(tail, OsStr::new("42"));
        assert_eq!(path_display(Path::new(head)), "C:/dir_\u{FFFD}/file.rs");

        let file = DiffFile::new(PathBuf::from(head));
        let json = serde_json::to_string(&file).unwrap();
        assert!(json.contains("\"path\":\"C:/dir_\u{FFFD}/file.rs\""));
    }
}
