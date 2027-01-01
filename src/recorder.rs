//! Hält die Aufnahme am Laufen: wählt das Ziel, startet bei Änderungen neu und füllt den Puffer.
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde::Serialize;

use crate::audio::Hub;
use crate::capture::{self, DetectError};
use crate::moments::Report;
use crate::ring::{PACKET, Ring, starts_picture};
use crate::settings::{Encoder, Settings, Source};
use crate::sources::{self, Grab, Target, Watcher};
use crate::text::{say, t};

#[derive(Clone, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Status {
    Starting,
    Recording { encoder: Encoder, width: u32, height: u32 },
    /// Kein Spiel gestartet, oder das Fenster ist minimiert.
    Waiting,
    Paused,
    NoFfmpeg,
    Failed { message: String },
}

/// Normale Aufnahme: schreibt mit, was ohnehin in den Puffer läuft.
struct Tape {
    path: PathBuf,
    file: Option<BufWriter<File>>,
    /// Angefangenes Bild. In die Datei kommen nur vollständige.
    pending: Vec<u8>,
    started: Instant,
    game: Option<String>,
    marks: Vec<f64>,
}

pub struct FinishedTape {
    pub path: PathBuf,
    pub game: Option<String>,
    pub seconds: u64,
    /// Markierte Stellen in Sekunden.
    pub marks: Vec<f64>,
}

pub struct Recorder {
    pub settings: Arc<Mutex<Settings>>,
    pub status: Mutex<Status>,
    pub ring: Mutex<Ring>,
    /// Bilder pro Sekunde, die gerade wirklich ankommen.
    pub rate: AtomicU32,
    paused: AtomicBool,
    target: Mutex<Option<Target>>,
    /// Zählt hoch, sobald die laufende Aufnahme nicht mehr zu Ziel oder Einstellungen passt.
    epoch: AtomicU64,
    child: Mutex<Option<Child>>,
    /// Letztes Bild einer Quelle, die laufend welche liefern muss. `None` bei Fenstern, die dürfen stillstehen.
    last_picture: Mutex<Option<Instant>>,
    tape: Mutex<Option<Tape>>,
    /// Hinweis zu einem Spiel, dessen Bild Windows nicht hergibt. Er bleibt, bis es klappt, denn im Spiel sieht ihn niemand.
    pub blocked: Mutex<Option<(String, String)>>,
    on_tape_cut: Box<dyn Fn(FinishedTape) + Send + Sync>,
    /// Was für Auto-Clips infrage kommt.
    reports: Sender<Report>,
}

impl Recorder {
    /// `on_tape_cut` bekommt Aufnahmen, die ohne Zutun des Nutzers enden, etwa weil das Spiel zu ist.
    pub fn new(settings: Settings, reports: Sender<Report>, on_tape_cut: impl Fn(FinishedTape) + Send + Sync + 'static) -> Self {
        Recorder {
            ring: Mutex::new(Ring::new(Duration::from_secs(settings.buffer_seconds()))),
            settings: Arc::new(Mutex::new(settings)),
            status: Mutex::new(Status::Starting),
            rate: AtomicU32::new(0),
            paused: AtomicBool::new(false),
            target: Mutex::new(None),
            epoch: AtomicU64::new(0),
            child: Mutex::new(None),
            last_picture: Mutex::new(None),
            tape: Mutex::new(None),
            blocked: Mutex::new(None),
            on_tape_cut: Box::new(on_tape_cut),
            reports,
        }
    }

    pub fn game(&self) -> Option<String> {
        self.target.lock().unwrap().as_ref()?.game.clone()
    }

    /// Die Einstellungen, die gerade gelten, samt denen für das laufende Spiel.
    pub fn active(&self) -> Settings {
        let game = self.game();
        self.settings.lock().unwrap().for_game(game.as_deref())
    }

    /// Der Puffer hält je nach Spiel verschieden viel.
    pub fn fit_buffer(&self) {
        let keep = Duration::from_secs(self.active().buffer_seconds());
        self.ring.lock().unwrap().set_keep(keep);
    }

    pub fn playing(&self) -> bool {
        let target = self.target.lock().unwrap().clone();
        target.is_some_and(|target| sources::in_front(&target))
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
        if paused {
            self.interrupt();
        }
    }

    /// Vor dem Beenden: ffmpeg soll weder weiterlaufen noch einem Update im Weg stehen.
    pub fn shut_down(&self) {
        self.set_paused(true);
        if let Some(mut child) = self.child.lock().unwrap().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    /// Beendet die laufende Aufnahme, damit `run` mit dem aktuellen Stand neu beginnt.
    pub fn interrupt(&self) {
        self.epoch.fetch_add(1, Ordering::Relaxed);
        if let Some(child) = self.child.lock().unwrap().as_mut() {
            let _ = child.kill();
        }
    }

    pub fn taping_seconds(&self) -> Option<u64> {
        self.tape.lock().unwrap().as_ref().map(|t| t.started.elapsed().as_secs())
    }

    pub fn start_tape(&self, dir: &Path) -> Result<(), String> {
        if !matches!(*self.status.lock().unwrap(), Status::Recording { .. }) {
            return Err(t("Gerade wird nichts aufgenommen.", "Nothing is being recorded right now.").into());
        }
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = dir.join(format!("{}{TAPE_SUFFIX}", chrono::Local::now().format("%Y-%m-%d_%H-%M-%S")));
        let game = self.game();
        let mut tape = self.tape.lock().unwrap();
        if tape.is_none() {
            *tape = Some(Tape { path, file: None, pending: Vec::new(), started: Instant::now(), game, marks: Vec::new() });
        }
        Ok(())
    }

    /// Merkt sich die jetzige Stelle der laufenden Aufnahme und liefert, die wievielte es ist.
    // shortcut: nach einem Absturz sind die Marker weg, dann müssten sie neben der Rohdatei liegen.
    pub fn mark(&self, pressed: Instant) -> Option<usize> {
        let mut slot = self.tape.lock().unwrap();
        let tape = slot.as_mut()?;
        tape.marks.push(pressed.saturating_duration_since(tape.started).as_secs_f64());
        Some(tape.marks.len())
    }

    pub fn stop_tape(&self) -> Option<FinishedTape> {
        let mut tape = self.tape.lock().unwrap().take()?;
        if let Err(e) = tape.file.as_mut()?.flush() {
            capture::log(&format!("Aufnahme: {e}"));
        }
        Some(FinishedTape { path: tape.path, game: tape.game, seconds: tape.started.elapsed().as_secs(), marks: tape.marks })
    }

    fn set(&self, status: Status) {
        *self.status.lock().unwrap() = status;
    }

    fn wait(&self, epoch: u64, limit: Duration) {
        let start = Instant::now();
        while start.elapsed() < limit && self.epoch.load(Ordering::Relaxed) == epoch {
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Beobachtet Spiele, Fenster und Bildschirme. Läuft in einem eigenen Thread.
    pub fn watch(&self) {
        let mut watcher = Watcher::default();
        let mut before = None;
        let (mut last_turn, mut last_clock) = (Instant::now(), SystemTime::now());
        loop {
            // Der PC hat geschlafen: Bild und Ton hätten jetzt eine riesige Lücke. Geht die Uhr zurück, käme
            // nichts mehr, bis sie den alten Stand wieder erreicht.
            if last_turn.elapsed() > Duration::from_secs(10) || SystemTime::now() < last_clock {
                capture::log("Aufgewacht oder Uhr zurückgestellt, Aufnahme startet neu");
                self.interrupt();
            }
            (last_turn, last_clock) = (Instant::now(), SystemTime::now());
            let stuck = self.last_picture.lock().unwrap().is_some_and(|t| t.elapsed() > Duration::from_secs(6));
            if stuck && let Some(child) = self.child.lock().unwrap().as_mut() {
                capture::log("Es kommen keine Bilder mehr");
                let _ = child.kill();
            }
            let (source, games) = {
                let s = self.settings.lock().unwrap();
                (s.source.clone(), s.games.clone())
            };
            let now = watcher.resolve(&source, &games);
            // Nur übernehmen, was zweimal hintereinander gilt: Beim Start wechseln Spiele oft kurz Fenster
            // und Größe. Und eine laufende Aufnahme soll kein Fensterwechsel zerteilen.
            let stable = before == now;
            before = now.clone();
            // Eigene Funktion, damit die Sperre vor der Pause weg ist. Wer das Ziel wissen will, hielt sonst
            // so lange den Puffer an, und der Aufnahme fehlten Bilder.
            if stable && self.retarget(now) {
                self.interrupt();
            }
            self.fit_buffer();
            std::thread::sleep(Duration::from_millis(700));
        }
    }

    /// Übernimmt das neue Ziel. `true` heißt, die Aufnahme muss dafür neu starten.
    fn retarget(&self, now: Option<Target>) -> bool {
        // Vorher fragen: Beim Schreiben auf eine langsame Festplatte wartet das, und auf `target` warten die Tasten.
        let taping = self.taping_seconds().is_some();
        let mut target = self.target.lock().unwrap();
        let game = |target: &Option<Target>| target.as_ref().and_then(|t| t.game.clone());
        let same_picture = game(&target) == game(&now) || {
            let settings = self.settings.lock().unwrap();
            settings.for_game(game(&target).as_deref()).picture() == settings.for_game(game(&now).as_deref()).picture()
        };
        if *target == now && same_picture {
            if let (Some(old), Some(new)) = (target.as_mut(), now) {
                old.game = new.game;
            }
            return false;
        }
        // Ist das Fenster zu, käme sonst nur noch Ton ohne Bild.
        let window = target.as_ref().map(|t| &t.grab).filter(|g| matches!(g, Grab::Window { .. }));
        let gone = now.as_ref().is_none_or(|new| window.is_some_and(|old| *old != new.grab));
        let restart = !taping || gone;
        if restart {
            *target = now;
        }
        restart
    }

    /// Manche Fassungen von Windows 11 geben im exklusiven Vollbild gar kein Bild her (obsproject/obs-studio#14021).
    fn give_up(&self, target: &Target, epoch: u64) {
        let game = target.game.clone().unwrap_or_else(|| t("Das Spiel", "The game").into());
        let message = say!(
            "{game} läuft im exklusiven Vollbild, und Windows gibt das Bild dort nicht her. Stell im Spiel „Randlos“ ein (Borderless).",
            "{game} runs in exclusive fullscreen, where Windows doesn't let clipper see the picture. Set the game to borderless."
        );
        // Sonst käme mit der Taste noch das Menü von vorher.
        self.ring.lock().unwrap().clear();
        *self.blocked.lock().unwrap() = Some((game, message.clone()));
        self.set(Status::Failed { message });
        // Jeder Versuch kostet das Spiel FPS. Ein neuer Anzeigemodus beendet das Warten sofort.
        self.wait(epoch, Duration::from_secs(60));
    }

    /// Schaut, bis das erste Mal etwas zu sehen ist. Auf manchen PCs bleibt das Bild im exklusiven Vollbild schwarz,
    /// ohne dass Windows einen Fehler meldet.
    fn watch_black(&self, game: &str, stopped: &Receiver<()>) {
        let mut last = Instant::now();
        let mut black = 0;
        while stopped.recv_timeout(Duration::from_secs(3)) == Err(RecvTimeoutError::Timeout) {
            let (header, new) = {
                let ring = self.ring.lock().unwrap();
                (ring.header(), ring.after(last))
            };
            let Some((newest, chunk)) = new.last() else { continue };
            last = *newest;
            match crate::sight::black(&header, chunk) {
                Ok(true) => black += 1,
                Ok(false) => {
                    self.blocked.lock().unwrap().take_if(|(blocked, _)| blocked == game);
                    return;
                }
                Err(e) => return capture::log(&format!("Bild nicht geprüft: {e}")),
            }
            // Ladebildschirme sind auch schwarz, aber selten so lang. Aufgenommen wird weiter, falls doch noch etwas kommt.
            if black == 5 {
                capture::log(&format!("{game}: Das Bild bleibt schwarz"));
                let message = say!(
                    "{game} bleibt in der Aufnahme schwarz. Stell im Spiel „Randlos“ ein (Borderless), dann ist das Bild da.",
                    "{game} stays black in the recording. Set the game to borderless to get the picture."
                );
                *self.blocked.lock().unwrap() = Some((game.into(), message));
            }
        }
    }

    /// Nimmt auf, solange das Programm lebt. Läuft in einem eigenen Thread.
    pub fn run(&self) {
        let mut known = Vec::new();
        let mut wish = None;
        // Fehlversuche in Folge mit demselben Ziel. Beim Start schalten Spiele den Bildmodus oft mehrmals um.
        let mut misses = 0;
        loop {
            if self.paused() {
                self.ring.lock().unwrap().clear();
                self.set(Status::Paused);
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            let epoch = self.epoch.load(Ordering::Relaxed);
            let settings = self.active();
            let Some(target) = self.target.lock().unwrap().clone() else {
                let waits = matches!(settings.source, Source::Game | Source::Window { .. } | Source::Auto);
                self.set(if waits { Status::Waiting } else { Status::Starting });
                self.wait(epoch, Duration::from_secs(1));
                continue;
            };
            self.set(Status::Starting);
            // Was mit dem vorigen Encoder ging, soll den neu gewählten nicht verdecken.
            if wish.replace(settings.encoder) != Some(settings.encoder) {
                known.clear();
            }
            match capture::detect(&settings, &target, &mut known, &|| self.epoch.load(Ordering::Relaxed) != epoch) {
                Ok(video) => {
                    let began = Instant::now();
                    let result = std::thread::scope(|scope| {
                        let (_running, stopped) = channel();
                        if let Some(game) = &target.game {
                            scope.spawn(move || self.watch_black(game, &stopped));
                        }
                        self.record(&video, &settings, &target, epoch)
                    });
                    *self.last_picture.lock().unwrap() = None;
                    self.rate.store(0, Ordering::Relaxed);
                    self.child.lock().unwrap().take().map(|mut c| c.kill().and_then(|()| c.wait()));
                    if let Some(tape) = self.stop_tape() {
                        (self.on_tape_cut)(tape);
                    }
                    if self.epoch.load(Ordering::Relaxed) == epoch {
                        capture::log(&format!("Aufnahme unterbrochen: {result:?}"));
                        misses = if began.elapsed() < Duration::from_secs(10) { misses + 1 } else { 1 };
                        if target.grab == Grab::Exclusive && misses > 2 {
                            self.give_up(&target, epoch);
                            continue;
                        }
                        self.set(Status::Failed { message: t("Die Aufnahme wurde unterbrochen und startet neu.", "The recording was interrupted and is restarting.").into() });
                        self.wait(epoch, Duration::from_secs(2));
                    } else {
                        misses = 0;
                    }
                }
                Err(DetectError::NoFfmpeg) => {
                    self.set(Status::NoFfmpeg);
                    self.wait(epoch, Duration::from_secs(5));
                }
                // Während der Suche hat sich etwas geändert, also mit dem neuen Stand von vorn.
                Err(DetectError::NothingWorks) if self.epoch.load(Ordering::Relaxed) != epoch => misses = 0,
                Err(DetectError::NothingWorks) => {
                    misses += 1;
                    if target.grab == Grab::Exclusive && misses > 2 {
                        self.give_up(&target, epoch);
                        continue;
                    }
                    self.set(Status::Failed { message: t("Der Bildschirm lässt sich gerade nicht aufnehmen.", "The screen can't be recorded right now.").into() });
                    self.wait(epoch, Duration::from_secs(5));
                }
            }
        }
    }

    fn record(&self, video: &capture::Video, settings: &Settings, target: &Target, epoch: u64) -> std::io::Result<()> {
        let (width, height) = capture::output_size(target.rect, settings.resolution);
        let (mut child, start) = capture::spawn(video, settings, height)?;
        let _hub = Hub::start(start, target.pid, &self.settings, &self.reports, child.stdin.take().unwrap());
        let out = child.stdout.take().unwrap();
        *self.child.lock().unwrap() = Some(child);
        self.ring.lock().unwrap().begin();
        let picture = || *self.last_picture.lock().unwrap() = video.steady.then(Instant::now);
        picture();
        let mut running = false;
        let (mut frames, mut since) = (0, Instant::now());
        let (mut recent, mut tick) = (0, Instant::now());
        capture::read_packets(out, |packet| {
            if self.epoch.load(Ordering::Relaxed) != epoch {
                return false;
            }
            if starts_picture(packet) {
                picture();
                frames += 1;
                recent += 1;
            }
            if tick.elapsed() > Duration::from_secs(2) {
                self.rate.store((recent as f64 / tick.elapsed().as_secs_f64()).round() as u32, Ordering::Relaxed);
                (recent, tick) = (0, Instant::now());
            }
            if since.elapsed() > Duration::from_secs(60) {
                capture::log(&format!("{:.0} von {} Bildern pro Sekunde", frames as f64 / since.elapsed().as_secs_f64(), settings.fps));
                (frames, since) = (0, Instant::now());
            }
            let (keyframe, header) = {
                let mut ring = self.ring.lock().unwrap();
                let keyframe = ring.push(packet);
                (keyframe, if keyframe { ring.header() } else { Vec::new() })
            };
            if keyframe && !running {
                running = true;
                self.set(Status::Recording { encoder: video.encoder, width, height });
            }
            self.write_tape(packet, keyframe, &header);
            true
        })
    }

    fn write_tape(&self, packet: &[u8; PACKET], keyframe: bool, header: &[u8]) {
        let mut slot = self.tape.lock().unwrap();
        let Some(tape) = slot.as_mut() else { return };
        let result = match &mut tape.file {
            Some(file) => {
                let result = if starts_picture(packet) { file.write_all(&std::mem::take(&mut tape.pending)) } else { Ok(()) };
                tape.pending.extend(packet);
                result
            }
            None if keyframe => {
                // Vor dem Anlegen: Wacht die Festplatte dafür erst auf, lägen sonst alle Marker zu früh.
                tape.started = Instant::now();
                tape.marks.fill(0.0);
                File::create(&tape.path).and_then(|file| {
                    let file = tape.file.insert(BufWriter::new(file));
                    tape.pending = packet.to_vec();
                    file.write_all(header)
                })
            }
            None => Ok(()),
        };
        if let Err(e) = result {
            // Meist ist der Datenträger voll. Was schon geschrieben ist, bleibt erhalten.
            capture::log(&format!("Aufnahme abgebrochen: {e}"));
            drop(slot);
            if let Some(tape) = self.stop_tape() {
                (self.on_tape_cut)(tape);
            }
        }
    }
}

/// Rohdatei einer laufenden Aufnahme. Nach einem Absturz lassen sich solche Dateien noch retten.
pub const TAPE_SUFFIX: &str = ".aufnahme.ts";

#[cfg(test)]
mod tests {
    use super::*;

    /// Die Oberfläche fragt jede Sekunde. Wartet sie dabei, verliert die Aufnahme Bilder.
    #[test]
    fn watching_never_blocks_questions() {
        let recorder = Arc::new(Recorder::new(Settings::default(), std::sync::mpsc::channel().0, |_| {}));
        let watcher = recorder.clone();
        std::thread::spawn(move || watcher.watch());
        let (start, mut longest) = (Instant::now(), Duration::ZERO);
        while start.elapsed() < Duration::from_millis(1600) {
            let asked = Instant::now();
            recorder.game();
            longest = longest.max(asked.elapsed());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(longest < Duration::from_millis(200), "{longest:?}");
    }

    #[test]
    fn marks_count_from_the_first_picture() {
        let recorder = Recorder::new(Settings::default(), std::sync::mpsc::channel().0, |_| {});
        assert_eq!(recorder.mark(Instant::now()), None);
        let path = std::env::temp_dir().join(format!("clipper-marker-{}", std::process::id()));
        let (file, pending, marks) = (None, Vec::new(), Vec::new());
        *recorder.tape.lock().unwrap() = Some(Tape { path: path.clone(), file, pending, started: Instant::now(), game: recorder.game(), marks });
        let later = |seconds| Instant::now() + Duration::from_secs(seconds);
        assert_eq!(recorder.mark(later(9)), Some(1)); // Die Datei beginnt erst mit dem nächsten ganzen Bild
        recorder.write_tape(&[0; PACKET], true, b"");
        assert_eq!(recorder.mark(later(3)), Some(2));
        let marks = recorder.stop_tape().unwrap().marks;
        assert!(marks[0] == 0.0 && (marks[1] - 3.0).abs() < 0.5, "{marks:?}");
        std::fs::remove_file(path).unwrap();
    }
}
