//! VECTOR-STORE §7: recall@5 on the golden set is the referee.

mod common;

use common::{copy_vault, ok, repo_root, run_sb, stdout, tmp_dir};
use serde_json::Value;
use std::fs;

#[test]
fn recall_at_5() {
    let golden_text = fs::read_to_string(repo_root().join("tests/golden/golden.json")).unwrap();
    let golden: Vec<Value> = serde_json::from_str(&golden_text).unwrap();
    assert!(golden.len() >= 6);
    let tmp = tmp_dir("golden");
    let vault = copy_vault(&tmp);
    ok(run_sb(&["index", vault.to_str().unwrap()]));
    let mut misses: Vec<String> = Vec::new();
    for case in &golden {
        let query = case["query"].as_str().unwrap();
        let expected = case["expect"].as_str().unwrap();
        let expected_id = expected.rsplit('/').next().unwrap();
        let expected_id = expected_id.strip_suffix(".md").unwrap();
        let res = ok(run_sb(&[
            "search",
            query,
            "--limit",
            "5",
            vault.to_str().unwrap(),
        ]));
        let out = stdout(&res);
        let ids: Vec<&str> = out
            .lines()
            .filter(|line| line.contains(" | "))
            .map(|line| {
                let head = line.split(" | ").next().unwrap();
                head.split_once(". ").unwrap().1
            })
            .collect();
        if !ids.contains(&expected_id) {
            misses.push(format!("{} -> {} (got: {})", query, expected_id, out));
        }
    }
    fs::remove_dir_all(&tmp).ok();
    assert!(misses.is_empty(), "golden misses:\n{}", misses.join("\n"));
}
