import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { friendLine, friendsPage } from "./friends";
import { addAccount, friending, makeFriends, stopFriends, type Account, type FriendProgress } from "./state";

vi.mock("./state", () => ({
  addAccount: vi.fn(),
  friending: vi.fn(),
  makeFriends: vi.fn(),
  stopFriends: vi.fn(),
}));

const account = (userId: number, needsLogin = false): Account => ({
  userId,
  name: `tester${userId}`,
  displayName: `Tester${userId}`,
  avatarUrl: null,
  needsLogin,
});
const progress = (userId: number, over: Partial<FriendProgress> = {}): FriendProgress => ({
  userId,
  friends: 0,
  others: 1,
  waitMs: null,
  problem: null,
  ...over,
});

beforeEach(() => {
  vi.useFakeTimers();
  vi.mocked(addAccount).mockReset().mockResolvedValue();
  vi.mocked(friending).mockReset().mockResolvedValue({ running: false, accounts: [] });
  vi.mocked(makeFriends).mockReset().mockResolvedValue(true);
  vi.mocked(stopFriends).mockReset().mockResolvedValue();
});

let close = () => {};
afterEach(() => {
  close();
  vi.runAllTimers();
  vi.useRealTimers();
});

const settled = () => vi.advanceTimersByTimeAsync(0);

function mounted(accounts = [account(1), account(2), account(3)]) {
  const page = friendsPage();
  close = () => page.setVisible(false);
  document.body.replaceChildren(page.element);
  page.show({ accounts });
  const $ = (selector: string) => page.element.querySelector<HTMLElement>(selector)!;
  const picks = () => [...page.element.querySelectorAll<HTMLElement>("li:not([data-out]) .pick")];
  return {
    ...page,
    picks,
    selected: () => picks().filter((pick) => pick.getAttribute("aria-pressed") === "true").map((_, i) => i),
    lines: () => picks().map((pick) => pick.querySelector("p")!.textContent),
    all: $(".all"),
    go: $(".btn"),
    isOff: () => $(".btn").getAttribute("aria-disabled") === "true",
  };
}

test("two accounts have to be selected", async () => {
  const { picks, go, isOff, all } = mounted();
  expect(isOff()).toBe(true);
  picks()[0].click();
  go.click();
  await settled();
  expect(makeFriends).not.toHaveBeenCalled();
  picks()[2].click();
  expect(isOff()).toBe(false);
  go.click();
  await settled();
  expect(makeFriends).toHaveBeenCalledExactlyOnceWith([1, 3]);
  all.click();
  expect(all.textContent).toBe("Select none");
  all.click();
  expect(isOff()).toBe(true);
});

test("one that has to log in opens the login window instead, and one that is gone isn't selected", async () => {
  const { picks, all, go, show } = mounted([account(1), account(2, true), account(3), account(4)]);
  expect(picks()[1].hasAttribute("aria-pressed")).toBe(false);
  expect(picks()[1].textContent).toContain("Log in again");
  picks()[1].click();
  expect(addAccount).toHaveBeenCalledOnce();
  all.click();
  show({ accounts: [account(1), account(2, true), account(4)] });
  go.click();
  await settled();
  expect(makeFriends).toHaveBeenCalledExactlyOnceWith([1, 4]);
});

test("while it runs, the page asks every second and can stop it", async () => {
  const { setVisible, lines, go, isOff } = mounted();
  await vi.advanceTimersByTimeAsync(3000);
  expect(friending).not.toHaveBeenCalled();

  const accounts = [progress(1, { friends: 1, others: 2 }), progress(2, { others: 2, waitMs: 14_200 })];
  vi.mocked(friending).mockResolvedValue({ running: true, accounts });
  setVisible(true);
  await settled();
  expect(lines()).toEqual(["1 of 2", "Retrying in 15s", ""]);
  expect(go.textContent).toBe("Stop");
  expect(isOff()).toBe(false);

  vi.mocked(friending).mockResolvedValue({ running: false, accounts });
  go.click();
  await settled();
  expect(stopFriends).toHaveBeenCalledOnce();
  expect(go.textContent).toBe("Make friends");
  setVisible(false);
  vi.mocked(friending).mockClear();
  await vi.advanceTimersByTimeAsync(3000);
  expect(friending).not.toHaveBeenCalled();
});

test("the second click of a double-click doesn't stop it, nor does a held Enter", async () => {
  const { all, go } = mounted();
  all.click();
  vi.mocked(friending).mockResolvedValue({ running: true, accounts: [] });
  go.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1 }));
  await settled();
  go.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 2 }));
  await settled();
  const held = new KeyboardEvent("keydown", { key: "Enter", repeat: true, bubbles: true, cancelable: true });
  go.dispatchEvent(held);
  expect(held.defaultPrevented).toBe(true);
  expect(stopFriends).not.toHaveBeenCalled();
});

test("what a line says", () => {
  expect(friendLine(undefined, false)).toBe("");
  expect(friendLine(progress(1, { friends: 3, others: 3 }), true)).toBe("Friends with all 3");
  expect(friendLine(progress(1, { friends: 2, others: 3 }), false)).toBe("Friends with 2 of 3");
  expect(friendLine(progress(1, { waitMs: 0 }), true)).toBe("Retrying in 1s");
  expect(friendLine(progress(1, { problem: "humanCheck" }), true)).toBe("Needs a human check");
});
