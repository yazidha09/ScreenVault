//! Automatic organising: images whose name or text matches a rule's words are filed by themselves.

use crate::db::Db;
use crate::error::{invalid, Result};
use crate::organize::Kind;
use rusqlite::{params, Connection, Transaction};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub id: i64,
    /// Alternatives separated by commas; all words of one alternative must occur.
    pub words: String,
    pub kind: Kind,
    pub label_id: i64,
    pub label_name: String,
}

/// Only names and recognised text count. Otherwise a rule for "gaming" would match everything that
/// is already in a collection called Gaming.
fn expression(words: &str) -> Option<String> {
    let any: Vec<String> =
        words.split(',').filter_map(crate::search::fts_expression).map(|e| format!("({e})")).collect();
    (!any.is_empty()).then(|| format!("{{filename ocr_text}} : ({})", any.join(" OR ")))
}

fn clean(words: &str) -> Result<(String, String)> {
    let words: Vec<&str> = words.split(',').map(str::trim).filter(|w| !w.is_empty()).collect();
    let words = words.join(", ");
    match expression(&words) {
        Some(e) if words.chars().count() <= 500 => Ok((words, e)),
        Some(_) => invalid("A rule can have at most 500 characters."),
        None => invalid("Enter at least one word."),
    }
}

pub fn list(db: &Db) -> Result<Vec<Rule>> {
    db.read(|c| list_in(c))
}

fn list_in(c: &Connection) -> Result<Vec<Rule>> {
    let mut stmt = c.prepare_cached(
        "SELECT r.id, r.words, r.collection_id, r.tag_id, coalesce(c.name, t.name)
         FROM rules r LEFT JOIN collections c ON c.id = r.collection_id LEFT JOIN tags t ON t.id = r.tag_id
         ORDER BY r.id",
    )?;
    let rows = stmt.query_map([], |r| {
        let collection: Option<i64> = r.get(2)?;
        Ok(Rule {
            id: r.get(0)?,
            words: r.get(1)?,
            kind: if collection.is_some() { Kind::Collection } else { Kind::Tag },
            label_id: match collection {
                Some(id) => id,
                None => r.get(3)?,
            },
            label_name: r.get(4)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Adds a rule, and with `existing` files matching images already in the library. Returns how many.
pub fn create(db: &Db, words: &str, kind: Kind, label: i64, existing: bool) -> Result<usize> {
    let (words, expr) = clean(words)?;
    db.write(|tx| {
        insert(tx, &words, kind, label)?;
        if existing { file_all(tx, &expr, kind, label) } else { Ok(0) }
    })
}

pub(crate) fn insert(tx: &Transaction, words: &str, kind: Kind, label: i64) -> Result<()> {
    let column = kind.link().1;
    tx.execute(
        &format!(
            "INSERT INTO rules (words, {column}) SELECT ?1, ?2
             WHERE NOT EXISTS (SELECT 1 FROM rules WHERE words = ?1 AND {column} = ?2)"
        ),
        params![words, label],
    )?;
    Ok(())
}

pub fn delete(db: &Db, id: i64) -> Result<()> {
    db.write(|tx| {
        tx.execute("DELETE FROM rules WHERE id = ?1", [id])?;
        Ok(())
    })
}

/// How many images in the library these words would file.
pub fn count(db: &Db, words: &str) -> Result<i64> {
    let Some(expr) = expression(words) else { return Ok(0) };
    db.read(|c| {
        Ok(c.prepare_cached("SELECT count(*) FROM search WHERE search MATCH ?1")?
            .query_row([expr], |r| r.get(0))?)
    })
}

fn file_all(tx: &Transaction, expr: &str, kind: Kind, label: i64) -> Result<usize> {
    // Collected first: filing an image updates the very index being searched.
    let ids: Vec<i64> = tx
        .prepare_cached("SELECT rowid FROM search WHERE search MATCH ?1")?
        .query_map([expr], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut added = 0;
    for id in ids {
        added += link(tx, id, kind, label)?;
    }
    Ok(added)
}

fn link(tx: &Transaction, id: i64, kind: Kind, label: i64) -> Result<usize> {
    let (table, column) = kind.link();
    let sql = format!("INSERT OR IGNORE INTO {table} (screenshot_id, {column}) VALUES (?1, ?2)");
    Ok(tx.prepare_cached(&sql)?.execute([id, label])?)
}

/// Files one image that has just been processed.
pub(crate) fn apply(tx: &Transaction, id: i64) -> Result<()> {
    for rule in list_in(tx)? {
        let Some(expr) = expression(&rule.words) else { continue };
        let matches: bool = tx
            .prepare_cached("SELECT EXISTS (SELECT 1 FROM search WHERE search MATCH ?1 AND rowid = ?2)")?
            .query_row(params![expr, id], |r| r.get(0))?;
        if matches {
            link(tx, id, rule.kind, rule.label_id)?;
        }
    }
    Ok(())
}
