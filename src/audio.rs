//! Mischt Spiel, Mikrofon und Discord und schickt alles als einen 8-Kanal-Strom an ffmpeg:
//! Mix, Spiel, Mikrofon, Discord, je zweikanalig. Ein gemeinsamer Strom hält die Spuren synchron.
use std::collections::VecDeque;
use std::io::Write;
use std::process::ChildStdin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use crate::moments::{Ear, OUTBURSTS, Report, outburst};
use crate::settings::{Audio, Settings};

pub const RATE: usize = 48_000;
/// WAV statt nackter Zahlen: Für rohes PCM vergibt ffmpeg ab 8.1 keine Zeitstempel mehr.
pub const FFMPEG_INPUT: &str = "-f wav -ignore_length 1 -max_size 4096 -i pipe:0";

/// WAV-Kopf für acht Kanäle Float mit offener Länge.
fn wav_header() -> Vec<u8> {
    let mut header = b"RIFF\xff\xff\xff\xffWAVEfmt ".to_vec();
    let bytes_per_second = RATE as u32 * 32;
    header.extend(40u32.to_le_bytes());
    for value in [0xfffe, 8] {
        header.extend(u16::to_le_bytes(value));
    }
    header.extend((RATE as u32).to_le_bytes());
    header.extend(bytes_per_second.to_le_bytes());
    for value in [32, 32, 22, 32] {
        header.extend(u16::to_le_bytes(value));
    }
    header.extend(0x63fu32.to_le_bytes()); // Lautsprecher 7.1
    header.extend(b"\x03\0\0\0\0\0\x10\0\x80\0\0\xaa\0\x38\x9b\x71"); // IEEE Float
    header.extend(b"data\xff\xff\xff\xff");
    header
}

type Frame = [f32; 2];

fn frames(bytes: &[u8]) -> Vec<Frame> {
    let samples = |[a, b, c, d, e, f, g, h]: &[u8; 8]| [[*a, *b, *c, *d], [*e, *f, *g, *h]].map(f32::from_le_bytes);
    bytes.as_chunks().0.iter().map(samples).collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Slot {
    Game,
    Mic,
    Discord,
}

#[derive(Default)]
struct Queue {
    frames: VecDeque<Frame>,
    /// Erst mit etwas Vorrat loslegen, sonst knackt es bei jeder kleinen Verspätung.
    primed: bool,
}

const CUSHION: usize = RATE / 50;
const MAX_LAG: usize = RATE / 10;
/// Steht das Bild eines Fensters still, wartet ffmpeg und der Ton staut sich hier.
const QUEUE_MAX: usize = 60 * RATE;

impl Queue {
    fn push(&mut self, frames: &[Frame]) {
        self.frames.extend(frames);
        let excess = self.frames.len().saturating_sub(QUEUE_MAX);
        self.frames.drain(..excess);
    }

    /// Genau `count` Frames, fehlende als Stille: Windows liefert nichts, wenn nichts spielt.
    /// `behind` ist der ganze Rückstand zur Uhr. Was darüber hinaus wartet, kam zu viel und fliegt raus.
    fn take(&mut self, count: usize, behind: usize) -> Vec<Frame> {
        let excess = self.frames.len().saturating_sub(behind + MAX_LAG);
        self.frames.drain(..excess);
        if self.frames.capacity() > 8 * RATE && self.frames.len() < RATE {
            self.frames.shrink_to(RATE);
        }
        self.primed |= self.frames.len() >= count + CUSHION;
        if !self.primed {
            return vec![[0.0; 2]; count];
        }
        let have = count.min(self.frames.len());
        self.primed = have == count;
        let mut out: Vec<Frame> = self.frames.drain(..have).collect();
        out.resize(count, [0.0; 2]);
        out
    }
}

fn mix(tracks: [Vec<Frame>; 3], volumes: [f32; 3]) -> Vec<f32> {
    let [game, mic, discord] = &tracks;
    let mut out = Vec::with_capacity(game.len() * 8);
    for ((g, m), d) in game.iter().zip(mic).zip(discord) {
        let at = |frame: &Frame, slot: usize, side: usize| frame[side] * volumes[slot];
        for side in 0..2 {
            out.push((at(g, 0, side) + at(m, 1, side) + at(d, 2, side)).clamp(-1.0, 1.0));
        }
        for (slot, frame) in [g, m, d].into_iter().enumerate() {
            out.extend([at(frame, slot, 0), at(frame, slot, 1)]);
        }
    }
    out
}

/// Läuft, solange der Wert lebt.
pub struct Hub {
    stop: Arc<AtomicBool>,
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Hub {
    /// `start` ist der Nullpunkt der Aufnahme, auf den sich auch die Zeitstempel der Bilder beziehen.
    pub fn start(start: SystemTime, pid: Option<u32>, settings: &Arc<Mutex<Settings>>, reports: &Sender<Report>, pipe: ChildStdin) -> Hub {
        let stop = Arc::new(AtomicBool::new(false));
        let queues = [Slot::Game, Slot::Mic, Slot::Discord].map(|slot| {
            let queue = Arc::new(Mutex::new(Queue::default()));
            let (settings, queue_in, stop) = (settings.clone(), queue.clone(), stop.clone());
            std::thread::spawn(move || run_slot(slot, pid, &settings, &queue_in, &stop));
            queue
        });
        let (settings, reports, stopped) = (settings.clone(), reports.clone(), stop.clone());
        std::thread::spawn(move || feed(pipe, start, &queues, &settings, &reports, &stopped));
        Hub { stop }
    }
}

/// Schreibt im Takt der Uhr, egal ob und wie viel Ton gerade ankommt. Die Zahl der geschriebenen Samples
/// ist damit zugleich die Uhrzeit, auch wenn ffmpeg eine Weile nichts abnimmt.
fn feed(
    mut pipe: ChildStdin,
    start: SystemTime,
    queues: &[Arc<Mutex<Queue>>; 3],
    settings: &Mutex<Settings>,
    reports: &Sender<Report>,
    stop: &AtomicBool,
) {
    if pipe.write_all(&wav_header()).is_err() {
        return;
    }
    let mut written = 0;
    let mut ears = [0, 1, 2].map(Ear::new);
    while !stop.load(Ordering::Relaxed) {
        let behind = ((start.elapsed().unwrap_or_default().as_secs_f64() * RATE as f64) as usize).saturating_sub(written);
        if behind < RATE / 100 {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        let count = behind.min(RATE / 10);
        let tracks = [0, 1, 2].map(|i: usize| {
            // So alter Ton ist nicht mehr in der Warteschlange.
            if behind > QUEUE_MAX { vec![[0.0; 2]; count] } else { queues[i].lock().unwrap().take(count, behind) }
        });
        written += count;
        let (audio, listen) = {
            let settings = settings.lock().unwrap();
            (settings.audio.clone(), OUTBURSTS.map(|key| settings.auto.on.contains(key)))
        };
        for track in 0..3 {
            if listen[track] && ears[track].listen(&tracks[track]) {
                let _ = reports.send(outburst(track, Duration::from_secs_f64(behind as f64 / RATE as f64)));
            }
        }
        let samples = mix(tracks, [audio.game_volume, audio.mic_volume, audio.discord_volume]);
        let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        if pipe.write_all(&bytes).is_err() {
            return; // ffmpeg ist beendet
        }
    }
}

#[derive(Default)]
struct PushToTalk {
    last_down: Option<Instant>,
}

impl PushToTalk {
    fn open(&mut self, audio: &Audio) -> bool {
        if audio.push_to_talk.is_empty() {
            return true;
        }
        if key_code(&audio.push_to_talk).is_some_and(is_down) {
            self.last_down = Some(Instant::now());
        }
        // Kurzer Nachlauf, damit das letzte Wort nicht abgeschnitten wird.
        self.last_down.is_some_and(|t| t.elapsed() < Duration::from_millis(250))
    }
}

#[cfg(windows)]
use crate::sources::is_key_down as is_down;
#[cfg(not(windows))]
fn is_down(_: i32) -> bool {
    false
}

/// Übersetzt Tastennamen des Browsers (`KeyboardEvent.code`) in virtuelle Tastencodes von Windows.
pub fn key_code(name: &str) -> Option<i32> {
    let ascii = |rest: &str| (rest.len() == 1).then(|| rest.as_bytes()[0] as i32);
    if let Some(letter) = name.strip_prefix("Key") {
        return ascii(letter);
    }
    if let Some(digit) = name.strip_prefix("Digit") {
        return ascii(digit);
    }
    if let Some(n) = name.strip_prefix("Numpad").and_then(|n| n.parse::<i32>().ok()) {
        return (0..=9).contains(&n).then_some(0x60 + n);
    }
    if let Some(n) = name.strip_prefix('F').and_then(|n| n.parse::<i32>().ok()) {
        return (1..=24).contains(&n).then_some(0x6f + n);
    }
    let codes = [
        ("Space", 0x20), ("CapsLock", 0x14), ("Tab", 0x09), ("Backquote", 0xc0), ("ShiftLeft", 0xa0), ("ShiftRight", 0xa1),
        ("ControlLeft", 0xa2), ("ControlRight", 0xa3), ("AltLeft", 0xa4), ("AltRight", 0xa5), ("Insert", 0x2d),
        ("Delete", 0x2e), ("Home", 0x24), ("End", 0x23), ("PageUp", 0x21), ("PageDown", 0x22), ("IntlBackslash", 0xe2),
        ("Mouse3", 0x04), ("Mouse4", 0x05), ("Mouse5", 0x06),
    ];
    codes.iter().find(|(n, _)| *n == name).map(|(_, code)| *code)
}

/// Der große Filter. Er läuft nur, solange jemand spricht, denn er kostet rund zehnmal so viel CPU wie RNNoise.
struct Strong {
    filter: Box<df::tract::DfTract>,
    /// Blöcke, die noch in ihm stecken und sonst beim nächsten Wort zu hören wären.
    inside: u32,
}

impl Strong {
    /// So viele Blöcke zu 10 ms hängt er hinterher.
    const LAG: u32 = 3;
    /// Leise Stimmen hält er sonst leichter für Rauschen. Was über 1 hinausgeht, stört ihn nicht.
    const GAIN: f32 = 4.0;

    /// Lädt das Modell, das dauert einen Augenblick.
    fn new() -> Option<Self> {
        use df::tract::{DfParams, DfTract, RuntimeParams};
        let filter = DfTract::new(DfParams::default(), &RuntimeParams::default_with_ch(1));
        filter.map_err(|e| crate::capture::log(&format!("Starker Filter: {e}"))).ok().map(|filter| Strong { filter: Box::new(filter), inside: 0 })
    }

    fn process(&mut self, block: &mut [f32], open: bool) {
        if open {
            self.inside = Self::LAG;
        } else if self.inside == 0 {
            return block.fill(0.0);
        } else {
            self.inside -= 1;
            block.fill(0.0);
        }
        let scale = Self::GAIN / 32767.0;
        let noisy = ndarray::Array2::from_shape_fn((1, block.len()), |(_, i)| block[i] * scale);
        let mut clean = ndarray::Array2::zeros(noisy.raw_dim());
        if self.filter.process(noisy.view(), clean.view_mut()).is_ok() {
            block.iter_mut().zip(&clean).for_each(|(sample, clean)| *sample = clean / scale);
        }
    }
}

/// Entrauscht das Mikrofon mit RNNoise, in Blöcken von 10 ms und in Mono.
struct Denoiser {
    state: Box<nnnoiseless::DenoiseState<'static>>,
    pending: Vec<f32>,
    /// Zustand der beiden Filterstufen gegen Tischvibrationen.
    low_cut: [[f32; 2]; 2],
    strong: Option<Strong>,
    /// Wartet auf die Entscheidung des Tors, ohne den großen Filter schon entrauscht.
    ahead: VecDeque<[f32; nnnoiseless::FRAME_SIZE]>,
    gate: Gate,
    volume: f32,
}

/// Lässt nur Sprache durch. RNNoise dämpft Rauschen, aber Tastenanschläge kommen als Klicks und tiefes
/// Grummeln durch. Es schätzt jedoch alle 10 ms, wie wahrscheinlich gerade jemand spricht.
#[derive(Default)]
struct Gate {
    speech: u32,
    open: u32,
}

impl Gate {
    /// So viele Blöcke zu 10 ms hängt der Ton hinterher, damit Wortanfänge nicht fehlen.
    const AHEAD: usize = 8;

    /// Gemessen: Sprache erreicht fast immer 1,0, Tippen und Vibration bleiben unter 0,9.
    fn is_open(&mut self, probability: f32) -> bool {
        self.speech = if probability > 0.9 { self.speech + 1 } else { 0 };
        self.open = match probability {
            _ if self.speech >= 3 => 40,
            p if p > 0.5 && self.open > 0 => 40,
            _ => self.open.saturating_sub(1),
        };
        self.open > 0
    }
}

/// Hochpass bei 100 Hz mit 24 dB pro Oktave.
fn cut_low(samples: &mut [f32], state: &mut [[f32; 2]; 2]) {
    let (sin, cos) = (2.0 * std::f32::consts::PI * 100.0 / RATE as f32).sin_cos();
    for (q, z) in [0.541, 1.307].into_iter().zip(state) {
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha;
        let (b0, a1, a2) = ((1.0 + cos) / 2.0 / a0, -2.0 * cos / a0, (1.0 - alpha) / a0);
        for sample in samples.iter_mut() {
            let out = b0 * *sample + z[0];
            z[0] = -2.0 * b0 * *sample - a1 * out + z[1];
            z[1] = b0 * *sample - a2 * out;
            *sample = out;
        }
    }
}

impl Denoiser {
    fn new(strong: bool) -> Self {
        Denoiser {
            strong: if strong { Strong::new() } else { None },
            state: nnnoiseless::DenoiseState::new(),
            pending: Vec::new(),
            low_cut: Default::default(),
            ahead: VecDeque::new(),
            gate: Gate::default(),
            volume: 0.0,
        }
    }

    fn process(&mut self, frames: &[Frame]) -> Vec<Frame> {
        // RNNoise erwartet Werte im Bereich von 16-Bit-Zahlen.
        self.pending.extend(frames.iter().map(|[l, r]| (l + r) / 2.0 * 32767.0));
        let mut out = Vec::new();
        while self.pending.len() >= nnnoiseless::FRAME_SIZE {
            let mut block: Vec<f32> = self.pending.drain(..nnnoiseless::FRAME_SIZE).collect();
            cut_low(&mut block, &mut self.low_cut);
            let mut clean = [0.0; nnnoiseless::FRAME_SIZE];
            let probability = self.state.process_frame(&mut clean, &block);
            if self.strong.is_some() {
                clean.copy_from_slice(&block);
            }
            self.ahead.push_back(clean);
            let open = self.gate.is_open(probability);
            if self.ahead.len() > Gate::AHEAD {
                // In 10 ms auf, in 50 ms zu, sonst knackt es.
                let step = if open { 1.0 } else { -0.2 } / nnnoiseless::FRAME_SIZE as f32;
                let mut block = self.ahead.pop_front().unwrap();
                if let Some(strong) = &mut self.strong {
                    strong.process(&mut block, open || self.volume > 0.0);
                }
                for sample in block {
                    self.volume = (self.volume + step).clamp(0.0, 1.0);
                    out.push([sample * self.volume / 32767.0; 2]);
                }
            }
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Input {
    /// Ton eines Programms samt Kindprozessen, oder alles außer diesem Programm.
    Process { pid: u32, only: bool },
    Output(String),
    Microphone(String),
}

fn wanted(slot: Slot, pid: Option<u32>, audio: &Audio) -> Option<Input> {
    let per_process = platform::per_process();
    let discord = || per_process.then(platform::discord).flatten();
    // Ein Gerät, das gerade fehlt, ersetzt das Standardgerät, bis es wieder da ist.
    let or_default = |found: bool, name: &str| if found { name.to_string() } else { String::new() };
    match slot {
        Slot::Mic => audio.mic_on.then(|| Input::Microphone(or_default(platform::has_microphone(&audio.mic), &audio.mic))),
        Slot::Discord => discord().map(|pid| Input::Process { pid, only: true }),
        Slot::Game => Some(match (pid.filter(|_| audio.game_only && per_process), discord()) {
            (Some(pid), _) => Input::Process { pid, only: true },
            // Discord hat eine eigene Spur und soll nicht doppelt zu hören sein.
            (None, Some(pid)) => Input::Process { pid, only: false },
            (None, None) => Input::Output(or_default(platform::has_output(&audio.output), &audio.output)),
        }),
    }
}

fn run_slot(slot: Slot, pid: Option<u32>, settings: &Mutex<Settings>, queue: &Mutex<Queue>, stop: &AtomicBool) {
    let stopped = || stop.load(Ordering::Relaxed);
    let audio = || settings.lock().unwrap().audio.clone();
    let pause = |ms: u64| {
        let start = Instant::now();
        while !stopped() && start.elapsed() < Duration::from_millis(ms) {
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    let mut last_error = String::new();
    let mut talk = PushToTalk::default();
    while !stopped() {
        let Some(input) = wanted(slot, pid, &audio()) else {
            pause(1000);
            continue;
        };
        let mut checked = Instant::now();
        let mut denoiser: Option<(bool, Denoiser)> = None;
        let result = platform::pump(&input, |frames| {
            let mut frames = frames.to_vec();
            if slot == Slot::Mic {
                let audio = audio();
                // Umgestellt? Dann wird auch der Speicher wieder frei.
                denoiser.take_if(|(strong, _)| !audio.noise_suppression || *strong != audio.strong_suppression);
                if audio.noise_suppression {
                    let strong = audio.strong_suppression;
                    frames = denoiser.get_or_insert_with(|| (strong, Denoiser::new(strong))).1.process(&frames);
                }
                if !talk.open(&audio) {
                    frames.fill([0.0; 2]);
                }
            }
            queue.lock().unwrap().push(&frames);
            // Gerät gewechselt oder Discord gestartet? Dann neu verbinden.
            if checked.elapsed() > Duration::from_secs(2) {
                checked = Instant::now();
                if wanted(slot, pid, &audio()).as_ref() != Some(&input) {
                    return false;
                }
            }
            !stopped()
        });
        if let Err(e) = result {
            let error = format!("Ton {slot:?} ({input:?}): {e}");
            if error != last_error {
                crate::capture::log(&error);
                last_error = error;
            }
            pause(3000);
        }
    }
}

pub use platform::devices;
#[cfg(windows)]
pub use platform::processes;

#[cfg(windows)]
mod platform {
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicBool, Ordering};

    use wasapi::{AudioClient, DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};

    use super::{Frame, Input};

    static PER_PROCESS: AtomicBool = AtomicBool::new(true);

    /// Ton einzelner Programme gibt es ab Windows 10 Version 2004.
    pub fn per_process() -> bool {
        PER_PROCESS.load(Ordering::Relaxed)
    }

    /// Alle laufenden Programme: Nummer, Nummer des Elternprozesses, Dateiname.
    pub fn processes() -> Vec<(u32, u32, String)> {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
        };
        let mut found = Vec::new();
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return found;
            }
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(snapshot, &mut entry);
            while more != 0 {
                let end = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
                found.push((entry.th32ProcessID, entry.th32ParentProcessID, String::from_utf16_lossy(&entry.szExeFile[..end])));
                more = Process32NextW(snapshot, &mut entry);
            }
            CloseHandle(snapshot);
        }
        found
    }

    /// Hauptprozess von Discord: der, dessen Elternprozess nicht selbst Discord ist.
    pub fn discord() -> Option<u32> {
        let names = ["discord.exe", "discordptb.exe", "discordcanary.exe"];
        let found: Vec<_> = processes().into_iter().filter(|(_, _, name)| names.contains(&name.to_lowercase().as_str())).collect();
        found.iter().find(|(_, parent, _)| !found.iter().any(|(pid, _, _)| pid == parent)).map(|(pid, _, _)| *pid)
    }

    /// Namen der Ausgabe- und Aufnahmegeräte.
    pub fn devices() -> (Vec<String>, Vec<String>) {
        // Eigener Thread: Die Oberfläche hat COM womöglich schon anders eingerichtet.
        let list = |direction| {
            let names = || -> Result<Vec<String>, wasapi::WasapiError> {
                let devices = DeviceEnumerator::new()?.get_device_collection(direction)?;
                (0..devices.get_nbr_devices()?).map(|i| devices.get_device_at_index(i)?.get_friendlyname()).collect()
            };
            names().unwrap_or_default()
        };
        std::thread::spawn(move || {
            let _ = windows_core::init_mta();
            (list(Direction::Render), list(Direction::Capture))
        })
        .join()
        .unwrap_or_default()
    }

    fn has(direction: Direction, name: &str) -> bool {
        let _ = windows_core::init_mta();
        let find = || DeviceEnumerator::new()?.get_device_collection(direction)?.get_device_with_name(name);
        !name.is_empty() && find().is_ok()
    }

    pub fn has_output(name: &str) -> bool {
        has(Direction::Render, name)
    }

    pub fn has_microphone(name: &str) -> bool {
        has(Direction::Capture, name)
    }

    fn open(input: &Input) -> Result<AudioClient, wasapi::WasapiError> {
        let device = |direction: Direction, name: &str| {
            if name.is_empty() {
                // Zieht von selbst mit um, wenn in Windows ein anderes Standardgerät gewählt wird.
                return AudioClient::new_default_device_client(direction).join();
            }
            DeviceEnumerator::new()?.get_device_collection(direction)?.get_device_with_name(name)?.get_iaudioclient()
        };
        match input {
            Input::Process { pid, only } => AudioClient::new_application_loopback_client(*pid, *only).join(),
            // Ein Ausgabegerät mit Richtung Capture ergibt Loopback.
            Input::Output(name) => device(Direction::Render, name),
            Input::Microphone(name) => device(Direction::Capture, name),
        }
    }

    /// Liest Ton, bis `sink` `false` liefert.
    pub fn pump(input: &Input, mut sink: impl FnMut(&[Frame]) -> bool) -> Result<(), String> {
        windows_core::init_mta().map_err(|e| e.to_string())?;
        let run = |sink: &mut dyn FnMut(&[Frame]) -> bool| -> Result<(), wasapi::WasapiError> {
            let mut client = open(input)?;
            let format = WaveFormat::new(32, 32, SampleType::Float, super::RATE, 2, None);
            // 200 ms Vorrat, falls ein Spiel alle Kerne belegt.
            let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 2_000_000 };
            client.initialize_client(&format, Direction::Capture, mode, None)?;
            let event = client.set_get_eventhandle()?;
            let capture = client.get_audiocaptureclient()?;
            client.start_stream()?;
            let mut bytes = VecDeque::new();
            loop {
                // Ohne laufenden Ton kommt kein Ereignis, `sink` soll trotzdem regelmäßig gefragt werden.
                let _ = event.wait_for_event(100);
                while capture.get_next_packet_size()?.unwrap_or(0) > 0 {
                    capture.read_from_device_to_deque(&mut bytes)?;
                }
                let frames = super::frames(bytes.make_contiguous());
                bytes.clear();
                if !sink(&frames) {
                    return client.stop_stream();
                }
            }
        };
        run(&mut sink).map_err(|e| {
            if matches!(input, Input::Process { .. }) {
                // Kann auch ein gerade beendetes Programm gewesen sein, dann geht der nächste Versuch gut.
                PER_PROCESS.store(probe_per_process(), Ordering::Relaxed);
            }
            e.to_string()
        })
    }

    /// Geht die Aufnahme einzelner Programme hier überhaupt? Mit uns selbst als Testobjekt.
    fn probe_per_process() -> bool {
        AudioClient::new_application_loopback_client(std::process::id(), true).join().is_ok()
    }
}

/// Unter Linux übernimmt `parec`. Nur zum Entwickeln und Testen, ohne Trennung nach Programmen.
#[cfg(not(windows))]
mod platform {
    use std::io::Read;
    use std::process::{Command, Stdio};

    use super::{Frame, Input};

    pub fn per_process() -> bool {
        false
    }

    pub fn discord() -> Option<u32> {
        None
    }

    pub fn has_output(_: &str) -> bool {
        true
    }

    pub fn has_microphone(_: &str) -> bool {
        true
    }

    pub fn devices() -> (Vec<String>, Vec<String>) {
        (Vec::new(), Vec::new())
    }

    pub fn pump(input: &Input, mut sink: impl FnMut(&[Frame]) -> bool) -> Result<(), String> {
        let device = if matches!(input, Input::Microphone(_)) { "@DEFAULT_SOURCE@" } else { "@DEFAULT_MONITOR@" };
        let mut child = Command::new("parec")
            .args(["--raw", "--format=float32le", "--rate=48000", "--channels=2", "--latency-msec=10", "-d", device])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("parec: {e}"))?;
        let mut out = child.stdout.take().unwrap();
        let mut block = [0u8; 480 * 8];
        let mut alive = true;
        while alive && out.read_exact(&mut block).is_ok() {
            alive = sink(&super::frames(&block));
        }
        let _ = child.kill();
        let _ = child.wait();
        if alive { Err("parec hat sich beendet".into()) } else { Ok(()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_pads_silence_and_never_lags() {
        let mut q = Queue::default();
        assert_eq!(q.take(3, 3), [[0.0; 2]; 3]);
        q.frames.extend(vec![[1.0; 2]; 100]); // zu wenig Vorrat, noch nicht starten
        assert_eq!(q.take(10, 10), [[0.0; 2]; 10]);
        q.frames.extend(vec![[1.0; 2]; CUSHION]);
        assert_eq!(q.take(10, 10), [[1.0; 2]; 10]);
        q.frames.extend(vec![[1.0; 2]; RATE]);
        q.take(10, 10);
        assert_eq!(q.frames.len(), MAX_LAG);
        let end = q.take(MAX_LAG + 5, MAX_LAG + 5);
        assert_eq!((end.len(), end[MAX_LAG - 1], end[MAX_LAG + 4]), (MAX_LAG + 5, [1.0; 2], [0.0; 2]));
        assert!(!q.primed);

        // Nach einem Stau kommt der ganze Ton nach, Stück für Stück und ohne unbegrenzt zu wachsen.
        q.push(&vec![[1.0; 2]; 3 * RATE]);
        assert_eq!(q.take(10, 3 * RATE), [[1.0; 2]; 10]);
        assert_eq!(q.frames.len(), 3 * RATE - 10);
        q.push(&vec![[1.0; 2]; QUEUE_MAX]);
        assert_eq!(q.frames.len(), QUEUE_MAX);
    }

    #[test]
    fn mixes_with_volumes_and_limits() {
        let out = mix([vec![[0.5, 0.1]], vec![[0.4, 0.0]], vec![[0.8, 0.2]]], [1.0, 0.5, 2.0]);
        let want = [1.0, 0.5, 0.5, 0.1, 0.2, 0.0, 1.6, 0.4];
        assert!(out.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "{out:?}");
    }

    #[test]
    fn keys() {
        assert_eq!(key_code("KeyV"), Some(0x56));
        assert_eq!(key_code("Digit1"), Some(0x31));
        assert_eq!(key_code("F13"), Some(0x7c));
        assert_eq!(key_code("Numpad5"), Some(0x65));
        assert_eq!(key_code("Mouse4"), Some(0x05));
        assert_eq!(key_code("Quark"), None);
        assert_eq!(key_code("F99"), None);
    }

    #[test]
    fn denoiser_removes_hiss() {
        let mut seed = 1u32;
        let hiss: Vec<Frame> = (0..5 * RATE)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                [(seed >> 16) as f32 / 65535.0 * 0.1 - 0.05; 2]
            })
            .collect();
        let power = |f: &[Frame]| f.iter().map(|s| s[0] * s[0]).sum::<f32>() / f.len() as f32;
        let clean = Denoiser::new(false).process(&hiss);
        assert_eq!(clean.len(), hiss.len() - Gate::AHEAD * nnnoiseless::FRAME_SIZE);
        // Ohne Sprache bleibt das Tor zu.
        assert_eq!(power(&clean[RATE..]), 0.0);
    }

    #[test]
    fn strong_filter_removes_hiss_and_forgets_the_last_word() {
        const SIZE: usize = nnnoiseless::FRAME_SIZE;
        let mut strong = Strong::new().unwrap();
        let power = |block: &[f32]| block.iter().map(|s| s * s).sum::<f32>();
        let mut seed = 1u32;
        let (mut before, mut after) = (0.0, 0.0);
        for i in 0..100 {
            let mut block: Vec<f32> = (0..SIZE).map(|_| { seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); (seed >> 16) as f32 / 65535.0 * 2000.0 - 1000.0 }).collect();
            let loud = power(&block);
            strong.process(&mut block, true);
            if i >= 50 {
                (before, after) = (before + loud, after + power(&block));
            }
        }
        assert!(after < before / 100.0, "{after} von {before}");
        // Danach ist das Tor zu. Was noch im Filter steckt, darf beim nächsten Öffnen nicht herauskommen.
        for _ in 0..10 {
            strong.process(&mut [1000.0; SIZE], false);
        }
        assert_eq!(strong.inside, 0);
        let mut block = vec![1000.0; SIZE];
        strong.process(&mut block, false);
        assert_eq!(power(&block), 0.0);
        let mut next = vec![0.0; SIZE];
        strong.process(&mut next, true);
        assert!(power(&next) < 1.0, "{}", power(&next));
    }

    #[test]
    fn gate_opens_for_speech_only() {
        let mut gate = Gate::default();
        let mut run = |probability: f32, blocks: usize| (0..blocks).filter(|_| gate.is_open(probability)).count();
        assert_eq!(run(0.85, 100), 0); // Tischvibration
        assert_eq!((run(0.97, 2), run(0.1, 10)), (0, 0)); // einzelner Anschlag
        assert_eq!(run(1.0, 50), 48);
        assert_eq!(run(0.6, 100), 100); // leises Wortende
        assert_eq!(run(0.1, 100), 39); // kurze Pause überbrücken, dann zu
    }

    #[test]
    fn low_cut_removes_rumble_and_keeps_voice() {
        let level = |hz: f32| {
            let mut wave: Vec<f32> = (0..RATE).map(|i| (i as f32 * hz * std::f32::consts::TAU / RATE as f32).sin()).collect();
            cut_low(&mut wave, &mut Default::default());
            wave[RATE / 2..].iter().fold(0.0f32, |max, s| max.max(s.abs()))
        };
        assert!(level(40.0) < 0.05 && level(200.0) > 0.9, "{} {}", level(40.0), level(200.0));
    }
}
