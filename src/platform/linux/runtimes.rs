//! What Roblox runs in on Linux. How each is started is in a file of its own, so that
//! others can follow.

use std::path::PathBuf;
use std::process::Child;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, PoisonError};

use super::mocktail::{MOCKTAIL, NIGHTCAP};
use super::network::Network;
use super::{cordial, sober};
use crate::model::Runtime;
use crate::platform::starting::{Launch, StartError};
use crate::platform::{Installed, RuntimeState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Sober,
    Cordial,
    Nightcap,
    Mocktail,
}

/// A client that was just started.
pub(super) struct Opened {
    pub child: Child,
    pub kind: Kind,
    /// See `Client::own_logs`.
    pub logs: Vec<PathBuf>,
    /// See `Client::first`.
    pub first: Option<&'static str>,
    /// Goes when the client has ended.
    pub network: Option<Network>,
    /// Is there once the person has logged in. Until then its windows are never hidden.
    pub login: Option<PathBuf>,
    /// What must not stay behind when it has ended.
    pub leaves: Option<PathBuf>,
}

/// What the person chose, as `Runtime` counts it.
static CHOSEN: AtomicU8 = AtomicU8::new(0);

pub fn choose(runtime: Runtime) {
    CHOSEN.store(runtime as u8, Ordering::Relaxed);
}

/// Stands where one tells about itself, `state` fills it in.
pub(super) const UNKNOWN: Installed = [false; Runtime::ALL.len()];

/// The one that is used now. None if it isn't installed.
pub(super) fn current() -> Option<Kind> {
    match CHOSEN.load(Ordering::Relaxed) {
        0 => Runtime::ALL.into_iter().filter_map(kind_of).find(is_there),
        chosen => {
            let mut all = Runtime::ALL.into_iter();
            let chosen = all.find(|one| *one as u8 == chosen).and_then(kind_of);
            chosen.filter(is_there)
        }
    }
}

/// None if the first one that is there is meant.
fn kind_of(runtime: Runtime) -> Option<Kind> {
    match runtime {
        Runtime::Auto => None,
        Runtime::Sober => Some(Kind::Sober),
        Runtime::Cordial => Some(Kind::Cordial),
        Runtime::Nightcap => Some(Kind::Nightcap),
        Runtime::Mocktail => Some(Kind::Mocktail),
    }
}

fn is_there(kind: &Kind) -> bool {
    match kind {
        Kind::Sober => sober::is_there(),
        Kind::Cordial => cordial::is_there(),
        Kind::Nightcap => NIGHTCAP.is_there(),
        Kind::Mocktail => MOCKTAIL.is_there(),
    }
}

pub fn state() -> Option<RuntimeState> {
    let installed = Runtime::ALL.map(|one| kind_of(one).as_ref().is_some_and(is_there));
    let state = match current() {
        Some(Kind::Sober) => sober::state(),
        Some(Kind::Cordial) => RuntimeState {
            name: Some("Cordial"),
            hint: Some("Each account logs in once in its own Cordial window."),
            only_one: None,
            installed,
        },
        Some(Kind::Nightcap) => NIGHTCAP.state(),
        Some(Kind::Mocktail) => MOCKTAIL.state(),
        None => RuntimeState {
            name: None,
            hint: Some(match installed.contains(&true) {
                true => "This one isn't installed anymore. Choose another one.",
                false => "Install Sober, Cordial, Nightcap or Mocktail first.",
            }),
            only_one: None,
            installed,
        },
    };
    Some(RuntimeState { installed, ..state })
}

/// Whether the launcher may press keys in it.
pub(super) fn allows_presses(kind: Kind) -> bool {
    kind != Kind::Sober || sober::ALLOWS_PRESSES
}

/// What each account was opened with the last time.
static LAST: Mutex<Vec<(u64, Kind)>> = Mutex::new(Vec::new());

pub(super) fn open(launch: &Launch) -> Result<Opened, StartError> {
    let kind = current().ok_or(StartError::NotInstalled)?;
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    last.retain(|(user_id, _)| *user_id != launch.user_id);
    last.push((launch.user_id, kind));
    drop(last);
    match kind {
        Kind::Sober => sober::open(launch),
        Kind::Cordial => cordial::open(launch),
        Kind::Nightcap => NIGHTCAP.open(launch),
        Kind::Mocktail => MOCKTAIL.open(launch),
    }
}

/// Removes what was only there for this account. Its Roblox isn't open then.
pub fn forget(user_id: u64) {
    sober::forget(user_id);
    cordial::forget(user_id);
    NIGHTCAP.forget(user_id);
    MOCKTAIL.forget(user_id);
}

/// A client's log told whether the account is the one it was opened for.
pub fn signed_in(user_id: u64, is_right: bool) {
    let last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    let last = last.iter().find(|(known, _)| *known == user_id).copied();
    match last.map(|(_, kind)| kind) {
        // Gets the login with every start.
        Some(Kind::Sober) | None => {}
        Some(Kind::Cordial) => cordial::signed_in(user_id, is_right),
        Some(Kind::Nightcap) => NIGHTCAP.signed_in(user_id, is_right),
        Some(Kind::Mocktail) => MOCKTAIL.signed_in(user_id, is_right),
    }
}
