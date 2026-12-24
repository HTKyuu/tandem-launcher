# Tandem Launcher

Starts several of your own Roblox accounts side by side, so you can test your multiplayer game alone. Pick accounts, pick a game, press Play once: they join the same server, each in a Roblox of its own. The ones that only stand there stay hidden and need very little.

It doesn't change Roblox: no modified files, no injected code, no pretended key presses.

## Use it

1. Close all Roblox windows, then start Tandem Launcher.
2. Click the icon at the top right and choose **Add account**. You log in on Roblox's own page. The launcher doesn't read your password, only the login that Roblox gives out afterwards.
3. Choose accounts at the bottom, choose a saved game or paste a place ID or game link, and press **Play**.
4. **Home** shows what is running. You can copy the place ID and game ID there. The **three dots** at an account show or hide its window, let it rejoin or restart, close it, and open **Details** with its processor, memory and graphics use.
5. Drag your main account to the first place in the account list, or move it with Ctrl and the arrow keys. In **Settings**, *Roblox windows* decides which windows you see: *Hide all* (the default), *Only first shown* or *Show all*. That counts for accounts you start next. Hidden ones are muted.

While accounts you started here are running, closing the launcher's window only hides it. It goes on in the tray, because without it a new Roblox window closes the others. Click the tray icon to open it again, or right-click it and choose **Quit**. If you can't find the icon, start the launcher again: that shows the window.

In all other cases closing the window quits the launcher, also if a Roblox window is open that you started yourself. Quitting never closes your Roblox windows: hidden ones come back to the taskbar, minimized. Quit the launcher before updating or uninstalling it.

## Limits

- Windows only. Tested on Windows 11.
- If Roblox was open before the launcher, close Roblox once. Until then the launcher can't start accounts.
- Don't open Roblox yourself while an account is starting: the launcher could take that window for the account's.
- If Roblox doesn't tell within a minute which server the first account is in, the others join any server. The launcher says so.
- Up to 50 accounts, as many of them at once as your PC has room for. **Home** says about how many more fit, and Play asks before it starts too many.
- A hidden account needs about 200 to 350 MB of memory, no graphics power and little processor time, but Windows reserves about 1.5 GB for each. So many accounts need a big page file. While it joins, an account needs up to 3 GB for a moment. This was measured with one hidden account for 2 minutes, not with 50.
- Roblox kicks accounts that stand idle for 20 minutes. The launcher then says **Kicked for idling**. *Rejoin after an idle kick* in Settings lets them join again, and is off by default. The launcher recognizes such a kick from reports about Roblox, it hasn't been tried with a real one.
- The app isn't signed, so Windows may warn you when you install it.

## Your data

Everything is saved only on this PC, in `%APPDATA%\com.tandemlauncher.app`:

- `state.json`: account names, games and settings.
- `sessions.json`: your logins, encrypted by Windows so that only your Windows user can read them. This doesn't protect them from malware that runs as you.
- `roblox-is-muted`: empty, and only there while hidden accounts are muted. If the PC is switched off meanwhile, the next start sees that Roblox needs its sound back.

If one of them is damaged, it is kept as a copy with `.bad` in its name. The launcher's window keeps its browser files in `%LOCALAPPDATA%\com.tandemlauncher.app`.

The window for logging in uses a temporary folder in `%TEMP%\tandem-launcher-login`. It holds the Roblox login while you log in. It is deleted after the login, or at the launcher's next start if that didn't work. If you remove the launcher before that, the folder stays, and you can delete it yourself.

Logins are only ever sent to Roblox. **Sign out**, the door next to an account at the top right or the button in Settings, deletes an account and its login from the two files above. After uninstalling, your saved logins stay on this PC unless you tick `Delete the application data` in the uninstaller.

## Build it

You need [Node.js](https://nodejs.org) 24 (24.15 or newer), [Rust](https://rustup.rs) and the C++ build tools of Visual Studio.

```
npm ci
npm run tauri build
```

The installer is then in `src-tauri/target/release/bundle/nsis`. It installs for your Windows user only and needs no administrator rights. The first build downloads NSIS, which makes the installer.

To work on it, use `npm run tauri dev`. The tests run with `npm test` and, in `src-tauri`, `cargo test`. After changing dependencies, `npm run licenses` writes `THIRD-PARTY.md` again.

## Not made by Roblox

Tandem Launcher is not made by, connected with or approved by Roblox. Roblox doesn't officially support several windows at once and can change that at any time. Use it at your own risk and follow Roblox's terms of use.

## License

Copyright 2026 HTKyuu. The launcher is under the [PolyForm Noncommercial License 1.0.0](LICENSE.md). In short, and only the license itself counts:

- You may use, change and share it for anything that isn't commercial. Whoever gets a copy from you also has to get the license and its `Required Notice`.
- Commercial use needs my permission first. That can include testing a game you earn money with.
- The license doesn't cover the name "Tandem Launcher" and the logo. If you share a changed version, give it its own name and logo.

The parts by others keep their own licenses. They are all in [THIRD-PARTY.md](THIRD-PARTY.md).

## Made with

The app uses [Onest](https://github.com/simpals/onest), licensed under the SIL Open Font License 1.1. The license is in `src/fonts/LICENSE.txt`. Dropdowns, menus and the slider behave as they should thanks to [Zag](https://zagjs.com), under the MIT license.
