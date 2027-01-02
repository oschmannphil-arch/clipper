import { $, attempt, el, english, invoke, keyName, lengthName, megabytes, show, t, toast } from "./common.js";

let view = null;
let tab = t("Aufnahme");
let choices = { monitors: [], windows: [], outputs: [], microphones: [], games: [], connectable: null };
let refreshState = async () => {};

export function init(refresh) { refreshState = refresh; }

/* Nacheinander und immer vom aktuellen Stand aus, sonst überschreibt die zweite schnelle Änderung die erste. */
let pending = Promise.resolve();
export function change(part) {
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

const dropdown = (label, options, value, onpick) =>
  el("select", { ariaLabel: label, onchange: (e) => onpick(e.target.value) },
    ...options.map(([key, text]) => el("option", { value: key, selected: key === value }, text)));

const select = (label, options, value, onpick, hint) => row(label, dropdown(label, options, value, onpick), hint);

const seconds = (label, value, onpick) => el("label", { className: "inline" }, el("input", {
  type: "number", min: 5, max: 600, value, ariaLabel: label, onchange: (e) => onpick(Math.round(Number(e.target.value)) || 30),
}), t("Sekunden"));

function toggle(label, value, onpick, hint, disabled = false) {
  return row(label, el("input", { type: "checkbox", className: "switch", checked: value, disabled, ariaLabel: label, onchange: (e) => onpick(e.target.checked) }), hint);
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
  const button = el("button", { className: "key" }, keys ? keyName(keys) : t("Keine"));
  const stop = () => { button.classList.remove("listening"); release("key"); };
  const reset = () => { button.textContent = keys ? keyName(keys) : t("Keine"); stop(); };
  const pick = (key) => { stop(); onpick(key); };
  button.onclick = () => { busy.add("key"); button.classList.add("listening"); button.textContent = t("Taste drücken"); };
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
      return toast(t("Nimm eine F-Taste oder kombiniere mit Strg oder Alt."));
    }
    const parts = [event.ctrlKey && "Ctrl", event.altKey && "Alt", event.shiftKey && "Shift", event.code];
    pick(parts.filter(Boolean).join("+"));
  };
  return button;
}

const optionalKey = (label, keys, onpick, options, hint) =>
  row(label, el("div", { className: "pair" }, keyButton(keys, onpick, options),
    keys ? el("button", { className: "quiet", onclick: () => onpick("") }, t("Entfernen")) : null), hint);

/* Seite */

function sourceRow(s) {
  const options = [["auto", t("Spiel, sonst Hauptbildschirm")], ["game", t("Nur wenn ein Spiel läuft")]];
  options.push(...choices.monitors.map((m, i) => [`monitor:${i}`, m.primary ? t`${m.name}, Hauptbildschirm` : m.name]));
  const seen = new Set();
  const windows = choices.windows.filter((w) => !seen.has(w.exe + w.title) && seen.add(w.exe + w.title));
  options.push(...windows.map((w, i) => [`window:${i}`, t`Fenster: ${w.title}`]));
  let value = s.kind;
  if (s.kind === "monitor") value = `monitor:${s.index}`;
  if (s.kind === "window") {
    const index = windows.findIndex((w) => w.exe === s.exe && w.title === s.title);
    value = index < 0 ? "missing" : `window:${index}`;
    if (index < 0) options.push(["missing", t`Fenster: ${s.title} (gerade zu)`]);
  }
  return select(t("Was aufnehmen"), options, value, (key) => {
    const [kind, index] = key.split(":");
    if (kind === "missing") return;
    if (kind === "monitor") return change({ source: { kind, index: Number(index) } });
    if (kind === "window") return change({ source: { kind, exe: windows[index].exe, title: windows[index].title } });
    change({ source: { kind } });
  });
}

function shortcutRows(s) {
  const update = (index, part) => change((now) => ({ shortcuts: now.shortcuts.map((x, i) => (i === index ? { ...x, ...part } : x)) }));
  const sounds = [["all", t("Ganzer Ton")], ["game", t("Nur Spiel")], ["voice", t("Spiel und Mikrofon")]];
  const rows = s.shortcuts.map((shortcut, i) => el("div", { className: "row" },
    seconds(t("Länge in Sekunden"), shortcut.seconds, (seconds) => update(i, { seconds })),
    el("div", { className: "pair" },
      s.audio.separate ? dropdown(t`Ton für ${keyName(shortcut.keys)}`, sounds, shortcut.sound ?? "all", (sound) => update(i, { sound })) : null,
      keyButton(shortcut.keys, (keys) => update(i, { keys })),
      s.shortcuts.length > 1 ? el("button", { className: "quiet", onclick: () => change((now) => ({ shortcuts: now.shortcuts.filter((_, j) => j !== i) })) }, t("Entfernen")) : null)));
  const free = ["F8", "F9", "F10", "F7", "F6"].find((k) => !s.shortcuts.some((x) => x.keys === k)) ?? "Alt+F10";
  rows.push(el("button", { className: "add", onclick: () => change((now) => ({ shortcuts: [...now.shortcuts, { keys: free, seconds: 30, sound: "all" }] })) }, t("Weitere Taste")));
  return rows;
}

/* Gespeichert sind die englischen Platzhalter, damit die Namen beim Umstellen der Sprache gleich bleiben. */
const parts = [["{game}", t("{Spiel}")], ["{date}", t("{Datum}")], ["{time}", t("{Uhrzeit}")]];
function nameRow(s) {
  const input = el("input", { id: "clip-name", ariaLabel: t("Namen neuer Clips"),
    value: parts.reduce((text, [key, name]) => text.replaceAll(key, name), s.clip_name),
    onchange: () => change({ clip_name: parts.reduce((text, [key, name]) => text.replaceAll(name, key), input.value) }) });
  const insert = (name) => {
    input.setRangeText(name, input.selectionStart, input.selectionEnd, "end");
    input.onchange();
  };
  return row(t("Namen neuer Clips"), el("div", { className: "stack" }, input,
    el("div", { className: "pair" }, ...parts.map(([, name]) => el("button", { onclick: () => insert(name) }, name.slice(1, -1))))),
    t`Der nächste hieße „${view.next_name}“. Auto-Clips heißen weiter nach dem, was passiert ist.`);
}

const colours = [["", "#ffc145", t("Gold")], ["#6ea8ff", "#6ea8ff", t("Blau")], ["#5ed39a", "#5ed39a", t("Grün")],
  ["#ff7d6b", "#ff7d6b", t("Rot")], ["#ff8ad1", "#ff8ad1", "Pink"], ["#b49bff", "#b49bff", t("Violett")]];
function colourRow({ accent }) {
  return row(t("Farbe"), el("div", { className: "pair" },
    ...colours.map(([value, colour, name]) => {
      const button = el("button", { className: "swatch", title: name, ariaLabel: name, onclick: () => change({ accent: value }) });
      button.style.background = colour;
      button.setAttribute("aria-pressed", value === accent);
      return button;
    }),
    el("label", { className: "inline" }, t("Eigene"), el("input", {
      type: "color", value: accent || "#ffc145", ariaLabel: t("Eigene Farbe"), onchange: (e) => change({ accent: e.target.value }) }))));
}

const estimate = (seconds) => megabytes((view.kbit * 1000 * seconds) / 8);

function bufferRow(s) {
  const longest = s.shortcuts.reduce((a, b) => (b.seconds > a.seconds ? b : a));
  const lengths = [...new Set([15, 30, 60, 120, 180, 300, 600, s.buffer || 60])].sort((a, b) => a - b);
  const length = s.buffer || longest.seconds;
  const short = longest.seconds > length ? t` ${keyName(longest.keys)} speichert damit höchstens ${lengthName(length)}.` : "";
  return select(t("Pufferlänge"), [[0, t`Wie die längste Taste (${lengthName(longest.seconds)})`], ...lengths.map((n) => [n, lengthName(n)])],
    s.buffer, (buffer) => change({ buffer: Number(buffer) }),
    t`So weit kannst du zurück speichern. Belegt bis zu ${estimate(length + 1)} Arbeitsspeicher.${short}`);
}

const resolutions = [[720, "720p"], [1080, "1080p"], [1440, "1440p"], [0, t("Nativ")]];
const qualities = [["low", t("Niedrig")], ["medium", t("Mittel")], ["high", t("Hoch")]];
/* Passend zum Monitor kann auch eine andere Rate eingestellt sein. */
const rates = (fps) => [...new Set([30, 60, 120, fps])].sort((a, b) => a - b);

/** Manche Bildschirme nennen Windows keine Hertz. */
export const suits = (hz) => hz < 48 ? "" : t` Das passt zu deinem Monitor mit ${hz} Hz.`;

let measuring = false;
async function measure() {
  measuring = true;
  draw();
  const found = await attempt("suggest", { again: true });
  measuring = false;
  if (!found) return draw();
  const { resolution, fps, height, hz } = found;
  await change({ resolution, fps, tuned: true });
  toast(t`Eingestellt: ${resolution || height}p mit ${fps} Bildern pro Sekunde.` + suits(hz));
}

function gameRows(s) {
  const set = (game, part) => change((now) => ({ profiles: { ...now.profiles, [game]: { ...now.profiles[game], ...part } } }));
  const remove = (game) => change((now) => ({ profiles: Object.fromEntries(Object.entries(now.profiles).filter(([name]) => name !== game)) }));
  const rows = Object.entries(s.profiles).map(([game, p]) => row(game, el("div", { className: "pair" },
    dropdown(t`Auflösung in ${game}`, resolutions, p.resolution, (value) => set(game, { resolution: Number(value) })),
    dropdown(t`Bilder pro Sekunde in ${game}`, rates(p.fps).map((n) => [n, `${n} fps`]), p.fps, (value) => set(game, { fps: Number(value) })),
    dropdown(t`Qualität in ${game}`, qualities, p.quality, (quality) => set(game, { quality })),
    seconds(t`Länge in ${game}`, p.seconds, (value) => set(game, { seconds: value })),
    el("button", { className: "quiet", onclick: () => remove(game) }, t("Entfernen")))));
  const known = [...new Set([view.game, ...choices.games])].filter((game) => game && !Object.hasOwn(s.profiles, game));
  const { resolution, fps, quality, shortcuts } = s;
  rows.push(select(t("Eigene Werte für"), [["", t("Spiel wählen")], ...known.map((game) => [game, game])], "",
    (game) => set(game, { resolution, fps, quality, seconds: shortcuts[0].seconds }),
    known.length || rows.length
      ? t`Gelten, solange das Spiel läuft. Die Länge ist die für ${keyName(shortcuts[0].keys)}.`
      : t("Hier stehen deine Spiele, sobald clipper eins erkannt hat.")));
  return rows;
}

/** Ausgeklappte Spiele, sie bleiben es auch, wenn alles neu gezeichnet wird. */
const unfolded = new Set();

/** Auslöser für Auto-Clips. Die Schlüssel kennen auch src/reports.rs, src/sight.rs und src/moments.rs. */
function autoRows(s) {
  const { on, days } = s.auto;
  const set = (key, yes) => change((now) => ({ auto: { ...now.auto, on: yes ? [...now.auto.on, key] : now.auto.on.filter((k) => k !== key) } }));
  const group = (title, hint, ...items) => {
    const active = items.filter(([key]) => on.includes(key)).length;
    // Die Schalter entstehen erst beim Ausklappen.
    const body = () => [el("p", { className: "hint" }, hint),
      el("div", { className: "switches" }, ...items.map(([key, label, off]) => toggle(label, on.includes(key), (yes) => set(key, yes), null, !!off && !on.includes(key))))];
    const summary = el("summary", {}, el("h2", {}, title), el("span", { className: active ? "some" : "" }, active ? t`${active} an` : t("Aus")));
    const open = unfolded.has(title);
    return el("details", { className: "group", open, ontoggle: ({ target }) => {
      if (target.open === unfolded.has(title)) return;
      unfolded[target.open ? "add" : "delete"](title);
      while (summary.nextSibling) summary.nextSibling.remove();
      if (target.open) target.append(...body());
    } }, summary, ...(open ? body() : []));
  };
  const restart = (key) => t(choices.connectable && !choices.connectable.includes(key)
    ? "Auf diesem PC nicht gefunden."
    : "Starte das Spiel einmal neu, nachdem du hier etwas eingeschaltet hast.");
  const mic = s.audio.mic_on ? "" : t(" Für deine eigene Reaktion muss unter „Ton“ das Mikrofon an sein.");
  const kills = (key, from, to) => [t("Kill"), t("Doppel-Kill"), t("Dreifach-Kill"), t("Vierfach-Kill"), t("Fünffach-Kill"), t("Sechsfach-Kill")]
    .slice(from - 1, to).map((label, i) => [`${key}.${from + i}`, label]);
  const buffer = view.buffer_seconds < 30 ? t` Dein Puffer hält nur ${lengthName(view.buffer_seconds)}, längere Momente passen nicht ganz hinein.` : "";
  return [
    el("p", { className: "lead" }, t("Passiert etwas davon, speichert clipper von allein: ab 10 Sekunden davor bis 5 Sekunden danach. Was zusammengehört, wird ein Clip.") + buffer),
    group(t("Jedes Spiel"), t("Klappt auch, wenn ein Spiel nichts meldet, etwa Fortnite oder Apex Legends. clipper hört erst kurz zu, was bei dir normal laut ist.") + mic,
      ["any.mic", t("Laute Reaktion"), !s.audio.mic_on], ["any.discord", t("Discord rastet aus")], ["any.game", t("Lauter Moment im Spiel")]),
    group("Counter-Strike 2", restart("cs."),
      ["cs.2", t("2 Kills in einer Runde")], ["cs.3", t("3 Kills in einer Runde")], ["cs.4", t("4 Kills in einer Runde")], ["cs.5", t("5 Kills in einer Runde")],
      ["cs.headshot", t("Kopfschuss")], ["cs.mvp", t("MVP der Runde")], ["cs.bomb", t("Bombe gelegt oder entschärft, egal von wem")]),
    group("Dota 2", choices.connectable && !choices.connectable.includes("dota.") ? t("Auf diesem PC nicht gefunden.")
      : t("Trag in Steam unter „Eigenschaften“ von Dota 2 die Startoption -gamestateintegration ein und starte das Spiel neu, sonst meldet es nichts."),
      ...kills("dota", 1, 3), ["dota.4", "Ultra-Kill"], ["dota.5", "Rampage"], ["dota.win", t("Sieg")]),
    group("KovaaK's", choices.connectable && !choices.connectable.includes("kovaak.") ? t("Auf diesem PC nicht gefunden.")
      : t("Ein Clip für jedes Szenario, von 2 Sekunden vor dem Start bis 3 Sekunden nach dem Ende. Solange KovaaK's läuft, hält der Puffer dafür mindestens 75 Sekunden. Für längere Szenarien stell ihn unter „Aufnahme“ höher, sonst fehlt der Anfang."),
      ["kovaak.run", t("Ganzes Szenario")]),
    group("League of Legends", t("Bei Drache und Baron reicht es, wenn du geholfen hast."),
      ...kills("lol", 1, 5), ["lol.first", t("First Blood")], ["lol.ace", t("Ace")], ["lol.epic", t("Drache oder Baron")]),
    group("Marvel Rivals", t("Klappt nur, wenn die Kills im Spiel auf Englisch angezeigt werden: clipper liest rechts im Bild DOUBLE!, TRIPLE! und so weiter."),
      ...kills("mr", 2, 6)),
    group("Overwatch", t("clipper erkennt die Namen, die nach einem Kill unter dem Fadenkreuz stehen. Hast du nur geholfen, zählt das wie im Spiel mit."),
      ...kills("ow", 1, 5)),
    group("Rocket League", restart("rl."),
      ["rl.goal", t("Tor")], ["rl.save", t("Parade")], ["rl.demo", t("Abriss")], ["rl.crossbar", t("Lattentreffer")], ["rl.end", t("Spielende")]),
    group("VALORANT", t("clipper erkennt deine Kills an der gelben Umrandung oben rechts. Alle Kills einer Runde ergeben einen Clip, solange höchstens 30 Sekunden dazwischen liegen."),
      ["val.1", t("Kill")], ["val.2", t("2 Kills in einer Runde")], ["val.3", t("3 Kills in einer Runde")], ["val.4", t("4 Kills in einer Runde")], ["val.5", t("5 Kills in einer Runde")]),
    select(t("Auto-Clips löschen"), [...new Set([0, 7, 30, days])].map((n) => [n, n ? t`nach ${n} Tagen` : t("Nie")]), days,
      (value) => change((now) => ({ auto: { ...now.auto, days: Number(value) } })),
      t("Sie landen im Papierkorb. Favoriten, umbenannte Clips und solche mit Tags bleiben.")),
  ];
}

const section = (title, ...rows) => ({ title, rows });

const encoderNames = [["auto", t("Automatisch")], ["nvenc", "NVIDIA (NVENC)"], ["amf", "AMD (AMF)"], ["qsv", "Intel (Quick Sync)"], ["cpu", "CPU"]];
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
    section(t("Aufnahme"),
      sourceRow(s.source),
      bufferRow(s),
      choice(t("Auflösung"), resolutions, s.resolution, (resolution) => change({ resolution })),
      choice(t("Bilder pro Sekunde"), rates(s.fps).map((n) => [n, String(n)]), s.fps, (fps) => change({ fps })),
      choice(t("Qualität"), qualities, s.quality, (quality) => change({ quality }),
        t`Ein Clip mit ${lengthName(s.shortcuts[0].seconds)} wird bis zu ${estimate(s.shortcuts[0].seconds)} groß.`),
      select(t("Encoder"), encoderNames.filter(([k]) => has(k) || k === s.encoder), s.encoder, (encoder) => change({ encoder }),
        t(view.encoders?.length === 0 ? "Keine passende Grafikkarte gefunden, es rechnet die CPU." : "Die Grafikkarte kostet im Spiel kaum Leistung.")),
      row(t("Passende Werte finden"), el("button", { disabled: measuring, onclick: measure }, t(measuring ? "Misst" : "Messen und einstellen")),
        t("Misst ein paar Sekunden, was dein PC schafft, und stellt Auflösung und Bilder pro Sekunde passend zum Monitor ein."))),
    section(t("Spiele"),
      ...gameRows(s),
      row(t("Eigene Spiele"), el("input", {
        value: s.games.join(", "), placeholder: t("spiel.exe"), ariaLabel: t("Eigene Spiele"),
        onchange: (e) => change({ games: e.target.value.split(",").map((g) => g.trim()).filter(Boolean) }),
      }), t("Trag die Programmdatei ein, falls clipper ein Spiel nicht erkennt."))),
    section(t("Auto-Clips"), ...autoRows(s)),
    section(t("Tasten"),
      ...shortcutRows(s),
      optionalKey(t("Aufnahme starten und beenden"), s.record_key, (record_key) => change({ record_key })),
      optionalKey(t("Stelle in der Aufnahme markieren"), s.mark_key, (mark_key) => change({ mark_key }), {},
        t("Den Marker siehst du später im Editor und springst mit einem Klick hin.")),
      optionalKey(t("Puffer ein- und ausschalten"), s.pause_key, (pause_key) => change({ pause_key }), {},
        t("Ist er aus, lässt sich nichts speichern. Nach einem Neustart läuft er wieder.")),
      optionalKey(t("Screenshot"), s.screenshot_key, (screenshot_key) => change({ screenshot_key })),
      optionalKey(t("Letzten Clip für Discord kopieren"), s.share_key, (share_key) => change({ share_key }), {},
        t("Verkleinert ihn auf unter 10 MB und legt ihn in die Zwischenablage.")),
      row(t("In der Bibliothek"), null,
        t("Pfeiltasten wechseln den Clip, F gibt einen Stern, Entf löscht beim zweiten Druck. Strg + Klick und Umschalt + Klick wählen mehrere aus, Strg + A alle. Im geöffneten Clip spult Umschalt + Pfeil 5 Sekunden."))),
    section(t("Ton"),
      toggle(t("Nur das Spiel aufnehmen"), a.game_only, (game_only) => changeAudio({ game_only }), t("Musik und Browser bleiben draußen, solange ein Spiel läuft. Discord hat eine eigene Spur.")),
      toggle(t("Getrennte Tonspuren"), a.separate, (separate) => changeAudio({ separate }), t("Spiel, Mikrofon und Discord lassen sich dann beim Bearbeiten einzeln regeln.")),
      select(t("Ausgabegerät"), [["", t("Standard")], ...choices.outputs.map((n) => [n, n])], a.output, (output) => changeAudio({ output }), t("Gilt, wenn kein Spiel läuft.")),
      volume(t("Lautstärke Spiel"), a.game_volume, (game_volume) => changeAudio({ game_volume })),
      volume(t("Lautstärke Discord"), a.discord_volume, (discord_volume) => changeAudio({ discord_volume })),
      toggle(t("Mikrofon aufnehmen"), a.mic_on, (mic_on) => changeAudio({ mic_on })),
      ...(a.mic_on ? [
        select(t("Mikrofon"), [["", t("Standard")], ...choices.microphones.map((n) => [n, n])], a.mic, (mic) => changeAudio({ mic })),
        volume(t("Lautstärke Mikrofon"), a.mic_volume, (mic_volume) => changeAudio({ mic_volume })),
        select(t("Rauschen und Tastatur unterdrücken"), [["off", t("Aus")], ["normal", t("Normal")], ["strong", t("Stark")]],
          !a.noise_suppression ? "off" : a.strong_suppression ? "strong" : "normal",
          (level) => changeAudio({ noise_suppression: level !== "off", strong_suppression: level === "strong" }),
          t("Das Mikrofon geht nur auf, wenn du sprichst. Sehr leises Sprechen kann dabei wegfallen. „Stark“ hält Tastatur und Maus auch beim Sprechen draußen und braucht etwa 45 MB RAM mehr.")),
        optionalKey("Push-to-Talk", a.push_to_talk, (push_to_talk) => changeAudio({ push_to_talk }), { single: true }, t("Ohne Taste ist das Mikrofon immer offen.")),
      ] : [])),
    section(t("Meldungen"),
      toggle(t("Ton beim Speichern"), s.sound, (sound) => change({ sound })),
      ...(s.sound ? [volume(t("Lautstärke des Tons"), s.sound_volume, (sound_volume) => change({ sound_volume }))] : []),
      toggle(t("Einblendung beim Speichern"), s.overlay, (overlay) => change({ overlay }), t("Außerhalb von Spielen kannst du darauf klicken und den Clip gleich bearbeiten. In exklusivem Vollbild ist sie nicht zu sehen."))),
    section(t("Speicher"),
      row(t("Clip-Ordner"), el("div", { className: "pair" },
        el("button", { className: "quiet", onclick: () => attempt("open_folder") }, t("Öffnen")),
        el("button", { onclick: async () => { const dir = await attempt("pick_folder"); if (dir) change({ dir }); } }, t("Ändern"))), s.dir),
      nameRow(s),
      row(t("Höchstens belegen"), el("label", { className: "inline" }, el("input", {
        type: "number", min: 0, max: 100000, value: s.limit_gb, ariaLabel: t("Speicherlimit in GB"),
        onchange: (e) => change({ limit_gb: Math.max(0, Math.round(Number(e.target.value)) || 0) }),
      }), "GB"), t(s.limit_gb
        ? "Ist das Limit erreicht, löscht clipper endgültig, erst Auto-Clips, dann die ältesten. Favoriten bleiben und zählen nicht mit."
        : "0 heißt kein Limit. Mit Limit löscht clipper endgültig, erst Auto-Clips, dann die ältesten. Favoriten bleiben."))),
    section(t("Programm"),
      select(t("Sprache"), [["en", "English"], ["de", "Deutsch"]], s.language, async (language) => {
        await change({ language });
        if (view.settings.language === language) location.reload();
      }),
      choice(t("Design"), [["dusk", t("Dämmerung")], ["light", t("Hell")], ["black", t("Schwarz")]], s.theme, (theme) => change({ theme })),
      colourRow(s),
      toggle(t("Mit Windows starten"), s.autostart, (autostart) => change({ autostart }), t("Startet unsichtbar im Infobereich.")),
      toggle(t("Fenster beim Spielstart schließen"), s.close_in_game, (close_in_game) => change({ close_in_game }),
        t("Spart beim Spielen Arbeitsspeicher. Tasten und Auto-Clips laufen weiter. Bearbeitest du gerade einen Clip, bleibt es offen.")),
      toggle(t("Automatisch nach Updates suchen"), s.auto_update, (auto_update) => change({ auto_update })),
      row(`Version ${view.version}`, el("div", { className: "pair" },
        el("button", { className: "quiet", onclick: () => attempt("open_log") }, t("Protokoll öffnen")),
        el("button", { className: "quiet", onclick: showChangelog }, t("Was ist neu")),
        view.update
          ? el("button", { className: "primary", onclick: installUpdate }, t`Version ${view.update.version} installieren`)
          : el("button", { onclick: async () => {
              const found = await attempt("check_update");
              if (found === null) toast(t("Du hast die neueste Version."));
              await refreshState();
              draw();
            } }, t("Nach Updates suchen"))))),
  ];
  const tabs = sections.map(({ title }) => {
    const button = el("button", { className: "tab", onclick: () => { tab = title; draw(); $("settings").scrollTop = 0; } }, title);
    button.setAttribute("aria-current", title === tab);
    return button;
  });
  const focused = document.activeElement?.classList.contains("tab");
  const active = $("settings").contains(document.activeElement) ? document.activeElement : null;
  const label = active?.getAttribute("aria-label");
  const gameOf = (details) => details?.querySelector("h2").textContent;
  const game = gameOf(active?.closest("details"));
  $("settings").replaceChildren(
    el("nav", { className: "tabs", ariaLabel: t("Bereiche der Einstellungen") }, ...tabs),
    el("div", { className: "rows" }, ...sections.find(({ title }) => title === tab).rows));
  if (focused) $("settings").querySelector('.tab[aria-current="true"]').focus();
  else if (label || game) {
    // „Kill“ heißt ein Schalter in mehreren Spielen.
    const place = game ? [...$("settings").querySelectorAll("details")].find((d) => gameOf(d) === game) : $("settings");
    place?.querySelector(label ? `[aria-label="${CSS.escape(label)}"]` : "summary")?.focus({ preventScroll: true });
  }
  $("settings").scrollTop = top;
}

/** Die Liste wird erst hier geladen und beim Schließen wieder verworfen. */
export async function showChangelog() {
  const { default: versions } = await import("./changelog.js");
  const { update } = view;
  const next = update?.notes.length ? [{ version: t`${update.version}, noch nicht installiert`, changes: update.notes, en: update.notes_en }] : [];
  $("changelog-list").replaceChildren(...[...next, ...versions].flatMap(({ version, changes, en }) =>
    [el("h3", {}, `Version ${version}`), el("ul", {}, ...(english && en?.length ? en : changes).map((text) => el("li", {}, text)))]));
  $("changelog").showModal();
}
$("changelog").onclose = () => $("changelog-list").replaceChildren();
$("changelog-close").onclick = () => $("changelog").close();

export async function installUpdate() {
  toast(t("Update wird geladen, clipper startet gleich neu."));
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
