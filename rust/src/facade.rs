//! `ask` — the pull loop as one facade call (MANIFESTO §14, run via MCP).

use crate::model;
use crate::search::{self, SearchOpts};
use crate::store::open_state;
use rusqlite::params;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

/// Code-gated loop stages after an L0 miss (MANIFESTO §3.2).
pub const LOOP_STAGES: [&str; 5] = ["regulator", "gather", "verify", "distill", "write-back"];

fn normalize_stage(stage: &str) -> Option<String> {
    let low = stage.trim().to_ascii_lowercase();
    let canon = match low.as_str() {
        "regulator" | "regulate" | "ceiling" => "regulator",
        "gather" => "gather",
        "verify" => "verify",
        "distill" => "distill",
        "write-back" | "writeback" | "write_back" => "write-back",
        // Terminal action: close a loop that will not be finished (no dummy
        // stages needed, and `sb distill` stops being gated by it).
        "abandon" | "abandoned" | "cancel" => "abandon",
        _ => return None,
    };
    Some(canon.to_string())
}

fn start_loop_session(root: &Path, question: &str, depth: &str) -> Result<i64, String> {
    let state = open_state(root);
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    state
        .execute(
            "INSERT INTO ask_sessions(ts, question, depth, stage, ceiling, data, started_unix) \
             VALUES (?1,?2,?3,'regulator','','',?4)",
            params![crate::util::today_iso(), question, depth, started],
        )
        .map_err(|e| e.to_string())?;
    Ok(state.last_insert_rowid())
}

/// Resolve a write-back reference to the actual atom file under memory/ or
/// staging/ (stem, with or without .md).
fn atom_ref_path(root: &Path, reference: &str) -> Option<PathBuf> {
    let stem = reference.trim().trim_end_matches(".md");
    if stem.is_empty() {
        return None;
    }
    let mut found: Option<PathBuf> = None;
    for sub in ["memory", "staging"] {
        let dir = root.join(sub);
        if !dir.is_dir() {
            continue;
        }
        model::walk_all(&dir, &mut |p| {
            if found.is_some() {
                return;
            }
            if p.extension().map(|e| e == "md").unwrap_or(false) {
                let fstem = p
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                if fstem == stem {
                    found = Some(p.to_path_buf());
                }
            }
        });
        if found.is_some() {
            break;
        }
    }
    found
}

fn atom_ref_exists(root: &Path, reference: &str) -> bool {
    atom_ref_path(root, reference).is_some()
}

/// The domain card's `verifier:` pin for an atom file, if the atom declares a
/// domain whose card pins one. The VERIFY stage honors the same pin `accept`
/// does, so a receipt from a lightweight verifier in another domain cannot
/// carry a loop stage for a pinned domain.
fn domain_verifier_pin(root: &Path, atom_path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(atom_path).ok()?;
    let (meta, _) = crate::frontmatter::parse(&text).ok()?;
    let domain = model::get_str(&meta, "domain")
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let reg = model::load(root);
    let card = reg.card_by_domain.get(domain)?;
    card.get("verifier")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

/// Current stage of a loop session (`regulator` | `gather` | `verify` |
/// `distill` | `write-back` | `done` | `abandoned`).
pub fn loop_stage(root: &Path, ask_id: i64) -> Result<String, String> {
    let state = open_state(root);
    state
        .query_row(
            "SELECT stage FROM ask_sessions WHERE id=?1",
            params![ask_id],
            |r| r.get::<_, String>(0),
        )
        .map_err(|_| {
            format!(
                "no ask session ask-{} — start from an escalated `ask`",
                ask_id
            )
        })
}

/// Advance an escalated loop one code-gated stage. Each stage demands its
/// evidence in `result` (and/or `refs`) before the next stage unlocks.
pub fn advance(
    root: &Path,
    ask_id: i64,
    stage: &str,
    result: &str,
    refs: &str,
) -> Result<String, String> {
    let want = normalize_stage(stage).ok_or_else(|| {
        format!(
            "unknown loop stage '{}' (expected one of: {}, or 'abandon' to close the loop)",
            stage,
            LOOP_STAGES.join(" | ")
        )
    })?;
    let state = open_state(root);
    let row: Option<(String, String, String)> = state
        .query_row(
            "SELECT stage, depth, ceiling FROM ask_sessions WHERE id=?1",
            params![ask_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok();
    let Some((current, depth, _ceiling)) = row else {
        return Err(format!(
            "no ask session ask-{} — start from an escalated `ask`",
            ask_id
        ));
    };
    // ABANDON closes a loop that will not be finished: no --result needed, no
    // dummy stages, and the session stops gating `sb distill`.
    if want == "abandon" {
        if current == "done" || current == "abandoned" {
            return Err(format!(
                "ask-{} is already closed (stage {})",
                ask_id, current
            ));
        }
        let note = if result.trim().is_empty() {
            "abandoned".to_string()
        } else {
            format!("abandoned: {}", result.trim())
        };
        state
            .execute(
                "UPDATE ask_sessions SET stage='abandoned', data=?1 WHERE id=?2",
                params![note, ask_id],
            )
            .map_err(|e| e.to_string())?;
        return Ok(format!(
            "ask-{}: ABANDONED — the loop no longer gates `sb distill` (start a fresh \
             `ask` to escalate again)",
            ask_id
        ));
    }
    if result.trim().is_empty() {
        return Err(format!(
            "refused: stage '{}' requires a non-empty --result describing what was done",
            want
        ));
    }
    if current == "done" || current == "abandoned" {
        return Err(format!(
            "ask-{} is already closed (stage {})",
            ask_id, current
        ));
    }
    if current != want {
        return Err(format!(
            "refused: ask-{} is at stage '{}' — next required stage is '{}' (cannot run '{}' yet)",
            ask_id, current, current, want
        ));
    }
    let lower = result.to_ascii_lowercase();
    let mut ceiling = String::new();
    match want.as_str() {
        "regulator" => {
            let picked = ["l1", "l2", "l3", "l4"]
                .iter()
                .find(|l| lower.contains(*l))
                .copied();
            let Some(c) = picked else {
                return Err(
                    "refused: REGULATOR must declare a ceiling (L1 | L2 | L3 | L4) plus why \
                     in --result"
                        .into(),
                );
            };
            let why = result
                .split_once(':')
                .map(|(_, r)| r.trim().len())
                .unwrap_or(result.trim().len());
            if why < 4 {
                return Err(
                    "refused: REGULATOR must state why the ceiling was chosen (ceiling L2: <why>)"
                        .into(),
                );
            }
            ceiling = c.to_ascii_uppercase();
        }
        "gather" => {
            let has_source = !refs.trim().is_empty()
                || result.contains("http://")
                || result.contains("https://")
                || result.contains("raw/")
                || result.contains("[[")
                || result.to_ascii_lowercase().contains("src:");
            if !has_source {
                return Err(
                    "refused: GATHER must record at least one source (--refs, URL, raw/ path, \
                     or [[atom]])"
                        .into(),
                );
            }
        }
        "verify" => {
            if !(lower.contains("works") || lower.contains("fails") || lower.contains("partial")) {
                return Err(
                    "refused: VERIFY must record a decisive test outcome (works | fails | \
                     partial) in --result"
                        .into(),
                );
            }
            // Reality check 1: every cited token must point at something real,
            // and any cited atom (staging/ or memory/) must carry a passing
            // verifier receipt — a fabricated reference cannot carry the
            // stage, and neither can an unverified atom. Raw sources are
            // exempt from receipts (receipts bind to atoms, not raw material),
            // and URLs count as checkable external citations.
            let ref_tokens: Vec<&str> = refs
                .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .collect();
            let canon_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
            for token in &ref_tokens {
                if token.starts_with("http://") || token.starts_with("https://") {
                    continue;
                }
                if let Some(path) = crate::sandbox::resolve_verify_target(root, token) {
                    let is_atom = path
                        .strip_prefix(&canon_root)
                        .ok()
                        .and_then(|rel| rel.components().next())
                        .map(|c| matches!(c.as_os_str().to_str(), Some("staging") | Some("memory")))
                        .unwrap_or(false);
                    if !is_atom {
                        continue;
                    }
                    let hash = std::fs::read_to_string(&path)
                        .map(|t| crate::util::content_hash(&t))
                        .unwrap_or_default();
                    let pinned = domain_verifier_pin(root, &path);
                    let pin_ok = crate::ops::has_passing_receipt(root, &hash, pinned.as_deref());
                    if hash.is_empty() || !pin_ok {
                        return Err(match pinned.as_deref() {
                            Some(pinned_name) => format!(
                                "refused: VERIFY cites '{}' but no passing receipt from its \
                                 domain-pinned verifier '{}' exists for its current content — \
                                 run `sb hook {} verify {}` first",
                                token, pinned_name, pinned_name, token
                            ),
                            None => format!(
                                "refused: VERIFY cites '{}' but no passing verifier receipt \
                                 exists for its current content — run \
                                 `sb hook <verifier> verify {}` first",
                                token, token
                            ),
                        });
                    }
                } else {
                    return Err(format!(
                        "refused: VERIFY cites '{}' but no such file or atom exists under the \
                         vault — cite real artifacts only (atom ids, vault paths, or URLs)",
                        token
                    ));
                }
            }
            // Reality check 2: bare prose is not a test — cite what was
            // checked (an artifact in --refs, a URL, a raw/ path, a receipt).
            let has_artifact = !ref_tokens.is_empty()
                || result.contains("http://")
                || result.contains("https://")
                || result.contains("raw/")
                || result.contains("[[")
                || lower.contains("receipt:")
                || lower.contains("verifier:")
                || lower.contains("command:");
            if !has_artifact {
                return Err(
                    "refused: VERIFY must cite what was checked (--refs <artifact-or-atom>, a \
                     URL, a raw/ path, or a verifier receipt)"
                        .into(),
                );
            }
        }
        "distill" => {
            if result.trim().len() < 4 {
                return Err("refused: DISTILL must describe the distilled draft".into());
            }
        }
        "write-back" => {
            let ref_ok = !refs.trim().is_empty()
                && refs
                    .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
                    .any(|r| atom_ref_exists(root, r));
            if !ref_ok {
                return Err(
                    "refused: WRITE-BACK must reference a filed atom (--refs <atom-id>) that \
                     exists under memory/ or staging/"
                        .into(),
                );
            }
            // Reality check: the referenced atom must be younger than the loop
            // itself — an older memory record cannot be fed in as this loop's
            // write-back.
            let started: Option<i64> = state
                .query_row(
                    "SELECT started_unix FROM ask_sessions WHERE id=?1",
                    params![ask_id],
                    |r| r.get(0),
                )
                .ok();
            if let Some(started) = started.filter(|s| *s > 0) {
                for token in refs
                    .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                {
                    let Some(path) = atom_ref_path(root, token) else {
                        continue;
                    };
                    let mtime = std::fs::metadata(&path)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| {
                            t.duration_since(std::time::UNIX_EPOCH)
                                .ok()
                                .map(|d| d.as_secs() as i64)
                        });
                    if let Some(mtime) = mtime {
                        if mtime < started {
                            return Err(format!(
                                "refused: WRITE-BACK atom '{}' predates ask-{} — file the atom \
                                 this loop produced (capture/put + accept), not an older memory \
                                 record",
                                token, ask_id
                            ));
                        }
                    }
                }
            }
        }
        _ => {}
    }
    let next = match want.as_str() {
        "regulator" => "gather",
        "gather" => "verify",
        "verify" => "distill",
        "distill" => "write-back",
        _ => "done",
    };
    state
        .execute(
            "UPDATE ask_sessions SET stage=?1, ceiling=CASE WHEN ?2<>'' THEN ?2 ELSE ceiling \
             END, data=?3 WHERE id=?4",
            params![
                next,
                ceiling,
                format!("{}: {}", want, result.trim()),
                ask_id
            ],
        )
        .map_err(|e| e.to_string())?;
    let recorded = if ceiling.is_empty() {
        want.to_ascii_uppercase()
    } else {
        format!("{} (ceiling {})", want.to_ascii_uppercase(), ceiling)
    };
    if next == "done" {
        Ok(format!(
            "ask-{}: {} recorded (depth {}) -> DONE — cite the filed atom in the answer trail",
            ask_id, recorded, depth
        ))
    } else {
        Ok(format!(
            "ask-{}: {} recorded -> next stage: {} — run `sb run --ask {} --stage {} --result \"...\"`",
            ask_id,
            recorded,
            next.to_ascii_uppercase(),
            ask_id,
            next
        ))
    }
}

const HOT_GLOBAL_LIMIT: usize = 2200;

fn hot_profiles(root: &Path, domain: Option<&str>) -> Vec<(String, String)> {
    let mut profiles = Vec::new();
    let mut candidates = vec![root.join("HOT.md")];
    if let Some(d) = domain {
        candidates.push(root.join("memory").join(d).join("HOT.md"));
    }
    for path in candidates {
        if path.is_file() {
            if let Ok(meta) = std::fs::metadata(&path) {
                if meta.len() as usize <= HOT_GLOBAL_LIMIT {
                    if let Ok(text) = std::fs::read_to_string(&path) {
                        let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy();
                        profiles.push((rel.to_string(), text.trim().to_string()));
                    }
                }
            }
        }
    }
    profiles
}

fn label_of(atom: &Value) -> String {
    let cls = model::get_string(atom, "cls");
    if model::is_own_record(&cls) {
        format!("own-record ({})", cls)
    } else {
        cls
    }
}

pub struct AskOpts {
    pub params: Map<String, Value>,
    pub env: Map<String, Value>,
    pub scope: String,
    pub session_local: bool,
    pub own: bool,
    pub depth: String,
    pub limit: usize,
}

pub fn ask(root: &Path, question: &str, opts: &AskOpts) -> String {
    let search_opts = SearchOpts {
        limit: opts.limit,
        filters: Default::default(),
        history: false,
        env: opts.env.clone(),
        params: opts.params.clone(),
        scope: opts.scope.clone(),
        session_local: opts.session_local,
        l0_only: false,
        include_cards: false,
        verified_only: false,
        unverified_only: false,
    };
    let outcome = search::search(root, question, &search_opts).unwrap_or(SearchOutcome::empty());
    let results = &outcome.results;

    let mut lines: Vec<String> = Vec::new();
    let mut domain: Option<String> = None;
    if let Some((_, _, _, _, top_path)) = results.first() {
        let parts: Vec<&str> = top_path.split('/').collect();
        if parts.len() > 2 && parts[0] == "memory" {
            domain = Some(parts[1].to_string());
        }
    }
    for (rel, text) in hot_profiles(root, domain.as_deref()) {
        lines.push(format!("== HOT (Tier 0) — {} ==", rel));
        lines.push(text);
        lines.push(String::new());
    }

    for (_, atom, _flags, title, path) in results {
        let mut gate_params = opts.params.clone();
        gate_params.insert("__local".into(), Value::Bool(opts.session_local));
        let blockers = model::l0_blockers(atom, &gate_params, &opts.env, &crate::util::today_iso());
        let cls = model::get_string(atom, "cls");
        if !blockers.is_empty() {
            // Own records answer labeled (own=true) even though their class
            // can never be `verified` — but only when the class blocker is the
            // ONLY blocker; hard gates (expiry, applicability, local) still
            // hold, and `hit` re-checks them below.
            let class_only = blockers.iter().all(|b| b.contains("not verified"));
            if !(model::is_own_record(&cls) && opts.own && class_only) {
                continue;
            }
        }
        if cls == "verified" {
            let receipt = search::hit(
                root,
                path,
                &opts.params,
                &opts.env,
                false,
                &opts.scope,
                opts.session_local,
            )
            .unwrap_or_default();
            lines.push("== ANSWER (L0 exit registered) ==".into());
            lines.push(format!(
                "{} | verified | verdict={} | conf={} | recheck={}",
                model::get_string(atom, "id"),
                model::get_string(atom, "verdict"),
                match atom.get("conf") {
                    Some(Value::Number(n)) => n.to_string(),
                    _ => "-".into(),
                },
                if model::get_string(atom, "recheck").is_empty() {
                    "-".into()
                } else {
                    model::get_string(atom, "recheck")
                }
            ));
            lines.push(format!("What this answers: {}", title));
            lines.push(receipt);
            lines.push(format!(
                "Cite it as [[{}]] — a memory hit with declared applicability, not an oracle.",
                model::get_string(atom, "id")
            ));
            return lines.join("\n");
        }
        if model::is_own_record(&cls) && opts.own {
            let receipt = match search::hit(
                root,
                path,
                &opts.params,
                &opts.env,
                true,
                &opts.scope,
                opts.session_local,
            ) {
                Ok(text) => text,
                // hard gate failed (expired, applicability, local) — the atom
                // cannot answer after all; let the escalation explain why
                Err(_) => continue,
            };
            lines.push("== ANSWER (own record, labeled) ==".into());
            lines.push(format!(
                "{} | {}",
                model::get_string(atom, "id"),
                label_of(atom)
            ));
            lines.push(format!("What this answers: {}", title));
            lines.push(receipt);
            lines.push(format!(
                "Cite it as [[{}]] — the agent's own record, never verified external truth.",
                model::get_string(atom, "id")
            ));
            return lines.join("\n");
        }
    }

    // escalate: log the run, show why memory is not enough yet
    let ids: Vec<String> = results
        .iter()
        .take(3)
        .filter_map(|(_, atom, _, _, _)| {
            let id = model::get_string(atom, "id");
            if id.is_empty() {
                None
            } else {
                Some(id.to_string())
            }
        })
        .collect();
    let receipt = search::run(root, &opts.depth, question, &ids.join(" ")).unwrap_or_default();
    lines.push(format!(
        "== ESCALATE: no L0-eligible memory — run the loop ({}) ==",
        opts.depth
    ));
    lines.push(receipt);
    match start_loop_session(root, question, &opts.depth) {
        Ok(id) => lines.push(format!(
            "loop: ask-{} created at stage REGULATOR (code-gated) — declare the ceiling: \
             sb run --ask {} --stage regulator --result \"ceiling L2: <why>\"",
            id, id
        )),
        Err(e) => lines.push(format!("loop: could not open ask session ({})", e)),
    }
    if !results.is_empty() {
        lines.push("closest memory (why it cannot close L0):".to_string());
        for (_, atom, _flags, title, _path) in results.iter().take(3) {
            let mut gate_params = opts.params.clone();
            gate_params.insert("__local".into(), Value::Bool(opts.session_local));
            let blockers =
                model::l0_blockers(atom, &gate_params, &opts.env, &crate::util::today_iso());
            let why = if blockers.is_empty() {
                "none — matches but was not first in line".to_string()
            } else {
                blockers.join("; ")
            };
            lines.push(format!(
                "  - {} [{}] {} — {}",
                model::get_string(atom, "id"),
                label_of(atom),
                title,
                why
            ));
        }
        let any_own = results
            .iter()
            .take(3)
            .any(|(_, atom, _, _, _)| model::is_own_record(&model::get_string(atom, "cls")));
        if any_own && !opts.own {
            lines.push(
                "own-record candidates exist: re-run with own=true to cite them labeled".into(),
            );
        }
    } else {
        lines.push("closest memory: none — this question is genuinely new".into());
    }
    lines.push(
        "File the resulting protocol with `capture`/`promote` so the next ask closes L0.".into(),
    );
    lines.join("\n")
}

struct SearchOutcome;

impl SearchOutcome {
    fn empty() -> search::Outcome {
        search::Outcome {
            results: Vec::new(),
            cards: Vec::new(),
            total: 0,
            vector: false,
        }
    }
}
