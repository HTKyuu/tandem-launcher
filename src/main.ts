import { accountList } from "./account-list";
import { accountMenu } from "./account-menu";
import { takeSettings, watchSettings } from "./current-settings";
import { detailsPanel } from "./details";
import { h } from "./dom";
import { friendsPage } from "./friends";
import { gamesPage } from "./games";
import { homePage } from "./home";
import { watchKeys } from "./keys";
import { logsPanel } from "./logs";
import { closeNotices, notices, showNotice } from "./notices";
import { performancePage } from "./performance";
import { playBar } from "./playbar";
import { setWindowSeen } from "./seen";
import { settingsPage } from "./settings";
import { watchMaximized, watchNotices, watchSeen, watchState, windowReady, type Snapshot } from "./state";
import { shownAccounts } from "./streamer";
import { tabs, type Tab } from "./tabs";
import { showTheme, showTransparency, startTheme } from "./theme";
import { titleBar } from "./titlebar";

startTheme();
watchKeys();
// Otherwise the one of a browser comes, with entries like "Refresh" and "Print".
document.addEventListener("contextmenu", (event) => event.preventDefault());
/** The last one from Rust, null while its settings are being taken. */
let latest: Snapshot | null = null;
let hidesNames = false;
watchSettings(({ theme, style, transparency, streamerMode }) => {
  showTheme(theme, style);
  showTransparency(transparency);
  const isNew = streamerMode !== hidesNames;
  hidesNames = streamerMode;
  if (isNew && streamerMode) closeNotices();
  if (isNew && latest) draw(latest);
});

let opened: Tab = "home";
const openDetails = (userId: number) => details.open(userId);
const home = homePage({ details: openDetails, logs: (userId) => logs.open(userId) });
const performance = performancePage(openDetails);
const friends = friendsPage();
// Where it was opened.
const focusOn = (userId: number) => (opened === "performance" ? performance : home).focusOn(userId);
const details = detailsPanel({ actions: home.actions, focusOn });
const logs = logsPanel(focusOn);
const closePanels = () => {
  details.close();
  logs.close();
};
const { nav, panels, open } = tabs((tab) => {
  if (tab !== opened) closePanels();
  opened = tab;
  home.setVisible(tab === "home");
  friends.setVisible(tab === "friends");
  performance.setVisible(tab === "performance");
});
const games = gamesPage((placeId) => bar.choosePlace(placeId));
const settings = settingsPage();
panels.home.append(home.element);
panels.games.append(games.element);
panels.friends.append(friends.element);
panels.performance.append(performance.element);
panels.settings.append(settings.element);
const main = h("main", {}, ...Object.values(panels));
const all = accountList(
  () => [nav, main, bar.element],
  () => accounts.focusBack(),
);
const openAll = () => {
  closePanels();
  all.open();
};
const accounts = accountMenu({
  open: openAll,
  close: all.close,
  toggle: () => (all.isOpen() ? all.close() : openAll()),
});
const top = titleBar(accounts.element);
const bar = playBar(() => open("home"), games.setChosen);

document.body.append(
  top.element,
  nav,
  main,
  bar.element,
  details.element,
  logs.element,
  all.element,
  notices,
);

function show(state: Snapshot): void {
  latest = null;
  takeSettings(state.settings);
  latest = state;
  draw(state);
}

function draw(real: Snapshot): void {
  const state = { ...real, accounts: shownAccounts(real.accounts) };
  accounts.show(state.accounts);
  all.show(state.accounts);
  bar.show(state);
  home.show(state);
  details.show(state);
  logs.show(state, state.settings.streamerMode);
  games.show(state);
  friends.show(state);
  performance.show(state);
  settings.show(state);
}

async function start(): Promise<void> {
  // Without Rust, in a browser: invented data. The build leaves this out.
  if (import.meta.env.DEV && !("__TAURI_INTERNALS__" in window)) {
    (await import("./dev/fake-backend")).install();
  }
  try {
    await watchMaximized(top.showMaximized);
    await watchSeen(setWindowSeen);
    await watchNotices(showNotice);
    await watchState(show);
  } catch (error) {
    console.error(error);
    showNotice("Something went wrong. Restart Tandem Launcher.");
  }
  // The hidden window draws too. Were it not so, Rust would show it anyway.
  await document.fonts.ready;
  await nextFrame();
  await nextFrame();
  await windowReady();
}

const nextFrame = () => new Promise((done) => requestAnimationFrame(done));

start().catch(console.error);
