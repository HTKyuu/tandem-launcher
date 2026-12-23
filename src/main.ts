import { accountMenu } from "./account-menu";
import { takeSettings, watchSettings } from "./current-settings";
import { h } from "./dom";
import { icon } from "./icons";
import { notices, showNotice } from "./notices";
import { playBar } from "./playbar";
import { watchNotices, watchState, windowReady, type Snapshot } from "./state";
import { tabs } from "./tabs";
import { showTheme, startTheme } from "./theme";

startTheme();
watchSettings(({ theme, style }) => showTheme(theme, style));

const { nav, panels } = tabs();
const accounts = accountMenu();
const bar = playBar();

document.body.append(
  h("header", { class: "top" }, h("h1", {}, icon("logo"), "Tandem Launcher"), accounts.element),
  nav,
  h("main", {}, ...Object.values(panels)),
  bar.element,
  notices,
);

function show(state: Snapshot): void {
  takeSettings(state.settings);
  accounts.show(state.accounts);
  bar.show(state);
}

async function start(): Promise<void> {
  // Without Rust, in a browser: invented data. The build leaves this out.
  if (import.meta.env.DEV && !("__TAURI_INTERNALS__" in window)) {
    (await import("./dev/fake-backend")).install();
  }
  try {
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
