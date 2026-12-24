//! Accounts that are to stay active: each rejoins shortly before Roblox would kick
//! it for idling. Nothing can touch a hidden client, so that is the only way.

use std::collections::HashSet;
use std::time::Duration;

use tokio::time::{Instant, timeout_at};

use super::rejoin::{Again, Tries};
use super::{Entry, Inner, Notices, Phase, Sessions, Starter, locked};

/// Roblox kicks after 20 minutes.
const IDLE_FOR: Duration = Duration::from_secs(19 * 60);
/// About how long it takes until the next one can follow. They go one after
/// another, so with many the first ones begin earlier.
const EACH_TAKES: Duration = Duration::from_secs(5);
/// But never earlier than this.
const IDLE_AT_LEAST: Duration = Duration::from_secs(10 * 60);
/// How long the last one in a server waits for one that is on its way back there.
/// The server would close without anybody in it.
const WAIT_FOR_OTHER: Duration = Duration::from_secs(30);

/// What `watch_idle` does next.
enum Next {
    StartAgain {
        run: u64,
    },
    /// Nothing until then, or until something changes.
    Wait(Option<Instant>),
}

impl Entry {
    /// Since when nobody can have touched it. None if it can't start again now, or
    /// if it is shown: the person may play with it.
    fn idle_since(&self) -> Option<Instant> {
        let in_game = self.running.phase == Phase::InGame && self.handle.is_some();
        let is_free = !self.closing && !self.updating && self.again.is_none();
        let since = self.window.began_at.max(Some(self.hidden_at));
        since
            .max(self.left_before_kick)
            .filter(|_| in_game && is_free && self.running.hidden)
    }

    fn is_in(&self, server: &str) -> bool {
        let is_there = self.running.game_id.as_deref() == Some(server);
        is_there && self.running.phase == Phase::InGame && !self.closing
    }

    /// It left the server by itself and isn't back yet.
    fn comes_back_to(&self, server: &str) -> bool {
        let on_the_way = matches!(self.running.phase, Phase::Starting | Phase::Joining);
        on_the_way && self.tries.server.as_deref() == Some(server)
    }
}

impl<S: Starter + 'static> Sessions<S> {
    /// Which accounts rejoin before Roblox kicks them for idling, as long as they
    /// are hidden. They also rejoin if they fall out of their game.
    pub fn set_stay_active(&self, users: &[u64]) {
        let users: HashSet<u64> = users.iter().copied().collect();
        let old = std::mem::replace(&mut *locked(&self.inner.stay_active), users.clone());
        if old != users {
            self.inner.change(|_| {});
        }
    }

    /// Sees to that. Never ends. Each time it asks where the notices go.
    pub fn watch_idle(
        &self,
        notices: impl Fn() -> Notices + Send + 'static,
    ) -> impl Future<Output = ()> + Send + 'static {
        let inner = self.inner.clone();
        async move {
            let mut changes = inner.changes.subscribe();
            loop {
                changes.mark_unchanged();
                match inner.next_idle() {
                    // One at a time, so that a `play` has to wait for one at most.
                    Next::StartAgain { run } => {
                        let notices = notices();
                        inner.start_again(run, &notices).await;
                    }
                    Next::Wait(Some(until)) => {
                        let _ = timeout_at(until, changes.changed()).await;
                    }
                    Next::Wait(None) => {
                        let _ = changes.changed().await;
                    }
                }
            }
        }
    }
}

impl<S: Starter + 'static> Inner<S> {
    fn next_idle(&self) -> Next {
        // Not held while the entries are.
        let wanted = locked(&self.stay_active).clone();
        let mut entries = self.entries();
        let idle: Vec<(Instant, usize)> = entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| wanted.contains(&entry.running.user_id))
            .filter_map(|(index, entry)| Some((entry.idle_since()?, index)))
            .collect();
        let Some(&(since, index)) = idle.iter().min() else {
            return Next::Wait(None);
        };
        let earlier = EACH_TAKES * (idle.len() as u32 - 1);
        let due = since + IDLE_FOR.saturating_sub(earlier).max(IDLE_AT_LEAST);
        let now = Instant::now();
        if now < due {
            return Next::Wait(Some(due));
        }
        let (run, server) = (entries[index].run, entries[index].running.game_id.clone());
        let others = |is: fn(&Entry, &str) -> bool| {
            let mut others = entries.iter().filter(|entry| entry.run != run);
            server
                .as_deref()
                .is_some_and(|server| others.any(|entry| is(entry, server)))
        };
        let (somebody_there, somebody_comes) = (others(Entry::is_in), others(Entry::comes_back_to));
        if !somebody_there && somebody_comes && now < due + WAIT_FOR_OTHER {
            return Next::Wait(Some(due + WAIT_FOR_OTHER));
        }
        let entry = &mut entries[index];
        entry.left_before_kick = Some(now);
        // If it can't be opened, it is listed as one that lost its connection, and
        // tries again like one.
        entry.connection_broke = true;
        entry.tries = Tries::first(server);
        entry.again = Some(Again {
            // A server that nobody is in closes.
            same_server: somebody_there || somebody_comes,
            by_itself: true,
        });
        Next::StartAgain { run }
    }
}
