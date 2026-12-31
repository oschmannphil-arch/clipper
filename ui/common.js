export const { invoke, convertFileSrc } = window.__TAURI__.core;
export const { listen } = window.__TAURI__.event;
export const $ = (id) => document.getElementById(id);

/* Sprache. Deutsch steht im Code, Englisch wird nur bei Bedarf geladen. Beim Umstellen lädt die Seite neu. */

const { language } = (await invoke("state")).settings;
export const english = language === "en" ? (await import("./en.js")).default : null;
export const locale = english ? "en-GB" : "de-DE";

/** t("Text") oder t`Text mit ${Wert}`. Im Schlüssel steht für jeden Wert {}. */
export function t(text, ...values) {
  if (typeof text === "string") return english?.[text] ?? text;
  const key = text.join("{}");
  let next = 0;
  return (english?.[key] ?? key).replace(/\{(\d?)\}/g, (_, n) => values[n || next++]);
}

if (english) {
  document.documentElement.lang = "en";
  const texts = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  while (texts.nextNode()) {
    const node = texts.currentNode;
    const text = node.data.trim();
    if (text) node.data = node.data.replace(text, () => t(text));
  }
  for (const node of document.querySelectorAll("[aria-label], [placeholder], [title]")) {
    for (const name of ["aria-label", "placeholder", "title"]) if (node.hasAttribute(name)) node.setAttribute(name, t(node.getAttribute(name)));
  }
}

/** Baut ein Element. Texte landen immer als Text, nie als HTML. */
export function el(tag, props = {}, ...children) {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children.filter((c) => c != null));
  return node;
}

const words = { Ctrl: t("Strg"), Shift: t("Umschalt"), Super: "Win", Space: t("Leertaste"), Mouse3: t("Mittlere Maustaste"),
  Mouse4: t("Maustaste 4"), Mouse5: t("Maustaste 5"), CapsLock: t("Feststelltaste"), ControlLeft: t("Strg links"),
  ControlRight: t("Strg rechts"), ShiftLeft: t("Umschalt links"), ShiftRight: t("Umschalt rechts"), AltLeft: t("Alt links"), AltRight: t("Alt rechts") };
export const keyName = (keys) => keys.split("+").map((k) => words[k] ?? k.replace(/^(Key|Digit)/, "")).join(" + ");

export const clock = (s) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, "0")}`;
export const megabytes = (bytes) => {
  const mb = bytes / 1e6;
  if (mb >= 1000) return `${(mb / 1000).toLocaleString(locale, { maximumFractionDigits: 1 })} GB`;
  return `${mb < 10 ? mb.toLocaleString(locale, { maximumFractionDigits: 1 }) : Math.round(mb)} MB`;
};
export const lengthName = (s) =>
  s % 60 ? (s < 60 ? t`${s} Sekunden` : t`${clock(s)} Minuten`) : s === 60 ? t("1 Minute") : t`${s / 60} Minuten`;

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
  if (!navigator.userAgent.includes("Linux") || !media.src || media.src.startsWith("blob:")) return;
  const response = await fetch(media.src).catch(() => null);
  if (response?.ok) media.src = URL.createObjectURL(await response.blob());
}

/** Unter Windows spielt der WebView HEVC nur mit einer Erweiterung aus dem Microsoft Store ab. */
export const playsHevc = Boolean(document.createElement("video").canPlayType('video/mp4; codecs="hvc1.1.6.L123.B0"'));

/** Ruft `fallback` auf, wenn der WebView von einem Clip kein Bild zeigen kann. Bei HEVC liest er oft nur den Ton. */
export function watchPlayback(video, fallback) {
  video.addEventListener("loadedmetadata", () => { if (!video.videoWidth) fallback(); }, { once: true });
  video.addEventListener("error", navigator.userAgent.includes("Linux") ? playAsBlob : fallback, { once: true });
}

/** Zeigt statt des Videos ein Bild vom Anfang des Clips. */
export async function showStill(video, id) {
  video.removeAttribute("src");
  video.load();
  const still = await invoke("thumbnail", { id }).catch(() => null);
  if (still) video.poster = convertFileSrc(still);
}

/** Wandelt einen HEVC-Clip zum Ansehen in H.264 um. Liefert `undefined`, wenn das abgebrochen wird oder scheitert. */
export const preview = (id) => withJob(t("Clip wird zum Ansehen vorbereitet"), true, async () => convertFileSrc(await invoke("preview_clip", { id })));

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
