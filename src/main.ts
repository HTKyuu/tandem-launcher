import { accountMenu } from "./account-menu";
import { takeSettings, watchSettings } from "./current-settings";
import { detailsPanel } from "./details";
import { h } from "./dom";
import { friendsPage } from "./friends";
import { gamesPage } from "./games";
import { homePage } from "./home";
import { watchKeys } from "./keys";
import { notices, showNotice } from "./notices";
import { performancePage } from "./performance";
import { playBar } from "./playbar";
import { setWindowSeen } from "./seen";
import { settingsPage } from "./settings";
import { watchMaximized, watchNotices, watchSeen, watchState, windowReady, type Snapshot } from "./state";
import { tabs, type Tab } from "./tabs";
import { showTheme, showTransparency, startTheme } from "./theme";
import { titleBar } from "./titlebar";

startTheme();
watchKeys();
// Otherwise the one of a browser comes, with entries like "Refresh" and "Print".
document.addEventListener("contextmenu", (event) => event.preventDefault());
watchSettings(({ theme, style, transparency }) => {
  showTheme(theme, style);
  showTransparency(transparency);
});

let opened: Tab = "home";
const openDetails = (userId: number) => details.open(userId);
const home = homePage(openDetails);
const performance = performancePage(openDetails);
const friends = friendsPage();
const details = detailsPanel({
  actions: home.actions,
  // Where it was opened.
  focusOn: (userId) => (opened === "performance" ? performance : home).focusOn(userId),
});
const { nav, panels, open } = tabs((tab) => {
  if (tab !== opened) details.close();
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
const accounts = accountMenu();
const top = titleBar(accounts.element);
const bar = playBar(() => open("home"), games.setChosen);

document.body.append(
  top.element,
  nav,
  h("main", {}, ...Object.values(panels)),
  bar.element,
  details.element,
  notices,
);

function show(state: Snapshot): void {
  takeSettings(state.settings);
  accounts.show(state.accounts);
  bar.show(state);
  home.show(state);
  details.show(state);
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
