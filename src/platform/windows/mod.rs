//! Windows 10 and 11.

pub mod camera;
pub mod clock;
mod cores;
pub mod drawing;
mod flush;
pub mod folders;
pub mod lock;
pub mod login_window;
pub mod meter;
pub mod permissions;
pub mod processes;
pub mod quiet;
pub mod runtimes;
pub mod shell;
mod sound;
pub mod vault;
pub mod visit;

use super::Abilities;

pub const ABILITIES: Abilities = Abilities {
    graphics_flags: true,
    vulkan: true,
    ram_limit: true,
    one_core: true,
    save_ram: false,
    unseen_visits: true,
};

pub const NAME: &str = "Windows";
/// How the settings call it.
pub const AUTOSTART: &str = "Start with Windows";
/// Where the app goes when its window is closed.
pub const TRAY: &str = "Tray";
pub const NO_GLASS: &str = "Transparency effects are off in Windows";
pub const IS_EXPERIMENTAL: bool = false;
/// The app goes on after its window has run, and Windows tells it before it ends.
pub const ENDS_AT_ONCE: bool = false;
/// It only ends Tandem without asking when it ends everything else too.
pub const PUTS_BACK_AT_END: bool = false;
pub const HAS_MENU_BAR: bool = false;
/// The app draws the edges and buttons of its window itself.
pub const DRAWS_FRAME: bool = false;
/// The system has no question of its own for an app, so the window asks.
pub const ASKS_IN_WINDOW: bool = false;
/// Every account has its own files of Roblox, so none has to be put back.
pub const OWN_FILES: bool = false;
pub const LOGINS_LOCKED: &str =
    "Windows didn't open your saved logins. Restart Tandem Launcher and try again.";
pub const NO_ROBLOX: &str = "Roblox isn't installed.";
pub const NO_WEB_VIEW: &str = "The login page needs WebView2 from Microsoft. Install it first.";
