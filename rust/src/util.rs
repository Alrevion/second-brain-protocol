//! Small shared helpers: civil-calendar dates, slugs, hashing, text IO.

use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Days from 1970-01-01 for a civil date (Howard Hinnant's algorithm).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Inverse of `days_from_civil` — civil (y, m, d) from epoch days.
pub fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn parse_date(s: &str) -> Option<i64> {
    let parts: Vec<&str> = s.split('-').collect();
    if parts.len() != 3 {
        return None;
    }
    let (y, m, d) = (
        parts[0].parse::<i64>().ok()?,
        parts[1].parse::<i64>().ok()?,
        parts[2].parse::<i64>().ok()?,
    );
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(days_from_civil(y, m, d))
}

pub fn civil_iso(days: i64) -> String {
    let (y, m, d) = civil_from_days(days);
    format!("{:04}-{:02}-{:02}", y, m, d)
}

pub fn add_days_iso(iso: &str, n: i64) -> Option<String> {
    parse_date(iso).map(|days| civil_iso(days + n))
}

/// Today's date (UTC) as YYYY-MM-DD.
pub fn today_iso() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    civil_iso(secs.div_euclid(86400))
}

/// Days between an ISO date and today (positive = in the past).
pub fn age_days(iso: &str) -> Option<i64> {
    parse_date(iso).map(|days| parse_date(&today_iso()).unwrap() - days)
}

pub fn epoch_days(secs: i64) -> String {
    civil_iso(secs.div_euclid(86400))
}

pub fn slug(text: &str, fallback: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = true;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    let cut: String = out.trim_matches('-').chars().take(40).collect();
    let cut = cut.trim_matches('-').to_string();
    if !cut.is_empty() {
        return cut;
    }
    let digest = format!("{:x}", Sha256::digest(text.as_bytes()));
    let short: String = digest.chars().take(8).collect();
    if short.is_empty() {
        fallback.to_string()
    } else {
        short
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    Ok(sha256_hex(&fs::read(path)?))
}

/// Normalized text hash used to bind verification receipts to atom content.
pub fn content_hash(text: &str) -> String {
    let norm = text.replace("\r\n", "\n");
    sha256_hex(norm.trim_end().as_bytes())
}

/// Read a file as text, replacing invalid UTF-8 (like errors="replace").
pub fn read_text(path: &Path) -> std::io::Result<String> {
    let bytes = fs::read(path)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// True when the string contains a date of shape YYYY-MM-DD.
pub fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[0..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'-'
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[7] == b'-'
        && b[8..10].iter().all(u8::is_ascii_digit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_roundtrip() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(
            days_from_civil(2026, 12, 21),
            parse_date("2026-12-21").unwrap()
        );
        assert_eq!(add_days_iso("2026-12-01", 30).unwrap(), "2026-12-31");
        assert_eq!(add_days_iso("2026-12-20", 30).unwrap(), "2027-01-19");
        assert_eq!(add_days_iso("2024-02-28", 1).unwrap(), "2024-02-29");
    }

    #[test]
    fn slug_behaves() {
        assert_eq!(
            slug("Hello, World! This is SB", "x"),
            "hello-world-this-is-sb"
        );
        assert!(!slug("---", "fb").is_empty());
    }
}
