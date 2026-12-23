import { h } from "./dom";

/** So far the pointer has to go before a press becomes a drag. */
const START_PX = 5;
/** So close to its upper or lower edge the list scrolls: the further out the
 * pointer is, the faster, up to `FASTEST` after `RAMP_PX`. */
const EDGE_PX = 12;
const RAMP_PX = 40;
const FASTEST_PX_PER_MS = 0.25;

const ARROWS = ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"];

type Point = { x: number; y: number };

/** The upper left corners of elements that stand in lines. `room` is the width of
 * a line, `step` the way from one line to the next. */
export function lines(widths: number[], room: number, gap: number, step: number): Point[] {
  const next = { x: 0, y: 0 };
  return widths.map((width) => {
    // Sizes that aren't whole can be off by a tiny bit.
    if (next.x > 0 && next.x + width > room + 0.01) Object.assign(next, { x: 0, y: next.y + step });
    const corner = { ...next };
    next.x += width + gap;
    return corner;
  });
}

/** Which of the places is nearest: first the line counts, then the way to the side. */
export function nearest(places: Point[], { x, y }: Point): number {
  const least = (values: number[]) => values.reduce((a, b) => Math.min(a, b), Infinity);
  const off = least(places.map((place) => Math.abs(place.y - y)));
  const ways = places.map((place) => (Math.abs(place.y - y) === off ? Math.abs(place.x - x) : Infinity));
  return ways.indexOf(least(ways));
}

type Press = { item: HTMLElement; pointerId: number; start: Point; pointer: Point };

/** Where everything stands with one item in each of the places. */
type Places = {
  item: HTMLElement;
  others: HTMLElement[];
  /** The place it has in the page. */
  from: number;
  /** For each place of the item: the corners of all, in that order. */
  corners: Point[][];
};

type Drag = Places & {
  /** The place where it would go now. */
  place: number;
  /** From the corner of the item to the pointer. */
  grip: Point;
};

/** Lets a person sort the children of `list`, which wrap into lines, by dragging
 * them, or with Ctrl and the arrow keys. A click on one still is a click.
 *
 * `sort` is called with the new order and has to put the children into it.
 * `preview` is called with the order in which they are seen meanwhile. Whatever
 * else changes the children has to go through `change`. */
export function reorder(
  list: HTMLElement,
  on: {
    sort: (items: HTMLElement[], moved: HTMLElement) => void;
    preview: (items: HTMLElement[]) => void;
  },
) {
  let press: Press | null = null;
  let drag: Drag | null = null;
  /** The dragged item stays where it is in the page, but can't be seen. This copy
   * lies above everything, or the list would cut it off. Also there while it glides
   * to its place. */
  let copy: HTMLElement | null = null;
  let landing = 0;
  let listeners = new AbortController();
  /** From the start of a drag to the next press: letting go isn't a click. */
  let noClick = false;
  /** While `sort` is being called. */
  let isSorting = false;
  let frame = 0;

  const items = () => [...list.children] as HTMLElement[];
  const lifted = () => items().find((item) => item.hasAttribute("data-lifted"));

  function itemOf(target: EventTarget | null): HTMLElement | null {
    return items().find((item) => item.contains(target as Node)) ?? null;
  }

  function onpointerdown(event: PointerEvent): void {
    if (press) return;
    noClick = false;
    const item = itemOf(event.target);
    if (!item || event.button !== 0 || !event.isPrimary || list.children.length < 2) return;
    press = { item, pointerId: event.pointerId, start: pointOf(event), pointer: pointOf(event) };

    listeners = new AbortController();
    const options = { signal: listeners.signal };
    const cancel = () => end(false);
    window.addEventListener("pointermove", onpointermove, options);
    window.addEventListener("pointerup", (event) => isIt(event) && end(true), options);
    window.addEventListener("pointercancel", (event) => isIt(event) && end(false), options);
    window.addEventListener("blur", cancel, options);
    window.addEventListener("resize", cancel, options);
    // A finger first belongs to the item, which loses it to the list.
    list.addEventListener("lostpointercapture", (event) => event.target === list && cancel(), options);
    list.addEventListener("scroll", follow, options);
    // Before anything else that listens for Escape.
    window.addEventListener("keydown", onescape, { ...options, capture: true });
  }

  const isIt = ({ pointerId }: PointerEvent) => pointerId === press?.pointerId;

  function onpointermove(event: PointerEvent): void {
    if (!press || !isIt(event)) return;
    // Another button was pressed too, or this one was let go where nobody noticed.
    if (event.buttons !== 1) return end(false);
    press.pointer = pointOf(event);
    const { start, pointer } = press;
    if (!drag && Math.hypot(pointer.x - start.x, pointer.y - start.y) < START_PX) return;
    if (!drag) begin(press);
    follow();
  }

  function onescape(event: KeyboardEvent): void {
    if (!drag || event.key !== "Escape") return;
    event.preventDefault();
    event.stopPropagation();
    end(false);
  }

  function begin({ item, pointerId, start }: Press): void {
    land();
    noClick = true;
    item.toggleAttribute("data-lifted", true);
    const { x, y } = item.getBoundingClientRect();
    const places = placesFor(item);
    drag = { ...places, place: places.from, grip: { x: start.x - x, y: start.y - y } };
    copy = h("div", { class: "lifted", "aria-hidden": "true", inert: true });
    drawCopy();
    document.body.append(copy);
    list.toggleAttribute("data-sorting", true);
    list.setPointerCapture(pointerId);
  }

  /** Reads all sizes, but no place, so it doesn't matter where something glides. */
  function placesFor(item: HTMLElement): Places {
    const all = items();
    const others = all.filter((other) => other !== item);
    const sizes = new Map(all.map((one) => [one, one.getBoundingClientRect()]));
    const { columnGap, rowGap } = getComputedStyle(list);
    const room = list.getBoundingClientRect().width - (list.offsetWidth - list.clientWidth);
    const step = sizes.get(item)!.height + (parseFloat(rowGap) || 0);
    const corners = all.map((_, place) => {
      const widths = withItem(others, item, place).map((one) => sizes.get(one)!.width);
      return lines(widths, room, parseFloat(columnGap) || 0, step);
    });
    return { item, others, from: all.indexOf(item), corners };
  }

  /** Puts the copy to the pointer and makes room in the nearest place. */
  function follow(): void {
    if (!drag || !press || !copy) return;
    const { pointer } = press;
    const box = list.getBoundingClientRect();
    const corner = { x: pointer.x - drag.grip.x, y: pointer.y - drag.grip.y };
    moveBy(copy, corner);

    // Above and below the list the nearest line that can be seen counts.
    const lowest = Math.max(box.top, box.bottom - drag.item.offsetHeight);
    const y = Math.min(Math.max(corner.y, box.top), lowest);
    const slots = drag.corners.map((corners, place) => corners[place]);
    const place = nearest(slots, { x: corner.x - box.left, y: y - box.top + list.scrollTop });
    if (place !== drag.place) {
      drag.place = place;
      makeRoom();
      showPreview();
    }
    if (frame === 0 && speed() !== 0) scroll();
  }

  /** Moves the others to where they will stand if the item is let go now. */
  function makeRoom(): void {
    const { others, corners, from, place } = drag!;
    others.forEach((other, i) => {
      const now = corners[from][i < from ? i : i + 1];
      const then = corners[place][i < place ? i : i + 1];
      moveBy(other, { x: then.x - now.x, y: then.y - now.y });
    });
  }

  function showPreview(): void {
    const { others, item, place } = drag!;
    on.preview(withItem(others, item, place));
    drawCopy();
  }

  function drawCopy(): void {
    const now = drag!.item.cloneNode(true) as HTMLElement;
    now.removeAttribute("data-lifted");
    // Otherwise its picture would be loaded again.
    if (!copy!.firstChild?.isEqualNode(now)) copy!.replaceChildren(now);
  }

  /** In pixels per millisecond, negative upwards. */
  function speed(): number {
    if (!press || !drag) return 0;
    const { start, pointer } = press;
    const { top, bottom } = list.getBoundingClientRect();
    const [above, below] = [top + EDGE_PX - pointer.y, pointer.y - (bottom - EDGE_PX)];
    const ramp = (way: number) => Math.min(way / RAMP_PX, 1) * FASTEST_PX_PER_MS;
    // Whoever takes an item near the edge doesn't mean to scroll yet.
    if (below > 0 && pointer.y > start.y) return ramp(below);
    if (above > 0 && pointer.y < start.y) return -ramp(above);
    return 0;
  }

  /** Scrolls until the pointer leaves the edge. `follow` hears of it as of any
   * other scrolling. */
  function scroll(last: number | null = null, rest = 0): void {
    frame = requestAnimationFrame((now) => {
      frame = 0;
      const pace = speed();
      if (pace === 0) return;
      // The list only takes whole pixels.
      const way = rest + pace * Math.min(Math.max(now - (last ?? now), 0), 50);
      list.scrollTop += Math.trunc(way);
      scroll(now, way - Math.trunc(way));
    });
  }

  /** The press is over, and the drag with it. Nothing moves yet. */
  function stop(): void {
    const pointerId = press?.pointerId;
    press = drag = null;
    listeners.abort();
    if (pointerId !== undefined && list.hasPointerCapture(pointerId)) list.releasePointerCapture(pointerId);
  }

  function end(saves: boolean): void {
    const ended = drag;
    stop();
    if (!ended) return;
    const { item, others, from, place } = ended;
    const before = seen();
    isSorting = true;
    if (saves && place !== from) on.sort(withItem(others, item, place), item);
    else on.preview(items());
    isSorting = false;
    item.scrollIntoView({ block: "nearest" });
    settle(before);
  }

  /** Runs `draw`, which may change the children. If something was dragged just now,
   * everything glides to where it belongs then. Without its item a drag ends. */
  function change(draw: () => void): void {
    if (!copy || isSorting) return draw();
    const before = seen();
    draw();
    if (!lifted()) {
      stop();
      land();
    }
    if (!isSame(before, seen())) settle(before);
    if (drag) showPreview();
  }

  /** Lets everything glide from where it was `before` to where it belongs. */
  function settle(before: Map<HTMLElement, DOMRect>): void {
    // First all at once back to where it was.
    list.toggleAttribute("data-still", true);
    for (const item of items()) moveBy(item, { x: 0, y: 0 });
    const now = seen();
    for (const [item, { x, y }] of now) {
      const was = before.get(item);
      if (was && !item.hasAttribute("data-lifted")) moveBy(item, { x: was.x - x, y: was.y - y });
    }
    // Reading makes the browser take note of it.
    list.getBoundingClientRect();
    list.toggleAttribute("data-still", false);

    if (drag) {
      Object.assign(drag, placesFor(drag.item));
      drag.place = Math.min(drag.place, drag.others.length);
      makeRoom();
      return follow();
    }
    for (const item of items()) moveBy(item, { x: 0, y: 0 });
    if (!copy) return;
    copy.toggleAttribute("data-landing", true);
    moveBy(copy, now.get(lifted()!)!);
    // Nothing glides with reduced motion.
    const time = parseFloat(getComputedStyle(copy).transitionDuration) * 1000 || 0;
    clearTimeout(landing);
    if (time === 0) land();
    else landing = window.setTimeout(land, time);
  }

  const seen = () => new Map(items().map((item) => [item, item.getBoundingClientRect()]));

  /** The item itself takes the place of its copy again. */
  function land(): void {
    clearTimeout(landing);
    copy?.remove();
    copy = null;
    list.removeAttribute("data-sorting");
    for (const item of items()) item.removeAttribute("data-lifted");
  }

  function onkeydown(event: KeyboardEvent): void {
    const { key, ctrlKey, shiftKey, altKey, metaKey } = event;
    const item = itemOf(event.target);
    if (!item || !ARROWS.includes(key) || !ctrlKey || shiftKey || altKey || metaKey) return;
    event.preventDefault();
    if (drag) return;
    land();
    const { others, from, corners } = placesFor(item);
    const place = { ArrowLeft: from - 1, ArrowRight: from + 1 }[key] ?? nextLine(key === "ArrowUp" ? -1 : 1);
    if (place === from || place < 0 || place > others.length) return;
    on.sort(withItem(others, item, place), item);
    item.scrollIntoView({ block: "nearest" });

    function nextLine(direction: number): number {
      const { x, y } = corners[from][from];
      const step = item!.getBoundingClientRect().height;
      return nearest(corners.map((corners, place) => corners[place]), { x, y: y + direction * step });
    }
  }

  document.addEventListener("pointerdown", onpointerdown, { capture: true });
  list.addEventListener("keydown", onkeydown);
  const swallow = (event: Event) => {
    event.preventDefault();
    event.stopPropagation();
  };
  // Enter and Space also click, but without a click count.
  document.addEventListener(
    "click",
    (event) => (drag || (noClick && event.detail > 0)) && swallow(event),
    { capture: true },
  );
  document.addEventListener(
    "contextmenu",
    (event) => noClick && event.button === 2 && swallow(event),
    { capture: true },
  );

  return { change };
}

const pointOf = ({ clientX, clientY }: PointerEvent): Point => ({ x: clientX, y: clientY });

/** `others` with the item in that place. */
const withItem = (others: HTMLElement[], item: HTMLElement, place: number) => [
  ...others.slice(0, place),
  item,
  ...others.slice(place),
];

/** Whether the same elements stand in the same order and have the same width. */
function isSame(before: Map<HTMLElement, DOMRect>, now: Map<HTMLElement, DOMRect>): boolean {
  const [a, b] = [[...before], [...now]];
  return a.length === b.length && a.every(([item, { width }], i) => b[i][0] === item && b[i][1].width === width);
}

function moveBy(element: HTMLElement, { x, y }: Point): void {
  element.style.transform = x === 0 && y === 0 ? "" : `translate(${x}px, ${y}px)`;
}
