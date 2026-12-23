import { beforeEach, expect, test, vi } from "vitest";
import { h } from "./dom";
import { LISTENERS, menu, type Entry } from "./menu";

const entry = (label: string, over: Partial<Entry> = {}): Entry => ({
  icon: "check",
  label,
  isOff: false,
  act: vi.fn(),
  ...over,
});

beforeEach(() => {
  // jsdom has no layout.
  Element.prototype.scrollTo = vi.fn();
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
});

/** Some frames: Zag moves the focus in the next one. */
const settled = async () => {
  for (let i = 0; i < 4; i++) await new Promise((done) => requestAnimationFrame(done));
  await new Promise((done) => setTimeout(done));
};

/** Two buttons with one menu in a page, and what a person sees and does there. */
async function mounted(
  one: Entry[][] = [[entry("Copy"), entry("Move")], [entry("Delete")]],
  two: Entry[][] = [[entry("Print")]],
) {
  const dots = menu();
  const entries = [one, two];
  const [first, second] = entries.map((_, i) => dots.button(() => entries[i]));
  first.element.ariaLabel = "Actions for one";
  const area = h("div", { oncontextmenu: second.open }, "Two", second.element);
  const outside = h("button");
  document.body.replaceChildren(first.element, area, outside, dots.element);
  await settled();

  const list = dots.element.querySelector<HTMLElement>("[role=menu]")!;
  const labels = (selector: string) =>
    [...list.querySelectorAll(selector)].map((element) => element.textContent);
  const item = (label: string) =>
    [...list.querySelectorAll<HTMLElement>("[role=menuitem]")].find(
      ({ textContent }) => textContent === label,
    )!;
  return {
    dots,
    first,
    second,
    area,
    outside,
    list,
    item,
    entries,
    isOpen: () => !list.hidden,
    labels: () => labels("[role=menuitem]"),
    lit: () => labels("[data-highlighted]"),
    /** How far from the left the menu stands. */
    left: () => list.parentElement!.style.getPropertyValue("--x"),
    click: async (element: HTMLElement) => {
      element.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, pointerType: "mouse" }));
      element.focus();
      element.click();
      await settled();
    },
    /** With the right button of the mouse, or without one as the keyboard does it. */
    contextMenu: async (element: HTMLElement, button = 2) => {
      const event = new MouseEvent("contextmenu", {
        button,
        clientX: 40,
        clientY: 30,
        bubbles: true,
        cancelable: true,
      });
      element.dispatchEvent(event);
      await settled();
      return event.defaultPrevented;
    },
    /** Presses a key where the focus is. */
    key: async (key: string) => {
      const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true });
      document.activeElement!.dispatchEvent(event);
      await settled();
    },
  };
}

test("a click opens the menu, and a click in it does what it says", async () => {
  const page = await mounted();
  const button = page.first.element;
  expect(page.isOpen()).toBe(false);
  expect(button.getAttribute("aria-haspopup")).toBe("menu");
  await page.click(button);
  expect(page.isOpen()).toBe(true);
  expect(button.getAttribute("aria-expanded")).toBe("true");
  expect(page.second.element.getAttribute("aria-expanded")).toBe("false");
  expect(page.labels()).toEqual(["Copy", "Move", "Delete"]);
  expect(page.lit()).toEqual([]);
  // A line between the groups.
  expect([...page.list.children].map((child) => child.getAttribute("role"))).toEqual([
    "menuitem",
    "menuitem",
    "separator",
    "menuitem",
  ]);

  await page.click(page.item("Move"));
  expect(page.entries[0][0][1].act).toHaveBeenCalledOnce();
  expect(page.entries[0][0][0].act).not.toHaveBeenCalled();
  expect(page.isOpen()).toBe(false);
  expect(document.activeElement).toBe(button);
});

test("an entry can say where the focus goes", async () => {
  const page = await mounted();
  vi.mocked(page.entries[0][0][0].act).mockReturnValue(page.outside);
  await page.click(page.first.element);
  await page.click(page.item("Copy"));
  expect(document.activeElement).toBe(page.outside);
  await page.click(page.first.element);
  await page.click(page.item("Move"));
  expect(document.activeElement).toBe(page.first.element);
});

test("the menu has the name of its button", async () => {
  const page = await mounted();
  await page.click(page.first.element);
  const name = document.getElementById(page.list.getAttribute("aria-labelledby")!)!;
  expect(name.ariaLabel).toBe("Actions for one");
});

test("the keyboard opens it, skips what is off and goes back to the button", async () => {
  const page = await mounted([[entry("Copy"), entry("Move", { isOff: true })], [entry("Delete")]]);
  const button = page.first.element;
  button.focus();
  await page.key("Enter");
  expect(page.isOpen()).toBe(true);
  expect(page.lit()).toEqual(["Copy"]);
  await page.key("ArrowDown");
  expect(page.lit()).toEqual(["Delete"]);
  await page.key("Escape");
  expect(page.isOpen()).toBe(false);
  expect(document.activeElement).toBe(button);

  await page.key("ArrowDown");
  await page.key("End");
  await page.key("Enter");
  expect(page.entries[0][1][0].act).toHaveBeenCalledOnce();
  expect(page.isOpen()).toBe(false);
  expect(document.activeElement).toBe(button);
});

test("Tab, the wheel and a click somewhere else close it", async () => {
  const page = await mounted();
  await page.click(page.first.element);
  await page.key("Tab");
  expect(page.isOpen()).toBe(false);
  expect(document.activeElement).toBe(page.first.element);

  await page.click(page.first.element);
  page.list.dispatchEvent(new WheelEvent("wheel", { bubbles: true }));
  await settled();
  expect(page.isOpen()).toBe(true);
  page.outside.dispatchEvent(new WheelEvent("wheel", { bubbles: true }));
  await settled();
  expect(page.isOpen()).toBe(false);

  await page.click(page.first.element);
  await page.click(page.outside);
  expect(page.isOpen()).toBe(false);
});

test("an entry that is off can be seen, but does nothing", async () => {
  const page = await mounted([[entry("Copy", { isOff: true }), entry("Move")]]);
  await page.click(page.first.element);
  expect(page.item("Copy").getAttribute("aria-disabled")).toBe("true");
  expect(page.item("Move").getAttribute("aria-disabled")).not.toBe("true");
  await page.click(page.item("Copy"));
  expect(page.entries[0][0][0].act).not.toHaveBeenCalled();
  expect(page.isOpen()).toBe(true);
});

test("a right click opens it at the pointer, and closes it for another button", async () => {
  const page = await mounted();
  await page.click(page.first.element);
  expect(await page.contextMenu(page.area)).toBe(true);
  expect(page.isOpen()).toBe(true);
  expect(page.labels()).toEqual(["Print"]);
  expect(page.lit()).toEqual([]);
  expect(page.second.element.getAttribute("aria-expanded")).toBe("true");
  expect(document.activeElement).toBe(page.list);
  expect(page.left()).toBe("40px");
  // The next click on a button is for that one, and at that one.
  await page.click(page.first.element);
  expect(page.left()).not.toBe("40px");
  expect(page.labels()).toEqual(["Copy", "Move", "Delete"]);
  expect(page.isOpen()).toBe(true);
});

test("nothing is lit in the menu of another row", async () => {
  const page = await mounted();
  await page.click(page.first.element);
  await page.key("ArrowDown");
  expect(page.lit()).toEqual(["Copy"]);
  await page.contextMenu(page.area);
  expect(page.labels()).toEqual(["Print"]);
  expect(page.lit()).toEqual([]);
});

test("an open menu stays where it is when its button moves", () => {
  // jsdom can't show it: it would slide, and a click would hit another entry.
  expect(LISTENERS).toMatchObject({ layoutShift: false, elementResize: false });
});

test("the menu key lights the first entry", async () => {
  const page = await mounted(undefined, [[entry("Print", { isOff: true }), entry("Send")]]);
  page.second.element.focus();
  expect(await page.contextMenu(page.second.element, 0)).toBe(true);
  expect(page.isOpen()).toBe(true);
  expect(page.lit()).toEqual(["Send"]);
  await page.key("Escape");
  expect(document.activeElement).toBe(page.second.element);
});

test("an open menu follows what changes, with the same elements", async () => {
  const page = await mounted();
  await page.click(page.first.element);
  await page.key("ArrowDown");
  expect(page.lit()).toEqual(["Copy"]);
  const copy = page.item("Copy");
  page.entries[0] = [[entry("Copy all"), entry("Move", { isOff: true })], [entry("Delete")]];
  page.dots.refresh();
  await settled();
  expect(page.isOpen()).toBe(true);
  expect(page.item("Copy all")).toBe(copy);
  expect(page.lit()).toEqual(["Copy all"]);
  // What it does now, not what it did when it was opened.
  await page.key("Enter");
  expect(page.entries[0][0][0].act).toHaveBeenCalledOnce();
});

test("a click does what the entry said when it was pressed", async () => {
  const page = await mounted();
  const press = (label: string) =>
    page.item(label).dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, pointerType: "mouse" }));
  const changeTo = async (entries: Entry[][]) => {
    page.entries[0] = entries;
    page.dots.refresh();
    await settled();
  };
  const [show, hide] = [entry("Show"), entry("Hide")];
  await changeTo([[show]]);
  await page.click(page.first.element);
  press("Show");
  await changeTo([[hide]]);
  page.item("Hide").click();
  await settled();
  expect(show.act).toHaveBeenCalledOnce();
  expect(hide.act).not.toHaveBeenCalled();

  // But not if it can't be done anymore.
  await changeTo([[show]]);
  await page.click(page.first.element);
  press("Show");
  await changeTo([[entry("Show", { isOff: true })]]);
  page.item("Show").click();
  await settled();
  expect(show.act).toHaveBeenCalledOnce();

  // A press somewhere else before doesn't count.
  await changeTo([[show]]);
  press("Show");
  await changeTo([[hide]]);
  await page.key("ArrowDown");
  await page.key("Enter");
  expect(hide.act).toHaveBeenCalledOnce();
});

test("the second click of a double-click hits nothing below the menu", async () => {
  const page = await mounted();
  const clicked = vi.fn();
  page.outside.addEventListener("click", clicked);
  const click = (element: HTMLElement, detail: number) =>
    element.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, detail }));
  await page.click(page.first.element);
  click(page.item("Copy"), 1);
  await settled();
  expect(page.isOpen()).toBe(false);
  click(page.outside, 2);
  expect(clicked).not.toHaveBeenCalled();
  // The next one is meant, and so is a double-click of its own.
  click(page.outside, 1);
  click(page.outside, 2);
  expect(clicked).toHaveBeenCalledTimes(2);
});

test("when the lit entry goes off or away, none is lit and the arrow keys go on", async () => {
  const page = await mounted();
  await page.click(page.first.element);
  await page.key("End");
  expect(page.lit()).toEqual(["Delete"]);
  page.entries[0] = [[entry("Copy"), entry("Move")], [entry("Delete", { isOff: true })]];
  page.dots.refresh();
  await settled();
  expect(page.lit()).toEqual([]);
  // Enter mustn't do something else instead.
  await page.key("Enter");
  expect(page.isOpen()).toBe(true);
  await page.key("ArrowDown");
  expect(page.lit()).toEqual(["Copy"]);

  await page.key("ArrowDown");
  page.entries[0] = [[entry("Copy")]];
  page.dots.refresh();
  await settled();
  expect(page.labels()).toEqual(["Copy"]);
  expect(page.lit()).toEqual([]);
  await page.key("ArrowDown");
  expect(page.lit()).toEqual(["Copy"]);
});

test("without its button the menu closes, and the focus goes where it is told", async () => {
  const page = await mounted();
  expect(page.dots.opener()).toBeNull();
  await page.click(page.first.element);
  expect(page.dots.opener()).toBe(page.first.element);
  page.second.remove(page.outside);
  await settled();
  expect(page.isOpen()).toBe(true);
  page.first.element.remove();
  page.first.remove(page.outside);
  await settled();
  expect(page.isOpen()).toBe(false);
  expect(page.dots.opener()).toBeNull();
  expect(document.activeElement).toBe(page.outside);
});

test("no element gets a style attribute that the security policy blocks", async () => {
  // `element.style` is allowed, the attribute isn't.
  const set = vi.spyOn(Element.prototype, "setAttribute");
  const page = await mounted();
  await page.click(page.first.element);
  await page.contextMenu(page.area);
  await page.key("ArrowDown");
  await page.key("Enter");
  expect(page.entries[1][0][0].act).toHaveBeenCalledOnce();
  expect(set.mock.calls.filter(([name]) => name.toLowerCase() === "style")).toEqual([]);
  expect(document.querySelector("style")).toBeNull();
  set.mockRestore();
});
