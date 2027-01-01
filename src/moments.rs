//! Auto-Clips: sammelt, was im Spiel passiert, und macht aus jedem Moment genau einen Clip.
use std::borrow::Cow;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::recorder::Recorder;
use crate::text::t;

/// So viel zeigt ein Auto-Clip vor dem ersten und nach dem letzten Ereignis.
const BEFORE: Duration = Duration::from_secs(10);
pub const AFTER: Duration = Duration::from_secs(5);
/// Was das Spiel zum Ende einer Runde noch meldet, gehört dazu.
pub const LATE: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    /// Schalter in den Einstellungen. Ist er aus, verlängert das Ereignis nur einen schon laufenden Moment.
    pub key: &'static str,
    pub title: &'static str,
    /// Das wichtigste Ereignis gibt dem Clip den Namen.
    pub rank: u8,
    /// Beginn der Szene, bei mehreren Kills also der erste.
    pub since: Instant,
    pub at: Instant,
    /// So lange danach kann noch etwas kommen, das in denselben Clip gehört.
    pub wait: Duration,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Report {
    Event(Event),
    /// Ein Clip mit festem Anfang und Ende. Er wird nie mit anderen zusammengelegt.
    Scene(Moment),
    /// Die Runde ist vorbei oder der Spieler tot, es kommt nichts mehr dazu.
    Over(Instant),
}

/// Kills, die schnell genug aufeinander folgen, um zusammenzugehören.
#[derive(Default)]
pub struct Streak {
    kills: u64,
    first: Option<Instant>,
    last: Option<Instant>,
}

impl Streak {
    /// Wie viele es bis `at` sind, null, wenn der letzte zu lange her ist.
    pub fn count(&mut self, at: Instant, gap: Duration) -> u64 {
        if self.last.is_none_or(|last| at.saturating_duration_since(last) > gap) {
            *self = Streak::default();
        }
        self.kills
    }

    /// Zählt einen Kill dazu. `keys` sind die Schalter für einen, zwei und mehr.
    pub fn kill(&mut self, at: Instant, gap: Duration, keys: &[&'static str], title: fn(u64) -> &'static str) -> Report {
        self.kills = self.count(at, gap) + 1;
        self.last = Some(at);
        let since = *self.first.get_or_insert(at);
        let n = self.kills.min(keys.len() as u64);
        Report::Event(Event { key: keys[n as usize - 1], title: title(n), rank: 10 + n as u8, since, at, wait: gap })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Moment {
    pub title: Cow<'static, str>,
    /// Gespeichert wird manchmal erst, wenn das Spiel schon zu ist.
    pub game: Option<String>,
    rank: u8,
    from: Instant,
    last: Instant,
    close: Instant,
}

impl Moment {
    pub fn scene(game: &str, title: String, from: Instant, end: Instant) -> Self {
        Moment { title: title.into(), game: Some(game.into()), rank: 0, from, last: end.checked_sub(AFTER).unwrap_or(end), close: end }
    }

    fn new(event: Event) -> Self {
        Moment {
            title: event.title.into(),
            game: None,
            rank: event.rank,
            from: event.since.checked_sub(BEFORE).unwrap_or(event.since),
            last: event.at,
            close: event.at + event.wait.max(AFTER),
        }
    }

    fn extend(&mut self, event: Event, wanted: bool) {
        let new = Moment::new(event);
        // Ein kurzes Ereignis wie die Bombe beendet nicht das Warten auf den nächsten Kill.
        // Und was im Bild erkannt wurde, kommt ein paar Sekunden später an als anderes.
        (self.last, self.close) = (self.last.max(new.last), self.close.max(new.close));
        if wanted {
            self.from = self.from.min(new.from);
            if new.rank >= self.rank {
                (self.title, self.rank) = (new.title, new.rank);
            }
        }
    }

    /// Länge des Clips und wie lange sein Ende schon her ist.
    pub fn span(&self, now: Instant) -> (Duration, Duration) {
        let end = now.min(self.last + AFTER);
        (end - self.from, now - end)
    }
}

/// Nimmt eine Meldung auf. `keep` ist die Länge des Puffers: Passt das Ereignis nicht mehr mit dem Anfang
/// hinein, ist der laufende Moment fertig und kommt zurück.
fn add(open: &mut Option<Moment>, report: Report, wanted: bool, keep: Duration) -> Option<Moment> {
    match report {
        Report::Over(at) => {
            if let Some(moment) = open {
                moment.close = moment.close.min((moment.last + AFTER).max(at + LATE));
            }
            None
        }
        Report::Scene(scene) => Some(scene),
        Report::Event(mut event) => {
            // Der Beginn der Szene fällt schon aus dem Puffer, dann zählt nur noch das Ereignis selbst.
            if event.since + keep < event.at + BEFORE + AFTER + LATE {
                event.since = event.at;
            }
            let full = open.as_ref().is_some_and(|m| event.at + AFTER > m.from + keep);
            let done = if full { open.take() } else { None };
            match open {
                Some(moment) => moment.extend(event, wanted),
                None if wanted => *open = Some(Moment::new(event)),
                None => {}
            }
            done
        }
    }
}

/// Fertig ist ein Moment, wenn nichts mehr kommen kann oder sein Anfang gleich aus dem Puffer fällt.
fn due(open: &mut Option<Moment>, now: Instant, keep: Duration) -> Option<Moment> {
    open.take_if(|m| now >= m.last + AFTER && (now >= m.close || now + LATE >= m.from + keep))
}

pub fn watch(reports: Receiver<Report>, recorder: &Recorder, save: impl Fn(Moment)) {
    let mut open = None;
    loop {
        // Ohne laufenden Moment schläft der Thread, bis wieder etwas passiert.
        let report = match open {
            None => reports.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(_) => reports.recv_timeout(Duration::from_millis(250)),
        };
        let settings = recorder.active();
        let keep = Duration::from_secs(settings.buffer_seconds());
        let done = match report {
            Ok(report) => {
                let wanted = match &report {
                    // Laut werden kann es auch ohne Spiel.
                    Report::Event(e) => settings.auto.on.contains(e.key) && (!e.key.starts_with(LOUD) || recorder.game().is_some()),
                    Report::Scene(_) | Report::Over(_) => true,
                };
                add(&mut open, report, wanted, keep)
            }
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        if let Some(moment) = &mut open && moment.game.is_none() {
            moment.game = recorder.game();
        }
        for moment in done.into_iter().chain(due(&mut open, Instant::now(), keep)) {
            save(moment);
        }
    }
}

// ---------- Laute Momente ----------

const LOUD: &str = "any.";
/// In der Reihenfolge der Tonspuren.
pub const OUTBURSTS: [&str; 3] = ["any.game", "any.mic", "any.discord"];
/// Das Wievielfache der üblichen Leistung ein Ausbruch hat. Lautes Reden liegt um 3, Spiele schwanken stärker.
const LOUDER: [f32; 3] = [10.0, 5.0, 5.0];

pub fn outburst(track: usize, ago: Duration) -> Report {
    let title = [
        t("Lauter Moment", "Loud moment"),
        t("Laute Reaktion", "Loud reaction"),
        t("Discord rastet aus", "Discord goes wild"),
    ][track];
    let now = Instant::now();
    let now = now.checked_sub(ago).unwrap_or(now);
    Report::Event(Event { key: OUTBURSTS[track], title, rank: 1, since: now, at: now, wait: AFTER })
}

/// Hört auf eine Tonspur und merkt, wenn es plötzlich viel lauter wird als sonst.
pub struct Ear {
    louder: f32,
    sum: f32,
    count: usize,
    /// Mittlere Leistung, solange überhaupt etwas zu hören ist.
    usual: f32,
    heard: u32,
    /// Ein Bit für jeden der letzten fünf Abschnitte.
    loud: u8,
}

impl Ear {
    /// 0,1 Sekunden bei 48 kHz.
    const BLOCK: usize = 4800;
    /// So viele Abschnitte lang lernt es, was normal ist, und so viele zählen später höchstens.
    const LEARN: u32 = 100;
    const MEMORY: u32 = 300;

    pub fn new(track: usize) -> Self {
        Ear { louder: LOUDER[track], sum: 0.0, count: 0, usual: 0.0, heard: 0, loud: 0 }
    }

    pub fn listen(&mut self, frames: &[[f32; 2]]) -> bool {
        let mut outburst = false;
        for [left, right] in frames {
            self.sum += left * left + right * right;
            self.count += 1;
            if self.count == Self::BLOCK {
                let power = std::mem::take(&mut self.sum) / (2 * Self::BLOCK) as f32;
                self.count = 0;
                outburst |= self.block(power);
            }
        }
        outburst
    }

    fn block(&mut self, power: f32) -> bool {
        let loud = self.heard >= Self::LEARN && power > 1e-4 && power > self.usual * self.louder;
        self.loud = (self.loud << 1 | loud as u8) & 0b11111;
        // Stille, Rauschen und Tippen sollen normales Sprechen nicht laut wirken lassen.
        if power > 1e-5 && power > self.usual * 0.01 {
            self.heard = (self.heard + 1).min(Self::MEMORY);
            self.usual += (power - self.usual) / self.heard as f32;
        }
        // Ein einzelner Knall oder Klick reicht nicht.
        let outburst = self.loud.count_ones() >= 4;
        if outburst {
            self.loud = 0;
        }
        outburst
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEEP: Duration = Duration::from_secs(60);

    struct Stage {
        zero: Instant,
        open: Option<Moment>,
        clips: Vec<(Cow<'static, str>, u64, u64)>,
    }

    impl Stage {
        fn new() -> Self {
            Stage { zero: Instant::now() + Duration::from_secs(1000), open: None, clips: Vec::new() }
        }
        fn at(&self, second: u64) -> Instant {
            self.zero + Duration::from_secs(second)
        }
        /// Merkt sich Titel, Anfang und Ende in Sekunden.
        fn note(&mut self, moment: Option<Moment>, now: Instant) {
            if let Some(moment) = moment {
                let (length, ago) = moment.span(now);
                let end = (now - ago - self.zero).as_secs();
                self.clips.push((moment.title, end - length.as_secs(), end));
            }
        }
        fn report(&mut self, second: u64, report: Report, wanted: bool) {
            self.wait(second);
            let done = add(&mut self.open, report, wanted, KEEP);
            self.note(done, self.at(second));
        }
        fn kill(&mut self, second: u64, first: u64, n: u8, wanted: bool) {
            let title = ["", "eins", "zwei", "drei", "vier"][n as usize];
            let event = Event { key: "", title, rank: n, since: self.at(first), at: self.at(second), wait: Duration::from_secs(600) };
            self.report(second, Report::Event(event), wanted);
        }
        fn wait(&mut self, second: u64) {
            let from = self.clips.last().map_or(0, |c| c.2);
            for s in from..=second {
                let now = self.at(s);
                let done = due(&mut self.open, now, KEEP);
                self.note(done, now);
            }
        }
    }

    #[test]
    fn four_kills_in_a_round_are_one_clip() {
        let mut s = Stage::new();
        s.kill(100, 100, 1, false);
        s.kill(103, 100, 2, true);
        s.kill(120, 100, 3, true);
        s.kill(122, 100, 4, true);
        s.report(135, Report::Over(s.at(135)), true);
        s.wait(200);
        assert_eq!(s.clips, [("vier".into(), 90, 127)]);

        // Der vierte zählt nicht, gehört aber noch ins Bild.
        let mut s = Stage::new();
        s.kill(103, 100, 3, true);
        s.kill(110, 100, 4, false);
        s.report(111, Report::Over(s.at(111)), true);
        s.wait(200);
        assert_eq!(s.clips, [("drei".into(), 90, 115)]);

        // Die Bombe dazwischen macht aus einer Runde keine zwei Clips.
        let mut s = Stage::new();
        s.kill(103, 100, 2, true);
        let bomb = Event { key: "", title: "Bombe", rank: 0, since: s.at(110), at: s.at(110), wait: AFTER };
        s.report(110, Report::Event(bomb), false);
        s.kill(118, 100, 3, true);
        s.report(130, Report::Over(s.at(130)), true);
        s.wait(200);
        assert_eq!(s.clips, [("drei".into(), 90, 123)]);
    }

    #[test]
    fn a_late_report_does_not_shorten_the_clip() {
        let mut s = Stage::new();
        s.kill(123, 123, 1, true);
        s.wait(124);
        let late = Event { key: "", title: "zwei", rank: 2, since: s.at(120), at: s.at(120), wait: AFTER };
        s.report(125, Report::Event(late), true);
        s.report(125, Report::Over(s.at(125)), true);
        s.wait(200);
        assert_eq!(s.clips, [("zwei".into(), 110, 128)]);
    }

    #[test]
    fn a_moment_never_outgrows_the_buffer() {
        // Die Runde endet nie: gespeichert wird, bevor der Anfang aus dem Puffer fällt.
        let mut s = Stage::new();
        s.kill(103, 100, 2, true);
        s.wait(300);
        assert_eq!(s.clips, [("zwei".into(), 90, 108)]);

        let mut s = Stage::new();
        s.kill(103, 100, 2, true);
        s.kill(155, 100, 3, true);
        s.kill(160, 100, 4, true);
        s.wait(300);
        assert_eq!(s.clips, [("zwei".into(), 90, 108), ("vier".into(), 145, 165)]);
    }

    #[test]
    fn hears_outbursts_but_not_talking_typing_or_bangs() {
        let mut ear = Ear::new(1);
        let mut noise = 0..300;
        assert!(!noise.any(|_| ear.listen(&vec![[10f32.powf(-52.0 / 20.0); 2]; Ear::BLOCK])));
        // Lautstärke eines Abschnitts in dB.
        let mut hear = |db: &[f32]| db.iter().filter(|db| ear.listen(&vec![[10f32.powf(*db / 20.0); 2]; Ear::BLOCK])).count();
        let talk: Vec<f32> = (0..200).map(|i| [-28.0, -24.0, -33.0, -22.0, -70.0][i % 5]).collect();
        assert_eq!(hear(&talk), 0);
        assert_eq!(hear(&[-52.0; 600]), 0); // tippt eine Minute lang
        assert_eq!(hear(&talk), 0);
        assert_eq!(hear(&[-70.0, -3.0, -70.0, -70.0, -70.0, -3.0, -3.0, -70.0, -70.0, -70.0]), 0);
        assert_eq!(hear(&[-9.0; 6]), 1);
        assert_eq!(hear(&talk), 0);
    }
}
