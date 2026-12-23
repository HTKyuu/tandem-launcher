import { gamePicture, h } from "./dom";
import { setText } from "./home";
import { placeIn } from "./place";
import { rowList } from "./rows";
import { addGame, removeGame, type Game, type Snapshot } from "./state";

const LIT_MS = 1200;

/** The saved games and the field to add one. `choose` puts a game into the play
 * bar. */
export function gamesPage(choose: (placeId: number) => void) {
  /** The place in the play bar. */
  let chosen: number | null = null;
  /** What was added last, until its row is shown. */
  let adding: { placeId: number | null; wasSaved: boolean; withKey: boolean; isSaved: boolean } | null =
    null;
  let isLookingUp = false;

  const field = h("input", {
    class: "fld num",
    placeholder: "Place ID or game link",
    "aria-label": "Place ID or game link",
    autocomplete: "off",
    spellcheck: "false",
    onkeydown: (event: KeyboardEvent) => {
      if (event.key === "Enter" && !event.repeat) void add(true);
    },
  });
  const button = h(
    "button",
    {
      type: "button",
      class: "btn",
      "aria-disabled": "false",
      onclick: (event: MouseEvent) => {
        // The second click of a double-click can come after the answer. Enter and
        // Space also click, but without a click count.
        if (event.detail <= 1) void add(event.detail === 0);
      },
    },
    "Add",
  );
  const list = rowList<Game, ReturnType<typeof newRow>>(
    ({ placeId }) => placeId,
    (placeId) => newRow(placeId, choose),
    field,
    showEmpty,
  );
  const empty = h(
    "div",
    { class: "empty", hidden: true },
    h("b", {}, "No games saved"),
    h("p", {}, "Add one with its place ID or link."),
  );
  const element = h(
    "div",
    {},
    h("div", { class: "hd" }, h("h2", {}, "Games")),
    h("div", { class: "addg" }, field, button),
    list.element,
    empty,
  );

  async function add(withKey: boolean): Promise<void> {
    if (isLookingUp) return;
    const placeId = placeIn(field.value);
    adding = { placeId, wasSaved: list.rows.has(placeId ?? 0), withKey, isSaved: false };
    setLookingUp(true);
    let isSaved = false;
    try {
      // If it doesn't work, a notice says why.
      isSaved = await addGame(field.value);
    } catch (error) {
      console.error(error);
    }
    setLookingUp(false);
    if (isSaved) {
      field.value = "";
      adding.isSaved = true;
      showAdded();
    } else {
      adding = null;
      const { activeElement } = document;
      if (activeElement === document.body || element.contains(activeElement)) field.focus();
    }
  }

  function setLookingUp(now: boolean): void {
    isLookingUp = now;
    // Neither with `disabled`, that would drop the focus.
    field.readOnly = now;
    button.setAttribute("aria-disabled", String(now));
    button.textContent = now ? "Looking up…" : "Add";
  }

  /** Brings the added game into view. The state with it can come before or after
   * the answer. */
  function showAdded(): void {
    const row = adding?.isSaved ? list.rows.get(adding.placeId ?? 0) : undefined;
    if (!adding || !row) return;
    row.element.scrollIntoView({ block: "nearest" });
    // Otherwise nothing would seem to have happened.
    if (adding.wasSaved) row.lightUp(adding.withKey);
    adding = null;
  }

  function showEmpty(): void {
    // The last one fades out first.
    empty.hidden = list.rows.size > 0 || list.element.hasChildNodes();
  }

  function show({ games }: Pick<Snapshot, "games">): void {
    // Nothing moves on a key.
    list.show(games, adding?.withKey);
    drawChosen();
    showEmpty();
    showAdded();
  }

  /** For the place in the play bar, saved or not. */
  function setChosen(placeId: number | null): void {
    chosen = placeId;
    drawChosen();
  }

  function drawChosen(): void {
    for (const [placeId, row] of list.rows) row.setChosen(placeId === chosen);
  }

  return { element, show, setChosen };
}

function newRow(placeId: number, choose: (placeId: number) => void) {
  const picture = h("span", { class: "face" });
  const name = h("b", { class: "name" });
  const select = h("button", { type: "button", class: "btn", onclick: () => choose(placeId) });
  const remove = h("button", { type: "button", class: "quiet", onclick: clickRemove }, "Remove");
  const element = h(
    "li",
    { class: "li item", tabindex: "-1" },
    picture,
    h("div", { class: "t" }, name, h("p", { class: "num" }, String(placeId))),
    select,
    remove,
  );
  let game: Game;
  let isChosen = false;
  let drawnPicture = "";
  let lit = 0;

  function show(now: Game): void {
    game = now;
    const newPicture = JSON.stringify([now.iconUrl, now.name]);
    if (newPicture !== drawnPicture) picture.replaceChildren(gamePicture(now));
    drawnPicture = newPicture;
    setText(name, now.name);
    // It may be cut off.
    name.title = now.name;
    remove.setAttribute("aria-label", `Remove ${now.name}`);
    drawSelect();
  }

  function setChosen(now: boolean): void {
    isChosen = now;
    drawSelect();
  }

  function drawSelect(): void {
    const label = isChosen ? "Selected" : "Select";
    setText(select, label);
    select.setAttribute("aria-label", `${label} ${game.name}`);
    select.setAttribute("aria-pressed", String(isChosen));
  }

  function clickRemove(event: MouseEvent): void {
    // The second click of a double-click can hit the row that came up.
    if (event.detail > 1) return;
    element.toggleAttribute("data-instant", event.detail === 0);
    removeGame(placeId).catch(console.error);
  }

  function lightUp(instant: boolean): void {
    element.toggleAttribute("data-instant", instant);
    element.toggleAttribute("data-lit", true);
    clearTimeout(lit);
    lit = window.setTimeout(() => element.removeAttribute("data-lit"), LIT_MS);
  }

  return { element, show, setChosen, lightUp };
}
