//! macOS 14 and newer. Nothing here changes Roblox's program: it is opened like any other
//! one, and told what to do through what macOS offers every app. Only the file with its
//! flags is in its app, see `processes::current_version`.
//!
//! What is only arithmetic is in `plain`, so that it is tested on every system.

pub mod camera;
pub mod drawing;
pub mod folders;
mod graphics;
pub mod lock;
pub mod login_window;
pub mod meter;
pub mod permissions;
pub mod plain;
pub mod processes;
pub mod quiet;
pub mod runtimes;
pub mod shell;
pub mod vault;
pub mod visit;
mod windows;

use super::Abilities;
pub use super::unix::clock;

pub const ABILITIES: Abilities = Abilities {
    graphics_flags: true,
    // Roblox draws with Metal there.
    vulkan: false,
    // Only the system itself may limit another program (`memorystatus_control` asks for
    // root), and no app can have the memory of another one compressed or swapped.
    ram_limit: false,
    // macOS decides itself where a program runs.
    // macOS has nothing for that. With an Apple chip it even ignores the hints.
    one_core: false,
    save_ram: true,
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
/// So nothing waits for the next start either.
pub const PUTS_BACK_AT_END: bool = true;
/// The app has its menus at the top of the screen, and the system draws the buttons
/// of the window at its left.
pub const HAS_MENU_BAR: bool = true;
/// The app draws the edges and buttons of its window itself.
pub const DRAWS_FRAME: bool = false;
/// The system has no question of its own for an app, so the window asks.
pub const ASKS_IN_WINDOW: bool = false;
/// Every account has its own files of Roblox, so none has to be put back.
pub const OWN_FILES: bool = false;
pub const LOGINS_LOCKED: &str =
    "The Keychain didn't open your saved logins. Restart Tandem Launcher and allow it.";
pub const NO_ROBLOX: &str = "Roblox isn't installed.";
pub const NO_WEB_VIEW: &str = "The login page can't be shown.";
