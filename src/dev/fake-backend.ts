// Stands in for Rust when the page runs in a browser: `npm run dev`, then
// http://localhost:1420/ with, for example, ?t=light&s=plain&tab=games&n=10&menu
//   t=dark|light   theme, without it the system's
//   s=plain|tone   style
//   tab=…          home, games or settings
//   n=…            number of accounts, 5 without it
//   menu           opens the account menu
//   expired        the second account has to log in again
//   long           the first account has a long name
//   notice=…       shows this notice, also several times
//   login          the login window stays open
// Only main.ts loads it, and only in development.
import { emit } from "@tauri-apps/api/event";
import { mockIPC } from "@tauri-apps/api/mocks";
import type { Account, Settings, Snapshot } from "../state";

const query = new URLSearchParams(location.search);
const names = [
  "NovaBuilds", "TestPilot01", "TestPilot02", "QA_Mika", "BuilderBee", "StudioFox",
  "LagTester", "MapWalker", "ShopTest", "LowRobux", "GuestSeven", "MobileMia",
];

const account = (i: number): Account => ({
  userId: i + 1,
  name: names[i % names.length].toLowerCase(),
  displayName: i === 0 && query.has("long") ? "Nova Builds Everything Twice" : names[i % names.length],
  avatarUrl: null,
  needsLogin: i === 1 && query.has("expired"),
});

const state: Snapshot = {
  accounts: Array.from({ length: Number(query.get("n") ?? 5) }, (_, i) => account(i)),
  games: [],
  settings: {
    theme: (query.get("t") as Settings["theme"] | null) ?? "system",
    style: (query.get("s") as Settings["style"] | null) ?? "tone",
    sameServer: true,
    useFishstrap: true,
    playersOpen: true,
    selected: [],
    lastPlace: null,
  },
  autostart: false,
  fishstrapInstalled: true,
  lock: "held",
  running: [],
};

export function install(): void {
  mockIPC(answer, { shouldMockEvents: true });
}

async function answer(command: string, args: unknown): Promise<unknown> {
  switch (command) {
    case "get_state":
      setTimeout(followAddress);
      return state;
    case "window_ready":
      return;
    case "add_account":
      await new Promise((done) => setTimeout(done, query.has("login") ? 1e9 : 2000));
      state.accounts.push(account(state.accounts.length));
      return emit("state", state);
    case "save_settings":
      state.settings = (args as { settings: Settings }).settings;
      return emit("state", state);
    default:
      throw new Error(`The fake backend doesn't know ${command}`);
  }
}

/** Does what a person would do, so the page itself needs no parameters. */
function followAddress(): void {
  document.querySelector<HTMLElement>(`#tab-${query.get("tab") ?? "home"}`)?.click();
  if (query.has("menu") || query.has("login")) document.querySelector<HTMLElement>(".me")?.click();
  if (query.has("login")) document.querySelector<HTMLElement>(".add")?.click();
  for (const text of query.getAll("notice")) void emit("notice", { text });
}
