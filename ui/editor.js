import { $, attempt, clock, convertFileSrc, el, invoke, playAsBlob, playsHevc, preview, show, t, toast, withJob } from "./common.js";
import { nameOf, refresh, videosFor } from "./library.js";

const video = $("preview");
const music = $("preview-music");

let segments = []; // { clip, src, start, end, speed, seconds, tracks }
let current = 0;
let texts = [];
let song = null;
let volumes = [1, 1, 1];
let running = false;

const lengthOf = (s) => (s.end - s.start) / s.speed;
const total = () => segments.reduce((sum, s) => sum + lengthOf(s), 0);
const before = (index) => segments.slice(0, index).reduce((sum, s) => sum + lengthOf(s), 0);
/** Stelle im fertigen Video, an der die Vorschau gerade steht. */
const position = () => before(current) + Math.min(lengthOf(segments[current]), Math.max(0, (video.currentTime - segments[current].start) / segments[current].speed));

/** Liefert `undefined`, wenn das Vorbereiten eines HEVC-Clips abgebrochen wird. */
async function load(clip) {
  const info = await invoke("clip_info", { id: clip.id });
  const src = info.hevc && !playsHevc ? await preview(clip.id) : convertFileSrc(clip.path);
  return src && { clip, src, start: 0, end: info.seconds, speed: 1, seconds: info.seconds, tracks: info.audio_tracks, shape: `${info.width} / ${info.height}` };
}

/** Alles, was in eine Kopie einfließen würde. */
const work = () => JSON.stringify(project("", 0, segments.length));
let untouched = "";
export const changed = () => work() !== untouched;

export async function edit(clips, title) {
  stop();
  const loaded = [];
  try {
    for (const clip of clips) {
      const segment = await load(clip);
      if (!segment) return;
      loaded.push(segment);
    }
  } catch (message) {
    return toast(String(message));
  }
  segments = loaded;
  texts = [];
  song = null;
  volumes = [1, 1, 1];
  $("project-title").value = title;
  $("size").value = "";
  $("own-size-row").hidden = true;
  show("editor");
  select(0);
  drawTexts();
  drawMusic();
  for (const input of document.querySelectorAll("[data-track]")) input.value = 1;
  untouched = work();
}

function leave() {
  stop();
  video.removeAttribute("src");
  video.load();
  music.removeAttribute("src");
  show("library");
  refresh();
}

/* Abschnitte */

function select(index, at) {
  current = index;
  const segment = segments[index];
  const jump = () => { video.currentTime = at ?? segment.start; video.playbackRate = segment.speed; };
  if (video.dataset.clip === segment.clip.id && video.src) {
    jump();
  } else {
    video.dataset.clip = segment.clip.id;
    video.src = segment.src;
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
    const [moved] = segments.splice(from, 1);
    segments.splice(to, 0, moved);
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
    const segment = await load(clip);
    if (!segment) return draw();
    segments.push(segment);
    select(segments.length - 1);
  } }, el("option", { value: "" }, t("Clip anhängen")), ...videosFor().map((c) => el("option", { value: c.id }, nameOf(c))));
  const last = segments.length - 1;
  $("sequence").replaceChildren(
    el("div", { className: "blocks" }, ...blocks),
    el("div", { className: "pair" },
      el("button", { className: "quiet", disabled: current === 0, onclick: move(current, current - 1) }, t("Nach vorn")),
      el("button", { className: "quiet", disabled: current === last, onclick: move(current, current + 1) }, t("Nach hinten")),
      el("button", { className: "quiet danger", disabled: !last, onclick: () => { segments.splice(current, 1); select(Math.min(current, last - 1)); } }, t("Abschnitt entfernen")),
      add));
  $("preview-texts").style.setProperty("--shape", segments[0].shape);
  $("export-parts").hidden = !last;
  $("mix-section").hidden = !segments.every((s) => s.tracks >= 4);
  tick();
}

const SHORTEST = 0.1;
$("trim-start").oninput = (event) => {
  const s = segments[current];
  s.start = Math.min(Number(event.target.value), s.end - SHORTEST);
  video.currentTime = s.start;
  draw();
};
$("trim-end").oninput = (event) => {
  const s = segments[current];
  s.end = Math.max(Number(event.target.value), s.start + SHORTEST);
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
  segments[current].speed = Number(event.target.value);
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
  $("preview-texts").replaceChildren(...texts.filter((x) => x.text && now >= x.start && now <= x.end)
    .map((x) => el("p", { className: x.position }, x.text)));
}
video.onseeked = () => { if (segments.length) tick(); };
video.onerror = playAsBlob;
music.onerror = playAsBlob;
$("play").onclick = () => (running ? stop() : start());
$("screen").onclick = () => $("play").click();
$("trim").onpointerdown = (event) => {
  // Klick auf die Leiste springt dorthin, die Griffe behalten ihre eigene Bedienung.
  if (event.target.tagName === "INPUT") return;
  const box = $("trim").getBoundingClientRect();
  video.currentTime = ((event.clientX - box.left) / box.width) * segments[current].seconds;
};

/* Text, Musik, Ton */

function drawTexts() {
  $("texts").replaceChildren(...texts.map((x, i) => {
    const number = (key, label) => el("label", { className: "inline" }, label, el("input", {
      type: "number", min: 0, step: 0.1, value: x[key].toFixed(1), onchange: (e) => { x[key] = Math.max(0, Number(e.target.value)); tick(); },
    }));
    const place = el("select", { ariaLabel: t("Position"), onchange: (e) => { x.position = e.target.value; tick(); } },
      ...[["top", t("Oben")], ["middle", t("Mitte")], ["bottom", t("Unten")]].map(([value, label]) => el("option", { value, selected: x.position === value }, label)));
    return el("div", { className: "text" },
      el("input", { value: x.text, ariaLabel: t("Text"), placeholder: t("Dein Text"), oninput: (e) => { x.text = e.target.value; tick(); } }),
      el("div", { className: "pair" }, number("start", t("Von")), number("end", t("bis"))),
      el("div", { className: "pair" }, place, el("button", { className: "quiet danger", onclick: () => { texts.splice(i, 1); drawTexts(); tick(); } }, t("Entfernen"))));
  }));
}
$("add-text").onclick = () => {
  const from = Math.min(position(), Math.max(0, total() - 1));
  texts.push({ text: "", start: from, end: Math.min(from + 3, total()), position: "bottom" });
  drawTexts();
  $("texts").lastElementChild.querySelector("input").focus();
};

function drawMusic() {
  $("music-name").textContent = song ? song.path.split(/[\\/]/).pop() : t("Läuft unter dem ganzen Video.");
  $("drop-music").hidden = !song;
  $("music-volume-row").hidden = !song;
  if (song) {
    $("music-volume").value = song.volume;
    music.volume = song.volume;
  }
}
$("pick-music").onclick = async () => {
  const path = await attempt("pick_music");
  if (!path) return;
  song = { path, volume: 0.4 };
  music.src = convertFileSrc(path);
  drawMusic();
};
$("drop-music").onclick = () => { song = null; music.pause(); music.removeAttribute("src"); drawMusic(); };
$("music-volume").oninput = (event) => { song.volume = Number(event.target.value); music.volume = song.volume; };
for (const input of document.querySelectorAll("[data-track]")) {
  input.oninput = () => { volumes[Number(input.dataset.track)] = Number(input.value); };
}

/* Speichern */

$("size").onchange = () => { $("own-size-row").hidden = $("size").value !== "own"; };

/** Projekt für die Abschnitte `from` bis `to`. Texte rücken an den Anfang des Ausschnitts. */
function project(title, from, to) {
  const size = $("size").value === "own" ? Number($("own-size").value) : Number($("size").value) || null;
  const mixed = !$("mix-section").hidden && volumes.some((v) => v !== 1);
  const [shift, end] = [before(from), before(to)];
  return {
    title,
    segments: segments.slice(from, to).map(({ clip, start, end, speed }) => ({ clip: clip.id, start, end, speed })),
    texts: texts.filter((x) => x.text.trim() && Math.min(x.end, end) > Math.max(x.start, shift))
      .map((x) => ({ ...x, start: Math.max(x.start, shift) - shift, end: Math.min(x.end, end) - shift })),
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
