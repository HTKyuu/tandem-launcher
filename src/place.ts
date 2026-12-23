/**
 * The place id in what a person typed, or null. The same rules as `parse_place`
 * in link.rs. Finds the saved game that belongs to it, and Play is off without
 * one. Whether a text is accepted is up to Rust: `play` and `add_game` return it.
 */
export function placeIn(text: string): number | null {
  const typed = text.trim();
  if (/^\d+$/.test(typed)) return placeId(typed);

  const link = robloxLink(typed);
  if (!link || isPrivate(link)) return null;
  return link.path[0] === "games" ? placeId(link.path[1] ?? "") : null;
}

/** Whether it is a link to a private server, which can't be joined yet. */
export function isPrivateServer(text: string): boolean {
  const link = robloxLink(text.trim());
  return link !== null && isPrivate(link);
}

type Link = { path: string[]; query: URLSearchParams };

function robloxLink(typed: string): Link | null {
  const link = URL.parse(/^https?:\/\//i.test(typed) ? typed : `https://${typed}`);
  if (!link || !isRoblox(link)) return null;
  const path = link.pathname.split("/").slice(1);
  // A part like `de` or `pt-br`.
  if (/^[a-z]{2}(-[a-z]{2})*$/i.test(path[0])) path.shift();
  return { path, query: link.searchParams };
}

function isPrivate({ path, query }: Link): boolean {
  const sharesAServer =
    /^share\/?$/.test(path.join("/")) &&
    query.getAll("type").some((type) => type.toLowerCase() === "server");
  return sharesAServer || query.getAll("privateServerLinkCode").some((code) => code !== "");
}

function placeId(digits: string): number | null {
  const id = /^\d+$/.test(digits) ? Number(digits) : 0;
  return id >= 1 && id <= Number.MAX_SAFE_INTEGER ? id : null;
}

function isRoblox({ hostname, port, username, password }: URL): boolean {
  return /(^|\.)roblox\.com$/.test(hostname) && port + username + password === "";
}
