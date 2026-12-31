#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod capture;
mod clips;
mod edit;
mod games;
mod overlay;
mod recorder;
mod ring;
mod settings;
mod share;
mod sources;
mod update;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use clips::Kind;
use recorder::{FinishedTape, Recorder, Status};
use settings::{Encoder, Settings, Sound};

/// Startparameter beim Autostart: gleich in den Infobereich.
const IN_TRAY: &str = "--tray";

struct App {
    recorder: Arc<Recorder>,
    settings_file: PathBuf,
    log_file: PathBuf,
    /// Tasten, die ein anderes Programm schon belegt.
    taken: Mutex<Vec<String>>,
    encoders: Mutex<Option<Vec<Encoder>>>,
    /// Nur ein Speichervorgang gleichzeitig.
    saving: Mutex<()>,
    job: Mutex<Option<Arc<edit::Job>>>,
    update: Mutex<Option<update::Update>>,
    /// Im Editor liegt ungespeicherte Arbeit, dann wird das Fenster nur versteckt.
    editing: AtomicBool,
}

impl App {
    fn settings(&self) -> Settings {
        self.recorder.settings.lock().unwrap().clone()
    }
}

type Outcome<T = ()> = Result<T, String>;

// ---------- Zustand und Einstellungen ----------

#[derive(Serialize)]
struct View {
    status: Status,
    paused: bool,
    buffered: f64,
    buffer_seconds: u64,
    taping: Option<u64>,
    game: Option<String>,
    settings: Settings,
    taken: Vec<String>,
    /// Bitrate in kbit/s inklusive Ton, für die Schätzung von Dateigröße und Speicherbedarf.
    kbit: u32,
    /// `None`, solange noch gesucht wird.
    encoders: Option<Vec<Encoder>>,
    update: Option<update::Update>,
    version: &'static str,
}

#[tauri::command(async)]
fn state(app: State<App>) -> View {
    let settings = app.settings();
    let status = app.recorder.status.lock().unwrap().clone();
    let height = match status {
        Status::Recording { height, .. } => height,
        _ if settings.resolution > 0 => settings.resolution,
        _ => 1080,
    };
    let tracks = if settings.audio.separate { 4 } else { 1 };
    // Eigene Zeile: Im Ausdruck unten bliebe der Puffer gesperrt, bis alle Felder fertig sind.
    let buffered = app.recorder.ring.lock().unwrap().buffered().as_secs_f64();
    View {
        status,
        paused: app.recorder.paused(),
        buffered,
        buffer_seconds: settings.buffer_seconds(),
        taping: app.recorder.taping_seconds(),
        game: app.recorder.game(),
        kbit: settings.kbit(height) + tracks * 160,
        settings,
        taken: app.taken.lock().unwrap().clone(),
        encoders: app.encoders.lock().unwrap().clone(),
        update: app.update.lock().unwrap().clone(),
        version: env!("CARGO_PKG_VERSION"),
    }
}

#[derive(Serialize)]
struct Choices {
    monitors: Vec<sources::Monitor>,
    windows: Vec<sources::Window>,
    outputs: Vec<String>,
    microphones: Vec<String>,
}

#[tauri::command(async)]
fn choices() -> Choices {
    let (outputs, microphones) = audio::devices();
    let mut windows = sources::windows();
    for window in &mut windows {
        window.exe = games::file_name(&window.exe).to_string();
    }
    Choices { monitors: sources::monitors(), windows, outputs, microphones }
}

#[tauri::command(async)]
fn set_settings(handle: AppHandle, app: State<App>, settings: Settings) -> Outcome {
    let new = settings.checked();
    let old = app.settings();
    allow_playback(&handle, &new.dir)?;
    if new.hotkeys() != old.hotkeys() {
        check_hotkeys(&new)?;
        let before = app.taken.lock().unwrap().clone();
        let _ = handle.global_shortcut().unregister_all();
        let taken = register_hotkeys(&handle, &new);
        // Eine neue Taste, die nicht geht, ist ein Fehler. Eine alte darf weiter klemmen.
        if let Some(key) = taken.iter().find(|k| !before.contains(k)) {
            let message = format!("{key} ist schon von einem anderen Programm belegt.");
            let _ = handle.global_shortcut().unregister_all();
            register_hotkeys(&handle, &old);
            return Err(message);
        }
        *app.taken.lock().unwrap() = taken;
    }
    if new.autostart != old.autostart {
        let launch = handle.autolaunch();
        let result = if new.autostart { launch.enable() } else { launch.disable() };
        result.map_err(|e| format!("Autostart nicht geändert: {e}"))?;
    }
    app.recorder.ring.lock().unwrap().set_keep(Duration::from_secs(new.buffer_seconds()));
    *app.recorder.settings.lock().unwrap() = new.clone();
    let picture = |s: &Settings| (s.resolution, s.fps, s.quality, s.encoder, s.audio.separate, s.audio.game_only);
    if picture(&new) != picture(&old) {
        app.recorder.interrupt();
    }
    let saved = new.save(&app.settings_file);
    if new.limit_gb != old.limit_gb || new.dir != old.dir {
        tidy(&new);
    }
    saved
}

fn check_hotkeys(settings: &Settings) -> Outcome {
    let keys = settings.hotkeys();
    for (i, key) in keys.iter().enumerate() {
        let parsed: Shortcut = key.parse().map_err(|_| format!("{key} lässt sich nicht als Taste verwenden."))?;
        if keys[..i].iter().any(|other| other.parse::<Shortcut>().is_ok_and(|o| o == parsed)) {
            return Err(format!("{key} ist doppelt vergeben."));
        }
    }
    Ok(())
}

/// Liefert die Tasten zurück, die nicht zu haben sind.
fn register_hotkeys(handle: &AppHandle, settings: &Settings) -> Vec<String> {
    let shortcuts = handle.global_shortcut();
    let failed = settings.hotkeys().into_iter().filter(|key| shortcuts.register(*key).is_err());
    failed.map(str::to_string).collect()
}

fn on_hotkey(handle: &AppHandle, pressed: &Shortcut) {
    let settings = handle.state::<App>().settings();
    let is = |keys: &str| keys.parse::<Shortcut>().is_ok_and(|s| s == *pressed);
    if let Some(shortcut) = settings.shortcuts.iter().find(|s| is(&s.keys)) {
        save(handle, shortcut.seconds, shortcut.sound);
    } else if is(&settings.record_key) {
        toggle_tape(handle);
    } else if is(&settings.screenshot_key) {
        take_screenshot(handle);
    }
}

#[tauri::command(async)]
fn set_paused(handle: AppHandle, app: State<App>, paused: bool) {
    app.recorder.set_paused(paused);
    refresh_tray(&handle);
}

#[tauri::command(async)]
fn pick_folder(handle: AppHandle, app: State<App>) -> Option<PathBuf> {
    let dialog = handle.dialog().file().set_title("Clip-Ordner wählen").set_directory(app.settings().dir);
    dialog.blocking_pick_folder()?.into_path().ok()
}

#[tauri::command(async)]
fn pick_music(handle: AppHandle) -> Option<PathBuf> {
    let dialog = handle.dialog().file().set_title("Musik wählen");
    let types = ["mp3", "m4a", "aac", "wav", "flac", "ogg", "opus"];
    let path = dialog.add_filter("Musik", &types).blocking_pick_file()?.into_path().ok()?;
    handle.asset_protocol_scope().allow_file(&path).ok()?;
    Some(path)
}

/// Die Oberfläche darf nur Dateien aus dem Clip-Ordner laden.
fn allow_playback(handle: &AppHandle, dir: &Path) -> Outcome {
    std::fs::create_dir_all(dir)
        .map_err(|e| e.to_string())
        .and_then(|()| handle.asset_protocol_scope().allow_directory(dir, true).map_err(|e| e.to_string()))
        .map_err(|e| format!("Der Ordner {} lässt sich nicht verwenden: {e}", dir.display()))
}

// ---------- Aufnehmen ----------

#[derive(Clone, Serialize)]
struct Saved {
    id: String,
    kind: Kind,
    message: String,
}

fn finish(handle: &AppHandle, kind: Kind, result: Outcome<String>, message: String) {
    let app = handle.state::<App>();
    let settings = app.settings();
    match result {
        Ok(id) => {
            if settings.sound {
                play_sound();
            }
            if settings.overlay {
                overlay::show(&message);
            }
            let _ = handle.emit_to("main", "saved", Saved { id, kind, message });
            tidy(&settings);
        }
        Err(message) => fail(handle, &message),
    }
}

fn fail(handle: &AppHandle, message: &str) {
    capture::log(message);
    if handle.state::<App>().settings().overlay {
        overlay::show(message);
    }
    let _ = handle.emit_to("main", "failed", message);
}

fn tidy(settings: &Settings) {
    if settings.limit_gb > 0 {
        clips::enforce_limit(&settings.dir, settings.limit_gb as u64 * 1_000_000_000);
    }
}

fn length_name(seconds: u64) -> String {
    match (seconds / 60, seconds % 60) {
        (0, s) => format!("{s} Sekunden"),
        (1, 0) => "1 Minute".into(),
        (m, 0) => format!("{m} Minuten"),
        (m, s) => format!("{m}:{s:02} Minuten"),
    }
}

fn save(handle: &AppHandle, seconds: u64, sound: Sound) {
    let handle = handle.clone();
    std::thread::spawn(move || {
        let app = handle.state::<App>();
        // Erst den Moment festhalten, dann anstellen.
        let length = Duration::from_secs(seconds);
        let (snapshot, have) = {
            let ring = app.recorder.ring.lock().unwrap();
            (ring.snapshot(length), ring.buffered().min(length))
        };
        let game = app.recorder.game();
        // Ohne getrennte Spuren gibt es nur den ganzen Ton.
        let sound = if app.settings().audio.separate { sound } else { Sound::All };
        let _one_at_a_time = app.saving.lock().unwrap();
        let result = snapshot.ok_or("Es ist noch nichts aufgenommen.".to_string()).and_then(|ts| {
            clips::add(&app.settings().dir, game.as_deref(), None, Kind::Clip, |out| clips::write_clip(&ts, sound, out))
        });
        let message = format!("Clip gespeichert, {}", length_name(have.as_secs_f64().round() as u64));
        finish(&handle, Kind::Clip, result, message);
    });
}

fn take_screenshot(handle: &AppHandle) {
    let handle = handle.clone();
    std::thread::spawn(move || {
        let app = handle.state::<App>();
        let snapshot = app.recorder.ring.lock().unwrap().snapshot(Duration::from_secs(1));
        let game = app.recorder.game();
        let result = snapshot.ok_or("Es ist noch nichts aufgenommen.".to_string()).and_then(|ts| {
            let write = |out: &Path| clips::write_screenshot(&ts, out);
            clips::add(&app.settings().dir, game.as_deref(), None, Kind::Screenshot, write)
        });
        finish(&handle, Kind::Screenshot, result, "Screenshot gespeichert".into());
    });
}

fn toggle_tape(handle: &AppHandle) {
    let handle = handle.clone();
    std::thread::spawn(move || {
        let app = handle.state::<App>();
        if app.recorder.taping_seconds().is_some() {
            match app.recorder.stop_tape() {
                Some(tape) => store_tape(&handle, tape),
                None => fail(&handle, "Die Aufnahme war zu kurz."),
            }
        } else {
            match app.recorder.start_tape(&app.settings().dir.join(clips::TAPES)) {
                Ok(()) if app.settings().overlay => overlay::show("Aufnahme gestartet"),
                Ok(()) => {}
                Err(message) => fail(&handle, &message),
            }
        }
        refresh_tray(&handle);
    });
}

fn store_tape(handle: &AppHandle, tape: FinishedTape) {
    let app = handle.state::<App>();
    let result = clips::add_tape(&app.settings().dir, &tape.path, tape.game.as_deref());
    let message = format!("Aufnahme gespeichert, {}", length_name(tape.seconds));
    finish(handle, Kind::Recording, result, message);
}

#[tauri::command]
fn save_clip(handle: AppHandle, seconds: u64, sound: Sound) {
    save(&handle, seconds.clamp(1, 600), sound);
}

#[tauri::command]
fn screenshot(handle: AppHandle) {
    take_screenshot(&handle);
}

#[tauri::command]
fn record(handle: AppHandle) {
    toggle_tape(&handle);
}

// ---------- Bibliothek ----------

#[tauri::command(async)]
fn list_clips(app: State<App>) -> Vec<clips::Clip> {
    clips::list(&app.settings().dir)
}

#[tauri::command(async)]
fn rename_clip(app: State<App>, id: String, title: String) -> Outcome<String> {
    clips::rename(&app.settings().dir, &id, &title)
}

#[tauri::command(async)]
fn describe_clip(app: State<App>, id: String, favorite: bool, tags: Vec<String>) -> Outcome {
    clips::describe(&app.settings().dir, &id, favorite, tags)
}

#[tauri::command(async)]
fn delete_clips(app: State<App>, ids: Vec<String>) -> Outcome {
    ids.iter().try_for_each(|id| clips::delete(&app.settings().dir, id))
}

#[tauri::command(async)]
fn show_clip(app: State<App>, id: String) -> Outcome {
    let clip = clips::find(&app.settings().dir, &id)?;
    tauri_plugin_opener::reveal_item_in_dir(clip.path).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn copy_clip(app: State<App>, id: String) -> Outcome {
    share::copy_file(&clips::find(&app.settings().dir, &id)?.path)
}

#[tauri::command(async)]
fn upload_clip(app: State<App>, id: String, hours: u32) -> Outcome<String> {
    let link = share::upload(&clips::find(&app.settings().dir, &id)?.path, hours)?;
    share::copy_text(&link)?;
    Ok(link)
}

#[tauri::command(async)]
fn clip_info(app: State<App>, id: String) -> Outcome<edit::Info> {
    edit::info(&clips::find(&app.settings().dir, &id)?.path)
}

/// Speichert das Projekt immer als neue Datei, die Originale bleiben unangetastet.
#[tauri::command(async)]
fn export(handle: AppHandle, app: State<App>, project: edit::Project) -> Outcome<String> {
    let job = Arc::new(edit::Job::default());
    {
        let mut slot = app.job.lock().unwrap();
        if slot.is_some() {
            return Err("Es läuft schon ein Export.".into());
        }
        *slot = Some(job.clone());
    }
    let dir = app.settings().dir;
    let find = |id: &str| clips::find(&dir, id).map(|c| c.path);
    let first = project.segments.first().map_or("", |s| s.clip.as_str());
    let game = first.split_once('/').map(|(game, _)| game.to_string());
    let progress = |p: f64| {
        let _ = handle.emit_to("main", "progress", p);
    };
    let write = |out: &Path| edit::render(&project, find, out, &job, &progress);
    let result = clips::add(&dir, game.as_deref(), Some(&project.title), Kind::Edit, write);
    *app.job.lock().unwrap() = None;
    result
}

#[tauri::command]
fn cancel_export(app: State<App>) {
    if let Some(job) = app.job.lock().unwrap().as_ref() {
        job.cancel();
    }
}

#[tauri::command(async)]
fn open_folder(app: State<App>) -> Outcome {
    let dir = app.settings().dir;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    tauri_plugin_opener::open_path(dir, None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn open_log(app: State<App>) -> Outcome {
    tauri_plugin_opener::open_path(&app.log_file, None::<&str>).map_err(|e| e.to_string())
}

// ---------- Updates ----------

#[tauri::command(async)]
fn check_update(app: State<App>) -> Outcome<Option<update::Update>> {
    let found = update::check()?;
    *app.update.lock().unwrap() = found.clone();
    Ok(found)
}

#[tauri::command(async)]
fn install_update(handle: AppHandle, app: State<App>) -> Outcome {
    let update = app.update.lock().unwrap().clone().ok_or("Es gibt kein Update.")?;
    let file = update::download(&update)?;
    if app.recorder.taping_seconds().is_some() {
        return Err("Beende zuerst die laufende Aufnahme.".into());
    }
    app.recorder.shut_down();
    update::install(&file)?;
    handle.exit(0);
    Ok(())
}

fn watch_updates(handle: &AppHandle) {
    loop {
        // Direkt nach dem Hochfahren fehlt oft noch das Netz.
        let minutes = if look_for_update(handle) { 6 * 60 } else { 10 };
        std::thread::sleep(Duration::from_secs(minutes * 60));
    }
}

/// `false`, wenn GitHub nicht zu erreichen war.
fn look_for_update(handle: &AppHandle) -> bool {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap();
    let app = handle.state::<App>();
    // Beim Öffnen des Fensters wird auch gesucht, das soll GitHub nicht überlaufen.
    if !app.settings().auto_update || last.is_some_and(|t| t.elapsed() < Duration::from_secs(5 * 60)) {
        return true;
    }
    match update::check() {
        Ok(found) => {
            *last = Some(Instant::now());
            let known = std::mem::replace(&mut *app.update.lock().unwrap(), found.clone());
            // Jede Version nur einmal melden.
            if let Some(new) = found.filter(|f| known.is_none_or(|k| k.version != f.version)) {
                let handle = handle.clone();
                update::notify(&new.version, move || show_window(&handle));
            }
            true
        }
        Err(e) => {
            capture::log(&format!("Update: {e}"));
            false
        }
    }
}

// ---------- Rückmeldung ----------

/// Im Spiel ist das Fenster nicht zu sehen, deshalb eine hörbare Bestätigung.
fn play_sound() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
        static SOUND: &[u8] = include_bytes!("../assets/saved.wav");
        unsafe { PlaySoundW(SOUND.as_ptr().cast(), std::ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT) };
    }
}

const TRAY: &str = "tray";

/// Das Symbol im Infobereich zeigt, ob der Puffer läuft.
fn refresh_tray(handle: &AppHandle) {
    let app = handle.state::<App>();
    let recording = matches!(*app.recorder.status.lock().unwrap(), Status::Recording { .. });
    let taping = app.recorder.taping_seconds().is_some();
    let Some(tray) = handle.tray_by_id(TRAY) else { return };
    let (icon, tooltip) = match (recording, taping) {
        (true, true) => (&include_bytes!("../icons/tray-rec.png")[..], "clipper: Aufnahme läuft"),
        (true, false) => (&include_bytes!("../icons/icon.png")[..], "clipper: Puffer läuft"),
        _ => (&include_bytes!("../icons/tray-off.png")[..], "clipper: Puffer aus"),
    };
    let _ = tray.set_icon(Image::from_bytes(icon).ok());
    let _ = tray.set_tooltip(Some(tooltip));
}

fn watch_tray(handle: &AppHandle) {
    let app = handle.state::<App>();
    let mut before = None;
    loop {
        let recording = matches!(*app.recorder.status.lock().unwrap(), Status::Recording { .. });
        let now = Some((recording, app.recorder.taping_seconds().is_some()));
        if before != now {
            before = now;
            refresh_tray(handle);
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Holt das Fenster nach vorn oder baut es neu auf. Im Hintergrund gibt es keins, das spart den Browser.
fn show_window(handle: &AppHandle) {
    let handle = handle.clone();
    // Eigener Thread: Unter Windows blockiert sich der Aufbau sonst selbst.
    std::thread::spawn(move || {
        static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
        let lock = ONE_AT_A_TIME.lock().unwrap();
        if let Some(window) = handle.get_webview_window("main") {
            let _ = window.show();
            let _ = window.unminimize();
            let _ = window.set_focus();
            return;
        }
        let config = &handle.config().app.windows[0];
        let build = WebviewWindowBuilder::from_config(&handle, config).and_then(|mut builder| {
            // WebView2 übergeht diese Variable bei Programmen mit Administratorrechten, der Test braucht sie.
            if let Ok(args) = std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS") {
                builder = builder.additional_browser_args(&args);
            }
            builder.build()
        });
        if let Err(e) = build {
            capture::log(&format!("Fenster: {e}"));
        }
        drop(lock);
        look_for_update(&handle);
    });
}

#[tauri::command]
fn set_editing(app: State<App>, editing: bool) {
    app.editing.store(editing, Ordering::Relaxed);
}

/// Vor dem Beenden eine laufende Aufnahme noch sichern.
fn quit(handle: &AppHandle) {
    let handle = handle.clone();
    std::thread::spawn(move || {
        let app = handle.state::<App>();
        if let Some(tape) = app.recorder.stop_tape() {
            store_tape(&handle, tape);
        }
        app.recorder.shut_down();
        handle.exit(0);
    });
}

// ---------- Start ----------

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let handle = app.handle().clone();
    let log_file = app.path().app_log_dir()?.join("clipper.log");
    capture::open_log(&log_file);
    capture::log(concat!("clipper ", env!("CARGO_PKG_VERSION")));

    let settings_file = app.path().app_config_dir()?.join("settings.json");
    let settings = Settings::load(&settings_file);
    if let Err(e) = allow_playback(&handle, &settings.dir) {
        capture::log(&e);
    }
    let taken = register_hotkeys(&handle, &settings);
    let dir = settings.dir.clone();

    let cut = handle.clone();
    let recorder = Arc::new(Recorder::new(settings, move |tape| {
        let handle = cut.clone();
        std::thread::spawn(move || store_tape(&handle, tape));
    }));
    app.manage(App {
        recorder: recorder.clone(),
        settings_file,
        log_file,
        taken: Mutex::new(taken),
        encoders: Mutex::new(None),
        saving: Mutex::new(()),
        job: Mutex::new(None),
        update: Mutex::new(None),
        editing: AtomicBool::new(false),
    });

    let open = MenuItem::with_id(app, "open", "Öffnen", true, None::<&str>)?;
    let clip = MenuItem::with_id(app, "clip", "Clip speichern", true, None::<&str>)?;
    let record = MenuItem::with_id(app, "record", "Aufnahme starten/beenden", true, None::<&str>)?;
    let pause = MenuItem::with_id(app, "pause", "Puffer an/aus", true, None::<&str>)?;
    let exit = MenuItem::with_id(app, "quit", "Beenden", true, None::<&str>)?;
    TrayIconBuilder::with_id(TRAY)
        .icon(app.default_window_icon().unwrap().clone())
        .menu(&Menu::with_items(app, &[&open, &clip, &record, &pause, &exit])?)
        .show_menu_on_left_click(false)
        .on_menu_event(|handle, event| match event.id.as_ref() {
            "open" => show_window(handle),
            "clip" => {
                let first = handle.state::<App>().settings().shortcuts[0].clone();
                save(handle, first.seconds, first.sound);
            }
            "record" => toggle_tape(handle),
            "pause" => {
                let recorder = &handle.state::<App>().recorder;
                recorder.set_paused(!recorder.paused());
            }
            _ => quit(handle),
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, .. } = event {
                show_window(tray.app_handle());
            }
        })
        .build(app)?;
    if !std::env::args().any(|a| a == IN_TRAY) {
        show_window(&handle);
    }

    let watcher = recorder.clone();
    std::thread::spawn(move || watcher.watch());
    std::thread::spawn(move || recorder.run());
    std::thread::spawn(move || clips::rescue_tapes(&dir));
    let h = handle.clone();
    std::thread::spawn(move || {
        *h.state::<App>().encoders.lock().unwrap() = Some(capture::hardware_encoders());
    });
    let h = handle.clone();
    std::thread::spawn(move || watch_tray(&h));
    std::thread::spawn(move || watch_updates(&handle));
    Ok(())
}

fn main() {
    tauri::Builder::default()
        // Muss das erste Plugin sein: Ein zweiter Start holt nur das laufende Fenster nach vorn.
        .plugin(tauri_plugin_single_instance::init(|handle, _, _| show_window(handle)))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_autostart::Builder::new().args([IN_TRAY]).build())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|handle, shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        on_hotkey(handle, shortcut);
                    }
                })
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            state, choices, set_settings, set_paused, pick_folder, pick_music, save_clip, screenshot, record, list_clips,
            rename_clip, describe_clip, delete_clips, show_clip, copy_clip, upload_clip, clip_info, export,
            cancel_export, open_folder, open_log, check_update, install_update, set_editing
        ])
        .on_window_event(|window, event| {
            // Schließen heißt weiter aufnehmen. Beenden geht über das Tray-Menü.
            let editing = window.state::<App>().editing.load(Ordering::Relaxed);
            match event {
                WindowEvent::CloseRequested { api, .. } if editing => {
                    api.prevent_close();
                    let _ = window.hide();
                }
                // Auch minimiert soll keine Oberfläche Speicher belegen.
                WindowEvent::Resized(_) if !editing && window.is_minimized().unwrap_or(false) => {
                    let _ = window.destroy();
                }
                _ => {}
            }
        })
        .setup(setup)
        .build(tauri::generate_context!())
        .expect("Tauri konnte nicht starten")
        .run(|_, event| {
            // Ohne Code: das letzte Fenster ging zu. Aufgenommen wird trotzdem weiter.
            if let RunEvent::ExitRequested { code: None, api, .. } = event {
                api.prevent_exit();
            }
        });
}
