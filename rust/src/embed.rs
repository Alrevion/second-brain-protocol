//! Embedding providers (Ollama / OpenAI) and pure-Rust vector math.
//!
//! No external `sqlite-vec` C extension is required: vectors are stored as
//! little-endian `f32` BLOBs in `.sb/index.db` (`vec_cache` + `chunk_vectors`)
//! and scored with exact cosine similarity (sub-20 ms at personal scale <= 100k
//! chunks), keeping the single static Rust binary portable.
//!
//! Precedence (VECTOR-STORE §4):
//!   1. Ollama (local, free): `SB_EMBED_URL` env or config `embed_url`
//!   2. OpenAI (cloud): `OPENAI_API_KEY` env (when `allow_cloud_embed: true`)

use crate::config::Config;
use serde_json::{json, Value};
use std::time::Duration;

const DEFAULT_OLLAMA_MODEL: &str = "nomic-embed-text";
const DEFAULT_OPENAI_MODEL: &str = "text-embedding-3-small";
const DEFAULT_OPENAI_BASE: &str = "https://api.openai.com";
const DEFAULT_TIMEOUT_SECS: u64 = 30;

#[derive(Debug, Clone)]
pub struct Embedder {
    pub provider: &'static str,
    pub model: String,
    pub base_url: String,
    pub api_key: Option<String>,
    pub is_cloud: bool,
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

impl Embedder {
    pub fn from_env_and_config(cfg: &Config) -> Option<Self> {
        let model_override = non_empty_env("SB_EMBED_MODEL").or_else(|| cfg.embed_model.clone());
        if let Some(url) = non_empty_env("SB_EMBED_URL").or_else(|| cfg.embed_url.clone()) {
            let base = url.trim_end_matches('/').to_string();
            return Some(Self {
                provider: "ollama",
                model: model_override.unwrap_or_else(|| DEFAULT_OLLAMA_MODEL.into()),
                base_url: base,
                api_key: None,
                is_cloud: false,
            });
        }
        if let Some(key) = non_empty_env("OPENAI_API_KEY") {
            if !cfg.allow_cloud_embed {
                return None;
            }
            let base = non_empty_env("SB_OPENAI_BASE_URL")
                .unwrap_or_else(|| DEFAULT_OPENAI_BASE.into())
                .trim_end_matches('/')
                .to_string();
            return Some(Self {
                provider: "openai",
                model: model_override.unwrap_or_else(|| DEFAULT_OPENAI_MODEL.into()),
                base_url: base,
                api_key: Some(key),
                is_cloud: true,
            });
        }
        None
    }

    fn agent(&self) -> ureq::Agent {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(DEFAULT_TIMEOUT_SECS)))
            .max_redirects(0)
            .max_redirects_will_error(true)
            .build()
            .into()
    }

    pub fn embed_one(&self, text: &str) -> Result<Vec<f32>, String> {
        let mut batch = self.embed_batch(&[text.to_string()])?;
        batch
            .pop()
            .ok_or_else(|| "embedding provider returned empty vector list".into())
    }

    pub fn embed_batch(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let agent = self.agent();
        let vectors = match self.provider {
            "ollama" => self.embed_ollama(&agent, texts)?,
            "openai" => self.embed_openai(&agent, texts)?,
            other => return Err(format!("unknown embedding provider '{}'", other)),
        };
        if vectors.len() != texts.len() {
            return Err(format!(
                "embedding count mismatch: expected {}, got {}",
                texts.len(),
                vectors.len()
            ));
        }
        let dim = vectors.first().map(Vec::len).unwrap_or(0);
        if dim == 0 || vectors.iter().any(|v| v.len() != dim) {
            return Err("embedding provider returned empty or inconsistent dimensions".into());
        }
        Ok(vectors)
    }

    fn embed_ollama(&self, agent: &ureq::Agent, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
        let url = format!("{}/api/embed", self.base_url);
        let payload = serde_json::to_string(&json!({
            "model": self.model,
            "input": texts,
        }))
        .map_err(|e| e.to_string())?;
        match agent
            .post(&url)
            .header("Content-Type", "application/json")
            .send(payload.as_bytes())
        {
            Ok(mut resp) => {
                let text = resp
                    .body_mut()
                    .read_to_string()
                    .map_err(|e| format!("ollama read failed: {}", e))?;
                let val: Value = serde_json::from_str(&text)
                    .map_err(|e| format!("ollama invalid JSON: {}", e))?;
                let arr = val
                    .get("embeddings")
                    .and_then(Value::as_array)
                    .ok_or_else(|| "ollama /api/embed response missing 'embeddings'".to_string())?;
                arr.iter().map(parse_vec).collect()
            }
            Err(ureq::Error::StatusCode(404)) => self.embed_ollama_legacy(agent, texts),
            Err(e) => Err(format!("ollama request failed: {}", e)),
        }
    }

    fn embed_ollama_legacy(
        &self,
        agent: &ureq::Agent,
        texts: &[String],
    ) -> Result<Vec<Vec<f32>>, String> {
        let url = format!("{}/api/embeddings", self.base_url);
        let mut out = Vec::with_capacity(texts.len());
        for item in texts {
            let payload = serde_json::to_string(&json!({
                "model": self.model,
                "prompt": item,
            }))
            .map_err(|e| e.to_string())?;
            let mut resp = agent
                .post(&url)
                .header("Content-Type", "application/json")
                .send(payload.as_bytes())
                .map_err(|e| format!("ollama legacy request failed: {}", e))?;
            let text = resp
                .body_mut()
                .read_to_string()
                .map_err(|e| format!("ollama legacy read failed: {}", e))?;
            let val: Value = serde_json::from_str(&text)
                .map_err(|e| format!("ollama legacy invalid JSON: {}", e))?;
            let vec_val = val
                .get("embedding")
                .ok_or_else(|| "ollama /api/embeddings response missing 'embedding'".to_string())?;
            out.push(parse_vec(vec_val)?);
        }
        Ok(out)
    }

    fn embed_openai(&self, agent: &ureq::Agent, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
        let url = format!("{}/v1/embeddings", self.base_url);
        let key = self.api_key.as_deref().unwrap_or("");
        let payload = serde_json::to_string(&json!({
            "model": self.model,
            "input": texts,
        }))
        .map_err(|e| e.to_string())?;
        let mut resp = agent
            .post(&url)
            .header("Content-Type", "application/json")
            .header("Authorization", &format!("Bearer {}", key))
            .send(payload.as_bytes())
            .map_err(|e| format!("openai request failed: {}", e))?;
        let text = resp
            .body_mut()
            .read_to_string()
            .map_err(|e| format!("openai read failed: {}", e))?;
        let val: Value =
            serde_json::from_str(&text).map_err(|e| format!("openai invalid JSON: {}", e))?;
        let data = val
            .get("data")
            .and_then(Value::as_array)
            .ok_or_else(|| "openai /v1/embeddings response missing 'data'".to_string())?;
        let mut indexed: Vec<(usize, Vec<f32>)> = Vec::with_capacity(data.len());
        for (fallback_idx, entry) in data.iter().enumerate() {
            let idx = entry
                .get("index")
                .and_then(Value::as_u64)
                .map(|n| n as usize)
                .unwrap_or(fallback_idx);
            let emb = entry
                .get("embedding")
                .ok_or_else(|| "openai embedding entry missing 'embedding'".to_string())?;
            indexed.push((idx, parse_vec(emb)?));
        }
        indexed.sort_by_key(|(idx, _)| *idx);
        Ok(indexed.into_iter().map(|(_, v)| v).collect())
    }
}

fn parse_vec(val: &Value) -> Result<Vec<f32>, String> {
    let arr = val
        .as_array()
        .ok_or_else(|| "embedding vector is not an array".to_string())?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(f) = item.as_f64() else {
            return Err("embedding vector contains non-numeric value".into());
        };
        out.push(f as f32);
    }
    Ok(out)
}

pub fn encode_vec(vec: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vec.len() * 4);
    for &f in vec {
        bytes.extend_from_slice(&f.to_le_bytes());
    }
    bytes
}

pub fn decode_vec(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| f32::from_le_bytes(*chunk))
        .collect()
}

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let mut dot = 0.0_f64;
    let mut na = 0.0_f64;
    let mut nb = 0.0_f64;
    for (&x, &y) in a.iter().zip(b.iter()) {
        let xf = x as f64;
        let yf = y as f64;
        dot += xf * yf;
        na += xf * xf;
        nb += yf * yf;
    }
    if na == 0.0 || nb == 0.0 {
        return 0.0;
    }
    (dot / (na.sqrt() * nb.sqrt())) as f32
}
