//! `sb audit` — the double-loop metrics surface.

use crate::frontmatter::as_list;
use crate::model;
use crate::store::{open_index_readonly, open_state};
use serde_json::{json, Value};
use std::path::Path;

pub fn cmd_audit(root: &Path, stale_days: i64, verify_urls: bool) -> String {
    let today = crate::util::today_iso();
    let mut out = format!("== audit {} ==\n", today);

    let index_path = root.join(".sb").join("index.db");
    let mut expired: Vec<(String, String)> = Vec::new();
    let mut shadowed: i64 = 0;
    let mut seeds: Vec<(i64, String)> = Vec::new();
    let mut domains: std::collections::BTreeSet<String> = Default::default();
    let mut ext_urls: Vec<String> = Vec::new();
    if index_path.exists() {
        let conn = match open_index_readonly(root) {
            Ok(c) => c,
            Err(e) => {
                out.push_str(&format!("note: {}\n", e));
                return out;
            }
        };
        shadowed = conn
            .query_row("SELECT COUNT(*) FROM documents WHERE shadowed=1", [], |r| {
                r.get(0)
            })
            .unwrap_or(0);
        let mut stmt = conn
            .prepare("SELECT path, meta, mtime FROM documents")
            .unwrap();
        let rows: Vec<(String, String, f64)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        for (_path, meta_json, mtime) in rows {
            let meta: Value = serde_json::from_str(&meta_json).unwrap_or(json!({}));
            let recheck = model::get_string(&meta, "recheck");
            if model::get_string(&meta, "stability") == "volatile"
                && !recheck.is_empty()
                && recheck < today
            {
                let id = if model::get_string(&meta, "id").is_empty() {
                    _path.clone()
                } else {
                    model::get_string(&meta, "id")
                };
                expired.push((recheck, id));
            }
            if model::get_string(&meta, "type") == "seed"
                && meta
                    .get("spawned")
                    .map(|v| as_list(Some(v)).is_empty())
                    .unwrap_or(true)
            {
                let date_text = if !model::get_string(&meta, "date").is_empty() {
                    model::get_string(&meta, "date")
                } else if mtime > 0.0 {
                    crate::util::epoch_days(mtime as i64)
                } else {
                    String::new()
                };
                if let Some(age) = crate::util::age_days(&date_text) {
                    if age >= stale_days {
                        let id = if model::get_string(&meta, "id").is_empty() {
                            _path.clone()
                        } else {
                            model::get_string(&meta, "id")
                        };
                        seeds.push((age, id));
                    }
                }
            }
            let domain = model::get_string(&meta, "domain");
            if !domain.is_empty() {
                domains.insert(domain);
            }
            if verify_urls {
                ext_urls.extend(crate::verify::extract_urls(&as_list(meta.get("src"))));
            }
        }
    } else {
        out.push_str("note: no index — run `sb index .`\n");
    }

    out.push_str("\n-- validity queue --\n");
    if !expired.is_empty() {
        expired.sort();
        for (recheck, doc_id) in &expired {
            out.push_str(&format!("  EXPIRED {} (recheck was {})\n", doc_id, recheck));
        }
    } else {
        out.push_str("  clean\n");
    }

    out.push_str("\n-- version history --\n");
    out.push_str(&format!(
        "  shadowed versions: {} (visible with search --history)\n",
        shadowed
    ));

    out.push_str("\n-- push contour --\n");
    let mut staging: Vec<std::path::PathBuf> = Vec::new();
    collect_staging_md(&root.join("staging"), &mut staging);
    staging.sort();
    out.push_str(&format!("  staging backlog: {} file(s)\n", staging.len()));
    for path in staging.iter().take(5) {
        let rel = path.strip_prefix(root).unwrap_or(path).to_string_lossy();
        out.push_str(&format!("    {}\n", rel));
    }
    if !seeds.is_empty() {
        out.push_str(&format!(
            "  stale seeds (>= {} days, never promoted):\n",
            stale_days
        ));
        seeds.sort_by_key(|(age, _)| std::cmp::Reverse(*age));
        for (age, doc_id) in seeds.iter().take(8) {
            out.push_str(&format!("    {}d  {}\n", age, doc_id));
        }
    } else {
        out.push_str("  stale seeds: none\n");
    }

    out.push_str("\n-- loop discipline --\n");
    let state_path = root.join(".sb").join("state.db");
    if state_path.exists() {
        let state = open_state(root);
        let mut stmt = state
            .prepare("SELECT depth, COUNT(*) FROM runs GROUP BY depth")
            .unwrap();
        let rows: Vec<(String, i64)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        if rows.is_empty() {
            out.push_str("  runs: none (L1+ answers must be logged)\n");
        } else {
            let parts: Vec<String> = rows.iter().map(|(d, c)| format!("{}={}", d, c)).collect();
            out.push_str(&format!("  runs by declared depth: {}\n", parts.join(", ")));
        }
        let mut stmt = state
            .prepare(
                "SELECT id, ts, question FROM runs WHERE depth IN ('L3','L4') \
                 AND (refs IS NULL OR refs='')",
            )
            .unwrap();
        let over: Vec<(i64, String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        if !over.is_empty() {
            out.push_str(&format!(
                "  possible over-runs (declared L3/L4, no refs): {}\n",
                over.len()
            ));
            for (run_id, ts, question) in over.iter().take(5) {
                out.push_str(&format!(
                    "    run-{} {}  {}\n",
                    run_id,
                    ts.chars().take(10).collect::<String>(),
                    question.chars().take(60).collect::<String>()
                ));
            }
        }
        let mut stmt = state
            .prepare("SELECT path, count FROM usage ORDER BY count DESC LIMIT 5")
            .unwrap();
        let top: Vec<(String, i64)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        if !top.is_empty() {
            out.push_str("  L0 hits (which memory carries answers):\n");
            for (path, count) in &top {
                out.push_str(&format!("    {:3}  {}\n", count, path));
            }
        } else {
            out.push_str("  L0 hits: none\n");
        }
    } else {
        out.push_str("  no state.db — no runs or L0 hits recorded yet\n");
    }

    out.push_str("\n-- evidence contracts --\n");
    let reg = model::load(root);
    let missing: Vec<String> = domains
        .iter()
        .filter(|d| !reg.card_by_domain.contains_key(*d) && d.as_str() != "inbox")
        .cloned()
        .collect();
    out.push_str(&format!(
        "  domains without a domain card: {}\n",
        if missing.is_empty() {
            "none".to_string()
        } else {
            missing.join(", ")
        }
    ));
    out.push_str(&format!(
        "  registry hash: {}\n",
        reg.hash.chars().take(12).collect::<String>()
    ));
    if verify_urls {
        ext_urls.sort();
        ext_urls.dedup();
        out.push_str("\n-- external src links --\n");
        if ext_urls.is_empty() {
            out.push_str("  none\n");
        } else {
            for st in crate::verify::check_urls(&ext_urls, 8) {
                out.push_str(&format!("  {}\n", crate::verify::format_url_status(&st)));
            }
        }
    }
    out
}

fn collect_staging_md(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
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
            collect_staging_md(&path, out);
        } else if path.extension().map(|e| e == "md").unwrap_or(false) {
            out.push(path);
        }
    }
}
