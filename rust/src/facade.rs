//! `ask` — the pull loop as one facade call (MANIFESTO §14, run via MCP).

use crate::model;
use crate::search::{self, SearchOpts};
use serde_json::{Map, Value};
use std::path::Path;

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
