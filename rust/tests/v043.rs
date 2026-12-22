//! Integration tests for v0.4.3: frontmatter `links:` indexing, bipartite `src`
//! edges, recursive `staging/` audit, cross-tree collision checks, smart `shares src`
//! hints, read-only index safety, strict CLI flags + `--root`, deduplicated `impact`,
//! `src_archive`, embedded schemas, and `mcp_allow_confirm: false`.

mod common;

use common::{ok, run_sb, stderr, stdout, tmp_dir, write};
use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};

fn init_vault(label: &str) -> std::path::PathBuf {
    let dir = tmp_dir(label);
    ok(run_sb(&["init", dir.to_str().unwrap()]));
    write(&dir, "raw/log-a.md", "# Shared log\nmeasured 10 -> 7\n");
    write(
        &dir,
        "plugins/domains/eng/plugin.json",
        r#"{"name":"eng","type":"domain-card","version":"0.4.3","description":"eng card","domains":["eng"]}"#,
    );
    write(
        &dir,
        "plugins/domains/eng/card.md",
        "---\ntype: domain-card\nname: eng\ndomains: [eng]\ndefault_depth: L2\nstability_default: volatile\n---\n\n# Eng\n",
    );
    dir
}

#[test]
fn frontmatter_links_and_bipartite_src_edges_and_dedup_impact() {
    let v = init_vault("v043-graph");
    let vs = v.to_str().unwrap();

    let out = stdout(&ok(run_sb(&[
        "put",
        vs,
        "--json",
        r##"{"id":"note-a","type":"micro","domain":"eng","depth":"L1","recheck":"2099-01-01","src":["raw/log-a.md"],"body":"# Note A\n"}"##,
    ])));
    assert!(out.contains("HINT: isolated in graph"), "{out}");

    let out = stdout(&ok(run_sb(&[
        "put",
        vs,
        "--json",
        r##"{"id":"note-b","type":"micro","domain":"eng","depth":"L1","recheck":"2099-01-01","src":["raw/log-a.md"],"body":"# Note B\n"}"##,
    ])));
    assert!(out.contains("shares src with: note-a"), "{out}");

    ok(run_sb(&[
        "put",
        vs,
        "--json",
        r##"{"id":"note-c","type":"micro","domain":"eng","depth":"L1","recheck":"2099-01-01","src":["raw/log-a.md"],"src_archive":["https://web.archive.org/web/20261201/https://example.com"],"from":["note-a"],"links":["note-a","note-b"],"body":"# Note C\nSee [[note-a]].\n"}"##,
    ]));

    let out = stdout(&ok(run_sb(&[
        "neighbors",
        "note-b",
        "--kind",
        "link",
        "--root",
        vs,
    ])));
    assert!(out.contains("[link] note-c"), "{out}");

    let out = stdout(&ok(run_sb(&[
        "neighbors",
        "note-a",
        "--kind",
        "src",
        "--depth",
        "2",
        "--root",
        vs,
    ])));
    assert!(out.contains("h1 out [src] raw/log-a.md"), "{out}");
    assert!(out.contains("h2 in  [src] note-b"), "{out}");
    assert!(out.contains("h2 in  [src] note-c"), "{out}");

    let out = stdout(&ok(run_sb(&["impact", "note-a", "--root", vs])));
    assert!(
        out.contains("1 dependent(s): 0 verified, 1 unverified"),
        "{out}"
    );
    assert!(out.contains("[from, link, wiki] note-c"), "{out}");

    let out = stdout(&ok(run_sb(&["impact", "raw/log-a.md", "--root", vs])));
    assert!(out.contains("3 dependent(s):"), "{out}");
    assert!(out.contains("note-a"), "{out}");
    assert!(out.contains("note-b"), "{out}");
    assert!(out.contains("note-c"), "{out}");

    fs::remove_dir_all(&v).ok();
}

#[test]
fn recursive_staging_audit_and_cross_tree_collision_checks() {
    let v = init_vault("v043-staging");
    let vs = v.to_str().unwrap();

    write(
        &v,
        "staging/eng/seed-nested.md",
        "---\ntype: seed\ndomain: eng\n---\n\n# Nested seed\n",
    );
    write(
        &v,
        "staging/seed-flat.md",
        "---\ntype: seed\ndomain: eng\n---\n\n# Flat seed\n",
    );
    let out = stdout(&ok(run_sb(&["audit", vs])));
    assert!(out.contains("staging backlog: 2 file(s)"), "{out}");
    assert!(out.contains("staging/eng/seed-nested.md"), "{out}");
    assert!(out.contains("staging/seed-flat.md"), "{out}");

    let res = run_sb(&[
        "put",
        vs,
        "--json",
        r##"{"id":"seed-nested","type":"seed","domain":"eng","recheck":"2099-01-01","body":"# Dup\n"}"##,
    ]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stderr(&res).contains("duplicate filename stem 'seed-nested'"),
        "{}",
        stderr(&res)
    );

    write(
        &v,
        "memory/eng/seed-nested.md",
        "---\ntype: seed\ndomain: eng\n---\n\n# Dup in memory\n",
    );
    ok(run_sb(&["index", vs]));
    let res = run_sb(&["check", vs]);
    assert_eq!(res.status.code(), Some(1));
    let out = stdout(&res);
    assert!(
        out.contains("duplicate filename stem 'seed-nested'"),
        "{out}"
    );

    fs::remove_dir_all(&v).ok();
}

#[test]
fn readonly_commands_never_create_sb_dir_and_unknown_flags_fail() {
    let bare = tmp_dir("v043-bare");
    let bs = bare.to_str().unwrap();

    for args in [
        vec!["search", "hello", bs],
        vec!["show", "note-x", bs],
        vec!["neighbors", "note-x", bs],
        vec!["impact", "note-x", bs],
        vec!["registry", "eng", bs],
        vec!["hit", "note-x", bs],
    ] {
        let res = run_sb(&args);
        assert_eq!(res.status.code(), Some(1), "expected fail for {args:?}");
        assert!(
            !bare.join(".sb").exists(),
            "read-only command {args:?} created .sb/!"
        );
    }

    let res = run_sb(&["search", "hello", "--bogus-flag", bs]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stderr(&res).contains("unknown flag '--bogus-flag'"),
        "{}",
        stderr(&res)
    );

    let res = run_sb(&["search", "hello", "--limit"]);
    assert_eq!(res.status.code(), Some(1));
    assert!(
        stderr(&res).contains("missing value for '--limit'"),
        "{}",
        stderr(&res)
    );

    fs::remove_dir_all(&bare).ok();
}

#[test]
fn mcp_allow_confirm_false_blocks_agent_accept_confirmation() {
    let v = init_vault("v043-mcp-confirm");
    let vs = v.to_str().unwrap();
    write(&v, "sb.yaml", "mcp_allow_confirm: false\n");
    ok(run_sb(&[
        "put",
        vs,
        "--json",
        r##"{"id":"dec-test","type":"decision","domain":"eng","basis":"owner rule","body":"# Rule\n"}"##,
    ]));
    ok(run_sb(&["index", vs]));

    let mut child = Command::new(env!("CARGO_BIN_EXE_sb"))
        .args(["serve", vs])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn sb serve");
    {
        let stdin = child.stdin.as_mut().unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"accept","arguments":{{"ref":"dec-test","confirm_personal":true}}}}}}"#
        )
        .unwrap();
    }
    let output = child.wait_with_output().unwrap();
    let out = String::from_utf8_lossy(&output.stdout);
    assert!(out.contains("\"isError\":true"), "{out}");
    assert!(out.contains("mcp_allow_confirm is false"), "{out}");

    ok(run_sb(&["accept", "dec-test", vs, "--confirm-personal"]));

    fs::remove_dir_all(&v).ok();
}

#[test]
fn embedded_schemas_match_repo_schemas() {
    let root = common::repo_root();
    assert_eq!(
        sb::model::EMBEDDED_TYPE_REGISTRY,
        fs::read_to_string(root.join("schemas/type-registry.json")).unwrap()
    );
    assert_eq!(
        sb::model::EMBEDDED_ENVELOPE_SCHEMA,
        fs::read_to_string(root.join("schemas/envelope.schema.json")).unwrap()
    );
    assert_eq!(
        sb::model::EMBEDDED_PLUGIN_SCHEMA,
        fs::read_to_string(root.join("schemas/plugin.schema.json")).unwrap()
    );
}

#[test]
fn watch_for_transfer_hint_and_registry_candidate_mechanisms() {
    let v = init_vault("v043-transfer");
    let vs = v.to_str().unwrap();

    write(
        &v,
        "plugins/domains/eng/card.md",
        "---\ntype: domain-card\nname: eng\ndomains: [eng]\ndefault_depth: L2\nstability_default: volatile\nwatch_for: [static propagation, dependency graph]\n---\n\n# Eng\n",
    );
    ok(run_sb(&[
        "put",
        vs,
        "--json",
        r##"{"id":"seed-eng-hub","type":"seed","domain":"eng","recheck":"2099-01-01","body":"# Eng Hub\n"}"##,
    ]));

    let out = stdout(&ok(run_sb(&[
        "put",
        vs,
        "--json",
        r##"{"id":"mech-type-props","type":"micro","domain":"inbox","depth":"L1","recheck":"2099-01-01","tags":["mechanism"],"links":["seed-eng-hub"],"body":"# Type Properties\nStatic propagation over expression trees.\n"}"##,
    ])));
    assert!(
        out.contains(
            "TRANSFER HINT: may also apply to domain 'eng' (matched watch_for: static propagation)"
        ),
        "{out}"
    );

    let reg = stdout(&ok(run_sb(&["registry", "eng", "--root", vs])));
    assert!(
        reg.contains("## Candidate mechanisms (untested here)"),
        "{reg}"
    );
    assert!(reg.contains("[[mech-type-props]]"), "{reg}");

    fs::remove_dir_all(&v).ok();
}
