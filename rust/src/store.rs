//! Index build: atoms into .sb/index.db, durable counters into .sb/state.db.
//! Tier A allowlist is `memory/` (+ --include). Plugin cards are configuration,
//! not epistemic atoms: separate `cards` table, never memory hits.

use crate::config;
use crate::embed::{encode_vec, Embedder};
use crate::frontmatter::{as_list, parse};
use crate::model;
use crate::util::{read_text, sha256_file, sha256_hex};
use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

fn version_strip_re() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"-v\d+$").unwrap())
}

pub const EXCLUDE_DIRS: [&str; 7] = [
    ".git",
    ".sb",
    "templates",
    "schemas",
    "node_modules",
    "__pycache__",
    "tests",
];
const INDEX_EXTRA_EXCLUDE: [&str; 1] = ["staging"];
pub const ATOM_ROOT: &str = "memory";
pub const CHUNK_LIMIT: usize = 800;

pub fn warn(msg: &str) {
    println!("  ! {}", msg);
}

fn normalize_ref(raw: &str) -> String {
    let trimmed = raw.trim();
    let tail = trimmed.rsplit('/').next().unwrap_or(trimmed);
    let no_ext = tail.trim_end_matches(".md");
    version_strip_re().replace_all(no_ext, "").to_string()
}

pub fn open_index_readonly(root: &Path) -> Result<Connection, String> {
    let db = root.join(".sb").join("index.db");
    if !db.is_file() {
        return Err(format!(
            "no index at '{}' — check the vault path or run `sb index <vault>`",
            db.display()
        ));
    }
    Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| format!("cannot open '{}': {}", db.display(), e))
}

pub fn open_index(root: &Path) -> Connection {
    std::fs::create_dir_all(root.join(".sb")).ok();
    let conn = Connection::open(root.join(".sb").join("index.db")).expect("open index.db");
    let has_kind_col: bool = conn
        .prepare("PRAGMA table_info(links)")
        .ok()
        .and_then(|mut stmt| {
            let cols: Vec<String> = stmt
                .query_map([], |r| r.get::<_, String>(1))
                .ok()?
                .filter_map(Result::ok)
                .collect();
            Some(cols.is_empty() || cols.iter().any(|c| c == "kind"))
        })
        .unwrap_or(true);
    if !has_kind_col {
        conn.execute_batch("DROP TABLE IF EXISTS links").ok();
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS documents(
            path TEXT PRIMARY KEY, hash TEXT, mtime REAL, title TEXT, meta TEXT,
            doc_id TEXT, version INTEGER DEFAULT 1, shadowed INTEGER DEFAULT 0);
        CREATE TABLE IF NOT EXISTS chunks(
            id INTEGER PRIMARY KEY, doc_path TEXT NOT NULL, ordinal INTEGER,
            text TEXT NOT NULL, hash TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS links(src TEXT NOT NULL, dst TEXT NOT NULL,
            kind TEXT NOT NULL DEFAULT 'wiki',
            PRIMARY KEY(src, dst, kind));
        CREATE TABLE IF NOT EXISTS cards(
            path TEXT PRIMARY KEY, hash TEXT, name TEXT, domains TEXT, meta TEXT, text TEXT);
        CREATE TABLE IF NOT EXISTS index_meta(key TEXT PRIMARY KEY, value TEXT);
        CREATE TABLE IF NOT EXISTS vec_cache(key TEXT PRIMARY KEY, model TEXT, dim INTEGER,
            vec BLOB);
        CREATE TABLE IF NOT EXISTS chunk_vectors(chunk_id INTEGER PRIMARY KEY,
            model TEXT NOT NULL, dim INTEGER NOT NULL, vec BLOB NOT NULL);",
    )
    .expect("schema index.db");
    conn
}

pub fn open_state(root: &Path) -> Connection {
    std::fs::create_dir_all(root.join(".sb")).ok();
    let conn = Connection::open(root.join(".sb").join("state.db")).expect("open state.db");
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS usage(path TEXT PRIMARY KEY,
            count INTEGER NOT NULL DEFAULT 0, last_used TEXT);
        CREATE TABLE IF NOT EXISTS runs(id INTEGER PRIMARY KEY AUTOINCREMENT, ts TEXT,
            depth TEXT, question TEXT, refs TEXT);
        CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT);
        CREATE TABLE IF NOT EXISTS verify_receipts(id INTEGER PRIMARY KEY AUTOINCREMENT,
            ts TEXT NOT NULL, subject TEXT NOT NULL, content_hash TEXT NOT NULL,
            verifier TEXT NOT NULL, exit_code INTEGER NOT NULL, output_sha256 TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS ask_sessions(id INTEGER PRIMARY KEY AUTOINCREMENT,
            ts TEXT, question TEXT, depth TEXT, stage TEXT NOT NULL, ceiling TEXT,
            data TEXT, started_unix INTEGER);",
    )
    .expect("schema state.db");
    // Migration: state.db files created before the write-back freshness gate
    // lack the started_unix column (older sessions keep NULL and skip the
    // mtime check).
    let has_started_col: bool = conn
        .prepare("PRAGMA table_info(ask_sessions)")
        .ok()
        .and_then(|mut stmt| {
            let cols: Vec<String> = stmt
                .query_map([], |r| r.get::<_, String>(1))
                .ok()?
                .filter_map(Result::ok)
                .collect();
            Some(cols.iter().any(|c| c == "started_unix"))
        })
        .unwrap_or(true);
    if !has_started_col {
        conn.execute_batch("ALTER TABLE ask_sessions ADD COLUMN started_unix INTEGER")
            .expect("migrate ask_sessions");
    }
    conn
}

fn walk_sorted(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if path.is_dir() {
            if name.starts_with('.')
                || EXCLUDE_DIRS.contains(&name.as_str())
                || INDEX_EXTRA_EXCLUDE.contains(&name.as_str())
            {
                continue;
            }
            walk_sorted(&path, out);
        } else {
            out.push(path);
        }
    }
}

/// Tier A scan: memory/ + extra include dirs, .md files, never HOT.md.
pub fn scan(root: &Path, include: &[String]) -> Vec<(String, PathBuf)> {
    let mut allow: Vec<String> = vec![ATOM_ROOT.to_string()];
    allow.extend(include.iter().cloned());
    let mut files: Vec<PathBuf> = Vec::new();
    walk_sorted(root, &mut files);
    let mut out = Vec::new();
    for path in files {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if !name.ends_with(".md") || name == "HOT.md" {
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let top = rel.split('/').next().unwrap_or("").to_string();
        if allow.contains(&top) {
            out.push((rel, path));
        }
    }
    out.sort();
    out
}

pub fn chunks_for(title: &str, body: &str) -> Vec<String> {
    if body.len() <= CHUNK_LIMIT {
        return vec![format!("{}\n{}", title, body)];
    }
    // split before each "## " heading line
    let mut parts: Vec<String> = Vec::new();
    let mut current = String::new();
    for line in body.split_inclusive('\n') {
        if line.starts_with("## ") && !current.is_empty() {
            parts.push(std::mem::take(&mut current));
        }
        current.push_str(line);
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
        .into_iter()
        .filter(|p| !p.trim().is_empty())
        .map(|p| format!("{}\n{}", title, p.trim()))
        .collect()
}

pub fn has_trigram(conn: &Connection) -> bool {
    conn.execute_batch(
        "CREATE VIRTUAL TABLE IF NOT EXISTS _tri_probe USING fts5(x, tokenize='trigram')",
    )
    .is_ok()
        && conn
            .execute_batch("DROP TABLE IF EXISTS _tri_probe")
            .is_ok()
}

pub fn load_atoms(
    root: &Path,
    include: &[String],
) -> (crate::model::Registry, Vec<Value>, Vec<String>) {
    let reg = model::load(root);
    let mut atoms: Vec<Value> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    for (rel, path) in scan(root, include) {
        let text = read_text(&path).unwrap_or_default();
        let (meta, body) = match parse(&text) {
            Ok(pair) => pair,
            Err(e) => {
                errors.push(format!("{}: {}", rel, e.0));
                continue;
            }
        };
        let atom = model::expand(&rel, &meta, &reg, &body);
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
        if !indexable {
            continue; // projections (registries, dashboards) are never indexed
        }
        let mut atom = atom;
        if let Value::Object(o) = &mut atom {
            o.insert("_body".into(), Value::String(body));
        }
        atoms.push(atom);
    }
    let mut atoms = atoms;
    model::compute_spawned(&mut atoms);
    (reg, atoms, errors)
}

fn chunk_hash(model_id: &str, text: &str) -> String {
    sha256_hex(format!("{}\u{0}{}", model_id, text).as_bytes())
}

fn meta_json(atom: &Value) -> String {
    let mut cleaned = atom.clone();
    if let Value::Object(o) = &mut cleaned {
        o.remove("_body");
    }
    serde_json::to_string(&cleaned).unwrap_or_else(|_| "{}".into())
}

/// Full index build returning warnings + summary (safe for MCP stdio without
/// polluting stdout).
pub fn index_vault(root: &Path, want_embed: bool, include: &[String]) -> String {
    let mut output = String::new();
    let push_warn = |buf: &mut String, msg: &str| {
        buf.push_str(&format!("  ! {}\n", msg));
    };
    let (reg, atoms, parse_errors) = load_atoms(root, include);
    for err in &parse_errors {
        push_warn(
            &mut output,
            &format!("unparseable frontmatter, skipped: {}", err),
        );
    }
    for err in &reg.errors {
        push_warn(&mut output, &format!("registry: {}", err));
    }

    let cfg = config::load(root);
    for err in &cfg.errors {
        push_warn(&mut output, &format!("config: {}", err));
    }
    let conn = open_index(root);
    let prev_meta: HashMap<String, String> = conn
        .prepare("SELECT key, value FROM index_meta")
        .map(|mut stmt| {
            stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map(|rows| rows.filter_map(Result::ok).collect())
                .unwrap_or_default()
        })
        .unwrap_or_default();
    let chunker_id = "h2-v1";
    let force_reexpand = prev_meta.get("registry_hash").map(String::as_str)
        != Some(reg.hash.as_str())
        || prev_meta.get("chunker").map(String::as_str) != Some(chunker_id);

    let mut current: HashMap<String, &Value> = HashMap::new();
    let mut rejected = 0usize;
    for atom in &atoms {
        let rel = model::get_string(atom, "_rel");
        let (val_errors, _) = model::validate(atom, &reg);
        if !val_errors.is_empty() {
            rejected += 1;
            push_warn(
                &mut output,
                &format!(
                    "rejected invalid atom, skipped: {}: {}",
                    rel,
                    val_errors.join("; ")
                ),
            );
            continue;
        }
        current.insert(rel, atom);
    }
    let mut old: HashMap<String, String> = HashMap::new();
    {
        let mut stmt = conn.prepare("SELECT path, hash FROM documents").unwrap();
        for row in stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .unwrap()
        {
            let (p, h) = row.unwrap();
            old.insert(p, h);
        }
    }
    let mut hashes: HashMap<String, String> = HashMap::new();
    for rel in current.keys() {
        if let Ok(h) = sha256_file(&root.join(rel)) {
            hashes.insert(rel.clone(), h);
        }
    }
    let changed: Vec<String> = current
        .keys()
        .filter(|rel| {
            force_reexpand || {
                let new_hash = hashes.get(*rel).cloned().unwrap_or_default();
                old.get(*rel).map(String::as_str) != Some(new_hash.as_str())
            }
        })
        .cloned()
        .collect();
    let deleted: Vec<String> = old
        .keys()
        .filter(|rel| !current.contains_key(*rel))
        .cloned()
        .collect();
    for rel in deleted.iter().chain(changed.iter()) {
        conn.execute(
            "DELETE FROM chunk_vectors WHERE chunk_id IN (SELECT id FROM chunks WHERE doc_path=?1)",
            params![rel],
        )
        .ok();
        conn.execute("DELETE FROM chunks WHERE doc_path=?1", params![rel])
            .ok();
        conn.execute("DELETE FROM links WHERE src=?1 OR dst=?1", params![rel])
            .ok();
        conn.execute("DELETE FROM documents WHERE path=?1", params![rel])
            .ok();
    }

    let mut n_chunks = 0i64;
    for rel in &changed {
        let atom = current[rel];
        let body = model::get_string(atom, "_body");
        let title = model::get_string(atom, "title");
        let mtime = std::fs::metadata(root.join(rel))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        conn.execute(
            "INSERT INTO documents(path, hash, mtime, title, meta, doc_id, version) \
             VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![
                rel,
                hashes.get(rel).cloned().unwrap_or_default(),
                mtime,
                title,
                meta_json(atom),
                model::get_string(atom, "id"),
                atom.get("version").and_then(Value::as_i64).unwrap_or(1)
            ],
        )
        .unwrap();
        for (ordinal, text) in chunks_for(&title, &body).into_iter().enumerate() {
            conn.execute(
                "INSERT INTO chunks(doc_path, ordinal, text, hash) VALUES (?1,?2,?3,?4)",
                params![rel, ordinal as i64, text, chunk_hash("txt", &text)],
            )
            .unwrap();
            n_chunks += 1;
        }
    }

    // computed supersession: same id, highest filed version wins — no file edits
    conn.execute_batch(
        "UPDATE documents SET shadowed=CASE WHEN version < (SELECT MAX(d2.version) \
         FROM documents d2 WHERE d2.doc_id = documents.doc_id) THEN 1 ELSE 0 END;",
    )
    .unwrap();
    let mut shadowed: i64 = conn
        .query_row("SELECT COUNT(*) FROM documents WHERE shadowed=1", [], |r| {
            r.get(0)
        })
        .unwrap_or(0);

    // explicit revision: a newer atom declaring `supersedes` hides the older id
    {
        let mut stmt = conn.prepare("SELECT meta FROM documents").unwrap();
        let metas: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        for meta_text in metas {
            let meta: Value = serde_json::from_str(&meta_text).unwrap_or(json!({}));
            let old_ref = model::get_string(&meta, "supersedes");
            if old_ref.is_empty() {
                continue;
            }
            let old_id = old_ref
                .rsplit('/')
                .next()
                .unwrap_or("")
                .trim_end_matches(".md")
                .to_string();
            let old_id = version_strip_re().replace_all(&old_id, "").to_string();
            if !old_id.is_empty() && old_id != model::get_string(&meta, "id") {
                conn.execute(
                    "UPDATE documents SET shadowed=1 WHERE doc_id=?1",
                    params![old_id],
                )
                .ok();
                shadowed = conn
                    .query_row("SELECT COUNT(*) FROM documents WHERE shadowed=1", [], |r| {
                        r.get(0)
                    })
                    .unwrap_or(shadowed);
            }
        }
    }

    // computed spawned (inverse of from) — stored only in the index projection
    {
        let mut stmt = conn.prepare("SELECT path, meta FROM documents").unwrap();
        let rows: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        let mut spawned: HashMap<String, std::collections::BTreeSet<String>> = HashMap::new();
        for (_path, meta_text) in &rows {
            let meta: Value = serde_json::from_str(meta_text).unwrap_or(json!({}));
            for parent in meta
                .get("from")
                .map(|v| as_list(Some(v)))
                .unwrap_or_default()
            {
                spawned
                    .entry(parent)
                    .or_default()
                    .insert(model::get_string(&meta, "id"));
            }
        }
        for (path, meta_text) in &rows {
            let mut meta: Value = serde_json::from_str(meta_text).unwrap_or(json!({}));
            let id = model::get_string(&meta, "id");
            let kids: Vec<String> = spawned
                .get(&id)
                .map(|s| s.iter().cloned().collect())
                .unwrap_or_default();
            let current_kids: Vec<String> = meta
                .get("spawned")
                .map(|v| as_list(Some(v)))
                .unwrap_or_default();
            if current_kids != kids {
                if let Value::Object(o) = &mut meta {
                    o.insert(
                        "spawned".into(),
                        Value::Array(kids.into_iter().map(Value::String).collect()),
                    );
                }
                conn.execute(
                    "UPDATE documents SET meta=?1 WHERE path=?2",
                    params![serde_json::to_string(&meta).unwrap(), path],
                )
                .ok();
            }
        }
    }

    // provenance graph: wiki-links + from + links + supersedes + bipartite src edges
    // (typed edges, undirected at query time). Rebuild cleanly so removed edges vanish.
    {
        conn.execute("DELETE FROM links", []).ok();
        let mut stmt = conn
            .prepare("SELECT path, meta, shadowed FROM documents ORDER BY path")
            .unwrap();
        let rows: Vec<(String, String, i64)> = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        let mut id2path: HashMap<String, String> = HashMap::new();
        let mut rel2path: HashMap<String, String> = HashMap::new();
        let mut stem2path: HashMap<String, String> = HashMap::new();
        // Prefer non-shadowed docs when resolving by id/stem; iterate shadowed first so
        // live docs overwrite.
        for pass in [1i64, 0i64] {
            for (path, meta_text, shadowed) in &rows {
                if *shadowed != pass {
                    continue;
                }
                let meta: Value = serde_json::from_str(meta_text).unwrap_or(json!({}));
                let id = model::get_string(&meta, "id");
                if !id.is_empty() {
                    id2path.insert(id, path.clone());
                }
                rel2path.insert(path.trim_end_matches(".md").to_string(), path.clone());
                if let Some(stem) = Path::new(path)
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                {
                    stem2path.insert(stem, path.clone());
                }
            }
        }
        let resolve_target = |raw: &str| -> Option<String> {
            let trimmed = raw.trim();
            let no_ext = trimmed.trim_end_matches(".md");
            if let Some(p) = rel2path.get(no_ext) {
                return Some(p.clone());
            }
            if let Some(p) = id2path.get(no_ext) {
                return Some(p.clone());
            }
            if let Some(p) = stem2path.get(no_ext) {
                return Some(p.clone());
            }
            let norm = normalize_ref(no_ext);
            id2path.get(&norm).or_else(|| stem2path.get(&norm)).cloned()
        };
        for (path, meta_text, _shadowed) in &rows {
            let meta: Value = serde_json::from_str(meta_text).unwrap_or(json!({}));
            let mut targets: Vec<(&'static str, String)> = Vec::new();
            {
                let mut stmt = conn
                    .prepare("SELECT text FROM chunks WHERE doc_path=?1")
                    .unwrap();
                let texts: Vec<String> = stmt
                    .query_map(params![path], |r| r.get::<_, String>(0))
                    .unwrap()
                    .filter_map(Result::ok)
                    .collect();
                let joined = texts.join(" ");
                for target in crate::verify::extract_wiki_links(&joined) {
                    targets.push(("wiki", target));
                }
            }
            for parent in meta
                .get("from")
                .map(|v| as_list(Some(v)))
                .unwrap_or_default()
            {
                targets.push(("from", parent));
            }
            for linked in meta
                .get("links")
                .map(|v| as_list(Some(v)))
                .unwrap_or_default()
            {
                targets.push(("link", linked));
            }
            let sup = model::get_string(&meta, "supersedes");
            if !sup.is_empty() {
                targets.push(("supersedes", sup));
            }
            for (kind, target) in targets {
                if let Some(dst) = resolve_target(&target) {
                    if dst != *path {
                        conn.execute(
                            "INSERT OR IGNORE INTO links(src, dst, kind) VALUES (?1,?2,?3)",
                            params![path, dst, kind],
                        )
                        .ok();
                    }
                }
            }
            for src_entry in meta
                .get("src")
                .map(|v| as_list(Some(v)))
                .unwrap_or_default()
            {
                let prov = crate::verify::normalize_src_key(&src_entry);
                if !prov.is_empty() && prov != *path {
                    conn.execute(
                        "INSERT OR IGNORE INTO links(src, dst, kind) VALUES (?1,?2,'src')",
                        params![path, prov],
                    )
                    .ok();
                }
            }
        }
    }

    // full-text: porter (Latin morphology) + trigram (Cyrillic and substring recall)
    conn.execute_batch(
        "DROP TABLE IF EXISTS chunks_fts;
         CREATE VIRTUAL TABLE chunks_fts USING fts5(text, tokenize='porter unicode61');",
    )
    .unwrap();
    {
        let mut stmt = conn
            .prepare("SELECT id, text FROM chunks ORDER BY id")
            .unwrap();
        let rows: Vec<(i64, String)> = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        for (cid, text) in rows {
            conn.execute(
                "INSERT INTO chunks_fts(rowid, text) VALUES (?1,?2)",
                params![cid, text],
            )
            .unwrap();
        }
    }
    let tri = has_trigram(&conn);
    if tri {
        conn.execute_batch(
            "DROP TABLE IF EXISTS chunks_fts_tri;
             CREATE VIRTUAL TABLE chunks_fts_tri USING fts5(text, tokenize='trigram');",
        )
        .unwrap();
        let mut stmt = conn
            .prepare("SELECT id, text FROM chunks ORDER BY id")
            .unwrap();
        let rows: Vec<(i64, String)> = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        for (cid, text) in rows {
            conn.execute(
                "INSERT INTO chunks_fts_tri(rowid, text) VALUES (?1,?2)",
                params![cid, text],
            )
            .unwrap();
        }
    }

    // plugin cards: configuration, indexed separately, never memory hits
    index_cards(root, &conn, tri);

    let (n_embeddings, embed_warnings) = if want_embed {
        embed_chunks(&conn, &cfg, &prev_meta)
    } else {
        conn.execute(
            "DELETE FROM chunk_vectors WHERE chunk_id NOT IN (SELECT id FROM chunks)",
            [],
        )
        .ok();
        let existing: i64 = conn
            .query_row("SELECT COUNT(*) FROM chunk_vectors", [], |r| r.get(0))
            .unwrap_or(0);
        if existing == 0 {
            conn.execute(
                "DELETE FROM index_meta WHERE key IN ('embedding_model', 'embedding_dim')",
                [],
            )
            .ok();
        }
        (existing, Vec::new())
    };
    for msg in embed_warnings {
        push_warn(&mut output, &msg);
    }

    for (key, value) in [
        ("index_version", crate::VERSION.to_string()),
        ("chunker", chunker_id.into()),
        ("registry_hash", reg.hash.clone()),
        ("fts_trigram", if tri { "1".into() } else { "0".into() }),
    ] {
        conn.execute(
            "INSERT INTO index_meta VALUES (?1,?2) ON CONFLICT(key) DO UPDATE SET value=?2",
            params![key, value],
        )
        .unwrap();
    }
    let removed = deleted.len();
    let rejected_note = if rejected > 0 {
        format!(", {} rejected", rejected)
    } else {
        String::new()
    };
    output.push_str(&format!(
        "indexed: {} atoms{}, {} changed, {} removed, {} chunks, {} embeddings, {} shadowed version(s)\n",
        current.len(),
        rejected_note,
        changed.len(),
        removed,
        n_chunks,
        n_embeddings,
        shadowed
    ));
    if !tri {
        push_warn(
            &mut output,
            "SQLite without trigram tokenizer — Cyrillic recall falls back to exact forms",
        );
    }
    output
}

/// Full index build (CLI entrypoint).
pub fn cmd_index(root: &Path, want_embed: bool, include: &[String]) {
    print!("{}", index_vault(root, want_embed, include));
}

fn embed_chunks(
    conn: &Connection,
    cfg: &config::Config,
    prev_meta: &HashMap<String, String>,
) -> (i64, Vec<String>) {
    const BATCH_SIZE: usize = 32;
    let mut warnings: Vec<String> = Vec::new();
    let Some(embedder) = Embedder::from_env_and_config(cfg) else {
        let reason = if std::env::var_os("OPENAI_API_KEY").is_some() && !cfg.allow_cloud_embed {
            "cloud embeddings disabled by config (allow_cloud_embed: false)"
        } else {
            "no embedding provider configured (set SB_EMBED_URL for Ollama or OPENAI_API_KEY for OpenAI)"
        };
        warnings.push(format!("{} -> FTS-only", reason));
        conn.execute("DELETE FROM chunk_vectors", []).ok();
        conn.execute(
            "DELETE FROM index_meta WHERE key IN ('embedding_model', 'embedding_dim')",
            [],
        )
        .ok();
        return (0, warnings);
    };

    let prev_model = prev_meta.get("embedding_model").map(String::as_str);
    if prev_model != Some(embedder.model.as_str()) {
        conn.execute("DELETE FROM chunk_vectors", []).ok();
    }

    let rows: Vec<(i64, String, String)> = conn
        .prepare(
            "SELECT c.id, c.text, d.meta FROM chunks c \
             JOIN documents d ON d.path = c.doc_path ORDER BY c.id",
        )
        .map(|mut stmt| {
            stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map(|it| it.filter_map(Result::ok).collect())
            .unwrap_or_default()
        })
        .unwrap_or_default();

    let mut skipped_local = 0usize;
    let mut to_embed: Vec<(i64, String, String)> = Vec::new();
    let mut cached: Vec<(i64, i64, Vec<u8>)> = Vec::new();
    for (cid, text, meta_json) in rows {
        let meta = meta_of(&meta_json);
        if embedder.is_cloud && model::truthy(meta.get("local")) {
            skipped_local += 1;
            conn.execute("DELETE FROM chunk_vectors WHERE chunk_id=?1", params![cid])
                .ok();
            continue;
        }
        let key = chunk_hash(&embedder.model, &text);
        let hit: Option<(i64, Vec<u8>)> = conn
            .query_row(
                "SELECT dim, vec FROM vec_cache WHERE key=?1 AND model=?2",
                params![key, embedder.model],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?)),
            )
            .ok();
        if let Some((dim, blob)) = hit {
            cached.push((cid, dim, blob));
        } else {
            to_embed.push((cid, key, text));
        }
    }

    let mut freshly_embedded: Vec<(i64, i64, Vec<u8>)> = Vec::new();
    for chunk in to_embed.chunks(BATCH_SIZE) {
        let texts: Vec<String> = chunk.iter().map(|(_, _, t)| t.clone()).collect();
        match embedder.embed_batch(&texts) {
            Ok(vectors) => {
                for ((cid, key, _), vec) in chunk.iter().zip(vectors) {
                    let dim = vec.len() as i64;
                    let blob = encode_vec(&vec);
                    conn.execute(
                        "INSERT INTO vec_cache(key, model, dim, vec) VALUES (?1,?2,?3,?4) \
                         ON CONFLICT(key) DO UPDATE SET model=?2, dim=?3, vec=?4",
                        params![key, embedder.model, dim, blob],
                    )
                    .ok();
                    freshly_embedded.push((*cid, dim, blob));
                }
            }
            Err(err) => {
                warnings.push(format!("embedding failed ({}) -> FTS-only", err));
                conn.execute("DELETE FROM chunk_vectors", []).ok();
                conn.execute(
                    "DELETE FROM index_meta WHERE key IN ('embedding_model', 'embedding_dim')",
                    [],
                )
                .ok();
                return (0, warnings);
            }
        }
    }

    let all: Vec<(i64, i64, Vec<u8>)> = cached.into_iter().chain(freshly_embedded).collect();
    if all.is_empty() {
        conn.execute("DELETE FROM chunk_vectors", []).ok();
        conn.execute(
            "DELETE FROM index_meta WHERE key IN ('embedding_model', 'embedding_dim')",
            [],
        )
        .ok();
        if skipped_local > 0 {
            warnings.push(format!(
                "local gate skipped {} chunk(s) for cloud provider '{}'",
                skipped_local, embedder.provider
            ));
        }
        return (0, warnings);
    }

    let dim = all[0].1;
    if all.iter().any(|(_, d, _)| *d != dim) {
        warnings
            .push("embedding dimension mismatch detected -> clearing vectors (FTS-only)".into());
        conn.execute("DELETE FROM chunk_vectors", []).ok();
        conn.execute(
            "DELETE FROM index_meta WHERE key IN ('embedding_model', 'embedding_dim')",
            [],
        )
        .ok();
        return (0, warnings);
    }

    // Replace chunk_vectors cleanly so removed/local-gated chunks never linger
    // and different models/dimensions are never mixed.
    conn.execute("DELETE FROM chunk_vectors", []).ok();
    for (cid, d, blob) in &all {
        conn.execute(
            "INSERT INTO chunk_vectors(chunk_id, model, dim, vec) VALUES (?1,?2,?3,?4)",
            params![cid, embedder.model, d, blob],
        )
        .unwrap();
    }
    for (k, v) in [
        ("embedding_model", embedder.model.clone()),
        ("embedding_dim", dim.to_string()),
    ] {
        conn.execute(
            "INSERT INTO index_meta VALUES (?1,?2) ON CONFLICT(key) DO UPDATE SET value=?2",
            params![k, v],
        )
        .unwrap();
    }
    if skipped_local > 0 {
        warnings.push(format!(
            "local gate skipped {} chunk(s) for cloud provider '{}'",
            skipped_local, embedder.provider
        ));
    }
    (all.len() as i64, warnings)
}

fn index_cards(root: &Path, conn: &Connection, tri: bool) {
    conn.execute("DELETE FROM cards", []).ok();
    let plugins = root.join("plugins");
    let mut paths: Vec<PathBuf> = Vec::new();
    if plugins.is_dir() {
        crate::model::walk_all(&plugins, &mut |p| {
            if p.file_name().map(|n| n == "card.md").unwrap_or(false) {
                paths.push(p.to_path_buf());
            }
        });
    }
    paths.sort();
    let mut rows: Vec<(String, String, String, String, String, String)> = Vec::new();
    for path in paths {
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let Ok(text) = read_text(&path) else { continue };
        let Ok((meta, body)) = parse(&text) else {
            continue;
        };
        if model::get_str(&meta, "type") != Some("domain-card") {
            continue;
        }
        let domains = json!(as_list(meta.get("domains"))).to_string();
        rows.push((
            rel,
            sha256_file(&path).unwrap_or_default(),
            model::get_string(&meta, "name"),
            domains,
            serde_json::to_string(&meta).unwrap_or_default(),
            body,
        ));
    }
    for (rowid, (rel, hash, name, domains, meta, text)) in rows.iter().enumerate() {
        conn.execute(
            "INSERT INTO cards(rowid, path, hash, name, domains, meta, text) \
             VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![(rowid + 1) as i64, rel, hash, name, domains, meta, text],
        )
        .unwrap();
    }
    conn.execute_batch(
        "DROP TABLE IF EXISTS cards_fts;
         CREATE VIRTUAL TABLE cards_fts USING fts5(text, tokenize='porter unicode61');",
    )
    .unwrap();
    for (i, (_rel, _hash, name, _d, _m, text)) in rows.iter().enumerate() {
        conn.execute(
            "INSERT INTO cards_fts(rowid, text) VALUES (?1,?2)",
            params![(i + 1) as i64, format!("{}\n{}", name, text)],
        )
        .unwrap();
    }
    if tri {
        conn.execute_batch(
            "DROP TABLE IF EXISTS cards_fts_tri;
             CREATE VIRTUAL TABLE cards_fts_tri USING fts5(text, tokenize='trigram');",
        )
        .unwrap();
        for (i, (_rel, _hash, name, _d, _m, text)) in rows.iter().enumerate() {
            conn.execute(
                "INSERT INTO cards_fts_tri(rowid, text) VALUES (?1,?2)",
                params![(i + 1) as i64, format!("{}\n{}", name, text)],
            )
            .unwrap();
        }
    }
}

pub fn meta_of(meta_text: &str) -> Value {
    serde_json::from_str(meta_text).unwrap_or_else(|_| Value::Object(Map::new()))
}
