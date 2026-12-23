//! Near misses: which words in the library could the user have meant?
//!
//! All distinct words are kept in memory once the first inexact search needs them, and scanned
//! linearly. Two cheap filters (length and letters used) reject almost everything, so a million
//! words take a few milliseconds and no index has to be maintained.

use crate::error::Result;
use rusqlite::Connection;
use std::collections::BTreeSet;

const MAX_WORD: usize = 32;
/// Expansions kept per quality level; more would only add noise.
const MAX_EXPANSIONS: usize = 30;

/// Words of `text` worth remembering, as a JSON array for use in SQL.
pub(crate) fn words_json(text: &str) -> String {
    let indexed = crate::search::index_text(text).to_lowercase();
    let words: BTreeSet<&str> = indexed
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| (3..=MAX_WORD).contains(&w.chars().count()) && w.chars().any(char::is_alphabetic))
        .collect();
    serde_json::to_string(&words).unwrap_or_else(|_| "[]".into())
}

struct Entry {
    start: u32,
    bytes: u8,
    chars: u8,
    letters: u32,
}

#[derive(Default)]
pub(crate) struct Vocabulary {
    last_id: i64,
    text: String,
    entries: Vec<Entry>,
}

/// Words similar to a search term, best first.
#[derive(Default, Debug, PartialEq)]
pub(crate) struct Similar {
    /// Contains the term, or differs by one typing mistake.
    pub near: Vec<String>,
    /// Two mistakes, or one mistake in an unfinished word.
    pub far: Vec<String>,
}

/// The word without accents, so that "telephone" is one typing mistake from "téléphone" and not three.
/// Lowercase in, lowercase out. Search itself ignores accents already, so these forms find the same.
pub(crate) fn fold(word: &str) -> std::borrow::Cow<'_, str> {
    if word.is_ascii() {
        return word.into();
    }
    let mut out = String::with_capacity(word.len());
    for c in word.chars() {
        let plain = match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
            'ç' | 'ć' | 'č' => "c",
            'ď' | 'đ' => "d",
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => "e",
            'ğ' => "g",
            'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' | 'ı' => "i",
            'ł' => "l",
            'ñ' | 'ń' | 'ň' => "n",
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => "o",
            'ř' => "r",
            'ś' | 'š' | 'ş' => "s",
            'ť' | 'ţ' => "t",
            'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' | 'ų' => "u",
            'ý' | 'ÿ' => "y",
            'ź' | 'ż' | 'ž' => "z",
            'œ' => "oe",
            'æ' => "ae",
            'ß' => "ss",
            _ => {
                out.push(c);
                continue;
            }
        };
        out.push_str(plain);
    }
    out.into()
}

/// One letter without its accent, for comparing text position by position: "œ" becomes "o".
pub(crate) fn base_letter(c: char) -> char {
    if c.is_ascii() {
        return c;
    }
    let mut buf = [0u8; 4];
    fold(c.encode_utf8(&mut buf)).chars().next().unwrap_or(c)
}

/// One bit per letter (hashed for other scripts), to compare letters used at a glance.
fn letters(word: &str) -> u32 {
    word.chars().fold(0, |m, c| m | 1 << (c as u32 % 32))
}

impl Vocabulary {
    /// Loads words added since the last call.
    pub fn refresh(&mut self, c: &Connection) -> Result<()> {
        let mut stmt = c.prepare_cached("SELECT id, word FROM words WHERE id > ?1 ORDER BY id")?;
        let mut rows = stmt.query([self.last_id])?;
        while let Some(r) = rows.next()? {
            self.last_id = r.get(0)?;
            self.add(r.get_ref(1)?.as_str().unwrap_or_default());
        }
        Ok(())
    }

    fn add(&mut self, word: &str) {
        let word = &*fold(word);
        let chars = word.chars().count();
        if word.len() > u8::MAX as usize || chars > MAX_WORD {
            return;
        }
        self.entries.push(Entry {
            start: self.text.len() as u32,
            bytes: word.len() as u8,
            chars: chars as u8,
            letters: letters(word),
        });
        self.text.push_str(word);
    }

    /// `term` must be lowercase. Words that start with it are left out: normal search finds those.
    pub fn similar(&self, term: &str, allow_typos: bool) -> Similar {
        let term = &*fold(term);
        let query: Vec<char> = term.chars().collect();
        let n = query.len();
        if !(4..=MAX_WORD).contains(&n) || !query.iter().any(|c| c.is_alphabetic()) {
            return Similar::default();
        }
        let wanted = letters(term);
        let limit = if n >= 8 { 2 } else { 1 };
        let mut near: Vec<(usize, usize, &str)> = Vec::new();
        let mut far = near.clone();
        let mut scratch = Vec::new();
        for e in &self.entries {
            let len = e.chars as usize;
            let missing = (wanted & !e.letters).count_ones() as usize;
            // Every mistake can account for at most one letter that the word lacks.
            if missing > limit || len + limit < n {
                continue;
            }
            let word = &self.text[e.start as usize..e.start as usize + e.bytes as usize];
            if missing == 0 && len >= n && word.contains(term) {
                if !word.starts_with(term) {
                    near.push((0, len - n, word));
                }
                continue;
            }
            if !allow_typos {
                continue;
            }
            let (whole, prefix) = distances(&query, word, &mut scratch);
            // A wrong first letter is rare, so prefer words that share it.
            let order = len.abs_diff(n) + if word.starts_with(query[0]) { 0 } else { 2 };
            if whole == 1 {
                near.push((1, order, word));
            } else if whole <= limit {
                far.push((whole, order, word));
            } else if prefix == 1 && n >= 5 && len > n {
                far.push((1, order, word));
            }
        }
        let best = |mut list: Vec<(usize, usize, &str)>| {
            list.sort_unstable();
            list.truncate(MAX_EXPANSIONS);
            list.into_iter().map(|e| e.2.to_owned()).collect()
        };
        Similar { near: best(near), far: best(far) }
    }
}

/// Typing mistakes (insert, delete, replace, swap neighbours) between `query` and all of `word`, and
/// between `query` and the best-fitting beginning of `word`.
fn distances(query: &[char], word: &str, rows: &mut Vec<usize>) -> (usize, usize) {
    let w = query.len() + 1;
    rows.clear();
    rows.extend(0..w); // two rows back (unused at first), previous, current
    rows.extend(0..w);
    rows.extend(0..w);
    let (mut back, mut prev, mut cur) = (0, w, 2 * w);
    let mut best_prefix = query.len();
    let mut last = None;
    for (i, c) in word.chars().enumerate() {
        rows[cur] = i + 1;
        for j in 1..w {
            let same = query[j - 1] == c;
            let mut d = (rows[prev + j] + 1).min(rows[cur + j - 1] + 1).min(rows[prev + j - 1] + usize::from(!same));
            if i > 0 && j > 1 && Some(query[j - 1]) == last && query[j - 2] == c {
                d = d.min(rows[back + j - 2] + 1);
            }
            rows[cur + j] = d;
        }
        best_prefix = best_prefix.min(rows[cur + w - 1]);
        last = Some(c);
        (back, prev, cur) = (prev, cur, back);
    }
    (rows[prev + w - 1], best_prefix)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vocabulary(words: &[&str]) -> Vocabulary {
        let mut v = Vocabulary::default();
        words.iter().for_each(|w| v.add(w));
        v
    }

    #[test]
    fn counts_typing_mistakes() {
        let d = |q: &str, w: &str| distances(&q.chars().collect::<Vec<_>>(), w, &mut Vec::new());
        assert_eq!(d("foreset", "forest").0, 1, "extra letter");
        assert_eq!(d("forst", "forest").0, 1, "missing letter");
        assert_eq!(d("froest", "forest").0, 1, "swapped letters");
        assert_eq!(d("farest", "forest").0, 1, "wrong letter");
        assert_eq!(d("abc", "xyz").0, 3);
        assert_eq!(d("progrm", "programming"), (5, 1), "unfinished word");
        assert_eq!(d("öffnen", "offnen").0, 1);
    }

    #[test]
    fn finds_what_was_meant() {
        let v = vocabulary(&["forest", "forests", "deforestation", "west", "sons", "songs", "nullpointerexception"]);
        assert_eq!(v.similar("foreset", true).near, ["forest"]);
        assert_eq!(v.similar("orest", true).near[0], "forest", "middle of a word");
        assert!(v.similar("forest", false).near == ["deforestation"], "words it starts are left out");
        assert_eq!(v.similar("nulpointerexeption", true).far, ["nullpointerexception"], "two mistakes in a long word");
        assert_eq!(v.similar("son", true), Similar::default(), "too short to guess");
        assert_eq!(v.similar("2026", true), Similar::default(), "numbers are never guessed");
    }

    #[test]
    fn accents_are_not_mistakes() {
        let v = vocabulary(&["téléphone", "reçu", "cœur", "garçon"]);
        assert_eq!(v.similar("telephonne", true).near, ["telephone"], "one mistake, not four");
        assert_eq!(v.similar("téléfone", true).far, ["telephone"]);
        assert_eq!(v.similar("garcons", true).near, ["garcon"]);
        assert_eq!(fold("cœur"), "coeur");
        assert_eq!(fold("plain"), "plain");
    }

    #[test]
    fn remembers_useful_words_only() {
        assert_eq!(words_json("Nu11Pointer at 2026 x64 SONS%E"), r#"["nu11pointer","nullpointer","pointer","sons","x64"]"#);
    }
}
