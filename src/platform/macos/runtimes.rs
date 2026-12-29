//! Roblox runs on this system by itself, so there is nothing to choose.

use crate::model::Runtime;
use crate::platform::RuntimeState;

pub fn choose(_: Runtime) {}

pub fn state() -> Option<RuntimeState> {
    None
}

/// Nothing is kept for an account here.
pub fn forget(_user_id: u64) {}

/// A client's log told whether the account is the one it was opened for.
pub fn signed_in(_user_id: u64, _is_right: bool) {}
