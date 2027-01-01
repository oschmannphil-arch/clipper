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
const trio = path.join(clips, "Ziehen");
fs.mkdirSync(trio, { recursive: true });
["A", "B", "C"].forEach((name, i) => {
  spawnSync("ffmpeg", ["-v", "error", "-f", "lavfi", "-i", "testsrc2=s=640x360:r=30", "-t", "3", "-pix_fmt", "yuv420p", path.join(trio, `${name}.mp4`)]);
  fs.utimesSync(path.join(trio, `${name}.mp4`), 1.7e9 + i, 1.7e9 + i);
});
const say = (...x) => console.log(new Date().toISOString().slice(11, 23), ...x.map((v) => (typeof v === "string" ? v : JSON.stringify(v))));
const brief = async () => { const s = await state(); return { paused: s.paused, status: s.status.state, taste: s.settings.pause_key, belegt: s.taken, ffmpeg: running("ffmpeg") }; };
try {
  await start();
  await until("Aufnahme", 90, async () => (await state()).status.state === "recording");
  await buffered(3);
  const toggle = async (label) => { say(label, "vorher", await brief()); const text = pressAnd(overlayText, "Alt", "F5"); await sleep(1500); say(label, "Einblendung:", text, await brief()); await sleep(5500); };
  await settings();
  await main.click('.tab:text-is("Tasten")');
  await row("Puffer ein- und ausschalten").locator(".key").click();
  await main.keyboard.press("Alt+F5");
  await until("Taste für den Puffer", 10, async () => (await state()).settings.pause_key === "Alt+F5");
  say("toast", await main.textContent("#toast"));
  await toggle("Taste 1");
  await toggle("Taste 2");

  await show();
  await main.fill("#search", "ziehen");
  await until("drei Kacheln", 10, async () => (await main.locator(".clip").count()) === 3);
  const card = (n) => main.locator(".clip .open").nth(n);
  const place = (x, y, width, height, top) => pressAnd(`[void][Win.K]::SetWindowPos((Get-Process clipper | Where-Object MainWindowTitle -eq 'clipper').MainWindowHandle, [IntPtr](${top ? -1 : -2}), ${x}, ${y}, ${width}, ${height}, 0)`);

  place(0, 0, 820, 600, true);
  await main.evaluate(() => { window.seen = []; for (const type of ["pointerdown", "pointerup", "pointercancel", "dragstart", "dragend", "click"]) addEventListener(type, (e) => seen.push(`${type} ${e.target.className || e.target.id} ${e.clientX},${e.clientY}`), true); });
  const edge = await chromium.launch({ channel: "msedge", headless: false, args: ["--window-position=500,0", "--window-size=524,600", "--do-not-de-elevate"] });
  const chat = await edge.newPage({ viewport: null });
  await chat.setContent(`<body style="height:100vh;margin:0"><script>
    window.got = [];
    document.ondragover = (e) => e.preventDefault();
    document.ondrop = async (e) => { e.preventDefault(); for (const f of [...e.dataTransfer.files]) got.push(f.name + " " + (await f.arrayBuffer()).byteLength); };
  </script>`);
  const dragOut = async (label, n, scroll) => {
    if (scroll) await card(n).scrollIntoViewIfNeeded();
    const origin = await main.evaluate(async () => ({ ...(await window.__TAURI__.window.getCurrentWindow().innerPosition()), scale: devicePixelRatio, h: innerHeight }));
    const box = await card(n).boundingBox();
    const at = await main.evaluate(([x, y]) => { const e = document.elementFromPoint(x, y); return e && `${e.tagName} ${e.className || e.id}`; }, [box.x + 60, box.y + 50]);
    const [x, y] = [origin.x + (box.x + 60) * origin.scale, origin.y + (box.y + 50) * origin.scale].map(Math.round);
    const steps = Array.from({ length: 20 }, (_, i) => `@(${Math.round(x + ((920 - x) * (i + 1)) / 20)}, ${Math.round(y + ((350 - y) * (i + 1)) / 20)})`);
    await chat.evaluate(() => { window.got = []; });
    await main.evaluate(() => { window.seen = []; });
    pressAnd(`[void][Win.K]::SetCursorPos(${x}, ${y}); Start-Sleep -Milliseconds 300; [Win.K]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 200;
      foreach ($p in ${steps.join(", ")}) { [void][Win.K]::SetCursorPos($p[0], $p[1]); [Win.K]::mouse_event(1, 1, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 50 };
      Start-Sleep -Milliseconds 700; [Win.K]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)`);
    await sleep(2000);
    say(label, { box, innen: origin.h, unter_der_maus: at }, await chat.evaluate(() => window.got), await main.evaluate(() => window.seen));
  };
  await card(0).click({ modifiers: ["Control"] });
  await card(1).click({ modifiers: ["Shift"] });
  await dragOut("zwei Clips", 0, false);
  await dragOut("Clip A wie im Test", 2, false);
  await dragOut("Clip A nach Scrollen", 2, true);
  await main.click("#selection-clear");
  await dragOut("Clip C allein", 0, true);
  await dragOut("Clip B allein", 1, true);
  await edge.close();
  await toggle("Taste nach dem Ziehen 1");
  await toggle("Taste nach dem Ziehen 2");
} catch (error) { say("Abbruch", error.stack); } finally {
  await browser?.close().catch(() => {});
  kill("clipper");
  console.log(fs.readFileSync(log, "utf8").split("\n").filter((l) => /Ziehen|Taste|Fenster|unterbrochen|panic/.test(l)).join("\n"));
}
process.exit(0);
