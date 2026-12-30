//! The real `Starter`: gets a ticket, opens Roblox, follows its log, and brings
//! a client back that ended because Roblox updated itself.
//!
//! The first client starts alone, until it is clear that Roblox isn't outdated. The
//! ones after it start quickly, one every second or as set, without waiting for each
//! other.

use std::collections::hash_map::RandomState;
use std::collections::{HashMap, HashSet};
use std::hash::BuildHasher;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};
use std::{fs, io};

use tokio::sync::{Notify, OwnedMutexGuard, mpsc, oneshot, watch};
use tokio::task::spawn_blocking;
use tokio::time::{Instant, sleep, sleep_until, timeout_at};

use super::{Action, Notice, Notices, PlayError, Route, Started, Starter, now_ms};
use crate::IS_REAL;
use crate::light::{Light, Start};
use crate::link::{Target, launch_link};
use crate::log_reader::{
    LogEvent, Owner, find_log, find_log_of, find_older_log_of, find_own_log, follow,
};
use crate::model::Secret;
use crate::platform::drawing::Drawing;
use crate::platform::lock::LoginFile;
use crate::platform::processes::{self, StartError};
use crate::platform::quiet;
use crate::platform::visit;
use crate::platform::{ABILITIES, Launch, OWN_FILES, PUTS_BACK_AT_END, Press, folders, runtimes};
use crate::requests::{Requests, UnderWay};
use crate::storage::{Store, with_retries};
use crate::web::{Web, WebError};

const LOOK_EVERY: Duration = Duration::from_millis(500);
/// How long a client has to begin its log.
const LOG_WITHIN: Duration = Duration::from_secs(15);
/// How long nothing else is started after a client that was started and didn't join
/// yet. An outdated one ends 2 to 3 seconds after it was found. If two did that at
/// once, nobody could tell whose client the update opens again.
const SETTLES_WITHIN: Duration = Duration::from_secs(5);
/// The same while another client waits in the tray, which may take over the start.
/// Measured by others: the one that was started ends after 4 to 5 seconds then.
const TAKEN_OVER_WITHIN: Duration = Duration::from_secs(15);
/// How long after that the other one has to show a window.
const SHOWS_WITHIN: Duration = Duration::from_secs(30);
/// How long after it was opened a client has read the files that `Light` changes.
/// Measured: 4 seconds were enough.
const FILES_READ_WITHIN: Duration = Duration::from_secs(5);
/// The same for one that starts quickly, from when its program was started. Several
/// load at once then, so it gets more time.
const FILES_READ_QUICKLY_WITHIN: Duration = Duration::from_secs(10);
/// How long after the last client the next one may start quickly.
const QUICK_FOR: Duration = Duration::from_secs(60);
/// How long the log of one that started quickly is looked for as often as anything.
/// It usually says whose it is within two seconds.
const LOG_SOON_WITHIN: Duration = Duration::from_secs(60);
/// And from then on, as long as the client is open. It may be waiting for a person.
const LOOK_LATER_EVERY: Duration = Duration::from_secs(5);
/// After the first "too many requests". Then twice as long each time.
const FIRST_WAIT: Duration = Duration::from_secs(15);
const LONGEST_WAIT: Duration = Duration::from_secs(300);
/// Roblox may ask for more than that, but not for any time.
const LONGEST_ASKED: Duration = Duration::from_secs(900);
/// Without another one for so long after a wait, the waits begin anew.
const LIMIT_FORGOTTEN_AFTER: Duration = Duration::from_secs(60);
/// How long to go on if another program blocks them.
const FILES_BACK_WITHIN: Duration = Duration::from_secs(30);
/// A client that lived longer didn't end for an update.
const EARLY: Duration = Duration::from_secs(15);
const EARLY_WITH_PLACE: Duration = Duration::from_secs(60);
/// The installer may appear just after the client has ended.
const SIGNS_WITHIN: Duration = Duration::from_secs(2);
const UPDATE_WITHIN: Duration = Duration::from_secs(120);
/// How long after an update a client may appear by itself.
const APPEARS_WITHIN: Duration = Duration::from_secs(5);
/// How long a client that appeared has to live to count.
const STAYS_FOR: Duration = Duration::from_secs(2);

/// Why there is no ticket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoTicket {
    /// Roblox got too many requests, and how long it wants to have a break.
    TooMany(Option<Duration>),
    Failed(PlayError),
}

impl From<PlayError> for NoTicket {
    fn from(error: PlayError) -> NoTicket {
        NoTicket::Failed(error)
    }
}

/// What the starter needs from Roblox and Windows, so that tests can replace it.
pub trait System: Send + Sync {
    /// A fresh ticket for the account.
    fn ticket(
        &self,
        user_id: u64,
        notices: &Notices,
    ) -> impl Future<Output = Result<Secret, NoTicket>> + Send;
    /// What a client that is started now finds in Roblox's files. A light one needs less
    /// of the computer.
    fn files_for(&self, light: bool) -> Start;
    /// The `link` leads to the `target`. If `files_are_changed` then, `put_files_back`
    /// has to be called once it has started. For `quickly` see
    /// `processes::start_directly`.
    fn open(
        &self,
        user_id: u64,
        target: &Target,
        files: Start,
        link: &Secret,
        quickly: bool,
    ) -> impl Future<Output = Result<processes::Client, StartError>> + Send;
    /// How long to wait at least between two that are opened.
    fn cooldown(&self) -> Duration;
    /// Whether Roblox's files are different for a client that starts.
    fn files_are_changed(&self) -> bool;
    fn put_files_back(&self) -> impl Future<Output = ()> + Send;
    /// See `LoginFile`. Has to be called again and again while clients run.
    fn guard_login(&self, on: bool) -> impl Future<Output = ()> + Send;
    /// Returns when this client is gone.
    fn ended(&self, pid: u32) -> impl Future<Output = ()> + Send;
    fn close(&self, pid: u32) -> impl Future<Output = ()> + Send;
    /// All clients, oldest first, without those that Roblox started for the tray. None
    /// if Windows can't tell.
    fn clients(&self) -> impl Future<Output = Option<Vec<u32>>> + Send;
    /// See `processes::end_waiting`.
    fn end_waiting(&self) -> impl Future<Output = Vec<u32>> + Send;
    fn installer_runs(&self) -> impl Future<Output = Option<bool>> + Send;
    fn act(&self, pid: u32, action: Action) -> impl Future<Output = ()> + Send;
    /// See `Starter::visit`.
    fn visit(&self, pid: u32, presses: Vec<Press>) -> impl Future<Output = bool> + Send;
    /// Those of the clients that have a visible window.
    fn visible(&self, pids: Vec<u32>) -> impl Future<Output = Vec<u32>> + Send;
    /// See `Light::look_after`. `any_runs` is whether a client runs that was opened
    /// here. True as long as one could still change what is the person's own.
    fn look_after_files(&self, any_runs: bool) -> impl Future<Output = bool> + Send;
    /// See `Drawing::keep`.
    fn keep_drawing(&self, pids: Vec<u32>) -> impl Future<Output = ()> + Send;
    /// See `Starter::show_leftovers`.
    fn show_leftovers(&self);
    /// See `runtimes::signed_in`.
    fn signed_in(&self, user_id: u64, is_right: bool) -> impl Future<Output = ()> + Send;
}

/// The real one. What differs between the systems is in `platform`.
pub struct Computer {
    store: Arc<Store>,
    logins: Logins,
    light: Arc<Light>,
    drawing: Arc<Mutex<Drawing>>,
    /// Roblox's own folder.
    folder: PathBuf,
    login: Mutex<LoginFile>,
}

impl System for Computer {
    async fn ticket(&self, user_id: u64, notices: &Notices) -> Result<Secret, NoTicket> {
        self.logins.ticket(user_id, notices).await
    }

    fn files_for(&self, light: bool) -> Start {
        let settings = self.store.saved().settings;
        Start {
            // Also a shown one. Hidden later on, it would keep the pictures of every game
            // it has left with Direct3D.
            vulkan: ABILITIES.vulkan,
            potato: settings.potato_graphics && ABILITIES.graphics_flags,
            fps: light.then(|| settings.fps_cap.into()),
            muted: settings.muted,
            save_ram: settings.save_ram && ABILITIES.save_ram,
        }
    }

    async fn open(
        &self,
        user_id: u64,
        target: &Target,
        start: Start,
        link: &Secret,
        quickly: bool,
    ) -> Result<processes::Client, StartError> {
        let launch = Launch {
            user_id,
            target: target.clone(),
            link: link.clone(),
            files: start,
            one_core: target.light && ABILITIES.one_core && self.store.saved().settings.one_core,
        };
        let has_flags = ABILITIES.graphics_flags;
        if OWN_FILES {
            return processes::start_directly(&launch).await;
        }
        if start.changes_files() {
            let files = self.light.clone();
            let prepare = move || {
                let version = has_flags.then(processes::current_version).flatten();
                files.prepare(version.as_deref(), start);
            };
            let _ = spawn_blocking(prepare).await;
        } else {
            self.put_files_back().await;
        }
        let opened = if quickly {
            processes::start_directly(&launch).await
        } else {
            processes::start(&launch).await
        };
        if opened.is_err() {
            self.put_files_back().await;
        }
        opened
    }

    fn cooldown(&self) -> Duration {
        let seconds: u32 = self.store.saved().settings.start_cooldown.into();
        Duration::from_secs(seconds.into())
    }

    fn files_are_changed(&self) -> bool {
        self.light.is_prepared()
    }

    async fn put_files_back(&self) {
        let began = Instant::now();
        loop {
            let files = self.light.clone();
            let is_done = spawn_blocking(move || files.put_back()).await;
            // After that the next start or the end of the app tries it again.
            if is_done.unwrap_or(true) || began.elapsed() >= FILES_BACK_WITHIN {
                return;
            }
            sleep(LOOK_EVERY).await;
        }
    }

    async fn guard_login(&self, on: bool) {
        let mut login = self.login.lock().unwrap_or_else(PoisonError::into_inner);
        match on {
            true => login.hold(&self.folder),
            false => login.let_go(),
        }
    }

    async fn ended(&self, pid: u32) {
        processes::ended(pid).await;
    }

    async fn close(&self, pid: u32) {
        processes::close(pid).await;
    }

    async fn clients(&self) -> Option<Vec<u32>> {
        processes::clients().await
    }

    async fn end_waiting(&self) -> Vec<u32> {
        let end = move || match IS_REAL {
            true => processes::end_waiting(),
            false => processes::waiting(),
        };
        spawn_blocking(end).await.unwrap_or_default()
    }

    async fn installer_runs(&self) -> Option<bool> {
        processes::installer_runs().await
    }

    async fn act(&self, pid: u32, action: Action) {
        let drawing = self.drawing.clone();
        let act = move || {
            let is_possible = match action {
                Action::Trim { .. } | Action::LimitRam(_) => ABILITIES.ram_limit,
                Action::OneCore(_) => ABILITIES.one_core,
                _ => true,
            };
            if let Some(client) = quiet::Client::open(pid).filter(|_| is_possible) {
                match action {
                    Action::Hide => client.hide(),
                    Action::Show => client.show(),
                    Action::PutBack => client.put_back(),
                    Action::Trim { above } => client.trim(above),
                    Action::LimitRam(most) => client.limit_ram(most),
                    Action::OneCore(on) => client.one_core(on),
                    Action::Flush => visit::flush(&client, &drawing),
                }
            }
        };
        let _ = spawn_blocking(act).await;
    }

    async fn visit(&self, pid: u32, presses: Vec<Press>) -> bool {
        let drawing = self.drawing.clone();
        let visit = move || {
            let client = quiet::Client::open(pid);
            client.is_some_and(|client| visit::visit(&client, &presses, &drawing))
        };
        spawn_blocking(visit).await.unwrap_or(false)
    }

    async fn visible(&self, pids: Vec<u32>) -> Vec<u32> {
        let look = spawn_blocking(move || quiet::with_visible_window(&pids));
        look.await.unwrap_or_default()
    }

    async fn look_after_files(&self, any_runs: bool) -> bool {
        let files = self.light.clone();
        let look_after = move || {
            files.look_after();
            // One could be left from before this launcher.
            let runs = any_runs || processes::list(processes::ROBLOX) != Some(Vec::new());
            if !runs {
                files.forget();
            }
        };
        if self.light.is_noted() {
            let _ = spawn_blocking(look_after).await;
        }
        self.light.is_noted()
    }

    async fn keep_drawing(&self, pids: Vec<u32>) {
        let drawing = self.drawing.clone();
        let keep = move || {
            let mut drawing = drawing.lock().unwrap_or_else(PoisonError::into_inner);
            drawing.keep(&pids);
        };
        let _ = spawn_blocking(keep).await;
    }

    async fn signed_in(&self, user_id: u64, is_right: bool) {
        let _ = spawn_blocking(move || runtimes::signed_in(user_id, is_right)).await;
    }

    fn show_leftovers(&self) {
        if !IS_REAL {
            return;
        }
        self.light.put_back();
        quiet::show_leftovers();
    }
}

/// Gets tickets with the saved sessions and keeps those up to date.
struct Logins {
    store: Arc<Store>,
    web: Arc<Web>,
    requests: Requests,
}

impl Logins {
    /// Fails if the app is quitting. Never drop this halfway: Roblox may just be
    /// replacing the session.
    async fn ticket(&self, user_id: u64, notices: &Notices) -> Result<Secret, NoTicket> {
        let _under_way = self.requests.begin().ok_or(PlayError::Other)?;
        let store = self.store.clone();
        let session = spawn_blocking(move || (store.session(user_id), store.is_locked())).await;
        let (session, is_locked) = session.unwrap_or_default();
        let Some(mut session) = session else {
            if is_locked {
                return Err(PlayError::LoginsLocked.into());
            }
            self.expired(user_id, None).await;
            return Err(PlayError::LoginExpired.into());
        };
        let reply = self.web.ticket(&session).await;
        // Before anything else, and also if the call failed: the old session
        // may no longer work.
        if let Some(renewed) = reply.new_session {
            let (old, new) = (session.clone(), renewed.clone());
            let save = move |store: &Store| store.renew_session(user_id, &old, &new);
            match self.save(save).await {
                Ok(true) => session = renewed,
                // The person logged in again or removed the account.
                Ok(false) => {}
                Err(_) => {
                    // Fails only if nobody listens.
                    let _ = notices.send(Notice::LoginNotSaved(user_id));
                }
            }
        }
        if reply.value == Err(WebError::LoginExpired) {
            self.expired(user_id, Some(session)).await;
        }
        reply.value.map_err(|error| match error {
            WebError::LoginExpired => PlayError::LoginExpired.into(),
            WebError::TooManyRequests(asked) => NoTicket::TooMany(asked),
            WebError::NoConnection => PlayError::NoConnection.into(),
            WebError::NotFound | WebError::Unexpected(_) => PlayError::Other.into(),
        })
    }

    async fn expired(&self, user_id: u64, session: Option<Secret>) {
        let save = move |store: &Store| {
            store.update_if_session(user_id, session.as_ref(), |saved| {
                for account in &mut saved.accounts {
                    account.needs_login |= account.user_id == user_id;
                }
            })
        };
        // If it fails, the next start finds out again.
        let _ = self.save(save).await;
    }

    /// False if the session isn't the saved one anymore.
    async fn save(
        &self,
        save: impl Fn(&Store) -> io::Result<bool> + Send + 'static,
    ) -> io::Result<bool> {
        let store = self.store.clone();
        spawn_blocking(move || with_retries(|| save(&store))).await?
    }
}

pub struct RobloxStarter<W = Computer> {
    inner: Arc<Inner<W>>,
}

struct Inner<W> {
    system: W,
    /// Roblox's own folder, with its versions.
    folder: PathBuf,
    logs_folder: PathBuf,
    requests: Requests,
    /// See `Turn`.
    turn: Arc<tokio::sync::Mutex<Line>>,
    /// Who may still be reading Roblox's files. Held while a client is opened, and
    /// while the files are put back after one that started quickly.
    reading: tokio::sync::Mutex<Option<Reading>>,
    /// Counts the clients that didn't come in time.
    timeouts: AtomicU64,
    /// By the handle in their `Started`.
    clients: Mutex<HashMap<u64, Client>>,
    /// Counts the handles. Windows reuses process ids, so those won't do.
    handles: AtomicU64,
    /// The newest one of each account, also when its client is gone.
    logs: Mutex<HashMap<u64, PathBuf>>,
}

/// Only who has this may open a client. It is kept until the client has its log and
/// can't be outdated anymore, or two could get the same one. One that starts quickly
/// gives it away at once.
type Turn = OwnedMutexGuard<Line>;

#[derive(Default)]
struct Line {
    /// The logs that belong to a client already.
    logs: HashSet<PathBuf>,
    /// Until then clients may start quickly: Roblox isn't outdated, and its program
    /// is the client itself.
    quick_until: Option<Instant>,
    /// When the last one was opened.
    last: Option<Instant>,
    limit: Option<Limit>,
}

/// Roblox got too many requests.
#[derive(Clone, Copy)]
struct Limit {
    /// How long the wait is without what Roblox asks for.
    wait: Duration,
    until: Instant,
}

impl Limit {
    /// One more, after the `last` one.
    fn after(last: Option<Limit>, asked: Option<Duration>) -> Limit {
        let last = last.filter(|last| last.until.elapsed() < LIMIT_FORGOTTEN_AFTER);
        let wait = last.map_or(FIRST_WAIT, |last| (last.wait * 2).min(LONGEST_WAIT));
        let asked = asked.unwrap_or_default().min(LONGEST_ASKED);
        Limit {
            wait,
            until: Instant::now() + wait.max(asked),
        }
    }
}

/// The last client that was opened. It reads Roblox's files, which are as in `files`.
struct Reading {
    files: Start,
    began: Instant,
    until: Instant,
}

struct Client {
    user_id: u64,
    /// None while an update replaces it.
    pid: Option<u32>,
    /// No other client may come, and one that does is closed.
    closing: bool,
}

/// A client that was just found.
struct Found {
    pid: u32,
    /// An update opened it, not the launcher.
    by_update: bool,
    /// See `processes::Client`.
    is_direct: bool,
    own_logs: Vec<PathBuf>,
    /// It doesn't hold up the next one. Then this has the logs that aren't its own.
    quickly: Option<HashSet<PathBuf>>,
    /// The clients that waited in the tray when it was opened. One of them may take
    /// over.
    waiting: Vec<u32>,
    /// It did that, so its log is older than `since`.
    took_over: bool,
    /// See `Owner`. Only those that start quickly need it.
    tracker: u64,
    began: Instant,
    /// Its log isn't older than this.
    since: SystemTime,
    at: Instant,
}

/// How it goes on after an update.
enum Next {
    /// This client appeared by itself.
    Use(u32),
    StartAgain,
}

impl RobloxStarter {
    /// For `changed` see the note of `Light::new`.
    pub fn new(
        store: Arc<Store>,
        web: Arc<Web>,
        requests: Requests,
        changed: PathBuf,
    ) -> RobloxStarter {
        let logins = Logins {
            store: store.clone(),
            web,
            requests: requests.clone(),
        };
        let folder = folders::roblox();
        let system = Computer {
            store,
            logins,
            light: Arc::new(Light::new(folder.clone(), changed)),
            drawing: Arc::default(),
            folder: folder.clone(),
            login: Mutex::default(),
        };
        RobloxStarter::with(system, folder, folders::roblox_logs(), requests)
    }

    /// Gives Roblox its files back, because the app ends right now. Blocks for a
    /// moment.
    pub fn end(&self) {
        self.inner.system.light.put_back();
        // Otherwise the next launcher does that, see `PUTS_BACK_AT_END`.
        if PUTS_BACK_AT_END {
            self.inner.system.show_leftovers();
        }
    }
}

/// Both know the same clients.
impl<W> Clone for RobloxStarter<W> {
    fn clone(&self) -> RobloxStarter<W> {
        RobloxStarter {
            inner: self.inner.clone(),
        }
    }
}

impl<W> RobloxStarter<W> {
    /// The process id of the account's client. None if none is open, also while
    /// an update replaces it.
    pub fn pid(&self, user_id: u64) -> Option<u32> {
        let clients = self.inner.clients();
        // One that is being closed can still be there while the next one opens.
        let own = clients.iter().filter(|(_, c)| c.user_id == user_id);
        own.max_by_key(|&(handle, _)| handle)?.1.pid
    }

    /// The log of the account's client, or of the one it had last.
    pub fn log(&self, user_id: u64) -> Option<PathBuf> {
        self.inner.logs().get(&user_id).cloned()
    }

    fn with(
        system: W,
        folder: PathBuf,
        logs_folder: PathBuf,
        requests: Requests,
    ) -> RobloxStarter<W> {
        RobloxStarter {
            inner: Arc::new(Inner {
                system,
                folder,
                logs_folder,
                requests,
                turn: Arc::default(),
                reading: Default::default(),
                timeouts: AtomicU64::new(0),
                clients: Mutex::default(),
                handles: AtomicU64::new(0),
                logs: Mutex::default(),
            }),
        }
    }
}

impl<W: System + 'static> Starter for RobloxStarter<W> {
    async fn start(
        &self,
        user_id: u64,
        route: Route,
        notices: &Notices,
    ) -> Result<Option<Started>, PlayError> {
        let timeouts = self.inner.timeouts.load(Ordering::SeqCst);
        let turn = self.inner.turn.clone().lock_owned().await;
        if self.inner.timeouts.load(Ordering::SeqCst) != timeouts {
            // That client could still come and be taken for this one. The one
            // who started it may have cancelled, so it isn't told otherwise.
            return Err(PlayError::TimedOut);
        }
        let (answer, result) = oneshot::channel();
        let (accept, accepted) = oneshot::channel();
        // On its own, so that cancelling this breaks nothing off halfway.
        let run = self.inner.clone();
        tokio::spawn(run.run(user_id, route, notices.clone(), turn, answer, accepted));
        let result = result.await.unwrap_or(Err(PlayError::Other));
        let _ = accept.send(());
        result
    }

    async fn close(&self, handle: u64) {
        self.inner.close(handle).await;
    }

    async fn act(&self, handle: u64, action: Action) {
        if matches!(action, Action::Show | Action::PutBack) {
            // It could have been minimized only just now. Afterwards it would be too
            // late: that could hide the window again.
            self.keep_drawing().await;
        }
        for (_, pid) in self.inner.pids(&[handle]) {
            self.inner.system.act(pid, action).await;
        }
    }

    async fn visit(&self, handle: u64, presses: Vec<Press>) -> bool {
        match self.inner.pids(&[handle])[..] {
            [(_, pid)] => self.inner.system.visit(pid, presses).await,
            // An update just replaces it.
            _ => false,
        }
    }

    async fn visible(&self, handles: &[u64]) -> Vec<u64> {
        let clients = self.inner.pids(handles);
        let pids = clients.iter().map(|&(_, pid)| pid).collect();
        let visible = self.inner.system.visible(pids).await;
        let clients = clients.into_iter();
        let clients = clients.filter(|(_, pid)| visible.contains(pid));
        clients.map(|(handle, _)| handle).collect()
    }

    async fn keep_drawing(&self) -> bool {
        let (any, open): (bool, Vec<u32>) = {
            let clients = self.inner.clients();
            let open = clients.values().filter_map(|client| client.pid);
            (!clients.is_empty(), open.collect())
        };
        // One that is just being opened isn't among them yet.
        let opens = self.inner.reading.try_lock().is_err();
        self.inner.system.guard_login(any || opens).await;
        let has_changed_files = self.inner.system.look_after_files(any).await;
        if any {
            self.inner.system.keep_drawing(open).await;
        }
        any || opens || has_changed_files
    }

    fn show_leftovers(&self) {
        self.inner.system.show_leftovers();
    }
}

impl<W> Inner<W> {
    fn clients(&self) -> MutexGuard<'_, HashMap<u64, Client>> {
        self.clients.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn logs(&self) -> MutexGuard<'_, HashMap<u64, PathBuf>> {
        self.logs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Those of the clients that are open, each with its process id.
    fn pids(&self, handles: &[u64]) -> Vec<(u64, u32)> {
        let clients = self.clients();
        let open = handles.iter();
        open.filter_map(|handle| Some((*handle, clients.get(handle)?.pid?)))
            .collect()
    }

    /// Notes that a client may still come that nobody waits for anymore.
    fn timed_out(&self) -> PlayError {
        self.timeouts.fetch_add(1, Ordering::SeqCst);
        PlayError::TimedOut
    }

    fn is_closing(&self, handle: u64) -> bool {
        self.clients()
            .get(&handle)
            .is_some_and(|client| client.closing)
    }

    /// Notes which client there is now. True if it has to be closed.
    fn set_client(&self, handle: u64, found: Option<&Found>) -> bool {
        let mut clients = self.clients();
        clients.get_mut(&handle).is_some_and(|client| {
            client.pid = found.map(|found| found.pid);
            client.closing
        })
    }
}

impl<W: System + 'static> Inner<W> {
    /// Opens a client and stays with it until it is gone for good. The start is
    /// cancelled if nobody waits for the `answer` or says it is `accepted`.
    async fn run(
        self: Arc<Self>,
        user_id: u64,
        route: Route,
        notices: Notices,
        mut turn: Turn,
        answer: oneshot::Sender<Result<Option<Started>, PlayError>>,
        accepted: oneshot::Receiver<()>,
    ) {
        let cancelled = || answer.is_closed();
        let opened = self
            .open(user_id, &route, &notices, &mut turn, cancelled)
            .await;
        let (mut client, with_place, under_way) = match opened {
            Ok(Some(opened)) => opened,
            Ok(None) => {
                let _ = answer.send(Ok(None));
                return;
            }
            Err(error) => {
                let _ = answer.send(Err(error));
                return;
            }
        };
        let handle = self.handles.fetch_add(1, Ordering::Relaxed);
        let new = Client {
            user_id,
            pid: Some(client.pid),
            closing: false,
        };
        self.clients().insert(handle, new);
        // Not the one of before while there is no new one.
        self.logs().remove(&user_id);
        let (events, receiver) = mpsc::channel(16);
        let (ended, end) = oneshot::channel();
        let (updating, is_updating) = watch::channel(false);
        if client.quickly.is_some() {
            tokio::spawn(self.clone().files_back_after(client.began));
        }
        let mut turn = client.quickly.is_none().then_some(turn);
        let _ = answer.send(Ok(Some(Started {
            handle,
            events: receiver,
            ended: end,
            updating: is_updating,
        })));
        if accepted.await.is_err() {
            self.close(handle).await;
        }
        drop(under_way);

        let mut again = false;
        let result = loop {
            let known = self.system.clients().await;
            let joined = self
                .watch(user_id, &client, &mut turn, &events, &notices)
                .await;
            self.set_client(handle, None);
            if turn.is_some() {
                // It ended before `watch` did it.
                self.files_back().await;
            }
            let end = End {
                again,
                with_place,
                joined,
                lived: client.began.elapsed(),
                installer_runs: false,
                new_version: false,
            };
            let ended_at = SystemTime::now();
            if !self.was_update(handle, end, client.since).await {
                let Some(pid) = self.taken_over(end, &client.waiting, &updating).await else {
                    break Ok(());
                };
                client = Found {
                    pid,
                    is_direct: false,
                    own_logs: Vec::new(),
                    quickly: Some(HashSet::new()),
                    waiting: Vec::new(),
                    took_over: true,
                    ..client
                };
                again = true;
                turn = None;
                updating.send_replace(false);
                if self.set_client(handle, Some(&client)) {
                    self.system.close(client.pid).await;
                }
                continue;
            }
            updating.send_replace(true);
            // Also if it is being closed: the update may still open a client.
            let next = match known {
                Some(known) => self.wait_for_update(known, &mut turn).await,
                None => None,
            };
            let next = match next {
                // Several may have ended at once, and nobody can tell whose this is.
                Some(Next::Use(pid)) if client.quickly.is_some() => {
                    self.system.close(pid).await;
                    Some(Next::StartAgain)
                }
                next => next,
            };
            let mut under_way = None;
            client = match (next, &mut turn) {
                (Some(Next::Use(pid)), _) => Found {
                    pid,
                    by_update: true,
                    is_direct: false,
                    own_logs: Vec::new(),
                    quickly: None,
                    waiting: Vec::new(),
                    took_over: false,
                    tracker: 0,
                    began: Instant::now(),
                    since: ended_at,
                    at: Instant::now(),
                },
                (Some(Next::StartAgain), Some(turn)) => {
                    match self
                        .open_again(handle, user_id, &route, &notices, turn)
                        .await
                    {
                        Ok(Some((client, opening))) => {
                            under_way = Some(opening);
                            client
                        }
                        Ok(None) => break Ok(()),
                        Err(error) => break Err(error),
                    }
                }
                _ => break Err(self.timed_out()),
            };
            again = true;
            updating.send_replace(false);
            if self.set_client(handle, Some(&client)) {
                self.system.close(client.pid).await;
            }
            drop(under_way);
        };
        self.clients().remove(&handle);
        let _ = ended.send(result);
    }

    async fn close(&self, handle: u64) {
        let current = {
            let mut clients = self.clients();
            let Some(client) = clients.get_mut(&handle) else {
                return;
            };
            client.closing = true;
            client.pid
        };
        if let Some(pid) = current {
            self.system.close(pid).await;
        }
    }

    /// Opens a client once more, as soon as it is known where it goes. None if
    /// it is being closed.
    async fn open_again(
        &self,
        handle: u64,
        user_id: u64,
        route: &Route,
        notices: &Notices,
        turn: &mut Turn,
    ) -> Result<Option<(Found, UnderWay)>, PlayError> {
        let closing = || self.is_closing(handle);
        while !closing() {
            if route().is_some()
                && let Some((client, _, under_way)) =
                    self.open(user_id, route, notices, turn, closing).await?
            {
                return Ok(Some((client, under_way)));
            }
            sleep(LOOK_EVERY).await;
        }
        Ok(None)
    }

    /// Opens a client with a fresh ticket, and tells whether it goes to a place.
    /// Keep the last part until the client can be closed by its handle.
    /// None if it was cancelled before, or if the route isn't known yet.
    async fn open(
        &self,
        user_id: u64,
        route: &Route,
        notices: &Notices,
        turn: &mut Turn,
        cancelled: impl Fn() -> bool,
    ) -> Result<Option<(Found, bool, UnderWay)>, PlayError> {
        let Some(ticket) = self.ticket(user_id, notices, turn, &cancelled).await? else {
            return Ok(None);
        };
        // It can be set differently meanwhile.
        while let Some(last) = turn.last
            && let next = last + self.system.cooldown()
            && Instant::now() < next
            && !self.requests.is_closed()
        {
            if cancelled() {
                return Ok(None);
            }
            sleep_until(next.min(Instant::now() + LOOK_EVERY)).await;
        }
        // The logs there are now belong to other clients, also if those ended
        // before their log was found.
        let folder = self.logs_folder.clone();
        let logs = spawn_blocking(move || files_in(&folder)).await;
        turn.logs.extend(logs.unwrap_or_default());
        let (target, files, waiting, quickly, mut reading) = loop {
            if cancelled() {
                return Ok(None);
            }
            let Some(target) = route() else {
                return Ok(None);
            };
            let waiting = self.system.end_waiting().await;
            // Its log only names the account if it goes to a place. And two could be
            // taken over by the same client, which would only open the last game.
            let quickly = target.place_id.is_some()
                && waiting.is_empty()
                && turn.quick_until.is_some_and(|until| Instant::now() < until);
            let files = self.system.files_for(target.light);
            let reading = self.reading.lock().await;
            // Without the account's name in it, its log could be taken for that of
            // one that started quickly just before.
            let until = reading.as_ref().and_then(|last| {
                let has_to_wait = last.files != files || !quickly;
                (has_to_wait && Instant::now() < last.until).then_some(last.until)
            });
            match until {
                None => break (target, files, waiting, quickly, reading),
                Some(until) => {
                    drop(reading);
                    sleep_until(until.min(Instant::now() + LOOK_EVERY)).await;
                }
            }
        };
        let tracker = tracker();
        let link = launch_link(&ticket, &target, tracker, now_ms());
        let (since, began) = (SystemTime::now(), Instant::now());
        // As late as possible. Quitting waits for it, so that it can be closed too.
        let Some(under_way) = self.requests.begin() else {
            return Err(PlayError::Other);
        };
        self.system.guard_login(true).await;
        let opened = self
            .system
            .open(user_id, &target, files, &link, quickly)
            .await
            .map_err(|error| match error {
                StartError::NotInstalled => PlayError::NotInstalled,
                StartError::TimedOut => self.timed_out(),
                StartError::Because(text) => PlayError::Because(text),
            })?;
        *reading = Some(Reading {
            files,
            began,
            until: began + FILES_READ_QUICKLY_WITHIN,
        });
        if let Some(text) = opened.first {
            // Fails only if nobody listens.
            let _ = notices.send(Notice::First(user_id, text));
        }
        turn.last = Some(began);
        if quickly {
            turn.quick_until = Some(began + QUICK_FOR);
        }
        let client = Found {
            pid: opened.pid,
            by_update: false,
            is_direct: opened.is_direct,
            own_logs: opened.own_logs,
            quickly: quickly.then(|| turn.logs.clone()),
            waiting,
            took_over: false,
            tracker,
            began,
            since,
            at: Instant::now(),
        };
        Ok(Some((client, target.place_id.is_some(), under_way)))
    }

    /// Gets a ticket, however long that takes while Roblox gets too many requests.
    /// All others wait for it, because they would only get the same answer. None if
    /// it was cancelled.
    async fn ticket(
        &self,
        user_id: u64,
        notices: &Notices,
        turn: &mut Turn,
        cancelled: impl Fn() -> bool,
    ) -> Result<Option<Secret>, PlayError> {
        loop {
            while let Some(limit) = turn.limit
                && Instant::now() < limit.until
            {
                if cancelled() {
                    return Ok(None);
                }
                if self.requests.is_closed() {
                    return Err(PlayError::TooManyRequests);
                }
                sleep_until(limit.until.min(Instant::now() + LOOK_EVERY)).await;
            }
            match self.system.ticket(user_id, notices).await {
                Ok(ticket) => return Ok(Some(ticket)),
                Err(NoTicket::Failed(error)) => return Err(error),
                Err(NoTicket::TooMany(asked)) => {
                    let limit = Limit::after(turn.limit, asked);
                    turn.limit = Some(limit);
                    let wait = limit.until - Instant::now();
                    // Fails only if nobody listens.
                    let _ = notices.send(Notice::Limited(wait.as_secs_f64().round() as u64));
                }
            }
        }
    }

    /// The last client has read the files.
    async fn files_back(&self) {
        let mut reading = self.reading.lock().await;
        *reading = None;
        if self.system.files_are_changed() {
            self.system.put_files_back().await;
        }
    }

    /// Puts the files back once the client that was opened then has read them, if no
    /// other one was opened since.
    async fn files_back_after(self: Arc<Self>, began: Instant) {
        sleep_until(began + FILES_READ_QUICKLY_WITHIN).await;
        let mut reading = self.reading.lock().await;
        if reading.as_ref().is_some_and(|last| last.began == began) {
            *reading = None;
            if self.system.files_are_changed() {
                self.system.put_files_back().await;
            }
        }
    }

    /// Passes on what the client's log says until the client is gone. Gives the
    /// turn away once the next one can start. Returns whether it joined a game.
    async fn watch(
        &self,
        user_id: u64,
        client: &Found,
        turn: &mut Option<Turn>,
        events: &mpsc::Sender<LogEvent>,
        notices: &Notices,
    ) -> bool {
        let (sender, mut log) = mpsc::channel(16);
        let joined = Notify::new();
        let settle = async {
            let owner = Owner {
                user_id,
                tracker: client.tracker,
            };
            if let Some(others) = &client.quickly {
                let path = self.log_of(owner, client, others).await;
                self.logs().insert(user_id, path.clone());
                tokio::spawn(follow(path, sender));
                return;
            }
            let mut sender = Some(sender);
            if let Some(taken) = turn
                && let Some(path) = self.log_since(client, taken).await
                && let Some(sender) = sender.take()
            {
                self.logs().insert(user_id, path.clone());
                tokio::spawn(follow(path, sender));
            }
            if !client.by_update {
                // One that joined isn't outdated.
                let within = match client.waiting.is_empty() {
                    true => SETTLES_WITHIN,
                    false => TAKEN_OVER_WITHIN,
                };
                let _ = timeout_at(client.at + within, joined.notified()).await;
            }
            if self.system.files_are_changed() {
                sleep_until(client.at + FILES_READ_WITHIN).await;
            }
            self.files_back().await;
            if let Some(turn) = turn
                && client.is_direct
            {
                turn.quick_until = Some(Instant::now() + QUICK_FOR);
            }
            *turn = None;
            // One of its own may only come once the person has logged in there.
            if let Some(sender) = sender
                && !client.own_logs.is_empty()
            {
                let path = self.log_of(owner, client, &HashSet::new()).await;
                self.logs().insert(user_id, path.clone());
                tokio::spawn(follow(path, sender));
            }
        };
        let ended = self.system.ended(client.pid);
        tokio::pin!(settle, ended);
        let mut settled = false;
        let mut has_joined = false;
        // Once is enough for a client.
        let mut is_known = false;
        loop {
            tokio::select! {
                biased;
                () = &mut ended => return has_joined,
                Some(event) = log.recv() => {
                    if let LogEvent::Account(found) = event {
                        // Where others write too, its log was found by the account.
                        let is_new = !client.own_logs.is_empty() && !is_known;
                        is_known = true;
                        if is_new {
                            self.system.signed_in(user_id, found == user_id).await;
                        }
                        if is_new && found != user_id {
                            // Fails only if nobody listens.
                            let _ = notices.send(Notice::OtherAccount(user_id));
                        }
                        continue;
                    }
                    if event == LogEvent::Joined {
                        has_joined = true;
                        joined.notify_one();
                    }
                    let _ = events.send(event).await;
                }
                () = &mut settle, if !settled => settled = true,
            }
        }
    }

    /// The log of a client that started quickly or took over a start, as soon as one
    /// says it is.
    async fn log_of(&self, owner: Owner, client: &Found, others: &HashSet<PathBuf>) -> PathBuf {
        let since = client.since;
        let own = !client.own_logs.is_empty();
        let find = match client.took_over {
            true => find_older_log_of,
            false => find_log_of,
        };
        let began = Instant::now();
        loop {
            let folder = self.logs_folder.clone();
            let mut others = others.clone();
            others.extend(self.logs().values().cloned());
            let own_logs = client.own_logs.clone();
            let search = spawn_blocking(move || match own {
                true => find_own_log(&own_logs, since),
                false => find(&folder, owner, since, &others),
            });
            if let Some(log) = search.await.ok().flatten() {
                return log;
            }
            let is_soon = began.elapsed() < LOG_SOON_WITHIN;
            sleep(if is_soon {
                LOOK_EVERY
            } else {
                LOOK_LATER_EVERY
            })
            .await;
        }
    }

    /// The log of a client that was just opened, as soon as there is one.
    async fn log_since(&self, client: &Found, taken: &mut Turn) -> Option<PathBuf> {
        let since = client.since;
        let until = Instant::now() + LOG_WITHIN;
        loop {
            let (folder, others) = (self.logs_folder.clone(), taken.logs.clone());
            let own_logs = client.own_logs.clone();
            let search = spawn_blocking(move || match own_logs.is_empty() {
                true => find_log(&folder, since, &others),
                false => find_own_log(&own_logs, since),
            });
            if let Some(log) = search.await.ok().flatten() {
                taken.logs.insert(log.clone());
                return Some(log);
            }
            if Instant::now() >= until {
                return None;
            }
            sleep(LOOK_EVERY).await;
        }
    }

    async fn was_update(&self, handle: u64, mut end: End, since: SystemTime) -> bool {
        let until = Instant::now() + SIGNS_WITHIN;
        while end.could_be_update() {
            let folder = self.folder.clone();
            let search = spawn_blocking(move || processes::newer_version(&folder, since));
            end.new_version = search.await.unwrap_or(false);
            end.installer_runs = self.system.installer_runs().await == Some(true);
            if end.is_update() {
                return true;
            }
            if self.is_closing(handle) || Instant::now() >= until {
                return false;
            }
            sleep(LOOK_EVERY).await;
        }
        false
    }

    /// The client that took over the start of the ended one, once it has a window. It is
    /// waited for also if the account is being closed, because it opens the game anyway.
    async fn taken_over(
        &self,
        end: End,
        waiting: &[u32],
        updating: &watch::Sender<bool>,
    ) -> Option<u32> {
        if waiting.is_empty() || end.joined || end.lived > TAKEN_OVER_WITHIN {
            return None;
        }
        updating.send_replace(true);
        let until = Instant::now() + SHOWS_WITHIN;
        loop {
            let visible = self.system.visible(waiting.to_vec()).await;
            let taken = visible.into_iter().find(|&pid| !self.is_ours(pid));
            if taken.is_some() || Instant::now() >= until {
                return taken;
            }
            sleep(LOOK_EVERY).await;
        }
    }

    /// Waits until Roblox has updated itself. `known` are the clients there were
    /// while the ended one still ran. None if it can't tell how to go on.
    async fn wait_for_update(&self, mut known: Vec<u32>, turn: &mut Option<Turn>) -> Option<Next> {
        if turn.is_none() {
            *turn = Some(self.turn.clone().lock_owned().await);
        }
        if let Some(turn) = turn {
            turn.quick_until = None;
        }
        let updated_by = Instant::now() + UPDATE_WITHIN;
        let mut updated: Option<Instant> = None;
        let mut new: Option<(u32, Instant)> = None;
        // The end is only for a list that keeps failing or changing.
        while Instant::now() < updated_by + 3 * APPEARS_WITHIN {
            if Instant::now() < updated_by && self.system.installer_runs().await != Some(false) {
                updated = None;
            } else {
                updated = updated.or(Some(Instant::now()));
            }
            if let Some(open) = self.system.clients().await {
                // Windows may give the id of an ended client to a new one.
                known.retain(|pid| open.contains(pid));
                let newest = open
                    .into_iter()
                    .rfind(|pid| !known.contains(pid) && !self.is_ours(*pid));
                new = newest.map(|pid| match new {
                    Some((same, seen)) if same == pid => (pid, seen),
                    _ => (pid, Instant::now()),
                });
                // While there is one, starting the account again could
                // disconnect it.
                match new {
                    Some((pid, seen)) if seen.elapsed() >= STAYS_FOR => {
                        return Some(Next::Use(pid));
                    }
                    None if updated.is_some_and(|at| at.elapsed() >= APPEARS_WITHIN) => {
                        return Some(Next::StartAgain);
                    }
                    _ => {}
                }
            }
            sleep(LOOK_EVERY).await;
        }
        None
    }

    fn is_ours(&self, pid: u32) -> bool {
        self.clients()
            .values()
            .any(|client| client.pid == Some(pid))
    }
}

/// A client that ended, and what speaks for an update.
#[derive(Clone, Copy, Debug)]
struct End {
    /// An update replaced the client before.
    again: bool,
    with_place: bool,
    joined: bool,
    lived: Duration,
    installer_runs: bool,
    new_version: bool,
}

impl End {
    /// Whether Roblox ended because it updates itself. Otherwise the person
    /// closed it or it crashed.
    fn is_update(&self) -> bool {
        self.could_be_update() && (self.installer_runs || self.new_version)
    }

    fn could_be_update(&self) -> bool {
        let early = if self.with_place {
            !self.joined && self.lived <= EARLY_WITH_PLACE
        } else {
            self.lived <= EARLY
        };
        !self.again && early
    }
}

/// The paths of what is in the folder.
fn files_in(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    entries.flatten().map(|entry| entry.path()).collect()
}

/// A random number with twelve digits.
fn tracker() -> u64 {
    // Every `RandomState` has its own random keys.
    let random = RandomState::new().hash_one(0);
    100_000_000_000 + random % 900_000_000_000
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::OpenOptions;
    use std::io::Write;
    #[cfg(windows)]
    use std::os::windows::fs::OpenOptionsExt;

    use tempfile::{TempDir, tempdir};
    use wiremock::matchers::any;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use crate::link::Target;
    use crate::model::Account;
    use crate::sessions::{Phase, Sessions};

    const SECOND: Duration = Duration::from_secs(1);
    const USER: u64 = 1000001;
    const JOINED: &str =
        "2026-12-23T12:11:25.451Z,1.351578,2020,7 [FLog::Network] serverId: 10.0.0.1|51536";
    const JOINING: &str = "2026-12-23T12:11:25.367Z,1.267578,6c34,6 [FLog::Output] ! Joining game 'c3f1a7e2-91d4-4c1b-9a55-0123456789ab' place 1818 at 10.0.0.1";

    /// Roblox and Windows without either. Every client gets a log file.
    #[derive(Clone)]
    struct Fake(Arc<(Mutex<World>, TempDir)>);

    struct World {
        began: Instant,
        /// Oldest first.
        clients: Vec<u32>,
        next_pid: u32,
        installer_runs: bool,
        list_fails: bool,
        ticket_error: Option<PlayError>,
        times_out: bool,
        /// The program that is started is the client itself.
        is_direct: bool,
        /// How often Roblox still gets too many requests, and what it asks for.
        limits: usize,
        asked: Option<Duration>,
        /// When somebody asked for a ticket, in seconds.
        asked_at: Vec<u64>,
        tickets: usize,
        ticket_takes: Duration,
        /// Roblox renews the logins, and they can't be saved.
        loses_logins: bool,
        /// When a client was opened, in seconds.
        opened: Vec<u64>,
        /// The game id each of them was sent to.
        sent_to: Vec<Option<String>>,
        /// The number in the link of each.
        trackers: Vec<String>,
        opening: bool,
        closed: Vec<u32>,
        /// What each client was told.
        acts: Vec<(u32, Action)>,
        shows_leftovers: usize,
        /// Which clients were opened as light ones.
        light: Vec<u32>,
        /// When the files were put back, in seconds.
        files_back: Vec<u64>,
        files_changed: bool,
        /// What the last client was opened with.
        last_files: Start,
        /// The setting of the same name.
        potato_graphics: bool,
        /// The same.
        muted: bool,
        /// The same.
        cooldown: Duration,
        kept_drawing: Vec<u32>,
        looks_after: bool,
        login_guarded: bool,
        /// A client could still save what it started with.
        files_noted: bool,
        /// Those that Roblox left in the tray.
        in_tray: Vec<u32>,
        /// Those of them that took over a start and have a window now.
        took_over: Vec<u32>,
        /// The folders of a client that shares them with nobody.
        own_logs: Vec<PathBuf>,
        /// Whose log named which account: whether it was the right one.
        signed_in: Vec<(u64, bool)>,
    }

    impl World {
        fn waiting(&self) -> Vec<u32> {
            let mut waiting = self.in_tray.clone();
            waiting.retain(|pid| self.clients.contains(pid) && !self.took_over.contains(pid));
            waiting
        }
    }

    impl Fake {
        fn world(&self) -> MutexGuard<'_, World> {
            self.0.0.lock().unwrap()
        }

        fn log(&self, pid: u32) -> PathBuf {
            let name = format!("logs/0.751_{pid}_Player_X_last.log");
            self.0.1.path().join(name)
        }

        /// A new client, the way Roblox or its installer starts it.
        fn appear(&self) -> u32 {
            let mut world = self.world();
            let pid = world.next_pid;
            world.next_pid += 1;
            world.clients.push(pid);
            fs::write(self.log(pid), "").unwrap();
            pid
        }

        /// A client without a window that takes over the next start.
        fn wait_in_tray(&self) -> u32 {
            let pid = self.appear();
            self.world().in_tray.push(pid);
            pid
        }

        /// What Roblox does with a new client while one waits. Measured by others:
        /// the new one ends after 4 to 5 seconds.
        async fn hand_over(self, from: u32, to: u32) {
            sleep(2 * SECOND).await;
            self.world().took_over.push(to);
            sleep(2 * SECOND).await;
            self.end(from);
        }

        fn end(&self, pid: u32) {
            self.world().clients.retain(|&other| other != pid);
        }

        fn write(&self, pid: u32, line: &str) {
            let mut log = OpenOptions::new().append(true).open(self.log(pid)).unwrap();
            writeln!(log, "{line}").unwrap();
        }
    }

    impl System for Fake {
        async fn ticket(&self, user_id: u64, notices: &Notices) -> Result<Secret, NoTicket> {
            let takes = self.world().ticket_takes;
            sleep(takes).await;
            let mut world = self.world();
            let after = world.began.elapsed().as_secs();
            world.asked_at.push(after);
            if world.limits > 0 {
                world.limits -= 1;
                return Err(NoTicket::TooMany(world.asked));
            }
            if world.loses_logins {
                let _ = notices.send(Notice::LoginNotSaved(user_id));
            }
            if let Some(error) = world.ticket_error {
                return Err(error.into());
            }
            world.tickets += 1;
            Ok(Secret::new(format!("ticket-{}", world.tickets)))
        }

        fn files_for(&self, light: bool) -> Start {
            let world = self.world();
            Start {
                vulkan: light,
                potato: world.potato_graphics,
                fps: None,
                muted: world.muted,
                save_ram: false,
            }
        }

        async fn open(
            &self,
            _: u64,
            target: &Target,
            files: Start,
            link: &Secret,
            quickly: bool,
        ) -> Result<processes::Client, StartError> {
            let light = target.light;
            {
                let mut world = self.world();
                assert!(world.login_guarded);
                assert!(
                    !world.files_changed || quickly && world.last_files == files,
                    "the last one's files are still there"
                );
                world.files_changed = files.changes_files();
                world.last_files = files;
                assert!(!world.opening, "two are opened at once");
                world.opening = true;
                // Each start needs a ticket of its own.
                assert_eq!(world.tickets, world.opened.len() + 1);
                let ticket = format!("+gameinfo:ticket-{}+", world.tickets);
                assert!(link.expose().contains(&ticket));
                let after = world.began.elapsed().as_secs();
                world.opened.push(after);
                let game_id = link.expose().split_once("gameId%3D");
                world
                    .sent_to
                    .push(game_id.map(|(_, id)| id[..36].to_string()));
                let (_, tracker) = link.expose().split_once("+browsertrackerid:").unwrap();
                world.trackers.push(tracker[..12].to_string());
            }
            if self.world().times_out {
                sleep(120 * SECOND).await;
                self.world().opening = false;
                return Err(StartError::TimedOut);
            }
            let pid = self.appear();
            let waiting = self.world().waiting();
            if let Some(&to) = waiting.first() {
                tokio::spawn(self.clone().hand_over(pid, to));
            }
            if !quickly {
                sleep(2 * SECOND).await;
            }
            let mut world = self.world();
            world.opening = false;
            if light {
                world.light.push(pid);
            }
            Ok(processes::Client {
                pid,
                is_direct: world.is_direct,
                own_logs: world.own_logs.clone(),
                first: None,
            })
        }

        async fn ended(&self, pid: u32) {
            while self.world().clients.contains(&pid) {
                sleep(Duration::from_millis(100)).await;
            }
        }

        async fn close(&self, pid: u32) {
            sleep(SECOND).await;
            self.world().closed.push(pid);
            self.end(pid);
        }

        async fn clients(&self) -> Option<Vec<u32>> {
            let world = self.world();
            let mut clients = world.clients.clone();
            clients.retain(|pid| !world.in_tray.contains(pid));
            (!world.list_fails).then_some(clients)
        }

        async fn end_waiting(&self) -> Vec<u32> {
            let mut world = self.world();
            let waiting = world.waiting();
            if waiting.len() < world.clients.len() {
                return waiting;
            }
            world.clients.clear();
            Vec::new()
        }

        async fn installer_runs(&self) -> Option<bool> {
            Some(self.world().installer_runs)
        }

        async fn act(&self, pid: u32, action: Action) {
            self.world().acts.push((pid, action));
        }

        async fn visit(&self, _: u32, _: Vec<Press>) -> bool {
            true
        }

        /// All but those in the tray.
        async fn visible(&self, mut pids: Vec<u32>) -> Vec<u32> {
            let world = self.world();
            let is_open = |pid: &u32| world.clients.contains(pid);
            assert!(
                pids.iter()
                    .all(|pid| is_open(pid) || world.in_tray.contains(pid))
            );
            let waiting = world.waiting();
            pids.retain(|pid| is_open(pid) && !waiting.contains(pid));
            pids
        }

        fn cooldown(&self) -> Duration {
            self.world().cooldown
        }

        fn files_are_changed(&self) -> bool {
            self.world().files_changed
        }

        async fn put_files_back(&self) {
            let mut world = self.world();
            if std::mem::take(&mut world.files_changed) {
                let after = world.began.elapsed().as_secs();
                world.files_back.push(after);
            }
        }

        async fn look_after_files(&self, any_runs: bool) -> bool {
            self.world().looks_after = any_runs;
            self.world().files_noted
        }

        async fn guard_login(&self, on: bool) {
            self.world().login_guarded = on;
        }

        async fn keep_drawing(&self, pids: Vec<u32>) {
            self.world().kept_drawing = pids;
        }

        fn show_leftovers(&self) {
            self.world().shows_leftovers += 1;
        }

        async fn signed_in(&self, user_id: u64, is_right: bool) {
            self.world().signed_in.push((user_id, is_right));
        }
    }

    /// A starter, with a client of the person's own open already.
    fn starter() -> (RobloxStarter<Fake>, Fake) {
        let dir = tempdir().unwrap();
        fs::create_dir(dir.path().join("logs")).unwrap();
        let folder = dir.path().to_path_buf();
        let world = World {
            began: Instant::now(),
            clients: vec![1],
            next_pid: 2,
            installer_runs: false,
            list_fails: false,
            ticket_error: None,
            times_out: false,
            is_direct: false,
            limits: 0,
            asked: None,
            asked_at: Vec::new(),
            tickets: 0,
            ticket_takes: Duration::ZERO,
            loses_logins: false,
            opened: Vec::new(),
            sent_to: Vec::new(),
            trackers: Vec::new(),
            opening: false,
            closed: Vec::new(),
            acts: Vec::new(),
            shows_leftovers: 0,
            light: Vec::new(),
            files_back: Vec::new(),
            files_changed: false,
            last_files: Start::default(),
            potato_graphics: false,
            muted: false,
            cooldown: SECOND,
            kept_drawing: Vec::new(),
            looks_after: false,
            login_guarded: false,
            files_noted: false,
            in_tray: Vec::new(),
            took_over: Vec::new(),
            own_logs: Vec::new(),
            signed_in: Vec::new(),
        };
        let fake = Fake(Arc::new((Mutex::new(world), dir)));
        (
            RobloxStarter::with(
                fake.clone(),
                folder.clone(),
                folder.join("logs"),
                Requests::default(),
            ),
            fake,
        )
    }

    /// For notices that don't matter.
    fn nobody() -> Notices {
        mpsc::unbounded_channel().0
    }

    fn place() -> Route {
        Arc::new(|| {
            Some(Target {
                place_id: Some(1818),
                ..Target::default()
            })
        })
    }

    fn no_place() -> Route {
        Arc::new(|| Some(Target::default()))
    }

    async fn start(starter: &RobloxStarter<Fake>, user_id: u64) -> Result<Started, PlayError> {
        let started = starter.start(user_id, place(), &nobody()).await?;
        Ok(started.expect("the route is known"))
    }

    fn is_over(started: &mut Started) -> bool {
        started.ended.try_recv().is_ok()
    }

    #[tokio::test(start_paused = true)]
    async fn each_client_gets_its_own_log() {
        let (starter, fake) = starter();
        let nobody = nobody();
        let (a, b) = tokio::try_join!(
            starter.start(1, no_place(), &nobody),
            starter.start(2, no_place(), &nobody)
        )
        .unwrap();
        let (mut a, mut b) = (a.unwrap(), b.unwrap());
        assert_ne!(a.handle, b.handle);

        fake.write(2, JOINING);
        fake.write(3, JOINED);

        assert!(matches!(
            a.events.recv().await,
            Some(LogEvent::Joining { .. })
        ));
        assert_eq!(b.events.recv().await, Some(LogEvent::Joined));
        assert_eq!(starter.log(2), Some(fake.log(3)));
        assert_eq!(starter.log(3), None);
        // Its end is told, and it stays closed.
        fake.end(2);
        a.ended.await.unwrap().unwrap();
        // The person can still read why.
        assert_eq!(starter.log(1), Some(fake.log(2)));
        assert!(!is_over(&mut b));
        assert_eq!(fake.world().opened.len(), 2);
    }

    /// What the log says once the account is on its way to a game.
    fn names(user_id: u64) -> String {
        format!(
            "2026-12-24T10:46:19.515Z,1.515804,8ec0,6 [FLog::GameJoinLoadTime] Report \
             game_join_loadtime: placeid:1818, join_time:0.2, universeid:13, referral_page:, \
             sid:c3f1a7e2, clienttime:1798109179.5, userid:{user_id}, "
        )
    }

    /// Starts them in this order, each as soon as the one before is open.
    async fn start_all(starter: &RobloxStarter<Fake>, users: &[(u64, Route)]) -> Vec<Started> {
        let mut all = Vec::new();
        for (user_id, route) in users {
            let started = starter.start(*user_id, route.clone(), &nobody()).await;
            all.push(started.unwrap().unwrap());
        }
        all
    }

    /// Like that it is with the real Roblox.
    fn direct_starter() -> (RobloxStarter<Fake>, Fake) {
        let (starter, fake) = starter();
        fake.world().is_direct = true;
        (starter, fake)
    }

    #[tokio::test(start_paused = true)]
    async fn after_the_first_one_they_start_every_second() {
        let (starter, fake) = direct_starter();
        let users = [1, 2, 3, 4].map(|user_id| (user_id, place()));
        let mut started = start_all(&starter, &users).await;
        assert_eq!(fake.world().opened, [0, 7, 8, 9]);

        // Whoever loads faster, each gets the log that names it.
        for (pid, user_id) in [(5, 4), (4, 3), (3, 2)] {
            assert_eq!(starter.log(user_id), None);
            fake.write(pid, &names(user_id));
            sleep(3 * SECOND).await;
            assert_eq!(starter.log(user_id), Some(fake.log(pid)));
        }
        assert_eq!(starter.log(1), Some(fake.log(2)));
        fake.write(4, JOINED);
        assert_eq!(started[2].events.recv().await, Some(LogEvent::Joined));
        assert!(started[1].events.try_recv().is_err());

        // Roblox could be outdated by now.
        sleep(60 * SECOND).await;
        fake.world().opened.clear();
        fake.world().tickets = 0;
        fake.world().began = Instant::now();
        start_all(&starter, &[(5, place()), (6, place())]).await;
        assert_eq!(fake.world().opened, [0, 7]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_log_of_its_own_tells_which_account_is_logged_in() {
        let (starter, fake) = direct_starter();
        let folder = fake.0.1.path().join("own");
        fs::create_dir(&folder).unwrap();
        fake.world().own_logs = vec![folder.clone()];
        let (sender, mut notices) = mpsc::unbounded_channel();

        for (user_id, named, is_right) in [(1, 1, true), (2, 3, false)] {
            let started = starter.start(user_id, place(), &sender).await;
            let mut started = started.unwrap().unwrap();
            let log = folder.join(format!("{user_id}.log"));
            fs::write(&log, format!("{}\n{JOINED}\n", names(named))).unwrap();
            assert_eq!(started.events.recv().await, Some(LogEvent::Joined));
            assert_eq!(starter.log(user_id), Some(log.clone()));
            assert_eq!(fake.world().signed_in.pop(), Some((user_id, is_right)));
            let notice = (!is_right).then_some(Notice::OtherAccount(user_id));
            assert_eq!(notices.try_recv().ok(), notice);
            fs::remove_file(log).unwrap();
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_log_of_its_own_may_come_late() {
        let (starter, fake) = direct_starter();
        let folder = fake.0.1.path().join("own");
        fs::create_dir(&folder).unwrap();
        fake.world().own_logs = vec![folder.clone()];
        let mut started = start(&starter, 1).await.unwrap();
        // The person has to log in there first.
        sleep(10 * 60 * SECOND).await;
        assert_eq!(starter.log(1), None);
        let log = folder.join("1.log");
        fs::write(&log, format!("{}\n{JOINED}\n", names(1))).unwrap();
        assert_eq!(started.events.recv().await, Some(LogEvent::Joined));
        assert_eq!(starter.log(1), Some(log));
        assert_eq!(fake.world().signed_in.pop(), Some((1, true)));
    }

    /// What the log says right after its Roblox was opened, long before it names the
    /// account.
    fn tracked(tracker: &str) -> String {
        format!(
            "2026-12-28T17:27:40.210Z,1.210958,6074,6,Warning [FLog::Warning] Set-Cookie \
             RBXEventTrackerV2 detected from https://apis.roblox.com/browser-tracker-api/\
             device/initialize?suggestedBrowserTrackerId={tracker}"
        )
    }

    #[tokio::test(start_paused = true)]
    async fn a_quick_one_has_its_log_before_it_joins() {
        let (starter, fake) = direct_starter();
        let users = [1, 2, 3].map(|user_id| (user_id, place()));
        let _started = start_all(&starter, &users).await;
        let trackers = fake.world().trackers.clone();
        // The later one loads faster.
        fake.write(4, &tracked(&trackers[2]));
        fake.write(3, &tracked(&trackers[1]));
        sleep(SECOND).await;
        assert_eq!(starter.log(2), Some(fake.log(3)));
        assert_eq!(starter.log(3), Some(fake.log(4)));
    }

    #[tokio::test(start_paused = true)]
    async fn a_quick_one_can_name_its_account_as_late_as_it_wants() {
        let (starter, fake) = direct_starter();
        let users = [1, 2].map(|user_id| (user_id, place()));
        let _started = start_all(&starter, &users).await;
        sleep(600 * SECOND).await;
        fake.write(3, &names(2));
        sleep(10 * SECOND).await;
        assert_eq!(starter.log(2), Some(fake.log(3)));
    }

    #[tokio::test(start_paused = true)]
    async fn one_that_only_waits_in_the_tray_is_ended_before_a_start() {
        let (starter, fake) = direct_starter();
        fake.end(1);
        let waiting = fake.wait_in_tray();

        let mut started = start(&starter, USER).await.unwrap();
        sleep(20 * SECOND).await;

        assert!(!fake.world().clients.contains(&waiting));
        assert!(!is_over(&mut started));
        assert_eq!(starter.pid(USER), Some(waiting + 1));
    }

    #[tokio::test(start_paused = true)]
    async fn a_start_goes_on_in_the_client_that_took_it_over() {
        let (starter, fake) = direct_starter();
        // The person's own game is open too, so nothing may be ended.
        let waiting = fake.wait_in_tray();
        fake.write(waiting, "it waits");

        let mut started = start(&starter, USER).await.unwrap();
        sleep(10 * SECOND).await;

        assert!(!is_over(&mut started));
        assert_eq!(starter.pid(USER), Some(waiting));
        assert!(!*started.updating.borrow());
        fake.write(waiting, &names(USER));
        fake.write(waiting, JOINING);
        let joining = tokio::time::timeout(10 * SECOND, started.events.recv()).await;
        assert!(matches!(joining, Ok(Some(LogEvent::Joining { .. }))));
        assert_eq!(starter.log(USER), Some(fake.log(waiting)));

        starter.close(started.handle).await;
        started.ended.await.unwrap().unwrap();
        assert_eq!(fake.world().clients, [1]);
    }

    #[tokio::test(start_paused = true)]
    async fn the_next_one_waits_until_a_start_is_taken_over() {
        let (starter, fake) = direct_starter();
        // From here on they start quickly.
        let mut all = start_all(&starter, &[(1, place())]).await;
        sleep(8 * SECOND).await;
        let waiting = fake.wait_in_tray();

        all.extend(start_all(&starter, &[(2, place()), (3, place())]).await);
        sleep(20 * SECOND).await;

        assert!(!all.iter_mut().any(is_over));
        assert_eq!(starter.pid(2), Some(waiting));
        assert_eq!(starter.pid(3), Some(waiting + 2));
    }

    #[tokio::test(start_paused = true)]
    async fn one_that_is_closed_while_it_is_taken_over_is_closed() {
        let (starter, fake) = direct_starter();
        let waiting = fake.wait_in_tray();
        let started = start(&starter, USER).await.unwrap();
        // Its own one is gone, and nobody knows yet where it goes on.
        fake.world().took_over.clear();
        fake.end(waiting + 1);
        sleep(5 * SECOND).await;
        starter.close(started.handle).await;
        fake.world().took_over.push(waiting);

        started.ended.await.unwrap().unwrap();
        assert_eq!(fake.world().clients, [1]);
    }

    #[tokio::test(start_paused = true)]
    async fn one_that_nobody_took_over_has_ended() {
        let (starter, fake) = direct_starter();
        let waiting = fake.wait_in_tray();
        let started = start(&starter, USER).await.unwrap();
        fake.end(waiting);

        started.ended.await.unwrap().unwrap();
        assert_eq!(starter.pid(USER), None);
    }

    #[tokio::test(start_paused = true)]
    async fn the_cooldown_is_between_any_two() {
        let (starter, fake) = direct_starter();
        fake.world().cooldown = 10 * SECOND;
        let users = [1, 2, 3].map(|user_id| (user_id, hidden_place()));
        let _started = start_all(&starter, &users).await;
        assert_eq!(fake.world().opened, [0, 10, 20]);

        // Set differently while one waits.
        let nobody = nobody();
        let shorter = async {
            sleep(3 * SECOND).await;
            fake.world().cooldown = 5 * SECOND;
        };
        let (started, ()) = tokio::join!(starter.start(4, hidden_place(), &nobody), shorter);
        assert!(started.unwrap().is_some());
        assert_eq!(fake.world().opened, [0, 10, 20, 25]);
        sleep(11 * SECOND).await;
        assert!(!fake.world().files_changed);
    }

    #[tokio::test(start_paused = true)]
    async fn quitting_doesnt_wait_for_the_cooldown() {
        let (starter, fake) = direct_starter();
        fake.world().cooldown = 10 * SECOND;
        let _started = start_all(&starter, &[(1, place())]).await;
        sleep(8 * SECOND).await;
        fake.world().cooldown = 600 * SECOND;
        let nobody = nobody();
        let quit = async {
            sleep(2 * SECOND).await;
            starter.inner.requests.close();
        };
        let (second, ()) = tokio::join!(starter.start(2, place(), &nobody), quit);
        assert_eq!(second.err(), Some(PlayError::Other));
        assert!(fake.world().began.elapsed() < 20 * SECOND);
        assert_eq!(fake.world().opened, [0]);
    }

    #[tokio::test(start_paused = true)]
    async fn they_start_one_after_another_if_roblox_starts_through_another_program() {
        let (starter, fake) = starter();
        start_all(&starter, &[1, 2, 3].map(|user_id| (user_id, place()))).await;
        assert_eq!(fake.world().opened, [0, 7, 14]);
    }

    #[tokio::test(start_paused = true)]
    async fn the_files_stay_changed_until_the_last_light_one_has_read_them() {
        let (starter, fake) = direct_starter();
        let users = [1, 2, 3].map(|user_id| (user_id, hidden_place()));
        let _light = start_all(&starter, &users).await;
        assert_eq!(fake.world().opened, [0, 7, 8]);
        // One that is shown must not find them.
        let _shown = start_all(&starter, &[(4, place())]).await;
        assert_eq!(fake.world().opened, [0, 7, 8, 18]);
        assert_eq!(fake.world().files_back, [7, 18]);

        // And it doesn't find those of the next one either.
        let _light = start_all(&starter, &[(5, hidden_place())]).await;
        assert_eq!(fake.world().opened[4], 28);
        sleep(9 * SECOND).await;
        assert!(fake.world().files_changed);
        sleep(2 * SECOND).await;
        assert_eq!(fake.world().files_back, [7, 18, 38]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_changed_setting_waits_until_the_last_one_has_read_the_files() {
        let (starter, fake) = direct_starter();
        let _first = start_all(&starter, &[(1, place()), (2, place())]).await;
        assert_eq!(fake.world().opened, [0, 7]);
        fake.world().muted = true;
        let _muted = start_all(&starter, &[(3, place()), (4, place())]).await;
        assert_eq!(fake.world().opened, [0, 7, 17, 18]);
    }

    #[tokio::test(start_paused = true)]
    async fn one_without_a_place_doesnt_get_the_log_of_one_that_started_quickly() {
        let (starter, fake) = direct_starter();
        let users = [(1, place()), (2, place()), (3, no_place())];
        let _started = start_all(&starter, &users).await;
        assert_eq!(fake.world().opened, [0, 7, 17]);
        sleep(SECOND).await;
        assert_eq!(starter.log(2), None);
        assert_eq!(starter.log(3), Some(fake.log(4)));
    }

    #[tokio::test(start_paused = true)]
    async fn several_that_end_because_of_an_update_all_come_back() {
        for opens_one_itself in [false, true] {
            let (starter, fake) = direct_starter();
            let users = [1, 2, 3].map(|user_id| (user_id, place()));
            let mut started = start_all(&starter, &users).await;
            sleep(3 * SECOND).await;
            fake.world().installer_runs = true;
            fake.end(3);
            fake.end(4);
            sleep(20 * SECOND).await;
            assert_eq!(fake.world().opened, [0, 7, 8]);
            fake.world().installer_runs = false;
            if opens_one_itself {
                fake.appear();
            }
            sleep(60 * SECOND).await;

            assert_eq!(fake.world().opened.len(), 5);
            assert!(!started.iter_mut().any(is_over));
            // Nobody can tell whose that one was.
            let (closed, clients) = if opens_one_itself {
                (vec![5], vec![1, 2, 6, 7])
            } else {
                (vec![], vec![1, 2, 5, 6])
            };
            assert_eq!(fake.world().closed, closed);
            assert_eq!(fake.world().clients, clients);
            // Each has one of its own.
            for one in &started {
                starter.close(one.handle).await;
            }
            assert_eq!(fake.world().clients, [1]);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn all_wait_longer_and_longer_while_roblox_gets_too_many_requests() {
        let (starter, fake) = direct_starter();
        let (sender, mut notices) = mpsc::unbounded_channel();
        starter.start(1, place(), &sender).await.unwrap();
        fake.world().limits = 3;
        let (second, third) = tokio::join!(
            starter.start(2, place(), &sender),
            starter.start(3, place(), &sender)
        );
        assert!(second.unwrap().is_some() && third.unwrap().is_some());

        let world = fake.world();
        assert_eq!(world.asked_at, [0, 7, 22, 52, 112, 119]);
        // By then Roblox could be outdated.
        assert_eq!(world.opened, [0, 112, 119]);
        for wait in [15, 30, 60] {
            assert_eq!(notices.try_recv(), Ok(Notice::Limited(wait)));
        }
        assert!(notices.try_recv().is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn it_waits_as_long_as_roblox_asks_for_but_not_forever() {
        for (asked, waits) in [(5, 15), (100, 100), (100_000, 900)] {
            let (starter, fake) = starter();
            fake.world().limits = 1;
            fake.world().asked = Some(asked * SECOND);
            start(&starter, 1).await.unwrap();
            assert_eq!(fake.world().asked_at, [0, waits]);
        }
        // Later on it begins with the shortest wait again.
        let mut limit = Limit::after(None, None);
        for wait in [30, 60, 120, 240, 300, 300] {
            sleep_until(limit.until + 59 * SECOND).await;
            limit = Limit::after(Some(limit), None);
            assert_eq!(limit.until - Instant::now(), wait * SECOND);
        }
        sleep_until(limit.until + 61 * SECOND).await;
        assert_eq!(Limit::after(Some(limit), None).wait, FIRST_WAIT);
    }

    #[tokio::test(start_paused = true)]
    async fn closing_and_quitting_end_the_wait_for_roblox() {
        let (starter, fake) = starter();
        fake.world().limits = 1;
        let first = tokio::time::timeout(3 * SECOND, start(&starter, 1));
        assert!(first.await.is_err());
        assert_eq!(fake.world().asked_at, [0]);

        // The next one waits for the rest of it.
        let requests = starter.inner.requests.clone();
        let quit = async {
            sleep(5 * SECOND).await;
            requests.close();
            Instant::now()
        };
        let (second, quit_at) = tokio::join!(start(&starter, 2), quit);
        assert_eq!(second.unwrap_err(), PlayError::TooManyRequests);
        assert!(quit_at.elapsed() <= SECOND);
        assert_eq!(fake.world().asked_at, [0]);
        assert!(fake.world().opened.is_empty());
    }

    /// The way of an account that starts hidden.
    fn hidden_place() -> Route {
        let place = place();
        Arc::new(move || place().map(|to| Target { light: true, ..to }))
    }

    #[tokio::test(start_paused = true)]
    async fn the_files_are_back_before_the_next_one_starts() {
        let (starter, fake) = starter();
        let first = starter.start(USER, hidden_place(), &nobody()).await;
        let second = starter.start(USER + 1, place(), &nobody()).await;

        let world = fake.world();
        assert!(first.is_ok() && second.is_ok());
        assert_eq!(world.light, [2]);
        // It took 2 seconds to open, and has read them 5 seconds later.
        assert_eq!(world.files_back, [7]);
        assert!(world.opened[1] >= 7, "{:?}", world.opened);
    }

    #[tokio::test(start_paused = true)]
    async fn the_files_are_back_at_once_if_the_client_ends() {
        let (starter, fake) = starter();
        let started = starter.start(USER, hidden_place(), &nobody()).await;
        sleep(SECOND).await;
        fake.end(2);
        let _ = started.unwrap().unwrap().ended.await;
        assert_eq!(fake.world().files_back, [3]);
    }

    #[tokio::test(start_paused = true)]
    async fn all_are_kept_drawing_also_right_before_they_are_shown() {
        let (starter, fake) = starter();
        assert!(!starter.keep_drawing().await);
        assert!(!fake.world().login_guarded);

        let shown = start(&starter, USER).await.unwrap();
        // From before its program was started, see `open`.
        assert!(fake.world().login_guarded);
        let hidden = starter.start(USER + 1, hidden_place(), &nobody()).await;
        let handle = hidden.unwrap().unwrap().handle;
        assert!(starter.keep_drawing().await);
        let kept = || {
            let mut kept = std::mem::take(&mut fake.world().kept_drawing);
            kept.sort_unstable();
            kept
        };
        assert_eq!(kept(), [2, 3]);
        assert!(fake.world().looks_after);

        for action in [Action::Show, Action::PutBack] {
            starter.act(handle, action).await;
            assert_eq!(kept(), [2, 3]);
        }

        fake.end(3);
        sleep(SECOND).await;
        assert!(starter.keep_drawing().await);
        assert!(fake.world().login_guarded);
        starter.close(shown.handle).await;
        sleep(SECOND).await;
        assert!(!starter.keep_drawing().await);
        assert!(!fake.world().looks_after && !fake.world().login_guarded);
        // One from before may still run.
        fake.world().files_noted = true;
        assert!(starter.keep_drawing().await);
    }

    #[tokio::test(start_paused = true)]
    async fn a_client_without_a_log_never_gets_another_ones() {
        let (starter, fake) = starter();
        let _first = start(&starter, 1).await.unwrap();
        fake.write(2, JOINED);

        let opening = async {
            sleep(SECOND).await;
            fs::remove_file(fake.log(3)).unwrap();
        };
        let (second, ()) = tokio::join!(start(&starter, 2), opening);
        sleep(60 * SECOND).await;

        assert!(second.unwrap().events.try_recv().is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn a_start_cancelled_before_opening_opens_nothing() {
        let (starter, fake) = starter();
        fake.world().ticket_takes = 5 * SECOND;

        let first = tokio::time::timeout(SECOND, start(&starter, 1));
        assert!(first.await.is_err());
        sleep(60 * SECOND).await;

        assert_eq!(fake.world().tickets, 1);
        assert!(fake.world().opened.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn nothing_opens_if_the_app_quits_at_the_last_moment() {
        let (starter, fake) = starter();
        let requests = starter.inner.requests.clone();
        // The last thing before Roblox is opened.
        let route: Route = Arc::new(move || {
            requests.close();
            place()()
        });

        let refused = starter.start(1, route, &nobody()).await;

        assert_eq!(refused.unwrap_err(), PlayError::Other);
        assert_eq!(fake.world().tickets, 1);
        assert!(fake.world().opened.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn quitting_waits_until_one_that_was_opening_is_closed() {
        let (starter, fake) = starter();
        let requests = starter.inner.requests.clone();

        // It opens while the app quits, so nobody waits for it anymore.
        let first = tokio::time::timeout(SECOND, start(&starter, 1));
        assert!(first.await.is_err());
        requests.close();
        requests.finished().await;

        assert_eq!(fake.world().closed, [2]);
        // The one that was opened elsewhere stays.
        assert_eq!(fake.world().clients, [1]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_start_cancelled_while_opening_closes_the_client() {
        let (starter, fake) = starter();

        let first = tokio::time::timeout(SECOND, start(&starter, 1));
        assert!(first.await.is_err());
        // The same account again has to wait until that client is gone.
        let _again = start(&starter, 1).await.unwrap();

        assert_eq!(fake.world().closed, [2]);
        assert_eq!(fake.world().opened, [0, 3]);
        assert_eq!(fake.world().clients, [1, 3]);
    }

    /// Starts an outdated Roblox that ends after 3 seconds.
    async fn start_outdated(starter: &RobloxStarter<Fake>, fake: &Fake) -> Started {
        let started = start(starter, 1).await.unwrap();
        sleep(3 * SECOND).await;
        fake.world().installer_runs = true;
        fake.end(2);
        started
    }

    #[tokio::test(start_paused = true)]
    async fn after_an_update_it_starts_once_more_but_only_once() {
        let (starter, fake) = starter();
        let mut started = start_outdated(&starter, &fake).await;
        sleep(30 * SECOND).await;
        assert_eq!(fake.world().opened, [0]);
        fake.world().installer_runs = false;
        sleep(10 * SECOND).await;

        assert_eq!(fake.world().opened.len(), 2);
        assert_eq!(fake.world().opened[1], 40);
        assert!(!is_over(&mut started));
        fake.write(3, JOINING);
        assert!(matches!(
            started.events.recv().await,
            Some(LogEvent::Joining { .. })
        ));

        // It ends the same way again.
        fake.world().installer_runs = true;
        fake.end(3);
        sleep(SECOND).await;
        assert!(is_over(&mut started));
        fake.world().installer_runs = false;
        sleep(60 * SECOND).await;
        assert_eq!(fake.world().opened.len(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_start_after_an_update_is_told() {
        for error in [PlayError::LoginExpired, PlayError::TimedOut] {
            let (starter, fake) = starter();
            let started = start_outdated(&starter, &fake).await;
            sleep(SECOND).await;
            {
                let mut world = fake.world();
                world.installer_runs = false;
                match error {
                    PlayError::TimedOut => world.times_out = true,
                    _ => world.ticket_error = Some(error),
                }
            }

            assert_eq!(started.ended.await.unwrap(), Err(error));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_login_lost_after_an_update_is_told() {
        let (starter, fake) = starter();
        let (sender, mut notices) = mpsc::unbounded_channel();
        let started = starter.start(1, place(), &sender).await;
        let _started = started.unwrap().unwrap();
        assert!(notices.try_recv().is_err());
        sleep(SECOND).await;
        {
            let mut world = fake.world();
            world.installer_runs = true;
            world.loses_logins = true;
        }
        fake.end(2);
        sleep(SECOND).await;
        fake.world().installer_runs = false;
        sleep(10 * SECOND).await;

        assert_eq!(fake.world().opened.len(), 2);
        assert_eq!(notices.try_recv(), Ok(Notice::LoginNotSaved(1)));
        assert!(notices.try_recv().is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn if_windows_cannot_tell_who_came_back_it_fails_in_the_end() {
        let (starter, fake) = starter();
        let started = start_outdated(&starter, &fake).await;
        sleep(SECOND).await;
        fake.world().list_fails = true;

        // Its client may be there without being seen, so the next one can't
        // start now either.
        let (ended, waiting) = tokio::join!(started.ended, start(&starter, 2));

        assert_eq!(ended.unwrap(), Err(PlayError::TimedOut));
        assert_eq!(waiting.unwrap_err(), PlayError::TimedOut);
        assert_eq!(fake.world().opened, [0]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_timeout_also_fails_the_starts_that_wait() {
        let (starter, fake) = starter();
        fake.world().times_out = true;
        let first = tokio::time::timeout(SECOND, start(&starter, 1));
        assert!(first.await.is_err());

        // The cancelled client may still open while this one would start.
        let waiting = start(&starter, 2).await;
        assert_eq!(waiting.unwrap_err(), PlayError::TimedOut);
        assert_eq!(fake.world().opened, [0]);

        fake.world().times_out = false;
        assert!(start(&starter, 2).await.is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn a_client_the_update_opens_is_used() {
        for installer_runs in [true, false] {
            let (starter, fake) = starter();
            let mut started = start_outdated(&starter, &fake).await;
            sleep(10 * SECOND).await;
            fake.world().installer_runs = installer_runs;
            sleep(3 * SECOND).await;
            let appeared = fake.appear();
            sleep(10 * SECOND).await;

            assert_eq!(fake.world().opened, [0]);
            assert!(!is_over(&mut started));
            fake.write(appeared, JOINED);
            assert_eq!(started.events.recv().await, Some(LogEvent::Joined));

            // It is closed by the process id of the first client.
            starter.close(started.handle).await;
            assert_eq!(fake.world().closed, [appeared]);
            started.ended.await.unwrap().unwrap();
            assert_eq!(fake.world().clients, [1]);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_account_has_the_process_id_of_its_client() {
        let (starter, fake) = starter();
        let known = starter.clone();
        assert_eq!(known.pid(1), None);
        let _first = start(&starter, 1).await.unwrap();
        let second = start(&starter, 2).await.unwrap();
        assert_eq!((known.pid(1), known.pid(2)), (Some(2), Some(3)));

        // An update replaces the client of the second one.
        fake.world().installer_runs = true;
        fake.end(3);
        sleep(3 * SECOND).await;
        assert_eq!((known.pid(1), known.pid(2)), (Some(2), None));
        fake.appear();
        fake.world().installer_runs = false;
        sleep(10 * SECOND).await;
        assert_eq!((known.pid(1), known.pid(2)), (Some(2), Some(4)));

        starter.close(second.handle).await;
        sleep(10 * SECOND).await;
        assert_eq!((known.pid(1), known.pid(2)), (Some(2), None));
        // Its account starts again.
        let _again = start(&starter, 2).await.unwrap();
        assert_eq!((known.pid(1), known.pid(2)), (Some(2), Some(5)));
    }

    #[tokio::test(start_paused = true)]
    async fn after_an_update_the_new_client_is_hidden() {
        let (starter, fake) = starter();
        let started = start_outdated(&starter, &fake).await;
        let handles = [started.handle, started.handle + 1];
        sleep(SECOND).await;
        // There is none now, and the other one never existed.
        for handle in handles {
            starter.act(handle, Action::Hide).await;
        }
        assert!(starter.visible(&handles).await.is_empty());
        assert_eq!(fake.world().acts, []);

        fake.world().installer_runs = false;
        sleep(15 * SECOND).await;
        starter.act(started.handle, Action::Hide).await;

        assert_eq!(fake.world().acts, [(3, Action::Hide)]);
        assert_eq!(starter.visible(&handles).await, [started.handle]);
        starter.show_leftovers();
        assert_eq!(fake.world().shows_leftovers, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn nothing_else_starts_during_an_update() {
        let (starter, fake) = starter();
        let (first, second) = tokio::join!(start_outdated(&starter, &fake), async {
            sleep(SECOND).await;
            let world = || fake.world();
            let finish = async {
                sleep(20 * SECOND).await;
                world().installer_runs = false;
            };
            let nobody = nobody();
            tokio::join!(starter.start(2, no_place(), &nobody), finish).0
        });

        // The first account is back before the second one is opened.
        assert_eq!(fake.world().opened.len(), 3);
        assert_ne!(first.handle, second.unwrap().unwrap().handle);
        assert_eq!(fake.world().clients, [1, 3, 4]);
    }

    #[tokio::test(start_paused = true)]
    async fn another_accounts_client_is_not_taken_after_an_update() {
        let (starter, fake) = starter();
        let first = start(&starter, 1).await.unwrap();
        let _second = start(&starter, 2).await.unwrap();
        sleep(10 * SECOND).await;

        fake.world().installer_runs = true;
        fake.end(2);
        sleep(5 * SECOND).await;
        fake.world().installer_runs = false;
        sleep(10 * SECOND).await;

        assert_eq!(fake.world().opened.len(), 3);
        starter.close(first.handle).await;
        assert_eq!(fake.world().clients, [1, 3]);
    }

    const OTHER_GAME_ID: &str = "0a1b2c3d-4e5f-6789-abcd-ef0123456789";
    const GAME_ID: &str = "c3f1a7e2-91d4-4c1b-9a55-0123456789ab";

    type Playing = tokio::task::JoinHandle<Vec<Notice>>;

    /// Two accounts started together in the same server. The Roblox of the first
    /// is outdated.
    async fn play_outdated() -> (Arc<Sessions<RobloxStarter<Fake>>>, Playing, Fake) {
        let (starter, fake) = starter();
        let sessions = Arc::new(Sessions::new(starter));
        let ours = sessions.clone();
        let playing =
            tokio::spawn(async move { ours.play_through(&[1, 2], Some(1818), true).await });
        sleep(SECOND).await;
        (sessions, playing, fake)
    }

    #[tokio::test(start_paused = true)]
    async fn a_whole_group_follows_the_first_one_into_its_server() {
        let (starter, fake) = direct_starter();
        let sessions = Arc::new(Sessions::new(starter));
        let ours = sessions.clone();
        let users: Vec<u64> = (1..=20).collect();
        let play = async move { ours.play_through(&users, Some(1818), true).await };
        let playing = tokio::spawn(play);
        sleep(10 * SECOND).await;
        assert_eq!(fake.world().opened, [0]);
        fake.write(2, JOINING);
        fake.write(2, JOINED);

        assert_eq!(playing.await.unwrap(), []);
        let world = fake.world();
        let first = world.opened[1];
        assert!((10..=11).contains(&first), "{first}");
        let expected: Vec<u64> = (first..first + 19).collect();
        assert_eq!(world.opened[1..], expected);
        assert_eq!(world.sent_to[1..], vec![Some(GAME_ID.to_string()); 19]);
        assert_eq!(sessions.open(), 20);
    }

    #[tokio::test(start_paused = true)]
    async fn others_get_the_game_id_from_after_an_update() {
        for began_to_join in [false, true] {
            let (sessions, playing, fake) = play_outdated().await;
            if began_to_join {
                fake.write(2, JOINING);
            }
            sleep(4 * SECOND).await;
            fake.world().installer_runs = true;
            fake.end(2);
            // Longer than the others wait for a client that is open.
            sleep(80 * SECOND).await;
            // It is on its way again, so the join that broke off didn't fail.
            assert_eq!(sessions.running()[0].phase, Phase::Starting);
            fake.world().installer_runs = false;
            sleep(10 * SECOND).await;
            assert_eq!(fake.world().sent_to, [None, None]);
            fake.write(3, &JOINING.replace(GAME_ID, OTHER_GAME_ID));

            assert_eq!(playing.await.unwrap(), []);
            assert_eq!(
                fake.world().sent_to,
                [None, None, Some(OTHER_GAME_ID.to_string())]
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_account_without_a_log_does_not_stay_on_starting() {
        let (starter, fake) = starter();
        let sessions = Sessions::new(starter);
        let opening = async {
            sleep(SECOND).await;
            fs::remove_file(fake.log(2)).unwrap();
        };
        tokio::join!(sessions.play_through(&[1], Some(1818), true), opening);

        sleep(59 * SECOND).await;
        assert_eq!(sessions.running()[0].phase, Phase::Starting);
        sleep(2 * SECOND).await;
        assert_eq!(sessions.running()[0].phase, Phase::Failed);
    }

    #[tokio::test(start_paused = true)]
    async fn the_time_of_an_update_does_not_count_for_joining() {
        let (starter, fake) = starter();
        let sessions = Sessions::new(starter);
        sessions.play_through(&[1], Some(1818), true).await;
        fake.world().installer_runs = true;
        fake.end(2);
        sleep(80 * SECOND).await;
        assert_eq!(sessions.running()[0].phase, Phase::Starting);

        fake.world().installer_runs = false;
        // It is opened again after about 8 seconds.
        sleep(60 * SECOND).await;
        assert_eq!(fake.world().opened.len(), 2);
        assert_eq!(sessions.running()[0].phase, Phase::Starting);
        sleep(15 * SECOND).await;
        assert_eq!(sessions.running()[0].phase, Phase::Failed);
    }

    #[tokio::test(start_paused = true)]
    async fn after_an_update_it_goes_where_the_others_are() {
        for arrived in [true, false] {
            let (_sessions, playing, fake) = play_outdated().await;
            fake.write(2, JOINING);
            // It hangs while joining, and the second one is sent there.
            assert_eq!(playing.await.unwrap(), []);
            if arrived {
                fake.write(3, JOINING);
                fake.write(3, JOINED);
            }
            sleep(SECOND).await;
            fake.world().installer_runs = true;
            fake.end(2);
            sleep(5 * SECOND).await;
            fake.world().installer_runs = false;
            sleep(10 * SECOND).await;

            let server = Some(GAME_ID.to_string());
            assert_eq!(fake.world().sent_to, [None, server.clone(), server]);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn two_that_were_updated_meet_again() {
        let (_sessions, playing, fake) = play_outdated().await;
        fake.write(2, JOINING);
        assert_eq!(playing.await.unwrap(), []);
        fake.world().installer_runs = true;
        fake.end(2);
        fake.end(3);
        sleep(5 * SECOND).await;
        fake.world().installer_runs = false;
        sleep(10 * SECOND).await;
        fake.write(4, &JOINING.replace(GAME_ID, OTHER_GAME_ID));
        sleep(20 * SECOND).await;

        let servers = [None, Some(GAME_ID), None, Some(OTHER_GAME_ID)];
        assert_eq!(
            fake.world().sent_to,
            servers.map(|id| id.map(str::to_string))
        );
        assert_eq!(fake.world().clients, [1, 4, 5]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_reused_process_id_is_not_mixed_up() {
        let (starter, fake) = starter();
        let first = start_outdated(&starter, &fake).await;
        sleep(SECOND).await;
        fake.world().installer_runs = false;
        sleep(20 * SECOND).await;
        assert_eq!(fake.world().clients, [1, 3]);

        // The second account's client gets the process id the first one had.
        fake.world().next_pid = 2;
        let second = start(&starter, 2).await.unwrap();
        starter.close(first.handle).await;
        assert_eq!(fake.world().clients, [1, 2]);
        starter.close(second.handle).await;
        assert_eq!(fake.world().clients, [1]);
    }

    #[tokio::test(start_paused = true)]
    async fn the_log_of_a_client_that_ended_at_once_is_not_taken_for_the_next() {
        let (starter, fake) = starter();
        start(&starter, 1).await.unwrap();
        // Before its log is looked for.
        fake.end(2);
        fake.write(2, JOINED);

        // It takes some seconds until it is clear that this was no update.
        let opening = async {
            while fs::remove_file(fake.log(3)).is_err() {
                sleep(SECOND / 10).await;
            }
        };
        let (second, ()) = tokio::join!(start(&starter, 2), opening);
        sleep(20 * SECOND).await;

        assert!(second.unwrap().events.try_recv().is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn closed_during_an_update_it_does_not_come_back() {
        for (appears, cancelled) in [(false, false), (true, false), (true, true)] {
            let (starter, fake) = starter();
            let mut started = None;
            if cancelled {
                // Its first client is closed at once, and the update goes on.
                fake.world().installer_runs = true;
                let first = tokio::time::timeout(SECOND, start(&starter, 1));
                assert!(first.await.is_err());
            } else {
                let outdated = start_outdated(&starter, &fake).await;
                sleep(5 * SECOND).await;
                starter.close(outdated.handle).await;
                started = Some(outdated);
            }
            sleep(10 * SECOND).await;
            if appears {
                fake.appear();
            }
            fake.world().installer_runs = false;
            sleep(10 * SECOND).await;

            assert_eq!(fake.world().opened, [0]);
            assert_eq!(fake.world().clients, [1]);
            if let Some(mut started) = started {
                assert!(is_over(&mut started));
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_next_one_waits_until_an_update_is_ruled_out() {
        for joins in [false, true] {
            let (starter, fake) = starter();
            let _first = start(&starter, 1).await.unwrap();
            if joins {
                fake.write(2, JOINED);
            }

            start(&starter, 2).await.unwrap();

            // The first one is found after 2 seconds.
            let after = fake.world().opened[1];
            assert_eq!(after, if joins { 2 } else { 7 });
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_end_without_signs_of_an_update_is_final() {
        let (starter, fake) = starter();
        let mut started = start(&starter, 1).await.unwrap();

        fake.end(2);
        sleep(SIGNS_WITHIN + SECOND).await;

        assert!(is_over(&mut started));
        sleep(60 * SECOND).await;
        assert_eq!(fake.world().opened, [0]);
    }

    #[tokio::test(start_paused = true)]
    async fn an_update_is_told() {
        let (starter, fake) = starter();
        let mut started = start_outdated(&starter, &fake).await;
        assert!(!*started.updating.borrow());

        started.updating.changed().await.unwrap();
        assert!(*started.updating.borrow_and_update());

        fake.world().installer_runs = false;
        started.updating.changed().await.unwrap();
        assert!(!*started.updating.borrow());
        assert_eq!(fake.world().clients, [1, 3]);
    }

    #[test]
    fn when_an_end_is_an_update() {
        let update = End {
            again: false,
            with_place: true,
            joined: false,
            lived: 3 * SECOND,
            installer_runs: true,
            new_version: false,
        };
        let without_place = End {
            with_place: false,
            ..update
        };
        let cases = [
            (update, true),
            (
                End {
                    installer_runs: false,
                    new_version: true,
                    ..update
                },
                true,
            ),
            (
                End {
                    installer_runs: false,
                    ..update
                },
                false,
            ),
            (
                End {
                    again: true,
                    ..update
                },
                false,
            ),
            (
                End {
                    joined: true,
                    ..update
                },
                false,
            ),
            (
                End {
                    lived: 59 * SECOND,
                    ..update
                },
                true,
            ),
            (
                End {
                    lived: 61 * SECOND,
                    ..update
                },
                false,
            ),
            (without_place, true),
            (
                End {
                    lived: 16 * SECOND,
                    ..without_place
                },
                false,
            ),
        ];
        for (end, expected) in cases {
            assert_eq!(end.is_update(), expected, "{end:?}");
        }
    }

    fn logins(dir: &Path, server: &MockServer) -> Logins {
        let store = Store::open(dir);
        store.set_session(USER, &Secret::new("old")).unwrap();
        store
            .update(|saved| {
                saved.accounts = [USER, 2]
                    .map(|user_id| Account {
                        user_id,
                        ..Account::default()
                    })
                    .into();
            })
            .unwrap();
        let requests = Requests::default();
        Logins {
            store: Arc::new(store),
            web: Arc::new(Web::with_base(&server.uri()).with_requests(requests.clone())),
            requests,
        }
    }

    fn starter_for(logins: Logins, dir: &TempDir) -> RobloxStarter<Logins> {
        let requests = logins.requests.clone();
        RobloxStarter::with(logins, dir.path().into(), dir.path().join("logs"), requests)
    }

    /// Answers every request like this, with a renewed session cookie.
    async fn server(status: u16) -> MockServer {
        let server = MockServer::start().await;
        let answer = ResponseTemplate::new(status)
            .insert_header("set-cookie", ".ROBLOSECURITY=renewed; domain=.roblox.com")
            .set_delay(Duration::from_millis(200));
        Mock::given(any()).respond_with(answer).mount(&server).await;
        server
    }

    fn needs_login(store: &Store) -> Vec<bool> {
        let accounts = store.saved().accounts;
        accounts.iter().map(|account| account.needs_login).collect()
    }

    #[tokio::test]
    async fn a_renewed_session_is_saved_when_the_call_fails() {
        for (status, error, expired) in [
            (500, PlayError::Other, false),
            (404, PlayError::Other, false),
            (401, PlayError::LoginExpired, true),
        ] {
            let dir = tempdir().unwrap();
            let server = server(status).await;
            let logins = logins(dir.path(), &server);

            assert_eq!(
                logins.ticket(USER, &nobody()).await,
                Err(error.into()),
                "{status}"
            );

            let reopened = Store::open(dir.path());
            assert_eq!(reopened.session(USER), Some(Secret::new("renewed")));
            assert_eq!(needs_login(&reopened), [expired, false]);
        }
    }

    #[tokio::test]
    async fn without_a_session_the_login_is_expired() {
        let dir = tempdir().unwrap();
        let server = server(200).await;
        let logins = logins(dir.path(), &server);

        let ticket = logins.ticket(2, &nobody()).await;
        assert_eq!(ticket, Err(PlayError::LoginExpired.into()));

        assert_eq!(needs_login(&logins.store), [false, true]);
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    // Only there a program can keep others from a file.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_renewed_session_is_saved_once_the_file_is_free() {
        let dir = tempdir().unwrap();
        let server = server(500).await;
        let logins = logins(dir.path(), &server);
        let blocked = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(dir.path().join("sessions.json"))
            .unwrap();

        let free = async {
            sleep(Duration::from_millis(500)).await;
            drop(blocked);
        };
        let (sender, mut notices) = mpsc::unbounded_channel();
        let (ticket, ()) = tokio::join!(logins.ticket(USER, &sender), free);

        assert!(ticket.is_err());
        assert_eq!(logins.store.session(USER), Some(Secret::new("renewed")));
        assert!(notices.try_recv().is_err());
    }

    #[tokio::test]
    async fn quitting_saves_a_renewed_session_and_opens_nothing() {
        let dir = tempdir().unwrap();
        // A ticket that would do.
        let server = MockServer::start().await;
        let answer = ResponseTemplate::new(200)
            .insert_header("rbx-authentication-ticket", "ticket")
            .insert_header("set-cookie", ".ROBLOSECURITY=renewed; domain=.roblox.com")
            .set_delay(Duration::from_millis(300));
        Mock::given(any()).respond_with(answer).mount(&server).await;
        let logins = logins(dir.path(), &server);
        let (store, requests) = (logins.store.clone(), logins.requests.clone());
        let sessions = Sessions::new(starter_for(logins, &dir));

        let quit = async {
            while server.received_requests().await.unwrap().is_empty() {
                sleep(Duration::from_millis(10)).await;
            }
            requests.close();
            requests.finished().await;
            store.session(USER)
        };
        // The second one must not even ask for a ticket.
        let play = sessions.play_through(&[USER, 2], None, false);
        let (notices, saved) = tokio::join!(play, quit);

        assert_eq!(saved, Some(Secret::new("renewed")));
        let failed = |user_id| Notice::Failed(user_id, PlayError::Other);
        assert_eq!(notices, [failed(USER), failed(2)]);
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn quitting_ends_a_wait_and_saves_the_renewed_session() {
        let dir = tempdir().unwrap();
        let server = MockServer::start().await;
        let answer = ResponseTemplate::new(429)
            .insert_header("retry-after", "30")
            .insert_header("set-cookie", ".ROBLOSECURITY=renewed; domain=.roblox.com");
        Mock::given(any()).respond_with(answer).mount(&server).await;
        let logins = logins(dir.path(), &server);
        let (store, requests) = (logins.store.clone(), logins.requests.clone());

        let quit = async {
            while server.received_requests().await.unwrap().is_empty() {
                sleep(Duration::from_millis(10)).await;
            }
            // Until the answer is here and the wait has begun. Only then, or the
            // paused time runs out the request.
            sleep(Duration::from_millis(300)).await;
            tokio::time::pause();
            let began = Instant::now();
            requests.close();
            requests.finished().await;
            (began.elapsed(), store.session(USER))
        };
        let sender = nobody();
        let (ticket, (took, saved)) = tokio::join!(logins.ticket(USER, &sender), quit);

        assert_eq!(saved, Some(Secret::new("renewed")));
        assert!(took < SECOND, "{took:?}");
        assert_eq!(ticket, Err(NoTicket::TooMany(Some(30 * SECOND))));
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_renewed_session_that_cannot_be_saved_is_told() {
        let dir = tempdir().unwrap();
        let server = server(500).await;
        let logins = logins(dir.path(), &server);
        // A folder where the temporary file should go makes the write fail.
        fs::create_dir(dir.path().join("sessions.json.tmp")).unwrap();
        let store = logins.store.clone();
        let sessions = Sessions::new(starter_for(logins, &dir));

        let notices = sessions.play_through(&[USER], None, false).await;

        let failed = Notice::Failed(USER, PlayError::Other);
        assert_eq!(notices, [Notice::LoginNotSaved(USER), failed]);
        assert_eq!(store.session(USER), Some(Secret::new("old")));
    }

    #[tokio::test]
    async fn a_login_changed_during_the_call_is_kept() {
        let dir = tempdir().unwrap();
        let server = server(401).await;
        let logins = logins(dir.path(), &server);
        let log_in = async {
            while server.received_requests().await.unwrap().is_empty() {
                sleep(Duration::from_millis(10)).await;
            }
            let newer = Secret::new("newer");
            logins.store.set_session(USER, &newer).unwrap();
        };

        let (sender, mut notices) = mpsc::unbounded_channel();
        let (ticket, ()) = tokio::join!(logins.ticket(USER, &sender), log_in);

        assert_eq!(ticket, Err(PlayError::LoginExpired.into()));
        assert_eq!(logins.store.session(USER), Some(Secret::new("newer")));
        assert!(notices.try_recv().is_err());
        assert_eq!(needs_login(&logins.store), [false, false]);
    }

    /// Real tickets, but nothing can be opened.
    impl System for Logins {
        async fn ticket(&self, user_id: u64, notices: &Notices) -> Result<Secret, NoTicket> {
            Logins::ticket(self, user_id, notices).await
        }

        fn files_for(&self, _: bool) -> Start {
            Start::default()
        }

        async fn open(
            &self,
            _: u64,
            _: &Target,
            _: Start,
            _: &Secret,
            _: bool,
        ) -> Result<processes::Client, StartError> {
            panic!("it must not open anything");
        }

        fn cooldown(&self) -> Duration {
            Duration::ZERO
        }

        fn files_are_changed(&self) -> bool {
            false
        }
        async fn put_files_back(&self) {}

        async fn look_after_files(&self, _: bool) -> bool {
            false
        }

        async fn keep_drawing(&self, _: Vec<u32>) {}

        async fn guard_login(&self, _: bool) {}

        async fn ended(&self, _: u32) {}

        async fn close(&self, _: u32) {}

        async fn clients(&self) -> Option<Vec<u32>> {
            None
        }

        async fn end_waiting(&self) -> Vec<u32> {
            Vec::new()
        }

        async fn installer_runs(&self) -> Option<bool> {
            None
        }

        async fn act(&self, _: u32, _: Action) {}

        async fn visit(&self, _: u32, _: Vec<Press>) -> bool {
            false
        }

        async fn visible(&self, _: Vec<u32>) -> Vec<u32> {
            Vec::new()
        }

        fn show_leftovers(&self) {}

        async fn signed_in(&self, _: u64, _: bool) {}
    }

    #[tokio::test]
    async fn cancelling_a_start_does_not_break_off_the_call() {
        let dir = tempdir().unwrap();
        let server = server(500).await;
        let logins = logins(dir.path(), &server);
        let store = logins.store.clone();
        let starter = starter_for(logins, &dir);

        let nobody = nobody();
        let start = starter.start(USER, place(), &nobody);
        let cancelled = tokio::time::timeout(Duration::from_millis(50), start).await;
        assert!(cancelled.is_err());

        for _ in 0..50 {
            if store.session(USER) == Some(Secret::new("renewed")) {
                return;
            }
            sleep(Duration::from_millis(100)).await;
        }
        panic!("the renewed session was lost");
    }
}
