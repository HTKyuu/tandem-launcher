import { avatar, h } from "./dom";
import { icon } from "./icons";
import { showNotice } from "./notices";
import { closeRunning, type Account, type Running, type Snapshot } from "./state";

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

const hasTime = ({ phase }: Running) => phase === "inGame" || phase === "inApp";

function statusOf(running: Running): string {
  if (hasTime(running)) return clock(Date.now() - running.sinceMs);
  // Without a game ID nobody knows whether it joined.
  if (running.phase === "failed") return running.gameId === null ? "Not joined yet" : "Couldn't join";
  if (running.phase === "kicked") return "Kicked for idling";
  if (running.phase === "disconnected") return "Disconnected";
  return running.phase === "joining" ? "Joining" : "Starting";
}

/** The running Roblox windows. Shows nothing until the first state. */
export function homePage() {
  const heading = h("h2", { tabindex: "-1" }, "Running");
  const said = h("p", { class: "unseen", role: "status" });
  const list = h("div");
  const empty = h(
    "div",
    { class: "empty item", hidden: true },
    h("b", {}, "No Roblox windows open"),
    h("p", {}, "Pick players below and press Play."),
  );
  const element = h("div", {}, h("div", { class: "hd" }, heading), said, list, empty);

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

    const focused = document.activeElement as HTMLElement;
    const next = element.contains(focused) ? nextFocus(focused, before, running) : null;

    for (const [key, card] of cards) {
      if (now.some((group) => group.key === key)) continue;
      cards.delete(key);
      // Its account may go on in another card. A copy fades out in its place.
      for (const { userId } of running) {
        const row = rows.get(userId)?.element;
        if (row && card.element.contains(row)) row.replaceWith(row.cloneNode(true));
      }
      leave(card.element);
    }
    for (const [userId, row] of rows) {
      if (running.some((one) => one.userId === userId)) continue;
      rows.delete(userId);
      row.release();
      // Otherwise it goes with its card.
      if (!row.element.closest("[data-out]")) leave(row.element);
    }

    const added: HTMLElement[] = [];
    for (const { key } of now) {
      if (cards.has(key)) continue;
      const card = newCard(key, sayCopied);
      cards.set(key, card);
      added.push(card.element);
    }
    arrange(list, now.map(({ key }) => cards.get(key)!.element));
    for (const group of now) {
      const card = cards.get(group.key)!;
      card.show(group);
      const members = group.running.map((one) => {
        const row = rows.get(one.userId) ?? newRow(one.userId);
        rows.set(one.userId, row);
        row.show(one, accounts.find(({ userId }) => userId === one.userId));
        return row.element;
      });
      const isNew = added.includes(card.element);
      if (!isNew) added.push(...members.filter((row) => row.parentElement !== card.members));
      arrange(card.members, members);
    }
    if (!isFirst) enter(added);
    showEmpty(isFirst);

    if (focused !== document.activeElement || focused.closest("[data-out]")) {
      // Moving an element takes the focus from it.
      const target = element.contains(focused) && !focused.closest("[data-out]") ? focused : next;
      target?.focus({ preventScroll: true });
    }
    run();
  }

  /** Where the focus goes if `focused` goes: to the row that follows, or else the
   * one before. Not to its cross, where a second Enter would close it too. */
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

function newCard(key: number, sayCopied: (label: string) => void) {
  const id = `group-${key}`;
  const name = h("h3", { class: "name", id });
  const line = h("p", { class: "name" });
  const place = copyButton("Place ID", sayCopied);
  const game = copyButton("Game ID", sayCopied);
  const members = h("ul", { class: "mem" });
  const element = h(
    "section",
    { class: "srv item", "aria-labelledby": id },
    h("div", { class: "h" }, h("div", {}, name, line), place.element, game.element),
    members,
  );

  function show(group: Group): void {
    const head = headOf(group);
    // They may be cut off.
    setText(name, head.name);
    name.title = head.name;
    setText(line, head.line);
    line.title = head.line;
    place.show(head.placeId === null ? null : String(head.placeId));
    game.show(head.gameId);
  }

  return { element, members, show };
}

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

function newRow(userId: number) {
  const face = h("span", { class: "face" });
  const name = h("span", { class: "name" });
  const status = h("small", { class: "num" });
  const cross = h("button", { type: "button", class: "x", onclick: close }, icon("x"));
  // The focus can come here when another row is gone.
  const element = h("li", { class: "m item", tabindex: "-1" }, face, name, status, cross);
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
    cross.setAttribute("aria-label", `Close ${known.displayName}`);
    setText(status, statusOf(running));
  }

  function tick(): void {
    if (hasTime(running)) setText(status, statusOf(running));
  }

  function close(event: MouseEvent): void {
    // The second click of a double-click can hit the row that came up.
    if (closing !== 0 || event.detail > 1) return;
    closing = window.setTimeout(release, CLOSING_MS);
    drawClosing();
    closeRunning(userId).catch((error) => {
      console.error(error);
      release();
    });
  }

  /** The cross works again. */
  function release(): void {
    clearTimeout(closing);
    closing = 0;
    drawClosing();
  }

  function drawClosing(): void {
    element.toggleAttribute("data-closing", closing !== 0);
    cross.setAttribute("aria-disabled", String(closing !== 0));
  }

  return { element, show, tick, release, hasTime: () => hasTime(running) };
}

const unknown = (userId: number): Account => ({
  userId,
  name: "",
  displayName: "This account",
  avatarUrl: null,
  needsLogin: false,
});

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
