//! `sb serve` — MCP server over the vault (M1): newline-delimited JSON-RPC 2.0
//! on stdio. The SAME gates as the CLI apply — the server is a facade, not a
//! bypass. Tool surface is read/write-memory only; host-touching commands
//! (`install`, `hook`) are deliberately CLI-only.

use crate::check;
use crate::config;
use crate::distill;
use crate::facade;
use crate::model;
use crate::search::{self, SearchOpts};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::Path;

const PROTOCOL_VERSION: &str = "2025-06-18";

fn tools() -> Value {
    let tools = vec![
        ("ask", "Run the pull loop: HOT context -> retrieve -> L0 write-back or escalate with a run-log entry. On escalate the result includes a code-gated loop session ask-<id> and the next stage command (REGULATOR -> GATHER -> VERIFY -> DISTILL -> WRITE-BACK via `run` with ask/stage/result).", json!({
            "type": "object",
            "properties": {
                "question": {"type": "string"},
                "params": {"type": "object", "description": "applicability parameters"},
                "env": {"type": "object", "description": "environment fingerprint"},
                "scope": {"type": "string", "enum": ["work", "private"]},
                "local": {"type": "boolean"},
                "own": {"type": "boolean", "description": "cite own records labeled"},
                "depth": {"type": "string", "enum": ["L1", "L2", "L3", "L4"]}
            },
            "required": ["question"]
        })),
        ("search", "Hybrid retrieval over Tier A with trust/class gates", json!({
            "type": "object",
            "properties": {
                "query": {"type": "string"}, "limit": {"type": "integer"},
                "domain": {"type": "string"}, "type": {"type": "string"},
                "cls": {"type": "string"}, "verdict": {"type": "string"},
                "depth": {"type": "string"}, "history": {"type": "boolean"},
                "params": {"type": "object"}, "env": {"type": "object"},
                "scope": {"type": "string"}, "local": {"type": "boolean"},
                "l0": {"type": "boolean"}, "cards": {"type": "boolean"},
                "verified_only": {"type": "boolean", "description": "return only cls=verified protocols"},
                "unverified_only": {"type": "boolean", "description": "return only unverified atoms (seed/observed/decision/value/commitment)"}
            },
            "required": ["query"]
        })),
        ("show", "Full Markdown of one atom by id or path", json!({
            "type": "object",
            "properties": {"ref": {"type": "string"}, "scope": {"type": "string"},
                           "local": {"type": "boolean"}},
            "required": ["ref"]
        })),
        ("hit", "Register an L0 exit (gate-checked; refuses without applicability)", json!({
            "type": "object",
            "properties": {"ref": {"type": "string"}, "params": {"type": "object"},
                           "env": {"type": "object"}, "own": {"type": "boolean"},
                           "scope": {"type": "string"}, "local": {"type": "boolean"}},
            "required": ["ref"]
        })),
        ("capture", "Zero-friction seed capture (class-isolated until promoted)", json!({
            "type": "object",
            "properties": {"text": {"type": "string"}, "domain": {"type": "string"}},
            "required": ["text"]
        })),
        ("put", "Closed structured write gate: validates before creating any file. External/log/seed/observed atoms (non-private) auto-enter memory/<domain>/ and re-index; verified protocols, decision/value/commitment, and scope=private always stage for explicit accept confirmation.", json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "id": {"type": "string", "description": "optional lowercase filename stem"},
                "version": {"type": "integer", "minimum": 1},
                "type": {"type": "string", "description": "seed|protocol|micro|event|commitment|decision|value|synthesis|contact|company|deal"},
                "domain": {"type": "string"},
                "title": {"type": "string"},
                "body": {"type": "string"},
                "status": {"type": "string"},
                "depth": {"type": "string", "enum": ["L1", "L2", "L3", "L4"]},
                "verdict": {"type": "string", "enum": ["works", "fails", "partial", "unresolved", "degraded"]},
                "conf": {"type": "number", "minimum": 0, "maximum": 1},
                "cls": {"type": "string", "enum": ["seed", "observed", "commitment", "value", "decision", "verified"]},
                "stability": {"type": "string", "enum": ["invariant", "env-bound", "volatile"]},
                "env": {"type": "object"},
                "recheck": {"type": "string", "description": "YYYY-MM-DD (required for volatile)"},
                "due": {"type": "string", "description": "YYYY-MM-DD (required for commitment)"},
                "scope": {"type": "string", "description": "work | private | client:<id>"},
                "local": {"type": "boolean"},
                "from": {"type": "array", "items": {"type": "string"}},
                "inherited": {"type": "array", "items": {"type": "string"}},
                "changes": {"type": "array", "items": {"type": "string"}},
                "src": {"type": "array", "items": {"type": "string"}},
                "src_archive": {"type": "array", "items": {"type": "string"}, "description": "archive snapshot URLs (e.g. Wayback) for dead external src links"},
                "links": {"type": "array", "items": {"type": "string"}},
                "aliases": {"type": "array", "items": {"type": "string"}},
                "tags": {"type": "array", "items": {"type": "string"}},
                "parameters": {"type": "object"},
                "method": {"type": "string"},
                "transfer": {"type": "string"},
                "basis": {"type": "string"},
                "supersedes": {"type": "string"},
                "producer": {"type": "string"},
                "date": {"type": "string", "description": "YYYY-MM-DD"},
                "name": {"type": "string"},
                "stage_only": {"type": "boolean", "description": "force staging even for auto-accepted classes"},
                "verify_urls": {"type": "boolean", "description": "check external src URLs live with Wayback Machine fallback on 404/410/network failure"}
            },
            "required": ["type", "domain"]
        })),
        ("promote", "Seed -> staged protocol (push -> pull door)", json!({
            "type": "object",
            "properties": {"seed": {"type": "string"}, "question": {"type": "string"},
                           "domain": {"type": "string"}, "depth": {"type": "string"}},
            "required": ["seed", "question"]
        })),
        ("run", "File a declared-depth run-log entry for L1+ answers, or advance a code-gated loop session: pass ask + stage + result (and refs) to record REGULATOR/GATHER/VERIFY/DISTILL/WRITE-BACK, or stage=abandon to close a loop you will not finish; out-of-order stages are refused.", json!({
            "type": "object",
            "properties": {"depth": {"type": "string", "enum": ["L1", "L2", "L3", "L4"]},
                           "question": {"type": "string"}, "refs": {"type": "string"},
                           "ask": {"type": "integer", "description": "loop session id from an escalated ask (ask-<id>)"},
                           "stage": {"type": "string", "enum": ["regulator", "gather", "verify", "distill", "write-back", "abandon"]},
                           "result": {"type": "string", "description": "stage evidence: ceiling+why / sources / decisive outcome / draft / filed atom"}},
            "required": []
        })),
        ("registry", "Materialized view: method -> verdict -> protocol, for a domain", json!({
            "type": "object",
            "properties": {"domain": {"type": "string"}},
            "required": ["domain"]
        })),
        ("audit", "Double-loop metrics: validity queue, staging backlog, over-runs, optional external URL check", json!({
            "type": "object",
            "properties": {
                "verify_urls": {"type": "boolean", "description": "check external src URLs live with Wayback Machine fallback"}
            }
        })),
        ("check", "Write-back gate over the whole vault (isError on failures)", json!({
            "type": "object", "properties": {}
        })),
        ("doctor", "Environment + index/schema smoke test", json!({
            "type": "object", "properties": {}
        })),
        ("distill", "Trajectory (run-log run or file) -> staged protocol draft", json!({
            "type": "object",
            "properties": {
                "run": {"type": "integer", "description": "run-log id (default: last)"},
                "file": {"type": "string", "description": "trajectory file, vault-relative"},
                "plugin": {"type": "string", "description": "distiller preset name"},
                "domain": {"type": "string"},
                "ask": {"type": "integer", "description": "loop session id; requires the session to have reached the DISTILL stage"}
            },
            "required": []
        })),
        ("index", "Rebuild/update the Tier A search index (FTS5 + links + optional embeddings)", json!({
            "type": "object",
            "properties": {
                "embed": {"type": "boolean", "description": "compute embeddings using configured provider"},
                "include": {"type": "array", "items": {"type": "string"}, "description": "extra top-level folders to index"}
            },
            "required": []
        })),
        ("accept", "Gate-checked accept from staging/ into memory/<domain>/ + re-index (verified requires status=done, decisive verdict, evidence, and confirm_verified=true; personal/decision/value/commitment/private requires confirm_personal=true)", json!({
            "type": "object",
            "properties": {
                "ref": {"type": "string", "description": "staged filename, stem, or staging/... path"},
                "domain": {"type": "string", "description": "optional target domain override"},
                "confirm_verified": {"type": "boolean", "description": "required when cls=verified after human review"},
                "confirm_personal": {"type": "boolean", "description": "required when type is decision/value/commitment or scope=private after owner confirmation"},
                "verify_urls": {"type": "boolean", "description": "check external src URLs live with Wayback Machine fallback"}
            },
            "required": ["ref"]
        })),
        ("impact", "SpannerCG-style reverse dependency / blast-radius view over incoming links (who depends on this atom and needs re-validation if it changes)", json!({
            "type": "object",
            "properties": {
                "ref": {"type": "string"},
                "depth": {"type": "integer", "description": "hop depth 1..=5 (default 3)"},
                "scope": {"type": "string"},
                "local": {"type": "boolean"}
            },
            "required": ["ref"]
        })),
        ("neighbors", "Inspect incoming/outgoing typed links (wiki, from, supersedes, link, src) around an atom or provenance path/URL", json!({
            "type": "object",
            "properties": {
                "ref": {"type": "string"},
                "depth": {"type": "integer", "description": "hop depth 1..=5 (default 1)"},
                "kind": {"type": "string", "enum": ["wiki", "from", "supersedes", "link", "src"]},
                "scope": {"type": "string"},
                "local": {"type": "boolean"}
            },
            "required": ["ref"]
        })),
        ("find_plugin", "Search configured SBP plugin registries (read-only; compact 1-line projection). Never installs code automatically.", json!({
            "type": "object",
            "properties": {
                "query": {"type": "string"},
                "type": {"type": "string", "description": "domain-card|verifier|connector|distiller|intake|retention|retriever|surface|pack|community"},
                "license": {"type": "string"},
                "registry": {"type": "string", "description": "restrict search to one configured registry name"},
                "no_exec": {"type": "boolean"},
                "include_community": {"type": "boolean", "description": "opt-in unverified topic:sbp-plugin repos from isolated discovered.json"},
                "limit": {"type": "integer"},
                "refresh": {"type": "boolean"}
            },
            "required": ["query"]
        })),
    ];
    json!({"tools": tools.iter().map(|(name, description, schema)| json!({
        "name": name, "description": description, "inputSchema": schema,
    })).collect::<Vec<_>>()})
}

fn call_tool(root: &Path, name: &str, args: &Map<String, Value>) -> Result<String, String> {
    let s = |key: &str| model::get_string(&Value::Object(args.clone()), key);
    let cfg = config::load(root);
    let default_scope = || {
        let v = s("scope");
        if v.is_empty() {
            cfg.scope.clone()
        } else {
            v
        }
    };
    match name {
        "ask" => {
            let question = s("question");
            let answer = facade::ask(
                root,
                &question,
                &facade::AskOpts {
                    params: args
                        .get("params")
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default(),
                    env: args
                        .get("env")
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default(),
                    scope: default_scope(),
                    session_local: args.get("local").and_then(Value::as_bool).unwrap_or(false),
                    own: args.get("own").and_then(Value::as_bool).unwrap_or(false),
                    depth: if s("depth").is_empty() {
                        cfg.default_depth_ask.clone()
                    } else {
                        s("depth")
                    },
                    limit: cfg.search_limit,
                },
            );
            Ok(answer)
        }
        "search" => {
            let mut filters: HashMap<&str, String> = HashMap::new();
            for f in ["domain", "type", "cls", "verdict", "depth"] {
                let v = s(f);
                if !v.is_empty() {
                    filters.insert(f, v);
                }
            }
            let opts = SearchOpts {
                limit: args
                    .get("limit")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize)
                    .unwrap_or(cfg.search_limit),
                filters,
                history: args
                    .get("history")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                env: args
                    .get("env")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default(),
                params: args
                    .get("params")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default(),
                scope: default_scope(),
                session_local: args.get("local").and_then(Value::as_bool).unwrap_or(false),
                l0_only: args.get("l0").and_then(Value::as_bool).unwrap_or(false),
                include_cards: args.get("cards").and_then(Value::as_bool).unwrap_or(false),
                verified_only: args
                    .get("verified_only")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                unverified_only: args
                    .get("unverified_only")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            };
            let outcome = search::search(root, &s("query"), &opts)?;
            let mut lines: Vec<String> = if outcome.results.is_empty() {
                vec![
                    if args.get("l0").and_then(Value::as_bool).unwrap_or(false) {
                        "no L0-eligible memory — escalate to the loop".into()
                    } else {
                        "nothing found".into()
                    },
                ]
            } else {
                outcome
                    .results
                    .iter()
                    .enumerate()
                    .map(|(i, (_, atom, flags, title, _))| {
                        search::format_hit(i + 1, atom, flags, title)
                    })
                    .collect()
            };
            for (path, card_name, domains) in &outcome.cards {
                lines.push(format!("card: {} | {} | {}", card_name, domains, path));
            }
            if !outcome.results.is_empty() {
                let n_ver = outcome
                    .results
                    .iter()
                    .filter(|(_, atom, _, _, _)| model::get_string(atom, "cls") == "verified")
                    .count();
                lines.push(format!(
                    "({} verified, {} unverified)",
                    n_ver,
                    outcome.results.len() - n_ver
                ));
            }
            if !outcome.vector {
                lines.push("(semantic channel off: no vectors)".into());
            }
            Ok(lines.join("\n"))
        }
        "show" => search::show(
            root,
            &s("ref"),
            &default_scope(),
            args.get("local").and_then(Value::as_bool).unwrap_or(false),
        ),
        "hit" => search::hit(
            root,
            &s("ref"),
            &args
                .get("params")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
            &args
                .get("env")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
            args.get("own").and_then(Value::as_bool).unwrap_or(false),
            &default_scope(),
            args.get("local").and_then(Value::as_bool).unwrap_or(false),
        ),
        "capture" => crate::ops::cmd_capture(
            root,
            &s("text"),
            &if s("domain").is_empty() {
                "inbox".into()
            } else {
                s("domain")
            },
        ),
        "put" => {
            let stage_only = args
                .get("stage_only")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let verify_urls = args
                .get("verify_urls")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            crate::ops::cmd_put(root, &Value::Object(args.clone()), stage_only, verify_urls)
        }
        "promote" => crate::ops::cmd_promote(
            root,
            &s("seed"),
            &s("question"),
            args.get("domain").and_then(Value::as_str),
            &if s("depth").is_empty() {
                cfg.default_depth_promote.clone()
            } else {
                s("depth")
            },
        ),
        "run" => {
            if let Some(ask_id) = args.get("ask").and_then(Value::as_i64) {
                facade::advance(root, ask_id, &s("stage"), &s("result"), &s("refs"))
            } else {
                search::run(root, &s("depth"), &s("question"), &s("refs"))
            }
        }
        "registry" => search::registry(root, &s("domain"), None),
        "audit" => Ok(crate::audit::cmd_audit(
            root,
            args.get("stale_days")
                .and_then(Value::as_i64)
                .unwrap_or(cfg.stale_days),
            args.get("verify_urls")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        )),
        "check" => {
            let (text, code) = check::cmd_check(root);
            if code != 0 {
                Err(text.trim().to_string())
            } else {
                Ok(text)
            }
        }
        "doctor" => {
            let (text, code) = crate::ops::cmd_doctor(root);
            if code != 0 {
                Err(text.trim().to_string())
            } else {
                Ok(text)
            }
        }
        "distill" => distill::cmd_distill(
            root,
            args.get("run").and_then(Value::as_i64),
            args.get("file").and_then(Value::as_str),
            args.get("plugin").and_then(Value::as_str),
            args.get("domain").and_then(Value::as_str),
            "",
            &cfg.default_depth_promote,
            args.get("ask").and_then(Value::as_i64),
        ),
        "index" => {
            let embed = args.get("embed").and_then(Value::as_bool).unwrap_or(false);
            let include: Vec<String> = args
                .get("include")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(model::json_str).collect())
                .unwrap_or_default();
            Ok(crate::store::index_vault(root, embed, &include)
                .trim_end()
                .to_string())
        }
        "accept" => {
            let confirm_verified = args
                .get("confirm_verified")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let confirm_personal = args
                .get("confirm_personal")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if !cfg.mcp_allow_confirm && (confirm_verified || confirm_personal) {
                return Err(
                    "refused: mcp_allow_confirm is false — confirm via CLI `sb accept \
                     --confirm-verified` / `--confirm-personal`"
                        .into(),
                );
            }
            crate::ops::cmd_accept(
                root,
                &s("ref"),
                args.get("domain").and_then(Value::as_str),
                confirm_verified,
                confirm_personal,
                args.get("verify_urls")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            )
        }
        "impact" => search::impact(
            root,
            &s("ref"),
            args.get("depth").and_then(Value::as_u64).unwrap_or(3) as usize,
            &default_scope(),
            args.get("local").and_then(Value::as_bool).unwrap_or(false),
        ),
        "neighbors" => search::neighbors(
            root,
            &s("ref"),
            args.get("depth").and_then(Value::as_u64).unwrap_or(1) as usize,
            args.get("kind").and_then(Value::as_str),
            &default_scope(),
            args.get("local").and_then(Value::as_bool).unwrap_or(false),
        ),
        "find_plugin" => {
            let cfg = crate::config::load(root);
            let q = s("query");
            let opts = crate::plugins_reg::SearchOpts {
                query: &q,
                type_filter: args.get("type").and_then(Value::as_str),
                license_filter: args.get("license").and_then(Value::as_str),
                registry_filter: args.get("registry").and_then(Value::as_str),
                no_exec: args
                    .get("no_exec")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                include_community: args
                    .get("include_community")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                limit: args.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize,
                refresh: args
                    .get("refresh")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            };
            crate::plugins_reg::search_plugins_cfg(&cfg, &opts)
        }
        _ => Err(format!("unknown tool '{}'", name)),
    }
}

fn reply(msg_id: Option<Value>, result: Option<Value>, error: Option<Value>) {
    let mut message = serde_json::Map::new();
    message.insert("jsonrpc".into(), json!("2.0"));
    message.insert("id".into(), msg_id.unwrap_or(Value::Null));
    if let Some(e) = error {
        message.insert("error".into(), e);
    } else if let Some(r) = result {
        message.insert("result".into(), r);
    }
    println!(
        "{}",
        serde_json::to_string(&Value::Object(message)).unwrap_or_default()
    );
    let _ = std::io::stdout().flush();
}

/// Serve the vault over MCP stdio. Returns an exit code.
pub fn serve(root: &Path) -> i32 {
    if !root.is_dir() {
        eprintln!("vault not found: {}", root.display());
        return 2;
    }
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim().to_string();
        if line.is_empty() {
            continue;
        }
        let message: Value = match serde_json::from_str(&line) {
            Ok(m) => m,
            Err(_) => {
                reply(
                    None,
                    None,
                    Some(json!({"code": -32700, "message": "parse error"})),
                );
                continue;
            }
        };
        let method = message
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let msg_id = message.get("id").cloned();
        if msg_id.is_none() {
            continue; // notification (initialized, cancelled, ...) — no reply
        }
        let response = match method.as_str() {
            "initialize" => Ok(json!({
                "protocolVersion": message.pointer("/params/protocolVersion")
                    .cloned().unwrap_or(json!(PROTOCOL_VERSION)),
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": "sb", "version": crate::VERSION},
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(tools()),
            "tools/call" => {
                let params = message.get("params").cloned().unwrap_or(json!({}));
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let args = params
                    .get("arguments")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                match call_tool(root, &name, &args) {
                    Ok(text) => Ok(json!({
                        "content": [{"type": "text", "text": text}],
                        "isError": false
                    })),
                    Err(e) => Ok(json!({
                        "content": [{"type": "text", "text": e}],
                        "isError": true
                    })),
                }
            }
            other => {
                Err(json!({"code": -32601, "message": format!("method not found: {}", other)}))
            }
        };
        match response {
            Ok(result) => reply(msg_id, Some(result), None),
            Err(error) => reply(msg_id, None, Some(error)),
        }
    }
    0
}

/// `sb mcp-config [VAULT]` — MCP client config snippet (MANIFESTO §15).
pub fn cmd_mcp_config(root: &Path) -> String {
    let bin = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "sb".into());
    let vault = std::fs::canonicalize(root)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| root.to_string_lossy().to_string());
    let config = json!({
        "mcpServers": {
            "sb": {"command": bin, "args": ["serve", vault]}
        }
    });
    serde_json::to_string_pretty(&config).unwrap_or_default()
}
