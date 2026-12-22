//! Remote `sb install` tests: HTTPS/mock-HTTP download, SHA-256 verification,
//! sibling SHA256SUMS.txt auto-check, and fail-closed refusal of traversal /
//! symlink / insecure URLs.

use flate2::write::GzEncoder;
use flate2::Compression;
use sb::pack;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use tar::{Builder, EntryType, Header};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "sb-pack-remote-test-{}-{}-{}",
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

fn append_bytes(builder: &mut Builder<GzEncoder<Vec<u8>>>, path: &str, data: &[u8]) {
    let mut header = Header::new_gnu();
    header.set_size(data.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    builder.append_data(&mut header, path, data).unwrap();
}

fn build_valid_pack_tgz() -> Vec<u8> {
    let enc = GzEncoder::new(Vec::new(), Compression::default());
    let mut builder = Builder::new(enc);
    let pack_json =
        br#"{"pack":"demo-card","version":"0.1.0","installs":["plugins/domains/demo-card"]}"#;
    let plugin_json = br#"{"name":"demo-card","type":"domain-card","version":"0.1.0","core":">=0.4 <0.5","hooks":["question"],"failure_policy":"fail-closed","description":"Minimal demo domain card for remote pack install tests."}"#;
    let card_md = br#"---
name: demo-card
type: domain-card
domains: [demo-card]
default_depth: L1
stability_default: volatile
recheck_days: 30
---
## When this card applies
Demo card.
"#;
    append_bytes(&mut builder, "./pack.json", pack_json);
    append_bytes(
        &mut builder,
        "./plugins/domains/demo-card/plugin.json",
        plugin_json,
    );
    append_bytes(&mut builder, "./plugins/domains/demo-card/card.md", card_md);
    builder.into_inner().unwrap().finish().unwrap()
}

fn build_traversal_tgz() -> Vec<u8> {
    let enc = GzEncoder::new(Vec::new(), Compression::default());
    let mut builder = Builder::new(enc);
    let mut header = Header::new_gnu();
    header.set_size(4);
    header.set_mode(0o644);
    let raw = b"evil";
    let path_bytes = b"../evil.txt";
    header.as_gnu_mut().unwrap().name[..path_bytes.len()].copy_from_slice(path_bytes);
    header.set_cksum();
    builder.append(&header, &raw[..]).unwrap();
    builder.into_inner().unwrap().finish().unwrap()
}

fn build_symlink_tgz() -> Vec<u8> {
    let enc = GzEncoder::new(Vec::new(), Compression::default());
    let mut builder = Builder::new(enc);
    let mut header = Header::new_gnu();
    header.set_entry_type(EntryType::Symlink);
    header.set_size(0);
    header.set_mode(0o777);
    header.set_link_name("/etc/passwd").unwrap();
    header.set_path("bad-link").unwrap();
    header.set_cksum();
    builder.append(&header, std::io::empty()).unwrap();
    builder.into_inner().unwrap().finish().unwrap()
}

fn serve_routes(routes: Vec<(String, String, Vec<u8>)>) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let max_reqs = routes.len() * 2;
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
            if let Some((_, content_type, body)) = routes.iter().find(|(p, _, _)| p == path) {
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    content_type,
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
fn rejects_insecure_external_http() {
    let vault = TempDir::new("insecure");
    let err =
        pack::cmd_install_source("http://example.com/pack.tar.gz", vault.path(), None).unwrap_err();
    assert!(err.contains("HTTPS required"), "unexpected err: {}", err);
}

#[test]
fn remote_install_verifies_sha256_and_sibling_sums() {
    std::env::set_var("SB_ALLOW_LOCAL_HTTP", "1");
    let tgz = build_valid_pack_tgz();
    let digest = sha256_hex(&tgz);
    let sums = format!("{}  sb-pack-demo-card.tar.gz\n", digest);
    let (base, _t) = serve_routes(vec![
        (
            "/sb-pack-demo-card.tar.gz".into(),
            "application/gzip".into(),
            tgz,
        ),
        (
            "/SHA256SUMS.txt".into(),
            "text/plain".into(),
            sums.into_bytes(),
        ),
    ]);
    let url = format!("{}/sb-pack-demo-card.tar.gz", base);

    // Sibling SHA256SUMS.txt auto-verification succeeds.
    let vault = TempDir::new("ok");
    std::fs::create_dir_all(vault.path().join("plugins/domains")).unwrap();
    let out = pack::cmd_install_source(&url, vault.path(), None).unwrap();
    assert!(
        out.contains("verified SHA-256 via SHA256SUMS.txt"),
        "{}",
        out
    );
    assert!(vault
        .path()
        .join("plugins/domains/demo-card/card.md")
        .is_file());

    // Wrong explicit --sha256 refuses before unpacking.
    let vault_bad = TempDir::new("badhash");
    let bad = "0".repeat(64);
    let err = pack::cmd_install_source(&url, vault_bad.path(), Some(&bad)).unwrap_err();
    assert!(err.contains("SHA-256 mismatch"), "unexpected err: {}", err);
    assert!(!vault_bad.path().join("plugins/domains/demo-card").exists());
}

#[test]
fn remote_install_refuses_traversal_and_symlinks() {
    std::env::set_var("SB_ALLOW_LOCAL_HTTP", "1");
    let trav = build_traversal_tgz();
    let sym = build_symlink_tgz();
    let (base, _t) = serve_routes(vec![
        ("/trav.tar.gz".into(), "application/gzip".into(), trav),
        ("/sym.tar.gz".into(), "application/gzip".into(), sym),
    ]);

    let v1 = TempDir::new("trav");
    let e1 =
        pack::cmd_install_source(&format!("{}/trav.tar.gz", base), v1.path(), None).unwrap_err();
    assert!(
        e1.contains("unsafe path") || e1.contains("invalid entry path"),
        "unexpected err: {}",
        e1
    );

    let v2 = TempDir::new("sym");
    let e2 =
        pack::cmd_install_source(&format!("{}/sym.tar.gz", base), v2.path(), None).unwrap_err();
    assert!(e2.contains("symlinks"), "unexpected err: {}", e2);
}
