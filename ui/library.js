import { $, attempt, clock, convertFileSrc, el, fileName, invoke, keyName, lengthName, locale, megabytes, playAsBlob, show, t, toast, withJob } from "./common.js";
import { edit } from "./editor.js";

let clips = [];
let filter = { kind: "all" };
let tag = null;
let playing = null;
let shortcut = { keys: "F8", seconds: 30 };
const chosen = new Set();
/** Zuletzt einzeln ausgewählter Clip, von dort aus wählt Umschalt + Klick alle bis zum nächsten. */
let anchor = null;
/** Nur mit Entf zum Löschen vorgemerkt. Wer weitergeht, will ihn behalten. */
let doomed = null;
const cards = new Map();

const time = (ms) => new Date(ms).toLocaleTimeString(locale, { hour: "2-digit", minute: "2-digit" });

function day(ms) {
  const midnight = new Date().setHours(0, 0, 0, 0);
  const daysAgo = Math.round((midnight - new Date(ms).setHours(0, 0, 0, 0)) / 864e5);
  if (daysAgo === 0) return t("Heute");
  if (daysAgo === 1) return t("Gestern");
  return new Date(ms).toLocaleDateString(locale, { weekday: "long", day: "numeric", month: "long", year: "numeric" });
}

/** Automatisch vergebene Namen enden mit dem Datum, da reicht die Uhrzeit. */
const stamp = / \d{4}-\d\d-\d\d \d\d-\d\d-\d\d( \(\d+\))?$/;
const nameOf = (clip) => (stamp.test(clip.title) ? `${clip.title.replace(stamp, "")}, ${time(clip.created)}` : clip.title);

const kinds = [
  ["all", t("Alle"), () => true],
  ["favorite", t("Favoriten"), (c) => c.favorite],
  ["clip", t("Clips"), (c) => c.kind === "clip" && !c.auto],
  ["auto", t("Auto-Clips"), (c) => c.auto],
  ["recording", t("Aufnahmen"), (c) => c.kind === "recording"],
  ["edit", t("Bearbeitet"), (c) => c.kind === "edit"],
  ["screenshot", t("Screenshots"), (c) => c.kind === "screenshot"],
];

function matches(clip) {
  if (filter.game ? clip.game !== filter.game : !kinds.find(([k]) => k === filter.kind)[2](clip)) return false;
  if (tag && !clip.tags.includes(tag)) return false;
  const text = [clip.title, clip.game, ...clip.tags].join(" ").toLowerCase();
  return $("search").value.toLowerCase().split(/\s+/).every((word) => text.includes(word));
}

/* Leiste links */

function railItem(label, count, active, onclick) {
  const item = el("button", { className: "rail-item", onclick }, el("span", {}, label), el("span", { className: "count" }, String(count)));
  if (active) item.setAttribute("aria-current", "true");
  return item;
}

function drawRail() {
  const pick = (next) => () => { filter = next; show("library"); draw(); refresh(); };
  const inLibrary = document.body.dataset.view === "library";
  $("filters").replaceChildren(...kinds.map(([kind, label, test]) =>
    railItem(label, clips.filter(test).length, inLibrary && !filter.game && filter.kind === kind, pick({ kind }))));
  const games = new Map();
  for (const clip of clips) games.set(clip.game, (games.get(clip.game) ?? 0) + 1);
  const sorted = [...games].sort(([a], [b]) => a.localeCompare(b, locale));
  $("games").replaceChildren(...(sorted.length ? [el("h2", {}, t("Spiele"))] : []), ...sorted.map(([game, count]) =>
    railItem(game, count, inLibrary && filter.game === game, pick({ game }))));
}

/* Kacheln */

/* Die Kacheln zeigen kleine Bilddateien. Geladene Videos bräuchten bei vielen Clips schnell über 1 GB RAM, deshalb
   lädt eins erst unter der Maus. */
const waiting = new Set();
let drawing = false;
async function drawStills() {
  if (drawing) return;
  drawing = true;
  for (const image of waiting) {
    waiting.delete(image);
    await image.load();
  }
  drawing = false;
}
const lazy = new IntersectionObserver((entries) => {
  for (const { isIntersecting, target } of entries) waiting[isIntersecting && !target.src ? "add" : "delete"](target);
  drawStills();
}, { rootMargin: "300px" });

/** Löst auch die Datei, der WebView hielte sie sonst offen. */
function unload(video) {
  video.remove();
  video.removeAttribute("src");
  video.load();
}

function card(clip) {
  const length = el("span", { className: "length", hidden: true });
  const image = el("img", { alt: "" });
  const frame = el("span", { className: "frame" }, image, length);
  const node = el("article", { className: "clip" });
  image.load = async () => {
    const still = await invoke("still", { id: clip.id }).catch(() => null);
    if (!still) return;
    image.src = convertFileSrc(still.path);
    length.textContent = clock(still.seconds);
    length.hidden = !still.seconds;
  };
  if (clip.kind !== "screenshot") {
    const stop = () => frame.querySelectorAll("video").forEach(unload);
    node.onmouseenter = () => {
      stop();
      image.after(el("video", { muted: true, autoplay: true, loop: true, onerror: playAsBlob, src: convertFileSrc(clip.path) }));
    };
    node.onmouseleave = stop;
  }
  lazy.observe(image);
  node.draggable = true;
  let dragged = false;
  node.onpointerdown = () => { dragged = false; };
  node.ondragstart = (event) => {
    event.preventDefault(); // Der Browser zöge nur die Adresse, clipper zieht die Datei.
    dragged = true;
    attempt("drag_clips", { ids: chosen.has(node.clip.id) ? [...chosen] : [node.clip.id] });
  };
  const open = el("button", { className: "open", onclick: (event) => {
    if (dragged && event.detail) return; // auf demselben Clip wieder losgelassen, nicht Enter
    if (event.shiftKey) chooseUpTo(node.clip);
    else if (event.ctrlKey || chosen.size) toggle(node.clip);
    else play(node.clip);
  } },
    frame,
    el("span", { className: "name" }),
    el("span", { className: "meta" }));
  const check = el("input", { type: "checkbox", className: "check", ariaLabel: t("Auswählen"), onchange: () => toggle(node.clip) });
  const starButton = el("button", { className: "star", onclick: () => save(star, node.clip) });
  node.append(open, check, starButton);
  return node;
}

function fillCard(node, clip) {
  node.clip = clip;
  node.querySelector(".name").textContent = nameOf(clip);
  node.querySelector(".meta").textContent = [clip.auto && clip.game, megabytes(clip.bytes), clip.marks?.length && (clip.marks.length === 1 ? t("1 Marker") : t`${clip.marks.length} Marker`), ...clip.tags].filter(Boolean).join(", ");
  node.querySelector(".check").checked = chosen.has(clip.id);
  node.classList.toggle("chosen", chosen.has(clip.id));
  drawStar(node.querySelector(".star"), clip.favorite);
}

function drawStar(button, on) {
  button.textContent = on ? "★" : "☆";
  button.classList.toggle("on", on);
  button.setAttribute("aria-pressed", on);
  button.ariaLabel = t("Favorit");
}

function draw(fresh) {
  drawRail();
  const tags = [...new Set(clips.flatMap((c) => c.tags))].sort((a, b) => a.localeCompare(b, locale));
  if (!tags.includes(tag)) tag = null;
  $("tags").replaceChildren(...tags.map((name) => {
    const button = el("button", { className: "tag", onclick: () => { tag = tag === name ? null : name; draw(); } }, name);
    button.setAttribute("aria-pressed", tag === name);
    return button;
  }));

  const sort = $("sort").value;
  const visible = clips.filter(matches);
  if (sort === "size") visible.sort((a, b) => b.bytes - a.bytes);
  const groups = new Map();
  for (const clip of visible) {
    if (!cards.has(clip.id)) cards.set(clip.id, card(clip));
    const node = cards.get(clip.id);
    fillCard(node, clip);
    node.classList.toggle("fresh", clip.id === fresh);
    const group = sort === "date" ? day(clip.created) : sort === "game" ? clip.game : "";
    if (!groups.has(group)) groups.set(group, []);
    groups.get(group).push(node);
  }
  const ordered = [...groups];
  const focused = $("groups").contains(document.activeElement) ? document.activeElement : null;
  if (sort === "game") ordered.sort(([a], [b]) => a.localeCompare(b, locale));
  $("groups").replaceChildren(...ordered.map(([name, nodes]) =>
    el("section", {}, name ? el("h2", {}, name) : null, el("div", { className: "grid" }, ...nodes))));
  if (focused?.isConnected) focused.focus({ preventScroll: true });

  $("empty").hidden = visible.length > 0;
  const [title, hint] = clips.length
    ? [t("Nichts gefunden"), t("Ändere die Suche oder wähle links etwas anderes.")]
    : [t("Noch keine Clips"), t`Drück ${keyName(shortcut.keys)}, sobald etwas Gutes passiert ist. Die letzten ${lengthName(shortcut.seconds)} landen dann hier.`];
  $("empty").querySelector("h1").textContent = title;
  $("empty").querySelector("p").textContent = hint;

  $("selection").hidden = chosen.size === 0;
  $("selection-count").textContent = t`${chosen.size} ausgewählt`;
  $("selection-star").textContent = t(picked().every((c) => c.favorite) ? "Favorit entfernen" : "Favorit");
  $("known-tags").replaceChildren(...tags.map((value) => el("option", { value })));
  document.body.classList.toggle("selecting", chosen.size > 0);
}

export function setShortcut(next) {
  if (next.keys === shortcut.keys && next.seconds === shortcut.seconds) return;
  shortcut = next;
  if (!clips.length) draw();
}

export async function refresh(fresh) {
  clips = await invoke("list_clips");
  const ids = new Set(clips.map((c) => c.id));
  for (const id of cards.keys()) if (!ids.has(id)) cards.delete(id);
  for (const id of chosen) if (!ids.has(id)) chosen.delete(id);
  draw(fresh);
}

/* Auswahl */

const picked = () => clips.filter((c) => chosen.has(c.id));
/** Alle Clips in der Reihenfolge, in der sie gerade zu sehen sind. */
const shown = () => [...document.querySelectorAll(".clip")].map((node) => node.clip);

function toggle(clip) {
  if (!chosen.delete(clip.id)) chosen.add(clip.id);
  anchor = clip.id;
  doomed = null;
  draw();
}
function chooseUpTo(clip) {
  const ids = shown().map((c) => c.id);
  const end = ids.indexOf(clip.id);
  const start = ids.indexOf(anchor);
  for (const id of start < 0 ? [clip.id] : ids.slice(Math.min(start, end), Math.max(start, end) + 1)) chosen.add(id);
  if (start < 0) anchor = clip.id;
  draw();
}
const describeChosen = (part) => queue(async () => {
  const before = picked();
  await attempt("describe_clips", { changes: before.map((clip) => ({ id: clip.id, favorite: clip.favorite, tags: clip.tags, ...part(clip, before) })) });
  await refresh();
});
const starChosen = () => describeChosen((_, all) => ({ favorite: !all.every((c) => c.favorite) }));
$("selection-star").onclick = starChosen;
$("selection-tag").onkeydown = ({ key }) => {
  const names = tagsIn($("selection-tag").value);
  if (key !== "Enter" || !names.length) return;
  $("selection-tag").value = "";
  // Haben ihn schon alle, nimmt dieselbe Eingabe ihn wieder weg.
  const all = picked().every((c) => names.every((name) => c.tags.includes(name)));
  describeChosen(({ tags }) => ({ tags: all ? tags.filter((name) => !names.includes(name)) : [...tags, ...names] }));
  toast(all ? t`Tag entfernt: ${names.join(", ")}` : t`Tag vergeben: ${names.join(", ")}`);
};
$("selection-clear").onclick = () => { chosen.clear(); draw(); };
$("merge").onclick = () => {
  // Reihenfolge nach Aufnahmezeit, im Editor lässt sie sich ändern.
  const videos = picked().filter((c) => c.kind !== "screenshot").reverse();
  if (!videos.length) return toast(t("Wähle mindestens ein Video aus."));
  chosen.clear();
  draw();
  edit(videos, videos.length > 1 ? t("Zusammenschnitt") : t`${nameOf(videos[0])} bearbeitet`);
};
confirmTwice($("selection-delete"), async () => {
  await saving;
  await attempt("delete_clips", { ids: [...chosen] });
  refresh();
});

/* Highlight-Video */

const isToday = (clip) => new Date(clip.created).toDateString() === new Date().toDateString();
const highlights = [
  [t("Auto-Clips von heute"), (c) => c.auto && isToday(c)],
  [t("Auto-Clips der letzten 7 Tage"), (c) => c.auto && Date.now() - c.created < 7 * 864e5],
  [t("Alle Clips von heute"), (c) => c.kind === "clip" && isToday(c)],
  [t("Favoriten"), (c) => c.favorite],
];
// Alle Clips liegen beim Export zugleich im Speicher, in 1440p braucht jeder rund 50 MB.
const MOST = 30;
let tune = null;
let picks = [];

/** Die neuesten passenden Clips, älteste zuerst. */
const pickHighlights = (test) => videosFor().filter(test).sort((a, b) => b.created - a.created).slice(0, MOST).reverse();

function drawTune() {
  $("highlight-song").textContent = tune ? fileName(tune) : t("Ohne Musik");
}
$("highlight-open").onclick = async () => {
  await refresh();
  // Einmal beim Öffnen gewählt, sonst passt die Auswahl nach Mitternacht oder nach einem Löschen nicht mehr.
  picks = highlights.map(([, test]) => pickHighlights(test));
  const counts = picks.map((clips) => clips.length);
  const first = counts.findIndex((n) => n > 0);
  if (first < 0) return toast(t("Dafür fehlen noch Clips. Speichere heute welche oder gib deinen besten einen Stern."));
  $("highlight-clips").replaceChildren(...highlights.map(([label], i) =>
    el("option", { value: i, disabled: !counts[i], selected: i === first }, `${label} (${counts[i] === MOST ? t`die neuesten ${MOST}` : counts[i]})`)));
  tune = null;
  drawTune();
  $("highlight").showModal();
};
$("highlight-music").onclick = async () => { tune = await attempt("pick_music") ?? tune; drawTune(); };
$("highlight-cancel").onclick = () => $("highlight").close();
// Solange die Clips geladen werden, liefe das Video auch nach Escape weiter.
$("highlight").oncancel = (event) => { if ($("highlight-cancel").disabled) event.preventDefault(); };
const openHighlights = async () => {
  const buttons = $("highlight").querySelectorAll("button");
  const date = new Date().toLocaleDateString(locale, { day: "numeric", month: "long", year: "numeric" });
  for (const button of buttons) button.disabled = true;
  const opened = await edit(picks[$("highlight-clips").value], t`Highlights vom ${date}`, tune);
  for (const button of buttons) button.disabled = false;
  if (opened) $("highlight").close();
  return opened;
};
$("highlight-edit").onclick = openHighlights;
// Wer das Speichern abbricht, steht mit allen Clips im Editor und kann dort weitermachen.
$("highlight-start").onclick = async () => { if (await openHighlights()) $("export").click(); };

/** Löschen erst beim zweiten Klick. */
function confirmTwice(button, action) {
  const label = button.textContent;
  const reset = () => { button.textContent = label; };
  button.onblur = reset;
  button.onclick = () => {
    if (button.textContent === label) { button.textContent = t("In den Papierkorb?"); return; }
    reset();
    action();
  };
}

/* Wiedergabe */

export const videosFor = () => clips.filter((c) => c.kind !== "screenshot");
export { nameOf };

function play(clip) {
  playing = { ...clip };
  const src = convertFileSrc(clip.path);
  const video = clip.kind !== "screenshot";
  $("player-media").querySelectorAll("video").forEach(unload);
  $("player-media").replaceChildren(video
    ? el("video", { controls: true, autoplay: true, src, onerror: playAsBlob })
    : el("img", { src, alt: nameOf(clip) }));
  $("player-title").value = clip.title;
  $("player-tags").value = clip.tags.join(", ");
  drawStar($("player-star"), clip.favorite);
  for (const id of ["player-edit", "player-small"]) $(id).hidden = !video;
  if (!$("player").open) $("player").showModal();
  $("player-media").firstChild.focus(); // damit die Leertaste anhält
}

$("player").onclose = () => {
  $("player-media").querySelectorAll("video").forEach(unload);
  $("player-media").replaceChildren();
  cards.get(playing.id)?.querySelector(".open").focus();
  refresh();
};
$("player-close").onclick = () => $("player").close();

let saving = Promise.resolve();
/** Speichert Änderungen an Clips nacheinander. Sonst schreibt ein schneller Klick den Stand von vorher zurück. */
const queue = (run) => saving = saving.then(run, run);
function save(change, clip = playing) {
  const update = () => Object.assign(clip, clips.find((c) => c.id === clip.id));
  return queue(async () => {
    update();
    await change(clip);
    await refresh();
    update();
  });
}
const describe = ({ id, favorite, tags }, part) => attempt("describe_clips", { changes: [{ id, favorite, tags, ...part }] });
const star = (clip) => describe(clip, { favorite: !clip.favorite });
const tagsIn = (text) => text.split(",").map((name) => name.trim()).filter(Boolean);
$("player-star").onclick = async () => {
  await save(star);
  drawStar($("player-star"), playing.favorite);
};
$("player-title").onchange = async () => {
  const title = $("player-title").value;
  await save(async (clip) => { clip.id = await attempt("rename_clip", { id: clip.id, title }) ?? clip.id; });
  $("player-title").value = playing.title;
};
$("player-tags").onchange = () => {
  const tags = tagsIn($("player-tags").value);
  save((clip) => describe(clip, { tags }));
};
for (const id of ["player-title", "player-tags"]) $(id).onkeydown = (e) => { if (e.key === "Enter") e.target.blur(); };

export function editClip(id) {
  const clip = clips.find((c) => c.id === id);
  $("player").close();
  $("highlight").close();
  if (clip) edit([clip], t`${nameOf(clip)} bearbeitet`);
}
// Ein neuer Name muss erst gespeichert sein, denn er ändert die id.
$("player-edit").onclick = async () => { await saving; editClip(playing.id); };
$("player-show").onclick = async () => { await saving; attempt("show_clip", { id: playing.id }); };
$("player-copy").onclick = async () => {
  await saving;
  if (await attempt("copy_clip", { id: playing.id }) !== undefined) toast(t("Kopiert. Mit Strg + V in Discord oder einen Ordner einfügen."));
};
$("player-small").onclick = async () => {
  await saving;
  const info = await attempt("clip_info", { id: playing.id });
  if (!info) return;
  const project = {
    title: t`${nameOf(playing)} klein`,
    segments: [{ clip: playing.id, start: 0, end: info.seconds, speed: 1 }],
    texts: [], music: null, volumes: null, max_mb: 10,
  };
  const id = await withJob(t("Clip wird verkleinert"), true, () => invoke("export", { project }));
  if (!id) return;
  if (await attempt("copy_clip", { id }) !== undefined) toast(t("Als Kopie gespeichert und in die Zwischenablage gelegt."));
  refresh(id);
};
confirmTwice($("player-delete"), async () => {
  const clip = playing;
  $("player").close();
  await saving;
  await attempt("delete_clips", { ids: [clip.id] });
  refresh();
});

$("player-link").onclick = () => $("link").showModal();
$("link-cancel").onclick = () => $("link").close();
$("link-start").onclick = async () => {
  $("link").close();
  await saving;
  const link = await withJob(t("Clip wird hochgeladen"), false, () =>
    invoke("upload_clip", { id: playing.id, hours: Number($("link-hours").value) }));
  if (link) toast(t`Link kopiert: ${link}`);
};

/* Tasten */

/** Stelle des Clips, der zuletzt dran war. Dort geht es weiter, auch wenn er gelöscht ist. */
let place = 0;
const openers = () => [...document.querySelectorAll(".clip .open")];
$("groups").addEventListener("focusin", ({ target }) => {
  place = openers().indexOf(target.closest(".clip").querySelector(".open"));
});

function neighbour(key) {
  const all = openers();
  const at = all.indexOf(document.activeElement);
  if (at < 0) return all[Math.min(place, all.length - 1)];
  if (key === "ArrowLeft") return all[at - 1];
  if (key === "ArrowRight") return all[at + 1];
  const { top, left } = all[at].getBoundingClientRect();
  const others = key === "ArrowDown" ? all.slice(at + 1) : all.slice(0, at).reverse();
  const row = others.find((o) => o.getBoundingClientRect().top !== top)?.getBoundingClientRect().top;
  const away = (o) => Math.abs(o.getBoundingClientRect().left - left);
  return others.filter((o) => o.getBoundingClientRect().top === row).sort((a, b) => away(a) - away(b))[0];
}

async function step(by) {
  await saving;
  const all = shown();
  const at = all.findIndex((c) => c.id === playing.id);
  // Passt der Clip nicht mehr zum Filter, steht an seiner Stelle schon der nächste.
  const next = all[at < 0 ? place + Math.min(by, 0) : at + by];
  if (!next) return;
  place = all.indexOf(next);
  play(next);
}

addEventListener("keydown", (event) => {
  const { target, repeat, ctrlKey, shiftKey } = event;
  const key = event.key.length === 1 ? event.key.toLowerCase() : event.key;
  const open = document.querySelector("dialog[open]");
  const typing = target.matches?.("select, textarea, input:not([type=checkbox])");
  // Im Vollbild spulen die Pfeile wie bei jedem Video.
  if (document.fullscreenElement || typing || event.altKey || event.metaKey || document.body.dataset.view !== "library" || (open && open !== $("player"))) return;
  const arrow = key.startsWith("Arrow");
  const press = (id) => { $(id).focus(); $(id).click(); };
  if (ctrlKey) {
    if (open || key !== "a") return;
    for (const clip of shown()) chosen.add(clip.id);
    draw();
  } else if (open) {
    const by = { ArrowLeft: -1, ArrowRight: 1 }[key];
    const video = $("player-media").querySelector("video");
    if (by && shiftKey && video) video.currentTime += 5 * by;
    else if (by && !shiftKey) step(by);
    else if (key === "f" && !repeat) $("player-star").click();
    else if (key === "Delete" && !repeat) press("player-delete");
    else return;
  } else if (arrow) {
    if (chosen.size === 1 && chosen.delete(doomed)) {
      draw();
      openers()[place]?.focus();
    }
    neighbour(key)?.focus();
  } else if (key === "Escape" && chosen.size) {
    chosen.clear();
    draw();
  } else if ((key === "f" || key === "Delete") && !repeat) {
    const clip = document.activeElement.closest(".clip")?.clip;
    if (key === "f") {
      if (chosen.size) starChosen();
      else if (clip) save(star, clip);
      return;
    }
    if (!chosen.size && clip) {
      toggle(clip);
      doomed = clip.id;
    }
    if (chosen.size) press("selection-delete");
  } else return;
  event.preventDefault();
});

$("search").oninput = () => draw();
$("sort").onchange = () => draw();
