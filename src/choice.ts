import { h } from "./dom";

/** One of a few, as buttons next to each other. The arrow keys choose too.
 * `labels` name it for screen readers. */
export function segments<Value extends string>(
  labels: Record<string, string | null>,
  options: Record<Value, string>,
  choose: (value: Value) => void,
) {
  const values = Object.keys(options) as Value[];
  const buttons = values.map((value) =>
    h("button", { type: "button", role: "radio", onclick: () => choose(value) }, options[value]),
  );
  const element = h("div", { class: "seg", role: "radiogroup", ...labels, onkeydown }, ...buttons);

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

  return { element, show, button: (value: Value) => buttons[values.indexOf(value)] };
}
