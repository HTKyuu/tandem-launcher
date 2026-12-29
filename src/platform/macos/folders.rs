//! Where things are.

use std::env;
use std::path::PathBuf;

/// Where apps save their things.
pub fn data() -> PathBuf {
    library().join("Application Support")
}

/// The person's own folder.
pub fn home() -> Option<String> {
    env::home_dir()?.into_os_string().into_string().ok()
}

/// Roblox's own folder, with its settings.
pub fn roblox() -> PathBuf {
    library().join("Roblox")
}

/// Where Roblox writes its logs.
pub fn roblox_logs() -> PathBuf {
    library().join("Logs/Roblox")
}

fn library() -> PathBuf {
    env::home_dir()
        .expect("macOS gives everyone a folder")
        .join("Library")
}
