//! Showing and hiding the app's own window.

use std::sync::Arc;

use gpui::Window;
use image::RgbaImage;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::desk::{ICON, ICON_SIZE, has_tray};
use crate::platform::linux::x11;

/// On Wayland no app can hide its window, and without a tray nobody would find it
/// again. Then it is only minimized.
pub fn hide(window: &Window) {
    let hidden = own(window)
        .filter(|_| has_tray())
        .and_then(|number| x11::with(|x| x.withdraw_one(number)));
    if hidden.is_none() {
        window.minimize_window();
    }
}

/// Also one that is minimized. It still has to be activated.
pub fn show(window: &Window) {
    if let Some(number) = own(window) {
        x11::with(|x| x.show_one(number));
    }
}

/// Whether `show` and activating are enough to see it again. On Wayland the desktop only
/// says that the window would like to be seen, so another one has to take its place.
pub fn can_come_back(window: &Window) -> bool {
    window.is_window_active() || own(window).is_some()
}

/// For desktops on X11 that don't know the app, as with an AppImage.
pub fn icon() -> Option<Arc<RgbaImage>> {
    let mut pixels = ICON.to_vec();
    for argb in pixels.as_chunks_mut::<4>().0 {
        argb.rotate_left(1);
    }
    let size = ICON_SIZE.unsigned_abs();
    RgbaImage::from_raw(size, size, pixels).map(Arc::new)
}

/// None on Wayland.
fn own(window: &Window) -> Option<u32> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Xcb(handle) => Some(handle.window.get()),
        RawWindowHandle::Xlib(handle) => handle.window.try_into().ok(),
        _ => None,
    }
}

/// Only macOS has keys for the window that is in front, whichever of the app it is.
pub fn close_other(_: &Window) -> bool {
    false
}

pub fn minimize_other(_: &Window) -> bool {
    false
}

/// What is on the screen of it, for the demo.
#[cfg(feature = "demo")]
pub fn picture(window: &Window) -> Option<RgbaImage> {
    let number = own(window)?;
    let mut picture = x11::with(|x| x.picture(number))?;
    for pixel in picture.bgra.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    RgbaImage::from_raw(picture.width, picture.height, picture.bgra)
}
