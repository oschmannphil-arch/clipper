const { invoke, convertFileSrc } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (id) => document.getElementById(id);

let settings = null;
let paused = false;
let notice = null; // Meldung nach einer Aktion, geht vor der Statusmeldung
let playing = null;
const cards = new Map();

const words = { Ctrl: "Strg", Shift: "Umschalt", Super: "Win" };
const keyName = (hotkey) =>
  hotkey.split("+").map((k) => words[k] ?? k.replace(/^(Key|Digit)/, "")).join(" + ");
const lengthName = (s) => (s < 60 ? `${s} Sekunden` : s === 60 ? "Minute" : `${s / 60} Minuten`);
const clock = (s) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, "0")}`;
const size = (bytes) => `${Math.max(1, Math.round(bytes / 1e6))} MB`;
const time = (ms) => new Date(ms).toLocaleTimeString("de-DE", { hour: "2-digit", minute: "2-digit" });

function day(ms) {
  const date = new Date(ms);
  const midnight = new Date().setHours(0, 0, 0, 0);
  const daysAgo = Math.round((midnight - new Date(ms).setHours(0, 0, 0, 0)) / 864e5);
  if (daysAgo === 0) return "Heute";
  if (daysAgo === 1) return "Gestern";
  return date.toLocaleDateString("de-DE", { weekday: "long", day: "numeric", month: "long", year: "numeric" });
}

/* Kopfzeile */

function statusText({ status, buffered }) {
  switch (status.state) {
    case "recording": {
      const full = Math.floor(buffered) >= settings.seconds;
      return full
        ? `Die ${settings.seconds === 60 ? "letzte" : "letzten"} ${lengthName(settings.seconds)} sind bereit`.replace("Minute sind", "Minute ist")
        : `Aufnahme läuft, ${Math.floor(buffered)} von ${settings.seconds} Sekunden bereit`;
    }
    case "paused": return "Aufnahme pausiert";
    case "starting": return "Aufnahme startet";
    default: return "Keine Aufnahme";
  }
}

function showNotice(view) {
  const box = $("notice");
  let text = notice;
  if (!text && view.status.state === "noFfmpeg") text = "ffmpeg";
  if (!text && view.status.state === "failed") text = view.status.message;
  if (!text && !view.hotkey_ok) {
    text = `${keyName(settings.hotkey)} ist schon von einem anderen Programm belegt. Wähle in den Einstellungen eine andere Taste.`;
  }
  if (box.dataset.text === (text ?? "")) return;
  box.dataset.text = text ?? "";
  box.hidden = !text;
  box.textContent = text;
  if (text === "ffmpeg") {
    const code = document.createElement("code");
    code.textContent = "winget install Gyan.FFmpeg";
    box.replaceChildren(
      "Zum Aufnehmen fehlt ffmpeg. Gib im Windows-Terminal ", code, " ein und starte clipper danach neu.",
    );
  }
}

async function refreshState() {
  const view = await invoke("state");
  settings = view.settings;
  paused = view.status.state === "paused";
  const recording = view.status.state === "recording";
  document.body.classList.toggle("recording", recording);
  $("status").textContent = statusText(view);
  $("strip").setAttribute("aria-label", `${Math.floor(view.buffered)} von ${settings.seconds} Sekunden im Puffer`);
  $("fill").style.width = `${(100 * view.buffered) / settings.seconds}%`;
  $("pause").textContent = paused ? "Fortsetzen" : "Pause";
  $("save").disabled = !recording || view.buffered === 0;
  $("save-key").textContent = keyName(settings.hotkey);
  $("empty-hint").textContent =
    `Drück ${keyName(settings.hotkey)}, sobald etwas Gutes passiert ist. Die ${settings.seconds === 60 ? "letzte" : "letzten"} ${lengthName(settings.seconds)} landen dann hier.`
      .replace("Minute landen", "Minute landet");
  showNotice(view);
}

let noticeTimer;
function say(text) {
  notice = text;
  clearTimeout(noticeTimer);
  noticeTimer = setTimeout(() => { notice = null; }, 6000);
  refreshState();
}

/* Clips */

// Der WebView unter Linux kann asset-URLs nicht direkt abspielen, wohl aber einen Blob.
// shortcut: lädt den ganzen Clip in den Speicher, betrifft nur Linux.
async function playAsBlob(event) {
  const video = event.target;
  if (!video.src || video.src.startsWith("blob:")) return;
  const response = await fetch(video.src);
  if (response.ok) video.src = URL.createObjectURL(await response.blob());
}

const lazy = new IntersectionObserver((entries) => {
  for (const { isIntersecting, target } of entries) {
    if (!isIntersecting) continue;
    lazy.unobserve(target);
    target.src = target.dataset.src;
  }
}, { rootMargin: "300px" });

function card(clip) {
  const el = document.createElement("article");
  el.className = "clip";
  el.innerHTML = `
    <button class="open">
      <span class="frame"><video muted loop playsinline preload="metadata" tabindex="-1"></video><span class="length" hidden></span></span>
      <span class="meta"><span class="time"></span><span class="size"></span></span>
    </button>`;
  el.querySelector(".time").textContent = time(clip.created);
  el.querySelector(".size").textContent = size(clip.bytes);
  const video = el.querySelector("video");
  const length = el.querySelector(".length");
  video.dataset.src = `${convertFileSrc(clip.path)}#t=0.1`;
  video.onloadedmetadata = () => {
    length.textContent = clock(video.duration);
    length.hidden = false;
  };
  video.onerror = playAsBlob;
  lazy.observe(video);
  el.onmouseenter = () => video.play().catch(() => {});
  el.onmouseleave = () => { video.pause(); video.currentTime = 0.1; };
  el.querySelector(".open").onclick = () => play(clip);
  return el;
}

async function refreshClips(fresh) {
  const clips = await invoke("list_clips");
  const names = new Set(clips.map((c) => c.path));
  for (const path of cards.keys()) if (!names.has(path)) cards.delete(path);

  const days = new Map();
  for (const clip of clips) {
    if (!cards.has(clip.path)) cards.set(clip.path, card(clip));
    const el = cards.get(clip.path);
    el.classList.toggle("fresh", clip.name === fresh);
    const name = day(clip.created);
    if (!days.has(name)) days.set(name, []);
    days.get(name).push(el);
  }
  $("days").replaceChildren(...[...days].map(([name, els]) => {
    const section = document.createElement("section");
    const title = document.createElement("h2");
    const grid = document.createElement("div");
    title.textContent = name;
    grid.className = "grid";
    grid.append(...els);
    section.append(title, grid);
    return section;
  }));
  $("empty").hidden = clips.length > 0;
}

function play(clip) {
  playing = clip;
  $("player-title").textContent = `${day(clip.created)}, ${time(clip.created)}`;
  $("player-delete").textContent = "Löschen";
  $("player-video").src = convertFileSrc(clip.path);
  $("player").showModal();
  $("player-video").play().catch(() => {});
}

$("player-video").onerror = playAsBlob;
$("player").onclose = () => {
  $("player-video").removeAttribute("src");
  $("player-video").load();
};
$("player-close").onclick = () => $("player").close();
$("player-show").onclick = () => invoke("show_clip", { name: playing.name }).catch(say);
$("player-delete").onclick = async (event) => {
  // Erst der zweite Klick löscht.
  if (event.target.textContent === "Löschen") {
    event.target.textContent = "In den Papierkorb?";
    return;
  }
  $("player").close();
  await invoke("delete_clip", { name: playing.name }).catch(say);
  refreshClips();
};

/* Einstellungen */

function fillSettings() {
  for (const group of document.querySelectorAll("[data-setting]")) {
    for (const input of group.querySelectorAll("input")) {
      input.checked = Number(input.value) === settings[group.dataset.setting];
    }
  }
  const mb = Math.round((settings.seconds * settings.mbit) / 8);
  $("memory").textContent = `Belegt bis zu ${mb} MB Arbeitsspeicher. Ein Clip wird höchstens etwa so groß.`;
  $("hotkey").textContent = keyName(settings.hotkey);
  $("dir").textContent = settings.dir;
}

async function change(part) {
  $("settings-error").textContent = "";
  try {
    await invoke("set_settings", { settings: { ...settings, ...part } });
  } catch (message) {
    $("settings-error").textContent = message;
  }
  await refreshState();
  fillSettings();
  if (part.dir) refreshClips();
}

for (const group of document.querySelectorAll("[data-setting]")) {
  group.onchange = (event) => change({ [group.dataset.setting]: Number(event.target.value) });
}

function stopListening() {
  $("hotkey").classList.remove("listening");
  fillSettings();
}
$("hotkey").onclick = () => {
  $("settings-error").textContent = "";
  $("hotkey").classList.add("listening");
  $("hotkey").textContent = "Taste drücken";
};
$("hotkey").onblur = stopListening;
$("hotkey").onkeydown = (event) => {
  if (!$("hotkey").classList.contains("listening")) return;
  event.preventDefault();
  event.stopPropagation();
  if (event.repeat || /^(Control|Shift|Alt|Meta|OS)/.test(event.code) || !event.code) return;
  if (event.code === "Escape") return stopListening();
  // Ein einzelner Buchstabe wäre sonst in jedem anderen Programm blockiert.
  if (!/^F\d+$/.test(event.code) && !event.ctrlKey && !event.altKey) {
    $("settings-error").textContent = "Nimm eine F-Taste oder kombiniere mit Strg oder Alt.";
    return;
  }
  const keys = [event.ctrlKey && "Ctrl", event.altKey && "Alt", event.shiftKey && "Shift", event.code];
  $("hotkey").classList.remove("listening");
  change({ hotkey: keys.filter(Boolean).join("+") });
};

$("pick-folder").onclick = async () => {
  const dir = await invoke("pick_folder");
  if (dir) change({ dir });
};
const settingsError = (message) => { $("settings-error").textContent = message; };
$("open-folder").onclick = () => invoke("open_folder").catch(settingsError);
$("open-log").onclick = () => invoke("open_log").catch(settingsError);
$("open-settings").onclick = () => { fillSettings(); $("settings-error").textContent = ""; $("settings").showModal(); };
$("settings-close").onclick = () => $("settings").close();

/* Ablauf */

$("save").onclick = () => invoke("save_clip");
$("pause").onclick = async () => { await invoke("set_paused", { paused: !paused }); setTimeout(refreshState, 200); };

listen("clip-saved", async ({ payload }) => {
  document.body.classList.remove("saved");
  void document.body.offsetWidth; // Animation neu starten
  document.body.classList.add("saved");
  await refreshClips(payload);
});
listen("clip-failed", ({ payload }) => say(`Clip nicht gespeichert. ${payload}`));

addEventListener("blur", () => document.body.classList.add("away"));
addEventListener("focus", () => { document.body.classList.remove("away"); refreshClips(); });
addEventListener("contextmenu", (event) => event.preventDefault());

refreshState().then(() => refreshClips());
setInterval(() => { if (!document.hidden) refreshState(); }, 1000);
