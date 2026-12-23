import { beforeEach, expect, test, vi } from "vitest";
import type { Account } from "./state";

const rust = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: rust.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: rust.listen }));

const accounts = (...userIds: number[]) => userIds.map((userId) => ({ userId }) as Account);

let page: typeof import("./state");
let shown: number[][];
/** What Rust has saved, and a state as it sends them. */
let saved: { accounts: Account[]; revision: number };
let send: (state: { accounts: Account[]; revision: number }) => void;

beforeEach(async () => {
  vi.resetModules();
  page = await import("./state");
  shown = [];
  saved = { accounts: accounts(1, 2, 3), revision: 5 };
  rust.listen.mockImplementation(async (_name, handler) => (send = (payload) => handler({ payload })));
  rust.invoke.mockReset().mockImplementation(async (command) => (command === "get_state" ? saved : undefined));
  await page.watchState((state) => shown.push(state.accounts.map(({ userId }) => userId)));
});

test("ordering answers with what is saved then", async () => {
  const before = saved;
  const ordering = page.orderAccounts([3, 1, 2]);
  saved = { accounts: accounts(3, 1, 2), revision: 6 };
  expect(await ordering).toEqual(accounts(3, 1, 2));
  expect(rust.invoke).toHaveBeenCalledWith("order_accounts", { userIds: [3, 1, 2] });

  // A state that was made before it was saved, but is heard after it.
  send(before);
  expect(shown).toEqual([[1, 2, 3], [3, 1, 2]]);
  send({ accounts: accounts(3, 1), revision: 7 });
  expect(shown[2]).toEqual([3, 1]);
});

test("ordering answers with the old order if it couldn't be saved", async () => {
  expect(await page.orderAccounts([3, 1, 2])).toEqual(accounts(1, 2, 3));
});
