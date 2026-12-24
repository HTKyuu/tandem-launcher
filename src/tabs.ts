import { h } from "./dom";
import { icon } from "./icons";

const labels = {
  home: "Home",
  games: "Games",
  friends: "Friends",
  performance: "Performance",
  settings: "Settings",
};

export type Tab = keyof typeof labels;

const all = Object.keys(labels) as Tab[];

/** The tabs on the left and the empty page of each of them. Calls `opened` with
 * the open tab, now and whenever one is opened. */
export function tabs(opened = (_tab: Tab) => {}) {
  const page = (tab: Tab) => {
    const props = { id: `page-${tab}`, role: "tabpanel", "aria-labelledby": `tab-${tab}` };
    return h("section", { class: "page", ...props });
  };
  const panels: Record<Tab, HTMLElement> = {
    home: page("home"),
    games: page("games"),
    friends: page("friends"),
    performance: page("performance"),
    settings: page("settings"),
  };

  const buttons = all.map((tab) =>
    h(
      "button",
      {
        type: "button",
        role: "tab",
        id: `tab-${tab}`,
        "aria-controls": `page-${tab}`,
        onclick: () => open(tab),
      },
      icon(tab),
      labels[tab],
    ),
  );

  function open(tab: Tab): void {
    // The light behind the open one glides there.
    nav.dataset.at = String(all.indexOf(tab));
    all.forEach((other, i) => {
      const isOpen = other === tab;
      buttons[i].setAttribute("aria-selected", String(isOpen));
      buttons[i].tabIndex = isOpen ? 0 : -1;
      panels[other].hidden = !isOpen;
    });
    opened(tab);
  }

  function onkeydown(event: KeyboardEvent): void {
    const now = buttons.findIndex((button) => button === event.target);
    const next = {
      ArrowDown: (now + 1) % all.length,
      ArrowUp: (now + all.length - 1) % all.length,
      Home: 0,
      End: all.length - 1,
    }[event.key];
    if (next === undefined) return;
    event.preventDefault();
    open(all[next]);
    buttons[next].focus();
  }

  const props = {
    class: "tabs",
    role: "tablist",
    "aria-orientation": "vertical",
    "aria-label": "Pages",
    onkeydown,
  };
  const nav = h("div", props, ...buttons);
  open("home");
  return { nav, panels, open };
}
