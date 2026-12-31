use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::UNIX_EPOCH;

use serde::Serialize;

use crate::capture::ffmpeg;

#[derive(Serialize)]
pub struct Clip {
    name: String,
    path: PathBuf,
    bytes: u64,
    /// Millisekunden seit 1970, wie `Date` in JavaScript sie erwartet.
    created: u64,
}

pub fn list(dir: &Path) -> Vec<Clip> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut clips: Vec<Clip> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let meta = entry.metadata().ok().filter(|m| m.is_file())?;
            path.extension().filter(|e| e.eq_ignore_ascii_case("mp4"))?;
            let created = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64;
            Some(Clip { name: entry.file_name().into_string().ok()?, path, bytes: meta.len(), created })
        })
        .collect();
    clips.sort_by_key(|c| std::cmp::Reverse(c.created));
    clips
}

/// Löst einen Namen aus der Oberfläche auf, ohne aus dem Clip-Ordner auszubrechen.
pub fn resolve(dir: &Path, name: &str) -> Result<PathBuf, String> {
    list(dir).into_iter().find(|c| c.name == name).map(|c| c.path).ok_or("Diesen Clip gibt es nicht mehr.".into())
}

pub fn save(ts: &[u8], dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join(chrono::Local::now().format("clip_%Y-%m-%d_%H-%M-%S.mp4").to_string());
    // Erst fertig schreiben, dann umbenennen: So taucht nie ein halber Clip in der Liste auf.
    let part = path.with_extension("part");
    let result = remux(ts, &part)
        .and_then(|()| std::fs::rename(&part, &path).map_err(|e| e.to_string()));
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result.map(|()| path)
}

fn remux(ts: &[u8], out: &Path) -> Result<(), String> {
    let mut child = ffmpeg("-y -f mpegts -i pipe:0 -c copy -movflags +faststart -f mp4")
        .arg(out)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let written = child.stdin.take().unwrap().write_all(ts);
    let status = child.wait().map_err(|e| e.to_string())?;
    if !status.success() {
        return Err("ffmpeg konnte die Datei nicht schreiben. Ist der Datenträger voll?".into());
    }
    written.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_only_clips_and_stays_in_folder() {
        let dir = std::env::temp_dir().join(format!("clipper-clips-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("ordner.mp4")).unwrap();
        for name in ["a.mp4", "b.part", "notiz.txt"] {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        let names: Vec<String> = list(&dir).into_iter().map(|c| c.name).collect();
        assert_eq!(names, ["a.mp4"]);
        assert!(resolve(&dir, "a.mp4").is_ok());
        assert!(resolve(&dir, "../a.mp4").is_err());
        assert!(resolve(&dir, "notiz.txt").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
