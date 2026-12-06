use std::path::{Path, PathBuf};
use std::process::Stdio;

pub fn truncate_str(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars).collect();
    out.push_str("\n... (truncated)");
    out
}

/// Compact single-line ellipsis truncation (`…`) shared across UI cards, headers, and HUD strips.
pub fn ellipsis(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{prefix}…")
    } else {
        prefix
    }
}

pub fn is_ignored_dir(name: &str) -> bool {
    matches!(
        name,
        ".git"
            | "target"
            | "node_modules"
            | "__pycache__"
            | ".venv"
            | "venv"
            | ".DS_Store"
            | "dist"
            | "build"
    )
}

pub fn resolve_workspace_path(workspace: &Path, raw: &str) -> PathBuf {
    let expanded = if let Some(rest) = raw.strip_prefix("~/") {
        dirs::home_dir()
            .map(|h| h.join(rest))
            .unwrap_or_else(|| PathBuf::from(raw))
    } else {
        PathBuf::from(raw)
    };
    if expanded.is_absolute() {
        expanded
    } else {
        workspace.join(expanded)
    }
}

/// Validates that a file mutation target is safe (no NUL bytes, no sensitive OS or credential paths).
pub fn validate_safe_write_path(target: &Path) -> Result<PathBuf, String> {
    let raw = target.to_string_lossy();
    if raw.contains('\0') {
        return Err("Refused to write path containing NUL byte".to_string());
    }
    // Normalize lexical `..` segments so traversal like `/workspace/../../.ssh/authorized_keys` is caught
    let mut normalized = PathBuf::new();
    for comp in target.components() {
        match comp {
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            std::path::Component::CurDir => {}
            other => normalized.push(other.as_os_str()),
        }
    }
    let norm_str = normalized.to_string_lossy().to_lowercase();

    let blocked_system_prefixes = [
        "/etc/",
        "/system/",
        "/usr/",
        "/bin/",
        "/sbin/",
        "/private/etc/",
        "/library/launchdaemons/",
        "/library/launchagents/",
    ];
    for prefix in blocked_system_prefixes {
        if norm_str.starts_with(prefix) || norm_str == prefix.trim_end_matches('/') {
            return Err(format!(
                "Security policy blocked writing to protected system path: {}",
                normalized.display()
            ));
        }
    }

    let blocked_sensitive_segments = [
        "/.ssh/",
        "/.aws/",
        "/.gnupg/",
        "/.kube/",
        "/.netrc",
        "/.npmrc",
        "/keychains/",
    ];
    for seg in blocked_sensitive_segments {
        if norm_str.contains(seg) || norm_str.ends_with(seg.trim_end_matches('/')) {
            return Err(format!(
                "Security policy blocked writing to sensitive credential path: {}",
                normalized.display()
            ));
        }
    }
    Ok(normalized)
}

pub fn parse_host_port(url: &str) -> (String, u16) {
    let stripped = url
        .trim()
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .split('/')
        .next()
        .unwrap_or("127.0.0.1:8000");
    if let Some((h, p)) = stripped.rsplit_once(':')
        && let Ok(port) = p.parse::<u16>()
    {
        return (h.to_string(), port);
    }
    (stripped.to_string(), 8000)
}

pub fn prettify_model_id(id: &str) -> String {
    id.trim_end_matches(".colibri")
        .trim_end_matches("-colibri")
        .to_string()
}

pub fn dir_size_quick(path: &Path) -> u64 {
    let mut total = 0u64;
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            if let Ok(meta) = entry.metadata() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

pub fn find_python3() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("COLI_PYTHON") {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            return Some(pb);
        }
    }
    for c in [
        "/opt/homebrew/bin/python3",
        "/usr/local/bin/python3",
        "/usr/bin/python3",
    ] {
        let pb = PathBuf::from(c);
        if pb.is_file() && python_is_310_plus(&pb) {
            return Some(pb);
        }
    }
    let pb = PathBuf::from("python3");
    if python_is_310_plus(&pb) {
        return Some(pb);
    }
    None
}

fn python_is_310_plus(py: &Path) -> bool {
    std::process::Command::new(py)
        .args([
            "-c",
            "import sys; raise SystemExit(0 if sys.version_info >= (3, 10) else 1)",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

pub fn find_coli_script() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("COLIBRI_COLI") {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            return Some(pb);
        }
    }
    let mut starts = Vec::new();
    if let Some(home) = dirs::home_dir() {
        starts.push(home.join("apps").join("colibri"));
    }
    if let Ok(cwd) = std::env::current_dir() {
        starts.push(cwd.clone());
        if let Some(parent) = cwd.parent() {
            starts.push(parent.join("colibri"));
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        starts.push(parent.to_path_buf());
    }

    for start in starts {
        let mut dir = start;
        for _ in 0..7 {
            for candidate in [dir.join("c").join("coli"), dir.join("coli")] {
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
            let Some(p) = dir.parent() else { break };
            dir = p.to_path_buf();
        }
    }
    None
}
