#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod capture;
mod clips;
mod edit;
mod games;
mod moments;
mod overlay;
mod recorder;
mod reports;
mod ring;
mod settings;
mod share;
mod sight;
mod sources;
mod taskbar;
mod text;
mod update;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, TrayIconBuilder, TrayIconEvent};
use tauri::window::Color;
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use clips::Kind;
use moments::Moment;
use recorder::{Blocked, FinishedTape, Picture, Recorder, Status};
use settings::{Encoder, Settings, Sound, Source, Theme};
use sight::Content;
use sources::CaptureService;
use text::{say, t};

/// Startparameter beim Autostart: gleich in den Infobereich.
const IN_TRAY: &str = "--tray";

struct App {
    recorder: Arc<Recorder>,
    settings_file: PathBuf,
    log_file: PathBuf,
    /// Tasten, die ein anderes Programm schon belegt.
    taken: Mutex<Vec<String>>,
    hardware: Mutex<Option<Vec<Encoder>>>,
    /// Nur ein Speichervorgang gleichzeitig.
    saving: Mutex<()>,
    job: Mutex<Option<Arc<edit::Job>>>,
    update: Mutex<Option<update::Update>>,
    /// Im Editor liegt ungespeicherte Arbeit, dann wird das Fenster nur versteckt.
    editing: AtomicBool,
    /// Bleibt während der Messung gesperrt, damit nie zwei zugleich laufen und sich verfälschen.
    suggestion: Mutex<Option<Outcome<Suggestion>>>,
    /// Clip, den die Oberfläche als Nächstes zum Bearbeiten öffnen soll.
    open: Mutex<Option<String>>,
    capture_service: Mutex<CaptureService>,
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
    /// Bilder pro Sekunde, die gerade wirklich ankommen.
    rate: u32,
    settings: Settings,
    /// Was davon gerade gilt, im Spiel also mit dessen eigenen Werten.
    active: Settings,
    taken: Vec<String>,
    blocked: Option<Blocked>,
    capture_service: CaptureService,
    /// Bitrate in kbit/s inklusive Ton, für die Schätzung von Dateigröße und Speicherbedarf.
    kbit: u32,
    /// `None`, solange noch gesucht wird.
    encoders: Option<Vec<Encoder>>,
    update: Option<update::Update>,
    version: &'static str,
    /// So hieße ein Clip, der jetzt gespeichert wird.
    next_name: String,
}

#[tauri::command(async)]
fn state(app: State<App>) -> View {
    let active = app.recorder.active();
    let status = app.recorder.status.lock().unwrap().clone();
    let height = match status {
        Status::Recording { height, .. } => height,
        _ if active.resolution > 0 => active.resolution,
        _ => 1080,
    };
    let tracks = if active.audio.separate { 4 } else { 1 };
    // Eigene Zeile: Im Ausdruck unten bliebe der Puffer gesperrt, bis alle Felder fertig sind.
    let buffered = app.recorder.ring.lock().unwrap().buffered().as_secs_f64();
    View {
        status,
        paused: app.recorder.paused(),
        buffered,
        buffer_seconds: active.buffer_seconds(),
        taping: app.recorder.taping_seconds(),
        game: app.recorder.game(),
        rate: app.recorder.rate.load(Ordering::Relaxed),
        kbit: active.kbit(height) + tracks * 160,
        settings: app.settings(),
        next_name: clips::title(&active.clip_name, app.recorder.game().as_deref()),
        active,
        taken: app.taken.lock().unwrap().clone(),
        blocked: app.recorder.blocked.lock().unwrap().clone(),
        capture_service: *app.capture_service.lock().unwrap(),
        encoders: app.hardware.lock().unwrap().clone(),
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
    /// Spiele, von denen es schon Clips gibt.
    games: Vec<String>,
    /// Installierte Spiele, die sich für Auto-Clips erst verbinden lassen müssen.
    connectable: Vec<&'static str>,
}

#[tauri::command(async)]
fn choices(app: State<App>) -> Choices {
    let (outputs, microphones) = audio::devices();
    let mut windows = sources::windows();
    for window in &mut windows {
        window.exe = games::file_name(&window.exe).to_string();
    }
    Choices { monitors: sources::monitors(), windows, outputs, microphones, games: clips::games(&app.settings().dir), connectable: reports::installed() }
}

#[derive(Clone, Serialize)]
struct Suggestion {
    resolution: u32,
    fps: u32,
    height: u32,
    hz: u32,
}

/// Misst, was Monitor und Encoder hergeben. Lastet den Encoder ein paar Sekunden aus, also nie neben einem Spiel.
/// Ohne `again` reicht das Ergebnis von vorhin, denn die Oberfläche fragt bei jedem Öffnen.
#[tauri::command(async)]
fn suggest(app: State<App>, again: bool) -> Outcome<Suggestion> {
    let mut last = app.suggestion.lock().unwrap();
    if let Some(found) = last.as_ref().filter(|_| !again) {
        return found.clone();
    }
    let busy = || app.recorder.game().is_some() || app.recorder.taping_seconds().is_some();
    let refusal = || Err(t("Beende zuerst das Spiel oder die Aufnahme.", "Close the game or stop the recording first.").into());
    if busy() {
        return refusal();
    }
    let status = app.recorder.status.lock().unwrap().clone();
    let Status::Recording { encoder, .. } = status else {
        return Err(t("Dafür muss der Puffer laufen.", "The buffer has to be running for this.").into());
    };
    let monitors = sources::monitors();
    let chosen = match app.settings().source {
        Source::Monitor { index } => monitors.get(index),
        _ => monitors.iter().find(|m| m.primary),
    };
    let monitor = chosen.or(monitors.first()).ok_or(t("Kein Bildschirm gefunden.", "No display found."))?;
    let (rect, hz) = (monitor.rect, sources::refresh_rate(monitor));
    let mut works = false;
    let (resolution, fps) = capture::suggest(rect.h, hz, |height| {
        let speed = capture::speed(encoder, capture::output_size(rect, height), &busy);
        capture::log(&format!("{encoder:?} schafft {speed:.0} Bilder pro Sekunde bei {height}p"));
        works |= speed > 0.0;
        speed
    });
    if busy() {
        return refusal();
    }
    let found = if works {
        Ok(Suggestion { resolution, fps, height: rect.h, hz })
    } else {
        Err(t("Das Messen hat nicht geklappt.", "Measuring didn't work.").into())
    };
    last.insert(found).clone()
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
            let message = say!("{key} ist schon von einem anderen Programm belegt.", "Another program already uses {key}.");
            let _ = handle.global_shortcut().unregister_all();
            register_hotkeys(&handle, &old);
            return Err(message);
        }
        *app.taken.lock().unwrap() = taken;
    }
    if new.autostart != old.autostart {
        let launch = handle.autolaunch();
        let result = if new.autostart { launch.enable() } else { launch.disable() };
        result.map_err(|e| say!("Autostart nicht geändert: {e}", "Autostart not changed: {e}"))?;
    }
    if new.auto.on != old.auto.on {
        reports::connect(&new.auto.on)?;
    }
    let picture = app.recorder.active().picture();
    *app.recorder.settings.lock().unwrap() = new.clone();
    app.recorder.fit_buffer();
    if picture != app.recorder.active().picture() {
        app.recorder.interrupt();
    }
    if new.language != old.language {
        text::set(new.language);
        if let Some(tray) = handle.tray_by_id(TRAY) {
            let _ = tray.set_menu(tray_menu(&handle).ok());
        }
        refresh_tray(&handle);
    }
    if new.theme != old.theme
        && let Some(window) = handle.get_webview_window("main")
    {
        let _ = window.set_theme(Some(look(new.theme).0));
    }
    if new.sound && new.sound_volume != old.sound_volume {
        play_sound(new.sound_volume); // zum Anhören
    }
    let saved = new.save(&app.settings_file);
    if new.limit_gb != old.limit_gb || new.dir != old.dir || new.auto.days != old.auto.days {
        tidy(&new);
    }
    saved
}

fn check_hotkeys(settings: &Settings) -> Outcome {
    let keys = settings.hotkeys();
    for (i, key) in keys.iter().enumerate() {
        let parsed: Shortcut = key.parse().map_err(|_| say!("{key} lässt sich nicht als Taste verwenden.", "{key} can't be used as a shortcut."))?;
        if keys[..i].iter().any(|other| other.parse::<Shortcut>().is_ok_and(|o| o == parsed)) {
            return Err(say!("{key} ist doppelt vergeben.", "{key} is used twice."));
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
    let settings = handle.state::<App>().recorder.active();
    let is = |keys: &str| keys.parse::<Shortcut>().is_ok_and(|s| s == *pressed);
    if let Some(shortcut) = settings.shortcuts.iter().find(|s| is(&s.keys)) {
        save(handle, shortcut.seconds, shortcut.sound);
    } else if is(&settings.record_key) {
        toggle_tape(handle);
    } else if is(&settings.screenshot_key) {
        take_screenshot(handle);
    } else if is(&settings.share_key) {
        share_last(handle);
    } else if is(&settings.mark_key) {
        mark(handle);
    } else if is(&settings.pause_key) {
        toggle_buffer(handle);
    }
}

fn toggle_buffer(handle: &AppHandle) {
    let recorder = &handle.state::<App>().recorder;
    let paused = !recorder.paused();
    recorder.set_paused(paused);
    announce(handle, if paused { t("Puffer ist aus", "Buffer is off") } else { t("Puffer ist an", "Buffer is on") });
}

/// Nimmt in Windows den Haken weg, mit dem sich ein Spiel nicht aufnehmen lässt.
#[tauri::command]
fn untick(app: State<App>) -> Outcome<()> {
    app.recorder.untick().map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn enable_capture_service(app: State<App>) -> Outcome<()> {
    if !sources::enable_capture_service() {
        return Err(t("Windows hat das nicht erlaubt. Klick noch einmal und bestätige die Frage von Windows.", "Windows didn't allow that. Click again and confirm the question from Windows.").into());
    }
    *app.capture_service.lock().unwrap() = CaptureService::Restart;
    Ok(())
}

#[tauri::command(async)]
fn set_paused(handle: AppHandle, app: State<App>, paused: bool) {
    app.recorder.set_paused(paused);
    refresh_tray(&handle);
}

#[tauri::command(async)]
fn pick_folder(handle: AppHandle, app: State<App>) -> Option<PathBuf> {
    let dialog = handle.dialog().file().set_title(t("Clip-Ordner wählen", "Choose clip folder")).set_directory(app.settings().dir);
    dialog.blocking_pick_folder()?.into_path().ok()
}

#[tauri::command(async)]
fn pick_music(handle: AppHandle) -> Option<PathBuf> {
    let dialog = handle.dialog().file().set_title(t("Musik wählen", "Choose music"));
    let types = ["mp3", "m4a", "aac", "wav", "flac", "ogg", "opus"];
    let path = dialog.add_filter(t("Musik", "Music"), &types).blocking_pick_file()?.into_path().ok()?;
    handle.asset_protocol_scope().allow_file(&path).ok()?;
    Some(path)
}

/// Die Oberfläche darf nur Clips und ihre Standbilder laden.
fn allow_playback(handle: &AppHandle, dir: &Path) -> Outcome {
    std::fs::create_dir_all(dir)
        .map_err(|e| e.to_string())
        .and_then(|()| handle.asset_protocol_scope().allow_directory(dir, true).map_err(|e| e.to_string()))
        .map_err(|e| say!("Der Ordner {} lässt sich nicht verwenden: {e}", "The folder {} can't be used: {e}", dir.display()))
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
                play_sound(settings.sound_volume);
            }
            if settings.overlay {
                // Im Spiel bleibt die Maus beim Spiel, sonst führt ein Klick zum Kürzen und Teilen.
                if kind == Kind::Clip && !app.recorder.playing() {
                    let (handle, id) = (handle.clone(), id.clone());
                    let hint = t("Klick zum Bearbeiten", "Click to edit");
                    overlay::show(&format!("{message}. {hint}"), Some(Box::new(move || open_editor(&handle, id))));
                } else {
                    overlay::show(&message, None);
                }
            }
            let _ = handle.emit_to("main", "saved", Saved { id, kind, message });
            tidy(&settings);
        }
        Err(message) => fail(handle, &message),
    }
}

fn fail(handle: &AppHandle, message: &str) {
    capture::log(message);
    announce(handle, message);
    let _ = handle.emit_to("main", "failed", message);
}

fn announce(handle: &AppHandle, message: &str) {
    if handle.state::<App>().settings().overlay {
        overlay::show(message, None);
    }
}

fn open_editor(handle: &AppHandle, id: String) {
    *handle.state::<App>().open.lock().unwrap() = Some(id);
    show_window(handle);
    let _ = handle.emit_to("main", "open", ());
}

/// Die Oberfläche holt sich die Kennung ab, sobald sie so weit ist.
#[tauri::command]
fn take_open(app: State<App>) -> Option<String> {
    app.open.lock().unwrap().take()
}

fn tidy(settings: &Settings) {
    if settings.auto.days > 0 {
        clips::expire(&settings.dir, settings.auto.days);
    }
    if settings.limit_gb > 0 {
        clips::enforce_limit(&settings.dir, settings.limit_gb as u64 * 1_000_000_000);
    }
}

fn length_name(seconds: u64) -> String {
    match (seconds / 60, seconds % 60) {
        (0, s) => say!("{s} Sekunden", "{s} seconds"),
        (1, 0) => t("1 Minute", "1 minute").into(),
        (m, 0) => say!("{m} Minuten", "{m} minutes"),
        (m, s) => say!("{m}:{s:02} Minuten", "{m}:{s:02} minutes"),
    }
}

fn save(handle: &AppHandle, seconds: u64, sound: Sound) {
    let handle = handle.clone();
    std::thread::spawn(move || {
        let app = handle.state::<App>();
        // Erst den Moment festhalten, dann anstellen.
        let length = Duration::from_secs(seconds);
        let mut have = length;
        let snapshot = app.recorder.cut(|ring| {
            have = ring.buffered().min(length);
            ring.snapshot(length)
        });
        // Ohne getrennte Spuren gibt es nur den ganzen Ton.
        let sound = if app.settings().audio.separate { sound } else { Sound::All };
        let _one_at_a_time = app.saving.lock().unwrap();
        let mut message = say!("Clip gespeichert, {}", "Clip saved, {}", length_name(have.as_secs_f64().round() as u64));
        let result = snapshot.and_then(|(mut ts, game, taken)| {
            if let Some(note) = check_picture(&app, &mut ts, game.as_deref(), taken)? {
                message = say!("Clip gespeichert. {note}", "Clip saved. {note}");
            }
            let settings = app.settings();
            let title = clips::title(&settings.clip_name, game.as_deref());
            clips::add(&settings.dir, game.as_deref(), Some(&title), Kind::Clip, |out| clips::write_clip(&ts, sound, out))
        });
        finish(&handle, Kind::Clip, result, message);
    });
}

/// Was ein Ausschnitt wirklich vom Spiel zeigt.
fn judge(app: &App, ts: &[ring::Chunk], game: Option<&str>, taken: Instant) -> Content {
    if game.is_none() {
        return Content::Fine;
    }
    sight::judge(ts, || app.recorder.stuck(taken)).unwrap_or_else(|e| {
        capture::log(&format!("Bild nicht geprüft: {e}"));
        Content::Fine
    })
}

/// Lässt von `ts` nur übrig, was wirklich das Spiel zeigt. Der Fehler sagt, was hilft, die Anmerkung gehört zur Meldung.
fn check_picture(app: &App, ts: &mut Vec<ring::Chunk>, game: Option<&str>, taken: Instant) -> Outcome<Option<&'static str>> {
    let name = game.unwrap_or_default();
    match judge(app, ts, game, taken) {
        Content::Fine => Ok(None),
        Content::Stuck { from: from @ 4.. } => {
            ts.truncate(from);
            Ok(Some(t("Das Ende fehlt, dort hing das Bild", "The end is missing, the picture was stuck there")))
        }
        Content::Stuck { .. } => Err(say!("Nichts gespeichert, das Bild von {name} hing. Versuch es gleich noch einmal.", "Nothing saved, the picture of {name} was stuck. Try again in a moment.")),
        Content::Black => Err(say!(
            "Nichts gespeichert, das Bild von {name} ist schwarz. Stell im Spiel „Randlos“ ein (Borderless).",
            "Nothing saved, the picture of {name} is black. Set the game to borderless."
        )),
    }
}

fn save_moment(handle: &AppHandle, moment: Moment) {
    let app = handle.state::<App>();
    let (length, ago) = moment.span(Instant::now());
    // Pausiert, gerade neu gestartet oder ohne Bild: Dann gibt es von dem Moment nichts.
    let (mut ts, taken) = match app.recorder.cut(|ring| ring.scene(length, ago, moments::AFTER)) {
        Ok((ts, _, taken)) => (ts, taken),
        Err(reason) => return capture::log(&format!("Auto-Clip {}: {reason}", moment.title)),
    };
    let handle = handle.clone();
    std::thread::spawn(move || {
        let app = handle.state::<App>();
        let _one_at_a_time = app.saving.lock().unwrap();
        let mut message = say!("Auto-Clip gespeichert: {}", "Auto clip saved: {}", moment.title);
        let result = check_picture(&app, &mut ts, moment.game.as_deref(), taken).and_then(|note| {
            message += &note.map(|note| format!(". {note}")).unwrap_or_default();
            clips::add_auto(&app.settings().dir, moment.game.as_deref(), &moment.title, |out| clips::write_clip(&ts, Sound::All, out))
        });
        finish(&handle, Kind::Clip, result, message);
    });
}

fn take_screenshot(handle: &AppHandle) {
    let handle = handle.clone();
    std::thread::spawn(move || {
        let app = handle.state::<App>();
        // Ein Bild von vorhin wäre das falsche.
        let result = app.recorder.live().and_then(|()| app.recorder.cut(|ring| ring.snapshot(Duration::from_secs(3)))).and_then(|(mut ts, game, taken)| {
            check_picture(&app, &mut ts, game.as_deref(), taken)?;
            let write = |out: &Path| clips::write_screenshot(&ts, out);
            let settings = app.settings();
            let title = clips::title(&settings.clip_name, game.as_deref());
            clips::add(&settings.dir, game.as_deref(), Some(&title), Kind::Screenshot, write)
        });
        finish(&handle, Kind::Screenshot, result, t("Screenshot gespeichert", "Screenshot saved").into());
    });
}

fn toggle_tape(handle: &AppHandle) {
    let handle = handle.clone();
    std::thread::spawn(move || {
        let app = handle.state::<App>();
        if app.recorder.taping_seconds().is_some() {
            match app.recorder.stop_tape() {
                Some(tape) => store_tape(&handle, tape),
                None => fail(&handle, t("Die Aufnahme war zu kurz.", "The recording was too short.")),
            }
        } else {
            match app.recorder.start_tape(&app.settings().dir.join(clips::TAPES)) {
                Ok(()) => announce(&handle, t("Aufnahme gestartet", "Recording started")),
                Err(message) => fail(&handle, &message),
            }
        }
        refresh_tray(&handle);
    });
}

/// Merkt sich die Stelle in der laufenden Aufnahme, damit sie im Editor leicht zu finden ist.
fn mark(handle: &AppHandle) {
    let (handle, pressed) = (handle.clone(), Instant::now());
    // Eigener Thread: Hängt die Festplatte, wartet `mark` auf die Aufnahme, und die Tasten stünden so lange still.
    std::thread::spawn(move || match handle.state::<App>().recorder.mark(pressed) {
        Some(n) => announce(&handle, &say!("Marker {n} gesetzt", "Marker {n} set")),
        None => announce(&handle, t("Marker gehen nur, während eine Aufnahme läuft", "Markers only work while a recording is running")),
    });
}

fn store_tape(handle: &AppHandle, mut tape: FinishedTape) {
    let app = handle.state::<App>();
    // Der letzte Blick auf das Bild kann eine Weile her sein, bei einer kurzen gab es vielleicht noch keinen.
    let mut whole = false;
    let end = app.recorder.cut(|ring| {
        whole = ring.buffered() >= Duration::from_secs(tape.seconds);
        ring.snapshot(Duration::from_secs(tape.seconds.max(1)))
    });
    if let Ok((ts, game, taken)) = end
        && game == tape.game
    {
        match (judge(&app, &ts, game.as_deref(), taken), tape.picture) {
            (Content::Black | Content::Stuck { from: ..4 }, Picture::Unchecked) if whole => tape.picture = Picture::Wrong,
            (Content::Black, Picture::Unchecked) | (Content::Stuck { .. }, _) => tape.picture = Picture::Stuck,
            _ => {}
        }
    }
    if tape.picture == Picture::Wrong {
        let _ = std::fs::remove_file(&tape.path);
        let game = tape.game.unwrap_or_default();
        return fail(handle, &say!("Aufnahme verworfen, das Bild von {game} kam darin nicht an.", "Recording discarded, the picture of {game} didn't arrive in it."));
    }
    let settings = app.settings();
    let title = clips::title(&settings.clip_name, tape.game.as_deref());
    let result = clips::add_tape(&settings.dir, &tape.path, tape.game.as_deref(), Some(&title), tape.marks);
    let mut message = say!("Aufnahme gespeichert, {}", "Recording saved, {}", length_name(tape.seconds));
    if tape.picture == Picture::Stuck {
        message += t(". Am Ende kam das Bild nicht an", ". The picture didn't arrive at the end");
    }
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
fn describe_clips(app: State<App>, changes: Vec<clips::Description>) -> Outcome {
    clips::describe(&app.settings().dir, changes)
}

#[tauri::command(async)]
fn drag_clips(handle: AppHandle, app: State<App>, ids: Vec<String>) -> Outcome {
    let paths: Vec<_> = clips::list(&app.settings().dir).into_iter().filter(|c| ids.contains(&c.id)).map(|c| c.path).collect();
    #[cfg(windows)]
    let run = move || {
        if let Err(e) = share::drag(&paths) {
            capture::log(&format!("Ziehen: {e}"));
        }
    };
    #[cfg(windows)]
    return handle.run_on_main_thread(run).map_err(|e| e.to_string());
    #[cfg(not(windows))]
    Err(format!("{}: {paths:?}", handle.package_info().name))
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

fn stills(handle: &AppHandle) -> Outcome<PathBuf> {
    Ok(handle.path().app_cache_dir().map_err(|e| e.to_string())?.join("stills"))
}

#[tauri::command(async)]
fn still(handle: AppHandle, app: State<App>, id: String) -> Outcome<clips::Still> {
    clips::still(&app.settings().dir, &stills(&handle)?, &id)
}

#[tauri::command(async)]
fn clip_info(app: State<App>, id: String) -> Outcome<edit::Info> {
    edit::info(&clips::find(&app.settings().dir, &id)?.path)
}

/// Speichert das Projekt immer als neue Datei, die Originale bleiben unangetastet.
#[tauri::command(async)]
fn export(handle: AppHandle, project: edit::Project) -> Outcome<String> {
    render(&handle, &project)
}

fn render(handle: &AppHandle, project: &edit::Project) -> Outcome<String> {
    let app = handle.state::<App>();
    let job = Arc::new(edit::Job::default());
    {
        let mut slot = app.job.lock().unwrap();
        if slot.is_some() {
            return Err(t("Es läuft schon ein Export.", "An export is already running.").into());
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
    let write = |out: &Path| edit::render(project, find, out, &job, &progress);
    let result = clips::add(&dir, game.as_deref(), Some(&project.title), Kind::Edit, write);
    *app.job.lock().unwrap() = None;
    result
}

/// Größer nimmt Discord ohne Abo nicht an.
const DISCORD_MB: f64 = 10.0;

/// Legt den letzten Clip so klein in die Zwischenablage, dass er sich direkt einfügen lässt.
fn share_last(handle: &AppHandle) {
    let handle = handle.clone();
    std::thread::spawn(move || match small_copy(&handle) {
        Ok(()) => {
            let message = t("Clip kopiert, mit Strg + V einfügen", "Clip copied, paste it with Ctrl + V");
            announce(&handle, message);
            let _ = handle.emit_to("main", "shared", message);
        }
        Err(message) if message == "Abgebrochen" => {}
        Err(message) => fail(&handle, &message),
    });
}

fn small_copy(handle: &AppHandle) -> Outcome {
    let app = handle.state::<App>();
    drop(app.saving.lock().unwrap()); // Der letzte Clip wird vielleicht gerade noch geschrieben
    let dir = app.settings().dir;
    let last = clips::list(&dir).into_iter().find(|c| c.kind != Kind::Screenshot);
    let clip = last.ok_or(t("Es gibt noch keinen Clip.", "There's no clip yet."))?;
    let info = edit::info(&clip.path)?;
    if clip.bytes as f64 <= DISCORD_MB * 1e6 && !info.hevc {
        return share::copy_file(&clip.path);
    }
    announce(handle, t("Clip wird für Discord verkleinert", "Shrinking the clip for Discord"));
    let project = edit::Project {
        title: say!("{} klein", "{} small", clip.title),
        segments: vec![edit::Segment { clip: clip.id, start: 0.0, end: info.seconds, speed: 1.0, focus: edit::middle() }],
        texts: Vec::new(),
        zooms: Vec::new(),
        portrait: false,
        music: None,
        volumes: None,
        max_mb: Some(DISCORD_MB),
    };
    let id = render(handle, &project)?;
    share::copy_file(&clips::find(&dir, &id)?.path)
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
    // Für .log ist auf vielen PCs kein Programm eingestellt.
    tauri_plugin_opener::open_path(&app.log_file, cfg!(windows).then_some("notepad")).map_err(|e| e.to_string())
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
    let update = app.update.lock().unwrap().clone().ok_or(t("Es gibt kein Update.", "There's no update."))?;
    let file = update::download(&update)?;
    if app.recorder.taping_seconds().is_some() {
        return Err(t("Beende zuerst die laufende Aufnahme.", "Stop the running recording first.").into());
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
fn play_sound(volume: f32) {
    let sound = saved_sound(volume);
    // Der eigene Thread hält die Daten, bis der Ton zu Ende ist.
    std::thread::spawn(move || {
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_NODEFAULT};
            PlaySoundW(sound.as_ptr().cast(), std::ptr::null_mut(), SND_MEMORY | SND_NODEFAULT);
        }
        drop(sound);
    });
}

/// Die WAV-Datei mit angepasster Lautstärke. Ihre Spitze liegt unter 50 %, doppelt so laut übersteuert also nicht.
fn saved_sound(volume: f32) -> Vec<u8> {
    let mut wav = include_bytes!("../assets/saved.wav").to_vec();
    let samples = wav.windows(4).position(|w| w == b"data").unwrap() + 8;
    for sample in wav[samples..].as_chunks_mut().0 {
        *sample = ((i16::from_le_bytes(*sample) as f32 * volume) as i16).to_le_bytes();
    }
    wav
}

#[test]
fn alert_volume_scales_without_clipping() {
    let peak = |volume| {
        let wav = saved_sound(volume);
        let start = wav.windows(4).position(|w| w == b"data").unwrap() + 8;
        wav[start..].as_chunks().0.iter().map(|s| i16::from_le_bytes(*s).unsigned_abs()).max().unwrap()
    };
    assert_eq!(saved_sound(1.0), include_bytes!("../assets/saved.wav"));
    assert_eq!((peak(0.0), peak(2.0)), (0, peak(1.0) * 2));
}

const TRAY: &str = "tray";

/// Das Symbol im Infobereich zeigt, ob der Puffer läuft.
fn refresh_tray(handle: &AppHandle) {
    let app = handle.state::<App>();
    let recording = matches!(*app.recorder.status.lock().unwrap(), Status::Recording { .. });
    let taping = app.recorder.taping_seconds().is_some();
    let Some(tray) = handle.tray_by_id(TRAY) else { return };
    let (icon, tooltip) = match (recording, taping) {
        (true, true) => (&include_bytes!("../icons/tray-rec.png")[..], t("clipper: Aufnahme läuft", "clipper: recording")),
        (true, false) => (&include_bytes!("../icons/icon.png")[..], t("clipper: Puffer läuft", "clipper: buffer on")),
        _ => (&include_bytes!("../icons/tray-off.png")[..], t("clipper: Puffer aus", "clipper: buffer off")),
    };
    let _ = tray.set_icon(Image::from_bytes(icon).ok());
    let _ = tray.set_tooltip(Some(tooltip));
}

fn tray_menu(handle: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let item = |id, text| MenuItem::with_id(handle, id, text, true, None::<&str>);
    let open = item("open", t("Öffnen", "Open"))?;
    let clip = item("clip", t("Clip speichern", "Save clip"))?;
    let record = item("record", t("Aufnahme starten/beenden", "Start/stop recording"))?;
    let pause = item("pause", t("Puffer an/aus", "Buffer on/off"))?;
    let exit = item("quit", t("Beenden", "Quit"))?;
    Menu::with_items(handle, &[&open, &clip, &record, &pause, &exit])
}

/// Hält das Tray-Menü aktuell und schließt das Fenster, wenn ein Spiel startet.
fn watch_state(handle: &AppHandle) {
    let app = handle.state::<App>();
    let (mut before, mut game) = (None, None);
    loop {
        let playing = app.recorder.game();
        if game != playing {
            game = playing;
            capture::log(&format!("Spiel: {}", game.as_deref().unwrap_or("keins")));
            // Auch ein fest gewähltes Fenster gilt als Spiel, clipper ginge sonst gleich nach dem Öffnen wieder zu.
            if app.recorder.playing() && app.settings().close_in_game && !app.editing.load(Ordering::Relaxed)
                && let Some(window) = handle.get_webview_window("main")
            {
                let _ = window.destroy();
            }
        }
        let recording = matches!(*app.recorder.status.lock().unwrap(), Status::Recording { .. });
        let now = Some((recording, app.recorder.taping_seconds().is_some()));
        if before != now {
            before = now;
            refresh_tray(handle);
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Titelleiste und Hintergrund, wie `--ground` in style.css.
fn look(theme: Theme) -> (tauri::Theme, [u8; 3]) {
    match theme {
        Theme::Dusk => (tauri::Theme::Dark, [0x1b, 0x19, 0x28]),
        Theme::Light => (tauri::Theme::Light, [0xf7, 0xf5, 0xfc]),
        Theme::Black => (tauri::Theme::Dark, [0, 0, 0]),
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
            // Sonst blitzt beim Öffnen kurz die falsche Farbe auf.
            let (title_bar, [r, g, b]) = look(handle.state::<App>().settings().theme);
            builder.theme(Some(title_bar)).background_color(Color(r, g, b, 255)).build()
        });
        match build {
            Ok(_) => taskbar::release(),
            Err(e) => capture::log(&format!("Fenster: {e}")),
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
    std::panic::set_hook(Box::new(|info| capture::log(&format!("Absturz: {info}").replace('\n', " "))));
    capture::log(concat!("clipper ", env!("CARGO_PKG_VERSION")));

    let settings_file = app.path().app_config_dir()?.join("settings.json");
    let settings = Settings::load(&settings_file);
    text::set(settings.language);
    for dir in [&settings.dir, &stills(&handle)?] {
        if let Err(e) = allow_playback(&handle, dir) {
            capture::log(&e);
        }
    }
    let taken = register_hotkeys(&handle, &settings);

    let cut = handle.clone();
    let (reports, incoming) = std::sync::mpsc::channel();
    let recorder = Arc::new(Recorder::new(settings.clone(), reports.clone(), move |tape| {
        let handle = cut.clone();
        std::thread::spawn(move || store_tape(&handle, tape));
    }));
    let capture_service = sources::capture_service();
    capture::log(&format!("CaptureService: {capture_service:?}"));
    app.manage(App {
        recorder: recorder.clone(),
        settings_file,
        log_file,
        taken: Mutex::new(taken),
        capture_service: Mutex::new(capture_service),
        hardware: Mutex::new(None),
        saving: Mutex::new(()),
        job: Mutex::new(None),
        update: Mutex::new(None),
        editing: AtomicBool::new(false),
        suggestion: Mutex::new(None),
        open: Mutex::new(None),
    });

    TrayIconBuilder::with_id(TRAY)
        .icon(app.default_window_icon().unwrap().clone())
        .menu(&tray_menu(&handle)?)
        .show_menu_on_left_click(false)
        .on_menu_event(|handle, event| match event.id.as_ref() {
            "open" => show_window(handle),
            "clip" => {
                let first = handle.state::<App>().recorder.active().shortcuts[0].clone();
                save(handle, first.seconds, first.sound);
            }
            "record" => toggle_tape(handle),
            "pause" => toggle_buffer(handle),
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
    std::thread::spawn(move || {
        // Ein Update des Spiels setzt seine Einstellungen zurück, und beim Ausschalten kann etwas liegen bleiben.
        if let Err(e) = reports::connect(&settings.auto.on) {
            capture::log(&e);
        }
        clips::rescue_tapes(&settings.dir);
        tidy(&settings);
    });
    let listener = recorder.clone();
    std::thread::spawn(move || reports::watch(&listener, &reports));
    let (h, judge) = (handle.clone(), recorder.clone());
    std::thread::spawn(move || moments::watch(incoming, &judge, |moment| save_moment(&h, moment)));
    std::thread::spawn(move || recorder.run());
    let h = handle.clone();
    std::thread::spawn(move || {
        let hardware = capture::hardware();
        *h.state::<App>().hardware.lock().unwrap() = Some(hardware);
    });
    let h = handle.clone();
    std::thread::spawn(move || watch_state(&h));
    std::thread::spawn(move || watch_updates(&handle));
    Ok(())
}

fn main() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{ABOVE_NORMAL_PRIORITY_CLASS, GetCurrentProcess, SetPriorityClass};
        // Wie ffmpeg: Kommt clipper neben einem Spiel zu spät dran, stockt der Ton und damit auch das Bild.
        SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS);
    }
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
            state, choices, set_settings, set_paused, untick, enable_capture_service, pick_folder, pick_music, save_clip, screenshot, record, list_clips,
            rename_clip, describe_clips, drag_clips, delete_clips, show_clip, copy_clip, upload_clip, still, clip_info, export,
            cancel_export, open_folder, open_log, check_update, install_update, set_editing, suggest, take_open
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
                    let handle = window.app_handle().clone();
                    taskbar::hold(move || show_window(&handle));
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
