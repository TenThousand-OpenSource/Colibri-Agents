//! Native macOS SQLite 3 storage backend (`WAL` + `FTS5` BM25 + binary `f32` vector BLOBs).
//!
//! Uses Apple's system `libsqlite3` (`#[link(name = "sqlite3")]`) with zero external C build step.
//! All queries use parameterized prepared statements (zero SQL injection surface).

mod ffi;

pub use ffi::{SqliteDb, decode_f32_vec, encode_f32_vec};

use crate::embed::{cosine_similarity, offline_embed, tokenize_code};
use crate::episodic::{MemoryEntry, MemoryHit, MemoryKind, VectorBackend};
use chrono::{DateTime, Local};
use ffi::{
    SQLITE_OK, SQLITE_OPEN_CREATE, SQLITE_OPEN_FULLMUTEX, SQLITE_OPEN_READWRITE, Sqlite3Raw,
    Sqlite3StmtRaw, SqliteStmt, sqlite3_changes, sqlite3_close_v2, sqlite3_errmsg, sqlite3_exec,
    sqlite3_free, sqlite3_open_v2, sqlite3_prepare_v2,
};
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::Path;

impl SqliteDb {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("create_dir_all failed: {e}"))?;
        }
        let c_path = CString::new(path.to_string_lossy().as_bytes())
            .map_err(|e| format!("Invalid SQLite path: {e}"))?;
        let mut raw: *mut Sqlite3Raw = std::ptr::null_mut();
        let flags = SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE | SQLITE_OPEN_FULLMUTEX;
        let rc = unsafe { sqlite3_open_v2(c_path.as_ptr(), &mut raw, flags, std::ptr::null()) };
        if rc != SQLITE_OK || raw.is_null() {
            let msg = if raw.is_null() {
                format!("sqlite3_open_v2 failed (code {rc})")
            } else {
                let s = unsafe { CStr::from_ptr(sqlite3_errmsg(raw)).to_string_lossy().into_owned() };
                unsafe { sqlite3_close_v2(raw) };
                format!("sqlite3_open_v2 failed: {s}")
            };
            return Err(msg);
        }
        let db = Self {
            raw,
            path: path.to_path_buf(),
        };
        db.bootstrap_schema()?;
        Ok(db)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn bootstrap_schema(&self) -> Result<(), String> {
        self.exec_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 5000;
             PRAGMA temp_store = MEMORY;

             CREATE TABLE IF NOT EXISTS chats (
                 id TEXT PRIMARY KEY,
                 position INTEGER NOT NULL,
                 title TEXT NOT NULL,
                 workspace TEXT NOT NULL,
                 model_id TEXT NOT NULL,
                 updated_at TEXT NOT NULL,
                 payload_json TEXT NOT NULL
             );

             CREATE TABLE IF NOT EXISTS memories (
                 id TEXT PRIMARY KEY,
                 workspace_key TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 title TEXT NOT NULL,
                 content TEXT NOT NULL,
                 tags_json TEXT NOT NULL,
                 files_json TEXT NOT NULL,
                 created_at TEXT NOT NULL,
                 vector_blob BLOB NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_memories_ws ON memories(workspace_key);

             CREATE VIRTUAL TABLE IF NOT EXISTS memories_fts USING fts5(
                 id UNINDEXED,
                 workspace_key UNINDEXED,
                 title,
                 content,
                 tags
             );

             CREATE TABLE IF NOT EXISTS kv_meta (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             );",
        )
    }

    pub(crate) fn check(&self, rc: c_int) -> Result<(), String> {
        if rc == SQLITE_OK {
            Ok(())
        } else {
            Err(self.err_msg(rc))
        }
    }

    pub(crate) fn err_msg(&self, rc: c_int) -> String {
        unsafe {
            let p = sqlite3_errmsg(self.raw);
            if p.is_null() {
                format!("SQLite error code {rc}")
            } else {
                format!("SQLite({rc}): {}", CStr::from_ptr(p).to_string_lossy())
            }
        }
    }

    fn exec_batch(&self, sql: &str) -> Result<(), String> {
        let c_sql = CString::new(sql).map_err(|e| e.to_string())?;
        let mut err_ptr: *mut c_char = std::ptr::null_mut();
        let rc = unsafe {
            sqlite3_exec(self.raw, c_sql.as_ptr(), None, std::ptr::null_mut(), &mut err_ptr)
        };
        if rc != SQLITE_OK {
            let msg = if err_ptr.is_null() {
                self.err_msg(rc)
            } else {
                let s = unsafe { CStr::from_ptr(err_ptr).to_string_lossy().into_owned() };
                unsafe { sqlite3_free(err_ptr as *mut c_void) };
                format!("SQLite exec error: {s}")
            };
            return Err(msg);
        }
        Ok(())
    }

    fn prepare(&self, sql: &str) -> Result<SqliteStmt<'_>, String> {
        let mut raw: *mut Sqlite3StmtRaw = std::ptr::null_mut();
        let rc = unsafe {
            sqlite3_prepare_v2(
                self.raw,
                sql.as_ptr() as *const c_char,
                sql.len() as c_int,
                &mut raw,
                std::ptr::null_mut(),
            )
        };
        if rc != SQLITE_OK || raw.is_null() {
            return Err(self.err_msg(rc));
        }
        Ok(SqliteStmt { raw, _db: self })
    }

    /// Saves the full ordered list of chat payloads transactionally into SQLite.
    pub fn replace_all_chats(&self, rows: &[(String, String, String, String, String)]) -> Result<(), String> {
        self.exec_batch("BEGIN IMMEDIATE;")?;
        let res = (|| -> Result<(), String> {
            self.exec_batch("DELETE FROM chats;")?;
            let now = Local::now().to_rfc3339();
            for (pos, (id, title, workspace, model_id, payload_json)) in rows.iter().enumerate() {
                let mut st = self.prepare(
                    "INSERT INTO chats (id, position, title, workspace, model_id, updated_at, payload_json)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                )?;
                st.bind_text(1, id)?;
                st.bind_i64(2, pos as i64)?;
                st.bind_text(3, title)?;
                st.bind_text(4, workspace)?;
                st.bind_text(5, model_id)?;
                st.bind_text(6, &now)?;
                st.bind_text(7, payload_json)?;
                st.step_done()?;
            }
            Ok(())
        })();
        match res {
            Ok(()) => self.exec_batch("COMMIT;"),
            Err(e) => {
                let _ = self.exec_batch("ROLLBACK;");
                Err(e)
            }
        }
    }

    /// Loads all saved chat JSON payloads ordered by `position`.
    pub fn load_all_chats(&self) -> Result<Vec<String>, String> {
        let mut st = self.prepare("SELECT payload_json FROM chats ORDER BY position ASC")?;
        let mut out = Vec::new();
        while st.step_row()? {
            out.push(st.col_text(0));
        }
        Ok(out)
    }

    /// Returns `(chats_count, memories_count, db_size_bytes)`.
    pub fn stats(&self) -> (usize, usize, u64) {
        let c_cnt = self
            .prepare("SELECT COUNT(*) FROM chats")
            .ok()
            .and_then(|mut s| s.step_row().ok().filter(|&b| b).map(|_| s.col_i64(0) as usize))
            .unwrap_or(0);
        let m_cnt = self
            .prepare("SELECT COUNT(*) FROM memories")
            .ok()
            .and_then(|mut s| s.step_row().ok().filter(|&b| b).map(|_| s.col_i64(0) as usize))
            .unwrap_or(0);
        let bytes = std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        (c_cnt, m_cnt, bytes)
    }

    pub fn upsert_memory(&self, entry: &MemoryEntry) -> Result<(), String> {
        let tags_json = serde_json::to_string(&entry.tags).unwrap_or_else(|_| "[]".into());
        let files_json = serde_json::to_string(&entry.files).unwrap_or_else(|_| "[]".into());
        let blob = encode_f32_vec(&entry.vector);
        let created = entry.created_at.to_rfc3339();
        let tags_flat = entry.tags.join(" ");

        self.exec_batch("BEGIN IMMEDIATE;")?;
        let res = (|| -> Result<(), String> {
            {
                let mut st = self.prepare(
                    "INSERT INTO memories (id, workspace_key, kind, title, content, tags_json, files_json, created_at, vector_blob)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                     ON CONFLICT(id) DO UPDATE SET
                       workspace_key=excluded.workspace_key,
                       kind=excluded.kind,
                       title=excluded.title,
                       content=excluded.content,
                       tags_json=excluded.tags_json,
                       files_json=excluded.files_json,
                       created_at=excluded.created_at,
                       vector_blob=excluded.vector_blob",
                )?;
                st.bind_text(1, &entry.id)?;
                st.bind_text(2, &entry.workspace_key)?;
                st.bind_text(3, entry.kind.label())?;
                st.bind_text(4, &entry.title)?;
                st.bind_text(5, &entry.content)?;
                st.bind_text(6, &tags_json)?;
                st.bind_text(7, &files_json)?;
                st.bind_text(8, &created)?;
                st.bind_blob(9, &blob)?;
                st.step_done()?;
            }
            {
                let mut del = self.prepare("DELETE FROM memories_fts WHERE id = ?1")?;
                del.bind_text(1, &entry.id)?;
                del.step_done()?;
            }
            {
                let mut ins = self.prepare(
                    "INSERT INTO memories_fts (id, workspace_key, title, content, tags)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                )?;
                ins.bind_text(1, &entry.id)?;
                ins.bind_text(2, &entry.workspace_key)?;
                ins.bind_text(3, &entry.title)?;
                ins.bind_text(4, &entry.content)?;
                ins.bind_text(5, &tags_flat)?;
                ins.step_done()?;
            }
            Ok(())
        })();
        match res {
            Ok(()) => self.exec_batch("COMMIT;"),
            Err(e) => {
                let _ = self.exec_batch("ROLLBACK;");
                Err(e)
            }
        }
    }

    pub fn delete_memory(&self, id: &str) -> Result<bool, String> {
        let mut st = self.prepare("DELETE FROM memories WHERE id = ?1")?;
        st.bind_text(1, id)?;
        st.step_done()?;
        let changed = unsafe { sqlite3_changes(self.raw) } > 0;
        if let Ok(mut fts) = self.prepare("DELETE FROM memories_fts WHERE id = ?1") {
            let _ = fts.bind_text(1, id);
            let _ = fts.step_done();
        }
        Ok(changed)
    }

    pub fn list_memories(&self, workspace_key: Option<&str>) -> Result<Vec<MemoryEntry>, String> {
        let mut st = match workspace_key {
            Some(ws) => {
                let mut s = self.prepare(
                    "SELECT id, workspace_key, kind, title, content, tags_json, files_json, created_at, vector_blob
                     FROM memories WHERE workspace_key = ?1 ORDER BY created_at DESC",
                )?;
                s.bind_text(1, ws)?;
                s
            }
            None => self.prepare(
                "SELECT id, workspace_key, kind, title, content, tags_json, files_json, created_at, vector_blob
                 FROM memories ORDER BY created_at DESC",
            )?,
        };

        let mut out = Vec::new();
        while st.step_row()? {
            let created_at = DateTime::parse_from_rfc3339(&st.col_text(7))
                .map(|dt| dt.with_timezone(&Local))
                .unwrap_or_else(|_| Local::now());
            out.push(MemoryEntry {
                id: st.col_text(0),
                workspace_key: st.col_text(1),
                kind: MemoryKind::from_str_loose(&st.col_text(2)),
                title: st.col_text(3),
                content: st.col_text(4),
                tags: serde_json::from_str(&st.col_text(5)).unwrap_or_default(),
                files: serde_json::from_str(&st.col_text(6)).unwrap_or_default(),
                created_at,
                vector: decode_f32_vec(&st.col_blob(8)),
            });
        }
        Ok(out)
    }

    /// Hybrid FTS5 BM25 + packed binary `f32` vector cosine Reciprocal Rank Fusion search.
    pub fn search_memories_hybrid(
        &self,
        workspace_key: Option<&str>,
        query: &str,
        query_vec: &[f32],
        limit: usize,
    ) -> Vec<MemoryHit> {
        let all = match self.list_memories(workspace_key) {
            Ok(v) if !v.is_empty() => v,
            _ => return Vec::new(),
        };

        // 1. SQLite FTS5 BM25 lexical ranking
        let mut fts_ranks: HashMap<String, usize> = HashMap::new();
        let fts_tokens = tokenize_code(query);
        if !fts_tokens.is_empty() {
            let match_expr = fts_tokens
                .iter()
                .take(8)
                .map(|t| format!("\"{t}\"*"))
                .collect::<Vec<_>>()
                .join(" OR ");
            let sql = if workspace_key.is_some() {
                "SELECT id FROM memories_fts WHERE workspace_key = ?1 AND memories_fts MATCH ?2 ORDER BY bm25(memories_fts) LIMIT 50"
            } else {
                "SELECT id FROM memories_fts WHERE memories_fts MATCH ?1 ORDER BY bm25(memories_fts) LIMIT 50"
            };
            if let Ok(mut st) = self.prepare(sql) {
                let bound = if let Some(ws) = workspace_key {
                    st.bind_text(1, ws).and_then(|_| st.bind_text(2, &match_expr))
                } else {
                    st.bind_text(1, &match_expr)
                };
                if bound.is_ok() {
                    let mut rank = 0usize;
                    while st.step_row().unwrap_or(false) {
                        fts_ranks.insert(st.col_text(0), rank);
                        rank += 1;
                    }
                }
            }
        }

        // 2. Binary f32 vector cosine ranking
        let fallback_vec;
        let qv = if query_vec.is_empty() {
            fallback_vec = offline_embed(query);
            &fallback_vec[..]
        } else {
            query_vec
        };

        let mut vec_scored: Vec<(usize, f32)> = all
            .iter()
            .enumerate()
            .map(|(i, e)| (i, cosine_similarity(qv, &e.vector).max(0.0)))
            .collect();
        vec_scored.sort_by(|a, b| b.1.total_cmp(&a.1));

        // 3. Fuse FTS5 BM25 + Vector Cosine via Reciprocal Rank Fusion
        let mut scored: Vec<MemoryHit> = all
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                let fts_rrf = fts_ranks
                    .get(&e.id)
                    .map(|&r| 1.0 / (40.0 + (r as f32) + 1.0))
                    .unwrap_or(0.0);
                let vec_sim = cosine_similarity(qv, &e.vector).max(0.0);
                let vec_rank = vec_scored.iter().position(|(idx, _)| *idx == i).unwrap_or(50);
                let vec_rrf = if vec_sim > 0.05 {
                    1.0 / (40.0 + (vec_rank as f32) + 1.0)
                } else {
                    0.0
                };
                let score = fts_rrf * 25.0 + vec_rrf * 20.0 + vec_sim * 0.5;
                (score > 0.05).then(|| MemoryHit {
                    entry: e.clone(),
                    score,
                })
            })
            .collect();

        scored.sort_by(|a, b| b.score.total_cmp(&a.score));
        scored.truncate(limit.max(1));
        scored
    }
}

/// `VectorBackend` implementation backed directly by SQLite 3 (WAL + FTS5 + binary BLOB vectors).
pub struct SqliteMemoryBackend {
    db: std::sync::Mutex<SqliteDb>,
}

impl SqliteMemoryBackend {
    pub fn open(db_path: &Path) -> Result<Self, String> {
        let db = SqliteDb::open(db_path)?;
        // One-time transparent migration from legacy `episodic_memory.json` if present
        if let Some(dir) = db_path.parent() {
            let legacy = dir.join("episodic_memory.json");
            if legacy.is_file()
                && db.stats().1 == 0
                && let Ok(raw) = std::fs::read_to_string(&legacy)
                && let Ok(entries) = serde_json::from_str::<Vec<MemoryEntry>>(&raw)
            {
                for e in entries {
                    let _ = db.upsert_memory(&e);
                }
            }
        }
        Ok(Self {
            db: std::sync::Mutex::new(db),
        })
    }
}

impl VectorBackend for SqliteMemoryBackend {
    fn upsert(&mut self, entry: MemoryEntry) -> Result<(), String> {
        self.db.lock().unwrap().upsert_memory(&entry)
    }

    fn delete(&mut self, id: &str) -> Result<bool, String> {
        self.db.lock().unwrap().delete_memory(id)
    }

    fn list(&self, workspace_key: Option<&str>) -> Vec<MemoryEntry> {
        self.db.lock().unwrap().list_memories(workspace_key).unwrap_or_default()
    }

    fn search(
        &self,
        workspace_key: Option<&str>,
        query: &str,
        query_vec: &[f32],
        limit: usize,
    ) -> Vec<MemoryHit> {
        self.db
            .lock()
            .unwrap()
            .search_memories_hybrid(workspace_key, query, query_vec, limit)
    }
}

