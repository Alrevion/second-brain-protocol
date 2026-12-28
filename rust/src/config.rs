//! Vault configuration loader (`sb.yaml` + `.sb/config.yaml`).
//!
//! Precedence (PLUGIN-SPEC §6):
//! core defaults <- `sb.yaml` (versioned, optional)
//!               <- `.sb/config.yaml` (machine-local, gitignored, optional)
//!               <- environment variables / explicit CLI flags.
//!
//! Uses the same strict YAML subset parser as frontmatter so malformed
//! config files are reported loudly rather than silently dropped.

use crate::frontmatter::parse;
use crate::model;
use crate::util::read_text;
use serde_json::Value;
use std::path::Path;

const VALID_DEPTHS: [&str; 4] = ["L1", "L2", "L3", "L4"];

#[derive(Debug, Clone)]
pub struct RegistrySource {
    pub name: String,
    pub url: String,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub scope: String,
    pub stale_days: i64,
    pub hook_timeout_secs: u64,
    pub search_limit: usize,
    pub default_depth_ask: String,
    pub default_depth_promote: String,
    pub embed_url: Option<String>,
    pub embed_model: Option<String>,
    pub allow_cloud_embed: bool,
    pub mcp_allow_confirm: bool,
    pub auto_update: String,
    pub registries: Vec<RegistrySource>,
    pub registries_replace: bool,
    pub loaded_files: Vec<String>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            scope: "work".into(),
            stale_days: 90,
            hook_timeout_secs: 120,
            search_limit: 5,
            default_depth_ask: "L1".into(),
            default_depth_promote: "L2".into(),
            embed_url: None,
            embed_model: None,
            allow_cloud_embed: true,
            // Fail-safe default: an MCP agent must never be able to self-confirm
            // verified/personal atoms unless the vault owner explicitly opts in.
            mcp_allow_confirm: false,
            auto_update: "auto".into(),
            registries: Vec::new(),
            registries_replace: false,
            loaded_files: Vec::new(),
            errors: Vec::new(),
            warnings: Vec::new(),
        }
    }
}

fn parse_yaml_doc(raw: &str) -> Result<Value, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(Value::Object(Default::default()));
    }
    let wrapped = if trimmed.starts_with("---") {
        raw.to_string()
    } else {
        format!("---\n{}\n---\n", raw)
    };
    parse(&wrapped).map(|(meta, _)| meta).map_err(|e| e.0)
}

fn valid_scope(value: &str) -> bool {
    matches!(value, "work" | "private" | "all") || value.starts_with("client:")
}

fn apply_layer(cfg: &mut Config, rel: &str, value: &Value) {
    let Some(map) = value.as_object() else {
        cfg.errors
            .push(format!("{}: top-level config must be a mapping", rel));
        return;
    };
    for (key, val) in map {
        match key.as_str() {
            "scope" => {
                let s = model::json_str(val);
                if !valid_scope(&s) {
                    cfg.errors.push(format!(
                        "{}: bad scope '{}' (work | private | client:<id> | all)",
                        rel, s
                    ));
                } else {
                    cfg.scope = s;
                }
            }
            "stale_days" => match val.as_i64() {
                Some(n) if n > 0 => cfg.stale_days = n,
                _ => cfg
                    .errors
                    .push(format!("{}: stale_days must be a positive integer", rel)),
            },
            "hook_timeout_secs" => match val.as_u64() {
                Some(n) if n > 0 => cfg.hook_timeout_secs = n,
                _ => cfg.errors.push(format!(
                    "{}: hook_timeout_secs must be a positive integer",
                    rel
                )),
            },
            "search_limit" => match val.as_u64() {
                Some(n) if n > 0 => cfg.search_limit = n as usize,
                _ => cfg
                    .errors
                    .push(format!("{}: search_limit must be a positive integer", rel)),
            },
            "default_depth" => {
                let s = model::json_str(val);
                if !VALID_DEPTHS.contains(&s.as_str()) {
                    cfg.errors.push(format!(
                        "{}: bad default_depth '{}' (L1 | L2 | L3 | L4)",
                        rel, s
                    ));
                } else {
                    cfg.default_depth_ask = s.clone();
                    cfg.default_depth_promote = s;
                }
            }
            "default_depth_ask" => {
                let s = model::json_str(val);
                if !VALID_DEPTHS.contains(&s.as_str()) {
                    cfg.errors.push(format!(
                        "{}: bad default_depth_ask '{}' (L1 | L2 | L3 | L4)",
                        rel, s
                    ));
                } else {
                    cfg.default_depth_ask = s;
                }
            }
            "default_depth_promote" => {
                let s = model::json_str(val);
                if !VALID_DEPTHS.contains(&s.as_str()) {
                    cfg.errors.push(format!(
                        "{}: bad default_depth_promote '{}' (L1 | L2 | L3 | L4)",
                        rel, s
                    ));
                } else {
                    cfg.default_depth_promote = s;
                }
            }
            "embed_url" => {
                let s = model::json_str(val);
                if s.is_empty() || val.is_null() {
                    cfg.embed_url = None;
                } else if s.starts_with("http://") || s.starts_with("https://") {
                    cfg.embed_url = Some(s);
                } else {
                    cfg.errors.push(format!(
                        "{}: embed_url must start with http:// or https://",
                        rel
                    ));
                }
            }
            "embed_model" => {
                let s = model::json_str(val);
                cfg.embed_model = if s.is_empty() || val.is_null() {
                    None
                } else {
                    Some(s)
                };
            }
            "allow_cloud_embed" => match val.as_bool() {
                Some(b) => cfg.allow_cloud_embed = b,
                None => cfg
                    .errors
                    .push(format!("{}: allow_cloud_embed must be a boolean", rel)),
            },
            "mcp_allow_confirm" => match val.as_bool() {
                Some(b) => cfg.mcp_allow_confirm = b,
                None => cfg
                    .errors
                    .push(format!("{}: mcp_allow_confirm must be a boolean", rel)),
            },
            "auto_update" => {
                let s = model::json_str(val).to_ascii_lowercase();
                if matches!(s.as_str(), "auto" | "notify" | "off") {
                    cfg.auto_update = s;
                } else {
                    cfg.errors.push(format!(
                        "{}: bad auto_update '{}' (auto | notify | off)",
                        rel, s
                    ));
                }
            }
            "registries_replace" => match val.as_bool() {
                Some(b) => cfg.registries_replace = b,
                None => cfg
                    .errors
                    .push(format!("{}: registries_replace must be a boolean", rel)),
            },
            "registries" => match val.as_array() {
                Some(items) => {
                    let allow_local = std::env::var("SB_ALLOW_LOCAL_HTTP")
                        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                        .unwrap_or(false);
                    let mut parsed = Vec::new();
                    for (idx, item) in items.iter().enumerate() {
                        let (name, url) = match item {
                            Value::String(u) => (format!("reg-{}", idx + 1), u.trim().to_string()),
                            Value::Object(m) => (
                                m.get("name")
                                    .map(model::json_str)
                                    .unwrap_or_else(|| format!("reg-{}", idx + 1))
                                    .trim()
                                    .to_ascii_lowercase(),
                                m.get("url")
                                    .map(model::json_str)
                                    .unwrap_or_default()
                                    .trim()
                                    .to_string(),
                            ),
                            _ => {
                                cfg.errors.push(format!(
                                    "{}: registries[{}] must be an https URL string or {{name, url}} map",
                                    rel, idx
                                ));
                                continue;
                            }
                        };
                        let name_ok = !name.is_empty()
                            && name
                                .chars()
                                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
                        let url_ok = url.starts_with("https://")
                            || (allow_local
                                && (url.starts_with("http://127.0.0.1")
                                    || url.starts_with("http://localhost")));
                        if !name_ok {
                            cfg.errors.push(format!(
                                "{}: bad registry name '{}' (lowercase alphanumeric + hyphens)",
                                rel, name
                            ));
                            continue;
                        }
                        if !url_ok {
                            cfg.errors.push(format!(
                                "{}: registry '{}' URL must start with https://",
                                rel, name
                            ));
                            continue;
                        }
                        parsed.push(RegistrySource { name, url });
                    }
                    cfg.registries = parsed;
                }
                None => cfg
                    .errors
                    .push(format!("{}: registries must be a list", rel)),
            },
            other => {
                cfg.warnings
                    .push(format!("{}: unknown config key '{}' (ignored)", rel, other));
            }
        }
    }
}

/// Load vault config with precedence: defaults <- sb.yaml <- .sb/config.yaml.
pub fn load(root: &Path) -> Config {
    let mut cfg = Config::default();
    for rel in ["sb.yaml", ".sb/config.yaml"] {
        let path = root.join(rel);
        if !path.is_file() {
            continue;
        }
        let raw = match read_text(&path) {
            Ok(text) => text,
            Err(e) => {
                cfg.errors.push(format!("{}: cannot read ({})", rel, e));
                continue;
            }
        };
        match parse_yaml_doc(&raw) {
            Ok(value) => {
                cfg.loaded_files.push(rel.to_string());
                apply_layer(&mut cfg, rel, &value);
            }
            Err(e) => cfg.errors.push(format!("{}: {}", rel, e)),
        }
    }
    cfg
}
