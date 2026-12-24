import { beforeEach, expect, test, vi } from "vitest";
import { h } from "./dom";
import { slider } from "./slider";

/** Zag answers in a microtask, and moves the focus in the next frame. */
const settled = () => new Promise((done) => requestAnimationFrame(() => setTimeout(done)));

let violations: string[];

beforeEach(() => {
  violations = [];
  const setAttribute = Element.prototype.setAttribute;
  vi.spyOn(Element.prototype, "setAttribute").mockImplementation(function (this: Element, name, value) {
    if (name === "style") violations.push(value);
    setAttribute.call(this, name, value);
  });
  return () => vi.restoreAllMocks();
});

/** The slider in a page, 100 wide with a thumb of 16. A value is shown again
 * right away, as in the settings. */
async function mounted(value = 0) {
  const done = vi.fn();
  const change = vi.fn((value: number) => one.show(value));
  const one = slider("its-name", change, done);
  document.body.replaceChildren(h("b", { id: "its-name" }, "Transparency"), one.element, h("button"));
  one.show(value);
  const control = one.element.querySelector<HTMLElement>("[data-part=control]")!;
  const box = { left: 0, top: 0, x: 0, y: 0, width: 116, height: 28, right: 116, bottom: 28 };
  control.getBoundingClientRect = () => box as DOMRect;
  Object.defineProperties(control, { offsetWidth: { value: 116 }, offsetHeight: { value: 28 } });
  one.thumb.focus();
  await settled();

  const pointer = async (type: string, x: number, on: EventTarget = document) => {
    const at = { clientX: x, clientY: 14, button: 0, buttons: 1 };
    on.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, pointerType: "mouse", ...at }));
    await settled();
  };
  return {
    ...one,
    change,
    done,
    down: (x: number) => pointer("pointerdown", x, control),
    move: (x: number) => pointer("pointermove", x),
    up: (x: number) => pointer("pointerup", x),
    key: async (type: "keydown" | "keyup", key: string) => {
      one.thumb.dispatchEvent(new KeyboardEvent(type, { key, bubbles: true, cancelable: true }));
      await settled();
    },
    now: () => Number(one.thumb.getAttribute("aria-valuenow")),
    text: () => one.element.textContent,
  };
}

test("goes from 0 to 100 % and says its value", async () => {
  const { thumb, show, text } = await mounted(40);
  expect(thumb.getAttribute("role")).toBe("slider");
  expect(thumb.getAttribute("aria-labelledby")).toBe("its-name");
  expect(thumb.getAttribute("aria-valuemin")).toBe("0");
  expect(thumb.getAttribute("aria-valuemax")).toBe("100");
  expect(thumb.getAttribute("aria-valuetext")).toBe("40 %");
  expect(text()).toBe("40 %");
  show(100);
  expect(thumb.getAttribute("aria-valuetext")).toBe("100 %");
  expect(text()).toBe("100 %");
});

test("arrow keys go 1, Page keys 10, Home and End to the ends", async () => {
  const { key, now } = await mounted(40);
  const after = async (name: string) => {
    await key("keydown", name);
    await key("keyup", name);
    return now();
  };
  expect(await after("ArrowRight")).toBe(41);
  expect(await after("ArrowLeft")).toBe(40);
  expect(await after("PageUp")).toBe(50);
  expect(await after("PageDown")).toBe(40);
  expect(await after("End")).toBe(100);
  expect(await after("ArrowRight")).toBe(100);
  expect(await after("PageUp")).toBe(100);
  expect(await after("Home")).toBe(0);
  expect(await after("PageDown")).toBe(0);
});

test("Page keys go exactly 10 from anywhere", async () => {
  const { key, now, done } = await mounted(45);
  await key("keydown", "PageUp");
  expect(now()).toBe(55);
  await key("keydown", "PageUp");
  expect(now()).toBe(65);
  expect(done).not.toHaveBeenCalled();
  await key("keyup", "PageUp");
  await key("keydown", "PageDown");
  expect(now()).toBe(55);
});

test("tells every step while the mouse drags, and that it is done when let go", async () => {
  const { down, move, up, change, done } = await mounted();
  await down(28);
  await move(48);
  await move(68);
  expect(change.mock.calls).toEqual([[20], [40], [60]]);
  expect(done).not.toHaveBeenCalled();
  await up(68);
  expect(done.mock.calls).toEqual([[60]]);
});

test("a held key is done when it is let go", async () => {
  const { key, change, done } = await mounted(40);
  for (let i = 0; i < 5; i++) await key("keydown", "ArrowRight");
  expect(change).toHaveBeenCalledTimes(5);
  expect(done).not.toHaveBeenCalled();
  await key("keyup", "ArrowRight");
  expect(done.mock.calls).toEqual([[45]]);
});

test("a held key is also done when the focus goes", async () => {
  const { key, done } = await mounted(40);
  await key("keydown", "ArrowRight");
  document.querySelector("button")!.focus();
  await settled();
  expect(done.mock.calls).toEqual([[41]]);
});

test("nothing is done if nothing moved", async () => {
  const { down, up, key, change, done } = await mounted(20);
  await down(28);
  await up(28);
  await key("keydown", "Shift");
  await key("keyup", "Shift");
  expect(change).not.toHaveBeenCalled();
  expect(done).not.toHaveBeenCalled();
});

test("no element gets a style attribute that the security policy blocks", async () => {
  const { down, up } = await mounted(20);
  await down(68);
  await up(68);
  expect(violations).toEqual([]);
});

test("the thumb can be seen before the slider is in the page", () => {
  expect(slider("its-name", vi.fn(), vi.fn()).thumb.style.visibility).toBe("visible");
});

test("another scale has its own steps, ends and words", async () => {
  const done = vi.fn();
  const text = (value: number) => (value === 550 ? "Off" : `${value} MB`);
  const scale = { min: 100, max: 550, step: 50, page: 100, text };
  const one = slider("its-name", (value) => one.show(value), done, scale);
  document.body.replaceChildren(one.element);
  one.show(150);
  one.thumb.focus();
  await settled();
  const after = async (key: string) => {
    for (const type of ["keydown", "keyup"]) {
      one.thumb.dispatchEvent(new KeyboardEvent(type, { key, bubbles: true, cancelable: true }));
      await settled();
    }
    return one.element.textContent;
  };
  expect(one.element.textContent).toBe("150 MB");
  expect(await after("ArrowRight")).toBe("200 MB");
  expect(await after("PageUp")).toBe("300 MB");
  expect(await after("Home")).toBe("100 MB");
  expect(await after("ArrowLeft")).toBe("100 MB");
  expect(await after("End")).toBe("Off");
  expect(one.thumb.getAttribute("aria-valuetext")).toBe("Off");
  expect(done.mock.calls).toEqual([[200], [300], [100], [550]]);
});
