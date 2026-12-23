import { h } from "./dom";
import { icon, type Icon } from "./icons";
import { closeWindow, minimize, startDragging, toggleMaximize } from "./state";

/** Takes the place of Windows' own title bar. `accounts` is the account menu. */
export function titleBar(accounts: HTMLElement) {
  const middle = windowButton("Maximize", "maximize", toggleMaximize);
  const element = h(
    "header",
    { class: "top", onmousedown },
    h("h1", {}, icon("logo"), "Tandem Launcher"),
    accounts,
    h(
      "div",
      { class: "win" },
      windowButton("Minimize", "minimize", minimize),
      middle,
      windowButton("Close", "x", closeWindow),
    ),
  );

  function onmousedown(event: MouseEvent): void {
    const target = event.target as Element;
    if (event.button !== 0 || target.closest("button") || accounts.contains(target)) return;
    // The focus stays where it is, and no text is selected.
    event.preventDefault();
    // Windows takes over the mouse, so no `dblclick` would come.
    if (event.detail === 1) startDragging().catch(console.error);
    if (event.detail === 2) toggleMaximize().catch(console.error);
  }

  function showMaximized(isMaximized: boolean): void {
    if (isMaximized) name(middle, "Restore", "restore");
    else name(middle, "Maximize", "maximize");
  }

  return { element, showMaximized };
}

function windowButton(label: string, picture: Icon, click: () => Promise<void>): HTMLElement {
  const onclick = () => void click().catch(console.error);
  const button = h("button", { type: "button", class: "x", onclick });
  name(button, label, picture);
  return button;
}

function name(button: HTMLElement, label: string, picture: Icon): void {
  button.setAttribute("aria-label", label);
  button.title = label;
  button.replaceChildren(icon(picture));
}
