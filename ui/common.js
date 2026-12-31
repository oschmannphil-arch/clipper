export const { invoke, convertFileSrc } = window.__TAURI__.core;
export const { listen } = window.__TAURI__.event;
export const $ = (id) => document.getElementById(id);

/** Baut ein Element. Texte landen immer als Text, nie als HTML. */
export function el(tag, props = {}, ...children) {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children.filter((c) => c != null));
  return node;
}

const words = { Ctrl: "Strg", Shift: "Umschalt", Super: "Win", Space: "Leertaste", Mouse3: "Mittlere Maustaste",
  Mouse4: "Maustaste 4", Mouse5: "Maustaste 5", CapsLock: "Feststelltaste", ControlLeft: "Strg links",
  ControlRight: "Strg rechts", ShiftLeft: "Umschalt links", ShiftRight: "Umschalt rechts", AltLeft: "Alt links", AltRight: "Alt rechts" };
export const keyName = (keys) => keys.split("+").map((k) => words[k] ?? k.replace(/^(Key|Digit)/, "")).join(" + ");

export const clock = (s) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, "0")}`;
export const megabytes = (bytes) => {
  const mb = bytes / 1e6;
  if (mb >= 1000) return `${(mb / 1000).toLocaleString("de-DE", { maximumFractionDigits: 1 })} GB`;
  return `${mb < 10 ? mb.toLocaleString("de-DE", { maximumFractionDigits: 1 }) : Math.round(mb)} MB`;
};
export const lengthName = (s) =>
  s % 60 ? (s < 60 ? `${s} Sekunden` : `${clock(s)} Minuten`) : s === 60 ? "1 Minute" : `${s / 60} Minuten`;

let toastTimer;
export function toast(text) {
  $("toast").textContent = text;
  // Als Popover, sonst läge die Meldung hinter offenen Dialogen.
  $("toast").hidePopover();
  $("toast").showPopover();
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => $("toast").hidePopover(), 5000);
}

/** Führt einen Befehl aus und zeigt Fehler als Meldung. Liefert `undefined`, wenn er scheitert. */
export const attempt = (command, args) => invoke(command, args).then((value) => value ?? null).catch((message) => { toast(String(message)); });

/** Der WebView unter Linux kann asset-URLs nicht direkt abspielen, wohl aber einen Blob. */
// shortcut: lädt den ganzen Clip in den Speicher, betrifft nur Linux.
export async function playAsBlob(event) {
  const media = event.target;
  if (!media.src || media.src.startsWith("blob:")) return;
  const response = await fetch(media.src).catch(() => null);
  if (response?.ok) media.src = URL.createObjectURL(await response.blob());
}

/** Zeigt genau einen Hauptbereich. */
export function show(view) {
  for (const id of ["library", "settings", "editor"]) $(id).hidden = id !== view;
  document.body.dataset.view = view;
  keepOpen(view === "editor");
}

/** Sonst beendet clipper die Oberfläche, wenn das Fenster zugeht oder minimiert wird. */
const keepOpen = (editing) => invoke("set_editing", { editing });

/** Fortschrittsfenster für lange Aufgaben. */
export async function withJob(title, cancellable, task) {
  $("job-title").textContent = title;
  $("job-progress").removeAttribute("value");
  $("job-cancel").hidden = !cancellable;
  $("job").showModal();
  keepOpen(true);
  try {
    return await task();
  } catch (message) {
    if (message !== "Abgebrochen") toast(String(message));
  } finally {
    $("job").close();
    keepOpen(document.body.dataset.view === "editor");
  }
}
$("job").oncancel = (event) => event.preventDefault();
$("job-cancel").onclick = () => invoke("cancel_export");
listen("progress", ({ payload }) => { $("job-progress").value = payload; });
