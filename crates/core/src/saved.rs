//! Searches the user has named to run again.

use crate::db::Db;
use crate::error::{invalid, Error, Result};
use rusqlite::params;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedSearch {
    #[serde(default)]
    pub id: i64,
    pub name: String,
    /// JSON owned by the interface.
    pub query: String,
    pub collection_id: Option<i64>,
    pub tag_id: Option<i64>,
}

pub fn list(db: &Db) -> Result<Vec<SavedSearch>> {
    db.read(|c| {
        let mut stmt = c.prepare_cached(
            "SELECT id, name, query, collection_id, tag_id FROM saved_searches ORDER BY name COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(SavedSearch {
                id: r.get(0)?,
                name: r.get(1)?,
                query: r.get(2)?,
                collection_id: r.get(3)?,
                tag_id: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })
}

pub fn create(db: &Db, s: &SavedSearch) -> Result<i64> {
    let name = s.name.trim();
    if name.is_empty() || name.chars().count() > 60 {
        return invalid("A name must have 1 to 60 characters.");
    }
    db.write(|tx| {
        let added = tx.execute(
            "INSERT INTO saved_searches (name, query, collection_id, tag_id) VALUES (?1, ?2, ?3, ?4)",
            params![name, s.query, s.collection_id, s.tag_id],
        );
        match added {
            Ok(_) => Ok(tx.last_insert_rowid()),
            Err(e) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) => {
                Err(Error::Invalid(format!("There is already a saved search called “{name}”.")))
            }
            Err(e) => Err(e.into()),
        }
    })
}

pub fn delete(db: &Db, id: i64) -> Result<()> {
    db.write(|tx| {
        tx.execute("DELETE FROM saved_searches WHERE id = ?1", [id])?;
        Ok(())
    })
}
