import { avatar, h } from "./dom";
import { icon } from "./icons";
import { openLogin, watchLogin } from "./login";
import type { Account } from "./state";

const MOST_LISTED = 9;
const MOST_ACCOUNTS = 50;

type MenuView = { kind: "list"; accounts: Account[] } | { kind: "counter"; text: string };

export function menuView(accounts: Account[]): MenuView {
  return accounts.length <= MOST_LISTED
    ? { kind: "list", accounts }
    : { kind: "counter", text: `Accounts ${accounts.length}/${MOST_ACCOUNTS}` };
}

/** The avatars at the top right and the menu that opens from them. */
export function accountMenu() {
  const button = h("button", {
    type: "button",
    class: "me",
    "aria-label": "Your accounts",
    "aria-haspopup": "dialog",
    "aria-expanded": "false",
    // Enter and Space also click, but without a click count.
    onclick: (event: MouseEvent) => toggle(!isOpen(), event.detail === 0),
  });
  const list = h("div");
  const addLabel = h("span");
  const add = h(
    "button",
    // Not `disabled` while the login window is open: that would drop the focus.
    { type: "button", class: "add", onclick: () => void openLogin() },
    icon("plus"),
    addLabel,
  );
  const panel = h("div", { class: "pop", role: "dialog", "aria-label": "Your accounts" }, list, add);
  const element = h("div", { class: "accounts" }, button, panel);

  const isOpen = () => panel.hasAttribute("data-open");

  function toggle(open: boolean, instant: boolean): void {
    panel.toggleAttribute("data-instant", instant);
    panel.toggleAttribute("data-open", open);
    button.setAttribute("aria-expanded", String(open));
    (open ? add : button).focus();
  }

  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && isOpen()) toggle(false, true);
  });
  document.addEventListener("click", (event) => {
    if (isOpen() && !element.contains(event.target as Node)) toggle(false, false);
  });
  // Tab, or a click on something else that takes the focus: it stays there.
  element.addEventListener("focusout", ({ relatedTarget }) => {
    if (!isOpen() || !relatedTarget || element.contains(relatedTarget as Node)) return;
    panel.removeAttribute("data-open");
    button.setAttribute("aria-expanded", "false");
  });

  watchLogin((open) => {
    addLabel.textContent = open ? "Login window is open" : "Add account";
    add.setAttribute("aria-disabled", String(open));
  });

  let drawn = "";
  function show(accounts: Account[]): void {
    // States come often. Drawing the same again would load the pictures again.
    const now = JSON.stringify(accounts);
    if (now === drawn) return;
    drawn = now;
    const faces = accounts.slice(0, 3).map(avatar);
    if (faces.length === 0) faces.push(h("span", { class: "av" }, icon("person")));
    button.replaceChildren(...faces);
    list.replaceChildren(content(menuView(accounts)));
  }

  return { element, show };
}

function content(view: MenuView): Node {
  if (view.kind === "counter") {
    // The word on the left, the numbers on the right.
    const [word, count] = view.text.split(" ");
    return h("p", { class: "count" }, h("span", {}, word), " ", h("span", { class: "num" }, count));
  }
  return h("ul", {}, ...view.accounts.map(row));
}

function row(account: Account): HTMLElement {
  return h(
    "li",
    { title: `${account.displayName} (@${account.name})` },
    avatar(account),
    h("span", { class: "name" }, account.displayName),
    account.needsLogin ? h("small", {}, "Logged out") : null,
  );
}
