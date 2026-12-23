//! Starts accounts together and keeps the list of what is running.

pub mod roblox;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Instant, sleep_until, timeout_at};

use crate::link::Target;
use crate::log_reader::LogEvent;

/// How long the others wait for the first one's game id, once its Roblox is
/// open.
const GAME_ID_WITHIN: Duration = Duration::from_secs(60);
/// How long an account has to begin to join once its Roblox is open, and then
/// to arrive.
const JOIN_WITHIN: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    /// Accepted, or its Roblox is open but hasn't said yet where it goes.
    Starting,
    Joining,
    InGame,
    /// Roblox is open, but in no game.
    InApp,
    /// Roblox is open, but it didn't join in time. With a game id it couldn't get
    /// in there. Without one its log never said that it joins, or there is no
    /// log, so it may be in the game all the same.
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Running {
    pub user_id: u64,
    /// The chosen place, or the one it went to last.
    pub place_id: Option<u64>,
    pub game_id: Option<String>,
    pub phase: Phase,
    /// Unix time at which its Roblox was started, or until then at which the
    /// account was accepted.
    pub since_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayError {
    LoginExpired,
    TooManyRequests,
    NoConnection,
    NotInstalled,
    TimedOut,
    /// Roblox gave an answer that doesn't fit.
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    AlreadyRunning(u64),
    /// It is open but didn't join, so it has to be closed before a new try.
    CloseFirst(u64),
    Failed(u64, PlayError),
    MaybeDifferentServers,
    /// Roblox renewed the account's login, but it couldn't be saved.
    LoginNotSaved(u64),
}

/// Where the notices of one `play` go as soon as something happens, also after
/// it returned. The same one can come again after an update.
pub type Notices = mpsc::UnboundedSender<Notice>;

/// A client that was opened.
#[derive(Debug)]
pub struct Started {
    /// Names the client for `Starter::close`, also when an update replaced it.
    pub handle: u64,
    pub events: mpsc::Receiver<LogEvent>,
    /// Comes when the client is gone, with an error if an update ended it and it
    /// couldn't be opened again.
    pub ended: oneshot::Receiver<Result<(), PlayError>>,
    /// True while an update replaces the client.
    pub updating: watch::Receiver<bool>,
}

/// Tells where to go right now. None if that isn't known yet.
pub type Route = Arc<dyn Fn() -> Option<Target> + Send + Sync>;

/// Opens and closes Roblox.
pub trait Starter: Send + Sync {
    /// Opens Roblox for the account. Asks the `route` right before that, and
    /// again if an update makes it open once more. None if the route didn't
    /// know: then nothing was opened. Dropping the future cancels the start,
    /// and the starter itself closes what still opens. Only what doesn't end the
    /// start goes to `notices`.
    fn start(
        &self,
        user_id: u64,
        route: Route,
        notices: &Notices,
    ) -> impl Future<Output = Result<Option<Started>, PlayError>> + Send;

    /// Closes a client by the `handle` in its `Started`.
    fn close(&self, handle: u64) -> impl Future<Output = ()> + Send;
}

pub struct Sessions<S> {
    inner: Arc<Inner<S>>,
}

struct Inner<S> {
    starter: S,
    /// In the order in which they were accepted, which is also the order in
    /// which they start.
    entries: Mutex<Vec<Entry>>,
    /// Counts the changes of `entries`.
    changes: watch::Sender<u64>,
    /// Counts the clients that didn't come back in time after an update.
    late_timeouts: AtomicU64,
    /// Counts the entries there have been.
    runs: AtomicU64,
    /// Held by the `play` whose accounts are starting.
    one_group: tokio::sync::Mutex<()>,
}

/// An account that starts or runs.
struct Entry {
    /// Tells it from an earlier entry of the same account.
    run: u64,
    running: Running,
    /// Set once its Roblox is open.
    handle: Option<u64>,
    /// It is being closed, so nobody follows it anymore.
    closing: bool,
    /// An update ended its client, and the next one isn't open yet.
    updating: bool,
    /// The game id its client was opened with.
    sent_to: Option<String>,
    /// How long others wait for its game id.
    wait_until: Instant,
}

impl Entry {
    /// The game id if it is in this place or on its way there.
    fn server_in(&self, place_id: u64) -> Option<&String> {
        match self.running.phase {
            Phase::Starting | Phase::Failed if self.running.game_id.is_none() => {
                self.sent_to.as_ref()
            }
            Phase::Joining | Phase::InGame => self
                .running
                .game_id
                .as_ref()
                .filter(|_| self.running.place_id == Some(place_id)),
            Phase::Starting | Phase::InApp | Phase::Failed => None,
        }
    }

    fn set_updating(&mut self, updating: bool) {
        self.updating = updating;
        if updating {
            self.running.phase = Phase::Starting;
            self.running.game_id = None;
            self.sent_to = None;
        } else {
            self.wait_until = Instant::now() + GAME_ID_WITHIN;
            if self.running.place_id.is_none() {
                self.running.phase = Phase::InApp;
            }
        }
    }

    /// Whether its log may still tell a game id of this place.
    fn may_tell(&self, place_id: u64) -> bool {
        self.running.place_id == Some(place_id) && Instant::now() < self.wait_until
    }
}

/// The accounts of one `play`, and where they go.
struct Group {
    place_id: Option<u64>,
    same_server: bool,
    notices: Notices,
    members: Mutex<Members>,
}

#[derive(Default)]
struct Members {
    /// The runs whose Roblox was opened, and the one from before that they
    /// joined.
    runs: Vec<u64>,
    /// No game id got known in time, so the rest joins any server.
    gave_up: bool,
}

/// Removes the accounts of a `play` that weren't started when it ends, also if
/// it is broken off.
struct Unstarted<'a, S> {
    inner: &'a Inner<S>,
    runs: Vec<u64>,
}

impl<S> Drop for Unstarted<'_, S> {
    fn drop(&mut self) {
        self.inner.change(|entries| {
            entries.retain(|entry| entry.handle.is_some() || !self.runs.contains(&entry.run));
        });
    }
}

impl<S: Starter + 'static> Sessions<S> {
    pub fn new(starter: S) -> Sessions<S> {
        Sessions {
            inner: Arc::new(Inner {
                starter,
                entries: Mutex::default(),
                changes: watch::Sender::new(0),
                late_timeouts: AtomicU64::new(0),
                runs: AtomicU64::new(0),
                one_group: tokio::sync::Mutex::default(),
            }),
        }
    }

    /// Starts the accounts one after another, without a place only the Roblox
    /// app. Returns when each one is open or failed. If one doesn't open in
    /// time, the rest fails too: its Roblox could still come and be taken for
    /// theirs.
    pub async fn play(
        &self,
        users: &[u64],
        place_id: Option<u64>,
        same_server: bool,
        notices: Notices,
    ) {
        let inner = &self.inner;
        let (accepted, refused) = inner.accept(users, place_id);
        // Sending fails only if nobody listens, here and below.
        let tell = |notice| {
            let _ = notices.send(notice);
        };
        refused.into_iter().for_each(tell);
        let _unstarted = Unstarted {
            inner,
            runs: accepted.iter().map(|&(run, _)| run).collect(),
        };
        let _one_group = inner.one_group.lock().await;
        let group = Arc::new(Group {
            place_id,
            same_server,
            notices: notices.clone(),
            members: Mutex::default(),
        });
        let late_timeouts = inner.late_timeouts.load(Ordering::SeqCst);
        let mut timed_out = false;
        let mut maybe_different = false;
        for (run, user_id) in accepted {
            if timed_out {
                if inner.remove(run).is_some() {
                    tell(Notice::Failed(user_id, PlayError::TimedOut));
                }
                continue;
            }
            // Closed while it waited for its turn.
            if inner.is_gone(run) {
                continue;
            }
            let result = tokio::select! {
                biased;
                result = inner.start(&group, run, user_id, late_timeouts) => result,
                () = inner.gone(run) => continue,
            };
            match result {
                Ok(started) => {
                    if inner.clone().opened(&group, run, started).await {
                        let mut members = locked(&group.members);
                        members.runs.push(run);
                        if members.gave_up && !maybe_different {
                            maybe_different = true;
                            tell(Notice::MaybeDifferentServers);
                        }
                    }
                }
                Err(error) => {
                    timed_out = error == PlayError::TimedOut;
                    if inner.remove(run).is_some() {
                        tell(Notice::Failed(user_id, error));
                    }
                }
            }
        }
    }

    /// What starts and runs, in the order of starting.
    pub fn running(&self) -> Vec<Running> {
        let entries = self.inner.entries();
        entries.iter().map(|entry| entry.running.clone()).collect()
    }

    /// Closes the account's Roblox, or cancels its start.
    pub async fn close(&self, user_id: u64) {
        let handle = self.inner.change(|entries| {
            let index = entries
                .iter()
                .position(|entry| entry.running.user_id == user_id)?;
            let entry = &mut entries[index];
            entry.closing = true;
            if entry.handle.is_none() {
                // `play` notices that it is gone.
                entries.remove(index);
                return None;
            }
            // This one goes when its client has ended.
            entry.handle
        });
        if let Some(handle) = handle {
            self.inner.starter.close(handle).await;
        }
    }

    /// Changes whenever `running` does.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.inner.changes.subscribe()
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<S> Inner<S> {
    fn entries(&self) -> MutexGuard<'_, Vec<Entry>> {
        locked(&self.entries)
    }

    fn change<R>(&self, f: impl FnOnce(&mut Vec<Entry>) -> R) -> R {
        let result = f(&mut self.entries());
        self.changes.send_modify(|count| *count += 1);
        result
    }

    /// Lists the accounts as starting. Returns their runs and user ids, and
    /// notices for those that are listed already.
    fn accept(&self, users: &[u64], place_id: Option<u64>) -> (Vec<(u64, u64)>, Vec<Notice>) {
        let (mut accepted, mut notices) = (Vec::new(), Vec::new());
        self.change(|entries| {
            for &user_id in users {
                if let Some(entry) = entries.iter().find(|e| e.running.user_id == user_id) {
                    notices.push(match entry.running.phase {
                        Phase::Failed => Notice::CloseFirst(user_id),
                        _ => Notice::AlreadyRunning(user_id),
                    });
                    continue;
                }
                let run = self.runs.fetch_add(1, Ordering::Relaxed);
                accepted.push((run, user_id));
                entries.push(Entry {
                    run,
                    running: Running {
                        user_id,
                        place_id,
                        game_id: None,
                        phase: Phase::Starting,
                        since_ms: now_ms(),
                    },
                    handle: None,
                    closing: false,
                    updating: false,
                    sent_to: None,
                    wait_until: Instant::now(),
                });
            }
        });
        (accepted, notices)
    }

    /// None if it wasn't listed anymore.
    fn remove(&self, run: u64) -> Option<Entry> {
        self.change(|entries| {
            let index = entries.iter().position(|entry| entry.run == run)?;
            Some(entries.remove(index))
        })
    }

    fn is_gone(&self, run: u64) -> bool {
        !self.entries().iter().any(|entry| entry.run == run)
    }

    async fn gone(&self, run: u64) {
        let mut changes = self.changes.subscribe();
        // Can't fail, the sender is in `self`.
        let _ = changes.wait_for(|_| self.is_gone(run)).await;
    }

    /// Where the account goes now: to the server another one of its group is in
    /// or on its way to. If that isn't known yet, it gives the time until which
    /// to wait for it, or no time if an update has to be over first.
    fn choose(&self, group: &Group, run: u64) -> Result<Target, Option<Instant>> {
        let mut members = locked(&group.members);
        let mut entries = self.entries();
        let me = entries.iter().find(|entry| entry.run == run).ok_or(None)?;
        // An update ended its client, and now it is opened once more.
        let again = me.handle.is_some();
        let game_id = match group.place_id {
            Some(place_id) if group.same_server && !members.gave_up => {
                let game_id = server_for(&entries, &mut members, place_id, run, again)?;
                if members.gave_up && again {
                    // `play` may have returned already.
                    let _ = group.notices.send(Notice::MaybeDifferentServers);
                }
                game_id
            }
            _ => None,
        };
        if let Some(me) = entries.iter_mut().find(|entry| entry.run == run) {
            me.sent_to = game_id.clone();
        }
        Ok(Target {
            place_id: group.place_id,
            game_id,
        })
    }
}

/// The game id for this account. None if it leads, or if waiting for one didn't
/// work out.
fn server_for(
    entries: &[Entry],
    members: &mut Members,
    place_id: u64,
    run: u64,
    again: bool,
) -> Result<Option<String>, Option<Instant>> {
    let others: Vec<&Entry> = entries
        .iter()
        .filter(|entry| entry.run != run && !entry.closing && members.runs.contains(&entry.run))
        .collect();
    if let Some(game_id) = others.iter().find_map(|entry| entry.server_in(place_id)) {
        return Ok(Some(game_id.clone()));
    }
    if others.is_empty() {
        // The one that is in this place the longest leads.
        let longest = entries
            .iter()
            .filter(|entry| entry.run != run && !entry.closing)
            .filter(|entry| entry.running.phase == Phase::InGame)
            .find_map(|entry| Some((entry.run, entry.server_in(place_id)?.clone())));
        return Ok(longest.map(|(run, game_id)| {
            members.runs.push(run);
            game_id
        }));
    }
    if let Some(entry) = others
        .iter()
        .find(|entry| !entry.updating && entry.may_tell(place_id))
    {
        return Err(Some(entry.wait_until));
    }
    if others.iter().any(|entry| entry.updating) {
        // Two that were ended by an update don't wait for each other.
        return if again { Ok(None) } else { Err(None) };
    }
    members.gave_up = true;
    Ok(None)
}

impl<S: Starter + 'static> Inner<S> {
    /// Starts the account as soon as it is known where to.
    async fn start(
        self: &Arc<Self>,
        group: &Arc<Group>,
        run: u64,
        user_id: u64,
        late_timeouts: u64,
    ) -> Result<Started, PlayError> {
        let route: Route = {
            let (inner, group) = (self.clone(), group.clone());
            Arc::new(move || inner.choose(&group, run).ok())
        };
        let mut changes = self.changes.subscribe();
        loop {
            changes.mark_unchanged();
            let chosen = self.choose(group, run);
            if self.late_timeouts.load(Ordering::SeqCst) != late_timeouts {
                return Err(PlayError::TimedOut);
            }
            match chosen {
                Ok(_) => {
                    // The route may have changed when its turn comes.
                    if let Some(started) = self
                        .starter
                        .start(user_id, route.clone(), &group.notices)
                        .await?
                    {
                        return Ok(started);
                    }
                }
                Err(Some(until)) => {
                    let _ = timeout_at(until, changes.changed()).await;
                }
                Err(None) => {
                    let _ = changes.changed().await;
                }
            }
        }
    }

    /// Notes that the account's Roblox is open, and follows it from now on. If
    /// the account was closed meanwhile, it closes that Roblox and is false.
    async fn opened(self: Arc<Self>, group: &Group, run: u64, started: Started) -> bool {
        let handle = started.handle;
        let listed = self.change(|entries| {
            let Some(entry) = entries.iter_mut().find(|entry| entry.run == run) else {
                return false;
            };
            entry.handle = Some(handle);
            entry.wait_until = Instant::now() + GAME_ID_WITHIN;
            entry.running.since_ms = now_ms();
            if entry.running.place_id.is_none() {
                entry.running.phase = Phase::InApp;
            }
            true
        });
        if listed {
            tokio::spawn(self.follow(run, group.place_id, started, group.notices.clone()));
        } else {
            self.starter.close(handle).await;
        }
        listed
    }

    /// Keeps the entry up to date until its Roblox has ended. `place_id` is where
    /// it was opened to go, also after an update.
    async fn follow(
        self: Arc<Self>,
        run: u64,
        place_id: Option<u64>,
        started: Started,
        notices: Notices,
    ) {
        let Started {
            mut events,
            mut ended,
            mut updating,
            ..
        } = started;
        // The place and game id it went to last, unless it left there.
        let mut server = None;
        let opened = || place_id.map(|_| Instant::now() + JOIN_WITHIN);
        let mut join_until = opened();
        let ended = loop {
            tokio::select! {
                biased;
                ended = &mut ended => break ended,
                Some(event) = events.recv() => {
                    match &event {
                        LogEvent::Player { .. } => continue,
                        LogEvent::Joining { .. } => join_until = Some(Instant::now() + JOIN_WITHIN),
                        LogEvent::Joined | LogEvent::Left => join_until = None,
                    }
                    self.update(run, |entry| hear(&mut entry.running, &mut server, event));
                }
                // After the events, which are still about the ended client.
                Ok(()) = updating.changed() => {
                    let updating = *updating.borrow_and_update();
                    if updating {
                        (server, join_until) = (None, None);
                    } else {
                        join_until = opened();
                    }
                    self.update(run, |entry| {
                        entry.running.place_id = place_id;
                        entry.set_updating(updating);
                    });
                }
                () = sleep_until(join_until.unwrap_or_else(Instant::now)), if join_until.is_some() => {
                    join_until = None;
                    self.update(run, |entry| {
                        entry.running.phase = Phase::Failed;
                    });
                }
            }
        };
        let Ok(Err(error)) = ended else {
            self.remove(run);
            return;
        };
        if error == PlayError::TimedOut {
            // Before the entry goes, because then the next one may start.
            self.late_timeouts.fetch_add(1, Ordering::SeqCst);
        }
        if let Some(entry) = self.remove(run)
            && !entry.closing
        {
            // Fails only if nobody listens.
            let notice = Notice::Failed(entry.running.user_id, error);
            let _ = notices.send(notice);
        }
    }

    fn update(&self, run: u64, f: impl FnOnce(&mut Entry)) {
        self.change(|entries| {
            if let Some(entry) = entries.iter_mut().find(|entry| entry.run == run) {
                f(entry);
            }
        });
    }
}

/// Notes what the log says. Scripts in a game could fake that, so it only
/// decides what is shown and which server others join.
fn hear(running: &mut Running, server: &mut Option<(u64, String)>, event: LogEvent) {
    match event {
        LogEvent::Joining { game_id, place_id } => {
            running.phase = Phase::Joining;
            running.place_id = Some(place_id);
            running.game_id = Some(game_id.clone());
            *server = Some((place_id, game_id));
        }
        LogEvent::Joined => {
            running.phase = Phase::InGame;
            if let Some((place_id, game_id)) = server.clone() {
                running.place_id = Some(place_id);
                running.game_id = Some(game_id);
            }
        }
        LogEvent::Left => {
            // While joining this can be a late line about the server before.
            // Then `Joined` still comes, and is about the new one.
            if running.phase == Phase::InGame {
                *server = None;
            }
            running.phase = Phase::InApp;
            running.game_id = None;
        }
        LogEvent::Player { .. } => {}
    }
}

fn now_ms() -> u64 {
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    time.unwrap_or_default().as_millis() as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    use tokio::task::JoinHandle;
    use tokio::time::sleep;

    const PLACE: u64 = 1818;
    const OTHER_PLACE: u64 = 4820173365;
    const SECOND: Duration = Duration::from_secs(1);
    /// How long the fake takes to open Roblox.
    const OPENING: Duration = Duration::from_secs(3);

    /// The server an account gets when it isn't told to join one.
    fn server_of(user_id: u64) -> String {
        format!("0a1b2c3d-4e5f-6789-abcd-{user_id:012}")
    }

    fn joining(game_id: &str, place_id: u64) -> LogEvent {
        LogEvent::Joining {
            game_id: game_id.into(),
            place_id,
        }
    }

    impl<S: Starter + 'static> Sessions<S> {
        /// `play` until it returns, with the notices there were by then.
        pub async fn play_through(
            &self,
            users: &[u64],
            place_id: Option<u64>,
            same_server: bool,
        ) -> Vec<Notice> {
            let (sender, mut notices) = mpsc::unbounded_channel();
            self.play(users, place_id, same_server, sender).await;
            all(&mut notices)
        }
    }

    /// The notices since the last call.
    fn all(notices: &mut mpsc::UnboundedReceiver<Notice>) -> Vec<Notice> {
        std::iter::from_fn(|| notices.try_recv().ok()).collect()
    }

    #[derive(Clone)]
    struct Fake(Arc<Mutex<State>>);

    struct State {
        began: Instant,
        /// What was started, and after how many seconds.
        starts: Vec<(u64, Target, u64)>,
        starting: bool,
        errors: HashMap<u64, PlayError>,
        /// When the log tells the game id, after Roblox opened.
        joins_after: Option<Duration>,
        /// The clients by handle, which is the user id plus 100.
        clients: HashMap<u64, Client>,
        closed: Vec<u64>,
    }

    struct Client {
        events: mpsc::Sender<LogEvent>,
        ended: oneshot::Sender<Result<(), PlayError>>,
        updating: watch::Sender<bool>,
    }

    /// Notes the end of a start, also of a cancelled one.
    struct OneStart(Fake);

    impl Drop for OneStart {
        fn drop(&mut self) {
            self.0.state().starting = false;
        }
    }

    impl Fake {
        fn state(&self) -> MutexGuard<'_, State> {
            self.0.lock().unwrap()
        }

        async fn say(&self, user_id: u64, event: LogEvent) {
            let events = self.state().clients[&handle(user_id)].events.clone();
            events.send(event).await.unwrap();
            // Time for it to be read.
            sleep(Duration::from_millis(1)).await;
        }

        /// An update ends the client, or has replaced it.
        async fn update(&self, user_id: u64, updating: bool) {
            let state = self.state().clients[&handle(user_id)].updating.clone();
            state.send_replace(updating);
            sleep(Duration::from_millis(1)).await;
        }

        async fn end(&self, user_id: u64, how: Result<(), PlayError>) {
            let client = self.state().clients.remove(&handle(user_id)).unwrap();
            client.ended.send(how).unwrap();
            sleep(Duration::from_millis(1)).await;
        }

        /// The accounts that were started, each with the game id it got.
        fn targets(&self) -> Vec<(u64, Option<String>)> {
            let state = self.state();
            let starts = state.starts.iter();
            starts
                .map(|(user_id, target, _)| (*user_id, target.game_id.clone()))
                .collect()
        }

        fn times(&self) -> Vec<u64> {
            self.state().starts.iter().map(|start| start.2).collect()
        }
    }

    fn handle(user_id: u64) -> u64 {
        user_id + 100
    }

    impl Starter for Fake {
        async fn start(
            &self,
            user_id: u64,
            route: Route,
            _: &Notices,
        ) -> Result<Option<Started>, PlayError> {
            let Some(target) = route() else {
                return Ok(None);
            };
            let (error, joins_after) = {
                let mut state = self.state();
                assert!(!state.starting, "two starts at once");
                state.starting = true;
                let after = state.began.elapsed().as_secs();
                state.starts.push((user_id, target.clone(), after));
                (state.errors.get(&user_id).copied(), state.joins_after)
            };
            let _one_start = OneStart(self.clone());
            sleep(OPENING).await;
            if let Some(error) = error {
                return Err(error);
            }

            let (sender, events) = mpsc::channel(8);
            let (end, ended) = oneshot::channel();
            if let (Some(after), Some(place_id)) = (joins_after, target.place_id) {
                let sender = sender.downgrade();
                let game_id = target.game_id.clone().unwrap_or(server_of(user_id));
                tokio::spawn(async move {
                    sleep(after).await;
                    if let Some(sender) = sender.upgrade() {
                        let _ = sender.send(joining(&game_id, place_id)).await;
                    }
                });
            }
            let (updating, is_updating) = watch::channel(false);
            let client = Client {
                events: sender,
                ended: end,
                updating,
            };
            self.state().clients.insert(handle(user_id), client);
            Ok(Some(Started {
                handle: handle(user_id),
                events,
                ended,
                updating: is_updating,
            }))
        }

        async fn close(&self, handle: u64) {
            sleep(SECOND).await;
            let mut state = self.state();
            state.closed.push(handle);
            state.clients.remove(&handle);
        }
    }

    /// Accounts whose log tells the game id this long after Roblox opened.
    fn sessions(joins_after: Option<Duration>) -> (Arc<Sessions<Fake>>, Fake) {
        let fake = Fake(Arc::new(Mutex::new(State {
            began: Instant::now(),
            starts: Vec::new(),
            starting: false,
            errors: HashMap::new(),
            joins_after,
            clients: HashMap::new(),
            closed: Vec::new(),
        })));
        (Arc::new(Sessions::new(fake.clone())), fake)
    }

    /// `play` with the place and the same server, while the test goes on.
    fn play(sessions: &Arc<Sessions<Fake>>, users: &[u64]) -> JoinHandle<Vec<Notice>> {
        let (sessions, users) = (sessions.clone(), users.to_vec());
        tokio::spawn(async move { sessions.play_through(&users, Some(PLACE), true).await })
    }

    fn one(sessions: &Sessions<Fake>) -> Running {
        let [running] = &sessions.running()[..] else {
            panic!("{:?}", sessions.running());
        };
        running.clone()
    }

    fn users(sessions: &Sessions<Fake>) -> Vec<u64> {
        let running = sessions.running();
        running.iter().map(|running| running.user_id).collect()
    }

    #[tokio::test(start_paused = true)]
    async fn others_get_the_first_ones_game_id() {
        let (sessions, fake) = sessions(Some(10 * SECOND));

        let notices = sessions.play_through(&[1, 2, 3], Some(PLACE), true).await;

        assert_eq!(notices, []);
        let server = Some(server_of(1));
        assert_eq!(
            fake.targets(),
            [(1, None), (2, server.clone()), (3, server)]
        );
        assert_eq!(fake.times(), [0, 13, 16]);
        assert!(
            fake.state()
                .starts
                .iter()
                .all(|start| start.1.place_id == Some(PLACE))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn without_game_id_after_60_s_the_rest_joins_normally() {
        let (sessions, fake) = sessions(None);

        let notices = sessions.play_through(&[1, 2, 3], Some(PLACE), true).await;

        assert_eq!(notices, [Notice::MaybeDifferentServers]);
        assert_eq!(fake.targets(), [(1, None), (2, None), (3, None)]);
        // They wait only once, and from when the first Roblox is open.
        assert_eq!(fake.times(), [0, 63, 66]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_first_one_in_another_place_does_not_hold_up_the_rest() {
        let (sessions, fake) = sessions(None);
        let playing = play(&sessions, &[1, 2]);
        sleep(OPENING + SECOND).await;
        fake.say(1, joining(&server_of(1), OTHER_PLACE)).await;

        assert_eq!(playing.await.unwrap(), [Notice::MaybeDifferentServers]);
        assert_eq!(fake.targets(), [(1, None), (2, None)]);
        assert_eq!(fake.times(), [0, 4]);
    }

    #[tokio::test(start_paused = true)]
    async fn same_server_off_never_waits() {
        let (sessions, fake) = sessions(None);

        let notices = sessions.play_through(&[1, 2, 3], Some(PLACE), false).await;

        assert_eq!(notices, []);
        assert_eq!(fake.targets(), [(1, None), (2, None), (3, None)]);
        assert_eq!(fake.times(), [0, 3, 6]);
    }

    #[tokio::test(start_paused = true)]
    async fn accounts_start_one_after_another() {
        let (sessions, fake) = sessions(None);
        let second = async {
            sleep(SECOND).await;
            sessions.play_through(&[3, 4], None, false).await
        };

        // The fake refuses two starts at once.
        let (first, second) = tokio::join!(sessions.play_through(&[1, 2], None, false), second);

        assert_eq!((first, second), (vec![], vec![]));
        assert_eq!(fake.times(), [0, 3, 6, 9]);
        assert_eq!(users(&sessions), [1, 2, 3, 4]);
    }

    #[tokio::test(start_paused = true)]
    async fn one_expired_login_does_not_stop_the_others() {
        let (sessions, fake) = sessions(Some(SECOND));
        fake.state().errors.insert(2, PlayError::LoginExpired);

        let notices = sessions.play_through(&[1, 2, 3], Some(PLACE), true).await;

        assert_eq!(notices, [Notice::Failed(2, PlayError::LoginExpired)]);
        assert_eq!(users(&sessions), [1, 3]);
        assert_eq!(fake.targets()[2], (3, Some(server_of(1))));
    }

    #[tokio::test(start_paused = true)]
    async fn each_notice_comes_when_it_happens() {
        let (sessions, fake) = sessions(None);
        sessions.play_through(&[9], None, false).await;
        fake.state().errors.insert(1, PlayError::LoginExpired);
        let (sender, mut notices) = mpsc::unbounded_channel();
        let playing = {
            let sessions = sessions.clone();
            let users = [9, 1, 2, 3, 4];
            tokio::spawn(async move { sessions.play(&users, Some(PLACE), true, sender).await })
        };

        sleep(SECOND).await;
        assert_eq!(all(&mut notices), [Notice::AlreadyRunning(9)]);
        sleep(OPENING).await;
        let expired = Notice::Failed(1, PlayError::LoginExpired);
        assert_eq!(all(&mut notices), [expired]);
        // 2 isn't open yet, and 3 will wait 60 seconds for its game id.
        assert_eq!(fake.state().clients.len(), 1);
        sleep(66 * SECOND).await;
        assert_eq!(all(&mut notices), [Notice::MaybeDifferentServers]);
        assert!(!playing.is_finished());

        playing.await.unwrap();
        assert_eq!(all(&mut notices), []);
        assert_eq!(users(&sessions), [9, 2, 3, 4]);
    }

    #[tokio::test(start_paused = true)]
    async fn after_a_timeout_nothing_more_of_the_group_starts() {
        let (sessions, fake) = sessions(Some(SECOND));
        fake.state().errors.insert(2, PlayError::TimedOut);
        let playing = play(&sessions, &[1, 2, 3, 4]);
        sleep(2 * OPENING).await;
        // Closed by the person, so there is nothing to tell about it.
        sessions.close(4).await;

        let notices = [2, 3].map(|user_id| Notice::Failed(user_id, PlayError::TimedOut));
        assert_eq!(playing.await.unwrap(), notices);
        assert_eq!(fake.targets().len(), 2);
        assert_eq!(users(&sessions), [1]);

        // A new `play` works as always.
        assert_eq!(sessions.play_through(&[3, 4], Some(PLACE), true).await, []);
        assert_eq!(users(&sessions), [1, 3, 4]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_client_that_does_not_come_back_is_told_later() {
        let (sessions, fake) = sessions(None);
        let (sender, mut notices) = mpsc::unbounded_channel();
        sessions.play(&[1, 2, 3], None, false, sender).await;
        assert_eq!(all(&mut notices), []);

        fake.end(1, Err(PlayError::LoginExpired)).await;
        assert_eq!(users(&sessions), [2, 3]);
        let failed = Notice::Failed(1, PlayError::LoginExpired);
        assert_eq!(all(&mut notices), [failed]);

        // Not if it just ended, or if the person closed it.
        fake.end(2, Ok(())).await;
        let closing = async {
            sleep(SECOND / 2).await;
            let client = fake.state().clients.remove(&handle(3)).unwrap();
            client.ended.send(Err(PlayError::NoConnection)).unwrap();
        };
        tokio::join!(sessions.close(3), closing);
        assert_eq!(sessions.running(), []);
        assert_eq!(all(&mut notices), []);
    }

    #[tokio::test(start_paused = true)]
    async fn a_late_timeout_stops_the_group_too() {
        let (sessions, fake) = sessions(None);
        let playing = play(&sessions, &[1, 2, 3]);
        sleep(20 * SECOND).await;

        fake.end(1, Err(PlayError::TimedOut)).await;

        let notices = [1, 2, 3].map(|user_id| Notice::Failed(user_id, PlayError::TimedOut));
        assert_eq!(playing.await.unwrap(), notices);
        assert_eq!(fake.targets().len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn if_the_first_fails_the_next_one_leads() {
        let (sessions, fake) = sessions(Some(10 * SECOND));
        fake.state().errors.insert(1, PlayError::NoConnection);

        let notices = sessions.play_through(&[1, 2, 3], Some(PLACE), true).await;

        assert_eq!(notices, [Notice::Failed(1, PlayError::NoConnection)]);
        assert_eq!(
            fake.targets(),
            [(1, None), (2, None), (3, Some(server_of(2)))]
        );
        assert_eq!(fake.times(), [0, 3, 16]);
    }

    #[tokio::test(start_paused = true)]
    async fn if_the_first_ends_while_others_wait_the_next_one_leads() {
        for closed in [false, true] {
            let (sessions, fake) = sessions(None);
            let playing = play(&sessions, &[1, 2, 3]);
            sleep(20 * SECOND).await;
            if closed {
                sessions.close(1).await;
            } else {
                fake.end(1, Ok(())).await;
            }
            sleep(2 * OPENING).await;
            fake.say(2, joining(&server_of(2), PLACE)).await;

            assert_eq!(playing.await.unwrap(), []);
            assert_eq!(
                fake.targets(),
                [(1, None), (2, None), (3, Some(server_of(2)))]
            );
            assert_eq!(fake.times()[1], 20);
            assert_eq!(users(&sessions), [2, 3]);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn new_accounts_join_the_longest_running_one() {
        let (sessions, fake) = sessions(None);
        sessions.play_through(&[1, 2, 3, 4], None, true).await;
        // 1 is somewhere else, and 2 isn't in the game yet.
        for (user_id, place_id) in [(1, OTHER_PLACE), (2, PLACE), (3, PLACE), (4, PLACE)] {
            fake.say(user_id, joining(&server_of(user_id), place_id))
                .await;
            if user_id != 2 {
                fake.say(user_id, LogEvent::Joined).await;
            }
        }

        let notices = sessions.play_through(&[5, 6], Some(PLACE), true).await;

        assert_eq!(notices, []);
        let server = Some(server_of(3));
        assert_eq!(fake.targets()[4..], [(5, server.clone()), (6, server)]);

        // Without the same server they go anywhere.
        sessions.play_through(&[7], Some(PLACE), false).await;
        assert_eq!(fake.targets()[6], (7, None));
    }

    #[tokio::test(start_paused = true)]
    async fn running_accounts_are_skipped() {
        let (sessions, fake) = sessions(Some(SECOND));
        sessions.play_through(&[1], Some(PLACE), true).await;

        let notices = sessions.play_through(&[1, 2], Some(PLACE), false).await;

        assert_eq!(notices, [Notice::AlreadyRunning(1)]);
        assert_eq!(fake.targets(), [(1, None), (2, None)]);
        assert_eq!(users(&sessions), [1, 2]);
    }

    #[tokio::test(start_paused = true)]
    async fn play_twice_quickly_starts_each_account_once() {
        let (sessions, fake) = sessions(Some(SECOND));

        let (first, second) = tokio::join!(
            sessions.play_through(&[1, 2], Some(PLACE), true),
            sessions.play_through(&[1, 2], Some(PLACE), true),
        );

        assert_eq!(first, []);
        assert_eq!(
            second,
            [Notice::AlreadyRunning(1), Notice::AlreadyRunning(2)]
        );
        assert_eq!(fake.targets().len(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn teleport_updates_ids() {
        let (sessions, fake) = sessions(None);
        sessions.play_through(&[1], Some(PLACE), true).await;
        fake.say(1, LogEvent::Player { user_id: 1 }).await;
        assert_eq!(one(&sessions).phase, Phase::Starting);

        fake.say(1, joining(&server_of(1), PLACE)).await;
        assert_eq!(one(&sessions).phase, Phase::Joining);
        fake.say(1, LogEvent::Joined).await;
        let before = one(&sessions);
        assert_eq!(before.phase, Phase::InGame);
        assert_eq!(before.place_id, Some(PLACE));
        assert_eq!(before.game_id, Some(server_of(1)));

        // The line about leaving the old server may come late.
        fake.say(1, joining(&server_of(9), OTHER_PLACE)).await;
        fake.say(1, LogEvent::Left).await;
        fake.say(1, LogEvent::Joined).await;
        let after = Running {
            place_id: Some(OTHER_PLACE),
            game_id: Some(server_of(9)),
            ..before
        };
        assert_eq!(one(&sessions), after);
    }

    #[tokio::test(start_paused = true)]
    async fn leaving_a_game_leads_to_the_app() {
        let (sessions, fake) = sessions(None);
        sessions.play_through(&[1], Some(PLACE), true).await;
        for event in [joining(&server_of(1), PLACE), LogEvent::Joined] {
            fake.say(1, event).await;
        }

        // Left, and a moment later disconnected.
        for _ in 0..2 {
            fake.say(1, LogEvent::Left).await;
            assert_eq!(one(&sessions).phase, Phase::InApp);
            assert_eq!(one(&sessions).game_id, None);
        }

        // A join that is given up doesn't fail later.
        fake.say(1, joining(&server_of(2), PLACE)).await;
        fake.say(1, LogEvent::Left).await;
        sleep(2 * JOIN_WITHIN).await;
        assert_eq!(one(&sessions).phase, Phase::InApp);
    }

    #[tokio::test(start_paused = true)]
    async fn a_join_that_takes_too_long_fails() {
        let (sessions, fake) = sessions(None);
        sessions.play_through(&[1], Some(PLACE), true).await;
        fake.say(1, joining(&server_of(1), PLACE)).await;

        sleep(JOIN_WITHIN - SECOND).await;
        assert_eq!(one(&sessions).phase, Phase::Joining);
        sleep(SECOND).await;
        assert_eq!(one(&sessions).phase, Phase::Failed);

        fake.say(1, LogEvent::Joined).await;
        assert_eq!(one(&sessions).phase, Phase::InGame);
        assert_eq!(one(&sessions).game_id, Some(server_of(1)));
    }

    /// Without a log nothing at all comes, so this is that case too.
    #[tokio::test(start_paused = true)]
    async fn an_account_that_never_joins_fails_until_it_does() {
        for late in [joining(&server_of(1), PLACE), LogEvent::Joined] {
            let (sessions, fake) = sessions(None);
            sessions.play_through(&[1], Some(PLACE), true).await;

            sleep(JOIN_WITHIN - SECOND).await;
            assert_eq!(one(&sessions).phase, Phase::Starting);
            sleep(SECOND + Duration::from_millis(1)).await;
            assert_eq!(one(&sessions).phase, Phase::Failed);
            // This is what tells it from a join that failed.
            assert_eq!(one(&sessions).game_id, None);
            assert_eq!(one(&sessions).place_id, Some(PLACE));
            // It stays open.
            let again = sessions.play_through(&[1], Some(PLACE), true).await;
            assert_eq!(again, [Notice::CloseFirst(1)]);
            assert!(fake.state().closed.is_empty());

            let phase = match late {
                LogEvent::Joined => Phase::InGame,
                _ => Phase::Joining,
            };
            fake.say(1, late).await;
            assert_eq!(one(&sessions).phase, phase);
            let again = sessions.play_through(&[1], Some(PLACE), true).await;
            assert_eq!(again, [Notice::AlreadyRunning(1)]);

            sessions.close(1).await;
            sleep(SECOND).await;
            assert_eq!(sessions.running(), []);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_account_that_may_have_joined_still_tells_its_server() {
        let (sessions, fake) = sessions(None);
        let playing = play(&sessions, &[1, 2]);
        sleep(OPENING + SECOND).await;
        fake.say(1, joining(&server_of(1), PLACE)).await;
        playing.await.unwrap();

        sleep(JOIN_WITHIN + SECOND).await;

        let entries = sessions.inner.entries();
        let told = entries.iter().map(|entry| {
            assert_eq!(entry.running.phase, Phase::Failed);
            entry.server_in(PLACE).cloned()
        });
        // The first one really couldn't join.
        assert_eq!(told.collect::<Vec<_>>(), [None, Some(server_of(1))]);
    }

    #[tokio::test(start_paused = true)]
    async fn opened_without_a_place_it_may_stay_there() {
        let (sessions, fake) = sessions(None);
        sessions.play_through(&[1], None, false).await;
        sleep(2 * JOIN_WITHIN).await;
        assert_eq!(one(&sessions).phase, Phase::InApp);

        // An update opens it without a place again, wherever it went before.
        fake.say(1, joining(&server_of(1), PLACE)).await;
        fake.update(1, true).await;
        fake.update(1, false).await;
        for _ in 0..2 {
            assert_eq!(one(&sessions).phase, Phase::InApp);
            assert_eq!(one(&sessions).place_id, None);
            sleep(2 * JOIN_WITHIN).await;
        }
    }

    #[tokio::test(start_paused = true)]
    async fn after_an_update_it_has_as_long_to_join_again() {
        let (sessions, fake) = sessions(None);
        sessions.play_through(&[1], Some(PLACE), true).await;
        sleep(JOIN_WITHIN / 2).await;

        fake.update(1, true).await;
        sleep(2 * JOIN_WITHIN).await;
        assert_eq!(one(&sessions).phase, Phase::Starting);

        fake.update(1, false).await;
        sleep(JOIN_WITHIN - SECOND).await;
        assert_eq!(one(&sessions).phase, Phase::Starting);
        sleep(SECOND).await;
        assert_eq!(one(&sessions).phase, Phase::Failed);
    }

    #[tokio::test(start_paused = true)]
    async fn closed_before_it_joined_nothing_comes_later() {
        let (sessions, _fake) = sessions(None);
        sessions.play_through(&[1], Some(PLACE), true).await;
        sleep(JOIN_WITHIN / 2).await;
        sessions.close(1).await;
        sleep(SECOND).await;
        assert_eq!(sessions.running(), []);
        // The task that followed it had the other one.
        assert_eq!(Arc::strong_count(&sessions.inner), 1);

        let changes = sessions.changes();
        sleep(2 * JOIN_WITHIN).await;

        assert!(!changes.has_changed().unwrap());
    }

    #[tokio::test(start_paused = true)]
    async fn ended_process_disappears() {
        let (sessions, fake) = sessions(Some(SECOND));
        sessions.play_through(&[1, 2], Some(PLACE), true).await;
        // Until the log of 2 has told the game id too.
        sleep(2 * SECOND).await;
        let changes = sessions.changes();

        fake.end(1, Ok(())).await;

        assert!(changes.has_changed().unwrap());
        assert_eq!(users(&sessions), [2]);
        // It can be started again, and joins the other one's group.
        fake.say(2, LogEvent::Joined).await;
        assert_eq!(sessions.play_through(&[1], Some(PLACE), true).await, []);
        assert_eq!(fake.targets()[2], (1, Some(server_of(1))));
        assert_eq!(users(&sessions), [2, 1]);
    }

    #[tokio::test(start_paused = true)]
    async fn no_place_opens_the_app_for_each() {
        let (sessions, fake) = sessions(None);

        let notices = sessions.play_through(&[1, 2], None, true).await;

        assert_eq!(notices, []);
        assert_eq!(fake.times(), [0, 3]);
        for start in &fake.state().starts {
            assert_eq!(start.1, Target::default());
        }
        for running in sessions.running() {
            assert_eq!(running.phase, Phase::InApp);
            assert_eq!(running.place_id, None);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn closing_a_running_account_closes_its_client() {
        let (sessions, fake) = sessions(None);
        sessions.play_through(&[1, 2], None, false).await;

        sessions.close(1).await;
        sleep(SECOND).await;

        assert_eq!(fake.state().closed, [handle(1)]);
        assert_eq!(users(&sessions), [2]);
        // Nothing happens for an account that isn't running.
        sessions.close(1).await;
        assert_eq!(fake.state().closed, [handle(1)]);
    }

    #[tokio::test(start_paused = true)]
    async fn closing_while_starting_cancels_the_start() {
        let (sessions, fake) = sessions(None);
        let playing = play(&sessions, &[1, 2, 3]);
        sleep(SECOND).await;
        assert_eq!(users(&sessions), [1, 2, 3]);
        assert_eq!(sessions.running()[0].phase, Phase::Starting);

        // 1 is being opened, and 3 waits for its turn.
        sessions.close(1).await;
        sessions.close(3).await;

        assert_eq!(playing.await.unwrap(), []);
        assert_eq!(fake.targets(), [(1, None), (2, None)]);
        assert_eq!(fake.times(), [0, 1]);
        sleep(60 * SECOND).await;
        assert_eq!(users(&sessions), [2]);
        assert_eq!(fake.state().clients.len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_client_that_opens_just_after_closing_is_closed() {
        let (sessions, fake) = sessions(None);
        let group = Group {
            place_id: None,
            same_server: false,
            notices: mpsc::unbounded_channel().0,
            members: Mutex::default(),
        };
        let route: Route = Arc::new(|| Some(Target::default()));
        let started = fake.start(1, route, &group.notices).await;
        let started = started.unwrap().unwrap();

        // No such run is listed anymore.
        let listed = sessions.inner.clone().opened(&group, 7, started).await;

        assert!(!listed);
        assert_eq!(fake.state().closed, [handle(1)]);
        assert_eq!(sessions.running(), []);
    }

    #[tokio::test(start_paused = true)]
    async fn breaking_play_off_forgets_who_has_not_started() {
        let (sessions, fake) = sessions(Some(SECOND));
        let playing = play(&sessions, &[1, 2, 3]);
        sleep(OPENING + 2 * SECOND).await;
        assert_eq!(users(&sessions), [1, 2, 3]);

        playing.abort();
        assert!(playing.await.unwrap_err().is_cancelled());

        assert_eq!(users(&sessions), [1]);
        assert_eq!(sessions.play_through(&[2, 3], Some(PLACE), true).await, []);
        assert_eq!(users(&sessions), [1, 2, 3]);
        assert!(fake.state().closed.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn closing_an_account_that_waits_for_the_game_id_skips_it() {
        let (sessions, fake) = sessions(None);
        let playing = play(&sessions, &[1, 2]);
        sleep(10 * SECOND).await;

        sessions.close(2).await;

        // Nobody is left to wait or to be on another server.
        assert_eq!(playing.await.unwrap(), []);
        assert_eq!(fake.state().began.elapsed().as_secs(), 10);
        assert_eq!(fake.targets(), [(1, None)]);
    }
}
