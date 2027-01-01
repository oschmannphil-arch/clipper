//! Clip in die Zwischenablage legen oder als Link hochladen.
use std::path::Path;

use crate::capture::command;
use crate::text::{say, t};

pub fn copy_file(path: &Path) -> Result<(), String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    clipboard.set().file_list(&[path]).map_err(|e| say!("Nicht kopiert: {e}", "Not copied: {e}"))
}

pub fn copy_text(text: &str) -> Result<(), String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    clipboard.set_text(text).map_err(|e| say!("Nicht kopiert: {e}", "Not copied: {e}"))
}

/// Zieht die Dateien wie aus dem Explorer, bis die Maustaste losgelassen wird. Muss im Hauptthread laufen.
#[cfg(windows)]
pub fn drag(paths: &[std::path::PathBuf]) -> windows::core::Result<()> {
    use windows::Win32::System::Com::IDataObject;
    use windows::Win32::System::Ole::DROPEFFECT_COPY;
    use windows::Win32::UI::Shell::{BHID_DataObject, ILCreateFromPathW, ILFree, SHCreateShellItemArrayFromIDLists, SHDoDragDrop};
    use windows::core::HSTRING;

    unsafe {
        let items: Vec<_> = paths.iter().map(|path| ILCreateFromPathW(&HSTRING::from(path.as_path())).cast_const()).collect();
        // SHCreateDataObject ginge auch, liefert für volle Pfade aber keine Dateiliste.
        let data = SHCreateShellItemArrayFromIDLists(&items).and_then(|list| list.BindToHandler::<_, IDataObject>(None, &BHID_DataObject));
        items.into_iter().for_each(|item| ILFree(Some(item)));
        // Nur kopieren: Nach dem Verschieben wäre der Clip aus der Bibliothek weg.
        SHDoDragDrop(None, &data?, None, DROPEFFECT_COPY).map(drop)
    }
}

const UPLOAD: &str = "https://litterbox.catbox.moe/resources/internals/api.php";
const MAX_BYTES: u64 = 1_000_000_000;

/// Lädt den Clip zu Litterbox hoch. Der Link ist öffentlich und verfällt nach `hours`.
pub fn upload(path: &Path, hours: u32) -> Result<String, String> {
    if ![1, 12, 24, 72].contains(&hours) {
        return Err(t("Diese Dauer gibt es nicht.", "This duration isn't available.").into());
    }
    if path.metadata().map_err(|e| e.to_string())?.len() > MAX_BYTES {
        return Err(t("Der Clip ist größer als 1 GB. Exportiere ihn zuerst kleiner.", "The clip is larger than 1 GB. Export a smaller copy first.").into());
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
                Some(0 | 22) => t("Der Dienst Litterbox nimmt den Clip gerade nicht an. Mehr steht im Protokoll.", "Litterbox isn't accepting the clip right now. See the log for details."),
                _ => t("Hochladen hat nicht geklappt. Bist du online?", "The upload didn't work. Are you online?"),
            }
            .into())
        }
    });
    let _ = std::fs::remove_dir_all(&dir);
    result
}
