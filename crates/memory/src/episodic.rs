//! Episodic & Decision Long-Term Memory (Tier 2): remembers architectural decisions,
//! past bug fixes, active plans/roadmap, and gotchas across chats & sessions.
//! Includes a clean `VectorBackend` trait + optional `PostgreSQL + pgvector` schema contract.

use crate::embed::{cosine_similarity, offline_embed, tokenize_code};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryKind {
    Preference,
    Feedback,
    Decision,
    Architecture,
    BugFix,
    Plan,
    Fact,
}

impl MemoryKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Preference => "Owner Taste",
            Self::Feedback => "Owner Feedback",
            Self::Decision => "Decision",
            Self::Architecture => "Architecture",
            Self::BugFix => "BugFix",
            Self::Plan => "Plan",
            Self::Fact => "Fact",
        }
    }

    pub fn from_str_loose(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "preference" | "taste" | "style" | "owner" | "owner taste" | "workflow" | "stack" => Self::Preference,
            "feedback" | "correction" | "owner feedback" => Self::Feedback,
            "decision" | "decisions" => Self::Decision,
            "arch" | "architecture" => Self::Architecture,
            "bug" | "bugfix" | "fix" => Self::BugFix,
            "plan" | "roadmap" | "todo" => Self::Plan,
            _ => Self::Fact,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryEntry {
    pub id: String,
    pub workspace_key: String,
    pub kind: MemoryKind,
    pub title: String,
    pub content: String,
    pub tags: Vec<String>,
    pub files: Vec<String>,
    pub created_at: DateTime<Local>,
    pub vector: Vec<f32>,
}

#[derive(Debug, Clone)]
pub struct MemoryHit {
    pub entry: MemoryEntry,
    pub score: f32,
}

/// Optional external PostgreSQL + pgvector configuration for multi-developer / giant monorepo sync.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PgVectorConfig {
    pub enabled: bool,
    pub dsn: String,
    pub schema: String,
    pub dimensions: usize,
}

impl PgVectorConfig {
    /// Ready-to-run PostgreSQL + pgvector DDL matching `MemoryEntry` for optional external sync.
    pub fn bootstrap_sql(&self) -> String {
        let dims = if self.dimensions == 0 { 256 } else { self.dimensions };
        let schema = if self.schema.trim().is_empty() { "public" } else { self.schema.trim() };
        format!(
            "CREATE EXTENSION IF NOT EXISTS vector;\n\
             CREATE TABLE IF NOT EXISTS {schema}.colibri_memories (\n\
               id TEXT PRIMARY KEY,\n\
               workspace_key TEXT NOT NULL,\n\
               kind TEXT NOT NULL,\n\
               title TEXT NOT NULL,\n\
               content TEXT NOT NULL,\n\
               tags TEXT[] NOT NULL DEFAULT '{{}}',\n\
               files TEXT[] NOT NULL DEFAULT '{{}}',\n\
               created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),\n\
               embedding vector({dims}) NOT NULL\n\
             );\n\
             CREATE INDEX IF NOT EXISTS idx_colibri_memories_ws ON {schema}.colibri_memories (workspace_key);\n\
             CREATE INDEX IF NOT EXISTS idx_colibri_memories_hnsw ON {schema}.colibri_memories USING hnsw (embedding vector_cosine_ops);"
        )
    }
}

/// Pluggable storage backend trait (Embedded local store is default; `PostgreSQL + pgvector` can implement this).
pub trait VectorBackend: Send + Sync {
    fn upsert(&mut self, entry: MemoryEntry) -> Result<(), String>;
    fn delete(&mut self, id: &str) -> Result<bool, String>;
    fn list(&self, workspace_key: Option<&str>) -> Vec<MemoryEntry>;
    fn search(&self, workspace_key: Option<&str>, query: &str, query_vec: &[f32], limit: usize) -> Vec<MemoryHit>;
}

/// Local-first embedded vector + lexical episodic memory persisted atomically as JSON.
pub struct EmbeddedMemoryBackend {
    path: PathBuf,
    entries: Vec<MemoryEntry>,
}

impl EmbeddedMemoryBackend {
    pub fn load_or_create(path: PathBuf) -> Self {
        let entries = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Vec<MemoryEntry>>(&raw).ok())
            .unwrap_or_default();
        Self { path, entries }
    }

    fn flush(&self) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let tmp = self.path.with_extension("json.tmp");
        let data = serde_json::to_string_pretty(&self.entries).map_err(|e| e.to_string())?;
        std::fs::write(&tmp, data).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &self.path).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn make_entry(
        workspace: &Path,
        kind: MemoryKind,
        title: impl Into<String>,
        content: impl Into<String>,
        tags: Vec<String>,
        files: Vec<String>,
        vector: Option<Vec<f32>>,
    ) -> MemoryEntry {
        let title = title.into();
        let content = content.into();
        let combined = format!("{} {} {} {}", kind.label(), title, content, tags.join(" "));
        let vec = vector.filter(|v| !v.is_empty()).unwrap_or_else(|| offline_embed(&combined));
        MemoryEntry {
            id: Uuid::new_v4().to_string()[..10].to_string(),
            workspace_key: workspace_key(workspace),
            kind,
            title,
            content,
            tags,
            files,
            created_at: Local::now(),
            vector: vec,
        }
    }
}

impl VectorBackend for EmbeddedMemoryBackend {
    fn upsert(&mut self, entry: MemoryEntry) -> Result<(), String> {
        if let Some(existing) = self.entries.iter_mut().find(|e| e.id == entry.id) {
            *existing = entry;
        } else {
            self.entries.push(entry);
        }
        self.flush()
    }

    fn delete(&mut self, id: &str) -> Result<bool, String> {
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        let removed = self.entries.len() != before;
        if removed {
            self.flush()?;
        }
        Ok(removed)
    }

    fn list(&self, workspace_key: Option<&str>) -> Vec<MemoryEntry> {
        self.entries
            .iter()
            .filter(|e| workspace_key.is_none_or(|k| e.workspace_key == k))
            .cloned()
            .collect()
    }

    fn search(
        &self,
        workspace_key: Option<&str>,
        query: &str,
        query_vec: &[f32],
        limit: usize,
    ) -> Vec<MemoryHit> {
        let q_tokens: HashSet<String> = tokenize_code(query).into_iter().collect();
        let fallback_vec;
        let qv = if query_vec.is_empty() {
            fallback_vec = offline_embed(query);
            &fallback_vec[..]
        } else {
            query_vec
        };

        let mut scored: Vec<MemoryHit> = self
            .entries
            .iter()
            .filter(|e| workspace_key.is_none_or(|k| e.workspace_key == k))
            .filter_map(|e| {
                let cos = cosine_similarity(qv, &e.vector).max(0.0);
                let hay = format!("{} {} {} {}", e.title, e.content, e.tags.join(" "), e.files.join(" "));
                let e_tokens: HashSet<String> = tokenize_code(&hay).into_iter().collect();
                let overlap = if q_tokens.is_empty() {
                    0.0
                } else {
                    q_tokens.intersection(&e_tokens).count() as f32 / q_tokens.len() as f32
                };
                let score = 0.65 * cos + 0.35 * overlap;
                (score > 0.05).then(|| MemoryHit { entry: e.clone(), score })
            })
            .collect();

        scored.sort_by(|a, b| b.score.total_cmp(&a.score));
        scored.truncate(limit.max(1));
        scored
    }
}

pub fn workspace_key(ws: &Path) -> String {
    std::fs::canonicalize(ws)
        .unwrap_or_else(|_| ws.to_path_buf())
        .to_string_lossy()
        .into_owned()
}
