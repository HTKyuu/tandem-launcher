//! Where things are.

use std::env;
use std::path::{Path, PathBuf};

/// Where apps save their things.
pub fn data() -> PathBuf {
    env::var_os("APPDATA")
        .expect("Windows always sets it")
        .into()
}

/// The person's own folder.
pub fn home() -> Option<String> {
    env::var("USERPROFILE").ok()
}

/// Roblox's own folder, with its settings. Without it Roblox isn't installed, which
/// starting it reports.
pub fn roblox() -> PathBuf {
    let local = env::var_os("LOCALAPPDATA").unwrap_or_default();
    Path::new(&local).join("Roblox")
}

/// Where Roblox writes its logs.
pub fn roblox_logs() -> PathBuf {
    roblox().join("logs")
}
