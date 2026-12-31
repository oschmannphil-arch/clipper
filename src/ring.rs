use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const PACKET: usize = 188;
// Von ffmpegs MPEG-TS-Muxer fest vergeben: erster Stream (Video) = 0x100, PMT = 0x1000.
const PID_PAT: u16 = 0;
const PID_VIDEO: u16 = 0x100;
const PID_PMT: u16 = 0x1000;

/// Geteilt statt kopiert: Ein Clip belegt beim Speichern keinen zweiten Puffer.
pub type Chunk = Arc<Vec<u8>>;

/// Hält die letzten Sekunden eines MPEG-TS-Streams, aufgeteilt an Video-Keyframes.
pub struct Ring {
    keep: Duration,
    pat: Vec<u8>,
    pmt: Vec<u8>,
    gops: VecDeque<(Instant, Chunk)>,
    last: Instant,
    /// Eine neue Aufnahme hat eigene Zeitstempel, also fliegt mit ihrem ersten Bild der alte Inhalt raus.
    /// Bis dahin bleibt er: So lässt sich auch nach dem Ende eines Spiels noch ein Clip speichern.
    fresh: bool,
}

impl Ring {
    pub fn new(keep: Duration) -> Self {
        Ring { keep, pat: Vec::new(), pmt: Vec::new(), gops: VecDeque::new(), last: Instant::now(), fresh: false }
    }

    pub fn set_keep(&mut self, keep: Duration) {
        self.keep = keep;
    }

    pub fn begin(&mut self) {
        self.fresh = true;
    }

    pub fn clear(&mut self) {
        self.gops.clear();
    }

    /// Wie viel ein Clip jetzt enthalten würde, höchstens die eingestellte Länge.
    pub fn buffered(&self) -> Duration {
        self.gops.front().map_or(Duration::ZERO, |(start, _)| (self.last - *start).min(self.keep))
    }

    /// Kopf, den jeder Ausschnitt braucht, um abspielbar zu sein.
    pub fn header(&self) -> Vec<u8> {
        [self.pat.as_slice(), &self.pmt].concat()
    }

    pub fn is_video(packet: &[u8; PACKET]) -> bool {
        u16::from_be_bytes([packet[1], packet[2]]) & 0x1fff == PID_VIDEO
    }

    /// Liefert zurück, ob mit diesem Paket ein Keyframe beginnt.
    pub fn push(&mut self, packet: &[u8; PACKET], now: Instant) -> bool {
        let pid = u16::from_be_bytes([packet[1], packet[2]]) & 0x1fff;
        match pid {
            PID_PAT => self.pat = packet.to_vec(),
            PID_PMT => self.pmt = packet.to_vec(),
            _ => {}
        }
        let has_adaptation = packet[3] & 0x20 != 0 && packet[4] > 0;
        let keyframe = pid == PID_VIDEO && has_adaptation && packet[5] & 0x40 != 0;
        if keyframe {
            if std::mem::take(&mut self.fresh) {
                self.gops.clear();
            }
            if let Some((_, data)) = self.gops.back_mut() {
                Arc::make_mut(data).shrink_to_fit(); // sonst bleibt bis zur Hälfte des Puffers ungenutzt
            }
            self.gops.push_back((now, Chunk::default()));
            // Der vorderste Abschnitt darf erst weg, wenn der nächste allein lang genug ist.
            while self.gops.get(1).is_some_and(|(start, _)| now - *start >= self.keep) {
                self.gops.pop_front();
            }
        }
        if self.fresh {
            return false;
        }
        // Alles vor dem ersten Keyframe ist nicht dekodierbar.
        if let Some((_, data)) = self.gops.back_mut() {
            Arc::make_mut(data).extend_from_slice(packet);
            self.last = now;
        }
        keyframe
    }

    /// Abspielbarer TS-Stream der letzten `length`, beginnend mit einem Keyframe.
    /// `None`, solange nichts aufgenommen wurde.
    pub fn snapshot(&self, length: Duration) -> Option<Vec<Chunk>> {
        let first = self.gops.iter().rposition(|(start, _)| self.last - *start >= length).unwrap_or(0);
        self.gops.front()?;
        let gops = self.gops.range(first..).map(|(_, data)| data.clone());
        Some(std::iter::once(Chunk::new(self.header())).chain(gops).collect())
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

    fn tags(ring: &Ring, seconds: u64) -> Vec<u8> {
        ring.snapshot(Duration::from_secs(seconds)).unwrap().iter().flat_map(|c| c.chunks(PACKET)).map(|p| p[187]).collect()
    }

    #[test]
    fn keeps_requested_length_and_starts_with_tables_and_keyframe() {
        let mut ring = Ring::new(Duration::from_secs(3));
        let t0 = Instant::now();
        ring.push(&packet(PID_PAT, false, 1), t0);
        ring.push(&packet(PID_PMT, false, 2), t0);
        assert!(!ring.push(&packet(PID_VIDEO, false, 3), t0));
        assert!(ring.snapshot(Duration::MAX).is_none());
        assert_eq!(ring.buffered(), Duration::ZERO);

        for s in 0..10u8 {
            let t = t0 + Duration::from_secs(s.into());
            assert!(ring.push(&packet(PID_VIDEO, true, 10 + s), t));
            assert!(!ring.push(&packet(0x101, true, 50 + s), t)); // Audio-"Keyframes" teilen nicht
        }
        assert_eq!(tags(&ring, 600), [1, 2, 16, 56, 17, 57, 18, 58, 19, 59]);
        assert_eq!(tags(&ring, 1), [1, 2, 18, 58, 19, 59]);
        assert_eq!(ring.buffered(), Duration::from_secs(3));

        // Neue Aufnahme: alter Inhalt bleibt bis zum ersten eigenen Keyframe.
        ring.begin();
        let later = t0 + Duration::from_secs(60);
        ring.push(&packet(0x101, true, 90), later);
        assert_eq!(tags(&ring, 1), [1, 2, 18, 58, 19, 59]);
        ring.push(&packet(PID_VIDEO, true, 91), later);
        assert_eq!(tags(&ring, 600), [1, 2, 91]);
    }
}
