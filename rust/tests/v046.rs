//! v0.4.6 regression tests: built-in plugin registry search/info, bare-ID
//! install with executable bit preservation, `/releases/latest/download/`
//! SHA256SUMS auto-check, and `accept --domain` frontmatter rewriting.

use flate2::write::GzEncoder;
use flate2::Compression;
use sb::{ops, pack, plugins_reg};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use tar::{Builder, Header};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "sb-v046-test-{}-{}-{}",
            label,
            std::process::id(),
            id
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

fn append_bytes(b: &mut Builder<GzEncoder<Vec<u8>>>, path: &str, data: &[u8], mode: u32) {
    let mut header = Header::new_gnu();
    header.set_size(data.len() as u64);
    header.set_mode(mode);
    header.set_cksum();
    b.append_data(&mut header, path, data).unwrap();
}

fn build_exec_pack_tgz() -> Vec<u8> {
    let enc = GzEncoder::new(Vec::new(), Compression::default());
    let mut b = Builder::new(enc);
    append_bytes(
        &mut b,
        "./pack.json",
        br#"{"pack":"exec-demo","version":"0.1.0","installs":["plugins/verifiers/exec-demo"]}"#,
        0o644,
    );
    append_bytes(
        &mut b,
        "./plugins/verifiers/exec-demo/plugin.json",
        br#"{"name":"exec-demo","type":"verifier","version":"0.1.0","core":">=0.4 <0.5","hooks":["verify"],"failure_policy":"fail-closed","description":"Executable verifier test pack.","executes":true,"permissions":{"network":false,"shell":false,"paths":["raw/"]},"license":"PolyForm-Noncommercial-1.0.0"}"#,
        0o644,
    );
    append_bytes(
        &mut b,
        "./plugins/verifiers/exec-demo/scripts/verify",
        b"#!/bin/sh\necho ok\n",
        0o755,
    );
    b.into_inner().unwrap().finish().unwrap()
}

fn serve_routes(routes: Vec<(String, String, Vec<u8>)>) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let max_reqs = routes.len() * 4;
    let handle = thread::spawn(move || {
        for _ in 0..max_reqs {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut req_buf = [0u8; 2048];
            let n = stream.read(&mut req_buf).unwrap_or(0);
            if n == 0 {
                continue;
            }
            let req = String::from_utf8_lossy(&req_buf[..n]);
            let path = req
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or("/");
            if let Some((_, ct, body)) = routes.iter().find(|(p, _, _)| p == path) {
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    ct,
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(body);
            } else {
                let _ = stream.write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        }
    });
    (format!("http://{}", addr), handle)
}

#[test]
fn registry_search_info_bare_install_and_exec_bit() {
    std::env::set_var("SB_ALLOW_LOCAL_HTTP", "1");
    let tgz = build_exec_pack_tgz();
    let digest = sha256_hex(&tgz);
    let sums = format!("{}  sb-pack-exec-demo.tar.gz\n", digest);
    let (base, _t) = serve_routes(vec![
        (
            "/index.json".into(),
            "application/json".into(),
            format!(
                r#"{{"schema_version":1,"count":2,"plugins":[
                    {{"id":"exec-demo","name":"Exec Demo","type":"verifier","version":"0.1.0","core":">=0.4 <0.5","description":"Checks math formulas with SI units.","repo":"https://github.com/Alrevion/exec-demo","executes":true,"permissions":{{"network":false,"shell":false,"paths":["raw/"]}},"license":"PolyForm-Noncommercial-1.0.0","author":"Alrevion","tags":["math","formula"],"verified":true,"downloads":{{"any":{{"url":"{}/releases/latest/download/sb-pack-exec-demo.tar.gz","sha256":"{}"}}}}}},
                    {{"id":"safe-card","name":"Safe Card","type":"domain-card","version":"0.1.0","core":">=0.4 <0.5","description":"Compliance evidence rules.","repo":"https://github.com/Alrevion/safe-card","executes":false,"permissions":{{"network":false,"shell":false,"paths":[]}},"license":"MIT","author":"Alrevion","tags":["compliance"],"verified":true,"downloads":{{"any":{{"url":"{}/safe.tar.gz","sha256":"{}"}}}}}}
                ]}}"#,
                base_placeholder(),
                digest,
                base_placeholder(),
                digest
            )
            .into_bytes(),
        ),
        (
            "/releases/latest/download/sb-pack-exec-demo.tar.gz".into(),
            "application/gzip".into(),
            tgz.clone(),
        ),
        (
            "/releases/latest/download/SHA256SUMS.txt".into(),
            "text/plain".into(),
            sums.into_bytes(),
        ),
    ]);

    // Build a second server with real base URL embedded in index.json
    let index_json = format!(
        r#"{{"schema_version":1,"count":2,"plugins":[
            {{"id":"exec-demo","name":"Exec Demo","type":"verifier","version":"0.1.0","core":">=0.4 <0.5","description":"Checks math formulas with SI units.","repo":"https://github.com/Alrevion/exec-demo","executes":true,"permissions":{{"network":false,"shell":false,"paths":["raw/"]}},"license":"PolyForm-Noncommercial-1.0.0","author":"Alrevion","tags":["math","formula"],"verified":true,"downloads":{{"any":{{"url":"{}/releases/latest/download/sb-pack-exec-demo.tar.gz","sha256":"{}"}}}}}},
            {{"id":"safe-card","name":"Safe Card","type":"domain-card","version":"0.1.0","core":">=0.4 <0.5","description":"Compliance evidence rules.","repo":"https://github.com/Alrevion/safe-card","executes":false,"permissions":{{"network":false,"shell":false,"paths":[]}},"license":"MIT","author":"Alrevion","tags":["compliance"],"verified":true,"downloads":{{"any":{{"url":"{}/safe.tar.gz","sha256":"{}"}}}}}}
        ]}}"#,
        base, digest, base, digest
    );
    let (reg_base, _t2) = serve_routes(vec![(
        "/index.json".into(),
        "application/json".into(),
        index_json.into_bytes(),
    )]);
    std::env::set_var("SB_REGISTRY_URL", format!("{}/index.json", reg_base));

    let cfg = sb::config::Config::default();
    let res = plugins_reg::search_plugins_cfg(
        &cfg,
        &plugins_reg::SearchOpts {
            query: "math",
            type_filter: None,
            license_filter: None,
            registry_filter: None,
            no_exec: false,
            include_community: false,
            limit: 10,
            refresh: true,
        },
    )
    .unwrap();
    assert!(res.contains("exec-demo"), "{}", res);
    assert!(!res.contains("safe-card"), "{}", res);

    let no_exec = plugins_reg::search_plugins_cfg(
        &cfg,
        &plugins_reg::SearchOpts {
            query: "",
            type_filter: None,
            license_filter: None,
            registry_filter: None,
            no_exec: true,
            include_community: false,
            limit: 10,
            refresh: true,
        },
    )
    .unwrap();
    assert!(no_exec.contains("safe-card"), "{}", no_exec);
    assert!(!no_exec.contains("exec-demo"), "{}", no_exec);

    let info = plugins_reg::plugin_info_cfg(&cfg, "exec-demo", None, true).unwrap();
    assert!(info.contains("permissions:"), "{}", info);

    // Bare-ID install + executable bit preserved
    let vault = TempDir::new("bare-install");
    let out = pack::cmd_install_source("exec-demo", vault.path(), None).unwrap();
    assert!(out.contains("exec-demo"), "{}", out);
    let hook = vault
        .path()
        .join("plugins/verifiers/exec-demo/scripts/verify");
    assert!(hook.is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&hook).unwrap().permissions().mode();
        assert_ne!(mode & 0o111, 0, "expected executable bit, got {:o}", mode);
    }

    // /releases/latest/download/ auto-checks sibling SHA256SUMS.txt
    let vault2 = TempDir::new("latest-sums");
    let out2 = pack::cmd_install_source(
        &format!("{}/releases/latest/download/sb-pack-exec-demo.tar.gz", base),
        vault2.path(),
        None,
    )
    .unwrap();
    assert!(
        out2.contains("verified SHA-256 via SHA256SUMS.txt"),
        "{}",
        out2
    );

    std::env::remove_var("SB_REGISTRY_URL");
}

fn base_placeholder() -> &'static str {
    "http://127.0.0.1:0"
}

#[test]
fn accept_domain_override_rewrites_frontmatter() {
    let vault = TempDir::new("accept-domain");
    std::fs::create_dir_all(vault.path().join("staging")).unwrap();
    std::fs::create_dir_all(vault.path().join("memory")).unwrap();
    std::fs::create_dir_all(vault.path().join("plugins/domains/target")).unwrap();
    std::fs::write(
        vault.path().join("plugins/domains/target/plugin.json"),
        r#"{"name":"target","type":"domain-card","version":"0.4.0","core":">=0.4 <0.5","hooks":["question"],"failure_policy":"fail-closed","description":"Test target domain card."}"#,
    )
    .unwrap();
    std::fs::write(
        vault.path().join("plugins/domains/target/card.md"),
        "---\nname: target\ntype: domain-card\ndomains: [target]\ndefault_depth: L1\nstability_default: volatile\nrecheck_days: 30\n---\nTarget card.\n",
    )
    .unwrap();
    std::fs::write(
        vault.path().join("staging/dec-test.md"),
        "---\ntype: decision\ndomain: inbox\nbasis: owner test\n---\n\n# Test decision\n\nBody.\n",
    )
    .unwrap();

    ops::cmd_accept(vault.path(), "dec-test", Some("target"), false, true, false).unwrap();
    let moved = std::fs::read_to_string(vault.path().join("memory/target/dec-test.md")).unwrap();
    assert!(
        moved.contains("domain: target"),
        "frontmatter still stale:\n{}",
        moved
    );
    assert!(
        !moved.contains("domain: inbox"),
        "old domain leaked:\n{}",
        moved
    );
}
