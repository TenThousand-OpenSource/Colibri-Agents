use crate::tools::edit_match::apply_smart_edit;
use crate::tools::{ToolExecutor, ToolOutput, err_out};
use colibri_ide_core::{is_ignored_dir, truncate_str, validate_safe_write_path};
use regex::Regex;
use serde_json::Value;
use similar::TextDiff;
use std::path::Path;
use walkdir::WalkDir;

impl ToolExecutor {
    pub(crate) async fn tool_read_file(&self, args: &Value) -> ToolOutput {
        let Some(p) = args.get("path").and_then(Value::as_str) else {
            return err_out("Missing required parameter `path`");
        };
        let path = self.resolve_path(p);
        let text = match tokio::fs::read_to_string(&path).await {
            Ok(t) => t,
            Err(e) => return err_out(format!("Failed to read {}: {e}", path.display())),
        };
        let lines: Vec<&str> = text.lines().collect();
        let total = lines.len();
        let start = args.get("start_line").and_then(Value::as_u64).unwrap_or(1).max(1) as usize;
        let end = args
            .get("end_line")
            .and_then(Value::as_u64)
            .map(|v| v as usize)
            .unwrap_or((start + 399).min(total.max(1)))
            .min(total);

        let mut out = format!("File: {} ({total} lines, showing {start}-{end})\n", path.display());
        if start <= total {
            for (idx, line) in lines[(start - 1)..end].iter().enumerate() {
                out.push_str(&format!("{:>5} | {line}\n", start + idx));
            }
        }
        ToolOutput {
            ok: true,
            output: truncate_str(&out, 28_000),
            diff: None,
            touched_file: Some(path),
            spawn_request: None,
        }
    }

    pub(crate) async fn tool_write_file(&self, args: &Value) -> ToolOutput {
        let Some(p) = args.get("path").and_then(Value::as_str) else {
            return err_out("Missing required parameter `path`");
        };
        let Some(content) = args.get("content").and_then(Value::as_str) else {
            return err_out("Missing required parameter `content`");
        };
        let path = match validate_safe_write_path(&self.resolve_path(p)) {
            Ok(safe) => safe,
            Err(reason) => return err_out(reason),
        };
        let _guard = self.write_lock.lock().await;
        if let Some(ref cid) = self.chat_id {
            self.checkpoints.record_before_edit(cid, format!("write_file {p}"), &path);
        }

        let old = tokio::fs::read_to_string(&path).await.unwrap_or_default();
        if let Some(parent) = path.parent() {
            let _ = tokio::fs::create_dir_all(parent).await;
        }
        if let Err(e) = tokio::fs::write(&path, content).await {
            return err_out(format!("Failed to write {}: {e}", path.display()));
        }

        ToolOutput {
            ok: true,
            output: format!("Wrote {} ({} bytes, {} lines)", path.display(), content.len(), content.lines().count()),
            diff: Some(make_unified_diff(&old, content, &path)),
            touched_file: Some(path),
            spawn_request: None,
        }
    }

    pub(crate) async fn tool_edit_file(&self, args: &Value) -> ToolOutput {
        let Some(p) = args.get("path").and_then(Value::as_str) else {
            return err_out("Missing required parameter `path`");
        };
        let Some(target) = args.get("target").and_then(Value::as_str) else {
            return err_out("Missing required parameter `target`");
        };
        let Some(replacement) = args.get("replacement").and_then(Value::as_str) else {
            return err_out("Missing required parameter `replacement`");
        };
        let path = match validate_safe_write_path(&self.resolve_path(p)) {
            Ok(safe) => safe,
            Err(reason) => return err_out(reason),
        };
        let _guard = self.write_lock.lock().await;
        let old = match tokio::fs::read_to_string(&path).await {
            Ok(t) => t,
            Err(e) => return err_out(format!("Failed to read {}: {e}", path.display())),
        };
        let (updated, match_note) = match apply_smart_edit(&old, target, replacement) {
            Ok(res) => res,
            Err(diag) => {
                return err_out(format!(
                    "Target text not found in {}. {diag}",
                    path.display()
                ));
            }
        };
        if let Some(ref cid) = self.chat_id {
            self.checkpoints.record_before_edit(cid, format!("edit_file {p}"), &path);
        }
        if let Err(e) = tokio::fs::write(&path, &updated).await {
            return err_out(format!("Failed to write {}: {e}", path.display()));
        }

        ToolOutput {
            ok: true,
            output: format!("Edited {} ({match_note})", path.display()),
            diff: Some(make_unified_diff(&old, &updated, &path)),
            touched_file: Some(path),
            spawn_request: None,
        }
    }

    pub(crate) async fn tool_multi_edit(&self, args: &Value) -> ToolOutput {
        let Some(p) = args.get("path").and_then(Value::as_str) else {
            return err_out("Missing required parameter `path`");
        };
        let Some(edits) = args.get("edits").and_then(Value::as_array) else {
            return err_out("Missing required array parameter `edits`");
        };
        if edits.is_empty() {
            return err_out("`edits` array cannot be empty");
        }
        let path = match validate_safe_write_path(&self.resolve_path(p)) {
            Ok(safe) => safe,
            Err(reason) => return err_out(reason),
        };
        let _guard = self.write_lock.lock().await;

        let old = match tokio::fs::read_to_string(&path).await {
            Ok(t) => t,
            Err(e) => return err_out(format!("Failed to read {}: {e}", path.display())),
        };
        let mut updated = old.clone();
        for (i, item) in edits.iter().enumerate() {
            let Some(target) = item.get("target").and_then(Value::as_str) else {
                return err_out(format!("Edit #{i} missing `target`"));
            };
            let Some(replacement) = item.get("replacement").and_then(Value::as_str) else {
                return err_out(format!("Edit #{i} missing `replacement`"));
            };
            match apply_smart_edit(&updated, target, replacement) {
                Ok((next, _)) => updated = next,
                Err(diag) => {
                    return err_out(format!(
                        "Edit #{i} target not found in {} (rolled back all edits). {diag}",
                        path.display()
                    ));
                }
            }
        }

        if let Some(ref cid) = self.chat_id {
            self.checkpoints.record_before_edit(cid, format!("multi_edit {p}"), &path);
        }
        if let Err(e) = tokio::fs::write(&path, &updated).await {
            return err_out(format!("Failed to write {}: {e}", path.display()));
        }
        ToolOutput {
            ok: true,
            output: format!("Applied {} edit(s) atomically to {}", edits.len(), path.display()),
            diff: Some(make_unified_diff(&old, &updated, &path)),
            touched_file: Some(path),
            spawn_request: None,
        }
    }

    pub(crate) async fn tool_find_files(&self, args: &Value) -> ToolOutput {
        let pattern = args.get("pattern").and_then(Value::as_str).unwrap_or("");
        let rel = args.get("path").and_then(Value::as_str).unwrap_or(".");
        let root = self.resolve_path(rel);
        let ws = self.workspace.clone();
        let needle = pattern.to_lowercase();

        let out = tokio::task::spawn_blocking(move || {
            let mut found = Vec::new();
            for entry in WalkDir::new(&root)
                .max_depth(8)
                .into_iter()
                .filter_entry(|e| !is_ignored_dir(e.file_name().to_string_lossy().as_ref()))
                .flatten()
            {
                if !entry.file_type().is_file() {
                    continue;
                }
                let disp = entry.path().strip_prefix(&ws).unwrap_or(entry.path()).display().to_string();
                if needle.is_empty() || disp.to_lowercase().contains(&needle) {
                    found.push(disp);
                    if found.len() >= 180 {
                        found.push("... (truncated at 180 files)".to_string());
                        break;
                    }
                }
            }
            found.sort();
            if found.is_empty() { "No matching files found.".to_string() } else { found.join("\n") }
        })
        .await
        .unwrap_or_else(|e| format!("find_files error: {e}"));

        ToolOutput {
            ok: true,
            output: out,
            diff: None,
            touched_file: None,
            spawn_request: None,
        }
    }

    pub(crate) async fn tool_outline_file(&self, args: &Value) -> ToolOutput {
        let Some(p) = args.get("path").and_then(Value::as_str) else {
            return err_out("Missing required parameter `path`");
        };
        let path = self.resolve_path(p);
        let content = match tokio::fs::read_to_string(&path).await {
            Ok(t) => t,
            Err(e) => return err_out(format!("Failed to read {}: {e}", path.display())),
        };
        let syms = colibri_ide_memory::extract_file_outline(&content);
        if syms.is_empty() {
            return ToolOutput {
                ok: true,
                output: format!("No top-level symbols detected in {} ({} lines).", path.display(), content.lines().count()),
                diff: None,
                touched_file: Some(path),
                spawn_request: None,
            };
        }
        let body = syms
            .iter()
            .map(|s| format!("L{:>4} [{}] {}", s.line, s.kind, s.signature))
            .collect::<Vec<_>>()
            .join("\n");
        ToolOutput {
            ok: true,
            output: format!("Outline of {} ({} symbols):\n{body}", path.display(), syms.len()),
            diff: None,
            touched_file: Some(path),
            spawn_request: None,
        }
    }

    pub(crate) async fn tool_list_dir(&self, args: &Value) -> ToolOutput {
        let rel = args.get("path").and_then(Value::as_str).unwrap_or(".");
        let depth = args.get("max_depth").and_then(Value::as_u64).unwrap_or(2).clamp(1, 5) as usize;
        let root = self.resolve_path(rel);
        let root_c = root.clone();

        let res = tokio::task::spawn_blocking(move || {
            let mut lines = Vec::new();
            for entry in WalkDir::new(&root_c)
                .max_depth(depth)
                .into_iter()
                .filter_entry(|e| !is_ignored_dir(e.file_name().to_string_lossy().as_ref()))
                .flatten()
            {
                if entry.path() == root_c {
                    continue;
                }
                let rel_p = entry.path().strip_prefix(&root_c).unwrap_or(entry.path());
                let suffix = if entry.file_type().is_dir() { "/" } else { "" };
                lines.push(format!("{}{suffix}", rel_p.display()));
                if lines.len() >= 250 {
                    lines.push("... (truncated at 250 entries)".to_string());
                    break;
                }
            }
            lines.sort();
            lines.join("\n")
        })
        .await
        .unwrap_or_else(|e| format!("list_dir error: {e}"));

        ToolOutput {
            ok: true,
            output: format!("Directory {}:\n{res}", root.display()),
            diff: None,
            touched_file: None,
            spawn_request: None,
        }
    }

    pub(crate) async fn tool_grep_search(&self, args: &Value) -> ToolOutput {
        let Some(pattern) = args.get("pattern").and_then(Value::as_str) else {
            return err_out("Missing required parameter `pattern`");
        };
        let rel = args.get("path").and_then(Value::as_str).unwrap_or(".");
        let root = self.resolve_path(rel);
        let re = match Regex::new(pattern).or_else(|_| Regex::new(&regex::escape(pattern))) {
            Ok(r) => r,
            Err(e) => return err_out(format!("Invalid pattern: {e}")),
        };
        let ws = self.workspace.clone();

        let out = tokio::task::spawn_blocking(move || {
            let mut hits = Vec::new();
            for entry in WalkDir::new(&root)
                .max_depth(6)
                .into_iter()
                .filter_entry(|e| !is_ignored_dir(e.file_name().to_string_lossy().as_ref()))
                .flatten()
            {
                if !entry.file_type().is_file() || entry.metadata().map(|m| m.len()).unwrap_or(0) > 1_500_000 {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(entry.path()) else {
                    continue;
                };
                let disp = entry.path().strip_prefix(&ws).unwrap_or(entry.path()).display().to_string();
                for (i, line) in text.lines().enumerate() {
                    if re.is_match(line) {
                        hits.push(format!("{disp}:{}: {}", i + 1, truncate_str(line.trim(), 160)));
                        if hits.len() >= 120 {
                            hits.push("... (truncated at 120 matches)".to_string());
                            return hits.join("\n");
                        }
                    }
                }
            }
            if hits.is_empty() { "No matches found.".to_string() } else { hits.join("\n") }
        })
        .await
        .unwrap_or_else(|e| format!("grep_search error: {e}"));

        ToolOutput {
            ok: true,
            output: out,
            diff: None,
            touched_file: None,
            spawn_request: None,
        }
    }
}

pub fn make_unified_diff(old: &str, new: &str, path: &Path) -> String {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    TextDiff::from_lines(old, new)
        .unified_diff()
        .context_radius(3)
        .header(&format!("a/{name}"), &format!("b/{name}"))
        .to_string()
}
