use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Source {
    /// Laufendes Spiel, sonst der Hauptbildschirm.
    Auto,
    /// Nur aufnehmen, solange ein Spiel läuft.
    Game,
    Monitor { index: usize },
    Window { exe: String, title: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Encoder {
    Auto,
    Nvenc,
    Amf,
    Qsv,
    Cpu,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Quality {
    Low,
    Medium,
    High,
}

/// Welcher Ton in den Clip kommt. Der Puffer enthält immer alle Spuren.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Sound {
    #[default]
    All,
    Game,
    /// Spiel und Mikrofon, ohne Discord.
    Voice,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shortcut {
    pub keys: String,
    pub seconds: u64,
    #[serde(default)]
    pub sound: Sound,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Audio {
    /// Gerätename, leer = Standardgerät.
    pub output: String,
    pub mic: String,
    pub mic_on: bool,
    /// Nur den Ton des Spiels aufnehmen statt allem, was der PC ausgibt.
    pub game_only: bool,
    pub separate: bool,
    pub game_volume: f32,
    pub mic_volume: f32,
    pub discord_volume: f32,
    /// Leer = Mikrofon ist immer offen.
    pub push_to_talk: String,
    pub noise_suppression: bool,
}

impl Default for Audio {
    fn default() -> Self {
        Audio {
            output: String::new(),
            mic: String::new(),
            mic_on: false,
            game_only: true,
            separate: true,
            game_volume: 1.0,
            mic_volume: 1.0,
            discord_volume: 1.0,
            push_to_talk: String::new(),
            noise_suppression: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub source: Source,
    /// Höhe in Pixeln, 0 = nativ.
    pub resolution: u32,
    pub fps: u32,
    pub quality: Quality,
    pub encoder: Encoder,
    pub shortcuts: Vec<Shortcut>,
    /// Pufferlänge in Sekunden, 0 = so lang wie die längste Taste.
    pub buffer: u64,
    /// Leer = keine Taste.
    pub record_key: String,
    pub screenshot_key: String,
    /// Programme, die der Nutzer selbst als Spiel eingetragen hat (Dateiname der .exe).
    pub games: Vec<String>,
    pub audio: Audio,
    pub sound: bool,
    pub overlay: bool,
    pub dir: PathBuf,
    /// 0 = kein Limit.
    pub limit_gb: u32,
    pub autostart: bool,
    pub auto_update: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            source: Source::Auto,
            resolution: 0,
            fps: 60,
            quality: Quality::Medium,
            encoder: Encoder::Auto,
            shortcuts: vec![
                Shortcut { keys: "F8".into(), seconds: 30, sound: Sound::All },
                Shortcut { keys: "F9".into(), seconds: 60, sound: Sound::All },
            ],
            buffer: 0,
            record_key: "Alt+F9".into(),
            screenshot_key: "Alt+F8".into(),
            games: Vec::new(),
            audio: Audio::default(),
            sound: true,
            overlay: true,
            dir: std::env::home_dir().unwrap_or_default().join("Videos").join("Clips"),
            limit_gb: 0,
            autostart: false,
            auto_update: true,
        }
    }
}

impl Settings {
    /// Werte kommen aus einer Datei oder der Oberfläche und landen in ffmpeg-Argumenten.
    pub fn checked(mut self) -> Self {
        if self.shortcuts.is_empty() {
            self.shortcuts = Settings::default().shortcuts;
        }
        for shortcut in &mut self.shortcuts {
            shortcut.seconds = shortcut.seconds.clamp(5, 600);
        }
        if self.buffer != 0 {
            self.buffer = self.buffer.clamp(5, 600);
        }
        if self.resolution != 0 {
            self.resolution = self.resolution.clamp(240, 4320);
        }
        self.fps = self.fps.clamp(10, 240);
        let audio = &mut self.audio;
        for volume in [&mut audio.game_volume, &mut audio.mic_volume, &mut audio.discord_volume] {
            *volume = if volume.is_finite() { volume.clamp(0.0, 2.0) } else { 1.0 };
        }
        self
    }

    /// So viel hält der Puffer. Ist er kürzer als eine Taste, wird deren Clip entsprechend kürzer.
    pub fn buffer_seconds(&self) -> u64 {
        if self.buffer != 0 {
            return self.buffer;
        }
        self.shortcuts.iter().map(|s| s.seconds).max().unwrap_or(30)
    }

    /// Alle vergebenen Tasten, ohne leere.
    pub fn hotkeys(&self) -> Vec<&str> {
        let clips = self.shortcuts.iter().map(|s| &s.keys);
        clips.chain([&self.record_key, &self.screenshot_key]).map(String::as_str).filter(|k| !k.is_empty()).collect()
    }

    /// Videobitrate in kbit/s für die Bildhöhe, die wirklich aufgenommen wird.
    pub fn kbit(&self, height: u32) -> u32 {
        let [low, medium, high] = match height {
            0..=800 => [5_000, 9_000, 15_000],
            801..=1200 => [10_000, 18_000, 32_000],
            1201..=1600 => [16_000, 28_000, 50_000],
            _ => [30_000, 50_000, 90_000],
        };
        let at_60 = match self.quality {
            Quality::Low => low,
            Quality::Medium => medium,
            Quality::High => high,
        };
        // Doppelt so viele Bilder brauchen nicht doppelt so viele Bits, weil sie sich ähnlicher sind.
        (at_60 as f64 * (self.fps as f64 / 60.0).powf(0.6)) as u32
    }

    pub fn load(file: &Path) -> Self {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        serde_json::from_str::<Settings>(&text).unwrap_or_default().checked()
    }

    pub fn save(&self, file: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        write_atomic(file, &text).map_err(|e| format!("Einstellungen nicht gespeichert: {e}"))
    }
}

/// Ein Absturz mitten im Schreiben darf die alte Datei nicht zerstören.
pub fn write_atomic(file: &Path, text: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(file.parent().unwrap())?;
    let part = file.with_extension("part");
    std::fs::write(&part, text)?;
    std::fs::rename(part, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_partial_broken_and_extreme_files() {
        let file = std::env::temp_dir().join(format!("clipper-settings-{}.json", std::process::id()));
        std::fs::write(&file, r#"{"shortcuts": [{"keys":"F7","seconds":99999}], "fps": 1, "audio": {"mic_volume": 50}}"#)
            .unwrap();
        let s = Settings::load(&file);
        assert_eq!((s.buffer_seconds(), s.fps, s.audio.mic_volume, s.audio.separate), (600, 10, 2.0, true));
        assert_eq!(s.hotkeys(), ["F7", "Alt+F9", "Alt+F8"]);
        assert_eq!(Settings { buffer: 30, ..s.clone() }.checked().buffer_seconds(), 30);
        assert_eq!(Settings { buffer: 9999, ..s.clone() }.checked().buffer_seconds(), 600);
        s.save(&file).unwrap();
        assert_eq!(Settings::load(&file), s);
        std::fs::write(&file, "kaputt").unwrap();
        assert_eq!(Settings::load(&file), Settings::default());
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn bitrate_grows_with_size_rate_and_quality() {
        let mut s = Settings::default();
        assert_eq!(s.kbit(1080), 18_000);
        assert!(s.kbit(720) < s.kbit(1080) && s.kbit(1080) < s.kbit(2160));
        s.fps = 120;
        assert!((18_001..36_000).contains(&s.kbit(1080)));
    }
}
