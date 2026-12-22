//! Vault operations shared by the CLI and the MCP server.

use crate::frontmatter::parse;
use crate::model;
use crate::util::{add_days_iso, read_text, sha256_hex, slug, today_iso};
use rusqlite::Connection;
use serde_json::Value;
use std::path::Path;

pub fn cmd_capture(root: &Path, text: &str, domain: &str) -> String {
    let target_dir = root.join("memory").join(domain);
    std::fs::create_dir_all(&target_dir).ok();
    let base = format!("seed-{}-{}.md", today_iso(), slug(text, "capture"));
    let mut path = target_dir.join(&base);
    let mut suffix = 2;
    while path.exists() {
        let stem = base.trim_end_matches(".md");
        path = target_dir.join(format!("{}-{}.md", stem, suffix));
        suffix += 1;
    }
    std::fs::write(&path, format!("{}\n", text.trim_end())).ok();
    let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy();
    format!("captured: {} (seed, class-isolated until promoted)", rel)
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
    let seed_id = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    std::fs::create_dir_all(root.join("staging")).ok();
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
    std::fs::write(&out, body).map_err(|e| e.to_string())?;
    let rel = out.strip_prefix(root).unwrap_or(&out).to_string_lossy();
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
/// immediate re-indexing. `cls: verified` never auto-accepts (MANIFESTO §9.3).
pub fn cmd_accept(
    root: &Path,
    reference: &str,
    domain_override: Option<&str>,
    confirm_verified: bool,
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
    if target_domain.contains('/')
        || target_domain.contains('\\')
        || target_domain == "."
        || target_domain == ".."
    {
        return Err(format!(
            "refused: invalid target domain '{}'",
            target_domain
        ));
    }
    let dst_rel = format!("memory/{}/{}", target_domain, file_name);
    let atom = model::expand(&dst_rel, &meta, &reg, &body);
    let (errors, warnings) = model::validate(&atom, &reg);
    if !errors.is_empty() {
        return Err(format!(
            "refused: write-back gate failed — {}",
            errors.join("; ")
        ));
    }
    let cls = model::get_string(&atom, "cls");
    if cls == "verified" && !confirm_verified {
        return Err(
            "refused: cls: verified never auto-accepts (MANIFESTO §9.3) — pass \
             confirm_verified=true (--confirm-verified) after review"
                .into(),
        );
    }

    let (_, existing_atoms, _) = crate::store::load_atoms(root, &[]);
    let new_id = model::get_string(&atom, "id");
    let new_ver = atom.get("version").and_then(Value::as_i64).unwrap_or(1);
    for existing in &existing_atoms {
        if model::get_string(existing, "id") == new_id
            && existing.get("version").and_then(Value::as_i64).unwrap_or(1) == new_ver
        {
            return Err(format!(
                "refused: concurrent version conflict — {} v{} already exists at {}",
                new_id,
                new_ver,
                model::get_string(existing, "_rel")
            ));
        }
    }

    let dst = root.join(&dst_rel);
    if dst.exists() {
        return Err(format!("refused: destination '{}' already exists", dst_rel));
    }
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    if std::fs::rename(&src, &dst).is_err() {
        std::fs::copy(&src, &dst).map_err(|e| e.to_string())?;
        std::fs::remove_file(&src).map_err(|e| e.to_string())?;
    }
    let src_rel = src
        .strip_prefix(root.canonicalize().unwrap_or_else(|_| root.to_path_buf()))
        .unwrap_or(&src)
        .to_string_lossy()
        .replace('\\', "/");
    let index_summary = crate::store::index_vault(root, false, &[]);
    let mut out = format!(
        "accepted: {} -> {} (cls={}, version=v{})\n{}",
        src_rel,
        dst_rel,
        cls,
        new_ver,
        index_summary.trim_end()
    );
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
    for schema in [
        "type-registry.json",
        "envelope.schema.json",
        "plugin.schema.json",
    ] {
        let source = home.join("schemas").join(schema);
        let target = root.join("schemas").join(schema);
        if source.exists() && !target.exists() {
            if let Ok(text) = read_text(&source) {
                std::fs::write(&target, text).ok();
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
            problems.push(format!("missing schema {}", schema));
            out.push_str(&format!("FAIL schema {}: missing\n", schema));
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
        let conn = crate::store::open_index(root);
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
