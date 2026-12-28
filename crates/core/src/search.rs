//! Gallery queries and full-text search.
//!
//! A query is split into *sets* (text match, collection, tag, recently imported), each evaluated
//! from its own index into a bitmap, and *predicates* (dates, file types) that the sort index
//! covers. Intersecting bitmaps and then walking the sort index until a page is full keeps cost
//! bounded for both rare and very common terms, and gives the exact match count for free.

use crate::db::{lock, Db};
use crate::error::{Error, Result};
use crate::fuzzy::Vocabulary;
use crate::library::{item_from_row, Item, ITEM_COLUMNS, ITEM_WIDTH};
use crate::pictures::Pictures;
use rusqlite::types::{Assign, Value};
use rusqlite::{Connection, ToSql};
use serde::{Deserialize, Serialize};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Below this many candidates it is cheaper to fetch and sort them than to walk the sort index.
const SMALL_SET: usize = 2_000;
/// Ranking reads every match; above this a "best match" order is meaningless and slow.
const MAX_RANKED: usize = 5_000;
const MAX_PAGE: usize = 500;
/// With this many exact matches, guessing at what else was meant only gets in the way.
const ENOUGH_EXACT: usize = 20;
const MAX_CLOSE: usize = 200;
const MAX_SHOWN: usize = 300;
/// From this share of the query on, misspelt words are the likelier explanation.
const MOSTLY_COVERED: f32 = 0.7;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum Sort {
    Relevance,
    #[default]
    Newest,
    Oldest,
    Name,
    Size,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Query {
    pub text: String,
    pub sort: Sort,
    pub collection_id: Option<i64>,
    pub tag_id: Option<i64>,
    /// File types such as `png`; empty means all.
    pub formats: Vec<String>,
    /// Capture date range in unix ms, `from` inclusive and `to` exclusive.
    pub from: Option<i64>,
    pub to: Option<i64>,
    pub imported_since: Option<i64>,
    pub favorites: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Cursor {
    /// Sort key and id of the last row returned.
    After(Key, i64),
    /// Position in a ranked result list.
    Offset(usize),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Key {
    Int(i64),
    Text(String),
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub items: Vec<Item>,
    pub next: Option<Cursor>,
    /// The order actually used: "relevance" becomes "newest" when the matches are too many to rank.
    pub sort: Sort,
    /// Where results begin that do not match exactly, by position in the whole result list.
    pub sections: Vec<Section>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    /// Words are missing, misspelt, joined or split.
    Close,
    /// The picture shows what was searched for.
    Picture,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Section {
    pub from: usize,
    pub reason: Reason,
}

// ---------------------------------------------------------------- text handling

/// Text as it is fed to the index: the original plus extra words that make it easier to find.
/// - Parts of camelCase words, so "exception" finds "NullPointerException".
/// - Words with likely misread digits corrected: OCR often returns "Nu11Pointer" or "examp1e".
pub fn index_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    out.push_str(text);
    for word in text.split(|c: char| !c.is_alphanumeric()) {
        let fixed = undo_misread_digits(word);
        if let Some(f) = &fixed {
            out.push(' ');
            out.push_str(f);
        }
        push_camel_parts(fixed.as_deref().unwrap_or(word), &mut out);
    }
    out
}

/// "Nu11" -> "Null". Only where the digits sit between or after several letters, so that names
/// such as "x64", "h1" or "2026" stay untouched.
fn undo_misread_digits(word: &str) -> Option<String> {
    let letters = word.bytes().filter(u8::is_ascii_alphabetic).count();
    let suspects = word.bytes().filter(|b| matches!(b, b'0' | b'1')).count();
    let starts_with_letter = word.bytes().next().is_some_and(|b| b.is_ascii_alphabetic());
    if suspects == 0 || letters < 3 || !starts_with_letter || word.bytes().any(|b| matches!(b, b'2'..=b'9')) {
        return None;
    }
    Some(word.replace('1', "l").replace('0', "o"))
}

/// Appends every part of a camelCase word but the first, which prefix search already finds.
fn push_camel_parts(word: &str, out: &mut String) {
    let mut chars = word.char_indices().peekable();
    let mut prev: Option<char> = None;
    let mut start = None;
    while let Some((i, c)) = chars.next() {
        let next_lower = chars.peek().is_some_and(|n| n.1.is_lowercase());
        let boundary =
            c.is_uppercase() && prev.is_some_and(|p| p.is_lowercase() || (p.is_uppercase() && next_lower));
        if boundary {
            if let Some(s) = start {
                out.push(' ');
                out.push_str(&word[s..i]);
            }
            start = Some(i);
        }
        prev = Some(c);
    }
    if let Some(s) = start {
        out.push(' ');
        out.push_str(&word[s..]);
    }
}

/// Splits user input into phrases (quoted) and words. Never yields an empty term.
fn terms(input: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    for (i, chunk) in input.split('"').enumerate() {
        let quoted = i % 2 == 1;
        let words = chunk.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
        if quoted {
            let phrase = words.collect::<Vec<_>>().join(" ");
            if !phrase.is_empty() {
                out.push((phrase, true));
            }
        } else {
            out.extend(words.map(|w| (w.to_owned(), false)));
        }
    }
    out
}

/// Builds an FTS5 expression: all terms must match, words match as prefixes. `None` if the input
/// has nothing searchable in it. Terms are alphanumeric only, so no FTS syntax can leak through.
pub fn fts_expression(input: &str) -> Option<String> {
    let terms = terms(input);
    if terms.is_empty() {
        return None;
    }
    let parts: Vec<String> = terms
        .iter()
        .map(|(t, quoted)| {
            // One-letter prefixes would match nearly everything.
            let exact = *quoted || t.chars().count() < 2;
            format!("\"{t}\"{}", if exact { "" } else { "*" })
        })
        .collect();
    Some(parts.join(" AND "))
}

/// A short excerpt of `text` around the first of `terms` that occurs in it.
#[cfg(test)]
fn snippet(text: &str, terms: &[String]) -> Option<String> {
    found(text, terms).map(|f| f.0)
}

/// That excerpt, and the page it is on when `text` has pages (see `document::PAGE_BREAK`).
fn found(text: &str, terms: &[String]) -> Option<(String, Option<u32>)> {
    let chars: Vec<char> = text.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).collect();
    // One lowercase char per source char keeps positions aligned for every script. Accents are
    // left out, as search leaves them out: "ete" finds "été".
    let plain = |c: char| crate::fuzzy::base_letter(c.to_lowercase().next().unwrap_or(c));
    let lower: Vec<char> = chars.iter().map(|c| plain(*c)).collect();
    let needles: Vec<Vec<char>> = terms.iter().map(|t| t.chars().map(plain).collect()).collect();
    // Search forgives a misread letter, as in "Nu11PointerException": then half of a long word is there.
    let halves = needles.iter().filter(|n| n.len() >= 8).flat_map(|n| [n[..n.len() / 2].to_vec(), n[n.len() / 2..].to_vec()]);
    let pos = needles.iter().cloned().chain(halves).find_map(|needle| {
        lower.windows(needle.len().max(1)).position(|w| w == needle)
    })?;
    let page = text.contains(crate::document::PAGE_BREAK).then(|| {
        1 + chars_before(text, pos).filter(|c| *c == crate::document::PAGE_BREAK).count() as u32
    });
    let start = pos.saturating_sub(40);
    let end = (pos + 120).min(chars.len());
    let body: String = chars[start..end].iter().collect();
    let excerpt = format!(
        "{}{}{}",
        if start > 0 { "…" } else { "" },
        body.trim(),
        if end < chars.len() { "…" } else { "" }
    );
    Some((excerpt, page))
}

fn chars_before(text: &str, count: usize) -> impl Iterator<Item = char> + '_ {
    text.chars().take(count)
}

// ---------------------------------------------------------------- candidate sets

/// Dense bitmap over screenshot ids (500k ids = 62 KB).
#[derive(Clone, Default)]
struct IdSet {
    bits: Vec<u64>,
    len: usize,
}

impl IdSet {
    fn insert(&mut self, id: i64) {
        let (word, bit) = (id as usize / 64, id as usize % 64);
        if word >= self.bits.len() {
            self.bits.resize(word + 1, 0);
        }
        if self.bits[word] & (1 << bit) == 0 {
            self.bits[word] |= 1 << bit;
            self.len += 1;
        }
    }
    fn contains(&self, id: i64) -> bool {
        self.bits.get(id as usize / 64).is_some_and(|w| w & (1 << (id as usize % 64)) != 0)
    }
    fn intersect(&mut self, other: &IdSet) {
        self.bits.truncate(other.bits.len());
        for (a, b) in self.bits.iter_mut().zip(&other.bits) {
            *a &= b;
        }
        self.len = self.bits.iter().map(|w| w.count_ones() as usize).sum();
    }
    fn iter(&self) -> impl Iterator<Item = i64> + '_ {
        self.bits.iter().enumerate().flat_map(|(i, &word)| {
            let mut w = word;
            std::iter::from_fn(move || {
                (w != 0).then(|| {
                    let bit = w.trailing_zeros();
                    w &= w - 1;
                    (i * 64) as i64 + bit as i64
                })
            })
        })
    }
}

/// Everything derived from a query that later pages and the count can reuse.
struct Plan {
    query: Query,
    db_version: u64,
    /// `None`: no set filters, every screenshot is a candidate.
    candidates: Option<IdSet>,
    /// Best-first ids, when ranking was requested and feasible.
    ranked: Option<Vec<i64>>,
    /// See `Page::sections`.
    sections: Vec<Section>,
    /// Words to show excerpts for, most telling first.
    excerpt_words: Vec<String>,
}

/// Tracks the newest request; older ones stop at their next check.
#[derive(Default)]
pub struct Searcher {
    generation: Arc<AtomicU64>,
    cached: Mutex<Option<Arc<Plan>>>,
    vocabulary: Mutex<Vocabulary>,
    pictures: Option<Arc<Pictures>>,
}

#[derive(Clone)]
struct Ticket {
    generation: Arc<AtomicU64>,
    mine: u64,
}

impl Ticket {
    fn check(&self) -> Result<()> {
        if self.generation.load(Ordering::Relaxed) == self.mine {
            Ok(())
        } else {
            Err(Error::Cancelled)
        }
    }
}

impl Searcher {
    /// Also finds screenshots by what they show.
    pub fn with_pictures(pictures: Arc<Pictures>) -> Self {
        Self { pictures: Some(pictures), ..Default::default() }
    }

    /// Forgets what can be loaded again.
    pub fn rest(&self) {
        *lock(&self.cached) = None;
        *lock(&self.vocabulary) = Vocabulary::default();
    }

    /// Returns one page. Starting a first page cancels whatever search is still running.
    pub fn page(&self, db: &Db, query: &Query, cursor: Option<&Cursor>, limit: usize) -> Result<Page> {
        let limit = limit.clamp(1, MAX_PAGE);
        let ticket = self.ticket(cursor.is_none());
        self.run(db, &ticket, |c| {
            let plan = self.plan(db, c, query, &ticket)?;
            page(c, &plan, cursor, limit, &ticket)
        })
    }

    /// Total matches for a query. Does not cancel the page request it accompanies.
    pub fn count(&self, db: &Db, query: &Query) -> Result<u64> {
        let ticket = self.ticket(false);
        self.run(db, &ticket, |c| {
            let plan = self.plan(db, c, query, &ticket)?;
            count(c, &plan, &ticket)
        })
    }

    /// Every id matching a query, for "select all".
    pub fn ids(&self, db: &Db, query: &Query) -> Result<Vec<i64>> {
        let ticket = self.ticket(false);
        self.run(db, &ticket, |c| {
            let plan = self.plan(db, c, query, &ticket)?;
            if let Some(ranked) = &plan.ranked {
                return Ok(ranked.clone());
            }
            let mut out = Vec::new();
            walk(c, &plan, None, &ticket, |id, _| {
                out.push(id);
                true
            })?;
            Ok(out)
        })
    }

    fn ticket(&self, newest: bool) -> Ticket {
        let mine = if newest {
            self.generation.fetch_add(1, Ordering::Relaxed) + 1
        } else {
            self.generation.load(Ordering::Relaxed)
        };
        Ticket { generation: self.generation.clone(), mine }
    }

    fn run<T>(&self, db: &Db, ticket: &Ticket, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        db.read(|c| {
            let t = ticket.clone();
            // Interrupts the statement from inside SQLite, so even one long scan stops promptly.
            c.progress_handler(2_000, Some(move || t.check().is_err()))?;
            let out = f(c);
            c.progress_handler(0, None::<fn() -> bool>)?;
            match out {
                Err(Error::Db(e)) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::OperationInterrupted) => {
                    Err(Error::Cancelled)
                }
                other => other,
            }
        })
    }

    fn plan(&self, db: &Db, c: &Connection, query: &Query, ticket: &Ticket) -> Result<Arc<Plan>> {
        let db_version = db.version();
        if let Some(p) = lock(&self.cached).as_ref() {
            if p.db_version == db_version && p.query == *query {
                return Ok(p.clone());
            }
        }
        let plan = Arc::new(self.build_plan(c, query, db_version, ticket)?);
        ticket.check()?;
        *lock(&self.cached) = Some(plan.clone());
        Ok(plan)
    }
}

fn collect_ids(c: &Connection, sql: &str, param: &dyn ToSql) -> Result<IdSet> {
    let mut stmt = c.prepare_cached(sql)?;
    let mut rows = stmt.query([param])?;
    let mut set = IdSet::default();
    while let Some(r) = rows.next()? {
        set.insert(r.get(0)?);
    }
    Ok(set)
}

fn narrow(candidates: &mut Option<IdSet>, set: IdSet) {
    match candidates {
        Some(all) => all.intersect(&set),
        None => *candidates = Some(set),
    }
}

impl Searcher {
    fn build_plan(&self, c: &Connection, q: &Query, db_version: u64, ticket: &Ticket) -> Result<Plan> {
        let expr = fts_expression(&q.text);
        let mut candidates: Option<IdSet> = None;
        if let Some(id) = q.collection_id {
            narrow(&mut candidates, collect_ids(c, "SELECT screenshot_id FROM screenshot_collections WHERE collection_id = ?1", &id)?);
        }
        if let Some(id) = q.tag_id {
            narrow(&mut candidates, collect_ids(c, "SELECT screenshot_id FROM screenshot_tags WHERE tag_id = ?1", &id)?);
        }
        if q.favorites {
            narrow(&mut candidates, collect_ids(c, "SELECT id FROM screenshots WHERE favorite = ?1", &1)?);
        }
        if let Some(t) = q.imported_since {
            narrow(&mut candidates, collect_ids(c, "SELECT id FROM screenshots WHERE imported_at >= ?1", &t)?);
        }
        let mut matches = None;
        let mut without_text = None;
        if let Some(e) = &expr {
            let set = collect_ids(c, MATCHING, e)?;
            matches = Some(set.len);
            without_text = candidates.clone();
            narrow(&mut candidates, set);
        } else if !q.text.trim().is_empty() {
            narrow(&mut candidates, IdSet::default()); // only punctuation: nothing can match
        }

        let mut excerpt_words: Vec<String> = terms(&q.text).into_iter().map(|t| t.0).collect();
        excerpt_words.sort_by_key(|w| std::cmp::Reverse(w.chars().count()));
        let mut ranked: Option<Vec<i64>> = None;
        if q.sort == Sort::Relevance && matches.is_some_and(|n| n <= MAX_RANKED) {
            let set = candidates.as_ref().expect("a text match always adds a set");
            let allowed = small_set_filtered(c, q, set)?;
            // Names, tags and collections are deliberate labels; weigh them above incidental text.
            let mut stmt = c.prepare_cached(
                "SELECT rowid FROM search WHERE search MATCH ?1 ORDER BY bm25(search, 5.0, 1.0, 8.0, 8.0), rowid DESC",
            )?;
            let ids = stmt.query_map([expr.as_deref()], |r| r.get::<_, i64>(0))?;
            ranked = Some(ids.filter(|r| r.as_ref().map_or(true, |id| allowed.contains(*id))).collect::<rusqlite::Result<_>>()?);
        }

        // Add what the user may have meant: near misses if there is little else, and pictures that show it.
        let mut sections = Vec::new();
        if let Some(exact) = candidates.as_ref().filter(|_| expr.is_some() && !q.text.contains('"')) {
            // In other orders these cannot be told apart, so they only stand in for "no matches".
            let exact = if ranked.is_some() || exact.len < ENOUGH_EXACT { small_set_filtered(c, q, exact)? } else { exact.clone() };
            if ranked.is_some() || exact.len == 0 {
                let mut close = Close { ids: Vec::new(), words: Vec::new(), coverage: 0.0 };
                if exact.len < ENOUGH_EXACT {
                    close = close_matches(c, q, &exact, without_text.as_ref(), &self.vocabulary, ticket)?;
                    close.ids.truncate(MAX_CLOSE);
                }
                ticket.check()?;
                let mut shown = match &self.pictures {
                    Some(p) => p.find(c, db_version, &q.text)?,
                    None => Vec::new(),
                };
                if !shown.is_empty() {
                    let mut set = IdSet::default();
                    let allowed = |id: &i64| !exact.contains(*id) && without_text.as_ref().is_none_or(|a| a.contains(*id));
                    shown.iter().filter(|id| allowed(id)).for_each(|id| set.insert(*id));
                    let set = small_set_filtered(c, q, &set)?;
                    shown.retain(|id| set.contains(*id));
                    shown.truncate(MAX_SHOWN);
                }
                // "sons of the foreset" is about words. "red car", when nothing but "red" was found, is not.
                let words_first = close.coverage >= MOSTLY_COVERED;
                let mut extra = [(Reason::Picture, shown), (Reason::Close, close.ids)];
                if words_first {
                    extra.reverse();
                }
                excerpt_words.extend(close.words);
                let mut seen = exact.clone();
                let mut found = Vec::new();
                for (reason, ids) in extra {
                    let from = exact.len + found.len();
                    found.extend(ids.into_iter().filter(|id| {
                        let new = !seen.contains(*id);
                        seen.insert(*id);
                        new
                    }));
                    if exact.len + found.len() > from {
                        sections.push(Section { from, reason });
                    }
                }
                match &mut ranked {
                    Some(list) => list.extend(found),
                    None if !found.is_empty() => {
                        sections.truncate(1); // mixed by date, so there is only one kind
                        candidates = Some(seen);
                    }
                    None => {}
                }
            }
        }
        Ok(Plan { query: q.clone(), db_version, candidates, ranked, sections, excerpt_words })
    }
}

const MATCHING: &str = "SELECT rowid FROM search WHERE search MATCH ?1";

struct Close {
    /// Best first.
    ids: Vec<i64>,
    /// The words that were matched instead of the ones typed.
    words: Vec<String>,
    /// How much of the query the best one covers, from 0 to 1.
    coverage: f32,
}

/// Images that match most of the query: words may be missing, misspelt, joined or split.
///
/// Each term is worth more the rarer it is, so "sons of the forest" is about "sons" and "forest",
/// in any language and without a list of filler words.
fn close_matches(
    c: &Connection,
    q: &Query,
    exact: &IdSet,
    allowed: Option<&IdSet>,
    vocabulary: &Mutex<Vocabulary>,
    ticket: &Ticket,
) -> Result<Close> {
    /// How much of a term's worth a match counts for: as typed, near, far.
    const QUALITY: [f32; 3] = [1.0, 0.75, 0.5];
    /// The same for a term that occurs as typed, where a lookalike is less likely to be meant.
    const QUALITY_IF_KNOWN: [f32; 3] = [1.0, 0.5, 0.35];
    /// Share of the query's worth an image must cover.
    const ENOUGH: f32 = 0.4;

    let mut words: Vec<String> = Vec::new();
    for (t, _) in terms(&q.text) {
        let t = t.to_lowercase();
        if !words.contains(&t) {
            words.push(t);
        }
    }
    words.truncate(12);
    let total: i64 = c.query_row("SELECT coalesce(max(id), 0) FROM screenshots", [], |r| r.get(0))?;
    // Near zero for words that are almost everywhere.
    let worth = |found: usize| ((1.0 + total as f32) / (1.0 + found as f32)).ln().max(0.1).powi(2);
    let mut scores = vec![0f32; total as usize + 1];
    let mut possible = 0.0;
    let mut meant = Vec::new();
    for (i, word) in words.iter().enumerate() {
        ticket.check()?;
        let single = word.chars().count() < 2;
        let typed = collect_ids(c, MATCHING, &format!("\"{word}\"{}", if single { "" } else { "*" }))?;
        let similar = {
            let mut v = lock(vocabulary);
            v.refresh(c)?;
            // A short word that exists was probably meant as typed.
            v.similar(word, typed.len == 0 || word.chars().count() >= 6)
        };
        let mut near: Vec<String> = similar.near.iter().map(|w| format!("\"{w}\"")).collect();
        // "screen shot" for "screenshot", and the other way round.
        let neighbours = [i.checked_sub(1).map(|p| (p, i)), (i + 1 < words.len()).then_some((i, i + 1))];
        near.extend(neighbours.into_iter().flatten().map(|(a, b)| format!("\"{}{}\"*", words[a], words[b])));
        let starts: Vec<usize> = word.char_indices().map(|p| p.0).collect();
        if starts.len() >= 6 {
            near.extend(starts[3..=starts.len() - 3].iter().map(|&at| format!("\"{} {}\"", &word[..at], &word[at..])));
        }
        let far: Vec<String> = similar.far.iter().map(|w| format!("\"{w}\"")).collect();

        let quality = if typed.len > 0 { QUALITY_IF_KNOWN } else { QUALITY };
        let mut levels = vec![typed];
        for list in [near, far] {
            let set = if list.is_empty() { IdSet::default() } else { collect_ids(c, MATCHING, &list.join(" OR "))? };
            levels.push(set);
        }
        let mut found = IdSet::default();
        levels.iter().flat_map(|s| s.iter()).for_each(|id| found.insert(id));
        if found.len == 0 {
            // Occurs nowhere: possibly misremembered, so it only counts a little against a match.
            possible += 0.25 * worth(0);
            continue;
        }
        let value = worth(found.len);
        possible += value;
        for id in found.iter() {
            let best = levels.iter().position(|s| s.contains(id)).unwrap_or(2);
            if let Some(s) = scores.get_mut(id as usize) {
                *s += value * quality[best];
            }
        }
        meant.extend(similar.near.into_iter().chain(similar.far));
    }

    let mut set = IdSet::default();
    for (id, score) in scores.iter().enumerate() {
        let id = id as i64;
        if *score >= possible * ENOUGH && *score > 0.0 && !exact.contains(id) && allowed.is_none_or(|a| a.contains(id)) {
            set.insert(id);
        }
    }
    let set = small_set_filtered(c, q, &set)?;
    let mut ids: Vec<i64> = set.iter().collect();
    let score = |id: &i64| scores[*id as usize];
    ids.sort_by(|a, b| score(b).total_cmp(&score(a)).then(b.cmp(a)));
    // Leave out stragglers that are much worse than the best one.
    let best = ids.first().map_or(0.0, score);
    ids.retain(|id| score(id) >= best * 0.5);
    Ok(Close { ids, words: meant, coverage: best / possible })
}

/// Applies the date and file-type predicates to a small candidate set.
fn small_set_filtered(c: &Connection, q: &Query, set: &IdSet) -> Result<IdSet> {
    let (preds, mut params) = predicates(q);
    if preds.is_empty() {
        return Ok(set.clone());
    }
    params.insert(0, id_array(set.iter()));
    let sql = format!(
        "SELECT s.id FROM rarray(?) m CROSS JOIN screenshots s ON s.id = m.value WHERE 1 {preds}"
    );
    let mut stmt = c.prepare_cached(&sql)?;
    let mut rows = stmt.query(rusqlite::params_from_iter(params))?;
    let mut out = IdSet::default();
    while let Some(r) = rows.next()? {
        out.insert(r.get(0)?);
    }
    Ok(out)
}

// ---------------------------------------------------------------- walking in sort order

enum Param {
    Value(Value),
    Array(Rc<Vec<Value>>),
}
/// Bound by value only: SQLite takes ownership of array pointers.
impl ToSql for Param {
    fn to_sql(&self, _: Assign) -> rusqlite::Result<()> {
        Err(rusqlite::Error::PointerMustBePassedByValue)
    }
    fn into_sql(self, a: Assign) -> rusqlite::Result<()> {
        match self {
            Param::Value(v) => v.into_sql(a),
            Param::Array(v) => v.into_sql(a),
        }
    }
}
fn id_array(ids: impl Iterator<Item = i64>) -> Param {
    Param::Array(Rc::new(ids.map(Value::Integer).collect()))
}

/// SQL for the filters that every sort index covers.
fn predicates(q: &Query) -> (String, Vec<Param>) {
    let (mut sql, mut params) = (String::new(), Vec::new());
    if let Some(t) = q.from {
        sql += " AND s.captured_at >= ?";
        params.push(Param::Value(t.into()));
    }
    if let Some(t) = q.to {
        sql += " AND s.captured_at < ?";
        params.push(Param::Value(t.into()));
    }
    if !q.formats.is_empty() {
        sql += " AND s.file_format IN rarray(?)";
        params.push(Param::Array(Rc::new(q.formats.iter().cloned().map(Value::Text).collect())));
    }
    (sql, params)
}

/// Calls `f(id, sort_key)` for each match in order until it returns false.
fn walk(
    c: &Connection,
    plan: &Plan,
    after: Option<(&Key, i64)>,
    ticket: &Ticket,
    mut f: impl FnMut(i64, Key) -> bool,
) -> Result<()> {
    let (key, index, dir, cmp) = match plan.query.sort {
        Sort::Newest | Sort::Relevance => ("s.captured_at", "idx_shots_date", "DESC", "<"),
        Sort::Oldest => ("s.captured_at", "idx_shots_date", "ASC", ">"),
        Sort::Name => ("s.filename", "idx_shots_name", "ASC", ">"),
        Sort::Size => ("s.file_size", "idx_shots_size", "DESC", "<"),
    };
    let collate = if plan.query.sort == Sort::Name { " COLLATE NOCASE" } else { "" };
    let (mut conds, mut params) = predicates(&plan.query);

    let small = plan.candidates.as_ref().filter(|s| s.len <= SMALL_SET);
    let from = match small {
        Some(set) => {
            params.insert(0, id_array(set.iter()));
            "rarray(?) m CROSS JOIN screenshots s ON s.id = m.value".to_owned()
        }
        None => format!("screenshots s INDEXED BY {index}"),
    };
    if let Some((k, id)) = after {
        conds += &format!(" AND ({key}{collate}, s.id) {cmp} (?, ?)");
        params.push(Param::Value(match k {
            Key::Int(i) => Value::Integer(*i),
            Key::Text(t) => Value::Text(t.clone()),
        }));
        params.push(Param::Value(Value::Integer(id)));
    }
    let sql =
        format!("SELECT s.id, {key} FROM {from} WHERE 1 {conds} ORDER BY {key}{collate} {dir}, s.id {dir}");
    let mut stmt = c.prepare_cached(&sql)?;
    let mut rows = stmt.query(rusqlite::params_from_iter(params))?;
    let filter = if small.is_some() { None } else { plan.candidates.as_ref() };
    let mut seen = 0usize;
    while let Some(r) = rows.next()? {
        seen += 1;
        if seen.is_multiple_of(4096) {
            ticket.check()?;
        }
        let id: i64 = r.get(0)?;
        if filter.is_some_and(|s| !s.contains(id)) {
            continue;
        }
        let k = match r.get_ref(1)? {
            rusqlite::types::ValueRef::Integer(i) => Key::Int(i),
            other => Key::Text(other.as_str().unwrap_or_default().to_owned()),
        };
        if !f(id, k) {
            break;
        }
    }
    Ok(())
}

fn page(c: &Connection, plan: &Plan, cursor: Option<&Cursor>, limit: usize, ticket: &Ticket) -> Result<Page> {
    let mut ids = Vec::with_capacity(limit);
    let next;
    let mut sort = plan.query.sort;
    if let Some(ranked) = &plan.ranked {
        let start = match cursor {
            Some(Cursor::Offset(n)) => (*n).min(ranked.len()),
            _ => 0,
        };
        let end = (start + limit).min(ranked.len());
        ids.extend_from_slice(&ranked[start..end]);
        next = (end < ranked.len()).then_some(Cursor::Offset(end));
    } else {
        if sort == Sort::Relevance {
            sort = Sort::Newest;
        }
        let after = match cursor {
            Some(Cursor::After(k, id)) => Some((k, *id)),
            _ => None,
        };
        let mut last = None;
        let mut more = false;
        walk(c, plan, after, ticket, |id, key| {
            if ids.len() == limit {
                more = true;
                return false;
            }
            ids.push(id);
            last = Some((key, id));
            true
        })?;
        next = last.filter(|_| more).map(|(k, id)| Cursor::After(k, id));
    }
    ticket.check()?;
    Ok(Page { items: fetch_items(c, &ids, &plan.excerpt_words)?, next, sort, sections: plan.sections.clone() })
}

fn count(c: &Connection, plan: &Plan, ticket: &Ticket) -> Result<u64> {
    if let Some(r) = &plan.ranked {
        return Ok(r.len() as u64);
    }
    let q = &plan.query;
    let unfiltered = q.from.is_none() && q.to.is_none() && q.formats.is_empty();
    match &plan.candidates {
        Some(set) if unfiltered => Ok(set.len as u64),
        Some(_) => {
            let mut n = 0;
            walk(c, plan, None, ticket, |_, _| {
                n += 1;
                true
            })?;
            Ok(n)
        }
        None => {
            let (preds, params) = predicates(q);
            let sql = format!("SELECT count(*) FROM screenshots s INDEXED BY idx_shots_date WHERE 1 {preds}");
            Ok(c.prepare_cached(&sql)?
                .query_row(rusqlite::params_from_iter(params), |r| r.get::<_, i64>(0))? as u64)
        }
    }
}

/// Loads items in the order of `ids`; ids that no longer exist are skipped.
pub(crate) fn fetch_items(c: &Connection, ids: &[i64], words: &[String]) -> Result<Vec<Item>> {
    let sql = format!(
        "SELECT {ITEM_COLUMNS}, CASE WHEN ?2 THEN s.ocr_text END
         FROM rarray(?1) m CROSS JOIN screenshots s ON s.id = m.value"
    );
    let mut stmt = c.prepare_cached(&sql)?;
    let rows = stmt.query_map(
        (id_array(ids.iter().copied()), !words.is_empty()),
        |r| {
            let mut item = item_from_row(r)?;
            if let Some((snippet, page)) = r.get::<_, Option<String>>(ITEM_WIDTH)?.and_then(|t| found(&t, words)) {
                item.snippet = Some(snippet);
                item.page = page;
            }
            Ok(item)
        },
    )?;
    let mut by_id = std::collections::HashMap::with_capacity(ids.len());
    for item in rows {
        let item = item?;
        by_id.insert(item.id, item);
    }
    Ok(ids.iter().filter_map(|id| by_id.remove(id)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camel_case_parts_are_indexed() {
        assert_eq!(index_text("NullPointerException"), "NullPointerException Pointer Exception");
        assert_eq!(index_text("HTTPServer x"), "HTTPServer x Server");
        assert_eq!(index_text("plain words"), "plain words");
    }

    #[test]
    fn misread_digits_are_corrected_in_the_index() {
        assert_eq!(index_text("Nu11PointerException"), "Nu11PointerException NullPointerException Pointer Exception");
        assert_eq!(index_text("com.examp1e"), "com.examp1e example");
        for same in ["x64 h1 2026 10", "sha256", "v1", "1920x1080"] {
            assert_eq!(index_text(same), same);
        }
    }

    #[test]
    fn user_input_cannot_inject_fts_syntax() {
        assert_eq!(fts_expression("react comp").unwrap(), "\"react\"* AND \"comp\"*");
        assert_eq!(fts_expression("\"exact phrase\" x").unwrap(), "\"exact phrase\" AND \"x\"");
        assert_eq!(fts_expression("a.b:c* OR (").unwrap(), "\"a\" AND \"b\" AND \"c\" AND \"OR\"*");
        assert_eq!(fts_expression("\"unclosed quo").unwrap(), "\"unclosed quo\"");
        assert_eq!(fts_expression(" *\"() "), None);
    }

    #[test]
    fn snippets_of_pdfs_tell_the_page() {
        let text = "Cover\u{c}Contents\u{c}The invoice number is 4471";
        assert_eq!(found(text, &["invoice".into()]).unwrap().1, Some(3));
        assert_eq!(found(text, &["cover".into()]).unwrap().1, Some(1));
        assert_eq!(found("no pages here", &["pages".into()]).unwrap().1, None);
        let misread = found("Cover\u{c}java.lang.Nu11PointerException", &["nullpointerexception".into()]).unwrap();
        assert_eq!(misread.1, Some(2), "{}", misread.0);
    }

    #[test]
    fn snippets_survive_odd_unicode() {
        let s = snippet("İİİ straße NullPointer\nat Main", &["pointer".into()]).unwrap();
        assert!(s.contains("NullPointer at Main"));
        assert_eq!(snippet("abc", &["zzz".into()]), None);
        let s = snippet("Il a été très content", &["ete".into()]).unwrap();
        assert!(s.contains("été très"), "accents are left out, as search leaves them out");
    }

    #[test]
    fn id_sets_intersect() {
        let (mut a, mut b) = (IdSet::default(), IdSet::default());
        [1, 63, 64, 900].iter().for_each(|i| a.insert(*i));
        [63, 64, 65].iter().for_each(|i| b.insert(*i));
        a.intersect(&b);
        assert_eq!((a.len, a.iter().collect::<Vec<_>>()), (2, vec![63, 64]));
    }
}
