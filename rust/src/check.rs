//! `sb check` — the write-back gate over the whole vault.

use crate::frontmatter::{as_list, parse};
use crate::model;
use crate::store::open_index_readonly;
use crate::util::read_text;
use crate::util::sha256_file;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

pub const CHECK_DIRS: [&str; 3] = ["memory", "examples", "staging"];
pub const PLUGIN_TYPES: [&str; 8] = [
    "domain-card",
    "connector",
    "verifier",
    "distiller",
    "retention",
    "retriever",
    "intake",
    "surface",
];
pub const EXECUTING: [&str; 3] = ["connector", "verifier", "intake"];
pub const FAIL_CLOSED_REQUIRED: [&str; 3] = ["domain-card", "connector", "verifier"];
pub fn emits_allowed(kind: &str) -> Option<&'static [&'static str]> {
    match kind {
        "intake" => Some(&["seed", "observed", "commitment"]),
        "distiller" => Some(&["seed", "observed", "commitment", "synthesis"]),
        _ => None,
    }
}

const HOT_GLOBAL_LIMIT: usize = 2200;
const HOT_DOMAIN_LIMIT: usize = 1375;

#[derive(Default)]
struct GateState {
    errors: usize,
    warnings: usize,
    output: String,
    today: String,
}

impl GateState {
    fn line(&mut self, text: &str) {
        self.output.push_str(text);
        self.output.push('\n');
    }
    fn fail(&mut self, where_: &str, problems: &[String]) {
        self.errors += problems.len();
        self.line(&format!("FAIL {}: {}", where_, problems.join("; ")));
    }
    fn warn(&mut self, where_: &str, problems: &[String]) {
        self.warnings += problems.len();
        for problem in problems {
            self.line(&format!("WARN {}: {}", where_, problem));
        }
    }
}

fn semver_ok(version: &str) -> bool {
    let parts: Vec<&str> = version.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

fn parse_semver(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = version.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = match parts.next() {
        Some(p) => p.parse::<u64>().ok()?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

#[derive(Debug, PartialEq, Eq)]
pub enum CoreCompat {
    Ok,
    Warn(String),
    Error(String),
}

/// Compare a plugin's declared `core` semver range against `crate::VERSION`.
/// Per PLUGIN-SPEC §4: warn on minor/patch mismatch, refuse across a major
/// version boundary.
pub fn check_core_compat(range: &str) -> CoreCompat {
    let range = range.trim();
    if range.is_empty() {
        return CoreCompat::Ok;
    }
    let Some(core) = parse_semver(crate::VERSION) else {
        return CoreCompat::Ok;
    };
    let (lower_part, upper_part) = match range.split_once(" <") {
        Some((l, u)) => (l.trim(), Some(u.trim())),
        None => (range, None),
    };
    let (op, ver_str) = if let Some(rest) = lower_part.strip_prefix(">=") {
        (">=", rest.trim())
    } else if let Some(rest) = lower_part.strip_prefix('^') {
        ("^", rest.trim())
    } else if let Some(rest) = lower_part.strip_prefix('~') {
        ("~", rest.trim())
    } else {
        ("=", lower_part)
    };
    let Some(lower) = parse_semver(ver_str) else {
        return CoreCompat::Error(format!("bad core range '{}'", range));
    };
    let upper = match upper_part {
        Some(u) => match parse_semver(u) {
            Some(parsed) => Some(parsed),
            None => return CoreCompat::Error(format!("bad core range '{}'", range)),
        },
        None => match op {
            "^" => {
                if lower.0 > 0 {
                    Some((lower.0 + 1, 0, 0))
                } else if lower.1 > 0 {
                    Some((0, lower.1 + 1, 0))
                } else {
                    Some((0, 0, lower.2 + 1))
                }
            }
            "~" => Some((lower.0, lower.1 + 1, 0)),
            _ => None,
        },
    };
    let lower_ok = if op == "=" && upper.is_none() {
        if ver_str.matches('.').count() == 1 {
            core.0 == lower.0 && core.1 == lower.1
        } else {
            core == lower
        }
    } else {
        core >= lower
    };
    let upper_ok = upper.map(|u| core < u).unwrap_or(true);
    if lower_ok && upper_ok {
        return CoreCompat::Ok;
    }
    let major_mismatch = core.0 != lower.0
        || (upper
            .map(|u| u.1 == 0 && u.2 == 0 && core.0 >= u.0)
            .unwrap_or(false));
    let msg = format!(
        "core range '{}' does not match runtime sb {}",
        range,
        crate::VERSION
    );
    if major_mismatch {
        CoreCompat::Error(msg)
    } else {
        CoreCompat::Warn(msg)
    }
}

fn core_range_ok(core: &str) -> bool {
    // (>=|\^|~)?X.Y(.Z)?( <X.Y(.Z)?)?
    let re = Regex::new(r"^(>=|\^|~)?\d+\.\d+(\.\d+)?( <\d+\.\d+(\.\d+)?)?$").unwrap();
    re.is_match(core)
}

pub fn plugin_problems(manifest: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    for key in ["name", "type", "version", "description"] {
        if !model::truthy(manifest.get(key)) {
            problems.push(format!("missing '{}'", key));
        }
    }
    let type_name = model::get_string(manifest, "type");
    if !PLUGIN_TYPES.contains(&type_name.as_str()) {
        problems.push(format!("bad type '{}'", type_name));
    }
    let version = model::get_string(manifest, "version");
    if !semver_ok(&version) {
        problems.push("version must be semver".into());
    }
    let name = model::get_string(manifest, "name");
    if !name.is_empty()
        && !Regex::new(r"^[a-z0-9]+(-[a-z0-9]+)*$")
            .unwrap()
            .is_match(&name)
    {
        problems.push("name must be lowercase-hyphenated".into());
    }
    let core = model::get_string(manifest, "core");
    if !core.is_empty() && !core_range_ok(&core) {
        problems.push("bad core range".into());
    }
    let allowed_hooks: &[&str] = match type_name.as_str() {
        "domain-card" => &["question"],
        "connector" => &["gather"],
        "verifier" => &["verify"],
        "distiller" => &["distill"],
        "retention" => &["writeback"],
        "retriever" => &["retrieve"],
        "intake" => &["events"],
        _ => &[],
    };
    if let Some(hooks) = manifest.get("hooks").and_then(Value::as_array) {
        for hook in hooks {
            let hook = model::json_str(hook);
            if !allowed_hooks.contains(&hook.as_str()) {
                let list = if allowed_hooks.is_empty() {
                    "none".to_string()
                } else {
                    format!("[{:?}]", allowed_hooks).replace('"', "'")
                };
                problems.push(format!(
                    "hook '{}' not allowed for type '{}' (allowed: {})",
                    hook, type_name, list
                ));
            }
        }
    }
    let policy = model::get_string(manifest, "failure_policy");
    if !policy.is_empty() && policy != "fail-open" && policy != "fail-closed" {
        problems.push("bad failure_policy".into());
    }
    if FAIL_CLOSED_REQUIRED.contains(&type_name.as_str())
        && !policy.is_empty()
        && policy != "fail-closed"
    {
        problems.push(format!("{} must be fail-closed", type_name));
    }
    if type_name == "intake" && policy == "fail-closed" {
        problems.push("intake must be fail-open — a dead mailbox cannot stop memory".into());
    }
    if EXECUTING.contains(&type_name.as_str()) && manifest.get("executes").is_none() {
        problems.push(format!("{} must declare 'executes'", type_name));
    }
    if model::truthy(manifest.get("executes")) {
        let permissions = manifest.get("permissions").cloned().unwrap_or(Value::Null);
        if !permissions.is_object() {
            problems.push(
                "executing plugins must declare 'permissions' {network, shell, paths}".into(),
            );
        } else {
            for (key, _) in permissions.as_object().unwrap() {
                if !matches!(key.as_str(), "network" | "shell" | "paths") {
                    problems.push(format!("unknown permission '{}'", key));
                }
            }
            match permissions.get("network") {
                Some(Value::Bool(_)) | Some(Value::Array(_)) => {}
                Some(_) => {
                    problems.push("permissions.network must be bool or list of hosts".into())
                }
                None => {}
            }
            if let Some(shell) = permissions.get("shell") {
                if !shell.is_boolean() {
                    problems.push("permissions.shell must be boolean".into());
                }
            }
            if let Some(paths) = permissions.get("paths") {
                if !paths.is_array() {
                    problems.push("permissions.paths must be a list".into());
                }
            }
        }
        if !model::truthy(manifest.get("license")) {
            problems.push("executing plugins must declare 'license'".into());
        }
    }
    let kind = type_name.clone();
    if let Some(allowed) = emits_allowed(&kind) {
        match manifest.get("emits") {
            None | Some(Value::Null) => {
                problems.push(format!("{} must declare 'emits'", kind));
            }
            Some(emits) => {
                let bad: Vec<String> = as_list(Some(emits))
                    .into_iter()
                    .filter(|e| !allowed.contains(&e.as_str()))
                    .collect();
                if !bad.is_empty() {
                    let rendered: Vec<String> = bad.iter().map(|b| format!("'{}'", b)).collect();
                    problems.push(format!(
                        "emits [{}] not allowed — verified is never emitted by a plugin",
                        rendered.join(", ")
                    ));
                }
            }
        }
    } else if manifest.get("emits").map(|v| !v.is_null()).unwrap_or(false) {
        problems.push("only intake/distiller may declare 'emits'".into());
    }
    if type_name == "intake" {
        let extraction = model::get_string(manifest, "extraction");
        if !matches!(extraction.as_str(), "local" | "cloud" | "none") {
            problems.push("intake must declare extraction: local | cloud | none".into());
        } else if extraction == "cloud" {
            problems.push(
                "cloud extraction of intake content is refused by default — third-party PII \
                 leaves the machine; use local extraction"
                    .into(),
            );
        }
    }
    problems
}

fn plugin_manifests(root: &Path) -> Vec<(String, std::path::PathBuf)> {
    let mut out = Vec::new();
    let plugins = root.join("plugins");
    if plugins.is_dir() {
        model::walk_all(&plugins, &mut |p| {
            if p.file_name().map(|n| n == "plugin.json").unwrap_or(false) {
                out.push(p.to_path_buf());
            }
        });
    }
    out.sort();
    out.into_iter()
        .map(|p| {
            let rel = p
                .strip_prefix(root)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            (rel, p)
        })
        .collect()
}

fn check_plugins(root: &Path, state: &mut GateState) {
    for (rel, path) in plugin_manifests(root) {
        let text = read_text(&path).unwrap_or_default();
        let manifest: Value = match serde_json::from_str(&text) {
            Ok(m) => m,
            Err(e) => {
                state.fail(&rel, &[format!("invalid JSON ({})", e)]);
                continue;
            }
        };
        let mut problems = plugin_problems(&manifest);
        let core_range = model::get_string(&manifest, "core");
        if !core_range.is_empty() && core_range_ok(&core_range) {
            match check_core_compat(&core_range) {
                CoreCompat::Ok => {}
                CoreCompat::Warn(msg) => state.warn(&rel, &[msg]),
                CoreCompat::Error(msg) => problems.push(msg),
            }
        }
        if !problems.is_empty() {
            state.fail(&rel, &problems);
        } else {
            state.line(&format!(
                "ok   {} [{}] {} v{}",
                rel,
                model::get_string(&manifest, "type"),
                model::get_string(&manifest, "name"),
                model::get_string(&manifest, "version")
            ));
        }
    }
}

fn check_cards(reg: &model::Registry, state: &mut GateState) {
    let mut names: Vec<&String> = reg.cards.keys().collect();
    names.sort();
    for name in names {
        let card = &reg.cards[name];
        let problems = model::card_problems(card);
        let path = model::get_string(card, "_path");
        let where_ = if path.is_empty() { name.clone() } else { path };
        if !problems.is_empty() {
            state.fail(&where_, &problems);
        } else {
            let domains = json!(as_list(card.get("domains")));
            state.line(&format!(
                "ok   {} [domain-card] {} -> {}",
                where_, name, domains
            ));
        }
    }
}

fn check_hot(root: &Path, state: &mut GateState) {
    let mut candidates: Vec<(std::path::PathBuf, usize, String)> =
        vec![(root.join("HOT.md"), HOT_GLOBAL_LIMIT, "HOT.md".into())];
    let memory = root.join("memory");
    if memory.is_dir() {
        let mut domains: Vec<String> = std::fs::read_dir(&memory)
            .map(|rd| {
                rd.filter_map(Result::ok)
                    .filter(|e| e.path().is_dir())
                    .map(|e| e.file_name().to_string_lossy().to_string())
                    .collect()
            })
            .unwrap_or_default();
        domains.sort();
        for domain in domains {
            let path = memory.join(&domain).join("HOT.md");
            if path.is_file() {
                candidates.push((path, HOT_DOMAIN_LIMIT, format!("memory/{}/HOT.md", domain)));
            }
        }
    }
    for (path, limit, rel) in candidates {
        if !path.is_file() {
            continue;
        }
        let size = read_text(&path).unwrap_or_default().chars().count();
        if size > limit {
            state.fail(
                &rel,
                &[format!(
                    "Tier 0 hot profile is {} chars — hard cap is {}; overflow fails loudly, \
                 never silently truncated",
                    size, limit
                )],
            );
        } else {
            state.line(&format!(
                "ok   {} [hot-profile] {}/{} chars",
                rel, size, limit
            ));
        }
    }
}

fn atom_files(root: &Path) -> Vec<(String, std::path::PathBuf)> {
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                if name.starts_with('.')
                    || matches!(
                        name.as_str(),
                        ".git"
                            | ".sb"
                            | "templates"
                            | "schemas"
                            | "node_modules"
                            | "__pycache__"
                            | "docs"
                            | "tests"
                    )
                {
                    continue;
                }
                stack.push(path);
            } else if name.ends_with(".md") && name != "HOT.md" {
                files.push(path);
            }
        }
    }
    files.sort();
    files
        .into_iter()
        .map(|p| {
            let rel = p
                .strip_prefix(root)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            (rel, p)
        })
        .filter(|(rel, _)| CHECK_DIRS.contains(&rel.split('/').next().unwrap_or("")))
        .collect()
}

fn check_atoms(root: &Path, reg: &model::Registry, state: &mut GateState) -> Vec<Value> {
    let mut seen: HashMap<(String, i64), String> = HashMap::new();
    let mut atoms: Vec<Value> = Vec::new();
    for (rel, path) in atom_files(root) {
        let text = read_text(&path).unwrap_or_default();
        let (meta, body) = match parse(&text) {
            Ok(pair) => pair,
            Err(e) => {
                state.fail(&rel, &[e.0]);
                continue;
            }
        };
        let mut atom = model::expand(&rel, &meta, reg, &body);
        let entry = reg
            .entry(model::get_str(&atom, "type").unwrap_or("seed"))
            .cloned();
        let indexable = entry
            .as_ref()
            .map(|e| {
                e.get("atom")
                    .map(|v| model::truthy(Some(v)))
                    .unwrap_or(true)
            })
            .unwrap_or(true);
        if let Value::Object(o) = &mut atom {
            o.insert("_indexable".into(), Value::Bool(indexable));
        }
        atoms.push(atom.clone());
        if rel.starts_with("staging/") {
            state.line(&format!(
                "note {}: staged atom — not indexed until accepted",
                rel
            ));
        }
        let (errors, warnings) = model::validate(&atom, reg);
        if !errors.is_empty() {
            state.fail(&rel, &errors);
        } else {
            state.line(&format!(
                "ok   {} [{}/{}] {} v{}",
                rel,
                model::get_string(&atom, "type"),
                model::get_string(&atom, "cls"),
                model::get_string(&atom, "id"),
                atom.get("version").and_then(Value::as_i64).unwrap_or(1)
            ));
        }
        if !warnings.is_empty() {
            state.warn(&rel, &warnings);
        }
        let key = (
            model::get_string(&atom, "id"),
            atom.get("version").and_then(Value::as_i64).unwrap_or(1),
        );
        if let Some(other) = seen.get(&key) {
            state.fail(
                &rel,
                &[format!(
                    "concurrent version conflict — {} v{} already filed as {}; file the next free \
                 version and declare the sibling in changes[]",
                    key.0, key.1, other
                )],
            );
        } else {
            seen.insert(key, rel.clone());
        }
        let recheck = model::get_string(&atom, "recheck");
        if model::get_string(&atom, "stability") == "volatile"
            && !recheck.is_empty()
            && recheck < state.today
            && !rel.starts_with("staging/")
        {
            state.warn(
                &rel,
                &[format!(
                    "volatile fact expired on {} — re-check due",
                    recheck
                )],
            );
        }
    }
    atoms
}

fn check_stale_index(root: &Path, state: &mut GateState, atoms: &[Value]) {
    let index_path = root.join(".sb").join("index.db");
    if !index_path.exists() {
        state.line("note: no index — run `sb index .` for drift alarms");
        return;
    }
    let conn = match open_index_readonly(root) {
        Ok(c) => c,
        Err(e) => {
            state.line(&format!("note: {}", e));
            return;
        }
    };
    let mut indexed: HashMap<String, String> = HashMap::new();
    {
        let mut stmt = conn.prepare("SELECT path, hash FROM documents").unwrap();
        for row in stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .unwrap()
            .filter_map(Result::ok)
        {
            indexed.insert(row.0, row.1);
        }
    }
    if indexed.is_empty() {
        state.line("note: index is empty — run `sb index .`");
        return;
    }
    for atom in atoms {
        let rel = model::get_string(atom, "_rel");
        if !rel.starts_with("memory/")
            || !atom
                .get("_indexable")
                .map(|v| model::truthy(Some(v)))
                .unwrap_or(true)
        {
            continue; // projections (atom: false) are never indexed — never stale
        }
        let Ok(hash) = sha256_file(&root.join(&rel)) else {
            continue;
        };
        if indexed.get(&rel).map(String::as_str) != Some(hash.as_str()) {
            state.fail(
                &rel,
                &["stale index — file changed after indexing; run `sb index .`".into()],
            );
        }
    }
}

fn check_identities(atoms: &[Value], state: &mut GateState) {
    // Alias collision is a review flag — merge is never automatic (§6.7).
    let mut seen: HashMap<(String, String), (String, String)> = HashMap::new();
    let mut warned: HashSet<(String, (String, String))> = HashSet::new();
    for atom in atoms {
        let rel = model::get_string(atom, "_rel");
        let type_name = model::get_string(atom, "type");
        if !matches!(type_name.as_str(), "contact" | "company") || rel.starts_with("staging/") {
            continue;
        }
        let mut keys: BTreeSet<String> = BTreeSet::new();
        let name = model::get_string(atom, "name");
        if !name.is_empty() {
            keys.insert(name.trim().to_lowercase());
        }
        for alias in atom
            .get("aliases")
            .map(|v| as_list(Some(v)))
            .unwrap_or_default()
        {
            let k = alias.trim().to_lowercase();
            if !k.is_empty() {
                keys.insert(k);
            }
        }
        let domain = model::get_string(atom, "domain");
        let id = model::get_string(atom, "id");
        for key in keys {
            if let Some(other) = seen.get(&(domain.clone(), key.clone())) {
                if other.0 != id {
                    let mut pair = [other.0.clone(), id.clone()];
                    pair.sort();
                    let pair = (pair[0].clone(), pair[1].clone());
                    if warned.insert((key.clone(), pair.clone())) {
                        state.warn(
                            &rel,
                            &[format!(
                            "alias '{}' shared with {} — possible_duplicate (review flag, never \
                             an automatic merge)",
                            key, other.1
                        )],
                        );
                    }
                }
            } else {
                seen.insert((domain.clone(), key), (id.clone(), rel.clone()));
            }
        }
    }
}

fn check_domains(atoms: &[Value], reg: &model::Registry, state: &mut GateState) {
    let mut warned: HashSet<String> = HashSet::new();
    for atom in atoms {
        let rel = model::get_string(atom, "_rel");
        let domain = model::get_string(atom, "domain");
        if model::get_string(atom, "type") != "protocol"
            || rel.starts_with("staging/")
            || warned.contains(&domain)
        {
            continue;
        }
        if !reg.card_by_domain.contains_key(&domain) {
            warned.insert(domain.clone());
            state.warn(
                &rel,
                &[format!(
                    "domain '{}' has no domain card — the loop has no evidence contract for it",
                    domain
                )],
            );
        }
    }
}

fn check_lineage_properties(atoms: &[Value], state: &mut GateState) {
    let mut by_key: HashMap<String, &Value> = HashMap::new();
    for atom in atoms {
        let rel = model::get_string(atom, "_rel");
        if rel.starts_with("staging/") {
            continue;
        }
        let id = model::get_string(atom, "id");
        if !id.is_empty() {
            by_key.insert(id, atom);
        }
        by_key.insert(rel.trim_end_matches(".md").to_string(), atom);
        by_key.insert(rel, atom);
    }
    for atom in atoms {
        let rel = model::get_string(atom, "_rel");
        let self_id = model::get_string(atom, "id");
        let mut errs = Vec::new();
        for parent_ref in as_list(atom.get("from")) {
            let key = parent_ref.trim().trim_end_matches(".md");
            let Some(parent) = by_key.get(parent_ref.trim()).or_else(|| by_key.get(key)) else {
                continue;
            };
            if model::get_string(parent, "id") == self_id {
                continue;
            }
            errs.extend(crate::verify::check_scope_local_propagation(
                atom,
                parent,
                parent_ref.trim(),
            ));
        }
        if !errs.is_empty() {
            state.fail(&rel, &errs);
        }
    }
}

fn check_duplicate_stems(atoms: &[Value], state: &mut GateState) {
    let mut by_stem: HashMap<String, String> = HashMap::new();
    let mut by_id_ver: HashMap<(String, i64), String> = HashMap::new();
    let mut warned: HashSet<(String, String)> = HashSet::new();
    for atom in atoms {
        let rel = model::get_string(atom, "_rel");
        if !rel.starts_with("memory/") && !rel.starts_with("staging/") {
            continue;
        }
        let stem = Path::new(&rel)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        if !stem.is_empty() {
            if let Some(prev) = by_stem.get(&stem) {
                if prev != &rel {
                    let mut pair = [prev.clone(), rel.clone()];
                    pair.sort();
                    if warned.insert((pair[0].clone(), pair[1].clone())) {
                        state.warn(
                            &rel,
                            &[format!(
                                "duplicate filename stem '{}' also exists at {} (possible split record)",
                                stem, prev
                            )],
                        );
                    }
                }
            } else {
                by_stem.insert(stem, rel.clone());
            }
        }
        let id = model::get_string(atom, "id");
        let ver = atom.get("version").and_then(Value::as_i64).unwrap_or(1);
        if !id.is_empty() {
            if let Some(prev) = by_id_ver.get(&(id.clone(), ver)) {
                if prev != &rel {
                    let mut pair = [prev.clone(), rel.clone()];
                    pair.sort();
                    if warned.insert((pair[0].clone(), pair[1].clone())) {
                        state.warn(
                            &rel,
                            &[format!(
                                "duplicate id/version '{} v{}' also exists at {}",
                                id, ver, prev
                            )],
                        );
                    }
                }
            } else {
                by_id_ver.insert((id, ver), rel.clone());
            }
        }
    }
}

/// Returns (output, exit_code).
pub fn cmd_check(root: &Path) -> (String, i32) {
    let mut state = GateState {
        today: crate::util::today_iso(),
        ..Default::default()
    };
    let cfg = crate::config::load(root);
    for error in &cfg.errors {
        state.fail("config", std::slice::from_ref(error));
    }
    for warning in &cfg.warnings {
        state.warn("config", std::slice::from_ref(warning));
    }
    let reg = model::load(root);
    for error in &reg.errors {
        state.fail("registry", std::slice::from_ref(error));
    }
    check_plugins(root, &mut state);
    check_cards(&reg, &mut state);
    check_hot(root, &mut state);
    let atoms = check_atoms(root, &reg, &mut state);
    check_stale_index(root, &mut state, &atoms);
    check_identities(&atoms, &mut state);
    check_duplicate_stems(&atoms, &mut state);
    check_domains(&atoms, &reg, &mut state);
    check_lineage_properties(&atoms, &mut state);
    state.line(&format!(
        "\ncheck done: {} error(s), {} warning(s)",
        state.errors, state.warnings
    ));
    let code = if state.errors > 0 { 1 } else { 0 };
    (state.output, code)
}
