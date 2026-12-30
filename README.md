<div align="center">

# Tandem Launcher

<a href="https://github.com/HTKyuu/tandem-launcher/releases/latest"><img alt="Download for Windows" src="https://img.shields.io/badge/Windows-Download-007ec6?style=for-the-badge&amp;labelColor=555555&amp;logoColor=white&amp;logo=data%3Aimage%2Fsvg%2Bxml%3Bbase64%2CPHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCAyNCAyNCIgZmlsbD0iI2ZmZiI%2BPHBhdGggZD0iTTEgMWgxMC41djEwLjVIMXpNMTIuNSAxSDIzdjEwLjVIMTIuNXpNMSAxMi41aDEwLjVWMjNIMXpNMTIuNSAxMi41SDIzVjIzSDEyLjV6Ii8%2BPC9zdmc%2B"></a>
<a href="https://github.com/HTKyuu/tandem-launcher/releases/latest"><img alt="Test version for Mac" src="https://img.shields.io/badge/Mac-Test_version-4b2e83?style=for-the-badge&amp;labelColor=555555&amp;logoColor=white&amp;logo=apple"></a>
<a href="https://github.com/HTKyuu/tandem-launcher/releases"><img alt="Downloads of all versions together" src="https://img.shields.io/github/downloads/HTKyuu/tandem-launcher/total?style=for-the-badge&amp;label=Downloads&amp;labelColor=555555&amp;color=44cc11&amp;logo=data%3Aimage%2Fsvg%2Bxml%3Bbase64%2CPHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCAyNCAyNCIgZmlsbD0iI2ZmZiI%2BPHBhdGggZD0iTTEwIDJoNHY5aDVsLTcgNy03LTdoNXpNMyAxOWgxOHYzSDN6Ii8%2BPC9zdmc%2B"></a>
<a href="https://discord.gg/N3NQwtSFQu"><img alt="Join the Discord server" src="https://img.shields.io/badge/Discord-Join-5865f2?style=for-the-badge&amp;labelColor=555555&amp;logoColor=white&amp;logo=discord"></a>
<a href="https://github.com/HTKyuu/tandem-launcher/stargazers"><img alt="Give it a star on GitHub" src="https://img.shields.io/badge/GitHub-Star-fe7d37?style=for-the-badge&amp;labelColor=555555&amp;logoColor=white&amp;logo=github"></a>

</div>

Starts several of your own Roblox accounts side by side, so you can test your multiplayer game alone. Pick accounts, pick a game, press Play once: each joins in a Roblox of its own, all in the same server if you want. The ones that only stand there stay hidden and need very little.

It runs on **Windows**, and there are first **test versions for Mac and Linux**. What is different there is in [On a Mac](#on-a-mac) and [On Linux](#on-linux), and marked in the text.

It doesn't change Roblox's program and puts no code into it. It only presses keys or clicks in a game if you set up an [automation](#automations) for that. While an account starts, some settings of Roblox are different for a few seconds, and on Windows the file with Roblox's own login is locked while accounts run. See [What hidden accounts do differently](#what-hidden-accounts-do-differently) and [Several accounts and one login file](#several-accounts-and-one-login-file).

## Download

It is free and needs no administrator rights.

### Windows

1. Open the [newest release](https://github.com/HTKyuu/tandem-launcher/releases/latest) and download the file that ends in `setup.exe`.
2. Start it. The app isn't signed, so Windows may show a blue warning. If you want to go on, choose **More info** and then **Run anyway**.

### Mac (test version)

For macOS 14 and newer, on Apple chips and Intel. Starting one Roblox account and hiding it was tried on a real Mac. **Several accounts at once weren't tried yet**, and neither was what is new in 0.13.0.

1. Open the [newest release](https://github.com/HTKyuu/tandem-launcher/releases/latest) and download the file that ends in `.dmg`.
2. Open it and drag the app to Applications.
3. Start the app. It isn't signed, so macOS blocks it. If you want to go on, open **System Settings > Privacy & Security** and choose **Open Anyway**.
4. macOS may ask whether the app may use the keychain. The key for your logins is kept there, so without it the launcher can't save or read them.

### Linux (test version)

For computers with an Intel or AMD processor (x86_64), on Wayland and X11. It opens and passes its tests, but **nobody has tried it with Roblox accounts yet**.

1. Install what Roblox runs in. There is no Roblox for Linux itself, and the launcher doesn't bring one: get [Sober](https://sober.vinegarhq.org), [Cordial](https://github.com/luohoa97/cordial), [Nightcap](https://github.com/CoderDayton/nightcap) or [Mocktail](https://github.com/komaruworld/mocktail), and open it once by itself, so that it can download Roblox.
2. Open the [newest release](https://github.com/HTKyuu/tandem-launcher/releases/latest) and download one of these.
   - The file that ends in `.deb`, for Ubuntu 22.04, Debian 12 and newer. Install it with `sudo apt install ./tandem-launcher_….deb`.
   - The file that ends in `.AppImage`, for all others, for example Fedora and Arch. Allow it to run in its properties, or with `chmod +x`, and open it.
3. The window for logging in needs WebKitGTK 4.1. The `.deb` brings it along. Otherwise install `webkit2gtk4.1` (Fedora) or `webkit2gtk-4.1` (Arch).
4. Your logins are encrypted with a key in the keyring of your desktop, which may ask for its password. Without a keyring, like GNOME Keyring or KWallet, the launcher can't save them. If you change to a desktop with another keyring, it says that it can't read them and leaves them as they are. Go back to the old one, or remove the accounts and log in again.

## Use it

1. Close all Roblox windows, then start Tandem Launcher.
2. Click the icon at the top right and choose **Add account**. **Show all** opens a list of all of them, with a search. You log in on Roblox's own page. The launcher doesn't read your password, only the login that Roblox gives out afterwards.
3. Add a game in **Games** with its place ID or link. Then choose accounts, the game and a server at the bottom, and press **Play**. *Random* lets Roblox choose the server. For a private server, press **Add server** under its game and paste the link, then all accounts can go there.
4. **Home** shows what is running. You can copy the place ID and game ID there. The **three dots** at an account show or hide its window, let it rejoin or restart, close it, and open **Details** with its processor, memory and graphics use. On a Mac graphics use has no memory of its own, because all of it is shared, and on Linux it is only there if the driver tells it.
5. **Performance** shows what all accounts use together, and each of them in a table.
6. **Friends** makes accounts friends with each other: select them and press **Make friends**. Friends that are there already are skipped.
7. **Avatar** dresses your accounts in free items that Roblox itself made: select accounts, pick items and press **Wear**. An account that doesn't have one yet gets it, always for 0 Robux. An item only takes the place of the same part. **Save preset** keeps what you picked as an outfit, and an outfit takes the place of everything an account wears.
8. **Automation** presses keys and clicks in your accounts every 1, 5 or 10 minutes, also in hidden ones, for example so that they aren't kicked for idling. See [Automations](#automations).
9. Drag your main account to the first place in the account list, or move it with Ctrl (Cmd on a Mac) and the arrow keys. In **Settings**, *Same server* puts accounts you start together into one server, and is off by default. *Roblox windows* decides which windows you see: *Hide all* (the default), *Only first shown* or *Show all*. *Roblox sound* below it is on *Muted* by default, which turns the sound of all accounts off, also of shown ones: Roblox then starts with its volume at 0, and voice chat too. Both count for accounts you start next.
10. *Streamer mode* in **Settings** shows only the first letter of your accounts' names. Their pictures stay.
11. *Developer mode* in **Settings** adds **Logs** to the three dots of an account: when it joined or was kicked, and what your game's scripts print, warn and get wrong on its side. *Everything* shows all that Roblox writes down. Logins, your user name on the computer and addresses are left out.
12. *Potato graphics* in **Settings** starts all accounts, also shown ones, with the lowest graphics Roblox allows: no anti-aliasing, no grass, simple textures and models, a gray sky and light that doesn't change. Accounts that run already get it when they rejoin or restart. On a Mac, macOS has to allow it first, see [On a Mac](#on-a-mac).

*When closing* in **Settings** decides what happens when you close the launcher's window:

- **Tray** (the default) only hides it. Click the tray icon to open it again, or right-click it and choose **Quit**. On a Mac it is called **Menu bar**: click the icon at the top of the screen and choose **Open** or **Quit**. If you can't find the icon, start the launcher again: that shows the window. GNOME only shows such icons with an extension.
- **Exit** quits the launcher.

Quitting closes every Roblox that the launcher started, and asks first if there is one. Roblox windows you opened yourself stay open. Quit the launcher before updating or uninstalling it. On a Mac, use **Quit** in the menu or Cmd+Q: **Quit** in the Dock ends the launcher without asking and leaves Roblox open.

## Automations

**Add automation** makes a new one. In it you put together what it does, pick the accounts and switch it on. It runs once right away, and then again and again.

- **Key** presses a key for a moment. Press its value to choose another one: a letter, a number, an arrow, Space, Enter, Tab, Shift, Ctrl or F1 to F12. *← then →* turns the camera a bit and back.
- **Click** clicks on a spot that you pick on a picture of the game. For that the window of one of the selected accounts has to be shown. While you see the picture, that window has the size that all windows get for a click, so the spot is the same one everywhere.
- **Wait** waits up to 60 seconds before the next step.

Good to know:

- On a Mac, macOS has to allow it first: press **Allow** in **Automation**, and switch on Tandem Launcher under *Accessibility* in the system settings. Picking a spot also needs *Screen Recording* there. After that, start the launcher again. After an update you may have to allow it again.
- Roblox only listens to the window in front. So each account's window gets the focus for about a second, one account after another, and a click also takes the mouse for that long. Then you get both back. What you type in that moment can land in Roblox.
- On Linux they need X11, see [On Linux](#on-linux).
- On Windows, a hidden, minimized or covered window is see-through meanwhile, so you don't see it. On a Mac and on Linux it shows up for that moment. One that you can see stays visible, and for a click it gets its other size for a moment.
- An account can only be in one automation that is on. In the others it is gray.
- Accounts that aren't in a game are skipped.
- *Didn't work* at an account means that the system didn't let the launcher press something there, for example because the computer is locked. Whether the game did something with it can't be seen.
- Some games don't allow automations. Look at their rules first.

## What hidden accounts do differently

On Windows every account needs less memory, also a shown one:

- **It draws with Vulkan.** Windows then reserves about 1 GB for it instead of 1.5 GB. For this the launcher writes `ClientSettings\ClientAppSettings.json` next to Roblox's program, with a flag that Roblox allows. Flags you have there yourself stay. With Direct3D, a hidden account would also keep about 330 MB of every place it leaves by a teleport. If one draws with Direct3D all the same and gets much bigger, its window comes up for a second, see-through, below all others and without the focus. Roblox then lets go of that.
- **Its allocator reserves less**, with a variable that only this Roblox gets. That is about 55 MB, measured on Roblox's home screen.
- **It has no crash handler.** Roblox starts a second program for each account that only reports crashes, and needs about 24 MB. The launcher ends it after 15 seconds. So Roblox gets no reports of crashes from accounts you start here.

An account that starts hidden needs less of your computer. On a Mac there are the FPS cap and *Save RAM on macOS*, on Linux the FPS cap, the RAM limit and *One CPU core per account*. On Linux nothing has to be put back afterwards, because each account has its own files.

- **It has an FPS cap**, 15 unless you choose 30 or 60 in **Settings**. For this the launcher changes `FramerateCap` in Roblox's own `GlobalBasicSettings_….xml`. On a Mac that file is in `~/Library/Roblox`.
- **It has a RAM limit (Windows and Linux)**, 150 MB unless you choose another one or *Off*. This one isn't in a file. It ends when you show the window. On Linux the launcher asks the system from time to time to move what the account uses least to the swap. If it needs more, it gets it, and is above the limit for a while. Nothing is moved when less than a quarter of the swap is free.
- **It can stay on one processor core (Windows and Linux)**, with *One CPU core per account* in **Settings**. It is off by default. It then loads slower and leaves the other cores to your game, and Windows reserves about 40 MB less for it. On Linux that wasn't measured. Several accounts share a core if there are more accounts than cores. It ends when you show the window.
- **It saves RAM (Mac)**, unless you turn off *Save RAM on macOS* in **Settings**. This one counts for shown accounts too. It then draws with a lower resolution and opens with the smallest window Roblox has, 800x600. macOS also gets back at once what it doesn't need anymore. For the window the launcher changes `StartScreenSize`, `StartMaximized` and `Fullscreen` in Roblox's own `GlobalBasicSettings_….xml`. The others are switches that only count for this start.

*Roblox sound* in **Settings** uses the second file too, for hidden and shown accounts. *Potato graphics* writes its flags into the first one, on a Mac in `Roblox.app/Contents/MacOS`.

Both files get back what they had some seconds after Roblox has started (later if Roblox updates first), or when the launcher starts the next time if it was ended in between. Roblox saves its cap, its volume and on a Mac its window as your own whenever you use such an account. The launcher notices that and gives you yours back. On a Mac it can't tell a window of up to 900x700 that you chose yourself from that of such an account, so that one is undone too while one runs. If you quit the launcher while such an account runs, it does so at its next start.

If you show an account that started hidden, it keeps the cap. Choose **Rejoin server** while it is shown, and it starts without it. The RAM limit counts for every hidden account. Right after Roblox has updated itself, one account can start without Vulkan, the cap, *Muted* and *Save RAM on macOS*: then restart it.

## Several accounts and one login file

On Windows all Roblox windows share one file with a login, `LocalStorage\RobloxCookies.dat` in Roblox's folder. From the sixth account on, an account that joined another game from inside Roblox could turn into the one you started last. So the launcher keeps that file open while accounts run that you started here, and nobody else can open it. It never reads it. Until the last one is closed, Roblox's own app, opened without the launcher, can show you as logged out or forget a new login. Your logins in the launcher aren't affected.

This is new and wasn't proven with many accounts yet. If accounts still get mixed up, please tell us on [Discord](https://discord.gg/N3NQwtSFQu).

## On a Mac

The Mac version is the same app with the same window. This is what differs:

| | Windows | Mac |
|---|---|---|
| Several accounts at once | yes | made for it, not tried with real accounts yet |
| Hiding windows | yes | yes, like **Hide** in the menu |
| *Roblox sound* | yes | yes |
| FPS cap for hidden accounts | yes | yes |
| *Potato graphics* | yes | yes, with your permission |
| RAM limit for hidden accounts | yes | no, macOS lets no app limit another one. *Save RAM on macOS* is there instead |
| One processor core for hidden accounts | yes | no, macOS lets nobody choose that |
| Vulkan | yes | no, Roblox uses Metal there |
| Automations | yes | yes, with your permission. Hidden windows show up for a moment |
| Processor and memory use | yes | yes |
| Graphics use | yes | yes, without memory of its own, because all of it is shared |
| Starts with the computer | *Start with Windows* | *Open at login* |
| Closing the window | goes to the tray | goes to the menu bar |

*Potato graphics* needs *App Management*: Roblox only looks for its graphics flags in its own app, and macOS doesn't let other apps write there. The first time, macOS says that Tandem Launcher was prevented from modifying apps. Press **Allow** at *Potato graphics* in **Settings**, switch on Tandem Launcher there, and start the launcher again. It only writes that one file, and takes it away again some seconds after Roblox has started. Without that permission accounts start with normal graphics. After an update of the launcher you may have to allow it again. It doesn't work if another user of the Mac has installed Roblox. This wasn't tried on a real Mac yet.

There is no RAM limit in MB. *Save RAM on macOS*, *Potato graphics* and the FPS cap make Roblox need less instead, and macOS compresses by itself what a program doesn't use. *Save RAM on macOS* counts for accounts you start next, and never restarts or closes one. How much it saves wasn't measured on a real Mac yet: most on a sharp, large screen, but what the game itself loads stays. The low resolution may break voice chat in Roblox. If you need that, or a large and sharp window, turn it off.

All accounts share Roblox's one folder on a Mac. It isn't known yet whether an account that is sent to another game still is the right one afterwards.

If something doesn't work, please tell us on [Discord](https://discord.gg/N3NQwtSFQu): what you did, your version of macOS, and whether your Mac has an Apple chip or Intel. Never send login links or cookies.

## On Linux

The Linux version is the same app with the same window. Roblox runs in Sober, Cordial, Nightcap or Mocktail, programs that others make. The launcher starts them and doesn't change them. *Open Roblox with* in **Settings** chooses one of those that are installed, for accounts you start next. *Automatic* takes the first of them in this order, and says which one that is. Mocktail and Nightcap, which was made from it, work the same way.

| | With Sober | With Cordial | With Nightcap or Mocktail |
|---|---|---|---|
| Several accounts at once | made for it, not tried with real accounts yet. Needs the package `passt` | made for it, not tried with real accounts yet | made for it, not tried with real accounts yet |
| Logging in | made to use the account you chose, not tried yet | once per account, in Cordial's own window | once per account, in its own window |
| Hiding windows | on X11, and on Wayland where XWayland is there | the same | the same |
| Automations | on X11. Wayland lets no app press keys in another one | the same | the same |
| FPS cap for hidden accounts, *Potato graphics*, *Roblox sound* | yes. The first start of an account can still have sound | the same | the same |
| RAM limit | yes, but not as strict as on Windows. It needs swap and Linux 5.19 or newer with systemd | the same | the same |
| *One CPU core per account* | yes, for hidden accounts | the same | the same |
| Graphics use | with drivers that tell it: AMD, Intel, NVIDIA | the same | the same |

Good to know:

- By itself Sober only opens once. So the launcher gives every account a folder with its own copy of what Sober has downloaded, and its own network if another Sober is open. Your own Sober and its login stay as they are.
- Cordial's window for logging in only opens on Wayland. If you use X11, log in to your computer with Wayland once, and log in with each account there.
- By themselves Nightcap and Mocktail only open once. So the launcher gives every account a folder with its own copy of what yours has downloaded, and of the program itself. Nothing in it is changed. Your own login stays where it is, and yours can be open too. Where the launcher can't do that, as on NixOS, only one account can be open.
- The launcher finds Nightcap and Mocktail as a package or from Flatpak. It finds the AppImage of Nightcap if you let it into the menu when it asks, but not that of Mocktail.
- With Cordial, Nightcap and Mocktail, the launcher reads in Roblox's log whether the right account is logged in, and tells you if it isn't.
- Each account is started so that Linux gives it no memory pages of 2 MB, which are often hardly used, and may keep equal memory of several accounts only once. The second one needs Linux 6.4 and has to be turned on once as root, with `echo 1 > /sys/kernel/mm/ksm/run`. It costs some processor time. How much either saves wasn't measured yet.
- The RAM limit works faster with compressed swap (zram or zswap), because the memory then stays in RAM instead of going to the disk. Fedora has that by default. **Settings** says if yours has none.
- On Wayland no app can hide its own window. So closing the launcher minimizes it there.
- Only KDE Plasma blurs what is behind a see-through window.
- On a computer without a graphics card, the driver of Mesa 23 leaves the window black. That of Mesa 25 works.

If something doesn't work, please tell us on [Discord](https://discord.gg/N3NQwtSFQu): what you did, your distribution and desktop, whether it is Wayland or X11, and what Roblox runs in. Never send login links or cookies.

To remove the launcher, use `sudo apt remove tandem-launcher`, or delete the AppImage. Your accounts and settings stay in the folder that [Your data](#your-data) names. If you want them gone too, use **Sign out** for every account first, and delete that folder afterwards.

## Limits

- Tested on Windows 11. The Mac and Linux versions are tests. What is said here about memory was measured on Windows.
- On Windows, Roblox's login page is shown with WebView2 from Microsoft. Windows 11 has it. If it is missing on Windows 10, install the [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) once.
- On Windows, if Roblox was open before the launcher, close Roblox once. Until then the launcher can't start accounts.
- Don't open Roblox yourself while an account is starting: the launcher could take that window for the account's.
- On Windows and on a Mac, Roblox is always started directly, not through Fishstrap or others like it.
- An account has to be allowed into a private server. If it isn't, Roblox says so in its window. *Rejoin server*, *Restart* and *Auto rejoin* go back to the private server.
- If Roblox wants a verification before an account can join, **Home** says **Needs verification**. Choose **Show window** in the account's menu and do it there.
- With *Same server* on, if Roblox doesn't tell within a minute which server the first account is in, the others join any server. The launcher says so.
- The first account starts alone for a few seconds, until it is clear that Roblox isn't outdated. The others follow every second, or every 5 or 10 seconds with *Start cooldown* in **Settings**. If Roblox says that's too many, all that are left wait, 15 seconds at first and then longer and longer, and then go on by themselves.
- As many accounts at once as your computer has room for. **Performance** says about how many more fit, and Play asks before it starts too many.
- A hidden account needs about 150 MB of memory, no graphics power and about an eighth of a processor core, but Windows reserves about 1 GB for each. So many accounts need a big page file. The longer an account runs, the more it can get, and only a restart gives that back. **Home** marks accounts above the *Memory warning* in **Settings** (2 GB unless you choose 1.5 or 3 GB), and its *Restart* button restarts all of them, one after another. Each also keeps about 160 MB of video memory. While it joins, an account needs up to 3 GB for a moment. This was measured with one hidden account for a few minutes.
- A window that was maximized comes back in its normal size after it was minimized or hidden, on Windows. Otherwise it would stay white.
- If the launcher is ended without quitting, for example in Task Manager, Roblox stays open. On a Mac and on Linux the launcher shows hidden windows again at its next start. On Windows, windows can then turn white when you minimize and open them again. Close that Roblox and start the account again.
- Roblox kicks accounts that stand idle for 20 minutes. An automation that presses something at least every 10 minutes is meant to prevent that. Otherwise the launcher says **Kicked for idling**. *Auto rejoin* in Settings lets them join again, and is off by default. It also counts for lost connections, and for hidden accounts whose Roblox crashes. If the internet is out, it goes on until that is back, otherwise it gives up after three times in a row. It leaves alone who was kicked by the game or whose server was closed, if Roblox's log says so. If it gives no reason, the account joins again.
- Each account sends one friend request per second. If Roblox says that's too many, only that account waits, 15 seconds at first and then longer and longer. After six times in a row it gives up. Roblox doesn't say how much it allows, and these requests aren't in its public documentation, so they can stop working. If Roblox wants a human check, the launcher says so, and you do it on roblox.com.
- **Avatar** also sends about one request per second for each account and waits in the same way. Emotes, backgrounds and items that you only get inside a game aren't in the list.
- The app isn't signed, so Windows may warn you when you install it, and macOS blocks it until you allow it.

## Your data

Everything is saved only on your computer, on Windows in `%APPDATA%\com.tandemlauncher.app`, on a Mac in `~/Library/Application Support/com.tandemlauncher.app`, on Linux in `~/.local/share/com.tandemlauncher.app`:

- `state.json`: account names, games, links of private servers and settings.
- `sessions.json`: your logins, encrypted by Windows so that only your Windows user can read them. On a Mac they are encrypted with a key in your keychain, on Linux with one in your keyring. This doesn't protect them from malware that runs as you.
- `roblox-files-changed`: only there while accounts with an FPS cap or without sound run, with what Roblox's files had before.
- `roblox-is-hidden` (Mac and Linux): which Roblox windows are hidden, so that the next start can show them again if the launcher didn't end normally.
- `sober` (Linux): for each account that you opened with Sober, its own files of Sober. Its login is deleted from there when its Roblox closes.
- `cordial` (Linux): which accounts have logged in to Cordial. The logins themselves are in Cordial's own folder, in a profile named `tandem-` and the number of the account.
- `nightcap` and `mocktail` (Linux): for each account that you opened with one of them, its own files, with its login. Nightcap and Mocktail save that themselves, in a file that isn't encrypted.

If one of them is damaged, it is kept as a copy with `.bad` in its name. Versions before 0.7 also kept browser files in `%LOCALAPPDATA%\com.tandemlauncher.app`. The installer deletes those.

On Windows, the window for logging in uses a temporary folder in `%TEMP%\tandem-launcher-login`. It holds the Roblox login while you log in. It is deleted after the login, or at the launcher's next start if that didn't work. If you remove the launcher before that, the folder stays, and you can delete it yourself. On a Mac and on Linux that window keeps everything only in memory.

Logins are only ever sent to Roblox. **Sign out**, the door next to an account at the top right or the button in the list of all accounts, deletes an account and its login from the two files above, and on Linux its folders of Sober, Nightcap and Mocktail and its Cordial profile. After uninstalling on Windows, your saved logins stay on the PC unless you tick `Delete the application data` in the uninstaller. On a Mac, delete the app and the folder above, and the entry of the launcher in *Keychain Access*.

## Build it

### Windows

You need [Rust](https://rustup.rs), the C++ build tools of Visual Studio with the Windows SDK, and [NSIS](https://nsis.sourceforge.io) for the installer.

```
cargo build --release
makensis installer\tandem.nsi
```

The program and the installer are then in `target/release`. It installs for your Windows user only and needs no administrator rights.

### Mac

You need [Rust](https://rustup.rs) and the Xcode command line tools.

```
rustup target add aarch64-apple-darwin x86_64-apple-darwin
bash scripts/mac/package.sh
```

The app and its DMG are then in `target/mac-package`, for Apple chips and Intel in one. `installer/mac/SIGNING.md` says how to sign it with an Apple account.

### Linux

You need [Rust](https://rustup.rs) and, on Ubuntu 22.04 or newer:

```
sudo apt install build-essential pkg-config libssl-dev libfontconfig-dev libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev squashfs-tools desktop-file-utils curl
bash scripts/linux/package.sh
```

The `.deb` and the AppImage are then in `target/linux-package`. They run on systems that are as new as the one they were made on. `scripts/linux/on-a-screen.sh` runs tests that need windows, on a screen that nobody sees.

### All

What belongs to one system only is in `src/platform`.

The tests run with `cargo test`. `cargo run --features demo --example demo -- "home=usual"` opens the window with made-up accounts, without Roblox and without your data. `src/demo.rs` says what else it can show. After changing dependencies, `node scripts/third-party.mjs` writes `THIRD-PARTY.md` again; that needs [Node.js](https://nodejs.org).

## Not made by Roblox

Tandem Launcher is not made by, connected with or approved by Roblox. Roblox doesn't officially support several windows at once and can change that at any time. Use it at your own risk and follow Roblox's terms of use.

## License

Copyright 2026 HTKyuu. The launcher is under the [PolyForm Noncommercial License 1.0.0](LICENSE.md). In short, and only the license itself counts:

- You may use, change and share it for anything that isn't commercial. Whoever gets a copy from you also has to get the license and its `Required Notice`.
- Commercial use needs my permission first. That can include testing a game you earn money with.
- The license doesn't cover the name "Tandem Launcher" and the logo. If you share a changed version, give it its own name and logo.

The parts by others keep their own licenses. They are all in [THIRD-PARTY.md](THIRD-PARTY.md).

## Made with

The app uses [Onest](https://github.com/simpals/onest), licensed under the SIL Open Font License 1.1. The license is in `assets/fonts/LICENSE.txt`. The window is drawn with [GPUI](https://github.com/zed-industries/gpui), under the Apache License 2.0. `vendor/gpui` is a copy of it with small changes, for animations it can't do by itself.
