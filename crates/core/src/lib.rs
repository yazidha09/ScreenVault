//! ScreenVault's engine: storage, processing, search. Has no knowledge of the UI.

pub mod animation;
pub mod backup;
pub mod cleanup;
pub mod crypto;
pub mod db;
pub mod document;
pub mod duplicates;
mod error;
pub mod facts;
pub mod french;
pub mod i18n;
mod fuzzy;
pub mod imaging;
pub mod library;
pub mod moved;
pub mod ocr;
pub mod organize;
pub mod pdf;
pub mod pictures;
pub mod pipeline;
pub mod private;
pub mod rules;
pub mod saved;
pub mod search;
pub mod settings;
pub mod stitch;
pub mod storage;
pub mod table;
pub mod video;
pub mod vision;
pub mod vault;
pub mod watch;

pub use error::{Error, Result};

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
