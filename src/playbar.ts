import { changeSettings, watchSettings } from "./current-settings";
import { avatar, gamePicture, h } from "./dom";
import { dropdown, type Choice } from "./dropdown";
import { setText, stillStarting } from "./home";
import { icon } from "./icons";
import { addAccountButton, openLogin, watchLogin } from "./login";
import { isPrivateServer, placeIn } from "./place";
import { reorder } from "./reorder";
import { load, orderAccounts, play, type Account, type Game, type Settings, type Snapshot } from "./state";
import { shownAccounts } from "./streamer";

const MOST_FACES = 5;
const CLOSE_ROBLOX_ONCE = "Close Roblox once so several windows can work.";
// The same sentences as in notices.rs.
const NOT_A_PLACE = "That's not a place ID or game link.";
const PRIVATE_SERVER = "Private server links don't work here yet.";
/** Without a key for this long, the person has finished typing. */
const PAUSE_MS = 600;

export function playersLabel(selected: Account[]): string {
  if (selected.length === 0) return "Choose accounts";
  return selected.length === 1 ? selected[0].displayName : `${selected.length} accounts selected`;
}

/** Players, game, place ID and Play. Empty until the first state. Calls `played`
 * after every start that Rust accepted, and `placed` with the place in the field
 * whenever that is another one. */
export function playBar(played = () => {}, placed = (_placeId: number | null) => {}) {
  let state: Snapshot | null = null;
  let settings: Settings | null = null;
  let loginIsOpen = false;
  let isStarting = false;
  /** Asks first, because the accounts may not fit. Only as long as `for` is what
   * would be started. */
  let crowd: { text: string; for: string } | null = null;
  /** The order a person chose, by user id, until Rust has answered. It goes on top
   * of whatever comes from Rust, so nothing from there undoes it. */
  let order: number[] | null = null;
  let ordering: Promise<void> | null = null;
  /** Whether the bar says what is wrong with the text in the field. */
  let explains = false;
  let pause = 0;

  // Buttons that can't be used now get `aria-disabled`. With `disabled` they
  // would lose the focus.
  const busy = h("p", { class: "busy", id: "busy", role: "status" });

  const crowdText = h("p");
  const anyway = h("button", { type: "button", class: "btn", onclick: startAnyway }, "Start anyway");
  const crowded = h("div", { class: "note", hidden: true }, crowdText, anyway);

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
  const players = h("div", { class: "players", id: "players", role: "group", "aria-label": "Accounts" });
  const folding = h("div", { class: "fold" }, h("div", {}, players));
  const sorting = reorder(players, { sort, preview: ([first]) => showMain(first) });
  const said = h("p", { class: "unseen", role: "status" });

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
    h("span", { class: "sw" }, icon("play"), icon("ring")),
    "Play",
  );

  const element = h("footer", { class: "dock" });
  const parts = [
    busy,
    said,
    crowded,
    h("div", { class: "ah" }, arrow, add, all),
    folding,
    h("div", { class: "go" }, picker.element, h("label", {}, "Place ID", field), playButton),
  ];

  const buttons = new Map<number, ReturnType<typeof playerButton>>();
  let drawnFaces = "";
  let drawnGames = "";
  let choices: Choice[] = [];
  let lastPlaced: number | null = null;

  const accounts = () => inOrder(state?.accounts ?? [], order ?? []);
  const canSelect = () => accounts().filter((account) => !account.needsLogin);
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

  /** The person moved a player, and the buttons are to stand like this. */
  function sort(items: HTMLElement[], moved: HTMLElement): void {
    const idOf = new Map<Element, number>();
    for (const [userId, { element }] of buttons) idOf.set(element, userId);
    order = items.map((item) => idOf.get(item)!);
    draw();
    const place = items.indexOf(moved) + 1;
    const { displayName } = accounts()[place - 1];
    const isMain = place === 1 ? ", the main account" : "";
    setText(said, `${displayName} is now ${place} of ${items.length}${isMain}`);
    ordering ??= saveOrder();
  }

  /** One at a time: Rust can't tell in which order two came. If it fails, a notice
   * says so and the old order comes back. */
  async function saveOrder(): Promise<void> {
    try {
      for (let asked: number[] | null = null; asked !== order; ) {
        asked = order;
        const saved = await orderAccounts(asked!);
        state = { ...state!, accounts: shownAccounts(saved) };
      }
    } catch (error) {
      console.error(error);
    }
    order = ordering = null;
    draw();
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

  /** What Play would start now. */
  const choice = () =>
    JSON.stringify([field.value, selected().map(({ userId }) => userId), state?.running.map(({ userId }) => userId)]);

  /** What to say if so many accounts may not fit, or null. */
  async function crowdOf(userIds: number[]): Promise<string | null> {
    const count = userIds.filter((userId) => !state?.running.some((one) => one.userId === userId)).length;
    if (count === 0) return null;
    try {
      const { roomFor } = await load();
      const more = Math.max(0, roomFor - stillStarting(state?.running ?? []));
      if (count <= more) return null;
      const room = more > 0 ? `This PC has room for about ${more} more.` : "This PC has no room for more.";
      return `${room} ${count} may slow it down or close Roblox.`;
    } catch (error) {
      // Not knowing it is no reason not to play.
      console.error(error);
      return null;
    }
  }

  function startAnyway(event: MouseEvent): void {
    if (event.detail > 1) return;
    // The button goes.
    playButton.focus();
    void start(true);
  }

  async function start(isSure = false): Promise<void> {
    if (!canPlay()) return;
    const placeText = field.value;
    isStarting = true;
    draw();
    try {
      // The first account may get the only window.
      if (ordering) await ordering;
      const userIds = selected().map((account) => account.userId);
      const [text, asked] = [isSure ? null : await crowdOf(userIds), choice()];
      crowd = text === null ? null : { text, for: asked };
      if (text !== null) return setText(said, text);
      const accepted = await play(userIds, placeText);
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
    const { games, lock } = state;
    const chosen = selected();

    const problem = problemWith(field.value);
    // The next wrong text has to wait for a pause again.
    if (problem === "") explains = false;
    setText(busy, lock === "busy" ? CLOSE_ROBLOX_ONCE : explains ? problem : "");
    if (crowd?.for !== choice()) crowd = null;
    const hadFocus = document.activeElement === anyway;
    crowded.hidden = crowd === null;
    if (hadFocus && crowded.hidden) playButton.focus();
    setText(crowdText, crowd?.text ?? "");
    drawHead(accounts(), chosen);
    drawFold(settings.playersOpen);
    sorting.change(() => drawPlayers(accounts(), chosen));
    drawGame(games);
    playButton.setAttribute("aria-disabled", String(!canPlay()));
    const isBusy = isStarting || state.running.some(({ phase }) => phase === "starting");
    playButton.toggleAttribute("data-busy", isBusy);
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

  function drawFold(isOpen: boolean): void {
    folding.hidden = accounts().length === 0;
    folding.toggleAttribute("data-open", isOpen);
    players.toggleAttribute("inert", !isOpen);
    arrow.setAttribute("aria-expanded", String(isOpen));
  }

  function drawPlayers(accounts: Account[], chosen: Account[]): void {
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
      (focused as HTMLElement).focus({ preventScroll: true });
    }
    showMain(players.firstElementChild);
  }

  /** The first of several is the main account. */
  function showMain(first: Element | null): void {
    for (const { element, setMain } of buttons.values()) setMain(element === first && buttons.size > 1);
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

/** The accounts in this order. As in Rust, those that aren't in it come last. */
function inOrder(accounts: Account[], order: number[]): Account[] {
  const place = ({ userId }: Account) => (order.includes(userId) ? order.indexOf(userId) : order.length);
  return [...accounts].sort((a, b) => place(a) - place(b));
}

/** What of an account its picture depends on. */
const face = ({ avatarUrl, displayName }: Account) => [avatarUrl, displayName];

function playerButton(onclick: () => void) {
  const element = h("button", { type: "button", class: "ac", onclick });
  const main = h("span", { class: "main" });
  const mark = h("small");
  let drawn = "";

  function show(account: Account, isSelected: boolean, isRunning: boolean, loginIsOpen: boolean): void {
    const { displayName, name, needsLogin } = account;
    const now = JSON.stringify(face(account));
    if (now !== drawn) {
      const text = h("span", { class: "who" }, h("span", { class: "name" }, displayName), main);
      element.replaceChildren(avatar(account), text, mark);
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

  return { element, show, setMain: (isMain: boolean) => setText(main, isMain ? "Main" : "") };
}
