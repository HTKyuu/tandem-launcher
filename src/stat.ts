import { h } from "./dom";
import { bytes, percent } from "./format";
import { setText } from "./home";
import type { Usage } from "./state";

/** So many readings a line shows, one per second. */
const MOST = 60;
const MB = 1024 * 1024;
export const NONE = "Not available";
/** The size of the drawing. CSS stretches it. */
const [WIDE, HIGH] = [100, 30];

/** The four numbers there are of an account, or of all together. */
export function usageStats() {
  // A line never looks full because of next to nothing.
  const cpu = stat("CPU", 4, percent);
  const ram = stat("RAM", 512 * MB, bytes);
  const gpu = stat("GPU", 10, percent);
  const vram = stat("Video memory", 128 * MB, bytes);
  const all = [cpu, ram, gpu, vram];

  function add(usage: { [Which in "cpu" | "ram" | "gpu" | "vram"]: Usage[Which] | null } | null): void {
    cpu.add(usage?.cpu ?? null);
    ram.add(usage?.ram ?? null);
    gpu.add(usage?.gpu ?? null);
    vram.add(usage?.vram ?? null);
  }

  return { all, add, clear: () => all.forEach((stat) => stat.clear()) };
}

/** A number with a line of the last ones. The line reaches up to `least` at the
 * least, or to the highest of them. */
function stat(label: string, least: number, format: (value: number) => string) {
  let values: (number | null)[] = [];
  const text = h("b", { class: "num" });
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
  svg.setAttribute("viewBox", `0 0 ${WIDE} ${HIGH}`);
  svg.setAttribute("preserveAspectRatio", "none");
  svg.setAttribute("aria-hidden", "true");
  svg.append(path);
  const element = h("div", {}, h("span", {}, label), text);
  element.append(svg);

  function add(value: number | null): void {
    values = [...values, value].slice(-MOST);
    setText(text, value === null ? NONE : format(value));
    text.toggleAttribute("data-none", value === null);
    path.setAttribute("d", drawing(values, least));
  }

  function clear(): void {
    values = [];
    setText(text, "");
    path.setAttribute("d", "");
  }

  return { element, add, clear };
}

/** The newest value is on the right. Where one is missing the line has a gap. */
export function drawing(values: (number | null)[], least: number): string {
  const top = Math.max(least, ...values.map((value) => value ?? 0));
  const round = (value: number) => Number(value.toFixed(2));
  let path = "";
  values.forEach((value, i) => {
    if (value === null) return;
    const x = WIDE - ((values.length - 1 - i) * WIDE) / (MOST - 1);
    // Room for the thickness of the line.
    const y = HIGH - 1 - (value / top) * (HIGH - 2);
    path += `${values[i - 1] == null ? "M" : "L"}${round(x)} ${round(y)}`;
  });
  return path;
}
