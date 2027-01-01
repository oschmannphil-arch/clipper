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
  const stats = spawnSync("ffmpeg", ["-v", "error", "-i", file, "-vf", "signalstats,metadata=print:file=-", "-an", "-f", "null", "-"], { encoding: "utf8" }).stdout;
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

execFileSync(path.resolve("target/release/bundle/nsis", setup), ["/S"]);
await until("Installation", 60, () => fs.existsSync(app));
const state = () => main.evaluate(() => window.__TAURI__.core.invoke("state"));
const buffered = (seconds) => until(`${seconds} s im Puffer`, 90, async () => (await state()).buffered >= seconds);
const show = () => main.click("#filters >> text=Alle");
const settings = () => main.click("#open-settings");
const clipboard = () => ps("(Get-Clipboard -Format FileDropList).Name");
const pick = (label, value) => main.selectOption(`select[aria-label="${label}"]`, value);
const row = (text) => main.locator(".row", { hasText: text });


const config = path.join(env.APPDATA, "dev.clipper.desktop", "settings.json");
fs.mkdirSync(path.dirname(config), { recursive: true });
fs.writeFileSync(config, JSON.stringify({ tuned: true, language: "de", close_in_game: false }));
const say = (...x) => console.log(new Date().toISOString().slice(11, 23), ...x.map((v) => (typeof v === "string" ? v : JSON.stringify(v))));
const list = () => ps(`Add-Type -TypeDefinition 'using System; using System.Text; using System.Runtime.InteropServices; public class L { delegate bool P(IntPtr w, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(P p, IntPtr l); [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr w, out uint p);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr w); [DllImport("user32.dll")] static extern bool IsIconic(IntPtr w); [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr w, StringBuilder s, int n); [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr w, StringBuilder s, int n);
  public static string All(uint id) { var o = new StringBuilder(); EnumWindows((w, l) => { uint p; GetWindowThreadProcessId(w, out p); if (p == id && IsWindowVisible(w)) { var c = new StringBuilder(200); var t = new StringBuilder(200); GetClassName(w, c, 200); GetWindowText(w, t, 200); o.Append("[" + c + "|" + t + (IsIconic(w) ? "|minimiert" : "") + (w == GetForegroundWindow() ? "|vorn" : "") + "]"); } return true; }, IntPtr.Zero); return o.ToString(); } }'; $c = Get-Process clipper; [L]::All($c.Id) + ' Hauptfenster: ' + $c.MainWindowTitle`);
try {
  await start();
  await until("Aufnahme", 90, async () => (await state()).status.state === "recording");
  await buffered(3);
  say("offen", list());
  // Overwatch wie von Battle.net installiert, aber im Fenster.
  const folder = "C:/Program Files (x86)/Overwatch/_retail_";
  fs.mkdirSync(folder, { recursive: true });
  fs.copyFileSync(ps("(Get-ChildItem C:/ProgramData/chocolatey/lib/ffmpeg -Recurse -Filter ffplay.exe | Select-Object -First 1).FullName"), `${folder}/Overwatch.exe`);
  const game = spawn(`${folder}/Overwatch.exe`, ["-loglevel", "error", "-window_title", "Overwatch", "-f", "lavfi", "-i", "testsrc2=s=800x450:r=30"],
    { stdio: "ignore", env: { ...env, SDL_RENDER_DRIVER: "software", SDL_AUDIODRIVER: "dummy" } });
  await sleep(3000);
  ps("(New-Object -ComObject WScript.Shell).AppActivate('Overwatch')");
  await until("Overwatch erkannt", 20, async () => (await state()).game === "Overwatch");
  check("Overwatch im Fenster erkannt", true);
  game.kill();
  await until("Spiel zu", 20, async () => (await state()).game === null);
  await buffered(3);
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
} catch (error) { failed++; say("Abbruch", error.stack); } finally {
  await browser?.close().catch(() => {});
  kill("clipper");
  console.log(fs.readFileSync(log, "utf8"));
}
process.exit(failed ? 1 : 0);
