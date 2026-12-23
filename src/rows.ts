import { h } from "./dom";
import { arrange, enter, LEAVING_MS } from "./home";

/** The longest double-click Windows can be set to is 900 ms. */
const DOUBLE_CLICK_MS = 1000;

type Row<Item> = { element: HTMLElement; show: (item: Item) => void };

/** A list that keeps its rows when a state comes, and with them the focus. The
 * rows have to be focusable: if the one with the focus goes, the focus moves to
 * the next one. Not to a button in there, where a second Enter would do the same
 * again. After the last one it goes to `after`.
 *
 * A row with `data-instant` goes without fading. `gone` is called whenever one
 * has gone. */
export function rowList<Item, R extends Row<Item>>(
  keyOf: (item: Item) => number,
  newRow: (key: number) => R,
  after: HTMLElement,
  gone = () => {},
) {
  // A row on its way out is inert, so a press on it hits the list.
  const onmousedown = (event: MouseEvent) => {
    if (event.target === element) event.preventDefault();
  };
  const element = h("ul", { onmousedown });
  const rows = new Map<number, R>();
  /** The keys in the order they are shown, null until the first state. */
  let shown: number[] | null = null;

  /** `instant`: new rows don't fade in. */
  function show(items: Item[], instant = false): void {
    const before = shown ?? [];
    const now = items.map(keyOf);
    const isFirst = shown === null;
    shown = now;

    const focused = document.activeElement as HTMLElement;
    const at = before.findIndex((key) => rows.get(key)!.element.contains(focused));
    const added = now.filter((key) => !rows.has(key));
    for (const item of items) {
      const key = keyOf(item);
      const row = rows.get(key) ?? newRow(key);
      rows.set(key, row);
      row.show(item);
    }

    if (at >= 0 && !now.includes(before[at])) {
      const stays = (key: number) => now.includes(key);
      const next = before.slice(at).find(stays) ?? before.slice(0, at).reverse().find(stays);
      (next === undefined ? after : rows.get(next)!.element).focus();
    }
    for (const key of before) {
      if (now.includes(key)) continue;
      leave(rows.get(key)!.element);
      rows.delete(key);
    }
    // Moving an element takes the focus from it.
    const stillFocused = document.activeElement as HTMLElement;
    arrange(element, now.map((key) => rows.get(key)!.element));
    if (element.contains(stillFocused)) stillFocused.focus({ preventScroll: true });
    if (!isFirst && !instant) enter(added.map((key) => rows.get(key)!.element));
  }

  /** The second press of a double-click on a row that goes would take the focus
   * from the next one, whatever is under the pointer by then. */
  function keepFocus(event: MouseEvent): void {
    if (event.detail > 1) event.preventDefault();
  }
  let keeping = 0;

  function leave(going: HTMLElement): void {
    document.addEventListener("mousedown", keepFocus);
    clearTimeout(keeping);
    keeping = window.setTimeout(
      () => document.removeEventListener("mousedown", keepFocus),
      DOUBLE_CLICK_MS,
    );
    const remove = () => {
      going.remove();
      gone();
    };
    if (going.hasAttribute("data-instant")) return remove();
    going.toggleAttribute("data-out", true);
    going.toggleAttribute("inert", true);
    setTimeout(remove, LEAVING_MS);
  }

  return { element, rows, show };
}
