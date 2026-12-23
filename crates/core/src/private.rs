//! Finds what should not be shared in a picture: e-mail addresses, phone numbers, card numbers,
//! bank accounts, network addresses, passwords and keys. The editor blurs what is found, and the
//! user checks the result before saving: text that recognition misses cannot be found.

use crate::facts::{EMAIL, PHONE};
use crate::ocr::Word;
use regex::Regex;
use serde::Serialize;
use std::ops::Range;
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SpotKind {
    Email,
    Phone,
    Card,
    Iban,
    Ip,
    /// A password, token or key.
    Secret,
}

/// Something private and the area that covers it, in pixels of the picture.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Spot {
    pub kind: SpotKind,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

static CARD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(?:\d[ -]?){12,18}\d\b").expect("valid pattern"));
static IBAN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b[a-z]{2}\d{2}(?: ?[a-z0-9]){11,30}\b").expect("valid pattern"));
static IP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(?:\d{1,3}\.){3}\d{1,3}\b").expect("valid pattern"));
/// What follows a word such as "password:" or "token =".
static LABELLED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(?:password|passwd|pwd|passcode|pin|mot de passe|mdp|passwort|contraseña|secret|token|(?:api|access|license|licence|product)?[ _-]?key|clé)\s*[:=]\s*(\S+)",
    )
    .expect("valid pattern")
});
static PLAIN_PHONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b0\d{9}\b").expect("valid pattern"));

/// Everything private in the lines of a picture, as recognition found them.
pub fn find(lines: &[Vec<Word>]) -> Vec<Spot> {
    lines.iter().flat_map(|l| in_line(l)).collect()
}

fn in_line(words: &[Word]) -> Vec<Spot> {
    // The line as text, and where each word is in it.
    let mut text = String::new();
    let mut ranges = Vec::with_capacity(words.len());
    for w in words {
        if !text.is_empty() {
            text.push(' ');
        }
        ranges.push(text.len()..text.len() + w.text.len());
        text.push_str(&w.text);
    }

    let mut taken: Vec<Range<usize>> = Vec::new();
    let mut spots = Vec::new();
    let mut add = |kind: SpotKind, range: Range<usize>, taken: &mut Vec<Range<usize>>| {
        if range.is_empty() || taken.iter().any(|t| t.start < range.end && range.start < t.end) {
            return;
        }
        let covered: Vec<&Word> =
            words.iter().zip(&ranges).filter(|(_, r)| r.start < range.end && range.start < r.end).map(|(w, _)| w).collect();
        if let Some(spot) = around(kind, &covered) {
            taken.push(range);
            spots.push(spot);
        }
    };

    for m in IBAN.find_iter(&text) {
        if is_iban(m.as_str()) {
            add(SpotKind::Iban, m.range(), &mut taken);
        }
    }
    for m in CARD.find_iter(&text) {
        if is_card(m.as_str()) {
            add(SpotKind::Card, m.range(), &mut taken);
        }
    }
    for c in LABELLED.captures_iter(&text) {
        let value = c.get(1).expect("the pattern has one group");
        add(SpotKind::Secret, value.range(), &mut taken);
    }
    for m in EMAIL.find_iter(&text) {
        add(SpotKind::Email, m.range(), &mut taken);
    }
    for m in IP.find_iter(&text) {
        if m.as_str().split('.').all(|n| n.parse::<u16>().is_ok_and(|n| n <= 255)) {
            add(SpotKind::Ip, m.range(), &mut taken);
        }
    }
    for m in PHONE.find_iter(&text).chain(PLAIN_PHONE.find_iter(&text)) {
        let digits = m.as_str().chars().filter(char::is_ascii_digit).count();
        if (9..=15).contains(&digits) {
            add(SpotKind::Phone, m.range(), &mut taken);
        }
    }
    for (w, r) in words.iter().zip(&ranges) {
        if looks_like_key(&w.text) {
            add(SpotKind::Secret, r.clone(), &mut taken);
        }
    }
    spots
}

/// The area of the words, a little larger so that no edge of a letter shows.
fn around(kind: SpotKind, words: &[&Word]) -> Option<Spot> {
    let left = words.iter().map(|w| w.x).fold(f32::MAX, f32::min);
    let top = words.iter().map(|w| w.y).fold(f32::MAX, f32::min);
    let right = words.iter().map(|w| w.x + w.w).fold(f32::MIN, f32::max);
    let bottom = words.iter().map(|w| w.y + w.h).fold(f32::MIN, f32::max);
    if words.is_empty() || right <= left || bottom <= top {
        return None;
    }
    let pad = ((bottom - top) * 0.3).max(2.0);
    Some(Spot { kind, x: left - pad, y: top - pad, w: right - left + 2.0 * pad, h: bottom - top + 2.0 * pad })
}

/// Card numbers end in a check digit (the Luhn formula), which ordinary numbers rarely pass.
fn is_card(text: &str) -> bool {
    let digits: Vec<u32> = text.chars().filter_map(|c| c.to_digit(10)).collect();
    if !(13..=19).contains(&digits.len()) || digits.iter().all(|&d| d == digits[0]) {
        return false;
    }
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &d)| if i % 2 == 1 { if d * 2 > 9 { d * 2 - 9 } else { d * 2 } } else { d })
        .sum();
    sum.is_multiple_of(10)
}

/// Bank account numbers carry two check digits (ISO 13616).
fn is_iban(text: &str) -> bool {
    let plain: String = text.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_uppercase();
    if !(15..=34).contains(&plain.len()) || !plain.chars().all(|c| c.is_ascii_alphanumeric()) {
        return false;
    }
    let moved = plain[4..].chars().chain(plain[..4].chars());
    let mut rest = 0u32;
    for c in moved {
        let value = c.to_digit(36).expect("checked above");
        for d in value.to_string().chars() {
            rest = (rest * 10 + d.to_digit(10).expect("a digit")) % 97;
        }
    }
    rest == 1
}

/// Access keys and tokens: long, without spaces, letters and digits mixed. Addresses and paths are not.
fn looks_like_key(word: &str) -> bool {
    // "TOKEN=abc…" or "key:abc…": the part after the sign.
    let w = word.rsplit(['=', ':']).next().unwrap_or(word);
    let w = w.trim_matches(|c: char| ",;\"'()[]".contains(c));
    let letters = w.chars().filter(char::is_ascii_alphabetic).count();
    let digits = w.chars().filter(char::is_ascii_digit).count();
    w.len() >= 24
        && w.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c))
        && letters >= 4
        && digits >= 4
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line whose words stand 10 pixels apart, each 10 pixels wide per letter.
    fn line(text: &str, y: f32) -> Vec<Word> {
        let mut x = 0.0;
        text.split_whitespace()
            .map(|t| {
                let w = Word { text: t.into(), x, y, w: t.len() as f32 * 10.0, h: 20.0 };
                x += w.w + 10.0;
                w
            })
            .collect()
    }

    fn kinds(text: &str) -> Vec<SpotKind> {
        find(&[line(text, 0.0)]).into_iter().map(|s| s.kind).collect()
    }

    #[test]
    fn finds_what_is_private() {
        assert_eq!(kinds("Write to anna.berg@example.com today"), [SpotKind::Email]);
        assert_eq!(kinds("Call me on 06 12 34 56 78 please"), [SpotKind::Phone]);
        assert_eq!(kinds("Tel: +33 6 12 34 56 78"), [SpotKind::Phone]);
        assert_eq!(kinds("Card 4111 1111 1111 1111 exp 04/29"), [SpotKind::Card]);
        assert_eq!(kinds("IBAN FR76 3000 6000 0112 3456 7890 189"), [SpotKind::Iban]);
        assert_eq!(kinds("Password: hunter2"), [SpotKind::Secret]);
        assert_eq!(kinds("mot de passe : Soleil2026!"), [SpotKind::Secret]);
        assert_eq!(kinds("server 192.168.1.20 is down"), [SpotKind::Ip]);
        assert_eq!(kinds("export KEY=ghp_8fK2mQ9xL4vT7wZ1cR6yB3nH5jD0sA"), [SpotKind::Secret]);
        assert_eq!(kinds("Authorization Bearer sk_live_51Hc8PqL2xT9vW3mN7kR"), [SpotKind::Secret]);
        assert_eq!(kinds("License key: ABCD-1234-EFGH-5678"), [SpotKind::Secret]);
    }

    #[test]
    fn leaves_ordinary_text_alone() {
        for text in [
            "Meeting on 2026-12-18 at 14:30",
            "Total paid 103.40 EUR",
            "Reference number receipt-1019",
            "Card 4111 1111 1111 1112", // wrong check digit
            "Version 1.2.300.4 released",
            "Visit github.com/yazidha09/ScreenVault",
            "Order 1234567",
        ] {
            assert!(kinds(text).is_empty(), "{text}: {:?}", kinds(text));
        }
    }

    #[test]
    fn covers_exactly_the_words() {
        let spots = find(&[line("Mail anna@example.com now", 50.0)]);
        assert_eq!(spots.len(), 1);
        let s = &spots[0];
        // "Mail" is 40 wide plus a 10 gap: the address starts at 50 and is 160 wide.
        assert!(s.x < 50.0 && s.x > 40.0, "{s:?}");
        assert!(s.x + s.w > 210.0 && s.x + s.w < 220.0, "{s:?}");
        assert!(s.y < 50.0 && s.y + s.h > 70.0);
        // A password covers its value, not the label.
        let spots = find(&[line("Password: hunter2", 0.0)]);
        assert!(spots[0].x > 90.0, "{:?}", spots[0]);
    }
}
