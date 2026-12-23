import { beforeEach, expect, test, vi } from "vitest";
import { saveSettings, type Settings } from "./state";

vi.mock("./state", () => ({ saveSettings: vi.fn() }));

const start: Settings = {
  theme: "system",
  style: "tone",
  sameServer: true,
  useFishstrap: true,
  playersOpen: true,
  selected: [],
  lastPlace: null,
};

let settings: typeof import("./current-settings");
let answers: (() => void)[];
const sent = () => vi.mocked(saveSettings).mock.calls.map(([settings]) => settings);

beforeEach(async () => {
  vi.resetModules();
  settings = await import("./current-settings");
  answers = [];
  vi.mocked(saveSettings).mockReset();
  vi.mocked(saveSettings).mockImplementation(() => new Promise((done) => answers.push(done)));
});

test("a change shows at once and is saved with all the rest", () => {
  const show = vi.fn();
  settings.watchSettings(show);
  settings.takeSettings(start);
  settings.changeSettings({ theme: "dark" });
  settings.changeSettings({ style: "plain" });
  const dark = { ...start, theme: "dark" };
  expect(show.mock.calls).toEqual([[start], [dark], [{ ...dark, style: "plain" }]]);
  expect(sent()).toEqual([dark, { ...dark, style: "plain" }]);
});

test("a state from before the last save doesn't undo a change", async () => {
  const show = vi.fn();
  settings.takeSettings(start);
  settings.watchSettings(show);
  const first = settings.changeSettings({ theme: "dark" });
  const second = settings.changeSettings({ style: "plain" });
  answers[0]();
  await first;
  settings.takeSettings({ ...start, theme: "dark", lastPlace: 1818 });
  expect(show).toHaveBeenLastCalledWith({ ...start, theme: "dark", style: "plain", lastPlace: 1818 });

  // Afterwards Rust can change them again, for example when an account is gone.
  answers[1]();
  await second;
  settings.takeSettings(start);
  expect(show).toHaveBeenLastCalledWith(start);
});

test("after a failed save the state counts again", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.mocked(saveSettings).mockRejectedValueOnce("no answer");
  const show = vi.fn();
  settings.watchSettings(show);
  settings.takeSettings(start);
  await settings.changeSettings({ theme: "dark" });
  settings.takeSettings(start);
  expect(show).toHaveBeenLastCalledWith(start);
});
