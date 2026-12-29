//! Windows lets every app do what the launcher does.

use crate::platform::Permission;

/// Why nobody can allow it, if that is so.
pub fn why_not(_: Permission) -> Option<&'static str> {
    None
}

pub fn has(_: Permission) -> bool {
    true
}

pub fn ask(_: Permission) {}
