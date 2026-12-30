//! Starts accounts together and keeps the list of what is running.

pub mod automations;
mod heard;
mod rejoin;
pub mod roblox;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep, sleep_until, timeout, timeout_at};

use crate::link::{Goal, Target};
use crate::log_reader::LogEvent;
use crate::platform::Press;
use automations::Automations;
use heard::Heard;
use rejoin::{Again, Tries};

/// How long the others wait for the first one's game id, once its Roblox is
/// open.
const GAME_ID_WITHIN: Duration = Duration::from_secs(60);

/// How often hidden clients are looked at, because Roblox opens windows by
/// itself. It does that mostly until it has been in the game for a while.
const LOOK_EVERY: Duration = Duration::from_secs(2);
const LOOK_EVERY_EARLY: Duration = Duration::from_millis(250);
/// Until its first window is there, or nobody would miss how it appears.
const LOOK_EVERY_FIRST: Duration = Duration::from_millis(15);
const EARLY: Duration = Duration::from_secs(30);
/// How long a client has to hide its window before it is told again. One that
/// hangs only collects what it is told.
const HIDE_WITHIN: Duration = Duration::from_secs(1);
/// A game that loads needs its memory, and lets go of most of it afterwards.
const TRIM_AFTER_JOINING: Duration = Duration::from_secs(15);
/// How long after its first window a client counts as in the game if its log
/// never said so.
const LOADED_AFTER: Duration = Duration::from_secs(60);
const TRIM_EVERY: Duration = Duration::from_secs(60);
/// How often windows are looked at that Roblox draws with Vulkan. Somebody could
/// minimize one and bring it back.
const DRAWING_EVERY: Duration = Duration::from_millis(500);
/// From the second time on. So many bytes are fine.
const TRIM_ABOVE: u64 = 500 * 1024 * 1024;
/// How often a hidden client may give back what it doesn't draw anymore.
const FLUSH_EVERY: Duration = Duration::from_secs(60);
/// How long quitting waits for the windows to be back.
const PUT_BACK_WITHIN: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Accepted, or its Roblox is open but hasn't said yet where it goes.
    Starting,
    /// Roblox is open and shows a check that only a person can solve. It waits for
    /// that as long as it takes.
    Verifying,
    Joining,
    InGame,
    /// Roblox is open, but in no game.
    InApp,
    /// Roblox is open, but it didn't join in time. With a game id it couldn't get
    /// in there. Without one its log never said that it joins, or there is no
    /// log, so it may be in the game all the same.
    Failed,
    /// Roblox disconnected it because nobody touched it for 20 minutes. Keeps
    /// the place and game id. Its Roblox is usually still open, but not if it
    /// couldn't be opened again.
    Kicked,
    /// It lost its server in another way. Keeps the place and game id.
    Disconnected,
}

impl Phase {
    /// It wants to join and hasn't begun to, as far as its log says.
    fn is_before_join(self) -> bool {
        matches!(self, Phase::Starting | Phase::Verifying | Phase::Failed)
    }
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
    /// Whether its window is to be hidden, also while it isn't open yet.
    pub hidden: bool,
    /// Why it is `Kicked` or `Disconnected`, if Roblox said it.
    pub reason: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayError {
    LoginExpired,
    /// The system doesn't let the app read them, see `Store::is_locked`.
    LoginsLocked,
    /// Only if the app quits while it waits because of that.
    TooManyRequests,
    NoConnection,
    NotInstalled,
    TimedOut,
    /// See `StartError::Because`.
    Because(&'static str),
    /// Roblox gave an answer that doesn't fit.
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    AlreadyRunning(u64),
    /// It is open but in no game, so it has to be closed before a new try.
    CloseFirst(u64),
    Failed(u64, PlayError),
    MaybeDifferentServers,
    /// Roblox got too many requests, so all that are still to start wait so many
    /// seconds.
    Limited(u64),
    /// Roblox renewed the account's login, but it couldn't be saved.
    LoginNotSaved(u64),
    /// See `processes::Client::first`.
    First(u64, &'static str),
    /// Its Roblox is logged in to another account.
    OtherAccount(u64),
    /// Roblox wants a person to solve a check in the account's window.
    Verify {
        user_id: u64,
        hidden: bool,
    },
    /// It fell out of its game, and joining again by itself didn't work.
    RejoinFailed(u64),
    /// Its Roblox didn't close, so it didn't start again.
    NotClosed(u64),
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

/// What can be done with an open client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Hides them and slows the client down.
    Hide,
    /// Undoes that and brings its window to the front.
    Show,
    /// Undoes it too, but leaves the window minimized on the taskbar.
    PutBack,
    /// Frees unused memory if the client has more than so many bytes in RAM.
    Trim { above: u64 },
    /// Never keeps more than so many bytes in RAM. None ends that, and so does
    /// showing it.
    LimitRam(Option<u64>),
    /// Runs on a single processor core, or on all again. Showing it ends that too.
    OneCore(bool),
    /// Gives back what the graphics keep of earlier games, if that is a lot. Only for a
    /// hidden one. Takes about a second then.
    Flush,
}

/// Opens and closes Roblox, and hides it.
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

    /// Does nothing while an update replaces the client.
    fn act(&self, handle: u64, action: Action) -> impl Future<Output = ()> + Send;

    /// Brings the client's window up for a moment and presses all of it there.
    /// Afterwards it is as before, but a hidden one has no RAM limit anymore. False
    /// if something couldn't be pressed. Only for one client at a time.
    fn visit(&self, handle: u64, presses: Vec<Press>) -> impl Future<Output = bool> + Send;

    /// Those of the clients that have a visible window. Can still name one for a
    /// moment after `Hide`, and as long as it hangs.
    fn visible(&self, handles: &[u64]) -> impl Future<Output = Vec<u64>> + Send;

    /// Sees to it that a client that draws with Vulkan still does after its window
    /// was minimized. True if there is such a client: then it has to be called
    /// again and again.
    fn keep_drawing(&self) -> impl Future<Output = bool> + Send;

    /// Brings back what a launcher hid that didn't end normally. Blocks for a
    /// moment.
    fn show_leftovers(&self);
}

pub struct Sessions<S> {
    inner: Arc<Inner<S>>,
}

struct Inner<S> {
    starter: S,
    /// In the order in which they were accepted, which is also the order in
    /// which they start.
    entries: Mutex<Vec<Entry>>,
    /// Held while a client is told to hide, show or need less.
    acting: tokio::sync::Mutex<()>,
    automations: Mutex<Automations>,
    /// Counts the changes of `entries`.
    changes: watch::Sender<u64>,
    /// Counts the clients that didn't come back in time after an update.
    late_timeouts: AtomicU64,
    /// Counts the entries there have been.
    runs: AtomicU64,
    /// The app is quitting. Hidden windows go back on the taskbar instead of being
    /// shown, and nobody rejoins.
    quits: AtomicBool,
    /// Accounts rejoin by themselves after an idle kick or a lost connection.
    rejoins: AtomicBool,
    /// How many bytes a hidden client may have in RAM. 0 is no limit.
    ram_limit: AtomicU64,
    /// Hidden clients run on a single processor core.
    one_core: AtomicBool,
    /// Held by the `play` whose accounts are starting, or while one account starts
    /// again.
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
    /// Where the person wants it.
    goal: Goal,
    /// The game id its client was opened with.
    sent_to: Option<String>,
    /// How long others wait for its game id.
    wait_until: Instant,
    window: Window,
    /// An automation has its window right now. Everybody else leaves it alone.
    visited: bool,
    /// When it was hidden or an automation pressed something in it the last time.
    /// Nobody has touched it since.
    touched_at: Instant,
    /// Set until its new client is open.
    again: Option<Again>,
    tries: Tries,
    /// Whether it fell out of its game because the connection broke or its Roblox
    /// crashed. Then it may rejoin by itself, as after an idle kick.
    connection_broke: bool,
    /// Only while its client is closed to start again: what `running` would be
    /// otherwise, in case the client doesn't close.
    if_it_stays: Option<Running>,
}

/// What `watch_windows` knows about the windows of a client. A new client after
/// an update begins with a new one.
#[derive(Default)]
struct Window {
    /// It was told to hide, and not to show since.
    hidden: bool,
    /// Whether one was visible at the last look. None if nobody has looked since
    /// it is to be hidden.
    visible: Option<bool>,
    /// When it was told to hide, until it has done so.
    told_at: Option<Instant>,
    /// When its first window was seen, and until then when its process was found.
    began_at: Option<Instant>,
    /// Whether a window was seen since its process was found.
    had_window: bool,
    /// When it got into a game the last time.
    joined_at: Option<Instant>,
    trimmed_at: Option<Instant>,
    flushed_at: Option<Instant>,
    /// What it was told the last time.
    ram_limit: Option<u64>,
    /// The same. None if nobody has told it yet: it may have been started like that.
    one_core: Option<bool>,
}

impl Window {
    /// Of a client whose process was just found.
    fn opened() -> Window {
        Window {
            began_at: Some(Instant::now()),
            ..Window::default()
        }
    }

    fn is_early(&self) -> bool {
        match self.joined_at {
            Some(at) => at.elapsed() < EARLY,
            None => !self.had_time_to_load(),
        }
    }

    fn waits_for_its_first(&self) -> bool {
        let is_new = self.began_at.is_some_and(|at| at.elapsed() < EARLY);
        is_new && !self.had_window
    }

    /// Only counts if it didn't join.
    fn had_time_to_load(&self) -> bool {
        self.began_at.is_some_and(|at| at.elapsed() >= LOADED_AFTER)
    }

    /// Whether the look at `looked_at` saw a window that it wasn't told about, or
    /// that it should have hidden by then.
    fn has_to_hide(&self, looked_at: Option<Instant>) -> bool {
        let had_time = |told_at| {
            looked_at.is_some_and(|at| at.saturating_duration_since(told_at) >= HIDE_WITHIN)
        };
        self.visible == Some(true) && self.told_at.is_none_or(had_time)
    }

    fn has_loaded(&self) -> bool {
        match self.joined_at {
            Some(at) => at.elapsed() >= TRIM_AFTER_JOINING,
            None => self.had_time_to_load(),
        }
    }

    /// The next `Trim` if it is time for it.
    fn trim(&self) -> Option<Action> {
        let (is_time, above) = match (self.trimmed_at, self.joined_at) {
            (Some(at), _) => (at.elapsed() >= TRIM_EVERY, TRIM_ABOVE),
            (None, Some(at)) => (at.elapsed() >= TRIM_AFTER_JOINING, 0),
            (None, None) => (self.had_time_to_load(), 0),
        };
        is_time.then_some(Action::Trim { above })
    }
}

/// What `watch_windows` does next.
enum Step {
    Act {
        run: u64,
        handle: u64,
        action: Action,
    },
    /// Find out which of these clients have a visible window.
    Look(Vec<u64>),
    /// Nothing until then, or until something changes.
    Wait(Option<Instant>),
}

impl Entry {
    /// Whether its window may be hidden now. Only this decides from when on:
    /// from the first window. With `self.window.joined_at.is_some()` it would be
    /// once it is in the game.
    fn may_hide(&self) -> bool {
        let is_there = self.handle.is_some() && !self.closing && !self.updating;
        self.running.hidden && is_there && !self.visited
    }

    /// What it may have in RAM, if hidden ones may have `limit`. A game that loads
    /// needs its memory.
    fn may_have(&self, limit: Option<u64>) -> Option<u64> {
        limit.filter(|_| self.window.hidden && self.has_loaded())
    }

    fn has_loaded(&self) -> bool {
        self.window.has_loaded() && self.running.phase != Phase::Joining
    }

    fn may_flush(&self) -> bool {
        let is_time = |at: Instant| at.elapsed() >= FLUSH_EVERY;
        self.window.hidden && self.has_loaded() && self.window.flushed_at.is_none_or(is_time)
    }

    /// The game id if it is in this place or on its way there. None for a private
    /// server: nobody can join that by its game id.
    fn server_in(&self, place_id: u64) -> Option<&String> {
        if self.goal.link_code.is_some() {
            return None;
        }
        match self.running.phase {
            Phase::Starting | Phase::Verifying | Phase::Failed
                if self.running.game_id.is_none() =>
            {
                self.sent_to.as_ref()
            }
            Phase::Joining | Phase::InGame => self
                .running
                .game_id
                .as_ref()
                .filter(|_| self.running.place_id == Some(place_id)),
            Phase::Starting
            | Phase::Verifying
            | Phase::InApp
            | Phase::Failed
            | Phase::Kicked
            | Phase::Disconnected => None,
        }
    }

    fn set_updating(&mut self, updating: bool) {
        self.updating = updating;
        self.window = Window::opened();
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
        if let Some(running) = &mut self.if_it_stays {
            running.clone_from(&self.running);
        }
    }

    /// Whether its log may still tell a game id of this place.
    fn may_tell(&self, place_id: u64) -> bool {
        self.running.place_id == Some(place_id) && Instant::now() < self.wait_until
    }
}

/// The accounts of one `play`, and where they go.
struct Group {
    goal: Goal,
    same_server: bool,
    /// The server to go to, if that is known from the beginning.
    game_id: Option<String>,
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
    /// Nobody waited any longer for one that needs its person. It joins any server.
    left_one: bool,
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
            entries.retain(|entry| !self.runs.contains(&entry.run));
        });
    }
}

impl<S: Starter + 'static> Sessions<S> {
    /// Also shows what an earlier launcher left hidden. So make only one, and
    /// not in a second start of the app.
    pub fn new(starter: S) -> Sessions<S> {
        starter.show_leftovers();
        Sessions {
            inner: Arc::new(Inner {
                starter,
                entries: Mutex::default(),
                changes: watch::Sender::new(0),
                late_timeouts: AtomicU64::new(0),
                runs: AtomicU64::new(0),
                quits: AtomicBool::new(false),
                rejoins: AtomicBool::new(false),
                ram_limit: AtomicU64::new(0),
                one_core: AtomicBool::new(false),
                one_group: tokio::sync::Mutex::default(),
                acting: tokio::sync::Mutex::default(),
                automations: Mutex::default(),
            }),
        }
    }

    /// Starts the accounts one after another, without a place only the Roblox
    /// app. Returns when each one is open or failed. If one doesn't open in
    /// time, the rest fails too: its Roblox could still come and be taken for
    /// theirs. The windows of all but those in `shown` are hidden.
    pub async fn play(
        &self,
        users: &[u64],
        goal: impl Into<Goal>,
        same_server: bool,
        shown: &[u64],
        notices: Notices,
    ) {
        let inner = &self.inner;
        let goal = goal.into();
        let (accepted, refused) = inner.accept(users, &goal, shown);
        // Sending fails only if nobody listens, here and below.
        let tell = |notice| {
            let _ = notices.send(notice);
        };
        refused.into_iter().for_each(tell);
        let mut unstarted = Unstarted {
            inner,
            runs: accepted.iter().map(|&(run, _)| run).collect(),
        };
        let _one_group = inner.one_group.lock().await;
        let group = Arc::new(Group {
            goal,
            same_server,
            game_id: None,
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
                        unstarted.runs.retain(|&other| other != run);
                        let mut members = locked(&group.members);
                        members.runs.push(run);
                        if (members.gave_up || members.left_one) && !maybe_different {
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

    /// How many accounts start, or have a Roblox that is open.
    pub fn open(&self) -> usize {
        self.open_users().len()
    }

    /// Those accounts.
    pub fn open_users(&self) -> Vec<u64> {
        let entries = self.inner.entries();
        let open = entries.iter().filter(|entry| entry.is_open_or_starts());
        open.map(|entry| entry.running.user_id).collect()
    }

    /// Closes the account's Roblox, or cancels its start.
    pub async fn close(&self, user_id: u64) {
        let handle = self.inner.change(|entries| {
            let index = entries
                .iter()
                .position(|entry| entry.running.user_id == user_id)?;
            let entry = &mut entries[index];
            entry.closing = true;
            entry.again = None;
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

    /// Closes the Roblox of every account side by side, and cancels the starts.
    pub async fn close_all(&self) {
        let open: Vec<u64> = self.inner.change(|entries| {
            // `play` notices that the others are gone.
            entries.retain(|entry| entry.handle.is_some());
            for entry in entries.iter_mut() {
                entry.closing = true;
                entry.again = None;
            }
            entries.iter().filter_map(|entry| entry.handle).collect()
        });
        let mut closings = JoinSet::new();
        for handle in open {
            let inner = self.inner.clone();
            closings.spawn(async move { inner.starter.close(handle).await });
        }
        closings.join_all().await;
    }

    /// Hides the windows of these accounts or shows them again. `watch_windows`
    /// does it, also for a client that isn't open yet.
    pub fn set_hidden(&self, users: &[u64], hidden: bool) {
        self.inner.change(|entries| {
            for entry in entries {
                let running = &mut entry.running;
                if running.hidden != hidden && users.contains(&running.user_id) {
                    running.hidden = hidden;
                    if hidden {
                        entry.touched_at = Instant::now();
                    } else {
                        entry.tries.person_looked = true;
                    }
                    (entry.window.visible, entry.window.told_at) = (None, None);
                }
            }
        });
    }

    /// How many bytes each hidden client may have in RAM, from now on and also those
    /// that run. None is no limit.
    pub fn set_ram_limit(&self, most: Option<u64>) {
        let most = most.unwrap_or(0);
        if self.inner.ram_limit.swap(most, Ordering::SeqCst) != most {
            self.inner.change(|_| {});
        }
    }

    /// Whether hidden clients run on a single processor core, from now on and also those
    /// that run.
    pub fn set_one_core(&self, on: bool) {
        if self.inner.one_core.swap(on, Ordering::SeqCst) != on {
            self.inner.change(|_| {});
        }
    }

    /// From now on nobody rejoins.
    pub fn begin_to_quit(&self) {
        self.inner.quits.store(true, Ordering::SeqCst);
    }

    /// Puts every hidden window back on the taskbar and returns once that is done,
    /// because the app quits. Needs `watch_windows`, and gives up after 5 seconds.
    pub async fn put_back_hidden(&self) {
        let inner = &self.inner;
        let mut changes = self.changes();
        self.begin_to_quit();
        inner.change(|entries| {
            for entry in entries {
                entry.running.hidden = false;
            }
        });
        let all_back = |_: &u64| !inner.entries().iter().any(|entry| entry.window.hidden);
        let _ = timeout(PUT_BACK_WITHIN, changes.wait_for(all_back)).await;
        // Nobody does it anymore when they are opened later.
        let _ = timeout(PUT_BACK_WITHIN, inner.starter.keep_drawing()).await;
    }

    /// Hides and shows the windows. Never ends. One loop does it for all clients, so
    /// what they are told can't overtake each other.
    pub fn watch_windows(&self) -> impl Future<Output = ()> + Send + 'static {
        let inner = self.inner.clone();
        async move {
            tokio::join!(inner.watch_windows(), inner.watch_drawing());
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
    fn accept(&self, users: &[u64], goal: &Goal, shown: &[u64]) -> (Vec<(u64, u64)>, Vec<Notice>) {
        let (mut accepted, mut notices) = (Vec::new(), Vec::new());
        self.change(|entries| {
            for &user_id in users {
                if let Some(entry) = entries.iter().find(|e| e.running.user_id == user_id) {
                    notices.push(match entry.running.phase {
                        Phase::Failed | Phase::Kicked | Phase::Disconnected => {
                            Notice::CloseFirst(user_id)
                        }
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
                        place_id: goal.place_id,
                        game_id: None,
                        phase: Phase::Starting,
                        since_ms: now_ms(),
                        hidden: !shown.contains(&user_id),
                        reason: None,
                    },
                    handle: None,
                    closing: false,
                    updating: false,
                    goal: goal.clone(),
                    sent_to: None,
                    wait_until: Instant::now(),
                    window: Window::default(),
                    visited: false,
                    touched_at: Instant::now(),
                    again: None,
                    tries: Tries::default(),
                    connection_broke: false,
                    if_it_stays: None,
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

    /// `looked_at` is when `Look` was done the last time.
    fn next_step(&self, looked_at: Option<Instant>) -> Step {
        let now = Instant::now();
        let mut entries = self.entries();
        let act = |run, handle, action| Step::Act {
            run,
            handle,
            action,
        };
        // First, because the person waits for it. Also one that is being closed,
        // in case the app quits before it is.
        let free = entries.iter().filter(|entry| !entry.visited);
        let mut opened = free.filter_map(|e| Some((e, e.handle?)));
        if let Some((entry, handle)) =
            opened.find(|(entry, _)| entry.window.hidden && !entry.running.hidden)
        {
            let back = if self.quits.load(Ordering::SeqCst) {
                Action::PutBack
            } else {
                Action::Show
            };
            return act(entry.run, handle, back);
        }
        let one_core = self.one_core.load(Ordering::SeqCst);
        let is_there = |entry: &&mut Entry| !(entry.visited || entry.closing || entry.updating);
        for entry in entries.iter_mut().filter(is_there) {
            let wanted = one_core && entry.running.hidden;
            // One that nobody told may have been started with either.
            let has = entry.window.one_core.unwrap_or(one_core && !wanted);
            if let Some(handle) = entry.handle
                && has != wanted
            {
                entry.window.one_core = Some(wanted);
                return act(entry.run, handle, Action::OneCore(wanted));
            }
        }
        let mut hidden: Vec<(&mut Entry, u64)> = entries
            .iter_mut()
            .filter(|entry| entry.may_hide())
            .filter_map(|entry| entry.handle.map(|handle| (entry, handle)))
            .collect();
        for (entry, handle) in &mut hidden {
            if entry.window.has_to_hide(looked_at) {
                entry.window.hidden = true;
                entry.window.told_at = Some(now);
                return act(entry.run, *handle, Action::Hide);
            }
        }
        if hidden.is_empty() {
            return Step::Wait(None);
        }
        let limit = Some(self.ram_limit.load(Ordering::SeqCst)).filter(|&limit| limit > 0);
        for (entry, handle) in &mut hidden {
            let may_have = entry.may_have(limit);
            if entry.window.ram_limit != may_have {
                // The limit alone would keep all that fits in it.
                if may_have.is_some() && entry.window.trimmed_at.is_none() {
                    entry.window.trimmed_at = Some(now);
                    return act(entry.run, *handle, Action::Trim { above: 0 });
                }
                entry.window.ram_limit = may_have;
                return act(entry.run, *handle, Action::LimitRam(may_have));
            }
        }
        // One look covers them all, so they share the time of the next one.
        let any = |is: fn(&Window) -> bool| hidden.iter().any(|(entry, _)| is(&entry.window));
        let every = if any(Window::waits_for_its_first) {
            LOOK_EVERY_FIRST
        } else if any(Window::is_early) {
            LOOK_EVERY_EARLY
        } else {
            LOOK_EVERY
        };
        let never_looked = hidden
            .iter()
            .any(|(entry, _)| entry.window.visible.is_none());
        let look_at = looked_at.map_or(now, |at| at + every);
        if never_looked || look_at <= now {
            return Step::Look(hidden.iter().map(|&(_, handle)| handle).collect());
        }
        for (entry, handle) in &mut hidden {
            // From then on a limit does it.
            if limit.is_none()
                && let Some(trim) = entry.window.trim()
            {
                entry.window.trimmed_at = Some(now);
                return act(entry.run, *handle, trim);
            }
        }
        // Nobody is told anything meanwhile, so not while a window could just appear.
        if every == LOOK_EVERY {
            for (entry, handle) in &mut hidden {
                if entry.may_flush() {
                    entry.window.flushed_at = Some(now);
                    return act(entry.run, *handle, Action::Flush);
                }
            }
        }
        Step::Wait(Some(look_at))
    }

    /// Notes which of the clients that were looked at had a visible window.
    fn looked(&self, handles: &[u64], visible: &[u64]) {
        for entry in self.entries().iter_mut() {
            let Some(handle) = entry.handle.filter(|handle| handles.contains(handle)) else {
                continue;
            };
            let is_visible = visible.contains(&handle);
            entry.window.visible = Some(is_visible);
            if is_visible && !entry.window.had_window {
                entry.window.had_window = true;
                entry.window.began_at = Some(Instant::now());
            }
            if !is_visible {
                entry.window.told_at = None;
            }
        }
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
        let link_code = group.goal.link_code.clone();
        let game_id = match group.goal.place_id {
            // All go to the same one anyway.
            _ if link_code.is_some() => None,
            Some(place_id) if group.same_server && !members.gave_up => {
                let game_id = server_for(&entries, &mut members, place_id, run, again)?;
                if members.gave_up && again {
                    // `play` may have returned already.
                    let _ = group.notices.send(Notice::MaybeDifferentServers);
                }
                game_id
            }
            _ => group.game_id.clone(),
        };
        let mut light = false;
        if let Some(me) = entries.iter_mut().find(|entry| entry.run == run) {
            me.sent_to = game_id.clone();
            light = me.running.hidden;
        }
        Ok(Target {
            place_id: group.goal.place_id,
            game_id,
            link_code,
            light,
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
    let all = entries
        .iter()
        .filter(|entry| entry.run != run && !entry.closing && members.runs.contains(&entry.run));
    // Nobody knows when its person comes, so another one leads.
    let (left, others): (Vec<&Entry>, Vec<&Entry>) = all.partition(|entry| {
        let knows = entry.server_in(place_id).is_some() || entry.may_tell(place_id);
        entry.running.phase == Phase::Verifying && !knows
    });
    members.left_one |= !left.is_empty();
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
    /// Takes one step at a time, each chosen from how things are then.
    async fn watch_windows(&self) {
        let mut changes = self.changes.subscribe();
        let mut looked_at = None;
        loop {
            changes.mark_unchanged();
            let acting = self.acting.lock().await;
            let step = self.next_step(looked_at);
            match step {
                Step::Act {
                    run,
                    handle,
                    action,
                } => {
                    self.starter.act(handle, action).await;
                    drop(acting);
                    if matches!(action, Action::Show | Action::PutBack) {
                        self.update(run, |entry| {
                            entry.window.hidden = false;
                            entry.window.ram_limit = None;
                            entry.window.one_core = Some(false);
                        });
                    }
                }
                Step::Look(handles) => {
                    drop(acting);
                    let visible = self.starter.visible(&handles).await;
                    self.looked(&handles, &visible);
                    looked_at = Some(Instant::now());
                }
                Step::Wait(Some(until)) => {
                    drop(acting);
                    let _ = timeout_at(until, changes.changed()).await;
                }
                Step::Wait(None) => {
                    drop(acting);
                    let _ = changes.changed().await;
                }
            }
        }
    }

    /// On its own, because it may take a while and nobody should have to wait for
    /// a window because of it.
    async fn watch_drawing(&self) {
        let mut changes = self.changes.subscribe();
        loop {
            changes.mark_unchanged();
            if self.starter.keep_drawing().await {
                sleep(DRAWING_EVERY).await;
            } else {
                let _ = changes.changed().await;
            }
        }
    }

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
            entry.again = None;
            entry.window = Window::opened();
            entry.wait_until = Instant::now() + GAME_ID_WITHIN;
            entry.running.since_ms = now_ms();
            if entry.running.place_id.is_none() {
                entry.running.phase = Phase::InApp;
            }
            true
        });
        if listed {
            tokio::spawn(self.follow(run, group.goal.place_id, started, group.notices.clone()));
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
        let mut heard = Heard::opened(place_id);
        let ended = loop {
            let time = heard.time();
            tokio::select! {
                biased;
                ended = &mut ended => break ended,
                Some(event) = events.recv() => {
                    let to_verify = self.change(|entries| {
                        let entry = entries.iter_mut().find(|entry| entry.run == run)?;
                        heard.hear(entry, event);
                        heard.takes_check().then_some(Notice::Verify {
                            user_id: entry.running.user_id,
                            hidden: entry.running.hidden,
                        })
                    });
                    if let Some(notice) = to_verify {
                        // Fails only if nobody listens.
                        let _ = notices.send(notice);
                    }
                }
                // After the events, which are still about the ended client.
                Ok(()) = updating.changed() => {
                    let updating = *updating.borrow_and_update();
                    heard = if updating { Heard::default() } else { Heard::opened(place_id) };
                    self.update(run, |entry| {
                        entry.running.place_id = place_id;
                        entry.set_updating(updating);
                    });
                }
                () = sleep_until(time.unwrap_or_else(Instant::now)), if time.is_some() => {
                    self.update(run, |entry| heard.time_is_up(entry));
                    self.rejoin_by_itself(run, &notices);
                }
            }
        };
        let error = ended.ok().and_then(Result::err);
        if error == Some(PlayError::TimedOut) {
            // Before the entry goes, because then the next one may start.
            self.late_timeouts.fetch_add(1, Ordering::SeqCst);
        }
        let stays = self.change(|entries| {
            let entry = entries.iter_mut().find(|entry| entry.run == run);
            entry.is_some_and(|entry| {
                let was_in_game = entry.running.phase == Phase::InGame;
                heard.client_ended(entry);
                let rejoins = was_in_game && self.rejoins();
                rejoins && entry.fell_out() || entry.stays_after_end(error.is_some())
            })
        });
        if stays {
            self.try_failed(run, error, &notices);
            return;
        }
        if let Some(entry) = self.remove(run)
            && let Some(error) = error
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

fn now_ms() -> u64 {
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    time.unwrap_or_default().as_millis() as u64
}

#[cfg(test)]
mod tests {
    mod automations;
    mod rejoin;

    use super::*;
    use crate::model::Secret;
    use std::collections::{HashMap, HashSet};

    use tokio::task::JoinHandle;
    use tokio::time::sleep;

    use super::heard::JOIN_WITHIN;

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
            self.play(users, place_id, same_server, users, sender).await;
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
        /// The clients that have a visible window.
        visible: HashSet<u64>,
        /// They don't do what they are told.
        hang: bool,
        /// The accounts whose client doesn't close.
        stuck: HashSet<u64>,
        /// How long it takes to tell them.
        act_takes: Duration,
        /// What the clients were told, and after how many milliseconds.
        acts: Vec<(u64, Action, u128)>,
        /// What was pressed in which client, and after how many milliseconds.
        visits: Vec<(u64, Vec<Press>, u128)>,
        visiting: bool,
        /// The accounts in whose window nothing can be pressed.
        refuses: HashSet<u64>,
        /// The clients that were looked at, and after how many milliseconds.
        looks: Vec<(Vec<u64>, u128)>,
        shows_leftovers: usize,
        flushes: usize,
        drawings: usize,
    }

    struct Client {
        events: mpsc::Sender<LogEvent>,
        ended: oneshot::Sender<Result<(), PlayError>>,
        updating: watch::Sender<bool>,
        route: Route,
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

        /// Roblox opens a window by itself.
        fn open_window(&self, user_id: u64) {
            self.state().visible.insert(handle(user_id));
        }

        /// What the clients were told since the last call.
        fn told(&self) -> Vec<(u64, Action)> {
            let acts = std::mem::take(&mut self.state().acts);
            let acts = acts.into_iter();
            acts.map(|(handle, action, _)| (handle - 100, action))
                .collect()
        }

        /// How long after each other the clients were looked at while the time
        /// went by.
        async fn looks_during(&self, time: Duration) -> Vec<u128> {
            self.state().looks.clear();
            sleep(time).await;
            let looks: Vec<u128> = self.state().looks.iter().map(|look| look.1).collect();
            looks.windows(2).map(|two| two[1] - two[0]).collect()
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
                let is_open = state.clients.contains_key(&handle(user_id));
                assert!(!is_open, "its client is still open");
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
                route,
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
            if !state.stuck.contains(&(handle - 100)) {
                state.clients.remove(&handle);
            }
        }

        async fn act(&self, handle: u64, action: Action) {
            let takes = self.state().act_takes;
            sleep(takes).await;
            let mut state = self.state();
            if action == Action::Flush {
                assert!(!state.visible.contains(&handle));
                state.flushes += 1;
                return;
            }
            let at = state.began.elapsed().as_millis();
            state.acts.push((handle, action, at));
            if state.hang {
                return;
            }
            match action {
                Action::Hide => {
                    state.visible.remove(&handle);
                }
                Action::Show | Action::PutBack => {
                    state.visible.insert(handle);
                }
                Action::Trim { .. } | Action::LimitRam(_) | Action::OneCore(_) | Action::Flush => {}
            }
        }

        /// Takes a second.
        async fn visit(&self, handle: u64, presses: Vec<Press>) -> bool {
            let was_visible = {
                let mut state = self.state();
                assert!(!state.visiting, "two visits at once");
                state.visiting = true;
                let at = state.began.elapsed().as_millis();
                state.visits.push((handle, presses, at));
                !state.visible.insert(handle)
            };
            sleep(SECOND).await;
            let mut state = self.state();
            state.visiting = false;
            if !was_visible {
                state.visible.remove(&handle);
            }
            !state.refuses.contains(&(handle - 100))
        }

        async fn visible(&self, handles: &[u64]) -> Vec<u64> {
            let mut state = self.state();
            let at = state.began.elapsed().as_millis();
            state.looks.push((handles.to_vec(), at));
            let visible = handles
                .iter()
                .filter(|handle| state.visible.contains(handle));
            visible.copied().collect()
        }

        async fn keep_drawing(&self) -> bool {
            self.state().drawings += 1;
            true
        }

        fn show_leftovers(&self) {
            self.state().shows_leftovers += 1;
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
            visible: HashSet::new(),
            hang: false,
            stuck: HashSet::new(),
            act_takes: Duration::ZERO,
            acts: Vec::new(),
            visits: Vec::new(),
            visiting: false,
            refuses: HashSet::new(),
            looks: Vec::new(),
            shows_leftovers: 0,
            flushes: 0,
            drawings: 0,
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
            tokio::spawn(async move {
                sessions
                    .play(&users, Some(PLACE), true, &users, sender)
                    .await
            })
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
        sessions.play(&[1, 2, 3], None, false, &[], sender).await;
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
        let after = one(&sessions);
        let expected = Running {
            place_id: Some(OTHER_PLACE),
            game_id: Some(server_of(9)),
            since_ms: after.since_ms,
            ..before
        };
        assert_eq!(after, expected);
    }

    /// The person reads it as the time in this server.
    #[tokio::test(start_paused = true)]
    async fn the_time_begins_again_with_every_server_and_outside_of_games() {
        let (sessions, fake) = sessions(None);
        sessions.play_through(&[1], Some(PLACE), true).await;
        let mut last = one(&sessions).since_ms;
        let events = [
            (joining(&server_of(1), PLACE), false),
            (LogEvent::Joined, true),
            (joining(&server_of(9), OTHER_PLACE), false),
            (LogEvent::Joined, true),
            (LogEvent::Left, true),
            (LogEvent::Left, false),
        ];
        for (event, begins) in events {
            // The clock of the computer doesn't stop for the test.
            std::thread::sleep(Duration::from_millis(5));
            fake.say(1, event).await;
            let now = one(&sessions).since_ms;
            assert_eq!(now > last, begins);
            last = now;
        }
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

    #[tokio::test(start_paused = true)]
    async fn it_waits_for_its_person_as_long_as_it_takes() {
        for hidden in [true, false] {
            let (sessions, fake) = sessions(None);
            let (sender, mut notices) = mpsc::unbounded_channel();
            let shown = if hidden { &[][..] } else { &[1] };
            sessions.play(&[1], Some(PLACE), true, shown, sender).await;
            fake.say(1, LogEvent::CheckShown).await;
            assert_eq!(one(&sessions).phase, Phase::Verifying);
            let told = Notice::Verify { user_id: 1, hidden };
            assert_eq!(all(&mut notices), [told]);

            sleep(20 * JOIN_WITHIN).await;
            assert_eq!(one(&sessions).phase, Phase::Verifying);
            // A new puzzle after a wrong answer is no news.
            fake.say(1, LogEvent::CheckShown).await;
            fake.say(1, LogEvent::CheckSolved).await;
            assert_eq!(one(&sessions).phase, Phase::Starting);
            fake.say(1, LogEvent::CheckShown).await;
            fake.say(1, LogEvent::CheckSolved).await;
            assert_eq!(all(&mut notices), []);

            // From then on it has to join as always.
            sleep(JOIN_WITHIN + SECOND).await;
            assert_eq!(one(&sessions).phase, Phase::Failed);
            rejoin::join(&fake, 1, &server_of(1)).await;
            assert_eq!(one(&sessions).phase, Phase::InGame);
            // What a game shows there is something else.
            fake.say(1, LogEvent::CheckShown).await;
            assert_eq!(one(&sessions).phase, Phase::InGame);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_window_can_be_shown_while_its_account_starts() {
        let (sessions, fake) = sessions(None);
        tokio::spawn(sessions.watch_windows());
        let (sender, _notices) = mpsc::unbounded_channel();
        sessions.play(&[1], Some(PLACE), true, &[], sender).await;
        fake.open_window(1);
        sleep(SECOND).await;
        assert_eq!(fake.told(), [(1, Action::Hide)]);
        assert_eq!(one(&sessions).phase, Phase::Starting);

        sessions.set_hidden(&[1], false);
        sleep(SECOND).await;
        assert_eq!(fake.told(), [(1, Action::Show)]);
        sleep(5 * SECOND).await;
        assert_eq!(fake.told(), []);
    }

    #[tokio::test(start_paused = true)]
    async fn who_solves_it_late_still_leads() {
        let (sessions, fake) = sessions(None);
        let playing = play(&sessions, &[1, 2]);
        sleep(OPENING + SECOND).await;
        fake.say(1, LogEvent::CheckShown).await;
        sleep(55 * SECOND).await;
        fake.say(1, LogEvent::CheckSolved).await;
        // It has the usual time to join again.
        sleep(20 * SECOND).await;
        assert_eq!(fake.targets().len(), 1);
        fake.say(1, joining(&server_of(1), PLACE)).await;
        let told = Notice::Verify {
            user_id: 1,
            hidden: false,
        };
        assert_eq!(playing.await.unwrap(), [told]);
        assert_eq!(fake.targets()[1], (2, Some(server_of(1))));
    }

    #[tokio::test(start_paused = true)]
    async fn if_the_first_waits_for_its_person_the_next_one_leads() {
        let (sessions, fake) = sessions(None);
        let playing = play(&sessions, &[1, 2, 3]);
        sleep(OPENING + SECOND).await;
        fake.say(1, LogEvent::CheckShown).await;
        // It has the usual time to do it.
        sleep(50 * SECOND).await;
        assert_eq!(fake.targets().len(), 1);
        sleep(10 * SECOND + OPENING).await;
        fake.say(2, joining(&server_of(2), PLACE)).await;
        // The first one will join any server.
        let told = Notice::Verify {
            user_id: 1,
            hidden: false,
        };
        let told = [told, Notice::MaybeDifferentServers];
        assert_eq!(playing.await.unwrap(), told);
        let second = Some(server_of(2));
        assert_eq!(fake.targets(), [(1, None), (2, None), (3, second)]);
    }

    #[tokio::test(start_paused = true)]
    async fn all_go_to_a_private_server_without_waiting() {
        let (sessions, fake) = sessions(None);
        let goal = Goal {
            place_id: Some(PLACE),
            link_code: Some(Secret::new("0912")),
        };
        let (sender, mut notices) = mpsc::unbounded_channel();
        let both = sessions.play(&[1, 2], goal.clone(), true, &[1, 2], sender);
        both.await;
        assert_eq!(all(&mut notices), []);
        assert_eq!(fake.times(), [0, 3]);
        for start in &fake.state().starts {
            assert_eq!(start.1.link_code, goal.link_code);
            assert_eq!(start.1.place_id, Some(PLACE));
        }
        rejoin::join(&fake, 1, &server_of(1)).await;

        // Another play doesn't follow them there: that needs the code.
        sessions.play_through(&[3], Some(PLACE), true).await;
        assert_eq!(fake.targets()[2], (3, None));
        assert_eq!(fake.state().starts[2].1.link_code, None);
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
            goal: Goal::default(),
            same_server: false,
            game_id: None,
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

    const TRIM: Action = Action::Trim { above: 0 };
    const TRIM_AGAIN: Action = Action::Trim {
        above: 500 * 1024 * 1024,
    };

    /// These accounts, open and hidden, but without a window yet.
    async fn hidden(users: &[u64]) -> (Arc<Sessions<Fake>>, Fake) {
        let (sessions, fake) = sessions(None);
        tokio::spawn(sessions.watch_windows());
        let nobody = mpsc::unbounded_channel().0;
        sessions.play(users, Some(PLACE), false, &[], nobody).await;
        (sessions, fake)
    }

    #[tokio::test(start_paused = true)]
    async fn a_start_shows_leftovers() {
        let (_sessions, fake) = sessions(None);

        // Before there is anything that could start an account.
        assert_eq!(fake.state().shows_leftovers, 1);
        assert_eq!(fake.targets(), []);
    }

    #[tokio::test(start_paused = true)]
    async fn only_those_not_shown_are_hidden() {
        let (sessions, fake) = sessions(None);
        tokio::spawn(sessions.watch_windows());
        let nobody = mpsc::unbounded_channel().0;
        let playing = sessions.play(&[1, 2, 3], Some(PLACE), false, &[2], nobody);
        let check = async {
            // Known from the beginning, long before the last one is open.
            sleep(Duration::from_millis(1)).await;
            let running = sessions.running().into_iter();
            running.map(|running| running.hidden).collect::<Vec<_>>()
        };
        let ((), hidden) = tokio::join!(playing, check);
        assert_eq!(hidden, [true, false, true]);

        for user_id in [1, 2, 3] {
            fake.open_window(user_id);
        }
        sleep(SECOND).await;

        assert_eq!(fake.told(), [(1, Action::Hide), (3, Action::Hide)]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_window_that_comes_back_is_hidden_again() {
        let quick = Duration::from_millis(250);
        let (sessions, fake) = hidden(&[1]).await;
        // Without a window there is nothing to hide yet, but the first one may come at
        // any moment.
        let looks = fake.looks_during(10 * SECOND).await;
        assert!(looks.len() > 600);
        assert!(looks.iter().all(|&after| after == 15), "{looks:?}");
        assert_eq!(fake.told(), []);

        // Also a second one right after the first.
        for _ in 0..2 {
            fake.open_window(1);
            sleep(quick).await;
            assert_eq!(fake.told(), [(1, Action::Hide)]);
            sleep(quick).await;
        }
        fake.say(1, LogEvent::Joined).await;
        sleep(29 * SECOND).await;
        assert_eq!(fake.told(), [(1, TRIM)]);
        fake.open_window(1);
        sleep(quick).await;
        assert_eq!(fake.told(), [(1, Action::Hide)]);

        sleep(3 * SECOND).await;
        assert_eq!(fake.looks_during(21 * SECOND).await, [2000; 9]);
        fake.open_window(1);
        sleep(2 * SECOND).await;
        assert_eq!(fake.told(), [(1, Action::Hide)]);
        // Once more would make it flash on the taskbar.
        sleep(10 * SECOND).await;
        assert_eq!(fake.told(), []);
        // One that hangs is told again after the next look.
        fake.state().hang = true;
        fake.open_window(1);
        sleep(10 * SECOND).await;
        assert_eq!(fake.told(), [(1, Action::Hide); 5]);
        assert!(one(&sessions).hidden);
    }

    #[tokio::test(start_paused = true)]
    async fn not_after_the_person_showed_it() {
        let (sessions, fake) = hidden(&[1, 2]).await;
        for user_id in [1, 2] {
            fake.open_window(user_id);
        }
        sleep(SECOND).await;
        fake.told();

        sessions.set_hidden(&[1], false);
        sleep(Duration::from_millis(1)).await;
        assert_eq!(fake.told(), [(1, Action::Show)]);
        assert!(!sessions.running()[0].hidden);

        // Showing it once more would only make it flicker.
        sessions.set_hidden(&[1], false);
        fake.open_window(1);
        fake.say(1, LogEvent::Joined).await;
        sleep(5 * 60 * SECOND).await;
        fake.state().acts.retain(|act| act.0 != handle(2));
        assert_eq!(fake.told(), []);

        // Until the person hides it, and then at once.
        sessions.set_hidden(&[1, 2], true);
        sleep(Duration::from_millis(1)).await;
        assert_eq!(fake.told(), [(1, Action::Hide), (1, TRIM)]);
        assert!(sessions.running()[0].hidden);
    }

    #[tokio::test(start_paused = true)]
    async fn the_last_wish_counts_also_while_a_window_is_told() {
        let (sessions, fake) = hidden(&[1]).await;
        fake.state().act_takes = SECOND / 2;
        fake.open_window(1);
        let is_visible = || fake.state().visible.contains(&handle(1));

        // Always while the one before is under way.
        for hidden in [false, true, false] {
            sleep(SECOND / 2).await;
            sessions.set_hidden(&[1], hidden);
        }
        sleep(3 * SECOND).await;
        assert!(is_visible());

        sessions.set_hidden(&[1], true);
        sleep(3 * SECOND).await;
        assert!(!is_visible());
    }

    #[tokio::test(start_paused = true)]
    async fn shown_before_it_opened_it_is_left_alone() {
        let (sessions, fake) = sessions(None);
        tokio::spawn(sessions.watch_windows());
        let nobody = mpsc::unbounded_channel().0;
        let playing = sessions.play(&[1], Some(PLACE), false, &[], nobody);
        let show = async {
            sleep(SECOND).await;
            sessions.set_hidden(&[1], false);
        };
        tokio::join!(playing, show);
        fake.open_window(1);

        sleep(10 * SECOND).await;

        assert_eq!(fake.told(), []);
        assert!(!one(&sessions).hidden);
    }

    #[tokio::test(start_paused = true)]
    async fn a_client_that_hangs_is_told_only_once_a_second() {
        let (sessions, fake) = hidden(&[1]).await;
        fake.state().hang = true;
        fake.open_window(1);

        sleep(10 * SECOND).await;
        let hides = fake.told();
        assert!((9..=11).contains(&hides.len()), "{hides:?}");

        // What the person wants still comes at once, and last.
        sessions.set_hidden(&[1], false);
        sleep(10 * SECOND).await;
        assert_eq!(fake.told(), [(1, Action::Show)]);
        sessions.set_hidden(&[1], true);
        sleep(Duration::from_millis(1)).await;
        assert_eq!(fake.told(), [(1, Action::Hide)]);
    }

    #[tokio::test(start_paused = true)]
    async fn trimmed_once_in_the_game_and_again_above_500_mb_at_most_once_a_minute() {
        let (sessions, fake) = hidden(&[1]).await;
        fake.say(1, joining(&server_of(1), PLACE)).await;
        sleep(20 * SECOND).await;
        assert_eq!(fake.told(), []);

        fake.say(1, LogEvent::Joined).await;
        // It still needs most of its memory while the game loads.
        sleep(14 * SECOND).await;
        assert_eq!(fake.told(), []);
        sleep(2 * SECOND).await;
        assert_eq!(fake.told(), [(1, TRIM)]);
        // A teleport doesn't start it over.
        fake.say(1, joining(&server_of(2), OTHER_PLACE)).await;
        fake.say(1, LogEvent::Joined).await;
        sleep(58 * SECOND).await;
        assert_eq!(fake.told(), []);
        sleep(4 * SECOND).await;
        assert_eq!(fake.told(), [(1, TRIM_AGAIN)]);
        sleep(55 * SECOND).await;
        assert_eq!(fake.told(), []);
        sleep(7 * SECOND).await;
        assert_eq!(fake.told(), [(1, TRIM_AGAIN)]);

        // Never one that is shown.
        sessions.set_hidden(&[1], false);
        sleep(5 * 60 * SECOND).await;
        assert_eq!(fake.told(), []);
    }

    #[tokio::test(start_paused = true)]
    async fn ram_is_limited_only_while_it_is_hidden_and_no_game_loads() {
        let (sessions, fake) = hidden(&[1]).await;
        let (most, more) = (Action::LimitRam(Some(150)), Action::LimitRam(Some(200)));
        sessions.set_ram_limit(Some(150));
        fake.open_window(1);
        fake.say(1, LogEvent::Joined).await;
        sleep(14 * SECOND).await;
        assert_eq!(fake.told(), [(1, Action::Hide)]);
        sleep(3 * SECOND).await;
        assert_eq!(fake.told(), [(1, TRIM), (1, most)]);
        // Once is enough.
        sleep(5 * 60 * SECOND).await;
        assert_eq!(fake.told(), []);

        sessions.set_ram_limit(Some(200));
        sleep(SECOND).await;
        assert_eq!(fake.told(), [(1, more)]);

        // The next game needs its memory while it loads.
        fake.say(1, joining(&server_of(2), OTHER_PLACE)).await;
        sleep(SECOND).await;
        assert_eq!(fake.told(), [(1, Action::LimitRam(None))]);
        fake.say(1, LogEvent::Joined).await;
        sleep(14 * SECOND).await;
        assert_eq!(fake.told(), []);
        sleep(3 * SECOND).await;
        assert_eq!(fake.told(), [(1, more)]);

        // Showing it ends the limit, and hiding it brings it back.
        sessions.set_hidden(&[1], false);
        sleep(5 * 60 * SECOND).await;
        assert_eq!(fake.told(), [(1, Action::Show)]);
        sessions.set_hidden(&[1], true);
        sleep(5 * SECOND).await;
        assert_eq!(fake.told(), [(1, Action::Hide), (1, more)]);

        // Without one it is trimmed now and then instead.
        sessions.set_ram_limit(None);
        sleep(SECOND).await;
        assert_eq!(fake.told(), [(1, Action::LimitRam(None)), (1, TRIM_AGAIN)]);
    }

    #[tokio::test(start_paused = true)]
    async fn only_hidden_ones_are_kept_on_one_core_also_one_that_was_started_like_that() {
        let (sessions, fake) = sessions(None);
        tokio::spawn(sessions.watch_windows());
        sessions.set_one_core(true);
        let nobody = mpsc::unbounded_channel().0;
        sessions.play(&[1], Some(PLACE), false, &[], nobody).await;
        sleep(SECOND).await;
        assert_eq!(fake.told(), [(1, Action::OneCore(true))]);
        // It never had a window that was hidden.
        sessions.set_hidden(&[1], false);
        sleep(SECOND).await;
        assert_eq!(fake.told(), [(1, Action::OneCore(false))]);

        sessions.set_hidden(&[1], true);
        fake.open_window(1);
        sleep(3 * SECOND).await;
        let told = fake.told();
        assert_eq!(told, [(1, Action::OneCore(true)), (1, Action::Hide)]);
        // Showing it gives it all of them anyway.
        sessions.set_hidden(&[1], false);
        sleep(SECOND).await;
        assert_eq!(fake.told(), [(1, Action::Show)]);
        sessions.set_hidden(&[1], true);
        sleep(3 * SECOND).await;
        let told = fake.told();
        assert_eq!(told, [(1, Action::OneCore(true)), (1, Action::Hide)]);

        sessions.set_one_core(false);
        sleep(SECOND).await;
        assert_eq!(fake.told(), [(1, Action::OneCore(false))]);
    }

    #[tokio::test(start_paused = true)]
    async fn once_a_minute_a_hidden_one_gives_back_what_it_doesnt_draw() {
        let (sessions, fake) = hidden(&[1]).await;
        fake.open_window(1);
        fake.say(1, LogEvent::Joined).await;
        sleep(10 * SECOND).await;
        assert_eq!(fake.state().flushes, 0);
        sleep(110 * SECOND).await;
        assert_eq!(fake.state().flushes, 2);

        // Not while its next game loads.
        fake.say(1, joining(&server_of(2), OTHER_PLACE)).await;
        sleep(50 * SECOND).await;
        assert_eq!(fake.state().flushes, 2);
        fake.say(1, LogEvent::Joined).await;
        sessions.set_hidden(&[1], false);
        sleep(120 * SECOND).await;
        assert_eq!(fake.state().flushes, 2);
    }

    #[tokio::test(start_paused = true)]
    async fn minimized_windows_are_kept_drawing_also_at_the_very_end() {
        let (sessions, fake) = hidden(&[1]).await;
        sleep(SECOND).await;
        let before = fake.state().drawings;
        sleep(10 * SECOND).await;
        assert_eq!(fake.state().drawings - before, 20);

        fake.state().drawings = 0;
        sessions.put_back_hidden().await;
        assert!(fake.state().drawings > 0);
    }

    #[tokio::test(start_paused = true)]
    async fn an_update_keeps_it_hidden() {
        let (sessions, fake) = hidden(&[1]).await;
        fake.open_window(1);
        fake.say(1, LogEvent::Joined).await;
        sleep(16 * SECOND).await;
        assert_eq!(fake.told(), [(1, Action::Hide), (1, TRIM)]);

        // Nothing is looked at or told while there is no client.
        fake.update(1, true).await;
        assert!(one(&sessions).hidden);
        assert_eq!(fake.looks_during(60 * SECOND).await, []);
        fake.update(1, false).await;
        fake.open_window(1);
        sleep(SECOND).await;

        assert!(one(&sessions).hidden);
        assert_eq!(fake.told(), [(1, Action::Hide)]);
        // The new one gets into the game later.
        fake.say(1, LogEvent::Joined).await;
        sleep(16 * SECOND).await;
        assert_eq!(fake.told(), [(1, TRIM)]);

        // One that was shown meanwhile stays shown, and nothing has to undo what
        // the old one was told.
        fake.update(1, true).await;
        sessions.set_hidden(&[1], false);
        fake.update(1, false).await;
        fake.open_window(1);
        sleep(10 * SECOND).await;
        assert_eq!(fake.told(), []);
    }

    #[tokio::test(start_paused = true)]
    async fn quitting_puts_hidden_windows_on_the_taskbar() {
        let (sessions, fake) = hidden(&[1, 2, 3]).await;
        for user_id in [1, 2] {
            fake.open_window(user_id);
        }
        sleep(SECOND).await;
        sessions.set_hidden(&[2], false);
        sleep(SECOND).await;
        fake.told();
        let began = Instant::now();

        sessions.put_back_hidden().await;

        // 3 has no window yet, so nothing was done to it.
        assert_eq!(fake.told(), [(1, Action::PutBack)]);
        assert_eq!(began.elapsed(), Duration::ZERO);
        fake.open_window(3);
        sleep(10 * SECOND).await;
        assert_eq!(fake.told(), []);
    }

    #[tokio::test(start_paused = true)]
    async fn quitting_closes_all_that_were_opened_here_at_once() {
        let everyone: Vec<u64> = (1..=50).collect();
        let (sessions, fake) = hidden(&everyone).await;
        let began = Instant::now();

        sessions.begin_to_quit();
        sessions.close_all().await;

        // Each takes a second.
        assert_eq!(began.elapsed(), SECOND);
        let mut closed = fake.state().closed.clone();
        closed.sort_unstable();
        assert_eq!(
            closed,
            everyone.iter().map(|id| handle(*id)).collect::<Vec<_>>()
        );
        assert!(fake.state().clients.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn quitting_goes_on_if_a_client_reacts_slowly() {
        let (sessions, fake) = hidden(&[1]).await;
        fake.open_window(1);
        sleep(SECOND).await;
        fake.state().act_takes = 60 * SECOND;
        let began = Instant::now();

        sessions.put_back_hidden().await;

        assert_eq!(began.elapsed(), PUT_BACK_WITHIN);
    }

    #[tokio::test(start_paused = true)]
    async fn one_that_is_being_closed_is_not_hidden_again() {
        let (sessions, fake) = hidden(&[1]).await;
        fake.open_window(1);
        sleep(SECOND).await;
        assert_eq!(fake.told(), [(1, Action::Hide)]);

        // Closing takes a second.
        let ask = async {
            sleep(SECOND / 10).await;
            fake.open_window(1);
            sleep(SECOND / 2).await;
            assert_eq!(sessions.running().len(), 1);
        };
        tokio::join!(sessions.close(1), ask);

        assert_eq!(fake.told(), []);
    }

    /// Its log never says anything, so nobody knows when it is in the game.
    #[tokio::test(start_paused = true)]
    async fn without_a_log_the_first_window_counts() {
        let (sessions, fake) = hidden(&[1]).await;
        sleep(20 * SECOND).await;
        fake.open_window(1);
        sleep(59 * SECOND).await;
        assert_eq!(fake.told(), [(1, Action::Hide)]);
        assert_eq!(fake.looks_during(SECOND / 2).await, [250]);

        sleep(SECOND).await;
        assert_eq!(fake.told(), [(1, TRIM)]);
        sleep(4 * SECOND).await;
        assert_eq!(fake.looks_during(21 * SECOND).await, [2000; 9]);
        sleep(40 * SECOND).await;
        assert_eq!(fake.told(), [(1, TRIM_AGAIN)]);

        // A new client begins again.
        fake.update(1, true).await;
        sleep(30 * SECOND).await;
        fake.update(1, false).await;
        sleep(59 * SECOND).await;
        assert_eq!(fake.told(), []);
        assert_eq!(fake.looks_during(SECOND / 2).await, [250]);
        assert_eq!(one(&sessions).phase, Phase::Starting);
    }

    #[tokio::test(start_paused = true)]
    async fn without_a_log_and_a_window_the_process_counts() {
        let (_sessions, fake) = hidden(&[1]).await;
        sleep(59 * SECOND).await;
        assert_eq!(fake.told(), []);
        assert_eq!(fake.looks_during(SECOND / 2).await, [250]);

        sleep(3 * SECOND).await;

        assert_eq!(fake.told(), [(1, TRIM)]);
        assert_eq!(fake.looks_during(21 * SECOND).await, [2000; 9]);
    }

    /// It says something, but not that it is in the game.
    #[tokio::test(start_paused = true)]
    async fn a_log_without_a_join_counts_like_none() {
        let (_sessions, fake) = hidden(&[1]).await;
        fake.say(1, joining(&server_of(1), PLACE)).await;
        sleep(59 * SECOND).await;
        assert_eq!(fake.told(), []);
        assert_eq!(fake.looks_during(SECOND / 2).await, [250]);

        sleep(3 * SECOND).await;

        assert_eq!(fake.told(), [(1, TRIM)]);
        assert_eq!(fake.looks_during(21 * SECOND).await, [2000; 9]);
    }

    #[tokio::test(start_paused = true)]
    async fn quitting_puts_back_one_that_is_just_being_closed() {
        let (sessions, fake) = hidden(&[1]).await;
        fake.open_window(1);
        sleep(SECOND).await;
        fake.told();

        // It takes a second, and the launcher may be gone before.
        let quit = async {
            sleep(SECOND / 2).await;
            sessions.put_back_hidden().await;
            fake.told()
        };
        let ((), told) = tokio::join!(sessions.close(1), quit);

        assert_eq!(told, [(1, Action::PutBack)]);
    }

    #[tokio::test(start_paused = true)]
    async fn one_look_is_enough_for_all_clients() {
        let everyone: Vec<u64> = (1..=50).collect();
        let (sessions, fake) = hidden(&everyone).await;
        for &user_id in &everyone {
            fake.say(user_id, LogEvent::Joined).await;
        }
        sleep(40 * SECOND).await;

        assert_eq!(fake.looks_during(21 * SECOND).await, [2000; 9]);
        let handles: Vec<u64> = everyone.iter().map(|&id| handle(id)).collect();
        for (looked_at, _) in &fake.state().looks {
            assert_eq!(*looked_at, handles);
        }

        // And none at all while nobody is hidden.
        sessions.set_hidden(&everyone, false);
        sleep(SECOND).await;
        assert_eq!(fake.looks_during(60 * SECOND).await, []);
    }
}
