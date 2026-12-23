import { h } from "./dom";
import { icon } from "./icons";
import { showNotice } from "./notices";

const COPIED_MS = 1500;

/** Makes buttons that copy something. `said` tells screen readers what was copied
 * and has to be in the page. */
export function copying() {
  const said = h("p", { class: "unseen", role: "status" });
  let saidUntil = 0;

  function say(label: string): void {
    said.textContent = `${label} copied`;
    clearTimeout(saidUntil);
    saidUntil = window.setTimeout(() => (said.textContent = ""), COPIED_MS);
  }

  /** Its icon becomes a check mark for a moment. Off without a text. `content` is
   * what stands on it. */
  function button(label: string, content: string | HTMLElement = label) {
    let text: string | null = null;
    let done = 0;
    const icons = h("span", { class: "sw" }, icon("copy"), icon("check"));
    const element = h("button", { type: "button", class: "cp", title: "Copy", onclick: copy }, content, icons);

    async function copy(event: MouseEvent): Promise<void> {
      if (text === null) return;
      // Enter and Space also click, but without a click count.
      element.toggleAttribute("data-instant", event.detail === 0);
      try {
        await navigator.clipboard.writeText(text);
      } catch (error) {
        console.error(error);
        element.removeAttribute("data-done");
        return showNotice("Couldn't copy.");
      }
      say(label);
      element.toggleAttribute("data-done", true);
      clearTimeout(done);
      done = window.setTimeout(() => element.removeAttribute("data-done"), COPIED_MS);
    }

    function show(now: string | null): void {
      text = now;
      // With `disabled` it would lose the focus.
      element.setAttribute("aria-disabled", String(now === null));
    }

    return { element, show };
  }

  return { said, button };
}
