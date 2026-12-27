use std::path::{Path, PathBuf};

use crate::core::{parse::path_display, wire::OutputFile};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileMatch {
    pub file_idx: usize,
    pub path: PathBuf,
    pub score: i64,
    pub match_indices: Vec<usize>,
}

#[derive(Clone, Debug)]
pub struct FileFinderState {
    pub query: String,
    pub selected_idx: usize,
    pub initial_row_idx: usize,
    pub initial_scroll: usize,
    pub matches: Vec<FileMatch>,
}

impl FileFinderState {
    pub fn new(files: &[OutputFile], initial_row_idx: usize, initial_scroll: usize) -> Self {
        let mut finder = Self {
            query: String::new(),
            selected_idx: 0,
            initial_row_idx,
            initial_scroll,
            matches: Vec::new(),
        };
        finder.update_matches(files);
        finder
    }

    pub fn update_matches(&mut self, files: &[OutputFile]) {
        let q = self.query.trim().to_lowercase();
        let mut results = Vec::new();

        for (idx, f) in files.iter().enumerate() {
            if q.is_empty() {
                results.push(FileMatch {
                    file_idx: idx,
                    path: f.path.clone(),
                    score: 0,
                    match_indices: Vec::new(),
                });
                continue;
            }

            if let Some((score, indices)) = score_match(&f.path, &q) {
                results.push(FileMatch {
                    file_idx: idx,
                    path: f.path.clone(),
                    score,
                    match_indices: indices,
                });
            }
        }

        if !q.is_empty() {
            results.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.path.cmp(&b.path)));
        }

        self.matches = results;
        if self.selected_idx >= self.matches.len() {
            self.selected_idx = 0;
        }
    }

    pub fn selected_file_idx(&self) -> Option<usize> {
        self.matches.get(self.selected_idx).map(|m| m.file_idx)
    }

    pub fn move_down(&mut self) {
        if !self.matches.is_empty() {
            self.selected_idx = (self.selected_idx + 1) % self.matches.len();
        }
    }

    pub fn move_up(&mut self) {
        if !self.matches.is_empty() {
            if self.selected_idx == 0 {
                self.selected_idx = self.matches.len() - 1;
            } else {
                self.selected_idx -= 1;
            }
        }
    }
}

/// Score a candidate path against query fragments.
/// Higher score means a better match.
pub fn score_match(path: &Path, query: &str) -> Option<(i64, Vec<usize>)> {
    let display = path_display(path);
    let lower_path = display.to_lowercase();
    let basename = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_else(|| lower_path.clone());
    let basename_offset = lower_path.len().saturating_sub(basename.len());
    score_text_match(&lower_path, &basename, basename_offset, query)
}

/// Score a lowercased `full` candidate string against whitespace-separated
/// query fragments, weighting matches inside `primary` (located at
/// `primary_offset` bytes inside `full`) higher than matches elsewhere.
///
/// Returns `(score, byte_indices_in_full)` when every fragment matches.
pub fn score_text_match(
    lower_full: &str,
    lower_primary: &str,
    primary_offset: usize,
    query: &str,
) -> Option<(i64, Vec<usize>)> {
    let lower_query = query.trim().to_lowercase();
    let fragments: Vec<&str> = lower_query.split_whitespace().collect();
    if fragments.is_empty() {
        return Some((0, Vec::new()));
    }

    let mut total_score = 0;
    let mut all_indices = Vec::new();

    for frag in fragments {
        if let Some(pos) = lower_primary.find(frag) {
            total_score += 100;
            if pos == 0 {
                total_score += 50; // Prefix bonus
            }
            let start = primary_offset + pos;
            all_indices.extend(start..start + frag.len());
        } else if let Some(pos) = lower_full.find(frag) {
            total_score += 40;
            if pos == 0 {
                total_score += 20;
            }
            all_indices.extend(pos..pos + frag.len());
        } else if let Some((fuzzy_score, indices)) = fuzzy_subsequence(lower_full, frag) {
            total_score += fuzzy_score;
            all_indices.extend(indices);
        } else {
            return None; // All fragments must match
        }
    }

    all_indices.sort_unstable();
    all_indices.dedup();

    Some((total_score, all_indices))
}

fn fuzzy_subsequence(text: &str, pattern: &str) -> Option<(i64, Vec<usize>)> {
    let mut text_chars = text.char_indices();
    let mut indices = Vec::new();
    let mut score = 10;

    for pch in pattern.chars() {
        let mut found = false;
        for (idx, tch) in text_chars.by_ref() {
            if tch == pch {
                indices.push(idx);
                score += 5;
                found = true;
                break;
            }
        }
        if !found {
            return None;
        }
    }

    Some((score, indices))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::counts::FileCounts;

    fn sample_file(path: &str) -> OutputFile {
        OutputFile {
            path: PathBuf::from(path),
            old_path: None,
            old_mode: None,
            new_mode: None,
            status: diffuse_core::FileStatus::Modified,
            new_line_count: 10,
            old_line_count: 10,
            new_content: Vec::new(),
            old_content: Vec::new(),
            hunks: Vec::new(),
            raw_hunks: Vec::new(),
            counts: FileCounts {
                adds: 1,
                dels: 0,
                mods: 0,
                movs: 0,
                notes: 0,
                ..Default::default()
            },
            fences: Vec::new(),
            notes: Vec::new(),
            content_runs: Vec::new(),
            is_binary: false,
            old_bytes: None,
            new_bytes: None,
            raw_source: None,
            load_state: diffuse_core::wire::FileLoadState::Loaded,
        }
    }

    #[test]
    fn test_file_finder_empty_query_lists_all_files() {
        let files = vec![
            sample_file("src/main.rs"),
            sample_file("src/tui/app.rs"),
            sample_file("Cargo.toml"),
        ];
        let finder = FileFinderState::new(&files, 0, 0);
        assert_eq!(finder.matches.len(), 3);
        assert_eq!(finder.selected_file_idx(), Some(0));
    }

    #[test]
    fn test_file_finder_basename_prefix_ranks_highest() {
        let files = vec![
            sample_file("src/tui/app.rs"),
            sample_file("src/application.rs"),
            sample_file("tests/app_test.rs"),
        ];
        let mut finder = FileFinderState::new(&files, 0, 0);
        finder.query = "app".to_string();
        finder.update_matches(&files);

        assert_eq!(finder.matches.len(), 3);
        // "src/tui/app.rs" and "src/application.rs" have basename prefix "app"
        assert_eq!(finder.matches[0].path, Path::new("src/application.rs"));
        assert_eq!(finder.matches[1].path, Path::new("src/tui/app.rs"));
    }

    #[test]
    fn test_file_finder_navigation() {
        let files = vec![
            sample_file("a.rs"),
            sample_file("b.rs"),
            sample_file("c.rs"),
        ];
        let mut finder = FileFinderState::new(&files, 0, 0);
        assert_eq!(finder.selected_file_idx(), Some(0));

        finder.move_down();
        assert_eq!(finder.selected_file_idx(), Some(1));

        finder.move_down();
        assert_eq!(finder.selected_file_idx(), Some(2));

        finder.move_down(); // wrap
        assert_eq!(finder.selected_file_idx(), Some(0));

        finder.move_up(); // wrap back
        assert_eq!(finder.selected_file_idx(), Some(2));
    }
}
