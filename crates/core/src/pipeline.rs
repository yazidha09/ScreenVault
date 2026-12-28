//! Background processing.
//!
//! import (1 thread) -> image stage (decode, thumbnail, hashes) -> OCR stage -> look stage (QR codes
//! and, once its model is there, what the picture shows)
//!
//! Progress lives in `screenshots.processing_status`, not in memory: each stage has a dispatcher
//! that feeds a small bounded queue from the database. An interrupted run therefore resumes by
//! itself, and a million queued images cost no RAM. Idle threads block; nothing polls.

use crate::db::{lock, Db};
use crate::error::{invalid, Error, Result};
use crate::library::NewScreenshot;
use crate::pictures::Pictures;
use crate::settings::{ImportMode, Settings};
use crate::{document, facts, imaging, library, ocr, organize, storage};
use crossbeam_channel::{bounded, Receiver, RecvTimeoutError, Sender};
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

const COALESCE: Duration = Duration::from_millis(200);
const MAX_REPORTED_FAILURES: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Origin {
    /// The user picked or dropped these files.
    User,
    /// Found in a watched folder.
    Watch,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSummary {
    pub origin: Origin,
    pub imported: u64,
    pub skipped: u64,
    pub failed: u64,
    /// File name and reason, capped.
    pub failures: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub import_found: u64,
    pub import_done: u64,
    pub pending_images: i64,
    pub pending_ocr: i64,
    /// Pictures whose content has not been studied yet.
    pub pending_looks: i64,
    pub paused: bool,
}

#[derive(Debug, Clone)]
pub enum Event {
    Progress(Progress),
    /// These items have new data (thumbnail, text, status).
    ItemsChanged(Vec<i64>),
    /// Items were added.
    ItemsAdded,
    ImportFinished(ImportSummary),
}

type Sink = Box<dyn Fn(Event) + Send + Sync>;

/// What a capture shows, as far as Windows can tell.
#[derive(Debug, Clone)]
pub struct CapturedFrom {
    /// Title of the window; kept with the image and searchable.
    pub title: String,
    pub tag: Option<CaptureTag>,
    /// The web address a browser window showed.
    pub page: Option<String>,
}

#[derive(Debug, Clone)]
pub enum CaptureTag {
    /// The tag that stands for this program, even if it has been renamed since.
    Program(String),
    Name(String),
}

enum Outcome {
    Imported,
    Skipped,
}

struct Batch {
    inner: Arc<Inner>,
    origin: Origin,
    roots: Vec<PathBuf>,
    imported: AtomicU64,
    skipped: AtomicU64,
    failed: AtomicU64,
    failures: Mutex<Vec<(String, String)>>,
}

impl Batch {
    fn fail(&self, path: &Path, error: impl std::fmt::Display) {
        self.failed.fetch_add(1, Relaxed);
        let mut list = lock(&self.failures);
        if list.len() < MAX_REPORTED_FAILURES {
            let name = path.file_name().unwrap_or(path.as_os_str());
            list.push((name.to_string_lossy().into_owned(), error.to_string()));
        }
    }
}

/// The last job holding the batch is done: every file has been dealt with.
impl Drop for Batch {
    fn drop(&mut self) {
        let _ = self.inner.db.write(|tx| {
            let mut stmt = tx.prepare_cached("DELETE FROM pending_imports WHERE path = ?1")?;
            for r in &self.roots {
                stmt.execute([r.to_string_lossy()])?;
            }
            Ok(())
        });
        if self.inner.active_batches.fetch_sub(1, Relaxed) == 1 {
            self.inner.import_found.store(0, Relaxed);
            self.inner.import_done.store(0, Relaxed);
        }
        self.inner.touch();
        (self.inner.sink)(Event::ImportFinished(ImportSummary {
            origin: self.origin,
            imported: self.imported.load(Relaxed),
            skipped: self.skipped.load(Relaxed),
            failed: self.failed.load(Relaxed),
            failures: std::mem::take(&mut lock(&self.failures)),
        }));
    }
}

struct Job {
    path: PathBuf,
    batch: Arc<Batch>,
}

#[derive(Clone, Copy, PartialEq)]
enum Work {
    Analyze,
    Read,
    Look,
}

struct Stage {
    wake: Sender<()>,
    /// Dispatched but not finished. Ids whose result could not be saved stay here until restart,
    /// so a broken disk cannot cause an endless retry loop.
    in_flight: Mutex<HashSet<i64>>,
}

struct Inner {
    db: Arc<Db>,
    settings: RwLock<Settings>,
    sink: Sink,
    imports: Sender<Job>,
    image: Stage,
    ocr: Stage,
    look: Stage,
    pictures: Option<Arc<Pictures>>,
    paused: AtomicBool,
    /// `begin` has been called; until then nothing is processed.
    begun: AtomicBool,
    import_found: AtomicU64,
    import_done: AtomicU64,
    active_batches: AtomicU64,
    changed: Mutex<HashSet<i64>>,
    added: AtomicBool,
    notify: Sender<()>,
    last_capture: Mutex<Option<(Instant, [u8; 32])>>,
}

#[derive(Clone)]
pub struct Pipeline(Arc<Inner>);

impl Pipeline {
    pub fn start(db: Arc<Db>, settings: Settings, sink: Sink) -> Result<Self> {
        let pipeline = Self::with_pictures(db, settings, sink, None)?;
        pipeline.begin();
        Ok(pipeline)
    }

    /// Also studies what pictures show. Nothing is processed before `begin` is called.
    pub fn with_pictures(
        db: Arc<Db>,
        settings: Settings,
        sink: Sink,
        pictures: Option<Arc<Pictures>>,
    ) -> Result<Self> {
        if let Some(p) = &pictures {
            p.set_enabled(settings.picture_search);
            p.set_french(settings.interface_language() == "fr");
        }
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        let (imports, import_rx) = bounded(256);
        let (notify, notify_rx) = bounded(1);
        let (image_wake, image_wake_rx) = bounded(1);
        let (ocr_wake, ocr_wake_rx) = bounded(1);
        let (look_wake, look_wake_rx) = bounded(1);
        let stage = |wake| Stage { wake, in_flight: Mutex::default() };
        let inner = Arc::new(Inner {
            db,
            settings: RwLock::new(settings),
            sink,
            imports,
            image: stage(image_wake),
            ocr: stage(ocr_wake),
            look: stage(look_wake),
            pictures,
            paused: AtomicBool::new(false),
            begun: AtomicBool::new(false),
            import_found: AtomicU64::new(0),
            import_done: AtomicU64::new(0),
            active_batches: AtomicU64::new(0),
            changed: Mutex::default(),
            added: AtomicBool::new(false),
            notify,
            last_capture: Mutex::new(None),
        });
        // Leaves most of the machine to whatever the user is actually doing.
        let image_workers = (cores / 4).clamp(1, 4);
        let ocr_workers = (cores / 4).clamp(1, 3);

        let i = inner.clone();
        spawn("import", move || i.import_loop(&import_rx))?;
        let i = inner.clone();
        spawn("events", move || i.event_loop(&notify_rx))?;
        for (wake_rx, workers, kind) in [
            (image_wake_rx, image_workers, Work::Analyze),
            (ocr_wake_rx, ocr_workers, Work::Read),
            (look_wake_rx, 1, Work::Look),
        ] {
            let (work_tx, work_rx) = bounded::<i64>(workers * 2);
            let i = inner.clone();
            spawn("dispatch", move || i.dispatch_loop(kind, &wake_rx, &work_tx))?;
            for _ in 0..workers {
                let (i, rx) = (inner.clone(), work_rx.clone());
                spawn("worker", move || i.work_loop(kind, &rx))?;
            }
        }
        let pipeline = Self(inner);
        if pipeline.settings().ocr_enabled {
            library::queue_outdated_ocr(&pipeline.0.db)?;
        }
        Ok(pipeline)
    }

    /// Starts with what is left to do. Only the first call has an effect.
    pub fn begin(&self) {
        if self.0.begun.swap(true, Relaxed) {
            return;
        }
        self.wake();
        if let Err(e) = self.resume_imports() {
            eprintln!("unfinished imports could not be resumed: {e}");
        }
    }

    /// Looks for queued work; call after changing `processing_status` elsewhere.
    pub fn wake(&self) {
        let _ = self.0.image.wake.try_send(());
        let _ = self.0.ocr.wake.try_send(());
        let _ = self.0.look.wake.try_send(());
        self.0.touch();
    }

    pub fn settings(&self) -> Settings {
        self.0.settings()
    }

    pub fn update_settings(&self, new: Settings) -> Result<()> {
        new.save(&self.0.db)?;
        if !new.ocr_enabled {
            self.0.db.write(|tx| {
                tx.execute("UPDATE screenshots SET processing_status = 'done' WHERE processing_status = 'ocr'", [])?;
                Ok(())
            })?;
        }
        if let Some(p) = &self.0.pictures {
            p.set_enabled(new.picture_search);
            p.set_french(new.interface_language() == "fr");
        }
        *self.0.settings.write().unwrap_or_else(|e| e.into_inner()) = new;
        self.wake();
        Ok(())
    }

    pub fn set_paused(&self, paused: bool) {
        self.0.paused.store(paused, Relaxed);
        self.wake();
    }

    pub fn progress(&self) -> Result<Progress> {
        self.0.progress()
    }

    /// Imports files and folders in the background. Unfinished imports resume on the next start.
    pub fn import(&self, paths: Vec<PathBuf>, origin: Origin) -> Result<()> {
        let mut roots = Vec::new();
        for p in paths {
            roots.push(std::path::absolute(p)?);
        }
        self.0.db.write(|tx| {
            let mut stmt = tx.prepare_cached("INSERT OR IGNORE INTO pending_imports (path) VALUES (?1)")?;
            for r in &roots {
                stmt.execute([r.to_string_lossy()])?;
            }
            Ok(())
        })?;
        self.start_batch(roots, origin)
    }

    fn resume_imports(&self) -> Result<()> {
        let roots: Vec<PathBuf> = self.0.db.read(|c| {
            let mut stmt = c.prepare("SELECT path FROM pending_imports")?;
            let rows = stmt.query_map([], |r| Ok(PathBuf::from(r.get::<_, String>(0)?)))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        if roots.is_empty() {
            return Ok(());
        }
        self.start_batch(roots, Origin::Watch)
    }

    fn start_batch(&self, roots: Vec<PathBuf>, origin: Origin) -> Result<()> {
        self.0.active_batches.fetch_add(1, Relaxed);
        let batch = Arc::new(Batch {
            inner: self.0.clone(),
            origin,
            roots,
            imported: AtomicU64::new(0),
            skipped: AtomicU64::new(0),
            failed: AtomicU64::new(0),
            failures: Mutex::default(),
        });
        spawn("scan", move || {
            for root in &batch.roots {
                scan(&batch, root, true);
            }
        })
    }

    /// Saves pixels from a screen capture or the clipboard as a new screenshot.
    pub fn add_image(
        &self,
        rgba: Vec<u8>,
        width: u32,
        height: u32,
        name_prefix: &str,
        from: Option<&CapturedFrom>,
    ) -> Result<i64> {
        let digest = imaging::pixel_digest(&rgba, width, height);
        *lock(&self.0.last_capture) = Some((Instant::now(), digest));
        let img = imaging::from_rgba(rgba, width, height)?;
        let mut png = Vec::new();
        img.write_with_encoder(image::codecs::png::PngEncoder::new(&mut png))?;

        let now = crate::now_ms();
        let name = format!("{name_prefix} {}.png", chrono::Local::now().format("%Y-%m-%d %H%M%S"));
        let dir = storage::month_dir(&self.0.settings().storage_dir, now);
        let stored = self.0.store(&dir, &name, &mut png.as_slice())?;
        let shot = NewScreenshot {
            filename: file_name(&stored.path),
            file_path: stored.path,
            captured_at: now,
            file_size: stored.size,
            file_format: "png".into(),
            sha256: stored.sha256,
            managed: true,
            source_path: None,
            source_mtime: None,
            window_title: from.map(|f| f.title.clone()).filter(|t| !t.is_empty()),
            duration: None,
            page_url: from.and_then(|f| f.page.clone()),
        };
        let tag = from.and_then(|f| f.tag.as_ref());
        self.0.register(shot, |tx, id| tag.map_or(Ok(()), |t| organize::tag_capture(tx, id, t)))
    }

    /// Adds a finished recording, `mp4` or `gif`, and removes the file it was recorded to.
    pub fn add_recording(&self, file: &Path, duration: i64, from: Option<&CapturedFrom>) -> Result<i64> {
        let format = match file.extension().and_then(|e| e.to_str()) {
            Some("gif") => "gif",
            _ => "mp4",
        };
        let now = crate::now_ms();
        let name = format!("Recording {}.{format}", chrono::Local::now().format("%Y-%m-%d %H%M%S"));
        let dir = storage::month_dir(&self.0.settings().storage_dir, now);
        let stored = self.0.store(&dir, &name, &mut File::open(file)?)?;
        let shot = NewScreenshot {
            filename: file_name(&stored.path),
            file_path: stored.path,
            captured_at: now - duration,
            file_size: stored.size,
            file_format: format.into(),
            sha256: stored.sha256,
            managed: true,
            source_path: None,
            source_mtime: None,
            window_title: from.map(|f| f.title.clone()).filter(|t| !t.is_empty()),
            duration: Some(duration),
            page_url: from.and_then(|f| f.page.clone()),
        };
        let tag = from.and_then(|f| f.tag.as_ref());
        let id = self.0.register(shot, |tx, id| tag.map_or(Ok(()), |t| organize::tag_capture(tx, id, t)))?;
        let _ = std::fs::remove_file(file); // a copy is in the library now
        Ok(id)
    }

    /// Saves a picture made from another one next to it, with the same collections and tags.
    pub fn add_edited(&self, rgba: Vec<u8>, width: u32, height: u32, original: i64) -> Result<i64> {
        let (filename, captured_at, title, page) = self.0.db.read(|c| {
            Ok(c.query_row(
                "SELECT filename, captured_at, window_title, page_url FROM screenshots WHERE id = ?1",
                [original],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?)),
            )?)
        })?;
        let mut png = Vec::new();
        imaging::from_rgba(rgba, width, height)?.write_with_encoder(image::codecs::png::PngEncoder::new(&mut png))?;
        let stem = Path::new(&filename).file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let stem = stem.split(" (edited)").next().unwrap_or(&stem);
        let dir = storage::month_dir(&self.0.settings().storage_dir, captured_at);
        let stored = self.0.store(&dir, &format!("{stem} (edited).png"), &mut png.as_slice())?;
        let shot = NewScreenshot {
            filename: file_name(&stored.path),
            file_path: stored.path,
            captured_at: captured_at + 1, // right after the original
            file_size: stored.size,
            file_format: "png".into(),
            sha256: stored.sha256,
            managed: true,
            source_path: None,
            source_mtime: None,
            window_title: title,
            duration: None,
            page_url: page,
        };
        self.0.register(shot, |tx, id| same_labels(tx, id, original))
    }

    /// Adds the part of a recording that was kept (see `video::trim`), next to the original, with its
    /// collections and tags, and removes the file it was written to. The original stays as it is.
    pub fn add_trimmed(&self, file: &Path, duration: i64, original: i64) -> Result<i64> {
        type Original = (String, i64, Option<String>, String, Option<String>);
        let (filename, captured_at, title, format, page): Original = self.0.db.read(|c| {
            Ok(c.query_row(
                "SELECT filename, captured_at, window_title, file_format, page_url FROM screenshots WHERE id = ?1",
                [original],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )?)
        })?;
        let stem = Path::new(&filename).file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let stem = stem.split(" (trimmed)").next().unwrap_or(&stem);
        let dir = storage::month_dir(&self.0.settings().storage_dir, captured_at);
        let stored = self.0.store(&dir, &format!("{stem} (trimmed).{format}"), &mut File::open(file)?)?;
        let shot = NewScreenshot {
            filename: file_name(&stored.path),
            file_path: stored.path,
            captured_at: captured_at + 1,
            file_size: stored.size,
            file_format: format,
            sha256: stored.sha256,
            managed: true,
            source_path: None,
            source_mtime: None,
            window_title: title,
            duration: Some(duration),
            page_url: page,
        };
        let id = self.0.register(shot, |tx, id| same_labels(tx, id, original))?;
        let _ = std::fs::remove_file(file); // a copy is in the library now
        Ok(id)
    }
}

/// Gives `id` the collections and tags of `original`.
fn same_labels(tx: &rusqlite::Transaction, id: i64, original: i64) -> Result<()> {
    for (link, label) in [("screenshot_tags", "tag_id"), ("screenshot_collections", "collection_id")] {
        let sql = format!("INSERT OR IGNORE INTO {link} (screenshot_id, {label}) SELECT ?1, {label} FROM {link} WHERE screenshot_id = ?2");
        tx.execute(&sql, [id, original])?;
    }
    Ok(())
}

struct Stored {
    path: PathBuf,
    sha256: [u8; 32],
    size: u64,
}

impl Inner {
    fn settings(&self) -> Settings {
        self.settings.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn stage(&self, kind: Work) -> &Stage {
        match kind {
            Work::Analyze => &self.image,
            Work::Read => &self.ocr,
            Work::Look => &self.look,
        }
    }

    /// How far pictures can be studied at the moment, see `screenshots.looked`.
    fn look_goal(&self) -> i64 {
        if self.pictures.as_ref().is_some_and(|p| p.is_active()) { 3 } else { 1 }
    }

    fn touch(&self) {
        let _ = self.notify.try_send(());
    }

    // ------------------------------------------------------------ import

    fn import_loop(&self, rx: &Receiver<Job>) {
        for job in rx {
            let Job { path, batch } = job;
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.import_file(&path, batch.origin)
            }));
            match result {
                Ok(Ok(Outcome::Imported)) => drop(batch.imported.fetch_add(1, Relaxed)),
                Ok(Ok(Outcome::Skipped)) => drop(batch.skipped.fetch_add(1, Relaxed)),
                Ok(Err(e)) => batch.fail(&path, e),
                Err(_) => batch.fail(&path, "unexpected error"),
            }
            self.import_done.fetch_add(1, Relaxed);
            self.touch();
        }
    }

    fn import_file(&self, path: &Path, origin: Origin) -> Result<Outcome> {
        if origin == Origin::Watch && path.starts_with(self.settings().cache_dir) {
            return Ok(Outcome::Skipped); // our own thumbnails, inside a watched folder
        }
        let meta = std::fs::metadata(path)?;
        if origin == Origin::Watch && storage::is_cloud_only(&meta) {
            return Ok(Outcome::Skipped); // never trigger downloads the user did not ask for
        }
        let mtime = storage::system_time_ms(meta.modified()?);
        let key = path.to_string_lossy();
        let skip = self.db.read(|c| {
            Ok(c.prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM screenshots WHERE file_path = ?1)
                     OR EXISTS (SELECT 1 FROM screenshots WHERE source_path = ?1 AND source_mtime = ?2)
                     OR (?3 AND EXISTS (SELECT 1 FROM forgotten_sources WHERE source_path = ?1 AND source_mtime = ?2))",
            )?
            .query_row(params![key, mtime, origin == Origin::Watch], |r| r.get::<_, bool>(0))?)
        })?;
        if skip {
            return Ok(Outcome::Skipped);
        }

        let mut file = File::open(path)?;
        let mut header = Vec::with_capacity(64);
        (&mut file).take(64).read_to_end(&mut header)?;
        let Some(format) = imaging::sniff(&header) else {
            return invalid("not a supported image");
        };
        if origin == Origin::Watch && format != "pdf" && self.is_last_capture(path) {
            return Ok(Outcome::Skipped);
        }

        let name = file_name(path);
        let created = meta.created().map_or(mtime, storage::system_time_ms);
        let captured_at = storage::date_from_name(&name).unwrap_or(mtime.min(created));
        let settings = self.settings();
        let in_storage = path.starts_with(&settings.storage_dir);
        // Documents are searched where they are: they are not screenshots, and copies would double their size.
        let copy = settings.import_mode == ImportMode::Copy && !in_storage && format != "pdf";
        let stored = if copy {
            let dir = storage::month_dir(&settings.storage_dir, captured_at);
            self.store(&dir, &name, &mut header.as_slice().chain(file))?
        } else {
            drop(file);
            let (sha256, size) = imaging::hash_file(path)?;
            Stored { path: path.to_owned(), sha256, size }
        };
        let discard = || {
            if copy {
                let _ = std::fs::remove_file(&stored.path); // the copy we just made, not the source
            }
        };
        if settings.skip_exact_duplicates && self.known_content(&stored.sha256)? {
            discard();
            return Ok(Outcome::Skipped);
        }
        let shot = NewScreenshot {
            file_path: stored.path.clone(),
            filename: if copy { file_name(&stored.path) } else { name },
            captured_at,
            file_size: stored.size,
            file_format: format.into(),
            sha256: stored.sha256,
            managed: copy || in_storage,
            source_path: Some(path.to_owned()),
            source_mtime: Some(mtime),
            window_title: None,
            duration: None,
            page_url: None,
        };
        let id = self.register(shot, |_, _| Ok(()));
        if id.is_err() {
            discard();
        }
        id.map(|_| Outcome::Imported)
    }

    fn known_content(&self, sha: &[u8; 32]) -> Result<bool> {
        self.db.read(|c| {
            Ok(c.prepare_cached("SELECT EXISTS (SELECT 1 FROM screenshots WHERE sha256 = ?1)")?
                .query_row([sha], |r| r.get(0))?)
        })
    }

    /// Windows may save its own file for a capture we already took from the clipboard.
    fn is_last_capture(&self, path: &Path) -> bool {
        let Some((at, digest)) = *lock(&self.last_capture) else { return false };
        if at.elapsed() > Duration::from_secs(60) {
            return false;
        }
        imaging::decode(path)
            .map(|i| imaging::pixel_digest(i.to_rgba8().as_raw(), i.width(), i.height()) == digest)
            .unwrap_or(false)
    }

    /// Writes `data` to `dir/name` under a free name. The file appears there only once complete.
    fn store(&self, dir: &Path, name: &str, data: &mut impl Read) -> Result<Stored> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        std::fs::create_dir_all(dir)?;
        let part = dir.join(format!(".{}-{}.part", std::process::id(), SEQ.fetch_add(1, Relaxed)));
        let written = (|| {
            let mut out = File::create(&part)?;
            let hashed = imaging::copy_hashed(data, &mut out)?;
            out.sync_data()?;
            drop(out);
            let (path, placeholder) = storage::claim_name(dir, name)?;
            drop(placeholder);
            std::fs::rename(&part, &path)?;
            Ok(Stored { path, sha256: hashed.0, size: hashed.1 })
        })();
        if written.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        written
    }

    /// Adds a screenshot. `also` runs in the same transaction, so nobody ever sees one without the other.
    fn register(
        &self,
        shot: NewScreenshot,
        also: impl FnOnce(&rusqlite::Transaction, i64) -> Result<()>,
    ) -> Result<i64> {
        let id = self.db.write(|tx| {
            if let Some(src) = &shot.source_path {
                tx.prepare_cached("DELETE FROM forgotten_sources WHERE source_path = ?1")?
                    .execute([src.to_string_lossy()])?;
            }
            let id = library::insert(tx, &shot)?;
            also(tx, id)?;
            Ok(id)
        })?;
        let _ = self.image.wake.try_send(());
        self.added.store(true, Relaxed);
        self.touch();
        Ok(id)
    }

    // ------------------------------------------------------------ stages

    fn dispatch_loop(&self, kind: Work, wake: &Receiver<()>, work: &Sender<i64>) {
        let stage = self.stage(kind);
        // Literal status so that SQLite can use the partial queue index. Newest first: those are
        // the images the user is most likely to look at.
        let sql = match kind {
            Work::Analyze => "SELECT id FROM screenshots WHERE processing_status = 'pending' ORDER BY id DESC LIMIT ?1",
            Work::Read => "SELECT id FROM screenshots WHERE processing_status = 'ocr' ORDER BY id DESC LIMIT ?1",
            Work::Look => {
                "SELECT id FROM screenshots WHERE looked < 3 AND looked < ?2 AND processing_status = 'done'
                 ORDER BY looked, id DESC LIMIT ?1"
            }
        };
        for () in wake {
            while self.begun.load(Relaxed) && !self.paused.load(Relaxed) {
                let busy = lock(&stage.in_flight).clone();
                let batch = self.db.read(|c| {
                    let mut stmt = c.prepare_cached(sql)?;
                    let limit = 32 + busy.len() as i64;
                    let read = |r: &rusqlite::Row| r.get::<_, i64>(0);
                    let rows = match kind {
                        Work::Look => stmt.query_map([limit, self.look_goal()], read)?,
                        _ => stmt.query_map([limit], read)?,
                    };
                    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
                });
                let fresh: Vec<i64> = match batch {
                    Ok(ids) => ids.into_iter().filter(|id| !busy.contains(id)).collect(),
                    Err(e) => {
                        eprintln!("queue read failed: {e}");
                        break;
                    }
                };
                if fresh.is_empty() {
                    break;
                }
                for id in fresh {
                    if self.paused.load(Relaxed) {
                        break;
                    }
                    lock(&stage.in_flight).insert(id);
                    if work.send(id).is_err() {
                        return;
                    }
                }
            }
        }
    }

    fn work_loop(&self, kind: Work, work: &Receiver<i64>) {
        let mut engine: Option<(String, Box<dyn ocr::OcrEngine>)> = None;
        loop {
            // The recogniser takes tens of megabytes: not worth keeping between occasional captures.
            let next = match engine {
                Some(_) => work.recv_timeout(Duration::from_secs(20)),
                None => work.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            let id = match next {
                Ok(id) => id,
                Err(RecvTimeoutError::Timeout) => {
                    engine = None;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            };
            let path = library::locate(&self.db, id).map(|l| l.0);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let path = path.as_ref().map_err(|e| Error::Invalid(e.to_string()))?;
                if !path.exists() {
                    return Err(Error::Missing(path.clone()));
                }
                match kind {
                    Work::Analyze => self.analyze(id, path),
                    Work::Read => self.recognize(id, path, &mut engine),
                    Work::Look => self.look(id, path),
                }
            }));
            if kind == Work::Look {
                self.after_look(id, &result.unwrap_or_else(|_| Err(Error::Invalid("unexpected error".into()))));
                continue;
            }
            let saved = match result {
                Ok(Ok(())) => Ok(()),
                Ok(Err(e)) => self.mark_failed(id, path.ok(), &e.to_string()),
                Err(_) => self.mark_failed(id, path.ok(), "unexpected error while reading the image"),
            };
            match saved {
                Ok(()) => drop(lock(&self.stage(kind).in_flight).remove(&id)),
                Err(e) => eprintln!("could not save result for {id}: {e}"),
            }
            lock(&self.changed).insert(id);
            // All stages: this may have unblocked the next one.
            for stage in [&self.image, &self.ocr, &self.look] {
                let _ = stage.wake.try_send(());
            }
            self.touch();
        }
    }

    fn analyze(&self, id: i64, path: &Path) -> Result<()> {
        let settings = self.settings();
        let img = imaging::decode(path)?;
        let thumb = storage::thumbnail_path(&settings.cache_dir, id);
        imaging::write_thumbnail(&img, &thumb)?;
        let (dct, grad) = imaging::perceptual_hashes(&img);
        let next = if settings.ocr_enabled { "ocr" } else { "done" };
        let rows = self.db.write(|tx| {
            let rows = tx
                .prepare_cached(
                    "UPDATE screenshots SET width = ?2, height = ?3, perceptual_hash = ?4, difference_hash = ?5,
                            processing_status = ?6, processing_error = NULL
                     WHERE id = ?1",
                )?
                .execute(params![id, img.width(), img.height(), dct as i64, grad as i64, next])?;
            if next == "done" && rows > 0 {
                crate::rules::apply(tx, id)?; // no text to wait for: the name may still match
            }
            Ok(rows)
        })?;
        if rows == 0 {
            let _ = std::fs::remove_file(thumb); // deleted while we were working on it
        }
        Ok(())
    }

    fn recognize(
        &self,
        id: i64,
        path: &Path,
        engine: &mut Option<(String, Box<dyn ocr::OcrEngine>)>,
    ) -> Result<()> {
        let language = self.settings().ocr_language;
        // Opened anew when the language changes, or when Windows has learned another one.
        let key = format!("{language}#{}", ocr::generation());
        if engine.as_ref().is_none_or(|(k, _)| *k != key) {
            *engine = Some((key, ocr::open(&language)?));
        }
        let text = match engine {
            Some((_, e)) if document::has_pdf_extension(path) => read_pdf(e.as_ref(), path)?,
            Some((_, e)) => e.recognize(&imaging::decode(path)?)?,
            None => return Err(Error::Ocr("engine unavailable".into())),
        };
        self.db.write(|tx| {
            let old: Option<(Option<String>, i64)> = tx
                .query_row("SELECT ocr_text, text_edited FROM screenshots WHERE id = ?1", [id], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .optional()?;
            let Some((old, edited)) = old else { return Ok(()) };
            // Newer recognisers only add lines. If one is gone, the user must have changed the text.
            let keep = edited == 1
                || edited == 2 && old.is_some_and(|o| o.lines().any(|line| !text.lines().any(|new| new == line)));
            tx.prepare_cached(
                "UPDATE screenshots SET ocr_text = CASE WHEN ?3 THEN ocr_text ELSE ?2 END, text_edited = ?3,
                        processing_status = 'done', processing_error = NULL
                 WHERE id = ?1 AND processing_status = 'ocr'",
            )?
            .execute(params![id, text, keep])?;
            crate::rules::apply(tx, id)
        })
    }

    /// Studies the picture itself: QR codes, and what it shows.
    fn look(&self, id: i64, path: &Path) -> Result<()> {
        let goal = self.look_goal();
        let looked: i64 = self.db.read(|c| {
            Ok(c.query_row("SELECT looked FROM screenshots WHERE id = ?1", [id], |r| r.get(0)).optional()?.unwrap_or(4))
        })?;
        if looked >= goal {
            return Ok(());
        }
        let img = imaging::decode(path)?;
        let codes = (looked == 0).then(|| facts::read_codes(&img).join("\n")).filter(|c| !c.is_empty());
        let mut reached = 1;
        let mut looks = Vec::new();
        if let Some(p) = self.pictures.as_ref().filter(|_| goal == 3) {
            if let Err(e) = p.eyes.prepare() {
                eprintln!("{e}"); // nothing wrong with this picture: leave them all until the next start
                p.set_enabled(false);
            } else {
                looks = p.eyes.describe(&img)?;
                reached = 3;
            }
        }
        self.db.write(|tx| {
            let rows = tx.execute(
                "UPDATE screenshots SET looked = ?2, codes = coalesce(?3, codes) WHERE id = ?1",
                params![id, reached, codes],
            )?;
            if rows > 0 && reached == 3 {
                tx.execute("DELETE FROM looks WHERE screenshot_id = ?1", [id])?;
                for look in &looks {
                    let bytes: Vec<u8> = look.iter().map(|x| *x as u8).collect();
                    tx.execute("INSERT INTO looks (screenshot_id, vector) VALUES (?1, ?2)", params![id, bytes])?;
                }
            }
            if codes.is_some() {
                crate::rules::apply(tx, id)?; // what a code says may match a rule
            }
            Ok(())
        })
    }

    fn after_look(&self, id: i64, result: &Result<()>) {
        if let Err(e) = result {
            // The picture is fine otherwise, so this is not shown as a failure.
            eprintln!("could not study picture {id}: {e}");
            let given_up = self.db.write(|tx| {
                tx.execute("UPDATE screenshots SET looked = 4 WHERE id = ?1", [id])?;
                Ok(())
            });
            if given_up.is_err() {
                return; // stays in flight until restart, see Stage
            }
        }
        lock(&self.look.in_flight).remove(&id);
        let _ = self.look.wake.try_send(());
        self.touch();
    }

    fn mark_failed(&self, id: i64, path: Option<PathBuf>, error: &str) -> Result<()> {
        self.db.write(|tx| {
            let current: Option<String> = tx
                .query_row("SELECT file_path FROM screenshots WHERE id = ?1", [id], |r| r.get(0))
                .optional()?;
            // Renamed or moved while being read: not a failure, it will be picked up again.
            let moved = current.is_some() && path.is_some() && current.map(PathBuf::from) != path;
            if !moved {
                tx.execute(
                    "UPDATE screenshots SET processing_status = 'failed', processing_error = ?2 WHERE id = ?1",
                    params![id, error],
                )?;
            }
            Ok(())
        })
    }

    // ------------------------------------------------------------ events

    fn progress(&self) -> Result<Progress> {
        let goal = self.look_goal();
        let (pending_images, pending_ocr, pending_looks) = self.db.read(|c| {
            let n = |sql| c.prepare_cached(sql)?.query_row([], |r| r.get::<_, i64>(0));
            Ok((
                n("SELECT count(*) FROM screenshots WHERE processing_status = 'pending'")?,
                n("SELECT count(*) FROM screenshots WHERE processing_status = 'ocr'")?,
                c.prepare_cached("SELECT count(*) FROM screenshots WHERE looked < 3 AND looked < ?1 AND processing_status <> 'failed'")?
                    .query_row([goal], |r| r.get::<_, i64>(0))?,
            ))
        })?;
        Ok(Progress {
            import_found: self.import_found.load(Relaxed),
            import_done: self.import_done.load(Relaxed),
            pending_images,
            pending_ocr,
            pending_looks,
            paused: self.paused.load(Relaxed),
        })
    }

    /// Turns bursts of work into at most five updates a second for the interface.
    fn event_loop(&self, rx: &Receiver<()>) {
        let mut since_optimize = 0usize;
        for () in rx {
            std::thread::sleep(COALESCE);
            let _ = rx.try_recv(); // covered by the update below
            if self.added.swap(false, Relaxed) {
                (self.sink)(Event::ItemsAdded);
            }
            let changed: Vec<i64> = std::mem::take(&mut *lock(&self.changed)).into_iter().collect();
            since_optimize += changed.len();
            if !changed.is_empty() {
                (self.sink)(Event::ItemsChanged(changed));
            }
            let Ok(p) = self.progress() else { continue };
            let idle = p.pending_images + p.pending_ocr + p.pending_looks == 0 && self.active_batches.load(Relaxed) == 0;
            (self.sink)(Event::Progress(p));
            if idle && since_optimize > 500 {
                since_optimize = 0;
                let _ = self.db.optimize();
            }
        }
    }
}

/// The text of a PDF, page after page, between them `document::PAGE_BREAK`. A page that cannot be drawn
/// stays empty, so that the others keep their numbers.
fn read_pdf(engine: &dyn ocr::OcrEngine, path: &Path) -> Result<String> {
    let doc = document::Document::open(path)?;
    let pages = doc.pages()?.min(document::MAX_PAGES);
    let mut text = Vec::with_capacity(pages as usize);
    for page in 0..pages {
        text.push(match doc.render(page, document::READ_WIDTH) {
            Ok(picture) => engine.recognize(&picture)?.replace(document::PAGE_BREAK, " "),
            Err(e) => {
                eprintln!("page {} of {}: {e}", page + 1, path.display());
                String::new()
            }
        });
    }
    Ok(text.join(&document::PAGE_BREAK.to_string()))
}

fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Queues every image below `path`. Blocks while the import queue is full.
fn scan(batch: &Arc<Batch>, path: &Path, is_root: bool) {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) => return batch.fail(path, e),
    };
    if meta.is_dir() {
        let cache = batch.inner.settings().cache_dir;
        if !is_root && path.starts_with(&cache) {
            return;
        }
        match std::fs::read_dir(path) {
            Ok(entries) => entries.flatten().for_each(|e| scan(batch, &e.path(), false)),
            Err(e) => batch.fail(path, e),
        }
    } else if imaging::has_image_extension(path) || document::has_pdf_extension(path) && pdfs_wanted(batch, is_root) {
        // Links are followed only when chosen explicitly, so folder loops are impossible.
        if meta.is_symlink() && !is_root {
            return;
        }
        batch.inner.import_found.fetch_add(1, Relaxed);
        let _ = batch.inner.imports.send(Job { path: path.to_owned(), batch: batch.clone() });
    } else if is_root {
        batch.fail(path, "not a supported image");
    }
}

/// PDFs come along when they are to be searched, or when the user picked one.
fn pdfs_wanted(batch: &Batch, is_root: bool) -> bool {
    is_root && batch.origin == Origin::User || batch.inner.settings().search_pdfs
}

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) -> Result<()> {
    std::thread::Builder::new().name(format!("sv-{name}")).spawn(move || {
        lower_priority();
        f()
    })?;
    Ok(())
}

/// Background work yields to the interface and to other programs.
#[cfg(windows)]
fn lower_priority() {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
    // SAFETY: the pseudo-handle for the current thread is always valid.
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
}
#[cfg(not(windows))]
fn lower_priority() {}
