//! Clip in die Zwischenablage legen oder als Link hochladen.
use std::path::Path;

use crate::capture::command;

pub fn copy_file(path: &Path) -> Result<(), String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    clipboard.set().file_list(&[path]).map_err(|e| format!("Nicht kopiert: {e}"))
}

pub fn copy_text(text: &str) -> Result<(), String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    clipboard.set_text(text).map_err(|e| format!("Nicht kopiert: {e}"))
}

const UPLOAD: &str = "https://litterbox.catbox.moe/resources/internals/api.php";
const MAX_BYTES: u64 = 1_000_000_000;

/// Lädt den Clip zu Litterbox hoch. Der Link ist öffentlich und verfällt nach `hours`.
pub fn upload(path: &Path, hours: u32) -> Result<String, String> {
    if ![1, 12, 24, 72].contains(&hours) {
        return Err("Diese Dauer gibt es nicht.".into());
    }
    if path.metadata().map_err(|e| e.to_string())?.len() > MAX_BYTES {
        return Err("Der Clip ist größer als 1 GB. Exportiere ihn zuerst kleiner.".into());
    }
    // Eigener Ordner mit schlichtem Dateinamen: curl verschluckt sich unter Windows an manchen Zeichen,
    // und der Name des Clips geht den Dienst nichts an.
    let dir = std::env::temp_dir().join(format!("clipper-upload-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("mp4");
    let name = format!("clip.{extension}");
    let result = std::fs::copy(path, dir.join(&name)).map_err(|e| e.to_string()).and_then(|_| {
        let output = command("curl")
            .current_dir(&dir)
            .args(["-sS", "--fail-with-body", "--max-time", "1800", "-F", "reqtype=fileupload"])
            .args(["-F", &format!("time={hours}h"), "-F", &format!("fileToUpload=@{name}"), UPLOAD])
            .output()
            .map_err(|e| format!("curl: {e}"))?;
        let answer = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if output.status.success() && answer.starts_with("https://") {
            Ok(answer)
        } else {
            crate::capture::log(&format!("Upload: {answer} {}", String::from_utf8_lossy(&output.stderr)));
            // 22: Der Dienst hat geantwortet, aber abgelehnt.
            Err(match output.status.code() {
                Some(0 | 22) => "Der Dienst Litterbox nimmt den Clip gerade nicht an. Mehr steht im Protokoll.",
                _ => "Hochladen hat nicht geklappt. Bist du online?",
            }
            .into())
        }
    });
    let _ = std::fs::remove_dir_all(&dir);
    result
}
