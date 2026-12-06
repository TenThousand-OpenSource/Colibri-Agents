use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const MAX_LOG_ENTRIES: usize = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            LogLevel::Trace => "TRACE",
            LogLevel::Debug => "DEBUG",
            LogLevel::Info => "INFO",
            LogLevel::Warn => "WARN",
            LogLevel::Error => "ERROR",
        }
    }

    pub fn all() -> &'static [LogLevel] {
        &[
            LogLevel::Trace,
            LogLevel::Debug,
            LogLevel::Info,
            LogLevel::Warn,
            LogLevel::Error,
        ]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub id: u64,
    pub timestamp: DateTime<Local>,
    pub level: LogLevel,
    pub source: String,
    pub message: String,
}

struct LogStoreInner {
    entries: VecDeque<LogEntry>,
    next_id: u64,
    file: Option<File>,
    log_path: PathBuf,
}

#[derive(Clone)]
pub struct LogStore {
    inner: Arc<Mutex<LogStoreInner>>,
}

impl LogStore {
    pub fn new() -> Self {
        let log_dir = dirs::data_local_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("colibri-agents");
        let _ = std::fs::create_dir_all(&log_dir);
        let log_path = log_dir.join("colibri-agents.log");
        let file = OpenOptions::new().create(true).append(true).open(&log_path).ok();

        let store = Self {
            inner: Arc::new(Mutex::new(LogStoreInner {
                entries: VecDeque::with_capacity(1024),
                next_id: 1,
                file,
                log_path,
            })),
        };
        store.info("system", "Colibri Agents logging initialized");
        store
    }

    pub fn log(&self, level: LogLevel, source: impl Into<String>, message: impl Into<String>) {
        let source = source.into();
        let message = redact_secrets(&message.into());
        let timestamp = Local::now();

        let mut guard = self.inner.lock().unwrap();
        let id = guard.next_id;
        guard.next_id += 1;

        if let Some(ref mut f) = guard.file {
            let _ = writeln!(
                f,
                "[{}] [{}] [{}] {}",
                timestamp.format("%Y-%m-%d %H:%M:%S%.3f"),
                level.as_str(),
                source,
                message
            );
            let _ = f.flush();
        }

        if guard.entries.len() >= MAX_LOG_ENTRIES {
            guard.entries.pop_front();
        }
        guard.entries.push_back(LogEntry {
            id,
            timestamp,
            level,
            source,
            message,
        });
    }

    pub fn trace(&self, source: &str, msg: impl Into<String>) {
        self.log(LogLevel::Trace, source, msg);
    }

    pub fn debug(&self, source: &str, msg: impl Into<String>) {
        self.log(LogLevel::Debug, source, msg);
    }

    pub fn info(&self, source: &str, msg: impl Into<String>) {
        self.log(LogLevel::Info, source, msg);
    }

    pub fn warn(&self, source: &str, msg: impl Into<String>) {
        self.log(LogLevel::Warn, source, msg);
    }

    pub fn error(&self, source: &str, msg: impl Into<String>) {
        self.log(LogLevel::Error, source, msg);
    }

    pub fn snapshot(&self) -> Vec<LogEntry> {
        self.inner.lock().unwrap().entries.iter().cloned().collect()
    }

    pub fn clear(&self) {
        self.inner.lock().unwrap().entries.clear();
    }

    pub fn log_path(&self) -> PathBuf {
        self.inner.lock().unwrap().log_path.clone()
    }

    pub fn export_text(&self) -> String {
        let guard = self.inner.lock().unwrap();
        let mut out = String::new();
        for e in &guard.entries {
            out.push_str(&format!(
                "[{}] [{}] [{}] {}\n",
                e.timestamp.format("%Y-%m-%d %H:%M:%S%.3f"),
                e.level.as_str(),
                e.source,
                e.message
            ));
        }
        out
    }
}

impl Default for LogStore {
    fn default() -> Self {
        Self::new()
    }
}

/// Redacts API keys, Bearer tokens, and inline credentials before storing or persisting logs.
pub fn redact_secrets(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;

    while !rest.is_empty() {
        let lower = rest.to_lowercase();
        let patterns: &[(&str, bool)] = &[
            ("bearer ", true),
            ("api_key=", true),
            ("apikey=", true),
            ("token=", true),
            ("password=", true),
            ("secret=", true),
            ("sk-", false),
        ];

        let mut earliest: Option<(usize, usize, bool)> = None;
        for &(pat, keep_prefix) in patterns {
            if let Some(pos) = lower.find(pat)
                && earliest.is_none_or(|(best, _, _)| pos < best)
            {
                earliest = Some((pos, pat.len(), keep_prefix));
            }
        }

        let Some((pos, pat_len, keep_prefix)) = earliest else {
            out.push_str(rest);
            break;
        };

        // Ensure byte index is valid on original string (ASCII patterns always align on ASCII prefix; guard Unicode safely)
        if !rest.is_char_boundary(pos) || !rest.is_char_boundary(pos + pat_len) {
            out.push_str(rest);
            break;
        }

        out.push_str(&rest[..pos]);
        if keep_prefix {
            out.push_str(&rest[pos..pos + pat_len]);
        }
        let after = &rest[pos + pat_len..];
        let tok_len = after
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';' | '&' | ')' | '}'))
            .unwrap_or(after.len());
        if tok_len >= 6 || !keep_prefix {
            out.push_str("[REDACTED]");
        } else {
            out.push_str(&after[..tok_len]);
        }
        rest = &after[tok_len..];
    }
    out
}
