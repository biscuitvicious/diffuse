//! Lossless filesystem and git-relative path utilities.
//!
//! Centralizes canonicalization and `Path::components()`-based conversions so
//! filesystem paths are never routed through `to_string_lossy()` or manual
//! backslash replacement.

use std::{
    ffi::{OsStr, OsString},
    path::{Component, Path, PathBuf, Prefix},
};

pub use gix::bstr::{BStr, BString, ByteSlice};

/// Canonicalize `path`, falling back to `path.to_path_buf()` on error.
///
/// Inspects [`Component::Prefix`] to unwrap verbatim prefixes (such as
/// `\\?\C:\...` on Windows) without lossy UTF-8 conversion. On Unix,
/// `Component::Prefix` is never produced and the canonical path is returned
/// directly.
#[must_use]
pub fn canonicalize_path(path: &Path) -> PathBuf {
    match path.canonicalize() {
        Ok(canon) => strip_verbatim_prefix(canon),
        Err(_) => path.to_path_buf(),
    }
}

fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    let mut comps = path.components();
    let Some(Component::Prefix(prefix)) = comps.next() else {
        return path;
    };
    let mut out = match prefix.kind() {
        Prefix::VerbatimDisk(drive) => {
            let mut s = OsString::with_capacity(2);
            s.push(char::from(drive).to_string());
            s.push(":");
            PathBuf::from(s)
        }
        Prefix::VerbatimUNC(server, share) => {
            let mut s = OsString::from(r"\\");
            s.push(server);
            s.push(r"\");
            s.push(share);
            PathBuf::from(s)
        }
        Prefix::Verbatim(verbatim) => PathBuf::from(verbatim),
        _ => return path,
    };
    for comp in comps {
        out.push(comp.as_os_str());
    }
    out
}

/// Convert a relative `Path` into a lossless git-style `/`-joined byte path by
/// iterating [`Path::components`].
///
/// Returns `None` when `rel` has no normal components or cannot be encoded as
/// bytes by `gix::path::os_str_into_bstr`.
#[must_use]
pub fn rel_path_to_bstring(rel: &Path) -> Option<BString> {
    let mut out = BString::default();
    for comp in rel.components() {
        let Component::Normal(part) = comp else {
            continue;
        };
        let bytes = gix::path::os_str_into_bstr(part).ok()?;
        if !out.is_empty() {
            out.push(b'/');
        }
        out.extend_from_slice(bytes.as_ref());
    }
    (!out.is_empty()).then_some(out)
}

/// Convert a relative `Path` into a lossless UTF-8 git-style `/`-joined
/// `String` by iterating [`Path::components`].
///
/// Returns `None` if `rel` is empty or contains non-UTF-8 bytes.
#[must_use]
pub fn rel_path_to_git_string(rel: &Path) -> Option<String> {
    rel_path_to_bstring(rel).and_then(|bytes| String::from_utf8(bytes.into()).ok())
}

/// Compute the trailing-slash relative byte prefix from `base` to `dir`
/// (e.g. `b"crates/diffuse-tui/"`), or `None` when `dir` is not a proper
/// subdirectory of `base`.
#[must_use]
pub fn subdir_prefix_bstring(base: &Path, dir: &Path) -> Option<BString> {
    let canon_base = canonicalize_path(base);
    let canon_dir = canonicalize_path(dir);
    let rel = canon_dir.strip_prefix(&canon_base).ok()?;
    let mut prefix = rel_path_to_bstring(rel)?;
    prefix.push(b'/');
    Some(prefix)
}

/// UTF-8 counterpart of [`subdir_prefix_bstring`], returning `None` when `dir`
/// is not a proper subdirectory of `base` or contains non-UTF-8 bytes.
#[must_use]
pub fn subdir_prefix(base: &Path, dir: &Path) -> Option<String> {
    subdir_prefix_bstring(base, dir).and_then(|bytes| String::from_utf8(bytes.into()).ok())
}

/// Convert a git-style byte path (`&BStr`) back into a platform [`OsString`]
/// losslessly.
#[must_use]
pub fn bstr_to_os_string(bytes: &BStr) -> Option<OsString> {
    gix::path::from_bstr(bytes)
        .ok()
        .map(|p| p.into_owned().into_os_string())
}

/// Normalize a raw CLI path token (`&OsStr`) into `(has_dot_slash, git_bytes)`
/// using [`Path::components`] and [`std::path::is_separator`] without lossy
/// UTF-8 conversion.
///
/// Leading `./` is stripped and reported via `has_dot_slash`; a trailing
/// platform separator is preserved as a trailing `b'/'` so directory-level
/// completion prefixes remain intact.
#[must_use]
pub fn normalize_os_path_token(raw: &OsStr) -> Option<(bool, BString)> {
    let raw_bytes = gix::path::os_str_into_bstr(raw).ok()?;
    if raw_bytes.is_empty() {
        return Some((false, BString::default()));
    }

    let trailing_sep = raw_bytes
        .last()
        .copied()
        .is_some_and(|b| b.is_ascii() && std::path::is_separator(char::from(b)));

    let mut comps = Path::new(raw).components().peekable();
    let has_dot_slash =
        matches!(comps.peek(), Some(Component::CurDir)) && (raw_bytes.len() > 1 || trailing_sep);

    let mut out = BString::default();
    let mut seen_non_cur = false;
    for comp in comps {
        match comp {
            Component::CurDir if !seen_non_cur => {}
            Component::CurDir => {}
            Component::Normal(part) => {
                seen_non_cur = true;
                let bytes = gix::path::os_str_into_bstr(part).ok()?;
                if !out.is_empty() {
                    out.push(b'/');
                }
                out.extend_from_slice(bytes.as_ref());
            }
            Component::ParentDir => {
                seen_non_cur = true;
                if !out.is_empty() {
                    out.push(b'/');
                }
                out.extend_from_slice(b"..");
            }
            Component::RootDir => {
                seen_non_cur = true;
                out.push(b'/');
            }
            Component::Prefix(prefix) => {
                seen_non_cur = true;
                let bytes = gix::path::os_str_into_bstr(prefix.as_os_str()).ok()?;
                out.extend_from_slice(bytes.as_ref());
            }
        }
    }

    if trailing_sep && !out.is_empty() && !out.ends_with(b"/") {
        out.push(b'/');
    }

    Some((has_dot_slash, out))
}
