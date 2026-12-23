import { beforeEach, expect, test, vi } from "vitest";

vi.mock("./state", () => ({
  watchNotices: vi.fn(),
  watchState: vi.fn(),
  windowReady: vi.fn(),
}));

let state: typeof import("./state");
const texts = () => [...document.querySelectorAll(".notice p")].map((text) => text.textContent);

beforeEach(async () => {
  vi.resetModules();
  document.body.replaceChildren();
  // With it main.ts takes this for the real app. jsdom has no fonts.
  Object.assign(window, { __TAURI_INTERNALS__: {} });
  Object.assign(document, { fonts: { ready: Promise.resolve() } });
  window.matchMedia = vi.fn(() => ({ matches: false, addEventListener: vi.fn() }) as never);
  vi.spyOn(console, "error").mockImplementation(() => {});
  state = await import("./state");
  vi.mocked(state.watchNotices).mockReset().mockResolvedValue();
  vi.mocked(state.watchState).mockReset().mockResolvedValue();
  vi.mocked(state.windowReady).mockReset().mockResolvedValue();
});

test("a normal start shows the window and no notice", async () => {
  await import("./main");
  await vi.waitFor(() => expect(state.windowReady).toHaveBeenCalledOnce());
  expect(texts()).toEqual([]);
});

// Vitest fails by itself if a rejection isn't handled.
test.each(["watchNotices", "watchState"] as const)(
  "if %s fails at the start, a notice says so and the window still comes",
  async (name) => {
    vi.mocked(state[name]).mockRejectedValue("no answer");
    await import("./main");
    await vi.waitFor(() => expect(state.windowReady).toHaveBeenCalledOnce());
    expect(texts()).toEqual(["Something went wrong. Restart Tandem Launcher."]);
  },
);

test("the window not answering is no unhandled rejection", async () => {
  vi.mocked(state.windowReady).mockRejectedValue("no answer");
  await import("./main");
  await vi.waitFor(() => expect(console.error).toHaveBeenCalled());
});
