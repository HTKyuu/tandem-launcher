import { avatar, h } from "./dom";
import { icon } from "./icons";
import { addAccountButton } from "./login";
import { removeAccount, type Account } from "./state";

const MOST_LISTED = 9;
export const MOST_ACCOUNTS = 50;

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
  const add = addAccountButton();
  const panel = h("div", { class: "pop", role: "dialog", "aria-label": "Your accounts" }, list, add);
  const element = h("div", { class: "accounts" }, button, panel);

  /** The question that is open. */
  let asked: Question | null = null;
  const asks = (now: Question | null) => {
    const before = asked;
    asked = now;
    before?.close();
  };

  const isOpen = () => panel.hasAttribute("data-open");

  function toggle(open: boolean, instant: boolean): void {
    panel.toggleAttribute("data-instant", instant);
    if (!open) asks(null);
    panel.toggleAttribute("data-open", open);
    button.setAttribute("aria-expanded", String(open));
    (open ? add : button).focus();
  }

  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && isOpen()) toggle(false, true);
  });
  const closeOutside = (event: Event) => {
    if (isOpen() && !element.contains(event.target as Node)) toggle(false, false);
  };
  // Already the press: where that drags something, no click may follow. Before
  // anything there keeps it for itself.
  document.addEventListener("pointerdown", closeOutside, { capture: true });
  document.addEventListener("click", closeOutside);
  // Nothing moves on a key, also if the mouse opened the menu.
  element.addEventListener("keydown", (event) => {
    if (event.key === "Tab") panel.toggleAttribute("data-instant", true);
  });
  document.addEventListener("pointerdown", () => panel.removeAttribute("data-instant"));
  // Tab, or a click on something else that takes the focus: it stays there.
  element.addEventListener("focusout", ({ relatedTarget }) => {
    if (!isOpen() || !relatedTarget || element.contains(relatedTarget as Node)) return;
    asks(null);
    panel.removeAttribute("data-open");
    button.setAttribute("aria-expanded", "false");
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
    const hadFocus = list.contains(document.activeElement);
    const userId = asked?.userId;
    asked = null;
    const askAgain = new Map<number, () => void>();
    list.replaceChildren(content(menuView(accounts), asks, askAgain));
    // The row with the focus may be gone.
    const again = userId === undefined ? undefined : askAgain.get(userId);
    if (again) again();
    else if (hadFocus) add.focus();
  }

  return { element, show };
}

type Question = { userId: number; close: () => void };
/** Is told which question has opened, or that it was answered. */
type Asks = (now: Question | null) => void;

/** `openers` gets for each account what opens its question. */
function content(view: MenuView, asks: Asks, openers: Map<number, () => void>): Node {
  if (view.kind === "counter") {
    // The word on the left, the numbers on the right.
    const [word, count] = view.text.split(" ");
    return h("p", { class: "count" }, h("span", {}, word), " ", h("span", { class: "num" }, count));
  }
  return h("ul", {}, ...view.accounts.map((account) => row(account, asks, openers)));
}

function row(account: Account, asks: Asks, openers: Map<number, () => void>): HTMLElement {
  const { displayName, name, userId } = account;
  const door = h(
    "button",
    { type: "button", class: "x", "aria-label": `Sign out ${displayName}`, title: "Sign out", onclick: ask },
    icon("signOut"),
  );
  const parts = [
    avatar(account),
    h("span", { class: "name" }, displayName),
    account.needsLogin ? h("small", {}, "Logged out") : null,
    door,
  ].filter((part) => part !== null);

  const text = h("p", { id: `sign-out-${userId}` }, `Sign out ${displayName}?`);
  const cancel = h("button", { type: "button", class: "quiet", onclick: clickCancel }, "Cancel");
  const question = h(
    "div",
    { class: "ask", role: "group", "aria-labelledby": text.id, hidden: true },
    text,
    h("button", { type: "button", class: "btn", onclick: confirm }, "Sign out"),
    cancel,
  );

  function draw(isAsking: boolean): void {
    question.hidden = !isAsking;
    for (const part of parts) part.hidden = isAsking;
  }

  function ask(): void {
    asks({ userId, close: () => draw(false) });
    // The focus moves before anything is hidden, or the browser takes it away.
    question.hidden = false;
    cancel.focus();
    draw(true);
  }

  function back(): void {
    door.hidden = false;
    door.focus();
    asks(null);
  }

  // The second click of a double-click on the door answers nothing.
  function clickCancel(event: MouseEvent): void {
    if (event.detail <= 1) back();
  }

  function confirm(event: MouseEvent): void {
    if (event.detail > 1) return;
    back();
    // Not while it runs. Then a notice says so.
    removeAccount(userId).catch(console.error);
  }

  function onkeydown(event: KeyboardEvent): void {
    if (question.hidden) return;
    // Otherwise a held Enter opens and closes the question again and again.
    if (event.key === "Enter" && event.repeat) event.preventDefault();
    if (event.key !== "Escape") return;
    // Only the question, not the whole menu.
    event.stopPropagation();
    back();
  }

  openers.set(userId, ask);
  return h("li", { title: `${displayName} (@${name})`, onkeydown }, ...parts, question);
}
