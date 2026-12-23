import { beforeEach, expect, test, vi } from "vitest";
import { applyTheme, showTheme, startTheme, watchLight } from "./theme";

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
