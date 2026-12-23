import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { layOut, LIST, mouse, movedBy } from "./dev/fake-layout";
import { h } from "./dom";
import { lines, nearest, reorder } from "./reorder";

/** The widths of a to e. Three stand in the first line, two in the second. */
const WIDTHS: Record<string, number> = { a: 100, b: 60, c: 120, d: 80, e: 100 };

let frames: FrameRequestCallback[];

beforeEach(() => {
  frames = [];
  vi.stubGlobal("requestAnimationFrame", (frame: FrameRequestCallback) => frames.push(frame));
});

afterEach(() => {
  // Ends a drag that is left over.
  window.dispatchEvent(new Event("blur"));
  // The lists of earlier tests still listen.
  mouse("pointerdown", [0, 0]);
  document.body.replaceChildren();
  vi.unstubAllGlobals();
});

function mounted(names = "abcde", { room = 300, high = 64 } = {}) {
  const clicked: string[] = [];
  const previews: string[] = [];
  const sorted: string[] = [];
  const list = h("div");
  const add = (name: string) =>
    list.append(h("button", { onclick: () => clicked.push(name) }, h("span", {}, name)));
  for (const name of names) add(name);
  document.body.replaceChildren(list);
  layOut(list, { room, high, width: (child) => WIDTHS[child.textContent![0]] ?? 100 });

  const textOf = (items: Iterable<Element>) => [...items].map((item) => item.textContent).join("");
  const sorting = reorder(list, {
    preview: (items) => previews.push(textOf(items)),
    sort: (items, moved) => {
      sorted.push(`${textOf(items)} ${moved.textContent}`);
      list.append(...items);
    },
  });
  const item = (name: string) => [...list.children].find((one) => one.textContent === name) as HTMLElement;
  /** Where one is seen in the list. */
  const at = (name: string) => {
    const { x, y } = item(name).getBoundingClientRect();
    return [x - LIST.x, y - LIST.y];
  };
  const preview = () => previews[previews.length - 1];
  const copy = () => document.querySelector<HTMLElement>(".lifted");
  /** Presses 10 px inside of one. */
  const press = (name: string, init = {}) => {
    const [x, y] = at(name);
    mouse("pointerdown", point(x + 10, y + 10), { over: item(name).firstElementChild!, ...init });
  };
  /** Holds the corner of the pressed one there. */
  const move = (x: number, y: number, init = {}) => mouse("pointermove", point(x + 10, y + 10), init);
  const release = (over: Element = list) => {
    mouse("pointerup", [0, 0], { over });
    over.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1 }));
  };
  return { list, sorting, clicked, previews, preview, sorted, add, item, at, copy, press, move, release, order: () => textOf(list.children) };
}

/** A place in the list as one in the window. */
const point = (x: number, y: number): [number, number] => [LIST.x + x, LIST.y + y];
const key = (on: Element, name: string, init: KeyboardEventInit = {}) => {
  const event = new KeyboardEvent("keydown", { key: name, bubbles: true, cancelable: true, ...init });
  on.dispatchEvent(event);
  return event.defaultPrevented;
};

test("lines wrap where the page wraps them", () => {
  expect(lines([100, 100, 88], 300, 6, 38)).toEqual([{ x: 0, y: 0 }, { x: 106, y: 0 }, { x: 212, y: 0 }]);
  expect(lines([100, 100, 89, 400, 10], 300, 6, 38)).toEqual([
    { x: 0, y: 0 },
    { x: 106, y: 0 },
    { x: 0, y: 38 },
    { x: 0, y: 76 },
    { x: 0, y: 114 },
  ]);
});

test("the nearest place is in the nearest line, however far that is to the side", () => {
  const places = [{ x: 0, y: 0 }, { x: 200, y: 0 }, { x: 0, y: 38 }];
  expect(nearest(places, { x: 120, y: 10 })).toBe(1);
  expect(nearest(places, { x: 500, y: 30 })).toBe(2);
});

test("a drag begins after 5 px, and a click before that still counts", () => {
  const page = mounted();
  page.press("b");
  page.move(103, 3.9);
  expect(page.copy()).toBeNull();
  page.release(page.item("b"));
  expect(page.clicked).toEqual(["b"]);

  page.press("b");
  page.move(103, 4);
  expect(page.copy()!.textContent).toBe("b");
  expect(page.item("b").hasAttribute("data-lifted")).toBe(true);
  page.release(page.item("b"));
  expect(page.clicked).toEqual(["b"]);
  expect(page.sorted).toEqual([]);
});

test("the click after a drag is the only one that is lost", () => {
  const page = mounted();
  page.press("a");
  page.move(200, 0);
  page.release(page.item("a"));
  expect(page.clicked).toEqual([]);
  // Enter also clicks, without a press.
  page.item("a").click();
  page.press("c");
  page.release(page.item("c"));
  expect(page.clicked).toEqual(["a", "c"]);
});

test("the dragged one stays at the pointer, also outside of the list", () => {
  const page = mounted();
  page.press("a");
  for (const [x, y] of [[7, 0], [-90, -300], [1000.5, 700]]) {
    page.move(x, y);
    expect(movedBy(page.copy()!)).toEqual({ x: LIST.x + x, y: LIST.y + y });
  }
});

test("the others stand where they will stand after letting go, across lines", () => {
  const page = mounted();
  // From a b c | d e to b c d | e a.
  page.press("a");
  page.move(150, 32);
  expect(page.preview()).toBe("bcdea");
  const seen = Object.fromEntries([..."bcde"].map((name) => [name, page.at(name)]));
  expect(seen).toEqual({ b: [0, 0], c: [60, 0], d: [180, 0], e: [0, 32] });
  page.release();
  expect(page.sorted).toEqual(["bcdea a"]);
  expect(page.order()).toBe("bcdea");
  for (const [name, place] of Object.entries(seen)) expect(page.at(name)).toEqual(place);
  expect(page.at("a")).toEqual([100, 32]);
  expect(page.copy()).toBeNull();
});

test("dragging back up puts it into the first place", () => {
  const page = mounted();
  page.press("e");
  page.move(-20, -10);
  expect(page.previews).toEqual(["eabcd"]);
  page.move(90, 0);
  expect(page.previews).toEqual(["eabcd", "aebcd"]);
  page.move(80, 0);
  page.move(0, 0);
  page.release();
  expect(page.sorted).toEqual(["eabcd e"]);
});

test("letting go in the old place sorts nothing", () => {
  const page = mounted();
  page.press("a");
  page.move(200, 0);
  page.move(2, 1);
  page.release();
  expect(page.sorted).toEqual([]);
  expect(page.preview()).toBe("abcde");
  expect(page.order()).toBe("abcde");
});

const endings: Record<string, () => void> = {
  Escape: () => key(document.body, "Escape"),
  "the window loses the focus": () => window.dispatchEvent(new Event("blur")),
  "the window gets another size": () => window.dispatchEvent(new Event("resize")),
  "the pointer is cancelled": () => mouse("pointercancel", [0, 0]),
  "the right button is pressed": () => mouse("pointermove", point(200, 0), { button: 2, buttons: 3 }),
  "the button was let go unnoticed": () => mouse("pointermove", point(200, 0), { buttons: 0 }),
  "the capture is lost": () =>
    document.querySelector("div")!.dispatchEvent(new Event("lostpointercapture", { bubbles: true })),
};
for (const [name, ends] of Object.entries(endings)) {
  test(`it goes back when ${name}`, () => {
    const page = mounted();
    page.press("a");
    page.move(200, 0);
    expect(page.preview()).not.toBe("abcde");
    ends();
    expect(page.copy()).toBeNull();
    expect(page.preview()).toBe("abcde");
    for (const item of page.list.children) {
      expect(movedBy(item)).toEqual({ x: 0, y: 0 });
      expect(item.hasAttribute("data-lifted")).toBe(false);
    }
    // The button is still down.
    page.move(100, 32);
    page.release(page.item("a"));
    expect(page.copy()).toBeNull();
    expect(page.clicked).toEqual([]);
    expect(page.sorted).toEqual([]);
  });
}

test("Escape is only taken while something is dragged", () => {
  const page = mounted();
  const heard = vi.fn();
  document.body.addEventListener("keydown", heard);
  page.press("a");
  key(page.item("a"), "Escape");
  expect(heard).toHaveBeenCalledOnce();
  page.move(200, 0);
  key(page.item("a"), "Escape");
  key(page.item("a"), "Escape");
  expect(heard).toHaveBeenCalledTimes(2);
  document.body.removeEventListener("keydown", heard);
});

test("the right button opens no menu while it ends a drag", () => {
  const page = mounted();
  const menu = (button: number) => {
    const event = new MouseEvent("contextmenu", { bubbles: true, cancelable: true, button });
    page.list.dispatchEvent(event);
    return !event.defaultPrevented;
  };
  expect(menu(2)).toBe(true);
  page.press("a");
  page.move(200, 0);
  mouse("pointermove", point(200, 0), { button: 2, buttons: 3 });
  expect(menu(2)).toBe(false);
  // The menu key.
  expect(menu(0)).toBe(true);
  mouse("pointerdown", [0, 0], { button: 2, buttons: 2 });
  expect(menu(2)).toBe(true);
});

test("other buttons and other fingers don't drag", () => {
  const page = mounted();
  page.press("a", { button: 2, buttons: 2 });
  page.move(200, 0, { buttons: 2 });
  page.press("a", { isPrimary: false });
  page.move(200, 0);
  expect(page.copy()).toBeNull();

  page.press("a");
  page.press("b", { pointerId: 2, isPrimary: false });
  page.move(200, 0, { pointerId: 2 });
  expect(page.copy()).toBeNull();
  page.move(200, 0);
  expect(page.copy()!.textContent).toBe("a");
  mouse("pointerup", [0, 0], { pointerId: 2 });
  expect(page.copy()).not.toBeNull();
});

test("the list takes a finger from the item", () => {
  const page = mounted();
  page.press("a", { pointerType: "touch" });
  page.move(200, 0);
  page.item("a").dispatchEvent(new Event("lostpointercapture", { bubbles: true }));
  expect(page.copy()).not.toBeNull();
});

test("one alone can't be dragged", () => {
  const page = mounted("a");
  page.press("a");
  page.move(200, 0);
  expect(page.copy()).toBeNull();
  expect(key(page.item("a"), "ArrowRight", { ctrlKey: true })).toBe(true);
  expect(page.sorted).toEqual([]);
});

test("a change during a drag only changes what is new", () => {
  const page = mounted();
  page.press("a");
  page.move(150, 0);
  const before = [..."bcde"].map(page.at);
  page.sorting.change(() => page.item("a").toggleAttribute("data-running", true));
  expect(page.copy()!.firstElementChild!.hasAttribute("data-running")).toBe(true);
  expect([..."bcde"].map(page.at)).toEqual(before);
  expect(movedBy(page.copy()!)).toEqual({ x: LIST.x + 150, y: LIST.y });
});

test("one that goes or comes during a drag makes the others stand right again", () => {
  const page = mounted();
  page.press("a");
  page.move(150, 0);
  expect(page.preview()).toBe("bcade");
  page.sorting.change(() => page.item("b").remove());
  // c a d | e
  expect(page.preview()).toBe("cade");
  expect(page.at("c")).toEqual([0, 0]);
  expect(page.at("d")).toEqual([220, 0]);
  page.sorting.change(() => page.add("f"));
  expect(page.preview()).toBe("cadef");
  page.release();
  expect(page.sorted).toEqual(["cadef a"]);
});

test("the drag ends when the dragged one is gone", () => {
  const page = mounted();
  page.press("a");
  page.move(150, 0);
  page.sorting.change(() => page.item("a").remove());
  expect(page.copy()).toBeNull();
  expect(page.at("b")).toEqual([0, 0]);
  page.move(200, 0);
  page.release();
  expect(page.sorted).toEqual([]);
  // And the next one works.
  page.press("b");
  page.move(150, 0);
  page.release();
  expect(page.sorted).toHaveLength(1);
});

test("at the edge the list scrolls, faster further out, and the place follows", () => {
  const page = mounted("a".repeat(20) + "b", { room: 300, high: 96 });
  const frame = (time: number) => frames.splice(0).forEach((frame) => frame(time));
  const scrolled = (ms: number) => {
    const before = page.list.scrollTop;
    for (let time = 0; time <= ms; time += 10) frame(time);
    return page.list.scrollTop - before;
  };
  page.press("a");
  page.move(0, 40);
  expect(frames).toHaveLength(0);
  page.move(0, 80);
  const slow = scrolled(100);
  expect(slow).toBeGreaterThan(0);
  page.move(0, 200);
  expect(scrolled(100)).toBeGreaterThan(2 * slow);
  page.list.dispatchEvent(new Event("scroll"));
  expect(page.previews.length).toBeGreaterThan(1);

  // Back in the middle it stops.
  page.move(0, 40);
  frame(0);
  expect(frames).toHaveLength(0);
  page.move(0, -60);
  expect(scrolled(50)).toBeLessThan(0);
  key(document.body, "Escape");
  frame(0);
  expect(frames).toHaveLength(0);
});

test("held near the edge it doesn't scroll before it moves that way", () => {
  const page = mounted("a".repeat(20) + "b", { room: 300, high: 40 });
  mouse("pointerdown", point(10, 31), { over: page.list.firstElementChild! });
  mouse("pointermove", point(40, 30));
  expect(page.copy()).not.toBeNull();
  expect(frames).toHaveLength(0);
  mouse("pointermove", point(40, 36));
  expect(frames).toHaveLength(1);
});

test("Ctrl and the arrow keys move one by a place or by a line", () => {
  const page = mounted();
  const press = (name: string, arrow: string) => key(page.item(name), arrow, { ctrlKey: true });
  expect(press("b", "ArrowRight")).toBe(true);
  expect(page.order()).toBe("acbde");
  press("b", "ArrowLeft");
  expect(page.order()).toBe("abcde");
  press("b", "ArrowDown");
  expect(page.order()).toBe("acdeb");
  press("b", "ArrowUp");
  expect(page.order()).toBe("abcde");
  expect(page.sorted).toHaveLength(4);
  expect(page.copy()).toBeNull();
  for (const item of page.list.children) expect(movedBy(item)).toEqual({ x: 0, y: 0 });
});

test("at the ends the keys do nothing, and other keys are left alone", () => {
  const page = mounted();
  for (const arrow of ["ArrowLeft", "ArrowUp"]) {
    expect(key(page.item("a"), arrow, { ctrlKey: true })).toBe(true);
  }
  for (const arrow of ["ArrowRight", "ArrowDown"]) key(page.item("e"), arrow, { ctrlKey: true });
  expect(key(page.item("a"), "ArrowRight")).toBe(false);
  expect(key(page.item("a"), "ArrowRight", { ctrlKey: true, shiftKey: true })).toBe(false);
  expect(key(page.item("a"), "a", { ctrlKey: true })).toBe(false);
  expect(page.sorted).toEqual([]);
});

test("the keys do nothing during a drag", () => {
  const page = mounted();
  page.press("a");
  page.move(150, 0);
  key(page.item("a"), "ArrowRight", { ctrlKey: true });
  page.item("a").click();
  expect(page.sorted).toEqual([]);
  expect(page.clicked).toEqual([]);
});

test("50 can be sorted, and a move reads the size of no element again", () => {
  const page = mounted("abcde".repeat(10), { room: 700, high: 96 });
  page.press("a");
  page.move(10, 0);
  const read = vi.spyOn(Element.prototype, "getBoundingClientRect");
  for (let x = 0; x < 600; x += 10) page.move(x, 40);
  // Only where the list is.
  expect(new Set(read.mock.contexts)).toEqual(new Set([page.list]));
  expect(page.previews.length).toBeGreaterThan(5);
  page.release();
  expect(page.sorted).toHaveLength(1);
  expect(page.order()).toHaveLength(50);
});
