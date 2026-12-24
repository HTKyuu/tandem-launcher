import { avatar, h } from "./dom";
import { setText } from "./home";
import { icon } from "./icons";
import { addAccountButton, openLogin, watchLogin } from "./login";
import { rowList } from "./rows";
import { removeAccount, type Account } from "./state";

/** All accounts, in the middle above everything else but the title bar. There they
 * can be found, logged in again and signed out. `behind` can't be used meanwhile,
 * and `focusBack` gives the focus back. */
export function accountList(behind: () => HTMLElement[], focusBack: () => void) {
  const count = h("span", { class: "num" });
  const cross = h(
    "button",
    { type: "button", class: "x", "aria-label": "Close accounts", title: "Close", onclick: () => close() },
    icon("x"),
  );
  const search = h("input", {
    class: "fld",
    type: "text",
    placeholder: "Search",
    "aria-label": "Search accounts",
    autocomplete: "off",
    spellcheck: "false",
    oninput: filter,
  });
  const add = addAccountButton();
  const none = h("p", { class: "none", role: "status" });
  const list = rows(add);
  const box = h(
    "div",
    { class: "box", role: "dialog", "aria-modal": "true", "aria-labelledby": "accounts-name" },
    h("div", { class: "h" }, h("h3", { id: "accounts-name" }, "Accounts"), count, cross),
    search,
    h("div", { class: "in" }, list.element, none),
    add,
  );
  const element = h("div", { class: "over", inert: true }, box);

  let accounts: Account[] = [];
  const isOpen = () => element.hasAttribute("data-open");

  function open(): void {
    if (isOpen()) return;
    search.value = "";
    filter();
    element.removeAttribute("inert");
    element.toggleAttribute("data-open", true);
    for (const part of behind()) part.toggleAttribute("inert", true);
    box.querySelector(".in")!.scrollTop = 0;
    search.focus();
  }

  function close(): void {
    if (!isOpen()) return;
    list.closeQuestion();
    const hadFocus = element.contains(document.activeElement) || document.activeElement === document.body;
    element.removeAttribute("data-open");
    element.toggleAttribute("inert", true);
    for (const part of behind()) part.removeAttribute("inert");
    if (hadFocus) focusBack();
  }

  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape") close();
  });
  // Already the press, as in account-menu.ts. The window can still be moved, and
  // notices closed.
  document.addEventListener(
    "pointerdown",
    ({ target }) => {
      if (!(target as Element).closest?.(".box, .top, .notices")) close();
    },
    { capture: true },
  );

  function filter(): void {
    const wanted = search.value.trim().toLowerCase().replace(/^@/, "");
    let found = 0;
    for (const { userId, name, displayName } of accounts) {
      const fits = [name, displayName].some((one) => one.toLowerCase().includes(wanted));
      list.rows.get(userId)!.element.hidden = !fits;
      if (fits) found += 1;
    }
    setText(none, accounts.length > 0 && found === 0 ? "No account found" : "");
  }

  function show(now: Account[]): void {
    accounts = now;
    setText(count, String(now.length));
    const hadFocus = list.element.contains(document.activeElement);
    list.show(now, !isOpen());
    filter();
    // The row that would get it is filtered out.
    const isLost = !box.contains(document.activeElement) || document.activeElement!.closest("[hidden], [data-out]");
    if (isOpen() && hadFocus && isLost) search.focus();
  }

  return { element, open, close, show, isOpen };
}

function rows(add: HTMLElement) {
  let loginIsOpen = false;
  /** Closes the question that is open. */
  let closeQuestion = () => {};

  const list = rowList<Account, ReturnType<typeof newRow>>(
    ({ userId }) => userId,
    (userId) => {
      const row = newRow(userId, (close) => {
        closeQuestion();
        closeQuestion = close;
      });
      row.setLogin(loginIsOpen);
      return row;
    },
    add,
  );
  watchLogin((open) => {
    loginIsOpen = open;
    for (const row of list.rows.values()) row.setLogin(open);
  });
  return { ...list, closeQuestion: () => closeQuestion() };
}

/** `asks` is called with a way to close the question whenever it opens. */
function newRow(userId: number, asks: (close: () => void) => void) {
  const face = h("span", { class: "face" });
  const name = h("b");
  const handle = h("span");
  const names = h("p", { class: "t name" }, name, " ", handle);
  const login = h(
    "button",
    { type: "button", class: "btn", onclick: clickLogin },
    "Log in again",
  );
  const remove = h("button", { type: "button", class: "quiet", onclick: ask }, "Sign out");

  const text = h("p", { class: "t", id: `remove-${userId}` });
  const cancel = h("button", { type: "button", class: "quiet", onclick: clickCancel }, "Cancel");
  const question = h(
    "div",
    { class: "ask", role: "group", "aria-labelledby": text.id, hidden: true },
    text,
    h("button", { type: "button", class: "btn", onclick: confirm }, "Sign out"),
    // Where `Remove` was, so a double-click hits this one.
    cancel,
  );
  const element = h(
    "li",
    // The focus can come here when another row is gone, or with a click.
    { class: "li item", tabindex: "-1", onkeydown, onfocusout },
    face,
    names,
    login,
    remove,
    question,
  );
  let drawnFace = "";
  let needsLogin = false;

  function show(account: Account): void {
    const { avatarUrl, displayName } = account;
    const newFace = JSON.stringify([avatarUrl, displayName]);
    if (newFace !== drawnFace) face.replaceChildren(avatar(account));
    drawnFace = newFace;
    setText(name, displayName);
    setText(handle, `@${account.name}`);
    // They may be cut off.
    names.title = `${displayName} (@${account.name})`;
    setText(text, `Sign out ${displayName}?`);
    login.setAttribute("aria-label", `Log in again: ${displayName}`);
    remove.setAttribute("aria-label", `Sign out ${displayName}`);
    if (!account.needsLogin && document.activeElement === login) element.focus();
    needsLogin = account.needsLogin;
    draw(!question.hidden);
  }

  function draw(isAsking: boolean): void {
    question.hidden = !isAsking;
    names.hidden = isAsking;
    remove.hidden = isAsking;
    login.hidden = isAsking || !needsLogin;
  }

  function setLogin(isOpen: boolean): void {
    login.setAttribute("aria-disabled", String(isOpen));
  }

  function clickLogin(event: MouseEvent): void {
    // The second click of a double-click on the `Remove` in the question.
    if (event.detail <= 1) void openLogin();
  }

  function ask(event: MouseEvent): void {
    // The second click of a double-click on the `Remove` in the question.
    if (event.detail > 1) return;
    asks(close);
    // The focus moves before anything is hidden. Otherwise the browser takes it
    // from there, and that looks like leaving the row. The row is far too high for
    // that moment, and the list would scroll away from below the mouse.
    question.hidden = false;
    cancel.focus({ preventScroll: true });
    draw(true);
  }

  function close(): void {
    draw(false);
  }

  function back(): void {
    remove.hidden = false;
    remove.focus({ preventScroll: true });
    close();
  }

  function clickCancel(event: MouseEvent): void {
    if (event.detail <= 1) back();
  }

  function confirm(event: MouseEvent): void {
    // Nothing moves on a key.
    element.toggleAttribute("data-instant", event.detail === 0);
    back();
    // Not while it runs. Then a notice says so.
    removeAccount(userId).catch(console.error);
  }

  function onkeydown(event: KeyboardEvent): void {
    if (event.key === "Escape" && !question.hidden) {
      // Only the question, not the whole list.
      event.stopPropagation();
      back();
    }
    // Otherwise a held Enter opens and closes the question again and again.
    if (event.key === "Enter" && event.repeat) event.preventDefault();
  }

  function onfocusout({ relatedTarget }: FocusEvent): void {
    // If the whole window loses the focus, it comes back here.
    if (question.hidden || !document.hasFocus()) return;
    if (!element.contains(relatedTarget as Node | null)) close();
  }

  return { element, show, setLogin };
}
