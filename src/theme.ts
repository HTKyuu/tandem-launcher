import type { Settings } from "./state";

type Theme = Settings["theme"];
type Style = Settings["style"];

let theme: Theme = "system";
let style: Style = "tone";

let lightIsShown = false;
const watchers: ((isLight: boolean) => void)[] = [];

/** Chooses one of the four color sets in styles.css. */
export function applyTheme(theme: Theme, style: Style, systemIsLight: boolean): void {
  const isLight = theme === "system" ? systemIsLight : theme === "light";
  const dark = style === "tone" ? "graphite" : "black";
  const light = style === "tone" ? "silver" : "white";
  document.documentElement.dataset.colors = isLight ? light : dark;
  if (isLight === lightIsShown) return;
  lightIsShown = isLight;
  for (const show of watchers) show(isLight);
}

/** Calls `show` now and whenever the page changes between dark and light. */
export function watchLight(show: (isLight: boolean) => void): void {
  watchers.push(show);
  show(lightIsShown);
}

/** Shows the default colors until the state is there. From then on follows
 * Windows, unless a theme is chosen. */
export function startTheme(): void {
  const system = systemTheme();
  system.addEventListener("change", () => applyTheme(theme, style, system.matches));
  applyTheme(theme, style, system.matches);
}

export function showTheme(newTheme: Theme, newStyle: Style): void {
  theme = newTheme;
  style = newStyle;
  applyTheme(theme, style, systemTheme().matches);
}

/** From 0, the solid window, to 100, where only text and lines are left. */
export function showTransparency(percent: number): void {
  const { dataset, style } = document.documentElement;
  if (percent > 0) dataset.glass = "";
  else delete dataset.glass;
  style.setProperty("--clear", String(percent / 100));
}

// Rust forces a chosen theme on the window, and then this gives that one. Back at
// "system", it changes to the one of Windows again.
const systemTheme = () => matchMedia("(prefers-color-scheme: light)");
