//! Tests for pure-Rust self-update (`rust/src/update.rs`) using a local mock
//! HTTP server (zero external network access).

use sb::update::{
    fetch_latest_release, install_release_to, parse_semver, parse_sha256sums, verify_sha256,
};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;

fn spawn_mock_server(routes: Vec<(String, u16, String, Vec<u8>)>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
    let addr = listener.local_addr().unwrap();
    let expected = routes.len();
    thread::spawn(move || {
        for _ in 0..expected {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let path = req
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or("/");
            if let Some((_, status, ctype, body)) = routes.iter().find(|(p, _, _, _)| p == path) {
                let header = format!(
                    "HTTP/1.1 {} OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    status,
                    ctype,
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
    format!("http://{}", addr)
}

#[test]
fn semver_and_sha256sums_helpers() {
    assert_eq!(parse_semver("v0.4.4"), Some((0, 4, 4)));
    assert!(parse_semver("v0.4.4").unwrap() > parse_semver("0.4.3").unwrap());
    assert_eq!(parse_semver("bad"), None);

    let data = b"hello-sb-binary";
    let hex = format!("{:x}", Sha256::digest(data));
    let sums = format!("{}  sb-test-bin\n", hex);
    assert_eq!(parse_sha256sums(&sums, "sb-test-bin"), Some(hex.clone()));
    assert_eq!(parse_sha256sums(&sums, "other"), None);
    assert!(verify_sha256(data, &hex));
    assert!(!verify_sha256(b"tampered", &hex));
}

#[test]
fn install_release_verifies_sha256_and_replaces_atomically() {
    std::env::set_var("SB_UPDATE_API", "http://127.0.0.1:1/unused");
    let fake_bin = b"\x7fELFfake-sb-v9.9.9-binary".to_vec();
    let hex = format!("{:x}", Sha256::digest(&fake_bin));
    let sums = format!("{}  sb-mock-arch\n", hex).into_bytes();

    // Bind cleanly with fixed mock URLs for the happy path.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{}", addr);
    let release_json = format!(
        r#"{{"tag_name":"v9.9.9","assets":[{{"name":"SHA256SUMS.txt","browser_download_url":"{}/sums"}},{{"name":"sb-mock-arch","browser_download_url":"{}/bin"}}]}}"#,
        base, base
    )
    .into_bytes();
    let sums_c = sums.clone();
    let bin_c = fake_bin.clone();
    let handle = thread::spawn(move || {
        for _ in 0..3 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let path = req
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or("/");
            let (ctype, body): (&str, &[u8]) = match path {
                "/latest" => ("application/json", &release_json),
                "/sums" => ("text/plain", &sums_c),
                "/bin" => ("application/octet-stream", &bin_c),
                _ => ("text/plain", b""),
            };
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                ctype,
                body.len()
            );
            stream.write_all(hdr.as_bytes()).unwrap();
            stream.write_all(body).unwrap();
        }
    });

    std::env::set_var("SB_UPDATE_API", format!("{}/latest", base));
    let info = fetch_latest_release(&format!("{}/latest", base), 5).expect("fetch release");
    assert_eq!(info.version, (9, 9, 9));

    let dir = std::env::temp_dir().join(format!("sb-upd-test-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("sb");
    fs::write(&exe, b"old-binary").unwrap();

    install_release_to(&info, "sb-mock-arch", &exe).expect("install release");
    assert_eq!(fs::read(&exe).unwrap(), fake_bin);
    handle.join().unwrap();

    // Tampered hash must be refused (fail closed) and leave existing exe untouched.
    let bad_base = spawn_mock_server(vec![
        (
            "/sums".into(),
            200,
            "text/plain".into(),
            format!("{}  sb-mock-arch\n", "0".repeat(64)).into_bytes(),
        ),
        (
            "/bin".into(),
            200,
            "application/octet-stream".into(),
            fake_bin,
        ),
    ]);
    std::env::set_var("SB_UPDATE_API", format!("{}/latest", bad_base));
    let bad_info = sb::update::ReleaseInfo {
        tag: "v9.9.10".into(),
        version: (9, 9, 10),
        assets: vec![
            ("SHA256SUMS.txt".into(), format!("{}/sums", bad_base)),
            ("sb-mock-arch".into(), format!("{}/bin", bad_base)),
        ],
    };
    let err = install_release_to(&bad_info, "sb-mock-arch", &exe).unwrap_err();
    assert!(err.contains("SHA-256 mismatch"), "{err}");
    assert!(fs::read(&exe).unwrap().ends_with(b"v9.9.9-binary"));

    let _ = fs::remove_dir_all(&dir);
}
