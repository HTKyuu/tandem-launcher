//! Windows 10 and 11.

pub mod camera;
pub mod clock;
pub mod drawing;
pub mod folders;
pub mod lock;
pub mod login_window;
pub mod meter;
pub mod permissions;
pub mod processes;
pub mod quiet;
pub mod shell;
pub mod sound;
pub mod vault;
pub mod visit;

use super::Abilities;

pub const ABILITIES: Abilities = Abilities {
    graphics_flags: true,
    ram_limit: true,
    mute: true,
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
pub const HAS_MENU_BAR: bool = false;
