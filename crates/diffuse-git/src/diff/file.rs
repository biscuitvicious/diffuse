use std::path::Path;

use diffuse_parse::{DiffFile, FileStatus, path_display};

use super::{
    hunk::{diff_buffers, diff_buffers_ast},
    line::WhitespaceMode,
};

/// Parameters for generating a unified diff and AST for a single file.
#[derive(Debug, Clone)]
pub struct FileDiffParams<'a> {
    pub path: &'a Path,
    pub old_path: Option<&'a Path>,
    pub old_bytes: Option<&'a [u8]>,
    pub new_bytes: Option<&'a [u8]>,
    pub status: FileStatus,
    pub old_mode: Option<&'a str>,
    pub new_mode: Option<&'a str>,
    pub is_binary: bool,
    pub context: u32,
    pub mode: WhitespaceMode,
}

/// The result of diffing a single file: parsed AST and raw patch text.
#[derive(Debug, Clone)]
pub struct FileDiffResult {
    pub file: DiffFile,
    pub patch: String,
}

/// Generate structured [`DiffFile`] AST and unified diff patch
/// text for a single file.
pub fn generate_file_diff(params: FileDiffParams<'_>) -> FileDiffResult {
    let effective_old = path_display(params.old_path.unwrap_or(params.path));
    let new_display = path_display(params.path);
    let mut patch = format!("diff --git a/{effective_old} b/{new_display}\n");

    match params.status {
        FileStatus::Deleted => {
            patch.push_str(&format!(
                "deleted file mode {}\n",
                params.old_mode.unwrap_or("100644")
            ));
            patch.push_str(&format!("--- a/{effective_old}\n+++ /dev/null\n"));
        }
        FileStatus::Added => {
            patch.push_str(&format!(
                "new file mode {}\n",
                params.new_mode.unwrap_or("100644")
            ));
            patch.push_str(&format!("--- /dev/null\n+++ b/{new_display}\n"));
        }
        FileStatus::Untracked => {
            patch.push_str(&format!(
                "untracked file mode {}\n",
                params.new_mode.unwrap_or("100644")
            ));
            patch.push_str(&format!("--- /dev/null\n+++ b/{new_display}\n"));
        }
        FileStatus::Renamed => {
            patch.push_str(&format!(
                "rename from {effective_old}\nrename to {new_display}\n"
            ));
            patch.push_str(&format!("--- a/{effective_old}\n+++ b/{new_display}\n"));
        }
        FileStatus::Unmodified => {
            patch.push_str(&format!(
                "unmodified file mode {}\n",
                params.new_mode.unwrap_or("100644")
            ));
            patch.push_str(&format!("--- a/{effective_old}\n+++ b/{new_display}\n"));
        }
        FileStatus::Modified | FileStatus::ModeChanged => {
            if let (Some(old_m), Some(new_m)) = (params.old_mode, params.new_mode)
                && old_m != new_m
            {
                patch.push_str(&format!("old mode {old_m}\nnew mode {new_m}\n"));
            }
            patch.push_str(&format!("--- a/{effective_old}\n+++ b/{new_display}\n"));
        }
    }

    if params.is_binary {
        patch.push_str(&format!(
            "Binary files a/{effective_old} and b/{new_display} differ\n"
        ));
        let mut file = DiffFile::new(params.path);
        file.old_path = params.old_path.map(Path::to_path_buf);
        file.status = params.status;
        file.old_mode = params.old_mode.map(ToString::to_string);
        file.new_mode = params.new_mode.map(ToString::to_string);
        file.is_binary = true;
        file.has_file_headers = true;
        file.old_bytes = params.old_bytes.map(|b| b.len());
        file.new_bytes = params.new_bytes.map(|b| b.len());
        return FileDiffResult { file, patch };
    }

    let (old_buf, new_buf): (&[u8], &[u8]) = match params.status {
        FileStatus::Added | FileStatus::Untracked => (b"", params.new_bytes.unwrap_or(b"")),
        FileStatus::Deleted => (params.old_bytes.unwrap_or(b""), b""),
        _ => (
            params.old_bytes.unwrap_or(b""),
            params.new_bytes.unwrap_or(b""),
        ),
    };

    let (hunks, hunk_patch) = diff_buffers(old_buf, new_buf, params.context, params.mode);
    patch.push_str(&hunk_patch);

    let mut file = DiffFile::new(params.path);
    file.old_path = params.old_path.map(Path::to_path_buf);
    file.status = params.status;
    file.old_mode = params.old_mode.map(ToString::to_string);
    file.new_mode = params.new_mode.map(ToString::to_string);
    file.is_binary = false;
    file.has_file_headers = true;
    file.old_bytes = params.old_bytes.map(|b| b.len());
    file.new_bytes = params.new_bytes.map(|b| b.len());
    file.raw_hunks = hunks.clone();
    file.hunks = hunks;

    FileDiffResult { file, patch }
}

/// Generate only the structured [`DiffFile`] AST for a single file without
/// formatting unified diff patch text.
pub fn generate_file_diff_ast(params: FileDiffParams<'_>) -> DiffFile {
    generate_file_diff_ast_with_options(params, true)
}

/// Generate only the structured [`DiffFile`] AST for a single file without
/// formatting unified diff patch text, optionally skipping `raw_hunks`
/// duplication.
pub fn generate_file_diff_ast_with_options(
    params: FileDiffParams<'_>,
    include_raw_hunks: bool,
) -> DiffFile {
    let mut file = DiffFile::new(params.path);
    file.old_path = params.old_path.map(Path::to_path_buf);
    file.status = params.status;
    file.old_mode = params.old_mode.map(ToString::to_string);
    file.new_mode = params.new_mode.map(ToString::to_string);
    file.is_binary = params.is_binary;
    file.has_file_headers = true;
    file.old_bytes = params.old_bytes.map(|b| b.len());
    file.new_bytes = params.new_bytes.map(|b| b.len());

    if params.is_binary {
        return file;
    }

    let (old_buf, new_buf): (&[u8], &[u8]) = match params.status {
        FileStatus::Added | FileStatus::Untracked => (b"", params.new_bytes.unwrap_or(b"")),
        FileStatus::Deleted => (params.old_bytes.unwrap_or(b""), b""),
        _ => (
            params.old_bytes.unwrap_or(b""),
            params.new_bytes.unwrap_or(b""),
        ),
    };

    let hunks = diff_buffers_ast(old_buf, new_buf, params.context, params.mode);
    if include_raw_hunks {
        file.raw_hunks = hunks.clone();
    }
    file.hunks = hunks;
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_file_diff_scenarios() {
        // 1. Added text file
        let added = generate_file_diff(FileDiffParams {
            path: Path::new("added.rs"),
            old_path: None,
            old_bytes: None,
            new_bytes: Some(b"fn new_func() {}\n"),
            status: FileStatus::Added,
            old_mode: None,
            new_mode: Some("100644"),
            is_binary: false,
            context: 3,
            mode: WhitespaceMode::TrimEquality,
        });
        assert_eq!(added.file.status, FileStatus::Added);
        assert_eq!(added.file.hunks.len(), 1);
        assert!(
            added
                .patch
                .contains("new file mode 100644\n--- /dev/null\n+++ b/added.rs\n")
        );
        assert!(added.patch.contains("+fn new_func() {}\n"));

        // 2. Deleted text file
        let deleted = generate_file_diff(FileDiffParams {
            path: Path::new("deleted.rs"),
            old_path: None,
            old_bytes: Some(b"fn old_func() {}\n"),
            new_bytes: None,
            status: FileStatus::Deleted,
            old_mode: Some("100644"),
            new_mode: None,
            is_binary: false,
            context: 3,
            mode: WhitespaceMode::TrimEquality,
        });
        assert_eq!(deleted.file.status, FileStatus::Deleted);
        assert_eq!(deleted.file.hunks.len(), 1);
        assert!(
            deleted
                .patch
                .contains("deleted file mode 100644\n--- a/deleted.rs\n+++ /dev/null\n")
        );
        assert!(deleted.patch.contains("-fn old_func() {}\n"));

        // 3. Renamed file
        let renamed = generate_file_diff(FileDiffParams {
            path: Path::new("new_name.rs"),
            old_path: Some(Path::new("old_name.rs")),
            old_bytes: Some(b"same content\n"),
            new_bytes: Some(b"same content\n"),
            status: FileStatus::Renamed,
            old_mode: Some("100644"),
            new_mode: Some("100644"),
            is_binary: false,
            context: 3,
            mode: WhitespaceMode::TrimEquality,
        });
        assert_eq!(renamed.file.status, FileStatus::Renamed);
        assert_eq!(
            renamed.file.old_path.as_deref(),
            Some(Path::new("old_name.rs"))
        );
        assert!(renamed.file.hunks.is_empty());
        assert!(
            renamed
                .patch
                .contains("rename from old_name.rs\nrename to new_name.rs\n")
        );

        // 4. Binary file
        let binary = generate_file_diff(FileDiffParams {
            path: Path::new("image.png"),
            old_path: None,
            old_bytes: Some(b"\0\0PNG"),
            new_bytes: Some(b"\0\0PNG2"),
            status: FileStatus::Modified,
            old_mode: Some("100644"),
            new_mode: Some("100644"),
            is_binary: true,
            context: 3,
            mode: WhitespaceMode::TrimEquality,
        });
        assert!(binary.file.is_binary);
        assert!(binary.file.hunks.is_empty());
        assert!(
            binary
                .patch
                .contains("Binary files a/image.png and b/image.png differ\n")
        );
    }
}
