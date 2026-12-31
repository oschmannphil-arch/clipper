import { $, attempt, el, invoke, keyName, lengthName, megabytes, show, toast } from "./common.js";

let view = null;
let tab = "Aufnahme";
let choices = { monitors: [], windows: [], outputs: [], microphones: [] };
let refreshState = async () => {};

export function init(refresh) { refreshState = refresh; }

/* Nacheinander und immer vom aktuellen Stand aus, sonst überschreibt die zweite schnelle Änderung die erste. */
let pending = Promise.resolve();
function change(part) {
  pending = pending.then(async () => {
    try {
      const now = view.settings;
      await invoke("set_settings", { settings: { ...now, ...(typeof part === "function" ? part(now) : part) } });
    } catch (message) {
      toast(String(message));
    }
    await refreshState();
    draw();
  });
  return pending;
}
const changeAudio = (part) => change((now) => ({ audio: { ...now.audio, ...part } }));

/* Bausteine */

const row = (label, control, hint) =>
  el("div", { className: "row" }, el("div", {}, el("span", {}, label), hint ? el("p", { className: "hint" }, hint) : null), control);

function choice(label, options, value, onpick, hint) {
  const name = `c-${label}`;
  const group = el("div", { className: "choices", role: "radiogroup", ariaLabel: label }, ...options.map(([key, text, off]) =>
    el("label", {}, el("input", { type: "radio", name, checked: key === value, disabled: !!off, onchange: () => onpick(key) }), el("span", {}, text))));
  return row(label, group, hint);
}

function select(label, options, value, onpick, hint) {
  return row(label, el("select", { ariaLabel: label, onchange: (e) => onpick(e.target.value) },
    ...options.map(([key, text]) => el("option", { value: key, selected: key === value }, text))), hint);
}

function toggle(label, value, onpick, hint) {
  return row(label, el("input", { type: "checkbox", className: "switch", checked: value, ariaLabel: label, onchange: (e) => onpick(e.target.checked) }), hint);
}

function volume(label, value, onpick) {
  const text = el("output", {}, `${Math.round(value * 100)} %`);
  return row(label, el("div", { className: "pair" }, el("input", {
    type: "range", min: 0, max: 2, step: 0.05, value, ariaLabel: label,
    oninput: (e) => { text.textContent = `${Math.round(e.target.value * 100)} %`; },
    onchange: (e) => onpick(Number(e.target.value)),
  }), text));
}

/** Knopf, der auf die nächste Taste wartet. `single` erlaubt jede einzelne Taste und Maustasten. */
export function keyButton(keys, onpick, { single = false } = {}) {
  const button = el("button", { className: "key" }, keys ? keyName(keys) : "Keine");
  const stop = () => { button.classList.remove("listening"); release("key"); };
  const reset = () => { button.textContent = keys ? keyName(keys) : "Keine"; stop(); };
  const pick = (key) => { stop(); onpick(key); };
  button.onclick = () => { busy.add("key"); button.classList.add("listening"); button.textContent = "Taste drücken"; };
  button.onblur = reset;
  button.onmousedown = (event) => {
    if (!single || !button.classList.contains("listening") || event.button === 0 || event.button === 2) return;
    event.preventDefault();
    pick({ 1: "Mouse3", 3: "Mouse4", 4: "Mouse5" }[event.button]);
  };
  button.onkeydown = (event) => {
    if (!button.classList.contains("listening")) return;
    event.preventDefault();
    event.stopPropagation();
    if (event.repeat || !event.code) return;
    if (event.code === "Escape") return reset();
    if (single) return pick(event.code);
    if (/^(Control|Shift|Alt|Meta|OS)/.test(event.code)) return;
    // Ein einzelner Buchstabe wäre sonst in jedem anderen Programm blockiert.
    if (!/^F\d+$/.test(event.code) && !event.ctrlKey && !event.altKey) {
      return toast("Nimm eine F-Taste oder kombiniere mit Strg oder Alt.");
    }
    const parts = [event.ctrlKey && "Ctrl", event.altKey && "Alt", event.shiftKey && "Shift", event.code];
    pick(parts.filter(Boolean).join("+"));
  };
  return button;
}

const optionalKey = (label, keys, onpick, options, hint) =>
  row(label, el("div", { className: "pair" }, keyButton(keys, onpick, options),
    keys ? el("button", { className: "quiet", onclick: () => onpick("") }, "Entfernen") : null), hint);

/* Seite */

function sourceRow(s) {
  const options = [["auto", "Spiel, sonst Hauptbildschirm"], ["game", "Nur wenn ein Spiel läuft"]];
  options.push(...choices.monitors.map((m, i) => [`monitor:${i}`, m.primary ? `${m.name}, Hauptbildschirm` : m.name]));
  const seen = new Set();
  const windows = choices.windows.filter((w) => !seen.has(w.exe + w.title) && seen.add(w.exe + w.title));
  options.push(...windows.map((w, i) => [`window:${i}`, `Fenster: ${w.title}`]));
  let value = s.kind;
  if (s.kind === "monitor") value = `monitor:${s.index}`;
  if (s.kind === "window") {
    const index = windows.findIndex((w) => w.exe === s.exe && w.title === s.title);
    value = index < 0 ? "missing" : `window:${index}`;
    if (index < 0) options.push(["missing", `Fenster: ${s.title} (gerade zu)`]);
  }
  return select("Was aufnehmen", options, value, (key) => {
    const [kind, index] = key.split(":");
    if (kind === "missing") return;
    if (kind === "monitor") return change({ source: { kind, index: Number(index) } });
    if (kind === "window") return change({ source: { kind, exe: windows[index].exe, title: windows[index].title } });
    change({ source: { kind } });
  });
}

function shortcutRows(s) {
  const update = (index, part) => change((now) => ({ shortcuts: now.shortcuts.map((x, i) => (i === index ? { ...x, ...part } : x)) }));
  const sounds = [["all", "Ganzer Ton"], ["game", "Nur Spiel"], ["voice", "Spiel und Mikrofon"]];
  const rows = s.shortcuts.map((shortcut, i) => el("div", { className: "row" },
    el("label", { className: "inline" }, el("input", {
      type: "number", min: 5, max: 600, value: shortcut.seconds, ariaLabel: "Länge in Sekunden",
      onchange: (e) => update(i, { seconds: Math.round(Number(e.target.value)) || 30 }),
    }), "Sekunden"),
    el("div", { className: "pair" },
      s.audio.separate ? el("select", { ariaLabel: `Ton für ${keyName(shortcut.keys)}`, onchange: (e) => update(i, { sound: e.target.value }) },
        ...sounds.map(([key, text]) => el("option", { value: key, selected: key === (shortcut.sound ?? "all") }, text))) : null,
      keyButton(shortcut.keys, (keys) => update(i, { keys })),
      s.shortcuts.length > 1 ? el("button", { className: "quiet", onclick: () => change((now) => ({ shortcuts: now.shortcuts.filter((_, j) => j !== i) })) }, "Entfernen") : null)));
  const free = ["F8", "F9", "F10", "F7", "F6"].map((k) => k).find((k) => !s.shortcuts.some((x) => x.keys === k)) ?? "Alt+F10";
  rows.push(el("button", { className: "add", onclick: () => change((now) => ({ shortcuts: [...now.shortcuts, { keys: free, seconds: 30, sound: "all" }] })) }, "Weitere Taste"));
  return rows;
}

const estimate = (seconds) => megabytes((view.kbit * 1000 * seconds) / 8);

function bufferRow(s) {
  const longest = s.shortcuts.reduce((a, b) => (b.seconds > a.seconds ? b : a));
  const lengths = [...new Set([15, 30, 60, 120, 180, 300, 600, s.buffer || 60])].sort((a, b) => a - b);
  const short = longest.seconds > view.buffer_seconds
    ? ` ${keyName(longest.keys)} speichert damit höchstens ${lengthName(view.buffer_seconds)}.` : "";
  return select("Pufferlänge", [[0, `Wie die längste Taste (${lengthName(longest.seconds)})`], ...lengths.map((n) => [n, lengthName(n)])],
    s.buffer, (buffer) => change({ buffer: Number(buffer) }),
    `So weit kannst du zurück speichern. Belegt bis zu ${estimate(view.buffer_seconds + 1)} Arbeitsspeicher.${short}`);
}

const section = (title, ...rows) => ({ title, rows });

const encoderNames = [["auto", "Automatisch"], ["nvenc", "NVIDIA (NVENC)"], ["amf", "AMD (AMF)"], ["qsv", "Intel (Quick Sync)"], ["cpu", "CPU"]];
export const encoderName = (key) => encoderNames.find(([k]) => k === key)?.[1] ?? key;

/* Neu zeichnen ersetzt alle Felder. Solange jemand klickt, tippt oder eine Taste wählt, wartet es. */
const busy = new Set();
let late = false;
function release(what) {
  busy.delete(what);
  if (late && !busy.size) setTimeout(draw); // erst nach dem Klick
}
addEventListener("pointerdown", () => busy.add("pointer"), true);
addEventListener("pointerup", () => release("pointer"), true);
addEventListener("pointercancel", () => release("pointer"), true);
$("settings").addEventListener("input", (event) => busy.add(event.target), true);
$("settings").addEventListener("change", (event) => release(event.target), true);
$("settings").addEventListener("focusout", (event) => release(event.target), true);

function draw() {
  if (!view || $("settings").hidden) return;
  late = busy.size > 0;
  if (late) return;
  const s = view.settings;
  const a = s.audio;
  const has = (key) => key === "auto" || key === "cpu" || !view.encoders || view.encoders.includes(key);
  const top = $("settings").scrollTop;
  const sections = [
    section("Aufnahme",
      sourceRow(s.source),
      bufferRow(s),
      choice("Auflösung", [[720, "720p"], [1080, "1080p"], [1440, "1440p"], [0, "Nativ"]], s.resolution, (resolution) => change({ resolution })),
      choice("Bilder pro Sekunde", [[30, "30"], [60, "60"], [120, "120"]], s.fps, (fps) => change({ fps })),
      choice("Qualität", [["low", "Niedrig"], ["medium", "Mittel"], ["high", "Hoch"]], s.quality, (quality) => change({ quality }),
        `Ein Clip mit ${lengthName(s.shortcuts[0].seconds)} wird bis zu ${estimate(s.shortcuts[0].seconds)} groß.`),
      select("Encoder", encoderNames.filter(([k]) => has(k) || k === s.encoder), s.encoder, (encoder) => change({ encoder }),
        view.encoders?.length === 0 ? "Keine passende Grafikkarte gefunden, es rechnet die CPU." : "Die Grafikkarte kostet im Spiel kaum Leistung."),
      row("Eigene Spiele", el("input", {
        value: s.games.join(", "), placeholder: "spiel.exe", ariaLabel: "Eigene Spiele",
        onchange: (e) => change({ games: e.target.value.split(",").map((g) => g.trim()).filter(Boolean) }),
      }), "Trag die Programmdatei ein, falls clipper ein Spiel nicht erkennt.")),
    section("Tasten",
      ...shortcutRows(s),
      optionalKey("Aufnahme starten und beenden", s.record_key, (record_key) => change({ record_key })),
      optionalKey("Screenshot", s.screenshot_key, (screenshot_key) => change({ screenshot_key }))),
    section("Ton",
      toggle("Nur das Spiel aufnehmen", a.game_only, (game_only) => changeAudio({ game_only }), "Musik und Browser bleiben draußen, solange ein Spiel läuft. Discord hat eine eigene Spur."),
      toggle("Getrennte Tonspuren", a.separate, (separate) => changeAudio({ separate }), "Spiel, Mikrofon und Discord lassen sich dann beim Bearbeiten einzeln regeln."),
      select("Ausgabegerät", [["", "Standard"], ...choices.outputs.map((n) => [n, n])], a.output, (output) => changeAudio({ output }), "Gilt, wenn kein Spiel läuft."),
      volume("Lautstärke Spiel", a.game_volume, (game_volume) => changeAudio({ game_volume })),
      volume("Lautstärke Discord", a.discord_volume, (discord_volume) => changeAudio({ discord_volume })),
      toggle("Mikrofon aufnehmen", a.mic_on, (mic_on) => changeAudio({ mic_on })),
      ...(a.mic_on ? [
        select("Mikrofon", [["", "Standard"], ...choices.microphones.map((n) => [n, n])], a.mic, (mic) => changeAudio({ mic })),
        volume("Lautstärke Mikrofon", a.mic_volume, (mic_volume) => changeAudio({ mic_volume })),
        toggle("Rauschen und Tastatur unterdrücken", a.noise_suppression, (noise_suppression) => changeAudio({ noise_suppression }),
          "Das Mikrofon geht nur auf, wenn du sprichst. Sehr leises Sprechen kann dabei wegfallen."),
        optionalKey("Push-to-Talk", a.push_to_talk, (push_to_talk) => changeAudio({ push_to_talk }), { single: true }, "Ohne Taste ist das Mikrofon immer offen."),
      ] : [])),
    section("Meldungen",
      toggle("Ton beim Speichern", s.sound, (sound) => change({ sound })),
      toggle("Einblendung im Spiel", s.overlay, (overlay) => change({ overlay }), "In exklusivem Vollbild ist sie nicht zu sehen, in randlosem Fenster schon.")),
    section("Speicher",
      row("Clip-Ordner", el("div", { className: "pair" },
        el("button", { className: "quiet", onclick: () => attempt("open_folder") }, "Öffnen"),
        el("button", { onclick: async () => { const dir = await attempt("pick_folder"); if (dir) change({ dir }); } }, "Ändern")), s.dir),
      row("Höchstens belegen", el("label", { className: "inline" }, el("input", {
        type: "number", min: 0, max: 100000, value: s.limit_gb, ariaLabel: "Speicherlimit in GB",
        onchange: (e) => change({ limit_gb: Math.max(0, Math.round(Number(e.target.value)) || 0) }),
      }), "GB"), s.limit_gb
        ? "Ist das Limit erreicht, löscht clipper die ältesten Clips endgültig. Favoriten bleiben und zählen nicht mit."
        : "0 heißt kein Limit. Mit Limit löscht clipper die ältesten Clips endgültig, Favoriten bleiben.")),
    section("Programm",
      toggle("Mit Windows starten", s.autostart, (autostart) => change({ autostart }), "Startet unsichtbar im Infobereich."),
      toggle("Automatisch nach Updates suchen", s.auto_update, (auto_update) => change({ auto_update })),
      row(`Version ${view.version}`, el("div", { className: "pair" },
        el("button", { className: "quiet", onclick: () => attempt("open_log") }, "Protokoll öffnen"),
        el("button", { className: "quiet", onclick: showChangelog }, "Was ist neu"),
        view.update
          ? el("button", { className: "primary", onclick: installUpdate }, `Version ${view.update.version} installieren`)
          : el("button", { onclick: async () => {
              const found = await attempt("check_update");
              if (found === null) toast("Du hast die neueste Version.");
              await refreshState();
              draw();
            } }, "Nach Updates suchen")))),
  ];
  const tabs = sections.map(({ title }) => {
    const button = el("button", { className: "tab", onclick: () => { tab = title; draw(); $("settings").scrollTop = 0; } }, title);
    button.setAttribute("aria-current", title === tab);
    return button;
  });
  const focused = document.activeElement?.classList.contains("tab");
  $("settings").replaceChildren(
    el("nav", { className: "tabs", ariaLabel: "Bereiche der Einstellungen" }, ...tabs),
    el("div", { className: "rows" }, ...sections.find(({ title }) => title === tab).rows));
  if (focused) $("settings").querySelector('.tab[aria-current="true"]').focus();
  $("settings").scrollTop = top;
}

/** Die Liste wird erst hier geladen und beim Schließen wieder verworfen. */
export async function showChangelog() {
  const { default: versions } = await import("./changelog.js");
  const next = view.update?.notes.length ? [{ version: `${view.update.version}, noch nicht installiert`, changes: view.update.notes }] : [];
  $("changelog-list").replaceChildren(...[...next, ...versions].flatMap(({ version, changes }) =>
    [el("h3", {}, `Version ${version}`), el("ul", {}, ...changes.map((text) => el("li", {}, text)))]));
  $("changelog").showModal();
}
$("changelog").onclose = () => $("changelog-list").replaceChildren();
$("changelog-close").onclick = () => $("changelog").close();

export async function installUpdate() {
  toast("Update wird geladen, clipper startet gleich neu.");
  await attempt("install_update");
}

export function update(next) {
  view = next;
}

export async function open() {
  show("settings");
  draw();
  choices = await invoke("choices");
  draw();
}
