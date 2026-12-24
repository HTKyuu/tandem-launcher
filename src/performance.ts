import { avatar, h } from "./dom";
import { bytes, percent } from "./format";
import { arrange, setText, stillStarting, unknown } from "./home";
import { poll } from "./poll";
import { usageStats } from "./stat";
import { load, type Account, type Running, type Snapshot, type Usage } from "./state";

const EVERY_MS = 1000;
const columns = { name: "Account", cpu: "CPU", ram: "RAM", gpu: "GPU", vram: "VRAM" };
type Column = keyof typeof columns;
const NUMBERS = ["cpu", "ram", "gpu", "vram"] as const;
const FORMAT = { cpu: percent, ram: bytes, gpu: percent, vram: bytes };

type Numbers = Record<(typeof NUMBERS)[number], number | null>;

/** What all of them use together. null where nobody is known. */
export function totalOf(usages: Usage[]): Numbers {
  const sum = (of: (typeof NUMBERS)[number]) => {
    const known = usages.map((usage) => usage[of]).filter((value) => value !== null);
    return known.length === 0 ? null : known.reduce((total, value) => total + value, 0);
  };
  // They are measured one after another, so it can be a little more than there is.
  const share = (value: number | null) => (value === null ? null : Math.min(100, value));
  return { cpu: share(sum("cpu")), ram: sum("ram"), gpu: share(sum("gpu")), vram: sum("vram") };
}

type Line = { userId: number; name: string; usage: Usage | undefined };

/** Those without a value come last, whichever way it goes. */
export function sorted(lines: Line[], by: Column, down: boolean): Line[] {
  const way = down ? -1 : 1;
  return [...lines].sort((a, b) => {
    if (by === "name") return way * a.name.localeCompare(b.name) || a.userId - b.userId;
    const [one, other] = [a.usage?.[by] ?? null, b.usage?.[by] ?? null];
    if (one === null || other === null) return Number(one === null) - Number(other === null);
    return way * (one - other) || a.name.localeCompare(b.name) || a.userId - b.userId;
  });
}

/** What all running accounts use. `openDetails` as in home.ts. */
export function performancePage(openDetails: (userId: number) => HTMLElement) {
  let running: Running[] = [];
  let accounts: Account[] = [];
  /** null until Rust has answered. */
  let usages: Map<number, Usage> | null = null;
  let by: Column = "ram";
  let isDown = true;
  let isVisible = false;

  const heading = h("h2", { tabindex: "-1" }, "Performance");
  const summary = h("p", { class: "num" });
  const { all: stats, add, clear } = usageStats();
  const heads = (Object.keys(columns) as Column[]).map((column) => {
    const button = h("button", { type: "button", onclick: () => sortBy(column) }, columns[column]);
    return { column, cell: h("th", { scope: "col" }, button) };
  });
  const body = h("tbody");
  const table = h("table", { class: "num" }, h("thead", {}, h("tr", {}, ...heads.map(({ cell }) => cell))), body);
  const full = h("div", {}, h("div", { class: "stats" }, ...stats.map(({ element }) => element)), table);
  const empty = h("div", { class: "empty" }, h("b", {}, "No Roblox windows open"));
  const element = h("div", { class: "perf" }, h("div", { class: "hd" }, heading, summary), full, empty);
  const rows = new Map<number, ReturnType<typeof newRow>>();

  function sortBy(column: Column): void {
    // The biggest first, but names from A on.
    isDown = by === column ? !isDown : column !== "name";
    by = column;
    draw(true);
  }

  /** `now`: the rows move even under the pointer. */
  function draw(now = false): void {
    for (const { column, cell } of heads) {
      if (column === by) cell.setAttribute("aria-sort", isDown ? "descending" : "ascending");
      else cell.removeAttribute("aria-sort");
    }
    const focused = document.activeElement as HTMLElement;
    // The columns go too when there is nothing left.
    const hadFocus = (running.length > 0 ? body : full).contains(focused);
    if (hadFocus && running.length === 0) heading.focus({ preventScroll: true });
    full.hidden = running.length === 0;
    empty.hidden = running.length > 0;

    for (const [userId, row] of rows) {
      if (running.some((one) => one.userId === userId)) continue;
      row.element.remove();
      rows.delete(userId);
    }
    const lines = running.map(({ userId }) => {
      const account = accounts.find((one) => one.userId === userId) ?? unknown(userId);
      const usage = usages?.get(userId);
      const row = rows.get(userId) ?? newRow(() => openDetails(userId).focus({ preventScroll: true }));
      rows.set(userId, row);
      row.show(account, usage, usages !== null);
      return { userId, name: account.displayName, usage };
    });
    // Nothing moves away while somebody aims at it.
    const isStill = !now && body.matches(":hover");
    const isThere = ({ userId }: Line) => rows.get(userId)!.element.isConnected;
    const order = isStill ? lines.filter((line) => !isThere(line)) : sorted(lines, by, isDown);
    const elements = order.map(({ userId }) => rows.get(userId)!.element);
    if (isStill) body.append(...elements);
    else arrange(body, elements);
    // Moving an element takes the focus from it.
    if (hadFocus && running.length > 0 && document.activeElement !== focused) (focused.isConnected ? focused : heading).focus({ preventScroll: true });
  }

  const measure = poll(EVERY_MS, async () => {
    const now = await load();
    if (!isVisible) return;
    usages = new Map(now.accounts.map((usage) => [usage.userId, usage]));
    add(running.length === 0 ? null : totalOf(now.accounts));
    const open = now.accounts.length;
    const more = Math.max(0, now.roomFor - stillStarting(running));
    const room = more > 0 ? `${more} more fit` : "no more fit";
    setText(summary, open > 0 && running.length > 0 ? `${open} ${open === 1 ? "account" : "accounts"}, ${room}` : "");
    draw();
  });

  /** Whether the person can see this page. */
  function setVisible(now: boolean): void {
    if (now === isVisible) return;
    isVisible = now;
    if (now) start();
    measure(isVisible && running.length > 0);
  }

  function start(): void {
    // What was measured before is long ago.
    usages = null;
    clear();
    setText(summary, "");
    draw(true);
  }

  function show(state: Pick<Snapshot, "running" | "accounts">): void {
    const wasEmpty = running.length === 0;
    ({ running, accounts } = state);
    if (wasEmpty || running.length === 0) start();
    else draw();
    measure(isVisible && running.length > 0);
  }

  const focusOn = (userId: number) => (rows.get(userId)?.button ?? heading).focus();

  return { element, show, setVisible, focusOn };
}

function newRow(open: () => void) {
  const face = h("span", { class: "face" });
  const name = h("span", { class: "name" });
  const button = h("button", { type: "button", "aria-haspopup": "dialog" }, face, name);
  const cells = NUMBERS.map((which) => ({ which, cell: h("td") }));
  // A click with the keys on the button also comes here.
  const element = h(
    "tr",
    { onclick: open },
    h("th", { scope: "row" }, button),
    ...cells.map(({ cell }) => cell),
  );
  let drawnFace = "";

  function show(account: Account, usage: Usage | undefined, isKnown: boolean): void {
    const newFace = JSON.stringify([account.avatarUrl, account.displayName]);
    if (newFace !== drawnFace) face.replaceChildren(avatar(account));
    drawnFace = newFace;
    setText(name, account.displayName);
    button.title = account.displayName;
    for (const { which, cell } of cells) {
      const value = usage?.[which] ?? null;
      setText(cell, value !== null ? FORMAT[which](value) : isKnown ? "–" : "");
    }
  }

  return { element, button, show };
}
