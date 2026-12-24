import { segments } from "./choice";
import { changeSettings, trySettings, watchSettings } from "./current-settings";
import { h } from "./dom";
import { setText } from "./home";
import { slider } from "./slider";
import { openTransparencySettings, setAutostart, type Settings, type Snapshot } from "./state";
import { watchLight } from "./theme";

/** The state with the new autostart comes within this time after the answer. */
const REPORTED_MS = 500;

/** So often Rust hears of a slider that moves, at most. */
const TELL_MS = 100;

/** Empty until the first state. */
export function settingsPage() {
  let state: Snapshot | null = null;
  let settings: Settings | null = null;

  const theme = choice<Settings["theme"]>(
    "Theme",
    { system: "System default", dark: "Dark", light: "Light" },
    (theme) => void changeSettings({ theme }),
  );
  const style = choice<Settings["style"]>(
    "Style",
    { plain: "Plain", tone: "" },
    (style) => void changeSettings({ style }),
  );
  watchLight((isLight) => {
    setText(style.button("tone"), isLight ? "Silver" : "Graphite");
  });

  const transparency = transparencySlider();
  const windows = choice<Settings["windows"]>(
    "Roblox windows",
    { hideAll: "Hide all", onlyMain: "Only first shown", showAll: "Show all" },
    (windows) => void changeSettings({ windows }),
  );
  const fpsCap = choice<`${Settings["fpsCap"]}`>(
    "FPS cap",
    { 15: "15", 30: "30", 60: "60" },
    (fps) => void changeSettings({ fpsCap: Number(fps) as Settings["fpsCap"] }),
    HIDDEN_ONLY,
  );
  const ramLimit = ramSlider();

  const sameServer = onOff(
    "Same server",
    (sameServer) => void changeSettings({ sameServer }),
    "For accounts started together",
  );
  const rejoin = onOff("Auto rejoin", (rejoin) => void changeSettings({ rejoin }));
  const potatoGraphics = onOff(
    "Potato graphics",
    (potatoGraphics) => void changeSettings({ potatoGraphics }),
    "Lowest quality",
  );
  const autostart = onOff("Start with Windows", switchAutostart);
  const streamerMode = onOff("Streamer mode", (streamerMode) => void changeSettings({ streamerMode }), "Hides names");
  const developerMode = onOff("Developer mode", (developerMode) => void changeSettings({ developerMode }), "Shows logs");

  const element = h("div");
  const parts = categories({
    General: [autostart.element, sameServer.element, streamerMode.element, developerMode.element],
    Look: [theme.element, style.element, transparency.element],
    Roblox: [windows.element, rejoin.element],
    Performance: [potatoGraphics.element, fpsCap.element, ramLimit.element],
  });

  /** What the person chose, until Rust reports what became of it. */
  let wantsAutostart: boolean | null = null;
  let switching = 0;
  let lastSwitch: Promise<void> = Promise.resolve();
  let reported = 0;

  function switchAutostart(on: boolean): void {
    wantsAutostart = on;
    clearTimeout(reported);
    switching += 1;
    draw();
    // One at a time, or the first one could be done last.
    lastSwitch = lastSwitch
      .then(() => setAutostart(on))
      .catch(console.error)
      .then(() => {
        switching -= 1;
        // The state may have been here already, then none comes after it.
        if (switching === 0) reported = window.setTimeout(showReported, REPORTED_MS);
      });
  }

  function showReported(): void {
    clearTimeout(reported);
    wantsAutostart = null;
    draw();
  }

  function draw(): void {
    if (!state || !settings) return;
    const { windowsTransparency } = state;
    theme.show(settings.theme);
    style.show(settings.style);
    transparency.show(settings.transparency, windowsTransparency);
    windows.show(settings.windows);
    fpsCap.show(`${settings.fpsCap}`);
    ramLimit.show(settings.ramLimit);
    sameServer.show(settings.sameServer);
    potatoGraphics.show(settings.potatoGraphics);
    rejoin.show(settings.rejoin);
    streamerMode.show(settings.streamerMode);
    developerMode.show(settings.developerMode);
    autostart.show(wantsAutostart ?? state.autostart);
  }

  watchSettings((now) => {
    settings = now;
    draw();
  });

  /** Call it after `takeSettings`. */
  function show(now: Snapshot): void {
    state = now;
    // One from before the switch says nothing about it.
    if (wantsAutostart !== null && switching === 0) showReported();
    else draw();
    // Only now, so that nothing moves into its first place.
    if (!element.hasChildNodes()) element.append(...parts);
  }

  return { element, show };
}

let lastId = 0;

/** The name of a setting and maybe a line below it, with ids for screen readers. */
function setting(name: string, line = "") {
  const id = `setting-${++lastId}`;
  const below = line === "" ? null : h("p", { id: `${id}-line` }, line);
  return {
    text: h("div", { class: "t" }, h("b", { id }, name), below),
    labels: { "aria-labelledby": id, "aria-describedby": below?.id ?? null },
  };
}

/** One below the other, each with its name on top. */
const categories = (all: Record<string, HTMLElement[]>) =>
  Object.entries(all).map(([name, rows]) => h("section", { class: "cat" }, h("h2", {}, name), ...rows));

/** Below what does nothing for accounts that are shown. */
const HIDDEN_ONLY = "Hidden only";

/** The step after the last limit. */
const NO_LIMIT = 550;

function ramSlider() {
  const { text, labels } = setting("RAM limit", HIDDEN_ONLY);
  const { element: control, thumb, show } = slider(
    labels["aria-labelledby"],
    (mb) => trySettings({ ramLimit: limit(mb) }),
    (mb) => void changeSettings({ ramLimit: limit(mb) }),
    {
      min: 100,
      max: NO_LIMIT,
      step: 50,
      page: 100,
      text: (mb) => (mb === NO_LIMIT ? "Off" : `${mb} MB`),
    },
  );
  thumb.setAttribute("aria-describedby", labels["aria-describedby"]!);
  return {
    element: h("div", { class: "li" }, text, control),
    show: (limit: number | null) => show(limit ?? NO_LIMIT),
  };
}

const limit = (mb: number) => (mb === NO_LIMIT ? null : mb);

/** The page follows every step at once. */
function transparencySlider() {
  const id = `setting-${++lastId}`;
  const { element: control, thumb, show: showValue } = slider(id, move, letGo);
  const line = h("p", { id: `${id}-line` }, "Transparency effects are off in Windows");
  const button = h(
    "button",
    { type: "button", class: "btn", onclick: () => void openTransparencySettings().catch(console.error) },
    "Open settings",
  );
  const note = h("div", { class: "note", hidden: true }, line, button);
  const element = h("div", { class: "li" }, h("b", { id, class: "t" }, "Transparency"), control, note);

  let now = 0;
  /** What Rust knows while the slider moves, otherwise null. */
  let told: number | null = null;
  let waiting = 0;

  function move(transparency: number): void {
    told ??= now;
    trySettings({ transparency });
    tellRust();
  }

  /** Every time Rust writes a file, so it only hears of steps that change the
   * window itself. */
  function tellRust(): void {
    if (told === null || waiting || behindPage(now) === behindPage(told)) return;
    told = now;
    void changeSettings({ transparency: now });
    // Still only on trial: if this can't be saved, the thumb stays where it is.
    trySettings({ transparency: now });
    waiting = window.setTimeout(() => {
      waiting = 0;
      tellRust();
    }, TELL_MS);
  }

  function letGo(transparency: number): void {
    told = null;
    void changeSettings({ transparency });
  }

  function show(transparency: number, windowsTransparency: boolean): void {
    now = transparency;
    showValue(transparency);
    const lacksBlur = behindPage(transparency) === "glass" && !windowsTransparency;
    // The button is about to go.
    if (!lacksBlur && note.contains(document.activeElement)) thumb.focus();
    note.hidden = !lacksBlur;
    if (lacksBlur) thumb.setAttribute("aria-describedby", line.id);
    else thumb.removeAttribute("aria-describedby");
  }

  return { element, show };
}

/** What Rust puts behind the page: see `dress` in window.rs. */
const behindPage = (transparency: number) =>
  transparency === 0 ? "color" : transparency === 100 ? "nothing" : "glass";

/** One of a few. */
function choice<Value extends string>(
  name: string,
  options: Record<Value, string>,
  choose: (value: Value) => void,
  line = "",
) {
  const { text, labels } = setting(name, line);
  const { element: control, show, button } = segments(labels, options, choose);
  return { element: h("div", { class: "li" }, text, control), show, button };
}

function onOff(name: string, change: (on: boolean) => void, line = "") {
  const options = { on: "On", off: "Off" };
  const { element, show } = choice(name, options, (value) => change(value === "on"), line);
  return { element, show: (on: boolean) => show(on ? "on" : "off") };
}
