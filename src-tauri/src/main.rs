//! Desktop shell: window, tray, shortcut, and the bridge between the interface and the engine.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod address;
mod capture;
mod clicks;
mod commands;
mod editor;
mod media;
mod print_screen;
mod update;
mod program;
mod languages;
mod locked;
mod paste;
mod phone;
mod portable;
mod quick;
mod record;
mod scroll;
mod snip;
mod steps;
mod window;
mod windows_tool;

use screenvault_core::db::Db;
use screenvault_core::pictures::Pictures;
use screenvault_core::pipeline::{Event, Pipeline};
use screenvault_core::search::Searcher;
use screenvault_core::settings::{Settings, Theme};
use screenvault_core::vision::Eyes;
use screenvault_core::watch::FolderWatcher;
use snip::{HudButton, Mode};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use screenvault_core::i18n::tr;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent};
pub use window::show_main as show_window;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

/// Argument used when Windows starts the app at sign-in: no window, only the tray icon.
const HIDDEN: &str = "--hidden";

pub struct Vault {
    pub db: Arc<Db>,
    pub pipeline: Pipeline,
    pub searcher: Searcher,
    /// Separate, so that Quick Find and the main window do not cancel each other's searches.
    pub quick_searcher: Searcher,
    pub watcher: Mutex<Option<FolderWatcher>>,
    /// Things the user should know about but that must not stop the app, shown in Settings.
    pub watch_problems: Mutex<Vec<String>>,
    pub shortcut_problems: Mutex<Vec<String>>,
    pub capturing: AtomicBool,
    /// Absent if it could not start; capturing then falls back to the Windows tool.
    pub snipper: Option<snip::Snipper>,
    /// Stops the recording or scrolling capture in progress.
    pub session: Mutex<Option<Sender<HudButton>>>,
    /// When the last one ended.
    pub session_ended: Mutex<Option<Instant>>,
    /// Captures and recordings on their way into the library.
    pub saving: AtomicUsize,
    /// Only what must not be lost is still done.
    pub quitting: AtomicBool,
    /// The picture in the editor.
    pub draft: Mutex<Option<editor::Draft>>,
    pub pictures: Arc<Pictures>,
    /// The picture model is being downloaded; clearing this stops it.
    pub downloading: AtomicBool,
    pub windows: window::Windows,
    pub updates: update::Updates,
    /// The vault, while it is unlocked.
    pub locked: locked::Open,
}

impl Vault {
    /// Gives back memory that only an open window needs.
    pub fn rest(&self) {
        self.searcher.rest();
        self.quick_searcher.rest();
        self.pictures.rest();
        self.db.rest();
    }
}

/// Visible and outside AppData on purpose: these are the user's pictures, so neither an uninstaller
/// nor a cleanup tool should consider them disposable. Not in Pictures, which is often cloud-synced.
/// The portable copy keeps them next to itself.
pub(crate) fn data_dir(app: &AppHandle) -> tauri::Result<PathBuf> {
    match (std::env::var_os("SCREENVAULT_DATA"), portable::data()) {
        (Some(dir), _) => Ok(dir.into()),
        (None, Some(dir)) => Ok(dir.to_owned()),
        (None, None) => Ok(app.path().home_dir()?.join("ScreenVault")),
    }
}

/// After signing in, Windows and other programs are still starting. What is left to process can wait.
const QUIET_START: Duration = Duration::from_secs(60);

fn setup(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let dir = data_dir(app)?;
    let db = Arc::new(Db::open(&dir.join("library.db"))?);
    if portable::data() == Some(dir.as_path()) {
        // Its drive may have another letter today, or it may have been copied to another computer.
        if let Some(before) = screenvault_core::moved::follow(&db, &dir)? {
            eprintln!("the library moved from {} to {}", before.display(), dir.display());
        }
    }
    let settings = Settings::load(&db, &dir)?;
    screenvault_core::i18n::set_language(settings.interface_language());
    if !settings.tour_done {
        // A new library: its first collections get names in the language of the interface.
        let _ = screenvault_core::organize::name_starting_collections(&db, settings.interface_language());
    }
    let handle = app.clone();
    let sink = move |event: Event| {
        // Failing to notify only means the window is gone.
        let _ = match event {
            Event::Progress(p) => handle.emit("progress", p),
            Event::ItemsChanged(ids) => handle.emit("items-changed", ids),
            Event::ItemsAdded => handle.emit("items-added", ()),
            Event::ImportFinished(s) => handle.emit("import-finished", s),
        };
    };
    let hidden = std::env::args().any(|a| a == HIDDEN);
    let model = match portable::program_data() {
        Some(dir) => dir.join("model"),
        None => app.path().app_local_data_dir()?.join("model"),
    };
    let pictures = Arc::new(Pictures::new(Eyes::new(app.path().resource_dir()?.join("runtime"), model)));
    let pipeline = Pipeline::with_pictures(db.clone(), settings.clone(), Box::new(sink), Some(pictures.clone()))?;
    let (waiting, cache) = (pipeline.clone(), settings.cache_dir.clone());
    std::thread::spawn(move || {
        std::thread::sleep(if hidden { QUIET_START } else { Duration::ZERO });
        remove_unfinished_recordings(&cache, STARTED.elapsed());
        waiting.begin();
    });
    let handle = app.clone();
    let shooter = app.clone();
    let snipper = snip::Snipper::start(
        move |id| window::show_item(&handle, id),
        move || capture::start(&shooter, Mode::Image, false),
    );
    app.manage(Vault {
        db,
        pipeline,
        searcher: Searcher::with_pictures(pictures.clone()),
        quick_searcher: Searcher::with_pictures(pictures.clone()),
        watcher: Mutex::new(None),
        watch_problems: Mutex::default(),
        shortcut_problems: Mutex::default(),
        capturing: AtomicBool::new(false),
        snipper: snipper.inspect_err(|e| eprintln!("{e}")).ok(),
        session: Mutex::default(),
        session_ended: Mutex::default(),
        saving: AtomicUsize::new(0),
        quitting: AtomicBool::new(false),
        draft: Mutex::default(),
        pictures,
        downloading: AtomicBool::new(false),
        windows: window::Windows::default(),
        updates: update::Updates::default(),
        locked: locked::Open::default(),
    });
    locked::watch(app);
    if !apply_shortcuts(app, &settings).is_empty() {
        retry_shortcuts(app);
    }
    let (wanted, pressed) = (app.clone(), app.clone());
    print_screen::answer_over_admin_windows(
        move || print_screen_action(&wanted).is_some() && !wanted.state::<Vault>().capturing.load(Ordering::Acquire),
        move || {
            if let Some(action) = print_screen_action(&pressed) {
                action(&pressed);
            }
        },
    );
    apply_watched_folders(app, &settings.watched_folders);
    build_tray(app)?;
    if !hidden {
        show_window(app);
    }
    Ok(())
}

/// Left over if ScreenVault was ended while recording. They lack the part that makes them playable.
/// Those of this run are younger than it and may still be in progress.
fn remove_unfinished_recordings(cache: &std::path::Path, age: Duration) {
    for entry in std::fs::read_dir(cache).into_iter().flatten().flatten() {
        let modified = entry.metadata().and_then(|m| m.modified()).ok();
        let old = modified.and_then(|m| m.elapsed().ok()).is_some_and(|e| e > age);
        if old && entry.file_name().to_string_lossy().starts_with("recording-") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

pub fn apply_theme(app: &AppHandle, theme: Theme) {
    let (theme, _) = window::look(theme);
    for w in app.webview_windows().values() {
        let _ = w.set_theme(theme);
    }
}

/// A key combination and what it does.
type GlobalShortcut<'a> = (&'a str, fn(&AppHandle));

/// Every shortcut that works in other programs, too.
pub fn global_shortcuts(s: &Settings) -> [GlobalShortcut<'_>; 11] {
    // One key cannot be registered twice.
    let extra = s.print_screen && s.capture_shortcut != print_screen::KEY;
    [
        (if extra { print_screen::KEY } else { "" }, |app| capture::start(app, Mode::Image, false)),
        (&s.capture_shortcut, |app| capture::start(app, Mode::Image, false)),
        (&s.edit_shortcut, |app| capture::start(app, Mode::Edit, false)),
        (&s.text_shortcut, |app| capture::start(app, Mode::Text, false)),
        (&s.scroll_shortcut, |app| capture::start(app, Mode::Scroll, false)),
        (&s.record_shortcut, |app| capture::start(app, Mode::Video, false)),
        (&s.screen_shortcut, |app| capture::screen(app, false)),
        (&s.ink_shortcut, |app| capture::ink(app, false)),
        (&s.steps_shortcut, |app| capture::steps(app, false)),
        (&s.quick_shortcut, quick::toggle),
        (&s.paste_shortcut, paste::toggle),
    ]
}

/// What the Print Screen key does, if ScreenVault has it.
fn print_screen_action(app: &AppHandle) -> Option<fn(&AppHandle)> {
    let settings = app.state::<Vault>().pipeline.settings();
    let action = global_shortcuts(&settings).into_iter().find(|g| g.0 == print_screen::KEY).map(|g| g.1);
    action
}

/// Registers the global shortcuts, replacing earlier ones. Returns each one that failed, with the reason.
pub fn apply_shortcuts(app: &AppHandle, s: &Settings) -> Vec<(String, String)> {
    let manager = app.global_shortcut();
    let _ = manager.unregister_all();
    if global_shortcuts(s).iter().any(|g| g.0 == print_screen::KEY) {
        print_screen::take();
    } else {
        print_screen::give_back();
    }
    let mut problems = Vec::new();
    for (shortcut, action) in global_shortcuts(s) {
        if shortcut.is_empty() {
            continue;
        }
        let register = || {
            manager.on_shortcut(shortcut, move |app, _, event| {
                if event.state() == ShortcutState::Pressed {
                    action(app);
                }
            })
        };
        let mut registered = register();
        if shortcut == print_screen::KEY {
            let started = Instant::now();
            while registered.is_ok() && !print_screen::is_held() && started.elapsed() < Duration::from_secs(2) {
                let _ = manager.unregister(shortcut);
                std::thread::sleep(Duration::from_millis(20));
                registered = register();
            }
            if registered.is_ok() && !print_screen::is_held() {
                keep_trying_print_screen(app, action);
            }
        }
        if let Err(e) = registered {
            eprintln!("shortcut {shortcut}: {e}");
            let name = if shortcut == print_screen::KEY { "Print Screen" } else { shortcut };
            let reason = format!("“{name}” could not be set up. Another program is probably using it.");
            problems.push((shortcut.to_owned(), reason));
        }
    }
    *app.state::<Vault>().shortcut_problems.lock().unwrap() = problems.iter().map(|p| p.1.clone()).collect();
    problems
}

/// Windows sometimes takes longer than usual to let go of Print Screen after its setting changed; until
/// then it accepts the registration but never delivers the key. Asks again for a while, in the background.
fn keep_trying_print_screen(app: &AppHandle, action: fn(&AppHandle)) {
    let app = app.clone();
    std::thread::spawn(move || {
        for _ in 0..60 {
            std::thread::sleep(Duration::from_millis(500));
            let still_wanted = global_shortcuts(&app.state::<Vault>().pipeline.settings()).iter().any(|g| g.0 == print_screen::KEY);
            if !still_wanted || print_screen::is_held() {
                return;
            }
            let manager = app.global_shortcut();
            let _ = manager.unregister(print_screen::KEY);
            let _ = manager.on_shortcut(print_screen::KEY, move |app, _, event| {
                if event.state() == ShortcutState::Pressed {
                    action(app);
                }
            });
        }
    });
}

/// Right after signing in, while Windows is still starting, it sometimes refuses every shortcut for a
/// moment. Asking again a little later then works; the settings page hears when it does.
fn retry_shortcuts(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        for wait in [3, 7, 15, 30, 60] {
            std::thread::sleep(Duration::from_secs(wait));
            let vault = app.state::<Vault>();
            let failed = apply_shortcuts(&app, &vault.pipeline.settings());
            let _ = app.emit("settings-changed", commands::view(&app, &vault));
            if failed.is_empty() {
                return;
            }
        }
    });
}

pub fn apply_watched_folders(app: &AppHandle, folders: &[PathBuf]) {
    let vault = app.state::<Vault>();
    let mut problems = Vec::new();
    let mut watcher = None;
    if !folders.is_empty() {
        match FolderWatcher::start(vault.pipeline.clone(), folders) {
            Ok((w, failed)) => {
                watcher = Some(w);
                problems = failed.into_iter().map(|(p, e)| format!("{}: {e}", p.display())).collect();
            }
            Err(e) => problems.push(e.to_string()),
        }
    }
    *vault.watcher.lock().unwrap() = watcher;
    *vault.watch_problems.lock().unwrap() = problems;
}

/// The tray menu, in the language of the interface.
pub fn tray_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let item = |id: &str, text: &str| MenuItem::with_id(app, id, tr(text), true, None::<&str>);
    let open = item("open", "Open ScreenVault")?;
    let shot = item("capture", "Capture screenshot")?;
    let text = item("text", "Copy text from screen")?;
    let record = item("record", "Start or stop recording")?;
    let ink = item("ink", "Draw on the screen")?;
    let steps = item("steps", "Make a step guide")?;
    let timer = item("timer", "Screenshot with timer")?;
    let find = item("find", "Quick Find")?;
    let leave = item("quit", "Quit")?;
    Menu::with_items(app, &[&open, &find, &shot, &timer, &text, &record, &ink, &steps, &leave])
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let mut tray = TrayIconBuilder::with_id("main")
        .tooltip("ScreenVault")
        .menu(&tray_menu(app)?)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, e| match e.id.as_ref() {
            "open" => show_window(app),
            "capture" => capture::start(app, Mode::Image, false),
            "text" => capture::start(app, Mode::Text, false),
            "record" => capture::start(app, Mode::Video, false),
            "ink" => capture::ink(app, false),
            "steps" => capture::steps(app, false),
            "timer" => capture::start_after(app, Mode::Image, false, true),
            "find" => quick::toggle(app),
            "quit" => quit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, e| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                show_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

/// Ends the app, first saving what exists nowhere else: a recording in progress and a capture that is
/// open in the editor.
fn quit(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let asked = Instant::now();
        app.state::<Vault>().quitting.store(true, Ordering::Release);
        capture::finish_session(&app);
        let _ = editor::close(&app, true);
        while app.state::<Vault>().saving.load(Ordering::Acquire) > 0 && asked.elapsed() < Duration::from_secs(60) {
            std::thread::sleep(Duration::from_millis(20));
        }
        app.exit(0);
    });
}

/// Shows a native message and exits; the interface may not exist yet.
fn fatal(message: &str) -> ! {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR};
        // SAFETY: both strings outlive the call, which blocks until the box is closed.
        unsafe { MessageBoxW(None, &HSTRING::from(message), &HSTRING::from("ScreenVault"), MB_ICONERROR) };
    }
    #[cfg(not(windows))]
    eprintln!("{message}");
    std::process::exit(1)
}

static STARTED: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);

/// Two threads hand out the work of all windows; the default is one per processor core. Threads that do
/// the work come and go as needed.
fn limit_threads() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(24)
        .thread_keep_alive(Duration::from_secs(5))
        .enable_all()
        .build();
    if let Ok(r) = runtime {
        // Lives as long as the program.
        tauri::async_runtime::set(Box::leak(Box::new(r)).handle().clone());
    }
}

fn main() {
    let _ = *STARTED;
    limit_threads();
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show_window(app)))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec![HIDDEN])))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .register_asynchronous_uri_scheme_protocol("sv", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            tauri::async_runtime::spawn_blocking(move || responder.respond(media::respond(&app, &request)));
        })
        .setup(|app| {
            if let Err(e) = setup(app.handle()) {
                // Without this the app would just vanish.
                fatal(&format!("The library could not be opened.\n\n{e}"));
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            let app = window.app_handle();
            let is_quick = window.label() == quick::LABEL;
            let is_paste = window.label() == paste::LABEL;
            match event {
                WindowEvent::Focused(false) if is_quick => quick::focus_lost(app),
                WindowEvent::Focused(false) if is_paste => paste::focus_lost(app),
                WindowEvent::CloseRequested { api, .. } => {
                    if window.label() == "main" {
                        locked::lock(app); // what is locked away is not left open behind a closed window
                        phone::stop(); // nor the page for the phone
                    }
                    let in_tray = app.try_state::<Vault>().is_some_and(|v| v.pipeline.settings().keep_in_tray);
                    if window.label() == editor::LABEL {
                        api.prevent_close();
                        // It may have to ask first. Without a picture there is nothing to ask about.
                        match app.state::<Vault>().draft.lock().unwrap().is_some() {
                            true => drop(window.emit("editor-close", ())),
                            false => window::close(app, editor::LABEL),
                        }
                    } else if is_quick || is_paste || in_tray {
                        api.prevent_close();
                        window::close(app, window.label());
                    } else {
                        quit(app); // hidden windows would otherwise keep the app alive
                    }
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::search,
            commands::count,
            commands::query_ids,
            commands::items,
            commands::detail,
            commands::rename,
            commands::set_text,
            commands::delete,
            commands::retry,
            commands::queue_ocr,
            commands::timeline,
            commands::labels,
            commands::label_create,
            commands::label_rename,
            commands::label_delete,
            commands::label_assign,
            commands::duplicates,
            commands::import,
            commands::capture,
            commands::edit,
            commands::editor_draft,
            commands::editor_ready,
            commands::editor_save,
            commands::editor_copy,
            commands::editor_close,
            commands::open_fact,
            commands::open_project,
            commands::pictures_state,
            commands::pictures_download,
            commands::pictures_cancel,
            commands::pictures_remove,
            commands::pictures_warm,
            commands::show_in_main,
            commands::take_opening,
            commands::hide_quick,
            commands::hide_paste,
            commands::ocr_addable,
            commands::add_ocr_language,
            commands::paste_pick,
            commands::toggle_quick,
            commands::set_favorite,
            commands::label_color,
            commands::saved_create,
            commands::saved_delete,
            commands::rules,
            commands::rule_count,
            commands::rule_create,
            commands::rule_delete,
            commands::set_launch_at_login,
            commands::update_check,
            commands::update_answer,
            commands::update_install,
            commands::paint_frame,
            commands::editor_private,
            commands::make_pdf,
            commands::paste_image,
            commands::copy_image,
            commands::copy_text,
            commands::pin_item,
            commands::copy_smaller,
            commands::pdf_pages,
            commands::vault_status,
            commands::vault_create,
            commands::vault_unlock,
            commands::vault_lock,
            commands::vault_list,
            commands::vault_add,
            commands::vault_wipe_originals,
            commands::vault_take_out,
            commands::vault_delete,
            commands::vault_change_password,
            commands::copy_table,
            commands::cleanup_suggestions,
            commands::trim,
            commands::gif_length,
            commands::link_spots,
            commands::phone_start,
            commands::phone_share,
            commands::phone_stop,
            commands::reveal,
            commands::open_file,
            commands::get_settings,
            commands::update_settings,
            commands::check_folder,
            commands::screenshots_folder,
            commands::stats,
            commands::clear_cache,
            commands::progress,
            commands::set_paused,
            commands::backup,
            commands::restore,
            commands::export,
            commands::relocate,
            commands::ocr_languages,
        ])
        .build(tauri::generate_context!());
    match app {
        Ok(app) => app.run(|app, event| match event {
            // The last window was given up; ScreenVault lives on in the tray.
            RunEvent::ExitRequested { api, code: None, .. } => api.prevent_exit(),
            // Without ScreenVault running, the key would do nothing useful. Unless Windows is shutting down and
            // starts ScreenVault again at sign-in: given back, the key would open the Windows tool until then.
            RunEvent::Exit => {
                use tauri_plugin_autostart::ManagerExt;
                let comes_back = print_screen::session_ending() && app.autolaunch().is_enabled().unwrap_or(false);
                if !comes_back {
                    print_screen::give_back();
                }
            }
            _ => {}
        }),
        Err(e) => fatal(&format!("ScreenVault could not start.\n\n{e}")),
    }
}
