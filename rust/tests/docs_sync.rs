//! Docs/schema drift gate: `sb gen-docs --check` fails when ENVELOPE.md no
//! longer matches the schemas (ported from the former suite).

mod common;

use common::{copy_dir, repo_root, run_sb, stdout, tmp_dir};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

fn gen(root: &Path, check: bool) -> std::process::Output {
    let mut args = vec!["gen-docs", root.to_str().unwrap()];
    if check {
        args.push("--check");
    }
    run_sb(&args)
}

#[test]
fn repo_envelope_tables_match_schemas() {
    let res = gen(&repo_root(), true);
    assert_eq!(
        res.status.code(),
        Some(0),
        "{}{}",
        stdout(&res),
        String::from_utf8_lossy(&res.stderr)
    );
    assert!(stdout(&res).contains("docs in sync"), "{}", stdout(&res));
}

#[test]
fn drift_is_detected_and_regenerated() {
    let tmp = tmp_dir("docsync");
    copy_dir(&repo_root().join("schemas"), &tmp.join("schemas"));
    fs::create_dir_all(tmp.join("docs")).unwrap();
    fs::copy(
        repo_root().join("docs/ENVELOPE.md"),
        tmp.join("docs/ENVELOPE.md"),
    )
    .unwrap();
    let schema_path = tmp.join("schemas/envelope.schema.json");
    let mut schema: Value =
        serde_json::from_str(&fs::read_to_string(&schema_path).unwrap()).unwrap();
    schema["properties"]["depth"]["x-sb"]["meaning"] = json!("CHANGED MEANING");
    fs::write(&schema_path, serde_json::to_string(&schema).unwrap()).unwrap();

    let res = gen(&tmp, true);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stdout(&res).contains("drift: ENVELOPE.md does not match schemas/"),
        "{}",
        stdout(&res)
    );
    let res = gen(&tmp, false);
    assert_eq!(res.status.code(), Some(0), "{}", stdout(&res));
    assert!(
        stdout(&res).contains("updated: docs/ENVELOPE.md"),
        "{}",
        stdout(&res)
    );
    assert!(fs::read_to_string(tmp.join("docs/ENVELOPE.md"))
        .unwrap()
        .contains("CHANGED MEANING"));
    let res = gen(&tmp, true);
    assert_eq!(res.status.code(), Some(0), "{}", stdout(&res));
    fs::remove_dir_all(&tmp).ok();
}

#[test]
fn type_table_is_generated_from_registry() {
    let text = fs::read_to_string(repo_root().join("docs/ENVELOPE.md")).unwrap();
    assert!(text.contains("<!-- BEGIN GENERATED:fields -->"));
    assert!(text.contains("<!-- BEGIN GENERATED:types -->"));
    assert!(text.contains("| synthesis | seed | immutable |"));
    assert!(text.contains("projection (never indexed)"));
}
