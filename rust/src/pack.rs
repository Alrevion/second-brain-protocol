//! `sb install` — local and remote pack installation (PLUGIN-SPEC §8), fail-closed.
//!
//! Supported sources:
//! - Local directory: `sb install ./packs/my-pack [vault]`
//! - HTTPS `.tar.gz` / `.tgz` archive: `sb install https://...tar.gz [vault] [--sha256 <hex>]`
//! - GitHub shorthand: `sb install github:<owner>/<repo>[@<ref>][#<subpath>] [vault] [--sha256 <hex>]`
//!
//! Everything is downloaded/extracted to a temp dir, checked against tar-bomb /
//! symlink / path-traversal rules, and validated before anything is copied into
//! the vault; a type collision or checksum mismatch is a hard error.

use crate::check::{check_core_compat, plugin_problems, CoreCompat};
use crate::model;
use crate::update;
use crate::util::read_text;
use flate2::read::GzDecoder;
use serde_json::{json, Value};
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tar::{Archive, EntryType};

const DOWNLOAD_TIMEOUT_SECS: u64 = 45;
const MAX_ARCHIVE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_EXTRACTED_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ARCHIVE_ENTRIES: usize = 2_000;
const SUMS_ASSET: &str = "SHA256SUMS.txt";

fn fail<T>(message: &str) -> Result<T, String> {
    Err(format!("install refused: {}", message))
}

struct TempCleanup(PathBuf);

impl Drop for TempCleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn local_http_allowed() -> bool {
    std::env::var("SB_ALLOW_LOCAL_HTTP")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

fn url_allowed(url: &str) -> bool {
    if url.starts_with("https://") {
        return true;
    }
    local_http_allowed()
        && (url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost"))
}

fn http_agent(timeout_secs: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(timeout_secs)))
        .http_status_as_error(false)
        .user_agent(format!("sb/{}", crate::VERSION))
        .build()
        .into()
}

fn download_bytes(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    if !url_allowed(url) {
        return fail(&format!("insecure pack URL '{}' (HTTPS required)", url));
    }
    let agent = http_agent(DOWNLOAD_TIMEOUT_SECS);
    let mut resp = agent
        .get(url)
        .call()
        .map_err(|e| format!("install refused: download failed ({}): {}", url, e))?;
    let status = resp.status().as_u16();
    if status != 200 {
        return fail(&format!("download returned HTTP {} for {}", status, url));
    }
    let mut buf = Vec::new();
    resp.body_mut()
        .as_reader()
        .take(limit + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("install refused: read error: {}", e))?;
    if buf.len() as u64 > limit {
        return fail(&format!("archive exceeded {} byte limit", limit));
    }
    Ok(buf)
}

fn fetch_optional_sums(sums_url: &str) -> Result<Option<String>, String> {
    if !url_allowed(sums_url) {
        return Ok(None);
    }
    let agent = http_agent(15);
    let Ok(mut resp) = agent.get(sums_url).call() else {
        return Ok(None);
    };
    if resp.status().as_u16() != 200 {
        return Ok(None);
    }
    let mut buf = Vec::new();
    resp.body_mut()
        .as_reader()
        .take(1024 * 1024 + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("install refused: cannot read {}: {}", SUMS_ASSET, e))?;
    if buf.len() > 1024 * 1024 {
        return fail("SHA256SUMS.txt exceeded 1 MB limit");
    }
    let text = String::from_utf8(buf)
        .map_err(|_| format!("install refused: invalid UTF-8 in {}", SUMS_ASSET))?;
    Ok(Some(text))
}

/// Validates a GitHub release asset URL's sibling `SHA256SUMS.txt` when present.
fn verify_archive_hash(
    url: &str,
    bytes: &[u8],
    explicit_sha256: Option<&str>,
) -> Result<Option<String>, String> {
    if let Some(expected) = explicit_sha256 {
        let hex = expected.trim();
        if hex.len() != 64 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return fail("--sha256 must be a 64-character hex digest");
        }
        if !update::verify_sha256(bytes, hex) {
            return fail(&format!(
                "SHA-256 mismatch for '{}' — nothing unpacked",
                url
            ));
        }
        return Ok(Some(format!(
            "verified SHA-256 ({})",
            hex.to_ascii_lowercase()
        )));
    }
    // Auto-check sibling SHA256SUMS.txt on GitHub Release downloads (or local test mirrors).
    if let Some((dir_url, asset_name)) = url.rsplit_once('/') {
        let is_gh_release = url.contains("/releases/download/")
            || url.contains("/releases/latest/download/")
            || (local_http_allowed()
                && (url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost")));
        if is_gh_release && !asset_name.is_empty() {
            let sums_url = format!("{}/{}", dir_url, SUMS_ASSET);
            if let Some(sums_text) = fetch_optional_sums(&sums_url)? {
                let expected =
                    update::parse_sha256sums(&sums_text, asset_name).ok_or_else(|| {
                        format!(
                            "install refused: {} found at {} but has no entry for '{}'",
                            SUMS_ASSET, sums_url, asset_name
                        )
                    })?;
                if !update::verify_sha256(bytes, &expected) {
                    return fail(&format!(
                        "SHA-256 mismatch against {} for '{}' — nothing unpacked",
                        SUMS_ASSET, asset_name
                    ));
                }
                return Ok(Some(format!(
                    "verified SHA-256 via {} ({})",
                    SUMS_ASSET, expected
                )));
            }
        }
    }
    Ok(None)
}

fn safe_rel_path(path: &Path) -> Result<PathBuf, String> {
    let mut clean = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return fail(&format!(
                    "unsafe path '{}' inside archive (traversal/absolute path rejected)",
                    path.display()
                ));
            }
        }
    }
    Ok(clean)
}

fn extract_tar_gz(bytes: &[u8], dest: &Path) -> Result<(), String> {
    let gz = GzDecoder::new(Cursor::new(bytes));
    let mut archive = Archive::new(gz);
    let mut total_bytes: u64 = 0;
    let mut entries_seen: usize = 0;

    let entries = archive
        .entries()
        .map_err(|e| format!("install refused: invalid tar.gz archive ({})", e))?;
    for entry in entries {
        entries_seen += 1;
        if entries_seen > MAX_ARCHIVE_ENTRIES {
            return fail(&format!(
                "archive exceeded {} entry limit",
                MAX_ARCHIVE_ENTRIES
            ));
        }
        let mut entry =
            entry.map_err(|e| format!("install refused: corrupt archive entry ({})", e))?;
        let entry_type = entry.header().entry_type();
        let raw_path = entry
            .path()
            .map_err(|e| format!("install refused: invalid entry path ({})", e))?
            .into_owned();
        let rel = safe_rel_path(&raw_path)?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let out_path = dest.join(&rel);
        match entry_type {
            EntryType::Directory => {
                std::fs::create_dir_all(&out_path)
                    .map_err(|e| format!("install refused: cannot create dir ({})", e))?;
            }
            EntryType::Regular => {
                let size = entry
                    .header()
                    .size()
                    .map_err(|e| format!("install refused: bad entry size ({})", e))?;
                total_bytes = total_bytes.saturating_add(size);
                if total_bytes > MAX_EXTRACTED_BYTES {
                    return fail(&format!(
                        "uncompressed archive exceeded {} byte limit",
                        MAX_EXTRACTED_BYTES
                    ));
                }
                if let Some(parent) = out_path.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| {
                        format!("install refused: cannot create parent dir ({})", e)
                    })?;
                }
                let mut file = std::fs::File::create(&out_path)
                    .map_err(|e| format!("install refused: cannot create file ({})", e))?;
                let copied =
                    std::io::copy(&mut entry.by_ref().take(MAX_EXTRACTED_BYTES + 1), &mut file)
                        .map_err(|e| format!("install refused: extract error ({})", e))?;
                if copied > MAX_EXTRACTED_BYTES {
                    return fail("extracted file exceeded size limit");
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if let Ok(mode) = entry.header().mode() {
                        if mode & 0o111 != 0 {
                            let _ = std::fs::set_permissions(
                                &out_path,
                                std::fs::Permissions::from_mode(0o755),
                            );
                        }
                    }
                }
            }
            other => {
                return fail(&format!(
                    "archive contains unsupported entry '{}' ({:?}) — symlinks, hardlinks, and device nodes are rejected",
                    raw_path.display(),
                    other
                ));
            }
        }
    }
    Ok(())
}

/// If the unpacked root has no `pack.json` and contains exactly one top-level
/// directory (standard GitHub tarball layout), descend into it.
fn resolve_unpacked_root(dir: &Path, subpath: Option<&str>) -> Result<PathBuf, String> {
    let base = if dir.join("pack.json").is_file() {
        dir.to_path_buf()
    } else {
        let mut kids = Vec::new();
        for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if entry.path().is_dir() {
                kids.push(entry.path());
            }
        }
        if kids.len() == 1 && (subpath.is_some() || kids[0].join("pack.json").is_file()) {
            kids.remove(0)
        } else {
            dir.to_path_buf()
        }
    };
    if let Some(sub) = subpath {
        let clean = safe_rel_path(Path::new(sub))?;
        let target = base.join(clean);
        if !target.is_dir() {
            return fail(&format!(
                "subpath '{}' not found in downloaded archive",
                sub
            ));
        }
        Ok(target)
    } else {
        Ok(base)
    }
}

/// Parses `github:<owner>/<repo>[@<ref>][#<subpath>]`.
fn parse_github_spec(
    spec: &str,
) -> Result<(String, String, Option<String>, Option<String>), String> {
    let rest = spec
        .strip_prefix("github:")
        .ok_or_else(|| "not a github: spec".to_string())?;
    let (repo_and_ref, subpath) = match rest.split_once('#') {
        Some((l, r)) if !r.trim().is_empty() => (l, Some(r.trim().to_string())),
        Some((l, _)) => (l, None),
        None => (rest, None),
    };
    let (repo_part, git_ref) = match repo_and_ref.split_once('@') {
        Some((l, r)) if !r.trim().is_empty() => (l, Some(r.trim().to_string())),
        Some((l, _)) => (l, None),
        None => (repo_and_ref, None),
    };
    let mut parts = repo_part.split('/');
    let owner = parts.next().unwrap_or("").trim();
    let repo = parts.next().unwrap_or("").trim();
    if owner.is_empty() || repo.is_empty() || parts.next().is_some() {
        return fail(&format!(
            "invalid GitHub spec '{}' (expected github:<owner>/<repo>[@<ref>][#<subpath>])",
            spec
        ));
    }
    let valid_seg = |s: &str| {
        s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            && !s.contains("..")
    };
    if !valid_seg(owner) || !valid_seg(repo) {
        return fail(&format!("invalid GitHub owner/repo in '{}'", spec));
    }
    if let Some(ref r) = git_ref {
        if r.contains("..") || r.contains('\\') || r.starts_with('/') {
            return fail(&format!("invalid Git ref '{}' in '{}'", r, spec));
        }
    }
    Ok((owner.to_string(), repo.to_string(), git_ref, subpath))
}

fn resolve_github_release_pack_url(
    owner: &str,
    repo: &str,
    git_ref: Option<&str>,
) -> Option<String> {
    let api_base = std::env::var("SB_GITHUB_API")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "https://api.github.com".to_string());
    let release_url = match git_ref {
        Some(tag) => format!(
            "{}/repos/{}/{}/releases/tags/{}",
            api_base, owner, repo, tag
        ),
        None => format!("{}/repos/{}/{}/releases/latest", api_base, owner, repo),
    };
    let info = update::fetch_latest_release(&release_url, 15).ok()?;
    let candidates: Vec<&str> = info
        .assets
        .iter()
        .filter(|(n, _)| {
            (n.ends_with(".tar.gz") || n.ends_with(".tgz"))
                && (n.starts_with("sb-pack-")
                    || n.starts_with(&format!("{}-", repo))
                    || n == &format!("{}.tar.gz", repo))
        })
        .map(|(_, u)| u.as_str())
        .collect();
    if candidates.len() == 1 {
        Some(candidates[0].to_string())
    } else {
        None
    }
}

fn make_temp_dir() -> Result<TempCleanup, String> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!("sb-install-{}-{}", std::process::id(), nanos));
    std::fs::create_dir_all(&path)
        .map_err(|e| format!("install refused: cannot create temp dir ({})", e))?;
    Ok(TempCleanup(path))
}

/// Unified entry point for `sb install <dir | https://...tar.gz | github:owner/repo[@ref][#subpath]> [vault] [--sha256 <hex>]`.
pub fn cmd_install_source(
    source: &str,
    root: &Path,
    explicit_sha256: Option<&str>,
) -> Result<String, String> {
    cmd_install_source_with_registry(source, root, explicit_sha256, None)
}

pub fn cmd_install_source_with_registry(
    source: &str,
    root: &Path,
    explicit_sha256: Option<&str>,
    registry_filter: Option<&str>,
) -> Result<String, String> {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return fail("missing pack source (directory, https://...tar.gz, or github:owner/repo[@ref][#subpath])");
    }

    // Remote GitHub shorthand
    if trimmed.starts_with("github:") {
        let (owner, repo, git_ref, subpath) = parse_github_spec(trimmed)?;
        let (dl_url, effective_subpath) = if subpath.is_none() {
            if let Some(asset_url) =
                resolve_github_release_pack_url(&owner, &repo, git_ref.as_deref())
            {
                (asset_url, None)
            } else {
                let ref_seg = git_ref.as_deref().unwrap_or("HEAD");
                (
                    format!(
                        "https://codeload.github.com/{}/{}/tar.gz/{}",
                        owner, repo, ref_seg
                    ),
                    None,
                )
            }
        } else {
            let ref_seg = git_ref.as_deref().unwrap_or("HEAD");
            (
                format!(
                    "https://codeload.github.com/{}/{}/tar.gz/{}",
                    owner, repo, ref_seg
                ),
                subpath,
            )
        };
        let bytes = download_bytes(&dl_url, MAX_ARCHIVE_BYTES)?;
        let hash_note = verify_archive_hash(&dl_url, &bytes, explicit_sha256)?;
        let tmp = make_temp_dir()?;
        extract_tar_gz(&bytes, &tmp.0)?;
        let pack_dir = resolve_unpacked_root(&tmp.0, effective_subpath.as_deref())?;
        let mut out = cmd_install(&pack_dir, root)?;
        out = format!(
            "downloaded: {}\n{}{}",
            dl_url,
            hash_note.map(|n| format!("{}\n", n)).unwrap_or_default(),
            out
        );
        return Ok(out);
    }

    // Remote HTTP(S) tarball URL
    if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        let bytes = download_bytes(trimmed, MAX_ARCHIVE_BYTES)?;
        let hash_note = verify_archive_hash(trimmed, &bytes, explicit_sha256)?;
        let tmp = make_temp_dir()?;
        extract_tar_gz(&bytes, &tmp.0)?;
        let pack_dir = resolve_unpacked_root(&tmp.0, None)?;
        let mut out = cmd_install(&pack_dir, root)?;
        out = format!(
            "downloaded: {}\n{}{}",
            trimmed,
            hash_note.map(|n| format!("{}\n", n)).unwrap_or_default(),
            out
        );
        return Ok(out);
    }

    // Local directory
    let local_path = Path::new(trimmed);
    if local_path.exists() {
        if explicit_sha256.is_some() {
            return fail("--sha256 applies only to remote archive installs");
        }
        return cmd_install(local_path, root);
    }

    // Bare or namespaced registry plugin ID (e.g. `formula-verifier` or `owner/my-pack`)
    if crate::plugins_reg::valid_plugin_id(trimmed) {
        let cfg = crate::config::load(root);
        let (reg_name, url, reg_sha) =
            crate::plugins_reg::resolve_download_cfg(&cfg, trimmed, registry_filter)?;
        let sha_to_use = explicit_sha256.unwrap_or(&reg_sha);
        let bytes = download_bytes(&url, MAX_ARCHIVE_BYTES)?;
        let hash_note = verify_archive_hash(&url, &bytes, Some(sha_to_use))?;
        let tmp = make_temp_dir()?;
        extract_tar_gz(&bytes, &tmp.0)?;
        let pack_dir = resolve_unpacked_root(&tmp.0, None)?;
        let mut out = cmd_install(&pack_dir, root)?;
        out = format!(
            "registry: [{}] {}\ndownloaded: {}\n{}{}",
            reg_name,
            trimmed,
            url,
            hash_note.map(|n| format!("{}\n", n)).unwrap_or_default(),
            out
        );
        return Ok(out);
    }

    if explicit_sha256.is_some() {
        return fail("--sha256 applies only to remote archive installs");
    }
    cmd_install(local_path, root)
}

fn plugin_manifests_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    model::walk_all(dir, &mut |p| {
        if p.file_name().map(|n| n == "plugin.json").unwrap_or(false) {
            out.push(p.to_path_buf());
        }
    });
    out.sort();
    out
}

pub fn validate_pack_dir(src: &Path, reg: &model::Registry) -> Result<Value, String> {
    validate_pack(src, reg)
}

fn validate_pack(src: &Path, reg: &model::Registry) -> Result<Value, String> {
    let pack_path = src.join("pack.json");
    if !pack_path.is_file() {
        return fail(&format!("'{}' has no pack.json", src.display()));
    }
    let manifest: Value = match read_text(&pack_path)
        .map_err(|e| e.to_string())
        .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))
    {
        Ok(m) => m,
        Err(e) => return fail(&format!("pack.json is not valid JSON ({})", e)),
    };
    for key in ["pack", "version", "installs"] {
        if !model::truthy(manifest.get(key)) {
            return fail(&format!("pack.json is missing '{}'", key));
        }
    }
    let installs = match manifest.get("installs").and_then(Value::as_array) {
        Some(a) if !a.is_empty() => a.clone(),
        _ => return fail("'installs' must be a non-empty list of relative paths"),
    };

    let mut problems: Vec<String> = Vec::new();
    let mut fragment_files: Vec<(String, PathBuf)> = Vec::new();
    for rel in &installs {
        let rel = model::json_str(rel);
        if safe_rel_path(Path::new(&rel)).is_err() {
            problems.push(format!("install target '{}' escapes the vault", rel));
            continue;
        }
        let source = src.join(&rel);
        if !source.exists() {
            problems.push(format!("install target '{}' is missing from the pack", rel));
            continue;
        }
        if source.is_dir() {
            for manifest_path in plugin_manifests_under(&source) {
                let rel_display = manifest_path
                    .strip_prefix(src)
                    .unwrap_or(&manifest_path)
                    .to_string_lossy()
                    .to_string();
                let parsed: Result<Value, String> = read_text(&manifest_path)
                    .map_err(|e| e.to_string())
                    .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()));
                match parsed {
                    Ok(plugin) => {
                        for problem in plugin_problems(&plugin) {
                            problems.push(format!("{}: {}", rel_display, problem));
                        }
                        let core_range = model::get_string(&plugin, "core");
                        if !core_range.is_empty() {
                            match check_core_compat(&core_range) {
                                CoreCompat::Ok => {}
                                CoreCompat::Warn(msg) => {
                                    eprintln!("WARN {}: {}", rel_display, msg);
                                }
                                CoreCompat::Error(msg) => {
                                    problems.push(format!("{}: {}", rel_display, msg));
                                }
                            }
                        }
                    }
                    Err(e) => problems.push(format!("{}: not valid JSON ({})", rel_display, e)),
                }
            }
        } else if source.extension().map(|e| e == "json").unwrap_or(false) {
            fragment_files.push((rel.clone(), source));
        }
    }
    for (rel, source) in &fragment_files {
        let parsed: Result<Value, String> = read_text(source)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()));
        match parsed {
            Err(e) => problems.push(format!("{}: fragment is not valid JSON ({})", rel, e)),
            Ok(fragment) => {
                if let Some(types) = fragment.get("types").and_then(Value::as_object) {
                    for type_name in types.keys() {
                        if reg.entry(type_name).is_some() {
                            problems.push(format!(
                                "fragment type '{}' collides with an existing type — a fragment \
                                 may never redefine (PLUGIN-SPEC §8)",
                                type_name
                            ));
                        }
                    }
                }
            }
        }
    }
    if !problems.is_empty() {
        return fail(&format!(
            "pack validation failed (fail-closed, nothing was copied):\n  - {}",
            problems.join("\n  - ")
        ));
    }
    Ok(manifest)
}

pub fn cmd_install(src: &Path, root: &Path) -> Result<String, String> {
    if !src.is_dir() {
        return fail(&format!("'{}' is not a directory", src.display()));
    }
    // Fail-closed order: refuse to overwrite ANY target before validating —
    // a re-install must say "already exists", never collide with itself.
    let pack_path = src.join("pack.json");
    if !pack_path.is_file() {
        return fail(&format!("'{}' has no pack.json", src.display()));
    }
    let manifest: Value = read_text(&pack_path)
        .map_err(|e| format!("install refused: pack.json is not valid JSON ({})", e))
        .and_then(|t| {
            serde_json::from_str(&t)
                .map_err(|e| format!("install refused: pack.json is not valid JSON ({})", e))
        })?;
    let installs = manifest
        .get("installs")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(model::json_str).collect::<Vec<String>>())
        .unwrap_or_default();
    if installs.is_empty() {
        return fail("'installs' must be a non-empty list of relative paths");
    }
    for rel in &installs {
        safe_rel_path(Path::new(rel))?;
        if root.join(rel).exists() {
            return fail(&format!(
                "'{}' already exists in the vault — refusing to overwrite",
                rel
            ));
        }
    }

    let reg = model::load(root);
    if !reg.errors.is_empty() {
        for error in &reg.errors {
            eprintln!("FAIL registry: {}", error);
        }
        return fail("the vault registry itself has errors — fix them first");
    }
    let manifest = validate_pack(src, &reg)?;

    let mut copied: Vec<String> = Vec::new();
    for rel in &installs {
        let source = src.join(rel);
        let target = root.join(rel);
        if source.is_dir() {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).ok();
            }
            copy_tree(&source, &target).map_err(|e| e.to_string())?;
            copied.push(format!("{}/", rel));
        } else {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).ok();
            }
            std::fs::copy(&source, &target).map_err(|e| e.to_string())?;
            copied.push(rel.clone());
        }
    }

    // declared blast radius now in the vault (nothing was executed)
    let mut executing: Vec<String> = Vec::new();
    for manifest_path in plugin_manifests_under(&root.join("plugins")) {
        let parsed: Result<Value, String> = read_text(&manifest_path)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()));
        if let Ok(plugin) = parsed {
            if model::truthy(plugin.get("executes")) {
                let permissions = plugin
                    .get("permissions")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                executing.push(format!(
                    "{} (network={}, shell={}, paths={})",
                    model::get_string(&plugin, "name"),
                    model::json_str(permissions.get("network").unwrap_or(&json!(false))),
                    model::json_str(permissions.get("shell").unwrap_or(&json!(false))),
                    model::json_str(permissions.get("paths").unwrap_or(&json!([])))
                ));
            }
        }
    }

    let mut out = format!(
        "installed pack '{}' v{}: {} item(s) copied\n",
        model::get_string(&manifest, "pack"),
        model::get_string(&manifest, "version"),
        copied.len()
    );
    for rel in &copied {
        out.push_str(&format!("  + {}\n", rel));
    }
    if !executing.is_empty() {
        out.push_str("declared blast radius now in the vault (nothing was executed):\n");
        for item in &executing {
            out.push_str(&format!("  ! {}\n", item));
        }
    }
    out.push_str("next: `sb check .` then `sb doctor .` (smoke test per PLUGIN-SPEC §8)");
    Ok(out)
}

fn copy_tree(source: &Path, target: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(target)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let from = entry.path();
        let to = target.join(entry.file_name());
        if from.is_dir() {
            copy_tree(&from, &to)?;
        } else {
            std::fs::copy(&from, &to)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Ok(meta) = std::fs::metadata(&from) {
                    if meta.permissions().mode() & 0o111 != 0 {
                        let _ =
                            std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o755));
                    }
                }
            }
        }
    }
    Ok(())
}
