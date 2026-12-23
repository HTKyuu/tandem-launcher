import * as select from "@zag-js/select";
import { h } from "./dom";
import { icon } from "./icons";
import { put, run } from "./zag";

export type Choice = { value: string; label: string; picture?: () => HTMLElement };

/** A field that opens a list above it. Calls `change` with the value a person
 * chose, but only shows it when `show` is called with it. */
export function dropdown(label: string, change: (value: string) => void) {
  let choices: Choice[] = [];
  let rows: HTMLElement[] = [];
  let placeholder = "";

  const caption = h("label", {}, label);
  const text = h("span", { class: "name" });
  const field = h("button", { class: "fld" }, text, icon("down"));
  const list = h("div", { class: "list", onkeydown: closeOnTab });
  const position = h("div", {}, list);
  const element = h("div", { class: "drop" }, caption, field, position);

  const zag = run(
    select,
    {
      collection: select.collection({ items: choices }),
      value: [],
      positioning: { placement: "top", gutter: 6, sameWidth: true, flip: false },
      onValueChange: ({ value }) => change(value[0]),
    },
    draw,
  );

  /** Zag only blocks this key, so nothing would seem to happen. */
  function closeOnTab(event: KeyboardEvent): void {
    if (event.key === "Tab") zag.api().setOpen(false);
  }

  function draw(api: select.Api): void {
    put(element, api.getRootProps());
    put(caption, api.getLabelProps());
    put(field, api.getTriggerProps());
    put(position, api.getPositionerProps());
    put(list, api.getContentProps());
    rows.forEach((row, i) => put(row, api.getItemProps({ item: choices[i] })));

    // With `disabled` it would lose the focus.
    field.setAttribute("aria-disabled", String(choices.length === 0));
    const chosen = choices.find(({ value }) => value === api.value[0]);
    text.textContent = chosen?.label ?? placeholder;
    // It may be cut off.
    text.title = chosen?.label ?? "";
  }

  /** Without choices it can't be opened. The rows are only made again when
   * `choices` is another array. */
  function show(now: Choice[], value: string | null, placeholderNow: string): void {
    placeholder = placeholderNow;
    const chosen = { value: value === null ? [] : [value] };
    if (now === choices) return zag.change(chosen);
    choices = now;
    rows = now.map(newRow);
    list.replaceChildren(...rows);
    zag.change({
      ...chosen,
      collection: select.collection({ items: now }),
      readOnly: now.length === 0,
    });
    if (now.length === 0) zag.api().setOpen(false);
    else keepLit(value);
  }

  /** Zag doesn't notice that the lit choice is gone, and the arrow keys would do
   * nothing. */
  function keepLit(value: string | null): void {
    const { highlightedValue, setHighlightValue, clearHighlightValue } = zag.api();
    const has = (one: string | null) => choices.some((choice) => choice.value === one);
    if (highlightedValue === null || has(highlightedValue)) return;
    if (value !== null && has(value)) setHighlightValue(value);
    else clearHighlightValue();
  }

  return { element, show };
}

function newRow({ label, picture }: Choice): HTMLElement {
  return h(
    "div",
    { title: label },
    picture?.() ?? null,
    h("span", { class: "name" }, label),
    icon("check"),
  );
}
