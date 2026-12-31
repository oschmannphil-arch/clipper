use std::fs::File;
use std::io::{self, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use crate::ring::{PACKET, Ring};
use crate::settings::Settings;

static LOG: OnceLock<File> = OnceLock::new();

/// Ohne Konsolenfenster ist diese Datei der einzige Ort, an dem ffmpegs Fehler landen.
pub fn open_log(file: &Path) {
    let _ = std::fs::create_dir_all(file.parent().unwrap());
    if let Ok(file) = File::create(file) {
        let _ = LOG.set(file);
    }
}

pub fn log(message: &str) {
    if let Some(mut file) = LOG.get() {
        let _ = writeln!(file, "{} {message}", chrono::Local::now().format("%H:%M:%S"));
    }
}

pub enum DetectError {
    NoFfmpeg,
    NothingWorks,
}

/// Eine Aufnahme-Variante: ffmpeg-Argumente für Eingang und Encoder.
pub struct Video {
    input: String,
    encoder: String,
}

impl Video {
    /// Name für die Oberfläche.
    pub fn name(&self) -> &'static str {
        [("nvenc", "NVIDIA"), ("amf", "AMD"), ("qsv", "Intel")]
            .iter()
            .find(|(codec, _)| self.encoder.contains(codec))
            .map_or("CPU", |(_, name)| name)
    }
}

#[cfg(windows)]
fn candidates(fps: u32) -> Vec<Video> {
    let ddagrab = format!("-f lavfi -i ddagrab=framerate={fps}");
    let gdigrab = format!("-f gdigrab -framerate {fps} -i desktop");
    let nvenc = "-c:v h264_nvenc -preset p4 -forced-idr 1";
    let amf = "-c:v h264_amf -usage lowlatency_high_quality";
    let qsv = "-c:v h264_qsv -preset fast";
    let x264 = "-c:v libx264 -preset superfast";
    let download = "-vf hwdownload,format=bgra,format=nv12";
    // Beste zuerst: Bild bleibt auf der GPU, dann Umweg über den RAM, dann reine CPU.
    [
        (&ddagrab, nvenc.to_string()),
        (&ddagrab, amf.to_string()),
        (&ddagrab, format!("{download} {nvenc}")),
        (&ddagrab, format!("{download} {amf}")),
        (&ddagrab, format!("{download} {qsv}")),
        (&ddagrab, format!("{download} {x264}")),
        (&gdigrab, format!("-vf format=yuv420p {x264}")),
    ]
    .map(|(input, encoder)| Video { input: input.clone(), encoder })
    .into()
}

#[cfg(not(windows))]
fn candidates(fps: u32) -> Vec<Video> {
    let display = std::env::var("DISPLAY").unwrap_or(":0".into());
    let input = format!("-f x11grab -framerate {fps} -i {display}");
    ["-c:v h264_nvenc -preset p4 -forced-idr 1", "-vf format=yuv420p -c:v libx264 -preset superfast"]
        .map(|encoder| Video { input: input.clone(), encoder: encoder.into() })
        .into()
}

pub fn ffmpeg(args: &str) -> Command {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error"]).args(args.split_whitespace());
    cmd.stdin(Stdio::null());
    cmd.stderr(LOG.get().and_then(|f| f.try_clone().ok()).map_or(Stdio::null(), Stdio::from));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn works(args: &str) -> io::Result<bool> {
    Ok(ffmpeg(args).stdout(Stdio::null()).status()?.success())
}

/// Probiert die Varianten echt aus und nimmt die erste, die auf diesem PC läuft.
pub fn detect(fps: u32) -> Result<Video, DetectError> {
    for video in candidates(fps) {
        log(&format!("Teste {} {}", video.input, video.encoder));
        let ok = works(&format!("{} {} -frames:v 5 -f null -", video.input, video.encoder)).map_err(|e| {
            log(&format!("ffmpeg startet nicht: {e}"));
            DetectError::NoFfmpeg
        })?;
        if ok {
            log("Funktioniert");
            return Ok(video);
        }
    }
    Err(DetectError::NothingWorks)
}

fn record_args(video: &Video, audio: Option<&str>, settings: &Settings) -> String {
    let Settings { fps, mbit, .. } = settings;
    // Beide Eingänge bekommen Systemzeit als Zeitstempel; -isync hält Ton und Bild damit synchron.
    let audio = audio.map_or(String::new(), |a| {
        format!("-use_wallclock_as_timestamps 1 -isync 0 -thread_queue_size 512 {a} -af aresample=async=1 -c:a aac -b:a 192k -ac 2")
    });
    format!(
        "-use_wallclock_as_timestamps 1 {} {audio} {} -b:v {mbit}M -maxrate {mbit}M -bufsize {mbit}M \
         -g {fps} -bf 0 -fps_mode cfr -r {fps} -bsf:v dump_extra -flush_packets 1 -f mpegts pipe:1",
        video.input, video.encoder
    )
}

/// Nimmt auf, bis `stop` es verlangt, ffmpeg endet oder das Audiogerät wegfällt.
pub fn record(video: &Video, settings: &Settings, ring: &Mutex<Ring>, stop: impl Fn() -> bool) -> io::Result<()> {
    #[cfg(windows)]
    let loopback = crate::loopback::Loopback::open()
        .inspect_err(|e| log(&format!("Kein Systemton: {e}")))
        .ok();
    #[cfg(windows)]
    let audio = loopback.as_ref().map(|l| l.ffmpeg_input());
    #[cfg(not(windows))]
    let audio = {
        let monitor = "-f pulse -i @DEFAULT_MONITOR@";
        let ok = works(&format!("{monitor} -t 0.1 -f null -"))?;
        if !ok {
            log("Kein Systemton: PulseAudio/PipeWire nicht erreichbar");
        }
        ok.then(|| monitor.to_string())
    };

    let mut cmd = ffmpeg(&record_args(video, audio.as_deref(), settings));
    cmd.stdout(Stdio::piped());
    #[cfg(windows)]
    if loopback.is_some() {
        cmd.stdin(Stdio::piped());
    }
    let mut child = cmd.spawn()?;
    #[cfg(windows)]
    if let (Some(l), Some(pipe)) = (&loopback, child.stdin.take()) {
        l.feed(pipe);
    }

    let result = read_packets(&mut child, ring, || {
        #[cfg(windows)]
        if loopback.as_ref().is_some_and(|l| l.lost()) {
            return true;
        }
        stop()
    });
    let _ = child.kill();
    child.wait()?;
    result
}

fn read_packets(child: &mut Child, ring: &Mutex<Ring>, stop: impl Fn() -> bool) -> io::Result<()> {
    let mut out = BufReader::with_capacity(PACKET * 512, child.stdout.take().unwrap());
    let mut packet = [0; PACKET];
    while !stop() {
        out.read_exact(&mut packet)?;
        ring.lock().unwrap().push(&packet, Instant::now());
    }
    Ok(())
}
