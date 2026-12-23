// The page of the test program for the proof with two accounts. Deleted in Task 9.

type Account = { displayName: string; needsLogin: boolean; open: boolean };
type State = {
  lockHeld: boolean;
  starting: boolean;
  accounts: Account[];
  moreAccounts: boolean;
  fileWorks: boolean;
  events: { at: number; text: string }[];
};

declare global {
  interface Window {
    __TAURI__: { core: { invoke<T>(command: string, args?: object): Promise<T> } };
  }
}

const { invoke } = window.__TAURI__.core;

function get<T extends HTMLElement>(id: string): T {
  return document.getElementById(id) as T;
}

const place = get<HTMLInputElement>("place");
const fishstrap = get<HTMLInputElement>("fishstrap");
const start = get<HTMLButtonElement>("start");
let shownAccounts = "";
let shownEvents = -1;

/** Runs a command and shows what went wrong, if something did. */
async function run(command: string, args?: object): Promise<void> {
  const problem = get("problem");
  problem.textContent = "";
  try {
    await invoke(command, args);
  } catch (error) {
    problem.textContent = String(error);
  }
  await refresh();
}

function accountRow(account: Account | undefined, index: number, starting: boolean): HTMLElement {
  const row = document.createElement("div");
  row.className = "account";
  const text = document.createElement("span");
  const letter = "AB"[index];
  if (!account) {
    text.textContent = `${letter}: no account yet`;
    row.append(text);
    return row;
  }
  const notes = [
    account.needsLogin ? "has to log in again, use Add account" : "",
    account.open ? "Roblox is running" : "",
  ].filter(Boolean);
  // The name comes from Roblox, so it is only ever set as text.
  text.textContent = [`${letter}: ${account.displayName}`, ...notes].join(" – ");
  const open = document.createElement("button");
  open.textContent = "Open Roblox without a game";
  open.disabled = starting || account.open;
  open.onclick = () => run("proof_open", { index, useFishstrap: fishstrap.checked });
  row.append(text, open);
  return row;
}

function show(state: State): void {
  get("held").hidden = !state.lockHeld;
  get("busy").hidden = state.lockHeld;
  get("starting").hidden = !state.starting;
  get("more").hidden = !state.moreAccounts;
  get("no-file").hidden = state.fileWorks;
  start.disabled = state.starting;

  // Only on a change, or a click could hit a button that is just replaced.
  const accounts = JSON.stringify([state.accounts, state.starting]);
  if (accounts !== shownAccounts) {
    shownAccounts = accounts;
    get("accounts").replaceChildren(
      ...[0, 1].map((index) => accountRow(state.accounts[index], index, state.starting)),
    );
  }
  if (state.events.length !== shownEvents) {
    shownEvents = state.events.length;
    const rows = state.events.map(({ at, text }) => {
      const row = document.createElement("li");
      const time = document.createElement("time");
      time.textContent = new Date(at).toLocaleTimeString("en-GB");
      row.append(time, text);
      return row;
    });
    get("events").replaceChildren(...rows.reverse());
  }
}

async function refresh(): Promise<void> {
  try {
    show(await invoke<State>("proof_state"));
  } catch (error) {
    get("problem").textContent = String(error);
  }
}

get("add").onclick = () => run("proof_add_account");
start.onclick = () =>
  run("proof_start_both", { place: place.value, useFishstrap: fishstrap.checked });
get("close").onclick = () => run("proof_close_both");

setInterval(refresh, 1000);
void refresh();

export {};
