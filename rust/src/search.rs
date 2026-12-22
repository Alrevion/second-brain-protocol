//! Hybrid retrieval and the loop gates.
//!
//! Two ranked FTS channels (porter + trigram) fused by RRF; a bounded additive
//! link-graph boost that hubs cannot win; validity penalties; trust filters
//! (local, scope); and the L0 gate with the applicability contract.

use crate::config;
use crate::embed::{cosine_similarity, decode_vec, Embedder};
use crate::frontmatter::as_list;
use crate::model;
use crate::store::{open_index_readonly, open_state};
use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::Path;

pub const RRF_K: f64 = 60.0;
pub const GRAPH_DECAY: f64 = 0.3;
pub const EXPIRE_PENALTY: f64 = 0.5;
pub const FTS_TOP_K: usize = 50;
pub const SEED_TOP: usize = 8;

pub fn tokens(query: &str, min_len: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for ch in query.to_lowercase().chars() {
        if ch.is_alphanumeric() || ch == '_' {
            current.push(ch);
        } else if !current.is_empty() {
            if current.chars().count() >= min_len {
                out.push(std::mem::take(&mut current));
            }
            current.clear();
        }
    }
    if !current.is_empty() && current.chars().count() >= min_len {
        out.push(current);
    }
    out
}

fn run_expr(
    conn: &Connection,
    table: &str,
    expr: &str,
    seen: &mut std::collections::HashSet<i64>,
    ordered: &mut Vec<i64>,
) {
    let sql = format!(
        "SELECT rowid FROM {} WHERE {} MATCH ?1 ORDER BY bm25({}) LIMIT {}",
        table, table, table, FTS_TOP_K
    );
    let mut rows: Vec<i64> = Vec::new();
    if let Ok(mut stmt) = conn.prepare(&sql) {
        if let Ok(mapped) = stmt.query_map(params![expr], |r| r.get::<_, i64>(0)) {
            for item in mapped.flatten() {
                rows.push(item);
            }
        }
    }
    for rowid in rows {
        if seen.insert(rowid) {
            ordered.push(rowid);
        }
    }
}

fn fts_rows(conn: &Connection, table: &str, query: &str, min_len: usize) -> Vec<i64> {
    let toks = tokens(query, min_len);
    if toks.is_empty() {
        return Vec::new();
    }
    let mut ordered: Vec<i64> = Vec::new();
    let mut seen: std::collections::HashSet<i64> = std::collections::HashSet::new();
    let and: Vec<String> = toks.iter().map(|t| format!("\"{}\"", t)).collect();
    run_expr(conn, table, &and.join(" AND "), &mut seen, &mut ordered);
    if ordered.len() < 10 {
        let or: Vec<String> = toks.iter().map(|t| format!("\"{}\"", t)).collect();
        run_expr(conn, table, &or.join(" OR "), &mut seen, &mut ordered);
    }
    ordered.truncate(FTS_TOP_K);
    ordered
}

fn has_cyrillic(text: &str) -> bool {
    text.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c))
}

fn table_exists(conn: &Connection, name: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE name=?1",
        params![name],
        |_| Ok(()),
    )
    .is_ok()
}

#[derive(Default)]
pub struct SearchOpts<'a> {
    pub limit: usize,
    pub filters: HashMap<&'a str, String>,
    pub history: bool,
    pub env: Map<String, Value>,
    pub params: Map<String, Value>,
    pub scope: String,
    pub session_local: bool,
    pub l0_only: bool,
    pub include_cards: bool,
    pub verified_only: bool,
    pub unverified_only: bool,
}

pub struct Outcome {
    pub results: Vec<(f64, Value, Vec<String>, String, String)>,
    pub cards: Vec<(String, String, String)>,
    pub total: usize,
    pub vector: bool,
}

pub fn scope_allows(atom_scope: &str, session: &str) -> bool {
    let scope = if atom_scope.is_empty() {
        "work"
    } else {
        atom_scope
    };
    if session == "all" {
        return true;
    }
    if scope == "work" {
        return true;
    }
    if scope == "private" {
        return session == "private" || session == "all";
    }
    if let Some(client) = scope.strip_prefix("client:") {
        let _ = client;
        return session == scope || session == "all";
    }
    false
}

pub fn session_scope(value: &str) -> Result<String, String> {
    let value = if value.is_empty() { "work" } else { value };
    if matches!(value, "work" | "private" | "all") || value.starts_with("client:") {
        return Ok(value.to_string());
    }
    Err(format!(
        "bad --scope '{}' (work | private | client:<id> | all)",
        value
    ))
}

/// boost(d) = 0.3 × max_seed_score(edge) / log2(2 + degree(d)), capped.
pub fn graph_boost(conn: &Connection, scores: &HashMap<String, f64>) -> HashMap<String, f64> {
    let mut boosts: HashMap<String, f64> = HashMap::new();
    let edges: Vec<(String, String)> = match conn.prepare("SELECT src, dst FROM links") {
        Ok(mut stmt) => {
            let unique: std::collections::BTreeSet<(String, String)> = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map(|rows| rows.filter_map(Result::ok).collect())
                .unwrap_or_default();
            unique.into_iter().collect()
        }
        Err(_) => return boosts,
    };
    if edges.is_empty() {
        return boosts;
    }
    let mut ranked: Vec<(&String, &f64)> = scores.iter().collect();
    ranked.sort_by(|a, b| b.1.partial_cmp(a.1).unwrap_or(std::cmp::Ordering::Equal));
    let seeds: HashMap<String, f64> = ranked
        .into_iter()
        .take(SEED_TOP)
        .map(|(k, v)| (k.clone(), *v))
        .collect();
    if seeds.is_empty() {
        return boosts;
    }
    let mut degree: HashMap<&str, i64> = HashMap::new();
    for (src, dst) in &edges {
        *degree.entry(src.as_str()).or_default() += 1;
        *degree.entry(dst.as_str()).or_default() += 1;
    }
    for (src, dst) in &edges {
        for (seed, other) in [(src, dst), (dst, src)] {
            let Some(seed_score) = seeds.get(seed) else {
                continue;
            };
            let deg = degree.get(other.as_str()).copied().unwrap_or(1);
            let value = GRAPH_DECAY * seed_score / ((2.0 + deg as f64).log2());
            let entry = boosts.entry(other.clone()).or_default();
            if value > *entry {
                *entry = value;
            }
        }
    }
    let cap = GRAPH_DECAY * seeds.values().cloned().fold(0.0_f64, f64::max);
    boosts.into_iter().map(|(k, v)| (k, v.min(cap))).collect()
}

pub fn atom_flags(atom: &Value, env: &Map<String, Value>, today: &str) -> (Vec<String>, f64) {
    let mut flags: Vec<String> = Vec::new();
    let mut factor = 1.0;
    let stability = model::get_string(atom, "stability");
    let recheck = model::get_string(atom, "recheck");
    if stability == "volatile" && !recheck.is_empty() && recheck.as_str() < today {
        flags.push("EXPIRED".into());
        factor *= EXPIRE_PENALTY;
    }
    if stability == "env-bound" && !env.is_empty() {
        let fingerprint = atom
            .get("env")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let drift: Vec<String> = fingerprint
            .iter()
            .filter(|(k, fv)| {
                env.get(*k)
                    .map(|ev| model::json_str(ev) != model::json_str(fv))
                    .unwrap_or(false)
            })
            .map(|(k, _)| k.clone())
            .collect();
        if !drift.is_empty() {
            flags.push(format!("ENV_DRIFT:{}", drift.join(",")));
            factor *= EXPIRE_PENALTY;
        }
    }
    if model::get_string(atom, "verdict") == "degraded" {
        flags.push("DEGRADED".into());
    }
    (flags, factor)
}

pub fn search(root: &Path, query: &str, opts: &SearchOpts) -> Result<Outcome, String> {
    if opts.verified_only && opts.unverified_only {
        return Err("cannot set both verified_only and unverified_only".into());
    }
    let conn = open_index_readonly(root)?;
    let session = session_scope(&opts.scope)?;
    let today = crate::util::today_iso();

    let mut chunk_scores: HashMap<i64, f64> = HashMap::new();
    let mut ranked_lists: Vec<(&str, usize)> = vec![("chunks_fts", 1)];
    if table_exists(&conn, "chunks_fts_tri") {
        ranked_lists.push(("chunks_fts_tri", 3));
    }
    for (table, min_len) in &ranked_lists {
        for (rank, cid) in fts_rows(&conn, table, query, *min_len)
            .into_iter()
            .enumerate()
        {
            *chunk_scores.entry(cid).or_default() += 1.0 / (RRF_K + rank as f64 + 1.0);
        }
    }

    let vector = run_vector_channel(root, &conn, query, &mut chunk_scores);

    let mut results: HashMap<String, (f64, Value, Vec<String>, String, String)> = HashMap::new();
    for (cid, score) in &chunk_scores {
        let row = conn
            .query_row(
                "SELECT d.path, d.title, d.meta, d.shadowed FROM chunks c \
                 JOIN documents d ON d.path = c.doc_path WHERE c.id = ?1",
                params![cid],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                },
            )
            .ok();
        let Some((path, title, meta_json, shadowed)) = row else {
            continue;
        };
        let mut atom: Value = serde_json::from_str(&meta_json).unwrap_or(json!({}));
        if let Value::Object(o) = &mut atom {
            o.insert("shadowed".into(), Value::Bool(shadowed != 0));
        }
        if shadowed != 0 && !opts.history {
            continue;
        }
        if !scope_allows(model::get_str(&atom, "scope").unwrap_or("work"), &session) {
            continue;
        }
        if model::truthy(atom.get("local")) && !opts.session_local {
            continue;
        }
        let mut filtered = false;
        for (field, want) in &opts.filters {
            if want.is_empty() {
                continue;
            }
            let got = model::get_string(&atom, field).to_lowercase();
            if got != want.to_lowercase() {
                filtered = true;
                break;
            }
        }
        if filtered {
            continue;
        }
        let (flags, factor) = atom_flags(&atom, &opts.env, &today);
        let mut flags = flags;
        if shadowed != 0 {
            flags.push("SHADOWED".into());
        }
        if opts.l0_only && !model::l0_blockers(&atom, &opts.params, &opts.env, &today).is_empty() {
            continue;
        }
        let is_verified = model::get_string(&atom, "cls") == "verified";
        if opts.verified_only && !is_verified {
            continue;
        }
        if opts.unverified_only && is_verified {
            continue;
        }
        let entry = results.entry(path.clone()).or_insert((
            0.0,
            atom.clone(),
            flags.clone(),
            title.clone(),
            path.clone(),
        ));
        let adjusted = score * factor;
        if adjusted > entry.0 {
            *entry = (adjusted, atom, flags, title, path);
        }
    }

    let scores: HashMap<String, f64> = results.iter().map(|(k, v)| (k.clone(), v.0)).collect();
    let boosts = graph_boost(&conn, &scores);
    let mut ranked: Vec<(f64, Value, Vec<String>, String, String)> = results
        .into_values()
        .map(|(score, atom, flags, title, path)| {
            (
                score + boosts.get(&path).copied().unwrap_or(0.0),
                atom,
                flags,
                title,
                path,
            )
        })
        .collect();
    ranked.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let total = ranked.len();
    let cards = if opts.include_cards {
        search_cards(&conn, query)
    } else {
        Vec::new()
    };
    ranked.truncate(opts.limit);
    Ok(Outcome {
        results: ranked,
        cards,
        total,
        vector,
    })
}

fn run_vector_channel(
    root: &Path,
    conn: &Connection,
    query: &str,
    chunk_scores: &mut HashMap<i64, f64>,
) -> bool {
    if query.trim().is_empty() || !table_exists(conn, "chunk_vectors") {
        return false;
    }
    let meta: HashMap<String, String> = conn
        .prepare("SELECT key, value FROM index_meta")
        .map(|mut stmt| {
            stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map(|rows| rows.filter_map(Result::ok).collect())
                .unwrap_or_default()
        })
        .unwrap_or_default();
    let Some(indexed_model) = meta.get("embedding_model") else {
        return false;
    };
    let Some(indexed_dim) = meta
        .get("embedding_dim")
        .and_then(|s| s.parse::<i64>().ok())
    else {
        return false;
    };
    let rows: Vec<(i64, Vec<u8>)> = conn
        .prepare("SELECT chunk_id, vec FROM chunk_vectors WHERE model=?1 AND dim=?2")
        .map(|mut stmt| {
            stmt.query_map(params![indexed_model, indexed_dim], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?))
            })
            .map(|it| it.filter_map(Result::ok).collect())
            .unwrap_or_default()
        })
        .unwrap_or_default();
    if rows.is_empty() {
        return false;
    }
    let cfg = config::load(root);
    let Some(embedder) = Embedder::from_env_and_config(&cfg) else {
        return false;
    };
    if &embedder.model != indexed_model {
        eprintln!(
            "WARN vector channel skipped: provider model '{}' != indexed '{}' (re-run `sb index . --embed`)",
            embedder.model, indexed_model
        );
        return false;
    }
    let query_vec = match embedder.embed_one(query) {
        Ok(v) if v.len() as i64 == indexed_dim => v,
        Ok(v) => {
            eprintln!(
                "WARN vector channel skipped: query dim {} != indexed dim {}",
                v.len(),
                indexed_dim
            );
            return false;
        }
        Err(err) => {
            eprintln!("WARN vector channel failed ({}) -> FTS fallback", err);
            return false;
        }
    };
    let mut scored: Vec<(i64, f32)> = rows
        .into_iter()
        .map(|(cid, blob)| {
            let v = decode_vec(&blob);
            (cid, cosine_similarity(&query_vec, &v))
        })
        .collect();
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    for (rank, (cid, _sim)) in scored.into_iter().take(FTS_TOP_K).enumerate() {
        *chunk_scores.entry(cid).or_default() += 1.0 / (RRF_K + rank as f64 + 1.0);
    }
    true
}

fn search_cards(conn: &Connection, query: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for table in ["cards_fts", "cards_fts_tri"] {
        if !table_exists(conn, table) {
            continue;
        }
        for cid in fts_rows(
            conn,
            table,
            query,
            if table.ends_with("_tri") { 3 } else { 1 },
        ) {
            if let Ok(row) = conn.query_row(
                "SELECT path, name, domains FROM cards WHERE rowid=?1",
                params![cid],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            ) {
                out.push(row);
            }
        }
    }
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

pub fn format_hit(index: usize, atom: &Value, flags: &[String], title: &str) -> String {
    let dash = || "-".to_string();
    let or_dash = |key: &str| {
        let v = model::get_string(atom, key);
        if v.is_empty() {
            dash()
        } else {
            v
        }
    };
    let conf_text = match atom.get("conf") {
        Some(Value::Number(n)) => format!("{}", n.as_f64().unwrap_or(0.0)),
        _ => dash(),
    };
    let flag_text = if flags.is_empty() {
        dash()
    } else {
        flags.join(",")
    };
    format!(
        "{}. {} | {} | {} | {} | {} | {} | {}",
        index,
        or_dash("id"),
        or_dash("cls"),
        or_dash("depth"),
        or_dash("verdict"),
        conf_text,
        flag_text,
        title
    )
}

pub fn resolve(conn: &Connection, reference: &str) -> Option<String> {
    // by exact path
    let hit_path = conn
        .query_row(
            "SELECT path FROM documents WHERE path=?1",
            params![reference],
            |r| r.get::<_, String>(0),
        )
        .ok();
    if hit_path.is_some() {
        return hit_path;
    }
    // by id (highest version wins); a path suffix match is last resort
    let by_id = conn
        .query_row(
            "SELECT path FROM documents WHERE doc_id=?1 ORDER BY version DESC LIMIT 1",
            params![reference],
            |r| r.get::<_, String>(0),
        )
        .ok();
    if by_id.is_some() {
        return by_id;
    }
    let mut stmt = conn
        .prepare("SELECT path FROM documents ORDER BY path")
        .ok()?;
    let paths: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .ok()?
        .filter_map(Result::ok)
        .collect();
    for path in &paths {
        let stem = Path::new(path)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string());
        if stem.as_deref() == Some(reference) {
            return Some(path.clone());
        }
    }
    None
}

pub fn neighbors(
    root: &Path,
    reference: &str,
    depth: usize,
    kind_filter: Option<&str>,
    scope: &str,
    session_local: bool,
) -> Result<String, String> {
    let conn = open_index_readonly(root)?;
    let session = session_scope(scope)?;
    if let Some(k) = kind_filter {
        if !matches!(k, "wiki" | "from" | "supersedes" | "link" | "src") {
            return Err(format!(
                "bad --kind '{}' (wiki | from | supersedes | link | src)",
                k
            ));
        }
    }
    let prov_start = {
        let key = crate::verify::normalize_src_key(reference);
        if key.is_empty() {
            None
        } else {
            let exists = conn
                .query_row(
                    "SELECT 1 FROM links WHERE dst=?1 AND kind='src' LIMIT 1",
                    params![key],
                    |_| Ok(()),
                )
                .is_ok();
            if exists {
                Some(key)
            } else {
                None
            }
        }
    };
    let start = if let Some(p) = resolve(&conn, reference) {
        p
    } else if let Some(p) = prov_start.clone() {
        p
    } else {
        return Err(format!("no atom matching '{}' — run `sb index`", reference));
    };
    let is_prov_start = prov_start.as_deref() == Some(start.as_str())
        && conn
            .query_row(
                "SELECT 1 FROM documents WHERE path=?1",
                params![start],
                |_| Ok(()),
            )
            .is_err();
    let doc_meta = |path: &str| -> Option<(String, String, bool, String)> {
        let meta_json: String = conn
            .query_row(
                "SELECT meta FROM documents WHERE path=?1",
                params![path],
                |r| r.get(0),
            )
            .ok()?;
        let atom: Value = serde_json::from_str(&meta_json).unwrap_or(json!({}));
        let id = model::get_string(&atom, "id");
        let cls = model::get_string(&atom, "cls");
        let is_local = model::truthy(atom.get("local"));
        let sc = model::get_str(&atom, "scope").unwrap_or("work").to_string();
        Some((id, cls, is_local, sc))
    };
    let start_id = if is_prov_start {
        start.clone()
    } else {
        let Some((sid, _, start_local, start_scope)) = doc_meta(&start) else {
            return Err(format!("no atom matching '{}' — run `sb index`", reference));
        };
        if start_local && !session_local {
            return Err(format!(
                "atom '{}' is local-only — run in a local session",
                reference
            ));
        }
        if !scope_allows(&start_scope, &session) {
            return Err(format!(
                "atom '{}' is outside this session's scope",
                reference
            ));
        }
        sid
    };

    let edges: Vec<(String, String, String)> = conn
        .prepare("SELECT src, dst, kind FROM links ORDER BY src, dst, kind")
        .map(|mut stmt| {
            stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map(|rows| rows.filter_map(Result::ok).collect())
            .unwrap_or_default()
        })
        .unwrap_or_default();

    let max_depth = depth.clamp(1, 5);
    let mut visited: std::collections::HashSet<String> = std::collections::HashSet::new();
    visited.insert(start.clone());
    let start_path = start.clone();
    let mut frontier: std::collections::VecDeque<(String, usize)> =
        std::collections::VecDeque::from([(start, 0)]);
    let mut found: Vec<(usize, &'static str, String, String, String, String)> = Vec::new();
    let mut seen_edges: std::collections::HashSet<(String, &'static str, String)> =
        std::collections::HashSet::new();

    while let Some((cur, hop)) = frontier.pop_front() {
        if hop >= max_depth {
            continue;
        }
        let next_hop = hop + 1;
        for (src, dst, kind) in &edges {
            if let Some(want) = kind_filter {
                if kind != want {
                    continue;
                }
            }
            let (dir, other) = if src == &cur {
                ("out", dst)
            } else if dst == &cur {
                ("in", src)
            } else {
                continue;
            };
            if other == &start_path {
                continue;
            }
            let (nid, cls) = if kind == "src" && dir == "out" {
                (other.clone(), "provenance".to_string())
            } else {
                let Some((nid, cls, is_local, sc)) = doc_meta(other) else {
                    continue;
                };
                if (is_local && !session_local) || !scope_allows(&sc, &session) {
                    continue;
                }
                (nid, cls)
            };
            if seen_edges.insert((other.clone(), dir, kind.clone())) {
                found.push((next_hop, dir, kind.clone(), nid, cls, other.clone()));
            }
            if visited.insert(other.clone()) {
                frontier.push_back((other.clone(), next_hop));
            }
        }
    }

    if found.is_empty() {
        return Ok(format!(
            "no neighbors for {} (depth={}, kind={})",
            start_id,
            max_depth,
            kind_filter.unwrap_or("any")
        ));
    }
    let mut lines = vec![format!(
        "neighbors of {} (depth={}, kind={}):",
        start_id,
        max_depth,
        kind_filter.unwrap_or("any")
    )];
    for (hop, dir, kind, nid, cls, path) in found {
        lines.push(format!(
            "  h{} {:<3} [{}] {} | {} | {}",
            hop, dir, kind, nid, cls, path
        ));
    }
    Ok(lines.join("\n"))
}

/// SpannerCG-style reverse dependency / blast-radius view over incoming
/// `links(src, dst, kind)` edges: shows which atoms depend on `reference`
/// (and which verified protocols need re-validation if it changes or expires).
pub fn impact(
    root: &Path,
    reference: &str,
    max_depth: usize,
    scope: &str,
    session_local: bool,
) -> Result<String, String> {
    let conn = open_index_readonly(root)?;
    let session = session_scope(scope)?;
    let depth = max_depth.clamp(1, 5);
    let (start_path, start_id) = if let Some(p) = resolve(&conn, reference) {
        let start_meta_json: String = conn
            .query_row(
                "SELECT meta FROM documents WHERE path=?1",
                params![p],
                |r| r.get(0),
            )
            .map_err(|_| format!("no atom matching '{}' — run `sb index`", reference))?;
        let start_atom: Value = serde_json::from_str(&start_meta_json).unwrap_or(json!({}));
        if model::truthy(start_atom.get("local")) && !session_local {
            return Err(format!(
                "atom '{}' is local-only — run in a local session",
                reference
            ));
        }
        if !scope_allows(
            model::get_str(&start_atom, "scope").unwrap_or("work"),
            &session,
        ) {
            return Err(format!(
                "atom '{}' is outside this session's scope",
                reference
            ));
        }
        let sid = model::get_string(&start_atom, "id");
        (p, sid)
    } else {
        let key = crate::verify::normalize_src_key(reference);
        let is_prov = !key.is_empty()
            && conn
                .query_row(
                    "SELECT 1 FROM links WHERE dst=?1 AND kind='src' LIMIT 1",
                    params![key],
                    |_| Ok(()),
                )
                .is_ok();
        if is_prov {
            (key.clone(), key)
        } else {
            return Err(format!("no atom matching '{}' — run `sb index`", reference));
        }
    };
    let edges: Vec<(String, String, String)> =
        match conn.prepare("SELECT src, dst, kind FROM links") {
            Ok(mut stmt) => stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .map(|it| it.filter_map(Result::ok).collect())
                .unwrap_or_default(),
            Err(_) => Vec::new(),
        };
    let load_doc = |p: &str| -> Option<(Value, String)> {
        conn.query_row(
            "SELECT meta, title FROM documents WHERE path=?1",
            params![p],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .ok()
        .map(|(mj, title)| (serde_json::from_str(&mj).unwrap_or(json!({})), title))
    };

    let mut visited = std::collections::HashSet::new();
    visited.insert(start_path.clone());
    let mut frontier = std::collections::VecDeque::new();
    frontier.push_back((start_path.clone(), 0usize));
    let mut order: Vec<String> = Vec::new();
    let mut by_dep: HashMap<String, (usize, std::collections::BTreeSet<String>, Value, String)> =
        HashMap::new();
    let mut superseded_by: Vec<String> = Vec::new();

    while let Some((cur, hop)) = frontier.pop_front() {
        if hop >= depth {
            continue;
        }
        let next_hop = hop + 1;
        for (src, dst, kind) in &edges {
            if dst != &cur || src == &start_path {
                continue;
            }
            let Some((atom, title)) = load_doc(src) else {
                continue;
            };
            if (model::truthy(atom.get("local")) && !session_local)
                || !scope_allows(model::get_str(&atom, "scope").unwrap_or("work"), &session)
            {
                continue;
            }
            if hop == 0 && kind == "supersedes" {
                let sid = model::get_string(&atom, "id");
                if !superseded_by.contains(&sid) {
                    superseded_by.push(sid);
                }
            }
            if let Some(entry) = by_dep.get_mut(src) {
                if next_hop < entry.0 {
                    entry.0 = next_hop;
                }
                entry.1.insert(kind.clone());
            } else {
                order.push(src.clone());
                let mut kinds = std::collections::BTreeSet::new();
                kinds.insert(kind.clone());
                by_dep.insert(src.clone(), (next_hop, kinds, atom, title));
            }
            if visited.insert(src.clone()) {
                frontier.push_back((src.clone(), next_hop));
            }
        }
    }

    if order.is_empty() {
        return Ok(format!(
            "no downstream atoms depend on {} (depth={})",
            start_id, depth
        ));
    }
    let or_dash = |atom: &Value, key: &str| {
        let v = model::get_string(atom, key);
        if v.is_empty() {
            "-".to_string()
        } else {
            v
        }
    };
    let n_ver = order
        .iter()
        .filter(|p| {
            by_dep
                .get(*p)
                .map(|(_, _, atom, _)| model::get_string(atom, "cls") == "verified")
                .unwrap_or(false)
        })
        .count();
    let mut lines = vec![format!(
        "impact of {} (depth={}, {} dependent(s): {} verified, {} unverified):",
        start_id,
        depth,
        order.len(),
        n_ver,
        order.len() - n_ver
    )];
    if !superseded_by.is_empty() {
        lines.push(format!("  superseded by: {}", superseded_by.join(", ")));
    }
    for p in &order {
        let (hop, kinds, atom, title) = &by_dep[p];
        let cls = or_dash(atom, "cls");
        let needs_reval = cls == "verified"
            && kinds
                .iter()
                .any(|k| matches!(k.as_str(), "from" | "wiki" | "link" | "src"));
        let marker = if needs_reval { " ! re-validate" } else { "" };
        let kind_list: Vec<&str> = kinds.iter().map(String::as_str).collect();
        lines.push(format!(
            "  h{} [{}] {} | {} | {} | {} | {} | {}{}",
            hop,
            kind_list.join(", "),
            or_dash(atom, "id"),
            cls,
            or_dash(atom, "stability"),
            or_dash(atom, "status"),
            or_dash(atom, "verdict"),
            title,
            marker
        ));
    }
    Ok(lines.join("\n"))
}

pub fn show(
    root: &Path,
    reference: &str,
    scope: &str,
    session_local: bool,
) -> Result<String, String> {
    let conn = open_index_readonly(root)?;
    let session = session_scope(scope)?;
    let Some(path) = resolve(&conn, reference) else {
        return Err(format!("no atom matching '{}' — run `sb index`", reference));
    };
    let (meta_json, _shadowed): (String, i64) = conn
        .query_row(
            "SELECT meta, shadowed FROM documents WHERE path=?1",
            params![path],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|_| format!("no atom matching '{}' — run `sb index`", reference))?;
    let atom: Value = serde_json::from_str(&meta_json).unwrap_or(json!({}));
    if model::truthy(atom.get("local")) && !session_local {
        return Err(format!(
            "atom '{}' is local-only — run in a local session",
            reference
        ));
    }
    if !scope_allows(model::get_str(&atom, "scope").unwrap_or("work"), &session) {
        return Err(format!(
            "atom '{}' is outside this session's scope",
            reference
        ));
    }
    crate::util::read_text(&root.join(&path)).map_err(|_| format!("cannot read {}", path))
}

pub fn hit(
    root: &Path,
    reference: &str,
    params: &Map<String, Value>,
    env: &Map<String, Value>,
    own: bool,
    scope: &str,
    session_local: bool,
) -> Result<String, String> {
    // Register an L0 exit — only after the gate passes.
    let today = crate::util::today_iso();
    let conn = open_index_readonly(root)?;
    let session = session_scope(scope)?;
    let Some(path) = resolve(&conn, reference) else {
        return Err(format!("no atom matching '{}' — run `sb index`", reference));
    };
    let (meta_json, shadowed): (String, i64) = conn
        .query_row(
            "SELECT meta, shadowed FROM documents WHERE path=?1",
            params![path],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|_| format!("no atom matching '{}' — run `sb index`", reference))?;
    let mut atom: Value = serde_json::from_str(&meta_json).unwrap_or(json!({}));
    if let Value::Object(o) = &mut atom {
        o.insert("shadowed".into(), Value::Bool(shadowed != 0));
    }
    if !scope_allows(model::get_str(&atom, "scope").unwrap_or("work"), &session) {
        return Err("refused: atom is outside this session's scope".into());
    }
    if model::truthy(atom.get("local")) && !session_local {
        return Err("refused: atom is local-only — run in a local session".into());
    }
    if model::truthy(atom.get("shadowed")) {
        return Err("refused: version is shadowed by a newer filing".into());
    }
    let status = model::get_string(&atom, "status");
    if matches!(
        status.as_str(),
        "superseded" | "cancelled" | "archived" | "discarded"
    ) {
        return Err(format!("refused: status is '{}' — no longer valid", status));
    }
    let cls = model::get_string(&atom, "cls");
    if cls == "seed" {
        return Err("refused: seeds never close L0 — promote the seed first".into());
    }

    let label = if model::is_own_record(&cls) {
        if model::get_string(&atom, "type") == "commitment" {
            let due = model::get_string(&atom, "due");
            if !due.is_empty() && due < today {
                return Err(format!("refused: commitment expired on {}", due));
            }
        }
        // own records answer as themselves, labeled — the loop does not re-verify them
        if !own {
            return Err(format!(
                "refused: own-record answer (cls={}) must be labeled — re-run with --own and \
                 cite it as '{}', never as verified",
                cls, cls
            ));
        }
        format!("own-record ({})", cls)
    } else {
        let mut gate_params = params.clone();
        gate_params.insert("__local".into(), Value::Bool(session_local));
        let blockers = model::l0_blockers(&atom, &gate_params, env, &today);
        if !blockers.is_empty() {
            return Err(format!("refused: {}", blockers.join("; ")));
        }
        "verified".into()
    };
    let state = open_state(root);
    state
        .execute(
            "INSERT INTO usage(path, count, last_used) VALUES (?1,1,?2) \
             ON CONFLICT(path) DO UPDATE SET count=count+1, last_used=?2",
            params![path, today],
        )
        .map_err(|e| e.to_string())?;
    let count: i64 = state
        .query_row(
            "SELECT count FROM usage WHERE path=?1",
            params![path],
            |r| r.get(0),
        )
        .unwrap_or(0);
    Ok(format!(
        "hit: {} [{}] usage={} — L0 exit registered, cite it in the answer trail",
        model::get_string(&atom, "id"),
        label,
        count
    ))
}

pub fn run(root: &Path, depth: &str, question: &str, refs: &str) -> Result<String, String> {
    if !model::DEPTHS.contains(&depth) {
        return Err("depth must be L1-L4 (L0 exits are registered with `hit`)".into());
    }
    let state = open_state(root);
    let ts = crate::util::epoch_days(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64,
    );
    state
        .execute(
            "INSERT INTO runs(ts, depth, question, refs) VALUES (?1,?2,?3,?4)",
            params![ts, depth, question, refs],
        )
        .map_err(|e| e.to_string())?;
    let id = state.last_insert_rowid();
    Ok(format!(
        "run-log entry run-{} filed (depth {}) — cite it in the answer trail",
        id, depth
    ))
}

pub fn registry(root: &Path, domain: &str, write_path: Option<&str>) -> Result<String, String> {
    let conn = open_index_readonly(root)?;
    let mut stmt = conn
        .prepare("SELECT path, title, meta, mtime FROM documents WHERE shadowed=0")
        .map_err(|e| e.to_string())?;
    let rows: Vec<(String, String, String, f64)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .collect();
    let domain_paths: std::collections::HashSet<String> = rows
        .iter()
        .filter(|(_p, _t, mj, _m)| {
            let meta: Value = serde_json::from_str(mj).unwrap_or(json!({}));
            model::get_string(&meta, "domain") == domain
        })
        .map(|(p, _, _, _)| p.clone())
        .collect();
    let linked_to_domain: std::collections::HashSet<String> = conn
        .prepare(
            "SELECT src, dst, kind FROM links WHERE kind IN ('wiki','from','link','supersedes')",
        )
        .map(|mut s| {
            s.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map(|it| {
                let mut set = std::collections::HashSet::new();
                for (src, dst, _k) in it.filter_map(Result::ok) {
                    if domain_paths.contains(&dst) {
                        set.insert(src);
                    } else if domain_paths.contains(&src) {
                        set.insert(dst);
                    }
                }
                set
            })
            .unwrap_or_default()
        })
        .unwrap_or_default();
    let mut methods: Vec<(String, String, String, Option<f64>, String, String)> = Vec::new();
    let mut mechanisms: Vec<(String, String, String, String, String)> = Vec::new();
    let mut seen_mech = std::collections::HashSet::new();
    for (path, title, meta_json, mtime) in rows {
        let meta: Value = serde_json::from_str(&meta_json).unwrap_or(json!({}));
        let atom_domain = model::get_string(&meta, "domain");
        let date_text = if !model::get_string(&meta, "date").is_empty() {
            model::get_string(&meta, "date")
        } else if mtime > 0.0 {
            crate::util::epoch_days(mtime as i64)
        } else {
            "0".into()
        };
        if atom_domain == domain && !model::get_string(&meta, "method").is_empty() {
            methods.push((
                date_text.clone(),
                model::get_string(&meta, "method"),
                model::get_string(&meta, "verdict"),
                meta.get("conf").and_then(Value::as_f64),
                model::get_string(&meta, "id"),
                model::get_string(&meta, "transfer"),
            ));
            continue;
        }
        let is_mech = as_list(meta.get("tags"))
            .iter()
            .any(|t| t.eq_ignore_ascii_case("mechanism"));
        if is_mech && (atom_domain == domain || linked_to_domain.contains(&path)) {
            let doc_id = model::get_string(&meta, "id");
            if !doc_id.is_empty() && seen_mech.insert(doc_id.clone()) {
                mechanisms.push((
                    date_text,
                    doc_id,
                    if title.is_empty() {
                        model::get_string(&meta, "id")
                    } else {
                        title
                    },
                    atom_domain,
                    model::get_string(&meta, "cls"),
                ));
            }
        }
    }
    methods.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    mechanisms.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    let manual_marker = "<!-- manual -->";
    let mut lines = vec![
        "---".to_string(),
        "type: registry".to_string(),
        format!("domain: {}", domain),
        "tags: [registry]".to_string(),
        "---".to_string(),
        String::new(),
        format!(
            "<!-- GENERATED by `sb registry {}` — do not hand-edit rows.",
            domain
        ),
        "     Manual notes go below the <!-- manual --> marker. -->".to_string(),
        String::new(),
        format!("# Method registry: {}", domain),
        String::new(),
        "| Method | Verdict | Confidence | Protocol | Date | Transfer conditions |".to_string(),
        "|---|---|---|---|---|---|".to_string(),
    ];
    for (date_text, method, verdict, conf, doc_id, transfer) in &methods {
        lines.push(format!(
            "| {} | {} | {} | [[{}]] | {} | {} |",
            method,
            verdict,
            conf.map(|c| format!("{}", c)).unwrap_or_default(),
            doc_id,
            date_text.chars().take(10).collect::<String>(),
            transfer
        ));
    }
    if !mechanisms.is_empty() {
        lines.push(String::new());
        lines.push("## Candidate mechanisms (untested here)".to_string());
        lines.push(String::new());
        lines.push("| Mechanism | Origin | Class | Date | Ref |".to_string());
        lines.push("|---|---|---|---|---|".to_string());
        for (date_text, doc_id, title, origin, cls) in &mechanisms {
            lines.push(format!(
                "| {} | {} | {} | {} | [[{}]] |",
                title,
                origin,
                cls,
                date_text.chars().take(10).collect::<String>(),
                doc_id
            ));
        }
    }
    let out = format!("{}\n\n{}\n", lines.join("\n"), manual_marker);
    if let Some(write_path) = write_path {
        let mut manual = String::new();
        if Path::new(write_path).exists() {
            let existing = crate::util::read_text(Path::new(write_path)).unwrap_or_default();
            if let Some(pos) = existing.find(manual_marker) {
                manual = existing[pos + manual_marker.len()..].to_string();
            }
        }
        std::fs::write(write_path, format!("{}{}", out, manual)).map_err(|e| e.to_string())?;
        return Ok(format!(
            "written: {} ({} methods; manual block preserved)",
            write_path,
            methods.len()
        ));
    }
    Ok(out)
}

pub fn has_cyrillic_pub(t: &str) -> bool {
    has_cyrillic(t)
}

pub fn as_list_pub(v: &Value) -> Vec<String> {
    as_list(Some(v))
}
