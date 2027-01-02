import { $, attempt, clock, el, invoke, keyName, lengthName, listen, show, t, toast } from "./common.js";
import { changed } from "./editor.js";
import { editClip, refresh, setShortcut } from "./library.js";
import * as settings from "./settings.js";

let view = null;
let suggestion = null;
/** Den Hinweis zur langsamen Aufnahme hat jemand schon gelesen. */
let slowKnown = false;
let serviceKnown = false;

function statusText({ status, buffered, buffer_seconds, game, taping }) {
  const what = game ? `${game}: ` : "";
  switch (status.state) {
    case "recording": {
      if (taping != null) break;
      const seconds = Math.floor(buffered);
      return seconds >= buffer_seconds ? t`${what}Puffer läuft, ${lengthName(buffer_seconds)} bereit` : t`${what}Puffer läuft, ${seconds} von ${buffer_seconds} Sekunden bereit`;
    }
    case "paused": return t("Puffer ausgeschaltet");
    case "waiting":
      if (taping != null) break;
      // Das Bild kommt vom Bildschirm, und ein anderes Fenster liegt vor dem Spiel, oft clipper selbst.
      if (game) return t`${what}Pause, solange etwas davor liegt`;
      return t(view.settings.source.kind === "window" ? "Wartet auf das Fenster" : "Wartet auf ein Spiel");
    case "blocked": return t("Kein Bild vom Spiel");
    case "starting": return t("Puffer startet");
    default: return t("Puffer steht");
  }
  return t`${what}Aufnahme läuft seit ${clock(taping)}`;
}

/** Text und Knöpfe des Hinweises unter dem Streifen. */
function noticeFor({ status, active: s, taken, update, blocked, capture_service }) {
  if (status.state === "noFfmpeg") return [t("ffmpeg.exe fehlt. Installiere clipper neu, dann ist es wieder dabei.")];
  if (status.state === "failed") return [status.message];
  if (blocked) {
    const fix = el("button", { onclick: () => attempt("untick").then(refreshState) }, t("Haken entfernen"));
    return blocked.ticked.length ? [blocked.message, fix] : [blocked.message];
  }
  if (update) {
    return [t`Version ${update.version} ist da.`, el("button", { onclick: settings.installUpdate }, t("Jetzt installieren")),
      el("button", { className: "quiet", onclick: settings.showChangelog }, t("Was ist neu"))];
  }
  if (capture_service === "restart") return [t("Der Windows-Dienst für flüssige Aufnahmen ist wieder an. Starte jetzt noch den PC neu.")];
  if (capture_service === "off" && !serviceKnown) {
    return [t("Der Windows-Dienst für flüssige Aufnahmen ist abgeschaltet, oft durch ein Optimierungs-Tool. Clips können deshalb ruckeln."),
      el("button", { onclick: () => attempt("enable_capture_service").then(refreshState) }, t("Einschalten")),
      el("button", { className: "quiet", onclick: () => { serviceKnown = true; draw(); } }, t("Nicht jetzt"))];
  }
  if (taken.length) return [t`${taken.map(keyName).join(t(" und "))} ist schon von einem anderen Programm belegt. Wähle in den Einstellungen eine andere Taste.`];
  if (status.state === "recording" && s.encoder !== "auto" && s.encoder !== status.encoder) {
    return [t`${settings.encoderName(s.encoder)} läuft auf diesem PC nicht. clipper nimmt solange mit der CPU auf.`];
  }
  if (status.state === "recording" && status.encoder === "cpu" && status.width * status.height * s.fps > 1920 * 1080 * 60) {
    return [t("Die Aufnahme läuft über die CPU und kann so ruckeln. Nimm höchstens 1080p mit 60 Bildern.")];
  }
  if (suggestion && !view.settings.tuned) {
    const { resolution, fps, height, hz } = suggestion;
    const answer = (part) => () => { suggestion = null; settings.change({ ...part, tuned: true }); };
    return [t`Dein PC schafft ${resolution || height}p mit ${fps} Bildern pro Sekunde.` + settings.suits(hz),
      el("button", { onclick: answer({ resolution, fps }) }, t("Übernehmen")), el("button", { className: "quiet", onclick: answer({}) }, t("Nicht jetzt"))];
  }
  if (status.state === "recording" && status.encoder === "cpu" && s.encoder === "auto" && !localStorage.cpuKnown) {
    return [t("Die CPU nimmt auf, weil es mit deiner Grafikkarte nicht klappt. Das kostet FPS im Spiel. Oft hilft ein neuer Grafiktreiber."),
      el("button", { className: "quiet", onclick: () => { localStorage.cpuKnown = 1; draw(); } }, t("Verstanden"))];
  }
  if (!status.slow) slowKnown = false;
  else if (!slowKnown) {
    return [t("clipper nimmt gerade langsam auf, Clips können ruckeln. Sobald es geht, wechselt es von selbst zurück. Im Spiel hilft oft „Randlos“ (Borderless)."),
      el("button", { className: "quiet", onclick: () => { slowKnown = true; draw(); } }, t("Verstanden"))];
  }
  return null;
}

function draw() {
  const { status, buffered, buffer_seconds, active: s, taping, rate, game } = view;
  const recording = status.state === "recording";
  document.body.classList.toggle("recording", recording);
  document.body.classList.toggle("taping", taping != null);
  $("status").textContent = statusText(view);
  $("status").title = recording ? `${status.width} × ${status.height}, ${settings.encoderName(status.encoder)}` : "";
  // Auf dem langsamen Weg sind viele Bilder nur Kopien, die Zahl sähe zu gut aus.
  $("rate").textContent = status.slow ? t("langsame Aufnahme") : recording && rate ? t`${Math.min(rate, s.fps)} von ${s.fps} fps` : "";
  $("strip").setAttribute("aria-label", t`${Math.floor(buffered)} von ${buffer_seconds} Sekunden im Puffer`);
  $("fill").style.width = `${(100 * buffered) / buffer_seconds}%`;
  // Ist der Puffer länger als jede Taste, gibt es eine Marke für alles.
  const marks = [];
  for (const { keys, seconds, sound } of s.shortcuts.filter((x) => x.seconds <= buffer_seconds)) {
    const same = marks.find((m) => m.seconds === seconds);
    if (same) same.name += t` oder ${keyName(keys)}`;
    else marks.push({ name: keyName(keys), seconds, sound });
  }
  if (!marks.some((m) => m.seconds === buffer_seconds)) marks.push({ name: t("Alles"), seconds: buffer_seconds, sound: "all" });
  marks.sort((a, b) => a.seconds - b.seconds);
  let right = "0px";
  $("marks").replaceChildren(...marks.map(({ name, seconds, sound }) => {
    const mark = el("button", { className: "mark", disabled: !buffered, title: t`Die letzten ${lengthName(seconds)} speichern`,
      onclick: () => invoke("save_clip", { seconds, sound }) }, `${name}, ${seconds} s`);
    // Kurze Längen rücken bei langem Puffer auseinander, damit die Beschriftungen lesbar bleiben.
    right = `min(100%, max(${(100 * seconds) / buffer_seconds}%, ${right} + ${mark.textContent.length * 7 + 26}px))`;
    mark.style.right = right;
    return mark;
  }));
  $("pause").textContent = t(view.paused ? "Puffer einschalten" : "Puffer ausschalten");
  $("record").textContent = t(taping == null ? "Aufnahme starten" : "Aufnahme beenden");
  $("record").disabled = !recording && !(status.state === "waiting" && game) && taping == null;
  $("save").disabled = $("screenshot").disabled = !buffered;
  setShortcut(s.shortcuts[0]);

  const notice = noticeFor(view) ?? [""];
  if ($("notice").dataset.text !== notice[0]) {
    $("notice").dataset.text = notice[0];
    $("notice").hidden = !notice[0];
    $("notice").replaceChildren(...notice);
  }
}

async function refreshState() {
  view = await invoke("state");
  settings.update(view);
  const { theme, accent } = view.settings;
  if (localStorage.theme !== theme || localStorage.accent !== accent) applyTheme(theme, accent);
  draw();
  measureOnce();
}

/** Beim ersten Öffnen einmal messen, was der PC schafft. Neben einem Spiel würde das stören. */
let measured = false;
async function measureOnce() {
  if (measured || view.settings.tuned || view.game || view.taping != null || view.status.state !== "recording" || view.buffered < 5) return;
  measured = true;
  const found = await invoke("suggest", { again: false }).catch(() => null);
  if (!found) return;
  const { resolution, fps } = view.settings;
  if ((found.resolution || found.height) === (resolution || found.height) && found.fps === fps) return settings.change({ tuned: true });
  suggestion = found;
  draw();
}

$("save").onclick = () => {
  const { seconds, sound } = view.active.shortcuts[0];
  invoke("save_clip", { seconds, sound });
};
$("screenshot").onclick = () => invoke("screenshot");
$("record").onclick = async () => { await invoke("record"); setTimeout(refreshState, 300); };
$("pause").onclick = async () => { await attempt("set_paused", { paused: !view.paused }); setTimeout(refreshState, 200); };
$("open-settings").onclick = async () => { await settings.open(); refresh(); };

listen("saved", async ({ payload }) => {
  document.body.classList.remove("saved");
  void document.body.offsetWidth; // Animation neu starten
  document.body.classList.add("saved");
  if (document.body.dataset.view !== "editor") await refresh(payload.id);
});
listen("failed", ({ payload }) => toast(payload));
listen("shared", ({ payload }) => { toast(payload); if (document.body.dataset.view !== "editor") refresh(); });

/** Clip, auf dessen Einblendung geklickt wurde. */
async function openRequested() {
  const id = await invoke("take_open");
  if (!id) return;
  if ((document.body.dataset.view === "editor" && changed()) || $("job").open) return toast(t("Speichere zuerst die Kopie, die du gerade bearbeitest."));
  await refresh();
  editClip(id);
}
listen("open", openRequested);

addEventListener("blur", () => document.body.classList.add("away"));
addEventListener("focus", () => {
  document.body.classList.remove("away");
  if (document.body.dataset.view !== "editor") refresh();
});
addEventListener("contextmenu", (event) => { if (event.target.tagName !== "INPUT") event.preventDefault(); });

settings.init(refreshState);
show("library");
refreshState().then(() => refresh()).then(openRequested);
setInterval(() => { if (!document.hidden) refreshState(); }, 1000);
