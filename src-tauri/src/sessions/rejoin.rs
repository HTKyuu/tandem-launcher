//! Closes accounts and starts them again: because the person wants it, or by
//! itself after Roblox kicked one for idling.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use tokio::sync::MutexGuard;
use tokio::time::{sleep, timeout};

use super::{Entry, Group, Inner, Notice, Notices, Phase, PlayError, Running, Sessions, Starter};
use super::{Window, now_ms};
use crate::link::Target;

/// How often an account rejoins by itself without staying in the game.
const TRIES: u32 = 3;
/// Whoever stays in the game this long has all tries again.
const STAYED_AFTER: Duration = Duration::from_secs(10 * 60);
/// How long nothing is tried after a failed try, because Roblox or the internet
/// may need a moment.
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(10);
/// How long the others wait for one that doesn't close. Roblox gets 5 seconds to
/// do it by itself, and is ended then.
const CLOSE_WITHIN: Duration = Duration::from_secs(15);

/// The account is to start again as soon as it is its turn.
#[derive(Clone, Copy)]
pub(super) struct Again {
    same_server: bool,
    /// The person didn't ask for it.
    pub(super) by_itself: bool,
    /// While it is being closed its log said that it is out of the game.
    left_game: bool,
}

/// The rejoins by itself since the account last stayed in a game.
#[derive(Default)]
pub(super) struct Tries {
    count: u32,
    /// Where it was kicked.
    server: Option<String>,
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
    before: Running,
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
        self.handle.is_some() || self.again.is_some() || self.running.phase != Phase::Kicked
    }

    fn rejoins_by_itself(&self) -> bool {
        self.again.is_some_and(|again| again.by_itself)
    }

    /// The person took over.
    pub(super) fn stop_rejoining(&mut self) {
        self.tries = Tries::default();
        self.again = self.again.filter(|again| !again.by_itself);
    }

    pub(super) fn left_while_closing(&mut self) {
        if let Some(again) = &mut self.again {
            again.left_game = true;
        }
    }

    /// It was opened by itself, and never got into the game.
    pub(super) fn did_not_get_in(&self) -> bool {
        self.tries.count > 0 && self.window.joined_at.is_none()
    }

    fn remove_client(&mut self) {
        self.handle = None;
        self.closing = false;
        self.updating = false;
        self.window = Window::default();
    }

    /// Stays listed without a client, so that the person sees it.
    fn stay_kicked(&mut self) {
        self.remove_client();
        self.running.phase = Phase::Kicked;
        self.know_server();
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
            self.stay_kicked();
        }
        stays
    }

    /// What follows after an idle kick or a failed try. None if it is neither.
    fn next_try(&mut self, is_wanted: bool) -> Option<Next> {
        match self.running.phase {
            Phase::Kicked => {
                let joined_at = self.window.joined_at;
                if joined_at.is_some_and(|at| at.elapsed() >= STAYED_AFTER) {
                    self.tries = Tries::default();
                }
            }
            Phase::Failed if self.did_not_get_in() => self.know_server(),
            _ => return None,
        }
        if !is_wanted || self.closing || self.again.is_some() {
            return None;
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
            left_game: false,
        });
        let wait = if is_first {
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
                        left_game: false,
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

    /// Whether accounts rejoin by themselves after an idle kick. Off at first.
    pub fn set_rejoin(&self, on: bool) {
        self.inner.rejoins.store(on, Ordering::SeqCst);
    }
}

impl<S: Starter + 'static> Inner<S> {
    fn quits(&self) -> bool {
        self.quits.load(Ordering::SeqCst)
    }

    fn rejoins(&self) -> bool {
        self.rejoins.load(Ordering::SeqCst) && !self.quits()
    }

    /// Call it when the account may have been kicked for idling, or when a try to
    /// rejoin may have failed.
    pub(super) fn rejoin_by_itself(self: &Arc<Self>, run: u64, notices: &Notices) {
        let next = self.change(|entries| {
            let entry = entries.iter_mut().find(|entry| entry.run == run)?;
            entry.next_try(self.rejoins())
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
    /// listed as kicked. Tries again unless that can't help.
    pub(super) fn try_failed(
        self: &Arc<Self>,
        run: u64,
        error: Option<PlayError>,
        notices: &Notices,
    ) {
        let Some(error @ (PlayError::LoginExpired | PlayError::NotInstalled)) = error else {
            return self.rejoin_by_itself(run, notices);
        };
        let user_id = self.change(|entries| {
            let mut entries = entries.iter_mut().filter(|entry| entry.run == run);
            // One that starts again by now finds out itself.
            let entry = entries.find(|entry| entry.running.phase == Phase::Kicked)?;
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
                let joins = matches!(entry.running.phase, Phase::Starting | Phase::Joining);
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
            if timeout(CLOSE_WITHIN, close).await.is_err() && self.has_client(run) {
                self.stays_open(run, turn.before, notices);
                return;
            }
            if self.quits() {
                self.remove(run);
                return;
            }
        }
        let group = Arc::new(Group {
            place_id: turn.to.place_id,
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
                entry.stay_kicked();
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
                ..
            } = entry.again?;
            if self.quits() || by_itself && !self.rejoins() {
                entry.again = None;
                return None;
            }
            if by_itself {
                entry.know_server();
            }
            let before = entry.running.clone();
            entry.closing = entry.handle.is_some();
            entry.sent_to = None;
            let running = &mut entry.running;
            running.phase = Phase::Starting;
            running.reason = None;
            running.since_ms = now_ms();
            Some(Turn {
                user_id: running.user_id,
                by_itself,
                to: Target {
                    place_id: running.place_id,
                    game_id: running.game_id.take().filter(|_| same_server),
                },
                handle: entry.handle,
                before,
            })
        })
    }

    /// The account's client didn't close, so everything is as it was `before`.
    fn stays_open(&self, run: u64, before: Running, notices: &Notices) {
        let user_id = self.change(|entries| {
            let entry = entries.iter_mut().find(|entry| entry.run == run)?;
            // None if the person closed it meanwhile.
            let again = entry.again.take()?;
            entry.closing = false;
            entry.tries = Tries::default();
            let left_game = again.left_game && before.phase == Phase::InGame;
            entry.running = Running {
                phase: if left_game {
                    Phase::Disconnected
                } else {
                    before.phase
                },
                hidden: entry.running.hidden,
                ..before
            };
            Some(entry.running.user_id)
        });
        if let Some(user_id) = user_id {
            let _ = notices.send(Notice::NotClosed(user_id));
        }
    }

    fn has_client(&self, run: u64) -> bool {
        let entries = self.entries();
        let entry = entries.iter().find(|entry| entry.run == run);
        entry.is_some_and(|entry| entry.handle.is_some())
    }

    /// Returns once `follow` has noted that the account's client is gone.
    async fn client_gone(&self, run: u64) {
        let mut changes = self.changes.subscribe();
        // Can't fail, the sender is in `self`.
        let _ = changes.wait_for(|_| !self.has_client(run)).await;
    }
}
