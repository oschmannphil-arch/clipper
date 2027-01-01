// Ruckelt ein Clip, wenn ein Spiel alle Kerne auslastet? Einmal mit und einmal ohne Vorrang fuer ffmpeg.
import fs from "node:fs";
import path from "node:path";
import { spawn, spawnSync } from "node:child_process";
const env = process.env;
const ps = (s) => spawnSync("pwsh", ["-NoProfile", "-Command", s], { encoding: "utf8" }).stdout.trim();
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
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

const clips = path.join(env.USERPROFILE, "Videos", "Clips");
const all = () => fs.existsSync(clips) ? fs.readdirSync(clips, { recursive: true }).filter((f) => f.endsWith(".mp4")) : [];
const folder = path.join(env.TEMP, "steamapps", "common", "Testspiel");
fs.mkdirSync(folder, { recursive: true });
fs.copyFileSync(ps("(Get-ChildItem C:/ProgramData/chocolatey/lib/ffmpeg -Recurse -Filter ffplay.exe | Select-Object -First 1).FullName"), path.join(folder, "testspiel.exe"));
const config = path.join(env.APPDATA, "dev.clipper.desktop"); fs.mkdirSync(config, { recursive: true });
fs.writeFileSync(path.join(config, "settings.json"), JSON.stringify({ tuned: true, sound: false, auto_update: false, overlay: false }));
if (env.SOURCE === "spiel") spawn(path.join(folder, "testspiel.exe"), ["-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=s=1280x720:r=60", "-window_title", "Testspiel", "-alwaysontop"], { stdio: "ignore" });
else spawn(path.join(env.ProgramData, "chocolatey/lib/ffmpeg/tools/ffmpeg/bin/ffplay.exe"), ["-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=s=1000x700:r=60", "-window_title", "Muster", "-alwaysontop"], { stdio: "ignore" });
await sleep(3000);
ps("Get-Process testspiel, ffplay -ErrorAction Ignore | ForEach-Object { $_.PriorityClass = 'High' }");
spawn(path.join(env.LOCALAPPDATA, "clipper", "clipper.exe"), ["--tray"], { stdio: "ignore" });
await sleep(12000);
console.log("AUFNAHME " + ps("(Get-CimInstance Win32_Process -Filter \"Name='ffmpeg.exe'\").CommandLine").slice(60, 330));
for (const priority of env.ROUND % 2 ? ["AboveNormal", "Normal"] : ["Normal", "AboveNormal"]) {
  ps(`Get-Process ffmpeg | ForEach-Object { $_.PriorityClass = '${priority}' }`);
  const load = spawn("pwsh", ["-NoProfile", "-File", "last.ps1", "4", "33"]);
  let out = ""; load.stdout.on("data", (d) => out += d);
  while (!out.includes("los")) await sleep(50);
  const before = all();
  await sleep(31500);
  ps(`Add-Type -Namespace Win -Name K -MemberDefinition '[DllImport("user32.dll")] public static extern void keybd_event(byte v, byte s, uint f, System.UIntPtr e);'; [Win.K]::keybd_event(0x77,0,0,[UIntPtr]::Zero); Start-Sleep -Milliseconds 60; [Win.K]::keybd_event(0x77,0,2,[UIntPtr]::Zero)`);
  await new Promise((r) => load.exitCode === null ? load.on("exit", r) : r());
  await sleep(3000);
  const clip = all().find((f) => !before.includes(f));
  console.log(`ERGEBNIS ${env.SOURCE} ${priority.padEnd(11)} | Spiel: ${out.split("los")[1].trim()} | Clip: ${clip ? JSON.stringify(stills(path.join(clips, clip))) : "fehlt"}`);
}
ps("Get-Process clipper, ffmpeg, ffplay, testspiel -ErrorAction Ignore | Stop-Process -Force");
process.exit(0);
