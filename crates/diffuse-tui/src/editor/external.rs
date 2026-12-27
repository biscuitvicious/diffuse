//! External Editor Invocation & Pattern Matching for diffuse TUI.

use std::{
    env,
    ffi::{OsStr, OsString},
    io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorRequest {
    pub file: PathBuf,
    pub line: u32,
    pub range: Option<(u32, u32)>,
}

pub struct EditorPattern {
    pub names: &'static [&'static str],
    pub open: &'static [&'static str],
    pub range: Option<&'static [&'static str]>,
    pub detached: bool,
}

pub const EDITOR_PATTERNS: &[EditorPattern] = &[
    EditorPattern {
        names: &["vim", "vi", "nvim"],
        open: &["{bin}", "+{line}", "{file}"],
        range: Some(&[
            "{bin}",
            "-c",
            "{start}G",
            "-c",
            "normal! V{count}j",
            "{file}",
        ]),
        detached: false,
    },
    EditorPattern {
        names: &["nano", "micro", "pico", "emacs"],
        open: &["{bin}", "+{line}", "{file}"],
        range: None,
        detached: false,
    },
    EditorPattern {
        names: &["helix", "hx", "zed", "fresh"],
        open: &["{bin}", "{file}:{line}"],
        range: None,
        detached: false,
    },
    EditorPattern {
        names: &["code", "codium", "cursor"],
        open: &["{bin}", "--goto", "{file}:{line}:1"],
        range: None,
        detached: true,
    },
    EditorPattern {
        names: &["antigravity"],
        open: &["{bin}", "{file}:{line}"],
        range: None,
        detached: true,
    },
];

pub fn editor_binary() -> OsString {
    env::var_os("REVIEW_EDITOR")
        .or_else(|| env::var_os("VISUAL"))
        .or_else(|| env::var_os("EDITOR"))
        .unwrap_or_else(|| OsString::from("vim"))
}

/// Expand an editor command template token into an [`OsString`], substituting
/// `{bin}` and `{file}` losslessly as raw `OsStr` segments alongside numeric
/// placeholders (`{line}`, `{start}`, `{end}`, `{count}`).
fn expand_editor_token(
    tok: &str,
    bin: &OsStr,
    file: &OsStr,
    line: &str,
    start: &str,
    end: &str,
    count: &str,
) -> OsString {
    let mut out = OsString::new();
    let mut rest = tok;
    while !rest.is_empty() {
        let next = [
            ("{bin}", None, Some(bin)),
            ("{file}", None, Some(file)),
            ("{line}", Some(line), None),
            ("{start}", Some(start), None),
            ("{end}", Some(end), None),
            ("{count}", Some(count), None),
        ]
        .into_iter()
        .filter_map(|(pat, s, os)| rest.find(pat).map(|idx| (idx, pat.len(), s, os)))
        .min_by_key(|(idx, _, _, _)| *idx);

        match next {
            Some((idx, len, s, os)) => {
                if idx > 0 {
                    out.push(&rest[..idx]);
                }
                if let Some(os_val) = os {
                    out.push(os_val);
                } else if let Some(str_val) = s {
                    out.push(str_val);
                }
                rest = &rest[idx + len..];
            }
            None => {
                out.push(rest);
                break;
            }
        }
    }
    out
}

fn match_editor_pattern(path: &Path) -> Option<&'static EditorPattern> {
    let lower = path.file_name()?.to_str()?.to_lowercase();
    let stem = lower
        .strip_suffix(".exe")
        .or_else(|| lower.strip_suffix(".cmd"))
        .or_else(|| lower.strip_suffix(".bat"))
        .unwrap_or(&lower);
    EDITOR_PATTERNS.iter().find(|p| p.names.contains(&stem))
}

/// Resolve editor command-line arguments losslessly as [`OsString`]s.
pub fn resolve_editor_args<B, F>(
    bin: B,
    file: F,
    line: u32,
    range: Option<(u32, u32)>,
) -> (Vec<OsString>, bool)
where
    B: AsRef<OsStr>,
    F: AsRef<OsStr>,
{
    let bin = bin.as_ref();
    let file = file.as_ref();
    // Match the full path's filename first so paths containing spaces (such as
    // macOS `.app` bundles or Windows `Program Files` paths) resolve without
    // splitting on spaces; fall back to the first whitespace-delimited token
    // for command strings with embedded flags (e.g. `code --wait`).
    let pattern = match_editor_pattern(Path::new(bin)).or_else(|| {
        bin.to_str()
            .and_then(|s| s.split_whitespace().next())
            .and_then(|first| match_editor_pattern(Path::new(first)))
    });

    let line_str = line.max(1).to_string();
    let (start_str, end_str, count_str) = match range {
        Some((s, e)) => {
            let lo = s.min(e).max(1);
            let hi = s.max(e).max(1);
            (lo.to_string(), hi.to_string(), (hi - lo).to_string())
        }
        None => (line_str.clone(), line_str.clone(), "0".to_string()),
    };

    let (tpl, detached) = if let Some(pat) = pattern {
        let t = if let (Some(_), Some(r)) = (range, pat.range) {
            r
        } else {
            pat.open
        };
        (t.to_vec(), pat.detached)
    } else {
        (vec!["{bin}", "+{line}", "{file}"], false)
    };

    let argv = tpl
        .into_iter()
        .map(|tok| expand_editor_token(tok, bin, file, &line_str, &start_str, &end_str, &count_str))
        .collect();

    (argv, detached)
}

/// Open a file in the configured editor at the specified line or range.
pub fn open_editor(
    file: &Path,
    line: u32,
    range: Option<(u32, u32)>,
    repo_root: &Path,
) -> io::Result<bool> {
    let bin = editor_binary();
    let abs_path: PathBuf = if file.is_absolute() {
        file.to_path_buf()
    } else {
        repo_root.join(file)
    };

    let (argv, detached) = resolve_editor_args(&bin, &abs_path, line, range);
    if argv.is_empty() {
        return Ok(false);
    }

    if detached {
        let mut cmd = Command::new(&argv[0]);
        if argv.len() > 1 {
            cmd.args(&argv[1..]);
        }
        cmd.current_dir(repo_root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(true)
    } else {
        let mut cmd = Command::new(&argv[0]);
        if argv.len() > 1 {
            cmd.args(&argv[1..]);
        }
        let status = cmd
            .current_dir(repo_root)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()?;
        Ok(status.success())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resolve_vim_single_line() {
        let (args, detached) = resolve_editor_args("vim", "src/main.rs", 42, None);
        assert_eq!(args, vec!["vim", "+42", "src/main.rs"]);
        assert!(!detached);
    }

    #[test]
    fn test_resolve_vim_range() {
        let (args, detached) = resolve_editor_args("nvim", "src/main.rs", 42, Some((10, 15)));
        assert_eq!(
            args,
            vec!["nvim", "-c", "10G", "-c", "normal! V5j", "src/main.rs"]
        );
        assert!(!detached);
    }

    #[test]
    fn test_resolve_code_detached() {
        let (args, detached) = resolve_editor_args("code", "src/main.rs", 100, None);
        assert_eq!(args, vec!["code", "--goto", "src/main.rs:100:1"]);
        assert!(detached);
    }

    #[test]
    fn test_resolve_helix() {
        let (args, detached) = resolve_editor_args("hx", "src/lib.rs", 25, None);
        assert_eq!(args, vec!["hx", "src/lib.rs:25"]);
        assert!(!detached);
    }

    #[cfg(unix)]
    #[test]
    fn test_resolve_editor_args_preserves_non_utf8_paths() {
        use std::{
            ffi::{OsStr, OsString},
            os::unix::ffi::OsStrExt,
            path::Path,
        };

        let raw_file = Path::new(OsStr::from_bytes(b"/tmp/repo_\xff")).join("src/main.rs");
        let (vim_args, _) = resolve_editor_args("vim", &raw_file, 12, None);
        assert_eq!(vim_args[0], OsStr::new("vim"));
        assert_eq!(vim_args[1], OsStr::new("+12"));
        assert_eq!(
            vim_args[2],
            OsStr::from_bytes(b"/tmp/repo_\xff/src/main.rs")
        );

        let (hx_args, _) = resolve_editor_args("hx", &raw_file, 12, None);
        assert_eq!(hx_args[0], OsStr::new("hx"));
        assert_eq!(
            hx_args[1],
            OsString::from(OsStr::from_bytes(b"/tmp/repo_\xff/src/main.rs:12"))
        );
    }

    #[test]
    fn test_resolve_editor_args_macos_app_spaces_and_windows_extensions() {
        // macOS .app bundle path containing spaces must recognize the editor
        // basename (`code`) instead of truncating at the first space.
        let mac_code = "/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code";
        let (args, detached) = resolve_editor_args(mac_code, "src/main.rs", 42, None);
        assert_eq!(args, vec![mac_code, "--goto", "src/main.rs:42:1"]);
        assert!(detached);

        // Windows executable suffixes (.exe, .cmd, .bat) match known editor
        // patterns case-insensitively.
        let (nvim_args, nvim_detached) =
            resolve_editor_args("NVIM.EXE", "src/main.rs", 10, Some((3, 5)));
        assert_eq!(
            nvim_args,
            vec!["NVIM.EXE", "-c", "3G", "-c", "normal! V2j", "src/main.rs"]
        );
        assert!(!nvim_detached);

        let (code_args, code_detached) = resolve_editor_args("code.cmd", "src/main.rs", 7, None);
        assert_eq!(code_args, vec!["code.cmd", "--goto", "src/main.rs:7:1"]);
        assert!(code_detached);

        // Command string with extra flags still falls back to matching the
        // first whitespace-delimited binary token.
        let (flag_args, flag_detached) = resolve_editor_args("code --wait", "src/main.rs", 9, None);
        assert_eq!(flag_args, vec!["code --wait", "--goto", "src/main.rs:9:1"]);
        assert!(flag_detached);
    }

    #[cfg(windows)]
    #[test]
    fn test_resolve_editor_args_windows_program_files_and_lone_surrogates() {
        use std::{
            ffi::{OsStr, OsString},
            os::windows::ffi::OsStringExt,
            path::PathBuf,
        };

        let win_nvim = r"C:\Program Files\Neovim\bin\nvim.exe";
        let (args, detached) =
            resolve_editor_args(win_nvim, r"C:\repo\src\main.rs", 10, Some((2, 4)));
        assert_eq!(
            args,
            vec![
                win_nvim,
                "-c",
                "2G",
                "-c",
                "normal! V2j",
                r"C:\repo\src\main.rs"
            ]
        );
        assert!(!detached);

        let mut wide: Vec<u16> = r"C:\repo_".encode_utf16().collect();
        wide.push(0xD800);
        wide.extend(r"\main.rs".encode_utf16());
        let raw_file = PathBuf::from(OsString::from_wide(&wide));
        let (hx_args, _) = resolve_editor_args("hx.exe", &raw_file, 12, None);
        assert_eq!(hx_args[0], OsStr::new("hx.exe"));
        let mut expected = OsString::from_wide(&wide);
        expected.push(":12");
        assert_eq!(hx_args[1], expected);
    }
}
