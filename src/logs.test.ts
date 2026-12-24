import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { takeSettings } from "./current-settings";
import { logsPanel } from "./logs";
import { examples } from "./state.example";
import { logs, type Account, type LogLine, type Running } from "./state";

vi.mock("./state", () => ({ logs: vi.fn() }));

const [{ settings }] = examples;
const accounts: Account[] = [1, 2].map((userId) => ({
  userId,
  name: `tester${userId}`,
  displayName: `Tester${userId}`,
  avatarUrl: null,
  needsLogin: false,
}));
const one = (userId: number): Running => ({
  userId,
  placeId: 1818,
  gameId: null,
  gameName: "Crossroads",
  phase: "inGame",
  message: null,
  sinceMs: 0,
  hidden: true,
});
const line = (text: string, over: Partial<LogLine> = {}): LogLine => ({
  time: new Date(2026, 11, 24, 9, 5, 7).toISOString(),
  kind: "print",
  text,
  ...over,
});
/** What Rust answers. `at` stands for how far it has read. */
const answer = (at: number, fresh: boolean, ...lines: LogLine[]) => ({
  progress: { log: "a.log", at },
  fresh,
  lines,
});

beforeEach(() => {
  vi.useFakeTimers();
  vi.mocked(logs).mockReset().mockResolvedValue(answer(1, false));
  takeSettings({ ...settings, developerMode: true });
});

let close = () => {};
afterEach(() => {
  close();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const settled = () => vi.advanceTimersByTimeAsync(0);

function mounted() {
  const focusOn = vi.fn();
  const panel = logsPanel(focusOn);
  close = panel.close;
  document.body.replaceChildren(panel.element);
  const send = (running: Running[], streamerMode = false) => panel.show({ running, accounts }, streamerMode);
  send([one(1), one(2)]);
  const $ = (selector: string) => panel.element.querySelector<HTMLElement>(selector)!;
  const rows = () => [...panel.element.querySelectorAll<HTMLElement>(".log p")];
  return {
    ...panel,
    focusOn,
    send,
    rows,
    texts: () => rows().map((row) => row.querySelector("span")!.textContent),
    list: $(".log"),
    empty: () => !$(".none").hidden,
    copy: $(".cp"),
    choose: (name: string) =>
      [...panel.element.querySelectorAll<HTMLElement>("[role=radio]")].find((one) => one.textContent === name)!.click(),
    isOpen: () => panel.element.hasAttribute("data-open"),
  };
}

test("new lines come below, with the time and what they are", async () => {
  vi.mocked(logs)
    .mockResolvedValueOnce(answer(5, true, line("Joined", { kind: "event" }), line("Broken", { kind: "error" })))
    .mockResolvedValueOnce(answer(9, false, line("at line 41", { time: null, kind: "error" })));
  const { open, texts, rows, isOpen } = mounted();
  open(1);
  await settled();
  expect(isOpen()).toBe(true);
  expect(texts()).toEqual(["Joined", "Broken"]);
  expect(rows()[0].querySelector("time")!.textContent).toBe("09:05:07");
  expect(rows()[1].dataset.kind).toBe("error");
  await vi.advanceTimersByTimeAsync(1000);
  expect(texts()).toEqual(["Joined", "Broken", "at line 41"]);
  expect(rows()[2].querySelector("time")!.textContent).toBe("");
  expect(vi.mocked(logs).mock.calls).toEqual([
    [1, null, false],
    [1, { log: "a.log", at: 5 }, false],
  ]);
});

test("a line stays text", async () => {
  vi.mocked(logs).mockResolvedValueOnce(answer(5, true, line("<img src=x onerror=alert(1)>")));
  const { open, texts, list } = mounted();
  open(1);
  await settled();
  expect(texts()).toEqual(["<img src=x onerror=alert(1)>"]);
  expect(list.querySelector("img")).toBeNull();
});

test("fresh lines take the place of the old ones, and without a log the old ones stay", async () => {
  vi.mocked(logs).mockResolvedValueOnce(answer(5, true, line("before")));
  const { open, texts } = mounted();
  open(1);
  await settled();
  vi.mocked(logs).mockResolvedValueOnce(null);
  await vi.advanceTimersByTimeAsync(1000);
  expect(texts()).toEqual(["before"]);
  vi.mocked(logs).mockResolvedValueOnce(answer(2, true, line("after a restart")));
  await vi.advanceTimersByTimeAsync(1000);
  expect(texts()).toEqual(["after a restart"]);
});

test("it says that there is nothing only once it knows", async () => {
  const { open, empty } = mounted();
  open(1);
  expect(empty()).toBe(false);
  await settled();
  expect(empty()).toBe(true);
  vi.mocked(logs).mockResolvedValueOnce(answer(2, false, line("Hello")));
  await vi.advanceTimersByTimeAsync(1000);
  expect(empty()).toBe(false);
});

test("Everything starts anew, and a late answer from before is dropped", async () => {
  let late = (_: Awaited<ReturnType<typeof logs>>) => {};
  vi.mocked(logs).mockReturnValueOnce(new Promise((done) => (late = done)));
  vi.mocked(logs).mockResolvedValueOnce(answer(9, true, line("[Graphics] Vulkan", { kind: "other" })));
  const { open, choose, texts } = mounted();
  open(1);
  choose("Everything");
  late(answer(5, true, line("from the game")));
  await settled();
  expect(texts()).toEqual(["[Graphics] Vulkan"]);
  expect(vi.mocked(logs).mock.lastCall).toEqual([1, null, true]);
});

test("the lines of one account never show for another", async () => {
  let late = (_: Awaited<ReturnType<typeof logs>>) => {};
  vi.mocked(logs).mockReturnValueOnce(new Promise((done) => (late = done)));
  vi.mocked(logs).mockResolvedValueOnce(answer(9, true, line("second")));
  const { open, texts } = mounted();
  open(1);
  open(2);
  late(answer(5, true, line("first")));
  await settled();
  expect(texts()).toEqual(["second"]);
  expect(vi.mocked(logs).mock.lastCall).toEqual([2, null, false]);
});

test("only the last 1000 lines are kept", async () => {
  const many = Array.from({ length: 1000 }, (_, i) => line(`line ${i}`));
  vi.mocked(logs).mockResolvedValueOnce(answer(5, true, ...many)).mockResolvedValueOnce(answer(6, false, line("new")));
  const { open, texts } = mounted();
  open(1);
  await vi.advanceTimersByTimeAsync(1000);
  expect(texts()).toHaveLength(1000);
  expect(texts()[0]).toBe("line 1");
  expect(texts()[999]).toBe("new");
});

test("it stays at the end, unless the person has scrolled up", async () => {
  vi.mocked(logs).mockResolvedValue(answer(5, false, line("x")));
  const { open, list } = mounted();
  Object.defineProperties(list, { scrollHeight: { value: 500 }, clientHeight: { value: 100 } });
  list.scrollTop = 400;
  open(1);
  await settled();
  expect(list.scrollTop).toBe(500);
  list.scrollTop = 100;
  await vi.advanceTimersByTimeAsync(1000);
  expect(list.scrollTop).toBe(100);
});

test("Copy takes all lines", async () => {
  const writeText = vi.fn().mockResolvedValue(undefined);
  vi.stubGlobal("navigator", { clipboard: { writeText } });
  vi.mocked(logs).mockResolvedValueOnce(answer(5, true, line("one"), line("two", { time: null })));
  const { open, copy } = mounted();
  open(1);
  expect(copy.getAttribute("aria-disabled")).toBe("true");
  await settled();
  copy.click();
  expect(writeText).toHaveBeenCalledExactlyOnceWith("09:05:07 one\n         two");
});

test("it closes with developer mode and with the account, and then reads no more", async () => {
  const { open, send, isOpen, focusOn } = mounted();
  open(1).focus();
  await settled();
  takeSettings({ ...settings, developerMode: false });
  expect(isOpen()).toBe(false);
  expect(focusOn).toHaveBeenCalledWith(1);
  takeSettings({ ...settings, developerMode: true });
  open(1);
  await settled();
  send([one(2)]);
  expect(isOpen()).toBe(false);
  const { length } = vi.mocked(logs).mock.calls;
  await vi.advanceTimersByTimeAsync(3000);
  expect(vi.mocked(logs).mock.calls).toHaveLength(length);
});

test("switching streamer mode reads all lines again, as the names are in them", async () => {
  vi.mocked(logs).mockResolvedValueOnce(answer(5, true, line("Tester1 joined")));
  const { open, send, texts } = mounted();
  open(1);
  await settled();
  vi.mocked(logs).mockResolvedValueOnce(answer(5, true, line("T... joined")));
  send([one(1)], true);
  expect(texts()).toEqual([]);
  await settled();
  expect(texts()).toEqual(["T... joined"]);
  expect(vi.mocked(logs).mock.lastCall).toEqual([1, null, false]);
});
