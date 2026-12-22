//! `sb gen-docs` — generate ENVELOPE.md tables from the machine contracts.
//! `--check` fails when a table no longer matches
//! the schema (gates over prompts, applied to our own docs).

use serde_json::Value;
use std::path::Path;

const FIELD_BEGIN: &str = "<!-- BEGIN GENERATED:fields -->";
const FIELD_END: &str = "<!-- END GENERATED:fields -->";
const TYPE_BEGIN: &str = "<!-- BEGIN GENERATED:types -->";
const TYPE_END: &str = "<!-- END GENERATED:types -->";

fn table(header: &[&str], rows: Vec<Vec<String>>) -> String {
    let mut lines = Vec::new();
    lines.push(format!("| {} |", header.join(" | ")));
    lines.push(format!(
        "|{}|",
        header
            .iter()
            .map(|_| "---".to_string())
            .collect::<Vec<_>>()
            .join("|")
    ));
    for row in rows {
        let cells: Vec<String> = row
            .into_iter()
            .map(|cell| cell.replace('|', "\\|"))
            .collect();
        lines.push(format!("| {} |", cells.join(" | ")));
    }
    lines.join("\n")
}

fn fields_table(schema_path: &Path) -> String {
    let schema: Value =
        serde_json::from_str(&std::fs::read_to_string(schema_path).unwrap_or_default())
            .unwrap_or(Value::Null);
    let mut rows = Vec::new();
    if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
        for (key, prop) in properties {
            let meta = prop.get("x-sb").cloned().unwrap_or(Value::Null);
            rows.push(vec![
                key.clone(),
                sb(meta.get("meaning")),
                meta.get("default")
                    .map(|v| sb(Some(v)))
                    .unwrap_or_else(|| "—".into()),
                sb(meta.get("stored")),
            ]);
        }
    }
    table(
        &["Key", "Meaning", "Default (registry)", "Stored when"],
        rows,
    )
}

fn sb(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => serde_json::to_string(other).unwrap_or_default(),
    }
}

fn types_table(registry_path: &Path) -> String {
    let data: Value =
        serde_json::from_str(&std::fs::read_to_string(registry_path).unwrap_or_default())
            .unwrap_or(Value::Null);
    let mut rows = Vec::new();
    if let Some(types) = data.get("types").and_then(Value::as_object) {
        for (name, entry) in types {
            let defaults: Vec<String> = entry
                .get("defaults")
                .and_then(Value::as_object)
                .map(|o| {
                    o.iter()
                        .map(|(k, v)| format!("{}: {}", k, sb(Some(v))))
                        .collect()
                })
                .unwrap_or_default();
            let required: Vec<String> = entry
                .get("required")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(|v| sb(Some(v))).collect())
                .unwrap_or_default();
            let status_enum: Vec<String> = entry
                .get("status_enum")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(|v| sb(Some(v))).collect())
                .unwrap_or_default();
            let kind = if entry
                .get("atom")
                .map(|v| v == &Value::Bool(false))
                .unwrap_or(false)
            {
                "projection (never indexed)".to_string()
            } else {
                "atom".to_string()
            };
            let dash = |list: Vec<String>| {
                if list.is_empty() {
                    "—".to_string()
                } else {
                    list.join(", ")
                }
            };
            rows.push(vec![
                name.clone(),
                sb(entry.get("class")),
                sb(entry.get("mutability")),
                dash(defaults),
                dash(required),
                dash(status_enum),
                kind,
            ]);
        }
    }
    table(
        &[
            "Type",
            "Class",
            "Mutability",
            "Defaults",
            "Required",
            "Status enum",
            "Kind",
        ],
        rows,
    )
}

fn replace_block(
    text: &str,
    begin: &str,
    end: &str,
    body: &str,
    label: &str,
) -> Result<String, String> {
    if !text.contains(begin) || !text.contains(end) {
        return Err(format!(
            "missing generated-block markers for {} in ENVELOPE.md",
            label
        ));
    }
    let (head, rest) = text.split_once(begin).unwrap();
    let (_, tail) = rest.split_once(end).unwrap();
    Ok(format!("{}{}\n{}\n{}{}", head, begin, body, end, tail))
}

/// Returns (output, exit_code).
pub fn cmd_gen_docs(root: &Path, check_only: bool) -> (String, i32) {
    let schema_path = root.join("schemas").join("envelope.schema.json");
    let registry_path = root.join("schemas").join("type-registry.json");
    let doc_path = root.join("docs").join("ENVELOPE.md");
    if !doc_path.exists() {
        return (format!("no docs/ENVELOPE.md under {}", root.display()), 1);
    }
    let original = std::fs::read_to_string(&doc_path).unwrap_or_default();
    let built = (|| -> Result<String, String> {
        let fields = fields_table(&schema_path);
        let updated = replace_block(&original, FIELD_BEGIN, FIELD_END, &fields, "fields")?;
        let types = types_table(&registry_path);
        replace_block(&updated, TYPE_BEGIN, TYPE_END, &types, "types")
    })();
    let updated = match built {
        Ok(u) => u,
        Err(e) => return (e, 1),
    };
    if check_only {
        if updated != original {
            let mut report = String::from("drift: ENVELOPE.md does not match schemas/\n");
            for (old, new) in original.lines().zip(updated.lines()) {
                if old != new {
                    report.push_str(&format!("  docs:   {}\n  schema: {}\n", old, new));
                    break;
                }
            }
            report.push_str("run: sb gen-docs .");
            return (report, 1);
        }
        return ("docs in sync: ENVELOPE.md tables match schemas/".into(), 0);
    }
    if updated == original {
        return ("docs in sync: ENVELOPE.md tables match schemas/".into(), 0);
    }
    std::fs::write(&doc_path, &updated).ok();
    (
        "updated: docs/ENVELOPE.md (fields + types tables regenerated)".into(),
        0,
    )
}
