//! Pure-Rust self-update (CLI-only, never exposed over MCP).
//!
//! Fetches the latest GitHub Release (`SHA256SUMS.txt` + platform binary),
//! verifies SHA-256 strictly before touching disk, and performs an atomic
//! same-directory replace.
//!
//! Policy (`auto_update` in `sb.yaml` / `.sb/config.yaml`, overridden by
//! `SB_AUTO_UPDATE=auto|notify|off` or `SB_NO_UPDATE=1`):
//! - `auto` (default): checks at most once per 24h on normal CLI commands and
//!   updates automatically when writable (skips `serve`, `mcp-config`,
//!   `gen-docs`, `update`, `CI`, and cargo `/target/` dev builds).
//! - `notify`: checks at most once per 24h and prints a 1-line stderr notice.
//! - `off`: disables background checks completely (`sb update` still works).

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const DEFAULT_UPDATE_API: &str =
    "https://api.github.com/repos/Alrevion/second-brain-protocol/releases/latest";
const CHECK_INTERVAL_SECS: u64 = 86_400;
const CHECK_TIMEOUT_SECS: u64 = 3;
const DOWNLOAD_TIMEOUT_SECS: u64 = 45;
const MAX_BINARY_BYTES: u64 = 64 * 1024 * 1024;
const SUMS_ASSET: &str = "SHA256SUMS.txt";

#[derive(Debug, Clone)]
pub struct ReleaseInfo {
    pub tag: String,
    pub version: (u64, u64, u64),
    pub assets: Vec<(String, String)>,
}

pub fn current_asset_name() -> Option<&'static str> {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some("sb-aarch64-apple-darwin")
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        Some("sb-x86_64-apple-darwin")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("sb-x86_64-unknown-linux-gnu")
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        Some("sb-x86_64-pc-windows-msvc.exe")
    } else {
        None
    }
}

pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim().trim_start_matches('v').trim_start_matches('V');
    let core = trimmed.split('-').next()?;
    let mut parts = core.split('.');
    let maj = parts.next()?.parse::<u64>().ok()?;
    let min = parts.next()?.parse::<u64>().ok()?;
    let pat = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((maj, min, pat))
}

pub fn parse_sha256sums(contents: &str, asset: &str) -> Option<String> {
    for line in contents.lines() {
        let mut it = line.split_whitespace();
        let Some(hash) = it.next() else { continue };
        let Some(name_raw) = it.next() else { continue };
        let name = name_raw.trim_start_matches('*');
        if name == asset && hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub fn verify_sha256(bytes: &[u8], expected_hex: &str) -> bool {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let actual = format!("{:x}", hasher.finalize());
    actual.eq_ignore_ascii_case(expected_hex.trim())
}

fn is_local_override() -> bool {
    std::env::var("SB_UPDATE_API")
        .ok()
        .map(|u| u.starts_with("http://127.0.0.1") || u.starts_with("http://localhost"))
        .unwrap_or(false)
}

fn url_allowed(url: &str) -> bool {
    if url.starts_with("https://") {
        return true;
    }
    is_local_override()
        && (url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost"))
}

fn api_url() -> String {
    std::env::var("SB_UPDATE_API")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_UPDATE_API.to_string())
}

fn http_agent(timeout_secs: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(timeout_secs)))
        .http_status_as_error(false)
        .user_agent(format!("sb/{}", crate::VERSION))
        .build()
        .into()
}

pub fn fetch_latest_release(url: &str, timeout_secs: u64) -> Result<ReleaseInfo, String> {
    if !url_allowed(url) {
        return Err(format!("refused: insecure update URL '{}'", url));
    }
    let agent = http_agent(timeout_secs);
    let mut resp = agent
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("update check failed: {}", e))?;
    let status = resp.status().as_u16();
    if status != 200 {
        return Err(format!("update check returned HTTP {}", status));
    }
    let body = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("invalid update response: {}", e))?;
    let doc: Value =
        serde_json::from_str(&body).map_err(|e| format!("invalid update JSON: {}", e))?;
    let tag = doc
        .get("tag_name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let version =
        parse_semver(&tag).ok_or_else(|| format!("cannot parse release tag '{}'", tag))?;
    let mut assets = Vec::new();
    if let Some(arr) = doc.get("assets").and_then(Value::as_array) {
        for item in arr {
            if let (Some(name), Some(dl)) = (
                item.get("name").and_then(Value::as_str),
                item.get("browser_download_url").and_then(Value::as_str),
            ) {
                assets.push((name.to_string(), dl.to_string()));
            }
        }
    }
    Ok(ReleaseInfo {
        tag,
        version,
        assets,
    })
}

fn download_bytes(url: &str, timeout_secs: u64, limit: u64) -> Result<Vec<u8>, String> {
    if !url_allowed(url) {
        return Err(format!("refused: insecure asset URL '{}'", url));
    }
    let agent = http_agent(timeout_secs);
    let mut resp = agent
        .get(url)
        .call()
        .map_err(|e| format!("download failed ({}): {}", url, e))?;
    let status = resp.status().as_u16();
    if status != 200 {
        return Err(format!("download returned HTTP {} for {}", status, url));
    }
    let mut buf = Vec::new();
    resp.body_mut()
        .as_reader()
        .take(limit + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("read error: {}", e))?;
    if buf.len() as u64 > limit {
        return Err(format!("asset exceeded {} byte limit", limit));
    }
    Ok(buf)
}

fn find_asset<'a>(info: &'a ReleaseInfo, name: &str) -> Option<&'a str> {
    info.assets
        .iter()
        .find(|(n, _)| n == name)
        .map(|(_, u)| u.as_str())
}

fn is_executable_magic(bytes: &[u8]) -> bool {
    if bytes.len() < 4 {
        return false;
    }
    // ELF, Mach-O (32/64/universal), PE/MZ
    matches!(&bytes[0..4], [0x7F, b'E', b'L', b'F'])
        || matches!(
            &bytes[0..4],
            [0xFE, 0xED, 0xFA, 0xCE]
                | [0xCE, 0xFA, 0xED, 0xFE]
                | [0xFE, 0xED, 0xFA, 0xCF]
                | [0xCF, 0xFA, 0xED, 0xFE]
                | [0xCA, 0xFE, 0xBA, 0xBE]
        )
        || (bytes[0] == b'M' && bytes[1] == b'Z')
}

/// Downloads `asset_name` + `SHA256SUMS.txt` from `info`, verifies SHA-256
/// strictly (fail-closed), and atomically replaces `target_exe`.
pub fn install_release_to(
    info: &ReleaseInfo,
    asset_name: &str,
    target_exe: &Path,
) -> Result<(), String> {
    let sums_url = find_asset(info, SUMS_ASSET).ok_or_else(|| {
        format!(
            "release {} has no {} — refusing unverified download (use `cargo install --git https://github.com/Alrevion/second-brain-protocol`)",
            info.tag, SUMS_ASSET
        )
    })?;
    let bin_url = find_asset(info, asset_name).ok_or_else(|| {
        format!(
            "no prebuilt binary '{}' in release {} — install/update with `cargo install --git https://github.com/Alrevion/second-brain-protocol`",
            asset_name, info.tag
        )
    })?;

    let sums_bytes = download_bytes(sums_url, DOWNLOAD_TIMEOUT_SECS, 1024 * 1024)?;
    let sums_text =
        String::from_utf8(sums_bytes).map_err(|_| "invalid UTF-8 in SHA256SUMS.txt".to_string())?;
    let expected_hash = parse_sha256sums(&sums_text, asset_name).ok_or_else(|| {
        format!(
            "{} does not contain a checksum for '{}' — refusing update",
            SUMS_ASSET, asset_name
        )
    })?;

    let bin_bytes = download_bytes(bin_url, DOWNLOAD_TIMEOUT_SECS, MAX_BINARY_BYTES)?;
    if !verify_sha256(&bin_bytes, &expected_hash) {
        return Err(format!(
            "SHA-256 mismatch for '{}' in {} — refusing update",
            asset_name, info.tag
        ));
    }
    if !is_local_override() && !is_executable_magic(&bin_bytes) {
        return Err("downloaded file is not a recognized executable — refusing update".into());
    }

    let parent = target_exe
        .parent()
        .ok_or_else(|| "cannot resolve binary parent directory".to_string())?;
    let tmp_path = parent.join(format!(".sb-update-{}-{}", std::process::id(), unix_now()));
    std::fs::write(&tmp_path, &bin_bytes)
        .map_err(|e| format!("cannot write temp binary '{}': {}", tmp_path.display(), e))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(e) = std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o755))
        {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(format!("cannot chmod temp binary: {}", e));
        }
        if let Err(e) = std::fs::rename(&tmp_path, target_exe) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(format!("cannot replace '{}': {}", target_exe.display(), e));
        }
    }

    #[cfg(windows)]
    {
        let backup = parent.join("sb.exe.old");
        let _ = std::fs::remove_file(&backup);
        if target_exe.exists() {
            std::fs::rename(target_exe, &backup)
                .map_err(|e| format!("cannot move running binary aside: {}", e))?;
        }
        if let Err(e) = std::fs::rename(&tmp_path, target_exe) {
            let _ = std::fs::rename(&backup, target_exe);
            let _ = std::fs::remove_file(&tmp_path);
            return Err(format!("cannot replace '{}': {}", target_exe.display(), e));
        }
    }

    Ok(())
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn is_dev_binary(exe: &Path) -> bool {
    let s = exe.to_string_lossy().replace('\\', "/");
    s.contains("/target/debug/") || s.contains("/target/release/")
}

fn cache_path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("SB_UPDATE_CACHE") {
        if !p.trim().is_empty() {
            return Some(PathBuf::from(p));
        }
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    Some(PathBuf::from(home).join(".sb").join("update-check.json"))
}

fn recently_checked(path: &Path) -> bool {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(v) = serde_json::from_str::<Value>(&raw) else {
        return false;
    };
    let last = v
        .get("last_checked_unix")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    unix_now().saturating_sub(last) < CHECK_INTERVAL_SECS
}

fn record_checked(path: &Path, tag: &str) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let payload = json!({
        "last_checked_unix": unix_now(),
        "latest_tag": tag,
    });
    let _ = std::fs::write(path, serde_json::to_string(&payload).unwrap_or_default());
}

fn effective_mode(config_mode: &str) -> &str {
    if std::env::var("SB_NO_UPDATE")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
    {
        return "off";
    }
    if let Ok(env_mode) = std::env::var("SB_AUTO_UPDATE") {
        match env_mode.trim().to_ascii_lowercase().as_str() {
            "auto" => return "auto",
            "notify" => return "notify",
            "off" | "false" | "0" => return "off",
            _ => {}
        }
    }
    config_mode
}

/// Cleans up leftover backup binaries and runs at-most-daily auto-update/check
/// on normal CLI commands (never during MCP `serve`, `CI`, or `/target/` builds).
pub fn maybe_auto_update(cmd: &str, config_mode: &str) {
    if matches!(
        cmd,
        "serve" | "mcp-config" | "gen-docs" | "update" | "version" | "--version"
    ) {
        return;
    }
    if std::env::var("CI").is_ok() {
        return;
    }
    let mode = effective_mode(config_mode);
    if mode == "off" {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    // Remove leftover Windows backup binary if present.
    if let Some(parent) = exe.parent() {
        let old = parent.join("sb.exe.old");
        if old.exists() {
            let _ = std::fs::remove_file(old);
        }
    }
    if is_dev_binary(&exe) && !is_local_override() {
        return;
    }
    let Some(cache) = cache_path() else { return };
    if recently_checked(&cache) {
        return;
    }
    let Some(current) = parse_semver(crate::VERSION) else {
        return;
    };
    let Ok(info) = fetch_latest_release(&api_url(), CHECK_TIMEOUT_SECS) else {
        // Record attempt so offline machines do not stall every command for 3 s.
        record_checked(&cache, crate::VERSION);
        return;
    };
    record_checked(&cache, &info.tag);
    if info.version <= current {
        return;
    }
    if mode == "notify" {
        eprintln!(
            "update available: sb {} -> {} — run `sb update`",
            crate::VERSION,
            info.tag.trim_start_matches('v')
        );
        return;
    }
    let Some(asset) = current_asset_name() else {
        return;
    };
    if install_release_to(&info, asset, &exe).is_ok() {
        eprintln!(
            "sb auto-updated: {} -> {} (restart any running `sb serve` MCP session)",
            crate::VERSION,
            info.tag.trim_start_matches('v')
        );
    }
}

/// Explicit CLI command `sb update [--check] [--force]`.
pub fn cmd_update(check_only: bool, force: bool) -> Result<String, String> {
    let current = parse_semver(crate::VERSION)
        .ok_or_else(|| format!("invalid compiled version '{}'", crate::VERSION))?;
    let info = fetch_latest_release(&api_url(), DOWNLOAD_TIMEOUT_SECS)?;
    if let Some(cache) = cache_path() {
        record_checked(&cache, &info.tag);
    }
    let latest_str = info.tag.trim_start_matches('v');
    if !force && info.version <= current {
        return Ok(format!(
            "up to date: sb {} (latest {})",
            crate::VERSION,
            info.tag
        ));
    }
    if check_only {
        return Ok(format!(
            "update available: sb {} -> {} — run `sb update`",
            crate::VERSION,
            latest_str
        ));
    }
    let asset = current_asset_name().ok_or_else(|| {
        "no prebuilt binary for this platform — update with `cargo install --git https://github.com/Alrevion/second-brain-protocol`"
            .to_string()
    })?;
    let exe =
        std::env::current_exe().map_err(|e| format!("cannot locate current binary: {}", e))?;
    install_release_to(&info, asset, &exe)?;
    Ok(format!(
        "updated: sb {} -> {} ({})\nrestart any running `sb serve` MCP session and run `sb index <vault>` if index_version changed",
        crate::VERSION,
        latest_str,
        exe.display()
    ))
}
