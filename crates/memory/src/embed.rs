//! Embedding generation (local Colibri `/v1/embeddings` with zero-dependency offline fallback)
//! and fast cosine similarity math for hybrid vector + BM25 retrieval.

use serde_json::json;
use std::time::Duration;

pub const FALLBACK_DIM: usize = 256;

/// Embeds text using local OpenAI-compatible `/v1/embeddings` if reachable,
/// falling back transparently to deterministic feature-hashed dense vectors
/// (word tokens + character trigrams) so semantic/fuzzy search works 100% offline.
#[derive(Clone)]
pub struct Embedder {
    http: reqwest::Client,
}

impl Default for Embedder {
    fn default() -> Self {
        Self::new()
    }
}

impl Embedder {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .expect("embedder http client");
        Self { http }
    }

    /// Tries local OpenAI-compatible `/v1/embeddings`; returns offline dense vector on failure.
    pub async fn embed_or_fallback(
        &self,
        base_url: Option<&str>,
        api_key: &str,
        model: Option<&str>,
        text: &str,
    ) -> Vec<f32> {
        if let (Some(url), Some(m)) = (base_url, model)
            && !url.trim().is_empty()
            && !m.trim().is_empty()
            && let Ok(vec) = self.embed_remote(url, api_key, m, text).await
            && !vec.is_empty()
        {
            return l2_normalize(vec);
        }
        offline_embed(text)
    }

    async fn embed_remote(
        &self,
        base_url: &str,
        api_key: &str,
        model: &str,
        text: &str,
    ) -> Result<Vec<f32>, String> {
        let url = format!("{}/v1/embeddings", base_url.trim_end_matches('/'));
        let mut req = self.http.post(&url).json(&json!({
            "model": model,
            "input": text,
        }));
        if !api_key.trim().is_empty() {
            req = req.bearer_auth(api_key.trim());
        }
        let resp = req.send().await.map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status()));
        }
        let body: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
        let arr = body
            .pointer("/data/0/embedding")
            .and_then(|v| v.as_array())
            .ok_or_else(|| "Missing embedding array".to_string())?;
        let out: Vec<f32> = arr
            .iter()
            .filter_map(|v| v.as_f64().map(|x| x as f32))
            .collect();
        Ok(out)
    }
}

/// Deterministic, zero-dependency 256-dim dense vector via signed feature hashing
/// combining identifier tokens (camelCase/snake_case split) and character trigrams.
pub fn offline_embed(text: &str) -> Vec<f32> {
    let mut v = vec![0.0_f32; FALLBACK_DIM];
    for tok in tokenize_code(text) {
        add_hashed_feature(&mut v, tok.as_bytes(), 2.0);
        if tok.len() >= 3 {
            let bytes = tok.as_bytes();
            for w in bytes.windows(3) {
                add_hashed_feature(&mut v, w, 0.65);
            }
        }
    }
    l2_normalize(v)
}

/// Splits source code or natural language into normalized lowercase tokens,
/// breaking apart `snake_case`, `camelCase`, `kebab-case`, and path separators.
pub fn tokenize_code(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;

    for ch in text.chars() {
        if ch.is_alphanumeric() {
            if ch.is_uppercase() && prev_lower && !cur.is_empty() {
                if cur.len() >= 2 {
                    out.push(cur.to_lowercase());
                }
                cur.clear();
            }
            prev_lower = ch.is_lowercase();
            cur.push(ch);
        } else {
            if cur.len() >= 2 {
                out.push(cur.to_lowercase());
            }
            cur.clear();
            prev_lower = false;
        }
    }
    if cur.len() >= 2 {
        out.push(cur.to_lowercase());
    }
    out
}

#[inline]
fn add_hashed_feature(vec: &mut [f32], bytes: &[u8], weight: f32) {
    // FNV-1a 64-bit hash: fast, deterministic across runs and platforms
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100000001b3);
    }
    let idx = (h as usize) % vec.len();
    let sign = if (h >> 63) == 0 { 1.0_f32 } else { -1.0_f32 };
    vec[idx] += sign * weight;
}

pub fn l2_normalize(mut v: Vec<f32>) -> Vec<f32> {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 1e-8 {
        for x in &mut v {
            *x /= norm;
        }
    }
    v
}

#[inline]
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}
