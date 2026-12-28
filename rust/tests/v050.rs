//! v0.4.10 follow-up tests: abandoned ask sessions stop gating distill,
//! VERIFY refuses fabricated refs, and VERIFY honors the domain card's
//! pinned verifier.

mod common;

use common::{copy_vault, ok, run_sb, tmp_dir, write};
use sb::facade;
use serde_json::{json, Map};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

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

const PINNED_CARD: &str = "---\nname: school-platforms\ntype: domain-card\n\
domains: [school-platforms]\ndefault_depth: L3\nstability_default: volatile\n\
recheck_days: 90\nallow_invariant: true\nverifier: strict-probe\n---\n\n\
## When this card applies\nPinned-verifier test card.\n";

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

#[test]
fn abandoned_ask_unblocks_distill() {
    let vault = Vault::new("abandon");
    // A casual `ask` escalates and opens a loop at REGULATOR…
    let text = facade::ask(&vault.path, "xyzzy quantum compliance wedge", &opts());
    assert!(text.contains("ask-1 created at stage REGULATOR"), "{text}");
    write(
        &vault.path,
        "raw/traj-abandon.md",
        "# unrelated question\n\n## Method\n1. probe\n",
    );
    // …and plain `sb distill` without --ask refuses while it is open.
    let err = sb::distill::cmd_distill(
        &vault.path,
        None,
        Some("raw/traj-abandon.md"),
        None,
        Some("inbox"),
        "",
        "L2",
        None,
    )
    .unwrap_err();
    assert!(err.contains("complete REGULATOR"), "{err}");
    assert!(err.contains("--stage abandon"), "{err}");

    // ABANDON closes the loop without dummy stages (no --result needed)…
    let out = facade::advance(&vault.path, 1, "abandon", "", "").unwrap();
    assert!(out.contains("ABANDONED"), "{out}");
    // …distilling works again…
    sb::distill::cmd_distill(
        &vault.path,
        None,
        Some("raw/traj-abandon.md"),
        None,
        Some("inbox"),
        "",
        "L2",
        None,
    )
    .unwrap();
    // …the closed loop refuses further stage advances…
    let err = facade::advance(&vault.path, 1, "regulator", "ceiling L2: retry", "").unwrap_err();
    assert!(err.contains("already closed (stage abandoned)"), "{err}");
    // …abandoning twice is refused…
    let err = facade::advance(&vault.path, 1, "abandon", "", "").unwrap_err();
    assert!(err.contains("already closed (stage abandoned)"), "{err}");
    // …and an explicitly abandoned --ask never gates distill either.
    sb::distill::cmd_distill(
        &vault.path,
        None,
        Some("raw/traj-abandon.md"),
        None,
        Some("inbox"),
        "",
        "L2",
        Some(1),
    )
    .unwrap();
}

#[test]
fn verify_stage_rejects_fabricated_refs() {
    let vault = Vault::new("fabricated");
    facade::ask(&vault.path, "xyzzy quantum compliance wedge", &opts());
    facade::advance(
        &vault.path,
        1,
        "regulator",
        "ceiling L2: needs world sources",
        "",
    )
    .unwrap();
    facade::advance(
        &vault.path,
        1,
        "gather",
        "found sources",
        "raw/email-2026-12-19-acme.md",
    )
    .unwrap();
    // A fabricated token must not carry the VERIFY stage.
    let err = facade::advance(
        &vault.path,
        1,
        "verify",
        "totally works",
        "nonexistent-atom-42",
    )
    .unwrap_err();
    assert!(
        err.contains("no such file or atom exists under the vault"),
        "{err}"
    );
    // A real external citation (URL) is a checkable artifact and carries it.
    facade::advance(
        &vault.path,
        1,
        "verify",
        "probe works",
        "https://example.com/probe",
    )
    .unwrap();
    let stage = facade::loop_stage(&vault.path, 1).unwrap();
    assert_eq!(stage, "distill");
}

#[test]
fn verify_stage_honors_domain_verifier_pin() {
    let vault = Vault::new("pin-verify");
    write(
        &vault.path,
        "plugins/domains/school-platforms/card.md",
        PINNED_CARD,
    );
    facade::ask(&vault.path, "xyzzy quantum compliance wedge", &opts());
    facade::advance(
        &vault.path,
        1,
        "regulator",
        "ceiling L2: needs world sources",
        "",
    )
    .unwrap();
    facade::advance(
        &vault.path,
        1,
        "gather",
        "found sources",
        "raw/email-2026-12-19-acme.md",
    )
    .unwrap();
    // A receipt from some other verifier does not satisfy the pin at VERIFY.
    install_verifier(&vault.path, "loose-probe", "#!/bin/sh\nexit 0\n");
    ok(run_sb(&[
        "hook",
        "--root",
        vault.s(),
        "loose-probe",
        "verify",
        "exp-eduportal-uz-01",
    ]));
    let err = facade::advance(
        &vault.path,
        1,
        "verify",
        "probe works",
        "exp-eduportal-uz-01",
    )
    .unwrap_err();
    assert!(
        err.contains("domain-pinned verifier 'strict-probe'"),
        "{err}"
    );
    // The pinned verifier's receipt carries the stage.
    install_verifier(&vault.path, "strict-probe", "#!/bin/sh\nexit 0\n");
    ok(run_sb(&[
        "hook",
        "--root",
        vault.s(),
        "strict-probe",
        "verify",
        "exp-eduportal-uz-01",
    ]));
    facade::advance(
        &vault.path,
        1,
        "verify",
        "probe works",
        "exp-eduportal-uz-01",
    )
    .unwrap();
    let stage = facade::loop_stage(&vault.path, 1).unwrap();
    assert_eq!(stage, "distill");
}
