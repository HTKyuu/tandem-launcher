import { copying } from "./copy";
import { h } from "./dom";
import { bytes } from "./format";
import { clock, setText, type Actions } from "./home";
import { poll } from "./poll";
import { sidePanel } from "./side";
import { NONE, usageStats } from "./stat";
import { details, load, type Details, type Running, type Usage } from "./state";

const EVERY_MS = 1000;

/** What one account uses, on the right above the page. Measures only while it is
 * open. `home` does what its buttons say and gets the focus back. */
export function detailsPanel(home: {
  actions: (userId: number) => Actions | null;
  focusOn: (userId: number) => void;
}) {
  const stats = usageStats();

  const copies = copying();
  const [placeText, gameText] = [h("span", { class: "name" }), h("span", { class: "name" })];
  const place = copies.button("Place ID", placeText);
  const game = copies.button("Game ID", gameText);
  const timeLabel = h("dt");
  const [time, size, pid, reserved] = Array.from({ length: 4 }, () => h("dd"));

  const hide = action("window");
  const rejoin = action("rejoin");
  const end = action("close");

  /** undefined until Rust has answered. */
  let known: { usage: Usage | null; details: Details | null } | undefined;
  const measure = poll(EVERY_MS, ask);

  const { element, open, close, show, draw, isOpen, userId } = sidePanel(
    "details",
    {
      opening: () => {
        known = undefined;
        stats.clear();
        // Or it would only ask when the next second is over.
        measure(false);
      },
      changed: measure,
      draw: drawAll,
      focusOn: home.focusOn,
    },
    h(
      "div",
      { class: "in" },
      h("div", { class: "stats" }, ...stats.all.map(({ element }) => element)),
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

  async function ask(): Promise<void> {
    const asked = userId();
    draw();
    const [usages, now] = await Promise.all([load(), details(asked)]);
    if (!isOpen()) return;
    // Meanwhile it is open for another one.
    if (userId() !== asked) return ask();
    const usage = usages.accounts.find((one) => one.userId === asked) ?? null;
    known = { usage, details: now };
    stats.add(usage);
    draw();
  }

  function drawAll(running: Running): void {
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
      const entry = home.actions(userId())?.[which];
      if (!entry || entry.isOff) return;
      entry.act();
      draw();
    };
    return h("button", { type: "button", class: "btn", onclick });
  }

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
