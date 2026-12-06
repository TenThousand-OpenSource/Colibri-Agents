//! Local-first hybrid memory, structural code indexing, Repo Map, and atomic state persistence
//! for Colibri Agents. Designed to keep local LLM token usage minimal across huge codebases.

pub mod embed;
pub mod episodic;
pub mod index;
pub mod persistence;
pub mod profile;
pub mod sqlite;

pub use embed::{Embedder, cosine_similarity, offline_embed, tokenize_code};
pub use episodic::{
    EmbeddedMemoryBackend, MemoryEntry, MemoryHit, MemoryKind, PgVectorConfig, VectorBackend,
    workspace_key,
};
pub use index::{CodeChunk, CodeIndex, CodeSearchHit, SymbolOutline, extract_file_outline};
pub use persistence::{default_data_dir, load_json_opt, save_json_atomic};
pub use profile::{
    OWNER_WORKSPACE_KEY, build_owner_distillation_prompt, detect_explicit_preference_signal,
    parse_distilled_memory,
};
pub use sqlite::{SqliteDb, SqliteMemoryBackend, decode_f32_vec, encode_f32_vec};

use colibri_ide_core::LogStore;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Thread-safe facade combining 3-tier memory:
/// - Tier 1: Compact structural Repo Map (per workspace)
/// - Tier 2: Persistent Episodic & Decision Memory (decisions, plans, bug fixes, facts)
/// - Tier 3: Hybrid BM25 + Vector Cosine Code Retrieval
#[derive(Clone)]
pub struct MemoryHub {
    data_dir: PathBuf,
    db_path: PathBuf,
    embedder: Embedder,
    backend: Arc<Mutex<Box<dyn VectorBackend>>>,
    code_indices: Arc<Mutex<HashMap<String, CodeIndex>>>,
    logs: LogStore,
}

impl MemoryHub {
    pub fn new(data_dir: PathBuf, logs: LogStore) -> Self {
        let db_path = data_dir.join("colibri.db");
        let backend: Box<dyn VectorBackend> = match SqliteMemoryBackend::open(&db_path) {
            Ok(sql) => {
                logs.info("memory", format!("Opened SQLite 3 (WAL + FTS5 + BLOB vectors) at {}", db_path.display()));
                Box::new(sql)
            }
            Err(err) => {
                logs.warn("memory", format!("SQLite open failed ({err}); falling back to JSON store"));
                Box::new(EmbeddedMemoryBackend::load_or_create(data_dir.join("episodic_memory.json")))
            }
        };
        Self {
            data_dir,
            db_path,
            embedder: Embedder::new(),
            backend: Arc::new(Mutex::new(backend)),
            code_indices: Arc::new(Mutex::new(HashMap::new())),
            logs,
        }
    }

    pub fn default_hub(logs: LogStore) -> Self {
        Self::new(default_data_dir(), logs)
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    /// Directory containing human-readable Claude-style `MEMORY.md` + per-topic `.md` owner memory files.
    pub fn owner_memory_dir(&self) -> PathBuf {
        self.data_dir.join("memory")
    }

    /// Stores a durable owner preference/taste/feedback entry (deduplicated) into SQLite AND
    /// mirrors it as human-readable Markdown inside `~/.colibri-agents/memory/`.
    /// Returns `Ok(Some(entry))` if newly learned, or `Ok(None)` if already known.
    pub fn learn_owner_memory(
        &self,
        kind: MemoryKind,
        title: impl Into<String>,
        content: impl Into<String>,
        tags: Vec<String>,
    ) -> Result<Option<MemoryEntry>, String> {
        let title = title.into();
        let content = content.into();
        let existing = self.list_owner_memories();
        if profile::is_duplicate_memory(&existing, &title, &content) {
            return Ok(None);
        }
        let entry = profile::make_owner_entry(kind, title, content, tags);
        self.backend.lock().unwrap().upsert(entry.clone())?;
        let updated = self.list_owner_memories();
        let _ = profile::sync_owner_markdown_mirror(&self.owner_memory_dir(), &updated);
        self.logs.info(
            "memory",
            format!("Learned owner memory [{}] '{}' (total: {})", entry.kind.label(), entry.title, updated.len()),
        );
        Ok(Some(entry))
    }

    pub fn list_owner_memories(&self) -> Vec<MemoryEntry> {
        self.backend
            .lock()
            .unwrap()
            .list(Some(OWNER_WORKSPACE_KEY))
    }

    pub fn search_owner_memories(&self, query: &str, limit: usize) -> Vec<MemoryHit> {
        let qv = offline_embed(query);
        self.backend
            .lock()
            .unwrap()
            .search(Some(OWNER_WORKSPACE_KEY), query, &qv, limit)
    }

    /// Compact, KV-cache-friendly digest of the owner's core style, taste, and feedback
    /// injected once into every agent's system prompt (~250 tokens even with 200+ memories!).
    pub fn build_owner_profile_digest(&self, max_entries: usize) -> String {
        let entries: Vec<MemoryEntry> = self
            .list_owner_memories()
            .into_iter()
            .filter(|e| !profile::is_internal_delegation_noise(&e.content) && !profile::is_internal_delegation_noise(&e.title))
            .collect();
        if entries.is_empty() {
            return String::new();
        }
        let mut out = format!(
            "\n### Owner Profile & Personal Preferences ({} learned — follow strictly)\n",
            entries.len()
        );
        for e in entries.into_iter().take(max_entries) {
            out.push_str(&format!(
                "- [{}] **{}**: {}\n",
                e.kind.label(),
                e.title,
                colibri_ide_core::truncate_str(&e.content, 180)
            ));
        }
        out
    }

    /// Context-aware per-prompt recall over all owner memories (scales to 200+ memory files
    /// by retrieving ONLY the top-K relevant memories matching the user's current prompt!).
    pub fn build_relevant_owner_recall(&self, user_prompt: &str, limit: usize) -> String {
        let hits: Vec<MemoryHit> = self
            .search_owner_memories(user_prompt, limit)
            .into_iter()
            .filter(|h| !profile::is_internal_delegation_noise(&h.entry.content))
            .collect();
        if hits.is_empty() {
            return String::new();
        }
        let mut out = String::from("\n[Relevant Owner Preferences Recalled from Memory:\n");
        for h in hits {
            out.push_str(&format!(
                "- ({}) {}: {}\n",
                h.entry.kind.label(),
                h.entry.title,
                colibri_ide_core::truncate_str(&h.entry.content, 180)
            ));
        }
        out.push_str("]\n");
        out
    }

    /// Returns `(saved_chats, memories_count, db_size_bytes)` directly from SQLite.
    pub fn db_stats(&self) -> (usize, usize, u64) {
        SqliteDb::open(&self.db_path)
            .map(|db| db.stats())
            .unwrap_or((0, 0, 0))
    }

    /// Rebuilds the structural & hybrid vector code index for `workspace`.
    pub fn reindex_workspace(&self, workspace: &Path) -> (usize, usize) {
        let idx = CodeIndex::build_for_workspace(workspace);
        let files = idx.total_files;
        let chunks = idx.chunks.len();
        self.code_indices.lock().unwrap().insert(workspace_key(workspace), idx);
        self.logs.info(
            "memory",
            format!("Indexed {} ({files} files, {chunks} semantic chunks)", workspace.display()),
        );
        (files, chunks)
    }

    /// Ensures `workspace` is indexed and returns a compact Repo Map fitting within `max_chars`.
    pub fn repo_map(&self, workspace: &Path, max_chars: usize) -> String {
        let key = workspace_key(workspace);
        let existing = self.code_indices.lock().unwrap().get(&key).map(|i| i.render_repo_map(max_chars));
        if let Some(map) = existing {
            return map;
        }
        self.reindex_workspace(workspace);
        self.code_indices
            .lock()
            .unwrap()
            .get(&key)
            .map(|i| i.render_repo_map(max_chars))
            .unwrap_or_default()
    }

    /// Hybrid BM25 + dense cosine search across indexed code chunks in `workspace`.
    pub fn search_code(&self, workspace: &Path, query: &str, limit: usize) -> Vec<CodeSearchHit> {
        let key = workspace_key(workspace);
        if !self.code_indices.lock().unwrap().contains_key(&key) {
            self.reindex_workspace(workspace);
        }
        self.code_indices
            .lock()
            .unwrap()
            .get(&key)
            .map(|idx| idx.hybrid_search(query, None, limit))
            .unwrap_or_default()
    }

    pub fn index_stats(&self, workspace: &Path) -> (usize, usize) {
        let key = workspace_key(workspace);
        self.code_indices
            .lock()
            .unwrap()
            .get(&key)
            .map(|i| (i.total_files, i.chunks.len()))
            .unwrap_or((0, 0))
    }

    /// Stores a durable episodic memory entry (decision, plan, architecture note, bug fix, fact).
    pub fn store_memory(
        &self,
        workspace: &Path,
        kind: MemoryKind,
        title: impl Into<String>,
        content: impl Into<String>,
        tags: Vec<String>,
        files: Vec<String>,
    ) -> Result<MemoryEntry, String> {
        let entry = EmbeddedMemoryBackend::make_entry(workspace, kind, title, content, tags, files, None);
        self.backend.lock().unwrap().upsert(entry.clone())?;
        self.logs.info("memory", format!("Saved [{}] '{}'", entry.kind.label(), entry.title));
        Ok(entry)
    }

    /// Async version that enriches the vector with local Colibri `/v1/embeddings` when available.
    #[allow(clippy::too_many_arguments)]
    pub async fn store_memory_with_embeddings(
        &self,
        workspace: &Path,
        base_url: Option<&str>,
        api_key: &str,
        model: Option<&str>,
        kind: MemoryKind,
        title: String,
        content: String,
        tags: Vec<String>,
        files: Vec<String>,
    ) -> Result<MemoryEntry, String> {
        let combined = format!("{} {} {} {}", kind.label(), title, content, tags.join(" "));
        let vec = self
            .embedder
            .embed_or_fallback(base_url, api_key, model, &combined)
            .await;
        let entry = EmbeddedMemoryBackend::make_entry(workspace, kind, title, content, tags, files, Some(vec));
        self.backend.lock().unwrap().upsert(entry.clone())?;
        Ok(entry)
    }

    pub fn delete_memory(&self, id: &str) -> Result<bool, String> {
        let removed = self.backend.lock().unwrap().delete(id)?;
        if removed && id.starts_with("own-") {
            let updated = self.list_owner_memories();
            let _ = profile::sync_owner_markdown_mirror(&self.owner_memory_dir(), &updated);
        }
        Ok(removed)
    }

    pub fn list_memories(&self, workspace: Option<&Path>) -> Vec<MemoryEntry> {
        let key = workspace.map(workspace_key);
        self.backend.lock().unwrap().list(key.as_deref())
    }

    pub fn search_memories(&self, workspace: Option<&Path>, query: &str, limit: usize) -> Vec<MemoryHit> {
        let key = workspace.map(workspace_key);
        let qv = offline_embed(query);
        self.backend.lock().unwrap().search(key.as_deref(), query, &qv, limit)
    }

    /// Builds a compact, KV-cache-friendly memory digest (active plans + recent key decisions)
    /// for injecting into an agent's system prompt without bloating token usage.
    pub fn build_prompt_memory_digest(&self, workspace: &Path, max_entries: usize) -> String {
        let mut entries = self.list_memories(Some(workspace));
        if entries.is_empty() {
            return String::new();
        }
        // Prioritize active Plans & Architecture decisions first, then newest entries
        entries.sort_by(|a, b| {
            let prio = |k: MemoryKind| match k {
                MemoryKind::Preference | MemoryKind::Feedback => 0,
                MemoryKind::Plan => 1,
                MemoryKind::Architecture => 2,
                MemoryKind::Decision => 3,
                MemoryKind::BugFix => 4,
                MemoryKind::Fact => 5,
            };
            prio(a.kind).cmp(&prio(b.kind)).then_with(|| b.created_at.cmp(&a.created_at))
        });
        let mut out = String::from("\n### Persistent Project Memory (Decisions & Plans)\n");
        for e in entries.into_iter().take(max_entries) {
            out.push_str(&format!(
                "- [{}] **{}** (id:`{}`): {}\n",
                e.kind.label(),
                e.title,
                e.id,
                colibri_ide_core::truncate_str(&e.content, 220)
            ));
        }
        out
    }
}
