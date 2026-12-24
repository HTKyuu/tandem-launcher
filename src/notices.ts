import { h } from "./dom";
import { icon } from "./icons";

const SHOWN_MS = 5000;
const AT_MOST = 3;
/** As long as the way out takes in styles.css. */
const LEAVING_MS = 150;

/** Has to be in the page before the first notice, or that one isn't read out. */
export const notices = h("div", {
  class: "notices",
  role: "status",
  "aria-live": "polite",
  // Only the new one is read out, not all of them again.
  "aria-atomic": "false",
});

type Notice = { text: string; element: HTMLElement; left: number; since: number; timer: number };

/** From old to new, without those that are on their way out. */
let shown: Notice[] = [];

/** Shows a short sentence for about 5 seconds. They only count while the window
 * has the focus: when a start fails, Roblox is usually in front of it. */
export function showNotice(text: string): void {
  const same = shown.find((notice) => notice.text === text);
  if (same) return restart(same, SHOWN_MS);

  // The pointer and the focus are on two of them at most.
  if (shown.length === AT_MOST) close(shown.find((notice) => !isRead(notice.element))!);
  const cross = h("button", { type: "button", class: "x", "aria-label": "Close notice" }, icon("x"));
  const element = h("div", { class: "notice" }, h("p", {}, text), cross);
  const notice = { text, element, left: 0, since: 0, timer: 0 };
  cross.addEventListener("click", (event) => {
    // Enter and Space also click, but without a click count.
    const withKey = event.detail === 0;
    moveFocus(notice, withKey);
    close(notice, withKey);
  });
  notices.append(element);
  shown.push(notice);
  restart(notice, SHOWN_MS);
}

/** They may have names in them that mustn't be seen anymore. */
export function closeNotices(): void {
  if (notices.contains(document.activeElement)) before?.focus();
  for (const notice of shown) close(notice, true);
}

window.addEventListener("focus", () => {
  for (const notice of shown) restart(notice, notice.left);
});
window.addEventListener("blur", () => {
  for (const notice of shown) {
    clearTimeout(notice.timer);
    notice.left -= performance.now() - notice.since;
  }
});

function restart(notice: Notice, time: number): void {
  clearTimeout(notice.timer);
  notice.left = time;
  notice.since = performance.now();
  if (document.hasFocus()) notice.timer = window.setTimeout(() => timeIsUp(notice), time);
}

function timeIsUp(notice: Notice): void {
  if (isRead(notices)) restart(notice, 1000);
  else close(notice);
}

function isRead(element: HTMLElement): boolean {
  return element.matches(":hover") || element.contains(document.activeElement);
}

/** Where the focus was before it came to the notices. */
let before: HTMLElement | null = null;
notices.addEventListener("focusin", ({ relatedTarget }) => {
  // There is none if the window was away and comes back.
  if (relatedTarget && !notices.contains(relatedTarget as Node)) before = relatedTarget as HTMLElement;
});

/** For a notice that is about to close. Only a key goes on to the next one: with
 * the focus on it, that one would stay. */
function moveFocus(notice: Notice, withKey: boolean): void {
  if (!notice.element.contains(document.activeElement)) return;
  const index = shown.indexOf(notice);
  const next = shown[index + 1] ?? shown[index - 1];
  if (withKey && next) next.element.querySelector("button")!.focus();
  else before?.focus();
}

/** Nothing moves if it was closed with a key. */
function close(notice: Notice, instant = false): void {
  clearTimeout(notice.timer);
  shown = shown.filter((other) => other !== notice);
  if (instant) return notice.element.remove();
  notice.element.toggleAttribute("data-out", true);
  setTimeout(() => notice.element.remove(), LEAVING_MS);
}
