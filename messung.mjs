// Vorher/nachher: gleicher Windows-Rechner, gleiches bewegtes Bild, clipper-Fenster offen.
import { spawn, spawnSync, execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
const env = process.env, sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const app = path.join(env.LOCALAPPDATA, "clipper", "clipper.exe"), clips = path.join(env.USERPROFILE, "Videos", "Clips");
const config = path.join(env.APPDATA, "dev.clipper.desktop");
const ps = (s) => execFileSync("powershell", ["-NoProfile", "-Command", s], { encoding: "utf8" }).trim();
const kill = (n) => spawnSync("taskkill", ["/F", "/IM", `${n}.exe`]);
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
const mp4 = () => fs.existsSync(clips) ? fs.readdirSync(clips, { recursive: true }).filter((f) => f.endsWith(".mp4")).map((f) => path.join(clips, f)) : [];
execFileSync(path.resolve("clipper_1.0.8_x64-setup.exe"), ["/S"]);
await sleep(3000);
fs.copyFileSync(app, "alt.exe");
fs.mkdirSync(config, { recursive: true });
const ffplay = ps("(Get-ChildItem C:/ProgramData/chocolatey/lib/ffmpeg -Recurse -Filter ffplay.exe | Select-Object -First 1).FullName");
for (const [name, exe, ...args] of [["vorher 1.0.8, Fenster offen", "alt.exe"], ["nachher 1.0.9, Fenster offen", "target/release/clipper.exe"], ["vorher 1.0.8, Fenster zu", "alt.exe", "--tray"],
  ["vorher 1.0.8, Fenster offen (2)", "alt.exe"], ["nachher 1.0.9, Fenster offen (2)", "target/release/clipper.exe"]]) {
  fs.copyFileSync(exe, app);
  fs.writeFileSync(path.join(config, "settings.json"), JSON.stringify({ fps: 60, quality: "high", auto_update: false, source: { kind: "monitor", index: 0 }, shortcuts: [{ keys: "F8", seconds: 20 }] }));
  const c = spawn(app, args, { detached: true, stdio: "ignore" });
  await sleep(6000);
  const p = spawn(ffplay, ["-loglevel", "quiet", "-noborder", "-left", "0", "-top", "0", "-an", "-f", "lavfi", "testsrc2=s=1024x768:r=60"], { stdio: "ignore", env: { ...env, SDL_RENDER_DRIVER: "software", SDL_AUDIODRIVER: "dummy" } });
  await sleep(30000);
  const before = new Set(mp4());
  ps(`Add-Type -Namespace Win -Name K -MemberDefinition '[DllImport("user32.dll")] public static extern void keybd_event(byte v, byte s, uint f, System.UIntPtr e);'; [Win.K]::keybd_event(0x77,0,0,[UIntPtr]::Zero); Start-Sleep -Milliseconds 60; [Win.K]::keybd_event(0x77,0,2,[UIntPtr]::Zero)`);
  let file; for (let i = 0; i < 60 && !file; i++) { await sleep(300); file = mp4().find((f) => !before.has(f)); }
  p.kill(); kill("clipper"); kill("ffmpeg"); kill("ffplay"); await sleep(1500);
  console.log("MESSUNG", name, file ? JSON.stringify(stills(file)) : "kein Clip");
}
