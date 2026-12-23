import { beforeEach, expect, test, vi } from "vitest";
import { h } from "./dom";
import { dropdown, type Choice } from "./dropdown";

const three: Choice[] = [
  { value: "1", label: "Crossroads" },
  { value: "2", label: "Sky Obby" },
  { value: "3", label: "Sword Fight" },
];

beforeEach(() => {
  // jsdom has no layout.
  Element.prototype.scrollTo = vi.fn();
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
});

/** Two frames: Zag moves the focus in the next one. */
const settled = () =>
  new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(done))));

/** The dropdown in a page, and what a person sees and does there. A choice is
 * shown again right away, as in the play bar. */
async function mounted(choices = three, value: string | null = null) {
  const change = vi.fn((value: string) => show(choices, value));
  const drop = dropdown("Game", change);
  const show = (choices: Choice[], value: string | null, placeholder = "Select a game") =>
    drop.show(choices, value, placeholder);
  const outside = h("button");
  document.body.replaceChildren(drop.element, outside);
  show(choices, value);
  await settled();

  const trigger = drop.element.querySelector<HTMLElement>("[role=combobox]")!;
  const list = drop.element.querySelector<HTMLElement>("[role=listbox]")!;
  const rows = () => [...list.querySelectorAll<HTMLElement>("[role=option]")];
  const labels = (selector: string) =>
    [...list.querySelectorAll(selector)].map((row) => row.textContent);
  return {
    trigger,
    list,
    outside,
    show,
    change,
    rows,
    isOpen: () => !list.hidden && trigger.getAttribute("aria-expanded") === "true",
    chosen: () => labels("[aria-selected=true]"),
    lit: () => labels("[data-highlighted]"),
    click: async (element: HTMLElement) => {
      element.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, pointerType: "mouse" }));
      element.focus();
      element.click();
      await settled();
    },
    /** Presses a key where the focus is. Says whether the page kept it. */
    key: async (key: string) => {
      const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true });
      document.activeElement!.dispatchEvent(event);
      await settled();
      return event.defaultPrevented;
    },
  };
}

test("shows the choice, or the placeholder", async () => {
  const drop = await mounted();
  expect(drop.trigger.textContent).toBe("Select a game");
  drop.show(three, "2");
  expect(drop.trigger.textContent).toBe("Sky Obby");
  expect(drop.chosen()).toEqual(["Sky Obby"]);
  drop.show(three, null, "Other game");
  expect(drop.trigger.textContent).toBe("Other game");
  expect(drop.chosen()).toEqual([]);
});

test("has a name for screen readers", async () => {
  const { trigger, list } = await mounted();
  for (const element of [trigger, list]) {
    const name = document.getElementById(element.getAttribute("aria-labelledby")!);
    expect(name!.textContent).toBe("Game");
  }
});

test("a click opens the list, and a click in it chooses", async () => {
  const drop = await mounted(three, "1");
  expect(drop.isOpen()).toBe(false);
  await drop.click(drop.trigger);
  expect(drop.isOpen()).toBe(true);
  expect(drop.lit()).toEqual(["Crossroads"]);
  await drop.click(drop.rows()[2]);
  expect(drop.change.mock.calls).toEqual([["3"]]);
  expect(drop.isOpen()).toBe(false);
  expect(drop.trigger.textContent).toBe("Sword Fight");
  expect(document.activeElement).toBe(drop.trigger);
});

test("a click somewhere else closes the list", async () => {
  const drop = await mounted();
  await drop.click(drop.trigger);
  await drop.click(drop.outside);
  expect(drop.isOpen()).toBe(false);
  expect(drop.change).not.toHaveBeenCalled();
});

test("arrow keys, Enter, Escape and typing work", async () => {
  const drop = await mounted(three, "1");
  drop.trigger.focus();
  await settled();
  await drop.key("ArrowDown");
  expect(drop.isOpen()).toBe(true);
  expect(drop.lit()).toEqual(["Crossroads"]);
  await drop.key("ArrowDown");
  expect(drop.lit()).toEqual(["Sky Obby"]);
  await drop.key("Escape");
  expect(drop.isOpen()).toBe(false);
  expect(document.activeElement).toBe(drop.trigger);
  expect(drop.change).not.toHaveBeenCalled();

  expect(await drop.key("Enter")).toBe(true);
  expect(drop.isOpen()).toBe(true);
  await drop.key("s");
  await drop.key("w");
  expect(drop.lit()).toEqual(["Sword Fight"]);
  await drop.key("ArrowUp");
  await drop.key("Enter");
  expect(drop.change.mock.calls).toEqual([["2"]]);
  expect(drop.isOpen()).toBe(false);
  expect(document.activeElement).toBe(drop.trigger);
});

test("Tab closes the list and goes back to the field", async () => {
  const drop = await mounted(three, "1");
  await drop.click(drop.trigger);
  await drop.key("Tab");
  expect(drop.isOpen()).toBe(false);
  expect(document.activeElement).toBe(drop.trigger);
  expect(drop.change).not.toHaveBeenCalled();
});

test("without choices it can't be opened, but keeps the focus", async () => {
  const drop = await mounted([]);
  drop.show([], null, "No saved games");
  expect(drop.trigger.textContent).toBe("No saved games");
  expect(drop.trigger.getAttribute("aria-disabled")).toBe("true");
  await drop.click(drop.trigger);
  await drop.key("ArrowDown");
  await drop.key("Enter");
  expect(drop.isOpen()).toBe(false);
  expect(document.activeElement).toBe(drop.trigger);
  drop.show(three, null);
  expect(drop.trigger.getAttribute("aria-disabled")).toBe("false");
  await drop.click(drop.trigger);
  expect(drop.isOpen()).toBe(true);
});

test("an open list follows new choices, and closes without any", async () => {
  const drop = await mounted(three, "1");
  await drop.click(drop.trigger);
  drop.show([three[0], { value: "4", label: "Rocket Arena" }], "1");
  expect(drop.rows().map((row) => row.textContent)).toEqual(["Crossroads", "Rocket Arena"]);
  expect(drop.isOpen()).toBe(true);
  drop.show([], null, "No saved games");
  await settled();
  expect(drop.isOpen()).toBe(false);
});

test("when the lit choice goes, the chosen one is lit, or none", async () => {
  const drop = await mounted(three, "1");
  await drop.click(drop.trigger);
  await drop.key("End");
  expect(drop.lit()).toEqual(["Sword Fight"]);
  drop.show(three.slice(0, 2), "1");
  await settled();
  expect(drop.lit()).toEqual(["Crossroads"]);
  await drop.key("ArrowDown");
  expect(drop.lit()).toEqual(["Sky Obby"]);

  // One that is still there stays lit.
  drop.show(three.slice(1), null);
  await settled();
  expect(drop.lit()).toEqual(["Sky Obby"]);
  drop.show(three.slice(2), null);
  await settled();
  expect(drop.lit()).toEqual([]);
  expect(drop.list.hasAttribute("aria-activedescendant")).toBe(false);
  await drop.key("ArrowDown");
  expect(drop.lit()).toEqual(["Sword Fight"]);
});

test("pictures are only made again with new choices", async () => {
  const picture = vi.fn(() => h("img"));
  const choices = [{ value: "1", label: "Crossroads", picture }];
  const drop = await mounted(choices);
  await drop.click(drop.trigger);
  await drop.click(drop.rows()[0]);
  expect(picture).toHaveBeenCalledOnce();
  drop.show([...choices], "1");
  expect(picture).toHaveBeenCalledTimes(2);
});

test("a name from Roblox stays text", async () => {
  const drop = await mounted([{ value: "1", label: "<img src=x>" }], "1");
  expect(drop.trigger.textContent).toBe("<img src=x>");
  expect(drop.rows()[0].textContent).toBe("<img src=x>");
  expect(document.querySelector("img")).toBeNull();
});

test("no element gets a style attribute that the security policy blocks", async () => {
  // `element.style` is allowed, the attribute isn't.
  const set = vi.spyOn(Element.prototype, "setAttribute");
  const drop = await mounted(three, "1");
  await drop.click(drop.trigger);
  await drop.key("ArrowDown");
  await drop.key("Enter");
  expect(drop.change).toHaveBeenCalledOnce();
  expect(set.mock.calls.filter(([name]) => name.toLowerCase() === "style")).toEqual([]);
  expect(document.querySelector("style")).toBeNull();
  set.mockRestore();
});
