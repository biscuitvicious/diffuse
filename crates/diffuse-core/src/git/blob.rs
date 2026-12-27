use std::{collections::HashMap, path::Path};

/// Batch-load file blob contents using native Gitoxide.
pub fn load_git_blobs_batch(repo_root: &Path, specs: &[String]) -> HashMap<String, String> {
    load_git_blobs_native(repo_root, specs)
}

/// Load file blob contents directly using the native `diffuse-git` object
/// database.
pub fn load_git_blobs_native(repo_root: &Path, specs: &[String]) -> HashMap<String, String> {
    if let Ok(repo) = diffuse_git::Repository::open(repo_root) {
        repo.load_blobs_text_batch(specs)
    } else {
        HashMap::new()
    }
}

/// Load a git blob text and byte size.
pub fn load_git_blob(
    repo_root: &Path,
    ref_str: &str,
    path: impl AsRef<Path>,
) -> (Option<String>, Option<usize>) {
    if let Ok(repo) = diffuse_git::Repository::open(repo_root)
        && let Some(blob) = repo.load_blob(ref_str, path)
    {
        let size = blob.size();
        let text = blob.as_str().map(ToString::to_string);
        return (text, Some(size));
    }
    (None, None)
}

#[cfg(test)]
mod tests {
    use diffuse_git::testing::{commit_files, init_repo};

    use super::*;

    #[test]
    fn test_load_git_blobs_batch() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();

        let repo = init_repo(dir).unwrap();
        commit_files(
            &repo,
            "commit1",
            &[("f1.txt", "content 1\n"), ("f2.txt", "content 2\n")],
        )
        .unwrap();
        commit_files(&repo, "commit2", &[("f1.txt", "content 1 mod\n")]).unwrap();

        let specs = vec![
            "HEAD:f1.txt".to_string(),
            "HEAD:f2.txt".to_string(),
            "HEAD~1:f1.txt".to_string(),
            "HEAD:nonexistent.txt".to_string(),
        ];

        let blobs = load_git_blobs_batch(dir, &specs);
        assert_eq!(
            blobs.get("HEAD:f1.txt").map(|s| s.as_str()),
            Some("content 1 mod\n")
        );
        assert_eq!(
            blobs.get("HEAD:f2.txt").map(|s| s.as_str()),
            Some("content 2\n")
        );
        assert_eq!(
            blobs.get("HEAD~1:f1.txt").map(|s| s.as_str()),
            Some("content 1\n")
        );
        assert!(!blobs.contains_key("HEAD:nonexistent.txt"));
    }

    #[test]
    fn test_load_git_blobs_native() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();

        let repo = init_repo(dir).unwrap();
        commit_files(
            &repo,
            "native1",
            &[("f1.txt", "hello native\n"), ("f2.txt", "world native\n")],
        )
        .unwrap();
        commit_files(&repo, "native2", &[("f1.txt", "hello native mod\n")]).unwrap();

        let specs = vec![
            "HEAD:f1.txt".to_string(),
            "HEAD:f2.txt".to_string(),
            "HEAD~1:f1.txt".to_string(),
            "HEAD:missing.txt".to_string(),
        ];

        let blobs = load_git_blobs_native(dir, &specs);
        assert_eq!(
            blobs.get("HEAD:f1.txt").map(|s| s.as_str()),
            Some("hello native mod\n")
        );
        assert_eq!(
            blobs.get("HEAD:f2.txt").map(|s| s.as_str()),
            Some("world native\n")
        );
        assert_eq!(
            blobs.get("HEAD~1:f1.txt").map(|s| s.as_str()),
            Some("hello native\n")
        );
        assert!(!blobs.contains_key("HEAD:missing.txt"));
    }
}
