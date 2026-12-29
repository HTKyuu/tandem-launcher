//! Windows lets every app do what the launcher does.

use crate::platform::Permission;

pub fn has(_: Permission) -> bool {
    true
}

pub fn ask(_: Permission) {}
