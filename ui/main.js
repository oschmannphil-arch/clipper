import { $, attempt, clock, el, invoke, keyName, lengthName, listen, show, toast } from "./common.js";
import { refresh, setShortcut } from "./library.js";
import * as settings from "./settings.js";

let view = null;

function statusText({ status, buffered, buffer_seconds, game, taping }) {
  const what = game ? `${game}: ` : "";
  switch (status.state) {
    case "recording": {
      if (taping != null) return `${what}Aufnahme läuft seit ${clock(taping)}`;
      const seconds = Math.floor(buffered);
      return seconds >= buffer_seconds ? `${what}Puffer läuft, ${lengthName(buffer_seconds)} bereit` : `${what}Puffer läuft, ${seconds} von ${buffer_seconds} Sekunden bereit`;
    }
    case "paused": return "Puffer ausgeschaltet";
    case "waiting": return view.settings.source.kind === "window" ? "Wartet auf das Fenster" : "Wartet auf ein Spiel";
    case "starting": return "Puffer startet";
    default: return "Puffer steht";
  }
}

function noticeFor({ status, settings: s, taken, update }) {
  if (status.state === "noFfmpeg") return "ffmpeg.exe fehlt. Installiere clipper neu, dann ist es wieder dabei.";
  if (status.state === "failed") return status.message;
  if (taken.length) return `${taken.map(keyName).join(" und ")} ist schon von einem anderen Programm belegt. Wähle in den Einstellungen eine andere Taste.`;
  if (status.state === "recording" && s.encoder !== "auto" && s.encoder !== status.encoder) {
    return `${settings.encoderName(s.encoder)} läuft auf diesem PC nicht. clipper nimmt solange mit der CPU auf.`;
  }
  return update ? `Version ${update.version} ist da.` : null;
}

function draw() {
  const { status, buffered, buffer_seconds, settings: s, taping, update } = view;
  const recording = status.state === "recording";
  document.body.classList.toggle("recording", recording);
  document.body.classList.toggle("taping", taping != null);
  $("status").textContent = statusText(view);
  $("status").title = recording ? `${status.width} × ${status.height}, ${settings.encoderName(status.encoder)}` : "";
  $("strip").setAttribute("aria-label", `${Math.floor(buffered)} von ${buffer_seconds} Sekunden im Puffer`);
  $("fill").style.width = `${(100 * buffered) / buffer_seconds}%`;
  $("marks").replaceChildren(...s.shortcuts.map(({ keys, seconds }) => {
    const mark = el("button", { className: "mark", disabled: !buffered, title: `Die letzten ${lengthName(seconds)} speichern`,
      onclick: () => invoke("save_clip", { seconds }) }, `${keyName(keys)}, ${seconds} s`);
    mark.style.right = `${(100 * seconds) / buffer_seconds}%`;
    return mark;
  }));
  $("pause").textContent = view.paused ? "Puffer einschalten" : "Puffer ausschalten";
  $("record").textContent = taping == null ? "Aufnahme starten" : "Aufnahme beenden";
  $("record").disabled = !recording;
  $("save").disabled = $("screenshot").disabled = !buffered;
  setShortcut(s.shortcuts[0]);

  const text = noticeFor(view);
  if ($("notice").dataset.text !== (text ?? "")) {
    $("notice").dataset.text = text ?? "";
    $("notice").hidden = !text;
    $("notice").replaceChildren(text ?? "", ...(update && text?.startsWith("Version") ? [el("button", { onclick: settings.installUpdate }, "Jetzt installieren")] : []));
  }
}

async function refreshState() {
  view = await invoke("state");
  settings.update(view);
  draw();
}

$("save").onclick = () => invoke("save_clip", { seconds: view.settings.shortcuts[0].seconds });
$("screenshot").onclick = () => invoke("screenshot");
$("record").onclick = async () => { await invoke("record"); setTimeout(refreshState, 300); };
$("pause").onclick = async () => { await attempt("set_paused", { paused: !view.paused }); setTimeout(refreshState, 200); };
$("open-settings").onclick = async () => { await settings.open(); refresh(); };

listen("saved", async ({ payload }) => {
  document.body.classList.remove("saved");
  void document.body.offsetWidth; // Animation neu starten
  document.body.classList.add("saved");
  if (document.body.dataset.view === "library") await refresh(payload.id);
});
listen("failed", ({ payload }) => toast(payload));

addEventListener("blur", () => document.body.classList.add("away"));
addEventListener("focus", () => {
  document.body.classList.remove("away");
  if (document.body.dataset.view === "library") refresh();
});
addEventListener("contextmenu", (event) => { if (event.target.tagName !== "INPUT") event.preventDefault(); });

settings.init(refreshState);
show("library");
refreshState().then(() => refresh());
setInterval(() => { if (!document.hidden) refreshState(); }, 1000);
