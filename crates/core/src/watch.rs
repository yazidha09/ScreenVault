//! Automatic import of new images from folders the user chose.

use crate::error::{Error, Result};
use crate::document::has_pdf_extension;
use crate::imaging::has_image_extension;
use crate::pipeline::{Origin, Pipeline};
use crossbeam_channel::{unbounded, Receiver, RecvTimeoutError};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long a file must stay unchanged before it counts as fully written.
const SETTLE: Duration = Duration::from_millis(1_200);

/// Stops watching when dropped.
pub struct FolderWatcher {
    _watcher: RecommendedWatcher,
}

impl FolderWatcher {
    /// Watches `folders` and also imports whatever appeared while the app was closed. Folders that
    /// cannot be watched (for example an unplugged drive) are returned with the reason.
    pub fn start(pipeline: Pipeline, folders: &[PathBuf]) -> Result<(Self, Vec<(PathBuf, String)>)> {
        let (tx, rx) = unbounded();
        let settings = pipeline.clone();
        let wanted = move |p: &PathBuf| has_image_extension(p) || has_pdf_extension(p) && settings.settings().search_pdfs;
        let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            if let Ok(e) = event {
                if matches!(e.kind, EventKind::Create(_) | EventKind::Modify(_)) {
                    for p in e.paths.into_iter().filter(&wanted) {
                        let _ = tx.send(p);
                    }
                }
            }
        })
        .map_err(|e| Error::Invalid(format!("Could not watch folders: {e}")))?;
        let mut problems = Vec::new();
        let mut existing = Vec::new();
        for f in folders {
            match watcher.watch(f, RecursiveMode::Recursive) {
                Ok(()) => existing.push(f.clone()),
                Err(e) => problems.push((f.clone(), e.to_string())),
            }
        }
        if !existing.is_empty() {
            pipeline.import(existing, Origin::Watch)?;
        }
        std::thread::Builder::new().name("sv-watch".into()).spawn(move || settle_loop(&rx, &pipeline))?;
        Ok((Self { _watcher: watcher }, problems))
    }
}

/// Collects events until each file has been quiet for a moment, then imports it. Ends when the
/// watcher is dropped, which closes the channel.
fn settle_loop(rx: &Receiver<PathBuf>, pipeline: &Pipeline) {
    let mut waiting: HashMap<PathBuf, Instant> = HashMap::new();
    loop {
        let next = if waiting.is_empty() {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            rx.recv_timeout(Duration::from_millis(300))
        };
        match next {
            Ok(p) => {
                waiting.insert(p, Instant::now());
            }
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }
        let mut ready = Vec::new();
        waiting.retain(|path, seen| {
            if seen.elapsed() < SETTLE {
                return true;
            }
            if path.exists() {
                if is_locked(path) {
                    *seen = Instant::now();
                    return true;
                }
                ready.push(path.clone());
            }
            false
        });
        if !ready.is_empty() {
            let _ = pipeline.import(ready, Origin::Watch);
        }
    }
}

fn is_locked(path: &Path) -> bool {
    std::fs::File::open(path).is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound)
}
