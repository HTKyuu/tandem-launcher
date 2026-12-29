//! macOS 14 and newer. Nothing here changes Roblox: it is opened like any other
//! program, and told what to do through what macOS offers every app.
//!
//! What is only arithmetic is in `plain` and `sealed`, so that it is tested on every
//! system.

pub mod camera;
pub mod clock;
pub mod drawing;
pub mod folders;
pub mod lock;
pub mod login_window;
pub mod meter;
pub mod permissions;
pub mod plain;
pub mod processes;
pub mod quiet;
pub mod sealed;
pub mod shell;
pub mod sound;
pub mod vault;
pub mod visit;
mod windows;

use super::Abilities;

pub const ABILITIES: Abilities = Abilities {
    // They would have to be written into Roblox's app, which is signed.
    graphics_flags: false,
    // macOS has no such limit for other programs.
    ram_limit: false,
    // Only by recording what the app plays, which a launcher shouldn't ask for.
    mute: false,
    // No app may make the window of another one see-through.
    unseen_visits: false,
};

pub const NAME: &str = "macOS";
/// How the settings call it.
pub const AUTOSTART: &str = "Open at login";
/// Where the app goes when its window is closed.
pub const TRAY: &str = "Menu bar";
pub const NO_GLASS: &str = "Reduce transparency is on in macOS";
/// Nobody has tried it with real accounts yet.
pub const IS_EXPERIMENTAL: bool = true;
/// macOS ends the process itself: what comes after the window has run is never
/// reached, and Quit in the Dock ends the app without asking it.
pub const ENDS_AT_ONCE: bool = true;
/// The app has its menus at the top of the screen, and the system draws the buttons
/// of the window at its left.
pub const HAS_MENU_BAR: bool = true;
