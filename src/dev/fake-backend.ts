// Stands in for Rust when the page runs in a browser: `npm run dev`, then
// http://localhost:1420/ with, for example, ?t=light&s=plain&tab=games&n=10&menu
//   t=dark|light   theme, without it the system's
//   s=plain|tone   style
//   tab=…          home, games or settings
//   n=…            number of accounts, 5 without it
//   menu           opens the account menu
//   expired        the second account has to log in again
//   sel=1,2        the selected accounts, the third and fourth without it
//   running=1,2    accounts that are running
//   place=…        the last place ID, that of the first game without it
//   closed         the players are folded in
//   busy, busy=ms  Roblox was open before, with a number only that long
//   long           the first account has a long name
//   notice=…       shows this notice, also several times
//   login          the login window stays open
// Only main.ts loads it, and only in development.
import { emit } from "@tauri-apps/api/event";
import { mockIPC } from "@tauri-apps/api/mocks";
import { placeIn } from "../place";
import type { Account, Game, Running, Settings, Snapshot } from "../state";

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

const game = (placeId: number, name: string): Game => ({ placeId, universeId: placeId, name, iconUrl: null });

const running = (userId: number, placeId: number | null): Running => ({
  userId,
  placeId,
  gameId: null,
  gameName: null,
  phase: "starting",
  message: null,
  sinceMs: Date.now(),
});

const ids = (parameter: string, otherwise: string) =>
  (query.get(parameter) ?? otherwise).split(",").filter(Boolean).map(Number);

const lastPlace = query.get("place") ?? "4820173365";

/** Rust counts what it saves. */
const state: Snapshot & { revision: number } = {
  revision: 1,
  accounts: Array.from({ length: Number(query.get("n") ?? 5) }, (_, i) => account(i)),
  games: [game(4820173365, "Harbor Tycoon"), game(7719204418, "Sky Obby"), game(9130582277, "Dungeon Draft")],
  settings: {
    theme: (query.get("t") as Settings["theme"] | null) ?? "system",
    style: (query.get("s") as Settings["style"] | null) ?? "tone",
    sameServer: true,
    useFishstrap: true,
    playersOpen: !query.has("closed"),
    selected: ids("sel", "3,4"),
    lastPlace: lastPlace === "" ? null : Number(lastPlace),
  },
  autostart: false,
  fishstrapInstalled: true,
  lock: query.has("busy") ? "busy" : "held",
  running: ids("running", "").map((userId) => running(userId, 4820173365)),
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
      state.settings = { ...(args as { settings: Settings }).settings, lastPlace: state.settings.lastPlace };
      state.revision += 1;
      await emit("state", state);
      return { settings: state.settings, revision: state.revision };
    case "play":
      return play(args as { userIds: number[]; placeText: string });
    default:
      throw new Error(`The fake backend doesn't know ${command}`);
  }
}

async function play({ userIds, placeText }: { userIds: number[]; placeText: string }): Promise<boolean> {
  const placeId = placeIn(placeText);
  if (placeId === null && placeText.trim() !== "") {
    await emit("notice", { text: "That's not a place ID or game link." });
    return false;
  }
  state.settings = { ...state.settings, selected: userIds, lastPlace: placeId };
  state.revision += 1;
  for (const userId of userIds) {
    if (state.running.some((running) => running.userId === userId)) {
      const { displayName } = state.accounts.find((account) => account.userId === userId)!;
      await emit("notice", { text: `${displayName} is already running.` });
    } else {
      state.running.push(running(userId, placeId));
    }
  }
  await emit("state", state);
  return true;
}

/** Does what a person would do, so the page itself needs no parameters. */
function followAddress(): void {
  document.querySelector<HTMLElement>(`#tab-${query.get("tab") ?? "home"}`)?.click();
  if (query.has("menu") || query.has("login")) document.querySelector<HTMLElement>(".me")?.click();
  if (query.has("login")) document.querySelector<HTMLElement>(".add")?.click();
  if (query.get("busy")) {
    setTimeout(() => {
      state.lock = "held";
      void emit("state", state);
    }, Number(query.get("busy")));
  }
  for (const text of query.getAll("notice")) void emit("notice", { text });
}
