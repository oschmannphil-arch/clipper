use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub const PACKET: usize = 188;
// Von ffmpegs MPEG-TS-Muxer fest vergeben: erster Stream (Video) = 0x100, PMT = 0x1000.
const PID_PAT: u16 = 0;
const PID_VIDEO: u16 = 0x100;
const PID_PMT: u16 = 0x1000;

/// Hält die letzten Sekunden eines MPEG-TS-Streams, aufgeteilt an Video-Keyframes.
pub struct Ring {
    keep: Duration,
    pat: Vec<u8>,
    pmt: Vec<u8>,
    gops: VecDeque<(Instant, Vec<u8>)>,
}

impl Ring {
    pub fn new(keep: Duration) -> Self {
        Ring { keep, pat: Vec::new(), pmt: Vec::new(), gops: VecDeque::new() }
    }

    pub fn set_keep(&mut self, keep: Duration) {
        self.keep = keep;
    }

    /// Wie viel ein Clip jetzt enthalten würde, höchstens die eingestellte Länge.
    pub fn buffered(&self, now: Instant) -> Duration {
        self.gops.front().map_or(Duration::ZERO, |(start, _)| (now - *start).min(self.keep))
    }

    pub fn clear(&mut self) {
        self.gops.clear();
    }

    pub fn push(&mut self, packet: &[u8; PACKET], now: Instant) {
        let pid = u16::from_be_bytes([packet[1], packet[2]]) & 0x1fff;
        match pid {
            PID_PAT => self.pat = packet.to_vec(),
            PID_PMT => self.pmt = packet.to_vec(),
            _ => {}
        }
        let has_adaptation = packet[3] & 0x20 != 0 && packet[4] > 0;
        let keyframe = pid == PID_VIDEO && has_adaptation && packet[5] & 0x40 != 0;
        if keyframe {
            self.gops.push_back((now, Vec::new()));
            // Der vorderste Abschnitt darf erst weg, wenn der nächste allein lang genug ist.
            while self.gops.get(1).is_some_and(|(start, _)| now - *start >= self.keep) {
                self.gops.pop_front();
            }
        }
        // Alles vor dem ersten Keyframe ist nicht dekodierbar.
        if let Some((_, data)) = self.gops.back_mut() {
            data.extend_from_slice(packet);
        }
    }

    /// Abspielbarer TS-Stream ab einem Keyframe, oder `None`, solange nichts aufgenommen wurde.
    pub fn snapshot(&self) -> Option<Vec<u8>> {
        self.gops.front()?;
        let mut out = [self.pat.as_slice(), &self.pmt].concat();
        for (_, data) in &self.gops {
            out.extend_from_slice(data);
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(pid: u16, keyframe: bool, tag: u8) -> [u8; PACKET] {
        let mut p = [tag; PACKET];
        p[0] = 0x47;
        p[1..3].copy_from_slice(&pid.to_be_bytes());
        p[3] = if keyframe { 0x30 } else { 0x10 };
        p[4] = 1;
        p[5] = if keyframe { 0x40 } else { 0 };
        p
    }

    #[test]
    fn keeps_requested_length_and_starts_with_tables_and_keyframe() {
        let mut ring = Ring::new(Duration::from_secs(3));
        let t0 = Instant::now();
        ring.push(&packet(PID_PAT, false, 1), t0);
        ring.push(&packet(PID_PMT, false, 2), t0);
        ring.push(&packet(PID_VIDEO, false, 3), t0);
        assert!(ring.snapshot().is_none());
        assert_eq!(ring.buffered(t0), Duration::ZERO);

        for s in 0..10u8 {
            let t = t0 + Duration::from_secs(s.into());
            ring.push(&packet(PID_VIDEO, true, 10 + s), t);
            ring.push(&packet(0x101, true, 50 + s), t); // Audio-"Keyframes" teilen nicht
        }
        let tags: Vec<u8> = ring.snapshot().unwrap().chunks(PACKET).map(|p| p[187]).collect();
        assert_eq!(tags, [1, 2, 16, 56, 17, 57, 18, 58, 19, 59]);

        let end = t0 + Duration::from_secs(9);
        assert_eq!(ring.buffered(end), Duration::from_secs(3));
        ring.set_keep(Duration::from_secs(1));
        ring.push(&packet(PID_VIDEO, true, 20), end + Duration::from_secs(1));
        assert_eq!(ring.gops.len(), 2);
    }
}
