import { segments } from "./choice";
import { copying } from "./copy";
import { watchSettings } from "./current-settings";
import { h } from "./dom";
import { poll } from "./poll";
import { sidePanel } from "./side";
import { logs, type LogLine, type LogProgress } from "./state";

const EVERY_MS = 1000;
/** As many as Rust sends at once, see log_view.rs. */
const MOST_LINES = 1000;
/** So far from the end the list still counts as being there. */
const NEAR_END = 12;

type View = "game" | "everything";

/** What one account's Roblox writes down, on the right above the page. Only for
 * developer mode. Reads only while it is open. */
export function logsPanel(focusOn: (userId: number) => void) {
  const list = h("div", { class: "log", role: "log", "aria-live": "off", "aria-label": "Logs", tabindex: "0" });
  const empty = h("p", { class: "none", hidden: true }, "Nothing yet");
  const copies = copying();
  const copy = copies.button("Logs", "Copy");
  const choice = segments<View>(
    { "aria-label": "What to show" },
    { game: "Game", everything: "Everything" },
    (now) => {
      if (now === view) return;
      view = now;
      choice.show(view);
      restart();
    },
  );
  let view: View = "game";
  choice.show(view);

  let lines: LogLine[] = [];
  let progress: LogProgress | null = null;
  /** Another one whenever it starts from the beginning. */
  let reading = {};
  const read = poll(EVERY_MS, ask);

  const { element, open, close, show, isOpen, userId } = sidePanel(
    "logs",
    { opening: clear, changed: read, draw: () => {}, focusOn },
    h("div", { class: "bar" }, choice.element, copy.element),
    h("div", { class: "in" }, list, empty),
    copies.said,
  );
  element.classList.add("wide");

  let hidesNames: boolean | null = null;
  watchSettings(({ developerMode }) => {
    if (!developerMode) close();
  });

  /** Call it with every state. Its settings are what Rust goes by. */
  function showAll(state: Parameters<typeof show>[0], streamerMode: boolean): void {
    show(state);
    // The names are in the lines.
    if (hidesNames !== null && hidesNames !== streamerMode) restart();
    hidesNames = streamerMode;
  }

  function clear(): void {
    reading = {};
    progress = null;
    lines = [];
    list.replaceChildren();
    empty.hidden = true;
    copy.show(null);
    // Or it would only ask when the next second is over.
    read(false);
  }

  function restart(): void {
    clear();
    read(isOpen());
  }

  async function ask(): Promise<void> {
    const asked = reading;
    const part = await logs(userId(), progress, view === "everything");
    if (!isOpen()) return;
    // Meanwhile it is open for something else.
    if (reading !== asked) return ask();
    if (part) {
      progress = part.progress;
      if (part.fresh) {
        lines = [];
        list.replaceChildren();
      }
      add(part.lines);
    }
    empty.hidden = lines.length > 0;
  }

  function add(now: LogLine[]): void {
    if (now.length === 0) return;
    // Whoever scrolled up is reading there.
    const isAtEnd = list.scrollHeight - list.scrollTop - list.clientHeight < NEAR_END;
    lines = [...lines, ...now].slice(-MOST_LINES);
    list.append(...now.map(row));
    while (list.childElementCount > lines.length) list.firstElementChild!.remove();
    copy.show(lines.map(textOf).join("\n"));
    if (isAtEnd) list.scrollTop = list.scrollHeight;
  }

  return { element, open, close, show: showAll };
}

function row(line: LogLine): HTMLElement {
  return h("p", { "data-kind": line.kind }, h("time", {}, timeOf(line)), h("span", {}, line.text));
}

const textOf = (line: LogLine) => `${timeOf(line).padEnd(8)} ${line.text}`;

/** On the clock here, as in Roblox's own console. */
function timeOf({ time }: LogLine): string {
  const at = new Date(time ?? "");
  if (Number.isNaN(at.getTime())) return "";
  return [at.getHours(), at.getMinutes(), at.getSeconds()].map((part) => String(part).padStart(2, "0")).join(":");
}
