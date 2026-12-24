import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { Account, Settings, Snapshot } from "./state";

vi.mock("./state", () => ({
  addAccount: vi.fn(),
  openTransparencySettings: vi.fn(),
  removeAccount: vi.fn(),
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
  vi.mocked(api.addAccount).mockReset().mockResolvedValue();
  vi.mocked(api.openTransparencySettings).mockReset().mockResolvedValue();
  vi.mocked(api.removeAccount).mockReset().mockResolvedValue();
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
      rejoin: false,
      fpsCap: 15,
      ramLimit: 150,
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
  const onOff = (name: string) => all("[role=switch]").find((one) => named(one) === name)!;
  const rows = () => all("li:not([data-out])");
  /** A visible button in the row of an account. */
  const button = (row: number, name: string) =>
    [...rows()[row].querySelectorAll("button")].find(
      (button) => button.textContent === name && !button.closest("[hidden]"),
    )!;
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
    onOff,
    isOn: (name: string) => onOff(name).getAttribute("aria-checked") === "true",
    thumb: all("[role=slider]")[0],
    ram: all("[role=slider]")[1],
    /** What stands below the slider, null if nothing does. */
    note: () => {
      const note = all(".note")[0];
      return note.hidden ? null : note.textContent;
    },
    rows,
    button,
    /** The questions that can be seen. */
    questions: () =>
      all("[role=group]")
        .filter((question) => !question.hidden)
        .map((question) => question.querySelector("p")!.textContent),
  };
}

/** Only what is in the open category can be clicked and focused. */
const openCategory = (name: string) => document.getElementById(`tab-settings-${name.toLowerCase()}`)!.click();
const press = (key: string) =>
  document.activeElement!.dispatchEvent(
    new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }),
  );
/** A click with the mouse. `.click()` is one with a key. */
const mouse = (element: HTMLElement, detail = 1) => {
  element.focus();
  element.dispatchEvent(new MouseEvent("click", { bubbles: true, detail }));
};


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

test("one category is shown at a time, and the arrow keys go through them", () => {
  const { element } = mounted();
  const tabs = [...element.querySelectorAll<HTMLElement>("[role=tab]")];
  expect(tabs.map((tab) => tab.textContent)).toEqual(["General", "Look", "Roblox", "Performance", "Accounts"]);
  const shown = () => {
    const panels = [...element.querySelectorAll<HTMLElement>("[role=tabpanel]")].filter((panel) => !panel.hidden);
    expect(panels).toHaveLength(1);
    const open = tabs.filter((tab) => tab.getAttribute("aria-selected") === "true");
    expect(open.map((tab) => tab.getAttribute("aria-controls"))).toEqual([panels[0].id]);
    return open[0].textContent;
  };
  expect(shown()).toBe("General");
  tabs[2].click();
  expect(shown()).toBe("Roblox");
  tabs[2].focus();
  press("ArrowRight");
  expect(shown()).toBe("Performance");
  press("End");
  press("ArrowRight");
  expect(shown()).toBe("General");
  press("ArrowLeft");
  expect(shown()).toBe("Accounts");
  expect(document.activeElement).toBe(tabs[4]);
});

test("the arrow keys choose, and only the chosen one is reached with Tab", () => {
  const { options, checked } = mounted();
  openCategory("Look");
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

test("the whole row switches, and only once", () => {
  const { onOff, isOn } = mounted();
  expect(isOn("Same server")).toBe(true);
  onOff("Same server").click();
  expect(isOn("Same server")).toBe(false);
  expect(chosen.sameServer).toBe(false);
  mouse(document.getElementById(onOff("Same server").getAttribute("aria-labelledby")!)!);
  expect(chosen.sameServer).toBe(true);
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

test("all accounts are listed with both names and the count", () => {
  const many = Array.from({ length: 10 }, (_, i) => account(i + 1));
  const { rows, element, send } = mounted({ accounts: many });
  expect(rows()).toHaveLength(10);
  expect(rows()[0].textContent).toContain("Tester1");
  expect(rows()[0].textContent).toContain("@tester1");
  expect(element.textContent).toContain("10/50");
  send({ accounts: [account(1, { displayName: "<img src=x>" })] });
  expect(element.textContent).toContain("1/50");
  expect(rows()[0].textContent).toContain("<img src=x>");
  expect(rows()[0].querySelector("img")).toBeNull();
});

test("Log in again is only where it is needed, and opens the login window once", async () => {
  let closed = () => {};
  vi.mocked(api.addAccount).mockReturnValue(new Promise((done) => (closed = done)));
  const { button, element, send, rows } = mounted({ accounts: [account(1, { needsLogin: true }), account(2)] });
  openCategory("Accounts");
  expect(button(1, "Log in again")).toBeUndefined();
  const login = button(0, "Log in again");
  login.focus();
  login.click();
  login.click();
  expect(api.addAccount).toHaveBeenCalledOnce();
  expect(login.getAttribute("aria-disabled")).toBe("true");
  expect(element.querySelector(".add")!.textContent).toBe("Login window is open");
  // The button goes, but not the focus.
  send({ accounts: [account(1), account(2)] });
  expect(button(0, "Log in again")).toBeUndefined();
  expect(document.activeElement).toBe(rows()[0]);
  closed();
  await settled();
  expect(element.querySelector(".add")!.textContent).toBe("Add account");
});

test("Sign out asks once, with the focus on Cancel", async () => {
  const { button, questions, rows, send } = mounted();
  openCategory("Accounts");
  expect(questions()).toEqual([]);
  button(1, "Sign out").click();
  expect(questions()).toEqual(["Sign out Tester2 and take it off the list?"]);
  expect(document.activeElement).toBe(button(1, "Cancel"));
  expect(api.removeAccount).not.toHaveBeenCalled();
  button(1, "Sign out").click();
  expect(api.removeAccount).toHaveBeenCalledExactlyOnceWith(2);
  expect(questions()).toEqual([]);
  expect(rows()[1].contains(document.activeElement)).toBe(true);
  send({ accounts: [account(1), account(3)] });
  expect(document.activeElement).toBe(rows()[1]);
  expect(rows()[1].textContent).toContain("Tester3");
});

test("nothing is hidden while it has the focus", () => {
  // A browser takes the focus from it then, and that would close the question.
  const { button, element, send } = mounted({ accounts: [account(1, { needsLogin: true })] });
  openCategory("Accounts");
  const left: boolean[] = [];
  element.addEventListener("focusout", ({ target }) => {
    left.push((target as HTMLElement).closest("[hidden]") !== null);
  });
  button(0, "Sign out").focus();
  button(0, "Sign out").click();
  button(0, "Cancel").click();
  button(0, "Log in again").focus();
  send({ accounts: [account(1)] });
  expect(left).toEqual([false, false, false, false]);
});

test("Cancel and Escape close the question and go back to Sign out", () => {
  const { button, questions } = mounted();
  openCategory("Accounts");
  for (const cancel of [() => button(0, "Cancel").click(), () => press("Escape")]) {
    button(0, "Sign out").click();
    cancel();
    expect(questions()).toEqual([]);
    expect(document.activeElement).toBe(button(0, "Sign out"));
  }
  expect(api.removeAccount).not.toHaveBeenCalled();
});

test("leaving the row closes the question, but not leaving the window", () => {
  const { button, questions, outside, rows } = mounted();
  openCategory("Accounts");
  button(0, "Sign out").click();
  button(0, "Sign out").focus();
  rows()[0].focus();
  expect(questions()).toHaveLength(1);
  const hasFocus = vi.spyOn(document, "hasFocus").mockReturnValue(false);
  button(0, "Cancel").focus();
  button(0, "Cancel").blur();
  expect(questions()).toHaveLength(1);
  hasFocus.mockReturnValue(true);
  button(0, "Cancel").focus();
  outside.focus();
  expect(questions()).toEqual([]);
  expect(document.activeElement).toBe(outside);
});

test("only one question is open at a time", () => {
  const { button, questions } = mounted();
  openCategory("Accounts");
  button(0, "Sign out").click();
  button(2, "Sign out").click();
  expect(questions()).toEqual(["Sign out Tester3 and take it off the list?"]);
  expect(document.activeElement).toBe(button(2, "Cancel"));
});

test("a double-click neither removes nor asks again", () => {
  const { button, questions } = mounted();
  openCategory("Accounts");
  mouse(button(0, "Sign out"));
  mouse(button(0, "Cancel"), 2);
  expect(questions()).toHaveLength(1);
  mouse(button(0, "Sign out"));
  mouse(button(0, "Sign out"), 2);
  expect(questions()).toEqual([]);
  expect(api.removeAccount).toHaveBeenCalledOnce();
});

test("a double-click on the Sign out in the question doesn't open the login window", () => {
  const { button } = mounted({ accounts: [account(1, { needsLogin: true })] });
  openCategory("Accounts");
  mouse(button(0, "Sign out"));
  mouse(button(0, "Sign out"));
  expect(api.removeAccount).toHaveBeenCalledOnce();
  // It is there again, under the pointer.
  mouse(button(0, "Log in again"), 2);
  expect(api.addAccount).not.toHaveBeenCalled();
  mouse(button(0, "Log in again"));
  expect(api.addAccount).toHaveBeenCalledOnce();
});

test("a held Enter neither opens nor closes the question again", () => {
  const { button } = mounted();
  openCategory("Accounts");
  /** Whether the browser would click. */
  const clicks = (repeat: boolean) =>
    document.activeElement!.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Enter", repeat, bubbles: true, cancelable: true }),
    );
  button(0, "Sign out").focus();
  expect(clicks(false)).toBe(true);
  expect(clicks(true)).toBe(false);
  button(0, "Sign out").click();
  expect(document.activeElement).toBe(button(0, "Cancel"));
  expect(clicks(true)).toBe(false);
  expect(clicks(false)).toBe(true);
});

test("a state from Rust keeps the question, the focus and the rows", () => {
  const { button, questions, rows, send, options } = mounted();
  openCategory("Accounts");
  button(1, "Sign out").click();
  const before = rows();
  send({ accounts: [account(1), account(2, { displayName: "Renamed" }), account(3), account(4)], autostart: true });
  expect(rows().slice(0, 3)).toEqual(before);
  expect(questions()).toEqual(["Sign out Renamed and take it off the list?"]);
  expect(document.activeElement).toBe(button(1, "Cancel"));
  send({ accounts: [account(2), account(1)] });
  expect(questions()).toHaveLength(1);
  expect(document.activeElement).toBe(button(0, "Cancel"));
  const option = options("Theme")[0];
  option.focus();
  send({ settings: { theme: "light" } });
  expect(options("Theme")[0]).toBe(option);
});

test("if the last account goes, the focus goes to Add account", () => {
  const { button, send, element } = mounted({ accounts: [account(1)] });
  openCategory("Accounts");
  button(0, "Sign out").click();
  send({ accounts: [] });
  expect(document.activeElement).toBe(element.querySelector(".add"));
  expect(element.textContent).toContain("0/50");
});

test("a held Enter that removed the last account doesn't open the login window", () => {
  const { button, send, element } = mounted({ accounts: [account(1)] });
  openCategory("Accounts");
  button(0, "Sign out").click();
  button(0, "Sign out").click();
  send({ accounts: [] });
  const add = element.querySelector(".add")!;
  expect(document.activeElement).toBe(add);
  /** Whether the browser would click. */
  const clicks = (init: KeyboardEventInit) =>
    add.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init }));
  expect(clicks({ key: "Enter", repeat: true })).toBe(false);
  expect(clicks({ key: "Enter" })).toBe(true);
  expect(clicks({ key: "Tab", repeat: true })).toBe(true);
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
  openCategory("Look");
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
  openCategory("Look");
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
  openCategory("Look");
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
  openCategory("Look");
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
  openCategory("Look");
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
  openCategory("Performance");
  expect(document.getElementById(ram.getAttribute("aria-labelledby")!)!.textContent).toBe("RAM limit");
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

test("rejoining after an idle kick is off until it is switched on", () => {
  const { onOff, isOn } = mounted();
  const REJOIN = "Rejoin after an idle kick";
  expect(isOn(REJOIN)).toBe(false);
  onOff(REJOIN).click();
  expect(chosen.rejoin).toBe(true);
  expect(isOn(REJOIN)).toBe(true);
});
