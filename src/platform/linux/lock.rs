//! No runtime keeps a second one from opening with a lock that could be taken. What
//! each allows is in `runtimes`.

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
