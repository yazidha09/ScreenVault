//! Reading and changing screenshots.

use crate::db::Db;
use crate::error::{Error, Result};
use crate::facts::{self, Fact};
use crate::{imaging, storage};
use chrono::{Datelike, Local, TimeZone};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: i64,
    pub filename: String,
    pub captured_at: i64,
    pub width: u32,
    pub height: u32,
    pub file_size: i64,
    pub file_format: String,
    pub status: String,
    pub favorite: bool,
    /// Length in ms, for recordings.
    pub duration: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
    /// Of a PDF, the page the snippet is on, from 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
}

pub(crate) const ITEM_COLUMNS: &str =
    "s.id, s.filename, s.captured_at, s.width, s.height, s.file_size, s.file_format, s.processing_status,
     s.favorite, s.duration";
/// How many there are of them, so that others can be selected after them.
pub(crate) const ITEM_WIDTH: usize = 10;

pub(crate) fn item_from_row(r: &Row) -> rusqlite::Result<Item> {
    Ok(Item {
        id: r.get(0)?,
        filename: r.get(1)?,
        captured_at: r.get(2)?,
        width: r.get(3)?,
        height: r.get(4)?,
        file_size: r.get(5)?,
        file_format: r.get(6)?,
        status: r.get(7)?,
        favorite: r.get(8)?,
        duration: r.get(9)?,
        snippet: None,
        page: None,
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Detail {
    #[serde(flatten)]
    pub item: Item,
    pub file_path: String,
    pub imported_at: i64,
    pub ocr_text: Option<String>,
    pub error: Option<String>,
    pub managed: bool,
    pub source_path: Option<String>,
    /// Title of the window it was captured from.
    pub window_title: Option<String>,
    /// The page a browser showed then, to go back to.
    pub page_url: Option<String>,
    pub file_exists: bool,
    pub tag_ids: Vec<i64>,
    pub collection_ids: Vec<i64>,
    /// Links, addresses, numbers and QR codes in the picture.
    pub facts: Vec<Fact>,
}

pub struct NewScreenshot {
    pub file_path: PathBuf,
    pub filename: String,
    pub captured_at: i64,
    pub file_size: u64,
    pub file_format: String,
    pub sha256: [u8; 32],
    pub managed: bool,
    pub source_path: Option<PathBuf>,
    pub window_title: Option<String>,
    pub source_mtime: Option<i64>,
    pub duration: Option<i64>,
    /// The page a browser showed, when it was captured.
    pub page_url: Option<String>,
}

pub fn insert(c: &Connection, n: &NewScreenshot) -> Result<i64> {
    c.prepare_cached(
        "INSERT INTO screenshots (file_path, filename, captured_at, imported_at, file_size, file_format,
                                  sha256, managed, source_path, source_mtime, window_title, duration, page_url)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
    )?
    .execute(params![
        n.file_path.to_string_lossy(),
        n.filename,
        n.captured_at,
        crate::now_ms(),
        n.file_size as i64,
        n.file_format,
        n.sha256,
        n.managed,
        n.source_path.as_ref().map(|p| p.to_string_lossy()),
        n.source_mtime,
        n.window_title,
        n.duration,
        n.page_url,
    ])?;
    Ok(c.last_insert_rowid())
}

fn gone() -> Error {
    Error::Invalid("This screenshot is no longer in the library.".into())
}

pub fn items(db: &Db, ids: &[i64]) -> Result<Vec<Item>> {
    db.read(|c| crate::search::fetch_items(c, ids, &[]))
}

pub fn detail(db: &Db, id: i64) -> Result<Detail> {
    db.read(|c| {
        let sql = format!(
            "SELECT {ITEM_COLUMNS}, s.file_path, s.imported_at, s.ocr_text, s.processing_error, s.managed, s.source_path,
                    s.window_title, s.codes, s.page_url
             FROM screenshots s WHERE s.id = ?1"
        );
        let mut d = c
            .prepare_cached(&sql)?
            .query_row([id], |r| {
                let at = |n: usize| ITEM_WIDTH + n;
                let ocr_text: Option<String> = r.get(at(2))?;
                let codes: Option<String> = r.get(at(7))?;
                let facts = facts::find(ocr_text.as_deref().unwrap_or(""), codes.as_deref().unwrap_or(""));
                Ok(Detail {
                    item: item_from_row(r)?,
                    file_path: r.get(at(0))?,
                    imported_at: r.get(at(1))?,
                    ocr_text,
                    error: r.get(at(3))?,
                    managed: r.get(at(4))?,
                    source_path: r.get(at(5))?,
                    window_title: r.get(at(6))?,
                    page_url: r.get(at(8))?,
                    facts,
                    file_exists: false,
                    tag_ids: Vec::new(),
                    collection_ids: Vec::new(),
                })
            })
            .optional()?
            .ok_or_else(gone)?;
        d.file_exists = Path::new(&d.file_path).exists();
        let ids = |sql| -> Result<Vec<i64>> {
            Ok(c.prepare_cached(sql)?.query_map([id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
        };
        d.tag_ids = ids("SELECT tag_id FROM screenshot_tags WHERE screenshot_id = ?1")?;
        d.collection_ids = ids("SELECT collection_id FROM screenshot_collections WHERE screenshot_id = ?1")?;
        Ok(d)
    })
}

/// Original file path and format.
pub fn locate(db: &Db, id: i64) -> Result<(PathBuf, String)> {
    db.read(|c| {
        c.prepare_cached("SELECT file_path, file_format FROM screenshots WHERE id = ?1")?
            .query_row([id], |r| Ok((PathBuf::from(r.get::<_, String>(0)?), r.get(1)?)))
            .optional()?
            .ok_or_else(gone)
    })
}

/// Path of the thumbnail, creating it if the cache was cleared.
pub fn thumbnail(db: &Db, cache_dir: &Path, id: i64) -> Result<PathBuf> {
    let path = storage::thumbnail_path(cache_dir, id);
    if !path.exists() {
        imaging::write_thumbnail(&imaging::decode(&locate(db, id)?.0)?, &path)?;
    }
    Ok(path)
}

/// Renames a screenshot. Files we manage are renamed on disk as well; referenced files are not ours
/// to touch, so only the library name changes.
pub fn rename(db: &Db, id: i64, name: &str) -> Result<String> {
    let row = db.read(|c| {
        Ok(c.query_row("SELECT file_path, managed, filename FROM screenshots WHERE id = ?1", [id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?, r.get::<_, String>(2)?))
        })
        .optional()?)
    })?;
    let (old_path, managed, current) = row.ok_or_else(gone)?;
    let old_path = PathBuf::from(old_path);
    let ext = old_path.extension().and_then(|e| e.to_str()).unwrap_or("png");
    let name = storage::clean_file_name(name, ext)?;
    if name == current {
        return Ok(name);
    }
    let dir = old_path.parent().filter(|_| managed && old_path.exists());
    let Some(dir) = dir else {
        db.write(|tx| {
            tx.execute("UPDATE screenshots SET filename = ?2 WHERE id = ?1", params![id, name])?;
            Ok(())
        })?;
        return Ok(name);
    };
    let on_disk = old_path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    // "a.png" -> "A.png" is the same file to Windows, so there is nothing to claim.
    let case_only = on_disk == name.to_lowercase();
    let new_path = if case_only { dir.join(&name) } else { storage::claim_name(dir, &name)?.0 };
    let final_name = new_path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let renamed = db.write(|tx| {
        tx.execute(
            "UPDATE screenshots SET filename = ?2, file_path = ?3 WHERE id = ?1",
            params![id, final_name, new_path.to_string_lossy()],
        )?;
        std::fs::rename(&old_path, &new_path)?; // last, so a failure rolls the row back
        Ok(())
    });
    if let Err(e) = renamed {
        if !case_only && old_path.exists() {
            let _ = std::fs::remove_file(&new_path); // our own empty placeholder
        }
        return Err(e);
    }
    Ok(final_name)
}

pub fn set_favorite(db: &Db, ids: &[i64], on: bool) -> Result<()> {
    db.write(|tx| {
        let mut stmt = tx.prepare_cached("UPDATE screenshots SET favorite = ?2 WHERE id = ?1")?;
        for id in ids {
            stmt.execute(params![id, on])?;
        }
        Ok(())
    })
}

pub fn set_text(db: &Db, id: i64, text: &str) -> Result<()> {
    db.write(|tx| {
        tx.execute("UPDATE screenshots SET ocr_text = ?2, text_edited = 1 WHERE id = ?1", params![id, text])?;
        Ok(())
    })
}

#[derive(Debug, Default, Serialize)]
pub struct DeleteReport {
    pub deleted: Vec<i64>,
    /// File name and reason for everything that was kept.
    pub failed: Vec<(String, String)>,
}

/// Removes screenshots. With `trash_files` the originals go to the Recycle Bin, and an entry only
/// leaves the library once its file is safely there.
pub fn delete(db: &Db, cache_dir: &Path, ids: &[i64], trash_files: bool) -> Result<DeleteReport> {
    let mut report = DeleteReport::default();
    for chunk in ids.chunks(100) {
        let mut gone = Vec::new();
        for &id in chunk {
            let Ok((path, _)) = locate(db, id) else { continue };
            if trash_files && path.exists() {
                if let Err(e) = trash::delete(&path) {
                    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    report.failed.push((name, e.to_string()));
                    continue;
                }
            }
            gone.push(id);
        }
        db.write(|tx| {
            let mut stmt = tx.prepare_cached("DELETE FROM screenshots WHERE id = ?1")?;
            for id in &gone {
                stmt.execute([id])?;
            }
            Ok(())
        })?;
        for id in &gone {
            let _ = std::fs::remove_file(storage::thumbnail_path(cache_dir, *id));
        }
        report.deleted.extend(gone);
    }
    Ok(report)
}

#[derive(Debug, Serialize)]
pub struct Month {
    pub year: i32,
    pub month: u32,
    pub from: i64,
    pub to: i64,
    pub count: i64,
}

/// Non-empty months, newest first.
pub fn timeline(db: &Db) -> Result<Vec<Month>> {
    let start_of =
        |y: i32, m: u32| Local.with_ymd_and_hms(y, m, 1, 0, 0, 0).earliest().map(|d| d.timestamp_millis());
    db.read(|c| {
        // One index seek per non-empty month, then a range count.
        let mut newest = c.prepare_cached("SELECT max(captured_at) FROM screenshots WHERE captured_at < ?1")?;
        let mut count =
            c.prepare_cached("SELECT count(*) FROM screenshots WHERE captured_at >= ?1 AND captured_at < ?2")?;
        let (mut out, mut before) = (Vec::new(), i64::MAX);
        while let Some(t) = newest.query_row([before], |r| r.get::<_, Option<i64>>(0))? {
            let Some(d) = Local.timestamp_millis_opt(t).earliest() else { break };
            let (year, month) = (d.year(), d.month());
            let next = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
            let Some((from, to)) = start_of(year, month).zip(start_of(next.0, next.1)) else { break };
            out.push(Month { year, month, from, to, count: count.query_row([from, to], |r| r.get(0))? });
            before = from;
        }
        Ok(out)
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub screenshots: i64,
    pub original_bytes: i64,
    pub with_text: i64,
    pub failed: i64,
    pub database_bytes: u64,
    pub cache_bytes: u64,
    pub formats: Vec<(String, i64)>,
}

pub fn stats(db: &Db, cache_dir: &Path) -> Result<Stats> {
    let mut s = db.read(|c| {
        let formats = c
            .prepare("SELECT file_format, count(*) FROM screenshots INDEXED BY idx_shots_date GROUP BY 1 ORDER BY 2 DESC")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<(String, i64)>>>()?;
        let one = |sql: &str| -> Result<i64> { Ok(c.query_row(sql, [], |r| r.get(0))?) };
        Ok(Stats {
            screenshots: formats.iter().map(|f| f.1).sum(),
            original_bytes: one("SELECT coalesce(sum(file_size), 0) FROM screenshots INDEXED BY idx_shots_size")?,
            with_text: one("SELECT count(*) FROM screenshots WHERE ocr_text <> ''")?,
            failed: one("SELECT count(*) FROM screenshots WHERE processing_status = 'failed'")?,
            database_bytes: 0,
            cache_bytes: 0,
            formats,
        })
    })?;
    for suffix in ["", "-wal"] {
        let mut p = db.path().as_os_str().to_owned();
        p.push(suffix);
        s.database_bytes += std::fs::metadata(p).map_or(0, |m| m.len());
    }
    s.cache_bytes = folder_size(&cache_dir.join("thumbnails"));
    Ok(s)
}

fn folder_size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => folder_size(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

/// Deletes generated thumbnails only. They are rebuilt when next shown.
pub fn clear_cache(cache_dir: &Path) -> Result<()> {
    let dir = cache_dir.join("thumbnails");
    if !dir.exists() {
        return Ok(());
    }
    for shard in std::fs::read_dir(&dir)?.flatten() {
        let Ok(files) = std::fs::read_dir(shard.path()) else { continue };
        for path in files.flatten().map(|f| f.path()) {
            // The cache folder is user-chosen: remove nothing that is not ours.
            let numeric = path.file_stem().and_then(|s| s.to_str()).is_some_and(|s| s.parse::<i64>().is_ok());
            if numeric && path.extension().is_some_and(|e| e == "jpg") {
                std::fs::remove_file(path)?;
            }
        }
    }
    Ok(())
}

/// Re-queues one image, or everything that failed, from the start.
pub fn retry(db: &Db, id: Option<i64>) -> Result<()> {
    db.write(|tx| {
        tx.execute(
            "UPDATE screenshots SET processing_status = 'pending', processing_error = NULL, looked = 0
             WHERE id = ?1 OR (?1 IS NULL AND processing_status = 'failed')",
            [id],
        )?;
        Ok(())
    })
}

/// Queues everything an older recogniser has read, once per improvement. Edited text is left alone.
pub fn queue_outdated_ocr(db: &Db) -> Result<usize> {
    let done: Option<i64> = db.read(|c| {
        Ok(c.query_row("SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'ocr_version'", [], |r| r.get(0))
            .optional()?)
    })?;
    if done.unwrap_or(1) >= crate::ocr::VERSION {
        return Ok(0);
    }
    db.write(|tx| {
        tx.execute("INSERT OR REPLACE INTO settings (key, value) VALUES ('ocr_version', ?1)", [
            crate::ocr::VERSION.to_string(),
        ])?;
        Ok(tx.execute(
            "UPDATE screenshots SET processing_status = 'ocr'
             WHERE processing_status = 'done' AND ocr_text IS NOT NULL AND text_edited <> 1",
            [],
        )?)
    })
}

/// Queues text recognition for everything (`all`, replacing edits), or only for images that never had it.
pub fn queue_ocr(db: &Db, all: bool) -> Result<usize> {
    db.write(|tx| {
        Ok(tx.execute(
            "UPDATE screenshots SET processing_status = 'ocr', text_edited = 0
             WHERE processing_status = 'done' AND (?1 OR ocr_text IS NULL)",
            [all],
        )?)
    })
}
