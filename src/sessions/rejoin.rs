//! Closes accounts and starts them again: because the person wants it, or by
//! itself after Roblox kicked one for idling or its connection broke.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use tokio::sync::MutexGuard;
use tokio::time::{sleep, timeout};

use super::{Entry, Group, Inner, Notice, Notices, Phase, PlayError, Running, Sessions, Starter};
use super::{Window, now_ms};
use crate::link::{Goal, Target};

/// How often an account rejoins by itself without staying in the game.
const TRIES: u32 = 3;
/// Whoever stays in the game this long has all tries again.
const STAYED_AFTER: Duration = Duration::from_secs(10 * 60);
/// How long nothing is tried after a failed try, because Roblox or the internet
/// may need a moment.
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(10);
/// The same while Roblox can't be reached at all. Such a try doesn't count, so it
/// goes on until the internet is back.
const OFFLINE_FOR: Duration = Duration::from_secs(30);
/// How long the others wait for one that doesn't close. Roblox gets 5 seconds to
/// do it by itself, and is ended then.
const CLOSE_WITHIN: Duration = Duration::from_secs(15);

/// The account is to start again as soon as it is its turn.
#[derive(Clone, Copy)]
pub(super) struct Again {
    same_server: bool,
    /// The person didn't ask for it.
    pub(super) by_itself: bool,
}

/// The rejoins by itself since the account last stayed in a game.
#[derive(Default)]
pub(super) struct Tries {
    count: u32,
    /// Where it fell out.
    server: Option<String>,
    /// The person chose "Show window" during the last one.
    pub(super) person_looked: bool,
}

enum Next {
    TryAfter(Duration),
    GiveUp { user_id: u64 },
}

/// An account whose turn it is.
struct Turn {
    user_id: u64,
    by_itself: bool,
    to: Target,
    /// Its client, which has to be closed first.
    handle: Option<u64>,
}

impl Entry {
    /// Not while it starts, or if the person wanted it already.
    fn can_start_again(&self) -> bool {
        let is_starting = matches!(self.running.phase, Phase::Starting | Phase::Joining);
        let is_wanted = self.again.is_some_and(|again| !again.by_itself);
        !is_starting && !is_wanted && !self.closing && self.running.place_id.is_some()
    }

    /// Whether quitting the launcher would leave a Roblox open or stop a start.
    pub(super) fn is_open_or_starts(&self) -> bool {
        let fell_out = matches!(self.running.phase, Phase::Kicked | Phase::Disconnected);
        self.handle.is_some() || self.again.is_some() || !fell_out
    }

    fn rejoins_by_itself(&self) -> bool {
        self.again.is_some_and(|again| again.by_itself)
    }

    /// The person took over.
    pub(super) fn stop_rejoining(&mut self) {
        self.tries = Tries::default();
        self.again = self.again.filter(|again| !again.by_itself);
    }

    /// It was opened by itself, and never got into the game.
    pub(super) fn did_not_get_in(&self) -> bool {
        self.tries.count > 0 && self.window.joined_at.is_none()
    }

    fn remove_client(&mut self) {
        self.handle = None;
        self.closing = false;
        self.updating = false;
        self.if_it_stays = None;
        self.window = Window::default();
    }

    /// Stays listed without a client, so that the person sees it.
    fn stay_listed(&mut self) {
        self.remove_client();
        self.running.phase = if self.connection_broke {
            Phase::Disconnected
        } else {
            Phase::Kicked
        };
        self.know_server();
    }

    /// Whoever stayed in the game for long has all tries again.
    fn forget_old_tries(&mut self) {
        let joined_at = self.window.joined_at;
        if joined_at.is_some_and(|at| at.elapsed() >= STAYED_AFTER) {
            self.tries = Tries::default();
        }
    }

    /// Its client ended by itself while it was in the game. True if it stays listed
    /// to rejoin. Nobody can close a hidden window by hand, so then it crashed.
    pub(super) fn fell_out(&mut self) -> bool {
        if self.closing || !self.running.hidden {
            return false;
        }
        match self.running.phase {
            Phase::InGame => self.connection_broke = true,
            Phase::Kicked => {}
            Phase::Disconnected if self.connection_broke => {}
            _ => return false,
        }
        self.forget_old_tries();
        self.stay_listed();
        true
    }

    /// "Rejoin server" needs the game id also after a failed try.
    fn know_server(&mut self) {
        let game_id = self.running.game_id.take();
        self.running.game_id = game_id.or_else(|| self.tries.server.clone());
    }

    /// Its client is gone, with an error if an update failed. False if the
    /// account goes too.
    pub(super) fn stays_after_end(&mut self, update_failed: bool) -> bool {
        if self.closing {
            // Without `again` the person closed it.
            if self.again.is_some() {
                self.remove_client();
            }
            return self.again.is_some();
        }
        // The person can close a window by hand if it isn't hidden.
        let stays = (self.rejoins_by_itself() || self.did_not_get_in())
            && (self.running.hidden || update_failed);
        if stays {
            self.stay_listed();
        }
        stays
    }

    /// What follows after an idle kick, a lost connection or a failed try. None if
    /// it is none of them.
    fn next_try(&mut self, is_wanted: bool, is_offline: bool) -> Option<Next> {
        match self.running.phase {
            Phase::Kicked => self.forget_old_tries(),
            Phase::Disconnected if self.connection_broke => self.forget_old_tries(),
            Phase::Failed if self.did_not_get_in() => self.know_server(),
            _ => return None,
        }
        if !is_wanted || self.closing || self.again.is_some() {
            return None;
        }
        if is_offline {
            self.tries.count = self.tries.count.saturating_sub(1);
        }
        if self.tries.count == TRIES {
            self.tries = Tries::default();
            return Some(Next::GiveUp {
                user_id: self.running.user_id,
            });
        }
        let is_first = self.tries.count == 0;
        if is_first {
            self.tries.server = self.running.game_id.clone();
        }
        self.tries.count += 1;
        self.again = Some(Again {
            same_server: is_first,
            by_itself: true,
        });
        let wait = if is_offline {
            OFFLINE_FOR
        } else if is_first {
            Duration::ZERO
        } else {
            TRY_AGAIN_AFTER
        };
        Some(Next::TryAfter(wait))
    }
}

impl<S: Starter + 'static> Sessions<S> {
    /// Closes the accounts and starts them again: in the server they were in if
    /// that is known and `same_server`, otherwise in the same place on any server.
    /// Those that were sent to a private server always go there.
    /// Returns at once. They wait for their turn like those of `play`, and each
    /// stays in its game until then. Leaves alone what starts or is being closed.
    pub fn rejoin(&self, users: &[u64], same_server: bool, notices: Notices) {
        let runs: Vec<u64> = self.inner.change(|entries| {
            let mut wanted = Vec::new();
            for user_id in users {
                let mut entries = entries.iter_mut();
                let entry = entries.find(|entry| entry.running.user_id == *user_id);
                if let Some(entry) = entry.filter(|entry| entry.can_start_again()) {
                    entry.tries = Tries::default();
                    entry.again = Some(Again {
                        same_server,
                        by_itself: false,
                    });
                    wanted.push(entry.run);
                }
            }
            wanted
        });
        let inner = self.inner.clone();
        tokio::spawn(async move {
            for run in runs {
                inner.start_again(run, &notices).await;
            }
        });
    }

    /// Whether accounts rejoin by themselves after an idle kick or a lost
    /// connection. Off at first.
    pub fn set_rejoin(&self, on: bool) {
        self.inner.rejoins.store(on, Ordering::SeqCst);
    }
}

impl<S: Starter + 'static> Inner<S> {
    fn quits(&self) -> bool {
        self.quits.load(Ordering::SeqCst)
    }

    pub(super) fn rejoins(&self) -> bool {
        self.rejoins.load(Ordering::SeqCst) && !self.quits()
    }

    /// Call it when the account may have fallen out of its game, or when a try to
    /// rejoin may have failed.
    pub(super) fn rejoin_by_itself(self: &Arc<Self>, run: u64, notices: &Notices) {
        self.try_next(run, false, notices);
    }

    fn try_next(self: &Arc<Self>, run: u64, is_offline: bool, notices: &Notices) {
        let next = self.change(|entries| {
            let entry = entries.iter_mut().find(|entry| entry.run == run)?;
            entry.next_try(self.rejoins(), is_offline)
        });
        match next {
            Some(Next::TryAfter(wait)) => {
                let (inner, notices) = (self.clone(), notices.clone());
                tokio::spawn(async move {
                    sleep(wait).await;
                    inner.start_again(run, &notices).await;
                });
            }
            Some(Next::GiveUp { user_id }) => {
                // Fails only if nobody listens.
                let _ = notices.send(Notice::RejoinFailed(user_id));
            }
            None => {}
        }
    }

    /// The account's client is gone or couldn't be opened, and the account stays
    /// listed. Tries again unless that can't help.
    pub(super) fn try_failed(
        self: &Arc<Self>,
        run: u64,
        error: Option<PlayError>,
        notices: &Notices,
    ) {
        let Some(
            error @ (PlayError::LoginExpired | PlayError::NotInstalled | PlayError::Because(_)),
        ) = error
        else {
            return self.try_next(run, error == Some(PlayError::NoConnection), notices);
        };
        let user_id = self.change(|entries| {
            let mut entries = entries.iter_mut().filter(|entry| entry.run == run);
            // One that starts again by now finds out itself.
            let entry = entries
                .find(|entry| matches!(entry.running.phase, Phase::Kicked | Phase::Disconnected))?;
            entry.stop_rejoining();
            Some(entry.running.user_id)
        });
        if let Some(user_id) = user_id {
            let _ = notices.send(Notice::Failed(user_id, error));
        }
    }

    /// Waits until nothing else starts. If the account joins by itself meanwhile,
    /// that is waited for too, without holding up the others.
    async fn wait_for_turn(&self, run: u64) -> MutexGuard<'_, ()> {
        let joins_by_itself = || {
            let entries = self.entries();
            let mut entry = entries.iter().filter(|entry| entry.run == run);
            entry.any(|entry| {
                // `Starting` is only possible here after an update.
                let joins = matches!(
                    entry.running.phase,
                    Phase::Starting | Phase::Verifying | Phase::Joining
                );
                joins && entry.rejoins_by_itself()
            })
        };
        let mut changes = self.changes.subscribe();
        loop {
            // Can't fail, the sender is in `self`.
            let _ = changes.wait_for(|_| !joins_by_itself()).await;
            let one_group = self.one_group.lock().await;
            if !joins_by_itself() {
                return one_group;
            }
        }
    }

    /// Waits for its turn, closes the account's client and opens a new one.
    async fn start_again(self: &Arc<Self>, run: u64, notices: &Notices) {
        let _one_group = self.wait_for_turn(run).await;
        let Some(turn) = self.take_turn(run) else {
            return;
        };
        if let Some(handle) = turn.handle {
            let close = async {
                self.starter.close(handle).await;
                self.client_gone(run).await;
            };
            if timeout(CLOSE_WITHIN, close).await.is_err() && self.stays_open(run, notices) {
                return;
            }
            if self.quits() {
                self.remove(run);
                return;
            }
        }
        let group = Arc::new(Group {
            goal: Goal {
                place_id: turn.to.place_id,
                link_code: turn.to.link_code,
            },
            same_server: false,
            game_id: turn.to.game_id,
            notices: notices.clone(),
            members: Default::default(),
        });
        let late_timeouts = self.late_timeouts.load(Ordering::SeqCst);
        let result = tokio::select! {
            biased;
            // The person closed it.
            () = self.gone(run) => return,
            result = self.start(&group, run, turn.user_id, late_timeouts) => result,
        };
        let error = match result {
            Ok(started) => {
                self.clone().opened(&group, run, started).await;
                return;
            }
            Err(error) => error,
        };
        if turn.by_itself {
            self.update(run, |entry| {
                entry.again = None;
                entry.stay_listed();
            });
            self.try_failed(run, Some(error), notices);
        } else if self.remove(run).is_some() {
            let _ = notices.send(Notice::Failed(turn.user_id, error));
        }
        if error == PlayError::TimedOut {
            // Its Roblox could still come and be taken for the next one's.
            sleep(TRY_AGAIN_AFTER).await;
        }
    }

    /// None if the account isn't to start again anymore.
    fn take_turn(&self, run: u64) -> Option<Turn> {
        self.change(|entries| {
            let entry = entries.iter_mut().find(|entry| entry.run == run)?;
            let Again {
                same_server,
                by_itself,
            } = entry.again?;
            if self.quits() || by_itself && !self.rejoins() {
                entry.again = None;
                return None;
            }
            if by_itself {
                entry.know_server();
            }
            entry.tries.person_looked = false;
            entry.closing = entry.handle.is_some();
            entry.if_it_stays = entry.closing.then(|| entry.running.clone());
            entry.sent_to = None;
            let running = &mut entry.running;
            running.phase = Phase::Starting;
            running.reason = None;
            running.since_ms = now_ms();
            let game_id = running.game_id.take().filter(|_| same_server);
            let light = running.hidden;
            let to = match &entry.goal {
                // The game may have taken it to another place meanwhile.
                Goal {
                    place_id,
                    link_code: Some(code),
                } => {
                    running.place_id = *place_id;
                    Target {
                        place_id: *place_id,
                        link_code: Some(code.clone()),
                        light,
                        ..Target::default()
                    }
                }
                _ => Target {
                    place_id: running.place_id,
                    game_id,
                    link_code: None,
                    light,
                },
            };
            Some(Turn {
                user_id: running.user_id,
                by_itself,
                to,
                handle: entry.handle,
            })
        })
    }

    /// The account's client didn't close in time, so the account goes on with it.
    /// False if it is gone after all.
    fn stays_open(&self, run: u64, notices: &Notices) -> bool {
        self.change(|entries| {
            let entry = entries.iter_mut().find(|entry| entry.run == run);
            let Some(entry) = entry.filter(|entry| entry.handle.is_some()) else {
                return false;
            };
            // Otherwise the person closed it meanwhile.
            if entry.again.take().is_some() {
                entry.closing = false;
                entry.tries = Tries::default();
                if let Some(running) = entry.if_it_stays.take() {
                    let hidden = entry.running.hidden;
                    entry.running = Running { hidden, ..running };
                }
                let _ = notices.send(Notice::NotClosed(entry.running.user_id));
            }
            true
        })
    }

    /// Returns once `follow` has noted that the account's client is gone.
    async fn client_gone(&self, run: u64) {
        let has_client = || {
            let entries = self.entries();
            let entry = entries.iter().find(|entry| entry.run == run);
            entry.is_some_and(|entry| entry.handle.is_some())
        };
        let mut changes = self.changes.subscribe();
        // Can't fail, the sender is in `self`.
        let _ = changes.wait_for(|_| !has_client()).await;
    }
}
