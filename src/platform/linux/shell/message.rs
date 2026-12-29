//! What to say when the app has no window to say it in.

use std::process::{Command, Stdio};

/// The window asks by itself, see `ASKS_IN_WINDOW`. This is only for when it can't.
pub fn ask_to_quit(_running: usize) -> bool {
    true
}

/// The window can't be opened, so there is nothing else to show it in.
pub fn could_not_start() {
    const TITLE: &str = "Tandem Launcher";
    const TEXT: &str = "The window couldn't be opened. It needs a graphics driver with Vulkan.";
    eprintln!("{TITLE}: {TEXT}");
    // Whoever started it from a menu sees this one.
    let _ = Command::new("notify-send")
        .args(["--app-name", TITLE, TITLE, TEXT])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}
