use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::capture::{self, DetectError};
use crate::ring::Ring;
use crate::settings::Settings;

#[derive(Clone, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Status {
    Starting,
    Recording { encoder: String },
    Paused,
    NoFfmpeg,
    Failed { message: String },
}

pub struct Recorder {
    pub settings: Mutex<Settings>,
    pub status: Mutex<Status>,
    pub paused: AtomicBool,
    /// Bricht die laufende Aufnahme ab, damit neue Einstellungen gelten.
    pub restart: AtomicBool,
    pub ring: Mutex<Ring>,
}

impl Recorder {
    pub fn new(settings: Settings) -> Self {
        Recorder {
            ring: Mutex::new(Ring::new(Duration::from_secs(settings.seconds))),
            settings: Mutex::new(settings),
            status: Mutex::new(Status::Starting),
            paused: AtomicBool::new(false),
            restart: AtomicBool::new(false),
        }
    }

    fn set(&self, status: Status) {
        *self.status.lock().unwrap() = status;
    }

    fn interrupted(&self) -> bool {
        self.paused.load(Ordering::Relaxed) || self.restart.load(Ordering::Relaxed)
    }

    fn wait(&self, limit: Duration) {
        let start = Instant::now();
        while start.elapsed() < limit && !self.interrupted() {
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Läuft in einem eigenen Thread, solange das Programm lebt.
    pub fn run(&self) {
        loop {
            while self.paused.load(Ordering::Relaxed) {
                self.set(Status::Paused);
                std::thread::sleep(Duration::from_millis(100));
            }
            self.restart.store(false, Ordering::Relaxed);
            self.set(Status::Starting);
            let settings = self.settings.lock().unwrap().clone();
            match capture::detect(settings.fps) {
                Ok(video) => self.record(&video, &settings),
                Err(DetectError::NoFfmpeg) => {
                    self.set(Status::NoFfmpeg);
                    self.wait(Duration::from_secs(3));
                }
                Err(DetectError::NothingWorks) => {
                    self.set(Status::Failed { message: "Der Bildschirm lässt sich gerade nicht aufnehmen.".into() });
                    self.wait(Duration::from_secs(5));
                }
            }
        }
    }

    /// Wiederholt die Aufnahme, etwa nach Sperrbildschirm oder Gerätewechsel, bis jemand eingreift.
    fn record(&self, video: &capture::Video, settings: &Settings) {
        while !self.interrupted() {
            self.set(Status::Recording { encoder: video.name().into() });
            let result = capture::record(video, settings, &self.ring, || self.interrupted());
            // Neue Aufnahme = neue Zeitstempel, alte Daten passen nicht mehr dazu.
            self.ring.lock().unwrap().clear();
            if let Err(e) = result {
                capture::log(&format!("Aufnahme unterbrochen: {e}"));
                self.set(Status::Failed { message: "Die Aufnahme wurde unterbrochen und startet neu.".into() });
                self.wait(Duration::from_secs(2));
            }
        }
    }
}
