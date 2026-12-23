import type { Account, Game } from "./state";

type Listener = (event: never) => void;
type Props = Record<string, string | number | boolean | null | Listener>;
type Child = Node | string | null;

/** Creates an element. Strings become text, never HTML. A function is a listener
 * (`onclick`), everything else an attribute: `true` sets it, `false` and `null`
 * leave it out. No `style`, the content security policy blocks it. */
export function h<Tag extends keyof HTMLElementTagNameMap>(
  tag: Tag,
  props: Props = {},
  ...children: Child[]
): HTMLElementTagNameMap[Tag] {
  const element = document.createElement(tag);
  for (const [name, value] of Object.entries(props)) {
    if (typeof value === "function") {
      element.addEventListener(name.slice(2), value as EventListener);
    } else if (value !== null && value !== false) {
      element.setAttribute(name, value === true ? "" : String(value));
    }
  }
  element.append(...children.filter((child) => child !== null));
  return element;
}

/** The account's round picture, or its initial. The name has to stand next to it. */
export const avatar = (account: Account) => picture("av", account.avatarUrl, account.displayName);

/** The same for a game, with round corners. */
export const gamePicture = (game: Game) => picture("th", game.iconUrl, game.name);

function picture(className: string, address: string | null, name: string): HTMLElement {
  const initial = [...name][0]?.toUpperCase() ?? "?";
  const element = h("span", { class: className, "aria-hidden": "true" });
  if (address !== null && isRobloxPicture(address)) {
    const picture = h("img", {
      src: address,
      alt: "",
      draggable: "false",
      onerror: () => element.replaceChildren(initial),
    });
    element.append(picture);
  } else {
    element.append(initial);
  }
  return element;
}

/** The content security policy allows the same pictures. */
export function isRobloxPicture(address: string): boolean {
  const url = URL.parse(address);
  return url?.protocol === "https:" && url.port === "" && url.hostname.endsWith(".rbxcdn.com");
}
