import type { Account } from "./state";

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
export function avatar(account: Account): HTMLElement {
  const initial = [...account.displayName][0]?.toUpperCase() ?? "?";
  const element = h("span", { class: "av", "aria-hidden": "true" });
  if (account.avatarUrl !== null && isRobloxPicture(account.avatarUrl)) {
    const picture = h("img", {
      src: account.avatarUrl,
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
