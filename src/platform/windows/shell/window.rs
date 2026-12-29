//! Showing and hiding the app's own window.

use std::sync::Arc;

use gpui::Window;
use image::RgbaImage;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{IsIconic, SW_HIDE, SW_RESTORE, SW_SHOW, ShowWindow};

/// The program brings its own.
pub fn icon() -> Option<Arc<RgbaImage>> {
    None
}

/// Whether `show` and activating are enough to see it again.
pub fn can_come_back(_: &Window) -> bool {
    true
}

pub fn hide(window: &Window) {
    if let Some(handle) = hwnd(window) {
        // SAFETY: the handle is that of a window that is still there.
        let _ = unsafe { ShowWindow(handle, SW_HIDE) };
    }
}

/// Also one that is minimized. It still has to be activated.
pub fn show(window: &Window) {
    if let Some(handle) = hwnd(window) {
        // SAFETY: the handle is that of a window that is still there.
        unsafe {
            let how = if IsIconic(handle).as_bool() {
                SW_RESTORE
            } else {
                SW_SHOW
            };
            let _ = ShowWindow(handle, how);
        }
    }
}

pub(super) fn hwnd(window: &Window) -> Option<HWND> {
    // There is another method with this name on it.
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut _)),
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
