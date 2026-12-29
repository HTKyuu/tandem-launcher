//! What differs between the operating systems. The rest of the app only knows the
//! modules that are passed on here, and every system has to have all of them with the
//! same functions. A new system gets a folder of its own next to `windows`.
//!
//! What a system can't do at all is left out of its `ABILITIES`. The window then
//! doesn't offer it, and nothing else asks for it either, whatever is saved.

mod measuring;
mod shared;
mod starting;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

/// Tested wherever the tests run.
#[cfg(all(test, not(target_os = "macos")))]
#[path = "macos"]
mod of_macos {
    #[allow(dead_code)]
    mod plain;
}
#[cfg(all(test, not(unix)))]
#[path = "unix"]
mod of_unix {
    #[allow(dead_code)]
    mod hidden;
    #[allow(dead_code)]
    mod sealed;
}

#[cfg(target_os = "linux")]
use linux as system;
#[cfg(target_os = "macos")]
use macos as system;
#[cfg(windows)]
use windows as system;

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
compile_error!("This system has no folder in src/platform yet, see src/platform/mod.rs.");

pub(crate) use system::{
    ABILITIES, ASKS_IN_WINDOW, AUTOSTART, DRAWS_FRAME, ENDS_AT_ONCE, HAS_MENU_BAR, IS_EXPERIMENTAL,
    LOGINS_LOCKED, NAME, NO_GLASS, NO_ROBLOX, NO_WEB_VIEW, OWN_FILES, PUTS_BACK_AT_END, TRAY,
    camera, clock, drawing, folders, lock, login_window, meter, permissions, processes, quiet,
    runtimes, shell, vault, visit,
};

pub use measuring::Meter;
pub use shared::{
    Abilities, Behind, ClientUse, Installed, LockState, Permission, Picture, Press, Reading,
    RuntimeState, WindowSize,
};
pub use starting::Launch;
