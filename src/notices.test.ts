import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { notices, showNotice } from "./notices";

const texts = () =>
  [...notices.querySelectorAll(".notice:not([data-out]) p")].map((p) => p.textContent);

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
  vi.runAllTimers();
  vi.useRealTimers();
});

test("a notice is read out, stays text and goes after 5 seconds", () => {
  expect(notices.getAttribute("aria-live")).toBe("polite");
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
