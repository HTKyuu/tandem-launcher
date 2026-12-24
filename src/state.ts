// What the Rust side sends and accepts. The types are the same as in
// src-tauri/src/model.rs, src-tauri/src/commands/snapshot.rs and
// src-tauri/src/commands/usage.rs.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export type Account = {
  userId: number;
  name: string;
  displayName: string;
  avatarUrl: string | null;
  needsLogin: boolean;
};

export type Game = {
  placeId: number;
  universeId: number;
  name: string;
  iconUrl: string | null;
};

export type Settings = {
  theme: "system" | "dark" | "light";
  /** "tone" is Graphite in the dark theme and Silver in the light one. */
  style: "plain" | "tone";
  sameServer: boolean;
  playersOpen: boolean;
  /** User ids of the accounts chosen for the next start. */
  selected: number[];
  /** What `play` was last asked for. Saving the settings leaves it as it is. */
  lastPlace: number | null;
  /** Which Roblox windows accounts get that are started from now on. The main
   * account is the first one in `Snapshot.accounts`. */
  windows: "hideAll" | "onlyMain" | "showAll";
  /** Of the launcher's own window, 0 to 100. */
  transparency: number;
  /** Whether accounts start with the lowest graphics Roblox allows. */
  potatoGraphics: boolean;
  /** Whether an account joins again after an idle kick or a lost connection. */
  rejoin: boolean;
  /** Frames per second of accounts that start hidden. */
  fpsCap: 15 | 30 | 60;
  /** How many MB of RAM each hidden account may have, 100 to 500. null is no limit. */
  ramLimit: number | null;
  /** Whether only the first letter of names is shown, see streamer.ts. */
  streamerMode: boolean;
  /** Whether the logs of accounts can be opened. */
  developerMode: boolean;
};

export type Running = {
  userId: number;
  placeId: number | null;
  /** When it failed: the server it couldn't join. null if its log never said that
   * it joins, so it may be in the game all the same. When it was kicked or
   * disconnected: the server it was in. */
  gameId: string | null;
  gameName: string | null;
  /** "kicked" is for idling only. Its Roblox may be gone if it couldn't rejoin. */
  phase: "starting" | "joining" | "inGame" | "inApp" | "failed" | "kicked" | "disconnected";
  /** What to show when it failed. When it was kicked or disconnected: the reason in
   * Roblox's words, or null if there is none. */
  message: string | null;
  sinceMs: number;
  /** Whether its window is to be hidden, also while it isn't open yet. */
  hidden: boolean;
};

export type Snapshot = {
  /** In the person's order, see `orderAccounts`. */
  accounts: Account[];
  games: Game[];
  settings: Settings;
  autostart: boolean;
  /** Whether "Transparency effects" is on in Windows. Without it nothing is blurred. */
  windowsTransparency: boolean;
  lock: "held" | "busy";
  running: Running[];
};

/** What an account's Roblox uses. `cpu` and `gpu` in percent of the whole computer,
 * averages since the last reading. The rest in bytes. */
export type Usage = {
  userId: number;
  cpu: number;
  /** Without what it shares with other programs, like "Memory" in Task Manager. */
  ram: number;
  /** What Windows keeps free for it, in RAM or in the swap file. */
  reserved: number;
  /** null if Windows can't tell, like `vram`. */
  gpu: number | null;
  vram: number | null;
};

export type Load = {
  /** The running accounts whose Roblox is open. One that was just opened can be
   * missing for a second. */
  accounts: Usage[];
  totalCpu: number;
  totalRam: number;
  /** How many more accounts fit. */
  roomFor: number;
};

export type Details = {
  /** The process id of its Roblox. */
  pid: number;
  /** In pixels, also while it is hidden or minimized. null if it has none yet. */
  window: { width: number; height: number } | null;
};

/** `revision` grows with everything Rust saves. States and the answers of commands
 * can overtake each other; it tells which settings and accounts are newer. */
type Revised = { revision: number };

/** Gives back what it is called with, or what it already knows if that is newer. */
function newest<Value>() {
  let known: { value: Value; revision: number } | null = null;
  return (value: Value, revision: number): Value => {
    if (!known || revision >= known.revision) known = { value, revision };
    return known.value;
  };
}
const newestSettings = newest<Settings>();
const newestAccounts = newest<Account[]>();

/** Calls `show` with the state now and after every change. Its settings and
 * accounts are never older than those that came before. */
export async function watchState(show: (state: Snapshot) => void): Promise<void> {
  const take = ({ revision, ...state }: Snapshot & Revised) =>
    show({
      ...state,
      settings: newestSettings(state.settings, revision),
      accounts: newestAccounts(state.accounts, revision),
    });
  let heard = false;
  await listen<Snapshot & Revised>("state", (event) => {
    heard = true;
    take(event.payload);
  });
  const now = await invoke<Snapshot & Revised>("get_state");
  // Whatever changes after this answer also comes as an event, so an event that
  // was faster must not be replaced by it.
  if (!heard) take(now);
}

/** Calls `show` with every notice. Notices wait until `watchState` is called,
 * so call this one first. */
export async function watchNotices(show: (text: string) => void): Promise<void> {
  await listen<{ text: string }>("notice", (event) => show(event.payload.text));
}

/** Calls `show` whenever the window was maximized or is no longer, no matter how.
 * At first it isn't. */
export async function watchMaximized(show: (maximized: boolean) => void): Promise<void> {
  await listen<boolean>("maximized", (event) => show(event.payload));
}

/** Calls `show` whenever the window can be seen or no longer: the page doesn't
 * notice when it is in the tray or minimized. At first it can. */
export async function watchSeen(show: (seen: boolean) => void): Promise<void> {
  await listen<boolean>("seen", (event) => show(event.payload));
}

/** Shows the window, which is hidden until the page has drawn its first state.
 * Rust shows it after 3 seconds anyway. */
export const windowReady = () => invoke<void>("window_ready");

// What doesn't work comes as a notice, and the command still returns normally.

/** Opens the login window, also to log in again. Returns once it is closed. */
export const addAccount = () => invoke<void>("add_account");

/** Refused with a notice while the account is running. */
export const removeAccount = (userId: number) => invoke<void>("remove_account", { userId });

/** Accounts that aren't in `userIds` stay in their order at the end. Returns all as
 * they are saved afterwards: in the old order if that failed. */
export async function orderAccounts(userIds: number[]): Promise<Account[]> {
  await invoke("order_accounts", { userIds });
  const { accounts, revision } = await invoke<Snapshot & Revised>("get_state");
  return newestAccounts(accounts, revision);
}

/** Takes a place id or a link. False if the game wasn't saved. */
export const addGame = (text: string) => invoke<boolean>("add_game", { text });

export const removeGame = (placeId: number) => invoke<void>("remove_game", { placeId });

/** Only for `changeSettings` in current-settings.ts, which everything else has to
 * use. Saves all but `lastPlace` and returns what is saved afterwards: the old
 * settings if that failed, and never accounts that are gone. */
export async function saveSettings(settings: Settings): Promise<Settings> {
  const saved = await invoke<{ settings: Settings } & Revised>("save_settings", { settings });
  return newestSettings(saved.settings, saved.revision);
}

export const setAutostart = (on: boolean) => invoke<void>("set_autostart", { on });

/** Starts the accounts. Returns once they are listed in `running`, not once they
 * are open. False if nothing was started, because the text is no place or Roblox
 * was open before. */
export const play = (userIds: number[], placeText: string) =>
  invoke<boolean>("play", { userIds, placeText });

/** Closes the account's Roblox or cancels its start. Can take a few seconds. */
export const closeRunning = (userId: number) => invoke<void>("close_running", { userId });

/** Closes running accounts and starts them again one after another: in the same
 * server, or in the same place on any server. Without a `gameId` it is always any.
 * Returns at once, and each stays as it is until its turn. Nothing happens to those
 * that start or join, are being closed or wait for their turn already. */
export const rejoin = (userIds: number[], sameServer: boolean) =>
  invoke<void>("rejoin", { userIds, sameServer });

/** Hides the windows of running accounts or shows them again. Returns at once. */
export const setHidden = (userIds: number[], hidden: boolean) =>
  invoke<void>("set_hidden", { userIds, hidden });

/** What the running accounts use. Measures at most once per second and only when
 * asked, so ask once per second and only while somebody sees it. The first answer
 * can take half a second. */
export const load = () => invoke<Load>("load");

/** null if the account's Roblox isn't open. */
export const details = (userId: number) => invoke<Details | null>("details", { userId });

export type LogLine = {
  /** null if it goes on from the line before. */
  time: string | null;
  /** "other" only when everything is asked for. */
  kind: "event" | "print" | "warning" | "error" | "other";
  text: string;
};

/** Only Rust knows what is in there. */
export type LogProgress = { log: string };

/** What an account's Roblox has written down since `from`: what happened in the
 * game and what the game printed, or everything. `fresh` lines take the place of
 * those before. null without a log, and without developer mode. */
export const logs = (userId: number, from: LogProgress | null, everything: boolean) =>
  invoke<{ progress: LogProgress; fresh: boolean; lines: LogLine[] } | null>("logs", { userId, from, everything });

/** How the accounts get on that are made friends with each other. */
export type FriendProgress = {
  userId: number;
  /** With so many of the `others` it is friends. */
  friends: number;
  others: number;
  /** So long until its next request, if Roblox slowed it down. */
  waitMs: number | null;
  /** Why it doesn't go on. */
  problem: "loginExpired" | "humanCheck" | "limited" | null;
};

/** Makes these accounts friends with each other. Returns at once. False if it is
 * still busy with others. What becomes of it comes as notices and in `friending`. */
export const makeFriends = (userIds: number[]) => invoke<boolean>("make_friends", { userIds });

export const stopFriends = () => invoke<void>("stop_friends");

/** Also how it ended, until the next one starts. */
export const friending = () => invoke<{ running: boolean; accounts: FriendProgress[] }>("friending");

export const minimize = () => invoke<void>("minimize");

export const toggleMaximize = () => invoke<void>("toggle_maximize");

/** The same as Alt+F4: the app goes on in the tray while Roblox runs. */
export const closeWindow = () => invoke<void>("close_window");

/** Moves the window with the mouse until its button is let go. Call it when the
 * button goes down. */
export const startDragging = () => invoke<void>("start_dragging");

/** Opens the page of Windows' settings with "Transparency effects". */
export const openTransparencySettings = () => invoke<void>("open_transparency_settings");
