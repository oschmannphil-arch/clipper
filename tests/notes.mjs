// Schreibt notes.md für das Release: Änderungen der Version, dann die Anleitung.
import fs from "node:fs";

const source = fs.readFileSync("ui/changelog.js", "utf8");
const { default: versions } = await import(`data:text/javascript,${encodeURIComponent(source)}`);
const { changes } = versions.find((v) => v.version === process.argv[2]);
fs.writeFileSync("notes.md", `${changes.map((c) => `- ${c}`).join("\n")}\n\n${fs.readFileSync("RELEASE.md", "utf8")}`);
