import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { Account, Settings, Snapshot } from "./state";

vi.mock("./state", () => ({
  openTransparencySettings: vi.fn(),
  saveSettings: vi.fn(),
  setAutostart: vi.fn(),
}));

const account = (userId: number, over: Partial<Account> = {}): Account => ({
  userId,
  name: `tester${userId}`,
  displayName: `Tester${userId}`,
  avatarUrl: null,
  needsLogin: false,
  ...over,
});
const three = [account(1), account(2), account(3)];

type Change = Partial<Omit<Snapshot, "settings">> & { settings?: Partial<Settings> };

let api: typeof import("./state");
let settings: typeof import("./settings");
let theme: typeof import("./theme");
let current: typeof import("./current-settings");
let state: Snapshot;
/** The settings as the whole page has them now. */
let chosen: Settings;
/** Windows changes its theme. */
let system: (isLight: boolean) => void;

beforeEach(async () => {
  vi.resetModules();
  vi.useFakeTimers();
  const query = Object.assign(new EventTarget(), { matches: false });
  vi.stubGlobal("matchMedia", () => query);
  system = (isLight) => {
    query.matches = isLight;
    query.dispatchEvent(new Event("change"));
  };
  api = await import("./state");
  settings = await import("./settings");
  theme = await import("./theme");
  current = await import("./current-settings");
  vi.mocked(api.openTransparencySettings).mockReset().mockResolvedValue();
  vi.mocked(api.setAutostart).mockReset().mockResolvedValue();
  vi.mocked(api.saveSettings).mockReset().mockImplementation(async (settings) => settings);
  // As in main.ts.
  theme.startTheme();
  current.watchSettings((settings) => {
    chosen = settings;
    theme.showTheme(settings.theme, settings.style);
  });
  state = {
    accounts: three,
    games: [],
    settings: {
      theme: "system",
      style: "tone",
      sameServer: true,
      playersOpen: true,
      selected: [],
      lastPlace: null,
      windows: "hideAll",
      transparency: 0,
      potatoGraphics: false,
      rejoin: false,
      fpsCap: 15,
      ramLimit: 150,
      streamerMode: false,
      developerMode: false,
    },
    autostart: false,
    windowsTransparency: true,
    lock: "held",
    running: [],
  };
});

afterEach(() => {
  vi.runAllTimers();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

/** Lets answers arrive, but no time pass. */
const settled = () => vi.advanceTimersByTimeAsync(0);

function mounted(change: Change = {}) {
  const page = settings.settingsPage();
  const outside = document.createElement("button");
  document.body.replaceChildren(page.element, outside);
  /** A state from Rust. */
  const send = (change: Change = {}) => {
    state = { ...state, ...change, settings: { ...state.settings, ...change.settings } };
    current.takeSettings(state.settings);
    page.show(structuredClone(state));
  };
  send(change);

  const all = <T extends HTMLElement>(selector: string) => [...page.element.querySelectorAll<T>(selector)];
  const named = (element: HTMLElement) =>
    document.getElementById(element.getAttribute("aria-labelledby")!)!.textContent;
  const group = (name: string) => all("[role=radiogroup]").find((group) => named(group) === name)!;
  const options = (name: string) => [...group(name).querySelectorAll<HTMLElement>("[role=radio]")];
  return {
    ...page,
    outside,
    send,
    options,
    labels: (name: string) => options(name).map((option) => option.textContent),
    checked: (name: string) =>
      options(name)
        .filter((option) => option.getAttribute("aria-checked") === "true")
        .map((option) => option.textContent),
    choose: (name: string, option: string) =>
      options(name)
        .find((one) => one.textContent === option)!
        .click(),
    /** Presses the button that isn't chosen. */
    onOff: (name: string) => options(name).find((one) => one.getAttribute("aria-checked") === "false")!,
    isOn: (name: string) => options(name)[0].getAttribute("aria-checked") === "true",
    thumb: all("[role=slider]")[0],
    ram: all("[role=slider]")[1],
    /** What stands below the slider, null if nothing does. */
    note: () => {
      const note = all(".note")[0];
      return note.hidden ? null : note.textContent;
    },
  };
}

const press = (key: string) =>
  document.activeElement!.dispatchEvent(
    new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }),
  );

test("style is called Graphite in dark and Silver in light", () => {
  const { labels, checked, choose } = mounted({ settings: { theme: "dark" } });
  expect(labels("Style")).toEqual(["Plain", "Graphite"]);
  choose("Theme", "Light");
  expect(labels("Style")).toEqual(["Plain", "Silver"]);
  // One setting, so it stays.
  expect(checked("Style")).toEqual(["Silver"]);
  expect(chosen.style).toBe("tone");
});

test("with System default the name follows Windows", () => {
  const { labels, checked } = mounted();
  expect(checked("Theme")).toEqual(["System default"]);
  expect(labels("Style")).toEqual(["Plain", "Graphite"]);
  system(true);
  expect(labels("Style")).toEqual(["Plain", "Silver"]);
  system(false);
  expect(labels("Style")).toEqual(["Plain", "Graphite"]);
});

test("theme and style change at once", () => {
  const { choose, checked } = mounted();
  choose("Theme", "Dark");
  choose("Style", "Plain");
  expect(checked("Theme")).toEqual(["Dark"]);
  expect(checked("Style")).toEqual(["Plain"]);
  expect(document.documentElement.dataset.colors).toBe("black");
  expect(chosen).toMatchObject({ theme: "dark", style: "plain" });
});

test("the categories are below each other, each with its name", () => {
  const { element } = mounted();
  const names = [...element.querySelectorAll(".cat h2")].map((name) => name.textContent);
  expect(names).toEqual(["General", "Look", "Roblox", "Performance"]);
  const last = element.querySelector(".cat:last-child")!;
  const rows = [...last.querySelectorAll(".li .t")].map((row) => row.textContent);
  expect(rows).toEqual(["Potato graphicsLowest quality", "FPS capHidden only", "RAM limitHidden only"]);
  // The accounts have a place of their own.
  expect(element.textContent).not.toContain("Tester1");
});

test("every switch is two buttons, On and Off", () => {
  const { element, labels, checked, choose } = mounted();
  expect(element.querySelector("[role=switch]")).toBeNull();
  const names = ["Start with Windows", "Same server", "Streamer mode", "Developer mode", "Potato graphics", "Auto rejoin"];
  for (const name of names) expect(labels(name)).toEqual(["On", "Off"]);
  expect(checked("Same server")).toEqual(["On"]);
  choose("Same server", "Off");
  expect(checked("Same server")).toEqual(["Off"]);
  expect(chosen.sameServer).toBe(false);
  choose("Same server", "On");
  expect(chosen.sameServer).toBe(true);
});

test("streamer mode and developer mode are off until they are switched on", () => {
  const { choose } = mounted();
  expect(chosen).toMatchObject({ streamerMode: false, developerMode: false });
  choose("Streamer mode", "On");
  expect(chosen).toMatchObject({ streamerMode: true, developerMode: false });
  choose("Developer mode", "On");
  expect(chosen).toMatchObject({ streamerMode: true, developerMode: true });
});

test("the arrow keys choose, and only the chosen one is reached with Tab", () => {
  const { options, checked } = mounted();
  const stops = () => options("Theme").map((option) => option.tabIndex);
  expect(stops()).toEqual([0, -1, -1]);
  options("Theme")[0].focus();
  press("ArrowRight");
  expect(checked("Theme")).toEqual(["Dark"]);
  expect(document.activeElement).toBe(options("Theme")[1]);
  expect(stops()).toEqual([-1, 0, -1]);
  press("ArrowUp");
  press("ArrowLeft");
  expect(checked("Theme")).toEqual(["Light"]);
  press("ArrowDown");
  expect(checked("Theme")).toEqual(["System default"]);
  expect(document.activeElement).toBe(options("Theme")[0]);
});

test("Start with Windows shows what Rust reports", async () => {
  const { onOff, isOn, send } = mounted({ autostart: true });
  expect(isOn("Start with Windows")).toBe(true);
  send({ autostart: false });
  expect(isOn("Start with Windows")).toBe(false);
  onOff("Start with Windows").click();
  // At once, and a state from before doesn't switch it back.
  expect(isOn("Start with Windows")).toBe(true);
  send({ autostart: false });
  expect(isOn("Start with Windows")).toBe(true);
  await settled();
  expect(api.setAutostart).toHaveBeenLastCalledWith(true);
  send({ autostart: true });
  expect(isOn("Start with Windows")).toBe(true);
  send({ autostart: false });
  expect(isOn("Start with Windows")).toBe(false);
});

test("Start with Windows goes back if it failed", async () => {
  const { onOff, isOn, send } = mounted();
  onOff("Start with Windows").click();
  await settled();
  send({ autostart: false });
  expect(isOn("Start with Windows")).toBe(false);
  // The state can come before the answer, and then there is none after it.
  let answer = () => {};
  vi.mocked(api.setAutostart).mockReturnValue(new Promise((done) => (answer = done)));
  onOff("Start with Windows").click();
  send({ autostart: false });
  expect(isOn("Start with Windows")).toBe(true);
  answer();
  await vi.advanceTimersByTimeAsync(1000);
  expect(isOn("Start with Windows")).toBe(false);
  // And without any answer.
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.mocked(api.setAutostart).mockRejectedValue("no answer");
  onOff("Start with Windows").click();
  await vi.advanceTimersByTimeAsync(1000);
  expect(isOn("Start with Windows")).toBe(false);
});

test("switching Start with Windows twice asks one after the other", async () => {
  let answer = () => {};
  vi.mocked(api.setAutostart).mockReturnValueOnce(new Promise((done) => (answer = done)));
  const { onOff, isOn } = mounted();
  onOff("Start with Windows").click();
  onOff("Start with Windows").click();
  expect(isOn("Start with Windows")).toBe(false);
  await settled();
  expect(api.setAutostart).toHaveBeenCalledExactlyOnceWith(true);
  answer();
  await settled();
  expect(api.setAutostart).toHaveBeenLastCalledWith(false);
});

const BLUR = "Transparency effects are off in Windows";

/** A key on the slider. */
async function slide(thumb: HTMLElement, key: string, type: "keydown" | "keyup" = "keydown") {
  thumb.dispatchEvent(new KeyboardEvent(type, { key, bubbles: true, cancelable: true }));
  await settled();
}
/** The transparencies Rust was asked to save. */
const saved = () => vi.mocked(api.saveSettings).mock.calls.map(([{ transparency }]) => transparency);

test("the slider shows the transparency", () => {
  const { thumb, send } = mounted({ settings: { transparency: 40 } });
  expect(document.getElementById(thumb.getAttribute("aria-labelledby")!)!.textContent).toBe("Transparency");
  expect(thumb.getAttribute("aria-valuenow")).toBe("40");
  send({ settings: { transparency: 70 } });
  expect(thumb.getAttribute("aria-valuenow")).toBe("70");
});

test("the page follows every step, and only the last one is saved", async () => {
  const { thumb } = mounted({ settings: { transparency: 40 } });
  thumb.focus();
  for (let i = 0; i < 30; i++) await slide(thumb, "ArrowRight");
  expect(chosen.transparency).toBe(70);
  await vi.advanceTimersByTimeAsync(1000);
  expect(saved()).toEqual([]);
  await slide(thumb, "ArrowRight", "keyup");
  expect(saved()).toEqual([70]);
});

test("Rust hears at once when the window has to change, and then when it is let go", async () => {
  const { thumb } = mounted();
  thumb.focus();
  await slide(thumb, "ArrowRight");
  expect(saved()).toEqual([1]);
  for (let i = 0; i < 9; i++) await slide(thumb, "PageUp");
  await vi.advanceTimersByTimeAsync(1000);
  expect(saved()).toEqual([1]);
  expect(chosen.transparency).toBe(91);
  await slide(thumb, "End");
  expect(saved()).toEqual([1, 100]);
  await slide(thumb, "End", "keyup");
  expect(saved()).toEqual([1, 100, 100]);
});

test("back and forth at the end, Rust hears of it at most ten times a second", async () => {
  const { thumb } = mounted();
  thumb.focus();
  for (let i = 0; i < 40; i++) {
    await slide(thumb, i % 2 ? "ArrowLeft" : "ArrowRight");
    await vi.advanceTimersByTimeAsync(25);
  }
  await slide(thumb, "ArrowRight");
  await vi.advanceTimersByTimeAsync(100);
  expect(saved().length).toBeGreaterThan(1);
  expect(saved().length).toBeLessThanOrEqual(12);
  // The last word is right.
  expect(saved().pop()).toBe(1);
});

test("a save that fails doesn't move a slider that is still held", async () => {
  const { thumb } = mounted();
  // Rust answers with the old settings.
  vi.mocked(api.saveSettings).mockImplementation(async () => state.settings);
  thumb.focus();
  await slide(thumb, "ArrowRight");
  expect(saved()).toEqual([1]);
  expect(thumb.getAttribute("aria-valuenow")).toBe("1");
  await slide(thumb, "ArrowRight");
  expect(chosen.transparency).toBe(2);
  vi.mocked(api.saveSettings).mockImplementation(async (settings) => settings);
  await slide(thumb, "ArrowRight", "keyup");
  expect(saved()).toEqual([1, 2]);
  expect(chosen.transparency).toBe(2);
});

test("a last save that fails brings the old transparency back", async () => {
  const { thumb } = mounted({ settings: { transparency: 40 } });
  vi.mocked(api.saveSettings).mockImplementation(async () => state.settings);
  thumb.focus();
  await slide(thumb, "PageUp");
  await slide(thumb, "PageUp", "keyup");
  expect(chosen.transparency).toBe(40);
  expect(thumb.getAttribute("aria-valuenow")).toBe("40");
});

test("without Windows' transparency effects, a line says how to get the blur", () => {
  const { note, send } = mounted({ windowsTransparency: false });
  expect(note()).toBeNull();
  send({ settings: { transparency: 1 } });
  expect(note()).toBe(`${BLUR}Open settings`);
  send({ settings: { transparency: 99 } });
  expect(note()).not.toBeNull();
  // There is no blur anyway.
  send({ settings: { transparency: 100 } });
  expect(note()).toBeNull();
  send({ settings: { transparency: 50 } });
  expect(note()).not.toBeNull();
  send({ windowsTransparency: true });
  expect(note()).toBeNull();
  send({ windowsTransparency: false, settings: { transparency: 0 } });
  expect(note()).toBeNull();
});

test("screen readers are told that line only while it is there", () => {
  const { thumb, send } = mounted({ windowsTransparency: false });
  expect(thumb.hasAttribute("aria-describedby")).toBe(false);
  send({ settings: { transparency: 30 } });
  expect(document.getElementById(thumb.getAttribute("aria-describedby")!)!.textContent).toBe(BLUR);
});

test("its button opens Windows' settings, and leaves the focus at the slider when it goes", () => {
  const { element, thumb, send } = mounted({ windowsTransparency: false, settings: { transparency: 30 } });
  const button = element.querySelector<HTMLElement>(".note button")!;
  button.focus();
  button.click();
  expect(api.openTransparencySettings).toHaveBeenCalledOnce();
  // The person switched it on and comes back.
  send({ windowsTransparency: true });
  expect(document.activeElement).toBe(thumb);
});

test("Roblox windows can be hidden, all but the main one or none", () => {
  const { labels, checked, choose } = mounted();
  expect(labels("Roblox windows")).toEqual(["Hide all", "Only first shown", "Show all"]);
  expect(checked("Roblox windows")).toEqual(["Hide all"]);
  choose("Roblox windows", "Only first shown");
  expect(chosen.windows).toBe("onlyMain");
  choose("Roblox windows", "Show all");
  expect(chosen.windows).toBe("showAll");
  expect(checked("Roblox windows")).toEqual(["Show all"]);
});

test("the FPS cap is 15, 30 or 60", () => {
  const { labels, checked, choose } = mounted();
  expect(labels("FPS cap")).toEqual(["15", "30", "60"]);
  expect(checked("FPS cap")).toEqual(["15"]);
  choose("FPS cap", "60");
  expect(chosen.fpsCap).toBe(60);
  expect(checked("FPS cap")).toEqual(["60"]);
});

test("the RAM limit goes from 100 to 500 MB and off", async () => {
  const { ram, send } = mounted();
  expect(document.getElementById(ram.getAttribute("aria-labelledby")!)!.textContent).toBe("RAM limit");
  expect(document.getElementById(ram.getAttribute("aria-describedby")!)!.textContent).toBe("Hidden only");
  expect(ram.getAttribute("aria-valuetext")).toBe("150 MB");
  ram.focus();
  await slide(ram, "End");
  expect(chosen.ramLimit).toBe(null);
  expect(vi.mocked(api.saveSettings)).not.toHaveBeenCalled();
  await slide(ram, "End", "keyup");
  expect(vi.mocked(api.saveSettings).mock.calls.pop()![0].ramLimit).toBe(null);
  expect(ram.getAttribute("aria-valuetext")).toBe("Off");
  send({ settings: { ramLimit: 500 } });
  expect(ram.getAttribute("aria-valuetext")).toBe("500 MB");
});

test("potato graphics are off until they are switched on", () => {
  const { onOff, isOn } = mounted();
  expect(isOn("Potato graphics")).toBe(false);
  onOff("Potato graphics").click();
  expect(chosen.potatoGraphics).toBe(true);
  expect(isOn("Potato graphics")).toBe(true);
});

test("rejoining is off until it is switched on", () => {
  const { onOff, isOn } = mounted();
  const REJOIN = "Auto rejoin";
  expect(isOn(REJOIN)).toBe(false);
  onOff(REJOIN).click();
  expect(chosen.rejoin).toBe(true);
  expect(isOn(REJOIN)).toBe(true);
});
