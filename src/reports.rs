//! Was Spiele von sich aus melden. Gelesen werden nur ihre offiziellen Schnittstellen, nie ihr Speicher.
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::capture::{command, log};
use crate::moments::{AFTER, Event, LATE, Report};
use crate::recorder::Recorder;
use crate::text::{say, t};

const COUNTER_STRIKE: &str = "cs.";
const LEAGUE: &str = "lol.";
const ROCKET_LEAGUE: &str = "rl.";

const COUNTER_STRIKE_PORT: u16 = 47810;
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
                    COUNTER_STRIKE => counter_strike(COUNTER_STRIKE_PORT, reports, &playing),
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
                "leagueoflegends" => listen(LEAGUE),
                "rocketleague" => listen(ROCKET_LEAGUE),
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

fn kills(n: u64) -> &'static str {
    match n {
        1 => "Kill",
        2 => t("Doppel-Kill", "Double kill"),
        3 => t("Dreifach-Kill", "Triple kill"),
        4 => t("Vierfach-Kill", "Quadra kill"),
        _ => t("Fünffach-Kill", "Penta kill"),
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
                push(key, kills(n), 10 + n.min(5) as u8, first, wait);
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

fn counter_strike(port: u16, reports: &Sender<Report>, playing: &dyn Fn() -> bool) -> std::io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    listener.set_nonblocking(true)?;
    let mut round = Round::default();
    while playing() {
        match listener.accept() {
            Ok((stream, _)) => {
                if let Some(state) = posted(stream) {
                    round.read(&state, Instant::now()).into_iter().for_each(|r| drop(reports.send(r)));
                }
            }
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    Ok(())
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

const CS_FILE: &str = "gamestate_integration_clipper.cfg";

fn cs_config() -> String {
    format!(
        r#""clipper"
{{
    "uri" "http://127.0.0.1:{COUNTER_STRIKE_PORT}"
    "timeout" "2.0"
    "buffer" "0.1"
    "throttle" "0.1"
    "heartbeat" "30.0"
    "data"
    {{
        "provider" "1"
        "round" "1"
        "player_id" "1"
        "player_state" "1"
        "player_match_stats" "1"
    }}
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

/// Wo Counter-Strike 2 nach Einstellungen sucht, soweit installiert.
fn counter_strike_folders() -> Vec<PathBuf> {
    let folders = steam_libraries().into_iter().map(|c| c.join("Counter-Strike Global Offensive/game/csgo/cfg"));
    folders.filter(|p| p.is_dir()).collect()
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

/// Welche der Spiele, die eine Einstellung brauchen, installiert sind.
pub fn installed() -> Vec<&'static str> {
    let found = [(COUNTER_STRIKE, counter_strike_folders()), (ROCKET_LEAGUE, rocket_league_files())];
    found.into_iter().filter(|(_, p)| !p.is_empty()).map(|(key, _)| key).collect()
}

/// Bringt die Spiele dazu, etwas zu melden, oder nimmt das wieder zurück. Fehler gibt es nur beim Einschalten.
pub fn connect(on: &BTreeSet<String>) -> Result<(), String> {
    connect_in(&counter_strike_folders(), &rocket_league_files(), on)
}

fn connect_in(cs: &[PathBuf], rl: &[PathBuf], on: &BTreeSet<String>) -> Result<(), String> {
    let failed = |path: &Path, e: std::io::Error| {
        say!("Das Spiel lässt sich nicht verbinden. {}: {e}", "Couldn't connect the game. {}: {e}", path.display())
    };
    for folder in cs {
        let file = folder.join(CS_FILE);
        if !any(on, COUNTER_STRIKE) {
            if let Err(e) = std::fs::remove_file(&file) && e.kind() != ErrorKind::NotFound {
                log(&failed(&file, e));
            }
        } else if std::fs::read_to_string(&file).ok() != Some(cs_config()) {
            std::fs::write(&file, cs_config()).map_err(|e| failed(&file, e))?;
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
        reports.iter().map(|r| match r { Report::Event(e) => e.key, Report::Over(_) => "over" }).collect()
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
        let (cs, rl) = (dir.join("cfg"), dir.join("Config"));
        std::fs::create_dir_all(&cs).unwrap();
        std::fs::create_dir_all(&rl).unwrap();
        let files = ["TAStatsAPI.ini", "DefaultStatsAPI.ini"].map(|name| rl.join(name));
        let [user, ini] = &files;
        let before = "[TAGame.MatchStatsExporter_TA]\r\nPort=49200\r\nPacketSendRate=0\r\n";
        files.iter().for_each(|file| std::fs::write(file, before).unwrap());
        assert_eq!(chosen_port(&files), 49200);
        let connect = |keys: &[&str]| connect_in(std::slice::from_ref(&cs), &files, &keys.iter().map(|k| k.to_string()).collect()).unwrap();
        connect(&["cs.3", "rl.goal"]);
        connect(&["cs.3", "rl.goal"]);
        assert!(std::fs::read_to_string(cs.join(CS_FILE)).unwrap().contains("http://127.0.0.1:47810"));
        let after = before.replace("PacketSendRate=0", "; clipper\r\nPacketSendRate=2");
        files.iter().for_each(|file| assert_eq!(std::fs::read_to_string(file).unwrap(), after));
        // Das Spiel hat seine Datei aus der Vorlage neu angelegt.
        std::fs::write(user, before.replace("Rate=0", "Rate=2.000000")).unwrap();
        connect(&["any.mic"]);
        assert!(!cs.join(CS_FILE).exists());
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
