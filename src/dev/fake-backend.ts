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
//   home=…         what Home shows: mockup, states, many or long
//   stuck          a Roblox that is closed stays open
//   broken         the state can't be read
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

type Phase = Running["phase"];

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
  gameName: gameNames.get(placeId ?? 0) ?? null,
  phase: "starting",
  message: null,
  sinceMs: Date.now(),
});

const [HARBOR, SKY, DUNGEON, UNSAVED] = [4820173365, 7719204418, 9130582277, 1234567890];
const gameNames = new Map([[HARBOR, "Harbor Tycoon"], [SKY, "Sky Obby"], [DUNGEON, "Dungeon Draft"]]);
const LONG = "Harbor Tycoon Winter Update with Double Coins and New Boats [BETA] for Testers Only";

const server = (number: number) => `c3f1a7e2-91d4-4b0e-8a57-${String(number).padStart(12, "0")}`;

function now(running: Running, phase: Phase, gameId: string | null = null): Running {
  running.phase = phase;
  running.gameId = gameId;
  const name = state.accounts.find((account) => account.userId === running.userId)?.displayName;
  running.message = phase === "failed" ? `${name} couldn't join the game.` : null;
  return running;
}

/** An account that has been running for some seconds. */
function since(userId: number, seconds: number, placeId: number | null, phase: Phase, gameId?: string) {
  const one = { ...running(userId, placeId), sinceMs: Date.now() - seconds * 1000 };
  return now(one, phase, gameId);
}

const scenes: Record<string, () => Running[]> = {
  mockup: () => [
    since(1, 724, HARBOR, "inGame", server(1)),
    since(2, 718, HARBOR, "inGame", server(1)),
    since(5, 6, SKY, "joining", server(2)),
  ],
  states: () => [
    since(1, 3723, HARBOR, "inGame", server(1)),
    since(2, 700, HARBOR, "failed", server(1)),
    since(3, 95, SKY, "failed", server(2)),
    since(4, 60, SKY, "inApp"),
    since(5, 6, UNSAVED, "joining", server(3)),
    since(6, 2, null, "starting"),
  ],
  many: () =>
    Array.from({ length: 12 }, (_, i) =>
      since(i + 1, 4000 - i * 290, [HARBOR, SKY, DUNGEON, HARBOR][i % 4], "inGame", server(i % 4)),
    ),
  long: () => [
    since(1, 43_200, HARBOR, "inGame", server(1)),
    since(2, 718, HARBOR, "joining", server(1)),
    since(3, 95, HARBOR, "failed", server(2)),
  ],
};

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
  running: ids("running", "").map((userId) => running(userId, HARBOR)),
};
if (query.get("home") === "long") gameNames.set(HARBOR, LONG);
state.running.push(...(scenes[query.get("home") ?? ""]?.() ?? []));

/** Rust sends a copy every time. */
const send = () => emit("state", structuredClone(state));

export function install(): void {
  mockIPC(answer, { shouldMockEvents: true });
}

async function answer(command: string, args: unknown): Promise<unknown> {
  switch (command) {
    case "get_state":
      setTimeout(followAddress);
      if (query.has("broken")) throw new Error("the state could not be read");
      return structuredClone(state);
    case "window_ready":
      return;
    case "add_account":
      await new Promise((done) => setTimeout(done, query.has("login") ? 1e9 : 2000));
      state.accounts.push(account(state.accounts.length));
      return send();
    case "save_settings":
      state.settings = { ...(args as { settings: Settings }).settings, lastPlace: state.settings.lastPlace };
      state.revision += 1;
      await send();
      return { settings: state.settings, revision: state.revision };
    case "play":
      return play(args as { userIds: number[]; placeText: string });
    case "close_running":
      await pause(900);
      if (query.has("stuck")) return;
      state.running = state.running.filter(({ userId }) => userId !== (args as { userId: number }).userId);
      return send();
    default:
      throw new Error(`The fake backend doesn't know ${command}`);
  }
}

const pause = (ms: number) => new Promise((done) => setTimeout(done, ms));

/** One after another, like Rust. */
async function open(started: Running[]): Promise<void> {
  const gameId = server(Date.now() % 1e12);
  for (const one of started) {
    await pause(900);
    one.sinceMs = Date.now();
    void send();
    void (async () => {
      if (one.placeId === null) now(one, "inApp");
      else {
        await pause(400);
        now(one, "joining", gameId);
        await send();
        await pause(1200);
        now(one, "inGame", gameId);
      }
      await send();
    })();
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
  const started: Running[] = [];
  for (const userId of userIds) {
    if (state.running.some((running) => running.userId === userId)) {
      const { displayName } = state.accounts.find((account) => account.userId === userId)!;
      await emit("notice", { text: `${displayName} is already running.` });
    } else {
      started.push(running(userId, placeId));
    }
  }
  state.running.push(...started);
  await send();
  void open(started);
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
      void send();
    }, Number(query.get("busy")));
  }
  for (const text of query.getAll("notice")) void emit("notice", { text });
}
