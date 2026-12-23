import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { gamesPage } from "./games";
import { addGame, removeGame, type Game } from "./state";

vi.mock("./state", () => ({ addGame: vi.fn(), removeGame: vi.fn() }));

const game = (placeId: number, over: Partial<Game> = {}): Game => ({
  placeId,
  universeId: 1,
  name: `Game ${placeId}`,
  iconUrl: null,
  ...over,
});
const three = [game(1), game(2), game(3)];

beforeEach(() => {
  vi.useFakeTimers();
  vi.mocked(addGame).mockReset().mockResolvedValue(true);
  vi.mocked(removeGame).mockReset().mockResolvedValue();
  // jsdom has no layout.
  Element.prototype.scrollIntoView = vi.fn();
});

afterEach(() => {
  vi.runAllTimers();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

/** Lets answers arrive, but no time pass. */
const settled = () => vi.advanceTimersByTimeAsync(0);

/** The page with something outside of it, and what a person sees and does there. */
function mounted(games: Game[] = three) {
  const choose = vi.fn();
  const page = gamesPage(choose);
  const outside = document.createElement("button");
  document.body.replaceChildren(page.element, outside);
  const send = (games: Game[]) => page.show({ games: structuredClone(games) });
  send(games);

  const field = page.element.querySelector("input")!;
  const rows = () => [...page.element.querySelectorAll<HTMLElement>("li:not([data-out])")];
  const button = (row: number, name: string) =>
    [...rows()[row].querySelectorAll("button")].find((button) => button.textContent === name)!;
  return {
    ...page,
    choose,
    outside,
    send,
    field,
    rows,
    button,
    add: page.element.querySelector<HTMLButtonElement>(".addg button")!,
    empty: page.element.querySelector<HTMLElement>(".empty")!,
    names: () => rows().map((row) => row.querySelector(".name")!.textContent),
    selected: () => rows().flatMap((row, i) => (row.textContent!.includes("Selected") ? [i] : [])),
    type: (text: string) => {
      field.focus();
      field.value = text;
    },
    enter: (repeat = false) =>
      field.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", repeat, bubbles: true })),
  };
}

/** A click with the mouse. `.click()` is one with a key. */
const mouse = (element: HTMLElement, detail = 1) => {
  element.focus();
  element.dispatchEvent(new MouseEvent("click", { bubbles: true, detail }));
};

/** An answer from Rust that comes when the test says so. */
function answer() {
  let give = (_added: boolean) => {};
  vi.mocked(addGame).mockReturnValueOnce(new Promise((done) => (give = done)));
  return async (added: boolean) => {
    give(added);
    await settled();
  };
}

test("without games it says so", () => {
  const { empty, send, field } = mounted([]);
  expect(empty.hidden).toBe(false);
  expect(empty.querySelector("b")!.textContent).toBe("No games saved");
  expect(empty.querySelector("p")!.textContent).toBe("Add one with its place ID or link.");
  expect(field.placeholder).toBe("Place ID or game link");
  send(three);
  expect(empty.hidden).toBe(true);
});

test("a game has its name and place ID, and a name from Roblox stays text", () => {
  const { rows } = mounted([game(1818, { name: "<img src=x onerror=alert(1)>" })]);
  expect(rows()[0].textContent).toContain("<img src=x onerror=alert(1)>");
  expect(rows()[0].textContent).toContain("1818");
  expect(rows()[0].querySelector("img")).toBeNull();
});

test("only a picture of Roblox is loaded, otherwise there is the initial", () => {
  const { rows } = mounted([
    game(1, { iconUrl: "https://tr.rbxcdn.com/icon" }),
    game(2, { iconUrl: "https://example.com/icon" }),
    game(3, { iconUrl: "http://tr.rbxcdn.com/icon" }),
  ]);
  const pictures = rows().map((row) => row.querySelector("img")?.src);
  expect(pictures).toEqual(["https://tr.rbxcdn.com/icon", undefined, undefined]);
  expect(rows()[1].querySelector(".th")!.textContent).toBe("G");
});

test("Add and Enter both add what was typed, and the field is empty after that", async () => {
  const { type, add, enter, field } = mounted();
  type("1818");
  mouse(add);
  await settled();
  expect(addGame).toHaveBeenLastCalledWith("1818");
  expect(field.value).toBe("");
  type("https://www.roblox.com/games/1819");
  enter();
  await settled();
  expect(addGame).toHaveBeenLastCalledWith("https://www.roblox.com/games/1819");
  expect(field.value).toBe("");
});

test("while a game is looked up, the button says so and nothing else is added", async () => {
  const give = answer();
  const { type, add, enter, field } = mounted();
  type("1818");
  enter();
  expect(add.textContent).toBe("Looking up…");
  expect(add.getAttribute("aria-disabled")).toBe("true");
  expect(field.readOnly).toBe(true);
  enter();
  mouse(add);
  expect(addGame).toHaveBeenCalledOnce();
  await give(true);
  expect(add.textContent).toBe("Add");
  expect(add.getAttribute("aria-disabled")).toBe("false");
  expect(field.readOnly).toBe(false);
});

test("a game that couldn't be added keeps the text, and the field gets the focus", async () => {
  vi.mocked(addGame).mockResolvedValue(false);
  const { type, add, field } = mounted();
  type("hello");
  mouse(add);
  await settled();
  expect(field.value).toBe("hello");
  expect(document.activeElement).toBe(field);
});

test("the same if Rust doesn't answer", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.mocked(addGame).mockRejectedValue("no answer");
  const { type, add, field } = mounted();
  type("1818");
  mouse(add);
  await settled();
  expect(field.value).toBe("1818");
  expect(document.activeElement).toBe(field);
  expect(add.getAttribute("aria-disabled")).toBe("false");
});

test("the focus isn't taken from where the person has gone on", async () => {
  const give = answer();
  const { type, enter, outside } = mounted();
  type("hello");
  enter();
  outside.focus();
  await give(false);
  expect(document.activeElement).toBe(outside);
});

test("a held Enter and a double-click add once", async () => {
  const { type, enter, add } = mounted();
  type("1818");
  enter();
  await settled();
  enter(true);
  mouse(add, 2);
  expect(addGame).toHaveBeenCalledOnce();
});

test("a game that is saved already isn't there twice, and its row lights up for a moment", async () => {
  const { type, add, send, names, rows } = mounted();
  type("2");
  mouse(add);
  await settled();
  send([game(1), game(2, { name: "New name" }), game(3)]);
  expect(names()).toEqual(["Game 1", "New name", "Game 3"]);
  const lit = () => rows().map((row) => row.hasAttribute("data-lit"));
  expect(lit()).toEqual([false, true, false]);
  expect(rows()[1].scrollIntoView).toHaveBeenCalled();
  vi.advanceTimersByTime(2000);
  expect(lit()).toEqual([false, false, false]);
});

test.each(["before", "after"])("a new game comes into view, its state %s the answer", async (when) => {
  const give = answer();
  const { type, enter, send, rows } = mounted();
  type("4");
  enter();
  if (when === "before") send([...three, game(4)]);
  await give(true);
  if (when === "after") send([...three, game(4)]);
  expect(Element.prototype.scrollIntoView).toHaveBeenCalledOnce();
  expect(vi.mocked(Element.prototype.scrollIntoView).mock.contexts[0]).toBe(rows()[3]);
  expect(rows()[3].hasAttribute("data-lit")).toBe(false);
});

test("several new ones all fade in, but none at the first drawing", () => {
  const marked: number[] = [];
  // Measuring one computes the styles of all, so all have to be marked by then.
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(() => {
    marked.push(document.querySelectorAll("[data-new]").length);
    return new DOMRect();
  });
  const { send } = mounted();
  expect(marked).toEqual([]);
  send([...three, game(4), game(5)]);
  expect(marked).toEqual([2]);
});

test("Select puts the game into the play bar, and what is in there is marked", () => {
  const { button, choose, setChosen, selected } = mounted();
  expect(selected()).toEqual([]);
  button(1, "Select").click();
  expect(choose).toHaveBeenCalledExactlyOnceWith(2);
  setChosen(2);
  expect(selected()).toEqual([1]);
  setChosen(3);
  expect(selected()).toEqual([2]);
  setChosen(1234);
  expect(selected()).toEqual([]);
});

test("the mark also comes to a game that is saved later", () => {
  const { setChosen, send, selected } = mounted([]);
  setChosen(2);
  send(three);
  expect(selected()).toEqual([1]);
});

test("Remove removes at once, but not twice with a double-click", () => {
  const { button } = mounted();
  mouse(button(0, "Remove"));
  mouse(button(1, "Remove"), 2);
  expect(removeGame).toHaveBeenCalledExactlyOnceWith(1);
});

test("after removing, the focus goes to the next row, then to the one before, then to the field", () => {
  const { button, send, rows, field } = mounted();
  button(1, "Remove").focus();
  send([game(1), game(3)]);
  expect(document.activeElement).toBe(rows()[1]);
  expect(rows()[1].textContent).toContain("Game 3");
  send([game(1)]);
  expect(document.activeElement).toBe(rows()[0]);
  send([]);
  expect(document.activeElement).toBe(field);
});

/** Whether a press there would take the focus. */
const takesFocus = (element: Element, detail: number) =>
  element.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true, detail }));

test("the second press on a row that goes doesn't take the focus from the next one", () => {
  const { button, send, element, rows, empty } = mounted();
  mouse(button(0, "Remove"));
  send([game(2), game(3)]);
  expect(document.activeElement).toBe(rows()[0]);
  // The row on its way out is inert, so the list gets the press.
  const list = element.querySelector("ul")!;
  expect(takesFocus(list, 1)).toBe(false);
  expect(takesFocus(list, 2)).toBe(false);
  // Or the row that came up, or what comes after the last one.
  vi.advanceTimersByTime(200);
  expect(takesFocus(rows()[0].querySelector(".num")!, 2)).toBe(false);
  expect(takesFocus(empty, 2)).toBe(false);
  // Everything else works as always, like marking a place ID.
  expect(takesFocus(rows()[0].querySelector(".num")!, 1)).toBe(true);
  vi.advanceTimersByTime(2000);
  expect(takesFocus(rows()[0].querySelector(".num")!, 2)).toBe(true);
});

test("the button says only once that a game is selected", () => {
  const { setChosen, rows } = mounted();
  setChosen(2);
  const buttons = rows().map((row) => row.querySelector("button")!);
  expect(buttons.map((button) => button.getAttribute("aria-label"))).toEqual([
    "Select Game 1",
    "Selected Game 2",
    "Select Game 3",
  ]);
  expect(buttons.some((button) => button.hasAttribute("aria-pressed"))).toBe(false);
});

test("a removed row fades out after the mouse and is gone at once after a key", () => {
  const { button, send, element, empty } = mounted([game(1), game(2)]);
  mouse(button(0, "Remove"));
  send([game(2)]);
  expect(element.querySelectorAll("li")).toHaveLength(2);
  vi.advanceTimersByTime(130);
  expect(element.querySelectorAll("li")).toHaveLength(1);
  button(0, "Remove").click();
  send([]);
  expect(element.querySelectorAll("li")).toHaveLength(0);
  expect(empty.hidden).toBe(false);
});

test("a state from Rust keeps the rows, the focus and the text", () => {
  const { send, rows, type, field, button } = mounted();
  type("18");
  const before = rows();
  send([game(1), game(2, { name: "Another name" }), game(3), game(4)]);
  expect(rows().slice(0, 3)).toEqual(before);
  expect(document.activeElement).toBe(field);
  expect(field.value).toBe("18");
  const select = button(1, "Select");
  select.focus();
  send([game(2), game(3), game(1)]);
  expect(document.activeElement).toBe(select);
});
