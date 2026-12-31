//! Notes database persistence, query engine, and in-memory mutation operations.

use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Deserializer, Serialize, Serializer, ser::SerializeMap};
use serde_json::Value;

use super::note::{NoteLocation, NoteStatus, ReviewNote, reply_to_note_text};
use crate::parse::path_display;

/// On-disk JSON layout of a notes database file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NotesStorageFormat {
    /// Keyed 3-level layout (`repo_key -> rev_key -> file_path ->
    /// [ReviewNote]`), used by the shared user-state fallback and explicitly
    /// keyed `--notes-file` databases.
    #[default]
    RepoKey,
    /// Unwrapped 2-level layout (`rev_key -> file_path -> [ReviewNote]`),
    /// stored in `<git-dir>/diffuse/notes.json` and used by standalone
    /// `--notes-file` databases.
    NoRepoKey,
}

/// Multi-repository on-disk notes wrapper:
/// `repo_key -> rev_key -> file_path -> list of notes`.
pub type MultiRepoNotesDB = HashMap<String, NotesDB>;

/// Lossy-safe serializer for the innermost `PathBuf -> Vec<ReviewNote>` map so
/// non-UTF-8 file keys degrade cleanly instead of failing JSON serialization.
struct SerializableFileMap<'a>(&'a HashMap<PathBuf, Vec<ReviewNote>>);

impl Serialize for SerializableFileMap<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (path, notes) in self.0 {
            map.serialize_entry(path_display(path).as_ref(), notes)?;
        }
        map.end()
    }
}

/// Repo-resolved in-memory notes database:
/// `rev_key -> file_path -> list of notes`.
///
/// The internal maps are kept private so empty note lists, empty file entries,
/// and empty revision entries are always pruned; [`NotesDB::is_empty`] is
/// therefore always equivalent to `self.note_count() == 0`.
///
/// The outer `repo_key` layer used by shared multi-repository files exists
/// solely at the persistence boundary (see [`MultiRepoNotesDB`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotesDB {
    revs: HashMap<String, HashMap<PathBuf, Vec<ReviewNote>>>,
}

impl Serialize for NotesDB {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.revs.len()))?;
        for (rev, files) in &self.revs {
            map.serialize_entry(rev, &SerializableFileMap(files))?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for NotesDB {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut revs =
            HashMap::<String, HashMap<PathBuf, Vec<ReviewNote>>>::deserialize(deserializer)?;
        for file_map in revs.values_mut() {
            file_map.retain(|_, notes| !notes.is_empty());
        }
        revs.retain(|_, file_map| !file_map.is_empty());
        Ok(Self { revs })
    }
}

impl NotesDB {
    /// Construct an empty notes database.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Load a repo-resolved [`NotesDB`] from disk according to `format`.
    ///
    /// For [`NotesStorageFormat::NoRepoKey`], `repo_key` is ignored and the
    /// entire file is loaded directly. For [`NotesStorageFormat::RepoKey`],
    /// only the subtree under `repo_key` is returned (empty if `repo_key` is
    /// `None` or empty).
    #[must_use]
    pub fn load(path: &Path, format: NotesStorageFormat, repo_key: Option<&str>) -> Self {
        match format {
            NotesStorageFormat::NoRepoKey => fs::read_to_string(path)
                .ok()
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_default(),
            NotesStorageFormat::RepoKey => {
                let Some(key) = repo_key.filter(|k| !k.is_empty()) else {
                    return Self::new();
                };
                load_multi_repo_notes(path).remove(key).unwrap_or_default()
            }
        }
    }

    /// Save this repo-resolved [`NotesDB`] to disk according to `format`.
    ///
    /// For [`NotesStorageFormat::RepoKey`], reads the existing multi-repository
    /// file first and updates (or removes, when `self` is empty) only the entry
    /// for `repo_key`, preserving notes belonging to other repositories.
    pub fn save(
        &self,
        path: &Path,
        format: NotesStorageFormat,
        repo_key: Option<&str>,
    ) -> io::Result<()> {
        match format {
            NotesStorageFormat::NoRepoKey => write_notes_json(path, self),
            NotesStorageFormat::RepoKey => {
                let mut multi = load_multi_repo_notes(path);
                if let Some(key) = repo_key.filter(|k| !k.is_empty()) {
                    if self.is_empty() {
                        multi.remove(key);
                    } else {
                        multi.insert(key.to_string(), self.clone());
                    }
                }
                save_multi_repo_notes(path, &multi)
            }
        }
    }

    /// Remove all notes from the database.
    pub fn clear(&mut self) {
        self.revs.clear();
    }

    /// Whether the database contains zero notes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.revs.is_empty()
    }

    /// Total number of notes stored across all revisions and files.
    #[must_use]
    pub fn note_count(&self) -> usize {
        self.revs
            .values()
            .flat_map(|file_map| file_map.values())
            .map(Vec::len)
            .sum()
    }

    /// Iterate over all revision keys currently present in the database.
    pub fn rev_keys(&self) -> impl Iterator<Item = &str> {
        self.revs.keys().map(String::as_str)
    }

    /// Whether `rev_key` has at least one note in the database.
    #[must_use]
    pub fn contains_rev(&self, rev_key: &str) -> bool {
        self.revs.contains_key(rev_key)
    }

    /// Iterate over `(file_path, note)` pairs stored under `rev_key`.
    pub fn notes_for_rev(&self, rev_key: &str) -> impl Iterator<Item = (&Path, &ReviewNote)> {
        self.revs.get(rev_key).into_iter().flat_map(|file_map| {
            file_map
                .iter()
                .flat_map(|(file, notes)| notes.iter().map(move |note| (file.as_path(), note)))
        })
    }

    /// Get all notes for a specific revision and file.
    pub fn notes_for_file(
        &self,
        rev_key: &str,
        file: impl AsRef<Path>,
    ) -> impl Iterator<Item = &ReviewNote> {
        let file = file.as_ref();
        self.revs
            .get(rev_key)
            .and_then(|file_map| file_map.get(file))
            .into_iter()
            .flatten()
    }

    /// Query notes for a specific file path within the database.
    ///
    /// When `rev_key` is specified, matches exact `rev_key` first, then
    /// compatible commit/range prefixes via [`commit_spec_matches`].
    /// When `rev_key` is `None`, queries notes across all revisions in sorted
    /// revision-key order.
    #[must_use]
    pub fn query_for_file(
        &self,
        rev_key: Option<&str>,
        file: impl AsRef<Path>,
    ) -> Vec<&ReviewNote> {
        let file = file.as_ref();
        if let Some(target_rev) = rev_key {
            if let Some(file_map) = self.revs.get(target_rev)
                && let Some(notes) = file_map.get(file)
                && !notes.is_empty()
            {
                return notes.iter().collect();
            }
            let mut matched: Vec<(&String, &HashMap<PathBuf, Vec<ReviewNote>>)> = self
                .revs
                .iter()
                .filter(|(k, _)| commit_spec_matches(target_rev, k))
                .collect();
            matched.sort_by(|a, b| a.0.cmp(b.0));
            return matched
                .into_iter()
                .filter_map(|(_, file_map)| file_map.get(file))
                .flatten()
                .collect();
        }

        if let Some(file_map) = self.revs.get("")
            && let Some(notes) = file_map.get(file)
            && !notes.is_empty()
        {
            return notes.iter().collect();
        }

        let mut rev_keys: Vec<&String> = self.revs.keys().collect();
        rev_keys.sort();
        rev_keys
            .into_iter()
            .filter_map(|k| self.revs.get(k))
            .filter_map(|file_map| file_map.get(file))
            .flatten()
            .collect()
    }

    /// Query all distinct sorted file paths that have notes for the given
    /// optional revision.
    #[must_use]
    pub fn files(&self, rev_key: Option<&str>) -> Vec<PathBuf> {
        let mut files = HashSet::new();
        if let Some(target_rev) = rev_key {
            if let Some(file_map) = self.revs.get(target_rev) {
                for (f, notes) in file_map {
                    if !notes.is_empty() {
                        files.insert(f.clone());
                    }
                }
            }
            for (cand_rev, file_map) in &self.revs {
                if cand_rev != target_rev && commit_spec_matches(target_rev, cand_rev) {
                    for (f, notes) in file_map {
                        if !notes.is_empty() {
                            files.insert(f.clone());
                        }
                    }
                }
            }
        } else {
            for file_map in self.revs.values() {
                for (f, notes) in file_map {
                    if !notes.is_empty() {
                        files.insert(f.clone());
                    }
                }
            }
        }

        let mut sorted: Vec<PathBuf> = files.into_iter().collect();
        sorted.sort();
        sorted
    }

    /// Get all notes in the database.
    pub fn all_notes(&self) -> impl Iterator<Item = &ReviewNote> {
        self.revs
            .values()
            .flat_map(|file_map| file_map.values())
            .flatten()
    }

    /// Return a copy of the database restricted to non-resolved notes.
    ///
    /// Empty per-file and per-revision maps are pruned after removal.
    #[must_use]
    pub fn without_resolved(&self) -> Self {
        let mut out = self.clone();
        for file_map in out.revs.values_mut() {
            for notes in file_map.values_mut() {
                notes.retain(|n| !n.status.is_resolved());
            }
            file_map.retain(|_, notes| !notes.is_empty());
        }
        out.revs.retain(|_, file_map| !file_map.is_empty());
        out
    }

    /// Return a new [`NotesDB`] containing only the specified revision keys.
    #[must_use]
    pub fn select_revs(&self, rev_keys: &[&str]) -> Self {
        let mut out = Self::new();
        for rev in rev_keys {
            if let Some(file_map) = self.revs.get(*rev)
                && !file_map.is_empty()
            {
                out.revs.insert((*rev).to_string(), file_map.clone());
            }
        }
        out
    }

    /// Add a note to the database for a given revision.
    pub fn add(&mut self, rev_key: &str, note: ReviewNote) {
        self.revs
            .entry(rev_key.to_string())
            .or_default()
            .entry(note.file.clone())
            .or_default()
            .push(note);
    }

    /// Remove line notes overlapping the line range `[start, end]` on either
    /// diff side, returning the removed notes.
    pub fn take_in_range(
        &mut self,
        rev_key: &str,
        file: impl AsRef<Path>,
        start: u32,
        end: u32,
    ) -> Vec<ReviewNote> {
        let file = file.as_ref();
        let Some(file_map) = self.revs.get_mut(rev_key) else {
            return Vec::new();
        };
        let Some(list) = file_map.get_mut(file) else {
            return Vec::new();
        };
        let mut removed = Vec::new();
        let mut kept = Vec::with_capacity(list.len());
        for n in list.drain(..) {
            let note_range = match &n.location {
                NoteLocation::File => {
                    kept.push(n);
                    continue;
                }
                NoteLocation::Line { coord } => {
                    let num = coord.new_line_num.or(coord.old_line_num);
                    match num {
                        Some(num) => (num.get(), num.get()),
                        None => {
                            kept.push(n);
                            continue;
                        }
                    }
                }
                NoteLocation::Range { start: s, end: e } => {
                    let s_num = s.new_line_num.or(s.old_line_num);
                    let e_num = e.new_line_num.or(e.old_line_num);
                    match (s_num, e_num) {
                        (Some(sn), Some(en)) => (sn.get(), en.get()),
                        _ => {
                            kept.push(n);
                            continue;
                        }
                    }
                }
            };
            let (n_start, n_end) = note_range;
            if n_end < start || n_start > end {
                kept.push(n);
            } else {
                removed.push(n);
            }
        }
        *list = kept;
        if list.is_empty() {
            file_map.remove(file);
            if file_map.is_empty() {
                self.revs.remove(rev_key);
            }
        }
        removed
    }

    /// Remove line notes overlapping the line range `[start, end]` on either
    /// diff side. Returns the number of removed notes.
    pub fn remove_in_range(
        &mut self,
        rev_key: &str,
        file: impl AsRef<Path>,
        start: u32,
        end: u32,
    ) -> usize {
        self.take_in_range(rev_key, file, start, end).len()
    }

    /// Remove all file-level notes for a file (notes whose location is
    /// [`NoteLocation::File`]). Returns the number of removed notes.
    pub fn remove_file_notes(&mut self, rev_key: &str, file: impl AsRef<Path>) -> usize {
        let file = file.as_ref();
        let Some(file_map) = self.revs.get_mut(rev_key) else {
            return 0;
        };
        let Some(list) = file_map.get_mut(file) else {
            return 0;
        };
        let before = list.len();
        list.retain(|n| !n.location.is_file());
        let removed = before - list.len();
        if list.is_empty() {
            file_map.remove(file);
            if file_map.is_empty() {
                self.revs.remove(rev_key);
            }
        }
        removed
    }

    /// Remove a specific note matching the rev, file, and unique `note_id`.
    /// Returns `true` if a note was removed, `false` otherwise.
    pub fn remove_by_id(&mut self, rev_key: &str, file: impl AsRef<Path>, note_id: &str) -> bool {
        let file = file.as_ref();
        let Some(file_map) = self.revs.get_mut(rev_key) else {
            return false;
        };
        let Some(list) = file_map.get_mut(file) else {
            return false;
        };
        let before = list.len();
        list.retain(|n| n.id != note_id);
        let removed = list.len() < before;
        if list.is_empty() {
            file_map.remove(file);
            if file_map.is_empty() {
                self.revs.remove(rev_key);
            }
        }
        removed
    }

    /// Update the text of a specific note matching the rev, file, and unique
    /// `note_id`. Returns `true` if the note was found and updated, `false`
    /// otherwise.
    pub fn update_text(
        &mut self,
        rev_key: &str,
        file: impl AsRef<Path>,
        note_id: &str,
        new_text: String,
    ) -> bool {
        let file = file.as_ref();
        let Some(file_map) = self.revs.get_mut(rev_key) else {
            return false;
        };
        let Some(list) = file_map.get_mut(file) else {
            return false;
        };
        if let Some(note) = list.iter_mut().find(|n| n.id == note_id) {
            note.text = new_text;
            true
        } else {
            false
        }
    }

    /// Set the lifecycle status of a specific note matching rev, file, and
    /// `note_id`.
    pub fn set_status_by_id(
        &mut self,
        rev_key: &str,
        file: impl AsRef<Path>,
        note_id: &str,
        status: NoteStatus,
    ) -> bool {
        let file = file.as_ref();
        let Some(file_map) = self.revs.get_mut(rev_key) else {
            return false;
        };
        let Some(list) = file_map.get_mut(file) else {
            return false;
        };
        if let Some(note) = list.iter_mut().find(|n| n.id == note_id) {
            note.status = status;
            true
        } else {
            false
        }
    }

    /// Mark a specific note as resolved (`NoteStatus::Resolved`).
    #[inline]
    pub fn resolve_by_id(&mut self, rev_key: &str, file: impl AsRef<Path>, note_id: &str) -> bool {
        self.set_status_by_id(rev_key, file, note_id, NoteStatus::Resolved)
    }

    /// Reopen a specific note back to open status (`NoteStatus::Open`).
    #[inline]
    pub fn reopen_by_id(&mut self, rev_key: &str, file: impl AsRef<Path>, note_id: &str) -> bool {
        self.set_status_by_id(rev_key, file, note_id, NoteStatus::Open)
    }

    /// Reply to a specific note by prepending reply text and blockquoting
    /// original text. Optionally updates the note's status.
    pub fn reply_by_id(
        &mut self,
        rev_key: &str,
        file: impl AsRef<Path>,
        note_id: &str,
        reply: &str,
        status: Option<NoteStatus>,
    ) -> bool {
        let file = file.as_ref();
        let Some(file_map) = self.revs.get_mut(rev_key) else {
            return false;
        };
        let Some(list) = file_map.get_mut(file) else {
            return false;
        };
        if let Some(note) = list.iter_mut().find(|n| n.id == note_id) {
            note.text = reply_to_note_text(&note.text, reply);
            if let Some(s) = status {
                note.status = s;
            }
            true
        } else {
            false
        }
    }

    /// Find a note and its rev and file path by exact note ID.
    #[must_use]
    pub fn find_by_id(&self, note_id: &str) -> Option<(&str, &Path, &ReviewNote)> {
        for (rev, file_map) in &self.revs {
            for (file, notes) in file_map {
                if let Some(note) = notes.iter().find(|n| n.id == note_id) {
                    return Some((rev.as_str(), file.as_path(), note));
                }
            }
        }
        None
    }

    /// Set a note's lifecycle status searching across all revisions and files.
    pub fn set_status(&mut self, note_id: &str, status: NoteStatus) -> bool {
        for file_map in self.revs.values_mut() {
            for notes in file_map.values_mut() {
                if let Some(note) = notes.iter_mut().find(|n| n.id == note_id) {
                    note.status = status;
                    return true;
                }
            }
        }
        false
    }

    /// Find a note by ID (or ID prefix) within the database.
    ///
    /// Matches exact note ID first; if none match, matches note ID prefix.
    #[must_use]
    pub fn find(&self, id_or_prefix: &str) -> Option<(&str, &Path, &ReviewNote)> {
        // 1. Exact ID match pass.
        if let Some(found) = self.find_by_id(id_or_prefix) {
            return Some(found);
        }

        // 2. Prefix match pass.
        for (rev, file_map) in &self.revs {
            for (file, notes) in file_map {
                if let Some(note) = notes.iter().find(|n| n.id.starts_with(id_or_prefix)) {
                    return Some((rev.as_str(), file.as_path(), note));
                }
            }
        }

        None
    }

    /// Mutate a note found by ID (or prefix) within the database.
    pub fn update<F>(&mut self, id_or_prefix: &str, mut f: F) -> bool
    where
        F: FnMut(&mut ReviewNote),
    {
        let found = self
            .find(id_or_prefix)
            .map(|(rev, file, note)| (rev.to_string(), file.to_path_buf(), note.id.clone()));

        if let Some((rev, file, note_id)) = found
            && let Some(file_map) = self.revs.get_mut(&rev)
            && let Some(notes) = file_map.get_mut(&file)
            && let Some(note) = notes.iter_mut().find(|n| n.id == note_id)
        {
            f(note);
            return true;
        }
        false
    }

    /// Delete a note by ID (or prefix) within the database.
    pub fn delete(&mut self, id_or_prefix: &str) -> bool {
        let found = self
            .find(id_or_prefix)
            .map(|(rev, file, note)| (rev.to_string(), file.to_path_buf(), note.id.clone()));

        if let Some((rev, file, note_id)) = found
            && let Some(file_map) = self.revs.get_mut(&rev)
            && let Some(notes) = file_map.get_mut(&file)
        {
            let before = notes.len();
            notes.retain(|n| n.id != note_id);
            let removed = notes.len() < before;
            if notes.is_empty() {
                file_map.remove(&file);
                if file_map.is_empty() {
                    self.revs.remove(&rev);
                }
            }
            return removed;
        }
        false
    }
}

fn write_notes_json<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let raw = serde_json::to_string_pretty(value)?;
    fs::write(path, raw)
}

/// Detect the on-disk layout of a non-empty notes JSON file from its nesting
/// depth.
///
/// Returns `Some(NoRepoKey)` for 2-level (`rev -> file -> [ReviewNote]`),
/// `Some(RepoKey)` for 3-level (`repo -> rev -> file -> [ReviewNote]`), and
/// `None` when the file is missing, unreadable, invalid JSON, or empty.
pub fn detect_notes_format(path: &Path) -> Option<NotesStorageFormat> {
    let raw = fs::read_to_string(path).ok()?;
    let Value::Object(top) = serde_json::from_str(&raw).ok()? else {
        return None;
    };
    for lvl1 in top.values() {
        if let Value::Object(lvl1_obj) = lvl1 {
            for lvl2 in lvl1_obj.values() {
                if lvl2.is_array() {
                    return Some(NotesStorageFormat::NoRepoKey);
                }
                if lvl2.is_object() {
                    return Some(NotesStorageFormat::RepoKey);
                }
            }
        }
    }
    None
}

/// Load a full multi-repository notes wrapper from disk. Returns an empty map
/// if the file does not exist or fails to parse.
pub fn load_multi_repo_notes(path: &Path) -> MultiRepoNotesDB {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

/// Save a full multi-repository notes wrapper to disk.
pub fn save_multi_repo_notes(path: &Path, db: &MultiRepoNotesDB) -> io::Result<()> {
    write_notes_json(path, db)
}

/// Check if a commit or range specification matches a candidate hash/range from
/// the database.
///
/// Supports prefix matching for single commits as well as dual-endpoint prefix
/// matching for commit ranges (`base..tip`). Single-commit targets never match
/// range candidates, and range targets never match single-commit candidates.
#[inline]
pub(crate) fn commit_spec_matches(target_spec: &str, candidate_hash: &str) -> bool {
    if target_spec.is_empty() || candidate_hash.is_empty() {
        return target_spec == candidate_hash;
    }
    if let Some((target_base, target_tip)) = target_spec.split_once("..") {
        if let Some((c_base, c_tip)) = candidate_hash.split_once("..") {
            (target_base.starts_with(c_base) || c_base.starts_with(target_base))
                && (target_tip.starts_with(c_tip) || c_tip.starts_with(target_tip))
        } else {
            false
        }
    } else if candidate_hash.contains("..") {
        false
    } else {
        target_spec.starts_with(candidate_hash) || candidate_hash.starts_with(target_spec)
    }
}

#[cfg(test)]
mod tests;
