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
  return fs.readdirSync(clips, { recursive: true }).filter((f) => f.endsWith(kind) && !f.startsWith("."))
    .map((f) => path.join(clips, f)).sort((a, b) => fs.statSync(b).mtimeMs - fs.statSync(a).mtimeMs);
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

const config = path.join(env.APPDATA, "dev.clipper.desktop", "settings.json");
fs.mkdirSync(path.dirname(config), { recursive: true });
fs.writeFileSync(config, JSON.stringify({ tuned: true, language: "de", close_in_game: false }));
const say = (...x) => console.log(new Date().toISOString().slice(11, 23), ...x.map((v) => (typeof v === "string" ? v : JSON.stringify(v))));
let game, clock;
try {
  await start();
  await until("Aufnahme", 90, async () => (await state()).status.state === "recording");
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

  let file;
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
  await until("flüssigere Variante", 110, () => fs.readFileSync(log, "utf8").includes("Nimmt ab jetzt die flüssigste Variante")).catch(() => {});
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

} catch (error) { failed++; say("Abbruch", error.stack); } finally {
  await browser?.close().catch(() => {});
  kill("clipper");
  console.log(fs.readFileSync(log, "utf8"));
}
process.exit(failed ? 1 : 0);
