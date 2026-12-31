use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub seconds: u64,
    pub fps: u32,
    pub mbit: u32,
    pub hotkey: String,
    pub dir: PathBuf,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            seconds: 30,
            fps: 60,
            mbit: 20,
            hotkey: "Alt+F10".into(),
            dir: std::env::home_dir().unwrap_or_default().join("Videos").join("Clips"),
        }
    }
}

impl Settings {
    /// Werte kommen aus einer Datei oder der Oberfläche und landen in ffmpeg-Argumenten.
    pub fn checked(mut self) -> Self {
        self.seconds = self.seconds.clamp(5, 300);
        self.fps = self.fps.clamp(10, 240);
        self.mbit = self.mbit.clamp(1, 100);
        self
    }

    pub fn load(file: &Path) -> Self {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        serde_json::from_str::<Settings>(&text).unwrap_or_default().checked()
    }

    pub fn save(&self, file: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(file.parent().unwrap())
            .and_then(|()| std::fs::write(file, text))
            .map_err(|e| format!("Einstellungen nicht gespeichert: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_partial_broken_and_extreme_files() {
        let file = std::env::temp_dir().join(format!("clipper-settings-{}.json", std::process::id()));
        std::fs::write(&file, r#"{"seconds": 99999, "hotkey": "F8"}"#).unwrap();
        let s = Settings::load(&file);
        assert_eq!((s.seconds, s.fps, s.hotkey.as_str()), (300, 60, "F8"));
        s.save(&file).unwrap();
        assert_eq!(Settings::load(&file), s);
        std::fs::write(&file, "kaputt").unwrap();
        assert_eq!(Settings::load(&file), Settings::default());
        std::fs::remove_file(&file).unwrap();
    }
}
