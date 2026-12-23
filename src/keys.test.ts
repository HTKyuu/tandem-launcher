import { expect, test } from "vitest";
import { watchKeys } from "./keys";

test("the page knows whether a key or the mouse was used last", () => {
  watchKeys();
  const { documentElement: root, body } = document;
  const isMarked = () => root.hasAttribute("data-keys");
  // Also if something keeps the event for itself.
  body.addEventListener("keydown", (event) => event.stopPropagation());
  body.addEventListener("pointerdown", (event) => event.stopPropagation());
  expect(isMarked()).toBe(false);
  body.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  expect(isMarked()).toBe(true);
  body.dispatchEvent(new Event("pointerdown", { bubbles: true }));
  expect(isMarked()).toBe(false);
});
