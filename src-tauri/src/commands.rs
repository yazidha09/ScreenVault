//! Commands the interface can call. Each one runs on a worker thread, so a slow disk or a busy
//! database never freezes the window.

use crate::snip::{Mode, Pin, Shot};
use crate::{apply_shortcuts, apply_theme, apply_watched_folders, editor, global_shortcuts, paste, quick, window};
use crate::{capture as cap, locked, update, Vault};
use screenvault_core::organize::{self, Kind, Label};
use screenvault_core::pipeline::{Origin, Progress};
use screenvault_core::search::{Cursor, Page, Query};
use screenvault_core::settings::{cloud_provider, AfterCapture, Settings};
use screenvault_core::saved::{self, SavedSearch};
use screenvault_core::{backup as bk, cleanup, duplicates as dup, facts, library, ocr, pdf, rules as rl, vault, Error, Result as CoreResult};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_autostart::ManagerExt;

type Result<T> = std::result::Result<T, String>;

async fn run<T: Send + 'static>(
    app: AppHandle,
    f: impl FnOnce(&AppHandle, &Vault) -> CoreResult<T> + Send + 'static,
) -> Result<T> {
    tauri::async_runtime::spawn_blocking(move || {
        let vault = app.state::<Vault>();
        let _running = vault.windows.job();
        f(&app, &vault)
    })
        .await
        .map_err(|_| "Something went wrong inside ScreenVault.".to_string())?
        .map_err(|e| e.to_string())
}

fn msg(e: impl std::fmt::Display) -> Error {
    Error::Invalid(e.to_string())
}

// ---------------------------------------------------------------- browsing

#[tauri::command]
pub async fn search(
    app: AppHandle,
    query: Query,
    cursor: Option<Cursor>,
    limit: usize,
    quick: Option<bool>,
) -> Result<Page> {
    run(app, move |_, v| {
        let searcher = if quick == Some(true) { &v.quick_searcher } else { &v.searcher };
        searcher.page(&v.db, &query, cursor.as_ref(), limit)
    })
    .await
}

/// The interface tells the color of its background, for the title bar.
#[tauri::command]
pub fn paint_frame(window: tauri::WebviewWindow, color: String) {
    window::paint_frame(&window, &color);
}

#[tauri::command]
pub async fn count(app: AppHandle, query: Query) -> Result<u64> {
    run(app, move |_, v| v.searcher.count(&v.db, &query)).await
}

#[tauri::command]
pub async fn query_ids(app: AppHandle, query: Query) -> Result<Vec<i64>> {
    run(app, move |_, v| v.searcher.ids(&v.db, &query)).await
}

#[tauri::command]
pub async fn items(app: AppHandle, ids: Vec<i64>) -> Result<Vec<library::Item>> {
    run(app, move |_, v| library::items(&v.db, &ids)).await
}

#[tauri::command]
pub async fn detail(app: AppHandle, id: i64) -> Result<library::Detail> {
    run(app, move |_, v| library::detail(&v.db, id)).await
}

#[tauri::command]
pub async fn timeline(app: AppHandle) -> Result<Vec<library::Month>> {
    run(app, |_, v| library::timeline(&v.db)).await
}

#[tauri::command]
pub async fn duplicates(app: AppHandle, exact: bool, distance: u32) -> Result<dup::Report> {
    run(app, move |_, v| if exact { dup::exact(&v.db) } else { dup::similar(&v.db, distance) }).await
}

// ---------------------------------------------------------------- changing screenshots

#[tauri::command]
pub async fn rename(app: AppHandle, id: i64, name: String) -> Result<String> {
    run(app, move |_, v| library::rename(&v.db, id, &name)).await
}

#[tauri::command]
pub async fn set_favorite(app: AppHandle, ids: Vec<i64>, on: bool) -> Result<()> {
    run(app, move |_, v| library::set_favorite(&v.db, &ids, on)).await
}

#[tauri::command]
pub async fn set_text(app: AppHandle, id: i64, text: String) -> Result<()> {
    run(app, move |_, v| library::set_text(&v.db, id, &text)).await
}

#[tauri::command]
pub async fn delete(app: AppHandle, ids: Vec<i64>, trash_files: bool) -> Result<library::DeleteReport> {
    run(app, move |_, v| library::delete(&v.db, &v.pipeline.settings().cache_dir, &ids, trash_files)).await
}

#[tauri::command]
pub async fn retry(app: AppHandle, id: Option<i64>) -> Result<()> {
    run(app, move |_, v| {
        library::retry(&v.db, id)?;
        v.pipeline.wake();
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn queue_ocr(app: AppHandle, all: bool) -> Result<usize> {
    run(app, move |_, v| {
        let n = library::queue_ocr(&v.db, all)?;
        v.pipeline.wake();
        Ok(n)
    })
    .await
}

// ---------------------------------------------------------------- collections and tags

#[derive(Serialize)]
pub struct Labels {
    collections: Vec<Label>,
    tags: Vec<Label>,
    saved: Vec<SavedSearch>,
}

#[tauri::command]
pub async fn labels(app: AppHandle) -> Result<Labels> {
    run(app, |_, v| {
        Ok(Labels {
            collections: organize::list(&v.db, Kind::Collection)?,
            tags: organize::list(&v.db, Kind::Tag)?,
            saved: saved::list(&v.db)?,
        })
    })
    .await
}

#[tauri::command]
pub async fn label_create(app: AppHandle, kind: Kind, name: String) -> Result<i64> {
    run(app, move |_, v| organize::create(&v.db, kind, &name)).await
}

#[tauri::command]
pub async fn label_rename(app: AppHandle, kind: Kind, id: i64, name: String) -> Result<()> {
    run(app, move |_, v| organize::rename(&v.db, kind, id, &name)).await
}

#[tauri::command]
pub async fn label_delete(app: AppHandle, kind: Kind, id: i64) -> Result<()> {
    run(app, move |_, v| organize::delete(&v.db, kind, id)).await
}

#[tauri::command]
pub async fn label_assign(app: AppHandle, kind: Kind, label: i64, ids: Vec<i64>, on: bool) -> Result<()> {
    run(app, move |_, v| organize::assign(&v.db, kind, label, &ids, on)).await
}

#[tauri::command]
pub async fn label_color(app: AppHandle, id: i64, color: Option<String>) -> Result<()> {
    run(app, move |_, v| organize::set_color(&v.db, id, color.as_deref())).await
}

#[tauri::command]
pub async fn saved_create(app: AppHandle, search: SavedSearch) -> Result<i64> {
    run(app, move |_, v| saved::create(&v.db, &search)).await
}

#[tauri::command]
pub async fn saved_delete(app: AppHandle, id: i64) -> Result<()> {
    run(app, move |_, v| saved::delete(&v.db, id)).await
}

#[tauri::command]
pub async fn rules(app: AppHandle) -> Result<Vec<rl::Rule>> {
    run(app, |_, v| rl::list(&v.db)).await
}

#[tauri::command]
pub async fn rule_count(app: AppHandle, words: String) -> Result<i64> {
    run(app, move |_, v| rl::count(&v.db, &words)).await
}

#[tauri::command]
pub async fn rule_create(app: AppHandle, words: String, kind: Kind, label: i64, existing: bool) -> Result<usize> {
    run(app, move |_, v| rl::create(&v.db, &words, kind, label, existing)).await
}

#[tauri::command]
pub async fn rule_delete(app: AppHandle, id: i64) -> Result<()> {
    run(app, move |_, v| rl::delete(&v.db, id)).await
}

// ---------------------------------------------------------------- windows

#[tauri::command]
pub async fn toggle_quick(app: AppHandle) {
    quick::toggle(&app);
}

#[tauri::command]
pub fn hide_quick(app: AppHandle) {
    quick::hide(&app);
}

/// Opens the main window on one screenshot.
#[tauri::command]
pub fn show_in_main(app: AppHandle, id: i64) {
    quick::hide(&app);
    window::show_item(&app, id);
}

/// The screenshot the main window should show, if one was asked for.
#[tauri::command]
pub fn take_opening(app: AppHandle) -> Option<i64> {
    app.state::<Vault>().windows.take_opening()
}

// ---------------------------------------------------------------- getting images in and out

#[tauri::command]
pub async fn import(app: AppHandle, paths: Vec<PathBuf>) -> Result<()> {
    run(app, move |_, v| v.pipeline.import(paths, Origin::User)).await
}

#[tauri::command]
pub fn capture(app: AppHandle, mode: String) {
    if mode == "screen" {
        return cap::screen(&app, true);
    }
    if mode == "ink" {
        return cap::ink(&app, true);
    }
    if mode == "steps" {
        return cap::steps(&app, true);
    }
    if mode == "timer" {
        return cap::start_after(&app, Mode::Image, true, true);
    }
    let mode = match mode.as_str() {
        "edit" => Mode::Edit,
        "text" => Mode::Text,
        "table" => Mode::Table,
        "scroll" => Mode::Scroll,
        "video" => Mode::Video,
        "gif" => Mode::Gif,
        _ => Mode::Image,
    };
    cap::start(&app, mode, true);
}

// ---- the editor

/// Opens a screenshot from the library in the editor.
#[tauri::command]
pub async fn edit(app: AppHandle, id: i64) -> Result<()> {
    run(app, move |app, v| editor::open(app, editor::Draft::of(v, id)?)).await
}

#[tauri::command]
pub async fn editor_draft(app: AppHandle) -> Result<Option<editor::DraftInfo>> {
    run(app, |_, v| Ok(editor::info(v))).await
}

#[tauri::command]
pub async fn editor_ready(app: AppHandle) {
    editor::ready(&app);
}

/// The finished picture: its pixels as RGBA in the body, its size in the headers.
fn received(request: &tauri::ipc::Request) -> CoreResult<Shot> {
    let number = |name: &str| request.headers().get(name).and_then(|v| v.to_str().ok()?.parse::<u32>().ok());
    let (Some(width), Some(height), tauri::ipc::InvokeBody::Raw(rgba)) =
        (number("x-width"), number("x-height"), request.body())
    else {
        return Err(msg("The picture did not arrive in one piece."));
    };
    if width == 0 || height == 0 || rgba.len() as u64 != width as u64 * height as u64 * 4 {
        return Err(msg("The picture did not arrive in one piece."));
    }
    Ok(Shot { rgba: rgba.clone(), width, height })
}

#[tauri::command]
pub async fn editor_save(app: AppHandle, request: tauri::ipc::Request<'_>) -> Result<()> {
    let shot = received(&request).map_err(|e| e.to_string())?;
    run(app, move |app, _| editor::save(app, shot)).await
}

#[tauri::command]
pub async fn editor_copy(app: AppHandle, request: tauri::ipc::Request<'_>) -> Result<()> {
    let shot = received(&request).map_err(|e| e.to_string())?;
    run(app, move |_, _| cap::copy_picture(&shot)).await
}

/// Private details in the picture being edited, for blurring them.
#[tauri::command]
pub async fn editor_private(app: AppHandle) -> Result<Vec<screenvault_core::private::Spot>> {
    run(app, |_, v| editor::private_spots(v)).await
}

#[tauri::command]
pub async fn editor_close(app: AppHandle, keep: bool) -> Result<()> {
    run(app, move |app, _| editor::close(app, keep)).await
}

/// Opens a link in the browser, starts an e-mail or a call. Checked here because the text comes from
/// pictures, which anyone may have made.
#[tauri::command]
pub async fn open_fact(app: AppHandle, kind: facts::FactKind, value: String) -> Result<()> {
    run(app, move |_, _| {
        let plain = |extra: &str| value.chars().all(|c| c.is_alphanumeric() || extra.contains(c));
        let address = match kind {
            facts::FactKind::Link if facts::is_web_address(&value) => value.clone(),
            facts::FactKind::Email if value.contains('@') && plain("@._%+-") => format!("mailto:{value}"),
            facts::FactKind::Phone if plain("+().- ") => {
                format!("tel:{}", value.chars().filter(|c| c.is_ascii_digit() || *c == '+').collect::<String>())
            }
            _ => return Err(msg("This cannot be opened.")),
        };
        tauri_plugin_opener::open_url(address, None::<&str>).map_err(msg)
    })
    .await
}

#[tauri::command]
pub async fn paste_image(app: AppHandle) -> Result<i64> {
    run(app, |app, _| cap::paste(app)).await
}

#[tauri::command]
pub async fn copy_image(app: AppHandle, id: i64) -> Result<()> {
    run(app, move |_, v| copy_item(v, id)).await
}

fn copy_item(v: &Vault, id: i64) -> CoreResult<()> {
    let (path, format) = library::locate(&v.db, id)?;
    if format == "mp4" || format == "gif" || format == "pdf" {
        return cap::copy_file(&existing_file(v, id)?); // as a picture it would stand still, or lose its pages
    }
    let img = screenvault_core::imaging::decode(&path)?.into_rgba8();
    cap::copy_picture(&Shot { width: img.width(), height: img.height(), rgba: img.into_raw() })
}

/// From the paste picker: copies a screenshot and, with `paste`, pastes it into the program that was
/// in front when the picker opened.
#[tauri::command]
pub async fn paste_pick(app: AppHandle, id: i64, paste: bool) -> Result<()> {
    run(app, move |app, v| {
        copy_item(v, id)?;
        paste::hide(app);
        if paste {
            paste::paste_into_previous();
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub fn hide_paste(app: AppHandle) {
    paste::hide(&app);
}

/// Pins a screenshot from the library to the screen, as after a capture.
#[tauri::command]
pub async fn pin_item(app: AppHandle, id: i64) -> Result<()> {
    run(app, move |_, v| {
        let path = existing_file(v, id)?;
        let format = library::locate(&v.db, id)?.1;
        let image = if format == "mp4" {
            screenvault_core::video::first_picture(&path)?
        } else {
            screenvault_core::imaging::decode(&path)?
        };
        let Some(picture) = cap::small_picture(image, AfterCapture::Pin)? else { return Ok(()) };
        let Some(s) = &v.snipper else { return Err(Error::Invalid("The capture tool is not running.".into())) };
        s.pin(Pin { id, picture });
        Ok(())
    })
    .await
}

/// How many pages a PDF has.
#[tauri::command]
pub async fn pdf_pages(app: AppHandle, id: i64) -> Result<u32> {
    run(app, move |_, v| screenvault_core::document::Document::open(&existing_file(v, id)?)?.pages()).await
}

/// Longest side of a smaller copy: sharp on a laptop screen, light enough for chats and e-mail.
const SMALLER_LONGEST: u32 = 1_600;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Smaller {
    bytes: u64,
    before: u64,
    width: u32,
    height: u32,
}

/// Copies a lighter copy of a screenshot as a file, to paste into a chat or an e-mail. The copy is
/// kept in the cache folder; the screenshot itself is not changed.
#[tauri::command]
pub async fn copy_smaller(app: AppHandle, id: i64) -> Result<Smaller> {
    run(app, move |_, v| {
        let path = existing_file(v, id)?;
        let format = library::locate(&v.db, id)?.1;
        if format == "mp4" || format == "gif" || format == "pdf" {
            return Err(Error::Invalid("Only pictures can be made smaller.".into()));
        }
        let before = std::fs::metadata(&path)?.len();
        let img = screenvault_core::imaging::decode(&path)?;
        let (bytes, ext, width, height) = screenvault_core::imaging::smaller(&img, SMALLER_LONGEST)?;
        if bytes.len() as u64 >= before {
            // Already as light as it gets: the file itself.
            cap::copy_file(&path)?;
            return Ok(Smaller { bytes: before, before, width: img.width(), height: img.height() });
        }
        let dir = v.pipeline.settings().cache_dir.join("Smaller copies");
        std::fs::create_dir_all(&dir)?;
        let stem = path.file_stem().map_or("Screenshot".into(), |s| s.to_string_lossy());
        let out = dir.join(format!("{stem} (smaller).{ext}"));
        std::fs::write(&out, &bytes)?;
        cap::copy_file(&out)?;
        Ok(Smaller { bytes: bytes.len() as u64, before, width, height })
    })
    .await
}

#[tauri::command]
pub async fn copy_text(app: AppHandle, text: String) -> Result<()> {
    run(app, move |_, _| arboard::Clipboard::new().and_then(|mut c| c.set_text(text)).map_err(msg)).await
}

fn existing_file(v: &Vault, id: i64) -> CoreResult<PathBuf> {
    let path = library::locate(&v.db, id)?.0;
    if path.exists() { Ok(path) } else { Err(Error::Missing(path)) }
}

#[tauri::command]
pub async fn reveal(app: AppHandle, id: i64) -> Result<()> {
    run(app, move |_, v| tauri_plugin_opener::reveal_item_in_dir(existing_file(v, id)?).map_err(msg)).await
}

#[tauri::command]
pub async fn open_file(app: AppHandle, id: i64) -> Result<()> {
    run(app, move |_, v| tauri_plugin_opener::open_path(existing_file(v, id)?, None::<&str>).map_err(msg)).await
}

// ---------------------------------------------------------------- the project's pages

/// Opens one of the project's pages in the browser. Only these, and only when the user asks for it.
#[tauri::command]
pub async fn open_project(app: AppHandle, page: String) -> Result<()> {
    run(app, move |_, _| {
        let project = env!("CARGO_PKG_REPOSITORY");
        let address = match page.as_str() {
            "repo" => project.to_owned(),
            // Both versions are filled in for the user to see and send, or not.
            "bug" => format!(
                "{project}/issues/new?template=bug_report.yml&version={}&windows={}",
                env!("CARGO_PKG_VERSION"),
                windows_version()
            ),
            "idea" => format!("{project}/issues/new?template=idea.yml"),
            "privacy" => format!("{project}/blob/main/PRIVACY.md"),
            // Where the portable copy gets its new versions.
            "download" => format!("{project}/releases/latest"),
            _ => return Err(msg("There is no such page.")),
        };
        tauri_plugin_opener::open_url(address, None::<&str>).map_err(msg)
    })
    .await
}

fn windows_version() -> String {
    use windows::Win32::System::SystemInformation::{GetVersionExW, OSVERSIONINFOW};
    let mut v = OSVERSIONINFOW { dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32, ..Default::default() };
    // SAFETY: the structure carries its own size.
    let known = unsafe { GetVersionExW(&mut v) }.is_ok();
    if known { format!("{}.{}.{}", v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber) } else { String::new() }
}

// ---------------------------------------------------------------- settings

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    settings: Settings,
    problems: Vec<String>,
    /// Set when the storage folder is synced by a cloud service.
    storage_cloud: Option<&'static str>,
    launch_at_login: bool,
    /// Everything is kept next to the program; see portable.rs.
    portable: bool,
    version: &'static str,
    interface_language: &'static str,
}

pub(crate) fn view(app: &AppHandle, v: &Vault) -> SettingsView {
    let settings = v.pipeline.settings();
    let mut problems = v.watch_problems.lock().unwrap().clone();
    problems.extend(v.shortcut_problems.lock().unwrap().clone());
    SettingsView {
        storage_cloud: cloud_provider(&settings.storage_dir),
        launch_at_login: app.autolaunch().is_enabled().unwrap_or(false),
        portable: crate::portable::on(),
        version: env!("CARGO_PKG_VERSION"),
        interface_language: settings.interface_language(),
        settings,
        problems,
    }
}

#[tauri::command]
pub async fn get_settings(app: AppHandle) -> Result<SettingsView> {
    run(app, |app, v| Ok(view(app, v))).await
}

#[tauri::command]
pub async fn update_settings(app: AppHandle, mut settings: Settings) -> Result<SettingsView> {
    run(app, move |app, v| {
        let old = v.pipeline.settings();
        // Written only here, by `update`; the interface may hold an older copy.
        settings.update_checked = old.update_checked;
        settings.update_skipped = old.update_skipped.clone();
        let global = |s: &Settings| global_shortcuts(s).map(|g| g.0.to_owned());
        let (new_keys, old_keys) = (global(&settings), global(&old));
        if new_keys != old_keys {
            let failed = apply_shortcuts(app, &settings);
            // One that was already unavailable must not stop the user from changing another.
            if let Some((_, reason)) = failed.into_iter().find(|f| !old_keys.contains(&f.0)) {
                apply_shortcuts(app, &old);
                return Err(Error::Invalid(reason));
            }
        }
        v.pipeline.update_settings(settings.clone())?;
        if settings.theme != old.theme {
            apply_theme(app, settings.theme);
        }
        // Searching PDFs looks through the watched folders again for those already there.
        if settings.watched_folders != old.watched_folders || settings.search_pdfs && !old.search_pdfs {
            apply_watched_folders(app, &settings.watched_folders);
        }
        if settings.interface_language() != old.interface_language() {
            screenvault_core::i18n::set_language(settings.interface_language());
            if let (Some(tray), Ok(menu)) = (app.tray_by_id("main"), crate::tray_menu(app)) {
                let _ = tray.set_menu(Some(menu));
            }
        }
        let view = view(app, v);
        let _ = app.emit("settings-changed", &view);
        Ok(view)
    })
    .await
}

#[tauri::command]
pub async fn update_check(app: AppHandle, asked: bool) -> Result<Option<update::Found>> {
    update::check(&app, asked).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn update_answer(app: AppHandle, skip: bool) -> Result<()> {
    update::answer(&app, skip).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn update_install(app: AppHandle) -> Result<()> {
    update::install(&app).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_launch_at_login(app: AppHandle, on: bool) -> Result<SettingsView> {
    run(app, move |app, v| {
        let auto = app.autolaunch();
        if on { auto.enable() } else { auto.disable() }.map_err(msg)?;
        Ok(view(app, v))
    })
    .await
}

/// Cloud service that syncs a folder the user is about to choose, if any.
#[tauri::command]
pub fn check_folder(path: PathBuf) -> Option<&'static str> {
    cloud_provider(&path)
}

/// Where Windows saves its own screenshots, if that folder exists.
#[tauri::command]
pub fn screenshots_folder(app: AppHandle) -> Option<PathBuf> {
    app.path().picture_dir().ok().map(|p| p.join("Screenshots")).filter(|p| p.is_dir())
}

#[tauri::command]
pub async fn stats(app: AppHandle) -> Result<library::Stats> {
    run(app, |_, v| library::stats(&v.db, &v.pipeline.settings().cache_dir)).await
}

#[tauri::command]
pub async fn clear_cache(app: AppHandle) -> Result<()> {
    run(app, |_, v| library::clear_cache(&v.pipeline.settings().cache_dir)).await
}

#[tauri::command]
pub async fn progress(app: AppHandle) -> Result<Progress> {
    run(app, |_, v| v.pipeline.progress()).await
}

#[tauri::command]
pub async fn set_paused(app: AppHandle, paused: bool) -> Result<()> {
    run(app, move |_, v| {
        v.pipeline.set_paused(paused);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn ocr_languages(app: AppHandle) -> Result<Vec<ocr::Language>> {
    run(app, |_, _| Ok(ocr::languages())).await
}

/// Languages Windows can learn to read, and adding one (Windows asks the user first).
#[tauri::command]
pub async fn ocr_addable(app: AppHandle) -> Result<Vec<ocr::Language>> {
    run(app, |_, _| Ok(crate::languages::addable())).await
}

#[tauri::command]
pub async fn add_ocr_language(app: AppHandle, tag: String) -> Result<Vec<ocr::Language>> {
    run(app, move |_, _| {
        crate::languages::add(&tag)?;
        Ok(ocr::languages())
    })
    .await
}

// ---------------------------------------------------------------- picture search

#[derive(Serialize)]
pub struct PicturesState {
    /// The model has been downloaded.
    ready: bool,
    downloading: bool,
    /// Bytes to download.
    size: u64,
}

#[tauri::command]
pub async fn pictures_state(app: AppHandle) -> Result<PicturesState> {
    run(app, |_, v| {
        Ok(PicturesState {
            ready: v.pictures.eyes.is_ready(),
            downloading: v.downloading.load(Relaxed),
            size: screenvault_core::vision::download_size(),
        })
    })
    .await
}

/// Downloads the model, then starts studying the library. The only thing in ScreenVault that uses the
/// network, and only when the user asks for it.
#[tauri::command]
pub async fn pictures_download(app: AppHandle) -> Result<()> {
    run(app, |app, v| {
        if v.downloading.swap(true, Relaxed) {
            return Ok(());
        }
        let last = Mutex::new(Instant::now());
        let result = v.pictures.eyes.download(&|done| {
            let mut last = last.lock().unwrap();
            if last.elapsed() > Duration::from_millis(150) {
                *last = Instant::now();
                let _ = app.emit("pictures-progress", done);
            }
            v.downloading.load(Relaxed)
        });
        v.downloading.store(false, Relaxed);
        result?;
        v.pictures.set_enabled(v.pipeline.settings().picture_search);
        v.pipeline.wake();
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn pictures_cancel(app: AppHandle) -> Result<()> {
    run(app, |_, v| {
        v.downloading.store(false, Relaxed);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn pictures_remove(app: AppHandle) -> Result<()> {
    run(app, |_, v| v.pictures.eyes.remove()).await
}

/// Called when a search is about to be typed.
#[tauri::command]
pub async fn pictures_warm(app: AppHandle) -> Result<()> {
    run(app, |_, v| {
        if v.pictures.is_active() {
            v.pictures.eyes.warm_up();
        }
        Ok(())
    })
    .await
}

// ---------------------------------------------------------------- long-running jobs

#[derive(Clone, Serialize)]
struct Job {
    name: &'static str,
    done: usize,
    total: usize,
}

/// Progress callback that reports to the interface at most ten times a second.
fn reporter(app: &AppHandle, name: &'static str) -> impl Fn(usize, usize) {
    let app = app.clone();
    let last = Mutex::new(Instant::now());
    move |done, total| {
        let mut last = last.lock().unwrap();
        if done == total || last.elapsed() > Duration::from_millis(100) {
            *last = Instant::now();
            let _ = app.emit("job", Job { name, done, total });
        }
    }
}

#[tauri::command]
pub async fn backup(app: AppHandle, parent: PathBuf) -> Result<bk::Report> {
    run(app, move |app, v| {
        let mut report = bk::create(&v.db, &parent, &reporter(app, "Backing up"))?;
        // Locked screenshots go along, still locked.
        report.done += vault::back_up(&locked::folder(app)?, &report.folder)?;
        Ok(report)
    })
    .await
}

#[tauri::command]
pub async fn restore(app: AppHandle, folder: PathBuf) -> Result<bk::Report> {
    run(app, move |app, v| {
        let mut report = bk::restore(&v.db, &v.pipeline.settings().storage_dir, &folder, &reporter(app, "Restoring"));
        if let Ok(r) = &mut report {
            let (back, left) = vault::restore(&v.db, &locked::folder(app)?, &folder)?;
            r.done += back;
            if left > 0 {
                r.failed.push((format!("{left} locked screenshots"), "They belong to a vault with another password.".into()));
            }
        }
        v.pipeline.wake();
        let _ = app.emit("items-added", ());
        report
    })
    .await
}

#[tauri::command]
pub async fn export(app: AppHandle, ids: Vec<i64>, folder: PathBuf) -> Result<bk::Report> {
    run(app, move |app, v| bk::export(&v.db, &ids, &folder, &reporter(app, "Exporting"))).await
}

/// Puts screenshots into one PDF file, in the order given.
#[tauri::command]
pub async fn make_pdf(app: AppHandle, ids: Vec<i64>, path: PathBuf, page: pdf::PageSize) -> Result<bk::Report> {
    // Only ever a PDF, whatever name came back from the dialog.
    let path = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) { path } else { path.with_extension("pdf") };
    run(app, move |app, v| pdf::make(&v.db, &ids, &path, page, &reporter(app, "Making the PDF"))).await
}

/// Moves existing images into the current storage folder.
#[tauri::command]
pub async fn relocate(app: AppHandle) -> Result<bk::Report> {
    run(app, move |app, v| {
        let report = bk::relocate(&v.db, &v.pipeline.settings().storage_dir, &reporter(app, "Moving"));
        v.pipeline.wake();
        report
    })
    .await
}

// ---------------------------------------------------------------- the vault

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultStatus {
    exists: bool,
    open: bool,
    count: i64,
}

fn vault_status_of(v: &Vault) -> CoreResult<VaultStatus> {
    Ok(VaultStatus { exists: vault::exists(&v.db)?, open: v.locked.is_open(), count: vault::count(&v.db)? })
}

#[tauri::command]
pub async fn vault_status(app: AppHandle) -> Result<VaultStatus> {
    run(app, |_, v| vault_status_of(v)).await
}

#[tauri::command]
pub async fn vault_create(app: AppHandle, password: String) -> Result<VaultStatus> {
    run(app, move |_, v| {
        v.locked.set(vault::create(&v.db, &password)?);
        vault_status_of(v)
    })
    .await
}

#[tauri::command]
pub async fn vault_unlock(app: AppHandle, password: String) -> Result<VaultStatus> {
    run(app, move |_, v| {
        v.locked.set(vault::unlock(&v.db, &password)?);
        vault_status_of(v)
    })
    .await
}

#[tauri::command]
pub fn vault_lock(app: AppHandle) {
    locked::lock(&app);
}

#[tauri::command]
pub async fn vault_list(app: AppHandle) -> Result<Vec<vault::Entry>> {
    run(app, |_, v| v.locked.with(|key| vault::list(&v.db, key))).await
}

/// Moves screenshots into the vault, which must be open.
#[tauri::command]
pub async fn vault_add(app: AppHandle, ids: Vec<i64>) -> Result<vault::Moved> {
    run(app, move |app, v| {
        let dir = locked::folder(app)?;
        let cache = v.pipeline.settings().cache_dir;
        let moved = v.locked.with(|key| vault::lock(&v.db, key, &dir, &cache, &ids))?;
        v.locked.remember_originals(moved.originals.clone());
        Ok(moved)
    })
    .await
}

/// Deletes, after the user said so, the readable originals that the last move into the vault left behind.
/// Only those: any other path is ignored.
#[tauri::command]
pub async fn vault_wipe_originals(app: AppHandle, paths: Vec<PathBuf>) -> Result<Vec<(String, String)>> {
    run(app, move |_, v| Ok(vault::wipe_originals(&v.locked.take_originals(&paths)))).await
}

#[tauri::command]
pub async fn vault_take_out(app: AppHandle, ids: Vec<String>) -> Result<vault::Moved> {
    run(app, move |app, v| {
        let dir = locked::folder(app)?;
        let storage = v.pipeline.settings().storage_dir;
        let moved = v.locked.with(|key| vault::take_out(&v.db, key, &dir, &storage, &ids))?;
        if moved.done > 0 {
            v.pipeline.wake();
            let _ = app.emit("items-added", ());
        }
        Ok(moved)
    })
    .await
}

#[tauri::command]
pub async fn vault_delete(app: AppHandle, ids: Vec<String>) -> Result<usize> {
    run(app, move |app, v| {
        let dir = locked::folder(app)?;
        v.locked.with(|_| vault::delete(&v.db, &dir, &ids))
    })
    .await
}

#[tauri::command]
pub async fn vault_change_password(app: AppHandle, old: String, new: String) -> Result<()> {
    run(app, move |_, v| vault::change_password(&v.db, &old, &new)).await
}

// ---------------------------------------------------------------- tables, cleanup, trimming

/// Copies the table in a picture, as rows and columns. For a PDF, the table on its first page.
#[tauri::command]
pub async fn copy_table(app: AppHandle, id: i64) -> Result<cap::Copied> {
    run(app, move |app, v| {
        let image = screenvault_core::imaging::decode(&existing_file(v, id)?)?;
        cap::copy_table_of(app, &image)
    })
    .await
}

#[tauri::command]
pub async fn cleanup_suggestions(app: AppHandle) -> Result<Vec<cleanup::Group>> {
    run(app, |_, v| cleanup::suggest(&v.db, screenvault_core::now_ms())).await
}

/// Where the links in a picture are, to click them right there. Read again from the picture: positions are
/// not kept. Remembered for the last few pictures.
#[tauri::command]
pub async fn link_spots(app: AppHandle, id: i64) -> Result<Vec<facts::Spot>> {
    static SEEN: Mutex<Vec<(i64, Vec<facts::Spot>)>> = Mutex::new(Vec::new());
    if let Some((_, spots)) = SEEN.lock().unwrap().iter().find(|s| s.0 == id) {
        return Ok(spots.clone());
    }
    let spots = run(app, move |_, v| {
        let image = screenvault_core::imaging::decode(&existing_file(v, id)?)?;
        let words = ocr::open(&v.pipeline.settings().ocr_language)?.words(&image)?;
        Ok(facts::link_spots(&words, image.width(), image.height()))
    })
    .await?;
    let mut seen = SEEN.lock().unwrap();
    seen.push((id, spots.clone()));
    if seen.len() > 30 {
        seen.remove(0);
    }
    Ok(spots)
}

/// Opens the page a phone can send screenshots to, on the home network, while the window shows its code.
#[tauri::command]
pub async fn phone_start(app: AppHandle) -> Result<crate::phone::Session> {
    run(app, |app, _| crate::phone::start(app)).await
}

/// The same page, with screenshots ready to be saved on the phone.
#[tauri::command]
pub async fn phone_share(app: AppHandle, ids: Vec<i64>) -> Result<crate::phone::Session> {
    run(app, move |app, _| crate::phone::share(app, &ids)).await
}

#[tauri::command]
pub fn phone_stop() {
    crate::phone::stop();
}

/// How long a GIF plays, in ms: imported ones have no length in the library.
#[tauri::command]
pub async fn gif_length(app: AppHandle, id: i64) -> Result<u64> {
    run(app, move |_, v| screenvault_core::animation::length(&existing_file(v, id)?)).await
}

/// Saves the part of a recording from `from` to `to` ms as a new one next to it. The original stays.
#[tauri::command]
pub async fn trim(app: AppHandle, id: i64, from: u64, to: u64) -> Result<i64> {
    run(app, move |_, v| {
        let path = existing_file(v, id)?;
        let (_, format) = library::locate(&v.db, id)?;
        let settings = v.pipeline.settings();
        std::fs::create_dir_all(&settings.cache_dir)?;
        let out = settings.cache_dir.join(format!("trimming-{id}.{format}"));
        let _ = std::fs::remove_file(&out);
        match format.as_str() {
            "mp4" => screenvault_core::video::trim(&path, &out, from, to, settings.video_quality)?,
            "gif" => screenvault_core::animation::trim(&path, &out, from, to)?,
            _ => return Err(Error::Invalid("Only videos and GIFs can be trimmed.".into())),
        }
        let added = v.pipeline.add_trimmed(&out, (to - from) as i64, id);
        let _ = std::fs::remove_file(&out);
        added
    })
    .await
}
