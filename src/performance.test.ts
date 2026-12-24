import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { performancePage, sorted, totalOf } from "./performance";
import { load, type Account, type Running, type Usage } from "./state";

vi.mock("./state", () => ({ load: vi.fn() }));

const MB = 1024 * 1024;
const account = (userId: number): Account => ({
  userId,
  name: `tester${userId}`,
  displayName: `Tester${userId}`,
  avatarUrl: null,
  needsLogin: false,
});
const accounts = [account(1), account(2), account(3)];
const one = (userId: number, phase: Running["phase"] = "inGame"): Running => ({
  userId,
  placeId: 1818,
  gameId: null,
  gameName: null,
  phase,
  message: null,
  sinceMs: 0,
  hidden: true,
});
const usage = (userId: number, over: Partial<Usage> = {}): Usage => ({
  userId,
  cpu: 1,
  ram: 100 * userId * MB,
  reserved: 0,
  gpu: 0,
  vram: 50 * MB,
  ...over,
});
const answer = (...accounts: Usage[]) =>
  vi.mocked(load).mockResolvedValue({ accounts, totalCpu: 0, totalRam: 0, roomFor: 9 });

beforeEach(() => {
  vi.useFakeTimers();
  vi.mocked(load).mockReset();
  answer(usage(1, { cpu: 5 }), usage(2, { cpu: 2 }));
});

let close = () => {};
afterEach(() => {
  close();
  vi.useRealTimers();
});

const settled = () => vi.advanceTimersByTimeAsync(0);

function mounted(running = [one(1), one(2), one(3, "starting")]) {
  const details = document.createElement("aside");
  details.tabIndex = -1;
  const openDetails = vi.fn((_: number) => details);
  const page = performancePage(openDetails);
  close = () => page.setVisible(false);
  document.body.replaceChildren(page.element, details);
  const send = (running: Running[]) => page.show({ running, accounts });
  send(running);
  const texts = (selector: string) => [...page.element.querySelectorAll(selector)].map((one) => one.textContent);
  return {
    ...page,
    send,
    details,
    openDetails,
    texts,
    names: () => texts("tbody .name"),
    row: (at: number) => page.element.querySelectorAll<HTMLElement>("tbody tr")[at],
    head: (name: string) =>
      [...page.element.querySelectorAll<HTMLElement>("thead button")].find((one) => one.textContent === name)!,
  };
}

test("all accounts together are on top, and each of them below", async () => {
  const { setVisible, texts, names } = mounted();
  setVisible(true);
  await settled();
  expect(texts(".stats b")).toEqual(["7.0 %", "300 MB", "0 %", "100 MB"]);
  expect(texts(".hd p")).toEqual(["2 accounts, 8 more fit"]);
  // The most memory first. One that has no Roblox yet comes last.
  expect(names()).toEqual(["Tester2", "Tester1", "Tester3"]);
  expect(texts("tbody tr:last-child td")).toEqual(["–", "–", "–", "–"]);
});

test("a click on a column sorts, a second one the other way round", async () => {
  const { setVisible, names, head, element } = mounted();
  setVisible(true);
  await settled();
  head("CPU").click();
  expect(names()).toEqual(["Tester1", "Tester2", "Tester3"]);
  head("CPU").click();
  expect(names()).toEqual(["Tester2", "Tester1", "Tester3"]);
  expect(element.querySelector("[aria-sort]")!.getAttribute("aria-sort")).toBe("ascending");
  head("Account").click();
  expect(names()).toEqual(["Tester1", "Tester2", "Tester3"]);
});

test("a click on an account opens its details once, and the focus can come back", async () => {
  const { setVisible, row, openDetails, details, focusOn } = mounted();
  setVisible(true);
  await settled();
  row(0).querySelector("button")!.click();
  expect(openDetails).toHaveBeenCalledExactlyOnceWith(2);
  expect(document.activeElement).toBe(details);
  row(1).querySelector<HTMLElement>("td")!.click();
  expect(openDetails).toHaveBeenLastCalledWith(1);
  focusOn(1);
  expect(row(1).contains(document.activeElement)).toBe(true);
});

test("opening the details never scrolls the page", async () => {
  const { setVisible, row, details } = mounted();
  setVisible(true);
  await settled();
  // The panel is still outside of the window then, and the browser would go there.
  const focus = vi.spyOn(details, "focus");
  row(0).click();
  expect(focus).toHaveBeenCalledExactlyOnceWith({ preventScroll: true });
});

test("the focus stays with its account when the order changes, and isn't lost when it goes", async () => {
  const { setVisible, row, names, send, head } = mounted();
  setVisible(true);
  await settled();
  row(1).querySelector("button")!.focus();
  answer(usage(1, { ram: 900 * MB }), usage(2));
  await vi.advanceTimersByTimeAsync(1000);
  expect(names()[0]).toBe("Tester1");
  expect(row(0).contains(document.activeElement)).toBe(true);
  send([one(2)]);
  expect(document.activeElement!.textContent).toBe("Performance");
  head("CPU").focus();
  send([]);
  expect(document.activeElement!.textContent).toBe("Performance");
});

test("it measures only while somebody can see it and something runs", async () => {
  const { setVisible, send, texts } = mounted([]);
  setVisible(true);
  await vi.advanceTimersByTimeAsync(3000);
  expect(load).not.toHaveBeenCalled();
  send([one(1)]);
  await vi.advanceTimersByTimeAsync(2000);
  expect(load).toHaveBeenCalledTimes(3);
  send([]);
  await vi.advanceTimersByTimeAsync(3000);
  expect(load).toHaveBeenCalledTimes(3);
  expect(texts(".hd p")).toEqual([""]);
  setVisible(false);
});

test("sums leave out what is unknown, and a share is never above 100 %", () => {
  const many = [usage(1, { cpu: 70, gpu: null, vram: null }), usage(2, { cpu: 60, gpu: 3, vram: null })];
  expect(totalOf(many)).toEqual({ cpu: 100, ram: 300 * MB, gpu: 3, vram: null });
  expect(totalOf([])).toEqual({ cpu: null, ram: null, gpu: null, vram: null });
});

test("the same values are in the order of the names", () => {
  const lines = [3, 1, 2].map((userId) => ({ userId, name: `T${userId}`, usage: usage(userId, { ram: 5 }) }));
  expect(sorted(lines, "ram", true).map(({ userId }) => userId)).toEqual([1, 2, 3]);
});
