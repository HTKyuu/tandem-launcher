import { beforeEach, expect, test, vi } from "vitest";
import type { Settings } from "./state";

// With the real state.ts, because the two only work together. Only the calls to
// Rust are replaced.
const rust = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: rust.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: rust.listen }));

const start: Settings = {
  theme: "system",
  style: "tone",
  sameServer: true,
  playersOpen: true,
  selected: [1, 2],
  lastPlace: null,
  windows: "hideAll",
  transparency: 0,
  potatoGraphics: false,
  rejoin: false,
  fpsCap: 15,
  ramLimit: 150,
  streamerMode: false,
  developerMode: false,
};

let page: typeof import("./current-settings");
let shown: Settings[];
/** What Rust was asked to save, and how it answers. */
let saves: { settings: Settings; answer: (saved: Settings, revision: number) => Promise<void> }[];
/** Sends a state like Rust does after every change. */
let send: (settings: Settings, revision: number) => void;

const now = () => shown[shown.length - 1];
const settled = () => new Promise<void>((done) => setTimeout(done));

beforeEach(async () => {
  vi.resetModules();
  page = await import("./current-settings");
  const { watchState } = await import("./state");
  shown = [];
  saves = [];
  rust.listen.mockImplementation(async (_name, handler) => {
    send = (settings, revision) => handler({ payload: { settings, revision } });
  });
  rust.invoke.mockImplementation((command, args) => {
    if (command === "get_state") return Promise.resolve({ settings: start, revision: 5 });
    expect(command).toBe("save_settings");
    return new Promise((done) => {
      const answer = (settings: Settings, revision: number) => {
        done({ settings, revision });
        return settled();
      };
      saves.push({ settings: args.settings, answer });
    });
  });
  page.watchSettings((settings) => shown.push(settings));
  await watchState((state) => page.takeSettings(state.settings));
});

test("a change shows at once and is saved with all the rest", async () => {
  page.changeSettings({ theme: "dark" });
  const dark: Settings = { ...start, theme: "dark" };
  expect(shown).toEqual([start, dark]);
  await settled();
  expect(saves.map((save) => save.settings)).toEqual([dark]);
  await saves[0].answer(dark, 6);
  expect(now()).toEqual(dark);
});

test("the next save waits for the last one and starts from its answer", async () => {
  page.changeSettings({ theme: "dark" });
  page.changeSettings({ style: "plain" });
  await settled();
  expect(saves).toHaveLength(1);
  // Meanwhile an account was removed.
  await saves[0].answer({ ...start, theme: "dark", selected: [1] }, 7);
  expect(saves).toHaveLength(2);
  const both: Settings = { ...start, theme: "dark", style: "plain", selected: [1] };
  expect(saves[1].settings).toEqual(both);
  expect(now()).toEqual(both);
});

test("a write that failed goes back to what is saved", async () => {
  const done = page.changeSettings({ theme: "dark" });
  await settled();
  // The state with the old settings comes while the save is still open.
  send(start, 5);
  expect(now().theme).toBe("dark");
  await saves[0].answer(start, 5);
  await done;
  expect(now()).toEqual(start);

  page.changeSettings({ style: "plain" });
  await settled();
  expect(saves[1].settings).toEqual({ ...start, style: "plain" });
});

test("a failed write doesn't undo what was changed after it", async () => {
  page.changeSettings({ theme: "dark" });
  page.changeSettings({ playersOpen: false });
  await settled();
  await saves[0].answer(start, 5);
  expect(now()).toEqual({ ...start, playersOpen: false });
  expect(saves[1].settings).toEqual({ ...start, playersOpen: false });
});

test("a state read before the save but arriving after it is ignored", async () => {
  page.changeSettings({ theme: "dark" });
  await settled();
  const dark: Settings = { ...start, theme: "dark" };
  await saves[0].answer(dark, 6);
  send(start, 5);
  expect(now()).toEqual(dark);

  page.changeSettings({ style: "plain" });
  await settled();
  expect(saves[1].settings).toEqual({ ...dark, style: "plain" });
});

test("an answer that is older than a state is ignored", async () => {
  page.changeSettings({ theme: "dark" });
  await settled();
  const dark: Settings = { ...start, theme: "dark" };
  send({ ...dark, selected: [1] }, 7);
  await saves[0].answer(dark, 6);
  expect(now()).toEqual({ ...dark, selected: [1] });
});

test("an account removed during a save doesn't stay selected", async () => {
  page.changeSettings({ playersOpen: false });
  await settled();
  // Not part of the change, so it counts at once.
  send({ ...start, selected: [1] }, 6);
  expect(now().selected).toEqual([1]);
  await saves[0].answer({ ...start, playersOpen: false, selected: [1] }, 7);

  // Also if just that account was selected: Rust leaves it out.
  page.changeSettings({ selected: [1, 2] });
  await settled();
  await saves[1].answer({ ...start, playersOpen: false, selected: [1] }, 8);
  expect(now()).toEqual({ ...start, playersOpen: false, selected: [1] });
});

test("the last place always comes from Rust", async () => {
  page.changeSettings({ theme: "dark" });
  await settled();
  send({ ...start, lastPlace: 1818 }, 6);
  expect(now()).toEqual({ ...start, theme: "dark", lastPlace: 1818 });
});

test("a state without news for the settings calls nobody", async () => {
  send({ ...start, selected: [1, 2] }, 6);
  expect(shown).toEqual([start]);
  send({ ...start, selected: [2, 1] }, 7);
  expect(shown).toHaveLength(2);
});

test("a call that breaks doesn't block the next one", async () => {
  const error = vi.spyOn(console, "error").mockImplementation(() => {});
  rust.invoke.mockRejectedValueOnce("no answer");
  await page.changeSettings({ theme: "dark" });
  expect(error).toHaveBeenCalledOnce();
  expect(now()).toEqual(start);
  page.changeSettings({ theme: "light" });
  await settled();
  expect(saves).toHaveLength(1);
});

test("a change on trial shows, but isn't saved", async () => {
  page.trySettings({ transparency: 20 });
  page.trySettings({ transparency: 30 });
  expect(shown.map(({ transparency }) => transparency)).toEqual([0, 20, 30]);
  await settled();
  expect(saves).toEqual([]);
});

test("nothing from Rust undoes a change on trial", async () => {
  page.trySettings({ transparency: 1 });
  page.changeSettings({ transparency: 1 });
  page.trySettings({ transparency: 30 });
  await settled();
  send({ ...start, transparency: 1, selected: [1] }, 6);
  await saves[0].answer({ ...start, transparency: 1, selected: [1] }, 6);
  expect(now()).toEqual({ ...start, transparency: 30, selected: [1] });
  expect(shown.map(({ transparency }) => transparency)).toEqual([0, 1, 30, 30]);
});

test("saving ends the trial of that setting and no other", async () => {
  page.trySettings({ transparency: 30 });
  page.changeSettings({ theme: "dark" });
  expect(now()).toEqual({ ...start, theme: "dark", transparency: 30 });
  await settled();
  // It isn't saved along with another one.
  expect(saves[0].settings).toEqual({ ...start, theme: "dark" });
  await saves[0].answer({ ...start, theme: "dark" }, 6);
  page.changeSettings({ transparency: 40 });
  await settled();
  await saves[1].answer({ ...start, theme: "dark", transparency: 50 }, 7);
  expect(now().transparency).toBe(50);
});
