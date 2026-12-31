use std::{
    collections::HashSet,
    ffi::OsString,
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
    time::Instant,
};

use super::AppState;
use crate::{
    core::{
        DEFAULT_EXPAND_LINES, GitCompare, NotesScope, ReviewSpec, ReviewSubject,
        wire::PipelineOutput,
    },
    render::DiffuseTheme,
};

impl AppState {
    pub fn new(
        output: PipelineOutput,
        repo: String,
        notes_path: PathBuf,
        theme: DiffuseTheme,
    ) -> Self {
        let notes = (!repo.is_empty() && repo != "<unnamed>")
            .then(|| NotesScope::new(notes_path, repo.clone(), None));
        let spec = ReviewSpec::diff_stream(repo, Vec::new(), notes);
        Self::from_spec(output, spec, theme)
    }

    /// Construct an [`AppState`] directly from a canonical [`ReviewSpec`].
    pub fn from_spec(mut output: PipelineOutput, spec: ReviewSpec, theme: DiffuseTheme) -> Self {
        output
            .files
            .sort_by(|a, b| crate::file_browser::cmp_tree_path(&a.path, &b.path));
        let mut collapsed_files = HashSet::new();
        for (fi, f) in output.files.iter().enumerate() {
            if Self::should_default_collapse(f) {
                collapsed_files.insert(fi);
            }
        }

        let (flat, hunk_starts) =
            Self::build_visual_flat(&output, &collapsed_files, &HashSet::new());

        // Start on first coordinate row if available, or first row (e.g.
        // header)
        let start_row = flat
            .iter()
            .position(|r| Self::flat_coord(&output, false, r).is_some())
            .unwrap_or(0);
        let start_vis_line =
            if start_row > 0 && !output.files.is_empty() && !output.files[0].hunks.is_empty() {
                1
            } else {
                0
            };

        let hunk_meta = Self::build_hunk_meta(&output);

        let loaded_notes = spec
            .notes
            .as_ref()
            .map(NotesScope::load)
            .unwrap_or_default();
        let repo_display = spec.display_name();
        let commit_range = spec.commit_range();
        let mut state = Self {
            base_output: output,
            left_output: None,
            right_output: None,
            flat,
            row_idx: start_row,
            vis_line: start_vis_line,
            hover: None,
            scroll: 0,
            col_offset: 0,
            num_buffer: String::new(),
            syntax_on: true,
            word_diff: true,
            raw_diff: false,
            hunk_edit: false,
            show_help: false,
            help_scroll: 0,
            help_max_scroll: 0,
            help_inner_h: 0,
            search: None,
            note_draft: None,
            note_editor: None,
            editing_note_id: None,
            anchor: None,
            sel_pivot: None,
            confirmed_sel: None,
            subline_sel: None,
            pending_subline_anchor: None,
            subline_pivot: None,
            clicks: crate::app::click::ClickTracker::default(),
            pending_clipboard: None,
            shift_selecting: false,
            theme,
            repo: repo_display,
            spec,
            should_quit: false,
            status_message: None,
            last_undo: None,
            viewport_height: 20,
            screen_height: 24,
            show_resolved_notes: false,
            show_note_source: false,
            notes: loaded_notes,
            hunk_starts,
            hunk_meta,
            note_id_counter: 0,
            pending_editor: None,
            file_finder: None,
            command_palette: None,
            collapsed_files,
            expanded_mods: HashSet::new(),
            expand_mods: Some(false),
            old_line_num: crate::types::LineNumTracking::default(),
            new_line_num: crate::types::LineNumTracking::default(),
            show_old_line_gutter: None,
            show_file_browser: None,
            file_browser_scroll: 0,
            file_browser_scroll_exact: None,
            is_dragging_file_browser_scrollbar: false,
            file_browser_scrollbar_drag_grab: None,
            file_browser_scrollbar_drag_grab_exact: None,
            file_browser_hover: None,
            file_browser_hovered: false,
            last_diff_x: 0,
            last_file_browser_width: 0,
            last_file_browser_has_scrollbar: false,
            file_browser_tree: None,
            file_browser_last_synced_file: None,
            explicit_line_num_width: None,
            side_by_side: false,
            visual_context: crate::core::git::DEFAULT_CONTEXT_LINES,
            explicit_side_by_side: Some(false),
            projection_mode: crate::types::ProjectionMode::Unified,
            loading_files: HashSet::new(),
            loading_gate: None,
            gap_expand: None,
            on_demand_tx: None,
            on_demand_rx: None,
            search_scan_gen: 0,
            search_scan_cancel: Arc::new(AtomicBool::new(false)),
            search_scan_rx: None,
            last_content_width: 80,
            terminal_width: 80,
            is_dragging_scrollbar: false,
            scrollbar_drag_grab: None,
            scrollbar_drag_grab_exact: None,
            scrollbar_scroll_exact: None,
            last_viewport_start: 2,
            is_streaming: false,
            pending_force_reload: false,
            pending_notes_reload: None,
            commit_range,
            last_stream_activity: None,
            start_time: Instant::now(),
            expand_lines: DEFAULT_EXPAND_LINES,
            scroll_pin: None,
            auto_scroll_on_load: None,
            pending_file_jump: None,
            geo_cache: Default::default(),
            intrinsic_widths: None,
            last_modal_area: None,
        };
        state.sync_all_notes();
        state.recalculate_line_num_width();
        state
    }

    pub fn with_expand_lines(mut self, expand_lines: usize) -> Self {
        self.expand_lines = expand_lines;
        self
    }

    pub fn with_theme(mut self, theme: DiffuseTheme) -> Self {
        self.theme = theme;
        self
    }

    /// Replace the active theme at runtime, refreshing any active note-editor
    /// Markdown highlighter and bumping the content epoch.
    pub fn set_theme(&mut self, theme: DiffuseTheme) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        if let Some(ref mut editor) = self.note_editor {
            editor.set_highlighter(Some(crate::editor::markdown_highlighter(self.theme)));
        }
        self.bump_content();
    }

    pub fn with_commit_range(mut self, commit_range: Option<String>) -> Self {
        self.commit_range = commit_range;
        self
    }

    pub fn with_line_num_width(mut self, width: Option<usize>) -> Self {
        self.explicit_line_num_width = width.map(|w| w.min(diffuse_render::MAX_LINE_NUM_WIDTH));
        self.recalculate_line_num_width();
        self
    }

    pub fn with_show_resolved_notes(mut self, show_resolved: bool) -> Self {
        self.show_resolved_notes = show_resolved;
        self
    }

    pub fn with_show_note_source(mut self, show_source: bool) -> Self {
        self.show_note_source = show_source;
        self
    }

    pub fn with_expand_mods(mut self, expand_mods: Option<bool>) -> Self {
        self.expand_mods = expand_mods;
        if expand_mods == Some(true) {
            self.populate_all_expanded_mods();
            let (flat, hunk_starts) = self.build_current_flat();
            self.flat = flat;
            self.hunk_starts = hunk_starts;
            self.bump_content();
        }
        self
    }

    pub fn with_side_by_side(mut self, side_by_side: bool) -> Self {
        self.side_by_side = side_by_side;
        self.explicit_side_by_side = Some(side_by_side);
        let (flat, hunk_starts) = self.build_current_flat();
        self.flat = flat;
        self.hunk_starts = hunk_starts;
        self.bump_content();
        self
    }

    pub fn with_visual_context(mut self, visual_context: usize) -> Self {
        self.visual_context = visual_context;
        self
    }

    pub fn with_explicit_side_by_side(mut self, explicit: Option<bool>) -> Self {
        self.explicit_side_by_side = explicit;
        if let Some(sbs) = explicit {
            self.side_by_side = sbs;
            let (flat, hunk_starts) = self.build_current_flat();
            self.flat = flat;
            self.hunk_starts = hunk_starts;
            self.bump_content();
        }
        self
    }

    pub fn with_projection_mode(mut self, mode: crate::types::ProjectionMode) -> Self {
        self.projection_mode = mode;
        if mode != crate::types::ProjectionMode::Unified {
            self.side_by_side = false;
            self.raw_diff = false;
        }
        self.left_output = None;
        self.right_output = None;
        self.ensure_active_projection();
        self.hunk_meta = Self::build_hunk_meta(self.active_output());
        let (flat, hunk_starts) = self.build_current_flat();
        self.flat = flat;
        self.hunk_starts = hunk_starts;
        self.row_idx = self.row_idx.min(self.flat.len().saturating_sub(1));
        self.recalculate_line_num_width();
        self.bump_content();
        self
    }

    /// Replace the active [`ReviewSpec`], synchronizing cached display name,
    /// commit range, and notes state.
    pub fn with_spec(mut self, spec: ReviewSpec) -> Self {
        let prev_key = self.spec.notes.as_ref().map(|n| {
            (
                n.db_path.as_path(),
                n.format,
                (n.format == crate::core::notes::NotesStorageFormat::RepoKey)
                    .then_some(n.repo_key.as_str()),
            )
        });
        let next_key = spec.notes.as_ref().map(|n| {
            (
                n.db_path.as_path(),
                n.format,
                (n.format == crate::core::notes::NotesStorageFormat::RepoKey)
                    .then_some(n.repo_key.as_str()),
            )
        });
        if prev_key != next_key {
            self.notes = spec
                .notes
                .as_ref()
                .map(NotesScope::load)
                .unwrap_or_default();
        }
        self.repo = spec.display_name();
        self.commit_range = spec.commit_range();
        self.spec = spec;
        self.sync_all_notes();
        self
    }

    pub fn with_repo_context(
        self,
        repo_root: PathBuf,
        git_revs: Vec<OsString>,
        staged: bool,
    ) -> Self {
        let (revs, paths) = diffuse_core::parse_git_rev_and_pathspecs(Some(&repo_root), &git_revs);
        let compare = diffuse_git::Repository::open(&repo_root)
            .or_else(|_| diffuse_git::Repository::discover(&repo_root))
            .map_or_else(
                |_| GitCompare::from_args(&revs, staged),
                |r| GitCompare::resolve(&r, &revs, staged),
            );
        let canonical_root = repo_root
            .canonicalize()
            .unwrap_or_else(|_| repo_root.clone());
        let subject = ReviewSubject::Git {
            root: canonical_root,
            compare,
        };
        let notes = self.spec.notes.as_ref().map(|existing| {
            let repo_key = if existing.repo_key.is_empty() || existing.repo_key == "test" {
                subject.default_repo_key()
            } else {
                existing.repo_key.clone()
            };
            let rev_key = existing
                .rev_key
                .clone()
                .or_else(|| subject.default_rev_key());
            NotesScope::new(existing.db_path.clone(), repo_key, rev_key)
                .with_format(existing.format)
        });
        let spec = ReviewSpec {
            subject,
            paths,
            notes,
        };
        self.with_spec(spec)
    }

    /// Returns true if the user is in an active interaction modal or drafting
    /// state where reloading would disrupt ongoing user input.
    #[must_use]
    pub fn is_reload_deferred(&self) -> bool {
        self.note_draft.is_some()
            || self.file_finder.is_some()
            || self.show_help
            || self.is_dragging_scrollbar
            || self.anchor.is_some()
            || self.shift_selecting
            || self.pending_editor.is_some()
    }

    /// Explicitly override the repository key for review notes.
    pub fn with_repo_key(mut self, repo_key: Option<String>) -> Self {
        match repo_key.filter(|k| !k.is_empty()) {
            Some(key) => {
                if let Some(ref mut notes) = self.spec.notes {
                    notes.repo_key = key;
                } else {
                    self.spec.notes = Some(NotesScope::with_default_path(key, None));
                }
            }
            None => {
                self.spec.notes = None;
            }
        }
        self.sync_all_notes();
        self
    }

    /// Explicitly override the revision key for review notes.
    pub fn with_rev_key(mut self, rev_key: Option<String>) -> Self {
        if let Some(ref mut notes) = self.spec.notes {
            notes.rev_key = rev_key;
        }
        self.sync_all_notes();
        self
    }
}

#[cfg(test)]
mod tests {
    use crate::app::{AppState, temp_notes_path, tests::sample_output};

    #[test]
    fn test_with_theme_builder_sets_theme() {
        let state = AppState::new(
            sample_output(),
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        )
        .with_theme(crate::render::DiffuseTheme::dark());
        assert_eq!(state.theme, crate::render::DiffuseTheme::dark());
    }

    #[test]
    fn test_is_reload_deferred_guards_active_interactions() {
        let mut state = AppState::new(
            sample_output(),
            "repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );

        // Initial state: not deferred
        assert!(!state.is_reload_deferred());

        // 1. Note draft
        state.note_draft = Some("Drafting...".into());
        assert!(state.is_reload_deferred());
        state.note_draft = None;
        assert!(!state.is_reload_deferred());

        // 2. Help modal
        state.show_help = true;
        assert!(state.is_reload_deferred());
        state.show_help = false;
        assert!(!state.is_reload_deferred());

        // 3. File finder
        state.file_finder = Some(crate::finder::FileFinderState::new(
            &state.base_output.files,
            0,
            0,
        ));
        assert!(state.is_reload_deferred());
        state.file_finder = None;
        assert!(!state.is_reload_deferred());

        // 4. Scrollbar drag
        state.is_dragging_scrollbar = true;
        assert!(state.is_reload_deferred());
        state.is_dragging_scrollbar = false;
        assert!(!state.is_reload_deferred());

        // 5. Selection anchor
        state.anchor = Some(2);
        assert!(state.is_reload_deferred());
        state.anchor = None;
        assert!(!state.is_reload_deferred());

        // 6. Pending editor
        state.pending_editor = Some(crate::editor::EditorRequest {
            file: "a.rs".into(),
            line: 1,
            range: None,
        });
        assert!(state.is_reload_deferred());
        state.pending_editor = None;
        assert!(!state.is_reload_deferred());
    }

    #[test]
    fn test_adaptive_line_number_width_from_hunk_headers() {
        let diff = r#"diff --git a/test.rs b/test.rs
--- a/test.rs
+++ b/test.rs
@@ -1,3 +1,3 @@
 fn main() {
-    let x = 1;
+    let x = "this is a string";
 }
"#;
        let output = crate::core::pipeline::run_pipeline_full(
            diff,
            None,
            None,
            crate::core::PipelineOptions::default(),
        );

        let state = AppState::new(
            output,
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );

        // Initial state calculated directly from hunk header: max 3, width 1
        assert_eq!(state.new_line_num.max_num, 3);
        assert_eq!(state.new_line_num.width, 1);
        assert_eq!(state.old_line_num.max_num, 3);
        assert_eq!(state.old_line_num.width, 1);

        // Now test with larger line numbers (e.g. line 42)
        let diff_large = r#"diff --git a/big.rs b/big.rs
--- a/big.rs
+++ b/big.rs
@@ -40,3 +40,3 @@
 fn large() {
-    let old = 1;
+    let new = 2;
 }
"#;
        let output_large = crate::core::pipeline::run_pipeline_full(
            diff_large,
            None,
            None,
            crate::core::PipelineOptions::default(),
        );
        let state_large = AppState::new(
            output_large,
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );

        assert_eq!(state_large.new_line_num.max_num, 42);
        assert_eq!(state_large.new_line_num.width, 2);
        assert_eq!(state_large.old_line_num.max_num, 42);
        assert_eq!(state_large.old_line_num.width, 2);
    }

    #[test]
    fn test_explicit_line_num_width_override() {
        let diff = r#"diff --git a/test.rs b/test.rs
--- a/test.rs
+++ b/test.rs
@@ -1000,2 +1000,2 @@
-old 1
-old 2
+new 1
+new 2
"#;
        let output = crate::core::pipeline::run_pipeline_full(
            diff,
            None,
            None,
            crate::core::PipelineOptions::default(),
        );
        let mut state = AppState::new(
            output,
            "test_repo".into(),
            temp_notes_path(),
            crate::render::DiffuseTheme::dark(),
        );

        // Default adaptive: max line is 1001, width is 4, gutter is 8
        assert_eq!(state.new_line_num.width, 4);
        assert_eq!(state.gutter_width(), 8);

        // Override with 0 (hide line numbers entirely)
        state = state.with_line_num_width(Some(0));
        assert_eq!(state.new_line_num.width, 0);
        assert_eq!(state.gutter_width(), 4);

        let (lines, _, _, _, _) = state.render_diff_viewport_lines(80, 10, 0);
        // Find a rendered row (e.g. line with "old 1")
        let del_line = lines
            .iter()
            .find(|l| l.spans.iter().any(|s| s.content.contains("old 1")))
            .expect("must find del row");
        // With line_num_width 0, gutter has 4 columns: expand icon (" "),
        // box+mov space span ("  "), and '-' span
        assert_eq!(del_line.spans[0].content, " ");
        assert_eq!(del_line.spans[1].content, "  ");
        assert_eq!(del_line.spans[2].content, "-");

        // Override with 2 (numbers >= 100 truncate with ellipsis)
        state = state.with_line_num_width(Some(2));
        assert_eq!(state.new_line_num.width, 2);
        assert_eq!(state.gutter_width(), 6);

        let (lines_w2, _, _, _, _) = state.render_diff_viewport_lines(80, 10, 0);
        let del_line_w2 = lines_w2
            .iter()
            .find(|l| l.spans.iter().any(|s| s.content.contains("old 1")))
            .expect("must find del row");
        // Expand column " ", then leading box space + 1000 truncated to width 2
        // becomes " 1…" followed by " " and "-"
        assert_eq!(del_line_w2.spans[0].content, " ");
        assert_eq!(del_line_w2.spans[1].content, " 1…");
        assert_eq!(del_line_w2.spans[2].content, " ");
        assert_eq!(del_line_w2.spans[3].content, "-");

        // Override with 16
        state = state.with_line_num_width(Some(16));
        assert_eq!(state.new_line_num.width, 16);
        assert_eq!(state.gutter_width(), 20);

        // Reset override to None -> restores adaptive dynamic calculation
        state = state.with_line_num_width(None);
        assert_eq!(state.new_line_num.width, 4);
        assert_eq!(state.gutter_width(), 8);
    }
}
