//! Die Bibliothek: ein Ordner pro Spiel, dazu eine kleine Datei für Favoriten und Tags.
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

use crate::capture::{ffmpeg, log};
use crate::ring::Chunk;
use crate::settings::{Sound, write_atomic};
use crate::text::{english, say, t};

const DESKTOP: &str = "Desktop";
/// Steht im Namen von selbst benannten Clips, daran erkennt sie auch die Oberfläche.
const DATE: &str = "%Y-%m-%d %H-%M-%S";
/// Rohdateien laufender Aufnahmen. Ordner mit Punkt am Anfang zeigt die Bibliothek nicht.
pub const TAPES: &str = ".aufnahme";

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    #[default]
    Clip,
    Recording,
    Screenshot,
    Edit,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Meta {
    kind: Kind,
    favorite: bool,
    tags: Vec<String>,
    /// Von clipper selbst angelegt. Nur solche Dateien darf das Speicherlimit löschen.
    own: bool,
    /// Ohne Tastendruck entstanden.
    auto: bool,
    /// Während der Aufnahme markierte Stellen in Sekunden.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    marks: Vec<f64>,
}

type Index = BTreeMap<String, Meta>;

/// Schützt die Indexdatei vor gleichzeitigem Ändern.
static INDEX: Mutex<()> = Mutex::new(());

fn index_file(dir: &Path) -> PathBuf {
    dir.join(".clipper.json")
}

/// Ein Fehler beim Lesen darf nicht wie eine leere Bibliothek aussehen, sonst wären beim nächsten Speichern
/// alle Favoriten und Tags weg.
fn read_index(dir: &Path) -> std::io::Result<Index> {
    match std::fs::read_to_string(index_file(dir)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Index::default()),
        text => Ok(serde_json::from_str(&text?).unwrap_or_default()),
    }
}

fn change_index<T>(dir: &Path, change: impl FnOnce(&mut Index) -> T) -> Result<T, String> {
    let _lock = INDEX.lock().unwrap();
    let mut index = read_index(dir).map_err(|e| say!("Bibliothek nicht lesbar: {e}", "Library not readable: {e}"))?;
    let out = change(&mut index);
    let text = serde_json::to_string_pretty(&index).map_err(|e| e.to_string())?;
    write_atomic(&index_file(dir), &text).map_err(|e| say!("Bibliothek nicht gespeichert: {e}", "Library not saved: {e}"))?;
    Ok(out)
}

#[derive(Clone, Debug, Serialize)]
pub struct Clip {
    /// Pfad innerhalb des Clip-Ordners, immer mit `/`.
    pub id: String,
    pub path: PathBuf,
    pub title: String,
    game: String,
    pub kind: Kind,
    pub favorite: bool,
    tags: Vec<String>,
    auto: bool,
    marks: Vec<f64>,
    pub bytes: u64,
    /// Millisekunden seit 1970, wie `Date` in JavaScript sie erwartet.
    created: u64,
    #[serde(skip)]
    own: bool,
}

impl Clip {
    /// Von allein entstanden, und niemand hat etwas damit gemacht.
    fn untouched(&self) -> bool {
        self.auto && self.own && !self.favorite && self.tags.is_empty()
    }
}

pub fn list(dir: &Path) -> Vec<Clip> {
    let index = {
        let _lock = INDEX.lock().unwrap();
        read_index(dir).unwrap_or_default()
    };
    let mut clips = Vec::new();
    collect(dir, None, &index, &mut clips);
    clips.sort_by_key(|c| std::cmp::Reverse(c.created));
    clips
}

fn collect(dir: &Path, game: Option<&str>, index: &Index, clips: &mut Vec<Clip>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let Ok(name) = entry.file_name().into_string() else { continue };
        let Ok(meta) = entry.metadata() else { continue };
        if name.starts_with('.') {
            continue;
        }
        if meta.is_dir() {
            if game.is_none() {
                collect(&path, Some(&name), index, clips);
            }
            continue;
        }
        let Some((title, extension)) = name.rsplit_once('.') else { continue };
        let default = match extension.to_lowercase().as_str() {
            "mp4" => Kind::Clip,
            "png" => Kind::Screenshot,
            _ => continue,
        };
        let created = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
        let id = game.map_or(name.clone(), |g| format!("{g}/{name}"));
        let known = index.get(&id).cloned().unwrap_or(Meta { kind: default, ..Meta::default() });
        clips.push(Clip {
            title: title.to_string(),
            game: game.unwrap_or(DESKTOP).to_string(),
            kind: known.kind,
            favorite: known.favorite,
            tags: known.tags,
            auto: known.auto,
            marks: known.marks,
            own: known.own,
            bytes: meta.len(),
            created: created.map_or(0, |t| t.as_millis() as u64),
            id,
            path,
        });
    }
}

/// Spiele, von denen es Clips gibt.
pub fn games(dir: &Path) -> Vec<String> {
    let games: std::collections::BTreeSet<String> = list(dir).into_iter().map(|c| c.game).filter(|g| g != DESKTOP).collect();
    games.into_iter().collect()
}

fn gone() -> String {
    t("Diesen Clip gibt es nicht mehr.", "This clip no longer exists.").into()
}

/// Löst eine Kennung aus der Oberfläche auf, ohne aus dem Clip-Ordner auszubrechen.
pub fn find(dir: &Path, id: &str) -> Result<Clip, String> {
    list(dir).into_iter().find(|c| c.id == id).ok_or_else(gone)
}

/// Macht aus beliebigem Text einen Dateinamen, den Windows annimmt.
pub fn safe_name(name: &str) -> String {
    let clean: String =
        name.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { ' ' } else { c }).collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let clean: String = clean.chars().take(100).collect();
    let clean = clean.trim_matches([' ', '.']);
    let stem = clean.split('.').next().unwrap_or("").to_uppercase();
    let device = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit()));
    if device { format!("{clean}_") } else { clean.to_string() }
}

/// Name für einen neuen Clip nach dem Muster aus den Einstellungen.
pub fn title(pattern: &str, game: Option<&str>) -> String {
    let now = chrono::Local::now();
    let dated = pattern.replace("{date}", &now.format("%Y-%m-%d").to_string()).replace("{time}", &now.format("%H-%M-%S").to_string());
    safe_name(&dated.replace("{game}", game.unwrap_or(DESKTOP)))
}

/// Freier Dateiname, hängt bei Bedarf eine Nummer an.
fn free_path(folder: &Path, title: &str, extension: &str) -> PathBuf {
    let first = folder.join(format!("{title}.{extension}"));
    if !first.exists() {
        return first;
    }
    (2..).map(|n| folder.join(format!("{title} ({n}).{extension}"))).find(|p| !p.exists()).unwrap()
}

fn id_of(dir: &Path, path: &Path) -> String {
    let parts = path.strip_prefix(dir).unwrap_or(path).components();
    parts.map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// Lässt `write` eine Datei erzeugen und nimmt sie erst dann in die Bibliothek auf, wenn sie fertig ist.
pub fn add(
    dir: &Path,
    game: Option<&str>,
    title: Option<&str>,
    kind: Kind,
    write: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<String, String> {
    add_as(dir, game, title, Meta { kind, own: true, ..Meta::default() }, write)
}

/// Wie `add`, für Clips ohne Tastendruck.
pub fn add_auto(dir: &Path, game: Option<&str>, title: &str, write: impl FnOnce(&Path) -> Result<(), String>) -> Result<String, String> {
    let title = format!("{title} {}", chrono::Local::now().format(DATE));
    add_as(dir, game, Some(&title), Meta { own: true, auto: true, ..Meta::default() }, write)
}

fn add_as(
    dir: &Path,
    game: Option<&str>,
    title: Option<&str>,
    meta: Meta,
    write: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<String, String> {
    let game = Some(safe_name(game.unwrap_or(DESKTOP))).filter(|g| !g.is_empty()).unwrap_or(DESKTOP.into());
    let folder = dir.join(&game);
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let extension = if meta.kind == Kind::Screenshot { "png" } else { "mp4" };
    let dated = || format!("{game} {}", chrono::Local::now().format(DATE));
    let title = title.map(safe_name).filter(|t| !t.is_empty()).unwrap_or_else(dated);

    static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let number = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let part = folder.join(format!(".{}-{number}.part", std::process::id()));
    let done = write(&part).and_then(|()| {
        change_index(dir, |index| {
            let path = free_path(&folder, &title, extension);
            std::fs::rename(&part, &path).map_err(|e| e.to_string())?;
            let id = id_of(dir, &path);
            index.insert(id.clone(), meta);
            Ok(id)
        })?
    });
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done
}

#[derive(Debug, Serialize)]
pub struct Still {
    path: PathBuf,
    seconds: f64,
}

/// Kleines Standbild und Länge für die Übersicht. Entsteht, wenn der Clip dort zum ersten Mal zu sehen ist.
pub fn still(dir: &Path, stills: &Path, id: &str) -> Result<Still, String> {
    // Übersteht auch das Umbenennen.
    let key = |c: &Clip| format!("{}-{}_", c.created, c.bytes);
    let clip = find(dir, id)?;
    let mine = key(&clip);
    std::fs::create_dir_all(stills).map_err(|e| e.to_string())?;
    let files: Vec<PathBuf> = std::fs::read_dir(stills).into_iter().flatten().flatten().map(|e| e.path()).collect();
    let name = |path: &Path| path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    for path in &files {
        if let Some(seconds) = name(path).strip_prefix(&mine).and_then(|s| s.parse().ok()) {
            return Ok(Still { path: path.clone(), seconds });
        }
    }
    let keys: Vec<String> = list(dir).iter().map(key).collect();
    for path in files.iter().filter(|p| !keys.iter().any(|k| name(p).starts_with(k))) {
        let _ = std::fs::remove_file(path);
    }

    let part = stills.join(format!("{mine}.part"));
    let seconds = crate::edit::still(&clip.path, &part)?;
    let path = stills.join(format!("{mine}{seconds:.2}.jpg"));
    std::fs::rename(&part, &path).map_err(|e| e.to_string())?;
    Ok(Still { path, seconds })
}

pub fn rename(dir: &Path, id: &str, title: &str) -> Result<String, String> {
    let clip = find(dir, id)?;
    let title = safe_name(title);
    if title.is_empty() {
        return Err(t("Der Name darf nicht leer sein.", "The name can't be empty.").into());
    }
    if title == clip.title {
        return Ok(id.to_string());
    }
    change_index(dir, |index| {
        let extension = clip.path.extension().and_then(OsStr::to_str).unwrap_or("mp4");
        // Nur Groß- und Kleinschreibung geändert: Unter Windows ist das dieselbe Datei.
        let folder = clip.path.parent().unwrap();
        let path = if title.eq_ignore_ascii_case(&clip.title) {
            folder.join(format!("{title}.{extension}"))
        } else {
            free_path(folder, &title, extension)
        };
        std::fs::rename(&clip.path, &path).map_err(|e| say!("Nicht umbenannt: {e}", "Not renamed: {e}"))?;
        let new = id_of(dir, &path);
        if let Some(meta) = index.remove(id) {
            // Wer einem Auto-Clip einen Namen gibt, will ihn behalten.
            index.insert(new.clone(), Meta { auto: false, ..meta });
        }
        Ok(new)
    })?
}

#[derive(Deserialize)]
pub struct Description {
    id: String,
    favorite: bool,
    tags: Vec<String>,
}

/// Ändert alle auf einmal oder, wenn ein Clip fehlt, keinen.
pub fn describe(dir: &Path, changes: Vec<Description>) -> Result<(), String> {
    let kinds: BTreeMap<String, Kind> = list(dir).into_iter().map(|c| (c.id, c.kind)).collect();
    if changes.iter().any(|c| !kinds.contains_key(&c.id)) {
        return Err(gone());
    }
    change_index(dir, |index| {
        for Description { id, favorite, tags } in changes {
            let mut clean: Vec<String> = tags.iter().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect();
            clean.sort();
            clean.dedup();
            let kind = kinds[&id];
            let meta = index.entry(id).or_insert(Meta { kind, ..Meta::default() });
            meta.favorite = favorite;
            meta.tags = clean;
        }
    })
}

pub fn delete(dir: &Path, id: &str) -> Result<(), String> {
    let clip = find(dir, id)?;
    trash::delete(&clip.path).map_err(|e| say!("Clip nicht gelöscht: {e}", "Clip not deleted: {e}"))?;
    change_index(dir, |index| index.remove(id)).map(drop)
}

/// Löscht die ältesten eigenen Clips endgültig, bis das Limit passt, unberührte Auto-Clips zuerst. Der
/// Papierkorb würde keinen Platz schaffen. Favoriten und fremde Dateien bleiben und zählen nicht mit, der neueste Clip bleibt auch.
pub fn enforce_limit(dir: &Path, limit: u64) -> usize {
    let clips = list(dir);
    let counts = |c: &&Clip| c.own && !c.favorite;
    let mut total: u64 = clips.iter().filter(counts).map(|c| c.bytes).sum();
    let mut gone = Vec::new();
    let mut oldest: Vec<&Clip> = clips.iter().skip(1).rev().filter(counts).collect();
    oldest.sort_by_key(|c| !c.untouched());
    for clip in oldest {
        if total <= limit {
            break;
        }
        let result = std::fs::remove_file(&clip.path);
        log(&match &result {
            Ok(()) => format!("Speicherlimit: {} gelöscht", clip.id),
            Err(e) => format!("Speicherlimit: {} nicht gelöscht: {e}", clip.id),
        });
        if result.is_ok() {
            total -= clip.bytes;
            gone.push(clip.id.clone());
        }
    }
    forget(dir, gone)
}

/// Legt Auto-Clips in den Papierkorb, die älter als `days` sind und mit denen niemand etwas gemacht hat.
pub fn expire(dir: &Path, days: u32) -> usize {
    let now = std::time::SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |t| t.as_millis() as u64);
    let oldest = now.saturating_sub(days as u64 * 86_400_000);
    // Ohne lesbares Datum ist `created` null, das ist kein alter Clip.
    let old = list(dir).into_iter().filter(|c| c.untouched() && c.created > 0 && c.created < oldest);
    let gone = old.filter(|c| {
        let result = trash::delete(&c.path);
        log(&match &result {
            Ok(()) => format!("Alter Auto-Clip: {} im Papierkorb", c.id),
            Err(e) => format!("Alter Auto-Clip: {} nicht gelöscht: {e}", c.id),
        });
        result.is_ok()
    });
    forget(dir, gone.map(|c| c.id).collect())
}

fn forget(dir: &Path, gone: Vec<String>) -> usize {
    let count = gone.len();
    if count > 0 && let Err(e) = change_index(dir, |index| index.retain(|id, _| !gone.contains(id))) {
        log(&e);
    }
    count
}

fn track_names() -> [&'static str; 4] {
    if english() { ["Mix", "Game", "Microphone", "Discord"] } else { ["Mix", "Spiel", "Mikrofon", "Discord"] }
}

/// Verpackt einen TS-Strom als MP4, das Bild wird nie neu kodiert.
fn remux(input: &OsStr, sound: Sound, out: &Path) -> std::process::Command {
    // Liegt länger etwas vor dem Spiel, fehlt das Bild so lange. Ohne die Grenze hielte ffmpeg das ab zehn Sekunden für einen
    // Fehler in den Zeitstempeln, und der Ton läge danach daneben.
    let mut cmd = ffmpeg("-y -dts_delta_threshold 100000 -f mpegts -i");
    cmd.arg(input).args(["-c", "copy", "-movflags", "+faststart"]);
    cmd.args(match sound {
        Sound::All => "-map 0",
        Sound::Game => "-map 0:v -map 0:a:1",
        Sound::Voice => "-map 0:v -filter_complex [0:a:1][0:a:2]amix=normalize=0 -c:a aac -b:a 160k",
    }.split(' '));
    let names = track_names();
    let tracks = if sound == Sound::Game { &names[1..2] } else { &names };
    for (i, name) in tracks.iter().enumerate() {
        cmd.arg(format!("-metadata:s:a:{i}")).arg(format!("handler_name={name}"));
        cmd.arg(format!("-disposition:a:{i}")).arg(if i == 0 { "default" } else { "0" });
    }
    cmd.args(["-f", "mp4"]).arg(out).stdout(Stdio::null());
    cmd
}

fn write_failed() -> String {
    t("Die Datei ließ sich nicht schreiben. Ist der Datenträger voll?", "The file couldn't be written. Is the disk full?").into()
}

pub fn write_clip(ts: &[Chunk], sound: Sound, out: &Path) -> Result<(), String> {
    let mut child = remux(OsStr::new("pipe:0"), sound, out).stdin(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    let mut stdin = child.stdin.take().unwrap();
    let written = ts.iter().try_for_each(|chunk| stdin.write_all(chunk));
    drop(stdin);
    let status = child.wait().map_err(|e| e.to_string())?;
    (status.success() && written.is_ok()).then_some(()).ok_or_else(write_failed)
}

/// Wandelt eine fertige Aufnahme um. Die Rohdatei verschwindet erst, wenn das geklappt hat.
pub fn add_tape(dir: &Path, tape: &Path, game: Option<&str>, title: Option<&str>, marks: Vec<f64>) -> Result<String, String> {
    let meta = Meta { kind: Kind::Recording, own: true, marks, ..Meta::default() };
    let id = add_as(dir, game, title, meta, |out| {
        let status = remux(tape.as_os_str(), Sound::All, out).status().map_err(|e| e.to_string())?;
        status.success().then_some(()).ok_or_else(write_failed)
    })?;
    let _ = std::fs::remove_file(tape);
    Ok(id)
}

/// Rettet Aufnahmen, bei denen das Programm vor dem Umwandeln beendet wurde.
pub fn rescue_tapes(dir: &Path) {
    for entry in std::fs::read_dir(dir.join(TAPES)).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.to_string_lossy().ends_with(crate::recorder::TAPE_SUFFIX) {
            match add_tape(dir, &path, None, None, Vec::new()) {
                Ok(id) => log(&format!("Aufnahme gerettet: {id}")),
                Err(e) => log(&format!("Aufnahme {} nicht gerettet: {e}", path.display())),
            }
        }
    }
}

/// Speichert das letzte Bild des Puffers.
pub fn write_screenshot(ts: &[Chunk], out: &Path) -> Result<(), String> {
    // Vom Ende her suchen geht nur in einer Datei, nicht in einer Pipe.
    let temp = out.with_extension("ts");
    std::fs::File::create(&temp)
        .and_then(|mut file| ts.iter().try_for_each(|chunk| file.write_all(chunk)))
        .map_err(|e| e.to_string())?;
    let result = ["-0.3", "-5"].iter().any(|from| {
        let mut cmd = ffmpeg("-y -f mpegts -sseof");
        cmd.arg(from).arg("-i").arg(&temp);
        cmd.args(["-map", "0:v", "-vf", "reverse", "-frames:v", "1", "-c:v", "png", "-f", "image2", "-update", "1"]);
        cmd.arg(out).status().is_ok_and(|s| s.success()) && out.metadata().is_ok_and(|m| m.len() > 0)
    });
    let _ = std::fs::remove_file(&temp);
    result.then_some(()).ok_or_else(write_failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ring::{PACKET, is_video, starts_picture};
    use std::time::{Duration, SystemTime};

    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("clipper-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Temp(dir)
        }

        fn clip(&self, game: &str, title: &str, size: usize, age: u64) -> String {
            let id = add(&self.0, Some(game), Some(title), Kind::Clip, |p| {
                std::fs::write(p, vec![0; size]).map_err(|e| e.to_string())
            });
            let id = id.unwrap();
            let file = File::options().write(true).open(self.0.join(&id)).unwrap();
            file.set_modified(SystemTime::now() - Duration::from_secs(age)).unwrap();
            id
        }
    }

    /// Dreizehn Sekunden lang lag etwas vor dem Spiel: Das Bild fehlt so lange, der Ton lief weiter.
    #[test]
    fn sound_stays_in_sync_after_a_long_gap() {
        let args = "-loglevel error -f lavfi -i testsrc2=s=64x64:r=5:d=25 -f lavfi -i sine=d=25 -map 0 -map 1 -map 1 -map 1 -map 1 \
            -c:v libx264 -preset ultrafast -g 5 -bf 0 -c:a aac -f mpegts -";
        let stream = std::process::Command::new("ffmpeg").args(args.split_whitespace()).output().unwrap().stdout;
        let mut pictures = 0;
        let gap = |packet: &&[u8; PACKET]| {
            pictures += u32::from(starts_picture(packet));
            !(is_video(packet) && (31..=95).contains(&pictures))
        };
        let rest: Vec<u8> = stream.as_chunks::<PACKET>().0.iter().filter(gap).flatten().copied().collect();
        let out = std::env::temp_dir().join(format!("clipper-luecke-{}.mp4", std::process::id()));
        write_clip(&[rest.into()], Sound::All, &out).unwrap();
        let last = "-v error -select_streams v -show_entries packet=pts_time -of csv=p=0";
        let times = std::process::Command::new("ffprobe").args(last.split(' ')).arg(&out).output().unwrap().stdout;
        std::fs::remove_file(&out).unwrap();
        let end: f64 = String::from_utf8(times).unwrap().split_whitespace().last().unwrap().trim_end_matches(',').parse().unwrap();
        assert!((end - 24.8).abs() < 0.3, "{end}");
    }

    #[test]
    fn stills_are_made_once_and_cleaned_up() {
        let (dir, stills) = (Temp::new("standbild"), Temp::new("standbilder"));
        let id = add(&dir.0, Some("Spiel"), Some("a"), Kind::Clip, |out| {
            let made = ffmpeg("-y -f lavfi -i testsrc2=s=640x360:r=30 -t 2 -f mp4").arg(out).status().unwrap();
            made.success().then_some(()).ok_or_else(write_failed)
        });
        std::fs::write(stills.0.join("1-2_3.00.jpg"), "verwaist").unwrap();
        let first = still(&dir.0, &stills.0, &id.clone().unwrap()).unwrap();
        assert!((first.seconds - 2.0).abs() < 0.1 && std::fs::metadata(&first.path).unwrap().len() > 1000, "{first:?}");
        assert_eq!(std::fs::read_dir(&stills.0).unwrap().count(), 1);
        std::fs::write(&first.path, "unberührt").unwrap();
        let renamed = rename(&dir.0, &id.unwrap(), "b").unwrap();
        assert_eq!(std::fs::read_to_string(still(&dir.0, &stills.0, &renamed).unwrap().path).unwrap(), "unberührt");
        assert!(still(&dir.0, &stills.0, "Spiel/weg.mp4").is_err());
    }

    use std::fs::File;

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn mark(dir: &Path, id: &str, favorite: bool, tags: &[&str]) -> Result<(), String> {
        describe(dir, vec![Description { id: id.into(), favorite, tags: tags.iter().map(|t| t.to_string()).collect() }])
    }

    fn ids(dir: &Path) -> Vec<String> {
        list(dir).into_iter().map(|c| c.id).collect()
    }

    #[test]
    fn library_lifecycle() {
        let t = Temp::new("library");
        let dir = &t.0;
        std::fs::write(dir.join("notiz.txt"), "x").unwrap();
        std::fs::create_dir_all(dir.join(".aufnahme")).unwrap();
        std::fs::write(dir.join(".aufnahme/roh.mp4"), "x").unwrap();
        let a = t.clip("Doom: Eternal", "Sieg", 1, 10);
        assert_eq!(a, "Doom Eternal/Sieg.mp4");
        assert_eq!(t.clip("Doom: Eternal", "Sieg", 1, 5), "Doom Eternal/Sieg (2).mp4");

        mark(dir, &a, true, &[" gut ", "gut", ""]).unwrap();
        let b = rename(dir, &a, "../../Flucht?").unwrap();
        assert_eq!(b, "Doom Eternal/Flucht.mp4");
        let clip = find(dir, &b).unwrap();
        assert_eq!((clip.favorite, clip.tags, clip.game.as_str()), (true, vec!["gut".into()], "Doom Eternal"));
        assert!(rename(dir, &b, " . ").is_err());
        assert!(find(dir, &a).is_err());
        assert!(find(dir, "../notiz.txt").is_err());
        assert_eq!(rename(dir, &b, "Sieg (2)").unwrap(), "Doom Eternal/Sieg (2) (2).mp4");

        let failed = add(dir, None, None, Kind::Clip, |p| {
            std::fs::write(p, "halb").unwrap();
            Err("voll".into())
        });
        assert!(failed.is_err());
        assert_eq!(std::fs::read_dir(dir.join("Desktop")).unwrap().count(), 0);
    }

    #[test]
    fn only_untouched_auto_clips_expire() {
        let t = Temp::new("ablauf");
        let dir = &t.0;
        let auto = |title: &str, days: u64| {
            let id = add_auto(dir, Some("A"), title, |out| std::fs::write(out, "x").map_err(|e| e.to_string())).unwrap();
            let file = File::options().write(true).open(dir.join(&id)).unwrap();
            file.set_modified(SystemTime::now() - Duration::from_secs(days * 86_400 + 60)).unwrap();
            id
        };
        t.clip("A", "getastet", 100, 9 * 86_400);
        auto("alt", 7);
        auto("jung", 6);
        mark(dir, &auto("favorit", 8), true, &[]).unwrap();
        mark(dir, &auto("getaggt", 8), false, &["gut"]).unwrap();
        let named = rename(dir, &auto("benannt", 8), "Mein Ass").unwrap();
        assert!(list(dir).iter().all(|c| c.auto != (c.id == named || c.title == "getastet")));
        // Ohne lesbare Bibliothek ist nichts als Auto-Clip bekannt, und nichts darf sie überschreiben.
        let (index, aside) = (index_file(dir), dir.join("weg"));
        std::fs::rename(&index, &aside).unwrap();
        std::fs::create_dir(&index).unwrap();
        assert_eq!(expire(dir, 7), 0);
        assert!(mark(dir, &named, true, &[]).is_err());
        std::fs::remove_dir(&index).unwrap();
        std::fs::rename(&aside, &index).unwrap();

        // Das Speicherlimit nimmt zuerst unberührte Auto-Clips, auch wenn andere älter sind.
        let own = list(dir).iter().filter(|c| c.own && !c.favorite).map(|c| c.bytes).sum::<u64>();
        assert_eq!(enforce_limit(dir, own - 1), 1);
        assert!(!list(dir).iter().any(|c| c.title.starts_with("alt ")));
        auto("alt", 7);
        assert_eq!(expire(dir, 7), 1);
        assert!(list(dir).len() == 5 && !list(dir).iter().any(|c| c.title.starts_with("alt ")));
    }

    #[test]
    fn limit_spares_favorites_foreign_files_and_newest() {
        let t = Temp::new("limit");
        let dir = &t.0;
        let old_favorite = t.clip("A", "favorit", 100, 500);
        mark(dir, &old_favorite, true, &[]).unwrap();
        t.clip("A", "alt", 100, 400);
        std::fs::write(dir.join("A/urlaub.mp4"), vec![0; 100]).unwrap();
        let file = File::options().write(true).open(dir.join("A/urlaub.mp4")).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(450)).unwrap();
        t.clip("A", "mittel", 100, 300);
        t.clip("A", "neu", 100, 1);

        assert_eq!(enforce_limit(dir, 300), 0);
        assert_eq!(enforce_limit(dir, 200), 1);
        assert_eq!(ids(dir), ["A/neu.mp4", "A/mittel.mp4", "A/urlaub.mp4", "A/favorit.mp4"]);
        assert_eq!(enforce_limit(dir, 0), 1);
        assert_eq!(ids(dir), ["A/neu.mp4", "A/urlaub.mp4", "A/favorit.mp4"]);
    }

    #[test]
    fn describes_all_or_none() {
        let t = Temp::new("mehrere");
        let dir = &t.0;
        let (a, b) = (t.clip("A", "eins", 1, 2), t.clip("B", "zwei", 1, 1));
        let both = |second: &str| [&a, second].map(|id| Description { id: id.into(), favorite: true, tags: vec!["gut".into()] }).into();
        assert!(describe(dir, both("B/weg.mp4")).is_err());
        assert!(list(dir).iter().all(|c| !c.favorite));
        describe(dir, both(&b)).unwrap();
        assert!(list(dir).iter().all(|c| c.favorite && c.tags == ["gut"]));
    }

    #[test]
    fn names() {
        let like = |pattern: &str, game| title(pattern, game).chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect::<String>();
        assert_eq!(like("{game} {date} {time}", None), "Desktop 0000-00-00 00-00-00");
        assert_eq!(like("{date}/{game}: {was}", Some("A{date}?")), "0000-00-00 A{date} {was}");
        assert_eq!(like("::", None), "");
        assert_eq!(safe_name("  a/b:c*  "), "a b c");
        assert_eq!(safe_name("con"), "con_");
        assert_eq!(safe_name("LPT1.txt"), "LPT1.txt_");
        assert_eq!(safe_name("..."), "");
        assert_eq!(safe_name("Größe 100%"), "Größe 100%");
    }
}
