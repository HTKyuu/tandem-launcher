import { expect, test, vi } from "vitest";
import { avatar, h } from "./dom";
import type { Account } from "./state";

const account = (over: Partial<Account> = {}): Account => ({
  userId: 1,
  name: "novabuilds",
  displayName: "NovaBuilds",
  avatarUrl: null,
  needsLogin: false,
  ...over,
});

test("a name with <img onerror> stays text", () => {
  const name = '<img src=x onerror="alert(1)">';
  const element = h("p", {}, name);
  expect(element.textContent).toBe(name);
  expect(element.children).toHaveLength(0);
});

test("h sets attributes and listeners, and leaves out what is off", () => {
  const click = vi.fn();
  const props = { class: "a", hidden: true, title: null, disabled: false, onclick: click };
  const button = h("button", props, null, h("b", {}, "x"));
  button.click();
  expect(button.outerHTML).toBe('<button class="a" hidden=""><b>x</b></button>');
  expect(click).toHaveBeenCalledOnce();
});

test("an avatar without a picture shows the initial", () => {
  expect(avatar(account()).textContent).toBe("N");
  expect(avatar(account({ displayName: "élan" })).textContent).toBe("É");
  expect(avatar(account({ displayName: "😀x" })).textContent).toBe("😀");
});

test("only pictures from Roblox over https are loaded", () => {
  const url = (avatarUrl: string) => avatar(account({ avatarUrl })).querySelector("img")?.src;
  expect(url("https://tr.rbxcdn.com/a.png")).toBe("https://tr.rbxcdn.com/a.png");
  for (const other of [
    "http://tr.rbxcdn.com/a.png",
    "https://rbxcdn.com.example.com/a.png",
    "https://evilrbxcdn.com/a.png",
    "https://tr.rbxcdn.com:8443/a.png",
    "data:image/png;base64,AAAA",
    "javascript:alert(1)",
    "not an address",
  ]) {
    expect(url(other), other).toBeUndefined();
  }
});

test("a picture that doesn't load is replaced by the initial", () => {
  const element = avatar(account({ avatarUrl: "https://tr.rbxcdn.com/gone.png" }));
  expect(element.textContent).toBe("");
  element.querySelector("img")!.dispatchEvent(new Event("error"));
  expect(element.querySelector("img")).toBeNull();
  expect(element.textContent).toBe("N");
});
