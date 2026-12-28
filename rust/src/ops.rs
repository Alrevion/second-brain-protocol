//! Vault operations shared by the CLI and the MCP server.

use crate::frontmatter::parse;
use crate::model;
use crate::util::{add_days_iso, read_text, sha256_hex, slug, today_iso};
use rusqlite::Connection;
use serde_json::{Map, Value};
use std::path::Path;

const PUT_ALLOWED_KEYS: [&str; 35] = [
    "id",
    "version",
    "body",
    "stage_only",
    "verify_urls",
    "type",
    "domain",
    "status",
    "depth",
    "verdict",
    "conf",
    "cls",
    "stability",
    "env",
    "recheck",
    "due",
    "scope",
    "local",
    "from",
    "inherited",
    "changes",
    "src",
    "src_archive",
    "links",
    "aliases",
    "tags",
    "parameters",
    "method",
    "transfer",
    "basis",
    "supersedes",
    "producer",
    "date",
    "title",
    "name",
];

const PUT_FRONTMATTER_ORDER: [&str; 30] = [
    "type",
    "domain",
    "date",
    "status",
    "depth",
    "verdict",
    "conf",
    "cls",
    "stability",
    "env",
    "recheck",
    "due",
    "scope",
    "local",
    "from",
    "inherited",
    "changes",
    "src",
    "src_archive",
    "links",
    "aliases",
    "tags",
    "parameters",
    "method",
    "transfer",
    "basis",
    "supersedes",
    "producer",
    "title",
    "name",
];

fn valid_domain(domain: &str) -> bool {
    !domain.is_empty()
        && domain != "."
        && domain != ".."
        && !domain.contains('/')
        && !domain.contains('\\')
        && !domain.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn yaml_quote_str(s: &str) -> Result<String, String> {
    if s.contains('\n') || s.contains('\r') || s.contains('\0') {
        return Err("frontmatter string values cannot contain newlines or NUL bytes".into());
    }
    let low = s.to_ascii_lowercase();
    let needs_quote = s.is_empty()
        || s.trim() != s
        || matches!(low.as_str(), "null" | "~" | "true" | "false")
        || s.parse::<f64>().is_ok()
        || s.chars().any(|c| {
            matches!(
                c,
                ':' | '#'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | ','
                    | '\''
                    | '"'
                    | '&'
                    | '*'
                    | '!'
                    | '|'
                    | '>'
                    | '%'
                    | '@'
                    | '`'
            )
        });
    if !needs_quote {
        return Ok(s.to_string());
    }
    if !s.contains('"') {
        return Ok(format!("\"{}\"", s));
    }
    if !s.contains('\'') {
        return Ok(format!("'{}'", s));
    }
    Err(format!(
        "frontmatter string cannot contain both single and double quotes: {}",
        s
    ))
}

fn render_yaml_scalar(v: &Value) -> Result<String, String> {
    match v {
        Value::Null => Ok("null".into()),
        Value::Bool(b) => Ok(if *b { "true" } else { "false" }.into()),
        Value::Number(n) => Ok(n.to_string()),
        Value::String(s) => yaml_quote_str(s),
        _ => Err("nested arrays/objects are not supported in scalar position".into()),
    }
}

fn render_yaml_value(v: &Value) -> Result<String, String> {
    match v {
        Value::Array(items) => {
            let mut rendered = Vec::with_capacity(items.len());
            for item in items {
                rendered.push(render_yaml_scalar(item)?);
            }
            Ok(format!("[{}]", rendered.join(", ")))
        }
        Value::Object(map) => {
            let mut rendered = Vec::with_capacity(map.len());
            for (k, val) in map {
                if k.trim().is_empty()
                    || k.contains(':')
                    || k.contains(',')
                    || k.contains('}')
                    || k.contains('{')
                    || k.contains('\n')
                    || k.contains('\r')
                {
                    return Err(format!("invalid inline object key '{}'", k));
                }
                rendered.push(format!("{}: {}", k, render_yaml_scalar(val)?));
            }
            Ok(format!("{{{}}}", rendered.join(", ")))
        }
        _ => render_yaml_scalar(v),
    }
}

fn check_cross_tree_collision(
    root: &Path,
    new_stem: &str,
    new_id: &str,
    new_ver: i64,
    exclude_rel: Option<&str>,
) -> Result<(), String> {
    let reg = model::load(root);
    for dir_name in ["memory", "staging"] {
        let base = root.join(dir_name);
        if !base.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        model::walk_all(&base, &mut |p| {
            if p.extension().map(|e| e == "md").unwrap_or(false) {
                files.push(p.to_path_buf());
            }
        });
        for path in files {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            if Some(rel.as_str()) == exclude_rel {
                continue;
            }
            if rel.split('/').any(|part| part.starts_with('.')) {
                continue;
            }
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            if !new_stem.is_empty() && stem == new_stem {
                return Err(format!(
                    "refused: duplicate filename stem '{}' already exists at {}",
                    new_stem, rel
                ));
            }
            let Ok(text) = read_text(&path) else {
                continue;
            };
            let Ok((meta, body)) = parse(&text) else {
                continue;
            };
            let existing = model::expand(&rel, &meta, &reg, &body);
            if !new_id.is_empty()
                && model::get_string(&existing, "id") == new_id
                && existing.get("version").and_then(Value::as_i64).unwrap_or(1) == new_ver
            {
                return Err(format!(
                    "refused: concurrent version conflict — {} v{} already exists at {}",
                    new_id, new_ver, rel
                ));
            }
        }
    }
    Ok(())
}

fn isolated_graph_hint(root: &Path, atom: &Value, exclude_rel: &str) -> String {
    let src_list = crate::frontmatter::as_list(atom.get("src"));
    let siblings = crate::verify::find_src_siblings(root, &src_list, exclude_rel);
    if siblings.is_empty() {
        return "\nHINT: isolated in graph — consider linking related atoms via from/links/[[wiki-links]]"
            .into();
    }
    let shown: Vec<&str> = siblings.iter().take(5).map(String::as_str).collect();
    let extra = if siblings.len() > 5 {
        format!(" (+{} more)", siblings.len() - 5)
    } else {
        String::new()
    };
    format!(
        "\nHINT: isolated in graph — shares src with: {}{} (link via from/links/[[wiki-links]])",
        shown.join(", "),
        extra
    )
}

fn transfer_hints(atom: &Value, body: &str, reg: &model::Registry) -> Vec<String> {
    let self_domain = model::get_string(atom, "domain");
    let tags = crate::frontmatter::as_list(atom.get("tags")).join(" ");
    let title = model::get_string(atom, "title");
    let haystack = format!("{} {} {}", title, tags, body).to_lowercase();
    let mut seen_cards = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    let mut domains: Vec<&String> = reg.card_by_domain.keys().collect();
    domains.sort();
    for dom in domains {
        if dom == &self_domain {
            continue;
        }
        let card = &reg.card_by_domain[dom];
        let card_name = model::get_string(card, "name");
        if !seen_cards.insert(card_name.clone()) {
            continue;
        }
        let matched: Vec<String> = crate::frontmatter::as_list(card.get("watch_for"))
            .into_iter()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty() && haystack.contains(&t.to_lowercase()))
            .collect();
        if !matched.is_empty() {
            out.push(format!(
                "may also apply to domain '{}' (matched watch_for: {})",
                dom,
                matched.join(", ")
            ));
        }
    }
    out
}

fn type_prefix(ty: &str) -> &str {
    match ty {
        "protocol" => "exp",
        "micro" => "note",
        "event" => "evt",
        "commitment" => "cmt",
        "decision" => "dec",
        "value" => "val",
        "synthesis" => "syn",
        "contact" => "cnt",
        "company" => "org",
        "deal" => "deal",
        _ => "seed",
    }
}

/// True if `.sb/state.db` holds a passing (`exit_code = 0`) verification
/// receipt for this exact content hash, issued by a verifier plugin that still
/// exists and declares `executes: true`. When `required` names a verifier (the
/// domain card's `verifier:` pin), only receipts from that exact plugin count —
/// a lightweight verifier from another domain cannot launder an atom through
/// the accept gate.
pub fn has_passing_receipt(root: &Path, content_hash: &str, required: Option<&str>) -> bool {
    let state = crate::store::open_state(root);
    let Ok(mut stmt) = state.prepare(
        "SELECT verifier FROM verify_receipts WHERE content_hash=?1 AND exit_code=0 \
         ORDER BY id DESC",
    ) else {
        return false;
    };
    let names: Vec<String> = stmt
        .query_map([content_hash], |r| r.get::<_, String>(0))
        .map(|it| it.filter_map(Result::ok).collect())
        .unwrap_or_default();
    names.iter().any(|name| {
        if let Some(want) = required {
            if name != want {
                return false;
            }
        }
        crate::sandbox::verifier_exists(root, name)
    })
}

fn check_accept_gates(
    atom: &Value,
    body: &str,
    confirm_verified: bool,
    confirm_personal: bool,
) -> Result<(), String> {
    let cls = model::get_string(atom, "cls");
    let ty = model::get_string(atom, "type");
    let scope = model::get_str(atom, "scope").unwrap_or("work");
    if cls == "verified" {
        let status = model::get_string(atom, "status");
        if status != "done" {
            return Err(format!(
                "refused: cls: verified requires status: done (got '{}')",
                status
            ));
        }
        let verdict = model::get_string(atom, "verdict");
        if !matches!(verdict.as_str(), "works" | "fails" | "partial") {
            return Err(format!(
                "refused: cls: verified requires a decisive verdict (works/fails/partial, got '{}')",
                verdict
            ));
        }
        if !model::has_evidence(atom, body) {
            return Err(
                "refused: cls: verified requires grounded evidence — set frontmatter 'src' \
                 or cite a source (URL, [[atom]], raw/ path, verifier receipt) under \
                 '## Evidence'; self-asserted prose does not count"
                    .into(),
            );
        }
        if !confirm_verified {
            return Err(
                "refused: cls: verified never auto-accepts (MANIFESTO §9.3) — pass \
                 confirm_verified=true (--confirm-verified) after review"
                    .into(),
            );
        }
    } else if model::needs_human_confirmation(atom) && !confirm_personal {
        return Err(format!(
            "refused: personal/decision atom (type={}, scope={}) requires human confirmation — \
             pass confirm_personal=true (--confirm-personal) after owner review",
            ty, scope
        ));
    }
    Ok(())
}

/// Closed structured write gate: validates strictly BEFORE creating any file.
/// External/log/seed/observed atoms in non-private scope auto-enter `memory/<domain>/`
/// and are indexed immediately; `verified` protocols, personal decisions/values/
/// commitments, and `scope: private` records always wait in `staging/` for explicit
/// human confirmation via `accept`.
pub fn cmd_put(
    root: &Path,
    input: &Value,
    stage_only_flag: bool,
    verify_urls_flag: bool,
) -> Result<String, String> {
    let obj = input
        .as_object()
        .ok_or_else(|| "refused: input must be a JSON object".to_string())?;
    for key in obj.keys() {
        if !PUT_ALLOWED_KEYS.contains(&key.as_str()) {
            return Err(format!(
                "refused: unknown field '{}' (use only envelope fields, id, version, body, stage_only)",
                key
            ));
        }
    }
    let reg = model::load(root);
    if !reg.errors.is_empty() {
        return Err(format!(
            "refused: vault registry has errors — {}",
            reg.errors.join("; ")
        ));
    }

    let ty = obj
        .get("type")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("seed")
        .to_string();
    let domain = obj
        .get("domain")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("inbox")
        .to_string();
    if !valid_domain(&domain) {
        return Err(format!("refused: invalid domain '{}'", domain));
    }

    let title = obj
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let raw_body = obj
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim_matches('\n')
        .to_string();
    let stage_only = stage_only_flag
        || obj
            .get("stage_only")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    let version = match obj.get("version") {
        None | Some(Value::Null) => 1i64,
        Some(v) => v
            .as_i64()
            .filter(|n| *n >= 1)
            .ok_or_else(|| "refused: version must be an integer >= 1".to_string())?,
    };
    let explicit_id = obj
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let seed_text = if !title.is_empty() {
        title.as_str()
    } else if !raw_body.is_empty() {
        raw_body.as_str()
    } else {
        obj.get("name").and_then(Value::as_str).unwrap_or("atom")
    };
    let id = match explicit_id {
        Some(raw) => raw.to_string(),
        None => format!(
            "{}-{}-{}",
            type_prefix(&ty),
            today_iso(),
            slug(seed_text, "atom")
        ),
    };
    let file_name = if version > 1 {
        format!("{}-v{}.md", id, version)
    } else {
        format!("{}.md", id)
    };

    let first_h1 = raw_body
        .lines()
        .map(str::trim)
        .find_map(|l| l.strip_prefix("# ").map(str::trim));
    let body_text = if !title.is_empty() && first_h1.is_none() {
        if raw_body.is_empty() {
            format!("# {}\n", title)
        } else {
            format!("# {}\n\n{}\n", title, raw_body)
        }
    } else if raw_body.is_empty() {
        String::new()
    } else {
        format!("{}\n", raw_body)
    };
    let effective_h1 = body_text
        .lines()
        .map(str::trim)
        .find_map(|l| l.strip_prefix("# ").map(str::trim));

    let type_entry = reg.entry(&ty).cloned().unwrap_or(Value::Null);
    let type_defaults = type_entry.get("defaults").cloned().unwrap_or(Value::Null);
    let default_cls = model::get_str(&type_entry, "class").unwrap_or("");
    let default_status = model::get_str(&type_defaults, "status").unwrap_or("");
    let default_stability = model::get_str(&type_defaults, "stability").unwrap_or("");

    let mut fm_map: Map<String, Value> = Map::new();
    fm_map.insert("type".into(), Value::String(ty.clone()));
    fm_map.insert("domain".into(), Value::String(domain.clone()));
    for key in PUT_FRONTMATTER_ORDER {
        if key == "type" || key == "domain" {
            continue;
        }
        let Some(val) = obj.get(key) else {
            continue;
        };
        if val.is_null() {
            continue;
        }
        // Keep envelopes sparse: omit defaults and redundant frontmatter title == H1.
        match key {
            "title" => {
                if let Some(t) = val.as_str().map(str::trim) {
                    if t.is_empty() || effective_h1 == Some(t) {
                        continue;
                    }
                }
            }
            "scope" if val.as_str().map(str::trim) == Some("work") => continue,
            "local" if val.as_bool() == Some(false) => continue,
            "cls" if !default_cls.is_empty() && val.as_str() == Some(default_cls) => continue,
            "status" if !default_status.is_empty() && val.as_str() == Some(default_status) => {
                continue;
            }
            "stability"
                if !default_stability.is_empty()
                    && default_cls != "verified"
                    && val.as_str() == Some(default_stability) =>
            {
                continue;
            }
            _ => {}
        }
        fm_map.insert(key.into(), val.clone());
    }
    let mut fm_lines = Vec::new();
    for key in PUT_FRONTMATTER_ORDER {
        if let Some(val) = fm_map.get(key) {
            fm_lines.push(format!("{}: {}", key, render_yaml_value(val)?));
        }
    }
    let markdown = if body_text.is_empty() {
        format!("---\n{}\n---\n", fm_lines.join("\n"))
    } else {
        format!("---\n{}\n---\n\n{}", fm_lines.join("\n"), body_text)
    };

    // Require an explicit domain card for every non-inbox domain so typos and
    // unmapped folders cannot sneak into the vault.
    if domain != "inbox" && !reg.card_by_domain.contains_key(&domain) {
        return Err(format!(
            "refused: no domain card for '{}' — create plugins/domains/{}/card.md first \
             (or use domain 'inbox')",
            domain, domain
        ));
    }

    // Round-trip guarantee: generated frontmatter must parse cleanly back through
    // SB's strict YAML subset before hitting disk.
    let (parsed_meta, parsed_body) =
        parse(&markdown).map_err(|e| format!("refused: generated invalid frontmatter: {}", e.0))?;
    let provisional_rel = format!("memory/{}/{}", domain, file_name);
    let atom = model::expand(&provisional_rel, &parsed_meta, &reg, &parsed_body);
    let (errors, mut warnings) = model::validate(&atom, &reg);
    if !errors.is_empty() {
        return Err(format!(
            "refused: write gate rejected atom — {}",
            errors.join("; ")
        ));
    }

    let src_list = crate::frontmatter::as_list(atom.get("src"));
    let src_errors = crate::verify::check_local_src(root, &src_list);
    if !src_errors.is_empty() {
        return Err(format!(
            "refused: invalid src provenance — {}",
            src_errors.join("; ")
        ));
    }
    let known = crate::verify::known_atom_refs(root);
    let (graph_errors, graph_warnings) =
        crate::verify::check_graph_and_lineage(root, &atom, &parsed_body, &known);
    if !graph_errors.is_empty() {
        return Err(format!(
            "refused: lineage/graph gate failed — {}",
            graph_errors.join("; ")
        ));
    }
    warnings.extend(graph_warnings);

    let do_verify_urls = verify_urls_flag
        || obj
            .get("verify_urls")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    let mut url_report = Vec::new();
    if do_verify_urls {
        let urls = crate::verify::extract_urls(&src_list);
        let statuses = crate::verify::check_urls(&urls, 8);
        let mut dead = Vec::new();
        for st in &statuses {
            url_report.push(crate::verify::format_url_status(st));
            match st {
                crate::verify::UrlStatus::Unreachable { url, reason } => {
                    dead.push(format!("{} ({})", url, reason));
                }
                crate::verify::UrlStatus::Archived {
                    url, archive_url, ..
                } => {
                    warnings.push(format!(
                        "url '{}' unavailable; Wayback snapshot found: {}",
                        url, archive_url
                    ));
                }
                crate::verify::UrlStatus::Blocked { url, code } => {
                    warnings.push(format!(
                        "url '{}' returned HTTP {} (anti-bot/rate-limit — not treated as dead)",
                        url, code
                    ));
                }
                crate::verify::UrlStatus::Alive { .. } => {}
            }
        }
        if !dead.is_empty() {
            return Err(format!(
                "refused: unreachable URL(s) in src (no Wayback snapshot found) — {}",
                dead.join("; ")
            ));
        }
    }

    let cls = model::get_string(&atom, "cls");
    let scope = model::get_str(&atom, "scope").unwrap_or("work");
    let needs_confirm = model::needs_human_confirmation(&atom);
    let target_rel = if needs_confirm || stage_only {
        format!("staging/{}", file_name)
    } else {
        provisional_rel.clone()
    };
    let dst = root.join(&target_rel);
    if dst.exists() {
        return Err(format!(
            "refused: destination '{}' already exists",
            target_rel
        ));
    }
    let new_stem = file_name.trim_end_matches(".md");
    check_cross_tree_collision(
        root,
        new_stem,
        &model::get_string(&atom, "id"),
        version,
        None,
    )?;
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&dst, &markdown).map_err(|e| e.to_string())?;

    let mut out = if needs_confirm || stage_only {
        let reason = if cls == "verified" {
            "cls=verified requires confirm_verified=true (--confirm-verified) in accept"
        } else if needs_confirm {
            "personal/decision record requires confirm_personal=true (--confirm-personal) in accept"
        } else {
            "staged by request (stage_only=true)"
        };
        format!(
            "staged: {} (type={}, cls={}, scope={}; {})",
            target_rel, ty, cls, scope, reason
        )
    } else {
        let index_summary = crate::store::index_vault(root, false, &[]);
        format!(
            "stored: {} (type={}, cls={}, version=v{}, auto-accepted)\n{}",
            target_rel,
            ty,
            cls,
            version,
            index_summary.trim_end()
        )
    };
    for line in url_report {
        out.push_str(&format!("\nURL: {}", line));
    }
    if !crate::verify::has_any_graph_link(&atom, &parsed_body) {
        out.push_str(&isolated_graph_hint(root, &atom, &target_rel));
    }
    for hint in transfer_hints(&atom, &parsed_body, &reg) {
        out.push_str(&format!("\nTRANSFER HINT: {}", hint));
    }
    for w in warnings {
        out.push_str(&format!("\nWARN: {}", w));
    }
    Ok(out)
}

pub fn cmd_capture(root: &Path, text: &str, domain: &str) -> Result<String, String> {
    let domain = domain.trim();
    if !valid_domain(domain) {
        return Err(format!("refused: invalid domain '{}'", domain));
    }
    let reg = model::load(root);
    if !reg.errors.is_empty() {
        return Err(format!(
            "refused: vault registry has errors — {}",
            reg.errors.join("; ")
        ));
    }
    let target_dir = root.join("memory").join(domain);
    let base = format!("seed-{}-{}.md", today_iso(), slug(text, "capture"));
    let mut path = target_dir.join(&base);
    let mut suffix = 2;
    while path.exists() {
        let stem = base.trim_end_matches(".md");
        path = target_dir.join(format!("{}-{}.md", stem, suffix));
        suffix += 1;
    }
    let rel = path
        .strip_prefix(root)
        .unwrap_or(&path)
        .to_string_lossy()
        .replace('\\', "/");
    let content = format!("{}\n", text.trim_end());
    let (meta, body) = parse(&content).map_err(|e| format!("malformed frontmatter: {}", e.0))?;
    let atom = model::expand(&rel, &meta, &reg, &body);
    let (errors, _) = model::validate(&atom, &reg);
    if !errors.is_empty() {
        return Err(format!(
            "refused: capture failed validation — {}",
            errors.join("; ")
        ));
    }
    std::fs::create_dir_all(&target_dir).map_err(|e| e.to_string())?;
    std::fs::write(&path, content).map_err(|e| e.to_string())?;
    Ok(format!(
        "captured: {} (seed, class-isolated until promoted)",
        rel
    ))
}

fn find_seed(root: &Path, reference: &str) -> Option<std::path::PathBuf> {
    let mut stack = vec![root.join("memory")];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                if !name.starts_with('.') {
                    stack.push(path);
                }
            } else if name.ends_with(".md") {
                let stem = name.trim_end_matches(".md");
                let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy();
                if stem == reference || rel == reference {
                    return Some(path);
                }
            }
        }
    }
    None
}

pub fn cmd_promote(
    root: &Path,
    reference: &str,
    question: &str,
    domain: Option<&str>,
    depth: &str,
) -> Result<String, String> {
    let path = find_seed(root, reference)
        .ok_or_else(|| format!("no seed matching '{}' under memory/", reference))?;
    let text = read_text(&path).map_err(|e| e.to_string())?;
    let (meta, _) = parse(&text).map_err(|e| e.0)?;
    let seed_domain = domain
        .map(String::from)
        .or_else(|| model::get_str(&meta, "domain").map(String::from))
        .unwrap_or_else(|| "inbox".into());
    if !valid_domain(&seed_domain) {
        return Err(format!("refused: invalid domain '{}'", seed_domain));
    }
    let reg = model::load(root);
    let seed_id = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let out = root.join("staging").join(format!(
        "exp-{}-{}-01.md",
        today_iso(),
        slug(question, "promoted")
    ));
    let recheck = add_days_iso(&today_iso(), 30).unwrap_or_default();
    let body = format!(
        "---\ntype: protocol\ndomain: {}\ndepth: {}\nstatus: open\nverdict: unresolved\n\
         conf: 0.3\nstability: volatile\nrecheck: {}\nfrom: [{}]\ninherited: [{}]\n---\n\n\
         # {}\n\n## 0. Level declaration\nPromoted from seed `{}`. Declare the ceiling (L1-L4) \
         and why at QUESTION.\n\n## 1. Question\n{}\n\n## 2. Hypothesis & falsification\n\
         - Counts as \"works\": ...\n- Counts as \"fails\": ...\n\n## 3. Method\n\
         <!-- Steps. Every source gets provenance. -->\n\n## 4. Evidence\n\
         <!-- raw/ links; inherited evidence from the seed is unverified until re-checked. -->\n\n\
         ## 5. Verdict\n\
         <!-- works | fails | partial | unresolved | degraded + conf + what would change it -->\n\n\
         ## 6. Delta\n\
         <!-- What this changes; what it supersedes; what it spawns. -->\n",
        seed_domain, depth, recheck, seed_id, seed_id, question, seed_id, question
    );
    let rel = out
        .strip_prefix(root)
        .unwrap_or(&out)
        .to_string_lossy()
        .replace('\\', "/");
    let (draft_meta, draft_body) =
        parse(&body).map_err(|e| format!("generated malformed draft: {}", e.0))?;
    let draft_atom = model::expand(&rel, &draft_meta, &reg, &draft_body);
    let (val_errors, _) = model::validate(&draft_atom, &reg);
    if !val_errors.is_empty() {
        return Err(format!(
            "refused: promoted draft failed validation — {}",
            val_errors.join("; ")
        ));
    }
    std::fs::create_dir_all(root.join("staging")).ok();
    std::fs::write(&out, body).map_err(|e| e.to_string())?;
    Ok(format!(
        "promoted: seed {} -> {} (staged; review before it enters Tier A)",
        seed_id, rel
    ))
}

fn find_staged(root: &Path, reference: &str) -> Option<std::path::PathBuf> {
    let staging_dir = root.join("staging");
    if !staging_dir.is_dir() {
        return None;
    }
    let canon_staging = staging_dir.canonicalize().ok()?;
    let mut stack = vec![staging_dir];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                if !name.starts_with('.') {
                    stack.push(path);
                }
            } else if name.ends_with(".md") {
                let stem = name.trim_end_matches(".md");
                let rel = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                if name == reference
                    || stem == reference
                    || rel == reference
                    || rel == format!("staging/{}", reference)
                {
                    let canon = path.canonicalize().ok()?;
                    if canon.starts_with(&canon_staging) {
                        return Some(canon);
                    }
                }
            }
        }
    }
    None
}

/// Gate-checked promotion from `staging/` into `memory/<domain>/` followed by
/// immediate re-indexing. `cls: verified` never auto-accepts (MANIFESTO §9.3)
/// and requires `status: done`, a decisive verdict, evidence, and
/// `confirm_verified=true`. Personal/decision/value/commitment/private records
/// require `confirm_personal=true`.
pub fn cmd_accept(
    root: &Path,
    reference: &str,
    domain_override: Option<&str>,
    confirm_verified: bool,
    confirm_personal: bool,
    verify_urls: bool,
) -> Result<String, String> {
    let src = find_staged(root, reference)
        .ok_or_else(|| format!("no staged markdown matching '{}' under staging/", reference))?;
    let file_name = src
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .ok_or_else(|| "invalid staged filename".to_string())?;
    let text = read_text(&src).map_err(|e| e.to_string())?;
    let (meta, body) = parse(&text).map_err(|e| format!("malformed frontmatter: {}", e.0))?;

    let reg = model::load(root);
    if !reg.errors.is_empty() {
        return Err(format!(
            "refused: vault registry has errors — {}",
            reg.errors.join("; ")
        ));
    }
    let provisional = model::expand(&format!("staging/{}", file_name), &meta, &reg, &body);
    let target_domain = domain_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| {
            let d = model::get_string(&provisional, "domain");
            if d.is_empty() {
                "inbox".into()
            } else {
                d
            }
        });
    if !valid_domain(&target_domain) {
        return Err(format!(
            "refused: invalid target domain '{}'",
            target_domain
        ));
    }
    if target_domain != "inbox" && !reg.card_by_domain.contains_key(&target_domain) {
        return Err(format!(
            "refused: no domain card for '{}' — create plugins/domains/{}/card.md first \
             (or pass domain='inbox')",
            target_domain, target_domain
        ));
    }
    let original_domain = model::get_string(&provisional, "domain");
    let domain_changed = domain_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|d| d != original_domain)
        .unwrap_or(false);
    let mut effective_meta = meta.clone();
    if domain_changed {
        if let Some(obj) = effective_meta.as_object_mut() {
            obj.insert("domain".into(), Value::String(target_domain.clone()));
        }
    }
    let dst_rel = format!("memory/{}/{}", target_domain, file_name);
    let atom = model::expand(&dst_rel, &effective_meta, &reg, &body);
    let (errors, mut warnings) = model::validate(&atom, &reg);
    if !errors.is_empty() {
        return Err(format!(
            "refused: write-back gate failed — {}",
            errors.join("; ")
        ));
    }
    let src_list = crate::frontmatter::as_list(atom.get("src"));
    let src_errors = crate::verify::check_local_src(root, &src_list);
    if !src_errors.is_empty() {
        return Err(format!(
            "refused: invalid src provenance — {}",
            src_errors.join("; ")
        ));
    }
    let known = crate::verify::known_atom_refs(root);
    let (graph_errors, graph_warnings) =
        crate::verify::check_graph_and_lineage(root, &atom, &body, &known);
    if !graph_errors.is_empty() {
        return Err(format!(
            "refused: lineage/graph gate failed — {}",
            graph_errors.join("; ")
        ));
    }
    warnings.extend(graph_warnings);
    let mut url_report = Vec::new();
    if verify_urls {
        let urls = crate::verify::extract_urls(&src_list);
        let mut dead = Vec::new();
        for st in crate::verify::check_urls(&urls, 8) {
            url_report.push(crate::verify::format_url_status(&st));
            match st {
                crate::verify::UrlStatus::Unreachable { url, reason } => {
                    dead.push(format!("{} ({})", url, reason));
                }
                crate::verify::UrlStatus::Archived {
                    url, archive_url, ..
                } => {
                    warnings.push(format!(
                        "url '{}' unavailable; Wayback snapshot found: {}",
                        url, archive_url
                    ));
                }
                crate::verify::UrlStatus::Blocked { url, code } => {
                    warnings.push(format!(
                        "url '{}' returned HTTP {} (anti-bot/rate-limit — not treated as dead)",
                        url, code
                    ));
                }
                crate::verify::UrlStatus::Alive { .. } => {}
            }
        }
        if !dead.is_empty() {
            return Err(format!(
                "refused: unreachable URL(s) in src (no Wayback snapshot found) — {}",
                dead.join("; ")
            ));
        }
    }
    let cls = model::get_string(&atom, "cls");
    check_accept_gates(&atom, &body, confirm_verified, confirm_personal)?;
    // The destination domain can pin the only verifier whose receipts it
    // accepts (`verifier:` in plugins/domains/<domain>/card.md). Without a pin,
    // any installed verifier plugin may issue the receipt.
    let required_verifier = if cls == "verified" {
        reg.card_by_domain
            .get(&target_domain)
            .and_then(|card| card.get("verifier"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    } else {
        None
    };
    if cls == "verified"
        && !has_passing_receipt(root, &crate::util::content_hash(&text), required_verifier)
    {
        return Err(match required_verifier {
            Some(name) => format!(
                "refused: cls: verified in domain '{}' requires a passing receipt from its \
                 pinned verifier '{}' — run `sb hook {} verify <staged-ref>` (exit 0) against \
                 this exact staged content, then retry accept",
                target_domain, name, name
            ),
            None => "refused: cls: verified requires a passing verifier receipt — run \
                     `sb hook <verifier-plugin> verify <staged-ref>` (exit 0) against this exact \
                     staged content, then retry accept"
                .into(),
        });
    }

    let new_id = model::get_string(&atom, "id");
    let new_ver = atom.get("version").and_then(Value::as_i64).unwrap_or(1);
    let src_rel = src
        .strip_prefix(root.canonicalize().unwrap_or_else(|_| root.to_path_buf()))
        .unwrap_or(&src)
        .to_string_lossy()
        .replace('\\', "/");
    let new_stem = file_name.trim_end_matches(".md");
    check_cross_tree_collision(root, new_stem, &new_id, new_ver, Some(&src_rel))?;

    let dst = root.join(&dst_rel);
    if dst.exists() {
        return Err(format!("refused: destination '{}' already exists", dst_rel));
    }
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    if domain_changed {
        let obj = effective_meta
            .as_object()
            .ok_or_else(|| "malformed frontmatter object".to_string())?;
        let mut lines = Vec::with_capacity(obj.len());
        for (k, v) in obj {
            let rendered = render_yaml_value(v)?;
            lines.push(format!("{}: {}", k, rendered));
        }
        let body_sep = if body.starts_with('\n') { "\n" } else { "\n\n" };
        let content = format!("---\n{}\n---{}{}", lines.join("\n"), body_sep, body);
        std::fs::write(&dst, content).map_err(|e| e.to_string())?;
        std::fs::remove_file(&src).map_err(|e| e.to_string())?;
    } else if std::fs::rename(&src, &dst).is_err() {
        std::fs::copy(&src, &dst).map_err(|e| e.to_string())?;
        std::fs::remove_file(&src).map_err(|e| e.to_string())?;
    }
    let index_summary = crate::store::index_vault(root, false, &[]);
    let mut out = format!(
        "accepted: {} -> {} (cls={}, version=v{})\n{}",
        src_rel,
        dst_rel,
        cls,
        new_ver,
        index_summary.trim_end()
    );
    for line in url_report {
        out.push_str(&format!("\nURL: {}", line));
    }
    if !crate::verify::has_any_graph_link(&atom, &body) {
        out.push_str(&isolated_graph_hint(root, &atom, &dst_rel));
    }
    for w in warnings {
        out.push_str(&format!("\nWARN: {}", w));
    }
    Ok(out)
}

fn shipped_home() -> std::path::PathBuf {
    // the repo root that ships schemas/: walk up from the running binary
    let exe = std::env::current_exe().unwrap_or_default();
    for ancestor in exe.ancestors().skip(1) {
        if ancestor.join("schemas").join("type-registry.json").exists() {
            return ancestor.to_path_buf();
        }
    }
    exe.ancestors()
        .last()
        .map(|p| p.to_path_buf())
        .unwrap_or_default()
}

pub fn cmd_init(root: &Path) -> String {
    for name in [
        "memory/inbox",
        "raw",
        "plugins/domains",
        "plugins/intakes",
        "plugins/distillers",
        "staging",
        "templates",
        "schemas/entities",
        ".sb",
    ] {
        std::fs::create_dir_all(root.join(name)).ok();
    }
    let home = shipped_home();
    for (schema, embedded) in [
        ("type-registry.json", model::EMBEDDED_TYPE_REGISTRY),
        ("envelope.schema.json", model::EMBEDDED_ENVELOPE_SCHEMA),
        ("plugin.schema.json", model::EMBEDDED_PLUGIN_SCHEMA),
    ] {
        let source = home.join("schemas").join(schema);
        let target = root.join("schemas").join(schema);
        if !target.exists() {
            if source.exists() {
                if let Ok(text) = read_text(&source) {
                    std::fs::write(&target, text).ok();
                }
            } else {
                std::fs::write(&target, embedded).ok();
            }
        }
    }
    let ignore = root.join(".gitignore");
    let existing = read_text(&ignore).unwrap_or_default();
    let mut content = existing.clone();
    for line in [".sb/", ".DS_Store"] {
        if !existing.contains(line) {
            content.push_str(line);
            content.push('\n');
        }
    }
    std::fs::write(&ignore, content).ok();
    format!(
        "initialized: {}\nnext: sb capture \"first thought\" && sb index .",
        std::fs::canonicalize(root)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| root.to_string_lossy().to_string())
    )
}

fn sqlite_version() -> String {
    let conn = Connection::open_in_memory().expect("memory db");
    conn.query_row("SELECT sqlite_version()", [], |r| r.get::<_, String>(0))
        .unwrap_or_default()
}

pub fn cmd_doctor(root: &Path) -> (String, i32) {
    let mut problems: Vec<String> = Vec::new();
    let mut out = String::new();
    out.push_str(&format!(
        "sb {} · rust {} · sqlite {}\n",
        crate::VERSION,
        option_env!("CARGO_PKG_RUST_VERSION").unwrap_or("stable"),
        sqlite_version()
    ));

    let home = shipped_home();
    for schema in [
        "type-registry.json",
        "envelope.schema.json",
        "plugin.schema.json",
    ] {
        if root.join("schemas").join(schema).exists() {
            out.push_str(&format!("ok   schema {} (vault)\n", schema));
        } else if home.join("schemas").join(schema).exists() {
            out.push_str(&format!("ok   schema {} (shipped)\n", schema));
        } else {
            out.push_str(&format!("ok   schema {} (embedded)\n", schema));
        }
    }

    let cfg = crate::config::load(root);
    for err in &cfg.errors {
        problems.push(format!("config: {}", err));
        out.push_str(&format!("FAIL config: {}\n", err));
    }
    for warn_msg in &cfg.warnings {
        out.push_str(&format!("WARN config: {}\n", warn_msg));
    }
    if cfg.errors.is_empty() {
        if cfg.loaded_files.is_empty() {
            out.push_str("note config: defaults (no sb.yaml or .sb/config.yaml)\n");
        } else {
            out.push_str(&format!("ok   config: {}\n", cfg.loaded_files.join(", ")));
        }
    }

    let reg = model::load(root);
    for error in &reg.errors {
        problems.push(error.clone());
        out.push_str(&format!("FAIL registry: {}\n", error));
    }
    if reg.errors.is_empty() {
        out.push_str(&format!(
            "ok   registry: {} types, {} domain cards\n",
            reg.types.len(),
            reg.cards.len()
        ));
    }

    let probe = Connection::open_in_memory().expect("memory db");
    let tri = crate::store::has_trigram(&probe);
    drop(probe);
    if tri {
        out.push_str("ok   sqlite fts5 trigram tokenizer available\n");
    } else {
        out.push_str(
            "WARN sqlite fts5 trigram tokenizer unavailable — Cyrillic falls back to porter + \
             exact forms\n",
        );
    }

    let index_path = root.join(".sb").join("index.db");
    if index_path.exists() {
        let conn = match crate::store::open_index_readonly(root) {
            Ok(c) => c,
            Err(e) => {
                problems.push(e.clone());
                out.push_str(&format!("FAIL index: {}\n", e));
                return (out, 1);
            }
        };
        let meta: std::collections::HashMap<String, String> = conn
            .prepare("SELECT key, value FROM index_meta")
            .unwrap()
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        let atoms: i64 = conn
            .query_row("SELECT COUNT(*) FROM documents", [], |r| r.get(0))
            .unwrap_or(0);
        let version = meta
            .get("index_version")
            .cloned()
            .unwrap_or_else(|| "?".into());
        if version != crate::VERSION {
            problems.push(format!("index built by sb {}", version));
            out.push_str(&format!(
                "FAIL index: index_version {} != sb {} — run `sb index .`\n",
                version,
                crate::VERSION
            ));
        } else {
            out.push_str(&format!(
                "ok   index: {} atom(s), index_version {}\n",
                atoms, version
            ));
        }
        if let Some(model_name) = meta.get("embedding_model") {
            out.push_str(&format!(
                "ok   embeddings: {} ({} dims)\n",
                model_name,
                meta.get("embedding_dim")
                    .cloned()
                    .unwrap_or_else(|| "?".into())
            ));
        } else {
            out.push_str("note embeddings: none — FTS-only until `sb index . --embed`\n");
        }
    } else {
        out.push_str("note index: none yet — run `sb index .`\n");
    }

    let state_path = root.join(".sb").join("state.db");
    if state_path.exists() {
        let state = crate::store::open_state(root);
        let hits: i64 = state
            .query_row("SELECT COUNT(*) FROM usage", [], |r| r.get(0))
            .unwrap_or(0);
        let runs: i64 = state
            .query_row("SELECT COUNT(*) FROM runs", [], |r| r.get(0))
            .unwrap_or(0);
        out.push_str(&format!(
            "ok   state: {} hit record(s), {} run-log row(s)\n",
            hits, runs
        ));
    } else {
        out.push_str("note state: no runs or L0 hits recorded yet\n");
    }

    if let Some(embedder) = crate::embed::Embedder::from_env_and_config(&cfg) {
        let mode = if embedder.is_cloud {
            "cloud; local: true atoms skip it"
        } else {
            "local"
        };
        out.push_str(&format!(
            "ok   embeddings provider: {} ({}, model={}, {})\n",
            embedder.provider, embedder.base_url, embedder.model, mode
        ));
    } else if std::env::var_os("OPENAI_API_KEY").is_some() && !cfg.allow_cloud_embed {
        out.push_str("note embeddings provider: OpenAI key ignored (allow_cloud_embed: false)\n");
    } else {
        out.push_str("note embeddings provider: not configured (optional; FTS-only)\n");
    }

    if problems.is_empty() {
        out.push_str("\ndoctor: ok\n");
        (out, 0)
    } else {
        out.push_str(&format!("\ndoctor: {} problem(s)\n", problems.len()));
        (out, 1)
    }
}

pub fn _registry_hash_note(_: &Value) -> String {
    sha256_hex(b"")
}
