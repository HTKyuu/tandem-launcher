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

function setOpen(now: boolean): void {
  open = now;
  for (const show of watchers) show(open);
}
