use std::io::{self, BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::Instant;

use crate::ring::{PACKET, Ring};

const BITRATE: &str = "20M";

/// Eine Aufnahme-Variante: ffmpeg-Argumente für Eingang und Encoder.
pub struct Video {
    input: String,
    encoder: String,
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

fn ffmpeg(args: &str) -> Command {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error"]).args(args.split_whitespace());
    cmd.stdin(Stdio::null());
    cmd
}

fn works(args: &str) -> io::Result<bool> {
    let status = ffmpeg(args).stdout(Stdio::null()).stderr(Stdio::null()).status()?;
    Ok(status.success())
}

/// Probiert die Varianten echt aus und nimmt die erste, die auf diesem PC läuft.
pub fn detect(fps: u32) -> Result<Video, String> {
    for video in candidates(fps) {
        let test = format!("{} {} -frames:v 5 -f null -", video.input, video.encoder);
        if works(&test).map_err(|e| format!("ffmpeg lässt sich nicht starten ({e}). Ist es installiert?"))? {
            println!("Encoder: {}", video.encoder);
            return Ok(video);
        }
    }
    Err("Keine Aufnahme-Variante funktioniert auf diesem PC.".into())
}

fn record_args(video: &Video, audio: Option<&str>, fps: u32) -> String {
    // Beide Eingänge bekommen Systemzeit als Zeitstempel; -isync hält Ton und Bild damit synchron.
    let audio = audio.map_or(String::new(), |a| {
        format!("-use_wallclock_as_timestamps 1 -isync 0 -thread_queue_size 512 {a} -af aresample=async=1 -c:a aac -b:a 192k -ac 2")
    });
    format!(
        "-use_wallclock_as_timestamps 1 {} {audio} {} -b:v {BITRATE} -maxrate {BITRATE} -bufsize {BITRATE} \
         -g {fps} -bf 0 -fps_mode cfr -r {fps} -bsf:v dump_extra -flush_packets 1 -f mpegts pipe:1",
        video.input, video.encoder
    )
}

/// Nimmt auf, bis ffmpeg endet oder das Audiogerät wegfällt.
pub fn record(video: &Video, fps: u32, ring: &Mutex<Ring>) -> io::Result<()> {
    #[cfg(windows)]
    let loopback = crate::loopback::Loopback::open()
        .inspect_err(|e| eprintln!("Kein Systemton: {e}"))
        .ok();
    #[cfg(windows)]
    let audio = loopback.as_ref().map(|l| l.ffmpeg_input());
    #[cfg(not(windows))]
    let audio = {
        let monitor = "-f pulse -i @DEFAULT_MONITOR@";
        let ok = works(&format!("{monitor} -t 0.1 -f null -"))?;
        if !ok {
            eprintln!("Kein Systemton: PulseAudio/PipeWire nicht erreichbar");
        }
        ok.then(|| monitor.to_string())
    };

    let mut cmd = ffmpeg(&record_args(video, audio.as_deref(), fps));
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
        return loopback.as_ref().is_some_and(|l| l.lost());
        #[cfg(not(windows))]
        false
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
