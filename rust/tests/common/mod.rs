//! Shared test helpers: run the CLI binary, copy the fixture vault, inspect
//! .sb/*.db — the test helper database.
#![allow(dead_code)] // helpers are shared across test binaries; not every binary uses every helper

use rusqlite::Connection;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

pub fn fixture() -> PathBuf {
    repo_root().join("tests/fixtures/vault")
}

pub fn run_sb(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sb"))
        .args(args)
        .output()
        .expect("failed to spawn sb binary")
}

pub fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

pub fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// Assert exit code 0 and return the combined output for messages.
pub fn ok(out: Output) -> Output {
    assert_eq!(
        out.status.code(),
        Some(0),
        "expected success:\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

static COUNTER: AtomicU32 = AtomicU32::new(0);

/// A fresh temp directory per call (mirrors tempfile.TemporaryDirectory usage).
pub fn tmp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("sb-test-{}-{}-{}", label, nanos, n));
    fs::create_dir_all(&dir).unwrap();
    dir
}

pub fn copy_vault(tmp: &Path) -> PathBuf {
    let target = tmp.join("vault");
    copy_dir(&fixture(), &target);
    target
}

pub fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let to = dst.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &to);
        } else {
            fs::copy(entry.path(), &to).unwrap();
        }
    }
}

pub fn write(root: &Path, rel: &str, text: &str) -> PathBuf {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    path
}

pub fn read(root: &Path, rel: &str) -> String {
    fs::read_to_string(root.join(rel)).unwrap()
}

/// Run a query against root/.sb/<db>, stringify every cell (NULL -> "").
pub fn query_db(root: &Path, db: &str, sql: &str) -> Vec<Vec<String>> {
    let conn = Connection::open(root.join(".sb").join(db)).unwrap();
    let mut stmt = conn.prepare(sql).unwrap();
    let col_count = stmt.column_count();
    let mut rows = stmt.query([]).unwrap();
    let mut out = Vec::new();
    while let Some(row) = rows.next().unwrap() {
        let mut values = Vec::with_capacity(col_count);
        for i in 0..col_count {
            let text = row
                .get_ref(i)
                .map(|r| match r {
                    rusqlite::types::ValueRef::Null => String::new(),
                    rusqlite::types::ValueRef::Integer(n) => n.to_string(),
                    rusqlite::types::ValueRef::Real(f) => f.to_string(),
                    rusqlite::types::ValueRef::Text(t) | rusqlite::types::ValueRef::Blob(t) => {
                        String::from_utf8_lossy(t).into_owned()
                    }
                })
                .unwrap_or_default();
            values.push(text);
        }
        out.push(values);
    }
    out
}

pub fn query_one(root: &Path, db: &str, sql: &str) -> Option<Vec<String>> {
    query_db(root, db, sql).into_iter().next()
}
