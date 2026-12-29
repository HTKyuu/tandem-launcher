//! What is behind the window's own drawing.

use std::env;

use gpui::{Window, WindowBackgroundAppearance};

use crate::platform::Behind;

pub fn put_behind(window: &Window, behind: Behind, _is_dark: bool) {
    // The corners are round, so even a solid window has something behind it.
    window.set_background_appearance(match behind {
        Behind::Glass => WindowBackgroundAppearance::Blurred,
        Behind::Solid | Behind::Clear => WindowBackgroundAppearance::Transparent,
    });
}

/// Whether the desktop blurs what is behind a window, if that asks for it.
pub fn windows_transparency() -> bool {
    let desktop = env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    desktop
        .split(':')
        .any(|one| one.eq_ignore_ascii_case("KDE"))
}

/// There is no such page: a desktop either can do it or not.
pub fn open_transparency_settings() {}
