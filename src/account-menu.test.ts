import { beforeEach, expect, test, vi } from "vitest";
import { accountMenu, menuView } from "./account-menu";
import { addAccount, removeAccount, type Account } from "./state";

vi.mock("./state", () => ({ addAccount: vi.fn(), removeAccount: vi.fn() }));

const accounts = (count: number, over: Partial<Account> = {}): Account[] =>
  Array.from({ length: count }, (_, i) => ({
    userId: i + 1,
    name: `tester${i + 1}`,
    displayName: `Tester${i + 1}`,
    avatarUrl: null,
    needsLogin: false,
    ...over,
  }));

function mounted(list: Account[]) {
  const menu = accountMenu();
  menu.show(list);
  const outside = document.createElement("button");
  document.body.replaceChildren(menu.element, outside);
  const button = menu.element.querySelector<HTMLButtonElement>(".me")!;
  const panel = menu.element.querySelector<HTMLElement>("[role=dialog]")!;
  const add = menu.element.querySelector<HTMLButtonElement>(".add")!;
  const names = () => [...panel.querySelectorAll("li .name")].map((name) => name.textContent);
  const isOpen = () => {
    const open = panel.hasAttribute("data-open");
    expect(button.getAttribute("aria-expanded")).toBe(String(open));
    return open;
  };
  return { ...menu, button, panel, add, names, isOpen, outside };
}

const press = (key: string) =>
  document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true }));

beforeEach(() => {
  vi.mocked(addAccount).mockReset();
  vi.mocked(removeAccount).mockReset().mockResolvedValue();
});

test("9 accounts are listed", () => {
  const list = accounts(9);
  expect(menuView(list)).toEqual({ kind: "list", accounts: list });
  expect(mounted(list).names()).toHaveLength(9);
});

test('10 accounts become "Accounts 10/50"', () => {
  expect(menuView(accounts(10))).toEqual({ kind: "counter", text: "Accounts 10/50" });
  const { panel, names, add } = mounted(accounts(10));
  expect(names()).toEqual([]);
  expect(panel.textContent).toContain("Accounts 10/50");
  expect(panel.contains(add)).toBe(true);
});

test("the button shows up to three accounts, and is there without any", () => {
  expect(mounted(accounts(5)).button.querySelectorAll(".av")).toHaveLength(3);
  expect(mounted(accounts(1)).button.querySelectorAll(".av")).toHaveLength(1);
  expect(mounted([]).button.querySelectorAll("svg")).toHaveLength(1);
});

test("a name from Roblox stays text", () => {
  const { names, panel } = mounted(accounts(1, { displayName: "<img src=x onerror=alert(1)>" }));
  expect(names()).toEqual(["<img src=x onerror=alert(1)>"]);
  expect(panel.querySelector("img")).toBeNull();
});

test("an account that has to log in again is marked", () => {
  const [first, second] = accounts(2);
  const { panel } = mounted([first, { ...second, needsLogin: true }]);
  const rows = [...panel.querySelectorAll("li")].map((row) => row.querySelector("small")?.textContent);
  expect(rows).toEqual([undefined, "Logged out"]);
});

test("the focus goes into the menu, and Escape brings it back", () => {
  const { button, panel, isOpen } = mounted(accounts(2));
  button.click();
  expect(isOpen()).toBe(true);
  expect(panel.contains(document.activeElement)).toBe(true);
  press("Escape");
  expect(isOpen()).toBe(false);
  expect(document.activeElement).toBe(button);
});

test("the avatar closes the menu too", () => {
  const { button, isOpen } = mounted(accounts(2));
  button.click();
  button.click();
  expect(isOpen()).toBe(false);
  expect(document.activeElement).toBe(button);
});

test("a click outside closes the menu, one inside doesn't", () => {
  const { button, panel, isOpen } = mounted(accounts(2));
  button.click();
  panel.querySelector("li")!.click();
  expect(isOpen()).toBe(true);
  document.body.click();
  expect(isOpen()).toBe(false);
  expect(document.activeElement).toBe(button);
});

test("pressing the title bar closes the menu, though no click follows", () => {
  const { button, outside, isOpen } = mounted(accounts(2));
  button.click();
  // Like the slider and the dropdown, it may keep the press for itself.
  outside.addEventListener("pointerdown", (event) => event.stopPropagation());
  outside.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
  expect(isOpen()).toBe(false);
});

test("moving the focus on closes the menu and leaves the focus there", () => {
  const { button, outside, isOpen } = mounted(accounts(2));
  button.click();
  outside.focus();
  expect(isOpen()).toBe(false);
  expect(document.activeElement).toBe(outside);
});

test("nothing moves when the menu is opened with the keyboard", () => {
  const { button, panel } = mounted(accounts(1));
  // A click from Enter or Space has no click count.
  button.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 0 }));
  expect(panel.hasAttribute("data-instant")).toBe(true);
  press("Escape");
  expect(panel.hasAttribute("data-instant")).toBe(true);
  button.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1 }));
  expect(panel.hasAttribute("data-instant")).toBe(false);
});

test("Tab closes at once also when the mouse opened the menu", () => {
  const { button, panel, outside, isOpen } = mounted(accounts(1));
  const open = () => button.dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1 }));
  open();
  press("Tab");
  outside.focus();
  expect(isOpen()).toBe(false);
  expect(panel.hasAttribute("data-instant")).toBe(true);

  open();
  press("Tab");
  outside.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true }));
  outside.focus();
  expect(isOpen()).toBe(false);
  expect(panel.hasAttribute("data-instant")).toBe(false);
});

test("only one login window, and the button shows that it is open", async () => {
  let closed = () => {};
  vi.mocked(addAccount).mockReturnValue(new Promise((done) => (closed = done)));
  const { add } = mounted(accounts(1));
  add.click();
  add.click();
  expect(addAccount).toHaveBeenCalledOnce();
  expect(add.textContent).toBe("Login window is open");
  expect(add.getAttribute("aria-disabled")).toBe("true");
  closed();
  await vi.waitFor(() => expect(add.textContent).toBe("Add account"));
  expect(add.getAttribute("aria-disabled")).toBe("false");
  add.click();
  expect(addAccount).toHaveBeenCalledTimes(2);
  closed();
});

test("the button works again after a failed login", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.mocked(addAccount).mockRejectedValue("no answer");
  const { add } = mounted(accounts(1));
  add.click();
  await vi.waitFor(() => expect(add.textContent).toBe("Add account"));
});

test("a state without news keeps the pictures that are loaded", () => {
  const { show, panel } = mounted(accounts(2));
  const before = panel.querySelector(".av");
  show(accounts(2));
  expect(panel.querySelector(".av")).toBe(before);
  show(accounts(3));
  expect(panel.querySelectorAll("li")).toHaveLength(3);
});

/** The door, the question and its buttons of an account in the open menu. */
function signingOut(count = 2) {
  const menu = mounted(accounts(count));
  menu.button.click();
  const row = (i: number) => menu.panel.querySelectorAll("li")[i];
  const door = (i: number) => row(i).querySelector<HTMLButtonElement>("[aria-label^='Sign out']")!;
  const question = (i: number) => row(i).querySelector<HTMLElement>(".ask")!;
  const answer = (i: number, text: string) =>
    [...question(i).querySelectorAll("button")].find((button) => button.textContent === text)!;
  const open = () => [0, 1].filter((i) => !question(i).hidden);
  return { ...menu, row, door, question, answer, open };
}

const click = (button: Element, detail: number) =>
  button.dispatchEvent(new MouseEvent("click", { bubbles: true, detail }));

test("the door asks before it signs out, with the focus on Cancel", () => {
  const { door, question, answer, open, row } = signingOut();
  expect(open()).toEqual([]);
  door(1).click();
  expect(open()).toEqual([1]);
  expect(question(1).querySelector("p")!.textContent).toBe("Sign out Tester2?");
  expect(row(1).querySelector<HTMLElement>(".name")!.hidden).toBe(true);
  expect(document.activeElement).toBe(answer(1, "Cancel"));
  expect(removeAccount).not.toHaveBeenCalled();
  answer(1, "Sign out").click();
  expect(vi.mocked(removeAccount).mock.calls).toEqual([[2]]);
});

test("Cancel and Escape close only the question", () => {
  const { door, answer, open, isOpen } = signingOut();
  for (const close of [() => answer(0, "Cancel").click(), () => press("Escape")]) {
    door(0).click();
    close();
    expect(open()).toEqual([]);
    expect(isOpen()).toBe(true);
    expect(document.activeElement).toBe(door(0));
  }
  press("Escape");
  expect(isOpen()).toBe(false);
  expect(removeAccount).not.toHaveBeenCalled();
});

test("only one question is open, and none when the menu opens again", () => {
  const { button, door, open } = signingOut();
  door(0).click();
  door(1).click();
  expect(open()).toEqual([1]);
  button.click();
  button.click();
  expect(open()).toEqual([]);
});

test("a double-click on the door never signs out", () => {
  const { door, answer, open } = signingOut();
  click(door(0), 1);
  click(answer(0, "Sign out"), 2);
  click(answer(0, "Cancel"), 2);
  expect(open()).toEqual([0]);
  expect(removeAccount).not.toHaveBeenCalled();
});

test("once the account is gone the focus stays in the menu", () => {
  const { door, answer, show, add, isOpen } = signingOut();
  door(0).click();
  answer(0, "Sign out").click();
  show(accounts(2).slice(1));
  expect(isOpen()).toBe(true);
  expect(document.activeElement).toBe(add);
});

test("a new state from Rust keeps the question, and the focus on Cancel", () => {
  const { door, answer, open, show, question, isOpen } = signingOut();
  door(1).click();
  show(accounts(2).map((account) => ({ ...account, needsLogin: true })));
  expect(open()).toEqual([1]);
  expect(document.activeElement).toBe(answer(1, "Cancel"));
  // Not for another account that is in its place now.
  show(accounts(1));
  expect(question(0).hidden).toBe(true);
  expect(isOpen()).toBe(true);
});

test("the second click of a double-click doesn't open the login window", () => {
  const { add } = signingOut();
  click(add, 2);
  expect(addAccount).not.toHaveBeenCalled();
  click(add, 1);
  expect(addAccount).toHaveBeenCalledOnce();
});
