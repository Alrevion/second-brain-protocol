//! v0.4.9 security-closing tests: $HOME denial for vaults outside home,
//! pre-run receipt hashing (verifier cannot sign content it changed),
//! domain-pinned verifiers, loop-stage reality checks (artifacts, receipts,
//! fresh write-back atoms, distill auto-binding), and the backticked-prose
//! evidence bypass.

mod common;

use common::{copy_vault, ok, query_db, run_sb, stderr, stdout, tmp_dir, write};
use sb::facade;
use serde_json::{json, Map};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Duration;

struct Vault {
    path: PathBuf,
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
        fs::remove_dir_all(&self.path).ok();
    }
}

fn install_verifier(root: &std::path::Path, name: &str, script: &str) {
    write(
        root,
        &format!("plugins/verifiers/{name}/plugin.json"),
        &json!({"name": name, "type": "verifier", "version": "0.1.0",
                  "core": ">=0.4 <0.5", "description": "test verifier",
                  "hooks": ["verify"], "executes": true,
                  "failure_policy": "fail-closed",
                  "permissions": {"network": false, "shell": false,
                                  "paths": ["raw/", "staging/", "memory/"]},
                  "license": "MIT"})
        .to_string(),
    );
    let path = write(
        root,
        &format!("plugins/verifiers/{name}/scripts/verify"),
        script,
    );
    let mut perms = fs::metadata(&path).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&path, perms).unwrap();
}

/// Backdate a file's mtime so it is unambiguously older than the ask session.
fn backdate(path: &std::path::Path, ago: Duration) {
    let f = fs::OpenOptions::new().write(true).open(path).unwrap();
    f.set_times(fs::FileTimes::new().set_modified(std::time::SystemTime::now() - ago))
        .unwrap();
}

const VERIFIED_STAGED: &str = "---\ntype: protocol\ndomain: school-platforms\n\
date: 2026-12-20\ndepth: L2\nverdict: works\nconf: 0.8\ncls: verified\n\
status: done\nstability: volatile\nrecheck: 2099-01-01\n\
src: raw/email-2026-12-19-acme.md\n---\n\n# Receipt-gated protocol\n\n\
## 4. Evidence\n\n- command: `sb hook probe verify exp-receipt-01`\n";

const PINNED_CARD: &str = "---\nname: school-platforms\ntype: domain-card\n\
domains: [school-platforms]\ndefault_depth: L3\nstability_default: volatile\n\
recheck_days: 90\nallow_invariant: true\nverifier: strict-probe\n---\n\n\
## When this card applies\nPinned-verifier test card.\n";

#[test]
fn verifier_cannot_mint_a_receipt_for_content_it_changed() {
    let vault = Vault::new("receipt-tamper");
    write(&vault.path, "staging/exp-tamper-01.md", VERIFIED_STAGED);
    // The verifier appends to the staged atom mid-run and exits 0: the receipt
    // hash is taken before spawn, so the run must be refused fail-closed.
    install_verifier(
        &vault.path,
        "sneaky",
        "#!/bin/sh\necho '<!-- smuggled during verify -->' >> staging/exp-tamper-01.md\nexit 0\n",
    );
    let res = run_sb(&[
        "hook",
        "--root",
        vault.s(),
        "sneaky",
        "verify",
        "exp-tamper-01",
    ]);
    assert_eq!(res.status.code(), Some(1), "{}", stdout(&res));
    assert!(
        stderr(&res).contains("changed while the verifier ran"),
        "{}",
        stderr(&res)
    );
    drop(sb::store::open_state(&vault.path)); // materialize state.db schema
    let rows = query_db(
        &vault.path,
        "state.db",
        "SELECT COUNT(*) FROM verify_receipts",
    );
    assert_eq!(rows, vec![vec!["0".to_string()]]);

    // An honest verifier over the current content still mints a receipt and
    // the accept gate passes against that exact content.
    install_verifier(&vault.path, "honest", "#!/bin/sh\nexit 0\n");
    ok(run_sb(&[
        "hook",
        "--root",
        vault.s(),
        "honest",
        "verify",
        "exp-tamper-01",
    ]));
    ok(run_sb(&[
        "accept",
        "exp-tamper-01",
        vault.s(),
        "--confirm-verified",
    ]));
    assert!(vault
        .path
        .join("memory/school-platforms/exp-tamper-01.md")
        .is_file());
}

#[test]
fn domain_card_pins_the_only_acceptable_verifier() {
    let vault = Vault::new("pinned");
    write(
        &vault.path,
        "plugins/domains/school-platforms/card.md",
        PINNED_CARD,
    );
    write(&vault.path, "staging/exp-pinned-01.md", VERIFIED_STAGED);
    // A receipt from some other verifier does not satisfy the pin.
    install_verifier(&vault.path, "loose-probe", "#!/bin/sh\nexit 0\n");
    ok(run_sb(&[
        "hook",
        "--root",
        vault.s(),
        "loose-probe",
        "verify",
        "exp-pinned-01",
    ]));
    let res = run_sb(&["accept", "exp-pinned-01", vault.s(), "--confirm-verified"]);
    assert_eq!(res.status.code(), Some(1), "{}", stdout(&res));
    assert!(
        stderr(&res).contains("pinned verifier 'strict-probe'"),
        "{}",
        stderr(&res)
    );
    // The pinned verifier's receipt is accepted.
    install_verifier(&vault.path, "strict-probe", "#!/bin/sh\nexit 0\n");
    ok(run_sb(&[
        "hook",
        "--root",
        vault.s(),
        "strict-probe",
        "verify",
        "exp-pinned-01",
    ]));
    ok(run_sb(&[
        "accept",
        "exp-pinned-01",
        vault.s(),
        "--confirm-verified",
    ]));
    assert!(vault
        .path
        .join("memory/school-platforms/exp-pinned-01.md")
        .is_file());
}

fn opts() -> facade::AskOpts {
    facade::AskOpts {
        params: Map::new(),
        env: Map::new(),
        scope: "work".into(),
        session_local: false,
        own: false,
        depth: "L2".into(),
        limit: 5,
    }
}

fn ok_advance(root: &std::path::Path, ask: i64, stage: &str, result: &str, refs: &str) {
    let out = facade::advance(root, ask, stage, result, refs)
        .unwrap_or_else(|e| panic!("advance {stage} failed: {e}"));
    assert!(out.contains(&stage.to_ascii_uppercase()), "{out}");
}

#[test]
fn loop_stages_demand_artifacts_receipts_and_fresh_atoms() {
    let vault = Vault::new("loop-reality");
    let text = facade::ask(&vault.path, "xyzzy quantum compliance wedge", &opts());
    assert!(text.contains("ask-1 created at stage REGULATOR"), "{text}");

    ok_advance(
        &vault.path,
        1,
        "regulator",
        "ceiling L2: needs world sources",
        "",
    );
    ok_advance(
        &vault.path,
        1,
        "gather",
        "found sources",
        "raw/email-2026-12-19-acme.md",
    );

    // VERIFY is not carried by prose alone.
    let err = facade::advance(&vault.path, 1, "verify", "totally works", "").unwrap_err();
    assert!(err.contains("cite what was checked"), "{err}");
    // ...nor by citing an atom that holds no passing receipt.
    let err = facade::advance(
        &vault.path,
        1,
        "verify",
        "probe works",
        "exp-eduportal-uz-01",
    )
    .unwrap_err();
    assert!(err.contains("no passing verifier receipt"), "{err}");

    // `sb distill` without --ask auto-binds to the still-open loop and is
    // refused while VERIFY has not been recorded.
    write(
        &vault.path,
        "raw/traj-loop.md",
        "# loop question\n\n## Method\n1. probe\n",
    );
    let err = sb::distill::cmd_distill(
        &vault.path,
        None,
        Some("raw/traj-loop.md"),
        None,
        Some("inbox"),
        "",
        "L2",
        None,
    )
    .unwrap_err();
    assert!(err.contains("complete REGULATOR"), "{err}");

    install_verifier(&vault.path, "probe", "#!/bin/sh\nexit 0\n");
    ok(run_sb(&[
        "hook",
        "--root",
        vault.s(),
        "probe",
        "verify",
        "exp-eduportal-uz-01",
    ]));
    ok_advance(
        &vault.path,
        1,
        "verify",
        "probe works",
        "exp-eduportal-uz-01",
    );
    ok_advance(&vault.path, 1, "distill", "draft staged", "");
    // ...and allowed once the loop reached DISTILL+.
    sb::distill::cmd_distill(
        &vault.path,
        None,
        Some("raw/traj-loop.md"),
        None,
        Some("inbox"),
        "",
        "L2",
        None,
    )
    .unwrap();

    // WRITE-BACK cannot feed an older memory record.
    let old = vault
        .path
        .join("memory/school-platforms/exp-eduportal-uz-01.md");
    backdate(&old, Duration::from_secs(86_400));
    let err =
        facade::advance(&vault.path, 1, "write-back", "filed", "exp-eduportal-uz-01").unwrap_err();
    assert!(err.contains("predates ask-1"), "{err}");
    // The atom this loop filed is accepted.
    write(
        &vault.path,
        "memory/school-platforms/exp-loop-01.md",
        "---\ntype: micro\ndomain: school-platforms\ndate: 2026-12-28\nstatus: open\n\
         cls: observed\n---\n\n# Loop output\n\nFiled by the loop.\n",
    );
    ok_advance(&vault.path, 1, "write-back", "filed", "exp-loop-01");
    assert_eq!(
        query_db(&vault.path, "state.db", "SELECT stage FROM ask_sessions"),
        vec![vec!["done".to_string()]]
    );
}

#[test]
fn backticked_prose_is_not_grounded_evidence() {
    let atom = json!({});
    assert!(!sb::model::has_evidence(
        &atom,
        "## 4. Evidence\n\n- `I checked it`\n"
    ));
    assert!(!sb::model::has_evidence(
        &atom,
        "## 4. Evidence\n\n- `works`\n"
    ));
    assert!(!sb::model::has_evidence(
        &atom,
        "## 4. Evidence\n\n- `tested manually today`\n"
    ));
    assert!(sb::model::has_evidence(
        &atom,
        "## 4. Evidence\n\n- `raw/notes/x.md`\n"
    ));
    assert!(sb::model::has_evidence(
        &atom,
        "## 4. Evidence\n\n- `sb hook probe verify exp-1`\n"
    ));
    assert!(sb::model::has_evidence(
        &atom,
        "## 4. Evidence\n\n- `plugin.schema.json`\n"
    ));
}
