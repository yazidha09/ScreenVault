//! Collections and tags. Both are many-to-many labels, so they share one implementation.

use crate::db::Db;
use crate::error::{invalid, Error, Result};
use crate::pipeline::CaptureTag;
use rusqlite::{params, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Collection,
    Tag,
}

impl Kind {
    pub(crate) fn table(self) -> &'static str {
        match self {
            Kind::Collection => "collections",
            Kind::Tag => "tags",
        }
    }
    /// Link table and its label column.
    pub(crate) fn link(self) -> (&'static str, &'static str) {
        match self {
            Kind::Collection => ("screenshot_collections", "collection_id"),
            Kind::Tag => ("screenshot_tags", "tag_id"),
        }
    }
    fn noun(self) -> &'static str {
        match self {
            Kind::Collection => "collection",
            Kind::Tag => "tag",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Label {
    pub id: i64,
    pub name: String,
    pub count: i64,
    /// `#rrggbb`; only collections have one.
    pub color: Option<String>,
}

pub fn list(db: &Db, kind: Kind) -> Result<Vec<Label>> {
    let (link, col) = kind.link();
    let sql = format!(
        "SELECT l.id, l.name, (SELECT count(*) FROM {link} WHERE {col} = l.id), {} FROM {} l
         ORDER BY l.name COLLATE NOCASE",
        if kind == Kind::Collection { "l.color" } else { "NULL" },
        kind.table()
    );
    db.read(|c| {
        let mut stmt = c.prepare_cached(&sql)?;
        let rows = stmt.query_map([], |r| {
            Ok(Label { id: r.get(0)?, name: r.get(1)?, count: r.get(2)?, color: r.get(3)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })
}

fn clean(kind: Kind, name: &str) -> Result<String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() || name.chars().count() > 60 {
        return invalid(format!("A {} name must have 1 to 60 characters.", kind.noun()));
    }
    Ok(name)
}

fn explain_conflict(kind: Kind, name: &str, e: rusqlite::Error) -> Error {
    if e.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) {
        return Error::Invalid(format!("There is already a {} called “{name}”.", kind.noun()));
    }
    e.into()
}

pub fn create(db: &Db, kind: Kind, name: &str) -> Result<i64> {
    let name = clean(kind, name)?;
    db.write(|tx| {
        insert(tx, kind, &name).map_err(|e| explain_conflict(kind, &name, e))?;
        Ok(tx.last_insert_rowid())
    })
}

fn insert(tx: &Transaction, kind: Kind, name: &str) -> rusqlite::Result<usize> {
    match kind {
        Kind::Collection => tx.execute(
            "INSERT INTO collections (name, created_at) VALUES (?1, ?2)",
            params![name, crate::now_ms()],
        ),
        Kind::Tag => tx.execute("INSERT INTO tags (name) VALUES (?1)", [name]),
    }
}

/// Id of the label with this name, creating it if needed.
pub(crate) fn ensure(tx: &Transaction, kind: Kind, name: &str) -> Result<i64> {
    let sql = format!("SELECT id FROM {} WHERE name = ?1", kind.table());
    if let Some(id) = tx.query_row(&sql, [name], |r| r.get(0)).optional()? {
        return Ok(id);
    }
    insert(tx, kind, name)?;
    Ok(tx.last_insert_rowid())
}

/// Tags a capture with the program or window it shows.
pub(crate) fn tag_capture(tx: &Transaction, id: i64, tag: &CaptureTag) -> Result<()> {
    let (CaptureTag::Program(name) | CaptureTag::Name(name)) = tag;
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = name.chars().take(60).collect();
    let short = short.trim();
    if short.is_empty() {
        return Ok(());
    }
    let label = match tag {
        CaptureTag::Name(_) => ensure(tx, Kind::Tag, short)?,
        CaptureTag::Program(_) => {
            let known = "SELECT tag_id FROM program_tags WHERE program = ?1";
            match tx.query_row(known, [&name], |r| r.get(0)).optional()? {
                Some(id) => id,
                None => {
                    let id = ensure(tx, Kind::Tag, short)?;
                    tx.execute("INSERT INTO program_tags (program, tag_id) VALUES (?1, ?2)", params![name, id])?;
                    id
                }
            }
        }
    };
    assign_in(tx, Kind::Tag, label, &[id], true)
}

pub fn rename(db: &Db, kind: Kind, id: i64, name: &str) -> Result<()> {
    let name = clean(kind, name)?;
    db.write(|tx| {
        tx.execute(&format!("UPDATE {} SET name = ?2 WHERE id = ?1", kind.table()), params![id, name])
            .map_err(|e| explain_conflict(kind, &name, e))?;
        Ok(())
    })
}

pub fn set_color(db: &Db, collection: i64, color: Option<&str>) -> Result<()> {
    if color.is_some_and(|c| c.len() != 7 || !c.starts_with('#') || !c[1..].bytes().all(|b| b.is_ascii_hexdigit())) {
        return invalid("That is not a colour.");
    }
    db.write(|tx| {
        tx.execute("UPDATE collections SET color = ?2 WHERE id = ?1", params![collection, color])?;
        Ok(())
    })
}

/// Deletes the label only; its screenshots stay in the library.
pub fn delete(db: &Db, kind: Kind, id: i64) -> Result<()> {
    db.write(|tx| {
        tx.execute(&format!("DELETE FROM {} WHERE id = ?1", kind.table()), [id])?;
        Ok(())
    })
}

pub fn assign(db: &Db, kind: Kind, label: i64, screenshots: &[i64], on: bool) -> Result<()> {
    db.write(|tx| assign_in(tx, kind, label, screenshots, on))
}

pub(crate) fn assign_in(tx: &Transaction, kind: Kind, label: i64, shots: &[i64], on: bool) -> Result<()> {
    let (link, col) = kind.link();
    let sql = if on {
        format!("INSERT OR IGNORE INTO {link} (screenshot_id, {col}) VALUES (?1, ?2)")
    } else {
        format!("DELETE FROM {link} WHERE screenshot_id = ?1 AND {col} = ?2")
    };
    let mut stmt = tx.prepare_cached(&sql)?;
    for id in shots {
        stmt.execute([*id, label])?;
    }
    Ok(())
}

/// Gives the collections every library starts with names in the language of the interface. Only on the
/// first start, and only those that are still empty and keep their first name.
pub fn name_starting_collections(db: &Db, language: &str) -> Result<()> {
    const FRENCH: [(&str, &str); 6] = [
        ("Programming", "Programmation"),
        ("University", "Université"),
        ("Gaming", "Jeux"),
        ("Work", "Travail"),
        ("Personal", "Personnel"),
        ("Purchases", "Achats"),
    ];
    if language != "fr" {
        return Ok(());
    }
    db.write(|tx| {
        for (en, fr) in FRENCH {
            tx.execute(
                "UPDATE collections SET name = ?2 WHERE name = ?1
                   AND id NOT IN (SELECT collection_id FROM screenshot_collections)
                   AND NOT EXISTS (SELECT 1 FROM collections WHERE name = ?2)",
                [en, fr],
            )?;
        }
        Ok(())
    })
}
