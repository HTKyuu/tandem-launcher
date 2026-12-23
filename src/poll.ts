import { isSeen, watchPage } from "./seen";

/** Asks Rust for something again and again, but only while it is turned on and the
 * window can be seen. The next question waits for the last answer. */
export function poll(everyMs: number, ask: () => Promise<void>) {
  let isOn = false;
  let isAsking = false;
  let timer = 0;

  const isNeeded = () => isOn && isSeen();

  async function go(): Promise<void> {
    timer = 0;
    isAsking = true;
    const began = performance.now();
    try {
      await ask();
    } catch (error) {
      console.error(error);
    }
    isAsking = false;
    if (isNeeded()) timer = window.setTimeout(go, Math.max(0, everyMs - (performance.now() - began)));
  }

  function check(): void {
    if (isNeeded()) {
      if (timer === 0 && !isAsking) void go();
      return;
    }
    clearTimeout(timer);
    timer = 0;
  }
  watchPage(check);

  /** Turned on, it asks at once. */
  return (on: boolean): void => {
    isOn = on;
    check();
  };
}
