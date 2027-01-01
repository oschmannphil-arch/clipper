/* Design und Farbe. Läuft vor dem ersten Bild, deshalb merkt sich der Browser die letzte Wahl und fragt nicht erst die App. */

const rgb = (hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
/** Helligkeit und Kontrast nach WCAG */
const brightness = (color) => color.map((c) => (c /= 255) <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4)
  .reduce((sum, c, i) => sum + c * [0.2126, 0.7152, 0.0722][i], 0);
function contrast(a, b) {
  const [light, dark] = [brightness(a), brightness(b)].sort((x, y) => y - x);
  return (light + 0.05) / (dark + 0.05);
}

globalThis.applyTheme = (theme, accent) => {
  const root = document.documentElement;
  root.dataset.theme = theme;
  const fill = rgb(accent || "#ffc145");
  const light = theme === "light";
  const ground = light ? rgb("#eae6f5") : rgb("#272438");
  // So weit abdunkeln oder aufhellen, bis Linien und kleine Texte auf jedem Hintergrund zu lesen sind.
  let mark = fill;
  for (let i = 1; i <= 20 && contrast(mark, ground) < 4.5; i++) mark = fill.map((c) => c + (i / 20) * ((light ? 0 : 255) - c));
  const dark = rgb("#1e1600");
  const white = [255, 255, 255];
  const css = (color) => `rgb(${color.map(Math.round).join(" ")})`;
  root.style.setProperty("--accent", css(fill));
  root.style.setProperty("--on-accent", css(contrast(fill, dark) >= contrast(fill, white) ? dark : white));
  root.style.setProperty("--mark", css(mark));
  localStorage.theme = theme;
  localStorage.accent = accent;
};
applyTheme(localStorage.theme ?? "dusk", localStorage.accent ?? "");
