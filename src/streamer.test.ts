import { expect, test, vi } from "vitest";
import { takeSettings } from "./current-settings";
import { examples } from "./state.example";
import { hideName, shownAccounts } from "./streamer";

vi.mock("./state", () => ({}));

test("only the first letter of a name is left", () => {
  expect(["Gamer555", "ödipus", "🎮Pro", "x", ""].map(hideName)).toEqual(["G...", "ö...", "🎮...", "x...", ""]);
});

test("streamer mode hides both names, and keeps the picture and the rest", () => {
  const [{ accounts, settings }] = examples;
  takeSettings({ ...settings, streamerMode: false });
  expect(shownAccounts(accounts)).toEqual(accounts);
  takeSettings({ ...settings, streamerMode: true });
  expect(shownAccounts(accounts)[0]).toEqual({ ...accounts[0], name: "n...", displayName: "N..." });
  takeSettings(settings);
});
