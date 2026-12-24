import { beforeEach, expect, test, vi } from "vitest";
import { applyTheme, showTheme, showTransparency, startTheme, watchLight } from "./theme";
import css from "./styles.css?raw";

const colors = () => document.documentElement.dataset.colors;

/** Pretends to be Windows, whose theme can change while the app is open. */
function system(isLight: boolean) {
  const query = Object.assign(new EventTarget(), { matches: isLight });
  vi.stubGlobal("matchMedia", () => query);
  return (light: boolean) => {
    query.matches = light;
    query.dispatchEvent(new Event("change"));
  };
}

beforeEach(() => {
  delete document.documentElement.dataset.colors;
});

test("system theme with tone gives graphite in dark and silver in light", () => {
  applyTheme("system", "tone", false);
  expect(colors()).toBe("graphite");
  applyTheme("system", "tone", true);
  expect(colors()).toBe("silver");
});

test("a chosen theme doesn't follow the system", () => {
  applyTheme("dark", "plain", true);
  expect(colors()).toBe("black");
  applyTheme("light", "plain", false);
  expect(colors()).toBe("white");
});

test("a change in Windows shows at once, but only with the system theme", () => {
  const change = system(false);
  startTheme();
  expect(colors()).toBe("graphite");
  change(true);
  expect(colors()).toBe("silver");
  showTheme("dark", "tone");
  expect(colors()).toBe("graphite");
  change(false);
  change(true);
  expect(colors()).toBe("graphite");
});

test("back at the system theme, the window's own change is followed", () => {
  // The window was forced to light, so that is what the page is told first.
  const change = system(true);
  startTheme();
  showTheme("light", "tone");
  showTheme("system", "tone");
  change(false);
  expect(colors()).toBe("graphite");
});

test("whoever asks is told whether it is light, now and after a change", () => {
  const change = system(false);
  const told: boolean[] = [];
  startTheme();
  watchLight((isLight) => told.push(isLight));
  change(true);
  showTheme("light", "plain");
  showTheme("dark", "plain");
  expect(told).toEqual([false, true, false]);
});

test("above 0 % the page turns to glass, at 0 % it is as solid as ever", () => {
  const { dataset, style } = document.documentElement;
  for (const [percent, clear] of [[1, "0.01"], [50, "0.5"], [100, "1"]] as const) {
    showTransparency(percent);
    expect(dataset.glass).toBe("");
    expect(style.getPropertyValue("--clear")).toBe(clear);
  }
  showTransparency(0);
  expect(dataset.glass).toBeUndefined();
});

/** Brightness as in WCAG, of a gray from 0 to 255. */
const brightness = (gray: number) =>
  gray / 255 <= 0.04045 ? gray / 255 / 12.92 : ((gray / 255 + 0.055) / 1.055) ** 2.4;

/** Of two such brightnesses. */
function contrast(one: number, other: number): number {
  const [dark, light] = [one, other].sort((a, b) => a - b);
  return (light + 0.05) / (dark + 0.05);
}

/** Red, green and blue of a color of this set. */
function colorOf(set: string, name: string): number[] {
  const colors = css.split(`:root[data-colors="${set}"]`)[1].split("}")[0];
  const [, digits] = colors.match(new RegExp(`${name}: #([0-9a-f]+);`))!;
  const size = digits.length / 3;
  return [0, 1, 2].map((i) => parseInt(digits.slice(i * size, (i + 1) * size).repeat(2).slice(0, 2), 16));
}

const sets = ["graphite", "black", "white", "silver"];

/** How well a color of this set can be read on this gray. */
function readable(set: string, name: string, ground: number): number {
  const [red, green, blue] = colorOf(set, name).map(brightness);
  return contrast(0.2126 * red + 0.7152 * green + 0.0722 * blue, brightness(ground));
}

test.each(sets)("menus and the warning can be read over anything in %s", (set) => {
  const [, solid] = css.match(/--float: color-mix\(in srgb, var\(--over\) (\d+)%, transparent\)/)!;
  expect(solid).toBe("97");
  for (const behind of [0, 255]) {
    const ground = colorOf(set, "--over")[0] * 0.97 + behind * 0.03;
    for (const name of ["--fg", "--solid-mute", "--warn"]) {
      expect(readable(set, name, ground)).toBeGreaterThanOrEqual(4.5);
    }
  }
});

test.each(sets)("at 0 % the warning can be read on a row like any other in %s", (set) => {
  expect(readable(set, "--warn", colorOf(set, "--solid-soft")[0])).toBeGreaterThanOrEqual(4.5);
});

/** Every value the rules in styles.css give `name` for exactly this selector. */
function valuesOf(selector: string, name: string): string[] {
  const rules = css.replace(/\/\*[^]*?\*\//g, "").matchAll(/([^{}]+)\{([^{}]*)\}/g);
  return [...rules]
    .filter(([, selectors]) => selectors.split(",").some((one) => one.trim() === selector))
    .flatMap(([, , declarations]) => declarations.split(";"))
    .map((declaration) => declaration.trim().split(/:\s+/))
    .filter(([property]) => property === name)
    .map(([, value]) => value);
}

test("the page and its areas get thinner with the transparency", () => {
  const glass = (name: string) => valuesOf(":root[data-glass]", name);
  expect(glass("--left")).toEqual(["calc((1 - var(--clear)) * 100%)"]);
  const thinner = (color: string) => [`color-mix(in srgb, var(${color}) var(--left), transparent)`];
  expect(glass("--glass")).toEqual(thinner("--bg"));
  expect(glass("--soft")).toEqual(thinner("--solid-soft"));
  expect(glass("--sel")).toEqual(thinner("--solid-sel"));
  expect(glass("--act")).toEqual(thinner("--solid-act"));
  expect(valuesOf("html", "background")).toEqual(["var(--glass)"]);
  // Twice would be too solid.
  expect(valuesOf("body", "background")).toEqual([]);
});

test.each([".pop", ".list", ".menu", ".notice"])("%s stays almost solid at every transparency", (floating) => {
  expect(valuesOf(floating, "background")).toEqual(["var(--float)"]);
  expect(valuesOf(floating, "--mute")).toEqual(["var(--solid-mute)"]);
  // For all of them, and nowhere another one.
  expect(css.match(/--float:/g)).toHaveLength(1);
});

test("nothing shines through the details, however clear the page is", () => {
  expect(valuesOf(".side", "background")).toEqual(["var(--over)"]);
  expect(valuesOf(".side", "--mute")).toEqual(["var(--solid-mute)"]);
});

test("a row with a warning has solid ground of its own only over glass", () => {
  expect(valuesOf(".m[data-warn]", "background")).toEqual([]);
  expect(valuesOf(":root[data-glass] .m[data-warn]", "background")).toEqual(["var(--float)"]);
  expect(valuesOf(":root[data-glass] .m[data-warn]", "--mute")).toEqual(["var(--solid-mute)"]);
});

test.each([".win .x", ".control"])("%s is high enough to be hit", (selector) => {
  const [height, ...more] = valuesOf(selector, "height");
  expect(parseInt(height)).toBeGreaterThanOrEqual(28);
  expect(more).toEqual([]);
});

/** What is inside of the block that begins like this. */
function blockOf(start: string): string {
  let at = css.indexOf("{", css.indexOf(start)) + 1;
  const from = at;
  for (let depth = 1; depth > 0; at++) depth += { "{": 1, "}": -1 }[css[at]] ?? 0;
  return css.slice(from, at - 1);
}

test("nothing moves on keyboard actions", () => {
  const rule = css.match(/:root\[data-keys\] :is\(([^)]*)\),\s*:root\[data-keys\] :is\(\.tabs, \.seg\)::before \{ transition: none; \}/)!;
  const still = rule[1].split(",").map((selector) => selector.trim());
  for (const moving of [".page", ".list", ".menu", ".pop", ".side", ".fold", ".ac", ".fd .i"]) {
    expect(still).toContain(moving);
  }
});

test("reduced motion only fades", () => {
  const reduced = blockOf("@media (prefers-reduced-motion: reduce)");
  // Whatever moves or grows somewhere above is taken back here.
  for (const moving of [".page", ".list, .menu", ".side", ".item", ".fold:not([data-open]) .ac", ".tabs::before", ".seg::before", ".notice"]) {
    expect(reduced).toContain(moving);
  }
  const moves = [...reduced.matchAll(/(transform|translate|rotate|scale): ([^;]*);/g)];
  expect(new Set(moves.map(([, , value]) => value))).toEqual(new Set(["none"]));
  expect(reduced).not.toContain("turn");
});

test("the tab background can turn around halfway", () => {
  // Keyframes would begin again from the start.
  expect(valuesOf(".tabs::before", "transition")).toEqual(["transform 200ms var(--ease-out)", "none"]);
  expect(valuesOf(".tabs::before", "animation")).toEqual([]);
});
