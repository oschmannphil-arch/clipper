mod capture;
#[cfg(windows)]
mod loopback;
mod ring;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

const HELP: &str = "\
clipper – speichert auf Tastendruck die letzten Sekunden deines Bildschirms

  --seconds N    Länge der Clips in Sekunden, 5 bis 600 (Standard: 30)
  --fps N        Bilder pro Sekunde, 10 bis 240 (Standard: 60)
  --hotkey K     z. B. F8, alt+F10, ctrl+shift+KeyS (Standard: alt+F10)
  --out ORDNER   Zielordner (Standard: Videos/Clips)";

struct Config {
    seconds: u64,
    fps: u32,
    hotkey: String,
    out: PathBuf,
}

fn parse_args(mut args: impl Iterator<Item = String>) -> Result<Config, String> {
    let home = std::env::home_dir().unwrap_or_default();
    let mut config = Config {
        seconds: 30,
        fps: 60,
        hotkey: "alt+F10".into(),
        out: home.join("Videos").join("Clips"),
    };
    while let Some(flag) = args.next() {
        if flag == "--help" || flag == "-h" {
            return Err(HELP.into());
        }
        let value = args.next().ok_or(format!("Wert fehlt nach {flag}\n\n{HELP}"))?;
        let number = |min: u64, max: u64| {
            let n = value.parse().ok().filter(|n| (min..=max).contains(n));
            n.ok_or(format!("{flag} muss zwischen {min} und {max} liegen"))
        };
        match flag.as_str() {
            "--seconds" => config.seconds = number(5, 600)?,
            "--fps" => config.fps = number(10, 240)? as u32,
            "--hotkey" => config.hotkey = value,
            "--out" => config.out = value.into(),
            _ => return Err(format!("Unbekannte Option {flag}\n\n{HELP}")),
        }
    }
    Ok(config)
}

fn save(ts: &[u8], dir: &Path) -> Result<PathBuf, String> {
    let path = dir.join(chrono::Local::now().format("clip_%Y-%m-%d_%H-%M-%S.mp4").to_string());
    let mut child = Command::new("ffmpeg")
        .args(["-loglevel", "error", "-y", "-f", "mpegts", "-i", "pipe:0"])
        .args(["-c", "copy", "-movflags", "+faststart"])
        .arg(&path)
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let written = child.stdin.take().unwrap().write_all(ts);
    let status = child.wait().map_err(|e| e.to_string())?;
    written.map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!("ffmpeg: {status}"));
    }
    Ok(path)
}

/// Windows stellt Hotkeys nur über die Nachrichtenschleife des Threads zu.
#[cfg(windows)]
fn pump_messages() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{DispatchMessageW, PM_REMOVE, PeekMessageW};
    unsafe {
        let mut msg = std::mem::zeroed();
        while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            DispatchMessageW(&msg);
        }
    }
}
#[cfg(not(windows))]
fn pump_messages() {}

fn run() -> Result<(), String> {
    let config = parse_args(std::env::args().skip(1))?;
    std::fs::create_dir_all(&config.out).map_err(|e| format!("{}: {e}", config.out.display()))?;

    let hotkey: HotKey = config.hotkey.parse().map_err(|e| format!("Hotkey {}: {e}", config.hotkey))?;
    let manager = GlobalHotKeyManager::new().map_err(|e| e.to_string())?;
    manager.register(hotkey).map_err(|e| format!("Hotkey {} ist nicht verfügbar: {e}", config.hotkey))?;

    println!("Suche passenden Encoder ...");
    let video = capture::detect(config.fps)?;
    let ring = Arc::new(Mutex::new(ring::Ring::new(Duration::from_secs(config.seconds))));

    let recorder_ring = ring.clone();
    std::thread::spawn(move || {
        loop {
            let result = capture::record(&video, config.fps, &recorder_ring);
            // Neue Aufnahme = neue Zeitstempel, alte Daten passen nicht mehr dazu.
            recorder_ring.lock().unwrap().clear();
            eprintln!("Aufnahme unterbrochen ({result:?}), starte neu ...");
            std::thread::sleep(Duration::from_secs(2));
        }
    });

    println!("Aufnahme läuft. {} speichert die letzten {} s nach {}", config.hotkey, config.seconds, config.out.display());
    println!("Beenden mit Strg+C.");
    loop {
        pump_messages();
        let Ok(event) = GlobalHotKeyEvent::receiver().recv_timeout(Duration::from_millis(20)) else { continue };
        if event.state != HotKeyState::Pressed {
            continue;
        }
        let snapshot = ring.lock().unwrap().snapshot();
        match snapshot.ok_or("noch nichts aufgenommen".into()).and_then(|ts| save(&ts, &config.out)) {
            Ok(path) => println!("\x07Gespeichert: {}", path.display()), // \x07 = Signalton
            Err(e) => eprintln!("Clip nicht gespeichert: {e}"),
        }
    }
}

fn main() {
    if let Err(message) = run() {
        eprintln!("{message}");
        // Bei Doppelklick schließt sich das Fenster sonst, bevor man den Fehler lesen kann.
        #[cfg(windows)]
        let _ = std::io::stdin().read_line(&mut String::new());
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args() {
        let parse = |s: &str| parse_args(s.split_whitespace().map(String::from));
        let c = parse("--seconds 60 --hotkey F8").unwrap();
        assert_eq!((c.seconds, c.fps, c.hotkey.as_str()), (60, 60, "F8"));
        assert!(parse("--seconds 0").is_err());
        assert!(parse("--seconds").is_err());
        assert!(parse("--foo 1").is_err());
    }
}
