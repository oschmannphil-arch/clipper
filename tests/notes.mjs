// Schreibt notes.md für das Release: Änderungen auf Deutsch (-) und Englisch (*), dann die Anleitung. Die App liest beides.
import fs from "node:fs";

const source = fs.readFileSync("ui/changelog.js", "utf8");
const { default: versions } = await import(`data:text/javascript,${encodeURIComponent(source)}`);
const { changes, en } = versions.find((v) => v.version === process.argv[2]);
fs.writeFileSync("notes.md", `${changes.map((c) => `- ${c}`).join("\n")}\n\n${en.map((c) => `* ${c}`).join("\n")}\n\n${fs.readFileSync("RELEASE.md", "utf8")}`);
