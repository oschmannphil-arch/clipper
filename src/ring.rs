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

/// Zeitstempel in MPEG-TS haben 33 Bit und zählen 90 000 pro Sekunde, nach einem Tag also wieder von vorn.
const CLOCK: f64 = 90_000.0;
const WRAP: u64 = 1 << 33;

fn between(earlier: u64, later: u64) -> Duration {
    let ticks = later.wrapping_sub(earlier) % WRAP;
    Duration::from_secs_f64(if ticks < WRAP / 2 { ticks as f64 / CLOCK } else { 0.0 })
}

/// Hält die letzten Sekunden eines MPEG-TS-Streams, aufgeteilt an Video-Keyframes. Gemessen wird an den
/// Zeitstempeln der Bilder, denn ein überlasteter Encoder liefert sie verspätet und in Schüben.
pub struct Ring {
    keep: Duration,
    pat: Vec<u8>,
    pmt: Vec<u8>,
    gops: VecDeque<(u64, Chunk)>,
    last: u64,
    /// Wann das letzte Bild kam. Ein minimiertes Spiel liefert keine mehr.
    seen: Instant,
    /// So weit reicht der letzte Abschnitt mit vollständigen Bildern.
    complete: usize,
    /// Eine neue Aufnahme hat eigene Zeitstempel, also fliegt mit ihrem ersten Bild der alte Inhalt raus.
    /// Bis dahin bleibt er: So lässt sich auch nach dem Ende eines Spiels noch ein Clip speichern.
    fresh: bool,
    /// Im Abschnitt, der gerade läuft: Pakete des Keyframes, Bilder danach und deren Pakete.
    sizes: [usize; 3],
    still: Option<Instant>,
}

/// Beginnt mit diesem Paket ein neues Bild?
pub fn starts_picture(packet: &[u8; PACKET]) -> bool {
    is_video(packet) && packet[1] & 0x40 != 0
}

/// Beginnt hier ein Bild, ab dem man die Aufnahme abspielen kann?
pub fn starts_keyframe(packet: &[u8; PACKET]) -> bool {
    starts_picture(packet) && packet[3] & 0x20 != 0 && packet[4] > 0 && packet[5] & 0x40 != 0
}

pub fn is_video(packet: &[u8; PACKET]) -> bool {
    u16::from_be_bytes([packet[1], packet[2]]) & 0x1fff == PID_VIDEO
}

/// Zeitstempel aus dem PES-Kopf am Anfang eines Bildes.
fn timestamp(packet: &[u8; PACKET]) -> Option<u64> {
    let start = if packet[3] & 0x20 != 0 { 5 + packet[4] as usize } else { 4 };
    let pes = packet.get(start..start + 14)?;
    if pes[..3] != [0, 0, 1] || pes[7] & 0x80 == 0 {
        return None;
    }
    let [a, b, c, d, e] = [pes[9], pes[10], pes[11], pes[12], pes[13]].map(u64::from);
    Some((a >> 1 & 7) << 30 | b << 22 | (c >> 1) << 15 | d << 7 | e >> 1)
}

impl Ring {
    pub fn new(keep: Duration) -> Self {
        Ring { keep, pat: Vec::new(), pmt: Vec::new(), gops: VecDeque::new(), last: 0, seen: Instant::now(), complete: 0, fresh: false, sizes: [0; 3], still: None }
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

    /// Vergisst alle Abschnitte, in denen etwas aus den letzten `time` steckt.
    pub fn forget(&mut self, time: Duration) {
        let end = self.last;
        while let Some((start, _)) = self.gops.pop_back() {
            self.seen = self.seen.checked_sub(between(start, self.last)).unwrap_or(self.seen);
            self.last = start;
            self.complete = self.gops.back().map_or(0, |(_, data)| data.len());
            if between(start, end) >= time {
                break;
            }
        }
    }

    /// So lange kam kein neues Bild mehr.
    pub fn idle(&self) -> Duration {
        self.seen.elapsed()
    }

    /// Seit wann sich im Bild kaum noch etwas tut. Dafür genügt die Größe der Bilder, denn eines, das dem vorigen gleicht, ist
    /// fast leer. Sicher ist das nicht, und ob die Aufnahme hängt oder das Spiel selbst still steht, sagt es auch nicht.
    pub fn still(&self) -> Option<Instant> {
        // Manche Wege liefern gar nichts, wenn sich nichts ändert.
        let silent = (self.idle() > Duration::from_secs(1)).then_some(self.seen);
        self.still.or(silent)
    }

    /// Wie viel ein Clip jetzt enthalten würde, höchstens die eingestellte Länge.
    pub fn buffered(&self) -> Duration {
        self.gops.front().map_or(Duration::ZERO, |(start, _)| between(*start, self.last).min(self.keep))
    }

    /// Kopf, den jeder Ausschnitt braucht, um abspielbar zu sein.
    pub fn header(&self) -> Vec<u8> {
        [self.pat.as_slice(), &self.pmt].concat()
    }

    /// Liefert zurück, ob mit diesem Paket ein Keyframe beginnt.
    pub fn push(&mut self, packet: &[u8; PACKET]) -> bool {
        match u16::from_be_bytes([packet[1], packet[2]]) & 0x1fff {
            PID_PAT => self.pat = packet.to_vec(),
            PID_PMT => self.pmt = packet.to_vec(),
            _ => {}
        }
        let picture = starts_picture(packet);
        let keyframe = starts_keyframe(packet);
        if keyframe && std::mem::take(&mut self.fresh) {
            self.gops.clear();
            (self.sizes, self.still) = ([0; 3], None);
        }
        if self.fresh {
            return false;
        }
        if picture {
            self.last = timestamp(packet).unwrap_or(self.last);
            self.seen = Instant::now();
            self.complete = self.gops.back().map_or(0, |(_, data)| data.len());
        }
        if keyframe {
            let [key, pictures, rest] = std::mem::take(&mut self.sizes);
            // Ein stehendes Bild bessert der Encoder in jedem Abschnitt noch etwas nach, gemessen bis zum Dreifachen des Keyframes.
            // Ein Schwenk oder kleine Ziele brauchen manchmal auch nicht mehr.
            let calm = key > 0 && rest <= 4 * key.max(pictures);
            self.still = if calm { self.still.or(self.seen.checked_sub(self.gops.back().map_or(Duration::ZERO, |(start, _)| between(*start, self.last)))) } else { None };
            self.complete = 0;
            if let Some((_, data)) = self.gops.back_mut() {
                Arc::make_mut(data).shrink_to_fit(); // sonst bleibt bis zur Hälfte des Puffers ungenutzt
            }
            self.gops.push_back((self.last, Chunk::default()));
            // Der vorderste Abschnitt darf erst weg, wenn der nächste allein lang genug ist.
            while self.gops.get(1).is_some_and(|(start, _)| between(*start, self.last) >= self.keep) {
                self.gops.pop_front();
            }
        }
        if is_video(packet) {
            let [key, pictures, rest] = &mut self.sizes;
            *pictures += usize::from(picture && !keyframe);
            *if *pictures == 0 { key } else { rest } += 1;
        }
        // Alles vor dem ersten Keyframe ist nicht dekodierbar.
        if let Some((_, data)) = self.gops.back_mut() {
            Arc::make_mut(data).extend_from_slice(packet);
        }
        keyframe
    }

    /// Abspielbarer TS-Stream der letzten `length`, beginnend mit einem Keyframe.
    /// `None`, solange nichts aufgenommen wurde.
    pub fn snapshot(&self, length: Duration) -> Option<Vec<Chunk>> {
        self.cut(length, Duration::ZERO)
    }

    /// `length` lange Szene, die vor `ago` endete, auf den nächsten Keyframe genau. `None`, wenn von ihren
    /// letzten `least` etwas fehlt, etwa weil die Aufnahme danach neu begonnen hat.
    pub fn scene(&self, length: Duration, ago: Duration, least: Duration) -> Option<Vec<Chunk>> {
        let still = self.seen.elapsed();
        let oldest = between(self.gops.front()?.0, self.last) + still;
        if oldest < ago + least || still > ago + least {
            return None;
        }
        self.cut((length + ago).saturating_sub(still), ago.saturating_sub(still))
    }

    /// Fertige Abschnitte, die nach `last` begonnen haben, der älteste zuerst. Jeder beginnt mit einem Keyframe.
    pub fn after(&self, last: Instant) -> Vec<(Instant, Chunk)> {
        let begun = |start| self.seen.checked_sub(between(start, self.last)).unwrap_or(last);
        // Den letzten Abschnitt füllt die Aufnahme noch, eine zweite Hand daran ließe sie ihn kopieren.
        let closed = self.gops.range(..self.gops.len().saturating_sub(1)).map(|(start, data)| (begun(*start), data));
        // Wann ein Bild ankam, schwankt etwas, und ein Abschnitt dauert eine Sekunde.
        let new = closed.filter(|(at, _)| *at > last + Duration::from_millis(500));
        new.map(|(at, data)| (at, data.clone())).collect()
    }

    /// Von `from` bis `ago` vor dem letzten Bild.
    fn cut(&self, from: Duration, ago: Duration) -> Option<Vec<Chunk>> {
        let (_, open) = self.gops.back()?;
        let first = self.gops.iter().rposition(|(start, _)| between(*start, self.last) >= from).unwrap_or(0);
        let after = self.gops.iter().position(|(start, _)| between(*start, self.last) < ago).unwrap_or(self.gops.len());
        if after < self.gops.len() {
            let closed = self.gops.range(first..after).map(|(_, data)| data.clone());
            return (first < after).then(|| std::iter::once(Chunk::new(self.header())).chain(closed).collect());
        }
        let closed = self.gops.range(first..self.gops.len() - 1).map(|(_, data)| data.clone());
        // Das letzte Bild kommt gerade erst an und wäre abgeschnitten.
        let end = if self.complete == 0 && first == self.gops.len() - 1 { open.len() } else { self.complete };
        // Direkt nach einem Keyframe ist noch nichts fertig.
        let open = (end > 0).then(|| Chunk::new(open[..end].to_vec()));
        Some(std::iter::once(Chunk::new(self.header())).chain(closed).chain(open).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bilder tragen einen PES-Kopf mit der Zeit in Sekunden.
    fn packet(pid: u16, keyframe: bool, seconds: f64, tag: u8) -> [u8; PACKET] {
        let mut p = [tag; PACKET];
        let pts = (seconds * CLOCK) as u64 % WRAP;
        p[0] = 0x47;
        p[1..3].copy_from_slice(&(pid | 0x4000).to_be_bytes());
        p[3] = 0x30;
        p[4] = 1;
        p[5] = if keyframe { 0x40 } else { 0 };
        let time = [(pts >> 29) as u8 & 0xe | 0x21, (pts >> 22) as u8, (pts >> 14) as u8 | 1, (pts >> 7) as u8, (pts << 1) as u8 | 1];
        p[6..15].copy_from_slice(&[0, 0, 1, 0xe0, 0, 0, 0x80, 0x80, 5]);
        p[15..20].copy_from_slice(&time);
        p
    }

    fn tags(ring: &Ring, seconds: u64) -> Vec<u8> {
        ring.snapshot(Duration::from_secs(seconds)).unwrap().iter().flat_map(|c| c.chunks(PACKET)).map(|p| p[187]).collect()
    }

    #[test]
    fn keeps_requested_length_and_starts_with_tables_and_keyframe() {
        let mut ring = Ring::new(Duration::from_secs(3));
        // Mitten in der Aufnahme springen die Zeitstempel auf null zurück.
        let t0 = WRAP as f64 / CLOCK - 7.5;
        ring.push(&packet(PID_PAT, false, 0.0, 1));
        ring.push(&packet(PID_PMT, false, 0.0, 2));
        assert!(!ring.push(&packet(PID_VIDEO, false, t0, 3)));
        assert!(ring.snapshot(Duration::MAX).is_none());
        assert_eq!(ring.buffered(), Duration::ZERO);

        for s in 0..10u8 {
            assert!(ring.push(&packet(PID_VIDEO, true, t0 + s as f64, 10 + s)));
            assert!(!ring.push(&packet(0x101, true, 0.0, 50 + s))); // Audio-"Keyframes" teilen nicht
        }
        assert_eq!(ring.buffered(), Duration::from_secs(3));
        // Der letzte Keyframe ist noch unterwegs und fehlt deshalb.
        assert_eq!(tags(&ring, 600), [1, 2, 16, 56, 17, 57, 18, 58]);
        // Auch kein leerer Abschnitt, sonst fehlt der Prüfung das neueste Bild.
        assert_eq!(ring.snapshot(Duration::from_secs(600)).unwrap().len(), 4);
        ring.push(&packet(PID_VIDEO, false, t0 + 9.5, 30));
        assert_eq!(tags(&ring, 600), [1, 2, 16, 56, 17, 57, 18, 58, 19, 59]);
        assert_eq!(tags(&ring, 1), [1, 2, 18, 58, 19, 59]);
        let earlier = |ring: &Ring, length, ago| {
            let clip = ring.scene(Duration::from_secs_f64(length), Duration::from_secs_f64(ago), Duration::from_secs(1))?;
            Some(clip.iter().flat_map(|c| c.chunks(PACKET)).map(|p| p[187]).collect::<Vec<_>>())
        };
        // Der jüngste Keyframe ist 0,5 s alt, der davor 1,5 s.
        assert_eq!(earlier(&ring, 1.0, 1.0), Some(vec![1, 2, 17, 57, 18, 58]));
        assert_eq!(earlier(&ring, 600.0, 2.0), Some(vec![1, 2, 16, 56, 17, 57]));
        assert_eq!(earlier(&ring, 1.0, 60.0), None);
        // Drei Sekunden lang kam kein Bild mehr: Die Szene von eben ist im Puffer entsprechend jünger.
        ring.seen -= Duration::from_secs(3);
        assert_eq!(earlier(&ring, 1.0, 4.0), Some(vec![1, 2, 17, 57, 18, 58]));
        assert_eq!(earlier(&ring, 1.0, 1.0), None);
        ring.seen += Duration::from_secs(3);

        // Etwas hat sich vor das Spiel geschoben: Der Abschnitt ab 9 s ist weg, der davor reicht mit seinem Ende auch hinein.
        ring.push(&packet(PID_VIDEO, true, t0 + 10.0, 31));
        ring.forget(Duration::from_secs_f64(0.5));
        assert_eq!(tags(&ring, 600), [1, 2, 17, 57, 18, 58]);
        // Danach geht es mit dem nächsten Keyframe weiter.
        ring.push(&packet(PID_VIDEO, true, t0 + 12.0, 19));
        ring.push(&packet(PID_VIDEO, false, t0 + 12.5, 59));
        assert_eq!(tags(&ring, 1), [1, 2, 18, 58, 19]);

        // Neue Aufnahme: alter Inhalt bleibt bis zum ersten eigenen Keyframe.
        ring.begin();
        ring.push(&packet(0x101, true, 0.0, 90));
        assert_eq!(tags(&ring, 1), [1, 2, 18, 58, 19]);
        ring.push(&packet(PID_VIDEO, true, 0.2, 91));
        assert_eq!(tags(&ring, 600), [1, 2, 91]);
    }
}
