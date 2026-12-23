import { changeSettings, watchSettings } from "./current-settings";
import { avatar, gamePicture, h } from "./dom";
import { dropdown, type Choice } from "./dropdown";
import { setText } from "./home";
import { icon } from "./icons";
import { addAccountButton, openLogin, watchLogin } from "./login";
import { isPrivateServer, placeIn } from "./place";
import { play, type Account, type Game, type Settings, type Snapshot } from "./state";

const MOST_FACES = 5;
const CLOSE_ROBLOX_ONCE = "Close Roblox once so several windows can work.";
// The same sentences as in notices.rs.
const NOT_A_PLACE = "That's not a place ID or game link.";
const PRIVATE_SERVER = "Private server links don't work here yet.";
/** Without a key for this long, the person has finished typing. */
const PAUSE_MS = 600;

export function playersLabel(selected: Account[]): string {
  if (selected.length === 0) return "Choose players";
  return selected.length === 1 ? selected[0].displayName : `${selected.length} players selected`;
}

/** Players, game, place ID and Play. Empty until the first state. Calls `played`
 * after every start that Rust accepted, and `placed` with the place in the field
 * whenever that is another one. */
export function playBar(played = () => {}, placed = (_placeId: number | null) => {}) {
  let state: Snapshot | null = null;
  let settings: Settings | null = null;
  let loginIsOpen = false;
  let isStarting = false;
  /** Whether the bar says what is wrong with the text in the field. */
  let explains = false;
  let pause = 0;

  // Buttons that can't be used now get `aria-disabled`. With `disabled` they
  // would lose the focus.
  const busy = h("p", { class: "busy", id: "busy", role: "status" });

  const faces = h("span", { class: "faces" });
  const label = h("span", { class: "name" });
  const arrow = h(
    "button",
    { type: "button", class: "fd", "aria-controls": "players", onclick: fold },
    faces,
    label,
    icon("up"),
  );
  const add = addAccountButton();
  const all = h("button", { type: "button", class: "all", onclick: selectAll });
  const players = h("div", { class: "players", id: "players", role: "group", "aria-label": "Players" });
  const folding = h("div", { class: "fold" }, h("div", {}, players));

  const picker = dropdown("Game", pick);
  const field = h("input", {
    class: "fld num",
    placeholder: "Paste a place ID or link",
    autocomplete: "off",
    spellcheck: "false",
    oninput: () => {
      clearTimeout(pause);
      pause = window.setTimeout(explain, PAUSE_MS);
      draw();
    },
    onblur: explain,
    onkeydown: (event: KeyboardEvent) => {
      if (event.key === "Enter" && !event.repeat) void start();
    },
  });
  const playButton = h(
    "button",
    {
      type: "button",
      class: "play",
      "aria-describedby": "busy",
      onclick: (event: MouseEvent) => {
        // The second click of a double-click can come after `play` has returned.
        if (event.detail <= 1) void start();
      },
      onkeydown: (event: KeyboardEvent) => {
        // Otherwise a held Enter clicks again and again.
        if (event.key === "Enter" && event.repeat) event.preventDefault();
      },
    },
    icon("play"),
    "Play",
  );

  const element = h("footer", { class: "dock" });
  const parts = [
    busy,
    h("div", { class: "ah" }, arrow, add, all),
    folding,
    h("div", { class: "go" }, picker.element, h("label", {}, "Place ID", field), playButton),
  ];

  const buttons = new Map<number, ReturnType<typeof playerButton>>();
  let drawnFaces = "";
  let drawnGames = "";
  let choices: Choice[] = [];
  let lastPlaced: number | null = null;

  const canSelect = () => state?.accounts.filter((account) => !account.needsLogin) ?? [];
  const selected = () => canSelect().filter(({ userId }) => settings?.selected.includes(userId));

  function fold(event: MouseEvent): void {
    // Enter and Space also click, but without a click count.
    element.toggleAttribute("data-instant", event.detail === 0);
    void changeSettings({ playersOpen: !settings?.playersOpen });
  }

  function select(accounts: Account[]): void {
    void changeSettings({ selected: accounts.map((account) => account.userId) });
  }

  function selectAll(): void {
    select(selected().length === canSelect().length ? [] : canSelect());
  }

  function clickPlayer(userId: number): void {
    if (!canSelect().some((account) => account.userId === userId)) return void openLogin();
    const before = selected();
    const isSelected = before.some((account) => account.userId === userId);
    select(
      canSelect().filter((account) =>
        account.userId === userId ? !isSelected : before.includes(account),
      ),
    );
  }

  function pick(placeId: string): void {
    field.value = placeId;
    draw();
  }

  /** Puts a game into the bar. */
  const choosePlace = (placeId: number) => pick(String(placeId));

  function explain(): void {
    clearTimeout(pause);
    explains = true;
    draw();
  }

  const canPlay = () =>
    !isStarting &&
    state?.lock === "held" &&
    selected().length > 0 &&
    placeIn(field.value) !== null;

  async function start(): Promise<void> {
    if (!canPlay()) return;
    const placeText = field.value;
    isStarting = true;
    draw();
    try {
      const accepted = await play(selected().map((account) => account.userId), placeText);
      // A notice says why.
      if (!accepted && document.activeElement === playButton) field.focus();
      if (accepted) played();
    } catch (error) {
      console.error(error);
    } finally {
      isStarting = false;
      draw();
    }
  }

  function draw(): void {
    if (!state || !settings) return;
    const { accounts, games, lock } = state;
    const chosen = selected();

    const problem = problemWith(field.value);
    // The next wrong text has to wait for a pause again.
    if (problem === "") explains = false;
    setText(busy, lock === "busy" ? CLOSE_ROBLOX_ONCE : explains ? problem : "");
    drawHead(accounts, chosen);
    drawPlayers(accounts, chosen, settings.playersOpen);
    drawGame(games);
    playButton.setAttribute("aria-disabled", String(!canPlay()));
  }

  function drawHead(accounts: Account[], chosen: Account[]): void {
    const addHadFocus = document.activeElement === add;
    add.hidden = accounts.length > 0;
    arrow.hidden = accounts.length === 0;
    if (addHadFocus && add.hidden) arrow.focus();

    const shown = chosen.slice(0, MOST_FACES);
    const now = JSON.stringify(shown.map(face));
    if (now !== drawnFaces) faces.replaceChildren(...shown.map(avatar));
    drawnFaces = now;
    label.textContent = playersLabel(chosen);
    all.hidden = canSelect().length === 0;
    all.textContent = chosen.length === canSelect().length ? "Select none" : "Select all";
  }

  function drawPlayers(accounts: Account[], chosen: Account[], isOpen: boolean): void {
    folding.hidden = accounts.length === 0;
    folding.toggleAttribute("data-open", isOpen);
    players.toggleAttribute("inert", !isOpen);
    arrow.setAttribute("aria-expanded", String(isOpen));

    for (const [userId, button] of buttons) {
      if (accounts.some((account) => account.userId === userId)) continue;
      button.element.remove();
      buttons.delete(userId);
    }
    // Moving an element takes the focus from it.
    const focused = document.activeElement;
    accounts.forEach((account, index) => {
      const { userId } = account;
      const button = buttons.get(userId) ?? playerButton(() => clickPlayer(userId));
      buttons.set(userId, button);
      const isRunning = state!.running.some((running) => running.userId === userId);
      button.show(account, chosen.includes(account), isRunning, loginIsOpen);
      const there = players.children[index] ?? null;
      if (there !== button.element) players.insertBefore(button.element, there);
    });
    if (focused !== document.activeElement && players.contains(focused)) {
      (focused as HTMLElement).focus();
    }
  }

  function drawGame(games: Game[]): void {
    const now = JSON.stringify(games.map(({ placeId, name, iconUrl }) => [placeId, name, iconUrl]));
    if (now !== drawnGames) {
      choices = games.map((game) => ({
        value: String(game.placeId),
        label: game.name,
        picture: () => gamePicture(game),
      }));
    }
    drawnGames = now;

    const placeId = placeIn(field.value);
    const isSaved = games.some((game) => game.placeId === placeId);
    picker.show(choices, isSaved ? String(placeId) : null, placeholder(games, placeId));
    if (placeId !== lastPlaced) placed(placeId);
    lastPlaced = placeId;
  }

  watchSettings((now) => {
    settings = now;
    draw();
  });
  watchLogin((open) => {
    loginIsOpen = open;
    draw();
  });

  /** Call it after `takeSettings`. */
  function show(now: Snapshot): void {
    state = now;
    if (!element.hasChildNodes()) field.value = String(now.settings.lastPlace ?? "");
    draw();
    // Only now, so that nothing moves into its first place.
    if (!element.hasChildNodes()) element.append(...parts);
  }

  return { element, show, choosePlace };
}

/** Why a text can't be played, empty if it can or if there is none. */
function problemWith(placeText: string): string {
  if (placeText.trim() === "" || placeIn(placeText) !== null) return "";
  return isPrivateServer(placeText) ? PRIVATE_SERVER : NOT_A_PLACE;
}

/** What the picker says while no saved game is chosen. */
function placeholder(games: Game[], placeId: number | null): string {
  if (games.length === 0) return "No saved games";
  return placeId === null ? "Select a game" : "Other game";
}

/** What of an account its picture depends on. */
const face = ({ avatarUrl, displayName }: Account) => [avatarUrl, displayName];

function playerButton(onclick: () => void) {
  const element = h("button", { type: "button", class: "ac", onclick });
  const mark = h("small");
  let drawn = "";

  function show(account: Account, isSelected: boolean, isRunning: boolean, loginIsOpen: boolean): void {
    const { displayName, name, needsLogin } = account;
    const now = JSON.stringify(face(account));
    if (now !== drawn) {
      element.replaceChildren(avatar(account), h("span", { class: "name" }, displayName), mark);
    }
    drawn = now;

    element.title = `${displayName} (@${name})${isRunning ? ", running" : ""}`;
    // The dot at the picture. The word is for screen readers.
    element.toggleAttribute("data-running", isRunning);
    mark.textContent = needsLogin ? "Log in again" : isRunning ? "Running" : "";
    mark.classList.toggle("unseen", !needsLogin);
    if (needsLogin) element.removeAttribute("aria-pressed");
    else element.setAttribute("aria-pressed", String(isSelected));
    element.setAttribute("aria-disabled", String(needsLogin && loginIsOpen));
  }

  return { element, show };
}
