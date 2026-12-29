//! Keeps Roblox drawing with Vulkan after its window was minimized.
//!
//! It then stops for good, and the window stays white, until its size changes. So
//! a minimized window gets another size to come back with: one pixel higher or
//! lower. One that was maximized comes back with its normal size.

use std::collections::HashMap;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowPlacement, IsIconic, IsZoomed, SW_HIDE, SW_SHOWMINNOACTIVE, SetWindowPlacement,
    WINDOWPLACEMENT, WPF_ASYNCWINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED,
};

use crate::platform::quiet::{is_visible, windows_to_hide};

#[derive(Default)]
pub struct Drawing {
    windows: HashMap<isize, Drawn>,
    /// Somebody else has this one for a moment.
    left: Option<isize>,
}

#[derive(Clone, Copy)]
struct Drawn {
    /// The height it was drawn with last.
    height: i32,
    /// It was told to come back with another one. Once is enough. A second time
    /// could come after the window was told to show itself, and hide it again.
    told: bool,
}

impl Drawing {
    /// Has to be called again and again with all clients that draw with Vulkan,
    /// and once more before one is shown.
    pub fn keep(&mut self, pids: &[u32]) {
        let windows = windows_to_hide(pids);
        self.windows
            .retain(|&known, _| windows.iter().any(|window| window.0 as isize == known));
        for window in windows {
            if self.left != Some(window.0 as isize) {
                self.look_after(window);
            }
        }
    }

    /// This one comes up now, and is left alone until `take_back`.
    pub fn leave(&mut self, window: HWND) {
        self.look_after(window);
        self.left = Some(window.0 as isize);
    }

    /// It was drawn with this height meanwhile.
    pub fn take_back(&mut self, window: HWND, height: i32) {
        let drawn = Drawn {
            height,
            told: false,
        };
        self.windows.insert(window.0 as isize, drawn);
        self.left = None;
    }

    fn look_after(&mut self, window: HWND) {
        let mut placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        // SAFETY: `placement` has its size set and outlives the call. A window
        // that is gone only gives an error, here and below.
        if unsafe { GetWindowPlacement(window, &mut placement) }.is_err() {
            return;
        }
        let normal = &mut placement.rcNormalPosition;
        let look = Look {
            minimized: unsafe { IsIconic(window) }.as_bool(),
            maximized: unsafe { IsZoomed(window) }.as_bool()
                || placement.flags.contains(WPF_RESTORETOMAXIMIZED),
            height: normal.bottom - normal.top,
        };
        let mut drawn = self.windows.get(&(window.0 as isize)).copied();
        let height = look.comes_back_with(&mut drawn);
        if let Some(drawn) = drawn {
            self.windows.insert(window.0 as isize, drawn);
        }
        if let Some(height) = height {
            normal.bottom = normal.top + height;
            placement.flags = WPF_ASYNCWINDOWPLACEMENT;
            // It stays as it is.
            let how = if is_visible(window) {
                SW_SHOWMINNOACTIVE
            } else {
                SW_HIDE
            };
            placement.showCmd = how.0 as u32;
            let _ = unsafe { SetWindowPlacement(window, &placement) };
        }
    }
}

struct Look {
    minimized: bool,
    /// Also if it is minimized and was maximized before.
    maximized: bool,
    /// When it is neither.
    height: i32,
}

impl Look {
    /// The normal height to give the window, or None if it can stay as it is.
    fn comes_back_with(&self, drawn: &mut Option<Drawn>) -> Option<i32> {
        let now = Drawn {
            // No normal height is the one of a maximized window.
            height: if self.maximized { 0 } else { self.height },
            told: false,
        };
        if !self.minimized {
            *drawn = Some(now);
            return None;
        }
        let drawn = drawn.get_or_insert(now);
        if drawn.told {
            return None;
        }
        drawn.told = true;
        let is_same = drawn.height == self.height;
        // Always the same two heights, so that it never grows or shrinks away.
        let height = if is_same {
            self.height ^ 1
        } else {
            self.height
        };
        (is_same || self.maximized).then_some(height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(minimized: bool, maximized: bool, height: i32) -> Look {
        Look {
            minimized,
            maximized,
            height,
        }
    }

    #[test]
    fn a_minimized_window_comes_back_with_another_height() {
        let mut drawn = None;
        assert_eq!(look(false, false, 638).comes_back_with(&mut drawn), None);
        let height = look(true, false, 638).comes_back_with(&mut drawn);
        assert_eq!(height, Some(639));
        // Once is enough, also if it takes its time.
        assert_eq!(look(true, false, 638).comes_back_with(&mut drawn), None);
        assert_eq!(look(true, false, 639).comes_back_with(&mut drawn), None);

        // Drawn with it, so the next time it needs the other one.
        assert_eq!(look(false, false, 639).comes_back_with(&mut drawn), None);
        let height = look(true, false, 639).comes_back_with(&mut drawn);
        assert_eq!(height, Some(638));
    }

    #[test]
    fn a_window_that_was_never_seen_open_changes_once() {
        let mut drawn = None;
        let height = look(true, false, 638).comes_back_with(&mut drawn);
        assert_eq!(height, Some(639));
        assert_eq!(look(true, false, 639).comes_back_with(&mut drawn), None);
    }

    #[test]
    fn a_maximized_window_comes_back_with_its_normal_size() {
        let mut drawn = None;
        assert_eq!(look(false, true, 638).comes_back_with(&mut drawn), None);
        let height = look(true, true, 638).comes_back_with(&mut drawn);
        assert_eq!(height, Some(638));
        assert_eq!(look(true, false, 638).comes_back_with(&mut drawn), None);
    }
}
