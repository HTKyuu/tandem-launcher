//! What is behind the window's own drawing.

use gpui::{Window, WindowBackgroundAppearance};
use objc2_app_kit::NSWorkspace;

use crate::platform::Behind;
use crate::platform::permissions::open_settings;

pub fn put_behind(window: &Window, behind: Behind, _is_dark: bool) {
    window.set_background_appearance(match behind {
        Behind::Solid => WindowBackgroundAppearance::Opaque,
        Behind::Glass => WindowBackgroundAppearance::Blurred,
        Behind::Clear => WindowBackgroundAppearance::Transparent,
    });
}

/// Whether macOS blurs at all: not with "Reduce transparency".
pub fn windows_transparency() -> bool {
    !NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceTransparency()
}

/// Opens the page of the system settings with "Reduce transparency".
pub fn open_transparency_settings() {
    open_settings("com.apple.preference.universalaccess?Seeing_Display");
}
