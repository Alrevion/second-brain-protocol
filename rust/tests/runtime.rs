//! The 0.4.0 runtime surface the original suite never covered:
//! facade ask, distill, install, hook sandbox, MCP serve + mcp-config.

mod common;

use common::{copy_vault, ok, query_db, run_sb, stderr, stdout, tmp_dir, write};
use sb::facade;
use sb::model::load;
use serde_json::{json, Map, Value};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

struct Vault {
    path: std::path::PathBuf,
}

impl Vault {
    fn new(label: &str) -> Vault {
        let tmp = tmp_dir(label);
        let path = copy_vault(&tmp);
        ok(run_sb(&["index", path.to_str().unwrap()]));
        Vault { path }
    }
    fn s(&self) -> &str {
        self.path.to_str().unwrap()
    }
}

impl Drop for Vault {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.path).ok();
    }
}

fn opts(params: Value, own: bool) -> facade::AskOpts {
    facade::AskOpts {
        params: params.as_object().cloned().unwrap_or_default(),
        env: Map::new(),
        scope: "work".into(),
        session_local: false,
        own,
        depth: "L2".into(),
        limit: 5,
    }
}

#[test]
fn ask_closes_l0_with_receipt_and_counter() {
    let vault = Vault::new("ask-l0");
    let text = facade::ask(
        &vault.path,
        "eduportal push notifications",
        &opts(
            json!({"country": "UZ", "platform": "eduportal.example"}),
            false,
        ),
    );
    assert!(text.contains("== ANSWER (L0 exit registered) =="), "{text}");
    assert!(text.contains("exp-eduportal-uz-01 | verified"), "{text}");
    assert!(
        text.contains("Cite it as [[exp-eduportal-uz-01]]"),
        "{text}"
    );
    assert!(text.contains("usage=1"), "{text}");
    let rows = query_db(&vault.path, "state.db", "SELECT COUNT(*) FROM usage");
    assert_eq!(rows, vec![vec!["1".to_string()]]);
}

#[test]
fn ask_escalates_files_run_log_and_labels_own_records() {
    let vault = Vault::new("ask-esc");
    // seed memory cannot close L0: escalation + closest memory with blockers
    let text = facade::ask(
        &vault.path,
        "compliance tooling wedge",
        &opts(json!({}), false),
    );
    assert!(
        text.contains("== ESCALATE: no L0-eligible memory"),
        "{text}"
    );
    assert!(text.contains("class is 'seed', not verified"), "{text}");
    let rows = query_db(&vault.path, "state.db", "SELECT COUNT(*) FROM runs");
    assert_eq!(rows, vec![vec!["1".to_string()]]); // run-log entry filed (Answer gate)
                                                   // own records answer only when own=true, labeled
    let text = facade::ask(
        &vault.path,
        "declined bespoke pilot",
        &opts(json!({}), false),
    );
    assert!(text.contains("own-record candidates exist"), "{text}");
    let text = facade::ask(
        &vault.path,
        "declined bespoke pilot",
        &opts(json!({}), true),
    );
    assert!(
        text.contains("== ANSWER (own record, labeled) =="),
        "{text}"
    );
    assert!(text.contains("[own-record (decision)]"), "{text}");
}

#[test]
fn mcp_config_snippet_points_at_serve() {
    let vault = Vault::new("mcpconf");
    let out = stdout(&ok(run_sb(&["mcp-config", vault.s()])));
    assert!(out.contains("serve"), "{out}");
    assert!(out.contains(vault.s()), "{out}");
}

#[test]
fn distill_files_staged_draft_never_verified() {
    let vault = Vault::new("distill");
    write(
        &vault.path,
        "raw/trajectory-eggs.md",
        "# how to cook eggs reliably\nran twice, timing worked at 6.5 minutes\n",
    );
    let out = stdout(&ok(run_sb(&[
        "distill",
        vault.s(),
        "--file",
        "raw/trajectory-eggs.md",
        "--domain",
        "inbox",
        "--depth",
        "L2",
    ])));
    assert!(
        out.contains("distilled: file:raw/trajectory-eggs.md -> staging/"),
        "{out}"
    );
    assert!(
        out.contains("verdict unresolved — never auto-verified"),
        "{out}"
    );
    let staged: Vec<_> = fs::read_dir(vault.path.join("staging"))
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.to_string_lossy().contains("dist-"))
        .collect();
    assert_eq!(staged.len(), 1);
    let text = fs::read_to_string(&staged[0]).unwrap();
    assert!(text.contains("type: protocol"), "{text}");
    assert!(text.contains("status: open"), "{text}");
    assert!(text.contains("verdict: unresolved"), "{text}");
    assert!(text.contains("producer: core-distiller"), "{text}");
    // expand the staged draft through the real envelope model
    let rel = format!(
        "staging/{}",
        staged[0].file_name().unwrap().to_string_lossy()
    );
    let (meta, _) = sb::frontmatter::parse(&text).unwrap();
    let reg = load(&vault.path);
    let atom = sb::model::expand(&rel, &meta, &reg, "");
    assert_eq!(atom["type"], "protocol");
    assert_eq!(atom["verdict"], "unresolved");
    // a distiller-produced atom can never be verified (the write-back gate)
    let (errors, _) = sb::model::validate(&atom, &reg);
    assert!(
        errors.iter().any(|e| e.contains("plugin-produced")),
        "{errors:?}"
    );
}

#[test]
fn install_pack_fails_closed_and_then_succeeds() {
    let vault = Vault::new("install");
    // missing pack.json → refusal
    let pack = tmp_dir("pack-empty");
    let res = run_sb(&["install", pack.to_str().unwrap(), vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stderr(&res).contains("has no pack.json"),
        "{}",
        stderr(&res)
    );

    // a real pack installs its bundle
    let card_rel = "plugins/domains/testpack";
    let frag_rel = "schemas/entities/testpack/types.json";
    write(
        &pack,
        &format!("{card_rel}/plugin.json"),
        &json!({"name": "testpack", "type": "domain-card", "version": "0.1.0",
                  "core": ">=0.3 <0.4", "hooks": ["question"],
                  "failure_policy": "fail-closed",
                  "description": "Test pack evidence rules"})
        .to_string(),
    );
    write(
        &pack,
        &format!("{card_rel}/card.md"),
        "---\nname: testpack\ntype: domain-card\ndomains: [testdom]\n\
           default_depth: L2\nstability_default: volatile\n---\n\n# Test pack\n",
    );
    write(
        &pack,
        frag_rel,
        &json!({"types": {"testdom-thing": {
              "class": "observed", "mutability": "current",
              "defaults": {"status": "active", "stability": "volatile"},
              "required": [], "status_enum": ["active", "archived"], "atom": true}}})
        .to_string(),
    );
    write(
        &pack,
        "pack.json",
        &json!({"pack": "testpack", "version": "0.1.0",
                  "installs": [card_rel, frag_rel]})
        .to_string(),
    );
    let out = stdout(&ok(run_sb(&["install", pack.to_str().unwrap(), vault.s()])));
    assert!(out.contains("installed"), "{out}");
    assert!(vault.path.join(card_rel).join("card.md").exists());
    assert!(vault.path.join(frag_rel).exists());
    // the vault still passes the gate with the pack merged in
    let res = ok(run_sb(&["check", vault.s()]));
    assert!(stdout(&res).contains("0 error(s)"), "{}", stdout(&res));
    // refuse to overwrite an existing install
    let res = run_sb(&["install", pack.to_str().unwrap(), vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stderr(&res).contains("refusing to overwrite"),
        "{}",
        stderr(&res)
    );
    fs::remove_dir_all(&pack).ok();
}

#[test]
fn hook_requires_declared_script_and_sandbox() {
    let vault = Vault::new("hook");
    // a plugin whose manifest declares no scripts: hook must refuse cleanly
    write(
        &vault.path,
        "plugins/verifiers/probe/plugin.json",
        &json!({"name": "probe", "type": "verifier", "version": "0.1.0",
                  "description": "runs a probe", "hooks": ["verify"], "executes": true,
                  "failure_policy": "fail-closed",
                  "permissions": {"network": ["example.com"], "shell": false,
                                  "paths": ["raw/"]},
                  "license": "MIT"})
        .to_string(),
    );
    // `sb hook` runs INSIDE the vault (cwd), matching the vault contract
    let res = Command::new(env!("CARGO_BIN_EXE_sb"))
        .args(["hook", "probe", "verify"])
        .current_dir(&vault.path)
        .output()
        .expect("spawn sb hook");
    assert_ne!(res.status.code(), Some(0), "{}", stdout(&res));
    assert!(
        !stderr(&res).contains("vault not found"),
        "{}",
        stderr(&res)
    );
}

#[test]
fn serve_mcp_stdio_smoke() {
    let vault = Vault::new("serve");
    let mut child = Command::new(env!("CARGO_BIN_EXE_sb"))
        .args(["serve", vault.s()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn sb serve");
    {
        let stdin = child.stdin.as_mut().unwrap();
        writeln!(
            stdin,
            "{}",
            json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"protocolVersion": "2025-06-18"}
            })
        )
        .unwrap();
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc": "2.0", "method": "initialized"})
        )
        .unwrap();
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})
        )
        .unwrap();
        writeln!(
            stdin,
            "{}",
            json!({
                "jsonrpc": "2.0", "id": 3, "method": "tools/call",
                "params": {"name": "search",
                           "arguments": {"query": "eduportal push notifications"}}
            })
        )
        .unwrap();
        stdin.flush().unwrap();
    }
    let stdout = child.stdout.take().unwrap();
    let mut lines = BufReader::new(stdout).lines();
    let init = lines.next().unwrap().unwrap();
    let tools = lines.next().unwrap().unwrap();
    let call = lines.next().unwrap().unwrap();
    child.kill().ok();
    child.wait().ok();

    let init: Value = serde_json::from_str(&init).unwrap();
    assert_eq!(init["id"], json!(1));
    assert_eq!(init["result"]["serverInfo"]["name"], "sb");
    assert_eq!(init["result"]["serverInfo"]["version"], sb::VERSION);
    let tools: Value = serde_json::from_str(&tools).unwrap();
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"search"), "{names:?}");
    assert!(names.contains(&"ask"), "{names:?}");
    assert!(names.contains(&"hit"), "{names:?}");
    let call: Value = serde_json::from_str(&call).unwrap();
    assert_eq!(call["id"], json!(3));
    assert_eq!(call["result"]["isError"], json!(false));
    let text = call["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("exp-eduportal-uz-01"), "{text}");
}
