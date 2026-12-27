//! Lossless filesystem and git-relative path utilities.
//!
//! Centralizes canonicalization and `Path::components()`-based conversions so
//! filesystem paths are never routed through `to_string_lossy()` or manual
//! backslash replacement.

use std::{
    ffi::OsString,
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

/// Convert a git-style byte path (`&BStr`) into a platform [`PathBuf`].
///
/// Lossless on Unix; falls back to UTF-8 replacement only if `gix` rejects the
/// byte sequence on non-Unix targets.
#[must_use]
pub fn bstr_to_path_buf(bytes: &BStr) -> PathBuf {
    gix::path::from_bstr(bytes)
        .map(|p| p.into_owned())
        .unwrap_or_else(|_| diffuse_parse::path_from_bytes(bytes.as_bytes().to_vec()))
}

/// Convert a [`Path`] into a git-style `/`-joined [`BString`], preserving raw
/// OS bytes losslessly when possible.
#[must_use]
pub fn path_to_bstring(path: &Path) -> BString {
    rel_path_to_bstring(path).unwrap_or_else(|| {
        gix::path::os_str_into_bstr(path.as_os_str())
            .map(|b| b.to_owned())
            .unwrap_or_else(|_| BString::from(diffuse_parse::path_display(path).as_ref()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn test_windows_strip_verbatim_prefix_and_path_helpers() {
        use std::os::windows::ffi::OsStringExt;

        assert_eq!(
            strip_verbatim_prefix(PathBuf::from(r"\\?\C:\repo\src\lib.rs")),
            PathBuf::from(r"C:\repo\src\lib.rs")
        );
        assert_eq!(
            strip_verbatim_prefix(PathBuf::from(r"\\?\UNC\server\share\repo\lib.rs")),
            PathBuf::from(r"\\server\share\repo\lib.rs")
        );
        assert_eq!(
            strip_verbatim_prefix(PathBuf::from(r"C:\repo\src\lib.rs")),
            PathBuf::from(r"C:\repo\src\lib.rs")
        );

        // Backslash relative paths normalize to git `/`-joined BStrings.
        assert_eq!(
            rel_path_to_bstring(Path::new(r"crates\diffuse-git\src\path.rs")),
            Some(BString::from("crates/diffuse-git/src/path.rs"))
        );

        // Lone UTF-16 surrogates fail gracefully in `os_str_into_bstr`
        // (`None`), while `path_to_bstring` degrades cleanly via
        // `path_display`.
        let mut wide: Vec<u16> = r"dir_".encode_utf16().collect();
        wide.push(0xD800);
        wide.extend(r"\file.rs".encode_utf16());
        let surrogate_path = PathBuf::from(OsString::from_wide(&wide));
        assert_eq!(rel_path_to_bstring(&surrogate_path), None);
        assert_eq!(
            path_to_bstring(&surrogate_path).as_slice(),
            "dir_\u{FFFD}/file.rs".as_bytes()
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_symlinked_repo_root_canonicalization_matches_macos_var_symlink() {
        use std::{fs, os::unix::fs::symlink};

        use crate::Repo;

        // Simulates macOS `/var/folders/...` -> `/private/var/folders/...`
        // where the repo root and current working directory arrive via
        // different sides of a directory symlink.
        let tmp = tempfile::tempdir().unwrap();
        let real_root = tmp.path().join("private_root");
        let link_root = tmp.path().join("var_link");
        fs::create_dir_all(real_root.join("crates/pkg")).unwrap();
        let _repo = crate::testing::init_repo(&real_root).unwrap();
        symlink(&real_root, &link_root).unwrap();

        assert_eq!(
            subdir_prefix_bstring(&link_root, &real_root.join("crates/pkg")),
            Some(BString::from("crates/pkg/"))
        );
        assert_eq!(
            subdir_prefix_bstring(&real_root, &link_root.join("crates/pkg")),
            Some(BString::from("crates/pkg/"))
        );

        let discovered =
            Repo::discover(&link_root.join("crates/pkg")).expect("discover via symlink");
        assert_eq!(
            discovered.root().map(canonicalize_path),
            Some(canonicalize_path(&real_root))
        );
    }
}
