//! What ScreenVault draws itself in another language: the capture screen, the pin and the card, the
//! tray menu and its messages. The translation is the interface's own (src/i18n/fr.json), looked up
//! the same way: the exact text, then names of keys, then patterns, where $1 is a part as it was and
//! {1} a part translated in turn. Text with no translation stays in English.

use regex::Regex;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::LazyLock;

static FRENCH: AtomicBool = AtomicBool::new(false);

struct Translation {
    words: HashMap<String, String>,
    keys: HashMap<String, String>,
    patterns: Vec<(Regex, String)>,
}

static FR: LazyLock<Translation> = LazyLock::new(|| {
    let json: serde_json::Value =
        serde_json::from_str(include_str!("../../../src/i18n/fr.json")).expect("fr.json is valid JSON");
    let map = |key: &str| -> HashMap<String, String> {
        json[key]
            .as_object()
            .map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned()))).collect())
            .unwrap_or_default()
    };
    let patterns = json["patterns"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|p| Some((Regex::new(p[0].as_str()?).ok()?, p[1].as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default();
    Translation { words: map("strings"), keys: map("keys"), patterns }
});

/// "en" or "fr", as `Settings::interface_language` decides.
pub fn set_language(language: &str) {
    FRENCH.store(language == "fr", Relaxed);
}

pub fn is_french() -> bool {
    FRENCH.load(Relaxed)
}

/// `text` in the language of the interface.
pub fn tr(text: &str) -> Cow<'_, str> {
    if !is_french() {
        return text.into();
    }
    match translate(text, 0) {
        Some(t) => t.into(),
        None => text.into(),
    }
}

fn translate(text: &str, depth: u8) -> Option<String> {
    let fr = &*FR;
    if let Some(t) = fr.words.get(text) {
        return Some(t.clone());
    }
    if let Some(t) = fr.keys.get(text) {
        return Some(t.clone());
    }
    if depth > 2 {
        return None;
    }
    for (from, to) in &fr.patterns {
        let Some(m) = from.captures(text) else { continue };
        let part = |i: usize| m.get(i).map_or("", |g| g.as_str());
        let mut out = String::with_capacity(to.len() + text.len());
        let mut chars = to.chars().peekable();
        while let Some(c) = chars.next() {
            match (c, chars.peek().and_then(|d| d.to_digit(10))) {
                ('$', Some(i)) => {
                    chars.next();
                    out.push_str(part(i as usize));
                }
                ('{', Some(i)) => {
                    chars.next();
                    chars.next(); // the closing brace
                    let p = part(i as usize);
                    out.push_str(&translate(p, depth + 1).unwrap_or_else(|| p.to_owned()));
                }
                _ => out.push(c),
            }
        }
        return Some(out);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn french_from_the_interface_translation() {
        set_language("fr");
        assert_eq!(tr("Screenshot saved"), "Capture enregistrée");
        assert_eq!(tr("Esc"), "Échap");
        assert_eq!(tr("3 parts marked. Save them as"), "3 parties marquées. Les enregistrer comme");
        assert_eq!(tr("Scrolling: 1924 px"), "Défilement : 1924 px");
        assert_eq!(tr("Windows could not add Arabic. It needs the internet once, for Windows Update."), "Windows n'a pas pu ajouter Arabe. Il faut Internet une fois, pour Windows Update.");
        assert_eq!(tr("Something nobody translated"), "Something nobody translated");
        set_language("en");
        assert_eq!(tr("Screenshot saved"), "Screenshot saved");
    }
}
