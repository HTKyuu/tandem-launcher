import type { Settings } from "./state";

type Theme = Settings["theme"];
type Style = Settings["style"];

const themes: readonly string[] = ["system", "dark", "light"] satisfies Theme[];
const styles: readonly string[] = ["plain", "tone"] satisfies Style[];

let theme: Theme = "system";
let style: Style = "tone";

/** Chooses one of the four color sets in styles.css. */
export function applyTheme(theme: Theme, style: Style, systemIsLight: boolean): void {
  const isLight = theme === "system" ? systemIsLight : theme === "light";
  const dark = style === "tone" ? "graphite" : "black";
  const light = style === "tone" ? "silver" : "white";
  document.documentElement.dataset.colors = isLight ? light : dark;
}

/** Shows the colors of the last time, because the state isn't there yet when the
 * window opens. From then on follows Windows, unless a theme is chosen. */
export function startTheme(): void {
  const [lastTheme, lastStyle] = (localStorage.getItem("theme") ?? "").split(" ");
  theme = themes.includes(lastTheme) ? (lastTheme as Theme) : "system";
  style = styles.includes(lastStyle) ? (lastStyle as Style) : "tone";
  const system = systemTheme();
  system.addEventListener("change", () => applyTheme(theme, style, system.matches));
  applyTheme(theme, style, system.matches);
}

export function showTheme(newTheme: Theme, newStyle: Style): void {
  theme = newTheme;
  style = newStyle;
  localStorage.setItem("theme", `${theme} ${style}`);
  applyTheme(theme, style, systemTheme().matches);
}

const systemTheme = () => matchMedia("(prefers-color-scheme: light)");
