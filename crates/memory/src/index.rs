//! Structural code indexer, compact Repo Map (Project Atlas), and Hybrid BM25 + Vector RRF search.

use crate::embed::{cosine_similarity, offline_embed, tokenize_code};
use colibri_ide_core::{is_ignored_dir, truncate_str};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;
use walkdir::WalkDir;

const MAX_INDEXED_FILES: usize = 600;
const MAX_FILE_BYTES: u64 = 256 * 1024;
const CHUNK_MAX_LINES: usize = 64;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolOutline {
    pub kind: String,
    pub name: String,
    pub line: usize,
    pub signature: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodeChunk {
    pub id: String,
    pub rel_path: String,
    pub symbol: String,
    pub start_line: usize,
    pub end_line: usize,
    pub snippet: String,
    pub tokens: Vec<String>,
    pub vector: Vec<f32>,
}

#[derive(Debug, Clone)]
pub struct CodeSearchHit {
    pub rel_path: String,
    pub symbol: String,
    pub start_line: usize,
    pub end_line: usize,
    pub score: f32,
    pub snippet: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CodeIndex {
    pub chunks: Vec<CodeChunk>,
    pub file_outlines: HashMap<String, Vec<SymbolOutline>>,
    pub total_files: usize,
}

impl CodeIndex {
    /// Scans `workspace`, extracts structural code symbols (Rust/Python/JS/TS/Go/C/C++),
    /// builds a compact Repo Map, and indexes chunks with both BM25 tokens and dense vectors.
    pub fn build_for_workspace(workspace: &Path) -> Self {
        let mut chunks = Vec::new();
        let mut file_outlines: HashMap<String, Vec<SymbolOutline>> = HashMap::new();
        let mut total_files = 0usize;

        for entry in WalkDir::new(workspace)
            .max_depth(8)
            .into_iter()
            .filter_entry(|e| !is_ignored_dir(e.file_name().to_string_lossy().as_ref()))
            .flatten()
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            if !is_indexable_source(path) {
                continue;
            }
            if entry.metadata().map(|m| m.len()).unwrap_or(u64::MAX) > MAX_FILE_BYTES {
                continue;
            }
            let Ok(content) = std::fs::read_to_string(path) else {
                continue;
            };
            total_files += 1;
            if total_files > MAX_INDEXED_FILES {
                break;
            }
            let rel = path
                .strip_prefix(workspace)
                .unwrap_or(path)
                .to_string_lossy()
                .replace('\\', "/");

            let outlines = extract_file_outline(&content);
            let file_chunks = chunk_source_file(&rel, &content, &outlines);
            if !outlines.is_empty() {
                file_outlines.insert(rel, outlines);
            }
            chunks.extend(file_chunks);
        }

        Self {
            chunks,
            file_outlines,
            total_files,
        }
    }

    /// Generates a compact, token-efficient structural Repo Map (Project Atlas) so the LLM
    /// understands a huge codebase in ~400–900 tokens instead of reading dozens of files.
    pub fn render_repo_map(&self, max_chars: usize) -> String {
        let mut paths: Vec<&String> = self.file_outlines.keys().collect();
        paths.sort();

        let mut out = format!(
            "# Project Repo Map ({} indexed files, {} semantic chunks)\n",
            self.total_files,
            self.chunks.len()
        );
        for rel in paths {
            let Some(syms) = self.file_outlines.get(rel) else {
                continue;
            };
            let line = format!(
                "- `{rel}`: {}\n",
                syms.iter()
                    .take(12)
                    .map(|s| format!("{} {} (L{})", s.kind, s.name, s.line))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            if out.len() + line.len() > max_chars {
                out.push_str("... (use `code_search` or `outline_file` for deeper symbols)\n");
                break;
            }
            out.push_str(&line);
        }
        out
    }

    /// Hybrid retrieval combining BM25 lexical scoring + dense vector cosine similarity
    /// via Reciprocal Rank Fusion (RRF), returning the top `limit` most relevant code chunks.
    pub fn hybrid_search(&self, query: &str, query_vec: Option<&[f32]>, limit: usize) -> Vec<CodeSearchHit> {
        if self.chunks.is_empty() || query.trim().is_empty() {
            return Vec::new();
        }
        let q_tokens = tokenize_code(query);
        let q_vec_owned;
        let q_vec = match query_vec {
            Some(v) if !v.is_empty() => v,
            _ => {
                q_vec_owned = offline_embed(query);
                &q_vec_owned
            }
        };

        // Compute IDF for query terms across chunks
        let n = self.chunks.len() as f32;
        let avg_len = (self.chunks.iter().map(|c| c.tokens.len()).sum::<usize>() as f32 / n).max(1.0);
        let q_unique: HashSet<&String> = q_tokens.iter().collect();
        let mut df: HashMap<&String, usize> = HashMap::new();
        for c in &self.chunks {
            for t in &q_unique {
                if c.tokens.iter().any(|ct| ct == *t) {
                    *df.entry(*t).or_insert(0) += 1;
                }
            }
        }

        let mut bm25_scored: Vec<(usize, f32)> = Vec::with_capacity(self.chunks.len());
        let mut vec_scored: Vec<(usize, f32)> = Vec::with_capacity(self.chunks.len());

        let k1 = 1.5_f32;
        let b = 0.75_f32;
        for (idx, chunk) in self.chunks.iter().enumerate() {
            let dl = chunk.tokens.len() as f32;
            let mut bm25 = 0.0_f32;
            for t in &q_unique {
                let tf = chunk.tokens.iter().filter(|ct| *ct == *t).count() as f32;
                if tf > 0.0 {
                    let df_t = *df.get(t).unwrap_or(&1) as f32;
                    let idf = ((n - df_t + 0.5) / (df_t + 0.5) + 1.0).ln();
                    bm25 += idf * (tf * (k1 + 1.0)) / (tf + k1 * (1.0 - b + b * (dl / avg_len)));
                }
            }
            if bm25 > 0.0 {
                bm25_scored.push((idx, bm25));
            }
            let sim = cosine_similarity(q_vec, &chunk.vector);
            if sim > 0.01 {
                vec_scored.push((idx, sim));
            }
        }

        bm25_scored.sort_by(|a, b| b.1.total_cmp(&a.1));
        vec_scored.sort_by(|a, b| b.1.total_cmp(&a.1));

        // Reciprocal Rank Fusion (RRF, k = 60)
        let mut rrf: HashMap<usize, f32> = HashMap::new();
        for (rank, (idx, _)) in bm25_scored.iter().take(60).enumerate() {
            *rrf.entry(*idx).or_insert(0.0) += 1.0 / (60.0 + (rank as f32) + 1.0);
        }
        for (rank, (idx, _)) in vec_scored.iter().take(60).enumerate() {
            *rrf.entry(*idx).or_insert(0.0) += 1.0 / (60.0 + (rank as f32) + 1.0);
        }

        let mut merged: Vec<(usize, f32)> = rrf.into_iter().collect();
        merged.sort_by(|a, b| b.1.total_cmp(&a.1));
        merged
            .into_iter()
            .take(limit.max(1))
            .map(|(idx, score)| {
                let c = &self.chunks[idx];
                CodeSearchHit {
                    rel_path: c.rel_path.clone(),
                    symbol: c.symbol.clone(),
                    start_line: c.start_line,
                    end_line: c.end_line,
                    score,
                    snippet: c.snippet.clone(),
                }
            })
            .collect()
    }
}

/// Extracts high-level declarations (fn/struct/enum/trait/impl/class/def/interface) from source text.
pub fn extract_file_outline(content: &str) -> Vec<SymbolOutline> {
    static PATTERNS: OnceLock<Vec<(&'static str, Regex)>> = OnceLock::new();
    let pats = PATTERNS.get_or_init(|| {
        vec![
            ("fn", Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)").unwrap()),
            ("struct", Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?struct\s+([A-Za-z_][A-Za-z0-9_]*)").unwrap()),
            ("enum", Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?enum\s+([A-Za-z_][A-Za-z0-9_]*)").unwrap()),
            ("trait", Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?trait\s+([A-Za-z_][A-Za-z0-9_]*)").unwrap()),
            ("impl", Regex::new(r"^\s*impl(?:<[^>]*>)?\s+([A-Za-z0-9_:<> ]+?)\s*\{").unwrap()),
            ("class", Regex::new(r"^\s*(?:export\s+)?(?:default\s+)?class\s+([A-Za-z_][A-Za-z0-9_]*)").unwrap()),
            ("def", Regex::new(r"^\s*(?:async\s+)?def\s+([A-Za-z_][A-Za-z0-9_]*)").unwrap()),
            ("func", Regex::new(r"^\s*(?:export\s+)?(?:async\s+)?function\s+([A-Za-z_][A-Za-z0-9_]*)").unwrap()),
            ("interface", Regex::new(r"^\s*(?:export\s+)?interface\s+([A-Za-z_][A-Za-z0-9_]*)").unwrap()),
            ("go-fn", Regex::new(r"^\s*func\s+(?:\([^)]*\)\s*)?([A-Za-z_][A-Za-z0-9_]*)").unwrap()),
        ]
    });

    let mut out = Vec::new();
    for (idx, line) in content.lines().enumerate() {
        for (kind, re) in pats {
            if let Some(caps) = re.captures(line)
                && let Some(m) = caps.get(1)
            {
                out.push(SymbolOutline {
                    kind: (*kind).to_string(),
                    name: m.as_str().trim().to_string(),
                    line: idx + 1,
                    signature: truncate_str(line.trim(), 110),
                });
                break;
            }
        }
    }
    out
}

fn chunk_source_file(rel: &str, content: &str, outlines: &[SymbolOutline]) -> Vec<CodeChunk> {
    let lines: Vec<&str> = content.lines().collect();
    if lines.is_empty() {
        return Vec::new();
    }
    let mut chunks = Vec::new();
    if outlines.is_empty() {
        let mut start = 0usize;
        while start < lines.len() {
            let end = (start + CHUNK_MAX_LINES).min(lines.len());
            let body = lines[start..end].join("\n");
            let text_for_embed = format!("{rel}\n{body}");
            chunks.push(CodeChunk {
                id: format!("{rel}:{}-{}", start + 1, end),
                rel_path: rel.to_string(),
                symbol: format!("block L{}-{}", start + 1, end),
                start_line: start + 1,
                end_line: end,
                snippet: truncate_str(&body, 700),
                tokens: tokenize_code(&text_for_embed),
                vector: offline_embed(&text_for_embed),
            });
            start = end;
        }
        return chunks;
    }

    for (i, sym) in outlines.iter().enumerate() {
        let start_idx = sym.line.saturating_sub(1);
        let next_start = outlines
            .get(i + 1)
            .map(|n| n.line.saturating_sub(1))
            .unwrap_or(lines.len());
        let end_idx = next_start.min(start_idx + CHUNK_MAX_LINES).min(lines.len());
        if start_idx >= end_idx {
            continue;
        }
        let body = lines[start_idx..end_idx].join("\n");
        let text_for_embed = format!("{rel} {} {}\n{body}", sym.kind, sym.name);
        chunks.push(CodeChunk {
            id: format!("{rel}:{}-{}", start_idx + 1, end_idx),
            rel_path: rel.to_string(),
            symbol: format!("{} {}", sym.kind, sym.name),
            start_line: start_idx + 1,
            end_line: end_idx,
            snippet: truncate_str(&body, 700),
            tokens: tokenize_code(&text_for_embed),
            vector: offline_embed(&text_for_embed),
        });
    }
    chunks
}

fn is_indexable_source(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "rs" | "py" | "ts" | "tsx" | "js" | "jsx" | "go" | "c" | "h" | "cpp" | "hpp" | "swift" | "java" | "kt" | "toml" | "md" | "sql"
    )
}
