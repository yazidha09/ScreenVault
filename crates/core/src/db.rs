//! SQLite access: one writer, a small pool of readers (WAL lets them run concurrently).

use crate::error::{invalid, Result};
use rusqlite::{functions::FunctionFlags, Connection, OpenFlags, Transaction, TransactionBehavior};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/0001_init.sql"),
    include_str!("../migrations/0002_text_edited.sql"),
    include_str!("../migrations/0003_words.sql"),
    include_str!("../migrations/0004_personal.sql"),
    include_str!("../migrations/0005_windows.sql"),
    include_str!("../migrations/0006_pictures.sql"),
    include_str!("../migrations/0007_vault.sql"),
    include_str!("../migrations/0008_pages.sql"),
];
const MAX_IDLE_READERS: usize = 6;

pub struct Db {
    path: PathBuf,
    writer: Mutex<Connection>,
    readers: Mutex<Vec<Connection>>,
    version: AtomicU64,
}

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut writer = Connection::open(path)?;
        writer.pragma_update(None, "journal_mode", "WAL")?;
        configure(&writer)?;
        migrate(&mut writer)?;
        Ok(Self {
            path: path.to_owned(),
            writer: Mutex::new(writer),
            readers: Mutex::new(Vec::new()),
            version: AtomicU64::new(0),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Changes after every committed write; lets readers know when cached results are stale.
    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }

    pub fn read<T>(&self, f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        let pooled = lock(&self.readers).pop();
        let mut conn = match pooled {
            Some(c) => c,
            None => {
                let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
                let c = Connection::open_with_flags(&self.path, flags)?;
                configure(&c)?;
                c
            }
        };
        let out = f(&mut conn);
        let mut pool = lock(&self.readers);
        if pool.len() < MAX_IDLE_READERS {
            pool.push(conn);
        }
        out
    }

    /// Runs `f` in a transaction that is rolled back unless it returns `Ok`.
    pub fn write<T>(&self, f: impl FnOnce(&Transaction) -> Result<T>) -> Result<T> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let out = f(&tx)?;
        tx.commit()?;
        self.version.fetch_add(1, Ordering::AcqRel);
        Ok(out)
    }

    /// Gives back memory that is only useful while someone is searching and browsing.
    pub fn rest(&self) {
        lock(&self.readers).clear();
        let _ = lock(&self.writer).execute_batch("PRAGMA shrink_memory");
    }

    /// Folds accumulated full-text segments together and refreshes planner statistics.
    pub fn optimize(&self) -> Result<()> {
        let conn = lock(&self.writer);
        conn.execute_batch("INSERT INTO search (search, rank) VALUES ('merge', 2000); PRAGMA optimize;")?;
        Ok(())
    }

    /// Writes a consistent single-file copy of the live database. Fails if `dest` exists.
    pub fn snapshot(&self, dest: &Path) -> Result<()> {
        self.read(|c| {
            c.execute("VACUUM INTO ?1", [dest.to_string_lossy()])?;
            Ok(())
        })
    }
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panicking worker must not take the whole library down with it.
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn configure(c: &Connection) -> Result<()> {
    c.busy_timeout(std::time::Duration::from_secs(10))?;
    c.execute_batch(
        "PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON; PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -16000; PRAGMA mmap_size = 268435456;",
    )?;
    c.set_prepared_statement_cache_capacity(64);
    rusqlite::vtab::array::load_module(c)?;
    let flags =
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC | FunctionFlags::SQLITE_INNOCUOUS;
    c.create_scalar_function("sv_index", 1, flags, |ctx| {
        Ok(ctx.get::<Option<String>>(0)?.map(|t| crate::search::index_text(&t)))
    })?;
    c.create_scalar_function("sv_words", 1, flags, |ctx| Ok(crate::fuzzy::words_json(&ctx.get::<String>(0)?)))?;
    Ok(())
}

fn migrate(c: &mut Connection) -> Result<()> {
    let current: usize = c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? as usize;
    if current > MIGRATIONS.len() {
        return invalid("This library was created by a newer version of ScreenVault.");
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current) {
        let tx = c.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", (i + 1) as i64)?;
        tx.commit()?;
    }
    Ok(())
}
