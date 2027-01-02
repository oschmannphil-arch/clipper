//! Hält die Aufnahme am Laufen: wählt das Ziel, startet bei Änderungen neu und füllt den Puffer.
use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde::Serialize;

use crate::audio::Hub;
use crate::capture::{self, DetectError, Pace, WINDOW};
use crate::moments::{self, Report};
use crate::ring::{Chunk, PACKET, Ring, is_video, starts_keyframe, starts_picture};
use crate::settings::{Encoder, Settings, Source};
use crate::sight::{self, Look};
use crate::sources::{self, Grab, Rect, Target, Watcher};
use crate::text::{say, t};

#[derive(Clone, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Status {
    Starting,
    /// `slow` heißt, es kommen zu wenige Bilder an, und den Rest füllen Kopien auf.
    Recording { encoder: Encoder, width: u32, height: u32, slow: bool },
    /// Kein Spiel gestartet, oder das Fenster ist minimiert.
    Waiting,
    Paused,
    NoFfmpeg,
    Failed { message: String },
    /// Das Bild vom Spiel kommt nicht an, der Grund steht in `Recorder::blocked`.
    Blocked,
}

/// Normale Aufnahme: schreibt mit, was ohnehin in den Puffer läuft.
struct Tape {
    path: PathBuf,
    file: Option<BufWriter<File>>,
    /// Die letzte Sekunde, ein Stück pro Bild. Schiebt sich etwas vor das Spiel, fällt es erst nach einem Moment auf, und was
    /// einmal in der Datei steht, geht nicht mehr weg.
    pending: VecDeque<(Instant, Vec<u8>)>,
    started: Instant,
    game: Option<String>,
    marks: Vec<f64>,
    picture: Picture,
}

/// Was über das Bild einer Aufnahme bekannt ist.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Picture {
    #[default]
    Unchecked,
    /// Das Spiel war wenigstens eine Zeit lang zu sehen.
    Good,
    /// Es war zu sehen, am Ende hing die Aufnahme aber.
    Stuck,
    /// Es war von Anfang an schwarz oder hing.
    Wrong,
}

pub struct FinishedTape {
    pub path: PathBuf,
    pub game: Option<String>,
    pub picture: Picture,
    pub seconds: u64,
    /// Markierte Stellen in Sekunden.
    pub marks: Vec<f64>,
}

/// Hinweis zu einem Spiel, dessen Bild nicht in die Aufnahme kommt. Er bleibt, bis es klappt, denn im Spiel sieht ihn niemand.
#[derive(Clone, Serialize)]
pub struct Blocked {
    #[serde(skip)]
    game: String,
    /// Nur beim exklusiven Vollbild: das Programm, für das schon alles nachgesehen ist.
    #[serde(skip)]
    pid: Option<u32>,
    message: String,
    /// Programme mit dem Haken, der daran schuld ist.
    ticked: Vec<String>,
}

/// Um wie viel `other` flüssiger ist als `now`, jeweils gemessen an der Aufnahme daneben. `None`, wenn es sich nicht lohnt:
/// Ein Wechsel leert den Puffer, also muss der Vorsprung deutlich sein und in jeder Runde bestehen.
fn lead(now: &[Pace], other: &[Pace]) -> Option<f64> {
    let share = |pace: &Pace| pace.own / pace.beside.max(1.0);
    if now.len() != other.len() || now.iter().chain(other).any(|pace| pace.own == 0.0) {
        return None;
    }
    let lead = other.iter().map(share).sum::<f64>() / now.iter().map(share).sum::<f64>();
    (lead > 1.2 && now.iter().zip(other).all(|(now, other)| share(other) > share(now))).then_some(lead)
}

/// Ein laufendes Spiel. Beim ganzen Bildschirm als Quelle gibt es keinen Prozess dazu.
type Key = (Option<u32>, Option<String>);

fn key(target: &Target) -> Key {
    (target.pid, target.game.clone())
}

pub struct Recorder {
    pub settings: Arc<Mutex<Settings>>,
    pub status: Mutex<Status>,
    pub ring: Mutex<Ring>,
    /// Bilder pro Sekunde, die gerade wirklich ankommen.
    pub rate: AtomicU32,
    /// Zählt alle aufgenommenen Bilder, zum Vergleichen.
    pictures: AtomicU32,
    paused: AtomicBool,
    target: Mutex<Option<Target>>,
    /// Wo das gerade liegt. Verschieben startet die Aufnahme nicht neu, `target` weiß davon also nichts.
    place: Mutex<Rect>,
    /// Zählt hoch, sobald die laufende Aufnahme nicht mehr zu Ziel oder Einstellungen passt.
    epoch: AtomicU64,
    child: Mutex<Option<Child>>,
    /// Letztes Bild einer Quelle, die laufend welche liefern muss. `None` bei Fenstern, die dürfen stillstehen.
    last_picture: Mutex<Option<Instant>>,
    tape: Mutex<Option<Tape>>,
    pub blocked: Mutex<Option<Blocked>>,
    /// Wege, auf denen das Bild eines Spiels fehlte oder hing, je Prozess. Ohne Prozess gilt es, bis sich das Ziel ändert.
    missed: Mutex<Vec<(Option<u32>, &'static str)>>,
    /// Der Weg, auf dem gerade aufgenommen wird.
    way: Mutex<&'static str>,
    /// Spiel und Variante, die dort beim Vergleich die meisten Bilder schaffte.
    smoothest: Mutex<Option<(Key, String)>>,
    /// Spiel, für das zuletzt verglichen wurde, ab wann es wieder darf und die Pause danach.
    compared: Mutex<Option<(Key, Instant, Duration)>>,
    /// Hält, wer gerade umschaltet. F8 und die Wache können denselben Hänger zugleich bemerken.
    switching: Mutex<()>,
    /// Wann zuletzt ein hängendes Bild auffiel. Was davor aus dem Puffer kam, ist verdächtig, auch wenn es inzwischen wieder läuft.
    lost_at: Mutex<Option<Instant>>,
    /// Aufgenommen wird der Bildschirm, und gerade liegt etwas anderes vor dem Spiel.
    covered: AtomicBool,
    /// Dem Puffer fehlt deshalb das Ende, weiter geht es erst mit dem nächsten Keyframe.
    cut_off: AtomicBool,
    /// Von welchem Spiel der Inhalt des Puffers ist.
    filled: Mutex<Option<String>>,
    /// Im Puffer ist kein brauchbares Bild, der Grund steht in `blocked`.
    blank: AtomicBool,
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
            pictures: AtomicU32::new(0),
            paused: AtomicBool::new(false),
            target: Mutex::new(None),
            epoch: AtomicU64::new(0),
            child: Mutex::new(None),
            last_picture: Mutex::new(None),
            tape: Mutex::new(None),
            blocked: Mutex::new(None),
            missed: Mutex::new(Vec::new()),
            way: Mutex::new(""),
            smoothest: Mutex::new(None),
            compared: Mutex::new(None),
            switching: Mutex::new(()),
            lost_at: Mutex::new(None),
            place: Mutex::default(),
            covered: AtomicBool::new(false),
            cut_off: AtomicBool::new(false),
            filled: Mutex::new(None),
            blank: AtomicBool::new(false),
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
        if let Some(reason) = self.blank() {
            return Err(reason);
        }
        // Liegt nur clipper selbst davor, beginnt sie, sobald das Spiel wieder zu sehen ist.
        if !self.covered.load(Ordering::Relaxed) {
            self.live()?;
        }
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = dir.join(format!("{}{TAPE_SUFFIX}", chrono::Local::now().format("%Y-%m-%d_%H-%M-%S")));
        let game = self.game();
        let mut tape = self.tape.lock().unwrap();
        if tape.is_none() {
            *tape = Some(Tape { path, file: None, pending: VecDeque::new(), started: Instant::now(), game, marks: Vec::new(), picture: Picture::default() });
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
        let file = tape.file.as_mut()?;
        tape.pending.pop_back(); // noch nicht fertig
        if let Err(e) = tape.pending.iter().try_for_each(|(_, picture)| file.write_all(picture)).and_then(|()| file.flush()) {
            capture::log(&format!("Aufnahme: {e}"));
        }
        Some(FinishedTape { path: tape.path, game: tape.game, seconds: tape.started.elapsed().as_secs(), marks: tape.marks, picture: tape.picture })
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
        let mut last_cover: Option<Instant> = None;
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
            let hidden: Vec<u32> = self.missed.lock().unwrap().iter().filter(|(_, way)| *way == WINDOW).filter_map(|(pid, _)| *pid).collect();
            let now = watcher.resolve(&source, &games, &hidden);
            // Nur übernehmen, was zweimal hintereinander gilt: Beim Start wechseln Spiele oft kurz Fenster
            // und Größe. Und eine laufende Aufnahme soll kein Fensterwechsel zerteilen.
            let stable = before == now;
            before = now.clone();
            // Mit „Spiel, sonst Hauptbildschirm“ soll der Bildschirm ja mit drauf.
            let over = source != Source::Auto && now.as_ref().is_some_and(sources::covered);
            // Eigene Funktion, damit die Sperre vor der Pause weg ist. Wer das Ziel wissen will, hielt sonst
            // so lange den Puffer an, und der Aufnahme fehlten Bilder.
            if stable && self.retarget(now) {
                self.interrupt();
                last_cover = None;
            }
            let left = self.target.lock().unwrap().as_ref().is_some_and(|old| sources::left(old, before.as_ref()));
            if over || left {
                last_cover = Some(Instant::now());
            }
            // Was jetzt aus dem Encoder kommt, ist etwas älter und zeigt noch kurz, was davor lag.
            self.cover(last_cover.is_some_and(|at| at.elapsed() < NOTICED));
            self.fit_buffer();
            std::thread::sleep(Duration::from_millis(700));
        }
    }

    /// Merkt sich, ob etwas vor dem Spiel liegt, und wirft weg, was davon schon aufgenommen ist. Nicht erst beim nächsten Bild:
    /// Steht auf dem Bildschirm alles still, kommt keins mehr.
    fn cover(&self, covered: bool) {
        if self.covered.swap(covered, Ordering::Relaxed) || !covered {
            return;
        }
        self.cut_off.store(true, Ordering::Relaxed);
        self.ring.lock().unwrap().forget(NOTICED);
        if let Some(tape) = self.tape.lock().unwrap().as_mut() {
            tape.pending.clear();
        }
        let mut status = self.status.lock().unwrap();
        if matches!(*status, Status::Recording { .. }) {
            *status = Status::Waiting;
        }
    }

    /// Übernimmt das neue Ziel. `true` heißt, die Aufnahme muss dafür neu starten.
    fn retarget(&self, now: Option<Target>) -> bool {
        // Vorher fragen: Beim Schreiben auf eine langsame Festplatte wartet das, und auf `target` warten die Tasten.
        let taping = self.taping_seconds().is_some();
        let mut target = self.target.lock().unwrap();
        if let (Some(old), Some(new)) = (&*target, &now)
            && old.grab == new.grab
        {
            *self.place.lock().unwrap() = new.rect;
        }
        let game = |target: &Option<Target>| target.as_ref().and_then(|t| t.game.clone());
        let same_picture = game(&target) == game(&now) || {
            let settings = self.settings.lock().unwrap();
            settings.for_game(game(&target).as_deref()).picture() == settings.for_game(game(&now).as_deref()).picture()
        };
        if *target == now && same_picture {
            if let (Some(old), Some(new)) = (target.as_mut(), now)
                && old.game != new.game
            {
                old.game = new.game.clone();
                *self.filled.lock().unwrap() = new.game;
            }
            return false;
        }
        // Ist das Spiel zu, käme sonst nur noch Ton ohne Bild, oder der Desktop.
        let play = target.as_ref().filter(|old| old.pid.is_some()).map(|old| (&old.grab, old.pid));
        let gone = now.as_ref().is_none_or(|new| new.grab == Grab::Exclusive || play.is_some_and(|old| old != (&new.grab, new.pid)));
        let restart = !taping || gone;
        if restart {
            if let Some(new) = &now {
                *self.place.lock().unwrap() = new.rect;
            }
            *target = now;
            self.missed.lock().unwrap().retain(|(pid, _)| pid.is_some());
        }
        restart
    }

    fn block(&self, game: &str, message: String, pid: Option<u32>, ticked: Vec<String>) {
        capture::log(&message);
        *self.blocked.lock().unwrap() = Some(Blocked { game: game.into(), pid, message, ticked });
    }

    /// Nimmt ein Spiel im exklusiven Vollbild nicht auf und sagt, was hilft.
    fn refuse(&self, target: &Target, epoch: u64) {
        let game = target.game.as_deref().unwrap_or(t("Das Spiel", "The game"));
        // Nach dem Wechsel zum Desktop und zurück steht schon alles da, vielleicht ist der Haken auch schon weg.
        let known = self.blocked.lock().unwrap().as_ref().is_some_and(|b| b.pid.is_some() && b.pid == target.pid);
        if !known {
            let ticked = target.pid.map(sources::unoptimized).unwrap_or_default();
            let message = if ticked.is_empty() {
                say!(
                    "{game} läuft im exklusiven Vollbild, dort sieht clipper das Bild nicht. Stell im Spiel „Randlos“ ein (Borderless).",
                    "{game} runs in exclusive fullscreen, where clipper can't see the picture. Set the game to borderless."
                )
            } else {
                say!(
                    "{game} läuft im exklusiven Vollbild, dort sieht clipper das Bild nicht. Schuld ist in Windows der Haken „Vollbildoptimierungen deaktivieren“.",
                    "{game} runs in exclusive fullscreen, where clipper can't see the picture. The cause is a tick in Windows: “Disable fullscreen optimizations”."
                )
            };
            self.block(game, message, target.pid, ticked);
        }
        self.blank.store(true, Ordering::Relaxed);
        self.ring.lock().unwrap().clear();
        self.set(Status::Blocked);
        self.wait(epoch, Duration::MAX);
        if !known {
            // Erst jetzt ist wieder etwas anderes als das Spiel zu sehen.
            self.announce(&say!("{game} wurde nicht aufgenommen. In clipper steht, was hilft.", "{game} wasn't recorded. Open clipper to see what helps."));
        }
    }

    /// Nimmt den Haken weg, der an `blocked` schuld ist.
    pub fn untick(&self) -> std::io::Result<()> {
        if let Some(blocked) = self.blocked.lock().unwrap().as_mut() {
            sources::optimize(&blocked.ticked)?;
            capture::log(&format!("Haken weg bei {:?}", blocked.ticked));
            blocked.ticked.clear();
            let game = &blocked.game;
            blocked.message = say!("Der Haken ist weg. Starte {game} neu, dann nimmt clipper es auf.", "The tick is gone. Restart {game} and clipper will record it.");
        }
        Ok(())
    }

    fn blank(&self) -> Option<String> {
        let blocked = self.blocked.lock().unwrap();
        blocked.as_ref().filter(|_| self.blank.load(Ordering::Relaxed)).map(|blocked| blocked.message.clone())
    }

    /// Holt mit `take` etwas aus dem Puffer, dazu das Spiel, das darin ist, und die Uhrzeit. Passt der Inhalt nicht, gibt es den
    /// Grund dafür.
    pub fn cut(&self, take: impl FnOnce(&Ring) -> Option<Vec<Chunk>>) -> Result<(Vec<Chunk>, Option<String>, Instant), String> {
        let taken = Instant::now();
        if let Some(reason) = self.blank() {
            return Err(reason);
        }
        let broken = matches!(*self.status.lock().unwrap(), Status::Starting | Status::Failed { .. } | Status::NoFfmpeg);
        let now = self.game();
        let game = self.filled.lock().unwrap().clone();
        let ring = self.ring.lock().unwrap();
        let ts = take(&ring).ok_or_else(|| t("Es ist noch nichts aufgenommen.", "Nothing has been recorded yet."))?;
        if broken && ring.idle() > Duration::from_secs(60) {
            return Err(t("Die Aufnahme ist seit über einer Minute unterbrochen.", "The recording has been interrupted for more than a minute.").into());
        }
        match now {
            // Im Puffer ist noch der Desktop oder das Spiel davor.
            Some(now) if Some(&now) != game.as_ref() => {
                Err(say!("Von {now} ist noch nichts aufgenommen. Versuch es gleich noch einmal.", "Nothing of {now} has been recorded yet. Try again in a moment."))
            }
            _ => Ok((ts, game, taken)),
        }
    }

    /// Kommt gerade wirklich etwas in den Puffer?
    pub fn live(&self) -> Result<(), String> {
        let live = matches!(*self.status.lock().unwrap(), Status::Recording { .. }) && !self.covered.load(Ordering::Relaxed);
        live.then_some(()).ok_or_else(|| t("Gerade wird nichts aufgenommen.", "Nothing is being recorded right now.").into())
    }

    fn look(&self, check: &mut sight::Check) -> Option<Look> {
        let ts = self.ring.lock().unwrap().snapshot(Duration::from_secs(1)).unwrap_or_default();
        match sight::newest(&ts) {
            Ok(recorded) => {
                let place = *self.place.lock().unwrap();
                let look = check.look(recorded, || sources::glance(place, 64, 36));
                if matches!(look, Look::Unclear | Look::Wrong) {
                    capture::log(&format!("Bild steht: {check}"));
                }
                Some(look)
            }
            Err(e) => {
                capture::log(&format!("Bild nicht geprüft: {e}"));
                None
            }
        }
    }

    /// Bewegt sich auf dem Bildschirm gerade etwas, in der Aufnahme aber nicht? Dann geht es auch gleich auf einem anderen Weg
    /// weiter. Die Antwort dauert nur länger, wenn es danach aussieht. `taken` ist, von wann der Ausschnitt ist, um den es geht:
    /// Hat seitdem schon jemand umgeschaltet, läuft das Bild zwar wieder, der Ausschnitt zeigt aber noch das hängende.
    pub fn stuck(&self, taken: Instant) -> bool {
        let noticed = || self.lost_at.lock().unwrap().is_some_and(|at| at > taken);
        let epoch = self.epoch.load(Ordering::Relaxed);
        let Some(target) = self.target.lock().unwrap().clone() else { return noticed() };
        let mut check = sight::Check::default();
        for pause in [0, 1500, 1500, 1500, 1500] {
            // Länger als von einem Keyframe zum nächsten, sonst ist das neueste Bild noch dasselbe.
            std::thread::sleep(Duration::from_millis(pause));
            if noticed() {
                return true;
            }
            if self.live().is_err() || !sources::in_front(&target) {
                return noticed();
            }
            match self.look(&mut check) {
                Some(Look::Wrong) => {
                    self.lost(&target, epoch);
                    return true;
                }
                Some(Look::Unclear) => {}
                _ => return noticed(),
            }
        }
        noticed()
    }

    /// Nimmt `target` ab jetzt auf dem nächsten Weg auf, denn auf `way` kam nichts an. `false`, wenn es keinen mehr gibt.
    fn next_way(&self, target: &Target, way: &'static str) -> bool {
        let next = if way == WINDOW {
            sources::screen_behind(&Target { rect: *self.place.lock().unwrap(), ..target.clone() })
        } else {
            let missed = self.missed.lock().unwrap();
            let left = capture::ways(target).iter().any(|other| *other != way && !missed.contains(&(target.pid, other)));
            left.then(|| target.clone())
        };
        let Some(next) = next else { return false };
        capture::log(&format!("{}: nicht mehr über {way}, sondern {:?}", target.game.as_deref().unwrap_or_default(), next.grab));
        self.missed.lock().unwrap().push((target.pid, way));
        if way == WINDOW {
            *self.place.lock().unwrap() = next.rect;
            self.target.lock().unwrap().replace(next);
        }
        self.interrupt();
        true
    }

    /// Im Bild fehlt das Spiel. Nimmt es anders auf oder sagt, was hilft. `true` heißt, es geht anders weiter.
    /// `epoch` ist die der Aufnahme, um die es geht: Hat inzwischen schon jemand umgeschaltet, fiele sonst ein Weg aus.
    fn lost(&self, target: &Target, epoch: u64) -> bool {
        let one_at_a_time = self.switching.lock().unwrap();
        if self.epoch.load(Ordering::Relaxed) != epoch {
            return true;
        }
        *self.lost_at.lock().unwrap() = Some(Instant::now());
        if let Some(tape) = self.tape.lock().unwrap().as_mut() {
            // Zwischen zwei Blicken liegen höchstens zwölf Sekunden. War bei einer längeren noch keiner gut, lag das Spiel
            // meist nur im Hintergrund, und sie kann trotzdem etwas zeigen.
            let short = tape.started.elapsed() < Duration::from_secs(30);
            tape.picture = if tape.picture == Picture::Unchecked && short { Picture::Wrong } else { Picture::Stuck };
        }
        let way = *self.way.lock().unwrap();
        // Der Bildschirm war nur flüssiger. Hängt er, ist das Fenster des Spiels wieder die bessere Wahl.
        if way != WINDOW && self.smoothest.lock().unwrap().take_if(|(game, label)| *game == key(target) && !label.starts_with(WINDOW)).is_some() {
            self.missed.lock().unwrap().retain(|missed| *missed != (target.pid, WINDOW));
        }
        let switched = self.next_way(target, way);
        self.ring.lock().unwrap().clear();
        let game = target.game.as_deref().unwrap_or_default();
        if switched {
            self.announce(&say!("Das Bild von {game} hing. clipper nimmt es jetzt anders auf.", "The picture of {game} was stuck. clipper now records it differently."));
            return true;
        }
        self.no_picture(game);
        self.blank.store(true, Ordering::Relaxed);
        drop(one_at_a_time);
        if let Some(tape) = self.stop_tape() {
            (self.on_tape_cut)(tape);
        }
        false
    }

    fn no_picture(&self, game: &str) {
        if self.blocked.lock().unwrap().as_ref().is_some_and(|blocked| blocked.game == game) {
            return;
        }
        let message = say!(
            "Das Bild von {game} kommt nicht an, deshalb gibt es keine Clips. Stell im Spiel „Randlos“ ein (Borderless).",
            "The picture of {game} doesn't arrive, so there are no clips. Set the game to borderless."
        );
        self.announce(&message);
        self.block(game, message, None, Vec::new());
    }

    fn announce(&self, message: &str) {
        if self.settings.lock().unwrap().overlay {
            crate::overlay::show(message, None);
        }
    }

    /// Achtet darauf, dass vom Spiel wirklich das ankommt, was zu sehen ist.
    fn watch_picture(&self, target: &Target, game: &str, epoch: u64, stopped: &Receiver<()>) {
        let (mut check, mut pause) = (sight::Check::default(), 3);
        let mut early: Option<Instant> = None;
        loop {
            // Läuft alles, ist der nächste Blick weit weg. Steht das Bild plötzlich, kommt er gleich. In ruhigen Spielen sieht es
            // oft nur so aus, deshalb zählt erst ein Vergleich, und auch den gibt es selten.
            for _ in 0..pause {
                if stopped.recv_timeout(Duration::from_secs(1)) != Err(RecvTimeoutError::Timeout) {
                    return;
                }
                if !check.moving() {
                    continue;
                }
                let (silent, ts) = {
                    let ring = self.ring.lock().unwrap();
                    // Kommt gar nichts mehr, hängt es eher, als wenn sich nur wenig tut.
                    let silent = ring.idle() > Duration::from_secs(2);
                    let rest = Duration::from_secs(if silent { 10 } else { 30 });
                    if early.is_some_and(|at| at.elapsed() < rest) || ring.still().is_none_or(|since| since.elapsed() < Duration::from_secs(2)) {
                        continue;
                    }
                    (silent, ring.snapshot(Duration::from_secs(2)).unwrap_or_default())
                };
                early = Some(Instant::now());
                // Kommt gar kein Bild mehr, gibt es nichts zu vergleichen.
                if silent || sight::calm(&ts) {
                    check = sight::Check::default();
                    break;
                }
            }
            if self.live().is_err() || !sources::in_front(target) {
                (check, pause) = (sight::Check::default(), 3);
                continue;
            }
            let Some(look) = self.look(&mut check) else { return };
            match look {
                Look::Moves => {
                    if self.blank.swap(false, Ordering::Relaxed) {
                        self.ring.lock().unwrap().begin(); // davor ist nichts Brauchbares
                    }
                    self.blocked.lock().unwrap().take_if(|blocked| blocked.game == game);
                    if let Some(tape) = self.tape.lock().unwrap().as_mut() {
                        tape.picture = Picture::Good;
                    }
                }
                Look::Same | Look::Unclear => {}
                // Auch der Bildschirm ist schwarz. Was vorher kam, ist noch brauchbar, und beim Speichern zeigt sich der Rest.
                Look::Dark => {
                    self.no_picture(game);
                }
                Look::Wrong if self.lost(target, epoch) => return,
                // Weiter geschaut wird, falls doch noch etwas kommt.
                Look::Wrong => {
                    pause = 12;
                    continue;
                }
            }
            pause = check.pause();
        }
    }

    /// Nimmt auf, solange das Programm lebt. Läuft in einem eigenen Thread.
    pub fn run(&self) {
        let mut known = Vec::new();
        let mut wish = None;
        let mut misses = 0;
        // Wie oft in Folge nur der langsame Weg ging.
        let mut slow = 0;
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
            if target.grab == Grab::Exclusive {
                self.refuse(&target, epoch);
                continue;
            }
            // Kam von diesem Spiel nichts an, gilt das, bis wieder etwas zu sehen ist.
            let lost = self.blocked.lock().unwrap().as_ref().is_some_and(|b| b.pid.is_none() && target.game.as_ref() == Some(&b.game));
            if !lost {
                self.blank.store(false, Ordering::Relaxed);
            }
            self.set(Status::Starting);
            // Was mit dem vorigen Encoder ging, soll den neu gewählten nicht verdecken.
            if wish.replace(settings.encoder) != Some(settings.encoder) {
                known.clear();
            }
            let skip: Vec<&str> = self.missed.lock().unwrap().iter().filter(|(pid, _)| *pid == target.pid).map(|(_, way)| *way).collect();
            // Ging es schon einmal schnell, lohnt es sich, kurz darauf zu warten.
            let hurry = known.is_empty() || misses > 1;
            // Gilt nur für dieses Spiel: Für andere ist meist ein sparsamerer Weg flüssig genug.
            let mut smoothest: Vec<String> = self.smoothest.lock().unwrap().iter().filter(|(game, _)| *game == key(&target)).map(|(_, label)| label.clone()).collect();
            let known = if smoothest.is_empty() { &mut known } else { &mut smoothest };
            match capture::detect(&settings, &target, known, &skip, hurry, &|| self.epoch.load(Ordering::Relaxed) != epoch) {
                Ok(video) => {
                    misses = 0;
                    slow = if video.slow() { slow + 1 } else { 0 };
                    capture::log(&format!("Nimmt auf: {:?} {:?} mit {}", target.grab, target.rect, video.label));
                    *self.way.lock().unwrap() = video.way;
                    let result = std::thread::scope(|scope| {
                        let (_running, stopped) = channel();
                        let (_recording, done) = channel();
                        let (_playing, ended) = channel();
                        let (target, settings, skip) = (&target, &settings, &skip);
                        if let Some(game) = &target.game {
                            scope.spawn(move || self.watch_picture(target, game, epoch, &stopped));
                            if slow == 0 && video.encoder != Encoder::Cpu {
                                let video = &video;
                                scope.spawn(move || self.watch_pace(video, settings, target, epoch, &ended));
                            }
                        }
                        if slow > 0 {
                            let pause = Duration::from_secs(30) * 2u32.pow((slow - 1).min(4));
                            scope.spawn(move || self.watch_for_speed(target, settings, skip, epoch, pause, &done));
                        }
                        self.record(&video, settings, target, epoch)
                    });
                    *self.last_picture.lock().unwrap() = None;
                    self.rate.store(0, Ordering::Relaxed);
                    self.child.lock().unwrap().take().map(|mut c| c.kill().and_then(|()| c.wait()));
                    let taping = self.taping_seconds().is_some();
                    if let Some(tape) = self.stop_tape() {
                        (self.on_tape_cut)(tape);
                    } else if taping {
                        self.announce(t("Die Aufnahme ist leer, vom Spiel kam kein Bild.", "The recording is empty, no picture of the game arrived."));
                    }
                    if self.epoch.load(Ordering::Relaxed) == epoch {
                        capture::log(&format!("Aufnahme unterbrochen: {result:?}"));
                        self.set(Status::Failed { message: t("Die Aufnahme wurde unterbrochen und startet neu.", "The recording was interrupted and is restarting.").into() });
                        self.wait(epoch, Duration::from_secs(2));
                    }
                }
                Err(DetectError::NoFfmpeg) => {
                    self.set(Status::NoFfmpeg);
                    self.wait(epoch, Duration::from_secs(5));
                }
                // Während der Suche hat sich etwas geändert, also mit dem neuen Stand von vorn.
                Err(DetectError::NothingWorks) if self.epoch.load(Ordering::Relaxed) != epoch => misses = 0,
                Err(DetectError::NothingWorks) => {
                    // Beim Laden eines Spiels ist der PC oft so beschäftigt, dass es nicht gleich klappt. Und am Sperrbildschirm
                    // geht gar nichts, das liegt nicht am Spiel. Beim Bildschirm kommt danach der langsame Weg dran.
                    misses += 1;
                    // Ein Spiel, das gerade erst startet, braucht etwas. Ohne den Dienst klappt es mit Fenstern dagegen nie.
                    let hopeless = misses > 4 || sources::capture_service() != sources::CaptureService::On;
                    if hopeless && matches!(target.grab, Grab::Window { .. }) && sources::in_front(&target) && self.next_way(&target, WINDOW) {
                        misses = 0;
                        continue;
                    }
                    self.set(Status::Failed { message: t("Der Bildschirm lässt sich gerade nicht aufnehmen.", "The screen can't be recorded right now.").into() });
                    self.wait(epoch, Duration::from_secs(if misses > 4 { 5 } else { 1 }));
                }
            }
        }
    }

    /// Nimmt gerade der langsame Weg auf, obwohl es noch andere gibt? Dann geht es auf einem schnellen weiter, sobald einer klappt.
    fn watch_for_speed(&self, target: &Target, settings: &Settings, skip: &[&str], epoch: u64, mut pause: Duration, done: &Receiver<()>) {
        let skip = [skip, &[capture::SLOW]].concat();
        if capture::ways(target).iter().all(|way| skip.contains(way)) {
            return;
        }
        while done.recv_timeout(pause) == Err(RecvTimeoutError::Timeout) {
            // Umschalten beendet eine Aufnahme, und lieber ruckelt sie als dass sie aufhört.
            if self.taping_seconds().is_some() {
                continue;
            }
            let over = || self.epoch.load(Ordering::Relaxed) != epoch || done.try_recv() == Err(TryRecvError::Disconnected);
            if capture::detect(settings, target, &mut Vec::new(), &skip, false, &over).is_ok() {
                // Der Puffer beginnt gleich neu. Ein Auto-Clip muss vorher fertig sein.
                let _ = self.reports.send(Report::Over(Instant::now()));
                if done.recv_timeout(moments::AFTER + Duration::from_secs(2)) == Err(RecvTimeoutError::Timeout) && !over() && self.taping_seconds().is_none() {
                    capture::log("Es geht wieder schnell");
                    return self.interrupt();
                }
            }
            pause = (pause * 2).min(Duration::from_secs(600));
        }
    }

    /// Kommen in einem Spiel länger zu wenige Bilder an, vergleicht das hier alle schnellen Varianten und nimmt die flüssigste.
    /// Welche das ist, hängt von Grafikkarte, Treiber und Spiel ab und lässt sich nur dort messen.
    fn watch_pace(&self, video: &capture::Video, settings: &Settings, target: &Target, epoch: u64, done: &Receiver<()>) {
        let mut poor = 0u32;
        while done.recv_timeout(Duration::from_secs(2)) == Err(RecvTimeoutError::Timeout) {
            let rate = self.rate.load(Ordering::Relaxed);
            let low = rate > 0 && rate * 4 < settings.fps * 3 && sources::in_front(target) && self.taping_seconds().is_none();
            poor = if low { (poor + 1).min(5) } else { poor.saturating_sub(1) };
            if poor < 5 {
                continue;
            }
            let last = self.compared.lock().unwrap().clone().filter(|(game, ..)| *game == key(target));
            if last.as_ref().is_some_and(|(_, next, _)| Instant::now() < *next) {
                continue;
            }
            poor = 0;
            let over = || self.epoch.load(Ordering::Relaxed) != epoch || done.try_recv() == Err(TryRecvError::Disconnected);
            let found = self.smoother(video, settings, target, &over);
            if over() {
                return;
            }
            // Vielleicht lud das Spiel nur. Läuft es selbst so langsam, hilft kein anderer Weg, also immer seltener.
            let pause = last.map_or(Duration::from_secs(120), |(.., pause)| (pause * 2).min(Duration::from_secs(1800)));
            *self.compared.lock().unwrap() = Some((key(target), Instant::now() + pause, pause));
            let Some((next, label)) = found else { continue };
            loop {
                while self.taping_seconds().is_some() {
                    if done.recv_timeout(Duration::from_secs(1)) != Err(RecvTimeoutError::Timeout) {
                        return;
                    }
                }
                // Der Puffer beginnt gleich neu. Ein Auto-Clip muss vorher fertig sein.
                let _ = self.reports.send(Report::Over(Instant::now()));
                if done.recv_timeout(moments::AFTER + Duration::from_secs(2)) != Err(RecvTimeoutError::Timeout) {
                    return;
                }
                let _one_at_a_time = self.switching.lock().unwrap();
                if over() {
                    return;
                }
                if self.taping_seconds().is_none() {
                    capture::log(&format!("Nimmt ab jetzt die flüssigste Variante: {label}"));
                    *self.smoothest.lock().unwrap() = Some((key(target), label));
                    if next.grab == target.grab {
                        self.interrupt();
                    } else {
                        self.next_way(target, WINDOW);
                    }
                    return;
                }
            }
        }
    }

    /// Sucht eine deutlich flüssigere Variante. Alle Messwerte stehen im Protokoll.
    fn smoother(&self, video: &capture::Video, settings: &Settings, target: &Target, over: &dyn Fn() -> bool) -> Option<(Target, String)> {
        let source = self.pace(target, video, settings, false, over);
        capture::log(&format!("Vergleich: nur die Quelle von {} schafft {:.0}, die Aufnahme daneben {:.0} von {}", video.label, source.own, source.beside, settings.fps));
        let place = *self.place.lock().unwrap();
        let screen = sources::screen_behind(&Target { rect: place, ..target.clone() });
        let missed = self.missed.lock().unwrap().clone();
        // Vom Bildschirm käme auch mit, was vor dem Spiel liegt. Er ist erst dran, wenn es aus dem Fenster nicht flüssiger geht.
        [Some(target.clone()), screen].into_iter().flatten().find_map(|from| {
            let mut others = capture::fast(settings, &from, video.encoder);
            others.retain(|other| other.label != video.label && !missed.contains(&(from.pid, other.way)));
            self.compare(video, target, &others, &from, settings, over).map(|label| (from, label))
        })
    }

    /// Misst alle reihum und mehrmals. Was ein Spiel der Grafikkarte übrig lässt, schwankt von Sekunde zu Sekunde aufs Doppelte,
    /// deshalb zählt nur, wie sich jede Variante gegen die Aufnahme schlägt, die gerade daneben läuft.
    fn compare(&self, video: &capture::Video, target: &Target, others: &[capture::Video], from: &Target, settings: &Settings, over: &dyn Fn() -> bool) -> Option<String> {
        if others.is_empty() {
            return None;
        }
        let mut now = Vec::new();
        let mut paces = vec![Vec::<Pace>::new(); others.len()];
        for _ in 0..3 {
            now.push(self.pace(target, video, settings, true, over));
            for (other, paces) in others.iter().zip(&mut paces) {
                // Geht eine Variante gar nicht, braucht es keinen zweiten Versuch.
                if paces.last().is_none_or(|pace| pace.own > 0.0) {
                    paces.push(self.pace(from, other, settings, true, over));
                }
            }
            if over() || now.iter().any(|pace| pace.own == 0.0) {
                return None;
            }
        }
        for (video, paces) in std::iter::once((video, &now)).chain(others.iter().zip(&paces)) {
            let list: Vec<String> = paces.iter().map(|pace| format!("{:.0} neben {:.0}", pace.own, pace.beside)).collect();
            capture::log(&format!("Vergleich: {} schafft {} von {}", video.label, list.join(", "), settings.fps));
        }
        let leads = others.iter().zip(&paces).filter_map(|(other, paces)| Some((lead(&now, paces)?, other.label.clone())));
        leads.max_by(|(a, _), (b, _)| a.total_cmp(b)).map(|(_, label)| label)
    }

    fn pace(&self, target: &Target, video: &capture::Video, settings: &Settings, encode: bool, over: &dyn Fn() -> bool) -> Pace {
        let (_, height) = capture::output_size(target.rect, settings.resolution);
        capture::pace(video, settings, height, encode, &|| self.pictures.load(Ordering::Relaxed), over)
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
        self.cut_off.store(false, Ordering::Relaxed);
        let mut running = false;
        // Seit wann etwas vor dem Spiel liegt. So lange steht das Bild, und der Ton einer Aufnahme läuft weiter.
        let mut dropped: Option<Instant> = None;
        let (mut frames, mut since) = (0, Instant::now());
        let (mut last, mut longest) = (None::<Instant>, Duration::ZERO);
        let (mut recent, mut tick) = (0, Instant::now());
        capture::read_packets(out, |packet| {
            if self.epoch.load(Ordering::Relaxed) != epoch {
                return false;
            }
            if starts_picture(packet) {
                picture();
                match last.replace(Instant::now()) {
                    Some(last) => longest = longest.max(last.elapsed()),
                    #[cfg(windows)]
                    None if !video.slow() => {
                        let high = self.child.lock().unwrap().as_ref().is_some_and(capture::prefer);
                        capture::log(&format!("Vorrang auf der Grafikkarte: {}", if high { "ja" } else { "nein" }));
                    }
                    None => {}
                }
                frames += 1;
                self.pictures.fetch_add(1, Ordering::Relaxed);
                recent += 1;
            }
            if tick.elapsed() > Duration::from_secs(2) {
                self.rate.store((recent as f64 / tick.elapsed().as_secs_f64()).round() as u32, Ordering::Relaxed);
                (recent, tick) = (0, Instant::now());
            }
            if since.elapsed() > Duration::from_secs(60) {
                let copies = if video.slow() { ", viele davon Kopien" } else { "" };
                capture::log(&format!("{:.0} von {} Bildern pro Sekunde{copies}, längste Lücke {} ms", frames as f64 / since.elapsed().as_secs_f64(), settings.fps, longest.as_millis()));
                (frames, since, longest) = (0, Instant::now(), Duration::ZERO);
            }
            let covered = self.covered.load(Ordering::Relaxed);
            if (self.cut_off.swap(false, Ordering::Relaxed) || covered) && dropped.is_none() {
                dropped = Some(Instant::now());
                self.set(Status::Waiting);
                // Dauert es länger, beginnt der Puffer neu. Ein Auto-Clip muss vorher fertig sein.
                let _ = self.reports.send(Report::Over(Instant::now()));
            } else if !covered && starts_keyframe(packet) && let Some(since) = dropped.take() {
                if since.elapsed() > GAP {
                    self.ring.lock().unwrap().begin();
                }
                running = false;
            }
            if dropped.is_some() && is_video(packet) {
                return true;
            }
            let (keyframe, header) = {
                let mut ring = self.ring.lock().unwrap();
                let keyframe = dropped.is_none_or(|since| since.elapsed() < GAP) && ring.push(packet);
                (keyframe, if keyframe { ring.header() } else { Vec::new() })
            };
            if keyframe && !running {
                running = true;
                *self.filled.lock().unwrap() = self.game();
                self.set(Status::Recording { encoder: video.encoder, width, height, slow: video.slow() });
            }
            self.write_tape(packet, starts_picture(packet) || dropped.is_some(), keyframe, &header);
            true
        })
    }

    /// `whole` heißt, dass vor diesem Paket kein angefangenes Bild steht.
    fn write_tape(&self, packet: &[u8; PACKET], whole: bool, keyframe: bool, header: &[u8]) {
        let mut slot = self.tape.lock().unwrap();
        let Some(tape) = slot.as_mut() else { return };
        let result = match &mut tape.file {
            Some(file) => {
                let mut result = Ok(());
                if whole {
                    while result.is_ok() && tape.pending.front().is_some_and(|(at, _)| at.elapsed() > NOTICED) {
                        result = tape.pending.pop_front().map_or(Ok(()), |(_, picture)| file.write_all(&picture));
                    }
                    tape.pending.push_back((Instant::now(), Vec::new()));
                }
                if let Some((_, picture)) = tape.pending.back_mut() {
                    picture.extend_from_slice(packet);
                }
                result
            }
            None if keyframe => {
                // Vor dem Anlegen: Wacht die Festplatte dafür erst auf, lägen sonst alle Marker zu früh.
                tape.started = Instant::now();
                tape.marks.fill(0.0);
                File::create(&tape.path).and_then(|file| {
                    let file = tape.file.insert(BufWriter::new(file));
                    tape.pending = VecDeque::from([(Instant::now(), packet.to_vec())]);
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

/// Liegt länger etwas vor dem Spiel, beginnt der Puffer danach neu. Sonst bestünde ein Clip vor allem aus einem Standbild.
/// Bis es danach weitergeht, dauert es selbst bis zu zwei Sekunden.
const GAP: Duration = Duration::from_secs(7);

/// So lange dauert es höchstens, bis auffällt, dass etwas vor dem Spiel liegt.
const NOTICED: Duration = Duration::from_secs(1);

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

    fn game(grab: Grab, pid: u32, name: &str) -> Target {
        Target { grab, rect: Rect { x: 0, y: 0, w: 1920, h: 1080 }, pid: Some(pid), game: Some(name.into()) }
    }

    fn tape(recorder: &Recorder, picture: Picture) {
        let (path, file, pending, marks) = (PathBuf::new(), None, VecDeque::new(), Vec::new());
        *recorder.tape.lock().unwrap() = Some(Tape { path, file, pending, started: Instant::now(), game: recorder.game(), marks, picture });
    }

    #[test]
    fn a_recording_ends_with_its_game() {
        let recorder = Recorder::new(Settings::default(), std::sync::mpsc::channel().0, |_| {});
        let screen = || Grab::Screen { handle: 1, primary: true };
        assert!(recorder.retarget(Some(game(screen(), 7, "Spiel"))));
        tape(&recorder, Picture::Good);
        // Derselbe Bildschirm, aber das Spiel ist zu: Jetzt käme der Desktop.
        assert!(recorder.retarget(Some(Target { pid: None, game: None, ..game(screen(), 7, "") })));
        // Der Desktop selbst läuft weiter, wenn sich ein Spiel öffnet.
        assert!(!recorder.retarget(Some(game(Grab::Window { handle: 2 }, 8, "Spiel"))));
    }

    #[test]
    fn a_moved_window_keeps_recording_and_is_checked_where_it_is() {
        let recorder = Recorder::new(Settings::default(), std::sync::mpsc::channel().0, |_| {});
        let window = game(Grab::Window { handle: 2 }, 8, "Spiel");
        recorder.retarget(Some(window.clone()));
        let moved = Rect { x: 1920, ..window.rect };
        assert!(!recorder.retarget(Some(Target { rect: moved, ..window })));
        assert_eq!(*recorder.place.lock().unwrap(), moved);
    }

    /// Steht auf dem Bildschirm danach alles still, kommt kein Bild mehr, das noch etwas wegwerfen könnte.
    #[test]
    fn what_covered_the_game_is_gone_without_another_picture() {
        let recorder = Recorder::new(Settings::default(), std::sync::mpsc::channel().0, |_| {});
        recorder.set(Status::Recording { encoder: Encoder::Cpu, width: 1, height: 1, slow: false });
        tape(&recorder, Picture::Good);
        let pending = || recorder.tape.lock().unwrap().as_ref().unwrap().pending.len();
        recorder.tape.lock().unwrap().as_mut().unwrap().pending.push_back((Instant::now(), vec![1]));
        recorder.cover(false);
        assert!(recorder.live().is_ok() && pending() == 1);
        recorder.cover(true);
        assert!(recorder.live().is_err() && pending() == 0);
        assert!(matches!(*recorder.status.lock().unwrap(), Status::Waiting));
        // Ab jetzt wirft die Aufnahme selbst weg, was kommt.
        assert!(recorder.cut_off.load(Ordering::Relaxed));
    }

    #[test]
    fn a_recording_holds_back_its_last_second() {
        let recorder = Recorder::new(Settings::default(), std::sync::mpsc::channel().0, |_| {});
        tape(&recorder, Picture::Good);
        let path = std::env::temp_dir().join(format!("clipper-rest-{}", std::process::id()));
        recorder.tape.lock().unwrap().as_mut().unwrap().path = path.clone();
        for (tag, keyframe) in [(1, true), (2, false), (3, false)] {
            recorder.write_tape(&[tag; PACKET], true, keyframe, b"Kopf");
        }
        // Noch steht nur der Kopf fest, denn vielleicht liegt schon etwas vor dem Spiel.
        assert_eq!(recorder.tape.lock().unwrap().as_ref().unwrap().pending.len(), 3);
        recorder.stop_tape();
        let (written, expected) = (std::fs::read(&path).unwrap(), [b"Kopf".as_slice(), &[1; PACKET], &[2; PACKET]].concat());
        std::fs::remove_file(path).unwrap();
        assert_eq!(written, expected); // das dritte Bild war noch unterwegs
    }

    #[test]
    fn saves_nothing_of_another_game() {
        let recorder = Recorder::new(Settings::default(), std::sync::mpsc::channel().0, |_| {});
        let something = |_: &Ring| Some(Vec::new());
        recorder.retarget(Some(game(Grab::Window { handle: 2 }, 8, "Spiel")));
        // Im Puffer ist noch der Desktop.
        assert!(recorder.cut(something).is_err());
        *recorder.filled.lock().unwrap() = Some("Spiel".into());
        assert_eq!(recorder.cut(something).unwrap().1.as_deref(), Some("Spiel"));
        // Ist das Spiel zu, lässt sich das Letzte daraus noch speichern.
        recorder.retarget(None);
        assert_eq!(recorder.cut(something).unwrap().1.as_deref(), Some("Spiel"));
    }

    #[test]
    fn a_lost_picture_ends_the_recording_and_blocks_saving() {
        let (sent, tapes) = channel();
        let recorder = Recorder::new(Settings { overlay: false, ..Settings::default() }, std::sync::mpsc::channel().0, move |tape| sent.send(tape.picture).unwrap());
        // Für diesen Weg gibt es keinen Ersatz mehr.
        let target = game(Grab::Screen { handle: 1, primary: false }, 8, "Spiel");
        recorder.retarget(Some(target.clone()));
        *recorder.way.lock().unwrap() = capture::SLOW;
        recorder.missed.lock().unwrap().push((target.pid, "gfx"));
        *recorder.filled.lock().unwrap() = Some("Spiel".into());
        let path = std::env::temp_dir().join(format!("clipper-leer-{}", std::process::id()));
        for (before, after) in [(Picture::Unchecked, Picture::Wrong), (Picture::Good, Picture::Stuck)] {
            tape(&recorder, before);
            recorder.tape.lock().unwrap().as_mut().unwrap().file = Some(BufWriter::new(File::create(&path).unwrap()));
            assert!(!recorder.lost(&target, recorder.epoch.load(Ordering::Relaxed)));
            assert_eq!(tapes.try_recv(), Ok(after));
        }
        std::fs::remove_file(path).unwrap();
        assert!(recorder.cut(|_| Some(Vec::new())).is_err());
        assert_eq!(recorder.blocked.lock().unwrap().as_ref().unwrap().game, "Spiel");
    }

    /// F8 und F9 kurz nacheinander: Das erste bemerkt den Hänger und schaltet um. Der Ausschnitt des zweiten zeigt ihn auch noch.
    #[test]
    fn a_clip_from_before_the_switch_is_still_stuck() {
        let recorder = Recorder::new(Settings { overlay: false, ..Settings::default() }, std::sync::mpsc::channel().0, |_| {});
        let target = game(Grab::Screen { handle: 1, primary: true }, 8, "Spiel");
        recorder.retarget(Some(target.clone()));
        *recorder.way.lock().unwrap() = "gfx";
        let before = Instant::now();
        assert!(!recorder.stuck(before));
        recorder.lost(&target, recorder.epoch.load(Ordering::Relaxed));
        assert!(recorder.stuck(before));
        assert!(!recorder.stuck(Instant::now()));
    }

    /// F8 und die Wache bemerken denselben Hänger. Umgeschaltet wird einmal, sonst fiele ein Weg aus, der vielleicht geht.
    #[test]
    fn one_hang_switches_only_once() {
        let recorder = Recorder::new(Settings { overlay: false, ..Settings::default() }, std::sync::mpsc::channel().0, |_| {});
        let target = game(Grab::Screen { handle: 1, primary: true }, 8, "Spiel");
        recorder.retarget(Some(target.clone()));
        *recorder.way.lock().unwrap() = "gfx";
        let epoch = recorder.epoch.load(Ordering::Relaxed);
        assert!(recorder.lost(&target, epoch) && recorder.lost(&target, epoch));
        assert_eq!(*recorder.missed.lock().unwrap(), [(Some(8), "gfx")]);
        // Ein anderes Spiel fängt wieder beim besten Weg an, dieses hier nicht.
        recorder.retarget(Some(game(Grab::Screen { handle: 1, primary: true }, 9, "Anderes")));
        assert_eq!(recorder.missed.lock().unwrap().len(), 1);
    }

    /// Die Zahlen der ersten beiden Fälle stammen von einem PC, auf dem Marvel Rivals die Grafikkarte auslastete.
    #[test]
    fn only_a_steady_lead_counts() {
        let paces = |list: &[(f64, f64)]| list.iter().map(|&(own, beside)| Pace { own, beside }).collect::<Vec<_>>();
        // Derselbe Weg schaffte erst 27, dann 53, weil das Spiel gerade leichter war. Der andere ist nicht besser.
        let now = paces(&[(27.0, 24.0), (53.0, 39.0), (26.0, 21.0)]);
        assert_eq!(lead(&now, &paces(&[(31.0, 24.0), (54.0, 45.0), (30.0, 23.0)])), None);
        // In der Summe weit vorn, aber nur wegen einer einzigen Runde
        assert_eq!(lead(&now, &paces(&[(60.0, 20.0), (40.0, 39.0), (20.0, 21.0)])), None);
        // Mal mehr, mal weniger Bilder, aber immer deutlich mehr als daneben
        assert!(lead(&now, &paces(&[(44.0, 22.0), (59.0, 30.0), (40.0, 19.0)])).is_some_and(|lead| lead > 1.5));
        // Eine Variante, die nicht geht, und eine laufende, die sich nicht noch einmal öffnen lässt
        assert_eq!(lead(&now, &paces(&[(0.0, 24.0)])), None);
        assert_eq!(lead(&paces(&[(0.0, 24.0); 3]), &paces(&[(44.0, 22.0); 3])), None);
    }

    /// Nahm clipper den Bildschirm nur, weil er flüssiger war, geht es nach einem Hänger wieder aus dem Fenster.
    #[test]
    fn a_hang_on_the_smoothest_way_frees_the_window_again() {
        for (chosen, left) in [(8, vec![(Some(8), "gfx")]), (9, vec![(Some(8), WINDOW), (Some(8), "gfx")])] {
            let recorder = Recorder::new(Settings { overlay: false, ..Settings::default() }, std::sync::mpsc::channel().0, |_| {});
            let target = game(Grab::Screen { handle: 1, primary: true }, 8, "Spiel");
            recorder.retarget(Some(target.clone()));
            *recorder.way.lock().unwrap() = "gfx";
            recorder.missed.lock().unwrap().push((Some(8), WINDOW));
            *recorder.smoothest.lock().unwrap() = Some(((Some(chosen), Some("Spiel".into())), "gfx/Nvenc/gpu".into()));
            recorder.lost(&target, recorder.epoch.load(Ordering::Relaxed));
            assert_eq!(*recorder.missed.lock().unwrap(), left);
        }
    }

    #[test]
    fn marks_count_from_the_first_picture() {
        let recorder = Recorder::new(Settings::default(), std::sync::mpsc::channel().0, |_| {});
        assert_eq!(recorder.mark(Instant::now()), None);
        let path = std::env::temp_dir().join(format!("clipper-marker-{}", std::process::id()));
        let (file, pending, marks, picture) = (None, VecDeque::new(), Vec::new(), Picture::Good);
        *recorder.tape.lock().unwrap() = Some(Tape { path: path.clone(), file, pending, started: Instant::now(), game: recorder.game(), marks, picture });
        let later = |seconds| Instant::now() + Duration::from_secs(seconds);
        assert_eq!(recorder.mark(later(9)), Some(1)); // Die Datei beginnt erst mit dem nächsten ganzen Bild
        recorder.write_tape(&[0; PACKET], true, true, b"");
        assert_eq!(recorder.mark(later(3)), Some(2));
        let marks = recorder.stop_tape().unwrap().marks;
        assert!(marks[0] == 0.0 && (marks[1] - 3.0).abs() < 0.5, "{marks:?}");
        std::fs::remove_file(path).unwrap();
    }
}
