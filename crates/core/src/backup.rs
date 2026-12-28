//! Backup, restore, export, and moving the storage folder.
//!
//! A backup is a plain folder: `library.db` plus `images/<id>.<ext>`. No special tool is needed to
//! get the pictures back out.

use crate::db::Db;
use crate::error::{invalid, Error, Result};
use crate::organize::{self, Kind};
use crate::{imaging, storage};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::Serialize;
use std::fs::File;
use std::path::{Path, PathBuf};

pub type OnProgress<'a> = &'a dyn Fn(usize, usize);

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub done: usize,
    pub skipped: usize,
    /// File name and reason.
    pub failed: Vec<(String, String)>,
    pub folder: PathBuf,
}

/// Copies without ever replacing an existing file, and checks the copy against `expected`.
fn copy_verified(src: &Path, dest: &Path, expected: Option<&[u8; 32]>) -> Result<()> {
    let mut out = File::options().write(true).create_new(true).open(dest)?;
    let result = (|| {
        let (sha, _) = imaging::copy_hashed(&mut File::open(src)?, &mut out)?;
        out.sync_data()?;
        // Read it back: a successful write call does not prove the bytes arrived.
        if expected.is_some_and(|e| *e != sha) || imaging::hash_file(dest)?.0 != sha {
            return invalid("the copy does not match the original");
        }
        Ok(())
    })();
    drop(out);
    if result.is_err() {
        let _ = std::fs::remove_file(dest);
    }
    result
}

fn label(path: &str) -> String {
    Path::new(path).file_name().unwrap_or_default().to_string_lossy().into_owned()
}

type Row = (i64, String, [u8; 32]);

fn all_files(db: &Db, filter: &str) -> Result<Vec<Row>> {
    db.read(|c| {
        let mut stmt = c.prepare(&format!("SELECT id, file_path, sha256 FROM screenshots {filter} ORDER BY id"))?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })
}

fn backup_name(id: i64, path: &str) -> String {
    let ext = Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("img");
    format!("{id}.{ext}")
}

/// Writes a complete backup into a new folder inside `parent`.
pub fn create(db: &Db, parent: &Path, progress: OnProgress) -> Result<Report> {
    let stamp = chrono::Local::now().format("%Y-%m-%d %H%M%S");
    let folder = parent.join(format!("ScreenVault Backup {stamp}"));
    let images = folder.join("images");
    std::fs::create_dir(&folder)?;
    std::fs::create_dir(&images)?;
    db.snapshot(&folder.join("library.db"))?;
    let files = all_files(db, "")?;
    let mut report = Report { folder, ..Default::default() };
    for (i, (id, path, sha)) in files.iter().enumerate() {
        match copy_verified(Path::new(path), &images.join(backup_name(*id, path)), Some(sha)) {
            Ok(()) => report.done += 1,
            Err(e) => report.failed.push((label(path), e.to_string())),
        }
        progress(i + 1, files.len());
    }
    Ok(report)
}

/// Merges a backup into the current library. Nothing already here is replaced or removed: images
/// that exist (by content) only gain the backup's tags and collections.
pub fn restore(db: &Db, storage_dir: &Path, folder: &Path, progress: OnProgress) -> Result<Report> {
    let src_path = folder.join("library.db");
    if !src_path.is_file() {
        return invalid("This folder does not contain a ScreenVault backup (library.db is missing).");
    }
    let src = Connection::open_with_flags(&src_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let total: i64 = src
        .query_row("SELECT count(*) FROM screenshots", [], |r| r.get(0))
        .map_err(|_| Error::Invalid("The backup's database cannot be read.".into()))?;

    drop(src);
    // Backups keep the database layout of their time. Upgrade a throw-away copy, never the backup.
    let upgraded = TempDb::copy_of(&src_path, db)?;
    let src = Connection::open_with_flags(&upgraded.0, OpenFlags::SQLITE_OPEN_READ_ONLY)?;

    let labels = |kind: Kind, id: i64| -> Result<Vec<String>> {
        let (link, col) = kind.link();
        let sql = format!(
            "SELECT l.name FROM {link} x JOIN {} l ON l.id = x.{col} WHERE x.screenshot_id = ?1",
            kind.table()
        );
        let mut stmt = src.prepare_cached(&sql)?;
        let rows = stmt.query_map([id], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    };

    let mut report = Report { folder: folder.to_owned(), ..Default::default() };
    let mut stmt = src.prepare(
        "SELECT id, file_path, filename, captured_at, imported_at, width, height, file_size, file_format,
                ocr_text, sha256, perceptual_hash, difference_hash, processing_status, source_path, source_mtime, favorite,
                window_title, duration, page_url
         FROM screenshots ORDER BY id",
    )?;
    let mut rows = stmt.query([])?;
    let mut n = 0;
    while let Some(r) = rows.next()? {
        n += 1;
        let (id, old_path, filename): (i64, String, String) = (r.get(0)?, r.get(1)?, r.get(2)?);
        let (captured_at, sha): (i64, [u8; 32]) = (r.get(3)?, r.get(10)?);
        let outcome = (|| -> Result<bool> {
            let existing: Option<i64> = db.read(|c| {
                Ok(c.query_row("SELECT id FROM screenshots WHERE sha256 = ?1 LIMIT 1", [sha], |r| r.get(0))
                    .optional()?)
            })?;
            let mut copied = None;
            if existing.is_none() {
                let image = folder.join("images").join(backup_name(id, &old_path));
                let dir = storage::month_dir(storage_dir, captured_at);
                std::fs::create_dir_all(&dir)?;
                let part = dir.join(format!(".restore-{id}.part"));
                let _ = std::fs::remove_file(&part); // left over from an interrupted restore
                copy_verified(&image, &part, Some(&sha))?;
                let (dest, placeholder) = storage::claim_name(&dir, &filename)?;
                drop(placeholder);
                std::fs::rename(&part, &dest)?;
                copied = Some(dest);
            }
            let saved = db.write(|tx| {
                let new_id = match (existing, &copied) {
                    (Some(id), _) => id,
                    (None, Some(dest)) => {
                        tx.prepare_cached(
                            "INSERT INTO screenshots (file_path, filename, captured_at, imported_at, width, height,
                                 file_size, file_format, ocr_text, sha256, perceptual_hash, difference_hash,
                                 processing_status, source_path, source_mtime, window_title, duration, managed, text_edited, page_url)
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, 1, 2, ?18)",
                        )?
                        .execute(params![
                            dest.to_string_lossy(),
                            filename,
                            captured_at,
                            r.get::<_, i64>(4)?,
                            r.get::<_, i64>(5)?,
                            r.get::<_, i64>(6)?,
                            r.get::<_, i64>(7)?,
                            r.get::<_, String>(8)?,
                            r.get::<_, Option<String>>(9)?,
                            sha,
                            r.get::<_, Option<i64>>(11)?,
                            r.get::<_, Option<i64>>(12)?,
                            r.get::<_, String>(13)?,
                            r.get::<_, Option<String>>(14)?,
                            r.get::<_, Option<i64>>(15)?,
                            r.get::<_, Option<String>>(17)?,
                            r.get::<_, Option<i64>>(18)?,
                            r.get::<_, Option<String>>(19)?,
                        ])?;
                        tx.last_insert_rowid()
                    }
                    (None, None) => return invalid("nothing to restore"),
                };
                for kind in [Kind::Collection, Kind::Tag] {
                    for name in labels(kind, id)? {
                        let label = organize::ensure(tx, kind, &name)?;
                        organize::assign_in(tx, kind, label, &[new_id], true)?;
                    }
                }
                if r.get::<_, bool>(16)? {
                    tx.execute("UPDATE screenshots SET favorite = 1 WHERE id = ?1", [new_id])?;
                }
                Ok(())
            });
            if let (Err(_), Some(dest)) = (&saved, &copied) {
                let _ = std::fs::remove_file(dest); // the copy we just made
            }
            saved.map(|()| existing.is_none())
        })();
        match outcome {
            Ok(true) => report.done += 1,
            Ok(false) => report.skipped += 1,
            Err(e) => report.failed.push((filename, e.to_string())),
        }
        progress(n, total as usize);
    }
    restore_organisation(db, &src)?;
    Ok(report)
}

/// A temporary upgraded copy of a backup's database, next to the library and removed when dropped.
struct TempDb(PathBuf);

impl TempDb {
    fn copy_of(src: &Path, db: &Db) -> Result<Self> {
        let tmp = Self(db.path().with_extension("restore.db"));
        tmp.remove(); // left over from an interrupted restore
        std::fs::copy(src, &tmp.0)?;
        drop(Db::open(&tmp.0)?);
        Ok(tmp)
    }
    fn remove(&self) {
        for suffix in ["", "-wal", "-shm"] {
            let mut p = self.0.as_os_str().to_owned();
            p.push(suffix);
            let _ = std::fs::remove_file(p);
        }
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        self.remove();
    }
}

/// Adds the backup's collection colours, saved searches and rules where the library has none.
fn restore_organisation(db: &Db, src: &Connection) -> Result<()> {
    type Named = (String, String, Option<String>, Option<String>);
    let read = |sql: &str| -> Result<Vec<Named>> {
        let mut stmt = src.prepare(sql)?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    };
    let colors = read("SELECT name, color, NULL, NULL FROM collections WHERE color IS NOT NULL")?;
    let joined = "LEFT JOIN collections c ON c.id = x.collection_id LEFT JOIN tags t ON t.id = x.tag_id ORDER BY x.id";
    let saved = read(&format!("SELECT x.name, x.query, c.name, t.name FROM saved_searches x {joined}"))?;
    let rules = read(&format!("SELECT x.words, '', c.name, t.name FROM rules x {joined}"))?;
    db.write(|tx| {
        for (name, color, ..) in colors {
            tx.execute("UPDATE collections SET color = ?2 WHERE name = ?1 AND color IS NULL", params![name, color])?;
        }
        let id = |kind, name: Option<String>| name.map(|n| organize::ensure(tx, kind, &n)).transpose();
        for (name, query, collection, tag) in saved {
            tx.execute(
                "INSERT OR IGNORE INTO saved_searches (name, query, collection_id, tag_id) VALUES (?1, ?2, ?3, ?4)",
                params![name, query, id(Kind::Collection, collection)?, id(Kind::Tag, tag)?],
            )?;
        }
        for (words, _, collection, tag) in rules {
            if let Some(c) = id(Kind::Collection, collection)? {
                crate::rules::insert(tx, &words, Kind::Collection, c)?;
            } else if let Some(t) = id(Kind::Tag, tag)? {
                crate::rules::insert(tx, &words, Kind::Tag, t)?;
            }
        }
        Ok(())
    })
}

/// Copies originals into `folder`, adding a number where names collide.
pub fn export(db: &Db, ids: &[i64], folder: &Path, progress: OnProgress) -> Result<Report> {
    let mut report = Report { folder: folder.to_owned(), ..Default::default() };
    for (i, id) in ids.iter().enumerate() {
        let item = db.read(|c| {
            Ok(c.prepare_cached("SELECT file_path, filename FROM screenshots WHERE id = ?1")?
                .query_row([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .optional()?)
        })?;
        if let Some((path, name)) = item {
            let result = File::open(&path).map_err(Error::from).and_then(|mut src| {
                let (dest, mut out) = storage::claim_name(folder, &name)?;
                let copied = imaging::copy_hashed(&mut src, &mut out);
                if copied.is_err() {
                    let _ = std::fs::remove_file(dest);
                }
                copied
            });
            match result {
                Ok(_) => report.done += 1,
                Err(e) => report.failed.push((name, e.to_string())),
            }
        }
        progress(i + 1, ids.len());
    }
    Ok(report)
}

/// Moves managed images into `storage_dir`. Each original is removed only after its copy has been
/// verified and the library points at it, so stopping halfway loses nothing.
pub fn relocate(db: &Db, storage_dir: &Path, progress: OnProgress) -> Result<Report> {
    let files: Vec<Row> = all_files(db, "WHERE managed = 1")?
        .into_iter()
        .filter(|(_, path, _)| !Path::new(path).starts_with(storage_dir))
        .collect();
    let mut report = Report { folder: storage_dir.to_owned(), ..Default::default() };
    for (i, (id, path, sha)) in files.iter().enumerate() {
        let src = Path::new(path);
        let result = (|| -> Result<()> {
            let captured: i64 =
                db.read(|c| Ok(c.query_row("SELECT captured_at FROM screenshots WHERE id = ?1", [id], |r| r.get(0))?))?;
            let dir = storage::month_dir(storage_dir, captured);
            std::fs::create_dir_all(&dir)?;
            let part = dir.join(format!(".move-{id}.part"));
            let _ = std::fs::remove_file(&part); // left over from an interrupted move
            copy_verified(src, &part, Some(sha))?;
            let (dest, placeholder) = storage::claim_name(&dir, &label(path))?;
            drop(placeholder);
            std::fs::rename(&part, &dest)?;
            let updated = db.write(|tx| {
                Ok(tx.execute(
                    "UPDATE screenshots SET file_path = ?2, filename = ?3 WHERE id = ?1 AND file_path = ?4",
                    params![id, dest.to_string_lossy(), label(&dest.to_string_lossy()), path],
                )?)
            });
            match updated {
                Ok(1) => {
                    let _ = std::fs::remove_file(src);
                    Ok(())
                }
                other => {
                    let _ = std::fs::remove_file(&dest);
                    other.and_then(|_| invalid("it changed while being moved"))
                }
            }
        })();
        match result {
            Ok(()) => report.done += 1,
            Err(e) => report.failed.push((label(path), e.to_string())),
        }
        progress(i + 1, files.len());
    }
    Ok(report)
}
