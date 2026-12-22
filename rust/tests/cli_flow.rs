//! Founder-os walkthrough (DESIGN-JOURNAL §11):
//! capture -> promote -> accept -> L0 (ported from the former suite).

mod common;

use common::{copy_dir, fixture, ok, query_db, run_sb, stderr, stdout, tmp_dir};
use std::fs;
use std::path::PathBuf;

#[test]
fn init_capture_promote_accept_l0() {
    let tmp = tmp_dir("cliflow");
    let vault = tmp.join("vault");

    let res = ok(run_sb(&["init", vault.to_str().unwrap()]));
    assert!(stdout(&res).contains("initialized"), "{}", stdout(&res));
    for rel in [
        "memory/inbox",
        "raw",
        "plugins/domains",
        "plugins/intakes",
        "staging",
        "templates",
        "schemas",
        ".sb",
    ] {
        assert!(vault.join(rel).is_dir(), "missing dir: {rel}");
    }
    assert!(vault.join("schemas/type-registry.json").exists());
    assert!(fs::read_to_string(vault.join(".gitignore"))
        .unwrap()
        .contains(".sb/"));
    copy_dir(
        &fixture().join("plugins/domains/school-platforms"),
        &vault.join("plugins/domains/school-platforms"),
    );

    let res = ok(run_sb(&[
        "capture",
        "maybe compliance tooling is a better wedge than a pilot",
        vault.to_str().unwrap(),
    ]));
    assert!(
        stdout(&res).contains("captured: memory/inbox/seed-"),
        "{}",
        stdout(&res)
    );
    let seed_path: PathBuf = fs::read_dir(vault.join("memory/inbox"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("seed-")
        })
        .expect("seed file exists");
    let seed_id = seed_path
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(!fs::read_to_string(&seed_path).unwrap().starts_with("---"));

    ok(run_sb(&["index", vault.to_str().unwrap()]));
    let out = stdout(&ok(run_sb(&[
        "search",
        "compliance wedge",
        vault.to_str().unwrap(),
    ])));
    assert!(out.contains(&seed_id), "{out}");
    let res = run_sb(&["hit", &seed_id, "--own", vault.to_str().unwrap()]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stderr(&res).contains("seeds never close L0"),
        "{}",
        stderr(&res)
    );

    let res = ok(run_sb(&[
        "promote",
        &seed_id,
        "would anyone pay for compliance tooling?",
        vault.to_str().unwrap(),
    ]));
    assert!(
        stdout(&res).contains(&format!("promoted: seed {seed_id}")),
        "{}",
        stdout(&res)
    );
    let staged_path: PathBuf = fs::read_dir(vault.join("staging"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.file_name().unwrap().to_string_lossy().starts_with("exp-"))
        .expect("staged protocol exists");
    let staged_text = fs::read_to_string(&staged_path).unwrap();
    assert!(
        staged_text.contains(&format!("from: [{seed_id}]")),
        "{staged_text}"
    );
    assert!(
        staged_text.contains(&format!("inherited: [{seed_id}]")),
        "{staged_text}"
    );

    let res = ok(run_sb(&["check", vault.to_str().unwrap()]));
    assert!(stdout(&res).contains("0 error(s)"), "{}", stdout(&res));
    ok(run_sb(&["index", vault.to_str().unwrap()]));
    let docs: Vec<Vec<String>> = query_db(&vault, "index.db", "SELECT path FROM documents");
    assert_eq!(
        docs.iter().map(|r| r[0].as_str()).collect::<Vec<_>>(),
        vec![format!("memory/inbox/{seed_id}.md")], // staging not indexed
        "{docs:?}"
    );
    let out = stdout(&ok(run_sb(&[
        "audit",
        vault.to_str().unwrap(),
        "--stale-days",
        "0",
    ])));
    assert!(out.contains("staging backlog: 1 file(s)"), "{out}");
    assert!(out.contains(&seed_id), "{out}");

    // review accepts the staged protocol: fill verdict, route to the domain,
    // move to Tier A
    let accepted = staged_text
        .replace("domain: inbox", "domain: school-platforms")
        .replace("verdict: unresolved", "verdict: works")
        .replace("conf: 0.3", "conf: 0.7")
        .replace("status: open", "status: done")
        .replace(
            "## 3. Method",
            "## 3. Method\nmethod: founder pricing interview (5 calls)",
        );
    let protocol_path = vault
        .join("memory/school-platforms")
        .join(staged_path.file_name().unwrap());
    fs::create_dir_all(protocol_path.parent().unwrap()).unwrap();
    fs::write(&protocol_path, accepted).unwrap();
    fs::remove_file(&staged_path).unwrap();
    assert!(!fs::read_to_string(&seed_path).unwrap().starts_with("---"));
    ok(run_sb(&["index", vault.to_str().unwrap()]));

    let res = ok(run_sb(&["check", vault.to_str().unwrap()]));
    assert!(stdout(&res).contains("0 error(s)"), "{}", stdout(&res));
    let out = stdout(&ok(run_sb(&[
        "audit",
        vault.to_str().unwrap(),
        "--stale-days",
        "0",
    ])));
    assert!(out.contains("stale seeds: none"), "{out}");
    assert!(out.contains("staging backlog: 0 file(s)"), "{out}");

    let meta = query_db(
        &vault,
        "index.db",
        &format!("SELECT meta FROM documents WHERE doc_id='{seed_id}'"),
    );
    let protocol_stem = protocol_path
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(
        meta[0][0].contains(&protocol_stem), // computed spawned, seed file untouched
        "{}",
        meta[0][0]
    );

    let out = stdout(&ok(run_sb(&[
        "search",
        "would anyone pay",
        vault.to_str().unwrap(),
    ])));
    let entity_id = protocol_stem.split("-v").next().unwrap().to_string();
    assert!(out.contains(&entity_id), "{out}");
    let out = stdout(&ok(run_sb(&[
        "hit",
        &protocol_stem,
        vault.to_str().unwrap(),
    ])));
    assert!(out.contains("[verified] usage=1"), "{out}");

    let out = stdout(&ok(run_sb(&["doctor", vault.to_str().unwrap()])));
    assert!(out.contains(&format!("sb {}", sb::VERSION)), "{out}");
    assert!(out.contains("registry:"), "{out}");
    assert!(out.contains("doctor: ok"), "{out}");

    fs::remove_dir_all(&tmp).ok();
}
