// What the Rust side sends and accepts. The types are the same as in
// src-tauri/src/model.rs and src-tauri/src/commands/snapshot.rs.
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
  useFishstrap: boolean;
  playersOpen: boolean;
  /** User ids of the accounts chosen for the next start. */
  selected: number[];
  /** What `play` was last asked for. `saveSettings` leaves it as it is. */
  lastPlace: number | null;
};

export type Running = {
  userId: number;
  placeId: number | null;
  gameId: string | null;
  gameName: string | null;
  phase: "starting" | "joining" | "inGame" | "inApp" | "failed";
  /** What to show when it failed. */
  message: string | null;
  sinceMs: number;
};

export type Snapshot = {
  accounts: Account[];
  games: Game[];
  settings: Settings;
  autostart: boolean;
  fishstrapInstalled: boolean;
  lock: "held" | "busy";
  running: Running[];
};

/** Calls `show` with the state now and after every change. */
export async function watchState(show: (state: Snapshot) => void): Promise<void> {
  let heard = false;
  await listen<Snapshot>("state", (event) => {
    heard = true;
    show(event.payload);
  });
  const now = await invoke<Snapshot>("get_state");
  // Whatever changes after this answer also comes as an event, so an event that
  // was faster must not be replaced by it.
  if (!heard) show(now);
}

/** Calls `show` with every notice. Notices wait until `watchState` is called,
 * so call this one first. */
export async function watchNotices(show: (text: string) => void): Promise<void> {
  await listen<{ text: string }>("notice", (event) => show(event.payload.text));
}

/** Shows the window, which is hidden until the page has drawn its first state.
 * Rust shows it after 3 seconds anyway. */
export const windowReady = () => invoke<void>("window_ready");

// What doesn't work comes as a notice, and the command still returns normally.

/** Opens the login window, also to log in again. Returns once it is closed. */
export const addAccount = () => invoke<void>("add_account");

/** Refused with a notice while the account is running. */
export const removeAccount = (userId: number) => invoke<void>("remove_account", { userId });

/** Takes a place id or a link. False if the game wasn't saved. */
export const addGame = (text: string) => invoke<boolean>("add_game", { text });

export const removeGame = (placeId: number) => invoke<void>("remove_game", { placeId });

let lastSave: Promise<void> = Promise.resolve();

/**
 * Saves the whole object except `lastPlace`, which only `play` changes.
 *
 * The page keeps its own current settings and changes those, because a `state`
 * that arrives during a save can still have the older ones. One save is sent at
 * a time, in the order of the calls: Rust can't tell in which order two came.
 */
export function saveSettings(settings: Settings): Promise<void> {
  const send = () => invoke<void>("save_settings", { settings });
  lastSave = lastSave.then(send, send);
  return lastSave;
}

export const setAutostart = (on: boolean) => invoke<void>("set_autostart", { on });

/** Starts the accounts, without a text only the Roblox app. Returns once they
 * are listed in `running`, not once they are open. */
export const play = (userIds: number[], placeText: string) =>
  invoke<void>("play", { userIds, placeText });

/** Closes the account's Roblox or cancels its start. Can take a few seconds. */
export const closeRunning = (userId: number) => invoke<void>("close_running", { userId });
