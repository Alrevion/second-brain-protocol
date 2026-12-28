//! `sb distill` — trajectory → staged protocol draft (M2 distiller presets).
//! Never a verdict: the draft is `verdict: unresolved`, `status: open`,
//! `producer: <preset>` — and producer atoms can never be verified.
//! Fail-open: an unreadable preset falls back to the core preset with a warning.

use crate::frontmatter::parse;
use crate::model;
use crate::store::open_state;
use crate::util::{add_days_iso, read_text, slug, today_iso};
use regex::Regex;
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::OnceLock;

const DRAFT_DOMAIN: &str = "inbox";
const MAX_EXTRACTED_ITEMS: usize = 12;

fn wiki_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\[\[([^\]|]+)(?:\|[^\]]*)?\]\]").unwrap())
}

fn url_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"https?://[^\s)\]>,"'`]+"#).unwrap())
}

fn raw_path_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"raw/[A-Za-z0-9._/\-]+").unwrap())
}

struct Preset {
    name: String,
    domain: Option<String>,
    default_depth: Option<String>,
}

struct Extracted {
    hypotheses: Vec<String>,
    steps: Vec<String>,
    evidence: Vec<String>,
    failures: Vec<String>,
    verdict_signals: Vec<String>,
    delta: Vec<String>,
    refs: Vec<String>,
}

fn heading_kind(line: &str) -> Option<&'static str> {
    let rest = line.trim_start_matches('#').trim().to_ascii_lowercase();
    let stripped = rest
        .trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ' ')
        .trim();
    let kinds: [(&str, &str); 12] = [
        ("hypothes", "hypotheses"),
        ("falsif", "hypotheses"),
        ("predict", "hypotheses"),
        ("method", "steps"),
        ("step", "steps"),
        ("procedure", "steps"),
        ("evidence", "evidence"),
        ("result", "evidence"),
        ("output", "evidence"),
        ("verdict", "verdict"),
        ("conclusion", "verdict"),
        ("delta", "delta"),
    ];
    for (needle, kind) in kinds {
        if stripped.starts_with(needle) {
            return Some(kind);
        }
    }
    if stripped.starts_with("change") || stripped.starts_with("supersed") {
        return Some("delta");
    }
    None
}

fn is_hypothesis_line(low: &str) -> bool {
    low.contains("hypothes")
        || low.contains("falsif")
        || low.contains("predict")
        || low.starts_with("h0:")
        || low.starts_with("h1:")
        || low.contains("we expect")
        || low.contains("гипотез")
}

fn is_verdict_signal(low: &str) -> bool {
    low.contains("works")
        || low.contains("fails")
        || low.contains("partial")
        || low.contains("confirmed")
        || low.contains("refuted")
        || low.contains("verdict")
}

fn is_delta_line(low: &str) -> bool {
    low.contains("supersed")
        || low.contains("spawns")
        || low.contains("delta")
        || low.contains("replaces")
        || low.contains("this changes")
}

fn is_failure_line(line: &str) -> bool {
    let low = line.to_lowercase();
    [
        "error",
        "fail",
        "timeout",
        "timed out",
        "denied",
        "refused",
        "blocked",
        "panic",
        "403",
        "404",
        "500",
        "502",
        "503",
        "ошибк",
        "упал",
        "отказ",
        "не сработ",
    ]
    .iter()
    .any(|kw| low.contains(kw))
}

fn is_numbered_step(line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    i > 0 && i + 1 < bytes.len() && (bytes[i] == b'.' || bytes[i] == b')') && bytes[i + 1] == b' '
}

fn extract_trajectory(text: &str, seed_refs: &[String]) -> Extracted {
    let mut hypotheses: Vec<String> = Vec::new();
    let mut steps: Vec<String> = Vec::new();
    let mut evidence: Vec<String> = Vec::new();
    let mut failures: Vec<String> = Vec::new();
    let mut verdict_signals: Vec<String> = Vec::new();
    let mut delta: Vec<String> = Vec::new();
    let mut ref_set: BTreeSet<String> = seed_refs.iter().cloned().collect();

    for cap in wiki_re().captures_iter(text) {
        ref_set.insert(cap[1].trim().to_string());
    }
    for m in raw_path_re().find_iter(text) {
        ref_set.insert(
            m.as_str()
                .trim_end_matches(['.', ',', ';', ')'])
                .to_string(),
        );
    }
    for m in url_re().find_iter(text) {
        ref_set.insert(
            m.as_str()
                .trim_end_matches(['.', ',', ';', ')'])
                .to_string(),
        );
    }

    let mut seen_steps: BTreeSet<String> = BTreeSet::new();
    let mut seen_ev: BTreeSet<String> = BTreeSet::new();
    let mut seen_fail: BTreeSet<String> = BTreeSet::new();
    let mut seen_hyp: BTreeSet<String> = BTreeSet::new();
    let mut seen_ver: BTreeSet<String> = BTreeSet::new();
    let mut seen_delta: BTreeSet<String> = BTreeSet::new();
    let mut section: Option<&'static str> = None;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line == "---" || line.starts_with("```") {
            continue;
        }
        if line.starts_with("## ") || line.starts_with("# ") {
            // Track which structural section the trajectory is in so items land
            // in the right protocol section instead of a flat bullet list.
            section = heading_kind(line);
            continue;
        }
        let clean = line
            .trim_start_matches("- ")
            .trim_start_matches("* ")
            .trim();
        if clean.is_empty() {
            continue;
        }
        let low = clean.to_ascii_lowercase();

        // Hypothesis / falsification pairs get their own section.
        if is_hypothesis_line(&low) || section == Some("hypotheses") {
            if hypotheses.len() < MAX_EXTRACTED_ITEMS && seen_hyp.insert(clean.to_string()) {
                hypotheses.push(clean.to_string());
            }
            continue;
        }
        // Delta statements (what this supersedes / spawns / changes).
        if section == Some("delta") || is_delta_line(&low) {
            if delta.len() < MAX_EXTRACTED_ITEMS && seen_delta.insert(clean.to_string()) {
                delta.push(clean.to_string());
            }
            continue;
        }
        // Failures before generic steps so cause→effect failures are kept.
        if is_failure_line(clean) && failures.len() < MAX_EXTRACTED_ITEMS {
            if seen_fail.insert(clean.to_string()) {
                failures.push(clean.to_string());
            }
            continue;
        }
        if is_verdict_signal(&low) && section == Some("verdict") {
            if verdict_signals.len() < MAX_EXTRACTED_ITEMS && seen_ver.insert(clean.to_string()) {
                verdict_signals.push(clean.to_string());
            }
            continue;
        }
        if (section == Some("steps")
            || line.starts_with("- ")
            || line.starts_with("* ")
            || is_numbered_step(line))
            && steps.len() < MAX_EXTRACTED_ITEMS
        {
            if seen_steps.insert(line.to_string()) {
                steps.push(line.to_string());
            }
            continue;
        }
        let has_signal = line.contains("http://")
            || line.contains("https://")
            || line.contains("raw/")
            || line.contains("[[")
            || line.contains("->")
            || line.contains('→')
            || line.chars().any(|c| c.is_ascii_digit());
        if (has_signal || section == Some("evidence") || section == Some("verdict"))
            && evidence.len() < MAX_EXTRACTED_ITEMS
            && seen_ev.insert(clean.to_string())
        {
            evidence.push(clean.to_string());
        }
    }

    // Numeric measurement summary strengthens the evidence section.
    let numbers = evidence
        .iter()
        .filter(|e| e.chars().any(|c| c.is_ascii_digit()))
        .count();
    if numbers > 0 {
        evidence.push(format!(
            "signals: {} line(s) with numeric measurements; {} failure signal(s); {} verdict signal(s)",
            numbers,
            failures.len(),
            verdict_signals.len()
        ));
    }

    Extracted {
        hypotheses,
        steps,
        evidence,
        failures,
        verdict_signals,
        delta,
        refs: ref_set.into_iter().collect(),
    }
}

fn format_bullets(items: &[String], fallback: &str) -> String {
    if items.is_empty() {
        return fallback.to_string();
    }
    items
        .iter()
        .map(|item| {
            if item.starts_with("- ") || item.starts_with("* ") || is_numbered_step(item) {
                item.clone()
            } else {
                format!("- {}", item)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn presets(root: &Path) -> Vec<Preset> {
    let mut out = Vec::new();
    let base = root.join("plugins").join("distillers");
    if !base.is_dir() {
        return out;
    }
    let mut dirs: Vec<_> = std::fs::read_dir(&base)
        .map(|rd| rd.filter_map(Result::ok).map(|e| e.path()).collect())
        .unwrap_or_default();
    dirs.sort();
    for dir in dirs {
        let card = dir.join("card.md");
        if !card.is_file() {
            continue;
        }
        let Ok(text) = read_text(&card) else { continue };
        match parse(&text) {
            Ok((meta, _body)) => {
                let name = model::get_string(&meta, "name");
                let name = if name.is_empty() {
                    dir.file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default()
                } else {
                    name
                };
                let domain = model::get_str(&meta, "domain").map(String::from);
                let default_depth = model::get_str(&meta, "default_depth")
                    .or_else(|| model::get_str(&meta, "depth"))
                    .map(String::from);
                out.push(Preset {
                    name,
                    domain,
                    default_depth,
                });
            }
            Err(e) => eprintln!(
                "WARN plugins/distillers/{}: unreadable preset ({}) — skipped",
                dir.file_name()
                    .map(|n| n.to_string_lossy())
                    .unwrap_or_default(),
                e.0
            ),
        }
    }
    out
}

fn trajectory_from_run(
    state: &rusqlite::Connection,
    run_id: Option<i64>,
) -> Result<(i64, String, String, String, String), String> {
    let mut stmt = state
        .prepare("SELECT id, ts, depth, question, refs FROM runs ORDER BY id")
        .map_err(|e| e.to_string())?;
    let rows: Vec<(i64, String, String, String, String)> = stmt
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .collect();
    if rows.is_empty() {
        return Err("no run-log entries — file one with `sb run` first".into());
    }
    match run_id {
        None => Ok(rows[rows.len() - 1].clone()),
        Some(id) => rows
            .into_iter()
            .find(|row| row.0 == id)
            .ok_or_else(|| format!("no run '{}' in the run-log", id)),
    }
}

fn refs_from(raw: &str) -> Vec<String> {
    raw.split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub fn cmd_distill(
    root: &Path,
    run_id: Option<i64>,
    trajectory_file: Option<&str>,
    plugin: Option<&str>,
    domain: Option<&str>,
    refs_raw: &str,
    depth: &str,
    ask_id: Option<i64>,
) -> Result<String, String> {
    // Stage gate: explicit --ask binds to that session; without one, bind to
    // the newest still-open loop so omitting --ask cannot bypass the gate.
    // Abandoned loops are closed — they never gate distilling.
    let bound_ask = match ask_id {
        Some(aid) => Some(aid),
        None => {
            let state = open_state(root);
            state
                .query_row(
                    "SELECT id FROM ask_sessions WHERE stage NOT IN ('done','abandoned') \
                     ORDER BY id DESC LIMIT 1",
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .ok()
        }
    };
    if let Some(aid) = bound_ask {
        let stage = crate::facade::loop_stage(root, aid)?;
        if !matches!(
            stage.as_str(),
            "distill" | "write-back" | "done" | "abandoned"
        ) {
            return Err(format!(
                "refused: ask-{} is at stage '{}' — complete REGULATOR → GATHER → VERIFY \
                 (`sb run --ask {} --stage ...`), or abandon the loop you will not finish \
                 (`sb run --ask {} --stage abandon`) before distilling",
                aid, stage, aid, aid
            ));
        }
    }
    let state = open_state(root);
    let (question, refs, source, run_depth, trajectory_text);
    if let Some(file) = trajectory_file {
        let path = if Path::new(file).is_absolute() {
            std::path::PathBuf::from(file)
        } else {
            root.join(file)
        };
        if !path.is_file() {
            return Err(format!("no such trajectory file: {}", file));
        }
        let text = read_text(&path).map_err(|e| e.to_string())?;
        question = text
            .lines()
            .find(|ln| ln.starts_with("# "))
            .map(|ln| ln.trim_start_matches("# ").trim().to_string())
            .unwrap_or_else(|| {
                path.file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default()
            });
        refs = refs_from(refs_raw);
        source = format!("file:{}", file);
        run_depth = depth.to_string();
        trajectory_text = text;
    } else {
        let (rid, _ts, depth_from_run, question_from_run, refs_field) =
            trajectory_from_run(&state, run_id)?;
        question = question_from_run;
        refs = refs_from(&refs_field);
        source = format!("run-{}", rid);
        run_depth = depth_from_run;
        trajectory_text = String::new();
    }

    let all = presets(root);
    let mut producer = "core-distiller".to_string();
    let mut draft_domain = domain.map(String::from);
    let mut final_depth = run_depth;
    if let Some(want) = plugin {
        if let Some(preset) = all.iter().find(|p| p.name == want) {
            producer = preset.name.clone();
            if draft_domain.is_none() {
                draft_domain = preset.domain.clone();
            }
            if trajectory_file.is_some() {
                if let Some(d) = &preset.default_depth {
                    if !d.is_empty() {
                        final_depth = d.clone();
                    }
                }
            }
        } else {
            eprintln!(
                "WARN distiller preset '{}' not found — falling back to the core preset \
                 (fail-open)",
                want
            );
        }
    }
    let domain_final = draft_domain.unwrap_or_else(|| DRAFT_DOMAIN.into());
    let extracted = extract_trajectory(&trajectory_text, &refs);

    let recheck = add_days_iso(&today_iso(), 30).unwrap_or_default();
    let from_line = if refs.is_empty() {
        format!("src: {}", source)
    } else {
        format!("from: [{}]", refs.join(", "))
    };
    let method_section = format_bullets(
        &extracted.steps,
        "<!-- Reconstruct what was actually done in the trajectory; every source gets provenance. -->",
    );
    let mut evidence_items = extracted.evidence.clone();
    for r in &extracted.refs {
        if !refs.contains(r) && evidence_items.len() < MAX_EXTRACTED_ITEMS {
            evidence_items.push(format!("ref: {}", r));
        }
    }
    let evidence_section = format_bullets(
        &evidence_items,
        "<!-- raw/ links; trajectory material is unverified until re-checked. -->",
    );
    let hypothesis_section = format_bullets(
        &extracted.hypotheses,
        "<!-- State the hypothesis and what would falsify it; trajectory material is unverified. -->",
    );
    let delta_section = format_bullets(
        &extracted.delta,
        "<!-- What this changes; what it supersedes; what it spawns. -->",
    );
    let mut verdict_parts: Vec<String> = Vec::new();
    if !extracted.verdict_signals.is_empty() {
        verdict_parts.push(format!(
            "Observed verdict signals (unverified draft):\n{}",
            format_bullets(&extracted.verdict_signals, "")
        ));
    }
    if !extracted.failures.is_empty() {
        verdict_parts.push(format!(
            "Observed failure signals (unverified draft):\n{}",
            format_bullets(&extracted.failures, "")
        ));
    }
    let failures_note = if verdict_parts.is_empty() {
        "<!-- works | fails | partial | unresolved | degraded + conf + what would change it -->"
            .to_string()
    } else {
        format!(
            "<!-- works | fails | partial | unresolved | degraded + conf + what would change it -->\n\n{}",
            verdict_parts.join("\n\n")
        )
    };
    let body = format!(
        "---\ntype: protocol\ndomain: {}\ndepth: {}\nstatus: open\nverdict: unresolved\n\
         conf: 0.3\nstability: volatile\nrecheck: {}\nproducer: {}\n{}\n---\n\n\
         # {}\n\n## 0. Level declaration\nDistilled from {} by preset `{}`. The verdict below \
         is a DRAFT for review — a distiller never mints `verified`; acceptance happens in \
         staging review.\n\n## 2. Hypothesis & falsification\n{}\n\n## 3. Method\n{}\n\n\
         ## 4. Evidence\n{}\n\n## 5. Verdict\n{}\n\n## 6. Delta\n{}\n",
        domain_final,
        final_depth,
        recheck,
        producer,
        from_line,
        question,
        source,
        producer,
        hypothesis_section,
        method_section,
        evidence_section,
        failures_note,
        delta_section
    );

    let base = format!(
        "dist-{}-{}-01.md",
        today_iso(),
        slug(&question, "distilled")
    );
    let mut out = root.join("staging").join(&base);
    let mut suffix = 2;
    while out.exists() {
        let stem = base.trim_end_matches(".md");
        out = root.join("staging").join(format!("{}-{}.md", stem, suffix));
        suffix += 1;
    }
    let rel = out
        .strip_prefix(root)
        .unwrap_or(&out)
        .to_string_lossy()
        .replace('\\', "/");
    let _ = crate::frontmatter::parse(&body)
        .map_err(|e| format!("generated malformed draft: {}", e.0))?;
    // Distilled drafts intentionally keep `producer:` on `type: protocol` as a
    // quarantine marker — `accept` and `index_vault` reject plugin-produced
    // `cls: verified` until a human reviews and removes `producer:`.
    std::fs::create_dir_all(root.join("staging")).ok();
    std::fs::write(&out, &body).map_err(|e| e.to_string())?;
    Ok(format!(
        "distilled: {} -> {} (staged; producer={}, verdict unresolved — never auto-verified)",
        source, rel, producer
    ))
}
