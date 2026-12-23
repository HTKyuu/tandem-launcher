// Drawn like assets/logo/tandem-line.svg: 24 x 24, lines of 1.8.
const paths = {
  // The same line as in that file.
  logo: "M3.5 5.5H8a2 2 0 0 1 2 2V19M20.5 5.5H16a2 2 0 0 0-2 2V19",
  home: "M4 11 12 4l8 7v9h-5v-6H9v6H4z",
  games: square(4, 4) + square(13, 4) + square(4, 13) + square(13, 13),
  settings: "M4 7h9M17 7h3M4 17h3M11 17h9" + circle(15, 7, 2) + circle(9, 17, 2),
  person: circle(12, 8.5, 3.5) + "M5 20q0-5 7-5t7 5",
  plus: "M12 5v14M5 12h14",
  copy: "M11 9h7a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2h-7a2 2 0 0 1-2-2v-7a2 2 0 0 1 2-2zM15 9V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v7a2 2 0 0 0 2 2h3",
  check: "m5 12.5 4.5 4.5L19 7.5",
  x: "M7 7l10 10M17 7 7 17",
  minimize: "M6 12h12",
  maximize: "M8 6h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2z",
  restore:
    "M7 9h6a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2v-6a2 2 0 0 1 2-2zM9.5 5H17a2 2 0 0 1 2 2v7.5",
  up: "m6 15 6-6 6 6",
  down: "m6 9 6 6 6-6",
  /** Filled, see styles.css. */
  play: "M7 4.6v14.8L19.4 12z",
};

/** 7 wide, with round corners. */
function square(x: number, y: number): string {
  const corner = (to: string) => `a1.5 1.5 0 0 1 ${to}`;
  return `M${x + 1.5} ${y}h4${corner("1.5 1.5")}v4${corner("-1.5 1.5")}h-4${corner("-1.5-1.5")}v-4${corner("1.5-1.5")}z`;
}

function circle(x: number, y: number, r: number): string {
  return `M${x - r} ${y}a${r} ${r} 0 1 0 ${2 * r} 0 ${r} ${r} 0 1 0-${2 * r} 0`;
}

export type Icon = keyof typeof paths;

const SVG = "http://www.w3.org/2000/svg";

/** Only decoration: the button needs a text or an `aria-label`. */
export function icon(name: Icon): SVGElement {
  const svg = document.createElementNS(SVG, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("class", "i");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS(SVG, "path");
  path.setAttribute("d", paths[name]);
  svg.append(path);
  return svg;
}
