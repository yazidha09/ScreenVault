use crate::db::Db;
use crate::error::{invalid, Result};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ImportMode {
    /// Copy into the storage folder; originals are untouched.
    Copy,
    /// Leave files where they are and only index them.
    Reference,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Theme {
    Dark,
    /// Pure black, for OLED screens.
    Midnight,
    Light,
    /// Warm and low in contrast.
    Paper,
    System,
    /// Deep blue.
    Ocean,
    /// Dark green.
    Forest,
    /// Dusk purple with warm light.
    Sunset,
    /// Dark violet.
    Grape,
    /// Cool grey-blue.
    Arctic,
    /// Light, soft pink.
    Rose,
    /// Light, warm beige.
    Sand,
    /// Black and white, as clear as it gets.
    Contrast,
    /// Calm light greys and blue, in the manner of macOS.
    Silver,
    /// The same, dark.
    Graphite,
}

/// How round the corners of panels, cards and buttons are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Corners {
    Sharp,
    Normal,
    Round,
}

/// How much room there is between things.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Density {
    Compact,
    Normal,
    Roomy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Typeface {
    /// Segoe UI, as Windows itself.
    Standard,
    /// Bahnschrift: narrower and more geometric. Part of Windows too.
    Geometric,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThumbFit {
    /// Crop to fill the card.
    Fill,
    /// Show the whole image.
    Whole,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CaptureTool {
    ScreenVault,
    Windows,
}

/// What a capture is tagged with by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TagCaptures {
    Program,
    WindowTitle,
    Off,
}

/// What appears after a capture, unless it was taken from ScreenVault's own window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AfterCapture {
    /// A small picture in the corner that stays until it is closed; a click opens the screenshot.
    Pin,
    /// A small confirmation in the corner that goes away by itself.
    Card,
    Nothing,
}

/// How much space videos may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VideoQuality {
    Small,
    Normal,
    High,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub storage_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub capture_shortcut: String,
    pub import_mode: ImportMode,
    pub skip_exact_duplicates: bool,
    pub watched_folders: Vec<PathBuf>,
    /// PDFs in imported and watched folders join the library too, every page read like a screenshot.
    pub search_pdfs: bool,
    pub ocr_enabled: bool,
    /// BCP-47 tag; empty follows the Windows display languages.
    pub ocr_language: String,
    pub keep_in_tray: bool,
    pub theme: Theme,
    /// `#rrggbb`
    pub accent: String,
    /// Smallest card width in the grid.
    pub thumb_size: u16,
    pub thumb_fit: ThumbFit,
    pub captions: bool,
    /// Interface size in percent.
    pub zoom: u16,
    pub corners: Corners,
    pub density: Density,
    pub typeface: Typeface,
    /// A soft glow of colour behind the panels.
    pub glow: bool,
    /// Things slide and fade; off, they simply appear.
    pub motion: bool,
    /// Page shown at startup: `all`, `recent` or `favorites`.
    pub start_page: String,
    /// Shortcuts inside the window that differ from the defaults, by action; empty turns one off.
    pub shortcuts: BTreeMap<String, String>,
    /// Global: opens Quick Find.
    pub quick_shortcut: String,
    /// Global: the latest screenshots next to the pointer, to paste one into the program in front.
    pub paste_shortcut: String,
    /// Global: copies the text in a part of the screen.
    pub text_shortcut: String,
    pub capture_tool: CaptureTool,
    pub tag_captures: TagCaptures,
    /// Captures of a browser keep the address of the page, to go back to it.
    pub remember_pages: bool,
    /// The Windows tool always does this.
    pub copy_image_after_capture: bool,
    pub after_capture: AfterCapture,
    pub copy_text_after_capture: bool,
    /// The Print Screen key opens ScreenVault instead of the Windows tool.
    pub print_screen: bool,
    /// The user has been asked about that.
    pub asked_print_screen: bool,
    /// The welcome tour has been finished or skipped.
    pub tour_done: bool,
    /// When ScreenVault was first used, in unix ms; 0 until then.
    pub used_since: i64,
    /// When to ask for a star and feedback again (0: not asked yet), and how often that has happened.
    pub star_next: i64,
    pub star_asked: u32,
    /// Draw on captures before they are saved.
    pub edit_after_capture: bool,
    /// Global shortcuts for the other ways to capture.
    pub edit_shortcut: String,
    pub scroll_shortcut: String,
    /// Starts a recording, and ends it.
    pub record_shortcut: String,
    /// Saves the whole screen at once, with nothing shown first.
    pub screen_shortcut: String,
    /// Draws on the live screen.
    pub ink_shortcut: String,
    /// Makes a step guide: a screenshot at every click, with what was clicked.
    pub steps_shortcut: String,
    /// Seconds the timer waits before the capture screen opens: 3, 5 or 10.
    pub timer_seconds: u32,
    /// Pictures per second in videos.
    pub record_fps: u32,
    pub video_quality: VideoQuality,
    /// Largest size of a GIF in MB. Longer or busier ones are made coarser to fit.
    pub gif_size: u32,
    /// What the computer plays, in videos.
    pub record_sound: bool,
    /// The microphone, in videos. Off unless the user turns it on.
    pub record_microphone: bool,
    /// Rings where the mouse clicks, in recordings.
    pub record_clicks: bool,
    /// Keyboard shortcuts in recordings; never what is typed.
    pub record_keys: bool,
    pub record_pointer: bool,
    /// Search by what pictures show, once its model has been downloaded.
    pub picture_search: bool,
    /// Look for a newer version when the window opens.
    pub check_updates: bool,
    /// When that last happened, in unix ms.
    pub update_checked: i64,
    /// A version the user does not want.
    pub update_skipped: String,
    /// The language of the interface: "en", "fr", or empty for the one Windows uses.
    pub language: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            storage_dir: PathBuf::new(),
            cache_dir: PathBuf::new(),
            capture_shortcut: "Alt+Shift+S".into(),
            import_mode: ImportMode::Copy,
            skip_exact_duplicates: false,
            watched_folders: Vec::new(),
            search_pdfs: false,
            ocr_enabled: true,
            ocr_language: String::new(),
            keep_in_tray: true,
            theme: Theme::Dark,
            accent: "#7c8cff".into(),
            thumb_size: 208,
            thumb_fit: ThumbFit::Fill,
            captions: true,
            zoom: 100,
            corners: Corners::Normal,
            density: Density::Normal,
            typeface: Typeface::Standard,
            glow: true,
            motion: true,
            start_page: "all".into(),
            shortcuts: BTreeMap::new(),
            quick_shortcut: "Alt+Shift+F".into(),
            paste_shortcut: "Alt+Shift+P".into(),
            text_shortcut: "Alt+Shift+T".into(),
            capture_tool: CaptureTool::ScreenVault,
            tag_captures: TagCaptures::Program,
            remember_pages: true,
            copy_image_after_capture: true,
            after_capture: AfterCapture::Pin,
            copy_text_after_capture: false,
            print_screen: false,
            asked_print_screen: false,
            tour_done: false,
            used_since: 0,
            star_next: 0,
            star_asked: 0,
            edit_after_capture: false,
            edit_shortcut: "Alt+Shift+E".into(),
            scroll_shortcut: "Alt+Shift+D".into(),
            record_shortcut: "Alt+Shift+V".into(),
            screen_shortcut: "Ctrl+PrintScreen".into(),
            ink_shortcut: "Alt+Shift+W".into(),
            steps_shortcut: "Alt+Shift+G".into(),
            timer_seconds: 3,
            record_fps: 30,
            video_quality: VideoQuality::Normal,
            gif_size: 10,
            record_sound: true,
            record_microphone: false,
            record_clicks: true,
            record_keys: true,
            record_pointer: true,
            picture_search: true,
            check_updates: true,
            update_checked: 0,
            update_skipped: String::new(),
            language: String::new(),
        }
    }
}

impl Settings {
    /// The language the interface is shown in: the user's choice, or Windows' own if ScreenVault has it.
    pub fn interface_language(&self) -> &'static str {
        match self.language.as_str() {
            "fr" => "fr",
            "en" => "en",
            _ if windows_language().starts_with("fr") => "fr",
            _ => "en",
        }
    }

    pub fn load(db: &Db, data_dir: &Path) -> Result<Self> {
        let json: Option<String> = db.read(|c| {
            Ok(c.query_row("SELECT value FROM settings WHERE key = 'app'", [], |r| r.get(0)).optional()?)
        })?;
        // Unknown or damaged settings fall back to defaults rather than blocking startup.
        let value: Option<serde_json::Value> = json.and_then(|j| serde_json::from_str(&j).ok());
        let mut s: Settings = value.clone().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
        // Before there was a choice, the card could only be switched off: that stays so.
        if let Some(v) = value.filter(|v| v.get("afterCapture").is_none()) {
            if v.get("captureCard") == Some(&serde_json::Value::Bool(false)) {
                s.after_capture = AfterCapture::Nothing;
            }
        }
        // Deliberately not the Pictures folder: it is often synced to a cloud service.
        if s.storage_dir.as_os_str().is_empty() {
            s.storage_dir = data_dir.join("Screenshots");
        }
        if s.cache_dir.as_os_str().is_empty() {
            s.cache_dir = data_dir.join("Cache");
        }
        Ok(s)
    }

    pub fn save(&self, db: &Db) -> Result<()> {
        for dir in [&self.storage_dir, &self.cache_dir] {
            if !dir.is_absolute() {
                return invalid(format!("“{}” is not a full folder path.", dir.display()));
            }
            // Prove the folder is usable before committing to it.
            std::fs::create_dir_all(dir)?;
            let probe = dir.join(".screenvault-write-test");
            std::fs::write(&probe, b"")?;
            std::fs::remove_file(&probe)?;
        }
        let json = serde_json::to_string(self).expect("settings always serialise");
        db.write(|tx| {
            tx.execute("INSERT OR REPLACE INTO settings (key, value) VALUES ('app', ?1)", [json])?;
            Ok(())
        })
    }
}

/// Name of the cloud service that syncs `dir`, if it is recognisably inside one.
pub fn cloud_provider(dir: &Path) -> Option<&'static str> {
    for var in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
        if std::env::var_os(var).is_some_and(|root| dir.starts_with(root)) {
            return Some("OneDrive");
        }
    }
    dir.components().find_map(|c| match c.as_os_str().to_str()? {
        s if s.starts_with("OneDrive") => Some("OneDrive"),
        s if s.starts_with("Dropbox") => Some("Dropbox"),
        s if s.starts_with("iCloud") => Some("iCloud"),
        "Google Drive" | "My Drive" => Some("Google Drive"),
        _ => None,
    })
}

/// The first language the user has chosen in Windows, such as "fr-fr", or empty.
#[cfg(windows)]
fn windows_language() -> String {
    windows::Globalization::ApplicationLanguages::Languages()
        .and_then(|list| list.GetAt(0))
        .map(|tag| tag.to_string().to_ascii_lowercase())
        .unwrap_or_default()
}

#[cfg(not(windows))]
fn windows_language() -> String {
    std::env::var("LANG").unwrap_or_default().to_ascii_lowercase()
}
