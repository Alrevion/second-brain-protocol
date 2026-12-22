//! Hybrid retrieval, gates, shadowing, counters, trust filters:
//! ported from the former search tests.

mod common;

use common::{copy_vault, ok, query_db, run_sb, stderr, stdout, tmp_dir, write};
use rusqlite::Connection;
use sb::search::graph_boost;
use std::collections::HashMap;

struct Vault {
    path: std::path::PathBuf,
}

impl Vault {
    fn new() -> Vault {
        let tmp = tmp_dir("search");
        let path = copy_vault(&tmp);
        ok(run_sb(&["index", path.to_str().unwrap()]));
        Vault { path }
    }
    fn s(&self) -> &'static str {
        // leak per test binary is fine: tests run in one process, few vaults
        Box::leak(
            self.path
                .clone()
                .into_os_string()
                .into_string()
                .unwrap()
                .into_boxed_str(),
        )
    }
}

impl Drop for Vault {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.path).ok();
    }
}

#[test]
fn english_search_and_projection() {
    let vault = Vault::new();
    let res = ok(run_sb(&[
        "search",
        "eduportal push notifications",
        "--limit",
        "3",
        vault.s(),
    ]));
    let out = stdout(&res);
    let first = out.lines().next().unwrap();
    assert!(
        first.starts_with("1. exp-eduportal-uz-01 | verified | L3 | partial | 0.7 |"),
        "first line was: {first}"
    );
    assert!(
        first.contains("How does EduPortal behave for a parent account?"),
        "{first}"
    );
    assert!(stderr(&res).contains("no vectors"), "{}", stderr(&res));
}

#[test]
fn filters() {
    let vault = Vault::new();
    let out = stdout(&ok(run_sb(&[
        "search",
        "pilot",
        "--domain",
        "crm",
        "--type",
        "decision",
        vault.s(),
    ])));
    assert!(out.contains("decision-decline-pilot"), "{out}");
    let out = stdout(&ok(run_sb(&[
        "search",
        "Acme",
        "--cls",
        "verified",
        vault.s(),
    ])));
    assert!(out.contains("note-acme-sanctions-01"), "{out}");
    assert!(!out.contains("contact-ivan-petrov"), "{out}");
}

#[test]
fn cyrillic_trigram_channel() {
    let vault = Vault::new();
    let mut meta = std::collections::HashMap::new();
    for row in query_db(&vault.path, "index.db", "SELECT key, value FROM index_meta") {
        meta.insert(row[0].clone(), row[1].clone());
    }
    assert_eq!(meta.get("fts_trigram").map(String::as_str), Some("1"));
    let out = stdout(&ok(run_sb(&[
        "search",
        "Петров Телеграм",
        "--limit",
        "3",
        vault.s(),
    ])));
    assert!(out.contains("contact-ivan-petrov | observed"), "{out}");
    assert!(out.contains("Иван Петров"), "{out}");
}

#[test]
fn cards_are_separate_configuration_not_memory() {
    let vault = Vault::new();
    let out = stdout(&ok(run_sb(&["search", "sanctions", "--cards", vault.s()])));
    assert!(out.contains("domain cards:"), "{out}");
    assert!(
        out.contains("sanctions-fact-check | [\"compliance\"]"),
        "{out}"
    );
    let out = stdout(&ok(run_sb(&["search", "watchlist screening", vault.s()])));
    assert!(!out.contains("sanctions-fact-check"), "{out}");
    assert!(out.contains("nothing found"), "{out}");
}

#[test]
fn show_full_markdown() {
    let vault = Vault::new();
    let out = stdout(&ok(run_sb(&["show", "exp-eduportal-uz-01", vault.s()])));
    assert!(out.starts_with("---\ntype: protocol\n"), "{out}");
    assert!(out.contains("# How does EduPortal behave"), "{out}");
    let res = run_sb(&["show", "no-such-id", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stderr(&res).contains("no atom matching"),
        "{}",
        stderr(&res)
    );
}

#[test]
fn l0_gate_enforces_applicability_and_decisive_verdict() {
    let vault = Vault::new();
    let out = stdout(&ok(run_sb(&["search", "eduportal", "--l0", vault.s()])));
    assert!(out.contains("no L0-eligible memory"), "{out}");
    assert!(!out.contains("exp-eduportal"), "{out}");
    let out = stdout(&ok(run_sb(&[
        "search",
        "eduportal",
        "--l0",
        "--param",
        "country=UZ",
        vault.s(),
    ])));
    assert!(!out.contains("exp-eduportal"), "{out}");
    let out = stdout(&ok(run_sb(&[
        "search",
        "eduportal",
        "--l0",
        "--param",
        "country=KZ",
        "--param",
        "platform=eduportal.example",
        vault.s(),
    ])));
    assert!(!out.contains("exp-eduportal"), "{out}");
    let out = stdout(&ok(run_sb(&[
        "search",
        "eduportal",
        "--l0",
        "--param",
        "country=UZ",
        "--param",
        "platform=eduportal.example",
        vault.s(),
    ])));
    assert!(out.contains("exp-eduportal-uz-01"), "{out}");
    // an unresolved protocol with matching parameters is still not an answer
    let out = stdout(&ok(run_sb(&[
        "search",
        "Acme sanctions",
        "--l0",
        "--param",
        "entity=Acme",
        vault.s(),
    ])));
    assert!(out.contains("no L0-eligible memory"), "{out}");
    assert!(!out.contains("note-acme-sanctions-01"), "{out}");
}

#[test]
fn hit_gate_and_usage_counter() {
    let vault = Vault::new();
    let res = run_sb(&["hit", "exp-eduportal-uz-01", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stderr(&res).contains("parameter 'country=UZ' not supplied"),
        "{}",
        stderr(&res)
    );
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
        stderr(&res).contains("is 'UZ' in memory, 'KZ' in the question"),
        "{}",
        stderr(&res)
    );
    let out = stdout(&ok(run_sb(&[
        "hit",
        "exp-eduportal-uz-01",
        "--param",
        "country=UZ",
        "--param",
        "platform=eduportal.example",
        vault.s(),
    ])));
    assert!(
        out.contains("hit: exp-eduportal-uz-01 [verified] usage=1"),
        "{out}"
    );
    let out = stdout(&ok(run_sb(&[
        "hit",
        "exp-eduportal-uz-01",
        "--param",
        "country=UZ",
        "--param",
        "platform=eduportal.example",
        vault.s(),
    ])));
    assert!(out.contains("usage=2"), "{out}");
    let rows = query_db(
        &vault.path,
        "state.db",
        "SELECT count FROM usage WHERE path LIKE '%eduportal%'",
    );
    assert_eq!(rows, vec![vec!["2".to_string()]]);
}

#[test]
fn own_record_answers_are_labeled() {
    let vault = Vault::new();
    let res = run_sb(&["hit", "contact-ivan-petrov", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    let err = stderr(&res);
    assert!(
        err.contains("own-record answer (cls=observed) must be labeled"),
        "{err}"
    );
    assert!(err.contains("--own"), "{err}");
    let out = stdout(&ok(run_sb(&[
        "hit",
        "contact-ivan-petrov",
        "--own",
        vault.s(),
    ])));
    assert!(out.contains("[own-record (observed)]"), "{out}");
    let out = stdout(&ok(run_sb(&[
        "hit",
        "decision-decline-pilot",
        "--own",
        vault.s(),
    ])));
    assert!(out.contains("[own-record (decision)]"), "{out}");
    let out = stdout(&ok(run_sb(&[
        "hit",
        "commit-send-contract",
        "--own",
        vault.s(),
    ])));
    assert!(out.contains("[own-record (commitment)]"), "{out}");
}

#[test]
fn seed_and_unresolved_and_expired_cannot_close_l0() {
    let vault = Vault::new();
    let res = run_sb(&["hit", "seed-wedge", "--own", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stderr(&res).contains("seeds never close L0"),
        "{}",
        stderr(&res)
    );
    let res = run_sb(&[
        "hit",
        "note-acme-sanctions-01",
        "--param",
        "entity=Acme",
        vault.s(),
    ]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stderr(&res).contains("decisive verdict"),
        "{}",
        stderr(&res)
    );
    write(
        &vault.path,
        "memory/crm/commit-old.md",
        "---\ntype: commitment\ndomain: crm\ndue: 2000-01-01\nsrc: raw/x\n---\n\n\
           # Old promise\n",
    );
    ok(run_sb(&["index", vault.s()]));
    let res = run_sb(&["hit", "commit-old", "--own", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stderr(&res).contains("commitment expired on 2000-01-01"),
        "{}",
        stderr(&res)
    );
}

#[test]
fn state_survives_index_rebuild() {
    let vault = Vault::new();
    ok(run_sb(&[
        "hit",
        "decision-decline-pilot",
        "--own",
        vault.s(),
    ]));
    ok(run_sb(&["index", vault.s()]));
    let out = stdout(&ok(run_sb(&[
        "hit",
        "decision-decline-pilot",
        "--own",
        vault.s(),
    ])));
    assert!(out.contains("usage=2"), "{out}");
    // counters and run-log live only in state.db, never in the rebuildable index
    let tables: Vec<Vec<String>> = query_db(
        &vault.path,
        "index.db",
        "SELECT name FROM sqlite_master WHERE type='table'",
    );
    let names: Vec<&str> = tables.iter().map(|r| r[0].as_str()).collect();
    assert!(!names.contains(&"usage"), "{names:?}");
    assert!(!names.contains(&"runs"), "{names:?}");
    let rows = query_db(&vault.path, "state.db", "SELECT COUNT(*) FROM usage");
    assert_eq!(rows, vec![vec!["1".to_string()]]);
}

#[test]
fn version_shadowing_is_computed_not_edited() {
    let vault = Vault::new();
    write(
        &vault.path,
        "memory/school-platforms/exp-eduportal-uz-01-v2.md",
        "---\ntype: protocol\ndomain: school-platforms\ndepth: L3\nverdict: works\n\
           conf: 0.85\nstability: volatile\nrecheck: 2099-01-01\n\
           parameters: {country: UZ, platform: eduportal.example}\n\
           changes: [re-ran after app update]\n---\n\n# EduPortal v2\n",
    );
    let out = stdout(&ok(run_sb(&["index", vault.s()])));
    assert!(out.contains("1 shadowed version(s)"), "{out}");
    let rows = query_db(
        &vault.path,
        "index.db",
        "SELECT path, shadowed FROM documents WHERE doc_id='exp-eduportal-uz-01'",
    );
    let get = |p: &str| rows.iter().find(|r| r[0] == p).unwrap()[1].clone();
    assert_eq!(get("memory/school-platforms/exp-eduportal-uz-01.md"), "1");
    assert_eq!(
        get("memory/school-platforms/exp-eduportal-uz-01-v2.md"),
        "0"
    );
    let out = stdout(&ok(run_sb(&[
        "search",
        "eduportal",
        "--limit",
        "10",
        vault.s(),
    ])));
    assert_eq!(out.matches("exp-eduportal-uz-01 |").count(), 1);
    let out = stdout(&ok(run_sb(&[
        "search",
        "eduportal",
        "--limit",
        "10",
        "--history",
        vault.s(),
    ])));
    assert_eq!(out.matches("exp-eduportal-uz-01 |").count(), 2);
    assert!(out.contains("SHADOWED"), "{out}");
    let out = stdout(&ok(run_sb(&["show", "exp-eduportal-uz-01", vault.s()])));
    assert!(out.contains("EduPortal v2"), "{out}");
    // the old version file itself is untouched
    let old = std::fs::read_to_string(
        vault
            .path
            .join("memory/school-platforms/exp-eduportal-uz-01.md"),
    )
    .unwrap();
    assert!(!old.contains("changes"), "{old}");
}

#[test]
fn explicit_supersession_hides_the_old_atom() {
    let vault = Vault::new();
    write(
        &vault.path,
        "memory/crm/decision-decline-pilot-2.md",
        "---\ntype: decision\ndomain: crm\ndate: 2026-12-21\n\
           supersedes: decision-decline-pilot\n\
           basis: record of a revised decision\n---\n\n# We still decline the pilot\n",
    );
    ok(run_sb(&["index", vault.s()]));
    let rows = query_db(
        &vault.path,
        "index.db",
        "SELECT doc_id, shadowed FROM documents WHERE doc_id LIKE \
                         'decision-decline%' ORDER BY doc_id",
    );
    let get = |id: &str| rows.iter().find(|r| r[0] == id).unwrap()[1].clone();
    assert_eq!(get("decision-decline-pilot"), "1");
    assert_eq!(get("decision-decline-pilot-2"), "0");
    let out = stdout(&ok(run_sb(&[
        "search",
        "declined bespoke pilot",
        vault.s(),
    ])));
    assert!(!out.contains("decision-decline-pilot |"), "{out}");
    let out = stdout(&ok(run_sb(&[
        "search",
        "declined bespoke pilot",
        "--history",
        vault.s(),
    ])));
    assert!(out.contains("SHADOWED"), "{out}");
    let res = run_sb(&["hit", "decision-decline-pilot", "--own", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(stderr(&res).contains("shadowed"), "{}", stderr(&res));
}

#[test]
fn expired_volatile_is_flagged_downranked_and_blocked() {
    let vault = Vault::new();
    write(
        &vault.path,
        "memory/school-platforms/exp-old-01.md",
        "---\ntype: protocol\ndomain: school-platforms\ndepth: L2\nverdict: works\n\
           conf: 0.8\nstability: volatile\nrecheck: 2000-01-01\n---\n\n\
           # zzexpired fact\n",
    );
    ok(run_sb(&["index", vault.s()]));
    let out = stdout(&ok(run_sb(&["search", "zzexpired", vault.s()])));
    assert!(out.contains("EXPIRED"), "{out}");
    let out = stdout(&ok(run_sb(&["search", "zzexpired", "--l0", vault.s()])));
    assert!(!out.contains("zzexpired"), "{out}");
    let res = run_sb(&["hit", "exp-old-01", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stderr(&res).contains("expired on 2000-01-01"),
        "{}",
        stderr(&res)
    );
}

#[test]
fn scope_and_local_filters() {
    let vault = Vault::new();
    write(
        &vault.path,
        "memory/crm/decision-private.md",
        "---\ntype: decision\ndomain: crm\nscope: private\nbasis: record\n---\n\n\
           # zzprivate\n",
    );
    write(
        &vault.path,
        "memory/crm/decision-client.md",
        "---\ntype: decision\ndomain: crm\nscope: client:acme\nbasis: record\n---\n\n\
           # zzclientacme\n",
    );
    write(
        &vault.path,
        "memory/crm/decision-local.md",
        "---\ntype: decision\ndomain: crm\nlocal: true\nbasis: record\n---\n\n\
           # zzlocalonly\n",
    );
    ok(run_sb(&["index", vault.s()]));
    let out = stdout(&ok(run_sb(&["search", "zzprivate", vault.s()])));
    assert!(out.contains("nothing found"), "{out}");
    let out = stdout(&ok(run_sb(&[
        "search",
        "zzprivate",
        "--scope",
        "private",
        vault.s(),
    ])));
    assert!(out.contains("decision-private | decision"), "{out}");
    let out = stdout(&ok(run_sb(&[
        "search",
        "zzprivate",
        "--scope",
        "client:acme",
        vault.s(),
    ])));
    assert!(!out.contains("decision-private"), "{out}");
    let out = stdout(&ok(run_sb(&["search", "zzclientacme", vault.s()])));
    assert!(!out.contains("decision-client"), "{out}");
    let out = stdout(&ok(run_sb(&[
        "search",
        "zzclientacme",
        "--scope",
        "client:acme",
        vault.s(),
    ])));
    assert!(out.contains("decision-client"), "{out}");
    let out = stdout(&ok(run_sb(&[
        "search",
        "zzclientacme",
        "--scope",
        "private",
        vault.s(),
    ])));
    assert!(!out.contains("decision-client"), "{out}");
    let out = stdout(&ok(run_sb(&["search", "zzlocalonly", vault.s()])));
    assert!(!out.contains("decision-local"), "{out}");
    let out = stdout(&ok(run_sb(&[
        "search",
        "zzlocalonly",
        "--local",
        vault.s(),
    ])));
    assert!(out.contains("decision-local"), "{out}");
    let res = run_sb(&["show", "decision-local", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(stderr(&res).contains("local-only"), "{}", stderr(&res));
    let out = stdout(&ok(run_sb(&[
        "show",
        "decision-local",
        "--local",
        vault.s(),
    ])));
    assert!(out.contains("zzlocalonly"), "{out}");
    let res = run_sb(&["hit", "decision-local", "--own", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(stderr(&res).contains("local-only"), "{}", stderr(&res));
    let out = stdout(&ok(run_sb(&[
        "hit",
        "decision-local",
        "--own",
        "--local",
        vault.s(),
    ])));
    assert!(out.contains("[own-record (decision)]"), "{out}");
}

#[test]
fn run_log_and_audit() {
    let vault = Vault::new();
    let out = stdout(&ok(run_sb(&[
        "run",
        "--depth",
        "L1",
        "--question",
        "how to cook eggs",
        vault.s(),
    ])));
    assert!(out.contains("run-log entry run-1 filed"), "{out}");
    let res = run_sb(&["run", "--depth", "L0", "--question", "bad", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    ok(run_sb(&[
        "run",
        "--depth",
        "L3",
        "--question",
        "big test with no output",
        vault.s(),
    ]));
    ok(run_sb(&[
        "hit",
        "exp-eduportal-uz-01",
        "--param",
        "country=UZ",
        "--param",
        "platform=eduportal.example",
        vault.s(),
    ]));
    let out = stdout(&ok(run_sb(&["audit", vault.s(), "--stale-days", "0"])));
    assert!(out.contains("staging backlog: 1 file(s)"), "{out}");
    assert!(out.contains("stale seeds"), "{out}");
    assert!(out.contains("seed-wedge"), "{out}");
    assert!(out.contains("runs by declared depth: L1=1, L3=1"), "{out}");
    assert!(
        out.contains("possible over-runs (declared L3/L4, no refs): 1"),
        "{out}"
    );
    assert!(out.contains("L0 hits"), "{out}");
    assert!(out.contains("exp-eduportal-uz-01.md"), "{out}");
    assert!(out.contains("domains without a domain card: none"), "{out}");
}

#[test]
fn audit_without_state() {
    let vault = Vault::new();
    let out = stdout(&ok(run_sb(&["audit", vault.s(), "--stale-days", "0"])));
    assert!(out.contains("no state.db"), "{out}");
    assert!(out.contains("clean"), "{out}");
}

#[test]
fn registry_projection_write_preserves_manual_and_is_not_indexed() {
    let vault = Vault::new();
    let out = stdout(&ok(run_sb(&["registry", "school-platforms", vault.s()])));
    assert!(out.contains("registered-account flow probe"), "{out}");
    assert!(out.contains("[[exp-eduportal-uz-01]]"), "{out}");
    let target = vault.path.join("memory/school-platforms/tried-methods.md");
    ok(run_sb(&[
        "registry",
        "school-platforms",
        "--write",
        target.to_str().unwrap(),
        vault.s(),
    ]));
    let text = std::fs::read_to_string(&target).unwrap();
    assert!(text.contains("type: registry"), "{text}");
    assert!(text.contains("registered-account flow probe"), "{text}");
    std::fs::write(&target, format!("{text}\nManual note: keep me.\n")).unwrap();
    ok(run_sb(&[
        "registry",
        "school-platforms",
        "--write",
        target.to_str().unwrap(),
        vault.s(),
    ]));
    assert!(std::fs::read_to_string(&target)
        .unwrap()
        .contains("Manual note: keep me."));
    ok(run_sb(&["index", vault.s()]));
    let docs: Vec<Vec<String>> = query_db(&vault.path, "index.db", "SELECT path FROM documents");
    assert!(!docs
        .iter()
        .any(|r| r[0] == "memory/school-platforms/tried-methods.md"));
    let out = stdout(&ok(run_sb(&["check", vault.s()])));
    assert!(out.contains("0 error(s)"), "{out}");
}

#[test]
fn graph_boost_formula_is_bounded_and_decays() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute("CREATE TABLE links(src TEXT, dst TEXT)", [])
        .unwrap();
    let mut edges: Vec<(String, String)> = (1..=20)
        .map(|i| ("hub".to_string(), format!("leaf{i}")))
        .collect();
    edges.push(("seed-a".into(), "target".into()));
    edges.push(("seed-b".into(), "target".into()));
    for (src, dst) in &edges {
        conn.execute("INSERT INTO links VALUES (?,?)", [src, dst])
            .unwrap();
    }
    let scores: HashMap<String, f64> = HashMap::from([
        ("hub".to_string(), 1.0),
        ("seed-a".to_string(), 1.0),
        ("seed-b".to_string(), 0.5),
    ]);
    let boosts = graph_boost(&conn, &scores);
    let expected_leaf = 0.3 * 1.0 / (2.0_f64 + 1.0).log2();
    assert!(
        (boosts["leaf1"] - expected_leaf).abs() < 1e-9,
        "{:?}",
        boosts
    );
    let expected_target = 0.3 * 1.0 / (2.0_f64 + 2.0).log2();
    assert!(
        (boosts["target"] - expected_target).abs() < 1e-9,
        "{:?}",
        boosts
    );
    assert!(
        *boosts
            .values()
            .max_by(|a, b| a.partial_cmp(b).unwrap())
            .unwrap()
            <= 0.3
    );
    assert!(!boosts.contains_key("hub"));
}

#[test]
fn bad_scope_and_include_search_flag() {
    let vault = Vault::new();
    let res = run_sb(&["search", "eduportal", "--scope", "banana", vault.s()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(stderr(&res).contains("bad --scope"), "{}", stderr(&res));
    let out = stdout(&ok(run_sb(&["search", "demo example protocol", vault.s()])));
    assert!(!out.contains("demo-protocol"), "{out}");
    ok(run_sb(&["index", vault.s(), "--include", "examples"]));
    let out = stdout(&ok(run_sb(&["search", "demo example protocol", vault.s()])));
    assert!(out.contains("demo-protocol"), "{out}");
}
