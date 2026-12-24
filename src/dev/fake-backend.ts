// Stands in for Rust when the page runs in a browser: `npm run dev`, then
// http://localhost:1420/ with, for example, ?t=light&s=plain&tab=games&n=10&menu
//   t=dark|light   theme, without it the system's
//   s=plain|tone   style
//   clear=…        transparency, 0 without it
//   tab=…          home, games, friends, performance or settings
//   dev            developer mode
//   streamer       streamer mode
//   all            opens the list of all accounts
//   logs           opens the logs of the first account, with dev
//   n=…            number of accounts, 5 without it
//   menu           opens the account menu
//   expired        the second account has to log in again
//   sel=1,2        the selected accounts, the third and fourth without it
//   running=1,2    accounts that are running
//   home=…         what Home shows: usual, states, unheard, out, mixed, many or long.
//                  With n= above 12, many has as many as that
//   stuck          a Roblox that is closed stays open
//   broken         the state can't be read
//   windows=…      which Roblox windows are hidden: hideAll, onlyMain or showAll
//   place=…        the last place ID, that of the first game without it
//   closed         the players are folded in
//   busy, busy=ms  Roblox was open before, with a number only that long
//   long           the first account and the first game have a long name
//   games=…        number of saved games, 3 without it
//   noblur         "Transparency effects" is off in Windows
//   nostart        Start with Windows can't be switched
//   ask            opens the question of the third account in the list of all
//   fixed          another order of the accounts can't be saved
//   late=…         milliseconds until an order is saved
//   notice=…       shows this notice, also several times
//   login          the login window stays open
// Only main.ts loads it, and only in development.
import { emit } from "@tauri-apps/api/event";
import { mockIPC } from "@tauri-apps/api/mocks";
import { placeIn } from "../place";
import type { Account, Details, Game, Load, LogLine, Running, Settings, Snapshot, Usage } from "../state";

type Phase = Running["phase"];

const query = new URLSearchParams(location.search);
const names = [
  "NovaBuilds", "TestPilot01", "TestPilot02", "QA_Mika", "BuilderBee", "StudioFox",
  "LagTester", "MapWalker", "ShopTest", "LowRobux", "GuestSeven", "MobileMia",
];

const account = (i: number): Account => ({
  userId: i + 1,
  name: i === 0 && query.has("long") ? "nova_builds_twice_01" : names[i % names.length].toLowerCase(),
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
  hidden: isHidden(userId),
});

/** What the setting says for an account that starts now. */
function isHidden(userId: number): boolean {
  const main = state.accounts[0]?.userId;
  return { hideAll: true, onlyMain: userId !== main, showAll: false }[state.settings.windows];
}

const [HARBOR, SKY, DUNGEON, UNSAVED] = [4820173365, 7719204418, 9130582277, 1234567890];
const gameNames = new Map([[HARBOR, "Harbor Tycoon"], [SKY, "Sky Obby"], [DUNGEON, "Dungeon Draft"]]);
const LONG = "Harbor Tycoon Winter Update with Double Coins and New Boats [BETA] for Testers Only";

const server = (number: number) => `c3f1a7e2-91d4-4b0e-8a57-${String(number).padStart(12, "0")}`;

function now(running: Running, phase: Phase, gameId: string | null = null): Running {
  running.phase = phase;
  running.gameId = gameId;
  const name = state.accounts.find((account) => account.userId === running.userId)?.displayName;
  const failed = gameId === null ? "hasn't joined yet. Check its Roblox window." : "couldn't join the game.";
  running.message = phase === "failed" ? `${name} ${failed}` : null;
  return running;
}

/** An account that has been running for some seconds. */
function since(userId: number, seconds: number, placeId: number | null, phase: Phase, gameId?: string) {
  const one = { ...running(userId, placeId), sinceMs: Date.now() - seconds * 1000 };
  return now(one, phase, gameId);
}

const scenes: Record<string, () => Running[]> = {
  usual: () => [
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
  unheard: () => [
    since(1, 724, HARBOR, "inGame", server(1)),
    since(2, 90, HARBOR, "failed"),
    since(3, 95, SKY, "failed", server(2)),
  ],
  out: () => [
    since(1, 1450, HARBOR, "inGame", server(1)),
    since(2, 1440, HARBOR, "kicked", server(1)),
    { ...since(3, 1430, HARBOR, "disconnected", server(1)), message: "You were kicked by the game" },
    since(4, 1300, SKY, "kicked", server(2)),
    since(5, 1290, SKY, "disconnected", server(2)),
  ],
  many: () =>
    Array.from({ length: Math.max(12, state.accounts.length) }, (_, i) =>
      since(i + 1, 4000 - i * 73, [HARBOR, SKY, DUNGEON, HARBOR][i % 4], "inGame", server(i % 4)),
    ),
  mixed: () => [
    { ...since(1, 1450, HARBOR, "inGame", server(1)), hidden: false },
    { ...since(2, 1442, HARBOR, "inGame", server(1)), hidden: true },
    since(3, 1430, HARBOR, "kicked", server(1)),
    { ...since(4, 1425, HARBOR, "disconnected", server(1)), message: "You were kicked by the game" },
    since(5, 8, HARBOR, "joining", server(1)),
    since(6, 2, SKY, "starting"),
  ],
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
    playersOpen: !query.has("closed"),
    selected: ids("sel", "3,4"),
    lastPlace: lastPlace === "" ? null : Number(lastPlace),
    windows: (query.get("windows") as Settings["windows"] | null) ?? "hideAll",
    transparency: Number(query.get("clear") ?? 0),
    potatoGraphics: false,
    rejoin: false,
    fpsCap: 15,
    ramLimit: 150,
    streamerMode: query.has("streamer"),
    developerMode: query.has("dev"),
  },
  autostart: false,
  windowsTransparency: !query.has("noblur"),
  lock: query.has("busy") ? "busy" : "held",
  running: [],
};
while (state.games.length < Number(query.get("games") ?? 3)) {
  const number = state.games.length;
  state.games.push(game(1000000000 + number * 7654321, `${state.games[number % 3].name} ${number}`));
}
if (query.has("games")) state.games.splice(Number(query.get("games")));
if (query.has("long") && state.games.length > 0) state.games[0].name = LONG;
if (query.get("home") === "long") gameNames.set(HARBOR, LONG);
state.running.push(...ids("running", "").map((userId) => running(userId, HARBOR)));
state.running.push(...(scenes[query.get("home") ?? ""]?.() ?? []));

let maximized = false;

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
    case "remove_account":
      return removeAccount((args as { userId: number }).userId);
    case "order_accounts":
      return orderAccounts((args as { userIds: number[] }).userIds);
    case "add_game":
      return addGame((args as { text: string }).text);
    case "remove_game":
      state.games = state.games.filter(({ placeId }) => placeId !== (args as { placeId: number }).placeId);
      state.revision += 1;
      return send();
    case "set_autostart":
      if (query.has("nostart")) await emit("notice", { text: "Couldn't save your changes." });
      else state.autostart = (args as { on: boolean }).on;
      return send();
    case "play":
      return play(args as { userIds: number[]; placeText: string });
    case "close_running":
      await pause(900);
      if (query.has("stuck")) return;
      state.running = state.running.filter(({ userId }) => userId !== (args as { userId: number }).userId);
      return send();
    case "rejoin":
      // Like Rust, it doesn't wait for them.
      return void rejoin(args as { userIds: number[]; sameServer: boolean });
    case "set_hidden": {
      const { userIds, hidden } = args as { userIds: number[]; hidden: boolean };
      for (const one of state.running) if (userIds.includes(one.userId)) one.hidden = hidden;
      return send();
    }
    case "make_friends":
      return makeFriends((args as { userIds: number[] }).userIds);
    case "stop_friends":
      stopped = true;
      return;
    case "friending":
      return friending();
    case "load":
      return load();
    case "details":
      return details((args as { userId: number }).userId);
    case "logs":
      return logs(args as { from: { at: number } | null; everything: boolean });
    case "toggle_maximize":
      maximized = !maximized;
      return emit("maximized", maximized);
    // A browser can't do these.
    case "minimize":
    case "close_window":
    case "start_dragging":
    case "open_transparency_settings":
      return;
    default:
      throw new Error(`The fake backend doesn't know ${command}`);
  }
}

const MB = 1024 * 1024;

/** Whether its Roblox is open. */
const isOpen = ({ phase }: Running) => phase !== "starting";

/** Goes up and down a little. A hidden one needs much less, like the real one. */
function usage({ userId, hidden }: Running): Usage {
  const wave = 1 + 0.2 * Math.sin(Date.now() / 5000 + userId);
  return {
    userId,
    cpu: (hidden ? 1.2 : 4.2) * wave,
    ram: Math.round((hidden ? 270 : 1100) * wave * MB),
    reserved: 1450 * MB,
    gpu: hidden ? 0 : 13 * wave,
    vram: (hidden ? 7 : 420) * MB,
  };
}

/** With place for 15 accounts. */
function load(): Load {
  const accounts = state.running.filter(isOpen).map(usage);
  return {
    accounts,
    totalCpu: accounts.reduce((sum, { cpu }) => sum + cpu, 0),
    totalRam: accounts.reduce((sum, { ram }) => sum + ram, 0),
    roomFor: Math.max(0, 15 - accounts.length),
  };
}

function details(userId: number): Details | null {
  const one = state.running.find((running) => running.userId === userId);
  return one && isOpen(one) ? { pid: 10_000 + userId * 4, window: { width: 816, height: 638 } } : null;
}

/** Everything once, and then a print every 3 seconds. */
function logs({ from, everything }: { from: { at: number } | null; everything: boolean }) {
  const line = (ago: number, kind: LogLine["kind"], text: string): LogLine => ({
    time: new Date(Date.now() - ago * 1000).toISOString(),
    kind,
    text,
  });
  const at = Math.floor(Date.now() / 3000);
  const progress = { log: "last.log", at };
  const news = (n: number) => line(0, everything ? "other" : "print", `${everything ? "[Output] " : ""}Wave ${n % 100} started`);
  if (from) return { progress, fresh: false, lines: from.at < at ? [news(at)] : [] };
  const lines = everything
    ? Array.from({ length: 200 }, (_, i) => line(200 - i, "other", `[Graphics] Vulkan frame ${i} presented`))
    : [
        line(724, "event", "Joining Harbor Tycoon"),
        line(719, "event", "Joined Harbor Tycoon"),
        line(718, "print", "Loading data for the player"),
        line(716, "print", "Data loaded in 0.42 s"),
        line(690, "warning", "DataStore request was added to queue. If request queue fills, further requests will be dropped."),
        line(402, "error", "ServerScriptService.Shop.Handler:41: attempt to index nil with 'Price'"),
        { time: null, kind: "error" as const, text: "Stack Begin" },
        { time: null, kind: "error" as const, text: "Script 'ServerScriptService.Shop.Handler', Line 41 - function buy" },
        { time: null, kind: "error" as const, text: "Stack End" },
        line(120, "event", "Kicked for idling"),
        line(96, "event", "Joining Harbor Tycoon"),
        line(91, "event", "Joined Harbor Tycoon"),
        line(60, "print", "Wave 12 started"),
      ];
  return { progress, fresh: true, lines };
}

let befriending: { userIds: number[]; began: number } | null = null;
let stopped = false;

/** Everybody gets a friend per second, and the second account is slowed down. */
function makeFriends(userIds: number[]): boolean {
  befriending = { userIds, began: Date.now() };
  stopped = false;
  void pause(2000).then(() =>
    emit("notice", { text: "Roblox is slowing TestPilot01 down. Retrying in 15s." }),
  );
  return true;
}

function friending() {
  if (!befriending) return { running: false, accounts: [] };
  const { userIds, began } = befriending;
  const others = userIds.length - 1;
  const seconds = (Date.now() - began) / 1000;
  const progress = (userId: number, i: number) => {
    const waits = i === 1 && seconds > 2 && seconds < 17;
    const friends = Math.min(others, Math.floor(waits ? 1 : seconds));
    return { userId, friends, others, waitMs: waits && !stopped ? (17 - seconds) * 1000 : null, problem: null };
  };
  const accounts = userIds.map(progress);
  return { running: !stopped && accounts.some(({ friends }) => friends < others), accounts };
}

const pause = (ms: number) => new Promise((done) => setTimeout(done, ms));

async function removeAccount(userId: number): Promise<void> {
  if (state.running.some((running) => running.userId === userId)) {
    const { displayName } = state.accounts.find((account) => account.userId === userId)!;
    return emit("notice", { text: `Close ${displayName} first.` });
  }
  state.accounts = state.accounts.filter((account) => account.userId !== userId);
  state.settings.selected = state.settings.selected.filter((id) => id !== userId);
  state.revision += 1;
  return send();
}

async function orderAccounts(userIds: number[]): Promise<void> {
  await pause(Number(query.get("late") ?? 0));
  if (query.has("fixed")) {
    await emit("notice", { text: "Couldn't save your changes." });
    return send();
  }
  const place = ({ userId }: Account) => (userIds.includes(userId) ? userIds.indexOf(userId) : userIds.length);
  state.accounts.sort((a, b) => place(a) - place(b));
  state.revision += 1;
  return send();
}

/** Finds every game but 404. */
async function addGame(text: string): Promise<boolean> {
  const placeId = placeIn(text);
  if (placeId === null) {
    await emit("notice", { text: "That's not a place ID or game link." });
    return false;
  }
  await pause(900);
  if (placeId === 404) {
    await emit("notice", { text: "This game doesn't exist." });
    return false;
  }
  if (!state.games.some((game) => game.placeId === placeId)) {
    state.games.push(game(placeId, gameNames.get(placeId) ?? `Game ${placeId}`));
  }
  state.revision += 1;
  await send();
  return true;
}

/** One after another, like Rust. */
async function open(started: Running[], gameId = server(Date.now() % 1e12)): Promise<void> {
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

async function rejoin({ userIds, sameServer }: { userIds: number[]; sameServer: boolean }): Promise<void> {
  for (const userId of userIds) {
    const one = state.running.find((running) => running.userId === userId);
    if (!one || one.placeId === null || one.phase === "starting" || one.phase === "joining") continue;
    const gameId = sameServer ? (one.gameId ?? undefined) : undefined;
    now(one, "starting");
    await send();
    await pause(900);
    await open([one], gameId);
  }
}

async function play({ userIds, placeText }: { userIds: number[]; placeText: string }): Promise<boolean> {
  const placeId = placeIn(placeText);
  if (placeId === null) {
    const empty = placeText.trim() === "";
    const text = empty ? "Pick a game or paste a place ID first." : "That's not a place ID or game link.";
    await emit("notice", { text });
    return false;
  }
  state.settings = { ...state.settings, selected: userIds, lastPlace: placeId };
  state.revision += 1;
  const started: Running[] = [];
  for (const userId of userIds) {
    const open = state.running.find((running) => running.userId === userId);
    if (open) {
      const { displayName } = state.accounts.find((account) => account.userId === userId)!;
      const text =
        ["failed", "kicked", "disconnected"].includes(open.phase)
          ? `Close ${displayName} first, then press Play again.`
          : `${displayName} is already running.`;
      await emit("notice", { text });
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
  // As if the mouse had opened it.
  (document.activeElement as HTMLElement).blur();
  if (query.has("login")) document.querySelector<HTMLElement>(".add")?.click();
  if (query.has("all") || query.has("ask")) document.querySelector<HTMLElement>(".rest")?.click();
  if (query.has("ask")) document.querySelector<HTMLElement>(".over li:nth-child(3) .quiet")?.click();
  if (query.has("logs")) {
    document.querySelector<HTMLElement>("#page-home li .more")?.click();
    setTimeout(() => {
      const entries = [...document.querySelectorAll<HTMLElement>("[role=menuitem]")];
      entries.find((entry) => entry.textContent === "Logs")?.click();
    }, 100);
  }
  if (query.get("busy")) {
    setTimeout(() => {
      state.lock = "held";
      void send();
    }, Number(query.get("busy")));
  }
  for (const text of query.getAll("notice")) void emit("notice", { text });
}
