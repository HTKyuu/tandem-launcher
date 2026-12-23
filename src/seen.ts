let windowIsSeen = true;
const watchers = new Set<() => void>();

/** Whether a person can see the page. */
export const isSeen = () => windowIsSeen && !document.hidden;

/** Calls `changed` whenever `isSeen` may have changed. */
export const watchPage = (changed: () => void) => void watchers.add(changed);

/** What Rust says about the window. The page itself doesn't notice when that is in
 * the tray or minimized. */
export function setWindowSeen(now: boolean): void {
  windowIsSeen = now;
  for (const changed of watchers) changed();
}
document.addEventListener("visibilitychange", () => setWindowSeen(windowIsSeen));
