import { beforeEach, expect, test, vi } from "vitest";
import { examples } from "./state.example";

vi.mock("./state", () => ({
  closeWindow: vi.fn(),
  details: vi.fn(async () => null),
  friending: vi.fn(async () => ({ running: false, accounts: [] })),
  load: vi.fn(async () => ({ accounts: [], totalCpu: 0, totalRam: 0, roomFor: 8 })),
  logs: vi.fn(async () => null),
  minimize: vi.fn(),
  saveSettings: vi.fn(async (settings) => settings),
  toggleMaximize: vi.fn(),
  watchMaximized: vi.fn(),
  watchNotices: vi.fn(),
  watchSeen: vi.fn(),
  watchState: vi.fn(),
  windowReady: vi.fn(),
}));

let state: typeof import("./state");
const texts = () => [...document.querySelectorAll(".notice p")].map((text) => text.textContent);

beforeEach(async () => {
  vi.resetModules();
  document.body.replaceChildren();
  // With it main.ts takes this for the real app. jsdom has no fonts.
  Object.assign(window, { __TAURI_INTERNALS__: {} });
  Object.assign(document, { fonts: { ready: Promise.resolve() } });
  window.matchMedia = vi.fn(() => ({ matches: false, addEventListener: vi.fn() }) as never);
  vi.spyOn(console, "error").mockImplementation(() => {});
  state = await import("./state");
  vi.mocked(state.watchMaximized).mockReset().mockResolvedValue();
  vi.mocked(state.watchSeen).mockReset().mockResolvedValue();
  vi.mocked(state.watchNotices).mockReset().mockResolvedValue();
  vi.mocked(state.watchState).mockReset().mockResolvedValue();
  vi.mocked(state.windowReady).mockReset().mockResolvedValue();
});

test("a normal start shows the window and no notice", async () => {
  await import("./main");
  await vi.waitFor(() => expect(state.windowReady).toHaveBeenCalledOnce());
  expect(texts()).toEqual([]);
});

test("the page listens for maximizing before it says that it is ready", async () => {
  await import("./main");
  await vi.waitFor(() => expect(state.windowReady).toHaveBeenCalledOnce());
  // Rust tells it right then.
  const [heard, ready] = [state.watchMaximized, state.windowReady].map(
    (command) => vi.mocked(command).mock.invocationCallOrder[0],
  );
  expect(heard).toBeLessThan(ready);
});

// Vitest fails by itself if a rejection isn't handled.
test.each(["watchMaximized", "watchSeen", "watchNotices", "watchState"] as const)(
  "if %s fails at the start, a notice says so and the window still comes",
  async (name) => {
    vi.mocked(state[name]).mockRejectedValue("no answer");
    await import("./main");
    await vi.waitFor(() => expect(state.windowReady).toHaveBeenCalledOnce());
    expect(texts()).toEqual(["Something went wrong. Restart Tandem Launcher."]);
  },
);

test("Select in Games puts the game into the play bar", async () => {
  const [snapshot] = examples;
  const settings = { ...snapshot.settings, lastPlace: null };
  vi.mocked(state.watchState).mockImplementation(async (show) => show({ ...snapshot, settings }));
  await import("./main");
  await vi.waitFor(() => expect(document.querySelectorAll("#page-games li")).toHaveLength(2));
  const select = [...document.querySelectorAll<HTMLElement>("#page-games li .btn")];
  const field = document.querySelector<HTMLInputElement>(".go input")!;
  expect(field.value).toBe("");
  select[1].click();
  expect(field.value).toBe("1819");
  // And the bar tells Games.
  expect(select.map((button) => button.textContent)).toEqual(["Select", "Selected"]);
});

test("the title bar knows when the window is maximized", async () => {
  vi.mocked(state.watchMaximized).mockImplementation(async (show) => show(true));
  await import("./main");
  await vi.waitFor(() => expect(document.querySelector(".top [aria-label=Restore]")).not.toBeNull());
});

test("the saved transparency is shown", async () => {
  const [snapshot] = examples;
  vi.mocked(state.watchState).mockImplementation(async (show) => show(snapshot));
  await import("./main");
  const { style } = document.documentElement;
  await vi.waitFor(() => expect(style.getPropertyValue("--clear")).toBe("0.4"));
});

test("the window not answering is no unhandled rejection", async () => {
  vi.mocked(state.windowReady).mockRejectedValue("no answer");
  await import("./main");
  await vi.waitFor(() => expect(console.error).toHaveBeenCalled());
});

test("a right click never opens the menu of a browser", async () => {
  await import("./main");
  for (const place of [document.body, document.querySelector("input")!]) {
    const event = new MouseEvent("contextmenu", { button: 2, bubbles: true, cancelable: true });
    place.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(true);
  }
});

test("details opened in Performance close with the tab and give the focus back there", async () => {
  const [snapshot] = examples;
  vi.mocked(state.watchState).mockImplementation(async (show) => show(snapshot));
  await import("./main");
  const click = (selector: string) => document.querySelector<HTMLElement>(selector)!.click();
  await vi.waitFor(() => expect(document.querySelector("#page-performance tbody button")).not.toBeNull());
  const isOpen = () => document.querySelector(".side")!.hasAttribute("data-open");
  click("#tab-performance");
  click("#page-performance tbody button");
  expect(isOpen()).toBe(true);
  click(".side .x");
  expect(document.activeElement!.closest("#page-performance tbody")).not.toBeNull();
  click("#page-performance tbody button");
  click("#tab-home");
  expect(isOpen()).toBe(false);
});

const many = (count: number) =>
  Array.from({ length: count }, (_, i) => ({ ...examples[0].accounts[0], userId: i + 1, name: `gamer${i}`, displayName: `Gamer${i}` }));

test("in streamer mode no name is anywhere on the page", async () => {
  const [snapshot] = examples;
  const settings = { ...snapshot.settings, streamerMode: true };
  vi.mocked(state.watchState).mockImplementation(async (show) => show({ ...snapshot, accounts: many(12), settings }));
  await import("./main");
  await vi.waitFor(() => expect(document.querySelectorAll(".over li")).toHaveLength(12));
  expect(document.body.outerHTML).not.toMatch(/gamer\d/i);
  expect(document.querySelector(".pop li .name")!.textContent).toBe("G...");
});

test("switching streamer mode changes the names at once", async () => {
  const [snapshot] = examples;
  vi.mocked(state.watchState).mockImplementation(async (show) => show({ ...snapshot, accounts: many(2) }));
  await import("./main");
  const name = () => document.querySelector(".pop li .name")?.textContent;
  await vi.waitFor(() => expect(name()).toBe("Gamer0"));
  const row = [...document.querySelectorAll("#page-settings .li")].find((row) => row.textContent!.includes("Streamer mode"))!;
  const [on, off] = row.querySelectorAll("button");
  const { notices, showNotice } = await import("./notices");
  showNotice("Gamer0 is already running.");
  // Before Rust has answered.
  on.click();
  expect(notices.textContent).toBe("");
  expect(name()).toBe("G...");
  off.click();
  expect(name()).toBe("Gamer0");
});

test("the list of all accounts closes the details, and gives the focus back", async () => {
  const [snapshot] = examples;
  vi.mocked(state.watchState).mockImplementation(async (show) => show({ ...snapshot, accounts: many(12) }));
  await import("./main");
  const click = (selector: string) => document.querySelector<HTMLElement>(selector)!.click();
  const isOpen = (selector: string) => document.querySelector(selector)!.hasAttribute("data-open");
  await vi.waitFor(() => expect(document.querySelector("#page-performance tbody button")).not.toBeNull());
  click("#page-performance tbody button");
  click(".rest");
  expect([isOpen(".side"), isOpen(".over")]).toEqual([false, true]);
  click(".rest");
  expect(isOpen(".over")).toBe(false);
  expect(document.activeElement).toBe(document.querySelector(".rest"));
  click(".me");
  click(".every");
  expect([isOpen(".pop"), isOpen(".over")]).toEqual([false, true]);
});
