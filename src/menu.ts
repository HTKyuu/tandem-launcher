import * as zagMenu from "@zag-js/menu";
import { h } from "./dom";
import { icon, type Icon } from "./icons";
import { put, run } from "./zag";

export type Entry = {
  icon: Icon;
  label: string;
  /** It can't be done now. The entry stays where it is. */
  isOff: boolean;
  /** Returns what gets the focus afterwards, if not the button. */
  act: () => HTMLElement | void;
};

/** What the menu of a button says at this moment, in groups with a line between
 * them. An entry is recognized by its place. */
type Entries = () => Entry[][];

/** When Zag places an open menu again. Not when its button moves, as it does when
 * accounts come and go: another entry would slide under the pointer. */
export const LISTENERS = {
  ancestorScroll: true,
  ancestorResize: true,
  elementResize: false,
  layoutShift: false,
};

type Owner = { element: HTMLElement; entries: Entries };

/** One menu for all of the 3-dot buttons it makes. It is filled when it opens, so
 * a button costs next to nothing. `element` has to be in the page, but not inside
 * of something that moves. */
export function menu() {
  const owners = new Map<string, Owner>();
  let lastId = 0;
  /** The button the menu is open for, or was. */
  let owner: Owner | undefined;
  let filledFor: Owner | undefined;
  let rows: Row[] = [];
  let lines: HTMLElement[] = [];
  /** Where a right click was, null if the menu opens at its button. */
  let pointer: { getBoundingClientRect: () => DOMRect } | null = null;
  /** Where the focus goes when the menu closes, null for its button. */
  let after: HTMLElement | null = null;
  let drawnFor = "";
  /** What was pressed. An entry can become another one before it is let go. */
  let pressed: { value: string; entry: Entry } | null = null;
  /** From a choice to the next click that isn't part of a double-click. */
  let noClick = false;

  const list = h("div", {
    class: "menu",
    onkeydown,
    onpointerdown,
    // The browser has a menu of its own.
    oncontextmenu: (event: Event) => event.preventDefault(),
  });
  const element = h("div", {}, list);

  const zag = run(
    zagMenu,
    {
      positioning: {
        strategy: "fixed",
        listeners: LISTENERS,
        getAnchorElement: () => pointer,
        // Zag asks for these when the menu opens.
        get placement() {
          return pointer ? "bottom-start" : "bottom-end";
        },
        get gutter() {
          return pointer ? 2 : 4;
        },
      },
      finalFocusEl: () => after,
      onTriggerValueChange: ({ value }) => {
        owner = owners.get(value ?? "");
        fill();
      },
      onOpenChange: ({ open }) => {
        if (open) {
          after = null;
          fill();
        } else pointer = null;
      },
      onSelect: ({ value }) => {
        const now = owner?.entries().flat()[Number(value)];
        const chosen = pressed?.value === value ? pressed.entry : now;
        pressed = null;
        noClick = true;
        if (now && !now.isOff) after = chosen?.act() ?? null;
      },
    },
    draw,
  );

  function draw(api: zagMenu.Api): void {
    put(element, api.getPositionerProps());
    put(list, api.getContentProps());
    rows.forEach((row, i) => {
      put(row.element, api.getItemProps({ value: String(i), disabled: row.isOff() }));
    });
    for (const line of lines) put(line, api.getSeparatorProps());

    // There can be a hundred buttons, and the pointer in the menu draws too.
    const now = `${api.open} ${api.triggerValue}`;
    if (now === drawnFor) return;
    drawnFor = now;
    for (const [value, { element }] of owners) put(element, triggerProps(value));
  }

  /** Zag keeps the focus from coming here when the mouse presses it. Then the
   * browser would take the focus that comes back from the menu for one of the
   * keyboard and draw a frame around the button. */
  function triggerProps(value: string) {
    const { onpointerdown, ...props } = zag.api().getTriggerProps({ value }) as Record<string, unknown>;
    return props;
  }

  /** Makes the rows say what is true now. They stay the same elements, so that a
   * click goes on when a state comes in the middle of it. */
  function fill(): void {
    const groups = owner?.entries() ?? [];
    const entries = groups.flat();
    if (owner !== filledFor || entries.length !== rows.length) makeRows(groups);
    filledFor = owner;
    rows.forEach((row, i) => row.show(entries[i]));
    draw(zag.api());
  }

  function makeRows(groups: Entry[][]): void {
    [rows, lines] = [[], []];
    list.replaceChildren();
    for (const group of groups) {
      if (rows.length > 0) {
        const line = h("div");
        lines.push(line);
        list.append(line);
      }
      for (const row of group.map(newRow)) {
        rows.push(row);
        list.append(row.element);
      }
    }
  }

  /** Call it whenever entries may have changed. */
  function refresh(): void {
    if (!zag.api().open) return;
    fill();
    // Zag doesn't notice when the lit entry goes off or away. Another one isn't
    // lit instead: the person may be about to press Enter.
    const { highlightedValue, setHighlightedValue } = zag.api();
    if (highlightedValue === null) return;
    // An empty one means none.
    if (rows[Number(highlightedValue)]?.isOff() ?? true) setHighlightedValue("");
  }

  function onpointerdown({ target }: PointerEvent): void {
    const at = rows.findIndex(({ element }) => element.contains(target as Node));
    const entry = rows[at]?.entry();
    pressed = entry ? { value: String(at), entry } : null;
  }

  /** The menu is gone after the first click of a double-click, and the second one
   * would hit whatever is below it, like Play. */
  function onclick(event: MouseEvent): void {
    if (event.detail === 1) noClick = false;
    if (!noClick || event.detail < 2) return;
    event.preventDefault();
    event.stopPropagation();
  }
  document.addEventListener("click", onclick, { capture: true });

  /** Tab goes back to the button, as in a dropdown. */
  function onkeydown(event: KeyboardEvent): void {
    pressed = null;
    if (event.key !== "Tab") return;
    event.preventDefault();
    zag.api().setOpen(false);
  }

  // The rows would move away below a menu at the pointer.
  document.addEventListener("wheel", ({ target }) => {
    if (zag.api().open && !list.contains(target as Node)) zag.api().setOpen(false);
  });

  function openFor(value: string, at: typeof pointer, lightFirst: boolean): void {
    const open = () => {
      if (!owners.has(value)) return;
      pointer = at;
      zag.api().setTriggerValue(value);
      zag.api().setOpen(true);
      if (!lightFirst) return;
      const first = owners.get(value)!.entries().flat().findIndex((entry) => !entry.isOff);
      if (first >= 0) zag.api().setHighlightedValue(String(first));
    };
    if (!zag.api().open) return open();
    // Always from closed, or Zag keeps the lit entry. The press of a right click
    // closes it too, in the next frame. After that frame and not in it: Zag places
    // the menu one frame later, so it would be seen in the old place.
    zag.api().setOpen(false);
    requestAnimationFrame(() => setTimeout(open));
  }

  /** Makes a button. It needs an `aria-label`, which is also the menu's name. */
  function button(entries: Entries) {
    const value = String(++lastId);
    // Before Zag's own listener.
    const onclick = (event: Event) => {
      if (!zag.api().open || zag.api().triggerValue === value) return;
      event.preventDefault();
      openFor(value, null, false);
    };
    const element = h("button", { class: "more", onclick }, icon("dots"));
    owners.set(value, { element, entries });
    put(element, triggerProps(value));

    /** For `oncontextmenu` of the button or of what is around it. */
    function open(event: MouseEvent): void {
      event.preventDefault();
      // Shift+F10 and the menu key have no button.
      if (event.button !== 2) return openFor(value, null, true);
      const at = new DOMRect(event.clientX, event.clientY);
      openFor(value, { getBoundingClientRect: () => at }, false);
    }

    /** The button is gone. If the menu is open for it, it closes and the focus
     * goes to `next`. */
    function remove(next: HTMLElement | null): void {
      const isOpen = opener() === element;
      owners.delete(value);
      if (!isOpen) return;
      after = next;
      zag.api().setOpen(false);
    }

    return { element, open, remove };
  }

  /** The button the menu is open for now. */
  function opener(): HTMLElement | null {
    return zag.api().open && owner ? owner.element : null;
  }

  return { element, button, refresh, opener };
}

type Row = ReturnType<typeof newRow>;

function newRow() {
  const text = h("span", { class: "name" });
  const element = h("div", {}, text);
  let shown: Entry | undefined;

  function show(entry: Entry): void {
    if (entry.icon !== shown?.icon) {
      if (shown) element.firstElementChild!.remove();
      element.prepend(icon(entry.icon));
    }
    if (entry.label !== shown?.label) text.textContent = entry.label;
    shown = entry;
  }

  return { element, show, entry: () => shown, isOff: () => shown?.isOff ?? true };
}
