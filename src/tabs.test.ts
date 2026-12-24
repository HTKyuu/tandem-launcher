import { expect, test } from "vitest";
import { tabs } from "./tabs";

function mounted() {
  const all = tabs();
  document.body.replaceChildren(all.nav, ...Object.values(all.panels));
  const buttons = [...all.nav.querySelectorAll<HTMLButtonElement>("[role=tab]")];
  const selected = () => {
    const on = buttons.filter((button) => button.getAttribute("aria-selected") === "true");
    expect(on).toHaveLength(1);
    expect(buttons.filter((button) => button.tabIndex === 0)).toEqual(on);
    const shown = Object.values(all.panels).filter((panel) => !panel.hidden);
    expect(shown.map((panel) => panel.id)).toEqual([on[0].getAttribute("aria-controls")]);
    return on[0].textContent;
  };
  const press = (key: string) =>
    document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true }));
  return { ...all, buttons, selected, press };
}

test("starts at home and a click changes the tab", () => {
  const { buttons, selected } = mounted();
  expect(buttons.map((button) => button.textContent)).toEqual(["Home", "Games", "Friends", "Performance", "Settings"]);
  expect(selected()).toBe("Home");
  buttons[4].click();
  expect(selected()).toBe("Settings");
});

test("whoever asks is told which tab is open", () => {
  const told: string[] = [];
  const { open } = tabs((tab) => told.push(tab));
  open("games");
  expect(told).toEqual(["home", "games"]);
});

test("arrow keys go around, Home and End to the ends", () => {
  const { buttons, selected, press } = mounted();
  buttons[0].focus();
  for (const [key, expected] of [
    ["ArrowDown", "Games"],
    ["ArrowDown", "Friends"],
    ["ArrowDown", "Performance"],
    ["ArrowDown", "Settings"],
    ["ArrowDown", "Home"],
    ["ArrowUp", "Settings"],
    ["Home", "Home"],
    ["End", "Settings"],
    ["a", "Settings"],
  ]) {
    press(key);
    expect(selected(), key).toBe(expected);
    expect(document.activeElement!.textContent, key).toBe(expected);
  }
});

test("another part can open a tab without taking the focus", () => {
  const { open, selected } = mounted();
  open("games");
  expect(selected()).toBe("Games");
  expect(document.activeElement).toBe(document.body);
});

test("the light is at the open tab", () => {
  const { nav, open } = tabs();
  expect(nav.dataset.at).toBe("0");
  open("settings");
  expect(nav.dataset.at).toBe("4");
});
