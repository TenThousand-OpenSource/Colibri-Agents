//! Pure non-UI editor buffer state, auto-save debounce, and UTF-8-safe find/replace engine.

use colibri_ide_core::is_ignored_dir;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use walkdir::WalkDir;

const AUTO_SAVE_DEBOUNCE: Duration = Duration::from_millis(1200);
const MAX_EDITABLE_BYTES: u64 = 1_500_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextMatch {
    pub byte_start: usize,
    pub byte_end: usize,
    pub line_num: usize,
    pub col_chars: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceSearchHit {
    pub path: PathBuf,
    pub line_num: usize,
    pub line_preview: String,
    pub match_count: usize,
}

#[derive(Debug, Clone)]
pub struct OpenFileTab {
    pub path: PathBuf,
    pub saved_content: String,
    pub buffer: String,
    pub dirty: bool,
    pub last_edit_at: Option<Instant>,
    pub checkpointed_since_save: bool,
    pub disk_mtime: Option<SystemTime>,
    pub disk_changed_externally: bool,
}

impl OpenFileTab {
    pub fn file_name(&self) -> &str {
        self.path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdeLeftPane {
    Files,
    Search,
}

pub enum EditorAction {
    OpenFile { path: PathBuf, line: Option<usize> },
    SaveActive,
    RevertActive,
    ReloadActive,
    ReplaceInWorkspace,
    SendToAgent { path: PathBuf, line: Option<usize> },
    RefreshWorkspaceFiles,
    PickWorkspace,
}

pub struct FileEditorState {
    pub open_files: Vec<OpenFileTab>,
    pub active_index: Option<usize>,
    pub fullscreen: bool,
    pub auto_save: bool,
    pub ide_left_pane: IdeLeftPane,
    pub file_filter: String,
    pub status_msg: String,

    // In-file Find & Replace
    pub find_open: bool,
    pub replace_open: bool,
    pub focus_find_next_frame: bool,
    pub find_query: String,
    pub replace_query: String,
    pub case_sensitive: bool,
    pub active_match: usize,
    pub jump_to_line: Option<usize>,

    // Workspace Search & Replace
    pub ws_search_open: bool,
    pub focus_ws_search_next_frame: bool,
    pub ws_query: String,
    pub ws_replace: String,
    pub ws_case_sensitive: bool,
    pub ws_results: Vec<WorkspaceSearchHit>,
    pub ws_last_query: String,
    pub ws_last_case: bool,
}

impl Default for FileEditorState {
    fn default() -> Self {
        Self {
            open_files: Vec::new(),
            active_index: None,
            fullscreen: false,
            auto_save: false,
            ide_left_pane: IdeLeftPane::Files,
            file_filter: String::new(),
            status_msg: String::new(),
            find_open: false,
            replace_open: false,
            focus_find_next_frame: false,
            find_query: String::new(),
            replace_query: String::new(),
            case_sensitive: false,
            active_match: 0,
            jump_to_line: None,
            ws_search_open: false,
            focus_ws_search_next_frame: false,
            ws_query: String::new(),
            ws_replace: String::new(),
            ws_case_sensitive: false,
            ws_results: Vec::new(),
            ws_last_query: String::new(),
            ws_last_case: false,
        }
    }
}

impl FileEditorState {
    pub fn active_tab(&self) -> Option<&OpenFileTab> {
        self.active_index.and_then(|i| self.open_files.get(i))
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut OpenFileTab> {
        self.active_index.and_then(|i| self.open_files.get_mut(i))
    }

    pub fn is_open(&self, path: &Path) -> bool {
        self.active_tab().is_some_and(|t| t.path == path)
    }

    pub fn has_pending_autosave(&self) -> bool {
        self.auto_save
            && self
                .open_files
                .iter()
                .any(|t| t.dirty && t.last_edit_at.is_some())
    }

    pub fn open_file(&mut self, path: PathBuf, line: Option<usize>) -> Result<(), String> {
        if let Some(pos) = self.open_files.iter().position(|t| t.path == path) {
            self.active_index = Some(pos);
            self.jump_to_line = line;
            self.sync_active_from_disk();
            return Ok(());
        }
        let meta = std::fs::metadata(&path).map_err(|e| format!("Cannot stat {}: {e}", path.display()))?;
        if meta.len() > MAX_EDITABLE_BYTES {
            return Err(format!(
                "File {} is too large ({:.1} MB) for inline editor",
                path.display(),
                meta.len() as f64 / 1_000_000.0
            ));
        }
        let content = std::fs::read_to_string(&path)
            .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        let mtime = meta.modified().ok();
        self.open_files.push(OpenFileTab {
            path,
            saved_content: content.clone(),
            buffer: content,
            dirty: false,
            last_edit_at: None,
            checkpointed_since_save: false,
            disk_mtime: mtime,
            disk_changed_externally: false,
        });
        self.active_index = Some(self.open_files.len() - 1);
        self.jump_to_line = line;
        self.active_match = 0;
        self.status_msg.clear();
        Ok(())
    }

    pub fn close_tab(&mut self, idx: usize) {
        if idx >= self.open_files.len() {
            return;
        }
        self.open_files.remove(idx);
        if self.open_files.is_empty() {
            self.active_index = None;
        } else if let Some(cur) = self.active_index {
            if cur >= self.open_files.len() {
                self.active_index = Some(self.open_files.len() - 1);
            } else if idx < cur {
                self.active_index = Some(cur - 1);
            }
        }
    }

    /// Checks whether the active file was modified on disk (e.g. by an agent).
    /// Clean buffers auto-reload; dirty buffers flag a subtle reload warning.
    pub fn sync_active_from_disk(&mut self) {
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let Ok(meta) = std::fs::metadata(&tab.path) else {
            return;
        };
        let Ok(mtime) = meta.modified() else {
            return;
        };
        if tab.disk_mtime.is_some_and(|prev| prev == mtime) {
            return;
        }
        if !tab.dirty {
            if let Ok(fresh) = std::fs::read_to_string(&tab.path) {
                tab.saved_content = fresh.clone();
                tab.buffer = fresh;
                tab.disk_mtime = Some(mtime);
                tab.disk_changed_externally = false;
            }
        } else {
            tab.disk_changed_externally = true;
        }
    }

    pub fn reload_active_from_disk(&mut self) -> Result<(), String> {
        let Some(tab) = self.active_tab_mut() else {
            return Ok(());
        };
        let fresh = std::fs::read_to_string(&tab.path)
            .map_err(|e| format!("Reload failed: {e}"))?;
        let mtime = std::fs::metadata(&tab.path).ok().and_then(|m| m.modified().ok());
        tab.saved_content = fresh.clone();
        tab.buffer = fresh;
        tab.dirty = false;
        tab.last_edit_at = None;
        tab.checkpointed_since_save = false;
        tab.disk_mtime = mtime;
        tab.disk_changed_externally = false;
        self.status_msg = "Reloaded from disk".into();
        Ok(())
    }

    pub fn revert_active(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            tab.buffer = tab.saved_content.clone();
            tab.dirty = false;
            tab.last_edit_at = None;
            self.status_msg = "Reverted unsaved changes".into();
        }
    }

    pub fn save_tab_at(
        &mut self,
        idx: usize,
        is_autosave: bool,
        mut record_checkpoint: impl FnMut(&Path),
    ) -> Result<PathBuf, String> {
        let tab = self
            .open_files
            .get_mut(idx)
            .ok_or_else(|| "No active file".to_string())?;
        if !tab.checkpointed_since_save {
            record_checkpoint(&tab.path);
            tab.checkpointed_since_save = true;
        }
        std::fs::write(&tab.path, &tab.buffer)
            .map_err(|e| format!("Failed saving {}: {e}", tab.path.display()))?;
        tab.saved_content = tab.buffer.clone();
        tab.dirty = false;
        tab.last_edit_at = None;
        tab.disk_changed_externally = false;
        tab.disk_mtime = std::fs::metadata(&tab.path).ok().and_then(|m| m.modified().ok());
        if !is_autosave {
            tab.checkpointed_since_save = false;
        }
        let saved_path = tab.path.clone();
        self.status_msg = if is_autosave {
            "Auto-saved ✓".into()
        } else {
            "Saved ✓".into()
        };
        Ok(saved_path)
    }

    pub fn save_active(
        &mut self,
        record_checkpoint: impl FnMut(&Path),
    ) -> Result<Option<PathBuf>, String> {
        let Some(idx) = self.active_index else {
            return Ok(None);
        };
        self.save_tab_at(idx, false, record_checkpoint).map(Some)
    }

    /// Runs debounced auto-save for any dirty tab whose last edit exceeded `AUTO_SAVE_DEBOUNCE`.
    pub fn tick_autosave(&mut self, mut record_checkpoint: impl FnMut(&Path)) -> Vec<PathBuf> {
        if !self.auto_save {
            return Vec::new();
        }
        let now = Instant::now();
        let due: Vec<usize> = self
            .open_files
            .iter()
            .enumerate()
            .filter_map(|(i, t)| {
                let edited = t.last_edit_at?;
                (t.dirty && now.duration_since(edited) >= AUTO_SAVE_DEBOUNCE).then_some(i)
            })
            .collect();
        let mut saved = Vec::new();
        for idx in due {
            if let Ok(path) = self.save_tab_at(idx, true, &mut record_checkpoint) {
                saved.push(path);
            }
        }
        saved
    }

    pub fn run_workspace_search(&mut self, workspace: &Path) {
        self.ws_last_query = self.ws_query.clone();
        self.ws_last_case = self.ws_case_sensitive;
        if self.ws_query.is_empty() {
            self.ws_results.clear();
            return;
        }
        self.ws_results = search_workspace_files(workspace, &self.ws_query, self.ws_case_sensitive, 300);
    }

    pub fn reload_open_tabs_matching(&mut self, modified_paths: &[PathBuf]) {
        for tab in &mut self.open_files {
            if modified_paths.contains(&tab.path)
                && let Ok(fresh) = std::fs::read_to_string(&tab.path)
            {
                tab.saved_content = fresh.clone();
                tab.buffer = fresh;
                tab.dirty = false;
                tab.last_edit_at = None;
                tab.disk_changed_externally = false;
                tab.disk_mtime = std::fs::metadata(&tab.path).ok().and_then(|m| m.modified().ok());
            }
        }
    }
}

/// Finds all non-overlapping matches of `query` in `text`, returning byte spans + 1-based line/col.
pub fn find_matches(text: &str, query: &str, case_sensitive: bool) -> Vec<TextMatch> {
    if query.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let needle_lower = (!case_sensitive).then(|| query.to_lowercase());
    let mut line_start_byte = 0usize;

    for (idx, line) in text.split('\n').enumerate() {
        let line_num = idx + 1;
        if case_sensitive {
            let mut offset = 0usize;
            while let Some(rel) = line[offset..].find(query) {
                let abs_start = line_start_byte + offset + rel;
                let abs_end = abs_start + query.len();
                let col_chars = line[..offset + rel].chars().count() + 1;
                out.push(TextMatch {
                    byte_start: abs_start,
                    byte_end: abs_end,
                    line_num,
                    col_chars,
                });
                offset += rel + query.len().max(1);
                if offset >= line.len() {
                    break;
                }
            }
        } else if let Some(ref nl) = needle_lower {
            // Match via char-aligned case folding so byte offsets always stay valid UTF-8 indices on `line`.
            let chars: Vec<(usize, char)> = line.char_indices().collect();
            let q_chars: Vec<char> = nl.chars().collect();
            let qlen = q_chars.len();
            if qlen > 0 && chars.len() >= qlen {
                let mut i = 0usize;
                while i + qlen <= chars.len() {
                    let matched = (0..qlen).all(|j| {
                        let c = chars[i + j].1;
                        let mut lc = c.to_lowercase();
                        lc.next() == Some(q_chars[j]) && lc.next().is_none()
                    });
                    if matched {
                        let rel_start = chars[i].0;
                        let rel_end = if i + qlen < chars.len() {
                            chars[i + qlen].0
                        } else {
                            line.len()
                        };
                        out.push(TextMatch {
                            byte_start: line_start_byte + rel_start,
                            byte_end: line_start_byte + rel_end,
                            line_num,
                            col_chars: i + 1,
                        });
                        i += qlen;
                    } else {
                        i += 1;
                    }
                }
            }
        }
        line_start_byte += line.len() + 1;
    }
    out
}

pub fn replace_match_at(text: &str, m: &TextMatch, replacement: &str) -> String {
    if m.byte_end > text.len() || m.byte_start > m.byte_end {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len() + replacement.len());
    out.push_str(&text[..m.byte_start]);
    out.push_str(replacement);
    out.push_str(&text[m.byte_end..]);
    out
}

pub fn replace_all_in_text(
    text: &str,
    query: &str,
    replacement: &str,
    case_sensitive: bool,
) -> (String, usize) {
    let matches = find_matches(text, query, case_sensitive);
    if matches.is_empty() {
        return (text.to_string(), 0);
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    for m in &matches {
        out.push_str(&text[cursor..m.byte_start]);
        out.push_str(replacement);
        cursor = m.byte_end;
    }
    out.push_str(&text[cursor..]);
    (out, matches.len())
}

pub fn search_workspace_files(
    root: &Path,
    query: &str,
    case_sensitive: bool,
    max_hits: usize,
) -> Vec<WorkspaceSearchHit> {
    if query.is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for entry in WalkDir::new(root)
        .max_depth(8)
        .into_iter()
        .filter_entry(|e| !is_ignored_dir(e.file_name().to_string_lossy().as_ref()))
        .flatten()
    {
        if !entry.file_type().is_file() {
            continue;
        }
        if entry.metadata().is_ok_and(|m| m.len() > MAX_EDITABLE_BYTES) {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(entry.path()) else {
            continue;
        };
        let matches = find_matches(&content, query, case_sensitive);
        if matches.is_empty() {
            continue;
        }
        let lines: Vec<&str> = content.split('\n').collect();
        let mut by_line: Vec<(usize, usize)> = Vec::new();
        for m in matches {
            if let Some(last) = by_line.last_mut()
                && last.0 == m.line_num
            {
                last.1 += 1;
            } else {
                by_line.push((m.line_num, 1));
            }
        }
        for (line_num, count) in by_line {
            let preview = lines
                .get(line_num.saturating_sub(1))
                .copied()
                .unwrap_or("")
                .trim()
                .chars()
                .take(120)
                .collect();
            hits.push(WorkspaceSearchHit {
                path: entry.path().to_path_buf(),
                line_num,
                line_preview: preview,
                match_count: count,
            });
            if hits.len() >= max_hits {
                return hits;
            }
        }
    }
    hits
}

/// Replaces all occurrences across readable text files in `root`, invoking `on_before_edit`
/// before modifying each file so checkpoints are recorded.
pub fn replace_in_workspace(
    root: &Path,
    query: &str,
    replacement: &str,
    case_sensitive: bool,
    mut on_before_edit: impl FnMut(&Path),
) -> Result<(Vec<PathBuf>, usize), String> {
    if query.is_empty() {
        return Ok((Vec::new(), 0));
    }
    let mut modified_paths = Vec::new();
    let mut total_replacements = 0usize;

    for entry in WalkDir::new(root)
        .max_depth(8)
        .into_iter()
        .filter_entry(|e| !is_ignored_dir(e.file_name().to_string_lossy().as_ref()))
        .flatten()
    {
        if !entry.file_type().is_file() {
            continue;
        }
        if entry.metadata().is_ok_and(|m| m.len() > MAX_EDITABLE_BYTES) {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(entry.path()) else {
            continue;
        };
        let (updated, count) = replace_all_in_text(&content, query, replacement, case_sensitive);
        if count > 0 {
            on_before_edit(entry.path());
            std::fs::write(entry.path(), updated)
                .map_err(|e| format!("Failed writing {}: {e}", entry.path().display()))?;
            modified_paths.push(entry.path().to_path_buf());
            total_replacements += count;
        }
    }
    Ok((modified_paths, total_replacements))
}

