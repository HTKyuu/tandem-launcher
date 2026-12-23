import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { clock, groups, homePage } from "./home";
import { notices } from "./notices";
import { closeRunning, load, rejoin, setHidden, type Account, type Load, type Running } from "./state";

vi.mock("./state", () => ({ closeRunning: vi.fn(), load: vi.fn(), rejoin: vi.fn(), setHidden: vi.fn() }));

const NOW = 1_766_500_000_000;
const [X, Y] = ["0a1b2c3d-x", "0a1b2c3d-y"];

const account = (userId: number, over: Partial<Account> = {}): Account => ({
  userId,
  name: `tester${userId}`,
  displayName: `Tester${userId}`,
  avatarUrl: null,
  needsLogin: false,
  ...over,
});

/** In the game 1818 since `userId` seconds before `NOW`. */
const one = (userId: number, over: Partial<Running> = {}): Running => ({
  userId,
  placeId: 1818,
  gameId: null,
  gameName: "Crossroads",
  phase: "inGame",
  message: null,
  sinceMs: NOW - userId * 1000,
  hidden: false,
  ...over,
});
const starting = (userId: number, over: Partial<Running> = {}) =>
  one(userId, { phase: "starting", ...over });
const failed = (userId: number, over: Partial<Running> = {}) =>
  one(userId, {
    phase: "failed",
    gameId: X,
    message: `Tester${userId} couldn't join the game.`,
    ...over,
  });
/** Its log never said that it joins, so there is no game ID. */
const unheard = (userId: number) =>
  failed(userId, {
    gameId: null,
    message: `Tester${userId} hasn't joined yet. Check its Roblox window.`,
  });
const kicked = (userId: number, over: Partial<Running> = {}) =>
  one(userId, { phase: "kicked", gameId: X, ...over });
const disconnected = (userId: number, over: Partial<Running> = {}) =>
  one(userId, { phase: "disconnected", gameId: X, ...over });
const inApp = (userId: number) => one(userId, { phase: "inApp" });

const users = (list: ReturnType<typeof groups>) =>
  list.map((group) => group.running.map((running) => running.userId));

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  for (const command of [closeRunning, rejoin, setHidden]) {
    vi.mocked(command).mockReset().mockResolvedValue();
  }
  // Without an answer there is no timer for the next question.
  vi.mocked(load).mockReset().mockReturnValue(new Promise(() => {}));
  // jsdom has no layout.
  Element.prototype.scrollTo = vi.fn();
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

/** Home in a page, with something outside of it. */
function mounted(running: Running[] = []) {
  const openDetails = vi.fn();
  const home = homePage(openDetails);
  const outside = document.createElement("button");
  document.body.replaceChildren(home.element, outside, notices);
  const accounts = [1, 2, 3, 4, 5].map((userId) => account(userId));
  const send = (running: Running[], list = accounts) =>
    home.show({ running: structuredClone(running), accounts: list });
  home.setVisible(true);
  send(running);

  const texts = (selector: string, inside: ParentNode = home.element) =>
    [...inside.querySelectorAll(selector)].map((element) => element.textContent);
  const cards = () => [...home.element.querySelectorAll<HTMLElement>(".srv:not([data-out])")];
  const row = (userId: number) =>
    [...home.element.querySelectorAll<HTMLElement>(".srv:not([data-out]) li:not([data-out])")].find(
      (row) => row.querySelector(".name")!.textContent === `Tester${userId}`,
    )!;
  const list = home.element.querySelector<HTMLElement>("[role=menu]")!;
  const items = () => [...list.querySelectorAll<HTMLElement>("[role=menuitem]")];
  const open = async (button: HTMLElement) => {
    button.focus();
    // A second click would close it.
    if (button.getAttribute("aria-expanded") !== "true") button.click();
    await settled();
  };
  const dots = (userId: number) => row(userId).querySelector<HTMLElement>("[aria-haspopup=menu]")!;
  const cardDots = (card = 0) => cards()[card].querySelector<HTMLElement>(".h [aria-haspopup=menu]")!;
  return {
    ...home,
    openDetails,
    outside,
    list,
    dots,
    cardDots,
    open,
    isOpen: () => !list.hidden,
    entries: () => items().map((item) => item.textContent),
    /** The entries of the menu that can be chosen. */
    on: () => items().filter((item) => !isOff(item)).map((item) => item.textContent),
    /** Opens the menu of this button and clicks this entry. */
    choose: async (button: HTMLElement, label: string) => {
      await open(button);
      items().find((item) => item.textContent === label)!.click();
      await settled();
    },
    send,
    cards,
    row,
    texts,
    /** The heading and the line below it. */
    heads: () => cards().map((card) => texts(".h .name", card)),
    copies: (card = 0) => [...cards()[card].querySelectorAll<HTMLElement>(".cp")],
    status: (userId: number) => row(userId).querySelector("small")!.textContent,
    /** The line under the name. */
    reason: (userId: number) => row(userId).querySelector<HTMLElement>("p")!,
    empty: () => home.element.querySelector<HTMLElement>(".empty")!,
    said: () => home.element.querySelector("[role=status]")!.textContent,
  };
}

const isOff = (button: HTMLElement) => button.getAttribute("aria-disabled") === "true";
/** Lets what waits for an answer or for the next frames go on. */
const settled = () => vi.advanceTimersByTimeAsync(50);

test("same game ID is one group", () => {
  const running = [one(1, { gameId: X }), one(2, { gameId: Y }), one(3, { gameId: X })];
  expect(users(groups(running)).map((list) => list.sort())).toEqual([[1, 3], [2]]);
});

test("same place without game ID stays separate", () => {
  expect(groups([starting(1), starting(2)])).toHaveLength(2);
});

test("clock", () => {
  expect(clock(8_000)).toBe("0:08");
  expect(clock(726_000)).toBe("12:06");
  expect(clock(3_723_000)).toBe("1:02:03");
  expect(clock(8_999)).toBe("0:08");
  // The clock of Windows may have been set back.
  expect(clock(-5_000)).toBe("0:00");
});

test("the longest running account comes first", () => {
  const running = [one(1), one(2, { gameId: X }), one(4), one(3, { gameId: X })];
  expect(users(groups(running))).toEqual([[4], [2, 3], [1]]);
  // Started together: in the order of the list.
  const together = [3, 1, 2].map((userId) => starting(userId, { sinceMs: NOW }));
  expect(users(groups(together))).toEqual([[3], [1], [2]]);
});

test("a group keeps its place", () => {
  const same = { sinceMs: NOW };
  let now = groups([starting(1, same), starting(2, same), starting(3, same)]);
  // Its time begins again when its Roblox opens.
  now = groups([one(1, { sinceMs: NOW + 3000 }), starting(2, same), starting(3, same)], now);
  expect(users(now)).toEqual([[1], [2], [3]]);
  // It gets its game ID.
  now = groups([one(1, same), one(2, { ...same, gameId: X }), starting(3, same)], now);
  expect(users(now)).toEqual([[1], [2], [3]]);
  // Another one comes to its server.
  now = groups([one(1, same), one(2, { ...same, gameId: X }), one(3, { ...same, gameId: X })], now);
  expect(users(now)).toEqual([[1], [2, 3]]);
  // The longest running one leaves it, and a new one starts.
  now = groups([one(3, { ...same, gameId: X }), one(1, same), one(4)], now);
  expect(users(now)).toEqual([[1], [3], [4]]);
});

test("a group that divides stays where its game ID is", () => {
  const before = groups([one(3, { gameId: X }), one(2, { gameId: X }), one(1)]);
  const now = groups([one(3, { gameId: Y }), one(2, { gameId: X }), one(1)], before);
  expect(users(now)).toEqual([[2], [1], [3]]);
  expect(now[0].key).toBe(before[0].key);
  expect(new Set(now.map((group) => group.key)).size).toBe(3);
});

test("the headings say what is going on in plain words", () => {
  const head = (...running: Running[]) => mounted(running).heads()[0];
  expect(head(one(1, { gameId: X }), one(2, { gameId: X }))).toEqual([
    "Crossroads",
    "2 accounts in the same server",
  ]);
  expect(head(one(1))).toEqual(["Crossroads", "1 account"]);
  expect(head(one(1, { phase: "joining", gameId: X }))).toEqual(["Crossroads", "Joining"]);
  expect(head(starting(1, { gameName: null }))).toEqual(["Place 1818", "Starting"]);
  expect(head(starting(1, { placeId: null, gameName: null }))).toEqual(["Roblox", "Starting"]);
  expect(head(inApp(1))).toEqual(["Roblox", "Open, in no game"]);
  expect(head(failed(1))).toEqual(["Crossroads", "Tester1 couldn't join the game."]);
  expect(head(unheard(1))).toEqual([
    "Crossroads",
    "Tester1 hasn't joined yet. Check its Roblox window.",
  ]);
  // One that is on its way there counts, one that couldn't get in doesn't.
  const there = one(1, { gameId: X });
  expect(head(there, one(2, { gameId: X, phase: "joining" }))[1]).toBe("2 accounts in the same server");
  expect(head(there, failed(2, { gameId: X }))[1]).toBe("1 account");
  expect(head(there, kicked(2), disconnected(3))[1]).toBe("1 account");
});

test("the heading says why nobody is in the game anymore", () => {
  const line = (...running: Running[]) => mounted(running).heads()[0][1];
  expect(line(kicked(1), kicked(2))).toBe("Kicked for idling");
  expect(line(kicked(1), disconnected(2, { message: "The server has shut down" }))).toBe(
    "Kicked for idling, The server has shut down",
  );
  expect(line(failed(1), failed(2), kicked(3))).toBe(
    "Tester1 couldn't join the game. Tester2 couldn't join the game. Kicked for idling",
  );
});

test("a row says the time, or what is going on", () => {
  const home = mounted([one(1), one(2, { phase: "joining" }), starting(3), failed(4), inApp(5)]);
  expect([1, 2, 3, 4, 5].map(home.status)).toEqual([
    "0:01",
    "Joining",
    "Starting",
    "Couldn't join",
    "0:05",
  ]);
  home.send([unheard(1)]);
  expect(home.status(1)).toBe("Not joined yet");
  home.send([one(1, { phase: "joining", gameId: X })]);
  expect(home.status(1)).toBe("Joining");
});

test("a hidden row says so in front of the time", () => {
  const home = mounted([one(1, { hidden: true }), one(2), starting(3, { hidden: true })]);
  expect([1, 2, 3].map(home.status)).toEqual(["Hidden · 0:01", "0:02", "Starting"]);
  vi.advanceTimersByTime(1000);
  expect(home.status(1)).toBe("Hidden · 0:02");
  home.send([one(1)]);
  expect(home.status(1)).toBe("0:02");
});

test("under the name stands why an account is out, and only a kick for idling is marked", () => {
  const home = mounted([
    kicked(1, { message: "A reason" }),
    disconnected(2),
    disconnected(3, { message: "The server has shut down" }),
    one(4),
  ]);
  const reasons = [1, 2, 3, 4].map((userId) => home.reason(userId).textContent);
  expect(reasons).toEqual([
    "Kicked for idling",
    "Disconnected",
    "Disconnected: The server has shut down",
    "",
  ]);
  expect([1, 2, 3].map(home.status)).toEqual(["", "", ""]);
  // It may be cut off.
  expect(home.reason(3).title).toBe("Disconnected: The server has shut down");
  const isMarked = (userId: number) => home.row(userId).hasAttribute("data-warn");
  expect([1, 2, 3, 4].map(isMarked)).toEqual([true, false, false, false]);
  home.send([one(1)]);
  expect([home.reason(1).textContent, isMarked(1)]).toEqual(["", false]);
});

const heading = document.createElement("h2");

test("without Roblox windows it says so, but not before the first state", () => {
  const { element } = homePage(() => heading);
  expect(element.querySelector<HTMLElement>(".empty")!.hidden).toBe(true);
  const home = mounted();
  expect(home.empty().hidden).toBe(false);
  expect(home.texts(".empty *")).toEqual([
    "No Roblox windows open",
    "Pick players below and press Play.",
  ]);
  home.send([one(1)]);
  expect(home.empty().hidden).toBe(true);
  home.send([]);
  // Only once the last one has gone.
  expect(home.empty().hidden).toBe(true);
  vi.advanceTimersByTime(250);
  expect(home.cards()).toHaveLength(0);
  expect(home.empty().hidden).toBe(false);
});

test("names from outside stay text", () => {
  const html = "<img src=x onerror=alert(1)>";
  const home = mounted();
  home.send([failed(1, { gameName: html, message: html })], [account(1, { displayName: html })]);
  expect(home.heads()).toEqual([[html, html]]);
  expect(home.texts("li .name")).toEqual([html]);
  expect(home.element.querySelector("img")).toBeNull();
});

test("an account that isn't known has a row all the same", () => {
  const home = mounted();
  home.send([one(9)]);
  expect(home.texts("li .name")).toEqual(["This account"]);
});

test("the copy buttons copy, show a check mark for a moment and say so", async () => {
  const writeText = vi.fn().mockResolvedValue(undefined);
  vi.stubGlobal("navigator", { clipboard: { writeText } });
  const home = mounted([one(1, { gameId: X })]);
  const [place, game] = home.copies();
  expect([place.textContent, game.textContent]).toEqual(["Place ID", "Game ID"]);
  place.click();
  await settled();
  expect(writeText).toHaveBeenLastCalledWith("1818");
  expect(place.hasAttribute("data-done")).toBe(true);
  expect(home.said()).toBe("Place ID copied");
  vi.advanceTimersByTime(1000);
  game.click();
  await settled();
  expect(writeText).toHaveBeenLastCalledWith(X);
  vi.advanceTimersByTime(1000);
  expect(place.hasAttribute("data-done")).toBe(false);
  expect(game.hasAttribute("data-done")).toBe(true);
  expect(home.said()).toBe("Game ID copied");
  vi.advanceTimersByTime(1000);
  expect(game.hasAttribute("data-done")).toBe(false);
  expect(home.said()).toBe("");
});

test("if copying fails, a notice says so", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.stubGlobal("navigator", { clipboard: { writeText: vi.fn().mockRejectedValue("no") } });
  const home = mounted([one(1)]);
  home.copies()[0].toggleAttribute("data-done", true);
  home.copies()[0].click();
  await settled();
  expect(notices.textContent).toContain("Couldn't copy.");
  expect(home.copies()[0].hasAttribute("data-done")).toBe(false);
  expect(home.said()).toBe("");
});

test("a copy button without an ID is off", async () => {
  const writeText = vi.fn().mockResolvedValue(undefined);
  vi.stubGlobal("navigator", { clipboard: { writeText } });
  const off = (running: Running) => mounted([running]).copies().map(isOff);
  expect(off(one(1, { gameId: X }))).toEqual([false, false]);
  expect(off(one(1))).toEqual([false, true]);
  // The spec: off while joining, also if the ID is known already.
  expect(off(one(1, { phase: "joining", gameId: X }))).toEqual([false, true]);
  expect(off(starting(1, { placeId: null }))).toEqual([true, true]);
  // The place is only where it was before.
  expect(off(inApp(1))).toEqual([true, true]);
  const home = mounted([one(1)]);
  home.copies()[1].click();
  await settled();
  expect(writeText).not.toHaveBeenCalled();
});

test("one timer, only while Home is visible, and only the time changes", async () => {
  const home = mounted([one(1), one(2), starting(3)]);
  expect(vi.getTimerCount()).toBe(1);
  const changes: MutationRecord[] = [];
  const observer = new MutationObserver((records) => changes.push(...records));
  observer.observe(home.element, { subtree: true, childList: true, characterData: true, attributes: true });
  await vi.advanceTimersByTimeAsync(1000);
  expect([1, 2, 3].map(home.status)).toEqual(["0:02", "0:03", "Starting"]);
  changes.push(...observer.takeRecords());
  expect(changes).not.toHaveLength(0);
  expect(changes.every(({ target }) => (target as Element).matches("small"))).toBe(true);

  home.setVisible(false);
  expect(vi.getTimerCount()).toBe(0);
  vi.advanceTimersByTime(60_000);
  expect(home.status(1)).toBe("0:02");
  home.setVisible(true);
  expect(home.status(1)).toBe("1:02");
  expect(vi.getTimerCount()).toBe(1);

  // Nothing to count: no timer.
  home.send([starting(3)]);
  vi.advanceTimersByTime(250);
  expect(vi.getTimerCount()).toBe(0);
});

const loadOf = (count: number, over: Partial<Load> = {}) =>
  ({
    accounts: Array.from({ length: count }, () => ({})),
    totalCpu: 0,
    totalRam: 3.9 * 1024 ** 3,
    roomFor: 8,
    ...over,
  }) as Load;
const totals = (home: { element: HTMLElement }) => home.element.querySelector(".hd p")!.textContent;

test("the heading sums up what all accounts use and how many more fit", async () => {
  vi.mocked(load).mockResolvedValue(loadOf(12));
  const home = mounted([one(1)]);
  await settled();
  expect(totals(home)).toBe("12 open, 3.9 GB, room for about 8 more");
  vi.mocked(load).mockResolvedValue(loadOf(1, { totalRam: 204 * 1024 ** 2, roomFor: 0 }));
  await vi.advanceTimersByTimeAsync(4900);
  expect(load).toHaveBeenCalledTimes(1);
  await vi.advanceTimersByTimeAsync(100);
  expect(load).toHaveBeenCalledTimes(2);
  expect(totals(home)).toBe("1 open, 204 MB, no room for more");
  // None is open yet.
  vi.mocked(load).mockResolvedValue(loadOf(0));
  await vi.advanceTimersByTimeAsync(5000);
  expect(totals(home)).toBe("");
});

test("it only asks while Home can be seen and something runs", async () => {
  vi.mocked(load).mockResolvedValue(loadOf(1));
  const home = mounted();
  await settled();
  expect(load).not.toHaveBeenCalled();
  home.send([one(1)]);
  await settled();
  expect(load).toHaveBeenCalledTimes(1);
  home.setVisible(false);
  await vi.advanceTimersByTimeAsync(20_000);
  expect(load).toHaveBeenCalledTimes(1);
  home.setVisible(true);
  await settled();
  expect(load).toHaveBeenCalledTimes(2);
  // Its answer comes when nothing runs anymore.
  let answer = (_: Load) => {};
  vi.mocked(load).mockReturnValue(new Promise((done) => (answer = done)));
  await vi.advanceTimersByTimeAsync(5000);
  expect(load).toHaveBeenCalledTimes(3);
  home.send([]);
  expect(totals(home)).toBe("");
  answer(loadOf(1));
  await vi.advanceTimersByTimeAsync(20_000);
  expect(totals(home)).toBe("");
  expect(load).toHaveBeenCalledTimes(3);
});

const all = ["Details", "Hide window", "Rejoin server", "Restart", "Close Roblox"];

test("the menu of a row has everything, and no cross is left", async () => {
  const home = mounted([one(1, { gameId: X }), one(2, { gameId: X, hidden: true })]);
  expect(home.element.querySelector(".x")).toBeNull();
  expect(home.dots(1).getAttribute("aria-label")).toBe("Actions for Tester1");
  await home.open(home.dots(1));
  expect(home.entries()).toEqual(all);
  expect(home.on()).toEqual(all);
  expect(home.list.querySelectorAll("[role=separator]")).toHaveLength(2);
  await home.open(home.dots(2));
  expect(home.entries()[1]).toBe("Show window");
});

test("each entry of a row does it for that account", async () => {
  const home = mounted([one(1, { gameId: X }), one(2, { gameId: X, hidden: true })]);
  await home.choose(home.dots(1), "Details");
  expect(home.openDetails.mock.calls).toEqual([[1]]);
  await home.choose(home.dots(1), "Hide window");
  await home.choose(home.dots(2), "Show window");
  expect(vi.mocked(setHidden).mock.calls).toEqual([[[1], true], [[2], false]]);
  await home.choose(home.dots(1), "Rejoin server");
  await home.choose(home.dots(2), "Restart");
  expect(vi.mocked(rejoin).mock.calls).toEqual([[[1], true], [[2], false]]);
  expect(closeRunning).not.toHaveBeenCalled();
  await home.choose(home.dots(2), "Close Roblox");
  expect(vi.mocked(closeRunning).mock.calls).toEqual([[2]]);
});

test("a right click on a row opens its menu", async () => {
  const home = mounted([one(1), one(2)]);
  const event = new MouseEvent("contextmenu", { button: 2, bubbles: true, cancelable: true });
  home.row(2).querySelector(".name")!.dispatchEvent(event);
  await settled();
  expect(event.defaultPrevented).toBe(true);
  expect(home.isOpen()).toBe(true);
  expect(home.dots(2).getAttribute("aria-expanded")).toBe("true");
});

test("what isn't possible now is off", async () => {
  const on = async (running: Running) => {
    const home = mounted([running]);
    await home.open(home.dots(1));
    expect(home.entries()).toHaveLength(5);
    return home.on();
  };
  expect(await on(starting(1))).toEqual(["Close Roblox"]);
  expect(await on(starting(1, { gameId: X }))).toEqual(["Close Roblox"]);
  // Rust leaves one that joins alone, but its window is there.
  expect(await on(one(1, { phase: "joining", gameId: X }))).toEqual([
    "Details",
    "Hide window",
    "Close Roblox",
  ]);
  const noServer = ["Details", "Hide window", "Restart", "Close Roblox"];
  expect(await on(one(1))).toEqual(noServer);
  expect(await on(unheard(1))).toEqual(noServer);
  for (const running of [failed(1), kicked(1), disconnected(1)]) {
    expect(await on(running)).toEqual(all);
  }
  // Without a place nobody knows where to.
  expect(await on(one(1, { phase: "inApp", placeId: null }))).toEqual([
    "Details",
    "Hide window",
    "Close Roblox",
  ]);
});

test("while an account closes only that is on, for 10 seconds", async () => {
  const home = mounted([one(1, { gameId: X }), one(2)]);
  await home.choose(home.dots(1), "Close Roblox");
  expect(home.row(1).hasAttribute("data-closing")).toBe(true);
  expect(home.row(2).hasAttribute("data-closing")).toBe(false);
  await home.open(home.dots(1));
  expect(home.on()).toEqual(["Close Roblox"]);
  // Asking again does no harm, and the 10 seconds begin again.
  vi.advanceTimersByTime(5000);
  home.list.querySelector<HTMLElement>("[role=menuitem]:last-child")!.click();
  await settled();
  expect(vi.mocked(closeRunning).mock.calls).toEqual([[1], [1]]);
  home.send([one(1, { gameId: X }), one(2)]);
  vi.advanceTimersByTime(9900);
  expect(home.row(1).hasAttribute("data-closing")).toBe(true);
  // An open menu notices that it didn't work.
  await home.open(home.dots(1));
  await vi.advanceTimersByTimeAsync(200);
  expect(home.row(1).hasAttribute("data-closing")).toBe(false);
  expect(home.on()).toEqual(all);
});

test("if closing couldn't be asked for, everything is on again at once", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.mocked(closeRunning).mockRejectedValue("no answer");
  const home = mounted([one(1, { gameId: X })]);
  await home.choose(home.dots(1), "Close Roblox");
  expect(home.row(1).hasAttribute("data-closing")).toBe(false);
});

test("an account that comes back isn't closing", async () => {
  const home = mounted([one(1)]);
  await home.choose(home.dots(1), "Close Roblox");
  home.send([]);
  home.send([starting(1)]);
  expect(home.row(1).hasAttribute("data-closing")).toBe(false);
});

test("the menu of a card does it for all of its accounts that can", async () => {
  const home = mounted([
    one(4, { gameId: X }),
    one(3, { gameId: X, hidden: true }),
    one(2, { gameId: X, phase: "joining" }),
    one(1, { gameId: Y }),
  ]);
  const card = home.cardDots();
  expect(card.getAttribute("aria-label")).toBe("Actions for all in Crossroads");
  await home.open(card);
  expect(home.entries()).toEqual(["Show all", "Hide all", "Rejoin all", "Close all"]);
  expect(home.on()).toHaveLength(4);
  // Closing them all is a big step.
  const roles = [...home.list.children].map((child) => child.getAttribute("role"));
  expect(roles).toEqual(["menuitem", "menuitem", "menuitem", "separator", "menuitem"]);
  await home.choose(card, "Show all");
  await home.choose(card, "Hide all");
  expect(vi.mocked(setHidden).mock.calls).toEqual([[[3], false], [[4, 2], true]]);
  await home.choose(card, "Rejoin all");
  expect(vi.mocked(rejoin).mock.calls).toEqual([[[4, 3], true]]);
  await home.choose(card, "Close all");
  expect(vi.mocked(closeRunning).mock.calls).toEqual([[4], [3], [2]]);
  expect(home.row(3).hasAttribute("data-closing")).toBe(true);
  expect(home.row(1).hasAttribute("data-closing")).toBe(false);
  await home.open(card);
  expect(home.on()).toEqual(["Close all"]);
});

test("the menu of a card only has on what changes something", async () => {
  const on = async (...running: Running[]) => {
    const home = mounted(running);
    await home.open(home.cardDots());
    return home.on();
  };
  expect(await on(one(1, { gameId: X }))).toEqual(["Hide all", "Rejoin all", "Close all"]);
  expect(await on(one(1, { hidden: true }))).toEqual(["Show all", "Close all"]);
  expect(await on(starting(1))).toEqual(["Close all"]);
});

test("the menu stays open when a state comes", async () => {
  const home = mounted([one(2), one(1)]);
  await home.open(home.dots(2));
  expect(home.on()).not.toContain("Rejoin server");
  const [first] = home.list.children;
  // Another one goes, and this one gets its server and is hidden.
  home.send([one(2, { gameId: X, hidden: true }), starting(3)]);
  await settled();
  expect(home.isOpen()).toBe(true);
  expect(home.on()).toEqual(["Details", "Show window", "Rejoin server", "Restart", "Close Roblox"]);
  expect(home.list.children[0]).toBe(first);
  expect(document.activeElement).toBe(home.list);
  // Also when its row moves to another card.
  home.send([one(4, { gameId: Y }), one(2, { gameId: Y })]);
  await settled();
  expect(home.isOpen()).toBe(true);
  expect(document.activeElement).toBe(home.list);
});

test("a menu whose account is gone closes", async () => {
  const home = mounted([one(3), one(2), one(1)]);
  await home.open(home.dots(2));
  home.send([one(3), one(1)]);
  await settled();
  expect(home.isOpen()).toBe(false);
  // The row, not its button: a second Enter would open another menu.
  expect(document.activeElement).toBe(home.row(1));

  await home.open(home.cardDots(1));
  home.send([one(3)]);
  await settled();
  expect(home.isOpen()).toBe(false);
  expect(document.activeElement).toBe(home.row(3));
  await home.open(home.dots(3));
  home.send([]);
  await settled();
  expect(home.isOpen()).toBe(false);
  expect(document.activeElement).toBe(home.element.querySelector("h2"));
});

test("a state keeps the elements and the focus", () => {
  // The oldest comes first.
  const home = mounted([starting(3), starting(2)]);
  const [card, place, dots] = [home.cards()[0], home.copies()[0], home.dots(3)];
  for (const element of [place, dots]) {
    element.focus();
    home.send([one(3, { phase: "joining", gameId: X }), starting(2)]);
    expect(document.activeElement).toBe(element);
    home.send([one(3, { gameId: X }), one(2, { gameId: X }), starting(1)]);
    expect(document.activeElement).toBe(element);
    home.send([starting(3), starting(2)]);
    expect(document.activeElement).toBe(element);
  }
  expect(home.cards()[0]).toBe(card);
  expect(home.dots(3)).toBe(dots);
});

test("the focus stays on a row that moves to another group", () => {
  const home = mounted([one(1, { gameId: X }), starting(2)]);
  const dots = home.dots(2);
  dots.focus();
  home.send([one(1, { gameId: X }), one(2, { gameId: X })]);
  expect(home.cards()).toHaveLength(1);
  expect(home.dots(2)).toBe(dots);
  expect(document.activeElement).toBe(dots);
  // What fades out still looks as before, but is only a picture.
  const leaving = home.element.querySelector(".srv[data-out]")!;
  expect(home.texts("li .name", leaving)).toEqual(["Tester2"]);
  // Zag would find it there and give it the focus.
  expect(document.querySelectorAll(`[id="${dots.id}"]`)).toHaveLength(1);
  expect(leaving.hasAttribute("inert")).toBe(true);
  vi.advanceTimersByTime(250);
  expect(home.element.querySelector("[data-out]")).toBeNull();
});

test("if the focused row disappears, the focus goes to the next one, never to the body", () => {
  // The oldest comes first: 5, 4 in a server with 3, then 1.
  const [a, b, c, d] = [one(5), one(4, { gameId: X }), one(3, { gameId: X }), one(1)];
  const home = mounted([a, b, c, d]);
  home.dots(4).focus();
  home.send([a, c, d]);
  expect(document.activeElement).toBe(home.row(3));
  home.send([a, d]);
  expect(document.activeElement).toBe(home.row(1));
  home.send([a]);
  expect(document.activeElement).toBe(home.row(5));
  home.copies()[0].focus();
  home.send([]);
  expect(document.activeElement).toBe(home.element.querySelector("h2"));
});

test("the focus outside of Home stays there", () => {
  const home = mounted([one(1), one(2)]);
  home.outside.focus();
  home.send([one(2)]);
  expect(document.activeElement).toBe(home.outside);
});

test("nothing fades in at the first drawing, new ones do later", () => {
  const isNew = vi.fn();
  // The moment in which the browser notices where the way in begins.
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    isNew(this.className, this.hasAttribute("data-new"));
    return new DOMRect();
  });
  const home = mounted([one(1, { gameId: X })]);
  expect(isNew).not.toHaveBeenCalled();
  home.send([one(1, { gameId: X }), one(2)]);
  expect(isNew.mock.calls).toEqual([["srv item", true]]);
  home.send([one(1, { gameId: X }), one(2), one(3, { gameId: X })]);
  expect(isNew.mock.lastCall).toEqual(["m item", true]);
  // Or it would fade in again when the tab is opened.
  expect(home.element.querySelector("[data-new]")).toBeNull();
});

test("several new ones all fade in", () => {
  const home = mounted();
  // Measuring one computes the styles of all, so all have to be marked by then.
  const marked: string[][] = [];
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(() => {
    marked.push([...document.querySelectorAll("[data-new]")].map(({ className }) => className));
    return new DOMRect();
  });
  home.send([one(1, { gameId: X }), one(2, { gameId: Y })]);
  expect(marked).toEqual([["srv item", "srv item"]]);
  home.send([1, 2, 3, 4].map((userId) => one(userId, { gameId: userId % 2 ? X : Y })));
  expect(marked[1]).toEqual(["m item", "m item"]);
  expect(marked).toHaveLength(2);
  expect(document.querySelector("[data-new]")).toBeNull();
});

test("pictures are only loaded again when they change", () => {
  const home = mounted([one(1)]);
  const list = [account(1, { avatarUrl: "https://tr.rbxcdn.com/a" })];
  home.send([one(1)], list);
  const picture = home.element.querySelector("img");
  expect(picture).not.toBeNull();
  home.send([one(1, { gameId: X })], list);
  expect(home.element.querySelector("img")).toBe(picture);
});

test("a row knows whether its account is starting and whether its window is hidden", () => {
  const home = mounted([one(1, { phase: "starting", hidden: true })]);
  const row = home.element.querySelector(".m")!;
  expect([row.hasAttribute("data-starting"), row.hasAttribute("data-hidden")]).toEqual([true, true]);
  home.send([one(1, { phase: "joining", hidden: true })]);
  expect(row.hasAttribute("data-starting")).toBe(true);
  home.send([one(1, { phase: "inGame", hidden: false })]);
  expect([row.hasAttribute("data-starting"), row.hasAttribute("data-hidden")]).toEqual([false, false]);
});

test("those that come in together follow each other, but the last one doesn't wait long", () => {
  const home = mounted();
  home.send(Array.from({ length: 12 }, (_, i) => one(i + 1, { gameId: null })));
  const waits = [...home.element.querySelectorAll<HTMLElement>(".srv")].map((card) =>
    card.style.getPropertyValue("--wait"),
  );
  expect(waits.slice(0, 3)).toEqual(["0ms", "40ms", "80ms"]);
  expect(waits.slice(7)).toEqual(Array(5).fill("280ms"));
});

test("the room for more leaves out what those that are starting will need", async () => {
  vi.mocked(load).mockResolvedValue(loadOf(1));
  const home = mounted([one(1), one(2, { phase: "starting" }), one(3, { phase: "starting" })]);
  await settled();
  expect(totals(home)).toBe("1 open, 3.9 GB, room for about 6 more");
});
