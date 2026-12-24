import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { detailsPanel } from "./details";
import type { Entry } from "./menu";
import { setWindowSeen } from "./seen";
import { drawing } from "./stat";
import { details, load, type Account, type Load, type Running, type Usage } from "./state";

vi.mock("./state", () => ({ details: vi.fn(), load: vi.fn() }));

const NOW = 1_766_500_000_000;
const MB = 1024 * 1024;
const GAME = "7f3a19c2-58e1-4b0e-8a57-000000000001";

const accounts: Account[] = [1, 2].map((userId) => ({
  userId,
  name: `tester${userId}`,
  displayName: `Tester${userId}`,
  avatarUrl: null,
  needsLogin: false,
}));
const one = (userId: number, over: Partial<Running> = {}): Running => ({
  userId,
  placeId: 1818,
  gameId: GAME,
  gameName: "Crossroads",
  phase: "inGame",
  message: null,
  sinceMs: NOW - 726_000,
  hidden: true,
  ...over,
});
const usage = (userId: number, over: Partial<Usage> = {}): Usage => ({
  userId,
  cpu: 1.2,
  ram: 327 * MB,
  reserved: 1501 * MB,
  gpu: 0,
  vram: 7 * MB,
  ...over,
});
const answer = (...accounts: Usage[]): Load => ({ accounts, totalCpu: 0, totalRam: 0, roomFor: 9 });

let actions: Record<"window" | "rejoin" | "close", Entry>;

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  vi.mocked(load).mockReset().mockResolvedValue(answer(usage(1), usage(2, { cpu: 40 })));
  vi.mocked(details).mockReset().mockResolvedValue({ pid: 4120, window: { width: 1920, height: 1032 } });
  const entry = (label: string): Entry => ({ icon: "x", label, isOff: false, act: vi.fn() });
  actions = { window: entry("Hide window"), rejoin: entry("Rejoin server"), close: entry("Close Roblox") };
});

let opened: { close: () => void }[] = [];

afterEach(() => {
  // They would go on asking.
  for (const panel of opened) panel.close();
  opened = [];
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const escape = (at: Element) =>
  at.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
const settled = () => vi.advanceTimersByTimeAsync(0);

function mounted(running: Running[] = [one(1), one(2)]) {
  const home = { actions: vi.fn((_: number) => actions), focusOn: vi.fn() };
  const panel = detailsPanel(home);
  opened.push(panel);
  const outside = document.createElement("button");
  document.body.replaceChildren(outside, panel.element);
  const send = (running: Running[]) => panel.show({ running, accounts });
  send(running);
  const $ = (selector: string) => panel.element.querySelector<HTMLElement>(selector)!;
  const labels = () => [...panel.element.querySelectorAll("dt")];
  return {
    ...panel,
    home,
    outside,
    send,
    isOpen: () => panel.element.hasAttribute("data-open"),
    head: () => [$("h3").textContent, $(".h p").textContent],
    stats: () => [...panel.element.querySelectorAll(".stats b")].map((text) => text.textContent),
    lines: () => [...panel.element.querySelectorAll(".stats path")].map((path) => path.getAttribute("d")!),
    row: (label: string) =>
      labels().find(({ textContent }) => textContent === label)!.nextElementSibling as HTMLElement,
    buttons: () => [...panel.element.querySelectorAll<HTMLElement>(".acts button")],
    cross: $(".x"),
  };
}

test("it shows what the account uses and where it is", async () => {
  const panel = mounted();
  expect(panel.isOpen()).toBe(false);
  expect(panel.element.hasAttribute("inert")).toBe(true);
  panel.open(1).focus();
  await settled();
  expect(panel.isOpen()).toBe(true);
  expect(document.activeElement).toBe(panel.element);
  expect(panel.head()).toEqual(["Tester1", "In Crossroads"]);
  expect(panel.stats()).toEqual(["1.2 %", "327 MB", "0 %", "7 MB"]);
  const rows = ["In this server", "Place ID", "Game ID", "Window", "Process ID", "Reserved memory"];
  expect(rows.map((label) => panel.row(label).textContent)).toEqual([
    "12:06",
    "1818",
    GAME,
    "Hidden, 1920 × 1032",
    "4120",
    "1.5 GB",
  ]);
  expect(details).toHaveBeenCalledWith(1);
});

test("nothing is claimed before the first answer, and unknown values say so", async () => {
  const panel = mounted();
  vi.mocked(load).mockResolvedValue(answer(usage(1, { gpu: null, vram: null })));
  vi.mocked(details).mockResolvedValue({ pid: 4120, window: null });
  panel.open(1);
  expect(panel.stats()).toEqual(["", "", "", ""]);
  expect(panel.row("Process ID").textContent).toBe("");
  await settled();
  expect(panel.stats()).toEqual(["1.2 %", "327 MB", "Not available", "Not available"]);
  expect(panel.row("Window").textContent).toBe("Not available");
  // Its Roblox isn't open anymore.
  vi.mocked(load).mockResolvedValue(answer());
  vi.mocked(details).mockResolvedValue(null);
  await vi.advanceTimersByTimeAsync(1000);
  expect(panel.stats()).toEqual(Array(4).fill("Not available"));
  expect(panel.row("Process ID").textContent).toBe("Not available");
  expect(panel.row("Reserved memory").textContent).toBe("Not available");
});

test("it measures once per second, only while it is open and the window can be seen", async () => {
  const panel = mounted();
  await vi.advanceTimersByTimeAsync(5000);
  expect(load).not.toHaveBeenCalled();
  panel.open(1);
  await vi.advanceTimersByTimeAsync(3000);
  expect(load).toHaveBeenCalledTimes(4);
  expect(panel.row("In this server").textContent).toBe("12:14");

  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
  document.dispatchEvent(new Event("visibilitychange"));
  await vi.advanceTimersByTimeAsync(5000);
  expect(load).toHaveBeenCalledTimes(4);
  hidden.mockReturnValue(false);
  document.dispatchEvent(new Event("visibilitychange"));
  await settled();
  expect(load).toHaveBeenCalledTimes(5);

  panel.close();
  await vi.advanceTimersByTimeAsync(5000);
  expect(load).toHaveBeenCalledTimes(5);
});

test("a slow answer is waited for, and one that fails is no end", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const panel = mounted();
  let done = (_: Load) => {};
  vi.mocked(load).mockReturnValue(new Promise((resolve) => (done = resolve)));
  panel.open(1);
  await vi.advanceTimersByTimeAsync(5000);
  expect(load).toHaveBeenCalledTimes(1);
  vi.mocked(load).mockRejectedValue("no answer");
  done(answer(usage(1)));
  await settled();
  expect(panel.stats()[0]).toBe("1.2 %");
  await settled();
  expect(load).toHaveBeenCalledTimes(2);
  vi.mocked(load).mockResolvedValue(answer(usage(1, { cpu: 3 })));
  await vi.advanceTimersByTimeAsync(1000);
  expect(panel.stats()[0]).toBe("3.0 %");
});

test("an answer for one account never shows for another", async () => {
  const panel = mounted();
  let done = (_: Load) => {};
  vi.mocked(load).mockReturnValueOnce(new Promise((resolve) => (done = resolve)));
  panel.open(1);
  panel.open(2);
  expect(panel.head()[0]).toBe("Tester2");
  done(answer(usage(1), usage(2, { cpu: 40 })));
  await settled();
  expect(details).toHaveBeenLastCalledWith(2);
  expect(panel.stats()[0]).toBe("40 %");
  // Its line begins anew.
  expect(panel.lines()[0]).not.toContain("L");
});

test("the line keeps the last 60 values, the newest on the right", () => {
  expect(drawing([], 4)).toBe("");
  expect(drawing([0], 4)).toBe("M100 29");
  expect(drawing([2, 4], 4)).toBe("M98.31 15L100 1");
  // Higher than usual: the rest gets lower.
  expect(drawing([4, 8], 4)).toBe("M98.31 15L100 1");
  expect(drawing([4, null, 4], 4)).toBe("M96.61 1M100 1");
  const full = drawing(Array(60).fill(1), 4);
  expect(full.startsWith("M0 ")).toBe(true);
});

test("after a minute the oldest values go", async () => {
  const panel = mounted();
  panel.open(1);
  await vi.advanceTimersByTimeAsync(90_000);
  expect(panel.lines()[0].match(/[ML]/g)).toHaveLength(60);
});

test("the cross and Escape close it, and the focus goes back", async () => {
  const panel = mounted();
  panel.open(1).focus();
  panel.cross.focus();
  panel.cross.click();
  expect(panel.isOpen()).toBe(false);
  expect(panel.element.hasAttribute("inert")).toBe(true);
  expect(panel.home.focusOn).toHaveBeenLastCalledWith(1);
  panel.open(2).focus();
  escape(panel.element);
  expect(panel.isOpen()).toBe(false);
  expect(panel.home.focusOn).toHaveBeenLastCalledWith(2);
});

test("when the account is gone it closes, and leaves a focus outside alone", () => {
  const panel = mounted();
  panel.open(1);
  panel.outside.focus();
  panel.send([one(2)]);
  expect(panel.isOpen()).toBe(false);
  expect(panel.home.focusOn).not.toHaveBeenCalled();
  // Still there while it slides out.
  expect(panel.head()[0]).toBe("Tester1");
});

test("its buttons do the same as the menu", async () => {
  const panel = mounted([one(1), one(2, { hidden: false })]);
  panel.open(1);
  expect(panel.buttons().map((button) => button.textContent)).toEqual(["Show", "Rejoin", "Close Roblox"]);
  for (const button of panel.buttons()) button.click();
  for (const { act } of Object.values(actions)) expect(act).toHaveBeenCalledOnce();
  expect(panel.home.actions).toHaveBeenLastCalledWith(1);

  actions.rejoin.isOff = true;
  panel.open(2);
  expect(panel.buttons()[0].textContent).toBe("Hide");
  expect(panel.buttons()[1].getAttribute("aria-disabled")).toBe("true");
  panel.buttons()[1].click();
  expect(actions.rejoin.act).toHaveBeenCalledOnce();
});

test("the line under the name says what is going on", () => {
  const panel = mounted();
  panel.open(1);
  const line = (over: Partial<Running>) => {
    panel.send([one(1, over)]);
    return panel.head()[1];
  };
  expect(line({ gameName: null })).toBe("In place 1818");
  expect(line({ phase: "joining" })).toBe("Joining Crossroads");
  expect(line({ phase: "inApp" })).toBe("Open, in no game");
  expect(panel.row("In no game for").textContent).toBe("12:06");
  expect(panel.row("Place ID").textContent).toBe("Not available");
  expect(line({ phase: "disconnected", message: "The server has shut down" })).toBe(
    "Disconnected: The server has shut down",
  );
  expect(panel.element.hasAttribute("data-warn")).toBe(false);
  expect(line({ phase: "kicked" })).toBe("Kicked for idling");
  expect(panel.element.hasAttribute("data-warn")).toBe(true);
  expect(panel.row("In this server").textContent).toBe("Not available");
});

test("the IDs can be copied", async () => {
  const writeText = vi.fn().mockResolvedValue(undefined);
  vi.stubGlobal("navigator", { clipboard: { writeText } });
  const panel = mounted();
  panel.open(1);
  panel.row("Game ID").querySelector("button")!.click();
  await settled();
  expect(writeText).toHaveBeenLastCalledWith(GAME);
  expect(panel.element.querySelector("[role=status]")!.textContent).toBe("Game ID copied");
  vi.unstubAllGlobals();
});

test("for another account it asks at once", async () => {
  const panel = mounted();
  panel.open(1);
  await vi.advanceTimersByTimeAsync(100);
  panel.open(2);
  expect(panel.stats()[0]).toBe("");
  await settled();
  expect(panel.stats()[0]).toBe("40 %");
  // And then once per second as before, not twice.
  await vi.advanceTimersByTimeAsync(3000);
  expect(load).toHaveBeenCalledTimes(5);
});

test("Escape closes it from anywhere, but first what is open above", () => {
  const panel = mounted();
  panel.open(1);
  panel.outside.focus();
  const menu = document.createElement("div");
  menu.className = "menu";
  menu.dataset.state = "open";
  document.body.append(menu);
  escape(panel.outside);
  expect(panel.isOpen()).toBe(true);
  menu.dataset.state = "closed";
  escape(panel.outside);
  expect(panel.isOpen()).toBe(false);
  // The person is somewhere else already.
  expect(panel.home.focusOn).not.toHaveBeenCalled();
});

test("it doesn't measure while the window is in the tray", async () => {
  const panel = mounted();
  panel.open(1);
  await settled();
  setWindowSeen(false);
  await vi.advanceTimersByTimeAsync(5000);
  expect(load).toHaveBeenCalledTimes(1);
  setWindowSeen(true);
  await settled();
  expect(load).toHaveBeenCalledTimes(2);
});
