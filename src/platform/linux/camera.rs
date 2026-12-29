//! Takes pictures of a Roblox window, so that a person can pick a spot on one. Only
//! while somebody looks at them. They are never saved.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::visit::{self, has_same_size};
use super::x11::{self, Area};
use super::{permissions, runtimes};
use crate::platform::quiet::Client;
use crate::platform::{Permission, Picture};

/// Holds one window in the size for clicks at a time.
#[derive(Default)]
pub struct Camera {
    /// How often the window was put away. Not in `posed`: the window of the app asks
    /// for it, and that mustn't wait for another one.
    round: AtomicU64,
    posed: Mutex<Option<Held>>,
}

struct Held {
    window: u32,
    /// Where the window was, and where it is since it got the size.
    was: Area,
    fitted: Area,
}

impl Camera {
    /// What `picture` wants to know. Ask before anything runs later, or a picture
    /// that comes too late would change the window again after `end`.
    pub fn round(&self) -> u64 {
        self.round.load(Ordering::SeqCst)
    }

    /// Of the first of these accounts whose window is shown. Blocks for a moment.
    pub fn picture(&self, round: u64, clients: &[(u64, Client)]) -> Option<(u64, Picture)> {
        let can_look = || x11::with(|x| Ok(x.can_look())) == Some(true);
        if !permissions::has(Permission::Input) || !can_look() {
            return None;
        }
        let _hands = visit::hands();
        let mut posed = self.posed();
        if self.round() != round {
            return None;
        }
        let allowed = clients
            .iter()
            .filter(|(_, client)| runtimes::allows_presses(client.kind));
        let shown = allowed.into_iter().find_map(|(user_id, client)| {
            let window = client.windows().first().copied()?;
            window.is_shown.then_some((*user_id, window.number))
        });
        let Some((user_id, window)) = shown else {
            release(&mut posed);
            return None;
        };
        if posed.as_ref().is_some_and(|held| held.window != window) {
            release(&mut posed);
        }
        hold(&mut posed, window)?;
        Some((user_id, x11::with(|x| x.picture(window))?))
    }

    /// Gives the window the size back that it had. Blocks for a moment.
    pub fn end(&self) {
        self.round.fetch_add(1, Ordering::SeqCst);
        let _hands = visit::hands();
        release(&mut self.posed());
    }

    fn posed(&self) -> MutexGuard<'_, Option<Held>> {
        self.posed.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Gives it the size if it has another one. None if that isn't possible now.
fn hold(posed: &mut Option<Held>, window: u32) -> Option<()> {
    let now = x11::with(|x| x.area(window))?;
    if let Some(held) = posed
        && has_same_size(held.fitted, now)
    {
        return Some(());
    }
    // Not while the person may be dragging it. If they gave it another size since, that
    // is its own one from now on.
    if visit::holds_a_button() {
        return None;
    }
    // Before anything is changed, or its own size could get lost halfway.
    let held = posed.insert(Held {
        window,
        was: now,
        fitted: now,
    });
    let worked = visit::fit(window);
    if let Some(fitted) = x11::with(|x| x.area(window)) {
        held.fitted = fitted;
    }
    worked.then_some(())
}

fn release(posed: &mut Option<Held>) {
    let Some(held) = posed.take() else {
        return;
    };
    let now = x11::with(|x| x.area(held.window));
    // If the person gave it another size meanwhile, it keeps that one.
    if now.is_some_and(|now| has_same_size(now, held.fitted)) {
        x11::with(|x| x.resize(held.window, held.was.width, held.was.height));
    }
}
