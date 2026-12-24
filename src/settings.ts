import { MOST_ACCOUNTS } from "./account-menu";
import { changeSettings, trySettings, watchSettings } from "./current-settings";
import { avatar, h } from "./dom";
import { setText } from "./home";
import { addAccountButton, openLogin, watchLogin } from "./login";
import { rowList } from "./rows";
import { slider } from "./slider";
import {
  openTransparencySettings,
  removeAccount,
  setAutostart,
  type Account,
  type Settings,
  type Snapshot,
} from "./state";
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
    style.setLabel("tone", isLight ? "Silver" : "Graphite");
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
  );
  const ramLimit = ramSlider();

  const sameServer = onOff(
    "Same server",
    (sameServer) => void changeSettings({ sameServer }),
    "For accounts started together",
  );
  const rejoin = onOff("Rejoin after an idle kick", (rejoin) => void changeSettings({ rejoin }));
  const autostart = onOff("Start with Windows", switchAutostart);

  const count = h("span", { class: "num" });
  const add = addAccountButton();
  const accounts = accountList(add);

  const element = h("div");
  const parts = categories({
    General: [autostart.element, sameServer.element],
    Look: [theme.element, style.element, transparency.element],
    Roblox: [windows.element, rejoin.element],
    Performance: [h("h3", { class: "sub" }, "Hidden accounts"), fpsCap.element, ramLimit.element],
    Accounts: [h("div", { class: "hd" }, h("h3", {}, "Accounts"), count, add), accounts.element],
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
    rejoin.show(settings.rejoin);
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
    setText(count, `${now.accounts.length}/${MOST_ACCOUNTS}`);
    accounts.show(now.accounts);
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

/** A bar to choose one of them, and below it what belongs to the chosen one. */
function categories(all: Record<string, HTMLElement[]>): HTMLElement[] {
  const names = Object.keys(all);
  const id = (name: string) => `settings-${name.toLowerCase()}`;
  const buttons = names.map((name) =>
    h(
      "button",
      { type: "button", role: "tab", id: `tab-${id(name)}`, "aria-controls": id(name), onclick: () => open(name) },
      name,
    ),
  );
  const panels = names.map((name) =>
    h("div", { class: "cat", role: "tabpanel", id: id(name), "aria-labelledby": `tab-${id(name)}` }, ...all[name]),
  );
  const bar = h("div", { class: "seg", role: "tablist", "aria-label": "Settings", onkeydown }, ...buttons);

  function open(name: string): void {
    names.forEach((other, i) => {
      buttons[i].setAttribute("aria-selected", String(other === name));
      buttons[i].tabIndex = other === name ? 0 : -1;
      panels[i].hidden = other !== name;
    });
  }

  function onkeydown(event: KeyboardEvent): void {
    const now = buttons.findIndex((button) => button === event.target);
    const next = {
      ArrowRight: (now + 1) % names.length,
      ArrowLeft: (now + names.length - 1) % names.length,
      Home: 0,
      End: names.length - 1,
    }[event.key];
    if (next === undefined) return;
    event.preventDefault();
    open(names[next]);
    buttons[next].focus();
  }

  open(names[0]);
  return [h("div", { class: "hd" }, h("h2", {}, "Settings"), bar), ...panels];
}

/** The step after the last limit. */
const NO_LIMIT = 550;

function ramSlider() {
  const { text, labels } = setting("RAM limit");
  const { element: control, show } = slider(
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

/** One of a few, as buttons next to each other. The arrow keys choose too. */
function choice<Value extends string>(
  name: string,
  options: Record<Value, string>,
  choose: (value: Value) => void,
) {
  const { text, labels } = setting(name);
  const values = Object.keys(options) as Value[];
  const buttons = values.map((value) =>
    h("button", { type: "button", role: "radio", onclick: () => choose(value) }, options[value]),
  );
  const group = h("div", { class: "seg", role: "radiogroup", ...labels, onkeydown }, ...buttons);
  const element = h("div", { class: "li" }, text, group);

  function onkeydown(event: KeyboardEvent): void {
    const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[event.key];
    if (step === undefined) return;
    event.preventDefault();
    const now = buttons.findIndex((button) => button === event.target);
    const next = (now + step + values.length) % values.length;
    choose(values[next]);
    buttons[next].focus();
  }

  function show(chosen: Value): void {
    buttons.forEach((button, i) => {
      button.setAttribute("aria-checked", String(values[i] === chosen));
      button.tabIndex = values[i] === chosen ? 0 : -1;
    });
  }

  return {
    element,
    show,
    setLabel: (value: Value, label: string) => setText(buttons[values.indexOf(value)], label),
  };
}

/** A switch. A click anywhere in its row counts. */
function onOff(name: string, change: (on: boolean) => void, line = "") {
  const { text, labels } = setting(name, line);
  const button = h("button", { type: "button", class: "tg", role: "switch", ...labels });
  const element = h("div", { class: "li switch", onclick }, text, button);
  let isOn = false;

  function onclick(event: MouseEvent): void {
    // Enter and Space also click, but without a click count.
    button.toggleAttribute("data-instant", event.detail === 0);
    change(!isOn);
  }

  function show(on: boolean): void {
    isOn = on;
    button.setAttribute("aria-checked", String(on));
  }

  return { element, show };
}

function accountList(add: HTMLElement) {
  let loginIsOpen = false;
  /** Closes the question that is open. */
  let closeQuestion = () => {};

  const list = rowList<Account, ReturnType<typeof newRow>>(
    ({ userId }) => userId,
    (userId) => {
      const row = newRow(userId, (close) => {
        closeQuestion();
        closeQuestion = close;
      });
      row.setLogin(loginIsOpen);
      return row;
    },
    add,
  );
  watchLogin((open) => {
    loginIsOpen = open;
    for (const row of list.rows.values()) row.setLogin(open);
  });
  return list;
}

/** `asks` is called with a way to close the question whenever it opens. */
function newRow(userId: number, asks: (close: () => void) => void) {
  const face = h("span", { class: "face" });
  const name = h("b");
  const handle = h("span");
  const names = h("p", { class: "t name" }, name, " ", handle);
  const login = h(
    "button",
    { type: "button", class: "btn", onclick: clickLogin },
    "Log in again",
  );
  const remove = h("button", { type: "button", class: "quiet", onclick: ask }, "Sign out");

  const text = h("p", { class: "t", id: `remove-${userId}` });
  const cancel = h("button", { type: "button", class: "quiet", onclick: clickCancel }, "Cancel");
  const question = h(
    "div",
    { class: "ask", role: "group", "aria-labelledby": text.id, hidden: true },
    text,
    h("button", { type: "button", class: "btn", onclick: confirm }, "Sign out"),
    // Where `Remove` was, so a double-click hits this one.
    cancel,
  );
  const element = h(
    "li",
    // The focus can come here when another row is gone, or with a click.
    { class: "li item", tabindex: "-1", onkeydown, onfocusout },
    face,
    names,
    login,
    remove,
    question,
  );
  let drawnFace = "";
  let needsLogin = false;

  function show(account: Account): void {
    const { avatarUrl, displayName } = account;
    const newFace = JSON.stringify([avatarUrl, displayName]);
    if (newFace !== drawnFace) face.replaceChildren(avatar(account));
    drawnFace = newFace;
    setText(name, displayName);
    setText(handle, `@${account.name}`);
    // They may be cut off.
    names.title = `${displayName} (@${account.name})`;
    setText(text, `Sign out ${displayName} and take it off the list?`);
    login.setAttribute("aria-label", `Log in again: ${displayName}`);
    remove.setAttribute("aria-label", `Sign out ${displayName}`);
    if (!account.needsLogin && document.activeElement === login) element.focus();
    needsLogin = account.needsLogin;
    draw(!question.hidden);
  }

  function draw(isAsking: boolean): void {
    question.hidden = !isAsking;
    names.hidden = isAsking;
    remove.hidden = isAsking;
    login.hidden = isAsking || !needsLogin;
  }

  function setLogin(isOpen: boolean): void {
    login.setAttribute("aria-disabled", String(isOpen));
  }

  function clickLogin(event: MouseEvent): void {
    // The second click of a double-click on the `Remove` in the question.
    if (event.detail <= 1) void openLogin();
  }

  function ask(event: MouseEvent): void {
    // The second click of a double-click on the `Remove` in the question.
    if (event.detail > 1) return;
    asks(close);
    // The focus moves before anything is hidden. Otherwise the browser takes it
    // from there, and that looks like leaving the row.
    question.hidden = false;
    cancel.focus();
    draw(true);
  }

  function close(): void {
    draw(false);
  }

  function back(): void {
    remove.hidden = false;
    remove.focus();
    close();
  }

  function clickCancel(event: MouseEvent): void {
    if (event.detail <= 1) back();
  }

  function confirm(event: MouseEvent): void {
    // Nothing moves on a key.
    element.toggleAttribute("data-instant", event.detail === 0);
    back();
    // Not while it runs. Then a notice says so.
    removeAccount(userId).catch(console.error);
  }

  function onkeydown(event: KeyboardEvent): void {
    if (event.key === "Escape" && !question.hidden) back();
    // Otherwise a held Enter opens and closes the question again and again.
    if (event.key === "Enter" && event.repeat) event.preventDefault();
  }

  function onfocusout({ relatedTarget }: FocusEvent): void {
    // If the whole window loses the focus, it comes back here.
    if (question.hidden || !document.hasFocus()) return;
    if (!element.contains(relatedTarget as Node | null)) close();
  }

  return { element, show, setLogin };
}
