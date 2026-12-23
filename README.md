# Tandem Launcher

Starts several of your own Roblox accounts side by side, so you can test your multiplayer game alone. Pick accounts, pick a game, press Play once: they join the same server, each in its own window.

It doesn't change Roblox: no modified files, no injected code, no automation in games.

## Use it

1. Close all Roblox windows, then start Tandem Launcher.
2. Click the icon at the top right and choose **Add account**. You log in on Roblox's own page. The launcher doesn't read your password, only the login that Roblox gives out afterwards.
3. Choose players at the bottom, choose a saved game or enter a place ID or game link, and press **Play**. Without a game the button says **Open Roblox** and does only that.
4. **Home** shows what is running. You can copy the place ID and game ID there and close single windows.

While accounts you started here are running, closing the launcher's window only hides it. It goes on in the tray, because without it a new Roblox window closes the others. Click the tray icon to open it again, or right-click it and choose **Quit**. If you can't find the icon, start the launcher again: that shows the window.

In all other cases closing the window quits the launcher, also if a Roblox window is open that you started yourself. Quitting never closes your Roblox windows. Quit the launcher before updating or uninstalling it.

## Limits

- Windows only. Tested on Windows 11.
- If Roblox was open before the launcher, close Roblox once. Until then the launcher can't start accounts.
- Don't open Roblox yourself while an account is starting: the launcher could take that window for the account's.
- If Roblox doesn't tell within a minute which server the first account is in, the others join any server. The launcher says so.
- Every Roblox window needs its own memory, about 2 to 4 GB.
- Up to 50 accounts.
- The app isn't signed, so Windows may warn you when you install it.

## Your data

Everything is saved only on this PC, in `%APPDATA%\com.tandemlauncher.app`:

- `state.json`: account names, games and settings.
- `sessions.json`: your logins, encrypted by Windows so that only your Windows user can read them. This doesn't protect them from malware that runs as you.

If one of them is damaged, it is kept as a copy with `.bad` in its name. The launcher's window keeps its browser files in `%LOCALAPPDATA%\com.tandemlauncher.app`.

The window for logging in uses a temporary folder in `%TEMP%\tandem-launcher-login`. It holds the Roblox login while you log in. It is deleted after the login, or at the launcher's next start if that didn't work. If you remove the launcher before that, the folder stays, and you can delete it yourself.

Logins are only ever sent to Roblox. **Remove** in Settings deletes an account and its login from the two files above. After uninstalling, your saved logins stay on this PC unless you tick `Delete the application data` in the uninstaller.

## Build it

You need [Node.js](https://nodejs.org) 24 (24.15 or newer), [Rust](https://rustup.rs) and the C++ build tools of Visual Studio.

```
npm ci
npm run tauri build
```

The installer is then in `src-tauri/target/release/bundle/nsis`. It installs for your Windows user only and needs no administrator rights. The first build downloads NSIS, which makes the installer.

To work on it, use `npm run tauri dev`. The tests run with `npm test` and, in `src-tauri`, `cargo test`.

## Not made by Roblox

Tandem Launcher is not made by, connected with or approved by Roblox. Roblox doesn't officially support several windows at once and can change that at any time. Use it at your own risk and follow Roblox's terms of use.

## Font

The app uses [Onest](https://github.com/simpals/onest), licensed under the SIL Open Font License 1.1. The license is in `src/fonts/LICENSE.txt`.
