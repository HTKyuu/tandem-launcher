import { avatar, h } from "./dom";
import { setText } from "./home";
import { openLogin, watchLogin } from "./login";
import { poll } from "./poll";
import { rowList } from "./rows";
import { friending, makeFriends, stopFriends, type Account, type FriendProgress, type Snapshot } from "./state";

const EVERY_MS = 1000;
const PROBLEMS = {
  loginExpired: "Has to log in again",
  humanCheck: "Needs a human check",
  limited: "Too many requests",
};

/** What to say about an account that is made friends with others. */
export function friendLine(progress: FriendProgress | undefined, running: boolean): string {
  if (!progress) return "";
  const { friends, others, waitMs, problem } = progress;
  if (problem !== null) return PROBLEMS[problem];
  if (waitMs !== null) return `Retrying in ${Math.max(1, Math.ceil(waitMs / 1000))}s`;
  if (friends === others) return `Friends with all ${others}`;
  return running ? `${friends} of ${others}` : `Friends with ${friends} of ${others}`;
}

/** The accounts to make friends with each other. */
export function friendsPage() {
  let accounts: Account[] = [];
  const selected = new Set<number>();
  let progress = new Map<number, FriendProgress>();
  let isRunning = false;
  let isVisible = false;
  /** Start or stop was pressed and Rust hasn't answered yet. */
  let isAsking = false;

  const count = h("span", { class: "num" });
  const all = h("button", { type: "button", class: "all", onclick: selectAll });
  const go = h("button", { type: "button", class: "btn", onclick: clickGo, onkeydown: holdGo });
  const list = rowList<Account, ReturnType<typeof newRow>>(
    ({ userId }) => userId,
    (userId) => newRow(() => click(userId)),
    all,
  );
  const empty = h("div", { class: "empty", hidden: true }, h("b", {}, "No accounts to befriend"));
  const element = h(
    "div",
    { class: "friends" },
    h("div", { class: "hd" }, h("h2", {}, "Friends"), count, all, go),
    list.element,
    empty,
  );

  const canSelect = () => accounts.filter((account) => !account.needsLogin);
  const chosen = () => canSelect().filter(({ userId }) => selected.has(userId));
  const canGo = () => !isAsking && (isRunning || chosen().length >= 2);

  function selectAll(): void {
    const isAll = chosen().length === canSelect().length;
    selected.clear();
    if (!isAll) for (const { userId } of canSelect()) selected.add(userId);
    draw();
  }

  function click(userId: number): void {
    if (!canSelect().some((account) => account.userId === userId)) return void openLogin();
    if (!selected.delete(userId)) selected.add(userId);
    draw();
  }

  async function clickGo(event: MouseEvent): Promise<void> {
    // The second click of a double-click would stop it again.
    if (event.detail > 1 || !canGo()) return;
    isAsking = true;
    draw();
    try {
      if (isRunning) await stopFriends();
      else await makeFriends(chosen().map(({ userId }) => userId));
      await ask();
    } catch (error) {
      console.error(error);
    }
    isAsking = false;
    draw();
  }

  function holdGo(event: KeyboardEvent): void {
    // A held Enter would start and stop it again and again.
    if (event.key === "Enter" && event.repeat) event.preventDefault();
  }

  async function ask(): Promise<void> {
    const now = await friending();
    isRunning = now.running;
    progress = new Map(now.accounts.map((one) => [one.userId, one]));
    draw();
  }
  const watch = poll(EVERY_MS, ask);

  function draw(): void {
    for (const { userId } of accounts) {
      list.rows.get(userId)!.draw(selected.has(userId), friendLine(progress.get(userId), isRunning));
    }
    const isAll = chosen().length === canSelect().length;
    setText(all, isAll ? "Select none" : "Select all");
    all.hidden = canSelect().length === 0;
    setText(go, isRunning ? "Stop" : "Make friends");
    go.setAttribute("aria-disabled", String(!canGo()));
    go.hidden = accounts.length === 0;
    const picked = chosen().length;
    setText(count, picked > 0 ? `${picked} selected` : "");
    empty.hidden = accounts.length > 0;
  }

  watchLogin((open) => element.toggleAttribute("data-login", open));

  function show(state: Pick<Snapshot, "accounts">): void {
    accounts = state.accounts;
    for (const userId of selected) {
      if (!canSelect().some((account) => account.userId === userId)) selected.delete(userId);
    }
    list.show(accounts);
    draw();
  }

  /** Whether the person can see this page. */
  function setVisible(now: boolean): void {
    if (now === isVisible) return;
    isVisible = now;
    watch(now);
  }

  return { element, show, setVisible };
}

function newRow(onclick: () => void) {
  const face = h("span", { class: "face" });
  const name = h("b", { class: "name" });
  const line = h("p", { class: "num" });
  const button = h("button", { type: "button", class: "m pick", onclick }, face, h("div", {}, name, line));
  const element = h("li", { class: "item", tabindex: "-1" }, button);
  let drawnFace = "";
  let needsLogin = false;

  function show(account: Account): void {
    const newFace = JSON.stringify([account.avatarUrl, account.displayName]);
    if (newFace !== drawnFace) face.replaceChildren(avatar(account));
    drawnFace = newFace;
    setText(name, account.displayName);
    button.title = `${account.displayName} (@${account.name})`;
    needsLogin = account.needsLogin;
  }

  function draw(isSelected: boolean, text: string): void {
    setText(line, needsLogin ? "Log in again" : text);
    if (needsLogin) button.removeAttribute("aria-pressed");
    else button.setAttribute("aria-pressed", String(isSelected));
  }

  return { element, show, draw };
}
