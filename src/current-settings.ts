import { saveSettings, type Settings } from "./state";

/** `lastPlace` is what `play` was last asked for, so only Rust changes it. */
type Change = Partial<Omit<Settings, "lastPlace">>;

/** What Rust has saved, as far as the page knows. */
let saved: Settings | null = null;
/** What the person changed since, oldest first, until Rust has answered. They go
 * on top of whatever comes from Rust, so nothing from there undoes them. */
let changes: Change[] = [];
let lastSave: Promise<void> = Promise.resolve();

let shown: Settings | null = null;
const watchers: ((settings: Settings) => void)[] = [];

/** Calls `show` with the settings now, if they are known, and after every change. */
export function watchSettings(show: (settings: Settings) => void): void {
  watchers.push(show);
  if (shown) show(shown);
}

/** Changes the settings at once and saves them. All changes go through here.
 * If they can't be saved, a notice says so and they go back. */
export function changeSettings(change: Change): Promise<void> {
  if (!saved) return Promise.resolve();
  changes.push(change);
  update();
  // One at a time: Rust can't tell in which order two came.
  const isFree = changes.length === 1;
  lastSave = isFree ? save(change) : lastSave.then(() => save(change));
  return lastSave;
}

/** For the settings in a state from Rust. */
export function takeSettings(settings: Settings): void {
  saved = settings;
  update();
}

async function save(change: Change): Promise<void> {
  try {
    saved = await saveSettings({ ...saved!, ...change });
  } catch (error) {
    console.error(error);
  }
  changes = changes.filter((other) => other !== change);
  update();
}

function update(): void {
  const now = Object.assign({}, saved, ...changes) as Settings;
  // States come often, and mostly for something else.
  if (JSON.stringify(now) === JSON.stringify(shown)) return;
  shown = now;
  for (const show of watchers) show(now);
}
