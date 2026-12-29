//! What automations need. Linux asks nobody for it: either it works, or the system
//! doesn't let any app do it.

use super::runtimes::{self, Kind};
use super::{sober, x11};
use crate::platform::Permission;

const NOT_SOBER: &str = "Automations aren't there for Sober.";
const NOT_ON_WAYLAND: &str =
    "Wayland lets no app press keys in another one. Choose X11 when you log in to your computer.";
const NOT_HERE: &str = "This desktop lets no app press keys in another one.";

/// Why nobody can allow it, if that is so.
pub fn why_not(permission: Permission) -> Option<&'static str> {
    match permission {
        Permission::Input => {
            if !sober::ALLOWS_PRESSES && runtimes::current() == Some(Kind::Sober) {
                return Some(NOT_SOBER);
            }
            if x11::is_on_wayland() {
                return Some(NOT_ON_WAYLAND);
            }
            (x11::with(|x| Ok(x.can_press())) != Some(true)).then_some(NOT_HERE)
        }
        // Without the other one nobody needs a picture, and one reason is enough.
        Permission::Pictures => None,
        // They are in files of the launcher.
        Permission::Flags => None,
    }
}

pub fn has(permission: Permission) -> bool {
    why_not(permission).is_none()
}

/// There is nobody to ask.
pub fn ask(_: Permission) {}
