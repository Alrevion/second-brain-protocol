//! Frontmatter parser for the SB envelope: a strict YAML subset; the
//! write-back gate must fail loudly instead of silently dropping a field.

use regex::Regex;
use serde_json::{Map, Value};
use std::sync::OnceLock;

#[derive(Debug)]
pub struct ParseError(pub String);

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

fn key_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^([A-Za-z0-9_][A-Za-z0-9_.-]*):(?:\s+(.*))?$").unwrap())
}
fn int_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^-?\d+$").unwrap())
}
fn float_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^-?\d+\.\d+$").unwrap())
}

fn strip_comment(line: &str) -> String {
    let mut out = String::new();
    let mut quote: Option<char> = None;
    let chars: Vec<char> = line.chars().collect();
    for (i, ch) in chars.iter().enumerate() {
        if let Some(q) = quote {
            out.push(*ch);
            if *ch == q {
                quote = None;
            }
            continue;
        }
        if *ch == '\'' || *ch == '"' {
            quote = Some(*ch);
            out.push(*ch);
            continue;
        }
        if *ch == '#' && (i == 0 || chars[i - 1] == ' ' || chars[i - 1] == '\t') {
            break;
        }
        out.push(*ch);
    }
    out.trim_end().to_string()
}

/// Split on top-level commas, respecting quotes and brackets.
fn split_top(text: &str) -> Result<Vec<String>, ParseError> {
    let mut parts: Vec<String> = Vec::new();
    let mut buf = String::new();
    let mut depth: i32 = 0;
    let mut quote: Option<char> = None;
    for ch in text.chars() {
        if let Some(q) = quote {
            buf.push(ch);
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => {
                quote = Some(ch);
                buf.push(ch);
            }
            '[' | '{' => {
                depth += 1;
                buf.push(ch);
            }
            ']' | '}' => {
                depth -= 1;
                buf.push(ch);
            }
            ',' if depth == 0 => {
                parts.push(buf.trim().to_string());
                buf.clear();
            }
            _ => buf.push(ch),
        }
    }
    if depth != 0 || quote.is_some() {
        return Err(ParseError("unbalanced brackets or quotes".into()));
    }
    parts.push(buf.trim().to_string());
    Ok(parts.into_iter().filter(|p| !p.is_empty()).collect())
}

fn scalar(s: &str) -> Value {
    let s = s.trim();
    if s.is_empty() {
        return Value::Null;
    }
    let bytes: Vec<char> = s.chars().collect();
    if bytes.len() >= 2
        && bytes[0] == bytes[bytes.len() - 1]
        && (bytes[0] == '\'' || bytes[0] == '"')
    {
        return Value::String(bytes[1..bytes.len() - 1].iter().collect());
    }
    let low = s.to_ascii_lowercase();
    if low == "null" || low == "~" {
        return Value::Null;
    }
    if low == "true" {
        return Value::Bool(true);
    }
    if low == "false" {
        return Value::Bool(false);
    }
    if int_re().is_match(s) {
        return s
            .parse::<i64>()
            .ok()
            .map(|n| Value::Number(n.into()))
            .unwrap_or(Value::String(s.into()));
    }
    if float_re().is_match(s) {
        if let Ok(f) = s.parse::<f64>() {
            return serde_json::Number::from_f64(f)
                .map(Value::Number)
                .unwrap_or(Value::Null);
        }
    }
    Value::String(s.into())
}

fn value(text: &str) -> Result<Value, ParseError> {
    let s = text.trim();
    if s.starts_with('[') && s.ends_with(']') {
        let mut list = Vec::new();
        for part in split_top(&s[1..s.len() - 1])? {
            list.push(value(&part)?);
        }
        return Ok(Value::Array(list));
    }
    if s.starts_with('{') && s.ends_with('}') {
        let mut map = Map::new();
        for part in split_top(&s[1..s.len() - 1])? {
            let (key, val) = match part.split_once(':') {
                Some(kv) => kv,
                None => {
                    return Err(ParseError(format!(
                        "inline map entry without ':' — {:?}",
                        part
                    )))
                }
            };
            let key = key
                .trim()
                .trim_matches(|c| c == '\'' || c == '"')
                .to_string();
            map.insert(key, value(val)?);
        }
        return Ok(Value::Object(map));
    }
    if s.starts_with(['[', '{']) || s.ends_with([']', '}']) {
        return Err(ParseError(format!("unbalanced inline value — {:?}", s)));
    }
    Ok(scalar(s))
}

fn starts_quote(item: &str) -> bool {
    item.starts_with('\'') || item.starts_with('"')
}

/// Return (meta, body). Raises ParseError on malformed frontmatter.
pub fn parse(text: &str) -> Result<(Value, String), ParseError> {
    let lines: Vec<&str> = text.lines().collect();
    if lines.is_empty() || lines[0].trim() != "---" {
        return Ok((Value::Object(Map::new()), text.to_string()));
    }
    let mut end: Option<usize> = None;
    for (i, line) in lines.iter().enumerate().skip(1) {
        if line.trim() == "---" {
            end = Some(i);
            break;
        }
    }
    let end =
        end.ok_or_else(|| ParseError("frontmatter opened with '---' but never closed".into()))?;
    let mut meta = Map::new();
    let mut last: Option<String> = None;
    for (idx, raw) in lines.iter().enumerate().take(end).skip(1) {
        let lineno = idx + 1;
        let line = strip_comment(raw);
        if line.trim().is_empty() {
            continue;
        }
        let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
        let stripped = line.trim().to_string();
        if indent > 0 {
            let parent = match &last {
                Some(k) => k.clone(),
                None => {
                    return Err(ParseError(format!(
                        "line {}: indented content without a parent key",
                        lineno
                    )))
                }
            };
            if stripped.starts_with("- ") {
                let item = stripped.strip_prefix("- ").unwrap().trim().to_string();
                let entry = meta.entry(parent.clone()).or_insert(Value::Null);
                if entry.is_null() {
                    *entry = Value::Array(Vec::new());
                }
                let arr = match entry.as_array_mut() {
                    Some(a) => a,
                    None => {
                        return Err(ParseError(format!(
                            "line {}: list item under non-list key {:?}",
                            lineno, parent
                        )))
                    }
                };
                if item.starts_with('{') || item.starts_with('[') {
                    arr.push(value(&item)?);
                } else if item.contains(':') && !starts_quote(&item) {
                    return Err(ParseError(format!(
                        "line {}: multi-line list maps are not supported; write {{k: v}} inline",
                        lineno
                    )));
                } else {
                    arr.push(value(&item)?);
                }
            } else if stripped.contains(':') {
                let (key, val) = stripped.split_once(':').unwrap();
                let entry = meta.entry(parent.clone()).or_insert(Value::Null);
                if entry.is_null() {
                    *entry = Value::Object(Map::new());
                }
                let obj = match entry.as_object_mut() {
                    Some(o) => o,
                    None => {
                        return Err(ParseError(format!(
                            "line {}: map entry under non-map key {:?}",
                            lineno, parent
                        )))
                    }
                };
                obj.insert(
                    key.trim().to_string(),
                    if val.trim().is_empty() {
                        Value::Null
                    } else {
                        value(val)?
                    },
                );
            } else {
                return Err(ParseError(format!(
                    "line {}: cannot parse {:?}",
                    lineno, stripped
                )));
            }
            continue;
        }
        let caps = key_re().captures(&stripped).ok_or_else(|| {
            ParseError(format!(
                "line {}: not a 'key: value' line — {:?}",
                lineno, stripped
            ))
        })?;
        let key = caps.get(1).unwrap().as_str().to_string();
        let val = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        last = Some(key.clone());
        meta.insert(
            key,
            if val.trim().is_empty() {
                Value::Null
            } else {
                value(val)?
            },
        );
    }
    let body = lines[end + 1..].join("\n");
    Ok((Value::Object(meta), body))
}

/// Normalize a scalar-or-list field to a list (empty when absent).
pub fn as_list(v: Option<&Value>) -> Vec<String> {
    match v {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items.iter().map(yaml_str).collect(),
        Some(Value::String(s)) if s.is_empty() => Vec::new(),
        Some(other) => vec![yaml_str(other)],
    }
}

/// JSON value rendering for message parity.
pub fn yaml_str(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(yaml_str).collect();
            format!("[{}]", parts.join(", "))
        }
        Value::Object(map) => {
            let parts: Vec<String> = map
                .iter()
                .map(|(k, val)| format!("{}: {}", k, yaml_str(val)))
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
    }
}
