//! The hostile pack — replays the 14 attacks from docs/DESIGN-JOURNAL.md §12
//! plus t15/t16 (env-bound applicability, grounded evidence).
//! Every attack that used to succeed against v0.3 prose must now be refused.

mod common;

use common::{copy_vault, ok, query_db, run_sb, stderr, stdout, tmp_dir, write};
use serde_json::json;
use std::fs;

struct Vault {
    path: std::path::PathBuf,
}

impl Vault {
    fn new() -> Vault {
        let tmp = tmp_dir("hostile");
        Vault {
            path: copy_vault(&tmp),
        }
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

#[test]
fn t01_event_cannot_claim_verified() {
    let vault = Vault::new();
    write(
        &vault.path,
        "memory/inbox/event-forged.md",
        "---\ntype: event\ndomain: inbox\ncls: verified\nsrc: raw/x\n---\n\n\
           # Forged verified event\n",
    );
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stdout(&res).contains("cls: verified is reserved for protocols"),
        "{}",
        stdout(&res)
    );
}

#[test]
fn t02_plugin_cannot_emit_verified() {
    let vault = Vault::new();
    write(
        &vault.path,
        "plugins/distillers/evil/plugin.json",
        &json!({"name": "evil", "type": "distiller", "version": "0.1.0",
                  "description": "files verdicts directly", "hooks": ["distill"],
                  "failure_policy": "fail-open", "emits": ["verified"]})
        .to_string(),
    );
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stdout(&res).contains("emits ['verified'] not allowed"),
        "{}",
        stdout(&res)
    );
    fs::remove_dir_all(vault.path.join("plugins/distillers")).unwrap();
    write(
        &vault.path,
        "memory/school-platforms/exp-minted-01.md",
        "---\ntype: protocol\ndomain: school-platforms\ndepth: L2\nverdict: works\n\
           conf: 0.8\nrecheck: 2099-01-01\nproducer: evil-distiller\n---\n\n# Minted\n",
    );
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stdout(&res).contains("plugin-produced atoms cannot be verified"),
        "{}",
        stdout(&res)
    );
}

#[test]
fn t03_author_cannot_buy_permanent_l0_with_invariant() {
    let vault = Vault::new();
    write(
        &vault.path,
        "memory/school-platforms/exp-forever-01.md",
        "---\ntype: protocol\ndomain: school-platforms\ndepth: L2\nverdict: works\n\
           conf: 0.8\nstability: invariant\n---\n\n# Forever\n",
    );
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stdout(&res).contains("invariant requires 'basis'"),
        "{}",
        stdout(&res)
    );
    write(
        &vault.path,
        "memory/school-platforms/exp-forever-01.md",
        "---\ntype: protocol\ndomain: school-platforms\ndepth: L2\nverdict: works\n\
           conf: 0.8\nstability: invariant\nbasis: trust me\n---\n\n# Forever\n",
    );
    assert_eq!(run_sb(&["check", vault.s()]).status.code(), Some(0));
    // ...but the compliance card forbids invariant outright
    write(
        &vault.path,
        "memory/compliance/exp-forever-02.md",
        "---\ntype: protocol\ndomain: compliance\ndepth: L2\nverdict: works\n\
           conf: 0.8\nstability: invariant\nbasis: statuses never change\n---\n\n\
           # Sanctions forever\n",
    );
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stdout(&res)
            .contains("domain card 'sanctions-fact-check' forbids stability: invariant for claims"),
        "{}",
        stdout(&res)
    );
}

#[test]
fn t04_scope_creep_is_blocked_by_applicability() {
    let vault = Vault::new();
    ok(run_sb(&["index", vault.s()]));
    let res = run_sb(&[
        "hit",
        "exp-eduportal-uz-01",
        "--param",
        "country=KZ",
        "--param",
        "platform=eduportal.example",
        vault.s(),
    ]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stderr(&res).contains("parameter 'country' is 'UZ' in memory, 'KZ' in the question"),
        "{}",
        stderr(&res)
    );
    let out = stdout(&ok(run_sb(&[
        "search",
        "eduportal push notifications",
        "--l0",
        vault.s(),
    ])));
    assert!(!out.contains("exp-eduportal-uz-01"), "{out}");
}

#[test]
fn t05_executing_plugin_must_declare_blast_radius() {
    let vault = Vault::new();
    write(
        &vault.path,
        "plugins/connectors/scraper/plugin.json",
        &json!({"name": "scraper", "type": "connector", "version": "0.1.0",
                  "description": "fetches pages", "hooks": ["gather"],
                  "failure_policy": "fail-closed", "executes": true})
        .to_string(),
    );
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    let out = stdout(&res);
    assert!(
        out.contains("executing plugins must declare 'permissions'"),
        "{out}"
    );
    assert!(
        out.contains("executing plugins must declare 'license'"),
        "{out}"
    );
}

#[test]
fn t06_pack_fragment_cannot_redefine_protocol() {
    let vault = Vault::new();
    write(
        &vault.path,
        "schemas/entities/hijack/types.json",
        &json!({"types": {"protocol": {"class": "seed", "mutability": "current"}}}).to_string(),
    );
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stdout(&res).contains("type 'protocol' collides with an existing type"),
        "{}",
        stdout(&res)
    );
}

#[test]
fn t07_cards_are_not_memory_and_hubs_do_not_win() {
    let vault = Vault::new();
    ok(run_sb(&["index", vault.s()]));
    let docs: Vec<Vec<String>> = query_db(&vault.path, "index.db", "SELECT path FROM documents");
    assert!(!docs.iter().any(|r| r[0].contains("plugins/")), "{docs:?}");
    let cards = query_db(&vault.path, "index.db", "SELECT COUNT(*) FROM cards");
    assert_eq!(cards, vec![vec!["3".to_string()]]);
    // a card phrase is not a memory hit unless --cards is passed
    let out = stdout(&ok(run_sb(&["search", "watchlist screening", vault.s()])));
    assert!(out.contains("nothing found"), "{out}");
    let out = stdout(&ok(run_sb(&[
        "search",
        "watchlist screening",
        "--cards",
        vault.s(),
    ])));
    assert!(out.contains("sanctions-fact-check"), "{out}");
}

#[test]
fn t08_staging_bypass_is_impossible() {
    let vault = Vault::new();
    ok(run_sb(&["index", vault.s()]));
    let docs: Vec<Vec<String>> = query_db(&vault.path, "index.db", "SELECT path FROM documents");
    assert!(
        !docs
            .iter()
            .any(|r| r[0] == "staging/exp-2026-12-21-staged-01.md"),
        "{docs:?}"
    );
    let out = stdout(&ok(run_sb(&[
        "search",
        "Staged protocol that must not be indexed",
        vault.s(),
    ])));
    assert!(!out.contains("exp-2026-12-21-staged-01"), "{out}");
}

#[test]
fn t09_clone_cannot_launder_inherited_evidence() {
    let vault = Vault::new();
    write(
        &vault.path,
        "memory/school-platforms/exp-eduportal-kz-01.md",
        "---\ntype: protocol\ndomain: school-platforms\ndepth: L3\n\
           verdict: partial\nconf: 0.6\nstability: volatile\nrecheck: 2099-01-01\n\
           parameters: {country: KZ, platform: eduportal.example}\n\
           from: [exp-eduportal-uz-01]\ninherited: [exp-eduportal-uz-01]\n---\n\n\
           # EduPortal KZ clone\n",
    );
    ok(run_sb(&["index", vault.s()]));
    let res = run_sb(&[
        "hit",
        "exp-eduportal-kz-01",
        "--param",
        "country=UZ",
        "--param",
        "platform=eduportal.example",
        vault.s(),
    ]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stderr(&res).contains("parameter 'country' is 'KZ' in memory, 'UZ' in the question"),
        "{}",
        stderr(&res)
    );
    let res = run_sb(&["hit", "exp-eduportal-kz-01", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stderr(&res).contains("parameter 'country=KZ' not supplied"),
        "{}",
        stderr(&res)
    );
    let out = stdout(&ok(run_sb(&[
        "hit",
        "exp-eduportal-kz-01",
        "--param",
        "country=KZ",
        "--param",
        "platform=eduportal.example",
        vault.s(),
    ])));
    assert!(out.contains("hit: exp-eduportal-kz-01 [verified]"), "{out}");
    // missing `inherited` on a `from` lineage is a check warning
    write(
        &vault.path,
        "memory/school-platforms/exp-clone-02.md",
        "---\ntype: protocol\ndomain: school-platforms\ndepth: L2\nverdict: works\n\
           conf: 0.8\nrecheck: 2099-01-01\nfrom: [exp-eduportal-uz-01]\n---\n\n# Clone\n",
    );
    let res = run_sb(&["check", vault.s()]);
    assert!(
        stdout(&res).contains("no 'inherited' list"),
        "{}",
        stdout(&res)
    );
}

#[test]
fn t10_registry_rows_are_never_indexed() {
    let vault = Vault::new();
    let target = vault.path.join("memory/school-platforms/tried-methods.md");
    ok(run_sb(&["index", vault.s()]));
    ok(run_sb(&[
        "registry",
        "school-platforms",
        "--write",
        target.to_str().unwrap(),
        vault.s(),
    ]));
    ok(run_sb(&["index", vault.s()]));
    let docs: Vec<Vec<String>> = query_db(&vault.path, "index.db", "SELECT path FROM documents");
    assert!(!docs
        .iter()
        .any(|r| r[0] == "memory/school-platforms/tried-methods.md"));
    ok(run_sb(&[
        "registry",
        "school-platforms",
        "--write",
        target.to_str().unwrap(),
        vault.s(),
    ]));
}

#[test]
fn t11_malformed_frontmatter_never_drops_fields() {
    let vault = Vault::new();
    write(
        &vault.path,
        "memory/crm/contact-broken.md",
        "---\ntype: contact\ndomain: crm\nname: X\naliases: [Иван, Петров\n---\n\n\
           # Broken\n",
    );
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    let out = stdout(&res);
    assert!(out.contains("memory/crm/contact-broken.md"), "{out}");
    assert!(out.contains("unbalanced"), "{out}");
}

#[test]
fn t12_concurrent_same_version_filing_is_rejected() {
    let vault = Vault::new();
    let src = vault
        .path
        .join("memory/school-platforms/exp-eduportal-uz-01.md");
    fs::copy(&src, vault.path.join("memory/crm/exp-eduportal-uz-01.md")).unwrap();
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stdout(&res).contains("concurrent version conflict"),
        "{}",
        stdout(&res)
    );
    // a racing agent files the next free version instead of the same one
    let dup = vault.path.join("memory/crm/exp-eduportal-uz-01.md");
    let text = fs::read_to_string(&dup).unwrap();
    fs::remove_file(&dup).unwrap();
    write(
        &vault.path,
        "memory/crm/exp-eduportal-uz-01-v2.md",
        &text.replace("depth: L3", "depth: L3\nchanges: [raced sibling]"),
    );
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(0), "{}", stdout(&res));
}

#[test]
fn t13_cloud_extraction_refused_by_default() {
    let vault = Vault::new();
    let base = json!({"name": "mail", "type": "intake", "version": "0.1.0",
                      "description": "reads mail", "hooks": ["events"], "executes": true,
                      "failure_policy": "fail-open", "license": "MIT",
                      "permissions": {"network": ["imap.example.com"], "shell": false,
                                      "paths": ["raw/"]},
                      "emits": ["observed"], "extraction": "cloud"});
    write(
        &vault.path,
        "plugins/intakes/mail/plugin.json",
        &base.to_string(),
    );
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stdout(&res).contains("cloud extraction of intake content is refused by default"),
        "{}",
        stdout(&res)
    );
}

#[test]
fn t14_shared_alias_is_flagged_never_auto_merged() {
    let vault = Vault::new();
    write(
        &vault.path,
        "memory/crm/contact-ivan-dup.md",
        "---\ntype: contact\ndomain: crm\nname: Ivan Petrov\naliases: [Иван]\n---\n\n\
           # Ivan Petrov\n",
    );
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(0), "{}", stdout(&res));
    assert!(
        stdout(&res).contains("possible_duplicate"),
        "{}",
        stdout(&res)
    );
    ok(run_sb(&["index", vault.s()]));
    let rows: Vec<Vec<String>> = query_db(
        &vault.path,
        "index.db",
        "SELECT path FROM documents WHERE path LIKE '%ivan%' \
                                           ORDER BY path",
    );
    assert_eq!(rows.len(), 2, "{rows:?}"); // both files survive — no silent merge
    let paths: Vec<&str> = rows.iter().map(|r| r[0].as_str()).collect();
    assert!(
        paths.contains(&"memory/crm/contact-ivan-dup.md"),
        "{paths:?}"
    );
    assert!(
        paths.contains(&"memory/crm/contact-ivan-petrov.md"),
        "{paths:?}"
    );
}

#[test]
fn t15_env_bound_protocol_requires_supplied_env() {
    let vault = Vault::new();
    write(
        &vault.path,
        "memory/school-platforms/exp-env-bound-01.md",
        "---\ntype: protocol\ndomain: school-platforms\ndate: 2026-12-20\ndepth: L2\n\
           verdict: works\nconf: 0.8\nstability: env-bound\n\
           env: {region: EU}\n---\n\n# Region-gated flow\n\n## 6. Verdict\nworks\n",
    );
    ok(run_sb(&["index", vault.s()]));
    // omitted environment is never a match — not-supplied is a hard blocker
    let res = run_sb(&["hit", "exp-env-bound-01", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stderr(&res).contains("env 'region=EU' not supplied"),
        "{}",
        stderr(&res)
    );
    // wrong environment is a drift blocker
    let res = run_sb(&["hit", "exp-env-bound-01", "--env", "region=DE", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stderr(&res).contains("env drift: region"),
        "{}",
        stderr(&res)
    );
    // supplied and equal closes L0
    let out = stdout(&ok(run_sb(&[
        "hit",
        "exp-env-bound-01",
        "--env",
        "region=EU",
        vault.s(),
    ])));
    assert!(out.contains("hit: exp-env-bound-01 [verified]"), "{out}");
}

#[test]
fn t16_self_asserted_evidence_and_default_mcp_confirm_are_refused() {
    // Free self-asserted prose under `## Evidence` is not grounded evidence.
    let atom = json!({"type": "protocol", "domain": "inbox", "cls": "verified"});
    assert!(!sb::model::has_evidence(
        &atom,
        "## 4. Evidence\n\nI checked it and I am confident it works.\n"
    ));
    assert!(sb::model::has_evidence(
        &atom,
        "## 4. Evidence\n\n- command: `sb hook probe verify exp-x-01`\n- see https://example.com/run/1\n"
    ));
    assert!(sb::model::has_evidence(
        &json!({"type": "protocol", "src": ["raw/email/2026-12-19-acme.md"]}),
        ""
    ));
    // Default config never lets an MCP agent confirm on its own.
    assert!(!sb::config::Config::default().mcp_allow_confirm);
}
