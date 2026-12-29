//! TUI Command Model — declarative representation of user actions and intents.

/// Algebraic coalescing behavior when consecutive commands arrive in the same
/// drained input batch (outside modal dialogs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoalescePolicy {
    /// Accumulate repeat counts (`N` consecutive events fold into one execution
    /// of count `N`; opposite directional pairs cancel to their net delta).
    Additive,
    /// Absolute-state overwrite: retain only the latest event in a consecutive
    /// run (e.g. `MouseDrag`, `MoveToTop`, `MoveToBottom`, `ForceReload`).
    ReplaceLast,
    /// Self-inverse toggle (`A + A = ∅`): adjacent identical toggles cancel in
    /// pairs so `2k` repeats perform zero work and `2k + 1` perform one toggle.
    Toggle,
    /// Never coalesce (modal transitions, clicks/releases, git/note mutations).
    Never,
}

/// High-level user commands dispatched to update application state.
#[derive(Clone, Debug, PartialEq)]
pub enum TuiCommand {
    /// Exit the application.
    Quit,
    /// Dismiss the active modal, cancel selection, or clear transient state
    /// (Esc).
    Dismiss,

    // --- Navigation ---
    MoveUp(usize),
    MoveDown(usize),
    SelectUp(usize),
    SelectDown(usize),
    PageUp,
    PageDown,
    HalfPageUp,
    HalfPageDown,
    MoveToTop,
    MoveToBottom,
    ScrollLeft(usize),
    ScrollRight(usize),
    JumpHunkPrev,
    JumpHunkNext,
    JumpFilePrev,
    JumpFileNext,
    JumpToLine(u32),
    JumpOpposingSide,

    // --- Mode Toggles ---
    ToggleSyntax,
    ToggleWordDiff,
    ToggleRawDiff,
    ToggleOldLineGutter,
    ToggleFileBrowser,
    ToggleSideBySide,
    ToggleProjectionLeft,
    ToggleProjectionRight,
    SetProjectionMode(crate::types::ProjectionMode),
    ToggleHelp,
    ToggleTheme,
    ToggleStaged,
    ToggleHunkEdit,
    ForceReload,

    ToggleCollapseFile(Option<usize>),
    ToggleExpandAllMods,
    ExpandAllHidden,
    ExpandCurrentHunkContext,
    ExpandCurrentHunkAbove,
    ExpandCurrentHunkBelow,
    CollapseCurrentHunkAbove,
    CollapseCurrentHunkBelow,
    ResetCurrentHunkContext,
    ResetAllContext,

    // --- Modals & Dialogs ---
    OpenFileFinder,
    CloseFileFinder,
    ConfirmFileFinder,
    UpdateFileFinderQuery(String),
    OpenCommandPalette,
    CloseCommandPalette,
    ConfirmCommandPalette,

    // --- Find-All Search ---
    StartSearch(crate::app::SearchDirection),
    SearchNext,
    SearchPrev,
    SearchCancel,

    // --- Selection & Editing ---
    ToggleSelection,
    ClearSelection,
    OpenEditor,

    // --- Git Actions ---
    Stage,
    Unstage,
    Discard,
    UnstageFile,
    DiscardFile,
    Undo,

    // --- Notes ---
    StartNoteDraft,
    CommitNoteDraft,
    CancelNoteDraft,
    DeleteNote,
    CycleNoteStatus,
    ToggleShowResolvedNotes,
    ToggleShowNoteSource,

    // --- Selection & Clipboard ---
    FlipSelectionSide,
    CopySelection,

    // --- Mouse & Layout Interaction ---
    MouseClick {
        row: usize,
        col: usize,
        shift: bool,
        ctrl: bool,
    },
    MouseExtendSelection {
        row: usize,
        col: usize,
    },
    MouseExtendDrag {
        row: usize,
        col: usize,
    },
    MouseScrollUp {
        n: usize,
        row: usize,
        col: usize,
    },
    MouseScrollDown {
        n: usize,
        row: usize,
        col: usize,
    },
    MouseDrag {
        row: usize,
        col: usize,
        shift: bool,
    },
    EndMouseDrag,
}

impl TuiCommand {
    /// Declarative coalescing policy for this command.
    ///
    /// Exhaustively matches every variant so any new command must explicitly
    /// declare whether and how it coalesces.
    #[must_use]
    pub const fn coalesce_policy(&self) -> CoalescePolicy {
        match self {
            // Additive navigation & scrolling:
            Self::MoveUp(_)
            | Self::MoveDown(_)
            | Self::SelectUp(_)
            | Self::SelectDown(_)
            | Self::PageUp
            | Self::PageDown
            | Self::HalfPageUp
            | Self::HalfPageDown
            | Self::ScrollLeft(_)
            | Self::ScrollRight(_)
            | Self::JumpHunkPrev
            | Self::JumpHunkNext
            | Self::JumpFilePrev
            | Self::JumpFileNext
            | Self::SearchNext
            | Self::SearchPrev
            | Self::MouseScrollUp { .. }
            | Self::MouseScrollDown { .. } => CoalescePolicy::Additive,

            // Absolute-state overwrite:
            Self::MouseDrag { .. }
            | Self::MouseExtendDrag { .. }
            | Self::MoveToTop
            | Self::MoveToBottom
            | Self::ForceReload => CoalescePolicy::ReplaceLast,

            // Self-inverse toggles:
            Self::ToggleSyntax
            | Self::ToggleWordDiff
            | Self::ToggleRawDiff
            | Self::ToggleOldLineGutter
            | Self::ToggleFileBrowser
            | Self::ToggleSideBySide
            | Self::ToggleProjectionLeft
            | Self::ToggleProjectionRight
            | Self::SetProjectionMode(_)
            | Self::ToggleTheme
            | Self::ToggleHunkEdit
            | Self::ToggleExpandAllMods
            | Self::ToggleShowResolvedNotes
            | Self::ToggleShowNoteSource
            | Self::ToggleCollapseFile(_)
            | Self::JumpOpposingSide => CoalescePolicy::Toggle,

            // Non-coalescable (modals, git mutations, clicks/releases, notes):
            Self::Quit
            | Self::Dismiss
            | Self::JumpToLine(_)
            | Self::ToggleHelp
            | Self::ToggleStaged
            | Self::ExpandAllHidden
            | Self::ExpandCurrentHunkContext
            | Self::ExpandCurrentHunkAbove
            | Self::ExpandCurrentHunkBelow
            | Self::CollapseCurrentHunkAbove
            | Self::CollapseCurrentHunkBelow
            | Self::ResetCurrentHunkContext
            | Self::ResetAllContext
            | Self::OpenFileFinder
            | Self::CloseFileFinder
            | Self::ConfirmFileFinder
            | Self::UpdateFileFinderQuery(_)
            | Self::OpenCommandPalette
            | Self::CloseCommandPalette
            | Self::ConfirmCommandPalette
            | Self::StartSearch(_)
            | Self::SearchCancel
            | Self::ToggleSelection
            | Self::ClearSelection
            | Self::FlipSelectionSide
            | Self::CopySelection
            | Self::OpenEditor
            | Self::Stage
            | Self::Unstage
            | Self::Discard
            | Self::UnstageFile
            | Self::DiscardFile
            | Self::Undo
            | Self::StartNoteDraft
            | Self::CommitNoteDraft
            | Self::CancelNoteDraft
            | Self::DeleteNote
            | Self::CycleNoteStatus
            | Self::MouseClick { .. }
            | Self::MouseExtendSelection { .. }
            | Self::EndMouseDrag => CoalescePolicy::Never,
        }
    }
}
