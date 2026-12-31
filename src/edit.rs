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
        let ok = |s: &Segment| s.start >= 0.0 && s.end - s.start >= 0.05 && (0.1..=8.0).contains(&s.speed);
        if self.segments.is_empty() || !self.segments.iter().all(ok) {
            return Err(t("Das Projekt enthält keinen brauchbaren Abschnitt.", "The project has no usable section.").into());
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
}

/// Fragt ffmpeg nach den Eckdaten einer Datei. So braucht der Installer kein ffprobe.
pub fn info(path: &Path) -> Result<Info, String> {
    let output = command("ffmpeg").args(["-hide_banner", "-i"]).arg(path).output().map_err(|e| e.to_string())?;
    let info = parse_info(&String::from_utf8_lossy(&output.stderr));
    if info.width == 0 { Err(t("Diese Datei enthält kein lesbares Video.", "This file has no readable video.").into()) } else { Ok(info) }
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
        }
    }
    info
}

/// atempo kann höchstens halbieren, langsamer geht nur in mehreren Schritten.
fn tempo(speed: f64) -> String {
    let mut rest = speed;
    let mut chain = String::new();
    while rest < 0.5 {
        chain += "atempo=0.5,";
        rest /= 0.5;
    }
    chain + &format!("atempo={rest:.6}")
}

fn graph(project: &Project, infos: &[Info], (w, h): (u32, u32), fps: f64) -> String {
    let mut g = String::new();
    for (i, (segment, info)) in project.segments.iter().zip(infos).enumerate() {
        g += &format!(
            "[{i}:v]setpts=(PTS-STARTPTS)/{:.6},scale={w}:{h}:force_original_aspect_ratio=decrease,\
             pad={w}:{h}:-1:-1,setsar=1,fps={fps:.3},format=yuv420p[v{i}];",
            segment.speed
        );
        let out = format!("asetpts=PTS-STARTPTS,{},aresample=48000,aformat=channel_layouts=stereo", tempo(segment.speed));
        let length = (segment.end - segment.start) / segment.speed;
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
            ";[{last}]drawtext=fontfile=font.ttf:textfile=text{i}.txt:expansion=none:fontsize=h/13:fontcolor=white:\
             borderw={}:bordercolor=black@0.7:x=(w-text_w)/2:y={y}:enable='between(t,{:.3},{:.3})'[text{i}]",
            (h / 240).max(1),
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

/// Videobitrate und Bildhöhe, mit denen `seconds` in `max_mb` passen.
fn budget(max_mb: f64, seconds: f64, height: u32) -> Result<(u32, u32, u32), String> {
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
        _ => height,
    };
    Ok((video as u32, audio, height.min(limit)))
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
    let (width, height) = (infos[0].width, infos[0].height);
    let fps = infos.iter().map(|i| i.fps).fold(0.0, f64::max).clamp(10.0, 120.0);

    let work = out.with_extension("work");
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let result = (|| {
        std::fs::write(work.join("font.ttf"), FONT).map_err(|e| e.to_string())?;
        for (i, text) in project.texts.iter().enumerate() {
            std::fs::write(work.join(format!("text{i}.txt")), &text.text).map_err(|e| e.to_string())?;
        }
        let base = |size: (u32, u32), fps: f64| {
            let mut cmd = ffmpeg("-y");
            background(&mut cmd);
            cmd.current_dir(&work);
            for (segment, path) in project.segments.iter().zip(&paths) {
                cmd.args(["-ss", &format!("{:.6}", segment.start), "-t", &format!("{:.6}", segment.end - segment.start)]);
                cmd.arg("-i").arg(path);
            }
            if let Some(music) = &project.music {
                cmd.args(["-stream_loop", "-1", "-i"]).arg(&music.path);
            }
            cmd.args(["-filter_complex", &graph(project, &infos, size, fps), "-map", "[vout]", "-map", "[aout]"]);
            cmd.args(["-t", &format!("{seconds:.6}"), "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"]);
            cmd
        };
        let finish = |cmd: &mut std::process::Command| {
            cmd.args(["-movflags", "+faststart", "-f", "mp4"]).arg(out);
        };

        let Some(max_mb) = project.max_mb else {
            let mut cmd = base((width & !1, height & !1), fps);
            cmd.args(["-preset", "veryfast", "-crf", "18", "-b:a", "192k"]);
            finish(&mut cmd);
            return job.run(cmd, seconds, progress);
        };

        // Zwei Durchgänge treffen die Größe genau. Reicht es knapp nicht, noch einmal mit weniger.
        let mut factor = 1.0;
        for _ in 0..4 {
            let (video, audio, new_height) = budget(max_mb * factor, seconds, height)?;
            let size = ((width as u64 * new_height as u64 / height as u64) as u32 & !1, new_height & !1);
            let fps = if new_height <= 480 { fps.min(30.0) } else { fps.min(60.0) };
            let video = format!("{video}k");
            let mut first = base(size, fps);
            first.args(["-preset", "medium", "-b:v", &video, "-pass", "1", "-passlogfile", "pass", "-f", "null", "-"]);
            job.run(first, seconds, &|p| progress(p * 0.45))?;
            let mut second = base(size, fps);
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

/// Wandelt einen HEVC-Clip zum Ansehen in H.264 um, höchstens 1080p mit 60 Bildern pro Sekunde.
pub fn preview(clip: &Path, out: &Path, job: &Job, progress: &dyn Fn(f64)) -> Result<(), String> {
    let seconds = info(clip)?.seconds;
    let mut cmd = ffmpeg("-y -i");
    background(&mut cmd);
    let args = "-map 0:v:0 -map 0:a:0? -vf scale=-2:min(ih\\,1080) -fpsmax 60 -c:v libx264 -preset ultrafast -crf 23 \
                -maxrate 16M -bufsize 32M -g 60 -pix_fmt yuv420p -c:a copy -movflags +faststart -f mp4";
    cmd.arg(clip).args(args.split_whitespace()).arg(out);
    job.run(cmd, seconds, progress)
}

/// Speichert ein Bild vom Anfang eines Clips als JPEG.
pub fn thumbnail(clip: &Path, out: &Path) -> Result<(), String> {
    let mut cmd = ffmpeg("-y -ss 0.1 -i");
    background(&mut cmd);
    cmd.arg(clip).args(["-frames:v", "1", "-vf", "scale=640:-2", "-q:v", "4", "-c:v", "mjpeg", "-f", "mjpeg"]).arg(out);
    let status = cmd.status().map_err(|e| e.to_string())?;
    if status.success() { Ok(()) } else { Err(t("Diese Datei enthält kein lesbares Video.", "This file has no readable video.").into()) }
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
        let want = Info { seconds: 62.5, width: 1920, height: 1080, fps: 59.94, audio_tracks: 2, hevc: false };
        assert_eq!(parse_info(text), want);
        assert!(parse_info(&text.replace("h264", "hevc")).hevc);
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

    #[test]
    fn prepares_hevc_for_viewing() {
        let dir = std::env::temp_dir().join(format!("clipper-hevc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (clip, small, out) = (dir.join("a.mp4"), dir.join("b.mp4"), dir.join("fertig.part"));
        let make = |size: &str, file: &Path| {
            let mut cmd = ffmpeg(&format!("-y -f lavfi -i testsrc2=s={size}:r=120 -f lavfi -i sine -t 1 -c:v libx265 -preset ultrafast"));
            cmd.args(["-x265-params", "log-level=error", "-c:a", "aac"]).arg(file);
            assert!(cmd.status().expect("ffmpeg fehlt").success());
        };
        make("2560x1440", &clip);
        make("640x360", &small);
        let view = |clip: &Path| {
            preview(clip, &out, &Job::default(), &|_| {}).unwrap();
            let info = info(&out).unwrap();
            assert!((info.seconds - 1.0).abs() < 0.1 && !info.hevc && info.audio_tracks == 1, "{info:?}");
            (info.width, info.height, info.fps)
        };
        assert_eq!(view(&clip), (1920, 1080, 60.0));
        assert_eq!(view(&small), (640, 360, 60.0));
        thumbnail(&clip, &out).unwrap();
        assert!(std::fs::read(&out).unwrap().starts_with(&[0xff, 0xd8]));
        assert!(thumbnail(&dir.join("fehlt.mp4"), &out).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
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

        let segment = |clip: &str, start, end, speed| Segment { clip: clip.into(), start, end, speed };
        let mut project = Project {
            title: "Test".into(),
            segments: vec![segment("a b.mp4", 1.0, 3.0, 1.0), segment("stumm.mp4", 0.0, 1.0, 0.25)],
            texts: vec![Text { text: "Ä 'Zitat': 100% \\ ;[x]".into(), start: 0.0, end: 2.0, position: Position::Top }],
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
}
