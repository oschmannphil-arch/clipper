//! Systemton unter Windows. ffmpeg kann WASAPI-Loopback nicht selbst, also per Pipe.
use std::collections::VecDeque;
use std::io::Write;
use std::process::ChildStdin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::ErrorKind;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

pub struct Loopback {
    _stream: cpal::Stream,
    queue: Arc<Mutex<VecDeque<f32>>>,
    lost: Arc<AtomicBool>,
    rate: u32,
    channels: u16,
}

impl Loopback {
    pub fn open() -> Result<Self, String> {
        let device = cpal::default_host().default_output_device().ok_or("kein Ausgabegerät")?;
        // Ein Eingabe-Stream auf einem Ausgabegerät ist bei WASAPI Loopback.
        let config = device.default_output_config().map_err(|e| e.to_string())?.config();
        let queue = Arc::new(Mutex::new(VecDeque::new()));
        let lost = Arc::new(AtomicBool::new(false));
        let (q, l) = (queue.clone(), lost.clone());
        let stream = device
            .build_input_stream(
                config,
                move |data: &[f32], _: &_| q.lock().unwrap().extend(data),
                move |e| match e.kind() {
                    ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied | ErrorKind::Xrun => {}
                    _ => l.store(true, Ordering::Relaxed),
                },
                None,
            )
            .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Loopback { _stream: stream, queue, lost, rate: config.sample_rate, channels: config.channels })
    }

    pub fn ffmpeg_input(&self) -> String {
        format!("-f f32le -ar {} -ac {} -i pipe:0", self.rate, self.channels)
    }

    pub fn lost(&self) -> bool {
        self.lost.load(Ordering::Relaxed)
    }

    /// Schreibt in Echtzeit nach ffmpeg und füllt mit Stille auf: WASAPI liefert nichts, wenn nichts spielt.
    pub fn feed(&self, mut pipe: ChildStdin) {
        let queue = self.queue.clone();
        let channels = self.channels as usize;
        let rate = self.rate as f64;
        std::thread::spawn(move || {
            let start = Instant::now();
            let mut written = 0usize;
            loop {
                std::thread::sleep(Duration::from_millis(10));
                let due = (start.elapsed().as_secs_f64() * rate) as usize * channels;
                let need = due - written;
                let mut samples: Vec<f32> = {
                    let mut q = queue.lock().unwrap();
                    // Mehr als 50 ms Rückstand würde den Ton dauerhaft verzögern.
                    let max = need + (rate * 0.05) as usize * channels;
                    let excess = q.len().saturating_sub(max).next_multiple_of(channels).min(q.len());
                    q.drain(..excess);
                    let take = need.min(q.len());
                    q.drain(..take).collect()
                };
                samples.resize(need, 0.0);
                written = due;
                let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
                if pipe.write_all(&bytes).is_err() {
                    return; // ffmpeg ist beendet
                }
            }
        });
    }
}
