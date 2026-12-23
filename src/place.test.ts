import { expect, test } from "vitest";
import { isPrivateServer, placeIn } from "./place";

// The same cases as for parse_place in link.rs.
test.each([
  ["  4820173365 ", 4820173365],
  ["9007199254740991", 9007199254740991],
  ["https://www.roblox.com/games/1818/Crossroads", 1818],
  ["https://www.roblox.com/de/games/1818", 1818],
  ["https://www.roblox.com/pt-br/games/1818/x", 1818],
  ["  https://www.roblox.com/games/1818/x?a=b#c  ", 1818],
  ["http://www.roblox.com/games/1818", 1818],
  ["www.roblox.com/games/1818/x", 1818],
  ["roblox.com/games/1818", 1818],
  ["HTTPS://WWW.ROBLOX.COM/games/1818", 1818],
  ["https://web.roblox.com:443/games/1818/", 1818],
  ["https://www.roblox.com/games/1818?privateServerLinkCode=", 1818],
])("%s is a place", (text, id) => {
  expect(placeIn(text)).toBe(id);
});

test.each([
  "",
  "   ",
  "hello",
  "0",
  "-5",
  "+5",
  "12 34",
  "99999999999999999999999",
  "9007199254740992",
  "9007199254740993",
  "https://www.roblox.com/games/9007199254740992",
  "https://evil.example/games/1818",
  "https://evilroblox.com/games/1818",
  "https://roblox.com.evil.example/games/1818",
  "https://www.roblox.com@evil.example/games/1818",
  "https://user@www.roblox.com/games/1818",
  "https://:pw@www.roblox.com/games/1818",
  "https://www.roblox.com:8443/games/1818",
  "ftp://www.roblox.com/games/1818",
  "roblox-player:1",
  "https://www.roblox.com/",
  "https://www.roblox.com/games/",
  "https://www.roblox.com/games/0",
  "https://www.roblox.com/games/+5",
  "https://www.roblox.com/games/abc",
  "https://www.roblox.com/users/1818",
  "https://www.roblox.com/users/games/1818",
  "https://www.roblox.com/share?code=abc&type=ExperienceInvite",
  "https://evil.example/share?code=abc&type=Server",
  "https://evil.example/games/1?privateServerLinkCode=9",
])("%s is none", (text) => {
  expect(placeIn(text)).toBeNull();
  expect(isPrivateServer(text)).toBe(false);
});

test.each([
  "https://www.roblox.com/games/1818/x?privateServerLinkCode=9",
  "roblox.com/games/1818?a=b&privateServerLinkCode=9",
  "https://www.roblox.com/share?code=abc&type=Server",
  "https://www.roblox.com/share?type=server&code=abc",
  "www.roblox.com/share/?code=abc&type=SERVER",
])("%s is a private server", (text) => {
  expect(placeIn(text)).toBeNull();
  expect(isPrivateServer(text)).toBe(true);
});
