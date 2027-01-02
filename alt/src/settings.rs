use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::text::say;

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Language {
    #[default]
    En,
    De,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Theme {
    #[default]
    Dusk,
    Light,
    Black,
}

/// Der Ordner von KovaaK's in Steam und der Schalter für ganze Szenarien.
pub const KOVAAKS: &str = "FPSAimTrainer";
pub const KOVAAKS_RUN: &str = "kovaak.run";

/// Abweichende Werte für ein einzelnes Spiel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub resolution: u32,
    pub fps: u32,
    pub quality: Quality,
    /// Länge für die erste Clip-Taste.
    pub seconds: u64,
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
    /// Mit dem großen Filter: hält auch beim Sprechen Tastatur und Maus draußen, braucht aber mehr RAM und CPU.
    pub strong_suppression: bool,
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
            strong_suppression: false,
        }
    }
}

/// Clips, die ohne Tastendruck entstehen.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Auto {
    /// Eingeschaltete Auslöser, zum Beispiel `cs.3` für drei Kills in einer Runde.
    pub on: BTreeSet<String>,
    /// Nach so vielen Tagen löscht clipper Auto-Clips wieder, 0 = nie.
    pub days: u32,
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
    /// Verkleinert den letzten Clip für Discord und kopiert ihn.
    pub share_key: String,
    /// Markiert eine Stelle in der laufenden Aufnahme.
    pub mark_key: String,
    /// Schaltet den Puffer aus und wieder ein.
    pub pause_key: String,
    /// Schlüssel ist der Name des Spiels, wie er auch in der Bibliothek steht.
    pub profiles: BTreeMap<String, Profile>,
    /// Programme, die der Nutzer selbst als Spiel eingetragen hat (Dateiname der .exe).
    pub games: Vec<String>,
    pub audio: Audio,
    pub auto: Auto,
    pub sound: bool,
    pub sound_volume: f32,
    pub overlay: bool,
    pub dir: PathBuf,
    /// Muster für die Namen neuer Clips, siehe `clips::title`.
    pub clip_name: String,
    /// 0 = kein Limit.
    pub limit_gb: u32,
    pub autostart: bool,
    /// Startet ein Spiel, geht das Fenster zu.
    pub close_in_game: bool,
    pub auto_update: bool,
    /// Der Vorschlag für passende Werte wurde schon beantwortet.
    pub tuned: bool,
    pub language: Language,
    pub theme: Theme,
    /// Eigene Farbe als `#rrggbb`, leer = Gold.
    pub accent: String,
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
            share_key: "Alt+F7".into(),
            mark_key: "Alt+F6".into(),
            pause_key: String::new(),
            profiles: BTreeMap::new(),
            games: Vec::new(),
            audio: Audio::default(),
            auto: Auto::default(),
            sound: true,
            sound_volume: 1.0,
            overlay: true,
            dir: std::env::home_dir().unwrap_or_default().join("Videos").join("Clips"),
            clip_name: "{game} {date} {time}".into(),
            limit_gb: 0,
            autostart: false,
            close_in_game: true,
            auto_update: true,
            tuned: false,
            language: Language::En,
            theme: Theme::Dusk,
            accent: String::new(),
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
        let picture = |resolution: &mut u32, fps: &mut u32| {
            if *resolution != 0 {
                *resolution = (*resolution).clamp(240, 4320);
            }
            *fps = (*fps).clamp(10, 240);
        };
        picture(&mut self.resolution, &mut self.fps);
        for profile in self.profiles.values_mut() {
            picture(&mut profile.resolution, &mut profile.fps);
            profile.seconds = profile.seconds.clamp(5, 600);
        }
        if self.clip_name.trim().is_empty() {
            self.clip_name = Settings::default().clip_name;
        }
        // Landet in den Farben der Oberfläche.
        if self.accent.strip_prefix('#').is_none_or(|hex| hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit())) {
            self.accent.clear();
        }
        let audio = &mut self.audio;
        for volume in [&mut audio.game_volume, &mut audio.mic_volume, &mut audio.discord_volume, &mut self.sound_volume] {
            *volume = if volume.is_finite() { volume.clamp(0.0, 2.0) } else { 1.0 };
        }
        self
    }

    /// Die Einstellungen, die gelten, während `game` läuft.
    pub fn for_game(&self, game: Option<&str>) -> Settings {
        let mut settings = self.clone();
        if let Some(profile) = game.and_then(|g| self.profiles.get(g).or_else(|| self.profiles.get(&crate::clips::safe_name(g)))) {
            settings.resolution = profile.resolution;
            settings.fps = profile.fps;
            settings.quality = profile.quality;
            settings.shortcuts[0].seconds = profile.seconds;
            if settings.buffer != 0 {
                settings.buffer = settings.buffer.max(profile.seconds);
            }
        }
        // Die meisten Szenarien dauern 60 Sekunden, dazu etwas Luft davor und danach.
        if game == Some(KOVAAKS) && self.auto.on.contains(KOVAAKS_RUN) {
            settings.buffer = settings.buffer_seconds().max(75);
        }
        settings
    }

    /// Ändert sich davon etwas, muss die Aufnahme neu starten.
    pub fn picture(&self) -> impl PartialEq + use<> {
        (self.resolution, self.fps, self.quality, self.encoder, self.audio.separate, self.audio.game_only)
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
        let others = [&self.record_key, &self.screenshot_key, &self.share_key, &self.mark_key, &self.pause_key];
        clips.chain(others).map(String::as_str).filter(|k| !k.is_empty()).collect()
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
        let mut settings = serde_json::from_str::<Settings>(&text).unwrap_or_default().checked();
        // Diese Tasten kamen erst später dazu und dürfen keine schon vergebene stören.
        let twice = |s: &Settings, key: &str| s.hotkeys().iter().filter(|k| k.eq_ignore_ascii_case(key)).count() > 1;
        if twice(&settings, &settings.mark_key) {
            settings.mark_key.clear();
        }
        if twice(&settings, &settings.share_key) {
            settings.share_key.clear();
        }
        settings
    }

    pub fn save(&self, file: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        write_atomic(file, &text).map_err(|e| say!("Einstellungen nicht gespeichert: {e}", "Settings not saved: {e}"))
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
        std::fs::write(&file, r#"{"shortcuts": [{"keys":"F7","seconds":99999}], "fps": 1, "audio": {"mic_volume": 50}, "sound_volume": -1}"#)
            .unwrap();
        let s = Settings::load(&file);
        assert_eq!((s.buffer_seconds(), s.fps, s.audio.mic_volume, s.audio.separate), (600, 10, 2.0, true));
        assert_eq!((s.sound_volume, Settings::default().sound_volume), (0.0, 1.0));
        assert_eq!((s.clip_name.as_str(), s.theme, s.accent.as_str()), ("{game} {date} {time}", Theme::Dusk, ""));
        let checked = |accent: &str| Settings { accent: accent.into(), clip_name: " ".into(), ..Settings::default() }.checked();
        assert_eq!((checked("#12aBff").accent.as_str(), checked("#12aBff").clip_name), ("#12aBff", Settings::default().clip_name));
        for broken in ["red", "12abff", "#12abf", "#12abfg", "#ä2abf", "#123456;"] {
            assert_eq!(checked(broken).accent, "", "{broken}");
        }
        assert_eq!(s.hotkeys(), ["F7", "Alt+F9", "Alt+F8", "Alt+F7", "Alt+F6"]);
        assert_eq!(Settings { buffer: 30, ..s.clone() }.checked().buffer_seconds(), 30);
        assert_eq!(Settings { buffer: 9999, ..s.clone() }.checked().buffer_seconds(), 600);
        s.save(&file).unwrap();
        assert_eq!(Settings::load(&file), s);
        std::fs::write(&file, r#"{"shortcuts": [{"keys":"Alt+F7","seconds":30}]}"#).unwrap();
        assert_eq!(Settings::load(&file).hotkeys(), ["Alt+F7", "Alt+F9", "Alt+F8", "Alt+F6"]);
        std::fs::write(&file, r#"{"share_key": "Alt+F6"}"#).unwrap();
        assert_eq!(Settings::load(&file).hotkeys(), ["F8", "F9", "Alt+F9", "Alt+F8", "Alt+F6"]);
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

    #[test]
    fn game_profile_overrides_only_its_game() {
        let mut s = Settings { buffer: 30, ..Settings::default() };
        s.profiles.insert("Minecraft".into(), Profile { resolution: 720, fps: 30, quality: Quality::Low, seconds: 9999 });
        let s = s.checked();
        let game = s.for_game(Some("Minecraft"));
        assert_eq!((game.resolution, game.fps, game.shortcuts[0].seconds, game.buffer_seconds()), (720, 30, 600, 600));
        assert_eq!(game.shortcuts[1], s.shortcuts[1]);
        assert!(game.picture() != s.picture());
        // Die Auswahl kennt den Namen des Clip-Ordners.
        assert_eq!(s.for_game(Some("Minecraft.")), game);
        assert_eq!(s.for_game(Some("VALORANT")), s);
        assert_eq!(s.for_game(None), s);
    }
}
