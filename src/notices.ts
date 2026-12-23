import { h } from "./dom";
import { icon } from "./icons";

const SHOWN_MS = 5000;
const AT_MOST = 3;
/** As long as the way out takes in styles.css. */
const LEAVING_MS = 150;

/** Has to be in the page before the first notice, or that one isn't read out. */
export const notices = h("div", { class: "notices", role: "status", "aria-live": "polite" });

/** From old to new, without those that are on their way out. */
let shown: { text: string; element: HTMLElement; timer: number }[] = [];

/** Shows a short sentence for about 5 seconds. */
export function showNotice(text: string): void {
  const same = shown.find((notice) => notice.text === text);
  if (same) return restart(same);

  if (shown.length === AT_MOST) close(shown[0]);
  const cross = h("button", { type: "button", class: "x", "aria-label": "Close notice" }, icon("x"));
  const notice = { text, element: h("div", { class: "notice" }, h("p", {}, text), cross), timer: 0 };
  cross.addEventListener("click", () => close(notice));
  notices.append(notice.element);
  shown.push(notice);
  restart(notice);
}

type Notice = (typeof shown)[number];

function restart(notice: Notice, time = SHOWN_MS): void {
  clearTimeout(notice.timer);
  notice.timer = window.setTimeout(() => timeIsUp(notice), time);
}

function timeIsUp(notice: Notice): void {
  // Nobody sees it. The time starts again when the window is back.
  if (document.hidden) return;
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

document.addEventListener("visibilitychange", () => {
  if (!document.hidden) shown.forEach((notice) => restart(notice));
});
