# Tandem Launcher

Starts several of your own Roblox accounts side by side, so you can test your multiplayer game alone. Pick accounts, pick a game, press Play once: all of them join the same server, each in its own window.

It doesn't change Roblox: no modified files, no injected code, no automation in games.

## Use it

1. Close all Roblox windows, then start Tandem Launcher.
2. Click the picture at the top right and choose **Add account**. You log in on Roblox's own page. The launcher never sees your password.
3. Choose players at the bottom, choose a saved game or enter a place ID or game link, and press **Play**. Without a game, only Roblox opens.
4. **Home** shows what is running. You can copy the place ID and game ID there and close single windows.

While Roblox runs, closing the launcher's window only hides it. It goes on in the tray, because without it a new Roblox window closes the others. Click the tray icon to open it again, or right-click it and choose **Quit**. Quitting never closes your Roblox windows.

## Limits

- Windows only. Tested on Windows 11.
- If Roblox was open before the launcher, close Roblox once. Until then the launcher can't start accounts.
- Every Roblox window needs its own memory, about 2 to 4 GB.
- Up to 50 accounts.
- The app isn't signed, so Windows may warn you when you install it.

## Your data

Everything stays on this PC, in `%APPDATA%\com.tandemlauncher.app`:

- `state.json`: account names, games and settings.
- `sessions.json`: your logins, encrypted by Windows so that only your Windows user can read them. This doesn't protect them from malware that runs as you.

The built-in browser keeps its files in `%LOCALAPPDATA%\com.tandemlauncher.app`. Logins are only ever sent to Roblox. **Remove** in Settings deletes an account and its login from this PC.

## Build it

You need [Node.js](https://nodejs.org) 24 (24.15 or newer), [Rust](https://rustup.rs) and the C++ build tools of Visual Studio.

```
npm ci
npm run tauri build
```

The installer is then in `src-tauri/target/release/bundle/nsis`. It installs for your Windows user only and needs no administrator rights. The first build downloads NSIS, the tool that makes the installer.

To work on it, use `npm run tauri dev`. The tests run with `npm test` and, in `src-tauri`, `cargo test`.

## Not made by Roblox

Tandem Launcher is not made by, connected with or approved by Roblox. Roblox doesn't officially support several windows at once and can change that at any time. Use it at your own risk and follow Roblox's terms of use.

## Font

The app uses [Onest](https://github.com/simpals/onest), licensed under the SIL Open Font License 1.1. The license is in `src/fonts/LICENSE.txt`.
