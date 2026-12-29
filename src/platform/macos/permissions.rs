//! What a person has to allow in the system settings first.

use objc2_app_kit::NSWorkspace;
use objc2_core_foundation::{CFBoolean, CFDictionary, CFString};
use objc2_core_graphics::{CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess};
use objc2_foundation::{NSString, NSURL};

use crate::light;
use crate::platform::Permission;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> u8;
    fn AXIsProcessTrustedWithOptions(options: Option<&CFDictionary>) -> u8;
}

/// Why nobody can allow it, if that is so.
pub fn why_not(_: Permission) -> Option<&'static str> {
    None
}

pub fn has(permission: Permission) -> bool {
    match permission {
        // SAFETY: only asks.
        Permission::Input => unsafe { AXIsProcessTrusted() != 0 },
        Permission::Pictures => CGPreflightScreenCaptureAccess(),
        Permission::Flags => !light::flags_are_refused(),
    }
}

/// macOS itself asks the person, but only once. So its settings open as well.
pub fn ask(permission: Permission) {
    let page = match permission {
        Permission::Input => {
            // The value of kAXTrustedCheckOptionPrompt.
            let prompt = CFString::from_static_str("AXTrustedCheckOptionPrompt");
            let options = CFDictionary::from_slices(&[&*prompt], &[CFBoolean::new(true)]);
            // SAFETY: the options are the ones it knows.
            unsafe { AXIsProcessTrustedWithOptions(Some(options.as_opaque())) };
            "Privacy_Accessibility"
        }
        Permission::Pictures => {
            CGRequestScreenCaptureAccess();
            "Privacy_ScreenCapture"
        }
        // App Management. macOS lists the launcher there once it was refused.
        Permission::Flags => "Privacy_AppBundles",
    };
    open_settings(&format!("com.apple.preference.security?{page}"));
}

/// Opens a page of the system settings.
pub(super) fn open_settings(page: &str) {
    let address = NSString::from_str(&format!("x-apple.systempreferences:{page}"));
    if let Some(address) = NSURL::URLWithString(&address) {
        NSWorkspace::sharedWorkspace().openURL(&address);
    }
}
