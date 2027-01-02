//! Auto-Clips für Spiele, die nichts melden. Dort steht ein Kill nur im Bild, und dafür genügt aus dem Puffer
//! ein Bild pro Sekunde. Das Spiel und die Aufnahme merken davon nichts.
use std::io::{self, Read, Write};
use std::ops::Range;
use std::process::Stdio;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use crate::capture::{THUMB, background, ffmpeg, log};
use crate::moments::{Report, Streak};
use crate::recorder::Recorder;
use crate::reports::kills;
use crate::ring::{Chunk, PACKET, starts_picture};

/// Ausschnitt eines Bildes, umgerechnet auf 1080 Zeilen.
struct Picture<'a> {
    width: usize,
    rgb: &'a [u8],
}

type Color = [f32; 3];

impl Picture<'_> {
    fn at(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * self.width + x) * 3;
        [self.rgb[i], self.rgb[i + 1], self.rgb[i + 2]]
    }

    fn mean(&self, xs: Range<usize>, ys: Range<usize>) -> Color {
        let count = (xs.len() * ys.len()) as f32;
        let mut sum = [0u32; 3];
        for y in ys {
            for x in xs.clone() {
                let pixel = self.at(x, y);
                (0..3).for_each(|c| sum[c] += pixel[c] as u32);
            }
        }
        sum.map(|s| s as f32 / count)
    }

    /// Anteil der Bildpunkte, für die `test` gilt.
    fn share(&self, xs: Range<usize>, ys: Range<usize>, test: impl Fn([u8; 3]) -> bool) -> f32 {
        let count = (xs.len() * ys.len()) as f32;
        ys.map(|y| xs.clone().filter(|x| test(self.at(*x, y))).count()).sum::<usize>() as f32 / count
    }

    /// Schriftzug in halber Größe. Oben und unten kommt `SLIDE` dazu, denn Meldungen rutschen gerade erst an ihren
    /// Platz. `light` macht aus einer Farbe die Helligkeit, in der sich die Schrift am besten abhebt.
    fn writing(&self, xs: Range<usize>, ys: Range<usize>, light: impl Fn(Color) -> f32) -> Writing {
        let row = |y: usize| xs.clone().step_by(2).map(|x| light(self.mean(x..x + 2, y..y + 2))).collect();
        relief((ys.start - 2 * SLIDE..ys.end + 2 * SLIDE).step_by(2).map(row).collect())
    }
}

/// Zieht den Hintergrund ab, der bei manchen Spielen durch die Meldung scheint.
fn relief(rows: Vec<Vec<f32>>) -> Writing {
    let flat = |row: &Vec<f32>| (0..row.len()).map(|x| {
        let around = &row[x.saturating_sub(6)..(x + 7).min(row.len())];
        row[x] - around.iter().sum::<f32>() / around.len() as f32
    }).collect();
    rows.iter().map(flat).collect()
}

fn darkest(c: Color) -> f32 {
    c.into_iter().fold(255.0, f32::min)
}

fn brightest(c: Color) -> f32 {
    c.into_iter().fold(0.0, f32::max)
}

type Writing = Vec<Vec<f32>>;
const SLIDE: usize = 5;

/// Ähnlichkeit zweier Schriftzüge, 1 heißt gleich.
fn alike(a: &Writing, b: &Writing) -> f32 {
    let mut best = 0f32;
    for (dy, dx) in (0..=2 * SLIDE).flat_map(|dy| (0..3).map(move |dx| (dy, dx))) {
        let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
        for (p, q) in a[SLIDE..a.len() - SLIDE].iter().zip(&b[dy..]) {
            for (p, q) in p[1..p.len() - 1].iter().zip(&q[dx..]) {
                (ab, aa, bb) = (ab + p * q, aa + p * p, bb + q * q);
            }
        }
        best = best.max(ab / (aa * bb).sqrt().max(1.0));
    }
    best
}

fn apart(a: Color, b: Color) -> f32 {
    (0..3).map(|c| (a[c] - b[c]).abs()).sum()
}

fn saturation(c: Color) -> f32 {
    brightest(c) - darkest(c)
}

/// Eine Meldung, die einige Sekunden im Bild bleibt.
struct Notice {
    top: usize,
    writing: Writing,
}

/// Overwatch: Je Kill steht zweieinhalb Sekunden lang ein Kasten in der Farbe der Gegner unter dem Fadenkreuz,
/// darin ein Totenkopf und der Name. Der neueste steht oben.
/// Ausschnitt: 800 Punkte um die Mitte, ab Zeile 100.
fn overwatch(p: &Picture) -> Vec<Notice> {
    const MIDDLE: usize = 400;
    const TALL: usize = 29;
    let mut found: Vec<(f32, Notice)> = Vec::new();
    for top in 640..750 {
        // Oben und unten hat ein Kasten eine Kante, an den meisten Stellen ist keine. Das spart die meiste Arbeit.
        let across = MIDDLE - 30..MIDDLE + 30;
        let (upper, lower) = (p.mean(across.clone(), top + 1..top + 4), p.mean(across.clone(), top + TALL - 4..top + TALL - 1));
        let edge = apart(upper, p.mean(across.clone(), top - 4..top - 1)).min(apart(lower, p.mean(across, top + TALL + 1..top + TALL + 4)));
        if saturation(upper) < 60.0 || saturation(lower) < 60.0 || edge < 35.0 {
            continue;
        }
        let rows = top + 3..top + TALL - 3;
        let boxed = (38..150).any(|half| {
            let (left, right) = (MIDDLE - half, MIDDLE + half);
            let (a, b) = (p.mean(left + 2..left + 8, rows.clone()), p.mean(right - 8..right - 2, rows.clone()));
            let sides = [apart(a, p.mean(left - 5..left - 2, rows.clone())), apart(b, p.mean(right + 2..right + 5, rows.clone()))];
            if saturation(a) < 60.0 || saturation(b) < 60.0 || apart(a, b) > 140.0 || sides[0].min(sides[1]) < 12.0 || sides[0] + sides[1] < 80.0 {
                return false;
            }
            let base = darkest(a).min(darkest(b)) + 70.0;
            let white = |pixel: [u8; 3]| pixel.into_iter().min().unwrap() as f32 > base;
            let rim = p.share(left + 1..left + 8, rows.clone(), white).max(p.share(left + 4..right - 4, top + 1..top + 5, white));
            let filled = p.share(left + 10..left + 36, rows.clone(), white) > 0.2 && p.share(left + 42..right - 8, rows.clone(), white) > 0.12;
            filled && rim < 0.08
        });
        if boxed {
            found.push((edge, Notice { top, writing: p.writing(MIDDLE - 72..MIDDLE + 72, top + 2..top + TALL - 1, darkest) }));
        }
    }
    best(found, TALL)
}

/// Von Funden, die sich überdecken, bleibt der deutlichste.
fn best(mut found: Vec<(f32, Notice)>, tall: usize) -> Vec<Notice> {
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut notices: Vec<Notice> = Vec::new();
    for (_, notice) in found {
        if notices.iter().all(|n| n.top.abs_diff(notice.top) >= tall) {
            notices.push(notice);
        }
    }
    notices
}

/// Nach dem Tod zeigt Overwatch die Sicht des Gegners samt dessen Kästen, am Ende das Highlight des Spiels.
/// Beides trägt oben einen dunklen Balken mit heller Linie darunter.
fn overwatch_replay(p: &Picture) -> bool {
    let lined = |bar: Range<usize>, line: Range<usize>| {
        let peak = |x: usize, ys: Range<usize>| ys.map(|y| p.at(x, y).map(u32::from).iter().sum::<u32>()).max().unwrap();
        let columns = (0..p.width).step_by(8);
        let all = columns.len();
        columns.filter(|x| peak(*x, line.clone()) >= peak(*x, bar.clone()) + 120).count() * 10 >= all * 6
    };
    lined(25..41, 43..57) || lined(0..23, 25..32)
}

/// VALORANT: Eigene Einträge in der Liste oben rechts sind gelb umrandet, und zwar auf der Seite, auf der man steht.
/// Ausschnitt: 720 Punkte am rechten Rand, ab Zeile 60.
fn valorant(p: &Picture) -> Vec<Notice> {
    const TALL: usize = 34;
    let yellow = |[r, g, b]: [u8; 3]| r.min(g) as i32 - b as i32;
    let lime = |pixel: [u8; 3]| pixel[0] > 130 && pixel[1] > 140 && pixel[0].abs_diff(pixel[1]) < 60 && yellow(pixel) > 25;
    let red = |[r, g, b]: [u8; 3]| r > 170 && (g as i32) < r as i32 - 70 && (b as i32) < r as i32 - 70;
    let mut found = Vec::new();
    for top in 20..320 {
        // Die Linien oben und unten, je zwei Punkte stark. Innen und außen daneben ist es weniger gelb,
        // sonst ist es eine sonnige Wand.
        let line = |x: usize, y: usize| {
            let beside = yellow(p.at(x, y - 4)).max(yellow(p.at(x, y + 5)));
            (y..y + 2).any(|y| lime(p.at(x, y)) && yellow(p.at(x, y)) > beside + 8)
        };
        let lined = |x: usize| line(x, top) as usize + line(x, top + TALL - 2) as usize;
        // Die Umrandung ist das längste Stück ohne Lücke. Gelbes gibt es auch in den Porträts.
        let (mut run, mut longest) = (0..0, 0..0);
        for x in (0..p.width).filter(|x| lined(*x) > 0) {
            run = if x > run.end + 4 { x..x } else { run.start..x };
            if run.len() > longest.len() {
                longest = run.clone();
            }
        }
        let drawn = |y: usize| longest.clone().filter(|x| line(*x, y)).count() * 2 > longest.len();
        if longest.len() < 60 || !drawn(top) || !drawn(top + TALL - 2) {
            continue;
        }
        let reds: Vec<usize> = (0..p.width - 20).filter(|x| p.share(*x..*x + 1, top + 5..top + TALL - 5, red) > 0.5).collect();
        // Rechts der eigenen Seite steht der Gegner. Bei einem Tod ist es umgekehrt.
        if reds.len() >= 25 && reds[reds.len() / 2] > longest.end {
            let score = longest.clone().map(lined).sum::<usize>() as f32;
            // Eigener Name und Waffe sind oft gleich, der Name des Gegners nicht.
            found.push((score, Notice { top, writing: p.writing(p.width - 200..p.width - 84, top + 4..top + TALL - 4, darkest) }));
        }
    }
    best(found, TALL)
}

/// Marvel Rivals zählt selbst mit und schreibt es rechts ins Bild, erst DOUBLE!, dann TRIPLE! und so weiter.
/// Die Farbe hängt vom Helden ab, deshalb zählt nur die Form der Buchstaben.
/// Ausschnitt: 108 Punkte am rechten Rand, ab Zeile 512.
fn rivals(p: &Picture) -> Option<u64> {
    const WORDS: &[u8] = include_bytes!("../assets/rivals.gray"); // siehe assets/rivals.txt
    let shown = p.writing(0..108, 10..30, brightest);
    let words = WORDS.chunks(54 * 20).map(|word| relief(word.chunks(54).map(|row| row.iter().map(|b| *b as f32).collect()).collect()));
    let (likeness, kills) = words.zip(2..).map(|(word, n)| (alike(&word, &shown), n)).max_by(|a, b| a.0.total_cmp(&b.0))?;
    // Dasselbe Wort liegt über 0,8, ein anderes unter 0,5.
    (likeness > 0.65).then_some(kills)
}

/// Merkt sich, was schon im Bild stand, und zählt nur, was neu dazukommt.
struct Seen {
    /// So lange bleibt eine Meldung stehen.
    stays: Duration,
    known: Vec<(Notice, Instant)>,
}

impl Seen {
    fn new(stays: Duration) -> Self {
        Seen { stays, known: Vec::new() }
    }

    fn fresh(&mut self, notices: Vec<Notice>, at: Instant) -> usize {
        self.known.retain(|(_, first)| at.saturating_duration_since(*first) < self.stays);
        let mut pairs: Vec<(f32, usize, usize)> = Vec::new();
        for (n, new) in notices.iter().enumerate() {
            pairs.extend(self.known.iter().enumerate().map(|(k, (old, _))| (alike(&old.writing, &new.writing), n, k)));
        }
        pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
        let (mut same, mut taken) = (Vec::new(), Vec::new());
        for (likeness, n, k) in pairs {
            if likeness > 0.6 && !same.contains(&n) && !taken.contains(&k) {
                same.push(n);
                taken.push(k);
            }
        }
        // Ein greller Effekt kann eine Meldung kurz verdecken, deshalb bleiben auch die bekannt, die gerade fehlen.
        let fresh = notices.len() - same.len();
        self.known.extend(notices.into_iter().enumerate().filter(|(n, _)| !same.contains(n)).map(|(_, new)| (new, at)));
        fresh
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Game {
    Overwatch,
    Valorant,
    Rivals,
}

impl Game {
    /// Breite, Höhe, linker Rand und oberste Zeile des Ausschnitts, in dem die Kills stehen.
    fn part(self) -> (usize, usize, &'static str, usize) {
        match self {
            Game::Overwatch => (800, 840, "(iw-ow)/2", 100),
            Game::Valorant => (720, 400, "iw-ow", 60),
            Game::Rivals => (108, 40, "iw-ow", 512),
        }
    }

    fn keys(self) -> &'static [&'static str] {
        match self {
            Game::Overwatch => &["ow.1", "ow.2", "ow.3", "ow.4", "ow.5"],
            Game::Valorant => &["val.1", "val.2", "val.3", "val.4", "val.5"],
            Game::Rivals => &["mr.1", "mr.2", "mr.3", "mr.4", "mr.5", "mr.6"],
        }
    }

    /// So lange nach einem Kill zählt der nächste noch dazu. In VALORANT ist das die Runde, zwischen
    /// zwei Runden liegt mehr.
    fn gap(self) -> Duration {
        Duration::from_secs(if self == Game::Valorant { 30 } else { 8 })
    }
}

/// So viel später kommt ein Kill höchstens an: Sein Abschnitt muss voll sein, dann kommt der nächste Blick.
const LAG: Duration = Duration::from_secs(5);

/// Macht aus Bildern Ereignisse.
struct Tally {
    game: Game,
    seen: Seen,
    streak: Streak,
    /// Wann zuletzt nicht das eigene Spiel zu sehen war.
    replay: Option<Instant>,
}

impl Tally {
    fn new(game: Game) -> Self {
        // Etwas länger, als die Meldungen stehen, damit keine zweimal zählt.
        let stays = Duration::from_millis(if game == Game::Valorant { 6500 } else { 3200 });
        Tally { game, seen: Seen::new(stays), streak: Streak::default(), replay: None }
    }

    fn look(&mut self, p: &Picture, at: Instant) -> Vec<Report> {
        let new = match self.game {
            Game::Overwatch => {
                if overwatch_replay(p) {
                    self.replay = Some(at);
                }
                if self.replay.is_some_and(|last| at.saturating_duration_since(last) < Duration::from_secs(2)) {
                    return Vec::new();
                }
                self.seen.fresh(overwatch(p), at) as u64
            }
            Game::Valorant => self.seen.fresh(valorant(p), at) as u64,
            Game::Rivals => {
                let Some(kills) = rivals(p) else { return Vec::new() };
                if kills < self.streak.count(at, self.game.gap()) {
                    self.streak = Streak::default(); // eine neue Serie
                }
                // Dieselbe Einblendung steht noch, oder es gab seit dem letzten Bild gleich mehrere.
                kills.saturating_sub(self.streak.count(at, self.game.gap()))
            }
        };
        let keys = self.game.keys();
        let kill = |_| {
            // Mehr als fünf Gegner hat eine Runde nicht, dann ist es ein Modus ohne Runden.
            if self.game == Game::Valorant && self.streak.count(at, self.game.gap()) == 5 {
                self.streak = Streak::default();
            }
            let mut report = self.streak.kill(at, self.game.gap(), keys, kills);
            if let Report::Event(event) = &mut report {
                event.wait += LAG;
            }
            report
        };
        (0..new).map(kill).collect()
    }
}

/// Sieht sich an, was seit dem letzten Mal in den Puffer kam, solange `playing` gilt.
pub fn watch(game: Game, recorder: &Recorder, reports: &Sender<Report>, playing: &dyn Fn() -> bool) -> io::Result<()> {
    let mut tally = Tally::new(game);
    let mut last = Instant::now();
    log("Sucht Kills im Bild");
    while playing() {
        // Ist das Spiel zu, soll ein offener Moment gleich gespeichert werden.
        if (0..30).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            !playing()
        }) {
            return Ok(());
        }
        let (header, new) = {
            let ring = recorder.ring.lock().unwrap();
            (ring.header(), ring.after(last))
        };
        let Some((newest, _)) = new.last() else { continue };
        last = *newest;
        look(game, &header, &new, |picture, at| {
            for report in tally.look(picture, at) {
                log("Kill im Bild erkannt");
                let _ = reports.send(report);
            }
        })?;
    }
    Ok(())
}

/// Packt von jedem Abschnitt das erste Bild aus. ffmpeg läuft dafür nur einen Moment und hinter dem Spiel zurück.
fn look(game: Game, header: &[u8], new: &[(Instant, Chunk)], mut each: impl FnMut(&Picture, Instant)) -> io::Result<()> {
    let (width, height, left, top) = game.part();
    let mut cmd = ffmpeg(&format!(
        "-threads 1 -filter_threads 1 -f mpegts -skip_frame nokey -i pipe:0 -map 0:v:0 \
         -vf crop=min(iw\\,ih*{width}/1080):ih*{height}/1080:{left}:ih*{top}/1080,scale={width}:{height} \
         -fps_mode passthrough -f rawvideo -pix_fmt rgb24 pipe:1"
    ));
    background(&mut cmd);
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    let (mut stdin, mut stdout) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    // `move`, damit stdout danach zu ist. Sonst wartete ffmpeg ewig, falls es noch ein Bild loswerden will.
    std::thread::scope(move |scope| {
        // Gleichzeitig lesen und schreiben, sonst warten beide Seiten aufeinander.
        scope.spawn(move || {
            let _ = stdin.write_all(header);
            for (_, chunk) in new {
                let _ = stdin.write_all(first_picture(chunk));
            }
        });
        let mut rgb = vec![0; width * height * 3];
        for (at, _) in new {
            if stdout.read_exact(&mut rgb).is_err() {
                break;
            }
            each(&Picture { width, rgb: &rgb }, *at);
        }
    });
    child.wait().map(drop)
}

/// Was von der Aufnahme eines Spiels zu halten ist.
#[derive(Debug, PartialEq)]
pub enum Look {
    /// Es kommen neue Bilder an.
    Moves,
    /// Nichts Neues, aber auf dem Bildschirm auch nicht, etwa in einem Menü.
    Same,
    /// Schwarz oder unverändert, und noch ist nicht klar, warum.
    Unclear,
    /// Schon lange schwarz, der Bildschirm auch.
    Dark,
    /// Auf dem Bildschirm ist etwas anderes zu sehen als in der Aufnahme.
    Wrong,
}

/// Vergleicht über die Zeit, was aufgenommen wird, mit dem, was auf dem Bildschirm zu sehen ist. Windows meldet keinen
/// Fehler, wenn eine Aufnahme schwarz ist oder hängt, und liefert dann oft sogar weiter Bilder, nur immer dasselbe.
#[derive(Default)]
pub struct Check {
    recorded: Vec<u8>,
    screen: Vec<u8>,
    /// Punkte, an denen sich auf dem Bildschirm etwas geändert hat, seit die Aufnahme steht.
    busy: Vec<bool>,
    /// Wie oft in Folge der Bildschirm der Aufnahme widersprach.
    proofs: u32,
    black: u32,
    /// Blicke, seit sich zuletzt etwas bewegt hat.
    quiet: u32,
}

/// Fürs Protokoll.
impl std::fmt::Display for Check {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} Blicke, {} Mal anders als der Bildschirm, {} Mal schwarz", self.quiet, self.proofs, self.black)
    }
}

impl Check {
    /// War beim letzten Blick alles in Bewegung?
    pub fn moving(&self) -> bool {
        self.quiet == 0
    }

    /// Sekunden bis zum nächsten Blick. Läuft alles, genügt es selten.
    pub fn pause(&self) -> u64 {
        match (self.proofs, self.quiet) {
            (1.., _) => 2,
            (0, 0) => 12,
            (0, quiet) => (3 * u64::from(quiet)).min(12),
        }
    }

    /// `recorded` ist das neueste Bild der Aufnahme, `screen` holt das vom Bildschirm und läuft nur, wenn sich in der Aufnahme nichts tut.
    pub fn look(&mut self, recorded: Vec<u8>, screen: impl FnOnce() -> Option<Vec<u8>>) -> Look {
        let black = black(&recorded);
        let moved = !self.recorded.is_empty() && !same(&recorded, &self.recorded);
        self.recorded = recorded;
        if moved {
            (self.proofs, self.screen, self.busy) = (0, Vec::new(), Vec::new());
        }
        if moved && !black {
            (self.black, self.quiet) = (0, 0);
            return Look::Moves;
        }
        self.quiet += 1;
        self.black = if black { self.black + 1 } else { 0 };
        if let Some(screen) = screen() {
            let alike = resemble(&screen, &self.recorded);
            let since = if self.screen.is_empty() { 0 } else { different(&screen, &self.screen) };
            // Stimmt das Bild, steht das Spiel einfach still. Ebenso, wenn sich auf dem Bildschirm nichts mehr tut: Dann ist die
            // Aufnahme nur nicht bis zum letzten Bild fertig.
            let calm = alike > 0.9 || !black && !self.screen.is_empty() && since <= FEW;
            self.busy.resize(screen.len(), false);
            self.busy.iter_mut().zip(screen.iter().zip(&self.screen)).for_each(|(busy, (a, b))| *busy |= a.abs_diff(*b) > 8);
            // Widersprechen muss auch der Teil des Bildschirms, in dem sich nichts tut: Der andere kann ein Video davor sein.
            let rest = || {
                let steady = |v: &[u8]| v.iter().zip(&self.busy).filter(|(_, busy)| !**busy).map(|(v, _)| *v).collect::<Vec<u8>>();
                let (now, then) = (steady(&screen), steady(&self.recorded));
                !flat(&then) && resemble(&now, &then) < 0.5
            };
            let proof = if black { different(&screen, &self.recorded) > MANY } else { since > MANY || alike < 0.5 && since > FEW && rest() };
            self.screen = screen;
            if calm {
                self.proofs = 0;
                return if self.black > 4 { Look::Dark } else { Look::Same };
            }
            // Die Aufnahme läuft etwas hinterher, deshalb zählt erst der zweite Widerspruch.
            self.proofs += u32::from(proof);
        }
        match (self.proofs, self.black) {
            (2.., _) => Look::Wrong,
            (_, 5..) => Look::Dark,
            _ => Look::Unclear,
        }
    }
}

/// Schwarz, vom Mauszeiger abgesehen? Selbst ein Spiel mit schwarzem Hintergrund hat mit Punkten, Zeit und Zielen mehr Helles.
fn black(gray: &[u8]) -> bool {
    !gray.is_empty() && gray.iter().filter(|v| **v > 2).count() < 10
}

fn different(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).filter(|(a, b)| a.abs_diff(**b) > 8).count()
}

/// So viele der 2304 Punkte ändert höchstens der Mauszeiger.
const FEW: usize = 64 * 36 / 100;
/// Mehr als eine Meldung oder ein Video, das jemand vor dem Spiel liegen hat.
const MANY: usize = 64 * 36 / 4;

fn same(a: &[u8], b: &[u8]) -> bool {
    different(a, b) <= FEW
}

fn flat(v: &[u8]) -> bool {
    let mean = v.iter().map(|x| f64::from(*x)).sum::<f64>() / v.len().max(1) as f64;
    v.iter().map(|x| (f64::from(*x) - mean).powi(2)).sum::<f64>() < v.len() as f64
}

/// Zeigen beide dasselbe? Von 1 für gleich bis -1 für das Gegenteil. Vergleicht nur, was heller ist als was: In HDR sind die Farben
/// auf dem Bildschirm andere als in der Aufnahme.
fn resemble(a: &[u8], b: &[u8]) -> f64 {
    let mean = |v: &[u8]| v.iter().map(|x| f64::from(*x)).sum::<f64>() / v.len() as f64;
    let (ma, mb) = (mean(a), mean(b));
    let sum = |f: &dyn Fn(f64, f64) -> f64| a.iter().zip(b).map(|(x, y)| f(f64::from(*x) - ma, f64::from(*y) - mb)).sum::<f64>();
    let (va, vb) = (sum(&|x, _| x * x), sum(&|_, y| y * y));
    // Ohne jeden Umriss zählt nur die Helligkeit.
    if va.min(vb) < a.len() as f64 {
        return f64::from(u8::from(same(a, b)));
    }
    sum(&|x, y| x * y) / (va * vb).sqrt()
}

/// Sieht sich einen Clip an, bevor er gespeichert wird. Der erste Abschnitt ist der Kopf, jeder weitere beginnt mit einem Keyframe.
/// `stuck` prüft, ob die Aufnahme gerade hängt.
pub fn judge(ts: &[Chunk], stuck: impl Fn() -> bool) -> io::Result<Content> {
    let len = ts.len();
    let show = |at: &[usize]| thumbs(&ts.iter().take(1).map(|header| &header[..]).chain(at.iter().map(|at| first_picture(&ts[*at]))).collect::<Vec<_>>());
    // Bewegt sich am Ende etwas, und so ist es fast immer, ist nach zwei Bildern alles klar. Ebenso, wenn nur das Spiel still steht.
    let mut at: Vec<usize> = (len.saturating_sub(2).max(1)..len).collect();
    let end = show(&at)?;
    let Some(last) = end.last() else { return Ok(Content::Fine) };
    let dark = black(last);
    if !same(&end[0], last) || !dark && !stuck() {
        return Ok(Content::Fine);
    }
    // Sonst über die ganze Länge verteilt und zum Ende hin dichter: Hing es dort, fehlt dem Clip höchstens noch einmal so viel.
    at.extend((1..len).rev().step_by(len.div_ceil(8)).chain((0..16).map_while(|i| (len - 1).checked_sub(1 << i).filter(|at| *at > 0))));
    at.sort_unstable();
    at.dedup();
    let pictures = show(&at)?;
    if pictures.iter().all(|picture| black(picture)) {
        return Ok(Content::Black);
    }
    // Ein dunkles Ende kann zum Spiel gehören. Und fehlt ein Bild, ist nicht klar, welches zu welchem Abschnitt gehört.
    if dark && !stuck() || pictures.len() != at.len() {
        return Ok(Content::Fine);
    }
    let still = pictures.iter().rev().take_while(|picture| same(picture, last)).count();
    Ok(Content::Stuck { from: if still == at.len() { 1 } else { at[at.len() - still - 1] + 1 } })
}

#[derive(Debug, PartialEq)]
pub enum Content {
    Fine,
    Black,
    /// Ab diesem Abschnitt bis zum Ende hing die Aufnahme.
    Stuck { from: usize },
}

/// Zeigen die letzten beiden Abschnitte dasselbe?
pub fn calm(ts: &[Chunk]) -> bool {
    let [header, .., before, last] = ts else { return false };
    thumbs(&[header, first_picture(before), first_picture(last)]).is_ok_and(|pictures| matches!(&pictures[..], [a, b] if same(a, b)))
}

/// Das neueste Bild in `ts`.
pub fn newest(ts: &[Chunk]) -> io::Result<Vec<u8>> {
    let [header, .., last] = ts else { return Ok(Vec::new()) };
    Ok(thumbs(&[header, first_picture(last)])?.pop().unwrap_or_default())
}

/// Alle Bilder aus dem Strom, verkleinert auf `THUMB`.
fn thumbs(stream: &[&[u8]]) -> io::Result<Vec<Vec<u8>>> {
    let mut cmd = ffmpeg(&format!("-threads 1 -filter_threads 1 -f mpegts -i pipe:0 -map 0:v:0 -fps_mode passthrough -vf {THUMB}"));
    background(&mut cmd);
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    let (mut stdin, stdout) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    let mut gray = Vec::new();
    std::thread::scope(|scope| {
        // Bei Fehlern ist die Pipe zu, dann kommt auch kein Bild heraus.
        scope.spawn(move || stream.iter().try_for_each(|part| stdin.write_all(part)));
        { stdout }.read_to_end(&mut gray)
    })?;
    child.wait()?;
    Ok(gray.as_chunks::<{ 64 * 36 }>().0.iter().map(|picture| picture.to_vec()).collect())
}

/// Bis zum zweiten Bild eines Abschnitts.
fn first_picture(chunk: &Chunk) -> &[u8] {
    let packets = chunk.as_chunks::<PACKET>().0;
    let second = packets.iter().skip(1).position(starts_picture).map_or(packets.len(), |at| at + 1);
    packets[..second].as_flattened()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ring::Ring;
    use std::process::Command;

    /// Nachgezeichnetes Spielbild in voller Größe.
    struct Screen(Vec<u8>);

    impl Screen {
        fn new() -> Self {
            // Unruhiger Hintergrund, wie ihn eine Pflasterstraße hat.
            Screen((0..1920 * 1080).flat_map(|i| { let v = 90 + (i / 1920 / 16 * 37 + i % 1920 / 16 * 53) % 60; [v as u8, v as u8, v as u8 - 10] }).collect())
        }

        fn fill(&mut self, xs: Range<usize>, ys: Range<usize>, color: [u8; 3]) {
            for y in ys {
                self.0[(y * 1920 + xs.start) * 3..(y * 1920 + xs.end) * 3].as_chunks_mut::<3>().0.fill(color);
            }
        }

        /// Senkrechte Striche, deren Abstände vom Namen abhängen.
        fn name(&mut self, x: usize, y: usize, name: &str) -> usize {
            name.bytes().fold(x, |x, letter| {
                self.fill(x..x + 3, y..y + 14, [255; 3]);
                self.fill(x..x + 8, y + letter as usize % 11..y + letter as usize % 11 + 3, [255; 3]);
                x + 9 + letter as usize % 4
            })
        }

        /// Kasten von Overwatch, `slot` 0 ist der neueste.
        fn kill_box(mut self, slot: usize, name: &str) -> Self {
            let half = 32 + name.len() * 6;
            let top = 751 + 35 * slot;
            self.fill(960 - half..960 + half, top..top + 29, [225, 70, 100]);
            self.fill(960 - half + 13..960 - half + 32, top + 6..top + 22, [255; 3]);
            self.name(960 - half + 44, top + 8, name);
            self
        }

        /// Eintrag in VALORANT. Bei einem Tod steht man rechts.
        fn feed(mut self, slot: usize, name: &str, died: bool) -> Self {
            let top = 95 + 40 * slot;
            let (own, enemy) = if died { (1690..1900, 1520..1690) } else { (1520..1750, 1750..1900) };
            self.fill(enemy, top..top + 34, [240, 85, 85]);
            self.fill(own.clone(), top..top + 34, [230, 235, 110]);
            self.fill(own.start + 2..own.end, top + 2..top + 32, [100, 190, 165]);
            self.name(1760, top + 10, name);
            self
        }

        fn rivals(mut self, word: usize) -> Self {
            let words = include_bytes!("../assets/rivals.gray");
            for (i, light) in words[word * 1080..][..1080].iter().enumerate() {
                let (x, y) = (1812 + i % 54 * 2, 512 + i / 54 * 2);
                self.fill(x..x + 2, y..y + 2, [*light, *light / 2, *light / 4]);
            }
            self
        }

        fn part(&self, game: Game) -> (usize, Vec<u8>) {
            let (width, height, left, top) = game.part();
            let left = if left == "iw-ow" { 1920 - width } else { (1920 - width) / 2 };
            (width, (top..top + height).flat_map(|y| self.0[(y * 1920 + left) * 3..][..width * 3].to_vec()).collect())
        }
    }

    /// Schalter der Ereignisse, die eine Folge von Bildern im Sekundentakt auslöst.
    fn keys(game: Game, screens: &[Screen]) -> Vec<&'static str> {
        let (mut tally, start) = (Tally::new(game), Instant::now());
        let reports = screens.iter().zip(0..).flat_map(|(screen, second)| {
            let (width, rgb) = screen.part(game);
            tally.look(&Picture { width, rgb: &rgb }, start + Duration::from_secs(second))
        });
        reports.map(|r| match r { Report::Event(e) => e.key, _ => "over" }).collect()
    }

    #[test]
    fn overwatch_counts_each_box_once() {
        let new = Screen::new;
        let fight = [new(), new().kill_box(0, "LUCKOUT"), new().kill_box(0, "LIGHTVOID").kill_box(1, "LUCKOUT"), new(),
            new().kill_box(0, "SEB").kill_box(1, "LIGHTVOID")];
        assert_eq!(keys(Game::Overwatch, &fight), ["ow.1", "ow.2", "ow.3"]);
        // Zwei gleiche Namen auf einmal sind zwei Kills, derselbe Name nach einer Weile ein neuer.
        let again = [new().kill_box(0, "SEB").kill_box(1, "SEB"), new(), new(), new(), new(), new().kill_box(0, "SEB")];
        assert_eq!(keys(Game::Overwatch, &again), ["ow.1", "ow.2", "ow.3"]);
        // Nach dem Tod sind es die Kästen des Gegners.
        let mut camera = new().kill_box(0, "LUCKOUT");
        camera.fill(0..1920, 125..143, [20; 3]);
        camera.fill(0..1920, 144..156, [230; 3]);
        assert_eq!(keys(Game::Overwatch, &[camera, new().kill_box(0, "LUCKOUT")]), [""; 0]);
    }

    #[test]
    fn valorant_counts_only_own_kills() {
        let new = Screen::new;
        let round = [new().feed(0, "Aiko", true), new().feed(0, "Aiko", false), new().feed(0, "Aiko", false).feed(1, "Killua", false),
            new().feed(0, "Killua", false)];
        assert_eq!(keys(Game::Valorant, &round), ["val.1", "val.2"]);
        assert_eq!(keys(Game::Valorant, &[new().feed(0, "Aiko", true)]), [""; 0]);
        let names = ["Aiko", "Killua", "SEB", "LUCKOUT", "Moritz", "Xerxes"];
        let many: Vec<_> = (0..names.len() * 9).map(|i| if i % 9 == 0 { new().feed(0, names[i / 9], false) } else { new() }).collect();
        assert_eq!(keys(Game::Valorant, &many), ["val.1", "val.2", "val.3", "val.4", "val.5", "val.1"]);
    }

    #[test]
    fn rivals_reads_the_banner() {
        let new = Screen::new;
        for word in 0..5 {
            let (width, rgb) = new().rivals(word).part(Game::Rivals);
            assert_eq!(rivals(&Picture { width, rgb: &rgb }), Some(word as u64 + 2));
        }
        // Dazwischen blieb ein Bild lang keine Zeit für TRIPLE!.
        let fight = [new(), new().rivals(0), new().rivals(0), new().rivals(2), new()];
        assert_eq!(keys(Game::Rivals, &fight), ["mr.1", "mr.2", "mr.3", "mr.4"]);
        let two = [new().rivals(1), new(), new(), new(), new(), new().rivals(0)];
        assert_eq!(keys(Game::Rivals, &two), ["mr.1", "mr.2", "mr.3", "mr.1", "mr.2"]);
    }

    #[test]
    fn black_means_nothing_but_the_cursor() {
        let check = |boxes: &str| {
            let source = format!("color=black:s=1920x1080:r=5{boxes}");
            let args = "-c:v libx264 -preset ultrafast -pix_fmt yuv420p -t 2 -g 5 -bf 0 -f mpegts -".split(' ');
            let stream = Command::new("ffmpeg").args("-loglevel error -f lavfi -i".split(' ')).arg(source).args(args).output().unwrap().stdout;
            let mut ring = Ring::new(Duration::from_secs(60));
            stream.as_chunks::<PACKET>().0.iter().for_each(|p| { ring.push(p); });
            black(&newest(&ring.snapshot(Duration::from_secs(1)).unwrap()).unwrap())
        };
        assert!(check(""));
        assert!(check(",drawbox=905:607:48:48:white:fill"));
        // Dunkles Szenario: nur Ziele, Punkte und Zeit.
        assert!(!check(",drawbox=905:607:48:48:red:fill,drawbox=300:200:48:48:red:fill,drawbox=900:20:140:30:gray:fill"));
    }

    /// Bild mit `bright` hellen von 2304 Punkten, der Rest dunkelgrau.
    fn picture(bright: usize) -> Vec<u8> {
        (0..64 * 36).map(|i| if i < bright { 200 } else { 40 }).collect()
    }

    /// Eine Szene, in der sich je nach `time` alles woanders befindet.
    fn scene(time: u64) -> Vec<u8> {
        let mut state = time + 1;
        let mut blocks = Vec::new();
        blocks.resize_with(16 * 9, || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (state >> 56) as u8
        });
        (0..64 * 36).map(|i| blocks[i / 64 / 4 * 16 + i % 64 / 4]).collect()
    }

    #[test]
    fn notices_a_frozen_recording_even_if_the_cursor_moves() {
        let mut check = Check::default();
        let cursor = |at: usize| { let mut menu = picture(500); menu[at..at + 3].fill(255); menu };
        // Das Menü steht, in der Aufnahme bewegt sich nur der Mauszeiger, auf dem Bildschirm läuft das Spiel.
        let looks: Vec<Look> = (0..4).map(|i| check.look(cursor(600 + 90 * i), || Some(scene(i as u64)))).collect();
        assert_eq!(looks, [Look::Unclear, Look::Unclear, Look::Wrong, Look::Wrong]);
        // Sobald sich etwas tut, ist alles wieder gut.
        assert_eq!(check.look(picture(1200), || unreachable!()), Look::Moves);
        assert_eq!(check.pause(), 12);
    }

    #[test]
    fn notices_it_even_if_little_moves_in_the_game() {
        // Beim Zielen vor einer leeren Wand ändern sich nur ein paar Ziele, dem Menü ähnelt es trotzdem nie.
        let mut check = Check::default();
        let wall = |i: usize| { let mut wall = scene(5); wall[300 * i..300 * i + 40].fill(0); wall };
        let looks: Vec<Look> = (0..3).map(|i| check.look(picture(500), || Some(wall(i)))).collect();
        assert_eq!(looks, [Look::Unclear, Look::Unclear, Look::Wrong]);
    }

    #[test]
    fn notices_it_in_the_dark() {
        // Ein dunkles Menü hängt, und im dunklen Spiel dahinter sind nur wenige Stellen hell.
        let dark = |i: usize| { let mut gray = vec![12; 64 * 36]; (0..12).for_each(|k| gray[(i * 977 + k * 191) % 2290..][..12].fill(150)); gray };
        let mut check = Check::default();
        assert!((1..6).any(|i| check.look(dark(0), || Some(dark(i))) == Look::Wrong));
    }

    #[test]
    fn notices_it_within_a_few_looks_if_much_moves() {
        // Wie das Testspiel in `tests/bild/spiel.c`: Ein heller Balken springt, und der Hintergrund wechselt die Helligkeit.
        let frame = |n: usize, color: f32| (0..64 * 36).map(|i| {
            let left = n * 37 % 97 * 32 / 97;
            let light = if (left..left + 32).contains(&(i % 64)) { 1.0 } else { 0.2 + 0.3 * (n * 53 % 89) as f32 / 89.0 };
            (255.0 * color * light) as u8
        }).collect::<Vec<u8>>();
        for start in 0..200 {
            let mut check = Check::default();
            let menu = frame(start, 0.114);
            let looks = (1..).find(|i| check.look(menu.clone(), || Some(frame(start + 1 + i * 36, 0.299))) == Look::Wrong);
            assert!(looks <= Some(5), "{start}: {looks:?} Blicke");
        }
    }

    #[test]
    fn a_menu_is_no_frozen_recording() {
        // In HDR ist auf dem Bildschirm alles heller, und in der Ecke läuft noch ein Video von Discord.
        let hdr = |i: u64| scene(7).iter().enumerate().map(|(at, v)| if at % 64 < 16 && at < 64 * 9 { scene(i)[at] } else { 90 + v / 2 }).collect::<Vec<u8>>();
        let mut check = Check::default();
        for i in 0..20 {
            assert_ne!(check.look(scene(7), || Some(hdr(i))), Look::Wrong);
        }
        assert_eq!(check.pause(), 12);
        // Ohne das Video ist nach einem Blick alles klar. Beim Speichern zählt das.
        assert_eq!(Check::default().look(scene(7), || Some(hdr(7))), Look::Same);
        // Das Menü hat gewechselt, und danach kam kein Bild mehr: Die Aufnahme zeigt noch das alte.
        let mut check = Check::default();
        let looks: Vec<Look> = (0..4).map(|_| check.look(scene(7), || Some(scene(8)))).collect();
        assert_eq!(looks, [Look::Unclear, Look::Same, Look::Same, Look::Same]);
        // Ein großes Video vor dem Menü.
        let over = |i: u64| scene(7).iter().enumerate().map(|(at, v)| if at % 64 < 27 && at < 64 * 20 { scene(i)[at] } else { *v }).collect::<Vec<u8>>();
        let mut check = Check::default();
        assert!((0..20).all(|i| check.look(scene(7), || Some(over(i))) != Look::Wrong));
        // Ein Ladebildschirm ohne Umrisse, und davor wechselt in Discord, wer spricht.
        let names = |i: usize| { let mut gray = vec![90; 64 * 36]; gray[i % 9 * 60..i % 9 * 60 + 60].fill(200); gray };
        let mut check = Check::default();
        assert!((0..20).all(|i| check.look(vec![90; 64 * 36], || Some(names(i))) != Look::Wrong));
    }

    #[test]
    fn notices_a_black_recording() {
        let black = || vec![0; 64 * 36];
        let looks = |screen: &dyn Fn(u64) -> Vec<u8>| { let mut check = Check::default(); (0..5).map(|i| check.look(black(), || Some(screen(i)))).collect::<Vec<Look>>() };
        assert_eq!(looks(&scene)[..2], [Look::Unclear, Look::Wrong]);
        // Ein Ladebildschirm ist überall schwarz, aber nicht ewig.
        assert_eq!(looks(&|_| black())[3..], [Look::Same, Look::Dark]);
        // Davor zeigt Discord, wer spricht.
        assert_eq!(looks(&|_| { let mut names = black(); names[..50].fill(200); names })[3..], [Look::Unclear, Look::Dark]);
        let mut check = Check::default();
        check.look(black(), || None);
        assert_eq!(check.look(picture(900), || unreachable!()), Look::Moves);
    }

    /// Steht das Bild, sieht das schon der Puffer an der Größe der Bilder, mit dem echten Encoder und samt Ton.
    #[test]
    fn the_buffer_notices_a_still_picture() {
        let still = |source: &str| {
            let args = "-f lavfi -i sine -shortest -c:v libx264 -preset superfast -tune zerolatency -threads 4 -b:v 8M -maxrate 8M -bufsize 8M \
                -pix_fmt yuv420p -g 120 -force_key_frames expr:gte(t,n_forced) -bf 0 -c:a aac -f mpegts -";
            let stream = Command::new("ffmpeg").args("-loglevel error -f lavfi -i".split(' ')).arg(source).args(args.split_whitespace()).output().unwrap().stdout;
            let mut ring = Ring::new(Duration::from_secs(60));
            stream.as_chunks::<PACKET>().0.iter().for_each(|p| { ring.push(p); });
            (ring.still().is_some(), calm(&ring.snapshot(Duration::from_secs(2)).unwrap()))
        };
        assert_eq!((true, true), still("mandelbrot=s=640x360:r=60,trim=end_frame=1,loop=300:1"));
        assert_eq!((true, true), still("mandelbrot=s=640x360:r=60,trim=duration=3,tpad=stop_duration=3:stop_mode=clone"));
        assert_eq!((false, false), still("mandelbrot=s=640x360:r=60,trim=duration=4"));
        // Zuletzt bewegt es sich wieder.
        assert!(!still("testsrc2=s=640x360:r=60:d=4,tpad=start_duration=3:start_mode=clone").0);
        // Ein Schwenk sieht nach der Größe der Bilder oft still aus. Dann zählt der Vergleich.
        assert!(!still("mandelbrot=s=1280x360:r=60,trim=end_frame=1,loop=300:1,crop=640:360:'mod(t*60,640)':0").1);
    }

    #[test]
    fn judges_a_clip_before_saving_it() {
        let clip = |source: &str, stuck: bool| {
            let args = "-c:v libx264 -preset ultrafast -pix_fmt yuv420p -g 5 -bf 0 -f mpegts -".split(' ');
            let stream = Command::new("ffmpeg").args("-loglevel error -f lavfi -i".split(' ')).arg(source).args(args).output().unwrap().stdout;
            let mut ring = Ring::new(Duration::from_secs(60));
            stream.as_chunks::<PACKET>().0.iter().for_each(|p| { ring.push(p); });
            let ts = ring.snapshot(Duration::from_secs(60)).unwrap();
            (judge(&ts, || stuck).unwrap(), newest(&ts).unwrap()[0])
        };
        assert_eq!(clip("color=black:s=640x360:r=5:d=20", false).0, Content::Black);
        // Steht das Spiel selbst still, ist alles in Ordnung.
        assert_eq!(clip("color=gray:s=640x360:r=5:d=20", false).0, Content::Fine);
        assert_eq!(clip("color=gray:s=640x360:r=5:d=20", true).0, Content::Stuck { from: 1 });
        assert_eq!(clip("testsrc2=s=640x360:r=5:d=20", true).0, Content::Fine);
        // Nach 12 von 20 Sekunden hängt das Bild. Mehr als die ersten zwölf Abschnitte darf nicht übrig bleiben.
        let (seen, _) = clip("testsrc2=s=640x360:r=5:d=12,tpad=stop_duration=8:stop_mode=clone", true);
        assert!(matches!(seen, Content::Stuck { from: 9..=13 }), "{seen:?}");
        // Zuletzt schwarz, obwohl das Spiel zu sehen ist.
        let (seen, _) = clip("testsrc2=s=640x360:r=5:d=12,tpad=stop_duration=8:color=black", true);
        assert!(matches!(seen, Content::Stuck { from: 9..=13 }), "{seen:?}");
        // Zuletzt hell: Der Clip ist in Ordnung, und es zählt das neueste Bild.
        let (seen, newest) = clip("color=black:s=640x360:r=5:d=18,tpad=stop_duration=2:color=white", false);
        assert_eq!(seen, Content::Fine);
        assert!(newest > 200, "{newest}");
    }

    #[test]
    fn looks_at_keyframes_from_the_buffer() {
        let file = std::env::temp_dir().join(format!("clipper-sicht-{}.rgb", std::process::id()));
        let screens = [Screen::new(), Screen::new().kill_box(0, "LUCKOUT"), Screen::new().kill_box(0, "SEB").kill_box(1, "LUCKOUT"), Screen::new()];
        std::fs::write(&file, screens.map(|s| s.0).concat()).unwrap();
        let stream = Command::new("ffmpeg").args("-loglevel error -f rawvideo -pix_fmt rgb24 -s 1920x1080 -r 1 -i".split(' ')).arg(&file)
            .args("-r 5 -c:v libx264 -preset ultrafast -pix_fmt yuv420p -s 1280x720 -g 5 -bf 0 -f mpegts -".split(' ')).output().unwrap().stdout;
        std::fs::remove_file(&file).unwrap();
        let mut ring = Ring::new(Duration::from_secs(60));
        let start = Instant::now().checked_sub(Duration::from_secs(60)).unwrap();
        stream.as_chunks::<PACKET>().0.iter().for_each(|p| { ring.push(p); });
        // Den letzten Abschnitt schreibt die Aufnahme noch.
        let new = ring.after(start);
        assert_eq!(new.len(), 3);
        assert_eq!(ring.after(new[1].0).len(), 1);
        let (mut tally, mut found) = (Tally::new(Game::Overwatch), Vec::new());
        look(Game::Overwatch, &ring.header(), &new, |p, at| found.push((tally.look(p, at).len(), at))).unwrap();
        assert_eq!(found, [(0, new[0].0), (1, new[1].0), (1, new[2].0)]);
    }
}
