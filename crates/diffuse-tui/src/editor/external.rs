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
