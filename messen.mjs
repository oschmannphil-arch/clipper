// Misst das Fenster mit 60 Clips: node messen.mjs <version>
import { execFileSync, spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { chromium } from "playwright-core";
const env = process.env, app = path.join(env.LOCALAPPDATA, "clipper", "clipper.exe"), sleep = (ms) => new Promise((d) => setTimeout(d, ms));
const ps = (s) => execFileSync("powershell", ["-NoProfile", "-Command", s], { encoding: "utf8", env: { ...env, PSModulePath: undefined } }).trim();
const mem = () => Number(ps("[int]((Get-CimInstance Win32_Process -Filter \"Name='msedgewebview2.exe'\" | Where-Object CommandLine -Match 'dev.clipper.desktop' | ForEach-Object { (Get-Process -Id $_.ProcessId).PrivateMemorySize64 } | Measure-Object -Sum).Sum / 1MB)"));
const dir = path.join(env.USERPROFILE, "Videos", "Clips", "Viele");
if (!fs.existsSync(dir)) {
  fs.mkdirSync(dir, { recursive: true });
  const ff = path.join(path.dirname(app), "ffmpeg.exe");
  execFileSync(ff, "-v error -y -f lavfi -i testsrc2=s=2560x1440:r=60 -f lavfi -i sine=440 -t 8 -c:v libx264 -preset superfast -b:v 28M -c:a aac muster.mp4".split(" "));
  for (let i = 0; i < 60; i++) { fs.copyFileSync("muster.mp4", path.join(dir, `Nr ${i}.mp4`)); fs.utimesSync(path.join(dir, `Nr ${i}.mp4`), 1.7e9 + i, 1.7e9 + i); }
}
spawn(app, [], { detached: true, stdio: "ignore", env: { ...env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: "--remote-debugging-port=9222" } }).unref();
let b; for (let i = 0; i < 60 && !b; i++) { await sleep(1000); b = await chromium.connectOverCDP("http://127.0.0.1:9222").catch(() => null); }
let page; for (let i = 0; i < 60 && !page; i++) { page = b.contexts()[0].pages().find((p) => p.url().startsWith("http")); await sleep(500); }
await page.waitForFunction(() => document.querySelectorAll(".clip").length >= 60, null, { timeout: 30000 });
await sleep(4000);
console.log(process.argv[2], "geöffnet", mem(), "MB");
let top = 0;
for (let i = 0; i < 60; i += 4) {
  await page.evaluate((i) => document.querySelectorAll(".clip")[i].scrollIntoView(), i);
  await sleep(1200); top = Math.max(top, mem());
}
await sleep(3000);
const end = mem();
console.log(process.argv[2], "höchstens", Math.max(top, end), "MB, am Ende", end, "MB", JSON.stringify(await page.evaluate(() => ({ videos: [...document.querySelectorAll(".clip video")].filter((v) => v.src).length, bilder: [...document.querySelectorAll(".clip img")].filter((i) => i.naturalWidth).length }))));
process.exit(0);
