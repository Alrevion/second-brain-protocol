//! Provenance verification and static type-property checks (v0.4.2):
//! - Local `src` path validation (offline, instant, traversal-safe).
//! - Optional external URL liveness checks (`--verify-urls`) with Wayback
//!   Machine availability fallback for vanished pages (404/410/network failure).
//! - Monotonic `local` and `scope` type-property propagation over `from` lineage
//!   (inspired by static type properties, arXiv:2106.08470).
//! - Structured graph reference checks (`from`, `links`, `supersedes`) and
//!   shared `[[wiki-link]]` extraction.

use crate::frontmatter::{as_list, parse};
use crate::model;
use crate::util::read_text;
use regex::Regex;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path};
use std::sync::OnceLock;
use std::time::Duration;

const DEFAULT_HTTP_TIMEOUT_SECS: u64 = 8;
const DEFAULT_WAYBACK_API: &str = "https://archive.org/wayback/available";

fn wiki_link_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\[\[([^\]|]+)(?:\|[^\]]*)?\]\]").unwrap())
}

pub fn extract_wiki_links(body: &str) -> Vec<String> {
    wiki_link_re()
        .captures_iter(body)
        .filter_map(|cap| cap.get(1).map(|m| m.as_str().trim().to_string()))
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn is_external_url(raw: &str) -> bool {
    let low = raw.trim().to_ascii_lowercase();
    low.starts_with("http://") || low.starts_with("https://")
}

pub fn extract_urls(src_list: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in src_list {
        let trimmed = item.trim();
        if is_external_url(trimmed) && seen.insert(trimmed.to_string()) {
            out.push(trimmed.to_string());
        }
    }
    out
}

/// Validates that every non-URL entry in `src` resolves to an existing file or
/// directory inside `root` (blocks missing files and `..` traversal escapes).
pub fn check_local_src(root: &Path, src_list: &[String]) -> Vec<String> {
    let mut errors = Vec::new();
    let Ok(canon_root) = root.canonicalize() else {
        return errors;
    };
    for raw in src_list {
        let trimmed = raw.trim();
        if trimmed.is_empty() || is_external_url(trimmed) {
            continue;
        }
        let low = trimmed.to_ascii_lowercase();
        if low.starts_with("mailto:") || low.starts_with("url:") {
            continue;
        }
        let stripped = trimmed
            .strip_prefix("file:")
            .unwrap_or(trimmed)
            .split('#')
            .next()
            .unwrap_or("")
            .trim();
        if stripped.is_empty() {
            continue;
        }
        let rel = Path::new(stripped);
        if rel.is_absolute()
            || rel
                .components()
                .any(|c| matches!(c, Component::ParentDir | Component::Prefix(_)))
        {
            errors.push(format!(
                "src '{}' escapes vault root (use vault-relative path without '..')",
                trimmed
            ));
            continue;
        }
        let candidate = canon_root.join(rel);
        if !candidate.exists() {
            errors.push(format!("src '{}' does not exist in vault", trimmed));
            continue;
        }
        match candidate.canonicalize() {
            Ok(canon) if canon.starts_with(&canon_root) => {}
            _ => errors.push(format!("src '{}' escapes vault root via symlink", trimmed)),
        }
    }
    errors
}

#[derive(Debug, Clone)]
pub enum UrlStatus {
    Alive {
        url: String,
        code: u16,
    },
    Blocked {
        url: String,
        code: u16,
    },
    Archived {
        url: String,
        reason: String,
        archive_url: String,
        timestamp: String,
    },
    Unreachable {
        url: String,
        reason: String,
    },
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

fn http_agent(timeout_secs: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(timeout_secs)))
        .max_redirects(3)
        .build()
        .into()
}

fn lookup_wayback(agent: &ureq::Agent, url: &str) -> Option<(String, String)> {
    let api_base =
        std::env::var("SB_WAYBACK_API").unwrap_or_else(|_| DEFAULT_WAYBACK_API.to_string());
    let sep = if api_base.contains('?') { '&' } else { '?' };
    let query_url = format!("{}{}url={}", api_base, sep, percent_encode(url));
    let mut resp = agent
        .get(&query_url)
        .header("User-Agent", "sb-protocol/0.4")
        .call()
        .ok()?;
    let text = resp.body_mut().read_to_string().ok()?;
    let val: Value = serde_json::from_str(&text).ok()?;
    let closest = val.pointer("/archived_snapshots/closest")?;
    if closest.get("available").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let archive_url = closest.get("url").and_then(Value::as_str)?.to_string();
    let timestamp = closest
        .get("timestamp")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    Some((archive_url, timestamp))
}

fn check_single_url(agent: &ureq::Agent, url: &str) -> UrlStatus {
    let head = agent
        .head(url)
        .header("User-Agent", "sb-protocol/0.4")
        .call();
    let outcome = match head {
        Err(ureq::Error::StatusCode(405 | 400 | 501)) => agent
            .get(url)
            .header("User-Agent", "sb-protocol/0.4")
            .header("Range", "bytes=0-0")
            .call(),
        other => other,
    };
    match outcome {
        Ok(resp) => UrlStatus::Alive {
            url: url.to_string(),
            code: resp.status().as_u16(),
        },
        Err(ureq::Error::StatusCode(code)) if (200..400).contains(&code) => UrlStatus::Alive {
            url: url.to_string(),
            code,
        },
        Err(ureq::Error::StatusCode(code @ (403 | 429))) => UrlStatus::Blocked {
            url: url.to_string(),
            code,
        },
        Err(ureq::Error::StatusCode(code)) => {
            let reason = format!("HTTP {}", code);
            if matches!(code, 404 | 410) {
                if let Some((archive_url, timestamp)) = lookup_wayback(agent, url) {
                    return UrlStatus::Archived {
                        url: url.to_string(),
                        reason,
                        archive_url,
                        timestamp,
                    };
                }
            }
            UrlStatus::Unreachable {
                url: url.to_string(),
                reason,
            }
        }
        Err(err) => {
            let reason = err.to_string();
            if let Some((archive_url, timestamp)) = lookup_wayback(agent, url) {
                UrlStatus::Archived {
                    url: url.to_string(),
                    reason,
                    archive_url,
                    timestamp,
                }
            } else {
                UrlStatus::Unreachable {
                    url: url.to_string(),
                    reason,
                }
            }
        }
    }
}

pub fn check_urls(urls: &[String], timeout_secs: u64) -> Vec<UrlStatus> {
    if urls.is_empty() {
        return Vec::new();
    }
    let agent = http_agent(if timeout_secs == 0 {
        DEFAULT_HTTP_TIMEOUT_SECS
    } else {
        timeout_secs
    });
    urls.iter().map(|u| check_single_url(&agent, u)).collect()
}

pub fn format_url_status(status: &UrlStatus) -> String {
    match status {
        UrlStatus::Alive { url, code } => format!("ok       HTTP {} {}", code, url),
        UrlStatus::Blocked { url, code } => {
            format!("blocked  HTTP {} {} (anti-bot/rate-limit)", code, url)
        }
        UrlStatus::Archived {
            url,
            reason,
            archive_url,
            timestamp,
        } => format!(
            "archived {} ({}) -> Wayback [{}] {}",
            url, reason, timestamp, archive_url
        ),
        UrlStatus::Unreachable { url, reason } => format!("dead     {} ({})", url, reason),
    }
}

fn collect_md(dir: &Path, root: &Path, out: &mut Vec<(String, std::path::PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            collect_md(&path, root, out);
        } else if name.ends_with(".md") {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, path));
        }
    }
}

/// Loads all atoms under `memory/` and `staging/` keyed by `id`, full relative
/// path, relative path without `.md`, and filename stem (`memory/` wins on ties).
pub fn known_atom_refs(root: &Path) -> HashMap<String, Value> {
    let reg = model::load(root);
    let mut map: HashMap<String, Value> = HashMap::new();
    // Insert staging first so accepted memory/ atoms overwrite on duplicate keys.
    for dir_name in ["staging", "memory"] {
        let dir = root.join(dir_name);
        if !dir.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        collect_md(&dir, root, &mut files);
        files.sort_by(|a, b| a.0.cmp(&b.0));
        for (rel, path) in files {
            let Ok(text) = read_text(&path) else {
                continue;
            };
            let Ok((meta, body)) = parse(&text) else {
                continue;
            };
            let atom = model::expand(&rel, &meta, &reg, &body);
            let id = model::get_string(&atom, "id");
            let no_ext = rel.trim_end_matches(".md").to_string();
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            map.insert(rel.clone(), atom.clone());
            map.insert(no_ext, atom.clone());
            if !id.is_empty() {
                map.insert(id, atom.clone());
            }
            if !stem.is_empty() {
                map.insert(stem, atom);
            }
        }
    }
    map
}

fn normalize_ref_key(raw: &str) -> String {
    let trimmed = raw.trim();
    let stripped = trimmed.strip_prefix("./").unwrap_or(trimmed);
    stripped.trim_end_matches(".md").to_string()
}

/// Monotonic privacy/locality type-property check: a derived atom cannot drop
/// `local: true` or weaken `scope` (`private` or `client:<id>`) inherited from
/// any resolved `from` parent.
pub fn check_scope_local_propagation(
    atom: &Value,
    parent: &Value,
    parent_ref: &str,
) -> Vec<String> {
    let mut errors = Vec::new();
    let parent_local = model::truthy(parent.get("local"));
    let child_local = model::truthy(atom.get("local"));
    if parent_local && !child_local {
        errors.push(format!(
            "type-property violation — cannot derive non-local atom from local: true source '{}' \
             (set local: true)",
            parent_ref
        ));
    }
    let parent_scope = model::get_str(parent, "scope").unwrap_or("work");
    let child_scope = model::get_str(atom, "scope").unwrap_or("work");
    if parent_scope == "private" && child_scope != "private" {
        errors.push(format!(
            "type-property violation — cannot weaken scope from private source '{}' to '{}' \
             (set scope: private)",
            parent_ref, child_scope
        ));
    } else if parent_scope.starts_with("client:")
        && child_scope != parent_scope
        && child_scope != "private"
    {
        errors.push(format!(
            "type-property violation — cannot weaken scope from '{}' source '{}' to '{}' \
             (keep scope: {})",
            parent_scope, parent_ref, child_scope, parent_scope
        ));
    }
    errors
}

/// Validates structured references (`from`, `links`, `supersedes`), checks
/// monotonic `local`/`scope` type-property propagation over `from`, and warns
/// on unresolved body `[[wiki-links]]`.
pub fn check_graph_and_lineage(
    root: &Path,
    atom: &Value,
    body: &str,
    known: &HashMap<String, Value>,
) -> (Vec<String>, Vec<String>) {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let self_id = model::get_string(atom, "id");
    let self_rel = model::get_string(atom, "_rel");

    for field in ["from", "links", "supersedes"] {
        let refs = as_list(atom.get(field));
        for raw_ref in refs {
            let trimmed = raw_ref.trim();
            if trimmed.is_empty() || is_external_url(trimmed) {
                continue;
            }
            if trimmed.starts_with("raw/") {
                continue;
            }
            let key = normalize_ref_key(trimmed);
            let parent = known.get(trimmed).or_else(|| known.get(&key));
            let Some(parent) = parent else {
                errors.push(format!(
                    "broken reference in '{}': '{}' not found in memory/ or staging/",
                    field, trimmed
                ));
                continue;
            };
            if field == "from"
                && model::get_string(parent, "id") != self_id
                && model::get_string(parent, "_rel") != self_rel
            {
                errors.extend(check_scope_local_propagation(atom, parent, trimmed));
            }
        }
    }

    for wl in extract_wiki_links(body) {
        if is_external_url(&wl) {
            continue;
        }
        let key = normalize_ref_key(&wl);
        let found_atom = known.contains_key(&wl) || known.contains_key(&key);
        let found_raw = wl.starts_with("raw/") && root.join(&wl).exists();
        if !found_atom && !found_raw {
            warnings.push(format!(
                "unresolved [[{}]] wiki-link (no matching atom in memory/ or staging/)",
                wl
            ));
        }
    }

    (errors, warnings)
}

pub fn has_any_graph_link(atom: &Value, body: &str) -> bool {
    !as_list(atom.get("from")).is_empty()
        || !as_list(atom.get("links")).is_empty()
        || !as_list(atom.get("supersedes")).is_empty()
        || !extract_wiki_links(body).is_empty()
}

/// Canonical provenance key used for bipartite `kind = 'src'` graph edges and
/// sibling-atom discovery in `put`/`accept`.
pub fn normalize_src_key(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || is_external_url(trimmed) {
        return trimmed.to_string();
    }
    let stripped = trimmed.strip_prefix("./").unwrap_or(trimmed);
    stripped.trim_end_matches('/').to_string()
}

/// Finds existing atoms in `memory/` or `staging/` that share at least one
/// normalized `src` provenance entry with `src_list`, excluding `exclude_rel`.
pub fn find_src_siblings(root: &Path, src_list: &[String], exclude_rel: &str) -> Vec<String> {
    let want: std::collections::BTreeSet<String> = src_list
        .iter()
        .map(|s| normalize_src_key(s))
        .filter(|s| !s.is_empty())
        .collect();
    if want.is_empty() {
        return Vec::new();
    }
    let reg = model::load(root);
    let mut hits: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for dir_name in ["memory", "staging"] {
        let dir = root.join(dir_name);
        if !dir.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        collect_md(&dir, root, &mut files);
        for (rel, path) in files {
            if rel == exclude_rel {
                continue;
            }
            let Ok(text) = read_text(&path) else {
                continue;
            };
            let Ok((meta, body)) = parse(&text) else {
                continue;
            };
            let atom = model::expand(&rel, &meta, &reg, &body);
            let shared = as_list(atom.get("src"))
                .into_iter()
                .map(|s| normalize_src_key(&s))
                .any(|k| !k.is_empty() && want.contains(&k));
            if shared {
                let id = model::get_string(&atom, "id");
                if !id.is_empty() {
                    hits.insert(id);
                }
            }
        }
    }
    hits.into_iter().collect()
}
