// Stands in for the layout in tests, because jsdom has none: the children of a
// list stand in lines from left to right, each 32 high and without gaps.
import { vi } from "vitest";

export const HEIGHT = 32;
/** The corner of the list in the window. */
export const LIST = { x: 100, y: 400 };

/** `room` is the width of the list, `high` its height, `width` that of a child. */
export function layOut(
  list: HTMLElement,
  { room, high, width }: { room: number; high: number; width: (child: Element) => number },
): void {
  // With this, elements outside of the list have no size, as in jsdom.
  Element.prototype.getBoundingClientRect = function (this: Element) {
    if (this === list) return new DOMRect(LIST.x, LIST.y, room, high);
    if (this.parentElement !== list) return new DOMRect();
    let [x, y] = [0, 0];
    for (const child of list.children) {
      if (x > 0 && x + width(child) > room) [x, y] = [0, y + HEIGHT];
      if (child === this) break;
      x += width(child);
    }
    const moved = movedBy(this);
    return new DOMRect(LIST.x + x + moved.x, LIST.y + y + moved.y - list.scrollTop, width(this), HEIGHT);
  };
  Element.prototype.setPointerCapture = vi.fn();
  Element.prototype.releasePointerCapture = vi.fn();
  Element.prototype.hasPointerCapture = () => true;
  Element.prototype.scrollIntoView = vi.fn();
}

/** How far the transform of an element moves it. */
export function movedBy(element: Element): { x: number; y: number } {
  const [x = 0, y = 0] = ((element as HTMLElement).style.transform.match(/-?[\d.]+/g) ?? []).map(Number);
  return { x, y };
}

/** What the mouse does, in pixels of the window. Without `over` nothing is below it. */
export function mouse(
  type: "pointerdown" | "pointermove" | "pointerup" | "pointercancel",
  [clientX, clientY]: [number, number],
  { over = document.body, ...init }: PointerEventInit & { over?: Element } = {},
): void {
  const buttons = type === "pointerup" || type === "pointercancel" ? 0 : 1;
  const button = type === "pointermove" ? -1 : 0;
  const all = { bubbles: true, cancelable: true, isPrimary: true, pointerId: 1, button, buttons };
  over.dispatchEvent(new PointerEvent(type, { ...all, clientX, clientY, ...init }));
}
