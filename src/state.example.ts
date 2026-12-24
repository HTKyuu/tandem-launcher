// Shows that the types in state.ts are what the Rust side sends: TypeScript
// checks these states against them, and a test in snapshot.rs compares them with
// its own JSON. So the array has to stay plain JSON.
import type { Snapshot } from "./state";

export const examples: Snapshot[] = [
  {
    "accounts": [
      {
        "userId": 1,
        "name": "novabuilds",
        "displayName": "NovaBuilds",
        "avatarUrl": "https://tr.rbxcdn.com/avatar",
        "needsLogin": false
      },
      {
        "userId": 2,
        "name": "tester",
        "displayName": "Tester",
        "avatarUrl": null,
        "needsLogin": true
      }
    ],
    "games": [
      {
        "placeId": 1818,
        "universeId": 13058,
        "name": "Crossroads",
        "iconUrl": "https://tr.rbxcdn.com/icon"
      },
      {
        "placeId": 1819,
        "universeId": 13059,
        "name": "No picture",
        "iconUrl": null
      }
    ],
    "settings": {
      "theme": "dark",
      "style": "tone",
      "sameServer": true,
      "playersOpen": false,
      "selected": [1, 2],
      "lastPlace": 1818,
      "windows": "onlyMain",
      "transparency": 40,
      "potatoGraphics": false,
      "rejoin": true,
      "fpsCap": 15,
      "ramLimit": 150,
      "streamerMode": false,
      "developerMode": false
    },
    "autostart": true,
    "windowsTransparency": true,
    "lock": "held",
    "running": [
      {
        "userId": 1,
        "placeId": 1818,
        "gameId": "0a1b2c3d-4e5f-6789-abcd-000000000001",
        "gameName": "Crossroads",
        "phase": "inGame",
        "message": null,
        "sinceMs": 1766500000000,
        "hidden": false
      },
      {
        "userId": 2,
        "placeId": 1818,
        "gameId": "0a1b2c3d-4e5f-6789-abcd-000000000001",
        "gameName": "Crossroads",
        "phase": "failed",
        "message": "Tester couldn't join the game.",
        "sinceMs": 1766500000001,
        "hidden": true
      },
      {
        "userId": 3,
        "placeId": 4242,
        "gameId": "0a1b2c3d-4e5f-6789-abcd-000000000003",
        "gameName": "Not saved",
        "phase": "joining",
        "message": null,
        "sinceMs": 1766500000002,
        "hidden": true
      },
      {
        "userId": 4,
        "placeId": 4343,
        "gameId": null,
        "gameName": null,
        "phase": "starting",
        "message": null,
        "sinceMs": 1766500000003,
        "hidden": true
      },
      {
        "userId": 5,
        "placeId": null,
        "gameId": null,
        "gameName": null,
        "phase": "inApp",
        "message": null,
        "sinceMs": 1766500000004,
        "hidden": true
      },
      {
        "userId": 6,
        "placeId": 1818,
        "gameId": null,
        "gameName": "Crossroads",
        "phase": "failed",
        "message": "This account hasn't joined yet. Use Show window in its menu to check it.",
        "sinceMs": 1766500000005,
        "hidden": true
      },
      {
        "userId": 7,
        "placeId": 1818,
        "gameId": "0a1b2c3d-4e5f-6789-abcd-000000000001",
        "gameName": "Crossroads",
        "phase": "kicked",
        "message": null,
        "sinceMs": 1766500000006,
        "hidden": true
      },
      {
        "userId": 8,
        "placeId": 1818,
        "gameId": "0a1b2c3d-4e5f-6789-abcd-000000000001",
        "gameName": "Crossroads",
        "phase": "disconnected",
        "message": "The server has shut down",
        "sinceMs": 1766500000007,
        "hidden": true
      }
    ]
  },
  {
    "accounts": [],
    "games": [],
    "settings": {
      "theme": "system",
      "style": "tone",
      "sameServer": false,
      "playersOpen": true,
      "selected": [],
      "lastPlace": null,
      "windows": "hideAll",
      "transparency": 0,
      "potatoGraphics": false,
      "rejoin": false,
      "fpsCap": 15,
      "ramLimit": 150,
      "streamerMode": false,
      "developerMode": false
    },
    "autostart": false,
    "windowsTransparency": false,
    "lock": "busy",
    "running": []
  },
  {
    "accounts": [],
    "games": [],
    "settings": {
      "theme": "light",
      "style": "plain",
      "sameServer": true,
      "playersOpen": true,
      "selected": [],
      "lastPlace": null,
      "windows": "showAll",
      "transparency": 0,
      "potatoGraphics": false,
      "rejoin": false,
      "fpsCap": 15,
      "ramLimit": 150,
      "streamerMode": false,
      "developerMode": false
    },
    "autostart": false,
    "windowsTransparency": false,
    "lock": "busy",
    "running": []
  }
];
