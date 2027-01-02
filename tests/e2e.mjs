// Installiert clipper auf einem Windows-Testrechner und bedient die echte App von außen.
// Nur für Wegwerf-Rechner gedacht: legt Dateien im Benutzerordner an und beendet Programme.
import { execFileSync, spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import https from "node:https";
import net from "node:net";
import path from "node:path";
import { chromium } from "playwright-core";

const env = process.env;
const app = path.join(env.LOCALAPPDATA, "clipper", "clipper.exe");
const clips = path.join(env.USERPROFILE, "Videos", "Clips");
const log = path.join(env.LOCALAPPDATA, "dev.clipper.desktop", "logs", "clipper.log");
const sleep = (ms) => new Promise((done) => setTimeout(done, ms));
fs.mkdirSync("bericht", { recursive: true });

let failed = 0;
function check(name, ok, detail) {
  if (!ok) failed++;
  console.log(`${ok ? "ok    " : "FEHLER"} ${name}${ok && detail === undefined ? "" : `: ${JSON.stringify(detail)}`}`);
}
async function until(what, seconds, test) {
  for (const end = Date.now() + seconds * 1000; Date.now() < end; await sleep(250)) {
    const value = await test();
    if (value) return value;
  }
  throw new Error(`Zeit abgelaufen: ${what}`);
}

// Der Lauf startet in PowerShell 7, und dessen Modulpfad verträgt die alte PowerShell nicht.
const ps = (script) => execFileSync("powershell", ["-NoProfile", "-Command", script], { encoding: "utf8", env: { ...env, PSModulePath: undefined } }).trim();
const codes = { Alt: 0x12, F5: 0x74, F6: 0x75, F7: 0x76, F8: 0x77, F9: 0x78 };
function press(...keys) {
  return pressAnd("", ...keys);
}
/** Drückt Tasten und führt danach im selben PowerShell-Prozess `after` aus. */
function pressAnd(after, ...keys) {
  const events = [...keys.map((k) => `[Win.K]::keybd_event(${codes[k]},0,0,[UIntPtr]::Zero)`),
    "Start-Sleep -Milliseconds 60", ...keys.reverse().map((k) => `[Win.K]::keybd_event(${codes[k]},0,2,[UIntPtr]::Zero)`)];
  return ps(`Add-Type -Namespace Win -Name K -MemberDefinition '[DllImport("user32.dll")] public static extern void keybd_event(byte v, byte s, uint f, System.UIntPtr e);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr w, int[] r);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr w, IntPtr after, int x, int y, int cx, int cy, uint f);
    [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, System.UIntPtr e);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr w, System.Text.StringBuilder s, int n);'; ${events.join("; ")}; ${after}`);
}
const overlayText = `$t = New-Object Text.StringBuilder 200; foreach ($i in 1..150) { $w = [Win.K]::FindWindow('clipper-overlay', [NullString]::Value); if ($w -ne [IntPtr]::Zero) { [void][Win.K]::GetWindowText($w, $t, 200); break }; Start-Sleep -Milliseconds 30 }; $t.ToString()`;
const running = (name) => Number(ps(`@(Get-Process ${name} -ErrorAction Ignore).Count`));
/** Womit ffmpeg gerade beschäftigt ist und seit wann. */
const coders = () => ps("Get-CimInstance Win32_Process -Filter \"Name='ffmpeg.exe'\" | ForEach-Object { $_.CreationDate.ToString('HH:mm:ss') + ' ' + $_.CommandLine }; exit 0");
// Nur die WebView-Prozesse von clipper, andere Programme benutzen denselben Namen.
const browsers = () => Number(ps("@(Get-CimInstance Win32_Process -Filter \"Name='msedgewebview2.exe'\" | Where-Object CommandLine -Match 'dev.clipper.desktop').Count"));
const windows = () => Number(ps("@(Get-Process clipper | Where-Object MainWindowTitle -eq 'clipper').Count"));
const memory = (label) => console.log(`       ${label}: ${ps("Get-Process clipper, ffmpeg, msedgewebview2 -ErrorAction Ignore | Group-Object Name | ForEach-Object { $_.Name + ' ' + [int](($_.Group | Measure-Object PrivateMemorySize64 -Sum).Sum / 1MB) + ' MB privat, ' + [int](($_.Group | Measure-Object WorkingSet64 -Sum).Sum / 1MB) + ' MB gesamt' }; exit 0").replaceAll("\r\n", "; ")}`);
const kill = (name) => spawnSync("taskkill", ["/F", "/IM", `${name}.exe`]);

function files(kind = ".mp4") {
  if (!fs.existsSync(clips)) return [];
  for (let tries = 5; ; tries--) {
    try {
      return fs.readdirSync(clips, { recursive: true }).filter((f) => f.endsWith(kind) && !f.startsWith("."))
        .map((f) => path.join(clips, f)).sort((a, b) => fs.statSync(b).mtimeMs - fs.statSync(a).mtimeMs);
    } catch (e) {
      // clipper räumt seinen Arbeitsordner vielleicht gerade weg.
      if (e.code !== "ENOENT" || !tries) throw e;
    }
  }
}
/** Wartet auf eine neue Datei, während `action` läuft. */
async function created(kind, action, seconds = 40) {
  const before = new Set(files(kind));
  await action();
  return until(`neue Datei ${kind}`, seconds, () => files(kind).find((f) => !before.has(f)));
}
function probe(file) {
  const out = JSON.parse(execFileSync("ffprobe", ["-v", "error", "-show_streams", "-show_format", "-of", "json", file], { encoding: "utf8" }));
  const video = out.streams.find((s) => s.codec_type === "video");
  const errors = spawnSync("ffmpeg", ["-v", "error", "-i", file, "-f", "null", "-"], { encoding: "utf8" }).stderr;
  // Helligkeit und Kontrast des letzten Bildes, damit ein schwarzes Bild auffällt.
  const stats = spawnSync("ffmpeg", ["-v", "error", "-i", file, "-vf", "signalstats,metadata=print:file=-", "-an", "-f", "null", "-"], { encoding: "utf8", maxBuffer: 1e8 }).stdout;
  const last = (key) => Number([...stats.matchAll(new RegExp(`${key}=([\\d.]+)`, "g"))].at(-1)?.[1]);
  // Ohne echten Ton steht in der Datei zwar eine Spur, aber sie ist leer.
  const audible = Math.min(...out.streams.filter((s) => s.codec_type === "audio").map((s) => Number(s.duration)));
  return { seconds: Number(out.format.duration), codec: video.codec_name, audible, width: video.width, height: video.height, fps: video.avg_frame_rate,
    audio: out.streams.filter((s) => s.codec_type === "audio").length, bytes: fs.statSync(file).size,
    contrast: last("YHIGH") - last("YLOW"), errors };
}

/** Standbilder ab 100 ms in einem Clip, der durchgehend Bewegung zeigt. */
function stills(file) {
  const run = (...args) => spawnSync(args[0], args.slice(1), { encoding: "utf8", maxBuffer: 1e8 }).stdout;
  const times = run("ffprobe", "-v", "error", "-select_streams", "v", "-show_entries", "packet=pts_time", "-of", "csv=p=0", file).split(/[\s,]+/).filter(Boolean).map(Number);
  const change = [...run("ffmpeg", "-v", "error", "-i", file, "-map", "0:v", "-fps_mode", "passthrough", "-vf",
    "scale=320:-2,tblend=all_mode=difference,signalstats,metadata=print:key=lavfi.signalstats.YAVG:file=-", "-f", "null", "-").matchAll(/YAVG=([\d.]+)/g)].map((m) => Number(m[1]));
  const fresh = times.filter((_, i) => i === 0 || change[i - 1] > 0.02);
  const gaps = fresh.slice(1).map((t, i) => Math.round((t - fresh[i]) * 1000));
  const long = gaps.filter((g) => g >= 95);
  return { neue_bilder_pro_s: Math.round(fresh.length / (times.at(-1) - times[0])), standbilder: long.length, ms_zusammen: long.reduce((a, b) => a + b, 0), laengstes_ms: Math.max(...gaps) };
}

// ---------- Installieren und starten ----------

const version = fs.readFileSync("Cargo.toml", "utf8").match(/^version = "(.+)"/m)[1];
const setups = fs.readdirSync("target/release/bundle/nsis").filter((f) => f.endsWith("-setup.exe"));
const [setup] = setups;
if (setups.length !== 1 || !setup.includes(`_${version}_`)) throw new Error(`Falsche Installer: ${setups}`);

let browser, main;
/** Startet clipper oder holt das Fenster, wenn es schon läuft. */
async function start() {
  launch();
  await connect();
}
function launch(...args) {
  // Ohne den PATH des Testrechners, damit wirklich das mitgelieferte ffmpeg läuft.
  const child = spawn(app, args, { detached: true, stdio: "ignore", env: { ...env, PATH: `${env.SystemRoot}\\System32`, Path: undefined,
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: "--remote-debugging-port=9222" } });
  child.unref();
}
async function connect() {
  let reason;
  browser = await until("WebView2", 60, () => chromium.connectOverCDP("http://127.0.0.1:9222", { timeout: 10000 }).catch((e) => { reason = e; }))
    .catch(() => { throw new Error(`Keine Verbindung zur Oberfläche: ${reason}`); });
  const page = (test) => until("Fenster", 30, () => browser.contexts()[0].pages().find((p) => test(p.url())));
  main = await page((url) => url.startsWith("http"));
  main.setDefaultTimeout(15000);
  main.on("pageerror", (e) => check("Fehler in der Oberfläche", false, e.message));
}

// Derselbe Stand, als Version 0.9.0 gebaut, meldet das neueste Release und aktualisiert sich darauf.
if (env.TEST_UPDATE === "true") {
  execFileSync(path.resolve("target/release/bundle/nsis", setup), ["/S"]);
  await until("Installation", 60, () => fs.existsSync(app));
  fs.copyFileSync("alt/clipper.exe", app);
  const installed = () => ps(`(Get-Item '${app}').VersionInfo.ProductVersion`);
  const before = installed();
  await start();
  const toast = () => ps(`[void][Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime];
    [Windows.UI.Notifications.ToastNotificationManager]::History.GetHistory('dev.clipper.desktop') | ForEach-Object { $_.Content.InnerText }; exit 0`);
  await until("Benachrichtigung", 30, () => toast().includes(`clipper ${version} is available`)).catch(() => {});
  check("Benachrichtigung über das Update", toast().includes(`clipper ${version} is available`), toast());
  await until("Hinweis im Fenster", 15, async () => (await main.textContent("#notice")).includes(version));
  check("Hinweis im Fenster", before === "0.9.0", { before, text: await main.textContent("#notice") });
  await main.click("#notice >> text=Install now", { noWaitAfter: true }).catch(() => {}); // Die App beendet sich dabei
  await until("Update installiert", 120, () => installed() === version);
  await until("Neustart nach dem Update", 60, () => running("clipper") === 1);
  check("Update installiert und neu gestartet", true, installed());
  await browser.close().catch(() => {});
  const left = () => ps("Get-Process clipper -ErrorAction Ignore | ForEach-Object { \"$($_.Id) seit $($_.StartTime.ToString('HH:mm:ss'))\" }; exit 0");
  const [before_kill, killed] = [left(), new Date().toTimeString().slice(0, 8)];
  ["clipper", "ffmpeg", "msedgewebview2"].forEach(kill);
  await sleep(3000);
  // Die stille Installation danach bricht ab, solange noch ein clipper läuft.
  const after_kill = left();
  if (after_kill) console.log(`       clipper lief nach dem Beenden weiter: ${after_kill}, vorher ${before_kill}, beendet um ${killed}`);
  await until("clipper beendet", 20, () => !left() || void kill("clipper"));
}

execFileSync(path.resolve("target/release/bundle/nsis", setup), ["/S"]);
await until("Installation", 60, () => fs.existsSync(app));
const shortcut = path.join(ps("[Environment]::GetFolderPath('Desktop')"), "clipper.lnk");
fs.rmSync(shortcut, { force: true });
// So ruft die App ihr Update auf. Dabei läuft sie selbst oder ihr ffmpeg manchmal noch ein paar Sekunden.
spawn(path.join(path.dirname(app), "ffmpeg.exe"), ["-loglevel", "error", "-re", "-f", "lavfi", "-i", "testsrc2", "-t", "5", "-f", "null", "-"], { stdio: "ignore" });
await sleep(1000);
execFileSync(path.resolve("target/release/bundle/nsis", setup), ["/P"], { timeout: 60_000 });
check("Update legt keine Desktop-Verknüpfung an", !fs.existsSync(shortcut));
check("ffmpeg liegt neben der App", fs.existsSync(path.join(path.dirname(app), "ffmpeg.exe")));
const state = () => main.evaluate(() => window.__TAURI__.core.invoke("state"));
const buffered = (seconds) => until(`${seconds} s im Puffer`, 90, async () => (await state()).buffered >= seconds);
const show = () => main.click("#filters >> text=Alle");
const settings = () => main.click("#open-settings");
const clipboard = () => ps("(Get-Clipboard -Format FileDropList).Name");
const pick = (label, value) => main.selectOption(`select[aria-label="${label}"]`, value);
const row = (text) => main.locator(".row", { hasText: text });

// Ein HEVC-Clip, wie ihn clipper bis Version 1.3 auf Wunsch aufnahm.
const hevc = path.join(clips, "Desktop", "Alter Clip.mp4");
fs.mkdirSync(path.dirname(hevc), { recursive: true });
spawnSync("ffmpeg", ["-v", "error", "-f", "lavfi", "-i", "testsrc2=s=1280x720:r=60", "-f", "lavfi", "-i", "sine", "-t", "25",
  "-c:v", "libx265", "-preset", "ultrafast", "-x265-params", "log-level=error", "-tag:v", "hvc1", "-c:a", "aac", hevc]);

// Ein Steam-Ordner mit den Spielen, die clipper für Auto-Clips einstellen muss.
const steam = path.join(env.RUNNER_TEMP, "Steam");
const csConfig = path.join(steam, "steamapps/common/Counter-Strike Global Offensive/game/csgo/cfg/gamestate_integration_clipper.cfg");
const dotaConfig = path.join(steam, "steamapps/common/dota 2 beta/game/dota/cfg/gamestate_integration/gamestate_integration_clipper.cfg");
const rlConfigs = [path.join(ps("[Environment]::GetFolderPath('MyDocuments')"), "My Games/Rocket League/TAGame/Config/TAStatsAPI.ini"),
  path.join(steam, "steamapps/common/rocketleague/TAGame/Config/DefaultStatsAPI.ini")];
const rates = () => rlConfigs.map((file) => fs.readFileSync(file, "utf8").match(/PacketSendRate=(.*)\r/)[1]).join();
// Den Unterordner für Dota 2 legt clipper selbst an.
[csConfig, path.dirname(dotaConfig), ...rlConfigs, path.join(steam, "steamapps/common/FPSAimTrainer/FPSAimTrainer/stats/x")].forEach((file) => fs.mkdirSync(path.dirname(file), { recursive: true }));
rlConfigs.forEach((file) => fs.writeFileSync(file, "[TAGame.MatchStatsExporter_TA]\r\nPort=49125\r\nPacketSendRate=0\r\n"));
ps(`[void](New-Item 'HKCU:\\Software\\Valve\\Steam' -Force); Set-ItemProperty 'HKCU:\\Software\\Valve\\Steam' SteamPath '${steam.replaceAll("\\", "/")}'`);

// Echte Spielszene mit fünf Kills in Overwatch. Davor und danach laufen ihre ersten zwei Sekunden in Schleife.
const scene = "https://raw.githubusercontent.com/dawhn/crispy-test-resources/4dc1aebf35b9aef5705ee053a500907ec81f2318/videos/main-video-overwatch.mp4";
// Ohne Ton, sonst gibt er beim Abspielen das Tempo vor, und die Attrappe für den Ton läuft hier nur halb so schnell.
const film = async (out, ...args) => {
  if (!fs.existsSync("szene.mp4")) fs.writeFileSync("szene.mp4", Buffer.from(await (await fetch(scene)).arrayBuffer()));
  spawnSync("ffmpeg", ["-v", "error", "-y", "-i", "szene.mp4", ...args, "-an", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "20", "-pix_fmt", "yuv420p", out], { stdio: "inherit" });
  return [path.resolve(out)];
};
const small = "[0:v]fps=30,scale=1000:562";
const calm = (seconds) => `trim=0:2,loop=${seconds / 2 - 1}:60,setpts=N/30/TB`;

let game, clock;
try {
  await start();
  await until("Aufnahme", 90, async () => (await state()).status.state === "recording");
  const first = await state();
  check("Aufnahme läuft", true, first.status);
  check("Tasten frei", first.taken.length === 0, first.taken);
  // Beim ersten Öffnen misst clipper einmal, was der PC schafft.
  const answered = await until("Vorschlag", 90, async () => (await state()).settings.tuned || (await main.locator("#notice").textContent()).startsWith("Your PC can record"));
  check("Vorschlag nach dem ersten Start", answered, await main.textContent("#notice"));
  if (!(await state()).settings.tuned) await main.click("#notice >> text=Not now");
  await until("Vorschlag beantwortet", 10, async () => (await state()).settings.tuned);
  // Der Testrechner hat keine Grafikkarte. Das kostet FPS im Spiel, also muss clipper es sagen.
  const slow = await until("Hinweis zur CPU", 10, async () => (await main.textContent("#notice")).startsWith("The CPU does")).catch(() => false);
  check("Hinweis, wenn die CPU aufnimmt", slow, await main.textContent("#notice"));
  if (slow) await main.click("#notice >> text=Got it");
  const english = await main.textContent("#save");
  await settings();
  await main.click('.tab:text-is("App")');
  await main.screenshot({ path: "bericht/englisch.png" });
  await pick("Language", "de");
  await until("Deutsch", 20, async () => (await main.textContent("#save").catch(() => "")) === "Clip speichern");
  check("Startet auf Englisch, Deutsch lässt sich einstellen", english === "Save clip" && (await state()).settings.language === "de", english);
  await settings();
  await until("Encoder gesucht", 60, async () => (await state()).encoders);
  const choices = await main.evaluate(() => window.__TAURI__.core.invoke("choices"));
  check("Bildschirm gefunden", choices.monitors.length >= 1, { ...choices, windows: choices.windows.map((w) => w.title) });

  // ---------- Clips, Screenshot, Aufnahme ----------
  await main.click('.tab:text-is("Tasten")');
  await main.fill('input[aria-label="Länge in Sekunden"] >> nth=0', "10");
  await main.press('input[aria-label="Länge in Sekunden"] >> nth=0', "Enter");
  await main.click('.tab:text-is("Aufnahme")');
  await main.click("#settings >> text=720p");
  await until("neue Auflösung", 60, async () => (await state()).status.height === 720);
  const lengths = (await state()).settings.shortcuts.map((x) => x.seconds);
  check("Zwei schnelle Änderungen bleiben beide", lengths[0] === 10, lengths);
  await pick("Pufferlänge", "120");
  await until("längerer Puffer", 10, async () => (await state()).buffer_seconds === 120);
  // Das Fenster fragt jede Sekunde nach.
  const marked = await until("Anzeige", 5, async () => (await main.textContent("#marks")).includes("Alles, 120 s")).catch(() => false);
  check("Pufferlänge einstellbar", marked, await main.textContent("#marks"));
  await pick("Pufferlänge", "0");
  await until("Puffer wie die längste Taste", 10, async () => (await state()).buffer_seconds === 60);
  await buffered(12);

  let shown;
  let file = await created(".mp4", () => {
    shown = pressAnd(overlayText, "F8");
  });
  let info = probe(file);
  check("F8 speichert 10 s in 720p mit vier Tonspuren", info.seconds >= 9 && info.seconds < 13 && info.height === 720 && info.audio === 4 && info.audible > info.seconds - 1 && !info.errors, info);
  // Der Clip kam, während die Einstellungen offen waren.
  await show();
  await until("Kachel", 10, () => main.locator(".clip").count());
  check("Einblendung", shown.startsWith("Clip gespeichert"), shown);
  const F9 = await created(".mp4", () => press("F9"));
  await main.evaluate(() => window.__TAURI__.core.invoke("save_clip", { seconds: 5, sound: "game" }));
  await sleep(4000);
  check("Clip nur mit Spielton", probe(files()[0]).audio === 1, probe(files()[0]));
  check("F9 speichert mehr als F8", probe(F9).seconds > info.seconds, probe(F9).seconds);

  const png = await created(".png", () => press("Alt", "F8"));
  check("Screenshot", probe(png).height === 720 && probe(png).contrast > 5, png);

  press("Alt", "F9");
  await until("Aufnahme an", 10, async () => (await state()).taping != null);
  await sleep(3500);
  press("Alt", "F6");
  await sleep(3500);
  file = await created(".mp4", () => press("Alt", "F9"));
  info = probe(file);
  check("Aufnahme mit Start und Stopp", info.seconds >= 5 && !info.errors, info);
  const marks = (await main.evaluate(() => window.__TAURI__.core.invoke("list_clips"))).find((c) => c.kind === "recording").marks;
  check("Alt+F6 setzt einen Marker in die Aufnahme", marks.length === 1 && marks[0] > 2 && marks[0] < info.seconds - 2, { marks, info });

  // ---------- Spiel erkennen ----------
  const ffplay = ps("(Get-ChildItem C:/ProgramData/chocolatey/lib/ffmpeg -Recurse -Filter ffplay.exe | Select-Object -First 1).FullName");
  /** Startet ein Programm, das für clipper aussieht wie das Spiel `name` aus Steam. */
  const open = async (name, input = ["-f", "lavfi", "-i", "testsrc2=s=800x450:r=30"]) => {
    const folder = path.join(steam, "steamapps", "common", name);
    fs.mkdirSync(folder, { recursive: true });
    fs.copyFileSync(ffplay, path.join(folder, "testspiel.exe"));
    game = spawn(path.join(folder, "testspiel.exe"), ["-loglevel", "error", "-stats", "-window_title", `${name} Fenster`, ...input],
      { stdio: ["ignore", "ignore", "pipe"], env: { ...env, SDL_RENDER_DRIVER: "software", SDL_AUDIODRIVER: "dummy" } });
    game.stderr.on("data", (text) => { clock = String(text).trim(); });
    await sleep(3000);
    front(name);
  };
  const front = (name) => ps(`(New-Object -ComObject WScript.Shell).AppActivate('${name} Fenster')`);
  const play = async (name, input) => {
    await open(name, input);
    await until(`${name} erkannt`, 20, async () => (await state()).game === name);
    await sleep(3000);
    await until(`${name} wird aufgenommen`, 60, async () => (await state()).status.state === "recording" && (await state()).buffered < 8);
  };

  // ---------- Fenster schließt sich beim Spielstart ----------
  await show();
  await main.click(".clip .open");
  await main.click("#player-edit");
  await main.waitForSelector("#editor:not([hidden])");
  await play("Solo");
  await sleep(3000);
  check("Beim Bearbeiten bleibt das Fenster offen", windows() && (await main.isVisible("#editor")));
  game.kill();
  await until("Spiel zu", 20, async () => (await state()).game === null);
  await main.click("#editor-back");
  memory("Arbeitsspeicher vor dem Spielstart");
  await open("Solo");
  await until("Browser nach Spielstart beendet", 30, () => !browsers());
  await browser.close().catch(() => {});
  await sleep(12000);
  memory("Arbeitsspeicher im Spiel");
  file = await created(".mp4", () => press("F8"));
  info = probe(file);
  check("Spielstart schließt das Fenster, F8 speichert weiter", path.basename(path.dirname(file)) === "Solo" && info.seconds >= 9 && !info.errors && running("clipper") === 1, info);
  await start();
  await until("Fenster mitten im Spiel", 15, windows);
  await sleep(4000);
  front("Solo");
  await sleep(5000);
  check("Mitten im Spiel geöffnet bleibt es offen", windows() && (await state()).game === "Solo");
  game.kill();
  await until("Spiel zu", 20, async () => (await state()).game === null);
  await settings();
  await main.click('.tab:text-is("Programm")');
  await main.click('input[aria-label="Fenster beim Spielstart schließen"]');
  await until("Schalter aus", 10, async () => !(await state()).settings.close_in_game);

  // ---------- Exklusives Vollbild ----------
  // Fenster und Bildschirm zeigen dann nur ein altes Bild, Schwarz oder den Desktop dahinter. Statt das zu speichern,
  // muss clipper den Grund nennen und beheben.
  const full = path.join(steam, "steamapps", "common", "Vollbild", "vollbild.exe");
  fs.mkdirSync(path.dirname(full), { recursive: true });
  execFileSync("gcc", ["tests/bild/vollbild.c", "-o", full, "-ld3d11", "-ldxguid", "-luuid"]);
  const layers = "HKCU:\\Software\\Microsoft\\Windows NT\\CurrentVersion\\AppCompatFlags\\Layers";
  ps(`[void](New-Item '${layers}' -Force); Set-ItemProperty '${layers}' '${full}' '~ DISABLEDXMAXIMIZEDWINDOWEDMODE HIGHDPIAWARE'`);
  const launchFull = async (...args) => {
    game = spawn(full, [...args, "Vollbild Fenster"], { stdio: "ignore" });
    await sleep(2000);
    front("Vollbild");
  };
  const blocked = async () => (await state()).blocked?.message ?? "";
  const nothingSaved = async () => { const before = files().length; press("F8"); await sleep(8000); return files().length === before; };
  /** Mittlere Farbe der letzten Bilder. Das Spiel ist rot, ein anderes Fenster oder Schwarz nicht. */
  const red = (file) => {
    const [r, g, b] = spawnSync("ffmpeg", ["-v", "error", "-sseof", "-0.5", "-i", file, "-vf", "scale=1:1:flags=area", "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]).stdout;
    return r > 90 && g < 40 && b < 40 ? true : [r, g, b];
  };
  await launchFull();
  await until("Hinweis zum Vollbild", 40, async () => (await blocked()).startsWith("Vollbild läuft im exklusiven"));
  check("Exklusives Vollbild: Grund statt altem Bild", (await state()).status.state === "blocked" && (await state()).buffered === 0 && (await state()).blocked.ticked.length === 1, await state());
  check("F8 speichert dort keinen falschen Clip", await nothingSaved());
  game.kill();
  await until("Desktop wird wieder aufgenommen", 40, async () => { const s = await state(); return s.game === null && s.status.state === "recording"; });
  await main.click('#notice button:text-is("Haken entfernen")');
  await until("Haken ist weg", 10, async () => (await blocked()).startsWith("Der Haken ist weg"));
  const layer = ps(`(Get-ItemProperty '${layers}').'${full}'`);
  check("Ein Klick nimmt nur diesen Haken weg", layer === "~ HIGHDPIAWARE", layer);
  await launchFull();
  await until("Vollbild ohne Haken", 60, async () => { const s = await state(); return s.game === "Vollbild" && s.status.state === "recording" && s.buffered >= 4; });
  file = await created(".mp4", () => press("F8"));
  check("Danach ist das Vollbild im Clip", red(file) === true, red(file));
  game.kill();
  await until("Spiel zu", 20, async () => (await state()).game === null);

  // ---------- Falsches Bild ----------
  // Mit einer Hilfs-DLL nimmt ffmpeg auch ohne Grafikkarte einzelne Fenster auf, wie auf einem richtigen PC.
  const bin = path.dirname(app);
  const quit = async () => { await browser.close().catch(() => {}); kill("clipper"); await until("clipper und ffmpeg beendet", 20, () => !running("clipper") && !running("ffmpeg") && !running("echt")); };
  await quit();
  fs.mkdirSync(path.join(bin, "bild"), { recursive: true });
  fs.renameSync(path.join(bin, "ffmpeg.exe"), path.join(bin, "bild", "echt.exe"));
  execFileSync("gcc", ["-O1", "-municode", "-o", path.join(bin, "ffmpeg.exe"), "tests/bild/huelle.c", "-lgdi32"]);
  execFileSync("gcc", ["-O1", "-shared", "-o", path.join(bin, "bild", "d3d11.dll"), "tests/bild/d3d11.c", "-ldxguid"]);
  execFileSync("gcc", ["-O1", "-o", "spiel.exe", "tests/bild/spiel.c", "-ld3d11", "-ld3d12", "-ldxgi", "-lgdi32"]);
  fs.writeFileSync(path.join(bin, "bild", "nvenc"), "");
  // So hinterlassen es manche Optimierungs-Tools.
  const service = () => ps('(Get-ItemProperty "HKLM:\\SYSTEM\\CurrentControlSet\\Services\\CaptureService").Start');
  execFileSync("sc.exe", ["config", "CaptureService", "start=", "disabled"]);
  await start();
  const missing = await until("Hinweis zum Dienst", 20, async () => (await main.textContent("#notice")).startsWith("Der Windows-Dienst für flüssige Aufnahmen ist abgeschaltet")).catch(() => false);
  check("clipper merkt, dass der Aufnahmedienst aus ist", missing && service() === "4", [await main.textContent("#notice"), service()]);
  await main.click("#notice >> text=Einschalten");
  const back = await until("Dienst an", 20, async () => (await main.textContent("#notice")).includes("Starte jetzt noch den PC neu")).catch(() => false);
  check("Ein Klick schaltet ihn wieder ein", back && service() === "3", [await main.textContent("#notice"), service()]);
  /** Startet das Testspiel: blau ist das Menü, ab Sekunde `from` rot das Spiel. */
  const stage = async (name, api, event, from, to, kind = "randlos") => {
    const exe = path.join(steam, "steamapps", "common", name, "testspiel.exe");
    fs.mkdirSync(path.dirname(exe), { recursive: true });
    fs.copyFileSync("spiel.exe", exe);
    const began = Date.now();
    game = spawn(exe, [api, kind, event, `${name} Fenster`], { stdio: "ignore", env: { ...env, AB: String(from), BIS: String(to) } });
    await sleep(2000);
    front(name);
    await until(`${name} wird aufgenommen`, 40, async () => { const s = await state(); return s.game === name && s.status.state === "recording" && s.buffered >= 3 && s.buffered < 40; });
    return (second) => sleep(Math.max(0, began + second * 1000 - Date.now()));
  };
  /** Farbe der Bildmitte alle 0,2 s (b = Menü, r = Spiel, g = fremdes Fenster, s = schwarz), neue Bilder in den letzten vier Sekunden und das längste Standbild. */
  const view = (file) => {
    const raw = (...args) => spawnSync("ffmpeg", ["-v", "error", "-i", file, "-map", "0:v", "-vf", args[0], "-f", "rawvideo", "-pix_fmt", args[1], "-"], { maxBuffer: 1e9 }).stdout;
    const rgb = raw("fps=5,scale=9:9:flags=area,crop=1:1:4:4", "rgb24");
    const name = (r, g, b) => Math.max(r, g, b) < 25 ? "s" : g > 80 && g > 2 * r && g > 2 * b ? "g" : r > 2 * b ? "r" : b > 2 * r ? "b" : "?";
    const colors = Array.from({ length: rgb.length / 3 }, (_, i) => name(...rgb.subarray(3 * i, 3 * i + 3))).join("");
    const gray = raw("fps=10,scale=16:1:flags=area", "gray");
    const changed = (i) => gray.subarray(i, i + 16).some((v, x) => Math.abs(v - gray[i - 16 + x]) > 6);
    const moves = Array.from({ length: gray.length / 16 - 1 }, (_, i) => changed(16 * (i + 1)));
    let [still, longest] = [0, 0];
    for (const move of moves) longest = Math.max(longest, still = move ? 0 : still + 0.1);
    return { colors, fresh: moves.slice(-40).filter(Boolean).length, standbild: Number(longest.toFixed(1)) };
  };
  const ways = () => [...fs.readFileSync(log, "utf8").matchAll(/Nimmt auf: (\w+)/g)].map((m) => m[1]);
  const trouble = [];
  /** Speichert immer wieder, bis `done` zutrifft. Was dabei entsteht, darf am Ende nie stehen und nie etwas Fremdes zeigen. */
  const keepSaving = async (what, seconds, done, saveClip = () => press("F8")) => {
    const before = new Set(files());
    for (const end = Date.now() + seconds * 1000; !(await done()); await sleep(2000)) {
      if (Date.now() > end) { trouble.push(`${what} dauert zu lange`); break; }
      await saveClip();
    }
    await sleep(6000);
    for (const clip of files().filter((f) => !before.has(f))) {
      const seen = view(clip);
      console.log(`       ${what}: ${JSON.stringify(seen)}`);
      if (/[gs]/.test(seen.colors) || seen.standbild > 4) trouble.push({ what, ...seen });
    }
  };
  const good = (seen, color) => seen.colors.endsWith(color.repeat(10)) && !/[gs]/.test(seen.colors) && seen.fresh > 10 && seen.standbild < 3;

  // Hängt auch der Bildschirm, kommt vor dem langsamen GDI noch dieser Weg, auch für einen Ausschnitt.
  const part = "bericht/ausschnitt.mp4";
  execFileSync(path.join(bin, "ffmpeg.exe"), ["-v", "error", "-y", "-r", "60", "-f", "lavfi", "-i", "ddagrab=framerate=150:dup_frames=0:offset_x=112:offset_y=159:video_size=800x450",
    "-vf", "hwdownload,format=bgra,format=yuv420p", "-frames:v", "1", "-c:v", "libx264", part]);
  const shape = execFileSync("ffprobe", ["-v", "error", "-show_entries", "stream=width,height", "-of", "csv=p=0", part], { encoding: "utf8" }).trim();
  check("Ein Ausschnitt geht ohne GDI", shape === "800,450", shape);

  const kept = new Set(files(""));
  // Auf einer ausgelasteten Grafikkarte schafft die gewohnte Variante zu wenige Bilder. clipper muss selbst eine bessere finden.
  await stage("Ruckelt", "flip", "nichts", 5, 400);
  const labels = () => [...fs.readFileSync(log, "utf8").matchAll(/Nimmt auf: .* mit (\S+)/g)].map((m) => m[1]);
  const usual = labels().at(-1);
  await until("flüssigere Variante", 200, () => fs.readFileSync(log, "utf8").includes("Nimmt ab jetzt die flüssigste Variante")).catch(() => {});
  await sleep(4000);
  await until("neue Aufnahme", 30, async () => (await state()).buffered >= 8).catch(() => {});
  const compare = fs.readFileSync(log, "utf8").split("\n").filter((line) => /Vergleich:|flüssigste/.test(line));
  check("Ruckelt die Aufnahme, findet clipper selbst eine flüssigere", usual === "fenster/Nvenc/gpu" && labels().at(-1) !== usual && compare.some((line) => line.includes("flüssigste")), [usual, labels().at(-1), compare]);
  const smooth = view(await created(".mp4", () => press("F8")));
  check("Danach ist das Spiel im Clip", good(smooth, "r"), smooth);
  game.kill();
  await until("Spiel zu", 20, async () => (await state()).game === null);
  await quit();
  fs.rmSync(path.join(bin, "bild", "nvenc"));
  await start();

  // Das Spiel öffnet ein neues Fenster und lässt das alte stehen: Die Aufnahme des alten zeigt für immer das Menü.
  let at = await stage("Altes Fenster", "flip", "neufenster-oben", 50, 400);
  check("Ein normales Spiel nimmt clipper aus seinem Fenster auf", ways().at(-1) === "Window", ways());
  const started = fs.readFileSync(log, "utf8").split("Nimmt auf:").at(-1);
  check("Die Aufnahme hat Vorrang auf der Grafikkarte", started.includes("Vorrang auf der Grafikkarte: ja"), started.slice(0, 300));
  await buffered(8);
  let seen = view(await created(".mp4", () => press("F8")));
  check("Das Menü ist im Clip", good(seen, "b"), seen);
  press("Alt", "F9");
  await until("Aufnahme an", 10, async () => (await state()).taping != null);
  await at(50);
  const tapes = async () => (await main.evaluate(() => window.__TAURI__.core.invoke("list_clips"))).filter((c) => c.kind === "recording").length;
  const had = await tapes();
  await keepSaving("Altes Fenster hängt", 40, () => ways().at(-1) === "Screen");
  check("Hängt das Fenster, nimmt clipper von selbst den Bildschirm", ways().at(-1) === "Screen", ways());
  check("Die laufende Aufnahme endet und bleibt erhalten", (await state()).taping == null && (await tapes()) === had + 1, [had, await tapes()]);
  const latest = (seconds) => main.evaluate((seconds) => window.__TAURI__.core.invoke("save_clip", { seconds, sound: "all" }), seconds);
  // Nur die letzten Sekunden: Davor hat der Testrechner die Clips von eben ausgewertet und kam mit dem Aufnehmen kaum nach.
  await sleep(7000);
  seen = view(await created(".mp4", () => latest(5)));
  check("Danach ist das Spiel im Clip", good(seen, "r"), seen);

  // Jetzt kommt das Bild vom Bildschirm. Was sich davor schiebt, darf trotzdem nirgends landen.
  const discord = path.resolve("Discord.exe");
  fs.copyFileSync("spiel.exe", discord);
  /** Stellt „Was aufnehmen“ um und leert den Puffer. */
  const choose = async (kind) => {
    await main.evaluate(async (source) => {
      const { invoke } = window.__TAURI__.core;
      await invoke("set_settings", { settings: { ...(await invoke("state")).settings, source } });
      await invoke("set_paused", { paused: true });
      await new Promise((done) => setTimeout(done, 1000));
      await invoke("set_paused", { paused: false });
    }, { kind });
    await until(`Quelle ${kind}`, 40, async () => { const s = await state(); return s.status.state === "recording" && s.buffered >= 5; });
  };
  /** Öffnet ein fremdes Fenster über dem Spiel und wartet, bis es wirklich zu sehen ist. Das dauert auf dem Testrechner verschieden lange. */
  const visit = async (size, how = "aktiv") => {
    const [began, window] = [Date.now(), spawn(discord, ["fremd", size, how, "90"], { stdio: "ignore" })];
    await until("Discord ist zu sehen", 40, () => ps("(Get-Process Discord).MainWindowTitle") === "Fremdes Fenster");
    console.log(`       Discord (${size}) nach ${Date.now() - began} ms zu sehen`);
    return window;
  };
  // In Discord tut sich immer etwas. Steht alles still, liefert Windows kein neues Bild, und ffmpeg behält das letzte noch für sich.
  const visitor = await visit("voll", "belebt");
  await sleep(6000);
  // F8 speichert hier nur zehn Sekunden, und so lange liegt Discord vielleicht schon davor.
  seen = view(await created(".mp4", () => latest(30)));
  check("Mit „Spiel, sonst Hauptbildschirm“ läuft es weiter, und Discord ist dabei", /r.*g{15}$/.test(seen.colors) && (await state()).status.state === "recording", { ...seen, status: (await state()).status });
  visitor.kill();
  await sleep(500);
  front("Altes Fenster");
  await choose("game");
  for (const size of ["voll", "teil"]) {
    const taping = size === "voll";
    if (taping) press("Alt", "F9");
    await sleep(5000); // Das Nachmessen davor braucht alle Kerne, die Bilder aus dieser Zeit zählen nicht.
    const other = await visit(size);
    const waits = await until("Pause", 10, async () => { const s = await state(); return s.status.state === "waiting" && s.game === "Altes Fenster"; }).catch(() => false);
    const shots = files(".png").length;
    press("Alt", "F8");
    await sleep(6000);
    check(`Discord davor (${size}): clipper wartet, kein Screenshot`, waits && files(".png").length === shots, [(await state()).status, files(".png").length - shots]);
    seen = view(await created(".mp4", () => press("F8")));
    check(`F8 speichert dabei, was vorher war (${size})`, good(seen, "r"), seen);
    // Länger als zehn Sekunden: Früher lag der Ton danach neben dem Bild.
    if (taping) await sleep(6000);
    other.kill();
    await sleep(500);
    front("Altes Fenster");
    await until("geht weiter", 15, async () => (await state()).status.state === "recording");
    await buffered(5);
    seen = view(await created(".mp4", () => press("F8")));
    check(`Danach ist nur das Spiel im Clip (${size})`, good(seen, "r"), seen);
    if (!taping) continue;
    const tape = await created(".mp4", () => press("Alt", "F9"));
    const ends = ["v:0", "a:0"].map((track) => Number(execFileSync("ffprobe", ["-v", "error", "-select_streams", track, "-show_entries", "packet=pts_time", "-of", "csv=p=0", tape], { encoding: "utf8" }).trim().split(/[\s,]+/).at(-1)));
    seen = view(tape);
    check("In der Aufnahme ist Discord nicht zu sehen, und der Ton passt zum Bild", !/[gs]/.test(seen.colors) && Math.abs(ends[0] - ends[1]) < 1.5 && ends[0] > 15, { ...seen, ends });
  }
  await choose("auto");
  // Schließt sich das Spiel, liegt dort sofort der Desktop.
  press("Alt", "F9");
  await sleep(5000);
  const earlier = new Set(files());
  await created(".mp4", () => { game.kill(); press("F8"); });
  await until("Spiel zu", 20, async () => (await state()).game === null);
  await sleep(5000);
  const ended = files().filter((f) => !earlier.has(f)).map(view);
  check("Geht das Spiel zu, endet alles mit dem Spiel und nicht mit dem Desktop", ended.length === 2 && ended.every((seen) => /^r+$/.test(seen.colors)), ended);

  // Das Spiel lädt und antwortet Windows nicht. Ab Windows 11 24H2 steht dann die Aufnahme seines Fensters.
  at = await stage("Haengt", "zwoelf", "haengt", 40, 400);
  await at(42);
  // Ein Klick wie von einem ungeduldigen Spieler, darauf legt Windows „Keine Rückmeldung“ darüber.
  for (const second of [43, 46]) { await at(second); pressAnd("[void][Win.K]::SetCursorPos(500, 400); [Win.K]::mouse_event(2,0,0,0,[UIntPtr]::Zero); [Win.K]::mouse_event(4,0,0,0,[UIntPtr]::Zero)"); }
  // Das Fenster „Keine Rückmeldung“ gehört dem dwm. Solange es vorne ist, kamen nachgemachte Tasten nie an, auch nicht bei der alten Fassung.
  const byClick = () => latest(30);
  await keepSaving("Spiel antwortet nicht", 50, () => ways().at(-1) === "Screen", byClick);
  check("Antwortet das Spiel nicht, nimmt clipper den Bildschirm", ways().at(-1) === "Screen", ways());
  await buffered(5);
  await sleep(5000);
  seen = view(await created(".mp4", byClick));
  // Auf einem zweiten Weg gefilmt, was der Spieler sieht.
  const desktop = "bericht/haengt.mp4";
  execFileSync("ffmpeg", ["-v", "error", "-y", "-f", "gdigrab", "-framerate", "10", "-t", "5", "-i", "desktop", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", desktop]);
  const real = view(desktop);
  check("Auch dann ist das Spiel im Clip", (await state()).game === "Haengt" && [seen, real].every((v) => /r{10}$/.test(v.colors) && !/[gs]/.test(v.colors) && v.fresh > 10), { seen, real });
  check("Kein Clip mit falschem oder stehendem Bild", trouble.length === 0, trouble);
  game.kill();
  await until("Spiel zu", 20, async () => (await state()).game === null);

  // Fehler nach Wunsch, siehe huelle.c. `via` ist, was nach jedem „Nimmt auf“ hinter „mit“ steht.
  const fault = (name, on) => on ? fs.writeFileSync(path.join(bin, "bild", name), "") : fs.rmSync(path.join(bin, "bild", name));
  const via = () => [...fs.readFileSync(log, "utf8").matchAll(/^(\S+) Nimmt auf: (\w+) .* mit (\w+)\//gm)].map(([, time, grab, way]) => ({ time, grab, way }));
  // Ein Spiel im Fenster, das sich nicht aufnehmen lässt: ausgeschnitten aus dem Bildschirm, aber nicht langsam.
  fault("fenster-fehlt", true);
  await stage("Kleines Fenster", "flip", "nichts", 5, 400, "fenster");
  check("Ein Fenster kommt zugeschnitten vom Bildschirm, ohne GDI", via().at(-1).grab === "Area" && via().at(-1).way !== "gdi", via().at(-1));
  await buffered(8);
  let piece = await created(".mp4", () => press("F8"));
  check("Im Clip ist nur das Spiel", good(view(piece), "r") && probe(piece).width < 760 && probe(piece).height < 560, { ...view(piece), width: probe(piece).width, height: probe(piece).height });
  game.kill();
  await until("Spiel zu", 20, async () => (await state()).game === null);

  // Hängt auch der Bildschirm, kommt vor dem langsamen Weg noch ein schneller. Hier drückt niemand F8, clipper muss es selbst merken.
  fault("bildschirm-haengt", true);
  await stage("Bildschirm haengt", "flip", "nichts", 5, 400);
  const hung = Date.now();
  await until("nächster Weg", 40, () => via().at(-1).way === "dda").catch(() => {});
  check("Hängt der Bildschirm, geht es schnell auf dem nächsten schnellen Weg weiter", via().at(-1).way === "dda" && Date.now() - hung < 20e3, [Date.now() - hung, via().slice(-3)]);
  fault("bildschirm-haengt", false);
  fault("fenster-fehlt", false);
  await buffered(8);
  piece = await created(".mp4", () => press("F8"));
  check("Auch darüber ist das Spiel im Clip", good(view(piece), "r"), view(piece));

  // Alle schnellen Wege fallen aus. Das muss man sehen, und danach geht es von selbst wieder schnell.
  fault("ohne", true);
  const again = (paused) => main.evaluate((paused) => window.__TAURI__.core.invoke("set_paused", { paused }), paused);
  await again(true); await sleep(1000); await again(false);
  await until("langsame Aufnahme", 40, async () => (await state()).status.slow === true).catch(() => {});
  await sleep(2000);
  if ((await main.textContent("#notice")).startsWith("Die CPU nimmt auf")) await main.click("#notice >> text=Verstanden");
  const told = [await main.textContent("#rate"), await main.textContent("#notice")];
  check("Langsame Aufnahme steht im Fenster", told[0] === "langsame Aufnahme" && told[1].startsWith("clipper nimmt gerade langsam auf"), [told, (await state()).status]);
  fault("ohne", false);
  const fast = await until("wieder schnell", 60, async () => (await state()).status.slow === false).catch(() => false);
  check("Danach wechselt clipper von selbst zurück", fast && via().at(-1).way !== "gdi", via().at(-1));
  console.log(fs.readFileSync(log, "utf8").split("\n").filter((line) => /Nimmt auf|ab jetzt|Das Bild|Bild steht|Nichts gesp|nicht mehr über|wieder schnell|Kopien|Ghost|keine Bilder|unterbrochen|Spiel: /.test(line)).join("\n"));
  game.kill();
  await until("Spiel zu", 20, async () => (await state()).game === null);
  await quit();
  // Weiter unten zählen wieder nur die Clips von vorher, und die neueste Aufnahme ist die mit dem Marker.
  for (const file of files("").filter((f) => !kept.has(f) && fs.statSync(f).isFile())) fs.rmSync(file);
  fs.rmSync(path.join(bin, "ffmpeg.exe"));
  fs.renameSync(path.join(bin, "bild", "echt.exe"), path.join(bin, "ffmpeg.exe"));
  fs.rmSync(path.join(bin, "bild"), { recursive: true });
  await start();
  await until("Aufnahme", 60, async () => (await state()).status.state === "recording");

  // ---------- Schwarzes Bild ----------
  await play("Dunkel", ["-f", "lavfi", "-i", "color=black:s=800x450:r=30"]);
  const dark = await until("Hinweis zum schwarzen Bild", 70, async () => (await blocked()).startsWith("Das Bild von Dunkel kommt nicht an")).catch(() => false);
  check("Überall schwarz: Hinweis, und es wird weiter geschaut", dark && (await state()).status.state === "recording", await state());
  check("F8 speichert keinen schwarzen Clip", await nothingSaved());
  game.kill();
  await until("Spiel zu", 20, async () => (await state()).game === null);
  await play("Dunkel");
  check("Im Fenster verschwindet er", await until("Hinweis weg", 40, async () => !(await state()).blocked).catch(() => false), (await state()).blocked);
  game.kill();
  await until("Spiel zu", 20, async () => (await state()).game === null);

  await play("Test Spiel");
  check("Spiel erkannt, mit ausgeschaltetem Schalter bleibt das Fenster offen", windows());
  await buffered(10);
  file = await created(".mp4", () => press("F8"));
  info = probe(file);
  check("Clip im Ordner des Spiels", path.basename(path.dirname(file)) === "Test Spiel", file);
  check("Spielbild ist zu sehen", info.contrast > 60 && !info.errors, info);
  // Das Fenster von clipper ist dabei offen und fragt jede Sekunde den Stand ab.
  const frozen = stills(file);
  check("Keine Standbilder bei offenem Fenster", frozen.ms_zusammen < 1000, frozen);
  check("Ohne Grafikkarte bleibt es langsam, und das steht auch da", (await main.textContent("#rate")) === "langsame Aufnahme", await main.textContent("#rate"));

  // Neben dem Spiel den letzten Clip für Discord verkleinern. Die Aufnahme darf davon nichts merken.
  fs.utimesSync(hevc, new Date(), new Date());
  press("Alt", "F7");
  await sleep(4000);
  const sharing = running("ffmpeg") > 1;
  await sleep(6000);
  await main.evaluate(() => window.__TAURI__.core.invoke("cancel_export"));
  await sleep(1000);
  file = await created(".mp4", () => press("F8"));
  const busy = stills(file);
  check("Keine Standbilder neben einem Export", sharing && busy.ms_zusammen < 1000, { ...busy, sharing });
  fs.rmSync(file);

  // Windows gleicht die Uhr von selbst ab, oft kurz nach dem Hochfahren. Danach ruckelte früher jeder Clip.
  ps("[void](Set-Date (Get-Date).AddMilliseconds(600))");
  await sleep(13000);
  file = await created(".mp4", () => press("F8"));
  const shifted = stills(file);
  check("Keine Standbilder, nachdem die Uhr gestellt wurde", shifted.ms_zusammen < 1000, shifted);
  fs.rmSync(file);

  await settings();
  await main.click('.tab:text-is("Spiele")');
  await pick("Eigene Werte für", "Test Spiel");
  await main.waitForSelector('select[aria-label="Bilder pro Sekunde in Test Spiel"]');
  await pick("Bilder pro Sekunde in Test Spiel", "30");
  await until("Werte des Spiels", 60, async () => { const s = await state(); return s.active.fps === 30 && s.settings.fps === 60 && s.status.state === "recording"; });
  check("Eigene Werte für ein Spiel", true);
  await main.click('.tab:text-is("Aufnahme")');

  await settings();
  const option = await until("Fenster in der Liste", 20, async () => {
    await show(); await settings(); await sleep(500);
    return main.locator('select[aria-label="Was aufnehmen"] option', { hasText: "Test Spiel Fenster" }).getAttribute("value").catch(() => null);
  });
  await pick("Was aufnehmen", option);
  await until("Fenster wird aufgenommen", 60, async () => (await state()).status.state === "recording");
  check("Fenster als Quelle", (await state()).settings.source.kind === "window", (await state()).settings.source);
  game.kill();
  await until("wartet auf das Fenster", 30, async () => (await state()).status.state === "waiting");
  check("Fenster zu, clipper wartet", true);
  await pick("Was aufnehmen", "monitor:0");
  await buffered(3);
  check("Nach dem Spiel gelten wieder die normalen Werte", (await state()).active.fps === 60);

  // ---------- Auto-Clips ----------
  await settings();
  await pick("Was aufnehmen", "auto");
  await main.click('.tab:text-is("Auto-Clips")');
  const switches = { "Counter-Strike 2": "3 Kills in einer Runde", "Dota 2": "Doppel-Kill", "KovaaK's": "Ganzes Szenario", "League of Legends": "Doppel-Kill",
    "Marvel Rivals": "Sechsfach-Kill", "Overwatch": "Dreifach-Kill", "Rocket League": "Tor" };
  // Die Schalter eines Spiels erscheinen erst, wenn es ausgeklappt ist.
  const flip = async () => {
    for (const [name, label] of Object.entries(switches)) {
      const group = main.locator("details", { has: main.locator(`h2:text-is("${name}")`) });
      if ((await group.getAttribute("open")) === null) await group.locator("summary").click();
      await group.locator(`input[aria-label="${label}"]`).click();
    }
  };
  check("Spiele sind eingeklappt", (await main.locator("details").count()) === 9 && (await main.locator(".switches").count()) === 0);
  await flip();
  await until("Schalter an", 10, async () => (await state()).settings.auto.on.length === 7);
  await main.screenshot({ path: "bericht/auto-schalter.png" });
  const connected = () => [csConfig, dotaConfig].filter((file) => fs.existsSync(file) && fs.readFileSync(file, "utf8").includes("127.0.0.1:47810")).length;
  check("Spiele sind verbunden", connected() === 2 && rates() === "2,2", [connected(), rates()]);

  /** Spielt `name` und prüft den Clip, der dabei von selbst entsteht. */
  const auto = (name, title, seconds, act, input) => record(name, title, seconds, act, input).catch((e) => check(`Auto-Clip in ${name}`, false, { fehler: String(e), abspieler: clock })).finally(() => game.kill());
  const record = async (name, title, seconds, act, input) => {
    await play(name, input);
    await buffered(14); // Der Clip beginnt zehn Sekunden vor dem Ereignis und soll nur das Spiel zeigen.
    const count = files().length;
    const clip = await created(".mp4", act, 80);
    await sleep(3000);
    const [info, still] = [probe(clip), stills(clip)];
    const right = path.basename(clip).startsWith(`${title} `) && path.basename(path.dirname(clip)) === name;
    check(`Auto-Clip in ${name}`, right && files().length === count + 1 && Math.abs(info.seconds - seconds) < 3 && info.audio === 4 && still.ms_zusammen < 1000 && !info.errors,
      { clip: path.basename(clip), ...info, ...still, erwartet: seconds });
    game.kill();
    await until("Spiel zu", 20, async () => (await state()).game === null);
  };

  await auto("Counter-Strike Global Offensive", "Dreifach-Kill", 19, async () => {
    const send = (kills, phase = "live", steamid = "1") => fetch("http://127.0.0.1:47810", { method: "POST", body: JSON.stringify({
      provider: { steamid: "1" }, round: { phase }, player: { steamid, state: { health: 100, round_kills: kills, round_killhs: 0 }, match_stats: { mvps: 0 } } }) });
    for (const [kills, pause] of [[0, 500], [1, 2000], [2, 2000], [3, 1000]]) { await send(kills); await sleep(pause); }
    await send(5, "live", "2"); // tot, schaut jetzt einem anderen zu
  });

  await auto("dota 2 beta", "Doppel-Kill", 19, async () => {
    const send = (kills) => fetch("http://127.0.0.1:47810", { method: "POST", body: JSON.stringify({
      map: { game_state: "DOTA_GAMERULES_STATE_GAME_IN_PROGRESS" }, player: { steamid: "1", team_name: "dire", kills } }) });
    for (const [kills, pause] of [[4, 1000], [5, 4000], [6, 0]]) { await send(kills); await sleep(pause); }
  });

  await auto("FPSAimTrainer", "VT Test 60s", 27, async () => {
    check("KovaaK's hält mehr im Puffer", (await state()).buffer_seconds === 75, (await state()).buffer_seconds);
    await sleep(12000);
    const two = (n) => String(n).padStart(2, "0");
    const [end, start] = [new Date(), new Date(Date.now() - 22000)];
    const clock = (d, mark) => [d.getHours(), d.getMinutes(), d.getSeconds()].map(two).join(mark);
    const stats = path.join(steam, "steamapps/common/FPSAimTrainer/FPSAimTrainer/stats");
    fs.writeFileSync(path.join(stats, `VT Test 60s - Challenge - ${end.getFullYear()}.${two(end.getMonth() + 1)}.${two(end.getDate())}-${clock(end, ".")} Stats.csv`),
      `Kill #,Timestamp\r\n\r\nScore:,823.5\r\nScenario:,VT Test 60s\r\nChallenge Start:,${clock(start, ":")}.000\r\n`);
  });

  // Hier meldet das Spiel nichts, die Kills stehen nur im Bild.
  const nothing = async () => {};
  // Der Titel ist das höchste eingeschaltete Ereignis. Manche Namen zeigt die Szene keine Sekunde lang,
  // clipper sieht also nicht immer alle fünf.
  await auto("Overwatch", "Dreifach-Kill", 21, nothing, await film("overwatch.mp4", "-filter_complex",
    `${small},split=3[a][b][c];[a]${calm(40)}[vor];[b]setpts=1.2*PTS[kills];[c]${calm(30)}[nach];[vor][kills][nach]concat=n=3:v=1:a=0,fps=30`));
  await auto("MarvelRivals", "Sechsfach-Kill", 23, nothing, await film("rivals.mp4", "-f", "rawvideo", "-pix_fmt", "gray", "-s", "54x20", "-framerate", "1/2",
    "-i", "assets/rivals.gray", "-filter_complex",
    `${small},${calm(80)}[bild];[1:v]scale=56:21,format=yuv420p,setpts=PTS+40/TB[wort];[bild][wort]overlay=944:266:enable='between(t,40,50)'`));

  const pfx = path.resolve("test.pfx");
  ps(`$c = New-SelfSignedCertificate -DnsName localhost -CertStoreLocation Cert:/CurrentUser/My;
    [void](Export-PfxCertificate $c '${pfx}' -Password (ConvertTo-SecureString test -AsPlainText -Force) -CryptoAlgorithmOption AES256_SHA256)`);
  const events = [];
  const league = https.createServer({ pfx: fs.readFileSync(pfx), passphrase: "test" }, (request, response) =>
    response.end(JSON.stringify(request.url.endsWith("activeplayername") ? "Ich#EUW" : { Events: events }))).listen(2999, "127.0.0.1");
  await auto("League of Legends", "Doppel-Kill", 19, async () => {
    const kill = (EventName, KillerName, more) => events.push({ EventID: events.length, EventName, KillerName, Assisters: [], ...more });
    kill("ChampionKill", "Gegner");
    await sleep(5000);
    kill("ChampionKill", "Ich");
    await sleep(4000);
    kill("ChampionKill", "Ich");
    kill("Multikill", "Ich", { KillStreak: 2 });
  });
  league.closeAllConnections();
  league.close();

  const me = { Name: "Ich", Shortcut: 1, TeamNum: 0 };
  let match;
  const say = (Event, data) => match?.write(JSON.stringify({ Event, Data: JSON.stringify(data) }));
  const rocket = net.createServer((socket) => { match = socket; socket.on("error", () => {}); }).listen(49125, "127.0.0.1");
  const ticks = setInterval(() => say("UpdateState", { Game: { bHasTarget: true, bReplay: false, Target: me } }), 500);
  await auto("rocketleague", "Tor", 15, async () => {
    await until("Verbindung zu Rocket League", 10, () => match);
    await sleep(1000);
    say("GoalScored", { Scorer: { Name: "Er", Shortcut: 5, TeamNum: 1 } });
    await sleep(2000);
    say("GoalScored", { Scorer: me });
  });
  clearInterval(ticks);
  match?.destroy();
  rocket.close();

  await main.click("#filters >> text=Auto-Clips");
  check("Auto-Clips haben einen eigenen Bereich", (await main.locator(".clip").count()) === 7, await main.locator(".clip .name").allTextContents());
  await main.screenshot({ path: "bericht/auto-clips.png" });
  await settings();
  await main.click('.tab:text-is("Auto-Clips")');
  await flip();
  await until("Schalter aus", 10, async () => (await state()).settings.auto.on.length === 0);
  await main.click('.tab:text-is("Aufnahme")');
  await pick("Was aufnehmen", "monitor:0");
  await buffered(3);
  check("Spiele sind wieder wie vorher", connected() === 0 && rates() === "0,0", [connected(), rates()]);

  // ---------- Letzten Clip für Discord kopieren ----------
  fs.utimesSync(hevc, new Date(), new Date());
  file = await created(".mp4", () => press("Alt", "F7"));
  await until("Kopie in der Zwischenablage", 60, () => clipboard() === path.basename(file));
  info = probe(file);
  check("Alt+F7 macht aus HEVC einen kleinen H.264-Clip", info.codec === "h264" && info.bytes <= 10e6 && info.seconds > 24 && !info.errors, { file, ...info });
  const count = files().length;
  ps("Set-Clipboard -Value leer");
  press("Alt", "F7");
  await until("Kopie in der Zwischenablage", 15, () => clipboard() === path.basename(file));
  check("Ein schon kleiner Clip wird direkt kopiert", files().length === count);

  // ---------- Bibliothek und Editor ----------
  await show();
  await main.fill("#search", "test spiel");
  await until("Suche", 5, async () => (await main.locator(".clip").count()) === 1);
  await main.click(".clip .open");
  await until("Wiedergabe", 20, () => main.evaluate(() => document.querySelector("#player-media video")?.currentTime > 0.5));
  check("Clip spielt in der App", true);
  await main.fill("#player-title", "Größter Sieg");
  await main.press("#player-title", "Enter");
  const renamed = path.join(clips, "Test Spiel", "Größter Sieg.mp4");
  await until("umbenannt", 10, () => fs.existsSync(renamed));
  // In einem Schritt, damit der Stern die Schlagwörter sicher noch beim Speichern trifft.
  await main.evaluate(() => {
    const tags = document.querySelector("#player-tags");
    tags.value = "sieg, knapp";
    tags.dispatchEvent(new Event("change"));
    document.querySelector("#player-star").click();
  });
  await until("Favorit", 10, () => { const m = JSON.parse(fs.readFileSync(path.join(clips, ".clipper.json"), "utf8"))["Test Spiel/Größter Sieg.mp4"]; return m?.favorite && m.tags.length === 2; });
  check("Umbenennen, Tags und Favorit", true);

  await main.click("#player-copy");
  await sleep(500);
  check("Clip in der Zwischenablage", clipboard().endsWith("Sieg.mp4"), clipboard());

  file = await created(".mp4", () => main.click("#player-small"));
  await until("Fortschritt zu", 60, async () => !(await main.locator("#job").isVisible()));
  check("Export unter 10 MB", probe(file).bytes <= 10e6 && !probe(file).errors, probe(file));

  const original = fs.readFileSync(renamed);
  await main.click("#player-edit");
  await main.waitForSelector("#editor:not([hidden])");
  await until("Vorschau geladen", 20, () => main.evaluate(() => document.getElementById("preview").readyState >= 2));
  await main.evaluate(() => { document.getElementById("preview").currentTime = 4; });
  await sleep(700);
  await main.click("#split");
  await main.selectOption("#speed", "0.5");
  await main.locator("#trim-end").evaluate((e) => { e.value = 6; e.dispatchEvent(new Event("input")); });
  await main.click("#add-text");
  await main.keyboard.type("Tor: 100 % 'ä'");
  await main.selectOption("#sequence select", { index: 2 });
  await until("dritter Abschnitt", 10, async () => (await main.locator(".block").count()) === 3);
  const total = (await main.textContent("#clock")).split(" von ")[1].split(":").reduce((a, b) => a * 60 + Number(b), 0);
  await main.screenshot({ path: "bericht/editor.png" });
  file = await created(".mp4", () => main.click("#export"));
  info = probe(file);
  check("Schnitt mit Zeitlupe, Text und zweitem Clip", Math.abs(info.seconds - total) < 1.6 && !info.errors, { ...info, erwartet: total });
  check("Original unverändert", fs.readFileSync(renamed).equals(original));

  // ---------- Hochformat, Zoom, Marker und Highlight-Video ----------
  await main.fill("#search", ""); // steht noch von der Suche oben drin
  await main.click("#filters >> text=Aufnahmen");
  await main.click(".clip .open");
  await main.click("#player-edit");
  await main.waitForSelector("#editor:not([hidden])");
  await until("Vorschau geladen", 20, () => main.evaluate(() => document.getElementById("preview").readyState >= 2));
  check("Marker im Editor", (await main.locator(".flag").count()) === 1);
  await main.click(".flag");
  await main.selectOption("#format", "portrait");
  const pull = async (dx, dy) => {
    await main.locator("#frame").scrollIntoViewIfNeeded();
    const box = await main.locator("#frame").boundingBox();
    const [x, y] = [box.x + box.width / 2, box.y + box.height / 2];
    await main.mouse.move(x, y);
    await main.mouse.down();
    await main.mouse.move(x + dx, y + dy, { steps: 4 });
    await main.mouse.up();
  };
  await pull(60, 0);
  await main.evaluate(() => { document.getElementById("preview").currentTime = 1; });
  await sleep(700);
  await main.click("#add-zoom");
  await pull(40, 70);
  const cut = (share) => main.locator("#trim-end").evaluate((e, share) => { e.value = Number(e.max) * share; e.dispatchEvent(new Event("input")); }, share);
  await cut(0.05);
  const gone = await main.locator("#zooms .text:visible").count();
  await cut(1);
  check("Weggeschnittener Zoom verschwindet und kommt zurück", gone === 0 && (await main.locator("#zooms .text:visible").count()) === 1);
  await main.evaluate(() => { document.getElementById("preview").currentTime = 2; });
  await sleep(700);
  await main.screenshot({ path: "bericht/hochformat.png" });
  await main.locator("#frame").screenshot({ path: "bericht/vorschau.png" });
  file = await created(".mp4", () => main.click("#export"), 120);
  info = probe(file);
  check("Hochformat mit Zoom exportiert", info.width === 1080 && info.height === 1920 && !info.errors, info);
  // Dieselbe Stelle in Vorschau und Kopie. Zum Vergleich eine Stelle ohne Zoom, die anders aussehen muss.
  const alike = (at) => Number(/All:([\d.]+)/.exec(spawnSync("ffmpeg", ["-hide_banner", "-i", "bericht/vorschau.png", "-ss", String(at), "-i", file,
    "-lavfi", "[0]scale=27:48:flags=area,format=gray[a];[1]scale=27:48:flags=area,format=gray[b];[a][b]ssim=shortest=1", "-frames:v", "1", "-f", "null", "-"], { encoding: "utf8" }).stderr)?.[1]);
  const [near, far] = [alike(2), alike(0.2)];
  check("Die Kopie sieht aus wie die Vorschau", near > 0.75 && near > far, { near, far });

  const moments = (await main.evaluate(() => window.__TAURI__.core.invoke("list_clips"))).filter((c) => c.auto);
  const expected = moments.reduce((sum, c) => sum + probe(c.path).seconds, 0);
  await main.click("#highlight-open");
  await main.selectOption("#highlight-clips", "1");
  await main.screenshot({ path: "bericht/highlight.png" });
  file = await created(".mp4", async () => { await main.click("#highlight-start"); await sleep(8000); memory("Arbeitsspeicher beim Highlight-Video"); }, 300);
  info = probe(file);
  check("Highlight-Video mit einem Klick", moments.length === 7 && Math.abs(info.seconds - expected) < 1.5 && !info.errors, { ...info, clips: moments.length, erwartet: expected });
  await until("wieder in der Bibliothek", 10, () => main.isVisible("#library"));

  // ---------- Mehrere Clips, Ziehen, Tasten, Namen und Design ----------
  const trio = path.join(clips, "Ziehen");
  fs.mkdirSync(trio);
  ["A", "B", "C"].forEach((name, i) => {
    fs.copyFileSync(renamed, path.join(trio, `${name}.mp4`));
    fs.utimesSync(path.join(trio, `${name}.mp4`), 1.7e9 + i, 1.7e9 + i);
  });
  await show();
  await main.fill("#search", "ziehen");
  await until("drei Kacheln", 10, async () => (await main.locator(".clip").count()) === 3);
  const card = (n) => main.locator(".clip .open").nth(n);
  await card(0).click({ modifiers: ["Control"] });
  await card(1).click({ modifiers: ["Shift"] });
  await main.fill("#selection-tag", "boss");
  await main.press("#selection-tag", "Enter");
  await main.click("#selection-star");
  const notes = () => { const m = JSON.parse(fs.readFileSync(path.join(clips, ".clipper.json"), "utf8")); return ["A", "B", "C"].map((n) => `${m[`Ziehen/${n}.mp4`]?.favorite ?? false} ${m[`Ziehen/${n}.mp4`]?.tags ?? ""}`).join(", "); };
  await until("Tag und Stern", 10, () => notes() === "false , true boss, true boss").catch(() => {});
  check("Tag und Stern für zwei Clips auf einmal", notes() === "false , true boss, true boss", notes());

  // Discord ist wie Edge ein Chromium. Was hier als Datei ankommt, kommt auch dort an.
  const place = (x, y, width, height, top) => pressAnd(`[void][Win.K]::SetWindowPos((Get-Process clipper | Where-Object MainWindowTitle -eq 'clipper').MainWindowHandle, [IntPtr](${top ? -1 : -2}), ${x}, ${y}, ${width}, ${height}, 0)`);
  place(0, 0, 820, 600, true);
  const edge = await chromium.launch({ channel: "msedge", headless: false, args: ["--window-position=500,0", "--window-size=524,600", "--do-not-de-elevate"] });
  const chat = await edge.newPage({ viewport: null });
  await chat.setContent(`<body style="height:100vh;margin:0"><script>
    window.got = [];
    document.ondragover = (e) => e.preventDefault();
    document.ondrop = async (e) => { e.preventDefault(); for (const f of [...e.dataTransfer.files]) got.push(f.name + " " + (await f.arrayBuffer()).byteLength); };
  </script>`);
  const dragOut = async (n, count) => {
    await card(n).scrollIntoViewIfNeeded(); // sonst liegt die Leiste mit der Auswahl darüber
    const origin = await main.evaluate(async () => ({ ...(await window.__TAURI__.window.getCurrentWindow().innerPosition()), scale: devicePixelRatio }));
    const box = await card(n).boundingBox();
    const [x, y] = [origin.x + (box.x + 60) * origin.scale, origin.y + (box.y + 50) * origin.scale].map(Math.round);
    const steps = Array.from({ length: 20 }, (_, i) => `@(${Math.round(x + ((920 - x) * (i + 1)) / 20)}, ${Math.round(y + ((350 - y) * (i + 1)) / 20)})`);
    await chat.evaluate(() => { window.got = []; });
    pressAnd(`[void][Win.K]::SetCursorPos(${x}, ${y}); Start-Sleep -Milliseconds 300; [Win.K]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 200;
      foreach ($p in ${steps.join(", ")}) { [void][Win.K]::SetCursorPos($p[0], $p[1]); [Win.K]::mouse_event(1, 1, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 50 };
      Start-Sleep -Milliseconds 700; [Win.K]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)`);
    await until("gezogene Dateien", 10, () => chat.evaluate((count) => window.got.length === count, count)).catch(() => {});
    return (await chat.evaluate(() => window.got)).sort().join(", ");
  };
  const size = fs.statSync(renamed).size;
  const both = await dragOut(0, 2);
  ps("Add-Type -AssemblyName System.Windows.Forms, System.Drawing; $b = New-Object Drawing.Bitmap 1024, 768; [Drawing.Graphics]::FromImage($b).CopyFromScreen(0, 0, 0, 0, $b.Size); $b.Save(\"$PWD\\bericht\\ziehen.png\")");
  check("Zwei ausgewählte Clips in ein anderes Programm gezogen", both === `B.mp4 ${size}, C.mp4 ${size}`, both);
  const single = await dragOut(2, 1);
  check("Ein anderer Clip kommt allein an", single === `A.mp4 ${size}`, single);
  check("Ziehen lässt Originale und Auswahl in Ruhe", fs.readdirSync(trio).length === 3 && (await main.locator(".clip.chosen").count()) === 2 && !(await main.isVisible("#player")));
  await edge.close();
  place(60, 20, 1080, 700, false);

  await main.click("#selection-clear");
  await card(0).focus();
  await main.keyboard.press("ArrowRight");
  await main.keyboard.press("ArrowLeft");
  await main.keyboard.press("Delete");
  await sleep(300);
  const asked = fs.readdirSync(trio).length;
  await main.keyboard.press("Delete");
  await until("gelöscht", 10, () => fs.readdirSync(trio).length === 2);
  check("Entf löscht erst beim zweiten Druck", asked === 3 && !fs.existsSync(path.join(trio, "C.mp4")), fs.readdirSync(trio));
  await main.fill("#search", "");
  fs.rmSync(trio, { recursive: true, maxRetries: 10, retryDelay: 200 });

  await settings();
  await main.click('.tab:text-is("Tasten")');
  await row("Puffer ein- und ausschalten").locator(".key").click();
  await main.keyboard.press("Alt+F5");
  await until("Taste für den Puffer", 10, async () => (await state()).settings.pause_key === "Alt+F5");
  const off = pressAnd(overlayText, "Alt", "F5");
  await until("Puffer aus", 10, async () => (await state()).status.state === "paused");
  // Vorschaubilder für neue Clips dürfen noch fertig werden.
  const quiet = await until("kein ffmpeg mehr", 40, () => running("ffmpeg") === 0).catch(() => false);
  check("Ohne Puffer läuft kein ffmpeg", quiet, coders());
  await sleep(6000); // bis die Einblendung weg ist
  const on = pressAnd(overlayText, "Alt", "F5");
  await until("Puffer wieder an", 60, async () => (await state()).status.state === "recording");
  check("Taste schaltet den Puffer aus und an", off.startsWith("Puffer ist aus") && on.startsWith("Puffer ist an"), { off, on });

  await main.click('.tab:text-is("Speicher")');
  await main.fill("#clip-name", "{Uhrzeit} {Spiel}!");
  await main.press("#clip-name", "Enter");
  await until("Name gespeichert", 10, async () => (await state()).settings.clip_name === "{time} {game}!");
  await buffered(3);
  const named = path.basename(await created(".mp4", () => press("F8")));
  check("Eigener Name für neue Clips", /^\d\d-\d\d-\d\d .+!\.mp4$/.test(named), named);

  await main.click('.tab:text-is("Programm")');
  await main.click('.choices span:text-is("Hell")');
  await main.click('.swatch[title="Blau"]');
  const look = () => main.evaluate(() => `${document.documentElement.dataset.theme} ${getComputedStyle(document.body).backgroundColor} ${getComputedStyle(document.querySelector("#save")).backgroundColor}`);
  const blue = "light rgb(247, 245, 252) rgb(110, 168, 255)";
  await until("helles Design", 10, async () => (await look()) === blue).catch(() => {});
  check("Helles Design mit blauer Farbe", (await look()) === blue, await look());
  await main.screenshot({ path: "bericht/hell.png" });

  // ---------- Einstellungen ----------
  await settings();
  await main.click('.tab:text-is("Aufnahme")');
  await main.click("text=Messen und einstellen");
  const measured = await until("Messung", 90, async () => { const text = await main.textContent("#toast"); return text.startsWith("Eingestellt") && text; });
  await main.screenshot({ path: "bericht/einstellungen.png" });
  await until("Aufnahme nach der Messung", 60, async () => (await state()).status.state === "recording");
  check("Passende Werte gemessen", true, measured);
  // Mit Administratorrechten, wie auf dem Testrechner, landet der Eintrag unter HKLM.
  const run = () => ps("Get-ItemProperty HKCU:/Software/Microsoft/Windows/CurrentVersion/Run, HKLM:/Software/Microsoft/Windows/CurrentVersion/Run | ForEach-Object clipper");
  await main.click('.tab:text-is("Programm")');
  await row("Mit Windows starten").locator("input").click();
  await until("Autostart an", 10, () => run().includes("--tray"));
  await row("Mit Windows starten").locator("input").click();
  await until("Autostart aus", 10, () => run() === "");
  check("Autostart an und aus", true);
  await main.click("text=Was ist neu");
  const news = await until("Änderungsliste", 5, () => main.textContent("#changelog-list"));
  await main.screenshot({ path: "bericht/neu.png" });
  await main.click("#changelog-close");
  check("Was ist neu", news.startsWith(`Version ${version}`), news.slice(0, 80));
  await until("Änderungsliste geleert", 5, async () => !(await main.textContent("#changelog-list")));
  await main.click('.tab:text-is("Meldungen")');
  await row("Lautstärke des Tons").locator("input").fill("0.3");
  await until("Lautstärke gespeichert", 10, async () => Math.abs((await state()).settings.sound_volume - 0.3) < 0.01);
  check("Lautstärke des Tons einstellbar", true);
  await main.click('.tab:text-is("Tasten")');
  await row("Aufnahme starten und beenden").locator(".key").click();
  await main.keyboard.press("F8");
  const pressed = Date.now();
  const refused = await until("Meldung", 10, async () => (await main.textContent("#toast")).includes("doppelt")).catch(() => false);
  check("Doppelte Taste wird abgelehnt", refused, { nach_ms: Date.now() - pressed, meldung: await main.textContent("#toast"),
    taste: await row("Aufnahme starten und beenden").locator(".key").textContent(), eingestellt: (await state()).settings.record_key });
  await main.click('.tab:text-is("Programm")');
  const update = await main.evaluate(() => window.__TAURI__.core.invoke("check_update").catch((e) => `Fehler: ${e}`));
  check("Updatesuche antwortet", update === null || typeof update === "string" || update.version, update);

  kill("notepad");
  await main.click("text=Protokoll öffnen");
  const title = () => ps("(Get-Process notepad -ErrorAction Ignore).MainWindowTitle; exit 0");
  check("Das Protokoll geht im Editor auf", await until("Editor", 20, () => title().includes("clipper")).catch(() => false), title());
  kill("notepad");

  // ---------- Abstürze ----------
  kill("ffmpeg");
  await until("Neustart nach ffmpeg-Absturz", 60, async () => (await state()).status.state === "recording" && running("ffmpeg") > 0);
  check("Aufnahme erholt sich", true);
  await show();
  await main.click("#record");
  await until("Aufnahme an", 10, async () => (await state()).taping >= 4);
  const before = files().length;
  await browser.close();
  kill("clipper");
  await sleep(2500);
  check("Kein ffmpeg bleibt übrig", running("ffmpeg") === 0);
  launch("--tray");
  await until("gerettete Aufnahme", 40, () => files().length === before + 1);
  check("Aufnahme nach Absturz gerettet", !probe(files()[0]).errors, probe(files()[0]));
  check("Startet unsichtbar und ohne Browser im Infobereich", !windows() && !browsers());
  const cpu = () => Number(ps("(Get-Process clipper).TotalProcessorTime.TotalMilliseconds"));
  const worked = cpu();
  await sleep(15000);
  console.log(`       clipper ohne ffmpeg im Hintergrund: ${((cpu() - worked) / 150).toFixed(2)} % eines Kerns`);
  await created(".mp4", () => press("F8"));
  check("Speichert auch ohne Fenster", true);
  memory("Arbeitsspeicher im Hintergrund");
  await start();
  await until("Fenster nach zweitem Start", 15, windows);
  check("Zweiter Start holt das Fenster", true);
  check("Design bleibt nach dem Neustart", (await look()) === blue, await look());
  await buffered(3);
  memory("Arbeitsspeicher mit offenem Fenster");
  // Viele Clips durchscrollen: Die Übersicht darf dafür keine Videos laden.
  const many = path.join(clips, "Viele");
  fs.mkdirSync(many);
  const sample = files()[0];
  for (let i = 0; i < 60; i++) {
    fs.copyFileSync(sample, path.join(many, `Nr ${i}.mp4`));
    fs.utimesSync(path.join(many, `Nr ${i}.mp4`), 1.7e9 + i, 1.7e9 + i);
  }
  await show();
  await main.fill("#search", "viele");
  await until("60 Kacheln", 10, async () => (await main.locator(".clip").count()) === 60);
  await main.evaluate(async () => {
    for (const card of document.querySelectorAll(".clip")) {
      card.scrollIntoView();
      for (let i = 0; i < 100 && !card.querySelector("img").naturalWidth; i++) await new Promise((done) => setTimeout(done, 50));
    }
  });
  const cards = await main.evaluate(() => ({ bilder: [...document.querySelectorAll(".clip img")].filter((i) => i.naturalWidth).length,
    laenge: document.querySelector(".clip .length").textContent, videos: document.querySelectorAll(".clip video").length }));
  memory("Arbeitsspeicher nach 60 Clips");
  await main.screenshot({ path: "bericht/viele.png" });
  check("Übersicht zeigt Bilder statt Videos", cards.bilder === 60 && cards.laenge !== "0:00" && !cards.videos, cards);
  await main.hover(".clip >> nth=-1");
  check("Vorschau spielt unter der Maus", await until("Vorschau", 10, () => main.evaluate(() => document.querySelector(".clip video")?.currentTime > 0.2)));
  await main.fill("#search", "");
  fs.rmSync(many, { recursive: true, maxRetries: 10, retryDelay: 200 });
  await browser.close();
  ps("[void](Get-Process clipper | Where-Object MainWindowTitle -eq 'clipper').CloseMainWindow()");
  await until("Browser beendet", 30, () => !browsers());
  check("Schließen beendet nur die Oberfläche", running("clipper") === 1 && running("ffmpeg") === 1);
  await start();
  await buffered(1);
  await show();
  await sleep(2500);
  await main.screenshot({ path: "bericht/bibliothek.png" });
  await browser.close();
  // Über den Titel gesucht: Was Windows für das Hauptfenster hält, wechselt mit der Einblendung.
  const titled = (action) => ps(`Add-Type -Namespace Win -Name M -MemberDefinition '[DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr w, int c);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr w, uint m, IntPtr a, IntPtr b);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);'; $w = [Win.M]::FindWindow([NullString]::Value, 'clipper'); ${action}`);
  const present = () => titled("$w -ne [IntPtr]::Zero") === "True";
  const showAs = (command) => titled(`[void][Win.M]::ShowWindowAsync($w, ${command})`);
  const minimize = async () => {
    showAs(6);
    await until("Browser nach Minimieren beendet", 30, () => !browsers());
  };
  await minimize();
  check("Minimiert bleibt clipper in der Taskleiste", present());
  memory("Arbeitsspeicher minimiert");
  showAs(9);
  await until("Oberfläche aus der Taskleiste zurück", 30, browsers);
  await connect();
  await show();
  check("Aus der Taskleiste geöffnet, genau ein Fenster", windows() === 1 && !(await main.evaluate(() => document.hidden)));
  await browser.close();
  await minimize();
  await created(".mp4", () => press("F8"));
  check("Minimiert ohne Browser, Clips gehen weiter", running("clipper") === 1 && running("ffmpeg") === 1);
  // Auch der Platzhalter lässt sich schließen, die Aufnahme läuft trotzdem weiter.
  check("Platzhalter ist noch da", present());
  titled("[void][Win.M]::PostMessage($w, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)");
  await until("Platzhalter zu", 15, () => !present());
  check("Aus der Taskleiste geschlossen läuft clipper weiter", running("clipper") === 1 && running("ffmpeg") === 1);
  memory("Arbeitsspeicher geschlossen");
  // Ohne Spiel führt ein Klick auf die Einblendung zum Bearbeiten, auch wenn das Fenster zu ist.
  await sleep(8000); // Die vorige Einblendung würde beim Erscheinen der neuen verschwinden.
  const clicked = pressAnd(`foreach ($i in 1..300) { $w = [Win.K]::FindWindow('clipper-overlay', [NullString]::Value); if ($w -ne [IntPtr]::Zero) { break }; Start-Sleep -Milliseconds 30 };
    Start-Sleep -Milliseconds 500; $r = New-Object int[] 4; [void][Win.K]::GetWindowRect($w, $r); [void][Win.K]::SetCursorPos(($r[0] + $r[2]) / 2, ($r[1] + $r[3]) / 2);
    Start-Sleep -Milliseconds 100; [Win.K]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 60; [Win.K]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero);
    "Fenster $w bei $r"`, "F8");
  await until(`Fenster nach Klick, ${clicked}`, 20, windows);
  await connect();
  await main.waitForSelector("#editor:not([hidden])");
  check("Klick auf die Einblendung öffnet den Editor", true, await main.inputValue("#project-title"));
} catch (error) {
  check("Ablauf", false, error.stack);
  await main?.screenshot({ path: "bericht/abbruch.png" }).catch(() => {});
} finally {
  game?.kill();
  spawnSync("ffmpeg", ["-v", "error", "-y", "-f", "gdigrab", "-i", "desktop", "-frames:v", "1", "bericht/desktop.png"]);
  await browser?.close().catch(() => {});
  kill("clipper");
  if (fs.existsSync(log)) {
    fs.copyFileSync(log, "bericht/clipper.log");
    console.log(fs.readFileSync(log, "utf8"));
  }
}
console.log(failed ? `${failed} Prüfungen fehlgeschlagen` : "Alles bestanden");
process.exit(failed ? 1 : 0);
