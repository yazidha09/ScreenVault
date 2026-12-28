//! Things in a picture that can be acted on: links, addresses, phone numbers, QR codes.

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FactKind {
    Link,
    Email,
    Phone,
    /// Access data for a wireless network, from a QR code.
    Wifi,
    /// Any other content of a QR code.
    Text,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Fact {
    pub kind: FactKind,
    /// What to show and copy: the link, address, number, password or text.
    pub value: String,
    /// For wireless networks, the name of the network.
    pub label: Option<String>,
    /// Read from a QR code rather than from text.
    pub from_code: bool,
}

const MAX_FACTS: usize = 24;

/// Domain endings that are accepted without `https://`. Endings that are also common file types
/// (`.rs`, `.py`, `.sh`, `.md`) are left out: "main.rs" is not a website.
const ENDINGS: &str = "com|org|net|edu|gov|io|dev|app|ai|co|gg|tv|info|shop|store|online|site|xyz|cloud|tech|news|blog\
    |wiki|uk|fr|de|es|it|nl|be|ch|at|se|no|dk|fi|pt|ie|eu|us|ca|au|nz|in|jp|kr|br|mx|tn|dz|ma|eg|sa|ae|tr|gr|cz|ro";

static LINK: LazyLock<Regex> = LazyLock::new(|| {
    // Recognition tends to put spaces around the slashes and colon of an address.
    Regex::new(r"(?i)\bhttps?\s?:\s?/\s?/\s?[^\s<>\x22“”|]+").expect("valid pattern")
});
static BARE: LazyLock<Regex> = LazyLock::new(|| {
    let path = r"(?::\d{2,5})?(?:/[^\s<>\x22“”|]*)?";
    Regex::new(&format!(r"(?i)\b(?:[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.)+(?:{ENDINGS})\b{path}")).expect("valid pattern")
});
pub(crate) static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b[a-z0-9][a-z0-9._%+-]*\s?@\s?(?:[a-z0-9-]+\.)+[a-z]{2,24}\b").expect("valid pattern")
});
pub(crate) static PHONE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?x)
        \+\d{1,3}(?:[\s.\-]?\(?\d{1,4}\)?){2,6}        # +216 71 234 567
        | \(\d{3}\)\s?\d{3}[\s.\-]\d{4}                # (555) 123-4567
        | \b\d{3}[.\-]\d{3}[.\-]\d{4}\b                # 555-123-4567
        | \b0\d(?:[\s.]\d{2}){4}\b                     # 06 12 34 56 78",
    )
    .expect("valid pattern")
});

/// Everything of use in the text of a picture and in its QR codes, codes first, without repeats.
pub fn find(text: &str, codes: &str) -> Vec<Fact> {
    let mut facts = Vec::new();
    let mut add = |kind, value: String, label, from_code| {
        // "github.com/x" and "https://github.com/x/" are the same place.
        let key = |v: &str| v.trim_start_matches("https://").trim_end_matches('/').to_lowercase();
        let known = facts.iter().any(|f: &Fact| f.kind == kind && key(&f.value) == key(&value));
        if !known && facts.len() < MAX_FACTS {
            facts.push(Fact { kind, value, label, from_code });
        }
    };
    for code in codes.lines().map(str::trim).filter(|c| !c.is_empty()) {
        let lower = code.to_lowercase();
        if let Some((name, password)) = wifi(code) {
            add(FactKind::Wifi, password, Some(name), true);
        } else if is_web_address(code) {
            add(FactKind::Link, code.to_owned(), None, true);
        } else if let Some(rest) = lower.starts_with("mailto:").then(|| &code[7..]) {
            add(FactKind::Email, rest.split('?').next().unwrap_or(rest).to_owned(), None, true);
        } else if let Some(rest) = lower.starts_with("tel:").then(|| &code[4..]) {
            add(FactKind::Phone, rest.to_owned(), None, true);
        } else {
            add(FactKind::Text, code.to_owned(), None, true);
        }
    }

    // Longest first: an address inside a link, or a domain inside an e-mail address, is part of it.
    let mut taken: Vec<std::ops::Range<usize>> = Vec::new();
    let mut found: Vec<(usize, FactKind, String)> = Vec::new();
    for (pattern, kind) in [(&LINK, FactKind::Link), (&EMAIL, FactKind::Email), (&BARE, FactKind::Link), (&PHONE, FactKind::Phone)] {
        for m in pattern.find_iter(text) {
            if taken.iter().any(|t| t.start < m.end() && m.start() < t.end) {
                continue;
            }
            // "com.example.app.Main" is a package name, not a website.
            let package = || {
                let first = m.as_str().split('.').next().unwrap_or("");
                let more = text[m.end()..].strip_prefix('.').is_some_and(|r| r.starts_with(char::is_alphanumeric));
                more || ["com", "org", "net", "io", "dev"].contains(&first.to_lowercase().as_str())
            };
            if std::ptr::eq(pattern, &BARE) && package() {
                continue;
            }
            let value = match kind {
                FactKind::Link => clean_link(m.as_str()),
                FactKind::Email => Some(m.as_str().split_whitespace().collect()),
                _ => clean_phone(m.as_str()),
            };
            if let Some(v) = value {
                taken.push(m.range());
                found.push((m.start(), kind.clone(), v));
            }
        }
    }
    found.sort_by_key(|f| f.0);
    for (_, kind, value) in found {
        add(kind, value, None, false);
    }
    facts
}

/// Only these are ever handed to the browser: never files, scripts or other programs' links.
pub fn is_web_address(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let rest = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("http://"));
    rest.is_some_and(|r| r.len() > 3 && !r.starts_with('/')) && !url.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// `raw` as a web address, if it is one: "github.com/x." becomes "https://github.com/x".
pub fn web_link(raw: &str) -> Option<String> {
    clean_link(raw)
}

/// Where a link is in a picture, as fractions of its width and height.
#[derive(Debug, Clone, Serialize)]
pub struct Spot {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub url: String,
}

/// The links among the words read in a picture of `width` by `height`. A link the reader split in two, as
/// "https: //example.com", is found too.
pub fn link_spots(lines: &[Vec<crate::ocr::Word>], width: u32, height: u32) -> Vec<Spot> {
    let (fw, fh) = (width.max(1) as f32, height.max(1) as f32);
    let mut spots = Vec::new();
    for line in lines {
        let mut i = 0;
        while i < line.len() {
            let one = &line[i];
            // A word that looks like the start of an address, together with the next.
            let two = line.get(i + 1).filter(|_| one.text.ends_with(':') || one.text.ends_with('/'));
            let joined = two.and_then(|n| link_word(&format!("{}{}", one.text, n.text)).map(|u| (u, n)));
            let found = match joined {
                Some((url, next)) => Some((url, next.x + next.w - one.x, one.h.max(next.h), 2)),
                None => link_word(&one.text).map(|u| (u, one.w, one.h, 1)),
            };
            match found {
                Some((url, w, h, used)) => {
                    spots.push(Spot { x: one.x / fw, y: one.y / fh, w: w / fw, h: h / fh, url });
                    i += used;
                }
                None => i += 1,
            }
        }
    }
    spots
}

/// A word that is an address by the same rules as in text: with `https://`, or ending in a known domain.
fn link_word(word: &str) -> Option<String> {
    let looks = LINK.is_match(word) || BARE.find(word).is_some_and(|m| m.start() == 0);
    looks.then(|| clean_link(word)).flatten()
}

fn clean_link(raw: &str) -> Option<String> {
    let mut s: String = raw.split_whitespace().collect();
    // Punctuation that belongs to the sentence around it, and dots from a shortened address bar.
    while let Some(last) = s.chars().last() {
        let unbalanced = |open: char, close: char| last == close && s.matches(close).count() > s.matches(open).count();
        if ".,;:!?'’…*".contains(last) || unbalanced('(', ')') || unbalanced('[', ']') || unbalanced('{', '}') {
            s.pop();
        } else {
            break;
        }
    }
    let has_scheme = s.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("http"));
    let url = if has_scheme { s } else { format!("https://{s}") };
    let host = url.split("//").nth(1)?.split(['/', '?', '#']).next()?;
    (is_web_address(&url) && (host.contains('.') || host.starts_with("localhost"))).then_some(url)
}

fn clean_phone(raw: &str) -> Option<String> {
    let digits = raw.chars().filter(char::is_ascii_digit).count();
    (8..=15).contains(&digits).then(|| raw.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// `WIFI:T:WPA;S:name;P:password;;`, where a backslash protects the characters `\;,:"`.
fn wifi(code: &str) -> Option<(String, String)> {
    let body = code.get(..5).filter(|p| p.eq_ignore_ascii_case("wifi:")).map(|_| &code[5..])?;
    let (mut name, mut password) = (None, None);
    let mut field = String::new();
    let mut chars = body.chars();
    loop {
        match chars.next() {
            Some('\\') => field.extend(chars.next()),
            Some(c) if c != ';' => field.push(c),
            end => {
                match field.split_at_checked(2) {
                    Some(("S:", v)) => name = Some(v.to_owned()),
                    Some(("P:", v)) => password = Some(v.to_owned()),
                    _ => {}
                }
                field.clear();
                if end.is_none() {
                    return name.map(|n| (n, password.unwrap_or_default()));
                }
            }
        }
    }
}

/// Reads every QR code in a picture. Several on one screen are rare but cost nothing extra.
pub fn read_codes(img: &image::DynamicImage) -> Vec<String> {
    let mut found = Vec::new();
    let mut scan = |gray: image::GrayImage| {
        let mut prepared = rqrr::PreparedImage::prepare(gray);
        for grid in prepared.detect_grids() {
            if let Ok((_, text)) = grid.decode() {
                let text = text.trim().to_owned();
                if !text.is_empty() && !found.contains(&text) {
                    found.push(text);
                }
            }
        }
    };
    let (w, h) = (img.width(), img.height());
    if w < 24 || h < 24 {
        return found;
    }
    let gray = img.to_luma8();
    // Codes with light squares on a dark page are read from the negative.
    let mut negative = gray.clone();
    image::imageops::invert(&mut negative);
    scan(gray);
    scan(negative);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(text: &str) -> Vec<(FactKind, String)> {
        find(text, "").into_iter().map(|f| (f.kind, f.value)).collect()
    }

    #[test]
    fn links_are_found_where_they_are_in_the_picture() {
        let w = |text: &str, x: f32| crate::ocr::Word { text: text.into(), x, y: 50.0, w: text.len() as f32 * 8.0, h: 16.0 };
        let lines = vec![vec![w("See", 10.0), w("github.com/yazidha09.", 50.0), w("and", 230.0), w("https:", 270.0), w("//example.com/x", 320.0)]];
        let spots = link_spots(&lines, 1000, 200);
        let urls: Vec<&str> = spots.iter().map(|s| s.url.as_str()).collect();
        assert_eq!(urls, ["https://github.com/yazidha09", "https://example.com/x"]);
        assert!((spots[0].x - 0.05).abs() < 1e-6 && (spots[0].y - 0.25).abs() < 1e-6);
        assert!(spots[1].w > 0.15, "both halves: {}", spots[1].w);
        assert!(link_spots(&[vec![w("version", 0.0), w("1.2.3", 70.0), w("hello", 120.0)]], 100, 100).is_empty(), "no host, no link");
    }

    #[test]
    fn links_addresses_and_numbers_are_found() {
        use FactKind::*;
        let text = "Docs: https://example.com/a?b=1#c. See (https://en.wikipedia.org/wiki/Rust_(language)).\n\
                    github.com/tauri-apps/tauri/issues\nWrite to jane.doe+x@mail.example.org, or call +216 71 234 567";
        let expected = [
            (Link, "https://example.com/a?b=1#c"),
            (Link, "https://en.wikipedia.org/wiki/Rust_(language)"),
            (Link, "https://github.com/tauri-apps/tauri/issues"),
            (Email, "jane.doe+x@mail.example.org"),
            (Phone, "+216 71 234 567"),
        ];
        assert_eq!(values(text), expected.map(|(k, v)| (k, v.to_owned())));
    }

    #[test]
    fn misread_spacing_is_repaired() {
        assert_eq!(values("https: //www.example.com/x")[0].1, "https://www.example.com/x");
        assert_eq!(values("https://example.com")[0].1, "https://example.com");
        assert_eq!(values("me @example.com")[0].1, "me@example.com");
    }

    #[test]
    fn ordinary_text_is_left_alone() {
        for text in [
            "main.rs lib.py README.md index.ts Cargo.toml",
            "2026-12-20 14:30:05.123  192.168.1.20  v1.2.3",
            "at com.example.app.Main.run(Main.java:42)",
            "Total 1 234 567,00  12.500.000",
            "user@localhost ~ $ ls",
            "file:///C:/secret javascript:alert(1)",
        ] {
            let found: Vec<_> = values(text);
            assert!(found.is_empty(), "{text}: {found:?}");
        }
    }

    #[test]
    fn qr_contents_are_understood() {
        let facts = find("also https://a.example.com", "WIFI:T:WPA;S:My\\;Net;P:p\\:w;;\nhttps://a.example.com/\nhello");
        assert_eq!(facts.len(), 3);
        assert_eq!((facts[0].label.as_deref(), facts[0].value.as_str()), (Some("My;Net"), "p:w"));
        assert!(facts[1].from_code && facts[1].kind == FactKind::Link);
        assert_eq!(facts[2].kind, FactKind::Text);
    }

    #[test]
    fn only_web_addresses_may_be_opened() {
        assert!(is_web_address("https://example.com/x") && is_web_address("HTTP://EXAMPLE.COM"));
        for bad in ["file:///C:/x", "javascript:alert(1)", "ms-settings:", "https://", "https:///x", "https://a b.com", "calc.exe"] {
            assert!(!is_web_address(bad), "{bad}");
        }
    }
}
