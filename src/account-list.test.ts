import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { accountList } from "./account-list";
import { addAccount, removeAccount, type Account } from "./state";

vi.mock("./state", () => ({ addAccount: vi.fn(), removeAccount: vi.fn() }));

const account = (userId: number, over: Partial<Account> = {}): Account => ({
  userId,
  name: `tester${userId}`,
  displayName: `Tester${userId}`,
  avatarUrl: null,
  needsLogin: false,
  ...over,
});
const three = [account(1), account(2), account(3)];

beforeEach(() => {
  vi.mocked(addAccount).mockReset().mockResolvedValue();
  vi.mocked(removeAccount).mockReset().mockResolvedValue();
});

let close = () => {};
afterEach(() => {
  close();
  vi.restoreAllMocks();
});

/** Opened, with a page behind it. */
function mounted(accounts = three) {
  const outside = document.createElement("button");
  const page = document.createElement("main");
  const top = document.createElement("header");
  top.className = "top";
  const opener = document.createElement("button");
  const list = accountList(() => [page], () => opener.focus());
  close = list.close;
  page.append(outside);
  top.append(opener);
  document.body.replaceChildren(top, page, list.element);
  list.show(accounts);
  list.open();
  const rows = () => [...list.element.querySelectorAll<HTMLElement>("li:not([data-out])")];
  /** A visible button in the row of an account. */
  const button = (row: number, name: string) =>
    [...rows()[row].querySelectorAll("button")].find(
      (button) => button.textContent === name && !button.closest("[hidden]"),
    )!;
  const search = list.element.querySelector("input")!;
  return {
    ...list,
    send: list.show,
    page,
    top,
    opener,
    outside,
    rows,
    button,
    search,
    find: (text: string) => {
      search.value = text;
      search.dispatchEvent(new Event("input"));
    },
    seen: () =>
      rows()
        .filter((row) => !row.hidden)
        .map((row) => row.querySelector("b")!.textContent),
    none: () => list.element.querySelector(".none")!.textContent,
    count: () => list.element.querySelector(".num")!.textContent,
    /** The questions that can be seen. */
    questions: () =>
      [...list.element.querySelectorAll<HTMLElement>("[role=group]")]
        .filter((question) => !question.hidden)
        .map((question) => question.querySelector("p")!.textContent),
  };
}

const press = (key: string) =>
  document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
/** A click with the mouse. `.click()` is one with a key. */
const mouse = (element: HTMLElement, detail = 1) => {
  element.focus();
  element.dispatchEvent(new MouseEvent("click", { bubbles: true, detail }));
};
const down = (element: Element) => element.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));

test("it opens with the focus in the search field, and nothing behind it can be used", () => {
  const { isOpen, element, page, search, opener } = mounted();
  expect(isOpen()).toBe(true);
  expect(element.hasAttribute("inert")).toBe(false);
  expect(page.hasAttribute("inert")).toBe(true);
  expect(document.activeElement).toBe(search);
  press("Escape");
  expect(isOpen()).toBe(false);
  expect(element.hasAttribute("inert")).toBe(true);
  expect(page.hasAttribute("inert")).toBe(false);
  expect(document.activeElement).toBe(opener);
});

test("the cross and a press beside it close it, but not one on the title bar", () => {
  const { isOpen, open, element, top, search, page } = mounted();
  down(search);
  down(top);
  expect(isOpen()).toBe(true);
  down(page);
  expect(isOpen()).toBe(false);
  open();
  element.querySelector<HTMLElement>(".x")!.click();
  expect(isOpen()).toBe(false);
});

test("the search finds both names, in capitals or not", () => {
  const { find, seen, none, open, close, search } = mounted([
    account(1, { displayName: "Nova", name: "builds_01" }),
    account(2, { displayName: "Mika" }),
  ]);
  find(" nOv ");
  expect(seen()).toEqual(["Nova"]);
  find("@BUILDS");
  expect(seen()).toEqual(["Nova"]);
  expect(none()).toBe("");
  find("nobody");
  expect(seen()).toEqual([]);
  expect(none()).toBe("No account found");
  close();
  open();
  expect(search.value).toBe("");
  expect(seen()).toEqual(["Nova", "Mika"]);
});

test("the search goes on when a state comes, and the focus isn't lost with the only one found", () => {
  const { find, seen, send, button, search } = mounted();
  find("tester2");
  send([...three, account(22)]);
  expect(seen()).toEqual(["Tester2", "Tester22"]);
  find("tester22");
  button(3, "Sign out").click();
  button(3, "Sign out").click();
  send(three);
  expect(seen()).toEqual([]);
  expect(document.activeElement).toBe(search);
});

test("Escape closes the question first", () => {
  const { button, questions, isOpen } = mounted();
  button(0, "Sign out").click();
  press("Escape");
  expect(questions()).toEqual([]);
  expect(isOpen()).toBe(true);
  button(0, "Sign out").click();
  button(0, "Cancel").focus();
  close();
  expect(questions()).toEqual([]);
});

test("all accounts are listed with both names and the count", () => {
  const many = Array.from({ length: 10 }, (_, i) => account(i + 1));
  const { rows, count, send } = mounted(many);
  expect(rows()).toHaveLength(10);
  expect(rows()[0].textContent).toContain("Tester1");
  expect(rows()[0].textContent).toContain("@tester1");
  expect(count()).toBe("10");
  send([account(1, { displayName: "<img src=x>" })]);
  expect(count()).toBe("1");
  expect(rows()[0].textContent).toContain("<img src=x>");
  expect(rows()[0].querySelector("img")).toBeNull();
});

test("Log in again is only where it is needed, and opens the login window once", async () => {
  let closed = () => {};
  vi.mocked(addAccount).mockReturnValue(new Promise((done) => (closed = done)));
  const { button, element, send, rows } = mounted([account(1, { needsLogin: true }), account(2)]);
  expect(button(1, "Log in again")).toBeUndefined();
  const login = button(0, "Log in again");
  login.focus();
  login.click();
  login.click();
  expect(addAccount).toHaveBeenCalledOnce();
  expect(login.getAttribute("aria-disabled")).toBe("true");
  expect(element.querySelector(".add")!.textContent).toBe("Login window is open");
  // The button goes, but not the focus.
  send([account(1), account(2)]);
  expect(button(0, "Log in again")).toBeUndefined();
  expect(document.activeElement).toBe(rows()[0]);
  closed();
  await vi.waitFor(() => expect(element.querySelector(".add")!.textContent).toBe("Add account"));
});

test("Sign out asks once, with the focus on Cancel", async () => {
  const { button, questions, rows, send } = mounted();
  expect(questions()).toEqual([]);
  button(1, "Sign out").click();
  expect(questions()).toEqual(["Sign out Tester2?"]);
  expect(document.activeElement).toBe(button(1, "Cancel"));
  expect(removeAccount).not.toHaveBeenCalled();
  button(1, "Sign out").click();
  expect(removeAccount).toHaveBeenCalledExactlyOnceWith(2);
  expect(questions()).toEqual([]);
  expect(rows()[1].contains(document.activeElement)).toBe(true);
  send([account(1), account(3)]);
  expect(document.activeElement).toBe(rows()[1]);
  expect(rows()[1].textContent).toContain("Tester3");
});

test("the list doesn't scroll when a question opens or closes", () => {
  const { button } = mounted();
  const focus = vi.spyOn(HTMLElement.prototype, "focus");
  button(1, "Sign out").click();
  button(1, "Cancel").click();
  expect(focus.mock.calls).toEqual([[{ preventScroll: true }], [{ preventScroll: true }]]);
});

test("nothing is hidden while it has the focus", () => {
  // A browser takes the focus from it then, and that would close the question.
  const { button, element, send } = mounted([account(1, { needsLogin: true })]);
  const left: boolean[] = [];
  element.addEventListener("focusout", ({ target }) => {
    left.push((target as HTMLElement).closest("[hidden]") !== null);
  });
  button(0, "Sign out").focus();
  button(0, "Sign out").click();
  button(0, "Cancel").click();
  button(0, "Log in again").focus();
  send([account(1)]);
  // The first one is the search field.
  expect(left).toEqual([false, false, false, false, false]);
});

test("Cancel and Escape close the question and go back to Sign out", () => {
  const { button, questions } = mounted();
  for (const cancel of [() => button(0, "Cancel").click(), () => press("Escape")]) {
    button(0, "Sign out").click();
    cancel();
    expect(questions()).toEqual([]);
    expect(document.activeElement).toBe(button(0, "Sign out"));
  }
  expect(removeAccount).not.toHaveBeenCalled();
});

test("leaving the row closes the question, but not leaving the window", () => {
  const { button, questions, outside, rows } = mounted();
  button(0, "Sign out").click();
  button(0, "Sign out").focus();
  rows()[0].focus();
  expect(questions()).toHaveLength(1);
  const hasFocus = vi.spyOn(document, "hasFocus").mockReturnValue(false);
  button(0, "Cancel").focus();
  button(0, "Cancel").blur();
  expect(questions()).toHaveLength(1);
  hasFocus.mockReturnValue(true);
  button(0, "Cancel").focus();
  outside.focus();
  expect(questions()).toEqual([]);
  expect(document.activeElement).toBe(outside);
});

test("only one question is open at a time", () => {
  const { button, questions } = mounted();
  button(0, "Sign out").click();
  button(2, "Sign out").click();
  expect(questions()).toEqual(["Sign out Tester3?"]);
  expect(document.activeElement).toBe(button(2, "Cancel"));
});

test("a double-click neither removes nor asks again", () => {
  const { button, questions } = mounted();
  mouse(button(0, "Sign out"));
  mouse(button(0, "Cancel"), 2);
  expect(questions()).toHaveLength(1);
  mouse(button(0, "Sign out"));
  mouse(button(0, "Sign out"), 2);
  expect(questions()).toEqual([]);
  expect(removeAccount).toHaveBeenCalledOnce();
});

test("a double-click on the Sign out in the question doesn't open the login window", () => {
  const { button } = mounted([account(1, { needsLogin: true })]);
  mouse(button(0, "Sign out"));
  mouse(button(0, "Sign out"));
  expect(removeAccount).toHaveBeenCalledOnce();
  // It is there again, under the pointer.
  mouse(button(0, "Log in again"), 2);
  expect(addAccount).not.toHaveBeenCalled();
  mouse(button(0, "Log in again"));
  expect(addAccount).toHaveBeenCalledOnce();
});

test("a held Enter neither opens nor closes the question again", () => {
  const { button } = mounted();
  /** Whether the browser would click. */
  const clicks = (repeat: boolean) =>
    document.activeElement!.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Enter", repeat, bubbles: true, cancelable: true }),
    );
  button(0, "Sign out").focus();
  expect(clicks(false)).toBe(true);
  expect(clicks(true)).toBe(false);
  button(0, "Sign out").click();
  expect(document.activeElement).toBe(button(0, "Cancel"));
  expect(clicks(true)).toBe(false);
  expect(clicks(false)).toBe(true);
});

test("a state from Rust keeps the question, the focus and the rows", () => {
  const { button, questions, rows, send } = mounted();
  button(1, "Sign out").click();
  const before = rows();
  send([account(1), account(2, { displayName: "Renamed" }), account(3), account(4)]);
  expect(rows().slice(0, 3)).toEqual(before);
  expect(questions()).toEqual(["Sign out Renamed?"]);
  expect(document.activeElement).toBe(button(1, "Cancel"));
  send([account(2), account(1)]);
  expect(questions()).toHaveLength(1);
  expect(document.activeElement).toBe(button(0, "Cancel"));
});

test("if the last account goes, the focus goes to Add account", () => {
  const { button, send, element, count } = mounted([account(1)]);
  button(0, "Sign out").click();
  send([]);
  expect(document.activeElement).toBe(element.querySelector(".add"));
  expect(count()).toBe("0");
});

test("a held Enter that removed the last account doesn't open the login window", () => {
  const { button, send, element } = mounted([account(1)]);
  button(0, "Sign out").click();
  button(0, "Sign out").click();
  send([]);
  const add = element.querySelector(".add")!;
  expect(document.activeElement).toBe(add);
  /** Whether the browser would click. */
  const clicks = (init: KeyboardEventInit) =>
    add.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init }));
  expect(clicks({ key: "Enter", repeat: true })).toBe(false);
  expect(clicks({ key: "Enter" })).toBe(true);
  expect(clicks({ key: "Tab", repeat: true })).toBe(true);
});
