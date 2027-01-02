import { $, attempt, clock, convertFileSrc, el, fileName, invoke, locale, playAsBlob, show, t, toast, withJob } from "./common.js";
import { nameOf, refresh, videosFor } from "./library.js";

const video = $("preview");
const music = $("preview-music");

let segments = []; // { clip, start, end, speed, focus, seconds, tracks, width, height }
let current = 0;
let texts = [];
let zooms = [];
let song = null;
let volumes = [1, 1, 1];
let running = false;
/** Stand vor dem Ziehen am Trimmgriff. So rutscht ein Zoom nicht weg, wenn der Griff nur kurz über ihn hinweggeht. */
let grip = null;

const lengthOf = (s) => (s.end - s.start) / s.speed;
const total = () => segments.reduce((sum, s) => sum + lengthOf(s), 0);
const before = (index) => segments.slice(0, index).reduce((sum, s) => sum + lengthOf(s), 0);
/** Stelle im fertigen Video, an der die Vorschau gerade steht. */
const position = () => before(current) + Math.min(lengthOf(segments[current]), Math.max(0, (video.currentTime - segments[current].start) / segments[current].speed));

async function load(clip) {
  const info = await invoke("clip_info", { id: clip.id }).catch((message) => { throw `${nameOf(clip)}: ${message}`; });
  return { clip, start: 0, end: info.seconds, speed: 1, focus: 0.5, seconds: info.seconds, tracks: info.audio_tracks, width: info.width, height: info.height };
}

/** Alles, was in eine Kopie einfließen würde. */
const work = () => JSON.stringify(project("", 0, segments.length));
let untouched = "";
export const changed = () => work() !== untouched;

/** Liefert `true`, wenn sich alle Clips öffnen ließen. */
export async function edit(clips, title, path) {
  stop();
  try {
    segments = await Promise.all(clips.map(load));
  } catch (message) {
    toast(String(message));
    return false;
  }
  texts = [];
  zooms = [];
  setSong(path);
  volumes = [1, 1, 1];
  $("project-title").value = title;
  $("size").value = $("format").value = "";
  $("own-size-row").hidden = true;
  show("editor");
  select(0);
  drawTexts();
  drawZooms();
  for (const input of document.querySelectorAll("[data-track]")) input.value = 1;
  untouched = work();
  return true;
}

function leave() {
  stop();
  video.removeAttribute("src");
  video.load();
  setSong(null);
  show("library");
  refresh();
}

/* Abschnitte */

function select(index, at) {
  current = index;
  grip = null;
  const segment = segments[index];
  const src = convertFileSrc(segment.clip.path);
  const jump = () => { video.currentTime = at ?? segment.start; video.playbackRate = segment.speed; };
  if (video.dataset.clip === segment.clip.id && video.src) {
    jump();
  } else {
    video.dataset.clip = segment.clip.id;
    video.src = src;
    video.addEventListener("loadedmetadata", () => { jump(); if (running) video.play(); }, { once: true });
  }
  draw();
}

function draw() {
  const segment = segments[current];
  for (const [id, value] of [["trim-start", segment.start], ["trim-end", segment.end]]) {
    $(id).max = segment.seconds;
    $(id).value = value;
  }
  $("trim-range").style.left = `${(100 * segment.start) / segment.seconds}%`;
  $("trim-range").style.right = `${100 - (100 * segment.end) / segment.seconds}%`;
  $("speed").value = String(segment.speed);

  const move = (from, to) => () => {
    reshape(() => segments.splice(to, 0, ...segments.splice(from, 1)));
    select(to);
  };
  const blocks = segments.map((s, i) => {
    const open = el("button", { className: "block", onclick: () => select(i) }, el("span", { className: "name" }, nameOf(s.clip)), el("span", {}, clock(lengthOf(s))));
    open.setAttribute("aria-current", i === current);
    open.style.flexGrow = Math.max(1, lengthOf(s));
    return open;
  });
  const add = el("select", { ariaLabel: t("Clip anhängen"), onchange: async (event) => {
    const clip = videosFor().find((c) => c.id === event.target.value);
    segments.push(await load(clip));
    select(segments.length - 1);
  } }, el("option", { value: "" }, t("Clip anhängen")), ...videosFor().map((c) => el("option", { value: c.id }, nameOf(c))));
  const last = segments.length - 1;
  $("sequence").replaceChildren(
    el("div", { className: "blocks" }, ...blocks),
    el("div", { className: "pair" },
      el("button", { className: "quiet", disabled: current === 0, onclick: move(current, current - 1) }, t("Nach vorn")),
      el("button", { className: "quiet", disabled: current === last, onclick: move(current, current + 1) }, t("Nach hinten")),
      el("button", { className: "quiet danger", disabled: !last, onclick: () => { reshape(() => segments.splice(current, 1)); select(Math.min(current, last - 1)); } }, t("Abschnitt entfernen")),
      add));
  const strip = $("sequence").firstElementChild;
  const open = strip.children[current];
  strip.scrollLeft = open.offsetLeft - strip.offsetLeft - (strip.clientWidth - open.offsetWidth) / 2;
  $("frame").style.setProperty("--shape", portrait() ? "9 / 16" : `${segments[0].width} / ${segments[0].height}`);
  $("frame").classList.toggle("portrait", portrait());
  $("format-hint").hidden = !portrait();
  $("flags").replaceChildren(...(segment.clip.marks ?? []).filter((at) => at >= segment.start && at <= segment.end).map((at) => {
    const flag = el("button", { className: "flag", title: t`Marker bei ${clock(at)}`, onclick: () => { video.currentTime = Math.max(segment.start, at - LEAD); } });
    flag.style.left = `clamp(7px, ${(100 * at) / segment.seconds}%, 100% - 7px)`;
    return flag;
  }));
  $("export-parts").hidden = !last;
  $("mix-section").hidden = !segments.every((s) => s.tracks >= 4);
  tick();
}

/** Zu welcher Stelle in welchem Abschnitt jeder Text und Zoom gehört. */
const anchors = () => [...texts, ...zooms].map((x) => {
  if (x.cut) return x.cut;
  const i = Math.max(0, segments.findLastIndex((_, i) => before(i) <= x.start));
  const s = segments[i];
  return { x, s, at: s.start + (x.start - before(i)) * s.speed, seconds: x.end - x.start };
});

/** Ändert die Abschnitte. Texte und Zooms bleiben dabei an ihrer Stelle im Clip. */
function reshape(change, placed = anchors()) {
  change();
  for (const place of placed) {
    const { x, s, at, seconds } = place;
    const i = segments.indexOf(s);
    const from = (at - s.start) / s.speed;
    // Die Stelle ist weggeschnitten. Ein Text bleibt am neuen Anfang stehen, ein Zoom wäre dort auf dem falschen Bild.
    x.cut = i < 0 || from >= lengthOf(s) || (x.factor && from + seconds <= 0) ? place : undefined;
    if (x.cut) continue;
    x.start = before(i) + Math.max(0, from);
    x.end = x.start + seconds;
  }
  drawTexts();
  drawZooms();
}

const ruler = document.createElement("canvas").getContext("2d");
/** Lange Texte werden kleiner, damit sie in die Breite passen. Normal ist die Schrift 1/13 der kürzeren Seite hoch. */
const fit = (text) => {
  const { width, height } = segments[0];
  ruler.font = "700 100px Bricolage";
  return Math.min(1, (0.92 * 13 * (portrait() ? 1 : Math.max(1, width / height))) / (ruler.measureText(text).width / 100));
};

const SHORTEST = 0.1;
/** Die Markertaste drückt man erst, wenn etwas passiert ist. */
const LEAD = 5;
for (const id of ["trim-start", "trim-end"]) $(id).onpointerdown = $(id).onfocus = () => { grip = null; };
$("trim-start").oninput = (event) => {
  const s = segments[current];
  reshape(() => { s.start = Math.min(Number(event.target.value), s.end - SHORTEST); }, grip ??= anchors());
  video.currentTime = s.start;
  draw();
};
$("trim-end").oninput = (event) => {
  const s = segments[current];
  reshape(() => { s.end = Math.max(Number(event.target.value), s.start + SHORTEST); }, grip ??= anchors());
  video.currentTime = s.end;
  draw();
};
$("split").onclick = () => {
  const s = segments[current];
  const at = video.currentTime;
  if (at < s.start + SHORTEST || at > s.end - SHORTEST) return toast(t("Stell die Vorschau an die Stelle, an der du teilen willst."));
  segments.splice(current, 1, { ...s, end: at }, { ...s, start: at });
  select(current + 1);
};
$("speed").onchange = (event) => {
  reshape(() => { segments[current].speed = Number(event.target.value); });
  video.playbackRate = segments[current].speed;
  draw();
};

/* Vorschau */

function start() {
  if (position() >= total() - 0.05) select(0);
  const s = segments[current];
  if (video.currentTime < s.start || video.currentTime >= s.end - 0.05) video.currentTime = s.start;
  running = true;
  video.play().catch(() => {});
  if (song) {
    if (music.duration) music.currentTime = position() % music.duration;
    music.play().catch(() => {});
  }
  $("play").textContent = t("Pause");
  requestAnimationFrame(follow);
}

function stop() {
  running = false;
  video.pause();
  music.pause();
  $("play").textContent = t("Abspielen");
}

function follow() {
  if (!running) return;
  if (video.dataset.clip === segments[current].clip.id && video.currentTime >= segments[current].end - 0.02) {
    if (current < segments.length - 1) {
      select(current + 1);
      video.play().catch(() => {});
    } else {
      stop();
    }
  }
  tick();
  requestAnimationFrame(follow);
}

function tick() {
  const s = segments[current];
  const now = position();
  $("clock").textContent = t`${clock(now)} von ${clock(total())}`;
  $("playhead").style.left = `${(100 * video.currentTime) / s.seconds}%`;
  drawPicture(now);
  $("preview-texts").replaceChildren(...texts.filter((x) => x.text && !x.cut && now >= x.start && now <= x.end)
    .map((x) => {
      const line = el("p", { className: x.position }, x.text);
      line.style.fontSize = `${7.7 * fit(x.text)}cqmin`;
      return line;
    }));
}
video.onseeked = () => { if (segments.length) tick(); };
video.onerror = playAsBlob;
music.onerror = playAsBlob;
$("play").onclick = () => (running ? stop() : start());

/* Ausschnitt: erst das Format, dann der Zoom. `graph` in src/edit.rs rechnet genauso. */

const GLIDE = 0.25;
const portrait = () => $("format").value === "portrait";
const zoomAt = (now) => zooms.find((z) => !z.cut && now >= z.start && now <= z.end);
const within = (value) => Math.min(1, Math.max(0, value));

function drawPicture(now) {
  const zoom = zoomAt(now);
  // Im Stand sofort ganz nah, sonst sähe man am Anfang des Zooms nicht, wohin er geht.
  const near = !zoom ? 0 : running ? within(Math.min(now - zoom.start, zoom.end - now) / GLIDE) : 1;
  video.style.objectPosition = `${100 * segments[current].focus}% 50%`;
  video.style.transform = near ? `scale(${1 + (zoom.factor - 1) * near})` : "";
  if (zoom) video.style.transformOrigin = `${100 * zoom.x}% ${100 * zoom.y}%`;
  $("frame").classList.toggle("movable", Boolean(zoom) || portrait());
}

/** Verschiebt das Bild unter dem Rahmen, angegeben in Rahmenbreiten und -höhen. */
function pan(dx, dy) {
  const zoom = zoomAt(position());
  const s = segments[current];
  if (zoom) {
    const x = zoom.x - dx / (zoom.factor - 1);
    zoom.x = within(x);
    zoom.y = within(zoom.y - dy / (zoom.factor - 1));
    // Am Rand des Zooms wandert der Ausschnitt des Hochformats weiter.
    dx = ((zoom.x - x) * (zoom.factor - 1)) / zoom.factor;
  }
  if (portrait()) {
    const spare = (s.width / s.height) * (16 / 9) - 1;
    if (spare > 0) s.focus = within(s.focus - dx / spare);
  }
  tick();
}

let held = null;
let dragged = false;
$("frame").onpointerdown = (event) => {
  held = [event.clientX, event.clientY];
  dragged = false;
  $("frame").setPointerCapture(event.pointerId);
};
$("frame").onpointermove = (event) => {
  if (!held || event.buttons !== 1 || !$("frame").classList.contains("movable")) return;
  const [dx, dy] = [event.clientX - held[0], event.clientY - held[1]];
  if (!dragged && Math.hypot(dx, dy) < 4) return;
  if (!dragged) stop(); // Sonst läuft das Video aus dem Zoom heraus, den man gerade verschiebt
  dragged = true;
  held = [event.clientX, event.clientY];
  pan(dx / $("frame").clientWidth, dy / $("frame").clientHeight);
};
$("frame").onpointerup = $("frame").onpointercancel = () => { held = null; };
$("frame").onclick = () => { if (!dragged) $("play").click(); };
$("frame").onkeydown = (event) => {
  const step = { ArrowLeft: [0.05, 0], ArrowRight: [-0.05, 0], ArrowUp: [0, 0.05], ArrowDown: [0, -0.05] }[event.key];
  if (!step) return;
  event.preventDefault();
  pan(...step);
};
$("format").onchange = draw;
$("trim").onpointerdown = (event) => {
  // Klick auf die Leiste springt dorthin, die Griffe behalten ihre eigene Bedienung.
  if (event.target.id !== "trim" && event.target.id !== "trim-range") return;
  const box = $("trim").getBoundingClientRect();
  video.currentTime = ((event.clientX - box.left) / box.width) * segments[current].seconds;
};

/* Text, Zoom, Musik, Ton */

/** Felder für Anfang und Ende eines Textes oder Zooms. */
function span(x) {
  const number = (key, label) => el("label", { className: "inline" }, label, el("input", {
    type: "number", min: 0, step: 0.1, value: x[key].toFixed(1), onchange: (e) => { x[key] = Math.max(0, Number(e.target.value)); tick(); },
  }));
  return el("div", { className: "pair" }, number("start", t("Von")), number("end", t("bis")));
}

/** Die nächsten `seconds` Sekunden ab der Vorschau, auch kurz vor dem Ende noch lang genug. */
function fromHere(seconds) {
  const start = Math.min(position(), Math.max(0, total() - 1));
  return { start, end: Math.min(start + seconds, total()) };
}

function drawTexts() {
  $("texts").replaceChildren(...texts.map((x, i) => {
    const place = el("select", { ariaLabel: t("Position"), onchange: (e) => { x.position = e.target.value; tick(); } },
      ...[["top", t("Oben")], ["middle", t("Mitte")], ["bottom", t("Unten")]].map(([value, label]) => el("option", { value, selected: x.position === value }, label)));
    return el("div", { className: "text", hidden: Boolean(x.cut) },
      el("input", { value: x.text, ariaLabel: t("Text"), placeholder: t("Dein Text"), oninput: (e) => { x.text = e.target.value; tick(); } }),
      span(x),
      el("div", { className: "pair" }, place, el("button", { className: "quiet danger", onclick: () => { texts.splice(i, 1); drawTexts(); tick(); } }, t("Entfernen"))));
  }));
}
$("add-text").onclick = () => {
  texts.push({ text: "", ...fromHere(3), position: "bottom" });
  drawTexts();
  $("texts").lastElementChild.querySelector("input").focus();
};

function drawZooms() {
  $("zoom-hint").hidden = !zooms.length;
  $("zooms").replaceChildren(...zooms.map((z, i) => {
    const factor = el("select", { ariaLabel: t("Stärke"), onchange: (e) => { z.factor = Number(e.target.value); tick(); } },
      ...[1.5, 2, 3, 4].map((n) => el("option", { value: n, selected: z.factor === n }, `${n.toLocaleString(locale)}×`)));
    return el("div", { className: "text", hidden: Boolean(z.cut) }, span(z),
      el("div", { className: "pair" }, factor, el("button", { className: "quiet danger", onclick: () => { zooms.splice(i, 1); drawZooms(); tick(); } }, t("Entfernen"))));
  }));
}
$("add-zoom").onclick = () => {
  stop();
  if (zoomAt(position())) return toast(t("Hier ist schon ein Zoom. Zieh das Bild oder geh an eine andere Stelle."));
  zooms.push({ ...fromHere(2), factor: 2, x: 0.5, y: 0.5 });
  drawZooms();
  tick();
};

function drawMusic() {
  $("music-name").textContent = song ? fileName(song.path) : t("Läuft unter dem ganzen Video.");
  $("drop-music").hidden = !song;
  $("music-volume-row").hidden = !song;
  if (song) {
    $("music-volume").value = song.volume;
    music.volume = song.volume;
  }
}
function setSong(path) {
  song = path ? { path, volume: 0.4 } : null;
  music.pause();
  if (path) music.src = convertFileSrc(path);
  else { music.removeAttribute("src"); music.load(); }
  drawMusic();
}
$("pick-music").onclick = async () => {
  const path = await attempt("pick_music");
  if (path) setSong(path);
};
$("drop-music").onclick = () => setSong(null);
$("music-volume").oninput = (event) => { song.volume = Number(event.target.value); music.volume = song.volume; };
for (const input of document.querySelectorAll("[data-track]")) {
  input.oninput = () => { volumes[Number(input.dataset.track)] = Number(input.value); };
}

/* Speichern */

$("size").onchange = () => { $("own-size-row").hidden = $("size").value !== "own"; };

/** Projekt für die Abschnitte `from` bis `to`. Texte und Zooms rücken an den Anfang des Ausschnitts. */
function project(title, from, to) {
  const size = $("size").value === "own" ? Number($("own-size").value) : Number($("size").value) || null;
  const mixed = !$("mix-section").hidden && volumes.some((v) => v !== 1);
  const [shift, end] = [before(from), before(to)];
  const inside = (list) => list.filter((x) => !x.cut && Math.min(x.end, end) > Math.max(x.start, shift))
    .map((x) => ({ ...x, start: x.start - shift, end: x.end - shift }));
  return {
    title,
    segments: segments.slice(from, to).map(({ clip, start, end, speed, focus }) => ({ clip: clip.id, start, end, speed, focus })),
    texts: inside(texts).filter((x) => x.text.trim()).map((x) => ({ ...x, scale: fit(x.text) })),
    zooms: inside(zooms),
    portrait: portrait(),
    music: song,
    volumes: mixed ? volumes : null,
    max_mb: size,
  };
}

async function save(projects) {
  stop();
  const ids = await withJob(t(projects.length > 1 ? "Kopien werden gespeichert" : "Kopie wird gespeichert"), true, async () => {
    const done = [];
    for (const p of projects) done.push(await invoke("export", { project: p }));
    return done;
  });
  if (!ids) return;
  leave();
  await refresh(ids.at(-1));
  // Wer eine Größe vorgibt, will den Clip verschicken.
  const copied = ids.length === 1 && projects[0].max_mb && (await attempt("copy_clip", { id: ids[0] })) !== undefined;
  if (copied) return toast(t("Als Kopie gespeichert und in die Zwischenablage gelegt."));
  toast(ids.length > 1 ? t`${ids.length} Kopien gespeichert.` : t("Als Kopie gespeichert."));
}
$("export").onclick = () => save([project($("project-title").value, 0, segments.length)]);
$("export-parts").onclick = () => save(segments.map((_, i) => project(t`${$("project-title").value} Teil ${i + 1}`, i, i + 1)));
$("editor-back").onclick = leave;
