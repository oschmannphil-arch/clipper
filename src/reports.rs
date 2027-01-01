//! Was Spiele von sich aus melden. Gelesen werden nur ihre offiziellen Schnittstellen, nie ihr Speicher.
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use chrono::{Local, NaiveDateTime, NaiveTime};
use serde_json::Value;

use crate::capture::{command, log};
use crate::moments::{AFTER, Event, LATE, Moment, Report, Streak};
use crate::recorder::Recorder;
use crate::settings::KOVAAKS;
use crate::sight::{self, Game};
use crate::text::{say, t};

const COUNTER_STRIKE: &str = "cs.";
const DOTA: &str = "dota.";
const KOVAAK: &str = "kovaak.";
const LEAGUE: &str = "lol.";
const ROCKET_LEAGUE: &str = "rl.";
const OVERWATCH: &str = "ow.";
const VALORANT: &str = "val.";
const RIVALS: &str = "mr.";

/// Hier melden sich die Spiele von Valve.
const VALVE_PORT: u16 = 47810;
const LEAGUE_PORT: u16 = 2999;
const ROCKET_LEAGUE_PORT: u16 = 49123;

fn any(on: &BTreeSet<String>, prefix: &str) -> bool {
    on.iter().any(|key| key.starts_with(prefix))
}

/// Hört dem laufenden Spiel zu, solange dafür ein Schalter an ist.
pub fn watch(recorder: &Recorder, reports: &Sender<Report>) {
    loop {
        if let Some(game) = recorder.game() {
            let listen = |prefix: &str| {
                let playing = || recorder.game().as_ref() == Some(&game) && any(&recorder.settings.lock().unwrap().auto.on, prefix);
                if !playing() {
                    return;
                }
                let result = match prefix {
                    COUNTER_STRIKE => valve(VALVE_PORT, reports, &playing, Round::read),
                    DOTA => valve(VALVE_PORT, reports, &playing, Dota::read),
                    OVERWATCH => sight::watch(Game::Overwatch, recorder, reports, &playing),
                    VALORANT => sight::watch(Game::Valorant, recorder, reports, &playing),
                    RIVALS => sight::watch(Game::Rivals, recorder, reports, &playing),
                    KOVAAK => kovaak(reports, &playing),
                    LEAGUE => league(LEAGUE_PORT, reports, &playing),
                    _ => rocket_league(chosen_port(&rocket_league_files()), reports, &playing),
                };
                // Vor dem Start einer Partie ist niemand da.
                if let Err(e) = result && !matches!(e.kind(), ErrorKind::ConnectionRefused | ErrorKind::TimedOut) {
                    log(&format!("{game}: {e}"));
                }
                // Das Spiel ist zu oder die Partie vorbei: Einen offenen Moment gleich sichern, solange er im Puffer ist.
                let now = Instant::now();
                let _ = reports.send(Report::Over(now.checked_sub(LATE).unwrap_or(now)));
            };
            match game.to_lowercase().replace([' ', '-'], "").as_str() {
                "counterstrikeglobaloffensive" | "counterstrike2" | "cs2" => listen(COUNTER_STRIKE),
                "fpsaimtrainer" => listen(KOVAAK),
                "leagueoflegends" => listen(LEAGUE),
                "rocketleague" => listen(ROCKET_LEAGUE),
                "dota2beta" | "dota2" => listen(DOTA),
                "overwatch" | "overwatch2" => listen(OVERWATCH),
                "valorant" | "valorantwin64shipping" => listen(VALORANT),
                // Epic hängt an den Ordner noch ein paar Zeichen an.
                name if name.starts_with("marvelrivals") || name == "marvelwin64shipping" => listen(RIVALS),
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_secs(3));
    }
}

/// Manche Spiele schicken Zahlen als Text.
fn number(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

/// Auf diesem PC, `Err`, wenn dort niemand zuhört.
fn dial(port: u16) -> std::io::Result<TcpStream> {
    TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(1))
}

pub fn kills(n: u64) -> &'static str {
    match n {
        1 => "Kill",
        2 => t("Doppel-Kill", "Double kill"),
        3 => t("Dreifach-Kill", "Triple kill"),
        4 => t("Vierfach-Kill", "Quadra kill"),
        5 => t("Fünffach-Kill", "Penta kill"),
        _ => t("Sechsfach-Kill", "Hexa kill"),
    }
}

// ---------- Counter-Strike 2 ----------

/// Bis die Runde vorbei ist, kann immer noch ein Kill kommen.
const ROUND: Duration = Duration::from_secs(600);

#[derive(Default)]
struct Round {
    known: bool,
    over: bool,
    kills: u64,
    headshots: u64,
    /// Unbekannt, bis das Spiel zum ersten Mal den eigenen Stand schickt.
    mvps: Option<u64>,
    bomb: String,
    first_kill: Option<Instant>,
}

impl Round {
    fn read(&mut self, state: &Value, now: Instant) -> Vec<Report> {
        let mut out = Vec::new();
        // Beim Start kennen wir den Stand noch nicht, was schon war, ist kein neues Ereignis.
        let fresh = !std::mem::replace(&mut self.known, true);
        let mut push = |key, title, rank, since, wait| {
            if !fresh {
                out.push(Report::Event(Event { key, title, rank, since, at: now, wait }));
            }
        };
        let (player, round) = (&state["player"], &state["round"]);
        // Wer tot ist, schaut anderen zu. Deren Kills sind nicht die eigenen.
        let own = player["steamid"].is_string() && player["steamid"] == state["provider"]["steamid"];
        let alive = own && number(&player["state"]["health"]) != Some(0);
        let over = !alive || round["phase"] != "live";

        let bomb = round["bomb"].as_str().unwrap_or("");
        if bomb != self.bomb {
            match bomb {
                "planted" => push("cs.bomb", t("Bombe gelegt", "Bomb planted"), 3, now, AFTER),
                "defused" => push("cs.bomb", t("Bombe entschärft", "Bomb defused"), 4, now, AFTER),
                _ => {}
            }
            self.bomb = bomb.to_string();
        }
        if own {
            let mvps = number(&player["match_stats"]["mvps"]);
            if self.mvps.is_some() && mvps > self.mvps {
                push("cs.mvp", "MVP", 5, self.first_kill.unwrap_or(now), AFTER);
            }
            self.mvps = mvps.or(self.mvps);

            let kills_now = number(&player["state"]["round_kills"]).unwrap_or(0).min(99);
            let headshots = number(&player["state"]["round_killhs"]).unwrap_or(0);
            if kills_now < self.kills {
                (self.kills, self.headshots, self.first_kill) = (0, 0, None);
            }
            let wait = if over { AFTER } else { ROUND };
            for n in self.kills + 1..=kills_now {
                let first = *self.first_kill.get_or_insert(now);
                let key = ["cs.1", "cs.2", "cs.3", "cs.4", "cs.5"][n.min(5) as usize - 1];
                push(key, kills(n.min(5)), 10 + n.min(5) as u8, first, wait);
            }
            if headshots > self.headshots {
                push("cs.headshot", t("Kopfschuss", "Headshot"), 6, now, wait);
            }
            (self.kills, self.headshots) = (kills_now, headshots);
        }
        if over && !self.over {
            out.push(Report::Over(now));
        }
        self.over = over;
        out
    }
}

/// Eine Anfrage des Spiels, `None` bei allem anderen.
fn posted(stream: TcpStream) -> Option<Value> {
    const LIMIT: u64 = 1 << 20;
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(1))).ok()?;
    let mut reader = BufReader::new(stream.take(LIMIT));
    let mut length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim().to_lowercase();
        if line.is_empty() {
            break;
        }
        // Das schicken nur Browser mit. Eine Webseite soll keine Clips auslösen.
        if line.starts_with("origin:") {
            return None;
        }
        if let Some(value) = line.strip_prefix("content-length:") {
            length = value.trim().parse().ok().filter(|n| *n < LIMIT)?;
        }
    }
    let mut body = vec![0; length as usize];
    reader.read_exact(&mut body).ok()?;
    let answer = b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
    reader.into_inner().into_inner().write_all(answer).ok()?;
    serde_json::from_slice(&body).ok()
}

/// Valves Spiele schicken ihren Stand, sobald sich etwas ändert. `read` macht daraus Ereignisse.
fn valve<T: Default>(port: u16, reports: &Sender<Report>, playing: &dyn Fn() -> bool, read: fn(&mut T, &Value, Instant) -> Vec<Report>) -> std::io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    listener.set_nonblocking(true)?;
    let mut game = T::default();
    while playing() {
        match listener.accept() {
            Ok((stream, _)) => {
                if let Some(state) = posted(stream) {
                    read(&mut game, &state, Instant::now()).into_iter().for_each(|r| drop(reports.send(r)));
                }
            }
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    Ok(())
}

// ---------- Dota 2 ----------

#[derive(Default)]
struct Dota {
    /// Unbekannt, bis das Spiel zum ersten Mal den eigenen Stand schickt.
    kills: Option<u64>,
    streak: Streak,
    won: Option<bool>,
}

impl Dota {
    fn read(&mut self, state: &Value, now: Instant) -> Vec<Report> {
        const KEYS: [&str; 5] = ["dota.1", "dota.2", "dota.3", "dota.4", "dota.5"];
        let titles = |n| match n {
            4 => "Ultra-Kill",
            5 => "Rampage",
            n => kills(n),
        };
        let player = &state["player"];
        // Beim Zuschauen stehen hier alle Spieler statt des eigenen.
        let Some(total) = number(&player["kills"]) else { return Vec::new() };
        let before = self.kills.replace(total).unwrap_or(total);
        let gap = Duration::from_secs(18); // so rechnet Dota selbst
        let mut out: Vec<Report> = (before..total).map(|_| self.streak.kill(now, gap, &KEYS, titles)).collect();
        let over = state["map"]["game_state"] == "DOTA_GAMERULES_STATE_POST_GAME";
        let won = over && player["team_name"].is_string() && player["team_name"] == state["map"]["win_team"];
        if self.won.replace(won) == Some(false) && won {
            out.push(Report::Event(Event { key: "dota.win", title: t("Sieg", "Victory"), rank: 2, since: now, at: now, wait: AFTER }));
        }
        out
    }
}

// ---------- League of Legends ----------

struct Match {
    me: String,
    /// Nummer des letzten bekannten Ereignisses, `None` vor der ersten Antwort.
    seen: Option<i64>,
    kills: Vec<Instant>,
}

impl Match {
    fn read(&mut self, answer: &Value, now: Instant) -> Vec<Report> {
        let Some(events) = answer["Events"].as_array() else { return Vec::new() };
        let id = |e: &Value| e["EventID"].as_i64().unwrap_or(-1);
        let newest = events.iter().map(id).max().unwrap_or(-1);
        let Some(seen) = self.seen.replace(newest) else { return Vec::new() };
        let mut out = Vec::new();
        for event in events.iter().filter(|e| id(e) > seen) {
            let mine = |field: &str| event[field] == self.me.as_str();
            let helped = || event["Assisters"].as_array().is_some_and(|names| names.iter().any(|n| *n == self.me.as_str()));
            let wait = Duration::from_secs(10); // so viel Zeit lässt League für den nächsten Kill der Serie
            let (key, title, rank, since, wait) = match event["EventName"].as_str().unwrap_or("") {
                "ChampionKill" if mine("KillerName") => {
                    self.kills.push(now);
                    ("lol.1", kills(1), 11, now, wait)
                }
                "Multikill" if mine("KillerName") => {
                    let n = number(&event["KillStreak"]).unwrap_or(2).clamp(2, 5);
                    let first = self.kills.iter().rev().nth(n as usize - 1).copied().unwrap_or(now);
                    let key = ["lol.2", "lol.3", "lol.4", "lol.5"][n as usize - 2];
                    // Für den fünften sind es 30 Sekunden.
                    (key, kills(n), 10 + n as u8, first, if n == 4 { wait * 3 } else { wait })
                }
                "FirstBlood" if mine("Recipient") => ("lol.first", "First Blood", 12, now, wait),
                "Ace" if mine("Acer") => ("lol.ace", "Ace", 13, now, wait),
                "DragonKill" if mine("KillerName") || helped() => ("lol.epic", t("Drache", "Dragon"), 3, now, AFTER),
                "BaronKill" if mine("KillerName") || helped() => ("lol.epic", "Baron", 4, now, AFTER),
                _ => continue,
            };
            out.push(Report::Event(Event { key, title, rank, since, at: now, wait }));
        }
        out
    }
}

fn league(port: u16, reports: &Sender<Report>, playing: &dyn Fn() -> bool) -> std::io::Result<()> {
    dial(port)?; // spart im Client, wo noch niemand antwortet, das curl
    let ask = |path: &str, extra: &[&str]| {
        // Das Zertifikat hat sich das Spiel selbst ausgestellt, und die Anfrage verlässt den PC nicht.
        let mut cmd = command("curl");
        cmd.args(["-s", "-k", "-N", "--noproxy", "*", "--max-time", "3"]).args(extra);
        cmd.arg(format!("https://127.0.0.1:{port}/liveclientdata/{path}")).stdin(Stdio::null()).stderr(Stdio::null());
        cmd
    };
    // Vor der Partie antwortet niemand, beim Zuschauen ist der Name leer.
    let name: Option<String> = serde_json::from_slice(&ask("activeplayername", &[]).output()?.stdout).ok();
    let Some(me) = name.as_deref().and_then(|n| n.split('#').next()).filter(|n| !n.is_empty()) else { return Ok(()) };
    let mut game = Match { me: me.to_string(), seen: None, kills: Vec::new() };
    // Ein einziges curl fragt eine Stunde lang jede Sekunde nach, statt jedes Mal neu zu starten.
    let mut child = ask("eventdata#[1-3600]", &["--rate", "1/s", "--fail-early"]).stdout(Stdio::piped()).spawn()?;
    let answers = serde_json::Deserializer::from_reader(BufReader::new(child.stdout.take().unwrap())).into_iter::<Value>();
    for answer in answers.map_while(Result::ok).take_while(|_| playing()) {
        game.read(&answer, Instant::now()).into_iter().for_each(|r| drop(reports.send(r)));
    }
    let _ = child.kill();
    child.wait().map(drop)
}

// ---------- KovaaK's ----------

/// So viel zeigt der Clip vor dem Start und nach dem Ende eines Szenarios.
const RUN_BEFORE: Duration = Duration::from_secs(2);
const RUN_AFTER: Duration = Duration::from_secs(3);

/// Nach jedem Szenario legt das Spiel eine Datei an: `<Szenario> - Challenge - 2026.12.31-17.37.42 Stats.csv`.
/// Die Zeit im Namen ist das Ende.
fn run_end(name: &str) -> Option<NaiveDateTime> {
    let name = name.strip_suffix(" Stats.csv")?;
    NaiveDateTime::parse_from_str(name.get(name.len().checked_sub(19)?..)?, "%Y.%m.%d-%H.%M.%S").ok()
}

/// Name, Dauer und Punkte, `None`, solange das Spiel noch schreibt.
fn run(csv: &str, end: NaiveDateTime) -> Option<(String, Duration, f64)> {
    let field = |key: &str| csv.lines().filter_map(|line| line.split_once(',')).find(|(k, _)| k.trim_end_matches(':') == key).map(|(_, v)| v.trim());
    let start = NaiveTime::parse_from_str(field("Challenge Start")?, "%H:%M:%S%.f").ok()?;
    // Ein Szenario kann über Mitternacht gehen.
    let seconds = (end.time() - start).num_seconds().rem_euclid(24 * 3600);
    Some((field("Scenario")?.to_string(), Duration::from_secs(seconds as u64), field("Score")?.parse().ok()?))
}

fn kovaak(reports: &Sender<Report>, playing: &dyn Fn() -> bool) -> std::io::Result<()> {
    let folder = steam_libraries().into_iter().map(|c| c.join(KOVAAKS).join("FPSAimTrainer/stats")).find(|f| f.is_dir());
    // Den Ordner gibt es erst nach dem ersten Szenario.
    folder.map_or(Ok(()), |folder| kovaak_in(&folder, reports, playing))
}

fn kovaak_in(folder: &Path, reports: &Sender<Report>, playing: &dyn Fn() -> bool) -> std::io::Result<()> {
    let mut last = Local::now().naive_local();
    let mut seen = None;
    while playing() {
        // Hier liegen oft Tausende Dateien. Der Ordner ändert sich nur, wenn eine dazukommt.
        let changed = std::fs::metadata(folder)?.modified()?;
        if seen != Some(changed) {
            let names = std::fs::read_dir(folder)?.filter_map(|entry| entry.ok()?.file_name().into_string().ok());
            let mut new: Vec<_> = names.filter_map(|name| Some((run_end(&name)?, name))).filter(|(end, _)| *end > last).collect();
            new.sort();
            seen = Some(changed);
            for (end, name) in new {
                let ago = (Local::now().naive_local() - end).to_std().unwrap_or_default();
                let csv = std::fs::read(folder.join(&name)).unwrap_or_default();
                let Some((title, length, score)) = run(&String::from_utf8_lossy(&csv), end) else {
                    if ago < Duration::from_secs(10) {
                        seen = None; // gleich noch einmal
                        break;
                    }
                    log(&format!("KovaaK's: {name} nicht lesbar"));
                    last = end;
                    continue;
                };
                last = end;
                // Gleich wieder abgebrochen
                if score <= 0.0 || length < Duration::from_secs(5) {
                    continue;
                }
                let now = Instant::now();
                let end = now.checked_sub(ago).unwrap_or(now) + RUN_AFTER;
                std::thread::sleep(end.saturating_duration_since(now));
                let from = end.checked_sub(RUN_BEFORE + length + RUN_AFTER).unwrap_or(end);
                let _ = reports.send(Report::Scene(Moment::scene(KOVAAKS, title, from, end)));
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    Ok(())
}

// ---------- Rocket League ----------

#[derive(Default)]
struct Camera {
    /// Name und Nummer des Spielers, den sie zuletzt gezeigt hat. Außerhalb von Wiederholungen ist man das selbst.
    me: Option<(Value, Value)>,
    replay: bool,
}

impl Camera {
    fn read(&mut self, message: &Value, now: Instant) -> Option<Report> {
        let data = match &message["Data"] {
            Value::String(text) => serde_json::from_str(text).ok()?,
            data => data.clone(),
        };
        let who = |player: &Value| Some((player["Name"].clone(), player["Shortcut"].clone()));
        // In der Wiederholung meldet das Spiel dasselbe Tor noch einmal.
        let mine = |player: &Value| !self.replay && self.me.is_some() && who(player) == self.me;
        let (key, title, rank) = match message["Event"].as_str()? {
            "UpdateState" => {
                let game = &data["Game"];
                self.replay = game["bReplay"] == true;
                if game["bHasTarget"] == true && !self.replay {
                    self.me = who(&game["Target"]);
                }
                return None;
            }
            "GoalScored" if mine(&data["Scorer"]) => ("rl.goal", t("Tor", "Goal"), 11),
            "CrossbarHit" if mine(&data["BallLastTouch"]["Player"]) => ("rl.crossbar", t("Lattentreffer", "Crossbar"), 4),
            "StatfeedEvent" if mine(&data["MainTarget"]) => match data["EventName"].as_str()? {
                "HatTrick" => ("rl.goal", "Hattrick", 12),
                "Save" => ("rl.save", t("Parade", "Save"), 9),
                "EpicSave" => ("rl.save", t("Epische Parade", "Epic save"), 10),
                "Demolish" => ("rl.demo", t("Abriss", "Demolition"), 5),
                _ => return None,
            },
            "MatchEnded" => ("rl.end", t("Spielende", "Match end"), 2),
            _ => return None,
        };
        Some(Report::Event(Event { key, title, rank, since: now, at: now, wait: AFTER }))
    }
}

fn rocket_league(port: u16, reports: &Sender<Report>, playing: &dyn Fn() -> bool) -> std::io::Result<()> {
    let stream = dial(port)?;
    // Im Menü schickt das Spiel nichts, dann verbindet sich `watch` einfach neu.
    stream.set_read_timeout(Some(Duration::from_secs(20)))?;
    let mut camera = Camera::default();
    let messages = serde_json::Deserializer::from_reader(BufReader::new(stream)).into_iter::<Value>();
    for message in messages.map_while(Result::ok).take_while(|_| playing()) {
        if let Some(report) = camera.read(&message, Instant::now()) {
            let _ = reports.send(report);
        }
    }
    Ok(())
}

// ---------- Schnittstellen einschalten ----------

const VALVE_FILE: &str = "gamestate_integration_clipper.cfg";

/// `data` ist, was das Spiel schicken soll.
fn valve_config(data: &[&str]) -> String {
    let data: String = data.iter().map(|d| format!("        \"{d}\" \"1\"\n")).collect();
    format!(
        r#""clipper"
{{
    "uri" "http://127.0.0.1:{VALVE_PORT}"
    "timeout" "2.0"
    "buffer" "0.1"
    "throttle" "0.1"
    "heartbeat" "30.0"
    "data"
    {{
{data}    }}
}}
"#
    )
}

/// Zeile vor einem Wert, den clipper geändert hat und beim Ausschalten zurücksetzt.
const MARK: &str = "; clipper";
const OUR_RATE: &str = "PacketSendRate=2";
const STATS: &str = "[TAGame.MatchStatsExporter_TA]";

fn setting(line: &str, name: &str) -> bool {
    line.split_once('=').is_some_and(|(key, _)| key.trim().eq_ignore_ascii_case(name))
}

/// Rocket League meldet nur etwas, wenn die Rate über null liegt. `None` heißt, es gibt nichts zu ändern.
/// `ours` heißt, dass clipper sie eingeschaltet hat. Legt das Spiel die Datei neu an, fehlt darin die Markierung.
fn stats_config(ini: &str, on: bool, ours: bool) -> Option<String> {
    let mut lines: Vec<&str> = ini.lines().collect();
    let rate = lines.iter().position(|l| setting(l, "PacketSendRate"));
    let value = rate.and_then(|at| lines[at].split_once('=')?.1.trim().parse::<f32>().ok());
    match (on, rate) {
        (true, Some(at)) => {
            if value.is_some_and(|v| v > 0.0) {
                return None; // läuft schon, vielleicht für ein anderes Programm
            }
            lines.splice(at..=at, [MARK, OUR_RATE]);
        }
        (true, None) => {
            let section = lines.iter().position(|l| l.trim().eq_ignore_ascii_case(STATS)).unwrap_or_else(|| {
                lines.push(STATS);
                lines.len() - 1
            });
            lines.splice(section + 1..section + 1, [MARK, OUR_RATE]);
        }
        (false, Some(at)) if ours && value == Some(2.0) => {
            let marked = at > 0 && lines[at - 1] == MARK;
            lines.splice(at - marked as usize..=at, ["PacketSendRate=0"]);
        }
        (false, _) => return None,
    }
    Some(lines.join("\r\n") + "\r\n")
}

/// Auf welchem Port Rocket League meldet.
fn chosen_port(files: &[PathBuf]) -> u16 {
    let texts = files.iter().filter_map(|f| std::fs::read_to_string(f).ok());
    let mut ports = texts.filter_map(|ini| ini.lines().find(|l| setting(l, "Port"))?.split_once('=')?.1.trim().parse().ok());
    ports.next().unwrap_or(ROCKET_LEAGUE_PORT)
}

/// Pfade aus Steams `libraryfolders.vdf`.
fn library_paths(vdf: &str) -> impl Iterator<Item = PathBuf> {
    vdf.lines().filter_map(|line| {
        let mut parts = line.split('"').skip(1).step_by(2);
        (parts.next()? == "path").then(|| parts.next().map(|p| PathBuf::from(p.replace(r"\\", r"\"))))?
    })
}

/// Ordner, in die Steam Spiele installiert.
fn steam_libraries() -> BTreeSet<PathBuf> {
    let steam = crate::sources::steam_folder();
    let vdf = steam.as_ref().and_then(|s| std::fs::read_to_string(s.join("steamapps/libraryfolders.vdf")).ok()).unwrap_or_default();
    steam.into_iter().chain(library_paths(&vdf)).map(|l| l.join("steamapps").join("common")).collect()
}

/// Wo Valves Spiele nach Einstellungen suchen, soweit installiert.
fn valve_folders() -> Vec<(&'static str, PathBuf)> {
    let games = [(COUNTER_STRIKE, "Counter-Strike Global Offensive/game/csgo/cfg"), (DOTA, "dota 2 beta/game/dota/cfg")];
    let folders = steam_libraries().into_iter().flat_map(|c| games.map(|(key, cfg)| (key, c.join(cfg))));
    folders.filter(|(_, cfg)| cfg.is_dir()).collect()
}

/// Die Einstellungen von Rocket League, soweit vorhanden. Gelesen wird beim Start die Datei des Nutzers, die das
/// Spiel nach manchen Updates neu aus der Vorlage im Spielordner anlegt.
fn rocket_league_files() -> Vec<PathBuf> {
    let epic = std::env::var_os("ProgramData").map(|d| Path::new(&d).join("Epic/EpicGamesLauncher/Data/Manifests"));
    let epic = epic.and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten().filter_map(|entry| {
        let manifest: Value = serde_json::from_str(&std::fs::read_to_string(entry.path()).ok()?).ok()?;
        Some(PathBuf::from(manifest["InstallLocation"].as_str()?))
    });
    let user = crate::sources::documents().map(|d| d.join("My Games/Rocket League/TAGame/Config/TAStatsAPI.ini"));
    let games = steam_libraries().into_iter().map(|c| c.join("rocketleague")).chain(epic);
    let files = user.into_iter().chain(games.map(|p| p.join("TAGame/Config/DefaultStatsAPI.ini")));
    files.filter(|p| p.is_file()).collect()
}

/// Welche der Spiele, die etwas in ihrem Ordner ablegen, installiert sind.
pub fn installed() -> Vec<&'static str> {
    let rocket_league = (!rocket_league_files().is_empty()).then_some(ROCKET_LEAGUE);
    let kovaak = steam_libraries().iter().any(|c| c.join(KOVAAKS).is_dir()).then_some(KOVAAK);
    valve_folders().into_iter().map(|(key, _)| key).chain(rocket_league).chain(kovaak).collect()
}

/// Bringt die Spiele dazu, etwas zu melden, oder nimmt das wieder zurück. Fehler gibt es nur beim Einschalten.
pub fn connect(on: &BTreeSet<String>) -> Result<(), String> {
    connect_in(&valve_folders(), &rocket_league_files(), on)
}

fn connect_in(valve: &[(&str, PathBuf)], rl: &[PathBuf], on: &BTreeSet<String>) -> Result<(), String> {
    let failed = |path: &Path, e: std::io::Error| {
        say!("Das Spiel lässt sich nicht verbinden. {}: {e}", "Couldn't connect the game. {}: {e}", path.display())
    };
    for (key, cfg) in valve {
        // Dota 2 sieht nur in einem Unterordner nach, den es nicht selbst anlegt.
        let (folder, data): (_, &[&str]) = match *key {
            DOTA => (cfg.join("gamestate_integration"), &["map", "player"]),
            _ => (cfg.clone(), &["provider", "round", "player_id", "player_state", "player_match_stats"]),
        };
        let (file, config) = (folder.join(VALVE_FILE), valve_config(data));
        if !any(on, key) {
            if let Err(e) = std::fs::remove_file(&file) && e.kind() != ErrorKind::NotFound {
                log(&failed(&file, e));
            }
        } else if std::fs::read_to_string(&file).ok().as_ref() != Some(&config) {
            std::fs::create_dir_all(&folder).and_then(|_| std::fs::write(&file, config)).map_err(|e| failed(&file, e))?;
        }
    }
    // Die Vorlage liegt bei Epic oft in einem Ordner, den nur Administratoren ändern dürfen. Eine der Dateien reicht.
    let wanted = any(on, ROCKET_LEAGUE);
    let mut errors = Vec::new();
    let ours = rl.iter().any(|file| std::fs::read_to_string(file).is_ok_and(|ini| ini.lines().any(|l| l == MARK)));
    for file in rl {
        let ini = std::fs::read_to_string(file);
        let result = ini.and_then(|ini| stats_config(&ini, wanted, ours).map_or(Ok(()), |ini| crate::settings::write_atomic(file, &ini)));
        if let Err(e) = result {
            errors.push(failed(file, e));
        }
    }
    errors.iter().for_each(|e| log(e));
    if wanted && !rl.is_empty() && errors.len() == rl.len() {
        return Err(errors.remove(0));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn keys(reports: Vec<Report>) -> Vec<&'static str> {
        reports.iter().map(|r| match r { Report::Event(e) => e.key, _ => "over" }).collect()
    }

    #[test]
    fn counter_strike_counts_only_own_kills() {
        let now = Instant::now();
        let later = now + Duration::from_secs(9);
        let mut round = Round::default();
        let state = |who: &str, health: u32, kills: u32, heads: &str, mvps: u32, phase: &str, bomb: &str| {
            json!({"provider": {"steamid": "1"}, "round": {"phase": phase, "bomb": bomb},
                "player": {"steamid": who, "state": {"health": health, "round_kills": kills, "round_killhs": heads}, "match_stats": {"mvps": mvps}}})
        };
        // Mittendrin eingestiegen: Was schon war, zählt nicht.
        assert_eq!(keys(round.read(&state("1", 100, 1, "1", 2, "live", "planted"), now)), [""; 0]);
        let reports = round.read(&state("1", 80, 3, "2", 2, "live", "planted"), later);
        let Report::Event(third) = &reports[1] else { panic!() };
        assert_eq!((third.title, third.since, third.at, third.wait), ("Dreifach-Kill", now, later, ROUND));
        assert_eq!(keys(reports), ["cs.2", "cs.3", "cs.headshot"]);
        assert_eq!(keys(round.read(&state("1", 0, 3, "2", 2, "live", "planted"), later)), ["over"]);
        assert_eq!(keys(round.read(&state("2", 100, 4, "4", 9, "live", "planted"), later)), [""; 0]);
        assert_eq!(keys(round.read(&state("2", 100, 4, "4", 9, "over", "defused"), later)), ["cs.bomb"]);
        assert_eq!(keys(round.read(&state("1", 100, 0, "0", 3, "freezetime", ""), later)), ["cs.mvp"]);
        assert_eq!(keys(round.read(&state("1", 100, 1, "0", 3, "live", ""), later)), ["cs.1"]);
        // Beim Zuschauen eingestiegen: Der eigene Stand kommt erst später und ist nicht neu.
        let mut round = Round::default();
        round.read(&state("2", 100, 0, "0", 9, "live", ""), now);
        assert_eq!(keys(round.read(&state("1", 100, 0, "0", 3, "freezetime", ""), now)), [""; 0]);
    }

    #[test]
    fn dota_counts_kills_and_wins() {
        let start = Instant::now();
        let mut game = Dota::default();
        let mut at = |seconds, state: Value| game.read(&state, start + Duration::from_secs(seconds));
        let state = |kills: u32, phase: &str| json!({"map": {"game_state": phase, "win_team": "dire"}, "player": {"steamid": "1", "team_name": "dire", "kills": kills}});
        let play = "DOTA_GAMERULES_STATE_GAME_IN_PROGRESS";
        assert_eq!(keys(at(0, state(7, play))), [""; 0]);
        assert_eq!(keys(at(1, state(8, play))), ["dota.1"]);
        let reports = at(18, state(10, play));
        assert!(matches!(&reports[1], Report::Event(e) if e.since == start + Duration::from_secs(1) && e.title == "Dreifach-Kill"));
        assert_eq!(keys(reports), ["dota.2", "dota.3"]);
        assert_eq!(keys(at(40, state(11, play))), ["dota.1"]);
        assert_eq!(keys(at(41, json!({"player": {"team2": {"player0": {"kills": 3}}}}))), [""; 0]);
        assert_eq!(keys(at(60, state(11, "DOTA_GAMERULES_STATE_POST_GAME"))), ["dota.win"]);
        assert_eq!(keys(at(61, state(11, "DOTA_GAMERULES_STATE_POST_GAME"))), [""; 0]);
        assert_eq!(keys(at(90, state(0, play))), [""; 0]);
        // Nach dem Umschalten zurück im Endbildschirm: Der Sieg ist schon gemeldet.
        assert_eq!(keys(Dota::default().read(&state(11, "DOTA_GAMERULES_STATE_POST_GAME"), start)), [""; 0]);
    }

    #[test]
    fn league_reports_new_own_events() {
        let mut game = Match { me: "Ich".into(), seen: None, kills: Vec::new() };
        let now = Instant::now();
        let event = |id: i32, name: &str, who: &str| {
            json!({"EventID": id, "EventName": name, "KillerName": who, "Recipient": who, "Acer": who, "KillStreak": 2, "Assisters": ["Freund"]})
        };
        let mut events = vec![event(0, "ChampionKill", "Ich")];
        assert_eq!(keys(game.read(&json!({"Events": events}), now)), [""; 0]);
        events.extend([event(1, "ChampionKill", "Ich"), event(2, "FirstBlood", "Ich"), event(3, "ChampionKill", "Gegner")]);
        assert_eq!(keys(game.read(&json!({"Events": events}), now)), ["lol.1", "lol.first"]);
        events.extend([event(4, "ChampionKill", "Ich"), event(5, "Multikill", "Ich"), event(6, "DragonKill", "Gegner"), event(7, "Ace", "Ich")]);
        let reports = game.read(&json!({"Events": events}), now + Duration::from_secs(5));
        assert!(matches!(&reports[1], Report::Event(e) if e.since == now && e.title == "Doppel-Kill"));
        assert_eq!(keys(reports), ["lol.1", "lol.2", "lol.ace"]);
        assert_eq!(keys(game.read(&json!({"errorCode": "RESOURCE_NOT_FOUND"}), now)), [""; 0]);
        game.me = "Freund".into();
        events.push(event(8, "BaronKill", "Gegner"));
        assert_eq!(keys(game.read(&json!({"Events": events}), now)), ["lol.epic"]);
    }

    #[test]
    fn kovaaks_run_becomes_a_clip_from_start_to_end() {
        let end = run_end("VT Pasu - 60s - Challenge - 2026.12.31-00.00.42 Stats.csv").unwrap();
        assert_eq!(run_end("Notizen Stats.csv"), None);
        let csv = "Kill #,Timestamp\n1,23:59:50.1\n\nScore:,823.5\nScenario:,VT Pasu, 60s\nChallenge Start:,23:59:42.250\n";
        assert_eq!(run(csv, end), Some(("VT Pasu, 60s".into(), Duration::from_secs(60), 823.5)));
        assert_eq!(run("Score:,823.5\nScenario:,VT Pasu\n", end), None);

        let dir = std::env::temp_dir().join(format!("clipper-kovaak-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |ago: i64, length: i64, score: &str| {
            let end = Local::now().naive_local() - chrono::TimeDelta::seconds(ago);
            let start = end - chrono::TimeDelta::seconds(length);
            let name = format!("Szenario {score} - Challenge - {} Stats.csv", end.format("%Y.%m.%d-%H.%M.%S"));
            std::fs::write(dir.join(name), format!("Score:,{score}\nScenario:,Szenario {score}\nChallenge Start:,{}\n", start.format("%H:%M:%S%.3f"))).unwrap();
        };
        write(100, 60, "1");
        let (tx, rx) = std::sync::mpsc::channel();
        let ticks = std::cell::Cell::new(0);
        let started = Instant::now();
        kovaak_in(&dir, &tx, &|| {
            ticks.set(ticks.get() + 1);
            // Nach dem ersten Blick endet ein ganzes, danach ein gleich wieder abgebrochenes Szenario.
            match ticks.get() {
                3 => write(0, 60, "2"),
                4 => write(0, 2, "3"),
                _ => {}
            }
            ticks.get() < 6
        }).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let [Report::Scene(scene)] = &rx.try_iter().collect::<Vec<_>>()[..] else { panic!("nicht genau ein Clip") };
        let (length, ago) = scene.span(Instant::now());
        assert_eq!(scene.title, "Szenario 2");
        assert!(length.as_secs().abs_diff(65) <= 1 && ago < started.elapsed(), "{length:?} {ago:?}");
    }

    #[test]
    fn rocket_league_knows_the_own_player_over_tcp() {
        let me = json!({"Name": "Ich", "Shortcut": 1, "TeamNum": 0});
        let other = json!({"Name": "Er", "Shortcut": 5, "TeamNum": 1});
        let state = |target: &Value, replay: bool| json!({"Event": "UpdateState", "Data": json!({"Game": {"bHasTarget": true, "bReplay": replay, "Target": target}}).to_string()});
        let feed = |name: &str, who: &Value| json!({"Event": "StatfeedEvent", "Data": json!({"EventName": name, "MainTarget": who}).to_string()});
        let goal = |who: &Value| json!({"Event": "GoalScored", "Data": json!({"Scorer": who}).to_string()});
        let messages = [goal(&me), state(&me, false), goal(&me), goal(&other), goal(&json!({"Name": "", "Shortcut": 0})), state(&other, true),
            goal(&me), feed("Save", &other), state(&me, false), feed("Save", &other), feed("Demolish", &me), feed("Shot", &me), json!({"Event": "MatchEnded", "Data": "{}"})];
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let mut stream = listener.accept().unwrap().0;
            messages.iter().for_each(|m| write!(stream, "{m}").unwrap());
        });
        let (tx, rx) = std::sync::mpsc::channel();
        rocket_league(port, &tx, &|| true).unwrap();
        assert_eq!(keys(rx.try_iter().collect()), ["rl.goal", "rl.demo", "rl.end"]);
    }

    #[test]
    fn answers_the_game_but_not_websites() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let send = |head: &str| {
            let mut stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            write!(stream, "POST / HTTP/1.1\r\n{head}Content-Length: 7\r\n\r\n{{\"a\":1}}").unwrap();
            let got = posted(listener.accept().unwrap().0);
            let mut answer = String::new();
            let _ = stream.read_to_string(&mut answer);
            (got, answer.starts_with("HTTP/1.1 200"))
        };
        assert_eq!(send("Host: 127.0.0.1\r\n"), (Some(json!({"a": 1})), true));
        assert_eq!(send("Origin: https://example.com\r\n"), (None, false));
    }

    #[test]
    fn switches_the_interfaces_on_and_back() {
        let dir = std::env::temp_dir().join(format!("clipper-spiele-{}", std::process::id()));
        let (cs, dota, rl) = (dir.join("cfg"), dir.join("dota"), dir.join("Config"));
        std::fs::create_dir_all(&cs).unwrap();
        let valve = [(COUNTER_STRIKE, cs.clone()), (DOTA, dota.clone())];
        let dota = dota.join("gamestate_integration").join(VALVE_FILE);
        std::fs::create_dir_all(&rl).unwrap();
        let files = ["TAStatsAPI.ini", "DefaultStatsAPI.ini"].map(|name| rl.join(name));
        let [user, ini] = &files;
        let before = "[TAGame.MatchStatsExporter_TA]\r\nPort=49200\r\nPacketSendRate=0\r\n";
        files.iter().for_each(|file| std::fs::write(file, before).unwrap());
        assert_eq!(chosen_port(&files), 49200);
        let connect = |keys: &[&str]| connect_in(&valve, &files, &keys.iter().map(|k| k.to_string()).collect()).unwrap();
        connect(&["cs.3", "rl.goal"]);
        assert!(!dota.exists());
        connect(&["cs.3", "rl.goal", "dota.5"]);
        assert!(std::fs::read_to_string(cs.join(VALVE_FILE)).unwrap().contains("http://127.0.0.1:47810"));
        assert!(std::fs::read_to_string(&dota).unwrap().contains("    {\n        \"map\" \"1\"\n        \"player\" \"1\"\n    }"));
        let after = before.replace("PacketSendRate=0", "; clipper\r\nPacketSendRate=2");
        files.iter().for_each(|file| assert_eq!(std::fs::read_to_string(file).unwrap(), after));
        // Das Spiel hat seine Datei aus der Vorlage neu angelegt.
        std::fs::write(user, before.replace("Rate=0", "Rate=2.000000")).unwrap();
        connect(&["any.mic"]);
        assert!(!cs.join(VALVE_FILE).exists() && !dota.exists());
        [user, ini].iter().for_each(|file| assert_eq!(std::fs::read_to_string(file).unwrap(), before));
        // Hat ein anderes Programm sie eingeschaltet, bleibt sie an.
        assert_eq!(stats_config("PacketSendRate=60", true, false), None);
        assert_eq!(stats_config("PacketSendRate=2", false, false), None);
        assert_eq!(stats_config("[A]\n[TAGame.MatchStatsExporter_TA]\nPort=1", true, false).unwrap(),
            "[A]\r\n[TAGame.MatchStatsExporter_TA]\r\n; clipper\r\nPacketSendRate=2\r\nPort=1\r\n");
        assert!(stats_config("", true, false).unwrap().starts_with("[TAGame.MatchStatsExporter_TA]\r\n; clipper"));
        assert_eq!(chosen_port(&[]), ROCKET_LEAGUE_PORT);
        std::fs::remove_dir_all(&dir).unwrap();

        let vdf = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\Steam Spiele\"\n\t\t\"label\"\t\t\"\"\n";
        assert_eq!(library_paths(vdf).collect::<Vec<_>>(), [PathBuf::from(r"D:\Steam Spiele")]);
    }
}
