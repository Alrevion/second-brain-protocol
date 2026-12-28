//! Launch-time enforcement of declared plugin permissions (M1).
//!
//! `Sandbox` gates what a plugin process may touch AT LAUNCH: cwd, scrubbed
//! env, timeout, declared filesystem paths, network hosts, shell. The child
//! rebuilds the guard with `Sandbox::from_env()` (the parent exports
//! SB_PERMISSIONS). OS-level isolation (seccomp, containers) stays the host
//! runtime's job — this layer guarantees nothing runs without a declaration.

use crate::check::{check_core_compat, CoreCompat};
use crate::config;
use crate::model;
use crate::util::read_text;
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const SB_PERMISSIONS_ENV: &str = "SB_PERMISSIONS";

#[derive(Debug)]
pub struct SandboxViolation(pub String);

impl std::fmt::Display for SandboxViolation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Clone)]
pub struct Sandbox {
    pub root: PathBuf,
    /// None = any host allowed (network: true); Some(set) = allowlist (may be empty)
    pub net_hosts: Option<std::collections::BTreeSet<String>>,
    pub shell: bool,
    pub paths: Vec<PathBuf>,
}

fn parse_permissions(
    permissions: &Value,
) -> (
    Option<std::collections::BTreeSet<String>>,
    bool,
    Vec<String>,
) {
    let network = permissions
        .get("network")
        .cloned()
        .unwrap_or(Value::Bool(false));
    let net_hosts = match network {
        Value::Bool(true) => None,
        Value::Bool(false) => Some(Default::default()),
        Value::Array(items) => Some(
            items
                .iter()
                .map(model::json_str)
                .collect::<std::collections::BTreeSet<String>>(),
        ),
        _ => Some(Default::default()),
    };
    let shell = matches!(permissions.get("shell"), Some(Value::Bool(true)));
    let paths = permissions
        .get("paths")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(model::json_str).collect::<Vec<String>>())
        .unwrap_or_default();
    (net_hosts, shell, paths)
}

impl Sandbox {
    fn build(root: &Path, permissions: &Value) -> Sandbox {
        let (net_hosts, shell, raw_paths) = parse_permissions(permissions);
        let paths = raw_paths
            .iter()
            .map(|p| root.join(p.trim_end_matches('/')))
            .collect();
        Sandbox {
            root: root.to_path_buf(),
            net_hosts,
            shell,
            paths,
        }
    }

    pub fn from_manifest(manifest: &Value, root: &Path) -> Sandbox {
        if model::truthy(manifest.get("executes")) {
            Sandbox::build(root, manifest.get("permissions").unwrap_or(&Value::Null))
        } else {
            Sandbox::build(root, &Value::Null)
        }
    }

    pub fn from_env(root: &Path) -> Sandbox {
        let raw = std::env::var(SB_PERMISSIONS_ENV).unwrap_or_default();
        let value: Value = if raw.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&raw).unwrap_or(Value::Null)
        };
        Sandbox::build(root, &value)
    }

    pub fn export_env(&self) -> String {
        let network = match &self.net_hosts {
            None => json!(true),
            Some(set) if set.is_empty() => json!(false),
            Some(set) => json!(set.iter().cloned().collect::<Vec<String>>()),
        };
        let paths: Vec<String> = self
            .paths
            .iter()
            .filter_map(|p| p.strip_prefix(&self.root).ok())
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .collect();
        serde_json::to_string(&json!({
            "network": network,
            "shell": self.shell,
            "paths": paths,
        }))
        .unwrap_or_else(|_| "{}".into())
    }

    /// Resolve `path` and refuse anything outside the declared paths.
    pub fn check_path(&self, path: &str) -> Result<PathBuf, SandboxViolation> {
        let candidate = Path::new(path);
        let absolute = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            self.root.join(candidate)
        };
        let absolute = match absolute.canonicalize() {
            Ok(p) => p,
            Err(_) => absolute,
        };
        if !absolute.starts_with(&self.root) {
            return Err(SandboxViolation(format!(
                "path '{}' escapes the vault",
                path
            )));
        }
        if self.paths.is_empty() {
            return Err(SandboxViolation(
                "no filesystem paths declared — fs access refused".into(),
            ));
        }
        if !self
            .paths
            .iter()
            .any(|p| absolute == *p || absolute.starts_with(p))
        {
            let declared: Vec<String> = self
                .paths
                .iter()
                .filter_map(|p| p.strip_prefix(&self.root).ok())
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .collect();
            return Err(SandboxViolation(format!(
                "path '{}' is outside declared paths {:?}",
                path, declared
            )));
        }
        Ok(absolute)
    }

    pub fn check_net(&self, url: &str) -> Result<String, SandboxViolation> {
        let host = url
            .split("://")
            .nth(1)
            .and_then(|rest| rest.split('/').next())
            .and_then(|authority| authority.split(':').next())
            .unwrap_or("");
        match &self.net_hosts {
            None => Ok(url.to_string()),
            Some(set) => {
                if set.contains(host) {
                    Ok(url.to_string())
                } else {
                    Err(SandboxViolation(format!(
                        "network host '{}' is not in the declared allowlist {:?}",
                        host,
                        set.iter().cloned().collect::<Vec<String>>()
                    )))
                }
            }
        }
    }

    /// HTTP/HTTPS POST with strict allowlist enforcement, timeout, and no
    /// redirects (so a redirect cannot bypass the declared host allowlist).
    pub fn http_post_json(
        &self,
        url: &str,
        body: &str,
        timeout: u64,
    ) -> Result<String, SandboxViolation> {
        let checked = self.check_net(url)?;
        if !checked.starts_with("http://") && !checked.starts_with("https://") {
            return Err(SandboxViolation(
                "only http:// and https:// targets are reachable from the sandbox".into(),
            ));
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(timeout)))
            .max_redirects(0)
            .max_redirects_will_error(true)
            .build()
            .into();
        let mut resp = agent
            .post(&checked)
            .header("Content-Type", "application/json")
            .send(body.as_bytes())
            .map_err(|e| SandboxViolation(format!("http request failed: {}", e)))?;
        resp.body_mut()
            .read_to_string()
            .map_err(|e| SandboxViolation(format!("http read failed: {}", e)))
    }

    pub fn require_shell(&self) -> Result<(), SandboxViolation> {
        if !self.shell {
            return Err(SandboxViolation(
                "shell is not declared in 'permissions' — refused".into(),
            ));
        }
        Ok(())
    }

    /// macOS SBPL profile: deny writes outside declared paths, hide the user's
    /// home directory (except the vault) from reads, and fail closed on
    /// network unless `permissions.network: true`. `None` when no OS sandbox
    /// mechanism is available on this platform.
    #[cfg(target_os = "macos")]
    fn os_profile(&self) -> Option<String> {
        if !Path::new("/usr/bin/sandbox-exec").is_file() {
            return None;
        }
        let root = self
            .root
            .canonicalize()
            .unwrap_or_else(|_| self.root.clone());
        let mut p = String::from("(version 1)\n(allow default)\n");
        p.push_str("(deny file-write*)\n");
        for path in &self.paths {
            let canon = path.canonicalize().unwrap_or_else(|_| path.clone());
            p.push_str(&format!(
                "(allow file-write* (subpath \"{}\"))\n",
                sbpl_escape(&canon.to_string_lossy())
            ));
        }
        p.push_str("(allow file-write* (literal \"/dev/null\"))\n");
        if let Ok(home) = std::env::var("HOME") {
            if !home.is_empty() {
                // Canonicalize home the same way as root so symlink aliasing
                // cannot make the deny rule miss its target.
                let home_path = PathBuf::from(&home)
                    .canonicalize()
                    .unwrap_or_else(|_| PathBuf::from(&home));
                if root != home_path {
                    // The user's home stays hidden wherever the vault lives:
                    // deny home reads first, then re-allow the vault subtree
                    // (and only the vault) when it sits inside home. A vault
                    // outside home gets the deny with no carve-out, so ~/.ssh
                    // or ~/.aws are invisible to plugin code either way.
                    p.push_str(&format!(
                        "(deny file-read* (subpath \"{}\"))\n",
                        sbpl_escape(&home_path.to_string_lossy())
                    ));
                    if home != home_path.to_string_lossy() {
                        p.push_str(&format!(
                            "(deny file-read* (subpath \"{}\"))\n",
                            sbpl_escape(&home)
                        ));
                    }
                    if root.starts_with(&home_path) {
                        p.push_str(&format!(
                            "(allow file-read* (subpath \"{}\"))\n",
                            sbpl_escape(&root.to_string_lossy())
                        ));
                    }
                }
            }
        }
        if self.net_hosts.is_some() {
            // SBPL cannot express hostname allowlists; any declared
            // allowlist is enforced fail-closed at the OS level (in-process
            // helpers such as http_post_json still enforce the exact list).
            p.push_str("(deny network*)\n");
        }
        Some(p)
    }

    /// Run a plugin executable: scrubbed env (allowlist only), vault cwd,
    /// hard timeout, and OS-level sandbox on macOS when available.
    pub fn spawn(
        &self,
        argv: &[String],
        timeout: u64,
    ) -> Result<std::process::Output, SandboxViolation> {
        let mut cmd;
        #[cfg(target_os = "macos")]
        {
            match self.os_profile() {
                Some(profile) => {
                    cmd = Command::new("/usr/bin/sandbox-exec");
                    cmd.arg("-p").arg(profile);
                    cmd.args(argv);
                }
                None => {
                    cmd = Command::new(&argv[0]);
                    cmd.args(&argv[1..]);
                }
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            cmd = Command::new(&argv[0]);
            cmd.args(&argv[1..]);
        }
        cmd.current_dir(&self.root);
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());
        // Allowlist env: drop everything (secrets, HOME, SB_* state) and pass
        // through only the neutral variables a script may legitimately need.
        cmd.env_clear();
        for (key, val) in std::env::vars_os() {
            let k = key.to_string_lossy();
            if matches!(
                k.as_ref(),
                "PATH"
                    | "LANG"
                    | "LC_ALL"
                    | "LC_CTYPE"
                    | "TERM"
                    | "TMPDIR"
                    | "SYSTEMROOT"
                    | "WINDIR"
                    | "COMSPEC"
                    | "PATHEXT"
            ) {
                cmd.env(&key, &val);
            }
        }
        cmd.env(SB_PERMISSIONS_ENV, self.export_env());
        let mut child = cmd
            .spawn()
            .map_err(|e| SandboxViolation(format!("spawn failed: {}", e)))?;
        let stdout_handle = child.stdout.take().map(|mut pipe| {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = pipe.read_to_end(&mut buf);
                buf
            })
        });
        let stderr_handle = child.stderr.take().map(|mut pipe| {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = pipe.read_to_end(&mut buf);
                buf
            })
        });
        let status = if timeout == 0 {
            child
                .wait()
                .map_err(|e| SandboxViolation(format!("wait failed: {}", e)))?
        } else {
            let deadline = Instant::now() + Duration::from_secs(timeout);
            loop {
                match child.try_wait() {
                    Ok(Some(st)) => break st,
                    Ok(None) => {
                        if Instant::now() >= deadline {
                            let _ = child.kill();
                            let _ = child.wait();
                            if let Some(h) = stdout_handle {
                                let _ = h.join();
                            }
                            if let Some(h) = stderr_handle {
                                let _ = h.join();
                            }
                            return Err(SandboxViolation(format!(
                                "hook timed out after {}s and was terminated",
                                timeout
                            )));
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(e) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(SandboxViolation(format!("wait failed: {}", e)));
                    }
                }
            }
        };
        let stdout = stdout_handle
            .and_then(|h| h.join().ok())
            .unwrap_or_default();
        let stderr = stderr_handle
            .and_then(|h| h.join().ok())
            .unwrap_or_default();
        Ok(std::process::Output {
            status,
            stdout,
            stderr,
        })
    }
}

#[cfg(target_os = "macos")]
fn sbpl_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(all(test, target_os = "macos"))]
mod os_profile_tests {
    use super::*;
    use serde_json::json;

    fn sandbox_for(root: &Path) -> Sandbox {
        Sandbox::build(
            root,
            &json!({"network": false, "shell": true, "paths": ["raw/"]}),
        )
    }

    fn home_path() -> Option<PathBuf> {
        std::env::var("HOME")
            .ok()
            .filter(|h| !h.is_empty())
            .map(|h| {
                PathBuf::from(&h)
                    .canonicalize()
                    .unwrap_or_else(|_| PathBuf::from(&h))
            })
    }

    fn exec_available() -> bool {
        Path::new("/usr/bin/sandbox-exec").is_file()
    }

    #[test]
    fn home_is_denied_even_when_the_vault_lives_outside_home() {
        if !exec_available() {
            return;
        }
        let Some(home) = home_path() else { return };
        // std::env::temp_dir() on macOS is /var/folders/… — outside $HOME.
        let vault = std::env::temp_dir().join(format!("sb-osprof-out-{}", std::process::id()));
        std::fs::create_dir_all(vault.join("raw")).unwrap();
        let profile = sandbox_for(&vault).os_profile().unwrap();
        assert!(
            profile.contains(&format!(
                "(deny file-read* (subpath \"{}\"))",
                home.to_string_lossy()
            )),
            "profile must deny $HOME:\n{profile}"
        );
        assert!(
            !profile.contains("(allow file-read*"),
            "no vault carve-out when the vault is outside $HOME:\n{profile}"
        );
        std::fs::remove_dir_all(&vault).ok();
    }

    #[test]
    fn vault_inside_home_is_reallowed_after_the_home_deny() {
        if !exec_available() {
            return;
        }
        let Some(home) = home_path() else { return };
        let vault = home.join(format!(".sb-osprof-in-{}", std::process::id()));
        std::fs::create_dir_all(&vault).unwrap();
        let profile = sandbox_for(&vault).os_profile().unwrap();
        let deny = format!("(deny file-read* (subpath \"{}\"))", home.to_string_lossy());
        let allow = format!(
            "(allow file-read* (subpath \"{}\"))",
            vault.to_string_lossy()
        );
        assert!(
            profile.contains(&deny),
            "profile must deny $HOME:\n{profile}"
        );
        assert!(
            profile.contains(&allow),
            "profile must re-allow the vault subtree:\n{profile}"
        );
        // SBPL is last-match-wins: the allow must come after the deny.
        assert!(
            profile.find(&deny).unwrap() < profile.find(&allow).unwrap(),
            "allow must follow deny:\n{profile}"
        );
        std::fs::remove_dir_all(&vault).ok();
    }

    #[test]
    fn vault_equal_to_home_cannot_deny_home() {
        if !exec_available() {
            return;
        }
        let Some(home) = home_path() else { return };
        let profile = sandbox_for(&home).os_profile().unwrap();
        assert!(
            !profile.contains("(deny file-read*"),
            "a vault rooted at $HOME must not deny its own reads:\n{profile}"
        );
    }
}

/// True if a plugin named `name` of type `verifier` exists under `plugins/`.
pub fn verifier_exists(root: &Path, name: &str) -> bool {
    let plugins = root.join("plugins");
    if !plugins.is_dir() {
        return false;
    }
    let mut found = false;
    model::walk_all(&plugins, &mut |p| {
        if found || p.file_name().map(|n| n != "plugin.json").unwrap_or(true) {
            return;
        }
        if let Ok(text) = read_text(p) {
            if let Ok(manifest) = serde_json::from_str::<Value>(&text) {
                if model::get_string(&manifest, "name") == name
                    && model::get_string(&manifest, "type") == "verifier"
                    && model::truthy(manifest.get("executes"))
                {
                    found = true;
                }
            }
        }
    });
    found
}

/// Resolve the atom file a `verify` hook was pointed at (path, staged or
/// memory-relative reference, or bare id). Never escapes the vault.
pub(crate) fn resolve_verify_target(root: &Path, target: &str) -> Option<PathBuf> {
    let canon_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let t = target.trim();
    if t.is_empty() {
        return None;
    }
    let direct = root.join(t);
    if direct.is_file() {
        let canon = direct.canonicalize().ok()?;
        if canon.starts_with(&canon_root) {
            return Some(canon);
        }
    }
    let stem = t.trim_end_matches(".md");
    let mut hit: Option<PathBuf> = None;
    for sub in ["staging", "memory"] {
        let dir = root.join(sub);
        if !dir.is_dir() {
            continue;
        }
        model::walk_all(&dir, &mut |p| {
            if hit.is_some() {
                return;
            }
            if !p.extension().map(|e| e == "md").unwrap_or(false) {
                return;
            }
            let fstem = p
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            let rel = p
                .strip_prefix(root)
                .unwrap_or(p)
                .to_string_lossy()
                .replace('\\', "/");
            if fstem == stem || rel == stem || rel == format!("staging/{}.md", stem) {
                hit = p.canonicalize().ok();
            }
        });
    }
    hit.filter(|p| p.starts_with(&canon_root))
}

/// `sb hook <plugin> <hook> [args...]` — run a declared hook executable under
/// its declared permissions. Returns (stdout+stderr, exit_code).
/// For `type: verifier` plugins, a successful `verify` run with an atom
/// reference as its first argument records a verification receipt bound to the
/// atom's normalized content hash (`verify_receipts` in `.sb/state.db`).
pub fn cmd_hook(
    root: &Path,
    plugin_name: &str,
    hook: &str,
    extra: &[String],
) -> Result<(String, i32), String> {
    if hook.is_empty() || hook.contains('/') || hook.contains('\\') || hook == "." || hook == ".." {
        return Err(format!("invalid hook name '{}'", hook));
    }
    let mut found: Option<(PathBuf, Value)> = None;
    let plugins = root.join("plugins");
    if plugins.is_dir() {
        let mut manifests: Vec<PathBuf> = Vec::new();
        model::walk_all(&plugins, &mut |p| {
            if p.file_name().map(|n| n == "plugin.json").unwrap_or(false) {
                manifests.push(p.to_path_buf());
            }
        });
        manifests.sort();
        for path in manifests {
            if let Ok(text) = read_text(&path) {
                if let Ok(manifest) = serde_json::from_str::<Value>(&text) {
                    if model::get_string(&manifest, "name") == plugin_name {
                        found = Some((
                            path.parent().unwrap_or(Path::new(".")).to_path_buf(),
                            manifest,
                        ));
                        break;
                    }
                }
            }
        }
    }
    let Some((plugin_dir, manifest)) = found else {
        return Err(format!("no plugin named '{}' under plugins/", plugin_name));
    };
    let declared: Vec<String> = manifest
        .get("hooks")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(model::json_str).collect())
        .unwrap_or_default();
    if !declared.iter().any(|h| h == hook) {
        return Err(format!(
            "hook '{}' is not declared by '{}' (declared: {:?})",
            hook, plugin_name, declared
        ));
    }
    if !model::truthy(manifest.get("executes")) {
        return Err(format!(
            "'{}' does not declare executes: true — it may not run",
            plugin_name
        ));
    }
    let executable = plugin_dir.join("scripts").join(hook);
    let rel = executable
        .strip_prefix(root)
        .unwrap_or(&executable)
        .to_string_lossy()
        .to_string();
    if !executable.is_file() {
        return Err(format!("no executable at {} — nothing to run", rel));
    }
    let canon_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let canon_scripts = plugin_dir
        .join("scripts")
        .canonicalize()
        .map_err(|_| format!("no executable at {} — nothing to run", rel))?;
    let canon_exec = executable
        .canonicalize()
        .map_err(|_| format!("no executable at {} — nothing to run", rel))?;
    if !canon_exec.starts_with(&canon_scripts) || !canon_exec.starts_with(&canon_root) {
        return Err(format!(
            "hook executable '{}' escapes the plugin scripts directory",
            rel
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&canon_exec)
            .map_err(|e| format!("cannot inspect '{}': {}", rel, e))?
            .permissions()
            .mode();
        if mode & 0o111 == 0 {
            return Err(format!(
                "hook '{}' at {} is not executable (missing +x)",
                hook, rel
            ));
        }
    }
    let core_range = model::get_string(&manifest, "core");
    if !core_range.is_empty() {
        match check_core_compat(&core_range) {
            CoreCompat::Ok => {}
            CoreCompat::Warn(msg) => eprintln!("WARN {}: {}", plugin_name, msg),
            CoreCompat::Error(msg) => {
                return Err(format!(
                    "'{}' incompatible with runtime: {}",
                    plugin_name, msg
                ));
            }
        }
    }
    let cfg = config::load(root);
    let guard = Sandbox::from_manifest(&manifest, root);
    let mut argv = vec![canon_exec.to_string_lossy().to_string()];
    argv.extend(extra.iter().cloned());
    // Hash the verify target BEFORE the verifier runs: a receipt must be bound
    // to the content the verifier actually saw. A hook with write access to
    // staging/ must not be able to amend the atom mid-verification and still
    // mint a receipt for the amended content.
    let receipt_target = if hook == "verify" && model::get_string(&manifest, "type") == "verifier" {
        extra.first().and_then(|t| resolve_verify_target(root, t))
    } else {
        None
    };
    let receipt_hash = receipt_target
        .as_ref()
        .and_then(|path| read_text(path).ok())
        .map(|text| crate::util::content_hash(&text));
    let output = guard
        .spawn(&argv, cfg.hook_timeout_secs)
        .map_err(|e: SandboxViolation| e.0)?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let code = output.status.code().unwrap_or(1);
    if hook == "verify" && code == 0 && model::get_string(&manifest, "type") == "verifier" {
        if let (Some(path), Some(pre_hash)) = (receipt_target.as_ref(), receipt_hash) {
            // Fail closed: no receipt when the target changed (or became
            // unreadable) during the run — the verifier exit code cannot
            // be trusted for content it may not have seen.
            let post_hash = read_text(path).map(|t| crate::util::content_hash(&t));
            match post_hash {
                Ok(h) if h == pre_hash => {
                    let target = extra.first().cloned().unwrap_or_default();
                    let out_hash =
                        crate::util::sha256_hex(format!("{}{}", stdout, stderr).as_bytes());
                    let state = crate::store::open_state(root);
                    let _ = state.execute(
                        "INSERT INTO verify_receipts(ts, subject, content_hash, verifier, \
                         exit_code, output_sha256) VALUES (?1,?2,?3,?4,?5,?6)",
                        rusqlite::params![
                            crate::util::today_iso(),
                            target,
                            pre_hash,
                            plugin_name,
                            code,
                            out_hash
                        ],
                    );
                }
                Ok(_) => {
                    return Err(
                        "refused: verify target changed while the verifier ran — no receipt \
                         recorded (hash is taken before the hook starts and re-checked after \
                         it exits)"
                            .into(),
                    );
                }
                Err(e) => {
                    return Err(format!(
                        "refused: verify target unreadable after verification ({}) — no \
                         receipt recorded",
                        e
                    ));
                }
            }
        }
        // Target did not resolve (or did not exist) before the run — there
        // is no content the verifier could have checked, so no receipt.
    }
    Ok((format!("{}{}", stdout, stderr), code))
}
