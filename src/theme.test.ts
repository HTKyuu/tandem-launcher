import { beforeEach, expect, test, vi } from "vitest";
import { applyTheme, showTheme, startTheme } from "./theme";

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
  localStorage.clear();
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

test("the next start already begins with the last theme", () => {
  system(false);
  showTheme("light", "plain");
  delete document.documentElement.dataset.colors;
  startTheme();
  expect(colors()).toBe("white");
});

test("a damaged memory of the theme is ignored", () => {
  system(false);
  localStorage.setItem("theme", "pink");
  startTheme();
  expect(colors()).toBe("graphite");
});
