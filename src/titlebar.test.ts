import { beforeEach, expect, test, vi } from "vitest";
import { h } from "./dom";
import { closeWindow, minimize, startDragging, toggleMaximize } from "./state";
import { titleBar } from "./titlebar";

vi.mock("./state", () => ({
  minimize: vi.fn(),
  toggleMaximize: vi.fn(),
  closeWindow: vi.fn(),
  startDragging: vi.fn(),
}));

const commands = [minimize, toggleMaximize, closeWindow, startDragging].map((command) => vi.mocked(command));

beforeEach(() => {
  for (const command of commands) command.mockReset().mockResolvedValue();
});

function mounted() {
  const menuRow = h("li", {}, "Tester");
  const avatars = h("button", {}, "Avatars");
  const bar = titleBar(h("div", { class: "accounts" }, avatars, menuRow));
  document.body.replaceChildren(bar.element);
  const [least, most, close] = [...bar.element.querySelectorAll<HTMLElement>("button")].slice(1);
  /** Says whether the browser may do what it usually does. */
  const press = (on: Element, detail = 1, button = 0) =>
    on.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true, detail, button }));
  const name = (button: HTMLElement) => [button.getAttribute("aria-label"), button.title];
  return { ...bar, title: bar.element.querySelector("h1")!, menuRow, avatars, least, most, close, press, name };
}

test("logo and name are on the left, then the avatars and the three buttons", () => {
  const { element, title, avatars, least, most, close, name } = mounted();
  expect(title.textContent).toBe("Tandem Launcher");
  expect(title.querySelector("svg")).not.toBeNull();
  expect([...element.querySelectorAll("h1, button")]).toEqual([title, avatars, least, most, close]);
  expect([least, most, close].map(name)).toEqual([
    ["Minimize", "Minimize"],
    ["Maximize", "Maximize"],
    ["Close", "Close"],
  ]);
});

test("each button does its own thing", () => {
  const { least, most, close } = mounted();
  least.click();
  expect(minimize).toHaveBeenCalledOnce();
  most.click();
  expect(toggleMaximize).toHaveBeenCalledOnce();
  close.click();
  expect(closeWindow).toHaveBeenCalledOnce();
  expect(startDragging).not.toHaveBeenCalled();
});

test("the middle button offers to restore while the window is maximized", () => {
  const { most, name, showMaximized } = mounted();
  const drawn = () => most.querySelector("path")!.getAttribute("d");
  const before = drawn();
  showMaximized(true);
  expect(name(most)).toEqual(["Restore", "Restore"]);
  expect(drawn()).not.toBe(before);
  showMaximized(false);
  expect(name(most)).toEqual(["Maximize", "Maximize"]);
  expect(drawn()).toBe(before);
});

test("pressing the bar or the name drags the window and leaves the focus alone", () => {
  const { element, title, press } = mounted();
  expect(press(element)).toBe(false);
  expect(press(title.querySelector("path")!)).toBe(false);
  expect(startDragging).toHaveBeenCalledTimes(2);
});

test("buttons, the account menu and other mouse buttons don't drag", () => {
  const { element, avatars, menuRow, least, most, close, press } = mounted();
  for (const on of [avatars, menuRow, least, most, close, close.querySelector("path")!]) press(on);
  press(element, 1, 1);
  press(element, 1, 2);
  expect(startDragging).not.toHaveBeenCalled();
});

test("a double-click on the bar maximizes, one on a button doesn't", () => {
  const { element, least, press } = mounted();
  press(element, 1);
  press(element, 2);
  expect(startDragging).toHaveBeenCalledOnce();
  expect(toggleMaximize).toHaveBeenCalledOnce();
  // The third press of a triple-click.
  press(element, 3);
  press(least, 2);
  expect(toggleMaximize).toHaveBeenCalledOnce();
  expect(startDragging).toHaveBeenCalledOnce();
});
