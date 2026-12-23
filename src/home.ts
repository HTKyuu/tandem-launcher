import { avatar, h } from "./dom";
import { icon } from "./icons";
import { menu, type Entry } from "./menu";
import { showNotice } from "./notices";
import {
  closeRunning,
  rejoin,
  setHidden,
  type Account,
  type Running,
  type Snapshot,
} from "./state";

/** As long as the way out takes in styles.css. */
export const LEAVING_MS = 130;
const COPIED_MS = 1500;
/** Rust gives Roblox 5 seconds to close by itself. */
const CLOSING_MS = 10_000;

/** Accounts in the same server, or a single one. */
export type Group = {
  /** Stays the same as long as the group goes on, also with other accounts. */
  key: number;
  gameId: string | null;
  running: Running[];
};

let lastKey = 0;

/** Puts accounts with the same game ID together. The longest running one comes
 * first, but groups that were there `before` keep their place: the person may
 * just be aiming at a button, and an account's time begins again when its Roblox
 * opens. */
export function groups(running: Running[], before: Group[] = []): Group[] {
  const now: Group[] = [];
  for (const account of running) {
    const { gameId } = account;
    const same = gameId === null ? undefined : now.find((group) => group.gameId === gameId);
    if (same) same.running.push(account);
    else now.push({ key: 0, gameId, running: [account] });
  }

  // Which group goes on is decided by the game ID, and then by the accounts:
  // those that only now get their game ID.
  const goOnIf = (isSame: (group: Group, earlier: Group) => boolean) => {
    for (const group of now.filter(({ key }) => key === 0)) {
      const earlier = before.find(
        (one) => isSame(group, one) && !now.some(({ key }) => key === one.key),
      );
      if (earlier) group.key = earlier.key;
    }
  };
  goOnIf((group, earlier) => group.gameId !== null && group.gameId === earlier.gameId);
  goOnIf((group, earlier) =>
    group.running.some(({ userId }) => earlier.running.some((one) => one.userId === userId)),
  );

  const since = (group: Group) => Math.min(...group.running.map(({ sinceMs }) => sinceMs));
  const added = now.filter(({ key }) => key === 0).sort((a, b) => since(a) - since(b));
  for (const group of added) group.key = ++lastKey;
  const stayed = before.flatMap(({ key }) => now.find((group) => group.key === key) ?? []);
  return [...stayed, ...added];
}

/** `0:08`, `12:06` or `1:02:03`. */
export function clock(ms: number): string {
  const seconds = Math.max(0, Math.floor(ms / 1000));
  const two = (number: number) => String(number).padStart(2, "0");
  const minutes = Math.floor(seconds / 60);
  const end = two(seconds % 60);
  if (minutes < 60) return `${minutes}:${end}`;
  return `${Math.floor(minutes / 60)}:${two(minutes % 60)}:${end}`;
}

/** What a group is called, the line below that, and what can be copied. */
function headOf({ gameId, running }: Group) {
  const { placeId, gameName } = running[0];
  const has = (phase: Running["phase"]) => running.some((one) => one.phase === phase);
  // It keeps the place it was in before.
  if (has("inApp")) return { name: "Roblox", line: "Open, in no game", placeId: null, gameId: null };

  const name = gameName ?? (placeId === null ? "Roblox" : `Place ${placeId}`);
  if (has("inGame")) {
    const count = running.filter((one) => !isOut(one)).length;
    const line = count > 1 ? `${count} accounts in the same server` : "1 account";
    return { name, line, placeId, gameId };
  }
  if (has("joining")) return { name, line: "Joining", placeId, gameId: null };
  if (has("starting")) return { name, line: "Starting", placeId, gameId: null };
  // Those that were kicked together all say the same.
  const lines = new Set(running.map((one) => one.message ?? statusOf(one)));
  // The messages of failed ones are whole sentences.
  const line = [...lines].join(", ").replace(/\., /g, ". ");
  return { name, line, placeId, gameId };
}

/** It is in no game anymore, or never got there. */
const isOut = ({ phase }: Running) =>
  phase === "failed" || phase === "kicked" || phase === "disconnected";

/** The line under the name, "" if the account is not out. The head says why one
 * failed, in a whole sentence. */
function reasonOf(running: Running): string {
  if (running.phase !== "kicked" && running.phase !== "disconnected") return "";
  const { message } = running;
  const status = statusOf(running);
  return running.phase === "disconnected" && message !== null ? `${status}: ${message}` : status;
}

const hasTime = ({ phase }: Running) => phase === "inGame" || phase === "inApp";

function statusOf(running: Running): string {
  if (hasTime(running)) {
    const time = clock(Date.now() - running.sinceMs);
    return running.hidden ? `Hidden · ${time}` : time;
  }
  // Without a game ID nobody knows whether it joined.
  if (running.phase === "failed") return running.gameId === null ? "Not joined yet" : "Couldn't join";
  if (running.phase === "kicked") return "Kicked for idling";
  if (running.phase === "disconnected") return "Disconnected";
  return running.phase === "joining" ? "Joining" : "Starting";
}

/** The running Roblox windows. Shows nothing until the first state. `openDetails`
 * is called when the person wants to see what an account uses. */
export function homePage(openDetails: (userId: number) => void) {
  const heading = h("h2", { tabindex: "-1" }, "Running");
  const said = h("p", { class: "unseen", role: "status" });
  const list = h("div");
  const empty = h(
    "div",
    { class: "empty item", hidden: true },
    h("b", {}, "No Roblox windows open"),
    h("p", {}, "Pick players below and press Play."),
  );
  const dots = menu();
  const element = h(
    "div",
    {},
    h("div", { class: "hd" }, heading),
    said,
    list,
    empty,
    dots.element,
  );

  /** null until the first state. */
  let shown: Group[] | null = null;
  const cards = new Map<number, ReturnType<typeof newCard>>();
  const rows = new Map<number, ReturnType<typeof newRow>>();

  let saidUntil = 0;
  /** For screen readers. */
  function sayCopied(label: string): void {
    said.textContent = `${label} copied`;
    clearTimeout(saidUntil);
    saidUntil = window.setTimeout(() => (said.textContent = ""), COPIED_MS);
  }

  function show({ running, accounts }: Pick<Snapshot, "running" | "accounts">): void {
    const isFirst = shown === null;
    const before = shown ?? [];
    const now = groups(running, before);
    shown = now;

    // The open menu has the focus for its button, and keeps it.
    const opener = dots.opener();
    const focused = opener ?? (document.activeElement as HTMLElement);
    const next = element.contains(focused) ? nextFocus(focused, before, running) : null;

    for (const [key, card] of cards) {
      if (now.some((group) => group.key === key)) continue;
      cards.delete(key);
      // Its account may go on in another card. A copy fades out in its place.
      for (const { userId } of running) {
        const row = rows.get(userId)?.element;
        if (row && card.element.contains(row)) row.replaceWith(copyOf(row));
      }
      card.release(next);
      leave(card.element);
    }
    for (const [userId, row] of rows) {
      if (running.some((one) => one.userId === userId)) continue;
      rows.delete(userId);
      row.release(next);
      // Otherwise it goes with its card.
      if (!row.element.closest("[data-out]")) leave(row.element);
    }

    const added: HTMLElement[] = [];
    for (const { key } of now) {
      if (cards.has(key)) continue;
      const card = newCard(key, dots, sayCopied);
      cards.set(key, card);
      added.push(card.element);
    }
    arrange(list, now.map(({ key }) => cards.get(key)!.element));
    for (const group of now) {
      const card = cards.get(group.key)!;
      const its = group.running.map((one) => {
        const row = rows.get(one.userId) ?? newRow(one.userId, dots, openDetails);
        rows.set(one.userId, row);
        row.show(one, accounts.find(({ userId }) => userId === one.userId));
        return row;
      });
      card.show(group, its);
      const members = its.map((row) => row.element);
      const isNew = added.includes(card.element);
      if (!isNew) added.push(...members.filter((row) => row.parentElement !== card.members));
      arrange(card.members, members);
    }
    if (!isFirst) enter(added);
    showEmpty(isFirst);
    dots.refresh();

    if (opener === null && (focused !== document.activeElement || focused.closest("[data-out]"))) {
      // Moving an element takes the focus from it.
      const target = element.contains(focused) && !focused.closest("[data-out]") ? focused : next;
      target?.focus({ preventScroll: true });
    }
    run();
  }

  /** Where the focus goes if `focused` goes: to the row that follows, or else the
   * one before. Not to its button, where a second Enter would open the menu. */
  function nextFocus(focused: Element, before: Group[], running: Running[]): HTMLElement {
    const users = before.flatMap((group) => group.running.map(({ userId }) => userId));
    const at = users.findIndex((userId) => {
      const row = rows.get(userId)!.element;
      return row.contains(focused) || row.closest(".srv")!.contains(focused.closest(".h"));
    });
    const stays = (userId: number) => running.some((one) => one.userId === userId);
    const userId = users.slice(at).find(stays) ?? users.slice(0, at).reverse().find(stays);
    return userId === undefined ? heading : rows.get(userId)!.element;
  }

  function showEmpty(isFirst: boolean): void {
    const wasHidden = empty.hidden;
    // The last one fades out first.
    empty.hidden = shown!.length > 0 || list.hasChildNodes();
    if (wasHidden && !empty.hidden && !isFirst) enter([empty]);
  }

  function leave(going: HTMLElement): void {
    going.toggleAttribute("data-out", true);
    going.toggleAttribute("inert", true);
    setTimeout(() => {
      going.remove();
      showEmpty(false);
    }, LEAVING_MS);
  }

  let isVisible = false;
  let timer = 0;

  /** One timer for all, and only while there is a time to see. */
  function run(): void {
    const isNeeded = isVisible && !document.hidden && [...rows.values()].some((row) => row.hasTime());
    if (isNeeded && timer === 0) timer = window.setInterval(tick, 1000);
    if (!isNeeded) {
      clearInterval(timer);
      timer = 0;
    }
  }

  function tick(): void {
    for (const row of rows.values()) row.tick();
  }

  /** Whether the person can see Home at all. */
  function setVisible(now: boolean): void {
    isVisible = now;
    tick();
    run();
  }
  document.addEventListener("visibilitychange", () => setVisible(isVisible));

  return { element, show, setVisible };
}

type Menu = ReturnType<typeof menu>;
type Row = ReturnType<typeof newRow>;

function newCard(key: number, dots: Menu, sayCopied: (label: string) => void) {
  const id = `group-${key}`;
  const name = h("h3", { class: "name", id });
  const line = h("p", { class: "name" });
  const place = copyButton("Place ID", sayCopied);
  const game = copyButton("Game ID", sayCopied);
  let rows: Row[] = [];
  const button = dots.button(() => allEntries(rows));
  button.element.addEventListener("contextmenu", button.open);
  const members = h("ul", { class: "mem" });
  const element = h(
    "section",
    { class: "srv item", "aria-labelledby": id },
    h("div", { class: "h" }, h("div", {}, name, line), place.element, game.element, button.element),
    members,
  );

  function show(group: Group, its: Row[]): void {
    rows = its;
    const head = headOf(group);
    // They may be cut off.
    setText(name, head.name);
    name.title = head.name;
    setText(line, head.line);
    line.title = head.line;
    place.show(head.placeId === null ? null : String(head.placeId));
    game.show(head.gameId);
    button.element.setAttribute("aria-label", `Actions for all in ${head.name}`);
  }

  return { element, members, show, release: button.remove };
}

/** Each does it for those that can. */
function allEntries(rows: Row[]): Entry[][] {
  const usersOf = (some: Row[]) => some.map((row) => row.userId);
  const windows = rows.filter((row) => row.can().window);
  const hidden = usersOf(windows.filter((row) => row.isHidden()));
  const shown = usersOf(windows.filter((row) => !row.isHidden()));
  const back = usersOf(rows.filter((row) => row.can().rejoin));
  return [
    [
      { icon: "show", label: "Show all", isOff: hidden.length === 0, act: () => hide(hidden, false) },
      { icon: "hide", label: "Hide all", isOff: shown.length === 0, act: () => hide(shown, true) },
      { icon: "rejoin", label: "Rejoin all", isOff: back.length === 0, act: () => start(back, true) },
    ],
    [{ icon: "x", label: "Close all", isOff: false, act: () => rows.forEach((row) => row.close()) }],
  ];
}

const hide = (userIds: number[], hidden: boolean) =>
  void setHidden(userIds, hidden).catch(console.error);

const start = (userIds: number[], sameServer: boolean) =>
  void rejoin(userIds, sameServer).catch(console.error);

/** Its icon becomes a check mark for a moment. Off without a text. */
function copyButton(label: string, sayCopied: (label: string) => void) {
  let text: string | null = null;
  let done = 0;
  const icons = h("span", { class: "sw" }, icon("copy"), icon("check"));
  const element = h("button", { type: "button", class: "cp", title: "Copy", onclick: copy }, label, icons);

  async function copy(event: MouseEvent): Promise<void> {
    if (text === null) return;
    // Enter and Space also click, but without a click count.
    element.toggleAttribute("data-instant", event.detail === 0);
    try {
      await navigator.clipboard.writeText(text);
    } catch (error) {
      console.error(error);
      element.removeAttribute("data-done");
      return showNotice("Couldn't copy.");
    }
    sayCopied(label);
    element.toggleAttribute("data-done", true);
    clearTimeout(done);
    done = window.setTimeout(() => element.removeAttribute("data-done"), COPIED_MS);
  }

  function show(now: string | null): void {
    text = now;
    // With `disabled` it would lose the focus.
    element.setAttribute("aria-disabled", String(now === null));
  }

  return { element, show };
}

function newRow(userId: number, dots: Menu, openDetails: (userId: number) => void) {
  const face = h("span", { class: "face" });
  const name = h("span", { class: "name" });
  const reason = h("p");
  const status = h("small", { class: "num" });
  const button = dots.button(entries);
  // The focus can come here when another row is gone.
  const element = h(
    "li",
    { class: "m item", tabindex: "-1", oncontextmenu: button.open },
    face,
    h("div", {}, name, reason),
    status,
    button.element,
  );
  let running: Running;
  let drawnFace = "";
  let closing = 0;

  function show(now: Running, account: Account | undefined): void {
    running = now;
    // The same words as in the notices.
    const known = account ?? unknown(userId);
    const newFace = JSON.stringify([known.avatarUrl, known.displayName]);
    if (newFace !== drawnFace) face.replaceChildren(avatar(known));
    drawnFace = newFace;
    setText(name, known.displayName);
    element.title = account ? `${known.displayName} (@${known.name})` : "";
    button.element.setAttribute("aria-label", `Actions for ${known.displayName}`);
    setText(reason, reasonOf(running));
    reason.title = reason.textContent;
    element.toggleAttribute("data-warn", running.phase === "kicked");
    drawStatus();
  }

  function drawStatus(): void {
    // The line under the name says it already.
    setText(status, reasonOf(running) === "" ? statusOf(running) : "");
  }

  function tick(): void {
    if (hasTime(running)) drawStatus();
  }

  /** What the menu can do now, apart from closing. */
  function can() {
    const isThere = closing === 0 && running.phase !== "starting";
    // Rust leaves alone what joins, and what has no place.
    const restart = isThere && running.phase !== "joining" && running.placeId !== null;
    return { window: isThere, restart, rejoin: restart && running.gameId !== null };
  }

  function entries(): Entry[][] {
    const { window, restart, rejoin } = can();
    const { hidden } = running;
    return [
      [
        { icon: "details", label: "Details", isOff: !window, act: () => openDetails(userId) },
        {
          icon: hidden ? "show" : "hide",
          label: hidden ? "Show window" : "Hide window",
          isOff: !window,
          act: () => hide([userId], !hidden),
        },
      ],
      [
        { icon: "rejoin", label: "Rejoin server", isOff: !rejoin, act: () => start([userId], true) },
        { icon: "restart", label: "Restart", isOff: !restart, act: () => start([userId], false) },
      ],
      [{ icon: "x", label: "Close Roblox", isOff: false, act: close }],
    ];
  }

  /** Can be asked for again while it closes. */
  function close(): void {
    clearTimeout(closing);
    closing = window.setTimeout(notClosing, CLOSING_MS);
    drawClosing();
    closeRunning(userId).catch((error) => {
      console.error(error);
      notClosing();
    });
  }

  function notClosing(): void {
    clearTimeout(closing);
    closing = 0;
    drawClosing();
  }

  function drawClosing(): void {
    element.toggleAttribute("data-closing", closing !== 0);
    dots.refresh();
  }

  /** The account is gone. An open menu gives the focus to `next`. */
  function release(next: HTMLElement | null): void {
    button.remove(next);
    notClosing();
  }

  return {
    userId,
    element,
    show,
    tick,
    can,
    isHidden: () => running.hidden,
    close,
    release,
    hasTime: () => hasTime(running),
  };
}

const unknown = (userId: number): Account => ({
  userId,
  name: "",
  displayName: "This account",
  avatarUrl: null,
  needsLogin: false,
});

/** To look at only. Without ids, or it would be found in place of the element. */
function copyOf(element: HTMLElement): Node {
  const copy = element.cloneNode(true) as HTMLElement;
  for (const inside of copy.querySelectorAll("[id]")) inside.removeAttribute("id");
  return copy;
}

/** The same text again would be a change for a screen reader. */
export function setText(element: HTMLElement, text: string): void {
  if (element.textContent !== text) element.textContent = text;
}

/** Puts the elements in this order and moves as few as possible. Those on their
 * way out stay where they are. */
export function arrange(parent: HTMLElement, elements: HTMLElement[]): void {
  const staying = (from: Element | null) => {
    while (from?.hasAttribute("data-out")) from = from.nextElementSibling;
    return from;
  };
  let at = staying(parent.firstElementChild);
  for (const element of elements) {
    if (element === at) at = staying(at.nextElementSibling);
    else parent.insertBefore(element, at);
  }
}

/** Fades in. Measuring makes the browser notice where the way begins, for all
 * elements at once, so all have to be marked by then. After that the mark has to
 * go, or they would fade in again when the tab is opened. */
export function enter(elements: HTMLElement[]): void {
  for (const element of elements) element.toggleAttribute("data-new", true);
  elements[0]?.getBoundingClientRect();
  for (const element of elements) element.removeAttribute("data-new");
}
