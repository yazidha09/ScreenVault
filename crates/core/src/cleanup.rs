//! Suggestions of screenshots that may no longer be needed. Only suggestions: nothing is removed unless the
//! user looks at them and says so. Favorites and screenshots in a collection are never suggested, except
//! entries whose file is gone, which have nothing left to lose.

use crate::db::Db;
use crate::error::Result;
use regex::Regex;
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

const DAY: i64 = 86_400_000;
/// One-time codes are worth nothing after this.
const CODES_AFTER: i64 = 2 * DAY;
const OLD_AFTER: i64 = 365 * DAY;
/// Recordings at least this large.
const LARGE: i64 = 50 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    /// The same file twice: all but the first kept.
    Copies,
    /// Login and verification codes, used once long ago.
    Codes,
    /// The entry is there, the file is not.
    Missing,
    /// Recordings that take a lot of space.
    Large,
    /// More than a year old and never organized.
    Old,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub reason: Reason,
    pub ids: Vec<i64>,
    /// What deleting them all would free.
    pub bytes: i64,
}

/// The words around a one-time code, in English and French, and the code itself.
static CODE_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(verification|security|login|log-in|sign[- ]in|confirmation|authentication|one[- ]time|otp|2fa|your code|code de (vérification|verification|confirmation|sécurité|securite)|votre code|code à usage unique)\b",
    )
    .expect("valid")
});
static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b\d{3}[ -]?\d{3}\b|\b\d{4,8}\b").expect("valid"));

pub fn looks_like_a_code(text: &str) -> bool {
    // A long text that mentions a code is more than a code.
    text.chars().count() < 600 && CODE_WORDS.is_match(text) && CODE.is_match(text)
}

struct Shot {
    id: i64,
    path: String,
    size: i64,
    format: String,
    captured: i64,
    text: Option<String>,
    sha: Vec<u8>,
    kept: bool,
}

/// The groups that have something in them, largest saving first, `now` in unix ms.
pub fn suggest(db: &Db, now: i64) -> Result<Vec<Group>> {
    let shots: Vec<Shot> = db.read(|c| {
        let mut stmt = c.prepare(
            "SELECT s.id, s.file_path, s.file_size, s.file_format, s.captured_at, s.ocr_text, s.sha256,
                    s.favorite OR s.text_edited = 1
                      OR EXISTS (SELECT 1 FROM screenshot_collections x WHERE x.screenshot_id = s.id)
                      OR EXISTS (SELECT 1 FROM screenshot_tags x WHERE x.screenshot_id = s.id)
             FROM screenshots s ORDER BY s.captured_at, s.id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Shot {
                id: r.get(0)?,
                path: r.get(1)?,
                size: r.get(2)?,
                format: r.get(3)?,
                captured: r.get(4)?,
                text: r.get(5)?,
                sha: r.get(6)?,
                kept: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })?;

    let mut groups: Vec<Group> = [Reason::Copies, Reason::Codes, Reason::Missing, Reason::Large, Reason::Old]
        .into_iter()
        .map(|reason| Group { reason, ids: Vec::new(), bytes: 0 })
        .collect();
    let mut add = |reason: Reason, s: &Shot| {
        let g = groups.iter_mut().find(|g| g.reason == reason).expect("every reason has a group");
        g.ids.push(s.id);
        g.bytes += s.size;
    };
    let mut seen: HashMap<&[u8], i64> = HashMap::new();
    for s in &shots {
        // Each is suggested once, for the first reason that applies.
        if !Path::new(&s.path).exists() {
            add(Reason::Missing, s);
            continue;
        }
        let first = *seen.entry(s.sha.as_slice()).or_insert(s.id);
        if s.kept {
            continue;
        }
        if first != s.id {
            add(Reason::Copies, s);
        } else if now - s.captured > CODES_AFTER && s.text.as_deref().is_some_and(looks_like_a_code) {
            add(Reason::Codes, s);
        } else if (s.format == "mp4" || s.format == "gif") && s.size >= LARGE {
            add(Reason::Large, s);
        } else if now - s.captured > OLD_AFTER {
            add(Reason::Old, s);
        }
    }
    groups.retain(|g| !g.ids.is_empty());
    groups.sort_by_key(|g| -g.bytes);
    Ok(groups)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_recognised_in_both_languages() {
        assert!(looks_like_a_code("Your verification code is 482 913"));
        assert!(looks_like_a_code("G-552108 is your Google verification code."));
        assert!(looks_like_a_code("Votre code de vérification : 7731"));
        assert!(looks_like_a_code("Use 2FA code 123456 to sign in"));
        assert!(!looks_like_a_code("Invoice 2026-0341 Total amount due: 59.38 EUR"), "a number alone is not a code");
        assert!(!looks_like_a_code("Security settings"), "words alone are not a code");
        assert!(!looks_like_a_code(&format!("Your code is 1234. {}", "Lorem ipsum ".repeat(60))), "a long text");
    }
}
