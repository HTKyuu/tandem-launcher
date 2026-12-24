// Drawn like assets/logo/tandem-line.svg: 24 x 24, lines of 1.8.
const paths = {
  // The same line as in that file.
  logo: "M3.5 5.5H8a2 2 0 0 1 2 2V19M20.5 5.5H16a2 2 0 0 0-2 2V19",
  home: "M4 11 12 4l8 7v9h-5v-6H9v6H4z",
  games: square(4, 4) + square(13, 4) + square(4, 13) + square(13, 13),
  settings: "M4 7h9M17 7h3M4 17h3M11 17h9" + circle(15, 7, 2) + circle(9, 17, 2),
  friends: circle(9, 8.5, 3.3) + "M2.8 19q0-5 6.2-5t6.2 5M15.8 5.4a3.3 3.3 0 0 1 0 6.2M17.6 14.4q3.6.9 3.6 4.6",
  performance: "M3 12.5h4l3-7.5 4 14 3-6.5h4",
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
  details: "M4 19v-8M10 19V5M16 19v-6M3 19h18",
  logs: "M4 6h16M4 10.5h10M4 15h16M4 19.5h7",
  show: "M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12z" + circle(12, 12, 2.8),
  hide:
    "M4 4l16 16M9.5 5.9A9 9 0 0 1 12 5.5c6 0 9.5 6.5 9.5 6.5a17 17 0 0 1-3 3.7M6 7.8A16 16 0 0 0 2.5 12S6 18.5 12 18.5a9 9 0 0 0 3.8-.8",
  rejoin: "M14 4h5v16h-5M4 12h11M11 8l4 4-4 4",
  /** A door with an arrow out of it. */
  signOut: "M10 4H5v16h5M9 12h11M16 8l4 4-4 4",
  restart: "M20 12a8 8 0 1 1-2.5-5.8M20 4v4.5h-4.5",
  /** Filled, see styles.css. */
  dots: circle(5, 12, 1.9) + circle(12, 12, 1.9) + circle(19, 12, 1.9),
  play: "M7 4.6v14.8L19.4 12z",
  /** Three quarters of a circle. */
  ring: "M12 4a8 8 0 1 1-8 8",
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
