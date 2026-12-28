//! Envelope model: type registry, domain cards, sparse expansion, validation.
//! The registry is the single source of defaults; files store only deviations;
//! `expand` rebuilds the dense atom.

use crate::frontmatter::{as_list, parse, yaml_str, ParseError};
use crate::util::{read_text, sha256_hex};
use regex::Regex;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const CLASSES: [&str; 6] = [
    "seed",
    "observed",
    "commitment",
    "value",
    "decision",
    "verified",
];
pub const VERDICTS: [&str; 5] = ["degraded", "fails", "partial", "unresolved", "works"];
pub const STABILITIES: [&str; 3] = ["env-bound", "invariant", "volatile"];
pub const DEPTHS: [&str; 4] = ["L1", "L2", "L3", "L4"];
pub const LIST_FIELDS: [&str; 8] = [
    "from",
    "src",
    "src_archive",
    "links",
    "aliases",
    "tags",
    "changes",
    "inherited",
];

pub fn own_record() -> &'static [&'static str] {
    &["observed", "commitment", "value", "decision"]
}

pub fn is_own_record(cls: &str) -> bool {
    own_record().contains(&cls)
}

pub fn id_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[a-z0-9][a-z0-9._-]*$").unwrap())
}
pub fn scope_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(work|private|client:[a-z0-9][a-z0-9_-]*)$").unwrap())
}
pub fn date_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\d{4}-\d{2}-\d{2}$").unwrap())
}
pub fn h1_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?m)^#\s+(.+)$").unwrap())
}
pub fn version_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(.*)-v(\d+)$").unwrap())
}
fn name_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[a-z0-9]+(-[a-z0-9]+)*$").unwrap())
}

/// Truthiness for JSON values.
pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().map(|f| f != 0.0).unwrap_or(false),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

pub fn get_str<'a>(atom: &'a Value, key: &str) -> Option<&'a str> {
    atom.get(key).and_then(Value::as_str)
}

pub fn get_string(atom: &Value, key: &str) -> String {
    atom.get(key).map(yaml_str).unwrap_or_default()
}

/// Render a JSON value for gate message parity.
pub fn json_str(v: &Value) -> String {
    match v {
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Null => "None".into(),
        Value::String(s) => s.clone(),
        other => yaml_str(other),
    }
}

#[derive(Default)]
pub struct Registry {
    pub types: Map<String, Value>,
    pub fragments: Vec<(String, Vec<String>)>,
    pub errors: Vec<String>,
    pub cards: Map<String, Value>,
    pub card_by_domain: Map<String, Value>,
    pub hash: String,
}

impl Registry {
    pub fn entry(&self, type_name: &str) -> Option<&Value> {
        self.types.get(type_name)
    }
}

fn find_core_registry(root: &Path) -> Option<PathBuf> {
    let vault = root.join("schemas").join("type-registry.json");
    if vault.exists() {
        return Some(vault);
    }
    // a vault may keep only pack fragments; the core registry ships with the tool
    let exe = std::env::current_exe().ok()?;
    // binary lives in <repo>/rust/target/debug|release/ → repo root three up (debug) or four (deps)
    for ancestor in exe.ancestors().skip(1) {
        let candidate = ancestor.join("schemas").join("type-registry.json");
        if candidate.exists() {
            return Some(candidate);
        }
    }
    None
}

fn collect_files(root: &Path, base: &Path, pattern: &str) -> Vec<PathBuf> {
    // recursive glob for **/card.md and **/*.json under base
    let _ = pattern;
    let mut out = Vec::new();
    walk_all(base, &mut |p| out.push(p.to_path_buf()));
    out.retain(|p| {
        p.is_file()
            && p.file_name()
                .map(|n| n.to_string_lossy().ends_with(".json"))
                .unwrap_or(false)
            || p.file_name().map(|n| n == "card.md").unwrap_or(false)
    });
    let _ = root;
    out.sort();
    out
}

/// Recursive, deterministic (sorted) walk over every file under `dir`.
pub fn walk_all(dir: &Path, out: &mut dyn FnMut(&Path)) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            walk_all(&path, out);
        } else {
            out(&path);
        }
    }
}

pub const EMBEDDED_TYPE_REGISTRY: &str = include_str!("../../schemas/type-registry.json");
pub const EMBEDDED_ENVELOPE_SCHEMA: &str = include_str!("../../schemas/envelope.schema.json");
pub const EMBEDDED_PLUGIN_SCHEMA: &str = include_str!("../../schemas/plugin.schema.json");

pub fn load(root: &Path) -> Registry {
    let mut reg = Registry::default();
    let parsed_core = if let Some(core) = find_core_registry(root) {
        read_text(&core)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| e.to_string()))
    } else {
        serde_json::from_str::<Value>(EMBEDDED_TYPE_REGISTRY).map_err(|e| e.to_string())
    };
    match parsed_core {
        Ok(data) => {
            if let Some(types) = data.get("types").and_then(Value::as_object) {
                for (k, v) in types {
                    reg.types.insert(k.clone(), v.clone());
                }
            }
        }
        Err(e) => reg
            .errors
            .push(format!("schemas/type-registry.json: {}", e)),
    }
    let entities = root.join("schemas").join("entities");
    if entities.is_dir() {
        for path in collect_files(root, &entities, "*.json") {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let data = match read_text(&path)
                .map_err(|e| e.to_string())
                .and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| e.to_string()))
            {
                Ok(d) => d,
                Err(e) => {
                    reg.errors.push(format!("{}: invalid JSON ({})", rel, e));
                    continue;
                }
            };
            let frag = match data.get("types").and_then(Value::as_object) {
                Some(f) if !f.is_empty() => f,
                _ => {
                    reg.errors.push(format!(
                        "{}: fragment must be {{\"types\": {{name: entry}}}}",
                        rel
                    ));
                    continue;
                }
            };
            let mut names: Vec<String> = Vec::new();
            for (name, entry) in frag {
                names.push(name.clone());
                if reg.types.contains_key(name) {
                    reg.errors.push(format!(
                        "{}: type '{}' collides with an existing type — a pack never redefines \
                         core or another pack's types",
                        rel, name
                    ));
                    continue;
                }
                if !entry.is_object()
                    || !entry.get("class").is_some()
                    || !entry.get("mutability").is_some()
                {
                    reg.errors
                        .push(format!("{}: type '{}' needs class + mutability", rel, name));
                    continue;
                }
                reg.types.insert(name.clone(), entry.clone());
            }
            names.sort();
            reg.fragments.push((rel, names));
        }
    }
    // registry hash: sha256 over the types map with sorted keys (self-consistent)
    let sorted: BTreeMap<&String, &Value> = reg.types.iter().collect();
    reg.hash = sha256_hex(
        serde_json::to_string(&sorted)
            .unwrap_or_default()
            .as_bytes(),
    );
    load_cards(root, &mut reg);
    reg
}

fn load_cards(root: &Path, reg: &mut Registry) {
    let plugins = root.join("plugins");
    if !plugins.is_dir() {
        return;
    }
    let mut cards: Vec<PathBuf> = Vec::new();
    walk_all(&plugins, &mut |p| {
        if p.file_name().map(|n| n == "card.md").unwrap_or(false) {
            cards.push(p.to_path_buf());
        }
    });
    cards.sort();
    for path in cards {
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let meta = match read_text(&path)
            .map_err(|e| e.to_string())
            .and_then(|t| parse(&t).map(|(m, _)| m).map_err(|e: ParseError| e.0))
        {
            Ok(m) => m,
            Err(e) => {
                reg.errors.push(format!("{}: {}", rel, e));
                continue;
            }
        };
        if get_str(&meta, "type") != Some("domain-card") {
            reg.errors
                .push(format!("{}: card.md must declare type: domain-card", rel));
            continue;
        }
        let name = match get_str(&meta, "name") {
            Some(n) if !n.is_empty() => n.to_string(),
            _ => {
                reg.errors.push(format!("{}: card without a name", rel));
                continue;
            }
        };
        if reg.cards.contains_key(&name) {
            reg.errors
                .push(format!("{}: duplicate domain card '{}'", rel, name));
            continue;
        }
        let mut card = meta.clone();
        if let Value::Object(o) = &mut card {
            o.insert("_path".into(), Value::String(rel.clone()));
        }
        let domains = {
            let list = as_list(card.get("domains"));
            if list.is_empty() {
                vec![name.clone()]
            } else {
                list
            }
        };
        for domain in &domains {
            if let Some(existing) = reg.card_by_domain.get(domain) {
                let owner = get_string(existing, "name");
                reg.errors.push(format!(
                    "{}: domain '{}' already claimed by card '{}'",
                    rel, domain, owner
                ));
                continue;
            }
            reg.card_by_domain.insert(domain.clone(), card.clone());
        }
        reg.cards.insert(name, card);
    }
}

pub fn card_problems(card: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    let name = get_string(card, "name");
    if name.is_empty() || !name_re().is_match(&name) {
        problems.push("card name must be lowercase-hyphenated".into());
    }
    if as_list(card.get("domains")).is_empty() {
        problems.push(
            "card requires 'domains: [..]' (explicit domain routing; the name alone is not a \
             domain)"
                .into(),
        );
    }
    let depth = get_string(card, "default_depth");
    if !DEPTHS.contains(&depth.as_str()) {
        problems.push("card default_depth must be L1-L4".into());
    }
    let stability = get_string(card, "stability_default");
    if !STABILITIES.contains(&stability.as_str()) {
        problems.push("card stability_default must be invariant/env-bound/volatile".into());
    }
    if let Some(rd) = card.get("recheck_days") {
        if !rd.is_null() && !rd.is_i64() && !rd.is_u64() {
            problems.push("card recheck_days must be an integer or null".into());
        }
    }
    if let Some(ai) = card.get("allow_invariant") {
        if !ai.is_boolean() && !ai.is_null() {
            problems.push("card allow_invariant must be a boolean".into());
        }
    }
    if let Some(er) = card.get("env_required") {
        if !er.is_null() {
            let ok = er
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .all(|item| item.as_str().map(|s| !s.trim().is_empty()).unwrap_or(false))
                })
                .unwrap_or(false);
            if !ok {
                problems.push("card env_required must be a list of non-empty key names".into());
            }
        }
    }
    if let Some(wf) = card.get("watch_for") {
        if !wf.is_null() {
            let ok = wf
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .all(|item| item.as_str().map(|s| !s.trim().is_empty()).unwrap_or(false))
                })
                .unwrap_or(false);
            if !ok {
                problems.push("card watch_for must be a list of non-empty terms".into());
            }
        }
    }
    if let Some(vf) = card.get("verifier") {
        if !vf.is_null() {
            let ok = vf
                .as_str()
                .map(|s| {
                    let name = s.trim();
                    !name.is_empty()
                        && !name.contains('/')
                        && !name.contains('\\')
                        && !name.chars().any(char::is_whitespace)
                })
                .unwrap_or(false);
            if !ok {
                problems.push(
                    "card verifier must be a single verifier-plugin name (no paths, no whitespace)"
                        .into(),
                );
            }
        }
    }
    if let Some(sources) = card.get("trusted_sources").and_then(Value::as_array) {
        for source in sources {
            let ok = source.is_object()
                && source.get("id").map(|v| !v.is_null()).unwrap_or(false)
                && source.get("rank").map(|v| !v.is_null()).unwrap_or(false);
            if !ok {
                problems.push("trusted_sources entries need {id, rank, url}".into());
                break;
            }
        }
    }
    problems
}

pub fn expand(rel: &str, meta: &Value, reg: &Registry, body: &str) -> Value {
    let mut stem = Path::new(rel)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| rel.to_string());
    if stem.ends_with(".md") {
        stem.truncate(stem.len() - 3);
    }
    let (doc_id, version) = match version_re().captures(&stem) {
        Some(c) => (
            c.get(1).unwrap().as_str().to_string(),
            c.get(2).unwrap().as_str().parse::<i64>().unwrap_or(1),
        ),
        None => (stem.clone(), 1),
    };
    let type_name = get_str(meta, "type").unwrap_or("seed").to_string();
    let entry = reg.types.get(&type_name).cloned().unwrap_or(Value::Null);
    let defaults = entry.get("defaults").cloned().unwrap_or(Value::Null);
    let domain = get_str(meta, "domain")
        .map(|s| s.to_string())
        .or_else(|| get_str(&defaults, "domain").map(|s| s.to_string()))
        .unwrap_or_else(|| "inbox".into());
    let card = reg.card_by_domain.get(&domain).cloned();
    let mut atom = meta.clone();
    if !atom.is_object() {
        atom = Value::Object(Map::new());
    }
    {
        let obj = atom.as_object_mut().unwrap();
        for field in LIST_FIELDS {
            if let Some(v) = obj.get(field) {
                let list = as_list(Some(v));
                obj.insert(
                    field.to_string(),
                    Value::Array(list.into_iter().map(Value::String).collect()),
                );
            }
        }
    }
    let h1_text = h1_re()
        .captures(body)
        .map(|c| c.get(1).unwrap().as_str().trim().to_string());
    let title_dups_h1 = match (get_str(meta, "title"), h1_text.as_deref()) {
        (Some(mt), Some(ht)) => mt.trim() == ht,
        _ => false,
    };
    let title = get_str(meta, "title")
        .map(|s| s.to_string())
        .or(h1_text)
        .unwrap_or_else(|| stem.clone());
    let mutability = get_str(&entry, "mutability").map(|s| s.to_string());
    let cls = get_str(meta, "cls")
        .map(|s| s.to_string())
        .or_else(|| get_str(&entry, "class").map(|s| s.to_string()));
    let status = get_str(meta, "status")
        .map(|s| s.to_string())
        .or_else(|| get_str(&defaults, "status").map(|s| s.to_string()));
    let stability = get_str(meta, "stability")
        .map(|s| s.to_string())
        .or_else(|| get_str(&defaults, "stability").map(|s| s.to_string()))
        .or_else(|| {
            card.as_ref()
                .and_then(|c| get_str(c, "stability_default"))
                .map(String::from)
        });
    let scope = get_str(meta, "scope").unwrap_or("work").to_string();
    let local = truthy(meta.get("local"));
    {
        let obj = atom.as_object_mut().unwrap();
        obj.insert("id".into(), Value::String(doc_id));
        obj.insert("version".into(), Value::Number(version.into()));
        obj.insert("type".into(), Value::String(type_name));
        obj.insert("domain".into(), Value::String(domain));
        obj.insert("title".into(), Value::String(title));
        obj.insert(
            "mutability".into(),
            mutability.map(Value::String).unwrap_or(Value::Null),
        );
        obj.insert("cls".into(), cls.map(Value::String).unwrap_or(Value::Null));
        obj.insert(
            "status".into(),
            status.map(Value::String).unwrap_or(Value::Null),
        );
        obj.insert(
            "stability".into(),
            stability.map(Value::String).unwrap_or(Value::Null),
        );
        obj.insert("scope".into(), Value::String(scope));
        obj.insert("local".into(), Value::Bool(local));
        obj.insert("_rel".into(), Value::String(rel.to_string()));
        obj.insert("_title_dups_h1".into(), Value::Bool(title_dups_h1));
        obj.insert(
            "_card".into(),
            card.as_ref()
                .and_then(|c| get_str(c, "name"))
                .map(|s| Value::String(s.to_string()))
                .unwrap_or(Value::Null),
        );
    }
    atom
}

pub fn compute_spawned(atoms: &mut [Value]) {
    // `spawned` is the computed inverse of `from` — never stored in files.
    let mut children: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for atom in atoms.iter() {
        let id = get_string(atom, "id");
        for parent in as_list(atom.get("from")) {
            children.entry(parent).or_default().push(id.clone());
        }
    }
    for atom in atoms.iter_mut() {
        let id = get_string(atom, "id");
        let mut kids = children.remove(&id).unwrap_or_default();
        kids.sort();
        kids.dedup();
        if let Value::Object(o) = atom {
            o.insert(
                "spawned".into(),
                Value::Array(kids.into_iter().map(Value::String).collect()),
            );
        }
    }
}

pub fn validate(atom: &Value, reg: &Registry) -> (Vec<String>, Vec<String>) {
    let mut errors: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let type_name = get_string(atom, "type");
    let entry = match reg.entry(&type_name) {
        Some(e) => e.clone(),
        None => {
            let mut known: Vec<String> = reg.types.keys().cloned().collect();
            known.sort();
            return (
                vec![format!(
                    "unknown type '{}' (registry: {})",
                    type_name,
                    if known.is_empty() {
                        "empty".into()
                    } else {
                        known.join(", ")
                    }
                )],
                warnings,
            );
        }
    };
    let id = get_string(atom, "id");
    if !id_re().is_match(&id) {
        errors.push(format!("bad id '{}' (filename stem, lowercase)", id));
    }
    if truthy(atom.get("_title_dups_h1")) {
        warnings.push(
            "frontmatter 'title' duplicates H1 — omit 'title' to keep envelopes sparse".into(),
        );
    }
    let is_atom = entry.get("atom").map(|v| truthy(Some(v))).unwrap_or(true);
    if is_atom {
        if let Some(required) = entry.get("required").and_then(Value::as_array) {
            for key in required {
                if let Some(k) = key.as_str() {
                    if !truthy(atom.get(k)) {
                        errors.push(format!("{} requires '{}'", type_name, k));
                    }
                }
            }
        }
        if let Some(depth) = atom.get("depth") {
            if !depth.is_null() {
                let d = yaml_str(depth);
                if !DEPTHS.contains(&d.as_str()) {
                    errors.push(format!(
                        "bad depth '{}' — L1..L4; L0 is a de-escalation, never declared",
                        d
                    ));
                }
            }
        }
        let verdict = atom.get("verdict").map(yaml_str).unwrap_or_default();
        let has_verdict = !atom.get("verdict").map(|v| v.is_null()).unwrap_or(true);
        if has_verdict && !VERDICTS.contains(&verdict.as_str()) {
            errors.push(format!(
                "bad verdict '{}' ({})",
                verdict,
                VERDICTS.join("/")
            ));
        }
        if matches!(verdict.as_str(), "works" | "fails" | "partial")
            && atom.get("conf").map(|c| c.is_null()).unwrap_or(true)
        {
            errors.push(format!("verdict '{}' requires 'conf'", verdict));
        }
        if let Some(conf) = atom.get("conf") {
            if !conf.is_null() {
                let ok = conf
                    .as_f64()
                    .map(|f| (0.0..=1.0).contains(&f))
                    .unwrap_or(false);
                if !ok {
                    errors.push("conf must be a number 0..1".into());
                }
            }
        }
        let stability = atom.get("stability").map(yaml_str).unwrap_or_default();
        let has_stability = !atom.get("stability").map(|v| v.is_null()).unwrap_or(true);
        if has_stability && !STABILITIES.contains(&stability.as_str()) {
            errors.push(format!("bad stability '{}'", stability));
        }
        if stability == "volatile" {
            let recheck = get_string(atom, "recheck");
            if !truthy(atom.get("recheck"))
                && !truthy(atom.get("due"))
                && get_string(atom, "mutability") != "current"
            {
                errors.push(
                    "volatile requires 'recheck' (YYYY-MM-DD); commitments expire by 'due' and \
                     current-state cards are audited by mtime"
                        .into(),
                );
            } else if truthy(atom.get("recheck")) && !date_re().is_match(&recheck) {
                errors.push(format!("bad recheck date '{}'", recheck));
            }
        }
        if stability == "env-bound" {
            let env_obj = atom.get("env").and_then(Value::as_object);
            let env_ok = env_obj.map(|o| !o.is_empty()).unwrap_or(false);
            if !env_ok {
                errors.push("env-bound requires 'env' (object of fingerprint keys)".into());
            } else if let Some(env_map) = env_obj {
                let domain = get_string(atom, "domain");
                if let Some(card) = reg.card_by_domain.get(&domain) {
                    for req_key in as_list(card.get("env_required")) {
                        let req_key = req_key.trim().to_string();
                        if req_key.is_empty() {
                            continue;
                        }
                        let present = env_map
                            .get(&req_key)
                            .map(|v| !v.is_null() && !yaml_str(v).trim().is_empty())
                            .unwrap_or(false);
                        if !present {
                            errors.push(format!(
                                "domain card '{}' requires env key '{}' for env-bound atoms",
                                get_string(card, "name"),
                                req_key
                            ));
                        }
                    }
                }
            }
        }
        if stability == "invariant" && get_string(atom, "cls") != "observed" {
            // an observation's invariance is grounded in its provenance; everything
            // else must say why it cannot rot
            if get_string(atom, "basis").trim().is_empty() {
                errors.push(
                    "invariant requires 'basis' — one line on why it cannot rot (observed atoms \
                     are grounded by 'src' instead)"
                        .into(),
                );
            }
            let domain = get_string(atom, "domain");
            if let Some(card) = reg.card_by_domain.get(&domain) {
                if card.get("allow_invariant") == Some(&Value::Bool(false)) {
                    errors.push(format!(
                        "domain card '{}' forbids stability: invariant for claims",
                        get_string(card, "name")
                    ));
                }
            }
        }
        let cls = atom.get("cls").map(yaml_str).unwrap_or_default();
        let has_cls = !atom.get("cls").map(|v| v.is_null()).unwrap_or(true);
        if has_cls && !CLASSES.contains(&cls.as_str()) {
            errors.push(format!("bad cls '{}' ({})", cls, CLASSES.join("/")));
        }
        if cls == "verified" && type_name != "protocol" {
            errors.push(
                "cls: verified is reserved for protocols — classes are never upgraded on the \
                 write path"
                    .into(),
            );
        }
        if truthy(atom.get("producer")) && cls == "verified" {
            errors.push(
                "plugin-produced atoms cannot be verified — intake and distillers stage \
                 seed/observed/commitment only"
                    .into(),
            );
        }
        let status = atom.get("status").map(yaml_str).unwrap_or_default();
        let status_enum: Vec<String> = entry
            .get("status_enum")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(yaml_str).collect())
            .unwrap_or_default();
        if !status_enum.is_empty()
            && !atom.get("status").map(|v| v.is_null()).unwrap_or(true)
            && !status_enum.contains(&status)
        {
            errors.push(format!(
                "status '{}' not in {}",
                status,
                yaml_str(entry.get("status_enum").unwrap_or(&Value::Null))
            ));
        }
        let version = atom.get("version").and_then(Value::as_i64).unwrap_or(1);
        if version > 1 && !truthy(atom.get("changes")) {
            errors.push("version > 1 requires non-empty 'changes' (the declared diff)".into());
        }
        if let Some(scope) = atom.get("scope") {
            let s = yaml_str(scope);
            if !scope.is_null() && !scope_re().is_match(&s) {
                errors.push(format!("bad scope '{}' (work | private | client:<id>)", s));
            }
        }
        if let Some(due) = atom.get("due") {
            if !due.is_null() {
                let d = yaml_str(due);
                if !date_re().is_match(&d) {
                    errors.push(format!("bad due date '{}'", d));
                }
            }
        }
        if !as_list(atom.get("from")).is_empty()
            && as_list(atom.get("inherited")).is_empty()
            && type_name == "protocol"
        {
            warnings.push(
                "protocol has 'from' lineage but no 'inherited' list — mark inherited evidence \
                 as unverified"
                    .into(),
            );
        }
        if let Some(params) = atom.get("parameters") {
            if !params.is_null() && !params.is_object() {
                errors.push("parameters must be an inline object {key: value}".into());
            }
        }
    }
    (errors, warnings)
}

pub fn l0_blockers(
    atom: &Value,
    params: &Map<String, Value>,
    env: &Map<String, Value>,
    today: &str,
) -> Vec<String> {
    // Why this atom cannot close L0. Empty list = eligible.
    //
    // Applicability contract: a protocol answers its own question, not its
    // neighbours. Every declared parameter must be supplied and equal.
    let mut blockers: Vec<String> = Vec::new();
    let cls = get_string(atom, "cls");
    if cls != "verified" {
        blockers.push(format!("class is '{}', not verified", cls));
    }
    if truthy(atom.get("shadowed")) {
        blockers.push("version is shadowed by a newer filing".into());
    }
    let status = get_string(atom, "status");
    if cls == "verified" && status == "open" {
        blockers.push("status is 'open' — unfinished protocol cannot close L0".into());
    }
    if matches!(
        status.as_str(),
        "superseded" | "cancelled" | "archived" | "discarded"
    ) {
        blockers.push(format!("status is '{}' — no longer valid", status));
    }
    let local = truthy(atom.get("local"));
    let session_local = matches!(params.get("__local"), Some(Value::Bool(true)));
    if local && !session_local {
        blockers.push("atom is local-only (run in a local session)".into());
    }
    let stability = get_string(atom, "stability");
    let recheck = get_string(atom, "recheck");
    if stability == "volatile"
        && !recheck.is_empty()
        && !today.is_empty()
        && recheck.as_str() < today
    {
        blockers.push(format!("expired on {}", recheck));
    }
    if stability == "env-bound" {
        // Same contract as declared `parameters`: every pinned env key must be
        // supplied AND equal. Omitting the environment (or a key) is not a
        // match — it is an unverified applicability claim, i.e. a hard blocker.
        let fingerprint = atom
            .get("env")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if fingerprint.is_empty() {
            blockers.push("env-bound atom declares no env fingerprint".into());
        } else {
            let mut drift: Vec<String> = Vec::new();
            for (key, fv) in &fingerprint {
                match env.get(key).filter(|ev| !ev.is_null()) {
                    None => blockers.push(format!("env '{}={}' not supplied", key, json_str(fv))),
                    Some(ev) => {
                        if json_str(ev) != json_str(fv) {
                            drift.push(key.clone());
                        }
                    }
                }
            }
            if !drift.is_empty() {
                blockers.push(format!("env drift: {}", drift.join(", ")));
            }
        }
    }
    if let Some(parameters) = atom.get("parameters").and_then(Value::as_object) {
        for (key, value) in parameters {
            match params.get(key) {
                None => blockers.push(format!(
                    "parameter '{}={}' not supplied",
                    key,
                    json_str(value)
                )),
                Some(supplied) => {
                    if json_str(supplied) != json_str(value) {
                        blockers.push(format!(
                            "parameter '{}' is '{}' in memory, '{}' in the question",
                            key,
                            json_str(value),
                            json_str(supplied)
                        ));
                    }
                }
            }
        }
    }
    if cls == "verified"
        && !matches!(
            get_str(atom, "verdict"),
            Some("works") | Some("fails") | Some("partial")
        )
    {
        blockers.push(format!(
            "verdict is '{}' — a protocol without a decisive verdict is not an answer",
            get_string(atom, "verdict")
        ));
    }
    blockers
}

/// Atoms that must wait in `staging/` for explicit human confirmation before
/// entering `memory/`: L0-closing verified protocols, personal decisions/values/
/// commitments, and private-scope records. External findings and logs (`seed`,
/// `event`, `micro`, `synthesis`, CRM cards in non-private scope) auto-accept.
pub fn needs_human_confirmation(atom: &Value) -> bool {
    let cls = get_string(atom, "cls");
    let ty = get_string(atom, "type");
    let scope = get_str(atom, "scope").unwrap_or("work");
    cls == "verified"
        || matches!(ty.as_str(), "decision" | "value" | "commitment")
        || scope == "private"
}

/// True if a backticked span names a concrete artifact: a path (contains /),
/// a file/domain token with a dot and no spaces, or this CLI invoked by name
/// (`sb hook … verify …`). Free prose in backticks ("`I checked it`") does not
/// count as evidence.
fn backticked_artifact(inner: &str) -> bool {
    let t = inner.trim();
    if t.is_empty() {
        return false;
    }
    t.contains('/') || (t.contains('.') && !t.contains(' ')) || t.starts_with("sb ")
}

/// True if a non-comment `## Evidence` block cites something checkable: a URL,
/// a wiki link, a vault path (`raw/…`, `memory/…`), a labelled reference
/// (`src:`, `command:`, `verifier:`, `receipt:`), or a backticked artifact.
/// Free self-asserted prose ("I checked it") does not count.
fn evidence_is_grounded(text: &str) -> bool {
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if t.contains("http://") || t.contains("https://") || t.contains("[[") {
            return true;
        }
        let low = t.to_ascii_lowercase();
        if low.contains("raw/")
            || low.contains("memory/")
            || low.contains("staging/")
            || low.contains("src:")
            || low.contains("source:")
            || low.contains("verifier:")
            || low.contains("receipt:")
            || low.contains("command:")
        {
            return true;
        }
        let mut rest = t;
        while let Some(s) = rest.find('`') {
            let after = &rest[s + 1..];
            match after.find('`') {
                Some(e) => {
                    if backticked_artifact(&after[..e]) {
                        return true;
                    }
                    rest = &after[e + 1..];
                }
                None => break,
            }
        }
    }
    false
}

/// True if the atom cites provenance in frontmatter `src` or has a grounded
/// (non-comment, citable) `## Evidence` / `## N. Evidence` block.
/// Plain self-asserted prose is not evidence.
pub fn has_evidence(atom: &Value, body: &str) -> bool {
    if !as_list(atom.get("src")).is_empty() {
        return true;
    }
    let mut in_evidence = false;
    let mut section_lines: Vec<&str> = Vec::new();
    for line in body.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("## ") {
            if in_evidence {
                break;
            }
            let heading = rest.trim().to_ascii_lowercase();
            let stripped = heading
                .trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ' ')
                .trim();
            if stripped == "evidence" || stripped.starts_with("evidence ") {
                in_evidence = true;
                continue;
            }
        } else if in_evidence {
            section_lines.push(trimmed);
        }
    }
    if !in_evidence {
        return false;
    }
    let joined = section_lines.join("\n");
    // Strip HTML comments (<!-- ... -->) before checking for real content.
    let mut cleaned = String::new();
    let mut rest = joined.as_str();
    while let Some(start) = rest.find("<!--") {
        cleaned.push_str(&rest[..start]);
        match rest[start + 4..].find("-->") {
            Some(end) => rest = &rest[start + 4 + end + 3..],
            None => {
                rest = "";
                break;
            }
        }
    }
    cleaned.push_str(rest);
    evidence_is_grounded(&cleaned)
}
