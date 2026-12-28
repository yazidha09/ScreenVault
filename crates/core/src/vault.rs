//! The vault: screenshots kept encrypted and out of the library until the user takes them out again.
//!
//! A screenshot moved in leaves the `screenshots` table altogether, so that no search, gallery, paste
//! picker or count can show it. What it was (name, dates, text, labels) is kept encrypted in `vault`, its
//! picture and thumbnail as encrypted files in the vault's folder. A random key encrypts everything; the
//! password only unlocks that key, so changing the password is quick. Without the password nothing can be
//! read, by anyone, and there is no way to recover it.

use crate::crypto::{random_bytes, Key, KEY_LEN};
use crate::db::Db;
use crate::error::{invalid, Error, Result};
use crate::organize::{self, Kind};
use crate::{imaging, storage};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Rounds of SHA-256 for a password: about half a second, which is nothing to wait once, and a lot for
/// someone guessing.
const ROUNDS: u64 = 600_000;
pub const MIN_PASSWORD: usize = 6;
/// Where the header is kept, in the `settings` table.
const HEADER: &str = "vault";

#[derive(Serialize, Deserialize)]
struct Header {
    salt: String,
    rounds: u64,
    /// The key that encrypts everything, encrypted with the one made from the password.
    key: String,
}

/// What a locked screenshot was, encrypted with it.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    pub filename: String,
    pub captured_at: i64,
    pub imported_at: i64,
    pub width: u32,
    pub height: u32,
    pub file_size: i64,
    pub file_format: String,
    pub duration: Option<i64>,
    pub text: Option<String>,
    pub window_title: Option<String>,
    pub favorite: bool,
    pub tags: Vec<String>,
    pub collections: Vec<String>,
    #[serde(default)]
    pub page_url: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: String,
    pub added_at: i64,
    #[serde(flatten)]
    pub info: Info,
}

#[derive(Serialize, Default, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Moved {
    pub done: usize,
    /// File name and reason, for what stayed where it was.
    pub failed: Vec<(String, String)>,
    /// Readable copies elsewhere that are not ScreenVault's to remove: the user's own file that was
    /// added where it is, or the original a copy was made of. The user decides about them.
    pub originals: Vec<PathBuf>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Result<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return invalid("The vault is damaged.");
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| Error::Invalid("The vault is damaged.".into()))).collect()
}

fn header(db: &Db) -> Result<Option<Header>> {
    let json: Option<String> =
        db.read(|c| Ok(c.query_row("SELECT value FROM settings WHERE key = ?1", [HEADER], |r| r.get(0)).optional()?))?;
    Ok(json.and_then(|j| serde_json::from_str(&j).ok()))
}

fn write_header(db: &Db, key: &Key, password: &str) -> Result<()> {
    let salt = random_bytes(16)?;
    let wrapped = Key::from_password(password, &salt, ROUNDS)?.seal(&key.0)?;
    let header = Header { salt: hex(&salt), rounds: ROUNDS, key: hex(&wrapped) };
    let json = serde_json::to_string(&header).expect("plain data");
    db.write(|tx| {
        tx.execute("INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)", [HEADER, &json])?;
        Ok(())
    })
}

pub fn exists(db: &Db) -> Result<bool> {
    Ok(header(db)?.is_some())
}

pub fn count(db: &Db) -> Result<i64> {
    db.read(|c| Ok(c.query_row("SELECT count(*) FROM vault", [], |r| r.get(0))?))
}

/// Makes the vault, unlocked.
pub fn create(db: &Db, password: &str) -> Result<Key> {
    if exists(db)? {
        return invalid("There is a vault already.");
    }
    if password.chars().count() < MIN_PASSWORD {
        return invalid(format!("The password needs at least {MIN_PASSWORD} characters."));
    }
    let key = Key::random()?;
    write_header(db, &key, password)?;
    Ok(key)
}

pub fn unlock(db: &Db, password: &str) -> Result<Key> {
    let Some(h) = header(db)? else { return invalid("There is no vault yet.") };
    let wrapped = unhex(&h.key)?;
    let opened = Key::from_password(password, &unhex(&h.salt)?, h.rounds)?.open(&wrapped);
    let bytes = opened.map_err(|_| Error::Invalid("That is not the password.".into()))?;
    let key: [u8; KEY_LEN] = bytes.as_slice().try_into().map_err(|_| Error::Invalid("The vault is damaged.".into()))?;
    Ok(Key(key))
}

pub fn change_password(db: &Db, old: &str, new: &str) -> Result<()> {
    if new.chars().count() < MIN_PASSWORD {
        return invalid(format!("The password needs at least {MIN_PASSWORD} characters."));
    }
    let key = unlock(db, old)?;
    write_header(db, &key, new)
}

/// Only names that `lock` made: the vault never reads or writes anywhere else.
fn file_of(dir: &Path, id: &str, thumb: bool) -> Result<PathBuf> {
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return invalid("There is no such locked screenshot.");
    }
    Ok(dir.join(if thumb { format!("{id}.thumb.svv") } else { format!("{id}.svv") }))
}

/// Writes a new file completely, or not at all.
fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let part = path.with_extension("part");
    let written = (|| {
        let mut f = File::options().write(true).create_new(true).open(&part)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&part, path)?;
        Ok(())
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    written
}

/// Overwrites a readable file before removing it, so that its pictures are not simply left on the disk.
/// (A solid-state drive may still keep old copies of the blocks for a while; Windows offers nothing better.)
fn wipe(path: &Path) -> Result<()> {
    let len = std::fs::metadata(path)?.len();
    let mut f = File::options().write(true).open(path)?;
    let zeros = vec![0u8; 1 << 20];
    let mut left = len;
    while left > 0 {
        let n = left.min(zeros.len() as u64) as usize;
        f.write_all(&zeros[..n])?;
        left -= n as u64;
    }
    f.sync_all()?;
    drop(f);
    std::fs::remove_file(path)?;
    Ok(())
}

/// Moves screenshots into the vault. Each one leaves the library only once its encrypted copy has been
/// written and read back; then ScreenVault's own readable copy is wiped.
pub fn lock(db: &Db, key: &Key, dir: &Path, cache_dir: &Path, ids: &[i64]) -> Result<Moved> {
    std::fs::create_dir_all(dir)?;
    let mut report = Moved::default();
    for &id in ids {
        match lock_one(db, key, dir, cache_dir, id) {
            Ok(originals) => {
                report.done += 1;
                report.originals.extend(originals);
            }
            Err(Error::Missing(p)) => report.failed.push((label(&p), "The file is missing.".into())),
            Err(e) => {
                let name = db
                    .read(|c| Ok(c.query_row("SELECT filename FROM screenshots WHERE id = ?1", [id], |r| r.get(0)).optional()?))
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                report.failed.push((name, e.to_string()));
            }
        }
    }
    Ok(report)
}

fn label(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

type Row = (String, Info, bool, Option<String>);

fn lock_one(db: &Db, key: &Key, dir: &Path, cache_dir: &Path, id: i64) -> Result<Vec<PathBuf>> {
    let (path, info, managed, source): Row = db.read(|c| {
        let names = |kind: Kind| -> Result<Vec<String>> {
            let (link, col) = kind.link();
            let sql = format!("SELECT l.name FROM {link} x JOIN {} l ON l.id = x.{col} WHERE x.screenshot_id = ?1", kind.table());
            let mut stmt = c.prepare(&sql)?;
            let rows = stmt.query_map([id], |r| r.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        };
        let (tags, collections) = (names(Kind::Tag)?, names(Kind::Collection)?);
        Ok(c.query_row(
            "SELECT file_path, filename, captured_at, imported_at, width, height, file_size, file_format, duration,
                    ocr_text, window_title, favorite, managed, source_path, page_url
             FROM screenshots WHERE id = ?1",
            [id],
            |r| {
                let info = Info {
                    filename: r.get(1)?,
                    captured_at: r.get(2)?,
                    imported_at: r.get(3)?,
                    width: r.get(4)?,
                    height: r.get(5)?,
                    file_size: r.get(6)?,
                    file_format: r.get(7)?,
                    duration: r.get(8)?,
                    text: r.get(9)?,
                    window_title: r.get(10)?,
                    favorite: r.get(11)?,
                    tags: tags.clone(),
                    collections: collections.clone(),
                    page_url: r.get(14)?,
                };
                Ok((r.get(0)?, info, r.get(12)?, r.get(13)?))
            },
        )?)
    })?;
    let path = PathBuf::from(path);
    if !path.is_file() {
        return Err(Error::Missing(path));
    }
    let bytes = std::fs::read(&path)?;
    let thumbnail = match std::fs::read(storage::thumbnail_path(cache_dir, id)) {
        Ok(t) => t,
        Err(_) => imaging::thumbnail_jpeg(&imaging::decode(&path)?)?,
    };
    let vid = hex(&random_bytes(16)?);
    let (file, thumb) = (file_of(dir, &vid, false)?, file_of(dir, &vid, true)?);
    let stored = (|| -> Result<()> {
        write_new(&file, &key.seal(&bytes)?)?;
        write_new(&thumb, &key.seal(&thumbnail)?)?;
        // Read back: only what can be opened again counts as kept.
        if key.open(&std::fs::read(&file)?)? != bytes {
            return invalid("The locked copy does not match.");
        }
        let sealed = key.seal(&serde_json::to_vec(&info).expect("plain data"))?;
        db.write(|tx| {
            tx.execute("INSERT INTO vault (id, added_at, info) VALUES (?1, ?2, ?3)", params![vid, crate::now_ms(), sealed])?;
            // Its source is remembered as deleted, so that a watched folder does not bring it back.
            tx.execute("DELETE FROM screenshots WHERE id = ?1", [id])?;
            Ok(())
        })
    })();
    if let Err(e) = stored {
        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_file(&thumb);
        return Err(e);
    }
    let _ = std::fs::remove_file(storage::thumbnail_path(cache_dir, id));
    let mut originals = Vec::new();
    if managed {
        if let Err(e) = wipe(&path) {
            eprintln!("could not wipe {}: {e}", path.display());
            originals.push(path.clone());
        }
    } else {
        originals.push(path.clone());
    }
    if let Some(source) = source.map(PathBuf::from).filter(|s| *s != path && s.is_file()) {
        originals.push(source);
    }
    Ok(originals)
}

/// Everything in the vault, newest first.
pub fn list(db: &Db, key: &Key) -> Result<Vec<Entry>> {
    let rows: Vec<(String, i64, Vec<u8>)> = db.read(|c| {
        let mut stmt = c.prepare("SELECT id, added_at, info FROM vault")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })?;
    let mut entries = Vec::with_capacity(rows.len());
    for (id, added_at, sealed) in rows {
        let info: Info = serde_json::from_slice(&key.open(&sealed)?).map_err(|_| Error::Invalid("The vault is damaged.".into()))?;
        entries.push(Entry { id, added_at, info });
    }
    entries.sort_by(|a, b| b.info.captured_at.cmp(&a.info.captured_at).then(b.added_at.cmp(&a.added_at)));
    Ok(entries)
}

/// The picture of a locked screenshot, or its thumbnail, in memory only.
pub fn read(key: &Key, dir: &Path, id: &str, thumb: bool) -> Result<Vec<u8>> {
    key.open(&std::fs::read(file_of(dir, id, thumb)?)?)
}

fn info_of(db: &Db, key: &Key, id: &str) -> Result<Info> {
    let sealed: Option<Vec<u8>> =
        db.read(|c| Ok(c.query_row("SELECT info FROM vault WHERE id = ?1", [id], |r| r.get(0)).optional()?))?;
    let Some(sealed) = sealed else { return invalid("There is no such locked screenshot.") };
    serde_json::from_slice(&key.open(&sealed)?).map_err(|_| Error::Invalid("The vault is damaged.".into()))
}

/// Takes screenshots out of the vault, back into the library as they were, with their labels. The
/// encrypted copy goes only once the readable one is in place. The pipeline makes their thumbnails anew.
pub fn take_out(db: &Db, key: &Key, dir: &Path, storage_dir: &Path, ids: &[String]) -> Result<Moved> {
    let mut report = Moved::default();
    for id in ids {
        match take_out_one(db, key, dir, storage_dir, id) {
            Ok(()) => report.done += 1,
            Err(e) => report.failed.push((info_of(db, key, id).map(|i| i.filename).unwrap_or_default(), e.to_string())),
        }
    }
    Ok(report)
}

fn take_out_one(db: &Db, key: &Key, dir: &Path, storage_dir: &Path, id: &str) -> Result<()> {
    let info = info_of(db, key, id)?;
    let bytes = read(key, dir, id, false)?;
    let folder = storage::month_dir(storage_dir, info.captured_at);
    let (dest, placeholder) = storage::claim_name(&folder, &info.filename)?;
    drop(placeholder);
    let part = dest.with_extension("part");
    let written = (|| -> Result<[u8; 32]> {
        let mut f = File::create(&part)?;
        let (sha, _) = imaging::copy_hashed(&mut bytes.as_slice(), &mut f)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&part, &dest)?;
        Ok(sha)
    })();
    let sha = match written {
        Ok(sha) => sha,
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            let _ = std::fs::remove_file(&dest);
            return Err(e);
        }
    };
    let filename = dest.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let saved = db.write(|tx| {
        tx.execute(
            "INSERT INTO screenshots (file_path, filename, captured_at, imported_at, width, height, file_size, file_format,
                 sha256, managed, ocr_text, text_edited, window_title, duration, favorite, processing_status, page_url)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 1, ?10, 2, ?11, ?12, ?13, 'pending', ?14)",
            params![
                dest.to_string_lossy(),
                filename,
                info.captured_at,
                info.imported_at,
                info.width,
                info.height,
                bytes.len() as i64,
                info.file_format,
                sha,
                info.text,
                info.window_title,
                info.duration,
                info.favorite,
                info.page_url,
            ],
        )?;
        let shot = tx.last_insert_rowid();
        for (kind, names) in [(Kind::Tag, &info.tags), (Kind::Collection, &info.collections)] {
            for name in names {
                let label = organize::ensure(tx, kind, name)?;
                organize::assign_in(tx, kind, label, &[shot], true)?;
            }
        }
        tx.execute("DELETE FROM vault WHERE id = ?1", [id])?;
        Ok(())
    });
    if let Err(e) = saved {
        let _ = std::fs::remove_file(&dest);
        return Err(e);
    }
    let _ = std::fs::remove_file(file_of(dir, id, false)?);
    let _ = std::fs::remove_file(file_of(dir, id, true)?);
    Ok(())
}

/// Deletes locked screenshots for good. Encrypted as they are, they need no Recycle Bin: nobody could look
/// at them there.
pub fn delete(db: &Db, dir: &Path, ids: &[String]) -> Result<usize> {
    let mut gone = 0;
    for id in ids {
        let (file, thumb) = (file_of(dir, id, false)?, file_of(dir, id, true)?);
        let rows = db.write(|tx| Ok(tx.execute("DELETE FROM vault WHERE id = ?1", [id])?))?;
        let _ = std::fs::remove_file(file);
        let _ = std::fs::remove_file(thumb);
        gone += rows;
    }
    Ok(gone)
}

/// Puts the vault's encrypted files into a backup, as they are: the backup's database already has the rest.
/// Returns how many were copied.
pub fn back_up(dir: &Path, backup: &Path) -> Result<usize> {
    let Ok(files) = std::fs::read_dir(dir) else { return Ok(0) };
    let into = backup.join("vault");
    let mut n = 0;
    for f in files.flatten().filter(|f| f.path().extension().is_some_and(|e| e == "svv")) {
        std::fs::create_dir_all(&into)?;
        std::fs::copy(f.path(), into.join(f.file_name()))?;
        n += usize::from(!f.file_name().to_string_lossy().ends_with(".thumb.svv"));
    }
    Ok(n)
}

/// Brings back the locked screenshots of a backup, if the vault here is the same one, or if there is none
/// yet (then it becomes the backup's, with the backup's password). Another vault's entries cannot be opened
/// with this one's key: they are left out and counted. Returns (brought back, left out).
pub fn restore(db: &Db, dir: &Path, backup: &Path) -> Result<(usize, usize)> {
    let src = rusqlite::Connection::open_with_flags(backup.join("library.db"), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let theirs: Option<String> = src.query_row("SELECT value FROM settings WHERE key = ?1", [HEADER], |r| r.get(0)).optional()?;
    let Some(theirs) = theirs else { return Ok((0, 0)) };
    // Older backups have no such table.
    let rows: Vec<(String, i64, Vec<u8>)> = match src.prepare("SELECT id, added_at, info FROM vault") {
        Ok(mut stmt) => stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?,
        Err(_) => return Ok((0, 0)),
    };
    let ours: Option<String> =
        db.read(|c| Ok(c.query_row("SELECT value FROM settings WHERE key = ?1", [HEADER], |r| r.get(0)).optional()?))?;
    if ours.as_ref().is_some_and(|o| *o != theirs) {
        return Ok((0, rows.len()));
    }
    std::fs::create_dir_all(dir)?;
    let (mut back, mut here) = (0, 0);
    for (id, added_at, info) in &rows {
        let (file, thumb) = (file_of(dir, id, false)?, file_of(dir, id, true)?);
        if file.exists() {
            here += 1;
            continue;
        }
        let from = backup.join("vault");
        let copied = std::fs::copy(from.join(file.file_name().unwrap_or_default()), &file)
            .and_then(|_| std::fs::copy(from.join(thumb.file_name().unwrap_or_default()), &thumb));
        if copied.is_err() {
            let _ = std::fs::remove_file(&file);
            continue;
        }
        db.write(|tx| {
            tx.execute("INSERT OR IGNORE INTO settings (key, value) VALUES (?1, ?2)", [HEADER, &theirs])?;
            tx.execute("INSERT OR IGNORE INTO vault (id, added_at, info) VALUES (?1, ?2, ?3)", params![id, added_at, info])?;
            Ok(())
        })?;
        back += 1;
    }
    Ok((back, rows.len() - back - here))
}

/// Deletes readable originals the user chose to delete after locking their copies. Callers pass only paths
/// that `lock` returned in `Moved::originals`, whose content is safely in the vault.
pub fn wipe_originals(paths: &[PathBuf]) -> Vec<(String, String)> {
    let mut failed = Vec::new();
    for p in paths {
        if let Err(e) = wipe(p) {
            failed.push((label(p), e.to_string()));
        }
    }
    failed
}
