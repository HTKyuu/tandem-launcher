import { h } from "./dom";
import { icon } from "./icons";
import { addAccount } from "./state";

let open = false;
const watchers: ((open: boolean) => void)[] = [];

/** Opens the login window, also to log in again. Does nothing while one is open.
 * Everything that opens it has to go through here. */
export async function openLogin(): Promise<void> {
  if (open) return;
  setOpen(true);
  try {
    await addAccount();
  } catch (error) {
    console.error(error);
  } finally {
    setOpen(false);
  }
}

/** Calls `show` now and whenever the login window opens or closes. */
export function watchLogin(show: (open: boolean) => void): void {
  watchers.push(show);
  show(open);
}

/** `Add account`. Says so while the login window is open. */
export function addAccountButton(): HTMLButtonElement {
  const label = h("span");
  const button = h(
    "button",
    // Not `disabled` while the login window is open: that would drop the focus.
    {
      type: "button",
      class: "add",
      // The second click of a double-click may belong to what was here before.
      onclick: (event: MouseEvent) => {
        if (event.detail <= 1) void openLogin();
      },
      onkeydown: (event: KeyboardEvent) => {
        // The focus can come here while Enter is still held.
        if (event.key === "Enter" && event.repeat) event.preventDefault();
      },
    },
    icon("plus"),
    label,
  );
  watchLogin((open) => {
    label.textContent = open ? "Login window is open" : "Add account";
    button.setAttribute("aria-disabled", String(open));
  });
  return button;
}

function setOpen(now: boolean): void {
  open = now;
  for (const show of watchers) show(open);
}
