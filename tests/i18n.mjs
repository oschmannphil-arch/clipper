// Prüft, dass jeder deutsche Text der Oberfläche eine englische Fassung hat und keine übrig ist.
import fs from "node:fs";

const read = (name) => fs.readFileSync(`ui/${name}`, "utf8");
const load = async (name) => (await import(`data:text/javascript,${encodeURIComponent(read(name))}`)).default;
const used = new Set();

/** Inhalt der Klammer, die bei `start` aufgeht. */
function inside(source, start) {
  let depth = 0;
  for (let i = start; i < source.length; i++) {
    if (source[i] === "(") depth++;
    if (source[i] === ")" && --depth === 0) return source.slice(start + 1, i);
    if (source[i] === '"') while (source[++i] !== '"');
  }
}
/** Aus `a ${x} b` wird `a {} b`. */
function template(source, start) {
  let key = "";
  for (let i = start; source[i] !== "`"; i++) {
    if (source[i] !== "$" || source[i + 1] !== "{") { key += source[i]; continue; }
    let depth = 0;
    do { i++; if (source[i] === "{") depth++; if (source[i] === "}") depth--; } while (depth);
    key += "{}";
  }
  return key;
}
for (const name of ["common.js", "main.js", "settings.js", "library.js", "editor.js"]) {
  const source = read(name).replace(/^ *(\/\*.*?\*\/|\/\/.*)$/gm, "");
  for (const { index } of source.matchAll(/(?<![\w.$])t\((?!text\b|node\b)/g)) {
    const strings = [...inside(source, index + 1).matchAll(/"([^"]*)"/g)].map((m) => m[1]);
    // Vergleiche wie `=== "window"` sind keine Texte.
    for (const text of strings) if (!inside(source, index + 1).includes(`=== "${text}"`)) used.add(text);
  }
  for (const { index } of source.matchAll(/(?<![\w.$])t`/g)) used.add(template(source, index + 2));
}
const html = read("index.html").replace(/^[\s\S]*<body>/, "");
for (const [, text] of html.matchAll(/>([^<]+)</g)) if (text.trim()) used.add(text.trim());
for (const [, text] of html.matchAll(/(?:aria-label|placeholder|title)="([^"]+)"/g)) used.add(text);

const english = await load("en.js");
const missing = [...used].filter((text) => !(text in english));
const extra = Object.keys(english).filter((text) => !used.has(text));
const holes = (text) => text.match(/\{\d?\}/g)?.length ?? 0;
const wrong = Object.entries(english).filter(([german, text]) => holes(german) !== holes(text)).map(([german]) => german);
const versions = (await load("changelog.js")).filter((v) => v.en?.length !== v.changes.length).map((v) => v.version);
if (missing.length || extra.length || wrong.length || versions.length) {
  console.log({ missing, extra, wrong, versions });
  process.exit(1);
}
console.log(`${used.size} Texte übersetzt`);
