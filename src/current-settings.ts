import { saveSettings, type Settings } from "./state";

// The page's own settings. Every save sends all of them, so if a change started
// from older ones, it would undo what was changed since.
let settings: Settings | null = null;
let saves = 0;
const watchers: ((settings: Settings) => void)[] = [];

/** Calls `show` with the settings now, if they are known, and after every change. */
export function watchSettings(show: (settings: Settings) => void): void {
  watchers.push(show);
  if (settings) show(settings);
}

/** Changes the settings at once and saves them. All changes go through here. */
export async function changeSettings(change: Partial<Omit<Settings, "lastPlace">>): Promise<void> {
  if (!settings) return;
  set({ ...settings, ...change });
  saves += 1;
  try {
    await saveSettings(settings);
  } catch (error) {
    console.error(error);
  } finally {
    saves -= 1;
  }
}

/** For the settings in a state from Rust. During a save they can still be the
 * older ones. Only `lastPlace` is never ours. */
export function takeSettings(saved: Settings): void {
  set(settings && saves > 0 ? { ...settings, lastPlace: saved.lastPlace } : saved);
}

function set(now: Settings): void {
  settings = now;
  for (const show of watchers) show(now);
}
