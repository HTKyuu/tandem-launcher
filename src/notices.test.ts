import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { closeNotices, notices, showNotice } from "./notices";

const texts = () =>
  [...notices.querySelectorAll(".notice:not([data-out]) p")].map((p) => p.textContent);

const cross = (text: string) =>
  [...notices.querySelectorAll(".notice")]
    .find((notice) => notice.textContent === text)!
    .querySelector("button")!;

/** Enter and Space also click, but without a click count. */
const click = (button: HTMLElement, detail: number) => {
  button.focus();
  button.dispatchEvent(new MouseEvent("click", { bubbles: true, detail }));
};

/** The person goes to another window, or comes back. */
function look(here: boolean): void {
  vi.mocked(document.hasFocus).mockReturnValue(here);
  window.dispatchEvent(new Event(here ? "focus" : "blur"));
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.spyOn(document, "hasFocus").mockReturnValue(true);
  document.body.replaceChildren(notices);
});

afterEach(() => {
  // A notice that is being read would stay for the next test.
  (document.activeElement as HTMLElement).blur();
  vi.restoreAllMocks();
  vi.runAllTimers();
  vi.useRealTimers();
});

test("a notice is read out, stays text and goes after 5 seconds", () => {
  expect(notices.getAttribute("aria-live")).toBe("polite");
  // Otherwise the others are read out again with every new one.
  expect(notices.getAttribute("aria-atomic")).toBe("false");
  showNotice("<b>Close NovaBuilds first.</b>");
  expect(texts()).toEqual(["<b>Close NovaBuilds first.</b>"]);
  vi.advanceTimersByTime(4900);
  expect(texts()).toHaveLength(1);
  vi.advanceTimersByTime(200);
  expect(texts()).toEqual([]);
  vi.advanceTimersByTime(1000);
  expect(notices.children).toHaveLength(0);
});

test("at most three, and the oldest goes first", () => {
  for (const text of ["1", "2", "3", "4"]) showNotice(text);
  expect(texts()).toEqual(["2", "3", "4"]);
});

test("a fourth closes the oldest that isn't being read", () => {
  for (const text of ["1", "2", "3"]) showNotice(text);
  cross("1").focus();
  showNotice("4");
  expect(texts()).toEqual(["1", "3", "4"]);
  const matches = Element.prototype.matches;
  const pointed = cross("3").parentElement!;
  vi.spyOn(pointed, "matches").mockImplementation(
    (selector) => selector === ":hover" || matches.call(pointed, selector),
  );
  showNotice("5");
  expect(texts()).toEqual(["1", "3", "5"]);
});

test("closing with the keyboard goes on to the next notice, then back", () => {
  const before = document.createElement("button");
  document.body.append(before);
  for (const text of ["1", "2", "3"]) showNotice(text);
  before.focus();
  click(cross("2"), 0);
  expect(document.activeElement).toBe(cross("3"));
  click(cross("3"), 0);
  expect(document.activeElement).toBe(cross("1"));
  click(cross("1"), 0);
  expect(document.activeElement).toBe(before);
  // Nothing moves on a key, so they are gone at once.
  expect(notices.children).toHaveLength(0);
});

test("closing with the mouse goes back, or the next notice would stay", () => {
  const before = document.createElement("button");
  document.body.append(before);
  for (const text of ["1", "2"]) showNotice(text);
  before.focus();
  click(cross("1"), 1);
  expect(document.activeElement).toBe(before);
  vi.advanceTimersByTime(5000);
  expect(texts()).toEqual([]);
});

test("the way back is still known after the window was away", () => {
  const before = document.createElement("button");
  document.body.append(before);
  showNotice("1");
  before.focus();
  cross("1").focus();
  // The window comes back: the focus is there again, but from nowhere.
  look(false);
  look(true);
  cross("1").dispatchEvent(new FocusEvent("focusin", { bubbles: true, relatedTarget: null }));
  click(cross("1"), 0);
  expect(document.activeElement).toBe(before);
});

test("the same text isn't stacked, but stays longer", () => {
  showNotice("same");
  vi.advanceTimersByTime(4000);
  showNotice("same");
  expect(texts()).toEqual(["same"]);
  vi.advanceTimersByTime(4000);
  expect(texts()).toEqual(["same"]);
  vi.advanceTimersByTime(1100);
  expect(texts()).toEqual([]);
});

test("a notice with the focus on it stays", () => {
  showNotice("read me");
  notices.querySelector("button")!.focus();
  vi.advanceTimersByTime(20_000);
  expect(texts()).toEqual(["read me"]);
  notices.querySelector("button")!.blur();
  vi.advanceTimersByTime(1100);
  expect(texts()).toEqual([]);
});

test("the cross closes it", () => {
  showNotice("a");
  showNotice("b");
  notices.querySelector("button")!.click();
  expect(texts()).toEqual(["b"]);
});

test("the time only counts while the window has the focus", () => {
  showNotice("a");
  vi.advanceTimersByTime(3000);
  look(false);
  vi.advanceTimersByTime(60_000);
  expect(texts()).toEqual(["a"]);
  look(true);
  vi.advanceTimersByTime(1900);
  expect(texts()).toEqual(["a"]);
  vi.advanceTimersByTime(200);
  expect(texts()).toEqual([]);
});

test("a notice that comes behind another window has its 5 seconds once it is looked at", () => {
  look(false);
  showNotice("a");
  vi.advanceTimersByTime(60_000);
  look(true);
  vi.advanceTimersByTime(4900);
  expect(texts()).toEqual(["a"]);
  vi.advanceTimersByTime(200);
  expect(texts()).toEqual([]);
});

test("all can be closed at once, and the focus goes back", () => {
  const field = document.body.appendChild(document.createElement("input"));
  field.focus();
  showNotice("One");
  showNotice("Two");
  notices.querySelector("button")!.focus();
  closeNotices();
  expect(notices.childElementCount).toBe(0);
  expect(document.activeElement).toBe(field);
  field.remove();
});
