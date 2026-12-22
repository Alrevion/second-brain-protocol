//! Write-back gate over the whole vault (ported from the former gate tests).

mod common;

use common::{copy_vault, query_db, run_sb, stdout, tmp_dir, write};
use serde_json::json;
use std::fs;

const PROTOCOL: &str = "---\ntype: protocol\ndomain: {domain}\ndepth: L2\nverdict: works\n\
                        conf: 0.8\nstability: volatile\nrecheck: 2099-01-01\n---\n\n# {title}\n\n\
                        {body}\n";

struct Vault {
    path: std::path::PathBuf,
}

impl Vault {
    fn new() -> Vault {
        let tmp = tmp_dir("check");
        Vault {
            path: copy_vault(&tmp),
        }
    }
    fn s(&self) -> &str {
        self.path.to_str().unwrap()
    }
    fn teardown_path(&self, rel: &str) {
        let path = self.path.join(rel);
        if path.is_dir() {
            fs::remove_dir_all(path).unwrap();
        } else if path.exists() {
            fs::remove_file(path).unwrap();
        }
    }
}

impl Drop for Vault {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.path).ok();
    }
}

fn protocol(domain: &str, title: &str, body: &str) -> String {
    PROTOCOL
        .replace("{domain}", domain)
        .replace("{title}", title)
        .replace("{body}", body)
}

#[test]
fn clean_fixture() {
    let vault = Vault::new();
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(0), "{}", stdout(&res));
    let out = stdout(&res);
    assert!(out.contains("0 error(s)"), "{out}");
    assert!(out.contains("no index"), "{out}");
    assert!(
        out.contains("ok   plugins/domains/compliance/plugin.json [domain-card]"),
        "{out}"
    );
    assert!(
        out.contains("ok   memory/school-platforms/exp-eduportal-uz-01.md [protocol/verified]"),
        "{out}"
    );
}

#[test]
fn malformed_frontmatter_is_a_hard_error() {
    let vault = Vault::new();
    write(
        &vault.path,
        "memory/inbox/bad.md",
        "---\ntype: seed\naliases: [a, b\n---\n",
    );
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    let out = stdout(&res);
    assert!(out.contains("FAIL memory/inbox/bad.md"), "{out}");
    assert!(out.contains("unbalanced"), "{out}");
}

#[test]
fn unknown_type_fails() {
    let vault = Vault::new();
    write(
        &vault.path,
        "memory/inbox/alien.md",
        "---\ntype: alien\n---\n\n# Alien\n",
    );
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stdout(&res).contains("unknown type 'alien'"),
        "{}",
        stdout(&res)
    );
}

#[test]
fn duplicate_id_version_is_rejected() {
    let vault = Vault::new();
    let src = vault
        .path
        .join("memory/school-platforms/exp-eduportal-uz-01.md");
    let dst = vault.path.join("memory/crm/exp-eduportal-uz-01.md");
    fs::copy(&src, &dst).unwrap();
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stdout(&res).contains("concurrent version conflict"),
        "{}",
        stdout(&res)
    );
}

#[test]
fn expired_volatile_is_a_warning() {
    let vault = Vault::new();
    write(
        &vault.path,
        "memory/school-platforms/exp-old-01.md",
        "---\ntype: protocol\ndomain: school-platforms\ndepth: L2\nverdict: works\n\
           conf: 0.8\nstability: volatile\nrecheck: 2000-01-01\n---\n\n# Old fact\n",
    );
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(0), "{}", stdout(&res));
    assert!(
        stdout(&res).contains("WARN memory/school-platforms/exp-old-01.md: volatile fact expired"),
        "{}",
        stdout(&res)
    );
}

#[test]
fn lineage_without_inherited_warns() {
    let vault = Vault::new();
    write(
        &vault.path,
        "memory/school-platforms/exp-clone-01.md",
        "---\ntype: protocol\ndomain: school-platforms\ndepth: L2\nverdict: works\n\
           conf: 0.8\nrecheck: 2099-01-01\nfrom: [exp-eduportal-uz-01]\n---\n\n# Clone\n",
    );
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(0), "{}", stdout(&res));
    assert!(
        stdout(&res).contains("no 'inherited' list"),
        "{}",
        stdout(&res)
    );
}

#[test]
fn stale_index_is_a_hard_error_until_reindexed() {
    let vault = Vault::new();
    assert_eq!(run_sb(&["index", vault.s()]).status.code(), Some(0));
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(0), "{}", stdout(&res));
    assert!(stdout(&res).contains("0 error(s)"), "{}", stdout(&res));
    let seed = vault.path.join("memory/inbox/seed-wedge.md");
    let text = fs::read_to_string(&seed).unwrap();
    fs::write(&seed, format!("{text}\nEdited after indexing.\n")).unwrap();
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    let out = stdout(&res);
    assert!(out.contains("stale index"), "{out}");
    assert!(out.contains("memory/inbox/seed-wedge.md"), "{out}");
    assert_eq!(run_sb(&["index", vault.s()]).status.code(), Some(0));
    assert_eq!(run_sb(&["check", vault.s()]).status.code(), Some(0));
}

#[test]
fn new_file_after_index_is_stale() {
    let vault = Vault::new();
    assert_eq!(run_sb(&["index", vault.s()]).status.code(), Some(0));
    write(
        &vault.path,
        "memory/inbox/seed-new.md",
        "A new uncounted seed, never indexed.\n",
    );
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    let out = stdout(&res);
    assert!(out.contains("memory/inbox/seed-new.md"), "{out}");
    assert!(out.contains("stale index"), "{out}");
}

#[test]
fn index_allowlist_and_cards_table() {
    let vault = Vault::new();
    assert_eq!(run_sb(&["index", vault.s()]).status.code(), Some(0));
    let docs: Vec<Vec<String>> = query_db(&vault.path, "index.db", "SELECT path FROM documents");
    assert_eq!(docs.len(), 7, "{docs:?}");
    assert!(docs.iter().all(|r| r[0].starts_with("memory/")), "{docs:?}");
    assert!(!docs
        .iter()
        .any(|r| r[0] == "staging/exp-2026-12-21-staged-01.md"));
    assert!(!docs.iter().any(|r| r[0] == "examples/demo-protocol.md"));
    let cards: Vec<Vec<String>> = query_db(
        &vault.path,
        "index.db",
        "SELECT path FROM cards ORDER BY path",
    );
    assert_eq!(
        cards.iter().map(|r| r[0].as_str()).collect::<Vec<_>>(),
        vec![
            "plugins/domains/compliance/card.md",
            "plugins/domains/crm/card.md",
            "plugins/domains/school-platforms/card.md"
        ]
    );
    let res = run_sb(&["index", vault.s(), "--include", "examples"]);
    assert_eq!(res.status.code(), Some(0), "{}", stderr_of(&res));
    let docs: Vec<Vec<String>> = query_db(&vault.path, "index.db", "SELECT path FROM documents");
    assert!(docs.iter().any(|r| r[0] == "examples/demo-protocol.md"));
    assert_eq!(docs.len(), 8);
}

fn stderr_of(res: &std::process::Output) -> String {
    String::from_utf8_lossy(&res.stderr).into_owned()
}

/// A copy of a manifest with one key replaced (json! has no spread).
fn with(base: &serde_json::Value, key: &str, value: serde_json::Value) -> serde_json::Value {
    let mut map = base.as_object().unwrap().clone();
    map.insert(key.into(), value);
    serde_json::Value::Object(map)
}

/// A copy of a manifest with one key removed.
fn without(base: &serde_json::Value, key: &str) -> serde_json::Value {
    let mut map = base.as_object().unwrap().clone();
    map.remove(key);
    serde_json::Value::Object(map)
}

fn with_plugin(vault: &Vault, manifest: &serde_json::Value) -> std::process::Output {
    write(
        &vault.path,
        "plugins/verifiers/probe/plugin.json",
        &manifest.to_string(),
    );
    let res = run_sb(&["check", vault.s()]);
    vault.teardown_path("plugins/verifiers");
    res
}

#[test]
fn plugin_manifest_rules() {
    let vault = Vault::new();
    let base = json!({"name": "probe", "type": "verifier", "version": "0.1.0",
                      "description": "runs a probe", "hooks": ["verify"], "executes": true,
                      "failure_policy": "fail-closed",
                      "permissions": {"network": ["example.com"], "shell": false,
                                      "paths": ["raw/"]},
                      "license": "MIT"});
    let res = with_plugin(&vault, &base);
    assert_eq!(res.status.code(), Some(0), "{}", stdout(&res));
    assert!(
        stdout(&res).contains("ok   plugins/verifiers/probe/plugin.json [verifier] probe v0.1.0"),
        "{}",
        stdout(&res)
    );

    let cases: Vec<(serde_json::Value, &str)> = vec![
        (
            without(&base, "permissions"),
            "executing plugins must declare 'permissions'",
        ),
        (
            without(&base, "license"),
            "executing plugins must declare 'license'",
        ),
        (
            with(&base, "failure_policy", json!("fail-open")),
            "verifier must be fail-closed",
        ),
        (
            with(&base, "hooks", json!(["gather"])),
            "hook 'gather' not allowed for type 'verifier'",
        ),
        (
            with(
                &base,
                "permissions",
                json!({"network": ["x"], "shell": false, "fs": true}),
            ),
            "unknown permission 'fs'",
        ),
    ];
    for (manifest, expected) in cases {
        let res = with_plugin(&vault, &manifest);
        assert_eq!(res.status.code(), Some(1), "{}: {}", expected, stdout(&res));
        assert!(
            stdout(&res).contains(expected),
            "want '{expected}' in:\n{}",
            stdout(&res)
        );
    }
}

#[test]
fn intake_manifest_rules() {
    let vault = Vault::new();
    let base = json!({"name": "mail", "type": "intake", "version": "0.1.0",
                      "description": "files mail into raw/", "hooks": ["events"],
                      "executes": true, "failure_policy": "fail-open",
                      "permissions": {"network": ["imap.example.com"], "shell": false,
                                      "paths": ["raw/", "staging/"]},
                      "emits": ["observed", "commitment"], "extraction": "local",
                      "license": "MIT"});

    let run = |vault: &Vault, manifest: &serde_json::Value| {
        write(
            &vault.path,
            "plugins/intakes/mail/plugin.json",
            &manifest.to_string(),
        );
        let res = run_sb(&["check", vault.s()]);
        vault.teardown_path("plugins/intakes");
        res
    };

    let res = run(&vault, &base);
    assert_eq!(res.status.code(), Some(0), "{}", stdout(&res));
    assert!(
        stdout(&res).contains("ok   plugins/intakes/mail/plugin.json [intake] mail"),
        "{}",
        stdout(&res)
    );
    let res = run(
        &vault,
        &with(&base, "emits", json!(["observed", "verified"])),
    );
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stdout(&res).contains("emits ['verified'] not allowed"),
        "{}",
        stdout(&res)
    );
    let res = run(&vault, &with(&base, "extraction", json!("cloud")));
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stdout(&res).contains("cloud extraction"),
        "{}",
        stdout(&res)
    );
    let res = run(&vault, &without(&base, "extraction"));
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stdout(&res).contains("must declare extraction"),
        "{}",
        stdout(&res)
    );
    let res = run(&vault, &with(&base, "failure_policy", json!("fail-closed")));
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stdout(&res).contains("intake must be fail-open"),
        "{}",
        stdout(&res)
    );
    let res = run(&vault, &without(&base, "emits"));
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stdout(&res).contains("intake must declare 'emits'"),
        "{}",
        stdout(&res)
    );
}

#[test]
fn distiller_must_declare_emits() {
    let vault = Vault::new();
    write(
        &vault.path,
        "plugins/distillers/lazy/plugin.json",
        &json!({"name": "lazy", "type": "distiller", "version": "0.1.0",
                  "description": "distills trajectories", "hooks": ["distill"],
                  "failure_policy": "fail-open"})
        .to_string(),
    );
    let res = run_sb(&["check", vault.s()]);
    vault.teardown_path("plugins/distillers");
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stdout(&res).contains("distiller must declare 'emits'"),
        "{}",
        stdout(&res)
    );
}

#[test]
fn fragment_collision_fails_registry() {
    let vault = Vault::new();
    write(
        &vault.path,
        "schemas/entities/evil/pack.json",
        &json!({"types": {"protocol": {"class": "observed", "mutability": "current"}}}).to_string(),
    );
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stdout(&res).contains("collides with an existing type"),
        "{}",
        stdout(&res)
    );
}

#[test]
fn duplicate_domain_card_fails() {
    let vault = Vault::new();
    write(
        &vault.path,
        "plugins/domains/other/card.md",
        "---\nname: other\ntype: domain-card\ndomains: [compliance]\n\
           default_depth: L2\nstability_default: volatile\n---\n\n# Other\n",
    );
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(stdout(&res).contains("already claimed"), "{}", stdout(&res));
}

#[test]
fn card_without_domains_fails() {
    let vault = Vault::new();
    write(
        &vault.path,
        "plugins/domains/nodomains/card.md",
        "---\nname: nodomains\ntype: domain-card\ndefault_depth: L2\n\
           stability_default: volatile\n---\n\n# No domains\n",
    );
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    let out = stdout(&res);
    assert!(out.contains("card requires 'domains"), "{out}");
    vault.teardown_path("plugins/domains/nodomains");
}

#[test]
fn shared_alias_is_a_review_flag_never_a_merge() {
    let vault = Vault::new();
    write(
        &vault.path,
        "memory/crm/contact-ivan-two.md",
        "---\ntype: contact\ndomain: crm\nname: Ivan Petrov\naliases: [Иван]\n---\n\n\
           # Ivan Petrov\n",
    );
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(0), "{}", stdout(&res));
    let out = stdout(&res);
    assert!(out.contains("possible_duplicate"), "{out}");
    assert!(out.contains("never an automatic merge"), "{out}");
}

#[test]
fn domain_without_card_warns() {
    let vault = Vault::new();
    write(
        &vault.path,
        "memory/mystery/exp-m-01.md",
        &protocol("mystery", "Mystery", "Nothing."),
    );
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(0), "{}", stdout(&res));
    assert!(
        stdout(&res).contains("domain 'mystery' has no domain card"),
        "{}",
        stdout(&res)
    );
}

#[test]
fn staged_atom_is_validated_but_not_domain_warned() {
    let vault = Vault::new();
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(0), "{}", stdout(&res));
    let out = stdout(&res);
    assert!(
        out.contains("note staging/exp-2026-12-21-staged-01.md: staged atom"),
        "{out}"
    );
    assert!(
        !out.contains("domain 'school-platforms' has no domain card"),
        "{out}"
    );
}

#[test]
fn hot_profile_caps_fail_loudly_never_truncate() {
    let vault = Vault::new();
    write(&vault.path, "HOT.md", &"x".repeat(2200));
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(0), "{}", stdout(&res));
    assert!(
        stdout(&res).contains("ok   HOT.md [hot-profile] 2200/2200 chars"),
        "{}",
        stdout(&res)
    );
    write(&vault.path, "HOT.md", &"x".repeat(2201));
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    let out = stdout(&res);
    assert!(out.contains("HOT.md"), "{out}");
    assert!(out.contains("hard cap is 2200"), "{out}");
    assert_eq!(
        fs::read_to_string(vault.path.join("HOT.md")).unwrap().len(),
        2201
    );
    write(
        &vault.path,
        "memory/school-platforms/HOT.md",
        &"y".repeat(1376),
    );
    let res = run_sb(&["check", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    let out = stdout(&res);
    assert!(out.contains("memory/school-platforms/HOT.md"), "{out}");
    assert!(out.contains("hard cap is 1375"), "{out}");
    // HOT profiles are never indexed as atoms
    write(&vault.path, "HOT.md", "hot profile text zzzhot\n");
    fs::remove_file(vault.path.join("memory/school-platforms/HOT.md")).unwrap();
    assert_eq!(run_sb(&["index", vault.s()]).status.code(), Some(0));
    let docs: Vec<Vec<String>> = query_db(&vault.path, "index.db", "SELECT path FROM documents");
    assert!(!docs.iter().any(|r| r[0].ends_with("HOT.md")), "{docs:?}");
}
