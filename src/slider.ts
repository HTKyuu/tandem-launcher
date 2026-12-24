import * as zagSlider from "@zag-js/slider";
import { h } from "./dom";
import { put, run } from "./zag";

/** As in styles.css. Zag would measure it, but only if it is in the page already. */
const THUMB = { width: 16, height: 16 };

type Scale = {
  min: number;
  max: number;
  step: number;
  /** What the Page keys go. */
  page: number;
  text: (value: number) => string;
};

const PERCENT: Scale = { min: 0, max: 100, step: 1, page: 10, text: (value) => `${value} %` };

/** `label` is the id of its name. Calls `change` with
 * every value while a person moves it, and `done` with the last one when the mouse
 * button or the key is let go. Only shows a value when `show` is called with it. */
export function slider(
  label: string,
  change: (value: number) => void,
  done: (value: number) => void,
  { min, max, step, page, text: inWords }: Scale = PERCENT,
) {
  let value = min;
  let hasMoved = false;
  let keyIsDown = false;

  const range = h("div", { class: "range" });
  const track = h("div", { class: "track" }, range);
  const thumb = h("div", { class: "thumb", onkeydown, onkeyup: keyEnds, onfocusout: keyEnds });
  const control = h("div", { class: "control" }, track, thumb);
  const text = h("span", { class: "num" });
  const element = h("div", { class: "slider" }, control, text);

  const zag = run(
    zagSlider,
    {
      "aria-labelledby": [label],
      min,
      max,
      step,
      value: [value],
      thumbSize: THUMB,
      getAriaValueText: ({ value }) => inWords(value),
      onValueChange: ({ value: [now] }) => {
        hasMoved = true;
        value = now;
        change(now);
      },
      // Zag calls it for every step of a held key.
      onValueChangeEnd: () => {
        if (!keyIsDown) end();
      },
    },
    draw,
  );

  function onkeydown(event: KeyboardEvent): void {
    keyIsDown = true;
    const by = { PageUp: page, PageDown: -page }[event.key];
    if (by === undefined) return;
    // Zag would round to the next one.
    event.preventDefault();
    zag.api().setThumbValue(0, value + by);
  }

  function keyEnds(): void {
    keyIsDown = false;
    end();
  }

  function end(): void {
    if (!hasMoved) return;
    hasMoved = false;
    done(value);
  }

  function draw(api: zagSlider.Api): void {
    put(element, api.getRootProps());
    put(control, api.getControlProps());
    put(track, api.getTrackProps());
    put(range, api.getRangeProps());
    put(thumb, api.getThumbProps({ index: 0 }));
    text.textContent = inWords(api.value[0]);
  }

  function show(now: number): void {
    value = now;
    zag.change({ value: [now] });
  }

  return { element, thumb, show };
}
