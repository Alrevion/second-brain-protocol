//! v0.4.8 gates-over-prompts tests: verifier receipts, grounded evidence,
//! code-gated loop stages, sandbox env/path containment, and structured
//! distillation.

mod common;

use common::{copy_vault, ok, query_db, run_sb, stderr, stdout, tmp_dir, write};
use sb::facade;
use serde_json::{json, Map};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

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
        std::fs::remove_dir_all(&self.path).ok();
    }
}

fn install_verifier(root: &std::path::Path, name: &str, script: &str) {
    write(
        root,
        &format!("plugins/verifiers/{name}/plugin.json"),
        &json!({"name": name, "type": "verifier", "version": "0.1.0",
                  "core": ">=0.3 <0.4", "description": "test verifier",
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

const VERIFIED_STAGED: &str = "---\ntype: protocol\ndomain: school-platforms\n\
date: 2026-12-20\ndepth: L2\nverdict: works\nconf: 0.8\ncls: verified\n\
status: done\nstability: volatile\nrecheck: 2099-01-01\n\
src: raw/email-2026-12-19-acme.md\n---\n\n# Receipt-gated protocol\n\n\
## 4. Evidence\n\n- command: `sb hook probe verify exp-receipt-01`\n";

#[test]
fn verified_accept_requires_passing_verifier_receipt() {
    let vault = Vault::new("receipt");
    write(&vault.path, "staging/exp-receipt-01.md", VERIFIED_STAGED);
    // 1) Without any verifier run the accept gate refuses (even with confirmation).
    let res = run_sb(&["accept", "exp-receipt-01", vault.s(), "--confirm-verified"]);
    assert_eq!(res.status.code(), Some(1), "{}", stdout(&res));
    assert!(
        stderr(&res).contains("requires a passing verifier receipt"),
        "{}",
        stderr(&res)
    );

    // 2) Run a real verifier hook against the staged atom: receipt is recorded.
    install_verifier(&vault.path, "probe", "#!/bin/sh\nexit 0\n");
    let out = ok(run_sb(&[
        "hook",
        "--root",
        vault.s(),
        "probe",
        "verify",
        "exp-receipt-01",
    ]));
    let _ = out;
    let rows = query_db(
        &vault.path,
        "state.db",
        "SELECT verifier, exit_code FROM verify_receipts",
    );
    assert_eq!(rows, vec![vec!["probe".to_string(), "0".to_string()]]);

    // 3) Tampering with the staged content after verification invalidates the
    // receipt (bound to the normalized content hash).
    let staged = vault.path.join("staging/exp-receipt-01.md");
    let original = fs::read_to_string(&staged).unwrap();
    fs::write(
        &staged,
        format!("{}\n<!-- post-verify tamper -->\n", original),
    )
    .unwrap();
    let res = run_sb(&["accept", "exp-receipt-01", vault.s(), "--confirm-verified"]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stderr(&res).contains("requires a passing verifier receipt"),
        "{}",
        stderr(&res)
    );

    // 4) Re-verify the exact content, then accept succeeds.
    ok(run_sb(&[
        "hook",
        "--root",
        vault.s(),
        "probe",
        "verify",
        "exp-receipt-01",
    ]));
    ok(run_sb(&[
        "accept",
        "exp-receipt-01",
        vault.s(),
        "--confirm-verified",
    ]));
    assert!(vault
        .path
        .join("memory/school-platforms/exp-receipt-01.md")
        .is_file());
}

#[test]
fn failing_verifier_records_no_receipt() {
    let vault = Vault::new("receipt-fail");
    write(&vault.path, "staging/exp-receipt-02.md", VERIFIED_STAGED);
    install_verifier(
        &vault.path,
        "badprobe",
        "#!/bin/sh\necho probe failed\nexit 1\n",
    );
    let res = run_sb(&[
        "hook",
        "--root",
        vault.s(),
        "badprobe",
        "verify",
        "exp-receipt-02",
    ]);
    assert_eq!(res.status.code(), Some(1));
    drop(sb::store::open_state(&vault.path));
    let rows = query_db(
        &vault.path,
        "state.db",
        "SELECT COUNT(*) FROM verify_receipts",
    );
    assert_eq!(rows, vec![vec!["0".to_string()]]);
    let res = run_sb(&["accept", "exp-receipt-02", vault.s(), "--confirm-verified"]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stderr(&res).contains("requires a passing verifier receipt"),
        "{}",
        stderr(&res)
    );
}

#[test]
fn loop_stages_are_code_gated() {
    let vault = Vault::new("loop");
    let opts = facade::AskOpts {
        params: Map::new(),
        env: Map::new(),
        scope: "work".into(),
        session_local: false,
        own: false,
        depth: "L2".into(),
        limit: 5,
    };
    let text = facade::ask(&vault.path, "xyzzy quantum compliance wedge", &opts);
    assert!(text.contains("ask-1 created at stage REGULATOR"), "{text}");
    let rows = query_db(&vault.path, "state.db", "SELECT stage FROM ask_sessions");
    assert_eq!(rows, vec![vec!["regulator".to_string()]]);

    // Out-of-order stages are refused by code, not prose.
    let err = facade::advance(&vault.path, 1, "verify", "works", "").unwrap_err();
    assert!(err.contains("next required stage is 'regulator'"), "{err}");
    // REGULATOR must declare a ceiling.
    let err = facade::advance(&vault.path, 1, "regulator", "no idea", "").unwrap_err();
    assert!(err.contains("ceiling"), "{err}");
    ok_advance(
        &vault.path,
        1,
        "regulator",
        "ceiling L2: needs world sources",
        "",
    );

    // DISTILL is refused until VERIFY has recorded a decisive outcome.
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
        Some(1),
    )
    .unwrap_err();
    assert!(err.contains("complete REGULATOR"), "{err}");

    ok_advance(
        &vault.path,
        1,
        "gather",
        "found sources",
        "raw/email-2026-12-19-acme.md",
    );
    let err = facade::advance(&vault.path, 1, "verify", "not sure yet", "").unwrap_err();
    assert!(err.contains("decisive test outcome"), "{err}");
    ok_advance(
        &vault.path,
        1,
        "verify",
        "local probe works",
        "raw/email-2026-12-19-acme.md",
    );
    ok_advance(&vault.path, 1, "distill", "draft staged", "");
    // WRITE-BACK must reference an atom that actually exists.
    let err = facade::advance(&vault.path, 1, "write-back", "filed", "exp-missing-99").unwrap_err();
    assert!(err.contains("filed atom"), "{err}");
    // ...and one younger than the loop itself: an older memory record is not a
    // write-back (v0.4.9).
    let old_atom = vault
        .path
        .join("memory/school-platforms/exp-eduportal-uz-01.md");
    let f = fs::OpenOptions::new().write(true).open(&old_atom).unwrap();
    f.set_times(
        fs::FileTimes::new()
            .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(86_400)),
    )
    .unwrap();
    let err =
        facade::advance(&vault.path, 1, "write-back", "filed", "exp-eduportal-uz-01").unwrap_err();
    assert!(err.contains("predates ask-1"), "{err}");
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
    // A closed loop stays closed.
    let err = facade::advance(&vault.path, 1, "regulator", "L2 retry", "").unwrap_err();
    assert!(err.contains("already closed"), "{err}");
    // DISTILL with ask=<id> is allowed once the loop reached DISTILL+.
    sb::distill::cmd_distill(
        &vault.path,
        None,
        Some("raw/traj-loop.md"),
        None,
        Some("inbox"),
        "",
        "L2",
        Some(1),
    )
    .unwrap();
}

fn ok_advance(root: &std::path::Path, ask: i64, stage: &str, result: &str, refs: &str) {
    let out = facade::advance(root, ask, stage, result, refs)
        .unwrap_or_else(|e| panic!("advance {stage} failed: {e}"));
    assert!(out.contains(&stage.to_ascii_uppercase()), "{out}");
}

#[test]
fn sandbox_hook_scrubs_env_and_denies_writes_outside_declared_paths() {
    let vault = Vault::new("sandbox");
    let script = "#!/bin/sh\n\
        echo \"SECRET=${SB_TEST_SECRET:-unset}\"\n\
        if echo escape > ./escape.txt 2>/dev/null; then echo WROTE_ESCAPE; else echo NO_ESCAPE; fi\n\
        if echo ok > raw/allowed.txt 2>/dev/null; then echo WROTE_ALLOWED; else echo NO_ALLOWED; fi\n\
        exit 1\n";
    install_verifier(&vault.path, "guard", script);
    let res = Command::new(env!("CARGO_BIN_EXE_sb"))
        .args([
            "hook",
            "--root",
            vault.s(),
            "guard",
            "verify",
            "no-such-atom",
        ])
        .env("SB_TEST_SECRET", "topsecret")
        .current_dir(&vault.path)
        .output()
        .expect("spawn sb hook");
    let out = format!("{}{}", stdout(&res), stderr(&res));
    assert!(out.contains("SECRET=unset"), "{out}");
    if cfg!(target_os = "macos") && std::path::Path::new("/usr/bin/sandbox-exec").is_file() {
        assert!(out.contains("NO_ESCAPE"), "{out}");
        assert!(!vault.path.join("escape.txt").exists());
        assert!(out.contains("WROTE_ALLOWED"), "{out}");
    }
}

#[test]
fn distill_preserves_trajectory_structure() {
    let vault = Vault::new("distill-struct");
    write(
        &vault.path,
        "raw/traj-struct.md",
        "# Does the signup flow work?\n\n\
         ## Hypothesis\n\
         H0: the signup flow works end to end\n\
         Falsified if step 3 returns 403\n\n\
         ## Method\n\
         1. Open the page\n\
         2. Submit the form\n\
         3. Check the redirect\n\n\
         ## Evidence\n\
         status=200 latency=120ms\n\
         http://example.com/check\n\n\
         ## Verdict\n\
         works on the first run\n\n\
         ## Delta\n\
         supersedes exp-old-01\n",
    );
    let out = stdout(&ok(run_sb(&[
        "distill",
        vault.s(),
        "--file",
        "raw/traj-struct.md",
        "--domain",
        "inbox",
        "--depth",
        "L2",
    ])));
    assert!(out.contains("distilled: file:raw/traj-struct.md"), "{out}");
    let staged: Vec<PathBuf> = fs::read_dir(vault.path.join("staging"))
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.to_string_lossy().contains("dist-"))
        .collect();
    assert_eq!(staged.len(), 1);
    let text = fs::read_to_string(&staged[0]).unwrap();
    assert!(text.contains("## 2. Hypothesis & falsification"), "{text}");
    assert!(
        text.contains("H0: the signup flow works end to end"),
        "{text}"
    );
    assert!(text.contains("## 3. Method"), "{text}");
    assert!(text.contains("1. Open the page"), "{text}");
    assert!(text.contains("## 4. Evidence"), "{text}");
    assert!(text.contains("latency=120ms"), "{text}");
    assert!(text.contains("Observed verdict signals"), "{text}");
    assert!(text.contains("## 6. Delta"), "{text}");
    assert!(text.contains("supersedes exp-old-01"), "{text}");
}
