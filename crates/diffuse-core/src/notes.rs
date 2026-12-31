//! Note storage, persistence, and line anchoring for review notes.

pub mod anchor;
pub mod note;
pub mod path;
pub mod store;

pub use anchor::{DiffCoord, LineHash, note_anchors_in_context_lines, note_anchors_in_rows};
pub use note::{
    LineNum, NoteLocation, NoteStatus, ReviewNote, normalize_note_text, note_line_span,
    reply_to_note_text,
};
pub use path::{
    default_notes_path, default_state_dir, default_state_path, generate_note_id, git_notes_path,
    head_commit, notes_commit, now_millis, resolve_notes_location,
};
pub(crate) use store::commit_spec_matches;
pub use store::{
    MultiRepoNotesDB, NotesDB, NotesStorageFormat, add_note, all_notes, delete_note_in_repo,
    detect_notes_format, find_note_by_id, find_note_in_repo, load_multi_repo_notes, load_notes,
    note_files_for_repo, notes_for_file, open_note_by_id, query_notes_for_file, remove_file_notes,
    remove_note_by_id, remove_notes_in_range, reopen_note_by_id, reply_to_note_by_id,
    resolve_note_by_id, save_multi_repo_notes, save_notes, set_note_status_by_id,
    set_note_status_in_repo, take_notes_in_range, update_note_in_repo, update_note_text,
    without_resolved,
};

pub use crate::pipeline::note_runs;

#[cfg(test)]
mod tests {
    use diffuse_syntax::color::TokenColor;

    use super::*;

    #[test]
    fn test_note_runs_inline() {
        let text = "This is **bold** and `code` span";
        let runs = note_runs(text);

        let texts: Vec<&str> = runs.iter().map(|t| t.text.as_ref()).collect();
        assert_eq!(
            texts,
            vec![
                "This is ", "**", "bold", "**", " and ", "`", "code", "`", " span"
            ]
        );

        let colors: Vec<TokenColor> = runs.iter().map(|t| t.color).collect();
        assert_eq!(colors[0], TokenColor::Default);
        assert_eq!(colors[2], TokenColor::Bold);
        assert_eq!(colors[6], TokenColor::Code);
    }

    #[test]
    fn test_note_runs_underscores_and_asterisks() {
        let text = "**Markdown** __note!__ and *italic* _also italic_";
        let runs = note_runs(text);

        let texts: Vec<&str> = runs.iter().map(|t| t.text.as_ref()).collect();
        assert_eq!(
            texts,
            vec![
                "**",
                "Markdown",
                "**",
                " ",
                "__",
                "note!",
                "__",
                " and ",
                "*",
                "italic",
                "*",
                " ",
                "_",
                "also italic",
                "_"
            ]
        );

        let colors: Vec<TokenColor> = runs.iter().map(|t| t.color).collect();
        assert_eq!(
            colors,
            vec![
                TokenColor::Delimiter,
                TokenColor::Bold,
                TokenColor::Delimiter,
                TokenColor::Default,
                TokenColor::Delimiter,
                TokenColor::Bold,
                TokenColor::Delimiter,
                TokenColor::Default,
                TokenColor::Delimiter,
                TokenColor::Italic,
                TokenColor::Delimiter,
                TokenColor::Default,
                TokenColor::Delimiter,
                TokenColor::Italic,
                TokenColor::Delimiter,
            ]
        );
    }

    #[test]
    fn test_note_runs_multiline_html_behavior() {
        let input = "  Hello   `world`  \n\nand   **bold text**  ";
        let runs = note_runs(input);
        let full_rendered: String = runs.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(full_rendered, "Hello `world` and **bold text**");
    }
}
