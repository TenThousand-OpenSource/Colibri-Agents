//! Modular code editor, in-file Find & Replace, workspace Search & Replace, and Focus IDE overlay.

mod body;
mod engine;
mod fullscreen;
pub mod syntax;

pub use body::{render_compact_editor, render_editor_toolbar_and_body};
pub use engine::{
    EditorAction, FileEditorState, IdeLeftPane, OpenFileTab, TextMatch, WorkspaceSearchHit,
    find_matches, replace_all_in_text, replace_in_workspace, replace_match_at,
    search_workspace_files,
};
pub use fullscreen::{render_fullscreen_ide_view, render_workspace_search_panel};
