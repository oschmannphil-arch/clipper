import { $, attempt, clock, convertFileSrc, el, invoke, keyName, lengthName, locale, megabytes, preview, show, showStill, t, toast, watchPlayback, withJob } from "./common.js";
import { edit } from "./editor.js";

let clips = [];
let filter = { kind: "all" };
let tag = null;
let playing = null;
let shortcut = { keys: "F8", seconds: 30 };
const chosen = new Set();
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

const lazy = new IntersectionObserver((entries) => {
  for (const { isIntersecting, target } of entries) {
    if (!isIntersecting) continue;
    lazy.unobserve(target);
    target.src = target.dataset.src;
  }
}, { rootMargin: "300px" });

/** Neben einem Spiel sollen neue Clips nichts kosten, ihr Bild entsteht erst, wenn jemand auf clipper schaut. */
const looking = () => document.hasFocus() || new Promise((done) => {
  for (const sign of ["focus", "pointerover"]) addEventListener(sign, done, { once: true });
});

function card(clip) {
  const length = el("span", { className: "length", hidden: true });
  let media;
  const node = el("article", { className: "clip" });
  if (clip.kind === "screenshot") {
    media = el("img", { alt: "" });
    media.dataset.src = convertFileSrc(clip.path);
  } else {
    media = el("video", { muted: true, loop: true, playsInline: true, preload: "metadata", tabIndex: -1 });
    media.dataset.src = `${convertFileSrc(clip.path)}#t=0.1`;
    media.onloadedmetadata = () => { length.textContent = clock(media.duration); length.hidden = false; };
    watchPlayback(media, async () => { await looking(); showStill(media, node.clip.id); });
    node.onmouseenter = () => media.play().catch(() => {});
    node.onmouseleave = () => { media.pause(); media.currentTime = 0.1; };
  }
  lazy.observe(media);
  const open = el("button", { className: "open", onclick: () => (chosen.size ? toggle(clip) : play(node.clip)) },
    el("span", { className: "frame" }, media, length),
    el("span", { className: "name" }),
    el("span", { className: "meta" }));
  const check = el("input", { type: "checkbox", className: "check", ariaLabel: t("Auswählen"), onchange: () => toggle(node.clip) });
  const star = el("button", { className: "star", onclick: () => setFavorite(node.clip) });
  node.append(open, check, star);
  return node;
}

function fillCard(node, clip) {
  node.clip = clip;
  node.querySelector(".name").textContent = nameOf(clip);
  node.querySelector(".meta").textContent = [clip.auto && clip.game, megabytes(clip.bytes), ...clip.tags].filter(Boolean).join(", ");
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
  if (sort === "game") ordered.sort(([a], [b]) => a.localeCompare(b, locale));
  $("groups").replaceChildren(...ordered.map(([name, nodes]) =>
    el("section", {}, name ? el("h2", {}, name) : null, el("div", { className: "grid" }, ...nodes))));

  $("empty").hidden = visible.length > 0;
  const [title, hint] = clips.length
    ? [t("Nichts gefunden"), t("Ändere die Suche oder wähle links etwas anderes.")]
    : [t("Noch keine Clips"), t`Drück ${keyName(shortcut.keys)}, sobald etwas Gutes passiert ist. Die letzten ${lengthName(shortcut.seconds)} landen dann hier.`];
  $("empty").querySelector("h1").textContent = title;
  $("empty").querySelector("p").textContent = hint;

  $("selection").hidden = chosen.size === 0;
  $("selection-count").textContent = t`${chosen.size} ausgewählt`;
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

function toggle(clip) {
  if (!chosen.delete(clip.id)) chosen.add(clip.id);
  draw();
}
$("selection-clear").onclick = () => { chosen.clear(); draw(); };
$("merge").onclick = () => {
  // Reihenfolge nach Aufnahmezeit, im Editor lässt sie sich ändern.
  const picked = clips.filter((c) => chosen.has(c.id) && c.kind !== "screenshot").reverse();
  if (!picked.length) return toast(t("Wähle mindestens ein Video aus."));
  chosen.clear();
  draw();
  edit(picked, picked.length > 1 ? t("Zusammenschnitt") : t`${nameOf(picked[0])} bearbeitet`);
};
confirmTwice($("selection-delete"), async () => { await attempt("delete_clips", { ids: [...chosen] }); refresh(); });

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
  playing = clip;
  const src = convertFileSrc(clip.path);
  const video = clip.kind !== "screenshot";
  const media = video ? el("video", { controls: true, autoplay: true, src }) : el("img", { src, alt: nameOf(clip) });
  if (video) {
    watchPlayback(media, async () => {
      showStill(media, clip.id);
      const copy = await preview(clip.id);
      if (copy && media.isConnected) media.src = copy;
    });
  }
  $("player-media").replaceChildren(media);
  $("player-title").value = clip.title;
  $("player-tags").value = clip.tags.join(", ");
  drawStar($("player-star"), clip.favorite);
  for (const id of ["player-edit", "player-small"]) $(id).hidden = !video;
  $("player").showModal();
}

async function setFavorite(clip) {
  await attempt("describe_clip", { id: clip.id, favorite: !clip.favorite, tags: clip.tags });
  await refresh();
}

$("player").onclose = () => {
  // Quelle lösen, sonst hält der WebView die Datei offen.
  const video = $("player-media").querySelector("video");
  if (video) { video.removeAttribute("src"); video.load(); }
  $("player-media").replaceChildren();
  refresh();
};
$("player-close").onclick = () => $("player").close();
$("player-star").onclick = async () => {
  await setFavorite(playing);
  playing = clips.find((c) => c.id === playing.id) ?? playing;
  drawStar($("player-star"), playing.favorite);
};
$("player-title").onchange = async () => {
  const id = await attempt("rename_clip", { id: playing.id, title: $("player-title").value });
  if (id) {
    await refresh();
    playing = clips.find((c) => c.id === id) ?? playing;
  }
  $("player-title").value = playing.title;
};
$("player-tags").onchange = async () => {
  const tags = $("player-tags").value.split(",").map((name) => name.trim()).filter(Boolean);
  await attempt("describe_clip", { id: playing.id, favorite: playing.favorite, tags });
  await refresh();
  playing = clips.find((c) => c.id === playing.id) ?? playing;
};
for (const id of ["player-title", "player-tags"]) $(id).onkeydown = (e) => { if (e.key === "Enter") e.target.blur(); };

export function editClip(id) {
  const clip = clips.find((c) => c.id === id);
  $("player").close();
  if (clip) edit([clip], t`${nameOf(clip)} bearbeitet`);
}
$("player-edit").onclick = () => editClip(playing.id);
$("player-show").onclick = () => attempt("show_clip", { id: playing.id });
$("player-copy").onclick = async () => {
  if (await attempt("copy_clip", { id: playing.id }) !== undefined) toast(t("Kopiert. Mit Strg + V in Discord oder einen Ordner einfügen."));
};
$("player-small").onclick = async () => {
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
  const { id } = playing;
  $("player").close();
  await attempt("delete_clips", { ids: [id] });
  refresh();
});

$("player-link").onclick = () => $("link").showModal();
$("link-cancel").onclick = () => $("link").close();
$("link-start").onclick = async () => {
  $("link").close();
  const link = await withJob(t("Clip wird hochgeladen"), false, () =>
    invoke("upload_clip", { id: playing.id, hours: Number($("link-hours").value) }));
  if (link) toast(t`Link kopiert: ${link}`);
};

$("search").oninput = () => draw();
$("sort").onchange = () => draw();
