//! Atomic local disk persistence for IDE settings, chats, and workspace state.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Returns `~/.colibri-agents` (or temp fallback if home is unavailable),
/// automatically migrating legacy `~/.colibri-antigravity` data if present.
pub fn default_data_dir() -> PathBuf {
    let base = dirs::home_dir().unwrap_or_else(std::env::temp_dir);
    let canonical = base.join(".colibri-agents");
    let legacy = base.join(".colibri-antigravity");
    if !canonical.exists() && legacy.exists() {
        let _ = std::fs::rename(&legacy, &canonical);
    }
    if canonical.exists() || !legacy.exists() {
        canonical
    } else {
        legacy
    }
}

/// Atomically writes JSON to `path` via a sibling `.tmp` file + rename so crashes never corrupt data.
pub fn save_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create_dir_all failed: {e}"))?;
    }
    let tmp = path.with_extension("json.tmp");
    let raw = serde_json::to_string_pretty(value).map_err(|e| format!("serialize failed: {e}"))?;
    std::fs::write(&tmp, raw).map_err(|e| format!("write tmp failed: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("atomic rename failed: {e}"))?;
    Ok(())
}

/// Loads JSON from `path`, returning `None` if missing or unreadable.
pub fn load_json_opt<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}
