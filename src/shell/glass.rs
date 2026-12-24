//! What is behind the window's own drawing: nothing, blurred glass or the sharp
//! desktop.

use std::ffi::c_void;
use std::process::Command;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{
    DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND, DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW,
    DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWINDOWATTRIBUTE,
    DwmEnableBlurBehindWindow, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::core::{BOOL, s, w};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Behind {
    /// The window draws every spot itself.
    Solid,
    /// The desktop shows through, blurred.
    Glass,
    /// The desktop shows through as it is.
    Clear,
}

impl Behind {
    /// Blurred only between the ends: at 0 % the window is solid, at 100 % it has
    /// no background at all. `allowed` is `windows_transparency`.
    pub fn at(transparency: u8, allowed: bool) -> Behind {
        match transparency {
            0 => Behind::Solid,
            1..=99 if allowed => Behind::Glass,
            _ => Behind::Clear,
        }
    }
}

/// Fails silently: then the window looks as before.
pub fn put_behind(window: HWND, behind: Behind, is_dark: bool) {
    set_attribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, is_dark.into());
    let is_glass = behind == Behind::Glass;
    // Only Windows 11 since 22H2 knows it.
    let kind = if is_glass {
        DWMSBT_TRANSIENTWINDOW
    } else {
        DWMSBT_NONE
    };
    let is_known = set_attribute(window, DWMWA_SYSTEMBACKDROP_TYPE, kind.0);
    let is_old = is_glass && !is_known;
    set_accent(
        window,
        if is_old {
            ACCENT_ACRYLIC
        } else {
            ACCENT_DISABLED
        },
    );
    set_clear(window, behind != Behind::Solid);
}

/// False if this Windows doesn't have it.
fn set_attribute(window: HWND, attribute: DWMWINDOWATTRIBUTE, value: i32) -> bool {
    // SAFETY: `value` has the size that is said, and outlives the call.
    unsafe {
        let value = (&raw const value).cast::<c_void>();
        DwmSetWindowAttribute(window, attribute, value, size_of::<i32>() as u32).is_ok()
    }
}

const ACCENT_DISABLED: u32 = 0;
const ACCENT_ACRYLIC: u32 = 4;
const WCA_ACCENT_POLICY: u32 = 19;

#[repr(C)]
struct AccentPolicy {
    state: u32,
    flags: u32,
    color: u32,
    animation: u32,
}

#[repr(C)]
struct CompositionData {
    attribute: u32,
    data: *mut c_void,
    size: usize,
}

type SetWindowCompositionAttribute = unsafe extern "system" fn(HWND, *mut CompositionData) -> BOOL;

/// Windows has no documented call for this glass without a color of its own.
fn set_accent(window: HWND, state: u32) {
    // SAFETY: the function has had this signature since Windows 7, and what it
    // reads outlives the call.
    unsafe {
        let Some(set) = GetModuleHandleW(w!("user32.dll"))
            .ok()
            .and_then(|user| GetProcAddress(user, s!("SetWindowCompositionAttribute")))
        else {
            return;
        };
        let set: SetWindowCompositionAttribute = std::mem::transmute(set);
        let mut policy = AccentPolicy {
            state,
            flags: 0,
            // Fully clear acrylic is drawn as if it were off.
            color: if state == ACCENT_ACRYLIC {
                0x0100_0000
            } else {
                0
            },
            animation: 0,
        };
        let mut data = CompositionData {
            attribute: WCA_ACCENT_POLICY,
            data: (&raw mut policy).cast(),
            size: size_of::<AccentPolicy>(),
        };
        let _ = set(window, &mut data);
    }
}

/// Whether what is behind the window shows where nothing is drawn.
fn set_clear(window: HWND, clear: bool) {
    // SAFETY: the region is freed only after the call that uses it.
    unsafe {
        // Empty, so nothing is blurred.
        let region = CreateRectRgn(0, 0, -1, -1);
        // Windows refuses to switch it off if there is a region.
        let flags = if clear {
            DWM_BB_ENABLE | DWM_BB_BLURREGION
        } else {
            DWM_BB_ENABLE
        };
        let blur = DWM_BLURBEHIND {
            dwFlags: flags,
            fEnable: clear.into(),
            hRgnBlur: region,
            fTransitionOnMaximized: false.into(),
        };
        let _ = DwmEnableBlurBehindWindow(window, &blur);
        let _ = DeleteObject(region.into());
    }
}

/// Whether "Transparency effects" is on in Windows. Without it Windows draws a
/// solid color instead of blurred glass.
pub fn windows_transparency() -> bool {
    let mut value = 0_u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: `value` has room for the `size` bytes, and both outlive the call.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast::<c_void>()),
            Some(&mut size),
        )
    };
    // Windows shows transparency as long as the value is missing.
    result.is_err() || value != 0
}

/// Opens the page of Windows' settings with "Transparency effects".
pub fn open_transparency_settings() {
    // Explorer is always there, and there is nothing else to try.
    let _ = Command::new("explorer.exe")
        .arg("ms-settings:personalization-colors")
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_between_the_ends_and_if_windows_allows_it_is_the_glass_blurred() {
        for (transparency, allowed, behind) in [
            (0, true, Behind::Solid),
            (1, true, Behind::Glass),
            (99, true, Behind::Glass),
            (100, true, Behind::Clear),
            (0, false, Behind::Solid),
            (1, false, Behind::Clear),
            (100, false, Behind::Clear),
        ] {
            assert_eq!(Behind::at(transparency, allowed), behind, "{transparency}");
        }
    }
}
