//! Built-in plugin registry client (`Alrevion/sb-registry` `index.json`).
//!
//! Fetches the lightweight catalog index (no third-party source code), caches it
//! locally for 24h in `~/.sb/registry-index.json`, and returns compact 1-line
//! projections for both `sb plugins search` (CLI) and `find_plugin` (read-only MCP).
//! `sb install <id>` uses `resolve_download` to obtain the pinned HTTPS URL + SHA-256.

use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const DEFAULT_REGISTRY_URL: &str =
    "https://raw.githubusercontent.com/Alrevion/sb-registry/main/index.json";
const CACHE_TTL_SECS: u64 = 86_400;
const FETCH_TIMEOUT_SECS: u64 = 15;
const MAX_INDEX_BYTES: u64 = 16 * 1024 * 1024;

fn registry_url() -> String {
    std::env::var("SB_REGISTRY_URL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_REGISTRY_URL.to_string())
}

fn is_local_http(url: &str) -> bool {
    let allow = std::env::var("SB_ALLOW_LOCAL_HTTP")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    allow && (url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost"))
}

fn cache_path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("SB_REGISTRY_CACHE") {
        if !p.trim().is_empty() {
            return Some(PathBuf::from(p));
        }
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    Some(PathBuf::from(home).join(".sb").join("registry-index.json"))
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn cache_fresh(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    let Ok(modified) = meta.modified() else {
        return false;
    };
    let age = modified
        .duration_since(UNIX_EPOCH)
        .map(|d| unix_now().saturating_sub(d.as_secs()))
        .unwrap_or(u64::MAX);
    age < CACHE_TTL_SECS
}

fn fetch_index_json(url: &str) -> Result<String, String> {
    if !url.starts_with("https://") && !is_local_http(url) {
        return Err(format!("refused: insecure registry URL '{}'", url));
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(FETCH_TIMEOUT_SECS)))
        .http_status_as_error(false)
        .user_agent(format!("sb/{}", crate::VERSION))
        .build()
        .into();
    let mut resp = agent
        .get(url)
        .call()
        .map_err(|e| format!("registry fetch failed ({}): {}", url, e))?;
    let status = resp.status().as_u16();
    if status != 200 {
        return Err(format!("registry returned HTTP {} for {}", status, url));
    }
    let mut buf = Vec::new();
    resp.body_mut()
        .as_reader()
        .take(MAX_INDEX_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("registry read error: {}", e))?;
    if buf.len() as u64 > MAX_INDEX_BYTES {
        return Err("registry index exceeded 16 MB limit".into());
    }
    String::from_utf8(buf).map_err(|_| "registry index is not valid UTF-8".into())
}

pub fn load_registry(refresh: bool) -> Result<Value, String> {
    let url = registry_url();
    let cache = cache_path();
    let use_cache = !refresh && std::env::var("SB_REGISTRY_URL").is_err();
    if use_cache {
        if let Some(ref p) = cache {
            if p.is_file() && cache_fresh(p) {
                if let Ok(text) = std::fs::read_to_string(p) {
                    if let Ok(val) = serde_json::from_str::<Value>(&text) {
                        return Ok(val);
                    }
                }
            }
        }
    }
    let fetched = match fetch_index_json(&url) {
        Ok(text) => {
            if let Some(ref p) = cache {
                if std::env::var("SB_REGISTRY_URL").is_err() {
                    if let Some(parent) = p.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = std::fs::write(p, &text);
                }
            }
            text
        }
        Err(fetch_err) => {
            // Fall back to stale cache if offline.
            if let Some(ref p) = cache {
                if p.is_file() {
                    if let Ok(text) = std::fs::read_to_string(p) {
                        if let Ok(val) = serde_json::from_str::<Value>(&text) {
                            return Ok(val);
                        }
                    }
                }
            }
            return Err(fetch_err);
        }
    };
    serde_json::from_str(&fetched).map_err(|e| format!("invalid registry index JSON: {}", e))
}

fn current_platform_key() -> &'static str {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "aarch64-apple-darwin"
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        "x86_64-apple-darwin"
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "x86_64-unknown-linux-gnu"
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        "x86_64-pc-windows-msvc"
    } else {
        "any"
    }
}

fn field_str<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn tags_vec(v: &Value) -> Vec<String> {
    v.get("tags")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(|s| s.to_ascii_lowercase())
                .collect()
        })
        .unwrap_or_default()
}

fn score_entry(entry: &Value, terms: &[String]) -> i32 {
    if terms.is_empty() {
        return if entry.get("verified").and_then(Value::as_bool) == Some(true) {
            2
        } else {
            1
        };
    }
    let id = field_str(entry, "id").to_ascii_lowercase();
    let name = field_str(entry, "name").to_ascii_lowercase();
    let desc = field_str(entry, "description").to_ascii_lowercase();
    let ptype = field_str(entry, "type").to_ascii_lowercase();
    let author = field_str(entry, "author").to_ascii_lowercase();
    let tags = tags_vec(entry);

    let mut score = 0i32;
    for t in terms {
        let mut hit = 0i32;
        if id == *t {
            hit += 20;
        } else if id.contains(t) {
            hit += 10;
        }
        if tags.iter().any(|tag| tag == t) {
            hit += 12;
        } else if tags.iter().any(|tag| tag.contains(t)) {
            hit += 6;
        }
        if name.contains(t) {
            hit += 8;
        }
        if ptype.contains(t) {
            hit += 5;
        }
        if desc.contains(t) {
            hit += 4;
        }
        if author.contains(t) {
            hit += 2;
        }
        if hit == 0 {
            return 0;
        }
        score += hit;
    }
    if entry.get("verified").and_then(Value::as_bool) == Some(true) {
        score += 2;
    }
    score
}

pub fn search_plugins(
    query: &str,
    type_filter: Option<&str>,
    license_filter: Option<&str>,
    no_exec: bool,
    limit: usize,
    refresh: bool,
) -> Result<String, String> {
    let doc = load_registry(refresh)?;
    let plugins = doc
        .get("plugins")
        .and_then(Value::as_array)
        .ok_or_else(|| "registry index missing 'plugins' array".to_string())?;
    let terms: Vec<String> = query
        .split_whitespace()
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let tf = type_filter.map(|s| s.trim().to_ascii_lowercase());
    let lf = license_filter.map(|s| s.trim().to_ascii_lowercase());

    let mut ranked: Vec<(i32, &Value)> = Vec::new();
    for entry in plugins {
        if let Some(ref want_type) = tf {
            if field_str(entry, "type").to_ascii_lowercase() != *want_type {
                continue;
            }
        }
        if let Some(ref want_lic) = lf {
            if !field_str(entry, "license")
                .to_ascii_lowercase()
                .contains(want_lic)
            {
                continue;
            }
        }
        if no_exec && entry.get("executes").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let s = score_entry(entry, &terms);
        if s > 0 {
            ranked.push((s, entry));
        }
    }
    ranked.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| field_str(a.1, "id").cmp(field_str(b.1, "id")))
    });
    ranked.truncate(limit.max(1));

    if ranked.is_empty() {
        return Ok(format!(
            "no plugins matched '{}' (catalog size: {})",
            query,
            plugins.len()
        ));
    }

    let mut lines = vec![format!(
        "id | type | ver | core | exec | license | description ({}/{})",
        ranked.len(),
        plugins.len()
    )];
    for (_, e) in &ranked {
        let exec = if e.get("executes").and_then(Value::as_bool) == Some(true) {
            "yes"
        } else {
            "no"
        };
        let desc = field_str(e, "description").replace('\n', " ");
        lines.push(format!(
            "{} | {} | {} | {} | exec={} | {} | {}",
            field_str(e, "id"),
            field_str(e, "type"),
            field_str(e, "version"),
            field_str(e, "core"),
            exec,
            field_str(e, "license"),
            desc
        ));
    }
    lines.push("install: `sb install <id> [vault]` · details: `sb plugins info <id>`".into());
    Ok(lines.join("\n"))
}

pub fn plugin_info(id: &str, refresh: bool) -> Result<String, String> {
    let doc = load_registry(refresh)?;
    let plugins = doc
        .get("plugins")
        .and_then(Value::as_array)
        .ok_or_else(|| "registry index missing 'plugins' array".to_string())?;
    let want = id.trim().to_ascii_lowercase();
    let Some(e) = plugins
        .iter()
        .find(|item| field_str(item, "id").to_ascii_lowercase() == want)
    else {
        return Err(format!("plugin '{}' not found in registry", id));
    };
    let perms = e
        .get("permissions")
        .map(|v| v.to_string())
        .unwrap_or_else(|| "{}".into());
    let tags = tags_vec(e).join(", ");
    let plat = current_platform_key();
    let dl_hint = resolve_entry_download(e)
        .map(|(u, h)| format!("{} (sha256: {})", u, h))
        .unwrap_or_else(|_| format!("no download for platform '{}'", plat));
    Ok(format!(
        "{} ({} v{})\ntype: {} · core: {} · license: {}\nauthor: {} · verified: {} · executes: {}\npermissions: {}\nrepo: {}\ntags: {}\ndownload ({}): {}\ndescription: {}\ninstall: sb install {} [vault]",
        field_str(e, "id"),
        field_str(e, "name"),
        field_str(e, "version"),
        field_str(e, "type"),
        field_str(e, "core"),
        field_str(e, "license"),
        field_str(e, "author"),
        e.get("verified").and_then(Value::as_bool).unwrap_or(false),
        e.get("executes").and_then(Value::as_bool).unwrap_or(false),
        perms,
        field_str(e, "repo"),
        tags,
        plat,
        dl_hint,
        field_str(e, "description"),
        field_str(e, "id")
    ))
}

fn resolve_entry_download(entry: &Value) -> Result<(String, String), String> {
    let downloads = entry
        .get("downloads")
        .and_then(Value::as_object)
        .ok_or_else(|| "plugin entry has no 'downloads' map".to_string())?;
    let plat = current_platform_key();
    let pick = downloads
        .get(plat)
        .or_else(|| downloads.get("any"))
        .ok_or_else(|| {
            format!(
                "plugin '{}' has no prebuilt archive for platform '{}'",
                field_str(entry, "id"),
                plat
            )
        })?;
    let url = field_str(pick, "url").to_string();
    let sha = field_str(pick, "sha256").to_string();
    if !url.starts_with("https://") && !is_local_http(&url) {
        return Err(format!("refused: insecure download URL '{}'", url));
    }
    if sha.len() != 64 || !sha.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("refused: invalid sha256 digest for '{}'", url));
    }
    Ok((url, sha))
}

pub fn resolve_download(id: &str) -> Result<(String, String), String> {
    let doc = load_registry(false)?;
    let plugins = doc
        .get("plugins")
        .and_then(Value::as_array)
        .ok_or_else(|| "registry index missing 'plugins' array".to_string())?;
    let want = id.trim().to_ascii_lowercase();
    let Some(entry) = plugins
        .iter()
        .find(|item| field_str(item, "id").to_ascii_lowercase() == want)
    else {
        return Err(format!(
            "plugin '{}' not found in registry (try `sb plugins search {}`)",
            id, id
        ));
    };
    resolve_entry_download(entry)
}
