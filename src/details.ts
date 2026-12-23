import { copying } from "./copy";
import { avatar, h } from "./dom";
import { bytes, percent } from "./format";
import { clock, reasonOf, setText, statusOf, unknown, type Actions } from "./home";
import { icon } from "./icons";
import { poll } from "./poll";
import { details, load, type Details, type Running, type Snapshot, type Usage } from "./state";

const EVERY_MS = 1000;
/** So many readings a line shows, one per second. */
const MOST = 60;
const MB = 1024 * 1024;
const NONE = "Not available";
/** What Escape closes before the details. */
const ABOVE = ':is(.menu, .list)[data-state="open"], .pop[data-open], [data-sorting]';
/** The size of the drawing. CSS stretches it. */
const [WIDE, HIGH] = [100, 30];

/** What one account uses, on the right above the page. Measures only while it is
 * open. `home` does what its buttons say and gets the focus back. */
export function detailsPanel(home: {
  actions: (userId: number) => Actions | null;
  focusOn: (userId: number) => void;
}) {
  const face = h("span", { class: "face" });
  const name = h("h3", { class: "name", id: "details-name" });
  const line = h("p", { class: "name" });
  const cross = h(
    "button",
    { type: "button", class: "x", "aria-label": "Close details", title: "Close", onclick: () => close() },
    icon("x"),
  );
  // A line never looks full because of next to nothing.
  const stats = {
    cpu: stat("CPU", 4, percent),
    ram: stat("Memory", 512 * MB, bytes),
    gpu: stat("GPU", 10, percent),
    vram: stat("Video memory", 128 * MB, bytes),
  };
  const all = Object.values(stats);

  const copies = copying();
  const [placeText, gameText] = [h("span", { class: "name" }), h("span", { class: "name" })];
  const place = copies.button("Place ID", placeText);
  const game = copies.button("Game ID", gameText);
  const timeLabel = h("dt");
  const [time, size, pid, reserved] = Array.from({ length: 4 }, () => h("dd"));

  const hide = action("window");
  const rejoin = action("rejoin");
  const end = action("close");
  const element = h(
    "aside",
    { class: "side", role: "dialog", "aria-labelledby": "details-name", tabindex: "-1", inert: true },
    h("div", { class: "h" }, face, h("div", {}, name, line), cross),
    h(
      "div",
      { class: "in" },
      h("div", { class: "stats" }, ...all.map((stat) => stat.element)),
      h(
        "dl",
        { class: "num" },
        ...[timeLabel, time],
        ...[h("dt", {}, "Place ID"), h("dd", {}, place.element)],
        ...[h("dt", {}, "Game ID"), h("dd", {}, game.element)],
        ...[h("dt", {}, "Window"), size],
        ...[h("dt", {}, "Process ID"), pid],
        ...[h("dt", {}, "Reserved memory"), reserved],
      ),
    ),
    h("div", { class: "acts" }, hide, rejoin, end),
    copies.said,
  );

  let state: Pick<Snapshot, "running" | "accounts"> = { running: [], accounts: [] };
  /** The account it is open for, or was. */
  let userId: number | null = null;
  let isOpen = false;
  let drawnFace = "";
  /** undefined until Rust has answered. */
  let known: { usage: Usage | null; details: Details | null } | undefined;

  const measure = poll(EVERY_MS, ask);

  async function ask(): Promise<void> {
    const asked = userId!;
    draw();
    const [usages, now] = await Promise.all([load(), details(asked)]);
    if (!isOpen) return;
    // Meanwhile it is open for another one.
    if (userId !== asked) return ask();
    const usage = usages.accounts.find((one) => one.userId === asked) ?? null;
    known = { usage, details: now };
    stats.cpu.add(usage?.cpu ?? null);
    stats.ram.add(usage?.ram ?? null);
    stats.gpu.add(usage?.gpu ?? null);
    stats.vram.add(usage?.vram ?? null);
    draw();
  }

  /** Returns what gets the focus. */
  function open(now: number): HTMLElement {
    if (!isOpen || now !== userId) {
      known = undefined;
      for (const stat of all) stat.clear();
      // Or it would only ask when the next second is over.
      measure(false);
    }
    userId = now;
    isOpen = true;
    draw();
    element.removeAttribute("inert");
    element.toggleAttribute("data-open", true);
    measure(true);
    return element;
  }

  function close(): void {
    if (!isOpen) return;
    isOpen = false;
    measure(false);
    const hadFocus = element.contains(document.activeElement);
    element.removeAttribute("data-open");
    element.toggleAttribute("inert", true);
    if (hadFocus) home.focusOn(userId!);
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
    const account = state.accounts.find((account) => account.userId === userId) ?? unknown(running.userId);
    const newFace = JSON.stringify([account.avatarUrl, account.displayName]);
    if (newFace !== drawnFace) face.replaceChildren(avatar(account));
    drawnFace = newFace;
    setText(name, account.displayName);
    name.title = account.displayName;
    setText(line, lineOf(running));
    line.title = line.textContent;
    element.toggleAttribute("data-warn", running.phase === "kicked");

    const { phase, sinceMs, placeId, gameId, hidden } = running;
    const hasTime = phase === "inGame" || phase === "inApp";
    setText(timeLabel, phase === "inApp" ? "In no game for" : "In this server");
    setText(time, hasTime ? clock(Date.now() - sinceMs) : NONE);
    // In the app the place is only where it was before.
    showId(place, placeText, phase === "inApp" || placeId === null ? null : String(placeId));
    showId(game, gameText, phase === "inApp" || phase === "joining" ? null : gameId);
    setText(size, known === undefined ? "" : windowOf(known.details, hidden));
    setText(pid, known === undefined ? "" : String(known.details?.pid ?? NONE));
    setText(reserved, known === undefined ? "" : known.usage ? bytes(known.usage.reserved) : NONE);

    const can = home.actions(running.userId);
    setText(hide, hidden ? "Show" : "Hide");
    setText(rejoin, "Rejoin");
    setText(end, "Close Roblox");
    for (const [button, entry] of [[hide, can?.window], [rejoin, can?.rejoin], [end, can?.close]] as const) {
      button.setAttribute("aria-disabled", String(entry?.isOff ?? true));
    }
  }

  function action(which: keyof Actions): HTMLElement {
    const onclick = () => {
      const entry = home.actions(userId!)?.[which];
      if (!entry || entry.isOff) return;
      entry.act();
      draw();
    };
    return h("button", { type: "button", class: "btn", onclick });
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

  return { element, open, close, show };
}

function showId(button: { show: (text: string | null) => void }, text: HTMLElement, id: string | null): void {
  button.show(id);
  setText(text, id ?? NONE);
}

const windowOf = (details: Details | null, hidden: boolean) =>
  details?.window
    ? `${hidden ? "Hidden" : "Shown"}, ${details.window.width} × ${details.window.height}`
    : NONE;

/** Where the account is, or what is the matter. */
function lineOf(running: Running): string {
  const { phase, gameName, placeId } = running;
  const name = gameName ?? (placeId === null ? "Roblox" : `place ${placeId}`);
  if (phase === "inGame") return `In ${name}`;
  if (phase === "inApp") return "Open, in no game";
  if (phase === "starting" || phase === "joining") return `${statusOf(running)} ${name}`;
  return reasonOf(running) || statusOf(running);
}

/** A number with a line of the last ones. The line reaches up to `least` at the
 * least, or to the highest of them. */
function stat(label: string, least: number, format: (value: number) => string) {
  let values: (number | null)[] = [];
  const text = h("b", { class: "num" });
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
  svg.setAttribute("viewBox", `0 0 ${WIDE} ${HIGH}`);
  svg.setAttribute("preserveAspectRatio", "none");
  svg.setAttribute("aria-hidden", "true");
  svg.append(path);
  const element = h("div", {}, h("span", {}, label), text);
  element.append(svg);

  function add(value: number | null): void {
    values = [...values, value].slice(-MOST);
    setText(text, value === null ? NONE : format(value));
    text.toggleAttribute("data-none", value === null);
    path.setAttribute("d", drawing(values, least));
  }

  function clear(): void {
    values = [];
    setText(text, "");
    path.setAttribute("d", "");
  }

  return { element, add, clear };
}

/** The newest value is on the right. Where one is missing the line has a gap. */
export function drawing(values: (number | null)[], least: number): string {
  const top = Math.max(least, ...values.map((value) => value ?? 0));
  const round = (value: number) => Number(value.toFixed(2));
  let path = "";
  values.forEach((value, i) => {
    if (value === null) return;
    const x = WIDE - ((values.length - 1 - i) * WIDE) / (MOST - 1);
    // Room for the thickness of the line.
    const y = HIGH - 1 - (value / top) * (HIGH - 2);
    path += `${values[i - 1] == null ? "M" : "L"}${round(x)} ${round(y)}`;
  });
  return path;
}
