import { watchSettings } from "./current-settings";
import type { Account } from "./state";

let isOn = false;
// Before anything that draws hears of it.
watchSettings(({ streamerMode }) => {
  isOn = streamerMode;
});

/** The accounts as they may be seen. Everything that shows names gets them from
 * here. The pictures stay. */
export function shownAccounts(accounts: Account[]): Account[] {
  if (!isOn) return accounts;
  return accounts.map((account) => ({
    ...account,
    name: hideName(account.name),
    displayName: hideName(account.displayName),
  }));
}

/** Only the first letter, like `first_letter` in notices.rs. */
export function hideName(name: string): string {
  const [first] = name;
  return first === undefined ? "" : `${first}...`;
}
