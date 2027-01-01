//! Sucht auf GitHub nach einer neueren Version und startet deren Installer.
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::capture::command;
use crate::text::{say, t};

#[derive(Deserialize)]
struct Release {
    body: Option<String>,
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Clone, Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    /// `sha256:…`, von GitHub berechnet.
    digest: Option<String>,
}

#[derive(Clone, Serialize)]
pub struct Update {
    pub version: String,
    /// Die Stichpunkte aus der Beschreibung des Releases.
    notes: Vec<String>,
    notes_en: Vec<String>,
    #[serde(skip)]
    url: String,
    #[serde(skip)]
    sha256: String,
}

fn numbers(version: &str) -> Vec<u32> {
    version.trim_start_matches('v').split('.').map(|n| n.parse().unwrap_or(0)).collect()
}

fn newer(release: Release, current: &str) -> Option<Update> {
    if numbers(&release.tag_name) <= numbers(current) {
        return None;
    }
    let asset = release.assets.into_iter().find(|a| a.name.ends_with("-setup.exe"))?;
    let repository = format!("{}/releases/download/", env!("CARGO_PKG_REPOSITORY"));
    let sha256 = asset.digest?.strip_prefix("sha256:")?.to_lowercase();
    let body = release.body.unwrap_or_default();
    // tests/notes.mjs schreibt Deutsch mit `-` und Englisch mit `*`.
    let notes = |mark| body.lines().filter_map(|l| l.strip_prefix(mark)).map(|l| l.trim().to_string()).collect();
    asset.browser_download_url.starts_with(&repository).then(|| Update {
        notes: notes("- "),
        notes_en: notes("* "),
        version: release.tag_name.trim_start_matches('v').to_string(),
        url: asset.browser_download_url,
        sha256,
    })
}

pub fn check() -> Result<Option<Update>, String> {
    let repository = env!("CARGO_PKG_REPOSITORY").trim_start_matches("https://github.com/");
    let output = command("curl")
        .args(["-sSL", "--max-time", "20", "-w", "\n%{http_code}", "-A", "clipper"])
        .arg(format!("https://api.github.com/repos/{repository}/releases/latest"))
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    let text = String::from_utf8_lossy(&output.stdout);
    let (body, code) = text.rsplit_once('\n').unwrap_or_default();
    match code {
        "200" => {
            let release = serde_json::from_str(body).map_err(|e| e.to_string())?;
            Ok(newer(release, env!("CARGO_PKG_VERSION")))
        }
        "404" => Err(t("Keine Version gefunden. Solange das GitHub-Repo privat ist, kann clipper dort nicht nachsehen.", "No version found. clipper can't check while the GitHub repository is private.").into()),
        _ => Err(t("GitHub ist gerade nicht erreichbar.", "GitHub can't be reached right now.").into()),
    }
}

/// Windows-Benachrichtigung. Ein Klick darauf ruft `open` auf.
#[cfg(windows)]
pub fn notify(version: &str, open: impl Fn() + Send + 'static) {
    // Dieselbe Kennung trägt der Startmenü-Eintrag, sonst zeigt Windows nichts an.
    let result = tauri_winrt_notification::Toast::new("dev.clipper.desktop")
        .title(&say!("clipper {version} ist da", "clipper {version} is available"))
        .text1(t("Klick hier, um das Update zu installieren.", "Click here to install the update."))
        .on_activated(move |_| {
            open();
            Ok(())
        })
        .show();
    if let Err(e) = result {
        crate::capture::log(&format!("Benachrichtigung: {e}"));
    }
}

#[cfg(not(windows))]
pub fn notify(version: &str, _open: impl Fn() + Send + 'static) {
    crate::capture::log(&say!("Benachrichtigung: clipper {version} ist da", "Notification: clipper {version} is available"));
}

/// Lädt den Installer und prüft ihn gegen die Prüfsumme von GitHub.
pub fn download(update: &Update) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("clipper-update");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let status = command("curl")
        .current_dir(&dir)
        .args(["-sSL", "--fail", "--proto", "=https", "--max-time", "1800", "-o", "clipper-setup.exe", &update.url])
        .status()
        .map_err(|e| format!("curl: {e}"))?;
    let file = dir.join("clipper-setup.exe");
    let bytes = std::fs::read(&file).unwrap_or_default();
    let sha256: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    if !status.success() || sha256 != update.sha256 {
        let _ = std::fs::remove_file(&file);
        return Err(t("Das Update kam nicht vollständig an. Versuch es später noch einmal.", "The update didn't arrive completely. Try again later.").into());
    }
    Ok(file)
}

/// Installiert ohne Rückfragen und startet clipper danach neu. Danach muss sich das Programm beenden.
pub fn install(file: &Path) -> Result<(), String> {
    command(&file.to_string_lossy()).args(["/P", "/R"]).spawn().map(drop).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, url: &str) -> Release {
        let digest = Some("sha256:AB".into());
        let asset = Asset { name: "clipper_1.0.0_x64-setup.exe".into(), browser_download_url: url.into(), digest };
        Release { body: Some("- Eins\r\n- Zwei\r\n\r\n* One\r\n\r\nLade die Datei.".into()), tag_name: tag.into(), assets: vec![asset] }
    }

    #[test]
    fn changelog_starts_with_this_version() {
        let first = include_str!("../ui/changelog.js").split("version: \"").nth(1).unwrap();
        assert!(first.starts_with(concat!(env!("CARGO_PKG_VERSION"), "\"")), "ui/changelog.js ergänzen");
    }

    #[test]
    fn only_newer_versions_from_our_repository() {
        let ours = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/download/v1.10.0/clipper-setup.exe");
        let update = newer(release("v1.10.0", ours), "1.9.3").unwrap();
        assert_eq!((update.version.as_str(), update.sha256.as_str()), ("1.10.0", "ab"));
        assert_eq!(update.notes, ["Eins", "Zwei"]);
        assert_eq!(update.notes_en, ["One"]);
        assert!(newer(release("v1.9.3", ours), "1.9.3").is_none());
        assert!(newer(release("v1.8.0", ours), "1.9.3").is_none());
        assert!(newer(release("v2.0.0", "https://example.com/clipper-setup.exe"), "1.9.3").is_none());
    }
}
