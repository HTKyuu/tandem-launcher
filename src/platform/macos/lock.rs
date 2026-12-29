//! Nothing keeps a second Roblox from opening on macOS as long as its program is
//! started directly, see `processes`. So there is no lock to take, unlike on Windows.

use tokio::sync::watch;

use crate::platform::LockState;

pub const ROBLOX_LOCK: &str = "";

pub struct Lock {
    state: watch::Sender<LockState>,
}

impl Lock {
    pub fn spawn(_: &str, _: impl Fn() + Send + 'static) -> Lock {
        Lock {
            state: watch::Sender::new(LockState::Held),
        }
    }

    pub fn changes(&self) -> watch::Receiver<LockState> {
        self.state.subscribe()
    }
}
