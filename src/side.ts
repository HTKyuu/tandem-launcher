import { avatar, h } from "./dom";
import { reasonOf, setText, statusOf, unknown } from "./home";
import { icon } from "./icons";
import type { Account, Running, Snapshot } from "./state";

/** What Escape closes first. */
const ABOVE = ':is(.menu, .list)[data-state="open"], :is(.pop, .over)[data-open], [data-sorting]';

/** Closes the one that is open: they are all in the same place. */
let closeOther = () => {};
let lastId = 0;

/** A panel on the right above the page, for one running account at a time. Its
 * picture, its name and where it is are on top, then comes `content`. */
export function sidePanel(
  what: string,
  on: {
    /** It is for another account than before, or was closed. */
    opening: () => void;
    /** After it has opened or closed. */
    changed: (isOpen: boolean) => void;
    /** Something may be different now. */
    draw: (running: Running) => void;
    /** Gives the focus back to where it was opened. */
    focusOn: (userId: number) => void;
  },
  ...content: HTMLElement[]
) {
  const face = h("span", { class: "face" });
  const name = h("h3", { class: "name", id: `side-${++lastId}` });
  const line = h("p", { class: "name" });
  const cross = h(
    "button",
    { type: "button", class: "x", "aria-label": `Close ${what}`, title: "Close", onclick: () => close() },
    icon("x"),
  );
  const element = h(
    "aside",
    { class: "side", role: "dialog", "aria-labelledby": name.id, tabindex: "-1", inert: true },
    h("div", { class: "h" }, face, h("div", {}, name, line), cross),
    ...content,
  );

  let state: Pick<Snapshot, "running" | "accounts"> = { running: [], accounts: [] };
  /** The account it is open for, or was. */
  let userId: number | null = null;
  let isOpen = false;
  let drawnFace = "";

  /** Returns what gets the focus. */
  function open(now: number): HTMLElement {
    if (closeOther !== close) closeOther();
    closeOther = close;
    if (!isOpen || now !== userId) on.opening();
    userId = now;
    isOpen = true;
    draw();
    element.removeAttribute("inert");
    element.toggleAttribute("data-open", true);
    on.changed(true);
    return element;
  }

  function close(): void {
    if (!isOpen) return;
    isOpen = false;
    on.changed(false);
    const hadFocus = element.contains(document.activeElement);
    element.removeAttribute("data-open");
    element.toggleAttribute("inert", true);
    if (hadFocus) on.focusOn(userId!);
  }

  /** Call it after Home has its state. */
  function show(now: Pick<Snapshot, "running" | "accounts">): void {
    state = now;
    if (!isOpen) return;
    if (state.running.some((running) => running.userId === userId)) draw();
    else close();
  }

  function draw(): void {
    const running = state.running.find((running) => running.userId === userId);
    // While it goes, it stays as it was.
    if (!running) return;
    const account: Account =
      state.accounts.find((account) => account.userId === userId) ?? unknown(running.userId);
    const newFace = JSON.stringify([account.avatarUrl, account.displayName]);
    if (newFace !== drawnFace) face.replaceChildren(avatar(account));
    drawnFace = newFace;
    setText(name, account.displayName);
    name.title = account.displayName;
    setText(line, lineOf(running));
    line.title = line.textContent;
    element.toggleAttribute("data-warn", running.phase === "kicked");
    on.draw(running);
  }

  /** Wherever the focus is. But first Escape closes what is open above, and that
   * is still open here: nothing hears the key earlier. */
  window.addEventListener(
    "keydown",
    (event) => {
      if (event.key === "Escape" && !document.querySelector(ABOVE)) close();
    },
    { capture: true },
  );

  return { element, open, close, show, draw, isOpen: () => isOpen, userId: () => userId! };
}

/** Where the account is, or what is the matter. */
function lineOf(running: Running): string {
  const { phase, gameName, placeId } = running;
  const name = gameName ?? (placeId === null ? "Roblox" : `place ${placeId}`);
  if (phase === "inGame") return `In ${name}`;
  if (phase === "inApp") return "Open, in no game";
  if (phase === "starting" || phase === "joining") return `${statusOf(running)} ${name}`;
  return reasonOf(running) || statusOf(running);
}
