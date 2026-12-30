//! Linux, on X11 and Wayland. There is no Roblox for Linux itself: it runs in Sober,
//! Cordial, Nightcap or Mocktail, which the person installs. Nothing here changes any of
//! them.

pub mod camera;
mod cards;
mod cordial;
mod cores;
pub mod drawing;
mod flatpak;
pub mod folders;
pub mod lock;
pub mod login_window;
mod memory;
pub mod meter;
mod mocktail;
mod network;
mod nvidia;
pub mod permissions;
pub mod processes;
pub mod quiet;
pub mod runtimes;
pub mod shell;
mod sober;
mod tree;
#[cfg(test)]
mod trial;
pub mod vault;
pub mod visit;
mod x11;

use std::fs::{self, DirBuilder, Permissions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;

use super::Abilities;
pub use super::unix::clock;

pub const ABILITIES: Abilities = Abilities {
    // Where every account has its own files. What a runtime can't do is in its hint.
    graphics_flags: true,
    // What Roblox runs in decides that.
    vulkan: false,
    // With swap and systemd, see `memory`. Otherwise the settings say what is missing.
    ram_limit: true,
    one_core: true,
    save_ram: false,
    // Nobody can make a window see-through for others everywhere.
    unseen_visits: false,
};

pub const NAME: &str = "Linux";
/// How the settings call it.
pub const AUTOSTART: &str = "Open at login";
/// Where the app goes when its window is closed.
pub const TRAY: &str = "Tray";
pub const NO_GLASS: &str = "Only KDE Plasma blurs what is behind a window";
/// Nobody has tried it with real accounts yet.
pub const IS_EXPERIMENTAL: bool = true;
pub const ENDS_AT_ONCE: bool = false;
/// Roblox may stay when only the app gets a signal, so nothing waits for the next start.
pub const PUTS_BACK_AT_END: bool = true;
/// The system draws no menus and no buttons for the app.
pub const HAS_MENU_BAR: bool = false;
/// The app draws the edges and buttons of its window itself.
pub const DRAWS_FRAME: bool = true;
/// The system has no question of its own for an app, so the window asks.
pub const ASKS_IN_WINDOW: bool = true;
/// Every account has its own files of Roblox, so none has to be put back.
pub const OWN_FILES: bool = true;
pub const LOGINS_LOCKED: &str = "Your keyring didn't open your saved logins. Unlock it, then \
     restart Tandem Launcher. Or remove the accounts to start over.";
pub const NO_ROBLOX: &str =
    "Install Sober, Cordial, Nightcap or Mocktail first. Roblox needs one of them on Linux.";
pub const NO_WEB_VIEW: &str = "The login page needs WebKitGTK 4.1. Install it first.";

/// Makes a folder that nobody else on this computer can look into.
fn private_folder(folder: &Path) -> io::Result<()> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    // It could have been there already.
    fs::set_permissions(folder, Permissions::from_mode(0o700))
}
