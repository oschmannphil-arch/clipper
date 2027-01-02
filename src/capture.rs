//! Startet ffmpeg zum Aufnehmen und sucht die schnellste Variante, die auf diesem PC läuft.
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::ring::PACKET;
use crate::settings::{Encoder, Settings};
use crate::sources::{Grab, Rect, Target};

static LOG: OnceLock<File> = OnceLock::new();

/// Ohne Konsolenfenster ist diese Datei der einzige Ort, an dem ffmpegs Fehler landen.
pub fn open_log(file: &Path) {
    let _ = std::fs::create_dir_all(file.parent().unwrap());
    let before = std::fs::read_to_string(file).unwrap_or_default();
    if let Ok(file) = File::create(file) {
        let _ = LOG.set(file);
    }
    // Nach einem Absturz startet man clipper neu, der Grund soll dann noch da stehen.
    before.lines().rev().filter(|line| line.contains("Absturz") && !line.contains("Davor")).take(3).for_each(|line| log(&format!("Davor: {line}")));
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
    let ok = ends_well(&mut child, cancelled);
    log(&format!("{} {args}", if ok { "geht:      " } else { "geht nicht:" }));
    Ok(ok)
}

fn ends_well(child: &mut Child, cancelled: &dyn Fn() -> bool) -> bool {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if !cancelled() && start.elapsed() < Duration::from_secs(8) => {
                std::thread::sleep(Duration::from_millis(20))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

/// Kleines graues Bild, das für einen Vergleich reicht. `area` mittelt, so bleibt vom Mauszeiger fast nichts.
pub const THUMB: &str = "scale=64:36:flags=area -f rawvideo -pix_fmt gray pipe:1";

/// Der langsame, aber immer verfügbare Weg, einen Teil des Bildschirms aufzunehmen.
fn desktop(Rect { x, y, w, h }: Rect, fps: u32) -> String {
    if cfg!(windows) {
        return format!("-f gdigrab -framerate {fps} -offset_x {x} -offset_y {y} -video_size {w}x{h} -i desktop");
    }
    let display = std::env::var("DISPLAY").unwrap_or(":0".into());
    format!("-f x11grab -framerate {fps} -video_size {w}x{h} -i {display}+{x},{y}")
}

pub enum DetectError {
    NoFfmpeg,
    NothingWorks,
}

/// Eine Aufnahme-Variante: ffmpeg-Argumente für Bildquelle und Encoder.
#[derive(Clone)]
pub struct Video {
    pub label: String,
    pub way: &'static str,
    input: String,
    output: String,
    /// Aufnahmen von der Grafikkarte liefern nur neue Bilder. Fehlende aufzufüllen gäbe nach einer
    /// Pause einen Stau, also behalten ihre Bilder den eigenen Zeitpunkt.
    pub steady: bool,
    pub encoder: Encoder,
}

impl Video {
    pub fn slow(&self) -> bool {
        cfg!(windows) && self.way == SLOW
    }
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
    let scale = size != (target.rect.w, target.rect.h);
    let screen = Input { label: SLOW, args: desktop(target.rect, fps), gpu: false, scale, steady: true };
    if cfg!(windows) { windows_inputs(target, size, fps, screen) } else { vec![screen] }
}

fn windows_inputs(target: &Target, size: (u32, u32), fps: u32, gdi: Input) -> Vec<Input> {
    let scale = gdi.scale;
    // Verlangt man so viele Bilder, wie der Monitor Hertz hat, liefert Windows oft nur die Hälfte.
    // Deshalb doppelt so viele, `-fps_mode vfr` behält davon höchstens `-r`.
    let gfx = |label, source: String| Input {
        label,
        args: format!(
            "-r {fps} -f lavfi -i gfxcapture={source}:max_framerate={}:width={}:height={}:resize_mode=scale_aspect",
            fps * 2, size.0, size.1
        ),
        gpu: true,
        scale: false,
        steady: false,
    };
    let (handle, primary, cut) = match target.grab {
        // Nie mit GDI: Das zeigt bei fast allen Spielen dauerhaft, was vor ihrem ersten Bild im Fenster war.
        Grab::Window { handle } => return vec![gfx(WINDOW, format!("hwnd={handle}"))],
        Grab::Exclusive => return Vec::new(),
        Grab::Screen { handle, primary } => (handle, primary, None),
        Grab::Area { handle, primary, crop } => (handle, primary, Some(crop)),
    };
    let edges = cut.map(|[left, top, right, bottom]| format!(":crop_left={left}:crop_top={top}:crop_right={right}:crop_bottom={bottom}"));
    let mut list = vec![gfx("gfx", format!("hmonitor={handle}{}", edges.unwrap_or_default()))];
    if primary {
        // ddagrab schläft zwischen den Bildern, unter Windows bis zu 16 ms zu lang. Mehr als verlangt gleicht das aus, und
        // `dup_frames=0` wartet auf ein neues Bild. Bei 500 kopiert es aber jedes Bild des Monitors zweimal, bei 360 Hz
        // also 700 Mal pro Sekunde, und das lastet die Grafikkarte neben dem Spiel aus. Über 60 geht es nicht ohne.
        let rate = if fps > 60 { 500 } else { fps * 5 / 2 };
        // shortcut: Steht auf dem Bildschirm alles still, bleiben das letzte Bild und der Ton danach bis zur nächsten Änderung in ffmpeg.
        let part = cut.map(|[x, y, ..]| format!(":offset_x={x}:offset_y={y}:video_size={}x{}", target.rect.w, target.rect.h));
        let args = format!("-r {fps} -f lavfi -i ddagrab=framerate={rate}:dup_frames=0{}", part.unwrap_or_default());
        let dda = Input { label: "dda", args, gpu: true, scale, steady: false };
        // gfxcapture verkleinert gleich selbst, malt unter Windows 10 aber einen gelben Rahmen.
        list.insert(usize::from(scale || crate::sources::BORDERLESS_WINDOW_CAPTURE()), dda);
    }
    list.push(gdi);
    list
}

/// Aufnahme nur des Fensters, auch wenn etwas davor liegt.
pub const WINDOW: &str = "fenster";
/// Der langsame Weg. Bei 1080p schafft er keine 30 Bilder pro Sekunde, den Rest füllen Kopien auf.
pub const SLOW: &str = "gdi";

/// Auf welchen Wegen sich `target` aufnehmen lässt, der beste zuerst.
pub fn ways(target: &Target) -> Vec<&'static str> {
    inputs(target, output_size(target.rect, 0), 60).iter().map(|input| input.label).collect()
}

fn encoder_args(encoder: Encoder) -> &'static str {
    match encoder {
        Encoder::Nvenc => "-c:v h264_nvenc -preset p4 -forced-idr 1",
        Encoder::Amf => "-c:v h264_amf -usage lowlatency_high_quality -forced_idr 1",
        Encoder::Qsv => "-c:v h264_qsv -preset fast -forced_idr 1",
        // Ohne Vorausschau und mit wenigen Threads: 130 statt 450 MB auf einem PC mit 12 Kernen.
        Encoder::Cpu | Encoder::Auto => "-c:v libx264 -preset superfast -tune zerolatency -threads 4",
    }
}

const HARDWARE: [Encoder; 3] = [Encoder::Nvenc, Encoder::Amf, Encoder::Qsv];

/// Alle Varianten für eine Bildquelle, die schnellste zuerst.
fn variants(input: &Input, chosen: Encoder, (w, h): (u32, u32)) -> Vec<Video> {
    let encoders = match chosen {
        Encoder::Auto => vec![Encoder::Nvenc, Encoder::Amf, Encoder::Qsv, Encoder::Cpu],
        Encoder::Cpu => vec![Encoder::Cpu],
        // Läuft der gewünschte Encoder nicht, ist eine Aufnahme mit der CPU besser als keine.
        hardware => vec![hardware, Encoder::Cpu],
    };
    let mut list = Vec::new();
    let mut add = |encoder: Encoder, path: &str, filter: String| {
        list.push(Video {
            label: format!("{}/{encoder:?}/{path}", input.label),
            way: input.label,
            input: input.args.clone(),
            output: format!("{filter} {}", encoder_args(encoder)),
            steady: input.steady,
            encoder,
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

/// Encoder, die auf der Grafikkarte dieses PCs laufen.
pub fn hardware() -> Vec<Encoder> {
    let test = |e: &Encoder| {
        let args = format!("-f lavfi -i color=s=640x360 -frames:v 3 -vf format=nv12 {} -f null -", encoder_args(*e));
        works(&args, &|| false).unwrap_or(false)
    };
    HARDWARE.into_iter().filter(test).collect()
}

/// Bilder pro Sekunde, die der Encoder schafft, 0 wenn es viel zu wenige sind. Der Puffer läuft dabei weiter,
/// das Ergebnis ist also das, was zusätzlich noch geht.
pub fn speed(encoder: Encoder, (w, h): (u32, u32), cancelled: &dyn Fn() -> bool) -> f64 {
    let time = |frames: u32| {
        let start = Instant::now();
        // Wenige fertige Bilder in Schleife, sonst misst man das Malen statt das Kodieren.
        let source = format!("testsrc2=s={w}x{h}:r=60,format=nv12,loop=loop=-1:size=6");
        let args = format!("-f lavfi -i {source} -frames:v {frames} {} -b:v 20M -f null -", encoder_args(encoder));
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
/// kostet einen halben Augenblick und nach jedem Spielstart wird neu gesucht. Was in `skip` steht, kam schon einmal falsch an.
/// Den langsamen Weg gibt es nur mit `slow` oder wenn kein anderer übrig ist: Oft klappt es einen Moment später wieder schnell.
pub fn detect(settings: &Settings, target: &Target, known: &mut Vec<String>, skip: &[&str], slow: bool, cancelled: &dyn Fn() -> bool) -> Result<Video, DetectError> {
    let size = output_size(target.rect, settings.resolution);
    let test = |v: &Video| {
        let frames = if v.steady { 3 } else { 1 };
        works(&format!("{} {} -frames:v {frames} -f null -", v.input, v.output), cancelled)
    };
    let mut inputs = inputs(target, size, settings.fps);
    // Ragt ein Fenster inzwischen über den Rand, bleibt nur der Weg, der schon einmal falsch war.
    if inputs.iter().any(|input| !skip.contains(&input.label)) {
        inputs.retain(|input| !skip.contains(&input.label));
    }
    if !slow && inputs.len() > 1 {
        inputs.retain(|input| input.label != SLOW);
    }

    let all = inputs.iter().flat_map(|i| variants(i, settings.encoder, size));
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
        for video in variants(input, settings.encoder, size) {
            if test(&video)? {
                // Ein Ersatz wird nicht gemerkt, sonst bliebe es nach einem einzelnen Aussetzer bei der CPU oder bei GDI.
                if input.gpu && (video.encoder != Encoder::Cpu || settings.encoder == Encoder::Cpu) {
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
    let kbit = settings.kbit(height);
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
    args += &format!(
        "{} -g {} -force_key_frames expr:isnan(prev_forced_t)+gte(t,prev_forced_t+1) \
         -bsf:v setts=ts=TS+{LEAD}/TB,dump_extra -c:a aac -b:a 160k -max_interleave_delta 1000000 -flush_packets 1 -thread_queue_size 512 -f mpegts pipe:1",
        encoding(video, &video.output, settings.fps, kbit, start),
        settings.fps * 2,
    );
    let child = beside_game(&args, video.encoder).stdin(Stdio::piped()).spawn()?;
    Ok((child, start))
}

/// Filter, Encoder und Bitrate. `output` fehlt, wenn nur die Bildquelle gemessen wird.
fn encoding(video: &Video, output: &str, fps: u32, kbit: u32, start: SystemTime) -> String {
    let zero = start.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64() + LEAD;
    let zero = if video.steady {
        format!("setpts=PTS-{zero:.6}/TB,trim=start=0")
    } else {
        // `-r` am Eingang verwirft die Zeitstempel der Quelle.
        format!("settb=1/1000000,setpts=(time(0)-{zero:.6})/TB,trim=start=0")
    };
    let output = if output.contains("-vf ") { output.replace("-vf ", &format!("-vf {zero},")) } else { format!("-vf {zero} {output}") };
    let sync = if video.steady { format!("-fps_mode cfr -r {fps}") } else { "-fps_mode vfr".into() };
    format!("{output} -b:v {kbit}k -maxrate {kbit}k -bufsize {kbit}k -bf 0 {sync}")
}

fn beside_game(args: &str, #[allow(unused)] encoder: Encoder) -> Command {
    let mut cmd = ffmpeg(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::{ABOVE_NORMAL_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS};
        // Mit der Grafikkarte braucht ffmpeg wenig CPU, käme neben einem Spiel aber zu spät dran.
        // Rechnet die CPU selbst, nähme der Vorrang dem Spiel Bilder weg.
        let priority = if encoder == Encoder::Cpu { NORMAL_PRIORITY_CLASS } else { ABOVE_NORMAL_PRIORITY_CLASS };
        cmd.creation_flags(CREATE_NO_WINDOW | priority);
    }
    cmd.stdout(Stdio::piped());
    cmd
}

/// Alle schnellen Varianten für `target` mit diesem Encoder.
pub fn fast(settings: &Settings, target: &Target, encoder: Encoder) -> Vec<Video> {
    let size = output_size(target.rect, settings.resolution);
    let inputs = inputs(target, size, settings.fps);
    inputs.iter().filter(|input| input.label != SLOW).flat_map(|input| variants(input, encoder, size)).filter(|video| video.encoder == encoder).collect()
}

/// Bilder pro Sekunde, einmal von der Probe und einmal von der Aufnahme, die in denselben Sekunden daneben lief.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    pub own: f64,
    pub beside: f64,
}

/// Was `video` neben allem schafft, was gerade läuft, ohne `encode` nur seine Bildquelle. 0, wenn nichts kommt.
/// `recorded` zählt die Bilder der laufenden Aufnahme.
pub fn pace(video: &Video, settings: &Settings, height: u32, encode: bool, recorded: &dyn Fn() -> u32, over: &dyn Fn() -> bool) -> Pace {
    let nothing = Pace { own: 0.0, beside: 0.0 };
    let output = encoding(video, if encode { &video.output } else { "" }, settings.fps, settings.kbit(height), SystemTime::now());
    // `-t`: Wird clipper mittendrin beendet, hört auch das hier von selbst auf.
    let args = format!("-copyts {} {output} -nostats -stats_period 0.2 -progress pipe:1 -t 10 -f null -", video.input);
    let Ok(mut child) = beside_game(&args, video.encoder).spawn() else { return nothing };
    let out = child.stdout.take().unwrap();
    let (send, frames) = channel();
    std::thread::spawn(move || {
        for line in io::BufRead::lines(io::BufReader::new(out)).map_while(Result::ok) {
            if let Some(frame) = line.strip_prefix("frame=").and_then(|n| n.trim().parse::<u32>().ok()).filter(|n| *n > 0) {
                let _ = send.send((Instant::now(), frame));
            }
        }
    });
    let (begun, mut first, mut last) = (Instant::now(), None, None);
    while !over() && begun.elapsed() < Duration::from_secs(10) {
        let (at, frame) = match frames.recv_timeout(Duration::from_millis(200)) {
            Ok(frame) => frame,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        #[cfg(windows)]
        if last.is_none() {
            prefer(&child);
        }
        let beside = recorded();
        last = Some((at, frame, beside));
        // Der Anlauf zählt nicht mit.
        let (since, ..) = *first.get_or_insert((at + Duration::from_secs(1), frame, beside));
        if at < since {
            first = Some((since, frame, beside));
        } else if at - since > Duration::from_secs(3) {
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    match (first, last) {
        (Some((since, before, recorded)), Some((at, frame, beside))) if at > since + Duration::from_secs(2) => {
            let rate = |frames: u32| frames as f64 / (at - since).as_secs_f64();
            Pace { own: rate(frame - before), beside: rate(beside.wrapping_sub(recorded)) }
        }
        _ => nothing,
    }
}

/// Lastet ein Spiel die Grafikkarte aus, kommt die Aufnahme sonst zu spät dran, und im Clip fehlen Bilder.
/// Windows erlaubt das erst, wenn `child` die Grafikkarte schon benutzt. Nicht „Echtzeit“: Daran stürzen manche Treiber ab.
#[cfg(windows)]
pub fn prefer(child: &impl std::os::windows::io::AsRawHandle) -> bool {
    use windows_sys::Wdk::Graphics::Direct3D::{D3DKMT_SCHEDULINGPRIORITYCLASS_HIGH, D3DKMTSetProcessSchedulingPriorityClass};
    unsafe { D3DKMTSetProcessSchedulingPriorityClass(child.as_raw_handle(), D3DKMT_SCHEDULINGPRIORITYCLASS_HIGH) == 0 }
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

    /// Der langsame Weg kommt immer zuletzt, und jeder andere nur einmal.
    #[test]
    fn every_display_has_a_fast_way() {
        let rect = Rect { x: 2660, y: 0, w: 1280, h: 720 };
        let list = |grab| {
            let target = Target { grab, rect, pid: Some(7), game: None };
            let gdi = Input { label: SLOW, args: String::new(), gpu: false, scale: false, steady: true };
            windows_inputs(&target, (1280, 720), 60, gdi).into_iter().map(|input| (input.label, input.args)).collect::<Vec<_>>()
        };
        let labels = |grab| list(grab).iter().map(|(label, _)| *label).collect::<Vec<_>>();
        assert_eq!(labels(Grab::Window { handle: 5 }), [WINDOW]);
        assert_eq!(labels(Grab::Screen { handle: 2, primary: false }), ["gfx", SLOW]);
        assert_eq!(labels(Grab::Screen { handle: 1, primary: true }), ["gfx", "dda", SLOW]);
        // Ein Fenster auf dem zweiten Bildschirm: ausgeschnitten statt langsam.
        let crop = [100, 100, 540, 260];
        let second = list(Grab::Area { handle: 2, primary: false, crop });
        assert_eq!((second[0].0, second[1].0), ("gfx", SLOW));
        assert!(second[0].1.contains("hmonitor=2:crop_left=100:crop_top=100:crop_right=540:crop_bottom=260:max_framerate=120:width=1280:height=720"), "{}", second[0].1);
        assert!(list(Grab::Area { handle: 1, primary: true, crop })[1].1.ends_with("ddagrab=framerate=150:dup_frames=0:offset_x=100:offset_y=100:video_size=1280x720"));
    }

    #[test]
    fn chosen_encoder_falls_back_to_cpu_only() {
        let input = Input { label: "gfx", args: String::new(), gpu: true, scale: false, steady: false };
        let kinds = |e| variants(&input, e, (1920, 1080)).iter().map(|v| v.encoder).collect::<Vec<_>>();
        assert_eq!(kinds(Encoder::Amf), [Encoder::Amf, Encoder::Amf, Encoder::Cpu]);
        assert_eq!(kinds(Encoder::Cpu), [Encoder::Cpu]);
        assert_eq!(kinds(Encoder::Auto)[..3], HARDWARE);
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

    /// Findet heraus, ob die Quelle oder der Rest zu wenige Bilder schafft.
    #[test]
    fn pace_tells_slow_source_from_slow_encoding() {
        let pace = |rate: u32, filter: &str, encode: bool| {
            let video = Video {
                label: String::new(),
                way: "",
                input: format!("-r 30 -f lavfi -i testsrc2=s=320x180:r={rate},realtime"),
                output: format!("-vf {filter}format=yuv420p {}", encoder_args(Encoder::Cpu)),
                steady: false,
                encoder: Encoder::Cpu,
            };
            // Die Aufnahme daneben liefert gleichmäßig 20 Bilder.
            let start = Instant::now();
            super::pace(&video, &Settings { fps: 30, ..Settings::default() }, 180, encode, &|| (start.elapsed().as_secs_f64() * 20.0) as u32, &|| false)
        };
        std::thread::scope(|scope| {
            for (rate, filter, encode, expected) in [(60, "", true, 30.0), (60, "fps=10,", true, 10.0), (60, "fps=10,", false, 30.0), (12, "", false, 12.0)] {
                let pace = &pace;
                scope.spawn(move || {
                    let found = pace(rate, filter, encode);
                    let near = |value: f64, expected: f64| (value - expected).abs() < 0.15 * expected;
                    assert!(near(found.own, expected) && near(found.beside, 20.0), "{found:?} statt {expected} bei {rate} {filter} {encode}");
                });
            }
        });
    }

    /// Nimmt wirklich auf, mit dem ffmpeg dieses Rechners. Das Bild steht zwischendurch zwei Sekunden still.
    #[test]
    fn records_picture_and_all_tracks_in_sync() {
        use crate::settings::Sound;
        use std::sync::{Arc, Mutex};
        let settings = Settings { fps: 30, ..Settings::default() };
        let run = |steady: bool, source: &str| {
            let video = Video {
                label: String::new(),
                way: "",
                input: format!("{} -f lavfi -i {source}", if steady { "" } else { "-r 30" }),
                output: format!("-vf format=yuv420p {}", encoder_args(Encoder::Cpu)),
                steady,
                encoder: Encoder::Cpu,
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
            let file = std::env::temp_dir().join(format!("clipper-aufnahme-{}-{steady}.mp4", std::process::id()));
            crate::clips::write_clip(&ring.snapshot(Duration::MAX).unwrap(), Sound::All, &file).unwrap();
            let info = crate::edit::info(&file).unwrap();
            assert_eq!(info.audio_tracks, 4);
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
        run(true, "testsrc2=s=320x180:r=30,realtime");
        run(false, "testsrc2=s=320x180:r=48,realtime,select=lt(t\\,1)+gt(t\\,3)");
    }
}
