//! Bearbeiten und Exportieren: baut aus einem Projekt der Oberfläche einen ffmpeg-Aufruf.
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::capture::{background, command, ffmpeg, log};
use crate::text::t;

const FONT: &[u8] = include_bytes!("../assets/font.ttf");

#[derive(Clone, Debug, Deserialize)]
pub struct Segment {
    pub clip: String,
    pub start: f64,
    pub end: f64,
    /// 1 = normal, 0,5 = halbe Geschwindigkeit.
    pub speed: f64,
    /// Welcher Teil im Hochformat zu sehen ist, von 0 = ganz links bis 1 = ganz rechts.
    #[serde(default = "middle")]
    pub focus: f64,
}

pub fn middle() -> f64 {
    0.5
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Position {
    Top,
    Middle,
    Bottom,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Text {
    pub text: String,
    /// Sekunden im fertigen Video.
    pub start: f64,
    pub end: f64,
    pub position: Position,
    /// Kleiner als 1, wenn der Text sonst nicht in die Breite passt.
    #[serde(default = "full")]
    pub scale: f64,
}

fn full() -> f64 {
    1.0
}

/// Zoomt für einen Moment heran.
#[derive(Clone, Debug, Deserialize)]
pub struct Zoom {
    /// Sekunden im fertigen Video.
    pub start: f64,
    pub end: f64,
    /// 2 = doppelt so groß.
    pub factor: f64,
    /// Lage des Ausschnitts, von 0 = links oben bis 1 = rechts unten.
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Music {
    pub path: PathBuf,
    pub volume: f64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Project {
    pub title: String,
    pub segments: Vec<Segment>,
    #[serde(default)]
    pub texts: Vec<Text>,
    #[serde(default)]
    pub zooms: Vec<Zoom>,
    /// Hochformat 9:16 fürs Handy.
    #[serde(default)]
    pub portrait: bool,
    pub music: Option<Music>,
    /// Lautstärke von Spiel, Mikrofon und Discord. `None` nimmt den fertigen Mix.
    pub volumes: Option<[f64; 3]>,
    /// Obergrenze für die Dateigröße.
    pub max_mb: Option<f64>,
}

impl Project {
    fn seconds(&self) -> f64 {
        self.segments.iter().map(|s| (s.end - s.start) / s.speed).sum()
    }

    fn check(&self) -> Result<(), String> {
        let part = |v: f64| (0.0..=1.0).contains(&v);
        let ok = |s: &Segment| s.start >= 0.0 && s.end - s.start >= 0.05 && (0.1..=8.0).contains(&s.speed) && part(s.focus);
        if self.segments.is_empty() || !self.segments.iter().all(ok) {
            return Err(t("Das Projekt enthält keinen brauchbaren Abschnitt.", "The project has no usable section.").into());
        }
        if !self.zooms.iter().all(|z| (1.0..=10.0).contains(&z.factor) && part(z.x) && part(z.y)) {
            return Err(t("Ein Zoom hat ungültige Werte.", "A zoom has invalid values.").into());
        }
        if self.max_mb.is_some_and(|mb| !(1.0..=10_000.0).contains(&mb)) {
            return Err(t("Die Zielgröße muss mindestens 1 MB sein.", "The target size must be at least 1 MB.").into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Info {
    pub seconds: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub audio_tracks: usize,
    pub hevc: bool,
    /// Handyvideo, das ffmpeg beim Lesen dreht. Breite und Höhe sind dann vertauscht.
    #[serde(skip)]
    pub turned: bool,
}

/// Fragt ffmpeg nach den Eckdaten einer Datei. So braucht der Installer kein ffprobe.
pub fn info(path: &Path) -> Result<Info, String> {
    let output = command("ffmpeg").args(["-hide_banner", "-i"]).arg(path).output().map_err(|e| e.to_string())?;
    let info = parse_info(&String::from_utf8_lossy(&output.stderr));
    if info.width == 0 { Err(t("Diese Datei enthält kein lesbares Video.", "This file has no readable video.").into()) } else { Ok(info) }
}

/// Schreibt das erste Bild klein nach `out` und gibt die Länge des Clips zurück.
pub fn still(path: &Path, out: &Path) -> Result<f64, String> {
    let mut cmd = command("ffmpeg");
    background(&mut cmd);
    cmd.args(["-hide_banner", "-y", "-threads", "1", "-i"]).arg(path);
    cmd.args("-frames:v 1 -vf scale=480:-2 -c:v mjpeg -q:v 4 -f image2 -update 1".split(' ')).arg(out);
    let output = cmd.stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&output.stderr);
    if output.status.success() { Ok(parse_info(&text).seconds) } else { Err(text.lines().last().unwrap_or_default().into()) }
}

fn parse_info(text: &str) -> Info {
    let mut info = Info::default();
    for line in text.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("Duration: ") {
            let time = rest.split(',').next().unwrap_or("");
            info.seconds = time.split(':').fold(0.0, |sum, part| sum * 60.0 + part.parse::<f64>().unwrap_or(0.0));
        } else if line.starts_with("Stream #") && line.contains(": Audio: ") {
            info.audio_tracks += 1;
        } else if line.starts_with("Stream #") && line.contains(": Video: ") && info.width == 0 {
            info.hevc = line.contains(": Video: hevc");
            for part in line.split([',', ' ']).filter(|p| !p.is_empty()) {
                if let Some((w, h)) = part.split_once('x')
                    && let (Ok(w), Ok(h)) = (w.parse(), h.parse())
                {
                    (info.width, info.height) = (w, h);
                }
            }
            let fps = line.split(", ").find_map(|p| p.strip_suffix(" fps")?.parse().ok());
            info.fps = fps.unwrap_or(30.0);
        } else if line.contains(": rotation of ") {
            info.turned = true;
        }
    }
    info
}

/// atempo kann höchstens halbieren, langsamer geht nur in mehreren Schritten.
fn tempo(speed: f64) -> String {
    if speed == 1.0 {
        return "anull".into(); // atempo verschluckt am Anfang 21 ms, das hört man an jedem Schnitt
    }
    let mut rest = speed;
    let mut chain = String::new();
    while rest < 0.5 {
        chain += "atempo=0.5,";
        rest /= 0.5;
    }
    chain + &format!("atempo={rest:.6}")
}

/// So lange dauert das Heran- und wieder Wegzoomen. Die Vorschau in `ui/editor.js` rechnet genauso.
const GLIDE: f64 = 0.25;

/// Ausdrücke für `zoompan`: Stärke und Lage zur Zeit `it`. `from` ist der Anfang des Abschnitts im fertigen Video.
fn zoom_at(zooms: &[Zoom], from: f64, length: f64) -> Option<(String, String, String)> {
    let mut found = None;
    // Rückwärts, damit bei Überschneidungen wie in der Vorschau der erste gewinnt.
    for zoom in zooms.iter().rev().filter(|z| z.start.max(from) < z.end.min(from + length)) {
        let (factor, x, y) = found.unwrap_or(("1".into(), "0".into(), "0".into()));
        let (start, end) = (zoom.start - from, zoom.end - from);
        let now = format!("between(it,{start:.3},{end:.3})");
        found = Some((
            format!("if({now},1+{:.3}*clip(min(it{:+.3},{end:.3}-it)/{GLIDE},0,1),{factor})", zoom.factor - 1.0, -start),
            format!("if({now},{:.4},{x})", zoom.x),
            format!("if({now},{:.4},{y})", zoom.y),
        ));
    }
    found
}

fn graph(project: &Project, infos: &[Info], (w, h): (u32, u32), fps: f64) -> String {
    let mut g = String::new();
    let mut from = 0.0;
    // Das ungerundete Seitenverhältnis, sonst bleibt in kleinen Kopien eine schwarze Linie am Rand.
    let (a, b) = if project.portrait { (9, 16) } else { (infos[0].width, infos[0].height) };
    for (i, (segment, info)) in project.segments.iter().zip(infos).enumerate() {
        let length = (segment.end - segment.start) / segment.speed;
        let shape = if project.portrait {
            format!("crop='min(iw,ih*{a}/{b})':'min(ih,iw*{b}/{a})':'(iw-ow)*{:.4}':'(ih-oh)/2'", segment.focus)
        } else {
            format!("pad='max(iw,ih*{a}/{b})':'max(ih,iw*{b}/{a})':-1:-1")
        };
        let picture = match zoom_at(&project.zooms, from, length) {
            // Erst zuschneiden und dann skalieren, sonst wird der Zoom bei kleinen Kopien unscharf.
            Some((factor, x, y)) => format!(
                "{shape},fps={fps:.3},zoompan=z='{factor}':x='(iw-iw/zoom)*{x}':y='(ih-ih/zoom)*{y}':d=1:s={w}x{h}:fps={fps:.3}"
            ),
            // `pad` und `scale` behalten eigene Bilder, auch wenn sie nichts ändern. Bei 30 Clips in 1440p sind das 700 MB.
            None if (info.width, info.height) == (w, h) && !info.turned => format!("fps={fps:.3}"),
            None => format!("{shape},scale={w}:{h},fps={fps:.3}"),
        };
        // Ganze Bilder, gezählt ab Anfang des Videos, sonst wird jeder Abschnitt etwas zu lang.
        let frames = (((from + length) * fps).round() - (from * fps).round()).max(1.0);
        g += &format!(
            "[{i}:v]setpts=(PTS-STARTPTS)/{:.6},{picture},tpad=stop=-1:stop_mode=clone,trim=end_frame={frames},setsar=1,format=yuv420p[v{i}];",
            segment.speed
        );
        from += length;
        let length = frames / fps;
        let out = format!("asetpts=PTS-STARTPTS,{},aresample=48000,aformat=channel_layouts=stereo", tempo(segment.speed));
        // Bild und Ton jedes Abschnitts genau gleich lang, sonst wandert der Ton über die Schnitte hinweg.
        let fit = format!("apad,atrim=0:{length:.6}[a{i}];");
        g += &match (info.audio_tracks, project.volumes) {
            (0, _) => format!("anullsrc=r=48000:cl=stereo,atrim=0:{length:.6}[a{i}];"),
            (4.., Some([game, mic, discord])) => format!(
                "[{i}:a:1]volume={game:.3}[g{i}];[{i}:a:2]volume={mic:.3}[m{i}];[{i}:a:3]volume={discord:.3}[d{i}];\
                 [g{i}][m{i}][d{i}]amix=inputs=3:normalize=0,{out},{fit}"
            ),
            _ => format!("[{i}:a:0]{out},{fit}"),
        };
    }
    for i in 0..project.segments.len() {
        g += &format!("[v{i}][a{i}]");
    }
    g += &format!("concat=n={}:v=1:a=1[video][sound]", project.segments.len());

    let mut last = "video".to_string();
    for (i, text) in project.texts.iter().enumerate() {
        let y = match text.position {
            Position::Top => "h*0.08",
            Position::Middle => "(h-text_h)/2",
            Position::Bottom => "h*0.92-text_h",
        };
        // Text und Schrift liegen als Dateien im Arbeitsordner, damit kein Zeichen den Filter stört.
        g += &format!(
            ";[{last}]drawtext=fontfile=font.ttf:textfile=text{i}.txt:expansion=none:fontsize='min(w,h)/13*{:.4}':fontcolor=white:\
             borderw={}:bordercolor=black@0.7:x=(w-text_w)/2:y={y}:enable='between(t,{:.3},{:.3})'[text{i}]",
            text.scale.clamp(0.01, 1.0),
            (w.min(h) / 240).max(1),
            text.start,
            text.end
        );
        last = format!("text{i}");
    }
    g += &format!(";[{last}]null[vout]");
    match &project.music {
        Some(music) => {
            g += &format!(
                ";[{}:a:0]aresample=48000,aformat=channel_layouts=stereo,volume={:.3}[music];\
                 [sound][music]amix=inputs=2:duration=first:normalize=0,alimiter=limit=0.97[aout]",
                project.segments.len(),
                music.volume
            )
        }
        None => g += ";[sound]anull[aout]",
    }
    g
}

/// Videobitrate und kürzere Bildseite, mit denen `seconds` in `max_mb` passen.
fn budget(max_mb: f64, seconds: f64, short: u32) -> Result<(u32, u32, u32), String> {
    let total = max_mb * 8000.0 * 0.96 / seconds;
    let audio = if total > 1500.0 { 128 } else { 64 };
    let video = total - audio as f64;
    if video < 100.0 {
        return Err(t("Der Clip ist zu lang für diese Größe. Kürze ihn oder wähle eine höhere Grenze.", "The clip is too long for this size. Trim it or pick a higher limit.").into());
    }
    let limit = match video as u32 {
        0..=700 => 360,
        701..=1500 => 480,
        1501..=4000 => 720,
        4001..=12000 => 1080,
        _ => short,
    };
    Ok((video as u32, audio, short.min(limit)))
}

/// Laufender Export, damit er sich abbrechen lässt.
#[derive(Default)]
pub struct Job {
    child: Mutex<Option<Child>>,
    cancelled: std::sync::atomic::AtomicBool,
}

impl Job {
    pub fn cancel(&self) {
        self.cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(child) = self.child.lock().unwrap().as_mut() {
            let _ = child.kill();
        }
    }

    fn cancelled(&self) -> bool {
        self.cancelled.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Führt ffmpeg aus und meldet den Fortschritt von 0 bis 1.
    fn run(&self, mut cmd: std::process::Command, seconds: f64, progress: &dyn Fn(f64)) -> Result<(), String> {
        if self.cancelled() {
            return Err("Abgebrochen".into());
        }
        let mut child = cmd.args(["-progress", "pipe:1"]).stdout(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
        let out = BufReader::new(child.stdout.take().unwrap());
        *self.child.lock().unwrap() = Some(child);
        if self.cancelled() {
            self.cancel(); // Abbruch kam genau beim Starten
        }
        for line in out.lines().map_while(Result::ok) {
            if let Some(us) = line.strip_prefix("out_time_us=").and_then(|v| v.parse::<f64>().ok()) {
                progress((us / 1e6 / seconds).clamp(0.0, 1.0));
            }
        }
        let status = self.child.lock().unwrap().take().unwrap().wait().map_err(|e| e.to_string())?;
        if self.cancelled() {
            Err("Abgebrochen".into())
        } else if status.success() {
            Ok(())
        } else {
            Err(t("Das Video ließ sich nicht erstellen. Einzelheiten stehen im Protokoll.", "The video couldn't be created. See the log for details.").into())
        }
    }
}

/// Rendert das Projekt nach `out`. `find` liefert den Pfad zu einer Clip-Kennung.
pub fn render(
    project: &Project,
    find: impl Fn(&str) -> Result<PathBuf, String>,
    out: &Path,
    job: &Job,
    progress: &dyn Fn(f64),
) -> Result<(), String> {
    project.check()?;
    let paths = project.segments.iter().map(|s| find(&s.clip)).collect::<Result<Vec<_>, _>>()?;
    let infos = paths.iter().map(|p| info(p)).collect::<Result<Vec<_>, _>>()?;
    let seconds = project.seconds();
    let (width, height) = if project.portrait { (1080, 1920) } else { (infos[0].width, infos[0].height) };
    let fps = infos.iter().map(|i| i.fps).fold(0.0, f64::max).clamp(10.0, 120.0);

    let work = out.with_extension("work");
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let result = (|| {
        std::fs::write(work.join("font.ttf"), FONT).map_err(|e| e.to_string())?;
        for (i, text) in project.texts.iter().enumerate() {
            std::fs::write(work.join(format!("text{i}.txt")), &text.text).map_err(|e| e.to_string())?;
        }
        let base = |size: (u32, u32), fps: f64| {
            // Als Datei, denn Windows erlaubt höchstens 32767 Zeichen je Aufruf.
            std::fs::write(work.join("graph.txt"), graph(project, &infos, size, fps)).map_err(|e| e.to_string())?;
            let mut cmd = ffmpeg("-y");
            background(&mut cmd);
            cmd.current_dir(&work);
            for (segment, path) in project.segments.iter().zip(&paths) {
                if paths.len() > 3 {
                    cmd.args(["-threads", "1"]); // Jeder Thread hält eigene Bilder, bei 30 Clips wären das mehrere GB
                }
                cmd.args(["-ss", &format!("{:.6}", segment.start), "-t", &format!("{:.6}", segment.end - segment.start + 0.1)]);
                cmd.arg("-i").arg(path);
            }
            if let Some(music) = &project.music {
                cmd.args(["-stream_loop", "-1", "-i"]).arg(&music.path);
            }
            cmd.args(["-/filter_complex", "graph.txt", "-map", "[vout]", "-map", "[aout]"]);
            cmd.args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"]);
            if paths.len() > 3 {
                // Auch x264 hält je Thread Bilder. Mehr als acht bringen nichts, gelesen wird immer nur ein Clip zurzeit.
                let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
                cmd.args(["-threads", &(cores * 3 / 2).min(8).to_string()]);
            }
            Ok::<_, String>(cmd)
        };
        let finish = |cmd: &mut std::process::Command| {
            cmd.args(["-movflags", "+faststart", "-f", "mp4"]).arg(out);
        };

        let Some(max_mb) = project.max_mb else {
            let mut cmd = base((width & !1, height & !1), fps)?;
            cmd.args(["-preset", "veryfast", "-crf", "18", "-b:a", "192k"]);
            finish(&mut cmd);
            return job.run(cmd, seconds, progress);
        };

        // Zwei Durchgänge treffen die Größe genau. Reicht es knapp nicht, noch einmal mit weniger.
        let short = width.min(height);
        let mut factor = 1.0;
        for _ in 0..4 {
            let (video, audio, new_short) = budget(max_mb * factor, seconds, short)?;
            let scaled = |side: u32| (side as u64 * new_short as u64 / short as u64) as u32 & !1;
            let size = (scaled(width), scaled(height));
            let fps = if new_short <= 480 { fps.min(30.0) } else { fps.min(60.0) };
            let video = format!("{video}k");
            let mut first = base(size, fps)?;
            first.args(["-preset", "medium", "-b:v", &video, "-pass", "1", "-passlogfile", "pass", "-f", "null", "-"]);
            job.run(first, seconds, &|p| progress(p * 0.45))?;
            let mut second = base(size, fps)?;
            second.args(["-preset", "medium", "-b:v", &video, "-pass", "2", "-passlogfile", "pass"]);
            second.args(["-b:a", &format!("{audio}k")]);
            finish(&mut second);
            job.run(second, seconds, &|p| progress(0.45 + p * 0.55))?;
            let bytes = out.metadata().map_err(|e| e.to_string())?.len() as f64;
            if bytes <= max_mb * 1e6 {
                return Ok(());
            }
            log(&format!("Export: {bytes} Bytes sind mehr als {max_mb} MB, neuer Versuch"));
            factor *= max_mb * 1e6 / bytes * 0.95;
        }
        Err(t("Der Clip passt nicht in diese Größe. Kürze ihn oder wähle eine höhere Grenze.", "The clip doesn't fit this size. Trim it or pick a higher limit.").into())
    })();
    let _ = std::fs::remove_dir_all(&work);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_ffmpeg_output() {
        let text = "Input #0, mov,mp4, from 'x':
  Duration: 00:01:02.50, start: 0.000000, bitrate: 5000 kb/s
  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p(tv, progressive), 1920x1080 [SAR 1:1 DAR 16:9], 4870 kb/s, 59.94 fps, 60 tbr, 90k tbn (default)
  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706D), 48000 Hz, stereo, fltp, 128 kb/s (default)
  Stream #0:2[0x3](und): Audio: aac (LC) (mp4a / 0x6134706D), 48000 Hz, stereo, fltp, 128 kb/s";
        let want = Info { seconds: 62.5, width: 1920, height: 1080, fps: 59.94, audio_tracks: 2, hevc: false, turned: false };
        assert_eq!(parse_info(text), want);
        assert!(parse_info(&text.replace("h264", "hevc")).hevc);
        assert!(parse_info(&(text.to_string() + "\n      displaymatrix: rotation of -90.00 degrees")).turned);
        assert_eq!(parse_info("kaputt").width, 0);
    }

    #[test]
    fn budget_shrinks_picture_with_bitrate() {
        assert_eq!(budget(10.0, 30.0, 1080).unwrap().2, 720);
        assert_eq!(budget(10.0, 120.0, 1080).unwrap().2, 360);
        assert_eq!(budget(50.0, 30.0, 1440).unwrap().2, 1440);
        assert!(budget(10.0, 3600.0, 1080).is_err());
        assert_eq!(tempo(0.2), "atempo=0.5,atempo=0.5,atempo=0.800000");
    }

    /// Rendert wirklich: zwei Clips, einer davon in Zeitlupe und ohne Ton, dazu Text und Musik.
    #[test]
    fn renders_a_full_project() {
        let dir = std::env::temp_dir().join(format!("clipper-edit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let make = |args: &str, name: &str| {
            let status = ffmpeg(&format!("-y {args}")).arg(dir.join(name)).status().expect("ffmpeg fehlt");
            assert!(status.success(), "{name}");
        };
        let tracks = "-map 0:v -map 1:a -map 1:a -map 1:a -map 1:a -c:a aac";
        make(&format!("-f lavfi -i testsrc2=s=640x360:r=30 -f lavfi -i sine=440 {tracks} -t 4"), "a b.mp4");
        make("-f lavfi -i testsrc2=s=320x240:r=30 -t 2", "stumm.mp4");
        make("-f lavfi -i sine=880 -t 1", "musik.wav");

        let segment = |clip: &str, start, end, speed| Segment { clip: clip.into(), start, end, speed, focus: 0.5 };
        let mut project = Project {
            title: "Test".into(),
            segments: vec![segment("a b.mp4", 1.0, 3.0, 1.0), segment("stumm.mp4", 0.0, 1.0, 0.25)],
            texts: vec![Text { text: "Ä 'Zitat': 100% \\ ;[x]".into(), start: 0.0, end: 2.0, position: Position::Top, scale: 1.0 }],
            zooms: Vec::new(),
            portrait: false,
            music: Some(Music { path: dir.join("musik.wav"), volume: 0.5 }),
            volumes: Some([1.0, 0.0, 0.5]),
            max_mb: None,
        };
        let out = dir.join("fertig.part");
        let find = |clip: &str| Ok(dir.join(clip));
        let steps = Mutex::new(Vec::new());
        render(&project, find, &out, &Job::default(), &|p| steps.lock().unwrap().push(p)).unwrap();
        let result = info(&out).unwrap();
        assert!((result.seconds - 6.0).abs() < 0.1, "{result:?}");
        assert_eq!((result.width, result.height, result.audio_tracks), (640, 360, 1));
        assert!(*steps.lock().unwrap().last().unwrap() > 0.9);

        project.max_mb = Some(1.0);
        render(&project, find, &out, &Job::default(), &|_| {}).unwrap();
        assert!(out.metadata().unwrap().len() <= 1_000_000);

        let job = Job::default();
        job.cancel();
        assert_eq!(render(&project, find, &out, &job, &|_| {}).unwrap_err(), "Abgebrochen");
        project.segments[0].end = 0.0;
        assert!(render(&project, find, &out, &Job::default(), &|_| {}).is_err());
        assert!(!dir.join("fertig.work").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Sehr kurze Abschnitte werden auf ganze Bilder aufgerundet. ffmpeg darf deshalb nicht hängen bleiben.
    #[test]
    fn tiny_sections_finish() {
        let dir = std::env::temp_dir().join(format!("clipper-kurz-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("a.mp4");
        let made = ffmpeg("-y -f lavfi -i testsrc2=s=320x180:r=30 -f lavfi -i sine=440 -t 1 -c:a aac").arg(&clip).status().unwrap();
        assert!(made.success());
        let segments = vec![Segment { clip: "a.mp4".into(), start: 0.0, end: 0.1, speed: 4.0, focus: 0.5 }; 6];
        let project = Project {
            title: "Test".into(), segments, texts: Vec::new(), zooms: Vec::new(), portrait: false, music: None, volumes: None, max_mb: None,
        };
        let (out, job) = (dir.join("fertig.part"), Job::default());
        let (sent, done) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| sent.send(render(&project, |_| Ok(clip.clone()), &out, &job, &|_| {})).unwrap());
            let result = done.recv_timeout(std::time::Duration::from_secs(30));
            job.cancel(); // Sonst wartet der Test selbst ewig
            result.expect("ffmpeg hängt").unwrap();
        });
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Vier Farbfelder nebeneinander zeigen, welcher Teil des Bildes in der Kopie landet.
    #[test]
    fn portrait_and_zoom_show_the_chosen_part() {
        let dir = std::env::temp_dir().join(format!("clipper-zoom-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bars = "color=red:s=160x360:r=30[a];color=lime:s=160x360:r=30[b];color=blue:s=160x360:r=30[c];color=white:s=160x360:r=30[d];[a][b][c][d]hstack=4";
        let made = ffmpeg("-y -filter_complex").arg(bars).args(["-t", "4"]).arg(dir.join("farben.mp4")).status().unwrap();
        assert!(made.success());
        let out = dir.join("fertig.part");
        let segment = |start, end, focus| Segment { clip: "farben.mp4".into(), start, end, speed: 1.0, focus };
        let zoom = |start, end, x| Zoom { start, end, factor: 4.0, x, y: 0.5 };
        let project = |portrait, segments, zooms, max_mb| Project {
            title: "Test".into(), segments, texts: Vec::new(), zooms, portrait, music: None, volumes: None, max_mb,
        };
        // Farbe links, in der Mitte und rechts im Bild zur Zeit `at`
        let colours = |at: f64| -> Vec<&'static str> {
            let mut cmd = ffmpeg("-ss");
            cmd.arg(at.to_string()).arg("-i").arg(&out);
            let raw = cmd.args("-frames:v 1 -vf scale=9:1:flags=area -f rawvideo -pix_fmt rgb24 -".split(' ')).output().unwrap().stdout;
            [1, 4, 7].map(|x| match [raw[x * 3] > 128, raw[x * 3 + 1] > 128, raw[x * 3 + 2] > 128] {
                [true, false, false] => "rot",
                [false, true, false] => "grün",
                [false, false, true] => "blau",
                [true, true, true] => "weiß",
                _ => "gemischt",
            }).to_vec()
        };
        let export = |project: &Project| {
            render(project, |clip| Ok(dir.join(clip)), &out, &Job::default(), &|_| {}).unwrap();
            let info = info(&out).unwrap();
            (info.width, info.height, (info.seconds * 10.0).round() / 10.0)
        };

        // Hochformat: 202 der 640 Pixel Breite, erst ganz links und dann ganz rechts.
        let tall = project(true, vec![segment(0.0, 1.0, 0.0), segment(1.0, 2.0, 1.0)], Vec::new(), None);
        assert_eq!(export(&tall), (1080, 1920, 2.0));
        assert_eq!((colours(0.5)[0], colours(1.5)[2]), ("rot", "weiß"));
        // Klein gerechnet zählt die kürzere Seite.
        assert_eq!(export(&Project { max_mb: Some(1.0), ..tall }), (720, 1280, 2.0));

        // Der Zoom liegt über dem Schnitt und darf dort nicht neu anfangen.
        let wide = project(false, vec![segment(0.0, 2.0, 0.5), segment(2.0, 4.0, 0.5)], vec![zoom(1.0, 3.0, 1.0), zoom(3.5, 4.0, 0.0)], None);
        assert_eq!(export(&wide), (640, 360, 4.0));
        assert_eq!((colours(0.5)[0], colours(0.5)[2]), ("rot", "weiß"));
        for at in [1.5, 1.95, 2.05, 2.5] {
            assert_eq!(colours(at), ["weiß"; 3], "{at}");
        }
        assert_eq!((colours(3.2)[0], colours(3.75)), ("rot", vec!["rot"; 3]));

        // Beides zusammen: im Hochformat ganz rechts und dort noch einmal nach links.
        let both = project(true, vec![segment(0.0, 2.0, 1.0)], vec![zoom(0.0, 2.0, 0.0)], None);
        assert_eq!(export(&both), (1080, 1920, 2.0));
        assert_eq!(colours(1.0), ["blau"; 3]);

        // Ein langer Text passt auch ins Hochformat: Am Rand bleibt das Bild, wie es ohne Text war.
        let edge = || {
            let mut cmd = ffmpeg("-i");
            cmd.arg(&out).args("-frames:v 1 -vf crop=8:200:0:1600,format=gray,signalstats,metadata=print:file=- -f null -".split(' '));
            let text = String::from_utf8(cmd.output().unwrap().stdout).unwrap();
            text.lines().find_map(|l| l.strip_prefix("lavfi.signalstats.YMAX=")?.parse::<f64>().ok()).unwrap()
        };
        let mut long = project(true, vec![segment(0.0, 1.0, 0.0)], Vec::new(), None);
        export(&long);
        let plain = edge();
        let text = "Das war der beste Headshot aller Zeiten, wirklich wahr";
        long.texts = vec![Text { text: text.into(), start: 0.0, end: 1.0, position: Position::Bottom, scale: 0.43 }];
        export(&long);
        assert!((edge() - plain).abs() < 20.0, "{} {plain}", edge());

        let bad = project(false, vec![segment(0.0, 1.0, 0.5)], vec![zoom(0.0, 1.0, 7.0)], None);
        assert!(render(&bad, |clip| Ok(dir.join(clip)), &out, &Job::default(), &|_| {}).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Viele kurze Abschnitte: Bild und Ton bleiben im Takt, ohne Stille am Schnitt und ohne schwarze Linie am Rand.
    #[test]
    fn joined_sections_stay_in_time() {
        let dir = std::env::temp_dir().join(format!("clipper-takt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = "-y -f lavfi -i color=white:s=1280x720:r=30:d=1 -f lavfi -i color=black:s=1280x720:r=30:d=1 -f lavfi -i sine=440 -t 2 \
                      -filter_complex [0][1]concat[v] -map [v] -map 2:a -c:a aac";
        assert!(ffmpeg(&source.split_whitespace().collect::<Vec<_>>().join(" ")).arg(dir.join("a.mp4")).status().unwrap().success());
        let segment = |start: f64| Segment { clip: "a.mp4".into(), start, end: start + 0.21, speed: 1.0, focus: 0.5 };
        let mut segments = vec![segment(0.0); 29];
        segments.push(segment(1.0));
        let project = Project {
            title: "Test".into(), segments, texts: Vec::new(), zooms: Vec::new(), portrait: false, music: None, volumes: None, max_mb: Some(1.0),
        };
        let out = dir.join("fertig.part");
        render(&project, |clip| Ok(dir.join(clip)), &out, &Job::default(), &|_| {}).unwrap();
        assert_eq!(info(&out).unwrap().height, 480);
        let measured = |args: &str| -> Vec<f64> {
            let done = ffmpeg("-i").arg(&out).args(args.split(' ')).args(["-f", "null", "-"]).output().unwrap();
            let values = String::from_utf8(done.stdout).unwrap();
            values.lines().filter_map(|l| l.strip_prefix("lavfi.")?.split_once('=')?.1.parse().ok()).collect()
        };
        // Helligkeit der untersten zwei Zeilen, Bild für Bild
        let bright = measured("-an -vf crop=iw:2:0:ih-2,signalstats,metadata=print:key=lavfi.signalstats.YAVG:file=-");
        let dark = bright.iter().position(|b| *b < 200.0);
        assert!(dark.is_some_and(|n| (182..=184).contains(&n)), "{dark:?} {bright:?}"); // 29 × 0,21 s bei 30 Bildern pro Sekunde
        // Lautstärke in Stücken von 10 ms
        let loud = measured("-vn -af asetnsamples=480,astats=metadata=1:reset=1,ametadata=print:key=lavfi.astats.Overall.RMS_level:file=-");
        assert!(loud.len() > 600 && loud[..600].iter().all(|v| *v > -35.0), "{loud:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
