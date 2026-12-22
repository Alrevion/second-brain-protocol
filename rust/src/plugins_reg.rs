//! Built-in multi-registry plugin client (`Alrevion/sb-registry` + `registries:` in `sb.yaml`)
//! and safe `sb plugins publish` manifest generator.
//!
//! Security mitigations:
//! - HTTPS-only URLs (localhost allowed only with `SB_ALLOW_LOCAL_HTTP=1` for tests).
//! - Official registry stays first unless explicitly opted out via `registries_replace: true`.
//! - Every search row carries its `[registry]` label; ambiguous IDs across registries or
//!   namespaces are refused on `sb install` unless disambiguated with `--registry` or `<owner>/<id>`.
//! - Namespaced IDs (`<owner>/<id>`) enforce strict charset and anti-impersonation (owner matches
//!   GitHub repo owner); bare IDs stay reserved for `verified: true` official entries.
//! - Auto-discovered `topic:sbp-plugin` repos (`discovered.json`) are strictly quarantined:
//!   opt-in via `--include-community`, control-char sanitized, truncated to 180 chars, always
//!   stamped `verified: false`, and never eligible for silent bare-ID install.
//! - `sb plugins publish` validates the pack fail-closed, computes SHA-256 of any local archive,
//!   defaults to dry-run, never reads/stores tokens, and delegates optional `--submit` to `gh` CLI.

use crate::config::{Config, RegistrySource};
use crate::model;
use crate::pack;
use crate::util::read_text;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const DEFAULT_REGISTRY_NAME: &str = "official";
pub const DEFAULT_REGISTRY_URL: &str =
    "https://raw.githubusercontent.com/Alrevion/sb-registry/main/index.json";
const DEFAULT_REGISTRY_REPO: &str = "Alrevion/sb-registry";
const CACHE_TTL_SECS: u64 = 86_400;
const FETCH_TIMEOUT_SECS: u64 = 15;
const MAX_INDEX_BYTES: u64 = 16 * 1024 * 1024;

fn is_local_http(url: &str) -> bool {
    let allow = std::env::var("SB_ALLOW_LOCAL_HTTP")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    allow && (url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost"))
}

fn cache_dir() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("SB_REGISTRY_CACHE") {
        if !p.trim().is_empty() {
            return PathBuf::from(p).parent().map(Path::to_path_buf);
        }
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    Some(PathBuf::from(home).join(".sb").join("registries"))
}

fn cache_file(url: &str, suffix: &str) -> Option<PathBuf> {
    let mut h = Sha256::new();
    h.update(url.as_bytes());
    let key = format!("{:x}", h.finalize());
    if let Ok(p) = std::env::var("SB_REGISTRY_CACHE") {
        if !p.trim().is_empty() && suffix == "index" {
            return Some(PathBuf::from(p));
        }
    }
    cache_dir().map(|d| d.join(format!("{}-{}.json", &key[..16], suffix)))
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

fn sanitize_text(raw: &str, max_chars: usize) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_control() || c == '\u{007f}' {
                ' '
            } else {
                c
            }
        })
        .collect();
    cleaned
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max_chars)
        .collect()
}

pub fn valid_plugin_id(id: &str) -> bool {
    let parts: Vec<&str> = id.split('/').collect();
    let valid_seg = |s: &str| {
        !s.is_empty()
            && !s.starts_with('-')
            && !s.ends_with('-')
            && s.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    };
    match parts.as_slice() {
        [single] => valid_seg(single),
        [owner, slug] => valid_seg(owner) && valid_seg(slug),
        _ => false,
    }
}

pub fn extract_github_owner(repo_url: &str) -> Option<String> {
    let rest = repo_url
        .trim()
        .strip_prefix("https://github.com/")
        .or_else(|| repo_url.trim().strip_prefix("https://www.github.com/"))?;
    let owner = rest.split('/').next()?.trim().to_ascii_lowercase();
    if owner.is_empty()
        || owner.starts_with('-')
        || owner.ends_with('-')
        || !owner.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return None;
    }
    Some(owner)
}

pub fn effective_sources(cfg: &Config, filter: Option<&str>) -> Vec<RegistrySource> {
    if let Ok(env_url) = std::env::var("SB_REGISTRY_URL") {
        let trimmed = env_url.trim();
        if !trimmed.is_empty() {
            let src = RegistrySource {
                name: DEFAULT_REGISTRY_NAME.into(),
                url: trimmed.to_string(),
            };
            if let Some(f) = filter {
                if !f.eq_ignore_ascii_case(&src.name) {
                    return Vec::new();
                }
            }
            return vec![src];
        }
    }
    let mut sources: Vec<RegistrySource> = Vec::new();
    let has_official = cfg
        .registries
        .iter()
        .any(|r| r.name == DEFAULT_REGISTRY_NAME);
    if !cfg.registries_replace && !has_official {
        sources.push(RegistrySource {
            name: DEFAULT_REGISTRY_NAME.into(),
            url: DEFAULT_REGISTRY_URL.into(),
        });
    }
    sources.extend(cfg.registries.iter().cloned());
    if let Some(f) = filter {
        let want = f.trim().to_ascii_lowercase();
        sources.retain(|r| r.name.to_ascii_lowercase() == want);
    }
    sources
}

fn fetch_json_url(url: &str) -> Result<String, String> {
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

fn load_url_cached(url: &str, suffix: &str, refresh: bool) -> Result<Value, String> {
    let cache = cache_file(url, suffix);
    let skip_cache = refresh || std::env::var("SB_REGISTRY_URL").is_ok() || is_local_http(url);
    if !skip_cache {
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
    let fetched = match fetch_json_url(url) {
        Ok(text) => {
            if !skip_cache {
                if let Some(ref p) = cache {
                    if let Some(parent) = p.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = std::fs::write(p, &text);
                }
            }
            text
        }
        Err(fetch_err) => {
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
    serde_json::from_str(&fetched).map_err(|e| format!("invalid registry JSON ({}): {}", url, e))
}

fn sibling_discovered_url(index_url: &str) -> Option<String> {
    let (dir, file) = index_url.rsplit_once('/')?;
    if file == "index.json" {
        Some(format!("{}/discovered.json", dir))
    } else {
        None
    }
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
        if id == *t || id.ends_with(&format!("/{}", t)) {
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
        score += 3;
    }
    score
}

pub struct SearchOpts<'a> {
    pub query: &'a str,
    pub type_filter: Option<&'a str>,
    pub license_filter: Option<&'a str>,
    pub registry_filter: Option<&'a str>,
    pub no_exec: bool,
    pub include_community: bool,
    pub limit: usize,
    pub refresh: bool,
}

pub fn search_plugins_cfg(cfg: &Config, opts: &SearchOpts<'_>) -> Result<String, String> {
    let sources = effective_sources(cfg, opts.registry_filter);
    if sources.is_empty() {
        return Err(match opts.registry_filter {
            Some(name) => format!("registry '{}' is not configured in sb.yaml", name),
            None => "no plugin registries configured".into(),
        });
    }
    let multi = sources.len() > 1;
    let terms: Vec<String> = opts
        .query
        .split_whitespace()
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let tf = opts.type_filter.map(|s| s.trim().to_ascii_lowercase());
    let lf = opts.license_filter.map(|s| s.trim().to_ascii_lowercase());

    let mut ranked: Vec<(i32, String, bool, Value)> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut total_seen = 0usize;
    let mut any_ok = false;

    for src in &sources {
        match load_url_cached(&src.url, "index", opts.refresh) {
            Ok(doc) => {
                any_ok = true;
                if let Some(plugins) = doc.get("plugins").and_then(Value::as_array) {
                    total_seen += plugins.len();
                    for entry in plugins {
                        let s = score_entry(entry, &terms);
                        if s == 0 {
                            continue;
                        }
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
                        if opts.no_exec
                            && entry.get("executes").and_then(Value::as_bool) == Some(true)
                        {
                            continue;
                        }
                        ranked.push((s, src.name.clone(), false, entry.clone()));
                    }
                }
            }
            Err(e) => warnings.push(format!("WARN registry '{}': {}", src.name, e)),
        }

        if opts.include_community {
            if let Some(disc_url) = sibling_discovered_url(&src.url) {
                if let Ok(doc) = load_url_cached(&disc_url, "discovered", opts.refresh) {
                    if let Some(plugins) = doc.get("plugins").and_then(Value::as_array) {
                        total_seen += plugins.len();
                        for entry in plugins {
                            // Strictly sanitize and quarantine auto-discovered entries.
                            if opts.no_exec {
                                continue;
                            }
                            if let Some(ref want_type) = tf {
                                if want_type != "community" {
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
                            let s = score_entry(entry, &terms);
                            if s == 0 {
                                continue;
                            }
                            // Keep community repos ranked below curated verified hits.
                            ranked.push((
                                (s - 1).max(1),
                                format!("{}:topic", src.name),
                                true,
                                entry.clone(),
                            ));
                        }
                    }
                }
            }
        }
    }

    if !any_ok {
        return Err(warnings.join("\n"));
    }

    ranked.sort_by(|a, b| {
        a.2.cmp(&b.2)
            .then_with(|| b.0.cmp(&a.0))
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| field_str(&a.3, "id").cmp(field_str(&b.3, "id")))
    });
    ranked.truncate(opts.limit.max(1));

    let mut lines = Vec::new();
    if ranked.is_empty() {
        lines.push(format!(
            "no plugins matched '{}' (catalog size: {})",
            opts.query, total_seen
        ));
    } else {
        let header = if multi || opts.include_community {
            format!(
                "registry | id | type | ver | exec | trust | license | description ({}/{})",
                ranked.len(),
                total_seen
            )
        } else {
            format!(
                "id | type | ver | core | exec | license | description ({}/{})",
                ranked.len(),
                total_seen
            )
        };
        lines.push(header);
        for (_, reg_name, is_community, e) in &ranked {
            let exec = if *is_community {
                "unknown"
            } else if e.get("executes").and_then(Value::as_bool) == Some(true) {
                "yes"
            } else {
                "no"
            };
            let desc = sanitize_text(field_str(e, "description"), 180);
            if multi || opts.include_community {
                let trust =
                    if !*is_community && e.get("verified").and_then(Value::as_bool) == Some(true) {
                        "verified"
                    } else {
                        "unverified"
                    };
                lines.push(format!(
                    "[{}] {} | {} | {} | exec={} | {} | {} | {}",
                    reg_name,
                    field_str(e, "id"),
                    field_str(e, "type"),
                    field_str(e, "version"),
                    exec,
                    trust,
                    sanitize_text(field_str(e, "license"), 64),
                    desc
                ));
            } else {
                lines.push(format!(
                    "{} | {} | {} | {} | exec={} | {} | {}",
                    field_str(e, "id"),
                    field_str(e, "type"),
                    field_str(e, "version"),
                    field_str(e, "core"),
                    exec,
                    sanitize_text(field_str(e, "license"), 64),
                    desc
                ));
            }
        }
        lines.push("install: `sb install <id> [vault]` (use `--registry <name>` if ambiguous) · details: `sb plugins info <id>`".into());
    }
    lines.extend(warnings);
    Ok(lines.join("\n"))
}

pub fn plugin_info_cfg(
    cfg: &Config,
    id: &str,
    registry_filter: Option<&str>,
    refresh: bool,
) -> Result<String, String> {
    let sources = effective_sources(cfg, registry_filter);
    let want = id.trim().to_ascii_lowercase();
    let mut matches: Vec<(String, Value)> = Vec::new();
    for src in &sources {
        let Ok(doc) = load_url_cached(&src.url, "index", refresh) else {
            continue;
        };
        if let Some(plugins) = doc.get("plugins").and_then(Value::as_array) {
            for item in plugins {
                let entry_id = field_str(item, "id").to_ascii_lowercase();
                if entry_id == want || entry_id.ends_with(&format!("/{}", want)) {
                    matches.push((src.name.clone(), item.clone()));
                }
            }
        }
    }
    if matches.is_empty() {
        return Err(format!(
            "plugin '{}' not found in configured registries",
            id
        ));
    }
    if matches.len() > 1 {
        let names: Vec<String> = matches
            .iter()
            .map(|(r, e)| format!("[{}] {}", r, field_str(e, "id")))
            .collect();
        return Err(format!(
            "ambiguous plugin '{}' — specify <owner>/<id> or --registry: {}",
            id,
            names.join(", ")
        ));
    }
    let (reg_name, e) = &matches[0];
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
        "[{}] {} ({} v{})\ntype: {} · core: {} · license: {}\nauthor: {} · verified: {} · executes: {}\npermissions: {}\nrepo: {}\ntags: {}\ndownload ({}): {}\ndescription: {}\ninstall: sb install {} --registry {} [vault]",
        reg_name,
        field_str(e, "id"),
        sanitize_text(field_str(e, "name"), 80),
        field_str(e, "version"),
        field_str(e, "type"),
        field_str(e, "core"),
        sanitize_text(field_str(e, "license"), 64),
        sanitize_text(field_str(e, "author"), 80),
        e.get("verified").and_then(Value::as_bool).unwrap_or(false),
        e.get("executes").and_then(Value::as_bool).unwrap_or(false),
        perms,
        field_str(e, "repo"),
        tags,
        plat,
        dl_hint,
        sanitize_text(field_str(e, "description"), 240),
        field_str(e, "id"),
        reg_name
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

/// Resolves a bare or `<owner>/<id>` plugin ID across configured registries.
/// Refuses ambiguous matches across registries/namespaces so a custom registry
/// cannot silently shadow an official plugin.
pub fn resolve_download_cfg(
    cfg: &Config,
    id: &str,
    registry_filter: Option<&str>,
) -> Result<(String, String, String), String> {
    if !valid_plugin_id(id) {
        return Err(format!("invalid plugin id '{}'", id));
    }
    let sources = effective_sources(cfg, registry_filter);
    if sources.is_empty() {
        return Err(match registry_filter {
            Some(name) => format!("registry '{}' is not configured in sb.yaml", name),
            None => "no plugin registries configured".into(),
        });
    }
    let want = id.trim().to_ascii_lowercase();
    let mut exact: Vec<(String, Value)> = Vec::new();
    let mut suffix: Vec<(String, Value)> = Vec::new();
    for src in &sources {
        let Ok(doc) = load_url_cached(&src.url, "index", false) else {
            continue;
        };
        if let Some(plugins) = doc.get("plugins").and_then(Value::as_array) {
            for entry in plugins {
                let eid = field_str(entry, "id").to_ascii_lowercase();
                if eid == want {
                    exact.push((src.name.clone(), entry.clone()));
                } else if !want.contains('/') && eid.ends_with(&format!("/{}", want)) {
                    suffix.push((src.name.clone(), entry.clone()));
                }
            }
        }
    }
    let chosen = if !exact.is_empty() { exact } else { suffix };
    if chosen.is_empty() {
        return Err(format!(
            "plugin '{}' not found in configured registries (try `sb plugins search {}`)",
            id, id
        ));
    }
    if chosen.len() > 1 {
        let list: Vec<String> = chosen
            .iter()
            .map(|(r, e)| format!("[{}] {}", r, field_str(e, "id")))
            .collect();
        return Err(format!(
            "ambiguous plugin '{}' across registries/namespaces — specify --registry <name> or <owner>/<id>: {}",
            id,
            list.join(", ")
        ));
    }
    let (reg_name, entry) = &chosen[0];
    let (url, sha) = resolve_entry_download(entry)?;
    Ok((reg_name.clone(), url, sha))
}

pub struct PublishOpts<'a> {
    pub dir: &'a Path,
    pub repo: &'a str,
    pub download_url: Option<&'a str>,
    pub archive: Option<&'a Path>,
    pub tags: &'a str,
    pub out_path: Option<&'a Path>,
    pub submit: bool,
    pub registry_repo: &'a str,
}

fn contains_secret_like(text: &str) -> bool {
    let patterns = [
        "sk-",
        "ghp_",
        "gho_",
        "AKIA",
        "-----BEGIN ",
        "xoxb-",
        "Bearer ",
    ];
    patterns.iter().any(|p| text.contains(p))
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| {
        format!(
            "publish refused: cannot read archive '{}': {}",
            path.display(),
            e
        )
    })?;
    let mut h = Sha256::new();
    h.update(&bytes);
    Ok(format!("{:x}", h.finalize()))
}

/// Validates a local pack, builds a namespaced registry entry (`<owner>/<id>`),
/// refuses insecure URLs or secret-like text, defaults to dry-run output, and
/// optionally opens a review issue via the user's already-authenticated `gh` CLI
/// (never stores tokens, never auto-merges or pushes directly).
pub fn cmd_publish(opts: &PublishOpts<'_>, vault_root: &Path) -> Result<String, String> {
    let repo = opts.repo.trim().trim_end_matches('/');
    let owner = extract_github_owner(repo).ok_or_else(|| {
        "publish refused: --repo must be a public GitHub HTTPS URL (https://github.com/<owner>/<repo>)".to_string()
    })?;
    let reg = model::load(vault_root);
    let pack_manifest = pack::validate_pack_dir(opts.dir, &reg)
        .map_err(|e| e.replacen("install refused:", "publish refused:", 1))?;

    let pack_slug = model::get_string(&pack_manifest, "pack")
        .trim()
        .to_ascii_lowercase();
    let version = model::get_string(&pack_manifest, "version")
        .trim()
        .to_string();
    let full_id = format!("{}/{}", owner, pack_slug);
    if !valid_plugin_id(&full_id) {
        return Err(format!(
            "publish refused: derived namespaced id '{}' is invalid",
            full_id
        ));
    }

    // Locate primary plugin.json inside installs[]
    let mut primary_plugin: Option<Value> = None;
    let mut installs_paths = Vec::new();
    if let Some(arr) = pack_manifest.get("installs").and_then(Value::as_array) {
        for item in arr {
            installs_paths.push(opts.dir.join(model::json_str(item)));
        }
    }
    for p in installs_paths {
        let mut manifests = Vec::new();
        if p.is_dir() {
            model::walk_all(&p, &mut |f| {
                if f.file_name().map(|n| n == "plugin.json").unwrap_or(false) {
                    manifests.push(f.to_path_buf());
                }
            });
            manifests.sort();
        }
        if let Some(first) = manifests.first() {
            if let Ok(text) = read_text(first) {
                if let Ok(val) = serde_json::from_str::<Value>(&text) {
                    primary_plugin = Some(val);
                    break;
                }
            }
        }
    }
    let plugin = primary_plugin.ok_or_else(|| {
        "publish refused: no plugin.json found inside pack 'installs' paths".to_string()
    })?;
    let ptype = model::get_string(&plugin, "type");
    let core = {
        let c = model::get_string(&plugin, "core");
        if c.is_empty() {
            ">=0.4 <0.5".into()
        } else {
            c
        }
    };
    let description = sanitize_text(&model::get_string(&plugin, "description"), 240);
    let license = {
        let l = model::get_string(&plugin, "license");
        if l.is_empty() {
            "UNSPECIFIED".into()
        } else {
            l
        }
    };
    let author = {
        let a = model::get_string(&plugin, "author");
        if a.is_empty() {
            owner.clone()
        } else {
            sanitize_text(&a, 80)
        }
    };
    let executes = model::truthy(plugin.get("executes"));
    let permissions = plugin
        .get("permissions")
        .cloned()
        .unwrap_or_else(|| json!({"network": false, "shell": false, "paths": []}));
    let tags: Vec<String> = opts
        .tags
        .split(',')
        .map(|s| sanitize_text(s, 32).to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();

    if contains_secret_like(&description) || tags.iter().any(|t| contains_secret_like(t)) {
        return Err("publish refused: secret-like token detected in manifest metadata".into());
    }

    let dl_url = opts
        .download_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            "publish refused: pass --url https://github.com/<owner>/<repo>/releases/download/<tag>/<file>.tar.gz".to_string()
        })?;
    if !dl_url.starts_with("https://") {
        return Err("publish refused: --url must start with https://".into());
    }
    let sha256 = if let Some(archive_path) = opts.archive {
        sha256_file(archive_path)?
    } else {
        "<COMPUTE_64_HEX_SHA256>".into()
    };

    let entry = json!({
        "id": full_id,
        "name": model::get_string(&plugin, "name"),
        "type": ptype,
        "version": version,
        "core": core,
        "description": description,
        "repo": repo,
        "executes": executes,
        "permissions": permissions,
        "license": license,
        "author": author,
        "tags": tags,
        "verified": false,
        "downloads": {
            "any": {
                "url": dl_url,
                "sha256": sha256
            }
        }
    });
    let rendered = serde_json::to_string_pretty(&entry).map_err(|e| e.to_string())?;
    let target_rel = format!("plugins/{}.json", full_id);

    if let Some(out) = opts.out_path {
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(out, format!("{}\n", rendered)).map_err(|e| e.to_string())?;
    }

    if !opts.submit {
        let mut msg = format!(
            "dry-run: validated pack '{}' -> target path `{}`\n",
            full_id, target_rel
        );
        if opts.archive.is_none() {
            msg.push_str("note: pass --archive <pack.tar.gz> to compute the real 64-hex sha256\n");
        }
        if executes {
            msg.push_str(
                "note: executes=true plugins require maintainer review (verified=true) in curated index.json\n",
            );
        }
        if let Some(out) = opts.out_path {
            msg.push_str(&format!("wrote: {}\n", out.display()));
        }
        msg.push_str(&rendered);
        msg.push_str(
            "\nnext: re-run with `--submit` (uses your local `gh` CLI) to open a submission issue",
        );
        return Ok(msg);
    }

    if opts.archive.is_none() {
        return Err(
            "publish refused: --submit requires --archive <pack.tar.gz> so sha256 is verified"
                .into(),
        );
    }
    let reg_repo = if opts.registry_repo.trim().is_empty() {
        DEFAULT_REGISTRY_REPO
    } else {
        opts.registry_repo.trim()
    };
    let title = format!("[Plugin]: {}", full_id);
    let body = format!(
        "Automated submission generated by `sb plugins publish`.\n\nTarget file: `{}`\n\n```json\n{}\n```\n",
        target_rel, rendered
    );
    let status = Command::new("gh")
        .args([
            "issue",
            "create",
            "--repo",
            reg_repo,
            "--label",
            "plugin-submission",
            "--title",
            &title,
            "--body",
            &body,
        ])
        .output()
        .map_err(|e| format!("publish refused: could not invoke `gh` CLI ({})", e))?;
    if !status.status.success() {
        let stderr = String::from_utf8_lossy(&status.stderr);
        return Err(format!(
            "publish failed (`gh issue create`): {}",
            stderr.trim()
        ));
    }
    let url = String::from_utf8_lossy(&status.stdout).trim().to_string();
    Ok(format!(
        "submitted review issue for '{}' -> {}\ntarget path: {}",
        full_id, url, target_rel
    ))
}
