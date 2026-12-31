//! Startet ffmpeg zum Aufnehmen und sucht die schnellste Variante, die auf diesem PC läuft.
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::ring::PACKET;
use crate::settings::{Codec, Encoder, Settings};
use crate::sources::{Grab, Rect, Target};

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

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Programm ohne aufblitzendes Konsolenfenster.
pub fn command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Windows sucht zuerst neben der eigenen .exe, dort legt der Installer ffmpeg ab.
pub fn ffmpeg(args: &str) -> Command {
    let mut cmd = command("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error"]).args(args.split_whitespace());
    cmd.stdin(Stdio::null());
    if cfg!(test) {
        return cmd; // Fehler gehören in die Testausgabe
    }
    cmd.stderr(LOG.get().and_then(|f| f.try_clone().ok()).map_or(Stdio::null(), Stdio::from));
    cmd
}

/// Für Exporte: Ein laufendes Spiel hat Vorrang.
pub fn background(#[allow(unused)] cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW | windows_sys::Win32::System::Threading::BELOW_NORMAL_PRIORITY_CLASS);
    }
}

/// Bricht ab, wenn `cancelled` es sagt oder nichts vorangeht: Ein stilles Fenster liefert keine Bilder.
fn works(args: &str, cancelled: &dyn Fn() -> bool) -> Result<bool, DetectError> {
    succeeds(ffmpeg(args), args, cancelled)
}

fn succeeds(mut command: Command, args: &str, cancelled: &dyn Fn() -> bool) -> Result<bool, DetectError> {
    let mut child = command.stdout(Stdio::null()).spawn().map_err(|e| {
        log(&format!("ffmpeg startet nicht: {e}"));
        DetectError::NoFfmpeg
    })?;
    let start = Instant::now();
    let ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if !cancelled() && start.elapsed() < Duration::from_secs(8) => {
                std::thread::sleep(Duration::from_millis(20))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    log(&format!("{} {args}", if ok { "geht:      " } else { "geht nicht:" }));
    Ok(ok)
}

pub enum DetectError {
    NoFfmpeg,
    NothingWorks,
}

/// Eine Aufnahme-Variante: ffmpeg-Argumente für Bildquelle und Encoder.
#[derive(Clone)]
pub struct Video {
    label: String,
    input: String,
    output: String,
    /// Aufnahmen von der Grafikkarte liefern nur neue Bilder. Fehlende aufzufüllen gäbe nach einer
    /// Pause einen Stau, also behalten ihre Bilder den eigenen Zeitpunkt.
    pub steady: bool,
    pub encoder: Encoder,
    pub codec: Codec,
}

struct Input {
    label: &'static str,
    args: String,
    /// Bilder liegen auf der Grafikkarte.
    gpu: bool,
    /// Muss noch auf die Zielgröße gebracht werden.
    scale: bool,
    steady: bool,
}

/// Zielgröße mit geraden Zahlen, ohne kleine Bilder aufzublasen.
pub fn output_size(rect: Rect, resolution: u32) -> (u32, u32) {
    let h = if resolution == 0 || resolution >= rect.h { rect.h } else { resolution };
    let w = (rect.w as u64 * h as u64 / rect.h.max(1) as u64) as u32;
    ((w & !1).max(2), (h & !1).max(2))
}

fn inputs(target: &Target, size: (u32, u32), fps: u32) -> Vec<Input> {
    let Rect { x, y, w, h } = target.rect;
    let scale = size != (w, h);
    if !cfg!(windows) {
        let display = std::env::var("DISPLAY").unwrap_or(":0".into());
        let args = format!("-f x11grab -framerate {fps} -video_size {w}x{h} -i {display}+{x},{y}");
        return vec![Input { label: "x11", args, gpu: false, scale, steady: true }];
    }
    // Verlangt man so viele Bilder, wie der Monitor Hertz hat, liefert Windows oft nur die Hälfte.
    // Deshalb doppelt so viele, `-fps_mode vfr` behält davon höchstens `-r`.
    let gfx = |handle: String| Input {
        label: "gfx",
        args: format!(
            "-r {fps} -f lavfi -i gfxcapture={handle}:max_framerate={}:width={}:height={}:resize_mode=scale_aspect",
            fps * 2, size.0, size.1
        ),
        gpu: true,
        scale: false,
        steady: false,
    };
    match target.grab {
        Grab::Screen { handle, primary } => {
            let mut list = vec![gfx(format!("hmonitor={handle}"))];
            if primary {
                // Im eigenen Takt schläft ddagrab, unter Windows bis zu 16 ms zu lang, und Bilder kommen doppelt.
                // So schnell und ohne `dup_frames` wartet es dagegen auf jedes neue Bild von Windows.
                let args = format!("-r {fps} -f lavfi -i ddagrab=framerate=500:dup_frames=0");
                let dda = Input { label: "dda", args, gpu: true, scale, steady: false };
                // gfxcapture verkleinert gleich selbst, malt unter Windows 10 aber einen gelben Rahmen.
                list.insert(usize::from(scale || crate::sources::BORDERLESS_WINDOW_CAPTURE()), dda);
            }
            let args = format!("-f gdigrab -framerate {fps} -offset_x {x} -offset_y {y} -video_size {w}x{h} -i desktop");
            list.push(Input { label: "gdi", args, gpu: false, scale, steady: true });
            list
        }
        Grab::Window { handle } => {
            let args = format!("-f gdigrab -framerate {fps} -i hwnd={handle}");
            // Mit GDI bleiben viele Spiele schwarz, aber besser als gar keine Aufnahme.
            vec![
                gfx(format!("hwnd={handle}")),
                Input { label: "gdi", args, gpu: false, scale: true, steady: true },
            ]
        }
    }
}

/// Mit der CPU immer H.264, HEVC wäre dafür zu langsam.
fn encoder_args(encoder: Encoder, codec: Codec) -> String {
    let name = if codec == Codec::Hevc { "hevc" } else { "h264" };
    match encoder {
        Encoder::Nvenc => format!("-c:v {name}_nvenc -preset p4 -forced-idr 1"),
        Encoder::Amf => format!("-c:v {name}_amf -usage lowlatency_high_quality -forced_idr 1"),
        Encoder::Qsv => format!("-c:v {name}_qsv -preset fast -forced_idr 1"),
        // Ohne Vorausschau und mit wenigen Threads: 130 statt 450 MB auf einem PC mit 12 Kernen.
        Encoder::Cpu | Encoder::Auto => "-c:v libx264 -preset superfast -tune zerolatency -threads 4".into(),
    }
}

const HARDWARE: [Encoder; 3] = [Encoder::Nvenc, Encoder::Amf, Encoder::Qsv];

/// Alle Varianten für eine Bildquelle, die schnellste zuerst.
fn variants(input: &Input, chosen: Encoder, codec: Codec, size: (u32, u32)) -> Vec<Video> {
    let mut list = if codec == Codec::Hevc { variants_with(input, chosen, codec, size) } else { Vec::new() };
    list.extend(variants_with(input, chosen, Codec::H264, size));
    list
}

fn variants_with(input: &Input, chosen: Encoder, codec: Codec, (w, h): (u32, u32)) -> Vec<Video> {
    let mut encoders = match chosen {
        Encoder::Auto => vec![Encoder::Nvenc, Encoder::Amf, Encoder::Qsv, Encoder::Cpu],
        Encoder::Cpu => vec![Encoder::Cpu],
        // Läuft der gewünschte Encoder nicht, ist eine Aufnahme mit der CPU besser als keine.
        hardware => vec![hardware, Encoder::Cpu],
    };
    encoders.retain(|e| codec == Codec::H264 || HARDWARE.contains(e));
    let mut list = Vec::new();
    let mut add = |encoder: Encoder, path: &str, filter: String| {
        list.push(Video {
            label: format!("{}/{encoder:?}/{codec:?}/{path}", input.label),
            input: input.args.clone(),
            output: format!("{filter} {}", encoder_args(encoder, codec)),
            steady: input.steady,
            encoder,
            codec,
        });
    };
    let hardware: Vec<Encoder> = encoders.iter().copied().filter(|e| HARDWARE.contains(e)).collect();
    if input.gpu {
        // Bild bleibt auf der Grafikkarte.
        for encoder in &hardware {
            match (encoder, input.scale) {
                (Encoder::Qsv, false) => add(*encoder, "gpu", "-vf hwmap=derive_device=qsv,format=qsv".into()),
                (Encoder::Qsv, true) => {}
                (_, false) => add(*encoder, "gpu", String::new()),
                (_, true) => add(*encoder, "gpu", format!("-vf scale_d3d11={w}:{h}:format=nv12")),
            }
        }
    }
    // Umweg über den Arbeitsspeicher.
    let download = if input.gpu { "hwdownload,format=bgra," } else { "" };
    let scale = if input.scale { format!("scale={w}:{h}:force_original_aspect_ratio=decrease:force_divisible_by=2,pad={w}:{h}:-1:-1,") } else { String::new() };
    for encoder in encoders {
        let format = if encoder == Encoder::Cpu { "yuv420p" } else { "nv12" };
        add(encoder, "ram", format!("-vf {download}{scale}format={format}"));
    }
    list
}

/// Was die Grafikkarte dieses PCs kann.
#[derive(Clone, Default)]
pub struct Hardware {
    pub encoders: Vec<Encoder>,
    pub hevc: bool,
}

pub fn hardware() -> Hardware {
    let test = |e: Encoder, codec| {
        let args = format!("-f lavfi -i color=s=640x360 -frames:v 3 -vf format=nv12 {} -f null -", encoder_args(e, codec));
        works(&args, &|| false).unwrap_or(false)
    };
    let encoders: Vec<Encoder> = HARDWARE.into_iter().filter(|e| test(*e, Codec::H264)).collect();
    let hevc = encoders.iter().any(|e| test(*e, Codec::Hevc));
    Hardware { encoders, hevc }
}

/// Bilder pro Sekunde, die der Encoder schafft, 0 wenn es viel zu wenige sind. Der Puffer läuft dabei weiter,
/// das Ergebnis ist also das, was zusätzlich noch geht.
pub fn speed(encoder: Encoder, codec: Codec, (w, h): (u32, u32), cancelled: &dyn Fn() -> bool) -> f64 {
    let time = |frames: u32| {
        let start = Instant::now();
        // Wenige fertige Bilder in Schleife, sonst misst man das Malen statt das Kodieren.
        let source = format!("testsrc2=s={w}x{h}:r=60,format=nv12,loop=loop=-1:size=6");
        let args = format!("-f lavfi -i {source} -frames:v {frames} {} -b:v 20M -f null -", encoder_args(encoder, codec));
        let mut command = ffmpeg(&args);
        background(&mut command);
        succeeds(command, &args, cancelled).unwrap_or(false).then(|| start.elapsed().as_secs_f64())
    };
    match (time(10), time(250)) {
        (Some(short), Some(long)) => 240.0 / (long - short).max(0.001),
        _ => 0.0,
    }
}

/// Bildraten, bei denen jedes Bild der Aufnahme gleich viele Bilder des Monitors dauert, die höchste zuerst.
fn even_rates(hz: u32) -> Vec<u32> {
    // 59,94 und ähnliche Raten meldet Windows abgerundet.
    let hz = if [59, 74, 99, 119, 143, 164, 179, 239, 359].contains(&hz) { hz + 1 } else { hz };
    (1..=hz / 50).filter(|d| hz.is_multiple_of(*d) && hz / d <= 120).map(|d| hz / d).collect()
}

/// Auflösung (0 = nativ) und Bildrate, die `speed` mit Reserve schafft.
pub fn suggest(native: u32, hz: u32, mut speed: impl FnMut(u32) -> f64) -> (u32, u32) {
    let rates = match even_rates(hz) {
        rates if rates.is_empty() => vec![60],
        rates => rates,
    };
    let smaller = [1440, 1080, 720].into_iter().filter(|h| *h < native);
    for resolution in std::iter::once(0).chain(smaller) {
        let speed = speed(if resolution == 0 { native } else { resolution });
        if let Some(fps) = rates.iter().find(|fps| speed >= **fps as f64 * 1.5) {
            return (resolution, *fps);
        }
    }
    (if native > 720 { 720 } else { 0 }, 30)
}

/// Probiert die Varianten echt aus. `known` merkt sich, was schon einmal ging, denn jeder Versuch
/// kostet einen halben Augenblick und nach jedem Spielstart wird neu gesucht.
pub fn detect(settings: &Settings, target: &Target, known: &mut Vec<String>, cancelled: &dyn Fn() -> bool) -> Result<Video, DetectError> {
    let size = output_size(target.rect, settings.resolution);
    let test = |v: &Video| {
        let frames = if v.steady { 3 } else { 1 };
        works(&format!("{} {} -frames:v {frames} -f null -", v.input, v.output), cancelled)
    };
    let inputs = inputs(target, size, settings.fps);

    let all = inputs.iter().flat_map(|i| variants(i, settings.encoder, settings.codec, size));
    let mut familiar = all.filter(|v| known.contains(&v.label));
    if let Some(video) = familiar.next()
        && test(&video)?
    {
        return Ok(video);
    }
    for input in &inputs {
        // Geht schon die Bildquelle nicht, spart das alle Encoder-Versuche.
        if !works(&format!("{} -frames:v 1 -f null -", input.args), cancelled)? {
            continue;
        }
        for video in variants(input, settings.encoder, settings.codec, size) {
            if test(&video)? {
                // Ein Ersatz wird nicht gemerkt, sonst bliebe es nach einem einzelnen Aussetzer bei CPU oder H.264.
                if video.codec == settings.codec && (video.encoder != Encoder::Cpu || settings.encoder == Encoder::Cpu) {
                    known.retain(|label| !label.starts_with(input.label));
                    known.push(video.label.clone());
                }
                return Ok(video);
            }
        }
    }
    Err(DetectError::NothingWorks)
}

/// Neuere ffmpeg-Versionen halten einen Eingang an, der dem anderen mehr als 0,1 s voraus ist. Beim Bild
/// gingen so Bilder verloren. Es läuft deshalb intern hinterher, `setts` rückt es am Ende wieder gerade.
const LEAD: f64 = 0.2;

/// Startet die Aufnahme. Ton kommt über stdin, der fertige TS-Strom über stdout.
/// Liefert auch den Nullpunkt der Zeitstempel. Bilder tragen die Uhrzeit, Ton zählt Samples ab dort,
/// so bleibt beides synchron, auch wenn eine Seite pausiert. Der Ton muss dieselbe Uhr benutzen: Stellt Windows
/// sie nach, wäre das Bild sonst voraus, und ffmpeg hielte es dauerhaft an.
pub fn spawn(video: &Video, settings: &Settings, height: u32) -> io::Result<(Child, SystemTime)> {
    let kbit = settings.kbit(height, video.codec);
    let tracks: &[&str] = if settings.audio.separate { &["mix", "game", "mic", "discord"] } else { &["mix"] };
    // -xerror: ohne Bild, etwa nach dem Sperrbildschirm, soll ffmpeg enden statt nur Ton aufzunehmen.
    let mut args = format!(
        "-xerror -copyts {} {} {} ",
        if video.steady { "-use_wallclock_as_timestamps 1" } else { "" },
        video.input,
        crate::audio::FFMPEG_INPUT
    );
    let mut graph = format!("[1:a]aresample=async=1,asplit={}", tracks.len());
    for name in tracks {
        graph += &format!("[{name}_in]");
    }
    for (i, name) in tracks.iter().enumerate() {
        graph += &format!(";[{name}_in]pan=stereo|c0=c{}|c1=c{}[{name}]", 2 * i, 2 * i + 1);
    }
    args += &format!("-filter_complex {graph} -map 0:v ");
    for name in tracks {
        args += &format!("-map [{name}] ");
    }
    let start = SystemTime::now();
    let epoch = start.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64();
    let zero = epoch + LEAD;
    let zero = if video.steady {
        format!("setpts=PTS-{zero:.6}/TB,trim=start=0")
    } else {
        // `-r` am Eingang verwirft die Zeitstempel der Quelle.
        format!("settb=1/1000000,setpts=(time(0)-{zero:.6})/TB,trim=start=0")
    };
    let sync = if video.steady { format!("-fps_mode cfr -r {}", settings.fps) } else { "-fps_mode vfr".into() };
    args += &format!(
        "{} -b:v {kbit}k -maxrate {kbit}k -bufsize {kbit}k -g {} -force_key_frames expr:isnan(prev_forced_t)+gte(t,prev_forced_t+1) -bf 0 {sync} \
         -bsf:v setts=ts=TS+{LEAD}/TB,dump_extra -c:a aac -b:a 160k -max_interleave_delta 1000000 -flush_packets 1 -thread_queue_size 512 -f mpegts pipe:1",
        if video.output.contains("-vf ") {
            video.output.replace("-vf ", &format!("-vf {zero},"))
        } else {
            format!("-vf {zero} {}", video.output)
        },
        settings.fps * 2,
    );
    let mut cmd = ffmpeg(&args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Sonst kommt ffmpeg zu spät dran, wenn das Spiel die CPU auslastet.
        cmd.creation_flags(CREATE_NO_WINDOW | windows_sys::Win32::System::Threading::ABOVE_NORMAL_PRIORITY_CLASS);
    }
    let child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    Ok((child, start))
}

/// Gibt jedes TS-Paket weiter, bis `sink` `false` liefert oder ffmpeg endet.
///
/// Ein eigener Thread leert ffmpegs Ausgabe. Hält `sink` einmal auf, etwa an einer Sperre oder der Festplatte,
/// bliebe ffmpeg sonst stehen, und im Clip fehlten Bilder. Höchstens rund 100 MB stauen sich so.
pub fn read_packets(mut out: impl Read + Send + 'static, mut sink: impl FnMut(&[u8; PACKET]) -> bool) -> io::Result<()> {
    let (send, receive) = std::sync::mpsc::sync_channel(4096);
    let reader = std::thread::spawn(move || -> io::Result<()> {
        let mut buffer = [0; PACKET * 128];
        loop {
            let n = out.read(&mut buffer)?;
            if n == 0 || send.send(buffer[..n].to_vec()).is_err() {
                return Ok(());
            }
        }
    });
    let mut rest = Vec::new();
    for chunk in receive {
        rest.extend(chunk);
        let (packets, _) = rest.as_chunks::<PACKET>();
        if !packets.iter().all(&mut sink) {
            return Ok(());
        }
        rest.drain(..rest.len() / PACKET * PACKET);
    }
    reader.join().unwrap_or(Ok(()))?;
    Err(io::ErrorKind::UnexpectedEof.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_even_and_never_upscaled() {
        let rect = |w, h| Rect { x: 0, y: 0, w, h };
        assert_eq!(output_size(rect(2560, 1440), 1080), (1920, 1080));
        assert_eq!(output_size(rect(1920, 1080), 1440), (1920, 1080));
        assert_eq!(output_size(rect(3440, 1440), 720), (1720, 720));
        assert_eq!(output_size(rect(1367, 769), 0), (1366, 768));
    }

    #[test]
    fn chosen_encoder_falls_back_to_cpu_only() {
        let input = Input { label: "gfx", args: String::new(), gpu: true, scale: false, steady: false };
        let kinds = |e| variants(&input, e, Codec::H264, (1920, 1080)).iter().map(|v| v.encoder).collect::<Vec<_>>();
        assert_eq!(kinds(Encoder::Amf), [Encoder::Amf, Encoder::Amf, Encoder::Cpu]);
        assert_eq!(kinds(Encoder::Cpu), [Encoder::Cpu]);
        assert_eq!(kinds(Encoder::Auto)[..3], HARDWARE);
        let hevc: Vec<_> = variants(&input, Encoder::Nvenc, Codec::Hevc, (1920, 1080)).iter().map(|v| (v.encoder, v.codec)).collect();
        let (gpu, cpu) = (Encoder::Nvenc, Encoder::Cpu);
        let h264 = Codec::H264;
        assert_eq!(hevc, [(gpu, Codec::Hevc), (gpu, Codec::Hevc), (gpu, h264), (gpu, h264), (cpu, h264)]);
    }

    /// Hält die Verarbeitung an, darf ffmpeg davon nichts merken.
    #[test]
    fn slow_sink_never_stops_reading() {
        struct Source(u32, std::sync::mpsc::Sender<Instant>);
        impl Read for Source {
            fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
                self.0 += 1;
                if self.0 > 200 {
                    let _ = self.1.send(Instant::now());
                    return Ok(0);
                }
                // Krumme Stücke, wie sie aus einer Leitung kommen
                buffer[..PACKET / 2].fill(self.0 as u8);
                Ok(PACKET / 2)
            }
        }
        let (send, read_all) = std::sync::mpsc::channel();
        let (start, mut packets) = (Instant::now(), 0);
        let _ = read_packets(Source(0, send), |packet| {
            packets += 1;
            assert_eq!((packet[0], packet[PACKET - 1]), (packets * 2 - 1, packets * 2));
            if packets == 1 {
                std::thread::sleep(Duration::from_millis(400));
            }
            true
        });
        assert_eq!(packets, 100);
        assert!(read_all.recv().unwrap() - start < Duration::from_millis(200));
    }

    #[test]
    fn suggestion_fits_monitor_and_speed() {
        assert_eq!(suggest(1440, 240, |_| 400.0), (0, 120));
        assert_eq!(suggest(1440, 143, |_| 400.0), (0, 72));
        assert_eq!(suggest(1440, 144, |_| 400.0), (0, 72));
        assert_eq!(suggest(1080, 165, |_| 400.0), (0, 55));
        assert_eq!(suggest(1080, 59, |_| 400.0), (0, 60));
        assert_eq!(suggest(1440, 120, |_| 100.0), (0, 60));
        assert_eq!(suggest(1440, 60, |h| if h > 720 { 80.0 } else { 150.0 }), (720, 60));
        assert_eq!(suggest(1080, 60, |_| 20.0), (720, 30));
        assert_eq!(suggest(1080, 0, |_| 400.0), (0, 60));
    }

    /// Nimmt wirklich auf, mit dem ffmpeg dieses Rechners. Das Bild steht zwischendurch zwei Sekunden still.
    #[test]
    fn records_picture_and_all_tracks_in_sync() {
        use crate::settings::Sound;
        use std::sync::{Arc, Mutex};
        let settings = Settings { fps: 30, ..Settings::default() };
        let run = |steady: bool, codec: Codec, source: &str| {
            let video = Video {
                label: String::new(),
                input: format!("{} -f lavfi -i {source}", if steady { "" } else { "-r 30" }),
                output: match codec {
                    Codec::H264 => format!("-vf format=yuv420p {}", encoder_args(Encoder::Cpu, codec)),
                    // Hier fehlt die Grafikkarte, für den Weg durch den Puffer ist der Encoder egal.
                    Codec::Hevc => "-vf format=yuv420p -c:v libx265 -preset ultrafast -tune zerolatency -x265-params log-level=error".into(),
                },
                steady,
                encoder: Encoder::Cpu,
                codec,
            };
            let (mut child, start) = spawn(&video, &settings, 180).unwrap();
            let _hub = crate::audio::Hub::start(start, None, &Arc::new(Mutex::new(settings.clone())), &std::sync::mpsc::channel().0, child.stdin.take().unwrap());
            let mut ring = crate::ring::Ring::new(Duration::from_secs(60));
            let _ = read_packets(child.stdout.take().unwrap(), |packet| {
                ring.push(packet);
                start.elapsed().is_ok_and(|t| t < Duration::from_secs(6))
            });
            let _ = child.kill();
            let _ = child.wait();
            let file = std::env::temp_dir().join(format!("clipper-aufnahme-{}-{steady}-{codec:?}.mp4", std::process::id()));
            crate::clips::write_clip(&ring.snapshot(Duration::MAX).unwrap(), Sound::All, &file).unwrap();
            let info = crate::edit::info(&file).unwrap();
            assert_eq!(info.audio_tracks, 4);
            let head = String::from_utf8_lossy(&std::fs::read(&file).unwrap()).contains(if codec == Codec::Hevc { "hvc1" } else { "avc1" });
            assert!(head, "falsche Kennung für {codec:?}");
            for sound in [Sound::Game, Sound::Voice] {
                let part = file.with_extension("ton.mp4");
                crate::clips::write_clip(&ring.snapshot(Duration::MAX).unwrap(), sound, &part).unwrap();
                let ton = crate::edit::info(&part).unwrap();
                assert!(ton.audio_tracks == 1 && (ton.seconds - info.seconds).abs() < 0.2, "{sound:?}: {ton:?}");
                let _ = std::fs::remove_file(part);
            }
            let null = ffmpeg("-stats -i").arg(&file).args(["-map", "0:v", "-fps_mode", "passthrough", "-f", "null", "-"]).output().unwrap();
            let text = String::from_utf8_lossy(&null.stderr).to_string();
            let frames: f64 = text.rsplit("frame=").next().and_then(|t| t.split_whitespace().next()?.parse().ok()).unwrap();
            let expected = (info.seconds - if steady { 0.0 } else { 2.0 }) * 30.0;
            assert!(frames > expected * 0.85 && frames < expected * 1.1, "{frames} von {expected} Bildern");
            for track in 0..4 {
                let pcm = ffmpeg("-i").arg(&file).args(["-map", &format!("0:a:{track}"), "-f", "s16le", "-"]).output().unwrap();
                let seconds = pcm.stdout.len() as f64 / (RATE * 4) as f64;
                assert!((seconds - info.seconds).abs() < 0.6 && seconds > 3.5, "Spur {track}: {seconds} von {info:?}");
            }
            let _ = std::fs::remove_file(file);
        };
        use crate::audio::RATE;
        run(true, Codec::H264, "testsrc2=s=320x180:r=30,realtime");
        run(true, Codec::Hevc, "testsrc2=s=320x180:r=30,realtime");
        run(false, Codec::H264, "testsrc2=s=320x180:r=48,realtime,select=lt(t\\,1)+gt(t\\,3)");
    }
}
