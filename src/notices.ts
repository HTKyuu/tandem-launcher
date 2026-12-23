import { h } from "./dom";
import { icon } from "./icons";

const SHOWN_MS = 5000;
const AT_MOST = 3;
/** As long as the way out takes in styles.css. */
const LEAVING_MS = 150;

/** Has to be in the page before the first notice, or that one isn't read out. */
export const notices = h("div", { class: "notices", role: "status", "aria-live": "polite" });

type Notice = { text: string; element: HTMLElement; left: number; since: number; timer: number };

/** From old to new, without those that are on their way out. */
let shown: Notice[] = [];

/** Shows a short sentence for about 5 seconds. They only count while the window
 * has the focus: when a start fails, Roblox is usually in front of it. */
export function showNotice(text: string): void {
  const same = shown.find((notice) => notice.text === text);
  if (same) return restart(same, SHOWN_MS);

  if (shown.length === AT_MOST) close(shown[0]);
  const cross = h("button", { type: "button", class: "x", "aria-label": "Close notice" }, icon("x"));
  const element = h("div", { class: "notice" }, h("p", {}, text), cross);
  const notice = { text, element, left: 0, since: 0, timer: 0 };
  cross.addEventListener("click", () => close(notice));
  notices.append(element);
  shown.push(notice);
  restart(notice, SHOWN_MS);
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
  const isRead = notices.matches(":hover") || notices.contains(document.activeElement);
  if (isRead) restart(notice, 1000);
  else close(notice);
}

function close(notice: Notice): void {
  clearTimeout(notice.timer);
  shown = shown.filter((other) => other !== notice);
  notice.element.toggleAttribute("data-out", true);
  setTimeout(() => notice.element.remove(), LEAVING_MS);
}
