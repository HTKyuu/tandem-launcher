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

function contrast(one: number, other: number): number {
  const [dark, light] = [brightness(one), brightness(other)].sort((a, b) => a - b);
  return (light + 0.05) / (dark + 0.05);
}

test.each(["graphite", "black", "white", "silver"])("menus can be read over anything in %s", (set) => {
  const colors = css.split(`:root[data-colors="${set}"]`)[1].split("}")[0];
  const gray = (name: string) => {
    const [, digits] = colors.match(new RegExp(`${name}: #([0-9a-f]+);`))!;
    return parseInt(digits.slice(0, digits.length / 3).repeat(2).slice(0, 2), 16);
  };
  const [, solid] = css.match(/--float: color-mix\(in srgb, var\(--over\) (\d+)%, transparent\)/)!;
  expect(solid).toBe("97");
  for (const behind of [0, 255]) {
    const menu = gray("--over") * 0.97 + behind * 0.03;
    expect(contrast(gray("--fg"), menu)).toBeGreaterThanOrEqual(4.5);
    expect(contrast(gray("--solid-mute"), menu)).toBeGreaterThanOrEqual(4.5);
  }
});
