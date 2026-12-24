import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { layOut, LIST, mouse } from "./dev/fake-layout";
import type { Account, Game, Running, Settings, Snapshot } from "./state";

vi.mock("./state", () => ({
  addAccount: vi.fn(),
  load: vi.fn(),
  orderAccounts: vi.fn(),
  play: vi.fn(),
  saveSettings: vi.fn(),
}));

const account = (userId: number, over: Partial<Account> = {}): Account => ({
  userId,
  name: `tester${userId}`,
  displayName: `Tester${userId}`,
  avatarUrl: null,
  needsLogin: false,
  ...over,
});
const expired = (userId: number) => account(userId, { needsLogin: true });
const game = (placeId: number, name: string): Game => ({ placeId, universeId: 1, name, iconUrl: null });
const running = (userId: number): Running => ({
  userId,
  placeId: 1818,
  gameId: null,
  gameName: null,
  phase: "inGame",
  message: null,
  sinceMs: 0,
  hidden: false,
});

type Change = Partial<Omit<Snapshot, "settings">> & { settings?: Partial<Settings> };

let state: Snapshot;
let api: typeof import("./state");
let playbar: typeof import("./playbar");
let current: typeof import("./current-settings");
/** The settings as the whole page has them now. */
let chosen: Settings;

beforeEach(async () => {
  vi.resetModules();
  api = await import("./state");
  playbar = await import("./playbar");
  current = await import("./current-settings");
  vi.mocked(api.addAccount).mockReset().mockResolvedValue();
  vi.mocked(api.play).mockReset().mockResolvedValue(true);
  roomFor(50);
  vi.mocked(api.saveSettings as unknown as (settings: Settings) => Promise<Settings>)
    .mockReset()
    .mockImplementation(async (settings) => settings);
  current.watchSettings((settings) => (chosen = settings));
  // jsdom has no layout.
  Element.prototype.scrollTo = vi.fn();
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
  state = {
    accounts: [account(1), account(2), account(3)],
    games: [game(1818, "Crossroads"), game(1819, "Sky Obby")],
    settings: {
      theme: "system",
      style: "tone",
      sameServer: true,
      playersOpen: true,
      selected: [1, 2],
      lastPlace: 1818,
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
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const roomFor = (roomFor: number) =>
  vi.mocked(api.load).mockReset().mockResolvedValue({ accounts: [], totalCpu: 0, totalRam: 0, roomFor });

/** The bar in a page, and what a person sees and does there. */
function mounted(change: Change = {}, played?: () => void, placed?: (placeId: number | null) => void) {
  const bar = playbar.playBar(played, placed);
  document.body.replaceChildren(bar.element);
  /** A state from Rust. */
  const send = (change: Change = {}) => {
    state = { ...state, ...change, settings: { ...state.settings, ...change.settings } };
    current.takeSettings(state.settings);
    bar.show(structuredClone(state));
  };
  send(change);

  const $ = <T extends HTMLElement>(selector: string) => bar.element.querySelector<T>(selector)!;
  const field = $<HTMLInputElement>("input");
  const picker = $("[role=combobox]");
  return {
    ...bar,
    send,
    field,
    picker,
    arrow: $("[aria-expanded]"),
    players: $("#players"),
    all: $(".all"),
    playButton: $(".play"),
    addButton: $(".add"),
    busy: $("[role=status]"),
    player: (name: string) =>
      [...bar.element.querySelectorAll<HTMLElement>("#players button")].find((button) =>
        button.textContent!.includes(name),
      )!,
    pressed: () =>
      [...bar.element.querySelectorAll("#players [aria-pressed=true] .name")].map(
        (name) => name.textContent,
      ),
    picked: () => picker.textContent,
    games: () => [...bar.element.querySelectorAll("[role=option] .name")].map((name) => name.textContent),
    type: (text: string) => {
      field.focus();
      field.value = text;
      field.dispatchEvent(new Event("input", { bubbles: true }));
    },
    pick: async (name: string) => {
      picker.click();
      await settled();
      [...bar.element.querySelectorAll<HTMLElement>("[role=option]")]
        .find((option) => option.querySelector(".name")!.textContent === name)!
        .click();
      await settled();
    },
    enter: (init: KeyboardEventInit = {}) =>
      field.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, ...init })),
  };
}

const selectedNow = () => chosen.selected;
const isOff = (button: HTMLElement) => button.getAttribute("aria-disabled") === "true";
/** Until everything that waits for an answer has gone on. */
const settled = () => new Promise((done) => setTimeout(done));

test("playersLabel says who is selected", () => {
  const { playersLabel } = playbar;
  expect(playersLabel([])).toBe("Choose accounts");
  expect(playersLabel([account(1)])).toBe("Tester1");
  expect(playersLabel([account(1), account(2)])).toBe("2 accounts selected");
});

test("nothing is there before the first state", () => {
  const { element } = playbar.playBar();
  expect(element.childNodes).toHaveLength(0);
});

test("the last game and players are there at the start", () => {
  const bar = mounted();
  expect(bar.pressed()).toEqual(["Tester1", "Tester2"]);
  expect(bar.arrow.textContent).toContain("2 accounts selected");
  expect(bar.field.value).toBe("1818");
  expect(bar.picked()).toBe("Crossroads");
});

test("without a last game the field is empty", () => {
  const bar = mounted({ settings: { lastPlace: null } });
  expect(bar.field.value).toBe("");
  expect(bar.field.placeholder).toBe("Paste a place ID or link");
  expect(bar.picked()).toBe("Select a game");
});

test("the button always says Play", () => {
  const bar = mounted();
  const says = () => bar.playButton.textContent;
  expect(says()).toBe("Play");
  bar.all.click();
  expect(bar.pressed()).toHaveLength(3);
  expect(says()).toBe("Play");
  bar.all.click();
  expect(says()).toBe("Play");
  bar.type("");
  expect(says()).toBe("Play");
  bar.send({ accounts: [], games: [] });
  expect(says()).toBe("Play");
});

test("players fold in and out, and it is saved", async () => {
  const bar = mounted({ settings: { playersOpen: false } });
  expect(bar.arrow.getAttribute("aria-expanded")).toBe("false");
  expect(bar.players.hasAttribute("inert")).toBe(true);
  expect(bar.arrow.textContent).toContain("2 accounts selected");
  bar.arrow.click();
  expect(bar.arrow.getAttribute("aria-expanded")).toBe("true");
  expect(bar.players.hasAttribute("inert")).toBe(false);
  await settled();
  expect(vi.mocked(api.saveSettings).mock.lastCall![0].playersOpen).toBe(true);
});

test("folding with the keyboard doesn't animate", () => {
  const bar = mounted();
  const click = (detail: number) =>
    bar.arrow.dispatchEvent(new MouseEvent("click", { bubbles: true, detail }));
  click(0);
  expect(bar.element.hasAttribute("data-instant")).toBe(true);
  click(1);
  expect(bar.element.hasAttribute("data-instant")).toBe(false);
});

test("a click selects a player or takes them out, in the order of the accounts", async () => {
  const bar = mounted({ settings: { selected: [2] } });
  bar.player("Tester1").click();
  expect(bar.pressed()).toEqual(["Tester1", "Tester2"]);
  expect(selectedNow()).toEqual([1, 2]);
  bar.player("Tester2").click();
  expect(selectedNow()).toEqual([1]);
  expect(bar.arrow.textContent).toContain("Tester1");
  await settled();
  expect(vi.mocked(api.saveSettings).mock.lastCall![0].selected).toEqual([1]);
});

test("Select all and Select none", () => {
  const bar = mounted();
  expect(bar.all.textContent).toBe("Select all");
  bar.all.click();
  expect(selectedNow()).toEqual([1, 2, 3]);
  expect(bar.all.textContent).toBe("Select none");
  bar.all.click();
  expect(selectedNow()).toEqual([]);
  expect(bar.arrow.textContent).toContain("Choose accounts");
});

test("an account that vanishes leaves the selection", () => {
  const bar = mounted();
  bar.send({ accounts: [account(2), account(3)] });
  expect(bar.pressed()).toEqual(["Tester2"]);
  bar.player("Tester3").click();
  expect(selectedNow()).toEqual([2, 3]);
});

test("an account that has to log in again doesn't count, and a click opens the login", async () => {
  const bar = mounted({ accounts: [account(1), expired(2), account(3)] });
  expect(bar.pressed()).toEqual(["Tester1"]);
  const second = bar.player("Tester2");
  expect(second.textContent).toContain("Log in again");
  expect(second.hasAttribute("aria-pressed")).toBe(false);

  bar.all.click();
  expect(selectedNow()).toEqual([1, 3]);
  expect(bar.all.textContent).toBe("Select none");
  second.click();
  expect(api.addAccount).toHaveBeenCalledOnce();
  expect(selectedNow()).toEqual([1, 3]);
  bar.playButton.click();
  await settled();
  expect(api.play).toHaveBeenCalledWith([1, 3], "1818");

  // Logged in: the same button selects it now.
  bar.send({ accounts: [account(1), account(2), account(3)], settings: { selected: [1, 3] } });
  expect(bar.player("Tester2")).toBe(second);
  expect(second.textContent).not.toContain("Log in again");
  second.click();
  expect(second.getAttribute("aria-pressed")).toBe("true");
  expect(api.addAccount).toHaveBeenCalledOnce();
});

test("with only logged out accounts there is nothing to select", () => {
  const bar = mounted({ accounts: [expired(1)] });
  expect(bar.all.hidden).toBe(true);
  expect(isOff(bar.playButton)).toBe(true);
});

test("running accounts are marked and can still be selected", () => {
  const bar = mounted({ running: [running(3)] });
  const third = bar.player("Tester3");
  expect(third.textContent).toContain("Running");
  expect(bar.player("Tester1").textContent).not.toContain("Running");
  third.click();
  expect(selectedNow()).toEqual([1, 2, 3]);
  bar.send({ running: [] });
  expect(third.textContent).not.toContain("Running");
});

test("picking a game fills the field", async () => {
  const bar = mounted({ settings: { lastPlace: null } });
  expect(bar.games()).toEqual(["Crossroads", "Sky Obby"]);
  await bar.pick("Sky Obby");
  expect(bar.field.value).toBe("1819");
  expect(bar.picked()).toBe("Sky Obby");
  expect(isOff(bar.playButton)).toBe(false);
});

test("a link counts as a place", async () => {
  const bar = mounted();
  bar.type("https://www.roblox.com/games/1819/Sky-Obby");
  expect(bar.picked()).toBe("Sky Obby");
  expect(bar.field.value).toBe("https://www.roblox.com/games/1819/Sky-Obby");
  expect(isOff(bar.playButton)).toBe(false);
  bar.enter();
  await settled();
  expect(api.play).toHaveBeenCalledWith([1, 2], "https://www.roblox.com/games/1819/Sky-Obby");
});

test("an unsaved place shows Other game", async () => {
  const bar = mounted();
  bar.type("18");
  expect(bar.picked()).toBe("Other game");
  expect(isOff(bar.playButton)).toBe(false);
  // Not a place at all.
  bar.type("hello");
  expect(bar.picked()).toBe("Select a game");
  bar.type(" ");
  expect(bar.picked()).toBe("Select a game");
  // It is only shown, never offered.
  expect(bar.games()).toEqual(["Crossroads", "Sky Obby"]);
});

test("the picker follows the saved games", () => {
  const bar = mounted({ settings: { lastPlace: 5 } });
  expect(bar.picked()).toBe("Other game");
  bar.send({ games: [...state.games, game(5, "<b>New</b>")] });
  expect(bar.picked()).toBe("<b>New</b>");
  expect(bar.field.value).toBe("5");
  bar.send({ games: [] });
  expect(bar.picked()).toBe("No saved games");
  expect(isOff(bar.picker)).toBe(true);
  expect(isOff(bar.playButton)).toBe(false);
});

test("a state doesn't overwrite what is typed", () => {
  const bar = mounted();
  bar.type("18");
  bar.send({ settings: { lastPlace: 1819 }, running: [running(1)] });
  expect(bar.field.value).toBe("18");
  bar.type("");
  bar.send({ accounts: [account(1)] });
  expect(bar.field.value).toBe("");
});

test("another part of the page can choose the game", () => {
  const bar = mounted();
  bar.choosePlace(1819);
  expect(bar.field.value).toBe("1819");
  expect(bar.picked()).toBe("Sky Obby");
});

test("a state keeps the focus and the elements", () => {
  const bar = mounted();
  for (const element of [bar.player("Tester2"), bar.all, bar.arrow, bar.picker, bar.field, bar.playButton]) {
    element.focus();
    bar.send({
      accounts: [account(1), account(2, { displayName: "Tester2 new" }), account(3), account(4)],
      games: [game(1819, "Sky Obby"), game(1818, "Crossroads")],
      running: [running(2)],
    });
    expect(document.activeElement).toBe(element);
    bar.send({ accounts: [account(4), account(3), account(2)], running: [], games: [] });
    expect(document.activeElement).toBe(element);
    bar.send({ accounts: [account(1), account(2), account(3)] });
    expect(document.activeElement).toBe(element);
  }
  const names = [...bar.players.querySelectorAll(".name")].map((name) => name.textContent);
  expect(names).toEqual(["Tester1", "Tester2", "Tester3"]);
});

test("Play starts the selected accounts, and only once until it has returned", async () => {
  let returned = (_accepted: boolean) => {};
  const bar = mounted();
  vi.mocked(api.play).mockReturnValue(new Promise((done) => (returned = done)));
  bar.playButton.click();
  expect(isOff(bar.playButton)).toBe(true);
  bar.playButton.click();
  bar.enter();
  await settled();
  bar.enter();
  await settled();
  expect(vi.mocked(api.play).mock.calls).toEqual([[[1, 2], "1818"]]);
  returned(true);
  await settled();
  expect(isOff(bar.playButton)).toBe(false);
  bar.playButton.click();
  await settled();
  expect(api.play).toHaveBeenCalledTimes(2);
});

test("a double-click or a held Enter on Play starts only once", async () => {
  const bar = mounted();
  const click = (detail: number) =>
    bar.playButton.dispatchEvent(new MouseEvent("click", { bubbles: true, detail }));
  click(1);
  await settled();
  click(2);
  await settled();
  expect(api.play).toHaveBeenCalledOnce();

  // A held Enter clicks again and again, unless its keydown is prevented.
  const key = (init: KeyboardEventInit) => {
    const event = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init });
    bar.playButton.dispatchEvent(event);
    return event.defaultPrevented;
  };
  expect(key({ key: "Enter" })).toBe(false);
  expect(key({ key: "Enter", repeat: true })).toBe(true);
  expect(key({ key: "Tab", repeat: true })).toBe(false);
});

test("Play works again after an error", async () => {
  const error = vi.spyOn(console, "error").mockImplementation(() => {});
  const bar = mounted();
  vi.mocked(api.play).mockRejectedValueOnce("no answer");
  bar.playButton.click();
  await settled();
  expect(error).toHaveBeenCalledWith("no answer");
  bar.playButton.click();
  await settled();
  expect(api.play).toHaveBeenCalledTimes(2);
});

test("Enter in the place ID field plays, holding it doesn't repeat", async () => {
  const bar = mounted();
  bar.enter();
  await settled();
  expect(vi.mocked(api.play).mock.calls).toEqual([[[1, 2], "1818"]]);
  bar.enter({ repeat: true });
  expect(api.play).toHaveBeenCalledOnce();
});

test("Play is off without a place", () => {
  const bar = mounted({ settings: { lastPlace: null } });
  // The last one is a private server, which Rust refuses too.
  const none = ["", "  ", "hello", "0", "https://www.roblox.com/games/1818?privateServerLinkCode=1"];
  for (const text of none) {
    bar.type(text);
    expect(isOff(bar.playButton), text).toBe(true);
    bar.playButton.click();
    bar.enter();
  }
  expect(api.play).not.toHaveBeenCalled();
  bar.type("18");
  expect(isOff(bar.playButton)).toBe(false);
});

test("Play is off without a player", () => {
  const bar = mounted({ settings: { selected: [] } });
  expect(isOff(bar.playButton)).toBe(true);
  bar.playButton.click();
  bar.enter();
  expect(api.play).not.toHaveBeenCalled();
  bar.player("Tester1").click();
  expect(isOff(bar.playButton)).toBe(false);
});

test("a text that Rust refuses stays and gets the focus", async () => {
  const bar = mounted();
  vi.mocked(api.play).mockResolvedValueOnce(false);
  // Also one that looks fine to the page.
  bar.type("1819");
  bar.playButton.focus();
  bar.playButton.click();
  await settled();
  expect(api.play).toHaveBeenCalledWith([1, 2], "1819");
  expect(bar.field.value).toBe("1819");
  expect(document.activeElement).toBe(bar.field);

  bar.type("1818");
  bar.playButton.focus();
  bar.playButton.click();
  await settled();
  expect(document.activeElement).toBe(bar.playButton);
});

test("only an accepted play is passed on", async () => {
  const played = vi.fn();
  const bar = mounted({}, played);
  vi.mocked(api.play).mockResolvedValueOnce(false);
  bar.playButton.click();
  await settled();
  expect(played).not.toHaveBeenCalled();
  bar.playButton.click();
  expect(played).not.toHaveBeenCalled();
  await settled();
  expect(played).toHaveBeenCalledOnce();
});

test("a refused text doesn't take the focus from something else", async () => {
  const bar = mounted();
  vi.mocked(api.play).mockResolvedValue(false);
  bar.playButton.focus();
  bar.playButton.click();
  bar.picker.focus();
  await settled();
  expect(document.activeElement).toBe(bar.picker);

  bar.field.focus();
  bar.enter();
  await settled();
  expect(document.activeElement).toBe(bar.field);
});

test("a logged out player is off while the login window is open", async () => {
  let closed = () => {};
  const bar = mounted({ accounts: [account(1), expired(2)] });
  vi.mocked(api.addAccount).mockReturnValue(new Promise((done) => (closed = done)));
  const second = bar.player("Tester2");
  expect(isOff(second)).toBe(false);
  second.click();
  expect(isOff(second)).toBe(true);
  expect(isOff(bar.player("Tester1"))).toBe(false);
  second.click();
  expect(api.addAccount).toHaveBeenCalledOnce();
  closed();
  await settled();
  expect(isOff(second)).toBe(false);
});

test("while the lock is busy the bar says so and Play is off", () => {
  const bar = mounted({ lock: "busy" });
  expect(bar.busy.textContent).toBe("Close Roblox once so several windows can work.");
  expect(isOff(bar.playButton)).toBe(true);
  bar.playButton.click();
  bar.enter();
  expect(api.play).not.toHaveBeenCalled();
  bar.send({ lock: "held" });
  expect(bar.busy.textContent).toBe("");
  expect(isOff(bar.playButton)).toBe(false);
});

const NOT_A_PLACE = "That's not a place ID or game link.";
const PRIVATE = "https://www.roblox.com/games/1818?privateServerLinkCode=1";

test("a text that is no place is explained once the person pauses", () => {
  vi.useFakeTimers();
  const bar = mounted();
  bar.type("hel");
  vi.advanceTimersByTime(599);
  bar.type("hell");
  vi.advanceTimersByTime(599);
  expect(bar.busy.textContent).toBe("");
  vi.advanceTimersByTime(1);
  expect(bar.busy.textContent).toBe(NOT_A_PLACE);

  // It stays while the text is still wrong, or the bar would jump.
  bar.type("hello");
  expect(bar.busy.textContent).toBe(NOT_A_PLACE);
  bar.type(PRIVATE);
  expect(bar.busy.textContent).toBe("Private server links don't work here yet.");
  bar.type("1818");
  expect(bar.busy.textContent).toBe("");
  // From now on it needs a pause again.
  bar.type("x");
  expect(bar.busy.textContent).toBe("");
  vi.advanceTimersByTime(600);
  expect(bar.busy.textContent).toBe(NOT_A_PLACE);
  bar.type(" ");
  expect(bar.busy.textContent).toBe("");
  vi.advanceTimersByTime(600);
  expect(bar.busy.textContent).toBe("");
});

test("a text that is no place is explained when the person leaves the field", () => {
  const bar = mounted();
  bar.type("hello");
  expect(bar.busy.textContent).toBe("");
  bar.picker.focus();
  expect(bar.busy.textContent).toBe(NOT_A_PLACE);
  // The same sentence isn't read out again.
  const sentence = bar.busy.firstChild;
  bar.send({ running: [running(1)] });
  expect(bar.busy.firstChild).toBe(sentence);
  bar.choosePlace(1819);
  expect(bar.busy.textContent).toBe("");
});

test("an open Roblox goes before a text that is no place", () => {
  const bar = mounted({ lock: "busy" });
  bar.type("hello");
  bar.picker.focus();
  expect(bar.busy.textContent).toBe("Close Roblox once so several windows can work.");
  bar.send({ lock: "held" });
  expect(bar.busy.textContent).toBe(NOT_A_PLACE);
});

test("without accounts there is Add account in place of the players", async () => {
  const bar = mounted({ accounts: [] });
  expect(bar.addButton.hidden).toBe(false);
  expect(bar.addButton.textContent).toBe("Add account");
  expect(bar.arrow.hidden).toBe(true);
  expect(bar.all.hidden).toBe(true);
  expect(isOff(bar.playButton)).toBe(true);
  bar.addButton.focus();
  bar.addButton.click();
  expect(api.addAccount).toHaveBeenCalledOnce();
  await settled();

  bar.send({ accounts: [account(1)] });
  expect(bar.addButton.hidden).toBe(true);
  expect(bar.arrow.hidden).toBe(false);
  expect(document.activeElement).toBe(bar.arrow);
});

test("a name from Roblox stays text", () => {
  const bar = mounted({ accounts: [account(1, { displayName: "<img src=x>" })] });
  expect(bar.pressed()).toEqual(["<img src=x>"]);
  expect(bar.arrow.textContent).toContain("<img src=x>");
  expect(bar.element.querySelector("img")).toBeNull();
});

test("pictures are only loaded again when they change", () => {
  const avatarUrl = "https://tr.rbxcdn.com/a";
  const bar = mounted({ accounts: [account(1, { avatarUrl })], settings: { selected: [1] } });
  const pictures = () => [...bar.element.querySelectorAll("img")];
  const before = pictures();
  expect(before).toHaveLength(2);
  bar.send({ running: [running(1)] });
  expect(pictures()).toEqual(before);
  bar.send({ accounts: [account(1, { avatarUrl: "https://tr.rbxcdn.com/b" })] });
  expect(pictures().map((picture) => picture.src)).toEqual(Array(2).fill("https://tr.rbxcdn.com/b"));
});

test("whoever asks is told which place is in the bar, but only when it changes", async () => {
  const places: (number | null)[] = [];
  const bar = mounted({}, undefined, (placeId) => places.push(placeId));
  bar.send({ running: [running(1)] });
  bar.choosePlace(1819);
  bar.type("https://www.roblox.com/games/1819");
  bar.type("hello");
  await bar.pick("Crossroads");
  expect(places).toEqual([1818, 1819, null, 1818]);
});

test("the picture of a game is only loaded again when it changes", () => {
  const iconUrl = "https://tr.rbxcdn.com/a";
  const bar = mounted({ games: [{ ...game(1818, "Crossroads"), iconUrl }] });
  const picture = () => bar.element.querySelector<HTMLImageElement>("[role=option] img")!;
  const before = picture();
  expect(before.src).toBe(iconUrl);
  bar.type("18");
  bar.send({ running: [running(1)] });
  expect(picture()).toBe(before);
  bar.send({ games: [{ ...game(1818, "Crossroads"), iconUrl: "https://tr.rbxcdn.com/b" }] });
  expect(picture().src).toBe("https://tr.rbxcdn.com/b");
});

/** The bar with players that are 100 wide, three in a line, and how Rust answers. */
function sortable(change: Change = {}) {
  let answer = (_accounts: Account[]) => {};
  vi.mocked(api.orderAccounts)
    .mockReset()
    .mockImplementation(() => new Promise((done) => (answer = done)));
  const bar = mounted(change);
  layOut(bar.players, { room: 300, high: 96, width: () => 100 });
  const at = (x: number, y: number): [number, number] => [LIST.x + x, LIST.y + y];
  return {
    ...bar,
    names: () => [...bar.players.querySelectorAll(".name")].map((name) => name.textContent),
    main: () =>
      [...bar.players.querySelectorAll("button")]
        .filter((button) => button.textContent!.includes("Main"))
        .map((button) => button.querySelector(".name")!.textContent),
    said: () => bar.element.querySelector(".unseen[role=status]")!.textContent,
    /** Takes the first player and holds it in another place, counted from 0. */
    drag: (place: number) => {
      mouse("pointerdown", at(10, 10), { over: bar.players.firstElementChild! });
      mouse("pointermove", at(10 + 100 * (place % 3), 10 + 32 * Math.floor(place / 3)));
    },
    letGo: () => {
      mouse("pointerup", [0, 0]);
      bar.players.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1 }));
    },
    key: (name: string, key: string) => {
      const init = { key, ctrlKey: true, bubbles: true, cancelable: true };
      bar.player(name).focus();
      bar.player(name).dispatchEvent(new KeyboardEvent("keydown", init));
    },
    /** Rust has saved this order, or kept it. */
    answer: async (...userIds: number[]) => {
      answer(userIds.map((userId) => state.accounts.find((account) => account.userId === userId)!));
      await settled();
    },
  };
}
const asked = () => vi.mocked(api.orderAccounts).mock.calls.map(([userIds]) => userIds);

test("the first player is Main, but not one alone", () => {
  const bar = sortable();
  expect(bar.main()).toEqual(["Tester1"]);
  // Also if it has to log in again.
  bar.send({ accounts: [expired(2), account(1)] });
  expect(bar.main()).toEqual(["Tester2"]);
  bar.send({ accounts: [account(1)] });
  expect(bar.main()).toEqual([]);
});

test("letting go saves the new order, and it stays until Rust has answered", async () => {
  const bar = sortable();
  bar.drag(2);
  expect(bar.main()).toEqual(["Tester2"]);
  expect(bar.names()).toEqual(["Tester1", "Tester2", "Tester3"]);
  expect(asked()).toEqual([]);
  bar.letGo();
  expect(asked()).toEqual([[2, 3, 1]]);
  expect(bar.names()).toEqual(["Tester2", "Tester3", "Tester1"]);
  // It didn't select or deselect anybody.
  expect(selectedNow()).toEqual([1, 2]);

  // States that Rust made before it was saved. New accounts come last.
  bar.send({ running: [running(1)] });
  bar.send({ accounts: [...state.accounts, account(4)] });
  expect(bar.names()).toEqual(["Tester2", "Tester3", "Tester1", "Tester4"]);
  await bar.answer(2, 3, 1, 4);
  expect(bar.names()).toEqual(["Tester2", "Tester3", "Tester1", "Tester4"]);
  expect(bar.main()).toEqual(["Tester2"]);
});

test("the old order comes back if it can't be saved", async () => {
  const bar = sortable();
  bar.drag(1);
  bar.letGo();
  expect(bar.names()).toEqual(["Tester2", "Tester1", "Tester3"]);
  await bar.answer(1, 2, 3);
  expect(bar.names()).toEqual(["Tester1", "Tester2", "Tester3"]);
  expect(bar.main()).toEqual(["Tester1"]);

  const error = vi.spyOn(console, "error").mockImplementation(() => {});
  vi.mocked(api.orderAccounts).mockRejectedValueOnce("no answer");
  bar.key("Tester1", "ArrowRight");
  await settled();
  expect(error).toHaveBeenCalledWith("no answer");
  expect(bar.names()).toEqual(["Tester1", "Tester2", "Tester3"]);
});

test("a second order waits for the first, and only the last one counts", async () => {
  const bar = sortable();
  bar.key("Tester1", "ArrowRight");
  bar.key("Tester1", "ArrowRight");
  bar.key("Tester3", "ArrowLeft");
  expect(bar.names()).toEqual(["Tester3", "Tester2", "Tester1"]);
  expect(asked()).toEqual([[2, 1, 3]]);
  await bar.answer(2, 1, 3);
  expect(asked()).toEqual([[2, 1, 3], [3, 2, 1]]);
  expect(bar.names()).toEqual(["Tester3", "Tester2", "Tester1"]);
  await bar.answer(3, 2, 1);
  expect(asked()).toHaveLength(2);
  expect(bar.names()).toEqual(["Tester3", "Tester2", "Tester1"]);
});

test("Play waits until the order is saved, because the first one gets the window", async () => {
  const bar = sortable();
  bar.drag(1);
  bar.letGo();
  bar.playButton.click();
  await settled();
  expect(isOff(bar.playButton)).toBe(true);
  expect(api.play).not.toHaveBeenCalled();
  await bar.answer(2, 1, 3);
  expect(vi.mocked(api.play).mock.calls).toEqual([[[2, 1], "1818"]]);
});

test("after a move with the keys the focus stays, and the new place is said", () => {
  const bar = sortable();
  bar.key("Tester2", "ArrowRight");
  expect(bar.names()).toEqual(["Tester1", "Tester3", "Tester2"]);
  expect(document.activeElement).toBe(bar.player("Tester2"));
  expect(bar.said()).toBe("Tester2 is now 3 of 3");
  bar.key("Tester2", "ArrowLeft");
  bar.key("Tester2", "ArrowLeft");
  expect(document.activeElement).toBe(bar.player("Tester2"));
  expect(bar.said()).toBe("Tester2 is now 1 of 3, the main account");
});

test("a state during a drag changes the names but not the drag", () => {
  const bar = sortable();
  bar.drag(1);
  const copy = () => document.querySelector(".lifted")!;
  bar.send({ accounts: [account(1, { displayName: "Renamed" }), account(2), account(3)], running: [running(1)] });
  expect(copy().textContent).toBe("RRenamedRunning");
  expect(bar.main()).toEqual(["Tester2"]);
  bar.send({ accounts: [account(1), account(3), account(4)] });
  expect(bar.main()).toEqual(["Tester3"]);
  bar.letGo();
  expect(asked()).toEqual([[3, 1, 4]]);
});

test("a drag ends without a new order when its account is gone", () => {
  const bar = sortable();
  bar.drag(1);
  bar.send({ accounts: [account(2), account(3)] });
  expect(document.querySelector(".lifted")).toBeNull();
  bar.letGo();
  expect(asked()).toEqual([]);
  expect(bar.main()).toEqual(["Tester2"]);
});

test("the pictures in the bar and Select all follow the order", () => {
  const accounts = ["Ann", "Bob", "Cid"].map((displayName, i) => account(i + 1, { displayName }));
  const bar = sortable({ accounts });
  const faces = () => bar.arrow.querySelector(".faces")!.textContent;
  expect(faces()).toBe("AB");
  bar.key("Ann", "ArrowRight");
  expect(faces()).toBe("BA");
  bar.all.click();
  expect(faces()).toBe("BAC");
  expect(selectedNow()).toEqual([2, 1, 3]);
});

test("50 players can be sorted", () => {
  const accounts = Array.from({ length: 50 }, (_, i) => account(i + 1));
  const bar = sortable({ accounts });
  bar.key("Tester50", "ArrowUp");
  expect(asked()[0]).toHaveLength(50);
  expect(asked()[0].indexOf(50)).toBe(46);
  bar.drag(4);
  bar.letGo();
  expect(bar.names().slice(0, 6)).toEqual(["Tester2", "Tester3", "Tester4", "Tester5", "Tester1", "Tester6"]);
});

const crowd = (bar: { element: HTMLElement }) => {
  const note = bar.element.querySelector<HTMLElement>(".note")!;
  return note.hidden ? null : note.querySelector("p")!.textContent;
};
const anyway = (bar: { element: HTMLElement }) => bar.element.querySelector<HTMLElement>(".note button")!;

test("with more accounts than fit it asks first, and nothing starts before that", async () => {
  roomFor(1);
  const bar = mounted();
  bar.playButton.focus();
  bar.playButton.click();
  await settled();
  expect(api.play).not.toHaveBeenCalled();
  expect(crowd(bar)).toBe("This PC has room for about 1 more. 2 may slow it down or close Roblox.");
  expect(isOff(bar.playButton)).toBe(false);
  // Play itself asks again.
  bar.playButton.click();
  await settled();
  expect(api.play).not.toHaveBeenCalled();
  expect(crowd(bar)).not.toBeNull();
  anyway(bar).focus();
  anyway(bar).click();
  await settled();
  expect(vi.mocked(api.play).mock.calls).toEqual([[[1, 2], "1818"]]);
  expect(crowd(bar)).toBeNull();
  expect(document.activeElement).toBe(bar.playButton);
});

test("the question goes when something else would start", async () => {
  roomFor(0);
  const bar = mounted();
  const ask = async () => {
    bar.playButton.click();
    await settled();
    expect(crowd(bar)).toMatch(/^This PC has no room for more\. /);
  };
  await ask();
  bar.type("1819");
  expect(crowd(bar)).toBeNull();
  await ask();
  bar.player("Tester2").click();
  await settled();
  expect(crowd(bar)).toBeNull();
  await ask();
  bar.send({ settings: { selected: selectedNow() } });
  expect(crowd(bar)).not.toBeNull();
  bar.send({ running: [running(3)] });
  expect(crowd(bar)).toBeNull();
});

test("only accounts that don't run yet need room", async () => {
  roomFor(1);
  const bar = mounted({ running: [running(1)] });
  bar.playButton.click();
  await settled();
  expect(api.play).toHaveBeenCalledOnce();
  roomFor(0);
  bar.send({ running: [running(1), running(2)] });
  bar.playButton.click();
  await settled();
  // Rust says that they are running already.
  expect(api.play).toHaveBeenCalledTimes(2);
  expect(api.load).not.toHaveBeenCalled();
});

test("if nobody knows how many fit, Play plays", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.mocked(api.load).mockRejectedValue("no answer");
  const bar = mounted();
  bar.playButton.click();
  await settled();
  expect(api.play).toHaveBeenCalledOnce();
});

test("Play shows a ring while accounts start, and always says Play", () => {
  const bar = mounted();
  const isBusy = () => bar.playButton.hasAttribute("data-busy");
  expect(isBusy()).toBe(false);
  bar.send({ running: [{ ...running(3), phase: "starting" }] });
  expect(isBusy()).toBe(true);
  expect(bar.playButton.textContent).toBe("Play");
  // Others can be started meanwhile.
  expect(isOff(bar.playButton)).toBe(false);
  bar.send({ running: [{ ...running(3), phase: "joining" }] });
  expect(isBusy()).toBe(false);
});

test("accounts that are still starting need room too", async () => {
  roomFor(3);
  const starting = (userId: number): Running => ({ ...running(userId), phase: "starting" });
  const bar = mounted({ running: [starting(8), starting(9)] });
  bar.playButton.click();
  await settled();
  expect(api.play).not.toHaveBeenCalled();
  expect(crowd(bar)).toBe("This PC has room for about 1 more. 2 may slow it down or close Roblox.");
});
