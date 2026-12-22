//! `sb install` — local pack installation (PLUGIN-SPEC §8), fail-closed.
//! A pack is a folder with `pack.json` {pack, version, installs}. Everything
//! is validated before anything is copied; a type collision is a hard error.
//! The hosted registry (`@community/...`) is M3 and intentionally not here.

use crate::check::{check_core_compat, plugin_problems, CoreCompat};
use crate::model;
use crate::util::read_text;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn fail<T>(message: &str) -> Result<T, String> {
    Err(format!("install refused: {}", message))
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
        }
    }
    Ok(())
}
