#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod capture;
mod clips;
#[cfg(windows)]
mod loopback;
mod recorder;
mod ring;
mod settings;

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use recorder::{Recorder, Status};
use settings::Settings;

struct App {
    recorder: Arc<Recorder>,
    settings_file: PathBuf,
    log_file: PathBuf,
    hotkey_ok: Mutex<bool>,
    /// Nur ein Speichervorgang gleichzeitig.
    saving: Mutex<()>,
}

impl App {
    fn settings(&self) -> Settings {
        self.recorder.settings.lock().unwrap().clone()
    }
}

#[derive(Serialize)]
struct View {
    status: Status,
    buffered: f64,
    settings: Settings,
    hotkey_ok: bool,
}

#[tauri::command]
fn state(app: State<App>) -> View {
    View {
        status: app.recorder.status.lock().unwrap().clone(),
        buffered: app.recorder.ring.lock().unwrap().buffered(Instant::now()).as_secs_f64(),
        settings: app.settings(),
        hotkey_ok: *app.hotkey_ok.lock().unwrap(),
    }
}

#[tauri::command(async)]
fn list_clips(app: State<App>) -> Vec<clips::Clip> {
    clips::list(&app.settings().dir)
}

#[tauri::command]
fn save_clip(handle: AppHandle) {
    save(&handle);
}

#[tauri::command]
fn set_paused(app: State<App>, paused: bool) {
    app.recorder.paused.store(paused, Ordering::Relaxed);
}

#[tauri::command(async)]
fn delete_clip(app: State<App>, name: String) -> Result<(), String> {
    let path = clips::resolve(&app.settings().dir, &name)?;
    trash::delete(path).map_err(|e| format!("Clip nicht gelöscht: {e}"))
}

#[tauri::command(async)]
fn show_clip(app: State<App>, name: String) -> Result<(), String> {
    let path = clips::resolve(&app.settings().dir, &name)?;
    tauri_plugin_opener::reveal_item_in_dir(path).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn open_folder(app: State<App>) -> Result<(), String> {
    let dir = app.settings().dir;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    tauri_plugin_opener::open_path(dir, None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn open_log(app: State<App>) -> Result<(), String> {
    tauri_plugin_opener::open_path(&app.log_file, None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn pick_folder(handle: AppHandle, app: State<App>) -> Option<PathBuf> {
    let dialog = handle.dialog().file().set_title("Clip-Ordner wählen").set_directory(app.settings().dir);
    dialog.blocking_pick_folder()?.into_path().ok()
}

#[tauri::command(async)]
fn set_settings(handle: AppHandle, app: State<App>, settings: Settings) -> Result<(), String> {
    let new = settings.checked();
    let old = app.settings();
    allow_playback(&handle, &new.dir)?;
    if new.hotkey != old.hotkey {
        let shortcuts = handle.global_shortcut();
        shortcuts
            .register(new.hotkey.as_str())
            .map_err(|_| "Diese Taste ist schon belegt. Nimm eine andere.".to_string())?;
        let _ = shortcuts.unregister(old.hotkey.as_str());
        *app.hotkey_ok.lock().unwrap() = true;
    }
    app.recorder.ring.lock().unwrap().set_keep(Duration::from_secs(new.seconds));
    *app.recorder.settings.lock().unwrap() = new.clone();
    if (new.fps, new.mbit) != (old.fps, old.mbit) {
        app.recorder.restart.store(true, Ordering::Relaxed);
    }
    new.save(&app.settings_file)
}

/// Die Oberfläche darf nur Videos aus dem Clip-Ordner laden.
fn allow_playback(handle: &AppHandle, dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir)
        .map_err(|e| e.to_string())
        .and_then(|()| handle.asset_protocol_scope().allow_directory(dir, false).map_err(|e| e.to_string()))
        .map_err(|e| format!("Der Ordner {} lässt sich nicht verwenden: {e}", dir.display()))
}

fn save(handle: &AppHandle) {
    let handle = handle.clone();
    std::thread::spawn(move || {
        let app = handle.state::<App>();
        let _one_at_a_time = app.saving.lock().unwrap();
        let snapshot = app.recorder.ring.lock().unwrap().snapshot();
        let result = snapshot
            .ok_or("Es ist noch nichts aufgenommen.".to_string())
            .and_then(|ts| clips::save(&ts, &app.settings().dir));
        match result {
            Ok(path) => {
                beep();
                let _ = handle.emit("clip-saved", path.file_name().and_then(|n| n.to_str()));
            }
            Err(message) => {
                capture::log(&message);
                let _ = handle.emit("clip-failed", message);
            }
        }
    });
}

/// Im Spiel ist das Fenster nicht zu sehen, deshalb eine hörbare Bestätigung.
fn beep() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
        MessageBeep(windows_sys::Win32::UI::WindowsAndMessaging::MB_OK);
    }
}

fn show_window(handle: &AppHandle) {
    if let Some(window) = handle.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let handle = app.handle().clone();
    let log_file = app.path().app_log_dir()?.join("clipper.log");
    capture::open_log(&log_file);

    let settings_file = app.path().app_config_dir()?.join("settings.json");
    let settings = Settings::load(&settings_file);
    if let Err(e) = allow_playback(&handle, &settings.dir) {
        capture::log(&e);
    }
    let hotkey = handle.global_shortcut().register(settings.hotkey.as_str());
    if let Err(e) = &hotkey {
        capture::log(&format!("Hotkey {}: {e}", settings.hotkey));
    }

    let recorder = Arc::new(Recorder::new(settings));
    app.manage(App {
        recorder: recorder.clone(),
        settings_file,
        log_file,
        hotkey_ok: Mutex::new(hotkey.is_ok()),
        saving: Mutex::new(()),
    });
    std::thread::spawn(move || recorder.run());

    let open = MenuItem::with_id(app, "open", "Öffnen", true, None::<&str>)?;
    let clip = MenuItem::with_id(app, "clip", "Clip speichern", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Beenden", true, None::<&str>)?;
    TrayIconBuilder::new()
        .icon(app.default_window_icon().unwrap().clone())
        .tooltip("clipper")
        .menu(&Menu::with_items(app, &[&open, &clip, &quit])?)
        .show_menu_on_left_click(false)
        .on_menu_event(|handle, event| match event.id.as_ref() {
            "open" => show_window(handle),
            "clip" => save(handle),
            _ => handle.exit(0),
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, .. } = event {
                show_window(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

fn main() {
    tauri::Builder::default()
        // Muss das erste Plugin sein: Ein zweiter Start holt nur das laufende Fenster nach vorn.
        .plugin(tauri_plugin_single_instance::init(|handle, _, _| show_window(handle)))
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|handle, _, event| {
                    if event.state() == ShortcutState::Pressed {
                        save(handle);
                    }
                })
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            state, list_clips, save_clip, set_paused, delete_clip, show_clip, open_folder, open_log, pick_folder,
            set_settings
        ])
        .on_window_event(|window, event| {
            // Schließen heißt weiter aufnehmen. Beenden geht über das Tray-Menü.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .setup(setup)
        .run(tauri::generate_context!())
        .expect("Tauri konnte nicht starten");
}
